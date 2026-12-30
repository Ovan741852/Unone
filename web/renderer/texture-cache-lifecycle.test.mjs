// What the world draws with is loaded once, kept while it is shown and let go of once: world-assets.js with its real cache.
// Downloads, decoding and the GPU are stand-ins that finish when a test says so.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createThreeRenderer} from './three.js';
import {createWorldAssets} from './world-assets.js';
import * as ThreeCore from '../vendor/three/three.core.js';
import {createGeometry3DRenderer} from './geometry3d.js';
import {createWorldCurvature} from './world-curvature.js';
import {createDataTextures} from './data-textures.js';

const deferred=()=>{let resolve,reject;const promise=new Promise((a,b)=>{resolve=a;reject=b;});return {promise,resolve,reject};};
const flush=async()=>{for(let i=0;i<12;i++)await Promise.resolve();};
const FILE={version:1,positions:[0,0,0,1,0,0,0,1,0],uvs:[0,0,1,0,0,1],indices:[0,1,2],texture:'atlas'};
const asset={id:'atlas',kind:'texture2d',source:'atlas.png'};
const specs=new Map([['mesh',{id:'mesh',kind:'mesh3d',source:'actor.mesh.json'}],['atlas',asset]]);
const counted=object=>{object.disposed=0;object.addEventListener('dispose',()=>object.disposed++);return object;};
function fixture(textureCache={max_idle_bytes:0},pictures=null){
  const loads=[],fetches=[],allocated=[],made=Class=>class extends Class {constructor(...args){super(...args);allocated.push(counted(this));}};
  const THREE={...ThreeCore,TextureLoader:class {load(url,resolve,_progress,reject){loads.push({url,resolve,reject});}},
    Texture:made(ThreeCore.Texture),BufferGeometry:made(ThreeCore.BufferGeometry),MeshBasicMaterial:made(ThreeCore.MeshBasicMaterial)};
  const assets=createWorldAssets(THREE,{textureCache,loadAssetUrl:async asset=>asset.id,...(pictures?{getImageAssets:()=>pictures}:{})});
  // A mesh file arrives when its request is resolved.
  globalThis.fetch=async url=>{const data=deferred();fetches.push({url,...data});return {ok:true,json:()=>data.promise};};
  const texture=id=>{const texture=counted(new ThreeCore.Texture({width:2,height:2,id}));texture.generateMipmaps=false;return texture;};
  return {assets,loads,fetches,allocated,texture,entries:()=>assets.cache.metrics().entries};
}

for(const mode of ['broker','loader']){
  test(`world geometry releases rotating base and shader textures and keeps the last one off screen (${mode})`,async()=>{
    const ids=['held',...Array.from({length:32},(_,i)=>'tile'+i)];
    const catalog=new Map(ids.map(id=>[id,{id,kind:'texture2d',source:id+'.png'}]));
    const leases=[],disposed=[],opened=new Set();
    const image=id=>({width:2,height:2,id});
    const broker={acquire(id){
      const lease={state:'ready',image:image(id),id,releases:0,release(){this.releases++;}};
      leases.push(lease);return lease;
    }};
    const f=fixture({max_idle_bytes:16},mode==='broker'?broker:null);
    const scene=new ThreeCore.Scene(),dataTextures=createDataTextures(ThreeCore);
    const records=new Map(),textureFor=asset=>{const record=f.assets.texture(asset,'whileUsed');records.set(asset.id,record);return record;};
    const resident=()=>[...records].filter(([,record])=>!record.discarded).map(([id])=>id);
    const geometry=createGeometry3DRenderer(ThreeCore,scene,{textureFor,curvature:createWorldCurvature(),dataTextures,compileMesh:()=>null});
    const mesh={format:'f32le-p3-uv2-rgba4-u32-v1',vertex_count:3,index_count:3,revision:1,
      vertices:Buffer.alloc(108).toString('base64'),indices:Buffer.from([0,0,0,0,1,0,0,0,2,0,0,0]).toString('base64')};
    const held={...mesh,texture:'held'};
    let consumed=0;
    async function frame(meshes,bound='held'){
      const world={shader_materials:{surface:{
        fragment:'vec4 unoneShade(vec2 uv, vec4 color){return color*texture2D(tile,uv);}',
        samplers:{tile:{type:'float',source:{asset:bound}}}
      }}};
      f.assets.begin();
      geometry.draw(meshes,{},catalog,world);
      if(mode==='loader'){
        await flush();
        for(const load of f.loads.slice(consumed)){
          load.resolve(f.texture(load.url));
        }
        consumed=f.loads.length;
        await flush();
        geometry.draw(meshes,{},catalog,world);
      }
      for(const [id,record]of records)if(!opened.has(id)){opened.add(id);record.texture.addEventListener('dispose',()=>disposed.push(id));}
      f.assets.cache.sweep();
    }
    for(let i=0;i<32;i++){
      const tile='tile'+i;
      // Even frames use the mesh's base image, odd frames a shader sampler.
      const rotating=i%2?{...mesh,material:{shader:'surface'}}:{...mesh,texture:tile};
      await frame({held,rotating},tile);
      assert.ok(scene.children.every(child=>child.visible));
      assert.ok(resident().includes(tile)&&resident().includes('held'));
      assert.ok(!disposed.includes('held')&&!disposed.includes(tile));
    }
    const snapshot=()=>({resident:f.entries(),disposed:disposed.length,
      released:leases.reduce((n,lease)=>n+lease.releases,0)});
    const afterRotation=snapshot();
    for(let i=0;i<3;i++)await frame({held});
    const afterIdle=snapshot();
    assert.deepEqual({afterRotation,afterIdle},{
      afterRotation:{resident:3,disposed:30,released:mode==='broker'?30:0},
      afterIdle:{resident:2,disposed:31,released:mode==='broker'?31:0}
    });
    assert.deepEqual(resident(),['held','tile31']);
    assert.equal(mode==='broker'?leases.length:f.loads.length,33);
    for(let i=0;i<3;i++)await frame({});
    geometry.clear();dataTextures.clear();f.assets.clear();f.assets.clear();
    assert.deepEqual(disposed.sort(),ids.sort());
    assert.ok(leases.every(lease=>lease.releases===1));
  });
}

test('direct production constructor rejects malformed cache policy before any browser/GPU dependency',async()=>{
  for(const textureCache of [null,{}, {max_idle_bytes:-1},{max_bytes:1,max_entries:1,idle_frames:1}])
    await assert.rejects(()=>createThreeRenderer(null,{textureCache}),/TEXTURE_CACHE_INVALID/);
  for(const getImageAssets of [null,{},true])await assert.rejects(()=>createThreeRenderer(null,{getImageAssets}),/IMAGE_ASSET_PROVIDER_INVALID/);
});

test('a texture deduplicates sprite owners and keeps what the frame shows, whatever the limit',async()=>{
  const f=fixture();f.assets.begin();
  const a=f.assets.texture(asset,'whileUsed'),b=f.assets.texture(asset,'whileUsed');assert.equal(a,b);
  await flush();assert.equal(f.loads.length,1);const texture=f.texture('atlas');f.loads[0].resolve(texture);await a.promise;
  f.assets.texture({id:'other'},'whileUsed');f.assets.cache.sweep();
  assert.equal(texture.disposed,0);assert.equal(f.assets.cache.metrics().pinned_bytes_estimate,16);
});

test('asking for good promotes a shared sprite texture to persistent non-sprite dependency',async()=>{
  const f=fixture();f.assets.begin();const a=f.assets.texture(asset,'whileUsed');await flush();
  const texture=f.texture('atlas');f.loads[0].resolve(texture);await a.promise;
  assert.equal(f.assets.texture(asset),a);assert.equal(a.persistent,true);
  for(let i=0;i<4;i++){f.assets.begin();f.assets.cache.sweep();}
  assert.equal(texture.disposed,0);assert.equal(f.assets.cache.metrics().pinned_bytes_estimate,16);
});

test('a texture discards a late pending completion after a clear without replacing newer generation',async()=>{
  const f=fixture();f.assets.begin();const old=f.assets.texture(asset,'whileUsed');await flush();
  f.assets.clear();
  const newer=f.assets.texture(asset,'whileUsed');await flush();assert.notEqual(old,newer);
  const oldTexture=f.texture('old'),newTexture=f.texture('new');
  f.loads[1].resolve(newTexture);await newer.promise;f.loads[0].resolve(oldTexture);await old.promise;
  assert.equal(oldTexture.disposed,1);assert.equal(newTexture.disposed,0);
  assert.equal(f.assets.texture(asset,'whileUsed'),newer);assert.equal(newer.texture,newTexture);
});

test('clearing releases ready textures once and rejects late pending ones',async()=>{
  const f=fixture();f.assets.begin();const ready=f.assets.texture(asset,'whileUsed');await flush();
  const texture=f.texture('ready');f.loads[0].resolve(texture);await ready.promise;
  const pending=f.assets.texture({id:'pending'},'whileUsed');await flush();f.assets.clear();f.assets.clear();
  assert.equal(texture.disposed,1);
  const late=f.texture('late');f.loads[1].resolve(late);await pending.promise;
  assert.equal(late.disposed,1);assert.equal(f.entries(),0);
});

test('clearing must not let an earlier pending mesh resurrect persistent textures or geometry',async()=>{
  const f=fixture();const mesh=f.assets.mesh('mesh',specs);await flush();assert.equal(f.fetches.length,1);
  f.assets.clear();f.fetches[0].resolve(FILE);await flush();
  for(const load of f.loads)load.resolve(f.texture('late-mesh'));
  await mesh.promise;
  assert.equal(f.entries(),0,'a cleared mesh fetch must not create a fresh persistent texture');
  assert.equal(f.allocated.length,0,'a cleared mesh must not allocate unreachable geometry/material');
});

test('clearing must cancel a mesh already waiting for its shared texture',async()=>{
  const f=fixture();const mesh=f.assets.mesh('mesh',specs);await flush();
  f.fetches[0].resolve(FILE);await flush();assert.equal(f.loads.length,1);
  f.assets.clear();const late=f.texture('late');f.loads[0].resolve(late);await mesh.promise;
  assert.equal(late.disposed,1);assert.equal(f.entries(),0);
  assert.equal(f.allocated.length,0,'stale mesh must not allocate after its texture was discarded');
});

test('a mesh reuses a sprite texture and normal clear releases every resource once',async()=>{
  const f=fixture();f.assets.begin();const sprite=f.assets.texture(asset,'whileUsed');await flush();
  const texture=f.texture('shared');f.loads[0].resolve(texture);await sprite.promise;
  const mesh=f.assets.mesh('mesh',specs);await flush();f.fetches[0].resolve(FILE);await mesh.promise;
  assert.equal(f.loads.length,1);assert.equal(sprite.persistent,true);assert.equal(mesh.material.map,texture);
  assert.equal(f.assets.mesh('mesh',specs),mesh);f.assets.begin();f.assets.cache.sweep();
  assert.equal(texture.disposed,0);const {geometry,material}=mesh;f.assets.clear();f.assets.clear();
  assert.equal(texture.disposed,1);assert.equal(geometry.disposed,1);assert.equal(material.disposed,1);
});

test('shared decoded ready image creates the local sampler synchronously without a pending frame or second loader',()=>{
 let acquired=0,released=0,closed=0;const image={width:2,height:2,close(){closed++;}},lease={state:'ready',image,error:null,promise:Promise.resolve(image),release(){released++;}};
 const f=fixture(undefined,{acquire(id){assert.equal(id,'atlas');acquired++;return lease;}});f.assets.begin();const r=f.assets.texture(asset,'whileUsed');
 assert.equal(r.state,'ready');assert.equal(f.assets.missing,false);assert.equal(r.texture.image,image);assert.equal(f.loads.length,0);assert.equal(acquired,1);
 assert.equal(r.texture.colorSpace,'srgb');assert.equal(r.texture.magFilter,ThreeCore.NearestFilter);assert.equal(r.texture.flipY,true);assert.equal(r.texture.generateMipmaps,false);
 assert.equal(f.assets.texture(asset),r);assert.equal(acquired,1);const texture=r.texture;f.assets.clear();f.assets.clear();assert.equal(texture.disposed,1);assert.equal(released,1);assert.equal(closed,0);
});
test('shared pending generation releases on clear and never adopts a late image into its replacement',async()=>{
 const leases=[];let closed=0;const broker={acquire(){const wait=deferred(),state={state:'loading',image:null,released:0};const lease={get state(){return state.released?'error':state.state;},get image(){return state.released?null:state.image;},error:null,promise:wait.promise,release(){state.released++;}};leases.push({state,wait,lease});return lease;}};
 const f=fixture(undefined,broker);f.assets.begin();const old=f.assets.texture(asset,'whileUsed');assert.equal(f.assets.missing,true);
 f.assets.clear();assert.equal(leases[0].state.released,1);const newer=f.assets.texture(asset,'whileUsed');
 const image={width:2,height:2,close(){closed++;}};leases[1].state.image=image;leases[1].state.state='ready';leases[1].wait.resolve(image);await newer.promise;
 leases[0].state.image=image;leases[0].state.state='ready';leases[0].wait.resolve(image);await old.promise;
 assert.equal(f.assets.texture(asset,'whileUsed'),newer);assert.equal(newer.state,'ready');assert.equal(f.allocated.length,1,'late retired lease cannot allocate a GPU texture');assert.equal(closed,0);f.assets.clear();assert.equal(leases[1].state.released,1);
});
test('shared acquisition and decoded-image failures remain explicit and release only the failed owner',async()=>{
 const error=Error('missing decoded asset'),f=fixture(undefined,{acquire(){throw error;}});const r=f.assets.texture(asset,'whileUsed');assert.equal(r.state,'error');assert.equal(r.error,error);assert.equal(f.allocated.length,0);f.assets.clear();
 let released=0;const bad=fixture(undefined,{acquire(){return{state:'error',image:null,error,promise:Promise.reject(error),release(){released++;}};}}),failed=bad.assets.texture(asset,'whileUsed');assert.equal(failed.state,'error');await failed.promise;bad.assets.clear();assert.equal(released,1);
});

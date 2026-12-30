import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from '../vendor/three/three.module.js';
import {createParticleOverlay} from './particle-overlay.js';
import {createTextureCachePolicy} from './texture-cache-policy.js';
import {createAssetCatalog} from '../shared/asset-encoding.js';
import {createImageAssetBroker} from '../shared/image-broker.js';
import {ParticleRows,placeParticles} from '../shared/particle-rows.mjs';

// The real pass and real Three objects; what its shader paints is looked at in a browser.
const N=NaN,IDS=[...'abcdefghij'].map(name=>'texture://'+name),[A,B]=IDS;
const style=(change={})=>({id:'particle_1/e',instance:'particle_1',emitter:'e',sprite_shape:'soft_circle',additive:false,layer:'overlay',...change});
const row=(style,{x=0,y=0,size=1,color=[1,1,1,1],rotation=0,blend=0,erosion=[N,N],uv=[N,N,N,N],next=[N,N,N,N]}={})=>[style,0,x,y,0,size,...color,rotation,blend,...erosion,...uv,...next,N];
const effects=(...textures)=>({burst:{layer:'overlay',emitters:textures.map(texture=>({texture}))},smoke:{emitters:[{texture:'texture://world-only'}]}});
const world=(styles,rows,effects={})=>placeParticles({particle_effects:effects},new ParticleRows(styles,Float64Array.from(rows.flat())));
function fixture({policy={max_idle_bytes:0},width=200,height=100,failing=[]}={}){
 const log=[],uploads=[],state={lost:false,available:true,width,height};let loads=0;
 const catalog=createAssetCatalog({assets:IDS.map(id=>({id,kind:'texture2d',source:id.slice(10)+'.png'}))});
 const broker=createImageAssetBroker(catalog,{resolveAssetUrl:a=>a.id,loadImage:async url=>{loads++;if(failing.includes(url))throw Error('IMAGE_GONE');return {width:64,height:32,close(){}};},unusedMaxBytes:0,unusedMaxEntries:0});
 const cache=createTextureCachePolicy(new Map(),policy);
 const renderer={autoClear:true,getDrawingBufferSize:v=>v.set(state.width,state.height),getPixelRatio:()=>1,getContext:()=>({isContextLost:()=>state.lost}),getScissorTest:()=>true,getRenderTarget:()=>'before',getViewport:v=>v.set(1,2,3,4),
  setRenderTarget:v=>log.push(['target',v]),setScissorTest:v=>log.push(['scissor',v]),setViewport:(...v)=>log.push(['viewport',v[0]?.isVector4?v[0].toArray():v]),
  compile(){log.push(['compile']);},initTexture:t=>uploads.push(t),render(scene){log.push(['render',this.autoClear]);fixture.scene=scene;}};
 const pass=createParticleOverlay(THREE,renderer,{available:()=>state.available,textureCache:cache,getImageAssets:()=>broker,getAssetCatalog:()=>catalog});
 const visible=()=>fixture.scene?.children.filter(mesh=>mesh.visible)??[];
 const read=(name,parts)=>visible().flatMap(mesh=>{const a=mesh.geometry.attributes[name];return Array.from({length:mesh.geometry.instanceCount},(_,i)=>Array.from(a.data.array.subarray(i*a.data.stride+a.offset,i*a.data.stride+a.offset+parts)));});
 return {pass,cache,renderer,state,log,uploads,visible,read,loads:()=>loads,renders:()=>log.filter(([kind])=>kind==='render').length,
  dispose(){pass.dispose();cache.clear();broker.dispose();}};
}
const rounded=list=>list.map(values=>values.map(value=>Math.round(value*1e4)/1e4+0));

test('rows become quads in their own order, with one premultiplied blend for both kinds in one draw',()=>{
 const f=fixture();try{
  const w=world([style({sprite_shape:'ring'}),style({additive:true})],[row(1,{x:10,y:20,size:4,color:[1,.5,.25,.5],rotation:.5}),row(0,{x:30,y:40,size:2}),row(1,{x:50,erosion:[.25,.5]})]);
  assert.deepEqual(f.pass.draw(w),{skipped:false,particles:3});
  assert.equal(f.renders(),1);assert.equal(f.visible().length,1);
  assert.deepEqual(f.read('overPlace',4),[[10,20,4,1],[30,40,2,1],[50,0,1,1]]);
  assert.deepEqual(f.read('overColor',4)[0],[1,.5,.25,.5]);
  assert.deepEqual(rounded(f.read('overFx',4)),[[0,0,-1,1],[0,0,-1,0],[0,.25,.5,1]],'no erosion is a negative softness; the last value takes the alpha of an additive one');
  assert.deepEqual(f.read('overKind',3),[[.5,-1,0],[0,-3,0],[0,-1,0]],'a shape is -1 minus its number');
  const {material}=f.visible()[0];
  assert.deepEqual([material.blending,material.blendSrc,material.blendDst,material.blendSrcAlpha,material.blendDstAlpha],[THREE.CustomBlending,THREE.OneFactor,THREE.OneMinusSrcAlphaFactor,THREE.OneFactor,THREE.OneMinusSrcAlphaFactor]);
  assert.deepEqual([material.depthTest,material.depthWrite,material.toneMapped],[false,false,false]);
  assert.match(material.fragmentShader,/vec4\(texel\.rgb\*vColor\.rgb,texel\.a\*\(1\.0-vFx\.w\)\)\*vColor\.a/);
  assert.match(material.vertexShader,/corner=\(gl_InstanceID&1\)==0\?position\.xy:vec2\(position\.y,1\.0-position\.x\)/);
  // At an antialiased edge an ordinary varying reads the cell beside the particle's own.
  for(const shader of [material.vertexShader,material.fragmentShader])assert.match(shader,/centroid varying vec2 vUv;centroid varying vec2 vNext;/);
  assert.deepEqual(material.uniforms.stage.value.toArray(),[2/200,2/100],'1 unit is 1 % of the height on both axes: 200 x 100 pixels are 200 x 100 units');
 }finally{f.dispose();}
});

test('nothing over the UI submits nothing, and the last particle leaves no draw behind',()=>{
 const f=fixture();try{
  assert.deepEqual(f.pass.draw({}),{skipped:false,particles:0});assert.equal(f.renders(),0);
  const below=world([style({layer:undefined})],[row(0)]);assert.equal(f.pass.draw(below).particles,0);assert.equal(f.renders(),0);
  assert.equal(f.pass.draw(world([style()],[row(0)])).particles,1);assert.equal(f.renders(),1);
  assert.equal(f.pass.draw(world([style()],[row(0,{color:[1,1,1,0]}),row(0,{size:0})])).particles,0,'invisible ones are not drawn');assert.equal(f.renders(),1);
  f.pass.draw(world([style()],[row(0)]));f.pass.draw({});assert.equal(f.renders(),2);assert.equal(f.visible().length,0);
  assert.deepEqual([f.pass.metrics().particles,f.pass.metrics().draw_calls],[0,0]);
 }finally{f.dispose();}
});

test('a publication drawn twice is filled once, a resize refills nothing, and only the used range uploads',()=>{
 const f=fixture();try{
  const many=world([style()],Array.from({length:70},(_,i)=>row(0,{x:i})));f.pass.draw(many);f.state.width=400;f.pass.draw(many);
  assert.deepEqual([f.pass.metrics().fills,f.pass.metrics().submits,f.pass.metrics().capacity],[1,2,128]);
  assert.equal(f.visible()[0].material.uniforms.stage.value.x,2/400);
  const buffer=()=>f.visible()[0].geometry.attributes.overPlace.data,before=buffer(),version=before.version;
  f.pass.draw(world([style()],[row(0),row(0)]));
  assert.equal(buffer(),before,'the pooled buffer stays');assert.equal(before.version,version+1);assert.deepEqual(before.updateRanges,[{start:0,count:48}]);
 }finally{f.dispose();}
});

test('the pass draws over the whole canvas without clearing it and puts the renderer back',()=>{
 const f=fixture();try{
  f.pass.draw(world([style()],[row(0)]));
  assert.deepEqual(f.log,[['target',null],['scissor',false],['viewport',[0,0,200,100]],['render',false],['target','before'],['viewport',[1,2,3,4]],['scissor',true]]);
  assert.equal(f.renderer.autoClear,true);
  f.state.available=false;assert.equal(f.pass.draw(world([style()],[row(0)])).skipped,true);assert.equal(f.renders(),1);
 }finally{f.dispose();}
});

test('declared images are on the GPU before the first burst, laid out like a UI image',async()=>{
 const f=fixture();try{
  await f.pass.ready(effects(A,B));assert.equal(f.uploads.length,2);assert.equal(f.loads(),2,'an image of a world effect is not this pass’s');
  assert(f.log.some(([kind])=>kind==='compile'),'and so is its program');
  const [texture]=f.uploads;assert.deepEqual([texture.flipY,texture.premultiplyAlpha,texture.generateMipmaps,texture.colorSpace,texture.minFilter,texture.magFilter],[false,true,false,THREE.NoColorSpace,THREE.LinearFilter,THREE.LinearFilter]);
  f.pass.draw(world([style({texture:A}),style({texture:B,additive:true}),style()],[row(0),row(1),row(2),row(0)],effects(A,B)));
  assert.deepEqual(f.read('overKind',2).map(v=>v[1]),[0,1,-1,0]);assert.equal(f.pass.metrics().draw_calls,1);
  assert.deepEqual(f.read('overPlace',4)[0],[0,0,1,2],'as wide as its image, 64 x 32');
  assert.deepEqual(f.visible()[0].material.uniforms.images.value.map(t=>f.uploads.indexOf(t)),[0,1,0,0,0,0,0,0]);
  assert.deepEqual(f.pass.images(),{loading:[],failed:[]});
 }finally{f.dispose();}
});

test('a frame that may not wait goes without the effects until the browser has linked their program',()=>{
 const f=fixture();let linked=false,asked=0;const program={isReady(){asked++;return linked;}};f.renderer.properties={get:()=>({currentProgram:program})};
 const w=world([style()],[row(0)]);try{
  assert.deepEqual(f.pass.draw(w,{wait:false}),{skipped:false,particles:0});assert.equal(f.renders(),0);
  assert.equal(f.log.filter(([kind])=>kind==='compile').length,1,'an effect that was never declared links it too');
  linked=true;assert.equal(f.pass.draw(w,{wait:false}).particles,1);assert.equal(f.renders(),1);
  const before=asked;f.pass.draw(w,{wait:false});assert.equal(asked,before,'a program that is there is not asked about again');
  f.pass.contextLost();linked=false;assert.equal(f.pass.draw(w).particles,1,'who asks for one picture gets it whole');
 }finally{f.dispose();}
});

test('cells are placed inside their half-texel rim and cross-fade into the next one',async()=>{
 const f=fixture();try{
  await f.pass.ready(effects(A));
  f.pass.draw(world([style({texture:A})],[row(0,{uv:[.25,.5,.25,.5],next:[.5,.5,.25,.5],blend:.75}),row(0,{uv:[0,0,.25,.5]}),row(0)],effects(A)));
  const u=.5/64,v=.5/32;
  assert.deepEqual(rounded(f.read('overCell',4)),rounded([[.25+u,.5+v,.25-2*u,.5-2*v],[u,v,.25-2*u,.5-2*v],[0,0,1,1]]));
  assert.deepEqual(rounded(f.read('overNext',4)),rounded([[.5+u,.5+v,.25-2*u,.5-2*v],[u,v,.25-2*u,.5-2*v],[0,0,1,1]]));
  assert.deepEqual(f.read('overFx',1).flat(),[.75,0,0]);assert.deepEqual(f.read('overPlace',4).map(p=>p[3]),[1,1,2],'16 x 16 pixels of a 64 x 32 image are square');
 }finally{f.dispose();}
});

test('a ninth image starts the next draw call and keeps the order',async()=>{
 const f=fixture();try{
  await f.pass.ready(effects(...IDS));const styles=IDS.map(texture=>style({texture})),order=[0,1,2,3,4,5,6,7,0,8,0,9];
  f.pass.draw(world(styles,order.map(i=>row(i)),effects(...IDS)));
  assert.deepEqual(f.visible().map(mesh=>mesh.geometry.instanceCount),[9,3]);assert.equal(f.pass.metrics().draw_calls,2);
  const image=t=>t.userData.unoneAsset;
  assert.deepEqual(f.visible().flatMap(mesh=>{const a=mesh.geometry.attributes.overKind,values=mesh.material.uniforms.images.value;return Array.from({length:mesh.geometry.instanceCount},(_,i)=>image(values[a.data.array[i*24+a.offset+1]]));}),order.map(i=>IDS[i]));
 }finally{f.dispose();}
});

test('an image still loading shows its shape, and one that failed says so and is tried again',async()=>{
 const f=fixture({failing:[B]});try{
  const w=world([style({texture:A,sprite_shape:'diamond'}),style({texture:B})],[row(0),row(1)],effects(A,B));
  f.pass.draw(w);assert.deepEqual(f.read('overKind',2).map(v=>v[1]),[-2,-1]);assert.deepEqual(f.pass.images().loading,[A,B]);
  await new Promise(done=>setTimeout(done,5));f.pass.draw(w);
  assert.deepEqual(f.read('overKind',2).map(v=>v[1]),[0,-1],'the frame that has it draws it, although the publication is the same');
  f.pass.draw(w);assert.deepEqual(f.pass.images().failed.map(({id})=>id),[B]);
  const tried=f.loads();for(let i=0;i<599;i++)f.pass.draw(w);await new Promise(done=>setTimeout(done,5));assert.equal(f.loads(),tried);
  f.pass.draw(w);await new Promise(done=>setTimeout(done,5));assert.equal(f.loads(),tried+1);
 }finally{f.dispose();}
});

test('images stay on the GPU while the scene declares them and are the cache’s to drop afterwards',async()=>{
 const f=fixture();try{
  await f.pass.ready(effects(A));let gone=0;f.uploads[0].addEventListener('dispose',()=>gone++);
  const declared={particle_effects:effects(A)};for(let i=0;i<5;i++){f.cache.begin();f.pass.draw(declared);f.cache.sweep();}
  assert.equal(gone,0,'idle between bursts, over an idle budget of nothing');
  f.cache.begin();f.pass.draw({particle_effects:{}});f.cache.sweep();assert.equal(gone,1);assert.equal(f.pass.metrics().images,0);assert.equal(f.cache.metrics().entries,0);
 }finally{f.dispose();}
});

test('a lost context gives everything back and the next frames build it again; dispose is final',async()=>{
 const f=fixture();const w=world([style({texture:A})],[row(0)],effects(A));try{
  await f.pass.ready(w.particle_effects);f.pass.draw(w);let gone=0;f.uploads[0].addEventListener('dispose',()=>gone++);
  f.state.lost=true;f.pass.contextLost();assert.equal(gone,1);assert.equal(f.pass.draw(w).skipped,true);assert.deepEqual([f.pass.metrics().capacity,f.pass.metrics().images],[0,0]);
  f.state.lost=false;await f.pass.ready(w.particle_effects);assert.equal(f.pass.draw(w).particles,1);assert.equal(f.uploads.length,2);assert.deepEqual(f.read('overKind',2),[[0,0]]);
 }finally{f.dispose();}
 assert.deepEqual(f.pass.draw(w),{skipped:true,particles:0});f.pass.dispose();
});

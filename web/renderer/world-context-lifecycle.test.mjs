import test from 'node:test';
import assert from 'node:assert/strict';
import {readFile} from 'node:fs/promises';
import * as THREE from '../vendor/three/three.module.js';
import {createWorldAssets} from './world-assets.js';
import {createWorldScene} from './world-scene.js';
import {openRenderer,createPictures} from './fixtures/webgl.mjs';

test('the particle renderer of an export without particles is a whole part of the world, without GPU work',async()=>{
 const exporter=await readFile(new URL('../../crates/unone-cli/src/export/templates.rs',import.meta.url),'utf8'),line=exporter.split('\n').find(line=>line.includes('"const createParticleRenderer = () =>'));
 assert.ok(line,'official exporter particle stub');const createParticles=new Function(`${JSON.parse(line.trim().replace(/,$/,''))}\nreturn createParticleRenderer;`)();
 const scene=new THREE.Scene(),root=new THREE.Group(),world3d=new THREE.Group(),assets=createWorldAssets(THREE,{});
 const world=createWorldScene(THREE,{debug:{},capabilities:{}},{backend:'webgpu',view:{scene,root,world3d},assets,createParticles});
 assert.equal(world.sync({world:{entities:{},particles:[]},visible:true,terrain:[],camera:new THREE.PerspectiveCamera(),specs:assets.specs()}),true);
 const retired=[];world.contextLost(value=>{if(value)retired.push(value);});assert.equal(world.metrics().particles,0);
 assert.ok(retired.every(value=>typeof value.dispose==='function'));world.clear();world.dispose();
});

const base64=(...parts)=>Buffer.concat(parts.map(part=>Buffer.from(part.buffer))).toString('base64');
const SHADE='vec4 unoneShade(vec2 uv,vec4 texel){return texel;}';
/** One of each kind of thing a world can show. */
function everything(){
 const at=(x,y,z)=>({position:{x,y,z},rotation:{x:0,y:0,z:0},scale:{x:1,y:1,z:1}}),mesh=(id,asset,x)=>({id,mesh3d:{asset,visible:true},transform3d:at(x,0,0)});
 return {camera:{view_height:5,zoom:1},camera3d:{position:{x:3,y:2,z:8},target:{x:0,y:0,z:0},fov_degrees:50},
  entities:{sprite:{id:'sprite',sprite:{asset:'checker',visible:true,size:{x:1.2,y:1.2},layer:1},transform:{x:-1.5,y:1},shader_material:'qa'},
   plain:{id:'plain',sprite:{asset:'checker',visible:true},transform:{x:0,y:0}},box:mesh('box','mesh://primitive/box',0),file:mesh('file','actor',1.3)},
  shader_materials:{qa:{fragment:SHADE,uniforms:{}}},
  instances3d:{batch:{asset:'actor',format:'f32le-p3-q4-s3-v1',count:1,data:base64(new Float32Array([-1.4,-.8,0,0,0,0,1,.7,.7,.7]))}},
  geometry3d:{ribbon:{format:'f32le-p3-uv2-rgba4-u32-v1',vertex_count:3,index_count:3,revision:1,texture:'checker',
   vertices:base64(new Float32Array([0,0,0,0,0,1,1,1,1, 1,0,0,1,0,1,1,1,1, 0,1,0,0,1,1,1,1,1])),indices:base64(new Uint32Array([0,1,2]))}},
  heightfields:{ground:{width:2,depth:2,cell_size:2,origin:{x:-1,y:-1.4,z:-1},heights:[0,0,0,0],texture:'checker',revision:1}},
  particles:[{position:{x:1.5,y:1.2,z:0},size:.6,color:[1,.4,.1,1],sprite_shape:'soft_circle',additive:false}]};
}
test('a lost context retires every engine GPU binding once per epoch, while what the CPU holds stays',async t=>{
 t.mock.method(console,'log',()=>{});
 const triangle={version:1,positions:[-.5,-.5,0,.5,-.5,0,0,.5,0],uvs:[0,0,1,0,.5,1],indices:[0,1,2],texture:'checker'},fetches=[];
 t.mock.method(globalThis,'fetch',async url=>{fetches.push(url);return {ok:true,json:async()=>triangle};});
 const pictures=createPictures(),availability=[],lab=await openRenderer({pictures,bloom:true,loadAssetUrl:async asset=>asset.source,onSurfaceChange:value=>availability.push(value),
  assets:[{id:'checker',kind:'texture2d',source:'checker.png'},{id:'actor',kind:'mesh3d',source:'actor.mesh.json'}]});
 const {renderer,three:{scene}}=lab,world=everything(),draw=()=>renderer.draw({world}).status;
 function resources(){
  const found=new Set();
  scene.traverse(object=>{
   if(object.geometry)found.add(object.geometry);if(object.isInstancedMesh)found.add(object);
   for(const material of [object.material].flat().filter(Boolean)){
    found.add(material);if(material.map)found.add(material.map);
    for(const uniform of Object.values(material.uniforms??{}))if(uniform.value?.isTexture)found.add(uniform.value);
   }
  });
  return [...found];
 }
 // three.js listens on whatever it has something of on the GPU.
 const bindings=object=>(object._listeners?.dispose??[]).filter(({name})=>/^on\w+Dispose$/.test(name)).length;
 draw();await renderer.ready();assert.equal(draw(),'completed');
 const owned=resources(),names=[...new Set(owned.map(object=>object.constructor.name))];
 for(const kind of ['InstancedMesh','ShaderMaterial','MeshBasicMaterial','Texture'])assert.ok(names.some(name=>name.includes(kind)),`${kind} in ${names}`);
 const live=owned.filter(object=>bindings(object)===1),images=owned.filter(object=>object.isTexture).map(texture=>texture.image),arrays=owned.filter(object=>object.isBufferGeometry).map(geometry=>geometry.attributes.position.array);
 assert.ok(live.length>=10,`${live.length} of ${owned.length} are on the GPU`);
 let disposes=new Map();for(const object of owned)object.addEventListener('dispose',()=>disposes.set(object,(disposes.get(object)??0)+1));
 for(let epoch=1;epoch<=3;epoch++){
  disposes=new Map();lab.lose();lab.tellLost();
  assert.ok(owned.every(object=>disposes.get(object)===1),'each once, whoever else draws with it');
  assert.ok(owned.every(object=>bindings(object)===0));assert.equal(draw(),'skipped');
  lab.restore();lab.canvas.dispatchEvent(new Event('webglcontextrestored'));
  assert.equal(draw(),'completed');assert.deepEqual(availability.slice(2*epoch-2),[false,true]);
  assert.deepEqual(resources(),owned);assert.deepEqual(owned.filter(object=>bindings(object)===1),live);
  owned.filter(object=>object.isTexture).forEach((texture,at)=>assert.equal(texture.image,images[at]));
  owned.filter(object=>object.isBufferGeometry).forEach((geometry,at)=>assert.equal(geometry.attributes.position.array,arrays[at]));
 }
 assert.equal(fetches.length,1);assert.equal(pictures.leases.length,1);
 assert.equal(pictures.leases[0].releases,0,'a restored context draws the decoded picture it was lent');
 renderer.dispose();assert.equal(pictures.leases[0].releases,1);
});

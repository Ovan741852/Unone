import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from '../vendor/three/three.module.js';
import {createGpuUi} from './ui-gpu.js';

// Actual presenter and Three objects; what the shader paints is checked in a browser.
function fixture(options={}){
 let scene=null;const textures=new Map();
 const renderer={autoClear:true,capabilities:{maxTextureSize:4096},getDrawingBufferSize:v=>v.set(100,100),getPixelRatio:()=>1,
  getContext:()=>({isContextLost:()=>false}),getScissorTest:()=>false,getRenderTarget:()=>null,getViewport:v=>v.set(0,0,100,100),
  setRenderTarget(){},setScissorTest(){},setViewport(){},initTexture(){},render(value){scene=value;}};
 const get=id=>{if(!textures.has(id))textures.set(id,new THREE.DataTexture(new Uint8Array(16),2,2));return textures.get(id);};
 const gpu=createGpuUi(THREE,renderer,{dataTextures:{get},...options});let serial=0;
 const image=id=>({kind:'image',id:`n${serial++}`,asset:`data-texture://${id}`,fit:'stretch',rect:{x:0,y:0,width:10,height:10}});
 const fill=()=>({kind:'panel',id:`n${serial++}`,rect:{x:0,y:0,width:10,height:10},style:{background:[1,0,0,1]}});
 const draw=nodes=>gpu.draw({nodes,images:new Map(),batches:new Map(),scale:1,changed:true,identity:'fixture',hasText:()=>false,imageError(_n,_i,error){throw error;}});
 const visible=()=>(scene?.children??[]).filter(mesh=>mesh.visible);
 const units=mesh=>{const a=mesh.geometry.attributes.uiAxis;return Array.from({length:mesh.geometry.instanceCount},(_,i)=>a.data.array[i*a.data.stride+a.offset+2]);};
 // What each quad samples, in painter order across every draw call.
 const painted=()=>visible().flatMap(mesh=>units(mesh).map(unit=>[...textures].find(([,t])=>t===mesh.material.uniforms.uiTextures.value[unit])?.[0]??null));
 return {gpu,get,image,fill,draw,visible,units,painted};
}

test('quads that alternate between textures share one draw call and keep painter order',()=>{
 const f=fixture();try{
  const order=['a','b','a','c','b','a'];f.draw(order.map(f.image));
  assert.equal(f.gpu.metrics().draw_calls,1);assert.equal(f.visible().length,1);
  assert.deepEqual(f.units(f.visible()[0]),[0,1,0,2,1,0]);assert.deepEqual(f.painted(),order);
 }finally{f.gpu.dispose();}
});

test('a ninth texture starts the next draw call, and untextured boxes never do',()=>{
 const f=fixture();try{
  const order=[...'abcdefgh','a','i','a'];f.draw(order.flatMap(id=>[f.image(id),f.fill()]));
  assert.equal(f.gpu.metrics().draw_calls,2);assert.deepEqual(f.painted().filter((_,i)=>i%2===0),order);
  assert.deepEqual(f.visible().map(mesh=>mesh.geometry.instanceCount),[18,4]);
 }finally{f.gpu.dispose();}
});

test('unused texture units repeat the first texture and an emptied run samples none',()=>{
 const f=fixture();try{
  f.draw([f.image('a'),f.image('b')]);const mesh=f.visible()[0],bound=mesh.material.uniforms.uiTextures.value;
  assert.deepEqual(bound.map(t=>t===f.get('b')?'b':t===f.get('a')?'a':'?').join(''),'abaaaaaa');
  f.draw([]);assert.equal(f.visible().length,0);assert(bound.every(t=>t!==f.get('a')&&t!==f.get('b')));
 }finally{f.gpu.dispose();}
});

test('the shader branches once per texture unit and reads each with a constant index',()=>{
 const f=fixture();try{
  f.draw([f.image('a')]);const source=f.visible()[0].material.fragmentShader;
  assert.match(source,/uniform sampler2D uiTextures\[8\];/);
  assert.deepEqual([...source.matchAll(/texture2D\(uiTextures\[(\d)\],vUv\)/g)].map(m=>m[1]),[...'01234567']);
 }finally{f.gpu.dispose();}
});

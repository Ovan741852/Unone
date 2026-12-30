// Regression for the renderer's own routing of sprites to the resource pool: real sprites, assets, pool and image broker.
// The GPU upload/compiler boundary is a counter-only fake, not pixel proof.
import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from '../vendor/three/three.module.js';
import {createAssetCatalog} from '../shared/asset-encoding.js';
import {createImageAssetBroker} from '../shared/image-broker.js';
import {createWorldAssets} from './world-assets.js';
import {createWorldSprites} from './world-sprites.js';

const ASSET='texture://auto-cache-probe';
async function fixture(){
 const catalog=createAssetCatalog({assets:[{id:ASSET,kind:'texture2d',source:'atlas.png',encoding:{decoder:'image',format:'png',mime:'image/png'}}]});
 let loads=0,uploads=0,compiles=0;
 const broker=createImageAssetBroker(catalog,{resolveAssetUrl:asset=>asset.source,inspectImage:async()=>({format:'png',width:2,height:2}),loadImage:async()=>{loads++;return {width:2,height:2};},unusedMaxBytes:0,unusedMaxEntries:0});
 await broker.prepareScene({entities:[{id:'declared',sprite:{asset:ASSET,visible:false}}]});
 const renderer={debug:{},capabilities:{maxTextureSize:2048},initTexture(){uploads++;},compile(){compiles++;},properties:{get:()=>({currentProgram:{getUniforms(){}}})}};
 const providers={getImageAssets:()=>broker,getAssetCatalog:()=>catalog};
 const assets=createWorldAssets(THREE,{...providers,textureCache:{max_idle_bytes:16}});
 const sprites=createWorldSprites(THREE,renderer,{root:new THREE.Group(),backend:'webgl',assets,linkLoss:null,stager:null,...providers,preparing:compile=>compile()});
 const world=visible=>({frame:1,entities:{slot:{id:'slot',transform:{x:0,y:0},sprite:{asset:ASSET,visible}}}});
 const render=visible=>{assets.begin();const waiting=sprites.draw(world(visible),assets.specs());assets.cache.sweep();return !waiting;};
 assert.equal(render(true),false);await sprites.ready();assert.equal(render(true),true);assert.equal(loads,1);assert.equal(uploads,1);assert.equal(compiles,1);
 return {render,retired:()=>sprites.metrics().sprite_resources.texture_retired,entries:()=>assets.cache.metrics().entries,counts:()=>({loads,uploads,compiles}),
  dispose(){sprites.dispose();assets.clear();broker.dispose();}};
}

test('an ordinary sprite that is hidden keeps its GPU texture while there is room for it',async()=>{
 const f=await fixture();try{assert.equal(f.render(false),true);assert.equal(f.retired(),0,'16 idle bytes are allowed, which is this texture');assert.equal(f.entries(),1,'The configured physical texture controller must account for the pool owner');}finally{f.dispose();}
});

test('a scene-decoded, GPU-warmed auto sprite reappears without another pending frame',async()=>{
 const f=await fixture();try{assert.equal(f.render(false),true);assert.equal(f.render(true),true,'The ready cached appearance must be reusable in this draw, without waiting for a Promise microtask');assert.deepEqual(f.counts(),{loads:1,uploads:1,compiles:1});}finally{f.dispose();}
});

test('100 auto hide/reappear cycles preserve ready reuse without extra image, texture or program work',async()=>{
 const f=await fixture();try{for(let i=0;i<100;i++){assert(f.render(false));assert(f.render(true));}
  assert.deepEqual(f.counts(),{loads:1,uploads:1,compiles:1});assert.equal(f.entries(),1);assert.equal(f.retired(),0);
 }finally{f.dispose();}
});

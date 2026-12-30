import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from '../vendor/three/three.module.js';
import {createGpuUi} from './ui-gpu.js';
import {createAssetCatalog} from '../shared/asset-encoding.js';
import {createImageAssetBroker} from '../shared/image-broker.js';

// Actual presenter/Three objects, with no GPU, DOM, raster-quality or GC claim.
async function fixture({maxTextureSize=8,uiTextAtlasSize,bufferSize=64,atlasNow}={}){
 const images=new Map(),leases=[],closed=[],surfaces=[];let scene=null,renders=0,failPaint=false;
 const catalog=createAssetCatalog({assets:['a','b'].map(id=>({id,kind:'texture2d',source:id+'.png'}))});
 const broker=createImageAssetBroker(catalog,{resolveAssetUrl:a=>a.source,loadImage:async id=>({id,width:2,height:2,close(){closed.push(id);}}),unusedMaxBytes:0,unusedMaxEntries:0});
 for(const id of ['a','b']){const lease=broker.acquire(id);leases.push(lease);await lease.promise;images.set(id,{image:lease.image});}
 const createSurface=()=>{const canvas={width:1,height:1},context={setTransform(){},clearRect(){},save(){},restore(){},beginPath(){},rect(){},clip(){},fillText(){},getImageData(_x,_y,w,h){return {data:new Uint8ClampedArray(w*h*4)};}};canvas.getContext=()=>context;surfaces.push(canvas);return canvas;};
 const gl={isContextLost:()=>false,pixelStorei(){},texSubImage2D(){}};
 const renderer={autoClear:true,capabilities:{maxTextureSize},getDrawingBufferSize:v=>v.set(bufferSize,bufferSize),getPixelRatio:()=>1,
  getContext:()=>gl,state:{bindTexture(){}},properties:{get:texture=>({__webglTexture:texture})},getScissorTest:()=>false,getRenderTarget:()=>null,getViewport:v=>v.set(0,0,64,64),
  setRenderTarget(){},setScissorTest(){},setViewport(){},initTexture(){},render(value){scene=value;renders++;}};
 const ui=createGpuUi(THREE,renderer,{texturesPerDraw:1,createSurface,uiTextAtlasSize,...(atlasNow?{atlasNow}:{})});
 const image=id=>({kind:'image',id,asset:id,fit:'stretch',rect:{x:0,y:0,width:10,height:10}});
 // 16px wide against an 8px atlas forces the real dedicated-text path.
 const text=(value='old')=>({kind:'text',id:'label',text:value,rect:{x:0,y:25,width:25,height:25}});
 const draw=(nodes,changed=true)=>ui.draw({nodes,nodeKeys:nodes.map(n=>JSON.stringify(n)),batches:new Map(),images,scale:1,changed,identity:'fixed-font',hasText:n=>n.kind==='text',paintText(){if(failPaint)throw Error('PAINT_FAILED');},imageError(_node,_index,error){throw error;}});
 return {ui,renderer,broker,images,leases,closed,surfaces,image,text,draw,get renders(){return renders;},get meshes(){return scene?.children??[];},failPaint(){failPaint=true;},allowPaint(){failPaint=false;},
  dispose(){ui.dispose();for(const lease of leases)lease.release();broker.dispose();}};
}
const sampler=mesh=>mesh.material.uniforms.uiTextures.value[0];
function watch(texture){let count=0;texture.addEventListener('dispose',()=>count++);return ()=>count;}

test('small text starts with 1024 pages and explicit sizes are respected',async()=>{
 for(const [requested,expected] of [[undefined,1024],[2048,2048],[4096,4096]]){
  const f=await fixture({maxTextureSize:4096,uiTextAtlasSize:requested});try{
   f.draw([f.text()]);const m=f.ui.metrics();assert.equal(m.atlas_page_size,expected);assert.equal(m.atlas_page_size_requested,expected);assert.equal(m.atlas_pages,1);assert.equal(m.atlas_reserved_bytes_estimate,expected*expected*4);
   assert.equal(m.dedicated_text_bytes_estimate,0);f.renderer.capabilities.maxTextureSize=1024;f.ui.contextLost();assert.equal(f.ui.metrics().atlas_reserved_bytes_estimate,0);f.draw([f.text()]);assert.equal(f.ui.metrics().atlas_page_size,1024);
  }finally{f.dispose();}
 }
});

test('new and restored atlas pages reserve storage and upload only the painted text block',async()=>{
 const f=await fixture({maxTextureSize:4096,uiTextAtlasSize:4096});try{
  const pages=[],blocks=[];
  f.renderer.initTexture=texture=>pages.push(texture);
  f.renderer.getContext().texSubImage2D=(_target,_level,_x,_y,w,h)=>blocks.push([w,h]);
  for(let i=0;i<2;i++){
   if(i)f.ui.contextLost();
   f.draw([f.text()]);
   const page=pages[i];
   assert.deepEqual([page.image.width,page.image.height],[4096,4096]);
   assert.equal(page.image.data,null);
   assert.equal(page.source.dataReady,false);
   assert.equal(sampler(f.meshes[0]),page);
  }
  assert.notEqual(pages[0],pages[1]);
  assert.deepEqual(blocks,[[16,16],[16,16]]);
 }finally{f.dispose();}
});

test('automatic pages keep existing glyph blocks when a wide label needs a larger page',async()=>{
 const f=await fixture({maxTextureSize:4096,bufferSize:4096});try{
  const label=(id,width)=>({kind:'text',id,text:id,rect:{x:0,y:0,width,height:2}});
  const a=label('short',5),b=label('wide',33),c=label('oversized',75);
  f.draw([a]);const original=sampler(f.meshes[0]),disposed=watch(original);
  const uvs=()=>Array.from(f.meshes[0].geometry.getAttribute('uiUv').data.array.slice(4,8));
  const before=uvs();
  f.draw([a,b]);const mixed=f.ui.metrics();
  assert.deepEqual(mixed.atlas_page_sizes,[1024,2048]);
  assert.equal(mixed.atlas_reserved_bytes_estimate,20*1024*1024);
  assert.equal(mixed.text_rasters,2);assert.equal(mixed.dedicated_text_textures,0);
  assert.equal(sampler(f.meshes[0]),original);assert.deepEqual(uvs(),before);
  f.draw([a,c]);const next=f.ui.metrics();
  assert.equal(next.dedicated_text_textures,1);assert.equal(next.atlas_compactions,0);
  assert.equal(next.text_rasters,3);assert.equal(disposed(),0);
 }finally{f.dispose();}
});

test('bounded pages repack and oversized 4K text falls back to dedicated storage',async()=>{
 const f=await fixture({maxTextureSize:4096,uiTextAtlasSize:256,bufferSize:4096});try{
  const t=(id,width,height)=>({kind:'text',id,text:id,rect:{x:0,y:0,width,height}});
  // 200x200 requests exhaust the four-page cap; the fifth uses a dedicated texture.
  const nodes=Array.from({length:5},(_,i)=>t('n'+i,4.8,4.8));f.draw(nodes);
  let m=f.ui.metrics();assert.equal(m.atlas_pages,4);assert.equal(m.dedicated_text_textures,1);assert(m.dedicated_text_bytes_estimate>0);
  f.draw([t('new',4.8,4.8)]);m=f.ui.metrics();assert(m.atlas_compactions>0);assert.equal(m.dedicated_text_textures,0);
  f.draw([t('wide-4k',75,3)]);m=f.ui.metrics();assert.equal(m.dedicated_text_textures,1);assert(m.dedicated_text_bytes_estimate>3000*100*4);
 }finally{f.dispose();}
});

test('a static screen can batch spilled text after an idle page is reclaimed',async()=>{
 let clock=0;
 const f=await fixture({maxTextureSize:4096,bufferSize:4096,atlasNow:()=>clock});try{
  const label=(id,width,height)=>({kind:'text',id,text:id,rect:{x:0,y:0,width,height}});
  f.draw(Array.from({length:4},(_,i)=>label('old'+i,21,21)));
  assert.deepEqual(f.ui.metrics().atlas_page_sizes,[1024,1024,1024,1024]);
  const wide=Array.from({length:12},(_,i)=>label('wide'+i,44,3));
  clock=10;f.draw(wide);assert.equal(f.ui.metrics().dedicated_text_textures,12);
  clock=31000;f.draw(wide,false);f.draw(wide,false);
  const m=f.ui.metrics();
  assert.equal(m.dedicated_text_textures,0);assert.equal(m.draw_calls,1);
  assert.ok(m.atlas_page_sizes.includes(2048));
  f.draw(wide,false);assert.equal(f.ui.metrics().rebuilds,m.rebuilds);
 }finally{f.dispose();}
});

test('2048 pages retain small text while a 4K-wide text block uses a dedicated texture',async()=>{
 const f=await fixture({maxTextureSize:4096,uiTextAtlasSize:2048,bufferSize:4096});try{
  const label=(id,width)=>({kind:'text',id,text:id,rect:{x:0,y:0,width,height:3}});
  f.draw([label('small',5),label('wide',75)]);const m=f.ui.metrics();
  assert.equal(m.atlas_page_size,2048);assert.equal(m.atlas_pages,1);assert.equal(m.text_slots,1);
  assert.equal(m.dedicated_text_textures,1);assert(m.dedicated_text_bytes_estimate>3000*100*4);
 }finally{f.dispose();}
});

test('multiple oversized 4K text blocks count separately and retire when removed',async()=>{
 const f=await fixture({maxTextureSize:4096,uiTextAtlasSize:2048,bufferSize:4096});try{
  const label=id=>({kind:'text',id,text:id,rect:{x:0,y:0,width:75,height:3}});
  const a=label('result-title'),b=label('reward-one'),c=label('reward-two');
  f.draw([a,b,c]);let m=f.ui.metrics();assert.equal(m.atlas_pages,0);assert.equal(m.dedicated_text_textures,3);
  const bytes=m.dedicated_text_bytes_estimate,meshes=[...f.meshes],first=sampler(meshes[0]),second=sampler(meshes[1]),third=sampler(meshes[2]);
  assert(bytes>3*3000*100*4);const retired=watch(second);f.draw([a,c]);m=f.ui.metrics();
  assert.equal(m.dedicated_text_textures,2);assert.equal(m.dedicated_text_bytes_estimate,bytes*2/3);assert.equal(retired(),1);
  assert.equal(sampler(f.meshes[0]),first);assert.equal(sampler(f.meshes[1]),third);
  f.draw([]);assert.equal(f.ui.metrics().dedicated_text_bytes_estimate,0);
 }finally{f.dispose();}
});

test('dedicated text within the GPU limit uploads the same RGBA pixel format as atlas slots',async()=>{
 const f=await fixture({maxTextureSize:4096,uiTextAtlasSize:256,bufferSize:4096});try{
  f.draw([{...f.text(),rect:{x:0,y:0,width:20,height:2}}]);
  const texture=sampler(f.meshes[0]);
  assert.equal(texture.isDataTexture,true);
  assert.ok(texture.image.data instanceof Uint8ClampedArray);
  assert.equal(texture.image.data.length,texture.image.width*texture.image.height*4);
  assert.equal(texture.premultiplyAlpha,true);assert.equal(texture.flipY,false);
  assert.equal(texture.colorSpace,THREE.NoColorSpace);
 }finally{f.dispose();}
});

test('text beyond the device texture limit keeps a resizable canvas source',async()=>{
 const f=await fixture({maxTextureSize:256,uiTextAtlasSize:256,bufferSize:4096});try{
  f.draw([{...f.text(),rect:{x:0,y:0,width:20,height:2}}]);
  const texture=sampler(f.meshes[0]);
  assert.ok(texture.image.width>f.renderer.capabilities.maxTextureSize);
  assert.ok(f.surfaces.includes(texture.image));
 }finally{f.dispose();}
});

test('shrinking UI runs detach retired image/dedicated samplers while preserving active ownership',async()=>{
 const f=await fixture();try{
  f.draw([f.image('a'),f.image('b'),f.text()]);const meshes=[...f.meshes],textures=meshes.map(sampler),disposed=textures.map(watch);
  meshes[1].material.map=textures[1];
  f.draw([f.image('a')]);assert.equal(sampler(meshes[0]),textures[0]);assert.equal(meshes[0].visible,true);
  for(let i=1;i<meshes.length;i++){assert.equal(meshes[i].visible,false);assert.notEqual(sampler(meshes[i]),textures[i],'An inactive engine run must not retain retired CPU image/canvas through its sampler');}
  assert.equal(meshes[1].material.map,null);assert.deepEqual(disposed.map(read=>read()),[0,1,1]);assert.deepEqual(f.closed,[]);assert(f.leases.every(l=>l.state==='ready'));
  assert.equal(f.ui.metrics().image_textures,1);assert.equal(f.ui.metrics().dedicated_text_textures,0);
  assert.equal(f.ui.metrics().image_cache_scope,'borrowed_immediate_no_shared_cache');
 }finally{f.dispose();}
});

test('an empty UI composition clears every old sampler even when no new render call occurs',async()=>{
 const f=await fixture();try{
  f.draw([f.image('a'),f.text()]);const meshes=[...f.meshes],old=meshes.map(sampler),renders=f.renders;
  f.draw([]);assert.equal(f.renders,renders);assert.equal(f.ui.metrics().quads,0);
  for(let i=0;i<meshes.length;i++){assert.equal(meshes[i].visible,false);assert.notEqual(sampler(meshes[i]),old[i]);}
  assert.equal(f.ui.metrics().image_textures,0);assert.equal(f.ui.metrics().dedicated_text_textures,0);assert.deepEqual(f.closed,[]);
 }finally{f.dispose();}
});

test('next reuse preserves reusable geometry/materials and binds only newly live textures',async()=>{
 const f=await fixture();try{
  f.draw([f.image('a'),f.image('b'),f.text()]);const meshes=[...f.meshes],materials=meshes.map(m=>m.material),geometries=meshes.map(m=>m.geometry),old=meshes.map(sampler),retired=old.map(watch);
  f.draw([f.image('a')]);f.draw([f.image('a'),f.image('b'),f.text('new')]);
  assert.deepEqual(f.meshes,meshes);for(let i=0;i<meshes.length;i++){assert.equal(meshes[i].material,materials[i]);assert.equal(meshes[i].geometry,geometries[i]);assert.equal(meshes[i].visible,true);}
  assert.equal(sampler(meshes[0]),old[0]);assert.notEqual(sampler(meshes[1]),old[1]);assert.notEqual(sampler(meshes[2]),old[2]);assert.deepEqual(retired.map(read=>read()),[0,1,1]);assert.deepEqual(f.closed,[]);
 }finally{f.dispose();}
});

test('shared A/B/A runs detach only the hidden borrower and preserve the still-live A sampler',async()=>{
 const f=await fixture();try{
  f.draw([f.image('a'),f.image('b'),{...f.image('a'),id:'a-again'}]);const meshes=[...f.meshes],a=sampler(meshes[0]),b=sampler(meshes[1]),aDisposed=watch(a),bDisposed=watch(b);
  assert.equal(sampler(meshes[2]),a);f.draw([f.image('a')]);
  assert.equal(sampler(meshes[0]),a);assert.notEqual(sampler(meshes[2]),a);assert.equal(aDisposed(),0);assert.equal(bDisposed(),1);
  f.draw([]);assert.equal(aDisposed(),1);for(const mesh of meshes)assert.notEqual(sampler(mesh),a);assert.deepEqual(f.closed,[]);
 }finally{f.dispose();}
});

test('hidden atlas borrowers detach without evicting cached text; context loss retires the page once',async()=>{
 const f=await fixture({maxTextureSize:64});try{
  f.draw([f.text(),f.image('a'),{...f.text('second'),id:'second'}]);const meshes=[...f.meshes],page=sampler(meshes[0]),disposed=watch(page);
  assert.equal(sampler(meshes[2]),page);assert.equal(f.ui.metrics().atlas_pages,1);assert.equal(f.ui.metrics().dedicated_text_textures,0);
  f.draw([]);for(const mesh of meshes)assert.notEqual(sampler(mesh),page);assert.equal(disposed(),0);assert.equal(f.ui.metrics().text_slots,2);
  f.ui.contextLost();assert.equal(disposed(),1);assert.equal(f.ui.metrics().atlas_pages,0);f.draw([f.text('restored')]);assert.notEqual(sampler(f.meshes[0]),page);assert.equal(f.ui.metrics().atlas_pages,1);
 }finally{f.dispose();}
});

test('idle atlas pages retire individually after grace while quick return reuses cached text',async()=>{
 let clock=0;const f=await fixture({maxTextureSize:256,uiTextAtlasSize:256,bufferSize:4096,atlasNow:()=>clock});try{
  const t=id=>({kind:'text',id,text:id,rect:{x:0,y:0,width:4.8,height:4.8}}),a=t('town'),b=t('bag'),c=t('status');
  f.draw([a,b,c]);const meshes=[...f.meshes],textures=meshes.map(sampler),retired=textures.map(watch);
  let m=f.ui.metrics();assert.equal(m.atlas_pages,3);assert.equal(m.atlas_active_pages,3);
  const rasters=m.text_rasters,compactions=m.atlas_compactions;
  f.draw([a]);m=f.ui.metrics();assert.equal(m.atlas_active_pages,1);assert.equal(m.text_slots,3);
  clock=10000;f.draw([a,b]);assert.equal(sampler(f.meshes[1]),textures[1]);assert.equal(f.ui.metrics().text_rasters,rasters);
  f.draw([a]);clock=29999;f.draw([a],false);assert.equal(f.ui.metrics().atlas_pages,3);
  clock=31000;f.draw([a],false);m=f.ui.metrics();assert.equal(m.atlas_pages,2);assert.equal(m.atlas_retired_pages,1);
  assert.deepEqual(retired.map(read=>read()),[0,0,1]);assert.equal(m.text_slots,2);assert.equal(sampler(f.meshes[0]),textures[0]);
  f.draw([a,b]);assert.equal(sampler(f.meshes[1]),textures[1]);assert.equal(f.ui.metrics().text_rasters,rasters);
  f.draw([a]);clock=60999;f.draw([a],false);assert.equal(f.ui.metrics().atlas_pages,2);
  clock=62000;f.draw([a],false);m=f.ui.metrics();assert.equal(m.atlas_pages,1);assert.equal(m.atlas_retired_pages,2);
  assert.equal(m.atlas_compactions,compactions);assert.equal(m.text_rasters,rasters);assert.deepEqual(retired.map(read=>read()),[0,1,1]);
  f.draw([a,b]);assert.equal(f.ui.metrics().atlas_pages,2);assert.equal(f.ui.metrics().text_rasters,rasters+1);
 }finally{f.dispose();}
});

test('idle retirement keeps active page slots and context loss does not retire twice',async()=>{
 let clock=0;const f=await fixture({maxTextureSize:256,uiTextAtlasSize:256,bufferSize:4096,atlasNow:()=>clock});try{
  const t=id=>({kind:'text',id,text:id,rect:{x:0,y:0,width:4.8,height:4.8}}),a=t('a'),b=t('b'),c=t('c');
  f.draw([a,b,c]);const textures=f.meshes.map(sampler),retired=textures.map(watch);f.draw([a]);
  clock=30001;f.draw([a],false);assert.equal(f.ui.metrics().atlas_pages,2);
  assert.equal(f.ui.metrics().atlas_retired_pages,1,'only one page is retired per sweep');
  f.ui.contextLost();assert.deepEqual(retired.map(read=>read()),[1,1,1]);
  f.draw([a]);assert.equal(f.ui.metrics().atlas_pages,1);assert.notEqual(sampler(f.meshes[0]),textures[0]);
 }finally{f.dispose();}
});

test('a failed rebuild cannot age or retire pages from the previous complete composition',async()=>{
 let clock=0;const f=await fixture({maxTextureSize:256,uiTextAtlasSize:256,bufferSize:4096,atlasNow:()=>clock});try{
  const t=(id,text=id)=>({kind:'text',id,text,rect:{x:0,y:0,width:4.8,height:4.8}}),a=t('a'),b=t('b');
  f.draw([a,b]);const textures=f.meshes.map(sampler),retired=textures.map(watch);f.failPaint();
  assert.throws(()=>f.draw([t('a','changed')]),/PAINT_FAILED/);
  clock=60000;assert.throws(()=>f.draw([t('a','changed')]),/PAINT_FAILED/);
  assert.equal(f.ui.metrics().atlas_pages,2);assert.deepEqual(retired.map(read=>read()),[0,0]);
  f.allowPaint();f.draw([a]);assert.equal(f.ui.metrics().atlas_pages,2,'idle grace starts after a successful rebuild');
  clock=90001;f.draw([a],false);assert.equal(f.ui.metrics().atlas_pages,1);assert.deepEqual(retired.map(read=>read()),[0,1]);
 }finally{f.dispose();}
});

test('idle page disposal failure leaves the active page usable and fences reentry',async()=>{
 let clock=0;const f=await fixture({maxTextureSize:256,uiTextAtlasSize:256,bufferSize:4096,atlasNow:()=>clock});try{
  const t=id=>({kind:'text',id,text:id,rect:{x:0,y:0,width:4.8,height:4.8}}),a=t('a'),b=t('b');
  f.draw([a,b]);const active=sampler(f.meshes[0]),idle=sampler(f.meshes[1]);f.draw([a]);
  idle.addEventListener('dispose',()=>{assert.throws(()=>f.ui.contextLost(),/UI_IMAGE_RESOURCES_RETIRING/);throw Error('TEXTURE_DISPOSE_FAILED');});
  clock=30001;assert.throws(()=>f.draw([a],false),/TEXTURE_DISPOSE_FAILED/);
  assert.equal(f.ui.metrics().atlas_pages,1);assert.equal(sampler(f.meshes[0]),active);
  assert.equal(f.draw([a],false).skipped,false,'retirement guard is released after failure');
 }finally{f.dispose();}
});

test('a label wider than a page uses dedicated storage without repacking smaller live labels',async()=>{
 const f=await fixture({maxTextureSize:4096,uiTextAtlasSize:1024,bufferSize:2048});try{
  const label=(id,width)=>({...f.text(id),id,rect:{x:0,y:25,width,height:3}});
  const active=label('active',12),wide=label('wide',75);
  f.draw([active,label('retired-a',12),label('retired-b',12)]);
  const before=f.ui.metrics();
  f.draw([active,wide]);
  const after=f.ui.metrics();
  assert.equal(after.dedicated_text_textures,1);
  assert.equal(after.atlas_compactions,before.atlas_compactions);
  assert.equal(after.text_rasters,before.text_rasters+1);
 }finally{f.dispose();}
});

test('a failed dedicated text raster leaves its preceding complete sampler and texture alive',async()=>{
 const f=await fixture();try{
  f.draw([f.text()]);const mesh=f.meshes[0],before=sampler(mesh),disposed=watch(before),renders=f.renders;
  f.failPaint();assert.throws(()=>f.draw([f.text('replacement')]),/PAINT_FAILED/);
  assert.equal(f.renders,renders);assert.equal(sampler(mesh),before);assert.equal(disposed(),0);assert.equal(f.ui.metrics().dedicated_text_textures,1);
 }finally{f.dispose();}
});

for(const method of ['clear','contextLost','dispose'])test(`${method} detaches all sampler references before physical texture disposal`,async()=>{
 const f=await fixture();try{
  f.draw([f.image('a'),f.text()]);const meshes=[...f.meshes],textures=meshes.map(sampler),disposed=textures.map(watch);
  for(const texture of textures)texture.addEventListener('dispose',()=>{for(const mesh of meshes)assert.notEqual(sampler(mesh),texture,'Retirement callbacks must not observe a run still borrowing the retiring image');});
  f.ui[method]();assert.deepEqual(disposed.map(read=>read()),[1,1]);assert.equal(f.ui.metrics().image_textures,0);assert.equal(f.ui.metrics().dedicated_text_textures,0);assert.deepEqual(f.closed,[]);
  if(method!=='dispose'){f.draw([f.image('a'),f.text('restored')]);assert.equal(f.ui.metrics().image_textures,1);assert.equal(f.ui.metrics().dedicated_text_textures,1);}
 }finally{f.dispose();}
});

test('a run outgrowing its buffer frees nothing the other runs still draw with',async()=>{
 const f=await fixture();try{
  f.draw([f.image('a'),f.image('b')]);const [first,second]=f.meshes,old=first.geometry;
  // Three's dispose frees the GPU buffers of every attribute and the index of the geometry.
  const buffers=geometry=>[geometry.index,...Object.values(geometry.attributes)].map(attribute=>attribute.data??attribute);
  let freed=null;old.addEventListener('dispose',()=>{freed=buffers(old);});
  f.draw([...Array.from({length:65},(_,i)=>({...f.image('a'),id:'a'+i})),f.image('b')]);
  assert.notEqual(first.geometry,old);assert.ok(freed);assert.equal(second.visible,true);
  for(const buffer of buffers(second.geometry))assert.ok(!freed.includes(buffer),'A live run lost its quad buffer');
 }finally{f.dispose();}
});

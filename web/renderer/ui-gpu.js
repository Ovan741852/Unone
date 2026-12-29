// Official game UI on the three.js WebGL pipeline: the render pipeline's `ui`
// stage, drawn into the same frame as the world. One instanced quad shader
// draws boxes, borders, images, 9-slices, image batches and text in painter
// order. One draw call samples up to MAX_TEXTURES textures, so quads split only
// where one more would not fit: art and labels may alternate freely.
// The browser font engine rasterizes each text block once into an atlas page
// (a glyph resource, like a decoded image); every pixel on screen is drawn by
// three.js. Geometry is rebuilt only when the composition changes; unchanged
// frames submit the same draw calls again.
import {slicePatches} from '../shared/ui-geometry.mjs';
import {textPaintBounds} from '../shared/ui-presentation.mjs';
import {imageBatchSnappedRect,imageQuadCorners} from '../shared/ui-image-batch.mjs';
import {assetCatalogSpecs} from '../shared/asset-encoding.js';
import {isSuspectedContextLoss} from './link-loss.js';
import {parseUiTextAtlasSize} from './ui-text-atlas-policy.js';
import {nameTexture} from './image-fit.js';
import {imageTexture as textureOf} from './image-textures.js';
import {isPublished,perNode} from '../shared/published-nodes.mjs';
import {IMAGE_STAGE_PENDING,IMAGE_STAGE_UI,uploadStaged} from '../shared/image-staging.mjs';

const STRIDE=32,FILL=0,BORDER=1,IMAGE=2,FREE=3,MAX_PAGES=4,MAX_TEXTURES=8,ATTRIBUTES=['uiOrigin','uiAxis','uiUv','uiColor','uiBorder','uiBox','uiParams','uiClip'];
// Pixel space is the drawing buffer, y down. uiOrigin = origin.xy + x axis,
// uiAxis.xy = y axis; axes carry image-batch affine transforms and reflection.
// uiAxis.z = which of the draw call's textures the quad samples; uiAxis.w = 1
// when its colours are not premultiplied (a KTX2 block texture).
const VERTEX=`attribute vec4 uiOrigin;attribute vec4 uiAxis;attribute vec4 uiUv;attribute vec4 uiColor;attribute vec4 uiBorder;attribute vec4 uiBox;attribute vec4 uiParams;attribute vec4 uiClip;
uniform vec2 uiSize;
varying vec2 vPixel;varying vec2 vUv;varying float vTexture;varying float vStraight;varying vec4 vColor;varying vec4 vBorder;varying vec4 vBox;varying vec4 vParams;varying vec4 vClip;
void main(){vec2 corner=position.xy;vec2 pixel=uiOrigin.xy+corner.x*uiOrigin.zw+corner.y*uiAxis.xy;
vPixel=pixel;vTexture=uiAxis.z;vStraight=uiAxis.w;vUv=mix(uiUv.xy,uiUv.zw,corner);vColor=uiColor;vBorder=uiBorder;vBox=uiBox;vParams=uiParams;vClip=uiClip;
gl_Position=vec4(pixel.x/uiSize.x*2.0-1.0,1.0-pixel.y/uiSize.y*2.0,0.0,1.0);}`;
// Modes: 0 rounded fill, 1 rounded border ring (Canvas stroke on the half-width
// inset path), 2 premultiplied texture clipped to the rounded box, 3 texture
// with the rectangular clip only. Texture modes multiply the premultiplied
// sample's rgb by uiColor.rgb (an image-batch quad tint; white for every other
// image and text quad) and the whole sample by uiColor.a. Output is
// premultiplied sRGB, blended like the browser composites a 2D layer.
// GLSL ES indexes a sampler array only by a constant, so the choice is a branch.
const SAMPLE=Array.from({length:MAX_TEXTURES},(_,i)=>`${i===MAX_TEXTURES-1?'':`if(vTexture<${i}.5)`}return texture2D(uiTextures[${i}],vUv);`).join('\n ');
const FRAGMENT=`uniform sampler2D uiTextures[${MAX_TEXTURES}];
varying vec2 vPixel;varying vec2 vUv;varying float vTexture;varying float vStraight;varying vec4 vColor;varying vec4 vBorder;varying vec4 vBox;varying vec4 vParams;varying vec4 vClip;
vec4 sampled(){
 ${SAMPLE}
}
float roundedBox(vec2 p,vec4 b,float r){vec2 h=b.zw*0.5;r=clamp(r,0.0,min(h.x,h.y));vec2 q=abs(p-(b.xy+h))-h+r;return length(max(q,0.0))+min(max(q.x,q.y),0.0)-r;}
float coverage(vec4 b,float r){return clamp(0.5-roundedBox(vPixel,b,r),0.0,1.0);}
void main(){
 if(vPixel.x<vClip.x||vPixel.y<vClip.y||vPixel.x>=vClip.z||vPixel.y>=vClip.w)discard;
 float mode=vParams.z;vec4 color;
 if(mode<0.5)color=vec4(vColor.rgb,1.0)*vColor.a*coverage(vBox,vParams.x);
 else if(mode<1.5){float w=vParams.y;vec4 inner=vec4(vBox.xy+w,vBox.zw-2.0*w);
  float hole=inner.z>0.0&&inner.w>0.0?coverage(inner,max(0.0,vParams.x-w)):0.0;
  color=vec4(vBorder.rgb,1.0)*vBorder.a*coverage(vBox,vParams.x)*(1.0-hole);}
 else{color=sampled();if(vStraight>0.5)color.rgb*=color.a;color*=vec4(vColor.rgb,1.0)*vColor.a;if(mode<2.5)color*=coverage(vBox,vParams.x);}
 gl_FragColor=color*vParams.w;
}`;
const DATA_TEXTURE_ASSET='data-texture://';
const imageSize=image=>[image?.naturalWidth??image?.width,image?.naturalHeight??image?.height];
const capacityFor=n=>2**Math.ceil(Math.log2(Math.max(64,n)));
const WHITE=[1,1,1,1],NONE=[0,0,0,0],FULL_UV=[0,0,1,1];
// Raster pixels depend on the painters' inputs and local crop geometry. Absolute
// placement stays in the quad; retain the complete style conservatively.
const textRasterContent=perNode(node=>JSON.stringify([node.kind,node.text,node.placeholder,node.text_edit,glyphStyle(node.style),node.align,node.fontSize,node.lineHeight]));
// Percent-to-pixel round trips can differ by ~1e-12 even when a label has
// translated by an exact physical pixel. Normalize only the cache identity;
// painting and clipping retain their original coordinates. A 1e-7-pixel
// quantum is much smaller than a visible antialiasing phase change.
const rasterPhaseKey=value=>Math.round(value*1e7)/1e7;
// Style the quad applies itself, or boxes drawn by their own quads: never part of the glyph pixels.
const QUAD_STYLE=new Set(['opacity','background','border_color']);
// Lengths a zoomed label scales along with its box.
const LENGTH_STYLE=new Set(['font_size','padding','letter_spacing','text_shadow','border_radius','border_width']);
const glyphStyle=(style,skipLengths)=>style&&Object.fromEntries(Object.entries(style).filter(([key])=>!QUAD_STYLE.has(key)&&!(skipLengths&&LENGTH_STYLE.has(key))));
const textShape=perNode(node=>JSON.stringify([node.kind,node.text,glyphStyle(node.style,true),node.align]));
// A label in motion keeps its raster, stretched, within these zooms; at rest for this many draws it is painted anew.
const STRETCH_MIN=.55,STRETCH_MAX=1.8,STRETCH_SKEW=.06,REST_DRAWS=3;
// A page turn that needs more uploads than one frame can take shows the page before it meanwhile: past HOLD_MS a frame
// takes LATE_FACTOR times as many, past HOLD_LIMIT_MS the rest goes at once.
const FRAME_ROOM_MS=12,HOLD_MS=400,HOLD_LIMIT_MS=1500,LATE_FACTOR=3;

// What a text block is cached by where it stands, kept while the node, the target and the font are the same.
const placedText=new WeakMap();
function placedContent(node,frame,build){
 if(!isPublished(node))return build();
 const known=placedText.get(node);if(known?.frame===frame)return known.text;
 const text=build();placedText.set(node,{frame,text});return text;
}

export function createGpuUi(THREE,renderer,{available=()=>true,createSurface=()=>document.createElement('canvas'),textureCache=null,imageFit=null,getImageAssets=null,getAssetCatalog=null,dataTextures=null,uiTextAtlasSize,texturesPerDraw=MAX_TEXTURES,uploadBudgetMs=8,stager=null,atlasNow=()=>performance.now()}={}){
 const requestedAtlasSize=parseUiTextAtlasSize(uiTextAtlasSize);
 const scene=new THREE.Scene(),camera=new THREE.Camera(),size=new THREE.Vector2(),uiSize=new THREE.Vector2(1,1),viewport=new THREE.Vector4(),at=new THREE.Vector2();
 const quadPositions=new Float32Array([0,0,0,1,0,0,1,1,0,0,1,0]),quadIndex=new Uint16Array([0,1,2,0,2,3]);
 const white=new THREE.DataTexture(new Uint8Array([255,255,255,255]),1,1);white.needsUpdate=true;
 // slots: painted text by its content; lastSlots: the slot a text node showed last; motion: what it asked for last.
 const runs=[],pages=[],slots=new Map(),lastSlots=new Map(),motion=new Map(),dedicated=new Map(),imageTextures=new Map(),textureRuns=new Map();
 let data=new Float32Array(256*STRIDE),count=0,drawRuns=0,width=0,height=0,disposed=false,scratch=null,scratchContext=null,scratchTexture=null,atlasSize=0;
 let serial=0,draw=0,pacing=null,holdSince=null,holds=0,stretches=0,softUntil=null;
 let textFrame=null,rebuilds=0,rasters=0,uploads=0,compactions=0,draws=0,lastRegions=0,lastMs=null,stale=true,fitRun=0;
 const atlasIdleMs=30000,atlasSweepMs=1000;let nextAtlasSweep=0,atlasRetired=0,retryTextAfterRetirement=false;
 const sharedImages=!!(textureCache&&getImageAssets&&getAssetCatalog),imageOwners=new Map();
 let imageBroker=null,imageCatalog=null,imageSpecs=null,imageEpoch=0,retiring=false,drawing=false,imageActive=0,imageCached=0,imageBytes=0,imageBuilds=0,imageHits=0,imageIdleHits=0,imageRetired=0;
 function attemptAll(values,fn){let failure;for(const value of values)try{fn(value);}catch(error){failure??=error;}if(failure)throw failure;}
 function imageActiveState(owner,active){if(owner.active===active)return;owner.active=active;imageActive+=active?1:-1;imageCached+=active?-1:1;textureCache.pinOwner(owner,active);}
 function retireImage(owner){
  if(owner.retired)return;owner.retired=true;if(imageOwners.get(owner.id)===owner)imageOwners.delete(owner.id);
  if(owner.tracked){owner.tracked=false;textureCache.untrackOwner(owner);}stale=true;
  if(owner.counted){owner.counted=false;imageBytes-=owner.bytes;if(owner.active)imageActive--;else imageCached--;imageRetired++;}
  const texture=owner.texture,lease=owner.lease;owner.texture=owner.lease=owner.image=null;const previous=retiring;retiring=true;
  let failure;try{if(texture)retireTexture(texture);}catch(error){failure=error;}
  try{lease?.release();}catch(error){failure??=error;}finally{retiring=previous;}if(failure)throw failure;
 }
 function clearImageOwners(){
  const owners=[...imageOwners.values()],previous=retiring;retiring=true;imageEpoch++;imageOwners.clear();
  try{for(const owner of owners)if(owner.tracked){owner.tracked=false;textureCache.untrackOwner(owner);}attemptAll(owners,retireImage);}finally{retiring=previous;}
 }
 function syncImageScope(){
  if(!sharedImages)return true;const epoch=imageEpoch,catalog=getAssetCatalog();if(disposed||epoch!==imageEpoch)return false;
  const broker=getImageAssets(),specs=assetCatalogSpecs(catalog);if(disposed||epoch!==imageEpoch)return false;
  if(!broker||typeof broker.acquire!=='function')throw Error('UI_IMAGE_BROKER_REQUIRED');
  if(catalog!==imageCatalog||broker!==imageBroker){clearImageOwners();imageCatalog=catalog;imageBroker=broker;imageSpecs=specs;stale=true;}
  return true;
 }

 function material(){
  return new THREE.ShaderMaterial({vertexShader:VERTEX,fragmentShader:FRAGMENT,uniforms:{uiSize:{value:uiSize},uiTextures:{value:Array(MAX_TEXTURES).fill(white)}},
   transparent:true,depthTest:false,depthWrite:false,toneMapped:false,side:THREE.DoubleSide,blending:THREE.CustomBlending,
   blendSrc:THREE.OneFactor,blendDst:THREE.OneMinusSrcAlphaFactor,blendSrcAlpha:THREE.OneFactor,blendDstAlpha:THREE.OneMinusSrcAlphaFactor});
 }
 // Unused units repeat the first texture: no unit samples a retired one, and nothing extra is bound.
 function release(run,texture){if(run.mesh.material.map===texture)run.mesh.material.map=null;}
 function bindRun(run,textures){
  const bound=run.mesh.material.uniforms.uiTextures.value,first=textures[0]??white;let changed=false;
  for(let k=0;k<MAX_TEXTURES;k++){const next=textures[k]??first;if(bound[k]!==next){bound[k]=next;changed=true;}}
  if(!changed)return;
  for(const old of run.textures)if(!bound.includes(old)){release(run,old);const owners=textureRuns.get(old);owners?.delete(run);if(owners&&!owners.size)textureRuns.delete(old);}
  run.textures.clear();
  for(const texture of bound)if(texture!==white){run.textures.add(texture);let owners=textureRuns.get(texture);if(!owners)textureRuns.set(texture,owners=new Set());owners.add(run);}
 }
 function retireTexture(texture){
  // Reusable hidden runs must not retain a retired image/canvas. Track their
  // bindings so retirement visits only the actual owners, not every run.
  // Its unit turns white in place: the run's other textures keep their numbers.
  const owners=textureRuns.get(texture);textureRuns.delete(texture);
  if(owners)for(const run of owners){
   const bound=run.mesh.material.uniforms.uiTextures.value;run.textures.delete(texture);release(run,texture);
   for(let k=0;k<MAX_TEXTURES;k++)if(bound[k]===texture)bound[k]=white;
  }
  texture.dispose();
 }
 function runAt(i,needed){
  let r=runs[i];if(r&&r.capacity>=needed)return r;
  const capacity=capacityFor(needed),geometry=new THREE.InstancedBufferGeometry(),buffer=new THREE.InstancedInterleavedBuffer(new Float32Array(capacity*STRIDE),STRIDE,1);
  // Each geometry owns its quad attributes: disposing a geometry frees the GPU
  // buffers of all its attributes, and a vertex array bound at that moment loses them.
  buffer.setUsage(THREE.DynamicDrawUsage);geometry.setIndex(new THREE.BufferAttribute(quadIndex,1));geometry.setAttribute('position',new THREE.BufferAttribute(quadPositions,3));
  ATTRIBUTES.forEach((name,k)=>geometry.setAttribute(name,new THREE.InterleavedBufferAttribute(buffer,4,k*4)));
  if(r){r.geometry.dispose();r.mesh.geometry=geometry;Object.assign(r,{geometry,buffer,capacity});return r;}
  const mesh=new THREE.Mesh(geometry,material());mesh.frustumCulled=false;mesh.renderOrder=i;scene.add(mesh);
  r={mesh,geometry,buffer,capacity,textures:new Set()};runs[i]=r;return r;
 }

 // Uploads of one page turn, spread over frames: the first always goes, the rest while the budget lasts. Whoever is
 // refused leaves the turn incomplete, and the composition on screen stays for this frame.
 function mayUpload(){
  if(!pacing)return true;
  if(pacing.count&&(pacing.full||performance.now()>=pacing.deadline)){pacing.full=pacing.incomplete=true;return false;}
  pacing.count++;return true;
 }
 // Text atlas: shelf-packed pages, one slot per painted content, so a page shown
 // again finds its text. A label that changes alone re-rasterizes in place. A full
 // atlas gives up a page nothing on screen uses, or is repacked with only the live
 // composition; blocks larger than a page get their own texture.
 function surface(w,h){const canvas=createSurface();canvas.width=w;canvas.height=h;return canvas;}
 function configure(texture){texture.flipY=false;texture.premultiplyAlpha=true;texture.generateMipmaps=false;texture.minFilter=texture.magFilter=THREE.LinearFilter;texture.colorSpace=THREE.NoColorSpace;return texture;}
 function newPage(){
  // WebGL initializes new texture storage to zero. Each occupied slot receives
  // its own raster below, so a page needs dimensions but no CPU pixel buffer.
  const texture=configure(new THREE.DataTexture(null,atlasSize,atlasSize));
  texture.source.dataReady=false;texture.needsUpdate=true;
  try{renderer.initTexture(texture);}catch(error){texture.dispose();throw error;}
  const page={texture,size:atlasSize,shelves:[],top:0,idleSince:null};pages.push(page);return page;
 }
 // Keep cached slots for quick window toggles. Never repack or touch a page
 // used by the last successful composition; retire at most one wholly idle
 // page per sweep after the grace period. Slots on other pages stay stable.
 function retireIdleAtlasPage(){
  if(stale||retiring||disposed)return;
  const now=atlasNow();if(now<nextAtlasSweep)return;nextAtlasSweep=now+atlasSweepMs;
  const index=pages.findIndex(page=>page.idleSince!==null&&now-page.idleSince>=atlasIdleMs&&
   ![...(textureRuns.get(page.texture)??[])].some(run=>run.mesh.visible));
  if(index<0)return;
  const page=pages[index];retiring=true;
  try{
   pages.splice(index,1);
   dropPageSlots(page);
   atlasRetired++;retireTexture(page.texture);
   if(retryTextAfterRetirement){retryTextAfterRetirement=false;stale=true;}
  }finally{retiring=false;}
 }
 function dropPageSlots(page){
  for(const [key,slot]of slots)if(slot.page===page)slots.delete(key);
  for(const [key,last]of lastSlots)if(last.slot.page===page)lastSlots.delete(key);
 }
 function fit(page,w,h){
  if(w>page.size||h>page.size)return null;
  for(const s of page.shelves)if(h<=s.height&&s.height<=h*1.5+8&&s.x+w<=page.size){const x=s.x;s.x+=w+1;return {page,x,y:s.y};}
  const shelfHeight=Math.min(page.size,Math.ceil(h/4)*4);
  if(page.top+shelfHeight>page.size)return null;
  const shelf={y:page.top,height:shelfHeight,x:w+1};page.shelves.push(shelf);page.top+=shelfHeight+1;return {page,x:0,y:shelf.y};
 }
 function allocate(w,h){
  if(w>atlasSize||h>atlasSize)return null;
  for(const page of pages){const place=fit(page,w,h);if(place)return place;}
  if(pages.length>1)for(const page of pages){
   if(page.idleSince===null||page.serial===serial||w>page.size||h>page.size)continue;
   dropPageSlots(page);page.shelves=[];page.top=0;return fit(page,w,h);
  }
  return pages.length<MAX_PAGES?fit(newPage(),w,h):null;
 }
 // The raster this label showed last, stretched over its new box: only while it keeps changing by zoom or position.
 function stretched(request){
  const last=lastSlots.get(request.key),moved=motion.get(request.key);
  if(!pacing||!request.shape||!last||!moved||request.clipped||last.clipped||last.shape!==request.shape||slots.get(last.content)!==last.slot)return null;
  if(moved.content===request.content&&draw-moved.draw>=REST_DRAWS)return null;
  const a=last.node,b=request.node,k=b.font/a.font,x=b.w/a.w,y=b.h/a.h;
  if(!(k>=STRETCH_MIN&&k<=STRETCH_MAX)||Math.abs(x/k-1)>STRETCH_SKEW||Math.abs(y/k-1)>STRETCH_SKEW)return null;
  return {slot:last.slot,x:b.x+last.dx*x,y:b.y+last.dy*y,w:last.slot.w*x,h:last.slot.h*y};
 }
 function useSlot(request,slot){slot.serial=slot.page.serial=serial;request.slot=slot;}
 // A slot answers for its content only once that is painted.
 function paintSlot(slot,request){upload(slot,request);slot.content=request.content;slots.set(slot.content,slot);}
 function placeSlots(requests){
  const misses=[],missing=[];serial++;
  for(const request of requests){const slot=slots.get(request.content);if(slot)useSlot(request,slot);else misses.push(request);}
  const fresh=[];
  for(const request of misses){
   const stretch=stretched(request);
   if(stretch){request.stretch=stretch;useSlot(request,stretch.slot);stretches++;softUntil=draw+REST_DRAWS;}else fresh.push(request);
  }
  // One label that changes takes its own old slot. A page turn does not: the page before may come back.
  const turn=holdSince!==null||fresh.length>8&&fresh.length*2>requests.length,inPlace=[];
  for(const request of fresh){
   const same=slots.get(request.content);if(same){useSlot(request,same);continue;}
   const last=lastSlots.get(request.key),own=last?.slot;
   if(!turn&&own&&own.serial!==serial&&(own.content===last.content||own.content===null)&&own.roomW>=request.w&&own.roomH>=request.h){own.serial=own.page.serial=serial;inPlace.push([request,own]);continue;}
   if(!mayUpload())continue;
   const place=allocate(request.w,request.h);if(!place){missing.push(request);continue;}
   const slot={...place,w:request.w,h:request.h,roomW:request.w,roomH:request.h,content:null,serial};
   useSlot(request,slot);paintSlot(slot,request);
  }
  // Slots of the composition on screen change only once this one replaces it.
  if(!pacing?.incomplete)for(const [request,slot]of inPlace){
   slots.delete(slot.content);slot.content=null;slot.w=request.w;slot.h=request.h;useSlot(request,slot);paintSlot(slot,request);
  }
  return missing;
 }
 function dedicatedTextTexture(request){
  const {w,h}=request,canvas=surface(w,h),context=canvas.getContext('2d',{willReadFrequently:true});
  if(!context)throw Error('UI_TEXT_RASTER_UNAVAILABLE');
  context.setTransform(1,0,0,1,-request.x0,-request.y0);request.paint(context);rasters++;
  // Use the same raster and RGBA upload as an atlas slot. DOM canvas uploads
  // can round translucent glyph colors differently. Above the device limit
  // keep the canvas source so Three can downsample it before uploading.
  const limit=renderer.capabilities?.maxTextureSize??Infinity;
  const texture=w>limit||h>limit?new THREE.Texture(canvas):new THREE.DataTexture(context.getImageData(0,0,w,h).data,w,h);
  configure(texture);texture.needsUpdate=true;return texture;
 }
 // Atlas uploads rasterize into one grow-only CPU-backed scratch canvas and
 // send just that block's pixels with one texSubImage2D. The texture is bound
 // through Three's state cache and unpack state is set, never queried: every
 // gl.getParameter is a synchronous GPU round trip.
 function upload(slot,request){
  const {w,h}=request;
  if(!scratch||scratch.width<w||scratch.height<h){
   scratch=surface(Math.max(w,scratch?.width??0,256),Math.max(h,scratch?.height??0,64));
   scratchContext=scratch.getContext('2d',{willReadFrequently:true});if(!scratchContext)throw Error('UI_TEXT_RASTER_UNAVAILABLE');
  }
  const context=scratchContext;context.setTransform(1,0,0,1,0,0);context.clearRect(0,0,w,h);
  context.save();try{context.beginPath();context.rect(0,0,w,h);context.clip();context.setTransform(1,0,0,1,-request.x0,-request.y0);request.paint(context);}finally{context.restore();}rasters++;
  const pixels=context.getImageData(0,0,w,h).data,gl=renderer.getContext();
  renderer.state.bindTexture(gl.TEXTURE_2D,renderer.properties.get(slot.page.texture).__webglTexture);
  gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL,false);gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL,true);gl.pixelStorei(gl.UNPACK_ALIGNMENT,4);
  try{gl.texSubImage2D(gl.TEXTURE_2D,0,slot.x,slot.y,w,h,gl.RGBA,gl.UNSIGNED_BYTE,pixels);uploads++;}
  finally{gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL,false);}
 }
 function placeText(requests){
  if(uiTextAtlasSize===undefined){
   const largePage=Math.min(2048,renderer.capabilities?.maxTextureSize??2048);
   const needsLargePage=requests.some(({w,h})=>(w>requestedAtlasSize||h>requestedAtlasSize)&&w<=largePage&&h<=largePage);
   atlasSize=needsLargePage?largePage:Math.min(requestedAtlasSize,largePage);
  }
  let missing=placeSlots(requests);
  const live=new Set(requests.filter(r=>r.slot).map(r=>r.slot));
  if(missing.some(request=>pages.some(page=>request.w<=page.size&&request.h<=page.size))&&slots.size>live.size){
   // Repack: drop every slot this composition does not use, re-raster the rest. The pages on screen go too, so at once.
   compactions++;pacing=null;slots.clear();lastSlots.clear();for(const page of pages){page.shelves=[];page.top=0;}
   for(const request of requests)request.slot=request.stretch=undefined;missing=placeSlots(requests);
  }
  if(pacing?.incomplete)return;
  for(const request of requests)if(request.slot){
   const s=request.slot,size=s.page.size;request.texture=s.page.texture;request.uv=[s.x/size,s.y/size,(s.x+s.w)/size,(s.y+s.h)/size];
  }
  for(const request of missing){
   let own=dedicated.get(request.key);
   if(!own||own.content!==request.content){
    const previous=own;own={texture:dedicatedTextTexture(request),content:request.content,bytes:request.w*request.h*4};dedicated.set(request.key,own);if(previous)retireTexture(previous.texture);uploads++;}
   request.texture=own.texture;request.uv=FULL_UV;request.dedicated=true;
  }
  for(const [key,own]of dedicated)if(!missing.some(r=>r.key===key)){dedicated.delete(key);retireTexture(own.texture);}
  // A static screen can outlive the old pages that forced its text to spill.
  retryTextAfterRetirement=pages.length===MAX_PAGES&&missing.some(request=>request.w<=atlasSize&&request.h<=atlasSize);
 }
 function imageTexture(id,image,used,created,promoted){
  if(!sharedImages){used.add(image);let texture=imageTextures.get(image);if(!texture){if(!mayUpload())return white;texture=configure(textureOf(THREE,image));texture.needsUpdate=true;imageTextures.set(image,texture);}return texture;}
  if(retiring||disposed)throw Error('UI_IMAGE_RESOURCES_RETIRED');
  let owner=imageOwners.get(id);
  if(owner&&(owner.lease.state!=='ready'||owner.lease.image!==image)){retireImage(owner);owner=null;}
  if(!owner){
   if(imageSpecs.get(id)?.kind!=='texture2d')throw Error('UI_IMAGE_ASSET_INVALID');
   if(pacing?.full)return white;
   // Decoded off this thread while the page before stays; where nothing may wait the <img> goes as it is.
   const staged=pacing&&pacing.deadline!==Infinity?stager?.take(image,IMAGE_STAGE_UI)??null:null;
   if(staged===IMAGE_STAGE_PENDING){pacing.incomplete=true;return white;}
   if(!mayUpload()){staged?.close();return white;}
   const epoch=imageEpoch;owner={id,lease:null,texture:null,image,bytes:0,active:true,tracked:false,counted:false,retired:false};
   try{
    owner.lease=imageBroker.acquire(id);if(owner.lease.state!=='ready'||owner.lease.image!==image)throw Error('UI_IMAGE_LEASE_NOT_READY_OR_CHANGED');
    const [w,h]=imageSize(image),bytes=image.ktx2?image.bytes:w*h*4;if(!Number.isSafeInteger(bytes)||bytes<=0)throw Error('UI_IMAGE_DIMENSIONS_INVALID');owner.bytes=bytes;
    owner.texture=configure(nameTexture(textureOf(THREE,image),id));owner.texture.needsUpdate=true;
    if(staged)uploadStaged(owner.texture,staged,texture=>renderer.initTexture(texture));else renderer.initTexture(owner.texture);
    if(disposed||retiring||epoch!==imageEpoch)throw Error('UI_IMAGE_RESOURCE_CANCELLED');
    textureCache.trackOwner(owner,{assetId:id,bytes:()=>owner.bytes,loading:()=>false,retire:()=>retireImage(owner)});owner.tracked=true;
    imageOwners.set(id,owner);owner.counted=true;imageActive++;imageBytes+=bytes;imageBuilds++;created.push(owner);
   }catch(error){try{retireImage(owner);}catch{/* retain the preparation error */}throw error;}
  }else if(!used.has(owner)){imageHits++;if(!owner.active){imageIdleHits++;promoted.push(owner);imageActiveState(owner,true);}}
  if(!used.has(owner))textureCache.touchOwner(owner);used.add(owner);return owner.texture;
 }

 // Remembers where each label's raster sits in its box, and lays the stretched ones over theirs.
 function noteText(requests){
  const keys=new Set();
  for(const request of requests){
   const {key,slot,stretch}=request,before=motion.get(key);keys.add(key);
   if(before?.content!==request.content)motion.set(key,{content:request.content,draw});
   if(stretch){const quad=request.quad;quad.origin=[stretch.x,stretch.y];quad.axisX=[stretch.w,0];quad.axisY=[0,stretch.h];}
   else if(slot)lastSlots.set(key,{slot,content:slot.content,shape:request.shape,clipped:request.clipped,node:request.node,dx:request.x0-request.node.x,dy:request.y0-request.node.y});
   else lastSlots.delete(key);
  }
  for(const key of motion.keys())if(!keys.has(key)){motion.delete(key);lastSlots.delete(key);}
 }
 function rebuild(context){
  const started=performance.now(),{nodes,batches,images,scale,paintText,hasText,imageError,identity}=context,W=width,H=height,unit=H/100;
  const prims=[],requests=[],ids=new Map(),usedImages=new Set(),created=[],promoted=[],epoch=imageEpoch,screen=[0,0,W,H];
  try{
  // One object per target size, scale and font: a text block placed for it keeps its key.
  if(textFrame?.identity!==identity||textFrame.W!==W||textFrame.H!==H||textFrame.scale!==scale)textFrame={identity,W,H,scale};
  const clipOf=c=>c?[c.x*W/100,(100-c.y-c.height)*H/100,(c.x+c.width)*W/100,(100-c.y)*H/100]:screen;
  const meet=(a,b)=>[Math.max(a[0],b[0]),Math.max(a[1],b[1]),Math.min(a[2],b[2]),Math.min(a[3],b[3])];
  // A file's decoded image, or a runtime data texture's (data-texture://<id>).
  const source=asset=>{
   if(asset.startsWith(DATA_TEXTURE_ASSET)){const texture=dataTextures?.get(asset.slice(DATA_TEXTURE_ASSET.length));return texture?{image:texture.image,texture}:null;}
   const entry=images.get(asset);return entry?.image?{image:entry.image,texture:null}:null;
  };
  // Copy only the given fields over the defaults; a spread would build a second object per quad.
  const rect=(x,y,w,h,extra)=>{const p={origin:[x,y],axisX:[w,0],axisY:[0,h],uv:FULL_UV,color:WHITE,border:NONE,box:[x,y,w,h],radius:0,width:0,opacity:1,mode:undefined,texture:undefined,text:undefined,clip:undefined};
   for(const key in extra)p[key]=extra[key];prims.push(p);};
  function image(node,x,y,w,h,radius,opacity,clip){
   const entry=source(node.asset);if(!entry)return;
   const pad=node.style?.padding??{},left=(pad.left??0)*unit,top=(pad.top??0)*unit;
   const cw=Math.max(0,w-left-(pad.right??0)*unit),ch=Math.max(0,h-top-(pad.bottom??0)*unit);if(!cw||!ch)return;
   const [iw,ih]=imageSize(entry.image),texture=entry.texture??imageTexture(node.asset,entry.image,usedImages,created,promoted),cx=x+left,cy=y+top,inner=meet(clip,[cx,cy,cx+cw,cy+ch]);
   const quad=(dx,dy,dw,dh,uv)=>rect(dx,dy,dw,dh,{mode:IMAGE,texture,uv,box:[x,y,w,h],radius,opacity,clip:inner});
   try{
    if(node.slice){
     if(node.fit&&node.fit!=='stretch')throw Error('UI_SLICE_FIT_CONFLICT: omit fit or use stretch');
     for(const [s,d]of slicePatches(node.slice,iw,ih,cw,ch,H))quad(cx+d.x,cy+d.y,d.width,d.height,[s.x/iw,s.y/ih,(s.x+s.width)/iw,(s.y+s.height)/ih]);
    }else if(node.fit==='stretch')quad(cx,cy,cw,ch,FULL_UV);
    else{const k=node.fit==='cover'?Math.max(cw/iw,ch/ih):Math.min(cw/iw,ch/ih);quad(cx+(cw-iw*k)/2,cy+(ch-ih*k)/2,iw*k,ih*k,FULL_UV);}
   }catch(error){imageError(node,null,error);}
  }
  function imageBatch(node,clip){
   const instance=batches.get(node),t=instance.transform,stage=meet(clip,clipOf(instance.clip));
   const point=(sx,sy)=>[(t.a*sx+t.c*sy+t.tx)*W/100,H-(t.b*sx+t.d*sy+t.ty)*H/100];
   instance.definition.quads.forEach((q,i)=>{
    const entry=source(q.asset);if(!entry)return;
    const [iw,ih]=imageSize(entry.image),s=q.source,r=q.rect;
    if(s&&(s.x+s.width>iw+1e-6||s.y+s.height>ih+1e-6)){imageError(node,i,Error(`UI_SLICE_BOUNDS: source exceeds image ${iw}x${ih}`));return;}
    let origin,axisX,axisY;
    if(instance.pixelSnap){const snapped=imageBatchSnappedRect(instance,r,W,H);if(!snapped.width||!snapped.height)return;origin=[snapped.x,snapped.y];axisX=[snapped.width,0];axisY=[0,snapped.height];}
    else{const c=q.transform?imageQuadCorners(q):null,tl=c?point(c[6],c[7]):point(r.x,r.y+r.height),tr=c?point(c[4],c[5]):point(r.x+r.width,r.y+r.height),bl=c?point(c[0],c[1]):point(r.x,r.y);origin=tl;axisX=[tr[0]-tl[0],tr[1]-tl[1]];axisY=[bl[0]-tl[0],bl[1]-tl[1]];}
    prims.push({mode:FREE,origin,axisX,axisY,uv:s?[s.x/iw,s.y/ih,(s.x+s.width)/iw,(s.y+s.height)/ih]:FULL_UV,color:q.tint?[q.tint[0],q.tint[1],q.tint[2],q.opacity??1]:[1,1,1,q.opacity??1],border:NONE,box:[0,0,0,0],radius:0,width:0,opacity:1,clip:stage,texture:entry.texture??imageTexture(q.asset,entry.image,usedImages,created,promoted)});
   });
  }
  function text(node,x,y,w,h,radius,opacity,clip,bounds){
   const x0=Math.max(Math.floor(bounds.x),Math.floor(clip[0]),0),y0=Math.max(Math.floor(bounds.y),Math.floor(clip[1]),0);
   const x1=Math.min(Math.ceil(bounds.x+bounds.width),Math.ceil(clip[2]),W),y1=Math.min(Math.ceil(bounds.y+bounds.height),Math.ceil(clip[3]),H);
   if(x1<=x0||y1<=y0)return;
   const n=(ids.get(node.id)??0)+1;ids.set(node.id,n);
   const clipped=x0>Math.floor(bounds.x)||y0>Math.floor(bounds.y)||x1<Math.ceil(bounds.x+bounds.width)||y1<Math.ceil(bounds.y+bounds.height);
   const request={key:n>1?`${node.id}\u0000${n}`:node.id,x0,y0,clipped,shape:node.kind==='text_input'?null:identity+textShape(node),node:{x,y,w,h,font:node.style?.font_size??node.fontSize??1},w:x1-x0,h:y1-y0,
    content:placedContent(node,textFrame,()=>`${identity}${textRasterContent(node)}${rasterPhaseKey(x-x0)},${rasterPhaseKey(y-y0)},${w},${h},${x1-x0},${y1-y0},${W},${H},${scale}`),
    paint:target=>paintText(target,node,{x,y,width:w,height:h,viewportHeight:H},scale)};
   requests.push(request);
   rect(x0,y0,x1-x0,y1-y0,{mode:node.style?.text_shadow?FREE:IMAGE,text:request,box:[x,y,w,h],radius,opacity,clip});request.quad=prims[prims.length-1];
  }
  for(let index=0;index<nodes.length;index++){
   const node=nodes[index];if(node.kind==='input_region')continue;
   const clip=clipOf(node.clip);
   if(node.kind==='image_batch'){imageBatch(node,clip);continue;}
   const r=node.rect,x=r.x*W/100,y=(100-r.y-r.height)*H/100,w=r.width*W/100,h=r.height*H/100,style=node.style;
   const opacity=style?.opacity??1,bounds=textPaintBounds(style,{x,y,width:w,height:h,viewportHeight:H});
   if(opacity<=0||bounds.x>=clip[2]||bounds.x+bounds.width<=clip[0]||bounds.y>=clip[3]||bounds.y+bounds.height<=clip[1])continue;
   const radius=(style?.border_radius??0)*unit;
   if(style?.background)rect(x,y,w,h,{mode:FILL,color:style.background,radius,opacity,clip});
   if(node.kind==='image')image(node,x,y,w,h,radius,opacity,clip);
   else if(hasText(node))text(node,x,y,w,h,radius,opacity,clip,bounds);
   const border=Math.min((style?.border_width??0)*unit,w,h);
   if(border>0)rect(x,y,w,h,{mode:BORDER,border:style.border_color??WHITE,radius,width:border,opacity,clip});
  }
  placeText(requests);
  if(disposed||retiring||epoch!==imageEpoch)throw Error('UI_IMAGE_RESOURCE_CANCELLED');
  if(pacing?.incomplete)return false;
  noteText(requests);
  for(const [image,texture]of imageTextures)if(!usedImages.has(image)){imageTextures.delete(image);retireTexture(texture);}
  // Pack quads in painter order; a draw call ends only where its texture units run out.
  if(data.length<prims.length*STRIDE)data=new Float32Array(capacityFor(prims.length)*STRIDE);
  const groups=[],activeAtlasPages=new Set();let group=null;count=0;
  for(const p of prims){
   const texture=p.text?p.text.texture:p.texture;if(p.text&&!texture)continue;
   if(p.text&&p.text.slot?.page?.texture===texture)activeAtlasPages.add(p.text.slot.page);
   let unit=texture&&group?group.textures.indexOf(texture):0;
   if(!group||(unit<0&&group.textures.length>=texturesPerDraw)){group={textures:[],start:count,count:0};groups.push(group);unit=texture?-1:0;}
   if(unit<0){unit=group.textures.length;group.textures.push(texture);}
   if(imageFit?.active&&p.texture)imageFit.ui(p.texture,p.axisX,p.axisY,p.uv);
   // A block texture was uploaded as the file stores it: bottom row first, colours not premultiplied.
   const blocks=p.texture?.isCompressedTexture===true;
   const uv=p.text?p.text.uv:blocks?[p.uv[0],1-p.uv[1],p.uv[2],1-p.uv[3]]:p.uv,o=count*STRIDE,c=p.color,b=p.border,box=p.box,clip=p.clip;
   // Write the 32 floats in place: an array literal per quad was most of this loop's garbage.
   const d=data;
   d[o]=p.origin[0];d[o+1]=p.origin[1];d[o+2]=p.axisX[0];d[o+3]=p.axisX[1];d[o+4]=p.axisY[0];d[o+5]=p.axisY[1];d[o+6]=unit;d[o+7]=blocks?1:0;
   d[o+8]=uv[0];d[o+9]=uv[1];d[o+10]=uv[2];d[o+11]=uv[3];d[o+12]=c[0];d[o+13]=c[1];d[o+14]=c[2];d[o+15]=c[3];
   d[o+16]=b[0];d[o+17]=b[1];d[o+18]=b[2];d[o+19]=b[3];d[o+20]=box[0];d[o+21]=box[1];d[o+22]=box[2];d[o+23]=box[3];
   d[o+24]=p.radius;d[o+25]=p.width;d[o+26]=p.mode;d[o+27]=p.opacity;d[o+28]=clip[0];d[o+29]=clip[1];d[o+30]=clip[2];d[o+31]=clip[3];
   group.count++;count++;
  }
  groups.forEach((g,i)=>{const r=runAt(i,g.count);r.buffer.array.set(data.subarray(g.start*STRIDE,(g.start+g.count)*STRIDE));
   r.buffer.clearUpdateRanges();r.buffer.addUpdateRange(0,g.count*STRIDE);r.buffer.needsUpdate=true;
   r.geometry.instanceCount=g.count;bindRun(r,g.textures);r.mesh.visible=g.count>0;});
  for(let i=groups.length;i<runs.length;i++){bindRun(runs[i],[]);runs[i].mesh.visible=false;}
  for(const owner of imageOwners.values())if(owner.active&&!usedImages.has(owner))imageActiveState(owner,false);
  const atlasTime=atlasNow();
  for(const page of pages){if(activeAtlasPages.has(page))page.idleSince=null;else if(page.idleSince===null)page.idleSince=atlasTime;}
  drawRuns=groups.length;lastRegions=prims.length;lastMs=performance.now()-started;rebuilds++;stale=false;return true;
  }catch(error){stale=true;try{attemptAll(created,retireImage);}catch{}try{attemptAll(promoted,owner=>{if(!owner.retired)imageActiveState(owner,false);});}catch{}throw error;}
 }

 function clear(){
  if(retiring)throw Error('UI_IMAGE_RESOURCES_RETIRING');const oldRuns=runs.splice(0),oldPages=pages.splice(0),oldDedicated=[...dedicated.values()],oldImages=[...imageTextures.values()];dedicated.clear();imageTextures.clear();slots.clear();lastSlots.clear();motion.clear();softUntil=holdSince=null;
  retiring=true;let failure;try{for(const r of oldRuns){bindRun(r,[]);scene.remove(r.mesh);}textureRuns.clear();
   try{clearImageOwners();}catch(error){failure??=error;}
   for(const [values,fn]of [[oldRuns,r=>{try{r.geometry.dispose();}finally{r.mesh.material.dispose();}}],[oldPages,p=>retireTexture(p.texture)],[oldDedicated,p=>retireTexture(p.texture)],[oldImages,retireTexture]])try{attemptAll(values,fn);}catch(error){failure??=error;}
  }finally{retiring=false;imageCatalog=imageBroker=imageSpecs=null;scratchTexture?.dispose();scratchTexture=null;count=drawRuns=0;width=height=atlasSize=0;nextAtlasSweep=0;retryTextAfterRetirement=false;stale=true;}if(failure)throw failure;
 }
 return {
  // Drawing-buffer pixels the UI lays out against, and the CSS->device scale.
  target(){if(disposed||!available()||renderer.getContext().isContextLost())return null;renderer.getDrawingBufferSize(size);return {width:size.x,height:size.y,scale:renderer.getPixelRatio()};},
  showsDataTextures:!!dataTextures,showsKtx2:true,
  draw(context){
   if(retiring)throw Error('UI_IMAGE_RESOURCES_RETIRING');
   if(drawing)throw Error('UI_DRAW_REENTRANT');if(disposed)return {skipped:true,regions:0};drawing=true;
   try{
   const enteredEpoch=imageEpoch;if(!available()||renderer.getContext().isContextLost()||disposed||enteredEpoch!==imageEpoch)return {skipped:true,regions:0};
   if(!syncImageScope())return {skipped:true,regions:0};const epoch=imageEpoch;
   renderer.getDrawingBufferSize(size);
   if(disposed||epoch!==imageEpoch)return {skipped:true,regions:0};
   if(!atlasSize)atlasSize=Math.min(requestedAtlasSize,renderer.capabilities?.maxTextureSize??2048);
   if(imageFit&&fitRun!==imageFit.run){fitRun=imageFit.run;stale=true;}
   draw++;let held=false;const resized=size.x!==width||size.y!==height;
   if(softUntil!==null&&draw>softUntil){softUntil=null;stale=true;}
   if(context.changed||stale||resized){
    const now=performance.now();
    // Only a running game's own frames may be paced: a stepped or first frame shows exactly its composition.
    const mayHold=context.paced===true&&count>0&&!resized&&(holdSince===null||now-holdSince<HOLD_LIMIT_MS);
    // What the game has used of this frame already is not there for uploads.
    const used=Number.isFinite(context.frameStart)?Math.max(0,now-context.frameStart):0,room=Math.max(uploadBudgetMs/4,Math.min(uploadBudgetMs,FRAME_ROOM_MS-used));
    const budget=holdSince!==null&&now-holdSince>HOLD_MS?uploadBudgetMs*LATE_FACTOR:room;
    pacing=context.paced===true?{deadline:mayHold?now+budget:Infinity,count:0,full:false,incomplete:false}:null;
    width=size.x;height=size.y;uiSize.set(width,height);
    try{held=!rebuild(context);}finally{pacing=null;}
    if(held){holds++;holdSince??=now;}else holdSince=null;
   }
   if(count){
    const autoClear=renderer.autoClear,test=renderer.getScissorTest(),target=renderer.getRenderTarget();renderer.getViewport(viewport);
    try{renderer.autoClear=false;renderer.setRenderTarget(null);renderer.setScissorTest(false);renderer.setViewport(0,0,width/renderer.getPixelRatio(),height/renderer.getPixelRatio());renderer.render(scene,camera);draws++;}
    // A UI program that failed to link with empty logs: skip while the renderer waits for the loss (link-loss.js).
    catch(error){if(!isSuspectedContextLoss(error))throw error;try{renderer.resetState?.();}catch{/* the skip stands */}return {skipped:true,regions:0};}
    finally{renderer.setRenderTarget(target);renderer.setViewport(viewport);renderer.setScissorTest(test);renderer.autoClear=autoClear;}
   }
   if(disposed||epoch!==imageEpoch)return {skipped:true,regions:0};
   retireIdleAtlasPage();
   return {skipped:false,held,regions:lastRegions,cpu_ms:lastMs};
   }finally{drawing=false;}
  },
  contextLost(){
   // This shared one-pixel texture survives clear(). Detach Three's old
   // disposal listener before a restored context can own another texture.
   try{clear();}finally{white.dispose();white.needsUpdate=true;}
  },
  clear,
   dispose(){if(disposed)return;if(retiring)throw Error('UI_IMAGE_RESOURCES_RETIRING');disposed=true;try{clear();}finally{white.dispose();}},
  metrics:()=>({backend:'three.js',quads:count,draw_calls:drawRuns,rebuilds,last_rebuild_ms:lastMs,text_rasters:rasters,atlas_uploads:uploads,atlas_compactions:compactions,text_stretches:stretches,held_draws:holds,
    atlas_pages:pages.length,atlas_active_pages:pages.filter(page=>page.idleSince===null).length,atlas_retired_pages:atlasRetired,atlas_idle_grace_ms:atlasIdleMs,atlas_page_size:atlasSize,atlas_page_size_requested:requestedAtlasSize,atlas_page_sizes:pages.map(page=>page.size),atlas_reserved_bytes_estimate:pages.reduce((sum,page)=>sum+page.size*page.size*4,0),text_slots:slots.size,dedicated_text_textures:dedicated.size,dedicated_text_bytes_estimate:[...dedicated.values()].reduce((sum,own)=>sum+own.bytes,0),image_textures:sharedImages?imageOwners.size:imageTextures.size,submits:draws,
    image_cache_scope:sharedImages?'shared_texture_cache_with_broker_lease':'borrowed_immediate_no_shared_cache',image_active_owners:imageActive,image_cached_owners:imageCached,image_bytes_estimate:imageBytes,image_texture_builds:imageBuilds,image_cache_hits:imageHits,image_idle_hits:imageIdleHits,image_owners_retired:imageRetired,image_epoch:imageEpoch}),
 };
}

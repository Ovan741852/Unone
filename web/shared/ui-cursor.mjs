import {DRAW_COMPLETED,DRAW_SKIPPED} from './player-completion.mjs';
import {refuseKtx2Image} from './ktx2-images.mjs';
const invalid=()=>{throw Error('UI_CURSOR_INVALID: explicit kind, image pixels and in-image hotspot required');};
const IMAGE_FIELDS=['kind','asset','width','height','hotspot_x','hotspot_y','filter','size','source','rotation','scale_x','scale_y','offset_x','offset_y'];
const within=(value,most)=>Number.isFinite(value)&&Math.abs(value)<=most;
const crop=source=>source!==null&&typeof source==='object'&&Object.keys(source).length===4&&[source.x,source.y,source.width,source.height].every(Number.isFinite)
 &&source.x>=0&&source.y>=0&&source.width>0&&source.height>0;
export function validateCursor(cursor){
 if(cursor==null)return {kind:'default'};
 if(typeof cursor!=='object'||Array.isArray(cursor))invalid();
 const image=cursor.kind==='image',keys=image?IMAGE_FIELDS:['kind'];
 if(Object.keys(cursor).some(key=>!keys.includes(key))||!['default','hidden','image'].includes(cursor.kind))invalid();
 if(image){
  if(typeof cursor.asset!=='string'||!/^(texture|asset):\/\//.test(cursor.asset)||cursor.asset.trim()!==cursor.asset||cursor.asset.length>512)invalid();
  if(![cursor.width,cursor.height,cursor.hotspot_x,cursor.hotspot_y].every(Number.isSafeInteger)
   ||cursor.width<1||cursor.height<1||cursor.width>512||cursor.height>512||cursor.hotspot_x<0||cursor.hotspot_y<0
   ||cursor.hotspot_x>=cursor.width||cursor.hotspot_y>=cursor.height||!['nearest','linear'].includes(cursor.filter))invalid();
  if(cursor.size!==undefined&&!(cursor.size>=.5&&cursor.size<=25))invalid();
  if(!Number.isFinite(cursor.rotation??0)||!within(cursor.scale_x??1,4)||!within(cursor.scale_y??1,4)||!within(cursor.offset_x??0,512)||!within(cursor.offset_y??0,512)||(cursor.source!==undefined&&!crop(cursor.source)))invalid();
 }
 return {...cursor};
}

// Drawing-buffer pixels for each declared one: `size` is the picture's height in percent of the stage's.
const unit=(cursor,stage)=>cursor.size===undefined?1:cursor.size/100*stage/cursor.height;
export function cursorRect(cursor,point,stage){
 const k=unit(cursor,stage);
 return {x:point.x-cursor.hotspot_x*k,y:point.y-cursor.hotspot_y*k,width:cursor.width*k,height:cursor.height*k};
}

export function loadCursorImage(url){
 return new Promise((resolve,reject)=>{const image=new Image();image.onload=()=>resolve(image);
  image.onerror=()=>reject(Error('UI_CURSOR_ASSET_FAILED: '+url));image.src=url;});
}

// The layer holds nothing but the picture and is moved, turned and stretched by its CSS transform: a pointer that moves or
// changes its pose draws nothing, and what lies under it is not composed anew over the whole page.
// surface: the canvas whose drawing-buffer pixels the cursor is measured in, where that is not the target the pointer moves over.
export function createUiCursorHost({target,surface=()=>target,layer,focus=globalThis.window,loadImage,getImageAssets,onError=error=>{throw error;}}){
 if(getImageAssets!==undefined&&typeof getImageAssets!=='function')throw Error('UI_CURSOR_IMAGE_PROVIDER_INVALID');
 const context=layer.getContext('2d');if(!context)throw Error('UI_CURSOR_CANVAS_UNAVAILABLE');
 const previous=target.style.cursor,images=new Map(),readyWaiters=new Set();let spec={kind:'default'},pointer=null,disposed=false,visible=false,rect=null;
 Object.assign(layer.style,{position:'fixed',left:'0',top:'0',display:'none',pointerEvents:'none',zIndex:'2147483000'});
 let painted=null; // the picture on the layer, and which part of it at what size
 // A new canvas is 300×150. The layer has a buffer only while an image cursor is declared and has been shown.
 function release(){painted=null;if(layer.width!==1||layer.height!==1){layer.width=1;layer.height=1;}}
 release();
 function restore(){if(target.style.cursor==='none')target.style.cursor=previous;}
 function conceal(){if(visible)layer.style.display='none';visible=false;rect=null;}
 function hide(){conceal();restore();}
 function own(){if(target.style.cursor!=='none')target.style.cursor='none';}
 // The target's CSS rectangle is read again only after a resize, scroll, pointer entry or a new
 // drawing-buffer size, not on every frame (each read can force a synchronous layout).
 let layout=null;const invalidate=()=>{layout=null;};
 const observer=typeof globalThis.ResizeObserver==='function'?new globalThis.ResizeObserver(invalidate):null;observer?.observe(target);
 focus?.addEventListener('resize',invalidate);focus?.addEventListener('scroll',invalidate,{passive:true,capture:true});
 function retire(asset,entry){entry.retired=true;if(painted&&painted.image===entry.image)painted=null;entry.lease?.release();entry.lease=null;entry.image=null;if(images.get(asset)===entry)images.delete(asset);}
 // A phone has no use for the picture: without a mouse on the device it is fetched when one appears.
 const expected=()=>pointer!==null||globalThis.matchMedia?.('(any-hover: hover)')?.matches!==false;
 function resource(asset){
  const broker=getImageAssets?.()??null;
  let entry=images.get(asset);if(entry&&entry.broker===broker)return entry;if(entry)retire(asset,entry);
  entry={image:null,error:false,broker,retired:false,lease:null};images.set(asset,entry);
  const current=()=>!disposed&&!entry.retired&&images.get(asset)===entry;
  const failed=error=>{if(!current()||entry.error)return;entry.error=true;try{if(spec.kind==='image'&&spec.asset===asset){hide();onError(error);}}finally{notifyReady();}};
  if(broker){
   const adopt=()=>{if(!current())return;const lease=entry.lease;if(lease.state==='error')throw lease.error??Error('UI_CURSOR_ASSET_FAILED: '+asset);if(lease.state!=='ready'||!lease.image)throw Error('UI_CURSOR_ASSET_NOT_READY: '+asset);entry.image=refuseKtx2Image(lease.image,asset,'the cursor');if(spec.kind==='image'&&spec.asset===asset)renderAndNotify();};
   try{entry.lease=broker.acquire(asset);if(entry.lease.state==='ready'){if(!entry.lease.image)throw Error('UI_CURSOR_ASSET_NOT_READY: '+asset);entry.image=refuseKtx2Image(entry.lease.image,asset,'the cursor');}
    else if(entry.lease.state==='error'){entry.lease.promise.catch(()=>{});failed(entry.lease.error??Error('UI_CURSOR_ASSET_FAILED: '+asset));}
    else entry.lease.promise.then(adopt).catch(failed);
   }catch(error){failed(error);}return entry;
  }
  let loading;try{loading=loadImage(asset);}catch(error){entry.error=true;hide();onError(error);return entry;}
  Promise.resolve(loading).then(image=>{
   if(!current())return;entry.image=image;if(spec.kind==='image'&&spec.asset===asset)renderAndNotify();
  }).catch(failed);
  return entry;
 }
 function box(){
  const {width,height}=surface();
  if(!layout||layout.width!==width||layout.height!==height)layout={css:target.getBoundingClientRect(),width,height};
  return layout;
 }
 // Where the pointer is on the target, in drawing-buffer pixels; null outside it.
 function pointed({css,width,height}){
  if(!pointer||css.width<=0||css.height<=0||width<=0||height<=0)return null;
  const x=(pointer.x-css.left)*width/css.width,y=(pointer.y-css.top)*height/css.height;
  return x<0||y<0||x>=width||y>=height?null:{x,y};
 }
 // Declared pixels are drawn as they are. A picture whose size follows the stage is drawn at the size it is seen, so that
 // the page does not have to make a large one small.
 function seen({css,height}){
  if(spec.size===undefined)return {width:spec.width,height:spec.height};
  const k=unit(spec,height)*css.height/height*(globalThis.devicePixelRatio||1);
  return {width:Math.max(1,Math.round(spec.width*k)),height:Math.max(1,Math.round(spec.height*k))};
 }
 // False, and reported once, where the declared part is not in the picture.
 function paint(entry,{width,height}){
  const {image}=entry,{filter,source}=spec,part=source?[source.x,source.y,source.width,source.height]:null,key=[width,height,filter,part].join();
  if(painted?.image===image&&painted.key===key)return true;
  if(part&&(part[0]+part[2]>image.width||part[1]+part[3]>image.height)){
   if(entry.refused!==key){entry.refused=key;hide();onError(Error(`UI_CURSOR_SOURCE_BOUNDS: ${part.join(' ')} is not in ${spec.asset} (${image.width}x${image.height})`));}
   return false;
  }
  if(layer.width!==width||layer.height!==height){layer.width=width;layer.height=height;}else context.clearRect(0,0,width,height);
  context.imageSmoothingEnabled=filter==='linear';context.imageSmoothingQuality='high'; // a size write also resets the 2D state
  context.drawImage(image,...(part??[]),0,0,width,height);
  layer.style.imageRendering=filter==='linear'?'auto':'pixelated';painted={image,key};return true;
 }
 // On whole pixels of the screen, as the system's own pointer moves, so that a picture at rest stays sharp.
 function place({css,width,height},drawn){
  const dense=globalThis.devicePixelRatio||1,x=Math.round(pointer.x*dense)/dense,y=Math.round(pointer.y*dense)/dense;
  const {hotspot_x,hotspot_y,rotation=0,scale_x=1,scale_y=1,offset_x=0,offset_y=0}=spec;
  const k=unit(spec,height),across=spec.width/drawn.width,down=spec.height/drawn.height,left=Math.round(hotspot_x/across),top=Math.round(hotspot_y/down);
  const right=k*css.width/width,below=k*css.height/height; // the page's pixels for a declared one
  const [wide,tall]=spec.size===undefined?[right,below]:[1/dense,1/dense]; // the page's pixels for one of the layer
  layer.style.transformOrigin=`${left}px ${top}px`;
  layer.style.transform=`translate(${x-left+offset_x*right}px,${y-top+offset_y*below}px) scale(${wide},${tall}) rotate(${rotation}rad) scale(${scale_x},${scale_y})`;
 }
 function render(){
  if(disposed)return DRAW_SKIPPED.cursor_diagnostics;
  if(spec.kind!=='image')release();
  const layout=box(),at=pointed(layout);
  if(!at||spec.kind==='default'){hide();return DRAW_COMPLETED;}
  if(spec.kind==='hidden'){conceal();own();return DRAW_COMPLETED;}
  const entry=resource(spec.asset);
  if(!entry.image){hide();return entry.error?DRAW_SKIPPED.cursor_diagnostics:DRAW_SKIPPED.cursor_assets_pending;}
  const drawn=seen(layout);if(!paint(entry,drawn)){hide();return DRAW_SKIPPED.cursor_diagnostics;}
  place(layout,drawn);rect=cursorRect(spec,at,layout.height);
  if(!visible){visible=true;layer.style.display='block';}
  own();return DRAW_COMPLETED;
 }
 function readiness(){
  if(disposed)return DRAW_SKIPPED.cursor_diagnostics;
  if(!pointer||spec.kind!=='image')return DRAW_COMPLETED;
  const css=target.getBoundingClientRect(),{width,height}=surface();if(css.width<=0||css.height<=0||width<=0||height<=0||pointer.x<css.left||pointer.y<css.top||pointer.x>=css.left+css.width||pointer.y>=css.top+css.height)return DRAW_COMPLETED;
  const entry=images.get(spec.asset);return entry?.image?DRAW_COMPLETED:entry?.error?DRAW_SKIPPED.cursor_diagnostics:DRAW_SKIPPED.cursor_assets_pending;
 }
 function notifyReady(){if(!readyWaiters.size)return;const value=readiness();if(value===DRAW_SKIPPED.cursor_assets_pending)return;
  for(const waiter of readyWaiters)value===DRAW_COMPLETED?waiter.resolve():waiter.reject(Error(disposed?'UI_CURSOR_DISPOSED':'UI_CURSOR_ASSET_FAILED'));readyWaiters.clear();}
 function renderAndNotify(){const value=render();notifyReady();return value;}
 function move(event){if(event.type==='pointerenter')layout=null;pointer=event.pointerType==='touch'?null:{x:event.clientX,y:event.clientY};renderAndNotify();}
 function leave(){pointer=null;hide();notifyReady();}
 target.addEventListener('pointermove',move,{passive:true});target.addEventListener('pointerenter',move,{passive:true});
 target.addEventListener('pointerleave',leave,{passive:true});focus?.addEventListener('blur',leave);
 return {
  update(value){if(disposed)return DRAW_SKIPPED.cursor_diagnostics;const next=validateCursor(value);spec=next;
   // Pin the incoming cursor before retiring the outgoing lease can sweep it
   // from the shared idle cache. Retire old ownership even if onError throws.
   try{if(spec.kind==='image'&&expected())resource(spec.asset);}
   finally{for(const [asset,entry]of images)if(entry.broker&&(spec.kind!=='image'||asset!==spec.asset))retire(asset,entry);}
   return renderAndNotify();},render:renderAndNotify,
  ready(){const value=readiness();if(value===DRAW_COMPLETED)return Promise.resolve();if(value!==DRAW_SKIPPED.cursor_assets_pending)return Promise.reject(Error(disposed?'UI_CURSOR_DISPOSED':'UI_CURSOR_ASSET_FAILED'));return new Promise((resolve,reject)=>readyWaiters.add({resolve,reject}));},
  report(){let leases=0;for(const entry of images.values())if(entry.lease)leases++;return {mode:spec.kind,asset:spec.asset??null,visible,rect:rect?{...rect}:null,shared_image_leases:leases,units:'drawing_buffer_pixels',input:'passive real pointer; no event injection'};},
  invalidateAssets(){for(const [asset,entry]of images)retire(asset,entry);if(!disposed&&spec.kind==='image'&&expected())resource(spec.asset);return renderAndNotify();},
  dispose(){if(disposed)return;disposed=true;hide();release();for(const [asset,entry]of images)retire(asset,entry);notifyReady();target.removeEventListener('pointermove',move);
   target.removeEventListener('pointerenter',move);target.removeEventListener('pointerleave',leave);focus?.removeEventListener('blur',leave);
   focus?.removeEventListener('resize',invalidate);focus?.removeEventListener('scroll',invalidate,{capture:true});observer?.disconnect();},
 };
}

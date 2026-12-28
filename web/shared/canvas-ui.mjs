// Official non-DOM UI projection. DOM is used only for the canvas/font host;
// game controls, hit testing and visual layering are not DOM elements.
import {uiUsage} from './ui-geometry.mjs';
import {refuseKtx2Image} from './ktx2-images.mjs';
import {projectScrollTree,uiProjectionGeneration} from './ui-scroll.mjs';
import {uiTreeGeneration} from './ui-tree-publication.mjs';
import {perNode} from './published-nodes.mjs';
import {createImageBatchResolver,imageBatchCanvasTransform,imageBatchSnappedRect} from './ui-image-batch.mjs';
import {DRAW_COMPLETED,DRAW_SKIPPED} from './player-completion.mjs';
import {textPaintBounds,validateInputRegion,validateTextShadow} from './ui-presentation.mjs';
import {paintUiBox,paintUiText,paintUiImage,clipUiBox,createUiOpacityPainter,presentationFontFaces,layoutUiText,measureUiText,uiFont} from './ui-style.mjs';
const actionNode=n=>n.kind==='button'||n.kind==='combobox'||n.kind==='input_region';
const dragNode=n=>n.kind==='slider'&&n.drag;
const inputNode=n=>actionNode(n)||dragNode(n)||n.kind==='text_input';
const inside=(r,x,y)=>x>=r.x&&y>=r.y&&x<r.x+r.width&&y<r.y+r.height;
const hit=(n,x,y)=>inside(dragNode(n)?n.drag.hit_rect:n.rect,x,y)&&(!n.clip||inside(n.clip,x,y));
const dragSignature=n=>JSON.stringify([n.rect,n.drag,n.clip,n.action]);
const sliderRatio=(drag,x,y)=>{
  const r=drag.track_rect,value=drag.axis==='vertical'?(y-r.y)/r.height:(x-r.x)/r.width;
  const ratio=Math.max(0,Math.min(1,value));return drag.reverse?1-ratio:ratio;
};
// Throws for a leaf the renderer cannot draw.
const checkedLeaf=perNode(n=>{
  if(!['text','button','image','image_batch','slider','combobox','panel','text_input','input_region'].includes(n.kind))throw Error(`UI_NODE_UNSUPPORTED: ${n.kind}`);
  if(n.kind==='input_region')validateInputRegion(n);
  validateTextShadow(n.style?.text_shadow);
  if(n.style?.text_shadow&&['image','panel','text_input'].includes(n.kind))throw Error(`UI_TEXT_SHADOW_KIND: ${n.id}; nonediting text required`);
  if(n.kind==='text_input'&&(typeof n.text!=='string'||(n.placeholder!==undefined&&typeof n.placeholder!=='string')
    ||(n.max_length!==undefined&&(!Number.isInteger(n.max_length)||n.max_length<1||n.max_length>16384))
    ||['focused','enabled'].some(k=>n[k]!==undefined&&typeof n[k]!=='boolean')))throw Error(`UI_TEXT_INPUT_INVALID: ${n.id}`);
  if(!n.rect||!['x','y','width','height'].every(k=>Number.isFinite(n.rect[k]))||n.rect.width<=0||n.rect.height<=0)throw Error(`UI_RECT_INVALID: ${n.id}`);
  if(n.clip&&(!['x','y','width','height'].every(k=>Number.isFinite(n.clip[k]))||n.clip.width<=0||n.clip.height<=0))throw Error(`UI_CLIP_INVALID: ${n.id}`);
  if(n.drag&&(n.kind!=='slider'||!['horizontal','vertical'].includes(n.drag.axis??'horizontal')||typeof(n.drag.reverse??false)!=='boolean'||typeof(n.drag.enabled??true)!=='boolean'||['track_rect','hit_rect'].some(key=>{const r=n.drag[key];return !r||!['x','y','width','height'].every(k=>Number.isFinite(r[k]))||r.width<=0||r.height<=0;})))throw Error(`UI_SLIDER_DRAG_INVALID: ${n.id}`);
  return true;
});
const nodeKey=perNode(n=>JSON.stringify(n));
function prepareUi(tree,imageBatches,resolver=createImageBatchResolver()){
  // The scroll host has already clipped and flattened an owned projection.
  // Its budget pass validates the same leaves that the renderer will consume.
  const projected=!!uiProjectionGeneration(tree),batches=new Map();
  const usage=uiUsage(tree,{imageBatches,imageBatchResolver:resolver,resolvedBatches:projected?batches:undefined});
  const leaves=[];
  function walk(nodes,depth){
    for(const n of nodes??[]){
      if(n.kind==='component'){walk(n.children,depth+1);continue;}
      checkedLeaf(n);
      leaves.push(n);
    }
  }
  walk((projected?tree:projectScrollTree(tree).tree)?.children,0);
  if(!projected)for(const node of leaves)if(node.kind==='image_batch')batches.set(node,resolver.resolve(node,imageBatches));
  return {nodes:leaves,usage,batches};
}
export function flattenUi(tree,imageBatches){return prepareUi(tree,imageBatches).nodes;}
function pointerRouter({onAction=()=>{},onSlider=()=>{}}={}){
  let nodes=[],disposed=false;const captured=new Map(),holds=new Map(),sliderOwners=new Map(),released=new Set();
  function release(id,phase){const c=captured.get(id);if(!c)return false;captured.delete(id);
    if(c.drag){sliderOwners.delete(c.id);onSlider({id:c.id,phase:phase==='up'?'end':'cancel',ratio:c.ratio});}
    if(c.action){const count=(holds.get(c.action)??1)-1;if(count>0)holds.set(c.action,count);else{holds.delete(c.action);onAction({action:c.action,phase,nodeId:c.id,pointerId:id});}}return true;}
  function setNodes(next){if(disposed)throw Error('UI_DISPOSED');nodes=next;for(const [pointer,c]of captured){const n=nodes.find(n=>n.id===c.id);
    if(c.drag?(!dragNode(n??{})||n.drag.enabled===false||dragSignature(n)!==c.signature):c.action&&(!n||!actionNode(n)||n.action!==c.action)){release(pointer,'cancel');captured.set(pointer,{id:c.id,action:null,shared:c.shared});}}}
  function findNode(x,y,interactive){for(let i=nodes.length-1;i>=0;i--){const n=nodes[i];if((interactive?inputNode(n):!['panel','image_batch'].includes(n.kind))&&hit(n,x,y))return n;}return null;}
  function route({kind,pointerId=0,x,y}){
    if(disposed)return false;
    if(released.has(pointerId)){if(kind==='down')released.delete(pointerId);else{if(kind==='up'||kind==='cancel')released.delete(pointerId);return true;}}
    const c=captured.get(pointerId);
    if(c?.drag&&(kind==='move'||kind==='up')&&Number.isFinite(x)&&Number.isFinite(y)){
      c.ratio=sliderRatio(c.drag,x,y);if(kind==='move')onSlider({id:c.id,phase:'drag',ratio:c.ratio});
    }
    if(kind==='cancel'||kind==='up'){const owned=release(pointerId,kind);if(owned&&kind==='cancel')released.add(pointerId);return owned;}
    if(c)return true;
    if(kind!=='down')return false;
    const node=findNode(x,y,true);
    // Old slider leaves remain passthrough. Official model sliders declare
    // drag geometry, own the complete stream, and never send world pointers.
    // Decorative leaves do not obscure semantic controls underneath them.
    if(!node)return false;
    if(dragNode(node)){
      if(node.drag.enabled===false||sliderOwners.has(node.id)){captured.set(pointerId,{id:node.id,action:null});return true;}
      const ratio=sliderRatio(node.drag,x,y);captured.set(pointerId,{id:node.id,drag:node.drag,ratio,signature:dragSignature(node)});sliderOwners.set(node.id,pointerId);
      onSlider({id:node.id,phase:'start',ratio});return true;
    }
    const action=actionNode(node)?node.action:null;captured.set(pointerId,{id:node.id,action,shared:node.kind==='input_region'&&node.share_pointer===true});
    if(action){const count=holds.get(action)??0;holds.set(action,count+1);if(!count)onAction({action,phase:'down',nodeId:node.id,pointerId});}
    return true;
  }
  const api={
    setTree(tree,imageBatches){setNodes(flattenUi(tree,imageBatches));},
    // share(kind) runs for each event of a press held by an input_region with share_pointer, until the press ends, also
    // when the region leaves the tree meanwhile: the host then moves the game's pointer with it.
    pointer(event){
      const id=event.pointerId??0,before=captured.get(id)?.shared,owned=route(event);
      if(before||captured.get(id)?.shared)event.share?.(event.kind);
      return owned;
    },
    releaseAll(){for(const id of [...captured.keys()]){release(id,'cancel');released.add(id);}},
    hitTest(x,y){const n=findNode(x,y,true)??findNode(x,y,false);return n?{nodeId:n.id,action:actionNode(n)?n.action:null,...(dragNode(n)?{kind:'slider',sliderDrag:true}:n.kind==='text_input'?{kind:'text_input'}:{})}:null;},
    get capturedPointers(){return [...captured.keys()];},
    dispose(){if(disposed)return;api.releaseAll();disposed=true;nodes=[];captured.clear();holds.clear();sliderOwners.clear();released.clear();},
  };
  // Prepared leaves are passed only within this module, never cached by caller
  // tree identity. Public setTree still validates and projects every call.
  return {api,setNodes};
}
export function createUiPointerRouter(options={}){return pointerRouter(options).api;}
function imageLoad(url){return new Promise((resolve,reject)=>{const image=new Image();image.onload=()=>resolve(image);image.onerror=()=>reject(Error(`UI_IMAGE_LOAD_FAILED: ${url}`));image.src=url;});}
// An eager face comes through fetch, which is what the page asked for ahead (<link rel="preload" as="fetch">); a font
// that fetch cannot read is left to the browser's own loader, which also words the error.
async function requestCanvasFont(family,url,weight,onDemand=false){
  try{
    const file=onDemand?null:await fetch(url).then(response=>response.ok?response.arrayBuffer():null).catch(()=>null);
    const font=new FontFace(family,file??`url(${JSON.stringify(String(url))})`,{weight:String(weight)});if(!onDemand)await font.load();return font;
  }
  catch(error){throw Error(`UI_FONT_LOAD_FAILED: ${family} ${weight}: ${String(error?.message??error)}`);}
}
function installCanvasFont(font,family,weight){
  try{document.fonts.add(font);return font;}
  catch(error){throw Error(`UI_FONT_LOAD_FAILED: ${family} ${weight}: ${String(error?.message??error)}`);}
}
export async function loadCanvasFont(family,url,weight=400){
  return installCanvasFont(await requestCanvasFont(family,url,weight),family,weight);
}
// onProgress(loaded,total) after each face, for the player's startup screen.
export async function loadPresentationFonts(ui={},resolveSource=source=>source,onProgress=null){
  const faces=presentationFontFaces(ui),installed=[];
  let completed=0,active=true;
  try{
    // Only eager faces participate in the startup barrier. Register all faces
    // in catalog order so download timing cannot affect CSS face selection.
    const eager=faces.filter(face=>!face.on_demand).length;
    const fonts=await Promise.all(faces.map(async face=>{
      const font=await requestCanvasFont(face.family,resolveSource(face.source),face.weight,face.on_demand);
      if(active&&!face.on_demand)onProgress?.(++completed,eager);
      return font;
    }));
    for(const [i,font] of fonts.entries())
      installed.push(installCanvasFont(font,faces[i].family,faces[i].weight));
    return installed;
  }catch(error){
    active=false;
    for(const font of installed)document.fonts.delete(font);
    throw error;
  }
}
// Pass a 2D canvas to paint with Canvas2D (tools, previews), or null with
// getPresenter to hand painting to the game renderer's GPU UI pass. Layout,
// routing, assets and diagnostics are shared by both.
const DATA_TEXTURE_ASSET='data-texture://';
export function createCanvasUi(canvas,{resolveAsset,loadImage=imageLoad,acquireAsset,onAction,onSlider,onDiagnostic=()=>{},requestRender=()=>{},fontFamily='sans-serif',textColor='#ffffff',createSurface=()=>(canvas?.ownerDocument??globalThis.document)?.createElement('canvas')??new OffscreenCanvas(1,1),getImageBatchPresenter=()=>null,getPresenter=()=>null}={}){
  const ctx=canvas?canvas.getContext('2d'):null;if(canvas&&!ctx)throw Error('UI_CANVAS_2D_UNAVAILABLE');
  const opacityPainter=createUiOpacityPainter(createSurface);
  const routing=pointerRouter({onAction,onSlider}),router=routing.api,assets=new Map(),batchResolver=createImageBatchResolver(),prefixContext={width:0,height:0,images:assets,acquireAsset};
  const readyWaiters=new Set();let requiredAssets=new Set();
  let previous=null,paintKey=null,paintDefinitions=[],dirty=true,disposed=false,nodes=[],generation=0,batches=new Map(),prefix=[],references=[],gpuPrefix=0,loadingAssets=0;
  let demandFonts=null;
  function fontReady(node){
    if(!demandFonts)return true;
    const family=node.style?.font_family??fontFamily,weights=demandFonts.families.get(family.toLowerCase());
    // A family list or quoted name uses the same CSS parser as the paint path.
    if(!weights&&!/[,"']/.test(family))return true;
    const weight=node.style?.font_weight??400;
    if(weights?.has(weight))return weights.get(weight);
    const query=uiFont(family,16,weight);
    // Let the browser match the nearest declared weight, including eager
    // siblings. Never rasterize fallback glyphs into the retained GPU atlas.
    if(document.fonts.check(query)){weights?.set(weight,true);return true;}
    const owner=demandFonts;
    if(owner.pending.has(query))return false;
    owner.pending.add(query);weights?.set(weight,false);
    document.fonts.load(query).then(matches=>{
      if(disposed||demandFonts!==owner)return;
      if(!matches.length)throw Error('No matching registered face');
      owner.pending.delete(query);weights?.set(weight,true);dirty=true;owner.redraw();
    }).catch(error=>{
      if(!disposed&&demandFonts===owner)owner.fail(Error('UI_FONT_LOAD_FAILED: '+family+' '+weight+': '+error.message));
    });
    return false;
  }
  let assetTrace=null,assetTraceEpoch=0;
  function setAssetObserver(observer){
    if(observer!==null&&typeof observer!=='function')throw Error('UI_ASSET_OBSERVER_INVALID');
    assetTrace=!disposed&&observer?{observer,epoch:++assetTraceEpoch,refs:new Map(),entries:new WeakMap(),composition:0,frame:null,nextEntry:0,events:0,emitted:0,eventOverflow:0,metadataOverflow:0,failures:0}:null;
  }
  function traceReference(id,node,batch=false){
    let ref=assetTrace.refs.get(id);if(!ref){if(assetTrace.refs.size>=256)return;ref={ordinary:0,batches:0,zero:0,candidate:0,outside:0};assetTrace.refs.set(id,ref);}
    if(batch){ref.batches++;return;}ref.ordinary++;if((node.style?.opacity??1)<=0)ref.zero++;
    const r=node.rect,c=node.clip,left=Math.max(0,c?.x??0),bottom=Math.max(0,c?.y??0),right=Math.min(100,c?c.x+c.width:100),top=Math.min(100,c?c.y+c.height:100);
    if(r.x<right&&r.x+r.width>left&&r.y<top&&r.y+r.height>bottom)ref.candidate++;else ref.outside++;
  }
  function traceEntry(id,entry,originKnown){
    if(!assetTrace||assetTrace.entries.has(entry)||!assetTrace.refs.has(id))return;
    const ref=assetTrace.refs.get(id);assetTrace.entries.set(entry,{token:++assetTrace.nextEntry,composition:originKnown?assetTrace.composition:0,frame:originKnown?assetTrace.frame:null,generation,
      ordinary:ref.ordinary,batches:ref.batches,zero:ref.zero,candidate:ref.candidate,outside:ref.outside});
  }
  function traceAsset(id,entry,transition,asynchronous=false,reason=''){
    const trace=assetTrace;if(!trace)return;
    try{
      const origin=trace.entries.get(entry);if(!origin)return;
      if(trace.events>=128){trace.eventOverflow++;return;}trace.events++;trace.emitted++;
      const ref=trace.refs.get(id);
      trace.observer({transition,asset:id.slice(0,128),asset_chars:id.length,asset_truncated:id.length>128,ui_asset_trace_epoch:trace.epoch,entry_token:origin.token,
        origin_composition:origin.composition,origin_ui_frame:origin.frame,origin_known:origin.composition!==0,origin_asset_generation:origin.generation,
        ui_composition:trace.composition,last_ui_frame:trace.frame,asset_generation:generation,current_required:requiredAssets.has(id),current_entry:assets.get(id)===entry,
        asynchronous,release_reason:reason,entry_state:entry.state,loading_count:loadingAssets,disposed,
        origin_ordinary_refs:origin.ordinary,origin_batch_list_refs:origin.batches,origin_opacity_zero_refs:origin.zero,origin_rect_clip_candidate_refs:origin.candidate,origin_rect_clip_outside_refs:origin.outside,
        current_refs_known:ref!==undefined,ordinary_refs:ref?.ordinary??0,batch_list_refs:ref?.batches??0,
        opacity_zero_refs:ref?.zero??0,rect_clip_candidate_refs:ref?.candidate??0,rect_clip_outside_refs:ref?.outside??0,batch_visibility_tested:false});
    }catch{trace.failures++;}
  }
  function assetDiagnostics(){return assetTrace?{ui_asset_trace_epoch:assetTrace.epoch,ui_composition:assetTrace.composition,ui_loading_count:loadingAssets,ui_asset_metadata:assetTrace.refs.size,
    ui_asset_metadata_limit:256,ui_asset_event_limit:128,ui_asset_events:assetTrace.emitted,ui_asset_event_overflow:assetTrace.eventOverflow,
    ui_asset_metadata_overflow:assetTrace.metadataOverflow,ui_asset_observer_failures:assetTrace.failures}:null;}
  const diagnostics=new Map(),quadDiagnosticKeys=new Map();let usage=null,renderMs=null,renderRegions=0;
  const reportError=(id,error)=>{const value={code:'UI_ASSET_FAILED',asset:id,message:String(error?.message??error)};diagnostics.set(id,value);onDiagnostic(value);};
  const retireGpu=()=>getImageBatchPresenter()?.clear();
  const outcome=()=>diagnostics.size?DRAW_SKIPPED.ui_diagnostics:loadingAssets?DRAW_SKIPPED.ui_assets_pending:DRAW_COMPLETED;
  function notifyReady(){if(!readyWaiters.size)return;for(const check of [...readyWaiters])check();}
  function ready(){
    if(disposed)return Promise.reject(Error('UI_DISPOSED'));
    for(const id of requiredAssets)ensureAsset(id);
    return new Promise((resolve,reject)=>{const check=()=>{
      let error;if(disposed)error=Error('UI_DISPOSED');else if(diagnostics.size){const first=diagnostics.values().next().value;error=Error(`${first.code}: ${first.node??first.asset??'ui'}; ${first.message}`);}
      if(error){readyWaiters.delete(check);reject(error);}else if(!loadingAssets){readyWaiters.delete(check);resolve();}
    };readyWaiters.add(check);check();});
  }
  // A tinted quad draws a copy of its source pixels with r,g,b multiplied and
  // alpha kept. ImageData is straight alpha, so translucent edges keep their
  // own colour. One copy per decoded image, whole-pixel crop and tint; copies
  // live while painted and go with their image.
  const tinted=new Map();let tintPass=0;
  function releaseTinted(image,stale=false){const copies=tinted.get(image);if(!copies)return;
    for(const [key,copy]of copies)if(!stale||copy.pass!==tintPass){copy.surface.width=copy.surface.height=1;copies.delete(key);}
    if(!copies.size)tinted.delete(image);}
  function tintedSource(image,source,tint){
    const iw=image.naturalWidth??image.width,ih=image.naturalHeight??image.height,s=source??{x:0,y:0,width:iw,height:ih};
    if(s.x+s.width>iw+1e-6||s.y+s.height>ih+1e-6)throw Error(`UI_SLICE_BOUNDS: source exceeds image ${iw}x${ih}`);
    const x0=Math.floor(s.x),y0=Math.floor(s.y),w=Math.ceil(s.x+s.width)-x0,h=Math.ceil(s.y+s.height)-y0,key=`${x0},${y0},${w},${h},${tint.join(',')}`;
    let copies=tinted.get(image);if(!copies){copies=new Map();tinted.set(image,copies);}
    let copy=copies.get(key);
    if(!copy){
      const surface=createSurface();surface.width=w;surface.height=h;
      const layer=surface.getContext('2d',{willReadFrequently:true});if(!layer)throw Error('UI_CANVAS_2D_UNAVAILABLE: tint layer');
      layer.drawImage(image,x0,y0,w,h,0,0,w,h);
      const pixels=layer.getImageData(0,0,w,h),data=pixels.data;
      for(let i=0;i<data.length;i+=4){data[i]*=tint[0];data[i+1]*=tint[1];data[i+2]*=tint[2];}
      layer.putImageData(pixels,0,0);copy={surface,pass:tintPass};copies.set(key,copy);
    }
    copy.pass=tintPass;
    return {image:copy.surface,source:{x:s.x-x0,y:s.y-y0,width:s.width,height:s.height}};
  }
  function releaseAsset(entry,id,reason){try{if(entry.image)releaseTinted(entry.image);if(entry.lease)entry.lease.release();else entry.image?.close?.();}finally{traceAsset(id,entry,'release',false,reason);}}
  // The GPU presenter samples a KTX2 texture's blocks; a 2D canvas has no way to draw them.
  const requireDrawable=(image,id)=>!canvas&&getPresenter()?.showsKtx2?image:refuseKtx2Image(image,id,'the Canvas2D UI');
  function ensureAsset(id){if(assets.has(id)){const entry=assets.get(id);if(assetTrace)traceEntry(id,entry,false);return entry;}
    // A runtime data texture has no file: the GPU presenter reads it by ID at draw.
    if(id.startsWith(DATA_TEXTURE_ASSET)){
      if(!getPresenter()?.showsDataTextures)throw Error(`UI_DATA_TEXTURE_UNSUPPORTED: ${id} needs the official GPU UI`);
      const entry={image:null,state:'ready',lease:null};assets.set(id,entry);return entry;
    }
    const entry={image:null,state:'loading',lease:null};assets.set(id,entry);const ticket=generation;
    if(assetTrace)traceEntry(id,entry,true);
    if(acquireAsset){
      const failed=(error,asynchronous=true)=>{if(!disposed&&ticket===generation&&assets.get(id)===entry){if(entry.state==='loading')loadingAssets--;entry.state='failed';traceAsset(id,entry,'failed',asynchronous);try{reportError(id,error);dirty=true;requestRender();}finally{notifyReady();}}else traceAsset(id,entry,'stale_result',asynchronous,'rejected');};
      try{
        entry.lease=acquireAsset(id);
        // A prepared image is usable in this draw. Scheduling another Promise
        // turn here would manufacture an assets-pending frame on a cache hit.
        if(entry.lease.state==='ready'){
          const image=entry.lease.image;
          if(!image||!(image.naturalWidth??image.width))throw Error('UI_IMAGE_INVALID');requireDrawable(image,id);
          entry.image=image;entry.state='ready';traceAsset(id,entry,'acquire_ready');return entry;
        }
        loadingAssets++;
        if(entry.lease.state==='error'){failed(entry.lease.error,false);return entry;}
        traceAsset(id,entry,'loading');
        entry.lease.promise.then(image=>{
          if(disposed||ticket!==generation||assets.get(id)!==entry){entry.lease.release();traceAsset(id,entry,'stale_result',true,'resolved');return;}
          if(!image||!(image.naturalWidth??image.width))throw Error('UI_IMAGE_INVALID');requireDrawable(image,id);
          entry.image=image;entry.state='ready';loadingAssets--;dirty=true;traceAsset(id,entry,'ready',true);try{requestRender();}finally{notifyReady();}
        }).catch(failed);
      }catch(error){
        // Synchronous acquire/validation failures did not enter loadingAssets.
        if(entry.state==='loading')entry.state='failed';entry.lease?.release();
        traceAsset(id,entry,'failed');
        try{reportError(id,error);dirty=true;requestRender();}finally{notifyReady();}
      }
      return entry;
    }
    loadingAssets++;
    traceAsset(id,entry,'loading');
    Promise.resolve().then(()=>{if(!resolveAsset)throw Error('UI_ASSET_RESOLVER_REQUIRED');return resolveAsset(id);}).then(value=>typeof value==='string'||value instanceof URL?loadImage(value):value)
      .then(image=>{if(disposed||ticket!==generation||assets.get(id)!==entry){image?.close?.();traceAsset(id,entry,'stale_result',true,'resolved');return;}if(!image||!(image.naturalWidth??image.width))throw Error('UI_IMAGE_INVALID');requireDrawable(image,id);entry.image=image;entry.state='ready';loadingAssets--;dirty=true;traceAsset(id,entry,'ready',true);try{requestRender();}finally{notifyReady();}})
      .catch(error=>{if(!disposed&&ticket===generation&&assets.get(id)===entry){if(entry.state==='loading')loadingAssets--;entry.state='failed';traceAsset(id,entry,'failed',true);try{reportError(id,error);dirty=true;requestRender();}finally{notifyReady();}}else traceAsset(id,entry,'stale_result',true,'rejected');});
    return entry;
  }
  function imageFailure(node,quadIndex,error){
    let key=quadIndex===null?node.id:quadDiagnosticKeys.get(node.id)?.get(quadIndex);
    const original=String(error.message).split(':')[0],code=quadIndex!==null&&original==='UI_SLICE_BOUNDS'?'UI_IMAGE_BATCH_SOURCE_BOUNDS':original;
    if(key===undefined){let keys=quadDiagnosticKeys.get(node.id);if(!keys){keys=new Map();quadDiagnosticKeys.set(node.id,keys);}key=Symbol();keys.set(quadIndex,key);}
    const asset=quadIndex===null?node.asset:batches.get(node)?.definition.quads[quadIndex]?.asset??node.asset;
    const value={code,node:node.id,asset,message:error.message,...(quadIndex!==null?{quad:quadIndex}:{})};diagnostics.set(key,value);onDiagnostic(value);
  }
  function image(node,x,y,w,h,target=ctx,quadIndex=null,tint=null){const e=ensureAsset(node.asset);if(!e.image)return;
    const key=quadIndex===null?node.id:quadDiagnosticKeys.get(node.id)?.get(quadIndex);
    try {
      let leaf=node,picture=e.image;
      if(tint){const copy=tintedSource(e.image,node.slice?.source,tint);picture=copy.image;leaf={...node,slice:{left:0,top:0,right:0,bottom:0,pixels_per_unit:1,source:copy.source}};}
      renderRegions+=paintUiImage(target,leaf,picture,{x,y,width:w,height:h,viewportHeight:canvas.height});
      if(key!==undefined)diagnostics.delete(key);
    }catch(error){imageFailure(node,quadIndex,error);}
  }
  function imageBatch(node){
    const instance=batches.get(node);ctx.save();
    try{
    if(instance.retained||instance.pixelSnap||instance.definition.transformed){const r=instance.clip;ctx.beginPath();ctx.rect(r.x*canvas.width/100,(100-r.y-r.height)*canvas.height/100,r.width*canvas.width/100,r.height*canvas.height/100);ctx.clip();
      if(instance.retained&&!instance.pixelSnap)ctx.transform(...imageBatchCanvasTransform(instance.transform,canvas.width,canvas.height,instance.definition.originX,instance.definition.originY));}
    for(const [index,q]of instance.definition.quads.entries()){
      const r=q.rect,leaf={id:node.id,asset:q.asset,fit:'stretch',...(q.source?{slice:{left:0,top:0,right:0,bottom:0,pixels_per_unit:1,source:q.source}}:{})};
      ctx.save();
      try{ctx.globalAlpha=(ctx.globalAlpha??1)*(q.opacity??1);if(instance.pixelSnap){const snapped=imageBatchSnappedRect(instance,r,canvas.width,canvas.height);if(!snapped.width||!snapped.height)continue;
          ctx.transform(Math.sign(snapped.width),0,0,Math.sign(snapped.height),snapped.x,snapped.y);image(leaf,0,0,Math.abs(snapped.width),Math.abs(snapped.height),ctx,index,q.tint);}
        else if(q.transform){
          // Local y runs up: with origin at the rect's top left, one unit of its width and height each way.
          const t=q.transform,retained=instance.retained,ox=retained?instance.definition.originX:0,oy=retained?instance.definition.originY:0,kx=retained?1:canvas.width/100,ky=retained?1:canvas.height/100,top=r.y+r.height,
            X=(t.a*r.x+t.c*top+t.tx-ox)*kx,Y=retained?-(t.b*r.x+t.d*top+t.ty-oy):canvas.height-(t.b*r.x+t.d*top+t.ty)*ky;
          ctx.transform(t.a,-t.b*ky/kx,-t.c*kx/ky,t.d,X,Y);image(leaf,0,0,r.width*kx,r.height*ky,ctx,index,q.tint);}
        else if(instance.retained)image(leaf,r.x-instance.definition.originX,-(r.y-instance.definition.originY)-r.height,r.width,r.height,ctx,index,q.tint);
        else image(leaf,r.x*canvas.width/100,(100-r.y-r.height)*canvas.height/100,r.width*canvas.width/100,r.height*canvas.height/100,ctx,index,q.tint);}
      finally{ctx.restore();}
    }
    }finally{ctx.restore();}
  }
  function text(target,node,x,y,w,h,scale=1){if(!node.text)return;const lines=String(node.text).split('\n');
    const lh=Number.isFinite(node.lineHeight)&&node.lineHeight>0?node.lineHeight:1.2;
    const align=node.align==='start'||node.align==='end'?node.align:'center';
    const pad=align==='center'?0:Math.min(w*0.05,14*scale);
    const requested=Number.isFinite(node.fontSize)&&node.fontSize>0?node.fontSize*scale:Infinity;
    let size=Math.max(1,Math.min(requested,h/(lines.length*lh),h*0.72));
    target.save();target.beginPath();target.rect(x,y,w,h);target.clip();target.fillStyle=textColor;target.textAlign=align==='start'?'left':align==='end'?'right':'center';target.textBaseline='middle';
    target.font=`${size}px ${fontFamily}`;const longest=Math.max(...lines.map(l=>target.measureText(l).width),1);size*=Math.min(1,(w-pad*2)/longest);target.font=`${size}px ${fontFamily}`;
    const anchorX=align==='start'?x+pad:align==='end'?x+w-pad:x+w/2;
    lines.forEach((line,i)=>target.fillText(line,anchorX,y+h/2+(i-(lines.length-1)/2)*size*lh));target.restore();
  }
  // Text the GPU presenter rasterizes into its atlas: the same painters and
  // node rules as the Canvas2D loop below.
  const hasText=node=>(node.kind==='text_input'||(Boolean(node.text)&&node.kind!=='panel'&&node.kind!=='image'&&(Boolean(node.style)||!['slider','combobox'].includes(node.kind))))&&fontReady(node);
  function paintText(target,node,bounds,scale){
    if(node.kind==='text_input')textInput(target,node,bounds);
    else if(node.style)paintUiText(target,node,{...bounds,fontFamily,textColor});
    else text(target,node,bounds.x,bounds.y,bounds.width,bounds.height,scale);
  }
  let gpuTarget={width:0,height:0,scale:null},nodeKeys=[],paintNodeKeys=null;
  function textInput(target,node,bounds){
    const empty=node.text.length===0,style={text_align:'start',vertical_align:'middle',wrap:'none',...(node.style??{})};
    const value={...node,text:empty?(node.placeholder??''):node.text,style};
    const layout=layoutUiText(target,value,{...bounds,fontFamily,textColor}),c=layout.content,line=layout.lines[0];
    const editing=node.text_edit,focus=editing?.focused===true;
    const start=Math.max(0,Math.min(node.text.length,editing?.selection_start??node.text.length));
    const end=Math.max(start,Math.min(node.text.length,editing?.selection_end??start));
    target.save();
    try{
      target.beginPath();target.rect(c.x,c.y,c.width,c.height);target.clip();target.font=layout.font;
      const left=measureUiText(target,node.text.slice(0,start),layout.spacing),right=measureUiText(target,node.text.slice(0,end),layout.spacing);
      const scroll=focus?Math.max(0,right-c.width+2):0,x=(line?.x??c.x)-scroll,y=line?.y??c.y+c.height/2;
      if(focus&&end>start){target.fillStyle='rgba(70,119,160,.3)';target.fillRect(x+left,y-layout.size*.6,Math.max(1,right-left),layout.size*1.2);}
      const opacity=target.globalAlpha??1;
      target.fillStyle=layout.color;target.globalAlpha=opacity*(empty?.5:1);target.textAlign='left';target.textBaseline='middle';
      if('letterSpacing'in target)target.letterSpacing=`${layout.spacing}px`;
      target.fillText(value.text,x,y);target.globalAlpha=opacity;
      if(focus&&start===end){target.fillStyle=layout.color;target.fillRect(x+left,y-layout.size*.55,Math.max(1,bounds.viewportHeight/1000),layout.size*1.1);}
      if(focus&&editing.composing){target.fillStyle=layout.color;target.fillRect(x,y+layout.size*.6,Math.max(1,measureUiText(target,node.text,layout.spacing)),1);}
    }finally{target.restore();}
  }
  function boxPhase(target,node,bounds,phase){
    const {x,y,width,height,viewportHeight}=bounds;
    target.save();
    try{
      // Shadow glyph passes own translated clips. The background and border
      // still need their original unshifted leaf clip, independently of glyphs.
      if(node.style.text_shadow)clipUiBox(target,node.style,x,y,width,height,viewportHeight/100);
      paintUiBox(target,node.style,x,y,width,height,viewportHeight/100,phase);
    }finally{target.restore();}
  }
  return {
    draw(snapshot,options={}){
      if(disposed)throw Error('UI_DISPOSED');
      const gpu=canvas?null:getPresenter();let bw,bh,scale;
      if(gpu){const target=gpu.target();if(!target)return DRAW_SKIPPED.ui_target_unavailable;bw=target.width;bh=target.height;scale=target.scale;
        if(gpuTarget.width!==bw||gpuTarget.height!==bh||gpuTarget.scale!==scale){gpuTarget={width:bw,height:bh,scale};dirty=true;}}
      else{
        if(!canvas)return DRAW_SKIPPED.ui_target_unavailable;
        const {width=canvas.clientWidth??canvas.width,height=canvas.clientHeight??canvas.height,dpr=Math.min(globalThis.devicePixelRatio??1,2)}=options;// capped at 2 like the WebGL renderer's drawing buffer
        if(![width,height,dpr].every(v=>Number.isFinite(v)&&v>0))return DRAW_SKIPPED.ui_target_unavailable;
        bw=Math.min(8192,Math.max(1,Math.round(width*dpr)));bh=Math.min(8192,Math.max(1,Math.round(height*dpr)));scale=bw/width;
        if(canvas.width!==bw||canvas.height!==bh){canvas.width=bw;canvas.height=bh;dirty=true;}
      }
      const world=snapshot?.world??snapshot,tree=world?.ui??null,imageBatches=world?.ui_image_batches,key=uiTreeGeneration(tree)??uiProjectionGeneration(tree)??JSON.stringify(tree),resourceChanged=key===previous&&references.some(r=>batchResolver.resource(r.id,imageBatches)!==r.definition);
      if(assetTrace)assetTrace.frame=Number.isSafeInteger(world?.frame)?world.frame:null;
      let compositionChanged=false;
      if(key!==previous||resourceChanged){const prepared=prepareUi(tree,imageBatches,batchResolver);usage=prepared.usage;nodes=prepared.nodes;batches=prepared.batches;routing.setNodes(nodes);previous=key;compositionChanged=true;
        references=[];prefix=[];let leading=true;const used=new Set();
        if(assetTrace){assetTrace.composition++;assetTrace.events=0;assetTrace.refs.clear();}
        for(const node of nodes){if(node.kind==='image_batch'){const instance=batches.get(node);instance.prefixIndex=leading?prefix.length:-1;if(leading)prefix.push(instance);if(instance.retained)references.push({id:node.content,definition:instance.definition});for(const id of instance.definition.assets){used.add(id);if(assetTrace)traceReference(id,node,true);}}
          else if(node.kind==='image'){used.add(node.asset);if(assetTrace)traceReference(node.asset,node);}if(node.kind!=='input_region'&&node.kind!=='image_batch')leading=false;}
        if(assetTrace)assetTrace.metadataOverflow+=used.size-assetTrace.refs.size;
        // Pin the complete incoming set before outgoing releases can sweep
        // the shared idle cache and evict an image needed by this very draw.
        requiredAssets=used;
        try{for(const id of used){if(disposed||requiredAssets!==used)break;ensureAsset(id);}}
        finally{if(!disposed){
          // Callbacks may throw or replace this composition synchronously.
          // Retire against the latest required set, after its incoming pins.
          if([...assets.keys()].some(id=>!requiredAssets.has(id))&&!(typeof acquireAsset==='function'&&getImageBatchPresenter()?.ownsImageLeases===true))retireGpu();
          for(const [id,e]of assets)if(!requiredAssets.has(id)){if(e.state==='loading')loadingAssets--;releaseAsset(e,id,'composition');assets.delete(id);diagnostics.delete(id);}
          batchResolver.prune(nodes);}}
        if(disposed)throw Error('UI_DISPOSED');}
      if(gpu){
        // One serialization per node serves composition/paint dirty detection.
        if(compositionChanged){const nextNodeKeys=nodes.map(nodeKey),definitions=nodes.filter(n=>n.kind==='image_batch').map(n=>batches.get(n).definition);
          if(!paintNodeKeys||nextNodeKeys.length!==paintNodeKeys.length||nextNodeKeys.some((key,i)=>key!==paintNodeKeys[i])||definitions.length!==paintDefinitions.length||definitions.some((d,i)=>d!==paintDefinitions[i]))dirty=true;
          nodeKeys=nextNodeKeys;paintNodeKeys=nextNodeKeys.slice();paintDefinitions=definitions;}
        const changed=dirty;dirty=false;
        if(changed){for(const [id,d]of diagnostics)if(d.node)diagnostics.delete(id);quadDiagnosticKeys.clear();}
        const result=gpu.draw({nodes,nodeKeys,batches,images:assets,scale,changed,paced:options.paced===true,frameStart:options.frameStart,identity:JSON.stringify([fontFamily,textColor]),paintText,hasText,imageError:imageFailure});
        if(result.skipped||result.held)dirty||=changed;else if(changed){renderRegions=result.regions;renderMs=result.cpu_ms;}
        notifyReady();
        return result.skipped?DRAW_SKIPPED.ui_target_unavailable:result.held?DRAW_SKIPPED.ui_assets_pending:outcome();
      }
      prefixContext.width=bw;prefixContext.height=bh;
      const presenter=getImageBatchPresenter(),presented=presenter?.drawPrefix(prefix,prefixContext)??0;
      if(!Number.isInteger(presented)||presented<0||presented>prefix.length)throw Error('UI_IMAGE_PREFIX_RESULT_INVALID');
      if(presented!==gpuPrefix){gpuPrefix=presented;compositionChanged=true;}
      if(compositionChanged){const paintNodes=nodes.filter(node=>node.kind!=='image_batch'||batches.get(node).prefixIndex<0||batches.get(node).prefixIndex>=gpuPrefix),nextKey=JSON.stringify(paintNodes),definitions=paintNodes.filter(n=>n.kind==='image_batch').map(n=>batches.get(n).definition);
        if(nextKey!==paintKey||definitions.length!==paintDefinitions.length||definitions.some((d,i)=>d!==paintDefinitions[i]))dirty=true;paintKey=nextKey;paintDefinitions=definitions;}
      if(!dirty){notifyReady();return presenter?.completion?.()?.status==='skipped'?DRAW_SKIPPED.ui_target_unavailable:outcome();}dirty=false;const started=performance.now();renderRegions=0;tintPass++;ctx.setTransform(1,0,0,1,0,0);ctx.clearRect(0,0,bw,bh);
      for(const [id,d]of diagnostics)if(d.node)diagnostics.delete(id);quadDiagnosticKeys.clear();
      for(const node of nodes){const r=node.rect,x=r.x*bw/100,y=(100-r.y-r.height)*bh/100,w=r.width*bw/100,h=r.height*bh/100;
        if(node.kind==='input_region')continue;
        if(node.kind==='image_batch'&&batches.get(node).prefixIndex>=0&&batches.get(node).prefixIndex<gpuPrefix)continue;
        const paintBounds=textPaintBounds(node.style,{x,y,width:w,height:h,viewportHeight:bh});
        const c=node.clip;
        if(c){const cx=c.x*bw/100,cy=(100-c.y-c.height)*bh/100,cw=c.width*bw/100,ch=c.height*bh/100;
          if(paintBounds.x>=cx+cw||paintBounds.x+paintBounds.width<=cx||paintBounds.y>=cy+ch||paintBounds.y+paintBounds.height<=cy)continue;
          ctx.save();ctx.beginPath();ctx.rect(cx,cy,cw,ch);ctx.clip();}
        try{
          if(node.kind==='image_batch')imageBatch(node);
          else if(node.style){opacityPainter.paint(ctx,node.style.opacity??1,paintBounds,target=>{
            target.save();
            try{
              if(!node.style.text_shadow)clipUiBox(target,node.style,x,y,w,h,bh/100);
              boxPhase(target,node,{x,y,width:w,height:h,viewportHeight:bh},'background');
              if(node.kind==='image')image(node,x,y,w,h,target);
              else {if(hasText(node))paintText(target,node,{x,y,width:w,height:h,viewportHeight:bh},scale);renderRegions+=1+Number(!!node.style.text_shadow);}
              boxPhase(target,node,{x,y,width:w,height:h,viewportHeight:bh},'border');
            }finally{target.restore();}
          });}
          else if(node.kind==='image')image(node,x,y,w,h);
          else if(node.kind==='text_input'){if(fontReady(node))textInput(ctx,node,{x,y,width:w,height:h,viewportHeight:bh});renderRegions++;}
          else if(['panel','slider','combobox'].includes(node.kind)){renderRegions++;}
          else {if(node.text&&fontReady(node))text(ctx,node,x,y,w,h,scale);renderRegions++;}
        }finally{if(c)ctx.restore();}}
      for(const image of [...tinted.keys()])releaseTinted(image,true);
      renderMs=performance.now()-started;
      notifyReady();
      return presenter?.completion?.()?.status==='skipped'?DRAW_SKIPPED.ui_target_unavailable:outcome();
    },
    pointer:router.pointer,hitTest:router.hitTest,releaseAll:router.releaseAll,ready,setAssetObserver,assetDiagnostics,
    setFont(family){fontFamily=family;dirty=true;},
    setDeferredFonts(faces,redraw,fail){
      const families=new Map();
      for(const face of faces)if(face.on_demand)families.set(face.family.toLowerCase(),new Map());
      demandFonts=families.size?{families,pending:new Set(),redraw,fail}:null;
    },
    invalidateAssets(){retireGpu();generation++;for(const [id,e]of assets)releaseAsset(e,id,'invalidate');assets.clear();for(const image of [...tinted.keys()])releaseTinted(image);loadingAssets=0;diagnostics.clear();quadDiagnosticKeys.clear();dirty=true;for(const id of requiredAssets)ensureAsset(id);notifyReady();},
    report(){const gpu=canvas?null:getPresenter();return {backend:canvas?'canvas2d':'three.js',...(gpu?{gpu:gpu.metrics()}:{}),nodes:nodes.length,usage,render_regions:renderRegions,cpu_render_ms:renderMs,gpu_render_ms:null,decoded_rgba_bytes_estimate:[...assets.values()].reduce((sum,e)=>sum+(e.image?.ktx2?e.image.bytes:e.image?(e.image.naturalWidth??e.image.width)*(e.image.naturalHeight??e.image.height)*4:0),0),assets:[...assets].map(([id,e])=>({id,state:e.state})),diagnostics:[...diagnostics.values()],fontFamily,limitations:['CPU timing is last redraw only, not GPU time. Decoded RGBA estimate excludes browser/GPU copies.','System font fallback depends on device; package licensed ui.fonts for reproducible family and weight coverage.','Rectangular hit testing, not per-pixel alpha. Text selection/caret uses UTF-16 browser selection offsets; Web/native shaping parity is not guaranteed.']};},
    dispose(){if(disposed)return;try{retireGpu();router.dispose();disposed=true;generation++;for(const [id,e]of assets)releaseAsset(e,id,'dispose');assets.clear();loadingAssets=0;requiredAssets.clear();diagnostics.clear();quadDiagnosticKeys.clear();nodes=[];batches.clear();prefix=[];references=[];paintDefinitions=[];paintNodeKeys=null;nodeKeys=[];batchResolver.clear();previous=paintKey=null;usage=null;renderMs=null;renderRegions=0;opacityPainter.dispose();for(const image of [...tinted.keys()])releaseTinted(image);notifyReady();}finally{assetTrace=null;}},
  };
}

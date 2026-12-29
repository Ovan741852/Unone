// Ordered physical facts only. Device scan codes and command policies are game-owned.
import {validViewport} from './ordered-physical-events.mjs';
function modifiers(e){
 const m={shift:!!e.shiftKey,control:!!e.ctrlKey,alt:!!e.altKey,meta:!!e.metaKey};
 if(typeof e.getModifierState==='function')for(const [key,name]of [['alt_graph','AltGraph'],['caps_lock','CapsLock'],['num_lock','NumLock']])m[key]=!!e.getModifierState(name);
 return m;
}
function createGeometry(canvas,surface,win,queue,common){
 let revision=0,mapping=null,signature='';
 // A canvas the validator cannot describe (no size yet: a page or pane still laying out, a hidden frame; or a box out
 // of its range) has no viewport to report: the last mapping stands (none before the first) until a resize, an input
 // or the player's per-frame sync finds it describable.
 function viewport(){
  const r=canvas.getBoundingClientRect(),{width,height}=surface(),v={width,height,rect_left:r.left,rect_top:r.top,
   css_width:r.width,css_height:r.height,device_pixel_ratio:win.devicePixelRatio||1},next=JSON.stringify(v);
  if(next!==signature&&validViewport({revision:revision+1,...v})){mapping={revision:++revision,...v};queue.append({...common('viewport','control','host_synthetic'),viewport:mapping});signature=next;}
  return mapping;
 }
 // Null before the canvas first had a size: such pointer and wheel input is not admitted. A point far outside (a
 // kept mapping of a box that was tiny) is held to the row's range (|x| up to 1e9), still outside.
 const range=n=>Math.max(-1e9,Math.min(1e9,n));
 function point(e){const v=viewport();if(!v)return null;const x=range((e.clientX-v.rect_left)*v.width/v.css_width),y=range((e.clientY-v.rect_top)*v.height/v.css_height);
  return{x,y,inside:x>=0&&y>=0&&x<v.width&&y<v.height,viewport:{...v}};
 }
 return{viewport,point,revision:()=>revision};
}
function createPointerSession({canvas,queue,common,point,active,isReady,beforeDown,listen,reset,routePointer,routeCapture}){
 // stale: source ID -> ID of a captured gesture a new press already ended.
 const pointers=new Map(),stale=new Map();let serial=0;
 function identity(raw,start=false){
  if(!Number.isInteger(raw)||raw< -2147483648||raw>2147483647)queue.terminate('POINTER_SOURCE_ID_UNSUPPORTED');
  let p=pointers.get(raw);
  // A new press can arrive before the browser reports the previous gesture's
  // release or capture loss: that gesture ends with an ordered pointer reset.
  if(start&&p){if(p.buttons||p.captured){reset('lost_capture',p.id);if(p.captured)stale.set(raw,p.id);}p=null;}
  if(!p){if(pointers.size>=256&&!pointers.has(raw))queue.terminate('POINTER_CAPACITY');
   if(!Number.isSafeInteger(++serial))queue.terminate('POINTER_ID_EXHAUSTED');
   p={id:serial,buttons:0,captured:false,owner:undefined,started:false};pointers.set(raw,p);}
  return p;
 }
 function pointer(e,phase){
  if(phase==='down')beforeDown();
  if(!active())return;
  // Before the canvas first had a size there is no point to give: the event is not admitted (a later up of a press
  // never admitted goes to the host, as for any gesture that began elsewhere).
  const p=phase==='cancel'?undefined:point(e);if(p===null)return;
  const state=identity(e.pointerId,phase==='down'),buttons=e.buttons??0;
  if(phase==='down')state.started=true;else if(!state.started&&(buttons||phase==='up'||phase==='cancel'))state.owner??='host_ui';
  state.buttons=buttons;
  queue.admit({...common('pointer','game'),pointer_id:state.id,pointer_type:e.pointerType,phase,button:e.button??-1,buttons,
   ...(p?{point:p}:{}),modifiers:modifiers(e)},()=>{
    const owner=routePointer(e,phase,state.owner);state.owner??=owner;return state.owner;
   },()=>{routeCapture(e);reset('pointer_cancel',state.id);});
  if(phase==='cancel')reset('pointer_cancel',state.id);
  if(!buttons&&phase!=='cancel'){state.owner=undefined;state.started=false;}
 }
 function capture(e,captured){
  if(!isReady())return;
  // The late capture loss of an already ended gesture keeps that gesture's ID.
  if(!captured&&stale.has(e.pointerId)){const id=stale.get(e.pointerId);stale.delete(e.pointerId);
   queue.append({...common('capture'),pointer_id:id,captured,source:'lost'});return;}
  const p=identity(e.pointerId);p.captured=captured;
  queue.append({...common('capture'),pointer_id:p.id,captured,source:captured?'got':'lost'});
  if(!captured)routeCapture(e);
  if(!captured&&p.buttons!==0)reset('lost_capture',p.id);
 }
 for(const phase of ['down','up','move','cancel'])listen(canvas,'pointer'+phase,e=>pointer(e,phase));
 listen(canvas,'pointerout',e=>{const p=pointers.get(e.pointerId);if(p&&!(e.buttons??p.buttons)&&!p.captured)pointers.delete(e.pointerId);});
 listen(canvas,'gotpointercapture',e=>capture(e,true));listen(canvas,'lostpointercapture',e=>capture(e,false));
 return{reset(id){for(const p of pointers.values())if(id===undefined||p.id===id){p.buttons=0;p.started=false;if(p.owner!=='engine_ui')p.owner='host_ui';}},dispose:()=>{pointers.clear();stale.clear();}};
}
function createKeySession({win,queue,common,active,listen,routeKey}){
 const keys=new Map();
 function key(e,state){
  if(!active())return;
  // A function key is the game's, not the browser's (F1 would open its help); reload, full screen and its tools stay.
  if(state==='down'&&/^F([1-9]|1[0-2])$/.test(e.code??'')&&!['F5','F11','F12'].includes(e.code))e.preventDefault?.();
  const id=e.code+':'+e.location;if(state==='down'&&!e.repeat)keys.delete(id);
  if(!keys.has(id)&&keys.size>=256)queue.terminate('KEY_CAPACITY');
  if((state==='up'||e.repeat)&&!keys.has(id))keys.set(id,'host_ui');
  queue.admit({...common('key','game'),code:e.code||'Unidentified',location:e.location,state,repeat:!!e.repeat,is_composing:!!e.isComposing,modifiers:modifiers(e)},()=>{
   const owner=keys.get(id),routed=routeKey(e,state,owner);keys.set(id,owner??routed);return owner??routed;
  });if(state==='up')keys.delete(id);
 }
 listen(win,'keydown',e=>key(e,'down'),true);listen(win,'keyup',e=>key(e,'up'),true);
 return{reset(){for(const [key,owner]of keys)keys.set(key,owner==='engine_ui'?owner:'host_ui');},dispose:()=>keys.clear()};
}
// surface: the canvas whose drawing buffer the rows describe, where that is not the one that takes the input.
export function createOrderedPhysicalRouter({canvas,surface=()=>canvas,window:win=window,document:doc=document,queue,managePause=true,nowUs=()=>Math.floor(performance.now()*1000),
 routePointer=()=> 'game',routeKey=()=> 'game',routeWheel=()=> 'game',routeCapture=()=>{},onError=error=>{throw error;}}){
 let ready=false,disposed=false,paused=false,focused=true,gameFocused=true;const listeners=[],previousTabIndex=canvas.tabIndex;canvas.tabIndex=0;
 // This opt-in canvas owns touch gestures; browser page pan/pinch would cancel
 // the Pointer Events before the Luau recognizer could finish them.
 const style=canvas.style,previousTouchAction=style?.getPropertyValue('touch-action')??'',previousTouchPriority=style?.getPropertyPriority('touch-action')??'';
 style?.setProperty('touch-action','none');
 const active=()=>ready&&!disposed&&!paused&&!doc.hidden&&focused&&gameFocused;
 const common=(kind,route='control',origin='browser')=>({kind,route,origin,received_us:nowUs()});
 function listen(target,type,fn,options){
  const wrapped=e=>{if(disposed)return;try{fn(e);}catch(error){
   if(!queue.report().fault)try{queue.terminate(error.message??String(error));}catch{}onError(error);
  }};
  target.addEventListener(type,wrapped,options);listeners.push(()=>target.removeEventListener(type,wrapped,options));
 }
 const geometry=createGeometry(canvas,surface,win,queue,common);
 function reset(reason,id){
  queue.append({...common('reset','control','host_synthetic'),scope:id===undefined?'all':'pointer',...(id===undefined?{}:{pointer_id:id}),reason});
  pointers.reset(id);if(id===undefined)keys.reset();
 }
 function focus(value,scope,reason,origin='browser'){if(!ready)return;queue.append({...common('focus','control',origin),focused:value,scope});if(!value)reset(reason);}
 function beforeDown(){
  if(!ready||disposed||paused||doc.hidden)return;canvas.focus?.({preventScroll:true});
  const current=doc.hasFocus?.()??focused;
  if(current!==focused){focused=current;focus(current,'window','blur','host_synthetic');}
  if(focused&&!gameFocused){gameFocused=true;focus(true,'game',undefined,'host_synthetic');}
 }
 const pointers=createPointerSession({canvas,queue,common,point:geometry.point,active,isReady:()=>ready,beforeDown,listen,reset,routePointer,routeCapture});
 const keys=createKeySession({win,queue,common,active,listen,routeKey});
 function wheel(e){
  // A wheel event needs a point: none before the canvas first had a size.
  if(!active())return;const p=geometry.point(e),unit=['pixel','line','page'][e.deltaMode];if(!p)return;
  queue.admit({...common('wheel','game'),delta_x:e.deltaX,delta_y:e.deltaY,delta_z:e.deltaZ,unit,point:p,modifiers:modifiers(e)},()=>routeWheel(e));
 }
 // The official IME sink is still game UI. Its focus must not suspend canvas
 // pointer admission before the owning text-field gesture receives its up.
 const hostTarget=e=>e.target?.dataset?.unoneTextInput===undefined&&!!e.target?.closest?.('input,textarea,select,[contenteditable=true],#unone-developer');
 listen(canvas,'wheel',wheel,{passive:false});
 listen(win,'blur',()=>{focused=false;focus(false,'window','blur');});listen(win,'focus',()=>{focused=true;focus(true,'window');});
 // A player with its own lifecycle supplies one combined pause state.
 if(managePause){
  listen(doc,'visibilitychange',()=>{if(ready&&doc.hidden)reset('hidden');});
  listen(win,'unone-host-pause',()=>{paused=true;if(ready)reset('host_pause');});listen(win,'unone-host-resume',()=>{paused=false;});
 }
 listen(doc,'focusin',e=>{const next=!hostTarget(e);if(next===gameFocused)return;gameFocused=next;focus(next,'game','focus_left_game');});
 listen(win,'resize',()=>{if(active())geometry.viewport();});listen(win,'scroll',()=>{if(active())geometry.viewport();},true);
 return{
  network(state,peer,data){if(disposed)return;queue.append({...common('network','control','host_synthetic'),state,peer,...(data===undefined?{}:{data})});},
  activate(){if(disposed||ready)return;ready=true;focused=doc.hasFocus?.()??true;reset('load');geometry.viewport();focus(focused,'window','blur');},
  // For the player after each frame it draws: a canvas that had no size at activation and got one without a resize
  // or an input (the renderer sizing its buffer, a pane laid out) is reported then. Nothing once a mapping exists.
  syncViewport(){if(!disposed&&ready&&!doc.hidden&&geometry.revision()===0)geometry.viewport();},
  setPaused(value){if(paused===value)return;paused=value;if(value&&ready)reset('host_pause');},
  report:()=>({...queue.report(),admission:disposed?'disposed':active()?'active':ready?'suspended':'waiting_ready',viewport_revision:geometry.revision()}),
  dispose(){if(disposed)return;disposed=true;for(const remove of listeners)remove();pointers.dispose();keys.dispose();canvas.tabIndex=previousTabIndex;
   if(style?.getPropertyValue('touch-action')==='none'&&!style.getPropertyPriority('touch-action')){
    if(previousTouchAction)style.setProperty('touch-action',previousTouchAction,previousTouchPriority);else style.removeProperty('touch-action');
   }
  },
 };
}

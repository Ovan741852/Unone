// The player's hands on the game: pointers, keys and gamepads, and what one tick takes of them. The browser's events go
// straight to the input rows, or, where the game asks for ordered physical input, through a queue it acknowledges.
import {createLegacyPointerRouting,routeBrowserKey,routeBrowserPointer,createGamepadPolling} from '../shared/player-input.js';
import {createOrderedPhysicalQueue} from '../shared/ordered-physical-queue.mjs';
import {createOrderedPhysicalRouter} from '../shared/ordered-physical-router.mjs';
import {createNetworkHost} from '../shared/network-host.mjs';
import {worldFromPointer,projectScreenPointer} from '../shared/webgpu-snapshot.js';

const FOREIGN='input,textarea,select,[contenteditable=true],#unone-developer';

/**
 * `playing` tells whether the game takes input now; `unlock` lets sound start with a press; `onReport` hears the state of
 * the ordered queue.
 */
export function createControls({canvas,screen,ui,input,completion,playing,unlock,onReport,onError}){
 const gamepads=createGamepadPolling();
 let queue=null,router=null,epoch=0,inputProfile;
 let manual=null,hasWorldPointer=false,network=null;

 // A canvas whose box has no size (collapsed mid-gesture, a pane still opening) maps pointers through the last box it
 // had, so a release still lands as a release where the gesture was; before any box there is no position to give.
 let lastBox=null;
 function box(){
  const now=canvas.getBoundingClientRect(),sized=now.width>0&&now.height>0;
  if(sized)lastBox=now;
  return {rect:lastBox,sized};
 }
 // Percent of the stage from its bottom left corner.
 const within=(event,rect)=>({x:(event.clientX-rect.left)/rect.width*100,y:(1-(event.clientY-rect.top)/rect.height)*100});
 function sample(event,down){
  const view=ui.hits.view;
  if(!view)return null;
  const {rect,sized}=box();
  if(!rect)return null;
  const at=within(event,rect);
  return {position:sized?worldFromPointer(canvas,event,view):projectScreenPointer(canvas,at,view),screen_position:at,down};
 }
 function primary(event,down,kind){
  const at=sample(event,down);if(!at)return;
  input.updatePointer(at,kind);hasWorldPointer=true;
 }
 function secondary(event,down){
  const at=sample(event,input.pointer.down);if(!at)return;
  input.queueScreenAction('MouseRight',down,at);hasWorldPointer=true;
 }
 function middle(event,down){
  const at=sample(event,input.pointer.down);if(!at)return;
  input.queueScreenAction('MouseMiddle',down,at);input.updatePointer(at,'move');hasWorldPointer=true;
 }
 // The UI under a pointer has it first: a field, then a scroll view, then a button.
 function routeUi(event,kind){
  const {rect}=box();
  if(!rect)return false;
  const {x}=within(event,rect),y=100-(event.clientY-rect.top)/rect.height*100,hit=ui.hits.hitTest(x,y);
  return ui.text.pointer(event,kind,hit)||ui.scroll.pointer(event,kind,hit)||ui.hits.pointer({kind,pointerId:event.pointerId,x,y,
   share:phase=>phase==='cancel'?input.releasePointer():primary(event,phase!=='up',phase==='move'?'move':'edge')});
 }
 const routes={capture:id=>canvas.setPointerCapture(id),unlock,ui:routeUi,primary,secondary,middle,
  cancel(){input.releasePointer();input.releaseScreenActions();}};
 const uiRoutes={...routes,primary(){},secondary(){},middle(){},cancel(){}};

 // Who takes an ordered event: 'host_ui' (the page), 'engine_ui' (the game's UI) or 'game'.
 function orderedPointer(event,kind,owner){
  if(owner==='engine_ui')routeBrowserPointer(event,kind,uiRoutes);
  if(owner==='engine_ui'||owner==='host_ui')return owner;
  let owned=false;
  routeBrowserPointer(event,kind,{...routes,ui:owner==='game'?()=>false:(e,phase)=>{owned=routeUi(e,phase);return owned;}});
  return owned?'engine_ui':'game';
 }
 function orderedKey(event,state,owner){
  const down=state==='down';
  if(owner==='host_ui')return owner;
  if(owner==='engine_ui'){if(!ui.text.routeKey(event,down)&&down)ui.scroll.routeKey(event);return owner;}
  if(event.target?.dataset?.unoneTextInput===undefined&&event.target?.closest?.(FOREIGN))return 'host_ui';
  if(ui.text.routeKey(event,down)||down&&ui.scroll.routeKey(event))return 'engine_ui';
  routeBrowserKey(input,event,down);
  return 'game';
 }
 function publish(){if(router)onReport(router.report());}

 /** A new session begins: with an ordered profile nothing is held any more and its queue starts a new epoch. Without one what is held stays held. */
 function restart(){
  ui.text.setExternalInput(Boolean(inputProfile));
  if(!inputProfile)return;
  router?.dispose();queue=createOrderedPhysicalQueue({epoch:++epoch});
  ui.text.suspend();input.releaseAll();ui.hits.releaseAll();ui.scroll.cancel();
  router=createOrderedPhysicalRouter({canvas,surface:()=>screen.size(),queue,managePause:false,onError,
   routePointer:orderedPointer,routeKey:orderedKey,routeWheel:event=>ui.scroll.routeWheel(event)?'engine_ui':'game',
   routeCapture:event=>routeUi(event,'cancel')});
  ui.scroll.setExternalInput(true);publish();
 }

 // Without the ordered router a primary button held across input.releaseAll() needs a fresh pointerdown.
 const pointers=createLegacyPointerRouting(canvas,routes);
 function letGo(){ui.hits.releaseAll();input.releaseAll();if(!router)pointers.release();}
 for(const [type,kind] of [['pointerdown','down'],['pointermove','move'],['pointerup','up'],['pointercancel','cancel']])
  canvas.addEventListener(type,event=>{if(!router&&playing())pointers.route(event,kind);});
 canvas.addEventListener('contextmenu',event=>event.preventDefault());
 for(const [type,down] of [['keydown',true],['keyup',false]])
  window.addEventListener(type,event=>{if(!router&&playing()&&!ui.text.routeKey(event,down))routeBrowserKey(input,event,down);});
 window.addEventListener('blur',()=>{ui.text.suspend();letGo();});
 canvas.addEventListener('lostpointercapture',event=>{pointers.lostCapture(event.pointerId);if(!router)routeUi(event,'cancel');});

 return {
  /** The input profile the game declares, for every session from now on. */
  use(declared){inputProfile=declared;restart();},
  restart,
  activate(){router?.activate();},
  /** A queue that takes nothing more is not told: the game is ending, and this is part of it. */
  setPaused(value){if(!queue?.report().fault)router?.setPaused(value);publish();},
  syncViewport(){router?.syncViewport();publish();},
  /** Lets go of everything held, so nothing pressed before a pause is still down after it. */
  release(){manual=null;ui.text.suspend();ui.scroll.cancel();letGo();},
  /** The next tick takes this frame instead of the player's input (developer tools). */
  overrideNext(frame){manual=frame;},
  /** What one tick takes: the input frame, whether it is the player's own, and when its earliest event came. */
  take(){
   const live=manual==null;
   // Gamepads are polled once per tick (docs/input-gamepad.md).
   if(live)input.setGamepads(gamepads.poll());
   const frame=manual??input.consumeFrame();manual=null;
   // The earliest browser input this tick consumes; later events wait for the next tick.
   const consumed=live?completion.takeInput?.()??null:null;
   // The camera may follow a moving entity while the physical mouse stays still.
   // Reproject the consumed screen sample, preserving queued down/up edges and
   // leaving developer-supplied world coordinates untouched.
   if(live&&hasWorldPointer)frame.pointer={...frame.pointer,position:projectScreenPointer(canvas,frame.pointer.screen_position,ui.hits.view)};
   if(queue){
    if(!live)throw Error('INPUT_PHYSICAL_MANUAL_UNSUPPORTED: ordered ingress owns the tick batch');
    frame.physical=queue.lease();
   }
   return {frame,live,consumed};
  },
  /** The runtime took the ordered rows of a command, up to its receipt. */
  commit(receipt){queue?.commit(receipt);},
  /** The command failed: the queue takes nothing more, and says why. */
  terminate(message){try{queue?.terminate(message);}catch{}publish();},
  /** Why the ordered queue takes nothing more, null while it does. */
  get fault(){return queue?.report().fault??null;},
  /** The game's network commands. What arrives is input, so this needs an ordered profile; without one nothing connects. */
  syncNetwork(world){
   if(!router)return;
   network??=createNetworkHost({row:(state,peer,data)=>router.network(state,peer,data)});
   network.sync(world);
  },
  publish,
  gamepads:()=>gamepads.report(),
  dispose(){network?.dispose();router?.dispose();publish();},
 };
}

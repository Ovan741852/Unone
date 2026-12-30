// What the game is drawn with: the renderer, the canvas it draws on, and what takes their place when either is lost.
import {createRenderSurface} from './render-surface.mjs';
import {createPictureWait} from './playback-lifecycle.mjs';
import {createSpriteResourceHost} from '../shared/sprite-resource-host.mjs';
import {holesOf} from '../shared/player-completion.mjs';

// The player's pixel ratio for the drawing buffer: the device's, capped at 2.
const devicePixelRatio=()=>Math.min(window.devicePixelRatio||1,2);

/** Whether a picture a frame was painted without can still come, or failed for good. */
export function mayFill(reason,renderer){
 if(reason!=='world_assets_pending')return reason.endsWith('_assets_pending');
 const missing=renderer.images?.();
 return !missing||missing.loading.length>0||missing.failed.length===0;
}

/** `startingState` gives what a new renderer starts from: the world and the plan of its managed sprites. */
export function createScreen({canvas,layer,startingState}){
 // The canvas the game is on: #game, or the one that replaced it after a lost context. Input and layout stay with #game,
 // whose own buffer keeps the size it had.
 let shown=canvas,renderer=null,surface=null;
 // The managed sprites of the renderer. Their receipts continue the count of the renderer before it: Core drops what it
 // hears from an older epoch.
 let sprites=null,epoch=0;
 // Another renderer tried in place of a lost one, and whether it draws right now.
 let trial=null,trying=null;
 // The ratio the player set. One that a presentation hook set is the game's choice and stays.
 let appliedPixelRatio=null;

 const drawing=()=>trying??renderer;
 function openSprites(target){
  const host=createSpriteResourceHost(target,{after:epoch=Math.max(epoch,sprites?.epoch??0)});
  host.acceptSnapshot(startingState());
  return host;
 }
 function attach(next){
  renderer=next;appliedPixelRatio=next.pixelRatio?.()??null;
  sprites=trial?.target===next?trial.sprites:openSprites(next);
 }
 function detach(){
  renderer=null;epoch=Math.max(epoch,sprites?.epoch??0);sprites?.close();sprites=null;
 }
 // Keep #game as the input, layout and accessibility target for the entire
 // session. A replacement GPU surface sits below the cursor and ignores input.
 const replacementCanvas=({allowed,compose,switched,onError})=>({
  allowed,fatal:onError,
  failed:error=>console.warn('WEBGL_STANDBY_FAILED',error),
  open(){
   const canvas=document.createElement('canvas');
   canvas.setAttribute('aria-hidden','true');
   canvas.style.cssText='position:absolute;inset:0;width:100%;height:100%;visibility:hidden;pointer-events:none';
   layer.prepend(canvas);
   trial={canvas,target:null,sprites:null,wait:createPictureWait()};
   return canvas;
  },
  prepare(target){
   if(trial.target!==target)Object.assign(trial,{target,sprites:openSprites(target)});
   else trial.sprites.acceptSnapshot(startingState());
  },
  preview(frame,target,world){
   trying=target;
   try{
    switched();
    // As after the background: a picture that failed, or is late for a second, must not cost the player the game.
    const holes=holesOf([world,compose(frame,{paced:false},trial.canvas)]);
    return holes!==null&&trial.wait.over(holes.some(reason=>mayFill(reason,target)));
   }finally{trying=null;switched();}
  },
  show(canvas){
   shown=canvas;trial=null;
   canvas.dataset.unoneSurface='active';
   canvas.style.visibility='visible';
   document.body.dataset.playerSurface='replaced';
   window.dispatchEvent(new CustomEvent('unone-surface-replaced'));
  },
 });

 return {
  get renderer(){return renderer;},
  get canvas(){return shown;},
  /** What draws now: the renderer, or for a moment another one that is tried in its place. */
  get drawing(){return drawing();},
  /** The host of the renderer's managed sprites, null without a renderer. */
  get sprites(){return sprites;},
  /** Whether there is a renderer and its context is alive. */
  get canDraw(){return Boolean(renderer)&&renderer.isPresentationAvailable?.()!==false;},
  /** The pixels the UI, the cursor and input rows count in. Those of the canvas, but where the processor draws the world it
   *  has fewer, and the UI a canvas of its own. */
  size(target=shown){
   const own=drawing();
   if(!own?.uiCanvas)return target;
   const ratio=own.pixelRatio(),side=length=>Math.max(1,Math.round(length*ratio));
   return {width:side(canvas.clientWidth),height:side(canvas.clientHeight)};
  },
  // The renderer's actual ratio once it exists, so the runtime is told the drawing buffer's real size.
  pixelRatio:()=>renderer?.pixelRatio?.()??devicePixelRatio(),
  // A device pixel ratio change (browser zoom, another monitor) moves the drawing buffer with it.
  followPixelRatio(){
   const ratio=devicePixelRatio();
   if(appliedPixelRatio===null||ratio===appliedPixelRatio||typeof renderer?.setPixelRatio!=='function'||renderer.pixelRatio?.()!==appliedPixelRatio)return;
   renderer.setPixelRatio(ratio);appliedPixelRatio=ratio;
  },
  /**
   * Makes the renderer and draws from now on. `create` and `dispose` make and end one, `available` hears whether it can
   * draw, `switched` that another one draws the UI. `replacement` ({allowed, compose, onError}) lets another canvas take over
   * from one whose context does not come back; `compose` draws the UI over a frame.
   */
  open({createReader,create,dispose,available,switched,replacement=null}){
   surface=createRenderSurface({createReader,create,dispose,available,detach,
    attach(next){attach(next);switched();},
    recovery:replacement&&replacementCanvas({...replacement,switched})});
   return surface.start();
  },
  submit:(snap,draw)=>surface.submit(snap,draw),
  rebuild:()=>surface.rebuild(),
  checkRecovery(){surface?.checkRecovery();},
  close(){try{surface?.close();}catch(error){console.error(error);}},
 };
}

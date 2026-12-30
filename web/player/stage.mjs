// The box the game is shown in, and what its runtime is told of it: the size in drawing-buffer pixels, the safe area.
import {createStageSafeAreaReader} from '../shared/viewport-safe-area.mjs';

/**
 * `screen` knows the pixel ratio the game is drawn at; `session` is told; `redraw` asks for a frame.
 */
export function createStage({canvas,layer,screen,session,redraw,stopped,onError}){
 const readSafeArea=createStageSafeAreaReader(canvas);
 let display=null,sentSize=null,sentSafeArea=[0,0,0,0],queued=false;

 // The project's display (project.unone.json): with aspect "keep" the stage is the largest
 // rectangle of the design shape that fits the window, centred, the page showing around it;
 // otherwise it fills the window and the game takes the device's shape.
 function fit(){
  const keep=display?.aspect==='keep'&&display.width>0&&display.height>0;
  // Whole CSS pixels: the drawing buffer is sized from the rounded clientWidth/clientHeight, and a
  // fractional stage would scale it by a fraction of a pixel.
  const width=keep?Math.max(1,Math.floor(Math.min(innerWidth,innerHeight*display.width/display.height))):innerWidth;
  const height=keep?Math.max(1,Math.floor(width*display.height/display.width)):innerHeight;
  for(const element of [canvas,layer]){
   if(!keep){for(const property of ['inset','left','top','width','height'])element.style.removeProperty(property);continue;}
   Object.assign(element.style,{inset:'auto',left:`${Math.floor((innerWidth-width)/2)}px`,top:`${Math.floor((innerHeight-height)/2)}px`,width:`${width}px`,height:`${height}px`});
  }
 }
 function size(){
  const ratio=screen.pixelRatio();
  return [Math.max(1,Math.floor(canvas.clientWidth*ratio)),Math.max(1,Math.floor(canvas.clientHeight*ratio))];
 }
 function follow(){fit();screen.followPixelRatio();}
 const heard=()=>session.running&&!stopped.aborted;
 // Only what it has not been told.
 async function tell(){
  queued=false;
  if(!heard())return;
  const [width,height]=size(),safe=readSafeArea(),changes=[];
  if(sentSize?.[0]!==width||sentSize?.[1]!==height){
   sentSize=[width,height];
   changes.push(session.request({kind:'viewport',width,height}).then(value=>session.accept(value,{reset:true})));
  }
  if(safe&&safe.some((n,i)=>n!==sentSafeArea[i])){
   sentSafeArea=safe;
   changes.push(session.request({kind:'safeArea',value:safe}));
  }
  try{await Promise.all(changes);}catch(error){onError(error);}
 }
 return {
  /** A project is about to be loaded: the stage takes its display, and the project the size it starts with. */
  open(project){
   display=project.config?.display??null;fit();
   project.viewport_aspect=canvas.clientWidth/canvas.clientHeight;
   project.viewport_size=sentSize=size();
   project.viewport_safe_area=sentSafeArea=readSafeArea()??[0,0,0,0];
  },
  // Resize events come in bursts while a window edge is dragged: the stage and pixel ratio follow
  // each one, the runtime hears once a frame.
  changed(){
   follow();redraw();
   if(heard()&&!queued){queued=true;requestAnimationFrame(tell);}
  },
  /** Follows the window now; resolves once the runtime has the size. */
  settle(){follow();return tell();},
 };
}

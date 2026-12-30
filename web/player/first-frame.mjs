// When the game is on screen for the first time: what the renderer, the UI and the cursor each say of the last drawing.

// These draws were made, with a hole where the missing picture belongs or, for a held UI, with the composition before.
const INCOMPLETE=new Set(['world_assets_pending','ui_assets_pending','ui_held','cursor_assets_pending']);

/**
 * The state completeStartupPresentation (shared/startup-presentation.mjs) waits on. `checked`: the renderer proves its
 * raster itself and has its own gate; otherwise the context's events and the outcome of the drawing decide.
 */
export function watchFirstFrame({canvas,screen,completion,checked}){
 const gate=checked?screen.renderer.startupPresentation:null;
 if(checked&&!gate)throw Error('PLAYER_STARTUP_PRESENTATION_CONTRACT_MISSING');
 let incomplete=false,contextLost=false;
 const listeners=new Set(),notify=()=>{for(const listener of listeners)listener();};
 const lost=()=>{contextLost=true;notify();},restored=()=>{contextLost=false;notify();};
 canvas.addEventListener('webglcontextlost',lost);canvas.addEventListener('webglcontextrestored',restored);
 return {
  sample(){
   const world=gate?gate.sample():{state:contextLost||!screen.canDraw?'lost':'presented'},combined=completion.outcome();
   // reason: what the last draw still waited for, so that waiting is told apart from a picture that will not settle.
   if(incomplete&&world.state!=='lost'&&(combined.status==='completed'||INCOMPLETE.has(combined.reason)))return {state:'presented',token:null};
   if(world.state!=='presented')return world.state==='needs_draw'&&combined.reason?{...world,reason:combined.reason}:world;
   if(combined.status==='unknown')throw Error('PLAYER_COMPLETION_CONTRACT_MISSING: world, UI and cursor must report explicit completion');
   return combined.status==='completed'?world:{state:'needs_draw',reason:combined.reason};
  },
  // Without the checked gate, the renderer still reports a link-loss wait opening or closing (no context event).
  subscribe(listener){
   listeners.add(listener);
   const unsubscribe=gate?gate.subscribe(listener):screen.renderer.subscribePresentation?.(listener);
   return()=>{listeners.delete(listener);unsubscribe?.();};
  },
  /** What is missing will not come: opens the game without it where a frame can show a hole. */
  openIncomplete(reason){
   if(!INCOMPLETE.has(reason))return false;
   incomplete=true;
   console.error(`PLAYER_STARTUP_INCOMPLETE: ${reason}: ${screen.renderer.images?.().loading.join(', ')||'an asset that never arrived'}; the game opens without it`);
   return true;
  },
  close(){
   canvas.removeEventListener('webglcontextlost',lost);canvas.removeEventListener('webglcontextrestored',restored);
   listeners.clear();
  },
 };
}

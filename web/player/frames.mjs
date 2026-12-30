// One drawing of the game: the world, the effects over it, its UI and its cursor, and whether that was a whole frame.
import {mayFill} from './screen.mjs';

/**
 * `playback` tells whether to draw and hears that a frame was seen; `paused` whether time stands still. `stats` adds what
 * the other parts of the player report to `document.body.dataset.playerPerformance`.
 */
export function createFrames({screen,session,ui,controls,completion,playback,profile,profileWindow=null,paused,stats}){
 let drawnMs=0,count=0,lastStats=null;
 // The first pictures go without the effects over the UI: linking their program would hold them back. Zero where the start
 // had the time for it, behind a loading page that waits for every file or behind a site's cover.
 let effectsAfter=12;
 function drawEffects(target,frame,source){
  if(!effectsAfter)target.drawOverlay?.(frame,{wait:false});else if(source!=='startup')effectsAfter--;
 }
 // Diagnostics attributes are rewritten only when they change: a write is a DOM mutation.
 function tell(name,text){if(document.body.dataset[name]!==text)document.body.dataset[name]=text;}

 // `at` is what asked for the frame: {source, raf, started, inFlight, budget}.
 function compose(span,at,target,frame){
  const token=playback.generation,began=performance.now();
  profile.mark(span,'interpolation_sample');
  // The loading page still covers these: nothing on screen has to keep moving.
  const options=at.source==='startup'?{paced:false}:undefined;
  const world=profile.within(span,'renderer_draw',()=>target.draw(frame,options));
  screen.sprites?.collect();
  const uiOutcome=ui.draw(frame,{paced:at.source==='scheduler_raf'&&!paused(),frameStart:at.raf});
  drawEffects(target,frame,at.source);
  profile.set(span,()=>ui.tree.assetDiagnostics());profile.mark(span,'ui_draw');
  drawnMs=performance.now()-began;
  const cursor=ui.cursor.update(frame.world.ui_cursor);
  tell('playerCursor',JSON.stringify(ui.cursor.report()));
  const outcome=completion.finish(world,uiOutcome,cursor,frame.world.frame,performance.now(),at.source,at.raf,at.started,at.inFlight,at.budget);
  // What the player sees decides what a press means: a missing picture changes neither buttons nor camera.
  // The raw loss bit can change during submission, before DOM events arrive.
  const holes=completion.holes();
  if(holes&&screen.canDraw&&token===playback.generation){
   ui.hits.commit(frame);
   if(playback.needsFrame)playback.presented(token,holes.some(reason=>mayFill(reason,screen.renderer))?'late':'completed');
  }
  if(++count%30===0){
   lastStats={render_ms:drawnMs,...screen.renderer.metrics(),ui:ui.tree.report(),drawing_buffer:[screen.canvas.width,screen.canvas.height],...stats()};
   document.body.dataset.playerPerformance=JSON.stringify(lastStats);
  }
  tell('playerFrame',String(frame.world.frame));
  controls.syncViewport();
  profile.mark(span,'host_publish');
  profileWindow?.frame(drawnMs,{start_ms:began,frame:session.snapshot.world?.frame??session.snapshot.frame,paused:paused()});
  return outcome;
 }
 return {
  /** Draws the newest state. `raf` and `started` are the frame callback's own time and when it began. */
  draw(raf=null,started=null,inFlight=false,source='manual',budget=1000/60){
   if(!playback.canDraw)return;
   return profile.draw(session.snapshot,paused(),span=>{
    const at={source,raf,started:Number.isFinite(started)?started:performance.now(),inFlight,budget};
    completion.attempt();
    try{return screen.submit(paused()||playback.needsFrame||playback.canPlay===false,(target,frame)=>compose(span,at,target,frame));}
    catch(error){completion.error(source,raf,at.started,inFlight,performance.now(),session.snapshot?.world?.frame,budget);throw error;}
   });
  },
  /** The effects over the UI are ready: the next frame has them. */
  showEffects(){effectsAfter=0;},
  get count(){return count;},
  get lastStats(){return lastStats;},
 };
}

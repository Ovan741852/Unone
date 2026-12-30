// Explicit opt-in host profiling (?unone_profile=1). Off, every site here is one branch.
import {createPlayerProfiler,playerProfileOptions} from '../shared/raster-diagnostics.mjs';

export function createPlayerProfile(profiler=null){
 let flight=null,drawnSource=null;
 return {
  get profiler(){return profiler;},
  /** Starts the profile the address asks for and gives it to the page. `packs` gives the packs of this run, if any. */
  open(search,{observeUi,rebuildRenderer,packs}){
   const options=playerProfileOptions(search);
   if(!options)return;
   profiler=createPlayerProfiler({limit:options.limit,publishTarget:document.body});
   document.body.dataset.playerProfileEnabled='1';
   observeUi(attrs=>profiler.record('ui_asset','ok',attrs));
   const report=()=>{const files=packs();return files?{...profiler.report(),packs:files.report()}:profiler.report();};
   window.unonePlayerProfile=Object.freeze({rebuildRenderer,report,clear:()=>profiler.clear(),publish:()=>profiler.publish()});
  },
  /** One drawing. `run` gets the span its parts are marked on, null without a profile. */
  draw(snapshot,paused,run){
   if(!profiler)return run(null);
   const source=profiler.sourceOf(snapshot),span=profiler.begin('draw',{source_command:source,snapshot_frame:snapshot?.world?.frame??null,redraw:source!==null&&source===drawnSource,paused});
   drawnSource=source;
   let outcome;try{outcome=run(span);}catch(error){profiler.end(span,'error',{error});throw error;}
   profiler.end(span,profiler.outcomeOf(span)??'returned');
   return outcome;
  },
  /** One command of ticks, as `draw`. */
  async update(run){
   if(!profiler)return run(null);
   const span=profiler.begin('update');flight=span.id;
   try{await run(span);}catch(error){profiler.end(span,'error',{error});throw error;}
   profiler.end(span,'ok');
  },
  /** A tick was asked for while a command runs: it shares that one. */
  joined(){profiler?.record('update_request','coalesced',{joined:flight});},
  mark(span,name){if(span)profiler.mark(span,name);},
  /** `read` is asked only where a profile keeps the answer. */
  set(span,read){if(span)profiler.set(span,read());},
  within(span,name,run){return span?profiler.within(span,name,run):run();},
  sourceOf:snapshot=>profiler.sourceOf(snapshot),
  wake(wake){
   if(!profiler)return;
   const {error,...attrs}=wake;if(error)attrs.error=error;
   try{profiler.record('wake',wake.cancelled?'cancelled':error?'error':'ok',attrs);}
   catch(error){try{document.body.dataset.playerProfileError=String(error?.message??error).slice(0,128);}catch{}}
  },
  publish(){profiler?.publish();},
 };
}

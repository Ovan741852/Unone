// window.unonePlayerPerformance: what a tool can ask a running player, and the feed it can have written to the page.
import {installPlayerPerformanceAccessor} from '../shared/player-completion.mjs';
import {createPlayerPerformanceFeed} from '../shared/player-performance-feed.mjs';
import {playerMemorySnapshot} from '../shared/player-memory.mjs';

const OPTIONS=['windowMs','includeRafSamples','includeRafTicks','includeMemory'];

/**
 * `run` gives what each answer says of the run ({droppedSteps, paused, backend}), `parts` the reports of the other parts,
 * and `owners` those that hold memory: they walk their resources, so they are asked only on request.
 */
export function createPlayerPerformance({completion,run,parts,owners}){
 function read(options={}){
  if(!options||typeof options!=='object'||Array.isArray(options)||Object.keys(options).some(key=>!OPTIONS.includes(key))
   ||Object.hasOwn(options,'includeMemory')&&typeof options.includeMemory!=='boolean')throw Error('PLAYER_PERFORMANCE_OPTIONS_INVALID');
  const memory=options.includeMemory?{memory:playerMemorySnapshot(owners())}:{};
  const {windowMs=5000,includeRafSamples=false,includeRafTicks=false}=options;
  return Object.freeze({...completion.snapshot({...run(),windowMs,includeRafSamples,includeRafTicks}),...parts(),...memory});
 }
 const removeAccessor=installPlayerPerformanceAccessor(window,read);
 let feed=createPlayerPerformanceFeed({search:location.search,target:document.body,
  read:()=>read({windowMs:1500,includeRafSamples:true}),now:()=>performance.now()});
 function failed(error){try{document.body.dataset.playerCompletionFeedError=String(error?.message??error);}catch{}}
 function stopFeed(){
  const retiring=feed;feed=null;
  try{retiring?.dispose();}catch(error){failed(error);}
 }
 return {
  publish(){try{feed?.publish();}catch(error){stopFeed();failed(error);}},
  stopFeed,
  dispose(){removeAccessor();stopFeed();},
 };
}

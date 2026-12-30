// Official checked presentation startup only. No simulation/backend/tick ownership.
export function startupCancelled(){const error=Error('PLAYER_STARTUP_CANCELLED');error.name='AbortError';return error;}
function active(signal){if(signal?.aborted)throw startupCancelled();}
export async function adoptStartupRenderer(factory,{signal,dispose}={}){
 active(signal);const renderer=await factory();
 if(signal?.aborted){dispose?.(renderer);throw startupCancelled();}return renderer;
}
export function abortable(promise,signal){
 active(signal);return new Promise((resolve,reject)=>{
  const abort=()=>{signal?.removeEventListener('abort',abort);reject(startupCancelled());};
  signal?.addEventListener('abort',abort,{once:true});
  Promise.resolve(promise).then(value=>{signal?.removeEventListener('abort',abort);resolve(value);},error=>{signal?.removeEventListener('abort',abort);reject(error);});
  if(signal?.aborted)abort();
 });
}
function nextStartupFrame(action,services){
 const {signal,nextFrame,cancelFrame}=services;active(signal);
 return new Promise((resolve,reject)=>{
  let id=null;const abort=()=>{if(id!==null)cancelFrame(id);signal?.removeEventListener('abort',abort);reject(startupCancelled());};
  signal?.addEventListener('abort',abort,{once:true});
  id=nextFrame(()=>{signal?.removeEventListener('abort',abort);try{active(signal);resolve(action());}catch(error){reject(error);}});
  if(signal?.aborted)abort();
 });
}
function waitForContext(services,budget){
 const {sample,subscribe,signal,timer,clearTimer,now}=services;active(signal);
 const remaining=budget.limit-budget.used;if(remaining<=0)throw Error('PLAYER_STARTUP_CONTEXT_RECOVERY_TIMEOUT');
 return new Promise((resolve,reject)=>{
  const began=now();let settled=false,unsubscribe=null,timeout=null;
  function finish(error){if(settled)return;settled=true;budget.used+=Math.max(0,now()-began);
   unsubscribe?.();if(timeout!==null)clearTimer(timeout);signal?.removeEventListener('abort',abort);error?reject(error):resolve();}
  const abort=()=>finish(startupCancelled());
  function wake(){try{active(signal);if(now()-began>=remaining)throw Error('PLAYER_STARTUP_CONTEXT_RECOVERY_TIMEOUT');
   if(sample().state!=='lost')finish();}catch(error){finish(error);}}
  unsubscribe=subscribe(wake);if(settled){unsubscribe();return;}
  signal?.addEventListener('abort',abort,{once:true});wake();
  if(!settled)timeout=timer(()=>finish(Error('PLAYER_STARTUP_CONTEXT_RECOVERY_TIMEOUT')),remaining);
 });
}
// A frame that waits for pictures is not an unstable presentation. Counting its redraws made the time a device had to
// decode them depend on its screen: 32 frames are half a second at 60 Hz and a quarter at 120 Hz, and a phone that needed
// longer never opened its game. So such a frame waits for what it asked for, and none of the attempts are spent.
const ARRIVING=new Set(['world_assets_pending','frame_resources_pending','ui_assets_pending','ui_held','cursor_assets_pending']);
export async function completeStartupPresentation(options){
 const services={nextFrame:f=>requestAnimationFrame(f),cancelFrame:n=>cancelAnimationFrame(n),
  timer:(f,ms)=>setTimeout(f,ms),clearTimer:n=>clearTimeout(n),now:()=>performance.now(),...options};
 const {draw,waitForAssets,sample,commit,signal,now,timer,clearTimer,onState=()=>{}}=services;
 const maxAttempts=options.maxAttempts??32,budget={limit:options.maxLostWaitMs??60000,used:0};let attempts=0;
 // How long a frame may stay incomplete when nothing is left to wait for: an asset that will never come.
 const maxPending=options.maxPendingWaitMs??10000;let pending=0,late=false;
 // How long nothing may arrive while pictures are on their way: a connection that hangs never ends a request by itself.
 const maxSilent=options.maxSilentWaitMs??20000,SECOND=1000,onTheWay=options.onTheWay??(()=>0);
 const emit=phase=>onState({phase,attempts,max_attempts:maxAttempts,lost_wait_ms:budget.used,max_lost_wait_ms:budget.limit,pending_wait_ms:pending,max_pending_wait_ms:maxPending});
 function drawAttempt(){active(signal);if(attempts>=maxAttempts)throw Error('PLAYER_STARTUP_PRESENTATION_UNSTABLE');attempts++;emit('drawing');draw();}
 function drawArriving(){active(signal);emit('drawing');draw();}
 async function assets(){
  emit('assets');if(late||pending>=maxPending)return;
  const all=abortable(waitForAssets(),signal).then(()=>true);let silent=0,left=onTheWay();
  // Counted in seconds that ran, so that a page in the background, whose timers sleep, does not give up.
  while(!await within(all,SECOND)){
   const now=onTheWay();silent=now===left?silent+SECOND:0;left=now;
   if(silent>=maxSilent){pending=maxPending;all.catch(()=>{});break;}
  }
  active(signal);
 }
 function within(work,ms){
  return new Promise((resolve,reject)=>{
   const id=timer(()=>resolve(false),ms);work.then(value=>{clearTimer(id);resolve(value);},error=>{clearTimer(id);reject(error);});
  });
 }
 try{
  drawAttempt();await assets();drawAttempt();
  for(;;){
   active(signal);const state=sample();
   if(state.state==='lost'){emit('waiting-context');await waitForContext(services,budget);continue;}
   if(ARRIVING.has(state.reason)){
    // One picture that never comes is no reason to keep a player out: the host may open with what there is.
    if(pending>=maxPending){if(!late&&(late=options.openIncomplete?.(state.reason)===true))continue;throw Error('PLAYER_STARTUP_ASSETS_TIMEOUT: '+state.reason);}
    await assets();const began=now();await nextStartupFrame(drawArriving,services);
    // A hidden page gets no frames: a long gap counts as one second.
    pending+=Math.min(1000,Math.max(0,now()-began));continue;
   }
   if(state.state!=='presented'){emit('redraw');await nextStartupFrame(drawAttempt,services);await assets();continue;}
   emit('frame-barrier');const committed=await nextStartupFrame(()=>{
    emit('committing');if(sample().state!=='presented')return false;active(signal);
    if(commit()===false)return false;emit('ready');return true;
   },services);
   if(committed)return;
  }
 }catch(error){emit(error?.name==='AbortError'?'cancelled':'failed');throw error;}
}

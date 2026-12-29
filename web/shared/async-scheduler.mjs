// The legacy combined driver accepts a tick before it draws. The Web player
// uses createPlaybackClocks below. It calls this driver with render:null, so
// a wake is a simulation deadline and never waits for the display.
// Worker lookahead batches due ticks. "shown" in the stepping protocol gates
// acceptance until the previous wake finishes, independent of GPU completion.
//
// Late ticks are made up only as far as they fit: a wake runs as many as take
// CATCH_UP_STEPS steps of time at the pace of the last ones, and one at least.
// Ticks that outlast their own step cannot be made up, and trying would show a
// frame only every maxCatchUpSteps ticks: 10 a second instead of 50. The game
// runs slower for as long as they do instead.
export function createAsyncScheduler({
 tick,render,onError=console.error,onVisibilityChange=()=>{},onWake=null,onWakeDiagnostic=null,
 onRafEnd=null,onPreparationStart=null,onPreparationEnd=null,
 stepMs=1000/60,maxCatchUpSteps=5,now=()=>performance.now(),
 raf=cb=>requestAnimationFrame(cb),cancelRaf=id=>cancelAnimationFrame(id),
 visibilityTarget=globalThis.document,ahead=false,workMs=null,
}={}){
 if(typeof tick!=='function'||(render!==null&&typeof render!=='function'))throw TypeError('async scheduler requires tick() and render()');
 if(!Number.isFinite(stepMs)||stepMs<=0)throw RangeError('stepMs must be positive');
 if(!Number.isInteger(maxCatchUpSteps)||maxCatchUpSteps<=0)throw RangeError('maxCatchUpSteps must be a positive integer');
 // RAF timestamps may be rounded to tenths of a millisecond. Retain any early
 // step as negative debt; this never adds simulation time or erases that debt.
 const toleranceMs=Math.min(.25,stepMs/100);
 let started=false,paused=false,busy=false,last=0,acc=0,frame=null,generation=0,dropped=0,attached=false;
 let diagnosticGeneration=null,diagnosticFailures=0;
 // ahead: the command that runs, the accepted one no RAF has drawn yet, and what lets the running one be accepted.
 let flight=null,landed=null,show=null;
 const LEAD_HOLD=120,slowMs=stepMs*.8,CATCH_UP_STEPS=2;
 let lead=0,interval=0,early=0;
 // What one of the last ticks took. A single slow one only puts the rest of the debt off to the next wake.
 let pace=0;
 const stepLimit=()=>pace>0?Math.min(maxCatchUpSteps,Math.max(1,Math.floor(CATCH_UP_STEPS*stepMs/pace))):maxCatchUpSteps;
 const hidden=()=>visibilityTarget?.hidden===true||visibilityTarget?.visibilityState==='hidden';
 function release(){const resolve=show;show=null;resolve?.();}
 function resetClock(){last=now();acc=0;lead=0;early=0;pace=0;generation++;release();}
 function cancelFrame(){if(frame!==null){cancelRaf(frame);frame=null;}}
 function schedule(){if(started&&!hidden()&&!busy&&frame===null)frame=raf(draw);}
 function stop(){started=false;resetClock();cancelFrame();if(attached){visibilityTarget?.removeEventListener?.('visibilitychange',visibility);attached=false;}}
 function beginWakeDiagnostic(token,at,began,elapsed){
  const record={source:'raf',raf_time_ms:at,wake_start_ms:began,generation:token,reset_before_wake:diagnosticGeneration!==token,
   elapsed_ms:elapsed,acc_before_ms:acc,acc_after_elapsed_ms:acc,acc_after_ms:acc,due:0,admitted:0,lost:0,attempted_steps:0,
   dropped_before:dropped,paused,hidden:hidden(),error:null,step_ms:stepMs,tolerance_ms:toleranceMs,max_catch_up_steps:maxCatchUpSteps,
   step_scope:'Successful awaited scheduler tick calls; a coalesced host request is not a second Core update.'};
  diagnosticGeneration=token;return record;
 }
 function finalizeWakeDiagnostic(record,end,steps){
  record.wake_end_ms=end;record.generation_end=generation;record.reset_during_wake=generation!==record.generation;
  record.actual_steps=steps;record.acc_current_ms=acc;record.dropped_delta=dropped-record.dropped_before;
  record.paused_end=paused;record.cancelled=!started||hidden()||record.reset_during_wake||(!record.paused&&paused);
  record.wall_scope='Wake body through preparation finalization, before RAF/wake observers; overlaps update/draw, not additive CPU.';
 }
 function emitWakeDiagnostic(record){
  // Observation is never game control. A broken optional sink cannot prevent
  // the legacy observer, change the clock or reject the RAF continuation.
  try{onWakeDiagnostic(record);}catch{diagnosticFailures++;}
 }
 const running=token=>started&&!hidden()&&!paused&&token===generation;
 // The ticks started here run while the page draws. The promise never rejects: the RAF that draws them owns the failure.
 function launch(count,token){
  const tag=onPreparationStart?.(),start=now();
  acc-=count*stepMs;
  // Between RAFs the accepted ticks are still to be drawn; within one the draw follows at once.
  let shown;if(!busy){early+=count;shown=new Promise(resolve=>{show=resolve;});}
  let work;try{work=Promise.resolve(tick(true,count,shown));}catch(error){work=Promise.reject(error);}
  const finish=error=>{
   const end=now(),took=error||!workMs?end-start:workMs();
   flight=null;landed={token,tag,start,end,took,steps:count,error};
   if(error||!running(token))return;
   pace=took/count;
   if(took>=slowMs)lead=LEAD_HOLD;else if(lead>0)lead--;
   if(!busy&&leads())launch(Math.min(stepLimit(),Math.max(1,dueSteps())),token);
  };
  flight=work.then(()=>finish(null),error=>finish({cause:error}));
 }
 const dueSteps=()=>Math.floor((acc+toleranceMs)/stepMs);
 const leads=()=>lead>0&&interval>=stepMs*.9&&acc+toleranceMs>=0;
 async function land(at){
  if(!landed)await flight;
  const done=landed;landed=null;
  onPreparationEnd?.(done.tag,at,done.start,done.end,done.steps,done.error!==null||!running(done.token),stepMs,[done.took]);
  if(done.error&&done.token===generation)throw done.error.cause;
 }
 async function draw(timestamp){
  frame=null;if(!started||hidden()||busy)return;
  const token=generation,at=Number.isFinite(timestamp)?timestamp:now(),began=now(),elapsed=Math.max(0,at-last);
  last=at;interval=elapsed;busy=true;let steps=0,error=null,preparationStart=null,tag,preparationReported=false,submissionStart=null,submissionEnd=null;
  // Each awaited tick's wall time, in order (one that threw included), for the preparation observer only: with a
  // main-thread runtime the ticks and the submission run in one browser task, so a long task can be split into them.
  let ticks=null;
  const diagnostic=onWakeDiagnostic?beginWakeDiagnostic(token,at,began,elapsed):null;
  try{
   if(landed||flight)await land(at);
   if(!paused&&token===generation){
    acc+=elapsed;const due=dueSteps(),lost=Math.max(0,due-maxCatchUpSteps);
    if(diagnostic)diagnostic.acc_after_elapsed_ms=acc;
    dropped+=lost;acc-=lost*stepMs;
    const count=Math.min(stepLimit(),dueSteps());
    if(diagnostic){diagnostic.due=due;diagnostic.admitted=count;diagnostic.lost=lost;diagnostic.acc_after_ms=acc;}
    if(ahead){
     const starting=flight?0:count>0?count:leads()?1:0;
     if(starting>0)launch(starting,token);
     steps=early+starting;early=0;
     if(diagnostic){diagnostic.acc_after_ms=acc;diagnostic.attempted_steps=steps;}
    }else if(count>0){
     preparationStart=now();tag=onPreparationStart?.();if(onPreparationEnd)ticks=[];
     while(steps<count&&started&&!hidden()&&!paused&&token===generation&&acc+toleranceMs>=stepMs){acc-=stepMs;if(diagnostic){diagnostic.acc_after_ms=acc;diagnostic.attempted_steps++;}
      if(ticks){const tickStart=now();try{await tick(steps+1>=count);}finally{ticks.push(now()-tickStart);}}else await tick(steps+1>=count);steps++;}
     preparationReported=true;onPreparationEnd?.(tag,at,preparationStart,now(),steps,!started||hidden()||paused||token!==generation,stepMs,ticks);
    }
   }
   if(!render&&!ahead&&steps>0)pace=(now()-preparationStart)/steps;
   if(render&&started&&!hidden()&&token===generation){
    // The originating browser RAF timestamp survives awaits. Only this known
    // synchronous submission continuation contributes callback_sync_wall;
    // worker/job waits belong to preparation_wall, never sync CPU/wall work.
    submissionStart=now();if(!ahead&&steps>0)pace=(submissionStart-preparationStart)/steps;
    try{render(at,submissionStart,false,'scheduler_raf',stepMs);}finally{submissionEnd=now();}
   }
  }catch(cause){
   if(diagnostic)diagnostic.error=String(cause?.message??cause);
   // Teardown can reject an in-flight worker request after stop(), or after
   // a new clock/generation has replaced it. Only its current owner may fail
   // the scheduler; an obsolete continuation must not stop a restarted one.
   if(started&&token===generation){error=String(cause?.message??cause);stop();onError(cause);}
  }
  finally{
   release();
   if(preparationStart!==null&&!preparationReported)onPreparationEnd?.(tag,at,preparationStart,now(),steps,true,stepMs,ticks);
   busy=false;
   // Capture the old generation/debt and body endpoint before any completion,
   // feed or legacy observer can consume time or reset the scheduler clock.
   if(diagnostic)finalizeWakeDiagnostic(diagnostic,now(),steps);
   try{if(submissionStart!==null)onRafEnd?.(at,submissionStart,submissionEnd,false,stepMs,began);
    onWake?.({source:'raf',start_ms:began,end_ms:now(),timestamp_ms:at,elapsed_ms:elapsed,steps,busy:false,dropped_steps:dropped,error});}
   finally{try{if(diagnostic)emitWakeDiagnostic(diagnostic);}finally{schedule();}}
  }
 }
 function visibility(){resetClock();cancelFrame();onVisibilityChange({visible:!hidden()});schedule();}
 // A draw-only restart never admits a simulation tick, even for a single RAF.
 function setMode(mode){
  if(mode==='stopped'){if(started)stop();return;}
  if(mode!=='draw'&&mode!=='play')throw RangeError('Unknown scheduler mode');
  const hold=mode==='draw';
  if(started&&paused===hold)return;
  started=true;paused=hold;resetClock();
  if(!attached){visibilityTarget?.addEventListener?.('visibilitychange',visibility);attached=true;}
  schedule();
 }
 return {
  setMode,start(){if(!started)setMode('play');},
  pause(){paused=true;resetClock();},resume(){paused=false;resetClock();schedule();},stop,resetClock(){resetClock();cancelFrame();schedule();},
  get totalDroppedSteps(){return dropped;},get busy(){return busy;},
  get wakeDiagnosticFailures(){return diagnosticFailures;},
  /** Whether a wake at this time would start a tick, and when the next one is due. Debt that a wake left waits for that too. */
  due:at=>acc+Math.max(0,at-last)+toleranceMs>=(lead>0?0:stepMs),
  deadline(){const rest=(acc+toleranceMs)%stepMs;return last+(rest<0?0:stepMs)-rest+toleranceMs;},
 };
}

// A fixed simulation deadline and a display refresh are different clocks, and either may run alone. Where there is a
// display, its frames start the ticks that are due: a timer drifts across the refresh, and while it does, frames without
// a new tick alternate with frames that skip one. The timer steps in for a frame that does not come. The display never
// awaits a Worker. The shared stepping policy still bounds catch-up and serializes commands.
// repeats: whether another draw of what a complete one showed can look different (it moves between publications).
const FRAME_GRACE_MS=25;
export function createPlaybackClocks({
  render,repeats=()=>true,tick,canTick=null,onError=console.error,onRafEnd,stepMs=1000/60,now=()=>performance.now(),
  raf=fn=>requestAnimationFrame(fn),cancelRaf=id=>cancelAnimationFrame(id),
  schedule=(fn,ms)=>setTimeout(fn,ms),cancel=clearTimeout,...policy
}){
  // pending: the clock's next wake and its timer; began: when the last one did; load: how long they take of late.
  // frames: how many came since the timer last ran a wake; waits: whether it leaves the next one to them.
  // fresh: ticks ended that no frame has shown; prompt: ticks end within the frame callback that starts them (turn), as
  // those of a main-thread runtime do. shown: the last draw was complete and nobody asked for another since.
  let mode='stopped', displayId=null, pending=null, began=null, load=0, frames=0, waits=false, fresh=false, prompt=true, turn=null, shown=false;
  function wake(fn){
    const start=now();
    if(began!==null)load+=(start-began-load)/8;
    // Ticks that take most of their step leave no time to wait for a frame, less so where the page draws beside them.
    const grace=waits&&load<stepMs*(prompt?.5:.75)?FRAME_GRACE_MS:0;
    const timer=schedule(()=>{waits=frames>0;frames=0;run(now());},Math.max(1,Math.ceil(clock.deadline()-start+grace)));
    pending={timer,fn};
    return timer;
  }
  function run(at){
    const {fn}=pending;pending=null;began=now();fn(at);
  }
  function failure(error){setMode('stopped');onError(error);}
  async function admit(...args){
    if(canTick&&!(canTick()&&mode==='play'))return;
    const own=turn;if(own)prompt=false;
    await tick(...args);
    fresh=true;if(own&&own===turn)prompt=true;
  }
  const clock=createAsyncScheduler({...policy,tick:admit,render:null,now,stepMs,
    visibilityTarget:null,onError:failure,raf:wake,cancelRaf:id=>{pending=null;cancel(id);}});
  function requestDisplay(){
    if(displayId===null&&mode!=='stopped'&&render)displayId=raf(display);
  }
  function display(at){
    displayId=null;
    if(mode==='stopped')return;
    const start=now();frames++;waits=true;
    // Behind its deadlines a main-thread runtime has ticks in between: this frame shows those and starts none.
    if(mode!=='play'||!pending||!clock.due(at)||fresh&&prompt){paint(at,start);return;}
    // Ticks and drawing together may outlast the refresh; asked for only then, the next frame would miss that one too.
    if(prompt)requestDisplay();
    turn={};cancel(pending.timer);run(at);settle(at,start,prompt?200:32);
  }
  // The ticks of a main-thread runtime end within the microtasks of this callback, some ten of them each, so its frame
  // shows them. Those of a Worker take longer: they are for the next frame.
  function settle(at,start,left){
    if(clock.busy&&left>0)queueMicrotask(()=>settle(at,start,left-1));else{turn=null;paint(at,start);}
  }
  function paint(at,woke){
    if(mode==='stopped')return;
    const start=now();fresh=false;
    try{
      let result;
      if(mode!=='play'||!shown||repeats()){
        // What a draw asks for itself is for the next one.
        shown=true;result=render(at,start,clock.busy,'scheduler_raf',stepMs);
        if(result?.status!=='completed')shown=false;
      }
      onRafEnd?.(at,start,now(),clock.busy,stepMs,woke);
      // Only a finished draw may park the display. A request arriving inside
      // the draw already owns its own RAF. Live play never parks here.
      if(mode==='draw' && result?.status==='completed')return;
    }catch(error){failure(error);return;}
    requestDisplay();
  }
  function setMode(next){
    if(!['play','draw','stopped'].includes(next))throw RangeError('Unknown playback mode');
    if(next===mode)return;
    mode=next;shown=false;began=null;load=frames=0;waits=Boolean(render);
    clock.setMode(mode==='play'?'play':'stopped');
    if(mode==='stopped'&&displayId!==null){cancelRaf(displayId);displayId=null;}
    requestDisplay();
  }
  return Object.freeze({setMode,invalidate(){shown=false;requestDisplay();},stop:()=>setMode('stopped'),
    resetClock:clock.resetClock,
    get totalDroppedSteps(){return clock.totalDroppedSteps;},
    get busy(){return clock.busy;},
    get wakeDiagnosticFailures(){return clock.wakeDiagnosticFailures;}});
}

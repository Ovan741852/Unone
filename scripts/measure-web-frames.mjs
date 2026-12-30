// Frame windows of measure-web-scenario: the player's own draw and input rows over a measured stretch, what each long
// task held, and the blank page whose cadence they are compared with.
import os from 'node:os';

const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
const finite=n=>typeof n==='number'&&Number.isFinite(n);
const round=n=>finite(n)?Math.round(n*1000)/1000:null;

/** This machine's CPU time so far, summed over its logical CPUs (os.cpus(), milliseconds). */
export function cpuTimes(cpus=os.cpus()){
 let idle=0,total=0;for(const {times:t} of cpus){idle+=t.idle;total+=t.user+t.nice+t.sys+t.idle+t.irq;}
 return {idle,total,logical_cpus:cpus.length};
}

/**
 * The busy share of this machine's CPU time between two cpuTimes readings, 0..1 over all logical CPUs
 * and every process (the browser included); null when no time passed. An emulator's CPU is this
 * machine's, and so is a headless browser's: another job here slows what is measured.
 */
export function hostCpuBusy(before,after){
 if(!before||!after)return null;const total=after.total-before.total,idle=after.idle-before.idle;
 return total>0?round(Math.min(1,Math.max(0,(total-idle)/total))):null;
}

// ---------------------------------------------------------------- frame windows

const quantile=(sorted,p)=>sorted.length?sorted[Math.ceil(sorted.length*p)-1]:null;

/** Nearest-rank p50/p95/p99 and max over one window's values; with gaps, how many exceed 50 and 100 ms. */
export function distributionOf(values,{gaps=false}={}){
 const xs=values.filter(finite).sort((a,b)=>a-b);
 return {n:xs.length,p50_ms:round(quantile(xs,.5)),p95_ms:round(quantile(xs,.95)),p99_ms:round(quantile(xs,.99)),max_ms:round(xs.length?xs[xs.length-1]:null),
  ...(gaps?{over_50ms:xs.filter(x=>x>50).length,over_100ms:xs.filter(x=>x>100).length}:{})};
}

/**
 * One frame window from the player's own draw and input rows (stitched across polls by sequence),
 * on the page clock between `start` and `end`. Submission intervals are completed scheduler draws'
 * end times; RAF and new-snapshot intervals use those draws' RAF timestamps, as the player does.
 */
export function frameWindowMetrics({rows,inputs=[],start,end,droppedStart=null,droppedEnd=null,recordedEnd=null}){
 const at=r=>finite(r.end)?r.end:r.callback;
 const inWindow=rows.filter(r=>finite(at(r))&&at(r)>=start&&at(r)<=end);
 const completed=inWindow.filter(r=>r.source==='scheduler_raf'&&r.outcome==='completed').sort((a,b)=>a.end-b.end);
 const diffs=(list,key)=>{const out=[];for(let i=1;i<list.length;i++){const a=list[i-1][key],b=list[i][key];if(finite(a)&&finite(b)&&b>=a)out.push(b-a);}return out;};
 const outcomes={};for(const r of inWindow)outcomes[r.outcome]=(outcomes[r.outcome]??0)+1;
 // Rows lost between reads, over every stitched row (the first read reaches back before the window, so a gap at its
 // start shows too); a loop, not spreading (a long window at a fast display holds 100000s of rows).
 let low=Infinity,high=-Infinity;const seen=new Set();
 for(const r of rows)if(Number.isSafeInteger(r.sequence)){seen.add(r.sequence);if(r.sequence<low)low=r.sequence;if(r.sequence>high)high=r.sequence;}
 // recordedEnd: the player's row count at the last read; rows it recorded that no read returned are lost too.
 if(seen.size&&Number.isSafeInteger(recordedEnd)&&recordedEnd>high)high=recordedEnd;
 const missing=seen.size?high-low+1-seen.size:null;
 const shown=inputs.filter(x=>finite(x.presented)&&x.presented>=start&&x.presented<=end);
 // The ticks of the RAF callbacks whose rows fall in the window (a callback's ticks count with its draw), from
 // players whose RAF rows carry their wake and ticks (null from older players).
 const raf=inWindow.filter(r=>r.source==='scheduler_raf'),ticked=raf.some(r=>finite(r.wake));
 return {window_ms:round(end-start),completed_submissions:completed.length,
  coverage:completed.length>=2?round((completed[completed.length-1].end-completed[0].end)/(end-start)):0,
  rows:inWindow.length,rows_missing:missing,outcomes,
  submission_interval:distributionOf(diffs(completed,'end'),{gaps:true}),
  raf_interval:distributionOf(diffs(completed,'raf'),{gaps:true}),
  new_snapshot_interval:distributionOf(diffs(completed.filter(r=>r.fresh),'raf'),{gaps:true}),
  draw_sync:distributionOf(completed.map(r=>finite(r.callback)&&finite(r.start)?r.callback-r.start:null)),
  tick:ticked?distributionOf(raf.flatMap(r=>Array.isArray(r.ticks)?r.ticks:[])):null,
  dropped_steps:finite(droppedEnd)&&finite(droppedStart)?droppedEnd-droppedStart:null,
  input_latency:distributionOf(shown.map(x=>x.presented-x.at)),
  // From the event's own timestamp to the page receiving it: time the browser held the event.
  input_delivery:distributionOf(shown.map(x=>finite(x.delivered)?x.delivered-x.at:null))};
}

/**
 * What of the player's RAF callbacks each long task held. A scheduler row's callback runs from its wake to its
 * callback end; each callback belongs to the one task it overlaps most, inside it when it starts and ends within it
 * (2 ms either way: the browser rounds task times), else `partial` (a tick that awaited a worker job resumes in a
 * later task). Callbacks inside split the task into ticks (each awaited tick's wall time), submission (draw start to
 * callback end) and the rest (`other_ms`: the browser's work, other handlers, garbage collection outside the
 * callbacks; never below 0, so rounding can make ticks and submission add up to a little more than the task). A
 * callback with no length (a coarse clock) belongs to the task holding its instant (a task's end is the next task's
 * start, so not that task's). What is unknown stays null, never 0: ticks, tick_ms and other_ms of a task holding a row from an older
 * player (no wake or ticks; its callback starts at its draw), of every task when the window's rows do not report ticks
 * (`supported` false; by default whether any row does), and, with submit_ms too, of a task holding no callback when
 * rows were lost between reads (`complete` false: the callback it held may be the lost one). With a worker runtime a
 * tick's wall time is waiting, not main-thread work. Returns {tasks, summary}; the summary is null when the rows do not
 * report ticks, and adds up the tasks whose split is known (`unknown` counts the rest).
 */
export function splitLongTasks(tasks,rows,options={}){
 const SLACK=2,complete=options.complete??true;
 const callbacks=rows.filter(r=>r.source==='scheduler_raf'&&finite(r.callback)).map(r=>{const current=finite(r.wake);
  return {r,current,from:current?r.wake:finite(r.start)?r.start:r.raf,ticks:current?(Array.isArray(r.ticks)?r.ticks:[]):null};}).filter(x=>finite(x.from));
 const supported=options.supported??callbacks.some(x=>x.current);
 const inside=tasks.map(()=>[]),partial=tasks.map(()=>0);
 for(const x of callbacks){
  let best=-1;
  if(x.r.callback<=x.from)best=tasks.findIndex(t=>t.start_ms<=x.from&&x.from<t.start_ms+t.duration_ms);
  else{let most=0;tasks.forEach((t,i)=>{const overlap=Math.min(t.start_ms+t.duration_ms,x.r.callback)-Math.max(t.start_ms,x.from);if(overlap>most){most=overlap;best=i;}});}
  if(best<0)continue;
  const t=tasks[best];
  if(x.from>=t.start_ms-SLACK&&x.r.callback<=t.start_ms+t.duration_ms+SLACK)inside[best].push(x);else partial[best]++;
 }
 const split=tasks.map((t,i)=>{
  const held=inside[i].sort((a,b)=>a.from-b.from),lost=held.length===0&&!complete,known=supported&&held.every(x=>x.current)&&!lost;
  const ticks=held.flatMap(x=>x.ticks??[]),tickMs=ticks.reduce((a,b)=>a+b,0);
  const submitMs=held.reduce((a,x)=>a+(finite(x.r.start)?Math.max(0,x.r.callback-x.r.start):0),0);
  return {start_ms:round(t.start_ms),duration_ms:round(t.duration_ms),callbacks:held.length,partial:partial[i],frames:held.map(x=>x.r.frame??null),
   ticks:known?ticks.map(round):null,tick_ms:known?round(tickMs):null,submit_ms:lost?null:round(submitMs),other_ms:known?round(Math.max(0,t.duration_ms-tickMs-submitMs)):null};
 });
 if(!supported)return {tasks:split,summary:null};
 const knownTasks=split.filter(t=>t.tick_ms!==null),sum=key=>round(knownTasks.reduce((a,t)=>a+t[key],0));
 const maxTick=knownTasks.reduce((a,t)=>t.ticks.reduce((b,x)=>Math.max(b,x),a),-Infinity);
 return {tasks:split,summary:{in_raf:split.filter(t=>t.callbacks>0).length,unknown:split.length-knownTasks.length,tick_ms:sum('tick_ms'),submit_ms:sum('submit_ms'),other_ms:sum('other_ms'),
  max_ticks:knownTasks.reduce((a,t)=>Math.max(a,t.ticks.length),0),max_tick_ms:Number.isFinite(maxTick)?round(maxTick):null}};
}

/** Frame metrics as flat names (submission_interval.p95_ms, outcomes.skipped, ...) for summaries. */
export function flattenFrames(metrics){
 const out={};
 for(const [name,value] of Object.entries(metrics??{})){
  if(finite(value))out[name]=value;
  else if(value&&typeof value==='object')for(const [field,inner] of Object.entries(value))if(finite(inner))out[`${name}.${field}`]=inner;
 }
 return out;
}

/** Profiler events of one window, per event kind and per span (with its parent), largest total first. */
export function profileWindowSummary(events,windowMs){
 const groups=new Map(),add=(key,ms)=>{if(!finite(ms))return;let list=groups.get(key);if(!list)groups.set(key,list=[]);list.push(ms);};
 for(const e of events){add(e.kind,e.wall);for(const [name,parent,ms] of e.spans??[])add(`${e.kind} > ${parent?`${parent} > `:''}${name}`,ms);}
 return [...groups].map(([key,values])=>{const xs=values.sort((a,b)=>a-b),total=xs.reduce((a,b)=>a+b,0);
  return {key,count:xs.length,total_ms:round(total),share_of_window:round(total/windowMs),p50_ms:round(quantile(xs,.5)),p95_ms:round(quantile(xs,.95)),max_ms:round(xs[xs.length-1])};})
  .sort((a,b)=>b.total_ms-a.total_ms);
}

// The player's draw and input rows over the last windowMs, plus the profiler's events when asked.
// Reading the profiler clears it, so consecutive reads never repeat an event.
export const frameSource=(windowMs,profiling)=>`JSON.stringify((()=>{const d=document.body?.dataset??{};let s=null;
try{s=window.unonePlayerPerformance?.snapshot({windowMs:${Number(windowMs)},includeRafSamples:true,includeRafTicks:true})??null;}
catch(e){/* An older player refuses includeRafTicks: its rows without them. */try{s=window.unonePlayerPerformance?.snapshot({windowMs:${Number(windowMs)},includeRafSamples:true})??null;}catch(e){return {error:String(e.message??e)};}}
if(!s)return {error:d.playerError??null,missing:true,now:performance.now()};
const r=s.raf_diagnostics,i=s.input_latency;let profile=null;
${profiling?`try{const p=window.unonePlayerProfile;if(p){const rep=p.report();p.clear();profile={events:rep.events.map(e=>[e.id,e.kind,e.status,e.start_ms,e.wall_ms,e.spans.map(x=>[x.name,x.parent,x.ms])]),overwritten:rep.counts.overwritten??0,abandoned:rep.counts.abandoned??0};}}catch(e){profile={error:String(e.message??e)};}`:''}
return {error:d.playerError??null,now:performance.now(),visibility:document.visibilityState,focused:document.hasFocus(),dropped_steps_total:s.dropped_steps_total,recorded_total:r.recorded_total,
rows:(r.samples??[]).map(x=>[x.sequence??null,x.source,x.raf_time_ms,x.start_ms,x.end_ms,x.callback_end_ms,x.snapshot_frame,x.outcome,x.new_snapshot?1:0,x.wake_start_ms??null,x.tick_ms??null]),
inputs:i?.samples?i.samples.map(x=>[x.sequence,x.input_at_ms,x.tick_frame,x.presented_at_ms,x.delivered_at_ms??null]):null,input_admitted:i?.admitted??null,profile};})())`;

// The player's rows of one window, kept by sequence across reads that overlap.
function createFrameReader(page,pollMs,profiling){
 const rows=new Map(),inputs=new Map(),events=new Map(),foreground={polls:0,hidden:0,unfocused:0};
 let profileFirst=null,profileLast=null,profileError=null,inputsReported=true;
 async function read(){
  const state=JSON.parse(await page.evaluate(frameSource(pollMs*2,profiling),15000));
  if(state.error)throw Error(`MEASURE_PLAYER_ERROR: ${state.error}`);
  if(state.missing)throw Error('MEASURE_SCENARIO_NO_FRAMES: this player has no unonePlayerPerformance accessor');
  for(const r of state.rows)rows.set(r[0]??`${r[2]}|${r[3]}|${r[4]}|${r[7]}`,{sequence:r[0],source:r[1],raf:r[2],start:r[3],end:r[4],callback:r[5],frame:r[6],outcome:r[7],fresh:r[8]===1,
   wake:r[9]??null,ticks:Array.isArray(r[10])?r[10]:null});
  if(state.inputs===null)inputsReported=false;else for(const x of state.inputs)inputs.set(x[0],{sequence:x[0],at:x[1],frame:x[2],presented:x[3],delivered:x[4]});
  if(state.profile?.error)profileError??=state.profile.error;
  else if(state.profile){profileFirst??=state.profile;profileLast=state.profile;for(const e of state.profile.events)events.set(e[0],{id:e[0],kind:e[1],status:e[2],start:e[3],wall:e[4],spans:e[5]});}
  foreground.polls++;if(state.visibility!=='visible')foreground.hidden++;if(state.focused!==true)foreground.unfocused++;
  return state;
 }
 // The player's rows and inputs between two reads as metrics.
 function metrics(first,last){
  const out=frameWindowMetrics({rows:[...rows.values()],inputs:[...inputs.values()],start:first.now,end:last.now,droppedStart:first.dropped_steps_total,droppedEnd:last.dropped_steps_total,recordedEnd:last.recorded_total});
  if(!inputsReported){out.input_latency=null;out.input_delivery=null;}
  return out;
 }
 const profile=windowMs=>profileError?{error:profileError}:{events:events.size,overwritten:(profileLast?.overwritten??0)-(profileFirst?.overwritten??0),abandoned:(profileLast?.abandoned??0)-(profileFirst?.abandoned??0),spans:profileWindowSummary([...events.values()],windowMs)};
 return {read,metrics,profile,foreground,rows:()=>[...rows.values()],dropEvents:()=>events.clear()};
}

/**
 * Repeat the phase's loop through its warmup and its measured window, and read the player's draw and input
 * rows every pollMs. step(s) performs one input step. A failure is returned, with what was seen before it.
 */
export async function watchFrames(page,phase,{step,clock,pollMs,profiling}){
 let stopLoop=false,iterations=0,loopError=null;
 const looping=(async()=>{try{while(!stopLoop){for(const s of phase.loop){if(stopLoop)break;await step(s);}iterations++;}}catch(failure){loopError=String(failure.message??failure);}})();
 const reader=createFrameReader(page,pollMs,profiling);
 let first=null,last=null,error=null,cpu=null;
 try{
  await sleep(phase.warmup_ms);
  first=await reader.read();reader.dropEvents();cpu=cpuTimes();
  const until=clock()+phase.window_ms;
  while(clock()<until&&!loopError){await sleep(Math.min(pollMs,Math.max(0,until-clock())));last=await reader.read();}
 }catch(failure){error=String(failure.message??failure);}
 const hostCpu=hostCpuBusy(cpu,cpuTimes());
 stopLoop=true;await looping;
 return {reader,first,last,hostCpu,iterations,error:error??loopError};
}

// The long tasks between two reads. Unknown (null) without an observer, or when the probe's list filled before the
// window ended (later tasks lost).
async function longTasksBetween(page,first,last){
 try{const longTasks=JSON.parse(await page.evaluate(`JSON.stringify((()=>{const m=window.__unoneMeasure;if(!m||!Array.isArray(m.long_tasks))return null;
try{m.drain_long_tasks?.();}catch{}
if(Number.isFinite(m.long_tasks_full_at)&&m.long_tasks_full_at<${last.now})return null;
return m.long_tasks.filter(t=>t.start_ms+t.duration_ms>=${first.now}&&t.start_ms<=${last.now});})())`,10000));return Array.isArray(longTasks)?longTasks:null;}catch{return null;}
}

/** What watchFrames saw, as the report's window. */
export async function describeFrames(page,phase,{reader,first,last,hostCpu,iterations,error},profiling){
 const longTasks=first&&last?await longTasksBetween(page,first,last):null;
 const window={name:phase.name,kind:'frames',warmup_ms:phase.warmup_ms,window_ms:phase.window_ms,loop_iterations:iterations,foreground:reader.foreground,error};
 if(first&&last){
  window.window={start_ms:first.now,end_ms:last.now};
  window.metrics=reader.metrics(first,last);
  window.metrics.host_cpu_busy=hostCpu;
  // Each long task split into the RAF callbacks it held (ticks, submission, the rest), with their totals.
  const split=longTasks?splitLongTasks(longTasks,reader.rows(),{complete:window.metrics.rows_missing===0,supported:window.metrics.tick!==null}):null;
  window.metrics.long_tasks=longTasks?{count:longTasks.length,total_ms:round(longTasks.reduce((sum,t)=>sum+t.duration_ms,0)),max_ms:round(longTasks.reduce((max,t)=>Math.max(max,t.duration_ms),0)),...(split.summary??{})}:null;
  if(longTasks?.length)window.long_tasks=split.tasks.slice(0,100);
  if(profiling)window.profile=reader.profile(last.now-first.now);
 }
 return window;
}

// ---------------------------------------------------------------- blank-page control

export const BLANK_PATH='/__unone_measure/blank.html';
// An empty page that only records requestAnimationFrame timestamps: the browser's own cadence.
export const BLANK_HTML=`<!doctype html><html><head><meta charset="utf-8"><title>blank</title><style>html,body{margin:0;height:100%;background:#000}</style></head><body><script>
(()=>{const t=[];window.__unoneBlank={now:()=>performance.now(),take:(a,b)=>t.filter(x=>x>=a&&x<=b)};
const f=ts=>{t.push(ts);if(t.length>400000)t.splice(0,200000);requestAnimationFrame(f);};requestAnimationFrame(f);})();
</script></body></html>`;

async function openBlank(page,url){
 await page.send('Page.navigate',{url});
 let ready=false;for(let i=0;i<200&&!ready;i++){try{ready=await page.evaluate('Boolean(window.__unoneBlank)',2000);}catch{}if(!ready)await sleep(50);}
 if(!ready)throw Error('MEASURE_BLANK_NOT_READY: the blank control page did not load');
}

/** RAF intervals of the blank page in the same browser and viewport, after warmupMs, over windowMs. */
export async function measureBlank(page,url,{warmupMs=3000,windowMs}){
 await openBlank(page,url);
 await sleep(warmupMs);
 const start=await page.evaluate('window.__unoneBlank.now()'),cpu=cpuTimes();
 await sleep(windowMs);
 const end=await page.evaluate('window.__unoneBlank.now()'),hostCpu=hostCpuBusy(cpu,cpuTimes());
 const stamps=JSON.parse(await page.evaluate(`JSON.stringify(window.__unoneBlank.take(${start},${end}))`,15000));
 const state=JSON.parse(await page.evaluate('JSON.stringify({visibility:document.visibilityState,focused:document.hasFocus()})'));
 const intervals=[];for(let i=1;i<stamps.length;i++)intervals.push(stamps[i]-stamps[i-1]);
 return {path:BLANK_PATH,warmup_ms:warmupMs,window_ms:round(end-start),frames:stamps.length,raf_interval:distributionOf(intervals,{gaps:true}),host_cpu_busy:hostCpu,foreground:state};
}

/**
 * One DevTools finger tap on the blank page: does it reach the page as a pointer event? A browser can
 * acknowledge touch commands and still deliver nothing (Chrome 150 on Android, to every new page for
 * about 10 minutes after a two-finger sequence); a scenario would then fail later on a milestone that
 * never comes. Returns {delivered, events, ack_ms}.
 */
export async function probeTouch(page,url,{timeoutMs=2000}={}){
 await openBlank(page,url);
 await page.evaluate("document.documentElement.style.touchAction='none';window.__unoneTouchProbe=[];for(const t of ['pointerdown','pointerup','touchstart','touchend'])addEventListener(t,e=>window.__unoneTouchProbe.push(t),{capture:true});true");
 const began=performance.now();
 await page.send('Input.dispatchTouchEvent',{type:'touchStart',touchPoints:[{x:10,y:10,id:0}]});
 await page.send('Input.dispatchTouchEvent',{type:'touchEnd',touchPoints:[]});
 const ack=round(performance.now()-began);
 let events=[];for(const until=performance.now()+timeoutMs;performance.now()<until;){events=JSON.parse(await page.evaluate('JSON.stringify(window.__unoneTouchProbe)'));if(events.includes('pointerup'))break;await sleep(50);}
 return {delivered:events.includes('pointerdown'),events,ack_ms:ack};
}

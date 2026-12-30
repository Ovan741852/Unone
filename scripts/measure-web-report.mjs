// What measure-web-export reports: one load's raw page values as a sample, statistics across samples, and the report
// with its conditions and notes.
import os from 'node:os';
import {BUNDLE_RESOURCE_TIMING_ENTRIES,TOUCH_POINTS,pageWithoutQuery} from './measure-web-browser.mjs';
import {flattenFrames} from './measure-web-frames.mjs';
import {usesTouch} from './measure-web-scenario.mjs';

export const SCHEMA='unone.web-export-measurement.v1';
const finite=n=>typeof n==='number'&&Number.isFinite(n);
const round=n=>finite(n)?Math.round(n*1000)/1000:null;
const minus=(a,b)=>finite(a)&&finite(b)?round(a-b):null;

// ---------------------------------------------------------------- statistics

// Median (middle, or mean of the two middles) and nearest-rank p95 over one kind of sample taken at
// the same point in comparable runs. With five samples the p95 is the largest one.
export function quantiles(values){
 const xs=values.filter(finite).sort((a,b)=>a-b),n=xs.length;
 if(!n)return {n:0,nulls:values.length,median:null,p95:null,min:null,max:null};
 const median=n%2?xs[(n-1)/2]:(xs[n/2-1]+xs[n/2])/2;
 return {n,nulls:values.length-n,median:round(median),p95:round(xs[Math.ceil(n*0.95)-1]),min:round(xs[0]),max:round(xs[n-1])};
}

export function summarize(samples){
 const names=new Set();for(const sample of samples)for(const name of Object.keys(sample.metrics??{}))names.add(name);
 const out={};for(const name of [...names].sort())out[name]=quantiles(samples.map(sample=>sample.metrics?.[name]??null));
 return out;
}

// For each metric present in both runs of a pair: on minus off, and the median of those differences.
export function pairDeltas(pairs){
 const names=new Set();for(const pair of pairs)for(const name of Object.keys(pair.off?.metrics??{}))if(Object.hasOwn(pair.on?.metrics??{},name))names.add(name);
 const out={};
 for(const name of [...names].sort()){
  const deltas=pairs.map(pair=>minus(pair.on?.metrics?.[name],pair.off?.metrics?.[name]));
  out[name]={off:quantiles(pairs.map(pair=>pair.off?.metrics?.[name]??null)),on:quantiles(pairs.map(pair=>pair.on?.metrics?.[name]??null)),on_minus_off:quantiles(deltas)};
 }
 return out;
}

// ---------------------------------------------------------------- normalizing one load

const pathOf=url=>{try{return decodeURIComponent(new URL(url).pathname);}catch{return String(url);}};

// One Resource Timing entry joined with the browser's network log. Sizes are null when the browser
// hides them (a cross-origin or opaque-origin response without Timing-Allow-Origin reports zero for
// every size): a zero transferSize is a cache hit only when the sizes are visible at all.
export function resourceRow(entry,network,boot){
 const sizesVisible=!(entry.transferSize===0&&entry.encodedBodySize===0&&entry.decodedBodySize===0);
 const detailVisible=!(entry.requestStart===0&&entry.responseStart===0&&entry.startTime>0);
 const at=value=>detailVisible&&finite(value)&&value>0?minus(value,boot):null;
 let cache=null,cacheSource=null;
 if(network){
  cacheSource='browser_network_log';
  cache=network.failed?'failed':network.fromServiceWorker?'service_worker':network.fromPrefetchCache?'prefetch_cache':network.fromDiskCache?'disk_cache':network.servedFromCache?'memory_cache':network.status===304?'revalidated':'network';
 }
 const pageHint=!sizesVisible?null:entry.transferSize===0?'local_cache':'network';
 return {path:pathOf(entry.name),initiator_type:entry.initiatorType??null,status:network?.status??(finite(entry.responseStatus)&&entry.responseStatus>0?entry.responseStatus:null),
  protocol:entry.nextHopProtocol||network?.protocol||null,start_ms:minus(entry.startTime,boot),request_start_ms:at(entry.requestStart),response_start_ms:at(entry.responseStart),
  response_end_ms:minus(entry.responseEnd,boot),duration_ms:round(entry.duration),
  transfer_bytes:sizesVisible?entry.transferSize:null,encoded_bytes:sizesVisible?entry.encodedBodySize:null,decoded_bytes:sizesVisible?entry.decodedBodySize:null,
  network_bytes:finite(network?.encodedDataLength)?network.encodedDataLength:null,sizes_visible:sizesVisible,timing_detail_visible:detailVisible,
  cache,cache_source:cacheSource,page_cache_hint:pageHint,render_blocking:entry.renderBlockingStatus??null,mime_type:network?.mimeType??null};
}

// Join Resource Timing entries to network log rows by URL, in request order.
export function joinNetwork(entries,networkRows){
 const byUrl=new Map();for(const row of networkRows){const list=byUrl.get(row.url)??[];list.push(row);byUrl.set(row.url,list);}
 return entries.map(entry=>{const list=byUrl.get(entry.name);return list?.length?list.shift():null;});
}

// Startup steps from the player's own startup screen report: when each began and completed,
// relative to playerBoot. The 'player' step (fetching and evaluating the module graph) runs from boot.
export function startupSteps(report){
 if(!report||!Array.isArray(report.steps))return [];
 return report.steps.map(step=>{const started=finite(step.started_ms)?step.started_ms:step.id==='player'&&finite(step.ms)?0:null,completed=finite(step.ms)?step.ms:null;
  return {id:step.id,state:step.state,started_ms:started,completed_ms:completed,duration_ms:minus(completed,started),...(finite(step.total)?{done:step.done,total:step.total}:{})};});
}

const kindOf=row=>{const p=row.path.toLowerCase();return p.endsWith('.wasm')?'wasm':/\.(m?js)$/.test(p)?'javascript':/\.(ttf|otf|woff2?)$/.test(p)?'font':/\.(png|jpe?g|webp|gif|avif|svg)$/.test(p)?'image':/\.json$/.test(p)?'json':/\.(ogg|mp3|wav|m4a)$/.test(p)?'audio':p.endsWith('/')||p.endsWith('.html')?'document':'other';};
// A player interval distribution with its timestamps moved to the playerBoot clock and values rounded.
export function fromBoot(distribution,boot){
 if(!distribution||typeof distribution!=='object')return null;
 const out={};for(const [key,value] of Object.entries(distribution))out[key]=/(^|_)(start|end)_ms$/.test(key)?minus(value,boot):finite(value)?round(value):value;
 return out;
}
const sumOrNull=values=>values.length&&values.every(finite)?values.reduce((a,b)=>a+b,0):null;
const maxOrNull=values=>{const xs=values.filter(finite);return xs.length?round(Math.max(...xs)):null;};

// The WebAssembly calls the page made, and the one that started the runtime.
function wasmStart(raw,resources,boot){
 const resource=resources.find(row=>row.kind==='wasm')??null;
 const calls=(raw?.probe?.wasm??[]).map(call=>({api:call.api,split:call.split===true,status:call.status,start_ms:minus(call.start_ms,boot),compiled_ms:minus(call.compiled_ms,boot),end_ms:minus(call.end_ms,boot),bytes:finite(call.bytes)?call.bytes:null}));
 const main=calls.find(call=>call.api==='instantiateStreaming'||call.api==='instantiate(bytes)')??null;
 return {resource,calls,main};
}

// `rows` is null without an observer. `beforeFirst`: those that began before the first submission.
function readLongTasks(raw,boot,firstSubmission){
 // Observed through the first submission: an observer, and its list not filled before then (later tasks were lost).
 const fullAt=minus(raw?.probe?.long_tasks_full_at,boot);
 const observed=Array.isArray(raw?.probe?.long_tasks)&&!(finite(fullAt)&&firstSubmission!==null&&fullAt<firstSubmission);
 const rows=Array.isArray(raw?.probe?.long_tasks)?raw.probe.long_tasks.map(task=>({start_ms:minus(task.start_ms,boot),duration_ms:round(task.duration_ms)})):null;
 const beforeFirst=(rows??[]).filter(task=>firstSubmission!==null&&finite(task.start_ms)&&task.start_ms<firstSubmission);
 return {rows,observed,beforeFirst};
}

// The load's numbers under flat names: what the summary compares across runs.
function flatMetrics(raw,{boot,resources,steps,wasm,fonts,images,milestones,firstSubmission,longTasks},awaited){
 const metrics=raw?.metrics??null,nav=raw?.nav??null,step=id=>steps.find(row=>row.id===id)??null;
 const js=resources.filter(row=>row.kind==='javascript'),frame=name=>raw?.perf?.[name]??null;
 const flat={
  'boot_ms':round(boot),
  'navigation.response_end_ms':round(nav?.responseEnd),
  'navigation.dom_content_loaded_ms':minus(nav?.domContentLoadedEventEnd,boot),
  'player.module_graph_ready_ms':step('player')?.completed_ms??null,
  'player.runtime_ready_ms':finite(metrics?.runtime_ready_ms)?round(metrics.runtime_ready_ms):null,
  'player.first_successful_submission_ms':firstSubmission,
  'wasm.fetch_duration_ms':wasm.resource?.duration_ms??null,
  'wasm.response_end_ms':wasm.resource?.response_end_ms??null,
  'wasm.call_ms':wasm.main?minus(wasm.main.end_ms,wasm.main.start_ms):null,
  'wasm.compile_ms':wasm.main?.split?minus(wasm.main.compiled_ms,wasm.main.start_ms):null,
  'wasm.instantiate_ms':wasm.main?.split?minus(wasm.main.end_ms,wasm.main.compiled_ms):null,
  'wasm.ready_ms':wasm.main?.end_ms??null,
  'javascript.files':js.length,
  'javascript.encoded_bytes':sumOrNull(js.map(row=>row.encoded_bytes)),
  'javascript.last_response_end_ms':maxOrNull(js.map(row=>row.response_end_ms)),
  'fonts.faces':fonts.length,
  'fonts.ready_ms':maxOrNull(fonts.map(face=>face.end_ms)),
  'images.loaded':images.length,
  'images.ready_ms':maxOrNull(images.map(row=>row.completed_ms)),
  'images.queue_ms_max':maxOrNull(images.map(row=>row.queue_ms)),
  'images.load_event_ms_max':maxOrNull(images.map(row=>row.load_event_ms)),
  'images.decode_ms_max':maxOrNull(images.map(row=>row.decode_ms)),
  'resources.count':resources.length,
  'resources.transfer_bytes':sumOrNull(resources.map(row=>row.transfer_bytes)),
  'resources.network_bytes':sumOrNull(resources.map(row=>row.network_bytes)),
  'resources.from_browser_cache':resources.filter(row=>['disk_cache','memory_cache','prefetch_cache','service_worker'].includes(row.cache)).length,
  'resources.revalidated':resources.filter(row=>row.cache==='revalidated').length,
  'long_tasks.before_first_submission':firstSubmission===null||!longTasks.observed?null:longTasks.beforeFirst.length,
  'long_tasks.ms_before_first_submission':firstSubmission===null||!longTasks.observed?null:round(longTasks.beforeFirst.reduce((sum,task)=>sum+(task.duration_ms??0),0)),
  'frames.successful_submission_p95_ms':frame('successful_submission_raf_intervals')?.p95_ms??null,
  'frames.new_snapshot_p95_ms':frame('new_snapshot_raf_intervals')?.p95_ms??null,
  'frames.preparation_p95_ms':frame('preparation_wall')?.p95_ms??null,
  'frames.window_coverage':frame('successful_submission_raf_intervals')?.window_coverage??null,
  'memory.js_heap_used_bytes':finite(raw?.cdp_metrics?.JSHeapUsedSize)?raw.cdp_metrics.JSHeapUsedSize:null,
  'memory.wasm_linear_bytes':finite(raw?.playerPerformance?.backend?.wasm_linear_bytes)?raw.playerPerformance.backend.wasm_linear_bytes:null,
  'memory.image_resident_bytes_estimate':finite(raw?.assets?.broker?.resident_bytes_estimate)?raw.assets.broker.resident_bytes_estimate:null,
 };
 for(const row of steps){flat[`startup.${row.id}.started_ms`]=row.started_ms;flat[`startup.${row.id}.completed_ms`]=row.completed_ms;flat[`startup.${row.id}.duration_ms`]=row.duration_ms;}
 for(const name of awaited??[]){const row=milestones.find(candidate=>candidate.name===name);flat[`milestone.${name}.accepted_ms`]=row?.accepted_ms??null;flat[`milestone.${name}.presented_ms`]=row?.presented_ms??null;}
 for(const [name,value] of Object.entries(flat))if(finite(value))flat[name]=round(value);
 return flat;
}

// Everything one load produced, raw page values in, boot-relative sample out.
export function normalizeLoad(raw,{network=[],server=[],options={},kind,index,profiling,url}){
 const boot=finite(raw?.boot)?raw.boot:null;
 const entries=Array.isArray(raw?.resources)?raw.resources:[];
 const joined=joinNetwork(entries,network),resources=entries.map((entry,i)=>resourceRow(entry,joined[i],boot));
 for(const row of resources)row.kind=kindOf(row);
 const steps=startupSteps(raw?.startup);
 const metrics=raw?.metrics??null;
 const wasm=wasmStart(raw,resources,boot);
 const fonts=(raw?.probe?.fonts??[]).map(face=>({family:face.family,weight:face.weight??null,status:face.status,start_ms:minus(face.start_ms,boot),end_ms:minus(face.end_ms,boot)}));
 const imageRows=(raw?.assets?.loading?.recent??[]).map(row=>({id:row.id,state:row.state,queued_ms:minus(row.queued_at_ms,boot),started_ms:minus(row.started_at_ms,boot),completed_ms:minus(row.completed_at_ms,boot),
  queue_ms:round(row.queue_ms),load_event_ms:round(row.load_event_ms),decode_ms:round(row.decode_ms),network_ms:round(row.network_ms),transfer_bytes:finite(row.transfer_bytes)&&row.transfer_bytes>0?row.transfer_bytes:null,encoded_body_bytes:finite(row.encoded_body_bytes)&&row.encoded_body_bytes>0?row.encoded_body_bytes:null,error:row.error??null}));
 const perf=raw?.perf??null;
 const milestoneRows=(perf?.milestones?.rows??[]).map(row=>({name:row.name,frame:row.frame,sequence:row.sequence,accepted_ms:minus(row.accepted_at_ms,boot),presented_ms:minus(row.presented_at_ms,boot),presented_frame:row.presented_frame}));
 const firstSubmission=finite(metrics?.first_presented_ms)?round(metrics.first_presented_ms):null;
 const longTasks=readLongTasks(raw,boot,firstSubmission);
 const profile=raw?.profile?profileSummary(raw.profile,options.includeProfileEvents):null;
 const nav=raw?.nav??null;
 const flat=flatMetrics(raw,{boot,resources,steps,wasm,fonts,images:imageRows,milestones:milestoneRows,firstSubmission,longTasks},options.milestones);
 const visibilityLog=raw?.probe?.visibility??[];
 return {kind,index,profiling,url,ok:true,error:null,
  foreground:{visibility_at_start:visibilityLog[0]?.state??null,focused_at_start:raw?.probe?.focused_at_start??null,visibility_at_sample:raw?.visibility??null,focused_at_sample:raw?.focused??null,
   hidden_during_run:visibilityLog.some(entry=>entry.state!=='visible'),blur_events:(raw?.probe?.focus??[]).filter(entry=>!entry.focused).length},
  page:{device_pixel_ratio:raw?.dpr??null,inner_size:raw?.inner??null,screen_size:raw?.screen??null,max_touch_points:finite(raw?.touch_points)?raw.touch_points:null,user_agent:raw?.ua??null,backend:metrics?.backend??null,renderer:metrics?.renderer??null,seed:metrics?.seed??null,seed_source:metrics?.seed_source??null,
   error:raw?.error??null,time_origin_epoch_ms:raw?.time_origin??null,sampled_at_ms:minus(raw?.now,boot),player_accessors:{performance:Boolean(perf),assets:Boolean(raw?.assets),profile:Boolean(raw?.profile),milestones:Boolean(perf?.milestones)}},
  metrics:flat,
  startup_steps:steps,
  navigation:nav?{origin:'navigation start (performance.timeOrigin)',boot_ms:round(boot),response_start_ms:round(nav.responseStart),response_end_ms:round(nav.responseEnd),dom_interactive_ms:round(nav.domInteractive),dom_content_loaded_ms:round(nav.domContentLoadedEventEnd),load_event_end_ms:round(nav.loadEventEnd),transfer_bytes:nav.transferSize===0&&nav.encodedBodySize===0?null:nav.transferSize}:null,
  wasm:{resource:wasm.resource,calls:wasm.calls,method:wasm.main?.split?'split: compileStreaming/compile then instantiate (the same work instantiateStreaming does)':wasm.main?'observed call only: compile and instantiate are not separable':null,
   note:wasm.calls.length?null:'No WebAssembly call reached the page: the worker backend loads the runtime inside a Worker the page cannot instrument, or the page failed first.'},
  javascript:{modules:resources.filter(row=>row.kind==='javascript')},
  fonts:{faces:fonts,resources:resources.filter(row=>row.kind==='font')},
  images:{rows:imageRows,totals:raw?.assets?.loading?{completed:raw.assets.loading.completed,failed:raw.assets.loading.failed,cancelled:raw.assets.loading.cancelled,recent_capacity:raw.assets.loading.recent_capacity}:null,broker:raw?.assets?.broker??null},
  milestones:milestoneRows,
  frames:perf?{window_ms:options.frameWindowMs,sampled_at_ms:minus(perf.queried_at_ms,boot),completed_draws:perf.completed_draws,presented_frame_changes:perf.presented_frame_changes,dropped_steps_total:perf.dropped_steps_total,
   successful_submission_raf_intervals:fromBoot(perf.successful_submission_raf_intervals,boot),new_snapshot_raf_intervals:fromBoot(perf.new_snapshot_raf_intervals,boot),preparation_wall:fromBoot(perf.preparation_wall,boot),submit_sync_wall:fromBoot(perf.submit_sync_wall,boot),
   note:'One window read at sampled_at_ms; intervals are submission cadence, not GPU time or physical display.'}:null,
  memory:{js_heap_used_bytes:flat['memory.js_heap_used_bytes'],js_heap_total_bytes:finite(raw?.cdp_metrics?.JSHeapTotalSize)?raw.cdp_metrics.JSHeapTotalSize:null,wasm_linear_bytes:flat['memory.wasm_linear_bytes'],
   image_resident_bytes_estimate:flat['memory.image_resident_bytes_estimate'],note:'Separate owners measured at one time; never add them as process or GPU memory. wasm_linear_bytes is capacity, not live use.'},
  long_tasks:longTasks.rows,
  paint:(raw?.paints??[]).map(entry=>({name:entry.name,start_ms:minus(entry.start_ms,boot)})),
  resources,
  server_requests:server,
  profile,
  console_errors:raw?.console_errors??[]};
}

export function profileSummary(report,includeEvents=false){
 const kinds={};for(const event of report.events??[]){const key=`${event.kind}:${event.status}`;kinds[key]=(kinds[key]??0)+1;}
 return {schema:report.schema??null,limit:report.limit??null,counts:report.counts??null,retained_events:(report.events??[]).length,retained_by_kind_status:kinds,
  coverage_note:'A bounded ring: overwritten records stay counted, so retained events alone are not continuous coverage.',...(includeEvents?{events:report.events}:{})};
}

// ---------------------------------------------------------------- the report

/** How the scenario's touch steps reached the game, from what each run's page found. */
export function touchCondition(scenarioRuns,attached){
 const touches=scenarioRuns.map(run=>run.touch).filter(Boolean);
 if(!attached)return `touch emulation with ${TOUCH_POINTS} points from before the game loads (the scenario has touch steps): the game sees a touch device`;
 if(touches.length&&touches.every(t=>!t.emulated))return `not emulated: the attached browser reports ${[...new Set(touches.map(t=>t.max_touch_points))].join('/')} touch points of its own; touch steps are DevTools touch events dispatched into it, not a finger on its screen`;
 if(touches.length&&touches.every(t=>t.emulated))return `touch emulation with ${TOUCH_POINTS} points: the attached browser reported no touch points of its own`;
 return 'mixed or unknown: see scenario.runs[].touch';
}

const SCENARIO_NOTES=Object.freeze([
 'scenario: memory owners come from unonePlayerPerformance.snapshot({includeMemory:true}); within/overlaps say which owners hold the same bytes, so never add owner rows, heaps or processes together.',
 'scenario: a round peak is the largest value sampled every sample_ms during the round (plus its checkpoint), not a continuous high-water mark; os.*.peak_working_set_bytes is the OS high-water mark since the process started.',
 'scenario: os.* values are read at round checkpoints only, by the OS, per process; GPU dedicated/shared bytes are the driver counters for that process. The page renderer is reported as the largest renderer process.',
 'scenario: no garbage collection is forced; a JS or Luau heap can rise across rounds and fall later without leaking. trend.second_half_not_higher compares two halves of this window only and does not prove that nothing leaks.',
 'scenario: closed_images and released bytes in the player are logical releases, not memory the browser or OS has taken back.',
 'scenario: presented_after_input_ms is the milestone presentation minus the page clock just before the input was dispatched; it includes DevTools input delivery.',
 'scenario frames: submission_interval is between the end times of consecutive completed scheduler draws inside the window; raf_interval and new_snapshot_interval use those draws\' RAF timestamps. Percentiles are per window (nearest rank) and are never pooled across runs; the summary takes each window value across runs.',
 'scenario frames: input_latency is the player\'s own measurement: the earliest browser input a tick consumed, to the first completed submission presenting that tick. It is not display scanout, and host-only effects such as UI scroll are timed to the same submission.',
 'scenario frames: blank_control is an empty page\'s requestAnimationFrame cadence in the same browser and viewport before the game loads. A headless browser has no physical display: no interval here is scanout or GPU completion.',
 'scenario frames: a profiler-on run (--scenario-profile) locates where frame time goes; its frame numbers include the profiler\'s own cost and are never for acceptance.',
]);

/** Per scenario run, the values a comparison needs, summarized across runs like any other metric. */
export function scenarioSummary(scenarioRuns){
 return summarize(scenarioRuns.filter(run=>run.ok&&!run.profiling).map(run=>{
  const metrics={},put=(prefix,values)=>{for(const [name,value] of Object.entries(values??{}))if(finite(value))metrics[`${prefix}.${name}`]=value;};
  put('baseline',run.baseline?.metrics);
  if(run.blank_control?.raf_interval)put('blank_control',flattenFrames({raf_interval:run.blank_control.raf_interval,host_cpu_busy:run.blank_control.host_cpu_busy}));
  for(const phase of run.phases??[]){
   if(phase.kind==='frames'){put(`${phase.name}.frames`,flattenFrames(phase.metrics));continue;}
   put(`${phase.name}.last_round_end`,phase.rounds.filter(r=>!r.warmup).at(-1)?.end);
   put(`${phase.name}.peak`,Object.fromEntries(Object.entries(phase.trend?.peak??{}).map(([name,t])=>[name,t.max])));
  }
  put('settled',run.settled?.metrics);
  return {metrics};
 }));
}

export function buildReport({options,exported,runs,pairs,browserInfo,scenario=null,scenarioRuns=[],createdAt=new Date().toISOString()}){
 const ok=kind=>runs.filter(run=>run.kind===kind&&run.ok);
 const okPairs=pairs.filter(pair=>pair.off?.ok&&pair.on?.ok);
 const coverage={};
 for(const kind of ['cold','warm']){const all=runs.filter(run=>run.kind===kind);coverage[kind]={requested:kind==='cold'?options.cold:options.warm,completed:all.length,ok:all.filter(run=>run.ok).length,failed:all.filter(run=>!run.ok).map(run=>({index:run.index,error:run.error}))};}
 coverage.profiler_pairs={requested:options.profilePairs,ok:okPairs.length,failed:pairs.filter(pair=>!(pair.off?.ok&&pair.on?.ok)).map(pair=>({index:pair.index,error:pair.off?.error??pair.on?.error}))};
 if(scenario)coverage.scenario={requested:options.scenarioRuns,ok:scenarioRuns.filter(run=>run.ok&&!run.profiling).length,profile_run:options.scenarioProfile?scenarioRuns.some(run=>run.profiling&&run.ok):null,failed:scenarioRuns.filter(run=>!run.ok).map(run=>({index:run.index,profiling:run.profiling,error:run.error}))};
 const foreground=runs.filter(run=>run.ok).every(run=>run.foreground.visibility_at_start==='visible'&&!run.foreground.hidden_during_run&&run.foreground.focused_at_sample===true);
 const notes=[
  'Times are milliseconds relative to window.playerBoot unless a field says otherwise; navigation.* fields are relative to navigation start, and boot_ms is playerBoot itself.',
  'summary.* quantiles are taken across runs of one kind, per metric; they are never added to one another. A within-run image or frame value (images.*_max, frames.*_p95_ms) is one number per run, summarized like any other.',
  'p95 is nearest-rank: with five runs it equals the slowest run.',
  'null means the browser or this player did not expose the value; it is never zero by assumption. transfer_bytes is null when the browser hides sizes (cross-origin without Timing-Allow-Origin, opaque origins); cache comes from the browser network log, not from transferSize.',
  'Profiler-on runs are diagnostics for locating costs; compare profiler-off runs for acceptance.',
  'Emulated network and CPU throttling are not a real device or radio network.',
  'host.cpu_busy (per load) and host_cpu_busy (per frame window and blank control) are the busy share of this machine\'s CPU time over all logical CPUs and every process, the measured browser included (os.cpus()). A headless browser\'s or an emulator\'s CPU is this machine\'s: compare runs taken at similar values, and distrust a run taken while another job held the machine.',
 ];
 const attached=Boolean(options.attach||options.adbSocket);
 if(exported.development)notes.push('This export is a development build (--allow-development): its timings are not production timings.');
 if(!foreground)notes.push('At least one run was not foreground and focused for its whole duration; check runs[].foreground before using its timings.');
 if(attached)notes.push('Attached browser (--attach/--adb-socket): environment.os is the machine that ran this tool, not the measured device; environment.browser.attached and environment.device describe the measured one, and environment.device.label is what the person running it said it is.',
  'Attached browser: every run is a new document in one long-lived browser process this tool did not start, so there are no cold runs and its caches and heap carry over between runs; scenario os.* metrics are absent because this machine cannot read that device\'s processes.');
 if(scenario)notes.push(...SCENARIO_NOTES);
 return {schema:SCHEMA,created_at:createdAt,tool:{name:'measure-web-export',script:'scripts/measure-web-export.mjs',node:process.version},
  artifact:exported.artifact,engine:exported.engine,execution:{...exported.execution,development:exported.development},
  environment:{...browserInfo,os:{platform:process.platform,release:os.release(),arch:process.arch,cpu:os.cpus()[0]?.model?.trim()??null,logical_cpus:os.cpus().length,memory_bytes:os.totalmem()}},
  conditions:{viewport:options.viewport,device_pixel_ratio:options.dpr,viewport_overridden:Boolean(options.viewport||options.dpr),...(options.viewport||options.dpr?{}:{viewport_note:'Not overridden: the attached browser\'s own viewport; runs[].page has its inner size, screen size and device pixel ratio.'}),
   seed:options.seed,backend_override:options.backend,focus_emulated:true,foreground_all_runs:foreground,
   network:options.network?{emulated:true,...options.network}:{emulated:false,note:options.adbSocket?'Static server on this machine, reached from the device through adb reverse (the adb transport to the emulator or phone): no radio network, latency or bandwidth limit.':attached?'Static server on this machine; how the attached browser reaches it decides the network path.':'Loopback server: no network latency or bandwidth limit.'},cpu_throttle:options.cpuThrottle,
   server:options.url?{kind:'page served by the caller (--url)',page:pageWithoutQuery(options.url),player:'the frame of the page that runs the export index.html; runs[].player_frame says which',
     note:'This tool served no player file: sizes and cache come from the browser network log, and the page decides caching, compression and whether the export it serves is --export.'}
    :{kind:'loopback static server',cache_control:options.cacheControl??'export cache_policy',cache_policy:options.cacheControl?null:exported.artifact.cache_policy,etag:true,compression:options.compress,timing_allow_origin:'*',...(options.servePort?{port:options.servePort}:{})},
   storage_cleared_between_runs:!options.keepStorage,cold:attached?'none: an attached browser is one process that stays up':'new browser process and profile per run (empty HTTP and code caches)',
   warm:attached?'the attached page, primed by an unreported first load; each run is a new document in the same long-lived browser process':'one browser profile primed by an unreported first load; each run is a new document',
   wasm_timing:options.wasmTiming,poll_ms_after_first_submission:options.pollMs,settle_ms:options.settleMs,frame_window_ms:options.frameWindowMs,timeout_ms:options.timeoutMs,milestones:options.milestones},
  clock:{origin:'window.playerBoot',origin_definition:'performance.now() when the export index.html head runs, before any module loads; performance.now() itself counts from navigation start (performance.timeOrigin).',
   unit:'ms',host_clock:'main-thread performance.now(); worker clocks are not mixed in'},
  instrumentation:['Timing wrappers on WebAssembly.instantiateStreaming/instantiate/compileStreaming/compile and FontFace.prototype.load (results unchanged)','longtask PerformanceObserver','DevTools protocol Page/Runtime/Network domains; Performance.getMetrics once per run','one player-accessor poll every '+options.pollMs+' ms between the first submission and the last awaited milestone'],
  coverage,
  summary:{cold:summarize(ok('cold')),warm:summarize(ok('warm')),profiler_pairs:pairDeltas(okPairs)},
  ...(scenario?{scenario:{file:scenario.file,definition:scenario.definition,conditions:{browser:attached?'the attached browser and page (--attach/--adb-socket) for every run: nothing restarts between runs, and a touch scenario first checks that a DevTools tap reaches the blank page (scenario.runs[].touch.probe)':'a new browser process and profile per run',profiler:options.scenarioProfile?'off for acceptance runs; one extra diagnostic run with ?unone_profile=1&unone_profile_limit=2048':false,sample_ms:scenario.definition.sample_ms,settle_ms:scenario.definition.settle_ms,
   ...(scenario.definition.bundle_trace?{resource_timing_buffer_entries_requested:BUNDLE_RESOURCE_TIMING_ENTRIES}:{}),
   touch_emulation:usesTouch(scenario.definition)?touchCondition(scenarioRuns,attached):false,
   frame_windows:{poll_ms:1000,source:'unonePlayerPerformance.snapshot({includeRafSamples:true,includeRafTicks:true}) draw and input rows (without includeRafTicks from an older player), stitched by sequence; the memory sampler pauses during a window',blank_control:options.blankControl?'empty page recording requestAnimationFrame timestamps, same browser and viewport, before the game loads':false},
   os_memory:attached?'not read: the attached browser\'s processes are its device\'s, not this machine\'s':process.platform==='win32'?'per process at checkpoints: working set, peak working set, private bytes, GPU dedicated/shared (Windows GPU counters)':process.platform==='linux'?'per process at checkpoints: VmRSS, VmHWM, RssAnon; no GPU memory':'not read on this platform'},
   summary:scenarioSummary(scenarioRuns),runs:scenarioRuns}}:{}),
  runs,
  pairs:pairs.map(pair=>({index:pair.index,order:pair.order,off_run:runs.indexOf(pair.off),on_run:runs.indexOf(pair.on)})),
  notes};
}

// A few owners' movement across each phase of the first completed scenario run, for the console.
const FRAME_CONSOLE=['host_cpu_busy','submission_interval.p50_ms','submission_interval.p95_ms','submission_interval.p99_ms','submission_interval.over_50ms','submission_interval.over_100ms','raf_interval.p95_ms','raf_interval.over_50ms','new_snapshot_interval.p95_ms','dropped_steps','input_latency.p50_ms','input_latency.p95_ms','input_delivery.p50_ms','long_tasks.count','long_tasks.max_ms','long_tasks.max_tick_ms','tick.p95_ms','tick.max_ms','completed_submissions'];
const CONSOLE_METRICS=['images.decoded.resident.entries','images.decoded.resident.bytes','gpu.textures.entries','gpu.geometries.entries','luau.heap.bytes','js_heap.used_bytes','os.largest_renderer.private_bytes','os.gpu_process.gpu_dedicated_bytes'];
export function scenarioConsole(scenario){
 const traces=scenario.runs.filter(r=>r.bundle_trace).map(r=>{
  const counts={};for(const finding of r.bundle_trace.findings)counts[finding.code]=(counts[finding.code]??0)+1;
  return {run:r.index,ok:r.bundle_trace.ok,findings:counts};
 });
 const traced=traces.length?{bundle_traces:traces}:{};
 const run=scenario.runs.find(r=>r.ok&&!r.profiling);if(!run)return {ok:0,runs:scenario.runs.length,...traced};
 const median=name=>scenario.summary?.[name]?.median??null;
 const frames=prefix=>Object.fromEntries(FRAME_CONSOLE.map(name=>[name,median(`${prefix}.${name}`)]).filter(([,v])=>v!==null));
 return {ok:scenario.runs.filter(r=>r.ok&&!r.profiling).length,runs:scenario.runs.length,...traced,
  ...(run.blank_control?{blank_control_median:frames('blank_control')}:{}),
  phases:Object.fromEntries(run.phases.map(phase=>phase.kind==='frames'?[phase.name,{median_across_runs:frames(`${phase.name}.frames`)}]:[phase.name,{rounds:phase.trend.rounds,
  round_end:Object.fromEntries(CONSOLE_METRICS.filter(name=>phase.trend.end[name]?.n).map(name=>{const t=phase.trend.end[name];return [name,{first:t.first,last:t.last,max:t.max,second_half_not_higher:t.second_half_not_higher}];}))}])),
  settled:Object.fromEntries(CONSOLE_METRICS.filter(name=>finite(run.settled?.metrics?.[name])).map(name=>[name,run.settled.metrics[name]]))};
}

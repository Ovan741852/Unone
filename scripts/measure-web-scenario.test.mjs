// Scenario runs for measure-web-export: the file format, real input fields, what one sample holds,
// OS process memory parsing and the round/trend bookkeeping, driven against a fake page.
import test from 'node:test';
import assert from 'node:assert/strict';
import {SCENARIO_SCHEMA,parseScenario,usesTouch,keyFields,flattenMemory,flattenHeap,flattenProcesses,windowsMemoryScript,parseWindowsMemory,parseProcStatus,readProcessMemory,trend,phaseTrends,columns,runScenario} from './measure-web-scenario.mjs';
import {distributionOf,frameWindowMetrics,splitLongTasks,frameSource,flattenFrames,profileWindowSummary,measureBlank,probeTouch,cpuTimes,hostCpuBusy,BLANK_PATH,BLANK_HTML} from './measure-web-frames.mjs';
import {parseArgs} from './measure-web-options.mjs';
import {scenarioSummary,scenarioConsole} from './measure-web-report.mjs';

const roundTrip={schema:SCENARIO_SCHEMA,name:'city-tech-bag',start_mark:'city.interactive',
 phases:[{name:'menus',warmup_rounds:1,rounds:4,steps:[{key:'KeyT'},{wait_mark:'tech.interactive'},{key:'KeyB'},{wait_mark:'bag.interactive'},{key:'Escape'},{wait_mark:'city.interactive'}]}]};

test('a scenario file is checked field by field and filled with defaults',()=>{
 const s=parseScenario(JSON.stringify(roundTrip));
 assert.deepEqual([s.settle_ms,s.sample_ms,s.step_timeout_ms,s.start_mark],[10000,250,15000,'city.interactive']);
 assert.deepEqual(s.phases[0].steps[0],{kind:'key',key:'KeyT',hold_ms:50});
 assert.deepEqual(s.phases[0].steps[1],{kind:'wait_mark',wait_mark:'tech.interactive',timeout_ms:15000});
 assert.ok(Object.isFrozen(s.phases[0].steps));
 const bad=(change,pattern)=>assert.throws(()=>parseScenario(JSON.stringify(change(structuredClone(roundTrip)))),pattern);
 bad(s=>{s.schema='v0';return s;},/schema/);
 bad(s=>{s.extra=1;return s;},/extra: unknown field/);
 bad(s=>{s.phases[0].steps[0]={key:'T'};return s;},/steps\[0\]\.key: a KeyboardEvent\.code/);
 bad(s=>{s.phases[0].steps[0]={key:'KeyT',wait_ms:1};return s;},/exactly one of/);
 bad(s=>{s.phases[0].steps[0]={tap:[10]};return s;},/tap: \[x, y\]/);
 bad(s=>{s.phases[0].steps[0]={wait_mark:'x',hold_ms:5};return s;},/hold_ms: not allowed on a wait_mark step/);
 bad(s=>{s.phases.push({...s.phases[0]});return s;},/"menus" is used twice/);
 bad(s=>{s.phases[0].name='settle';return s;},/not "settle"/);
 bad(s=>{delete s.phases[0].rounds;return s;},/rounds: required/);
 bad(s=>{s.sample_ms=10;return s;},/sample_ms: whole number 50\.\.60000/);
 bad(s=>{s.phases[0].rounds=100;return s;},/at most 256 api\.profile\.mark calls/);
 assert.throws(()=>parseScenario('{'),/not JSON/);
});

test('keys become DevTools key events with the code, key and virtual key code a browser sends',()=>{
 assert.deepEqual(keyFields('KeyT'),{code:'KeyT',key:'t',windowsVirtualKeyCode:84,nativeVirtualKeyCode:84,text:'t'});
 assert.deepEqual(keyFields('Digit1'),{code:'Digit1',key:'1',windowsVirtualKeyCode:49,nativeVirtualKeyCode:49,text:'1'});
 assert.deepEqual(keyFields('Escape'),{code:'Escape',key:'Escape',windowsVirtualKeyCode:27,nativeVirtualKeyCode:27});
 assert.equal(keyFields('F5').windowsVirtualKeyCode,116);
 assert.equal(keyFields('Space').text,' ');
 assert.equal(keyFields('t'),null);assert.equal(keyFields('F13'),null);
});

test('a sample keeps every number an owner reported and leaves out what it did not',()=>{
 const memory={owners:[{id:'images.decoded.resident',bytes:400,entries:2},{id:'gpu.textures',bytes:null,entries:9},{id:'gpu.ui_prefix',bytes:null,entries:3,geometries:1,image_leases:3},{id:'luau.heap',bytes:null,entries:null}],failures:{image_loads_failed:0,sprite_errors:null}};
 assert.deepEqual(flattenMemory(memory),{'images.decoded.resident.bytes':400,'images.decoded.resident.entries':2,'gpu.textures.entries':9,'gpu.ui_prefix.entries':3,'gpu.ui_prefix.geometries':1,'gpu.ui_prefix.image_leases':3,'failures.image_loads_failed':0});
 assert.deepEqual(flattenMemory(null),{});
 assert.deepEqual(flattenHeap({usedSize:10,totalSize:20,backingStorageSize:5},{documents:1,nodes:30,jsEventListeners:4}),{'js_heap.used_bytes':10,'js_heap.total_bytes':20,'js_heap.backing_storage_bytes':5,'dom.documents':1,'dom.nodes':30,'dom.listeners':4});
 assert.deepEqual(flattenHeap(null,null),{});
});

test('process rows are reported per process: browser, GPU and the largest renderer, never summed',()=>{
 const os={processes:[{type:'browser',working_set_bytes:100,private_bytes:80},{type:'gpu',working_set_bytes:300,gpu_dedicated_bytes:5000,peak_working_set_bytes:350},
  {type:'renderer',working_set_bytes:50},{type:'renderer',working_set_bytes:900,private_bytes:700},{type:'utility',working_set_bytes:10}]};
 assert.deepEqual(flattenProcesses(os),{'os.browser_process.working_set_bytes':100,'os.browser_process.private_bytes':80,'os.gpu_process.working_set_bytes':300,'os.gpu_process.peak_working_set_bytes':350,
  'os.gpu_process.gpu_dedicated_bytes':5000,'os.renderer_processes':2,'os.largest_renderer.working_set_bytes':900,'os.largest_renderer.private_bytes':700});
 assert.deepEqual(flattenProcesses({supported:false,processes:[]}),{});
});

test('Windows memory is read per PID, GPU memory summed over one process\'s adapters',()=>{
 const script=windowsMemoryScript([11,22,'x',3.5]);
 assert.match(script,/\$ids=@\(11,22\)/);assert.match(script,/Name LIKE 'pid_11_%' OR Name LIKE 'pid_22_%'/);
 const processes=[{id:11,type:'gpu'},{id:22,type:'renderer'},{id:33,type:'browser'}];
 const text=JSON.stringify({processes:[{pid:11,working_set:1000,peak_working_set:2000,private:900},{pid:22,working_set:500,peak_working_set:600,private:400}],
  gpu:[{name:'pid_11_luid_0x0_0x1_phys_0',dedicated:7000,shared:100},{name:'pid_11_luid_0x0_0x2_phys_0',dedicated:1000,shared:50}],gpu_error:null});
 const parsed=parseWindowsMemory(text,processes);
 assert.deepEqual(parsed.processes[0],{pid:11,type:'gpu',alive:true,working_set_bytes:1000,peak_working_set_bytes:2000,private_bytes:900,gpu_dedicated_bytes:8000,gpu_shared_bytes:150,gpu_adapters:2});
 assert.deepEqual([parsed.processes[1].gpu_dedicated_bytes,parsed.processes[1].gpu_adapters],[0,0],'a readable counter set without the process means it holds none');
 assert.deepEqual([parsed.processes[2].alive,parsed.processes[2].working_set_bytes,parsed.processes[2].gpu_dedicated_bytes],[false,null,null],'an exited process is null, not zero');
 const single=parseWindowsMemory(JSON.stringify({processes:{pid:11,working_set:1,peak_working_set:2,private:3},gpu:null,gpu_error:'Invalid class'}),processes.slice(0,1));
 assert.deepEqual([single.processes[0].working_set_bytes,single.processes[0].gpu_dedicated_bytes,single.gpu_error],[1,null,'Invalid class'],'unreadable GPU counters are null');
});

test('Linux reads /proc status; other platforms say they are unsupported; failures are reported',async()=>{
 assert.deepEqual(parseProcStatus('Name:\tchrome\nVmHWM:\t  2048 kB\nVmRSS:\t  1024 kB\nRssAnon:\t 512 kB\n',{id:5,type:'renderer'}),
  {pid:5,type:'renderer',alive:true,working_set_bytes:1024*1024,peak_working_set_bytes:2048*1024,private_bytes:512*1024,gpu_dedicated_bytes:null,gpu_shared_bytes:null,gpu_adapters:0});
 const info=[{id:7,type:'GPU'},{id:8,type:'renderer'},{id:'bad',type:'browser'}];
 const linux=await readProcessMemory(info,{platform:'linux',readText:async file=>{if(file==='/proc/8/status')throw Error('gone');return 'VmRSS:\t4 kB\n';}});
 assert.deepEqual(linux.processes.map(p=>[p.pid,p.type,p.alive,p.working_set_bytes]),[[7,'gpu',true,4096],[8,'renderer',false,null]]);
 const mac=await readProcessMemory(info,{platform:'darwin'});
 assert.deepEqual([mac.supported,mac.processes.length],[false,0]);
 let ran=null;
 const win=await readProcessMemory(info,{platform:'win32',run:async(command,args)=>{ran={command,args};return JSON.stringify({processes:[{pid:7,working_set:9,peak_working_set:9,private:9}],gpu:[],gpu_error:null});}});
 assert.equal(ran.command,'powershell.exe');assert.ok(ran.args.includes('-EncodedCommand'));
 assert.match(Buffer.from(ran.args.at(-1),'base64').toString('utf16le'),/\$ids=@\(7,8\)/);
 assert.deepEqual(win.processes.map(p=>[p.pid,p.working_set_bytes,p.gpu_dedicated_bytes]),[[7,9,0],[8,null,null]]);
 const broken=await readProcessMemory(info,{platform:'win32',run:async()=>{throw Error('exit 1: denied');}});
 assert.deepEqual([broken.supported,broken.processes.length,broken.error],[true,0,'exit 1: denied']);
});

test('a trend describes one window: halves by maximum, slope per round, rounds that rose',()=>{
 assert.deepEqual(trend([10,12,11,12,11,12]),{n:6,nulls:0,first:10,last:12,min:10,max:12,first_half_max:12,second_half_max:12,second_half_not_higher:true,slope_per_round:0.229,rounds_increased:3,increased_every_round:false});
 const growing=trend([1,2,3,4,5,6]);assert.deepEqual([growing.second_half_not_higher,growing.increased_every_round,growing.slope_per_round],[false,true,1]);
 const few=trend([5,6,7]);assert.deepEqual([few.second_half_not_higher,few.increased_every_round],[null,true],'four rounds before halves are compared');
 assert.deepEqual([trend([null,null]).n,trend([null,null]).nulls,trend([]).first],[0,2,null]);
 assert.equal(trend([3,null,3,3]).nulls,1);
 const rounds=[{warmup:true,end:{a:100},peak:{a:100}},{warmup:false,end:{a:1,b:5},peak:{a:2}},{warmup:false,end:{a:1},peak:{a:3}}];
 const t=phaseTrends(rounds);assert.equal(t.rounds,2);assert.deepEqual([t.end.a.max,t.end.b.nulls,t.peak.a.max],[1,1,3],'warmup rounds are left out');
 assert.deepEqual(columns([{t_ms:1,phase:'p',round:1,checkpoint:false,metrics:{b:2,a:1}},{t_ms:2,phase:'p',round:1,checkpoint:true,metrics:{a:3}}]),
  {columns:['t_ms','phase','round','checkpoint','a','b'],rows:[[1,'p',1,false,1,2],[2,'p',1,true,3,null]]});
});

// A page whose game presents a milestone a few page milliseconds after each key, and whose decoded
// images grow on the first two rounds and then stay put.
function fakePage({marksFor={KeyT:'tech.interactive',KeyB:'bag.interactive',Escape:'city.interactive'},silent=new Set()}={}){
 const rows=[['city.interactive',1,10,12]],state={now:100,sequence:1,keys:[],resident:1,heapReads:0};
 const sampleJson=()=>JSON.stringify({error:null,memory:{owners:[{id:'images.decoded.resident',bytes:state.resident*100,entries:state.resident},{id:'gpu.textures',bytes:null,entries:state.resident+1}],failures:{image_loads_failed:0}},
  milestones:{rows:rows.map(r=>[...r]),engine_dropped:0,host_dropped:0}});
 return {state,page:{
  async send(method,params){
   if(method==='Input.dispatchKeyEvent'){state.keys.push(`${params.type}:${params.code}`);
    if(params.type==='keyDown'){const mark=marksFor[params.code];if(mark&&!silent.has(mark)){state.sequence++;if(mark==='city.interactive'&&state.resident<4)state.resident++;rows.push([mark,state.sequence,state.now+1,state.now+6]);}}return {};}
   if(method==='Runtime.getHeapUsage'){state.heapReads++;return {usedSize:1000,totalSize:2000};}
   if(method==='Memory.getDOMCounters')return {documents:1,nodes:20,jsEventListeners:3};
   return {};
  },
  async evaluate(expression){state.now+=2;return expression.includes('includeMemory:true')?sampleJson():JSON.stringify({error:null,now:state.now,milestones:{rows:rows.map(r=>[...r]),engine_dropped:0,host_dropped:0}});},
 }};
}

test('a scenario runs its rounds with real key events, checkpoints each round and settles',async()=>{
 const scenario=parseScenario(JSON.stringify({...roundTrip,sample_ms:50,settle_ms:0}));
 const {page,state}=fakePage();let osReads=0;
 const readOs=async()=>{osReads++;return {supported:true,processes:[{pid:1,type:'gpu',working_set_bytes:500+osReads,gpu_dedicated_bytes:7000},{pid:2,type:'renderer',working_set_bytes:900}]};};
 const result=await runScenario(page,scenario,{readOs,pollMs:1});
 assert.equal(result.ok,true,result.error);
 assert.equal(result.os_supported,true);
 assert.deepEqual(state.keys.slice(0,4),['keyDown:KeyT','keyUp:KeyT','keyDown:KeyB','keyUp:KeyB']);
 const rounds=result.phases[0].rounds;
 assert.deepEqual(rounds.map(r=>[r.warmup,r.index]),[[true,1],[false,1],[false,2],[false,3],[false,4]]);
 assert.deepEqual(rounds[1].steps.map(s=>s.kind),['key','wait_mark','key','wait_mark','key','wait_mark']);
 assert.equal(rounds[1].steps[1].mark,'tech.interactive');
 assert.ok(rounds[1].steps[1].presented_after_input_ms>0,'presentation is measured from the input on the page clock');
 assert.ok(rounds[1].steps[1].sequence<rounds[1].steps[3].sequence,'each wait takes the next presented mark');
 assert.deepEqual([rounds[4].end['images.decoded.resident.entries'],rounds[4].end['os.gpu_process.gpu_dedicated_bytes'],rounds[4].end['os.renderer_processes']],[4,7000,1]);
 assert.ok(rounds[4].peak['images.decoded.resident.entries']>=rounds[4].end['images.decoded.resident.entries']);
 const t=result.phases[0].trend;
 assert.deepEqual([t.rounds,t.end['images.decoded.resident.entries'].first,t.end['images.decoded.resident.entries'].last],[4,3,4],'warmup round left out of the trend');
 assert.equal(t.end['os.gpu_process.working_set_bytes'].increased_every_round,true);
 assert.ok(result.baseline.metrics['js_heap.used_bytes']===1000);
 assert.equal(result.settled.after_ms,0);assert.ok(result.settled.metrics['dom.nodes']===20);
 assert.equal(osReads,1+1+5+1,'warm-up read, baseline, five rounds, settle');
 assert.equal(result.samples.columns.slice(0,4).join(),'t_ms,phase,round,checkpoint');
 assert.ok(result.samples.rows.some(row=>row[1]==='menus:warmup')&&result.samples.rows.some(row=>row[1]==='settle'));
 const summary=scenarioSummary([{index:1,...result}]);
 assert.equal(summary['menus.last_round_end.images.decoded.resident.entries'].median,4);
 assert.equal(summary['settled.os.gpu_process.gpu_dedicated_bytes'].n,1);
 const printed=scenarioConsole({runs:[{index:1,...result}]});
 assert.deepEqual(printed.phases.menus.round_end['images.decoded.resident.entries'],{first:3,last:4,max:4,second_half_not_higher:true},'growth that stopped in the first half');
});

test('a milestone that never comes ends the run with what was measured',async()=>{
 const scenario=parseScenario(JSON.stringify({...roundTrip,sample_ms:50,settle_ms:0,phases:[{...roundTrip.phases[0],warmup_rounds:0,steps:[{key:'KeyT'},{wait_mark:'tech.interactive',timeout_ms:100}]}]}));
 const {page}=fakePage({silent:new Set(['tech.interactive'])});
 const result=await runScenario(page,scenario,{pollMs:1});
 assert.equal(result.ok,false);assert.match(result.error,/MEASURE_SCENARIO_MARK_TIMEOUT: tech\.interactive was not presented within 100 ms/);
 assert.equal(result.os_supported,null,'no OS reader given');
 assert.ok(result.baseline&&result.samples.rows.length>=1,'the baseline and samples survive');
 assert.equal(result.settled,null);
});

test('--scenario makes startup runs opt-in and checks its run count',()=>{
 const base=['--export','e','--output','o.json'];
 const s=parseArgs([...base,'--scenario','s.json']);
 assert.deepEqual([s.cold,s.warm,s.profilePairs,s.scenarioRuns,s.scenario],[0,0,0,1,'s.json']);
 const both=parseArgs([...base,'--scenario','s.json','--scenario-runs','3','--cold','2']);
 assert.deepEqual([both.cold,both.warm,both.scenarioRuns],[2,0,3]);
 assert.equal(parseArgs(base).scenarioRuns,0,'no scenario, no scenario runs');
 assert.throws(()=>parseArgs([...base,'--scenario','s.json','--scenario-runs','0']),/--scenario-runs must be an integer 1\.\.100/);
 assert.throws(()=>parseArgs([...base,'--cold','0','--warm','0','--profile-pairs','0']),/nothing to measure/);
});

// ---------------------------------------------------------------- frame windows

const frameScenario={schema:SCENARIO_SCHEMA,name:'frames',start_mark:'city.interactive',phases:[
 {name:'map-drag',setup:[{key:'KeyM'},{wait_mark:'map.interactive'}],loop:[{drag:{from:[100,100],to:[300,100],ms:64}},{wheel:{at:[50,50],dy:120,count:2,interval_ms:0}}],warmup_ms:0,window_ms:1000}]};

test('a frame window phase runs setup once and repeats a loop that cannot wait for milestones',()=>{
 const s=parseScenario(JSON.stringify(frameScenario)),phase=s.phases[0];
 assert.deepEqual([phase.kind,phase.warmup_ms,phase.window_ms,phase.setup.length],['frames',0,1000,2]);
 assert.deepEqual(phase.loop[0],{kind:'drag',from:[100,100],to:[300,100],ms:64,moves:4,pointer:'mouse'});
 assert.deepEqual(phase.loop[1],{kind:'wheel',at:[50,50],dx:0,dy:120,count:2,interval_ms:0});
 assert.equal(parseScenario(JSON.stringify({...frameScenario,phases:[{name:'idle',loop:[{wait_ms:100}],window_ms:30000}]})).phases[0].warmup_ms,3000);
 const bad=(phase,pattern)=>assert.throws(()=>parseScenario(JSON.stringify({...frameScenario,phases:[phase]})),pattern);
 bad({name:'x',loop:[{wait_mark:'a'}],window_ms:1000},/loop\[0\]: a frame window loop repeats an unknown number of times/);
 bad({name:'x',loop:[{wait_ms:1}],window_ms:500},/window_ms: whole number 1000\.\.600000/);
 bad({name:'x',loop:[{wait_ms:1}],window_ms:1000,rounds:2},/rounds: unknown field for a frame window phase/);
 bad({name:'x',steps:[{wait_ms:1}],rounds:1,loop:[]},/loop: unknown field for a round phase/);
 bad({name:'x',loop:[{drag:{from:[1,1]}}],window_ms:1000},/from and to are \[x, y\]/);
 bad({name:'x',loop:[{wheel:{at:[1,1],dy:20000}}],window_ms:1000},/dy: a pixel delta within ±10000/);
 bad({name:'x',loop:[{wheel:{at:[1,1],speed:2}}],window_ms:1000},/wheel\.speed: unknown field/);
});

test('window values are nearest-rank percentiles with counts of gaps over 50 and 100 ms',()=>{
 assert.deepEqual(distributionOf([16,17,16,120,60,16,null]),{n:6,p50_ms:16,p95_ms:120,p99_ms:120,max_ms:120});
 assert.deepEqual(distributionOf([16,17,16,120,60,16],{gaps:true}).over_50ms,2);
 assert.deepEqual(distributionOf([16,17,16,120,60,16],{gaps:true}).over_100ms,1);
 assert.deepEqual(distributionOf([]),{n:0,p50_ms:null,p95_ms:null,p99_ms:null,max_ms:null});
});

test('a frame window uses completed scheduler draws inside it and counts missing rows and outcomes',()=>{
 const row=(sequence,end,{outcome='completed',source='scheduler_raf',fresh=true,start=end-4,callback=end+1}={})=>({sequence,source,raf:end-5,start,end,callback,frame:sequence,outcome,fresh});
 const rows=[row(1,90),row(2,100),row(3,117),row(5,150,{fresh:false}),row(6,267),row(7,284,{outcome:'skipped'}),row(8,300,{source:'manual'}),row(9,500)];
 const m=frameWindowMetrics({rows,inputs:[{at:95,presented:117,delivered:99},{at:140,presented:150},{at:10,presented:20}],start:100,end:400,droppedStart:3,droppedEnd:5});
 assert.deepEqual([m.completed_submissions,m.rows,m.rows_missing,m.dropped_steps],[4,6,1,2]);
 assert.deepEqual(m.outcomes,{completed:5,skipped:1});
 assert.deepEqual(m.submission_interval,{n:3,p50_ms:33,p95_ms:117,p99_ms:117,max_ms:117,over_50ms:1,over_100ms:1});
 assert.equal(m.new_snapshot_interval.n,2,'only draws that showed a new snapshot (150 did not)');
 assert.deepEqual([m.draw_sync.p50_ms,m.input_latency.n,m.input_latency.max_ms],[5,2,22]);
 assert.deepEqual([m.input_delivery.n,m.input_delivery.max_ms],[1,4],'only rows that say when the page got the event');
 assert.equal(m.coverage,round3((267-100)/300));
 assert.deepEqual(flattenFrames(m)['submission_interval.over_50ms'],1);
 assert.equal(flattenFrames(m)['outcomes.skipped'],1);
 assert.equal(flattenFrames(m).completed_submissions,4);
});
const round3=n=>Math.round(n*1000)/1000;

test('a long task splits into the RAF callbacks it held: ticks, submission and the rest',()=>{
 const row=(sequence,raf,wake,ticks,start,callback,extra={})=>({sequence,source:'scheduler_raf',raf,wake,ticks,start,end:callback-1,callback,frame:sequence,outcome:'completed',fresh:true,...extra});
 const rows=[
  row(1,1000,1001,[4],1006,1010),
  // One task at 1100 for 70 ms: a callback with three ticks (9, 41, 3) and 6 ms of drawing.
  row(2,1100,1102,[9,41,3],1158,1164),
  // One task at 1300 for 60 ms holding two callbacks (a catch-up after a slow one).
  row(3,1300,1301,[30],1332,1335),row(4,1336,1336.5,[12,8],1357,1359),
  // A callback that only overlaps the task at 1500 (its tick resumed in a later task).
  row(5,1490,1490,[70],1561,1565),
  row(6,1700,null,[5],1706,1708),
 ];
 const {tasks,summary}=splitLongTasks([{start_ms:1100,duration_ms:70},{start_ms:1300,duration_ms:60},{start_ms:1500,duration_ms:55},{start_ms:1900,duration_ms:51}],rows);
 assert.deepEqual(tasks[0],{start_ms:1100,duration_ms:70,callbacks:1,partial:0,frames:[2],ticks:[9,41,3],tick_ms:53,submit_ms:6,other_ms:11});
 assert.deepEqual([tasks[1].callbacks,tasks[1].frames,tasks[1].ticks,tasks[1].tick_ms,tasks[1].submit_ms,tasks[1].other_ms],[2,[3,4],[30,12,8],50,5,5]);
 assert.deepEqual([tasks[2].callbacks,tasks[2].partial,tasks[2].tick_ms,tasks[2].other_ms],[0,1,0,55]);
 assert.deepEqual([tasks[3].callbacks,tasks[3].partial,tasks[3].other_ms],[0,0,51],'no callback: the browser or a non-RAF handler');
 assert.deepEqual(summary,{in_raf:2,unknown:0,tick_ms:103,submit_ms:11,other_ms:122,max_ticks:3,max_tick_ms:41});
 // Rows lost between reads: a task holding no callback may have held the lost one, so its split is unknown.
 const lost=splitLongTasks([{start_ms:1100,duration_ms:70},{start_ms:1900,duration_ms:51}],rows,{complete:false});
 assert.deepEqual(lost.tasks.map(t=>[t.callbacks,t.tick_ms,t.submit_ms,t.other_ms]),[[1,53,6,11],[0,null,null,null]]);
 assert.deepEqual([lost.summary.unknown,lost.summary.submit_ms,lost.summary.other_ms],[1,6,11]);
 // The window decides whether its rows report ticks (a warmup row read back from before it does not).
 assert.equal(splitLongTasks([{start_ms:1900,duration_ms:51}],rows,{supported:false}).summary,null);
 // A gap at the very start of the window shows: rows are counted over everything read, not only the window's.
 const read=[1,2,3,10,11,12].map(sequence=>({sequence,source:'scheduler_raf',raf:sequence*16,start:sequence*16+1,end:sequence*16+2,callback:sequence*16+3,frame:sequence,outcome:'completed',fresh:true}));
 assert.equal(frameWindowMetrics({rows:read,start:150,end:400}).rows_missing,6);
 // ... and rows the player recorded after the last one any read returned (a late last read reached back too little).
 assert.equal(frameWindowMetrics({rows:read,start:150,end:400,recordedEnd:15}).rows_missing,9);
 // Rows from an older player say nothing of wakes or ticks: their callbacks start at their draw, their ticks are
 // unknown (null, never 0), and there is no summary.
 const old=splitLongTasks([{start_ms:1100,duration_ms:70}],rows.map(r=>({...r,ticks:null,wake:null})));
 assert.equal(old.summary,null);assert.deepEqual([old.tasks[0].callbacks,old.tasks[0].submit_ms,old.tasks[0].ticks,old.tasks[0].tick_ms,old.tasks[0].other_ms],[1,6,null,null,null]);
 // ... also for a task that holds none of their callbacks (one that only overlaps it).
 const oldPartial=splitLongTasks([{start_ms:100,duration_ms:60}],[{sequence:1,source:'scheduler_raf',raf:150,start:155,end:164,callback:165,frame:1,outcome:'completed',fresh:true}]);
 assert.deepEqual([oldPartial.tasks[0].callbacks,oldPartial.tasks[0].partial,oldPartial.tasks[0].ticks,oldPartial.tasks[0].tick_ms,oldPartial.tasks[0].other_ms],[0,1,null,null,null]);
 // The window's tick distribution covers the ticks of every callback whose row is in it.
 const m=frameWindowMetrics({rows,start:900,end:1800});
 assert.deepEqual([m.tick.n,m.tick.max_ms],[9,70]);
 assert.equal(frameWindowMetrics({rows:rows.map(r=>({...r,ticks:null,wake:null})),start:900,end:1800}).tick,null);
});

test('the window read asks for tick fields and falls back for an older player that refuses the option',async()=>{
 const {runInNewContext}=await import('node:vm');
 const row={sequence:7,source:'scheduler_raf',raf_time_ms:100,start_ms:140,end_ms:144,callback_end_ms:145,snapshot_frame:3,outcome:'completed',new_snapshot:true};
 const read=snapshot=>JSON.parse(runInNewContext(frameSource(2000,false),{JSON,performance:{now:()=>200},
  document:{body:{dataset:{}},visibilityState:'visible',hasFocus:()=>true},window:{unonePlayerPerformance:{snapshot}}}));
 const asked=[];
 const current=read(o=>{asked.push(Object.keys(o).sort().join());return {dropped_steps_total:0,raf_diagnostics:{recorded_total:7,samples:[{...row,wake_start_ms:101,tick_ms:[38]}]},input_latency:{admitted:0}};});
 assert.deepEqual(asked,['includeRafSamples,includeRafTicks,windowMs']);assert.deepEqual(current.rows[0].slice(9),[101,[38]]);
 const older=read(o=>{if(Object.hasOwn(o,'includeRafTicks'))throw Error('PLAYER_PERFORMANCE_OPTIONS_INVALID');return {dropped_steps_total:0,raf_diagnostics:{recorded_total:7,samples:[row]},input_latency:{admitted:0}};});
 assert.equal(older.error,null);assert.deepEqual(older.rows[0].slice(9),[null,null]);
 const broken=read(()=>{throw Error('PLAYER_PERFORMANCE_WINDOW_INVALID');});
 assert.match(broken.error,/WINDOW_INVALID/);
});

test('a callback is counted in one long task only, and a window without ticks still totals its drawing',()=>{
 const row=(sequence,wake,ticks,start,callback)=>({sequence,source:'scheduler_raf',raf:wake,wake,ticks,start,end:callback-1,callback,frame:sequence,outcome:'completed',fresh:true});
 // Adjacent tasks 100-160 and 160-220; a callback at 160.2-161.5 is within both tasks' slack but overlaps only the second.
 const {tasks,summary}=splitLongTasks([{start_ms:100,duration_ms:60},{start_ms:160,duration_ms:60}],[row(1,101,[50],152,159),row(2,160.2,[1],160.5,161.5)]);
 assert.deepEqual(tasks.map(t=>[t.callbacks,t.frames,t.tick_ms]),[[1,[1],50],[1,[2],1]]);assert.equal(summary.in_raf,2);
 // A paused window: callbacks with their wake but no ticks.
 const paused=splitLongTasks([{start_ms:100,duration_ms:60}],[row(1,101,null,102,158)]);
 assert.deepEqual([paused.tasks[0].ticks,paused.tasks[0].tick_ms,paused.tasks[0].submit_ms,paused.summary.submit_ms,paused.summary.max_ticks,paused.summary.max_tick_ms],[[],0,56,56,0,null]);
 // A callback with no length (a coarse clock) goes to the task holding its instant.
 const flat=splitLongTasks([{start_ms:100,duration_ms:60}],[row(1,120,[0],120,120)]);
 assert.deepEqual([flat.tasks[0].callbacks,flat.tasks[0].frames,flat.summary.in_raf],[1,[1],1]);
 // ... at a boundary between two tasks, the one starting there; at the end of a task with no long task after it, none
 // (it ran in the next, short, task).
 const edge=splitLongTasks([{start_ms:100,duration_ms:60},{start_ms:160,duration_ms:60}],[row(1,160,[1],160,160)]);
 assert.deepEqual(edge.tasks.map(t=>t.callbacks),[0,1]);
 const after=splitLongTasks([{start_ms:100,duration_ms:60}],[row(1,160,[1],160,160)]);
 assert.deepEqual([after.tasks[0].callbacks,after.summary.in_raf],[0,0]);
 assert.deepEqual(frameWindowMetrics({rows:[row(1,101,null,102,158)],start:0,end:200}).tick,{n:0,p50_ms:null,p95_ms:null,p99_ms:null,max_ms:null});
});

test('profiler events become per-span totals with their parents, largest first',()=>{
 const events=[{kind:'update',wall:10,spans:[['backend_request',null,7],['execute','backend_request',6]]},{kind:'update',wall:12,spans:[['backend_request',null,9]]},{kind:'draw',wall:3,spans:[['ui_draw',null,2]]}];
 const spans=profileWindowSummary(events,100);
 assert.deepEqual(spans.map(s=>s.key),['update','update > backend_request','update > backend_request > execute','draw','draw > ui_draw']);
 assert.deepEqual(spans[1],{key:'update > backend_request',count:2,total_ms:16,share_of_window:0.16,p50_ms:7,p95_ms:9,max_ms:9});
});

test('the blank control records the empty page\'s RAF cadence after its warmup',async()=>{
 const calls=[];const stamps=[0,16,33,50,170,186];let nows=0;
 const page={send:async(method,params)=>{calls.push([method,params?.url]);return {};},
  evaluate:async expression=>{if(expression.startsWith('Boolean'))return true;if(expression.includes('now()'))return nows++===0?0:200;
   if(expression.includes('take('))return JSON.stringify(stamps);return JSON.stringify({visibility:'visible',focused:true});}};
 const blank=await measureBlank(page,'http://127.0.0.1:1/__unone_measure/blank.html',{warmupMs:0,windowMs:1});
 assert.deepEqual(calls[0],['Page.navigate','http://127.0.0.1:1/__unone_measure/blank.html']);
 assert.deepEqual([blank.frames,blank.window_ms,blank.raf_interval.max_ms,blank.raf_interval.over_100ms,blank.foreground.visibility],[6,200,120,1,'visible']);
 assert(blank.host_cpu_busy===null||blank.host_cpu_busy>=0&&blank.host_cpu_busy<=1,'the host CPU share over the window, or null');
 assert.equal(BLANK_PATH,'/__unone_measure/blank.html');assert.match(BLANK_HTML,/requestAnimationFrame/);
});

test('the touch probe taps the blank page once and says whether a pointer event arrived',async()=>{
 const fake=deliver=>{const sent=[],events=[];return {sent,page:{send:async(method,params)=>{sent.push([method,params?.type??params?.url]);if(deliver&&method==='Input.dispatchTouchEvent')events.push(params.type==='touchStart'?'pointerdown':'pointerup');return {};},
  evaluate:async expression=>expression.startsWith('Boolean')?true:expression.includes('JSON.stringify(window.__unoneTouchProbe)')?JSON.stringify(events):true}};};
 const ok=fake(true),result=await probeTouch(ok.page,'http://127.0.0.1:1/__unone_measure/blank.html');
 assert.equal(result.delivered,true);assert.deepEqual(result.events,['pointerdown','pointerup']);
 assert.deepEqual(ok.sent,[['Page.navigate','http://127.0.0.1:1/__unone_measure/blank.html'],['Input.dispatchTouchEvent','touchStart'],['Input.dispatchTouchEvent','touchEnd']]);
 const lost=await probeTouch(fake(false).page,'http://127.0.0.1:1/__unone_measure/blank.html',{timeoutMs:100});
 assert.equal(lost.delivered,false,'acknowledged commands with no pointer event are not delivered');assert.deepEqual(lost.events,[]);
});

test('host CPU busy is the busy share of all logical CPUs between two readings, never a guess',()=>{
 const cpu=(user,idle)=>({times:{user,nice:0,sys:0,idle,irq:0}});
 const before=cpuTimes([cpu(100,900),cpu(300,700)]),after=cpuTimes([cpu(400,1000),cpu(500,1100)]);
 assert.deepEqual(before,{idle:1600,total:2000,logical_cpus:2});
 assert.equal(hostCpuBusy(before,after),0.5,'500 busy of 1000 ms across both CPUs');
 assert.equal(hostCpuBusy(before,before),null,'no time passed');assert.equal(hostCpuBusy(null,after),null);
 assert.equal(hostCpuBusy({idle:0,total:0},{idle:0,total:10}),1);
 const now=cpuTimes();assert(now.logical_cpus>0&&now.total>=now.idle);
});

test('a frame window pauses memory sampling, drives the loop and reads draw and input rows by sequence',async()=>{
 const scenario=parseScenario(JSON.stringify({...frameScenario,sample_ms:50,settle_ms:0}));
 const {page,state}=fakePage({marksFor:{KeyM:'map.interactive'}});
 const sent=[];const rows=[];let sequence=0,frameReads=0;const frameTimes=[],sampleTimes=[];
 const original=page.evaluate,originalSend=page.send;
 page.send=async(method,params)=>{if(method==='Input.dispatchMouseEvent')sent.push(params.type);return originalSend(method,params);};
 page.evaluate=async expression=>{
  if(expression.includes('includeRafSamples:true')){
   frameReads++;const now=performance.now();frameTimes.push(now);
   while(rows.length===0||rows[rows.length-1][4]<now-16.7){const end=rows.length?rows[rows.length-1][4]+16.7:now-2000;rows.push([++sequence,'scheduler_raf',end-5,end-4,end,end+1,sequence,'completed',1]);}
   return JSON.stringify({error:null,now,visibility:'visible',focused:true,dropped_steps_total:frameReads,recorded_total:sequence,rows:rows.filter(r=>r[4]>=now-4000),inputs:[[frameReads,now-30,frameReads,now-10]],input_admitted:frameReads,profile:null});
  }
  if(expression.includes('includeMemory:true'))sampleTimes.push(performance.now());
  return original(expression);
 };
 const result=await runScenario(page,scenario,{pollMs:1,framePollMs:250});
 assert.equal(result.ok,true,result.error);
 const window=result.phases[0];
 assert.equal(window.kind,'frames');
 assert.ok(window.loop_iterations>=1,'the loop ran');
 assert.ok(sent.includes('mousePressed')&&sent.includes('mouseReleased')&&sent.includes('mouseWheel'));
 assert.ok(window.metrics.completed_submissions>=50,'rows stitched across polls');
 assert.equal(window.metrics.rows_missing,0);
 assert.ok(window.metrics.submission_interval.p95_ms<17&&window.metrics.submission_interval.over_50ms===0);
 assert.ok(window.metrics.input_latency.n>=3);
 assert.ok(window.metrics.dropped_steps>=3,'dropped steps are the window delta');
 assert.ok(window.metrics.host_cpu_busy===null||window.metrics.host_cpu_busy>=0&&window.metrics.host_cpu_busy<=1,'the window records how busy this machine was');
 assert.deepEqual([window.foreground.hidden,window.foreground.unfocused],[0,0]);
 assert.ok(window.end['images.decoded.resident.entries']>=1,'a memory checkpoint after the window');
 assert.equal(sampleTimes.filter(t=>t>frameTimes[0]&&t<frameTimes[frameTimes.length-1]).length,0,'no memory read between the first and last frame read of the window');
 assert.equal(result.phases[0].trend,undefined);
});

test('--scenario-profile adds a diagnostic run and --no-blank-control skips the control',()=>{
 const base=['--export','e','--output','o.json','--scenario','s.json'];
 assert.deepEqual([parseArgs(base).scenarioProfile,parseArgs(base).blankControl],[false,true]);
 const o=parseArgs([...base,'--scenario-profile','--no-blank-control']);assert.deepEqual([o.scenarioProfile,o.blankControl],[true,false]);
});

test('taps and drags can be touch input and a pinch is two fingers; touch makes the scenario need touch emulation',()=>{
 const base={schema:SCENARIO_SCHEMA,name:'touch',phases:[{name:'p',rounds:1,steps:[{wait_ms:1}]}]};
 const with_=steps=>parseScenario(JSON.stringify({...base,phases:[{name:'p',rounds:1,steps}]}));
 const s=with_([{tap:[10,20],pointer:'touch'},{drag:{from:[1,1],to:[50,1],ms:100},pointer:'touch'},{tap:[3,4]},{pinch:{at:[400,300],from:100,to:300}}]);
 const [tap,drag,mouseTap,pinch]=s.phases[0].steps;
 assert.deepEqual([tap.pointer,drag.pointer,mouseTap.pointer],['touch','touch','mouse']);
 assert.deepEqual(pinch,{kind:'pinch',at:[400,300],from:100,to:300,ms:500,moves:31});
 assert.equal(usesTouch(s),true);
 assert.equal(usesTouch(with_([{tap:[3,4]},{drag:{from:[1,1],to:[2,2]}}])),false,'mouse only');
 assert.equal(usesTouch(parseScenario(JSON.stringify({...base,phases:[{name:'w',setup:[{tap:[1,1],pointer:'touch'}],loop:[{wait_ms:10}],window_ms:1000}]}))),true,'a frame window setup counts');
 const bad=(steps,pattern)=>assert.throws(()=>with_(steps),pattern);
 bad([{tap:[1,1],pointer:'pen'}],/steps\[0\]\.pointer: "mouse" \(the default\) or "touch"/);
 bad([{key:'KeyT',pointer:'touch'}],/steps\[0\]\.pointer: not allowed on a key step/);
 bad([{wheel:{at:[1,1]},pointer:'touch'}],/steps\[0\]\.pointer: not allowed on a wheel step/);
 bad([{pinch:{at:[100,100],from:300,to:50}}],/left finger would start or end left of the player/);
 bad([{pinch:{at:[100,100],from:0,to:50}}],/pinch\.from: the distance between the two fingers/);
 bad([{pinch:{at:[100,100],from:10,to:50,angle:3}}],/pinch\.angle: unknown field/);
});

test('touch steps send DevTools touch events: one point per finger, all lifted at the end',async()=>{
 const scenario=parseScenario(JSON.stringify({schema:SCENARIO_SCHEMA,name:'touch',settle_ms:0,sample_ms:50,phases:[{name:'p',rounds:1,steps:[
  {tap:[10,20],pointer:'touch',hold_ms:0},{drag:{from:[0,0],to:[100,50],ms:2,moves:2},pointer:'touch'},{pinch:{at:[200,100],from:100,to:200,ms:2,moves:2}},{tap:[5,6],hold_ms:0}]}]}));
 const {page,state}=fakePage();const sent=[];const send=page.send;
 page.send=async(method,params)=>{if(method.startsWith('Input.'))sent.push([method,params]);return send(method,params);};
 const result=await runScenario(page,scenario,{pollMs:1});
 assert.equal(result.ok,true,result.error);
 const touches=sent.filter(([m])=>m==='Input.dispatchTouchEvent').map(([,p])=>[p.type,p.touchPoints.map(t=>[t.x,t.y,t.id])]);
 assert.deepEqual(touches,[
  ['touchStart',[[10,20,0]]],['touchEnd',[]],
  ['touchStart',[[0,0,0]]],['touchMove',[[50,25,0]]],['touchMove',[[100,50,0]]],['touchEnd',[]],
  ['touchStart',[[150,100,0],[250,100,1]]],['touchMove',[[125,100,0],[275,100,1]]],['touchMove',[[100,100,0],[300,100,1]]],['touchEnd',[]],
 ]);
 assert.deepEqual(sent.filter(([m])=>m==='Input.dispatchMouseEvent').map(([,p])=>p.type),['mouseMoved','mousePressed','mouseReleased'],'a tap without pointer stays a mouse tap');
 assert.deepEqual(result.phases[0].rounds[0].steps.map(s=>s.kind+(s.pointer?':'+s.pointer:'')),['tap:touch','drag:touch','pinch','tap']);
 assert.ok(state.heapReads>0);
});

test('a page that leaves the player mid-run fails as gone, not as a player without milestones',async()=>{
 const scenario=parseScenario(JSON.stringify({schema:SCENARIO_SCHEMA,name:'gone',settle_ms:0,sample_ms:50,phases:[{name:'p',rounds:1,steps:[
  {drag:{from:[300,360],to:[700,360],ms:2,moves:2},pointer:'touch'},{wait_mark:'map.panned',timeout_ms:200}]}]}));
 const {page}=fakePage();const send=page.send,evaluate=page.evaluate;let left=false;
 page.send=async(method,params)=>{if(method==='Input.dispatchTouchEvent')left=true;return send(method,params);};
 page.evaluate=async expression=>left?JSON.stringify({error:null,gone:true,href:'about:blank',now:1,milestones:null}):evaluate(expression);
 const result=await runScenario(page,scenario,{pollMs:1});
 assert.equal(result.ok,false);
 assert.match(result.error,/MEASURE_PLAYER_GONE: the page no longer runs the player \(now about:blank\).*touch-action/);
});

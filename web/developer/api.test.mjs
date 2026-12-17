import test from 'node:test';
import assert from 'node:assert/strict';
import {AFTER_STOP,createDeveloperAPI,describeFailure} from './api.js';
test('asset usages join cached source evidence with live nodes, aliases and nearest component without ticking',async()=>{
 let loads=0,ticks=0,core=0;
 const source={version:1,project_root:'fixture',assets:{'texture://button':'button.png','texture://alias':'button.png'},references:[{asset_ids:['texture://alias'],path:'ui/other.luau',line:7,kind:'literal',evidence:'other page'}],unresolved:[{path:'main.luau',line:9,kind:'dynamic_asset_expression'}],source_files:[],scope:{scan_complete:true,runtime_complete:false}};
 const snapshot={world:{frame:3,entities:[],ui:{id:'screen',kind:'screen',children:[{id:'outer',kind:'component',children:[{id:'button',kind:'component',component:'ui.button',children:[{id:'plate',kind:'image',asset:'texture://button'}]}]}]}}};
 const api=createDeveloperAPI({getAssetUsageIndex:async()=>{loads++;return source;},getSnapshot:()=>snapshot,tick:()=>ticks++,coreRequest:()=>core++},{});
 assert.equal((await api.request({method:'asset.usages',id:''})).ok,false);assert.equal(loads,0);
 const report=await api.request({method:'asset.usages',id:'texture://button'});
 assert.equal(report.ok,true);assert.deepEqual(report.effects,[]);assert.equal(report.value.live[0].component_id,'button');
 assert.equal(report.value.references[0].line,7);assert.equal(report.value.unresolved.length,1);
 assert.equal((await api.request({method:'asset.usages',id:'button.png'})).value.live.length,1);
 assert.equal((await api.request({method:'assets'})).value.assets.length,2);assert.equal(loads,1);assert.equal(ticks,0);assert.equal(core,0);
 snapshot.world.ui.children=[];
 assert.equal((await api.request({method:'asset.usages',id:'texture://button'})).value.live.length,0);
 assert.equal((await api.request({method:'journal'})).value.events.length,1); // invalid request only; reads are not journal mutations
});
test('missing or invalid source indexes preserve live evidence and retry rather than claiming zero usage',async()=>{
 let loads=0;
 const api=createDeveloperAPI({getSnapshot:()=>({world:{frame:0,ui:{id:'picture',asset:'texture://live'}}}),getAssetUsageIndex:async()=>{loads++;if(loads===1)throw Error('re-export required');return {version:2};}},{});
 const first=(await api.request({method:'asset.usages',id:'texture://live'})).value;
 assert.equal(first.live.length,1);assert.match(first.source_error,/re-export/);assert.equal(first.scope,null);
 const second=(await api.request({method:'assets'})).value;assert.equal(second.assets[0].id,'texture://live');assert.match(second.source_error,/格式/);assert.equal(loads,2);
});
test('memory collection is explicit, bounded labels and typed options reach Core',async()=>{
 const commands=[];const api=createDeveloperAPI({coreRequest:async request=>{commands.push(request);return {samples:[]};},getSnapshot:()=>({world:{frame:0}})},{});
 assert.equal((await api.request({method:'memory.sample',label:'idle',collect:'yes'})).ok,false);
 assert.equal((await api.request({method:'memory.sample',label:'中'.repeat(54)})).ok,false);
 assert.equal(commands.length,0);
 assert.equal((await api.request({method:'memory.sample',label:'idle'})).ok,true);
 assert.equal((await api.request({method:'memory.sample',label:'idle',collect:true,warmup:true})).ok,true);
 await api.request({method:'memory.report'});await api.request({method:'memory.reset'});
 assert.deepEqual(commands,[{method:'memory_sample',label:'idle',collect:false,warmup:false},{method:'memory_sample',label:'idle',collect:true,warmup:true},{method:'memory_report'},{method:'memory_reset'}]);
});
test('profile reads and controls use the lightweight ABI and validate sampling',async()=>{
 const commands=[];let bytes=new Uint8Array(8192),length=0;
 const module={HEAPU8:bytes,_unone_web_alloc:()=>0,_unone_web_observation_ptr:()=>4096,_unone_web_observation_len:()=>length,
  _unone_web_developer_request(p,n){const command=JSON.parse(new TextDecoder().decode(bytes.slice(p,p+n)));commands.push(command);const data=new TextEncoder().encode(JSON.stringify({ok:true,value:{performance:{frames:1},window:{active:command.method==='profile_start'},publication:{publications:3,hash_work:{reused_bytes:16384}}}}));bytes.set(data,4096);length=data.length;return 0;}};
 const calls=[];const api=createDeveloperAPI({module,getSnapshot:()=>({world:{frame:1}}),getStats:()=>null,getPaused:()=>true,profileWindow:{start:()=>calls.push('start'),stop:()=>calls.push('stop'),read:()=>({})}},{});
 assert.equal((await api.request({method:'profile.start',sampling:'yes'})).ok,false);assert.equal(commands.length,0);
 assert.equal((await api.request({method:'profile.start',sampling:true})).ok,true);
 assert.equal((await api.request({method:'profile'})).value.publication.hash_work.reused_bytes,16384);assert.equal((await api.request({method:'profile.stop'})).ok,true);
 assert.deepEqual(commands,[{method:'profile_start',sampling:true},{method:'profile'},{method:'profile_stop'}]);assert.deepEqual(calls,['start','stop']);
});
test('observations reads cached game state without a WASM call or packed scene snapshot',async()=>{
 const api=createDeveloperAPI({module:{},getSnapshot:()=>({world:{frame:9,observations:{alive:10000},entities:['excluded']}}),getStats:()=>({draw_calls:15}),getPaused:()=>true},{});
 const result=(await api.request({method:'observations'}));
 assert.equal(result.ok,true);assert.deepEqual(result.value,{frame:9,observations:{alive:10000},renderer:{draw_calls:15},paused:true});
 assert.equal((await api.request({method:'observations',typo:true})).ok,false);
});

test('phase-only diagnosis is discoverable and preserves Core execution/phase availability metadata',async()=>{
 const bytes=new Uint8Array(8192);let length=0;const commands=[];
 const execution={phase_profile:true,bytecode_optimization_level:2,luau_execution:'interpreter'};
 const module={HEAPU8:bytes,_unone_web_alloc:()=>0,_unone_web_observation_ptr:()=>4096,_unone_web_observation_len:()=>length,
  _unone_web_developer_request(p,n){const command=JSON.parse(new TextDecoder().decode(bytes.subarray(p,p+n)));commands.push(command);const output={ok:true,value:{execution,performance:{frames:2},window:{core_phases:{mode:'phase-only'},vm:{allocation_growth_bytes:null,availability:{allocation_growth:'not-collected'}}}}};const encoded=new TextEncoder().encode(JSON.stringify(output));bytes.set(encoded,4096);length=encoded.length;return 0;}};
 const api=createDeveloperAPI({module,getSnapshot:()=>({world:{frame:2}}),getStats:()=>null,getPaused:()=>false},{});
 const description=(await api.request({method:'describe'})).value.profiling;
 assert.equal(description.paths.core_phases,'window.core_phases');assert.equal(description.paths.execution,'execution');
 const report=await api.request({method:'profile.start',sampling:false});assert.equal(report.ok,true);
 assert.deepEqual(report.value.execution,execution);assert.equal(report.value.window.core_phases.mode,'phase-only');
 assert.equal(report.value.window.vm.allocation_growth_bytes,null);assert.equal(report.value.window.vm.availability.allocation_growth,'not-collected');
 assert.deepEqual(commands,[{method:'profile_start',sampling:false}]);
});
function setup(){let paused=false,ticks=0,queued=null;const host={module:{},getSnapshot:()=>({world:{frame:ticks}}),getPaused:()=>paused,setPaused:value=>{paused=value;},releaseInput(){},tick(){ticks++;},draw(){},queueInput:value=>{queued=value;}};return {api:createDeveloperAPI(host,{}),ticks:()=>ticks,queued:()=>queued};}
test('step requires pause, validates bounds, and executes the exact requested count',async()=>{
 const {api,ticks}=setup();assert.equal((await api.request({method:'step'})).ok,false);assert.equal(ticks(),0);
 assert.equal((await api.request({method:'pause',paused:true})).ok,true);
 assert.equal((await api.request({method:'step',count:121})).ok,false);assert.equal(ticks(),0);
 assert.equal((await api.request({method:'step',count:3})).ok,true);assert.equal(ticks(),3);
});
test('unknown method/typo fails and injected input does not silently tick',async()=>{
 const {api,ticks,queued}=setup();assert.equal((await api.request({method:'pause',paused:true,typo:1})).ok,false);
 assert.equal((await api.request({method:'eval',source:'anything'})).ok,false);
 assert.equal((await api.request({method:'input',frame:{actions:{Fire:true}}})).ok,true);assert.equal(ticks(),0);assert.equal(queued().actions.Fire,true);
 assert.equal((await api.request({method:'journal'})).value.events.length,3);
});
test('screenshot validates dimensions before readback and never ticks',async()=>{
 let captures=0,ticks=0;
 const api=createDeveloperAPI({getSnapshot:()=>({world:{frame:7}}),capture:options=>{captures++;return {frame:7,...options};},tick:()=>ticks++},{});
 assert.equal((await api.request({method:'screenshot',max_width:9000})).ok,false);
 assert.equal((await api.request({method:'screenshot',width:640})).ok,false);
 assert.equal(captures,0);
 const result=(await api.request({method:'screenshot',max_width:640}));
 assert.equal(result.ok,true);assert.equal(result.value.max_height,720);
 assert.equal(result.value.frame,7);assert.equal(captures,1);assert.equal(ticks,0);assert.deepEqual(result.effects,[]);
});

// A thrown runtime error is the engine's JSON result; this one is what a script handing geometry3d a bad vertex gave.
const thrown=()=>Error(JSON.stringify({diagnostic:{code:'LUAU_RUNTIME_ERROR',explanation:'runtime error: GEOMETRY3D_INVALID: vertex 7 (z=3) is out of range\nstack traceback:\n\t[C]: in ?\n\t[string "scripts/main.luau"]:50526: in function \'publish\'',facts:{message:'runtime error: GEOMETRY3D_INVALID again',runtime:'Luau',script:'scripts/main.luau'},source:null}}));
test('after the player stops every refusal names the cause, and cached reads still answer',async()=>{
 const failure=describeFailure(thrown(),312);
 assert.deepEqual([failure.code,failure.file,failure.line,failure.frame],['LUAU_RUNTIME_ERROR','scripts/main.luau',50526,312]);assert.equal('facts'in failure,false,'nothing is said twice');
 let drew=0;const snapshot={world:{frame:312,entities:[],observations:{screen:'battle'}}};
 const api=createDeveloperAPI({getFailure:()=>failure,getSnapshot:()=>snapshot,getPaused:()=>false,getStats:()=>null,capture(){drew++;throw Error('UI_SCROLL_DISPOSED');}},{console:()=>[],network:()=>[]});
 for(const request of [{method:'screenshot'},{method:'pause',paused:true},{method:'snapshot'},{method:'restart'}]){
  const result=await api.request(request);assert.equal(result.ok,false);assert.equal(result.diagnostics[0].code,'PLAYER_STOPPED');
  assert.match(result.diagnostics[0].explanation,/stopped at frame 312: LUAU_RUNTIME_ERROR: GEOMETRY3D_INVALID: vertex 7/);assert.equal(result.diagnostics[0].facts.cause.line,50526);
 }
 assert.equal(drew,0,'nothing is asked of a disposed renderer');
 const status=(await api.request({method:'status'})).value;assert.equal(status.state,'stopped');assert.equal(status.cause.code,'LUAU_RUNTIME_ERROR');assert.equal(status.images,null);
 for(const method of AFTER_STOP.filter(m=>!['assets','asset.usages'].includes(m)))assert.equal((await api.request({method})).ok,true,method);
});
test('an operation that stops the player reports that stop, and a failed step names the script line',async()=>{
 let failure=null;const host={getFailure:()=>failure,getSnapshot:()=>({world:{frame:4}}),getPaused:()=>true,tick(){throw thrown();},draw(){}};
 const api=createDeveloperAPI(host,{});
 const step=await api.request({method:'step'});assert.equal(step.diagnostics[0].code,'LUAU_RUNTIME_ERROR');assert.match(step.diagnostics[0].explanation,/^GEOMETRY3D_INVALID: vertex 7/);assert.deepEqual(step.diagnostics[0].facts,{frame:4,file:'scripts/main.luau',line:50526});
 host.tick=()=>{failure=describeFailure(thrown(),4);throw Error('UI_SCROLL_DISPOSED');};
 assert.equal((await api.request({method:'step'})).diagnostics[0].code,'PLAYER_STOPPED');
});
test('a failed step stays visible until one works',async()=>{
 let works=false,paused=true;const host={getSnapshot:()=>({world:{frame:4}}),getPaused:()=>paused,getTickRate:()=>paused?null:0,tick(){if(!works)throw thrown();},draw(){},capture:async()=>({frame:4,complete:true})};
 const api=createDeveloperAPI(host,{}),status=async()=>(await api.request({method:'status'})).value;
 assert.equal((await status()).failed_step,null);assert.equal((await status()).hint,null);
 const step=await api.request({method:'step'});assert.match(step.effects[0].reason,/still from before it/);
 let now=await status();assert.deepEqual([now.state,now.cause,now.failed_step.code,now.failed_step.line],['paused',null,'LUAU_RUNTIME_ERROR',50526]);assert.match(now.hint,/last step failed.*resuming would stop the player/);
 const shot=await api.request({method:'screenshot'});assert.equal(shot.ok,true);assert.equal(shot.diagnostics[0].code,'LAST_STEP_FAILED');assert.match(shot.diagnostics[0].explanation,/LUAU_RUNTIME_ERROR: GEOMETRY3D_INVALID/);
 works=true;assert.equal((await api.request({method:'step'})).ok,true);assert.equal((await status()).failed_step,null);
 paused=false;assert.match((await status()).hint,/not stuck.*animation frames/);
});
test('tools.invoke says what is missing and when its effect shows',async()=>{
 const host={getSnapshot:()=>({world:{frame:7}}),getPaused:()=>true,draw(){},acceptSnapshot(){},coreRequest:async request=>{
  if(request.method==='invoke'&&request.id==='gone')throw Error(JSON.stringify({diagnostic:{code:'DEBUG_INVOKE_FAILED',explanation:'DEBUG_CONTROL_NOT_FOUND. No callback ran, so nothing changed.',facts:{callback_started:false}}}));
  return {tools:{revision:3,controls:[]},observation:{world:{frame:7}},performance:{}};}};
 const api=createDeveloperAPI(host,{}),why=async request=>(await api.request({method:'tools.invoke',...request})).diagnostics[0].explanation;
 assert.match(await why({revision:3}),/id is missing.*tools\.list/);assert.match(await why({id:'fx.palm'}),/revision is missing.*tools\.list/);assert.match(await why({id:'fx.palm',revision:3,value:1}),/only for a checkbox/);
 const ran=await api.request({method:'tools.invoke',id:'fx.palm',revision:3});assert.deepEqual(Object.keys(ran.value),['frame','tools','next']);assert.match(ran.value.next,/after the next tick: step/);
 assert.deepEqual((await api.request({method:'tools.invoke',id:'gone',revision:3})).effects,[],'nothing ran, so there is nothing to inspect');
});
test('a typo lists what exists',async()=>{
 const api=createDeveloperAPI({getSnapshot:()=>({world:{frame:0}})},{});
 assert.match((await api.request({method:'screnshot'})).diagnostics[0].explanation,/"screnshot" is not a method.*status.*screenshot/);
 assert.match((await api.request({method:'screenshot',width:640})).diagnostics[0].explanation,/screenshot does not take width; it takes max_width, max_height, wait_ms/);
 assert.match((await api.request({method:'status',now:true})).diagnostics[0].explanation,/status does not take now; it takes no fields/);
 const description=(await api.request({method:'describe'})).value;assert.equal(description.start_with,'status');assert.deepEqual(description.after_stop,AFTER_STOP);assert.equal(description.after_failed_start.includes('hierarchy'),false);
 assert.deepEqual(Object.keys(description.purposes).sort(),Object.keys(description.methods).sort(),'every method says what it is for');
});
test('a picture with parts missing says which, and the wait is bounded',async()=>{
 const asked=[];let value={frame:1,complete:true,waited_ms:0,images:{loading:[],failed:[]}};
 const api=createDeveloperAPI({getSnapshot:()=>({world:{frame:1}}),capture:async options=>{asked.push(options.wait_ms);return value;}},{});
 assert.deepEqual((await api.request({method:'screenshot'})).diagnostics,[]);
 value={frame:1,complete:false,waited_ms:40,images:{loading:['texture://wolf'],failed:[{id:'texture://palm',error:'IMAGE_LOAD_FAILED'}]}};
 const partial=await api.request({method:'screenshot',wait_ms:40});assert.equal(partial.ok,true);assert.equal(partial.diagnostics[0].code,'SCREENSHOT_INCOMPLETE');
 assert.match(partial.diagnostics[0].explanation,/Failed to load: texture:\/\/palm \(IMAGE_LOAD_FAILED\)\. Still loading: texture:\/\/wolf/);
 assert.deepEqual(asked,[5000,40]);
 for(const wait_ms of [-1,1.5,30001,'40'])assert.equal((await api.request({method:'screenshot',wait_ms})).ok,false);
});

// The loop of the actual player (web/player: session, ticks, frames, profile) with the real backend
// (deterministic worker), real interpolator and real player profiler.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRuntimeBackend} from './runtime-backend.mjs';
import {createPlayerProfiler} from './raster-diagnostics.mjs';
import {createPlayerCompletionMetrics} from './player-completion.mjs';
import {createAsyncScheduler} from './async-scheduler.mjs';
import {createPlayerPerformance} from '../player/performance.mjs';
import {openControls} from '../player/fixtures/controls.mjs';
import {openLoop} from '../player/fixtures/running.mjs';
class Remote{
 constructor(){this.fail=false;this.frame=0;this.posts=[];}
 postMessage({id,command}){this.posts.push(command.kind);const deliver=()=>{
  if(command.kind==='init')return this.onmessage({data:{id,ok:true,packet:{value:null,updates:[],removed:[]}}});
  if(this.fail)return this.onmessage({data:{id,ok:false,error:'TICK_FAILED'}});
  this.onmessage({data:{id,ok:true,packet:{value:{world:{frame:++this.frame,time_seconds:this.frame/60,entities:{}},save_payload:this.savePayload===undefined?{n:this.frame}:this.savePayload},updates:[],removed:[]},metrics:{}}});};if(command.kind==='tick'&&this.holdTick)this.release=()=>{this.holdTick=false;setTimeout(deliver);};else setTimeout(deliver);}
 terminate(){}
}
async function fixture(profiler,{throwDraw=false,drawOutcome,uiOutcome={status:'completed'},cursorOutcome={status:'completed'},controls,completion,saved=null,setItem}={}){
 let remote;class W extends Remote{constructor(){super();remote=this;}}
 const backend=await createRuntimeBackend({kind:'worker',url:'http://unone.test/r.js',WorkerClass:W,...(profiler?{profiler}:{})});
 const log=[],storage=new Map();
 const renderer={draw(s){log.push(['render',s.world.frame]);profiler?.renderer.mark('frame_decode_validate');if(throwDraw)throw Error('RENDER_FAILED');profiler?.renderer.outcome('completed');return drawOutcome;},
  metrics:()=>({}),};
 const loop=await openLoop({backend,renderer,profiler,controls,completion,saved,ui:{draw(){log.push(['ui']);return uiOutcome;}},cursor:{update:()=>cursorOutcome},
  storage:{getItem:()=>null,setItem:setItem??((k,v)=>{storage.set(k,v);log.push(['save']);})}});
 return {...loop,backend,log,storage,remote:()=>remote};
}
async function journey(f){
 await f.ticks.run();f.frames.draw();f.frames.draw();
 const a=f.ticks.run(),b=f.ticks.run();assert.equal(a,b,'in-flight tick is shared');await a;f.frames.draw();
}
test('disabled profiling leaves draw/update/save behavior and published datasets unchanged',async()=>{
 const off=await fixture(null);await journey(off);
 const on=await fixture(createPlayerProfiler({limit:64}));await journey(on);
 assert.deepEqual(on.log,off.log);assert.deepEqual([...on.storage],[...off.storage]);
 assert.deepEqual(on.remote().posts,off.remote().posts,'no extra backend commands or gameplay updates');
 assert.equal(off.body.dataset.playerProfile,undefined);
 assert.deepEqual(Object.keys(off.body.dataset).sort(),['playerCursor','playerFrame']);
});
test('updates and draws are distinct identities; redraws of one snapshot are flagged, not new updates',async()=>{
 const p=createPlayerProfiler({limit:64}),f=await fixture(p);await journey(f);
 const events=p.report().events,updates=events.filter(e=>e.kind==='update'),draws=events.filter(e=>e.kind==='draw');
 assert.deepEqual(updates.map(e=>[e.id,e.status,e.attrs.command,e.attrs.snapshot_frame]),[['update:1','ok','command:2',1],['update:2','ok','command:3',2]]);
 assert.deepEqual(updates[0].spans.map(s=>s.name),['input_consume','backend_request','accept_snapshot','audio_sync','save_persist']);
 const commands=events.filter(e=>e.kind==='command'&&e.attrs.command_kind==='tick');
 assert.deepEqual(commands.map(e=>[e.id,e.attrs.owner]),[['command:2','update:1'],['command:3','update:2']]);
 assert.deepEqual(draws.map(e=>[e.id,e.status,e.attrs.source_command,e.attrs.snapshot_frame,e.attrs.redraw]),
  [['draw:1','completed','command:2',1,false],['draw:2','completed','command:2',1,true],['draw:3','completed','command:3',2,false]]);
 assert.deepEqual(draws[0].spans.map(s=>[s.name,s.parent]),[['interpolation_sample',null],['frame_decode_validate','renderer_draw'],['renderer_draw',null],['ui_draw',null],['host_publish',null]]);
 const coalesced=events.filter(e=>e.kind==='update_request');
 assert.deepEqual(coalesced.map(e=>[e.status,e.attrs.joined]),[['coalesced','update:2']]);
});
test('failed updates and draws keep identity and status, then rethrow unchanged',async()=>{
 const p=createPlayerProfiler({limit:64}),f=await fixture(p,{throwDraw:true});
 f.remote().fail=true;await assert.rejects(f.ticks.run(),/TICK_FAILED/);
 const failed=p.report().events.filter(e=>e.kind==='update').at(-1);assert.deepEqual([failed.id,failed.status,failed.attrs.error_code],['update:1','error','TICK_FAILED']);
 assert.throws(()=>f.frames.draw(),/RENDER_FAILED/);
 const draw=p.report().events.filter(e=>e.kind==='draw').at(-1);assert.deepEqual([draw.id,draw.status,draw.attrs.error_code],['draw:1','error','RENDER_FAILED']);
 assert.equal(draw.spans.at(-1).name,'renderer_draw','partial spans up to the failing phase');
});

test('actual player keeps accepting and drawing worker updates when optional gamepad API is forbidden',async()=>{
 let calls=0;
 const page=openControls({navigator:{getGamepads(){calls++;throw Object.assign(Error('Third-party gamepad denied'),{name:'SecurityError'});}}}),pads=[],{setGamepads}=page.input;
 Object.defineProperty(page.input,'setGamepads',{value:states=>{pads.push(states);setGamepads(states);}});
 const f=await fixture(null,{drawOutcome:{status:'completed'},controls:page.controls});
 for(let i=0;i<3;i++){await f.ticks.run();f.frames.draw();}
 assert.equal(calls,1);assert.equal(pads.length,3);assert(pads.every(p=>p.length===0));assert.equal(f.session.snapshot.world.frame,3);assert.equal(f.completion.snapshot().completed_draws,3);assert.deepEqual(f.remote().posts,['init','tick','tick','tick']);assert.equal(page.controls.gamepads().state,'blocked');f.backend.close();
});
test('actual player manual replay frames do not poll browser controllers',async()=>{
 let calls=0;const {controls}=openControls({navigator:{getGamepads(){calls++;return [];}}}),f=await fixture(null,{controls});controls.overrideNext({actions:[]});await f.ticks.run();assert.equal(calls,0,'manual input must not poll hardware');assert.equal(f.session.snapshot.world.frame,1);await f.ticks.run();assert.equal(calls,1);f.backend.close();
});
test('an in-flight update evicted by a command backlog still completes the real tick unchanged',async()=>{
 async function backlog(profiler){
  const f=await fixture(profiler);const tick=f.ticks.run();
  // e.g. a resize flood while the tick is in flight: 16 legal queued commands.
  const flood=Array.from({length:16},()=>f.backend.request({kind:'viewport',width:1280,height:720}));
  await tick;await Promise.all(flood);f.frames.draw();return f;
 }
 const off=await backlog(null),p=createPlayerProfiler({limit:16}),on=await backlog(p);
 assert.deepEqual(on.log,off.log);assert.deepEqual([...on.storage],[...off.storage]);assert.deepEqual(on.remote().posts,off.remote().posts);
 const r=p.report();assert(r.counts.abandoned>=1);assert.equal(r.counts.late_ends,r.counts.abandoned);
 assert.equal(r.counts.open,0);
});
test('actual main entry with worker snapshots counts only complete world/UI/cursor submissions',async()=>{
 const done={status:'completed'};
 for(const options of [{drawOutcome:{status:'skipped',reason:'frame_resources_pending'}},{drawOutcome:done,uiOutcome:{status:'skipped',reason:'ui_assets_pending'}},{drawOutcome:done,cursorOutcome:{status:'skipped',reason:'cursor_assets_pending'}},{}]){
  const f=await fixture(null,options);await f.ticks.run();f.frames.draw();
  const r=f.completion.snapshot();assert.equal(r.simulation_frame,1);assert.equal(r.simulation_time_seconds,1/60);assert.equal(r.completed_draws,0);assert.equal(r.last_presented_snapshot_frame,null);
  assert.deepEqual(f.remote().posts,['init','tick'],'metrics add no worker commands');f.backend.close();
 }
 const f=await fixture(null,{drawOutcome:done});await f.ticks.run();f.frames.draw();f.frames.draw();
 let r=f.completion.snapshot();assert.equal(r.completed_draws,2);assert.equal(r.presented_frame_changes,1);assert.equal(r.last_presented_snapshot_frame,1);
 await f.ticks.run();r=f.completion.snapshot();assert.equal(r.simulation_frame,2);assert.equal(r.last_presented_snapshot_frame,1,'accepted worker reply is not a completed draw');
 f.session.accept({world:{frame:0,time_seconds:0}},{reset:true,newSession:true});r=f.completion.snapshot();assert.equal(r.draw_attempts,0);assert.equal(r.simulation_frame,0);f.backend.close();
});

test('actual player with real worker accepts then draws each fixed tick under its originating RAF token',async t=>{
 let time=0,id=0,prepared,failure=null;t.mock.method(performance,'now',()=>time);
 const f=await fixture(null,{drawOutcome:{status:'completed'},completion:createPlayerCompletionMetrics({now:()=>time})}),frames=new Map();
 f.session.accept(f.session.snapshot,{reset:true,newSession:true});
 const scheduler=createAsyncScheduler({now:()=>time,raf:fn=>{frames.set(++id,fn);return id;},cancelRaf:n=>frames.delete(n),visibilityTarget:null,
  tick:()=>f.ticks.run(),render:(at,start,flight,source,budget)=>f.frames.draw(at,start,flight,source,budget),onError:error=>failure=error,
  onRafEnd:(...args)=>f.completion.rafEnd(...args),onPreparationStart:()=>f.completion.epoch(),
  onPreparationEnd:(...args)=>{f.completion.preparationEnd(...args);prepared?.();}});f.run(scheduler);
 scheduler.start();
 for(let i=1;i<=120;i++){
  time=Math.round(i*1000/60*10)/10;const pending=[...frames.values()];frames.clear();assert.equal(pending.length,1);
  const done=new Promise(resolve=>prepared=resolve);pending[0](time);await done;assert.equal(failure,null);
 }
 const r=f.completion.snapshot();assert.equal(r.simulation_frame,120);assert.equal(r.completed_draws,120);assert.equal(r.presented_frame_changes,120);assert.equal(r.last_presented_snapshot_frame,120);
 assert.deepEqual(f.log.filter(x=>x[0]==='render').map(x=>x[1]),Array.from({length:120},(_,i)=>i+1));assert.equal(scheduler.totalDroppedSteps,0);assert(Math.abs(r.completed_intervals.p99_ms-16.7)<1e-6);
 assert.equal(r.raf_diagnostics.source_counts.scheduler_raf,120);assert.equal(r.raf_diagnostics.preparation_steps,120);assert.equal('samples'in r.raf_diagnostics,false);assert(Math.abs(r.successful_submission_raf_intervals.p99_ms-16.7)<1e-6);
 const pairs=f.completion.snapshot({includeRafSamples:true,windowMs:1000}).raf_diagnostics.samples;assert(pairs.length<=61);assert.equal(pairs.at(-1).snapshot_frame,120);assert.equal(pairs.at(-1).source,'scheduler_raf');assert.equal(pairs.at(-1).callback_end_ms,2000);
 assert.deepEqual(f.remote().posts,['init',...Array(120).fill('tick')]);scheduler.stop();f.backend.close();
});

test('actual player awaits one worker publication and draws once in its originating RAF continuation',async t=>{
 let time=0,id=0,prepared,failure=null;t.mock.method(performance,'now',()=>time);
 const f=await fixture(null,{drawOutcome:{status:'completed'},completion:createPlayerCompletionMetrics({now:()=>time})}),frames=new Map();
 f.session.accept(f.session.snapshot,{reset:true,newSession:true});
 const scheduler=createAsyncScheduler({now:()=>time,raf:fn=>{frames.set(++id,fn);return id;},cancelRaf:n=>frames.delete(n),visibilityTarget:null,
  tick:()=>f.ticks.run(),render:(at,start,flight,source,budget)=>f.frames.draw(at,start,flight,source,budget),onError:error=>failure=error,
  onRafEnd:(...args)=>f.completion.rafEnd(...args),onPreparationStart:()=>f.completion.epoch(),
  onPreparationEnd:(...args)=>{f.completion.preparationEnd(...args);prepared?.();}});f.run(scheduler);
 f.remote().holdTick=true;scheduler.start();time=16.7;const draw=[...frames.values()][0];frames.clear();const done=new Promise(resolve=>prepared=resolve);draw(time);
 for(let i=0;i<8;i++)await Promise.resolve();
 assert.deepEqual(f.remote().posts,['init','tick']);assert.equal(frames.size,0);assert.equal(f.completion.snapshot().completed_draws,0);assert.equal(f.completion.snapshot().last_presented_snapshot_frame,null);
 time=30;f.remote().release();await done;assert.equal(failure,null);
 const r=f.completion.snapshot({includeRafSamples:true});assert.equal(r.completed_draws,1);assert.equal(r.presented_frame_changes,1);assert.equal(r.last_presented_snapshot_frame,1);assert.equal(frames.size,1);
 assert.deepEqual(f.log.filter(x=>x[0]==='render'),[['render',1]]);assert.equal(r.raf_diagnostics.samples[0].raf_time_ms,16.7);assert.equal(r.raf_diagnostics.samples[0].start_ms,30);assert.equal(r.callback_sync_wall.max_ms,0);assert(Math.abs(r.preparation_wall.max_ms-13.3)<1e-6);
 time=33.4;const next=[...frames.values()][0];frames.clear();const again=new Promise(resolve=>prepared=resolve);next(time);await again;assert.equal(f.completion.snapshot().last_presented_snapshot_frame,2);scheduler.stop();f.backend.close();
});

test('actual tick persistence skips unchanged saves and commits the marker only after successful change/clear writes',async()=>{
 const writes=[],error=Error('storage quota denied');let full=false;
 const f=await fixture(null,{saved:'{"coins":1}',setItem(key,text){if(full)throw error;writes.push(text);}});
 f.remote().savePayload={coins:1};await f.ticks.run();await f.ticks.run();assert.deepEqual(writes,[]);
 f.remote().savePayload={coins:2};await f.ticks.run();await f.ticks.run();assert.deepEqual(writes,['{"coins":2}']);
 f.remote().savePayload=null;await f.ticks.run();await f.ticks.run();assert.deepEqual(writes,['{"coins":2}','null']);
 f.remote().savePayload={coins:3};full=true;
 await assert.rejects(f.ticks.run(),e=>e===error);assert.equal(f.save.payload,null,'failed storage cannot mark accepted simulation data as persisted');
 full=false;await f.ticks.run();
 assert.deepEqual(writes,['{"coins":2}','null','{"coins":3}']);assert.deepEqual(f.save.payload,{coins:3});f.backend.close();
});

test('actual public accessor forwards opt-in paired RAF samples and rejects unknown or malformed options without backend work',()=>{
 const window={},completion=createPlayerCompletionMetrics({now:()=>10});let packs=null;
 for(const [key,value] of Object.entries({window,location:{search:''},document:{body:{dataset:{}}}}))Object.defineProperty(globalThis,key,{value,configurable:true,writable:true});
 const performance=createPlayerPerformance({completion,run:()=>({droppedSteps:null,paused:false,backend:'worker'}),parts:()=>packs?{packs}:{},owners(){throw Error('nobody asked for the memory');}});
 const read=window.unonePlayerPerformance.snapshot;
 for(const options of [null,1,[],{unknown:true},{includeRafSamples:null},{includeRafSamples:1},{windowMs:null}])assert.throws(()=>read(options),/PLAYER_PERFORMANCE/);
 const done={status:'completed'};completion.finish(done,done,done,1,9,'scheduler_raf',5,6);completion.rafEnd(5,6,10);
 assert.equal(read().backend,'worker');assert.equal('packs'in read(),false);
 packs={files_from_packs:2};assert.equal(read().packs.files_from_packs,2);assert.equal('samples'in read().raf_diagnostics,false);const requested=read({includeRafSamples:true,windowMs:1000});assert.equal(requested.version,1);assert.equal(requested.raf_diagnostics.samples.length,1);assert.equal(requested.raf_diagnostics.samples[0].raf_time_ms,5);performance.dispose();assert.equal('unonePlayerPerformance'in window,false);
});

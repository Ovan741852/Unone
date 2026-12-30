import test from 'node:test';
import assert from 'node:assert/strict';
import {createPlayerProfiler} from './raster-diagnostics.mjs';
import {createPlayerProfile} from '../player/profile.mjs';
import {openPlayer} from '../player/fixtures/main-page.mjs';
function registration(limit){
 const body={dataset:{}};Object.defineProperty(globalThis,'document',{value:{body},configurable:true,writable:true});
 const profiler=createPlayerProfiler({limit,now:()=>0});
 return{profiler,body,wake:createPlayerProfile(profiler).wake};
}
test('production main enables bounded passive wake records only through the real profile opt-in',async()=>{
 for(const [search,on] of [['',false],['?unone_profile=1&unone_profile_limit=16',true]]){
  let options=null;
  const page=await openPlayer({world:()=>({}),search,modules:{'../shared/async-scheduler.mjs':real=>({...real,createPlaybackClocks:value=>real.createPlaybackClocks(options=value)})}});
  try{
   await page.opened();
   assert.equal(typeof options.onWakeDiagnostic,on?'function':'object');assert.equal(options.onWake,null,'only a development page watches its wakes');
   assert.equal('unonePlayerProfile'in page.window,on);
  }finally{page.dispose();}
 }
 const on=registration(16);
 for(let i=0;i<25;i++)on.wake({source:'raf',raf_time_ms:i*10,wake_start_ms:i*10,wake_end_ms:i*10+4,generation:1,generation_end:1,reset_before_wake:i===0,reset_during_wake:false,elapsed_ms:10,acc_before_ms:0,acc_after_ms:0,acc_current_ms:0,due:1,admitted:1,lost:0,actual_steps:1,attempted_steps:1,dropped_delta:0,cancelled:false,paused:false,error:null});
 const report=on.profiler.report();assert.equal(report.events.length,16);assert.equal(report.counts.overwritten,9);assert(report.events.every(e=>e.kind==='wake'&&e.status==='ok'));
 const row=report.events.at(-1);assert.equal(row.attrs.raf_time_ms,240);assert.equal(row.attrs.actual_steps,1);assert.equal(row.attrs.wake_end_ms-row.attrs.wake_start_ms,4);assert.equal(row.wall_ms,0,'event wall is observer recording, not duplicated update/draw wall');
 assert.equal(Object.hasOwn(row.attrs,'error_code'),false,'healthy null error must not become an UNCLASSIFIED error');
});
test('actual main wake consumer records only genuine sanitized errors and preserves cancellation status',()=>{
 const on=registration();
 on.wake({cancelled:false,error:'TICK_FAILED: private runtime detail',raf_time_ms:10});
 on.wake({cancelled:true,error:'RUNTIME_CLOSED: abandoned request',raf_time_ms:20});
 const [failed,cancelled]=on.profiler.report().events;
 assert.equal(failed.status,'error');assert.equal(failed.attrs.error_code,'TICK_FAILED');assert.equal(Object.hasOwn(failed.attrs,'error'),false);
 assert.equal(cancelled.status,'cancelled');assert.equal(cancelled.attrs.error_code,'RUNTIME_CLOSED');assert.equal(Object.hasOwn(cancelled.attrs,'error'),false);
});
test('actual main wake observer failure cannot escape into game scheduling',()=>{
 const body={dataset:{}};Object.defineProperty(globalThis,'document',{value:{body},configurable:true,writable:true});
 const profile=createPlayerProfile({record(){throw Error('PROFILER_SINK_FAILED');}});
 assert.doesNotThrow(()=>profile.wake({cancelled:false,error:null}));assert.match(body.dataset.playerProfileError,/PROFILER_SINK_FAILED/);
});

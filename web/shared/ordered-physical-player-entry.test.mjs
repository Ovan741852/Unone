import {test} from 'node:test';import assert from 'node:assert/strict';
import {openControls} from '../player/fixtures/controls.mjs';
import {idleControls,openLoop} from '../player/fixtures/running.mjs';
import {DRAW_COMPLETED} from './player-completion.mjs';
const draw=()=>DRAW_COMPLETED,loop=(backend,controls)=>openLoop({backend:{memory(){},...backend},controls,renderer:{draw},ui:{draw},cursor:{update:draw}});
// A page that is ready has told its queue where the focus and the stage are: `first` rows.
async function entry(backend){
 const page=openControls({profile:'ordered_physical_v1'}),{ticks}=await loop(backend,page.controls);
 page.controls.activate();const first=page.report().pending;assert(first>0);
 return{page,ticks,first};
}
test('actual player advance leases one prefix, accepts exact Core world receipt, then admits later arrivals',async()=>{
 let finish;const {page,ticks,first}=await entry({request:command=>new Promise(resolve=>{finish=()=>resolve({world:{physical_input_receipt:{profile:'ordered_physical_v1',epoch:1,through_sequence:command.input.physical.through_sequence}},save_payload:{}});})});
 const running=ticks.run();page.window.emit('blur');
 const {pending}=page.report(),later=pending-first;assert(later>0,'rows that came while the runtime worked');assert.equal(page.report().committed,0);finish();await running;
 assert.equal(page.report().committed,first);assert.equal(page.report().pending,later);assert.deepEqual(page.rows().map(e=>e.sequence),Array.from({length:later},(_,i)=>first+i+1));
});
test('actual player advance fails closed for missing/mismatched receipt and unknown worker completion',async()=>{
 for(const request of [async()=>({world:{},save_payload:{}}),async()=>{throw Error('WORKER_REQUEST_TIMEOUT');}]){
  const {page,ticks,first}=await entry({request});await assert.rejects(ticks.run());assert.equal(page.report().pending,first);assert.equal(page.report().committed,0);
  assert.match(page.report().fault,/TERMINAL/);assert.throws(()=>page.rows());
 }
});
test('legacy omission uses unchanged snapshot input and does not require a receipt',async()=>{
 let actual;const {ticks}=await loop({request:async command=>{actual=command.input;return{world:{frame:1},save_payload:{}};}},idleControls());
 await ticks.run();assert.deepEqual(JSON.parse(JSON.stringify(actual)),{actions:{}});
});

// The proof that a finished picture of the game is on the canvas, given by the whole renderer with the checked raster.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openRenderer} from './fixtures/webgl.mjs';

async function open(options){
  const lab=await openRenderer({size:[128,72],checked:true,...options}),{startupPresentation:proof}=lab.renderer;
  return {...lab,proof,draw:()=>lab.renderer.draw({entities:{},projected_world_visible:false}),state:()=>proof.sample().state};
}
test('a legal empty game draw completes before the token exists',async()=>{
  const f=await open();assert.equal(f.state(),'needs_draw');f.draw();
  assert.equal(f.state(),'presented');assert.equal(f.proof.metrics().game_draw_sequence,1);
  const copy=f.proof.metrics();copy.physical_size[0]=1;assert.deepEqual(f.proof.metrics().physical_size,[128,72]);
  f.renderer.dispose();
});
test('a skipped draw cannot count; a new epoch, physical size or DPR needs another completed game pass',async()=>{
  const f=await open();f.draw();f.lose({told:false});f.calls.length=0;f.draw();assert.equal(f.count('clear'),0);assert.equal(f.state(),'lost');
  f.restore();assert.equal(f.state(),'needs_draw');f.draw();assert.equal(f.proof.metrics().context_epoch,2);
  f.canvas.clientWidth=80;f.canvas.clientHeight=60;f.renderer.setPixelRatio(2);assert.equal(f.state(),'needs_draw');f.draw();
  assert.deepEqual(f.proof.metrics().physical_size,[160,120]);assert.equal(f.proof.metrics().dpr,2);
  assert.equal(f.proof.metrics().game_draw_sequence,3);assert.equal(f.proof.metrics().target_generation,3);
  f.renderer.dispose();
});
test('a loss during the world\'s own draw revokes the token; subscription cleanup and dispose are idempotent',async()=>{
  const f=await open();let changes=0;const off=f.proof.subscribe(()=>changes++);f.draw();
  f.watch('clear',()=>f.lose({told:false}));f.draw();f.watch('clear',null);
  assert.equal(f.proof.metrics(),null);assert.equal(f.state(),'lost');assert.equal(changes,1);
  off();off();f.proof.changed();assert.equal(changes,1);
  const off2=f.proof.subscribe(()=>changes++);f.proof.dispose();f.proof.dispose();off2();assert.equal(changes,2);
  assert.throws(()=>f.proof.sample(),/DISPOSED/);
  f.renderer.dispose();
});

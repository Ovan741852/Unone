// When the renderer finds out that its context is gone: the flag can turn before the browser says so, at any look.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openRenderer} from './fixtures/webgl.mjs';
import {createRasterCapability} from './projected-raster-capability.js';

async function open(options={}){
  const states=[],lab=await openRenderer({checked:true,onRasterState:({projected})=>states.push(projected.status),...options});
  lab.calls.length=0;states.length=0;
  return {...lab,states,draw:()=>lab.renderer.draw({projected_world_visible:false}),projected:()=>lab.renderer.metrics().raster.projected};
}

test('a draw detects raw context loss before the host\'s hook, a resize or GPU work',async()=>{
  let hooks=0;const f=await open({beforeRender(){hooks++;}});
  f.lose({told:false});f.canvas.clientWidth=300;
  assert.equal(f.draw().reason,'raster_unavailable');
  assert.equal(f.projected().status,'lost');assert.equal(hooks,0);assert.equal(f.canvas.width,64);
  assert.deepEqual(f.calls.filter(([name])=>!name.startsWith('delete')),[],'only what the context held is let go of');
  assert.deepEqual(f.states,['lost']);f.tellLost();assert.deepEqual(f.states,['lost'],'the event brings no news');
  assert.equal(f.projected().context_epoch,1);
  f.restore();f.canvas.dispatchEvent(new Event('webglcontextrestored'));
  assert.equal(f.projected().context_epoch,2);assert.equal(f.projected().status,'unchecked');
  assert.equal(f.draw().status,'completed');assert.equal(f.projected().last_validation.context_epoch,2);
  f.renderer.dispose();
});
test('a draw looks again after the host\'s hook, before a resize and GPU work',async()=>{
  let hooks=0;const f=await open({beforeRender(){hooks++;f.lose({told:false});}});
  f.canvas.clientWidth=300;
  assert.equal(f.draw().reason,'raster_unavailable');
  assert.equal(f.projected().status,'lost');assert.equal(hooks,1);assert.equal(f.canvas.width,64);
  assert.deepEqual(f.calls.filter(([name])=>!name.startsWith('delete')),[]);
  f.renderer.dispose();
});
test('a loss between isContextLost and getContextAttributes ends the check of the target',async()=>{
  const f=await open();
  f.canvas.clientWidth=300;f.watch('getContextAttributes',()=>f.lose({told:false}));
  assert.equal(f.draw().reason,'raster_validation');assert.equal(f.projected().status,'lost');assert.equal(f.count('readPixels'),0);
  f.renderer.dispose();
});
test('loss discovered by validation is recoverable, duplicate events do not create epochs',()=>{
  let first=true;const states=[],cap=createRasterCapability({policy:{requested:'upper_left_checked'},profile:{version:'test',hash:'ab'},
    onState:s=>states.push(s),validate:()=>first?(first=false,{lost:true}):({samples:3,passed:3})});
  assert.equal(cap.ensure({width:1280,height:720,dpr:1}),false);assert.equal(cap.metrics().status,'lost');
  assert.equal(cap.metrics().failure,null);assert.equal(cap.metrics().last_validation,null);cap.lost();cap.restored();cap.restored();
  assert.equal(cap.metrics().context_epoch,2);assert.equal(cap.ensure({width:1280,height:720,dpr:1}),true);
  assert.deepEqual(states.map(s=>s.status),['checking','lost','unchecked','checking','validated']);
  cap.dispose();cap.lost();cap.restored();assert.equal(cap.metrics().status,'disposed');
});

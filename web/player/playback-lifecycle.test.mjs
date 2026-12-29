import assert from 'node:assert/strict';
import test from 'node:test';
import {createPlaybackLifecycle} from './playback-lifecycle.mjs';
import {createAsyncScheduler} from '../shared/async-scheduler.mjs';

function fixture(visible=true) {
  const modes=[], input=[];
  let refreshes=0;
  const p=createPlaybackLifecycle({visible,setMode:m=>modes.push(m),
    setInteractive:b=>input.push(b),refreshViewport:()=>refreshes++});
  return {p,modes,input,refreshes:()=>refreshes};
}

function* permutations(list) {
  if (!list.length) yield [];
  for (const first of list)
    for (const rest of permutations(list.filter(x=>x!==first))) yield [first,...rest];
}

test('every release order respects the remaining causes and the first complete frame',()=>{
  const holds={setFrozen:true,setHostPaused:true,setCached:true,setVisible:false,setSurfaceAvailable:false};
  for (const order of permutations(Object.keys(holds))) {
    const {p,input,modes}=fixture();
    p.start();
    for (const name of Object.keys(holds)) p[name](holds[name]);
    assert.equal(modes.at(-1),'stopped');
    for (const name of order) {
      assert.equal(p.canPlay,false,order.join(', '));
      p[name](!holds[name]);
      if (p.canDraw) p.presented(p.generation,'completed');
    }
    assert.equal(p.canPlay,true);
    assert.deepEqual(input,[true,false,true]);
  }
});

test('a stale draw, a partial draw and duplicate browser notifications cannot release the clock',()=>{
  const {p,modes,refreshes}=fixture();
  p.start();
  p.setSurfaceAvailable(false);
  const token=p.generation;
  p.setSurfaceAvailable(false);
  assert.equal(p.generation,token);
  p.setSurfaceAvailable(true);
  p.presented(token,'skipped');
  p.setSurfaceAvailable(false);
  p.presented(p.generation,'completed');
  p.setSurfaceAvailable(true);
  p.setSurfaceAvailable(true);
  p.presented(token,'completed');
  assert.deepEqual(modes,['play','stopped','draw','stopped','draw']);
  assert.equal(refreshes(),2);
  p.presented(p.generation,'completed');
  assert.equal(p.canPlay,true);
});

test('a page cached during startup keeps the initial host pause after a hidden restore',()=>{
  const {p,modes,input}=fixture(false);
  p.setCached(true);
  p.setHostPaused(true);
  p.start();
  p.setSurfaceAvailable(false);
  p.setCached(false);
  p.setSurfaceAvailable(true);
  assert.deepEqual(modes,['stopped']);
  p.setVisible(true);
  p.presented(p.generation,'completed');
  assert.deepEqual(modes,['stopped','draw']);
  p.setHostPaused(false);
  assert.equal(p.canPlay,true);
  assert.deepEqual(input,[false,true]);
});

test('a game started in a hidden tab draws before it starts time',()=>{
  const {p,modes}=fixture(false);
  p.start();
  p.setVisible(true);
  assert.deepEqual(modes,['stopped','draw']);
  p.presented(p.generation,'completed');
  assert.equal(p.canPlay,true);
});

test('shutdown cannot be undone by an outstanding restore, host resume or startup commit',()=>{
  for (const started of [true,false]) {
    const {p,modes}=fixture();
    if (started) p.start();
    p.setSurfaceAvailable(false);
    p.dispose();p.dispose();
    const count=modes.length;
    p.setSurfaceAvailable(true);
    p.start();
    p.setHostPaused(false);
    p.presented(p.generation,'completed');
    assert.equal(p.canPlay,false);
    assert.equal(p.canDraw,false);
    assert.equal(modes.length,count);
  }
});

for (const ahead of [true,false]) test('no lost time or repeat RAF after recovery, simulate_ahead='+ahead,async()=>{
  let time=0,id=0,steps=0,status='skipped';
  const frames=new Map();
  const scheduler=createAsyncScheduler({
    visibilityTarget:null,stepMs:10,ahead,now:()=>time,
    raf:fn=>{frames.set(++id,fn);return id;},cancelRaf:key=>frames.delete(key),
    tick:(_,n=1)=>{steps+=n;},render:()=>p.presented(p.generation,status),onError:e=>{throw e;},
  });
  const p=createPlaybackLifecycle({setMode:scheduler.setMode,setInteractive(){},refreshViewport(){}});
  async function frame(at){
    time=at;
    assert.equal(frames.size,1);
    const [key,callback]=frames.entries().next().value;
    frames.delete(key);await callback(time);
  }
  p.start();await frame(10);
  p.setSurfaceAvailable(false);
  assert.equal(frames.size,0);
  time=90010;
  p.setSurfaceAvailable(true);
  await frame(90030);
  assert.equal(steps,1);
  status='completed';await frame(90060);
  assert.equal(steps,1);
  await frame(90070);
  assert.equal(steps,2);
  assert.equal(scheduler.totalDroppedSteps,0);
  p.dispose();
  assert.equal(frames.size,0);
});
test('a painted frame that misses a picture holds the game for a second at most, counted anew after each interruption',()=>{
 let now=0;const p=createPlaybackLifecycle({setMode(){},setInteractive(){},refreshViewport(){},now:()=>now});
 const late=ms=>{now+=ms;p.presented(p.generation,'late');return p.canPlay;};
 p.start();p.setVisible(false);p.setVisible(true);
 assert.equal(late(5000),false);assert.equal(late(999),false);
 p.setVisible(false);p.setVisible(true);assert.equal(late(1),false,'a new wait');assert.equal(late(500),false);
 p.presented(p.generation,'skipped');assert.equal(p.canPlay,false);assert.equal(late(500),true);
 p.setVisible(false);p.setVisible(true);assert.equal(late(0),false);p.presented(p.generation,'completed');assert.equal(p.canPlay,true);
});
test('fatal shutdown releases live controls once and cannot restart on visibility changes',()=>{
 const {p,input,modes}=fixture();
 p.start();p.dispose();p.dispose();p.setVisible(false);p.setVisible(true);
 assert.deepEqual(input,[true,false]);
 assert.deepEqual(modes,['play','stopped']);
});

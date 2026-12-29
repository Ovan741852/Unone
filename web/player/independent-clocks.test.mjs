import test from 'node:test';
import assert from 'node:assert/strict';
import {createPlaybackClocks} from '../shared/async-scheduler.mjs';
import {createPresentedInput} from '../shared/ui-input.mjs';

function fixture({display=true,work}={}){
 let time=0,ticks=0,draws=0;
 const timers=new Set(),frames=new Set();
 const clocks=createPlaybackClocks({
  stepMs:1000/30,now:()=>time,schedule:fn=>{timers.add(fn);return fn;},cancel:id=>timers.delete(id),
  raf:fn=>{frames.add(fn);return fn;},cancelRaf:id=>frames.delete(id),
  tick:()=>{ticks++;return work?.();},render:display?()=>draws++:null,
  onError:assert.fail,
 });
 return {clocks,at:async(t,show=true)=>{
   time=t;
   const jobs=[...timers];timers.clear();
   for(const job of jobs)job();
   await new Promise(resolve=>setImmediate(resolve));
   if(show){const fs=[...frames];frames.clear();for(const f of fs)f(t);}
 },counts:()=>[ticks,draws,timers.size,frames.size]};
}
test('30 simulation ticks and 120 presentations per second, then no display',async()=>{
 const f=fixture();f.clocks.setMode('play');
 for(let i=1;i<=120;i++)await f.at(i*1000/120);
 assert.deepEqual(f.counts(),[30,120,1,1]);
 for(let i=31;i<=60;i++)await f.at(i*1000/30,false);
 assert.deepEqual(f.counts(),[60,120,1,1]);
 f.clocks.setMode('draw');await f.at(4000);
 assert.deepEqual(f.counts(),[60,121,0,1]);
 f.clocks.stop();assert.deepEqual(f.counts(),[60,121,0,0]);
});
test('rendering never waits for an outstanding simulation command',async()=>{
 let release;
 const f=fixture({work:()=>new Promise(r=>{release=r;})});
 f.clocks.setMode('play');
 for(let i=1;i<=8;i++)await f.at(i*35);
 assert.deepEqual(f.counts(),[1,8,0,1]);
 f.clocks.stop();release();await f.at(380);
 assert.deepEqual(f.counts(),[1,8,0,0]);
});
test('simulation can run with no canvas and no animation frames',async()=>{
 const f=fixture({display:false});f.clocks.setMode('play');
 for(let i=1;i<=30;i++)await f.at(i*1000/30);
 assert.deepEqual(f.counts(),[30,0,1,0]);f.clocks.stop();
});
test('a failed paint cannot swap the previous button or camera',()=>{
 const input=createPresentedInput();
 const node=id=>({kind:'button',id,action:id,rect:{x:0,y:0,width:20,height:20}});
 const frame=x=>({world:{camera:{x}}});
 input.layout([node('old')]);input.commit(frame(1));
 const prepared=node('new');
 input.layout([prepared]);
 prepared.rect.x=80;
 prepared.action='changed-after-layout';
 assert.equal(input.hitTest(10,10).action,'old');
 assert.equal(input.view.world.camera.x,1);
 input.commit(frame(2));
 assert.equal(input.hitTest(10,10).action,'new');
 assert.equal(input.view.world.camera.x,2);
 input.dispose();
});
test('a raw loss between deadlines prevents further ticks before a browser event',async()=>{
 let at=0,step=null,draw=null,ticks=0,lost=false;
 const c=createPlaybackClocks({now:()=>at,stepMs:10,canTick:()=>{
   if(lost)c.setMode('stopped');
   return !lost;
 },schedule:fn=>{step=fn;return 1;},cancel:()=>{step=null;},
 raf:fn=>{draw=fn;return 2;},cancelRaf:()=>{draw=null;},
 tick:()=>{ticks++;lost=true;},render:assert.fail,onError:assert.fail});
 const fire=async()=>{const job=step;step=null;job();await new Promise(r=>setImmediate(r));};
 c.setMode('play');at=40;await fire();
 assert.equal(ticks,1);assert.equal(step,null);assert.equal(draw,null);
 lost=false;at=2000;c.setMode('play');at+=10;await fire();assert.equal(ticks,2);
 assert.equal(c.totalDroppedSteps,0);c.stop();
});
test('a mid-period reset cancels the old deadline and schedules one new interval',()=>{
 let at=0,id=0;
 const timers=new Map();
 const c=createPlaybackClocks({now:()=>at,stepMs:20,schedule:(_,ms)=>{timers.set(++id,at+ms);return id;},
 cancel:key=>timers.delete(key),tick:assert.fail});
 c.setMode('play');at=13;c.resetClock();
 assert.deepEqual([...timers],[[2,33]]);c.stop();
});
test('a paused screen parks after completion, coalesces changes and keeps trying incomplete frames',()=>{
 let id=0,draws=0,at=0;
 const frames=new Map(),next=()=>{
   const [n,fn]=frames.entries().next().value;
   frames.delete(n);fn(at=n*16);
 };
 const c=createPlaybackClocks({now:()=>at,raf:f=>{frames.set(++id,f);return id;},cancelRaf:n=>frames.delete(n),
   render(){draws++;if(draws===3)c.invalidate();return {status:draws===1?'skipped':'completed'};},
   tick:assert.fail,onError:assert.fail});
 c.setMode('draw');next();assert.equal(frames.size,1);next();
 assert.equal(frames.size,0);
 c.invalidate();c.invalidate();assert.equal(frames.size,1);
 next();assert.equal(frames.size,1);next();assert.equal(frames.size,0);
 c.setMode('play');next();assert.equal(frames.size,1);
 c.stop();c.invalidate();assert.equal(frames.size,0);
});

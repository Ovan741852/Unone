// The two clocks of the Web player against a simulated page: refreshes, late timers and callbacks, one main thread and,
// where the runtime has one, a Worker. What counts is what the player sees: which ticks each frame adds.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createPlaybackClocks} from './async-scheduler.mjs';

function numbers(seed){return ()=>{seed=seed+0x6D2B79F5|0;let t=Math.imul(seed^seed>>>15,1|seed);t=t+Math.imul(t^t>>>7,61|t)^t;return ((t^t>>>14)>>>0)/4294967296;};}

/** `jitter` 1: timers and frame callbacks up to a millisecond late, work a quarter longer or shorter, times in tenths. */
async function play({hz,seed=1,seconds=60,tickMs=2,drawMs=3,worker=false,ahead=false,jitter=1,stall=null}){
 const random=numbers(seed),period=1000/hz,phase=random()*period,refreshes=new Map(),timers=new Map(),replies=[],shown=[];
 let time=100+random()*10,ids=0,ticks=0,seen=0,served=0;
 const now=()=>jitter?Math.round(time*10)/10:time,late=()=>jitter*random(),about=ms=>ms*(1+jitter*(random()-.5)*.5);
 const clocks=createPlaybackClocks({now,ahead,workMs:ahead?()=>tickMs:null,onError:error=>{throw error;},
  raf:fn=>{refreshes.set(++ids,{fn,asked:time});return ids;},cancelRaf:id=>refreshes.delete(id),
  schedule:(fn,ms)=>{timers.set(++ids,{fn,at:time+ms+late()});return ids;},cancel:id=>timers.delete(id),
  tick(_last,count=1,drawn){
   if(!worker){time+=about(tickMs);ticks++;return undefined;}
   return new Promise(done=>replies.push({at:time+about(tickMs),run:()=>Promise.resolve(drawn).then(()=>{ticks+=count;done();})}));
  },
  render(at){shown.push({at,ticks:ticks-seen});seen=ticks;time+=about(drawMs);return {status:'completed'};},
 });
 clocks.setMode('play');
 for(const end=time+seconds*1000;time<end;){
  await new Promise(done=>setImmediate(done));
  let next=null;const offer=(at,run)=>{at=Math.max(time,at);if(!next||at<next.at)next={at,run};};
  if(refreshes.size&&!(stall&&time>=stall[0]&&time<stall[1])){
   const asked=Math.min(...Array.from(refreshes.values(),r=>r.asked));let n=Math.ceil((asked-phase)/period);
   if(time>phase+n*period)n=Math.floor((time-phase)/period);
   n=Math.max(served+1,n);const at=phase+n*period;
   offer(at+late(),()=>{served=n;const due=[...refreshes.values()];refreshes.clear();for(const {fn}of due)fn(jitter?Math.round(at*10)/10:at);});
  }
  replies.forEach((reply,i)=>offer(reply.at,()=>{replies.splice(i,1);reply.run();}));
  for(const [id,timer]of timers)offer(timer.at,()=>{timers.delete(id);timer.fn();});
  time=next.at;next.run();
 }
 clocks.stop();
 // At 60 Hz every frame adds one tick, at 90 one frame or two show it, at 120 two.
 const most=Math.ceil(hz/60-.01);let empty=0,double=0,same=0;
 for(const frame of shown.slice(5)){if(frame.ticks>1)double++;if(frame.ticks)same=1;else if(++same>most)empty++;}
 return {ticks,frames:shown.length,empty,double,shown};
}

for(const worker of [false,true]){
 const name=worker?'a Worker':'the main thread',tickMs=worker?4:2;
 test(`ticks on ${name} keep step with the display at 59.94, 60, 60.06, 90 and 120 Hz`,async()=>{
  for(const hz of [59.94,60,60.06,90,120]){
   // The refresh and the simulation part by a whole tick this often, and each time a frame has to add two or none.
   const parted=hz<61?Math.ceil(Math.abs(60-hz)*60):0;
   const steady=await play({hz,worker,tickMs,jitter:0});
   assert.ok(steady.empty+steady.double<=parted,`${hz} Hz: ${steady.empty} empty, ${steady.double} double`);
   assert.ok(Math.abs(steady.frames-hz*60)<=2&&Math.abs(steady.ticks-3600)<=2,`${hz} Hz: ${steady.frames} frames, ${steady.ticks} ticks`);
   for(const seed of [1,2,3,4,5]){
    const {empty,double}=await play({hz,seed,worker,tickMs});assert.ok(empty+double<=parted*5,`${hz} Hz, late timers ${seed}: ${empty} empty, ${double} double`);
   }
  }
 });
}
test('without frames the timer goes on alone, and the display takes the ticks back when it returns',async()=>{
 for(const worker of [false,true]){
  const {ticks,shown}=await play({hz:59.94,seconds:20,worker,tickMs:4,stall:[5000,8000]});
  assert.ok(Math.abs(ticks-1200)<=3,`${ticks} ticks`);
  const after=shown.filter(frame=>frame.at>8100);assert.ok(after.length>700);
  assert.ok(after.filter(frame=>frame.ticks!==1).length<=5,'one tick a frame again');
 }
});
test('a frame waits for no Worker, and slow ticks do not wait for a frame',async()=>{
 const slow=await play({hz:60,seconds:20,worker:true,tickMs:20,jitter:0});
 assert.ok(slow.frames>=1198,`${slow.frames} frames`);assert.ok(slow.ticks>=900,`${slow.ticks} ticks of 20 ms in 20 s`);
 const main=await play({hz:60,seconds:20,tickMs:12});assert.ok(main.frames>=1195&&main.double<=5,`${main.frames} frames, ${main.double} double`);
 // Behind its deadlines, a runtime on the main thread gives every tick a frame of its own.
 const behind=await play({hz:60,seconds:20,tickMs:20});assert.ok(behind.frames>=700,`${behind.frames} frames for ${behind.ticks} ticks`);
});
test('ticks prepared ahead keep step as well',async()=>{
 for(const tickMs of [4,12]){const {empty,double}=await play({hz:60,seconds:20,worker:true,ahead:true,tickMs});assert.ok(empty+double<=4,`${tickMs} ms: ${empty} empty, ${double} double`);}
});

import test from 'node:test';
import assert from 'node:assert/strict';
import {createRenderSurface} from './render-surface.mjs';
import {createRenderWorld} from './render-world.mjs';
import {createPresentationInterpolator} from '../shared/presentation-interpolation.mjs';

const turn=()=>new Promise(resolve=>setImmediate(resolve));
test('destroy the renderer twice after discarding the VM, redraw the same bytes and reject old callbacks',async()=>{
 const world=createRenderWorld(createPresentationInterpolator());
 const binary=Uint8Array.of(0,4,1,2,3);
 world.publish({world:{frame:72,data_textures:{x:{revision:1,memory:{offset:1,byte_length:4}}}}},
   ()=>binary.buffer);
 structuredClone(binary.buffer,{transfer:[binary.buffer]});
 const events=[],released=[],hooks=[];
 let controls,stale,submitted=0;
 const surface=createRenderSurface({
   createReader:world.createReader,
   available:value=>events.push(value),
   create(memory,changed,current){
     hooks.push({changed,current});
     return {metrics:()=>({}),draw(frame){
       assert.equal(frame.world.frame,72);
       const bytes=new Uint8Array(memory(frame.world.data_textures.x));
       assert.deepEqual([...bytes],[4,1,2,3]);
       submitted++;
     }};
   },
   attach:value=>{controls=value;},detach:()=>{controls=null;},dispose:(_,keep)=>released.push(keep),
 });
 await surface.start();
 const submit=(target,frame)=>{
   assert.throws(()=>target.draw({world:frame.world}),/NOT_OWNED/);
   target.draw(frame);
   stale=()=>target.draw(frame);
   return {status:'completed'};
 };
 surface.submit(false,submit);
 assert.throws(stale,/NOT_OWNED/);
 for(let i=0;i<2;i++){
   const previous=controls;
   assert.equal(previous.draw,undefined);
   const pending=surface.rebuild();
   assert.equal(surface.rebuild(),pending);
   let done=false;pending.then(()=>{done=true;});
   await turn();
   assert.equal(hooks[i].current(),false);
   assert.throws(()=>previous.metrics(),/RETIRED/);
   hooks[i].changed(false);
   surface.submit(true,()=>({status:'skipped'}));await turn();
   assert.equal(done,false);
   surface.submit(true,submit);await pending;
 }
 surface.close();surface.close();
 assert.equal(submitted,3);
 assert.deepEqual(events,[false,true,false,true]);
 assert.deepEqual(released,[true,true,false]);
 assert.equal(hooks[2].current(),false);
 assert.throws(stale,/NOT_OWNED/);
 await assert.rejects(surface.rebuild(),/CLOSED/);
});
test('a factory that resolves after shutdown is disposed without attachment',async()=>{
 let resolve,drops=0;
 const surface=createRenderSurface({createReader:()=>({close(){}}),create:()=>new Promise(r=>resolve=r),
   available:assert.fail,attach:assert.fail,detach:assert.fail,dispose:()=>drops++});
 const opening=surface.start();
 surface.close();resolve({});
 await assert.rejects(opening,{name:'AbortError'});
 assert.equal(drops,1);
});
test('one failed replacement may retry and raw loss cannot complete its first presentation',async()=>{
 let controls,creates=0,lost=true,settled=false,stale;
 const events=[];
 const surface=createRenderSurface({
  createReader:()=>({close(){},submit:(_,draw)=>draw({world:{}})}),
  create:(_,available)=>{
   if(++creates===2){stale=available;throw Error('transient GPU allocation');}
   return {isPresentationAvailable:()=>!lost};
  },
  available:v=>events.push(v),attach:r=>{controls=r;},detach(){},dispose(){},
 });
 await surface.start();
 const ready=surface.rebuild().then(()=>{settled=true;});
 await turn();
 stale(false);
 assert.equal(creates,3);
 assert.deepEqual(events,[false,true]);
 assert.equal(controls.isPresentationAvailable(),false);
 surface.submit(true,()=>({status:'completed'}));await turn();
 assert.equal(settled,false);
 lost=false;surface.submit(true,()=>({status:'completed'}));await ready;
 surface.close();
});

test('permanent replacement failure is bounded and revoked callbacks cannot resume play',async()=>{
 let attempts=0,retired;
 const changes=[];
 const s=createRenderSurface({createReader:()=>({close(){}}),create:(_,notify)=>{
  if(++attempts===1)return {};
  retired=notify;throw Error('permanent GPU failure');
 },attach(){},detach(){},dispose(){},available:b=>changes.push(b)});
 await s.start();await assert.rejects(s.rebuild(),/permanent GPU failure/);
 retired(true);assert.equal(attempts,3);assert.deepEqual(changes,[false]);s.close();
});
async function standbyFixture(t) {
  t.mock.timers.enable({apis:['setTimeout']});
  const frames=new Map(),slots=[],events=[],shown=[],errors=[];
  let id=0;
  globalThis.requestAnimationFrame=fn=>{frames.set(++id,fn);return id;};
  globalThis.cancelAnimationFrame=key=>frames.delete(key);
  const host={
    visible:true,complete:false,
    allowed:()=>host.visible,
    open:()=>({removed:false,remove(){this.removed=true;}}),
    preview:()=>host.complete,show:c=>shown.push(c),
    failed:e=>errors.push(e.message),fatal:assert.fail,
  };
  const surface=createRenderSurface({
    createReader:()=>({close(){},submit:(_,draw)=>draw({world:{}})}),
    create:(_,notify,current,canvas,signal)=>{
      const item={notify,current,canvas,signal,draw:()=>({status:'completed'})};
      slots.push(item);
      return item;
    },
    attach(){},detach(){},dispose:item=>{item.disposed=true;},
    available:value=>events.push(value),recovery:host,
  });
  await surface.start();
  t.after(()=>{
    surface.close();
    delete globalThis.requestAnimationFrame;
    delete globalThis.cancelAnimationFrame;
  });
  slots[0].notify(false);
  const delay=async(ms=5000)=>{t.mock.timers.tick(ms);await turn();};
  const paint=()=>{
    assert.equal(frames.size,1);
    const [key,fn]=frames.entries().next().value;
    frames.delete(key);fn();
  };
  return {surface,host,slots,events,shown,errors,delay,paint,frames};
}

test('a slow original wins while the trial UI is incomplete',async t=>{
  const {slots,delay,paint,frames,shown,events}=await standbyFixture(t);
  await delay();
  paint();
  assert.equal(slots[1].current(),false);
  slots[0].notify(true);
  assert.equal(frames.size,0);
  assert.equal(slots[1].signal.aborted,true);
  assert.equal(slots[1].disposed,true);
  assert.equal(slots[1].canvas.removed,true);
  assert.equal(slots[0].current(),true);
  assert.deepEqual(shown,[]);
  assert.deepEqual(events,[false,true]);
});

test('backgrounding cancels preparation and a visible retry switches only after a complete preview',async t=>{
  const {surface,host,slots,delay,paint,shown,events}=await standbyFixture(t);
  await delay();
  host.visible=false;surface.checkRecovery();
  assert.equal(slots[1].canvas.removed,true);
  await delay(20000);
  assert.equal(slots.length,2);
  host.visible=true;surface.checkRecovery();
  await delay();
  paint();
  assert.deepEqual(shown,[]);
  assert.equal(slots[0].current(),true);
  host.complete=true;
  paint();
  assert.deepEqual(shown,[slots[2].canvas]);
  assert.equal(slots[2].current(),true);
  assert.equal(slots[0].disposed,true);
  slots[0].notify(true);slots[1].notify(false);
  assert.deepEqual(events,[false,true]);
  surface.close();
  assert.equal(slots[2].canvas.removed,true);
});

test('timeout disposes only the trial and does not retry until a new loss',async t=>{
  const {surface,slots,errors,delay,events}=await standbyFixture(t);
  await delay();
  await delay(12000);
  assert.deepEqual(errors,['WEBGL_STANDBY_TIMEOUT']);
  assert.equal(slots[1].canvas.removed,true);
  surface.checkRecovery();
  await delay();
  assert.equal(slots.length,2);
  slots[0].notify(true);
  assert.deepEqual(events,[false,true]);
  slots[0].notify(false);
  await delay();
  assert.equal(slots.length,3);
});

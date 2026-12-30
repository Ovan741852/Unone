import test from 'node:test';
import assert from 'node:assert/strict';
import {createAssetCatalog} from './asset-encoding.js';
import {createImageAssetBroker,IMAGE_TASK_CONCURRENCY} from './image-broker.js';

const tick=()=>new Promise(resolve=>setImmediate(resolve));
const deferred=()=>{let resolve,reject;const promise=new Promise((a,b)=>{resolve=a;reject=b;});return{promise,resolve,reject};};
const image=(id,width=2,height=2)=>({id,width,height,closed:0,close(){this.closed++;}});
const spec=id=>({id,kind:'texture2d',source:id+'.png'});
function fixture(ids=['a','b','c'],options={}){
 const catalog=createAssetCatalog({assets:ids.map(spec)}),images=new Map(),loads=[],inspections=[];
 const broker=createImageAssetBroker(catalog,{resolveAssetUrl:asset=>asset.source,loadImage:async(url,{asset})=>{loads.push(asset.id);const value=image(asset.id);images.set(asset.id,value);return value;},inspectImage:async(url,{asset})=>{inspections.push(asset.id);return{format:'png',width:2,height:2};},...options});
 return{broker,images,loads,inspections};
}
const scene=ids=>({entities:ids.map(asset=>({sprite:{asset,visible:false}}))});

test('visible queue timing measures only continuous renderer demand while a decode slot is unavailable',async t=>{
 let clock=0; t.mock.method(performance,'now',()=>clock);
 const ids=['running','shared','background'],block=deferred();
 const preloadPlan={version:1,groups:{warm:ids},startup:[],budget:{max_bytes:128,max_entries:3},
   dimensions:Object.fromEntries(ids.map(id=>[id,{format:'png',width:2,height:2}]))};
 const {broker}=fixture([...ids,'cancel'],{maxConcurrentTasks:1,preloadPlan,loadImage:async(_url,{asset})=>{
   if(asset.id==='running')await block.promise;
   return image(asset.id);
 }});
 t.after(()=>broker.dispose());
 const warming=broker.groups.preload('warm'); await tick();
 clock=10; const alreadyRunning=broker.acquire('running'),first=broker.acquire('shared');
 clock=16; const second=broker.acquire('shared');
 clock=19; first.release();
 clock=24; second.release(); // Two overlapping leases held the image for 14 ms.
 clock=30; const cancelled=broker.acquire('cancel');
 clock=32; cancelled.release(); await assert.rejects(cancelled.promise);
 clock=90; const last=broker.acquire('shared');
 clock=98; block.resolve(); await warming; // The second visible interval lasted 8 ms.
 const report=broker.report({includeTimings:true}).loading_metrics;
 assert.equal(report.visible_queue_supported,true);
 const waits=Object.fromEntries(report.recent.map(r=>[r.id,r.visible_queue_ms]));
 assert.deepEqual(waits,{cancel:2,running:null,shared:14,background:null});
 assert.equal(report.recent.find(r=>r.id==='shared').queue_ms,98);
 last.release(); alreadyRunning.release();
});

test('visible leases promote queued group images while an older preload still gets a turn',async t=>{
 const ids=['active','old','withdrawn','visible-a','visible-b'];
 const plan={version:1,groups:{all:ids},startup:[],
   dimensions:Object.fromEntries(ids.map(id=>[id,{format:'png',width:2,height:2}])),
   budget:{max_bytes:1024,max_entries:ids.length}};
 const first=deferred(),order=[];
 const {broker}=fixture(ids,{maxConcurrentTasks:1,preloadPlan:plan,loadImage:async(_url,{asset})=>{
   order.push(asset.id);
   if(asset.id==='active') await first.promise;
   return image(asset.id);
 }});
 t.after(()=>broker.dispose());
 const background=broker.groups.preload('all');
 await tick();
 assert.deepEqual(order,['active']);
 const transient=broker.acquire('withdrawn');
 const visible=broker.acquire('visible-a'),alsoVisible=broker.acquire('visible-b');
 transient.release();
 first.resolve();
 await Promise.all([background,visible.promise,alsoVisible.promise]);
 assert.deepEqual(order,['active','visible-a','old','visible-b','withdrawn']);
 assert.equal(broker.groups.status('all').ready,ids.length);
 assert.equal(broker.report().loads,ids.length);
 visible.release();alsoVisible.release();
});

test('requires private catalog, declared image assets, supported encoding and integer budgets',()=>{
 assert.throws(()=>createImageAssetBroker({assets:[]},{resolveAssetUrl:()=>''}),/ASSET_CATALOG_REQUIRED/);
 const catalog=createAssetCatalog({assets:[spec('a'),{id:'sound',kind:'audio',source:'a.wav'},{...spec('wrong'),encoding:{decoder:'image',format:'bmp',mime:'image/bmp'}}]});
 for(const options of [{sceneMaxBytes:-1},{unusedMaxBytes:NaN},{sceneMaxEntries:1.5},{unusedMaxEntries:Infinity}])assert.throws(()=>createImageAssetBroker(catalog,{resolveAssetUrl:()=>'',...options}),/IMAGE_ASSET_BUDGET/);
 const broker=createImageAssetBroker(catalog,{resolveAssetUrl:()=>''});
 assert.throws(()=>broker.acquire('missing'),/IMAGE_ASSET_MISSING/);assert.throws(()=>broker.acquire('sound'),/IMAGE_ASSET_KIND/);assert.throws(()=>broker.acquire('wrong'),/HOST_ASSET_ENCODING_UNSUPPORTED/);broker.dispose();assert.throws(()=>broker.acquire('a'),/BROKER_DISPOSED/);
});

test('singleflight ready acquisition is synchronous and only the final owner releases pixels',async()=>{
 const f=fixture(['a'],{unusedMaxBytes:0,unusedMaxEntries:0}),a=f.broker.acquire('a'),b=f.broker.acquire('a');
 assert.equal(a.state,'loading');const decoded=await a.promise;assert.equal(await b.promise,decoded);assert.equal(f.loads.length,1);
 const cursor=f.broker.acquire('a');assert.equal(cursor.state,'ready');assert.equal(cursor.image,decoded);assert.equal(cursor.error,null);assert.equal(f.broker.report().active_entries,1);
 a.release();a.release();assert.equal(a.image,null);assert.equal(a.state,'error');assert.match(a.error.message,/LEASE_RELEASED/);assert.equal(decoded.closed,0);b.release();assert.equal(decoded.closed,0);cursor.release();assert.equal(decoded.closed,1);assert.equal(f.broker.report().resident_entries,0);f.broker.dispose();assert.equal(decoded.closed,1);
});

test('unused decoded images use an aggregate LRU bound while active images remain pinned',async()=>{
 const f=fixture(['a','b','c'],{sceneMaxBytes:0,sceneMaxEntries:0,unusedMaxBytes:16,unusedMaxEntries:1});
 const a=f.broker.acquire('a');await a.promise;a.release();const b=f.broker.acquire('b');await b.promise;b.release();assert.equal(f.images.get('a').closed,1);assert.equal(f.images.get('b').closed,0);
 const c=f.broker.acquire('c');await c.promise;assert.equal(f.broker.report().unused_bytes_estimate,16);assert.equal(f.broker.report().active_bytes_estimate,16);assert.equal(f.broker.report().pressure_bytes,16);assert.equal(f.images.get('c').closed,0);c.release();assert.equal(f.images.get('b').closed,1);assert.equal(f.broker.report().unused_entries,1);f.broker.dispose();assert.equal(f.images.get('c').closed,1);
});

test('an oversized retired image is rejected before it can flush useful small unused images',async()=>{
 const images=new Map(),f=fixture(['a','b','large'],{unusedMaxBytes:32,unusedMaxEntries:2,loadImage:async(url,{asset})=>{const value=image(asset.id,asset.id==='large'?4:2,asset.id==='large'?4:2);images.set(asset.id,value);return value;}});
 for(const id of ['a','b']){const lease=f.broker.acquire(id);await lease.promise;lease.release();}
 const large=f.broker.acquire('large');await large.promise;assert.equal(images.get('large').closed,0);assert.equal(images.get('a').closed,0);assert.equal(images.get('b').closed,0);large.release();assert.equal(images.get('large').closed,1);assert.equal(images.get('a').closed,0);assert.equal(images.get('b').closed,0);assert.equal(f.broker.report().unused_entries,2);assert.equal(f.broker.report().unused_bytes_estimate,32);const reused=f.broker.acquire('a');assert.equal(reused.state,'ready');reused.release();f.broker.dispose();
});

test('hidden scene sprites are unique dependencies, with no unrelated manifest scan',async()=>{
 const f=fixture(['a','b','unrelated'],{unusedMaxBytes:0,unusedMaxEntries:0});
 const result=await f.broker.prepareScene(scene(['a','b','a']));assert.equal(result.partial,false);assert.equal(result.declared_entries,2);assert.equal(result.ready_entries,2);assert.equal(result.reserved_bytes,32);assert.deepEqual(f.inspections.sort(),['a','b']);assert.deepEqual(f.loads.sort(),['a','b']);assert(Object.isFrozen(result));assert(Object.isFrozen(result.errors));
 const lease=f.broker.acquire('b');assert.equal(lease.state,'ready');assert.equal(lease.image,f.images.get('b'));lease.release();assert.equal(f.images.get('b').closed,0);assert.equal(f.broker.report().scene_entries,2);assert.equal(f.broker.report().unused_entries,0);
 for(let n=0;n<2000;n++)f.broker.report();assert.equal(f.images.get('a').closed,0);await f.broker.prepareScene({entities:{id:{sprite:{asset:'b',visible:false}}}});assert.equal(f.images.get('a').closed,1);assert.equal(f.images.get('b').closed,0);assert.equal(f.loads.filter(x=>x==='b').length,1);f.broker.dispose();assert.equal(f.images.get('b').closed,1);
});

test('budget and unknown formats are explicit partial preparation, preserving lazy use',async()=>{
 const f=fixture(['a','b','c'],{sceneMaxBytes:16,sceneMaxEntries:2,inspectImage:async(url,{asset})=>asset.id==='a'?null:{format:'png',width:2,height:2}});
 const result=await f.broker.prepareScene(scene(['a','b','c']));assert.equal(result.partial,true);assert.equal(result.ready_entries,1);assert.deepEqual(result.unsupported,[{id:'a',reason:'unknown_bounded_dimensions_or_non_png'}]);assert.deepEqual(result.budget_skipped,[{id:'c',reason:'scene_entry_budget'}]);assert.deepEqual(f.loads,['b']);
 const lazy=f.broker.acquire('a');await lazy.promise;assert.equal(lazy.state,'ready');lazy.release();f.broker.dispose();
 const tooLarge=fixture(['a'],{sceneMaxBytes:15});const over=await tooLarge.broker.prepareScene(scene(['a']));assert.equal(over.ready_entries,0);assert.equal(over.partial,true);assert.deepEqual(tooLarge.loads,[]);assert.equal(over.budget_skipped[0].reason,'scene_byte_budget');tooLarge.broker.dispose();
});

test('decoded dimensions must match the reserved scene header, including an already ready image',async()=>{
 const f=fixture(['a'],{loadImage:async()=>image('a',3,3)});const result=await f.broker.prepareScene(scene(['a']));assert.equal(result.partial,true);assert.equal(result.ready_entries,0);assert.match(result.errors[0].message,/DIMENSIONS_CHANGED/);assert.equal(f.broker.report().resident_bytes_estimate,0);f.broker.dispose();
 const g=fixture(['a']);const lease=g.broker.acquire('a');await lease.promise;g.broker.dispose();assert.equal(lease.image.closed,0);lease.release();assert.equal(g.images.get('a').closed,1);
 const h=fixture(['a'],{inspectImage:async()=>({format:'png',width:3,height:3})});const active=h.broker.acquire('a');await active.promise;const mismatch=await h.broker.prepareScene(scene(['a']));assert.equal(mismatch.partial,true);assert.match(mismatch.errors[0].message,/DIMENSIONS_CHANGED/);assert.equal(active.state,'ready');assert.equal(active.image.closed,0);active.release();h.broker.dispose();
});

test('global preflight and decode work never exceeds the configured concurrent tasks',async()=>{
 const ids=Array.from({length:40},(_,i)=>'image-'+i);
 const run=async options=>{
  let active=0,maximum=0;const pending=[];
  const enter=async value=>{active++;maximum=Math.max(maximum,active);const wait=deferred();pending.push(wait);await wait.promise;active--;return value;};
  const f=fixture(ids,{inspectImage:()=>enter({format:'png',width:2,height:2}),loadImage:(url,{asset})=>enter(image(asset.id)),...options});
  const plan=f.broker.prepareScene(scene(ids));let finished=false;plan.finally(()=>{finished=true;});
  for(let i=0;i<400&&!finished;i++){await tick();for(const p of pending.splice(0))p.resolve();}
  assert.equal((await plan).ready_entries,ids.length);const limit=f.broker.report().limits.maxConcurrentTasks;f.broker.dispose();return {maximum,limit};
 };
 assert.deepEqual(await run({}),{maximum:IMAGE_TASK_CONCURRENCY,limit:IMAGE_TASK_CONCURRENCY});assert.equal(IMAGE_TASK_CONCURRENCY,32);
 assert.deepEqual(await run({maxConcurrentTasks:2}),{maximum:2,limit:2});
 assert.deepEqual(await run({maxConcurrentTasks:1}),{maximum:1,limit:1});
 for(const bad of [0,-1,1.5,65,'4',null])assert.throws(()=>fixture(['a'],{maxConcurrentTasks:bad}),/IMAGE_ASSET_BUDGET/,String(bad));
});

test('a released pending load is cancelled and late pixels cannot repopulate or close a new generation',async()=>{
 const first=deferred(),late=image('old');let count=0,signal;
 const f=fixture(['a'],{unusedMaxBytes:0,unusedMaxEntries:0,loadImage:(url,options)=>{count++;if(count===1){signal=options.signal;return first.promise;}return Promise.resolve(image('new'));}});
 const old=f.broker.acquire('a');await tick();old.release();assert.equal(signal.aborted,true);await assert.rejects(old.promise,/CANCELLED/);const current=f.broker.acquire('a');await current.promise;first.resolve(late);await tick();assert.equal(late.closed,1);assert.equal(current.state,'ready');assert.equal(current.image.id,'new');assert.equal(current.image.closed,0);current.release();f.broker.dispose();
});

test('dispose cancels loading work, fences late results and keeps existing active pixels until release',async()=>{
 const pending=deferred(),late=image('late');const f=fixture(['a'],{loadImage:()=>pending.promise});const a=f.broker.acquire('a');await tick();f.broker.dispose();await assert.rejects(a.promise,/CANCELLED/);pending.resolve(late);await tick();assert.equal(late.closed,1);a.release();assert.equal(late.closed,1);assert.equal(f.broker.report().resident_entries,0);
 const g=fixture(['a']);const held=g.broker.acquire('a');await held.promise;const value=held.image;g.broker.dispose();assert.equal(value.closed,0);assert.equal(held.image,value);held.release();assert.equal(value.closed,1);
});

test('queued cancellation immediately drops its task while unrelated active work is still pending',async()=>{
 const pending=new Map([['a',deferred()],['b',deferred()]]);const f=fixture(['a','b','c'],{loadImage:(url,{asset})=>pending.get(asset.id).promise,unusedMaxBytes:0,unusedMaxEntries:0,maxConcurrentTasks:2});
 const a=f.broker.acquire('a'),b=f.broker.acquire('b'),c=f.broker.acquire('c');await tick();assert.equal(f.broker.report().active_tasks,2);assert.equal(f.broker.report().queued_tasks,1);
 c.release();await assert.rejects(c.promise,/CANCELLED/);assert.equal(f.broker.report().queued_tasks,0);assert.equal(f.broker.report().resident_entries,2);
 a.release();b.release();await Promise.all([assert.rejects(a.promise,/CANCELLED/),assert.rejects(b.promise,/CANCELLED/)]);f.broker.dispose();pending.get('a').resolve(image('a'));pending.get('b').resolve(image('b'));await tick();assert.equal(f.broker.report().active_tasks,0);assert.equal(f.broker.report().queued_tasks,0);
});

test('a superseded scene preparation is cancelled and cannot replace the newer plan',async()=>{
 const header=deferred();const f=fixture(['a','b'],{inspectImage:(url,{asset})=>asset.id==='a'?header.promise:Promise.resolve({format:'png',width:2,height:2}),unusedMaxBytes:0,unusedMaxEntries:0});
 const old=f.broker.prepareScene(scene(['a']));await tick();const current=await f.broker.prepareScene(scene(['b']));assert.equal(current.partial,false);assert.equal((await old).cancelled,true);header.resolve({format:'png',width:2,height:2});await tick();assert.equal(f.broker.report().preparation,current);assert.equal(f.broker.report().scene_entries,1);assert.deepEqual(f.loads,['b']);f.broker.dispose();
});

test('image identity ownership is shared safely even when an injected decoder reuses an object',async()=>{
 const shared=image('shared');const f=fixture(['a','b'],{loadImage:async()=>shared,unusedMaxBytes:0,unusedMaxEntries:0});const a=f.broker.acquire('a'),b=f.broker.acquire('b');await Promise.all([a.promise,b.promise]);a.release();assert.equal(shared.closed,0);b.release();assert.equal(shared.closed,1);f.broker.dispose();
});

test('loading errors are observable and do not create unhandled speculative rejections',async()=>{
 const f=fixture(['a'],{loadImage:async()=>{throw Error('decode-broken');}});const report=await f.broker.prepareScene(scene(['a']));assert.equal(report.partial,true);assert.match(report.errors[0].message,/decode-broken/);assert.equal(report.reserved_bytes,0);assert.equal(report.admitted_entries,0);assert.equal(f.broker.report().resident_entries,0);const lease=f.broker.acquire('a');await assert.rejects(lease.promise,/decode-broken/);assert.equal(lease.state,'error');assert.match(lease.error.message,/decode-broken/);lease.release();assert.equal(f.broker.report().resident_entries,0);f.broker.dispose();
});

test('a failed speculative decode does not poison the next required acquisition',async()=>{
 let attempts=0;const decoded=image('retry');const f=fixture(['a'],{loadImage:async()=>{if(++attempts===1)throw Error('transient');return decoded;}});
 const report=await f.broker.prepareScene(scene(['a']));assert.equal(report.partial,true);assert.equal(report.errors.length,1);assert.equal(report.reserved_bytes,0);assert.equal(f.broker.report().scene_entries,0);assert.equal(f.broker.report().resident_entries,0);
 const actual=f.broker.acquire('a');assert.equal(await actual.promise,decoded);assert.equal(actual.state,'ready');assert.equal(attempts,2);actual.release();f.broker.dispose();assert.equal(decoded.closed,1);
});

function pngHeader(width=2,height=2){const bytes=new Uint8Array(24),view=new DataView(bytes.buffer);bytes.set([137,80,78,71,13,10,26,10]);view.setUint32(8,13);view.setUint32(12,0x49484452);view.setUint32(16,width);view.setUint32(20,height);return bytes;}
test('default PNG preflight drains ignored-Range response, retains its header and awaits HTMLImage decode',async()=>{
 const priorImage=globalThis.Image,priorFetch=globalThis.fetch,decode=deferred();let cancelled=0,decodeCalls=0,request,reads=0,released=0;
 class FakeImage{naturalWidth=2;naturalHeight=2;removeAttribute(){};set src(value){this.value=value;queueMicrotask(()=>this.onload?.());}decode(){decodeCalls++;return decode.promise;}}
 const chunks=[pngHeader().subarray(0,9),pngHeader().subarray(9),...Array.from({length:32},()=>new Uint8Array(65536).fill(255))];
 globalThis.Image=FakeImage;globalThis.fetch=async(url,options)=>{request={url,options};return {ok:true,status:200,body:{getReader(){let index=0;return{async read(){reads++;return index<chunks.length?{done:false,value:chunks[index++]}:{done:true};},async cancel(){cancelled++;},releaseLock(){released++;}};}}};};
 let broker;
 try{broker=createImageAssetBroker(createAssetCatalog({assets:[spec('a')]}),{resolveAssetUrl:asset=>asset.source});const preparing=broker.prepareScene(scene(['a']));await tick();assert.equal(request.options.headers.Range,'bytes=0-23');assert.equal(reads,chunks.length+1);assert.equal(cancelled,0);assert.equal(released,1);assert.equal(decodeCalls,1);const lease=broker.acquire('a');assert.equal(lease.state,'loading');decode.resolve();const result=await preparing;assert.equal(result.ready_entries,1);assert.equal(result.reserved_bytes,16,'The 2MiB body must not overwrite or expand the retained24B PNG header');assert.equal(lease.state,'ready');assert(lease.image instanceof FakeImage);assert.equal(lease.image.onload,null);assert.equal(lease.image.onerror,null);lease.release();}
 finally{broker?.dispose();globalThis.Image=priorImage;globalThis.fetch=priorFetch;}
});

test('failed header reads propagate the error and cancel/release the reader instead of claiming success',async()=>{
 const priorFetch=globalThis.fetch;let cancelled=0,released=0,reads=0;globalThis.fetch=async()=>({ok:true,body:{getReader:()=>({async read(){if(++reads===1)return{done:false,value:pngHeader()};throw Error('network-stream-failed');},async cancel(){cancelled++;},releaseLock(){released++;}})}});
 let broker;
 try{broker=createImageAssetBroker(createAssetCatalog({assets:[spec('a')]}),{resolveAssetUrl:a=>a.source,loadImage:async()=>{throw Error('Must not decode a failed header response');}});const result=await broker.prepareScene(scene(['a']));assert.equal(result.partial,true);assert.match(result.errors[0].message,/network-stream-failed/);assert.equal(result.ready_entries,0);assert.equal(cancelled,1);assert.equal(released,1);}
 finally{broker?.dispose();globalThis.fetch=priorFetch;}
});

test('default loader abort clears image handlers/source and unknown headers do not decode',async()=>{
 const priorImage=globalThis.Image,priorFetch=globalThis.fetch,instances=[];
 class FakeImage{removed=0;constructor(){instances.push(this);}set src(value){this.value=value;}removeAttribute(name){assert.equal(name,'src');this.removed++;}}
 globalThis.Image=FakeImage;globalThis.fetch=async()=>new Response(new Uint8Array([1,2,3]));let broker;
 try{broker=createImageAssetBroker(createAssetCatalog({assets:[spec('a')]}),{resolveAssetUrl:asset=>asset.source});assert.equal((await broker.prepareScene(scene(['a']))).unsupported.length,1);assert.equal(instances.length,0);const lease=broker.acquire('a');await tick();broker.dispose();await assert.rejects(lease.promise,/CANCELLED/);assert.equal(instances[0].onload,null);assert.equal(instances[0].onerror,null);assert.equal(instances[0].removed,1);lease.release();}
 finally{broker?.dispose();globalThis.Image=priorImage;globalThis.fetch=priorFetch;}
});
test('image particle textures in the scene load after READY, in the background, unless a startup group names them',async()=>{
 const gate=deferred(),loads=[];
 const preloadPlan={version:1,groups:{title:['star']},startup:['title'],budget:{max_bytes:1024,max_entries:16},
   dimensions:Object.fromEntries(['a','heart','spark','star'].map(id=>[id,{format:'png',width:2,height:2}]))};
 const f=fixture(['a','heart','spark','star'],{preloadPlan,loadImage:async(_url,{asset})=>{loads.push(asset.id);if(asset.id!=='a'&&asset.id!=='star')await gate.promise;return image(asset.id);}});
 const scene={entities:{id:{sprite:{asset:'a'}}},particle_effects:{heal:{emitters:[{id:'hearts',texture:'heart'},{id:'ring'}]},
   gift:{emitters:[{id:'s',texture:'spark'},{id:'h',texture:'heart'},{id:'t',texture:'star'}]}}};
 // READY waits for the startup group and the sprite only; the particle images are still decoding.
 const result=await f.broker.prepareScene(scene);
 assert.equal(result.partial,false);assert.equal(result.declared_entries,2);assert.equal(result.ready_entries,2);
 assert.equal(result.deferred_entries,2);assert.equal(result.required_ready_entries,1);assert.equal(result.scene_declared_entries,4);
 assert.deepEqual(f.broker.report().deferred_preparation,{declared_entries:2,admitted_entries:0,ready_entries:0,reserved_bytes:0,partial:false,unsupported:[],budget_skipped:[],errors:[],cancelled:false,settled:false});
 assert.equal(f.broker.acquire('heart').state,'loading');
 gate.resolve();
 const later=await f.broker.deferredScene();
 assert.equal(later.settled,true);assert.equal(later.ready_entries,2);assert.equal(later.partial,false);assert.equal(later.reserved_bytes,32);
 assert.equal(f.broker.report().deferred_preparation,later);
 assert.deepEqual(loads.sort(),['a','heart','spark','star']);
 // Particle images are scene leases, held like the scene's sprites.
 assert.equal(f.broker.report().scene_entries,4);
 f.broker.dispose();
});

test('a new scene preparation cancels the background admission of the last one and keeps what both declare',async()=>{
 const gate=deferred();
 const preloadPlan={version:1,groups:{},startup:[],budget:{max_bytes:1024,max_entries:16},
   dimensions:Object.fromEntries(['a','heart','spark'].map(id=>[id,{format:'png',width:2,height:2}]))};
 const f=fixture(['a','heart','spark'],{maxConcurrentTasks:1,preloadPlan,loadImage:async(_url,{asset})=>{if(asset.id==='heart')await gate.promise;return image(asset.id);}});
 const first={entities:[{sprite:{asset:'a'}}],particle_effects:{fx:{emitters:[{id:'h',texture:'heart'},{id:'s',texture:'spark'}]}}};
 await f.broker.prepareScene(first);const old=f.broker.deferredScene();
 await f.broker.prepareScene({entities:[{sprite:{asset:'a'}}],particle_effects:{fx:{emitters:[{id:'s',texture:'spark'}]}}});
 gate.resolve();
 assert.equal((await old).cancelled,true);
 const current=await f.broker.deferredScene();
 assert.equal(current.cancelled,false);assert.equal(current.ready_entries,1);assert.equal(f.broker.report().scene_entries,2);
 f.broker.dispose();
});

import test from 'node:test';
import assert from 'node:assert/strict';
import {parseTextureCache,createTextureCachePolicy,textureBytes} from './texture-cache-policy.js';
const limits={max_idle_bytes:32};
function fixture(policy=limits){
  const records=new Map(),released=[];
  const cache=createTextureCachePolicy(records,policy,{dispose:t=>{if(t)released.push(t.id)}});
  function add(id,bytes=16,persistent=false){const entry={state:'ready',texture:{id,image:{width:bytes/4,height:1},generateMipmaps:false}};
    records.set(id,entry);cache.touch(id,entry,{persistent});return entry;}
  return {cache,records,released,add};
}
test('one optional setting, and the old ones are refused with the reason',()=>{
  assert.equal(parseTextureCache(undefined),null);assert.deepEqual(parseTextureCache(limits),limits);assert.deepEqual(parseTextureCache({max_idle_bytes:0}),{max_idle_bytes:0});
  for(const value of [null,[],{},{max_idle_bytes:-1},{max_idle_bytes:1.5},{max_idle_bytes:2**31},{...limits,game:'wuxia'}])assert.throws(()=>parseTextureCache(value),/TEXTURE_CACHE_INVALID/);
  assert.throws(()=>parseTextureCache({max_bytes:1,max_entries:1,idle_frames:1}),/max_bytes, max_entries, idle_frames: the one setting is max_idle_bytes.*Images on screen never count/);
});
test('what is on screen never counts: a heavy scene keeps its images and what it keeps off screen',()=>{
  const f=fixture();f.cache.begin();f.add('a');f.add('b');f.cache.begin();for(const id of ['c','d','e','f'])f.add(id,64);f.cache.sweep();
  assert.equal(f.records.size,6);assert.deepEqual(f.released,[]);
  const m=f.cache.metrics();assert.equal(m.pinned_bytes_estimate,256);assert.equal(m.idle_bytes_estimate,32);assert.equal(m.evicted,0);
});
test('images off screen go oldest first once they take more than the limit, and not before, however long they wait',()=>{
  const f=fixture();f.cache.begin();f.add('a');f.add('b');for(let i=0;i<100000;i++)f.cache.begin();f.cache.sweep();assert.deepEqual(f.released,[]);
  f.add('c');f.cache.sweep();assert.deepEqual(f.released,[]);f.cache.begin();f.cache.sweep();
  assert.deepEqual([...f.records.keys()],['b','c']);assert.deepEqual(f.released,['a']);
});
test('a limit of zero keeps only what is on screen',()=>{
  const f=fixture({max_idle_bytes:0});f.cache.begin();f.add('a');f.cache.sweep();assert.deepEqual(f.released,[]);f.cache.begin();f.cache.sweep();assert.deepEqual(f.released,['a']);
});
test('an image dropped and needed again soon is counted, one that returns much later is not',()=>{
  const f=fixture({max_idle_bytes:16});const metrics=()=>{const m=f.cache.metrics();return [m.evicted,m.reloaded,m.reloaded_bytes_estimate]};
  const show=id=>{f.cache.begin();f.add(id);f.cache.sweep();};
  show('a');show('b');show('c');assert.deepEqual(metrics(),[1,0,0]);show('a');assert.deepEqual(metrics(),[2,1,16]);
  for(let i=0;i<601;i++)f.cache.begin();show('b');assert.deepEqual(metrics(),[3,1,16]);
});
test('a load that nothing shows any more finishes and becomes idle; its record is dropped like any other',()=>{
  const f=fixture({max_idle_bytes:0});f.cache.begin();const pending={state:'loading',texture:null};f.records.set('pending',pending);f.cache.touch('pending',pending);
  f.cache.begin();f.cache.sweep();assert(f.records.has('pending'));pending.state='ready';pending.texture={id:'pending',image:{width:4,height:1}};
  f.cache.sweep();assert(pending.discarded);assert(!f.records.has('pending'));assert.deepEqual(f.released,['pending']);
});
test('a failed load is let go once nothing has shown it for a while, so that its next use tries again',()=>{
  const f=fixture();f.cache.begin();const broken={state:'error',texture:null};f.records.set('broken',broken);f.cache.touch('broken',broken);
  for(let i=0;i<599;i++){f.cache.begin();f.cache.sweep();}assert(f.records.has('broken'));f.cache.touch('broken',broken);
  for(let i=0;i<599;i++){f.cache.begin();f.cache.sweep();}assert(f.records.has('broken'));
  f.cache.begin();f.cache.sweep();assert(!f.records.has('broken'));assert(broken.discarded);
});
test('omitted policy has an explicit bounded default',()=>{
  const cache=createTextureCachePolicy(new Map(),undefined);assert.equal(cache.metrics().policy_source,'default');assert.deepEqual(cache.metrics().policy,{max_idle_bytes:67108864});
});
test('legacy and pool owners share one limit, with live owners protected',()=>{
 const f=fixture({max_idle_bytes:16}),retired=[];f.cache.begin();f.add('legacy');
 const active=owner(f.cache,'active',16,retired),idle=owner(f.cache,'idle',16,retired);f.cache.pinOwner(idle,false);
 f.cache.sweep();assert.deepEqual(retired,[]);f.cache.begin();f.cache.sweep();assert.deepEqual(retired,['idle']);assert(f.records.has('legacy'));
 f.cache.pinOwner(active,false);f.cache.sweep();assert.deepEqual(f.released,['legacy']);assert.deepEqual(retired,['idle']);assert.equal(f.cache.metrics().entries,1);f.cache.untrackOwner(active);
});
test('retirement callbacks removing another idle record do not strand the remaining victims',()=>{
 const cache=createTextureCachePolicy(new Map(),{max_idle_bytes:64}),a={},b={},c={},retired=[];
 cache.trackOwner(a,{bytes:()=>16,loading:()=>false,retire(){retired.push('a');cache.untrackOwner(b);}});cache.pinOwner(a,false);
 cache.trackOwner(b,{bytes:()=>16,loading:()=>false,retire(){retired.push('b');}});cache.pinOwner(b,false);
 cache.trackOwner(c,{bytes:()=>16,loading:()=>false,retire(){retired.push('c');}});cache.pinOwner(c,false);
 cache.reclaim(()=>cache.metrics().entries===0);assert.deepEqual(retired,['a','c']);assert.equal(cache.metrics().entries,0);
});
test('a large sweep reads owner byte estimates a linear number of times',()=>{
 const cache=createTextureCachePolicy(new Map(),{max_idle_bytes:0});let reads=0,retired=0;const count=1024;
 for(let i=0;i<count;i++){const key={};cache.trackOwner(key,{bytes(){reads++;return 16;},loading:()=>false,retire(){retired++;}});cache.pinOwner(key,false);}
 cache.sweep();assert.equal(retired,count);assert(reads<=count*2,`One sum plus one estimate per victim, received ${reads}`);assert.equal(cache.metrics().entries,0);
});
test('a sweep sums again after a callback that adds or removes owners, instead of trusting its running total',()=>{
 for(const register of [false,true]){
  const cache=createTextureCachePolicy(new Map(),{max_idle_bytes:16}),a={},b={},c={},extra={},retired=[];
  cache.trackOwner(a,{bytes:()=>16,loading:()=>false,retire(){retired.push('a');if(register){cache.trackOwner(extra,{bytes:()=>16,loading:()=>false,retire(){retired.push('extra');}});cache.pinOwner(extra,false);}else cache.untrackOwner(b);}});cache.pinOwner(a,false);
  cache.trackOwner(b,{bytes:()=>16,loading:()=>false,retire(){retired.push('b');}});cache.pinOwner(b,false);
  cache.trackOwner(c,{bytes:()=>16,loading:()=>false,retire(){retired.push('c');}});cache.pinOwner(c,false);
  cache.sweep();assert.deepEqual(retired,register?['a','b','c']:['a']);assert.equal(cache.metrics().entries,1);assert.equal(cache.metrics().idle_bytes_estimate,16);
 }
});
test('persistent mesh/terrain dependencies remain protected',()=>{
  const f=fixture();f.cache.begin();f.add('mesh',64,true);f.cache.begin();f.add('sprite');f.cache.sweep();
  assert(f.records.has('mesh'));assert(f.records.has('sprite'));assert.equal(f.released.length,0);
});
test('clear is idempotent and invalidates pending references',()=>{
  const f=fixture();f.cache.begin();const a=f.add('a');f.cache.clear();f.cache.clear();
  assert(a.discarded);assert.equal(a.texture,null);assert.deepEqual(f.released,['a']);
});
test('texture accounting includes mip estimate, without claiming driver bytes',()=>{
  assert.equal(textureBytes({image:{width:3,height:3},generateMipmaps:true}),48);
  assert.equal(textureBytes(null),0);
});
test('decoded lease is released once even when local GPU disposal throws',()=>{
 let released=0;const failure=Error('GPU dispose'),entry={state:'ready',texture:{dispose(){throw failure;}},imageLease:{release(){released++;}}},records=new Map([['shared',entry]]),cache=createTextureCachePolicy(records,undefined);
 assert.throws(()=>cache.clear(),error=>error===failure);assert.equal(released,1);assert.equal(entry.texture,null);assert.equal(entry.imageLease,null);assert.equal(records.size,0);cache.clear();assert.equal(released,1);
});

function owner(cache,id,bytes,retired,{domain='pool',loading=false}={}){
 const key={id,domain};cache.trackOwner(key,{bytes:()=>bytes,loading:()=>loading,retire:()=>retired.push(id)});return key;
}
test('domain reclamation skips unrelated idle owners and untrack never retires physical ownership',()=>{
 const f=fixture(),retired=[];f.cache.begin();f.add('legacy');f.cache.begin();
 const pooled=owner(f.cache,'pooled',16,retired);f.cache.pinOwner(pooled,false);
 assert.equal(f.cache.reclaim(()=>retired.length===1,{eligible:key=>key?.domain==='pool'}),1);
 assert.deepEqual(retired,['pooled']);assert(f.records.has('legacy'));assert.deepEqual(f.released,[]);
 const borrowed=owner(f.cache,'borrowed',16,retired);assert(f.cache.untrackOwner(borrowed));assert(!f.cache.untrackOwner(borrowed));assert.deepEqual(retired,['pooled']);
});
test('clear attempts all physical owner retirements after removing their controller records',()=>{
 const cache=createTextureCachePolicy(new Map()),calls=[];const a={},b={};
 cache.trackOwner(a,{bytes:()=>16,loading:()=>false,retire(){calls.push(['a',cache.metrics().entries]);throw Error('FIRST_RETIRE_FAILED');}});
 cache.trackOwner(b,{bytes:()=>16,loading:()=>false,retire(){calls.push(['b',cache.metrics().entries]);}});
 assert.throws(()=>cache.clear(),/FIRST_RETIRE_FAILED/);assert.deepEqual(calls,[['a',0],['b',0]]);assert.equal(cache.metrics().entries,0);cache.clear();assert.equal(calls.length,2);
});


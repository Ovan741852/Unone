import test from 'node:test';
import assert from 'node:assert/strict';
import {createContentPacks} from './content-packs.mjs';
import {createImageFiles} from './image-files.mjs';
import {createLoadAllFirst} from './load-all-first.mjs';
import {fetchProjectData} from './load-project.js';

const baseURI='https://test.invalid/releases/123/',url=path=>baseURI+'content/'+path;
const start={path:'packs/start.bin',bytes:7,files:[['a.bin',0,2],['b c.webp',2,3],['d.mp3',5,2]]};
const index={version:1,packs:[start]};
const settle=()=>new Promise(resolve=>setImmediate(resolve));
const read=async r=>[...new Uint8Array(await (await r).arrayBuffer())];
function fixture(options={},single=()=>new Response('single')){
 const calls=[];let wire;
 const stream=new Response(new ReadableStream({start(c){wire=c;}}));
 const packs=createContentPacks({baseURI,index,fetchImpl:(address,options)=>{
  const path=decodeURI(String(address).slice(url('').length));
  calls.push([path,options.priority]);return path.startsWith('packs/')?stream:single(path,options);
 },...options});
 return {packs,wire,calls,send:(...chunk)=>wire.enqueue(Uint8Array.from(chunk)),get:(name,options)=>packs.fetch(url(name),options)};
}
test('split chunks deliver the first file before the stream ends and release each slice once',async()=>{
 const {packs,wire,send,calls,get}=fixture();
 const first=get('a.bin'),last=get('d.mp3');
 send(1);send(2,3);
 assert.deepEqual(await read(first),[1,2]);
 send(4,5,6);await settle();
 assert.equal(packs.report().bytes_unclaimed,3);
 const b=await get('b%20c.webp');
 assert.equal(b.headers.get('Content-Type'),'image/webp');assert.equal(b.headers.get('Content-Length'),'3');
 assert.deepEqual(await read(b),[3,4,5]);assert.equal(packs.report().bytes_unclaimed,0);
 send(7);wire.close();
 const d=await last;assert.equal(d.headers.get('content-type'),'audio/mpeg');assert.deepEqual(await read(d),[6,7]);
 assert.deepEqual(calls,[[start.path,undefined]]);
 assert.equal(await (await get('a.bin')).text(),'single');
 assert.deepEqual(packs.report(),{packs_loaded:1,files_from_packs:3,files_alone:1,bytes_unclaimed:0});
});
test('the page request is consumed once across eager data, pictures and load_all_first',async()=>{
 const early={};
 early['content/'+start.path]=Promise.resolve(new Response(Uint8Array.of(1,2,3,4,5,6,7)));
 const {packs,calls}=fixture({early}),fetchImpl=packs.fetch;
 const images=createImageFiles({maxBytes:1024,urlFor:async id=>url(id),fetchImpl,createUrl:blob=>'blob:'+blob.size,revokeUrl(){}});
 const data=fetchProjectData({script_bytecode:{source:'a.bin'}},baseURI,null,fetchImpl);
 const all=createLoadAllFirst({pictures:['b c.webp'],loadPicture:id=>images.fetch(id),sounds:[{id:'d.mp3'}],soundUrl:a=>url(a.id),fetchImpl});
 assert.deepEqual([...(await data)[0].bytes],[1,2]);
 assert.deepEqual((await all.ready).failed,[]);
 assert.equal(await images.open('b c.webp',url('b c.webp')),'blob:3');
 assert.deepEqual([...new Uint8Array(await all.sound({id:'d.mp3'}))],[6,7]);
 assert.deepEqual(calls,[]);assert.deepEqual(early,{});images.stop();packs.stop();
});
for(const problem of ['short','broken','http'])test(problem+' pack falls back only for missing files, and leaves single-file failures to the caller',async()=>{
 const early=problem==='http'?{'content/packs/start.bin':Promise.resolve(new Response('error',{status:503}))}:{};
 let attempts=0;
 const {get,wire,send,calls}=fixture({early},path=>path==='d.mp3'&&!attempts++?new Response(null,{status:404}):new Response('single'));
 const a=get('a.bin'),d=get('d.mp3');
 if(problem!=='http'){
  send(1,2,3,4,5,6);assert.deepEqual(await read(a),[1,2]);
  if(problem==='short')wire.close();else wire.error(Error('offline'));
  assert.deepEqual(await read(get('b c.webp')),[3,4,5]);
 }else assert.equal(await (await a).text(),'single');
 assert.equal((await d).status,404);
 assert.equal(await (await get('d.mp3')).text(),'single');
 assert.deepEqual(calls.map(c=>c[0]),[problem==='http'?'a.bin':start.path,'d.mp3','d.mp3']);
});
test('aborting one waiter leaves its file and other downloads intact',async()=>{
 const {get,send,calls}=fixture(),controller=new AbortController();
 const a=get('a.bin',{signal:controller.signal}),d=get('d.mp3');
 controller.abort();await assert.rejects(a,{name:'AbortError'});
 send(1,2,3,4,5,6,7);
 assert.deepEqual(await read(d),[6,7]);assert.deepEqual(await read(get('a.bin')),[1,2]);assert.equal(calls.length,1);
});
test('a later pack yields to an immediate sound, then starts low for the rest',async()=>{
 const {get,send,packs,calls}=fixture({index:{version:1,packs:[{...start,later:true}]}});
 assert.equal(await (await get('d.mp3',{priority:'high'})).text(),'single');
 const a=get('a.bin',{priority:'low'}),b=get('b c.webp',{priority:'high'});
 send(1,2,3,4,5,6,7);
 assert.deepEqual(await read(a),[1,2]);assert.deepEqual(await read(b),[3,4,5]);
 assert.deepEqual(calls,[['d.mp3','high'],[start.path,'low']]);assert.equal(packs.report().bytes_unclaimed,0);
});
for(const winner of ['pack','file'])test('an urgent file races after three seconds, '+winner+' wins',async t=>{
 t.mock.timers.enable({apis:['setTimeout']});
 let finish;
 const {get,send,calls,packs}=fixture({},()=>new Promise(resolve=>{finish=()=>resolve(new Response('alone'));}));
 const low=get('a.bin',{priority:'low'});t.mock.timers.tick(5000);assert.equal(calls.length,1);
 const high=get('a.bin',{priority:'high'});packs.urgent(url('a.bin'));
 t.mock.timers.tick(2999);assert.equal(calls.length,1);
 t.mock.timers.tick(1);assert.deepEqual(calls,[[start.path,'low'],['a.bin','high']]);
 if(winner==='pack')send(65,66);else finish();
 for(const r of [low,high])assert.equal(await (await r).text(),winner==='pack'?'AB':'alone');
 if(winner==='pack')finish();else send(65,66);
 send(3,4,5,6,7);assert.deepEqual(await read(get('d.mp3')),[6,7]);
});
test('the oldest unclaimed pack goes first even when its last file has not been requested',async()=>{
 const other={path:'packs/2.bin',bytes:4,files:[['x',0,1],['y',1,3]]};
 const calls=[],packs=createContentPacks({baseURI,index:{version:1,packs:[start,other]},maxBytes:5,fetchImpl:async at=>{
  calls.push(String(at));return new Response(String(at).endsWith('start.bin')?'abcdefg':'wxyz');
 }});
 for(const path of ['a.bin','x']){await packs.fetch(url(path));await settle();}
 assert.equal(packs.report().bytes_unclaimed,3);
 assert.equal(await (await packs.fetch(url('y'))).text(),'xyz');
 assert.equal(await (await packs.fetch(url('d.mp3'))).text(),'wxyz');
 assert.deepEqual(calls,[url(start.path),url(other.path),url('d.mp3')]);
});
test('dispose cancels a stalled stream and rejects future requests',async()=>{
 const {packs,get,calls}=fixture();const pending=get('a.bin');await settle();packs.dispose();
 await assert.rejects(pending,{name:'AbortError'});await assert.rejects(get('x'),{name:'AbortError'});
 assert.equal(calls.length,1);assert.equal(packs.report().bytes_unclaimed,0);
});
test('a picture opening during ahead work promotes the same download, and a failed shortcut leaves the pack usable',async t=>{
 t.mock.timers.enable({apis:['setTimeout']});
 const {packs,send,calls}=fixture({},()=>new Response(null,{status:503}));
 const images=createImageFiles({order:['b c.webp'],maxBytes:1024,urlFor:async id=>url(id),fetchImpl:packs.fetch,urgent:packs.urgent,
  createUrl:blob=>'blob:'+blob.size,revokeUrl(){}});
 images.start();await settle();
 const picture=images.open('b c.webp',url('b c.webp'));
 t.mock.timers.tick(3000);await settle();
 assert.deepEqual(calls,[[start.path,'low'],['b c.webp','high']]);
 send(1,2,3,4,5,6,7);assert.equal(await picture,'blob:3');
 images.stop();packs.stop();
});
const quiet=t=>{for(let i=0;i<3;i++)t.mock.timers.tick(100);};
const pool={version:1,packs:[{...start,path:'packs/cars.bin',background:true,fetch:['cars']}]};
test('background files go alone before the hint, race while travelling and stay for every later request',async t=>{
 t.mock.timers.enable({apis:['setTimeout']});
 let busy=true;
 const {packs,send,calls,get}=fixture({index:pool,busy:()=>busy,maxBytes:0});
 assert.equal(await (await get('a.bin')).text(),'single');
 packs.fetchBundle('cars');packs.fetchBundle('cars');
 quiet(t);assert.equal(calls.length,1);
 busy=false;for(let i=0;i<2;i++)t.mock.timers.tick(100);
 busy=true;t.mock.timers.tick(100);busy=false;for(let i=0;i<2;i++)t.mock.timers.tick(100);
 assert.equal(calls.length,1,'a short pause is not a quiet line');t.mock.timers.tick(100);
 assert.deepEqual(calls.at(-1),['packs/cars.bin','low']);
 const waiting=get('a.bin');send(1,2);
 assert.deepEqual(await read(waiting),[1,2]);
 const fast=get('d.mp3',{priority:'high'});t.mock.timers.tick(3000);
 assert.equal(await (await fast).text(),'single');
 send(3,4,5,6,7);await settle();
 for(let i=0;i<2;i++){
  assert.deepEqual(await read(get('a.bin')),[1,2]);
  assert.deepEqual(await read(get('d.mp3')),[6,7]);
 }
 assert.equal(calls.length,3);
 const stats=packs.report();
 assert.equal(stats.bytes_unclaimed,0);assert.equal(stats.fetch.bytes,7);
 assert.equal(stats.fetch.max_bytes,64<<20);assert.equal(stats.fetch.parts[0].state,'ready');
 packs.stop();assert.equal(packs.report().fetch.bytes,0);
});
test('a broken download keeps complete members and retries only on a later hint',async t=>{
 t.mock.timers.enable({apis:['setTimeout']});
 const {packs,wire,send,get,calls}=fixture({index:pool});
 packs.fetchBundle('cars');quiet(t);
 const missing=get('d.mp3');send(1,2,3);await settle();wire.error(Error('offline'));
 assert.equal(await (await missing).text(),'single');
 assert.deepEqual(await read(get('a.bin')),[1,2]);
 assert.equal(await (await get('b c.webp')).text(),'single');
 assert.equal(packs.report().fetch.parts[0].state,'failed');
 assert.equal(packs.report().fetch.files,1);t.mock.timers.tick(1000);assert.equal(calls.length,3);
 packs.stop();
});
test('oldest complete files leave first, independently of ordinary pack space',async t=>{
 t.mock.timers.enable({apis:['setTimeout']});
 const {packs,send,get,calls}=fixture({index:pool,fetchKeepBytes:5});
 packs.fetchBundle('cars');quiet(t);send(1,2,3,4,5,6,7);await settle();
 assert.equal(packs.report().fetch.bytes,5);assert.equal(packs.report().fetch.parts[0].state,'evicted');
 assert.deepEqual(await read(get('b c.webp')),[3,4,5]);
 assert.equal(await (await get('a.bin')).text(),'single');assert.equal(calls.length,2);
 packs.stop();
});
test('a repeat hint after a short stream fills the gap without replacing the completed file',async t=>{
 t.mock.timers.enable({apis:['setTimeout']});
 let tries=0;
 const packs=createContentPacks({baseURI,index:pool,fetchImpl:async()=>new Response(++tries===1?'ab':'XXcdefg')});
 for(let i=0;i<2;i++){packs.fetchBundle('cars');quiet(t);await settle();}
 assert.equal(await (await packs.fetch(url('a.bin'))).text(),'ab');
 assert.equal(await (await packs.fetch(url('d.mp3'))).text(),'fg');
 assert.equal(tries,2);assert.equal(packs.report().fetch.bytes,7);packs.stop();
});
test('a save can hint an ordinary bundle, paused while hidden or offline, one part at a time',async t=>{
 t.mock.timers.enable({apis:['setTimeout']});
 const page={hidden:true},online={onLine:false};
 const old=Object.getOwnPropertyDescriptor(globalThis,'navigator');
 Object.defineProperty(globalThis,'navigator',{configurable:true,value:online});
 globalThis.document=page;
 t.after(()=>{delete globalThis.document;Object.defineProperty(globalThis,'navigator',old);});
 let finish;const calls=[];
 const index={version:1,packs:[{...start,bundle:'cars'},{path:'packs/2.bin',bundle:'cars',bytes:2,files:[['x',0,1],['y',1,1]]}]};
 const packs=createContentPacks({index,baseURI,fetchImpl:(at,o)=>{calls.push(o.priority);return new Promise(resolve=>{finish=body=>resolve(new Response(body));});}});
 t.after(packs.stop);
 packs.fetchBundle('cars');quiet(t);
 page.hidden=false;quiet(t);assert.equal(calls.length,0);
 online.onLine=true;quiet(t);assert.deepEqual(calls,['low']);
 quiet(t);assert.equal(calls.length,1);
 finish('abcdefg');await settle();quiet(t);finish('xy');await settle();
 for(let i=0;i<2;i++)assert.equal(await (await packs.fetch(url('x'))).text(),'x');
 assert.deepEqual(calls,['low','low']);assert.equal(packs.report().fetch.bytes,9);
});
test('asking for a file of a hinted scene bundle starts the bundle at once and keeps its files',async t=>{
 t.mock.timers.enable({apis:['setTimeout']});
 const {packs,send,get,calls,wire}=fixture({index:{version:1,packs:[{...start,bundle:'town'}]}});
 packs.fetchBundle('town');
 const first=get('a.bin');
 assert.deepEqual(calls,[[start.path,undefined]]);
 send(1,2,3,4,5,6,7);wire.close();assert.deepEqual(await read(first),[1,2]);await settle();
 // The same file twice: once as data to know that it is here, once as the picture.
 assert.deepEqual(await read(get('a.bin')),[1,2]);
 quiet(t);assert.equal(calls.length,1);packs.stop();
});
test('no index goes straight to fetch',async()=>{
 const {get,calls}=fixture({index:null});assert.equal(await (await get('a.bin',{priority:'high'})).text(),'single');
 assert.deepEqual(calls,[['a.bin','high']]);
});
test('the declared encoding also covers sounds without an audio extension',async()=>{
 const {get,send}=fixture({assets:[{kind:'audio',source:'a.bin',encoding:{mime:'audio/flac'}}]});
 const a=get('a.bin');send(1,2,3,4,5,6,7);
 assert.equal((await a).headers.get('content-type'),'audio/flac');
});

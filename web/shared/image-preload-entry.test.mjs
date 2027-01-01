import test from 'node:test';
import assert from 'node:assert/strict';
import * as images from './asset-encoding.js';
import * as broking from './image-broker.js';
import {startupCancelled} from './startup-presentation.mjs';
import {readImagePreloadPlan} from '../player/image-plan.mjs';
import {openPlayer} from '../player/fixtures/main-page.mjs';

const encoder=new TextEncoder(),MAX=1024*1024;
const ID='texture://shared',URL_TEXT='https://player.invalid/releases/'+'a'.repeat(64)+'/content/image-assets.json';
const plan=()=>({version:1,groups:{boot:[ID]},startup:['boot']});
const catalog=()=>images.createAssetCatalog({assets:[{id:ID,kind:'texture2d',source:'shared.png',encoding:{decoder:'image',format:'png',mime:'image/png'}}]});
const meta=content=>({content,getAttribute:name=>name==='content'?content:null});
function response(chunks,{status=200,failRead=null,onRead=()=>{}}={}){
  const counts={reads:0,cancels:0,releases:0,bodyCancels:0},queue=[...chunks];
  const reader={async read(){counts.reads++;onRead(counts.reads);if(failRead&&counts.reads===failRead.at)throw failRead.error;return queue.length?{done:false,value:queue.shift()}:{done:true};},async cancel(){counts.cancels++;},releaseLock(){counts.releases++;}};
  return {counts,value:{ok:status>=200&&status<300,status,headers:{get:()=>null},body:{getReader:()=>reader,async cancel(){counts.bodyCancels++;}}}};
}
function reader({metas=[meta('content/image-assets.json')],reply=response([encoder.encode(JSON.stringify(plan()))])}={}){
  const fetches=[],stopped=new AbortController();
  for(const [key,value] of Object.entries({window:{},document:{baseURI:'https://player.invalid/releases/'+'a'.repeat(64)+'/',
      querySelectorAll:selector=>selector.includes('unone-image-assets')?metas:selector.includes('unone-image-preload-version')?[meta('1')]:[]},
    fetch:async(url,options)=>{fetches.push({url:String(url),options});return reply.value;}}))Object.defineProperty(globalThis,key,{value,configurable:true,writable:true});
  return {fetches,stopped,read:()=>readImagePreloadPlan(catalog(),stopped.signal)};
}
/** The real player up to its runtime, which refuses to load; `preparation` is what the broker says of the scene. */
async function entry(t,{metas=[meta('content/image-assets.json')],reply=response([encoder.encode(JSON.stringify(plan()))]),preparation,...options}={}){
  const fetches=[];
  const page=await openPlayer({world:()=>({}),metas,project:{config:{name:'preload-entry',systems:{audio:false}}},assets:[{id:ID,kind:'texture2d',source:'shared.png'}],
    files:{'content/image-assets.json'(options){fetches.push(options);return typeof reply==='function'?reply(options):reply.value;}},
    answer:({kind})=>{if(kind==='load')throw Error('expected-core-boundary');},
    ...(preparation?{modules:{'../shared/image-broker.js':(own,page)=>({...own,createImageAssetBroker(){page.steps.push('broker');return {async prepareScene(){page.steps.push('prepare');return preparation;},startAheadEarly(){},dispose(){}};}})}}:{}),...options});
  t.after(page.dispose);
  return {page,fetches,error:page.body.dataset.playerError};
}

test('absent image-preload meta returns null without making a request',async()=>{
  const h=reader({metas:[]});assert.equal(await h.read(),null);assert.equal(h.fetches.length,0);
});

test('one exact meta streams, validates and freezes the complete plan before use',async()=>{
  const value={version:1,groups:{'啟動':[ID]},startup:['啟動']},bytes=encoder.encode(JSON.stringify(value));
  const split=bytes.findIndex(byte=>byte>=128)+1;
  const wire=response([bytes.subarray(0,split),bytes.subarray(split,split+1),bytes.subarray(split+1)]),h=reader({reply:wire});
  const result=await h.read();assert.deepEqual(result,images.validateImagePreloadPlan(value,catalog()));
  assert(Object.isFrozen(result)&&Object.isFrozen(result.groups)&&Object.isFrozen(result.groups['啟動']));
  assert.equal(h.fetches.length,1);assert.equal(h.fetches[0].url,URL_TEXT);assert.equal(h.fetches[0].options.signal,h.stopped.signal);
  assert.equal(wire.counts.reads,4);assert.equal(wire.counts.cancels,0);assert.equal(wire.counts.releases,1);
});

test('duplicate, missing and nonliteral preload meta fail before any request',async()=>{
  for(const metas of [[meta('content/image-assets.json'),meta('content/image-assets.json')],[meta(null)],[meta('')],
    [meta('/content/image-assets.json')],[meta('../image-assets.json')],[meta('content/image-assets.json?x=1')],[meta(' https://elsewhere.invalid/plan.json')]]){
    const h=reader({metas});await assert.rejects(h.read());assert.equal(h.fetches.length,0);
  }
});

test('malformed JSON, invalid UTF-8 and unknown plan data are not silently ignored',async()=>{
  for(const bytes of [encoder.encode('{'),new Uint8Array([0xc0,0x80]),
    encoder.encode(JSON.stringify({...plan(),unknown:true})),
    encoder.encode(JSON.stringify({version:1,groups:{boot:['texture://undeclared']},startup:['boot']}))]){
    const wire=response([bytes]),h=reader({reply:wire});await assert.rejects(h.read());
    assert.equal(wire.counts.releases,1);assert.equal(h.fetches.length,1);
  }
});

test('the raw one-MiB limit admits its exact boundary and cancels an oversized stream',async()=>{
  const prefix=encoder.encode(JSON.stringify(plan())),exact=new Uint8Array(MAX).fill(32);exact.set(prefix);
  const accepted=response([exact]),a=reader({reply:accepted});assert.equal((await a.read()).version,1);
  assert.equal(accepted.counts.cancels,0);assert.equal(accepted.counts.releases,1);
  const rejected=response([exact,new Uint8Array([32])]),b=reader({reply:rejected});await assert.rejects(b.read());
  assert.equal(rejected.counts.cancels,1);assert.equal(rejected.counts.releases,1);
});

test('fine-grained stream delivery does not create a retained typed-array copy per byte',async t=>{
  const allocations={owned:0,chunkCopies:0},raw=new Uint8Array(1024).fill(32);raw.set(encoder.encode(JSON.stringify(plan())));
  class Chunk extends Uint8Array {slice(...args){allocations.chunkCopies++;return super.slice(...args);}}
  const wire=response(Array.from(raw,byte=>new Chunk([byte]))),h=reader({reply:wire});
  t.mock.property(globalThis,'Uint8Array',new Proxy(Uint8Array,{construct(target,args){allocations.owned++;return Reflect.construct(target,args);}}));
  assert.equal((await h.read()).version,1);assert.equal(wire.counts.reads,raw.length+1);
  // This allows fixed or geometrically grown bounded storage. It rejects the
  // demonstrated per-chunk clone list without depending on a source string.
  assert(allocations.owned+allocations.chunkCopies<=32,'fragmentation must not manufacture one retained array allocation per chunk');
  assert.equal(wire.counts.cancels,0);assert.equal(wire.counts.releases,1);
});

test('HTTP failure and a failed body read remain failures and release acquired readers',async()=>{
  const unavailable=response([],{status:404}),http=reader({reply:unavailable});await assert.rejects(http.read());
  assert.equal(unavailable.counts.reads,0);
  const error=Error('preload-stream-failed'),wire=response([encoder.encode(JSON.stringify(plan()))],{failRead:{at:2,error}}),h=reader({reply:wire});
  await assert.rejects(h.read(),/preload-stream-failed/);assert.equal(wire.counts.cancels,1);assert.equal(wire.counts.releases,1);
});

test('actual start rejects malformed, unknown and oversized plans before broker or Core construction',async t=>{
  for(const bytes of [encoder.encode('{'),encoder.encode(JSON.stringify({version:1,groups:{boot:['texture://missing']},startup:['boot']})),new Uint8Array(MAX+1).fill(32)]){
    const {page,fetches,error}=await entry(t,{reply:response([bytes])});assert.match(error,/^IMAGE_/);
    assert.deepEqual(page.steps,['catalog','warm','worker']);assert.equal(fetches.length,1);
  }
});

test('actual start cancels a pending plan read without constructing broker or Core',async t=>{
  const wire=response([],{onRead(){globalThis.window.emit('pagehide',{persisted:false});},failRead:{at:1,error:startupCancelled()}});
  const {page,error}=await entry(t,{reply:wire});assert.equal(error,undefined,'a start that was given up is no failure');
  assert.deepEqual(page.steps,['catalog','warm','worker']);
  assert.equal(wire.counts.cancels,1);assert.equal(wire.counts.releases,1);
});

test('actual start rejects a partial or cancelled required startup group before Core construction',async t=>{
  for(const field of ['unsupported','budget_skipped','errors']){
    const preparation={cancelled:false,partial:true,required_entries:1,required_ready_entries:0,unsupported:[],budget_skipped:[],errors:[],[field]:[{id:ID,reason:'not-ready',message:'decode-failed'}]};
    const {page,error}=await entry(t,{preparation});assert.match(error,/IMAGE_PRELOAD_REQUIRED_NOT_READY/);
    assert.deepEqual(page.steps,['catalog','warm','worker','broker','prepare']);
  }
  const {page,error}=await entry(t,{preparation:{cancelled:true,required_entries:1,required_ready_entries:0}});
  assert.equal(error,undefined);assert.deepEqual(page.steps,['catalog','warm','worker','broker','prepare']);
});

test('scene-only partial preparation remains best effort and can reach Core creation',async t=>{
  for(const metas of [[],[meta('content/image-assets.json')]]){
    const empty={version:1,groups:{},startup:[]},reply=response([encoder.encode(JSON.stringify(empty))]);
    const {page,error}=await entry(t,{metas,reply,preparation:{cancelled:false,partial:true,required_entries:0,required_ready_entries:0,unsupported:[{id:ID}],budget_skipped:[],errors:[]}});
    assert.equal(error,'expected-core-boundary');
    assert.deepEqual(page.steps,['catalog','warm','worker','broker','prepare','core']);
  }
});

test('actual start warms the runtime and renderer before image preparation, and Core still waits for images',async t=>{
  const rejected=await entry(t,{reply:response([encoder.encode('{')])});
  assert.deepEqual(rejected.page.steps,['catalog','warm','worker'],'warming starts once the manifests are known, before the plan is read; a rejected plan still constructs no Core, even though its binary may be compiling');
  let prepared=null;const waiting=new Promise(resolve=>{prepared=resolve;});
  const {page}=await entry(t,{metas:[],picture:async()=>{await waiting;return {naturalWidth:8,naturalHeight:8,width:8,height:8};},
    project:{config:{name:'preload-entry',systems:{audio:false}},scene:{entities:[{id:'e',components:{Sprite:{asset:ID}}}]}},
    modules:{'../shared/image-broker.js':(own,page)=>({...own,createImageAssetBroker:(...args)=>{const broker=own.createImageAssetBroker(...args);return {...broker,groups:broker.groups,async prepareScene(...scene){page.steps.push('wait');await waiting;return broker.prepareScene(...scene);}};}})}});
  assert.deepEqual(page.steps,['catalog','warm','worker','broker','wait']);
  prepared();await page.settle();
  assert.deepEqual(page.steps,['catalog','warm','worker','broker','wait','prepare','core'],'download and compile overlap image preparation; construction follows it');
});

// The packs and the kept files of the real player, over a network of the test's own.
const files=(requests,answer,keptUrl)=>({
  '../shared/content-packs.mjs':own=>({createContentPacks:options=>own.createContentPacks({...options,fetchImpl:async url=>{requests.push(String(url));return new Response(answer);}})}),
  '../shared/image-files.mjs':own=>({createImageFiles:options=>own.createImageFiles({...options,createUrl:keptUrl,revokeUrl(){}})}),
});
const packed=index=>Promise.resolve(Response.json(index));

test('actual start shares the page stream with data and pictures and stops at image_order',async t=>{
  const requests=[],base='https://player.test/',opened=[];
  const index={version:1,packs:[{path:'packs/start.bin',bytes:3,files:[['scenes.json',0,2],['shared.png',2,1]]}]};
  const early={'content/packs.json':packed(index),'content/packs/start.bin':Promise.resolve(new Response('abc'))};
  const {page,error}=await entry(t,{metas:[],early,
    files:{'content/project.json':{config:{systems:{audio:false}},scene:{entities:[]},data_assets:[{id:'plan',source:'scenes.json'}]},
      'content/assets.json':{assets:[{id:ID,kind:'texture2d',source:'shared.png'},{id:'other',kind:'texture2d',source:'other.png'}]},
      'content/presentation.json':{image_start:[ID],image_order:[ID],image_ahead:'order',image_keep_bytes:1024}},
    modules:{...files(requests,'extra',blob=>'kept:'+blob.size),
      '../shared/image-broker.js':own=>({...own,createImageAssetBroker:(_,options)=>({startAheadEarly(){},dispose(){},report:()=>({loading_metrics:{}}),async prepareScene(){
        const own=options.createAhead(async id=>base+'content/'+(id===ID?'shared':'other')+'.png');
        opened.push(await own.open(ID,base+'content/shared.png'));
        own.startEarly();own.start();await new Promise(resolve=>setImmediate(resolve));own.stop();
        return {required_entries:0,required_ready_entries:0};
      }})})}});
  assert.equal(error,'expected-core-boundary');
  assert.deepEqual(opened,['kept:1']);assert.deepEqual(requests,[]);assert.deepEqual(early,{});
  assert.equal(page.window.unonePlayerPerformance.snapshot().packs.files_from_packs,2);
});

test('the player reads released pictures and deferred data twice from one background download',async t=>{
  const plan={version:1,groups:{cars:[ID]},streamable:[ID],startup:[],dimensions:{[ID]:{format:'png',width:2,height:2}}},requests=[];
  const index={version:1,packs:[{path:'packs/cars.bin',background:true,fetch:['cars'],bytes:5,files:[['shared.png',0,3],['car.bin',3,2]]}]};
  let decoded=0,broker=null;
  const page=await openPlayer({world:()=>({}),metas:[meta('content/image-assets.json')],early:{'content/packs.json':packed(index)},assets:[{id:ID,kind:'texture2d',source:'shared.png'}],
    presentation:{image_keep_bytes:1024,image_ahead:'order',fetch_keep_bytes:10},
    files:{'content/image-assets.json':()=>response([encoder.encode(JSON.stringify(plan))]).value},
    answer:({kind})=>kind==='load'?{world:{frame:0,entities:{}},image_group_plan:{revision:1,groups:{},fetch:['cars']}}:undefined,
    modules:{...files(requests,'abcde',blob=>'blob:'+blob.size),
      '../shared/image-broker.js':()=>({...broking,createImageAssetBroker:(catalog,options)=>broker=broking.createImageAssetBroker(catalog,{...options,unusedMaxEntries:0,
        loadImage:async file=>{assert.equal(file,'blob:3');decoded++;return {width:2,height:2};}})})}});
  t.after(page.dispose);
  await page.opened();await page.time.frames(30);
  const packs=()=>page.window.unonePlayerPerformance.snapshot().packs;
  assert.equal(packs().fetch.bytes,5);assert.equal(packs().fetch.max_bytes,10);
  assert.equal(decoded,0);assert.equal(broker.groups.snapshot().held_entries,0);
  for(let i=0;i<2;i++){
    const loading=broker.groups.load(ID);await page.time.frames(2);await loading;
    assert.deepEqual([...(await page.runtimeOptions.readDeferredSource('car.bin'))],[100,101]);
    broker.groups.unload(ID);
    assert.equal(broker.report().resident_entries,0);
    assert.equal(broker.report().files.bytes,0);
  }
  assert.equal(decoded,2);assert.deepEqual(requests,['https://player.test/content/packs/cars.bin']);
});

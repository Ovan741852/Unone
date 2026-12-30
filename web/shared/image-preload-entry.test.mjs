import test from 'node:test';
import {createRenderWorld} from '../player/render-world.mjs';
import {createRenderSurface} from '../player/render-surface.mjs';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';
import * as images from './asset-encoding.js';
import {startupCancelled} from './startup-presentation.mjs';
import {playerErrorPolicy} from './player-errors.mjs';
import {createStartupScreen} from './startup-screen.mjs';
import {startHostData} from './page-facts.mjs';
import {createImageGroupHost} from './image-group-host.mjs';
import {createContentPacks} from './content-packs.mjs';
import {createImageFiles} from './image-files.mjs';
import {fetchContentBytes,fetchProjectData} from './load-project.js';

const encoder=new TextEncoder(),MAX=1024*1024;
const ID='texture://shared',URL_TEXT='https://player.invalid/releases/'+'a'.repeat(64)+'/content/image-assets.json';
const plan=()=>({version:1,groups:{boot:[ID]},startup:['boot']});
const catalog=()=>images.createAssetCatalog({assets:[{id:ID,kind:'texture2d',source:'shared.png',encoding:{decoder:'image',format:'png',mime:'image/png'}}]});
const meta=content=>({content,getAttribute:name=>name==='content'?content:null});
const main=()=>fs.readFileSync(new URL('../player/main.js',import.meta.url),'utf8');
function actualFunction(name){
  const source=main(),match=new RegExp('^(?:async )?function '+name+'\\(','m').exec(source),begin=match?.index??-1;assert(begin>=0,'actual '+name+' must exist');
  const tail=source.slice(begin),next=tail.search(/\n(?:async )?function /);
  return next<0?tail:tail.slice(0,next);
}
function response(chunks,{status=200,failRead=null,onRead=()=>{}}={}){
  const counts={reads:0,cancels:0,releases:0,bodyCancels:0},queue=[...chunks];
  const reader={async read(){counts.reads++;onRead(counts.reads);if(failRead&&counts.reads===failRead.at)throw failRead.error;return queue.length?{done:false,value:queue.shift()}:{done:true};},async cancel(){counts.cancels++;},releaseLock(){counts.releases++;}};
  return {counts,value:{ok:status>=200&&status<300,status,headers:{get:()=>null},body:{getReader:()=>reader,async cancel(){counts.bodyCancels++;}}}};
}
function host({metas=[meta('content/image-assets.json')],reply=response([encoder.encode(JSON.stringify(plan()))]),preparation}={}){
  const fetches=[],counts={catalogs:0,brokers:0,preparations:0,backends:0,ready:0};
  const context={...images,startHostData,assetUrl:asset=>'https://example.test/content/'+asset.source,JSON,URL,URLSearchParams,TextDecoder,Uint8Array,AbortController,startupCancelled,startupAbort:new AbortController(),startupScreen:createStartupScreen({schedule(){}}),
    document:{baseURI:'https://player.invalid/releases/'+'a'.repeat(64)+'/',
      querySelectorAll:selector=>selector.includes('unone-image-assets')?metas:selector.includes('unone-image-preload-version')?[meta('1')]:[],
      querySelector:()=>({content:'https://player.invalid/runtime.js'})},
    fetch:async(url,options)=>{fetches.push({url:String(url),options});return typeof reply==='function'?reply(context):reply.value;},
    playerProfileOptions:()=>null,playerErrorPolicy,location:{search:''},profiler:null,projectPayload:null,uiAssetManifest:null,withCatalog:project=>project,imageAssets:null,imagePreloadPlan:null,resourceHost:null,trial:null,openResources:()=>null,resourceEpoch:0,imageGroupHost:null,createImageGroupHost,
    packs:null,dataAssets:async()=>[],
    json:async url=>url==='content/project.json'?{config:{name:'preload-entry'},scene:{entities:[]}}:url==='content/assets.json'?{assets:[{id:ID,kind:'texture2d',source:'shared.png'}]}:{},
    createAssetCatalog:value=>{counts.catalogs++;return images.createAssetCatalog(value);},
    installKtx2Images(){},KTX2_IMAGE_SUPPORT:{},createImageAssetBroker(){counts.brokers++;return {async prepareScene(){counts.preparations++;context.steps.push('prepare');return preparation;}};},
    async createRuntimeBackend(){counts.backends++;throw Error('Core must not be constructed for a rejected preload plan');},
    configurePhysical(){},loadPresentationFonts:async()=>{},uiRenderer:{setDeferredFonts(){}},fail(error){throw error;},async finishStartup(){counts.ready++;},
    window:{},steps:[],warmStartup(presentation){context.steps.push('warm');},
  };
  vm.createContext(context);for(const name of ['content','readImagePreloadPlan'])vm.runInContext(actualFunction(name),context);
  if(main().includes('function assertRequiredImagePreparation('))vm.runInContext(actualFunction('assertRequiredImagePreparation'),context);
  return {context,fetches,counts,reply,read:()=>context.readImagePreloadPlan(catalog()),start(){vm.runInContext(actualFunction('start'),context);return context.start();}};
}

test('absent image-preload meta returns null without making a request',async()=>{
  const h=host({metas:[]});assert.equal(await h.read(),null);assert.equal(h.fetches.length,0);
});

test('one exact meta streams, validates and freezes the complete plan before use',async()=>{
  const value={version:1,groups:{'啟動':[ID]},startup:['啟動']},bytes=encoder.encode(JSON.stringify(value));
  const split=bytes.findIndex(byte=>byte>=128)+1;
  const wire=response([bytes.subarray(0,split),bytes.subarray(split,split+1),bytes.subarray(split+1)]),h=host({reply:wire});
  const result=await h.read();assert.deepEqual(result,images.validateImagePreloadPlan(value,catalog()));
  assert(Object.isFrozen(result)&&Object.isFrozen(result.groups)&&Object.isFrozen(result.groups['啟動']));
  assert.equal(h.fetches.length,1);assert.equal(h.fetches[0].url,URL_TEXT);assert.equal(h.fetches[0].options.signal,h.context.startupAbort.signal);
  assert.equal(wire.counts.reads,4);assert.equal(wire.counts.cancels,0);assert.equal(wire.counts.releases,1);
});

test('duplicate, missing and nonliteral preload meta fail before any request',async()=>{
  for(const metas of [[meta('content/image-assets.json'),meta('content/image-assets.json')],[meta(null)],[meta('')],
    [meta('/content/image-assets.json')],[meta('../image-assets.json')],[meta('content/image-assets.json?x=1')],[meta(' https://elsewhere.invalid/plan.json')]]){
    const h=host({metas});await assert.rejects(h.read());assert.equal(h.fetches.length,0);
  }
});

test('malformed JSON, invalid UTF-8 and unknown plan data are not silently ignored',async()=>{
  for(const bytes of [encoder.encode('{'),new Uint8Array([0xc0,0x80]),
    encoder.encode(JSON.stringify({...plan(),unknown:true})),
    encoder.encode(JSON.stringify({version:1,groups:{boot:['texture://undeclared']},startup:['boot']}))]){
    const wire=response([bytes]),h=host({reply:wire});await assert.rejects(h.read());
    assert.equal(wire.counts.releases,1);assert.equal(h.fetches.length,1);
  }
});

test('the raw one-MiB limit admits its exact boundary and cancels an oversized stream',async()=>{
  const prefix=encoder.encode(JSON.stringify(plan())),exact=new Uint8Array(MAX).fill(32);exact.set(prefix);
  const accepted=response([exact]),a=host({reply:accepted});assert.equal((await a.read()).version,1);
  assert.equal(accepted.counts.cancels,0);assert.equal(accepted.counts.releases,1);
  const rejected=response([exact,new Uint8Array([32])]),b=host({reply:rejected});await assert.rejects(b.read());
  assert.equal(rejected.counts.cancels,1);assert.equal(rejected.counts.releases,1);
});

test('fine-grained stream delivery does not create a retained typed-array copy per byte',async()=>{
  const allocations={owned:0,chunkCopies:0},raw=new Uint8Array(1024).fill(32);raw.set(encoder.encode(JSON.stringify(plan())));
  class Chunk extends Uint8Array {slice(...args){allocations.chunkCopies++;return super.slice(...args);}}
  const wire=response(Array.from(raw,byte=>new Chunk([byte]))),h=host({reply:wire});
  h.context.Uint8Array=new Proxy(Uint8Array,{construct(target,args){allocations.owned++;return Reflect.construct(target,args);}});
  assert.equal((await h.read()).version,1);assert.equal(wire.counts.reads,raw.length+1);
  // This allows fixed or geometrically grown bounded storage. It rejects the
  // demonstrated per-chunk clone list without depending on a source string.
  assert(allocations.owned+allocations.chunkCopies<=32,'fragmentation must not manufacture one retained array allocation per chunk');
  assert.equal(wire.counts.cancels,0);assert.equal(wire.counts.releases,1);
});

test('HTTP failure and a failed body read remain failures and release acquired readers',async()=>{
  const unavailable=response([],{status:404}),http=host({reply:unavailable});await assert.rejects(http.read());
  assert.equal(unavailable.counts.reads,0);
  const error=Error('preload-stream-failed'),wire=response([encoder.encode(JSON.stringify(plan()))],{failRead:{at:2,error}}),h=host({reply:wire});
  await assert.rejects(h.read(),/preload-stream-failed/);assert.equal(wire.counts.cancels,1);assert.equal(wire.counts.releases,1);
});

test('actual start rejects malformed, unknown and oversized plans before broker or Core construction',async()=>{
  for(const bytes of [encoder.encode('{'),encoder.encode(JSON.stringify({version:1,groups:{boot:['texture://missing']},startup:['boot']})),new Uint8Array(MAX+1).fill(32)]){
    const wire=response([bytes]),h=host({reply:wire});await assert.rejects(h.start());
    assert.deepEqual(h.counts,{catalogs:1,brokers:0,preparations:0,backends:0,ready:0});assert.equal(h.fetches.length,1);
  }
});

test('actual start cancels a pending plan read without constructing broker or Core',async()=>{
  let h;const wire=response([],{onRead(){h.context.startupAbort.abort();},failRead:{at:1,error:startupCancelled()}});
  h=host({reply:wire});await assert.rejects(h.start(),{name:'AbortError'});
  assert.deepEqual(h.counts,{catalogs:1,brokers:0,preparations:0,backends:0,ready:0});
  assert.equal(wire.counts.cancels,1);assert.equal(wire.counts.releases,1);
});

test('actual start rejects a partial or cancelled required startup group before Core construction',async()=>{
  for(const field of ['unsupported','budget_skipped','errors']){
    const preparation={cancelled:false,partial:true,required_entries:1,required_ready_entries:0,unsupported:[],budget_skipped:[],errors:[],[field]:[{id:ID,reason:'not-ready',message:'decode-failed'}]};
    const h=host({preparation});await assert.rejects(h.start(),/IMAGE_PRELOAD_REQUIRED_NOT_READY/);
    assert.deepEqual(h.counts,{catalogs:1,brokers:1,preparations:1,backends:0,ready:0});
  }
  const cancelled=host({preparation:{cancelled:true,required_entries:1,required_ready_entries:0}});
  await assert.rejects(cancelled.start(),{name:'AbortError'});assert.equal(cancelled.counts.backends,0);assert.equal(cancelled.counts.ready,0);
});

test('scene-only partial preparation remains best effort and can reach Core creation',async()=>{
  for(const metas of [[],[meta('content/image-assets.json')]]){
    const empty={version:1,groups:{},startup:[]},wire=response([encoder.encode(JSON.stringify(empty))]);
    const h=host({metas,reply:wire,preparation:{cancelled:false,partial:true,required_entries:0,required_ready_entries:0,unsupported:[{id:ID}],budget_skipped:[],errors:[]}});
    h.context.createRuntimeBackend=async()=>{h.counts.backends++;throw Error('expected-core-boundary');};
    await assert.rejects(h.start(),/expected-core-boundary/);
    assert.deepEqual(h.counts,{catalogs:1,brokers:1,preparations:1,backends:1,ready:0});
  }
});

test('actual start warms the runtime and renderer before image preparation, and Core still waits for images',async()=>{
  const rejected=host({reply:response([encoder.encode('{')])});await assert.rejects(rejected.start());
  assert.deepEqual(rejected.context.steps,['warm'],'warming starts once the manifests are known, before the plan is read');
  assert.equal(rejected.counts.backends,0,'a rejected plan still constructs no Core, even though its binary may be compiling');
  const empty={version:1,groups:{},startup:[]};
  const h=host({reply:response([encoder.encode(JSON.stringify(empty))]),preparation:{cancelled:false,partial:false,required_entries:0,required_ready_entries:0,unsupported:[],budget_skipped:[],errors:[]}});
  h.context.createRuntimeBackend=async()=>{h.context.steps.push('core');throw Error('expected-core-boundary');};
  await assert.rejects(h.start(),/expected-core-boundary/);
  assert.deepEqual(h.context.steps,['warm','prepare','core'],'download and compile overlap image preparation; construction follows it');
});

test('actual start shares the page stream with data and pictures and stops at image_order',async()=>{
 const h=host({metas:[]}),c=h.context,base=c.document.baseURI,requests=[];
 const index={version:1,packs:[{path:'packs/start.bin',bytes:3,files:[['scenes.json',0,2],['shared.png',2,1]]}]};
 c.unoneContent={'content/packs.json':Promise.resolve(Response.json(index)),'content/packs/start.bin':Promise.resolve(new Response('abc'))};
 c.metrics={};c.fetchProjectData=fetchProjectData;
 vm.runInContext(actualFunction('dataAssets').split('\n')[0],c);
 const manifests={
  'content/project.json':{config:{},data_assets:[{id:'plan',source:'scenes.json'}]},
  'content/assets.json':{assets:[{id:ID,kind:'texture2d',source:'shared.png'},{id:'other',kind:'texture2d',source:'other.png'}]},
  'content/presentation.json':{image_start:[ID],image_order:[ID],image_ahead:'order',image_keep_bytes:1024},
 };
 c.json=async path=>manifests[path];
 c.createContentPacks=options=>createContentPacks({...options,fetchImpl:async url=>{requests.push(String(url));return new Response('extra');}});
 c.createImageFiles=options=>createImageFiles({...options,createUrl:blob=>'kept:'+blob.size,revokeUrl(){}});
 c.createImageAssetBroker=(_,options)=>({async prepareScene(){
  const files=options.createAhead(async id=>base+'content/'+(id===ID?'shared':'other')+'.png');
  assert.equal(await files.open(ID,base+'content/shared.png'),'kept:1');
  files.startEarly();files.start();await new Promise(resolve=>setImmediate(resolve));files.stop();
  return {required_entries:0,required_ready_entries:0};
 }});
 c.createRuntimeBackend=async()=>{throw Error('expected-core-boundary');};
 await assert.rejects(h.start(),/expected-core-boundary/);
 assert.deepEqual(requests,[]);assert.deepEqual(c.unoneContent,{});
 assert.equal(c.metrics.packs.files_from_packs,2);c.packs.stop();
});

test('the player reads released pictures and deferred data twice from one background download',async t=>{
 t.mock.timers.enable({apis:['setTimeout']});
 const plan={version:1,groups:{cars:[ID]},streamable:[ID],startup:[],dimensions:{[ID]:{format:'png',width:2,height:2}}};
 const h=host({reply:response([encoder.encode(JSON.stringify(plan))])}),c=h.context,requests=[];
 const index={version:1,packs:[{path:'packs/cars.bin',background:true,fetch:['cars'],bytes:5,files:[['shared.png',0,3],['car.bin',3,2]]}]};
 c.unoneContent={'content/packs.json':Promise.resolve(Response.json(index))};
 const json=c.json;
 c.json=path=>path==='content/presentation.json'?{image_keep_bytes:1024,image_ahead:'order',fetch_keep_bytes:10}:json(path);
 let read,decoded=0;
 Object.assign(c,{fetchContentBytes,audio:null,metrics:{},performance,host:{},localStorage:{getItem:()=>null},canvas:{clientWidth:1,clientHeight:1},
  fitStage(){},physicalViewport:()=>[1,1],readSafeArea:()=>null,createPresentationInterpolator(){},createRenderWorld,createRenderSurface,playback:{setSurfaceAvailable(){}},sessionSeed:()=>1,
  resizeStageViewport(){},renderExtensions(){},adoptStartupRenderer:()=>({}),disposeRenderer(){},createSpriteResourceHost:()=>({acceptSnapshot(){}}),
  createAudioPlayback:()=>null,simulatesAhead:()=>false,assetUrl:a=>c.document.baseURI+'content/'+a.source,
  createContentPacks:options=>createContentPacks({...options,fetchImpl:async url=>{requests.push(String(url));return new Response('abcde');}}),
  createImageFiles:options=>createImageFiles({...options,createUrl:blob=>'blob:'+blob.size,revokeUrl(){}}),
  createImageAssetBroker:(catalog,options)=>images.createImageAssetBroker(catalog,{...options,unusedMaxEntries:0,
   loadImage:async file=>{assert.equal(file,'blob:3');decoded++;return {width:2,height:2};}}),
  createRuntimeBackend:options=>{read=options.readDeferredSource;return {kind:'main',request:()=>({world:{},image_group_plan:{revision:1,groups:{},fetch:['cars']}})};},
  acceptSnapshot(value){c.snapshot=value;c.imageGroupHost.acceptSnapshot(value);},
 });
 c.document.body={dataset:{}};
 await h.start();for(let i=0;i<3;i++)t.mock.timers.tick(100);await new Promise(resolve=>setImmediate(resolve));
 assert.equal(c.metrics.packs.fetch.bytes,5);assert.equal(c.metrics.packs.fetch.max_bytes,10);
 assert.equal(decoded,0);assert.equal(c.imageGroupHost.report().held,0);
 for(let i=0;i<2;i++){
  await c.imageAssets.groups.load(ID);
  assert.deepEqual([...(await read('car.bin'))],[100,101]);
  c.imageAssets.groups.unload(ID);
  assert.equal(c.imageAssets.report().resident_entries,0);
  assert.equal(c.imageAssets.report().files.bytes,0);
 }
 assert.equal(decoded,2);assert.deepEqual(requests,[c.document.baseURI+'content/packs/cars.bin']);
 c.imageAssets.dispose();c.packs.stop();
});

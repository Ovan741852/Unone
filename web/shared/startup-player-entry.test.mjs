import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';
import {pathToFileURL} from 'node:url';
import {resolve} from 'node:path';
import {createPlaybackLifecycle} from '../player/playback-lifecycle.mjs';
import {adoptStartupRenderer,completeStartupPresentation,startupCancelled} from './startup-presentation.mjs';
import {assertRasterReady} from './raster-diagnostics.mjs';
import {createStartupPresentationState} from '../renderer/startup-presentation-state.js';
import {createRasterCapability} from '../renderer/projected-raster-capability.js';
import {createPlayerCompletionMetrics,DRAW_COMPLETED,DRAW_SKIPPED} from './player-completion.mjs';
import {createCanvasUi} from './canvas-ui.mjs';
import {serializedSavePayload,createSavePublication,attachSavePublication} from './save-publication.mjs';
import {createStartupScreen} from './startup-screen.mjs';
import {startHostData} from './page-facts.mjs';
import {createRendererHostActions} from './host-input.js';

// Run against the sealed generation, including the import.meta URLs the browser sees.
const exported=process.env.UNONE_JOINED_EXPORT;
if(exported){
 const read=url=>fs.readFileSync(url,'utf8'),base=pathToFileURL(resolve(exported)+'/');
 const report=JSON.parse(read(new URL('export.json',base))),root=new URL(report.release_root,base);
 test('each joined module has one owner and every module-relative resource ships',async()=>{
  const owners=new Map(),urls=[];
  for(const path of ['player/main.js','shared/core.js','shared/common.js','renderer/three.js',...(report.preview_tools?['developer/main.js']:[])]){
   const file=new URL('web/'+path,root),source=read(file);
   const map=JSON.parse(read(new URL(source.match(/sourceMappingURL=(\S+)/)[1],file)));
   assert(map.mappings&&map.sourcesContent.length===map.sources.length);
   for(const name of map.sources){
    const id=name.split('?')[0];assert(!owners.has(id),id+' in '+owners.get(id)+' and '+path);owners.set(id,path);
   }
   for(const [,name] of source.matchAll(/new URL\(["']([^"']+)["'],\s*import\.meta\.url\)/g)){
    const url=new URL(name,file);assert(fs.statSync(url).isFile(),url.href);urls.push(name);
   }
  }
  for(const name of ['runtime-worker.js','job-worker.js','three.player.min.js'])assert(urls.some(url=>url.endsWith('/'+name)),name);
  const gpu=new URL('web/shared/spatial-gpu.mjs',root);
  assert(read(gpu).includes("new URL('./spatial.wgsl',import.meta.url)")&&fs.existsSync(new URL('./spatial.wgsl',gpu)));
  const core=await import(new URL('web/shared/core.js',root));
  for(const [path,key] of [['load-project.js','loadProject'],['runtime-core.mjs','createRuntimeCore']]){
   assert.equal(typeof core[key],'function');assert.equal((await import(new URL('web/shared/'+path,root)))[key],core[key]);
  }
  await import(new URL('web/renderer/three.js',root));
 });
 test('held entry consumes the page responses once and advances to runtime startup',async t=>{
  const events=new EventTarget(),doc=new EventTarget(),links=[],requests=[];
  function element(){return Object.assign(new EventTarget(),{ownerDocument:doc,style:{},dataset:{},getContext:()=>({}),setAttribute(){},replaceChildren(){},append(){},relList:{supports:()=>true}});}
  const canvas=element(),stage=element(),screen=element();
  Object.assign(doc,{baseURI:root.href,body:element(),documentElement:element(),defaultView:events,createElement:element,
   head:{append(link){links.push(link);if(link.src)link.onerror();}},querySelectorAll:()=>[],
   querySelector:q=>({'#game':canvas,'#ui-layer':stage,'#unone-startup':screen,'meta[name="unone-runtime"]':{content:'runtime/unone-player.js'}})[q]});
  const html=read(new URL('index.html',base)),page=html.match(/<script>([\s\S]*?)<\/script>/)[1];
  const data={'content/project.json':{config:{name:'test'},scene:{entities:[]}},'content/assets.json':{assets:[]},'content/presentation.json':{}};
  vm.runInNewContext(page,{window:events,document:doc,performance,AbortController,addEventListener(){},
   fetch:async path=>data[path]?Response.json(data[path]):new Response(null,{status:404})});
  const early=events.unoneContent;
  assert.deepEqual(Object.keys(early).filter(path=>path in data),Object.keys(data));
  assert.equal(html.match(/<script type="module" src="web\/player\/main.js"><\/script>/g)?.length,1);
  for(const [key,value] of Object.entries({window:events,document:doc,location:{search:''},unoneContent:early,
   fetch:async url=>{requests.push(String(url));return new Response(new Uint8Array([0,97,115,109,1,0,0,0]),{headers:{'Content-Type':'application/wasm'}});}})){
   const previous=Object.getOwnPropertyDescriptor(globalThis,key);t.after(()=>previous?Object.defineProperty(globalThis,key,previous):delete globalThis[key]);globalThis[key]=value;
  }
  const errors=[];t.mock.method(console,'error',e=>errors.push(e));
  if(report.preview_tools){
   const original={...console};t.after(()=>Object.assign(console,original));
  }
  const entry=new URL('web/player/main.js',root);
  assert.equal(links.length,0);await import(entry);await import(entry);await flush();
  assert(!Object.keys(early).some(path=>path in data));
  assert.deepEqual(requests,[new URL('runtime/unone_player.wasm',root).href]);
  assert.equal(links.filter(link=>link.src).length,1,errors.join());
  assert.equal(doc.body.dataset.playerError,'RUNTIME_LOAD_FAILED',errors.join());
  assert.equal(JSON.parse(doc.body.dataset.playerStartup).failed_step,'runtime');
  assert.equal(!!events.unoneDeveloper,report.preview_tools);
 });
}
const flush=async()=>{for(let i=0;i<12;i++)await Promise.resolve();};
function fixture({checked=true,uiRenderer,uiSnapshot,worldOutcome=DRAW_COMPLETED,cursorOutcome=()=>DRAW_COMPLETED,cursorReady=async()=>{},restoredSave='{}',savePayload={},storageError=null}={}){
 let lost=false,id=0,draws=0,validations=0,starts=0,made=0,disposed=0;
 const frames=new Map(),logs=[],writes=[],metrics={},abort=new AbortController(),view={width:1280,height:720,dpr:1};
 let state;const cap=createRasterCapability({policy:{requested:'upper_left_checked'},profile:{version:'test',hash:'aa'},
  validate:()=>{validations++;return {samples:919,passed:919};},onState:()=>state?.changed()});cap.ensure(view);
 const available=()=>{if(lost){cap.lost();return false;}return cap.metrics().status!=='lost';};
 state=createStartupPresentationState({available,metrics:cap.metrics,view:()=>view});
 const raster=()=>({projected:{...cap.metrics(),completed_game_draw:state.metrics()}});
 const renderer={startupPresentation:state,isPresentationAvailable:available,metrics:()=>({raster:raster()}),ready:async()=>{},dispose:()=>disposed++};
 const raf=f=>{frames.set(++id,f);return id;};
 const playerCompletion=createPlayerCompletionMetrics({now:()=>0}),ui=uiRenderer??{draw:()=>DRAW_COMPLETED,ready:async()=>{},releaseAll(){}},events=new Map();
 const canvas={addEventListener(name,fn){const list=events.get(name)??new Set();list.add(fn);events.set(name,list);},removeEventListener(name,fn){events.get(name)?.delete(fn);}};
 const context={renderer,canvas,playerCompletion,profiler:null,performanceFeed:null,metrics,serializedSavePayload,startupAbort:abort,startupCancelled,assertRasterReady,renderCount:0,orderedRouter:null,publishPhysical(){},
  draw(at=null,start=null,inFlight=false,source='manual',budget=1000/60){draws++;context.renderCount++;const world=available()?worldOutcome:DRAW_SKIPPED.raster_unavailable;if(available()){cap.ensure(view);state.drawn();}playerCompletion.attempt();return playerCompletion.finish(world,ui.draw(context.snapshot,{width:100,height:100,dpr:1}),cursorOutcome(),0,0,source,at,start,inFlight,budget);},
  requestAnimationFrame:raf,completeStartupPresentation:opts=>completeStartupPresentation({...opts,nextFrame:raf,cancelFrame:n=>frames.delete(n)}),
  performance:{now:()=>0,getEntriesByType:()=>[]},window:{playerBoot:0,addEventListener(){}},URL,
  document:{body:{dataset:{}}},console:{info:s=>logs.push(s)},startupScreen:createStartupScreen({schedule(){}}),snapshot:{world:{frame:0,...(uiSnapshot?{ui:uiSnapshot}:{})},save_payload:savePayload},
  saved:restoredSave,key:'startup-save',localStorage:{setItem(key,text){if(storageError)throw storageError;writes.push({key,text,ready:logs.some(s=>s.startsWith('UNONE_PLAYER_READY'))});}},
  playback:createPlaybackLifecycle({setMode:mode=>context.scheduler.setMode(mode),setInteractive(){},refreshViewport(){}}),
  createPlaybackClocks(){made++;return {setMode(mode){assert.equal(mode,'play');starts++;}};},frozen:false,tickOnce:async()=>{},fail(){},
  uiScroll:{cancel(){}},uiRenderer:ui,cursorHost:{ready:cursorReady},input:{releaseAll(){}},audio:null,physicalViewport:()=>[1280,720],backend:{request:async()=>{}}};
 let source=fs.readFileSync(process.env.UNONE_STARTUP_MAIN_SOURCE??new URL('../player/main.js',import.meta.url),'utf8');
 const persistSource=source.slice(source.indexOf('function persistSave('),source.indexOf('function draw('));
 const begin=source.indexOf('async function finishStartup(');
 if(begin>=0)source=source.slice(begin,source.indexOf('async function start(){',begin));
 else source='async function finishStartup(presentation,kind){'+source.slice(source.indexOf(' draw();await renderer.ready();'),source.indexOf('\n}\nfunction pointer'))+'\n}';
 vm.createContext(context);vm.runInContext(persistSource+source,context);
 const result={settled:false,error:null};const promise=context.finishStartup(checked?{projected_raster:'upper_left_checked'}:{},'main').then(()=>result.settled=true,e=>{result.settled=true;result.error=e;});
 return {context,frames,logs,writes,metrics,promise,result,abort,cap,counts:()=>({draws,validations,starts,made,disposed}),
  lose(){lost=true;for(const fn of events.get('webglcontextlost')??[])fn();},restore(){lost=false;cap.restored();for(const fn of events.get('webglcontextrestored')??[])fn();},async frame(before=()=>{}){const fs=[...frames.values()];frames.clear();before();for(const f of fs)f();await flush();}};
}
test('actual production startup entry waits raw-loss event gap, redraws, then publishes exactly one READY and starts scheduler once',async()=>{
 const h=fixture();await flush();assert.equal(h.counts().draws,2);await h.frame(()=>h.lose());
 assert.equal(h.logs.filter(x=>x.startsWith('UNONE_PLAYER_READY')).length,0);assert.equal(h.counts().made,0);assert.equal(h.result.settled,false);
 h.restore();await flush();await h.frame();await h.frame();await h.promise;assert.equal(h.result.error,null);
 assert.deepEqual(h.counts(),{draws:4,validations:2,starts:1,made:1,disposed:0});
 assert.equal(h.metrics.raster.projected.completed_game_draw.context_epoch,2);assert.equal(h.metrics.startup_presentation.phase,'ready');
 assert.equal(h.logs.filter(x=>x.startsWith('UNONE_PLAYER_READY')).length,1);assert.equal(h.context.startupScreen.report().state,'ready','READY hides the startup screen');
 assert.equal(h.context.playerCompletion.snapshot().raf_diagnostics.source_counts.startup,4);assert.equal(h.context.playerCompletion.snapshot().successful_submission_raf_intervals.retained,0,'startup barriers never masquerade as scheduler RAF samples');
});
test('actual production startup entry pagehide cancellation prevents late READY and scheduler creation',async()=>{
 const h=fixture();await flush();h.abort.abort();await flush();assert.equal(h.result.settled,true);await h.promise;
 assert.equal(h.result.error.name,'AbortError');assert.equal(h.counts().made,0);assert.equal(h.frames.size,0);assert.equal(h.logs.length,0);
});
test('actual production factory assignment disposes a late resolved renderer after pagehide',async()=>{
 const source=fs.readFileSync(process.env.UNONE_STARTUP_MAIN_SOURCE??new URL('../player/main.js',import.meta.url),'utf8');
 const assignment=source.split('\n').find(line=>line.trimStart().startsWith('create:(instanceMemory,onSurfaceChange,current,screen,signal)=>adoptStartupRenderer('));let release,disposed=0;
 const context={host:{},imagePreloadPlan:null,adoptStartupRenderer,createRendererHostActions,input:{},renderPasses:{},createPlayerRenderer:()=>new Promise(r=>release=r),canvas:{},presentation:{},createSurfaceRenderer(){},
  startupAbort:new AbortController(),resizeStageViewport:async()=>{},disposeRenderer:()=>disposed++,profiler:null};vm.createContext(context);
 vm.runInContext('const factory={'+assignment+'};async function construct(){return factory.create();}',context);const promise=context.construct();
 context.startupAbort.abort();release({});await assert.rejects(promise,{name:'AbortError'});assert.equal(disposed,1);assert.equal(context.renderer,undefined);
});
test('a package joins its page to the player through web/player/host.js, and every export is optional',async()=>{
 const source=fs.readFileSync(process.env.UNONE_STARTUP_MAIN_SOURCE??new URL('../player/main.js',import.meta.url),'utf8');
 const template=await import('../player/host.js');assert.deepEqual(Object.keys(template),[]);
 const take=(from,to)=>source.slice(source.indexOf(from),source.indexOf(to,source.indexOf(from)));
 const restore=take(' document.title=project.config.name;key=','\n stageDisplay=project.config');
 const accept='function acceptSnapshot'+take('(value,{reset=false,newSession=false','if(newSession)')+'}';
 const actions='actions='+take('(host.actions??',',kind:\'three-webgl\'').replace(/,$/,'');
 for(const [host,key,save,kept,lang] of [[{},'unone-player:/g/:name',{old:1},'renderer',undefined],
  [{saveKey:'mine',restore:async text=>JSON.stringify({...JSON.parse(text??'{}'),more:2}),actions:own=>'page+'+own,page:async()=>({lang:'ja',can:{feedback:true}}),update:o=>seen.push(o)},'mine',{more:2},'page+renderer','ja']]){
  const seen=globalThis.seen=[],order=[];
  const context={host,startHostData,JSON,Error,document:{},location:{pathname:'/g/'},project:{config:{name:'name'}},key:null,saved:null,actions:null,snapshot:null,seen,
   localStorage:{getItem:k=>k==='mine'?null:'{"old":1}'},recovery:{accept:()=>order.push(seen.length)},input:{},startupAbort:new AbortController(),createRendererHostActions:()=>'renderer'};
  vm.createContext(context);await vm.runInContext('(async()=>{'+restore+'\n'+actions+'})()',context);
  assert.equal(context.key,key);assert.equal(JSON.stringify(context.project.restored_save),JSON.stringify(save));assert.equal(context.saved,JSON.stringify(save));assert.equal(context.actions,kept);
  assert.equal(context.project.host_data.page.lang,lang);assert.equal(context.project.host_data.page.device,'pc');
  vm.runInContext(accept+';acceptSnapshot({world:{observations:{score:3}}})',context);
  assert.equal(JSON.stringify(seen),host.update?JSON.stringify([{score:3}]):"[]");assert.deepEqual(order,[seen.length],'the page hears of a state before the recovery point');
 }
 const where=vm.runInNewContext('host=>{'+take('const assetUrl=','\n')+'return assetUrl}',{URL,document:{baseURI:'https://site/g/'}});
 assert.equal(where({})({source:'a.webp'}),'https://site/g/content/a.webp');assert.equal(where({assetUrl:a=>'blob:'+a.source})({source:'a.webp'}),'blob:a.webp');
 assert.match(source,/resolveAssetUrl:assetUrl,/);assert.match(source,/return assetUrl\(asset\);\}\},presentation/);
 delete globalThis.seen;assert.match(source,/onRafEnd:\([^)]*\)=>\{host\.drawn\?\.\(\);/);
});
test('actual READY commit resamples/cancels after metrics callbacks, without a later await gap',async()=>{
 const h=fixture();await flush();const original=h.context.renderer.metrics;let committing=0;
 h.context.renderer.metrics=()=>{if(h.metrics.startup_presentation?.phase==='committing'&&++committing===2)h.abort.abort();return original();};
 await h.frame();await h.promise;assert.equal(h.result.error?.name,'AbortError');assert.equal(h.counts().made,0);assert.equal(h.logs.length,0);
});
test('actual ordinary and checked startup wait for delayed Canvas-only images without polling RAF or starting simulation',async()=>{
 for(const checked of [false,true]){
  let resolve;const pending=new Promise(yes=>resolve=yes),paint=[];
  const context={setTransform(){},clearRect(){},save(){},restore(){},beginPath(){},rect(){},clip(){},drawImage(){paint.push('image');}};
  const ui=createCanvasUi({width:100,height:100,getContext:()=>context},{resolveAsset:()=>pending});
  const h=fixture({checked,uiRenderer:ui,uiSnapshot:{children:[{kind:'image',id:'only',asset:'texture://only',rect:{x:0,y:0,width:100,height:100}}]}});
  await flush();assert.equal(h.result.settled,false);assert.equal(h.counts().draws,1);assert.equal(h.frames.size,0,'asset wait schedules no polling RAF');
  assert.equal(h.context.playerCompletion.snapshot().completed_draws,0);assert.equal(h.logs.length,0);assert.equal(h.counts().made,0,'no scheduler or simulation before READY');
  resolve({width:16,height:16});await flush();assert.equal(h.counts().draws,2);assert.equal(paint.length,1);assert.equal(h.logs.length,0);
  await h.frame();await h.promise;assert.equal(h.result.error,null);assert.equal(h.logs.filter(x=>x.startsWith('UNONE_PLAYER_READY')).length,1);assert.equal(h.counts().starts,1);assert.equal(h.context.playerCompletion.snapshot().completed_draws,2);ui.dispose();
 }
});
test('startup never treats an unknown renderer outcome as a completed presentation',async()=>{
 const h=fixture({checked:false,worldOutcome:{status:'unknown'}});await flush();await h.promise;
 assert.match(h.result.error?.message??'',/PLAYER_COMPLETION_CONTRACT_MISSING/);assert.equal(h.logs.length,0);assert.equal(h.counts().made,0);assert.equal(h.frames.size,0);
});
test('pointer entry at the final RAF barrier cannot READY a newly required pending cursor',async()=>{
 let visible=false,loaded=false,resolve;const pending=new Promise(yes=>resolve=yes);
 const h=fixture({checked:false,cursorOutcome:()=>visible&&!loaded?DRAW_SKIPPED.cursor_assets_pending:DRAW_COMPLETED,cursorReady:()=>visible&&!loaded?pending:Promise.resolve()});
 await flush();assert.equal(h.context.playerCompletion.snapshot().completed_draws,2);
 await h.frame(()=>visible=true);assert.equal(h.logs.length,0);assert.equal(h.counts().made,0);assert.equal(h.context.playerCompletion.outcome(),DRAW_SKIPPED.cursor_assets_pending);
 await h.frame();assert.equal(h.frames.size,0,'newly required assets wait without polling');assert.equal(h.result.settled,false);
 loaded=true;resolve();await flush();for(let i=0;i<4&&!h.result.settled;i++)await h.frame();await h.promise;
 assert.equal(h.result.error,null);assert.equal(h.logs.filter(x=>x.startsWith('UNONE_PLAYER_READY')).length,1);assert.equal(h.counts().starts,1);
});

test('Game.start save changes are persisted exactly once before READY, including private encoded publications',async()=>{
 for(const checked of [false,true]){
  const entry=createSavePublication('{"large":"'+'x'.repeat(112*1024)+'","coins":2}');
  const h=fixture({checked,restoredSave:'{"coins":1}',savePayload:entry.value});attachSavePublication(h.context.snapshot,entry);
  await flush();assert.equal(h.writes.length,0);assert.equal(h.logs.length,0);
  await h.frame();await h.promise;assert.equal(h.result.error,null);
  assert.deepEqual(h.writes,[{key:'startup-save',text:entry.text,ready:false}]);assert.equal(h.context.saved,entry.text);assert.equal(h.counts().starts,1);
  const stringify=JSON.stringify;let saveEncodes=0;
  try{JSON.stringify=(value,...args)=>{if(value===entry.value)saveEncodes++;return stringify(value,...args);};for(let i=0;i<120;i++)h.context.persistSave();}
  finally{JSON.stringify=stringify;}
  assert.equal(saveEncodes,0,'unchanged granted publications never stringify their payload');assert.equal(h.writes.length,1,'unchanged granted publications never rewrite storage');
  for(const text of ['{"coins":9}','null']){
   const next=createSavePublication(text);h.context.snapshot=attachSavePublication({...h.context.snapshot,save_payload:next.value},next);h.context.persistSave();h.context.persistSave();
   assert.equal(h.writes.at(-1).text,text);assert.equal(h.context.saved,text);
  }
  assert.equal(h.writes.length,3,'changed and cleared payloads each write exactly once');
 }
});

test('a startup storage failure preserves the persisted marker and prevents READY/scheduler creation',async()=>{
 for(const checked of [false,true]){
  const error=Error('storage quota denied'),h=fixture({checked,restoredSave:'{"coins":1}',savePayload:{coins:2},storageError:error});
  await flush();await h.frame();await h.promise;
  assert.equal(h.result.error,error);assert.equal(h.context.saved,'{"coins":1}');assert.equal(h.writes.length,0);
  assert.equal(h.logs.length,0);assert.equal(h.counts().made,0);assert.equal(h.counts().starts,0);assert.equal(h.context.startupScreen.report().state,'loading');
 }
});

test('restarting while paused persists new Game.start contents without waiting for a tick',async()=>{
 const source=fs.readFileSync(new URL('../player/main.js',import.meta.url),'utf8'),writes=[],prepared=[];
 const context={host:{},startHostData,readSafeArea:()=>[4,0,3,0],serializedSavePayload,errors:{reset(){}},URL,document:{baseURI:'https://example.org/'},errorPolicy:null,saved:'{"coins":1}',key:'restart-save',frozen:true,snapshot:{world:{frame:0},save_payload:{coins:1}},
  localStorage:{setItem:(key,text)=>writes.push({key,text})},canvas:{clientWidth:100,clientHeight:100},physicalViewport:()=>[100,100],stageDisplay:null,fitStage(){},json:async()=>({config:{}}),withCatalog:project=>project,uiAssetManifest:null,dataAssets:async()=>[],
  startupAbort:new AbortController(),resizeStageViewport:async()=>{},imagePreloadPlan:null,imageGroupHost:null,imageAssets:{prepareScene:async scene=>prepared.push(scene)},
  setPaused:async value=>{context.frozen=value;},sessionSeed:()=>'7',backend:{request:async command=>{assert.equal(prepared.length,1,'scene image preparation completes before the restarted Core load');assert.equal(command.kind,'load');assert.deepEqual(Array.from(command.payload.viewport_safe_area),[4,0,3,0]);assert.equal(command.seed,'7','restart starts a new session seed');assert.equal(command.payload.restored_save.coins,1);return{world:{frame:0},save_payload:{coins:2}};}},
  acceptSnapshot:value=>context.snapshot=value,configurePhysical(){},orderedRouter:null,audio:null,scheduler:{resetClock(){}},draw(){}};
 const requiredSource=source.slice(source.indexOf('function assertRequiredImagePreparation('),source.indexOf('async function readImagePreloadPlan('));
 vm.createContext(context);vm.runInContext(requiredSource+source.slice(source.indexOf('function persistSave('),source.indexOf('function draw('))+source.slice(source.indexOf('async function restart(){'),source.indexOf('async function finishStartup(')),context);
 await context.restart();assert.deepEqual(writes,[{key:'restart-save',text:'{"coins":2}'}]);assert.equal(context.saved,'{"coins":2}');assert.equal(context.frozen,true);
});

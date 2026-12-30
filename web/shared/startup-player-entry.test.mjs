import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';
import {pathToFileURL} from 'node:url';
import {resolve} from 'node:path';
import {createStartupPresentationState} from '../renderer/startup-presentation-state.js';
import {createRasterCapability} from '../renderer/projected-raster-capability.js';
import {DRAW_COMPLETED,DRAW_SKIPPED} from './player-completion.mjs';
import {createSavePublication,attachSavePublication} from './save-publication.mjs';
import {createSession} from '../player/session.mjs';
import {openPlayer} from '../player/fixtures/main-page.mjs';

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
/**
 * The real player up to its first frame, over a context that can be lost; `checked` runs the renderer's real raster proof.
 * The clocks it makes at READY only count. `world` is what Game.start publishes, `ui` the drawing of the UI,
 * `cursorOutcome` and `cursorReady` the cursor's.
 */
async function startup(t,{checked=true,world={},draw,cursorOutcome=()=>DRAW_COMPLETED,cursorReady=async()=>{},saved='{}',savePayload={},publication=null,storageError=null,modules={},...options}={}){
 let lost=false,validations=0,starts=0,made=0,state,proof,save;
 const view={width:1280,height:720,dpr:1},writes=[],ready=()=>page.info.filter(line=>line.startsWith('UNONE_PLAYER_READY'));
 const cap=createRasterCapability({policy:{requested:'upper_left_checked'},profile:{version:'test',hash:'aa'},validate:()=>{validations++;return {samples:919,passed:919};},onState:()=>state?.changed()});cap.ensure(view);
 const available=()=>{if(lost){cap.lost();return false;}return cap.metrics().status!=='lost';};
 state=createStartupPresentationState({available,metrics:cap.metrics,view:()=>view});
 const page=await openPlayer({world:()=>world,presentation:checked?{projected_raster:'upper_left_checked'}:{},
  storage:{getItem:()=>saved,setItem(key,text){if(storageError)throw storageError;writes.push({key,text,ready:ready().length>0});}},
  answer:({kind})=>{
   if(kind!=='load')return undefined;
   const value={world:{frame:0,entities:{},...world},save_payload:savePayload};
   return publication?attachSavePublication(value,publication):value;
  },
  draw(value){if(!available())return DRAW_SKIPPED.raster_unavailable;cap.ensure(view);state.drawn();return draw?.(value)??DRAW_COMPLETED;},
  renderer:()=>proof={...(checked?{startupPresentation:state}:{}),isPresentationAvailable:available,metrics:()=>({raster:{projected:{...cap.metrics(),completed_game_draw:state.metrics()}}})},
  modules:{
   '../shared/async-scheduler.mjs':own=>({...own,createPlaybackClocks(){made++;return {setMode(mode){if(mode==='play')starts++;}};}}),
   '../shared/ui-cursor.mjs':own=>({...own,createUiCursorHost:()=>({update:cursorOutcome,ready:cursorReady,report:()=>({}),dispose(){}})}),
   './save-slot.mjs':own=>({createSaveSlot:(...args)=>save=own.createSaveSlot(...args)}),
   ...modules},...options});
 t.after(page.dispose);
 return {page,cap,writes,ready,get proof(){return proof;},get save(){return save;},
  metrics:()=>JSON.parse(page.body.dataset.playerMetrics??'{}'),screen:()=>JSON.parse(page.body.dataset.playerStartup),error:()=>page.body.dataset.playerError,
  counts:()=>({draws:page.renderers[0].frames.length,validations,starts,made,disposed:page.ended.filter(name=>name==='renderer').length}),
  lose(){lost=true;page.canvas.emit('webglcontextlost');},restore(){lost=false;cap.restored();page.canvas.emit('webglcontextrestored');},
  async frame(before=()=>{}){before();await page.time.frames(1);}};
}
test('actual production startup entry waits raw-loss event gap, redraws, then publishes exactly one READY and starts scheduler once',async t=>{
 const h=await startup(t);assert.equal(h.counts().draws,2);await h.frame(()=>h.lose());
 assert.equal(h.ready().length,0);assert.equal(h.counts().made,0);
 h.restore();await h.page.settle();await h.frame();await h.frame();assert.equal(h.error(),undefined);
 assert.deepEqual(h.counts(),{draws:4,validations:2,starts:1,made:1,disposed:0});
 assert.equal(h.metrics().raster.projected.completed_game_draw.context_epoch,2);assert.equal(h.metrics().startup_presentation.phase,'ready');
 assert.equal(h.ready().length,1);assert.equal(h.screen().state,'ready','READY hides the startup screen');
 const seen=h.page.host.completion.snapshot();
 assert.equal(seen.raf_diagnostics.source_counts.startup,4);assert.equal(seen.successful_submission_raf_intervals.retained,0,'startup barriers never masquerade as scheduler RAF samples');
});
test('actual production startup entry pagehide cancellation prevents late READY and scheduler creation',async t=>{
 const h=await startup(t);h.page.leave();await h.page.settle();await h.frame();
 assert.equal(h.error(),undefined,'a start that was given up is no failure');assert.equal(h.counts().made,0);assert.equal(h.ready().length,0);
});
test('actual production factory disposes a late resolved renderer after pagehide',async t=>{
 let release,disposed=0;
 const h=await openPlayer({world:()=>({}),modules:{'../renderer/open-surface.js':own=>({...own,createSurfaceRenderer:()=>new Promise(resolve=>{release=resolve;})})}});t.after(h.dispose);
 h.leave();release({isPresentationAvailable:()=>true,dispose(){disposed++;}});await h.settle();
 assert.equal(disposed,1);assert.equal(h.body.dataset.playerError,undefined);assert.equal(h.commands.filter(({kind})=>kind==='tick').length,0);
});
test('a package joins its page to the player through web/player/host.js, and every export is optional',async t=>{
 const template=await import('../player/host.js');assert.deepEqual(Object.keys(template),[]);
 const seen=[],asked=[];let drawn=0;
 const full={saveKey:'mine',restore:async text=>JSON.stringify({...JSON.parse(text??'{}'),more:2}),actions:()=>'page+renderer',page:async()=>({lang:'ja',can:{feedback:true}}),
  update:observations=>seen.push(observations),assetUrl:asset=>'blob:'+asset.source,drawn(){drawn++;}};
 for(const [host,key,save,lang] of [[{},'unone-player:/:page',{old:1},undefined],[full,'mine',{more:2},'ja']]){
  let resolveAssetUrl;
  const page=await openPlayer({world:()=>({observations:{score:3}}),assets:[{id:'texture://a',kind:'texture2d',source:'a.webp'}],
   storage:{getItem(name){asked.push(name);return name==='mine'?null:'{"old":1}';},setItem(){}},
   modules:{'./host.js':()=>host,'../shared/asset-encoding.js':own=>({...own,createImageAssetBroker:(catalog,options)=>{resolveAssetUrl=options.resolveAssetUrl;return own.createImageAssetBroker(catalog,options);}})}});
  t.after(page.dispose);
  await page.opened();await page.time.frames(3);
  const {payload}=page.commands.find(({kind})=>kind==='load'),{options}=page.renderers[0];
  assert.equal(asked.filter(name=>!name.endsWith(':language')).at(-1),key);assert.deepEqual(payload.restored_save,save);
  assert.equal(payload.host_data.page.lang,lang);assert.equal(payload.host_data.page.device,'pc');
  assert.equal(options.hostActions==='page+renderer',host===full);
  const url=host===full?'blob:a.webp':'https://player.test/content/a.webp';
  assert.equal(resolveAssetUrl({source:'a.webp'}),url);assert.equal(await options.loadAssetUrl({id:'texture://a',kind:'texture2d',source:'a.webp'}),url);
  assert.equal(seen.length>0,host===full);assert.equal(drawn>0,host===full);
 }
 assert(seen.every(({score})=>score===3));
 const order=[],session=createSession({host:{update:()=>order.push('page')},errorReporter:{accept:()=>order.push('recovery')},completion:{accept(){}},clock:{dropped:0,redraw(){}},sprites:()=>null,groups:()=>null});
 session.open({memory(){}},{publish(){}});session.accept({world:{}});
 assert.deepEqual(order,['page','recovery'],'the page hears of a state before the recovery point');
});
test('actual READY commit resamples/cancels after metrics callbacks, without a later await gap',async t=>{
 const h=await startup(t),original=h.proof.metrics;let committing=0;
 h.page.renderers[0].renderer.metrics=()=>{if(h.metrics().startup_presentation?.phase==='committing'&&++committing===1)h.page.leave();return original();};
 await h.frame();assert.equal(committing>0,true);assert.equal(h.error(),undefined);assert.equal(h.counts().made,0);assert.equal(h.ready().length,0);
});
test('actual ordinary and checked startup wait for delayed UI pictures without polling RAF or starting simulation',async t=>{
 for(const checked of [false,true]){
  let resolve;const pending=new Promise(yes=>{resolve=yes;});
  const h=await startup(t,{checked,picture:()=>pending,assets:[{id:'texture://only',kind:'texture2d',source:'only.png'}],
   world:{ui:{kind:'screen',id:'screen',node:'screen',children:[{kind:'image',id:'only',node:'only',asset:'texture://only',rect:{x:0,y:0,width:100,height:100}}]}}});
  const completed=()=>h.page.host.completion.snapshot().completed_draws,frames=h.page.time.requestAnimationFrame;let asked=0;
  globalThis.requestAnimationFrame=callback=>{asked++;return frames(callback);};
  assert.equal(h.counts().draws,1);assert.equal(completed(),0);assert.equal(h.ready().length,0);assert.equal(h.counts().made,0,'no scheduler or simulation before READY');
  await h.page.settle();assert.equal(asked,0,'asset wait schedules no polling RAF');
  resolve({naturalWidth:16,naturalHeight:16,width:16,height:16});await h.page.settle();
  assert.equal(h.counts().draws,2);assert.equal(h.ready().length,0);
  await h.frame();assert.equal(h.error(),undefined);assert.equal(h.ready().length,1);assert.equal(h.counts().starts,1);assert.equal(completed(),2);
 }
});
test('startup never treats an unknown renderer outcome as a completed presentation',async t=>{
 const h=await startup(t,{checked:false,draw:()=>({status:'unknown'})});await h.page.settle();
 assert.match(h.error(),/PLAYER_COMPLETION_CONTRACT_MISSING/);assert.equal(h.ready().length,0);assert.equal(h.counts().made,0);
});
test('pointer entry at the final RAF barrier cannot READY a newly required pending cursor',async t=>{
 let visible=false,loaded=false,resolve;const pending=new Promise(yes=>{resolve=yes;});
 const h=await startup(t,{checked:false,cursorOutcome:()=>visible&&!loaded?DRAW_SKIPPED.cursor_assets_pending:DRAW_COMPLETED,cursorReady:()=>visible&&!loaded?pending:Promise.resolve()});
 const {completion}=h.page.host;assert.equal(completion.snapshot().completed_draws,2);
 await h.frame(()=>{visible=true;});assert.equal(h.ready().length,0);assert.equal(h.counts().made,0);assert.equal(completion.outcome(),DRAW_SKIPPED.cursor_assets_pending);
 await h.frame();const {draws}=h.counts();await h.frame();assert.equal(h.counts().draws,draws,'newly required assets wait without polling');assert.equal(h.ready().length,0);
 loaded=true;resolve();await h.page.settle();for(let i=0;i<4&&!h.ready().length;i++)await h.frame();
 assert.equal(h.error(),undefined);assert.equal(h.ready().length,1);assert.equal(h.counts().starts,1);
});

test('Game.start save changes are persisted exactly once before READY, including private encoded publications',async t=>{
 for(const checked of [false,true]){
  const publication=createSavePublication('{"large":"'+'x'.repeat(112*1024)+'","coins":2}');
  const h=await startup(t,{checked,saved:'{"coins":1}',savePayload:publication.value,publication});
  assert.equal(h.writes.length,0);assert.equal(h.ready().length,0);
  await h.frame();assert.equal(h.error(),undefined);
  assert.deepEqual(h.writes,[{key:'unone-player:/:page',text:publication.text,ready:false}]);assert.deepEqual(h.save.payload,publication.value);assert.equal(h.counts().starts,1);
  const snapshot=attachSavePublication({world:{frame:0},save_payload:publication.value},publication),stringify=JSON.stringify;let saveEncodes=0;
  try{JSON.stringify=(value,...args)=>{if(value===publication.value)saveEncodes++;return stringify(value,...args);};for(let i=0;i<120;i++)h.save.write(snapshot);}
  finally{JSON.stringify=stringify;}
  assert.equal(saveEncodes,0,'unchanged granted publications never stringify their payload');assert.equal(h.writes.length,1,'unchanged granted publications never rewrite storage');
  for(const text of ['{"coins":9}','null']){
   const next=createSavePublication(text),changed=attachSavePublication({world:{frame:0},save_payload:next.value},next);h.save.write(changed);h.save.write(changed);
   assert.equal(h.writes.at(-1).text,text);assert.deepEqual(h.save.payload,next.value);
  }
  assert.equal(h.writes.length,3,'changed and cleared payloads each write exactly once');
 }
});

test('a startup storage failure preserves the persisted marker and prevents READY/scheduler creation',async t=>{
 for(const checked of [false,true]){
  const h=await startup(t,{checked,saved:'{"coins":1}',savePayload:{coins:2},storageError:Error('storage quota denied')});
  await h.frame();
  assert.equal(h.error(),'storage quota denied');assert.deepEqual(h.save.payload,{coins:1});assert.equal(h.writes.length,0);
  assert.equal(h.ready().length,0);assert.equal(h.counts().made,0);assert.equal(h.counts().starts,0);assert.equal(h.screen().state,'failed');
 }
});

test('restarting while paused persists new Game.start contents without waiting for a tick',async t=>{
 let panel=null,loads=0;const writes=[];
 const source=fs.readFileSync(new URL('../player/main.js',import.meta.url),'utf8').replace('const createProfileWindow=()=>null,createDeveloper=()=>null;',"import {createDeveloper} from '../developer/main.js';\nconst createProfileWindow=()=>null;");
 const page=await openPlayer({world:()=>({}),source,storage:{getItem:()=>'{"coins":1}',setItem:(key,text)=>writes.push({key,text})},
  modules:{'../developer/main.js':()=>({createDeveloper:()=>({connect:tools=>{panel=tools;},failed(){}})})},
  answer:({kind},{steps})=>{if(kind==='load'){steps.push('load');return {world:{frame:0,entities:{}},save_payload:{coins:++loads}};}}});
 t.after(page.dispose);
 await page.opened();assert.deepEqual(writes,[]);
 await panel.setPaused(true);page.window.getComputedStyle=()=>({paddingLeft:'40px',paddingTop:'0px',paddingRight:'30px',paddingBottom:'0px'});
 page.steps.length=0;await panel.restart();
 assert.deepEqual(page.steps,['prepare','load'],'scene image preparation completes before the restarted Core load');
 const [first,again]=page.commands.filter(({kind})=>kind==='load');
 assert.deepEqual([...again.payload.viewport_safe_area],[4,0,3,0]);assert.equal(again.payload.restored_save.coins,1);
 assert.notEqual(again.seed,undefined);assert.notEqual(again.seed,first.seed,'restart starts a new session seed');
 assert.deepEqual(writes,[{key:'unone-player:/:page',text:'{"coins":2}'}]);assert.equal(panel.getPaused(),true);
});

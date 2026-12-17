// The development player's connection to the page: what it answers when the game never started, and pictures that wait for their images.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createDeveloper} from './main.js';

// Only what connect() touches: a canvas to read back.
function page(){
 const canvas={width:800,height:400},read=[];
 const saved={};const globals={window:{addEventListener(){}},navigator:{},PerformanceObserver:class{observe(){}},
  document:{querySelector:()=>canvas,createElement:()=>({getContext:()=>({drawImage:(...args)=>read.push(args)}),toDataURL:()=>'data:image/png;base64,AA=='})}};
 for(const [key,value]of Object.entries(globals)){saved[key]=Object.getOwnPropertyDescriptor(globalThis,key);Object.defineProperty(globalThis,key,{value,configurable:true,writable:true});}
 const levels=['log','info','warn','error'].map(level=>[level,console[level]]);
 return {read,restore(){for(const [level,original]of levels)console[level]=original;for(const [key,descriptor]of Object.entries(saved))if(descriptor)Object.defineProperty(globalThis,key,descriptor);else delete globalThis[key];}};
}
function host(draws,images){let drawn=0;const list={loading:[],failed:[],...images};return {get drawn(){return drawn;},draw(){const outcome=draws[Math.min(drawn++,draws.length-1)];if(outcome==='completed')list.loading=[];return {status:outcome};},
 getSnapshot:()=>({world:{frame:9},observation_digest:'d'}),getPaused:()=>true,getStats:()=>null,getRendererImages:()=>list,getUiReport:()=>({backend:'three.js',assets:[{id:'texture://panel',state:'ready'}],diagnostics:[]})};}

test('a project that never starts still answers, with why',async()=>{
 const p=page();try{
  const developer=createDeveloper({panel(){}});
  assert.equal(window.unoneDeveloper,undefined,'pages wait for it to appear before they drive the game');
  const rejected=Object.assign(Error('HOST_PROJECT_REJECTED: SCENE_INVALID'),{result:{diagnostic:{code:'SCENE_INVALID',explanation:'unknown field `erosion_keys`'}}});
  developer.failed(rejected,null);developer.failed(Error('UI_DISPOSED'),null);
  const [diagnostic]=(await window.unoneDeveloper.request({method:'screenshot'})).diagnostics;
  assert.equal(diagnostic.code,'PLAYER_STOPPED');assert.match(diagnostic.explanation,/stopped while starting: SCENE_INVALID: unknown field `erosion_keys`\. Nothing ticks/);
  assert.match(diagnostic.explanation,/still answer: describe, status, console, network, journal\.$/,'there is no frame to read');
  const {value}=await window.unoneDeveloper.request({method:'status'});assert.deepEqual([value.state,value.frame,value.cause.code],['stopped',null,'SCENE_INVALID']);
  for(const method of ['describe','console','network','journal'])assert.equal((await window.unoneDeveloper.request({method})).ok,true,method);
  for(const method of ['hierarchy','observations','assets'])assert.equal((await window.unoneDeveloper.request({method})).diagnostics[0].code,'PLAYER_STOPPED',method);
 }finally{p.restore();}
});
test('a page the browser does not draw says so while the game waits for its first frame',async()=>{
 const p=page(),label={textContent:'Preparing first frame…'},warned=[];
 document.querySelector=()=>label;globalThis.requestAnimationFrame=()=>1;console.warn=text=>warned.push(text);
 try{
  const developer=createDeveloper({panel(){}});
  await new Promise(done=>setTimeout(done,3000));
  assert.match(label.textContent,/browser is not drawing this page/);assert.deepEqual(warned.map(text=>text.split(':')[0]),['UNONE_PAGE_NOT_DRAWN']);
  developer.failed(Error('done'),null);await new Promise(done=>setTimeout(done,500));
 }finally{delete globalThis.requestAnimationFrame;p.restore();}
});
test('status names images that waste memory, and the next picture says it once',async()=>{
 const p=page(),warned=[];console.warn=text=>warned.push(text);try{
  const image={id:'texture://plume',bytes:2048*2048*4,copies:1,width:2048,height:2048,drawn_width:256,drawn_height:256,larger_by:8,seen_frames:20,drawn_in:['world'],through_shader:false},report={measured_frames:20,images:[image]},fit={start(){},report:()=>report};
  const value=host(['completed']);const developer=createDeveloper({panel(){}});developer.connect({...value,getImageFit:()=>fit});
  const codes=async method=>(await window.unoneDeveloper.request({method})).diagnostics.map(d=>d.code);
  assert.deepEqual(await codes('status'),[],'nothing was measured yet');
  await new Promise(done=>setTimeout(done,5200));
  assert.match(warned[0],/^IMAGES_LARGER_THAN_DRAWN: /);
  assert.deepEqual([await codes('screenshot'),await codes('screenshot'),await codes('status'),await codes('status')],[['IMAGES_LARGER_THAN_DRAWN'],[],['IMAGES_LARGER_THAN_DRAWN'],['IMAGES_LARGER_THAN_DRAWN']]);
  assert.deepEqual((await window.unoneDeveloper.request({method:'images'})).value,report);
 }finally{p.restore();}
});
test('the console keeps what an error said, not an empty object',async()=>{
 const p=page();try{
  console.warn=()=>{};
  const developer=createDeveloper({panel(){}});developer.connect({...host(['completed']),coreRequest:async()=>({logs:[]})});
  const said=()=>window.unoneDeveloper.request({method:'console'}).then(r=>r.value.browser.map(m=>m.message));
  console.warn('loading',Error(JSON.stringify({diagnostic:{code:'LUAU_RUNTIME_ERROR',explanation:'runtime error: boom'}})));console.warn(TypeError('plain'));
  const [engine,plain]=await said();assert.equal(engine,'loading LUAU_RUNTIME_ERROR: boom');assert.match(plain,/TypeError: plain/);
 }finally{p.restore();}
});
test('status says how fast the game runs, so waiting is not mistaken for time passing',async()=>{
 const p=page();try{
  const developer=createDeveloper({panel(){}});let frame=100,paused=false;
  developer.connect({...host(['completed']),getSnapshot:()=>({world:{frame}}),getPaused:()=>paused});
  const rate=async()=>(await window.unoneDeveloper.request({method:'status'})).value.ticks_per_second;
  assert.equal(await rate(),null,'nothing measured yet');
  await new Promise(done=>setTimeout(done,600));frame+=6;
  const slow=await rate();assert.equal(slow>=5&&slow<=10,true,`6 ticks in about 0.6 s: ${slow}`);
  paused=true;assert.equal(await rate(),null,'a paused game has no speed');
  paused=false;frame=0;assert.equal(await rate(),null,'a restart measures afresh');
 }finally{p.restore();}
});
test('a picture waits for images the frame asks for, draws again, and then reads back',async()=>{
 const p=page();try{
  const developer=createDeveloper({panel(){}}),h=host(['skipped','skipped','completed'],{loading:['texture://wolf']});developer.connect(h);
  const {ok,value,diagnostics}=await window.unoneDeveloper.request({method:'screenshot',max_width:400});
  assert.equal(ok,true);assert.deepEqual(diagnostics,[]);assert.equal(value.complete,true);assert.deepEqual(value.images,{loading:[],failed:[]});
  assert.equal(value.includes_ui,true,'the official player draws UI inside the game canvas');assert.deepEqual([value.width,value.height],[400,200]);
  assert.equal(h.drawn>=3,true);assert.equal(p.read.length,1,'one readback, after the last draw');
 }finally{p.restore();}
});
test('a picture stops waiting at its limit, or at once when all that is missing failed',async()=>{
 const p=page();try{
  const developer=createDeveloper({panel(){}});const slow=host(['skipped'],{loading:['texture://wolf']});developer.connect(slow);
  const late=await window.unoneDeveloper.request({method:'screenshot',wait_ms:40});
  assert.equal(late.value.complete,false);assert.deepEqual(late.value.images.loading,['texture://wolf']);assert.equal(late.value.waited_ms>=40&&late.value.waited_ms<2000,true);
  assert.equal(late.diagnostics[0].code,'SCREENSHOT_INCOMPLETE');
 }finally{p.restore();}
 const q=page();try{
  const developer=createDeveloper({panel(){}}),h=host(['skipped'],{failed:[{id:'texture://palm',error:'IMAGE_LOAD_FAILED'}]});developer.connect(h);
  const broken=await window.unoneDeveloper.request({method:'screenshot'});
  assert.equal(h.drawn,1);assert.equal(broken.value.waited_ms<1000,true);assert.match(broken.diagnostics[0].explanation,/texture:\/\/palm \(IMAGE_LOAD_FAILED\)/);
 }finally{q.restore();}
});

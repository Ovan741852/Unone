import test from 'node:test';
import assert from 'node:assert/strict';
import {validateCursor,cursorRect,createUiCursorHost} from './ui-cursor.mjs';
const image={kind:'image',asset:'texture://point',width:17,height:19,hotspot_x:3,hotspot_y:5,filter:'nearest'};

function surface(){
 const handlers=new Map(),calls=[];const style={cursor:'crosshair'};
 const target={width:1280,height:720,style,getBoundingClientRect:()=>({left:10,top:20,width:640,height:360}),
  addEventListener:(name,fn)=>handlers.set(name,fn),removeEventListener:(name)=>handlers.delete(name)};
 const context={clearRect:(...a)=>calls.push(['clear',...a]),drawImage:(...a)=>calls.push(['draw',...a]),imageSmoothingEnabled:true};
 const layer={width:0,height:0,style:{},getContext:()=>context};
 const focusHandlers=new Map();
 const focus={addEventListener:(name,fn)=>focusHandlers.set(name,fn),removeEventListener:(name)=>focusHandlers.delete(name)};
 const emit=(x,y,type='mouse')=>handlers.get('pointermove')?.({clientX:x,clientY:y,pointerType:type});
 return {target,layer,context,calls,handlers,focus,focusHandlers,emit};
}

test('strict shape and explicit default/hidden/image',()=>{
 assert.equal(validateCursor(null).kind,'default');assert.deepEqual(validateCursor(image),image);
 for(const bad of [{kind:'hand'},{kind:'hidden',asset:'x'},{...image,width:0},{...image,width:17.5},
  {...image,hotspot_y:19},{...image,hotspot_x:-1},{...image,width:513},{...image,filter:'cubic'},
  {...image,unknown:true},{...image,asset:''},{...image,width:NaN},{...image,rotation:NaN},{...image,size:.4},{...image,size:26},{...image,size:null},{...image,scale_x:4.5},{...image,offset_y:-513},
  {...image,source:null},{...image,source:{x:0,y:0,width:0,height:9}},{...image,source:{x:-1,y:0,width:4,height:9}},{kind:'hidden',rotation:1}])assert.throws(()=>validateCursor(bad),/UI_CURSOR_INVALID/);
});

test('drawing-buffer hotspot and nearest pixels have no implicit CSS unit conversion',()=>{
 assert.deepEqual(cursorRect(image,{x:128,y:80}),{x:125,y:75,width:17,height:19});
});

test('host uses true pointer/CSS mapping and paints last on passive overlay',async()=>{
 const f=surface(),bitmap={width:17,height:19};
 const host=createUiCursorHost({...f,loadImage:async()=>bitmap,onError:error=>{throw error;}});
 host.update(image);f.emit(74,60);await Promise.resolve();host.render();
 assert.equal(f.target.style.cursor,'none');assert.equal(f.context.imageSmoothingEnabled,false);
 assert.deepEqual(f.calls.filter(c=>c[0]==='draw').at(-1),['draw',bitmap,0,0,17,19],'the layer holds the picture alone');
 assert.equal(f.layer.style.transformOrigin,'3px 5px');assert.equal(f.layer.style.transform,'translate(71px,55px) scale(0.5,0.5) rotate(0rad) scale(1,1)','the hotspot is at the pointer');
 assert.equal(f.layer.style.display,'block');assert.equal(f.layer.style.imageRendering,'pixelated');
 assert.equal(host.report().visible,true);assert.deepEqual(host.report().rect,{x:125,y:75,width:17,height:19});assert.equal(f.layer.style.pointerEvents,'none');
 host.dispose();assert.equal(f.target.style.cursor,'crosshair');assert.equal(f.handlers.size,0);
});

test('outside/blur/touch/default restore host cursor and never inject input',async()=>{
 const f=surface(),host=createUiCursorHost({...f,loadImage:async()=>({}),onError:error=>{throw error;}});
 host.update(image);f.emit(74,60);await Promise.resolve();host.render();
 f.emit(-1,60);assert.equal(f.target.style.cursor,'crosshair');assert.equal(host.report().visible,false);
 f.emit(74,60);f.focusHandlers.get('blur')();assert.equal(f.target.style.cursor,'crosshair');
 f.emit(74,60,'touch');assert.equal(host.report().visible,false);
 host.update({kind:'hidden'});f.emit(74,60);assert.equal(f.target.style.cursor,'none');
 host.update({kind:'default'});assert.equal(f.target.style.cursor,'crosshair');host.dispose();
});

test('late image load cannot revive a cleared/replaced cursor',async()=>{
 const f=surface();let resolve;const pending=new Promise(r=>{resolve=r;});
 const host=createUiCursorHost({...f,loadImage:()=>pending,onError:error=>{throw error;}});
 host.update(image);f.emit(74,60);host.update({kind:'default'});resolve({});await Promise.resolve();host.render();
 assert.equal(f.target.style.cursor,'crosshair');assert.equal(host.report().visible,false);
 assert.equal(f.calls.some(c=>c[0]==='draw'),false);host.dispose();
});

test('invalid declaration is atomic and resize uses current pixel geometry',async()=>{
 const f=surface(),host=createUiCursorHost({...f,loadImage:async()=>({}),onError:error=>{throw error;}});
 host.update(image);f.emit(74,60);await Promise.resolve();assert.throws(()=>host.update({...image,height:0}));
 f.target.width=2560;f.target.height=1440;f.emit(74,60);host.render();
 assert.match(f.layer.style.transform,/scale\(0.25,0.25\) rotate/,'twice as many pixels in the same page: half as large on it');
 assert.equal(host.report().mode,'image');assert.equal(host.report().rect.x,253);host.dispose();
});
test('the overlay is as large as the picture, and holds a buffer only while an image cursor is drawn on it',async()=>{
 const f=surface();f.layer.width=300;f.layer.height=150; // a fresh canvas element
 const host=createUiCursorHost({...f,loadImage:async()=>({}),onError:error=>{throw error;}});
 assert.deepEqual([f.layer.width,f.layer.height],[1,1],'nothing drawn yet: no buffer');
 f.emit(74,60);host.render();
 assert.deepEqual([f.layer.width,f.layer.height],[1,1],'the default cursor never mirrors the 1280x720 target');
 host.update({kind:'hidden'});f.emit(74,60);assert.deepEqual([f.layer.width,f.layer.height],[1,1],'nor does a hidden cursor');
 host.update(image);f.emit(74,60,'touch');await Promise.resolve();host.render();
 assert.deepEqual([f.layer.width,f.layer.height],[1,1],'nor a touch pointer (no cursor on a phone)');
 f.emit(74,60);await Promise.resolve();host.render();
 assert.deepEqual([f.layer.width,f.layer.height],[17,19],'an image cursor drawn: its own size, however large the target');
 assert.equal(host.report().rect.x,125);
 f.target.getBoundingClientRect=()=>({left:10,top:20,width:0,height:0});f.target.width=4800;f.target.height=1200;host.render();
 assert.equal(f.layer.style.display,'none','a target with no layout (hidden) shows none');assert.deepEqual([f.layer.width,f.layer.height],[17,19]);
 host.update({kind:'default'});assert.deepEqual([f.layer.width,f.layer.height],[1,1]);host.dispose();
});

test('completion waits only for a visible requested custom cursor and reports failed artwork',async()=>{
 const f=surface();let resolve;const pending=new Promise(yes=>{resolve=yes;});
 const errors=[],host=createUiCursorHost({...f,loadImage:()=>pending,onError:error=>errors.push(error)});
 assert.equal(host.update(image).status,'completed','no pointer requires no cursor paint');f.emit(74,60);
 assert.equal(host.update(image).reason,'cursor_assets_pending');f.emit(-1,60);assert.equal(host.update(image).status,'completed');f.emit(74,60);
 resolve({width:17,height:19});await Promise.resolve();assert.equal(host.update(image).status,'completed');host.dispose();
 const failed=surface(),bad=createUiCursorHost({...failed,loadImage:()=>Promise.reject(Error('cursor unavailable')),onError:error=>errors.push(error)});
 failed.emit(74,60);bad.update(image);await Promise.resolve();await Promise.resolve();assert.equal(bad.update(image).reason,'cursor_diagnostics');assert.equal(errors.length,1);bad.dispose();
});
test('cursor readiness waits for current visible artwork, ignores retired loads and rejects disposal',async()=>{
 const f=surface(),loads=new Map(),host=createUiCursorHost({...f,loadImage:id=>new Promise(resolve=>loads.set(id,resolve)),onError() {}});
 f.emit(74,60);host.update(image);let settled=false;const waiting=host.ready().then(()=>settled=true);await Promise.resolve();assert.equal(settled,false);
 host.update({...image,asset:'texture://new'});loads.get(image.asset)({width:17,height:19});await Promise.resolve();assert.equal(settled,false,'retired artwork cannot unblock current cursor');
 loads.get('texture://new')({width:17,height:19});await waiting;assert.equal(settled,true);
 host.update({...image,asset:'texture://pending'});const cancelled=assert.rejects(host.ready(),/UI_CURSOR_DISPOSED/);host.dispose();await cancelled;
});
test('broker-ready cursor paints synchronously and unchanged declarations reuse one lease',()=>{
 const f=surface(),bitmap={width:17,height:19,close(){throw Error('shared image closed');}};let acquired=0,released=0;
 const broker={acquire(id){assert.equal(id,image.asset);acquired++;return{state:'ready',image:bitmap,error:null,promise:Promise.resolve(bitmap),release(){released++;}};}};
 const host=createUiCursorHost({...f,getImageAssets:()=>broker,loadImage(){throw Error('duplicate legacy loader');},onError:error=>{throw error;}});f.emit(74,60);
 assert.equal(host.update(image).status,'completed');assert.equal(f.calls.filter(c=>c[0]==='draw').at(-1)[1],bitmap);host.update({...image,filter:'linear'});assert.equal(acquired,1);assert.equal(host.report().shared_image_leases,1);
 assert.throws(()=>host.update({...image,width:0}),/UI_CURSOR_INVALID/);assert.equal(released,0,'invalid declaration must not retire the current owner');host.update({kind:'default'});assert.equal(released,1);host.dispose();assert.equal(released,1);
});
test('broker cursor changes/invalidation/disposal release their generations and ignore late completions',async()=>{
 const f=surface(),entries=new Map(),leases=[],errors=[];
 const broker={acquire(asset){let state=entries.get(asset);if(!state){let resolve;const promise=new Promise(done=>{resolve=done;});state={state:'loading',image:null,promise,resolve};entries.set(asset,state);}let released=false;const lease={get state(){return released?'error':state.state;},get image(){return released?null:state.image;},get error(){return released?Error('released'):null;},promise:state.promise,releases:0,release(){if(released)return;released=true;lease.releases++;}};leases.push(lease);return lease;}};
 const host=createUiCursorHost({...f,getImageAssets:()=>broker,onError:e=>errors.push(e)});f.emit(74,60);assert.equal(host.update(image).reason,'cursor_assets_pending');
 host.update({...image,asset:'texture://new'});assert.equal(leases[0].releases,1);const old=entries.get(image.asset);old.image={};old.state='ready';old.resolve(old.image);await Promise.resolve();await Promise.resolve();assert.equal(f.calls.filter(c=>c[0]==='draw').length,0,'retired image cannot paint current cursor');
 const next=entries.get('texture://new'),bitmap={width:17,height:19,close(){throw Error('shared close');}};next.image=bitmap;next.state='ready';next.resolve(bitmap);await Promise.resolve();assert.equal(host.render().status,'completed');
 assert.equal(host.invalidateAssets().status,'completed','broker cached ready generation reattaches synchronously');assert.equal(leases[1].releases,1);assert.equal(leases.length,3);host.dispose();host.dispose();assert.equal(leases[2].releases,1);assert.deepEqual(errors,[]);
});
test('broker errors are synchronous diagnostics and disposed pending leases cannot revive the cursor',async()=>{
 const f=surface(),errors=[],error=Error('cursor shared failure');let released=0;
 const failedBroker={acquire(){return{state:'error',image:null,error,promise:Promise.reject(error),release(){released++;}};}};
 const host=createUiCursorHost({...f,getImageAssets:()=>failedBroker,onError:e=>errors.push(e)});f.emit(74,60);assert.equal(host.update(image).reason,'cursor_diagnostics');await assert.rejects(host.ready(),/UI_CURSOR_ASSET_FAILED/);assert.equal(errors.length,1);host.dispose();assert.equal(released,1);
 const g=surface();let resolve;const pending=new Promise(done=>{resolve=done;}),lease={state:'loading',image:null,promise:pending,release(){released++;}},pendingBroker={acquire:()=>lease},other=createUiCursorHost({...g,getImageAssets:()=>pendingBroker,onError:e=>errors.push(e)});g.emit(74,60);other.update(image);other.dispose();resolve({width:17,height:19});await Promise.resolve();await Promise.resolve();assert.equal(g.calls.filter(c=>c[0]==='draw').length,0);assert.equal(released,2);
});
test('an unchanged cursor reads layout once per change and clears nothing it did not draw',()=>{
 const f=surface();let reads=0;const box=f.target.getBoundingClientRect;f.target.getBoundingClientRect=()=>{reads++;return box();};
 const host=createUiCursorHost({...f,loadImage:()=>new Promise(()=>{})});
 for(let i=0;i<600;i++)host.update({kind:'default'});
 assert.equal(reads,1,'600 unchanged frames read the layout once');
 assert.equal(f.calls.filter(c=>c[0]==='clear').length,0,'a layer with nothing drawn is not cleared');
 f.focusHandlers.get('resize')();host.update({kind:'default'});assert.equal(reads,2,'a window resize reads it again');
 f.focusHandlers.get('scroll')();host.update({kind:'default'});assert.equal(reads,3,'so does a scroll');
 f.target.width=2560;host.update({kind:'default'});assert.equal(reads,4,'and a new drawing buffer');
 host.update({kind:'default'});assert.equal(reads,4);
 host.dispose();assert.equal(f.focusHandlers.has('resize'),false);assert.equal(f.focusHandlers.has('scroll'),false);
});
test('a pose turns and stretches the layer around the hotspot and draws nothing anew',async()=>{
 const f=surface(),bitmap={width:64,height:128},host=createUiCursorHost({...f,loadImage:async()=>bitmap,onError:error=>{throw error;}}),draws=()=>f.calls.filter(c=>c[0]==='draw');
 const sheet={...image,filter:'linear',source:{x:0,y:64,width:64,height:64}};
 host.update(sheet);f.emit(74,60);await Promise.resolve();host.render();
 assert.deepEqual(draws(),[['draw',bitmap,0,64,64,64,0,0,17,19]]);assert.equal(f.layer.style.imageRendering,'auto');
 for(let i=1;i<=60;i++){host.update({...sheet,rotation:i/60,scale_x:1.25,scale_y:-.5});f.emit(74+i,60);}
 assert.equal(draws().length,1,'sixty poses at sixty places: one drawing');
 assert.equal(f.layer.style.transform,'translate(131px,55px) scale(0.5,0.5) rotate(1rad) scale(1.25,-0.5)');
 host.update({...sheet,source:{x:0,y:0,width:64,height:64}});assert.deepEqual(draws().at(-1),['draw',bitmap,0,0,64,64,0,0,17,19],'another part of the sheet is drawn once');
 host.update({...sheet,source:{x:0,y:0,width:64,height:64}});assert.equal(draws().length,2);host.dispose();
});
test('a part that is not in the picture is reported once and leaves the system pointer',async()=>{
 const f=surface(),errors=[],host=createUiCursorHost({...f,loadImage:async()=>({width:64,height:64}),onError:error=>errors.push(error.message)});
 const beyond={...image,source:{x:32,y:0,width:64,height:64}};
 host.update(beyond);f.emit(74,60);await Promise.resolve();
 for(let i=0;i<5;i++)assert.equal(host.update(beyond).reason,'cursor_diagnostics');
 assert.equal(errors.length,1);assert.match(errors[0],/UI_CURSOR_SOURCE_BOUNDS: 32 0 64 64 is not in texture:\/\/point \(64x64\)/);
 assert.equal(f.target.style.cursor,'crosshair');assert.equal(host.report().visible,false);
 assert.equal(host.update(image).status,'completed');assert.equal(f.target.style.cursor,'none');host.dispose();
});
test('a picture stands on whole pixels of the screen',async t=>{
 const before=globalThis.devicePixelRatio;globalThis.devicePixelRatio=2;t.after(()=>{globalThis.devicePixelRatio=before;});
 const f=surface(),host=createUiCursorHost({...f,loadImage:async()=>({width:17,height:19}),onError:error=>{throw error;}});
 host.update(image);f.emit(74.3,60.1);await Promise.resolve();
 assert.match(f.layer.style.transform,/^translate\(71.5px,55px\)/);host.dispose();
});
test('a size in percent of the stage makes the picture as tall as that, drawn at the pixels it is seen with',async t=>{
 const before=globalThis.devicePixelRatio;globalThis.devicePixelRatio=1.5;t.after(()=>{globalThis.devicePixelRatio=before;});
 const f=surface(),bitmap={width:200,height:100},host=createUiCursorHost({...f,loadImage:async()=>bitmap,onError:error=>{throw error;}});
 const glove={...image,filter:'linear',width:200,height:100,hotspot_x:20,hotspot_y:10,size:10};
 host.update(glove);f.emit(90,80);await Promise.resolve();
 assert.deepEqual(host.report().rect,{x:160-14.4,y:120-7.2,width:144,height:72},'a tenth of 720 lines');
 assert.deepEqual([f.layer.width,f.layer.height],[108,54],'36 lines of the page are 54 of the screen');
 const [,x,y,across,down]=f.layer.style.transform.match(/^translate\((.+?)px,(.+?)px\) scale\((.+?),(.+?)\)/).map(Number);
 assert.equal(f.layer.style.transformOrigin,'11px 5px');assert.deepEqual([x+11,y+5],[90,80],'the hotspot, on a whole pixel, is at the pointer');
 assert.ok(Math.abs(across*108-72)<1e-9&&Math.abs(down*54-36)<1e-9,'and it is 72 by 36 on the page');
 f.target.getBoundingClientRect=()=>({left:10,top:20,width:1280,height:720});f.focusHandlers.get('resize')();host.render();
 assert.deepEqual([f.layer.width,f.layer.height],[216,108],'a larger window: a larger picture, drawn anew');
 assert.equal(f.calls.filter(c=>c[0]==='draw').length,2);host.dispose();
});
test('an offset moves the picture from the mouse and is not turned with it',async()=>{
 const f=surface(),host=createUiCursorHost({...f,loadImage:async()=>({width:17,height:19}),onError:error=>{throw error;}});
 host.update({...image,rotation:1,offset_x:8,offset_y:-4});f.emit(74,60);await Promise.resolve();
 assert.equal(f.layer.style.transform,'translate(75px,53px) scale(0.5,0.5) rotate(1rad) scale(1,1)');host.dispose();
});
test('a device without a mouse does not fetch the picture until one appears',async t=>{
 const before=globalThis.matchMedia;globalThis.matchMedia=query=>({matches:query!=='(any-hover: hover)'});t.after(()=>{globalThis.matchMedia=before;});
 const f=surface();let loads=0;const host=createUiCursorHost({...f,loadImage:async()=>{loads++;return {width:17,height:19};},onError:error=>{throw error;}});
 host.update(image);f.emit(74,60,'touch');assert.equal(host.update(image).status,'completed');assert.equal(loads,0);
 f.emit(74,60);await Promise.resolve();assert.equal(loads,1);assert.equal(host.report().visible,true);host.dispose();
});

import assert from 'node:assert/strict';
import test from 'node:test';
import {createUiPointerRouter} from './canvas-ui.mjs';
import {projectScreenPointer,worldFromPointer} from './webgpu-snapshot.js';
import {openControls,Target} from '../player/fixtures/controls.mjs';

const snapshot=(x=0,y=0,zoom=1)=>({world:{camera:{position:{x,y},view_height:900,zoom}},save_payload:null});
const canvas={clientWidth:1440,clientHeight:900,getBoundingClientRect:()=>({left:100,top:50,width:1440,height:900})};
const plain=value=>JSON.parse(JSON.stringify(value));

function harness({world=snapshot(),box=canvas,hits={}}={}){
 const target=Object.assign(new Target(),{hasPointerCapture:()=>false,setPointerCapture(){},releasePointerCapture(){}});
 Object.defineProperties(target,Object.getOwnPropertyDescriptors(box));
 const h=openControls({canvas:target,hits:Object.assign(hits,{view:world})}),frames=[];
 const event=(type,x,down,patch={})=>target.emit('pointer'+type,{pointerId:1,pointerType:'mouse',button:type==='move'?-1:0,buttons:down?1:0,clientX:x,clientY:500,...patch});
 return {...h,frames,event,at:percent=>100+1440*percent/100,look:value=>{hits.view=value;},tick:()=>frames.push(plain(h.controls.take().frame))};
}

test('screen reprojection shares DOM pointer mapping across camera position, zoom and aspect',()=>{
 const world=snapshot(80,-20,2);
 const screen={x:75,y:60};
 const direct=projectScreenPointer(canvas,screen,world);
 const dom=worldFromPointer(canvas,{clientX:1180,clientY:410},world);
 assert.deepEqual(direct,{x:260,y:25});
 assert.deepEqual(dom,direct);
 assert.deepEqual(projectScreenPointer({...canvas,clientWidth:900},screen,world),{x:192.5,y:25});
});

test('stationary mouse stays ahead of a following camera on consecutive fixed ticks',async()=>{
 const {frames,tick,event,input,look}=harness();
 event('down',910,true);
 input.setHeld('KeyD',true);
 // At the original camera this physical point was only 90 units to the right.
 // Moving the camera 143 units used to put that stale world point behind it.
 look(snapshot(143));
 await tick();
 assert.deepEqual(frames[0].pointer,{position:{x:233,y:0},screen_position:{x:56.25,y:50},down:true});
 assert.deepEqual(frames[0].actions,{KeyD:true});
 look(snapshot(147));
 await tick();
 assert.equal(frames[1].pointer.position.x,237);
 assert.equal(frames[1].pointer.down,true);
});

test('a canvas box that collapses mid-gesture maps the release through its last box: press and release both reach the game',async()=>{
 let rect={left:100,top:50,width:1440,height:900};
 const box={clientWidth:1440,clientHeight:900,getBoundingClientRect:()=>rect};
 // Before the canvas ever had a box there is no position: nothing is sampled.
 rect={left:0,top:0,width:0,height:0};
 const {frames,tick,event,input}=harness({box});
 event('down',820,true);event('up',820,false);
 assert.equal(input.pendingPointerFrames.length,0);
 rect={left:100,top:50,width:1440,height:900};
 event('down',820,true);
 rect={left:100,top:50,width:0,height:0};
 event('up',820,false);
 event('down',820,true,{button:2,buttons:2});event('up',820,false,{button:2});
 await tick();await tick();
 assert.deepEqual(frames.map(frame=>frame.pointer.down),[true,false]);
 assert.deepEqual(frames.map(frame=>frame.pointer.screen_position),[{x:50,y:50},{x:50,y:50}]);
 assert.equal(frames.every(frame=>[frame.pointer.position.x,frame.pointer.position.y].every(Number.isFinite)),true);
});

test('camera reprojection preserves consumed pointer edge order and each edge screen location',async()=>{
 const {frames,tick,event,at,look}=harness();
 event('down',at(65),true);event('up',at(75),false);
 look(snapshot(70));
 await tick();await tick();await tick();
 assert.deepEqual(frames.map(frame=>frame.pointer.down),[true,false,false]);
 assert.deepEqual(frames.map(frame=>frame.pointer.position.x),[286,430,430]);
 assert.deepEqual(frames.map(frame=>frame.pointer.screen_position.x),[65,75,75]);
});

test('releaseAll cannot restore a pressed button or queued pointer edge during reprojection',async()=>{
 const {frames,tick,event,at,look,input}=harness();
 event('down',at(65),true);
 input.setHeld('KeyD',true);
 input.releaseAll();
 look(snapshot(70));
 await tick();await tick();
 assert.deepEqual(frames.map(frame=>frame.pointer.down),[false,false]);
 assert.deepEqual(frames.map(frame=>frame.actions),[{},{}]);
 assert.equal(frames[0].pointer.position.x,286);
});

test('default pointer stays untouched until a routed physical world event exists',async()=>{
 const {frames,tick,event}=harness({world:snapshot(70)});
 await tick();
 assert.deepEqual(frames[0].pointer.position,{x:0,y:0});
 event('move',910,false);
 await tick();
 assert.deepEqual(frames[1].pointer.position,{x:160,y:0});
});

test('developer manual world input bypasses projection and does not drain browser edges',async()=>{
 const {controls,frames,tick,event,at,look,input}=harness();
 event('down',at(65),true);
 look(snapshot(70));
 const manual={actions:{Replay:true},pointer:{position:{x:-10,y:23},down:true}};
 controls.overrideNext(manual);
 await tick();
 assert.deepEqual(frames[0],manual);
 assert.equal(input.pendingPointerFrames.length,1);
 await tick();
 assert.equal(frames[1].pointer.position.x,286);
 assert.equal(frames[1].pointer.down,true);
});

test('official player routes complete slider streams into semantic frames without world pointer edges',()=>{
 let h=null;
 const router=createUiPointerRouter({onSlider:event=>h.input.queueSliderInteraction(event)});
 router.setTree({children:[{kind:'slider',id:'volume',action:'Volume',rect:{x:20,y:40,width:60,height:20},drag:{axis:'horizontal',reverse:false,enabled:true,track_rect:{x:25,y:45,width:50,height:2},hit_rect:{x:20,y:40,width:60,height:20}}}]});
 h=harness({hits:router});const {input}=h;
 const event=(x,y,pointerId=4)=>({pointerId,clientX:100+x/100*1440,clientY:50+(100-y)/100*900,buttons:1});
 const listeners={get:type=>event=>h.canvas.emit(type,event)};
 listeners.get('pointerdown')(event(50,46));listeners.get('pointermove')(event(99,99));listeners.get('pointerup')(event(99,99));
 assert.deepEqual(input.consumeFrame().ui_sliders,{volume:{phase:'start',ratio:.5}});
 assert.deepEqual(input.consumeFrame().ui_sliders,{volume:{phase:'drag',ratio:1}});
 assert.deepEqual(input.consumeFrame().ui_sliders,{volume:{phase:'end',ratio:1}});
 assert.equal(input.pendingPointerFrames.length,0);assert.equal(input.pointer.down,false);
 listeners.get('pointerdown')(event(50,46));listeners.get('lostpointercapture')(event(50,46));
 assert.equal(input.consumeFrame().ui_sliders.volume.phase,'start');assert.equal(input.consumeFrame().ui_sliders.volume.phase,'cancel');
 router.setTree({children:[
  {kind:'slider',id:'volume',action:'Volume',rect:{x:20,y:40,width:60,height:20},drag:{axis:'horizontal',reverse:false,enabled:true,track_rect:{x:25,y:45,width:50,height:2},hit_rect:{x:20,y:40,width:60,height:20}}},
  {kind:'slider',id:'gain',action:'Gain',rect:{x:80,y:40,width:20,height:20},drag:{axis:'horizontal',reverse:false,enabled:true,track_rect:{x:82,y:45,width:16,height:2},hit_rect:{x:80,y:40,width:20,height:20}}},
 ]});
 listeners.get('pointerdown')(event(50,46));listeners.get('pointerdown')(event(90,46,5));input.consumeFrame();
 listeners.get('pointercancel')(event(90,46,5));listeners.get('pointermove')(event(75,46));
 assert.deepEqual(input.consumeFrame().ui_sliders,{gain:{phase:'cancel',ratio:.5},volume:{phase:'drag',ratio:1}});
 listeners.get('pointerup')(event(75,46));assert.equal(input.consumeFrame().ui_sliders.volume.phase,'end');
 listeners.get('pointerdown')(event(50,46));input.consumeFrame();
 listeners.get('pointerdown')(event(10,10,6));listeners.get('pointercancel')(event(10,10,6));
 assert.equal(input.consumeFrame().pointer.down,false);
 listeners.get('pointermove')(event(25,46));assert.equal(input.consumeFrame().ui_sliders.volume.phase,'drag');
 listeners.get('pointerup')(event(25,46));assert.equal(input.consumeFrame().ui_sliders.volume.phase,'end');
});

import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import vm from 'node:vm';
import {createPlaybackLifecycle} from '../player/playback-lifecycle.mjs';
import {createHostInput} from './host-input.js';

let helpers={};
try { helpers=await import('./player-input.js'); }
catch(error) { if(error.code!=='ERR_MODULE_NOT_FOUND')throw error; }
const source=readFileSync(new URL('../player/main.js',import.meta.url),'utf8');
const native=readFileSync(new URL('../../crates/unone-native-player/src/keyboard.rs',import.meta.url),'utf8').replace(/\r\n/g,'\n');
const keyAction=native.indexOf('fn key_action(');
const mappings=[...native.slice(keyAction,native.indexOf('\n}\n',keyAction))
  .matchAll(/KeyCode::(\w+)\s*=>\s*Some\("([^"]+)"\)/g)].map(m=>[m[1],m[2]]);

function harness() {
  const canvasEvents=new Map(),windowEvents=new Map(),input=createHostInput(),uiCalls=[],captures=new Set(),released=[];
  const context=vm.createContext({...helpers,input,snapshot:{},hasWorldPointer:false,audio:null,surface:null,scheduler:{setMode(){}},
    createPlaybackLifecycle,CustomEvent,startupAbort:new AbortController(),manualInput:null,publishPhysical(){},
    document:{hidden:false,addEventListener:(name,fn)=>windowEvents.set(name,fn)},frozen:false,orderedRouter:null,textInputs:{pointer:()=>false,routeKey:()=>false,suspend(){}},
    canvas:{getBoundingClientRect:()=>({left:0,top:0,width:200,height:100}),setPointerCapture:id=>captures.add(id),hasPointerCapture:id=>captures.has(id),
      releasePointerCapture:id=>{captures.delete(id);released.push(id);},addEventListener:(name,fn)=>canvasEvents.set(name,fn)},
    viewportChanged(){},
    window:{dispatchEvent(){},addEventListener:(name,fn)=>windowEvents.set(name,fn)},
    worldFromPointer:(_canvas,event)=>({x:event.clientX,y:event.clientY}),
    uiScroll:{pointer:(_e,kind)=>{uiCalls.push(kind);return false;},cancel(){}},
    uiInput:{view:{},hitTest:()=>null,pointer:()=>false,releaseAll(){}}});
  const route=source.slice(source.indexOf('function pointer(event,down,kind){'),source.indexOf("window.addEventListener('pageshow'"));
  assert.ok(route.startsWith('function pointer('));vm.runInContext(route,context);
  vm.runInContext('playback.start()',context);
  const visibility=({visible})=>{
    context.document.hidden=!visible;
    windowEvents.get('visibilitychange')();
    if(visible)vm.runInContext("playback.presented(playback.generation,'completed')",context);
  };
  const pointer=(kind,patch={})=>canvasEvents.get(kind)({pointerId:1,pointerType:'mouse',button:0,buttons:1,
    clientX:20,clientY:40,preventDefault(){},...patch});
  const key=(kind,code)=>windowEvents.get(kind)({code,preventDefault(){}});
  return {input,context,uiCalls,pointer,key,canvasEvents,windowEvents,captures,released,visibility};
}

test('actual official player physical keys match every current native action name',()=>{
  assert.equal(mappings.length,62);
  for(const [code,action] of mappings) {
    const h=harness();h.key('keydown',code);
    assert.equal(h.input.consumeFrame().actions[action],true,code+' -> '+action);
    h.key('keyup',code);assert.equal(h.input.consumeFrame().actions[action],undefined);
  }
});

test('development runner shares official neutral keyboard routing and tap buffering',()=>{
  const runner=readFileSync(new URL('../runner/main.js',import.meta.url),'utf8');
  const events=new Map(),input=createHostInput();
  const context=vm.createContext({...helpers,hostInput:input,
    window:{addEventListener:(name,fn)=>events.set(name,fn)}});
  const handlers=runner.slice(runner.indexOf('  window.addEventListener("keydown",'),runner.indexOf('  canvas.addEventListener("pointerdown",'));
  assert.ok(handlers.includes('routeBrowserKey'));
  vm.runInContext(handlers,context);
  for(const [code,action] of mappings){
    events.get('keydown')({code,preventDefault(){}});
    events.get('keyup')({code,preventDefault(){}});
    const frame=input.consumeFrame();
    assert.equal(frame.actions[action],true,code);
    for(const invented of ['Shoot','Accelerate','Save','Build','Roll','Battle']) assert.equal(frame.actions[invented],undefined);
    input.consumeFrame();
  }
});

test('short keyboard taps, chords and repeat preserve native per-action transition order',()=>{
  const h=harness();h.key('keydown','KeyW');h.key('keydown','KeyW');h.key('keyup','KeyW');
  h.key('keydown','KeyD');h.key('keyup','KeyD');
  const first=h.input.consumeFrame();assert.equal(first.actions.W,true);assert.equal(first.actions.D,true);
  assert.deepEqual(h.input.consumeFrame().actions,{});
  h.key('keydown','KeyW');h.key('keyup','KeyW');h.key('keydown','KeyW');h.key('keyup','KeyW');
  assert.equal(h.input.consumeFrame().actions.W,true);assert.equal(h.input.consumeFrame().actions.W,undefined);
  assert.equal(h.input.consumeFrame().actions.W,true);assert.equal(h.input.consumeFrame().actions.W,undefined);
});

test('secondary click queues MouseRight with press/release screen and never primary down',()=>{
  const h=harness();h.pointer('pointerdown',{button:2,buttons:2});
  h.pointer('pointerup',{button:2,buttons:0,clientX:180,clientY:70});
  const a=h.input.consumeFrame(),b=h.input.consumeFrame();
  assert.equal(a.pointer.down,false);assert.equal(a.actions.MouseRight,true);
  assert.deepEqual(a.pointer.screen_position,{x:10,y:60});
  assert.equal(b.pointer.down,false);assert.equal(b.actions.MouseRight,undefined);
  assert.equal(b.pointer.screen_position.x,90);assert.ok(Math.abs(b.pointer.screen_position.y-30)<1e-9);
});

test('secondary down/up bypass primary UI routing and cannot activate a UI control',()=>{
  const h=harness();h.pointer('pointerdown',{button:2,buttons:2});h.pointer('pointerup',{button:2,buttons:0});
  assert.deepEqual(h.uiCalls,[]);
});

test('pointer movement uses only primary buttons bit and preserves independent middle action',()=>{
  const h=harness();h.pointer('pointermove',{button:-1,buttons:2});
  assert.equal(h.input.consumeFrame().pointer.down,false);
  h.pointer('pointermove',{button:-1,buttons:3});assert.equal(h.input.consumeFrame().pointer.down,true);
  const m=harness();m.pointer('pointerdown',{button:1,buttons:4});
  const frame=m.input.consumeFrame();assert.equal(frame.pointer.down,false);assert.equal(frame.actions.MouseMiddle,true);assert.deepEqual(m.uiCalls,[]);
});

test('native primary edge priority defers secondary action and its coordinates together',()=>{
  const h=harness();h.pointer('pointerdown');h.pointer('pointerdown',{button:2,buttons:3,clientX:80});
  h.pointer('pointerup',{button:0,buttons:2,clientX:100});h.pointer('pointerup',{button:2,buttons:0,clientX:160});
  const frames=Array.from({length:4},()=>h.input.consumeFrame());
  assert.deepEqual(frames.map(f=>f.pointer.down),[true,false,false,false]);
  assert.deepEqual(frames.map(f=>!!f.actions.MouseRight),[false,false,true,false]);
  assert.deepEqual(frames.map(f=>f.pointer.screen_position.x),[10,50,40,80]);
});

test('focus loss releases held actions and discards pending physical and secondary taps',()=>{
  const h=harness();h.key('keydown','KeyW');h.pointer('pointerdown',{button:2,buttons:2});
  h.windowEvents.get('blur')();
  assert.deepEqual(h.input.consumeFrame().actions,{});assert.equal(h.input.pointer.down,false);
  h.key('keyup','KeyW');h.pointer('pointerup',{button:2,buttons:0});
  assert.deepEqual(h.input.consumeFrame().actions,{});
});

test('legacy release-all keeps a still-held primary up until a fresh pointerdown',()=>{
  const barriers={blur:h=>h.windowEvents.get('blur')(),hidden:h=>h.visibility({visible:false}),
    pause:h=>h.windowEvents.get('unone-host-pause')()};
  for(const [name,release] of Object.entries(barriers)) {
    const h=harness();h.pointer('pointerdown');
    assert.equal(h.input.consumeFrame().pointer.down,true,name);assert.deepEqual([...h.captures],[1],name);
    release(h);
    if(name!=='blur'){
      h.pointer('pointerdown',{clientX:120});h.key('keydown','KeyW');
      const held=h.input.consumeFrame();
      assert.equal(held.pointer.down,false);assert.deepEqual(held.actions,{});
      if(name==='hidden')h.visibility({visible:true});else h.windowEvents.get('unone-host-resume')();
    }
    h.pointer('pointermove',{button:-1,buttons:1,clientX:60});
    const stale=h.input.consumeFrame();assert.equal(stale.pointer.down,false,name+' stale move is not a press');
    assert.equal(stale.pointer.screen_position.x,30,name+' stale move still updates position');
    assert.deepEqual(h.released,[1],name+' releases the capture the player still holds');
    h.pointer('pointermove',{button:2,buttons:3,clientX:80});
    const chord=h.input.consumeFrame();assert.equal(chord.pointer.down,false,name);assert.equal(chord.actions.MouseRight,true,name);
    h.pointer('pointermove',{button:2,buttons:1,clientX:90});h.input.consumeFrame();
    assert.deepEqual(h.uiCalls.slice(1),['move','move','move'],name+' UI never sees a stale press');
    h.pointer('pointerdown',{clientX:100});assert.equal(h.input.consumeFrame().pointer.down,true,name+' fresh press');
    h.pointer('pointermove',{button:-1,buttons:1,clientX:120});assert.equal(h.input.consumeFrame().pointer.down,true,name+' fresh drag');
    h.pointer('pointerup',{buttons:0});assert.equal(h.input.consumeFrame().pointer.down,false,name);
  }
});

test('canvas context menu is prevented without stealing menus outside the canvas',()=>{
  const h=harness();let calls=0;
  assert.equal(typeof h.canvasEvents.get('contextmenu'),'function');
  h.canvasEvents.get('contextmenu')({preventDefault(){calls++;}});assert.equal(calls,1);
  assert.equal(h.windowEvents.has('contextmenu'),false);
});

test('real browser chord transitions carried by pointermove preserve both buttons',()=>{
  const h=harness();h.pointer('pointerdown');h.input.consumeFrame();
  h.pointer('pointermove',{button:2,buttons:3,clientX:80});
  const both=h.input.consumeFrame();assert.equal(both.pointer.down,true);assert.equal(both.actions.MouseRight,true);
  h.pointer('pointermove',{button:0,buttons:2,clientX:100});
  const right=h.input.consumeFrame();assert.equal(right.pointer.down,false);assert.equal(right.actions.MouseRight,true);
  h.pointer('pointerup',{button:2,buttons:0});assert.equal(h.input.consumeFrame().actions.MouseRight,undefined);
});

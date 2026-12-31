import test from 'node:test';
import assert from 'node:assert/strict';
import {createView} from './view.js';

// The parts of Three.js the view makes while it is created.
class Vector{set(...v){this.v=v;return this;}}
class Node{position=new Vector();scale=new Vector();up=new Vector();add(){}}
const THREE={Scene:Node,Group:Node,Vector2:Vector,PerspectiveCamera:Node,OrthographicCamera:Node};

test('a finished picture is solid, and Three finds its state as it left it',()=>{
  const calls=[],gl={COLOR:6144,colorMask:(...on)=>calls.push(['mask',...on]),clearBufferfv:(...what)=>calls.push(['clear',...what])};
  const renderer={getContext:()=>gl,setRenderTarget:to=>calls.push(['target',to]),setScissorTest:on=>calls.push(['scissor',on]),
    state:{buffers:{color:{setMask:on=>calls.push(['three mask',on])}}}};
  createView(THREE,renderer,{}).solid();
  assert.deepEqual(calls,[['target',null],['scissor',false],['three mask',true],
    ['mask',false,false,false,true],['clear',6144,0,[0,0,0,1]],['mask',true,true,true,true]]);
});

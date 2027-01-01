// Mesh programs through the whole WebGL renderer and the vendored three.js, on a context that counts the programs built
// and the waits for one that is still compiling.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createThreeRenderer} from './three.js';

function fakeGl({parallel=true}={}){
  const log={programs:0,shaders:new Map(),attached:new Map(),waits:[],stat:new Map(),deleted:0},consts=new Map();let next=50000;
  const C={VERSION:7938,SHADING_LANGUAGE_VERSION:35724,SCISSOR_BOX:3088,VIEWPORT:2978,LINK_STATUS:35714,ACTIVE_UNIFORMS:35718,ACTIVE_ATTRIBUTES:35721,VERTEX_SHADER:35633,FRAGMENT_SHADER:35632,
    MAX_TEXTURE_IMAGE_UNITS:34930,FRAMEBUFFER_COMPLETE:36053,NO_ERROR:0,HIGH_FLOAT:36338,MEDIUM_FLOAT:36337,COLOR_ATTACHMENT0:36064};
  const f={
    getContextAttributes:()=>({antialias:true,alpha:false}),isContextLost:()=>false,getError:()=>0,
    getExtension:n=>n==='KHR_parallel_shader_compile'?(parallel?{}:null):n==='EXT_color_buffer_float'?{}:null,getSupportedExtensions:()=>[],
    getParameter:p=>p===C.VERSION?'WebGL 2.0':p===C.SHADING_LANGUAGE_VERSION?'WebGL GLSL ES 3.00':p===C.SCISSOR_BOX||p===C.VIEWPORT?[0,0,64,64]:16,
    getShaderPrecisionFormat:()=>({rangeMin:127,rangeMax:127,precision:23}),checkFramebufferStatus:()=>C.FRAMEBUFFER_COMPLETE,
    createShader:t=>({t}),shaderSource:(s,src)=>{s.src=src;},getShaderSource:s=>s.src,getShaderInfoLog:s=>/BROKEN/.test(s.src)?'ERROR: BROKEN':'',getProgramInfoLog:p=>p.bad?'link failed':'',
    createProgram:()=>{const p={id:++log.programs,done:false,shaders:[]};log.last=p;(log.all??=[]).push(p);return p;},
    attachShader:(p,s)=>{p.shaders.push(s);if(/BROKEN/.test(s.src))p.bad=true;p.name=s.src.match(/UNONE_MATERIAL:(\S+)/)?.[1]??p.name;},
    deleteProgram:p=>{p.deleted=true;log.deleted++;},
    getProgramParameter:(p,k)=>{if(k===0x91B1)return p.done;if(k===C.LINK_STATUS){if(!p.done){p.done=true;log.waits.push(p.name??'engine');}return !p.bad;}return 0;},
    getAttribLocation:()=>0,getUniformLocation:()=>null,drawElementsInstanced:()=>{log.draws=(log.draws??0)+1;},
  };
  const gl=new Proxy(f,{get(t,k){if(k in t)return t[k];if(k in C)return C[k];if(typeof k!=='string')return undefined;
    if(/^[A-Z0-9_]+$/.test(k)){if(!consts.has(k))consts.set(k,next++);return consts.get(k);}
    if(k.startsWith('create'))return t[k]=()=>({k});return t[k]=()=>undefined;}});
  return {gl,log};
}
globalThis.window={devicePixelRatio:1,addEventListener(){},removeEventListener(){}};
Object.defineProperty(globalThis,'navigator',{value:{},configurable:true});
globalThis.self=globalThis;
async function setup(options={},glOptions){
  const {gl,log}=fakeGl(glOptions),handlers={};
  const canvas={clientWidth:64,clientHeight:64,width:64,height:64,style:{},addEventListener(name,handler){(handlers[name]??=[]).push(handler);},
    removeEventListener(){},setAttribute(){},getContext:()=>gl};
  const renderer=await createThreeRenderer(canvas,{kind:'three-webgl',...options});
  const compiled=()=>{for(const program of log.all??[])program.done=true;};
  return {renderer,log,
    frames(world,count=12){for(let i=0;i<count;i++){renderer.draw({world});compiled();}},
    // What one more frame waits for and builds.
    frame(world){log.waits.length=0;const before=log.programs;renderer.draw({world});return {waits:log.waits.filter(name=>name!=='engine'),built:log.programs-before};},
    live:()=>(log.all??[]).filter(program=>!program.deleted&&program.name).map(program=>program.name),
    loseContext(){for(const name of ['webglcontextlost','webglcontextrestored'])for(const handler of handlers[name])handler({preventDefault(){}});}};
}
const shade=factor=>`vec4 unoneShade(vec2 uv, vec4 color){return color*${factor};}`;
const shader_materials={glow:{fragment:shade('1.')},smoke:{fragment:shade('.5')},water:{fragment:shade('.25')}};
const bytes=values=>Buffer.from(values.buffer).toString('base64');
let revision=0;
const mesh=(shader,material={})=>({format:'f32le-p3-uv2-rgba4-u32-v1',vertex_count:3,index_count:3,revision:++revision,
  material:{blend:'transparent',double_sided:true,shader,...material},vertices:bytes(Float32Array.from({length:27},(_,i)=>i%9<3?i:0)),indices:bytes(new Uint32Array([0,1,2]))});
const camera3d={position:{x:0,y:5,z:5},target:{x:0,y:0,z:0},fov_degrees:50};
const scene=(geometry3d,other={})=>({entities:{},particles:[],camera3d,shader_materials,geometry3d,...other});
const ambient={color:'#ffffff',intensity:1},sun={direction:{x:0,y:-1,z:0},color:'#ffffff',intensity:1};
const nothing={waits:[],built:0};

const changes={
  'the same scene':[{}],
  'another blend mode':[{},{blend:'cutout'}],
  'a left-handed camera':[{camera3d:{...camera3d,handedness:'left'}}],
  'a camera rect':[{camera3d:{...camera3d,rect:{x:0,y:0,width:.5,height:1}}}],
  'a curved camera':[{camera3d:{...camera3d,curvature:.01}}],
  'a sun with shadows':[{lighting:{ambient,sun:{...sun,shadows:{size:512,distance:20,bias:.001}}}}],
  'point lights':[{lighting:{ambient,points:[{position:{x:0,y:1,z:0},color:'#ffffff',intensity:1,range:5}]}}],
};
for(const [name,[other,material]]of Object.entries(changes))test('a prepared program serves '+name,async()=>{
  const lab=await setup(),glow=mesh('glow');
  lab.frames(scene({glow}));
  lab.frame(scene({glow},other)); // a sun brings the shadow pass, whose programs are the engine's
  assert.deepEqual(lab.frame(scene({glow,puff:mesh('smoke',material)},other)),nothing);
});

test('switching a declared post-processing pass on and off builds nothing',async()=>{
  const pipeline=enabled=>({render_pipeline:{version:1,passes:[{id:'scene',kind:'scene',enabled:true},{id:'bloom',kind:'bloom',enabled},{id:'ui',kind:'ui',enabled:true}]}});
  for(const first of [false,true]){
    const lab=await setup({bloom:true}),glow=mesh('glow');
    lab.frames(scene({glow},pipeline(first)),20);
    assert.deepEqual(lab.frame(scene({glow,puff:mesh('smoke')},pipeline(!first))).waits,[],'bloom starts '+(first?'on':'off'));
    assert.deepEqual(lab.frame(scene({glow,sea:mesh('water')},pipeline(first))),nothing);
  }
});

test('a prepared program serves a world drawn for bloom',async()=>{
  const lab=await setup({bloom:true}),glow=mesh('glow');
  lab.frames(scene({glow}));
  assert.deepEqual(lab.frame(scene({glow,puff:mesh('smoke')})),nothing);
});

test('a shader nothing draws never stops the game, and one that is drawn reports itself',async()=>{
  const lab=await setup(),glow=mesh('glow');
  const defs={...shader_materials,unknown:{fragment:'#include <no_such_chunk>\n'+shade('1.')},broken:{fragment:'// BROKEN\n'+shade('1.')}};
  lab.frames(scene({glow},{shader_materials:defs}));
  assert.deepEqual(lab.frame(scene({glow,puff:mesh('smoke')},{shader_materials:defs})),nothing,'the others are prepared');
  assert.throws(()=>lab.frame(scene({glow,bad:mesh('broken')},{shader_materials:defs})),/SHADER_COMPILE_FAILED: broken/);
});

test('programs of shaders the scene dropped are freed, also where nothing can be prepared',async()=>{
  for(const parallel of [true,false]){
    const lab=await setup({},{parallel});
    lab.frames(scene({glow:mesh('glow')}));lab.frames(scene({}),2);
    assert.deepEqual(lab.live(),parallel?['glow','smoke','water']:['glow']);
    lab.frames(scene({},{shader_materials:undefined}),2);
    assert.deepEqual(lab.live(),[]);
  }
});

test('preparing goes on after the context is restored',async()=>{
  const lab=await setup(),glow=mesh('glow');
  lab.frames(scene({glow}));lab.loseContext();lab.frames(scene({glow}));
  assert.deepEqual(lab.frame(scene({glow,puff:mesh('smoke')})),nothing);
});

test('a mesh without extent is drawn as soon as its program is there, and nothing waits for it',async()=>{
  const nowhere=bytes(new Float32Array(27));
  const lab=await setup();
  assert.deepEqual(lab.frame(scene({wide:mesh('glow')})).waits,['glow'],'what can be seen waits for its shader');
  const other=await setup(),speck={...mesh('glow'),vertices:nowhere};
  for(let i=0;i<3;i++)assert.deepEqual(other.frame(scene({speck})).waits,[],'still compiling');
  assert.equal(other.log.draws??0,0);
  other.frames(scene({speck}),2);
  assert.ok(other.log.draws>0,'drawn once it is compiled');
  const plain=await setup(),bare={...mesh('glow'),vertices:nowhere,material:{blend:'transparent'}};
  plain.frame(scene({bare}));assert.equal(plain.log.draws??0,0);
  plain.frames(scene({bare}),2);assert.ok(plain.log.draws>0,'also one without a shader of its own');
});

import test from 'node:test';
import assert from 'node:assert/strict';
import {createSurfaceRenderer,openSurface,prepareDesynchronizedWebGL,webglDesynchronizedMetrics} from './open-surface.js';
import {createPlayerRenderer,normalizeWebglDesynchronized} from '../shared/renderer-selection.mjs';

test('the first successful request needs no retry, with or without the latency hint',async()=>{
  for(const requested of [false,true]){
    const calls=[];
    const canvas={getContext(kind,attrs){calls.push(attrs);return {getContextAttributes:()=>attrs};}};
    const result=await openSurface(canvas,{antialias:true,desynchronized:requested},()=>assert.fail('unexpected wait'));
    assert.equal(result.fallback,false);assert.equal(calls.length,1);
    assert.equal(calls[0].antialias,true);assert.equal(calls[0].desynchronized,requested||undefined);
  }
});

test('a default adapter keeps antialiasing when a high performance adapter is unavailable',async()=>{
  const getContext=(_,opts)=>opts.powerPreference==='default'?{}:null;
  const out=await openSurface({getContext},{antialias:true,desynchronized:false},()=>assert.fail('unexpected wait'));
  assert.deepEqual(out.options,{antialias:true,powerPreference:'default'});
  assert.equal(out.fallback,false);
});

test('a refused latency hint keeps normal AA before one synchronized low-cost attempt',async()=>{
  const calls=[],waits=[];
  const canvas={getContext(kind,attrs){assert.equal(kind,'webgl2');calls.push(attrs);return calls.length===4?{}:null;}};
  const result=await openSurface(canvas,{antialias:true,desynchronized:true},ms=>waits.push(ms));
  assert.deepEqual(waits,[]);assert.equal(result.mode,'light');assert.equal(result.fallback,true);assert.equal(result.hint.precreated,false);
  assert.deepEqual(calls[0],{...calls[1],desynchronized:true});
  assert.deepEqual(calls[2],{...calls[1],powerPreference:'default'});
  assert.deepEqual(calls[3],{...calls[2],antialias:false});
  assert.deepEqual(result.options,{antialias:false,powerPreference:'default'});
});

test('permanent failure, missing WebGL 2 and unrelated exceptions stay bounded',async()=>{
  for(const available of [true,false]){
    let calls=0,waits=0;
    const canvas={ownerDocument:{defaultView:{WebGL2RenderingContext:available?class {}:undefined}},getContext(){calls++;return null;}};
    await assert.rejects(openSurface(canvas,{antialias:false,desynchronized:false},()=>waits++),{code:'WEBGL_CONTEXT_UNAVAILABLE'});
    assert.equal(calls,available?5:1);assert.equal(waits,available?1:0);
  }
  const error=Error('unrelated');
  await assert.rejects(openSurface({getContext(){throw error;}},{antialias:true,desynchronized:false},()=>assert.fail('unexpected wait')),e=>e===error);
});

test('each refusal leads to the next way of drawing, and the page is told which one it became',async()=>{
  // refused: how many requests the browser denies. The wait comes once, after the fourth.
  for(const [refused,mode,waited] of [[0,'normal',0],[1,'default',0],[2,'light',0],[3,'light',0],[4,'light',1],[5,'light',1],[6,'software',1]]){
    let calls=0,waits=[];
    const canvas={dataset:{},getContext(){return calls++<refused?null:{};}};
    const out=await openSurface(canvas,{antialias:true,withoutGpu:{}},async ms=>waits.push(ms));
    assert.equal(out.mode,mode,`${refused} refused`);assert.equal(canvas.dataset.renderMode,mode);
    assert.deepEqual(waits,waited?[650]:[]);assert.equal(calls,Math.min(refused+1,6));
    assert.equal(out.fallback,mode==='light','Bloom stays off without antialiasing');
  }
});

test('the processor draws only for a game that says how it looks then',async()=>{
  const none={dataset:{},ownerDocument:{defaultView:{}},getContext:()=>null},wait=()=>assert.fail('no WebGL 2 at all: nothing to wait for');
  await assert.rejects(openSurface(none,{antialias:true},wait),{code:'WEBGL_CONTEXT_UNAVAILABLE'});
  assert.equal(none.dataset.renderMode,undefined);
  assert.equal((await openSurface(none,{antialias:true,withoutGpu:{}},wait)).mode,'software');
});

test('omitted and false keep the desynchronized hint off',()=>{
  const canvas={getContext(){throw Error('must not request any context')}};
  for(const requested of [false,undefined]){
    assert.deepEqual(prepareDesynchronizedWebGL(canvas,false,requested),{requested:false,attempted:false,precreated:false});
  }
  assert.equal(normalizeWebglDesynchronized(),false);
  assert.throws(()=>normalizeWebglDesynchronized(null),/WEBGL_DESYNCHRONIZED_INVALID/);
});

test('opt-in preserves Three context attributes and Three reacquires the identical context',()=>{
  const calls=[],context={getContextAttributes:()=>({alpha:true,depth:true,desynchronized:true})};
  let existing;
  const canvas={getContext(kind,attributes){calls.push({kind,attributes});return existing??=(context)}};
  const prepared=prepareDesynchronizedWebGL(canvas,false,true);
  assert.deepEqual(prepared,{requested:true,attempted:true,precreated:true});
  const threeAttributes={alpha:true,depth:true,stencil:false,antialias:false,premultipliedAlpha:true,
    preserveDrawingBuffer:false,powerPreference:'high-performance',failIfMajorPerformanceCaveat:false};
  assert.deepEqual(calls[0],{kind:'webgl2',attributes:{...threeAttributes,desynchronized:true}});
  assert.equal(canvas.getContext('webgl2',threeAttributes),context);
  assert.deepEqual(webglDesynchronizedMetrics({getContext:()=>context},prepared,'webgl'),
    {...prepared,backend:'webgl',actual:true});
});

test('a refused hint falls back to standard context creation; ignored hints report false',()=>{
  for(const failure of [()=>null,()=>{throw Error('unsupported')}]){
    let count=0;const ordinary={getContextAttributes:()=>({desynchronized:false})};
    const canvas={getContext(){return count++===0?failure():ordinary}};
    const result=prepareDesynchronizedWebGL(canvas,true,true);
    assert.deepEqual(result,{requested:true,attempted:true,precreated:false});
    assert.equal(canvas.getContext('webgl2'),ordinary);
    assert.equal(webglDesynchronizedMetrics({getContext:()=>ordinary},result,'webgl').actual,false);
  }
  const ignored={getContextAttributes:()=>({desynchronized:false})},prepared=prepareDesynchronizedWebGL({getContext:()=>ignored},false,true);
  assert.equal(webglDesynchronizedMetrics({getContext:()=>ignored},prepared,'webgl').actual,false);
  assert.equal(webglDesynchronizedMetrics({},prepared,'webgpu').actual,null);
});

test('selection forwards a validated opt-in only to the official renderer',async()=>{
  let seen;const createOfficial=async(_canvas,options)=>{seen=options;return {}};
  const host={createOfficial,contentRoot:new URL('https://test.invalid/content/')};
  await createPlayerRenderer({}, {}, {webgl_desynchronized:true},host);
  assert.equal(seen.webglDesynchronized,true);
  await createPlayerRenderer({}, {}, {},host);
  assert.equal('webglDesynchronized' in seen,false);
  await assert.rejects(createPlayerRenderer({}, {}, {webgl_desynchronized:null},host),/WEBGL_DESYNCHRONIZED_INVALID/);
  await assert.rejects(createPlayerRenderer({}, {}, {renderer_mode:'custom',webgl_desynchronized:true},host),/WEBGL_DESYNCHRONIZED_OFFICIAL_ONLY/);
});

test('the official renderer is chosen once: WebGL gets the opened surface, a page without WebGL never asks for the WebGL library',async()=>{
  const gives={draw(){},ready(){},metrics(){},setBloom(){},dispose(){}},asked=[];
  const three={async createThreeRenderer(canvas,options){asked.push(options);return gives;}};
  const webgl={getContext:()=>({getContextAttributes:()=>({})})};
  assert.equal(await createSurfaceRenderer(webgl,{kind:'three-webgl',withoutGpu:{},bloom:true},three),gives);
  // It must not choose again: what the surface is stands in the options, and what the game does without it is gone.
  assert.equal(asked[0].surface.mode,'normal');assert.equal(asked[0].withoutGpu,undefined);assert.equal(asked[0].bloom,true);
  await assert.rejects(createSurfaceRenderer(webgl,{kind:'three-webgl'},{createThreeRenderer:async()=>({draw(){}})}),/RENDERER_CONTRACT_INVALID: missing ready/);
  const none={getContext:()=>null,ownerDocument:{defaultView:{}}},never={createThreeRenderer:()=>assert.fail('the WebGL renderer was asked for')};
  const print=console.error;console.error=()=>{};
  try{
    // A declaration that cannot be drawn ends as a browser with nothing to draw on, with the cause.
    await assert.rejects(createSurfaceRenderer(none,{kind:'three-webgl',withoutGpu:{looks:5}},never),e=>e.code==='WEBGL_CONTEXT_UNAVAILABLE'&&!!e.cause);
    await assert.rejects(createSurfaceRenderer(none,{kind:'three-webgl',withoutGpu:{},projectedMaterialProfile:'x'},never),e=>e.code==='WEBGL_CONTEXT_UNAVAILABLE'&&!e.cause);
  }finally{console.error=print;}
});

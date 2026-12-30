import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import {fileURLToPath} from 'node:url';
import {PRESENTATION_POLICY} from './presentation-policy.mjs';
import {choosesWebGpu,openThree} from '../renderer/open-three.js';
import {inspectHostSnapshot,resolveSystems,assembleHost,validateDependencies} from '../../scripts/web-export-host.mjs';

async function construct({kind='three-webgl',desynchronized=false,gpuFailure=false,refuseAA=false}={}){
  const calls=[],SRGBColorSpace='srgb';
  class Renderer {setPixelRatio(){}setClearColor(){}getContext(){return {getExtension:()=>null};}}
  class WebGLRenderer extends Renderer {constructor(options){super();calls.push({backend:'webgl',options});}}
  class WebGPURenderer extends Renderer {constructor(options){super();calls.push({backend:'webgpu',options});}async init(){if(gpuFailure)throw Error('adapter refused');}}
  const canvas={getContext(kind,attributes){calls.push({backend:'precreated',kind,attributes});if(refuseAA&&attributes.antialias)return null;return {getContextAttributes:()=>attributes};}};
  const page={navigator:{gpu:{}},window:{matchMedia(){throw Error('must not query or replace OS motion preferences');}}},before={};
  for(const [name,value]of Object.entries(page)){before[name]=Object.getOwnPropertyDescriptor(globalThis,name);Object.defineProperty(globalThis,name,{value,configurable:true,writable:true});}
  try{
    const result=await openThree(canvas,{webgpu:choosesWebGpu(kind,null),kind,antialias:true,desynchronized},
      async url=>url.endsWith('three.webgpu.js')?{WebGPURenderer,SRGBColorSpace}:{WebGLRenderer,SRGBColorSpace});
    return {calls,result};
  }finally{for(const name in page)if(before[name])Object.defineProperty(globalThis,name,before[name]);else delete globalThis[name];}
}

test('official presentation policy is fixed and independent of system motion preferences',()=>{
  assert.deepEqual(PRESENTATION_POLICY,{ignoreSystemMotionPreferences:true,powerPreference:'high-performance'});
  assert(Object.isFrozen(PRESENTATION_POLICY));
  assert.throws(()=>{PRESENTATION_POLICY.powerPreference='low-power';},TypeError);
  const page=fs.readFileSync(new URL('../player/index.html',import.meta.url),'utf8');
  assert(!page.includes('prefers-reduced-motion'),'startup must not disable authored motion for an OS preference');
  assert.match(page,/animation:unone-startup-wait 1\.2s ease-in-out infinite/);
  assert.match(page,/transition:opacity \.3s ease/);
});

test('ordinary WebGL and WebGPU starts request the shared high-performance hint',async()=>{
  for(const kind of ['three-webgl','three-webgpu']){
    const {calls}=await construct({kind});
    assert.deepEqual(calls.map(c=>c.backend),kind==='three-webgl'?['precreated','webgl']:['webgpu']);
    const {options}=calls.at(-1);
    assert.equal(options.powerPreference,PRESENTATION_POLICY.powerPreference);
    assert.equal(options.antialias,true);assert.equal(options.alpha,false);
  }
});

test('automatic WebGPU failure keeps the same high-performance policy on the WebGL fallback',async()=>{
  const {calls,result}=await construct({kind:'three',gpuFailure:true});
  assert.deepEqual(calls.map(call=>call.backend),['webgpu','precreated','webgl']);assert.equal(result.backend,'webgl');
  for(const call of calls)assert.equal((call.options??call.attributes).powerPreference,'high-performance');
});

test('desynchronized context creation and the later renderer share one GPU preference',async()=>{
  const {calls}=await construct({desynchronized:true});assert.deepEqual(calls.map(call=>call.backend),['precreated','webgl']);
  assert.equal(calls[0].attributes.powerPreference,calls[1].options.powerPreference);
  assert.equal(calls[0].attributes.powerPreference,'high-performance');
  assert.equal(calls[0].attributes.alpha,true,'Three internal context alpha semantics remain intact');
  assert.equal(calls[0].attributes.antialias,true);assert.equal(calls[0].attributes.desynchronized,true);
});

test('a refused WebGL context constructs Three only once with the lighter attributes',async()=>{
  const {calls}=await construct({refuseAA:true});
  assert.deepEqual(calls.map(c=>c.backend),['precreated','precreated','precreated','webgl']);
  const {options}=calls.at(-1);
  assert.equal(options.antialias,false);assert.equal(options.powerPreference,'default');
  assert.equal(options.alpha,false);assert.equal('context' in options,false);
});

test('official export inventory contains the policy and has complete static module dependencies',()=>{
  const root=fileURLToPath(new URL('../../',import.meta.url)),snapshot=inspectHostSnapshot(root);
  assert(snapshot.web_files.includes('web/shared/presentation-policy.mjs'));
  const enabled=resolveSystems(root,{effekseer:false});
  const host=assembleHost(root,snapshot,enabled,{javascript:'engine.js',compiled_systems:enabled},{assets:[]});
  assert(host.files.has('web/shared/presentation-policy.mjs'));
  assert(validateDependencies(host.files)>50);
});

test('the Basis transcoder ships only with a KTX2 asset, and the player keeps no import of a module it lacks',()=>{
  const root=fileURLToPath(new URL('../../',import.meta.url)),snapshot=inspectHostSnapshot(root);
  const enabled=resolveSystems(root,{effekseer:false}),runtime={javascript:'engine.js',compiled_systems:enabled};
  const plain=assembleHost(root,snapshot,enabled,runtime,{assets:[{id:'texture://a',kind:'texture2d',source:'a.png'}]});
  const ktx2=assembleHost(root,snapshot,enabled,runtime,{assets:[{id:'texture://b',kind:'texture2d',source:'b.ktx2'}]});
  for(const name of ['web/shared/ktx2-transcoder.mjs','web/shared/ktx2-worker.js','web/vendor/basis/basis_transcoder.wasm']){
    assert(!plain.files.has(name),name);assert(ktx2.files.has(name),name);
  }
  assert(validateDependencies(plain.files)>50);assert(validateDependencies(ktx2.files)>50);
});

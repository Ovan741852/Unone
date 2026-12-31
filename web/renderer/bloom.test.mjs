import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from '../vendor/three/three.core.js';
import {createBloom,bloomMeasurementMode,normalizePostProcessing} from './bloom.js';
import {createThreeRenderer} from './three.js';

function fixture({timerAvailable=true,postprocessing,size=[1,1]}={}){
  let ready=false,id=0,disjoint=false;const draws=[],states=[],deleted=[];
  const timer={TIME_ELAPSED_EXT:1,GPU_DISJOINT_EXT:2};
  const gl={QUERY_RESULT_AVAILABLE:3,QUERY_RESULT:4,getExtension:n=>n==='EXT_disjoint_timer_query_webgl2'&&timerAvailable?timer:null,getParameter:()=>disjoint,
    createQuery:()=>({id:++id}),beginQuery(){},endQuery(){},deleteQuery:q=>deleted.push(q.id),
    getQueryParameter:(q,p)=>p===3?ready:q.id*1e6};
  const renderer={toneMapping:THREE.NoToneMapping,toneMappingExposure:1,getContext:()=>gl,getDrawingBufferSize:v=>v.set(...size),setRenderTarget(){},render:s=>{draws.push(s.children?.[0]?.material);states.push({toneMapping:renderer.toneMapping,exposure:renderer.toneMappingExposure});}};
  return {bloom:createBloom(THREE,renderer,postprocessing),renderer,draws,states,deleted,ready:()=>ready=true,disjoint:value=>disjoint=value,queries:()=>id};
}
function assertNoGpuSamples(metrics){
  for(const key of ['gpu_on','gpu_off','gpu_ao_only','gpu_bloom_with_ao'])assert.equal(metrics[key],null,key);
  assert.ok(Object.values(metrics.gpu_samples_by_mode).every(v=>v===null));
}
test('missing GPU timer still draws all modes and exposes null rather than zero timings',()=>{
  const f=fixture({timerAvailable:false});
  for(const [on,ao,passes]of [[false,false,1],[true,false,5],[false,true,2],[true,true,5]]){
    f.bloom.setEnabled(on);f.bloom.setAO(ao);const before=f.draws.length;
    f.bloom.draw({},new THREE.PerspectiveCamera());assert.equal(f.draws.length-before,passes);
    assert.equal(f.bloom.metrics().gpu_timer_available,false);assertNoGpuSamples(f.bloom.metrics());
  }
  assert.equal(f.queries(),0);
});
test('disjoint drops pending invalid samples without inventing GPU time',()=>{
  const f=fixture();f.bloom.draw({},new THREE.PerspectiveCamera());f.ready();f.disjoint(true);
  f.bloom.draw({},new THREE.PerspectiveCamera());assert.deepEqual(f.deleted,[1]);assertNoGpuSamples(f.bloom.metrics());
  f.bloom.draw({},new THREE.PerspectiveCamera());assert.deepEqual(f.deleted,[1,2]);assertNoGpuSamples(f.bloom.metrics());
  assert.equal(f.draws.length,15);
});
test('AO-only skips Bloom extraction and both blur passes, including first frame',()=>{
  const f=fixture();f.bloom.setEnabled(false);f.bloom.setAO(true);f.bloom.draw({},new THREE.PerspectiveCamera());
  assert.equal(f.draws.length,2);
  assert.equal(f.draws[1].uniforms.strength.value,0);
  assert.equal(f.draws[1].uniforms.aoStrength.value,1.7);
  assert.deepEqual(f.draws[1].uniforms.pixels.value.toArray(),[1,1]);
  assert.ok(!f.draws.some(m=>m?.uniforms.direction));
});
test('all four asynchronous GPU buckets retain their original mode and aliases',()=>{
  const f=fixture(),camera=new THREE.PerspectiveCamera();
  const modes=[[false,false,'gpu_off',1],[true,false,'gpu_on',5],[false,true,'gpu_ao_only',2],[true,true,'gpu_bloom_with_ao',5]];
  for(const [on,ao,,passes]of modes){f.bloom.setEnabled(on);f.bloom.setAO(ao);const start=f.draws.length;f.bloom.draw({},camera);assert.equal(f.draws.length-start,passes);}
  f.ready();f.bloom.setEnabled(false);f.bloom.setAO(false);f.bloom.draw({},camera);
  const metrics=f.bloom.metrics();
  modes.forEach(([on,ao,key],i)=>{assert.equal(metrics[key].median_ms,i+1);assert.equal(metrics[key],metrics.gpu_samples_by_mode[bloomMeasurementMode(on,ao)]);});
  f.bloom.resetMeasurements();assert.ok(Object.values(f.bloom.metrics().gpu_samples_by_mode).every(v=>v===null));assert.equal(f.deleted.length,5);
});
test('overlay state changes apply next frame without relabelling the in-flight GPU sample',()=>{
  const f=fixture(),camera=new THREE.PerspectiveCamera();f.bloom.setEnabled(false);
  f.bloom.draw({},camera,()=>{f.bloom.setAO(true);f.bloom.setEnabled(true);});
  f.ready();f.bloom.draw({},camera);assert.equal(f.bloom.metrics().gpu_off.median_ms,1);
});

test('a scaled scene pass draws a smaller world, and only its last reader fills the canvas',()=>{
  const f=fixture({timerAvailable:false,size:[800,400]}),camera=new THREE.PerspectiveCamera(),off={on:false};
  const frame=(scale,grade=off)=>({ids:['scene','ui'],scene:true,scale,ao:off,fog:off,bloom:off,grade,vignette:off,tone:null,fxaa:false});
  const tinted={on:true,saturation:1,contrast:1,brightness:1,tint:'#ffffff'};
  assert.equal(f.bloom.active(frame(.75)),false,'a scale is no pass');
  f.bloom.draw({},camera,undefined,frame(.75,tinted));
  assert.deepEqual(f.bloom.metrics().scene_target_size,[600,300]);
  assert.deepEqual(f.draws.at(-1).uniforms.pixels.value.toArray(),[1/600,1/300]);
  f.bloom.draw({},camera,undefined,frame(.5,tinted));
  assert.deepEqual(f.bloom.metrics().scene_target_size,[400,200]);
  const before=f.draws.length;f.bloom.draw({},camera,undefined,frame(1));assert.equal(f.draws.length-before,1);
  assert.deepEqual(f.bloom.metrics().scene_target_size,[0,0],'the canvas itself');
});
test('a smaller world without a pass is drawn as the canvas would have it, then enlarged',()=>{
  const f=fixture({timerAvailable:false,size:[800,400]}),camera=new THREE.PerspectiveCamera(),went=[];
  f.bloom.setEnabled(false);f.renderer.setRenderTarget=target=>went.push(target);
  f.bloom.draw({},camera,undefined,null,null,.75);
  const [small,screen]=went;assert.equal(went.length,2);assert.equal(screen,null);
  assert.equal(small,f.bloom.worldTarget(null,.75));assert.deepEqual([small.width,small.height],[600,300]);
  assert.equal(small.isXRRenderTarget,true,'three encodes and blends in it as on the canvas');
  assert.doesNotMatch(f.draws.at(-1).fragmentShader,/colorspace_fragment/,'it is encoded already');
  assert.deepEqual(f.bloom.metrics().scene_target_size,[600,300]);
  f.bloom.draw({},camera);assert.deepEqual([went.at(-1),small.width],[null,1],'at full size it is let go of');
});

test('a GPU that cannot keep up is given a smaller world, as small as the game allows',()=>{
  const f=fixture({size:[800,400]}),camera=new THREE.PerspectiveCamera(),off={on:false};f.ready();
  // The fixture's n-th query took n ms: from the sixteenth on every frame is late.
  const draw=(least,most)=>{const scale=f.bloom.paced(least,most);f.bloom.draw({},camera,undefined,{ids:['scene','ui'],scene:true,scale,ao:off,fog:off,bloom:off,grade:off,vignette:off,tone:null,fxaa:false});return scale;};
  assert.equal(draw(.5,1),1);assert.deepEqual(f.bloom.metrics().scene_target_size,[0,0]);
  for(let frame=0;frame<200;frame++)draw(.5,1);
  assert.equal(draw(.5,1),.5);assert.deepEqual(f.bloom.metrics().scene_target_size,[400,200]);
  assert.equal(draw(1,1),1,'a game that allows one size has that');
});

test('postprocessing rejects unknown, nonfinite and out-of-range settings before GPU allocation',async()=>{
  assert.equal(normalizePostProcessing(undefined),null);
  for(const value of [null,[],false,{unknown:1},{toneMapping:'agx'},{exposure:0},{exposure:Infinity},{exposure:'1'},{exposure:9},{bloomThreshold:-1},{bloomThreshold:17},{bloomStrength:NaN},{bloomStrength:5},{aoStrength:-1},{aoStrength:5}]){
    assert.throws(()=>normalizePostProcessing(value),/POSTPROCESSING_CONFIG_INVALID/);
    await assert.rejects(createThreeRenderer(null,{postprocessing:value}),/POSTPROCESSING_CONFIG_INVALID/);
  }
  await assert.rejects(createThreeRenderer(null,{kind:'three-webgpu',postprocessing:{}}),/POSTPROCESSING_BACKEND_UNSUPPORTED/);
});

test('opt-in output remains active in low mode, applies bounded settings and restores renderer state',()=>{
  const input={toneMapping:'aces',exposure:1.05,bloomThreshold:1.1,bloomStrength:.16,aoStrength:.9};
  const f=fixture({timerAvailable:false,postprocessing:input}),camera=new THREE.PerspectiveCamera();input.exposure=7;
  for(const [on,ao,passes]of [[false,false,2],[true,false,5],[false,true,2],[true,true,5]]){
    f.bloom.setEnabled(on);f.bloom.setAO(ao);const start=f.draws.length;
    f.bloom.draw({},camera);assert.equal(f.draws.length-start,passes);
    const output=f.draws.at(-1);assert.equal(output.toneMapped,true);assert.match(output.fragmentShader,/<tonemapping_fragment>[\s\S]*<colorspace_fragment>/);
    assert.equal(output.uniforms.strength.value,on?.16:0);assert.equal(output.uniforms.aoStrength.value,ao?.9:0);
    assert.deepEqual(f.states.at(-1),{toneMapping:THREE.ACESFilmicToneMapping,exposure:1.05});
    assert.equal(f.renderer.toneMapping,THREE.NoToneMapping);assert.equal(f.renderer.toneMappingExposure,1);
  }
  assert.equal(f.draws.find(m=>m?.uniforms.threshold).uniforms.threshold.value,1.1);
  const metrics=f.bloom.metrics();assert.equal(metrics.ao,true);assert.equal(metrics.output_pipeline,'linear-tone-srgb');
  assert.deepEqual(metrics.postprocessing,{toneMapping:'aces',exposure:1.05,bloomThreshold:1.1,bloomStrength:.16,aoStrength:.9});
  metrics.postprocessing.exposure=4;assert.equal(f.bloom.metrics().postprocessing.exposure,1.05);
});

test('none uses linear exposure and postprocessing disposal is idempotent',()=>{
  const f=fixture({postprocessing:{toneMapping:'none',exposure:.5}});f.bloom.setEnabled(false);f.bloom.setAO(false);f.bloom.draw({},new THREE.PerspectiveCamera());
  assert.deepEqual(f.states.at(-1),{toneMapping:THREE.LinearToneMapping,exposure:.5});
  f.bloom.dispose();f.bloom.dispose();assert.deepEqual(f.deleted,[1]);
  assert.throws(()=>f.bloom.draw({},new THREE.PerspectiveCamera()),/POSTPROCESSING_DISPOSED/);
  const legacy=fixture({timerAvailable:false});assert.equal(legacy.bloom.metrics().postprocessing,null);assert.equal(legacy.bloom.metrics().output_pipeline,'legacy');legacy.bloom.dispose();
});

import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from '../vendor/three/three.core.js';
import {fxPartGeometry,fxFragmentSource,fxPartDefines,FX_VERTEX} from './fx.js';
import {createFxRenderer} from './fx-renderer.js';
import {InstanceTransfer,InstanceReceiver} from '../shared/instance-transfer.mjs';

const base64=floats=>Buffer.from(new Float32Array(floats).buffer).toString('base64');
// A table with two kinds: "a" has a quad part of two instances at texel 3, "b" a ring of 16 segments at texel 60.
function table(layout=2){
  const texels=new Array(64*4).fill(0);
  texels.splice(0,12,layout,2,2,0, 3,0,0,0, 60,1,0,0);
  texels.splice(3*4,4,0,2,1,0);texels.splice(60*4,4,1,1,16,0);
  return texels;
}
function world({members=[0,2,2,1,0,2,1],membersRevision=1,clocks=[1.5,2],layout=2}={}){
  return {time_seconds:1,frame:60,
    fx_kinds:{a:{parts:{glow:{shape:{kind:'quad',plane:'camera'}}}},b:{parts:{ring:{shape:{kind:'ring'},material:{blend:'additive'}}}}},
    fx_draw:{format:'fx-rows-v1',z_up:false,clocks,
      texels:{revision:1,data:base64(table(layout))},rows:{revision:1,data:base64(new Array(3*52).fill(0))},
      records:{revision:1,data:base64([])},members:{revision:membersRevision,data:base64(members)}}};
}

test('each part draws its kind\'s pieces as instances, and unchanged bytes are not uploaded again',()=>{
  const scene=new THREE.Scene(),fx=createFxRenderer(THREE,scene,{textureFor:()=>null});
  assert.equal(fx.draw(world(),new Map()),false);
  const [quad,ring]=scene.children;
  assert.equal(scene.children.length,2);
  assert.equal(quad.geometry.instanceCount,2);assert.deepEqual([...quad.geometry.attributes.fxSlot.array.subarray(0,2)],[0,2]);
  assert.equal(ring.geometry.instanceCount,1);assert.equal(ring.geometry.attributes.fxSlot.array[0],1);
  assert.equal(quad.geometry.attributes.position.count,8,'two instances of four corners');
  assert.equal(ring.geometry.attributes.position.count,34,'17 segment edges, inner and outer');
  assert.equal(ring.material.blendDst,THREE.OneFactor);assert.equal(quad.material.blendDst,THREE.OneMinusSrcAlphaFactor);
  assert.equal(quad.material.uniforms.fxPart.value,3);assert.equal(ring.material.uniforms.fxPart.value,60);
  assert.equal(ring.material.uniforms.fxPartNumber,undefined,'the random part is read from the table: a layer draws its leader\'s');
  assert.equal(quad.material.uniforms.fxClocks.value[1].x,2);
  assert.ok(quad.visible&&ring.visible);
  const before=fx.metrics();
  fx.draw(world({clocks:[1.6,2.1]}),new Map());
  assert.equal(fx.metrics().fx_uploads,before.fx_uploads,'clocks move without uploads');
  assert.equal(fx.metrics().fx_builds,2);
  fx.draw({...world(),picture:{'fx:1':{place:4.5}}},new Map());
  assert.deepEqual([quad.visible,ring.visible,ring.renderOrder],[false,true,4.5],'what is in the list, at its place');
  fx.draw(world({clocks:[1.6,2.1]}),new Map());
  assert.ok(Math.abs(quad.material.uniforms.fxClocks.value[0].x+quad.material.uniforms.fxClocks.value[0].y-1.6)<1e-12,'a clock is split into two floats');
  fx.draw(world({members:[0,0,0,1,1],membersRevision:2}),new Map());
  assert.equal(quad.visible,false,'no pieces, nothing drawn');assert.equal(ring.geometry.instanceCount,1);
  fx.draw({},new Map());
  assert.ok(!quad.visible&&!ring.visible);
  fx.clear();assert.equal(scene.children.length,0);
});

test('a part that outgrows its slots is let go, so three.js draws as many as there are now',()=>{
  const scene=new THREE.Scene(),fx=createFxRenderer(THREE,scene,{textureFor:()=>null});
  fx.draw(world(),new Map());
  const [quad,ring]=scene.children,gone=[];
  for(const mesh of [quad,ring])mesh.geometry.addEventListener('dispose',()=>gone.push(mesh));
  const many=[...Array(40).keys()];
  fx.draw(world({members:[0,40,40,1,...many,1],membersRevision:2}),new Map());
  assert.equal(quad.geometry.instanceCount,40);assert.deepEqual([...quad.geometry.attributes.fxSlot.array.subarray(0,40)],many);
  assert.deepEqual(gone,[quad],'only the one that grew');
  fx.draw(world({members:[0,40,40,1,...many,1],membersRevision:3}),new Map());
  assert.deepEqual(gone,[quad],'there is room for as many again');
});

test('every part\'s program is compiled in the background before its first piece, one started a call',()=>{
  const started=[],done=new Set();
  const compile=mesh=>{started.push(mesh);return {ready:()=>done.has(mesh),finish:()=>true};};
  const scene=new THREE.Scene(),fx=createFxRenderer(THREE,scene,{textureFor:()=>null,compile});
  fx.draw(world({members:[0,0,0,0],membersRevision:1}),new Map());
  const [quad,ring]=scene.children;
  assert.ok(!quad.visible&&!ring.visible,'no pieces yet');
  assert.equal(fx.metrics().fx_programs_waiting,2,'both still to compile');
  fx.prepare();assert.deepEqual(started,[quad],'one program started a call');
  fx.prepare();assert.deepEqual(started,[quad,ring]);
  done.add(quad);fx.prepare();assert.equal(fx.metrics().fx_programs_prepared,1);
  assert.equal(fx.metrics().fx_programs_waiting,1);
  done.add(ring);fx.prepare();fx.prepare();assert.equal(fx.metrics().fx_programs_prepared,2);assert.equal(started.length,2,'each once');
  assert.equal(fx.metrics().fx_programs_waiting,0);
  // A part three.js already drew compiles itself; a new table starts over.
  const again=createFxRenderer(THREE,new THREE.Scene(),{textureFor:()=>null,compile});
  started.length=0;again.draw(world(),new Map());again.prepare();assert.deepEqual(started,[],'both parts were drawn first');
  assert.equal(again.metrics().fx_programs_waiting,0,'a part drawn first is not waited for');
  const none=createFxRenderer(THREE,new THREE.Scene(),{textureFor:()=>null});
  none.draw(world(),new Map());none.prepare();assert.equal(none.metrics().fx_programs_prepared,0,'without compile nothing is prepared');
  assert.equal(none.metrics().fx_programs_waiting,0,'and nothing waits');
});

test('a table of another layout is refused, and only fragment-only shader materials shade parts',()=>{
  const fx=createFxRenderer(THREE,new THREE.Scene(),{textureFor:()=>null});
  assert.throws(()=>fx.draw(world({layout:1}),new Map()),/FX_TRANSPORT_INVALID: layout 1/);
  const fragment='vec4 unoneShade(vec2 uv, vec4 color){return color*fxParam(0)*fx_age;}';
  assert.match(fxFragmentSource('glow',{fragment,uniforms:{power:1}}),/uniform float power;/);
  assert.throws(()=>fxFragmentSource('glow',{fragment,vertex:'vec4 unoneVertex(vec3 p, mat4 m){return vec4(p,1.0);}'}),/FX_SHADER_UNSUPPORTED/);
  assert.match(FX_VERTEX,/#include <project_vertex>/,'curvature patches the projection');
});

test('each part compiles only its own shape, path and flags',()=>{
  const texels=table();texels.splice(60*4+3,1,16+1);texels.splice(62*4,2,4,3);
  assert.deepEqual(fxPartDefines(texels,60),{FX_SHAPE:1,FX_PLANE:0,FX_PATH:4,FX_EASE:3,FX_SHEET:0,FX_WORLD:1,FX_ALIGN:0,FX_SWEEP_MIDDLE:0,FX_ANCHOR_BOTTOM:0,FX_SPAN:1,FX_JAG:0,FX_BRANCH:0});
  texels.splice(60*4+3,1,16+32+64);
  assert.deepEqual([fxPartDefines(texels,60).FX_JAG,fxPartDefines(texels,60).FX_BRANCH],[1,1],'a jag and a branch have code of their own');
  const scene=new THREE.Scene();createFxRenderer(THREE,scene,{textureFor:()=>null}).draw(world(),new Map());
  assert.equal(scene.children[0].material.defines.FX_SHAPE,0);assert.equal(scene.children[1].material.defines.FX_SHAPE,1);
  assert.match(FX_VERTEX,/for\(int s=0;s<fxSlots;s\+\+\)C\[s\]=fxChannel/,'one channel call, in a loop the compiler keeps');
  // Direct3D copies a function at every call: at a dozen calls of fxEval a jagged branch took nine seconds to compile.
  assert.equal(FX_VERTEX.match(/fxEval\(/g).length,2,'fxEval is defined once and called once');
  assert.equal(FX_VERTEX.match(/fxValue\(/g).length,2,'fxValue is defined once and called once');
  assert.match(FX_VERTEX,/q<FX_FB\+FX_FS\+fxZero/,'the probes are a loop the compiler cannot unroll');
});

test('part geometry joins every instance\'s vertices into triangles',()=>{
  for(const [shape,count,resolution,vertices,triangles] of [[0,3,1,12,6],[1,1,8,18,16],[2,2,8,20,16],[3,1,5,10,8]]){
    const {positions,indices}=fxPartGeometry(shape,count,resolution);
    assert.equal(positions.length/3,vertices);assert.equal(indices.length/3,triangles);
    assert.ok(indices.every(index=>index<vertices));
  }
});

test('a worker sends effect bytes only when their revision changes',()=>{
  const heap=new ArrayBuffer(1024),view=(offset,byte_length,revision)=>({revision,memory:{offset,byte_length}});
  const snapshot=revision=>({world:{fx_draw:{format:'fx-rows-v1',z_up:true,clocks:[1],texels:view(0,64,1),rows:view(64,208,revision),records:view(272,0,revision),members:view(272,8,revision)}}});
  const transfer=new InstanceTransfer(),receiver=new InstanceReceiver();
  const first=transfer.encode(snapshot(1),heap);
  assert.equal(first.updates.length,4);
  const accepted=receiver.accept(first);
  assert.equal(accepted.world.fx_draw.clocks[0],1);assert.equal(accepted.world.fx_draw.z_up,true);
  assert.equal(receiver.memory(accepted.world.fx_draw.rows).byteLength,208);
  assert.equal(transfer.encode(snapshot(1),heap).updates.length,0,'unchanged revisions send nothing');
  assert.equal(transfer.encode(snapshot(2),heap).updates.length,3,'the table keeps its revision');
});

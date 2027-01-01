import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from '../vendor/three/three.core.js';
import {createGeometry3DRenderer} from './geometry3d.js';

const glow={fragment:'vec4 unoneShade(vec2 uv, vec4 color){return color;}',uniforms:{strength:1}};
const smoke={fragment:'vec4 unoneShade(vec2 uv, vec4 color){return color*.5;}'};
const water={fragment:'vec4 unoneShade(vec2 uv, vec4 color){return color.bgra;}'};
const bytes=values=>Buffer.from(values.buffer).toString('base64');
let revision=0;
const mesh=(shader,material={})=>({format:'f32le-p3-uv2-rgba4-u32-v1',vertex_count:3,index_count:3,revision:++revision,
  material:{blend:'transparent',double_sided:true,...(shader?{shader}:{}),...material},
  vertices:bytes(Float32Array.from({length:27},(_,i)=>i%9<3?i:0)),indices:bytes(new Uint32Array([0,1,2]))});

// A renderer and a driver whose compiles finish when the test says so.
function setup(shader_materials={glow,smoke,water}){
  let output='canvas',drawing=false;
  const scene=new THREE.Scene(),started=[],needed=[];
  const renderer=createGeometry3DRenderer(THREE,scene,{compileMesh(probe){
    if(/#include <missing>/.test(probe.material.fragmentShader))throw Error('Can not resolve #include <missing>');
    const job={name:probe.material.name.replace('unone-shader:',''),material:probe.material,output,color:probe.geometry.attributes.color.itemSize,
      instanced:probe.isInstancedMesh,done:false,linked:true,disposed:false};
    probe.material.addEventListener('dispose',()=>{job.disposed=true;});
    (drawing?needed:started).push(job);return {ready:()=>job.done,finish:()=>job.linked};
  }});
  const world={shader_materials};
  // started: compiled ahead. needed: compiled for a mesh being drawn.
  return {scene,renderer,world,started,needed,
    draw(meshes){drawing=true;try{renderer.draw(meshes,{},new Map(),world);}finally{drawing=false;}},
    prepare(target='canvas'){output=target;renderer.prepare(world,target);},
    names:()=>started.map(job=>job.name)};
}

test('nothing compiles ahead until the game has a shader mesh',()=>{
  const lab=setup();
  lab.draw({plain:mesh(null)});
  for(let i=0;i<5;i++)lab.prepare();
  assert.deepEqual(lab.names(),[]);
  assert.equal(lab.renderer.metrics().geometry3d_programs_waiting,0,'nothing to wait for');
});

test('a few shaders compile at once and the next starts when one is ready',()=>{
  const lab=setup(Object.fromEntries('abcdefg'.split('').map(name=>[name,glow])));
  lab.draw({fire:mesh('a')});
  for(let i=0;i<9;i++)lab.prepare();
  assert.deepEqual(lab.names(),['a','b','c','d']);
  assert.equal(lab.renderer.metrics().geometry3d_programs_waiting,7,'four compiling, three to start');
  lab.started[2].done=true;lab.prepare();lab.prepare();
  assert.deepEqual(lab.names(),['a','b','c','d','e']);
  assert.equal(lab.renderer.metrics().geometry3d_programs_prepared,1);
});

test('the scene shaders compile without waiting, for the culling in use',()=>{
  const lab=setup();
  lab.draw({fire:mesh('glow')});
  lab.prepare();
  assert.deepEqual(lab.names(),['glow'],'one starts a frame');
  assert.equal(lab.started[0].color,4);assert.equal(lab.started[0].instanced,true,'the same program a mesh draws with');
  for(let i=0;i<6;i++){lab.started.at(-1).done=true;lab.prepare();}
  assert.deepEqual(lab.names(),['glow','smoke','water']);
  assert(lab.started.every(job=>job.material.side===THREE.DoubleSide));
  assert.equal(lab.renderer.metrics().geometry3d_programs_prepared,3);
  assert.equal(lab.renderer.metrics().geometry3d_programs_waiting,0,'all compiled');
  lab.draw({fire:mesh('glow'),sea:mesh('water',{double_sided:false})});
  for(let i=0;i<8;i++){lab.prepare();lab.started.at(-1).done=true;}
  assert.deepEqual(lab.names().slice(3),['glow','smoke','water'],'a new culling needs programs of its own');
  assert(lab.started.slice(3).every(job=>job.material.side===THREE.FrontSide));
});

test('a mesh takes the prepared material, whatever its blend mode, and leaves it for the next one',()=>{
  const lab=setup();
  lab.draw({fire:mesh('glow')});
  for(let i=0;i<8;i++){lab.prepare();lab.started.at(-1).done=true;}
  const prepared=lab.started.find(job=>job.name==='smoke').material;
  lab.draw({puff:mesh('smoke',{blend:'cutout',alpha_cutoff:.2})});
  const drawn=lab.scene.children[0].material;
  assert.equal(drawn,prepared);assert.deepEqual(lab.needed.map(job=>job.name),['glow'],'nothing left to compile for this mesh');
  assert.deepEqual([drawn.transparent,drawn.depthWrite,drawn.blending,drawn.uniforms.unone_alpha_cutoff.value],[false,true,THREE.NoBlending,.2]);
  lab.draw({});assert.equal(lab.scene.children.length,0);
  lab.draw({other:mesh('smoke')});
  const again=lab.scene.children[0].material;
  assert.equal(again,prepared,'its program stayed linked');
  assert.deepEqual([again.transparent,again.depthWrite,again.blending,again.uniforms.unone_alpha_cutoff.value],[true,false,THREE.CustomBlending,-1]);
});

test('an idle material holds no image and goes when the scene drops or changes its shader',()=>{
  const lab=setup();
  lab.draw({puff:mesh('smoke')});
  const material=lab.scene.children[0].material;let disposed=0;material.addEventListener('dispose',()=>disposed++);
  const picture=new THREE.Texture();material.uniforms.unone_texture.value=picture;
  lab.draw({});
  assert.notEqual(material.uniforms.unone_texture.value,picture);assert.equal(disposed,0);
  lab.world.shader_materials={glow,water};
  lab.draw({fire:mesh('glow')});
  assert.equal(disposed,1,'the scene no longer has this shader, also where nothing is prepared');
  delete lab.world.shader_materials;lab.draw({});
  assert.equal(lab.renderer.metrics().geometry3d_idle_materials,0,'a scene without shaders keeps none');
  const edited=setup();edited.draw({puff:mesh('smoke')});
  const old=edited.scene.children[0].material;
  edited.world.shader_materials={smoke:{...smoke,fragment:water.fragment}};
  edited.draw({puff:mesh('smoke')});
  assert.notEqual(edited.scene.children[0].material,old);assert.match(edited.scene.children[0].material.fragmentShader,/bgra/);
});

test('a shader that fails ahead of time is dropped quietly and not tried again',()=>{
  const lab=setup({glow,broken:{fragment:'vec4 unoneShade(vec2 uv, vec4 color){return nothing;}'},invalid:{fragment:'no entry point'},
    unknown:{fragment:'#include <missing>\n'+glow.fragment},water});
  lab.draw({fire:mesh('glow')});
  for(let i=0;i<12;i++){lab.prepare();const job=lab.started.at(-1);job.done=true;job.linked=job.name!=='broken';}
  assert.deepEqual(lab.names(),['glow','broken','water']);
  assert.equal(lab.started[1].disposed,true);assert.equal(lab.renderer.metrics().geometry3d_programs_prepared,2);
  assert.throws(()=>lab.draw({puff:mesh('unknown')}),/Can not resolve #include <missing>/,'the mesh that needs it reports it');
});

test('another output target compiles its own programs, and clear and context loss free everything',()=>{
  const lab=setup({glow});
  lab.draw({fire:mesh('glow')});
  for(let i=0;i<4;i++){lab.prepare('canvas');lab.started.at(-1).done=true;}
  for(let i=0;i<4;i++){lab.prepare('post');lab.started.at(-1).done=true;}
  assert.deepEqual(lab.started.map(job=>job.output),['canvas','post']);
  assert.equal(lab.renderer.metrics().geometry3d_idle_materials,1);
  lab.renderer.clear();
  assert(lab.started.every(job=>job.disposed));assert.equal(lab.renderer.metrics().geometry3d_idle_materials,0);
  const lost=setup({glow,smoke});lost.draw({fire:mesh('glow')});lost.prepare();
  const retired=[];lost.renderer.contextLost(resource=>retired.push(resource));
  assert(retired.includes(lost.started[0].material),'a compile under way goes with the context');
  lost.prepare();assert.equal(lost.started.length,2,'the meshes are still there, so preparing goes on');
});

test('what the materials say compiles from the first picture on, for the sides they name, and the silent ones wait for a mesh',()=>{
  const both=THREE.DoubleSide,one=THREE.FrontSide;
  const lab=setup({glow:{...glow,blend:'additive'},poisoned:{...smoke,blend:'cutout',double_sided:true,also_drawn:[{blend:'opaque'},{double_sided:false}]},
    flash:{...smoke,on_sprites:true},silent:smoke,sky:{...water,blend:'opaque',prepare_first:true}});
  lab.draw({plain:mesh(null)});
  for(let i=0;i<9;i++){lab.prepare();lab.started.at(-1).done=true;}
  const programs=()=>lab.started.map(job=>[job.name,job.material.side]);
  assert.deepEqual(programs(),[['sky',one],['glow',one],['poisoned',both],['poisoned',one]]);
  assert.equal(lab.renderer.metrics().geometry3d_programs_waiting,0);
  lab.draw({ill:mesh('poisoned',{blend:'cutout'})});
  assert.deepEqual(lab.needed,[],'the first who is poisoned waits for nothing');
  for(let i=0;i<4;i++){lab.prepare();lab.started.at(-1).done=true;}
  assert.deepEqual(programs().slice(4),[['silent',both]],'what a mesh shows is no news for the others');
});

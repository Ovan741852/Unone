import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from '../vendor/three/three.core.js';
import {createGeometry3DRenderer,geometry3dBytes} from './geometry3d.js';
import {createWorldCurvature} from './world-curvature.js';
import {InstanceTransfer,InstanceReceiver} from '../shared/instance-transfer.mjs';
import {createWorldFieldPublication} from '../shared/world-field-publication.mjs';

// One triangle: position.xyz, uv, RGBA per vertex; u32 indices.
function triangle(lift=0){
  const v=new Float32Array(27);for(let i=0;i<3;i++){v.set([i,lift,0,i/2,0,1,1,1,1],i*9);}
  return {vertices:new Uint8Array(v.buffer),indices:new Uint8Array(new Uint32Array([0,1,2]).buffer)};
}
const base64=bytes=>Buffer.from(bytes).toString('base64');
const placement={position:{x:0,y:0,z:0},rotation:{x:0,y:0,z:0},scale:{x:1,y:1,z:1}};
function mesh(revision,{lift=0,texture,material={}}={}){
  const t=triangle(lift);
  return {format:'f32le-p3-uv2-rgba4-u32-v1',vertex_count:3,index_count:3,revision,material,
    ...(texture?{texture}:{}),vertices:base64(t.vertices),indices:base64(t.indices)};
}

test('mesh bytes come from base64 or bounded memory views and are copied out of the heap',()=>{
  const t=triangle(2),heap=new ArrayBuffer(4096);new Uint8Array(heap).set(t.vertices,64);new Uint8Array(heap).set(t.indices,512);
  const view={...mesh(1),memory:{vertices:{offset:64,byte_length:108},indices:{offset:512,byte_length:12}}};delete view.vertices;delete view.indices;
  const fromMemory=geometry3dBytes(view,()=>heap);new Uint8Array(heap).fill(0);
  assert.equal(fromMemory.vertices[1],2,'decoded bytes never alias the heap');assert.deepEqual([...fromMemory.indices],[0,1,2]);
  assert.deepEqual(geometry3dBytes(mesh(1,{lift:2})).vertices,fromMemory.vertices);
  assert.throws(()=>geometry3dBytes({...view,memory:{...view.memory,vertices:{offset:4090,byte_length:108}}},()=>heap),/GEOMETRY3D_INVALID/);
  assert.throws(()=>geometry3dBytes({...mesh(1),index_count:4}),/GEOMETRY3D_INVALID/);
  assert.throws(()=>geometry3dBytes({...mesh(1),format:'other'}),/GEOMETRY3D_FORMAT_UNSUPPORTED/);
});

test('meshes rebuild only on a new revision; placement and visibility update in place',()=>{
  const scene=new THREE.Scene(),loaded={state:'pending',texture:new THREE.Texture()};
  const renderer=createGeometry3DRenderer(THREE,scene,{textureFor:()=>loaded,curvature:createWorldCurvature()});
  const specs=new Map([['texture://ground',{kind:'texture2d'}]]);
  assert.equal(renderer.draw({plain:mesh(1),ground:mesh(2,{texture:'texture://ground',material:{filter:'nearest',blend:'cutout'}})},{},specs),true,'a loading texture is pending');
  const plain=scene.children.find(o=>o.material&&!o.material.alphaTest),ground=scene.children.find(o=>o.material.alphaTest===.5);
  assert.equal(plain.visible,true);assert.equal(ground.visible,false,'textured meshes wait for their image');
  assert.equal(plain.geometry.attributes.color.itemSize,4);assert.equal(plain.geometry.index.count,3);
  loaded.state='ready';
  const moved={...placement,position:{x:5,y:0,z:0}};
  assert.equal(renderer.draw({plain:mesh(1),ground:mesh(2,{texture:'texture://ground',material:{filter:'nearest',blend:'cutout'}})},{plain:{transforms:[moved],visible:false}},specs),false);
  assert.equal(renderer.metrics().geometry3d_rebuilds,2,'placement never rebuilds');
  const matrix=new THREE.Matrix4();plain.getMatrixAt(0,matrix);
  assert.equal(matrix.elements[12],5);assert.equal(plain.visible,false);assert.equal(ground.visible,true);
  assert.equal(ground.material.map.magFilter,THREE.NearestFilter);assert.notEqual(ground.material.map,loaded.texture,'sampler state lives on a variant');
  const buffer=plain.geometry.attributes.position.data;
  renderer.draw({plain:mesh(3,{lift:1})},{},specs);
  assert.equal(renderer.metrics().geometry3d_rebuilds,2,'new bytes of the same shape never rebuild');assert.equal(renderer.metrics().geometry3d_updates,1);
  assert.equal(scene.children[0],plain);assert.equal(plain.geometry.attributes.position.data,buffer);assert.equal(plain.geometry.attributes.position.getY(0),1);
  assert.equal(scene.children.length,1,'removed meshes leave the scene');
  renderer.draw({plain:mesh(4,{material:{blend:'cutout'}})},{},specs);
  assert.equal(renderer.metrics().geometry3d_rebuilds,3,'a new material rebuilds');assert.notEqual(scene.children[0],plain);
  renderer.clear();assert.equal(scene.children.length,0);
  assert.throws(()=>renderer.draw({bad:mesh(4,{texture:'texture://missing'})},{},specs),/GEOMETRY3D_TEXTURE_MISSING/);
});

test('the first frame waits only for the pictures of meshes it shows; the draws after it ask for the rest',()=>{
  const scene=new THREE.Scene(),asked=[],states={};
  const renderer=createGeometry3DRenderer(THREE,scene,{curvature:createWorldCurvature(),textureFor:({id})=>{asked.push(id);return states[id]??={state:'pending',texture:new THREE.Texture()};}});
  const named=id=>[`texture://${id}`,{kind:'texture2d',id}],specs=new Map([named('here'),named('hidden'),named('none')]);
  const meshes=Object.fromEntries(['here','hidden','none'].map((id,i)=>[id,mesh(i+1,{texture:`texture://${id}`})]));
  const places={hidden:{transforms:[placement],visible:false},none:{transforms:[]}},draw=paced=>renderer.draw(meshes,places,specs,{},paced);
  assert.equal(draw(false),true);assert.deepEqual(asked,['here']);
  states.here.state='ready';assert.equal(draw(false),false,'nothing on screen is missing');assert.deepEqual([...new Set(asked)],['here']);
  assert.equal(draw(true),true);assert.deepEqual([...new Set(asked)],['here','hidden','none'],'asked for ahead of their use');
  for(const state of Object.values(states))state.state='ready';
  assert.equal(draw(true),false);renderer.draw(meshes,{none:{transforms:[]}},specs,{},true);
  assert.deepEqual(scene.children.filter(child=>child.isInstancedMesh).map(child=>child.visible),[true,true,false]);
});

test('meshes that show nothing ask for their pictures a few at a time, after those that do have theirs',()=>{
  const scene=new THREE.Scene(),asked=[],states={};
  const renderer=createGeometry3DRenderer(THREE,scene,{curvature:createWorldCurvature(),textureFor:({id})=>{if(!states[id])asked.push(id);return states[id]??={state:'pending',texture:new THREE.Texture()};}});
  const ids=['a','b','c','d','e','f','here'],specs=new Map(ids.map(id=>[`texture://${id}`,{kind:'texture2d',id}]));
  const meshes=Object.fromEntries(ids.map((id,i)=>[id,mesh(i+1,{texture:`texture://${id}`})])),places=Object.fromEntries(ids.slice(0,6).map(id=>[id,{transforms:[]}]));
  const draw=()=>renderer.draw(meshes,places,specs,{},true);
  draw();assert.equal(draw(),true);asked.length=0;assert.equal(draw(),true);assert.deepEqual(asked,[],'one on screen still waits');
  states.here.state='ready';assert.equal(draw(),true);for(const id of ['a','b','c','d'])if(states[id])states[id].state='ready';
  for(let i=0;i<4;i++){draw();for(const state of Object.values(states))state.state='ready';}
  assert.equal(draw(),false);assert.deepEqual(Object.keys(states).sort(),ids.toSorted());
});

test('additive meshes add light over the opaque ones, in order, with and without a shader',()=>{
  const scene=new THREE.Scene(),renderer=createGeometry3DRenderer(THREE,scene,{textureFor:()=>null,curvature:createWorldCurvature()});
  const materials={glow:{fragment:'vec4 unoneShade(vec2 uv, vec4 color) { return color; }',uniforms:{}}};
  const draw=(id,material)=>{renderer.draw({[id]:mesh(1,{material})},{},new Map(),{shader_materials:materials});const [object]=scene.children;
    const m=object.material;return [m.blending===THREE.CustomBlending?m.blendDst:m.blending,m.transparent,m.depthWrite,object.renderOrder];};
  assert.deepEqual(draw('plain',{blend:'additive',order:7}),[THREE.OneFactor,true,false,7]);
  assert.deepEqual(draw('shaded',{blend:'additive',order:7,shader:'glow'}),[THREE.OneFactor,true,false,7]);
  assert.deepEqual(draw('smoke',{blend:'transparent',order:2}),[THREE.OneMinusSrcAlphaFactor,true,false,2]);
  assert.deepEqual(draw('stone',{order:2}),[THREE.NormalBlending,false,true,0]);
  // What is painted over the world takes its share from the picture's alpha.
  draw('smoke',{blend:'transparent',order:2});const {blendSrcAlpha,blendDstAlpha}=scene.children[0].material;
  assert.deepEqual([blendSrcAlpha,blendDstAlpha],[THREE.ZeroFactor,THREE.OneMinusSrcAlphaFactor]);
  renderer.clear();
});

test('a mesh is drawn at its place in the list, and only if it is there',()=>{
  const scene=new THREE.Scene(),renderer=createGeometry3DRenderer(THREE,scene,{textureFor:()=>null,curvature:createWorldCurvature()});
  const meshes={ink:mesh(1,{material:{blend:'transparent',order:2}})},draw=picture=>{renderer.draw(meshes,{},new Map(),{picture});return [scene.children[0].visible,scene.children[0].renderOrder];};
  assert.deepEqual(draw({'mesh:ink':{place:2.25}}),[true,2.25]);
  assert.deepEqual(draw({'mesh:ink':{place:2.125}}),[true,2.125],'without building it again');
  assert.equal(renderer.metrics().geometry3d_rebuilds,1);
  assert.equal(draw({})[0],false);
  renderer.clear();
});

test('a plain material whose mesh is gone serves the next mesh of its look, so its program stays linked',()=>{
  const scene=new THREE.Scene(),loaded={state:'ready',texture:new THREE.Texture()};
  const renderer=createGeometry3DRenderer(THREE,scene,{textureFor:()=>loaded,curvature:createWorldCurvature()});
  const specs=new Map([['texture://spark',{kind:'texture2d'}]]),spark=revision=>mesh(revision,{texture:'texture://spark',material:{blend:'additive'}});
  const idle=()=>renderer.metrics().geometry3d_idle_plain_materials;
  renderer.draw({a:spark(1)},{},specs);
  const material=scene.children[0].material;let disposed=0;material.addEventListener('dispose',()=>disposed++);
  assert.ok(material.map,'drawn with its image');
  renderer.draw({},{},specs);
  assert.equal(scene.children.length,0);assert.equal(disposed,0,'three.js would delete its program with its last material');
  assert.equal(material.map,null,'a material no mesh uses holds no image');assert.equal(idle(),1);
  renderer.draw({b:spark(2)},{},specs);
  assert.equal(scene.children[0].material,material,'the next mesh of the look takes it');assert.equal(idle(),0);
  assert.ok(material.map,'and draws its own image');
  renderer.draw({c:mesh(3,{material:{blend:'additive'}})},{},specs);
  assert.notEqual(scene.children[0].material,material,'another look builds its own');assert.equal(idle(),1);
  renderer.draw({d:spark(4),e:spark(5)},{},specs);
  const second=scene.children.map(o=>o.material).find(m=>m!==material);assert.equal(idle(),1,'one of them took it back');
  let secondDisposed=0;second.addEventListener('dispose',()=>secondDisposed++);
  renderer.draw({},{},specs);
  assert.equal(idle(),2,'one spare a look');assert.equal(disposed+secondDisposed,1,'the other goes');
  renderer.clear();assert.equal(idle(),0);assert.equal(disposed+secondDisposed,2,'clearing lets the spares go');
});

test('mesh sampler textures outlive their meshes and leave with their image',()=>{
  const scene=new THREE.Scene(),textures=new Map(),specs=new Map(),disposed=[];
  const renderer=createGeometry3DRenderer(THREE,scene,{curvature:createWorldCurvature(),textureFor:spec=>({state:'ready',texture:textures.get(spec.id)})});
  for(let i=0;i<32;i++){
    const id='tile'+i;specs.set(id,{id,kind:'texture2d'});textures.set(id,new THREE.Texture({width:512,height:512}));
    renderer.draw({land:mesh(i,{texture:id}),border:mesh(i,{texture:id})},{},specs);
    const sampler=scene.children[0].material.map;
    assert.equal(scene.children[1].material.map,sampler);
    sampler.addEventListener('dispose',()=>disposed.push(i));
    renderer.draw({land:mesh(i,{texture:id})},{},specs);
    renderer.draw({},{},specs);assert.equal(disposed.length,i,'no mesh left');
    const version=sampler.version,pixels=textures.get(id).source.version;
    renderer.draw({again:mesh(i,{texture:id})},{},specs);
    assert.equal(scene.children[0].material.map,sampler);assert.equal(sampler.version,version,'a mesh that returns uploads nothing');
    assert.equal(textures.get(id).source.version,pixels);
    // The image goes while a mesh still shows it: the sampler waits for that mesh.
    textures.get(id).dispose();assert.equal(disposed.length,i);
    renderer.draw({},{},specs);assert.equal(disposed.length,i+1);
  }
  assert.deepEqual(disposed,Array.from({length:32},(_,i)=>i));
  assert.equal(renderer.metrics().geometry3d_sampler_variants,0);
  renderer.clear();
  assert.equal(disposed.length,32);
});

test('pictures that arrive together reach the GPU a few a frame, and their meshes wait for them',()=>{
  const scene=new THREE.Scene(),specs=new Map(),textures=new Map(),uploaded=[];let time=0;
  const renderer=createGeometry3DRenderer(THREE,scene,{curvature:createWorldCurvature(),now:()=>time,
    uploadTexture:texture=>{uploaded.push(texture);time+=texture.image.width/200;},textureFor:spec=>({state:'ready',texture:textures.get(spec.id)})});
  const meshes={plain:mesh(1)};
  // 1024 wide: 5 ms each, one a frame. 200 wide: 1 ms each, so four fit the 4 ms.
  for(const [id,width]of [['a',1024],['b',1024],['c',200],['d',200],['e',200],['f',200],['g',200]]){
    specs.set(id,{id,kind:'texture2d'});textures.set(id,new THREE.Texture({width,height:width}));meshes[id]=mesh(1,{texture:id});
  }
  const shown=()=>{const pending=renderer.draw(meshes,{},specs);return [scene.children.filter(child=>child.visible).length-1,pending];};
  assert.deepEqual(shown(),[1,true],'one picture over the budget is all this frame uploads; the untextured mesh draws at once');
  assert.deepEqual(shown(),[2,true]);assert.deepEqual(shown(),[6,true]);assert.deepEqual(shown(),[7,false]);
  assert.deepEqual(shown(),[7,false]);assert.equal(uploaded.length,7,'each picture once');
  assert.equal(new Set(uploaded).size,7);renderer.clear();
});

test('a mesh sampler no mesh uses leaves with its image, and one whose image returned stays',()=>{
  const scene=new THREE.Scene(),source=new THREE.Texture({width:2,height:2});
  const renderer=createGeometry3DRenderer(THREE,scene,{curvature:createWorldCurvature(),textureFor:()=>({state:'ready',texture:source})});
  const specs=new Map([['tile',{kind:'texture2d'}]]),a=mesh(1,{texture:'tile'}),variants=()=>renderer.metrics().geometry3d_sampler_variants;
  renderer.draw({a},{},specs);renderer.draw({},{},specs);assert.equal(variants(),1);
  source.dispose();assert.equal(variants(),0);
  // Context loss disposes the image and keeps using the same object.
  renderer.draw({a},{},specs);source.dispose();renderer.draw({a},{},specs);renderer.draw({},{},specs);assert.equal(variants(),1);
  renderer.clear();assert.equal(variants(),0);
});

test('active samplers track source updates and retire once on context loss',()=>{
  let source=new THREE.Texture({width:2,height:2});
  const scene=new THREE.Scene(),renderer=createGeometry3DRenderer(THREE,scene,{textureFor:()=>({state:'ready',texture:source}),curvature:createWorldCurvature()});
  const specs=new Map([['tile',{kind:'texture2d'}]]);
  const draw=()=>renderer.draw({a:mesh(1,{texture:'tile'}),b:mesh(1,{texture:'tile'}),
    c:mesh(1,{texture:'tile',material:{address:'repeat'}})},{},specs);
  draw();
  const retired=new Set(),textures=[];
  // The renderer supplies geometry, material and each distinct owned sampler.
  renderer.contextLost(value=>{assert.ok(!retired.has(value));retired.add(value);if(value.isTexture)textures.push(value);});
  for(const item of scene.children)if(item.isInstancedMesh)assert.ok(retired.has(item),'instance buffers must retire with their geometry');
  assert.equal(textures.length,2);
  const versions=textures.map(t=>t.version);
  source.image={width:4,height:4};source.needsUpdate=true;
  draw();
  for(const [i,t] of textures.entries()){
    assert.equal(t.image,source.image);assert.ok(t.version>versions[i]);versions[i]=t.version;
  }
  draw();assert.deepEqual(textures.map(t=>t.version),versions);
  const oldSource=source.source;
  source.source=new THREE.Source({width:1,height:1});source.needsUpdate=true;
  draw();
  assert.equal(scene.children[0].material.map,textures[0]);
  for(const texture of textures){
    assert.notEqual(texture.source,source.source);
    assert.notEqual(texture.source,oldSource);
    assert.equal(texture.image,source.image);
  }
  assert.equal(renderer.metrics().geometry3d_sampler_disposes,0);
  source=new THREE.Texture({width:8,height:8});
  draw();assert.equal(renderer.metrics().geometry3d_sampler_variants,4,'the replaced image was not retired');
  renderer.clear();assert.equal(renderer.metrics().geometry3d_sampler_variants,0);
});

test('a pending mesh retains its sampler until the current source is ready',()=>{
  const scene=new THREE.Scene(),source=new THREE.Texture();let pending=false;
  const renderer=createGeometry3DRenderer(THREE,scene,{curvature:createWorldCurvature(),textureFor:spec=>({state:pending&&spec.id==='late'?'pending':'ready',texture:source})});
  const specs=new Map([['now',{id:'now',kind:'texture2d'}],['late',{id:'late',kind:'texture2d'}]]);
  const a=mesh(1,{texture:'now'}),b=mesh(1,{texture:'late'});
  renderer.draw({a,b},{},specs);const first=scene.children[0].material.map;
  let releases=0;first.addEventListener('dispose',()=>releases++);
  source.source=new THREE.Source({width:1,height:1});pending=true;
  assert.equal(renderer.draw({a,b},{},specs),true);assert.equal(releases,0);
  assert.equal(renderer.draw({b},{},specs),true);assert.equal(renderer.metrics().geometry3d_sampler_variants,1);
  pending=false;renderer.draw({b},{},specs);assert.equal(scene.children[0].material.map.image,source.image);
  renderer.clear();assert.equal(releases,1);assert.equal(renderer.metrics().geometry3d_sampler_variants,0);
});

test('immutable placements reuse matrices across draws and mutable placements still update in place',t=>{
  const scene=new THREE.Scene(),renderer=createGeometry3DRenderer(THREE,scene,{});
  const tiles=[structuredClone(placement),structuredClone(placement)],meshes={ground:mesh(1)},specs=new Map();
  const publish=(visible=true)=>createWorldFieldPublication(JSON.stringify({ground:{visible,transforms:tiles}})).value;
  const first=publish(),hidden=publish(false);
  tiles[1].rotation.z=.5;tiles[1].scale.y=2;
  const rotated=publish(),known=new Set([first,hidden,rotated].map(p=>p.ground.transforms));
  const stringify=JSON.stringify;
  t.mock.method(JSON,'stringify',function(value,...rest){
    assert.equal(known.has(value),false,'a published transform array was re-encoded');
    return stringify(value,...rest);
  });
  const draw=p=>renderer.draw(meshes,p,specs);
  draw(first);
  const [ground]=scene.children,version=ground.instanceMatrix.version;
  draw(first);draw(hidden);
  assert.equal(ground.instanceMatrix.version,version);assert.equal(ground.visible,false);
  draw(rotated);
  const matrix=new THREE.Matrix4(),expected=new THREE.Object3D();
  expected.rotation.z=.5;expected.scale.y=2;expected.updateMatrix();ground.getMatrixAt(1,matrix);
  assert.deepEqual(matrix.elements,Array.from(new Float32Array(expected.matrix.elements)));
  assert.equal(ground.instanceMatrix.version,version+1);
  const raw={ground:{transforms:tiles}};
  draw(raw);tiles[1].position.x=9;draw(raw);ground.getMatrixAt(1,matrix);
  assert.equal(matrix.elements[12],9);
  draw(rotated);ground.getMatrixAt(1,matrix);assert.equal(matrix.elements[12],0);
  renderer.clear();
});

test('placements draw as instances and screen billboards carry pixel offsets',()=>{
  const scene=new THREE.Scene(),curvature=createWorldCurvature(),renderer=createGeometry3DRenderer(THREE,scene,{textureFor:()=>null,curvature});
  const tiles=[-128,0,128].map(x=>({...placement,position:{x,y:0,z:0}}));
  renderer.draw({ground:mesh(1)},{ground:{transforms:tiles,visible:true}},new Map());
  const ground=scene.children[0],matrix=new THREE.Matrix4();assert.equal(ground.count,3);ground.getMatrixAt(2,matrix);assert.equal(matrix.elements[12],128);
  renderer.draw({ground:mesh(1)},{ground:{transforms:[...tiles,...tiles],visible:true}},new Map());
  assert.equal(renderer.metrics().geometry3d_rebuilds,2,'outgrowing the instance capacity rebuilds once');assert.equal(scene.children[0].count,6);
  renderer.draw({ground:mesh(1)},{ground:{transforms:[],visible:true}},new Map());assert.equal(scene.children[0].visible,false);
  const v=new Float32Array(33);for(let i=0;i<3;i++)v.set([i,0,0,i*4,-8,0,0,1,1,1,1],i*11);
  const sprite={format:'f32le-p3-o2-uv2-rgba4-u32-v1',vertex_count:3,index_count:3,revision:2,material:{billboard:'screen',depth_bias:.5,blend:'cutout'},
    vertices:base64(new Uint8Array(v.buffer)),indices:base64(new Uint8Array(new Uint32Array([0,1,2]).buffer))};
  renderer.draw({sprite},{},new Map());
  const billboard=scene.children.find(o=>o.geometry.attributes.unoneOffset);
  assert.equal(billboard.geometry.attributes.unoneOffset.getX(1),4);assert.equal(billboard.geometry.attributes.uv.getY(0),0);assert.equal(billboard.material.side,THREE.DoubleSide);
  const projecting=()=>({uniforms:{},vertexShader:'void main(){\n#include <project_vertex>\n}'});
  const shader=projecting();billboard.material.onBeforeCompile(shader);
  assert.match(shader.vertexShader,/attribute vec2 unoneOffset/);assert.match(shader.vertexShader,/unoneBiased/);assert.equal(shader.uniforms.unoneDepthBias.value,.5);
  curvature.viewport(800,600);assert.deepEqual(shader.uniforms.unoneViewport.value,[800,600]);
  // Curvature preparation never replaces a billboard's own projection stage.
  curvature.prepare(scene,{position:{x:0,y:1,z:1},target:{x:0,y:0,z:0},curvature:.1});
  const again=projecting();billboard.material.onBeforeCompile(again);assert.match(again.vertexShader,/unoneBiased/);
});

test('each instance multiplies its vertex colours by its own tint and opacity, white and opaque when none is given',()=>{
  const scene=new THREE.Scene(),renderer=createGeometry3DRenderer(THREE,scene,{textureFor:()=>null,curvature:createWorldCurvature()});
  const three=[0,1,2].map(x=>({...placement,position:{x,y:0,z:0}})),colorOf=(mesh,i)=>[...mesh.geometry.getAttribute('unone_instance_color').array.slice(i*4,i*4+4)];
  renderer.draw({blades:mesh(1,{material:{blend:'transparent'}})},{blades:{transforms:three,visible:true}},new Map());
  const blades=scene.children[0];
  assert.deepEqual(colorOf(blades,2),[1,1,1,1],'untinted instances are white and opaque');
  renderer.draw({blades:mesh(1,{material:{blend:'transparent'}})},{blades:{transforms:three,colors:[[1,1,1,1],[1,1,1,.5],[1,.75,.25,1]],visible:true}},new Map());
  assert.deepEqual([colorOf(blades,1),colorOf(blades,2)],[[1,1,1,.5],[1,.75,.25,1]]);
  // A grown instance capacity keeps working colours; dropping them turns every instance white again.
  const six=[...three,...three],tinted=six.map((_,i)=>[1,1,1,i/10]);
  renderer.draw({blades:mesh(1,{material:{blend:'transparent'}})},{blades:{transforms:six,colors:tinted,visible:true}},new Map());
  assert.deepEqual(colorOf(scene.children[0],5),[1,1,1,Math.fround(.5)]);
  renderer.draw({blades:mesh(1,{material:{blend:'transparent'}})},{blades:{transforms:six,visible:true}},new Map());
  assert.deepEqual(colorOf(scene.children[0],5),[1,1,1,1]);
  // The plain material multiplies three's vertex colour; shader materials multiply the colour they hand unoneShade.
  const stage={uniforms:{},vertexShader:'void main(){\n#include <color_vertex>\n}'};scene.children[0].material.onBeforeCompile(stage);
  assert.match(stage.vertexShader,/attribute vec4 unone_instance_color;/);assert.match(stage.vertexShader,/vColor\*=unone_instance_color;/);
  const shaded={fragment:'vec4 unoneShade(vec2 uv, vec4 color){return color;}'};
  renderer.draw({shaded:{...mesh(2),material:{shader:'shaded'}}},{},new Map(),{shader_materials:{shaded}});
  const material=scene.children.find(o=>o.material.isShaderMaterial).material;
  assert.ok(material.vertexShader.includes('unone_color=color*unone_instance_color;'));
});

test('curvature patches world materials lazily and bends in view space around the target',()=>{
  const scene=new THREE.Scene(),material=new THREE.MeshBasicMaterial(),object=new THREE.Mesh(new THREE.BufferGeometry(),material);scene.add(object);
  const curvature=createWorldCurvature(),flat={position:{x:0,y:3,z:4},target:{x:0,y:0,z:0}};
  curvature.prepare(scene,flat);assert.equal(material.onBeforeCompile.toString(),new THREE.MeshBasicMaterial().onBeforeCompile.toString(),'flat cameras patch nothing');
  curvature.prepare(scene,{...flat,curvature:0.01});assert.equal(object.frustumCulled,false);
  const shader={uniforms:{},vertexShader:'void main(){\n#include <project_vertex>\n}'};material.onBeforeCompile(shader);
  assert.match(shader.vertexShader,/uniform float unoneCurvature/);assert.match(shader.vertexShader,/mvPosition\.y-=unoneCurvature/);
  assert.equal(shader.uniforms.unoneCurvature.value,0.01);assert.equal(shader.uniforms.unoneCurveDistance.value,5);
  assert.match(material.customProgramCacheKey(),/unone-curvature/);
  const custom={uniforms:{},vertexShader:'void main(){gl_Position=vec4(0.);}'};material.onBeforeCompile(custom);
  assert.equal(custom.vertexShader,'void main(){gl_Position=vec4(0.);}','shaders without the projection chunk are untouched');
  const own=new THREE.ShaderMaterial({vertexShader:custom.vertexShader}),version=own.version;scene.add(new THREE.Mesh(new THREE.BufferGeometry(),own));
  curvature.prepare(scene,{...flat,curvature:0.01});assert.equal(own.version,version,'and keep their program');
});

test('packed copies place each instance by its own axes, position and colour, and give way to transforms',()=>{
  const scene=new THREE.Scene(),renderer=createGeometry3DRenderer(THREE,scene,{textureFor:()=>null,curvature:createWorldCurvature()});
  // A sheared, mirrored copy and a plain faded one.
  const records=new Float32Array([2,0,0, .5,-1,0, 0,0,1, 3,0,0, 1,.75,.25,1, 1,0,0, 0,1,0, 0,0,1, 0,0,5, 1,1,1,.5]);
  const packed=revision=>({format:'f32le-axes3-p3-rgba4-v1',count:2,revision,data:base64(new Uint8Array(records.buffer))});
  const material={material:{blend:'transparent',double_sided:true}};
  renderer.draw({blades:mesh(1,material)},{blades:{transforms:[],visible:true}},new Map(),{geometry3d_instances:{blades:packed(7)}});
  const blades=scene.children[0],matrix=new THREE.Matrix4(),point=new THREE.Vector3();
  assert.equal(blades.count,2);assert.equal(blades.visible,true);
  blades.getMatrixAt(0,matrix);point.set(1,1,1).applyMatrix4(matrix);
  assert.deepEqual(point.toArray(),[3+2+.5,-1,1],'vertex (1,1,1) lands at position + x axis + y axis + z axis');
  assert.ok(matrix.determinant()<0,'a mirrored copy keeps its mirror');
  const colorOf=i=>[...blades.geometry.getAttribute('unone_instance_color').array.slice(i*4,i*4+4)];
  assert.deepEqual([colorOf(0),colorOf(1)],[[1,.75,.25,1],[1,1,1,.5]]);
  // Unaligned heap bytes are copied; a wrong length is refused.
  const heap=new ArrayBuffer(260);new Uint8Array(heap).set(new Uint8Array(records.buffer),3);
  const view={format:'f32le-axes3-p3-rgba4-v1',count:2,revision:8,memory:{offset:3,byte_length:128}};
  const fromHeap=createGeometry3DRenderer(THREE,new THREE.Scene(),{textureFor:()=>null,curvature:createWorldCurvature(),memory:()=>heap});
  fromHeap.draw({blades:mesh(1,material)},{blades:{transforms:[],visible:true}},new Map(),{geometry3d_instances:{blades:view}});
  assert.throws(()=>fromHeap.draw({blades:mesh(1,material)},{blades:{transforms:[],visible:true}},new Map(),
    {geometry3d_instances:{blades:{...view,revision:9,count:3}}}),/instance byte count/);
  // Zero copies draw nothing; transforms afterwards rewrite matrices and turn the colours white again.
  renderer.draw({blades:mesh(1,material)},{blades:{transforms:[],visible:true}},new Map(),{geometry3d_instances:{blades:{...packed(9),count:0,data:''}}});
  assert.equal(blades.visible,false);
  renderer.draw({blades:mesh(1,material)},{blades:{transforms:[placement],visible:true}},new Map(),{});
  blades.getMatrixAt(0,matrix);assert.ok(matrix.equals(new THREE.Matrix4()));
  assert.deepEqual(colorOf(0),[1,1,1,1]);assert.equal(blades.visible,true);
});

const row=(...places)=>places.map(x=>({...placement,position:{x,y:0,z:0}}));
const placesOf=mesh=>mesh.visible?Array.from({length:mesh.count},(_,i)=>mesh.instanceMatrix.array[i*16+12]):[];
// What the core says is drawn of a mesh: how many in each detail, and their numbers in memory.
const heapOf=numbers=>{const bytes=new Uint16Array(numbers);return {bytes,view:{offset:0,byte_length:bytes.byteLength}};};
const shownOf=(counts,numbers)=>({counts,...(numbers?{memory:{...heapOf(numbers).view,numbers}}:{})});
const readShown=batch=>heapOf(batch.memory.numbers).bytes.buffer;

test('only the copies the core names are drawn, and nothing is sent while they are the same ones',()=>{
  const scene=new THREE.Scene(),renderer=createGeometry3DRenderer(THREE,scene,{textureFor:()=>null,memory:readShown,curvature:createWorldCurvature()});
  const transforms=row(-40,-5,0,40,5),colors=transforms.map((_,i)=>[i/10,1,1,1]),meshes={posts:mesh(1)};
  const draw=(posts,placed={transforms,colors})=>renderer.draw(meshes,{posts:placed},new Map(),{},true,posts&&{posts});
  draw(null);const [posts]=scene.children;assert.deepEqual(placesOf(posts),[-40,-5,0,40,5],'not named: drawn whole');
  draw(shownOf([3],[1,2,4]));assert.deepEqual(placesOf(posts),[-5,0,5]);
  assert.deepEqual([0,1,2].map(i=>posts.geometry.getAttribute('unone_instance_color').getX(i).toFixed(1)),['0.1','0.2','0.4'],'each keeps its own colour');
  assert.deepEqual([renderer.metrics().geometry3d_copies,renderer.metrics().geometry3d_copies_drawn],[5,3]);
  const sent=posts.instanceMatrix.version;draw(shownOf([3],[1,2,4]));assert.equal(posts.instanceMatrix.version,sent,'the same ones, told again');
  draw(shownOf([1],[3]));assert.deepEqual(placesOf(posts),[40]);
  draw(shownOf([0],[]));assert.equal(posts.visible,false);
  draw(shownOf([1],[0]),{transforms:row(1,300)});assert.deepEqual(placesOf(posts),[1]);
  assert.equal(posts.geometry.getAttribute('unone_instance_color').getX(0),1,'no colours: white again');
  draw(null,{transforms});assert.deepEqual(placesOf(posts),[-40,-5,0,40,5]);
  draw(shownOf([0]),{transforms:row(60)});assert.equal(posts.visible,false,'one copy needs no number');
  draw(null,{transforms:row(-13)});assert.deepEqual(placesOf(posts),[-13]);
  assert.equal(scene.children.length,1);
  for(const bad of [shownOf([1],[5]),shownOf([2],[1]),shownOf([1,1],[0,1]),shownOf([2])])assert.throws(()=>draw(bad,{transforms:row(1)}),/GEOMETRY3D_INVALID: shown/);
  renderer.clear();assert.equal(scene.children.length,0);
});

test('a copy keeps the number the game gave it, whichever are drawn',()=>{
  const scene=new THREE.Scene(),renderer=createGeometry3DRenderer(THREE,scene,{textureFor:()=>null,memory:readShown,curvature:createWorldCurvature()});
  const shader_materials={crowd:{vertex:'vec4 unoneVertex(vec3 position,mat4 model){return model*vec4(position+float(unone_copy),1.0);}',fragment:'vec4 unoneShade(vec2 uv,vec4 color){return color;}'}};
  const meshes={crowd:mesh(1,{material:{shader:'crowd'}})},transforms=row(-40,-5,0,40,5);
  const numbers=shown=>{renderer.draw(meshes,{crowd:{transforms}},new Map(),{shader_materials},true,shown&&{crowd:shown});const [m]=scene.children;return Array.from({length:m.count},(_,i)=>m.instanceMatrix.array[i*16+3]);};
  assert.deepEqual(numbers(null),[0,1,2,3,4]);assert.deepEqual(numbers(shownOf([2],[1,4])),[1,4]);
  // The middle of all copies, which sorts blended meshes: neither the choice nor the numbers move it.
  assert.ok(Math.abs(scene.children[0].boundingSphere.center.x-1)<1e-6);
  renderer.clear();
});

// A quad's two triangles and one simpler level, the first of them.
function leveled(revision,options){
  const indices=Buffer.from(new Uint32Array([0,1,2,2,1,0,0,1,2]).buffer).toString('base64');
  return {...mesh(revision,options),index_count:6,levels:[{index_count:3,size:.1}],indices};
}
test('small copies draw the simpler triangles of the same buffers, and the meshes for it come and go with them',()=>{
  const scene=new THREE.Scene(),image={state:'ready',texture:new THREE.Texture()};
  const renderer=createGeometry3DRenderer(THREE,scene,{textureFor:()=>image,memory:readShown,curvature:createWorldCurvature()});
  const specs=new Map([['texture://bark',{kind:'texture2d'}]]),transforms=row(0,1,2,3),looks={texture:'texture://bark'};
  const draw=(trees,meshes={trees:leveled(1,looks)},places=transforms)=>renderer.draw(meshes,{trees:{transforms:places}},specs,{},true,trees&&{trees});
  draw(null);assert.equal(scene.children.length,1,'no copy is small: nothing more is made');
  const [full]=scene.children;assert.deepEqual([full.geometry.index.count,full.geometry.drawRange],[9,{start:0,count:6}]);
  draw(shownOf([1,2],[3,0,2]));
  const small=scene.children[1];assert.deepEqual([placesOf(full),placesOf(small)],[[3],[0,2]]);
  assert.deepEqual(small.geometry.drawRange,{start:6,count:3});
  assert.equal(small.geometry.index,full.geometry.index);assert.equal(small.geometry.attributes.position,full.geometry.attributes.position);
  assert.equal(small.material,full.material);assert.ok(small.material.map);
  assert.deepEqual([renderer.metrics().geometry3d_copies_drawn,renderer.metrics().geometry3d_copies_simpler],[3,2]);
  draw(shownOf([4,0],[0,1,2,3]));assert.deepEqual([placesOf(full),small.visible],[[0,1,2,3],false]);
  draw(shownOf([0,1]),undefined,row(9));assert.deepEqual([full.visible,placesOf(small)],[false,[9]],'a mesh of one copy');
  // More vertices need other buffers: the simpler mesh is made again from those.
  const more=leveled(2,looks);more.vertex_count=6;more.vertices=base64(new Uint8Array([...triangle().vertices,...triangle(1).vertices]));
  let gone=0;small.geometry.addEventListener('dispose',()=>gone++);
  draw(shownOf([1,1],[0,1]),{trees:more});assert.equal(gone,1);
  assert.equal(scene.children.length,2);assert.equal(scene.children[1].geometry.attributes.position,scene.children[0].geometry.attributes.position);
  assert.throws(()=>draw(null,{trees:{...leveled(3,looks),levels:[{index_count:6,size:.1}]}}),/GEOMETRY3D_INVALID/);
  draw(null,{});assert.equal(scene.children.length,0);renderer.clear();
});

test('the worker sends packed copies once per revision',()=>{
  const sender=new InstanceTransfer(),heap=new ArrayBuffer(256);
  const world=revision=>({world:{frame:revision,geometry3d_instances:{blades:{format:'f32le-axes3-p3-rgba4-v1',count:2,revision,memory:{offset:64,byte_length:128}}}}});
  assert.equal(sender.encode(world(1),heap).updates.length,1);
  assert.equal(sender.encode(world(1),heap).updates.length,0,'an unchanged revision transfers nothing');
  assert.equal(sender.encode(world(2),heap).updates.length,1);
  assert.deepEqual(sender.encode({world:{frame:3}},heap).removed,['geometry3d_instances:blades']);
});

test('the worker sends mesh bytes once per revision and the receiver resolves them',()=>{
  const sender=new InstanceTransfer(),receiver=new InstanceReceiver(),t=triangle(1),heap=new ArrayBuffer(1024);
  new Uint8Array(heap).set(t.vertices,0);new Uint8Array(heap).set(t.indices,200);
  const world=revision=>({world:{frame:revision,geometry3d:{tri:{...mesh(revision),vertices:undefined,indices:undefined,memory:{vertices:{offset:0,byte_length:108},indices:{offset:200,byte_length:12}}}}}});
  const first=sender.encode(world(1),heap);assert.equal(first.updates.length,2);
  const value=receiver.accept(structuredClone(first,{transfer:first.updates.map(u=>u.buffer)}));
  const decoded=geometry3dBytes(value.world.geometry3d.tri,batch=>receiver.memory(batch));assert.equal(decoded.vertices[1],1);
  const again=sender.encode(world(1),heap);assert.equal(again.updates.length,0,'an unchanged revision transfers nothing');
  receiver.accept(structuredClone(again));
  assert.equal(sender.encode(world(2),heap).updates.length,2);
  assert.deepEqual(sender.encode({world:{frame:3}},heap).removed.sort(),['geometry3d:indices:tri','geometry3d:vertices:tri']);
});

test('same-shape revisions upload heap bytes into the existing buffers without aliasing the heap',()=>{
  const scene=new THREE.Scene(),renderer=createGeometry3DRenderer(THREE,scene,{textureFor:()=>null,curvature:createWorldCurvature(),memory:batch=>batch.memory.heap});
  const heap=new ArrayBuffer(4096),bytes=new Uint8Array(heap);
  const viewed=(revision,lift,order,offset)=>{const t=triangle(lift);bytes.set(t.vertices,offset);bytes.set(new Uint8Array(new Uint32Array(order).buffer),offset+200);
    const m={...mesh(revision),memory:{vertices:{offset,byte_length:108,heap},indices:{offset:offset+200,byte_length:12,heap}}};delete m.vertices;delete m.indices;return m;};
  renderer.draw({tri:viewed(1,0,[0,1,2],64)},{},new Map());
  const tri=scene.children[0],index=tri.geometry.index,version=index.version;
  renderer.draw({tri:viewed(2,3,[0,1,2],1001)},{},new Map());
  assert.equal(scene.children[0],tri);assert.equal(tri.geometry.attributes.position.getY(2),3,'unaligned heap bytes are copied');
  assert.equal(index.version,version,'unchanged indices are not uploaded again');
  renderer.draw({tri:viewed(3,3,[2,1,0],1500)},{},new Map());
  assert.deepEqual([...index.array],[2,1,0]);assert.ok(index.version>version);
  bytes.fill(0);assert.equal(tri.geometry.attributes.position.getY(2),3,'the geometry never aliases the heap');
  assert.deepEqual(renderer.metrics(),{geometry3d_meshes:1,geometry3d_rebuilds:1,geometry3d_updates:2,geometry3d_buffer_growths:0,
    geometry3d_pending_buffer_trims:0,geometry3d_buffer_trims:0,geometry3d_trimmed_bytes:0,
    geometry3d_sampler_variants:0,geometry3d_sampler_builds:0,geometry3d_sampler_disposes:0,
    geometry3d_idle_plain_materials:0,geometry3d_copies:1,geometry3d_copies_drawn:1,geometry3d_copies_simpler:0,geometry3d_programs_prepared:0,geometry3d_programs_waiting:0,geometry3d_idle_materials:0});
});

test('retained topology reserves on growth and draws only the current vertices and indices',()=>{
  const scene=new THREE.Scene(),renderer=createGeometry3DRenderer(THREE,scene,{});
  function draw(xs,order,revision,placementX=0){
    const vertices=new Float32Array(xs.length*9);
    xs.forEach((x,i)=>vertices.set([x,i%3===2?1:0,0,0,0,1,1,1,1],i*9));
    const tri={...mesh(revision),vertex_count:xs.length,index_count:order.length,
      vertices:base64(new Uint8Array(vertices.buffer)),indices:base64(new Uint8Array(new Uint32Array(order).buffer))};
    renderer.draw({tri},{tri:{transforms:[{...placement,position:{x:placementX,y:0,z:0}}]}},new Map());
  }
  draw([0,1,0],[0,1,2],1);
  const [object]=scene.children,material=object.material,first=object.geometry;
  assert.equal(first.attributes.position.data.array.length,3*9);assert.equal(first.index.array.length,3);
  let disposals=0;first.addEventListener('dispose',()=>disposals++);
  draw([0,1,0,100,101,100],[0,1,2,3,4,5,0,1,2],2);
  const g=object.geometry,v=g.attributes.position.data,index=g.index;
  assert.equal(scene.children[0],object);assert.equal(object.material,material);assert.notEqual(g,first);assert.equal(disposals,1);
  assert.ok(v.array.length>6*9);assert.ok(index.array.length>9);
  assert.equal(g.attributes.position.count,6);assert.equal(index.count,9);assert.equal(g.drawRange.count,9);
  g.computeBoundingBox();object.computeBoundingSphere();object.computeBoundingBox();
  // A raw caller can change counts while keeping the same revision.
  draw([500,501,500],[0,1,2],2,10);
  assert.equal(object.geometry,g);assert.equal(g.attributes.position.count,3);assert.equal(index.count,3);assert.equal(g.drawRange.count,3);
  assert.equal(g.boundingBox,null);assert.equal(object.boundingSphere,null);assert.equal(object.boundingBox,null);
  assert.equal(g.boundingSphere.center.x,500.5);assert.ok(g.boundingSphere.radius<1,'unused coordinates must not affect bounds');
  object.updateMatrixWorld(true);
  const ray=new THREE.Raycaster(new THREE.Vector3(510.25,.25,1),new THREE.Vector3(0,0,-1));
  assert.equal(ray.intersectObject(object).length,1,'moved triangle stays pickable after shrinking');
  draw([5,6,5,7],[2,1,0,0,1,3],3,10);
  draw([8,9,8],[1,2,0],4);
  assert.equal(g.index,index);assert.equal(g.attributes.position.data,v);
  assert.equal(index.updateRanges.length,1);assert.equal(index.updateRanges[0].count,6,'shorter change preserves a pending index upload');
  assert.equal(v.updateRanges.length,1);assert.equal(v.updateRanges[0].count,4*9);
  draw([8,9,8],[1,2,0,2,1,0],5);
  assert.equal(g.drawRange.count,6);assert.deepEqual(Array.from(index.array.subarray(0,index.count)),[1,2,0,2,1,0]);
  assert.equal(renderer.metrics().geometry3d_rebuilds,1);assert.equal(renderer.metrics().geometry3d_buffer_growths,1);
  renderer.clear();
});

test('vertex and index reservations stop at their published mesh limits',()=>{
  const vc=175000,ic=1100001,vbytes=vc*9*4,ibytes=ic*4,heap=new ArrayBuffer(vbytes+ibytes);
  const source={...mesh(2),vertex_count:vc,index_count:ic,memory:{vertices:{offset:0,byte_length:vbytes},indices:{offset:vbytes,byte_length:ibytes}}};
  const scene=new THREE.Scene(),renderer=createGeometry3DRenderer(THREE,scene,{memory:()=>heap});
  renderer.draw({tri:mesh(1)},{},new Map());renderer.draw({tri:source},{},new Map());
  const g=scene.children[0].geometry;
  assert.equal(g.attributes.position.data.array.length,262144*9);
  assert.equal(g.index.array.length,1572864);
  assert.equal(g.attributes.position.count,vc);assert.equal(g.index.count,ic);assert.equal(g.drawRange.count,ic);
  assert.throws(()=>renderer.draw({tri:{...source,vertex_count:262145}},{},new Map()),/GEOMETRY3D_INVALID: counts/);
  assert.throws(()=>renderer.draw({tri:{...source,index_count:1572867}},{},new Map()),/GEOMETRY3D_INVALID: counts/);
  assert.equal(scene.children[0].geometry,g);renderer.clear();
});

test('large surplus buffers retire after sustained low use; oscillating, removed and cleared meshes leave no queued work',()=>{
  let time=0;
  const rendererScene=new THREE.Scene(),renderer=createGeometry3DRenderer(THREE,rendererScene,{now:()=>time});
  const small=mesh(1),vertexCount=24000,vertices=new Float32Array(vertexCount*9);
  vertices.set(new Float32Array(triangle(0).vertices.buffer));
  const large={...small,revision:2,vertex_count:vertexCount,vertices:base64(new Uint8Array(vertices.buffer))};
  const draw=value=>renderer.draw(value,{},new Map()),stats=()=>renderer.metrics();
  draw({a:small,b:small,drop:small});draw({a:large,b:large,drop:large});
  const [a,b]=rendererScene.children,original=a.geometry,capacity=original.attributes.position.data.array.length;
  const material=a.material,matrices=a.instanceMatrix;
  assert.equal(capacity,36000*9);
  for(let i=0;i<40;i++){
    time+=1000;draw({a:small,b:small,drop:small});assert.equal(stats().geometry3d_pending_buffer_trims,3);
    time+=1000;draw({a:large,b:large,drop:large});assert.equal(stats().geometry3d_pending_buffer_trims,0);
  }
  assert.equal(a.geometry,original);assert.equal(stats().geometry3d_buffer_trims,0);
  draw({a:small,b:small,drop:small});
  draw({a:small,b:small});assert.equal(stats().geometry3d_pending_buffer_trims,2);
  time+=29999;draw({a:small,b:small});assert.equal(a.geometry,original);
  // Retirement must retain the last published bytes, even if a raw caller
  // mutates its packet without advancing the revision.
  const invalid={...small,vertices:'not bytes'};time++;draw({a:invalid,b:invalid});
  assert.equal(a.material,material);assert.equal(a.instanceMatrix,matrices);
  assert.equal(a.geometry.drawRange.count,3);assert.equal(a.geometry.attributes.position.data.array.length,27);
  assert.deepEqual(new Uint8Array(a.geometry.attributes.position.data.array.buffer),triangle(0).vertices);
  assert.equal(b.geometry.attributes.position.data.array.length,capacity);
  assert.equal(stats().geometry3d_buffer_trims,1);assert.equal(stats().geometry3d_trimmed_bytes,(capacity-27)*4);
  time+=999;draw({a:small,b:small});assert.equal(stats().geometry3d_buffer_trims,1);
  time++;draw({a:small,b:small});assert.equal(stats().geometry3d_buffer_trims,2);
  assert.equal(stats().geometry3d_trimmed_bytes,2*(capacity-27)*4);
  draw({a:large});draw({a:small});assert.equal(stats().geometry3d_pending_buffer_trims,1);
  renderer.clear();time+=60000;draw({});assert.equal(stats().geometry3d_pending_buffer_trims,0);assert.equal(stats().geometry3d_buffer_trims,2);
});

test('shader meshes read the layout and stages their scene material declares',()=>{
  const scene=new THREE.Scene(),loaded={state:'ready',texture:new THREE.Texture()};
  const renderer=createGeometry3DRenderer(THREE,scene,{textureFor:()=>loaded,curvature:createWorldCurvature()});
  // Three vertices of position, uv, RGBA, then cell (3 floats) and corner (1).
  const v=new Float32Array(39);for(let i=0;i<3;i++)v.set([i,0,0,0,0,1,1,1,1,10+i,20,30,40+i],i*13);
  const bytes={vertices:base64(new Uint8Array(v.buffer)),indices:base64(new Uint8Array(new Uint32Array([0,1,2]).buffer))};
  const exact={fragment:'vec4 unoneShade(vec2 uv, vec4 color){return color+shade;}',
    vertex:'vec4 unoneVertex(vec3 position, mat4 model){shade=vec4(corner);return vec4(cell.xy*zoom,0.0,1.0);}',
    uniforms:{zoom:2,tint:[1,0,0]},attributes:[{name:'cell',size:3},{name:'corner',size:1}],varyings:[{name:'shade',size:4,interpolation:'flat'}]};
  const land=(revision,material={shader:'exact'})=>({format:'f32le-p3-uv2-rgba4-attr-u32-v1',vertex_count:3,index_count:3,revision,material,texture:'texture://ground',...bytes});
  const specs=new Map([['texture://ground',{kind:'texture2d'}]]),world={shader_materials:{exact},time_seconds:2,frame:120};
  renderer.draw({land:land(1)},{},specs,world);renderer.viewport(10,0,640,480);
  const drawn=scene.children[0],geometry=drawn.geometry,material=drawn.material;
  assert.equal(geometry.attributes.position.data.stride,13);
  assert.deepEqual(['cell','corner'].map(n=>[geometry.attributes[n].itemSize,geometry.attributes[n].offset]),[[3,9],[1,12]]);
  assert.equal(geometry.attributes.corner.getX(2),42);
  assert.ok(material.isShaderMaterial&&material.vertexColors);
  for(const line of ['attribute vec3 cell;','attribute float corner;','flat varying vec4 shade;','uniform float zoom;','uniform vec4 unone_viewport;'])
    assert.ok(material.vertexShader.includes(line),line);
  assert.ok(material.fragmentShader.includes('flat varying vec4 shade;')&&!material.fragmentShader.includes('attribute'));
  assert.equal(material.uniforms.unone_texture.value.isTexture,true);assert.notEqual(material.uniforms.unone_texture.value,loaded.texture,'sampler state lives on a variant');
  assert.deepEqual([material.uniforms.unone_time.value,material.uniforms.unone_frame.value,material.uniforms.unone_viewport.value],[2,120,[10,0,640,480]]);
  assert.equal(material.uniforms.unone_alpha_cutoff.value,-1,'only cutout materials discard');
  // A left-handed camera mirrors the host's world root; game matrices undo it.
  assert.ok(material.vertexShader.includes('#define unone_view (viewMatrix*unone_handedness)')&&material.vertexShader.includes('unone_model=unone_handedness*modelMatrix'));
  assert.equal(material.uniforms.unone_handedness.value.elements[10],1);
  renderer.draw({land:land(1)},{},specs,{...world,camera3d:{handedness:'left'}});
  assert.equal(material.uniforms.unone_handedness.value.elements[10],-1);
  // Uniform values follow the world each frame; an unchanged program never rebuilds.
  renderer.draw({land:land(1)},{},specs,{...world,shader_materials:{exact:{...exact,uniforms:{zoom:3,tint:[0,1,0]}}}});
  assert.equal(scene.children[0],drawn);assert.deepEqual([material.uniforms.zoom.value,material.uniforms.tint.value],[3,[0,1,0]]);
  renderer.draw({land:land(2)},{},specs,world);
  assert.equal(renderer.metrics().geometry3d_updates,1,'new bytes of the same shape upload in place');
  renderer.draw({land:land(2)},{},specs,{shader_materials:{exact:{...exact,fragment:'vec4 unoneShade(vec2 uv, vec4 color){return color;}'}}});
  assert.notEqual(scene.children[0],drawn,'a new program rebuilds the mesh');
  assert.throws(()=>renderer.draw({land:land(3,{shader:'missing'})},{},specs,world),/SHADER_MATERIAL_UNKNOWN/);
  const plain={...exact,attributes:[]};
  assert.throws(()=>renderer.draw({land:land(3)},{},specs,{shader_materials:{exact:plain}}),/GEOMETRY3D_INVALID: byte counts/);
});

test('in-place edits to an unleased shader update values or rebuild its program',()=>{
  const scene=new THREE.Scene(),renderer=createGeometry3DRenderer(THREE,scene,{});
  const spec=new Map(),meshes={ground:mesh(1,{material:{shader:'ground'}})};
  const ground={fragment:'vec4 unoneShade(vec2 uv, vec4 color){return color;}',uniforms:{shade:[1,2]}};
  // Freezing just the outer dictionary does not make the caller's shader immutable.
  const world={shader_materials:Object.freeze({ground})};
  const draw=()=>{renderer.draw(meshes,{},spec,world);return scene.children[0];};
  const first=draw();
  ground.uniforms.shade[0]=3;
  assert.equal(draw(),first);
  assert.deepEqual(first.material.uniforms.shade.value,[3,2]);
  ground.uniforms.shade.push(4);
  const vector=draw();
  assert.notEqual(vector,first);
  assert.match(vector.material.vertexShader,/uniform vec3 shade;/);
  ground.varyings=[{name:'tone',size:3}];
  const varying=draw();
  assert.notEqual(varying,vector);
  ground.varyings[0].interpolation='flat';
  const flat=draw();
  assert.notEqual(flat,varying);
  assert.match(flat.material.fragmentShader,/flat varying vec3 tone;/);
  ground.vertex='vec4 unoneVertex(vec3 position, mat4 model){return model*vec4(position,1.0);}';
  const vertex=draw();
  assert.notEqual(vertex,flat);
  assert.ok(vertex.material.vertexShader.includes(ground.vertex));
  ground.fragment='vec4 unoneShade(vec2 uv, vec4 color){return color*0.5;}';
  const fragment=draw();
  assert.notEqual(fragment,vertex);
  assert.ok(fragment.material.fragmentShader.includes(ground.fragment));
  assert.equal(draw(),fragment);
  renderer.clear();
});

test('meshes sharing a published shader reuse geometry across value changes and rebuild together for a new program',t=>{
  const scene=new THREE.Scene(),renderer=createGeometry3DRenderer(THREE,scene,{});
  const ground={fragment:'vec4 unoneShade(vec2 uv, vec4 color){return color*brightness;}',uniforms:{brightness:1}};
  const materials={ground,water:{...ground}};
  const publish=()=>createWorldFieldPublication(JSON.stringify(materials)).value;
  const meshes={left:mesh(1,{material:{shader:'ground'}}),right:mesh(2,{material:{shader:'ground'}}),lake:mesh(3,{material:{shader:'water'}})};
  const specs=new Map(),draw=shader_materials=>renderer.draw(meshes,{},specs,{shader_materials});
  const first=publish();
  draw(first);
  const [left,right,lake]=scene.children;
  {
    // Escaping the whole GLSL program for every retained mesh was the frame-time regression.
    const stringify=JSON.stringify;
    const spy=t.mock.method(JSON,'stringify',function(...args){
      const result=stringify(...args);
      assert.ok(!result.includes('unoneShade'), 'steady drawing serializes the shader source');
      return result;
    });
    try {draw(first);} finally {spy.mock.restore();}
  }
  materials.ground.uniforms={brightness:0.25};
  draw(publish());
  assert.deepEqual(scene.children,[left,right,lake]);
  assert.deepEqual(scene.children.map(m=>m.material.uniforms.brightness.value),[0.25,0.25,1]);
  materials.ground.fragment+=' // new program';
  draw(publish());
  assert.ok(scene.children.includes(lake));
  assert.ok(!scene.children.includes(left)&&!scene.children.includes(right));
  assert.equal(renderer.metrics().geometry3d_rebuilds,5);
  renderer.clear();
});

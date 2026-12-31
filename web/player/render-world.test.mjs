import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {createRenderWorld} from './render-world.mjs';
import {createPresentationInterpolator} from '../shared/presentation-interpolation.mjs';
import {createWorldFieldPublication} from '../shared/world-field-publication.mjs';
import {createUiTreePublication} from '../shared/ui-tree-publication.mjs';
import * as THREE from '../vendor/three/three.core.js';
import {createGeometry3DRenderer} from '../renderer/geometry3d.js';
import {createWorldCurvature} from '../renderer/world-curvature.js';
import {PARTICLE_VALUES,ParticleRows,particleLayers,placeParticles} from '../shared/particle-rows.mjs';
import {TABLE_FIELDS,advanceTable,keepTable,keepsEntries} from '../shared/world-tables.mjs';

const make=options=>createRenderWorld(createPresentationInterpolator(options));
const descriptor=(offset,byte_length=4)=>({offset,byte_length,revision:'1'});
const entry=offset=>({memory:descriptor(offset),revision:1});
test('no simulation references, save, observation, network or physics internals escape',()=>{
 const frames=make(),reader=frames.createReader();
 const object={id:'e',transform:{x:1},rigidbody:{mass:19},secret:5};
 const source={save_payload:{secret:1},world:{entities:{a:object},audio_events:[{}],network_commands:[{}],
  physics3d:{bodies:{a:{rotation:[0,0,0,1],velocity:[1,2,3]}}},observations:{private:1},future_private:true,
  camera:{position:{x:13}},particles:[{toJSON(){return {id:'p',emitter:'e'};}}]}};
 frames.publish(source);
 object.transform.x=4;source.world.camera.position.x=27;
 reader.submit(false,frame=>{
  assert.deepEqual(Object.keys(frame),['world']);
  assert.deepEqual(Object.keys(frame.world).sort(),['camera','entities','particles','physics3d']);
  assert.deepEqual(frame.world.physics3d.bodies.a,{rotation:[0,0,0,1]});
  assert.deepEqual(frame.world.entities.a,{id:'e',transform:{x:1}});
  assert.equal(frame.world.camera.position.x,13);
  assert.equal(frame.world.particles[0].id,'p');
  assert.throws(()=>{frame.world.entities.a.transform.x=7;},TypeError);
 });
 assert.equal(object.transform.x,4);
});
test('only engine-sealed immutable publications can cross by reference',()=>{
 const frames=make();
 const ui=createUiTreePublication('{"children":[]}').value;
 const lighting=createWorldFieldPublication('{"x":[1]}').value;
 const camera=Object.freeze({position:{x:3}});
 frames.publish({world:{ui,lighting,camera}});
 assert.equal(frames.current.world.ui,ui);assert.equal(frames.current.world.lighting,lighting);
 camera.position.x=5;
 assert.equal(frames.current.world.camera.position.x,3);
});
test('every world field the official renderer and the UI read is published',()=>{
 // What they read is what their sources name: `world.x`, `world?.x` or `(snapshot?.world??snapshot).x`.
 const files=new Set(),read=new Set();
 const follow=url=>{
  // player-completion.mjs calls the outcome of the world's pass `world`.
  if(files.has(url.href)||/\/vendor\/|player-completion/.test(url.href))return;files.add(url.href);const source=readFileSync(url,'utf8');
  for(const [,field]of source.matchAll(/(?<![\w.]|entry)(?:snapshot\??\.)?(?:world\??|\?\.world\?\?snapshot\)\??)\.([a-z][a-z0-9_]*)\b(?!\()/g))read.add(field);
  for(const [,path]of source.matchAll(/\b(?:import|from)\s*\(?['"](\.[^'"]+)['"]/g))follow(new URL(path,url));
 };
 for(const entry of ['renderer/three.js','shared/canvas-ui.mjs','shared/ui-follow.mjs','shared/ui-cursor.mjs'])follow(new URL('../'+entry,import.meta.url));
 for(const name of ['geometry3d','geometry3d_shown','geometry3d_shown_aspect','picture','lighting','particle_effects','projected_world_visible','fx_draw'])assert(read.has(name),`the scan no longer finds ${name}`);
 const world=Object.fromEntries(Array.from(read,name=>[name,{}]));Object.assign(world,{particles:[],physics3d:{bodies:{}},geometry3d_shown_aspect:1.5});
 const frames=make();frames.publish({world});
 assert.deepEqual([...read].filter(name=>!Object.hasOwn(frames.current.world,name)),[]);
 assert.equal(frames.current.world.geometry3d_shown_aspect,1.5);
});
test('entries of a kept table that did not change stay the same objects, are not copied again and not compared as text',()=>{
 const heap=Uint8Array.from({length:4096},(_,i)=>i),at=(offset,byte_length)=>({offset,byte_length});
 const mesh=revision=>({format:'f32le-p3-uv2-rgba4-u32-v1',vertex_count:3,index_count:3,revision,material:{blend:'cutout'},memory:{vertices:at(0,108),indices:at(108,12)}});
 const place=x=>({transforms:[{position:{x,y:0,z:0},rotation:{x:0,y:0,z:0},scale:{x:1,y:1,z:1}}],visible:true});
 new Uint32Array(heap.buffer,108,3).set([0,1,2]);
 const meshes=keepTable({a:mesh(1),b:mesh(2)}),places=keepTable({a:place(0),b:place(1)});
 const frames=make(),reader=frames.createReader(),scene=new THREE.Scene(),stringify=JSON.stringify;let reads=0,texts=0;
 const renderer=createGeometry3DRenderer(THREE,scene,{textureFor(){},curvature:createWorldCurvature(),memory:reader.memory});
 const publish=(world={geometry3d:meshes,geometry3d_placements:places},options)=>{reads=0;return frames.publish({world},()=>{reads++;return heap.buffer;},options);};
 const draw=()=>reader.submit(true,({world})=>{
  texts=0;JSON.stringify=(...args)=>{texts++;return stringify(...args);};
  try{renderer.draw(world.geometry3d,world.geometry3d_placements,new Map(),world);}finally{JSON.stringify=stringify;}
  return world;
 });
 publish();const first=draw();assert(texts>0&&reads===4);assert(keepsEntries(first.geometry3d)&&keepsEntries(first.geometry3d_placements));
 assert.equal(publish().copied,0);const same=draw();assert.equal(texts,0);assert.equal(reads,0);
 assert.equal(same.geometry3d,first.geometry3d);assert.equal(same.geometry3d_placements,first.geometry3d_placements);
 // One mesh of new content, one that moved: the rest of both tables stays.
 const old=first.geometry3d.b.memory.vertices;
 advanceTable(meshes,{b:mesh(3),c:mesh(4)});advanceTable(places,{a:place(7)});assert.equal(publish().copied,240);const next=draw();
 assert.equal(next.geometry3d.a,first.geometry3d.a);assert.notEqual(next.geometry3d.b,first.geometry3d.b);
 assert.equal(next.geometry3d_placements.b,first.geometry3d_placements.b);assert.equal(next.geometry3d_placements.a.transforms[0].position.x,7);
 assert.deepEqual([first.geometry3d.b.revision,Object.keys(first.geometry3d).join()],[2,'a,b'],'a frame published earlier stays as it was');
 assert(Object.isFrozen(next.geometry3d)&&Object.isFrozen(next.geometry3d_placements.a.transforms[0]));
 reader.submit(true,({world})=>{
  assert.throws(()=>reader.memory({memory:old}),/FOREIGN/);assert.equal(reader.memory({memory:world.geometry3d.a.memory.vertices}).byteLength,108);
 });
 // A refused publication changes nothing.
 advanceTable(meshes,{b:{...mesh(5),memory:{vertices:at(-1,4),indices:at(0,4)}}});assert.throws(()=>publish(),/RANGE/);
 reader.submit(true,({world})=>{assert.equal(world,next);assert.equal(reader.memory({memory:world.geometry3d.b.memory.vertices}).byteLength,108);});
 advanceTable(meshes,{b:mesh(5)},['a']);publish();assert.deepEqual(Object.keys(draw().geometry3d),['b','c']);
 reader.submit(true,()=>assert.throws(()=>reader.memory({memory:next.geometry3d.a.memory.vertices}),/FOREIGN/));
 // A complete world has no kept entries, and a new session takes none over.
 publish({geometry3d:{a:mesh(1)},geometry3d_placements:{a:place(0)}});assert(!keepsEntries(draw().geometry3d));
 publish();const before=draw();publish(undefined,{newSession:true});assert.equal(reads,4);assert.notEqual(draw().geometry3d.b,before.geometry3d.b);
 // Values are joined with their materials (below); every other table is there by its own name.
 assert.deepEqual(TABLE_FIELDS.filter(field=>!keepsEntries((publish({[field]:keepTable({})}),draw()[field]))),['shader_uniforms']);
 renderer.clear();
});
test('materials and their values cross apart and are drawn as one definition; a changed value touches nothing else',()=>{
 const shade='vec4 unoneShade(vec2 uv,vec4 color){return color*glow;}',frames=make(),reader=frames.createReader(),scene=new THREE.Scene();
 const heap=new Uint8Array(4096),at=(offset,byte_length)=>({offset,byte_length});new Uint32Array(heap.buffer,108,3).set([0,1,2]);
 const mesh=(revision,shader)=>({format:'f32le-p3-uv2-rgba4-u32-v1',vertex_count:3,index_count:3,revision,material:{shader},memory:{vertices:at(0,108),indices:at(108,12)}});
 const geometry3d=keepTable({a:mesh(1,'fire'),b:mesh(2,'ice')});
 const shader_materials=keepTable({fire:{fragment:shade},ice:{fragment:shade}}),shader_uniforms=keepTable({fire:{glow:1,tint:[1,2]},ice:{glow:2,tint:[3,4]}});
 const started=[],renderer=createGeometry3DRenderer(THREE,scene,{textureFor(){},curvature:createWorldCurvature(),memory:reader.memory,
  compileMesh(mesh){started.push(mesh.material.name);return {ready:()=>true,finish:()=>true};}});
 const place={transforms:[{position:{x:0,y:0,z:0},rotation:{x:0,y:0,z:0},scale:{x:1,y:1,z:1}}],visible:true},geometry3d_placements=keepTable({a:place,b:place});
 const publish=(world,options)=>{frames.publish({world:{geometry3d,geometry3d_placements,...world}},()=>heap.buffer,options);return reader.submit(true,({world})=>{renderer.draw(world.geometry3d,world.geometry3d_placements,new Map(),world);renderer.prepare(world,'screen');return world;});};
 const glow=()=>scene.children.map(({material})=>material.uniforms.glow.value);
 const first=publish({shader_materials,shader_uniforms});
 assert.deepEqual(first.shader_materials,{fire:{fragment:shade,uniforms:{glow:1,tint:[1,2]}},ice:{fragment:shade,uniforms:{glow:2,tint:[3,4]}}});
 assert(!Object.hasOwn(first,'shader_uniforms')&&Object.isFrozen(first.shader_materials.fire.uniforms.tint));
 assert.equal(publish({shader_materials,shader_uniforms}).shader_materials,first.shader_materials,'nothing changed: the same table');
 for(let i=0;i<4;i++)publish({shader_materials,shader_uniforms});
 const {stringify}=JSON,compiled=started.length;let texts=0;JSON.stringify=(...args)=>{texts++;return stringify(...args);};
 advanceTable(shader_uniforms,{fire:{glow:5,tint:[1,2]}});
 let next;try{next=publish({shader_materials,shader_uniforms});}finally{JSON.stringify=stringify;}
 assert.deepEqual([texts,started.length],[0,compiled],'the program is not looked at again');
 assert.notEqual(next.shader_materials.fire,first.shader_materials.fire);assert.equal(next.shader_materials.ice,first.shader_materials.ice);
 assert.deepEqual(glow(),[5,2]);assert.equal(first.shader_materials.fire.uniforms.glow,1,'an earlier frame stays as it was');
 // Another text is another program.
 advanceTable(shader_materials,{ice:{fragment:shade+' '}});assert.equal(publish({shader_materials,shader_uniforms}).shader_materials.fire,next.shader_materials.fire);
 assert(started.length>compiled);
 // A complete world carries whole definitions, as does one that begins a new session with its parts.
 const whole=publish({shader_materials:{fire:{fragment:shade,uniforms:{glow:7,tint:[0,0]}},ice:{fragment:shade,uniforms:{glow:8,tint:[0,0]}}}});
 assert(!keepsEntries(whole.shader_materials));assert.deepEqual(glow(),[7,8]);
 publish({shader_materials,shader_uniforms},{newSession:true});assert.deepEqual(glow(),[5,2]);
 renderer.clear();
});
test('particles over the UI stay rows; the complete list is there for a renderer that asks',()=>{
 const style=(id,layer)=>({id,instance:id,emitter:'e',sprite_shape:'ring',additive:false,...(layer?{layer}:{})});
 const rows=new Float64Array(PARTICLE_VALUES*3).fill(NaN);[0,1,1].forEach((s,i)=>rows.set([s,i,i*10,0,0,1,1,1,1,1,0,0],i*PARTICLE_VALUES));
 const frames=make(),reader=frames.createReader();
 frames.publish({world:placeParticles({frame:1},new ParticleRows([style('low'),style('high','overlay')],rows))});rows.fill(9);
 const frame=reader.submit(true,value=>value),layers=particleLayers(frame.world);
 assert.equal(typeof Object.getOwnPropertyDescriptor(frame.world,'particles').get,'function','nothing put the records together');
 assert.deepEqual(layers.particles.map(p=>p.id),['low/0']);assert(Object.isFrozen(layers.particles[0].color));
 assert.deepEqual([layers.overlay.rows.length,layers.overlay.rows[2],layers.overlay.styles[1].id],[PARTICLE_VALUES*2,10,'high']);
 assert.equal(particleLayers(reader.submit(true,value=>value).world).overlay,layers.overlay,'a repeated draw keeps its buffer');
 assert.deepEqual(frame.world.particles.map(p=>[p.id,p.layer,p.position.x]),[['low/0',undefined,0],['high/1','overlay',10],['high/2','overlay',20]]);
 assert.equal(frame.world.particles,frame.world.particles);assert(Object.isFrozen(frame.world.particles[1].position));
 // Without an overlay, or from the complete JSON, they are the list they were.
 frames.publish({world:{particles:[{id:'x',layer:'overlay',position:{x:1,y:2,z:3},size:1,color:[1,1,1,1]}]}});
 assert.equal(particleLayers(frames.current.world).overlay.rows[2],1);
});
test('remove heap before drawing every packed family, reject forged/outdated handles and retire a reader',()=>{
 const rw=make(),a=rw.createReader(),b=rw.createReader();
 const heap=Uint8Array.from({length:84},(_,i)=>i);
 const world={instances3d:{item:{asset:'a',count:1,memory:descriptor(4,40)}},
  geometry3d:{item:{revision:1,memory:{vertices:descriptor(44),indices:descriptor(48)}}},
  geometry3d_instances:{item:entry(52)},data_textures:{item:entry(56)},geometry3d_shown:{item:entry(60)},
  fx_draw:{rows:entry(64),members:entry(68),format:'example'}};
 assert.equal(rw.publish({world},()=>heap.buffer).copied,68);
 structuredClone(heap.buffer,{transfer:[heap.buffer]});
 let old;
 a.submit(false,({world:w})=>{
  const get=memory=>new Uint8Array(a.memory({memory}))[0];
  old=w.instances3d.item;
  assert.deepEqual([old.memory,...Object.values(w.geometry3d.item.memory),w.geometry3d_instances.item.memory,
   w.data_textures.item.memory,w.geometry3d_shown.item.memory,w.fx_draw.rows.memory,w.fx_draw.members.memory].map(get),
   [4,44,48,52,56,60,64,68]);
  assert.equal(a.memory(old).byteLength,40);
  assert.throws(()=>get({...old.memory}),/FOREIGN/);
  new Uint8Array(a.memory(old)).fill(0);
 });
 assert.throws(()=>a.memory(old),/OUTSIDE_DRAW/);
 a.close();assert.throws(()=>a.submit(true,()=>{}),/READER_NOT_READY/);
 assert.equal(rw.publish({world},()=>assert.fail('unchanged bytes copied')).copied,0);
 b.submit(true,frame=>{
  assert.throws(()=>b.memory(old),/FOREIGN/);
  assert.equal(new Uint8Array(b.memory(frame.world.instances3d.item))[0],4);
 });
 const before=rw.current;
 assert.throws(()=>rw.publish({world},()=>new ArrayBuffer(0),{newSession:true}),/RANGE/);
 assert.equal(rw.current,before);
 const next=new Uint8Array(84).fill(9);
 rw.publish({world},()=>next.buffer,{newSession:true});
 b.submit(true,frame=>assert.equal(new Uint8Array(b.memory(frame.world.instances3d.item))[0],9));
});
test('interpolated transforms and packed rows never replace the canonical frame',()=>{
 let time=0;
 const rw=make({enabled:true,instanceBatches:['a'],now:()=>time}),reader=rw.createReader();
 function publish(frame,x){
  const buffer=new Float32Array([x,0,0,0,0,0,1,1,1,1]).buffer;
  rw.publish({world:{frame,instances3d:{a:{asset:'a',count:1,memory:{offset:0,byte_length:40,revision:String(frame)}}}}},()=>buffer);
 }
 publish(1,0);publish(2,10);time=1000/120;
 const read=snap=>reader.submit(snap,f=>new Float32Array(reader.memory(f.world.instances3d.a))[0]);
 assert.equal(read(false),5);assert.equal(read(true),10);rw.snap();assert.equal(read(false),10);
});
test('a snap pins its own descriptors while the next world is published',()=>{
 let snap;
 const rw=createRenderWorld({reset(){},accept(view,read){snap=()=>new Uint8Array(read(view.world.data_textures.a))[0];}});
 const put=n=>rw.publish({world:{data_textures:{a:{memory:descriptor(0),revision:n}}}},()=>Uint8Array.of(n,0,0,0).buffer);
 put(1);rw.snap();const a=snap;put(2);
 assert.equal(a(),1);assert.equal(snap(),2);
});
test('multipass interpolation uses a single private buffer per draw, including empty scenes',()=>{
 const rw=make({enabled:true,instanceBatches:['a']}),reader=rw.createReader();
 rw.publish({world:{frame:1}});reader.submit(false,f=>assert.equal(f.world.frame,1));
 const bytes=new Float32Array([3,0,0,0,0,0,1,1,1,1]);
 rw.publish({world:{frame:2,instances3d:{a:{asset:'a',count:1,memory:descriptor(0,40)}}}},()=>bytes.buffer);
 reader.submit(false,f=>{
  const a=f.world.instances3d.a,buf=reader.memory(a);
  assert.equal(reader.memory(a),buf);new Float32Array(buf)[0]=55;
 });
 reader.submit(false,f=>assert.equal(new Float32Array(reader.memory(f.world.instances3d.a))[0],3));
});
test('every field of an entity is passed on, or named here',()=>{
 const source=readFileSync(new URL('../../crates/unone-engine/src/world/entity/observed.rs',import.meta.url),'utf8');
 const fields=[...source.match(/pub struct EntitySnapshot \{([^}]*)\}/)[1].matchAll(/pub (\w+):/g)].map(([,name])=>name);
 assert(fields.includes('sprite'));
 const frames=make();frames.publish({world:{entities:{a:Object.fromEntries(fields.map(name=>[name,{}]))}}});
 // Physics is the simulation's: nothing draws from it.
 assert.deepEqual(fields.filter(name=>!Object.hasOwn(frames.current.world.entities.a,name)),['rigidbody'],'add it to entityFields in render-world.mjs');
});
test('an entity the runtime kept is not looked at again, one that is another object is compared',()=>{
 const frames=make(),read=[],watched=id=>({id,get transform(){read.push(id);return {x:1};}});
 const publish=(entities,options)=>{read.length=0;frames.publish({world:{entities}},null,options);return frames.current.world.entities;};
 const a=watched('a'),b=watched('b'),table=keepTable({a,b}),first=publish(table);
 assert.equal(publish(table),first);assert.deepEqual(read,[]);
 const second=publish(keepTable({a,b:watched('b'),c:watched('c')}));
 assert(!read.includes('a'));assert(read.includes('b')&&read.includes('c'));assert.equal(second.a,first.a);assert.equal(second.b,first.b,'equal values keep their object');
 // Entities the runtime does not keep say nothing by being the same object.
 publish({a});assert(read.includes('a'));publish(keepTable({a}));assert(read.includes('a'));
 publish(keepTable({a}),{newSession:true});assert(read.includes('a'));
});
test('entity sharing compares values, detects in-place mutation and does not cross sessions',()=>{
 const frames=make();
 const a={id:'a',transform3d:{position:[1,2,3]},sprite:{asset:'a'},private:1};
 const b={id:'b',mesh3d:{asset:'b'}};
 const publish=(entities,options)=>{frames.publish({world:{entities}},null,options);return frames.current.world.entities;};
 const initial=publish({a,b});
 a.private=2;
 assert.equal(publish(structuredClone({a,b})),initial);
 a.transform3d.position[1]=19;
 const moved=publish({a,b});
 assert.equal(initial.a.transform3d.position[1],2);
 assert.equal(moved.a.transform3d.position[1],19);
 assert.equal(moved.b,initial.b);
 assert.notEqual(moved.a,initial.a);
 assert.ok(Object.isFrozen(moved.a.transform3d.position));
 delete a.sprite;
 assert.equal('sprite' in publish({a,b}).a,false);
 assert.deepEqual(Object.keys(publish({b,a})),['b','a']);
 assert.deepEqual(Object.keys(publish({a})),['a']);
 const special=publish({['__proto__']:b});
 assert.equal(special.__proto__.id,'b');
 assert.notEqual(publish({['__proto__']:b},{newSession:true}).__proto__,special.__proto__);
 assert.throws(()=>publish({a:{transform3d:new Float32Array(2)}}),/UNDECLARED_BUFFER/);
});

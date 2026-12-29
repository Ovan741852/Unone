import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {createRenderWorld} from './render-world.mjs';
import {createPresentationInterpolator} from '../shared/presentation-interpolation.mjs';
import {createWorldFieldPublication} from '../shared/world-field-publication.mjs';
import {createUiTreePublication} from '../shared/ui-tree-publication.mjs';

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
test('every world field the renderer reads is published',()=>{
 const seen=new Set(),reads=new Set();
 const read=url=>{
  if(seen.has(url.href)||url.pathname.includes('/vendor/'))return;
  seen.add(url.href);
  const source=readFileSync(url,'utf8');
  // Not `world.add(…)`: a Three.js group is called so too.
  for(const [,field] of source.matchAll(/\bworld\??\.(\w+)\b(?!\s*\()/g))reads.add(field);
  for(const [,path] of source.matchAll(/\bfrom\s*["'](\.[^"'?]+)/g))read(new URL(path,url));
 };
 read(new URL('../renderer/index.js',import.meta.url));
 // The renderer's own number, and a draw's completion that is called `world`.
 for(const own of ['__aspect','status'])assert.ok(reads.delete(own),own);
 assert.ok(reads.size>20,[...reads].join());
 const frames=make(),world=Object.fromEntries([...reads].map(field=>[field,field==='particles'?[]:field==='physics3d'?{bodies:{}}:{}]));
 frames.publish({world});
 assert.deepEqual([...reads].filter(field=>!Object.hasOwn(frames.current.world,field)),[]);
});

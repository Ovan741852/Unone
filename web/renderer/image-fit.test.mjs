import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from '../vendor/three/three.core.js';
import {createImageFit,installImageFitAccessor,nameTexture} from './image-fit.js';

const image=(width,height)=>({width,height});
const texture=(id,width,height)=>nameTexture(new THREE.Texture(image(width,height)),id);
// 10 world units are 1000 x 1000 pixels: one unit is 100 pixels.
const camera=()=>{const c=new THREE.OrthographicCamera(-5,5,5,-5,.1,100);c.position.z=10;c.updateProjectionMatrix();return c;};
function quad(map,width,height,uv=1){
  const geometry=new THREE.PlaneGeometry(width,height),at=geometry.attributes.uv;
  for(let i=0;i<at.count;i++)at.setXY(i,at.getX(i)*uv,at.getY(i)*uv);
  return new THREE.Mesh(geometry,new THREE.MeshBasicMaterial({map}));
}
const row=(report,id)=>report.images.find(entry=>entry.id===id);

test('a drawn image reports the size the whole image covers, along its own axes, whatever the turn or the sheet cell',()=>{
  const fit=createImageFit(THREE),scene=new THREE.Scene(),plain=quad(texture('plain',800,400),2,1),sheet=quad(texture('sheet',1024,1024),1,1,.25);
  plain.rotation.z=.7;scene.add(plain,sheet);
  fit.start();fit.world(scene,camera(),1000,1000);
  const report=fit.report([{asset_id:'plain',bytes:800*400*4},{asset_id:'sheet',bytes:4194304},{asset_id:'sheet',bytes:4194304},{asset_id:'never',bytes:64}]);
  assert.deepEqual(row(report,'plain'),{id:'plain',bytes:1280000,copies:1,width:800,height:400,drawn_width:200,drawn_height:100,larger_by:4,seen_frames:1,drawn_in:['world'],through_shader:false});
  // One of 4 x 4 cells covers 100 pixels, so the sheet is drawn as if it were 400 wide.
  assert.equal(row(report,'sheet').drawn_width,400);assert.equal(row(report,'sheet').copies,2);assert.equal(row(report,'sheet').bytes,8388608);
  assert.deepEqual([row(report,'never').drawn_width,row(report,'never').larger_by],[0,null]);
  assert.equal(report.held_bytes_estimate,1280000+8388608+64);
  assert.equal(report.fitted_bytes_estimate,Math.round(1280000/16+8388608/(2.56*2.56)));
  assert.equal(report.images[0].id,'sheet','the most memory first');
});

test('screen billboards, the largest instance and shader uniforms count; nothing is kept before start or between measured frames',()=>{
  const fit=createImageFit(THREE),scene=new THREE.Scene(),billboard=quad(texture('billboard',512,512),0.0001,0.0001);
  const corners=[-1.5,1.5,1.5,1.5,-1.5,-1.5,1.5,-1.5];
  billboard.geometry.setAttribute('unoneOffset',new THREE.BufferAttribute(new Float32Array(corners),2));
  const many=new THREE.InstancedMesh(new THREE.PlaneGeometry(1,1),new THREE.MeshBasicMaterial({map:texture('many',64,64)}),3);
  for(const [i,size] of [.5,2,1].entries())many.setMatrixAt(i,new THREE.Matrix4().makeScale(size,size,1));
  const shaded=new THREE.Mesh(new THREE.PlaneGeometry(1,1),new THREE.ShaderMaterial({uniforms:{noise:{value:texture('noise',256,256)},time:{value:1}}}));
  const hidden=quad(texture('hidden',8,8),1,1);hidden.visible=false;
  scene.add(billboard,many,shaded,hidden);
  fit.world(scene,camera(),1000,1000);assert.deepEqual(fit.report().images,[],'off until start()');
  fit.start();fit.world(scene,camera(),1000,1000);
  let report=fit.report();
  assert.deepEqual(report.images.map(entry=>[entry.id,entry.drawn_width,entry.through_shader]),[['billboard',300,false],['many',200,false],['noise',100,true]]);
  many.setMatrixAt(0,new THREE.Matrix4().makeScale(4,4,1));
  for(let i=0;i<9;i++)fit.world(scene,camera(),1000,1000);
  assert.equal(row(fit.report(),'many').drawn_width,200);
  fit.world(scene,camera(),1000,1000);report=fit.report();
  assert.equal(row(report,'many').drawn_width,400,'the largest size seen over the run');assert.equal(report.measured_frames,2);assert.equal(row(report,'many').seen_frames,2);
  fit.start();assert.deepEqual(fit.report().images,[]);
  fit.start({every:3});for(let i=0;i<7;i++)fit.world(scene,camera(),1000,1000);assert.equal(fit.report().measured_frames,3);
});

test('parts outside the screen do not count, and a tilted ground counts as it looks near the viewer',()=>{
  const fit=createImageFit(THREE),scene=new THREE.Scene(),away=quad(texture('away',256,256),1,1),edge=quad(texture('edge',256,256),8,8);
  away.position.x=20;edge.position.x=8;scene.add(away,edge);
  fit.start();fit.world(scene,camera(),1000,1000);
  assert.deepEqual(fit.report().images.map(entry=>[entry.id,entry.drawn_width]),[['edge',800]]);
  const eye=new THREE.PerspectiveCamera(60,1,.1,1000),ground=quad(texture('ground',2048,2048),200,200);
  eye.position.set(0,2,0);eye.lookAt(0,0,-10);ground.rotation.x=-Math.PI/2;
  const flat=new THREE.Scene();flat.add(ground);fit.start();fit.world(flat,eye,1000,1000);
  // Two triangles that pass behind the viewer. The lowest visible ground is about 2.9 units away: 866/2.9 pixels per unit, 200 units.
  const size=row(fit.report(),'ground').drawn_width;
  assert(size>20000&&size<66000,String(size));
});

test('interface quads count the part of the image they show',()=>{
  const fit=createImageFit(THREE),atlas=texture('atlas',1000,500);
  fit.ui(atlas,[50,0],[0,50],[0,0,.5,1]);assert.deepEqual(fit.report().images,[]);
  fit.start();fit.ui(atlas,[50,0],[0,50],[.5,0,0,1]);fit.ui(new THREE.Texture(image(4,4)),[50,0],[0,50],[0,0,1,1]);
  const report=fit.report();
  assert.equal(report.images.length,1);assert.deepEqual([report.images[0].drawn_width,report.images[0].drawn_height,report.images[0].larger_by,report.images[0].drawn_in],[100,50,10,['ui']]);
});

test('the page accessor says when no renderer runs and leaves an existing name alone',()=>{
  const target={};let renderer=null;const remove=installImageFitAccessor(target,()=>renderer);
  assert.throws(()=>target.unonePlayerImageFit.start(),/IMAGE_FIT_UNAVAILABLE/);
  let started=0;renderer={imageFit:{start(){started++;},stop(){},report:()=>({images:[]})}};
  target.unonePlayerImageFit.start();assert.equal(started,1);assert.deepEqual(target.unonePlayerImageFit.report(),{images:[]});
  remove();assert.equal('unonePlayerImageFit' in target,false);
  const taken={unonePlayerImageFit:1};installImageFitAccessor(taken,()=>renderer)();assert.equal(taken.unonePlayerImageFit,1);
});

test('the recording server collects UI source cells without changing the shipped module',async()=>{
  const {recordingModule}=await import('../../scripts/first-pictures.mjs');
  const {readFile}=await import('node:fs/promises');
  const source=await readFile(new URL('./image-fit.js',import.meta.url),'utf8');
  const url='data:text/javascript;base64,'+Buffer.from('const window={};export {window};\n'+recordingModule(source)).toString('base64');
  const probe=await import(url),fit=probe.createImageFit(THREE),sheet=texture('sheet',512,512);
  fit.start({every:1});
  for(let i=0;i<3;i++)fit.ui(sheet,[40,0],[0,40],[0,.25,.25,0]);
  assert.deepEqual([...probe.window.__regions.get('sheet').values()],[[0,.25,.25,0]]);
  assert.deepEqual(fit.report().images[0].drawn_in,['ui']);
});

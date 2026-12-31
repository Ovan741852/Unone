import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from '../vendor/three/three.core.js';
import {createSceneTextures} from './scene-textures.js';
import {createGeometry3DRenderer} from './geometry3d.js';
import {createWorldCurvature} from './world-curvature.js';
import {createDataTextures} from './data-textures.js';

// A renderer that only writes down what is drawn into what.
function fakeRenderer(){
  let target=null;const drawn=[];
  return {drawn,getContext:()=>({getExtension:()=>({})}),getRenderTarget:()=>target,setRenderTarget(next){target=next;},
    render(scene){const uniforms=scene.children[0].material.uniforms;
      drawn.push({into:target,image:uniforms.image.value,depth:uniforms.depthImage.value,encoded:uniforms.encoded.value});}};
}
function worldTarget(width=64,height=32){
  const target=new THREE.WebGLRenderTarget(width,height);target.depthTexture=new THREE.DepthTexture(width,height);return target;
}

test('the picture is copied once a frame, by the first mesh that reads it, at the size of the world',()=>{
  const renderer=fakeRenderer(),pictures=createSceneTextures(THREE,renderer),first=new THREE.Mesh(),second=new THREE.Mesh(),world=worldTarget();
  pictures.begin();pictures.reads(first,true,true);pictures.reads(second,true,true);
  assert.equal(pictures.wanted,true);
  renderer.setRenderTarget(world);first.onBeforeRender();second.onBeforeRender();
  assert.equal(renderer.drawn.length,1);
  assert.equal(renderer.drawn[0].image,world.texture);assert.equal(renderer.drawn[0].depth,world.depthTexture);
  assert.equal(renderer.drawn[0].into.texture,pictures.texture('color'));assert.equal(renderer.drawn[0].into.depthTexture,pictures.texture('depth'));
  assert.equal(renderer.getRenderTarget(),world,'the mesh goes on into the world');
  assert.deepEqual(pictures.metrics(),{scene_texture_copies:1,scene_texture_size:[64,32]});
  pictures.begin();pictures.reads(first,true,true);first.onBeforeRender();
  assert.equal(renderer.drawn.length,2,'the next frame has a picture of its own');
  pictures.dispose();
});

test('nothing is copied without a mesh to read it, nor from a pass that keeps no depth',()=>{
  const renderer=fakeRenderer(),pictures=createSceneTextures(THREE,renderer),mesh=new THREE.Mesh();
  pictures.begin();pictures.reads(mesh,true,false);
  assert.equal(pictures.wanted,false,'a hidden mesh asks for nothing');assert.equal(pictures.metrics().scene_texture_size,null);
  renderer.setRenderTarget(new THREE.WebGLRenderTarget(8,8));mesh.onBeforeRender();
  renderer.setRenderTarget(null);mesh.onBeforeRender();
  assert.equal(renderer.drawn.length,0);
  pictures.reads(mesh,false,true);assert.equal(mesh.onBeforeRender,THREE.Object3D.prototype.onBeforeRender);
  assert.equal(pictures.wanted,false);
});

test('a mesh whose sampler names the scene reads the copies, and only with a camera that fills the picture',()=>{
  const v=new Float32Array(27);for(let i=0;i<3;i++)v.set([i,0,0,i/2,0,1,1,1,1],i*9);
  const base64=bytes=>Buffer.from(bytes).toString('base64');
  const water={format:'f32le-p3-uv2-rgba4-u32-v1',vertex_count:3,index_count:3,revision:1,material:{shader:'water'},
    vertices:base64(new Uint8Array(v.buffer)),indices:base64(new Uint8Array(new Uint32Array([0,1,2]).buffer))};
  const definition={fragment:'vec4 unoneShade(vec4 color,vec2 uv){return texture(behind,uv);}',
    samplers:{behind:{type:'float',source:{scene:'color'}}}};
  const renderer=fakeRenderer(),pictures=createSceneTextures(THREE,renderer),scene=new THREE.Scene();
  const meshes=createGeometry3DRenderer(THREE,scene,{textureFor:()=>null,curvature:createWorldCurvature(),dataTextures:createDataTextures(THREE),sceneTextures:pictures});
  const world={shader_materials:{water:definition},camera3d:{position:{x:0,y:0,z:0}}};
  meshes.draw({water},{},new Map(),world);
  const mesh=scene.children.find(child=>child.isMesh);
  assert.equal(pictures.wanted,true);assert.equal(mesh.material.uniforms.behind.value,pictures.texture('color'));
  meshes.draw({water},{},new Map(),{...world,camera3d:{...world.camera3d,rect:{x:0,y:0,width:.5,height:1}}});
  assert.equal(pictures.wanted,false);assert.notEqual(mesh.material.uniforms.behind.value,pictures.texture('color'));
  meshes.clear();pictures.dispose();
});

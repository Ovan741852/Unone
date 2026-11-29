// Pack a large ordinary transparent layer while retaining Three.js painter order.
// A layer with a shader sprite or a foreign primitive tied at the same depth
// keeps its individual meshes so the transparent sort can interleave objects.
// Packed meshes are hidden only between draw() and restore(), around one
// submission: their visibility otherwise stays the sprite presentation's, so a
// record it skips this frame (its next picture still loading) is not lost.
import { SPRITE_ORDER_BAND } from './sprite-cells.js';
const MIN_SPRITES = 32;
const MAX_TEXTURES = 8;
// offset 2, basis 4, uv rect 4, sampler 1, alpha 1.
const STRIDE = 12;

const fragmentSamples = Array.from({length:MAX_TEXTURES}, (_, index) => {
  const branch = index===MAX_TEXTURES-1 ? 'else'
    : `${index===0?'':'else '}if (unoneSpriteMap < ${index+.5})`;
  return `${branch} sampledDiffuseColor = texture2D(unoneSpriteMaps[${index}], vMapUv);`;
}).join('\n');

function createBatch(THREE,root,plane,layer) {
  const geometry = new THREE.InstancedBufferGeometry();
  geometry.setIndex(plane.index.clone());
  geometry.setAttribute('position',plane.attributes.position.clone());
  geometry.setAttribute('normal',plane.attributes.normal.clone());
  geometry.setAttribute('uv',plane.attributes.uv.clone());
  const textures = Array(MAX_TEXTURES).fill(null);
  const material = new THREE.MeshBasicMaterial({color:0xffffff,transparent:true,opacity:1});
  material.onBeforeCompile=shader=>{
    shader.uniforms.unoneSpriteMaps={value:textures};
    shader.vertexShader=`attribute vec2 unoneOffset;
attribute vec4 unoneBasis;
attribute vec4 unoneUvRect;
attribute float unoneSampler;
attribute float unoneAlpha;
varying float unoneSpriteMap;
varying float unoneSpriteAlpha;
${shader.vertexShader}`;
    shader.vertexShader=shader.vertexShader.replace('#include <uv_vertex>', `#include <uv_vertex>
vMapUv = vec2(uv.x < .5 ? unoneUvRect.x : unoneUvRect.z, uv.y < .5 ? unoneUvRect.y : unoneUvRect.w);
unoneSpriteMap = unoneSampler;
unoneSpriteAlpha = unoneAlpha;`);
    shader.vertexShader=shader.vertexShader.replace('#include <project_vertex>', `
mat4 spriteModelView = mat4(vec4(unoneBasis.xy, 0., 0.), vec4(unoneBasis.zw, 0., 0.),
  vec4(0., 0., 1., 0.), vec4(unoneOffset, modelViewMatrix[3].z, 1.));
vec4 mvPosition = spriteModelView * vec4(transformed, 1.);
gl_Position = projectionMatrix * mvPosition;`);
    shader.fragmentShader=`uniform sampler2D unoneSpriteMaps[${MAX_TEXTURES}];
varying float unoneSpriteMap;
varying float unoneSpriteAlpha;
${shader.fragmentShader}`.replace('#include <map_fragment>',
      `vec4 sampledDiffuseColor;\n${fragmentSamples}\ndiffuseColor *= sampledDiffuseColor;\ndiffuseColor.a *= unoneSpriteAlpha;`);
  };
  const mesh = new THREE.Mesh(geometry,material);
  mesh.frustumCulled=false;
  mesh.position.z=layer/1000;
  mesh.renderOrder=layer;
  root.add(mesh);
  return {mesh,geometry,material,textures,buffer:null};
}

export function createSpriteBatcher(THREE,root,world3d,records,plane) {
  const layers=new Map(),batches=new Map(),foreignLayers=new Set(),textureUnits=new Map(),hidden=[];
  const sortCenter=new THREE.Vector3();
  function forget(layer,batch) {
    root.remove(batch.mesh);
    batch.material.map=null;
    batch.textures.fill(null);
    batch.material.dispose();
    batch.geometry.dispose();
    batches.delete(layer);
  }
  function restore() {
    for(const mesh of hidden)mesh.visible=true;
    hidden.length=0;
  }
  function clear() {
    restore();
    for(const [layer,batch] of batches)forget(layer,batch);
    layers.clear();
    foreignLayers.clear();
    textureUnits.clear();
  }
  function canBatch({safe,rows}) { return safe&&rows.length>=MIN_SPRITES; }
  function collectForeignLayers() {
    world3d.updateMatrixWorld();
    world3d.traverseVisible(object=>{
      const layer=object.renderOrder,entry=layers.get(layer);
      if(!entry||!canBatch(entry))return;
      if(object.isSprite){foreignLayers.add(layer);return;}
      if(!object.isMesh&&!object.isLine&&!object.isPoints)return;
      // With the regular 2D camera, different world z depths sort before/after
      // the entire sprite plane. Only a tie can break the original object ID order.
      let sphere;
      if(object.boundingSphere!==undefined){
        if(!object.boundingSphere)object.computeBoundingSphere();
        sphere=object.boundingSphere;
      } else {
        if(!object.geometry.boundingSphere)object.geometry.computeBoundingSphere();
        sphere=object.geometry.boundingSphere;
      }
      // Sprite orders spread a layer over a band around layer/1000; anything inside it interleaves.
      const z=sortCenter.copy(sphere.center).applyMatrix4(object.matrixWorld).z;
      if(!Number.isFinite(z)||Math.abs(z-layer/1000)<=SPRITE_ORDER_BAND+1e-5)foreignLayers.add(layer);
    });
  }
  function fill(layer,rows,camera) {
    textureUnits.clear();
    for(const row of rows){
      const texture=row.material.map;
      if(!textureUnits.has(texture))textureUnits.set(texture,textureUnits.size);
      if(textureUnits.size>MAX_TEXTURES)return false;
    }
    let batch=batches.get(layer);
    if(!batch||!batch.buffer||batch.buffer.count<rows.length){
      if(batch)forget(layer,batch);
      batch=createBatch(THREE,root,plane,layer);
      const capacity=Math.max(MIN_SPRITES,2**Math.ceil(Math.log2(rows.length)));
      const buffer=new THREE.InstancedInterleavedBuffer(new Float32Array(capacity*STRIDE),STRIDE).setUsage(THREE.DynamicDrawUsage);
      batch.geometry.setAttribute('unoneOffset',new THREE.InterleavedBufferAttribute(buffer,2,0));
      batch.geometry.setAttribute('unoneBasis',new THREE.InterleavedBufferAttribute(buffer,4,2));
      batch.geometry.setAttribute('unoneUvRect',new THREE.InterleavedBufferAttribute(buffer,4,6));
      batch.geometry.setAttribute('unoneSampler',new THREE.InterleavedBufferAttribute(buffer,1,10));
      batch.geometry.setAttribute('unoneAlpha',new THREE.InterleavedBufferAttribute(buffer,1,11));
      batch.buffer=buffer;
      batches.set(layer,batch);
    }
    const first=rows[0].material.map;
    batch.material.map=first;
    batch.textures.fill(first);
    for(const [texture,index] of textureUnits)batch.textures[index]=texture;
    // With an orthographic world camera and a shared layer, Three sorts these
    // transparent meshes by depth (the sprite's order) and then their retained object IDs.
    rows.sort((a,b)=>(a.mesh.position.z-b.mesh.position.z)||(a.mesh.id-b.mesh.id));
    const {array}=batch.buffer;
    for(let i=0;i<rows.length;i++){
      const row=rows[i],{mesh,cellCheck:cell}=row,k=i*STRIDE;
      mesh.updateMatrix();
      const m=mesh.matrix.elements;
      // Match the original CPU model-view multiplication before storing float
      // attributes. Subtracting the camera later in the shader shifts UV
      // interpolation by an ulp at a few nearest-texel boundaries.
      array[k]=m[12]-camera.position.x;array[k+1]=m[13]-camera.position.y;
      array[k+2]=m[0];array[k+3]=m[1];array[k+4]=m[4];array[k+5]=m[5];
      const bottom=1-cell.v-cell.dv,flip=row.desired?.sprite?.flip_x===true;
      // A mirrored sprite swaps the cell's left and right edges.
      array[k+6]=flip?cell.u+cell.du:cell.u;array[k+7]=bottom;
      array[k+8]=flip?cell.u:cell.u+cell.du;array[k+9]=bottom+cell.dv;
      array[k+10]=textureUnits.get(row.material.map);
      array[k+11]=row.material.opacity??1;
      mesh.visible=false;hidden.push(mesh);
    }
    batch.geometry.instanceCount=rows.length;
    batch.mesh.visible=true;
    batch.buffer.clearUpdateRanges();
    batch.buffer.addUpdateRange(0,rows.length*STRIDE);
    batch.buffer.needsUpdate=true;
    return true;
  }
  return {
    draw(eligible,camera) {
      if(!eligible){clear();return;}
      for(const entry of layers.values()){entry.rows.length=0;entry.safe=true;}
      for(const record of records.values()){
        if(!record.mesh.visible)continue;
        const layer=record.mesh.renderOrder;
        let entry=layers.get(layer);
        if(!entry){entry={rows:[],safe:true};layers.set(layer,entry);}
        // Three flips the front face separately for a mirrored mesh.
        const scale=record.mesh.scale;
        if(record.committedSignature!=='basic'||!record.material.map||!record.cellCheck||scale.x*scale.y<=0)entry.safe=false;
        else entry.rows.push(record);
      }
      foreignLayers.clear();
      for(const entry of layers.values()){
        if(!canBatch(entry))continue;
        collectForeignLayers();
        break;
      }
      for(const [layer,entry] of layers){
        const filled=canBatch(entry)&&!foreignLayers.has(layer)&&fill(layer,entry.rows,camera);
        const batch=batches.get(layer);
        if(!filled&&batch)forget(layer,batch);
        if(entry.rows.length===0)layers.delete(layer);
      }
    },
    restore,
    clear,
  };
}

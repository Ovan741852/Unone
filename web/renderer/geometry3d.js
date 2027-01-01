// Retained world-space meshes (api.geometry3d). One instanced mesh per mesh,
// touched only when its content changes. Vertex and index buffers retain
// capacity across topology changes. Placements and visibility
// update in place. The camera places them on the GPU, so camera motion costs
// nothing here. A mesh may name a scene shader material, which brings its own
// vertex stage and declares extra per-vertex attributes after the color.
import {blendState,meshShaderLayout,createMeshShaderMaterial,blendMeshShaderMaterial,applyMeshShaderValues} from './shader-materials.js';
import {createMeshPrograms} from './mesh-programs.js';
import {worldFieldPublication} from '../shared/world-field-publication.mjs';
import {keepsEntries} from '../shared/world-tables.mjs';
import {declarationOf} from '../shared/shader-definitions.mjs';
import {placesOf,readsScene} from '../shared/picture-list.mjs';
import {cloneTexture} from './texture-cache-policy.js';
import {IMAGE_STAGE_PENDING,uploadStaged} from '../shared/image-staging.mjs';
const FORMATS={'f32le-p3-uv2-rgba4-u32-v1':{stride:9,billboard:false},'f32le-p3-o2-uv2-rgba4-u32-v1':{stride:11,billboard:true}};
const ATTRIBUTE_FORMAT='f32le-p3-uv2-rgba4-attr-u32-v1';
const MAX_VERTICES=262144,MAX_INDICES=1572864;
const MIN_TRIM_BYTES=256*1024,TRIM_IDLE_MS=30000,TRIM_INTERVAL_MS=1000;
const IDENTITY={position:{x:0,y:0,z:0},rotation:{x:0,y:0,z:0},scale:{x:1,y:1,z:1}};
const AT_ORIGIN=[IDENTITY];
// Per-instance tint and opacity (setTransforms colors), multiplying the vertex colours. Every mesh carries one, white
// and opaque until a placement names colours.
const INSTANCE_COLOR='unone_instance_color';
function sameVector(a,b){return a.x===b.x&&a.y===b.y&&a.z===b.z;}
function sameColors(a,b){
  if(!Array.isArray(a)||!Array.isArray(b)||a.length!==b.length)return false;
  for(let i=0;i<a.length;i++){const l=a[i],r=b[i];if(l[0]!==r[0]||l[1]!==r[1]||l[2]!==r[2]||l[3]!==r[3])return false;}
  return true;
}
// A plain material multiplies its vertex colour by the instance's; shader materials do it in their generated stage.
function instanceColored(material){
  material.onBeforeCompile=shader=>{
    shader.vertexShader=`attribute vec4 ${INSTANCE_COLOR};\n`+shader.vertexShader.replace('#include <color_vertex>',
      `#include <color_vertex>\n#ifdef USE_COLOR_ALPHA\n\tvColor*=${INSTANCE_COLOR};\n#elif defined(USE_COLOR)\n\tvColor*=${INSTANCE_COLOR}.rgb;\n#endif`);
  };
  material.customProgramCacheKey=()=>'unone-instance-color';
  return material;
}
// A new immutable placement publication can change just one mesh. Compare
// only the matrix inputs when two different frozen arrays reach this mesh.
function sameTransforms(a,b){
  if(a.length!==b.length)return false;
  for(let i=0;i<a.length;i++){
    const left=a[i],right=b[i];
    if(!sameVector(left.position,right.position)||!sameVector(left.rotation,right.rotation)||!sameVector(left.scale,right.scale))return false;
  }
  return true;
}
// The indices a mesh's buffer holds: its own triangles, then those of its simpler levels (geometry3d.setLevels).
const indexTotal=mesh=>(mesh.levels??[]).reduce((sum,level)=>sum+level.index_count,mesh.index_count);
const invalid=message=>{throw Error(`GEOMETRY3D_INVALID: ${message}`);};
// Packed copies (geometry3d.setInstances): 16 f32 each, x/y/z axes and position as the first three rows of the
// matrix's columns, then tint r, g, b and opacity.
const INSTANCE_FORMAT='f32le-axes3-p3-rgba4-v1',INSTANCE_FLOATS=16,MAX_INSTANCES=4096;
// The bytes are only read here, so a heap view serves when aligned; otherwise copy them.
function instanceFloats(entry,memory){
  const count=entry.count;
  if(entry.format!==INSTANCE_FORMAT)throw Error('GEOMETRY3D_FORMAT_UNSUPPORTED: '+entry.format);
  if(!Number.isSafeInteger(count)||count<0||count>MAX_INSTANCES)invalid('instance count');
  let bytes;
  if(entry.memory){
    const view=entry.memory,buffer=memory?.({memory:view});
    if(!(buffer instanceof ArrayBuffer)||!Number.isSafeInteger(view.offset)||view.offset<0||!Number.isSafeInteger(view.byte_length)||view.offset+view.byte_length>buffer.byteLength)invalid('instance memory view');
    bytes=new Uint8Array(buffer,view.offset,view.byte_length);
  }else bytes=decodeBase64(entry.data??'');
  if(bytes.byteLength!==count*INSTANCE_FLOATS*4)invalid('instance byte count');
  return bytes.byteOffset%4===0?new Float32Array(bytes.buffer,bytes.byteOffset,count*INSTANCE_FLOATS):new Float32Array(bytes.slice().buffer);
}
// Unique keys for a record placed from packed copies, so transform and colour lists always rewrite after one.
const PACKED_COLORS=Symbol('packed colours');
function decodeBase64(text){const raw=atob(text),bytes=new Uint8Array(raw.length);for(let i=0;i<raw.length;i++)bytes[i]=raw.charCodeAt(i);return bytes;}
// Interleaved layout of one mesh: the declared attributes of its shader
// material follow the color in the attribute format.
function layoutOf(mesh,materials){
  if(mesh.format!==ATTRIBUTE_FORMAT){const layout=FORMATS[mesh.format];if(!layout)throw Error('GEOMETRY3D_FORMAT_UNSUPPORTED: '+mesh.format);return {...layout,attributes:[]};}
  const id=mesh.material?.shader,definition=materials?.[id];
  if(!definition)throw Error(`SHADER_MATERIAL_UNKNOWN: ${id}`);
  return {...meshShaderLayout(definition),billboard:false};
}
// One mesh's bytes as views into the Wasm heap or a transferred buffer, or
// decoded from base64. Views alias their source: copy before keeping them.
function geometry3dViews(mesh,memory,materials){
  const layout=layoutOf(mesh,materials);
  const vc=mesh.vertex_count,ic=indexTotal(mesh);
  if((mesh.levels??[]).some(level=>!Number.isSafeInteger(level?.index_count)||level.index_count<3||level.index_count%3)||!(mesh.index_count>=3))invalid('levels');
  if(!Number.isSafeInteger(vc)||vc<3||vc>MAX_VERTICES||!Number.isSafeInteger(ic)||ic<3||ic>MAX_INDICES||ic%3)invalid('counts');
  let vertices,indices,aliased=false;
  if(mesh.memory){
    const part=view=>{const buffer=memory?.({memory:view});
      if(!(buffer instanceof ArrayBuffer)||!Number.isSafeInteger(view?.offset)||view.offset<0||!Number.isSafeInteger(view.byte_length)||view.offset+view.byte_length>buffer.byteLength)invalid('memory view');
      return new Uint8Array(buffer,view.offset,view.byte_length);};
    vertices=part(mesh.memory.vertices);indices=part(mesh.memory.indices);aliased=true;
  }else{vertices=decodeBase64(mesh.vertices);indices=decodeBase64(mesh.indices);}
  if(vertices.byteLength!==vc*layout.stride*4||indices.byteLength!==ic*4)invalid('byte counts');
  return {vertices,indices,aliased,...layout};
}
// Copies one mesh's bytes out of the Wasm heap, a transferred buffer or base64.
export function geometry3dBytes(mesh,memory,materials){
  return ownedArrays(geometry3dViews(mesh,memory,materials),mesh.vertex_count,indexTotal(mesh));
}
function ownedArrays({vertices,indices,aliased,...layout},vertexCapacity,indexCapacity){
  function own(bytes,length){
    if(!aliased&&bytes.byteLength===length)return bytes.buffer;
    const result=new Uint8Array(length);result.set(bytes);return result.buffer;
  }
  return {vertices:new Float32Array(own(vertices,vertexCapacity*layout.stride*4)),
    indices:new Uint32Array(own(indices,indexCapacity*4)),...layout};
}
function growCapacity(current,needed,limit){
  return needed<=current?current:Math.min(limit,Math.ceil(needed*1.5));
}
function trimmedCapacity(elements,used,elementBytes){
  return elements>4*used&&(elements-used)*elementBytes>=MIN_TRIM_BYTES?used:elements;
}
function markPrefix(attribute,count){
  // More than one simulation publication can arrive before Three uploads.
  // Keep the union so a shorter submission cannot hide pending suffix writes.
  const pending=attribute.updateRanges[0];
  if(pending)pending.count=Math.max(pending.count,count);
  else attribute.addUpdateRange(0,count);
  attribute.needsUpdate=true;
}
// Unaligned heap offsets are possible, so bytes are compared and copied as bytes.
function sameBytes(a,b){
  if(a.byteLength!==b.byteLength)return false;
  for(let i=0;i<a.length;i++)if(a[i]!==b[i])return false;
  return true;
}

// three.js uploads a picture inside the first draw that samples it, and a 1024x1024 one holds that draw for 6 to 8 ms.
// Meshes that appear together bring theirs together: a battle that opens with a dozen new pictures would hold one
// frame for 100 ms. So a picture is uploaded ahead of its first draw, as many a frame as fit UPLOAD_MS and one at
// least; until its turn it counts as still loading, and its mesh waits for it. No uploadTexture: always ready.
// Before the first frame there is nothing on screen to keep moving: a draw with paced false uploads all it has.
const UPLOAD_MS=4;
// stageTexture(texture): its picture decoded off this thread (../shared/image-staging.mjs), or that it is on its way.
function createUploadPace(uploadTexture,stageTexture,now){
  let uploaded=new WeakSet(),spent=0;
  return {
    begin(paced){spent=paced?0:-Infinity;},
    ready(texture){
      if(!uploadTexture||uploaded.has(texture))return true;
      if(spent>=UPLOAD_MS)return false;
      const staged=stageTexture?.(texture)??null;if(staged===IMAGE_STAGE_PENDING)return false;
      const start=now();if(staged)uploadStaged(texture,staged,uploadTexture);else uploadTexture(texture);spent+=now()-start;uploaded.add(texture);return true;
    },
    reset(){uploaded=new WeakSet();},
  };
}
// Meshes that show nothing yet ask for their pictures a few at a time, and only once those that do have theirs.
const AHEAD=4;
function createPictureQueue(){
  let settled=true,paced=true,pending=false,showing=false,ahead=0;
  return {
    begin(value){paced=value;pending=showing=false;ahead=0;},
    // A mesh the first frame has no copy of does not hold it back: the draws that follow ask for its pictures.
    postpones(unseen){
      if(!unseen||paced&&settled&&ahead<AHEAD)return false;
      if(paced)pending=true;
      return true;
    },
    waits(unseen){pending=true;if(unseen)ahead++;else showing=true;},
    // Whether any picture is still to come.
    end(){settled=!showing;return pending;},
  };
}
// uploadTexture(texture): puts it on the GPU now (WebGLRenderer.initTexture).
const BUILT={ready:()=>true};
export function createGeometry3DRenderer(THREE,scene,{textureFor,memory,curvature,dataTextures,sceneTextures=null,compileMesh,uploadTexture=null,stageTexture=null,now=()=>performance.now()}){
  const uploads=createUploadPace(uploadTexture,stageTexture,now),pictures=createPictureQueue();
  const records=new Map(),variants=new Map(),object=new THREE.Object3D();let rebuilds=0,updates=0,bufferGrowths=0,samplerBuilds=0,samplerDisposes=0;
  const pendingTrims=new Map();let nextTrim=0,bufferTrims=0,trimmedBytes=0;
  // Engine values every mesh shader reads; materials share these objects.
  const shared={unone_time:{value:0},unone_frame:{value:0},unone_viewport:{value:[0,0,1,1]},unone_handedness:{value:new THREE.Matrix4()}};
  let copiesPlaced=0,copiesDrawn=0,copiesSimpler=0;
  let white=null;const blank=()=>{if(!white){white=new THREE.DataTexture(new Uint8Array([255,255,255,255]),1,1);white.needsUpdate=true;}return white;};
  // Meshes share the sampler variants of an image. A variant outlives its last mesh, so a mesh that comes back uploads
  // nothing; it goes when the texture cache retires the image, or with its last mesh after that.
  function releaseSampler(record){
    const sample=record.sampler;if(!sample)return;
    record.sampler=null;
    if(!--sample.users&&sample.group.retired)retireSampler(sample);
  }
  function retireSampler(sample){
    const group=sample.group;group.samples.delete(sample.key);
    if(!group.samples.size){variants.delete(sample.source);sample.source.removeEventListener('dispose',group.retire);}
    sample.texture.dispose();samplerDisposes++;
  }
  function retireSamplers(group){
    group.retired=true;
    for(const sample of [...group.samples.values()])if(!sample.users)retireSampler(sample);
  }
  function sampled(record,source,filter,address){
    let sample=record.sampler;
    const pixels=source.source;
    let group=sample?.source===source?sample.group:variants.get(source);
    if(!group){
      group={samples:new Map(),pixels,version:source.version,dataVersion:pixels.version,image:pixels.data,ready:pixels.dataReady,retired:false,retire:()=>retireSamplers(group)};
      variants.set(source,group);source.addEventListener('dispose',group.retire);
    }else if(group.version!==source.version||group.pixels!==pixels||group.dataVersion!==pixels.version||group.image!==pixels.data||group.ready!==pixels.dataReady){
      // Three tracks uploads per Source. Different sampler modes can map to
      // different GPU textures, so they need independent upload versions.
      for(const active of group.samples.values()){
        active.texture.source.data=pixels.data;active.texture.source.dataReady=pixels.dataReady;active.texture.needsUpdate=true;
      }
      group.pixels=pixels;group.version=source.version;group.dataVersion=pixels.version;group.image=pixels.data;group.ready=pixels.dataReady;
    }
    group.retired=false;
    if(sample?.source!==source||sample.filter!==filter||sample.address!==address){
      const key=filter+':'+address;sample=group.samples.get(key);
      if(!sample){
        const texture=cloneTexture(source),mode=filter==='nearest'?THREE.NearestFilter:THREE.LinearFilter;
        texture.source=new THREE.Source(pixels.data);texture.source.dataReady=pixels.dataReady;
        texture.minFilter=texture.magFilter=mode;texture.generateMipmaps=false;
        texture.wrapS=texture.wrapT=address==='repeat'?THREE.RepeatWrapping:THREE.ClampToEdgeWrapping;texture.needsUpdate=true;
        sample={source,group,key,filter,address,texture,users:0};group.samples.set(key,sample);samplerBuilds++;
      }
      sample.users++;releaseSampler(record);record.sampler=sample;
    }
    return sample.texture;
  }
  const programs=createMeshPrograms(THREE,{blank,compile:compileMesh,
    create:(shader,definition,side)=>createMeshShaderMaterial(THREE,shader,definition,{shared,texture:blank(),side})});
  // A plain material whose mesh is gone stays, one per look, and serves the next mesh of that look. three.js deletes a
  // program as soon as no material uses it, and linking it again makes the frame wait (up to about 8 ms in a browser),
  // so an effect mesh that came and went would link its program every time it came. Shader meshes have the same in
  // mesh-programs.js.
  const spareLooks=new Map(),looks=new WeakMap();
  function spare(material){
    const look=looks.get(material);
    if(look===undefined||spareLooks.has(look)){material.dispose();return;}
    material.map=null; // a material no mesh uses holds no image
    spareLooks.set(look,material);
  }
  // The meshes that draw a record's simpler copies share its vertex and index buffers, and so leave whenever its
  // geometry does.
  function dropSimpler(record){
    for(const simpler of record.simpler)if(simpler){scene.remove(simpler);simpler.geometry.dispose();simpler.dispose();}
    record.simpler=[];record.row=undefined;
  }
  function dispose(record){
    dropSimpler(record);scene.remove(record.mesh);releaseSampler(record);record.mesh.geometry.dispose();record.mesh.dispose();
    if(record.source)programs.release(record.source,record.mesh.material);else spare(record.mesh.material);
  }
  // Compare shader source strings directly. Serializing both stages per mesh
  // per draw used to escape thousands of unchanged characters each time.
  const interfaces=new WeakMap();
  function shaderInterface(definition,leased){
    if(!definition)return null;
    // The publication owns a deeply frozen tree. Other callers may mutate a
    // definition in place, so their interface must be read on every draw.
    const sealed=declarationOf(definition)??(leased?definition:null);
    if(sealed&&interfaces.has(sealed))return interfaces.get(sealed);
    const key=JSON.stringify([definition.attributes??[],definition.varyings??[],
      Object.entries(definition.uniforms??{}).map(([name,value])=>[name,Array.isArray(value)?value.length:1]),
      Object.entries(definition.samplers??{}).map(([name,sampler])=>[name,sampler.type??'float'])]);
    if(sealed)interfaces.set(sealed,key);
    return key;
  }
  // Points each declared sampler at its bound texture; false while an asset loads. `scenes`: scene-textures.js, or null
  // where a mesh cannot read the picture and what would show it reads zero.
  function bindSamplers(material,definition,specs,scenes){
    let ready=true;
    for(const [name,sampler]of Object.entries(definition.samplers??{})){
      const source=sampler.source,kind=sampler.type??'float';let texture=dataTextures.zero(kind);
      if(source?.data!==undefined){
        texture=dataTextures.get(source.data);if(!texture)throw Error(`DATA_TEXTURE_MISSING: ${source.data}`);
        if(dataTextures.integer(source.data)!==(kind==='int'))throw Error(`SHADER_TEXTURE_TYPE: ${name}`);
      }else if(source?.asset!==undefined){
        const spec=specs.get(source.asset);if(spec?.kind!=='texture2d')throw Error(`SHADER_TEXTURE_MISSING: ${source.asset}`);
        const loaded=textureFor(spec);if(!loaded)throw Error(`SHADER_TEXTURE_LOADER_MISSING: ${source.asset}`);if(loaded.error)throw loaded.error;
        if(loaded.state==='ready'&&uploads.ready(loaded.texture))texture=loaded.texture;else ready=false;
      }else if(source?.scene!==undefined)texture=scenes?.texture(source.scene)??texture;
      material.uniforms[name].value=texture;
    }
    return ready;
  }
  function update(id,record,mesh,materials){
    const views=geometry3dViews(mesh,memory,materials),geometry=record.mesh.geometry;
    const interleaved=geometry.attributes.position.data,index=geometry.index;
    const vertexCapacity=interleaved.array.length/interleaved.stride,indexCapacity=index.array.length;
    const total=indexTotal(mesh),topologyChanged=interleaved.count!==mesh.vertex_count||index.count!==total||geometry.drawRange.count!==mesh.index_count;
    if(mesh.levels?.length)record.row=undefined; // its triangles may be others
    if(mesh.vertex_count>vertexCapacity||total>indexCapacity){
      record.mesh.geometry=setInstanceColors(buildGeometry(mesh,views,growCapacity(vertexCapacity,mesh.vertex_count,MAX_VERTICES),
        growCapacity(indexCapacity,total,MAX_INDICES)),record.capacity,geometry);
      dropSimpler(record);geometry.dispose();bufferGrowths++;
    }else{
      const {vertices,indices}=views;
      new Uint8Array(interleaved.array.buffer,interleaved.array.byteOffset,vertices.byteLength).set(vertices);
      markPrefix(interleaved,mesh.vertex_count*interleaved.stride);
      const current=new Uint8Array(index.array.buffer,index.array.byteOffset,indices.byteLength);
      if(!sameBytes(current,indices)){current.set(indices);markPrefix(index,total);}
      if(topologyChanged){
        interleaved.count=mesh.vertex_count;index.count=total;
        geometry.setDrawRange(0,mesh.index_count);geometry.boundingBox=null;geometry.computeBoundingSphere();
      }
    }
    if(topologyChanged){
      record.mesh.boundingSphere=null;record.mesh.boundingBox=null;
      const active=record.mesh.geometry,position=active.attributes.position.data,index=active.index;
      const vertexCapacity=position.array.length/position.stride;
      const vertices=trimmedCapacity(vertexCapacity,position.count,position.stride*4)<vertexCapacity;
      const indices=trimmedCapacity(index.array.length,index.count,4)<index.array.length;
      if(vertices||indices){
        const previous=pendingTrims.get(id);
        if(!previous||previous.vertices!==vertices||previous.indices!==indices){
          pendingTrims.delete(id);pendingTrims.set(id,{deadline:now()+TRIM_IDLE_MS,vertices,indices});
        }
      }else pendingTrims.delete(id);
    }
    updates++;
  }
  // Only meshes that have fallen far below their high-water mark enter the
  // queue. Repeated growth cancels retirement; stationary meshes need no scan.
  function trimIdleBuffers(meshes,materials){
    if(!pendingTrims.size)return;
    const [id,{deadline}]=pendingTrims.entries().next().value,time=now();
    if(time<deadline||time<nextTrim)return;
    const record=records.get(id),geometry=record.mesh.geometry,v=geometry.attributes.position.data,index=geometry.index;
    const vertexCapacity=trimmedCapacity(v.array.length/v.stride,v.count,v.stride*4);
    const indexCapacity=trimmedCapacity(index.array.length,index.count,4);
    const mesh=meshes[id],views={...layoutOf(mesh,materials),aliased:true,
      vertices:new Uint8Array(v.array.buffer,v.array.byteOffset,v.count*v.stride*4),
      indices:new Uint8Array(index.array.buffer,index.array.byteOffset,index.count*4)};
    record.mesh.geometry=setInstanceColors(buildGeometry(mesh,views,vertexCapacity,indexCapacity,geometry),record.capacity,geometry);
    dropSimpler(record);
    trimmedBytes+=v.array.byteLength+index.array.byteLength-(vertexCapacity*v.stride+indexCapacity)*4;
    bufferTrims++;pendingTrims.delete(id);nextTrim=time+TRIM_INTERVAL_MS;geometry.dispose();
  }
  function material(mesh,billboard,definition,source){
    const m=mesh.material??{},blend=m.blend??'opaque';
    // Screen billboards face the viewer by construction, so they never cull.
    const side=m.double_sided||billboard?THREE.DoubleSide:THREE.FrontSide;
    if(source){source.side=side;return blendMeshShaderMaterial(THREE,programs.acquire(source,definition),blend,m.alpha_cutoff??.5);}
    const look=JSON.stringify([blend,side,billboard,blend==='cutout'?(m.alpha_cutoff??.5):0,billboard?(m.depth_bias??0):0,Boolean(mesh.texture)]);
    const kept=spareLooks.get(look);if(kept){spareLooks.delete(look);return kept;}
    const basic=instanceColored(new THREE.MeshBasicMaterial({vertexColors:true,...blendState(THREE,blend),
      alphaTest:blend==='cutout'?(m.alpha_cutoff??.5):0,side}));
    if(billboard)curvature.billboard(basic,m.depth_bias??0);
    looks.set(basic,look);
    return basic;
  }
  function buildGeometry(mesh,views,vertexCapacity,indexCapacity,previousBounds){
    const {vertices,indices,stride,billboard,attributes}=ownedArrays(views,vertexCapacity,indexCapacity),geometry=new THREE.BufferGeometry();
    const interleaved=new THREE.InterleavedBuffer(vertices,stride),at=billboard?2:0;
    interleaved.count=mesh.vertex_count;
    geometry.setAttribute('position',new THREE.InterleavedBufferAttribute(interleaved,3,0));
    if(billboard)geometry.setAttribute('unoneOffset',new THREE.InterleavedBufferAttribute(interleaved,2,3));
    geometry.setAttribute('uv',new THREE.InterleavedBufferAttribute(interleaved,2,3+at));
    geometry.setAttribute('color',new THREE.InterleavedBufferAttribute(interleaved,4,5+at));
    for(const a of attributes)geometry.setAttribute(a.name,new THREE.InterleavedBufferAttribute(interleaved,a.size,a.offset));
    const index=new THREE.BufferAttribute(indices,1);index.count=indexTotal(mesh);
    geometry.setIndex(index);geometry.setDrawRange(0,mesh.index_count);
    if(previousBounds){geometry.boundingSphere=previousBounds.boundingSphere;geometry.boundingBox=previousBounds.boundingBox;}
    else geometry.computeBoundingSphere();
    return geometry;
  }
  // The instance colours of a new geometry: those of the one it replaces, or white and opaque.
  function setInstanceColors(geometry,capacity,previous){
    const kept=previous?.getAttribute(INSTANCE_COLOR),array=new Float32Array(capacity*4).fill(1);
    if(kept)array.set(kept.array.subarray(0,Math.min(kept.array.length,array.length)));
    geometry.setAttribute(INSTANCE_COLOR,new THREE.InstancedBufferAttribute(array,4).setUsage(THREE.DynamicDrawUsage));
    return geometry;
  }
  function build(mesh,capacity,materials,source){
    const views=geometry3dViews(mesh,memory,materials),geometry=setInstanceColors(buildGeometry(mesh,views,mesh.vertex_count,indexTotal(mesh)),capacity);
    const {billboard}=views;
    const m=mesh.material??{},instanced=new THREE.InstancedMesh(geometry,material(mesh,billboard,materials?.[m.shader],source),capacity);
    instanced.instanceMatrix.setUsage(THREE.DynamicDrawUsage);instanced.frustumCulled=false;
    rebuilds++;return instanced;
  }
  // The mesh that draws a record's copies of one simpler level: the same vertices and material, other triangles.
  function simplerMesh(record,level){
    const kept=record.simpler[level];if(kept)return kept;
    const full=record.mesh,geometry=new THREE.BufferGeometry();
    for(const [name,attribute]of Object.entries(full.geometry.attributes))if(name!==INSTANCE_COLOR)geometry.setAttribute(name,attribute);
    geometry.setIndex(full.geometry.index);geometry.boundingSphere=full.geometry.boundingSphere;
    const instanced=new THREE.InstancedMesh(setInstanceColors(geometry,record.capacity),full.material,record.capacity);
    instanced.instanceMatrix.setUsage(THREE.DynamicDrawUsage);instanced.frustumCulled=false;
    scene.add(instanced);return record.simpler[level]=instanced;
  }
  // The numbers of the copies a row of `geometry3d_shown` draws: those in full detail, then each level's; one copy has none.
  function numbersOf(row,count){
    const total=row.counts.reduce((sum,n)=>sum+n,0);
    if(!row.memory)return total>count?invalid('shown copies'):new Uint16Array(total);
    const view=row.memory,buffer=memory?.({memory:view});
    if(!(buffer instanceof ArrayBuffer)||view.byte_length!==total*2||!Number.isSafeInteger(view.offset)||view.offset<0||view.offset+view.byte_length>buffer.byteLength)invalid('shown copies');
    const numbers=view.offset%2===0?new Uint16Array(buffer,view.offset,total):new Uint16Array(buffer.slice(view.offset,view.offset+view.byte_length));
    return numbers.some(n=>n>=count)?invalid('shown copies'):numbers;
  }
  // Puts the copies to draw one after the other into the buffers of the mesh of their level. While they are the same
  // ones nothing is sent to the GPU.
  function place(record,mesh,row,count){
    const {all}=record;
    if(record.row===row&&!all.changed)return;
    const numbers=row?numbersOf(row,count):null,counts=row?.counts??[count];
    if(counts.length>1+(mesh.levels?.length??0))invalid('shown levels');
    const same=!all.changed&&record.row!==undefined&&all.counts.length===counts.length&&counts.every((n,level)=>n===all.counts[level])&&
      (numbers?numbers.every((n,k)=>n===all.seen[k]):all.seen.subarray(0,count).every((n,k)=>n===k));
    record.row=row;if(same)return;
    let at=0,start=0;
    for(let level=0;level<=record.simpler.length||level<counts.length;level++){
      const shown=counts[level]??0,range=level?mesh.levels?.[level-1]?.index_count??0:mesh.index_count;
      const target=level?shown?simplerMesh(record,level-1):record.simpler[level-1]:record.mesh;
      if(target){
        const matrices=target.instanceMatrix,colors=target.geometry.getAttribute(INSTANCE_COLOR);
        for(let k=0;k<shown;k++){
          const from=numbers?numbers[at+k]:k;all.seen[at+k]=from;
          for(let n=0;n<16;n++)matrices.array[k*16+n]=all.matrices[from*16+n];
          for(let n=0;n<4;n++)colors.array[k*4+n]=all.colors[from*4+n];
        }
        target.count=shown;target.geometry.setDrawRange(start,range);
        if(shown){markPrefix(matrices,shown*16);markPrefix(colors,shown*4);}
      }
      at+=shown;start+=range;
    }
    all.changed=false;all.counts=[...counts];
  }
  // Three.js sorts meshes of one place, as solid ones are, by the middle of all their copies when they are first drawn.
  // Which of them are in sight just then must not change that, nor the number in a matrix's corner.
  const sortMatrix=new THREE.Matrix4();
  function measureCopies(record,count){
    const matrices=record.all?.matrices??record.mesh.instanceMatrix.array,one=record.mesh.geometry.boundingSphere.clone(),sum=one.clone().makeEmpty();
    for(let i=0;i<count;i++){sortMatrix.fromArray(matrices,i*16);sortMatrix.elements[3]=0;sum.union(one.copy(record.mesh.geometry.boundingSphere).applyMatrix4(sortMatrix));}
    record.mesh.boundingSphere=sum;
  }
  /** The record of a mesh, with buffers and a material for the mesh as it is now and room for `count` copies. */
  function recordOf(id,mesh,count,frame){
    const {materials}=frame,shader=mesh.material?.shader,definition=materials?.[shader];
    const vertex=definition?.vertex??null,fragment=definition?.fragment??null;
    const layout=shaderInterface(definition,frame.leasedMaterials);
    let record=records.get(id);
    // A kept entry is the same object while its mesh is the same.
    const shape=frame.keepsMeshes&&record?.entry===mesh?record.shape:JSON.stringify([mesh.format,mesh.texture??null,mesh.material??null]);
    const revision=String(mesh.revision);
    if(!record||record.capacity<count||record.shape!==shape||record.layout!==layout||
        record.vertex!==vertex||record.fragment!==fragment){
      const capacity=2**Math.ceil(Math.log2(Math.max(1,count)));
      const previous=record;
      const source=shader?{shader,layout,vertex,fragment,side:null}:null;
      record={item:'mesh:'+id,revision,capacity,shape,layout,vertex,fragment,source,mesh:build(mesh,capacity,materials,source),placement:null,colors:null,tinted:false,sampler:null,
        numbered:Boolean(vertex?.includes('unone_copy')),all:null,row:undefined,simpler:[]};
      if(previous){
        pendingTrims.delete(id);
        if(mesh.texture){record.sampler=previous.sampler;previous.sampler=null;}
        dispose(previous);
      }
      records.set(id,record);scene.add(record.mesh);
    }else if(record.revision!==revision||record.mesh.geometry.attributes.position.count!==mesh.vertex_count||record.mesh.geometry.index.count!==indexTotal(mesh)){
      update(id,record,mesh,materials);record.revision=revision;
    }
    record.entry=mesh;return record;
  }
  // From the first time a mesh is not drawn whole its copies are kept here, and those to draw go to the GPU.
  function keepCopies(record){
    record.all={matrices:new Float32Array(record.capacity*16),colors:new Float32Array(record.capacity*4).fill(1),seen:new Uint16Array(record.capacity),counts:[],changed:true};
    record.placement=null;record.colors=undefined;record.tinted=true;
  }
  // Where a record's matrices and colours are written, and that they were.
  const matricesOf=record=>record.all?.matrices??record.mesh.instanceMatrix.array;
  const colorsOf=record=>record.all?.colors??record.mesh.geometry.getAttribute(INSTANCE_COLOR).array;
  function moved(record,count){if(record.all)record.all.changed=true;else{record.mesh.count=count;record.mesh.instanceMatrix.needsUpdate=true;}}
  function coloured(record){if(record.all)record.all.changed=true;else record.mesh.geometry.getAttribute(INSTANCE_COLOR).needsUpdate=true;}
  function setPacked(record,packed){
    // Each record is the matrix's first three rows by column; the bottom row is 0,0,0,1.
    const key=`packed:${packed.revision}`;if(record.placement===key)return;
    const {count}=packed,f=instanceFloats(packed,memory),m=matricesOf(record),c=colorsOf(record);
    for(let i=0;i<count;i++){
      const s=i*INSTANCE_FLOATS;
      m[s]=f[s];m[s+1]=f[s+1];m[s+2]=f[s+2];m[s+3]=record.numbered?i:0;m[s+4]=f[s+3];m[s+5]=f[s+4];m[s+6]=f[s+5];m[s+7]=0;
      m[s+8]=f[s+6];m[s+9]=f[s+7];m[s+10]=f[s+8];m[s+11]=0;m[s+12]=f[s+9];m[s+13]=f[s+10];m[s+14]=f[s+11];m[s+15]=1;
      c[i*4]=f[s+12];c[i*4+1]=f[s+13];c[i*4+2]=f[s+14];c[i*4+3]=f[s+15];
    }
    moved(record,count);coloured(record);
    record.placement=key;record.colors=PACKED_COLORS;record.tinted=true;
  }
  function setTransforms(record,transforms,leased){
    const key=leased?transforms:JSON.stringify(transforms);if(record.placement===key)return;
    if(!leased||!Array.isArray(record.placement)||!sameTransforms(record.placement,transforms)){
      const m=matricesOf(record),{numbered}=record;
      transforms.forEach((t,i)=>{object.position.set(t.position.x,t.position.y,t.position.z);object.rotation.set(t.rotation.x,t.rotation.y,t.rotation.z);
        object.scale.set(t.scale.x,t.scale.y,t.scale.z);object.updateMatrix();object.matrix.toArray(m,i*16);if(numbered)m[i*16+3]=i;});
      moved(record,transforms.length);
    }
    record.placement=key;
  }
  // Colours follow their transforms by index; none means every instance white and opaque.
  function setColors(record,colors,leased){
    const key=leased?colors:JSON.stringify(colors);if(record.colors===key)return;
    if(!leased||!sameColors(record.colors,colors)){
      const array=colorsOf(record);
      if(colors){colors.forEach((c,i)=>array.set(c,i*4));record.tinted=true;coloured(record);}
      else if(record.tinted){array.fill(1);record.tinted=false;coloured(record);}
    }
    record.colors=key;
  }
  // Puts a mesh's own image on it; false while it loads or waits for its upload.
  function setTexture(record,mesh,specs){
    const spec=specs.get(mesh.texture);if(spec?.kind!=='texture2d')throw Error(`GEOMETRY3D_TEXTURE_MISSING: ${mesh.texture}`);
    const texture=textureFor(spec);if(!texture)throw Error(`GEOMETRY3D_TEXTURE_LOADER_MISSING: ${mesh.texture}`);if(texture.error)throw texture.error;
    const m=mesh.material??{},map=texture.state==='ready'?sampled(record,texture.texture,m.filter??'linear',m.address??'clamp'):null;
    if(map===null||!uploads.ready(map))return false;
    const {material}=record.mesh;
    if(m.shader)material.uniforms.unone_texture.value=map;
    else if(material.map!==map){material.map=map;material.needsUpdate=true;}
    return true;
  }
  // Shows a record's copies at `item`, its place among everything drawn; without one, or until it is ready, it is hidden.
  function show(record,mesh,count,row,item,ready){
    const instanced=record.mesh,wanted=item!==undefined&&ready&&count>0;
    if(wanted&&(record.all||record.numbered)&&!instanced.boundingSphere)measureCopies(record,count);
    if(wanted&&record.all)place(record,mesh,row,count);
    const drawn=row?row.counts.reduce((sum,n)=>sum+n,0):count,full=row?row.counts[0]:count;
    instanced.visible=wanted&&full>0;instanced.renderOrder=item?.place??0;
    record.simpler.forEach((simpler,level)=>{
      if(!simpler)return;
      simpler.visible=wanted&&(row?.counts[level+1]??0)>0;simpler.material=instanced.material;simpler.boundingSphere=instanced.boundingSphere;simpler.renderOrder=instanced.renderOrder;
    });
    if(wanted){copiesPlaced+=count;copiesDrawn+=drawn;copiesSimpler+=drawn-full;}
  }
  // A mesh without any extent shows nothing. A game puts one up so that its material is ready before it is needed: some
  // browsers do that work only in the first draw, and the page stands still for it. So it is drawn like any other, but
  // never waited for: not before its program, which is built beside the page, is there.
  function waitsForProgram(record){
    if(record.mesh.geometry.boundingSphere?.radius!==0)return false;
    record.program??=compileMesh?.(record.mesh)??BUILT;
    if(!record.program.ready())return true;
    record.program=BUILT;return false;
  }
  // Returns true while a declared texture is still loading. Placements are
  // published apart from mesh content; a mesh without one draws at the origin.
  // `world` supplies the scene's shader materials and the simulation clock. `shown` names the copies to draw of the
  // meshes that are not drawn whole, and how detailed, as the core found them (crates/unone-engine/src/sight.rs).
  // `places`: which meshes are drawn, and where among everything else (shared/picture-list.mjs).
  function draw(meshes,placements,specs,world={},paced=true,shown=null,places=placesOf({...world,geometry3d:meshes,geometry3d_placements:placements})){
    copiesPlaced=copiesDrawn=copiesSimpler=0;
    const alive=new Set(),materials=world.shader_materials;uploads.begin(paced);pictures.begin(paced);
    const frame={materials,leasedMaterials:worldFieldPublication(materials),keepsMeshes:keepsEntries(meshes)};
    const leased=keepsEntries(placements)||worldFieldPublication(placements);
    // A part of the canvas is drawn on it at once; nothing there can be read.
    const scenes=world.camera3d&&!world.camera3d.rect?sceneTextures:null;sceneTextures?.begin();
    shared.unone_time.value=Number(world.time_seconds??0);shared.unone_frame.value=Number(world.frame??0);
    // Undo the host's left-handed root mirror (world3d scale z = -1) for game shaders.
    shared.unone_handedness.value.makeScale(1,1,world.camera3d?.handedness==='left'?-1:1);
    for(const [id,mesh]of Object.entries(meshes??{})){
      alive.add(id);const placement=placements?.[id],packed=world.geometry3d_instances?.[id]??null;
      const transforms=packed?null:placement?.transforms??AT_ORIGIN,count=packed?packed.count:transforms.length;
      const record=recordOf(id,mesh,count,frame),row=shown?.[id]??null;
      if(!record.all&&row&&(row.memory||row.counts.length>1))keepCopies(record);
      const shader=mesh.material?.shader,definition=materials?.[shader];
      const unseen=(count===0||placement?.visible===false)&&(mesh.texture!=null||Object.keys(definition?.samplers??{}).length>0),later=pictures.postpones(unseen);
      let ready=true;
      if(shader){
        // A definition that was joined from its parts is another object when a value changed.
        if(record.valued!==definition||!declarationOf(definition)){applyMeshShaderValues(record.mesh.material,definition);record.valued=definition;}
        ready=!later&&bindSamplers(record.mesh.material,definition,specs,scenes);
      }
      if(packed)setPacked(record,packed);
      else{setTransforms(record,transforms,leased);setColors(record,placement?.colors??null,leased);}
      // An untextured mesh draws at once; a textured one waits for its image.
      if(mesh.texture&&!later&&!setTexture(record,mesh,specs))ready=false;
      if(!ready&&!later)pictures.waits(unseen);
      show(record,mesh,count,row,places[record.item],ready&&!waitsForProgram(record));
      const reads=scenes!==null&&readsScene(definition);
      if(reads||record.reads){record.reads=reads;for(const drawn of [record.mesh,...record.simpler])if(drawn)sceneTextures.reads(drawn,reads,drawn.visible);}
    }
    for(const [id,record]of records)if(!alive.has(id)){dispose(record);records.delete(id);pendingTrims.delete(id);}
    trimIdleBuffers(meshes,materials);
    programs.retain(world?.shader_materials);
    return pictures.end();
  }
  return {draw,
    // Compiles the scene's other mesh shaders ahead of their first draw, a step per call: see mesh-programs.js.
    prepare(world,output){
      const materials=world.shader_materials;
      programs.prepare(materials,output,definition=>shaderInterface(definition,worldFieldPublication(materials)));
    },
    // The area the world draws into, in drawing-buffer pixels (lower-left origin).
    viewport(x,y,width,height){const v=shared.unone_viewport.value;v[0]=x;v[1]=y;v[2]=Math.max(1,width);v[3]=Math.max(1,height);},
    contextLost(retire){
      // InstancedMesh and each LOD own separate buffers and disposal listeners.
      for(const {mesh,simpler} of records.values()){
        retire(mesh);retire(mesh.geometry);retire(mesh.material);
        for(const lod of simpler)if(lod){retire(lod);retire(lod.geometry);}
      }
      for(const material of spareLooks.values())retire(material);spareLooks.clear();
      for(const group of variants.values())for(const sample of group.samples.values())retire(sample.texture);
      programs.contextLost(retire);if(white)retire(white);uploads.reset();},
    clear(){for(const record of records.values())dispose(record);records.clear();for(const material of spareLooks.values())material.dispose();spareLooks.clear();for(const group of [...variants.values()])retireSamplers(group);programs.clear();pendingTrims.clear();nextTrim=0;white?.dispose();white=null;},
    metrics:()=>({geometry3d_meshes:records.size,geometry3d_rebuilds:rebuilds,geometry3d_updates:updates,geometry3d_buffer_growths:bufferGrowths,
      geometry3d_pending_buffer_trims:pendingTrims.size,geometry3d_buffer_trims:bufferTrims,geometry3d_trimmed_bytes:trimmedBytes,
      geometry3d_sampler_variants:samplerBuilds-samplerDisposes,geometry3d_sampler_builds:samplerBuilds,geometry3d_sampler_disposes:samplerDisposes,geometry3d_idle_plain_materials:spareLooks.size,
      geometry3d_copies:copiesPlaced,geometry3d_copies_drawn:copiesDrawn,geometry3d_copies_simpler:copiesSimpler,
      ...programs.metrics()})};
}

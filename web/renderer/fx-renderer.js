// Timed effects on the page (api.fx): the engine's table, rows and records as textures, and one mesh per part, drawing
// every live piece of its kind as an instance. Its program and vertices are fx.js.
import {FX_DEFAULT_FRAGMENT,FX_MAX_CLOCKS,FX_SLOTS,FX_VERTEX,FX_WIDTH,fxFragmentSource,fxPartDefines,fxPartGeometry} from './fx.js';
import {blendState,applyMeshShaderValues} from './shader-materials.js';
import {cloneTexture} from './texture-cache-policy.js';
import {placesOf} from '../shared/picture-list.mjs';

const FORMAT='fx-rows-v1',LAYOUT=2;
const invalid=message=>{throw Error(`FX_TRANSPORT_INVALID: ${message}`);};

function viewBytes(entry,memory,name){
  if(entry?.memory){
    const view=entry.memory,buffer=memory?.({memory:view});
    if(!(buffer instanceof ArrayBuffer)||!Number.isSafeInteger(view.offset)||view.offset<0||!Number.isSafeInteger(view.byte_length)||view.byte_length%4
      ||view.offset+view.byte_length>buffer.byteLength)invalid(`${name} memory view`);
    return new Uint8Array(buffer,view.offset,view.byte_length);
  }
  if(typeof entry?.data!=='string')invalid(`${name} bytes`);
  const raw=atob(entry.data),bytes=new Uint8Array(raw.length);for(let i=0;i<raw.length;i++)bytes[i]=raw.charCodeAt(i);
  if(bytes.length%4)invalid(`${name} bytes`);
  return bytes;
}

// Drivers compile on several threads; more programs at once would only make one a part needs now wait behind others.
const AT_ONCE=4,SHARED_AT_ONCE=8;
// compile(mesh), when given, starts the program of the mesh's material without waiting and returns {ready(), finish()}
// (mesh-programs.js): prepare() then compiles every part's program in the background as soon as the table has the
// part, so the first piece of a kind is not drawn while its program compiles (a driver takes 50 to 300 ms).
export function createFxRenderer(THREE,scene,{textureFor,memory,compile}){
  const uniforms={fxTable:{value:null},fxRows:{value:null},fxRecords:{value:null},fxWidth:{value:FX_WIDTH},fxSlots:{value:FX_SLOTS},fxZero:{value:0},
    fxClocks:{value:Array.from({length:FX_MAX_CLOCKS},()=>new THREE.Vector2())},fxUpZ:{value:false},unone_time:{value:0},unone_frame:{value:0}};
  const tables={texels:{},rows:{},records:{}};
  let program=null,parts=[],members=new Float32Array(0),membersRevision=null,uploads=0,builds=0;
  // Parts whose program is not started yet, and those compiling; prepared counts the finished ones.
  let unprepared=[],compiling=[],prepared=0;
  let white=null;const blank=()=>{if(!white){white=new THREE.DataTexture(new Uint8Array([255,255,255,255]),1,1);white.needsUpdate=true;}return white;};
  const samplers=new Map();
  // A float texture holding `bytes`, FX_WIDTH texels wide, grown to the next power of two rows.
  function upload(table,entry,name,uniform){
    const revision=String(entry?.revision);
    if(table.revision===revision)return table.floats;
    const bytes=viewBytes(entry,memory,name),texels=Math.max(1,Math.ceil(bytes.byteLength/16));
    const rows=2**Math.ceil(Math.log2(Math.ceil(texels/FX_WIDTH)));
    if(!table.texture||table.rows<rows){
      table.texture?.dispose();
      table.data=new Float32Array(FX_WIDTH*rows*4);table.rows=rows;
      const texture=new THREE.DataTexture(table.data,FX_WIDTH,rows,THREE.RGBAFormat,THREE.FloatType);
      texture.minFilter=texture.magFilter=THREE.NearestFilter;texture.generateMipmaps=false;texture.flipY=false;texture.colorSpace=THREE.NoColorSpace;
      table.texture=texture;uniforms[uniform].value=texture;
    }
    const target=new Uint8Array(table.data.buffer);target.set(bytes);target.fill(0,bytes.byteLength);
    table.texture.needsUpdate=true;table.revision=revision;table.floats=new Float32Array(table.data.buffer,0,bytes.byteLength/4);uploads++;
    return table.floats;
  }
  function sampled(source,filter,address){
    let group=samplers.get(source);
    if(!group){group=new Map();samplers.set(source,group);
      source.addEventListener('dispose',()=>{for(const t of group.values())t.dispose();samplers.delete(source);});}
    const key=filter+':'+address;let texture=group.get(key);
    if(!texture){
      texture=cloneTexture(source);texture.source=source.source;
      texture.minFilter=texture.magFilter=filter==='nearest'?THREE.NearestFilter:THREE.LinearFilter;texture.generateMipmaps=false;
      texture.wrapS=texture.wrapT=address==='repeat'?THREE.RepeatWrapping:THREE.ClampToEdgeWrapping;texture.needsUpdate=true;group.set(key,texture);
    }
    return texture;
  }
  function dispose(part){scene.remove(part.mesh);part.mesh.geometry.dispose();part.mesh.material.dispose();}
  // One mesh per part, from the table's directory and the scene's kinds, in the same order.
  function build(texels,kinds,materials){
    for(const part of parts)dispose(part);parts=[];compiling=[];
    if(texels[0]!==LAYOUT)invalid(`layout ${texels[0]}, this player reads ${LAYOUT}`);
    const names=Object.entries(kinds??{}).map(([name,kind])=>[name,Object.entries(kind.parts??{})]);
    if(texels[2]!==names.length)invalid('kinds do not match the table');
    for(let e=1;e<=texels[1];e++){
      const address=texels[e*4],kind=texels[e*4+1],place=texels[e*4+2];
      const [kindName,kindParts]=names[kind]??invalid('directory'),[partName,definition]=kindParts[place]??invalid('directory');
      const shape=texels[address*4],count=texels[address*4+1],resolution=texels[address*4+2],flags=texels[address*4+3];
      const {positions,indices}=fxPartGeometry(shape,count,resolution);
      const geometry=new THREE.InstancedBufferGeometry();
      geometry.setAttribute('position',new THREE.BufferAttribute(positions,3));geometry.setIndex(new THREE.BufferAttribute(indices,1));
      const slots=new THREE.InstancedBufferAttribute(new Float32Array(16),1);slots.setUsage(THREE.DynamicDrawUsage);
      geometry.setAttribute('fxSlot',slots);geometry.instanceCount=0;
      const m=definition.material??{},blend=m.blend??'transparent',shader=m.shader;
      const own={fxPart:{value:address},fxDepthBias:{value:m.depth_bias??0},fxShape:{value:shape},
        fxTextured:{value:!!definition.texture},unone_texture:{value:blank()},unone_alpha_cutoff:{value:blend==='cutout'?(m.alpha_cutoff??.5):-1}};
      if(shader){
        const custom=materials?.[shader]??invalid(`shader material ${shader}`);
        for(const [name,value]of Object.entries(custom.uniforms??{}))own[name]={value:Array.isArray(value)?[...value]:value};
      }
      const material=new THREE.ShaderMaterial({name:`unone-fx:${kindName}.${partName}`,uniforms:{...uniforms,...own},vertexShader:FX_VERTEX,
        defines:fxPartDefines(texels,address),
        fragmentShader:shader?fxFragmentSource(shader,materials[shader]):FX_DEFAULT_FRAGMENT,side:m.double_sided===false?THREE.FrontSide:THREE.DoubleSide,
        ...blendState(THREE,blend)});
      if(!material.transparent)material.blending=THREE.NoBlending;
      const mesh=new THREE.Mesh(geometry,material);mesh.frustumCulled=false;
      scene.add(mesh);parts.push({mesh,item:'fx:'+(e-1),kind,definition,shader,slots,drawn:false});builds++;
    }
    // A ribbon's program takes Direct3D up to a second, a quad's or ring's a fifth of that: ribbons start first, so the
    // last to finish is not one of them.
    unprepared=compile?[...parts.filter(part=>part.mesh.material.defines.FX_SHAPE===3),...parts.filter(part=>part.mesh.material.defines.FX_SHAPE!==3)]:[];
  }
  // Finishes the programs that are ready and starts at most one, while fewer than AT_ONCE compile; a part whose program
  // another part already built is ready at once, and the next starts in the same call (up to SHARED_AT_ONCE). A part
  // drawn before its program is started is left to three.js, which compiles it in that draw as before. Call it after
  // each draw.
  function prepare(){
    compiling=compiling.filter(job=>{
      if(!job.program.ready())return true;
      // A program that failed is reported by the part's own draw.
      if(job.program.finish())prepared++;
      return false;
    });
    for(let shared=0;compiling.length<AT_ONCE&&unprepared.length&&shared<SHARED_AT_ONCE;){
      const part=unprepared.shift();
      if(part.drawn)continue;
      const started=compile(part.mesh);
      if(!started)continue;
      if(started.ready()){if(started.finish())prepared++;shared++;continue;}
      compiling.push({part,program:started});return;
    }
  }
  // Returns true while a part's texture is still loading. `places`: what is drawn, and where (shared/picture-list.mjs).
  function draw(world,specs,places=placesOf(world)){
    const wire=world?.fx_draw;
    if(!wire){for(const part of parts)part.mesh.visible=false;return false;}
    if(wire.format!==FORMAT)invalid(`format ${wire.format}`);
    const texels=upload(tables.texels,wire.texels,'texels','fxTable');
    upload(tables.rows,wire.rows,'rows','fxRows');upload(tables.records,wire.records,'records','fxRecords');
    if(program!==tables.texels.revision){build(texels,world.fx_kinds,world.shader_materials);program=tables.texels.revision;}
    if(membersRevision!==String(wire.members.revision)){
      members=new Float32Array(viewBytes(wire.members,memory,'members').slice().buffer);membersRevision=String(wire.members.revision);
      for(const part of parts){
        const first=members[2*part.kind],count=members[2*part.kind+1],start=2*(texels[2])+first;
        let array=part.slots.array;
        if(array.length<count){array=new Float32Array(2**Math.ceil(Math.log2(count)));part.slots=new THREE.InstancedBufferAttribute(array,1);
          part.slots.setUsage(THREE.DynamicDrawUsage);part.mesh.geometry.setAttribute('fxSlot',part.slots);
          // three.js draws no more instances than the first slots it met had room for, until the geometry is let go.
          part.mesh.geometry.dispose();}
        array.set(members.subarray(start,start+count));part.slots.needsUpdate=true;part.mesh.geometry.instanceCount=count;
      }
    }
    const clocks=wire.clocks??[];if(!Array.isArray(clocks)||clocks.length>FX_MAX_CLOCKS)invalid('clocks');
    clocks.forEach((time,i)=>{const hi=Math.fround(time);uniforms.fxClocks.value[i].set(hi,time-hi);});
    uniforms.fxUpZ.value=!!wire.z_up;uniforms.unone_time.value=Number(world.time_seconds??0);uniforms.unone_frame.value=Number(world.frame??0);
    let pending=false;
    for(const part of parts){
      const {mesh,definition,shader}=part,material=mesh.material,item=places[part.item];let ready=true;
      if(shader){applyMeshShaderValues(material,world.shader_materials[shader]);
        for(const [name,value]of Object.entries(definition.material?.uniforms??{}))material.uniforms[name].value=Array.isArray(value)?[...value]:value;}
      if(definition.texture){
        const spec=specs?.get(definition.texture);if(spec?.kind!=='texture2d')throw Error(`FX_TEXTURE_MISSING: ${definition.texture}`);
        const loaded=textureFor(spec);if(!loaded)throw Error(`FX_TEXTURE_LOADER_MISSING: ${definition.texture}`);if(loaded.error)throw loaded.error;
        if(loaded.state==='ready')material.uniforms.unone_texture.value=sampled(loaded.texture,definition.material?.filter??'linear',definition.material?.address??'clamp');
        else{ready=false;pending=true;}
      }
      mesh.visible=ready&&item!==undefined&&mesh.geometry.instanceCount>0;
      if(mesh.visible){part.drawn=true;mesh.renderOrder=item.place;}
    }
    return pending;
  }
  return {draw,prepare,
    contextLost(retire){for(const part of parts){retire(part.mesh.geometry);retire(part.mesh.material);}
      for(const table of Object.values(tables))if(table.texture)retire(table.texture);
      for(const group of samplers.values())for(const texture of group.values())retire(texture);if(white)retire(white);
      for(const table of Object.values(tables))table.revision=undefined;program=null;membersRevision=null;unprepared=[];compiling=[];},
    clear(){for(const part of parts)dispose(part);parts=[];for(const table of Object.values(tables)){table.texture?.dispose();table.texture=null;table.revision=undefined;}
      for(const group of samplers.values())for(const texture of group.values())texture.dispose();samplers.clear();
      program=null;membersRevision=null;white?.dispose();white=null;unprepared=[];compiling=[];},
    // waiting: parts whose program is not yet compiled in the background; drawing one now waits for it in that draw.
    metrics:()=>({fx_parts:parts.length,fx_programs_prepared:prepared,
      fx_programs_waiting:compiling.length+unprepared.reduce((n,part)=>n+(part.drawn?0:1),0),fx_pieces:parts.reduce((sum,part)=>sum+part.mesh.geometry.instanceCount,0),fx_uploads:uploads,fx_builds:builds}),
  };
}

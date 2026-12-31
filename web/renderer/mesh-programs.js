// Programs of mesh shader materials (geometry3d).
//
// A driver takes 50 to 300 ms to compile an effect's shader, and three.js waits for it inside the first draw that
// needs it. Two things keep that wait out of play:
// - prepare() compiles the scene's shader materials in the background, a few at once: those that say how they are drawn
//   for the sides they name, from the first picture on, and the others for the sides the game's own shader meshes have
//   shown, from the first of those on.
// - a material whose mesh is gone stays here, one per shader and culling, and serves the next mesh. Its program stays
//   linked until the scene drops the shader.
// A mesh drawn before its program is prepared waits for it as before.
//
// compile(mesh) starts the program of the mesh's material without waiting and returns {ready(), finish()}, where
// finish() is false for a program that failed. Every material is compiled through it, also one a mesh needs at once,
// so that they share programs. A host that cannot compile leaves it out and never calls prepare().
import {replaceSamplers} from './shader-materials.js';
import {declarationsOf,declaredSides} from '../shared/shader-definitions.mjs';
// Drivers compile on several threads. More at once would only make a shader a mesh needs now wait behind others.
const AT_ONCE=4;
const sameSource=(a,b)=>a.vertex===b.vertex&&a.fragment===b.fragment&&a.layout===b.layout;
const keyOf=source=>source.side+' '+source.shader,shaderOf=key=>key.slice(key.indexOf(' ')+1);

export function createMeshPrograms(THREE,{blank,create,compile}){
  const idle=new Map(),prepared=new Map(),sides=new Set();
  // kept, settled: the declarations of the shader_materials that retain() and prepare() have nothing left to do for.
  const compiling=[];
  // unstarted: the scene's programs prepare() has still to start, as of its last call.
  let output=null,kept=null,settled=null,probe=null,unstarted=0;
  // Program parameters read the geometry's color width and instancing from the mesh being compiled.
  function probeMesh(material){
    if(!probe){
      const geometry=new THREE.BufferGeometry(),add=(name,size)=>geometry.setAttribute(name,new THREE.BufferAttribute(new Float32Array(3*size),size));
      add('position',3);add('uv',2);add('color',4);
      probe=new THREE.InstancedMesh(geometry,material,1);
    }
    probe.material=material;return probe;
  }
  function spareOf(source){
    const key=keyOf(source),spare=idle.get(key);
    if(!spare)return null;
    idle.delete(key);if(sameSource(spare.source,source))return spare.material;
    spare.material.dispose();return null;
  }
  // The programs the scene needs, in the order to build them: what its materials say, those to prepare first before the
  // others, then the materials that say nothing.
  function planOf(materials){
    const first=[],said=[],silent=[];
    for(const [shader,definition]of Object.entries(materials)){
      const both=declaredSides(definition);
      if(!both)silent.push([shader,definition]);
      else for(const side of both)(definition.prepare_first?first:said).push([shader,definition,side?THREE.DoubleSide:THREE.FrontSide]);
    }
    for(const side of sides)for(const [shader,definition]of silent)said.push([shader,definition,side]);
    return [...first,...said];
  }
  function compiled(material){
    try{return compile?.(probeMesh(material));}catch(error){material.dispose();throw error;}
  }
  function acquire(source,definition){
    if(!sides.has(source.side)){sides.add(source.side);settled=null;}
    const spare=spareOf(source);if(spare)return spare;
    const material=create(source.shader,definition,source.side);compiled(material);return material;
  }
  function release(source,material){
    const key=keyOf(source);
    if(idle.has(key)){material.dispose();return;}
    replaceSamplers(material,blank()); // a material no mesh uses holds no image
    idle.set(key,{source,material});kept=null;
  }
  // Lets go of what belongs to shaders the scene no longer has. Call it after every draw.
  function retain(materials){
    const declared=declarationsOf(materials);
    if(kept===declared)return;
    kept=declared;
    for(const key of new Set([...idle.keys(),...prepared.keys()]))if(!materials||!Object.hasOwn(materials,shaderOf(key))){
      idle.get(key)?.material.dispose();idle.delete(key);prepared.delete(key);
    }
  }
  // Finishes at most one program and starts at most one a call, and counts the ones left to start. nextOutput names
  // the outputs compile() builds for.
  function prepare(materials,nextOutput,layoutOf){
    const done=compiling.findIndex(({program})=>program.ready());
    if(done>=0){
      const [{source,material,program}]=compiling.splice(done,1);
      // A broken shader is reported by the first mesh that draws it, with its diagnostics.
      if(program.finish()){source.ready=true;release(source,material);}else material.dispose();
    }
    if(output!==nextOutput){output=nextOutput;prepared.clear();settled=null;}
    const declared=declarationsOf(materials);
    if(!materials||settled===declared){unstarted=0;return;}
    if(compiling.length>=AT_ONCE)return;
    let started=false;unstarted=0;
    for(const [shader,definition,side]of planOf(materials)){
      const source={shader,side,layout:layoutOf(definition),vertex:definition.vertex??null,fragment:definition.fragment??null,ready:false},key=keyOf(source);
      const known=prepared.get(key);
      if(known&&sameSource(known,source))continue;
      if(started){unstarted++;continue;}
      prepared.set(key,source);
      // Like a failed program, a definition no mesh can use (a sprite's, or an unknown #include) is that mesh's to report.
      try{
        const material=spareOf(source)??create(shader,definition,side);
        compiling.push({source,material,program:compiled(material)});
      }catch{continue;}
      started=true;
    }
    if(!started)settled=declared;
  }
  const owned=()=>[...[...idle.values()].map(spare=>spare.material),...compiling.map(job=>job.material)];
  function reset(){idle.clear();prepared.clear();compiling.length=0;output=kept=settled=null;unstarted=0;}
  return {acquire,release,retain,prepare,
    // The meshes of the scene outlive a lost context, and so does the culling they use.
    contextLost(retire){for(const material of owned())retire(material);if(probe)retire(probe.geometry);reset();},
    clear(){for(const material of owned())material.dispose();probe?.geometry.dispose();probe?.dispose();probe=null;reset();sides.clear();},
    // waiting: programs not yet compiled in the background; a mesh that draws one now waits for it in that draw.
    metrics(){let ready=0;for(const source of prepared.values())if(source.ready)ready++;
      return {geometry3d_programs_prepared:ready,geometry3d_programs_waiting:compiling.length+unstarted,geometry3d_idle_materials:idle.size};}};
}

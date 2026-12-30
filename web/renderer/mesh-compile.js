// Programs of mesh shaders, built before a frame needs them.

/** `inBackground`: the browser builds programs beside the page; without that nothing is worth preparing. */
export function createMeshCompiler(THREE,renderer,backend){
  const able=backend==='webgl'&&typeof renderer.compile==='function';
  const scene=new THREE.Scene(),camera=new THREE.Camera();
  let outputs=[null];
  return {
    // Without this extension every look at a compiling program waits for it, so nothing is prepared.
    inBackground:able&&Boolean(renderer.extensions?.has('KHR_parallel_shader_compile')),
    // three.js builds a program per output (the canvas or a post-processing target), so these are all the targets the
    // world may be drawn to, the last one it was drawn to last.
    drawsTo(...targets){outputs=targets;},
    // A mesh shader reads no lights, but three.js puts the number of lights in every program's key: each number would
    // build the same program again. So it is compiled in an empty scene and marked as up to date, which is also what
    // three.js does with a material it has drawn once.
    compile(mesh){
      if(!able)return null;
      const previous=renderer.getRenderTarget(),face=renderer.getActiveCubeFace(),mip=renderer.getActiveMipmapLevel();
      const own=renderer.properties.get(mesh.material),programs=[];
      try{for(const output of outputs){renderer.setRenderTarget(output);renderer.compile(mesh,camera,scene);programs.push(own.currentProgram);}}
      finally{renderer.setRenderTarget(previous,face,mip);}
      const gl=renderer.getContext();own.__version=mesh.material.version;
      return {ready:()=>programs.every(program=>program.isReady()),
        // getUniforms() is the rest of three.js's first use; it reports a program that failed, which the mesh's own draw should do.
        finish(){return programs.every(program=>{const linked=gl.getProgramParameter(program.program,gl.LINK_STATUS);if(linked)program.getUniforms();return linked;});}};
    },
  };
}

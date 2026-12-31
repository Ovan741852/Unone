// Stands in for the canvas where a world without post-processing passes is drawn smaller, and is enlarged to it.
// The passes work in linear light in a target of their own; this one takes what the canvas would have been given, so a
// world looks the same at every size. It has no antialiasing, which the canvas may have.
const COPY='uniform sampler2D image;varying vec2 vUv;void main(){gl_FragColor=texture2D(image,vUv);}';

/** `material(fragment,uniforms)` and `pass(material,target)` are the post-processing's: a screen-sized picture. */
export function createSmallerCanvas(THREE,renderer,{material,pass}){
  const target=new THREE.WebGLRenderTarget(1,1,{depthBuffer:true});
  // three writes and blends in a target marked so as it does on the canvas.
  target.isXRRenderTarget=true;target.texture.colorSpace=renderer.outputColorSpace??THREE.SRGBColorSpace;
  const copy=material(COPY,{image:{value:target.texture}});
  let used=false;
  // What meshes read of the picture (scene-textures.js) needs its depth in a texture; otherwise it stays with the target.
  function keepDepth(wanted){
    if(Boolean(target.depthTexture)===wanted)return;
    target.dispose();target.depthTexture?.dispose();
    target.depthTexture=wanted?new THREE.DepthTexture(target.width,target.height,THREE.UnsignedIntType):null;
    if(wanted)target.depthTexture.minFilter=target.depthTexture.magFilter=THREE.NearestFilter;
  }
  return {
    target,
    get size(){return used?[target.width,target.height]:null;},
    draw(world,width,height,share,depth=false){
      keepDepth(depth);
      const w=Math.max(1,Math.round(width*share)),h=Math.max(1,Math.round(height*share));
      if(target.width!==w||target.height!==h)target.setSize(w,h);
      used=true;renderer.setRenderTarget(target);world();pass(copy,null);
    },
    release(){if(used){keepDepth(false);target.dispose();target.setSize(1,1);used=false;}},
    contextLost(retire){retire(target);retire(copy);},
    dispose(){keepDepth(false);target.dispose();copy.dispose();},
  };
}

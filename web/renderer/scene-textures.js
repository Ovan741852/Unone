// What a mesh shader may read of the picture it is drawn into: samplers whose source is {"scene": "color"} or
// {"scene": "depth"} (docs/shader-materials.md). A picture cannot be read while it is drawn into, so its colours and its
// depth are copied when the first mesh that reads them is due, once a frame and only in frames with such a mesh.
// geometry3d.js binds the copies and calls `reads`; bloom.js draws the world into a target it can be copied from.
const VERTEX='varying vec2 vUv;void main(){vUv=uv;gl_Position=vec4(position.xy,0.,1.);}';
// `encoded`: the target takes what a canvas would have been given (smaller-canvas.js); a shader works in linear light.
const COPY=`uniform sampler2D image,depthImage;uniform bool encoded;varying vec2 vUv;
  void main(){
   vec3 c=texture2D(image,vUv).rgb;
   if(encoded)c=mix(pow((c+.055)/1.055,vec3(2.4)),c/12.92,vec3(lessThanEqual(c,vec3(.04045))));
   gl_FragColor=vec4(c,1.);gl_FragDepth=texture2D(depthImage,vUv).x;
  }`;

/** The two pictures, or null where there are none to read (a host without the official WebGL renderer). */
export function createSceneTextures(THREE,renderer){
  const hdr=Boolean(renderer.getContext().getExtension('EXT_color_buffer_float'));
  const target=new THREE.WebGLRenderTarget(1,1,{type:hdr?THREE.HalfFloatType:THREE.UnsignedByteType,depthBuffer:true});
  const depth=target.depthTexture=new THREE.DepthTexture(1,1,THREE.UnsignedIntType);
  depth.minFilter=depth.magFilter=THREE.NearestFilter;
  const material=new THREE.ShaderMaterial({vertexShader:VERTEX,fragmentShader:COPY,depthFunc:THREE.AlwaysDepth,toneMapped:false,
    uniforms:{image:{value:null},depthImage:{value:null},encoded:{value:false}}});
  const quad=new THREE.Mesh(new THREE.PlaneGeometry(2,2),material),scene=new THREE.Scene(),camera=new THREE.Camera();
  quad.frustumCulled=false;scene.add(quad);
  let wanted=false,taken=false,copies=0;
  // A mesh's onBeforeRender: what it reads of this frame's picture is there from now on. A picture without a depth to
  // read is one a pass draws for itself, through another camera; the meshes in it read what the frame's own had.
  function take(){
    const from=renderer.getRenderTarget();
    if(taken||!from?.depthTexture)return;
    taken=true;copies++;
    if(target.width!==from.width||target.height!==from.height)target.setSize(from.width,from.height);
    material.uniforms.image.value=from.texture;material.uniforms.depthImage.value=from.depthTexture;
    material.uniforms.encoded.value=from.isXRRenderTarget===true;
    renderer.setRenderTarget(target);renderer.render(scene,camera);renderer.setRenderTarget(from);
  }
  const untouched=THREE.Object3D.prototype.onBeforeRender;
  return {
    texture:kind=>kind==='depth'?depth:target.texture,
    begin(){wanted=taken=false;},
    /** Whether `mesh` reads them; `drawn` when it does so in this frame. */
    reads(mesh,reads,drawn){mesh.onBeforeRender=reads?take:untouched;if(reads&&drawn)wanted=true;},
    /** Whether a mesh of this frame reads them, so that the world has to be drawn into a target with a depth texture. */
    get wanted(){return wanted;},
    metrics:()=>({scene_texture_copies:copies,scene_texture_size:wanted?[target.width,target.height]:null}),
    contextLost(retire){retire(target);retire(material);retire(quad.geometry);},
    dispose(){depth.dispose();target.dispose();material.dispose();quad.geometry.dispose();},
  };
}

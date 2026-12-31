import {createBloomTimer} from './bloom-timer.js';
import {createWorldPace} from './world-pace.js';
import {createSmallerCanvas} from './smaller-canvas.js';
// Engine-defined pass kinds (render_pipeline.rs BUILTIN_RENDER_PASSES); any
// other declared kind is a host extension.
export const BUILTIN_PASSES=new Set(['scene','ao','fog','bloom','tonemap','grade','vignette','fxaa','projected','ui']);
// Opt-in shared output settings. Legacy hosts keep their existing rendering path.
export function normalizePostProcessing(value) {
  if(value===undefined)return null;
  const fail=message=>{throw Error('POSTPROCESSING_CONFIG_INVALID: '+message);};
  if(!value||typeof value!=='object'||Array.isArray(value))fail('an object is required');
  const defaults={toneMapping:'none',exposure:1,bloomThreshold:.55,bloomStrength:.75,aoStrength:1.7};
  for(const key of Object.keys(value))if(!Object.hasOwn(defaults,key))fail('unknown setting '+key);
  const config={...defaults,...value};
  if(!['aces','none'].includes(config.toneMapping))fail('toneMapping must be aces or none');
  for(const [key,min,max]of [['exposure',0,8],['bloomThreshold',0,16],['bloomStrength',0,4],['aoStrength',0,4]]){
    const number=config[key];
    if(typeof number!=='number'||!Number.isFinite(number)||number<min||number>max||(key==='exposure'&&number===0))fail(`${key} is outside ${key==='exposure'?'(': '['}${min},${max}]`);
  }
  return Object.freeze(config);
}

const SCREEN_VERTEX='varying vec2 vUv;void main(){vUv=uv;gl_Position=vec4(position.xy,0.,1.);}';
const BRIGHT='uniform sampler2D image;uniform float threshold;varying vec2 vUv;void main(){vec3 c=texture2D(image,vUv).rgb;float l=max(c.r,max(c.g,c.b));gl_FragColor=vec4(c*smoothstep(threshold,threshold+.4,l),1.);}';
const BLUR='uniform sampler2D image;uniform vec2 direction;varying vec2 vUv;void main(){vec3 c=texture2D(image,vUv).rgb*.227027;c+=texture2D(image,vUv+direction*1.384615).rgb*.316216;c+=texture2D(image,vUv-direction*1.384615).rgb*.316216;c+=texture2D(image,vUv+direction*3.230769).rgb*.070270;c+=texture2D(image,vUv-direction*3.230769).rgb*.070270;gl_FragColor=vec4(c,1.);}';
// Depth-based SSAO: reconstruct view-space surface positions and normals.
// This is a reusable presentation effect; no game entities/rules enter it.
// Fog, grade and vignette share this pass (ADR 0048 order): AO and fog
// before bloom in linear scene light, grade and vignette after the tone curve.
const COMBINE=`uniform sampler2D image,bloom,depthImage;uniform float strength,aoStrength;uniform vec2 pixels;uniform mat4 inverseProjection;varying vec2 vUv;
  uniform int fogMode;uniform vec3 fogColor;uniform float fogDensity,fogStart,fogEnd;
  uniform bool gradeOn;uniform float saturation,contrast,brightness;uniform vec3 tint;
  uniform float vignetteStrength,vignetteRadius,vignetteSoftness;uniform vec3 vignetteColor;
  vec2 depthUV(vec2 uv){return clamp(uv,pixels*.5,vec2(1.)-pixels*.5);}
  vec3 positionAt(vec2 uv){float d=texture2D(depthImage,uv).x;vec4 p=inverseProjection*vec4(uv*2.-1.,d*2.-1.,1.);float w=(p.w<0.?-1.:1.)*max(abs(p.w),1.e-6);return p.xyz/w;}
  float fogAmount(){
   if(fogMode==0||texture2D(depthImage,vUv).x>=.99999)return 0.;
   float distance=max(-positionAt(vUv).z,0.);
   if(fogMode==2)return clamp((distance-fogStart)/(fogEnd-fogStart),0.,1.);
   float x=fogDensity*max(distance-fogStart,0.);return 1.-exp(-x*x);
  }
  void main(){float occ=0.;
   if(aoStrength>0.){
    vec2 center=depthUV(vUv);float depth=texture2D(depthImage,center).x;
    if(depth<.99999){
     vec3 p=positionAt(center);
     // Pick the nearer depth neighbour to avoid normals spanning silhouettes.
     vec3 l=p-positionAt(depthUV(center-vec2(pixels.x,0.)));
     vec3 r=positionAt(depthUV(center+vec2(pixels.x,0.)))-p;
     vec3 d=p-positionAt(depthUV(center-vec2(0.,pixels.y)));
     vec3 u=positionAt(depthUV(center+vec2(0.,pixels.y)))-p;
     vec3 n=cross(abs(l.z)<abs(r.z)?l:r,abs(d.z)<abs(u.z)?d:u);
     n/=max(length(n),1.e-6);if(n.z<0.)n=-n;
     for(int i=0;i<12;i++){float angle=float(i)*2.39996;float radius=5.+float(i%4)*4.;vec2 uv=depthUV(center+vec2(cos(angle),sin(angle))*pixels*radius);
      if(texture2D(depthImage,uv).x<.99999){vec3 v=positionAt(uv)-p;float distance=length(v);occ+=smoothstep(.08,.65,dot(n,v/max(.001,distance)))*max(0.,1.-distance/2.2);}
     }
    }
   }
   vec3 c=texture2D(image,vUv).rgb*(1.-clamp(occ/12.*aoStrength,0.,.65));
   c=mix(c,fogColor,fogAmount());
   if(strength>0.)c+=texture2D(bloom,vUv).rgb*strength;
   gl_FragColor=vec4(c,1.);
   #include <tonemapping_fragment>
   if(gradeOn){
    vec3 g=gl_FragColor.rgb*tint*brightness;
    g=mix(vec3(dot(g,vec3(.2126,.7152,.0722))),g,saturation);
    gl_FragColor.rgb=max((g-.18)*contrast+.18,0.);
   }
   if(vignetteStrength>0.){
    float edge=smoothstep(vignetteRadius,vignetteRadius+vignetteSoftness,length(vUv-.5)*1.41421356);
    gl_FragColor.rgb=mix(gl_FragColor.rgb,vignetteColor,edge*vignetteStrength);
   }
   #include <colorspace_fragment>
  }`;
// The finished picture of a smaller world, brought to the screen.
const ENLARGE=`uniform sampler2D image;varying vec2 vUv;void main(){gl_FragColor=vec4(texture2D(image,vUv).rgb,1.);
   #include <colorspace_fragment>
  }`;
// FXAA over the graded image. Luma uses an approximate gamma so edges are
// found as people see them; the input itself stays linear.
const FXAA=`uniform sampler2D image;uniform vec2 pixels;varying vec2 vUv;
  float luma(vec3 c){return dot(sqrt(max(c,vec3(0.))),vec3(.299,.587,.114));}
  void main(){
   vec3 m=texture2D(image,vUv).rgb;
   float lm=luma(m),nw=luma(texture2D(image,vUv+vec2(-1.,-1.)*pixels).rgb),ne=luma(texture2D(image,vUv+vec2(1.,-1.)*pixels).rgb);
   float sw=luma(texture2D(image,vUv+vec2(-1.,1.)*pixels).rgb),se=luma(texture2D(image,vUv+vec2(1.,1.)*pixels).rgb);
   float lo=min(lm,min(min(nw,ne),min(sw,se))),hi=max(lm,max(max(nw,ne),max(sw,se)));
   vec2 dir=vec2(-((nw+ne)-(sw+se)),(nw+sw)-(ne+se));
   float reduce=max((nw+ne+sw+se)*(.25/8.),1./128.);
   dir=clamp(dir/(min(abs(dir.x),abs(dir.y))+reduce),vec2(-8.),vec2(8.))*pixels;
   vec3 near=.5*(texture2D(image,vUv+dir*(1./3.-.5)).rgb+texture2D(image,vUv+dir*(2./3.-.5)).rgb);
   vec3 wide=near*.5+.25*(texture2D(image,vUv-dir*.5).rgb+texture2D(image,vUv+dir*.5).rgb);
   float lw=luma(wide);
   gl_FragColor=vec4(lw<lo||lw>hi?near:wide,1.);
   #include <colorspace_fragment>
  }`;

/** Where the passes draw: the world with its depth (`base`), two quarter-size ones for bloom, two that pass the picture on. */
function createPassTargets(THREE,hdr){
  const target=()=>new THREE.WebGLRenderTarget(1,1,{type:hdr?THREE.HalfFloatType:THREE.UnsignedByteType,depthBuffer:false});
  const base=target(),a=target(),b=target(),chain=[target(),target()],all=[base,a,b,...chain];base.depthBuffer=true;
  base.depthTexture=new THREE.DepthTexture(1,1,THREE.UnsignedIntType);
  base.depthTexture.minFilter=base.depthTexture.magFilter=THREE.NearestFilter;
  let width=0,height=0,share=1,releases=0;
  return {base,a,b,chain,
    get width(){return width;},get height(){return height;},get releases(){return releases;},
    // The world may be smaller than the picture (the scene pass's scale). What follows works at the world's size, and the
    // last to read it brings it to the screen.
    fit(w,h,scale){
      if(width===w&&height===h&&share===scale)return;
      width=w;height=h;share=scale;base.setSize(Math.max(1,Math.round(width*scale)),Math.max(1,Math.round(height*scale)));
      a.setSize(Math.max(1,Math.ceil(base.width/4)),Math.max(1,Math.ceil(base.height/4)));b.setSize(a.width,a.height);chain[0].setSize(base.width,base.height);chain[1].setSize(base.width,base.height);
    },
    // Presentation can disable every post-processing pass for a scene (for
    // example a UI-only town) and enable it again later. Reset to 1x1 rather
    // than only disposing: sprite preparation also uses `base`, and must not
    // accidentally reallocate the last full-size target while effects are off.
    release(){
      if(width===0&&height===0)return;
      for(const value of all){
        value.dispose();
        value.setSize(1,1);
      }
      width=height=0;releases++;
    },
    contextLost(retire){for(const value of all)retire(value);},
    dispose(){base.depthTexture.dispose();for(const value of all)value.dispose();},
  };
}

// Quarter-resolution separable Bloom. GPU timers are asynchronous and never stall.
export function createBloom(THREE,renderer,settings) {
  const postprocessing=normalizePostProcessing(settings);
  const gl=renderer.getContext(),pace=createWorldPace(),timer=createBloomTimer(gl,renderer.domElement??gl.canvas,pace.took);
  let enabled=true, aoEnabled=false,disposed=false,lastPipeline=null;
  const hdr=Boolean(gl.getExtension('EXT_color_buffer_float'));
  const targets=createPassTargets(THREE,hdr),{base,a,b,chain}=targets;
  const scene=new THREE.Scene(),camera=new THREE.Camera();
  const material=(fragment,uniforms)=>new THREE.ShaderMaterial({vertexShader:SCREEN_VERTEX,fragmentShader:fragment,uniforms,depthTest:false,depthWrite:false,toneMapped:false});
  const bright=material(BRIGHT,{image:{value:base.texture},threshold:{value:postprocessing?.bloomThreshold??.55}});
  const blur=material(BLUR,{image:{value:null},direction:{value:new THREE.Vector2()}});
  const combine=material(COMBINE,{image:{value:base.texture},bloom:{value:a.texture},depthImage:{value:base.depthTexture},strength:{value:.75},aoStrength:{value:0},pixels:{value:new THREE.Vector2()},inverseProjection:{value:null},
    fogMode:{value:0},fogColor:{value:new THREE.Color()},fogDensity:{value:.02},fogStart:{value:0},fogEnd:{value:100},
    gradeOn:{value:false},saturation:{value:1},contrast:{value:1},brightness:{value:1},tint:{value:new THREE.Color(1,1,1)},
    vignetteStrength:{value:0},vignetteRadius:{value:.6},vignetteSoftness:{value:.6},vignetteColor:{value:new THREE.Color(0,0,0)}});
  const fxaa=material(FXAA,{image:{value:null},pixels:{value:new THREE.Vector2()}}),enlarge=material(ENLARGE,{image:{value:null}});
  combine.toneMapped=postprocessing!==null;
  const quad=new THREE.Mesh(new THREE.PlaneGeometry(2,2),bright);scene.add(quad);
  const pass=(mat,destination)=>{quad.material=mat;renderer.setRenderTarget(destination);renderer.render(scene,camera);};
  const small=createSmallerCanvas(THREE,renderer,{material,pass});
  const configuredTone=postprocessing?{mode:postprocessing.toneMapping,exposure:postprocessing.exposure}:null;
  // A declared pipeline switches tone mapping per frame; the shader is rebuilt
  // only when it actually toggles.
  function output(tone,destination) {
    if(combine.toneMapped!==Boolean(tone)){combine.toneMapped=Boolean(tone);combine.needsUpdate=true;}
    if(!tone){pass(combine,destination);return;}
    const previousTone=renderer.toneMapping,previousExposure=renderer.toneMappingExposure;
    try{
      // Three keeps offscreen scene targets linear. Apply exposure/tone mapping
      // only here, then colorspace_fragment encodes the screen exactly once.
      // "none" applies linear exposure without a nonlinear highlight curve.
      renderer.toneMapping=tone.mode==='aces'?THREE.ACESFilmicToneMapping:THREE.LinearToneMapping;
      renderer.toneMappingExposure=tone.exposure;
      pass(combine,destination);
    }finally{renderer.toneMapping=previousTone;renderer.toneMappingExposure=previousExposure;}
  }
  // Extension passes read the previous result and write the next target; the
  // last one writes the screen. They get a full-screen helper and their params.
  function active(pipeline){
    const bloomOn=pipeline?pipeline.bloom.on:enabled,aoOn=pipeline?pipeline.ao.on:aoEnabled,tone=pipeline?pipeline.tone:configuredTone;
    return Boolean(bloomOn||aoOn||tone||pipeline?.fog?.on||pipeline?.grade?.on||pipeline?.vignette?.on||pipeline?.fxaa||(pipeline?.extensions??[]).length);
  }
  // Fog, grade and vignette uniforms for this frame; off without a pipeline.
  function setLook(pipeline){
    const u=combine.uniforms,fog=pipeline?.fog,grade=pipeline?.grade,vignette=pipeline?.vignette;
    u.fogMode.value=fog?.on?(fog.mode==='linear'?2:1):0;
    if(fog?.on){u.fogColor.value.set(fog.color);u.fogDensity.value=fog.density;u.fogStart.value=fog.start;u.fogEnd.value=fog.end;}
    u.gradeOn.value=Boolean(grade?.on);
    if(grade?.on){u.saturation.value=grade.saturation;u.contrast.value=grade.contrast;u.brightness.value=grade.brightness;u.tint.value.set(grade.tint);}
    u.vignetteStrength.value=vignette?.on?vignette.strength:0;
    if(vignette?.on){u.vignetteRadius.value=vignette.radius;u.vignetteSoftness.value=vignette.softness;u.vignetteColor.value.set(vignette.color);}
  }
  // first: the chain target holding the image the first extension reads; toScreen: whether the last writes the screen. They also get the picture as the scene pass drew it, the
  // world's depth, and what turns a depth back into a place before the camera. view(look,destination) draws the world as the scene pass
  // does, but through another camera, into a target of the pass's own, and gives that camera's inverse projection.
  function extensions(list,first,toScreen,worldScene,lookFrom) {
    const view=lookFrom?(look,destination)=>{const camera=lookFrom(look);renderer.setRenderTarget(destination);renderer.render(worldScene,camera);return camera.projectionMatrixInverse;}:null;
    for(let index=0;index<list.length;index++){
      const input=chain[(first+index)%2],output=toScreen&&index===list.length-1?null:chain[(first+index+1)%2];
      list[index].runner.draw({THREE,renderer,input:input.texture,scene:base.texture,depth:base.depthTexture,inverseProjection:combine.uniforms.inverseProjection.value,output,width:base.width,height:base.height,view,params:list[index].params,fullscreen:(material,destination)=>pass(material,destination)});
    }
  }
  return {
    // Three specializes world programs for screen sRGB versus an offscreen
    // linear target. Prepare both existing destinations without submitting a
    // frame; a later pipeline toggle must not discover an unchecked variant.
    withWorldPreparationTargets(callback){
      if(disposed)throw Error('POSTPROCESSING_DISPOSED');
      if(typeof callback!=='function')throw Error('POSTPROCESSING_PREPARATION_INVALID: synchronous callback required');
      const previous=renderer.getRenderTarget(),face=renderer.getActiveCubeFace(),mip=renderer.getActiveMipmapLevel();
      try{
        renderer.setRenderTarget(null);callback();
        if(disposed)throw Error('POSTPROCESSING_DISPOSED');
        renderer.setRenderTarget(base);callback();
      }finally{renderer.setRenderTarget(previous,face,mip);}
    },
    // Where draw() renders the world with this pipeline: null is the canvas.
    // Where the world is drawn: postTarget while any post-processing pass runs, otherwise the canvas or, smaller, a target like it.
    // `read`: meshes read the picture, which those of the canvas could not.
    worldTarget(pipeline,share=1,read=false){return active(pipeline)?base:share<1||read?small.target:null;},postTarget:base,
    contextLost(retire){targets.contextLost(retire);retire(bright);retire(blur);retire(combine);retire(fxaa);retire(enlarge);small.contextLost(retire);retire(quad.geometry);},
    resetMeasurements(){timer.reset();},
    setEnabled(value){enabled=Boolean(value);},
    setAO(value){aoEnabled=Boolean(value);},
    get enabled(){return enabled;},
    // The scale to draw a world at between the least and the most the game allows, by how the GPU keeps up.
    paced(least,most){return pace.scale(least,most);},
    // pipeline: per-frame settings from a declared render pipeline (ADR 0048).
    // Without it the creation settings and setEnabled/setAO apply as before.
    // Whether a draw would run any post-processing pass at all.
    active(pipeline){return active(pipeline);},
    // lookFrom: a camera from a look, for the passes that draw the world once more (null where the world has no camera of its own).
    // share: how large the world is drawn, of the canvas. read: meshes read the picture (scene-textures.js).
    draw(worldScene,worldCamera,overlay,pipeline,lookFrom=null,share=pipeline?.scale??1,read=false) {
      if(disposed)throw Error('POSTPROCESSING_DISPOSED');
      const bloomOn=pipeline?pipeline.bloom.on:enabled,aoOn=pipeline?pipeline.ao.on:aoEnabled;
      const tone=pipeline?pipeline.tone:configuredTone,post=pipeline?.extensions??[];
      const world=()=>{if(pipeline&&!pipeline.scene){renderer.clear();return;}renderer.render(worldScene,worldCamera);overlay?.();};
      lastPipeline=pipeline?pipeline.ids:null;
      const query=timer.begin(bloomMeasurementMode(bloomOn,aoOn));
      try{
      const size=renderer.getDrawingBufferSize(new THREE.Vector2());
      if(active(pipeline)) {
        small.release();targets.fit(Math.max(1,size.x),Math.max(1,size.y),share);
        renderer.setRenderTarget(base);world();
        combine.uniforms.inverseProjection.value=worldCamera.projectionMatrixInverse;
        combine.uniforms.pixels.value.set(1/base.width,1/base.height);
        combine.uniforms.aoStrength.value=aoOn?(pipeline?.ao.strength??postprocessing?.aoStrength??1.7):0;
        combine.uniforms.strength.value=bloomOn?(pipeline?.bloom.strength??postprocessing?.bloomStrength??.75):0;
        bright.uniforms.threshold.value=pipeline?.bloom.threshold??postprocessing?.bloomThreshold??.55;
        setLook(pipeline);
        if(bloomOn){
          pass(bright,a);
          blur.uniforms.image.value=a.texture;blur.uniforms.direction.value.set(1/a.width,0);pass(blur,b);
          blur.uniforms.image.value=b.texture;blur.uniforms.direction.value.set(0,1/a.height);pass(blur,a);
        }
        // A smaller world's costly passes stay at its size; the first alone may as well fill the screen.
        const antialias=Boolean(pipeline?.fxaa),after=(antialias?1:0)+post.length,enlarged=share<1&&(after>0||aoOn);
        output(tone,after||enlarged?chain[0]:null);
        if(antialias){
          fxaa.uniforms.image.value=chain[0].texture;fxaa.uniforms.pixels.value.set(1/base.width,1/base.height);
          pass(fxaa,post.length||enlarged?chain[1]:null);
        }
        if(post.length)extensions(post,antialias?1:0,!enlarged,worldScene,lookFrom);
        if(enlarged){enlarge.uniforms.image.value=chain[after%2].texture;pass(enlarge,null);}
      } else if(share<1||read){targets.release();small.draw(world,size.x,size.y,share,read);}
      else {targets.release();small.release();renderer.setRenderTarget(null);world();}
      }finally{timer.end(query);}
    },
    metrics(){
      const timing=timer.metrics(),gpu=timing.samples;
      return {render_pipeline:lastPipeline,bloom:enabled,ao:aoEnabled,ao_method:'depth-ssao-12',postprocessing:postprocessing?{...postprocessing}:null,output_pipeline:postprocessing?'linear-tone-srgb':'legacy',bloom_resolution:[a.width,a.height],postprocess_target_size:[targets.width,targets.height],scene_target_size:small.size??[targets.width&&base.width,targets.height&&base.height],postprocess_target_releases:targets.releases,hdr,gpu_timer_available:timing.available,gpu_timer_context:timing.context,gpu_on:gpu.bloom_on_ao_off,gpu_off:gpu.bloom_off_ao_off,gpu_ao_only:gpu.bloom_off_ao_on,gpu_bloom_with_ao:gpu.bloom_on_ao_on,gpu_samples_by_mode:gpu,gpu_comparison:{gpu_on_off_same_ao_only:true,active_mode:bloomMeasurementMode(enabled,aoEnabled)}};
    },
    dispose(){
      if(disposed)return;disposed=true;
      timer.dispose();
      targets.dispose();
      bright.dispose();blur.dispose();combine.dispose();fxaa.dispose();enlarge.dispose();small.dispose();quad.geometry.dispose();scene.remove(quad);
    },
  };
}

export function bloomMeasurementMode(bloomEnabled, aoEnabled) {
  return `bloom_${bloomEnabled?'on':'off'}_ao_${aoEnabled?'on':'off'}`;
}

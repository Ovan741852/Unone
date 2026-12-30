// Particles drawn over the UI (`"layer": "overlay"` in the scene's particle_effects): the last pass of the frame, after
// the `ui` stage, untouched by the camera, post-processing and world visibility (docs/native-particles.md).
//
// One instanced quad buffer, filled straight from the rows the engine publishes and in their order, which is the order
// they are drawn in. Rows stay in stage units; the vertex shader places the quads, so a resize costs nothing. Output is
// premultiplied and an additive particle leaves no alpha behind: both kinds blend with one function and share a draw.
// One draw samples up to MAX_TEXTURES images, so a game whose effects use one sheet, or eight, needs one draw call.
import {PARTICLE_VALUES,particleLayers} from '../shared/particle-rows.mjs';
import {IMAGE_STAGE_PENDING,IMAGE_STAGE_UI,uploadStaged} from '../shared/image-staging.mjs';
import {isSuspectedContextLoss} from './link-loss.js';
import {nameTexture} from './image-fit.js';
import {imageTexture} from './image-textures.js';

const STRIDE=24,MAX_TEXTURES=8,ATTRIBUTES=['overPlace','overColor','overCell','overNext','overFx','overKind'];
const SHAPES=['soft_circle','diamond','ring','streak'];
// overPlace: centre x and y in stage units (1 % of the stage's height, origin bottom left), height, width / height.
// overCell and overNext: u, v, width and height of the flipbook cells. overFx: frame blend, erosion threshold, erosion
// softness (negative: none), 1 when additive. overKind: rotation, image unit or -1 - shape, 1 when the image's colours
// are not premultiplied (a KTX2 block texture). The cell coordinates are centroid ones: at an antialiased edge an
// ordinary varying is read outside the quad, which showed specks of the cell beside it. Every other quad is split along
// its other diagonal: where effects stack on one centre, some antialiasing GPUs (seen on NVIDIA with Direct3D 11) let the
// quad below through along a split line both share.
const VERTEX=`attribute vec4 overPlace;attribute vec4 overColor;attribute vec4 overCell;attribute vec4 overNext;attribute vec4 overFx;attribute vec4 overKind;
uniform vec2 stage;
centroid varying vec2 vUv;centroid varying vec2 vNext;varying vec4 vColor;varying vec4 vFx;varying vec2 vKind;
void main(){vec2 corner=(gl_InstanceID&1)==0?position.xy:vec2(position.y,1.0-position.x),arm=vec2((corner.x-0.5)*overPlace.w,0.5-corner.y)*overPlace.z;
float c=cos(overKind.x),s=sin(overKind.x);vec2 at=overPlace.xy+vec2(arm.x*c-arm.y*s,arm.x*s+arm.y*c);
vUv=overCell.xy+corner*overCell.zw;vNext=overNext.xy+corner*overNext.zw;vColor=overColor;vFx=overFx;vKind=overKind.yz;
gl_Position=vec4(at*stage-1.0,0.0,1.0);}`;
// The shapes are those of particles.js. GLSL ES indexes a sampler array only by a constant, so the choice is a branch.
const SAMPLE=Array.from({length:MAX_TEXTURES},(_,i)=>`${i===MAX_TEXTURES-1?'':`if(vKind.x<${i}.5)`}texel=texture2D(images[${i}],uv);`).join('\n else ');
const FRAGMENT=`uniform sampler2D images[${MAX_TEXTURES}];
centroid varying vec2 vUv;centroid varying vec2 vNext;varying vec4 vColor;varying vec4 vFx;varying vec2 vKind;
vec4 image(vec2 uv){vec4 texel=vec4(0.0);
 ${SAMPLE}
 if(vKind.y>0.5)texel.rgb*=texel.a;return texel;}
float shape(vec2 p){float r=length(p);
 if(vKind.x>-1.5)return 1.0-smoothstep(0.72,1.0,r);
 if(vKind.x>-2.5)return 1.0-smoothstep(0.82,1.0,abs(p.x)+abs(p.y));
 if(vKind.x>-3.5)return (1.0-smoothstep(0.10,0.24,abs(r-0.72)))*(1.0-smoothstep(0.90,1.0,r));
 return 1.0-smoothstep(0.72,1.0,length(vec2(p.x*2.6,p.y)));}
void main(){
 vec4 texel;
 if(vKind.x<-0.5)texel=vec4(shape(vUv*2.0-1.0));
 else{texel=image(vUv);if(vFx.x>0.0)texel=mix(texel,image(vNext),vFx.x);}
 if(vFx.z>=0.0)texel*=smoothstep(vFx.y,vFx.y+vFx.z,texel.a);
 gl_FragColor=vec4(texel.rgb*vColor.rgb,texel.a*(1.0-vFx.w))*vColor.a;
}`;
// An image that failed to load is asked for again after this many frames; until then its particles are shapes.
const RETRY_DRAWS=600;
const capacityFor=n=>2**Math.ceil(Math.log2(Math.max(64,n)));
const sizeOf=image=>[image?.naturalWidth??image?.width,image?.naturalHeight??image?.height];

export function createParticleOverlay(THREE,renderer,{available=()=>true,textureCache=null,imageFit=null,stager=null,getImageAssets=null,getAssetCatalog=null}={}){
 const scene=new THREE.Scene(),camera=new THREE.Camera(),size=new THREE.Vector2(),stage=new THREE.Vector2(),viewport=new THREE.Vector4();
 const corners=new Float32Array([0,0,0,1,0,0,1,1,0,0,1,0]),triangles=new Uint16Array([0,1,2,0,2,3]);
 const white=new THREE.DataTexture(new Uint8Array([255,255,255,255]),1,1);white.needsUpdate=true;
 // looks: what a style means for its particles, one per style and reused; images: the picture of every texture id the
 // scene's overlay effects name.
 const runs=[],looks=[],images=new Map(),loading=new Set(),missing=new Set();
 let broker=null,catalog=null,declared=null,filled=null,fitRun=0,live=0,used=0,draws=0,fills=0,submits=0,compiled=false,linking=null,disposed=false;

 function material(){
  return new THREE.ShaderMaterial({vertexShader:VERTEX,fragmentShader:FRAGMENT,uniforms:{stage:{value:stage},images:{value:Array(MAX_TEXTURES).fill(white)}},
   transparent:true,depthTest:false,depthWrite:false,toneMapped:false,side:THREE.DoubleSide,blending:THREE.CustomBlending,
   blendSrc:THREE.OneFactor,blendDst:THREE.OneMinusSrcAlphaFactor,blendSrcAlpha:THREE.OneFactor,blendDstAlpha:THREE.OneMinusSrcAlphaFactor});
 }
 function runAt(i,needed){
  let run=runs[i];if(run?.capacity>=needed)return run;
  const capacity=capacityFor(needed),geometry=new THREE.InstancedBufferGeometry(),buffer=new THREE.InstancedInterleavedBuffer(new Float32Array(capacity*STRIDE),STRIDE,1);
  buffer.setUsage(THREE.DynamicDrawUsage);geometry.setIndex(new THREE.BufferAttribute(triangles,1));geometry.setAttribute('position',new THREE.BufferAttribute(corners,3));
  ATTRIBUTES.forEach((name,k)=>geometry.setAttribute(name,new THREE.InterleavedBufferAttribute(buffer,4,k*4)));
  if(run){run.geometry.dispose();run.mesh.geometry=geometry;return Object.assign(run,{geometry,buffer,capacity});}
  const mesh=new THREE.Mesh(geometry,material());mesh.frustumCulled=false;mesh.renderOrder=i;mesh.visible=false;scene.add(mesh);
  return runs[i]={mesh,geometry,buffer,capacity,textures:[],count:0};
 }
 function bind(run){
  // Unused units repeat the first texture: no unit samples a retired one, and nothing extra is bound.
  const bound=run.mesh.material.uniforms.images.value;for(let k=0;k<MAX_TEXTURES;k++)bound[k]=run.textures[k]??run.textures[0]??white;
 }

 // --- Images: a texture of their own, laid out like the UI's so that a white particle shows the colours an `image` node
 // does, from the lease every renderer shares and in the one texture cache. A declared effect may play at any moment and
 // must not start as plain circles, so its images go to the GPU ahead, one a frame, and stay there while declared.
 function forget(owner){
  if(images.get(owner.id)===owner)images.delete(owner.id);loading.delete(owner);if(owner.tracked){owner.tracked=false;textureCache?.untrackOwner(owner);}
  const {texture,lease}=owner;owner.texture=owner.lease=null;filled=null;
  if(texture)for(const run of runs){const bound=run.mesh.material.uniforms.images.value;for(let k=0;k<MAX_TEXTURES;k++)if(bound[k]===texture)bound[k]=white;}
  try{texture?.dispose();}finally{lease?.release();}
 }
 function forgetAll(){let failure;for(const owner of [...images.values()])try{forget(owner);}catch(error){failure??=error;}missing.clear();if(failure)throw failure;}
 function fail(owner,error){const lease=owner.lease;owner.lease=null;owner.error=error??Error('IMAGE_ASSET_FAILED: '+owner.id);owner.retryAt=draws+RETRY_DRAWS;lease?.release();}
 function want(id){
  let owner=images.get(id);
  if(!owner){owner={id,lease:null,texture:null,error:null,retryAt:0,width:0,height:0,bytes:0,tracked:false,wanted:true};images.set(id,owner);loading.add(owner);}
  else if(!owner.wanted){owner.wanted=true;if(owner.tracked)textureCache?.pinOwner(owner,true);else loading.add(owner);}
  return owner;
 }
 /** The leased picture once it is decoded, or null: still loading, or failed. */
 function decoded(owner){
  if(!owner.lease){
   if(draws<owner.retryAt)return null;
   try{owner.lease=broker.acquire(owner.id);}catch(error){fail(owner,error);return null;}
  }
  if(owner.lease.state==='error'){fail(owner,owner.lease.error);return null;}
  return owner.lease.state==='ready'?owner.lease.image:null;
 }
 function upload(owner,image,staged){
  const [width,height]=sizeOf(image),texture=nameTexture(imageTexture(THREE,image),owner.id);
  texture.flipY=false;texture.premultiplyAlpha=true;texture.generateMipmaps=false;texture.minFilter=texture.magFilter=THREE.LinearFilter;texture.colorSpace=THREE.NoColorSpace;texture.needsUpdate=true;
  try{if(staged)uploadStaged(texture,staged,value=>renderer.initTexture(value));else renderer.initTexture(texture);}catch(error){texture.dispose();throw error;}
  Object.assign(owner,{texture,width,height,error:null,bytes:image.ktx2?image.bytes:width*height*4});loading.delete(owner);filled=null;
  if(textureCache){textureCache.trackOwner(owner,{assetId:owner.id,bytes:()=>owner.bytes,loading:()=>false,retire:()=>{owner.tracked=false;forget(owner);}});owner.tracked=true;}
 }
 function loadOne(){
  for(const owner of loading){
   const image=decoded(owner);if(!image)continue;
   const staged=stager?.take(image,IMAGE_STAGE_UI)??null;if(staged===IMAGE_STAGE_PENDING)continue;
   upload(owner,image,staged);return;
  }
 }
 /** What the scene may play over its UI. Its program is linked from here on, before the first burst needs it. */
 function declare(effects){
  const images_=getImageAssets?.()??null,catalog_=getAssetCatalog?.()??null;
  if(images_!==broker||catalog_!==catalog){forgetAll();broker=images_;catalog=catalog_;declared=null;}
  if(declared&&declared.effects===effects)return;
  const ids=new Set();let any=false;
  for(const effect of Object.values(effects??{}))if(effect?.layer==='overlay'){any=true;for(const {texture}of effect.emitters??[])if(texture)ids.add(texture);}
  declared={effects};
  for(const owner of [...images.values()])if(!ids.has(owner.id)&&owner.wanted){owner.wanted=false;if(owner.tracked)textureCache?.pinOwner(owner,false);else forget(owner);}
  if(broker)for(const id of ids)want(id);
  if(any&&!compiled)link();
 }
 function link(){
  compiled=true;const {mesh}=runAt(0,1);
  try{renderer.compile?.(scene,camera);const program=renderer.properties?.get(mesh.material)?.currentProgram;linking=typeof program?.isReady==='function'?program:null;}
  catch(error){if(!isSuspectedContextLoss(error))throw error;compiled=false;try{renderer.resetState?.();}catch{/* the next draw compiles */}}
 }
 /** Whether the browser is still busy with the program: a look at it now would hold the frame until it is done. */
 function busy(){if(linking?.isReady())linking=null;return linking!==null;}

 function look(i,style){
  const entry=looks[i]??={texture:null,shape:-1,aspect:1,insetU:0,insetV:0,blocks:false,additive:0,run:null,unit:0};
  const owner=style.texture&&broker?images.get(style.texture)??want(style.texture):null,texture=owner?.texture??null;
  if(owner&&!texture)missing.add(style.texture);
  entry.texture=texture;entry.shape=-1-Math.max(0,SHAPES.indexOf(style.sprite_shape));entry.additive=style.additive?1:0;entry.run=null;
  entry.aspect=texture?owner.width/owner.height:1;entry.blocks=texture?.isCompressedTexture===true;
  // Half a texel: linear filtering at the rim of a cell must not reach the cell beside it.
  entry.insetU=texture?.5/owner.width:0;entry.insetV=texture?.5/owner.height:0;
 }
 function open(index,needed){const run=runAt(index,needed);run.textures.length=0;run.count=0;return run;}
 function cell(out,at,entry,u,v,w,h){
  if(entry.blocks){v=1-v;h=-h;} // stored bottom row first
  out[at]=u;out[at+1]=v;out[at+2]=w;out[at+3]=h;
 }
 function same(out,at){out[at+4]=out[at];out[at+5]=out[at+1];out[at+6]=out[at+2];out[at+7]=out[at+3];}
 function fill({styles,rows}){
  fills++;live=0;used=0;missing.clear();
  for(let i=0;i<styles.length;i++)look(i,styles[i]);
  const fit=imageFit?.active?imageFit:null,unit=size.y/100;
  let run=null,out=null,o=0;
  for(let at=0;at<rows.length;at+=PARTICLE_VALUES){
   const height=rows[at+5],alpha=rows[at+9];if(!(height>0&&alpha>0))continue;
   const entry=looks[rows[at]],texture=entry.texture;
   if(!run||texture&&entry.run!==run){
    let k=run&&texture?run.textures.indexOf(texture):-1;
    if(!run||texture&&k<0&&run.textures.length===MAX_TEXTURES){run=open(used++,(rows.length-at)/PARTICLE_VALUES);out=run.buffer.array;o=0;}
    if(texture){if(k<0)k=run.textures.push(texture)-1;entry.run=run;entry.unit=k;}
   }
   let aspect=entry.aspect;const framed=texture!==null&&rows[at+14]===rows[at+14],u=entry.insetU,v=entry.insetV;
   if(framed){
    aspect*=rows[at+16]/rows[at+17];
    cell(out,o+8,entry,rows[at+14]+u,rows[at+15]+v,rows[at+16]-2*u,rows[at+17]-2*v);
    if(rows[at+18]===rows[at+18])cell(out,o+12,entry,rows[at+18]+u,rows[at+19]+v,rows[at+20]-2*u,rows[at+21]-2*v);else same(out,o+8);
   }else{cell(out,o+8,entry,0,0,1,1);same(out,o+8);}
   out[o]=rows[at+2];out[o+1]=rows[at+3];out[o+2]=height;out[o+3]=aspect;
   out[o+4]=rows[at+6];out[o+5]=rows[at+7];out[o+6]=rows[at+8];out[o+7]=alpha;
   const eroded=rows[at+12]===rows[at+12];
   out[o+16]=framed?rows[at+11]:0;out[o+17]=eroded?rows[at+12]:0;out[o+18]=eroded?rows[at+13]:-1;out[o+19]=entry.additive;
   out[o+20]=rows[at+10];out[o+21]=texture?entry.unit:entry.shape;out[o+22]=entry.blocks?1:0;out[o+23]=0;
   if(fit&&texture)fit.ui(texture,[height*aspect*unit,0],[0,height*unit],framed?[rows[at+14],rows[at+15],rows[at+14]+rows[at+16],rows[at+15]+rows[at+17]]:[0,0,1,1]);
   o+=STRIDE;run.count++;live++;
  }
  for(let i=0;i<runs.length;i++){
   const {mesh,geometry,buffer,textures,count}=runs[i],drawn=i<used;
   if(!drawn){runs[i].count=0;textures.length=0;}
   bind(runs[i]);mesh.visible=drawn;if(!drawn)continue;
   geometry.instanceCount=count;buffer.clearUpdateRanges();buffer.addUpdateRange(0,count*STRIDE);buffer.needsUpdate=true;
  }
 }

 function clear(){
  const old=runs.splice(0);looks.length=0;filled=declared=broker=catalog=null;live=used=0;compiled=false;linking=null;
  for(const run of old){scene.remove(run.mesh);run.geometry.dispose();run.mesh.material.dispose();}
  forgetAll();
 }
 return {
  /** Draws the world's overlay particles over whatever the canvas holds. Nothing to draw: nothing is submitted.
   *  `wait: false`: while their program is still being linked the frame goes on without them. */
  draw(world,{wait=true}={}){
   if(disposed||!available()||renderer.getContext().isContextLost())return {skipped:true,particles:0};
   draws++;declare(world?.particle_effects);if(loading.size)loadOne();
   const {overlay}=particleLayers(world);
   if(!overlay){if(live||filled){filled=null;live=used=looks.length=0;for(const run of runs){run.count=0;run.mesh.visible=false;}}missing.clear();return {skipped:false,particles:0};}
   if(!wait){if(!compiled)link();if(busy())return {skipped:false,particles:0};}
   renderer.getDrawingBufferSize(size);
   if(imageFit&&fitRun!==imageFit.run){fitRun=imageFit.run;filled=null;}
   // The same publication drawn again (a display faster than the game) keeps its buffer.
   if(filled!==overlay){fill(overlay);filled=overlay;}
   if(!live)return {skipped:false,particles:0};
   stage.set(size.y/size.x/50,1/50);
   const autoClear=renderer.autoClear,test=renderer.getScissorTest(),target=renderer.getRenderTarget(),ratio=renderer.getPixelRatio();renderer.getViewport(viewport);
   try{renderer.autoClear=false;renderer.setRenderTarget(null);renderer.setScissorTest(false);renderer.setViewport(0,0,size.x/ratio,size.y/ratio);renderer.render(scene,camera);submits++;}
   // A program that failed to link with empty logs: skip while the renderer waits for the loss (link-loss.js).
   catch(error){if(!isSuspectedContextLoss(error))throw error;try{renderer.resetState?.();}catch{/* the skip stands */}return {skipped:true,particles:0};}
   finally{renderer.setRenderTarget(target);renderer.setViewport(viewport);renderer.setScissorTest(test);renderer.autoClear=autoClear;}
   return {skipped:false,particles:live};
  },
  /** Has every image the effects draw over the UI on the GPU, or knows that it failed: a start that shows no half-loaded picture. */
  async ready(effects){
   if(disposed||renderer.getContext().isContextLost())return;
   declare(effects);
   await Promise.all([...loading].map(async owner=>{
    if(!decoded(owner)&&owner.lease)await owner.lease.promise?.catch(()=>{});
    const image=loading.has(owner)?decoded(owner):null;if(!image)return;
    const staged=await stager?.stage(image,IMAGE_STAGE_UI)??null;
    if(disposed||!loading.has(owner)||owner.lease?.image!==image||renderer.getContext().isContextLost()){staged?.close();return;}
    upload(owner,image,staged);
   }));
  },
  /** What drawn particles asked for and do not have, by asset id. */
  images(){const waiting=[],failed=[];for(const id of missing){const error=images.get(id)?.error;if(error)failed.push({id,error:String(error.message??error)});else waiting.push(id);}return {loading:waiting,failed};},
  contextLost(){clear();},
  clear,
  dispose(){if(disposed)return;disposed=true;try{clear();}finally{white.dispose();}},
  metrics:()=>({particles:live,draw_calls:live?used:0,fills,submits,capacity:runs.reduce((sum,run)=>sum+run.capacity,0),instance_buffer_bytes:runs.reduce((sum,run)=>sum+run.capacity*STRIDE*4,0),
   images:images.size,images_on_gpu:[...images.values()].filter(owner=>owner.texture).length,image_bytes_estimate:[...images.values()].reduce((sum,owner)=>sum+(owner.texture?owner.bytes:0),0)}),
 };
}

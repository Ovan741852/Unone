// Decodes a picture off the main thread right before it goes to the GPU.
//
// The browser decodes an <img> again, on the main thread, inside the WebGL call that uploads it: 30 ms for a 2240x1260
// WebP, whatever image.decode() did before. An ImageBitmap made from the file is decoded on another thread and uploads
// in 2 ms. So an upload asks for one a few frames ahead, puts it on the GPU and closes it at once: the <img> stays the
// picture everybody holds, and no second set of pixels stays in memory.
//
// It needs the file itself, which image-files.mjs keeps (`image_keep_bytes`); without it, for a small picture, or in a
// browser whose bitmaps do not carry the same pixels, take() returns null and the <img> is uploaded as before.
import {imageFileBlob} from './image-files.mjs';

// WebGL ignores its flip and premultiply switches for an ImageBitmap, so the bitmap is made the way it is uploaded.
export const IMAGE_STAGE_WORLD='world',IMAGE_STAGE_UI='ui';
const OPTIONS={
 world:{imageOrientation:'flipY',premultiplyAlpha:'none',colorSpaceConversion:'none'},
 ui:{imageOrientation:'none',premultiplyAlpha:'premultiply',colorSpaceConversion:'none'},
};
const SMALL_PIXELS=128*128,AT_ONCE=8,MAX_STAGED_BYTES=64*1024*1024,UNUSED_MS=4000;
// A browser that never answers must not hold a picture back for good: the <img> is decoded already and always works.
const DECODE_LIMIT_MS=8000;
export const IMAGE_STAGE_PENDING=Symbol('image stage pending');

/** @param {{probe:()=>Promise<boolean>,fileOf?:Function,createBitmap?:Function|null,maxSize?:number,now?:()=>number}} options */
export function createImageStager({probe,fileOf=imageFileBlob,createBitmap=globalThis.createImageBitmap?.bind(globalThis)??null,maxSize=Infinity,now=()=>performance.now(),timer=(f,ms)=>setTimeout(f,ms),clearTimer=n=>clearTimeout(n)}){
 const jobs=new Map(),refused=new WeakSet(),queue=[],resting=[];
 let supported=createBitmap?null:false,probing=null,running=0,bytes=0,closed=false,staged=0,failures=0;
 // Decoding, or finding out whether this browser can: what waits in the queue after that waits for take().
 const busy=()=>!closed&&(running>0||probing!==null&&supported===null);
 function rest(){if(!busy())while(resting.length)resting.pop()();}
 function limited(work,late){return new Promise((done,fail)=>{
  let over=false;const limit=timer(()=>{over=true;fail(Error('IMAGE_STAGE_TIMEOUT'));},DECODE_LIMIT_MS);limit?.unref?.();
  Promise.resolve().then(work).then(value=>{if(over)late?.(value);else{clearTimer(limit);done(value);}},error=>{clearTimer(limit);fail(error);});
 });}
 function test(){return probing??=limited(probe).then(ok=>{supported=ok===true;},()=>{supported=false;}).then(()=>{if(!supported)drop();else pump();rest();});}
 function forget(job){
  if(jobs.get(job.image)?.get(job.use)===job){const uses=jobs.get(job.image);uses.delete(job.use);if(!uses.size)jobs.delete(job.image);}
  if(job.counted){job.counted=false;bytes-=job.bytes;}
 }
 function drop(){queue.length=0;for(const uses of [...jobs.values()])for(const job of [...uses.values()]){job.dropped=true;forget(job);job.bitmap?.close?.();for(const wake of job.wakes)wake();}}
 function pump(){
  while(supported&&!closed&&queue.length&&running<AT_ONCE&&(!bytes||bytes+queue[0].bytes<=MAX_STAGED_BYTES)){
   const job=queue.shift();if(job.dropped)continue;
   running++;bytes+=job.bytes;job.counted=true;
   limited(()=>createBitmap(job.blob,OPTIONS[job.use]),bitmap=>bitmap.close?.()).then(bitmap=>{
    if(job.dropped){bitmap.close?.();return;}
    if(bitmap.width!==job.width||bitmap.height!==job.height){bitmap.close?.();throw Error('IMAGE_STAGE_SIZE');}
    job.bitmap=bitmap;job.readyAt=now();
   }).catch(()=>{failures++;refused.add(job.image);forget(job);}).finally(()=>{running--;job.settled=true;for(const wake of job.wakes)wake();pump();rest();});
  }
 }
 // A page that was left before it was shown never asks for its bitmaps.
 function expire(){const at=now();for(const uses of [...jobs.values()])for(const job of [...uses.values()])if(job.bitmap&&at-job.readyAt>UNUSED_MS){forget(job);job.bitmap.close?.();}}
 function open(image,use){
  if(closed||supported===false||!OPTIONS[use]||refused.has(image)||image?.ktx2)return null;
  const width=image?.naturalWidth,height=image?.naturalHeight; // an HTML image only
  if(!(width*height>SMALL_PIXELS)||width>maxSize||height>maxSize)return null;
  let job=jobs.get(image)?.get(use);
  if(!job){
   const blob=fileOf(image.src);if(!blob||blob.type.includes('svg'))return null;
   expire();
   job={image,use,blob,width,height,bytes:width*height*4,bitmap:null,readyAt:0,counted:false,settled:false,dropped:false,wakes:[]};
   if(!jobs.has(image))jobs.set(image,new Map());jobs.get(image).set(use,job);queue.push(job);
   if(supported===null)test();else pump();
  }
  return job;
 }
 return Object.freeze({
  /** A bitmap to upload now (the caller closes it), PENDING until it is decoded, or null: upload the <img> itself. */
  take(image,use){
   const job=open(image,use);if(!job)return null;if(!job.bitmap)return IMAGE_STAGE_PENDING;
   forget(job);staged++;pump();return job.bitmap;
  },
  /** The same for a caller that can wait: null at once, or a promise of the bitmap or null. */
  stage(image,use){
   const job=open(image,use);if(!job)return null;
   return (job.settled||job.dropped?Promise.resolve():new Promise(done=>job.wakes.push(done))).then(()=>{
    if(!job.bitmap||jobs.get(image)?.get(use)!==job)return null;
    forget(job);staged++;pump();return job.bitmap;
   });
  },
  /** Resolves when no picture is being decoded: whatever can be taken now is there. */
  settled(){return busy()?new Promise(done=>resting.push(done)):Promise.resolve();},
  close(){if(closed)return;closed=true;drop();rest();},
  metrics:()=>({image_stage_supported:supported,images_staged:staged,image_stage_failures:failures,image_stage_waiting:[...jobs.values()].reduce((n,uses)=>n+uses.size,0),image_stage_bytes:bytes}),
 });
}

// Uploads `texture` from a staged bitmap. The texture keeps its <img>, which a restored context uploads again.
export function uploadStaged(texture,bitmap,upload){
 const {source}=texture,image=source.data;
 source.data=bitmap;try{upload(texture);}finally{source.data=image;bitmap.close?.();}
}

// 2x2, straight alpha: red, half green / quarter blue, white. Uploads it both ways and reads the pixels back.
const PROBE_PNG='iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAGUlEQVR4nAXBAQEAAAjDoEV7NJsjpKSrDB5BFwi5xmMa3AAAAABJRU5ErkJggg==';
export async function probeImageStage(gl,{createBitmap=globalThis.createImageBitmap.bind(globalThis),bytes=PROBE_PNG}={}){
 const blob=new Blob([Uint8Array.from(atob(bytes),c=>c.charCodeAt(0))],{type:'image/png'});
 const pixels={world:[0,0,255,64,255,255,255,255,255,0,0,255,0,255,0,128],ui:[255,0,0,255,0,128,0,128,0,0,64,64,255,255,255,255]};
 for(const use of Object.keys(OPTIONS)){
  const bitmap=await createBitmap(blob,OPTIONS[use]);
  if(gl.isContextLost())return false;
  // Its own objects only, and every binding it touches put back: the renderer caches what it bound.
  const unit=gl.getParameter(gl.ACTIVE_TEXTURE),bound=gl.getParameter(gl.TEXTURE_BINDING_2D),target=gl.getParameter(gl.FRAMEBUFFER_BINDING);
  const flags=[gl.UNPACK_FLIP_Y_WEBGL,gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL,gl.UNPACK_COLORSPACE_CONVERSION_WEBGL,gl.UNPACK_ALIGNMENT].map(name=>[name,gl.getParameter(name)]);
  const texture=gl.createTexture(),frame=gl.createFramebuffer(),read=new Uint8Array(16);
  try{
   gl.bindTexture(gl.TEXTURE_2D,texture);
   gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL,use==='world');gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL,use==='ui');gl.pixelStorei(gl.UNPACK_COLORSPACE_CONVERSION_WEBGL,gl.NONE);gl.pixelStorei(gl.UNPACK_ALIGNMENT,4);
   gl.texImage2D(gl.TEXTURE_2D,0,gl.RGBA,gl.RGBA,gl.UNSIGNED_BYTE,bitmap);
   gl.bindFramebuffer(gl.FRAMEBUFFER,frame);gl.framebufferTexture2D(gl.FRAMEBUFFER,gl.COLOR_ATTACHMENT0,gl.TEXTURE_2D,texture,0);
   gl.readPixels(0,0,2,2,gl.RGBA,gl.UNSIGNED_BYTE,read);
  }finally{
   gl.bindFramebuffer(gl.FRAMEBUFFER,target);gl.activeTexture(unit);gl.bindTexture(gl.TEXTURE_2D,bound);for(const [name,value]of flags)gl.pixelStorei(name,value);
   gl.deleteFramebuffer(frame);gl.deleteTexture(texture);bitmap.close?.();
  }
  if(read.some((value,i)=>Math.abs(value-pixels[use][i])>3))return false;
 }
 return true;
}

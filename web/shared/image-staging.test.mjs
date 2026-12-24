import test from 'node:test';
import assert from 'node:assert/strict';
import {createImageStager,uploadStaged,IMAGE_STAGE_PENDING} from './image-staging.mjs';

const turn=()=>new Promise(done=>setImmediate(done));
function fixture({ok=true,size=512,...options}={}){
 const made=[],closed=[],waiting=[];let clock=0;
 const image=(id,width=size)=>({src:'blob:'+id,naturalWidth:width,naturalHeight:width});
 const stager=createImageStager({probe:async()=>ok,fileOf:src=>src.startsWith('blob:')?{type:'image/webp',src}:null,now:()=>clock,
  createBitmap:(blob,how)=>{made.push([blob.src,how.imageOrientation,how.premultiplyAlpha]);return new Promise((done,fail)=>waiting.push({fail,done:(width=size)=>done({src:blob.src,width,height:width,close(){closed.push(blob.src);}})}));},...options});
 return {stager,image,made,closed,waiting,tick:ms=>{clock+=ms;}};
}

test('a picture is decoded the way its owner uploads it, and handed over once',async()=>{
 const f=fixture(),a=f.image('a');
 assert.equal(f.stager.take(a,'ui'),IMAGE_STAGE_PENDING);assert.equal(f.stager.take(a,'world'),IMAGE_STAGE_PENDING);await turn();
 assert.deepEqual(f.made,[['blob:a','none','premultiply'],['blob:a','flipY','none']]);
 f.waiting[0].done();await turn();
 assert.equal(f.stager.take(a,'ui').src,'blob:a');assert.equal(f.stager.take(a,'world'),IMAGE_STAGE_PENDING);
 assert.equal(f.stager.metrics().images_staged,1);
});

test('without a file, for a small picture or in a browser that fails the probe the <img> is used',async()=>{
 const f=fixture();
 assert.equal(f.stager.take({src:'https://x/a.webp',naturalWidth:512,naturalHeight:512},'ui'),null);
 assert.equal(f.stager.take(f.image('small',64),'ui'),null);assert.equal(f.stager.take({ktx2:{}},'ui'),null);
 const bad=fixture({ok:false}),b=bad.image('b'),wait=bad.stager.stage(b,'world');
 assert.equal(await wait,null);assert.equal(bad.stager.take(b,'world'),null);assert.equal(bad.made.length,0);
});

test('a picture that cannot be decoded, or comes out at another size, falls back for good',async()=>{
 const f=fixture(),a=f.image('a'),b=f.image('b'),waitA=f.stager.stage(a,'world'),waitB=f.stager.stage(b,'world');await turn();
 f.waiting[0].fail(Error('decode'));f.waiting[1].done(256);
 assert.equal(await waitA,null);assert.equal(await waitB,null);assert.deepEqual(f.closed,['blob:b']);
 assert.equal(f.stager.take(a,'world'),null);assert.equal(f.stager.metrics().image_stage_bytes,0);
});

test('bitmaps nobody came for are closed, and few wait at once',async()=>{
 const f=fixture({size:2048}),images=Array.from({length:12},(_,i)=>f.image('p'+i));
 for(const image of images)f.stager.take(image,'ui');await turn();
 assert.equal(f.made.length,4,'64 MiB of 2048x2048 pictures');
 f.waiting[0].done();await turn();f.tick(5000);f.stager.take(f.image('late'),'ui');
 assert.deepEqual(f.closed,['blob:p0']);
 f.waiting[1].done();await turn();f.stager.close();assert.deepEqual(f.closed,['blob:p0','blob:p1']);
 assert.equal(f.stager.take(images[5],'ui'),null);
});

test('a texture keeps its <img> after a staged upload, also when the upload throws',()=>{
 const image={},bitmap={closed:0,close(){this.closed++;}},texture={source:{data:image}};let seen=null;
 uploadStaged(texture,bitmap,value=>{seen=value.source.data;});
 assert.equal(seen,bitmap);assert.equal(texture.source.data,image);assert.equal(bitmap.closed,1);
 assert.throws(()=>uploadStaged(texture,bitmap,()=>{throw Error('LOST');}),/LOST/);assert.equal(texture.source.data,image);
});

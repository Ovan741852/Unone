// What the development player says by itself about images that cost memory nobody sees.
import test from 'node:test';
import assert from 'node:assert/strict';
import {adviseOnImages,createImageAdvice,EVERY} from './image-advice.js';

const image=(id,width,drawn,extra={})=>({id,bytes:width*width*4,copies:1,width,height:width,drawn_width:drawn,drawn_height:drawn,larger_by:Math.round(width/drawn*10)/10,seen_frames:20,drawn_in:['world'],through_shader:false,...extra});
const report=(images,cache)=>({measured_frames:20,...(cache?{cache}:{}),images});

test('images that suit the screen, small ones and ones barely seen are no finding',()=>{
 assert.deepEqual(adviseOnImages(report([])),[]);
 assert.deepEqual(adviseOnImages(report([image('fits',1024,900),image('small',256,20),image('newborn',2048,40,{seen_frames:3}),{...image('unseen',2048,1),larger_by:null,seen_frames:0,width:null,height:null}])),[]);
});
test('a finding names the worst first, says what the size should be, and carries the numbers',()=>{
 const [finding,...rest]=adviseOnImages(report([image('texture://badge',1024,256),image('texture://plume',2048,256),image('texture://sheet',2048,256,{through_shader:true}),image('texture://card',1024,200,{seen_frames:1,drawn_in:['ui']})]));
 assert.deepEqual(rest,[]);assert.equal(finding.code,'IMAGES_LARGER_THAN_DRAWN');
 assert.deepEqual(finding.facts.images.map(entry=>entry.id),['texture://plume','texture://card','texture://badge'],'an interface that stands still is composed, and measured, once');
 assert.match(finding.explanation,/^3 images hold about 23\.3 MB .*texture:\/\/plume is 2048x2048, drawn at most 256x256; /);assert.doesNotMatch(finding.explanation,/sheet/,'a shader may draw one frame of it at a time');
 assert.match(finding.explanation,/resize the files to about the size they are drawn\.$/);
});
test('copies of one image and images loaded again and again are findings of their own',()=>{
 const cache={max_idle_bytes:64<<20,in_use_bytes_estimate:97<<20,reloaded:12,reloaded_bytes_estimate:40<<20};
 const codes=value=>adviseOnImages(value).map(finding=>finding.code);
 assert.deepEqual(codes(report([image('twice',1024,900,{copies:2,bytes:2*1024*1024*4})])),['IMAGES_STORED_TWICE']);
 const [over]=adviseOnImages(report([image('fits',1024,900)],cache));
 assert.match(over.explanation,/^12 times an image \(40 MB in all\).* may keep 64 MB \(97 MB more is on screen\)\. Raise texture_cache\.max_idle_bytes in player\.presentation\.json\.$/);
 assert.deepEqual(codes(report([image('large',2048,100)],cache)),['IMAGES_LARGER_THAN_DRAWN','IMAGES_LOADED_AGAIN']);
 const [sheets]=adviseOnImages(report([image('sheet',2048,100,{through_shader:true})],cache));
 assert.equal(sheets.code,'IMAGES_LOADED_AGAIN');assert.match(sheets.explanation,/One image a shader samples is larger than the shape it is drawn on, which a shader may need: look at them in the developer API's images\. Raise/);
 assert.deepEqual(codes(report([image('fits',1024,900)],{...cache,reloaded:3})),[],'much on screen is no finding, and a few reloads are none');
});
test('each renderer is measured once from its start, and an image is warned about once',()=>{
 const starts=[],warned=[];let images=[image('texture://plume',2048,256)];
 const fit=name=>({start:options=>starts.push([name,options.every]),report:()=>report(images)});
 let current=null;const advice=createImageAdvice({getImageFit:()=>current,warn:text=>warned.push(text)});
 advice.poll();assert.deepEqual([starts,advice.read()],[[],[]],'no official renderer, nothing to say');
 current=fit('first');advice.poll();advice.poll();advice.poll();
 assert.deepEqual(starts,[['first',EVERY]]);assert.equal(warned.length,1);assert.match(warned[0],/^IMAGES_LARGER_THAN_DRAWN: An image holds about/);
 assert.equal(advice.news().length,1);assert.equal(advice.news().length,0,'an answer carries it once');assert.equal(advice.read().length,1,'status always says it');
 images=[...images,image('texture://more',1024,100)];advice.poll();assert.equal(warned.length,2);assert.equal(advice.read()[0].facts.images.length,2);assert.match(warned[1],/An image holds .*more/);assert.doesNotMatch(warned[1],/plume/,'each image once');
 assert.deepEqual(advice.news(),[],'status carried both');images=[...images,image('texture://third',1024,100)];advice.poll();assert.deepEqual(advice.news()[0].facts.images.map(entry=>entry.id),['texture://third']);
 images=[];advice.poll();assert.deepEqual(advice.read(),[],'fixed');
 current=fit('second');advice.poll();assert.deepEqual(starts.at(-1),['second',EVERY]);
});

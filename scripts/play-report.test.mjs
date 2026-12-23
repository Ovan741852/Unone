import test from 'node:test';import assert from 'node:assert/strict';
import {mergeOrder,buildReport,couldStayCompressed,suggestGroups,summary} from './play-report.mjs';
test('a new play leads, earlier plays keep what it did not reach, removed pictures leave',()=>{
 assert.deepEqual(mergeOrder(['b','a','page:x'],['a','c','gone'],new Set(['a','b','c'])),['b','a','c']);
});
test('the report separates what needs a decision from what does not',()=>{
 const row=(id,size,drawn,extra={})=>({id,bytes:size*size*4,width:size,height:size,drawn_width:drawn,drawn_height:drawn,larger_by:size/drawn,through_shader:false,...extra});
 const fit={images:[row('big',1024,256),row('fits',512,500),row('shader',1024,64,{through_shader:true}),{id:'held',bytes:9e6,width:null,larger_by:null}]};
 const report=buildReport({uses:['big','fits','other'],fit,ratio:1,screen:[1280,720]},['big','fits'],new Map([['big',10],['fits',20],['later',30]]));
 assert.deepEqual(report.larger_than_drawn.map(r=>[r.id,r.larger_by,r.wasted_bytes]),[['big',4,3932160]]);
 assert.deepEqual([report.used,report.not_seen],[{pictures:2,file_bytes:30},{pictures:1,file_bytes:30,ids:['later']}]);
 assert.match(summary(report),/big {2}1024x1024, drawn 256x256/);assert.match(summary(report),/may only mean/);
});
test('drawn pictures that would shrink on the GPU are suggested, compressed and small ones are not',()=>{
 const row=(id,width,height)=>({id,width,height}),images=[row('map',1024,1024),row('odd',1022,601),row('icon',64,64),row('done',2048,2048),{id:'held',width:null}];
 assert.deepEqual(couldStayCompressed(images,new Set(['done'])),[{id:'map',pixels:[1024,1024],gpu_bytes:4194304,saved_bytes:3145728},
  {id:'odd',pixels:[1022,601],gpu_bytes:2456888,saved_bytes:1842666,resize_to:[1024,604]}]);
 const report=buildReport({uses:['map'],fit:{images:images.map(r=>({...r,larger_by:1}))},ratio:1,screen:[1,1]},['map'],new Map([['map',1]]),new Map(),new Set(['done']));
 assert.match(summary(report),/2 drawn pictures take 6\.3 MB on the GPU.*4\.8 MB less/);assert.match(summary(report),/pad it to 1024x604/);
});
test('a pause in the play starts a new group; a few stragglers stay with the part before',()=>{
 const ids=['a','b','c','d','e','f','g','h','i'],first=new Map([['a',0],['b',1],['page:x',2],['c',9],['d',20],['e',20],['f',21],['g',21],['h',22]]);
 assert.deepEqual(suggestGroups(first,new Map(ids.map(id=>[id,10]))).map(g=>[g.name,g.from_seconds,g.file_bytes,g.ids.join('')]),[['start',0,30,'abc'],['part-2',20,50,'defgh']]);
});
test('sounds join the group of the part they first played in',()=>{
 const first=new Map([['a',0],['click',1],['b',1],['boss',9],['c',9],['d',9],['e',10]]);
 const groups=suggestGroups(first,new Map(['a','b','c','d','e'].map(id=>[id,10])),new Map([['click',3],['boss',4],['unused',5]]));
 assert.deepEqual(groups.map(g=>[g.pictures,g.sounds,g.file_bytes,g.ids.join(' ')]),[[2,1,23,'a click b'],[3,1,34,'boss c d e']]);
});

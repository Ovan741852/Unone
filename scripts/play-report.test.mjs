import test from 'node:test';import assert from 'node:assert/strict';
import {mergeOrder,buildReport,summary} from './play-report.mjs';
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

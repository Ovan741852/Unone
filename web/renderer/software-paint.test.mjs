import test from 'node:test';
import assert from 'node:assert/strict';
import {createSoftwareRenderer} from './software-surface.js';
import {assets,at,mesh,page,picture,square} from './fixtures/canvas2d.mjs';

const COLOURS={r:[255,0,0],g:[0,255,0],b:[0,0,255],w:[255,255,255],k:[0,0,0],y:[255,255,0],h:[128,128,128]};
// Four different corners, so that a turned or mirrored picture shows it.
const corners=picture('corners',['rrgg','rrgg','bbww','bbww'],COLOURS);
const sheet=picture('sheet',['rrggbbww','rrggbbww','yykkhhrr','yykkhhrr'],COLOURS);
const holes=picture('holes',['rr..','rr..','....','....'],COLOURS);
const camera={position:{x:0,y:0},view_height:10,zoom:1};

/** Draws a world of 10 units, 40 x 40 pixels, and gives its pixels; a pixel is 4 to a unit. */
async function paint(world,withoutGpu={},pictures={corners,sheet,holes}){
 const canvas=page(40,40),renderer=await createSoftwareRenderer(canvas,{withoutGpu,getImageAssets:()=>assets(pictures)});
 const completion=renderer.draw({camera,...world});
 assert.deepEqual([canvas.width,canvas.height],[40,40]);
 return {canvas,renderer,completion,context:canvas.getContext('2d'),at:(x,y)=>canvas.at(Math.round(20+x*4),Math.round(20-y*4)).slice(0,3)};
}
const sprite=(asset,rest={},entity={})=>({transform:{x:0,y:0},rotation:0,scale:{x:1,y:1},sprite:{asset,size:{x:4,y:4},visible:true,layer:0,order:0,opacity:1,...rest},...entity});
// The picture at the four corners of a square of 4 units around the middle: top left, top right, bottom left, bottom right.
const four=at=>[at(-1,1),at(1,1),at(-1,-1),at(1,-1)];
const {r,g,b,w,y,k}=COLOURS;

test('a sprite stands upright, mirrored and turned as its entity says',async()=>{
 assert.deepEqual(four((await paint({entities:{s:sprite('corners')}})).at),[r,g,b,w]);
 assert.deepEqual(four((await paint({entities:{s:sprite('corners',{flip_x:true})}})).at),[g,r,w,b]);
 assert.deepEqual(four((await paint({entities:{s:sprite('corners',{},{rotation:Math.PI/2})}})).at),[g,w,r,b],'a quarter turn to the left');
 const moved=await paint({camera:{...camera,position:{x:1,y:-1}},entities:{s:sprite('corners',{},{transform:{x:3,y:1},scale:{x:.5,y:.5}})}});
 assert.deepEqual([moved.at(1.5,2.5),moved.at(2.5,1.5),moved.at(0,0)],[r,w,[17,24,39]]);
});

test('a sprite shows the cell of its sheet, and how much of itself it is told to',async()=>{
 for(const [frame,colour] of [[0,r],[1,g],[4,y],[5,k]])
  assert.deepEqual(four((await paint({entities:{s:sprite('sheet',{sheet:{columns:4,rows:2},frame})}})).at),Array(4).fill(colour));
 const half=await paint({entities:{s:sprite('sheet',{sheet:{columns:4,rows:2},frame:0,opacity:.5})}});
 assert.deepEqual(half.at(0,0),[136,12,20]);
});

test('a mesh shows its picture where its corners say, also mirrored or upside down',async()=>{
 const of=async(uv,rest)=>four((await paint({geometry3d:{m:square(4,{uv,texture:'corners',...rest})}})).at);
 assert.deepEqual(await of([0,0,1,1]),[r,g,b,w]);
 assert.deepEqual(await of([1,0,0,1]),[g,r,w,b],'mirrored from side to side');
 assert.deepEqual(await of([0,1,1,0]),[b,w,r,g],'upside down');
 assert.deepEqual(await of([0,.5,.5,1]),[r,r,r,r],'a cell');
 const two=mesh([[-2,-2,0,0,0,1,1,1,1],[2,-2,0,1,0,1,1,1,1],[2,2,0,1,1,1,1,1,1],[-2,2,0,0,1,1,1,1,1]],[3,0,1,1,2,3],{texture:'corners'});
 assert.deepEqual(four((await paint({geometry3d:{m:two}})).at),[r,g,b,w],'whichever way it is cut in two');
});

test('a picture that lies askew on its triangles is still in its place',async()=>{
 // The upper half squeezed: no parallelogram, so each triangle takes its own piece.
 const bent=mesh([[-2,-2,0,0,0,1,1,1,1],[2,-2,0,1,0,1,1,1,1],[1,2,0,1,1,1,1,1,1],[-1,2,0,0,1,1,1,1,1]],[0,1,2,0,2,3],{texture:'corners'});
 const drawn=await paint({geometry3d:{m:bent}});
 assert.deepEqual([drawn.at(-.6,1.5),drawn.at(.8,1.5),drawn.at(-1.3,-1.7),drawn.at(1.5,-1.7)],[r,g,b,w]);
 assert.deepEqual(drawn.at(-1.8,1.5),[17,24,39],'nothing beside it');
});

test('a colour multiplies a picture, as light of that colour would',async()=>{
 const {at,renderer}=await paint({geometry3d:{m:square(4,{texture:'corners',colour:[1,.214041,0,1]})}});
 for(const [seen,wanted] of [[at(-1,1),[255,0,0]],[at(1,1),[0,128,0]],[at(-1,-1),[0,0,0]],[at(1,-1),[255,128,0]]])
  seen.forEach((v,n)=>assert.ok(Math.abs(v-wanted[n])<=5,`${seen} for ${wanted}`));
 assert.equal(renderer.metrics().tinted_cells,1);
 // The copy's own colour, on top of it, and how much of it there is.
 const copy=await paint({geometry3d:{m:square(4,{colour:[1,1,1,.5]})},geometry3d_placements:{m:{transforms:[{position:{x:0,y:0,z:0},rotation:{x:0,y:0,z:0},scale:{x:1,y:1,z:1}}],colors:[[1,0,0,.5]]}}});
 assert.deepEqual(copy.at(0,0),[76,18,29]);
});

test('a look of one colour keeps only the outline of the picture; its colour is linear, as in a shader',async()=>{
 const world={shader_materials:{flash:{uniforms:{tone:[1,.214041,0]}}},entities:{s:sprite('holes',{},{shader_material:'flash'})}};
 for(const [looks,wanted] of [[{'fla*':'tint'},[255,128,0]],[{flash:{look:'tint',color:'#0000ff'}},[0,0,255]]]){
  const {at}=await paint(world,{looks});
  at(-1,1).forEach((v,n)=>assert.ok(Math.abs(v-wanted[n])<=5));assert.deepEqual(at(1,-1),[17,24,39]);
 }
 const own=await paint({...world,entities:{s:sprite('holes',{},{shader_material:'flash',sprite_uniforms:{tone:[0,1,0]}})}},{looks:{flash:'tint'}});
 assert.deepEqual(own.at(-1,1),g,'the sprite\'s own number');
});

test('plain rectangles from a white spot of a picture are filled, not cut out, however many colours they have',async()=>{
 const geometry3d={},plain=[.76,.48,.76,.52];
 for(let i=0;i<40;i++)geometry3d['m'+i]=square(1,{texture:'sheet',uv:[.8,.6,.95,.9],colour:[i/40,1,.5,1],material:{blend:'transparent',order:i}});
 const {renderer,context}=await paint({geometry3d});
 assert.equal(renderer.metrics().tinted_cells,0);assert.equal(context.log.filter(([kind])=>kind==='image').length,0,plain.join());
});

test('neighbours of one colour are one area, without a line between them',async()=>{
 const {context}=await paint({geometry3d:{m:square(4,{colour:[1,0,0,1]})}});
 assert.deepEqual(context.log.filter(([kind])=>kind==='path'),[['path','rgb(255,0,0)']]);
});

test('light is added',async()=>{
 const {at}=await paint({geometry3d:{under:square(4,{colour:[0,1,0,1]}),light:square(4,{colour:[1,0,0,.5],material:{blend:'additive',order:1}})}});
 assert.deepEqual(at(0,0),[128,255,0]);
});

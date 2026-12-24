import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from '../vendor/three/three.module.js';
import {createGpuUi} from './ui-gpu.js';

// The presenter with a budget of 0 ms: one upload a frame. No GPU, DOM or raster-quality claim.
function fixture(){
 let scene=null;const paints=[];
 const createSurface=()=>{const canvas={width:1,height:1},context={setTransform(){},clearRect(){},save(){},restore(){},beginPath(){},rect(){},clip(){},getImageData:(_x,_y,w,h)=>({data:new Uint8ClampedArray(w*h*4)})};canvas.getContext=()=>context;return canvas;};
 const gl={isContextLost:()=>false,pixelStorei(){},texSubImage2D(){}};
 const renderer={autoClear:true,capabilities:{maxTextureSize:4096},getDrawingBufferSize:v=>v.set(1000,1000),getPixelRatio:()=>1,getContext:()=>gl,state:{bindTexture(){}},
  properties:{get:t=>({__webglTexture:t})},getScissorTest:()=>false,getRenderTarget:()=>null,getViewport:v=>v.set(0,0,1000,1000),setRenderTarget(){},setScissorTest(){},setViewport(){},initTexture(){},render(s){scene=s;}};
 const ui=createGpuUi(THREE,renderer,{createSurface,uploadBudgetMs:0});
 const label=(id,text,k=1,more={})=>({kind:'text',id,text,rect:{x:10,y:10,width:20*k,height:8*k},style:{font_size:4*k,...more}});
 const draw=(nodes,{changed=true,paced=true}={})=>ui.draw({nodes,batches:new Map(),images:new Map(),scale:1,changed,paced,identity:'font',hasText:n=>n.kind==='text',paintText(_t,node){paints.push(node.text+'@'+node.style.font_size);},imageError(){}});
 const quad=()=>{const a=scene.children.find(m=>m.visible).geometry.getAttribute('uiOrigin').data.array;return[a[0],a[1],a[2],a[5]];};
 return {ui,label,draw,paints,quad,quads:()=>ui.metrics().quads};
}

test('a page turn is painted over frames while the page before stays, and coming back paints nothing',()=>{
 const f=fixture(),page=(name,n)=>Array.from({length:n},(_,i)=>f.label('n'+i,name+i)),first=page('one ',11),second=page('two ',12);
 assert.equal(f.draw(first).held,false,'the first page is never held');
 for(let i=0;i<11;i++)assert.equal(f.draw(second).held,true);assert.equal(f.quads(),11);
 assert.equal(f.draw(second).held,false);assert.equal(f.quads(),12);assert.equal(f.paints.length,23);
 assert.equal(f.draw(first).held,false);assert.equal(f.draw(second).held,false);
 assert.equal(f.paints.length,23,'both pages are still in the atlas');
});

test('a stepped frame shows its own composition at once',()=>{
 const f=fixture();f.draw([f.label('a','one')]);
 assert.equal(f.draw(['a','b','c'].map(id=>f.label(id,'two '+id)),{paced:false}).held,false);assert.equal(f.quads(),3);
});

test('a label that zooms keeps its raster and is painted sharp once it rests',()=>{
 const f=fixture(),at=k=>f.draw([f.label('a','Go',k)]);
 at(1);at(1.05);const small=f.paints.length;at(1.1);at(1.2);
 assert.equal(f.paints.length,small,'no paint while it moves');assert.equal(f.quad()[2],240);
 for(let i=0;i<6;i++)f.draw([f.label('a','Go',1.2)],{changed:false});
 assert.equal(f.paints.at(-1),'Go@4.8');assert.equal(f.paints.length,small+1);
});

test('opacity and box colours leave the glyphs alone; other words, colours or shapes are painted',()=>{
 const f=fixture(),show=(text,more,k)=>{f.draw([f.label('a',text,k??1,more)]);return f.paints.length;};
 const n=show('Go',{});assert.equal(show('Go',{opacity:.5,background:[1,0,0,1]}),n);
 assert.equal(show('Stop',{}),n+1);assert.equal(show('Stop',{color:[1,0,0,1]}),n+2);
 f.draw([{...f.label('a','Stop',1,{color:[1,0,0,1]}),rect:{x:10,y:10,width:40,height:8}}]);assert.equal(f.paints.length,n+3,'a box that grows alone is no zoom');
});

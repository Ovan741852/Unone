import test from 'node:test';
import assert from 'node:assert/strict';
import {createCanvasUi,flattenUi} from './canvas-ui.mjs';
import {createImageBatchResolver} from './ui-image-batch.mjs';
import {projectScrollTree} from './ui-scroll.mjs';
import {createUiTreePublication} from './ui-tree-publication.mjs';
const rect={x:0,y:0,width:50,height:50};
const tree=text=>({kind:'screen',id:'s',node:'s',children:[{kind:'button',id:'button',rect,text,action:text}]});
const owned=value=>createUiTreePublication(JSON.stringify(value)).value;
function harness(){
 const state={clears:0,prefixDraws:0,text:[],actions:[]},ctx={setTransform(){},clearRect(){state.clears++},save(){},restore(){},beginPath(){},rect(){},clip(){},fillText:text=>state.text.push(text),measureText:()=>({width:1})};
 const canvas={width:100,height:100,getContext:()=>ctx},ui=createCanvasUi(canvas,{onAction:e=>state.actions.push(e),getImageBatchPresenter:()=>({clear(){},drawPrefix(){state.prefixDraws++;return 0;}})});
 return {ui,state};
}

test('Canvas skips repeat serialization of private source and projected trees without suppressing GPU draws or dirty triggers',()=>{
 const {ui,state}=harness(),source=owned(tree('Go')),snapshot={world:{ui:source}};ui.draw(snapshot,{width:100,height:100,dpr:1});
 const original=JSON.stringify;let calls=0;
 try{JSON.stringify=(...args)=>{calls++;return original(...args);};for(let i=0;i<20;i++)ui.draw(snapshot,{width:100,height:100,dpr:1});}
 finally{JSON.stringify=original;}
 assert.equal(calls,0);assert.equal(state.clears,1);assert.equal(state.prefixDraws,21);
 ui.setFont('test-font');ui.draw(snapshot,{width:100,height:100,dpr:1});assert.equal(state.clears,2);
 ui.draw(snapshot,{width:100,height:100,dpr:2});assert.equal(state.clears,3);assert.equal(ui.hitTest(25,25).action,'Go');
 const projected={ui:projectScrollTree(source).tree};ui.draw(projected,{width:100,height:100,dpr:2});
 let projectedCalls=0;try{JSON.stringify=(...args)=>{projectedCalls++;return original(...args);};ui.draw(projected,{width:100,height:100,dpr:2});}finally{JSON.stringify=original;}
 assert.equal(projectedCalls,0);ui.dispose();
});

test('new private generations cancel stale control capture and still validate first-use geometry',()=>{
 const {ui,state}=harness();ui.draw({ui:owned(tree('Old'))});ui.pointer({kind:'down',pointerId:2,x:25,y:25});
 ui.draw({ui:owned(tree('New'))});assert.deepEqual(state.actions.map(e=>[e.action,e.phase]),[['Old','down'],['Old','cancel']]);assert.equal(ui.hitTest(25,25).action,'New');
 const invalid=tree('Bad');invalid.children[0].rect={...rect,width:-1};assert.throws(()=>ui.draw({ui:owned(invalid)}),/UI_RECT_INVALID/);
 ui.draw({ui:owned(tree('Restored'))});assert.equal(ui.hitTest(25,25).action,'Restored');ui.dispose();
});

test('preparing an owned projection uses its leaves and validates each inline batch once',()=>{
 const batch={kind:'image_batch',id:'hud',rect,quads:[{asset:'asset://icon',rect}]};
 const project=quadBatch=>projectScrollTree(owned({...tree('Go'),children:[quadBatch]})).tree;
 const projected=project(batch),stringify=JSON.stringify;
 let definitions=0,leaves;
 try{
  JSON.stringify=(value,...args)=>{
   if(value?.id==='hud')definitions++;
   return stringify(value,...args);
  };
  leaves=flattenUi(projected);
 }finally{JSON.stringify=stringify;}
 assert.equal(definitions,1);
 assert.equal(leaves[0],projected.children[0]);
 assert.throws(()=>flattenUi(project({...batch,quads:[]})),/UI_IMAGE_BATCH_EMPTY/);
});

test('a batch that was checked is not checked again while it stays, and one that says the same is the same drawing',()=>{
 const batch=x=>({kind:'image_batch',id:'hud',rect,quads:[{asset:'asset://icon',rect:{x,y:0,width:10,height:10},source:{x:0,y:0,width:4,height:4},tint:[1,0,0]}]});
 const published=x=>projectScrollTree(owned({...tree('Go'),children:[batch(x)]})).tree.children[0];
 const resolver=createImageBatchResolver(),first=published(0),kept=resolver.resolve(first).definition;
 assert.equal(kept.quads[0],first.quads[0],'frozen data needs no copy');
 assert.equal(resolver.resolve(first).definition,kept);
 assert.equal(resolver.resolve(published(0)).definition,kept,'another publication of the same words');
 assert.notEqual(resolver.resolve(published(.5)).definition,kept);
 // The same node is not read again: only the content it names is looked up. Each caller gets an object of its own.
 const names={kind:'image_batch',id:'art',rect,content:'sheet'},art=projectScrollTree(owned({...tree('Go'),children:[names]})).tree.children[0];
 const content=x=>({revision:1,bounds:{x:0,y:0,width:100,height:100},quads:[{asset:'asset://icon',rect:{x,y:0,width:10,height:10}}]});
 const one=resolver.resolve(art,{sheet:content(0)}),same=resolver.resolve(art,{sheet:content(0)}),other=resolver.resolve(art,{sheet:content(5)});
 assert.equal(same.clip,one.clip);assert.notEqual(same,one);one.note=1;assert.equal(resolver.resolve(art,{sheet:content(0)}).note,undefined);
 assert.equal(same.definition,one.definition);assert.equal(other.definition.quads[0].rect.x,5);assert.throws(()=>resolver.resolve(art,{}),/UI_IMAGE_RESOURCE_MISSING/);
 // What only a hand-made tree can do is still refused there, and what a publication can still say wrong here.
 const own={...batch(0),quads:[Object.defineProperty({asset:'asset://icon'},'rect',{enumerable:true,get:()=>rect})]};
 assert.throws(()=>resolver.resolve(own),/UI_IMAGE_BATCH_FIELDS/);
 const wrong=quad=>projectScrollTree(owned({...tree('Go'),children:[{...batch(0),quads:[{asset:'asset://icon',rect,...quad}]}]})).tree.children[0];
 for(const [quad,code]of[[{colour:1},/FIELDS/],[{asset:'https://x/y'},/ASSET/],[{tint:[2,0,0]},/TINT/],[{opacity:3},/OPACITY/],[{source:{x:-1,y:0,width:1,height:1}},/SOURCE/],[{rect:{x:0,y:0,width:0,height:1}},/BOUNDS/]])
  assert.throws(()=>resolver.resolve(wrong(quad)),code);
});

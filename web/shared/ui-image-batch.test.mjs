import test from 'node:test';
import assert from 'node:assert/strict';
import {createCanvasUi,createUiPointerRouter,flattenUi} from './canvas-ui.mjs';
import {uiUsage,UI_CONTRACT} from './ui-geometry.mjs';
import {projectScrollTree} from './ui-scroll.mjs';
import {createImageBatchResolver} from './ui-image-batch.mjs';
import {createUiTree} from './ui-tree.js';
const rect={x:0,y:0,width:100,height:100};
const quad=(asset='asset://a',overrides={})=>({asset,rect:{x:10,y:20,width:20,height:10},...overrides});
const batch=(quads=[quad()],overrides={})=>({kind:'image_batch',id:'artwork',rect,quads,...overrides});
const tree=(...children)=>({ui:{children}}),flush=()=>new Promise(setImmediate);
function surface(){
 const calls=[],stack=[],ctx={globalAlpha:1,setTransform(){},clearRect(){},beginPath(){},rect(){},clip(){},
  save(){stack.push(this.globalAlpha)},restore(){this.globalAlpha=stack.pop()},
  drawImage(...args){calls.push({args,alpha:this.globalAlpha})},fillText(){},measureText(){return {width:1}}};
 return {canvas:{width:200,height:100,getContext:()=>ctx},ctx,calls};
}
test('ordered batch uses existing image paint, source pixels, stage placement, DPR and per-quad opacity',async()=>{
 const s=surface(),requested=[],images=new Map(['asset://a','asset://b'].map(id=>[id,{id,width:40,height:40}]));
 const ui=createCanvasUi(s.canvas,{resolveAsset:id=>{requested.push(id);return images.get(id)}});
 const nodes=tree({kind:'image',id:'before',rect:{x:0,y:0,width:5,height:5},asset:'asset://b',fit:'stretch'},
  batch([quad('asset://a',{source:{x:2,y:3,width:8,height:9},opacity:.25}),quad('asset://b',{rect:{x:30,y:40,width:10,height:20},source:null,opacity:null}),quad('asset://a',{rect:{x:50,y:50,width:20,height:20},opacity:0})],{rect:{x:10,y:20,width:60,height:50}}),
  {kind:'image',id:'after',rect:{x:90,y:0,width:10,height:10},asset:'asset://a',fit:'stretch'});
 const draw=()=>ui.draw(nodes,{width:200,height:100,dpr:2});draw();await flush();s.calls.length=0;draw();
 assert.deepEqual(s.calls.map(c=>c.args[0].id),['asset://b','asset://a','asset://b','asset://a','asset://a']);
 assert.deepEqual(s.calls[1].args.slice(1),[2,3,8,9,40,140,80,20]);
 assert.deepEqual(s.calls[2].args.slice(1),[120,80,40,40]);
 assert.deepEqual(s.calls.map(c=>c.alpha),[1,.25,1,0,1]);assert.equal(s.ctx.globalAlpha,1);
 assert.deepEqual(requested,['asset://b','asset://a']);
 assert.equal(ui.report().nodes,3);assert.equal(ui.report().usage.logical_nodes,6);
 assert.equal(ui.report().usage.leaf_nodes,3);assert.equal(ui.report().usage.render_regions_upper_bound,5);assert.equal(ui.report().render_regions,5);ui.dispose();
});
test('art batches cannot own input or hide lower controls or decorative hit identity',()=>{
 const r=createUiPointerRouter(),button={kind:'button',id:'control',rect,text:'Go',action:'Go'};
 r.setTree({children:[button,batch()]});assert.equal(r.hitTest(12,22).action,'Go');assert.equal(r.pointer({kind:'down',x:12,y:22}),true);r.releaseAll();
 r.setTree({children:[{kind:'image',id:'lower',rect,asset:'x'},batch()]});assert.equal(r.hitTest(12,22).nodeId,'lower');assert.equal(r.pointer({kind:'down',x:12,y:22}),false);
 r.setTree({children:[batch()]});assert.equal(r.hitTest(12,22),null);assert.equal(r.pointer({kind:'down',x:12,y:22}),false);
});
test('batch and every quad consume the shared node/string budgets while remaining one leaf',()=>{
 const n=batch([quad(),quad('asset://b')]);const t={budget:{max_nodes:3},children:[n]};
 assert.deepEqual(uiUsage(t).subtrees,[['artwork',3]]);assert.equal(flattenUi(t).length,1);
 assert.throws(()=>uiUsage({...t,budget:{max_nodes:2}}),/UI_NODE_LIMIT: path=root.children\[0\].quads\[1\].*used=3/);
 assert.throws(()=>uiUsage({children:[batch([quad('asset://'+ 'a'.repeat(UI_CONTRACT.max_string_bytes))])]}),/UI_STRING_LIMIT.*quads\[0\]/);
});
test('batch contract rejects malformed artwork instead of interpreting controls or implicit transforms',()=>{
 const invalid=[
  [batch([]),'EMPTY'],[batch(null),'QUADS'],[batch([quad()],{style:{}}),'FIELDS'],[batch([quad()],{clip:rect}),'FIELDS'],
  [batch([quad('https://example.com/a')]),'ASSET'],[batch([quad('',{action:'Go'})]),'FIELDS'],[batch([quad('asset://a',{id:'per-quad'})]),'FIELDS'],
  [batch([quad('asset://a',{rect:{...rect,width:101}})]),'BOUNDS'],[batch([quad('asset://a',{opacity:NaN})]),'OPACITY'],[batch([quad('asset://a',{opacity:1.01})]),'OPACITY'],
  [batch([quad('asset://a',{source:{x:-1,y:0,width:2,height:2}})]),'SOURCE'],[batch([quad('asset://a',{source:{x:0,y:0,width:0,height:2}})]),'SOURCE'],
  [batch([quad('asset://a',{source:{x:0,y:0,width:Infinity,height:2}})]),'SOURCE'],
  ...[[1,1],[1,1,1,1],[],[NaN,0,0],[0,Infinity,0],[-.01,0,0],[0,1.01,0],[0,0,'1'],'white',1,{0:1,1:1,2:1,length:3}]
   .map(tint=>[batch([quad('asset://a',{tint})]),'TINT']),
 ];
 for(const [node,code]of invalid)assert.throws(()=>flattenUi({children:[node]}),new RegExp('UI_IMAGE_BATCH_'+code));
 const scroll={kind:'scroll_view',id:'scroll',rect,scroll:{axis:'vertical',enabled:true},children:[{kind:'component',id:'group',rect,children:[batch()]}]};
 assert.throws(()=>uiUsage({children:[scroll]}),/UI_IMAGE_BATCH_SPACE/);assert.throws(()=>projectScrollTree({children:[scroll]}),/UI_IMAGE_BATCH_SPACE/);
 let replacements=0;const legacy=createUiTree({replaceChildren(){replacements++}});
 assert.throws(()=>legacy(tree(batch())),/UI_HOST_CAPABILITY_UNSUPPORTED.*image_batch/);
 assert.throws(()=>legacy(tree(batch())),/UI_HOST_CAPABILITY_UNSUPPORTED.*image_batch/);assert.equal(replacements,0);
});
test('quad tint is an optional frozen r,g,b copy and part of the content identity',()=>{
 const tint=[1,.5,0],node=batch([quad('asset://a',{tint}),quad('asset://b',{tint:null}),quad('asset://a')]),resolver=createImageBatchResolver();
 const first=resolver.resolve(node).definition;
 assert.deepEqual(first.quads.map(q=>q.tint),[[1,.5,0],undefined,undefined]);assert.equal('tint'in first.quads[1],false);
 assert.ok(Object.isFrozen(first.quads[0].tint));assert.notEqual(first.quads[0].tint,tint);
 tint[1]=0;assert.equal(first.quads[0].tint[1],.5,'caller mutation cannot alias the validated quad');
 const second=resolver.resolve(node).definition;assert.notEqual(second.token,first.token);assert.deepEqual(second.quads[0].tint,[1,0,0]);
});
test('a crop that starts a rounding error before the picture starts at its edge',()=>{
 const resolve=source=>createImageBatchResolver().resolve(batch([quad('asset://a',{source})])).definition.quads[0].source;
 assert.deepEqual(resolve({x:-2.842170943040401e-14,y:0,width:400,height:400}),{x:0,y:0,width:400,height:400});
 assert.throws(()=>resolve({x:-.001,y:0,width:10,height:10}),/UI_IMAGE_BATCH_SOURCE/);
});
test('invalid decoded source bounds never stretch the whole image or erase another quad diagnostic',async()=>{
 const s=surface(),ui=createCanvasUi(s.canvas,{resolveAsset:()=>({width:40,height:40})});
 const bad=batch([quad('asset://a',{source:{x:30,y:0,width:20,height:10}}),quad('asset://a')]);
 const ordinary={kind:'image',id:'artwork/quad[0]',asset:'asset://a',rect};
 ui.draw(tree(bad,ordinary));await flush();ui.draw(tree(bad,ordinary));
 assert.equal(s.calls.length,2);assert.equal(ui.report().diagnostics.length,1);
 assert.equal(ui.report().diagnostics[0].code,'UI_IMAGE_BATCH_SOURCE_BOUNDS');assert.equal(ui.report().diagnostics[0].node,'artwork');assert.equal(ui.report().diagnostics[0].quad,0);
 ui.draw(tree(batch()));assert.deepEqual(ui.report().diagnostics,[]);ui.dispose();
});
test('quad used-set shares assets with image leaves and closes removed async decodes exactly once',async()=>{
 const s=surface(),pending=new Map(),closed=[],ui=createCanvasUi(s.canvas,{resolveAsset:id=>new Promise(resolve=>pending.set(id,resolve))});
 ui.draw(tree(batch([quad('asset://a'),quad('asset://b')])));await flush();
 ui.draw(tree({kind:'image',id:'keep',asset:'asset://a',rect}));
 pending.get('asset://b')({width:10,height:10,close(){closed.push('b')}});
 pending.get('asset://a')({width:10,height:10,close(){closed.push('a')}});await flush();
 assert.deepEqual(closed,['b']);assert.deepEqual(ui.report().assets,[{id:'asset://a',state:'ready'}]);
 ui.draw(tree());assert.deepEqual(closed,['b','a']);ui.dispose();assert.deepEqual(closed,['b','a']);
});
test('invalidation and disposal reject stale batch assets without late render requests',async()=>{
 const s=surface(),pending=[],closed=[],ui=createCanvasUi(s.canvas,{resolveAsset:()=>new Promise(resolve=>pending.push(resolve))});
 const n=tree(batch());ui.draw(n);await flush();ui.invalidateAssets();ui.draw(n);await flush();
 pending[0]({width:10,height:10,close(){closed.push('old')}});await flush();assert.deepEqual(closed,['old']);assert.equal(ui.report().assets[0].state,'loading');
 ui.dispose();pending[1]({width:10,height:10,close(){closed.push('new')}});await flush();assert.deepEqual(closed,['old','new']);assert.deepEqual(ui.report().assets,[]);
});
test('a quad transform is strict, frozen, part of the content, may leave the batch and refuses pixel snapping',()=>{
 const r=createImageBatchResolver(),turn={a:0,b:3,c:-3,d:0,tx:60,ty:-40},node=t=>batch([quad(),quad('asset://a',{transform:t})],{rect:{x:0,y:0,width:40,height:40}});
 const one=r.resolve(node(turn),{});assert.deepEqual(one.definition.quads[1].transform,turn);assert(Object.isFrozen(one.definition.quads[1].transform));assert(!('transform'in one.definition.quads[0]));
 assert.equal(r.resolve(node({...turn}),{}).definition,one.definition);assert.notEqual(r.resolve(node({...turn,tx:61}),{}).definition,one.definition);
 for(const bad of [[1,0,0,1,0,0],{a:1},{...turn,r:1},{...turn,a:NaN},'x'])assert.throws(()=>r.resolve(node(bad),{}),/UI_IMAGE_BATCH_TRANSFORM/);
 assert.throws(()=>r.resolve({...node(turn),pixel_snap:true},{}),/PIXEL_SNAP_TRANSFORM/);
});
test('Canvas clips the batch and turns the quad about the same corners',async()=>{
 const s=surface(),maps=[],clips=[];s.ctx.transform=(...m)=>maps.push(m);s.ctx.rect=(...r)=>clips.push(r);
 const ui=createCanvasUi(s.canvas,{resolveAsset:()=>({width:40,height:40})}),turn={a:0,b:2,c:-1,d:0,tx:50,ty:-10};
 const draw=()=>ui.draw(tree(batch([quad('asset://a',{transform:turn})])),{width:200,height:100,dpr:1});draw();await flush();maps.length=clips.length=s.calls.length=0;draw();
 // rect 10,20 20x10 on a 200x100 canvas: its top left corner 10,30 goes to 20,10, its right side runs up and its bottom to the right.
 const [a,b,c,d,x,y]=maps.at(-1),[,...args]=s.calls[0].args,[dx,dy,w,h]=args.slice(-4),at=(u,v)=>[a*u+c*v+x,b*u+d*v+y];
 assert(clips.some(r=>r.join()==="0,0,200,100"));assert.deepEqual([dx,dy,w,h],[0,0,40,10]);
 assert.deepEqual([at(0,0),at(w,0),at(0,h)].map(p=>p.map(v=>Math.round(v*1e6)/1e6+0)),[[40,90],[40,50],[60,90]]);ui.dispose();
});

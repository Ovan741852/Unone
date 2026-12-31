import test from 'node:test';
import assert from 'node:assert/strict';
import {InstanceTransfer,InstanceReceiver} from './instance-transfer.mjs';
import {applyUiTreeDifference,createUiTreePublication,uiTreePublication,uiTreeGeneration} from './ui-tree-publication.mjs';
import {createSavePublication,attachSavePublication,savePublication} from './save-publication.mjs';
const tree=text=>({kind:'screen',id:'screen',node:'screen',children:[{kind:'text',id:'text',text,rect:{x:0,y:0,width:50,height:50}}]});
const publication=text=>createUiTreePublication(JSON.stringify(tree(text)));
const heap=new ArrayBuffer(0);

test('worker sends UI JSON only on changed private publications and restores receiver-owned frozen trees',()=>{
 const sender=new InstanceTransfer(),receiver=new InstanceReceiver(),entry=publication('first'),source={world:{frame:1,ui:entry.value}};
 const first=sender.encode(source,heap);assert.equal(first.ui_tree.json,entry.text);assert.equal(first.value.world.ui,undefined);assert.equal(source.world.ui,entry.value);
 const decoded=receiver.accept(structuredClone(first));assert.deepEqual(decoded.world.ui,entry.value);assert.notEqual(decoded.world.ui,entry.value);
 assert(Object.isFrozen(decoded.world.ui.children[0].rect));assert.notEqual(uiTreeGeneration(decoded.world.ui),entry.token);
 for(let i=0;i<120;i++){
  const packet=sender.encode({world:{frame:i+2,ui:entry.value}},heap);assert(!Object.hasOwn(packet.ui_tree,'json'));
  const next=receiver.accept(structuredClone(packet));assert.equal(next.world.ui,decoded.world.ui);assert.equal(next.world.frame,i+2);
 }
 const changed=publication('changed'),next=receiver.accept(structuredClone(sender.encode({observation:{world:{ui:changed.value}}},heap))).observation;
 assert.equal(next.world.ui.children[0].text,'changed');assert.notEqual(next.world.ui,decoded.world.ui);assert.equal(decoded.world.ui.children[0].text,'first');
 assert.equal(sender.report().ui_definition_updates,2);assert.equal(sender.report().ui_unchanged_publications,120);
});

test('inline caller trees never acquire generation authority and clear earlier worker UI ownership',()=>{
 const sender=new InstanceTransfer(),receiver=new InstanceReceiver(),entry=publication('owned');
 receiver.accept(structuredClone(sender.encode({world:{ui:entry.value}},heap)));
 const raw=tree('mutable'),packet=sender.encode({world:{ui:raw}},heap);assert.equal(packet.ui_tree,undefined);assert.equal(packet.value.world.ui,raw);assert.equal(sender.ui,null);
 const result=receiver.accept(structuredClone(packet));assert.equal(receiver.ui,null);assert.equal(uiTreeGeneration(result.world.ui),undefined);
 raw.children[0].text='changed in place';assert.equal(sender.encode({world:{ui:raw}},heap).value.world.ui.children[0].text,'changed in place');
 const frozen=Object.freeze(tree('caller frozen'));assert.equal(sender.encode({world:{ui:frozen}},heap).ui_tree,undefined);
 const full=sender.encode({world:{ui:entry.value}},heap);assert.equal(full.ui_tree.json,entry.text);receiver.accept(structuredClone(full));
 receiver.accept(sender.encode({world:{frame:9}},heap));assert.equal(receiver.ui,null);assert.equal(sender.ui,null);
 sender.reset();assert.equal(sender.ui,null);receiver.clear();assert.equal(receiver.ui,null);
});

test('worker rejects invalid, conflicting, missing and stale UI deltas before replacing previous ownership',()=>{
 const sender=new InstanceTransfer(),receiver=new InstanceReceiver(),entry=publication('old');
 const first=sender.encode({world:{ui:entry.value}},heap),decoded=receiver.accept(structuredClone(first)),old=receiver.ui;
 const delta=sender.encode({world:{ui:entry.value}},heap);
 for(const mutate of [p=>p.ui_tree.generation='0',p=>p.ui_tree.extra=true,p=>p.ui_tree.format='other',p=>p.value.world.ui=tree('inline'),p=>p.ui_tree=null,p=>p.ui_tree.json=JSON.stringify(tree('forged'))]){
  const invalid=structuredClone(delta);mutate(invalid);assert.throws(()=>receiver.accept(invalid),/TRANSFER_UI_TREE_INVALID/);assert.equal(receiver.ui,old);
 }
 const missing=structuredClone(delta);missing.ui_tree.generation='999';assert.throws(()=>receiver.accept(missing),/TRANSFER_UI_TREE_MISSING/);
 const invalidJson=structuredClone(delta);invalidJson.ui_tree.generation='2';invalidJson.ui_tree.json='[]';assert.throws(()=>receiver.accept(invalidJson),/UI_TREE_PUBLICATION_INVALID/);assert.equal(receiver.ui,old);
 sender.reset();const fresh=sender.encode({world:{ui:publication('reloaded').value}},heap);assert(fresh.ui_tree.json);receiver.accept(structuredClone(fresh));
 assert.throws(()=>receiver.accept(structuredClone(first)),/TRANSFER_UI_TREE_INVALID/);assert.equal(decoded.world.ui.children[0].text,'old');
 receiver.clear();assert.throws(()=>receiver.accept(delta),/TRANSFER_UI_TREE_MISSING/);
});

test('UI, image and save publications keep all private grants after combined envelope restoration',()=>{
 const sender=new InstanceTransfer(),receiver=new InstanceReceiver(),ui=publication('combined'),save=createSavePublication('{"items":[1,2]}');
 const snapshot=attachSavePublication({world:{ui:ui.value},save_payload:save.value},save),decoded=receiver.accept(structuredClone(sender.encode(snapshot,heap)));
 assert.equal(uiTreePublication(decoded.world.ui).text,ui.text);assert.equal(savePublication(decoded).text,save.text);
 assert.equal(decoded.save_payload.items[1],2);assert(Object.isFrozen(decoded.save_payload.items));
});

test('of a changed screen only the changed children cross, and the page keeps the nodes of the others',()=>{
 const sender=new InstanceTransfer(),receiver=new InstanceReceiver(),screen={...tree('a'),children:['a','b','c'].map(text=>({...tree(text).children[0],id:text}))};
 // What the Core's reader does: the nodes that did not change stay the same objects.
 const next=(from,change)=>{const {children}=change(from.value),kept=[],changed=[];children.forEach((node,i)=>{const at=from.value.children.indexOf(node);if(at<0)changed.push(node);else kept.push([i,at,1]);});return applyUiTreeDifference(from,{count:children.length,kept,changed:JSON.stringify(changed)});};
 const page=entry=>{const packet=structuredClone(sender.encode({world:{ui:entry.value}},heap));return {wire:packet.ui_tree,ui:receiver.accept(packet).world.ui};};
 let entry=createUiTreePublication(JSON.stringify(screen));const first=page(entry);assert.equal(first.wire.json,entry.text);
 entry=next(entry,({children:[a,b,c]})=>({children:[a,{...b,text:'moved'},c]}));
 const second=page(entry);assert.deepEqual({count:second.wire.count,kept:second.wire.kept,changed:JSON.parse(second.wire.changed)},{count:3,kept:[[0,0,1],[2,2,1]],changed:[entry.value.children[1]]});assert(!Object.hasOwn(second.wire,'json'));
 assert.deepEqual(second.ui,entry.value);assert.equal(second.ui.children[0],first.ui.children[0]);assert.equal(second.ui.children[2],first.ui.children[2]);
 assert(Object.isFrozen(second.ui.children[1].rect));assert.equal(uiTreePublication(second.ui).text,uiTreePublication(entry.value).text);assert.equal(uiTreePublication(second.ui).bytes,Buffer.byteLength(JSON.stringify(entry.value)));
 assert.equal(first.ui.children[1].text,'b','an earlier tree stays as it was');
 // One more in the middle moves the others and changes none of them.
 entry=next(entry,({children:[a,b,c]})=>({children:[a,{...a,id:'new'},b,c]}));const third=page(entry);
 assert.deepEqual(third.wire.kept,[[0,0,1],[2,1,2]]);assert.equal(third.ui.children[3],second.ui.children[2]);assert.deepEqual(third.ui,entry.value);
 // Fewer and more children; then another screen, which crosses whole.
 entry=next(entry,({children:[a]})=>({children:[a]}));assert.deepEqual(page(entry).ui,entry.value);
 entry=next(entry,({children:[a]})=>({children:[a,{...a,id:'d'},{...a,id:'e'}]}));assert.deepEqual(page(entry).ui,entry.value);
 const other=createUiTreePublication(JSON.stringify({...screen,id:'other'}));assert.equal(page(other).wire.json,other.text);
 const held=receiver.ui,gap={format:'ui-tree-delta-v1',generation:'99',base:'1',count:1,kept:[[0,0,1]],changed:'[]'};
 assert.throws(()=>receiver.accept({value:{world:{}},ui_tree:gap}),/TRANSFER_UI_TREE_MISSING/);
 for(const wrong of [{count:2},{changed:'[{}]'},{changed:'{}'},{count:2,changed:'[1]'},{kept:[[0,3,1]]},{kept:[[0,0,2]]}])
  assert.throws(()=>receiver.accept({value:{world:{}},ui_tree:{...gap,base:held.generation,...wrong}}),/UI_TREE_PUBLICATION_INVALID/);
 assert.equal(receiver.ui,held);
});

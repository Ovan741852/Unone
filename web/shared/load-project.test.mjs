import test from 'node:test';
import assert from 'node:assert/strict';
import {assembleProject,loadProject,payloadDataSources,readObservation,textureCatalog} from './load-project.js';
import {playerErrorDetail} from './player-errors.mjs';
test('a production payload stages its data assets, entry bytecode and module bytecode',()=>{
  const payload={data_assets:[{id:'map',source:'map.bin'}],script_bytecode:{source:'script.luaubc'},script_module_bytecode:{source:'script-modules.luaubc'}};
  assert.deepEqual(payloadDataSources(payload),[{id:'map',source:'map.bin'},{id:'unone:script-bytecode',source:'script.luaubc'},
    {id:'unone:script-module-bytecode',source:'script-modules.luaubc'}]);
  assert.deepEqual(payloadDataSources({script:'return {}'}),[]);
});
test('assembly preserves every config declaration without a field allowlist',async()=>{
  const config={name:'test',entry_script:'main.luau',main_scene:'scene.json',audio:{categories:{music:{fade_in_frames:2}}},future_declaration:{nested:true}};
  const result=await assembleProject(config,async name=>{assert.equal(name,'main.luau');return 'return {}';},async name=>{assert.equal(name,'scene.json');return {entities:[]};});
  assert.deepEqual(JSON.parse(JSON.stringify(result)).config,config);
  assert.equal(result.script,'return {}');
});

test('observation decoding borrows the current heap without copying and releases it before returning',()=>{
 const encoder=new TextEncoder(),module={};let length=0,pointerReads=0,lengthReads=0,copies=0;
 module._unone_web_observation_ptr=()=>{pointerReads++;return 13;};module._unone_web_observation_len=()=>{lengthReads++;return length;};
 function publish(value){const bytes=encoder.encode(JSON.stringify(value));module.HEAPU8=new Uint8Array(bytes.length+32);module.HEAPU8.set(bytes,13);length=bytes.length;
  module.HEAPU8.slice=()=>{copies++;throw Error('unexpected observation copy');};}
 const value={world:{text:'門派 🐉',data:'x'.repeat(415000)},save_payload:{coins:7}};publish(value);
 const marks=[],first=readObservation(module,(name,bytes)=>marks.push([name,bytes]));assert.deepEqual(first,value);
 assert.deepEqual(marks.map(([n])=>n),['observation_view','observation_utf8','observation_parse','world_fields_restore','ui_tree_restore','ui_images_restore','save_restore','publication_commit']);assert.equal(marks[0][1],length);
 module.HEAPU8.fill(0);assert.deepEqual(first,value,'JSON result must not alias the borrowed heap');
 publish({world:{text:'new heap after WASM memory growth'}});assert.equal(readObservation(module).world.text,'new heap after WASM memory growth');
 assert.equal(pointerReads,2);assert.equal(lengthReads,2);assert.equal(copies,0);
});
test('a rejected project says why in words, and the error channel keeps them',()=>{
 const rejected={diagnostic:{code:'SCENE_INVALID',explanation:'unknown field `erosion_keys`, expected one of `color`'}},bytes=new TextEncoder().encode(JSON.stringify(rejected));
 const module={HEAPU8:new Uint8Array(4096),_unone_web_alloc:()=>2048,_unone_web_load_project:()=>1,_unone_web_observation_ptr:()=>0,_unone_web_observation_len:()=>bytes.length};module.HEAPU8.set(bytes);
 let error;try{loadProject(module,{config:{}});}catch(value){error=value;}
 assert.equal(error.message,'HOST_PROJECT_REJECTED: SCENE_INVALID: unknown field `erosion_keys`, expected one of `color`');assert.deepEqual(error.result,rejected);
 const event=playerErrorDetail(error,{phase:'startup'});assert.equal(event.code,'HOST_PROJECT_REJECTED');assert.match(event.message,/SCENE_INVALID: unknown field `erosion_keys`/);
});
test('the sprite catalog keeps only declared textures from the loaded manifest',async()=>{
  const manifest={version:1,assets:[{id:'texture://a',kind:'texture2d',source:'a.png'},{id:'mesh://b',kind:'mesh3d',source:'b.glb'}]};
  assert.deepEqual(textureCatalog(manifest),[{id:'texture://a',kind:'texture2d'}]);
  assert.deepEqual(textureCatalog(null),[]);
  const result=await assembleProject({entry_script:'main.luau',asset_manifest:'assets.json'},async()=>'return {}',async()=>manifest);
  assert.deepEqual(result.asset_catalog,[{id:'texture://a',kind:'texture2d'}]);
});

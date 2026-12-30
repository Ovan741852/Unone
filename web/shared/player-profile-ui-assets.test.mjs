import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import {createCanvasUi} from './canvas-ui.mjs';
import {createPlayerProfile} from '../player/profile.mjs';
const asset='texture://main-ui-diagnostic',tree={children:[{kind:'image',id:'i',asset,rect:{x:0,y:0,width:10,height:10}}]};
function fixture(search,ui){
 const presenter={target:()=>({width:100,height:100,scale:1}),draw:()=>({skipped:false,regions:1}),metrics:()=>({})};
 ui??=createCanvasUi(null,{getPresenter:()=>presenter,acquireAsset:()=>({state:'ready',image:{width:1,height:1},promise:Promise.resolve({width:1,height:1}),release(){}})});
 for(const [key,value] of Object.entries({window:{},document:{body:{dataset:{}}}}))Object.defineProperty(globalThis,key,{value,configurable:true,writable:true});
 const profile=createPlayerProfile();profile.open(search,{observeUi:ui.setAssetObserver,rebuildRenderer(){},packs:()=>null});
 return {profile,ui};
}
test('actual production main installs UI observation only through its existing profiler opt-in',()=>{
 for(const search of ['', '?unone_profile=0','?unone_profile=true']){const f=fixture(search);try{assert.equal(f.profile.profiler,null);assert.equal(f.ui.assetDiagnostics(),null);}finally{f.ui.dispose();}}
 const f=fixture('?unone_profile=1&unone_profile_limit=16');try{
  assert(f.ui.assetDiagnostics());f.ui.draw({world:{frame:7,ui:tree}});const report=f.profile.profiler.report();
  assert.equal(report.events.length,1);assert.equal(report.events[0].kind,'ui_asset');assert.equal(report.events[0].status,'ok');assert.equal(report.events[0].attrs.transition,'acquire_ready');assert.equal(report.counts.dropped_attrs,0);
 }finally{f.ui.dispose();}
});
test('actual main UI draw span receives lightweight correlation fields without an extra per-frame event',()=>{
 const f=fixture('?unone_profile=1');try{
  // As frames.mjs draws the UI.
  const compose=span=>{f.ui.draw({world:{frame:8,ui:tree}});f.profile.set(span,()=>f.ui.assetDiagnostics());f.profile.mark(span,'ui_draw');};
  assert.match(fs.readFileSync(new URL('../player/frames.mjs',import.meta.url),'utf8'),/profile\.set\(span,\(\)=>ui\.tree\.assetDiagnostics\(\)\);profile\.mark\(span,'ui_draw'\);/);
  f.profile.draw({world:{frame:8}},false,compose);const report=f.profile.profiler.report(),draw=report.events.find(e=>e.kind==='draw');
  assert.equal(draw.attrs.ui_composition,1);assert.equal(draw.attrs.ui_loading_count,0);assert.equal(report.events.filter(e=>e.kind==='ui_asset').length,1);assert.equal(report.counts.dropped_attrs,0);
  createPlayerProfile().draw({world:{frame:8}},false,span=>createPlayerProfile().set(span,()=>{throw Error('OFF_MUST_NOT_QUERY_DIAGNOSTICS');}));
 }finally{f.ui.dispose();}
});

for(const producerPath of ['../../scripts/web-export-host.mjs','../../crates/unone-cli/src/export/templates.rs'])test(`actual UI-disabled producer ${producerPath} supports production profile-on without asset observation`,async()=>{
 const producer=fs.readFileSync(new URL(producerPath,import.meta.url),'utf8'),line=producer.split(/\r?\n/).find(value=>value.includes('const disabledUiCompleted')&&value.includes('const createCanvasUi'));
 assert(line,'Actual producer UI-off replacement exists');const begin=line.indexOf('const disabledUiCompleted'),end=line.lastIndexOf('"'),stub=line.slice(begin,end);
 const {profile,ui}=fixture('?unone_profile=1',new Function(stub+';return createCanvasUi();')());
 assert(profile.profiler);assert.equal(ui.assetDiagnostics(),null);assert.equal(ui.draw().status,'completed');await ui.ready();assert.equal(ui.pointer(),false);assert.equal(ui.hitTest(),null);assert.deepEqual(ui.report().assets,[]);
 for(const call of ['setFont','setDeferredFonts','invalidatePresenter','dispose'])ui[call]();
 assert.equal(profile.profiler.report().events.length,0);assert.equal(profile.profiler.report().counts.dropped_attrs,0);
});

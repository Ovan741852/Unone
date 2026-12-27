import test from 'node:test';import assert from 'node:assert/strict';
import {runInNewContext} from 'node:vm';
import {proposal,adopt,advice,reusable,observeFirst} from './first-pictures.mjs';
import {buildReport,couldStayCompressed,draftScenes,summary,watchScenes} from './play-report.mjs';
import {resolveScenes} from './scene-bundles.mjs';
const MB=1<<20;
test('the report separates what needs a decision from what does not',()=>{
 const row=(id,size,drawn,extra={})=>({id,bytes:size*size*4,width:size,height:size,drawn_width:drawn,drawn_height:drawn,larger_by:size/drawn,through_shader:false,...extra});
 const fit={images:[row('big',1024,256),row('fits',512,500),row('shader',1024,64,{through_shader:true}),{id:'held',bytes:9e6,width:null,larger_by:null}]};
 const report=buildReport({uses:['big','fits','other'],fit,ratio:1,screen:[1280,720]},new Map([['big',10],['fits',20],['later',30]]));
 assert.deepEqual(report.larger_than_drawn.map(r=>[r.id,r.larger_by,r.wasted_bytes]),[['big',4,3932160]]);
 assert.deepEqual([report.used,report.not_seen],[{pictures:2,file_bytes:30},{pictures:1,file_bytes:30,ids:['later']}]);
 assert.match(summary(report),/big {2}1024x1024, drawn 256x256/);assert.match(summary(report),/may only mean/);
});
test('drawn pictures that would shrink on the GPU are suggested, compressed and small ones are not',()=>{
 const row=(id,width,height)=>({id,width,height}),images=[row('map',1024,1024),row('odd',1022,601),row('icon',64,64),row('done',2048,2048),{id:'held',width:null}];
 assert.deepEqual(couldStayCompressed(images,new Set(['done'])),[{id:'map',pixels:[1024,1024],gpu_bytes:4194304,saved_bytes:3145728},
  {id:'odd',pixels:[1022,601],gpu_bytes:2456888,saved_bytes:1842666,resize_to:[1024,604]}]);
 const report=buildReport({uses:['map'],fit:{images:images.map(r=>({...r,larger_by:1}))},ratio:1,screen:[1,1]},new Map([['map',1]]),null,new Set(['done']));
 assert.match(summary(report),/2 drawn pictures take 6\.3 MB on the GPU.*4\.8 MB less/);assert.match(summary(report),/pad it to 1024x604/);
});
const play=(...parts)=>parts.flatMap(([seconds,sample])=>Array.from({length:seconds},()=>({held:[],warm:[],...sample}))).map((s,at)=>({at,...s}));
test('a play tells what a scene holds for nothing, draws without holding, and where players go next',()=>{
 const bytes=new Map([['texture://hud',MB],['texture://map',20*MB],['texture://boss',9*MB],['texture://late',2*MB],['texture://pick',MB]]);
 const declaration={start:'home',loose:['texture://pick'],bundles:{ui:['texture://hud'],land:['texture://map','texture://boss'],words:['data://words']},
  scenes:{home:{bundles:['ui']},shop:{bundles:['words','ui']},road:{bundles:['ui','land'],next:['home']}}};
 const home={held:['ui'],warm:['ui'],drawn:['texture://hud']},road={held:['land','ui'],warm:['ui','land'],drawn:['texture://hud','texture://map','texture://pick']};
 const mixed={...road,drawn:['texture://hud','texture://map','texture://home-only']};
 const samples=play([5,home],[1,mixed],[8,road],[3,{...road,drawn:[...road.drawn,'texture://late']}],[4,home],[6,road]);
 const {scenes,advice}=watchScenes(samples,declaration,['ui','land'],bytes);
 assert.deepEqual(scenes.map(s=>[s.names,s.seconds,s.visits,s.held_bytes/MB]),[[['home','shop'],9,2,1],[['road'],18,2,30]]);
 assert.deepEqual(advice.map(a=>[a.kind,a.scenes[0],a.pictures??a.next]),[['drawn_not_held','road',['texture://late']],['likely_next','home',['road']],['held_not_drawn','road',['texture://boss']]]);
 assert.match(advice[1].text,/2 of 2 times/);
 // What a game holds on top of the scene's own bundles is held too.
 const extra=samples.map(s=>s.held.length>1?{...s,held:[...s.held,'extra']}:s),more={...declaration,bundles:{...declaration.bundles,extra:['texture://late']}};
 assert(!watchScenes(extra,more,['ui','land','extra'],bytes).advice.some(a=>a.kind==='drawn_not_held'));
 // Loaded ahead already, by "next" or by the game itself: no advice.
 // A picture that the game is fetching behind the scene is late on purpose.
 const behind=play([4,home],[12,{...road,warm:['ui','land','next'],drawn:[...road.drawn,'texture://late']}]);
 assert(!watchScenes(behind,{...declaration,bundles:{...declaration.bundles,next:['texture://late']}},['ui','land','next'],bytes).advice.some(a=>a.kind==='drawn_not_held'));
 const warmed=play([5,{...home,warm:['ui','land']}],[9,road],[4,{...home,warm:['ui','land']}],[6,road]);
 assert(!watchScenes(warmed,declaration,['ui','land'],bytes).advice.some(a=>a.kind==='likely_next'));
 const text=summary(buildReport({uses:['texture://hud'],fit:{images:[]},ratio:1,screen:[1,1],samples,groups:['ui','land'],bytes},new Map([['texture://hud',5]]),declaration));
 assert.match(text,/home, shop: 9 s, 2 visits/);assert.match(text,/road drew 1 picture /);
});
test('half an hour in three worlds falls into those three, whatever the pages in each look like',()=>{
 let seed=3,world=0,page=0;const dice=n=>Math.floor((seed=(seed*16807)%2147483647)/2147483647*n);
 const bytes=new Map(Array.from({length:400},(_,i)=>['p'+i,dice(2*MB)])),pages=Array.from({length:90},(_,i)=>Array.from({length:40},()=>'p'+(Math.floor(i/30)*130+dice(140))));
 const samples=Array.from({length:1800},(_,at)=>{if(at%300===299)world=(world+1)%3;if(!dice(5))page=dice(30);return {at,held:[],warm:[],drawn:pages[world*30+page]};});
 const began=performance.now(),draft=draftScenes(samples,bytes);
 assert.equal(draft.parts.length,3);assert.equal(draft.changes,6);assert(draft.heaviest_bytes<draft.whole_bytes*.4);
 assert(performance.now()-began<20000);
});
test('a play without scenes becomes a draft the exporter accepts; a small or even game stays whole',()=>{
 const size={ui:[256,256],town:[4096,2048],town2:[4096,1024],sky:[2048,4096],foe:[4096,2048],rare:[8,8]},ids=Object.keys(size);
 const bytes=new Map(ids.map(id=>[id,size[id][0]*size[id][1]*4]));
 const town={drawn:['ui','town']},shop={drawn:['ui','town','town2']},fight={drawn:['ui','sky','foe']},change={drawn:['ui','town','sky','foe']};
 const samples=play([20,town],[10,shop],[5,town],[1,change],[40,fight],[1,change],[15,town],[30,fight]);
 const draft=draftScenes(samples,bytes);
 assert.deepEqual(draft.declaration,{version:1,start:'part-1',bundles:{'part-2':['foe','sky'],'part-1':['town','town2'],shared:['ui']},
  scenes:{'part-1':{bundles:['part-1','shared'],next:['part-2']},'part-2':{bundles:['part-2','shared'],next:['part-1']}}});
 assert.deepEqual(draft.parts.map(p=>[p.name,p.pictures,p.seen_at]),[['part-1',3,[[0,34],[77,91]]],['part-2',3,[[36,75],[92,121]]]]);
 assert.equal(draft.changes,3);
 const assets=ids.map(id=>({kind:'texture2d',id,source:id})),files=Object.fromEntries(ids.map(id=>[id,{id,bytes:1}]));
 const png=([w,h])=>{const b=Buffer.alloc(33);b.set([137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82]);b.writeUInt32BE(w,16);b.writeUInt32BE(h,20);b[24]=8;b[25]=6;return b;};
 const {advice}=resolveScenes(draft.declaration,{assets},files,f=>png(size[f.id]));
 assert.deepEqual(advice.map(a=>[a.kind,a.pictures.length]),[['heaviest_scene',3],['in_no_scene',1]]);
 assert.equal(draftScenes(play([20,{drawn:['ui']}],[20,{drawn:['rare']}]),bytes),null);
 assert.equal(draftScenes(play([20,shop]),bytes),null);assert.equal(draftScenes(play([3,{drawn:[]}]),bytes),null);
 const report=buildReport({uses:['ui'],fit:{images:[]},ratio:1,screen:[1,1],samples,bytes},new Map([['ui',5]]));
 assert.match(summary(report),/would fit 2 scenes/);
 assert.match(summary(buildReport({uses:['ui'],fit:{images:[]},ratio:1,screen:[1,1],samples:play([20,shop]),bytes},new Map([['ui',5]]))),/One scene is enough/);
});

test('two screens must agree on waiting or on seeing UI, in first-use order within each group',()=>{
 const ui=(id,drawn_in=['ui'],drawn_width=8,drawn_height=8)=>({id,drawn_in,drawn_width,drawn_height});
 const images=[ui('ship',['world']),ui('zero',['ui'],0),ui('flat',['ui'],4,0),ui('button'),ui('title',['world','ui'])];
 const screen=(waited,later,images)=>({waited,uses:[...waited,...later],images});
 const screens=[
  screen(['b','a','p','p'],['ship','title','zero','button','flat','portrait','held'],[...images,ui('portrait'),ui('portrait')]),
  screen(['a','q','b'],['button','title','p','gone'],[...images,ui('p'),ui('gone')]),
  screen(['a','title'],['desktop','ship'],[ui('desktop'),ui('ship',['world'])])
 ];
 const pictures=new Set(screens.flatMap(r=>r.uses));pictures.delete('gone');
 assert.deepEqual(proposal(screens,pictures),{
  image_start:['b','a','title','button'],image_order:['p','portrait','q','desktop','ship','zero','flat','held'],
  required:['b','a','p','title','button','portrait']
 });
});
test('the page captures the wait before the next frame, even if a play reads much later',async()=>{
 let callback,timer,source;
 await observeFirst(async(method,params)=>{if(method==='Page.addScriptToEvaluateOnNewDocument')source=params.source;},'record');
 const uses=['waited'],window={playerBoot:10,unonePlayerAssets:{snapshot:()=>({uses:[...uses]})}};
 const row={id:'later',drawn_width:20,drawn_height:30,drawn_in:['ui'],through_shader:false};
 window.unonePlayerImageFit={start({every}){assert.equal(every,1);},report:()=>({images:[row]})};
 const dataset={playerMetrics:'{}'};
 runInNewContext(source,{window,document:{body:{dataset}},performance:{now:()=>110},MutationObserver:class{constructor(fn){callback=fn;}observe(){}disconnect(){}},
  setTimeout(fn,ms){timer=fn;assert.equal(ms,2000);}});
 callback();dataset.playerMetrics='{"first_presented_ms":100}';callback();
 uses.push('later');timer();uses.push('after');
 const seen=JSON.parse(JSON.stringify(window.__firstResult));
 assert.deepEqual(seen,{waited:['waited'],uses:['waited','later'],images:[{...row,regions:[]}]});
 const report=buildReport({...seen,uses,fit:{images:[]}},new Map(uses.map(id=>[id,1])));
 assert.deepEqual(report.first_screen,['waited']);assert.equal(report.used.pictures,3);
});
test('the sum must fall at least 5 percent and neither median can rise over 10 percent',()=>{
 const times=(opens_ms,whole_ms)=>({opens_ms,whole_ms}),before=times(1000,2000);
 assert(adopt(before,times(1100,1750)));assert(!adopt(before,times(1100,1751)));
 assert(!adopt(before,times(1101,1700)));assert(adopt(before,times(650,2200)));assert(!adopt(before,times(600,2201)));
 assert(!adopt(before,times(950,2000)));assert(adopt(before,times(950,1900)));
 assert(adopt(times(3951,8157),times(4291,4291)));assert(!adopt(times(3951,8157),times(4350,4350)));
 for(const bad of [0,-1,NaN,Infinity,undefined])assert(!adopt(before,times(bad,1000)));
});
test('only version 2 decisions with the same plan and sizes within 5 percent can be reused',()=>{
 const before={opens_ms:1000,whole_ms:2000};
 const plan={image_start:['a'],image_order:['b'],required:['a']},old={version:2,...plan,sizes:{a:1000},adopted:false,before,after:before};
 assert(!reusable({...old,version:1},plan,{a:1000}));assert(reusable(old,{...plan,required:['b']},{a:1000}));
 assert(reusable(old,plan,{a:1050}));assert(!reusable(old,plan,{a:949}));assert(!reusable(old,{...plan,image_start:['a','c']},{a:1000}));
 // What falls within the two seconds changes with the machine's load; so does the order of first use.
 assert(reusable(old,{...plan,image_order:['c']},{a:1000}));assert(reusable({...old,image_start:['c','a']},{...plan,image_start:['a','c']},{a:1000}));
 assert(!reusable(old,plan,{a:1000,b:1}));assert(!reusable({...old,adopted:true},plan,{a:1000}));
});
test('sheet advice uses the union of UI regions across screens and skips unknown uses',()=>{
 const row=(id,extra={})=>({id,regions:[[0,0,.2,1],[.25,1,.1,0]],drawn_in:['ui'],...extra});
 const images=[row('sheet'),row('small'),row('shader',{through_shader:true}),row('world',{drawn_in:['world','ui']}),row('third',{regions:[[0,0,1/3,1]]}),row('later'),row('wide')];
 const pictures=new Map(images.map(({id})=>[id,id==='small'?149999:150000]));
 const lines=advice([{waited:[...pictures.keys()].filter(id=>id!=='later'),uses:[...pictures.keys()],images},
  {waited:['wide','sheet'],uses:['wide','sheet'],images:[row('wide',{regions:[[.25,0,.5,1]]}),row('sheet')]}],pictures);
 assert.deepEqual(lines.map(({id,bytes,share})=>[id,bytes,share]),[['sheet',150000,.25]]);
 assert.match(lines[0].advice,/sheet/);
});

test('whole uses picture readiness on the player clock, even after earlier timings fall out of the ring',async()=>{
 let callback,sample,finish,source,recent=[];
 const uses=['first','next','world'],images=uses.map(id=>({id,drawn_width:20,drawn_height:20,drawn_in:[id==='next'?'ui':'world']}));
 const {required}=proposal([{waited:['first'],uses,images}],new Set(uses));
 await observeFirst(async(_,params)=>{if(params)source=params.source;},'measure',required);
 const window={playerBoot:20,unonePlayerAssets:{snapshot:()=>({uses:['first'],loading:{recent}})}};
 runInNewContext(source,{window,document:{body:{dataset:{playerMetrics:'{"first_presented_ms":150}'}}},
  MutationObserver:class{constructor(fn){callback=fn;}observe(){}disconnect(){}},
  setInterval(fn){sample=fn;return 1;},clearInterval(){},setTimeout(fn){finish=fn;}});
 recent=[{id:'first',state:'ready',completed_at_ms:100}];sample();recent=[];callback();
 assert.equal(window.__firstResult,undefined);
 recent=[{id:'next',state:'ready',completed_at_ms:410},{id:'world',state:'ready',completed_at_ms:520}];finish();
 assert.deepEqual({...window.__firstResult},{opens_ms:150,whole_ms:390});
});

#!/usr/bin/env node
// Play a Web export once and read what that says about its scenes and pictures.
//
//   node scripts/play-report.mjs --export <export dir> [--output <report.json>]
//
// Opens the game in a window. Play it as a player would and close the window. With player.scenes.json the report
// compares what each scene holds with what it drew, and where players go next. Without one it cuts the play into
// scenes and drafts that file (docs/scenes.md). It also lists pictures larger than they were drawn, pictures that
// could stay compressed on the GPU and pictures this play never used. How a game loads is the game's choice:
// these are suggestions and nothing in the project changes.
//
//   --play <module.mjs>  plays without a window: its default export gets {evaluate, tap, sleep, screen}.
import {readFile,writeFile,stat} from 'node:fs/promises';
import path from 'node:path';
import {pathToFileURL} from 'node:url';
import {parseArgs} from 'node:util';
import {observeFirst} from './first-pictures.mjs';
import {findBrowser,launchBrowser} from './measure-web-browser.mjs';
import {startServer} from './measure-web-export.mjs';

const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
const LARGER=2,WASTED=256*1024,MB=1<<20;
// A scene is judged once the play stayed this long in it. Suggestions below these sizes are not worth a line.
const STAY=10,IDLE=8*MB,PAGES=300;
// One change of scene a minute counts as much as this many bytes held: a curtain is a price too.
const CHANGE=15*MB;
// Nobody wants more curtains than this in a minute, or more scenes than this to look after.
const OFTEN=3,SCENES=8;
// Runs in the page once a second; the last answer before the window closes is the one that counts.
const READ=`(()=>{const fit=window.unonePlayerImageFit,assets=window.unonePlayerAssets;if(!fit||!assets)return null;
 if(!window.__firstWaited)return null;
 if(!window.__unonePlayReport){fit.start();window.__unonePlayReport=true;}
 try{const seen=assets.snapshot({includeTimings:true}),kept=seen.groups.filter(g=>g.state==='ready'||g.state==='loading');
 return JSON.stringify({waited:window.__firstWaited,uses:seen.uses,groups:seen.groups.map(g=>g.name),held:kept.filter(g=>g.mode==='load').map(g=>g.name),warm:kept.map(g=>g.name),fit:fit.report(),ratio:devicePixelRatio,screen:[innerWidth,innerHeight]});}catch{return null;}})()`;

const sum=(ids,bytes)=>{let total=0;for(const id of ids)total+=bytes.get(id)??0;return total;};
const mb=n=>(n/MB).toFixed(1)+' MB',few=(list,n)=>list.slice(0,n).join(', ')+(list.length>n?' and '+(list.length-n)+' more':'');
const many=n=>n+(n===1?' picture':' pictures');
const largest=(ids,bytes)=>[...ids].sort((a,b)=>(bytes.get(b)??0)-(bytes.get(a)??0));
const within=(a,b)=>[...a].every(id=>b.has(id));

/** Compares a play with player.scenes.json. `samples`: one a second, {at, held, warm, drawn}. `bytes`: what a picture takes once drawn. */
export function watchScenes(samples,{scenes,bundles,loose=[]},groups,bytes){
 // Scenes with the same bundles cannot be told apart from outside, and need the same advice.
 const kinds=new Map(),known=new Set(groups);
 for(const [name,scene] of Object.entries(scenes)){
  const holds=[...new Set(scene.bundles)].filter(id=>known.has(id)).sort(),key=JSON.stringify(holds);
  if(!kinds.has(key))kinds.set(key,{names:[],holds:new Set(holds),pictures:new Set(holds.flatMap(id=>bundles[id]).filter(id=>id.startsWith('texture://')||bytes.has(id))),next:new Set(),also:new Set(),kept:new Set(),coming:new Set(),drawn:new Map(),seconds:0,visits:0,exits:new Map()});
  const kind=kinds.get(key);kind.names.push(name);for(const to of scene.next??[])kind.next.add(to);
 }
 const open=held=>{const now=new Set(held);let best=null;for(const kind of kinds.values())if(within(kind.holds,now)&&(!best||kind.holds.size>best.holds.size))best=kind;return best;};
 let from=null,before=null;
 for(const sample of samples){
  const kind=open(sample.held);if(!kind)continue;
  kind.seconds++;
  for(const name of sample.held)if(!kind.also.has(name)){kind.also.add(name);for(const id of bundles[name]??[name])if(bytes.has(id))kind.kept.add(id);} // a game may hold more for one visit
  // What the game fetches ahead comes behind the scene on purpose: waiting for it would only open the scene later.
  for(const name of sample.warm)for(const id of bundles[name]??[])kind.coming.add(id);
  if(kind!==from){
   kind.visits++;
   if(from){const exit=from.exits.get(kind)??{times:0,warm:0};exit.times++;if(within(kind.holds,new Set(before.warm)))exit.warm++;from.exits.set(kind,exit);}
  }else for(const id of sample.drawn)kind.drawn.set(id,(kind.drawn.get(id)??0)+1); // the second of a change shows both sides
  from=kind;before=sample;
 }
 const label=kind=>few(kind.names,3),seen=[...kinds.values()].filter(kind=>kind.visits),free=new Set(loose),advice=[];
 for(const kind of seen){
  const idle=largest([...kind.pictures].filter(id=>!kind.drawn.has(id)),bytes),spare=sum(idle,bytes);
  if(kind.seconds>=STAY&&spare>=IDLE){
   const others=[...new Set(idle.flatMap(id=>seen.filter(o=>o!==kind&&o.drawn.has(id)).map(label)))];
   advice.push({kind:'held_not_drawn',scenes:kind.names,pictures:idle,memory_bytes:spare,
    text:`${label(kind)} kept ${many(idle.length)} (${mb(spare)}) that it did not draw in ${kind.seconds} s: ${few(idle,3)}.`+(others.length?` This play drew some of them in ${few(others,3)}.`:'')+' If it does not need them, move them to a bundle of the scene that does.'});
  }
  const strange=largest([...kind.drawn].filter(([id,times])=>times>1&&!kind.pictures.has(id)&&!kind.kept.has(id)&&!kind.coming.has(id)&&!free.has(id)).map(([id])=>id),bytes);
  if(strange.length)advice.push({kind:'drawn_not_held',scenes:kind.names,pictures:strange,memory_bytes:sum(strange,bytes),
   text:`${label(kind)} drew ${many(strange.length)} that neither it nor anything fetched ahead holds (${mb(sum(strange,bytes))}): ${few(strange,3)}. It opens without waiting for them. If a player sees them there, put them into one of its bundles; a picture hidden behind another one needs nothing.`});
  const all=[...kind.exits.values()].reduce((n,exit)=>n+exit.times,0);
  for(const [to,{times,warm}] of kind.exits)if(times>1&&times*2>all&&!warm&&!to.names.some(name=>kind.next.has(name)))
   advice.push({kind:'likely_next',scenes:kind.names,next:to.names,times,of:all,text:`From ${label(kind)} this play went on to ${label(to)} ${times} of ${all} times, and nothing had been loaded ahead. Name it in "next", or call scenes.prepare when the game knows.`});
 }
 const rank=['drawn_not_held','likely_next','held_not_drawn'];
 advice.sort((a,b)=>rank.indexOf(a.kind)-rank.indexOf(b.kind)||(b.memory_bytes??0)-(a.memory_bytes??0));
 return {scenes:seen.map(kind=>({names:kind.names,seconds:kind.seconds,visits:kind.visits,held_bytes:sum(new Set([...kind.pictures,...kind.kept]),bytes),drawn_bytes:sum(kind.drawn.keys(),bytes)})),advice};
}

// The seconds that show one page, and what each drew.
function pageSeconds(samples){
 const sets=samples.map(s=>new Set(s.drawn)),rows=[];
 for(const [i,ids] of sets.entries()){
  if(!ids.size)continue;
  // A second in which the page changed shows both pages. It is neither.
  const last=sets[i-1],next=sets[i+1];
  if(last&&next&&!within(ids,last)&&!within(ids,next)&&within(ids,new Set([...last,...next])))continue;
  rows.push({at:samples[i].at,ids});
 }
 return rows;
}

// Bytes of what b has and a has not.
function beyond(a,b,bytes){let n=0;for(const id of b)if(!a.has(id))n+=bytes.get(id)??0;return n;}

// Seconds that look alike are one page. `path` is the page of each second.
function groupPages(rows,bytes){
 // Allow more difference only when there are too many pages to compare.
 let pages,path;
 for(let near=MB;;near*=1.5){
  pages=[];path=[];
  for(const row of rows){
   let at=pages.findIndex(p=>beyond(p.look,row.ids,bytes)+beyond(row.ids,p.look,bytes)<=near);
   if(at<0){at=pages.length;pages.push({look:row.ids,ids:new Set(),at:[]});}
   for(const id of row.ids)pages[at].ids.add(id);
   pages[at].at.push(row.at);path.push(at);
  }
  if(pages.length<=PAGES)break;
 }
 for(const p of pages)p.bytes=sum(p.ids,bytes);
 return {pages,path};
}

// Which scene each page ends up in.
// Join two at a time, always the pair that leaves the least held (the heaviest scene and the average second) and
// the fewest changes. The best cut on the way from "every page alone" to "one scene" wins, among those worth having.
function joinPages(found,path,seconds,bytes){
 const pages=[...found],minutes=Math.max(1,seconds/60);
 const both=pages.map((p,i)=>pages.map((q,j)=>j>i?p.bytes+beyond(p.ids,q.ids,bytes):0)),turn=pages.map(()=>new Array(pages.length).fill(0)),live=new Set(pages.keys());
 const pair=(i,j)=>i<j?both[i][j]:both[j][i];
 let mean=0,changes=0,into=[...pages.keys()];
 for(const p of pages)mean+=p.bytes*p.at.length/seconds;
 for(let i=1;i<path.length;i++)if(path[i]!==path[i-1]){changes++;turn[path[i]][path[i-1]]++;turn[path[i-1]][path[i]]++;}
 const fits=cost=>(changes<=OFTEN*minutes&&live.size<=SCENES)||live.size===1?cost:Infinity;
 let best={into,cost:fits(Math.max(...pages.map(p=>p.bytes))+mean+CHANGE*changes/minutes)};
 while(live.size>1){
  const list=[...live],top=[...list].sort((a,b)=>pages[b].bytes-pages[a].bytes).slice(0,3);let pick=null;
  for(let x=0;x<list.length;x++)for(let y=x+1;y<list.length;y++){
   const i=list[x],j=list[y],p=pages[i],q=pages[j],joined=pair(i,j),rest=top.find(k=>k!==i&&k!==j);
   const average=mean+(joined*(p.at.length+q.at.length)-p.bytes*p.at.length-q.bytes*q.at.length)/seconds;
   const cost=Math.max(joined,rest===undefined?0:pages[rest].bytes)+average+CHANGE*(changes-turn[i][j])/minutes;
   if(!pick||cost<pick.cost)pick={cost,i,j,average};
  }
  const {i,j}=pick,p=pages[i],q=pages[j];
  mean=pick.average;changes-=turn[i][j];live.delete(j);
  pages[i]={ids:new Set([...p.ids,...q.ids]),at:[...p.at,...q.at],bytes:pair(i,j)};
  for(const k of live)if(k!==i){both[Math.min(i,k)][Math.max(i,k)]=pages[i].bytes+beyond(pages[i].ids,pages[k].ids,bytes);turn[i][k]=turn[k][i]+=turn[j][k];}
  into=into.map(k=>k===j?i:k);
  const cost=fits(pick.cost);if(cost<=best.cost)best={into,cost};
 }
 return best.into;
}

// The play cut that way: what each part drew and when, and every change from one to another.
function cutParts(into,path,rows,bytes){
 const byKey=new Map(),turns=[];let was=null;
 for(const [at,row] of rows.entries()){
  const key=into[path[at]];if(!byKey.has(key))byKey.set(key,{ids:new Set(),at:[]});
  const part=byKey.get(key);part.at.push(row.at);for(const id of row.ids)part.ids.add(id);
  if(was&&was!==part)turns.push([was,part]);was=part;
 }
 const parts=[...byKey.values()];for(const p of parts)p.bytes=sum(p.ids,bytes);
 return {parts,turns};
}

// player.scenes.json for those parts: a bundle for every set of parts that share pictures, and where each goes most.
function declareParts(list,turns){
 const names=new Map(list.map((p,i)=>[p,'part-'+(i+1)]));
 const bundles={},scenes={},where=new Map();
 for(const [p,me] of names)for(const id of p.ids)where.set(id,[...where.get(id)??[],me]);
 for(const [id,used] of [...where].sort())(bundles[used.length===list.length?'shared':used.join('+')]??=[]).push(id);
 for(const [p,me] of names){
  const exits=new Map();
  for(const [a,b] of turns)if(a===p)exits.set(names.get(b),(exits.get(names.get(b))??0)+1);
  const next=[...exits].sort((a,b)=>b[1]-a[1])[0]?.[0];
  scenes[me]={bundles:Object.keys(bundles).filter(key=>key==='shared'||key.split('+').includes(me)),...(next?{next:[next]}:{})};
 }
 return {names,declaration:{version:1,start:'part-1',bundles,scenes}};
}

/** Cuts a play into scenes that hold little and change seldom, from the pictures drawn each second. Null when one scene does as well. */
export function draftScenes(samples,bytes){
 const rows=pageSeconds(samples);
 if(!rows.length)return null;
 const {pages,path}=groupPages(rows,bytes),whole=sum(new Set(pages.flatMap(p=>[...p.ids])),bytes);
 const {parts,turns}=cutParts(joinPages(pages,path,rows.length,bytes),path,rows,bytes);
 const heaviest=Math.max(...parts.map(p=>p.bytes));
 if(parts.length<2||whole-heaviest<Math.max(16*MB,whole*.2))return null;
 const {names,declaration}=declareParts(parts,turns);
 const spans=at=>{const out=[];for(const t of at){const last=out.at(-1);if(last&&t-last[1]<=3)last[1]=t;else out.push([t,t]);}return out;};
 return {declaration,whole_bytes:whole,heaviest_bytes:heaviest,changes:turns.length,
  parts:parts.map(p=>({name:names.get(p),memory_bytes:p.bytes,pictures:p.ids.size,seconds:p.at.length,seen_at:spans(p.at)}))};
}
/** Drawn pictures that take 4 bytes per pixel on the GPU and would take 1 as KTX2 (docs/ktx2-textures.md), largest saving first. */
export function couldStayCompressed(images,compressed=new Set()){
 return images.filter(row=>row.width&&!compressed.has(row.id)&&row.width*row.height*3>=WASTED)
  .map(row=>({id:row.id,pixels:[row.width,row.height],gpu_bytes:row.width*row.height*4,saved_bytes:row.width*row.height*3,...(row.width%4||row.height%4?{resize_to:[row.width,row.height].map(n=>Math.ceil(n/4)*4)}:{})}))
  .sort((a,b)=>b.saved_bytes-a.saved_bytes);
}
export function buildReport({uses,waited=[],fit,ratio,screen,samples=[],groups=[],bytes=new Map()},pictures,declaration=null,compressed=new Set()){
 const wasted=row=>Math.round(row.bytes*(1-1/Math.max(1,row.width/row.drawn_width)/Math.max(1,row.height/row.drawn_height)));
 const known=uses.filter(id=>pictures.has(id)),used=new Set(known),never=[...pictures.keys()].filter(id=>!used.has(id));
 const watched=declaration?watchScenes(samples,declaration,groups,bytes):null,draft=declaration?null:draftScenes(samples,bytes);
 return {schema:'unone.play-report.v2',seconds:samples.length,screen,pixel_ratio:ratio,first_screen:waited.filter(id=>pictures.has(id)),
  used:{pictures:known.length,file_bytes:sum(known,pictures)},
  ...(watched?{scenes:watched.scenes,scene_advice:watched.advice}:{suggested_scenes:draft}),
  larger_than_drawn:fit.images.filter(row=>row.larger_by>=LARGER&&!row.through_shader&&wasted(row)>=WASTED)
   .map(row=>({id:row.id,pixels:[row.width,row.height],drawn:[row.drawn_width,row.drawn_height],larger_by:row.larger_by,wasted_bytes:wasted(row)}))
   .sort((a,b)=>b.wasted_bytes-a.wasted_bytes),
  could_stay_compressed:couldStayCompressed(fit.images,compressed),
  not_seen:{pictures:never.length,file_bytes:sum(never,pictures),ids:never}};
}
export function summary(report){
 const lines=[`This play took ${report.seconds} s and used ${many(report.used.pictures)} (${mb(report.used.file_bytes)} of files). The loading screen waited for ${report.first_screen.length} of them.`];
 if(report.scenes){
  lines.push('Scenes in this play:',...report.scenes.map(s=>`  ${few(s.names,3)}: ${s.seconds} s, ${s.visits} visits, holds ${mb(s.held_bytes)} of pictures, drew ${mb(s.drawn_bytes)}`));
  lines.push(...(report.scene_advice.length?['Suggestions for player.scenes.json. A play shows only what it reached:',...report.scene_advice.map(row=>'  '+row.text)]:['Nothing to suggest for player.scenes.json.']));
 }else if(report.suggested_scenes){
  const d=report.suggested_scenes;
  lines.push(`This play would fit ${d.parts.length} scenes. The heaviest would hold ${mb(d.heaviest_bytes)} of pictures; all of them together take ${mb(d.whole_bytes)}. It would change scene ${d.changes} times:`,
   ...d.parts.map(p=>`  ${p.name}: ${mb(p.memory_bytes)}, ${many(p.pictures)}, seen at ${few(p.seen_at.map(([a,b])=>a===b?a+' s':a+'-'+b+' s'),4)}`),
   'A draft of player.scenes.json is in the report as suggested_scenes.declaration. Give the parts names, and add the sounds and data each one needs: only pictures were counted.');
 }else lines.push('One scene is enough for the pictures this play drew. Cutting them up would free little.');
 if(report.larger_than_drawn.length){
  lines.push(`To decide: ${report.larger_than_drawn.length} pictures were at least ${LARGER} times larger than drawn on this ${report.screen.join('x')} screen at pixel ratio ${report.pixel_ratio}. Check the sharpest screen the game supports before resizing:`);
  for(const row of report.larger_than_drawn.slice(0,15))lines.push(`  ${row.id}  ${row.pixels.join('x')}, drawn ${row.drawn.join('x')}, ${mb(row.wasted_bytes)} for nothing`);
 }
 const heavy=report.could_stay_compressed;
 if(heavy.length){
  const total=key=>mb(heavy.reduce((n,row)=>n+row[key],0));
  lines.push(`To decide: ${heavy.length} drawn pictures take ${total('gpu_bytes')} on the GPU when all are loaded; as KTX2 they would take ${total('saved_bytes')} less. Convert them from their PNGs with game asset ktx2, and look at those it reports below 35 dB. The largest:`);
  for(const row of heavy.slice(0,15))lines.push(`  ${row.id}  ${row.pixels.join('x')}, ${mb(row.saved_bytes)} less${row.resize_to?`; first pad it to ${row.resize_to.join('x')}`:''}`);
 }
 if(report.not_seen.pictures)lines.push(`This play did not use ${many(report.not_seen.pictures)} (${mb(report.not_seen.file_bytes)}). That may only mean it did not reach them.`);
 return lines.join('\n');
}

async function compressedPictures(root){
 const {assets}=JSON.parse(await readFile(path.join(root,'content/assets.json'),'utf8'));
 return new Set(assets.filter(asset=>/\.ktx2$/i.test(asset.source??'')).map(asset=>asset.id));
}
async function pictureFiles(root){
 const {assets}=JSON.parse(await readFile(path.join(root,'content/assets.json'),'utf8')),files=new Map();
 for(const asset of assets)if(asset.kind==='texture2d')files.set(asset.id,(await stat(path.join(root,'content',asset.source))).size);
 return files;
}
async function play(root,{browser:executable,script,viewport}){
 const server=await startServer(root),browser=await launchBrowser(findBrowser(executable),{headed:!script,viewport});
 let last=null,closed=false,began=0,measured=0,frames=new Map();const samples=[],bytes=new Map();browser.cdp.ws.addEventListener('close',()=>{closed=true;});
 try{
  const {targetId}=await browser.cdp.send('Target.createTarget',{url:'about:blank'});
  const {sessionId}=await browser.cdp.send('Target.attachToTarget',{targetId,flatten:true});
  browser.cdp.on(message=>{if(message.method==='Target.detachedFromTarget'&&message.params.sessionId===sessionId)closed=true;});
  const send=(method,params)=>browser.cdp.send(method,params,sessionId);
  const evaluate=async expression=>(await send('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true})).result?.value;
  const read=async()=>{try{
   const text=await evaluate(READ);if(!text)return;
   last=JSON.parse(text);began||=Date.now();
   if(last.fit.measured_frames<measured)frames=new Map(); // the page was loaded again
   measured=last.fit.measured_frames;
   const now=new Map(last.fit.images.map(row=>[row.id,row.seen_frames??0]));
   for(const row of last.fit.images)if(row.bytes)bytes.set(row.id,row.bytes/(row.copies||1));else if(row.width&&!bytes.has(row.id))bytes.set(row.id,row.width*row.height*4);
   samples.push({at:Math.round((Date.now()-began)/1000),held:last.held,warm:last.warm,drawn:[...now].filter(([id,n])=>n>(frames.get(id)??0)).map(([id])=>id)});frames=now;
  }catch(error){if(!closed&&!/CDP_CLOSED|Session/.test(error.message))throw error;}};
  await observeFirst(send);
  if(script)await send('Emulation.setDeviceMetricsOverride',{width:viewport.width,height:viewport.height,deviceScaleFactor:1,mobile:false});
  await send('Page.navigate',{url:server.url});
  if(script){
   const tap=async(x,y)=>{for(const type of ['mouseMoved','mousePressed','mouseReleased']){await send('Input.dispatchMouseEvent',{type,x,y,button:type==='mouseMoved'?'none':'left',clickCount:1});await sleep(60);}};
   for(let i=0;i<120&&!last;i++){await sleep(500);await read();}
   if(!last)throw Error('PLAY_REPORT_NOT_READY: the game did not start within a minute');
   const watching=setInterval(read,1000);
   try{await (await import(pathToFileURL(path.resolve(script)).href)).default({evaluate,tap,sleep,screen:viewport});}finally{clearInterval(watching);}await read();
  }else while(!closed){await read();await sleep(1000);}
 }finally{if(!closed)await browser.close();await server.close();}
 if(!last)throw Error('PLAY_REPORT_NOTHING_SEEN: the window closed before the game was ready');
 return {...last,samples,bytes};
}
async function main(){
 const {values}=parseArgs({options:{export:{type:'string'},output:{type:'string'},browser:{type:'string'},play:{type:'string'},viewport:{type:'string',default:'1280x720'}}});
 if(!values.export)throw Error('Usage: node scripts/play-report.mjs --export <export dir> [--output <report.json>] [--play <module.mjs>] [--viewport 1280x720]');
 const [width,height]=values.viewport.split('x').map(Number),root=path.resolve(values.export),pictures=await pictureFiles(root);
 const declaration=JSON.parse(await readFile(path.join(root,'content/scenes.json'),'utf8').catch(error=>{if(error.code==='ENOENT')return 'null';throw error;}));
 if(!values.play)process.stderr.write('Play the game, then close its window.\n');
 const report=buildReport(await play(root,{browser:values.browser,script:values.play,viewport:{width,height}}),pictures,declaration,await compressedPictures(root));
 if(values.output)await writeFile(values.output,JSON.stringify(report,null,2)+'\n');
 console.log(summary(report));
}
if(process.argv[1]&&import.meta.url===pathToFileURL(path.resolve(process.argv[1])).href)main().catch(error=>{console.error(error.message);process.exitCode=1;});

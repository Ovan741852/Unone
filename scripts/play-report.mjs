#!/usr/bin/env node
// Play a Web export once and get a suggestion for how its pictures and sounds should load.
//
//   node scripts/play-report.mjs --export <export dir> --project <project dir> [--output <report.json>] [--adopt]
//
// Opens the game in a window. Play it as a player would and close the window. The report suggests groups
// (the pictures and sounds each part of the play first used), the order pictures are needed in, and what needs a
// judgement: pictures larger than they were drawn, pictures that could stay compressed on the GPU, and pictures no
// play has shown. How a game loads is the
// game's choice, so nothing is written unless --adopt says so.
//
//   --adopt              writes the order into player.presentation.json (`image_order`: the next Web export
//                        fetches ahead in it; playing again keeps what earlier plays reached), and the
//                        groups into player.image-assets.json when the project has none.
//   --play <module.mjs>  plays without a window: its default export gets {evaluate, tap, sleep, screen}.
import {readFile,writeFile,stat} from 'node:fs/promises';
import path from 'node:path';
import {pathToFileURL} from 'node:url';
import {parseArgs} from 'node:util';
import {observeFirst} from './first-pictures.mjs';
import {findBrowser,launchBrowser,startServer} from './measure-web-export.mjs';

const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
const LARGER=2,WASTED=256*1024,QUIET=2,PART=4;
// Runs in the page once a second; the last answer before the window closes is the one that counts.
const READ=`(()=>{const fit=window.unonePlayerImageFit,assets=window.unonePlayerAssets;if(!fit||!assets)return null;
 if(!window.__firstWaited)return null;
 if(!window.__unonePlayReport){fit.start();window.__unonePlayReport=true;}
 try{return JSON.stringify({waited:window.__firstWaited,uses:assets.snapshot({includeTimings:true}).uses,sounds:window.unonePlayerPerformance?.snapshot({includeMemory:true}).memory.owners.find(o=>o.id==='audio.decoded')?.played??[],fit:fit.report(),ratio:devicePixelRatio,screen:[innerWidth,innerHeight]});}catch{return null;}})()`;

/** This play's order first, then what only earlier plays reached. Pictures the project no longer has are left out. */
export function mergeOrder(uses,earlier,declared){
 return [...new Set([...uses,...earlier])].filter(id=>declared.has(id));
}
/** Parts of a play: pictures and sounds first used close together. A pause of two seconds starts a new part, unless too few follow it. */
export function suggestGroups(first,pictures,sounds=new Map()){
 const bursts=[];
 for(const [id,at] of first){
  if(!pictures.has(id)&&!sounds.has(id))continue;const last=bursts.at(-1);
  if(!last||at-last.until>=QUIET)bursts.push({from:at,until:at,ids:[id]});else{last.ids.push(id);last.until=at;}
 }
 const groups=[];
 for(const burst of bursts)if(groups.length&&burst.ids.length<PART)groups.at(-1).ids.push(...burst.ids);else groups.push({from:burst.from,ids:burst.ids});
 return groups.map(({from,ids},i)=>({name:i?'part-'+(i+1):'start',from_seconds:from,pictures:ids.filter(id=>pictures.has(id)).length,sounds:ids.filter(id=>sounds.has(id)).length,file_bytes:ids.reduce((sum,id)=>sum+(pictures.get(id)??sounds.get(id)),0),ids}));
}
/** Drawn pictures that take 4 bytes per pixel on the GPU and would take 1 as KTX2 (docs/ktx2-textures.md), largest saving first. */
export function couldStayCompressed(images,compressed=new Set()){
 return images.filter(row=>row.width&&!compressed.has(row.id)&&row.width*row.height*3>=WASTED)
  .map(row=>({id:row.id,pixels:[row.width,row.height],gpu_bytes:row.width*row.height*4,saved_bytes:row.width*row.height*3,...(row.width%4||row.height%4?{resize_to:[row.width,row.height].map(n=>Math.ceil(n/4)*4)}:{})}))
  .sort((a,b)=>b.saved_bytes-a.saved_bytes);
}
export function buildReport({uses,waited=[],fit,ratio,screen,first=new Map()},order,pictures,sounds=new Map(),compressed=new Set()){
 const wasted=row=>Math.round(row.bytes*(1-1/Math.max(1,row.width/row.drawn_width)/Math.max(1,row.height/row.drawn_height)));
 const size=ids=>ids.reduce((sum,id)=>sum+(pictures.get(id)??0),0);
 const known=uses.filter(id=>pictures.has(id)),inOrder=new Set(order),never=[...pictures.keys()].filter(id=>!inOrder.has(id));
 return {schema:'unone.play-report.v1',screen,pixel_ratio:ratio,image_start:waited.filter(id=>pictures.has(id)),
  used:{pictures:known.length,file_bytes:size(known)},order:order.length,suggested_groups:suggestGroups(first,pictures,sounds),
  larger_than_drawn:fit.images.filter(row=>row.larger_by>=LARGER&&!row.through_shader&&wasted(row)>=WASTED)
   .map(row=>({id:row.id,pixels:[row.width,row.height],drawn:[row.drawn_width,row.drawn_height],larger_by:row.larger_by,wasted_bytes:wasted(row)}))
   .sort((a,b)=>b.wasted_bytes-a.wasted_bytes),
  could_stay_compressed:couldStayCompressed(fit.images,compressed),
  not_seen:{pictures:never.length,file_bytes:size(never),ids:never}};
}
export function summary(report){
 const mb=n=>(n/1048576).toFixed(1)+' MB',lines=[`This play used ${report.used.pictures} pictures (${mb(report.used.file_bytes)} of files); with earlier plays the order names ${report.order}.`];
 if(report.image_start?.length)lines.push('Pictures the loading screen waited for (image_start): '+report.image_start.length);
 if(report.suggested_groups.length)lines.push('Suggested groups:',...report.suggested_groups.map(g=>`  ${g.name}: ${g.pictures} pictures and ${g.sounds} sounds, ${mb(g.file_bytes)}, first needed ${g.from_seconds} s in`));
 if(report.larger_than_drawn.length){
  lines.push(`To decide: ${report.larger_than_drawn.length} pictures were at least ${LARGER} times larger than drawn on this ${report.screen.join('x')} screen at pixel ratio ${report.pixel_ratio}. Check the sharpest screen the game supports before resizing:`);
  for(const row of report.larger_than_drawn.slice(0,15))lines.push(`  ${row.id}  ${row.pixels.join('x')}, drawn ${row.drawn.join('x')}, ${mb(row.wasted_bytes)} for nothing`);
 }
 const heavy=report.could_stay_compressed;
 if(heavy.length){
  const sum=key=>mb(heavy.reduce((total,row)=>total+row[key],0));
  lines.push(`To decide: ${heavy.length} drawn pictures take ${sum('gpu_bytes')} on the GPU when all are loaded; as KTX2 they would take ${sum('saved_bytes')} less. Convert them from their PNGs with game asset ktx2, and look at those it reports below 35 dB. The largest:`);
  for(const row of heavy.slice(0,15))lines.push(`  ${row.id}  ${row.pixels.join('x')}, ${mb(row.saved_bytes)} less${row.resize_to?`; first pad it to ${row.resize_to.join('x')}`:''}`);
 }
 if(report.not_seen.pictures)lines.push(`Not seen in any play: ${report.not_seen.pictures} pictures (${mb(report.not_seen.file_bytes)}). That may only mean no play reached them.`);
 return lines.join('\n');
}

async function compressedPictures(root){
 const {assets}=JSON.parse(await readFile(path.join(root,'content/assets.json'),'utf8'));
 return new Set(assets.filter(asset=>/\.ktx2$/i.test(asset.source??'')).map(asset=>asset.id));
}
async function readFiles(root,kind){
 const {assets}=JSON.parse(await readFile(path.join(root,'content/assets.json'),'utf8')),files=new Map();
 for(const asset of assets)if(asset.kind===kind)files.set(asset.id,(await stat(path.join(root,'content',asset.source))).size);
 return files;
}
async function play(root,{browser:executable,script,viewport}){
 const server=await startServer(root),browser=await launchBrowser(findBrowser(executable),{headed:!script,viewport});
 let last=null,closed=false;const first=new Map(),began=Date.now();browser.cdp.ws.addEventListener('close',()=>{closed=true;});
 try{
  const {targetId}=await browser.cdp.send('Target.createTarget',{url:'about:blank'});
  const {sessionId}=await browser.cdp.send('Target.attachToTarget',{targetId,flatten:true});
  browser.cdp.on(message=>{if(message.method==='Target.detachedFromTarget'&&message.params.sessionId===sessionId)closed=true;});
  const send=(method,params)=>browser.cdp.send(method,params,sessionId);
  const evaluate=async expression=>(await send('Runtime.evaluate',{expression,returnByValue:true,awaitPromise:true})).result?.value;
  const read=async()=>{try{const text=await evaluate(READ);if(text){last=JSON.parse(text);const at=Math.round((Date.now()-began)/1000);for(const id of [...last.uses,...last.sounds])if(!first.has(id))first.set(id,at);}}catch(error){if(!closed&&!/CDP_CLOSED|Session/.test(error.message))throw error;}};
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
 return {...last,first};
}
/** Writes what the creator chose to adopt; groups they already wrote stay theirs. */
async function adopt(project,presentation,order,groups,start){
 await writeFile(path.join(project,'player.presentation.json'),JSON.stringify({...presentation,image_order:order,...(presentation.image_start||!start.length?{}:{image_start:start})},null,2)+'\n');
 const plan={version:1,groups:Object.fromEntries(groups.map(g=>[g.name,g.ids])),startup:[]};
 try{await writeFile(path.join(project,'player.image-assets.json'),JSON.stringify(plan,null,2)+'\n',{flag:'wx'});return 'Written: image_order and player.image-assets.json. Ask for a group with api.assets.groups; its sounds now load then, or when they first play.';}
 catch(error){if(error.code!=='EEXIST')throw error;return 'Written: image_order. player.image-assets.json is already there and was left alone.';}
}
async function main(){
 const {values}=parseArgs({options:{export:{type:'string'},project:{type:'string'},output:{type:'string'},browser:{type:'string'},play:{type:'string'},viewport:{type:'string',default:'1280x720'},adopt:{type:'boolean'}}});
 if(!values.export||!values.project)throw Error('Usage: node scripts/play-report.mjs --export <export dir> --project <project dir> [--output <report.json>] [--play <module.mjs>] [--viewport 1280x720] [--adopt]');
 const file=path.join(values.project,'player.presentation.json');
 const presentation=JSON.parse(await readFile(file,'utf8').catch(error=>{if(error.code==='ENOENT')return '{}';throw error;}));
 const [width,height]=values.viewport.split('x').map(Number),root=path.resolve(values.export),pictures=await readFiles(root,'texture2d'),sounds=await readFiles(root,'audio');
 if(!values.play)process.stderr.write('Play the game, then close its window.\n');
 const seen=await play(root,{browser:values.browser,script:values.play,viewport:{width,height}});
 const order=mergeOrder(seen.uses,presentation.image_order??[],new Set(pictures.keys())),report=buildReport(seen,order,pictures,sounds,await compressedPictures(root));
 if(values.output)await writeFile(values.output,JSON.stringify(report,null,2)+'\n');
 console.log(summary(report));
 console.log(values.adopt?await adopt(values.project,presentation,order,report.suggested_groups,report.image_start):'Nothing was written; add --adopt to use this order and these groups.');
}
if(process.argv[1]&&import.meta.url===pathToFileURL(path.resolve(process.argv[1])).href)main().catch(error=>{console.error(error.message);process.exitCode=1;});

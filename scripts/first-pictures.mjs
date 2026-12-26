#!/usr/bin/env node
// The CLI supplies a scratch page and input.json. Only result.json comes back.
import {generateKeyPairSync,sign,X509Certificate} from 'node:crypto';
import {createSecureServer} from 'node:http2';
import {connect,createServer} from 'node:net';
import {gzipSync} from 'node:zlib';
import {readFile,writeFile} from 'node:fs/promises';
import path from 'node:path';
import {pathToFileURL} from 'node:url';
import {isDeepStrictEqual} from 'node:util';
import {COMPRESSIBLE,MIME,findBrowser,launchBrowser,startServer} from './measure-web-export.mjs';
import {imagePreloads} from './web-export-host.mjs';

const VERSION=2,active=new Set();
const screens=[[390,844],[844,390],[1366,768]],sleep=ms=>new Promise(done=>setTimeout(done,ms));
const unique=ids=>[...new Set(ids)];
export function proposal(records,pictures){
 const views=records.map(({waited,images})=>({
  waited:new Set(waited),seen:new Set(images.filter(row=>row.drawn_in.includes('ui')&&row.drawn_width>0&&row.drawn_height>0).map(row=>row.id))
 }));
 // Image-fit sorts by bytes. Keep the broker's first-use order within each group.
 const early=[],ui=[],single=[],rest=[],required=[];
 for(const id of unique(records.flatMap(r=>r.uses))){
  if(!pictures.has(id))continue;
  const waits=views.filter(s=>s.waited.has(id)).length,seen=views.filter(s=>s.seen.has(id)).length;
  (waits>=2?early:seen>=2?ui:waits||seen?single:rest).push(id);
  if(views[0].waited.has(id)||views[0].seen.has(id))required.push(id);
 }
 return {image_start:early.concat(ui),image_order:single.concat(rest),required};
}
export function adopt(before,after){
 const keys=['opens_ms','whole_ms'];
 return keys.every(k=>Number.isFinite(before[k])&&Number.isFinite(after[k])&&before[k]>0&&after[k]>0&&after[k]*100<=before[k]*110)
  &&(after.opens_ms+after.whole_ms)*100<=(before.opens_ms+before.whole_ms)*95;
}

// Union of source rectangles. Repeated draws, mirrored cells and overlaps count only once.
function area(rects){
 const xs=unique(rects.flatMap(([x,,right])=>[x,right])).sort((a,b)=>a-b);
 let sum=0;
 for(let i=1;i<xs.length;i++){
  let bottom=0;
  for(const [left,y,right,end] of rects){
   if(left>=xs[i]||right<=xs[i-1]||end<=bottom)continue;
   sum+=(xs[i]-xs[i-1])*(end-Math.max(y,bottom));bottom=end;
  }
 }
 return sum;
}
export function advice(records,pictures){
 const lines=[];
 for(const id of unique(records.flatMap(r=>r.waited))){
  const bytes=pictures.get(id);if(!(bytes>=150000))continue;
  const views=records.filter(r=>r.uses.includes(id)).map(r=>r.images.find(row=>row.id===id));
  if(views.some(row=>!row?.regions?.length||row.through_shader||row.drawn_in.some(where=>where!=='ui')))continue;
  const rects=views.flatMap(row=>row.regions).map(([x,y,u,v])=>[Math.min(x,u),Math.min(y,v),Math.max(x,u),Math.max(y,v)]);
  if(rects.some(r=>!r.every(n=>n>=0&&n<=1)))continue;
  const share=area(rects.sort((a,b)=>a[1]-b[1]));
  if(share>0&&share<1/3)lines.push({id,bytes,share,advice:'Put these parts on a sheet of their own to open the game sooner.'});
 }
 return lines;
}

// A short-lived P-256 certificate. Only the trial browser trusts the loopback server.
export function trialCertificate(){
 const {privateKey,publicKey}=generateKeyPairSync('ec',{namedCurve:'prime256v1'});
 const hex=s=>Buffer.from(s,'hex');
 function der(tag,...parts){
  const body=Buffer.concat(parts),n=body.length;
  return Buffer.concat([Buffer.from([tag,...(n<128?[n]:n<256?[129,n]:[130,n>>8,n&255])]),body]);
 }
 const seq=(...parts)=>der(0x30,...parts),host=Buffer.from('localhost');
 const name=seq(der(0x31,seq(hex('0603550403'),der(0x0c,host))));
 const algorithm=seq(hex('06082a8648ce3d040302')); // ecdsa-with-SHA256
 const now=Date.now(),time=offset=>der(0x17,Buffer.from(new Date(now+offset).toISOString().slice(2,19).replace(/\D/g,'')+'Z'));
 const san=seq(hex('0603551d11'),der(4,seq(der(0x82,host))));
 const tbs=seq(der(0xa0,hex('020102')),hex('020101'),algorithm,name,seq(time(-60000),time(3600000)),name,
  publicKey.export({type:'spki',format:'der'}),der(0xa3,seq(san)));
 const cert=seq(tbs,algorithm,der(3,hex('00'),sign('sha256',tbs,privateKey)));
 return {key:privateKey.export({type:'pkcs8',format:'pem'}),cert:new X509Certificate(cert).toString()};
}

// One clock per direction, shared by every socket. Pace encrypted bytes, including TLS and HTTP/2 control frames.
function slowLine(){
 const queue=[];let next=0,timer;
 function flush(){
  timer=null;
  while(queue.length){
   const {at,to,packet,sent}=queue[0],delay=at-performance.now();
   if(!to.destroyed&&delay>0){timer=setTimeout(flush,Math.ceil(delay));return;}
   queue.shift();
   if(!to.destroyed)to.write(packet);
   sent(packet.length);
  }
 }
 return (from,to)=>{
  let pending=0;
  const sent=n=>{pending-=n;if(pending<64000)from.resume();};
  from.on('data',bytes=>{
   pending+=bytes.length;
   if(pending>=128000)from.pause();
   next=Math.max(next,performance.now()+30);
   for(let i=0;i<bytes.length;i+=4000){
    const packet=bytes.subarray(i,i+4000);
    next+=packet.length/1000; // 8 Mbit/s
    queue.push({at:next,to,packet,sent});
   }
   if(!timer)flush();
  });
 };
}

const listen=server=>new Promise((resolve,reject)=>{
 server.once('error',reject);
 server.listen(0,'127.0.0.1',()=>resolve(server.address().port));
});
const drained=stream=>new Promise(resolve=>{
 const go=()=>{stream.off('drain',go);stream.off('close',go);resolve();};
 stream.on('drain',go);stream.on('close',go);
});
export async function trialServer(files,tls){
 const origin=createSecureServer({...tls,allowHTTP1:false});
 origin.on('stream',async(stream,headers)=>{
  stream.on('error',()=>{}); // A closing page can cancel the remaining downloads.
  let item;
  try{const name=decodeURIComponent(headers[':path'].split('?')[0].slice(1));item=files.get(name||'index.html');}catch{}
  if(!item){stream.respond({':status':404});stream.end();return;}
  const body=item.body??await readFile(item.file).catch(()=>null);
  if(stream.destroyed)return;
  if(!body){stream.respond({':status':500});stream.end();return;}
  stream.respond({...item.headers,'content-length':body.length});
  // In pieces, waiting for each to leave. With Edge at the other end, Node 24.22 on Windows crashed in respondWithFile
  // (0xc0000005) and, on a busy machine, stopped sending in the middle of a body of 2 MB given at once.
  for(let at=0;at<body.length&&!stream.destroyed;at+=16384)if(!stream.write(body.subarray(at,at+16384)))await drained(stream);
  stream.end();
 });
 const port=await listen(origin),up=slowLine(),down=slowLine(),sockets=new Set();
 const proxy=createServer(client=>{
  const server=connect(port,'127.0.0.1');
  sockets.add(client);
  for(const socket of [client,server]){
   socket.setNoDelay();
   socket.on('error',()=>socket.destroy());
   socket.on('close',()=>{sockets.delete(client);client.destroy();server.destroy();});
  }
  up(client,server);down(server,client);
 });
 try{
  const front=await listen(proxy);
  return {url:'https://localhost:'+front+'/',close(){
   for(const socket of sockets)socket.destroy();
   return Promise.all([proxy,origin].map(s=>new Promise(resolve=>s.close(resolve))));
  }};
 }catch(error){origin.close();throw error;}
}

// Compress once before either browser starts. Only the HTML and presentation can differ.
export async function trialFiles(root,names,overrides=new Map()){
 const files=new Map();
 for(const name of names){
  const file=path.join(root,name),ext=path.extname(name).toLowerCase();
  const headers={'content-type':MIME[ext]??'application/octet-stream','cache-control':'public, max-age=31536000, immutable'};
  if(COMPRESSIBLE.has(ext)||['.wgsl','.glsl','.luau','.xml','.csv'].includes(ext)){
   const body=gzipSync(overrides.get(name)??await readFile(file));
   files.set(name,{headers:{...headers,'content-encoding':'gzip','content-length':body.length},body});
  }else files.set(name,{headers,file});
 }
 return files;
}

// Installed before navigation. The player publishes first_presented_ms in the commit callback,
// before starting the scheduler. A MutationObserver sees it before the next frame can use more.
function watch(mode,required){
 const snapshot=()=>window.unonePlayerAssets.snapshot({includeTimings:true});
 const ready=new Map(),collect=state=>{
  for(const row of state.loading.recent)if(row.state==='ready'&&!ready.has(row.id))ready.set(row.id,row.completed_at_ms-window.playerBoot);
 };
 // The broker keeps the most recent 128 completions. Save the first readiness of each
 // picture while the startup screen is still up, too.
 const sampling=mode==='measure'?setInterval(()=>{
  const state=window.unonePlayerAssets?.snapshot({includeTimings:true});
  if(state?.loading)collect(state);
 },25):null;
 let fitting=false;
 const observer=new MutationObserver(()=>{
  const data=document.body?.dataset;if(!data)return;
  if(data.playerError){if(sampling)clearInterval(sampling);observer.disconnect();window.__firstError=data.playerError;return;}
  if(mode==='record'&&!fitting)try{window.unonePlayerImageFit.start({every:1});fitting=true;}catch{}
  const opens_ms=JSON.parse(data.playerMetrics??'{}').first_presented_ms;
  if(!Number.isFinite(opens_ms))return;
  observer.disconnect();
  const first=snapshot(),waited=first.uses;
  window.__firstWaited=waited;
  if(mode==='play')return;
  if(mode==='record'){
   setTimeout(()=>{
    const {uses}=snapshot();
    let images=[];
    if(fitting)images=window.unonePlayerImageFit.report().images.map(({id,through_shader,drawn_in,drawn_width,drawn_height})=>({
     id,through_shader,drawn_in,drawn_width,drawn_height,regions:[...window.__regions?.get(id)?.values()??[]]}));
    window.__firstResult={waited,uses,images};
   },Math.max(0,window.playerBoot+opens_ms+2000-performance.now()));
   return;
  }
  clearInterval(sampling);collect(first);
  function finish(){
   collect(snapshot());
   if(required.every(id=>ready.has(id))){
    window.__firstResult={opens_ms,whole_ms:Math.max(opens_ms,...required.map(id=>ready.get(id)))};
   }else setTimeout(finish,25);
  }
  finish();
 });
 observer.observe(document,{subtree:true,attributes:true,attributeFilter:['data-player-metrics','data-player-error']});
}
export async function observeFirst(send,mode='play',required=[]){
 await send('Page.enable');
 await send('Page.addScriptToEvaluateOnNewDocument',{source:'('+watch.toString()+')('+JSON.stringify(mode)+','+JSON.stringify(required)+')'});
}

// Extend image-fit.js only on the recording server. The production renderer stays byte identical,
// including when using a finished SDK. UI quads have exact source UVs. Mesh estimates do not.
function trackRegions(create){
 const regions=window.__regions=new Map();
 return (...args)=>{
  const fit=create(...args),draw=fit.ui;
  fit.ui=(texture,x,y,uv)=>{
   draw(texture,x,y,uv);
   const id=texture?.userData?.unoneAsset;
   if(!id||!fit.active)return;
   if(!regions.has(id))regions.set(id,new Map());
   regions.get(id).set(uv.join(','),uv);
  };
  return fit;
 };
}
export function recordingModule(source){
 return source+'\ncreateImageFit=('+trackRegions.toString()+')(createImageFit);\n';
}
async function prepare(browser,[width,height],required){
  const {cdp}=browser,{targetId}=await cdp.send('Target.createTarget',{url:'about:blank'});
  const {sessionId}=await cdp.send('Target.attachToTarget',{targetId,flatten:true});
  const send=(method,params,timeout)=>cdp.send(method,params,sessionId,timeout);
  await send('Emulation.setDeviceMetricsOverride',{width,height,deviceScaleFactor:1,mobile:false});
  await observeFirst(send,required?'measure':'record',required);
  return send;
}
async function trial(send,server){
  const began=performance.now();
  await send('Page.navigate',{url:server.url},60000);
  for(;;){
   const left=62000-(performance.now()-began);
   if(left<=0)throw Error('First screen timed out');
   const {result}=await send('Runtime.evaluate',{expression:'[window.__firstError,window.__firstResult,!!window.__firstWaited]',returnByValue:true},left);
   const [error,value,opened]=result.value??[];
   if(error)throw Error('Player failed: '+String(error).slice(0,180));
   if(value)return value;
   if(performance.now()-began>60000+(opened?2000:0))throw Error(opened?'First pictures did not finish loading':'Game did not open within one minute');
   await sleep(75);
  }
}
// Open the two pages together, after both browsers are ready. Close neither during its peer's trial.
async function batch(executable,servers,viewports,required){
 const browsers=[];
 try{
  const pages=await together(viewports.map(async ([width,height])=>{
   const browser=await launchBrowser(executable,{viewport:{width,height},firstPicturesTrial:!!required});
   browsers.push(browser);active.add(browser);
   return prepare(browser,[width,height],required);
  }));
  return await together(pages.map((send,i)=>trial(send,servers[i])));
 }finally{await Promise.all(browsers.map(b=>b.close().finally(()=>active.delete(b))));}
}
async function together(jobs){
 const results=await Promise.allSettled(jobs),failed=results.find(r=>r.status==='rejected');
 if(failed)throw failed.reason;
 return results.map(r=>r.value);
}
async function compare(root,names,executable,overrides,required){
 const servers=[];
 try{
  const tls=trialCertificate(),files=await trialFiles(root,names),changes=await trialFiles(root,overrides.keys(),overrides);
  for(const page of [files,new Map([...files,...changes])])servers.push(await trialServer(page,tls));
  const pairs=[];
  for(let i=0;i<3;i++)pairs.push(await batch(executable,servers,[screens[0],screens[0]],required));
  const median=(side,key)=>pairs.map(pair=>pair[side][key]).sort((a,b)=>a-b)[1];
  return [0,1].map(side=>({opens_ms:median(side,'opens_ms'),whole_ms:median(side,'whole_ms')}));
 }finally{await Promise.all(servers.map(s=>s.close()));}
}

// What falls within the two seconds, and in which order, depends on how busy the machine is. The proposal is the
// same while it names the same pictures for image_start.
export function reusable(old,plan,sizes){
 return old?.version===VERSION&&typeof old.adopted==='boolean'&&old.before&&old.after&&old.adopted===adopt(old.before,old.after)
  &&Array.isArray(old.image_start)&&isDeepStrictEqual(new Set(old.image_start),new Set(plan.image_start))&&['keep_bytes','backend','authored'].every(key=>isDeepStrictEqual(plan[key],old[key]))&&old.sizes&&Object.keys(old.sizes).length===Object.keys(sizes).length
  &&Object.entries(sizes).every(([file,n])=>Math.abs(n-old.sizes[file])<=old.sizes[file]*.05);
}
async function run(dir){
 const executable=findBrowser(),root=path.join(dir,'page'),read=name=>readFile(path.join(root,name),'utf8');
 const {previous,sizes,start,order}=JSON.parse(await readFile(path.join(dir,'input.json'),'utf8'));
 const {assets}=JSON.parse(await read('content/assets.json')),presentation=JSON.parse(await read('content/presentation.json'));
 const names=Object.keys(sizes);
 const pictures=new Map(assets.filter(a=>a.kind==='texture2d').map(a=>[a.id,sizes['content/'+a.source]]));
 const fit=Object.hasOwn(sizes,'web/shared/common.js')?'web/shared/common.js':'web/renderer/image-fit.js',source=await read(fit);
 const overrides=new Map([[fit,Buffer.from(recordingModule(source))]]);
 const server=await startServer(root,{overrides});
 let records;
 try{records=await batch(executable,screens.map(()=>server),screens);}finally{await server.close();}
 const tips=advice(records,pictures),lists=proposal(records,pictures);
 const {required}=lists;
 const plan={keep_bytes:presentation.image_keep_bytes??0,backend:presentation.runtime_backend,image_start:start?lists.image_start:[],image_order:order?lists.image_order:[],required,
  authored:{image_start:start?null:presentation.image_start??[],image_order:order?null:presentation.image_order??[]}};
 // A later level's art can change freely. Compare to the last measured sizes, never a rolling baseline.
 const relevant=new Set([...lists.image_start,...presentation.image_start??[],...presentation.image_order??[]]);
 const keep=new Set(assets.filter(a=>relevant.has(a.id)).map(a=>a.source));
 for(const asset of assets)if(asset.kind==='texture2d'&&!keep.has(asset.source))delete sizes['content/'+asset.source];
 const record={version:VERSION,...plan,sizes,adopted:false};
 if(!plan.image_start.length&&!plan.image_order.length)return {status:'no pictures to advance',record,advice:tips};
 if(plan.image_start.length>512||plan.image_order.length>16384)return {status:'proposal exceeds presentation limits',record,advice:tips};
 if(reusable(previous,plan,sizes))return {status:previous.adopted?'reused accepted lists':'reused rejection',record:previous,advice:tips};
 const tag='<script type="module" src="web/player/main.js">',html=await read('index.html');
 const candidate=new Map();
 if(plan.image_start.length){
  presentation.image_start=plan.image_start;
  candidate.set('index.html',Buffer.from(html.replace(tag,()=>imagePreloads(plan.image_start,assets)+tag)));
 }
 if(plan.image_order.length)presentation.image_order=plan.image_order;
 candidate.set('content/presentation.json',Buffer.from(JSON.stringify(presentation)));
 let before,after;
 try{[before,after]=await compare(root,names,executable,candidate,required);}catch(error){return {reason:'Slow-line trials skipped: '+error.message,advice:tips};}
 const adopted=adopt(before,after);
 return {status:adopted?'adopted':'rejected by slow-line trials',record:{...record,before,after,adopted},advice:tips};
}
if(process.argv[1]&&import.meta.url===pathToFileURL(path.resolve(process.argv[1])).href){
 const dir=process.argv[2],save=value=>writeFile(path.join(dir,'result.json'),JSON.stringify(value));
 const timer=setTimeout(async()=>{
  await Promise.allSettled([...active].map(b=>b.cdp.send('Browser.close',{},undefined,1500)));
  await save({reason:'First pictures reached the three-minute limit'});process.exit(1);
 },173000);
 try{await save(await run(dir));}catch(error){await save({reason:error.message==='CDP_CLOSED'?'Browser closed before the game opened (CDP_CLOSED)':error.message});}finally{clearTimeout(timer);}
}

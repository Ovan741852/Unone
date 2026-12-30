// The browser measure-web-export measures in: started here, attached to over DevTools, or found on an Android device
// through adb. A page of it loads the export, reads the player, and takes the scenario's input.
import {spawn} from 'node:child_process';
import {createServer as createNetServer} from 'node:net';
import {existsSync} from 'node:fs';
import {mkdtemp,readFile,rm} from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import {runProcess} from './measure-web-scenario.mjs';

const sleep=ms=>new Promise(resolve=>setTimeout(resolve,ms));
const finite=n=>typeof n==='number'&&Number.isFinite(n);

// The report names the measured page without its query, which may carry a session or a token.
export function pageWithoutQuery(url){const u=new URL(url);u.search='';u.hash='';return u.href;}

// ---------------------------------------------------------------- browser and DevTools protocol

class Cdp{
 constructor(ws){this.ws=ws;this.id=0;this.pending=new Map();this.listeners=new Set();
  ws.onmessage=event=>{const message=JSON.parse(event.data);
   if(message.id){const waiting=this.pending.get(message.id);if(!waiting)return;this.pending.delete(message.id);clearTimeout(waiting.timer);
    if(message.error)waiting.reject(Error(`${waiting.method}: ${message.error.message}`));else waiting.resolve(message.result);}
   else for(const listener of this.listeners)listener(message);};
  ws.onclose=()=>{for(const waiting of this.pending.values()){clearTimeout(waiting.timer);waiting.reject(Error('CDP_CLOSED'));}this.pending.clear();};
 }
 static async connect(url){const ws=new WebSocket(url);await new Promise((resolve,reject)=>{ws.onopen=resolve;ws.onerror=()=>reject(Error('CDP_CONNECT_FAILED'));});return new Cdp(ws);}
 send(method,params={},sessionId=undefined,timeoutMs=30000){
  const id=++this.id;
  return new Promise((resolve,reject)=>{const timer=setTimeout(()=>{this.pending.delete(id);reject(Error(`CDP_TIMEOUT: ${method}`));},timeoutMs);
   this.pending.set(id,{resolve,reject,method,timer});this.ws.send(JSON.stringify({id,method,params,...(sessionId?{sessionId}:{})}));});
 }
 on(listener){this.listeners.add(listener);return ()=>this.listeners.delete(listener);}
 close(){try{this.ws.close();}catch{}}
}

export function findBrowser(explicit){
 const candidates=[explicit,process.env.UNONE_BROWSER_PATH,
  'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe','C:/Program Files/Microsoft/Edge/Application/msedge.exe',
  'C:/Program Files/Google/Chrome/Application/chrome.exe','C:/Program Files (x86)/Google/Chrome/Application/chrome.exe',
  '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge','/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  '/usr/bin/microsoft-edge','/usr/bin/google-chrome','/usr/bin/chromium','/usr/bin/chromium-browser'].filter(Boolean);
 const found=candidates.find(candidate=>existsSync(candidate));
 if(!found)throw Error('MEASURE_BROWSER_MISSING: install Edge or Chrome, or pass --browser <path> (or UNONE_BROWSER_PATH)');
 return found;
}

// Flags that keep a headless tab treated as a foreground one, plus muted audio: a headless tab
// plays through the speakers with no window to find it by.
export function browserArgs({profileDir,headed,viewport,firstPicturesTrial=false}){
 return [...(headed?[]:['--headless=new']),...(!headed&&firstPicturesTrial?['--ignore-certificate-errors']:[]),'--mute-audio','--remote-debugging-port=0',`--user-data-dir=${profileDir}`,'--no-first-run','--no-default-browser-check',
  '--disable-background-timer-throttling','--disable-renderer-backgrounding','--disable-backgrounding-occluded-windows','--disable-component-update','--disable-sync',
  `--window-size=${viewport.width},${viewport.height}`,'about:blank'];
}

export async function launchBrowser(executable,options){
 const profileDir=await mkdtemp(path.join(os.tmpdir(),'unone-measure-'));
 const args=browserArgs({...options,profileDir});
 // On Windows msedge.exe can hand the profile to a browser process of its own and exit at once,
 // so the launcher's exit means nothing; the profile's DevToolsActivePort says the browser is up.
 const child=spawn(executable,args,{stdio:['ignore','ignore','ignore'],windowsHide:true});
 let exitCode=null;child.once('exit',code=>{exitCode=code;});
 const portFile=path.join(profileDir,'DevToolsActivePort');let endpoint=null;
 for(let i=0;i<150&&!endpoint;i++){
  try{const [port,wsPath]=(await readFile(portFile,'utf8')).split(/\r?\n/);if(port&&wsPath)endpoint=`ws://127.0.0.1:${port.trim()}${wsPath.trim()}`;}catch{}
  if(!endpoint){if(exitCode!==null&&exitCode!==0)break;await sleep(100);}
 }
 if(!endpoint){try{child.kill();}catch{}await rm(profileDir,{recursive:true,force:true}).catch(()=>{});throw Error(`MEASURE_BROWSER_NO_DEVTOOLS: ${executable} published no DevTools endpoint${exitCode?` (exit ${exitCode})`:' within 15 s'}`);}
 const cdp=await Cdp.connect(endpoint);let closed=false;const wasClosed=new Promise(resolve=>{const previous=cdp.ws.onclose;cdp.ws.onclose=event=>{closed=true;previous?.(event);resolve();};});
 const version=await cdp.send('Browser.getVersion');
 let browserPid=null;try{browserPid=(await cdp.send('SystemInfo.getProcessInfo')).processInfo.find(p=>p.type==='browser')?.id??null;}catch{}
 const gpu=await readGpu(cdp);
 async function close(){
  try{await cdp.send('Browser.close',{},undefined,5000);}catch{}
  let closeTimer=null;
  await Promise.race([wasClosed,new Promise(resolve=>{closeTimer=setTimeout(resolve,10000);})]);
  clearTimeout(closeTimer);
  if(!closed){cdp.close();if(browserPid)try{process.kill(browserPid);}catch{}}
  // The browser's helper processes release the profile a moment after it closes.
  for(let i=0;i<40;i++){try{await rm(profileDir,{recursive:true,force:true});break;}catch{await sleep(250);}}
 }
 return {cdp,version,gpu,args,close,attached:null,target:null,direct:false,leave:[]};
}

export async function readGpu(cdp){
 try{const info=await cdp.send('SystemInfo.getInfo',{},undefined,10000);return {devices:(info.gpu?.devices??[]).map(d=>({vendor_id:d.vendorId,device_id:d.deviceId,vendor:d.vendorString,device:d.deviceString,driver_vendor:d.driverVendor,driver_version:d.driverVersion})),feature_status:info.gpu?.featureStatus??null};}
 catch{return null;}
}

// ---------------------------------------------------------------- a browser that is already running (--attach)

const shortUrl=url=>{try{return pageWithoutQuery(url);}catch{return String(url??'').slice(0,200);}};
const rehost=(ws,http)=>{const url=new URL(ws);url.host=new URL(http).host;return url.href;};

/** /json/list rows as targets; an Android WebView row's description is JSON saying whether it is shown. */
export function listTargets(list){
 return (Array.isArray(list)?list:[]).map(row=>{let d=null;try{d=row.description?JSON.parse(row.description):null;}catch{}
  return {id:row.id,type:row.type,url:row.url??'',title:row.title??'',webSocketDebuggerUrl:row.webSocketDebuggerUrl??null,visible:typeof d?.visible==='boolean'?d.visible:null,
   size:finite(d?.width)&&finite(d?.height)?{width:d.width,height:d.height}:null};});
}

/**
 * The page to measure among an attached browser's targets: the one whose URL or title contains
 * `match`; without one, the only page, else the only visible page. Anything else fails and lists them.
 */
export function pickPageTarget(targets,match=null){
 const pages=(targets??[]).filter(t=>t.type==='page');
 const describe=list=>list.map(t=>`${shortUrl(t.url)}${t.title?` "${t.title}"`:''}${t.visible===true?' (visible)':t.visible===false?' (hidden)':''}`).join('; ')||'none';
 let found=pages,selectedBy='the only page';
 if(match){found=pages.filter(t=>String(t.url).includes(match)||String(t.title).includes(match));selectedBy='--attach-target';}
 else if(pages.length>1){const visible=pages.filter(t=>t.visible===true);if(visible.length===1){found=visible;selectedBy='the only visible page';}}
 if(found.length===1)return {...found[0],selected_by:selectedBy};
 if(!found.length)throw Error(`MEASURE_ATTACH_NO_PAGE: ${match?`no page's URL or title contains "${match}"`:'the attached browser shows no page'} (pages: ${describe(pages)}); open the app's WebView or a tab first`);
 throw Error(`MEASURE_ATTACH_AMBIGUOUS: ${found.length} pages${match?` contain "${match}"`:''} (${describe(found)}); pick one with --attach-target <text of its URL or title>`);
}

/**
 * Connect to a running browser's DevTools endpoint and choose the page to take over. The browser
 * WebSocket is used when the endpoint has one; otherwise the chosen page's own WebSocket. close()
 * leaves the page (each openPage registers how) and disconnects: the browser keeps running.
 */
export async function attachBrowser(attach,options,via=null){
 const getJson=async name=>{const response=await fetch(new URL(name,attach.http),{signal:AbortSignal.timeout(5000)});if(!response.ok)throw Error(`HTTP ${response.status}`);return response.json();};
 let info=null,list=null;
 try{info=await getJson('json/version');}catch(error){if(!attach.ws)throw Error(`MEASURE_ATTACH_UNREACHABLE: nothing answers ${attach.http}json/version (${error.message}); forward the DevTools socket first (adb forward tcp:PORT localabstract:webview_devtools_remote_<pid>) or use --adb-socket`);}
 try{list=listTargets(await getJson('json/list'));}catch{}
 const browserWs=attach.kind==='browser'?attach.ws:attach.kind===null&&typeof info?.webSocketDebuggerUrl==='string'?rehost(info.webSocketDebuggerUrl,attach.http):null;
 let cdp,target,direct=false;
 if(browserWs){
  cdp=await Cdp.connect(browserWs);
  try{const {targetInfos}=await cdp.send('Target.getTargets');const shown=new Map((list??[]).map(t=>[t.id,t]));
   target=pickPageTarget(targetInfos.map(t=>({id:t.targetId,type:t.type,url:t.url,title:t.title,visible:shown.get(t.targetId)?.visible??null,size:shown.get(t.targetId)?.size??null})),options.attachTarget);}
  catch(error){cdp.close();throw error;}
 }else{
  if(attach.kind==='page')target={...((list??[]).find(t=>t.id===attach.targetId)??{id:attach.targetId,type:'page',url:'',title:'',visible:null,size:null}),webSocketDebuggerUrl:attach.ws,selected_by:'--attach page WebSocket'};
  else{if(!list)throw Error(`MEASURE_ATTACH_UNREACHABLE: ${attach.http}json/list lists no targets`);target=pickPageTarget(list,options.attachTarget);}
  // DevTools hands a page's WebSocket to one client at a time.
  if(!target.webSocketDebuggerUrl)throw Error(`MEASURE_ATTACH_BUSY: ${shortUrl(target.url)} has no free DevTools WebSocket (another client, e.g. chrome://inspect, holds it); close that client`);
  cdp=await Cdp.connect(attach.kind==='page'?attach.ws:rehost(target.webSocketDebuggerUrl,attach.http));direct=true;
 }
 let version=null;
 try{const v=await cdp.send('Browser.getVersion',{},undefined,5000);version={product:v.product,userAgent:v.userAgent,jsVersion:v.jsVersion,protocolVersion:v.protocolVersion};}
 catch{version={product:info?.Browser??null,userAgent:info?.['User-Agent']??null,jsVersion:info?.['V8-Version']??null,protocolVersion:info?.['Protocol-Version']??null};}
 const gpu=await readGpu(cdp),leave=[];
 async function close(){for(const step of leave.splice(0).reverse())try{await step();}catch{}cdp.close();}
 return {cdp,version,gpu,args:null,close,leave,direct,target,
  attached:{endpoint:attach.http,connection:direct?'the page\'s own WebSocket':'the browser WebSocket',android_package:info?.['Android-Package']??null,via,
   page_at_attach:{url:shortUrl(target.url),title:target.title||null,visible:target.visible??null,size:target.size??null,selected_by:target.selected_by}}};
}

// ---------------------------------------------------------------- Android over adb (--adb-socket)

/** adb: --adb, UNONE_ADB_PATH, an Android SDK's platform-tools, else whatever `adb` is on PATH. */
export function findAdb(explicit,{env=process.env,exists=existsSync,platform=process.platform,home=os.homedir()}={}){
 if(explicit){if(!exists(explicit))throw Error(`MEASURE_ADB_MISSING: ${explicit} does not exist`);return explicit;}
 const exe=platform==='win32'?'adb.exe':'adb';
 const candidates=[env.UNONE_ADB_PATH,...[env.ANDROID_HOME,env.ANDROID_SDK_ROOT,env.LOCALAPPDATA&&path.join(env.LOCALAPPDATA,'Android','Sdk'),path.join(home,'Library','Android','sdk'),path.join(home,'Android','Sdk')].filter(Boolean).map(sdk=>path.join(sdk,'platform-tools',exe))];
 return candidates.filter(Boolean).find(candidate=>exists(candidate))??'adb';
}

/** Listening DevTools sockets from the device's /proc/net/unix: @webview_devtools_remote_<pid>, @chrome_devtools_remote, ... */
export function parseDevtoolsSockets(text){
 const found=new Map();
 for(const line of String(text).split(/\r?\n/)){
  const socket=/\s@([\w.\-]*devtools_remote[\w.\-]*)\s*$/.exec(line)?.[1];if(!socket||found.has(socket))continue;
  const pid=/_devtools_remote_(\d+)$/.exec(socket)?.[1];
  found.set(socket,{socket,kind:socket.startsWith('webview_devtools_remote')?'webview':socket.startsWith('chrome_devtools_remote')?'chrome':'other',pid:pid?Number(pid):null});
 }
 return [...found.values()];
}

/** The socket --adb-socket names: auto (the only one), package:<name> (that app's WebView) or a socket name. */
export function chooseSocket(sockets,want,{pids=null,packageOf=new Map()}={}){
 const describe=()=>sockets.map(s=>s.socket+(s.pid&&packageOf.get(s.pid)?` (${packageOf.get(s.pid)})`:'')).join(', ')||'none';
 const pkg=want.startsWith('package:')?want.slice(8):null;
 const found=want==='auto'?sockets:pkg?sockets.filter(s=>s.pid!==null&&(pids??[]).includes(s.pid)):sockets.filter(s=>s.socket===want);
 if(found.length===1)return found[0];
 if(!found.length){
  const why=want==='auto'?'no app on the device has a DevTools socket open':pkg?(pids?.length?`${pkg} is running but has no WebView DevTools socket: its WebView debugging is off (the app calls WebView.setWebContentsDebuggingEnabled(true) only in a debug or test build) or it has not created a WebView yet`:`${pkg} is not running`):`there is no socket named ${want}`;
  throw Error(`MEASURE_ADB_NO_SOCKET: ${why} (sockets: ${describe()}); open the page in the app first`);
 }
 throw Error(`MEASURE_ADB_AMBIGUOUS: ${found.length} DevTools sockets (${describe()}); pick one with --adb-socket <socket> or --adb-socket package:<name>`);
}

/** `adb shell getprop` output as an object. */
export function parseGetprop(text){
 const out={};for(const match of String(text).matchAll(/^\[([^\]]+)\]: \[([^\]]*)\]\s*$/gm))out[match[1]]=match[2];return out;
}

/** The current WebView provider from `adb shell dumpsys webviewupdate`, or null. */
export function parseWebViewProvider(text){
 const match=/Current WebView package \(name, version\): \(([^,()]+), ([^()]+)\)/.exec(String(text));
 return match?{package:match[1].trim(),version:match[2].trim()}:null;
}

const DEVICE_PROPS=Object.freeze({manufacturer:'ro.product.manufacturer',brand:'ro.product.brand',model:'ro.product.model',device:'ro.product.device',android_release:'ro.build.version.release',
 sdk:'ro.build.version.sdk',build_type:'ro.build.type',abi:'ro.product.cpu.abi',abi_list:'ro.product.cpu.abilist',hardware:'ro.hardware',characteristics:'ro.build.characteristics'});

/**
 * What the device says it is: a few build properties (no serial or identifiers) and every property an
 * emulator is known to set. An emulator can report a phone's maker and model (BlueStacks does), so
 * emulator is true only when such a property is present and null otherwise, never false.
 */
export function deviceInfo(props){
 const out={};for(const [name,key] of Object.entries(DEVICE_PROPS))out[name]=props[key]||null;
 // BlueStacks 16 reports samsung SM-S942B with ro.hardware qcom, but runs init.svc.bstsvcmgrtest,
 // init.svc.vendor.RTVboxGuestService and ro.hardware.egl=emulation.
 const markers=Object.entries(props).filter(([key,value])=>/qemu|bluestacks|vbox|genymotion|ldplayer|(^|[._])(bst|nox|memu)/i.test(key)&&value!==''&&value!=='0'
  ||(key==='ro.hardware'||key==='ro.boot.hardware'||key==='ro.product.board')&&/^(ranchu|goldfish|vbox86|cutf_cvm)$/i.test(value)
  ||key==='ro.hardware.egl'&&value==='emulation')
  .map(([key,value])=>({key,value:/(^|[._])(id|serial|imei|mac|guid|uuid)([._]|$)/i.test(key)?'(identifier not recorded)':value.slice(0,64)}));
 return {...out,emulator:markers.length?true:null,emulator_markers:markers.slice(0,32)};
}

async function freeLocalPort(){
 const server=createNetServer();await new Promise((resolve,reject)=>{server.once('error',reject);server.listen(0,'127.0.0.1',resolve);});
 const {port}=server.address();await new Promise(resolve=>server.close(resolve));return port;
}

/**
 * Find the DevTools socket on an Android device, forward it to a free local port, let the device reach
 * this tool's server through adb reverse, and read what the device is. close() removes both forwards.
 */
export async function adbConnect(options,{serverPort=null,run=runProcess,freePort=freeLocalPort}={}){
 const adb=findAdb(options.adb);
 const call=async(args,timeoutMs=15000)=>{
  try{return await run(adb,[...(options.adbSerial?['-s',options.adbSerial]:[]),...args],{timeoutMs});}
  catch(error){if(error.code==='ENOENT')throw Error(`MEASURE_ADB_MISSING: ${adb} not found; install Android platform-tools or pass --adb <path to adb> (BlueStacks ships HD-Adb.exe in its install folder)`);
   throw Error(`MEASURE_ADB_FAILED: adb ${args.join(' ')}: ${String(error.message??error).trim()}`);}
 };
 const state=(await call(['get-state'])).trim();
 if(state!=='device')throw Error(`MEASURE_ADB_NO_DEVICE: adb get-state says "${state}"; connect and authorize the device (adb devices), or pass --adb-serial`);
 const sockets=parseDevtoolsSockets(await call(['shell','cat','/proc/net/unix']));
 const packageOf=new Map();
 for(const s of sockets)if(s.pid)try{packageOf.set(s.pid,(await call(['shell','cat',`/proc/${s.pid}/cmdline`])).split('\0')[0].trim()||null);}catch{}
 let pids=null;
 if(options.adbSocket.startsWith('package:'))pids=(await call(['shell','pidof',options.adbSocket.slice(8)]).catch(()=>'')).trim().split(/\s+/).filter(Boolean).map(Number).filter(Number.isSafeInteger);
 const socket=chooseSocket(sockets,options.adbSocket,{pids,packageOf});
 const device=deviceInfo(parseGetprop(await call(['shell','getprop'])));
 try{device.webview_provider=parseWebViewProvider(await call(['shell','dumpsys','webviewupdate']));}catch{device.webview_provider=null;}
 const hostPort=await freePort(),removals=[];
 const undo=async()=>{for(const args of removals.splice(0).reverse())await call(args).catch(()=>{});};
 try{
  await call(['forward',`tcp:${hostPort}`,`localabstract:${socket.socket}`]);removals.push(['forward','--remove',`tcp:${hostPort}`]);
  if(serverPort){await call(['reverse',`tcp:${serverPort}`,`tcp:${serverPort}`]);removals.push(['reverse','--remove',`tcp:${serverPort}`]);}
 }catch(error){await undo();throw error;}
 return {endpoint:{http:`http://127.0.0.1:${hostPort}/`,ws:null,kind:null,targetId:null},device,
  via:{tool:'adb',adb:path.basename(adb),socket:socket.socket,socket_kind:socket.kind,package:socket.pid?packageOf.get(socket.pid)??null:null,
   forward:`this machine tcp:${hostPort} -> device localabstract:${socket.socket}`,reverse:serverPort?`device tcp:${serverPort} -> this machine tcp:${serverPort}`:null},
  close:undo};
}

// ---------------------------------------------------------------- the page and the player in it

// Instrumentation added to every document before its own scripts. Timing only: every wrapper
// returns what the original returns, and a 'split' instantiateStreaming does exactly the two steps
// instantiateStreaming is specified as (compileStreaming, then instantiate).
export const BUNDLE_RESOURCE_TIMING_ENTRIES=20000;

export function probeSource({wasmTiming='split',embedded=false,bundleTrace=false}={}){
 // A page that embeds the player (--url) is instrumented in every frame: which one runs the player
 // is only known once its document has parsed.
 return `(()=>{if((!${embedded===true}&&window.top!==window)||window.__unoneMeasure)return;
${bundleTrace?`performance.setResourceTimingBufferSize?.(${BUNDLE_RESOURCE_TIMING_ENTRIES});`:''}
const now=()=>performance.now(),split=${JSON.stringify(wasmTiming==='split')};
const probe={version:1,wasm:[],fonts:[],long_tasks:[],visibility:[{state:document.visibilityState,at_ms:now()}],focus:[],focused_at_start:document.hasFocus()};
Object.defineProperty(window,'__unoneMeasure',{value:probe});
const W=WebAssembly,o={instantiateStreaming:W.instantiateStreaming,instantiate:W.instantiate,compileStreaming:W.compileStreaming,compile:W.compile};
const row=(api,bytes=null)=>{const r={api,split:false,status:'pending',start_ms:now(),compiled_ms:null,end_ms:null,bytes};if(probe.wasm.length<32)probe.wasm.push(r);return r;};
const settle=(r,promise)=>promise.then(v=>{r.end_ms=now();r.status='ok';return v;},e=>{r.end_ms=now();r.status='error';throw e;});
const size=s=>s instanceof ArrayBuffer||ArrayBuffer.isView(s)?s.byteLength:null;
if(o.instantiateStreaming)W.instantiateStreaming=function(source,imports){const r=row('instantiateStreaming');
 if(split&&o.compileStreaming){r.split=true;return settle(r,o.compileStreaming.call(W,source).then(module=>{r.compiled_ms=now();return o.instantiate.call(W,module,imports).then(instance=>({module,instance}));}));}
 return settle(r,o.instantiateStreaming.call(W,source,imports));};
W.instantiate=function(source,imports){
 if(source instanceof W.Module)return settle(row('instantiate(module)'),o.instantiate.call(W,source,imports));
 const r=row('instantiate(bytes)',size(source));
 if(split){r.split=true;return settle(r,o.compile.call(W,source).then(module=>{r.compiled_ms=now();return o.instantiate.call(W,module,imports).then(instance=>({module,instance}));}));}
 return settle(r,o.instantiate.call(W,source,imports));};
if(o.compileStreaming)W.compileStreaming=function(source){return settle(row('compileStreaming'),o.compileStreaming.call(W,source));};
W.compile=function(source){return settle(row('compile',size(source)),o.compile.call(W,source));};
if(window.FontFace){const load=FontFace.prototype.load;FontFace.prototype.load=function(){const r={family:this.family,weight:this.weight,status:'pending',start_ms:now(),end_ms:null};if(probe.fonts.length<128)probe.fonts.push(r);return settle(r,load.call(this));};}
// No longtask observer (an observer that silently ignores the type included): null, so readers report unknown rather
// than no long task. The list keeps 4096; long_tasks_full_at is the end of the last kept one once it is full: later
// ones are lost, so a window ending after it cannot know its long tasks. Readers call drain_long_tasks first, so
// entries the observer has not delivered yet are counted.
probe.long_tasks_full_at=null;
try{if(!PerformanceObserver.supportedEntryTypes?.includes('longtask'))throw Error('no longtask entries');
 const keep=entries=>{for(const e of entries){if(probe.long_tasks.length>=4096)continue;probe.long_tasks.push({start_ms:e.startTime,duration_ms:e.duration});
  if(probe.long_tasks.length===4096)probe.long_tasks_full_at=e.startTime+e.duration;}};
 const observer=new PerformanceObserver(list=>keep(list.getEntries()));observer.observe({type:'longtask',buffered:true});
 Object.defineProperty(probe,'drain_long_tasks',{value:()=>keep(observer.takeRecords())});}catch{probe.long_tasks=null;}
document.addEventListener('visibilitychange',()=>{if(probe.visibility.length<64)probe.visibility.push({state:document.visibilityState,at_ms:now()});});
addEventListener('focus',()=>{if(probe.focus.length<64)probe.focus.push({focused:true,at_ms:now()});});
addEventListener('blur',()=>{if(probe.focus.length<64)probe.focus.push({focused:false,at_ms:now()});});
})();`;
}

// One read of everything the player and the browser expose, as one JSON string.
export function collectSource({frameWindowMs}){
 return `JSON.stringify((()=>{const d=document.body?.dataset??{},parse=t=>{try{return t?JSON.parse(t):null;}catch{return null;}};
const nav=performance.getEntriesByType('navigation')[0];
let perf=null;try{perf=window.unonePlayerPerformance?.snapshot({windowMs:${Number(frameWindowMs)}})??null;}catch(e){perf={error:String(e.message??e)};}
let assets=null;try{assets=window.unonePlayerAssets?.snapshot?.({includeTimings:true})??null;}catch(e){assets={error:String(e.message??e)};}
let profile=null;try{profile=window.unonePlayerProfile?.report?.()??null;}catch(e){profile={error:String(e.message??e)};}
try{window.__unoneMeasure?.drain_long_tasks?.();}catch{}
return {boot:window.playerBoot??null,time_origin:performance.timeOrigin,now:performance.now(),visibility:document.visibilityState,focused:document.hasFocus(),dpr:devicePixelRatio,inner:[innerWidth,innerHeight],screen:[screen.width,screen.height],touch_points:navigator.maxTouchPoints,ua:navigator.userAgent,
metrics:parse(d.playerMetrics),startup:parse(d.playerStartup),error:d.playerError??null,playerPerformance:parse(d.playerPerformance),
nav:nav?nav.toJSON():null,resources:performance.getEntriesByType('resource').map(e=>e.toJSON()),paints:performance.getEntriesByType('paint').map(e=>({name:e.name,start_ms:e.startTime})),
perf,assets,profile,probe:window.__unoneMeasure??null};})())`;
}

const POLL_SOURCE=`(()=>{const d=document.body?.dataset??{};let presented=[];try{presented=(window.unonePlayerPerformance?.snapshot({windowMs:1000})?.milestones?.rows??[]).filter(r=>r.presented_at_ms!==null).map(r=>r.name);}catch{}
return JSON.stringify({error:d.playerError??null,ready:Boolean(d.playerMetrics&&JSON.parse(d.playerMetrics).first_presented_ms!==undefined),presented,milestones:Boolean(window.unonePlayerPerformance?.snapshot({windowMs:1000})?.milestones)});})()`;

// The player frame of a page that embeds it (--url): a document whose head is the export's
// index.html (it sets window.playerBoot before any module and names the runtime in a meta tag).
const PLAYER_TEST='typeof window.playerBoot==="number"||Boolean(document.querySelector(\'meta[name="unone-runtime"]\'))';

/**
 * Scenario input is authored in CSS pixels of the player's own viewport; a player in an iframe gets
 * pointer coordinates moved by that iframe's content-box origin in the page. Keys go to the focused
 * frame, so they need no move.
 */
export function shiftInput(method,params,offset){
 if(!offset||(offset.x===0&&offset.y===0))return params;
 if(method==='Input.dispatchMouseEvent')return {...params,x:params.x+offset.x,y:params.y+offset.y};
 if(method==='Input.dispatchTouchEvent')return {...params,touchPoints:(params.touchPoints??[]).map(point=>({...point,x:point.x+offset.x,y:point.y+offset.y}))};
 return params;
}

export const TOUCH_POINTS=5;

// The page's session plus, when it embeds the player (--url), each out-of-process frame it attaches (a
// sandboxed iframe usually is one): which frame runs the player, and where it sits in the page.
function createFrames(cdp,{sessionId,targetId,embedded,probe}){
 // contexts: default execution contexts by id, with their frame.
 const sessions=new Map([[sessionId,{parent:null,root:targetId,contexts:new Map()}]]);
 const frameParents=new Map();
 let player=null,geometry=null,touchEmulated=false;
 async function attach(parent,info,child){
  const run=()=>cdp.send('Runtime.runIfWaitingForDebugger',{},child).catch(()=>{});
  if(info.type!=='iframe'){await run();return;}
  sessions.set(child,{parent,root:info.targetId,contexts:new Map()});
  const to=(method,params={})=>cdp.send(method,params,child);
  try{
   await to('Page.enable');await to('Runtime.enable');await to('Network.enable');
   await to('Page.addScriptToEvaluateOnNewDocument',{source:probe});
   await to('Emulation.setFocusEmulationEnabled',{enabled:true}).catch(()=>{});
   if(touchEmulated)await to('Emulation.setTouchEmulationEnabled',{enabled:true,maxTouchPoints:TOUCH_POINTS}).catch(()=>{});
   await to('Target.setAutoAttach',{autoAttach:true,waitForDebuggerOnStart:true,flatten:true});
  }catch{}
  await run();
 }
 // Whether the message was about frames. One of an unknown session is about nothing here.
 function hear(message,session){
  const p=message.params??{};
  switch(message.method){
   case 'Target.attachedToTarget':attach(message.sessionId,p.targetInfo??{},p.sessionId);return true;
   case 'Target.detachedFromTarget':sessions.delete(p.sessionId);if(player?.sessionId===p.sessionId)player=geometry=null;return true;
   case 'Runtime.executionContextCreated':{const c=p.context??{};if(c.auxData?.isDefault)session.contexts.set(c.id,{frameId:c.auxData.frameId});return true;}
   case 'Runtime.executionContextDestroyed':session.contexts.delete(p.executionContextId);if(player?.sessionId===message.sessionId&&player.contextId===p.executionContextId)player=geometry=null;return true;
   case 'Runtime.executionContextsCleared':session.contexts.clear();if(player?.sessionId===message.sessionId)player=geometry=null;return true;
   case 'Page.frameAttached':frameParents.set(p.frameId,p.parentFrameId);return true;
   default:return false;
  }
 }
 // The game sees a touch device from its first frame, as on a phone, in every frame attached later too.
 async function emulateTouch(){
  await cdp.send('Emulation.setTouchEmulationEnabled',{enabled:true,maxTouchPoints:TOUCH_POINTS},sessionId);touchEmulated=true;
 }
 async function evaluateIn(target,expression,timeoutMs){
  const result=await cdp.send('Runtime.evaluate',{expression,returnByValue:true,...(target?{contextId:target.contextId}:{})},target?.sessionId??sessionId,timeoutMs);
  if(result.exceptionDetails)throw Error(`MEASURE_EVALUATE_FAILED: ${result.exceptionDetails.exception?.description??result.exceptionDetails.text}`);return result.result?.value;
 }
 async function findPlayer(){
  if(player||!embedded)return player;
  const found=[];
  for(const [sid,session] of sessions)for(const [contextId,context] of session.contexts){
   try{if(await evaluateIn({sessionId:sid,contextId},PLAYER_TEST,3000)===true)found.push({sessionId:sid,contextId,frameId:context.frameId,out_of_process:session.parent!==null});}catch{}
  }
  if(found.length>1)throw Error(`MEASURE_PLAYER_AMBIGUOUS: ${found.length} frames of the page run a Unone player; measure a page with one`);
  player=found[0]??null;geometry=null;return player;
 }
 const notFound=()=>Error('MEASURE_PLAYER_NOT_FOUND: no frame of the page runs a Unone player (the export index.html) yet');
 // Where the player frame sits in the page, and the iframe element that owns it.
 async function playerGeometry(){
  const target=await findPlayer();if(!target)throw notFound();
  if(geometry&&Date.now()-geometry.at<1000)return geometry;
  if(target.sessionId===sessionId&&target.frameId===targetId){geometry={at:Date.now(),x:0,y:0,owner:null};return geometry;}
  // An out-of-process frame's iframe element lives in its parent's session, an in-process one's in the page's.
  const session=sessions.get(target.sessionId),ownerSession=session.parent!==null&&target.frameId===session.root?session.parent:target.sessionId;
  const parentFrame=frameParents.get(target.frameId);
  if(ownerSession!==sessionId||(parentFrame!==undefined&&parentFrame!==targetId))throw Error('MEASURE_PLAYER_NESTED: the player frame is not a direct iframe of the page; only a player in the page or in one of its iframes is supported');
  await cdp.send('DOM.getDocument',{depth:0},ownerSession);
  const {backendNodeId}=await cdp.send('DOM.getFrameOwner',{frameId:target.frameId},ownerSession);
  const {model}=await cdp.send('DOM.getBoxModel',{backendNodeId},ownerSession);
  geometry={at:Date.now(),x:model.content[0],y:model.content[1],width:model.width,height:model.height,owner:{sessionId:ownerSession,backendNodeId}};
  return geometry;
 }
 // Focus moves into the player frame the way a click would; keys then reach it.
 async function focusPlayer(){const g=await playerGeometry();if(g.owner)await cdp.send('DOM.focus',{backendNodeId:g.owner.backendNodeId},g.owner.sessionId);}
 async function playerFrame(){
  if(!embedded)return null;
  const target=await findPlayer().catch(()=>null);if(!target)return {found:false};
  let where=null;try{where=JSON.parse(await evaluateIn(target,'JSON.stringify({url:location.origin+location.pathname,document_origin:self.origin})',5000));}catch{}
  let g=null;try{g=await playerGeometry();}catch(error){g={error:String(error.message??error)};}
  return {found:true,out_of_process:target.out_of_process,url:where?.url??null,document_origin:where?.document_origin??null,
   offset:g&&!g.error?{x:g.x,y:g.y,width:g.width??null,height:g.height??null}:null,...(g?.error?{geometry_error:g.error}:{})};
 }
 return {session:id=>sessions.get(id),hear,emulateTouch,touchEmulated:()=>touchEmulated,evaluateIn,findPlayer,notFound,playerGeometry,focusPlayer,playerFrame,
  found:()=>player,forget(){player=geometry=null;}};
}

// The browser's own log of one load's requests: what came from which cache, and how many bytes.
function createRequestLog(){
 const network=new Map();let collecting=false;
 function hear(message){
  if(!collecting)return;
  const p=message.params??{};
  // Request ids are per session: an out-of-process frame numbers its own.
  const key=`${message.sessionId}|${p.requestId}`;
  if(message.method==='Network.requestWillBeSent'){if(network.size<4096)network.set(key,{url:p.request?.url,type:p.type??null,status:null,fromDiskCache:false,servedFromCache:false,fromServiceWorker:false,fromPrefetchCache:false,encodedDataLength:null,protocol:null,mimeType:null,failed:false});}
  else if(message.method==='Network.requestServedFromCache'){const row=network.get(key);if(row)row.servedFromCache=true;}
  else if(message.method==='Network.responseReceived'){const row=network.get(key);if(row){const r=p.response??{};Object.assign(row,{status:r.status??null,fromDiskCache:r.fromDiskCache===true,fromServiceWorker:r.fromServiceWorker===true,fromPrefetchCache:r.fromPrefetchCache===true,protocol:r.protocol??null,mimeType:r.mimeType??null});}}
  else if(message.method==='Network.loadingFinished'){const row=network.get(key);if(row)row.encodedDataLength=p.encodedDataLength??null;}
  else if(message.method==='Network.loadingFailed'){const row=network.get(key);if(row){row.failed=true;row.error=p.errorText??null;}}
 }
 return {hear,start(){network.clear();collecting=true;},stop(){collecting=false;},rows:()=>[...network.values()]};
}

// What one load wrote to the console: its errors, and the first sign that the player is ready or failed.
function createConsoleLog(){
 const consoleErrors=[];let readyResolve=null;
 const note=text=>{if(consoleErrors.length<32)consoleErrors.push(text.slice(0,2000));};
 function hear(message){
  const p=message.params??{};
  if(message.method==='Runtime.consoleAPICalled'){
   const text=(p.args??[]).map(arg=>arg.value??arg.description??'').join(' ');
   if(text.startsWith('UNONE_PLAYER_READY '))readyResolve?.('ready');
   if(p.type==='error'){note(text);readyResolve?.('error');}
   return true;
  }
  if(message.method==='Runtime.exceptionThrown'){note(String(p.exceptionDetails?.exception?.description??p.exceptionDetails?.text??'exception'));readyResolve?.('error');return true;}
  return false;
 }
 return {hear,errors:()=>[...consoleErrors],
  // Answers 'ready', 'error', or 'timeout' after timeoutMs.
  expect(){consoleErrors.length=0;const told=new Promise(resolve=>{readyResolve=resolve;});
   return async timeoutMs=>{
    // The timer is cleared once ready: a pending one would keep the process alive for timeoutMs after the report.
    let readyTimer=null;
    const first=await Promise.race([told,new Promise(resolve=>{readyTimer=setTimeout(()=>resolve('timeout'),timeoutMs);})]);
    clearTimeout(readyTimer);readyResolve=null;return first;
   };}};
}

// The conditions asked for, set before the game loads.
async function setConditions(browser,options,{send,sessionId},frames){
 const {cdp}=browser;let touchPoints=null;
 // An attached browser keeps its own viewport (a phone's screen) unless one is asked for.
 if(options.viewport||options.dpr)await send('Emulation.setDeviceMetricsOverride',{width:options.viewport?.width??0,height:options.viewport?.height??0,deviceScaleFactor:options.dpr??0,mobile:false});
 if(browser.attached)await send('Emulation.setFocusEmulationEnabled',{enabled:true}).catch(()=>{});
 else await send('Emulation.setFocusEmulationEnabled',{enabled:true});
 // For a scenario with touch steps. An attached browser that already has touch points (a phone, an emulator) is
 // left as it is.
 if(options.touch){
  if(browser.attached)try{touchPoints=await frames.evaluateIn(null,'navigator.maxTouchPoints',5000);}catch{}
  if(!(touchPoints>0))await frames.emulateTouch();
 }
 // Leaving an attached page: blank it (the game stops drawing and playing) and let it go.
 if(browser.attached)browser.leave.push(async()=>{await send('Page.navigate',{url:'about:blank'},5000).catch(()=>{});if(sessionId)await cdp.send('Target.detachFromTarget',{sessionId},undefined,5000).catch(()=>{});});
 if(options.cpuThrottle!==1)await send('Emulation.setCPUThrottlingRate',{rate:options.cpuThrottle});
 if(options.network)await send('Network.emulateNetworkConditions',{offline:false,latency:options.network.latency_ms,downloadThroughput:options.network.download_kbps*1000/8,uploadThroughput:options.network.upload_kbps*1000/8});
 return touchPoints;
}

// Loads the export in the page and waits until it plays: its first presented frame, then every awaited milestone.
function createLoader(browser,{send,sendTo,evaluate},{frames,requests,messages,embedded}){
 // The origin the player frame had last time, when it is not the page's: its storage is cleared too.
 let playerOrigin=null;
 async function clearStorage(origin){
  let storageError=null;
  for(const o of new Set([origin,playerOrigin].filter(o=>o&&o!=='null')))await send('Storage.clearDataForOrigin',{origin:o,storageTypes:'local_storage,indexeddb,service_workers,cache_storage'}).catch(error=>{if(!browser.attached)throw error;storageError??=String(error.message??error);});
  return storageError;
 }
 async function untilPlaying(first,{started,milestones,timeoutMs,pollMs}){
  let outcome={ready:first==='ready',error:null,presented:[],milestones:false,timedOut:first==='timeout'},focused=false;
  // A console error is not necessarily fatal; the player's own error attribute is.
  for(;;){
   let poll=null;
   try{poll=JSON.parse(await evaluate(POLL_SOURCE,5000));}
   catch(error){const message=String(error.message??error);if(!(embedded&&message.startsWith('MEASURE_PLAYER_NOT_FOUND'))){outcome.error??=message;break;}}
   if(poll)outcome={...outcome,...poll};
   if(outcome.error)break;
   // A player in an iframe runs focused, like one a person clicked into.
   if(embedded&&poll&&!focused){focused=true;await frames.focusPlayer().catch(()=>{});}
   const waiting=milestones.filter(name=>!outcome.presented.includes(name));
   if(poll&&outcome.ready&&waiting.length===0)break;
   if(Date.now()-started>timeoutMs){outcome.timedOut=true;break;}
   await sleep(pollMs);
  }
  return outcome;
 }
 async function collect({origin,frameWindowMs}){
  let raw=null,collectError=null;
  try{raw=JSON.parse(await evaluate(collectSource({frameWindowMs}),20000));}catch(error){collectError=String(error.message??error);}
  if(raw){try{await sendTo('Performance.enable');const {metrics}=await sendTo('Performance.getMetrics');raw.cdp_metrics=Object.fromEntries(metrics.map(m=>[m.name,m.value]));await sendTo('Performance.disable');}catch{}}
  if(embedded&&frames.found())try{const o=await frames.evaluateIn(frames.found(),'self.origin',3000);playerOrigin=o!==origin?o:null;}catch{}
  requests.stop();
  if(raw)raw.console_errors=messages.errors();
  return {raw,collectError};
 }
 return async function load(url,{origin,keepStorage,milestones,timeoutMs,settleMs,pollMs,frameWindowMs}){
  await send('Page.navigate',{url:'about:blank'});await sleep(100);frames.forget();
  const storageError=keepStorage?null:await clearStorage(origin);
  requests.start();const readyOrError=messages.expect();
  const started=Date.now();
  await send('Page.navigate',{url});
  const outcome=await untilPlaying(await readyOrError(timeoutMs),{started,milestones,timeoutMs,pollMs});
  if(!outcome.error&&outcome.ready&&settleMs>0)await sleep(settleMs);
  const {raw,collectError}=await collect({origin,frameWindowMs});
  const waiting=milestones.filter(name=>!outcome.presented.includes(name));
  const error=raw?.error??outcome.error??collectError??(outcome.ready?null:outcome.timedOut?`MEASURE_TIMEOUT: no first presented frame within ${timeoutMs} ms${embedded&&!frames.found()?' (no frame of the page runs a Unone player)':''}`:'MEASURE_NOT_READY')
   ??(waiting.length?`MEASURE_MILESTONE_TIMEOUT: ${waiting.join(', ')} not presented within ${timeoutMs} ms${outcome.milestones?'':' (this player publishes no milestones: rebuild the runtime and export with an engine that has api.profile.mark)'}`:null);
  return {raw,network:requests.rows(),error,storageError};
 };
}

// A launched browser gets a new tab; an attached one lends its chosen page (over the browser
// WebSocket as a session, or as the page's own WebSocket with no session id).
async function takePage({cdp,target,direct}){
 let targetId,sessionId;
 if(target){targetId=target.id;if(!direct)({sessionId}=await cdp.send('Target.attachToTarget',{targetId,flatten:true}));}
 else{({targetId}=await cdp.send('Target.createTarget',{url:'about:blank'}));({sessionId}=await cdp.send('Target.attachToTarget',{targetId,flatten:true}));}
 return {targetId,sessionId};
}

export async function openPage(browser,options){
 const {cdp}=browser,{targetId,sessionId}=await takePage(browser);
 const send=(method,params={},timeoutMs)=>cdp.send(method,params,sessionId,timeoutMs);
 const embedded=Boolean(options.url),probe=probeSource({...options,embedded});
 const frames=createFrames(cdp,{sessionId,targetId,embedded,probe}),requests=createRequestLog(),messages=createConsoleLog();
 cdp.on(message=>{
  const session=frames.session(message.sessionId);if(!session)return;
  if(!frames.hear(message,session)&&!messages.hear(message))requests.hear(message);
 });
 await send('Page.enable');await send('Runtime.enable');await send('Network.enable');
 const touchPoints=await setConditions(browser,options,{send,sessionId},frames);
 await send('Page.addScriptToEvaluateOnNewDocument',{source:probe});
 // Out-of-process frames pause at start until they carry the same probe.
 if(embedded)await send('Target.setAutoAttach',{autoAttach:true,waitForDebuggerOnStart:true,flatten:true});
 // The player: the page itself, or for --url the one frame that runs it.
 async function evaluate(expression,timeoutMs=15000){
  if(!embedded)return frames.evaluateIn(null,expression,timeoutMs);
  const target=await frames.findPlayer();if(!target)throw frames.notFound();
  return frames.evaluateIn(target,expression,timeoutMs);
 }
 const evaluateTop=(expression,timeoutMs=15000)=>frames.evaluateIn(null,expression,timeoutMs);
 async function sendTo(method,params={},timeoutMs){
  if(!embedded)return send(method,params,timeoutMs);
  if(method==='Input.dispatchMouseEvent'||method==='Input.dispatchTouchEvent')return send(method,shiftInput(method,params,await frames.playerGeometry()),timeoutMs);
  if(method==='Input.dispatchKeyEvent'){if(params.type==='keyDown'||params.type==='rawKeyDown')await frames.focusPlayer().catch(()=>{});return send(method,params,timeoutMs);}
  // The player's heap is its own renderer's when it runs out of process.
  if(method==='Runtime.getHeapUsage'||method==='Memory.getDOMCounters'||method.startsWith('Performance.')){const target=await frames.findPlayer();return cdp.send(method,params,target?.sessionId??sessionId,timeoutMs);}
  return send(method,params,timeoutMs);
 }
 const load=createLoader(browser,{send,sendTo,evaluate},{frames,requests,messages,embedded});
 return {load,send:sendTo,sendTop:send,evaluate,evaluateTop,playerFrame:frames.playerFrame,touch:{emulated:frames.touchEmulated(),max_touch_points:touchPoints},
  close:browser.attached?async()=>{}:()=>cdp.send('Target.closeTarget',{targetId}).catch(()=>{})};
}

// Measure one production Web export in a real headless browser, the same way every time.
//
//   node scripts/measure-web-export.mjs --export <export dir> --output <report.json>
//        [--cold 5] [--warm 5] [--profile-pairs 1] [--milestone city.interactive] ...
//   node scripts/measure-web-export.mjs --export <export dir> --output <report.json> --scenario <scenario.json>
//
// Each cold run is a new browser process with a new profile (empty HTTP and code caches); warm runs
// share one browser whose caches a first, unreported load primed. Profiler pairs load the same export
// warm with ?unone_profile=1 and without it, alternating which goes first. The report keeps every raw
// sample beside median/p95 across runs. Times are milliseconds relative to window.playerBoot (the
// export's index.html sets it before any module loads); a value the browser does not expose is null,
// never a guess, and quantiles taken at different times are never added together.
//
// The tool reads the player's existing accessors (body.dataset.playerMetrics and playerStartup,
// unonePlayerPerformance, unonePlayerAssets, unonePlayerProfile) and Resource Timing. It adds timing
// wrappers around WebAssembly compile/instantiate and FontFace.load, a longtask observer, and the
// browser's own network log (Chrome DevTools Protocol) for what came from cache. It needs Node 22+ and
// Edge or Chrome; it starts the browser muted and closes it when done. No dependencies.
//
// --scenario runs a scripted scenario (measure-web-scenario.mjs) in a fresh browser per run: the game's
// screens driven by real key and tap input, with memory owners, heap and browser processes sampled per
// round; see docs/profiling.md.
//
// --url measures a page the caller serves instead (a platform harness with the player in an iframe,
// also a sandboxed one in its own process): reads go to the frame that runs the export index.html.
//
// --attach measures inside a browser that is already running (an Android WebView or Chrome reached
// over adb forward, or any browser with a DevTools port): it takes over one existing page instead of
// launching a browser, never closes the browser, and reads no OS process memory (the browser's
// processes are not this machine's). --adb-socket finds that endpoint on an Android device itself
// and lets the device reach this tool's server through adb reverse.
import {createHash} from 'node:crypto';
import {createServer} from 'node:http';
import {mkdir,readFile,stat,writeFile} from 'node:fs/promises';
import path from 'node:path';
import {pathToFileURL} from 'node:url';
import {gzipSync} from 'node:zlib';
import {adbConnect,attachBrowser,findBrowser,launchBrowser,openPage,pageWithoutQuery,readGpu} from './measure-web-browser.mjs';
import {BLANK_HTML,BLANK_PATH,cpuTimes,hostCpuBusy,measureBlank,probeTouch} from './measure-web-frames.mjs';
import {USAGE,parseArgs} from './measure-web-options.mjs';
import {buildReport,normalizeLoad,scenarioConsole} from './measure-web-report.mjs';
import {parseScenario,readProcessMemory,runScenario,usesTouch} from './measure-web-scenario.mjs';

const finite=n=>typeof n==='number'&&Number.isFinite(n);
const sha256=bytes=>createHash('sha256').update(bytes).digest('hex');

// ---------------------------------------------------------------- export identity and static server

export async function readExport(root,{allowDevelopment=false}={}){
 const exportJsonBytes=await readFile(path.join(root,'export.json'));
 const exported=JSON.parse(exportJsonBytes);
 if(typeof exported.release_root!=='string')throw Error('MEASURE_EXPORT_INVALID: export.json has no release_root; export again with the current game CLI');
 const release=path.join(root,exported.release_root);
 const runtimeBytes=await readFile(path.join(release,'runtime','runtime.json'));
 const runtime=JSON.parse(runtimeBytes);
 for(const [file,expected] of [[runtime.wasm,runtime.wasm_sha256],[runtime.javascript,runtime.javascript_sha256]]){
  if(typeof file!=='string'||typeof expected!=='string')throw Error('MEASURE_EXPORT_INVALID: runtime.json names no wasm/javascript with hashes');
  const actual=sha256(await readFile(path.join(release,'runtime',file)));
  if(actual!==expected)throw Error(`MEASURE_EXPORT_INVALID: runtime/${file} does not match runtime.json (${actual} != ${expected})`);
 }
 const development=exported.variant!=='production'||exported.dev_tools!==false||exported.preview_tools===true||runtime.dev_tools!==false||runtime.preview_tools===true;
 if(development&&!allowDevelopment)throw Error('MEASURE_EXPORT_NOT_PRODUCTION: measure a production export (variant production, no dev or preview tools); --allow-development measures a development one and says so in the report');
 const files=Array.isArray(exported.files)?exported.files:[];
 return {root,exported,runtime,development,artifact:{export_dir:root,export_json_sha256:sha256(exportJsonBytes),index_html_sha256:sha256(await readFile(path.join(root,'index.html'))),
  release_root:exported.release_root,variant:exported.variant??null,project:exported.project??null,files:files.length||null,total_bytes:finite(exported.total_bytes)?exported.total_bytes:null,
  renderer_mode:exported.renderer_mode??null,compiled_systems:exported.compiled_systems??null,cache_policy:exported.cache_policy??null,
  runtime_json_sha256:sha256(runtimeBytes),wasm:runtime.wasm,wasm_sha256:runtime.wasm_sha256,wasm_bytes:finite(runtime.wasm_bytes)?runtime.wasm_bytes:null,javascript:runtime.javascript,javascript_sha256:runtime.javascript_sha256},
  engine:{source_commit:runtime.source_commit??null,source_dirty:typeof runtime.source_dirty==='boolean'?runtime.source_dirty:null,runtime_packages:runtime.runtime_packages??null,cargo_features:runtime.cargo_features??null,exports:runtime.exports??null},
  execution:{variant:exported.variant??null,profile:runtime.profile??exported.profile??null,dev_tools:runtime.dev_tools??null,preview_tools:runtime.preview_tools??null,phase_profile:runtime.phase_profile??null,
   sampling_profile:runtime.sampling_profile??null,profile_mode:runtime.profile_mode??null,bytecode_optimization_level:runtime.bytecode_optimization_level??null}};
}

export const MIME={'.html':'text/html; charset=utf-8','.js':'text/javascript','.mjs':'text/javascript','.wasm':'application/wasm','.json':'application/json','.svg':'image/svg+xml','.png':'image/png',
 '.jpg':'image/jpeg','.jpeg':'image/jpeg','.webp':'image/webp','.gif':'image/gif','.avif':'image/avif','.ttf':'font/ttf','.otf':'font/otf','.woff':'font/woff','.woff2':'font/woff2',
 '.ogg':'audio/ogg','.mp3':'audio/mpeg','.wav':'audio/wav','.flac':'audio/flac','.m4a':'audio/mp4','.txt':'text/plain; charset=utf-8','.bin':'application/octet-stream','.glb':'model/gltf-binary','.css':'text/css'};
export const COMPRESSIBLE=new Set(['.html','.js','.mjs','.wasm','.json','.svg','.txt','.css','.bin']);

// The export declares how a host should cache it (export.json cache_policy): index.html revalidates,
// the immutable release generation is cached for a year. --cache-control replaces it for every file.
export function cacheControlFor(relative,policy,override){
 if(override)return override;
 const p=relative.replace(/\\/g,'/');
 if(p===''||p==='index.html')return policy?.['index.html']??'no-cache';
 if(p.startsWith('releases/')&&policy?.['releases/'])return policy['releases/'];
 return 'no-cache';
}

export async function startServer(root,{cachePolicy=null,cacheControl=null,compress='none',port=0,overrides=new Map()}={}){
 const base=path.resolve(root),log=[],cache=new Map();
 const server=createServer(async(request,response)=>{
  const entry={path:null,status:0,bytes:0,conditional:Boolean(request.headers['if-none-match']),encoding:'identity'};
  try{
   const url=new URL(request.url,'http://localhost');let relative=decodeURIComponent(url.pathname).replace(/^\/+/,'');
   if(url.pathname===BLANK_PATH){const body=Buffer.from(BLANK_HTML);entry.path=BLANK_PATH;entry.status=200;entry.bytes=body.length;response.writeHead(200,{'content-type':'text/html; charset=utf-8','cache-control':'no-store','content-length':body.length});response.end(request.method==='HEAD'?undefined:body);return;}
   if(relative===''||relative.endsWith('/'))relative+='index.html';
   const file=path.resolve(base,relative);entry.path='/'+relative;
   if(file!==base&&!file.toLowerCase().startsWith((base+path.sep).toLowerCase()))throw Object.assign(Error('outside export'),{status:403});
   let item=cache.get(file);
   if(!item){const info=await stat(file);if(!info.isFile())throw Object.assign(Error('not a file'),{status:404});const bytes=overrides.get(relative)??await readFile(file);item={bytes,etag:`"${sha256(bytes).slice(0,32)}"`,modified:info.mtime.toUTCString(),gzip:null};cache.set(file,item);}
   const ext=path.extname(file).toLowerCase();
   const headers={'content-type':MIME[ext]??'application/octet-stream','cache-control':cacheControlFor(relative,cachePolicy,cacheControl),etag:item.etag,'last-modified':item.modified,'timing-allow-origin':'*'};
   if(request.headers['if-none-match']===item.etag){entry.status=304;response.writeHead(304,headers);response.end();return;}
   let body=item.bytes;
   if(compress==='gzip'&&COMPRESSIBLE.has(ext)&&/\bgzip\b/.test(request.headers['accept-encoding']??'')){item.gzip??=gzipSync(item.bytes);body=item.gzip;headers['content-encoding']='gzip';headers.vary='Accept-Encoding';entry.encoding='gzip';}
   headers['content-length']=body.length;entry.status=200;entry.bytes=body.length;
   response.writeHead(200,headers);response.end(request.method==='HEAD'?undefined:body);
  }catch(error){entry.status=error.status??404;response.writeHead(entry.status,{'content-type':'text/plain'});response.end(String(error.message??error));}
  finally{log.push(entry);}
 });
 await new Promise((resolve,reject)=>{server.once('error',error=>reject(error.code==='EADDRINUSE'?Error(`MEASURE_SERVE_PORT_BUSY: 127.0.0.1:${port} is in use; pick another --serve-port`):error));server.listen(port,'127.0.0.1',resolve);});
 // A browser on another device (adb reverse) can keep a connection open after its page went blank.
 const close=()=>new Promise(resolve=>{server.close(()=>resolve());server.closeIdleConnections();setTimeout(()=>server.closeAllConnections(),2000).unref();});
 return {url:`http://127.0.0.1:${server.address().port}/`,log,take(){return log.splice(0,log.length);},close};
}

// ---------------------------------------------------------------- orchestration

export function measuredUrl(serverUrl,{seed,backend},profiling,profileLimit=null){
 const url=new URL(serverUrl);url.searchParams.set('seed',seed);if(backend)url.searchParams.set('backend',backend);if(profiling)url.searchParams.set('unone_profile','1');if(profiling&&profileLimit)url.searchParams.set('unone_profile_limit',String(profileLimit));return url.href;
}

// A profiler run whose player reports no profiler was not profiled: a page embedding the player
// (--url) has to pass ?unone_profile on to the player frame.
export function profileMissing(raw,{profiling,embedded}){
 if(!profiling||!raw||raw.profile!=null)return null;
 return `MEASURE_PROFILE_NOT_ENABLED: the player reports no profiler${embedded?'; the page must pass ?unone_profile and ?unone_profile_limit on to the player frame':''}`;
}

async function measureOnce(page,server,options,{kind,index,profiling,milestones=options.milestones,profileLimit=null}){
 const base=options.url??server.url,url=measuredUrl(base,options,profiling,profileLimit);server.take();
 const cpu=cpuTimes();
 const {raw,network,error,storageError}=await page.load(url,{origin:new URL(base).origin,keepStorage:options.keepStorage,milestones,timeoutMs:options.timeoutMs,settleMs:options.settleMs,pollMs:options.pollMs,frameWindowMs:options.frameWindowMs});
 const hostCpu=hostCpuBusy(cpu,cpuTimes());
 // With --url the page's own server sent the player; this tool's server only has the blank control.
 const served=server.take();
 const sample=normalizeLoad(raw,{network,server:options.url?null:served,options,kind,index,profiling,url:options.url?pageWithoutQuery(url):url});
 if(storageError)sample.page.storage_clear_error=storageError;
 sample.metrics['host.cpu_busy']=hostCpu;
 if(options.url)sample.player_frame=await page.playerFrame();
 const failed=error??profileMissing(raw,{profiling,embedded:Boolean(options.url)});
 if(failed){sample.ok=false;sample.error=failed;}
 return sample;
}

/** OS memory for an attached browser's checkpoints: not read, and why. */
export function attachedOsMemory(){
 return {platform:null,source:null,supported:false,processes:[],error:'MEASURE_OS_MEMORY_UNAVAILABLE: the attached browser (--attach, --adb-socket) runs as processes this machine cannot read; the process ids DevTools reports belong to its device'};
}

/**
 * Opens the page to measure. A launched browser per cold run, warm block and scenario run; an attached browser
 * lends the same page each time through a new DevTools session. `info` describes the first one, for the report.
 */
function createSessions(options,{executable,adb}){
 const attaching=!executable;let browserInfo=null;
 const conditionsOf=browser=>({browser:{product:browser.version.product,user_agent:browser.version.userAgent,js_version:browser.version.jsVersion,protocol:browser.version.protocolVersion,
  executable,headless:attaching?null:!options.headed,args:browser.args?.filter(arg=>!arg.startsWith('--user-data-dir='))??null,...(browser.attached?{attached:browser.attached}:{})},gpu:browser.gpu,
  ...(attaching?{device:{label:options.deviceLabel,...(adb?{reported:adb.device}:{reported:null,note:'Attached with --attach: this tool did not ask the device what it is; see --device-label.'})}}:{})});
 async function open(pageOptions=options){
  const browser=attaching?await attachBrowser(adb?.endpoint??options.attach,options,adb?.via??null):await launchBrowser(executable,options);browserInfo??=conditionsOf(browser);
  // A browser this tool did not start can change its GPU setup mid-measurement (Chrome turns Vulkan
  // off after its GPU process crashes): read it again on leaving.
  const close=async()=>{if(attaching)browserInfo.gpu_at_end=await readGpu(browser.cdp);await browser.close();};
  try{return {browser,page:await openPage(browser,pageOptions),close};}catch(error){await browser.close();throw error;}
 }
 return {attaching,open,info:()=>browserInfo};
}

const outcomeOf=sample=>sample.ok?`first submission ${sample.metrics['player.first_successful_submission_ms']} ms`:sample.error;

// The runs below share one bench: the options, this tool's server, the sessions, every load so far, and the log.
async function coldRuns({options,server,sessions,runs,log}){
 for(let i=0;i<options.cold;i++){
  const {page,close}=await sessions.open();
  try{const sample=await measureOnce(page,server,options,{kind:'cold',index:i+1,profiling:false});runs.push(sample);log(`cold ${i+1}/${options.cold}: ${outcomeOf(sample)}`);}
  finally{await close();}
 }
}

// One browser whose caches a first load filled: the warm runs, then the profiler pairs. Returns the pairs.
async function warmRuns({options,server,sessions,runs,log}){
 const pairs=[];
 if(options.warm+options.profilePairs===0)return pairs;
 const {page,close}=await sessions.open();
 try{
  const prime=await measureOnce(page,server,options,{kind:'prime',index:0,profiling:false});
  log(`prime (not reported in the summary): ${prime.ok?'ok':prime.error}`);
  runs.push(prime);
  for(let i=0;i<options.warm;i++){const sample=await measureOnce(page,server,options,{kind:'warm',index:i+1,profiling:false});runs.push(sample);log(`warm ${i+1}/${options.warm}: ${outcomeOf(sample)}`);}
  for(let i=0;i<options.profilePairs;i++){
   const order=i%2===0?['off','on']:['on','off'],pair={index:i+1,order:`${order[0]}_first`};
   for(const side of order){const sample=await measureOnce(page,server,options,{kind:'profiler_pair',index:i+1,profiling:side==='on'});runs.push(sample);pair[side]=sample;}
   pairs.push(pair);log(`profiler pair ${i+1}/${options.profilePairs} (${pair.order}): ${pair.off.ok&&pair.on.ok?'ok':pair.off.error??pair.on.error}`);
  }
 }finally{await close();}
 return pairs;
}

// The browser's own cadence on an empty page, same browser and viewport, before the game loads.
async function blankControl(page,server,windowMs,say){
 try{const blank=await measureBlank({send:page.send,evaluate:page.evaluateTop},new URL(BLANK_PATH,server.url).href,{windowMs});say(`blank control p95 ${blank.raf_interval.p95_ms} ms over ${blank.frames} frames, host CPU busy ${blank.host_cpu_busy}`);return blank;}
 catch(error){return {error:String(error.message??error)};}
}

// A browser this tool did not start can take DevTools touch commands and deliver nothing.
async function touchReaches(page,server){
 try{return await probeTouch({send:page.sendTop,evaluate:page.evaluateTop},new URL(BLANK_PATH,server.url).href);}
 catch(error){return {delivered:false,events:[],error:String(error.message??error)};}
}

/**
 * Each scenario run is a fresh launched browser (an attached one: the same page, reloaded): it waits for the
 * scenario's start mark, then drives the game and samples memory until the settle checkpoint. Returns the runs;
 * with --scenario-profile one more follows them with the profiler on.
 */
async function scenarioRunsOf(bench,scenario){
 const {options,server,sessions,runs,log}=bench,{definition}=scenario,{attaching}=sessions,scenarioRuns=[];
 const touch=usesTouch(definition),windows=definition.phases.filter(phase=>phase.kind==='frames');
 const blankMs=windows.length&&options.blankControl?Math.max(...windows.map(phase=>phase.window_ms)):0;
 const milestones=[...new Set([...options.milestones,...(definition.start_mark?[definition.start_mark]:[])])];
 const failed=error=>({ok:false,error,phases:[],settled:null,samples:null});
 async function play({browser,page},index,profiling,probe){
  if(probe&&!probe.delivered)return {startup:null,result:failed(`MEASURE_TOUCH_NOT_DELIVERED: a DevTools finger tap on the blank page reached no pointer event (events: ${probe.events.join(', ')||'none'}${probe.error?`; ${probe.error}`:''}). Chrome 150 on Android delivered none to any new page for about 10 minutes after a two-finger touch sequence (a pinch in an earlier run); wait and measure again, or put one pinch scenario run in each measurement`)};
  const startup=await measureOnce(page,server,options,{kind:'scenario',index,profiling,milestones,profileLimit:profiling?2048:null});runs.push(startup);
  if(!startup.ok)return {startup,result:failed(`MEASURE_SCENARIO_NOT_STARTED: ${startup.error}`)};
  log(`scenario ${index}/${options.scenarioRuns}: ${definition.name} started`);
  // An attached browser's process ids are its own machine's: reading them here would name unrelated processes.
  const readOs=attaching?async()=>attachedOsMemory():async()=>{let info;try{info=(await browser.cdp.send('SystemInfo.getProcessInfo')).processInfo;}catch(error){return {supported:false,error:String(error.message??error),processes:[]};}return readProcessMemory(info);};
  return {startup,result:await runScenario(page,definition,{readOs,profiling,log:message=>log(`scenario ${index}${profiling?' (profiler on)':''}: ${message}`)})};
 }
 const total=options.scenarioRuns+(options.scenarioProfile?1:0);
 for(let i=0;i<total;i++){
  const profiling=i===options.scenarioRuns;
  // The bundle observer subscribes after startup. Retain early resource entries from navigation.
  const session=await sessions.open({...options,touch,bundleTrace:Boolean(definition.bundle_trace)}),{page}=session;
  try{
   const blank=blankMs&&!profiling?await blankControl(page,server,blankMs,message=>log(`scenario ${i+1}: ${message}`)):null;
   const probe=attaching&&touch?await touchReaches(page,server):null;
   const {startup,result}=await play(session,i+1,profiling,probe);
   scenarioRuns.push({index:i+1,profiling,startup_run:startup?runs.length-1:null,...(touch?{touch:{...page.touch,...(probe?{probe}:{})}}:{}),...(blank?{blank_control:blank}:{}),...result});
   log(`scenario ${i+1}/${total}${profiling?' (profiler on, diagnostic)':''}: ${result.ok?'ok':result.error}`);
  }finally{await session.close();}
 }
 return scenarioRuns;
}

export async function measure(options,log=message=>process.stderr.write(message+'\n')){
 const exported=await readExport(path.resolve(options.export),options);
 let scenario=null;
 if(options.scenarioRuns>0){const bytes=await readFile(path.resolve(options.scenario));scenario={file:{name:path.basename(options.scenario),sha256:sha256(bytes)},definition:parseScenario(bytes.toString('utf8'))};}
 const executable=options.attach||options.adbSocket?null:findBrowser(options.browser);
 const server=await startServer(exported.root,{cachePolicy:exported.exported.cache_policy,cacheControl:options.cacheControl,compress:options.compress,port:options.servePort});
 const runs=[];let pairs=[],scenarioRuns=[],browserInfo=null,adb=null;
 try{
  // The device reaches this tool's server on its own 127.0.0.1 through adb reverse.
  if(options.adbSocket){adb=await adbConnect(options,{serverPort:Number(new URL(server.url).port)});log(`adb: ${adb.via.forward}; ${adb.via.reverse}`);}
  const sessions=createSessions(options,{executable,adb}),bench={options,server,sessions,runs,log};
  await coldRuns(bench);
  pairs=await warmRuns(bench);
  if(scenario)scenarioRuns=await scenarioRunsOf(bench,scenario);
  browserInfo=sessions.info();
 }finally{await adb?.close();await server.close();}
 return buildReport({options,exported,runs,pairs,browserInfo,scenario,scenarioRuns});
}

async function main(argv){
 let options;
 try{options=parseArgs(argv);}catch(error){console.error(String(error.message));console.error(USAGE);return 2;}
 if(options.help){console.log(USAGE);return 0;}
 const report=await measure(options);
 await mkdir(path.dirname(path.resolve(options.output)),{recursive:true});
 // Compact: a scenario's raw samples are thousands of numbers.
 await writeFile(options.output,JSON.stringify(report)+'\n');
 const failed=[...report.runs.filter(run=>!run.ok&&run.kind!=='prime'),...(report.scenario?.runs??[]).filter(run=>!run.ok).map(run=>({kind:'scenario_run',index:run.index,error:run.error}))];
 const pick=(kind,name)=>report.summary[kind]?.[name]?.median??null;
 console.log(JSON.stringify({ok:failed.length===0,output:path.resolve(options.output),cold_ok:report.coverage.cold.ok,warm_ok:report.coverage.warm.ok,profiler_pairs_ok:report.coverage.profiler_pairs.ok,
  median_first_submission_ms:{cold:pick('cold','player.first_successful_submission_ms'),warm:pick('warm','player.first_successful_submission_ms')},
  ...(report.scenario?{scenario:scenarioConsole(report.scenario)}:{}),
  ...(options.milestones.length?{median_milestone_presented_ms:Object.fromEntries(options.milestones.map(name=>[name,{cold:pick('cold',`milestone.${name}.presented_ms`),warm:pick('warm',`milestone.${name}.presented_ms`)}]))}:{}),
  failed:failed.map(run=>({kind:run.kind,index:run.index,error:run.error}))},null,1));
 return failed.length?1:0;
}

if(process.argv[1]&&import.meta.url===pathToFileURL(process.argv[1]).href){
 main(process.argv.slice(2)).then(code=>{process.exitCode=code;},error=>{console.error(String(error?.stack??error));process.exitCode=1;});
}

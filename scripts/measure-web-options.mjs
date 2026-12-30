// The arguments of measure-web-export: what each one sets, and which of them go together.
const finite=n=>typeof n==='number'&&Number.isFinite(n);
const printable=(value,max=64)=>typeof value==='string'&&value.length>=1&&value.length<=max&&!/[\u0000-\u001f\u007f]/.test(value);
const invalid=why=>Error(`MEASURE_ARG_INVALID: ${why}`);

const DEFAULTS=Object.freeze({cold:5,warm:5,profilePairs:1,milestones:[],settleMs:1000,frameWindowMs:1000,timeoutMs:60000,
 viewport:{width:1280,height:720},dpr:1,seed:'42',backend:null,cacheControl:null,compress:'none',network:null,cpuThrottle:1,
 browser:null,headed:false,keepStorage:false,allowDevelopment:false,wasmTiming:'split',includeProfileEvents:false,pollMs:100,scenario:null,scenarioRuns:1,scenarioProfile:false,blankControl:true,url:null,
 attach:null,attachTarget:null,servePort:0,adb:null,adbSerial:null,adbSocket:null,deviceLabel:null});
const NETWORK_PRESETS=Object.freeze({
 // Chrome DevTools' own throttling presets; emulated in the browser, not a real radio network.
 'fast-4g':{latency_ms:60,download_kbps:9000,upload_kbps:1500},
 'slow-4g':{latency_ms:150,download_kbps:1600,upload_kbps:750},
 'fast-3g':{latency_ms:150,download_kbps:1600*0.9,upload_kbps:750*0.9},
});
export const USAGE=`Usage: node scripts/measure-web-export.mjs --export <production export dir> --output <report.json>
  [--cold N=5] [--warm N=5] [--profile-pairs N=1] [--milestone NAME]... [--settle-ms 1000]
  [--frame-window-ms 1000] [--timeout-ms 60000] [--viewport 1280x720] [--dpr 1] [--seed 42]
  [--backend main|worker] [--cache-control VALUE] [--compress none|gzip]
  [--network fast-4g|slow-4g|fast-3g|LATENCY_MS,DOWN_KBPS,UP_KBPS] [--cpu-throttle RATE]
  [--browser PATH] [--headed] [--keep-storage] [--allow-development] [--wasm-timing split|observe]
  [--include-profile-events] [--scenario FILE] [--scenario-runs N=1] [--scenario-profile] [--no-blank-control]
  [--url PAGE] [--serve-port PORT]
  [--attach http://HOST:PORT|ws://... [--attach-target TEXT]] [--device-label TEXT]
  [--adb-socket auto|package:NAME|SOCKET [--adb-serial SERIAL] [--adb PATH]]
  With --scenario, cold, warm and profiler pairs default to 0 unless given.
  A scenario may set bundle_trace to sample group holds/releases, broker image timings, actual image
  transfers and skipped draws by phase. Its expect_released list checks end-of-run ownership.
  bundle_trace.max_visible_queue_ms (0..600000) fails a run when a renderer waits longer for an
  image load slot, or when the player cannot report that timing.
  --url opens a page you serve instead of serving --export: the player may sit in an iframe of it, also a
  sandboxed (opaque-origin) one. --export still names the export that page serves, for the report's hashes.
  The page must pass ?unone_profile and ?unone_profile_limit on to the player frame for profiler runs.
  --attach takes over one page of a browser that is already running (its DevTools endpoint) instead of
  launching one; --attach-target picks the page by URL or title text. Nothing is cold there (cold runs are
  refused), the viewport is the device's unless --viewport/--dpr are given, and OS memory is not read.
  --adb-socket attaches to an Android WebView or Chrome over adb: it forwards the DevTools socket, lets the
  device reach this tool's server with adb reverse, records the device's build properties and removes
  both forwards afterwards. --serve-port fixes this tool's server port (default: any free one).`;

const count=(value,name,min=0)=>{const n=Number(value);if(!Number.isInteger(n)||n<min||n>100)throw invalid(`${name} must be an integer ${min}..100`);return n;};
const ms=(value,name)=>{const n=Number(value);if(!Number.isInteger(n)||n<0||n>600000)throw invalid(`${name} must be whole milliseconds 0..600000`);return n;};
const matching=(value,pattern,why)=>{if(!pattern.test(value))throw invalid(why);return value;};
const oneOf=(value,choices,why)=>{if(!choices.includes(value))throw invalid(why);return value;};
const text=(value,why)=>{if(!printable(value,200))throw invalid(why);return value;};

// What each argument with a value sets. `name` is the argument itself, for its messages.
const VALUES={
 '--export':(o,value)=>{o.export=value;},
 '--url':(o,value)=>{let url;try{url=new URL(value);}catch{url=null;}
  if(!url||!['http:','https:'].includes(url.protocol))throw invalid('--url is the http(s) page that serves the export, e.g. your platform harness with the player in an iframe');
  o.url=url.href;},
 '--output':(o,value)=>{o.output=value;},
 '--cold':(o,value,name)=>{o.cold=count(value,name);},
 '--warm':(o,value,name)=>{o.warm=count(value,name);},
 '--profile-pairs':(o,value,name)=>{o.profilePairs=count(value,name);},
 '--scenario':(o,value)=>{o.scenario=value;},
 '--scenario-runs':(o,value,name)=>{o.scenarioRuns=count(value,name,1);},
 '--milestone':(o,value)=>{if(value.length<1||value.length>64||/[\u0000-\u001f\u007f]/.test(value))throw invalid('--milestone must be 1-64 printable characters, the name the game passes to api.profile.mark');o.milestones.push(value);},
 '--settle-ms':(o,value,name)=>{o.settleMs=ms(value,name);},
 '--frame-window-ms':(o,value,name)=>{const n=ms(value,name);if(n<1||n>60000)throw invalid('--frame-window-ms must be 1..60000 (the player accessor limit)');o.frameWindowMs=n;},
 '--timeout-ms':(o,value,name)=>{o.timeoutMs=ms(value,name);},
 '--viewport':(o,value)=>{const match=/^(\d{2,5})x(\d{2,5})$/.exec(value);if(!match)throw invalid('--viewport is WIDTHxHEIGHT in CSS pixels, e.g. 926x428');o.viewport={width:Number(match[1]),height:Number(match[2])};},
 '--dpr':(o,value)=>{const n=Number(value);if(!finite(n)||n<=0||n>8)throw invalid('--dpr must be in (0,8]');o.dpr=n;},
 '--attach':(o,value)=>{o.attach=parseAttach(value);},
 '--attach-target':(o,value)=>{o.attachTarget=text(value,'--attach-target is 1-200 printable characters of the page URL or title');},
 '--serve-port':(o,value)=>{const n=Number(value);if(!Number.isInteger(n)||n<1024||n>65535)throw invalid('--serve-port is a TCP port 1024..65535');o.servePort=n;},
 '--adb':(o,value)=>{o.adb=value;},
 '--adb-serial':(o,value)=>{o.adbSerial=matching(value,/^[\w.:\-]{1,128}$/,'--adb-serial is a serial from adb devices, e.g. emulator-5554 or 127.0.0.1:5555');},
 '--adb-socket':(o,value)=>{o.adbSocket=matching(value,/^(auto|package:[A-Za-z][\w.]{0,254}|[A-Za-z][\w.\-]{0,254})$/,'--adb-socket is auto, package:<android package> or a DevTools socket name such as webview_devtools_remote_1234 or chrome_devtools_remote');},
 '--device-label':(o,value)=>{o.deviceLabel=text(value,'--device-label is 1-200 printable characters, e.g. "BlueStacks emulator on this PC"');},
 '--seed':(o,value)=>{if(!/^\d{1,20}$/.test(value)||BigInt(value)>18446744073709551615n)throw invalid('--seed is an unsigned 64-bit integer');o.seed=value;},
 '--backend':(o,value)=>{o.backend=oneOf(value,['main','worker'],'--backend is main or worker');},
 '--cache-control':(o,value)=>{o.cacheControl=value;},
 '--compress':(o,value)=>{o.compress=oneOf(value,['none','gzip'],'--compress is none or gzip');},
 '--network':(o,value)=>{o.network=parseNetwork(value);},
 '--cpu-throttle':(o,value)=>{const n=Number(value);if(!finite(n)||n<1||n>20)throw invalid('--cpu-throttle must be 1..20');o.cpuThrottle=n;},
 '--browser':(o,value)=>{o.browser=value;},
 '--wasm-timing':(o,value)=>{o.wasmTiming=oneOf(value,['split','observe'],'--wasm-timing is split or observe');},
};
const SWITCHES={
 '--scenario-profile':o=>{o.scenarioProfile=true;},
 '--no-blank-control':o=>{o.blankControl=false;},
 '--headed':o=>{o.headed=true;},
 '--keep-storage':o=>{o.keepStorage=true;},
 '--allow-development':o=>{o.allowDevelopment=true;},
 '--include-profile-events':o=>{o.includeProfileEvents=true;},
 '--help':o=>{o.help=true;},
 '-h':o=>{o.help=true;},
};

export function parseArgs(argv){
 const options={...DEFAULTS,milestones:[]},given=new Set();
 for(let i=0;i<argv.length;i++){
  const arg=argv[i];
  if(Object.hasOwn(SWITCHES,arg))SWITCHES[arg](options);
  else if(Object.hasOwn(VALUES,arg)){
   const value=argv[++i];if(value===undefined||value.startsWith('--'))throw invalid(`${arg} needs a value`);
   VALUES[arg](options,value,arg);given.add(arg);
  }else throw Error(`MEASURE_ARG_UNKNOWN: ${arg}`);
 }
 if(options.help)return options;
 if(!options.export||!options.output)throw invalid('--export and --output are required');
 combine(options,given);
 return options;
}

// Which arguments go together, and what an attached browser or a scenario changes about the defaults.
function combine(options,given){
 // The page behind --url is served by its own server; this tool cannot change how.
 if(options.url&&(options.cacheControl!==null||options.compress!=='none'))throw invalid("--cache-control and --compress change this tool's own server; with --url the page's server decides");
 if(options.attach&&options.adbSocket)throw invalid('--adb-socket finds and forwards the DevTools endpoint itself; give --attach or --adb-socket, not both');
 if((options.adb||options.adbSerial)&&!options.adbSocket)throw invalid('--adb and --adb-serial only go with --adb-socket');
 const attached=Boolean(options.attach||options.adbSocket);
 if(options.attachTarget&&!attached)throw invalid('--attach-target picks a page of an attached browser; give --attach or --adb-socket');
 if(attached){
  // The attached browser is one long-lived process this tool did not start and will not close.
  if(options.browser||options.headed)throw invalid('--browser and --headed launch a browser; an attached one (--attach, --adb-socket) is already running');
  if(given.has('--cold')&&options.cold>0)throw invalid('a cold run is a new browser process and profile; an attached browser (--attach, --adb-socket) is one process that stays up, so measure --warm runs there');
  options.cold=0;
  // Its viewport is the device's own unless one is asked for.
  if(!given.has('--viewport'))options.viewport=null;
  if(!given.has('--dpr'))options.dpr=null;
 }
 // A scenario is minutes of memory sampling; startup runs come along only when asked for.
 if(options.scenario){if(!given.has('--cold'))options.cold=0;if(!given.has('--warm'))options.warm=0;if(!given.has('--profile-pairs'))options.profilePairs=0;}
 else options.scenarioRuns=0;
 if(options.cold+options.warm+options.profilePairs+options.scenarioRuns===0)throw invalid('nothing to measure');
}

export function parseNetwork(value){
 if(Object.hasOwn(NETWORK_PRESETS,value))return {preset:value,...NETWORK_PRESETS[value]};
 const parts=value.split(',').map(Number);
 if(parts.length!==3||!parts.every(n=>finite(n)&&n>=0))throw invalid('--network is a preset (fast-4g, slow-4g, fast-3g) or LATENCY_MS,DOWN_KBPS,UP_KBPS');
 return {preset:null,latency_ms:parts[0],download_kbps:parts[1],upload_kbps:parts[2]};
}

/**
 * A DevTools endpoint of a running browser: its HTTP root (http://127.0.0.1:9222, what adb forward
 * gives) or one WebSocket, the browser's (ws://.../devtools/browser/...) or a page's
 * (ws://.../devtools/page/<id>).
 */
export function parseAttach(value){
 let url;try{url=new URL(value);}catch{url=null;}
 const bad=()=>invalid('--attach is a DevTools endpoint: http://127.0.0.1:PORT (e.g. after adb forward tcp:PORT localabstract:webview_devtools_remote_<pid>), ws://HOST:PORT/devtools/browser/<id> or ws://HOST:PORT/devtools/page/<id>');
 if(!url||!url.hostname)throw bad();
 if(url.protocol==='http:'){if(url.search||url.hash||!['','/','/json','/json/version','/json/list'].includes(url.pathname))throw bad();return {http:`http://${url.host}/`,ws:null,kind:null,targetId:null};}
 if(url.protocol!=='ws:')throw bad();
 const match=/^\/devtools\/(browser|page)(?:\/([^/]+))?$/.exec(url.pathname);
 if(!match||match[1]==='page'&&!match[2])throw bad();
 return {http:`http://${url.host}/`,ws:url.href,kind:match[1],targetId:match[1]==='page'?decodeURIComponent(match[2]):null};
}

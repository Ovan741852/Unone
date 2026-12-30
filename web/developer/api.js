// One structured API for the human panel, browser agents and automation.
import {createAssetUsageReader} from './asset-usages.js';
export const methods = {
  describe:[], status:[], jobs:[], snapshot:[], observations:[], hierarchy:[], console:[], network:[], profile:[], 'profile.start':['sampling'], 'profile.stop':[], memory:[],
  'tools.list':[], 'tools.invoke':['id','revision','value'], pause:['paused'], step:['count'],
  input:['frame'], bloom:['enabled'], journal:[], screenshot:['max_width','max_height','wait_ms'],
  'instances.transport':['mode'], restart:[], assets:[], 'asset.usages':['id'], images:[],
  'memory.sample':['label','collect','warmup'], 'memory.report':[], 'memory.reset':[],
};
// One line per method, for a reader choosing which to call; describe returns it.
export const purposes={
  status:'Whether the game runs, its speed, why it stopped, whether the last step failed, images still missing; its diagnostics name images that waste memory.',
  describe:'This list, the request schema and what the profiler reports.',
  pause:'Stop or resume simulation; needed before step.',step:'Run exactly count ticks (1 by default) while paused, then draw.',
  screenshot:'The game picture as a PNG data URL. Waits for images and says complete:false when parts are missing.',
  'tools.list':'The test tools this game registered, with the revision tools.invoke needs.','tools.invoke':'Run one of those tools; what it asks of the game shows after the next tick.',
  input:'Queue one input frame for the next tick.',restart:'Reload the project and its latest save without reloading the page.',
  observations:'What the game published with api.observation, and renderer counters.',hierarchy:'Entities and the UI tree.',snapshot:'The whole world state; large.',
  console:'Game log and page console, errors included.',network:'Files the page loaded, with time and size.',journal:'The last 200 requests made here, with their outcome.',
  assets:'Every asset of the project.','asset.usages':'Which script, scene and UI places use one full asset ID, such as texture://hero.',
  images:'Each image on screen so far: its size, the largest it was drawn, the memory it holds, and the texture budget.',
  jobs:'Background jobs.',memory:'Memory in use.','memory.sample':'Record one labelled memory reading.','memory.report':'The recorded readings.','memory.reset':'Forget them.',
  profile:'Frame costs now.','profile.start':'Begin a measuring window.','profile.stop':'End it and read it.',
  bloom:'Turn bloom on or off.','instances.transport':'Compare two ways of passing instance data.',
};
export const requestSchema={type:'object',additionalProperties:false,required:['method'],properties:{
  method:{type:'string',enum:Object.keys(methods)},id:{type:'string',minLength:1,maxLength:1024},revision:{type:'integer',minimum:0},
  value:{type:'boolean'},paused:{type:'boolean'},sampling:{type:'boolean'},count:{type:'integer',minimum:1,maximum:120},
  frame:{type:'object'},enabled:{type:'boolean'},max_width:{type:'integer',minimum:16,maximum:2048},max_height:{type:'integer',minimum:16,maximum:2048},
  wait_ms:{type:'integer',minimum:0,maximum:30000,description:'Screenshot only: how long to wait for images the frame asks for that are still loading. Default 5000; 0 captures at once.'},
  mode:{type:'string',enum:['json','memory']},
  label:{type:'string',minLength:1,maxLength:160,description:'Also limited to 160 UTF-8 bytes; non-ASCII labels may reach the byte limit sooner.'},collect:{type:'boolean'},warmup:{type:'boolean'},
}};
const fail=(code,message,facts)=>{const e=new Error(message);e.code=code;if(facts)e.facts=facts;throw e;};
const clone=value=>JSON.parse(JSON.stringify(value));
const bool=(input,key)=>{if(typeof input[key]!=='boolean')fail('DEVELOPER_REQUEST_INVALID',key+' must be boolean');return input[key];};
// Methods that read what the page already holds, so they still answer after the player stopped;
// the last four read its last frame, which a player that never started does not have.
const WITHOUT_A_FRAME=['describe','status','console','network','journal'];
export const AFTER_STOP=Object.freeze([...WITHOUT_A_FRAME,'hierarchy','observations','assets','asset.usages']);
// What a thrown player error says. Runtime errors carry the engine's JSON result as their message, and
// the Luau chunk and line inside its explanation; both are unpacked so a reader needs no second parse.
export function describeFailure(error,frame=null){
  const raw=String(error?.message??error);let result=error?.result??null;
  if(!result&&raw.trimStart().startsWith('{'))try{result=JSON.parse(raw);}catch{}
  const diagnostic=result?.diagnostic??result?.diagnostics?.[0]??null;
  const text=String(diagnostic?.explanation??raw).replace(/^runtime error: /,''),at=/\[string "([^"]+)"\]:(\d+)/.exec(text);
  const failure={code:String(diagnostic?.code??error?.code??/^([A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+)\b/.exec(raw)?.[1]??'PLAYER_ERROR'),explanation:text.slice(0,8192),frame};
  const file=diagnostic?.source?.file??at?.[1],line=diagnostic?.source?.line??(at?Number(at[2]):null);
  if(file)Object.assign(failure,{file,line});
  // A script error's own facts say the explanation, file and runtime over again.
  const {message,script,runtime,...facts}=diagnostic?.facts??{};
  if(Object.keys(facts).length)failure.facts=facts;
  return failure;
}
const headline=failure=>`${failure.code}: ${failure.explanation.split('\n')[0]}`;
/** The refusal every other method gives once the player stopped: the cause, not the trouble it left behind. */
export function stoppedError(failure,answering=AFTER_STOP){
  const cause=headline(failure).replace(/[.\s]*$/,'.');
  const error=new Error(`The player stopped${failure.frame===null?' while starting':` at frame ${failure.frame}`}: ${cause} Nothing ticks or draws until the page is reloaded: fix the cause, then reload. Until then these still answer: ${answering.join(', ')}.`);
  error.code='PLAYER_STOPPED';error.facts={cause:failure};return error;
}
// Why a picture is not the whole frame, for the diagnostic beside it.
function incomplete({waited_ms,images}){
  const names=list=>list.slice(0,8).join(', ')+(list.length>8?` and ${list.length-8} more`:'');
  const loading=images?.loading??[],failed=(images?.failed??[]).map(f=>`${f.id} (${f.error})`);
  return `This picture is missing parts of the frame after waiting ${waited_ms} ms.`
    +(failed.length?` Failed to load: ${names(failed)}.`:'')+(loading.length?` Still loading: ${names(loading)}; ask again with a larger wait_ms.`:'')
    +(failed.length||loading.length?'':' The renderer reported the draw as not completed.');
}
export function createDeveloperAPI(host,telemetry){
  const assetReader=createAssetUsageReader(host);
  const journal=[];let sequence=0;
  async function core(request={method:'snapshot'}){
    if(host.coreRequest)return host.coreRequest(request);
    const m=host.module,bytes=new TextEncoder().encode(JSON.stringify(request));
    if(bytes.length>65536)fail('REQUEST_TOO_LARGE','Maximum request size is 65536 bytes');
    const p=m._unone_web_alloc(bytes.length);m.HEAPU8.set(bytes,p);
    const status=m._unone_web_developer_request(p,bytes.length);
    const response=JSON.parse(new TextDecoder().decode(m.HEAPU8.slice(m._unone_web_observation_ptr(),m._unone_web_observation_ptr()+m._unone_web_observation_len())));
    if(status!==0||!response.ok){const e=new Error(response.diagnostics?.[0]?.explanation??'Developer bridge failed');e.code=response.diagnostics?.[0]?.code??'DEVELOPER_BRIDGE_FAILED';if(Object.keys(response.diagnostics?.[0]?.facts??{}).length)e.facts=response.diagnostics[0].facts;throw e;}
    return response.value;
  }
  function record(request,result){journal.push({sequence:++sequence,frame:host.getSnapshot()?.world?.frame??null,request:clone(request),ok:result.ok,diagnostics:result.diagnostics});if(journal.length>200)journal.shift();}
  // The error of the last step, until a step or restart works: the game is paused and looks well, but its next tick
  // would most likely fail the same way, and stop the player if it is resumed.
  let failedStep=null;
  function hint(state,rate){
    if(failedStep&&state!=='stopped')return 'The last step failed (failed_step), so the frame, pictures and observations are from before it. The next tick will most likely fail the same way, and resuming would stop the player: fix the cause, then reload the page.';
    if(state==='running'&&rate!==null&&rate<30)return 'The game is not stuck: the browser gives this page few or no animation frames, usually because the page is not shown. Pause, then step to a moment instead of waiting for it.';
    return null;
  }
  function check(input){
    if(!input||typeof input!=='object'||Array.isArray(input)||!Object.hasOwn(methods,input.method))fail('DEVELOPER_REQUEST_INVALID',`${JSON.stringify(input?.method??null)} is not a method. Start with status; describe says what each one does. Send {method:'...'} with one of: ${Object.keys(methods).join(', ')}`);
    const fields=methods[input.method],unknown=Object.keys(input).filter(k=>k!=='method'&&!fields.includes(k));
    if(unknown.length)fail('DEVELOPER_REQUEST_INVALID',`${input.method} does not take ${unknown.join(', ')}; it takes ${fields.join(', ')||'no fields'}`);
  }
  async function profile(input,run){
    const method=input.method==='profile'?'profile':input.method.replace('.','_');
    const sampling=input.method==='profile.start'?('sampling'in input?bool(input,'sampling'):false):undefined;
    const data=await core({method,...(sampling===undefined?{}:{sampling})});
    if(input.method==='profile.start'){host.profileWindow?.start(host.getStats()??{});run.changes=true;}
    if(input.method==='profile.stop'){host.profileWindow?.stop(host.getStats()??{});run.changes=true;}
    return {frame:data.counts_frame,runtime:data.performance,window:data.window,build:data.build,execution:data.execution??null,jobs:data.jobs??null,host_window:host.profileWindow?.read(host.getStats()??{})??null,publication:data.publication??null,backend:host.backendReport?.()??null,renderer:host.getStats(),paused:host.getPaused(),note:'renderer counters may use a different rolling window; bridge_ms includes WASM tick, not pure bridge cost'};
  }
  async function measureMemory(input,run){
    const command={method:input.method.replace('.','_')};
    if(input.method==='memory.sample'){
      if(typeof input.label!=='string'||!input.label.length||new TextEncoder().encode(input.label).length>160)fail('DEVELOPER_REQUEST_INVALID','label must be 1..160 UTF-8 bytes');
      command.label=input.label;command.collect='collect'in input?bool(input,'collect'):false;command.warmup='warmup'in input?bool(input,'warmup'):false;
    }
    run.changes=input.method!=='memory.report';return await core(command);
  }
  // What each method answers. `run` is this request: the failure that stopped the player, the diagnostics beside the
  // value, and whether it changes the game, set as soon as it may have so that an error then says so.
  const answers={
    describe(){return {version:1,start_with:'status',purposes,methods,schema:requestSchema,after_stop:AFTER_STOP,after_failed_start:WITHOUT_A_FRAME,limits:{step_frames:120,journal_entries:200},profiling:{start:'profile.start',read:'profile',stop:'profile.stop',paths:{vm:'window.vm',core_phases:'window.core_phases',execution:'execution',host_timeline:'host_window.timeline',function_samples:'window.functions',publication:'publication',jobs:'jobs'},join:'Core, VM, publication and host tick entries share world frame; host spans use performance.now milliseconds. Phase-only builds retain opt2 without VM callbacks and reject sampling=true. Check execution, capabilities and retained limits before drawing conclusions.',unsupported:['JS GC pauses','Rust allocation throughput','automatic full Luau GC duration (explicit memory.sample collection is measured)','verified display presentation']},semantics:'Requests are asynchronous and ordered. Mutations execute between ticks. After the player stops, every method but the after_stop ones fails with PLAYER_STOPPED and the original cause. A screenshot waits for images the frame still loads and says complete:false when parts are missing. Tool callbacks are Lua gameplay code; failures may leave changes. No arbitrary eval.'};},
    status(input,run){
      const s=host.getSnapshot()?.world??null,state=run.failure?'stopped':host.getPaused()?'paused':'running',rate=run.failure?null:host.getTickRate?.()??null;
      const value={state,frame:run.failure?.frame??s?.frame??null,cause:run.failure,failed_step:run.failure?null:failedStep,hint:hint(state,rate),ticks_per_second:rate,images:run.failure?null:host.getImages?.()??null,recovered_errors:s?.recovered_errors??null};
      if(!run.failure)run.diagnostics.push(...host.imageAdvice?.read()??[]);
      return value;
    },
    async jobs(){const data=await core({method:'profile'});return {runtime:data.jobs??null,host:host.backendReport?.().jobs??null,note:'Wall-clock diagnostics are excluded from deterministic state; results become visible no earlier than the next tick.'};},
    snapshot(){return core();},
    observations(){const s=host.getSnapshot();return {frame:s.world.frame,observations:s.world.observations,renderer:host.getStats(),paused:host.getPaused()};},
    async 'instances.transport'(input,run){
      if(!['json','memory'].includes(input.mode))fail('INSTANCE_TRANSPORT_INVALID','mode must be json or memory');
      if(host.setTransport){run.changes=true;await host.setTransport(input.mode);host.draw();return {mode:input.mode};}
      const m=host.module;if(!m._unone_web_set_instance_transport)fail('INSTANCE_TRANSPORT_UNAVAILABLE','Rebuild a player with the instance memory ABI');
      run.changes=true;const code=m._unone_web_set_instance_transport(input.mode==='memory'?1:0);
      const s=JSON.parse(new TextDecoder().decode(m.HEAPU8.slice(m._unone_web_observation_ptr(),m._unone_web_observation_ptr()+m._unone_web_observation_len())));
      if(code!==0)fail('INSTANCE_TRANSPORT_FAILED',JSON.stringify(s));host.acceptSnapshot(s);host.draw();return {mode:input.mode};
    },
    async screenshot(input,run){
      const max_width=input.max_width??1280,max_height=input.max_height??720;
      if(![max_width,max_height].every(v=>Number.isInteger(v)&&v>=16&&v<=2048))fail('DEVELOPER_REQUEST_INVALID','max_width/max_height must be integers 16..2048');
      const wait_ms=input.wait_ms??5000;
      if(!Number.isInteger(wait_ms)||wait_ms<0||wait_ms>30000)fail('DEVELOPER_REQUEST_INVALID','wait_ms must be an integer 0..30000');
      const value=await host.capture({max_width,max_height,wait_ms});
      if(failedStep)run.diagnostics.push({code:'LAST_STEP_FAILED',explanation:`This picture is from before the last step, which failed: ${headline(failedStep)}`});
      if(value.complete===false)run.diagnostics.push({code:'SCREENSHOT_INCOMPLETE',explanation:incomplete(value)});
      run.diagnostics.push(...host.imageAdvice?.news()??[]);
      return value;
    },
    hierarchy(){return {entities:host.getSnapshot().world.entities,ui:host.getSnapshot().world.ui??null,note:'Entities are flat roots: this runtime has no entity parenting contract.'};},
    assets(){return assetReader.assets();},
    images(){const fit=host.getImageFit?.();if(!fit)fail('IMAGE_FIT_UNAVAILABLE','Only the official WebGL renderer measures its images');return fit.report();},
    async 'asset.usages'(input){
      if(typeof input.id!=='string'||!input.id.trim()||input.id.length>1024)fail('DEVELOPER_REQUEST_INVALID','id must be a declared asset id or primary source path, 1..1024 characters');
      return await assetReader.usages(input.id);
    },
    async 'tools.list'(){return (await core({method:'tools'})).tools;},
    async console(input,run){return {game:run.failure?null:(await core()).logs,browser:telemetry.console(),retention:200,...(run.failure?{note:'The game trace went with the stopped runtime; browser keeps the page console, with the error that stopped it.'}:{})};},
    network(){return {resources:telemetry.network(),note:'Resource timings only; no request bodies/headers or arbitrary network interception. Zero transfer size may mean cache or restricted timing.'};},
    profile,'profile.start':profile,'profile.stop':profile,
    async memory(){const data=await core({method:'profile'});const wasm=host.backendReport?.().wasm_linear_bytes??host.module?.HEAPU8?.buffer.byteLength;return {luau_used_bytes:data.performance.luau_memory_bytes,native_process_rss_bytes:'unavailable',wasm_linear_bytes:wasm??'unavailable',js_heap:telemetry.heap()??'unavailable',gpu_memory_bytes:'unavailable',renderer:host.getStats(),note:'WASM capacity is not live allocation; renderer counters are not GPU byte usage. Unavailable values are reported explicitly.'};},
    'memory.sample':measureMemory,'memory.report':measureMemory,'memory.reset':measureMemory,
    journal(){return {events:journal};},
    async pause(input,run){run.changes=true;await host.setPaused(bool(input,'paused'));host.releaseInput();return {paused:host.getPaused()};},
    async step(input,run){
      if(!host.getPaused())fail('PAUSE_REQUIRED','Pause the player before stepping frames');
      const count=input.count??1;if(!Number.isInteger(count)||count<1||count>120)fail('DEVELOPER_REQUEST_INVALID','count must be 1..120');
      run.changes=true;for(let i=0;i<count;i++)await host.tick();failedStep=null;host.draw();return host.getSnapshot();
    },
    input(input,run){if(!input.frame||typeof input.frame!=='object')fail('DEVELOPER_REQUEST_INVALID','frame is required');run.changes=true;host.queueInput(input.frame);return {queued:true,semantics:'Consumed once on the next simulation tick'};},
    bloom(input,run){run.changes=true;host.setBloom(bool(input,'enabled'));host.draw();return {enabled:input.enabled};},
    async restart(input,run){if(!host.restart)fail('RESTART_UNAVAILABLE','This host does not expose project restart');run.changes=true;await host.restart();failedStep=null;return {frame:host.getSnapshot().world.frame,semantics:'Reload project from assets and restore latest save; not script hot reload'};},
    async 'tools.invoke'(input,run){
      if(typeof input.id!=='string')fail('DEVELOPER_REQUEST_INVALID','id is missing: pass the id of a control that tools.list returned');
      if(!Number.isSafeInteger(input.revision)||input.revision<0)fail('DEVELOPER_REQUEST_INVALID','revision is missing: pass the revision number that tools.list returned beside the controls');
      if('value'in input&&typeof input.value!=='boolean')fail('DEVELOPER_REQUEST_INVALID','value is only for a checkbox, and is true or false');
      run.changes=true;const data=await core({method:'invoke',id:input.id,revision:input.revision,...('value'in input?{value:input.value}:{})});
      host.acceptSnapshot(data.observation);host.draw();
      return {frame:host.getSnapshot()?.world?.frame??null,tools:data.tools,next:'The tool ran. What it asks the game to do shows after the next tick: step, then look.'};
    },
  };
  // What a request that threw answers, once the game is shown as it is now.
  async function refusal(error,input,run){
    // A tool that was never started changed nothing.
    if((error.facts??describeFailure(error).facts)?.callback_started===false)run.changes=false;
    if(run.changes){try{host.acceptSnapshot((await core()).observation);host.draw();}catch{}}
    // An operation that stops the player (a step that ticks into a script error) reports that stop.
    const stopped=error.code==='PLAYER_STOPPED'?null:host.getFailure?.()??null;if(stopped)error=stoppedError(stopped);
    // A script error thrown by step or restart arrives as the engine's JSON result: name its code, file and line instead.
    if(run.changes&&input.method==='step'&&!stopped)failedStep=describeFailure(error,host.getSnapshot()?.world?.frame??null);
    if(!error.code){const failure=describeFailure(error,host.getSnapshot()?.world?.frame??null);if(failure.code!=='PLAYER_ERROR'){const {code,explanation,facts,...where}=failure;error={code,message:explanation,facts:{...where,...facts}};}}
    return {ok:false,value:null,diagnostics:[{code:error.code??'DEVELOPER_REQUEST_FAILED',explanation:error.message,...(error.facts?{facts:error.facts}:{})}],effects:run.changes?[{kind:'inspect_state_before_retry',reason:input.method==='step'?'The tick may have run in part, so Luau variables may have changed; the frame, pictures and observations are still from before it. Reload the page for a clean start.':'An operation may have partially changed game state.'}]:[]};
  }
  async function request(input){
    const run={failure:null,diagnostics:[],changes:false};
    try {
      check(input);
      run.failure=host.getFailure?.()??null;
      const answering=host.getSnapshot()?AFTER_STOP:WITHOUT_A_FRAME;
      if(run.failure&&!answering.includes(input.method))throw stoppedError(run.failure,answering);
      const value=await answers[input.method](input,run);
      const result=clone({ok:true,value,diagnostics:run.diagnostics,effects:run.changes?[{kind:'developer_operation',method:input.method}]:[]});
      if(run.changes)record(input,result);return result;
    }catch(error){
      const result=await refusal(error,input,run);
      record(input&&typeof input==='object'?input:{method:String(input)},result);return result;
    }
  }
  let tail=Promise.resolve(),pending=0;return Object.freeze({request(input){if(pending>=32)return Promise.resolve({ok:false,value:null,diagnostics:[{code:'DEVELOPER_QUEUE_FULL',explanation:'Wait for outstanding requests'}],effects:[]});pending++;const result=tail.then(()=>request(input));tail=result.catch(()=>{});return result.finally(()=>pending--);}});
}

import {createDeveloperAPI,describeFailure,requestSchema,stoppedError} from './api.js';
import {mountPanel} from './panel.js';
import {createImageAdvice} from './image-advice.js';

export function createDeveloper({panel=mountPanel}={}){
  const messages=[],resources=[];
  const retain=(list,item)=>{list.push(item);if(list.length>200)list.shift();};
  // An Error's own fields are not enumerable, so JSON would say {}.
  const errorText=error=>{const {code,explanation}=describeFailure(error);return code==='PLAYER_ERROR'?error.stack??String(error):`${code}: ${explanation}`;};
  const text=value=>{try{return (value instanceof Error?errorText(value):typeof value==='string'?value:JSON.stringify(value)).slice(0,4096);}catch{return String(value).slice(0,4096);}};
  for(const level of ['log','info','warn','error']){
    const original=console[level].bind(console);
    console[level]=(...args)=>{retain(messages,{level,message:args.map(text).join(' ').slice(0,8192),time_ms:performance.now()});original(...args);};
  }
  window.addEventListener('error',event=>retain(messages,{level:'error',message:event.message??'Resource failed: '+(event.target?.src??event.target?.href??'unknown'),source:event.filename??null,time_ms:performance.now()}),true);
  window.addEventListener('unhandledrejection',event=>retain(messages,{level:'error',message:text(event.reason),time_ms:performance.now()}));
  const observer=new PerformanceObserver(list=>{for(const r of list.getEntries())retain(resources,{url:r.name,initiator:r.initiatorType,duration_ms:r.duration,transfer_bytes:r.transferSize,encoded_bytes:r.encodedBodySize,decoded_bytes:r.decodedBodySize,status:Number.isFinite(r.responseStatus)&&r.responseStatus!==0?r.responseStatus:null});});
  observer.observe({type:'resource',buffered:true});
  let api=null,failure=null;
  // The first frame waits for the browser to draw the page, which it does not do for a hidden one. Until then there is
  // no API to ask, so the startup screen and the console say it.
  if(globalThis.requestAnimationFrame){
    const why='The browser is not drawing this page, most likely because it is hidden, and the first frame waits for it. Bring the page to the front, or take a browser screenshot of it.';
    let waiting=false,checks=0;
    const watch=setInterval(()=>{
      if(api){clearInterval(watch);return;}
      if(!waiting){waiting=true;checks=0;requestAnimationFrame(()=>{waiting=false;});return;}
      if(++checks<5)return;
      if(checks===5)console.warn('UNONE_PAGE_NOT_DRAWN: '+why);
      const label=document.querySelector('.unone-startup-label');if(label&&label.textContent!==why)label.textContent=why;
    },400);
  }
  // window.unoneDeveloper appears when the game runs, or when it failed to start: its presence means a request gets an answer.
  function expose(host){
    host.getFailure=()=>failure;
    api=createDeveloperAPI(host,{console:()=>messages,network:()=>resources,heap:()=>performance.memory?{used_bytes:performance.memory.usedJSHeapSize,total_bytes:performance.memory.totalJSHeapSize,limit_bytes:performance.memory.jsHeapSizeLimit}:null});
    Object.defineProperty(window,'unoneDeveloper',{value:api,configurable:false,writable:false});
  }
  return {
   // The player's own stop handler: the first error is the cause, whatever fails afterwards.
   failed(error,frame){failure??=describeFailure(error,frame);if(!api)expose({getSnapshot:()=>null,getPaused:()=>false});},
   connect(host){
    // The images world and UI draws asked for and do not have, by asset id. One both use is listed once.
    host.getImages=()=>{
      const ui=host.getUiReport(),reasons=new Map((ui.diagnostics??[]).map(d=>[d.asset,d.message])),loading=new Set(),failed=new Map();
      for(const {id,state} of ui.assets??[])if(state==='loading')loading.add(id);else if(state==='failed')failed.set(id,String(reasons.get(id)??'UI image failed'));
      const world=host.getRendererImages();
      for(const id of world?.loading??[])loading.add(id);
      for(const {id,error} of world?.failed??[])failed.set(id,error);
      return {loading:[...loading],failed:[...failed].map(([id,error])=>({id,error}))};
    };
    // Ticks per second over the last two seconds of running. A page the browser is not showing gets few animation
    // frames, so a second of waiting there may pass only a few ticks.
    const ticks=[];
    const sample=()=>{
      const frame=host.getSnapshot()?.world?.frame,time=performance.now();
      if(failure||host.getPaused()||!Number.isFinite(frame)||frame<(ticks.at(-1)?.frame??0))ticks.length=0;
      if(!failure&&!host.getPaused()&&Number.isFinite(frame))ticks.push({time,frame});
      while(ticks.length>2&&time-ticks[1].time>=2000)ticks.shift();
    };
    setInterval(sample,250).unref?.();
    host.imageAdvice=createImageAdvice({getImageFit:()=>failure?null:host.getImageFit?.()??null,warn:text=>console.warn(text)});
    host.imageAdvice.poll();setInterval(()=>host.imageAdvice.poll(),5000).unref?.();
    host.getTickRate=()=>{
      sample();
      const first=ticks[0],last=ticks.at(-1),elapsed=last?last.time-first.time:0;
      return elapsed>=500?Math.round((last.frame-first.frame)/elapsed*1000):null;
    };
    host.capture=async({max_width,max_height,wait_ms})=>{
      // A frame that asks for an image it does not have yet draws without it. Draw again as images arrive, so a
      // picture of an effect's first frame shows the effect; stop early when all that is missing failed to load.
      const began=performance.now(),waited=()=>performance.now()-began;
      let outcome=host.draw(),images=host.getImages();
      while(outcome?.status!=='completed'&&waited()<wait_ms&&(images.loading.length||!images.failed.length)){
        await new Promise(done=>setTimeout(done,16));
        if(failure)throw stoppedError(failure);
        outcome=host.draw();images=host.getImages();
      }
      const waited_ms=Math.round(waited()),complete=outcome?.status==='completed';
      // Read back immediately after drawing: no permanent preserveDrawingBuffer or per-frame readback.
      const canvas=document.querySelector('#game'),output=document.createElement('canvas');
      const scale=Math.min(1,max_width/canvas.width,max_height/canvas.height);
      output.width=Math.max(1,Math.floor(canvas.width*scale));output.height=Math.max(1,Math.floor(canvas.height*scale));
      const context=output.getContext('2d');if(!context)throw new Error('CAPTURE_UNAVAILABLE: 2D canvas context unavailable');
      context.drawImage(canvas,0,0,output.width,output.height);
      const snapshot=host.getSnapshot();
      return {host:'web',mime_type:'image/png',width:output.width,height:output.height,frame:snapshot.world.frame,observation_digest:snapshot.observation_digest,data_url:output.toDataURL('image/png'),complete,waited_ms,images,scope:'game_viewport',includes_ui:host.getUiReport().backend==='three.js',source:'web_renderer',note:'The game canvas with its post-processing, and the game UI when includes_ui is true. Excludes page elements such as the developer panel. Takes no simulation tick; a game that is not paused keeps running while images load.'};
    };
    expose(host);
    const context=document.modelContext??navigator.modelContext;
    if(context?.registerTool){Promise.resolve(context.registerTool({name:'unone_developer_request',description:'Inspect this running Unone development player or invoke its registered Lua test tools. Call status first, describe for methods and tools.list for game tool IDs. Mutations affect this local game only.',inputSchema:requestSchema,execute:async request=>JSON.stringify(await api.request(request))})).catch(error=>console.warn('WebMCP registration unavailable',error.message));}
    panel(api);
  }};
}

// The factory sees only the reader and a generation-scoped availability
// callback. A replaced renderer cannot address new frames, publish stale
// restoration events or hold the input clock open.
function controls(renderer,current) {
  const api={};
  // The host can resize or observe the surface but has no draw/dispose handle.
  for(const key of ['metrics','ready','images','overlayReady','pixelRatio','setPixelRatio',
    'isPresentationAvailable','subscribePresentation','animates','setBloom','setAO','resetMeasurements']){
    if(typeof renderer[key]==='function')api[key]=(...args)=>{
      if(!current())throw Error('RENDER_SURFACE_RETIRED');
      return renderer[key](...args);
    };
  }
  for(const key of ['ui','uiCanvas','imageFit','spriteResources','startupPresentation','backend']){
    Object.defineProperty(api,key,{get:()=>current()?renderer[key]:undefined});
  }
  return Object.freeze(api);
}
const cancelled=()=>Object.assign(Error('RENDER_SURFACE_CLOSED'),{name:'AbortError'});
export function createRenderSurface({createReader,create,attach,detach,dispose,available,recovery}) {
  let live=null,pending=null,closed=false,epoch=0;
  // A slow restore does not prove the context is dead. Keep it registered
  // until a different WebGL canvas can present the same publication.
  let standby=null,tried=null,display=null;
  function cancelStandby(){
    const job=standby;
    if(!job)return;
    standby=null;
    clearTimeout(job.timer);
    job.abort.abort();
    if(job.raf!=null)cancelAnimationFrame(job.raf);
    job.reader?.close();
    try{if(job.target)dispose(job.target,false);}
    catch(error){console.warn('WEBGL_STANDBY_DISPOSE',error);}
    finally{job.canvas?.remove();}
  }
  function checkRecovery(){
    if(!recovery)return;
    if(closed||!live||live.ready()||!recovery.allowed()){
      // Going into the background interrupts the trial. We can still try
      // when visible again, but a failed allocation must not loop.
      if(standby||live?.ready())tried=null;
      cancelStandby();
      return;
    }
    if(standby||tried===live)return;
    const job=standby={old:live,abort:new AbortController()};
    job.timer=setTimeout(()=>prepareStandby(job),recovery.delayMs??5000);
  }
  function changed(value){
    available(value);
    checkRecovery();
  }
  async function prepareStandby(job){
    let old=job.old;
    const valid=()=>job===standby && !closed && old===live && !old.ready() && recovery.allowed();
    if(!valid()){if(standby===job)cancelStandby();return;}
    tried=old;
    let token=null,ready=true;
    const current=()=>!closed&&token===epoch;
    const notify=value=>{ready=value;if(current())changed(value);};
    const abandon=error=>{
      if(standby!==job)return;
      cancelStandby();
      recovery.failed?.(error);
    };
    job.timer=setTimeout(()=>abandon(Error('WEBGL_STANDBY_TIMEOUT')),recovery.timeoutMs??12000);
    try{
      job.canvas=recovery.open();
      const reader=job.reader=createReader();
      const target=await create(reader.memory,notify,current,job.canvas,job.abort.signal);
      if(standby!==job){dispose(target,false);return;}
      job.target=target;
      if(!valid()){cancelStandby();return;}
      // One handle from the first trial paint on: what the host prepares through it is still there after the handoff.
      const handle=controls(target,()=>standby===job||current());
      const paint=()=>{
        if(standby!==job)return;
        job.raf=null;
        if(!valid()){cancelStandby();return;}
        try{
          if(!ready||target.isPresentationAvailable?.()===false)throw Error('WEBGL_STANDBY_UNAVAILABLE');
          const complete=reader.submit(true,frame=>{
            recovery.prepare?.(handle);
            const world=target.draw(frame,{paced:false});
            if(!recovery.preview(frame,handle,world))return false;
            return !target.drawOverlay?.(frame)?.skipped;
          });
          if(!complete){job.raf=requestAnimationFrame(paint);return;}
          if(!valid()||!ready||target.isPresentationAvailable?.()===false){
            abandon(Error('WEBGL_STANDBY_STALE'));return;
          }
        }catch(error){abandon(error);return;}
        // Synchronous handoff. Neither trial actions nor late notifications
        // from the original surface are valid across this boundary.
        standby=null;clearTimeout(job.timer);
        token=++epoch;
        const previous=display;
        const waiting=old.wait;old.wait=null;
        try{release(false);}catch(error){console.warn('WEBGL_RETIRED_SURFACE',error);}
        job.old=old=null;
        display=job.canvas;
        live={reader,renderer:target,current,ready:()=>ready,wait:waiting};
        try{
          attach(handle);
          recovery.show(display);
          previous?.remove();
          changed(true);
        }catch(error){recovery.fatal(error);}
      };
      job.raf=requestAnimationFrame(paint);
    }catch(error){abandon(error);}
  }
  function release(keepSurface) {
    cancelStandby();
    tried=null;
    const old=live;
    live=null;
    if (!old) return;
    old.wait?.reject(cancelled());
    old.reader.close();
    try {detach();}
    finally {dispose(old.renderer,keepSurface);}
  }
  async function mount(replace,retry=false) {
    const token=++epoch;
    if (replace) {
      available(false);
      release(true);
    }
    const reader=createReader();
    let ready=true;
    function onSurfaceChange(value) {
      if (closed || token!==epoch) return;
      ready=value;
      if (live) changed(value);
    }
    let renderer;
    try {
      const current=()=>!closed && epoch===token;
      try {
        renderer=await create(reader.memory,onSurfaceChange,current,display);
      } catch (error) {
        // Only a replacement can have a retired renderer and a retained
        // canvas. Revoke its callbacks before a fresh construction attempt.
        if (!replace || !current() || error?.name==='AbortError') throw error;
        reader.close();
        return mount(false,true);
      }
      if (closed || token!==epoch) {
        dispose(renderer,false);
        throw cancelled();
      }
      const slot={reader,renderer,current,ready:()=>ready};
      live=slot;
      attach(controls(renderer,current));
      if (replace || retry) {
        // A mounted renderer may still be loading its first images and programs.
        const presented=new Promise((resolve,reject)=>{slot.wait={resolve,reject};});
        changed(ready);
        await presented;
      } else if (!ready) changed(false);
    } catch (error) {
      if (token===epoch) epoch++;
      if (live?.reader===reader) release(false);
      else reader.close();
      throw error;
    }
  }
  function install(replace) {
    if (closed) return Promise.reject(Error('RENDER_SURFACE_CLOSED'));
    if (pending) return pending;
    if (Boolean(live)!==replace) return Promise.reject(Error('RENDER_SURFACE_STATE'));
    pending=mount(replace).finally(()=>{pending=null;});
    return pending;
  }
  return Object.freeze({
    start:()=>install(false),checkRecovery,
    rebuild:()=>install(true),
    submit(snap,draw) {
      if (!live) return;
      const slot=live;
      return slot.reader.submit(snap,frame=>{
        let open=true;
        // A submission can only draw the frame owned by this reader. Even
        // retaining the command and its matching frame cannot extend its scope.
        function command(name) {
          if(typeof slot.renderer[name]!=='function')return undefined;
          return (input,options)=>{
            if(!open||!slot.current()||input!==frame)throw Error('RENDER_FRAME_NOT_OWNED');
            return slot.renderer[name](input,options);
          };
        }
        const result=(()=>{
          try{return draw({draw:command('draw'),drawOverlay:command('drawOverlay')},frame);}
          finally{open=false;}
        })();
        if(slot.wait && result?.status==='completed' && slot.current() && slot.ready()
          && slot.renderer.isPresentationAvailable?.()!==false && slot.ready() && slot.current()){
          slot.wait.resolve();slot.wait=null;
        }
        return result;
      });
    },
    close() {
      if (closed) return;
      closed=true;epoch++;
      try{release(false);}finally{display?.remove();display=null;tried=null;}
    },
  });
}

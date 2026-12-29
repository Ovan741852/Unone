// The factory sees only the reader and a generation-scoped availability
// callback. A replaced renderer cannot address new frames, publish stale
// restoration events or hold the input clock open.
function controls(renderer,current) {
  const api={};
  // The host can resize or observe the surface but has no draw/dispose handle.
  for(const key of ['metrics','ready','images','overlayReady','pixelRatio','setPixelRatio',
    'isPresentationAvailable','subscribePresentation','setBloom','setAO','resetMeasurements']){
    if(typeof renderer[key]==='function')api[key]=(...args)=>{
      if(!current())throw Error('RENDER_SURFACE_RETIRED');
      return renderer[key](...args);
    };
  }
  for(const key of ['ui','imageFit','spriteResources','startupPresentation','backend']){
    Object.defineProperty(api,key,{get:()=>current()?renderer[key]:undefined});
  }
  return Object.freeze(api);
}
const cancelled=()=>Object.assign(Error('RENDER_SURFACE_CLOSED'),{name:'AbortError'});
export function createRenderSurface({createReader,create,attach,detach,dispose,available}) {
  let live=null,pending=null,closed=false,epoch=0;
  function release(keepSurface) {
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
      if (live) available(value);
    }
    let renderer;
    try {
      const current=()=>!closed && epoch===token;
      try {
        renderer=await create(reader.memory,onSurfaceChange,current);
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
        available(ready);
        await presented;
      } else if (!ready) available(false);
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
    start:()=>install(false),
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
      release(false);
    },
  });
}

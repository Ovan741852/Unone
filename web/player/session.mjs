// The running game as the page knows it: its runtime, and the newest state it published.

/**
 * `host` is the page's own code (host.js). `sprites` and `groups` give the hosts of managed sprites and of picture
 * groups that are there now: both hear of every state. `errorReporter` tells the page of script errors the game went on after.
 */
export function createSession({host,errorReporter,completion,clock,sprites,groups}){
 let backend=null,world=null,snapshot,resourcePlan;
 // `superseded`: a later tick of the same command already replaced this one's packed bytes, so it is not interpolated.
 function accept(value,{reset=false,newSession=false,superseded=false}={}){
  if(!value?.world)throw Error('HOST_SNAPSHOT_INVALID');
  snapshot=value;
  host.update?.(value.world.observations);errorReporter.accept(value.world);
  if(newSession){sprites()?.reset();resourcePlan=undefined;groups()?.reset();}
  resourcePlan=snapshot.sprite_resource_plan??resourcePlan;
  sprites()?.acceptSnapshot(snapshot);groups()?.acceptSnapshot(snapshot);
  completion.accept(snapshot,newSession,clock.dropped??0);
  if(!superseded){world.publish(value,batch=>backend.memory(batch),{reset,newSession});clock.redraw();}
 }
 return {
  /** `renderWorld` is what renderers read of this session (render-world.mjs). */
  open(runtime,renderWorld){backend=runtime;world=renderWorld;},
  accept,
  /**
   * Asks the runtime. An answer with a world in it is given to `accept` in the very continuation it arrives in: after one
   * more wait a newer state may have been accepted, and this one would replace it.
   */
  request:(...args)=>backend.request(...args),
  get snapshot(){return snapshot;},
  get running(){return Boolean(snapshot&&backend);},
  get kind(){return backend?.kind;},
  /** What the runtime measured of itself, null before there is one. */
  report:()=>backend?.report()??null,
  interpolation:()=>world.report(),
  createReader:()=>world.createReader(),
  /** The next frame shows the newest state itself, nothing between two of them. */
  snap(){world.snap();},
  // Core sends the plan of managed sprite resources only when it changes, so a renderer made later starts from the last one.
  startingState:()=>({world:snapshot.world,sprite_resource_plan:resourcePlan}),
  async developer(request){
   const value=await backend.request({kind:'developer',request});
   if(value.observation)accept(value.observation,{reset:request.method==='invoke'});
   return value;
  },
  async setTransport(mode){accept(await backend.request({kind:'transport',mode}),{reset:true});},
  close(){backend?.close();},
 };
}

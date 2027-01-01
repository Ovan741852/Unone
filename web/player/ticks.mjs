// A command of ticks as one transaction: what it takes from the host, the runtime's answer, and what the answer changes.

/**
 * `groups` and `audio` give the hosts that are there now; `save` keeps the save of a state. `profileWindow` is the
 * development page's own (shared/profile-window.js), null in an export.
 */
export function createTicks({session,screen,controls,away,completion,profile,profileWindow=null,groups,audio,save}){
 let flight=null,commandMs=0;

 // What one tick takes from the host. The resource receipts go with a command's first tick and are acknowledged once.
 function take(first){
  const {frame:held,live,consumed}=controls.take(),visibility=away.take();
  const frame=visibility?{...held,visibility}:held;
  const sprites=first?screen.sprites?.leaseInput(frame,{live}):null;
  const pictures=first?groups()?.leaseInput(sprites?.frame??frame,{live}):null;
  return {input:pictures?.frame??sprites?.frame??frame,consumed,sprites:sprites?.token,pictures:pictures?.token};
 }
 // Gives the runtime's own promise: another command may be answered right after this one, and whoever asked for that
 // accepts it at once. One more wait here and the older state would be accepted over the newer.
 const send=(ticks,presenting,span,acceptAfter)=>session.request(ticks.length===1
  ?{kind:'tick',input:ticks[0].input,presenting}
  :{kind:'ticks',ticks:ticks.map(({input},i)=>({input,presenting:presenting&&i+1===ticks.length}))},span?.id,acceptAfter);
 function commit(first,answer){
  controls.commit(answer.world?.physical_input_receipt);
  screen.sprites?.commitInput(first.sprites);groups()?.commitInput(first.pictures);
 }
 // Every state reaches the page's hosts; only the last one's bytes are drawn.
 function accept(state,superseded,consumed,span,began){
  session.accept(state,{superseded});
  const accepted=performance.now();commandMs=accepted-began;
  if(consumed)completion.acceptInput?.(consumed.at,state?.world?.frame,consumed.delivered);
  profile.mark(span,'accept_snapshot');
  audio()?.sync(state.world);
  profile.mark(span,'audio_sync');
  controls.syncNetwork(state.world);
  save(state);
  profile.mark(span,'save_persist');
  return accepted;
 }
 async function advance(span,presenting,count,acceptAfter){
  const began=performance.now(),ticks=[];
  for(let i=0;i<count;i++)ticks.push(take(i===0));
  const taken=performance.now();
  profile.mark(span,'input_consume');
  let states;
  // Receipts are committed before any state is accepted.
  try{states=[await send(ticks,presenting,span,acceptAfter)].flat();commit(ticks[0],states[0]);}
  catch(error){controls.terminate(String(error.message??error));throw error;}
  const answered=performance.now();
  profile.mark(span,'backend_request');
  profile.set(span,()=>({command:profile.sourceOf(states.at(-1)),snapshot_frame:states.at(-1)?.world?.frame??null}));
  let accepted=answered;
  states.forEach((state,i)=>{accepted=accept(state,i+1<count,ticks[i].consumed,span,began);});
  const ended=performance.now();
  profileWindow?.tick({frame:session.snapshot.world?.frame??session.snapshot.frame,start_ms:began,end_ms:ended,
   input_ms:taken-began,wasm_tick_publish_ms:answered-taken,decode_ms:accepted-answered,post_tick_ms:ended-accepted});
 }
 return {
  /**
   * Runs `count` ticks as one command; only its last one presents. `acceptAfter`: a promise its result waits for
   * before it is accepted. Asked while one runs, it shares that one.
   */
  run(presenting,count=1,acceptAfter){
   if(flight){profile.joined();return flight;}
   flight=profile.update(span=>advance(span,presenting!==false,count,acceptAfter)).finally(()=>{flight=null;});
   return flight;
  },
  /** Resolves when no command runs. */
  settled:async()=>{await flight;},
  /** From the start of the last command to the acceptance of its last state. */
  get commandMs(){return commandMs;},
 };
}

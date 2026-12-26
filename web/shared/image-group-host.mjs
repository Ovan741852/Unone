// Applies the game's api.assets.imageGroups requests to the official player's
// image group manager (the same broker, plan, budget and epochs as
// window.unonePlayerAssets) and reports each requested group's state back as
// recorded presentation input. Only names and scalar rows cross into Core.
// A group's sounds are held by the audio host; both parts make one receipt.
const MAX_GROUPS=128,MAX_HELD_SELECTORS=4096,MAX_RECEIPTS=128,MAX_NAME_BYTES=128,MAX_ERROR_CHARS=1024;
const encoder=new TextEncoder();
const validName=name=>typeof name==='string'&&name.length>0&&encoder.encode(name).length<=MAX_NAME_BYTES;
const message=error=>String(error?.message??error).slice(0,MAX_ERROR_CHARS)||'IMAGE_ASSET_GROUP_FAILED';
const count=value=>Number.isSafeInteger(value)&&value>=0?value:0;

export function createImageGroupHost({getGroups,streamable=[],sounds={},startup=[],getAudio=()=>null,fetchBundle}={}){
 if(typeof getGroups!=='function')throw Error('IMAGE_GROUP_HOST_INVALID');
 const streamIds=new Set(streamable);
 let revision=-1,closed=false,issued=0;
 // held: what this host asked the manager to hold for the game. Groups that
 // page code holds through window.unonePlayerAssets are never unloaded here.
 const owner=Symbol('game'),held=new Map(),failures=new Map(),reported=new Map(),admitted=new Map();
 const soundsOf=name=>Object.hasOwn(sounds,name)?sounds[name]:[];
 // The audio host starts after the game; it takes the current set whenever it is there.
 let heardBy=null,heldSounds='';
 function holdSounds(){
  const audio=getAudio();if(!audio?.holdSounds||!Object.keys(sounds).length)return;
  const names=[...new Set([...startup,...held.keys()])],key=JSON.stringify(names);
  if(audio===heardBy&&key===heldSounds)return;
  heardBy=audio;heldSounds=key;audio.holdSounds(names.flatMap(soundsOf));
 }
 function withSounds(name,value){
  const ids=soundsOf(name);if(!ids.length)return value;
  const now=getAudio()?.soundStatus?.(ids)??{ready:0,bytes:0,error:null};
  value={...value,total:value.total+ids.length,ready:value.ready+now.ready,bytes:value.bytes+now.bytes};
  if(value.state==='error')return value;
  if(now.error)return {...value,state:'error',error:message(now.error)};
  return value.state==='ready'&&now.ready<ids.length?{...value,state:'loading'}:value;
 }
 function claims(){const groups=getGroups();return groups?.forOwner?.(owner)??groups;}
 function acceptPlan(plan){
  if(closed||plan===undefined)return;
  if(!plan||typeof plan!=='object'||!Number.isSafeInteger(plan.revision)||plan.revision<0||Object.keys(plan).some(key=>!['revision','groups','retries','fetch'].includes(key))
   ||!plan.groups||typeof plan.groups!=='object'||Array.isArray(plan.groups))throw Error('IMAGE_GROUP_PLAN_INVALID');
  const wanted=Object.entries(plan.groups);
  const retries=plan.retries===undefined?[]:plan.retries;
  if(!Array.isArray(retries)||retries.length>wanted.length||retries.some(name=>typeof name!=='string'||!Object.hasOwn(plan.groups,name)))throw Error('IMAGE_GROUP_PLAN_INVALID');
  const retrySet=new Set(retries);
  if(retrySet.size!==retries.length||wanted.length>MAX_HELD_SELECTORS||
     wanted.filter(([name])=>!streamIds.has(name)).length>MAX_GROUPS||
     wanted.some(([name,mode])=>(!streamIds.has(name)&&!validName(name))||(mode!=='preload'&&mode!=='load')))throw Error('IMAGE_GROUP_PLAN_INVALID');
  if(plan.fetch!==undefined&&(!Array.isArray(plan.fetch)||plan.fetch.length>MAX_GROUPS||plan.fetch.some(name=>!validName(name))))throw Error('IMAGE_GROUP_PLAN_INVALID');
  if(plan.revision<=revision)return;
  revision=plan.revision;
  const groups=claims();
  for(const [name,mode]of wanted){
   const retry=retrySet.has(name);
   if(held.get(name)===mode&&!retry)continue;
   reported.set(name,{});
   if(retry)admitted.delete(name);
   held.set(name,mode);failures.delete(name);
   if(retry)getAudio()?.retrySounds?.(soundsOf(name));
   try{
    if(!groups)throw Error('IMAGE_ASSET_GROUPS_NOT_READY');
    // Rejections land in the manager's own row (error/unloaded); keep them handled.
    groups[mode](name)?.catch?.(()=>{});
   }catch(error){failures.set(name,message(error));}
  }
  for(const name of [...held.keys()])if(!Object.hasOwn(plan.groups,name)){
   held.delete(name);failures.delete(name);
   let total=admitted.get(name)?.total??0;
   try{const row=groups?.unload(name);if(row)total=count(row.total)+soundsOf(name).length;}catch{}
   // The physical group can stay ready for another owner. Only our own release is recorded in Core input.
   reported.set(name,{released:{name,state:'unloaded',total:count(total),ready:0,bytes:0}});
  }
  holdSounds();
  for(const name of plan.fetch??[])fetchBundle?.(name);
 }
 function receipt(name){
  const failed=failures.get(name);
  if(failed!==undefined)return {name,state:'error',total:0,ready:0,bytes:0,error:failed};
  let row;
  try{row=getGroups()?.status(name);}catch(error){return {name,state:'error',total:0,ready:0,bytes:0,error:message(error)};}
  if(!row)return null;
  // The manager keeps its ready count after an unload; only held images are ready.
  const total=count(row.total),value={name,state:row.state,total,ready:Math.min(count(row.ready),count(row.held),total),bytes:count(row.reserved_bytes_estimate)};
  if(row.state==='error'&&row.error)value.error=message(row.error);
  return withSounds(name,value);
 }
 // Reports go out only while live browser input owns the tick; a manual or
 // replayed frame stays authoritative.
 function leaseInput(frame,{live=true}={}){
  if(closed||!live)return {frame,token:null};
  if(frame.presentation_resources?.image_groups!==undefined)throw Error('IMAGE_GROUP_INPUT_OWNERSHIP');
  holdSounds();
  if(!reported.size)return {frame,token:null};
  const changed=[];
  for(const [name,change] of reported){
   const value=change.released??receipt(name);if(!value)continue;
   const previous=admitted.get(name);
   if(!change.released&&previous&&previous.state===value.state&&previous.total===value.total&&previous.ready===value.ready&&previous.bytes===value.bytes&&previous.error===value.error)continue;
   changed.push({name,change,value,order:++issued});if(changed.length===MAX_RECEIPTS)break;
  }
  if(!changed.length)return {frame,token:null};
  return {frame:{...frame,presentation_resources:{...frame.presentation_resources,image_groups:changed.map(entry=>entry.value)}},token:changed};
 }
 function commitInput(token){
  if(!token||closed)return;
  for(const {name,change,value,order} of token){
   if(reported.get(name)!==change||order<=(change.acked??0))continue;
   change.acked=order;
   if(change.released){reported.delete(name);admitted.delete(name);}
   else {
    admitted.set(name,value);
    // A full batch can span ticks. Put acknowledged entries behind pending ones.
    if(reported.size>MAX_RECEIPTS){reported.delete(name);reported.set(name,change);}
   }
  }
 }
 function reset(){
  const groups=claims();
  for(const name of held.keys())try{groups?.unload(name);}catch{}
  held.clear();failures.clear();reported.clear();admitted.clear();revision=-1;holdSounds();
 }
 return Object.freeze({
  acceptSnapshot(snapshot){if(!closed)acceptPlan(snapshot?.image_group_plan);},
  leaseInput,commitInput,reset,
  busy(){for(const name of held.keys())if(!admitted.has(name)||admitted.get(name).state==='loading')return true;return false;},
  close(){if(closed)return;reset();closed=true;},
  report:()=>Object.freeze({closed,revision,held:held.size,reported:reported.size,failures:failures.size}),
 });
}

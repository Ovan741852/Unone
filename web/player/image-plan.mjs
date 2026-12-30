// The pictures an export says a game needs before it starts, and whether they are there.
import {IMAGE_PRELOAD_PLAN_MAX_BYTES,validateImagePreloadPlan} from '../shared/asset-encoding.js';
import {startupCancelled} from '../shared/startup-presentation.mjs';
import {content} from './content.mjs';

/** The plan named by the page, checked against the catalog; null without one. */
export async function readImagePreloadPlan(catalog,signal){
 const declarations=document.querySelectorAll('meta[name="unone-image-assets"]');
 if(declarations.length===0)return null;
 if(declarations.length!==1||declarations[0].getAttribute('content')!=='content/image-assets.json')throw Error('IMAGE_PRELOAD_PLAN_META_INVALID');
 if(signal.aborted)throw startupCancelled();
 const response=await content('content/image-assets.json',{signal});
 if(!response.ok)throw Error(`IMAGE_PRELOAD_PLAN_LOAD_FAILED: ${response.status}`);
 if(!response.body?.getReader)throw Error('IMAGE_PRELOAD_PLAN_STREAM_REQUIRED');
 const bytes=await readBounded(response.body.getReader());
 if(signal.aborted)throw startupCancelled();
 let plan;
 try{plan=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(bytes));}
 catch(error){throw Error(`IMAGE_PRELOAD_PLAN_JSON_INVALID: ${String(error.message??error)}`);}
 return validateImagePreloadPlan(plan,catalog);
}

// One bounded buffer also bounds metadata when a stream uses tiny chunks.
async function readBounded(reader){
 const bytes=new Uint8Array(IMAGE_PRELOAD_PLAN_MAX_BYTES);
 let size=0,complete=false;
 try{
  for(;;){
   const next=await reader.read();
   if(next.done){complete=true;break;}
   const nextSize=size+next.value.byteLength;
   if(nextSize>IMAGE_PRELOAD_PLAN_MAX_BYTES)throw Error('IMAGE_PRELOAD_PLAN_TOO_LARGE');
   bytes.set(next.value,size);size=nextSize;
  }
 }finally{if(!complete)try{await reader.cancel();}catch{}reader.releaseLock?.();}
 return bytes.subarray(0,size);
}

/** Throws unless every picture of the plan's startup groups was prepared. */
export function assertRequiredImagePreparation(plan,result){
 if(result?.cancelled)throw startupCancelled();
 if(!plan)return;
 const required=new Set(plan.startup.flatMap(group=>plan.groups[group]));
 if(required.size===0)return;
 if(result?.required_entries===required.size&&result?.required_ready_entries===required.size)return;
 const failed=[...(result?.unsupported??[]),...(result?.budget_skipped??[]),...(result?.errors??[])].filter(row=>required.has(row.id));
 const examples=failed.slice(0,8).map(row=>String(row.id).slice(0,256)).join(', ');
 throw Error(`IMAGE_PRELOAD_REQUIRED_NOT_READY: prepared ${result?.required_ready_entries??0}/${required.size} required images${examples?'; '+examples:''}`);
}

export const texturesOf=manifest=>manifest.assets.filter(asset=>asset.kind==='texture2d').map(asset=>asset.id);

/** Every picture of the project, those of `image_order` first (it may name some that are gone since). */
export function everyPicture({image_order=[]},manifest){
 const ids=new Set(texturesOf(manifest));
 return [...new Set([...image_order.filter(id=>ids.has(id)),...ids])];
}

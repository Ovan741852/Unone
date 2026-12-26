// `load_all_first` in player.presentation.json: every picture and sound file is here before the game starts, so that
// nothing is downloaded while somebody plays. Files only: what a page shows is still decoded when the page needs it.
// A file that will not come does not keep the player out: it is asked for again when the game uses it, as ever.
export const LOAD_ALL_TASKS=24,LOAD_ALL_TRIES=3,LOAD_ALL_STALL_MS=60000;
/** Runs through both lists side by side, so that a few large sounds never hold the bar still at one end. */
function mixed(a,b){
 const out=[];let i=0,j=0;
 while(i<a.length||j<b.length)if(j>=b.length||i<a.length&&i*b.length<=j*a.length)out.push(a[i++]);else out.push(b[j++]);
 return out;
}
/** @param {{pictures?:string[],loadPicture?:(id:string)=>Promise<unknown>,sounds?:any[],soundUrl?:(asset:any)=>string|Promise<string>,signal?:AbortSignal,
 * onProgress?:(done:number,total:number)=>void,fetchImpl?:Function,fetchFile?:Function,tasks?:number,tries?:number,stallMs?:number,timer?:Function,clearTimer?:Function}} options */
export function createLoadAllFirst({pictures=[],loadPicture,sounds=[],soundUrl,signal,onProgress=()=>{},fetchImpl=globalThis.fetch,fetchFile=(url,options)=>fetchBlob(url,options,fetchImpl),tasks=LOAD_ALL_TASKS,tries=LOAD_ALL_TRIES,
 stallMs=LOAD_ALL_STALL_MS,timer=(f,ms)=>setTimeout(f,ms),clearTimer=id=>clearTimeout(id)}){
 const kept=new Map(),failed=[];
 const work=mixed(pictures.map(id=>({id,load:()=>loadPicture(id)})),sounds.map(asset=>({id:asset.id,load:async()=>{kept.set(asset.id,await fetchFile(await soundUrl(asset),{signal}));}})));
 let next=0,done=0,stalled=false;
 async function one({id,load}){
  for(let i=1;;i++)try{await load();return;}catch{if(signal?.aborted||stalled)return;if(i>=tries){failed.push(id);return;}}
 }
 const ready=new Promise(resolve=>{
  let clock=null;const finish=()=>{clearTimer(clock);signal?.removeEventListener('abort',finish);resolve({files:done,failed:[...failed],stalled});};
  // Counted from the last file that came, however slow the line is.
  const wait=()=>{clearTimer(clock);clock=timer(()=>{stalled=true;finish();},stallMs);};
  async function worker(){while(next<work.length&&!stalled&&!signal?.aborted){await one(work[next++]);if(stalled)return;done++;onProgress(done,work.length);wait();}}
  signal?.addEventListener('abort',finish,{once:true});wait();onProgress(0,work.length);
  Promise.all(Array.from({length:tasks},worker)).then(finish);
 });
 return Object.freeze({ready,
  /** The bytes of a sound, for whoever decodes it: from here, or fetched now. */
  async sound(asset){const file=kept.get(asset.id)??await fetchFile(await soundUrl(asset),{signal});return file.arrayBuffer();},
 });
}
async function fetchBlob(url,{signal},fetchImpl){
 const response=await fetchImpl(url,{priority:'low',signal});if(!response.ok)throw Error(`HTTP ${response.status}`);
 return response.blob();
}

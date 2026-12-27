// Fetches the pictures a player is about to need, in the order the exporter wrote (`image_order` in
// content/presentation.json: from the scenes, or from its look at the first screen). It only downloads:
// a picture is decoded when the game asks for it, so nothing here counts against a memory budget.
// `reach` pictures past the furthest one used are fetched and no more, so a player who stops early
// has not paid for the whole game.
export const IMAGE_AHEAD_REACH=48,IMAGE_AHEAD_TASKS=4;
/** @param {{order?:string[],urlFor:(id:string)=>Promise<string>,load?:(url:string)=>Promise<unknown>,reach?:number,tasks?:number}} options */
export function createImageAhead({order=[],urlFor,load=fetchPicture,reach=IMAGE_AHEAD_REACH,tasks=IMAGE_AHEAD_TASKS}){
 const place=new Map(order.map((id,i)=>[id,i])),used=new Set(),kept=new Map();
 let started=false,next=0,furthest=-1,running=0;
 function pump(){
  while(started&&running<tasks&&next<order.length&&next<=furthest+reach){
   const id=order[next++];if(used.has(id)||kept.has(id))continue;
   running++;kept.set(id,null);
   // The browser answers the game's own request from this picture for as long as it is held.
   Promise.resolve().then(()=>urlFor(id)).then(load).then(picture=>{if(kept.has(id))kept.set(id,picture);},()=>{}).finally(()=>{running--;pump();});
  }
 }
 return Object.freeze({
  // The game asked for a picture. One further along means the player skipped ahead: so does the fetching.
  use(id){
   if(used.has(id))return;used.add(id);kept.delete(id);
   const at=place.get(id);if(at===undefined||at<=furthest)return;
   furthest=at;next=Math.max(next,at+1);pump();
  },
  start(){started=true;pump();},
  stop(){started=false;kept.clear();},
  /** Every picture asked for, in the order it was first asked for. */
  uses:()=>[...used],
 });
}
function fetchPicture(url){
 return new Promise((resolve,reject)=>{const picture=new Image();picture.fetchPriority='low';picture.onload=()=>resolve(picture);picture.onerror=()=>reject(Error('IMAGE_AHEAD_FAILED'));picture.src=url;});
}

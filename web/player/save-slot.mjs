// The save of this game on this page: read once, and written when the game publishes another one.
import {serializedSavePayload} from '../shared/save-publication.mjs';

/** `restore` is the page's own say in the save a game begins with (host.js). */
export function createSaveSlot(key,restore=null){
 let text=null;
 return {
  async read(){
   try{
    text=localStorage.getItem(key);
    if(restore)text=await restore(text);
    JSON.parse(text??'null');
   }catch(error){throw new Error(`SAVE_READ_FAILED: ${error.message}`);}
  },
  /** The save as the game restores it, null without one. */
  get payload(){return JSON.parse(text??'null');},
  write(snapshot){
   const next=serializedSavePayload(snapshot);
   if(next!==text){localStorage.setItem(key,next);text=next;}
  },
 };
}

// The files of an export. index.html asks for the first ones while the modules still load: an answer is used once, and
// one that failed is asked for again.
import {textureCatalog} from '../shared/load-project.js';

export const contentUrl=source=>new URL('content/'+source,document.baseURI).href;

export function content(path,options={}){
 const early=window.unoneContent?.[path],ask=()=>fetch(new URL(path,document.baseURI),{cache:'no-store',...options});
 if(!early)return ask();
 delete window.unoneContent[path];
 return early.then(r=>r.ok?r:ask(),ask);
}

export async function json(path){
 const r=await content(path);
 if(!r.ok)throw Error(`CONTENT_LOAD_FAILED: ${path} (${r.status})`);
 return r.json();
}

/** The project with the catalog Core checks sprite resources against: the manifest this player loads anyway. */
export function withCatalog(project,manifest){
 const catalog=textureCatalog(manifest);
 if(catalog.length)project.asset_catalog=catalog;
 return project;
}

/** The packs the page began to load: their index (a promise, null without packs), and whether the first one is coming. */
export function earlyPacks(){
 const early=globalThis.unoneContent,first=Boolean(early?.['content/packs/start.bin']);
 const index=early?.['content/packs.json']?.then(r=>r.ok?r.json():null).catch(()=>null)??null;
 if(index)delete early['content/packs.json'];
 return {files:early,first,index};
}

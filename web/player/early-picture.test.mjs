import assert from 'node:assert/strict';
import fs from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const page=fs.readFileSync(new URL('./index.html',import.meta.url),'utf8');
const inline=page.match(/<script>([\s\S]*?)<\/script>/)[1].replace('/*UNONE_PACKS*/',"'content/packs.json','content/packs/start.bin',");
const FILES=[['project.json',0,4],['assets/title.webp',4,3],['assets/late.png',7,5]],BYTES=new Uint8Array(12).map((_,i)=>i+65);
const plan=()=>new Response(JSON.stringify({packs:[{path:'packs/start.bin',files:FILES}]}));

/** The page's own script with its fetches answered by `content`. Says what was fetched and what each address holds. */
function open(content){
  const asked=[],blobs=new Map(),body={dataset:{}};let watching=null;
  const context=vm.createContext({performance,Response,Blob,AbortController,setTimeout,Map,Promise,JSON,addEventListener(){},
    document:{querySelector:()=>null,body},URL:{createObjectURL(blob){const name='blob:'+blobs.size;blobs.set(name,blob);return name;}},
    MutationObserver:class{constructor(tell){this.tell=tell;}observe(){watching=this.tell;}disconnect(){watching=null;}},
    fetch:path=>{asked.push(path);const give=content[path];return give?Promise.resolve(give()):Promise.reject(Error('offline'));}});
  context.window=context;vm.runInContext(inline,context);
  return {window:context,asked,change:value=>{body.dataset.playerStartup=JSON.stringify(value);watching?.();},
    async held(url){const blob=blobs.get(url);return blob&&[blob.type,await blob.text()];}};
}

test('a picture comes out of the first pack as soon as its own bytes are there, and nothing is fetched twice',async()=>{
  let more;const pack=()=>new Response(new ReadableStream({start(c){c.enqueue(BYTES.slice(0,8));more=()=>{c.enqueue(BYTES.slice(8));c.close();};}}));
  const {window,asked,held}=open({'content/packs.json':plan,'content/packs/start.bin':pack}),fetched=asked.length;
  let late=null;const title=window.unonePicture('assets/title.webp'),again=window.unonePicture('assets/title.webp');
  window.unonePicture('assets/late.png').then(url=>{late=url;});
  assert.deepEqual(await held(await title),['image/webp','EFG']);assert.equal(await again,await title);
  assert.equal(late,null,'its bytes are still on their way');
  more();while(!late)await new Promise(r=>setTimeout(r,1));
  assert.deepEqual(await held(late),['image/png','HIJKL']);assert.equal(asked.length,fetched);
  // The player reads the same answer after all this.
  assert.deepEqual(new Uint8Array(await (await window.unoneContent['content/packs/start.bin']).arrayBuffer()),BYTES);
});

test('without a pack, or with one that breaks off, the picture is its own file',async()=>{
  const broken=()=>new Response(new ReadableStream({start(c){c.enqueue(BYTES.slice(0,5));c.error(Error('line broke'));}}));
  for(const content of [{},{'content/packs.json':plan},{'content/packs.json':plan,'content/packs/start.bin':()=>new Response('no',{status:404})},{'content/packs.json':plan,'content/packs/start.bin':broken}])
    assert.equal(await open(content).window.unonePicture('assets/title.webp'),'content/assets/title.webp');
  const {window}=open({'content/packs.json':plan,'content/packs/start.bin':()=>new Response(BYTES)});
  assert.equal(await window.unonePicture('assets/elsewhere.webp'),'content/assets/elsewhere.webp');
  // Somebody who asks after the player took the pack gets the file.
  await (await window.unoneContent['content/packs/start.bin']).arrayBuffer();
  assert.equal(await window.unonePicture('assets/title.webp'),'content/assets/title.webp');
});

test('the start is told now and at each change, until the page has heard enough',()=>{
  const {window,change}=open({}),heard=[];
  window.unoneStartup((now,stop)=>{heard.push(now.state);if(now.state==='ready')stop();});
  change({state:'loading',progress:.4});change({state:'ready',progress:1});change({state:'failed'});
  assert.deepEqual(heard,[undefined,'loading','ready']);
});

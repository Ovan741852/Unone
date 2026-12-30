// The end of a game that cannot go on: what it held is given back, and the page keeps the first reason.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPlayer} from './fixtures/main-page.mjs';

test('a game that fails leaves its room',async t=>{
 const sockets=[];globalThis.WebSocket=class{constructor(url){this.url=url;this.closed=false;sockets.push(this);}send(){}close(){this.closed=true;}};
 t.after(()=>{delete globalThis.WebSocket;});
 let broken=false;
 const page=await openPlayer({presentation:{physical_input:'ordered_physical_v1'},world:()=>({network_commands:[{kind:'open',room:'a'}]}),
  answer:command=>broken&&/^ticks?$/.test(command.kind)?Promise.reject(Error('GAME_BROKE')):undefined});
 t.after(page.dispose);await page.opened();await page.time.frames(5);
 assert.ok(sockets.length>0);assert.equal(sockets.at(-1).closed,false);
 broken=true;await page.time.frames(5);
 assert.equal(page.body.dataset.playerError,'GAME_BROKE');assert.equal(sockets.at(-1).closed,true);
});
test('what fails because the game ended does not replace the reason it ended for',async t=>{
 let broken=false,refuse=null;
 const page=await openPlayer({world:()=>({}),answer(command){
  if(!broken)return undefined;
  if(command.kind==='viewport')return new Promise((_resolve,reject)=>{refuse=reject;});
  if(/^ticks?$/.test(command.kind)&&refuse)return Promise.reject(Error('GAME_BROKE'));
 }});
 t.after(page.dispose);await page.opened();await page.time.frames(5);
 broken=true;window.innerWidth=600;window.emit('resize',{});await page.time.frames(5);
 assert.equal(page.body.dataset.playerError,'GAME_BROKE');
 const told=page.errors.length;refuse(Error('RUNTIME_CLOSED'));await page.settle();
 assert.equal(page.body.dataset.playerError,'GAME_BROKE');assert.equal(page.errors.length,told);
});

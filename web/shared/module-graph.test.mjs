import test from 'node:test';
import assert from 'node:assert/strict';
import {readdirSync,readFileSync} from 'node:fs';
import {posix} from 'node:path';

const root=new URL('../',import.meta.url),SKIPPED=new Set(['vendor','fixtures']);
const list=folder=>readdirSync(new URL(folder,root),{withFileTypes:true}).flatMap(entry=>entry.isDirectory()
 ?SKIPPED.has(entry.name)?[]:list(folder+entry.name+'/')
 :/\.m?js$/.test(entry.name)&&!entry.name.includes('.test.')?[folder+entry.name]:[]);
const IMPORT=/^\s*(?:import|export)\b[^'"]*?from\s*['"](\.[^'"]+)['"]|^\s*import\s*['"](\.[^'"]+)['"]/gm;

/** Every file of the web host, with the files it imports. */
function graph(){
 const files=new Set(list(''));
 return new Map([...files].map(file=>[file,[...readFileSync(new URL(file,root),'utf8').matchAll(IMPORT)]
  .map(([,from,bare])=>posix.join(posix.dirname(file),(from??bare).split('?')[0])).filter(path=>files.has(path))]));
}
const needs=graph();

test('no module of the web host needs itself through another',()=>{
 assert(needs.size>100&&needs.get('player/main.js').includes('player/session.mjs'));
 const done=new Set(),way=[];
 function visit(file){
  assert(!way.includes(file),'a circle: '+[...way.slice(way.indexOf(file)),file].join(' -> '));
  if(done.has(file))return;
  way.push(file);needs.get(file).forEach(visit);way.pop();done.add(file);
 }
 [...needs.keys()].forEach(visit);
});

test('pages need the renderer and what is shared, not the other way round',()=>{
 const folder=file=>file.split('/')[0],wrong=[];
 for(const [file,uses] of needs)for(const used of uses){
  // A setting or a format is read from where it is drawn, if it needs nothing of the renderer itself.
  const setting=folder(file)==='shared'&&folder(used)==='renderer'&&!needs.get(used).some(file=>folder(file)==='renderer');
  if(folder(file)==='renderer'&&!['renderer','shared'].includes(folder(used))||folder(file)==='shared'&&folder(used)!=='shared'&&!setting)wrong.push(file+' -> '+used);
 }
 assert.deepEqual(wrong,[]);
});

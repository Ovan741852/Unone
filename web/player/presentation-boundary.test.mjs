import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync,readdirSync} from 'node:fs';

const read=path=>readFileSync(new URL(path,import.meta.url),'utf8');
const player=readdirSync(new URL('.',import.meta.url)).filter(file=>/\.m?js$/.test(file)&&!file.includes('.test.'));
const having=pattern=>player.filter(file=>pattern.test(read('./'+file)));
test('the Web player publishes heap bytes in one place and only draws the frame it was given',()=>{
  const heap=/\bbackend\s*(?:\?\.|\.)\s*memory\b/g;
  assert.deepEqual(having(new RegExp(heap.source)),['session.mjs']);
  const session=read('./session.mjs');
  assert.equal(session.match(heap)?.length,1);
  assert.match(session.slice(session.indexOf('function accept('),session.indexOf('\n return {')),heap);
  // Whoever draws the world gets the renderer and the frame from the render surface.
  assert.deepEqual(having(/\brenderer\s*\.\s*draw(?:Overlay)?\b/),[]);
  assert.deepEqual(having(/\btarget\s*\.\s*draw\b/),['frames.mjs','render-surface.mjs']);
  const frames=read('./frames.mjs'),compose=frames.slice(frames.indexOf('function compose('),frames.indexOf('\n return {'));
  assert.match(compose,/\btarget\.draw\(frame(?:,options)?\)/);assert.match(compose,/\bui\.draw\(frame,/);
  assert.doesNotMatch(frames,/\bsession\s*\.\s*(?:accept|request)\b/);
});

test('graphics and input modules cannot import a simulation backend or player entry point',()=>{
  const modules=['./render-world.mjs','./render-surface.mjs','../shared/ui-input.mjs'];
  for(const path of modules){
    assert.doesNotMatch(read(path),/['"][^'"\n]*\/renderer\//,path);
  }
  for(const file of readdirSync(new URL('../renderer/',import.meta.url))){
    if(/\.(m?js)$/.test(file)&&!file.includes('.test.'))modules.push('../renderer/'+file);
  }
  for(const path of modules){
    assert.doesNotMatch(read(path),/['"][^'"\n]*\/(?:runtime-backend|runtime-core|player\/main|host-input)\.[cm]?js['"]/,path);
  }
});

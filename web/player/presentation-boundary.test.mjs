import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync,readdirSync} from 'node:fs';

const read=path=>readFileSync(new URL(path,import.meta.url),'utf8');
test('the Web player publishes heap bytes in one place and only submits a scoped frame',()=>{
  const source=read('./main.js');
  const heap=/\bbackend\s*(?:\?\.|\.)\s*memory\b/g;
  const publisher=source.slice(source.indexOf('function acceptSnapshot('),source.indexOf('function sessionSeed('));
  assert.equal(source.match(heap)?.length,1);
  assert.equal(publisher.match(heap)?.length,1);
  assert.doesNotMatch(source,/\brenderer\s*\.\s*draw(?:Overlay)?\b|\buiRenderer\s*\.\s*(?:hitTest|pointer)\b/);
  const draw=source.slice(source.indexOf('function submitDrawFrame('),source.indexOf('async function advance',source.indexOf('function submitDrawFrame(')));
  assert.ok(source.indexOf('async function advance(')>source.indexOf('function submitDrawFrame('));
  assert.match(draw,/\btarget\.draw\(frame(?:,drawOptions)?\)/);
  assert.doesNotMatch(draw,/\b(?:acceptSnapshot|backend\s*\.\s*request)\s*\(|\b(?:draw|renderUi)\(snapshot\b/);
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

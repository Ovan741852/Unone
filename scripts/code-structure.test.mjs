import test from 'node:test';
import assert from 'node:assert/strict';
import {bare,complaints,engineFiles,excused,lowered,measure,over} from './code-structure.mjs';

const files=engineFiles();
const sizes=(file,text)=>Object.fromEntries(measure(new Map(Object.entries(typeof file==='string'?{[file]:text}:file))).map(({kind,id,size})=>[`${kind} ${id.split(' ').at(-1)}`,size]));
const body=lines=>'  if a { b() }\n'.repeat(lines);

test('the engine\'s code is within the limits of docs/code-structure.md',()=>{
  assert(files.size>400,'the measured files were not found');
  assert.deepEqual(complaints(over(measure(files)),excused()),[],
    'Read "When the test fails" in docs/code-structure.md: look for the owner that is missing.');
});

test('comments, texts and regular expressions do not count as code',()=>{
  for(const [file,text] of files){
    const code=bare(text.replaceAll('\r\n','\n'),file.endsWith('.rs')),count=mark=>code.split(mark).length;
    for(const [open,close] of ['{}','()','[]'])assert.equal(count(open),count(close),`${file} was misread: ${open} without ${close}`);
  }
  assert.equal(bare('a("{"); // {\n/* { */ b(/[{/]\\{/g, 1 / 2); `{${c({})}{`',false).replace(/\s+/g,' '),"a(' ); b(' g, 1 / 2); ' c({})' ");
  assert.equal(bare('a(b\'{\', br#"{"#, \'\\\'\', r"\\"); fn f<\'a>() {} // {',true).replace(/\s+/g,' '),"a(b' , ' , ' , ' ); fn f<'a>() {} ");
});

test('a function counts its own lines, whatever its arguments look like',()=>{
  const long=sizes('crates/a/src/b.rs',`fn long(texels: &mut Vec<[f32; 4]>) -> R<[u8; 2]> {\n${body(70)}}\nfn list() -> Vec<A> {\n    [\n${'        A,\n'.repeat(90)}    ].into()\n}\n`);
  assert.deepEqual([long['function long'],long['function list']],[72,undefined]);
  const counts=sizes('crates/a/src/b.rs',`fn count(&mut self) {\n${'    self.n += 1;\n'.repeat(70)}}\n`);
  assert.equal(counts['function count'],72,'a list of changes is no table');
  const nested=sizes('web/a.js',`function make(a){\n  let b=1;\n  function step(){\n${body(50)}  }\n  const other=async({c},d=[])=>{\n${body(20)}  };\n  return {step,other,get size(){\n    return b;\n  }};\n}\n`);
  assert.deepEqual([nested['function step'],nested['function other'],nested['function make'],nested['owner make']],[52,22,3,80]);
});

test('tests do not count',()=>{
  const found=sizes('crates/a/src/b.rs',`fn a() {\n${body(3)}}\n#[cfg(test)]\nmod tests {\n    fn long() {\n${body(99)}    }\n}\n`);
  assert.deepEqual([found['file crates/a/src/b.rs'],found['function long']],[5,undefined]);
  const after=sizes('crates/a/src/b.rs',`#[cfg(test)]\nmod tests {\n    #[cfg(test)]\n    fn inner() {\n${body(9)}    }\n}\nfn long() {\n${body(70)}}\n`);
  assert.equal(after['function long'],72,'what follows a test inside a test');
});

test('a type that changes keeps its fields to itself',()=>{
  const type=(fields,self,generics='')=>sizes('crates/a/src/b.rs',`pub struct Part${generics} {\n${fields}}\nimpl${generics} Part${generics} {\n    pub fn go(${self}) {}\n}\n`)['open Part'];
  assert.equal(type('    pub a: u8,\n    /// b: c\n    pub(crate) b: Vec<(u8, x::Y)>,\n    c: u8,\n','&mut self'),2);
  // Only read, or lent for a call.
  assert.equal(type('    pub a: u8,\n','&self'),undefined);
  assert.equal(type('    pub a: &\'a u8,\n','&mut self','<\'a>'),undefined);
  assert.equal(sizes('web/a.mjs','export let now=0;\nexport const LIMIT=1;\n')['open let'],1);
});

test('an owner is all of a type\'s methods, and they are in its file or below it',()=>{
  const impl=lines=>`impl Part {\n    fn go(&self) {\n${body(lines)}    }\n}\n`;
  const found=sizes({'crates/a/src/part.rs':'pub struct Part {\n    a: u8,\n}\n'+impl(10)+'impl Drop for Part {\n'+body(50)+'}\n','crates/a/src/part/more.rs':impl(20),'crates/a/src/other.rs':impl(5),
    'crates/b/src/part.rs':'enum Part {\n    A,\n}\n'+impl(7)});
  assert.equal(found['scattered Part'],0,'the last one, of crate b');
  const all=measure(new Map(Object.entries({'crates/a/src/part.rs':'pub struct Part(u8);\n'+impl(10),'crates/a/src/part/more.rs':impl(20),'crates/a/src/other.rs':impl(5).replace('Part','crate::part::Part')})));
  assert.equal(all.find(({kind})=>kind==='owner').size,14+24+9);
  assert.equal(all.find(({kind})=>kind==='scattered').size,1);
});

test('an excuse covers its size and no more, and goes when it is not needed',()=>{
  const now=[{kind:'file',id:'a.js',size:700},{kind:'file',id:'b.js',size:900},{kind:'function',id:'a.js f',size:61}];
  const excuses={'file a.js':{size:700,why:'data'},'file b.js':{size:899,why:'data'},'file c.js':{size:800,why:'data'}};
  assert.deepEqual(complaints(now,excuses).map(line=>line.split(':')[0]),['file b.js','function a.js f','file c.js']);
  assert.deepEqual(lowered({...excuses,'file b.js':{size:2000,why:'data'}},now),{'file a.js':{size:700,why:'data'},'file b.js':{size:900,why:'data'}});
  assert.equal(complaints([now[0]],{'file a.js':{size:2000,why:'data'}}).length,1,'an excuse much larger than what it covers');
  assert.equal(complaints([now[0]],{'file a.js':{size:700}}).length,1,'an excuse without a reason');
  const grows={'file a.js':{why:'it gains parts'}};
  assert.deepEqual([complaints([now[0]],grows),lowered(grows,now)],[[],grows]);
});

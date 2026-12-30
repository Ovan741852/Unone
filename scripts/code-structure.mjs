// Measures what docs/code-structure.md asks of the engine's own code: how long files, functions and the things that
// hold state are, and which of those leave their state open. `node scripts/code-structure.mjs` lists what is over;
// code-structure.test.mjs fails on it, but for what code-structure.json excuses. `--lower` brings that list down to
// the present sizes; it never raises one.
import {execFileSync} from 'node:child_process';
import {readFileSync,writeFileSync} from 'node:fs';
import {posix} from 'node:path';
import {fileURLToPath} from 'node:url';

export const LIMITS={file:600,function:60,owner:600,open:0,scattered:0};
/** The engine's code; what others wrote, games, tests and their fixtures are not measured. */
const MEASURED=/^(?:crates\/[^/]+\/(?:src\/.*|build)|(?:web|scripts|tools|packages|plugins)\/.*)\.(?:rs|m?js)$/;
const LEFT_OUT=/(?:^|\/)(?:vendor|fixtures|tests|benches|audits|node_modules|generated)\/|(?:^|[/_.-])tests?\.(?:rs|m?js)$|_tests\.rs$/;

const root=fileURLToPath(new URL('../',import.meta.url));

/** The end of the quoted text that starts at `from`, whose quote is `quote`. */
function quoted(text,from,quote){
  let at=from;
  while(at<text.length&&text[at]!==quote)at+=text[at]==='\\'?2:1;
  return at+1;
}

/** Whether a regular expression can stand after `code`: after an operator, an opening bracket or a keyword, not after a value. */
function beforeRegex(code){
  let end=code.length;
  while(end&&/\s/.test(code[end-1]))end--;
  return !end||/(?:[=(,;:?!&|{}[+\-*%~^<>]|(?:^|[^\w$.])(?:return|typeof|case|in|of|delete|void|do|else|yield|await|new|throw|instanceof))$/.test(code.slice(Math.max(0,end-12),end));
}

function regexEnd(text,from){
  let at=from+1,inClass=false;
  for(;at<text.length&&text[at]!=='\n'&&(inClass||text[at]!=='/');at++){
    if(text[at]==='\\')at++;
    else if(text[at]==='[')inClass=true;
    else if(text[at]===']')inClass=false;
  }
  return at+1;
}

/** The end of the JavaScript comment, text or regular expression at `at`, or `at` itself for code. */
function jsSkip(text,at,code,templates){
  const two=text.slice(at,at+2),one=text[at];
  if(two==='//')return (text.indexOf('\n',at)+1||text.length+1)-1;
  if(two==='/*')return (text.indexOf('*/',at+2)+1||text.length)+1;
  if(one==='"'||one==="'")return quoted(text,at+1,one);
  if(one==='/'&&beforeRegex(code))return regexEnd(text,at);
  if(one==='`'||one==='}'&&templates.at(-1)===0){
    if(one==='}')templates.pop();
    let end=at+1;
    while(end<text.length&&text[end]!=='`'&&text.slice(end,end+2)!=='${')end+=text[end]==='\\'?2:1;
    if(text[end]==='`')return end+1;
    templates.push(0);
    return end+2;
  }
  if(templates.length&&one==='{')templates[templates.length-1]++;
  if(templates.length&&one==='}')templates[templates.length-1]--;
  return at;
}

/** The end of the Rust comment, text or character at `at`, or `at` itself for code. */
function rustSkip(text,at){
  const two=text.slice(at,at+2),one=text[at];
  if(two==='//')return (text.indexOf('\n',at)+1||text.length+1)-1;
  if(two==='/*')return (text.indexOf('*/',at+2)+1||text.length)+1;
  if(one==='"')return quoted(text,at+1,'"');
  const raw=(one==='r'||two==='br')&&!/\w/.test(text[at-1]??'')&&/^b?r(#*)"/.exec(text.slice(at,at+12));
  if(raw)return (text.indexOf('"'+raw[1],at+raw[0].length)+1||text.length)+raw[1].length;
  // 'a' and '\n' are characters; 'a without an end is a lifetime.
  return one==="'"?at+(/^'(?:\\(?:u\{[^}]*\}|x..|.)|[^\\'])'/su.exec(text.slice(at,at+12))?.[0].length??0):at;
}

/** The file's code with every comment and text blanked, so that lines and brackets count true. */
export function bare(text,isRust){
  const templates=[];
  let code='',at=0;
  while(at<text.length){
    const end=isRust?rustSkip(text,at):jsSkip(text,at,code,templates);
    // A text stays one `'`, the value it is; a comment leaves nothing.
    if(end>at)code+=text.slice(at,end).replace(/[^\n]/g,' ').replace(/^ /,/^\/[/*]/.test(text.slice(at,at+2))?' ':'\'');
    else code+=text[at];
    at=Math.max(end,at+1);
  }
  return code;
}

const lines=(code,from,to)=>code.slice(from,to).split('\n').length;

function closing(code,open){
  let depth=0;
  for(let at=open;at<code.length;at++){
    if(code[at]==='{')depth++;
    else if(code[at]==='}'&&--depth===0)return at;
  }
  return code.length;
}

/** What a pattern that ends in an opening bracket finds, with where its block ends. */
const blocks=(code,pattern)=>[...code.matchAll(pattern)].map(found=>{
  const open=found.index+found[0].length-1;
  return {found,from:found.index+found[0].search(/\S/),open,to:closing(code,open)};
});

/** Rust without its `#[cfg(test)]` modules, functions and implementations. */
function withoutTests(code){
  const TEST=/#\[cfg\((?:test|all\(test\b[^\]]*)\)\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))? )?(?:mod|fn|impl)\b[^;{]*\{/g;
  let kept='',at=0;
  // One inside another goes with it.
  for(const {from,to} of blocks(code,TEST))if(from>=at){kept+=code.slice(at,from);at=to+1;}
  return kept+code.slice(at);
}

/** A signature may hold array types, whose `;` does not end it. */
const RUST_FUNCTION=/\bfn\s+(\w+)(?:\[(?:[^[\]]|\[[^[\]]*\])*\]|[^;{[])*\{/g;
const JS_FUNCTION=/\bfunction\s*\*?\s*(\w+)\s*\([^;]*?\)\s*\{|(?:^|[,{;}])[ \t]*(?:(?:static|async|get|set)\s+|\*\s*)*(#?[\w$]+)\s*\((?:[^;{}()]|\{[^{};]*\}|\([^()]*\))*\)\s*\{|(?:\b(?:const|let|var)\s+|[,{]\s*)([\w$]+)\s*[=:]\s*(?:async\s*)?(?:function\s*\*?\s*\w*\s*)?(?:\((?:[^;()]|\([^()]*\))*\)|[\w$]+)\s*(?:=>\s*)?\{/gm;
const NOT_A_NAME=new Set(['if','for','while','switch','catch','with','return','function']);

/** A function that only lists things: nothing is decided, repeated or changed in it. */
const isTable=body=>!/\b(?:if|for|while|loop|match|switch|mut|let|var)\b|[-+*\/%&|^]=|[^=!<>]=(?![=>])/.test(body.replace(/\bconst\s+[\w$]+(?:\s*:[^=;]*)?\s*=/g,'').replace(/#\[[^\]]*\]/g,''));

/** Functions with the lines of their own (those of a function inside it are not) and with all of them. */
function functions(code,isRust){
  const found=blocks(code,isRust?RUST_FUNCTION:JS_FUNCTION).map(block=>({...block,name:block.found.slice(1).find(Boolean)}))
    .filter(({name})=>name&&!NOT_A_NAME.has(name));
  return found.filter(one=>!isTable(code.slice(one.open,one.to))).map(one=>{
    const all=lines(code,one.from,one.to);
    const inside=found.filter(other=>other.from>one.from&&other.to<one.to&&!found.some(middle=>middle!==one&&middle!==other
      &&middle.from>one.from&&middle.to<one.to&&middle.from<other.from&&middle.to>other.to));
    return {name:one.name,line:lines(code,0,one.from),all,own:all-inside.reduce((sum,other)=>sum+lines(code,other.from,other.to),0),holds:inside.length};
  });
}

/** The structs and inherent `impl` blocks of a Rust file. */
function rustTypes(code,file){
  const types=blocks(code,/((?:#\[[^\]]*\]\s*)*)(?:pub(?:\([^)]*\))?\s+)?\bstruct\s+(\w+)(<[^{;(]*?>)?[^{;(]*\{/g).map(({found,open,to})=>({file,name:found[2],
    // What is lent for a call keeps no state.
    keeps:!found[3]?.includes("'"),
    fields:[...code.slice(open+1,to).matchAll(/(?:^|[,\n])\s*(?:#\[[^\]]*\]\s*)*(pub(?:\([^)]*\))?\s+)?(\w+)\s*:(?!:)/g)].map(field=>({open:Boolean(field[1]),name:field[2]}))}));
  // Enums and tuple structs hold no named fields, but an `impl` can be theirs.
  for(const [,name] of code.matchAll(/\b(?:enum\s+(\w+)|struct\s+(\w+)[^{;(]*\()/g).map(([,one,other])=>[null,one??other]))types.push({file,name,keeps:false,fields:[]});
  const impls=blocks(code,/(?:^|\n)\s*(?:unsafe\s+)?impl(?:<[^{]*?>)?\s+(?:\w+::)*(\w+)(?:<[^{]*?>)?\s*(?:where[^{]*)?\{/g).map(({found,from,open,to})=>({file,name:found[1],
    lines:lines(code,from,to),changes:/\bfn\s+\w+(?:<[^>]*>)?\s*\(\s*&(?:'\w+\s+)?mut\s+self\b/.test(code.slice(open,to))}));
  return {types,impls};
}

/** Where a file's own modules live: `a/b.rs` has `a/b/`, a crate root has its folder. */
const inside=file=>/(?:^|\/)(?:lib|main|mod)\.rs$/.test(file)?posix.dirname(file)+'/':file.replace(/\.rs$/,'/');

/** The type an `impl` is of: the one in its file, else the nearest above it, else the only one of that name. */
function typeOf(impl,named){
  const here=named.filter(type=>type.file===impl.file),above=named.filter(type=>impl.file.startsWith(inside(type.file)))
    .sort((a,b)=>b.file.length-a.file.length);
  return here[0]??above[0]??(named.length===1?named[0]:null);
}

function rustOwners(files){
  const types=files.flatMap(file=>file.types),found=[];
  for(const type of types)type.impls=[];
  for(const impl of files.flatMap(file=>file.impls)){
    const crate=impl.file.split('/').slice(0,2).join('/')+'/';
    typeOf(impl,types.filter(type=>type.name===impl.name&&type.file.startsWith(crate)))?.impls.push(impl);
  }
  for(const {file,name,keeps,fields,impls} of types){
    const id=`${file} ${name}`,size=impls.reduce((sum,impl)=>sum+impl.lines,0),elsewhere=new Set(impls.map(impl=>impl.file).filter(at=>at!==file&&!at.startsWith(inside(file))));
    found.push({kind:'owner',id,size});
    if(keeps&&impls.some(impl=>impl.changes))found.push({kind:'open',id,size:fields.filter(field=>field.open).length});
    found.push({kind:'scattered',id,size:elsewhere.size});
  }
  return found;
}

/** Every measurement of `files`, a map of path to text: `{kind, id, size}`, sizes by the limits of the same name. */
export function measure(files){
  const measured=[],rust=[];
  for(const [file,text] of files){
    const isRust=file.endsWith('.rs'),plain=bare(text.replaceAll('\r\n','\n'),isRust),code=isRust?withoutTests(plain):plain;
    measured.push({kind:'file',id:file,size:code.trimEnd().split('\n').length});
    for(const {name,own,all,holds} of functions(code,isRust)){
      measured.push({kind:'function',id:`${file} ${name}`,size:own});
      if(!isRust&&holds)measured.push({kind:'owner',id:`${file} ${name}`,size:all});
    }
    if(isRust)rust.push(rustTypes(code,file));
    else measured.push({kind:'open',id:`${file} export let`,size:[...code.matchAll(/^\s*export\s+(?:let|var)\b/gm)].length});
  }
  return measured.concat(rustOwners(rust));
}

/** The engine's measured files as git knows them, new ones included. */
export function engineFiles(){
  const listed=execFileSync('git',['ls-files','-z','--cached','--others','--exclude-standard'],{cwd:root,encoding:'utf8',maxBuffer:1<<26}).split('\0');
  return new Map(listed.filter(file=>MEASURED.test(file)&&!LEFT_OUT.test(file)).flatMap(file=>{
    try{return [[file,readFileSync(root+file,'utf8')]];}catch{return [];}
  }));
}

/** What is over its limit, the largest of each kind first; of two with one name the larger counts. */
export function over(measured){
  const found=new Map();
  for(const one of measured){
    const key=one.kind+' '+one.id;
    if(one.size>LIMITS[one.kind]&&one.size>(found.get(key)?.size??0))found.set(key,one);
  }
  return [...found.values()].sort((a,b)=>a.kind.localeCompare(b.kind)||b.size-a.size||a.id.localeCompare(b.id));
}

const EXCUSED=root+'scripts/code-structure.json';
/** `{"<kind> <id>": {size, why}}`: what may be over its limit, and how far; without a size it may grow. */
export const excused=()=>JSON.parse(readFileSync(EXCUSED,'utf8'));

/** What is wrong with `found`, all that is over its limit, given the excuses for it: one line each. */
export function complaints(found,excuses){
  const now=new Map(found.map(({kind,id,size})=>[`${kind} ${id}`,size])),wrong=[];
  for(const [name,size] of now){
    const limit=LIMITS[name.split(' ')[0]],excuse=excuses[name];
    if(!excuse)wrong.push(`${name}: ${size}, at most ${limit}`);
    else if(size>(excuse.size??Infinity))wrong.push(`${name}: ${size}, more than the ${excuse.size} it is excused for`);
  }
  for(const [name,{size,why}] of Object.entries(excuses)){
    if(!why)wrong.push(`${name}: excused without a reason`);
    // Room to work in, but not enough to grow back.
    if(!now.has(name))wrong.push(`${name}: no longer over its limit; run node scripts/code-structure.mjs --lower`);
    else if(size&&now.get(name)<size*0.9)wrong.push(`${name}: ${now.get(name)}, excused for ${size}; run node scripts/code-structure.mjs --lower`);
  }
  return wrong;
}

/** The excuses with today's sizes where those are smaller, without those no longer needed. */
export function lowered(excuses,found){
  const now=new Map(found.map(({kind,id,size})=>[`${kind} ${id}`,size]));
  return Object.fromEntries(Object.entries(excuses).filter(([name])=>now.has(name)).map(([name,excuse])=>[name,excuse.size?{...excuse,size:Math.min(excuse.size,now.get(name))}:excuse]));
}

if(process.argv[1]&&fileURLToPath(import.meta.url)===process.argv[1]){
  const found=over(measure(engineFiles())),excuses=excused();
  if(process.argv.includes('--lower'))writeFileSync(EXCUSED,JSON.stringify(lowered(excuses,found),null,2)+'\n');
  for(const {kind,id,size} of found)console.log(`${kind} ${size} ${id}${excuses[`${kind} ${id}`]?'  (excused)':''}`);
}

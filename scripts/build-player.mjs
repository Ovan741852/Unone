// SDK pack only. Run in a scratch directory of captured templates, never in web/.
import {readFileSync,writeFileSync,readdirSync,existsSync} from 'node:fs';
import {spawnSync} from 'node:child_process';

if(!existsSync('player/main-63.js'))throw Error('Run game sdk pack to stage the player templates');
const direct=process.env.UNONE_ESBUILD_BINARY;
function esbuild(...args){
 const command=direct??(process.platform==='win32'?'npx.cmd':'npx');
 const result=spawnSync(command,[...(direct?[]:['--yes','esbuild@0.25.12']),...args],
  {encoding:'utf8',shell:!direct&&process.platform==='win32'});
 if(result.status!==0)throw result.error??Error(result.stderr);
 return result.stdout.trim();
}
if(esbuild('--version')!=='0.25.12')throw Error('Expected pinned esbuild 0.25.12');

const read=file=>readFileSync(file,'utf8');
const external=['shared/spatial-gpu.mjs','player/host.js'],owners=new Map(),inputs={};
function build(entries,apart=[]){
 esbuild(...entries,'--bundle','--format=esm','--sourcemap=linked','--legal-comments=eof','--minify-whitespace',
  '--outdir=out','--outbase=.','--metafile=meta.json',...[...external,...apart].map(path=>'--external:./'+path));
 for(const [file,info] of Object.entries(JSON.parse(read('meta.json')).outputs)){
  if(!info.entryPoint)continue;
  const modules=inputs[file]=[];
  for(const [source,{bytesInOutput}] of Object.entries(info.inputs)){
   if(!bytesInOutput)continue;
   const path=source.split('?')[0],owner=info.entryPoint.replace(/-\d+\.js$/,'.js');
   if(modules.includes(path)||owners.has(path)&&owners.get(path)!==owner)throw Error(path+' in '+owner+' and '+owners.get(path));
   owners.set(path,owner);modules.push(path);
  }
 }
}
// All entry points are one directory deep. Redirect only static module edges,
// leaving the worker, shader, vendor and developer URLs at their original depth.
const modules=['shared','renderer','developer','player'].flatMap(dir=>readdirSync(dir).filter(f=>/\.m?js$/.test(f)).map(f=>dir+'/'+f));
function redirect(paths,target){
 const names=new Set(paths);
 external.push(target);
 for(const file of modules){
  const source=read(file),next=source.replace(/(\bfrom\s*["'])(\.\.?\/[^"']+)/g,(m,prefix,path)=>{
   const name=path.startsWith('../')?path.slice(3):file.split('/')[0]+path.slice(1);
   return names.has(name)?prefix+'../'+target:m;
  });
  if(next!==source)writeFileSync(file,next);
 }
}
function library(name,paths){
 const file='shared/'+name+'.js';
 writeFileSync(file,paths.map(path=>"export * from '../"+path+"';").join('\n'));
 return file;
}
const core=library('core',['runtime-core.mjs','load-project.js','job-binary.mjs','instance-transfer.mjs','particle-rows.mjs',
 'retained-image-generation.mjs','save-publication.mjs','ui-tree-publication.mjs','world-field-publication.mjs','world-tables.mjs',
 'shader-definitions.mjs','open-worker.mjs','deferred-data-host.mjs'].map(p=>'shared/'+p));
build([core]);
// The simulation's Worker is one script with all it needs: a page can hand it over whole (open-worker.mjs). It lies
// where its parts lay, so what they look for beside themselves is beside it.
writeFileSync('shared/runtime-worker.js','globalThis.unoneScript??=location.href;\n'+read('shared/runtime-worker.js').replace(/beside\((?='\.\/)/g,'import('));
esbuild('shared/runtime-worker.js','--bundle','--format=iife','--legal-comments=eof','--minify-whitespace','--outdir=out','--outbase=.','--define:import.meta.url=unoneScript');
redirect(inputs['out/'+core],core);
// Stable module names for replay tools. Workers can import the same core directly.
for(const path of ['runtime-core.mjs','load-project.js'])
 writeFileSync('out/shared/'+path,"export * from './core.js';\n");
writeFileSync('out/shared/job-worker.js',read('shared/job-worker.js').replace(/beside\('\.\/(runtime-core|job-binary)\.mjs'\)/g,"beside('./core.js')"));

const common=['shared/renderer-contract.mjs','shared/presentation-policy.mjs','shared/ktx2-images.mjs','shared/image-staging.mjs','shared/projected-frame-material.mjs',
 'shared/picture-list.mjs','shared/projected-geometry.js','shared/heightfields.js','renderer/mesh.js','renderer/texture-cache-policy.js',
 'renderer/ui-text-atlas-policy.js','renderer/projected-frame-policy.js','renderer/projected-raster-policy.js'];
// The CLI already applied its ordinary disabled-system stubs. Share what the
// player's own modules import, including the UI only for a player that enables it.
const libraries=[0,1].map(ui=>{
 const paths=new Set(common),own=['player/main-'+ui+'.js'];
 for(const file of own)for(const [,above,path] of read(file).matchAll(/^import .*?from ['"](\.\.?\/)([^'"]+)/gm)){
  if(above==='../'){if(path!==core)paths.add(path);}
  else if(!own.includes('player/'+path)&&!external.includes('player/'+path))own.push('player/'+path);
 }
 if(ui)for(const file of ['ui-geometry','ui-presentation','ui-image-batch','published-nodes'])paths.add('shared/'+file+'.mjs');
 return library('common-'+ui,[...paths]);
});
// What draws is asked for once there is something to draw on: the one or the other.
build(libraries,['renderer/three.js','renderer/software-surface.js']);
redirect(libraries.flatMap(file=>inputs['out/'+file]),'shared/common.js');
writeFileSync('developer/main.js',read('developer/main.js')+"\nexport * from '../shared/profile-window.js';");
build(['developer/main.js']);
redirect(['shared/profile-window.js'],'developer/main.js');
// Loaded by a page without WebGL only.
build(['renderer/software-surface.js']);
external.push('renderer/software-surface.js','renderer/three.js');
const ktx='shared/ktx2-transcoder.mjs';
writeFileSync(ktx,read(ktx).replace("'./ktx2-worker.js'","'../shared/ktx2-worker.js'"));
build(modules.filter(file=>/\/(main|three)-\d+\.js$/.test(file)));

// A browser stops at a name that a joined file does not give; esbuild does not look into a file that stays apart.
const given=new Map(),names=text=>text.split(',').map(name=>name.trim().split(/\s+as\s+/)).filter(([name])=>name);
const gives=path=>given.get(path)??given.set(path,new Set([...read(path).matchAll(/\bexport\s*\{([^}]*)\}/g)].flatMap(([,list])=>names(list).map(name=>name.at(-1))))).get(path);
for(const file of Object.keys(inputs))for(const [,list,path] of read(file).matchAll(/\bimport\s*\{([^}]*)\}\s*from\s*["']\.\.\/([^"']+)["']/g)){
 const joined=path==='shared/common.js'?[0,1].map(ui=>'out/shared/common-'+ui+'.js'):['out/'+path];
 for(const target of joined.filter(existsSync))for(const [name] of names(list))
  if(!gives(target).has(name)&&!(target.endsWith('common-0.js')&&/-\d*[13579]\.js$/.test(file)))throw Error(file+' asks '+target+' for '+name);
}

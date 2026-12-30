import fs from 'node:fs';
import path from 'node:path';
import {isDeepStrictEqual} from 'node:util';
import {sourceFile,fileRecord,dataRecord,json,text,put,requireThat,order,encodeJson} from './web-export-files.mjs';

const assetFields=['id','source','kind','bundle','files','encoding','import'];
const encodingFields=['format','format_version','mime','decoder','companions','on_demand'];
const knownImages={'.png':['png','image/png'],'.jpg':['jpeg','image/jpeg'],'.jpeg':['jpeg','image/jpeg'],'.webp':['webp','image/webp'],'.ktx2':['ktx2','image/ktx2'],'.svg':['svg','image/svg+xml']};
const knownAudio={'.wav':['wav','audio/wav'],'.mp3':['mp3','audio/mpeg'],'.ogg':['ogg','audio/ogg'],'.flac':['flac','audio/flac']};
function closed(value,allowed,code){requireThat(value&&typeof value==='object'&&!Array.isArray(value)&&Object.keys(value).every(k=>allowed.includes(k)),code);}
function urlPath(value,code){requireThat(typeof value==='string'&&!/[\\:%?#\x00-\x1f\x7f]/.test(value),code,'expected a literal project-relative URL path');return value;}
function normalized(asset){return{id:asset.id,source:asset.source,kind:asset.kind??'texture2d',bundle:asset.bundle??'content',files:asset.files??[],encoding:asset.encoding??null,import:asset.import??null};}
function sameSourceSpec(a,b){return isDeepStrictEqual(normalized(a),normalized(b));}
function encodingFor(asset){
 if(asset.kind==='data')return asset.encoding;
 const pair=(asset.kind==='texture2d'?knownImages:knownAudio)[path.extname(asset.source).toLowerCase()];
 requireThat(pair,'WEB_REFRESH_NEW_DERIVED_FORMAT_UNSUPPORTED',asset.id);
 const [format,mime]=pair,decoder=asset.kind==='texture2d'?'image':'audio';
 if(asset.encoding!=null){requireThat(asset.encoding.format===format&&asset.encoding.mime===mime&&asset.encoding.decoder===decoder&&asset.encoding.format_version==null&&(asset.encoding.companions??[]).length===0,'WEB_REFRESH_ENCODING_UNSUPPORTED',asset.id);return asset.encoding;}
 return{format,mime,decoder,companions:[]};
}
function readModules(project,entry){
 const root=path.posix.dirname(entry),pending=[root==='.'?'':root],modules={};let count=0;
 while(pending.length){const dir=pending.pop();const actual=dir?path.join(project,...dir.split('/')):project;
  for(const item of fs.readdirSync(actual,{withFileTypes:true})){if(item.name.startsWith('.'))continue;const name=dir?dir+'/'+item.name:item.name;if(item.isDirectory()){sourceFileDirectory(project,name);pending.push(name);}else if(item.name.endsWith('.luau')&&name!==entry){const key=path.posix.relative(root,name);requireThat(++count<=4096,'SCRIPT_MODULE_LIMIT');Object.defineProperty(modules,key,{value:text(sourceFile(project,name)),enumerable:true});}}
 }
 return modules;
}
function sourceFileDirectory(root,relative){const probe=path.join(root,...relative.split('/'));requireThat(!fs.lstatSync(probe).isSymbolicLink()&&fs.realpathSync(probe).startsWith(root+path.sep),'WEB_REFRESH_LINK',relative);}
function assetRecord(project,base,raw,files,reused){
 closed(raw,assetFields,'WEB_REFRESH_ASSET_INVALID');requireThat(typeof raw.id==='string'&&raw.id&&raw.id.length<=1024&&typeof raw.source==='string','WEB_REFRESH_ASSET_INVALID');
 const asset={...raw,kind:raw.kind??'texture2d',bundle:raw.bundle??'content'};
 requireThat(['texture2d','audio','mesh3d','effekseer','data'].includes(asset.kind),'PLAYER_DECODER_UNAVAILABLE',asset.id);
 requireThat(asset.files===undefined||Array.isArray(asset.files)&&asset.files.every(f=>typeof f==='string'),'WEB_REFRESH_ASSET_INVALID',asset.id);
 if(asset.encoding!=null){closed(asset.encoding,encodingFields,'WEB_REFRESH_ENCODING_INVALID');for(const key of ['format','mime','decoder'])requireThat(typeof asset.encoding[key]==='string','WEB_REFRESH_ENCODING_INVALID',asset.id);requireThat(asset.encoding.format_version==null||typeof asset.encoding.format_version==='string','WEB_REFRESH_ENCODING_INVALID');requireThat(Array.isArray(asset.encoding.companions??[]),'WEB_REFRESH_ENCODING_INVALID');for(const c of asset.encoding.companions??[]){closed(c,['path','role','mime'],'WEB_REFRESH_ENCODING_INVALID');requireThat(['path','role','mime'].every(k=>typeof c[k]==='string'),'WEB_REFRESH_ENCODING_INVALID');}
  const deferred=asset.encoding.on_demand;
  requireThat(deferred===undefined||typeof deferred==='boolean','WEB_REFRESH_ENCODING_INVALID',asset.id);
  requireThat(!deferred||asset.kind==='audio'||asset.kind==='data'&&asset.encoding.decoder==='bytes','WEB_REFRESH_ENCODING_UNSUPPORTED',asset.id);
 }
 requireThat([asset.source,...(asset.files??[])].every(name=>!/[#%]/.test(name)),'WEB_REFRESH_ASSET_PATH_UNSUPPORTED',asset.id);
 const records=[asset.source,...(asset.files??[])].map(name=>fileRecord(sourceFile(project,name),'content/'+name));
 const old=base.assets.find(a=>a.id===asset.id),matches=old&&sameSourceSpec(raw,old)&&records.every(r=>base.logical.get(r.path)?.sha256===r.sha256&&base.logical.get(r.path)?.bytes===r.bytes);
 if(matches){for(const r of records)put(files,r);reused.push(asset.id);return {...old};}
 requireThat(asset.import==null,'WEB_REFRESH_NEW_IMPORT_UNSUPPORTED',asset.id);
 requireThat(!['mesh3d','effekseer'].includes(asset.kind),'WEB_REFRESH_NEW_DERIVED_FORMAT_UNSUPPORTED',asset.id);
 requireThat((asset.files??[]).length===0,'WEB_REFRESH_NEW_COMPANIONS_UNSUPPORTED',asset.id);
 const encoding=encodingFor(asset);if(encoding!==undefined)asset.encoding=encoding;for(const r of records)put(files,r);return asset;
}
function validateFont(project,files,face,seen){
 closed(face,['family','source','weight','subset','on_demand'],'WEB_REFRESH_FONT_INVALID');const weight=face.weight??400;
 requireThat(face.subset===undefined||typeof face.subset==='boolean','WEB_REFRESH_FONT_INVALID');
 requireThat(face.on_demand===undefined||typeof face.on_demand==='boolean','WEB_REFRESH_FONT_INVALID');
 requireThat(typeof face.family==='string'&&Buffer.byteLength(face.family)>0&&Buffer.byteLength(face.family)<=128&&!/[\x00-\x1f\x7f]/.test(face.family)&&Number.isInteger(weight)&&weight>=100&&weight<=900&&typeof face.source==='string'&&/\.(ttf|otf)$/i.test(face.source),'WEB_REFRESH_FONT_INVALID');
 urlPath(face.source,'UI_FONT_PATH_INVALID');
 const key=JSON.stringify([face.family,weight]);requireThat(!seen.has(key),'UI_FONT_DUPLICATE');seen.add(key);put(files,fileRecord(sourceFile(project,face.source),'content/'+face.source));
 return{family:face.family,source:face.source,weight,...(face.on_demand?{on_demand:true}:{})};
}
// The refreshed player is a production player: like `game export web`, write the
// policy it runs. Undeclared means recover; declared fields default to strict.
export function resolveErrorPolicy(declared){
 if(declared===undefined)return {ui_capacity:'keep_previous',script_errors:'continue',max_consecutive_script_errors:60};
 requireThat(declared!==null&&typeof declared==='object'&&!Array.isArray(declared),'ERROR_POLICY_INVALID');
 closed(declared,['ui_capacity','script_errors','max_consecutive_script_errors'],'ERROR_POLICY_INVALID');
 const policy={ui_capacity:'fail',script_errors:'fail',max_consecutive_script_errors:60,...declared};
 requireThat(['fail','keep_previous'].includes(policy.ui_capacity)&&['fail','continue'].includes(policy.script_errors)&&Number.isInteger(policy.max_consecutive_script_errors)&&policy.max_consecutive_script_errors>=1&&policy.max_consecutive_script_errors<=3600,'ERROR_POLICY_INVALID');
 return policy;
}
// Same contract as crates/unone-cli/src/hosts/presentation.rs StartupScreen: a checked logo the export copies,
// and a #rrggbb background. The host writes both into index.html (web-export-host.mjs).
const STARTUP_LOGO_MAX_BYTES=1024*1024;
const STARTUP_LOGO_FORMATS={png:'png',jpg:'jpeg',jpeg:'jpeg',webp:'webp',svg:'svg'};
export function startupFor(project,files,startup){
 closed(startup,['logo','background'],'WEB_REFRESH_STARTUP_INVALID');const result={};
 if(startup.logo!=null){
  const logo=startup.logo;
  requireThat(typeof logo==='string'&&logo.length>0&&!/[\\:%?#\x00-\x1f\x7f]/.test(logo)&&!logo.startsWith('/')&&logo.split('/').every(part=>part&&part!=='.'&&part!=='..'),'STARTUP_LOGO_PATH_INVALID',String(logo));
  const format=STARTUP_LOGO_FORMATS[logo.includes('.')?logo.slice(logo.lastIndexOf('.')+1).toLowerCase():''];requireThat(format,'STARTUP_LOGO_FORMAT_UNSUPPORTED',logo);
  requireThat(fs.existsSync(path.join(project,...logo.split('/'))),'STARTUP_LOGO_MISSING',logo);
  const record=fileRecord(sourceFile(project,logo),'content/'+logo);requireThat(record.bytes>0&&record.bytes<=STARTUP_LOGO_MAX_BYTES,'STARTUP_LOGO_SIZE_INVALID',logo);
  const bytes=fs.readFileSync(record.source);
  const matches=format==='png'?bytes.subarray(0,8).equals(Buffer.from([0x89,0x50,0x4e,0x47,0x0d,0x0a,0x1a,0x0a])):format==='jpeg'?bytes.subarray(0,3).equals(Buffer.from([0xff,0xd8,0xff])):
   format==='webp'?bytes.length>=12&&bytes.toString('latin1',0,4)==='RIFF'&&bytes.toString('latin1',8,12)==='WEBP':(()=>{try{return new TextDecoder('utf-8',{fatal:true}).decode(bytes).includes('<svg');}catch{return false;}})();
  requireThat(matches,'STARTUP_LOGO_FORMAT_UNSUPPORTED',logo);put(files,record);result.logo=logo;
 }
 if(startup.background!=null){requireThat(typeof startup.background==='string'&&/^#[0-9a-fA-F]{6}$/.test(startup.background),'STARTUP_BACKGROUND_INVALID',String(startup.background));result.background=startup.background;}
 return result;
}
function pictureSettings(project,result,assets){
 const invalid='WEB_REFRESH_PRESENTATION_INVALID';
 for(const key of ['image_start_auto','load_all_first'])if(key in result)requireThat(typeof result[key]==='boolean',invalid,key);
 if('image_ahead'in result)requireThat(['order','all'].includes(result.image_ahead),invalid,'image_ahead');
 if('fetch_keep_bytes'in result)requireThat(Number.isSafeInteger(result.fetch_keep_bytes)&&result.fetch_keep_bytes>=0&&result.fetch_keep_bytes<=256*1024*1024,invalid,'fetch_keep_bytes');
 if('image_keep_bytes'in result)requireThat(Number.isSafeInteger(result.image_keep_bytes)&&result.image_keep_bytes>=0&&result.image_keep_bytes<=256*1024*1024,invalid,'image_keep_bytes');
 requireThat(!result.load_all_first||result.image_keep_bytes,'LOAD_ALL_FIRST_KEEPS_NOTHING');
 const pictures=new Set(assets.filter(a=>a.kind==='texture2d').map(a=>a.id));
 let saved;
 if(result.image_start_auto!==false&&!result.load_all_first&&pictures.size){
  try{saved=json(sourceFile(project,'player.first-pictures.json'),16<<20);}catch{}
 }
 for(const [key,max] of [['image_start',512],['image_order',16384]]){
  if(saved?.version!==2||saved.adopted!==true||!Array.isArray(saved[key]))continue;
  const ids=[...new Set(saved[key].filter(id=>pictures.has(id)))];
  if(ids.length&&ids.length<=max)result[key]=ids;
 }
 delete result.image_start_auto;
 if(!result.load_all_first)delete result.load_all_first;
 if(!result.image_keep_bytes)delete result.image_keep_bytes;
}
function presentationFor(project,files,base,assets){
 const file=path.join(project,'player.presentation.json');const raw=fs.existsSync(file)?json(sourceFile(project,'player.presentation.json')):{};
 requireThat(!('image_start'in raw)&&!('image_order'in raw),'LOAD_ORDER_REMOVED','use player.scenes.json (docs/scenes.md)');
 const allowed=['ui_text_atlas_size','texture_cache','spatial_backend','renderer_mode','renderer_module','renderer_files','ui','bloom','antialias','projected_raster','projected_material_profile','physical_input','show_performance','runtime_backend','simulate_ahead','job_policy','interpolation','interpolate_instances','render_extensions','without_gpu','error_policy','startup','windows_gpu_memory','image_start_auto','image_ahead','image_keep_bytes','fetch_keep_bytes','load_all_first'];closed(raw,allowed,'WEB_REFRESH_PRESENTATION_INVALID');
 if(Object.hasOwn(raw,'windows_gpu_memory'))requireThat(['performance','memory_usage'].includes(raw.windows_gpu_memory),'WEB_REFRESH_PRESENTATION_INVALID','windows_gpu_memory');
 requireThat((raw.renderer_mode??'official')==='official'&&raw.renderer_module==null&&(raw.renderer_files??[]).length===0,'WEB_REFRESH_OFFICIAL_ONLY');
 const result={spatial_backend:'cpu',renderer_mode:'official',renderer_module:null,renderer_files:[],ui:{font_source:null,font_family:null,fonts:[]},bloom:false,show_performance:false,runtime_backend:'main',job_policy:{mode:'auto',max_workers:2,memory_budget_mb:128},interpolation:false,interpolate_instances:[],...raw};
 delete result.windows_gpu_memory;
 pictureSettings(project,result,assets);
 for(const key of ['bloom','show_performance','interpolation'])requireThat(typeof result[key]==='boolean','WEB_REFRESH_PRESENTATION_INVALID',key);
 requireThat(['cpu','gpu','auto'].includes(result.spatial_backend)&&['main','worker'].includes(result.runtime_backend),'WEB_REFRESH_PRESENTATION_INVALID');
 // Like game export web: an undeclared or false simulate_ahead is not written.
 if(!result.simulate_ahead&&result.simulate_ahead!==undefined){requireThat(result.simulate_ahead===false,'WEB_REFRESH_PRESENTATION_INVALID','simulate_ahead');delete result.simulate_ahead;}
 requireThat(result.simulate_ahead===undefined||result.simulate_ahead===true&&result.runtime_backend==='worker'&&result.physical_input==null,'WEB_REFRESH_PRESENTATION_INVALID','simulate_ahead');
 closed(result.job_policy,['mode','max_workers','memory_budget_mb'],'WEB_REFRESH_JOB_POLICY_INVALID');result.job_policy={mode:'auto',max_workers:2,memory_budget_mb:128,...result.job_policy};requireThat(['auto','inline','workers'].includes(result.job_policy.mode)&&Number.isInteger(result.job_policy.max_workers)&&result.job_policy.max_workers>=0&&result.job_policy.max_workers<=4&&Number.isInteger(result.job_policy.memory_budget_mb)&&result.job_policy.memory_budget_mb>=0&&result.job_policy.memory_budget_mb<=1024,'WEB_REFRESH_JOB_POLICY_INVALID');
 result.error_policy=resolveErrorPolicy(raw.error_policy);
 // The Web player reads the startup screen from index.html (web-export-host.mjs); like game export web,
 // presentation.json also keeps it, where the native player reads it.
 if(raw.startup==null)delete result.startup;else result.startup=startupFor(project,files,raw.startup);
 // Font subsetting is a game export/prepare step; this refresh ships faces whole and reports it.
 closed(result.ui,['font_source','font_family','fonts','font_subset'],'WEB_REFRESH_FONT_INVALID');result.ui={font_source:null,font_family:null,fonts:[],...result.ui};delete result.ui.font_subset;const seen=new Set();
 Object.defineProperty(result,'fontSubsetSkipped',{value:Array.isArray(result.ui.fonts)&&result.ui.fonts.some(face=>face?.subset===true),enumerable:false});requireThat(Array.isArray(result.ui.fonts)&&result.ui.fonts.length+Number(result.ui.font_source!=null)<=32,'UI_FONT_LIMIT');result.ui.fonts=result.ui.fonts.map(face=>validateFont(project,files,face,seen));
 if(result.ui.font_source!=null){requireThat(typeof result.ui.font_family==='string','UI_FONT_FAMILY_REQUIRED');validateFont(project,files,{family:result.ui.font_family,source:result.ui.font_source,weight:400},seen);}
 requireThat(Array.isArray(result.render_extensions??[])&&Array.isArray(result.interpolate_instances),'WEB_REFRESH_PRESENTATION_INVALID');const kinds=new Set();
 for(const extension of result.render_extensions??[]){closed(extension,['kind','module','files'],'RENDER_EXTENSION_INVALID');requireThat(typeof extension.kind==='string'&&/^[a-z0-9._-]{1,64}$/.test(extension.kind)&&extension.kind.includes('.')&&!kinds.has(extension.kind)&&typeof extension.module==='string'&&/\.(mjs|js)$/.test(extension.module)&&Array.isArray(extension.files??[]),'RENDER_EXTENSION_INVALID');kinds.add(extension.kind);for(const name of new Set([extension.module,...(extension.files??[])]))put(files,fileRecord(sourceFile(project,urlPath(name,'RENDER_EXTENSION_PATH_INVALID')),'content/'+name));}
 if(Object.hasOwn(raw,'without_gpu')){
  const declared=raw.without_gpu;closed(declared,['draw','module','files','looks'],'WITHOUT_GPU_INVALID');requireThat(['auto','paint'].includes(declared.draw??'auto')&&(declared.module===undefined?declared.files===undefined:typeof declared.module==='string'&&/\.m?js$/.test(declared.module))&&Array.isArray(declared.files??[])&&declared.looks!==null&&typeof(declared.looks??{})==='object','WITHOUT_GPU_INVALID');
  for(const name of [declared.module,...declared.files??[]].filter(Boolean))put(files,fileRecord(sourceFile(project,urlPath(name,'WITHOUT_GPU_INVALID')),'content/'+name));
 }
 return result;
}
export function assembleContent(project,base){
 const rawConfig=json(sourceFile(project,'project.unone.json')),config=structuredClone(rawConfig);
 requireThat(config&&typeof config==='object'&&!Array.isArray(config),'WEB_REFRESH_PROJECT_INVALID');
 requireThat(config.import==null,'WEB_REFRESH_IMPORT_PIPELINE_UNSUPPORTED','run/validate imports separately; this tool never executes importers');
 delete config.import;
 delete config.types_script;if(Array.isArray(config.ui_previews))for(const preview of config.ui_previews)delete preview.save_fixture;
 const files=new Map(),oldAssets=base.logical.get('content/assets.json');const baseAssets=oldAssets?json(oldAssets.source):{assets:[]};const oldPresentation=base.logical.get('content/presentation.json');
 const assetManifest=config.asset_manifest?json(sourceFile(project,config.asset_manifest)):{version:1,assets:[]};closed(assetManifest,['version','assets'],'WEB_REFRESH_ASSET_MANIFEST_INVALID');requireThat((assetManifest.version??1)===1&&Array.isArray(assetManifest.assets),'WEB_REFRESH_ASSET_MANIFEST_INVALID');
 const reused=[],ids=new Set(),assets={version:1,assets:assetManifest.assets.map(raw=>{closed(raw,assetFields,'WEB_REFRESH_ASSET_INVALID');requireThat(!ids.has(raw.id),'ASSET_MANIFEST_DUPLICATE_ID',raw.id);ids.add(raw.id);return assetRecord(project,{logical:base.logical,assets:baseAssets.assets??[]},raw,files,reused);})};
 const entry=config.entry_script??'scripts/main.luau',script=text(sourceFile(project,entry)),script_modules=readModules(project,entry),scene=config.main_scene?json(sourceFile(project,config.main_scene)):null,job_sources={};
 for(const [id,name]of Object.entries(config.job_scripts??{}))Object.defineProperty(job_sources,id,{value:text(sourceFile(project,name)),enumerable:true});
 const payload={config,job_sources,script,scene,...(Object.keys(script_modules).length?{script_modules}:{})};
 // Like the CLI export: record the image plan's group names so every player
 // checks api.assets.imageGroups names the same way.
 if(fs.existsSync(path.join(project,'player.image-assets.json'))){
  const plan=json(sourceFile(project,'player.image-assets.json'));
  requireThat(plan&&plan.groups&&typeof plan.groups==='object'&&!Array.isArray(plan.groups),'WEB_REFRESH_IMAGE_PLAN_INVALID','groups');
  const names=Object.keys(plan.groups).sort(order);if(names.length)payload.image_groups=names;
  if(plan.streamable!==undefined){
   requireThat(Array.isArray(plan.streamable),'WEB_REFRESH_IMAGE_PLAN_INVALID','streamable');
   if(plan.streamable.length)payload.image_streams=plan.streamable;
  }
 }
 const dataSources=new Map();
 const data=assets.assets.filter(asset=>asset.kind==='data').map(asset=>{
  const record=files.get('content/'+asset.source);
  if(!dataSources.has(record.sha256))dataSources.set(record.sha256,asset.source);
  const row={id:asset.id,source:dataSources.get(record.sha256),loader:asset.encoding?.decoder??'bytes'};
  if(asset.encoding?.on_demand)row.on_demand=true;
  return row;
 });
 if(data.length)payload.data_assets=data;
 const declared=new Map(assets.assets.map(a=>[a.id,a]));for(const entity of scene?.entities??[]){if(entity.sprite)requireThat(declared.get(entity.sprite.asset)?.kind==='texture2d','WEB_REFRESH_SPRITE_ASSET_UNDECLARED',entity.sprite.asset);if(entity.mesh3d)requireThat(['mesh://primitive/box','mesh://primitive/sphere'].includes(entity.mesh3d.asset)||declared.get(entity.mesh3d.asset)?.kind==='mesh3d','WEB_REFRESH_MESH_ASSET_UNDECLARED',entity.mesh3d.asset);}
 const presentation=presentationFor(project,files,oldPresentation?json(oldPresentation.source):{},assets.assets);
 put(files,dataRecord('content/project.json',encodeJson(payload)));put(files,dataRecord('content/assets.json',encodeJson(assets)));put(files,dataRecord('content/presentation.json',encodeJson(presentation)));
 const startupData=data.filter(row=>!row.on_demand).map(row=>({id:row.id,source:files.get('content/'+row.source).source}));
 return{files,payload,assets,presentation,font_subset_skipped:presentation.fontSubsetSkipped,rawConfig,data:startupData,reused,project_pins:{config_sha256:fileRecord(sourceFile(project,'project.unone.json'),'').sha256,script_sha256:fileRecord(sourceFile(project,entry),'').sha256,module_sources:Object.keys(script_modules).sort(order)}};
}

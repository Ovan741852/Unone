import fs from 'node:fs';
import {sourceFile,fileRecord,text,sha,order,requireThat,dataRecord,put} from './web-export-files.mjs';

// A Rust module's file and every file under its directory, so the pin covers the
// whole module however its code is split across files.
function moduleFiles(root,module){
 const found=[module+'.rs'],pending=[module];
 while(pending.length){const dir=pending.pop();if(!fs.existsSync(root+'/'+dir))continue;for(const item of fs.readdirSync(root+'/'+dir,{withFileTypes:true})){const name=dir+'/'+item.name;if(item.isDirectory())pending.push(name);else if(name.endsWith('.rs'))found.push(name);}}
 return found;
}
export function inspectHostSnapshot(root){
 const exporter=text(sourceFile(root,'crates/unone-cli/src/export/templates.rs'));
 const list=exporter.match(/pub\(crate\) const WEB_FILES: &\[&str\] = &\[([\s\S]*?)\];/);
 requireThat(list,'WEB_REFRESH_HOST_CONTRACT','Rust WEB_FILES not found');
 const names=[...list[1].matchAll(/"([^"\r\n]+)"/g)].map(m=>'web/'+m[1]);
 requireThat(names.length>80&&new Set(names).size===names.length,'WEB_REFRESH_HOST_CONTRACT','WEB_FILES inventory');
 const ktx2=exporter.match(/pub\(crate\) const KTX2_FILES: &\[&str\] =\s*&\[([\s\S]*?)\];/);
 requireThat(ktx2,'WEB_REFRESH_HOST_CONTRACT','Rust KTX2_FILES not found');
 const ktx2Files=[...ktx2[1].matchAll(/"([^"\r\n]+)"/g)].map(m=>'web/'+m[1]);
 const optional=[...['effekseer.js','effekseer.wasm','LICENSE'].map(name=>'web/vendor/effekseer/'+name).filter(name=>fs.existsSync(root+'/'+name)),...ktx2Files];
 // The exporter and the host contract are pinned whole: export.rs with export/, hosts.rs with hosts/.
 const all=[...names,...optional,'web/player/index.html',...moduleFiles(root,'crates/unone-cli/src/export'),'crates/unone-engine/src/systems.rs',...moduleFiles(root,'crates/unone-cli/src/hosts')].sort(order);
 const files=all.map(name=>fileRecord(sourceFile(root,name),name));
 return{sha256:sha(Buffer.from(JSON.stringify(files.map(f=>[f.path,f.sha256])))),files,web_files:names,ktx2_files:ktx2Files};
}
export function resolveSystems(root,declared={}){
 const source=text(sourceFile(root,'crates/unone-engine/src/systems.rs')),defaults=new Map();
 const expression=/descriptor\(\s*"([^"\r\n]+)",\s*"(?:[^"\\]|\\.)*",\s*SystemStatus::\w+,\s*(true|false),\s*(true|false),/g;
 for(const m of source.matchAll(expression))defaults.set(m[1],{enabled:m[2]==='true',optional:m[3]==='true'});
 requireThat(defaults.size>=15&&defaults.has('world')&&defaults.has('ui'),'WEB_REFRESH_SYSTEM_CONTRACT');
 requireThat(declared&&typeof declared==='object'&&!Array.isArray(declared),'WEB_REFRESH_SYSTEMS_INVALID');
 for(const [name,on]of Object.entries(declared)){const d=defaults.get(name);requireThat(d&&typeof on==='boolean'&&(on||d.optional),'WEB_REFRESH_SYSTEMS_INVALID',name);d.enabled=on;}
 return [...defaults].filter(([,d])=>d.enabled).map(([name])=>name).sort(order);
}
function replace(text,from,to){requireThat(text.split(from).length===2,'WEB_REFRESH_HOST_CONTRACT',from);return text.replace(from,to);}
const disabledUi=new Set(['shared/ui-tree.js','shared/canvas-ui.mjs','shared/ui-text-input.mjs','shared/ui-cursor.mjs','shared/ui-style.mjs','shared/ui-presentation.mjs','shared/ui-image-batch.mjs','shared/ui-scroll.mjs','shared/ui-follow.mjs','shared/ui-contract.mjs','shared/ui-geometry.mjs','renderer/ui-gpu.js']);
const profileMarkers=['PROFILE_IMPORT','PROFILE_INIT','PROFILE_FRAME','PROFILE_INPUT','PROFILE_TICK_END','PROFILE_TICK','PROFILE_POST_TICK','PROFILE_WAKE','PROFILE_ERROR','DEVELOPER_IMPORT','DEVELOPER_FAIL','DEVELOPER_CONNECT'];
function player(source,on,ktx2){
 // Source refresh has no sealed packs.
 source=replace(source,"import {createContentPacks} from '../shared/content-packs.mjs';",'const createContentPacks=null;');
 if(!ktx2)source=replace(source,"import {KTX2_IMAGE_SUPPORT} from '../shared/ktx2-transcoder.mjs';",'const KTX2_IMAGE_SUPPORT = null;');
 if(!on.has('ui')){
  source=replace(source,"import {createCanvasUi,loadPresentationFonts} from '../shared/canvas-ui.mjs';","const disabledUiCompleted=Object.freeze({status:'completed'});const createCanvasUi=()=>({draw:()=>disabledUiCompleted,ready:async()=>{},pointer(){return false},hitTest(){return null},releaseAll(){},setFont(){},setAssetObserver(){},assetDiagnostics:()=>null,report:()=>({backend:'disabled',nodes:0,render_regions:0,assets:[],diagnostics:[]})});const loadPresentationFonts=async()=>{};");
  source=replace(source,"import {createUiTextInputHost} from '../shared/ui-text-input.mjs';","const createUiTextInputHost=()=>({draw:s=>s,pointer:()=>false,routeKey:()=>false,setExternalInput(){},suspend(){},dispose(){}});");
  source=replace(source,"import {createUiCursorHost,loadCursorImage} from '../shared/ui-cursor.mjs';","const createUiCursorHost=()=>({update:()=>disabledUiCompleted,ready:async()=>{},dispose(){},report:()=>({kind:'default'})});const loadCursorImage=async()=>null;");
  source=replace(source,"import {createUiScrollHost} from '../shared/ui-scroll.mjs';","const createUiScrollHost=()=>({draw:s=>s,pointer:()=>false,routeKey:()=>false,routeWheel:()=>false,setExternalInput(){},cancel(){},dispose(){}});");
  source=replace(source,"import {createUiFollow} from '../shared/ui-follow.mjs';","const createUiFollow=()=>({resolve:s=>s});");
 }
 if(!on.has('audio'))source=replace(source,"import {createAudioPlayback} from '../shared/audio-playback.js';","const createAudioPlayback=async()=>null;");
 if(!on.has('save')){
  source=replace(source,'const next=serializedSavePayload(snapshot);if(next!==saved){localStorage.setItem(key,next);saved=next;}','');
  source=replace(source,"try{saved=localStorage.getItem(key);if(host.restore)saved=await host.restore(saved);project.restored_save=JSON.parse(saved??'null');}catch(error){throw new Error(`SAVE_READ_FAILED: ${error.message}`);}", 'project.restored_save=null;');
 }
 for(const marker of profileMarkers)source=replace(source,`/* ${marker} */`,'');return source;
}
export function assembleHost(root,inspection,enabled,runtime,assets){
 const on=new Set(enabled),files=new Map(),pins=new Map(inspection.files.map(f=>[f.path,f]));
 // As export.rs uses_ktx2: the Basis transcoder ships only with a KTX2 asset.
 const ktx2=assets.assets.some(a=>a.encoding?.format==='ktx2'||String(a.source??'').toLowerCase().endsWith('.ktx2'));
 for(const name of inspection.web_files){const short=name.slice(4);if(short==='shared/content-packs.mjs'||short==='shared/profile-window.js'||!on.has('audio')&&short==='shared/audio-playback.js'||!on.has('ui')&&disabledUi.has(short)||!on.has('effekseer')&&short==='renderer/effekseer.js'||!on.has('particle')&&short==='renderer/particle-overlay.js'||short==='vendor/rapier/LICENSE'&&!runtime.compiled_systems.includes('physics3d'))continue;
  let bytes=fs.readFileSync(sourceFile(root,name));
  requireThat(sha(bytes)===pins.get(name)?.sha256&&bytes.length===pins.get(name)?.bytes,'WEB_REFRESH_HOST_CHANGED',name);
  if(short==='renderer/three.js'){let value=new TextDecoder('utf-8',{fatal:true}).decode(bytes);if(!on.has('particle'))value=replace(replace(value,"import {createParticleOverlay} from './particle-overlay.js';",'const createParticleOverlay=()=>null;'),'import { createParticleRenderer } from "./particles.js?build=particle-fx-v1";','const createParticleRenderer=()=>({draw(){},clear(){},contextLost(_retire){},dispose(){},count:0,debugBatches:[],metrics:()=>({groups:0,capacity:0,instance_buffer_bytes:0,compactions:0})});');if(!on.has('effekseer'))value=replace(value,"import {createEffects} from './effekseer.js';",'const createEffects=async()=>null;');if(!on.has('ui'))value=replace(value,"import {createGpuUi} from './ui-gpu.js';",'const createGpuUi=()=>null;');bytes=Buffer.from(value);}
  if(short==='renderer/open-surface.js')bytes=Buffer.from(replace(new TextDecoder('utf-8',{fatal:true}).decode(bytes),'../vendor/three/three.module.js','../vendor/three/three.player.min.js'));
  if(short==='player/main.js')bytes=Buffer.from(player(new TextDecoder('utf-8',{fatal:true}).decode(bytes),on,ktx2));
  put(files,dataRecord(name,bytes));
 }
 if(on.has('effekseer')||assets.assets.some(a=>a.kind==='effekseer'))for(const name of ['effekseer.js','effekseer.wasm','LICENSE']){const rel='web/vendor/effekseer/'+name;put(files,fileRecord(sourceFile(root,rel),rel));}
 if(ktx2)for(const rel of inspection.ktx2_files){const bytes=fs.readFileSync(sourceFile(root,rel));requireThat(sha(bytes)===pins.get(rel)?.sha256,'WEB_REFRESH_HOST_CHANGED',rel);put(files,dataRecord(rel,bytes));}
 let html=text(sourceFile(root,'web/player/index.html'));requireThat(!/<base\b/i.test(html)&&html.split('<head>').length===2&&html.split('</head>').length===2,'WEB_REFRESH_HTML_CONTRACT');html=replace(html,'__RUNTIME_JS__',runtime.javascript);
 return{files,html};
}

// Writes the project's startup screen into the player page, exactly as crates/unone-cli/src/export/presentation.rs
// apply_startup_screen does: the logo replaces the Unone logo region, the background themes the screen.
const STARTUP_DARK_TEXT='#111827',STARTUP_LIGHT_TEXT='#f3f4f6',STARTUP_LIGHT_THEME_COLORS=';--startup-accent:#0369a1;--startup-error:#b91c1c';
const htmlAttribute=value=>value.replaceAll('&','&amp;').replaceAll('"','&quot;').replaceAll("'",'&#39;').replaceAll('<','&lt;').replaceAll('>','&gt;');
function relativeLuminance(color){const channel=at=>{const value=parseInt(color.slice(at,at+2),16)/255;return value<=0.04045?value/12.92:((value+0.055)/1.055)**2.4;};return 0.2126*channel(1)+0.7152*channel(3)+0.0722*channel(5);}
export function startupForeground(background){const back=relativeLuminance(background),dark=relativeLuminance(STARTUP_DARK_TEXT),light=relativeLuminance(STARTUP_LIGHT_TEXT);return (back+0.05)/(dark+0.05)>(light+0.05)/(back+0.05)?STARTUP_DARK_TEXT:STARTUP_LIGHT_TEXT;}
export function applyStartupScreen(html,startup,name){
 if(!startup)return html;
 if(startup.logo!=null){const begin='<!--UNONE_STARTUP_LOGO-->',end='<!--/UNONE_STARTUP_LOGO-->',from=html.indexOf(begin),to=html.indexOf(end);
  requireThat(html.split(begin).length===2&&html.split(end).length===2&&from<to,'PLAYER_TEMPLATE_CONTRACT_CHANGED','expected one startup logo region');
  html=html.slice(0,from)+`<img class="unone-startup-logo" src="content/${htmlAttribute(startup.logo)}" alt="${htmlAttribute(name)}">`+html.slice(to+end.length);}
 if(startup.background!=null){const background=startup.background.toLowerCase();const foreground=startupForeground(background);html=replace(html,'/*UNONE_STARTUP_THEME*/',`#unone-startup{--startup-bg:${background};--startup-fg:${foreground}${foreground===STARTUP_DARK_TEXT?STARTUP_LIGHT_THEME_COLORS:''}}`);}
 return html;
}

// Same bounded literal-specifier scope as the Rust exporter: not JS execution.
function tokens(source){const out=[];let i=0;while(i<source.length){const c=source[i];if(/\s/.test(c)){i++;continue;}if(source.startsWith('//',i)){i=source.indexOf('\n',i);if(i<0)break;continue;}if(source.startsWith('/*',i)){const end=source.indexOf('*/',i+2);i=end<0?source.length:end+2;continue;}if(c==='"'||c==="'"||c==='`'){let value='',quote=c;i++;while(i<source.length){const next=source[i++];if(next===quote)break;if(next==='\\'&&i<source.length)value+=source[i++];else value+=next;}if(quote!=='`')out.push({text:value});continue;}if(/[A-Za-z_$]/.test(c)){const start=i++;while(i<source.length&&/[A-Za-z0-9_$]/.test(source[i]))i++;out.push({name:source.slice(start,i)});continue;}if(c==='/'){const last=out.at(-1);if(!last||last.punct&&'(=:[,!;?{'.includes(last.punct)||['return','case','throw'].includes(last.name)){i++;let cls=false;while(i<source.length){const n=source[i++];if(n==='\\')i++;else if(n==='[')cls=true;else if(n===']')cls=false;else if(n==='/'&&!cls)break;}while(/[a-z]/i.test(source[i]??'')&&i<source.length)i++;out.push({punct:'/'});continue;}}out.push({punct:c});i++;}return out;}
// Every literal specifier as [specifier, loaded before the module runs].
function specifiers(source){const t=tokens(source),specs=[];for(let i=0;i<t.length;i++){const v=t[i];if(v.name==='import'&&t[i-1]?.punct!=='.'||v.name==='export'&&['{','*'].includes(t[i+1]?.punct)){if(t[i+1]?.text)specs.push([t[i+1].text,true]);else if(t[i+1]?.punct==='('){if(t[i+2]?.text)specs.push([t[i+2].text,false]);}else if(t[i+1]?.punct!=='.')for(let j=i+1;j<t.length&&t[j].punct!==';';j++)if(t[j].name==='from'){if(t[j+1]?.text)specs.push([t[j+1].text,true]);break;}}
 if(v.name==='new'&&t[i+1]?.name==='URL'&&t[i+2]?.punct==='('&&t[i+3]?.text&&t[i+4]?.punct===','&&t[i+5]?.name==='import'&&t[i+6]?.punct==='.'&&t[i+7]?.name==='meta'&&t[i+8]?.punct==='.'&&t[i+9]?.name==='url')specs.push([t[i+3].text,false]);}return specs;}
const moduleText=file=>new TextDecoder('utf-8',{fatal:true}).decode(file.data??fs.readFileSync(file.source));
function resolveSpecifier(name,spec){if(/^(?:https?|data|blob):/.test(spec))return null;requireThat(spec.startsWith('.')&&!/[\\%\x00]/.test(spec),'WEB_REFRESH_MODULE_SPECIFIER',name+' -> '+spec);const parts=name.split('/');parts.pop();for(const p of spec.split(/[?#]/)[0].split('/')){if(p==='.'||p==='')continue;if(p==='..')requireThat(parts.pop(),'WEB_REFRESH_MODULE_ESCAPE',spec);else parts.push(p);}return parts.join('/');}
export function validateDependencies(files){let edges=0;for(const [name,file]of files){if(!/\.m?js$/.test(name))continue;
 for(const [spec]of specifiers(moduleText(file))){const target=resolveSpecifier(name,spec);if(target===null)continue;requireThat(files.has(target),'WEB_MODULE_DEPENDENCY_MISSING',name+' -> '+spec);edges++;}}
 return edges;
}

const address=source=>source.replace(/[% #?]/g,c=>'%'+c.charCodeAt(0).toString(16).toUpperCase()).replace(/&/g,'&amp;').replace(/"/g,'&quot;');
export function imagePreloads(ids,assets){
 return ids.map(id=>{
  const asset=assets.find(a=>a.id===id&&a.kind==='texture2d');requireThat(asset,'IMAGE_START_UNKNOWN',id);
  const kind=/\.ktx2$/i.test(asset.source)?'as="fetch" crossorigin':'as="image"';
  return '<link rel="preload" '+kind+' href="content/'+address(asset.source)+'">';
 }).join('');
}

// Names every file startup needs in the page, exactly as crates/unone-cli/src/export/preload.rs does and for its reasons.
export function addStartupPreloads(html,files,presentation,runtime){
 const player='web/player/main.js',three='web/vendor/three/three.player.min.js',tag='<script type="module" src="web/player/main.js">';let links=`<meta name="asset-loading" content="${presentation.load_all_first?'everything':'on-demand'}">`;
 if((presentation.runtime_backend??'main')==='main')links+=`<link rel="preload" as="fetch" crossorigin href="runtime/${runtime.wasm}"><link rel="preload" as="script" href="runtime/${runtime.javascript}">`;
 for(const name of ['content/script.luaubc','content/script-modules.luaubc'])if(files.has(name))links+=`<link rel="preload" as="fetch" crossorigin href="${name}">`;
 const read=name=>files.has(name)?JSON.parse(moduleText(files.get(name))):{};
 const data=new Set([...read('content/project.json').data_assets??[],...read('content/presentation.json').ui?.fonts??[]].filter(entry=>entry.on_demand!==true&&files.has('content/'+entry.source)).map(entry=>entry.source));
 for(const source of data)links+=`<link rel="preload" as="fetch" crossorigin href="content/${address(source)}">`;
 // Every module an entry imports by itself, level by level.
 const graph=entry=>{const found=[],seen=new Set([entry]),queue=[entry];
  for(const name of queue)for(const [spec,fixed]of specifiers(moduleText(files.get(name)))){const target=fixed?resolveSpecifier(name,spec):null;if(target===null||seen.has(target))continue;seen.add(target);queue.push(target);const query=spec.indexOf('?');found.push(target+(query<0?'':spec.slice(query)));}
  return found;};
 const found=graph(player),adapter='web/renderer/three.js';
 if((presentation.renderer_mode??'official')==='official'&&files.has(adapter))for(const name of [adapter,...graph(adapter)])if(!found.includes(name))found.push(name);
 if(files.has(three))found.push(three);
 if(presentation.renderer_mode==='custom')for(const file of presentation.renderer_files??[])if(/\.m?js$/.test(file)&&files.has('content/'+file))found.push('content/'+file);
 for(const name of found)links+=`<link rel="modulepreload" href="${name}">`;
 if(presentation.image_start?.length)links+=imagePreloads(presentation.image_start,read('content/assets.json').assets);
 return replace(html,tag,links+tag);
}

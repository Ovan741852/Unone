// What the export's presentation and the page's address choose for this run.
import {THREE_LIBRARY_URL} from '../renderer/open-surface.js';
import {rendererModuleUrls} from '../shared/renderer-selection.mjs';

const asked=name=>new URLSearchParams(location.search).get(name);

export const isOfficial=presentation=>(presentation.renderer_mode??'official')==='official';
export const isChecked=presentation=>presentation.projected_raster==='upper_left_checked';
export const runtimeUrl=()=>new URL(document.querySelector('meta[name="unone-runtime"]').content,document.baseURI).href;
// A game's rules run beside the page, in a Worker, wherever one opens. `?backend=main` and `?backend=worker` are for measuring.
export const runtimeKind=()=>asked('backend')??'auto';

// The player only presents: it skips the per-tick observation digest (?digest=1 keeps it for comparisons).
export const keepsDigest=()=>asked('digest')==='1';

// The page reads only the observation keys its presentation declares (its own host extensions);
// undeclared, ?unone_observations=all or ?digest=1 keep every observation for tools.
export function observationKeys({observation_keys}){
 return asked('unone_observations')==='all'||keepsDigest()||!Array.isArray(observation_keys)?null:observation_keys;
}

/** The declared input profile; undefined where the game takes the browser's events as they come. */
export function physicalProfile(presentation){
 const profile=presentation.physical_input;
 if(profile!==undefined&&(profile!=='ordered_physical_v1'||!isOfficial(presentation)))throw Error('INPUT_PHYSICAL_PROFILE_UNSUPPORTED: official Web ordered_physical_v1 only');
 return profile;
}

export const needsPhysicalViewport=presentation=>presentation.physical_input!==undefined||isChecked(presentation)||presentation.projected_material_profile!==undefined;

// simulate_ahead needs the simulation in its own thread; `?ahead=0` and `?ahead=1` compare both orders in one export.
export function simulatesAhead(presentation,kind){
 const ahead=asked('ahead'),on=kind==='worker'&&(ahead===null?presentation.simulate_ahead===true:ahead==='1');
 if(on&&presentation.physical_input!==undefined)throw Error('SIMULATE_AHEAD_PHYSICAL_INPUT_UNSUPPORTED: ordered physical input owns one tick at a time');
 return on;
}

/** Whether a display faster than the simulation finds a publication that is already on screen, whole. */
export const drawsBetweenTicks=(presentation,renderer)=>
 presentation.interpolation===true||!isOfficial(presentation)||!!presentation.render_extensions?.length||renderer?.animates?.()!==false;

// Start fetching what later startup steps need but that does not depend on images or fonts: the runtime script and
// its WebAssembly (downloaded and compiled, not instantiated), the simulation's Worker, the renderer's modules and the WebGL library (fetched and
// parsed by modulepreload, not evaluated). Over a slow link these used to wait for image preparation one after another.
// Order and failure behaviour do not change: Core is still constructed only after images, and a failed fetch here is
// reported by the step that needs it.
export function warmStartup(presentation,{prefetchRuntime,picksWorker,warmWorker}){
 const forWorker=runtimeKind()!=='main'&&picksWorker();
 prefetchRuntime(runtimeUrl(),{forWorker});
 if(forWorker)warmWorker();
 const probe=document.createElement('link');
 if(!probe.relList?.supports?.('modulepreload'))return;
 for(const href of new Set([THREE_LIBRARY_URL,...rendererModuleUrls(presentation)])){
  const link=document.createElement('link');
  link.rel='modulepreload';link.href=href;document.head.append(link);
 }
}

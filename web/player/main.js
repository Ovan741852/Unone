// The player of an export: it puts the parts together, starts the game and ends it. Each part owns its own state and says
// at its top what that is; what an export leaves out, or a test replaces, is imported here only and handed on.
import * as host from './host.js';
import {createSurfaceRenderer} from '../renderer/open-surface.js';
import {createPlayerRenderer,createRendererDisposer} from '../shared/renderer-selection.mjs';
import {createCanvasUi,loadPresentationFonts} from '../shared/canvas-ui.mjs';
import {createUiTextInputHost} from '../shared/ui-text-input.mjs';
import {createUiCursorHost,loadCursorImage} from '../shared/ui-cursor.mjs';
import {createUiScrollHost} from '../shared/ui-scroll.mjs';
import {createUiFollow} from '../shared/ui-follow.mjs';
import {createHostInput,createRendererHostActions} from '../shared/host-input.js';
import {createPlaybackClocks} from '../shared/async-scheduler.mjs';
import {createRuntimeBackend,picksWorker,warmWorker} from '../shared/runtime-backend.mjs';
import {createImageAhead} from '../shared/image-ahead.mjs';
import {createImageFiles} from '../shared/image-files.mjs';
import {prefetchRuntime} from '../shared/runtime-core.mjs';
import {createImageGroupHost} from '../shared/image-group-host.mjs';
import {fetchContentBytes,fetchProjectData,playerSeed} from '../shared/load-project.js';
import {createPresentationInterpolator} from '../shared/presentation-interpolation.mjs';
import {createAudioPlayback} from '../shared/audio-playback.js';
import {createLoadAllFirst} from '../shared/load-all-first.mjs';
import {createContentPacks} from '../shared/content-packs.mjs';
import {requireAssetEncoding,createAssetCatalog} from '../shared/asset-encoding.js';
import {createImageAssetBroker,installPlayerAssetGroups,installKtx2Images} from '../shared/image-broker.js';
import {KTX2_IMAGE_SUPPORT} from '../shared/ktx2-transcoder.mjs';
import {publishRasterState,assertRasterReady} from '../shared/raster-diagnostics.mjs';
import {abortable,adoptStartupRenderer,completeStartupPresentation,startupCancelled} from '../shared/startup-presentation.mjs';
import {createPlayerCompletionMetrics} from '../shared/player-completion.mjs';
import {installImageFitAccessor} from '../renderer/image-fit.js';
import {playerErrorPolicy,createRecoveryReporter,createPlayerErrorChannel} from '../shared/player-errors.mjs';
import {createStartupScreen} from '../shared/startup-screen.mjs';
import {startHostData} from '../shared/page-facts.mjs';
import {contentUrl,earlyPacks,json,withCatalog} from './content.mjs';
import {assertRequiredImagePreparation,everyPicture,readImagePreloadPlan,texturesOf} from './image-plan.mjs';
import * as launch from './launch.mjs';
import {createRenderWorld} from './render-world.mjs';
import {createPlaybackLifecycle} from './playback-lifecycle.mjs';
import {createPlayerProfile} from './profile.mjs';
import {createSession} from './session.mjs';
import {createScreen} from './screen.mjs';
import {createStage} from './stage.mjs';
import {createUiHosts} from './ui-hosts.mjs';
import {createControls} from './controls.mjs';
import {createAway} from './away.mjs';
import {createTicks} from './ticks.mjs';
import {createFrames} from './frames.mjs';
import {watchFirstFrame} from './first-frame.mjs';
import {createPlayerPerformance} from './performance.mjs';
import {createSaveSlot} from './save-slot.mjs';
const createProfileWindow=()=>null,createDeveloper=()=>null; // A development page has its tools here.

const canvas=document.querySelector('#game'),layer=document.querySelector('#ui-layer'),status=document.body.dataset;
layer.replaceChildren();
// index.html's startup screen: the real startup steps up to the first presented frame, then any fatal error.
const startupScreen=createStartupScreen({root:document.querySelector('#unone-startup'),body:document.body,boot:window.playerBoot,everything:document.querySelector('meta[name="asset-loading"]')?.content==='everything'});
const profileWindow=createProfileWindow(),developer=createDeveloper();
// Ends everything of this page that waits: the start, downloads, listeners.
const stopped=new AbortController();
const ensureStarting=()=>{if(stopped.signal.aborted)throw startupCancelled();};
// What the start measured and found, as document.body.dataset.playerMetrics tells it.
const metrics={};
const sinceBoot=()=>performance.now()-window.playerBoot;

// What the start makes, null until then.
let manifest=null,images=null,plan=null,groups=null,packs=null,audio=null,scheduler=null,save=null,saveKey,errorPolicy=null;
let phase='startup',frozen=false;

// UI hosts ask for a frame from inside a draw too (a field that closes while its tree is read), and a draw cannot hold
// another: the clock draws again. Before the clock runs, startup does.
const redraw=()=>scheduler?.invalidate?.();
const clock={redraw,get dropped(){return scheduler?.totalDroppedSteps??null;}};
const errors=createPlayerErrorChannel({target:window,context:()=>({phase,backend:session.kind})});
const errorReporter=createRecoveryReporter({target:document.body,onError:record=>errors.recovered(record)});
const completion=createPlayerCompletionMetrics();
// Input-to-presentation timing (unonePlayerPerformance input_latency): only the time of the
// earliest input not yet consumed by a tick. Passive capture listeners never change routing.
for(const type of ['keydown','keyup','pointerdown','pointermove','pointerup','pointercancel','wheel','touchstart','touchmove','touchend'])
 window.addEventListener(type,event=>completion.noteInput(event.timeStamp,performance.now()),{capture:true,passive:true});

const profile=createPlayerProfile(),input=createHostInput(),disposeRenderer=createRendererDisposer();
const session=createSession({host,errorReporter,completion,clock,sprites:()=>screen.sprites,groups:()=>groups});
const screen=createScreen({canvas,layer,startingState:session.startingState});
const stage=createStage({canvas,layer,screen,session,redraw,stopped:stopped.signal,onError:fail});
const ui=createUiHosts({canvas,layer,screen,input,redraw,onError:fail,assets:()=>manifest,images:()=>images,
 openWindow:async request=>{session.accept(await session.request({kind:'ui',request}));},
 parts:{createCanvasUi,createUiTextInputHost,createUiCursorHost,loadCursorImage,createUiScrollHost,createUiFollow}});
const controls=createControls({canvas,screen,ui,input,completion,onError:fail,playing:()=>playback.canPlay,unlock:()=>audio?.unlock(),
 onReport:report=>{metrics.physical_input=report;status.playerPhysicalInput=JSON.stringify(report);}});
const persist=state=>save.write(state);
const away=createAway({listens:()=>session.report()?.visibility_hooks===true,lastTick:()=>{lastTick().catch(fail);}});
const ticks=createTicks({session,screen,controls,away,completion,profile,profileWindow,groups:()=>groups,audio:()=>audio,save:persist});
const playback=createPlaybackLifecycle({
 visible:!document.hidden,
 setMode:mode=>scheduler.setMode(mode),
 setInteractive:(active,initial)=>{
  if(!initial)controls.release();
  controls.setPaused(!active);
  audio?.setVisibility(active);
  // A game can neutralize its own room input and request a fresh snapshot.
  // The engine neither invents network packets nor disconnects the room.
  window.dispatchEvent(new CustomEvent('unone-playback-change',{detail:{active}}));
 },
 setAway:away.set,
 refreshViewport:stage.changed,
});
const run=()=>({droppedSteps:clock.dropped,paused:frozen,backend:session.kind??null});
const frames=createFrames({screen,session,ui,controls,completion,playback,profile,profileWindow,paused:()=>frozen,
 stats:()=>({bridge_ms:ticks.commandMs,decoded_images:images?.report()??null,frozen,dropped_steps:clock.dropped??0,backend:session.report(),interpolation:session.interpolation(),completion:completion.snapshot(run())})});
const drawStartup=()=>frames.draw(null,null,false,'startup');
// The frames the host has heard of (host.drawn).
let told=0;
const assetsReady=()=>Promise.all([screen.renderer.ready(),ui.tree.ready(),ui.cursor.ready()]);

const report=createPlayerPerformance({completion,run,
 parts:()=>({image_assets:window.unonePlayerAssets?.snapshot()??null,gamepad_input:controls.gamepads(),...(packs?{packs:packs.report()}:{})}),
 owners:()=>({backend:session.report(),images:images?.report()??null,renderer:screen.renderer?.metrics()??null,ui:ui.tree.report(),audio:audio?.report()??null,drawingBuffer:[screen.canvas.width,screen.canvas.height]})});
const removeAccessors=[installPlayerAssetGroups(window,()=>images),installImageFitAccessor(window,()=>screen.renderer)];
stopped.signal.addEventListener('abort',()=>{window.unonePackAbort?.abort();packs?.stop();},{once:true});

const words=error=>{try{return String(error?.message??error);}catch{return 'unknown error';}};
/** Whatever the engine cannot recover from ends the game here, and the page says why. What fails because of that is no news. */
function fail(error){
 if(stopped.signal.aborted)return;
 const message=words(error);
 developer?.failed(error,session.snapshot?.world?.frame??null);
 errors.fatal(error);profile.publish();report.stopFeed();stopped.abort();playback.dispose();
 ui.dispose();if(!controls.fault)controls.terminate('PLAYER_FAILED: '+message);
 closeParts();
 profileWindow?.stop({dropped_steps:clock.dropped??0});
 status.playerError=message;startupScreen.fail(message);console.error(error);
}
/** The page goes away for good. */
function leave(){
 playback.dispose();for(const remove of removeAccessors)remove();
 report.dispose();errorReporter.dispose();errors.dispose();stopped.abort();
 ui.dispose();closeParts();
}
function closeParts(){
 controls.dispose();ui.hits.dispose();groups?.close();screen.close();images?.dispose();
 const retiring=audio;audio=null;retiring?.dispose();
 session.close();
}

/** The game hears that it is put away while it still can run. The picture of this tick is the one the player comes back to. */
async function lastTick(){
 await ticks.settled();
 if(away.leaving&&!frozen&&screen.canDraw&&!stopped.signal.aborted)await ticks.run(true);
}
async function setPaused(value){
 frozen=value;playback.setFrozen(value);
 if(value){await ticks.settled();session.snap();}
}
// Each load or restart starts a new session seed; ?seed= reproduces a reported one.
function sessionSeed(){
 const {seed,source}=playerSeed(location.search);
 metrics.seed=seed;metrics.seed_source=source;status.playerSeed=seed;
 return seed;
}
// Declared data assets are fetched as bytes for the core's api.assets loaders.
const projectData=(project,onProgress=null)=>fetchProjectData(project,document.baseURI,onProgress,packs?.fetch);
/** What this page adds to a project before the runtime loads it. */
async function describe(project){
 project.restored_save=save.payload;
 project.host_data=startHostData(saveKey,await host.page?.());
 stage.describe(project);
 if(errorPolicy)project.error_policy=errorPolicy;
 if(groups)project.image_group_host=true;
}
/** Begins a session of a described project; the runtime then has the stage's size of now. */
async function load(project,data){
 session.accept(await session.request({kind:'load',payload:project,contentBaseURL:contentUrl(''),seed:sessionSeed(),data}),{reset:true,newSession:true});
 await stage.settle();
}
/** The same game from its start, with its save (developer tools). */
async function restart(){
 errors.reset();
 const wasPaused=frozen;await setPaused(true);
 const project=withCatalog(await json('content/project.json'),manifest);
 await describe(project);
 const preparation=await images.prepareScene(project.scene);
 ensureStarting();assertRequiredImagePreparation(plan,preparation);
 await load(project,await projectData(project));
 away.reset();controls.restart();controls.activate();controls.setPaused(!playback.canPlay);
 audio?.reset();audio?.sync(session.snapshot.world);
 scheduler.resetClock();frames.draw();persist(session.snapshot);
 await setPaused(wasPaused);
}

// The start, step by step. A start that was given up stops at the next `ensureStarting()`.

// Files are read for the game itself, so packs that are not needed yet wait.
let starting=true,reading=0;
const busy=()=>starting||reading>0||groups?.busy()||images?.busy()||audio?.busy?.();

async function readGame(){
 startupScreen.start('content');
 profile.open(location.search,{observeUi:ui.tree.setAssetObserver,rebuildRenderer,packs:()=>packs});
 const early=earlyPacks();
 const [project,assets,presentation]=await Promise.all([json('content/project.json'),json('content/assets.json'),json('content/presentation.json')]);
 ensureStarting();startupScreen.complete('content');
 // One immutable presentation index per fetched manifest. The player owns this JSON and adopts it,
 // so the renderer never rebuilds the asset index per draw and in-place edits fail instead of drifting.
 const catalog=createAssetCatalog(assets,{adopt:true});
 manifest=assets;withCatalog(project,assets);
 launch.warmStartup(presentation,{prefetchRuntime,picksWorker,warmWorker});
 const index=early.index&&await early.index;
 ensureStarting();
 if(index)try{packs=createContentPacks({index,baseURI:document.baseURI,early:early.files,assets:assets.assets,fetchKeepBytes:presentation.fetch_keep_bytes,busy});}
 catch(error){console.warn('CONTENT_PACK_INDEX_INVALID',error);}
 if(packs)Object.defineProperty(metrics,'packs',{enumerable:true,get:packs.report});
 else window.unonePackAbort?.abort();
 return {project,presentation,startPacked:early.first,catalog,kind:launch.runtimeKind(presentation)};
}
function rebuildRenderer(){
 if(phase!=='runtime'||metrics.renderer_mode!=='official'||stopped.signal.aborted)throw Error('RENDER_SURFACE_NOT_READY');
 return screen.rebuild().catch(error=>{if(error?.name!=='AbortError')fail(error);throw error;});
}

/** The project's data (a promise): it loads beside images, fonts and the runtime, and Game.start waits for it. */
function startData(project){
 startupScreen.start('data');
 const data=projectData(project,(loaded,total)=>startupScreen.progress('data',loaded,total));
 data.then(()=>startupScreen.complete('data'),()=>{});
 return data;
}
function openImages({presentation,startPacked,catalog}){
 const {image_order:order,image_keep_bytes:keep}=presentation;
 const ids=presentation.image_ahead==='order'?[]:texturesOf(manifest),direct=startPacked?[]:presentation.image_start;
 return createImageAssetBroker(catalog,{resolveAssetUrl:assetUrl,preloadPlan:plan,createAhead:urlFor=>keep||packs
  ?createImageFiles({order,ids,direct,maxBytes:keep??0,urlFor,fetchImpl:packs?.fetch,urgent:packs?.urgent,packed:packs?.picture})
  :createImageAhead({order,urlFor})});
}
/** With load_all_first: every picture and sound, which the game waits for (`ready`). */
function loadEveryFile({project,presentation}){
 return createLoadAllFirst({pictures:everyPicture(presentation,manifest),loadPicture:id=>images.fetchFile(id),
  sounds:project.config.systems?.audio===false?[]:manifest.assets.filter(asset=>asset.kind==='audio'),soundUrl:asset=>contentUrl(asset.source),
  fetchImpl:packs?.fetch,signal:stopped.signal,onProgress:(done,total)=>startupScreen.progress('files',done,total)});
}
/** The pictures the first scene needs; gives what loads every other file, where the game asks for that. */
async function prepareImages(game){
 plan=await readImagePreloadPlan(game.catalog,stopped.signal);ensureStarting();
 installKtx2Images(KTX2_IMAGE_SUPPORT);
 images=openImages(game);
 const everyFile=game.presentation.load_all_first?loadEveryFile(game):null;
 // Game requests (api.assets.groups) need a published plan; without one Core reports unsupported.
 if(plan)groups=createImageGroupHost({getGroups:()=>images?.groups,fetchBundle:packs?.fetchBundle,streamable:plan.streamable,sounds:plan.sounds,startup:plan.startup,getAudio:()=>audio});
 // Scene declarations own future render dependencies, including hidden sprites.
 // Prepare an explicitly bounded plan before simulation and the READY barrier.
 const preparation=await images.prepareScene(game.project.scene,{onProgress:({done,total})=>startupScreen.progress('images',done,total)});
 ensureStarting();assertRequiredImagePreparation(plan,preparation);startupScreen.complete('images');
 return everyFile;
}
async function openFonts(declared){
 const fonts=declared?.fonts??[],family=declared?.font_family??fonts[0]?.family;
 startupScreen.start('fonts');
 await loadPresentationFonts(declared,contentUrl,(loaded,total)=>startupScreen.progress('fonts',loaded,total));
 ui.tree.setDeferredFonts(fonts,()=>{if(session.snapshot&&screen.renderer)frames.draw();},fail);
 ensureStarting();startupScreen.complete('fonts');
 if(family)ui.tree.setFont(family);
}
async function openRuntime({presentation,kind}){
 startupScreen.start('runtime');
 const runtime=await createRuntimeBackend({kind,url:launch.runtimeUrl(),jobPolicy:presentation.job_policy,spatialBackend:presentation.spatial_backend??'cpu',
  requirePhysicalViewport:launch.needsPhysicalViewport(presentation),observationDigest:launch.keepsDigest(),observationKeys:launch.observationKeys(presentation),
  readDeferredSource:async(source,signal)=>{
   reading++;
   try{return await fetchContentBytes(source,document.baseURI,packs?.fetch??fetch,signal);}finally{reading--;}
  },...(profile.profiler?{profiler:profile.profiler}:{})});
 session.open(runtime,createRenderWorld(createPresentationInterpolator({enabled:presentation.interpolation??false,instanceBatches:presentation.interpolate_instances??[]})));
 if(stopped.signal.aborted)runtime.close();
 ensureStarting();startupScreen.complete('runtime');
 Object.assign(metrics,{runtime_ready_ms:sinceBoot(),error_policy:errorPolicy??'strict',simulate_ahead:launch.simulatesAhead(presentation,runtime.kind)});
}
async function openSave(project){
 document.title=project.config.name;
 saveKey=host.saveKey??`unone-player:${location.pathname}:${project.config.name}`;
 save=createSaveSlot(saveKey,host.restore);
 await save.read();
}

// Render pass kinds from presentation render_extensions (ADR 0048): each
// module exports createPass({THREE, renderer, id, params}) -> {draw, dispose?}.
async function renderExtensions(list=[]){
 const kinds={};
 for(const {kind,module} of list){
  const loaded=await import(contentUrl(module));
  if(typeof loaded.createPass!=='function')throw Error(`RENDER_EXTENSION_INVALID: ${module} must export createPass`);
  kinds[kind]=loaded.createPass;
 }
 return kinds;
}
const assetUrl=host.assetUrl??(asset=>contentUrl(asset.source));
const ENCODINGS={mesh3d:'mesh',effekseer:'effekseer'};
/** Makes a renderer on a canvas of the screen: the first one, and any that takes over from a lost one. */
const rendererMaker=({presentation,catalog},renderPasses)=>(instanceMemory,onSurfaceChange,current,target,signal)=>{
 const actions=createRendererHostActions(input,{isActive:()=>current()&&!stopped.signal.aborted,isInteractive:()=>playback.canPlay});
 const options={kind:'three-webgl',bloom:presentation.bloom,...(presentation.without_gpu?{withoutGpu:presentation.without_gpu}:{}),renderPasses,
  hostActions:host.actions?host.actions(actions):actions,spriteResourceBudget:plan?.budget,...(profile.profiler?{profiler:profile.profiler}:{}),releaseOnDispose:true,
  onSurfaceChange,onRasterState:raster=>current()&&publishRasterState(metrics,document.body,raster,message=>console.info(message)),
  instanceMemory,getAssetManifest:()=>manifest,getAssetCatalog:()=>catalog,getImageAssets:()=>images,loadDataAssetUrl:asset=>contentUrl(asset.source),
  loadAssetUrl:async asset=>{requireAssetEncoding(asset,ENCODINGS[asset.kind]??'image');return assetUrl(asset);}};
 return adoptStartupRenderer(()=>createPlayerRenderer(target??canvas,options,presentation,{createOfficial:createSurfaceRenderer}),
  {signal:signal??stopped.signal,dispose:disposeRenderer});
};
async function openScreen(game){
 const {presentation}=game,official=launch.isOfficial(presentation);
 startupScreen.start('renderer');
 const renderPasses=await renderExtensions(presentation.render_extensions);
 await screen.open({createReader:session.createReader,create:rendererMaker(game,renderPasses),dispose:disposeRenderer,
  available:playback.setSurfaceAvailable,switched:()=>ui.tree.invalidatePresenter?.(),
  replacement:official&&!presentation.render_extensions?.length
   ?{allowed:()=>phase==='runtime'&&playback.canRecover&&!stopped.signal.aborted,compose:ui.draw,onError:fail}:null});
 Object.assign(metrics,{renderer_mode:presentation.renderer_mode??'official',renderer:official?'three-webgl':'custom-module',renderer_module:presentation.renderer_module??null});
 status.playerRenderer=metrics.renderer_mode;
 startupScreen.complete('renderer');
}
// A page may open the game before its player presses play (docs/player-export.md, "Opening a game ahead of its player"):
// the first picture is made behind the page's cover, and nothing runs, sounds or loads ahead until the page lets it go.
async function waitBehindCover(hold,{project}){
 drawStartup();await abortable(assetsReady(),stopped.signal);drawStartup();
 metrics.prepared_ms=sinceBoot();status.playerPrepared='1';
 frames.showEffects();screen.renderer.overlayReady?.(project.scene?.particle_effects)?.catch(error=>console.error('EFFECTS_NOT_READY: '+error));
 await abortable(hold,stopped.signal);metrics.released_ms=sinceBoot();
 await stage.settle();
}
// The game is ready to run and waits here for the last of its files.
async function waitForFiles(everyFile,{project}){
 const {failed,stalled}=await everyFile.ready;
 ensureStarting();
 if(failed.length||stalled)console.error('LOAD_ALL_FIRST_INCOMPLETE: '+(stalled?'nothing came for a minute':failed.join(', ')));
 // Pictures of effects are decoded after everything else; the first burst must not start without them.
 await images.deferredScene();await screen.renderer.overlayReady?.(project.scene?.particle_effects);
 frames.showEffects();ensureStarting();
 startupScreen.complete('files');
}
/** Sounds arrive after `firstFrame`, once the game is on screen; one asked for early plays when it is there. */
async function openAudio({project},everyFile,firstFrame){
 startupScreen.start('audio');
 audio=await createAudioPlayback({after:everyFile?null:firstFrame,assetManifest:manifest,categories:project.config.audio?.categories,projectRoot:new URL(contentUrl('')),
  fetchImpl:packs?.fetch,urgent:packs?.urgent,loadAssetBytes:everyFile?asset=>everyFile.sound(asset):null,grouped:Object.values(plan?.sounds??{}).flat()});
 audio?.settled.then(()=>{const failures=audio?.report().failures??[];if(failures.length)console.error('AUDIO_LOAD_FAILED: '+failures.join('; '));});
 if(stopped.signal.aborted){const retiring=audio;audio=null;retiring?.dispose();}
 ensureStarting();startupScreen.complete('audio');
}

/** Draws until the game is on screen, whole; the frame that shows it also starts its time. */
async function present({presentation}){
 ensureStarting();startupScreen.start('present');
 const first=watchFirstFrame({canvas,screen,completion,checked:launch.isOfficial(presentation)&&launch.isChecked(presentation)});
 const commit=()=>{
  drawStartup();metrics.raster=screen.renderer.metrics().raster;
  ensureStarting();
  if(first.sample().state!=='presented')return false;
  begin(presentation);
 };
 try{
  await completeStartupPresentation({draw:drawStartup,waitForAssets:assetsReady,onTheWay:()=>screen.renderer.images?.().loading.length??0,
   sample:first.sample,subscribe:first.subscribe,openIncomplete:first.openIncomplete,commit,signal:stopped.signal,
   onState:state=>{metrics.startup_presentation=state;if(screen.renderer)metrics.raster=screen.renderer.metrics().raster;
    status.playerMetrics=JSON.stringify(metrics);status.playerStartupPresentation=JSON.stringify(state);}});
 }finally{first.close();}
}
/** The game is on screen: input, clocks and tools start, all in the frame that shows it. */
function begin(presentation){
 assertRasterReady(metrics.raster,frames.count);persist(session.snapshot);controls.activate();controls.publish();
 metrics.first_presented_ms=sinceBoot();metrics.backend=session.kind;
 metrics.resources=performance.getEntriesByType('resource').map(r=>({path:new URL(r.name).pathname,transfer_bytes:r.transferSize,encoded_bytes:r.encodedBodySize,duration_ms:r.duration}));
 status.playerMetrics=JSON.stringify(metrics);
 console.info('UNONE_PLAYER_READY '+JSON.stringify({...metrics,resources:metrics.resources.length}));
 startupScreen.ready();
 scheduler=createPlaybackClocks({ahead:metrics.simulate_ahead===true,tick:ticks.run,render:frames.draw,onError:fail,
  // Probe the raw context before admitting a command, even if no RAF or
  // DOM contextlost event has run since the previous deadline.
  canTick:()=>screen.canDraw,
  workMs:()=>{const {execute_ms,pack_ms}=session.report();return execute_ms+pack_ms;},
  // A display faster than the simulation comes back to a publication that is already on screen, whole.
  repeats:()=>launch.drawsBetweenTicks(presentation,screen.renderer),
  onWake:profileWindow&&(span=>profileWindow.wake(span)),onWakeDiagnostic:profile.profiler&&profile.wake,
  // A refresh without a new picture leaves the canvas empty: whoever copies it then gets nothing (black in Safari).
  onRafEnd:(...at)=>{if(frames.count!==told){told=frames.count;host.drawn?.();}completion.rafEnd(...at);report.publish();},
  onPreparationStart:()=>completion.epoch(),onPreparationEnd:(...at)=>completion.preparationEnd(...at),
  visibilityTarget:null}); // Playback owns visibility even when RAF is stopped.
 developer?.connect({profileWindow,getSnapshot:()=>session.snapshot,acceptSnapshot:session.accept,coreRequest:session.developer,setTransport:session.setTransport,
  restart,backendReport:session.report,getStats:()=>({...frames.lastStats,dropped_steps:clock.dropped??0}),getBoot:()=>metrics,draw:frames.draw,tick:ticks.run,
  getRendererImages:()=>screen.renderer.images?.()??null,getImageFit:()=>screen.renderer.imageFit??null,getUiReport:()=>ui.tree.report(),
  releaseInput:()=>input.releaseAll(),setPaused,getPaused:()=>frozen,setBloom:value=>screen.renderer.setBloom(value),queueInput:controls.overrideNext});
 report.publish();
 phase='runtime';playback.start();
 watchPixelRatio();
}
// A pixel ratio change with no new window size (another monitor) fires no resize event: watch the
// current resolution, and watch again for the next one after each change.
function watchPixelRatio(){
 window.matchMedia?.(`(resolution: ${window.devicePixelRatio}dppx)`)?.addEventListener?.('change',()=>{stage.changed();watchPixelRatio();},{once:true});
}

async function start(){
 const game=await readGame(),{project,presentation}=game;
 startupScreen.start('images');
 const dataLoad=startData(project),everyFile=await prepareImages(game);
 errorPolicy=playerErrorPolicy(presentation,location.search);
 controls.use(launch.physicalProfile(presentation));
 await openFonts(presentation.ui);
 await openRuntime(game);
 await openSave(project);
 await describe(project);
 const data=await dataLoad;
 ensureStarting();startupScreen.start('game');
 const hold=globalThis.unoneHold;
 if(!everyFile&&!hold)images.startAheadEarly();
 await load(project,data);
 startupScreen.complete('game');
 await openScreen(game);
 if(hold)await waitBehindCover(hold,game);
 if(everyFile)await waitForFiles(everyFile,game);
 let opened;const firstFrame=new Promise(resolve=>{opened=resolve;});
 await openAudio(game,everyFile,firstFrame);
 await present(game);opened();
 if(!everyFile)images.startAhead();
 starting=false;
}

// The page around the game: shown, hidden, kept for later, resized, gone.
const lifetime={signal:stopped.signal};
window.addEventListener('unone-host-pause',()=>playback.setHostPaused(true),lifetime);
window.addEventListener('unone-host-resume',()=>playback.setHostPaused(false),lifetime);
// An offscreen cross-origin frame can lose RAF while its timers still fire.
let inView=true;
function updateVisibility(){playback.setVisible(inView&&!document.hidden);screen.checkRecovery();}
if(typeof IntersectionObserver==='function'){
 const observer=new IntersectionObserver(entries=>{inView=entries[entries.length-1].isIntersecting;updateVisibility();});
 observer.observe(canvas);
 stopped.signal.addEventListener('abort',()=>observer.disconnect(),{once:true});
}
document.addEventListener('visibilitychange',updateVisibility,lifetime);
window.addEventListener('pageshow',event=>{
 if(!event.persisted)return;
 updateVisibility();
 playback.setCached(false);screen.checkRecovery();
},lifetime);
window.addEventListener('pagehide',event=>{
 if(!event.persisted)return leave();
 playback.setCached(true);screen.checkRecovery();
});
window.addEventListener('resize',()=>stage.changed());
window.addEventListener('orientationchange',stage.changed);
window.visualViewport?.addEventListener('resize',stage.changed);

// A browser's own words for a request that got no answer (Chrome, Safari, Firefox); the runtime's loader wraps them.
const lineBroke=error=>/failed to fetch|load failed|networkerror/i.test(words(error));
start().catch(error=>{if(error?.name==='AbortError'||lineBroke(error)&&globalThis.unoneStartAgain?.())return;fail(error);});

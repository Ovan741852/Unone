// The real loop of the player: session, ticks and frames (session.mjs, ticks.mjs, frames.mjs, profile.mjs) with a renderer,
// a UI and controls of the test's own.
import {createSession} from '../session.mjs';
import {createTicks} from '../ticks.mjs';
import {createFrames} from '../frames.mjs';
import {createPlayerProfile} from '../profile.mjs';
import {createRenderWorld} from '../render-world.mjs';
import {createSaveSlot} from '../save-slot.mjs';
import {createPresentationInterpolator} from '../../shared/presentation-interpolation.mjs';
import {createPlayerCompletionMetrics} from '../../shared/player-completion.mjs';
import {createRecoveryReporter} from '../../shared/player-errors.mjs';

/** The controls of a game nobody plays. */
export const idleControls=()=>({take:()=>({frame:{actions:{}},live:true,consumed:null}),commit(){},terminate(){},syncNetwork(){},syncViewport(){}});

/**
 * `renderer`, `ui` and `cursor` draw ({draw}, {draw}, {update, report}); `storage` is the page's localStorage, `saved` what
 * it holds before the first tick. The world of frame 0 is accepted.
 */
export async function openLoop({backend,renderer,ui,cursor,profiler=null,controls=idleControls(),completion=createPlayerCompletionMetrics(),storage={getItem:()=>null,setItem(){}},saved=null,world={frame:0,entities:{}}}){
 const body={dataset:{}};
 for(const [key,value] of Object.entries({document:{body},localStorage:storage}))Object.defineProperty(globalThis,key,{value,configurable:true,writable:true});
 let scheduler=null,reader=null;
 const clock={redraw:()=>scheduler?.invalidate?.(),get dropped(){return scheduler?.totalDroppedSteps??null;}};
 const session=createSession({host:{},errorReporter:createRecoveryReporter({target:body,log:null,doc:null}),completion,clock,sprites:()=>null,groups:()=>null});
 const screen={renderer,canvas:{width:1,height:1},sprites:null,canDraw:true,submit:(snap,draw)=>reader.submit(snap,frame=>draw(renderer,frame))};
 const profile=createPlayerProfile(profiler),save=createSaveSlot('k',()=>saved);
 await save.read();
 const ticks=createTicks({session,screen,controls,away:{take:()=>null},completion,profile,groups:()=>null,audio:()=>null,save:state=>save.write(state)});
 const hosts={hits:{commit(){}},tree:{report:()=>({}),assetDiagnostics:()=>null},draw:(...args)=>ui.draw(...args),cursor:{report:()=>({}),...cursor}};
 const playback={canDraw:true,needsFrame:false,generation:0,presented(){}};
 const frames=createFrames({screen,session,ui:hosts,controls,completion,playback,profile,paused:()=>false,stats:()=>({})});
 session.open(backend,createRenderWorld(createPresentationInterpolator()));reader=session.createReader();
 session.accept({world},{reset:true});
 return {session,ticks,frames,completion,controls,save,body,run:scheduled=>{scheduler=scheduled;}};
}

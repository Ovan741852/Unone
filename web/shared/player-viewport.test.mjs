// The official player's own viewport code (web/player/stage.mjs, screen.mjs).
import test from 'node:test';
import assert from 'node:assert/strict';
import {openStage} from '../player/fixtures/stage.mjs';

test('a burst of resize events fits the stage each time and tells the runtime once a frame',async()=>{
 const f=await openStage({display:{width:4,height:3,aspect:'keep'}});
 for(let i=1;i<=20;i++){f.window.innerWidth=800+10*i;f.window.innerHeight=600+7.5*i;f.stage.changed();assert.equal(f.canvas.style.width,800+10*i+'px','the stage follows every event');}
 assert.equal(f.frames.length,1,'one frame is queued for the runtime');
 f.flush();
 assert.deepEqual(f.requests,[{kind:'viewport',width:1000,height:750}]);
 f.stage.changed();f.flush();
 assert.equal(f.requests.length,1,'a size the runtime already has is not sent again');
 f.window.innerWidth=1100;f.window.innerHeight=825;f.stage.changed();f.flush();
 assert.deepEqual(f.requests.at(-1),{kind:'viewport',width:1100,height:825});
});

test('the drawing buffer follows the device pixel ratio unless the game chose its own',async()=>{
 const f=await openStage({devicePixelRatio:1,rendererRatio:1});
 f.window.devicePixelRatio=2;await f.stage.settle();
 assert.deepEqual(f.ratios,[2],'a zoom or another monitor moves the buffer with it');
 assert.deepEqual(f.requests.at(-1),{kind:'viewport',width:1600,height:1200},'and the runtime is told the buffer\'s real size');
 f.window.devicePixelRatio=3;await f.stage.settle();
 assert.deepEqual(f.ratios,[2],'capped at 2');
 f.renderer.ratio=1.5;f.window.devicePixelRatio=1;await f.stage.settle();
 assert.deepEqual(f.ratios,[2],'a ratio a presentation hook set stays');
 assert.deepEqual(f.requests.at(-1),{kind:'viewport',width:1200,height:900},'and the runtime is told that one');
});

test('before the renderer exists the player ratio sizes the viewport',async()=>{
 const f=await openStage({devicePixelRatio:2.5});
 assert.deepEqual(f.project.viewport_size,[1600,1200]);
 await f.stage.settle();assert.deepEqual(f.ratios,[]);
});

test('rotation can change only safe-area edges; duplicate events need no backend call',async()=>{
 const f=await openStage();
 f.window.insets=[64,0,0,12];f.stage.changed();f.flush();
 assert.deepEqual(f.requests,[{kind:'safeArea',value:[8,0,0,2]}]);
 f.stage.changed();f.flush();assert.equal(f.requests.length,1);
 f.window.insets=[0,0,0,0];f.stage.changed();f.flush();
 assert.deepEqual(f.requests.at(-1),{kind:'safeArea',value:[0,0,0,0]});
});

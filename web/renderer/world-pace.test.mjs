import test from 'node:test';
import assert from 'node:assert/strict';
import {createWorldPace} from './world-pace.js';

/** Plays seconds of frames that would take `full` ms at full size, a tenth of it whatever the size; the scales it went through. */
function play(pace,[least,most],full,seconds){
  const went=[pace.scale(least,most)];
  for(let frame=0;frame<seconds*60;frame++){
    const scale=pace.scale(least,most);
    pace.took(full*(.1+.9*scale*scale));
    if(pace.scale(least,most)!==went.at(-1))went.push(pace.scale(least,most));
  }
  return went;
}
test('a world that is late shrinks at once and no farther than allowed',()=>{
  const pace=createWorldPace();
  assert.deepEqual(play(pace,[.5,1],14,20),[1],'it keeps up');
  const went=play(pace,[.5,1],20,20);
  assert.equal(went.length,2,`one change is enough: ${went}`);
  assert.ok(20*(.1+.9*went[1]**2)<15&&went[1]>.7,`${went}`);
  assert.equal(play(createWorldPace(),[.5,1],200,20).at(-1),.5);
  assert.deepEqual(play(createWorldPace(),[.75,.75],200,20),[.75],'a game that allows one size has that');
});
test('it grows again with room and does not go to and fro',()=>{
  const pace=createWorldPace();
  play(pace,[.5,1],40,10);
  assert.equal(play(pace,[.5,1],8,60).at(-1),1);
  // A larger world that is late each time is tried ever more seldom: in ten minutes a few times.
  const tried=createWorldPace();let grown=0,before=tried.scale(.5,1);
  for(let second=0;second<600;second++){
    for(let frame=0;frame<60;frame++)tried.took(before>.8?1000/60*.95:1000/60*.5);
    const after=tried.scale(.5,1);if(after>before)grown++;before=after;
  }
  assert.ok(grown>0&&grown<20,`grew ${grown} times`);
});

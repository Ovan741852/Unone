// Whether the player put the game away, since when, and what the game has yet to hear of it (docs/put-away.md).

/**
 * `listens` tells whether the game has Game.onHide or Game.onShow: any other is told nothing and gets no tick it would not
 * have had. `lastTick` runs one tick more, if the game still can run; where it cannot, the game hears of both with the return.
 */
export function createAway({listens,lastTick,now=()=>performance.now(),date=()=>Date.now()}){
 // What the clocks said when the player left, until the game heard of the return.
 let left=null,word=null;
 // The page's own clock may stand still while the device sleeps, and the calendar's may be set back: the longer one is right.
 const seconds=()=>Math.max(0,now()-left.now,date()-left.date)/1000;
 return {
  set(away){
   if(!away){if(left)word={show:{away:seconds()}};return;}
   if(!listens())return;
   // A glance that no tick ran in counts as away.
   left??={now:now(),date:date()};word='hide';lastTick();
  },
  /** What the next tick tells the game, once; null for nothing. */
  take(){const told=word;word=null;if(told?.show)left=null;return told;},
  /** Whether the game has still to hear that the player left. */
  get leaving(){return word==='hide';},
  /** The game starts again and hears nothing of what was before. */
  reset(){left=word=null;},
 };
}

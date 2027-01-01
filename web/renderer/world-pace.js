// How large a world is drawn while the GPU cannot keep up: smaller, down to the scene pass's `min_scale`, and larger
// again once there is room. The rule is the native player's (crates/unone-native-player/src/render/pace.rs), which times a
// frame in four and also knows how fast the GPU runs (gauge.rs). Here every frame is timed, by the clock alone: the
// browsers that tell a frame's time are those of computers, whose GPUs slow down less.
//
// It acts only when frames are about to be late. A GPU with little to do runs slower to save power, so a long frame
// says nothing until it nearly fills its time.
const FRAME_MS=1000/60;
// Shares of a frame: from here on the next one is late; what to aim for then; and what a larger world may take.
const LATE=.9,AIM=.7,ROOM=.75;
// Frames whose mean decides.
const FRAMES=60;
// The steps scales go in, so that the targets are not made anew for nothing.
const STEP=1/16;
// How many times in a row there has to be room before the world grows, at first and at most.
const PATIENCE=[3,48];

export function createWorldPace(){
  let scale=1,total=0,frames=0,room=0,patience=PATIENCE[0],sinceGrown=Infinity,range=[1,1];
  const now=()=>Math.min(Math.max(scale,range[0]),range[1]);
  function look(share){
    const [least,most]=range,size=now(),larger=Math.min(size+2*STEP,most);
    sinceGrown++;
    if(share>LATE&&size>least){
      // Growing was too early: wait longer the next time.
      if(sinceGrown<=PATIENCE[0])patience=Math.min(patience*2,PATIENCE[1]);
      const fits=size*Math.sqrt(AIM/share);
      scale=Math.max(Math.min(Math.floor(fits/STEP)*STEP,size-STEP),least);room=0;
    }else if(larger>size&&share*(larger/size)**2<ROOM){
      if(++room>=patience){scale=larger;room=0;sinceGrown=0;}
    }else room=0;
  }
  return {
    /** The scale to draw at, between the least and the most the game allows. */
    scale(least,most){range=[least,most];return now();},
    /** The GPU took so long for a frame. */
    took(ms){
      if(range[0]>=range[1])return;
      total+=ms;frames++;
      if(frames===FRAMES){const share=total/FRAMES/FRAME_MS;total=frames=0;look(share);}
    },
  };
}

// The passes a world declares (ADR 0048): the settings of the built-in ones for a frame, and the runners of a game's own.
import {BUILTIN_PASSES} from './bloom.js';

/** `kinds` are the pass kinds a host registered (render_extensions): {kind: createPass}. */
export function createRenderPasses(THREE,renderer,kinds={}){
  if(typeof kinds!=='object'||Array.isArray(kinds)||Object.values(kinds).some(create=>typeof create!=='function'))throw Error('RENDER_PASSES_INVALID: expected {kind: createPass}');
  // One instance per declared pass id, created on first use.
  const instances=new Map();
  function runner(pass){
    let instance=instances.get(pass.id);
    if(instance&&instance.kind!==pass.kind){instance.runner.dispose?.();instances.delete(pass.id);instance=null;}
    if(!instance){
      const create=kinds[pass.kind];
      if(!create)throw Error(`RENDER_PASS_KIND_UNAVAILABLE: pass '${pass.id}' needs kind '${pass.kind}'; declare it in render_extensions`);
      const made=create({THREE,renderer,id:pass.id,params:pass.params??{}});
      if(typeof made?.draw!=='function')throw Error(`RENDER_PASS_INVALID: '${pass.kind}' createPass must return {draw, dispose?}`);
      instance={kind:pass.kind,runner:made};instances.set(pass.id,instance);
    }
    return instance.runner;
  }
  return {
    // Absent params use the same defaults as presentation Bloom.
    frame({passes}){
      const find=kind=>passes.find(pass=>pass.kind===kind),on=pass=>Boolean(pass&&pass.enabled);
      const number=(pass,key,fallback)=>typeof pass?.params?.[key]==='number'?pass.params[key]:fallback;
      const text=(pass,key,fallback)=>typeof pass?.params?.[key]==='string'?pass.params[key]:fallback;
      const ao=find('ao'),glow=find('bloom'),tone=find('tonemap'),projected=find('projected');
      const fog=find('fog'),grade=find('grade'),vignette=find('vignette');
      return {
        ids:passes.filter(pass=>pass.enabled).map(pass=>pass.id),
        scene:on(find('scene')),
        // How large a 3D world is drawn, of the canvas, and how small it may become while the GPU cannot keep up (null: the game
        // says nothing of either).
        scale:number(find('scene'),'scale',1),least:number(find('scene'),'min_scale',number(find('scene'),'scale',null)),
        ao:{on:on(ao),strength:number(ao,'strength',1.7)},
        fog:{on:on(fog),mode:text(fog,'mode','exp2'),color:text(fog,'color','#c8d0dc'),density:number(fog,'density',.02),start:number(fog,'start',0),end:number(fog,'end',100)},
        bloom:{on:on(glow),threshold:number(glow,'threshold',.55),strength:number(glow,'strength',.75)},
        tone:on(tone)?{mode:tone.params?.mode==='aces'?'aces':'none',exposure:number(tone,'exposure',1)}:null,
        grade:{on:on(grade),saturation:number(grade,'saturation',1),contrast:number(grade,'contrast',1),brightness:number(grade,'brightness',1),tint:text(grade,'tint','#ffffff')},
        vignette:{on:on(vignette),strength:number(vignette,'strength',.5),radius:number(vignette,'radius',.6),softness:number(vignette,'softness',.6),color:text(vignette,'color','#000000')},
        fxaa:on(find('fxaa')),
        extensions:passes.filter(pass=>!BUILTIN_PASSES.has(pass.kind)&&pass.enabled)
          .map(pass=>({id:pass.id,params:pass.params??{},runner:runner(pass)})),
        projected:!projected||projected.enabled,
      };
    },
    dispose(){
      for(const {runner:own} of instances.values()){try{own.dispose?.();}catch{/* teardown continues */}}
      instances.clear();
    },
  };
}

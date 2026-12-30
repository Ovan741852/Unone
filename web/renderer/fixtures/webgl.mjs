// The whole renderer with the vendored three.js, on a WebGL2 context without a GPU. The context keeps no pixels: it tells what
// was called, answers the checked raster rules as a right GPU would, and goes wrong when a test says so.
import {createThreeRenderer} from '../three.js';
import {rasterProfileInputs} from '../projected-raster-profile.js';
import {RASTER_PROFILE} from '../projected-raster-profile-expected.js';
import {frameProfileCases} from '../projected-frame-profile.js';

const NUMBERS={VERSION:7938,SHADING_LANGUAGE_VERSION:35724,SCISSOR_BOX:3088,VIEWPORT:2978,LINK_STATUS:35714,ACTIVE_UNIFORMS:35718,ACTIVE_ATTRIBUTES:35721,
  VERTEX_SHADER:35633,FRAGMENT_SHADER:35632,FRAMEBUFFER_COMPLETE:36053,NO_ERROR:0,HIGH_FLOAT:36338,MEDIUM_FLOAT:36337,COLOR_ATTACHMENT0:36064,DEPTH_ATTACHMENT:36096,
  MAX_TEXTURE_SIZE:3379,SAMPLES:32937,DEPTH_CLEAR_VALUE:2931};
const TYPES={float:5126,int:5124,bool:35670,vec2:35664,vec3:35665,vec4:35666,mat3:35675,mat4:35676,sampler2D:35678,samplerCube:35680,sampler3D:35679,sampler2DArray:36289};
// Questions, which change nothing in the context; everything else is in `calls`.
const QUESTIONS=/^(get|is|check)/;

// What the readbacks of one check of a target must hold, in the order they are made (projected-raster-validator.js, projected-frame-validator.js).
function* rightPixels(frames,{width,height}){
  const put=(pixels,rows,at,value)=>{for(const row of rows)pixels.set(value(row),at(row.point));};
  const upright=([x,y])=>((7-y)*8+x)*4,turned=([x,y])=>(y*8+x)*4+3;
  for(const {id}of rasterProfileInputs().cases){
    const rows=RASTER_PROFILE.expected[id];
    yield pixels=>put(pixels,rows,upright,row=>row.rgb);
    yield pixels=>put(pixels.fill(0),rows,turned,row=>[row.marker?255:0]);
  }
  if(frames)for(const {expected}of frameProfileCases(width,height)){
    if(expected.every(({point})=>point[0]<8&&point[1]<8))yield pixels=>put(pixels,expected,upright,row=>row.rgb);
    else for(const row of expected)yield pixels=>pixels.set(row.rgb);
  }
}

/** `frames`: the checks of a declared frame profile follow those of the raster. */
export function createWebGl(canvas,{antialias=true,frames=false}={}){
  const calls=[],programs=[],errors=[],watched=new Map(),numbers=new Map();
  let lost=false,serial=50000,checks=null,broken=()=>null;
  const attachment={OBJECT_TYPE:()=>gl.TEXTURE,OBJECT_NAME:()=>({}),COMPONENT_TYPE:slot=>slot===gl.DEPTH_ATTACHMENT?gl.FLOAT:gl.UNSIGNED_NORMALIZED,
    RED_SIZE:()=>8,GREEN_SIZE:()=>8,BLUE_SIZE:()=>8,ALPHA_SIZE:()=>8,DEPTH_SIZE:()=>32,STENCIL_SIZE:()=>0,COLOR_ENCODING:()=>gl.LINEAR};
  const uniformsOf=program=>program.uniforms??=program.shaders.flatMap(({source})=>[...source.matchAll(/^\s*uniform\s+(?:(?:highp|mediump|lowp)\s+)?(\w+)\s+(\w+)\s*;/gm)])
    .filter((match,at,all)=>TYPES[match[1]]&&all.findIndex(other=>other[2]===match[2])===at).map(match=>({name:match[2],type:TYPES[match[1]],size:1}));
  const answers={
    getContextAttributes:()=>lost?null:{antialias,alpha:false},isContextLost:()=>lost,getError:()=>errors.shift()??0,
    getExtension:name=>['KHR_parallel_shader_compile','EXT_color_buffer_float'].includes(name)?{}:null,getSupportedExtensions:()=>[],
    getParameter:name=>({[gl.VERSION]:'WebGL 2.0',[gl.SHADING_LANGUAGE_VERSION]:'WebGL GLSL ES 3.00',[gl.SCISSOR_BOX]:[0,0,64,64],[gl.VIEWPORT]:[0,0,64,64],
      [gl.MAX_TEXTURE_SIZE]:4096,[gl.SAMPLES]:0,[gl.DEPTH_CLEAR_VALUE]:1})[name]??16,
    getShaderPrecisionFormat:()=>({rangeMin:127,rangeMax:127,precision:23}),checkFramebufferStatus:()=>gl.FRAMEBUFFER_COMPLETE,
    getFramebufferAttachmentParameter:(_target,slot,name)=>Object.entries(attachment).find(([key])=>gl['FRAMEBUFFER_ATTACHMENT_'+key]===name)?.[1](slot),
    shaderSource:(shader,source)=>{shader.source=source;},getShaderSource:shader=>shader.source,
    createProgram(){const program={shaders:[]};programs.push(program);return program;},
    attachShader:(program,shader)=>{program.shaders.push(shader);},deleteProgram:program=>{program.deleted=true;},
    getShaderInfoLog:shader=>programs.map(program=>program.shaders.includes(shader)&&broken(program)).find(Boolean)?.log??'',getProgramInfoLog:()=>'',
    // WebGL answers with null once the context is lost.
    getProgramParameter:(program,name)=>lost?null:name===gl.LINK_STATUS?!broken(program):name===gl.ACTIVE_UNIFORMS?uniformsOf(program).length:name===gl.ACTIVE_ATTRIBUTES?0:true,
    getActiveUniform:(program,at)=>program.uniforms[at],getAttribLocation:()=>0,getUniformLocation:(_program,name)=>({name}),
    readPixels(_x,_y,width,height,_format,_type,pixels){
      // A target's own size, asked of the shader (projected-frame-target-query.js).
      if(width===2&&height===1){pixels.set([canvas.width&255,canvas.width>>8,canvas.height&255,canvas.height>>8].flatMap((_,at,size)=>at<2?size:[]));return;}
      checks??=rightPixels(frames,canvas);
      let next=checks.next();
      if(next.done){checks=rightPixels(frames,canvas);next=checks.next();}
      next.value(pixels);
    },
  };
  const functions={},gl=new Proxy({},{get(_,name){
    if(typeof name!=='string')return undefined;
    if(name==='canvas')return canvas;
    if(name in NUMBERS)return NUMBERS[name];
    if(/^[A-Z0-9_]+$/.test(name)){if(!numbers.has(name))numbers.set(name,++serial);return numbers.get(name);}
    return functions[name]??=(...args)=>{
      if(!QUESTIONS.test(name))calls.push([name,...args]);
      watched.get(name)?.(...args);
      return (answers[name]??(name.startsWith('create')?()=>({made:name}):()=>undefined))(...args);
    };
  }});
  const tell=name=>canvas.dispatchEvent(new Event(name,{cancelable:true}));
  return {gl,calls,programs,
    count:name=>calls.filter(call=>call[0]===name).length,
    /** Runs `run` before every call of `name`, until it is set to null. */
    watch(name,run){if(run)watched.set(name,run);else watched.delete(name);},
    /** What the next getError() gives. */
    raise(error){errors.push(error);},
    /** Programs `test(program)` gives {log} for do not link. */
    breakPrograms(test){broken=test;},
    /** The context is gone; the browser tells so only with `told`. */
    lose({told=true}={}){lost=true;checks=null;if(told)tell('webglcontextlost');},
    tellLost(){tell('webglcontextlost');},
    restore(){lost=false;tell('webglcontextrestored');},
  };
}

/** Decoded pictures as the player's image broker gives them. A picture is there at once unless a test holds or breaks it. */
export function createPictures(){
  const leases=[],waiting=new Map(),broken=new Map();
  return {leases,
    hold(id){waiting.set(id,[]);},
    arrive(id){for(const show of waiting.get(id)??[])show();waiting.delete(id);},
    fail(id,error){if(error)broken.set(id,error);else broken.delete(id);},
    acquire(id){
      const lease={id,state:'ready',image:{width:2,height:2,id},error:null,promise:Promise.resolve(),releases:0,release(){this.releases++;}};
      leases.push(lease);
      if(broken.has(id)){lease.state='error';lease.image=null;lease.error=broken.get(id);lease.promise=Promise.reject(lease.error);lease.promise.catch(()=>{});}
      else if(waiting.has(id)){
        const image=lease.image;lease.state='loading';lease.image=null;
        lease.promise=new Promise(resolve=>waiting.get(id).push(()=>{lease.state='ready';lease.image=image;resolve();}));
      }
      return lease;
    }};
}

const page={window:{devicePixelRatio:1,addEventListener(){},removeEventListener(){}},navigator:{},self:globalThis,cancelAnimationFrame(){},requestAnimationFrame:()=>1};

/**
 * Opens the renderer on such a page. `size` is the canvas's in CSS pixels, `checked` the checked raster rules, `frames` with a frame profile
 * too, `pictures` a createPictures(); everything else is an option of the renderer.
 */
export async function openRenderer({size=[64,64],checked=false,frames=false,antialias=!checked&&!frames,pictures=null,assets=[],onReady,...options}={}){
  const canvas=new EventTarget();
  Object.assign(canvas,{clientWidth:size[0],clientHeight:size[1],width:300,height:150,style:{},setAttribute(){}});
  const context=createWebGl(canvas,{antialias,frames});canvas.getContext=()=>context.gl;
  for(const [name,value]of Object.entries({...page,WebGL2RenderingContext:class{static [Symbol.hasInstance](value){return value===context.gl;}}}))
    Object.defineProperty(globalThis,name,{value,configurable:true,writable:true});
  const quiet=console.log;console.log=()=>{};
  let three=null;
  try{
    const renderer=await createThreeRenderer(canvas,{kind:'three-webgl',antialias,getAssetManifest:()=>({assets}),...(pictures?{getImageAssets:()=>pictures}:{}),
      ...(checked||frames?{projectedRaster:'upper_left_checked'}:{}),...(frames?{projectedMaterialProfile:'rgb8_encoded_rebuild_v1'}:{}),
      onReady(value){three=value;return onReady?.(value);},...options});
    return {renderer,canvas,three,...context};
  }finally{console.log=quiet;}
}

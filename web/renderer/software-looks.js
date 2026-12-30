// What a material looks like without a graphics card. A page has no shader then, so a game says it in its
// player.presentation.json (`without_gpu`, docs/player-export.md): a ready-made look by name, or a module of its own.
import {createCanvas,css} from './software-pictures.js';
import {boxOf,spot} from './software-view.js';

const LOOKS=new Set(['plain','lit','tint','disc','ring','hidden']),FIELDS=new Set(['look','color','edge','radius','width','colors','ambient','sun']);
const COLORS=new Set(['linear','srgb','none']),PARTS=['copy','vertex','pixel','mark'];
const SUN=[.35,.85,.4],AMBIENT=.8,LIGHT=.3;
const invalid=message=>{throw Error('WITHOUT_GPU_INVALID: '+message);};

// Colours a game gives in numbers are linear, as its shaders write them; pictures and the screen are sRGB.
const STEP=8192,encoded=Float32Array.from({length:4*STEP+1},(_,i)=>{const c=i/STEP;return c<=.0031308?c*12.92:1.055*c**(1/2.4)-.055;});
export const encode=c=>c>0?encoded[Math.min(4*STEP,c*STEP+.5|0)]:0;

// `#rgb` to a name: whatever a 2D canvas takes, as three numbers from 0 to 1.
let reader=null;const parsed=new Map();
function numbersOf(color){
  if(parsed.has(color))return parsed.get(color);
  reader??=createCanvas(1,1).getContext('2d',{willReadFrequently:true});
  reader.clearRect(0,0,1,1);reader.fillStyle='#000';reader.fillStyle=color;reader.fillRect(0,0,1,1);
  const [r,g,b]=reader.getImageData(0,0,1,1).data,out=[r/255,g/255,b/255];parsed.set(color,out);return out;
}

/** One pixel of a colour, as the raster writes it. */
export function pixelOf(color,alpha){
  const [r,g,b]=numbersOf(color);
  return (Math.round(255*alpha)<<24|Math.round(255*b)<<16|Math.round(255*g)<<8|Math.round(255*r))>>>0;
}

function lookOf(key,value){
  const look=typeof value==='string'?{look:value}:value;
  if(!look||!LOOKS.has(look.look)||Object.keys(look).some(field=>!FIELDS.has(field))||look.colors!==undefined&&!COLORS.has(look.colors))invalid('look of '+key);
  return look;
}
// Names, and beginnings of names ("mesh:shade_*"): the whole name wins, then the longest beginning.
function table(entries){
  const whole=new Map(),starts=[];
  for(const [key,value] of entries)if(key.endsWith('*'))starts.push([key.slice(0,-1),value]);else whole.set(key,value);
  starts.sort((a,b)=>b[0].length-a[0].length);
  return name=>name===null?undefined:whole.get(name)??starts.find(([start])=>name.startsWith(start))?.[1];
}

/** `declared` is the game's `without_gpu`, `module` the default export of its module. */
export function createLooks(declared={},module=null){
  const materials=module?.materials??{};
  for(const [name,part] of Object.entries(materials))
    if(!part||Object.keys(part).some(key=>![...PARTS,'plane','through'].includes(key))||PARTS.some(key=>part[key]!==undefined&&typeof part[key]!=='function')||part.plane!==undefined&&!(Number.isFinite(part.plane)&&part.pixel))invalid('module material '+name);
  const look=table(Object.entries(declared.looks??{}).map(([key,value])=>[key,lookOf(key,value)])),code=table(Object.entries(materials));
  const found=new Map(),undeclared=new Set();
  function find(material,mesh,blended,normals){
    const names=[mesh,material],said=names.map(look).find(Boolean),part=names.map(code).find(Boolean)??null;
    if(said||part||!material)return {...said??{look:'plain'},part:said?.look==='hidden'?null:part};
    // A glow that a shader shapes would be a full rectangle over the game.
    const guess=blended?'hidden':normals?'lit':'plain';
    if(!undeclared.has(material))console.warn(`WITHOUT_GPU_UNDECLARED: ${material} looks ${guess}; without_gpu.looks in player.presentation.json says otherwise (docs/player-export.md)`);
    undeclared.add(material);
    return {look:guess,part:null};
  }
  return {
    /** How a mesh (`mesh:<id>`), or a sprite (null), with this material is drawn. */
    of(material,mesh,blended,normals=false){
      const key=`${material}|${mesh}|${blended}`;let known=found.get(key);
      if(!known)found.set(key,known=Object.freeze(find(material??null,mesh,blended,normals)));
      return known;
    },
    undeclared:()=>[...undeclared].sort(),
  };
}

/** The one colour of a `tint`: the look's own, or the material's uniform `tone`; as the screen shows it. */
export function toneOf(look,uniforms){
  if(look.color)return numbersOf(look.color);
  const tone=uniforms?.tone;
  return Array.isArray(tone)?[encode(tone[0]),encode(tone[1]),encode(tone[2])]:[0,0,0];
}

/** The light of a `lit` mesh: `{x, y, z, ambient, sun}`, the direction towards the sun. */
export function sunOf(look,uniforms){
  const [x,y,z]=Array.isArray(uniforms?.sunDir)?uniforms.sunDir:SUN,n=Math.hypot(x,y,z)||1;
  return {x:x/n,y:y/n,z:z/n,ambient:look.ambient??AMBIENT,sun:look.sun??LIGHT};
}

/** What a module's parts are given to work with. */
export function createTools({pictures,reader:meshes}){
  let world=null;
  return {
    begin(next){world=next;},
    tools:Object.freeze({
      /** `{data, width, height, image}`: one number a pixel (alpha, blue, green, red), rows top first; null while it loads. */
      picture(id){const p=pictures.get(id);return p&&{data:pictures.pixels(p),width:p.width,height:p.height,image:p.image};},
      /** The texels of a data texture (api.texture). */
      numbers(id){const entry=world.data_textures?.[id];return entry?meshes.texels(entry):null;},
      /** One pixel from numbers between 0 and 255. */
      rgba:(r,g,b,a=255)=>((a<0?0:a>255?255:a)<<24|(b<0?0:b>255?255:b)<<16|(g<0?0:g>255?255:g)<<8|(r<0?0:r>255?255:r))>>>0,
    }),
  };
}

/**
 * Discs, rings and a module's marks: drawn with a 2D canvas at the place of each copy. `seen(place)` tells whether it is
 * hidden behind something. Returns how many it drew.
 */
export function drawMarks(c,{mesh,entry,look,additive},view,{world,tools},seen=()=>true){
  const copy=new Float32Array(16),{part}=look,at=[0,0,0],corner=[0,0,0];let drawn=0;
  const toWorld=(x,y,z,out)=>spot(view,copy[0]*x+copy[3]*y+copy[6]*z+copy[9],copy[1]*x+copy[4]*y+copy[7]*z+copy[10],copy[2]*x+copy[5]*y+copy[8]*z+copy[11],out);
  const place={x:0,y:0,scale:0,mesh,number:0,corner:(x,y,z)=>{const [px,py]=toWorld(x,y,z,corner);return [px,py];}};
  for(let i=0;i<mesh.copies;i++){
    for(let n=0;n<16;n++)copy[n]=mesh.poses[i*16+n];
    [place.x,place.y,place.scale]=toWorld(0,0,0,at);place.number=i;
    if(!place.scale||!part?.through&&!seen(place))continue;
    c.setTransform(1,0,0,1,0,0);c.globalAlpha=1;c.globalCompositeOperation=additive?'lighter':'source-over';
    if(part?.mark){c.save();try{part.mark(c,place,copy,world,tools);}finally{c.restore();}}
    else round(c,look,place,copy,boxOf(entry,mesh),mesh);
    drawn++;
  }
  return drawn;
}
// A disc or a ring as large as the mesh: in its plane when it is flat, else facing the camera.
function round(c,look,place,copy,{middle:[x,y,z],half},{vertices,color}){
  const flat=half.findIndex(v=>v<1e-6),[a,b]=flat===0?[1,2]:flat===1?[0,2]:[0,1],m=place.corner(x,y,z);
  if(flat>=0){
    const to=axis=>{const at=[x,y,z];at[axis]+=half[axis];const [px,py]=place.corner(...at);return [px-m[0],py-m[1]];};
    c.setTransform(...to(a),...to(b),m[0],m[1]);
  }else{const r=place.scale*Math.max(...half)*Math.hypot(copy[0],copy[1],copy[2]);c.setTransform(r,0,0,r,m[0],m[1]);}
  if(look.colors==='none')circle(c,look,'#fff',1);
  else circle(c,look,css(...[0,1,2].map(n=>(look.colors==='srgb'?Number:encode)(vertices[color+n]*copy[12+n]))),vertices[color+3]*copy[15]);
}
/** A `disc` or a `ring` in the circle of radius 1 around the middle of what the canvas is set to. */
export function circle(c,{look,color,edge,radius=1,width=.24},own,alpha){
  const line=look==='ring'?color??own:edge,band=Math.min(width,radius); // a band wider than the circle fills it
  c.globalAlpha=Math.min(1,Math.max(0,alpha));c.beginPath();c.arc(0,0,line?radius-band/2:radius,0,Math.PI*2);
  if(look==='disc'){c.fillStyle=color??own;c.fill();}
  if(line){c.lineWidth=band;c.strokeStyle=line;c.stroke();}
}

/** How bright a corner of a `lit` mesh is: `v[at]` is where its normal begins, `M[b]` where its copy does. */
export function lightAt(sun,v,at,M,b){
  const x=v[at],y=v[at+1],z=v[at+2],X=M[b]*x+M[b+3]*y+M[b+6]*z,Y=M[b+1]*x+M[b+4]*y+M[b+7]*z,Z=M[b+2]*x+M[b+5]*y+M[b+8]*z;
  const n=Math.sqrt(X*X+Y*Y+Z*Z);
  return sun.ambient+(n>0?sun.sun*Math.max(0,(X*sun.x+Y*sun.y+Z*sun.z)/n):0);
}

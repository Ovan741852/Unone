// The pictures a surface without a graphics card draws, on the leases every renderer shares (image broker,
// ../shared/asset-encoding.js): as they are for a 2D canvas, as pixels for the raster, and cut out in other colours.
import {canvasImage} from '../shared/ktx2-images.mjs';

const IDLE=120,TINT_PIXELS=8e6,TINT_IDLE=30,PLAIN_SIDE=64,PLAIN_LOOKUPS=48,PLAIN_KEPT=4096;
const SHAPE_SIZE=32,STEPS=31;

export function createCanvas(width,height){return Object.assign(document.createElement('canvas'),{width,height});}
/** A colour as a 2D canvas writes it, from numbers between 0 and 1. */
export const css=(r,g,b)=>`rgb(${byte(r)},${byte(g)},${byte(b)})`;
const byte=v=>Math.round(255*Math.min(1,Math.max(0,v)));

export function createPictures(getImageAssets){
  const records=new Map(),tints=new Map(),wanted=new Set(),scratch=createCanvas(1,1),reader=scratch.getContext('2d',{willReadFrequently:true});
  let frame=0,lookups=0,tinted=0;

  function open(id){
    const record={id,lease:null,error:null,used:frame,width:0,height:0,image:null,pixels:null,plain:new Map(),patterns:null};
    records.set(id,record);
    try{
      const lease=record.lease=getImageAssets().acquire(id);
      lease.promise?.catch(()=>{});
    }catch(error){record.error=error;}
    return record;
  }
  function settle(record){
    const {lease}=record;
    if(record.image||record.error||!lease)return;
    if(lease.state==='error')record.error=lease.error??Error('IMAGE_ASSET_FAILED: '+record.id);
    else if(lease.state==='ready')try{
      const image=record.image=canvasImage(lease.image,record.id);
      record.width=image.naturalWidth||image.width;record.height=image.naturalHeight||image.height;
    }catch(error){record.error=error;}
  }
  /** The picture, or null while it is loading or when it failed; the frame then has a hole (`missing`). */
  function get(id){
    if(!id||!getImageAssets?.())return null;
    const record=records.get(id)??open(id);
    record.used=frame;settle(record);
    if(record.image)return record;
    wanted.add(id);return null;
  }
  // Rows top first, one number a pixel: alpha, blue, green, red from the highest byte down.
  function pixels(picture){
    if(!picture.pixels){
      scratch.width=picture.width;scratch.height=picture.height;reader.drawImage(picture.image,0,0);
      picture.pixels=new Uint32Array(reader.getImageData(0,0,picture.width,picture.height).data.buffer);
      scratch.width=scratch.height=1;
    }
    return picture.pixels;
  }
  /**
   * The one colour of a cell of a picture, or -1: meshes take their plain rectangles from a white spot of an atlas, and
   * filling those is quicker than cutting them out in each colour. A cell is looked at once.
   */
  function plain(picture,x,y,w,h){
    if(w>PLAIN_SIDE||h>PLAIN_SIDE)return -1;
    const key=x+','+y+','+w+','+h,known=picture.plain.get(key);
    if(known!==undefined)return known;
    if(lookups>=PLAIN_LOOKUPS)return -1;
    lookups++;
    const across=Math.max(1,Math.floor(w)),down=Math.max(1,Math.floor(h));
    scratch.width=across;scratch.height=down;reader.imageSmoothingEnabled=false;
    reader.drawImage(picture.image,Math.min(picture.width-1,Math.ceil(x)),Math.min(picture.height-1,Math.ceil(y)),across,down,0,0,across,down);
    const data=new Uint32Array(reader.getImageData(0,0,across,down).data.buffer),one=data.every(pixel=>pixel===data[0])?data[0]:-1;
    if(picture.plain.size>=PLAIN_KEPT)picture.plain.clear();
    picture.plain.set(key,one);return one;
  }
  /**
   * A cell of a picture in another colour: multiplied by it, or, `flat`, only its outline filled with it. No larger than
   * `across` x `down` pixels show, and kept while it is in use.
   */
  function tint(picture,x,y,w,h,r,g,b,flat,across,down){
    let part=1;while(part>1/8&&w*part/2>=across&&h*part/2>=down)part/=2;
    const R=Math.round(Math.min(1,Math.max(0,r))*STEPS),G=Math.round(Math.min(1,Math.max(0,g))*STEPS),B=Math.round(Math.min(1,Math.max(0,b))*STEPS);
    const key=`${picture.id}|${x},${y},${w},${h}|${part}|${R},${G},${B},${flat?1:0}`;
    let entry=tints.get(key);
    if(!entry){
      const width=Math.max(1,Math.ceil(w*part)),height=Math.max(1,Math.ceil(h*part)),canvas=globalThis.OffscreenCanvas?new OffscreenCanvas(width,height):createCanvas(width,height),c=canvas.getContext('2d');
      const cut=()=>c.drawImage(picture.image,x,y,w,h,0,0,width,height);
      cut();c.fillStyle=css(R/STEPS,G/STEPS,B/STEPS);
      c.globalCompositeOperation=flat?'source-in':'multiply';c.fillRect(0,0,width,height);
      if(!flat){c.globalCompositeOperation='destination-in';cut();}
      // A canvas is copied each time it is drawn from, a picture is not.
      tints.set(key,entry={image:canvas.transferToImageBitmap?.()??canvas,picture,used:frame,pixels:width*height});tinted+=entry.pixels;
    }
    entry.used=frame;return entry.image;
  }
  function drop(key,entry){tints.delete(key);tinted-=entry.pixels;if(entry.image.close)entry.image.close();else entry.image.width=entry.image.height=0;}
  function begin(){
    frame++;lookups=0;wanted.clear();
    if(tinted>TINT_PIXELS)for(const [key,entry] of tints)if(frame-entry.used>TINT_IDLE)drop(key,entry);
    if(frame%30)return;
    for(const record of [...records.values()])if(frame-record.used>IDLE)release(record);
  }
  function release(record){
    records.delete(record.id);
    for(const [key,entry] of tints)if(entry.picture===record)drop(key,entry);
    record.lease?.release();
  }
  const shapes={};
  /** One of the four shapes a particle without a picture has (particles.js). */
  function shape(name){
    if(shapes[name])return shapes[name];
    const image=createCanvas(SHAPE_SIZE,SHAPE_SIZE),c=image.getContext('2d'),data=c.createImageData(SHAPE_SIZE,SHAPE_SIZE);
    for(let i=0;i<SHAPE_SIZE*SHAPE_SIZE;i++){
      const u=(i%SHAPE_SIZE+.5)/SHAPE_SIZE*2-1,v=(Math.floor(i/SHAPE_SIZE)+.5)/SHAPE_SIZE*2-1;
      data.data.fill(255,i*4,i*4+3);data.data[i*4+3]=byte(cover(name,u,v));
    }
    c.putImageData(data,0,0);
    return shapes[name]={id:'shape:'+name,image,width:SHAPE_SIZE,height:SHAPE_SIZE,pixels:new Uint32Array(data.data.buffer),plain:new Map(),patterns:null};
  }
  return {
    get,pixels,plain,tint,shape,begin,
    /** Whether something drawn since `begin` had no picture yet. */
    get missing(){return wanted.size>0;},
    /** What drawn frames asked for and do not have, by asset id. */
    images(){
      const loading=[],failed=[];
      for(const id of wanted){const error=records.get(id)?.error;if(error)failed.push({id,error:String(error.message??error)});else loading.push(id);}
      return {loading,failed};
    },
    settled:()=>Promise.all([...records.values()].map(record=>record.lease?.promise?.catch(()=>{}))),
    clear(){for(const record of [...records.values()])release(record);},
    metrics:()=>({pictures:records.size,tinted_cells:tints.size,tinted_pixels:tinted}),
  };
}
const smooth=(a,b,x)=>{const t=Math.min(1,Math.max(0,(x-a)/(b-a)));return t*t*(3-2*t);};
function cover(name,u,v){
  const r=Math.hypot(u,v);
  if(name==='diamond')return 1-smooth(.82,1,Math.abs(u)+Math.abs(v));
  if(name==='ring')return (1-smooth(.1,.24,Math.abs(r-.72)))*(1-smooth(.9,1,r));
  if(name==='streak')return 1-smooth(.72,1,Math.hypot(u*2.6,v));
  return 1-smooth(.72,1,r);
}

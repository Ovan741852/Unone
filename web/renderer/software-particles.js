// Particles on a surface without a graphics card: those of the world among its other items, and those over the UI on a
// canvas of their own. A dissolving particle fades instead, and one between two cells of its sheet shows the nearer.
import {PARTICLE_VALUES} from '../shared/particle-rows.mjs';
import {spot} from './software-view.js';
import {encode} from './software-looks.js';
import {ADD,OVER} from './software-raster.js';

const WHOLE=[0,0,1,1],at=[0,0,0];
const faded=([from,soft])=>{const t=Math.min(1,Math.max(0,(.75-from)/Math.max(1e-6,soft)));return t*t*(3-2*t);};
const cellOf=particle=>(particle.uv_next&&particle.frame_blend>=.5?particle.uv_next:particle.uv)??WHOLE;

/** The world's particles of one item of the list, in the raster (`raster`) or on the canvas. */
export function drawParticles(list,{view,pictures,painter,context,raster}){
  let drawn=0;
  for(const particle of list){
    const {position:p,size,color=[1,1,1,1],rotation=0,erosion}=particle,alpha=Math.min(1,color[3]??1)*(erosion?faded(erosion):1);
    if(!(size>0&&alpha>0))continue;
    const picture=particle.texture?pictures.get(particle.texture):pictures.shape(particle.sprite_shape??'soft_circle');
    if(!picture)continue;
    const [x,y,scale]=spot(view,p.x,p.y,p.z??0,at);
    if(!scale)continue;
    const cell=cellOf(particle),height=size*scale,width=height*picture.width*cell[2]/(picture.height*cell[3]),tint=[encode(color[0]),encode(color[1]),encode(color[2]),alpha];
    if(raster)raster.sprite(x,y,scale/view.focal,width/2,height/2,rotation,picture,pictures.pixels(picture),cell,tint,particle.additive?ADD:OVER);
    else paint(context,painter,picture,x,y,width,height,rotation,cell,tint,particle.additive);
    drawn++;
  }
  return drawn;
}
function paint(c,painter,picture,x,y,width,height,turn,[u,v,w,h],[r,g,b,alpha],additive){
  const cos=Math.cos(turn),sin=Math.sin(turn);
  c.setTransform(cos*width,-sin*width,sin*height,cos*height,x-(cos*width+sin*height)/2,y-(cos*height-sin*width)/2);
  c.globalAlpha=alpha;c.globalCompositeOperation=additive?'lighter':'source-over';
  painter.cut(picture,u*picture.width,v*picture.height,w*picture.width,h*picture.height,r,g,b,false,width,height,true);
}

/** The particles over the UI, from the rows the engine publishes: places in hundredths of the canvas' height, from its lower left. */
export function drawOverlayParticles(c,{styles,rows},{pictures,painter}){
  const unit=c.canvas.height/100;let drawn=0;
  for(let i=0;i<rows.length;i+=PARTICLE_VALUES){
    const style=styles[rows[i]],size=rows[i+5],eroded=rows[i+12]===rows[i+12],alpha=Math.min(1,rows[i+9])*(eroded?faded([rows[i+12],rows[i+13]]):1);
    if(!(size>0&&alpha>0))continue;
    const picture=(style.texture&&pictures.get(style.texture))??pictures.shape(style.sprite_shape);
    if(!picture)continue;
    const next=rows[i+11]>=.5&&rows[i+18]===rows[i+18],from=next?18:14,cell=rows[i+from]===rows[i+from]?[rows[i+from],rows[i+from+1],rows[i+from+2],rows[i+from+3]]:WHOLE;
    const height=size*unit,width=height*picture.width*cell[2]/(picture.height*cell[3]);
    paint(c,painter,picture,rows[i+2]*unit,c.canvas.height-rows[i+3]*unit,width,height,rows[i+10],cell,[rows[i+6],rows[i+7],rows[i+8],alpha],style.additive);
    drawn++;
  }
  return drawn;
}

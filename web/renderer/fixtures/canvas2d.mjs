// A 2D canvas for tests in Node: pixels asked at their middles, pictures by their nearest pixel, no smooth edges.
// Only what the software surface uses (../software-*.js). `context.log` tells what was drawn, first to last.
const BLEND={
 'source-over':(s,d,a,b)=>s*a+d*b*(1-a),lighter:(s,d,a,b)=>s*a+d*b,
};
const IDENTITY=[1,0,0,1,0,0];
export class FakeCanvas{
 constructor(width=300,height=150){this.style={};this.dataset={};this.children=[];this.w=width;this.h=height;this.clear();}
 get width(){return this.w;}set width(v){this.w=v;this.clear();}
 get height(){return this.h;}set height(v){this.h=v;this.clear();}
 get clientWidth(){return this.css?.[0]??this.w;}get clientHeight(){return this.css?.[1]??this.h;}
 clear(){this.data=new Uint8ClampedArray(this.w*this.h*4);this.context?.reset();}
 getContext(kind){if(kind!=='2d')return null;return this.context??=new FakeContext(this);}
 setAttribute(){}remove(){this.removed=true;}after(next){(this.next??=[]).push(next);}
 at(x,y){return [...this.data.subarray((y*this.w+x)*4,(y*this.w+x)*4+4)];}
}
function colour(style){
 if(style.startsWith('rgb'))return [...style.match(/[\d.]+/g).slice(0,3).map(Number),255];
 let hex=style.slice(1);if(hex.length<6)hex=[...hex].map(c=>c+c).join('');
 return [0,2,4,6].map(i=>i<hex.length?parseInt(hex.slice(i,i+2),16):255);
}
class FakeContext{
 constructor(canvas){this.canvas=canvas;this.log=[];this.reset();}
 reset(){this.m=IDENTITY;this.globalAlpha=1;this.globalCompositeOperation='source-over';this.fillStyle='#000';this.strokeStyle='#000';this.lineWidth=1;this.path=[];this.box=null;this.imageSmoothingEnabled=true;}
 save(){(this.stack??=[]).push({...this,stack:undefined,log:undefined});}
 restore(){const {stack,log,...state}=this.stack.pop();Object.assign(this,state);}
 setTransform(...m){this.m=m;}
 // `shade(x, y)` answers in the space of the transform: a colour, or null where there is nothing to draw.
 paint(shade,whole=false){
  const {w,h,data}=this.canvas,[a,b,c,d,e,f]=this.m,det=a*d-b*c,op=this.globalCompositeOperation;
  if(!det)return;
  for(let y=0,i=0;y<h;y++)for(let x=0;x<w;x++,i+=4){
   if(this.box&&(x<this.box[0]||y<this.box[1]||x>=this.box[2]||y>=this.box[3]))continue;
   const px=x+.5-e,py=y+.5-f,s=shade((d*px-c*py)/det,(a*py-b*px)/det);
   if(!s&&!whole)continue;
   const sa=s?s[3]/255*this.globalAlpha:0,da=data[i+3]/255;let out,oa;
   if(op==='destination-in'){oa=da*sa;out=[0,1,2].map(n=>data[i+n]);}
   else if(op==='source-in'){oa=da*sa;out=s?s.slice(0,3):[0,0,0];}
   else if(op==='multiply'){oa=sa+da*(1-sa);out=[0,1,2].map(n=>((1-da)*sa*s[n]+sa*da*s[n]*data[i+n]/255+(1-sa)*da*data[i+n])/(oa||1));}
   else{oa=Math.min(1,op==='lighter'?sa+da:sa+da*(1-sa));out=[0,1,2].map(n=>BLEND[op](s[n],data[i+n],sa,da)/(oa||1));}
   data.set([...out,oa*255],i);
  }
 }
 fillRect(x,y,w,h){const c=colour(this.fillStyle);this.log.push(['rect',this.fillStyle]);this.paint((X,Y)=>X>=x&&X<x+w&&Y>=y&&Y<y+h?c:null);}
 clearRect(x,y,w,h){const {data}=this.canvas;if(x<=0&&y<=0&&w>=this.canvas.w&&h>=this.canvas.h){data.fill(0);return;}throw Error('only whole canvases are cleared');}
 drawImage(image,...n){
  const from=image.data?image:null,[sx,sy,sw,sh,dx,dy,dw,dh]=n.length===8?n:[0,0,image.width,image.height,n[0],n[1],n[2]??image.width,n[3]??image.height];
  if(!from)throw Error('not a picture');
  this.log.push(['image',image.name??'canvas',sx,sy,sw,sh]);
  this.paint((X,Y)=>{
   const u=(X-dx)/dw,v=(Y-dy)/dh;if(u<0||u>=1||v<0||v>=1)return null;
   const x=Math.min(image.width-1,Math.floor(sx+u*sw)),y=Math.min(image.height-1,Math.floor(sy+v*sh)),i=(y*image.width+x)*4;
   return [image.data[i],image.data[i+1],image.data[i+2],image.data[i+3]];
  },this.globalCompositeOperation==='destination-in');
 }
 beginPath(){this.path=[];}closePath(){}
 device(x,y){const [a,b,c,d,e,f]=this.m;return [a*x+c*y+e,b*x+d*y+f];}
 moveTo(x,y){this.path.push([this.device(x,y)]);}lineTo(x,y){this.path.at(-1).push(this.device(x,y));}
 arc(x,y,r){for(let i=0;i<48;i++){const t=i/24*Math.PI;this[i?'lineTo':'moveTo'](x+r*Math.cos(t),y+r*Math.sin(t));}}
 rect(x,y,w,h){this.moveTo(x,y);this.lineTo(x+w,y);this.lineTo(x+w,y+h);this.lineTo(x,y+h);}
 clip(){const [[a,b],,[c,d]]=this.path[0];this.box=[a,b,c,d];} // of one upright rectangle
 stroke(){this.log.push(['stroke',this.strokeStyle]);}
 createPattern(image){return {image};}
 fill(){
  const {m,path}=this,{image}=this.fillStyle,c=image?null:colour(this.fillStyle);this.log.push(['path',image?.name??this.fillStyle]);
  const [a,b,cc,d,e,f]=m,det=a*d-b*cc,inside=(x,y)=>{
   let winding=0;for(const p of path)for(let i=0;i<p.length;i++){const [x0,y0]=p[i],[x1,y1]=p[(i+1)%p.length];
    if(y0<=y!==y1<=y&&x<x0+(y-y0)/(y1-y0)*(x1-x0))winding+=y1>y0?1:-1;}
   return winding!==0;};
  this.m=IDENTITY;
  this.paint((x,y)=>{
   if(!inside(x,y))return null;
   if(c)return c;
   const px=x-e,py=y-f,X=(d*px-cc*py)/det,Y=(a*py-b*px)/det,wrap=(v,n)=>((Math.floor(v)%n)+n)%n,i=(wrap(Y,image.height)*image.width+wrap(X,image.width))*4;
   return [image.data[i],image.data[i+1],image.data[i+2],image.data[i+3]];
  });
  this.m=m;
 }
 createImageData(width,height){return {width,height,data:new Uint8ClampedArray(width*height*4)};}
 getImageData(x,y,w,h){const out=this.createImageData(w,h);for(let r=0;r<h;r++)out.data.set(this.canvas.data.subarray(((y+r)*this.canvas.w+x)*4,((y+r)*this.canvas.w+x+w)*4),r*w*4);return out;}
 putImageData(image,x,y){for(let r=0;r<image.height;r++)for(let c=0;c<image.width;c++)if(x+c>=0&&x+c<this.canvas.w&&y+r>=0&&y+r<this.canvas.h)this.canvas.data.set(image.data.subarray((r*image.width+c)*4,(r*image.width+c)*4+4),((y+r)*this.canvas.w+x+c)*4);}
}
/** A picture of one letter a pixel, rows from the top: `{r:[255,0,0]}` says what a letter is. */
export function picture(name,rows,colours){
 const width=rows[0].length,height=rows.length,data=new Uint8ClampedArray(width*height*4);
 rows.forEach((row,y)=>[...row].forEach((letter,x)=>{const c=colours[letter];if(c)data.set([c[0],c[1],c[2],c[3]??255],(y*width+x)*4);}));
 return {name,width,height,data};
}
/** Pictures as a game's assets, there at once, or never for one that is null. */
export function assets(pictures){
 const leases=[];
 return {leases,acquire(id){
  const image=pictures[id],lease={id,state:image?'ready':'loading',image,released:0,promise:image?Promise.resolve(image):new Promise(()=>{}),release(){this.released++;}};
  leases.push(lease);return lease;
 }};
}
/** A page for the surface: document, console silent, and the canvas with a size on the screen. */
export function page(width,height){
 const canvas=new FakeCanvas(width,height);canvas.css=[width,height];
 globalThis.document={createElement:()=>new FakeCanvas(),baseURI:'http://fixture/'};
 return canvas;
}
const text=array=>Buffer.from(array.buffer,array.byteOffset,array.byteLength).toString('base64');
/** A published mesh from corners `[x, y, z, u, v, r, g, b, a, ...attributes]`. */
export const mesh=(corners,indices,rest={})=>({revision:1,vertex_count:corners.length,index_count:indices.length,vertices:text(new Float32Array(corners.flat())),indices:text(new Uint32Array(indices)),format:'f32le-p3-uv2-rgba4-u32-v1',material:{},...rest});
export const at=(x,y,z=0,scale=1)=>({position:{x,y,z},rotation:{x:0,y:0,z:0},scale:{x:scale,y:scale,z:scale}});
/** A square around the middle, its picture upright on it; `uv` is where that begins and ends. */
export const square=(size=1,{colour:[r,g,b,a]=[1,1,1,1],uv:[u0,v0,u1,v1]=[0,0,1,1],...rest}={})=>mesh(
 [[-size/2,-size/2,0,u0,v0,r,g,b,a],[size/2,-size/2,0,u1,v0,r,g,b,a],[size/2,size/2,0,u1,v1,r,g,b,a],[-size/2,size/2,0,u0,v1,r,g,b,a]],[0,1,2,0,2,3],rest);

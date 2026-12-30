// Triangles on the processor, for a scene with a 3D camera: a 1/z buffer, pictures in correct perspective, cut at the
// near plane. Solid ones write depth; blended ones, drawn after them in the order of the list, only ask for it.
// The inner loops are those that seven games were already played with (Funppy's tools/compat).
import {COPY,eachCopy} from './software-view.js';
import {encode,lightAt} from './software-looks.js';

const SPOT=5,EDGE=1e-5;
// Where in a pixel a triangle is asked. Not its middle: a line between two triangles that runs through the middles of
// pixels, as in a square on the grid, would be drawn by both.
const PX=.50137,PY=.50071;
export const OVER=1,ADD=2;
const ALL=0,SOME=1,NONE=2;

export function createRaster(){
  let W=0,H=0,image=null,pixels=new Uint32Array(0),z=new Float32Array(0),triangles=0;
  // Corners on the screen: x, y, 1/z, u/z, v/z. Four more than the mesh has, for a triangle that is cut.
  let scene=new Float32Array(SPOT*8);
  // The colours of a triangle's three corners, r, g, b from 0 to 255 and a from 0 to 1.
  const tone=new Float64Array(12);
  // What `bounds` found: the first and last column and row, and how two of the weights change across and down.
  const span=new Int32Array(4),step=new Float64Array(4);

  function resize(context,width,height){
    if(W===width&&H===height)return;
    W=width;H=height;image=context.createImageData(W,H);pixels=new Uint32Array(image.data.buffer);z=new Float32Array(W*H);
  }
  function begin(color){triangles=0;z.fill(0);pixels.fill(color);}

  // The pixels a triangle may cover, and how its weights change from one to the next; false when it covers none.
  // `side` is 1 when only a front may be seen, -1 when it is the other way round, 0 for both.
  function bounds(a,b,c,side){
    const p=scene,ax=p[a],ay=p[a+1],bx=p[b],by=p[b+1],cx=p[c],cy=p[c+1];
    const x0=Math.max(0,Math.ceil(Math.min(ax,bx,cx)-PX)),x1=Math.min(W-1,Math.floor(Math.max(ax,bx,cx)-PX));
    if(!(x1>=x0))return false;
    const y0=Math.max(0,Math.ceil(Math.min(ay,by,cy)-PY)),y1=Math.min(H-1,Math.floor(Math.max(ay,by,cy)-PY));
    if(!(y1>=y0))return false;
    const det=(by-cy)*(ax-cx)+(cx-bx)*(ay-cy);
    if(Math.abs(det)<1e-6||det*side>0)return false;
    span[0]=x0;span[1]=x1;span[2]=y0;span[3]=y1;step[0]=(by-cy)/det;step[1]=(cx-bx)/det;step[2]=(cy-ay)/det;step[3]=(ax-cx)/det;
    triangles++;return true;
  }

  // The ways to fill the triangle that `bounds` measured. A solid one in one colour, or with a picture times it.
  function flat(a,b,c,{texture,data,cut}){
    const p=scene,az=p[a+2],bz=p[b+2],cz=p[c+2],cx=p[c]-PX,cy=p[c+1]-PY,au=p[a+3],av=p[a+4],bu=p[b+3],bv=p[b+4],cu=p[c+3],cv=p[c+4];
    const first=span[0],last=span[1],end=span[3],da=step[0],day=step[1],db=step[2],dby=step[3],out=pixels,deep=z,across=W;
    const R=tone[0]/255,G=tone[1]/255,B=tone[2]/255,color=pack(tone[0],tone[1],tone[2]),white=R===1&&G===1&&B===1;
    const width=data?texture.width:0,height=data?texture.height:0,hole=cut?cut/Math.max(1e-6,tone[3]):0;
    for(let y=span[2];y<=end;y++){
      let f=da*(first-cx)+day*(y-cy),q=db*(first-cx)+dby*(y-cy);
      for(let x=first,i=y*across+first;x<=last;x++,i++,f+=da,q+=db){
        const m=1-f-q;
        if(f<-EDGE||q<-EDGE||m<-EDGE)continue;
        const depth=f*az+q*bz+m*cz;
        if(deep[i]>depth)continue;
        if(data){
          const away=1/depth,src=data[row(1-(f*av+q*bv+m*cv)*away,height)*width+row((f*au+q*bu+m*cu)*away,width)];
          if((src>>>24)<hole)continue;
          out[i]=white?src|0xff000000:pack((src&255)*R,((src>>>8)&255)*G,((src>>>16)&255)*B);
        }else out[i]=color;
        deep[i]=depth;
      }
    }
  }

  // The same with colours that change from corner to corner.
  function shaded(a,b,c,{texture,data,cut}){
    const p=scene,az=p[a+2],bz=p[b+2],cz=p[c+2],cx=p[c]-PX,cy=p[c+1]-PY,au=p[a+3],av=p[a+4],bu=p[b+3],bv=p[b+4],cu=p[c+3],cv=p[c+4];
    const first=span[0],last=span[1],end=span[3],da=step[0],day=step[1],db=step[2],dby=step[3],out=pixels,deep=z,across=W;
    const width=data?texture.width:0,height=data?texture.height:0,by=data?1/255:1,al=az*by,bl=bz*by,cl=cz*by;
    const ar=tone[0]*al,ag=tone[1]*al,ab=tone[2]*al,aa=tone[3]*az,br=tone[4]*bl,bg=tone[5]*bl,bb=tone[6]*bl,ba=tone[7]*bz,cr=tone[8]*cl,cg=tone[9]*cl,cb=tone[10]*cl,ca=tone[11]*cz;
    for(let y=span[2];y<=end;y++){
      let f=da*(first-cx)+day*(y-cy),q=db*(first-cx)+dby*(y-cy);
      for(let x=first,i=y*across+first;x<=last;x++,i++,f+=da,q+=db){
        const m=1-f-q;
        if(f<-EDGE||q<-EDGE||m<-EDGE)continue;
        const depth=f*az+q*bz+m*cz;
        if(deep[i]>depth)continue;
        const away=1/depth,r=(f*ar+q*br+m*cr)*away,g=(f*ag+q*bg+m*cg)*away,h=(f*ab+q*bb+m*cb)*away;
        if(data){
          const src=data[row(1-(f*av+q*bv+m*cv)*away,height)*width+row((f*au+q*bu+m*cu)*away,width)];
          if((src>>>24)*(f*aa+q*ba+m*ca)*away<cut)continue;
          out[i]=pack((src&255)*r,((src>>>8)&255)*g,((src>>>16)&255)*h);
        }else out[i]=pack(r,g,h);
        deep[i]=depth;
      }
    }
  }

  // A solid one with a game's own pixels.
  function own(a,b,c,pixel){
    const p=scene,az=p[a+2],bz=p[b+2],cz=p[c+2],cx=p[c]-PX,cy=p[c+1]-PY,au=p[a+3],av=p[a+4],bu=p[b+3],bv=p[b+4],cu=p[c+3],cv=p[c+4];
    const first=span[0],last=span[1],end=span[3],da=step[0],day=step[1],db=step[2],dby=step[3],out=pixels,deep=z,across=W,al=az/255,bl=bz/255,cl=cz/255;
    const ar=tone[0]*al,ag=tone[1]*al,ab=tone[2]*al,aa=tone[3]*az,br=tone[4]*bl,bg=tone[5]*bl,bb=tone[6]*bl,ba=tone[7]*bz,cr=tone[8]*cl,cg=tone[9]*cl,cb=tone[10]*cl,ca=tone[11]*cz;
    for(let y=span[2];y<=end;y++){
      let f=da*(first-cx)+day*(y-cy),q=db*(first-cx)+dby*(y-cy);
      for(let x=first,i=y*across+first;x<=last;x++,i++,f+=da,q+=db){
        const m=1-f-q;
        if(f<-EDGE||q<-EDGE||m<-EDGE)continue;
        const depth=f*az+q*bz+m*cz;
        if(deep[i]>depth)continue;
        const away=1/depth,src=pixel((f*au+q*bu+m*cu)*away,(f*av+q*bv+m*cv)*away,(f*ar+q*br+m*cr)*away,(f*ag+q*bg+m*cg)*away,(f*ab+q*bb+m*cb)*away,(f*aa+q*ba+m*ca)*away);
        if(!(src>>>24))continue;
        out[i]=src|0xff000000;deep[i]=depth;
      }
    }
  }

  // Any other: a picture that repeats, a blend.
  function any(a,b,c,job){
    const p=scene,az=p[a+2],bz=p[b+2],cz=p[c+2],cx=p[c]-PX,cy=p[c+1]-PY,au=p[a+3],av=p[a+4],bu=p[b+3],bv=p[b+4],cu=p[c+3],cv=p[c+4];
    const {data,texture,cut,wrap,pixel,blend}=job,edge=blend?0:-EDGE;
    const ar=tone[0]*az,ag=tone[1]*az,ab=tone[2]*az,aa=tone[3]*az,br=tone[4]*bz,bg=tone[5]*bz,bb=tone[6]*bz,ba=tone[7]*bz,cr=tone[8]*cz,cg=tone[9]*cz,cb=tone[10]*cz,ca=tone[11]*cz;
    const first=span[0],last=span[1],end=span[3],da=step[0],day=step[1],db=step[2],dby=step[3];
    const width=texture?.width??0,height=texture?.height??0,far=pixel||data;
    for(let y=span[2];y<=end;y++){
      let f=da*(first-cx)+day*(y-cy),q=db*(first-cx)+dby*(y-cy);
      for(let x=first,i=y*W+first;x<=last;x++,i++,f+=da,q+=db){
        const m=1-f-q;
        if(f<edge||q<edge||m<edge)continue;
        const depth=f*az+q*bz+m*cz;
        if(z[i]>depth)continue;
        const away=1/depth;let r=(f*ar+q*br+m*cr)*away,g=(f*ag+q*bg+m*cg)*away,h=(f*ab+q*bb+m*cb)*away,alpha=(f*aa+q*ba+m*ca)*away;
        if(far){
          let u=(f*au+q*bu+m*cu)*away,v=(f*av+q*bv+m*cv)*away,src;
          if(pixel)src=pixel(u,v,r/255,g/255,h/255,alpha);
          else{
            if(wrap){u-=Math.floor(u);v-=Math.floor(v);}
            src=data[row(1-v,height)*width+row(u,width)];
          }
          const own=src>>>24;
          if(pixel){r=src&255;g=(src>>>8)&255;h=(src>>>16)&255;alpha=own/255;if(!own)continue;}
          else{if(own*alpha<cut)continue;r*=(src&255)/255;g*=((src>>>8)&255)/255;h*=((src>>>16)&255)/255;alpha*=own/255;}
        }
        if(!blend){pixels[i]=pack(r,g,h);z[i]=depth;}
        else if(alpha>0)pixels[i]=mix(pixels[i],r,g,h,alpha<1?alpha:1,blend);
      }
    }
  }

  // Puts the corners of one copy on the screen. SOME when one of them is behind the near plane, NONE when all of them are
  // past the same edge of the screen: such a copy has nothing to show.
  function place(mesh,src,stride,uv,M,b,view){
    const {W:w,H:h,focal,near,fx,fy,fz,rx,ry,rz,ux,uy,uz}=view,ox=M[b+9]-view.ex,oy=M[b+10]-view.ey,oz=M[b+11]-view.ez,{count}=mesh;
    const xx=M[b],xy=M[b+1],xz=M[b+2],yx=M[b+3],yy=M[b+4],yz=M[b+5],zx=M[b+6],zy=M[b+7],zz=M[b+8];
    if(scene.length<(count+4)*SPOT)scene=new Float32Array((count+4)*SPOT);
    const out=scene,{billboard}=mesh;let behind=false,left=Infinity,right=-Infinity,top=Infinity,bottom=-Infinity;
    for(let i=0,j=0,a=0;i<count;i++,j+=stride,a+=SPOT){
      const X=src[j],Y=src[j+1],Z=src[j+2];
      const x=xx*X+yx*Y+zx*Z+ox,y=xy*X+yy*Y+zy*Z+oy,k=xz*X+yz*Y+zz*Z+oz,depth=x*fx+y*fy+k*fz;
      if(depth<near){out[a+2]=-1;behind=true;continue;}
      const inv=1/depth;let X2=w/2+focal*(x*rx+y*ry+k*rz)*inv,Y2=h/2-focal*(x*ux+y*uy+k*uz)*inv;
      if(billboard){X2+=src[j+3];Y2+=src[j+4];}
      out[a]=X2;out[a+1]=Y2;out[a+2]=inv;out[a+3]=src[j+uv]*inv;out[a+4]=src[j+uv+1]*inv;
      if(X2<left)left=X2;if(X2>right)right=X2;if(Y2<top)top=Y2;if(Y2>bottom)bottom=Y2;
    }
    return behind?SOME:right<0||left>w||bottom<0||top>h?NONE:ALL;
  }

  // The colours of a triangle's corners on the screen, into `tone`; true when they are all the same.
  function colour(job,src,stride,at,M,b,ia,ib,ic){
    const {colors,sun,normal,vertices,wide,tone:one}=job,light=sun?255*lightAt(sun,vertices,ia*wide+normal,M,b):255;
    if(colors==='none'&&!one){tone.fill(light);tone[3]=tone[7]=tone[11]=1;return true;}
    if(one){
      for(let n=0,i=ia;n<12;n+=4,i=n===4?ib:ic){tone[n]=one[0]*255;tone[n+1]=one[1]*255;tone[n+2]=one[2]*255;tone[n+3]=colors==='none'?1:src[i*stride+at+3]*M[b+15];}
      return tone[3]===tone[7]&&tone[3]===tone[11];
    }
    const linear=colors!=='srgb',tr=M[b+12],tg=M[b+13],tb=M[b+14],ta=M[b+15];
    for(let n=0,i=ia;n<12;n+=4,i=n===4?ib:ic){
      const j=i*stride+at,red=src[j]*tr,green=src[j+1]*tg,blue=src[j+2]*tb;
      if(linear){tone[n]=encode(red)*light;tone[n+1]=encode(green)*light;tone[n+2]=encode(blue)*light;}
      else{tone[n]=red*light;tone[n+1]=green*light;tone[n+2]=blue*light;}
      tone[n+3]=src[j+3]*ta;
    }
    for(let n=0;n<4;n++)if(tone[n]!==tone[n+4]||tone[n]!==tone[n+8])return false;
    return true;
  }

  // One measured triangle with corners at a, b, c of `scene` and its colours in `tone`.
  function fill(a,b,c,job,even){
    if(job.blend||job.wrap&&!job.pixel)any(a,b,c,job);
    else if(job.pixel)own(a,b,c,job.pixel);else if(even)flat(a,b,c,job);else shaded(a,b,c,job);
  }

  // What is left of a triangle in front of the near plane, one or two triangles of it.
  function cutNear(job,src,stride,uv,M,b,view,corners,even){
    const from=corners.map((i,n)=>{
      const j=i*stride,X=src[j],Y=src[j+1],Z=src[j+2];
      const x=M[b]*X+M[b+3]*Y+M[b+6]*Z+M[b+9]-view.ex,y=M[b+1]*X+M[b+4]*Y+M[b+7]*Z+M[b+10]-view.ey,k=M[b+2]*X+M[b+5]*Y+M[b+8]*Z+M[b+11]-view.ez;
      return [x*view.fx+y*view.fy+k*view.fz,x*view.rx+y*view.ry+k*view.rz,x*view.ux+y*view.uy+k*view.uz,src[j+uv],src[j+uv+1],...tone.subarray(n*4,n*4+4)];
    });
    const kept=[];
    from.forEach((one,n)=>{
      const next=from[(n+1)%3],inside=one[0]>=view.near;
      if(inside)kept.push(one);
      if(inside!==next[0]>=view.near){const t=(view.near-one[0])/(next[0]-one[0]);kept.push(one.map((v,k)=>k?v+(next[k]-v)*t:view.near));}
    });
    if(kept.length<3)return;
    const base=job.count*SPOT;
    kept.forEach(([depth,right,up,u,v],n)=>{
      const inv=1/depth;scene.set([view.W/2+view.focal*right*inv,view.H/2-view.focal*up*inv,inv,u*inv,v*inv],base+n*SPOT);
    });
    for(let n=1;n<kept.length-1;n++){
      [0,n,n+1].forEach((k,i)=>tone.set(kept[k].slice(5),i*4));
      if(bounds(base,base+n*SPOT,base+(n+1)*SPOT,job.side))fill(base,base+n*SPOT,base+(n+1)*SPOT,job,even);
    }
  }

  /**
   * Draws the copies of a mesh (software-view.js `read`). `job` says how: `texture` and its `data`, `cut` (the alpha of a
   * picture's pixel, 0 to 255, below which there is a hole), `wrap`, `blend`, `side`, `colors`, `sun`, `tone` (the one colour of
   * a `tint`, whose picture comes as `outlineOf` it), `pixel`, `level`
   * (the height of the floor `plane` drew: triangles in it are left out), `copy(b)`, which gives the copy at b as a game changed
   * it, and `vertex(b)`, which gives the corners a game
   * made for the copy at b, as x, y, z, u, v, r, g, b, a, and the copy.
   */
  function draw(mesh,job,view){
    const {indices,poses}=mesh,{level,side}=job;
    job.count=mesh.count;job.vertices=mesh.vertices;job.wide=mesh.stride;job.normal=mesh.normal;
    eachCopy(mesh,(b,start,end)=>{
      let src=mesh.vertices,{stride,uv,color:at}=mesh,M=poses;
      if(job.copy){M=job.copy(b);b=0;}else if(job.vertex){({corners:src,copy:M}=job.vertex(b));b=0;stride=9;uv=3;at=5;}
      if((job.fades||job.copy)&&!(M[b+15]>.02))return;
      const seen=place(mesh,src,stride,uv,M,b,view),behind=seen===SOME,inFloor=i=>Math.abs(M[b+1]*src[i*stride]+M[b+4]*src[i*stride+1]+M[b+7]*src[i*stride+2]+M[b+10]-level)<1e-3;
      if(seen===NONE)return;
      for(let i=start;i<end;i+=3){
        const ia=indices[i],ib=indices[i+1],ic=indices[i+2],a=ia*SPOT,p=ib*SPOT,c=ic*SPOT;
        if(level!==undefined&&inFloor(ia)&&inFloor(ib)&&inFloor(ic))continue;
        const hidden=behind?(scene[a+2]<0)+(scene[p+2]<0)+(scene[c+2]<0):0;
        if(hidden===3)continue;
        // Most triangles of a rich mesh are smaller than a pixel: the colours only of those that cover one.
        if(hidden)cutNear(job,src,stride,uv,M,b,view,[ia,ib,ic],colour(job,src,stride,at,M,b,ia,ib,ic));
        else if(bounds(a,p,c,side))fill(a,p,c,job,colour(job,src,stride,at,M,b,ia,ib,ic));
      }
    });
  }

  /** An endless floor at height `level`, filled row by row: `at(x, z)` gives the colour there, 0 for a hole. */
  function plane(level,at,view){
    const high=view.ey-level;
    if(!(high>0))return;
    const {focal,fx,fy,fz,rx,ry,rz,ux,uy,uz}=view,straight=Math.abs(ry)<1e-7;
    for(let line=0,i=0;line<H;line++){
      const up=(H/2-line-.5)/focal,X=fx+ux*up,Y=fy+uy*up,Z=fz+uz*up;
      if(straight){
        const inv=-Y/high;
        if(inv<=0){i+=W;continue;}
        const dx=rx/(focal*inv),dz=rz/(focal*inv);let x=view.ex+X/inv-dx*(W/2-.5),h=view.ez+Z/inv-dz*(W/2-.5);
        for(const end=i+W;i<end;i++,x+=dx,h+=dz){const own=at(x,h);if(own>>>24){pixels[i]=own;z[i]=inv;}}
      }else for(let n=0;n<W;n++,i++){
        const side=(n+.5-W/2)/focal,inv=-(Y+ry*side)/high;
        if(inv>0){const own=at(view.ex+(X+rx*side)/inv,view.ez+(Z+rz*side)/inv);if(own>>>24){pixels[i]=own;z[i]=inv;}}
      }
    }
  }

  /** A picture that faces the camera: its middle on the screen, half its size there, its turn, its cell from the top left. */
  function sprite(x,y,inv,halfWidth,halfHeight,turn,picture,data,[u,v,w,h],[r,g,b,a],blend){
    const c=Math.cos(turn),s=Math.sin(turn);
    [[-1,1,u,v],[1,1,u+w,v],[1,-1,u+w,v+h],[-1,-1,u,v+h]].forEach(([right,up,U,V],n)=>{
      const X=right*halfWidth,Y=up*halfHeight;
      scene.set([x+X*c-Y*s,y-X*s-Y*c,inv,U*inv,(1-V)*inv],n*SPOT);
    });
    for(let n=0;n<12;n+=4){tone[n]=r*255;tone[n+1]=g*255;tone[n+2]=b*255;tone[n+3]=a;}
    const job={texture:picture,data,cut:0,wrap:false,pixel:null,blend,side:0};
    for(const [b,c] of [[1,2],[2,3]])if(bounds(0,b*SPOT,c*SPOT,0))any(0,b*SPOT,c*SPOT,job);
  }
  return {resize,begin,draw,plane,sprite,
    /** Whether nothing solid is in front of a place on the screen. */
    clear(x,y,inv){const i=Math.floor(y)*W+Math.floor(x);return !(x>=0&&x<W&&y>=0&&y<H)||z[i]<=inv*1.002;},
    put(context,x,y){context.putImageData(image,x,y);},
    get pixels(){return pixels;},get triangles(){return triangles;}};
}
const outlines=new WeakMap();
/** The pixels of a picture for a `tint`: white wherever it covers, as much as it covers there. */
export function outlineOf(data){
  let own=outlines.get(data);
  if(!own)outlines.set(data,own=data.map(pixel=>pixel|0xffffff));
  return own;
}
// Which of `count` pixels a place from 0 to 1 is in; the outermost for a place outside.
function row(place,count){const n=(place*count)|0;return n<0?0:n<count?n:count-1;}
function pack(r,g,b){return 0xff000000|(b<255?b:255)<<16|(g<255?g:255)<<8|(r<255?r:255);}
// Over: the picture keeps what the triangle does not cover. Additive: it keeps all of it.
function mix(under,r,g,b,alpha,blend){
  const keep=blend===ADD?1:1-alpha;
  return pack((under&255)*keep+(r<255?r:255)*alpha,((under>>>8)&255)*keep+(g<255?g:255)*alpha,((under>>>16)&255)*keep+(b<255?b:255)*alpha);
}

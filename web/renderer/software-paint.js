// The world on a 2D canvas, for a flat scene: pictures by their corners, triangles as paths, one item over the other in
// the order of the list. A scene with a 3D camera is painted too when its game says so ("draw": "paint").
import {spriteCellRect} from '../shared/webgpu-snapshot.js';
import {eachCopy,spot} from './software-view.js';
import {css} from './software-pictures.js';
import {circle,encode,lightAt,toneOf} from './software-looks.js';

const CLOSE=1e-4;
const near=(a,b)=>Math.abs(a-b)<CLOSE;
const clamp=v=>v<0?0:v>1?1:v;

export function createPainter(pictures){
  const cell={},at=[0,0,0];let c=null,view=null,drawn=0;
  // Corners of the copy being drawn: x and y on the screen, u and v, then r, g, b, a as the screen shows them.
  let corners=new Float64Array(0);
  const CORNER=8;

  /** Whether a picture shown `across` x `down` pixels large has its own pixels enlarged; `linear` ones are always smooth. */
  function smooth(linear,w,h,across,down){
    const wanted=linear||across<w||down<h;
    if(c.imageSmoothingEnabled!==wanted)c.imageSmoothingEnabled=wanted;
  }
  /** Draws a cell of a picture into the square the canvas is set to, in a colour (0 to 1) or, `flat`, only its outline. */
  function cut(picture,x,y,w,h,r,g,b,flat,across,down,linear){
    if(!flat&&r>.985&&g>.985&&b>.985){smooth(linear,w,h,across,down);c.drawImage(picture.image,x,y,w,h,0,0,1,1);return;}
    const one=flat?-1:pictures.plain(picture,x,y,w,h);
    if(one!==-1){
      c.globalAlpha*=(one>>>24)/255;c.fillStyle=css(r*(one&255)/255,g*((one>>>8)&255)/255,b*((one>>>16)&255)/255);c.fillRect(0,0,1,1);return;
    }
    const image=pictures.tint(picture,x,y,w,h,r,g,b,flat,across,down);
    smooth(linear,image.width,image.height,across,down);c.drawImage(image,0,0,image.width,image.height,0,0,1,1);
  }

  function sprite(entity,look,uniforms){
    const s=entity.sprite,round=look.look==='disc'||look.look==='ring',picture=look.look==='hidden'||round?null:pictures.get(s.asset);
    if(!picture&&!round)return;
    const width=(s.size?.x??1)*(entity.scale?.x??1)*view.k,height=(s.size?.y??1)*(entity.scale?.y??1)*view.k,alpha=clamp(s.opacity??1);
    if(Math.abs(width)<.25||Math.abs(height)<.25||!alpha)return;
    const cos=Math.cos(entity.rotation??0),sin=Math.sin(entity.rotation??0),w=s.flip_x===true?-width:width,h=height;
    if(round){
      c.setTransform(cos*w/2,-sin*w/2,sin*h/2,cos*h/2,view.x0+entity.transform.x*view.k,view.y0-entity.transform.y*view.k);
      c.globalCompositeOperation='source-over';circle(c,look,'#fff',alpha);drawn++;return;
    }
    // From the picture's own square, its first row on top, to where it stands.
    c.setTransform(cos*w,-sin*w,sin*h,cos*h,view.x0+entity.transform.x*view.k-(cos*w+sin*h)/2,view.y0-entity.transform.y*view.k-(cos*h-sin*w)/2);
    c.globalAlpha=alpha;c.globalCompositeOperation='source-over';
    spriteCellRect(s,cell);
    const flat=look.look==='tint',[r,g,b]=flat?toneOf(look,uniforms):[1,1,1];
    cut(picture,cell.u*picture.width,cell.v*picture.height,cell.du*picture.width,cell.dv*picture.height,r,g,b,flat,Math.abs(width),Math.abs(height),false);
    drawn++;
  }

  // Puts the corners of one copy on the screen; false when one of them is behind the camera.
  function place(job,src,stride,uv,color,M,b){
    const {mesh,colors,sun}=job,{count,vertices,normal,billboard}=mesh,read=colors==='srgb'?v=>v:encode;
    if(corners.length<count*CORNER)corners=new Float64Array(count*CORNER);
    for(let i=0,j=0,k=0;i<count;i++,j+=stride,k+=CORNER){
      const x=src[j],y=src[j+1],z=src[j+2],light=sun?lightAt(sun,vertices,i*mesh.stride+normal,M,b):1;
      spot(view,M[b]*x+M[b+3]*y+M[b+6]*z+M[b+9],M[b+1]*x+M[b+4]*y+M[b+7]*z+M[b+10],M[b+2]*x+M[b+5]*y+M[b+8]*z+M[b+11],at);
      if(!at[2])return false;
      corners[k]=at[0]+(billboard?src[j+3]:0);corners[k+1]=at[1]+(billboard?src[j+4]:0);corners[k+2]=src[j+uv];corners[k+3]=src[j+uv+1];
      const own=colors==='none';
      for(let n=0;n<3;n++)corners[k+4+n]=job.tone?job.tone[n]:(own?1:read(src[j+color+n]*M[b+12+n]))*light;
      corners[k+7]=own?1:clamp(src[j+color+3]*M[b+15]);
    }
    return true;
  }

  /**
   * Draws the copies of a mesh. `job` is as for the raster (software-raster.js `draw`), with the mesh in it; `tone` is the
   * one colour of a `tint`.
   */
  function mesh(job){
    const {indices,poses}=job.mesh;
    c.globalCompositeOperation=job.additive?'lighter':'source-over';
    eachCopy(job.mesh,(b,start,end)=>{
      let src=job.mesh.vertices,{stride,uv,color}=job.mesh,M=poses;
      if(job.copy){M=job.copy(b);b=0;if(!(M[15]>.02))return;}else if(job.vertex){({corners:src,copy:M}=job.vertex(b));b=0;stride=9;uv=3;color=5;}
      if(!place(job,src,stride,uv,color,M,b))return;
      if(!job.texture){areas(indices,start,end);return;}
      for(let i=start;i<end;){
        if(i+6<=end&&square(job,indices,i))i+=6;
        else{piece(job,[indices[i],indices[i+1],indices[i+2]]);i+=3;}
      }
    });
  }

  const sameColour=(a,b)=>corners[a+4]===corners[b+4]&&corners[a+5]===corners[b+5]&&corners[a+6]===corners[b+6]&&corners[a+7]===corners[b+7];
  // Triangles without a picture: neighbours of one colour in one path, so that no line shows between them.
  function areas(indices,start,end){
    c.setTransform(1,0,0,1,0,0);
    let open=null;
    const fill=()=>{if(open!==null){c.fillStyle=css(corners[open+4],corners[open+5],corners[open+6]);c.globalAlpha=corners[open+7];c.fill();}};
    for(let i=start;i<end;i+=3){
      const a=indices[i]*CORNER,b=indices[i+1]*CORNER,d=indices[i+2]*CORNER;
      if(open===null||!sameColour(a,open)){fill();c.beginPath();open=a;}
      c.moveTo(corners[a],corners[a+1]);c.lineTo(corners[b],corners[b+1]);c.lineTo(corners[d],corners[d+1]);c.closePath();
      drawn++;
    }
    fill();
  }

  // Two triangles that make a parallelogram with an upright cell of the picture on it: one picture. False when they do not.
  function square(job,indices,i){
    const a=indices[i],b=indices[i+1],d=indices[i+2],e=indices[i+3],f=indices[i+4],g=indices[i+5];
    // The corner only the first one has, then the two they share, then the corner only the second one has.
    const r=a!==e&&a!==f&&a!==g?a:b!==e&&b!==f&&b!==g?b:d,p=r===a?b:a,q=r===d?b:d,s=e!==p&&e!==q?e:f!==p&&f!==q?f:g;
    const R=r*CORNER,P=p*CORNER,Q=q*CORNER,S=s*CORNER,o=corners;
    if((e===p||e===q)+(f===p||f===q)+(g===p||g===q)!==2)return false;
    if(Math.abs(o[R]+o[S]-o[P]-o[Q])>job.bend||Math.abs(o[R+1]+o[S+1]-o[P+1]-o[Q+1])>job.bend)return false;
    if(!near(o[R+2]+o[S+2],o[P+2]+o[Q+2])||!near(o[R+3]+o[S+3],o[P+3]+o[Q+3]))return false;
    // Along the picture's rows, and down its columns.
    const across=near(o[P+3],o[R+3])&&near(o[Q+2],o[R+2])?P:near(o[Q+3],o[R+3])&&near(o[P+2],o[R+2])?Q:-1;
    if(across<0)return false;
    let x=o[R],y=o[R+1];const down=across===P?Q:P;
    let ax=o[across]-x,ay=o[across+1]-y,bx=o[down]-x,by=o[down+1]-y,u=o[R+2],v=o[R+3],w=o[across+2]-u,h=o[down+3]-v;
    if(!w||!h||job.wrap&&(Math.min(u,u+w)<-CLOSE||Math.max(u,u+w)>1+CLOSE||Math.min(v,v+h)<-CLOSE||Math.max(v,v+h)>1+CLOSE))return false;
    // The square starts where the cell's first pixel is: left, and on top, which is where v is highest.
    if(w<0){x+=ax;y+=ay;ax=-ax;ay=-ay;u+=w;w=-w;}
    if(h>0){x+=bx;y+=by;bx=-bx;by=-by;v+=h;}else h=-h;
    const alpha=o[R+7];
    if(alpha>0&&ax*by!==ay*bx){
      c.setTransform(ax,ay,bx,by,x,y);c.globalAlpha=alpha;
      const {width,height}=job.texture;
      cut(job.texture,u*width,(1-v)*height,w*width,h*height,o[R+4],o[R+5],o[R+6],Boolean(job.tone),Math.hypot(ax,ay),Math.hypot(bx,by),job.linear);
      drawn++;
    }
    return true;
  }

  // One triangle with a piece of a picture that stands askew on it: the picture as a pattern, set so that its corners meet.
  function piece(job,[a,b,d]){
    const {texture}=job,o=corners,A=a*CORNER,B=b*CORNER,D=d*CORNER,alpha=o[A+7];
    if(!(alpha>0))return;
    const [ax,ay,bx,by,dx,dy]=[A,B,D].flatMap(k=>[o[k+2]*texture.width,(1-o[k+3])*texture.height]),det=(bx-ax)*(dy-ay)-(dx-ax)*(by-ay);
    c.globalAlpha=alpha;c.beginPath();drawn++;
    if(Math.abs(det)<1e-6){
      // All of it is one spot of the picture.
      const data=pictures.pixels(texture),src=data[Math.min(texture.height-1,Math.max(0,Math.floor(ay)))*texture.width+Math.min(texture.width-1,Math.max(0,Math.floor(ax)))];
      c.setTransform(1,0,0,1,0,0);c.globalAlpha=alpha*(src>>>24)/255;
      c.fillStyle=css(o[A+4]*(src&255)/255,o[A+5]*((src>>>8)&255)/255,o[A+6]*((src>>>16)&255)/255);
      c.moveTo(o[A],o[A+1]);c.lineTo(o[B],o[B+1]);c.lineTo(o[D],o[D+1]);c.fill();return;
    }
    const solve=n=>{const p=o[B+n]-o[A+n],q=o[D+n]-o[A+n],across=(p*(dy-ay)-q*(by-ay))/det,down=(q*(bx-ax)-p*(dx-ax))/det;return [across,down,o[A+n]-across*ax-down*ay];};
    const [xx,yx,x]=solve(0),[xy,yy,y]=solve(1);
    c.setTransform(xx,xy,yx,yy,x,y);c.imageSmoothingEnabled=job.linear;
    c.fillStyle=pattern(texture,o[A+4],o[A+5],o[A+6],Boolean(job.tone));
    c.moveTo(ax,ay);c.lineTo(bx,by);c.lineTo(dx,dy);c.fill();
  }
  function pattern(texture,r,g,b,flat){
    if(!flat&&r>.985&&g>.985&&b>.985)return texture.patterns??=c.createPattern(texture.image,'repeat');
    return c.createPattern(pictures.tint(texture,0,0,texture.width,texture.height,r,g,b,flat,texture.width,texture.height),'repeat');
  }
  return {sprite,mesh,cut,
    begin(context,camera){c=context;view=camera;drawn=0;},
    get drawn(){return drawn;}};
}

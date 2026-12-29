// Timed effects (api.fx). The engine compiles the scene's fx_kinds into one table of float4 texels and keeps a row of
// numbers per live piece (crates/unone-engine/src/fx). Both cross as bytes that change only when the game emits, moves
// or ends a piece; every frame adds just the clocks. The vertex stage below reads the table the way the engine's CPU
// evaluator does (fx/eval.rs), so a piece moves on the GPU from its age with no work per frame here.
// One mesh per part, drawing every live piece of its kind as an instance.
import {blendState,applyMeshShaderValues,fragmentSource} from './shader-materials.js';
import {cloneTexture} from './texture-cache-policy.js';
import {placesOf} from '../shared/picture-list.mjs';

const FORMAT='fx-rows-v1',LAYOUT=2,WIDTH=1024,ROW_TEXELS=13,RECORD=64,PART_HEADER=6,POINTS=7,P_FIRST=27,SLOTS=P_FIRST+3*POINTS,MAX_CLOCKS=16,MAX_PARTS=8;
const invalid=message=>{throw Error(`FX_TRANSPORT_INVALID: ${message}`);};

const COMMON=`precision highp float;
precision highp int;
uniform highp sampler2D fxTable;
uniform highp sampler2D fxRows;
uniform int fxWidth;
vec4 fxFetch(highp sampler2D t,int i){return texelFetch(t,ivec2(i-(i/fxWidth)*fxWidth,i/fxWidth),0);}
`;
const PARAM=`float fxParamOf(int row,int i){vec4 t=fxFetch(fxRows,row*${ROW_TEXELS}+5+i/4);int c=i-(i/4)*4;return c==0?t.x:c==1?t.y:c==2?t.z:t.w;}
`;

// The vertex stage: fx/eval.rs in GLSL. Slot and point numbers are those of fx/layout.rs. A part's shape, path and
// flags are compile-time defines (FX_SHAPE, FX_PATH, ...), so each program holds only its own code. A driver that
// inlines every call (Direct3D) copies fxEval at each place it is called, so main calls it at one place: in a loop over
// the probes a part needs (a branch's root, a span's ends and stations, a trail's past points, the vertex's own place).
// At a dozen places a jagged branch took Direct3D nine seconds to compile; at one it takes a few hundred milliseconds.
// fxZero is 0: a bound the compiler cannot know keeps the loop from being unrolled into a copy per probe.
export const FX_VERTEX=`${COMMON}uniform highp sampler2D fxRecords;
uniform vec2 fxClocks[${MAX_CLOCKS}];
uniform bool fxUpZ;
uniform int fxPart;
uniform int fxSlots;
uniform int fxZero;
uniform float fxDepthBias;
attribute float fxSlot;
varying vec2 unone_uv;
varying vec4 unone_color;
varying vec2 fx_shape_uv;
varying float fx_age;
varying float fx_end;
varying float fx_u;
flat varying float fx_seed;
flat varying float fx_index;
flat varying float fx_slot;
${PARAM}
// The part whose table the functions read, its random part, instance and count: the part drawn, or a branch's parent
// while its frame is found.
int gRow;uint gSeed;uint gIndex;int gPart;uint gRand;float gCount;
vec3 gWorldUp;
vec3 gCamRight;vec3 gCamUp;vec3 gCamPos;
float C[${SLOTS}];
struct FxFrame{vec3 o;vec3 f;vec3 l;vec3 u;};
float fxParam(int i){return fxParamOf(gRow,i);}
uint fxMix(uint x){x^=x>>16u;x*=0x7feb352du;x^=x>>15u;x*=0x846ca68bu;return x^(x>>16u);}
float fxRandom(uint salt,uint bucket){
 uint x=fxMix(gSeed^fxMix(gRand*0x9e3779b9u+gIndex)^fxMix(salt+bucket*0x85ebca6bu));
 return float(x>>8u)/16777216.0;
}
float fxEase(int k,float t){
 t=clamp(t,0.0,1.0);
 if(k==1)return t*t*(3.0-2.0*t);
 if(k==2)return t*t*t;
 if(k==3){float s=1.0-t;return 1.0-s*s*s;}
 if(k==4){float v=t-1.0;return 1.0+2.70158*v*v*v+1.70158*v*v;}
 if(k==5)return max(sin(3.141592653589793*t),0.0);
 if(k==6)return t>=1.0?1.0:0.0;
 return t;
}
float fxValue(vec4 t){
 float v=t.y;
 if(t.x==1.0)v=fxParam(int(t.y));
 else if(t.x==2.0)v=t.y+(t.z-t.y)*fxRandom(uint(t.w),0u);
 else if(t.x==3.0)v=t.y+(t.z-t.y)*float(gIndex)/max(gCount,1.0);
 return v;
}
float fxAlong(int first,int n,float u){
 vec4 p=fxFetch(fxTable,first);
 if(u<=p.x)return p.y;
 for(int k=1;k<n;k++){
  vec4 q=fxFetch(fxTable,first+k);
  if(u<=q.x){float s=q.x-p.x;float t=s>0.0?(u-p.x)/s:1.0;return p.y+(q.y-p.y)*t;}
  p=q;
 }
 return p.y;
}
float fxChannel(int slot,float age,float u,int station){
 vec4 entry=fxFetch(fxTable,gPart+${PART_HEADER + POINTS}+slot);
 if(entry.x<0.0)return entry.y;
 int block=int(entry.x);vec4 h=fxFetch(fxTable,block);int mods=int(h.w);int at=block+1;
 vec4 wave=vec4(0.0);if((mods&1)!=0){wave=fxFetch(fxTable,at);at++;}
 vec4 jitter=vec4(0.0);if((mods&2)!=0){jitter=fxFetch(fxTable,at);at++;}
 int overFirst=0,overN=0;if((mods&4)!=0){overN=int(fxFetch(fxTable,at).x);overFirst=at+1;at+=1+overN;}
 // A constant or rate is one value; keys are (time, ease) and value pairs. fxValue is read at one place.
 bool keyed=h.x==1.0;int count=keyed?max(int(h.y),1):1;
 float a=keyed&&h.z>0.0?mod(age,h.z):age;
 float v=0.0,pa=0.0,pv=0.0;
 for(int k=0;k<count;k++){
  vec4 key=keyed?fxFetch(fxTable,at+2*k):vec4(0.0);float value=fxValue(fxFetch(fxTable,keyed?at+2*k+1:at));
  if(k>0&&a<=key.x){float s=key.x-pa;float t=s>0.0?(a-pa)/s:1.0;v=pv+(value-pv)*fxEase(int(key.y),t);break;}
  v=value;pa=key.x;pv=value;
 }
 if(h.x==2.0)v*=age;
 if((mods&1)!=0)v+=wave.x*sin(6.283185307179586*age/wave.y+wave.z);
 if((mods&2)!=0){float bucket=max(floor(age/jitter.y),0.0);uint salt=uint(jitter.z)+((mods&8)!=0?65536u*uint(station+1):0u);
  v+=jitter.x*(2.0*fxRandom(salt,uint(bucket))-1.0);}
 if(overN>0)v*=fxAlong(overFirst,overN,u);
 return v;
}
// Every channel at one age, at a station of a ribbon or ring (per-station jitter). Shape channels, bend and lift
// read u (a ribbon's over_length); length, path and point channels read 0, as the CPU's sample does.
void fxEval(float age,float u,int station){
 for(int s=0;s<fxSlots;s++)C[s]=fxChannel(s,age,s<16||s==17||s==24?u:0.0,station);
}
FxFrame fxFrameAt(vec3 o,float facing){
 float s=sin(facing),c=cos(facing);FxFrame f;f.o=o;
 if(fxUpZ){f.f=vec3(c,s,0.0);f.l=vec3(-s,c,0.0);f.u=vec3(0.0,0.0,1.0);}
 else{f.f=vec3(c,0.0,-s);f.l=vec3(-s,0.0,-c);f.u=vec3(0.0,1.0,0.0);}
 return f;
}
vec3 fxDir(FxFrame f,vec3 v){return f.f*v.x+f.l*v.y+f.u*v.z;}
vec3 fxPointRaw(int point,out float mode){
 vec4 m=fxFetch(fxTable,gPart+${PART_HEADER}+point);mode=m.x;int s=${P_FIRST}+point*3;
 if(m.x==1.0)return vec3(C[s],C[s+1],C[s+2]);
 if(m.x==2.0)return vec3(C[s+1]*cos(C[s]),C[s+1]*sin(C[s]),C[s+2]);
 if(m.x==3.0){int at=int(m.y);return vec3(fxParam(at),fxParam(at+1),fxParam(at+2));}
 return vec3(0.0);
}
vec3 fxPoint(int point,FxFrame f){float mode;vec3 raw=fxPointRaw(point,mode);return mode==3.0?raw:f.o+fxDir(f,raw);}
vec3 fxVector(int point,FxFrame f){float mode;vec3 raw=fxPointRaw(point,mode);return mode==3.0?raw:fxDir(f,raw);}
float fxProgress(float age){float arrive=C[18];return arrive>0.0?clamp(age/arrive,0.0,1.0):1.0;}
// Where the part's point is at age; C must hold the channels at that age.
vec3 fxPath(float age,FxFrame f){
 vec3 start=fxPoint(0,f);
#if FX_PATH==1
 vec3 to=fxPoint(1,f);return start+(to-start)*fxEase(FX_EASE,fxProgress(age));
#elif FX_PATH==2
 vec3 to=fxPoint(1,f);float k=fxProgress(age);return start+(to-start)*k+f.u*(C[19]*4.0*k*(1.0-k));
#elif FX_PATH==3
 vec3 c1=fxPoint(2,f),c2=fxPoint(3,f),to=fxPoint(1,f);
 float t=fxEase(FX_EASE,fxProgress(age)),s=1.0-t;
 return start*(s*s*s)+c1*(3.0*s*s*t)+c2*(3.0*s*t*t)+to*(t*t*t);
#elif FX_PATH==4
 vec3 center=fxFetch(fxTable,gPart+${PART_HEADER}+4).x==4.0?start:fxPoint(4,f);
 return center+fxDir(f,vec3(C[20]*cos(C[21]),C[20]*sin(C[21]),0.0));
#elif FX_PATH==5
 vec3 velocity=fxVector(5,f);float g=C[22],drag=C[23];
 float moved=age,fallen=0.5*g*age*age;
 if(drag>1e-6){float decay=1.0-exp(-drag*age);moved=decay/drag;fallen=g*(age/drag-decay/(drag*drag));}
 return start+velocity*moved-f.u*fallen;
#else
 return start;
#endif
}
#if FX_SHAPE==3&&!FX_SPAN
vec3 fxRecordPoint(int record,int n,float a,float age,vec3 now){
 int base=record*${RECORD};vec4 p=fxFetch(fxRecords,base);
 if(a<=p.x)return p.yzw;
 for(int j=1;j<n;j++){
  vec4 e=fxFetch(fxRecords,base+j);
  if(a<=e.x){float s=e.x-p.x;float t=s>0.0?(a-p.x)/s:1.0;return mix(p.yzw,e.yzw,t);}
  p=e;
 }
 float s=age-p.x;return mix(p.yzw,now,s>0.0?clamp((a-p.x)/s,0.0,1.0):1.0);
}
#endif
#if (FX_SHAPE==3&&FX_SPAN)||FX_BRANCH
// fx/eval.rs: segments, place, jag_axes, kink. They read gPart's table and draw gPart's randoms.
int fxSegments(vec3 a,vec3 b){
 vec4 h0=fxFetch(fxTable,gPart),h3=fxFetch(fxTable,gPart+3);int most=max(int(h0.z+0.5)-1,1);
 if(h3.w<=0.0)return most;
 int least=clamp(int(fxFetch(fxTable,gPart+4).x+0.5),1,most);
 return clamp(int(ceil(length(b-a)/h3.w)),least,most);
}
uint fxBucket(float age){return uint(floor(max(age,0.0)/fxFetch(fxTable,gPart+1).z));}
bool fxJagged(){return (int(fxFetch(fxTable,gPart).w+0.5)&32)!=0;}
float fxPlace(int k,int n,float age){
 if(k<=0)return 0.0;
 if(k>=n)return 1.0;
 float slide=fxJagged()?fxFetch(fxTable,gPart+4).w:0.0;
 return (float(k)+(fxRandom(16512u+uint(k),fxBucket(age))-0.5)*slide)/float(n);
}
void fxJagAxes(vec3 d,FxFrame f,out vec3 s,out vec3 l){
 vec3 across=cross(gWorldUp,d)+f.l*(0.05*length(d));
 s=length(across)>1e-6?normalize(across):f.l;
 vec3 c=cross(d,s);l=length(c)>1e-6?normalize(c):gWorldUp;
}
// Station k of n of a line, C holding the channels at the station (fx/eval.rs): with kinked, a jag's kink at t, swung to
// alternate sides and lifted, each by a share drawn per kink; otherwise the place t of the way from a to b, bent by a
// random offset drawn again every bend_every seconds, with the ends held still.
vec3 fxLineStation(bool kinked,int k,int n,float t,float age,vec3 a,vec3 b,FxFrame f){
 if(kinked){
  if(k<=0)return a;
  if(k>=n)return b;
  vec3 d=b-a,s,l;fxJagAxes(d,f,s,l);
  uint bucket=fxBucket(age);vec4 h4=fxFetch(fxTable,gPart+4),h5=fxFetch(fxTable,gPart+5);
  float swell=pow(max(sin(3.141592653589793*t),0.0),h5.z);
  float swing=C[17]*swell*(h4.y+(h4.z-h4.y)*fxRandom(16384u+uint(k),bucket));
  float lift=C[24]*swell*(h5.x+(h5.y-h5.x)*fxRandom(16448u+uint(k),bucket));
  vec3 p=a+d*t+s*((k-(k/2)*2)==1?swing:-swing)+l*lift;
  float h=dot(p,gWorldUp);if(h<h5.w)p+=gWorldUp*(h5.w-h);
  return p;
 }
 vec3 p=mix(a,b,t);
 float bend=C[17];
 if(bend!=0.0){
  vec3 d=b-a;vec3 side=cross(d,gCamPos-p);side=length(side)>1e-6?normalize(side):gCamRight;
  vec3 up=cross(side,d);up=length(up)>1e-6?normalize(up):gCamUp;
  float bucket=floor(max(age,0.0)/fxFetch(fxTable,gPart+1).z);
  float r1=fxRandom(uint(16384+k),uint(bucket)),r2=fxRandom(uint(16448+k),uint(bucket));
  p+=(side*(2.0*r1-1.0)+up*(2.0*r2-1.0))*bend*sin(3.141592653589793*t);
 }
 return p;
}
#endif
vec2 fxTurn(vec2 v,float a){float s=sin(a),c=cos(a);return vec2(c*v.x-s*v.y,s*v.x+c*v.y);}
bool fxDeath(float life,float finished,float fadeOut,out vec2 d){
 if(life>=0.0&&finished>=0.0&&finished<life-fadeOut){d=vec2(finished,min(finished+fadeOut,life));return true;}
 if(life>=0.0){d=vec2(max(life-fadeOut,0.0),life);return true;}
 if(finished>=0.0){d=vec2(finished,finished+fadeOut);return true;}
 return false;
}
float fxSmooth(float t){t=clamp(t,0.0,1.0);return t*t*(3.0-2.0*t);}
void main(){
 gRow=int(fxSlot+0.5);gIndex=uint(position.x+0.5);gPart=fxPart;
 gWorldUp=fxUpZ?vec3(0.0,0.0,1.0):vec3(0.0,1.0,0.0);
 vec4 r0=fxFetch(fxRows,gRow*${ROW_TEXELS}),r1=fxFetch(fxRows,gRow*${ROW_TEXELS}+1),r4=fxFetch(fxRows,gRow*${ROW_TEXELS}+4);
#if FX_WORLD
 vec4 origin=fxFetch(fxRows,gRow*${ROW_TEXELS}+3);
#else
 vec4 origin=fxFetch(fxRows,gRow*${ROW_TEXELS}+2);
#endif
 gSeed=uint(r0.w+0.5);
 mat3 view=mat3(modelViewMatrix);
 gCamRight=normalize(vec3(view[0][0],view[1][0],view[2][0]));gCamUp=normalize(vec3(view[0][1],view[1][1],view[2][1]));
 gCamPos=-(transpose(view)*modelViewMatrix[3].xyz);
 vec4 h0=fxFetch(fxTable,gPart),h1=fxFetch(fxTable,gPart+1);gRand=uint(fxFetch(fxTable,gPart+3).x+0.5);gCount=h0.y;
 vec2 clock=fxClocks[int(r4.x+0.5)];
 float age=(clock.x-r0.x)+(clock.y-r0.y);
 vec2 death;bool dies=fxDeath(r0.z,r1.x,r1.w,death);
 float born=r1.z>0.0?fxSmooth(age/r1.z):1.0,dying=1.0;
 if(dies){if(age>=death.y)dying=0.0;else if(death.y>death.x)dying=1.0-fxSmooth((age-death.x)/(death.y-death.x));else if(age>=death.x)dying=0.0;}
 float fade=age<0.0?0.0:born*dying;
 fx_age=age;fx_end=dies?death.y:-1.0;fx_seed=r0.w;fx_index=position.x;fx_slot=fxSlot;fx_u=0.0;
 unone_uv=vec2(0.0);fx_shape_uv=vec2(0.0);unone_color=vec4(0.0);
 // Ended since the last tick: nothing to draw.
 if(fade<=0.0){gl_Position=vec4(2.0,2.0,2.0,1.0);return;}
 FxFrame f=fxFrameAt(origin.xyz,origin.w);
 vec3 p;vec2 uv;float u=0.0;
 // The probes, in order: a branch's three (its own place along the parent, the parent's ends, the root kink), then the
 // shape's. Each sets the age, place u and station to read the channels at, fxEval reads them, and the probe takes
 // what it needs; the last probe is the vertex's own, so C holds its channels after the loop.
#if FX_BRANCH
#define FX_FB 3
 float bAt=0.0;int bN=1,bK=0;bool bHidden=false;vec3 bD=vec3(0.0),bS=vec3(0.0),bL=vec3(0.0);
 int ownPart=gPart;uint ownRand=gRand,ownIndex=gIndex;float ownCount=gCount;
#else
#define FX_FB 0
#endif
#if FX_SHAPE==0
#if FX_ALIGN
#define FX_FS 3
 vec3 ends[2];
#else
#define FX_FS 1
#endif
#elif FX_SHAPE==1||FX_SHAPE==2
#define FX_FS 1
 float segments=h0.z,k=position.y/segments;u=k;
#else
 float stations=h0.z;int station=int(position.y+0.5);float step=1.0/(stations-1.0);u=float(station)*step;
 vec3 S[3];int at=station;
#if FX_SPAN
 // n segments from the current ends; stations past n are station n. Stations past the reveal sit on the front, which
 // lies on the whole line (fx/eval.rs stations).
#define FX_FS 7
 int n=1,shown=0;float front=1.0,tipL=0.0,tipR=0.0;bool needTip=false;vec3 tip=vec3(0.0),tipA=vec3(0.0);
#else
#define FX_FS 5
 float len=0.0;int record=int(r4.z);
#if FX_WORLD
 int rn=0;
#else
 int rn=int(r4.w);
#endif
#endif
#endif
 vec3 c=vec3(0.0);
#if FX_FB+FX_FS==1
 for(int q=0;q<1;q++){
#else
 for(int q=0;q<FX_FB+FX_FS+fxZero;q++){
#endif
  int sp=q-FX_FB;float ea=age,eu=0.0;int es=0;FxFrame pf=f;
  bool line=false,kinked=false;int lk=0,ln=1;float lt=0.0;
#if FX_BRANCH
  // A branch is measured from its parent's station (fx/eval.rs branch_frame), and waits for the parent's reveal.
  if(q==1){vec4 h3=fxFetch(fxTable,gPart+3);int parent=int(h3.y+0.5);uint count=uint(max(h3.z,1.0)+0.5);
   gPart=parent;gRand=uint(fxFetch(fxTable,parent+3).x+0.5);gIndex=ownIndex-(ownIndex/count)*count;gCount=float(count);}
  if(q==2){line=true;kinked=true;lk=bK;ln=bN;lt=fxPlace(bK,bN,age);eu=lt;es=bK;}
#endif
#if FX_SHAPE==0
#if FX_ALIGN
  if(sp==0||sp==1)ea=sp==0?age+0.008:max(age-0.008,0.0);
#endif
#elif FX_SHAPE==1||FX_SHAPE==2
  // A ring's last point draws what its first does, so a full ring closes.
  if(sp==0){eu=k;es=int(position.y+0.5)-int(position.y+0.5)/int(segments)*int(segments);}
#elif FX_SPAN
  if(sp==1||sp==2){if(!needTip)continue;line=true;lk=shown+sp-1;}
  if(sp>=3&&sp<=5){int s=clamp(at+sp-4,0,n);if(s>shown){S[sp-3]=tip;continue;}line=true;lk=s;}
  if(sp>0&&sp<6){ln=n;
#if FX_JAG
   kinked=true;lt=fxPlace(lk,n,age);
#else
   lt=float(lk)/float(n);
#endif
   eu=lt;es=lk;}
  if(sp==6){eu=u;es=at;}
#else
  if(sp>=1&&sp<=3){float uk=clamp(u+float(sp-2)*step,0.0,1.0);ea=max(age-uk*len,0.0);if(rn>0)pf.o=fxRecordPoint(record,rn,ea,age,f.o);}
  if(sp==4){eu=u;es=at;}
#endif
  fxEval(ea,eu,es);
  vec3 pa=fxPath(ea,pf);
#if (FX_SHAPE==3&&FX_SPAN)||FX_BRANCH
  vec3 pb=fxPoint(6,pf);
  vec3 got=line?fxLineStation(kinked,lk,ln,lt,ea,pa,pb,pf):pa;
#endif
#if FX_BRANCH
  if(q==0)bAt=clamp(C[26],0.0,1.0);
  if(q==1){bN=fxSegments(pa,pb);bK=int(floor(bAt*float(bN)+0.5));bHidden=fxPlace(bK,bN,age)>clamp(C[25],0.0,1.0)+1e-6;
   bD=pb-pa;fxJagAxes(bD,f,bS,bL);}
  if(q==2){gPart=ownPart;gRand=ownRand;gIndex=ownIndex;gCount=ownCount;
   if(bHidden){gl_Position=vec4(2.0,2.0,2.0,1.0);return;}
   FxFrame g;g.o=got;g.f=length(bD)>1e-6?normalize(bD):f.f;g.l=(bK>0&&bK<bN&&(bK-(bK/2)*2)==0)?-bS:bS;g.u=bL;f=g;}
#endif
#if FX_SHAPE==0
#if FX_ALIGN
  if(sp==0||sp==1)ends[sp]=pa;
#endif
  if(sp==FX_FS-1)c=pa;
#elif FX_SHAPE==1||FX_SHAPE==2
  if(sp==0)c=pa;
#elif FX_SPAN
  if(sp==0){n=fxSegments(pa,pb);front=clamp(C[25],0.0,1.0);
   for(int s=1;s<=n;s++){if(fxPlace(s,n,age)>front)break;shown=s;}
   at=min(station,n);step=1.0/float(n);tip=pb;
   needTip=shown<n&&at+1>shown;if(needTip){tipL=fxPlace(shown,n,age);tipR=fxPlace(shown+1,n,age);}
   u=at<=shown?fxPlace(at,n,age):front;}
  if(sp==1)tipA=got;
  if(sp==2)tip=mix(tipA,got,tipR>tipL?(front-tipL)/(tipR-tipL):0.0);
  if(sp>=3&&sp<=5)S[sp-3]=got;
#else
  if(sp==0)len=C[16];
  if(sp>=1&&sp<=3)S[sp-1]=pa;
#endif
 }
#if FX_SHAPE==0
#if FX_ALIGN
 vec3 tangent=ends[0]-ends[1];
#endif
 float w=C[7],h=C[8],spin=C[9],tilt=C[10],roll=C[11];
#if FX_ANCHOR_BOTTOM
 vec2 corner=vec2((position.y-0.5)*w,position.z*h);
#else
 vec2 corner=vec2((position.y-0.5)*w,(position.z-0.5)*h);
#endif
#if FX_PLANE==2
#if FX_ALIGN
 if(length(tangent)>1e-6)roll+=atan(dot(tangent,gCamUp),dot(tangent,gCamRight))-1.5707963267948966;
#endif
 corner=fxTurn(corner,roll);p=c+gCamRight*corner.x+gCamUp*corner.y;
#else
 vec3 F=f.f,L=f.l;
#if FX_ALIGN
 vec3 t=tangent-f.u*dot(tangent,f.u);if(length(t)>1e-6){F=normalize(t);L=cross(f.u,F);}
#endif
 float cs=cos(spin),sn=sin(spin);vec3 F2=F*cs+L*sn,L2=L*cs-F*sn;
 corner=fxTurn(corner,roll);
 // Ground: width across, height ahead, as seen from above; upright: width across, height up, as seen from in front.
#if FX_PLANE==0
 p=c-L2*corner.x+(F2*cos(tilt)+f.u*sin(tilt))*corner.y;
#else
 p=c+L2*corner.x+(f.u*cos(tilt)+F2*sin(tilt))*corner.y;
#endif
#endif
 uv=position.yz;
#elif FX_SHAPE==1||FX_SHAPE==2
 float r=C[12],start=C[13],sweep=C[14];
#if FX_SWEEP_MIDDLE
 float th=start-sweep*0.5+sweep*k;
#else
 float th=start+sweep*k;
#endif
#if FX_PLANE==0
 vec3 a=f.f,b=f.l;
#elif FX_PLANE==1
 vec3 a=f.u,b=f.l;
#else
 vec3 a=gCamUp,b=-gCamRight;
#endif
 vec3 dir=a*cos(th)+b*sin(th);
#if FX_SHAPE==1
 float rr=r+C[15]*sin(h1.y*th)+(position.z-0.5)*C[7];
 p=c+dir*rr;uv=h1.w>0.0?vec2(k*sweep*r/h1.w,position.z):vec2(k,position.z);
#else
 p=c+dir*r*position.z;uv=vec2(0.5)+0.5*vec2(cos(th),sin(th))*position.z;
#endif
#else
#if FX_PLANE==0
 vec3 side=cross(gWorldUp,S[2]-S[0]);side=length(side)>1e-6?normalize(side):gCamRight;
#else
 vec3 side=cross(S[0]-S[2],gCamPos-S[1]);side=length(side)>1e-6?normalize(side):gCamRight;
#endif
 p=S[1]+side*(position.z-0.5)*C[7];
 uv=vec2(h1.w>0.0?u*length(S[2]-S[0])/max(2.0*step,1e-6)/h1.w:u,position.z);
#endif
 fx_shape_uv=uv;fx_u=u;
#if FX_SHEET
 {vec4 h2=fxFetch(fxTable,gPart+2);float cells=h2.z*h2.w,cell=mod(floor(C[6]),cells);
 uv=(vec2(mod(cell,h2.z),h2.w-1.0-floor(cell/h2.z))+uv)/h2.zw;}
#endif
 uv+=vec2(C[4],C[5]);
 unone_uv=uv;
 unone_color=vec4(C[1],C[2],C[3],C[0]*fade);
 if(fxDepthBias!=0.0)p+=normalize(gCamPos-p)*fxDepthBias;
 vec3 transformed=p;
#include <project_vertex>
}`;

const VARYINGS=`varying vec2 unone_uv;
varying vec4 unone_color;
varying vec2 fx_shape_uv;
varying float fx_age;
varying float fx_end;
varying float fx_u;
flat varying float fx_seed;
flat varying float fx_index;
flat varying float fx_slot;
uniform sampler2D unone_texture;
uniform float unone_alpha_cutoff;
uniform float unone_time;
uniform float unone_frame;
`;
const FINISH=`if(unoneColor.a<unone_alpha_cutoff)discard;
 gl_FragColor=unoneColor;
#include <tonemapping_fragment>
#include <colorspace_fragment>
}`;
// Without a texture or shader a part is a soft glow of its shape: brightest at a quad's or disc's centre and along a
// ring's or ribbon's middle line, falling linearly to nothing at its edge.
const DEFAULT_FRAGMENT=`${COMMON}${VARYINGS}uniform bool fxTextured;
uniform int fxShape;
float fxSoft(){
 if(fxTextured)return 1.0;
 if(fxShape==0||fxShape==2)return clamp(1.0-length((fx_shape_uv-0.5)*2.0),0.0,1.0);
 return clamp(1.0-abs(fx_shape_uv.y-0.5)*2.0,0.0,1.0);
}
void main(){
 vec4 unoneColor=texture2D(unone_texture,unone_uv)*unone_color;unoneColor.a*=fxSoft();
 ${FINISH}`;
// A scene shader material shades a part through its unoneShade(uv, color), color being texture times the part's
// color and alpha. It also reads the piece's age, end, place along a ribbon, seed, instance and parameters.
export function fxFragmentSource(id,definition){
  fragmentSource(id,definition);
  if(definition.vertex||definition.attributes?.length||definition.varyings?.length||Object.keys(definition.samplers??{}).length)
    throw Error(`FX_SHADER_UNSUPPORTED: ${id} must be fragment-only`);
  const uniforms=Object.entries(definition.uniforms??{}).map(([name,value])=>`uniform ${['','float','vec2','vec3','vec4'][Array.isArray(value)?value.length:1]} ${name};`).join('\n');
  return `// UNONE_MATERIAL:${id}
${COMMON}${VARYINGS}${PARAM}float fxParam(int i){return fxParamOf(int(fx_slot+0.5),i);}
${uniforms}
${definition.fragment}
void main(){
 vec4 unoneColor=unoneShade(unone_uv,texture2D(unone_texture,unone_uv)*unone_color);
 ${FINISH}`;
}

// What a part's program is compiled for, from its header (fx/layout.rs): shape, path, plane and flags.
export function fxPartDefines(texels,address){
  const at=(row,i)=>texels[(address+row)*4+i],flags=at(0,3);
  return {FX_SHAPE:at(0,0),FX_PLANE:at(1,0),FX_PATH:at(2,0),FX_EASE:at(2,1),FX_SHEET:+(at(2,2)>0),
    FX_WORLD:+!!(flags&1),FX_ALIGN:+!!(flags&2),FX_SWEEP_MIDDLE:+!!(flags&4),FX_ANCHOR_BOTTOM:+!!(flags&8),FX_SPAN:+!!(flags&16),
    FX_JAG:+!!(flags&32),FX_BRANCH:+!!(flags&64)};
}
// The vertices of one part: per instance, `position` is (instance, a, b), and the index joins them into triangles.
// quad: corner (a, b) in 0..1; ring: segment a, side b; disc: rim point a, b 0 at the centre; ribbon: station a, side b.
export function fxPartGeometry(shape,count,resolution){
  const positions=[],indices=[];
  for(let i=0;i<count;i++){
    const first=positions.length/3,v=(a,b)=>positions.push(i,a,b);
    if(shape===0){v(0,0);v(1,0);v(1,1);v(0,1);indices.push(first,first+1,first+2,first,first+2,first+3);}
    else if(shape===2){
      v(0,0);for(let s=0;s<=resolution;s++)v(s,1);
      for(let s=0;s<resolution;s++)indices.push(first,first+1+s,first+2+s);
    }else{
      const n=shape===1?resolution+1:resolution;
      for(let s=0;s<n;s++){v(s,0);v(s,1);}
      for(let s=0;s<n-1;s++){const a=first+2*s;indices.push(a,a+2,a+1,a+1,a+2,a+3);}
    }
  }
  return {positions:new Float32Array(positions),indices:new Uint32Array(indices)};
}

function viewBytes(entry,memory,name){
  if(entry?.memory){
    const view=entry.memory,buffer=memory?.({memory:view});
    if(!(buffer instanceof ArrayBuffer)||!Number.isSafeInteger(view.offset)||view.offset<0||!Number.isSafeInteger(view.byte_length)||view.byte_length%4
      ||view.offset+view.byte_length>buffer.byteLength)invalid(`${name} memory view`);
    return new Uint8Array(buffer,view.offset,view.byte_length);
  }
  if(typeof entry?.data!=='string')invalid(`${name} bytes`);
  const raw=atob(entry.data),bytes=new Uint8Array(raw.length);for(let i=0;i<raw.length;i++)bytes[i]=raw.charCodeAt(i);
  if(bytes.length%4)invalid(`${name} bytes`);
  return bytes;
}

// Drivers compile on several threads; more programs at once would only make one a part needs now wait behind others.
const AT_ONCE=4,SHARED_AT_ONCE=8;
// compile(mesh), when given, starts the program of the mesh's material without waiting and returns {ready(), finish()}
// (mesh-programs.js): prepare() then compiles every part's program in the background as soon as the table has the
// part, so the first piece of a kind is not drawn while its program compiles (a driver takes 50 to 300 ms).
export function createFxRenderer(THREE,scene,{textureFor,memory,compile}){
  const uniforms={fxTable:{value:null},fxRows:{value:null},fxRecords:{value:null},fxWidth:{value:WIDTH},fxSlots:{value:SLOTS},fxZero:{value:0},
    fxClocks:{value:Array.from({length:MAX_CLOCKS},()=>new THREE.Vector2())},fxUpZ:{value:false},unone_time:{value:0},unone_frame:{value:0}};
  const tables={texels:{},rows:{},records:{}};
  let program=null,parts=[],members=new Float32Array(0),membersRevision=null,uploads=0,builds=0;
  // Parts whose program is not started yet, and those compiling; prepared counts the finished ones.
  let unprepared=[],compiling=[],prepared=0;
  let white=null;const blank=()=>{if(!white){white=new THREE.DataTexture(new Uint8Array([255,255,255,255]),1,1);white.needsUpdate=true;}return white;};
  const samplers=new Map();
  // A float texture holding `bytes`, WIDTH texels wide, grown to the next power of two rows.
  function upload(table,entry,name,uniform){
    const revision=String(entry?.revision);
    if(table.revision===revision)return table.floats;
    const bytes=viewBytes(entry,memory,name),texels=Math.max(1,Math.ceil(bytes.byteLength/16));
    const rows=2**Math.ceil(Math.log2(Math.ceil(texels/WIDTH)));
    if(!table.texture||table.rows<rows){
      table.texture?.dispose();
      table.data=new Float32Array(WIDTH*rows*4);table.rows=rows;
      const texture=new THREE.DataTexture(table.data,WIDTH,rows,THREE.RGBAFormat,THREE.FloatType);
      texture.minFilter=texture.magFilter=THREE.NearestFilter;texture.generateMipmaps=false;texture.flipY=false;texture.colorSpace=THREE.NoColorSpace;
      table.texture=texture;uniforms[uniform].value=texture;
    }
    const target=new Uint8Array(table.data.buffer);target.set(bytes);target.fill(0,bytes.byteLength);
    table.texture.needsUpdate=true;table.revision=revision;table.floats=new Float32Array(table.data.buffer,0,bytes.byteLength/4);uploads++;
    return table.floats;
  }
  function sampled(source,filter,address){
    let group=samplers.get(source);
    if(!group){group=new Map();samplers.set(source,group);
      source.addEventListener('dispose',()=>{for(const t of group.values())t.dispose();samplers.delete(source);});}
    const key=filter+':'+address;let texture=group.get(key);
    if(!texture){
      texture=cloneTexture(source);texture.source=source.source;
      texture.minFilter=texture.magFilter=filter==='nearest'?THREE.NearestFilter:THREE.LinearFilter;texture.generateMipmaps=false;
      texture.wrapS=texture.wrapT=address==='repeat'?THREE.RepeatWrapping:THREE.ClampToEdgeWrapping;texture.needsUpdate=true;group.set(key,texture);
    }
    return texture;
  }
  function dispose(part){scene.remove(part.mesh);part.mesh.geometry.dispose();part.mesh.material.dispose();}
  // One mesh per part, from the table's directory and the scene's kinds, in the same order.
  function build(texels,kinds,materials){
    for(const part of parts)dispose(part);parts=[];compiling=[];
    if(texels[0]!==LAYOUT)invalid(`layout ${texels[0]}, this player reads ${LAYOUT}`);
    const names=Object.entries(kinds??{}).map(([name,kind])=>[name,Object.entries(kind.parts??{})]);
    if(texels[2]!==names.length)invalid('kinds do not match the table');
    for(let e=1;e<=texels[1];e++){
      const address=texels[e*4],kind=texels[e*4+1],place=texels[e*4+2];
      const [kindName,kindParts]=names[kind]??invalid('directory'),[partName,definition]=kindParts[place]??invalid('directory');
      const shape=texels[address*4],count=texels[address*4+1],resolution=texels[address*4+2],flags=texels[address*4+3];
      const {positions,indices}=fxPartGeometry(shape,count,resolution);
      const geometry=new THREE.InstancedBufferGeometry();
      geometry.setAttribute('position',new THREE.BufferAttribute(positions,3));geometry.setIndex(new THREE.BufferAttribute(indices,1));
      const slots=new THREE.InstancedBufferAttribute(new Float32Array(16),1);slots.setUsage(THREE.DynamicDrawUsage);
      geometry.setAttribute('fxSlot',slots);geometry.instanceCount=0;
      const m=definition.material??{},blend=m.blend??'transparent',shader=m.shader;
      const own={fxPart:{value:address},fxDepthBias:{value:m.depth_bias??0},fxShape:{value:shape},
        fxTextured:{value:!!definition.texture},unone_texture:{value:blank()},unone_alpha_cutoff:{value:blend==='cutout'?(m.alpha_cutoff??.5):-1}};
      if(shader){
        const custom=materials?.[shader]??invalid(`shader material ${shader}`);
        for(const [name,value]of Object.entries(custom.uniforms??{}))own[name]={value:Array.isArray(value)?[...value]:value};
      }
      const material=new THREE.ShaderMaterial({name:`unone-fx:${kindName}.${partName}`,uniforms:{...uniforms,...own},vertexShader:FX_VERTEX,
        defines:fxPartDefines(texels,address),
        fragmentShader:shader?fxFragmentSource(shader,materials[shader]):DEFAULT_FRAGMENT,side:m.double_sided===false?THREE.FrontSide:THREE.DoubleSide,
        ...blendState(THREE,blend)});
      if(!material.transparent)material.blending=THREE.NoBlending;
      const mesh=new THREE.Mesh(geometry,material);mesh.frustumCulled=false;
      scene.add(mesh);parts.push({mesh,item:'fx:'+(e-1),kind,definition,shader,slots,drawn:false});builds++;
    }
    // A ribbon's program takes Direct3D up to a second, a quad's or ring's a fifth of that: ribbons start first, so the
    // last to finish is not one of them.
    unprepared=compile?[...parts.filter(part=>part.mesh.material.defines.FX_SHAPE===3),...parts.filter(part=>part.mesh.material.defines.FX_SHAPE!==3)]:[];
  }
  // Finishes the programs that are ready and starts at most one, while fewer than AT_ONCE compile; a part whose program
  // another part already built is ready at once, and the next starts in the same call (up to SHARED_AT_ONCE). A part
  // drawn before its program is started is left to three.js, which compiles it in that draw as before. Call it after
  // each draw.
  function prepare(){
    compiling=compiling.filter(job=>{
      if(!job.program.ready())return true;
      // A program that failed is reported by the part's own draw.
      if(job.program.finish())prepared++;
      return false;
    });
    for(let shared=0;compiling.length<AT_ONCE&&unprepared.length&&shared<SHARED_AT_ONCE;){
      const part=unprepared.shift();
      if(part.drawn)continue;
      const started=compile(part.mesh);
      if(!started)continue;
      if(started.ready()){if(started.finish())prepared++;shared++;continue;}
      compiling.push({part,program:started});return;
    }
  }
  // Returns true while a part's texture is still loading. `places`: what is drawn, and where (shared/picture-list.mjs).
  function draw(world,specs,places=placesOf(world)){
    const wire=world?.fx_draw;
    if(!wire){for(const part of parts)part.mesh.visible=false;return false;}
    if(wire.format!==FORMAT)invalid(`format ${wire.format}`);
    const texels=upload(tables.texels,wire.texels,'texels','fxTable');
    upload(tables.rows,wire.rows,'rows','fxRows');upload(tables.records,wire.records,'records','fxRecords');
    if(program!==tables.texels.revision){build(texels,world.fx_kinds,world.shader_materials);program=tables.texels.revision;}
    if(membersRevision!==String(wire.members.revision)){
      members=new Float32Array(viewBytes(wire.members,memory,'members').slice().buffer);membersRevision=String(wire.members.revision);
      for(const part of parts){
        const first=members[2*part.kind],count=members[2*part.kind+1],start=2*(texels[2])+first;
        let array=part.slots.array;
        if(array.length<count){array=new Float32Array(2**Math.ceil(Math.log2(count)));part.slots=new THREE.InstancedBufferAttribute(array,1);
          part.slots.setUsage(THREE.DynamicDrawUsage);part.mesh.geometry.setAttribute('fxSlot',part.slots);
          // three.js draws no more instances than the first slots it met had room for, until the geometry is let go.
          part.mesh.geometry.dispose();}
        array.set(members.subarray(start,start+count));part.slots.needsUpdate=true;part.mesh.geometry.instanceCount=count;
      }
    }
    const clocks=wire.clocks??[];if(!Array.isArray(clocks)||clocks.length>MAX_CLOCKS)invalid('clocks');
    clocks.forEach((time,i)=>{const hi=Math.fround(time);uniforms.fxClocks.value[i].set(hi,time-hi);});
    uniforms.fxUpZ.value=!!wire.z_up;uniforms.unone_time.value=Number(world.time_seconds??0);uniforms.unone_frame.value=Number(world.frame??0);
    let pending=false;
    for(const part of parts){
      const {mesh,definition,shader}=part,material=mesh.material,item=places[part.item];let ready=true;
      if(shader){applyMeshShaderValues(material,world.shader_materials[shader]);
        for(const [name,value]of Object.entries(definition.material?.uniforms??{}))material.uniforms[name].value=Array.isArray(value)?[...value]:value;}
      if(definition.texture){
        const spec=specs?.get(definition.texture);if(spec?.kind!=='texture2d')throw Error(`FX_TEXTURE_MISSING: ${definition.texture}`);
        const loaded=textureFor(spec);if(!loaded)throw Error(`FX_TEXTURE_LOADER_MISSING: ${definition.texture}`);if(loaded.error)throw loaded.error;
        if(loaded.state==='ready')material.uniforms.unone_texture.value=sampled(loaded.texture,definition.material?.filter??'linear',definition.material?.address??'clamp');
        else{ready=false;pending=true;}
      }
      mesh.visible=ready&&item!==undefined&&mesh.geometry.instanceCount>0;
      if(mesh.visible){part.drawn=true;mesh.renderOrder=item.place;}
    }
    return pending;
  }
  return {draw,prepare,
    contextLost(retire){for(const part of parts){retire(part.mesh.geometry);retire(part.mesh.material);}
      for(const table of Object.values(tables))if(table.texture)retire(table.texture);
      for(const group of samplers.values())for(const texture of group.values())retire(texture);if(white)retire(white);
      for(const table of Object.values(tables))table.revision=undefined;program=null;membersRevision=null;unprepared=[];compiling=[];},
    clear(){for(const part of parts)dispose(part);parts=[];for(const table of Object.values(tables)){table.texture?.dispose();table.texture=null;table.revision=undefined;}
      for(const group of samplers.values())for(const texture of group.values())texture.dispose();samplers.clear();
      program=null;membersRevision=null;white?.dispose();white=null;unprepared=[];compiling=[];},
    // waiting: parts whose program is not yet compiled in the background; drawing one now waits for it in that draw.
    metrics:()=>({fx_parts:parts.length,fx_programs_prepared:prepared,
      fx_programs_waiting:compiling.length+unprepared.reduce((n,part)=>n+(part.drawn?0:1),0),fx_pieces:parts.reduce((sum,part)=>sum+part.mesh.geometry.instanceCount,0),fx_uploads:uploads,fx_builds:builds}),
  };
}

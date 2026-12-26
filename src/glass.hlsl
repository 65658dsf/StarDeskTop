// One shared wall texture, with a mip chain for soft reflections.
Texture2D wall : register(t0);
SamplerState linearClamp : register(s0);
cbuffer Scene : register(b0) {
  float4 view; // logical width/height and UV scale for object-fit cover
  float4 box;
  float4 fx; // rounding, mix, dim, refraction
  float4 pointer; // x, y, level for blur, preview flag
  float4 tone;
  float4 canvas; // surface origin and wallpaper extent in DIPs
  float4 crop; // visible part of a scrollable panel
}
struct Pixel { float4 pos : SV_Position; float2 at : TEXCOORD0; };
// The desktop uses a centered cover viewport on the native swap chain.
Pixel desktop(uint id : SV_VertexID) {
  Pixel p;
  p.at = float2(id & 1, id >> 1);
  p.pos = float4(p.at * float2(2,-2) + float2(-1,1),0,1);
  return p;
}
Pixel vertex(uint id : SV_VertexID) {
  Pixel p;
  p.at = box.xy + float2(id & 1, id >> 1) * box.zw;
  p.pos = float4(p.at / view.xy * float2(2,-2) + float2(-1,1),0,1);
  return p;
}
float3 sampleAt(float2 uv, float lod) { return wall.SampleLevel(linearClamp,uv,max(lod,0)).rgb; }
float4 glass(Pixel p) : SV_Target {
  clip(min(p.at-crop.xy,crop.zw-p.at));
  float2 u = (p.at+canvas.xy)/canvas.zw;
  float2 uv = (u-.5)*view.zw+.5;
  if (pointer.w==0) return float4(sampleAt(uv,0),1);
  float dim=fx.z;
  float3 image=sampleAt(uv,dim*max(0,pointer.z-1.3));
  float shade=.03+.29*(1-smoothstep(0,.24,u.y))+.34*smoothstep(.37,.77,u.y)+.12*(1-smoothstep(0,.46,u.x));
  float3 ink=lerp(float3(.034,.045,.10),float3(.93,.95,1),tone.w);
  float3 base=lerp(image,ink,lerp(shade,.57,dim));
  float r=fx.x;
  if(r==0) {
    // On the full-screen pass fx.y softens the uncovered background
    // during the page handoff. Keep the window itself fully opaque.
    if(fx.y>0) {
      float3 frosted=lerp(lerp(image,ink,.54+.05*tone.w),tone.rgb,.10)+.080;
      float3 plain=lerp(lerp(base,lerp(float3(.14,.16,.27),1,tone.w),.48),1,.085);
      base=lerp(base,lerp(plain,frosted,fx.w),fx.y*smoothstep(.035,.20,u.y));
    }
    return float4(base,1);
  }
  float2 local=p.at-box.xy-.5*box.zw;
  float2 q=abs(local)-.5*box.zw+r;
  float d=length(max(q,0))+min(max(q.x,q.y),0)-r;
  clip(.5-d);
  float lod = pointer.z;
  float2 stepUV=18*view.zw/canvas.zw;
  float3 blur = .28*sampleAt(uv,lod);
  blur+=.18*(sampleAt(uv+stepUV,lod)+sampleAt(uv-stepUV,lod)
            +sampleAt(uv+float2(stepUV.x,-stepUV.y),lod)+sampleAt(uv+float2(-stepUV.x,stepUV.y),lod));
  blur=lerp(dot(blur,float3(.2126,.7152,.0722)).xxx,blur,1.34);
  float3 c=lerp(blur,ink,lerp(.76,.54,fx.w)+.05*tone.w);
  c=lerp(c,tone.rgb,.10);
  c+=.025+.095*saturate(.97-(p.at.x-box.x)/box.z*.5-(p.at.y-box.y)/box.w*.7);
  if(fx.w>0){
    if(d>-14){
      float2 n=(q.x>0||q.y>0)?normalize(max(q,0)):q.x>q.y?float2(1,0):float2(0,1);
      n*=sign(local);
      float a=saturate(1+d/14);
      float2 off=n*view.zw/canvas.zw*(asin(.92*a)-asin(.92*a/1.46))*44;
      float3 refr=float3(sampleAt(uv-off*1.06,0).r,sampleAt(uv-off,0).g,sampleAt(uv-off*.94,0).b);
      c=lerp(c,refr,.42*smoothstep(0,.88,a));
      c+=pow(a,5)*(.07+.18*abs(dot(n,float2(-.45,-.89))));
    }
    // A thin inner shadow and brighter upper rim keep glass legible over
    // both low-contrast and saturated backgrounds.
    float rim = 1-smoothstep(0,7,-d);
    float topLight = saturate(.58-local.y/box.w);
    float glow = 1-smoothstep(0,188,length(p.at-pointer.xy));
    c *= 1-.085*saturate(1-abs(d+10)/8);
    c += rim*(.035+.09*topLight) + glow*(.085+.14*rim);
  }
  c+=.22*saturate(1.2+d);
  return float4(c,fx.y*saturate(.5-d));
}
Texture2D chroma : register(t1);
float4 picture(Pixel p) : SV_Target {
  return float4(wall.SampleLevel(linearClamp, p.at * view.zw, 0).rgb, 1);
}
float4 video(Pixel p) : SV_Target {
  float y = (wall.Sample(linearClamp,p.at).r - 16.0/255.0) * 1.16438;
  float2 uv = chroma.Sample(linearClamp,p.at).rg - 128.0/255.0;
  return float4(y+1.79274*uv.y,y-0.21325*uv.x-0.53291*uv.y,y+2.1124*uv.x,1);
}

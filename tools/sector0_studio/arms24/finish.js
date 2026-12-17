import * as T from 'three';
const guns={
 s0_pkm:['#242628','#7a3d20','#3f4931'],
 s0_m249:['#2c2d2a','#252522','#5f5031'],
 s0_m240b:['#232629','#1f2122','#414834'],
 s0_rpk74:['#232528','#702e19','#4d251e']
};
export function finish(source,it,part){
 if(!guns[it.id])return source;
 const [steel,wood,box]=guns[it.id];
 const material=source.clone();
 material.emissive.setHex(0x080908);
 const tone=hex=>{const c=new T.Color(hex);return 'vec3('+[c.r,c.g,c.b].map(n=>n.toFixed(5)).join(',')+')'};
 const boxPart=part.name==='mag',belt=part.name==='belt';
 const walnut=['s0_pkm','s0_rpk74'].includes(it.id);
 material.customProgramCacheKey=()=>it.id+'-'+part.name;
 material.onBeforeCompile=shader=>{
 shader.vertexShader='varying vec3 vBind;varying vec2 vCorner;varying float vPiece;\n'+shader.vertexShader.replace('#include <begin_vertex>',`#include <begin_vertex>
   vBind=position+vec3(${part.pivot.map(n=>n.toFixed(5)).join(',')});
   int j=gl_VertexID % 4;
   vCorner=vec2(float(j%2),float(j/2)); vPiece=float((gl_VertexID/24)%5);`);
 shader.fragmentShader='varying vec3 vBind;varying vec2 vCorner;varying float vPiece;\n'+shader.fragmentShader.replace('#include <map_fragment>',`#include <map_fragment>
 vec3 original=pow(diffuseColor.rgb,vec3(0.45454));
 float luma=dot(original,vec3(.29,.56,.15));
 float grain=clamp((luma-.205)*3.95,-.65,1.22);
 float honey=smoothstep(.04,.137,original.r-original.b);
 float x=vBind.x, y=vBind.y, z=vBind.z;
 vec3 tint=${tone(steel)};
 float metal=1.0;
 ${belt?`
  tint=(vPiece>3.5||abs(vPiece-2.)<.1)?vec3(.026,.028,.028):vPiece>2.5?vec3(.395,.115,.044):vPiece>.5?vec3(.56,.36,.15):vec3(.39,.21,.071);
  grain=grain*.33;`:boxPart?`
  tint=${tone(box)}; metal=${it.id==='s0_pkm'?'.66':'.16'};
  if(y<${(part.bounds[1]+.3).toFixed(4)}||luma<.09)tint*=.50;
  grain*=.64;`:`
  if(z<-8.0)tint*=.86;
  if((z>11.1||y<5.56)&&honey<.06){tint*=.68;metal=.2;}
  ${walnut?`tint=mix(tint,${tone(wood)},honey);
  grain*=1.-honey*.52;
  metal*=1.-honey*.87;`:`if(z < -2. && z > -11. && y<7.7){metal=.18;tint=${tone(wood)};}`}
  ${part.name==='bolt'?'tint*=1.36;':''}
  ${part.name==='lid'?'tint*=1.04;':''}
 `}
 vec2 f=min(vCorner,1.0-vCorner)/max(fwidth(vCorner),vec2(.0001));
 float bevel=(1.-smoothstep(.08,.84,min(f.x,f.y)))*.13;
 vec3 base=tint*(1.0+grain);
 diffuseColor.rgb=base*(1.+bevel)+vec3(bevel*metal*.063);
 `).replace('#include <opaque_fragment>',`
  vec3 n24=normalize(normal),v24=normalize(vViewPosition);
  float edge24=pow(1.-max(0.,dot(n24,v24)),3.);
  vec3 half24=normalize(v24+normalize(mat3(viewMatrix)*vec3(-.2,.86,.54)));
  float sheen24=pow(max(0.,dot(half24,n24)),12.);
  outgoingLight+=metal*vec3(.94,.965,1.)*(.018*edge24+.044*sheen24);
  #include <opaque_fragment>`);
 };
 return material
}

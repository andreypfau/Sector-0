import * as T from 'three';
import {liveBelt} from './belt.js';
import {finish} from './finish.js';
import {rangeScene} from './scene.js';
import {V,Q,E,solve,clamp} from './motion.js';
const get=(s,type)=>new type(Uint8Array.from(atob(s),x=>x.charCodeAt(0)).buffer);
function geometry(p){
 const g=new T.BufferGeometry();
 g.setAttribute('position',new T.BufferAttribute(p.p?get(p.p,Float32Array):new Float32Array(p.pos),3));
 g.setAttribute('uv',new T.BufferAttribute(p.u?get(p.u,Float32Array):new Float32Array(p.uv),2));
 g.setIndex(p.i?new T.BufferAttribute(get(p.i,Uint16Array),1):p.idx);
 if(p.pivot)g.translate(...p.pivot.map(n=>-n));
 g.computeVertexNormals();return g;
}
function box(parent,size,pos,color,lit=true){
 const m=new T.Mesh(new T.BoxGeometry(...size),lit?new T.MeshLambertMaterial({color}):new T.MeshBasicMaterial({color}));
 m.position.set(...pos);parent.add(m);return m
}
function round(parent,shotgun){
 const g=new T.Group();parent.add(g);
 box(g,[.97,.97,.76],[0,0,-.015],shotgun?0x9e3b24:0xb57b37);box(g,[1,1,.13],[0,0,.42],0xe8b266);
 box(g,[shotgun?.91:.58,shotgun?.91:.58,.14],[0,0,-.42],shotgun?0x702d20:0x9b5632);
 return g
}
export async function makeView(ui,db){
 const canvas=ui.screen,gl=new T.WebGLRenderer({canvas,antialias:true,preserveDrawingBuffer:true,powerPreference:'high-performance'});
 gl.autoClear=false;gl.setScissorTest(true);
 const {scene,obstacle,barrier}=rangeScene(T),light=new T.DirectionalLight(0xfffaf3,1.42);
 light.position.set(-2,3,5);scene.add(light);
 const loader=new T.TextureLoader(),cache=new Map();
 function mat(url){
  if(!cache.has(url))cache.set(url,loader.loadAsync(url).then(tex=>{
   tex.colorSpace=T.SRGBColorSpace;tex.magFilter=T.NearestFilter;tex.minFilter=T.NearestMipmapLinearFilter;tex.anisotropy=4;
   return new T.MeshLambertMaterial({map:tex,side:T.DoubleSide,alphaTest:.47,flatShading:true,emissive:0x11151c})
  }));return cache.get(url)
 }
 const player=new T.Mesh(geometry(db.body),await mat(db.body.texture));
 const full=player.geometry.index,cropped=new T.BufferAttribute(Uint16Array.from(db.body.idx.filter(i=>db.body.b[i]>1)),1);
 const hands=new T.BufferAttribute(Uint16Array.from(db.body.idx.filter(i=>(db.body.b[i]>=5&&db.body.b[i]<=10)||db.body.b[i]>16)),1);
 const bare=new T.BufferAttribute(new Uint16Array(),1);
 player.frustumCulled=false;scene.add(player);
 function pose(joints){
  const pos=player.geometry.attributes.position,p=V(),b=db.body;
  for(let i=0;i<b.b.length;i++){
   const j=joints[b.b[i]];p.fromArray(b.pos,i*3).multiplyScalar(j.s).applyQuaternion(j.q).add(j.p);pos.setXYZ(i,p.x,p.y,p.z)
  }
  pos.needsUpdate=true;player.geometry.computeVertexNormals();
 }
 const bench=new T.Group();scene.add(bench);
 box(bench,[1,.97,1],[0,-.515,0],0x52605b);
 box(bench,[1,.033,1],[0,-.016,0],0x939c8d);
 for(let i=0;i<5;i++){
  box(bench,[.194,.846,1.008],[-.4+.2*i,-.542,0],i%2?0x555f55:0x626e64)
 }
 box(bench,[1.004,.032,1.012],[0,-.089,0],0xba6128);
 box(bench,[1.01,.012,1.015],[0,-.056,0],0x292f31);
 for(let x of [-.5,.5])for(let z of [-.424,.424])box(bench,[.024,.971,.098],[x,-.52,z],0x374846);
 const feetShades=[-1,1].map(()=>{
  const m=new T.Mesh(new T.CircleGeometry(.056,12),new T.MeshBasicMaterial({color:0x182319,transparent:true,opacity:.46,depthWrite:false}));
  m.rotation.x=-Math.PI*.5;m.scale.y=.74;scene.add(m);return m
 });
 const shadow=new T.Mesh(new T.CircleGeometry(1,18),new T.MeshBasicMaterial({color:0x1b2019,opacity:.27,transparent:true,depthWrite:false}));shadow.rotation.x=-Math.PI*.5;shadow.scale.set(.52,.38,1);scene.add(shadow);
 const states=await Promise.all(db.items.map(async it=>{
  const root=new T.Group(),model=new T.Group(),parts={};root.add(model);
  for(const p of it.parts){
   const mesh=new T.Mesh(geometry(p),await mat(p.texture||it.texture));parts[p.name]=mesh;mesh.name=p.name;model.add(mesh);mesh.old24=mesh.material;mesh.new24=finish(mesh.material,it,p);
  }
  const shell=round(model,it.category==='Дробовики');scene.add(root);root.visible=false;
  return {it,root,model,parts,shell,bench}
 }));
 const camera=new T.PerspectiveCamera(42,1,.012,100);
 const flash=new T.Group();scene.add(flash);
 const core=box(flash,[.066,.066,.148],[0,0,-.073],0xffed96,false);
 for(let i=0;i<8;i++){
  let a=i*Math.PI/4,d=.044+(i%3)*.008,fl=box(flash,[.022,.023,.085+.039*(i%3)],[Math.cos(a)*d,Math.sin(a)*d,-.086],i%2?0xff8a30:0xffbb46,false);
  fl.quaternion.setFromUnitVectors(V(0,0,-1),V(Math.cos(a)*.59,Math.sin(a)*.59,-1).normalize());
 }
 const fireLight=new T.PointLight(0xff9933,0,1.94);scene.add(fireLight);
 const smoke=Array.from({length:11},()=>{let m=box(scene,[1,1,1],[0,0,0],0xb0afa1,false);m.material.transparent=true;m.material.depthWrite=false;return m});
 const dust=Array.from({length:7},()=>{const m=box(scene,[.042,.042,.042],[0,0,0],0xdec99d);m.material.transparent=true;return m});
 const trace=box(scene,[.006,.006,.42],[0,0,0],0xffda88,false);
 trace.material.transparent=true;trace.material.opacity=.82;
 const cases=Array.from({length:13},()=>{const m=round(scene,false);m.scale.set(.013,.013,.043);return m});
 const target=new T.Group();scene.add(target);target.position.set(.352,1.61,-12.1);
 box(target,[.095,1.24,.105],[0,-1.03,.02],0x6a4930);box(target,[1.22,1.43,.07],[0,0,0],0x384041);
 for(let i=0;i<5;i++)box(target,[.925-i*.198,.925-i*.198,.009],[0,0,.039+.01*i],i===4?0xbf471c:i%2?0x2a3134:0xd9d3ba);
 const lensMap=new T.WebGLRenderTarget(384,384),lensCam=new T.PerspectiveCamera(7.5,1,.16,99);
 const lens=new T.Mesh(new T.CircleGeometry(.978,16),new T.MeshBasicMaterial({map:lensMap.texture,transparent:true}));
 const mark=new T.Group();lens.add(mark);for(let i of [-1,1]){box(mark,[.76,.017,.007],[.502*i,0,.022],0x182122,false);box(mark,[.016,.75,.007],[0,.49*i,.022],0x182122,false)}
 box(mark,[.039,.039,.006],[0,0,.024],0xae3418,false);
 let cur=null,events=[],last=null;
 function update(id,clip,sec){
  const state=states[id],{it,model,root,parts}=state;
  if(cur&&cur!==state)cur.root.visible=false;cur=state;
  if(last!==clip){
   last=clip;events=clip.shots.map((time,i)=>{
    const emit=time+(clip.p.manual?.455*clip.p.step:clip.p.pump?.375*clip.p.step:.029);
    solve(db,state,clip,Math.min(clip.duration,emit));
    const b=it.parts.find(p=>p.name==='bolt'),bp=parts.bolt.localToWorld(V((b.bounds[3]-b.pivot[0]),(b.bounds[1]+b.bounds[4])*.5-b.pivot[1],(b.bounds[2]+b.bounds[5])*.5-b.pivot[2]));
    const direction=V(1,.93+.07*(i%4),.37+.24*Math.cos(i*2.7)).applyQuaternion(root.quaternion);
    solve(db,state,clip,time);
    return {emit,time,bp,direction,muzzle:model.localToWorld(V(...it.muzzle)),axis:V(0,0,-1).applyQuaternion(root.quaternion)}
   })
  }
  const f=solve(db,state,clip,sec);pose(f.joints);
  for(const m of Object.values(parts))m.material=globalThis.ars24New!==false?m.new24:m.old24;
  const a=clip.name,p=clip.p;
  shadow.position.set(f.joints[4].p.x,.012,f.joints[4].p.z);shadow.visible=!['climb','mantle'].includes(a);
  barrier.visible=a==='vault'||a==='mantle';barrier.scale.z=a==='mantle'?2:1;barrier.position.z=a==='mantle'?.42:0;
  obstacle.visible=a==='wall'||a==='climb';obstacle.position.z=a==='wall'?-.15:0;
  for(const [i,m] of feetShades.entries()){
    m.visible=bench.visible;
    if(!bench.visible)continue;
    const leg=i===0?parts.legL:parts.legR,attr=leg.geometry.attributes.position,pt=V(),foot=V(0,Infinity,0);
    for(let n=0;n<attr.count;n++){
      pt.fromBufferAttribute(attr,n).applyMatrix4(leg.matrixWorld);
      if(pt.y<foot.y)foot.copy(pt);
    }
    const gap=foot.y-bench.position.y;
    m.position.copy(foot);m.position.y=bench.position.y+.0009;
    m.visible=gap<.13&&Math.abs(foot.x-bench.position.x)<bench.scale.x/2-.05&&Math.abs(foot.z-bench.position.z)<bench.scale.z/2-.037;
    m.material.opacity=.49*clamp(1-gap/.13);
   }
   const event=events[f.shot],d=event?sec-event.time:10;
   const fresh=globalThis.ars24New!==false;
   if(fresh && parts.belt && ['idle','walk','sprint','movefire','fire','burst','rush','aimfire','restfire'].includes(a)){
    const stride=a==='sprint'?1:a==='rush'?1-clamp((sec-1.11)/.52):['movefire','walk'].includes(a)?.54:0;
    liveBelt(state,sec,d,stride);
   }
   trace.visible=false;for(const m of dust)m.visible=false;
   if(event&&d>=0&&d<.35){
     const axis=event.axis,range=(target.position.z+.089-event.muzzle.z)/axis.z;
     const dest=event.muzzle.clone().addScaledVector(axis,range);
     const hit=range>0&&Math.abs(dest.x-target.position.x)<.61&&Math.abs(dest.y-target.position.y)<.714;
     const u=d/.061;
     if(u<1&&range>0){
      trace.visible=true;trace.position.copy(event.muzzle).addScaledVector(axis,.23+u*(range-.46));
      trace.quaternion.setFromUnitVectors(V(0,0,-1),axis);
     }
     if(hit&&u>1)for(const [i,m] of dust.entries()){
       const dt=d-.061,ang=i*2.35+f.shot*.22,dist=dt*(1.08+i*.18);
       m.visible=true;m.position.copy(dest).add(V(Math.cos(ang)*dist,Math.sin(ang)*dist-2.4*dt*dt,dt*1.03+.035));
       m.rotation.set(dt*13,i*7,dt*19);m.scale.setScalar(.68+i*.126);m.material.opacity=clamp(1-dt/.258);
     }
   }
  const flashTime=fresh?.044+.005*Math.cos(f.shot*3.86):.067;
  flash.visible=d<flashTime;
  const muzzle=model.localToWorld(V(...it.muzzle));flash.position.copy(muzzle);flash.quaternion.copy(root.quaternion);flash.rotateZ(f.shot*.78+d*4.6);
  const power=(p.pistol?.7:p.scope?1.32:p.shotgun?1.15:1)*(1-clamp(d/flashTime)**2)*(fresh?.84+.14*Math.cos(f.shot*2.7):1);
  flash.scale.set(power*.87,power*.87,power*(1.14+.24*Math.cos(f.shot*4.1)));fireLight.position.copy(muzzle);fireLight.intensity=power*2.2;
  for(let i=0;i<smoke.length;i++){
   const puff=fresh&&i>=5?events[Math.max(0,f.shot-(i<8?1:2))]:event;
   const m=smoke[i],time=(puff?sec-puff.time:10)-i*.014;m.visible=time>0&&time<.47;if(!m.visible)continue;
   m.position.copy(puff.muzzle).addScaledVector(puff.axis,.043+time*(.8+.15*(i%4)));
   m.position.x+=Math.cos(i*5)*(.022+time*.23);m.position.y+=time*(.42+.24*Math.sin(i*1.6));
   m.rotation.set(i+.72*time,1.3*i,time*4);m.scale.setScalar(.032+.155*time);m.material.opacity=(.47-time)*.46;
  }
  for(const [i,m] of cases.entries()){
   const x=events[i],u=x?sec-x.emit:-1;m.visible=u>=0&&u<.79;
   if(!m.visible)continue;
   m.scale.set(p.shotgun?.024:.016,p.shotgun?.024:.016,p.pistol?.024:.049);
   m.children[0].material.color.setHex(p.shotgun?0xa03424:0xb28145);
   m.position.copy(x.bp).addScaledVector(x.direction,u*1.33);m.position.y-=4.49*u*u;
   m.rotation.set(u*13,1.54+u*7.7,i+u*8);if(m.position.y<.015)m.visible=false;
  }
  return f;
 }
 const table=new T.Scene(),iso=new T.Group();table.add(iso);
 table.background=new T.Color(0xe4e1d9);
 const key=new T.DirectionalLight(0xfff1de,2.1),rim=new T.DirectionalLight(0xdaecff,1.3);
 key.position.set(1,4,2);rim.position.set(-2,1,-1);
 table.add(key,rim,new T.HemisphereLight(0xfffdf5,0xd4cbc0,1.71));
 const world=V(),lab=V(),fpView=V(),cameraQ=Q();
 function paint(id,clip,sec,view){
  const w=canvas.clientWidth,h=canvas.clientHeight;if(!w||!h)return;
  const res=Math.min(devicePixelRatio,1.65,Math.sqrt(2350000/(w*h)));
  const W=Math.round(w*res),H=Math.round(h*res);
  if(canvas.width!==W||canvas.height!==H)gl.setSize(W,H,false);
  const f=update(id,clip,sec),it=cur.it,wide=view.mode==='pair',stack=wide&&w/h<1.035;
  ui.panel.classList.toggle('stack',stack);ui.v1.hidden=view.mode==='tp';ui.v3.hidden=view.mode==='fp';ui.seam.hidden=!wide;
  ui.v3.style.left=wide?'':'12px';ui.hud.hidden=true;
  if(view.mode==='stand'){
    iso.clear();
    const rad=it.scale*(it.back-it.muzzle[2])*.5;
    for(const obj of Object.values(cur.parts)){
     const copy=new T.Mesh(obj.geometry,obj.material);copy.position.copy(obj.position);copy.quaternion.copy(obj.quaternion);copy.scale.copy(obj.scale);iso.add(copy)
    }
    const low=Math.min(...it.parts.map(p=>p.bounds[1])),high=Math.max(...it.parts.map(p=>p.bounds[4]));
    iso.scale.setScalar(it.scale);iso.position.set(0,-it.scale*(high+low)*.5,-(it.back+it.muzzle[2])*.5*it.scale);
    camera.aspect=W/H;camera.fov=17;
    const dist=rad*Math.max(8.7*(high-low)/(it.back-it.muzzle[2]),8.65/camera.aspect)/view.zoom[1],a=view.angle,b=view.pitch;
    camera.position.set(Math.sin(a)*Math.cos(b),Math.sin(b),-Math.cos(a)*Math.cos(b)).multiplyScalar(dist);
    camera.lookAt(0,0,0);camera.updateProjectionMatrix();gl.setViewport(0,0,W,H);gl.setScissor(0,0,W,H);gl.clear();gl.render(table,camera);return f;
  }
  const openScope=f.aim>.69&&clip.p.scope&&view.mode!=='tp';
  if(openScope){
   cur.root.visible=player.visible=false;
   const nearFx=[flash,trace,...cases,...smoke],fxSaved=nearFx.map(x=>x.visible);nearFx.forEach(x=>x.visible=false);
   lensCam.position.copy(f.eye);lensCam.quaternion.copy(f.eyeQ);gl.setRenderTarget(lensMap);gl.clear();gl.render(scene,lensCam);gl.setRenderTarget(null);
   player.visible=cur.root.visible=true;nearFx.forEach((x,i)=>x.visible=fxSaved[i]);cur.model.add(lens);lens.position.set(0,it.display[0],it.display[1]+.045);
   lens.material.opacity=clamp((f.aim-.69)*4);lens.visible=true;
  }
  const draw=(first,x,y,ww,hh)=>{
   gl.setViewport(x,y,ww,hh);gl.setScissor(x,y,ww,hh);gl.clear();
   const acro=['mantle','vault','climb','roll'].includes(clip.name);
   player.geometry.setIndex(first?(acro?(clip.name==='roll'&&f.t>.23&&f.t<.75?bare:hands):cropped):full);lens.visible=first&&openScope;
   camera.aspect=ww/hh;const z=view.zoom[first?0:1];
   if(view.mode==='macro'){
    const a=view.angle,b=view.pitch;
    world.copy(cur.model.localToWorld(V(0,8.76,0.4)));
    camera.position.set(Math.sin(a)*Math.cos(b),Math.sin(b),-Math.cos(a)*Math.cos(b)).applyQuaternion(cur.root.quaternion).multiplyScalar(.69/z*Math.max(1,.77/camera.aspect)).add(world);
    camera.fov=40;camera.lookAt(world)
   }else if(first){
    camera.position.copy(f.eye);
    camera.quaternion.copy(f.eyeQ).multiply(E(view.fpY,view.fpX,0));
    camera.fov=Math.min(108,Math.atan(Math.tan(f.fov*Math.PI/360)*Math.max(1,.87/camera.aspect)/z)*360/Math.PI);
   }else{
    const fullbody=['jump','vault','roll','mantle','climb','sprint','walk','strafe','brace','chain','rush','movefire','adswalk'].includes(clip.name);
    const a=view.angle,b=view.pitch,torso=f.joints[2].p;
    const span=(it.anchor[0]-it.muzzle[2])*it.scale;
    const dist=(fullbody?(wide&&clip.p.heavy?4.05:3.56):clip.p.pistol?2.16:Math.max(it.bipod?2.76:2.44,2.50+Math.max(0,span-.60)*1.57))*Math.max(1,(fullbody?.86:1.04)/camera.aspect)/z;
    world.copy(torso);world.y-=fullbody?.42:.155;world.z-=fullbody?.22:clip.p.pistol?.31:.475+Math.max(0,span-.58)*.28;
    if(fullbody)world.y=Math.max(.56,world.y);
    camera.position.set(Math.sin(a)*Math.cos(b),Math.sin(b),-Math.cos(a)*Math.cos(b)).multiplyScalar(dist).add(world);
    camera.position.y=Math.max(.084,camera.position.y);camera.fov=39;camera.lookAt(world);
   }
   camera.updateProjectionMatrix();gl.render(scene,camera);
   if(first&&f.look>.04){
    const ref=cur.parts.belt||cur.parts.mag||cur.parts.bolt;
    if(cur.parts.round)cur.parts.round.localToWorld(lab.set(0,cur.it.id==='s0_ember'?3.52:3.47,cur.it.id==='s0_ember'?-7.12:-7.02));
    else if(cur.it.port||cur.it.id==='s0_m24')cur.shell.getWorldPosition(lab);else ref.getWorldPosition(lab);lab.project(camera);
    ui.hud.hidden=false;ui.hud.textContent=Math.min(clip.p.cap-1,clip.p.heavy?17:2)+'/'+clip.p.cap;
    ui.hud.style.cssText='opacity:'+f.look+';left:'+(x+ww*clamp(.5+.5*lab.x,.14,.86))/res+'px;top:'+(H-y-hh+hh*clamp(.5-.5*lab.y-.115,.14,.86))/res+'px';
   }
  };
  if(wide&&stack){draw(true,0,Math.floor(H/2),W,H-Math.floor(H/2));draw(false,0,0,W,Math.floor(H/2))}
  else if(wide){draw(true,0,0,Math.floor(W/2),H);draw(false,Math.floor(W/2),0,W-Math.floor(W/2),H)}
  else draw(view.mode==='fp',0,0,W,H);
  if(lens.parent)lens.removeFromParent();
  return f
 }
 return {paint,states,update,scene,gl}
}

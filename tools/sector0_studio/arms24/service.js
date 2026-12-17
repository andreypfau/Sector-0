import * as T from 'three';
import {articulatedBelt,resetBelt} from './belt.js';

// Check, partial, empty, motion family, nose-first rotation, visible slide travel.
// Durations describe the studio clips, independent of server inventory timing.
const takes = {
  ak12_2023: [2.20,2.88,3.54,'box',.415,2.81],
  s0_ember:  [2.20,2.97,3.68,'box',.45,2.87],
  s0_rpk74:  [2.53,3.41,4.14,'box',.49,2.91],
  s0_slate:  [2.27,3.01,3.67,'box',.36,2.58],
  s0_storm:  [2.51,3.27,4.14,'box',.37,3.09],
  m4a1_block2:[2.13,2.67,3.23,'box',0,2.42],
  s0_cinder: [2.03,2.53,3.11,'box',0,2.28],
  s0_dune:   [2.32,2.97,3.48,'box',0,2.76],
  s0_ochre:  [2.29,2.96,3.61,'box',0,2.79],
  svds:      [2.53,3.21,4.02,'box',.34,2.89],
  s0_m82:    [2.89,3.58,4.57,'box',0,3.43],
  awm_338:   [2.67,3.24,4.69,'manual',0,3.11],
  s0_sv98:   [2.59,3.13,4.53,'manual',0,3.06],
  glock17:   [1.97,2.22,2.72,'pistol',0,1.72],
  deagle_50: [2.17,2.53,3.11,'pistol',0,2.07],
  s0_m249:   [2.78,5.72,6.53,'belt',0,3.12],
  s0_m240b:  [3.15,6.31,7.23,'belt',0,3.43],
  s0_pkm:    [3.02,6.08,6.96,'belt',0,3.25],
  s0_m24:    [2.65,3.97,5.21,'internal',0,3.05],
  s0_rift:   [2.31,2.93,4.78,'tube',0,3.49],
  s0_taiga:  [2.27,2.86,4.39,'tube',0,3.07],
  s0_nocturne:[2.20,2.71,4.26,'tube',0,2.97],
};
// Stretch only the interval between the first reach and the final lock.
// All full feeds use the studio magazine capacity, with two inserts for top-ups.
export const looseCapacity={s0_m24:5,s0_taiga:5,s0_nocturne:7,s0_rift:8};
function feeding(it){
  const count=looseCapacity[it.id];
  if(!count)return null;
  const internal=it.id==='s0_m24',base=takes[it.id][2],stop=internal?.797:.756;
  const first=internal?.205:.079, begin=first+(stop-first)*.134;
  const pad=base*(stop-begin)*(count-3)/3, duration=base+pad;
  const toActual=u=>(base*u+pad*clamp((u-begin)/(stop-begin)))/duration;
  const toOriginal=u=>{
    const f=u*duration;
    return f<=base*begin?f/base:f>=base*stop+pad?(f-pad)/base:begin+(f-base*begin)*3/count/base;
  };
  return {duration,toActual,toOriginal}
}
export function serviceTime(it,action) {
  if(action==='empty'&&looseCapacity[it.id])return feeding(it).duration;
  return (takes[it.id] || takes.m4a1_block2)[action==='check'?0:action==='empty'?2:1];
}

// Fractional cue times follow the same normalized clock as service().
// A seek can therefore skip earlier cues without delaying subsequent ones.
export function serviceSounds(it,action) {
  const [,,,kind,rock]=takes[it.id]||takes.m4a1_block2;
  const check=action==='check',empty=action==='empty';
  const sounds=[];
  const at=(u,name)=>sounds.push([u,name]);
  function box(start,end){
    const mark=(u,key)=>at(start+u*(end-start),key);
    mark(.138,'release');
    mark(rock?.212:.184,'out');
    mark(.686,'seat');
    mark(rock?.854:.802,'lock');
  }
  function rack(start){
    const mark=(u,key)=>at(start+(1-start)*u,key);
    if(it.id==='s0_rift'){mark(.191,'pump1');mark(.589,'pump2');}
    else if(kind==='pistol'){mark(.221,'slide');mark(.565,'clack');}
    else{mark(.214,'back');mark(.622,'close');}
  }
  if(kind==='belt'){
    const end=empty?.831:1;
    at(end*(check?.162:.077),'release');
    if(!check){
      if(globalThis.ars24New!==false)box(.249*end,.693*end);
      else box(.207*end,.747*end);
    }
    at(end*(check?.791:.897),'clack');
    if(empty)rack(end);
  }else if(kind==='internal'||kind==='tube'){
    const internal=kind==='internal';
    const first=internal?.205:.079, last=internal?.797:empty?.756:.947;
    if(internal)at(.119,'back');
    if(!check){
      const count=empty?looseCapacity[it.id]:2;
      for(let j=0;j<count;j++){
        const u=.134+.866*(j+.541)/count;
        at(first+u*(last-first),internal?'clack':j%2?'in2':'in1');
      }
    }else if(!internal)at(.36,'clack');
    if(internal)at(.817,'close');
    if(empty&&!internal)rack(last);
  }else{
    const end=empty?(kind==='manual'?.692:.757):1;
    box(0,end);
    if(empty)rack(end);
  }
  const warp=empty&&feeding(it);
  if(warp)for(const cue of sounds)cue[0]=warp.toActual(cue[0]);
  return sounds.sort((a,b)=>a[0]-b[0]);
}

const V=(...a)=>new T.Vector3(...a);
const rot=(x=0,y=0,z=0)=>new T.Quaternion().setFromEuler(new T.Euler(x,y,z,'YXZ'));
const clamp=x=>Math.min(1,Math.max(0,x));
const phase=(t,a,b)=>clamp((t-a)/(b-a));
function ease(t,a=0,b=1){ const u=phase(t,a,b); return u*u*(3-2*u); }
const hold=(t,a,b,c,d)=>ease(t,a,b)-ease(t,c,d);
const bow=u=>16*u*u*(1-u)*(1-u);
function reach(hand,point,u,arc=V(-2.2,-1.7,0)) {
  hand.lerp(point,u).addScaledVector(arc,bow(u));
}
function meta(c,name) { return c.it.parts.find(p=>p.name===name); }
function point(c,p) {
  const {root,it}=c;
  return p.sub(root.position).applyQuaternion(root.quaternion.clone().invert())
    .multiplyScalar(1/it.scale).add(V(0,it.anchor[1],it.anchor[0]));
}
function localRot(c,q) {return c.root.quaternion.clone().invert().multiply(q);}
function movePart(part,pivot,from,to,q) {
  part.quaternion.copy(q);
  part.position.fromArray(pivot).sub(from).applyQuaternion(q).add(to);
}
function atPart(part,pivot,loc) {
  return loc.sub(V(...pivot)).applyQuaternion(part.quaternion).add(part.position);
}
function round(c,p,q,diameter,length) {
  const s=c.shell;
  s.visible=true;
  s.position.copy(p);s.quaternion.copy(q);
  s.scale.set(diameter,diameter,length);
}

function openBolt(c,distance,lift=0) {
  const b=c.parts.bolt;
  if(!b)return;
  b.position.z+=distance;
  if(lift)b.rotation.z+=lift;
}
function handle(c,amount,left=false,manual=false) {
  if(!c.parts.bolt)return;
  const {pivot,bounds:b}=meta(c,'bolt'),side=left?-1:1;
  if(manual&&!left){
    const knob=V(b[3]-pivot[0],(b[1]+b[4])*.5-pivot[1],b[5]-.36-pivot[2])
      .applyAxisAngle(V(0,0,1),c.parts.bolt.rotation.z)
      .add(c.parts.bolt.position);
    reach(c.rh,V(knob.x+3.45,knob.y-1.05,knob.z+1.55),amount,V(2.39,.14,.12));
    return;
  }
  const contact=V((left?b[0]:b[3])+side*1.72,(b[1]+b[4])*.5-.52,b[5]-.36);
  reach(left?c.lh:c.rh,atPart(c.parts.bolt,pivot,contact),amount,V(side*2.39,.14,.12));
}
function rack(c,t,travel,manual=false) {
  const pull=hold(t,.23,.54,.61,manual?.85:.749);
  const lift=manual?hold(t,.127,.258,.809,.938):0;
  openBolt(c,pull*travel,lift*.75);
  const left=meta(c,'bolt')?.bounds[3]<0;
  handle(c,hold(t,0,.172,.868,1),left,manual);
}

// Measured centre and pitch of the upper angled face in mesh coordinates.
// The bounding box includes the curved tail and is not the mouth of the magazine.
const lips={
  s0_ochre:[5.54,1.32,0],s0_sv98:[6.20,1.28,0],s0_cinder:[5.70,2.31,.021],
  m4a1_block2:[5.19,1.55,.105],s0_slate:[6.645,2.05,.157],s0_dune:[5.45,.49,0],
  s0_storm:[7.16,.19,.329],svds:[7.235,-.73,.137],awm_338:[5.735,1.87,.053],
  s0_m82:[5.91,2.14,.174],s0_rpk74:[7.94,2.68,.277],
  glock17:[6.99,8.80,.312],deagle_50:[6.84,7.83,.246],
  ak12_2023:[3.38,-6.97,0],s0_ember:[3.43,-7.07,0]
};
// Rigid motion of one magazine. A curved magazine first hinges on its
// front corner. A straight magazine stays aligned until the well clears.
function change(c,t,kind,rock,check) {
  const mag=c.parts.mag;
  if(!mag)return;
  const pistol=kind==='pistol', linked=kind==='belt';
  const {pivot,bounds:b}=meta(c,'mag');
  const h=b[4]-b[1],depth=b[5]-b[2];
  const center=V((b[0]+b[3])*.5,b[1]+h*.48,(b[2]+b[5])*.5);
  const [ly,lz,angle]=lips[c.it.id]||[b[4],center.z,0];
  const hinge=V(center.x,b[4]-.11,lz-1.34);
  const unlock=hold(t,.139,.241,.77,.867);
  const free=hold(t,rock?.213:.17,.341,.647,.78);
  const away=hold(t,.297,check?.459:.484,check?.55:.523,.703);
  const pass=ease(t,.443,.571);
  const nudge=hold(t,.838,.872,.873,.909);
  const drop=(pistol?Math.max(h+1.25,6.1):linked?3.2:rock?2.36:3.74)*free;
  const q=rot(unlock*rock);
  const pos=center.clone().sub(hinge).applyQuaternion(q).add(hinge);
  pos.y+=.21*nudge-drop;
  pos.z+=drop*(pistol?.28:rock?.115:.016);
  const examine=point(c,V(pistol?-.064:-.052,1.336+.026*pass,-.678+.039*pass));
  const pocket=point(c,V(-.256-.044*pass,.906+.017*pass,-.303-.042*pass));
  const target=check?examine:pocket;
  const aim=check?rot(.41+.18*pass,-.425+.64*pass,-.12+.18*pass):rot(-.11+.19*pass,.24-.32*pass,.35-.24*pass);
  q.slerp(localRot(c,aim),away);
  pos.lerp(target,away);
  pos.x-=bow(away)*(check?2.79:1.75);
  pos.y-=bow(away)*(check?1.87:1.39);
  movePart(mag,pivot,center,pos,q);

  // The actual grip follows the animated part, including its rotated offsets.
  const grip=V(b[0]-1.54,b[1]+h*(pistol?.06:linked?.38:.31)-(pistol?1.52:linked?.77:.51),center.z-(rock?.45:.06));
  reach(c.lh,atPart(mag,pivot,grip),hold(t,.007,.13,.886,.998),V(-2.51,-2.16,-.52));
  if(check)c.look=hold(t,.369,.439,.573,.66);
  if(c.parts.round){
    const top=c.parts.round;
    top.visible=check||c.action==='reload'||t>.51;
    movePart(top,meta(c,'round').pivot,center,pos,q);
  }else if(!linked&&(check||c.action==='reload'||t>.51)){
    const size=pistol?.61:c.it.id==='s0_storm'?.83:.554;
    const lip=V(center.x,ly+size*.22,lz);
    round(c,atPart(mag,pivot,lip),q.clone().multiply(rot(angle)),size,Math.min(pistol?1.44:2.41,depth*.77));
  }
}

function cover(c,opening) {
  const lid=c.parts.lid;
  if(!lid)return;
  const {pivot,bounds:b}=meta(c,'lid');
  const hinge=V(0,b[1]+.131,b[2]+.32);
  movePart(lid,pivot,hinge,hinge,rot(-opening*1.085));
  const point=V(-1.83,b[4]+1.14,b[5]-.73);
  return atPart(lid,pivot,point);
}
function linked(c,empty,check,travel) {
  const t=phase(c.t,0,empty?.831:1), pkm=c.it.id==='s0_pkm';
  const open=check?hold(t,.152,.348,.637,.834):hold(t,.068,.163,.816,.924);
  const latch=cover(c,open);
  if(check){
    if(latch)reach(c.lh,latch,hold(t,0,.142,.336,.449)+hold(t,.53,.652,.852,.997),V(-2.34,1.62,-.51));
    c.look=hold(t,.315,.4,.59,.702);
    return;
  }
  if(globalThis.ars24New!==false&&c.parts.belt&&c.parts.mag){
    const moving=phase(t,.249,.693);
    const left=c.lh.clone();
    change(c,moving,'belt',0,false);
    const contact=articulatedBelt(c,t,empty);
    // Keep an empty supply box clear of the old loose belt. The reload
    // exchanges the hidden box at the low point of the pouch trajectory.
    if(empty&&t<.464)c.parts.belt.visible=false;
    const old=empty?0:hold(t,.148,.202,.292,.350);
    const guide=hold(t,.590,.638,.781,.834);
    if(pkm){
      reach(c.rh,contact,old+guide,V(1.38,1.22,.19));
    }else{
      reach(c.lh,contact,old+guide,V(-1.32,1.01,.22));
    }
    if(latch){
      const outgoing=hold(t,.003,.065,.154,pkm||empty?.240:.202);
      const incoming=hold(t,pkm?.727:.781,.821,.927,.998);
      if(!pkm&&!empty&&t<.202){
        // Move smoothly from the latch to the loose end, without first
        // returning to the handguard in the middle of the reach.
        c.lh.copy(left);
        reach(c.lh,latch,ease(t,.003,.065),V(-1.03,1.21,-.37));
        reach(c.lh,contact,ease(t,.154,.202),V(-1.29,.91,0));
      }else if(!pkm&&t>=.781&&t<.821){
        c.lh.copy(contact);
        reach(c.lh,latch,ease(t,.781,.821),V(-1.33,1.03,.22));
      }else{
        reach(c.lh,latch,outgoing+incoming,V(-1.03,1.21,-.37));
      }
    }
    if(empty&&c.t>.831)rack(c,phase(c.t,.831,1),travel);
    return;
  }
  const moving=phase(t,.207,.747);
  change(c,moving,'belt',0,false);
  const belt=c.parts.belt;
  const hand=pkm?c.rh:c.lh;
  if(belt){
    const {pivot,bounds:b}=meta(c,'belt');
    const lift=hold(t,.193,.283,.708,.782);
    const side=pkm?1:-1;
    const linked=V(...pivot).add(V(side*1.01*lift,.12*lift,0));
    const q=rot(-.14*lift,.12*side*lift,side*.28*lift);
    if(c.parts.mag){
      atPart(c.parts.mag,meta(c,'mag').pivot,linked);
      q.premultiply(c.parts.mag.quaternion);
    }
    movePart(belt,pivot,V(...pivot),linked,q);
    const grasp=atPart(belt,pivot,V((pkm?b[3]:b[0])+side*1.21,b[4]+1.22,(b[2]+b[5])*.5));
    const guiding=hold(t,.156,.208,.256,.324)+hold(t,.645,.702,.759,.812);
    reach(hand,grasp,guiding,V(side*1.42,.83,0));
  }
  if(latch){
    const contact=hold(t,.002,.058,.162,.213)+hold(t,.751,.81,.931,.997);
    reach(c.lh,latch,contact,V(-1.03,1.21,-.37));
  }
  if(empty&&c.t>.831)rack(c,phase(c.t,.831,1),travel);
}

// Individual rounds travel out of the side pouch, align with the mouth of
// the loading gate and disappear only once their trailing cap is inside.
function feed(c,u,num,internal){
  const cycle=phase(u,.134,1)*num;
  const n=Math.min(num-1,Math.floor(cycle));
  const f=cycle-n;
  const align=ease(f,.018,.384), feed=ease(f,.364,.595);
  const push=ease(f,.515,.687),withdraw=ease(f,.663,1);
  const hand=internal?c.rh:c.lh;
  const port=internal?V(1.11,8.58,1.854):V(...(c.it.port||[0,6.86,.8]));
  const outward=internal?V(1,0,0):V(0,-1,0);
  const side=internal?1:-1;
  const pouch=point(c,V(side*.286,.995,-.34));
  const ready=port.clone().addScaledVector(outward,1.77);
  ready.z+=.59;
  const seated=port.clone().addScaledVector(outward,internal?-.86:-.514);
  const p=pouch.clone().lerp(ready,align).addScaledVector(outward,1.94*bow(align));
  p.z-=1.85*bow(align);
  p.lerp(seated,feed);
  p.z-=push*(internal?.49:2.33);
  const q=localRot(c,rot(.37,side*(.4-.067*n),-.35)).slerp(rot(internal?0:.19,internal?-.21:0,0),align);
  q.slerp(rot(),feed);
  const gripOffset=internal?V(2.84,-2.36,1.17):V(2.91,-2.43,1.19);
  const grip=gripOffset.clone().applyQuaternion(q).add(p);
  const prepare=pouch.clone().add(gripOffset
    .applyQuaternion(localRot(c,rot(.37,side*(.4-.067*(n+1)),-.35))));
  const last=n===num-1;
  grip.lerp(last?hand:prepare,withdraw).addScaledVector(outward,bow(withdraw)*1.78);
  reach(hand,grip,ease(u,0,.134),V(side*1.68,-.69,-.32));
  if(f>.022&&f<.663)round(c,p,q,internal?.51:.781,internal?2.54:2.19);
}
function single(c,empty,check,travel,internal) {
  const {t}=c, pump=!!c.parts.pump;
  if(internal){
    const pull=hold(t,.11,.203,.79,.885);
    openBolt(c,pull*travel,.816*hold(t,.055,.116,.88,.945));
    const grip=check?hold(t,0,.06,.208,.346)+hold(t,.65,.786,.94,1)
      :hold(t,0,.056,.2,.292)+hold(t,.714,.791,.945,.995);
    handle(c,grip);
    if(check){
      c.look=hold(t,.225,.338,.663,.755);
      round(c,V(.44+.64*pull,8.58,1.85),rot(),.492,2.42);
    }
    else feed(c,phase(t,.205,.797),empty?looseCapacity[c.it.id]:2,true);
    return;
  }
  if(check){
    const gate=V(...(c.it.port||[0,6.86,.8])).add(V(2.81,-2.41,.38));
    const amount=hold(t,.118,.322,.665,.862);
    gate.z-=hold(t,.322,.474,.53,.686)*1.14;
    reach(c.lh,gate,amount,V(-2,-1.87,.14));
    const inside=V(...(c.it.port||[0,6.86,.8])).add(V(0,.582,-2.89+amount*1.27));
    round(c,inside,rot(),.772,2.19);
    c.look=hold(t,.311,.416,.605,.718);
    return;
  }
  const last=empty?.756:.947;
  feed(c,phase(t,.079,last),empty?looseCapacity[c.it.id]:2,false);
  if(empty&&t>last){
    const u=phase(t,last,1);
    if(pump){
      const offset=travel*hold(u,.122,.467,.536,.875);
      c.parts.pump.position.z+=offset;c.lh.z+=offset;
      openBolt(c,offset);
    }else rack(c,u,travel);
  }
}
function tilt(c,kind,check,empty){
  const {t,root,it}=c;
  const linked=kind==='belt',pistol=kind==='pistol',internal=kind==='internal',tube=kind==='tube';
  const w=hold(t,0,linked?.165:.214,linked?.869:.812,1);
  const inspect=check?hold(t,.267,.467,.579,.767):0;
  const turn=empty?hold(t,.713,.817,.899,.996):0;
  const lift=hold(t,.069,.302,.691,.86);
  const seat=check||tube||internal?0:hold(t,empty?.647:.828,empty?.67:.857,empty?.68:.863,empty?.708:.904);
  const bank=linked?(it.id==='s0_pkm'?.49:-.45):internal?1.03:tube?-2.13:pistol?-.235:-.342;
  const x=pistol?.138:linked?.093:tube?.118:.127;
  root.position.lerp(V(x+(linked?-.031:.028)*inspect,linked?1.257:tube?1.348:1.324,pistol?-.572:linked?-.459:-.483),w);
  root.position.y+=.023*lift+.014*seat-.013*turn;
  root.position.z+=.024*inspect-.015*seat;
  const pitch=linked?-.021:tube?.118:internal?.046:pistol?.215:.19;
  const yaw=linked?.312:pistol?.287:internal?.275:tube?.272:.267;
  const pitchTarget=pitch+.028*lift-.063*inspect+.035*seat;
  // Expose the feed side instead of letting the block hand cover the
  // entire belt in first person. Keep the receiver's final turn intact.
  const showBelt=linked&&!check&&globalThis.ars24New!==false
    ?hold(t,0,.19,empty?.659:.795,empty?.764:.91):0;
  const yawTarget=yaw+.111*inspect-.042*turn+(it.id==='s0_pkm'?.05:-.333)*showBelt;
  const rollTarget=bank+(linked?.21:-.113)*inspect+(tube?2.04:.56)*turn+(it.id==='s0_pkm'?-.04:.175)*showBelt;
  root.quaternion.slerp(rot(pitchTarget,yawTarget,rollTarget),w);
  // Keep the square wrist on the outside as the grip turns inside the palm.
  const grip=V(0,it.anchor[1],it.anchor[0]);
  const counter=rot(0,0,-rollTarget*w);
  c.rh.sub(grip).applyQuaternion(counter).add(grip);
  c.rh.x+=w*(pistol?.88:1.04)*Math.cos(rollTarget*w);
  c.rh.y-=w*(pistol?.88:1.04)*Math.sin(rollTarget*w);
  if(tube||internal){
    const fulcrum=V(0,it.support[1],it.support[0]);
    c.lh.sub(fulcrum).applyQuaternion(counter).add(fulcrum);
  }
}

export function service(c) {
  resetBelt(c.parts.belt);
  const check=c.action==='check',empty=c.action==='empty';
  const [,,,kind,rock,travel]=takes[c.it.id]||takes.m4a1_block2;
  c.shell.visible=false;
  c.look=0;
  if(empty&&looseCapacity[c.it.id])c.t=feeding(c.it).toOriginal(c.t);
  tilt(c,kind,check,empty);
  if(kind==='belt')return linked(c,empty,check,travel);
  if(kind==='internal'||kind==='tube')return single(c,empty,check,travel,kind==='internal');
  const end=empty?(kind==='manual'?.692:.757):1;
  change(c,phase(c.t,0,end),kind,rock,check);
  if(empty&&c.t>end){
    const u=phase(c.t,end,1);
    if(kind==='pistol'){
      const slide=travel*hold(u,.185,.496,.548,.68);
      openBolt(c,slide);
      const hand=V(-2.801,9.37,c.it.anchor[0]+slide-.4);
      reach(c.lh,hand,hold(u,.001,.176,.598,.956),V(-1.6,1.71,.249));
    }else rack(c,u,travel,kind==='manual');
  }
}
service.resetBelt=resetBelt;

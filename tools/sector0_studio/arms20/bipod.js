import * as T from 'three';

const v=(...args)=>new T.Vector3(...args);
const rot=(x,y,z)=>new T.Quaternion().setFromEuler(new T.Euler(x,y,z,'YXZ'));
const clamp=x=>Math.max(0,Math.min(x,1));
const ease=(a,b,t)=>{
  const u=clamp((t-a)/(b-a));
  return u*u*(3-2*u);
};
const weight={
  s0_m82:1.13,s0_m240b:1.13,s0_pkm:1.13,s0_rpk74:.92,svds:.92,
  s0_m249:1.01,awm_338:1.04,s0_m24:.98,s0_sv98:1
};
const strength={
  s0_m82:.039,s0_m240b:.017,s0_pkm:.018,s0_rpk74:.012,svds:.019,
  s0_m249:.013,awm_338:.028,s0_m24:.023,s0_sv98:.024
};
export function supportTime(it,action){
  return Math.round((action==='fold'?2.05:2.35)*(weight[it.id]??1)*100)/100;
}

// Compute soles from the actual mesh in each hinge's coordinate system.
// The painted end caps can be deeper than either the pivot path or the AABB.
function lowest(legs,s,anchor,angle){
  const q=rot(angle,0,0);
  return legs.map(({mesh,pivot})=>{
    const r=new T.Matrix4().makeRotationFromQuaternion(q.clone().multiply(mesh.quaternion)).elements;
    const p=mesh.geometry.attributes.position;
    let min=Infinity,at=0;
    for(let i=0;i<p.count;i++){
      const y=r[1]*p.getX(i)+r[5]*p.getY(i)+r[9]*p.getZ(i);
      if(y<min){min=y;at=i}
    }
    return v().fromBufferAttribute(p,at).applyQuaternion(mesh.quaternion)
      .add(pivot).sub(anchor).multiplyScalar(s).applyQuaternion(q);
  });
}

// The top plane never follows the animation. Both support and return sequences
// share the exact same contact pose as the independent supported-fire scene.
export function bipod(ctx){
  const {it,parts,root,lh,bench,action,t,sec,shots=[]}=ctx;
  const s=it.scale,[az,ay]=it.anchor,anchor=v(0,ay,az);
  const legs=['legL','legR'].map(name=>{
    const p=it.parts.find(p=>p.name===name);
    if(!p||!parts[name])throw new Error('Bipod missing: '+it.id+' '+name);
    return {
      mesh:parts[name],pivot:v(...p.pivot),tip:v(...p.tip),
      close:new T.Quaternion().fromArray(p.close).normalize(),
      open:new T.Quaternion().fromArray(p.open).normalize()
    };
  });
  for(const leg of legs)leg.mesh.quaternion.copy(leg.open);
  const point=v(.245,1.61-(it.display[0]-ay)*s,-.433);
  const soles=lowest(legs,s,anchor,0);
  const base=soles[0].clone().lerp(soles[1],.5);
  bench.visible=true;
  bench.position.copy(point).add(base);
  // Most of the ledge projects beyond the support, allowing room for the wrist.
  bench.position.z-=.108;
  bench.scale.set(Math.max(.86,Math.abs(soles[1].x-soles[0].x)+.53),bench.position.y,.34);
  const firing=action==='restfire',fold=action==='fold';
  const p=firing?1:clamp(fold?1-t:t);
  const handle=ease(.01,.265,p), present=ease(.585,.865,p);
  // On pickup, lift first, close both legs together and only then return the
  // palm to its normal grip. On placement the left leg leads the right one.
  const touch=fold?ease(.786,.992,p):ease(.74,.924,p);
  const locked=fold?ease(.223,.263,p)*(1-ease(.263,.302,p))
                   :ease(.605,.665,p)*(1-ease(.665,.728,p));
  const grasp=fold?ease(.06,.232,p)*(1-ease(.65,.847,p))
                  :ease(.088,.264,p)*(1-ease(.636,.831,p));
  const swing=fold?ease(.291,.601,p):ease(.27,.613,p);
  const trail=fold?ease(.302,.613,p):ease(.298,.633,p);
  const left=legs[0];
  const reach=(az-left.pivot.z)*s;
  const far=clamp((reach-.51)/.28);
  const mass=weight[it.id]??1;
  ctx.aim=ease(.673,.955,p);

  // Recoil is a rotation about the line of contact, not a second hand-held
  // translation. Re-project the sole height as the end cap rolls on its edge.
  let kick=0;
  if(firing){
    for(const shot of shots){
      const d=(sec-shot)/mass;
      if(d<0||d>.47)continue;
      kick+=(strength[it.id]??.018)*ease(0,.026,d)*Math.exp(-Math.max(0,d-.026)*12)
          *Math.cos(Math.max(0,d-.026)*16)*(1-ease(.31,.47,d));
    }
  }else if(!fold&&p>.924){
    const d=(p-.924)/.076;
    kick=-.006*Math.sin(Math.PI*d)**2;
  }
  if(kick!==0){
    const rolled=lowest(legs,s,anchor,kick);
    const center=base.clone().applyQuaternion(rot(kick,0,0));
    point.z+=base.z-center.z;
    point.y+=base.y-.5*(rolled[0].y+rolled[1].y);
  }

  // Draw the hinges into arm's reach before release. Far forward mounts need
  // a deeper sweep across the torso than the short fore-end models.
  const lift=ease(.04,.31,p)*(1-touch);
  const work=v(.186+.047*far,1.343+.012*mass,-.339+.059*far);
  work.y+=.019*swing-.007*locked;
  if(fold)work.z+=.021*grasp;
  const turn=rot(.178-.052*far+.024*swing,.445+.35*far,-.204+.066*swing);
  root.position.lerp(work,handle).lerp(point,present);
  root.position.y+=lift*(.017+.051*present);
  root.quaternion.slerp(turn,handle).slerp(rot(kick,0,0),present);
  for(const [i,leg] of legs.entries()){
    const f=(i?trail:swing)+locked*(fold?-.006:.009);
    leg.mesh.quaternion.copy(leg.close).slerp(leg.open,f);
  }

  // Follow the moving left strut, using an outward arc to clear the fore-end
  // when the hand releases. Endpoints keep the model's original support grip.
  const span=left.tip.clone().sub(left.pivot);
  const contact=span.multiplyScalar(.32-.09*far).applyQuaternion(left.mesh.quaternion).add(left.pivot);
  const target=contact.clone().add(v(-.063/s,-.014/s,.013/s));
  lh.lerp(target,grasp);
  const clear=4*grasp*(1-grasp);
  lh.x-=.054/s*clear;
  lh.y-=.036/s*clear;
  ctx.lookAt=contact.sub(anchor).multiplyScalar(s).applyQuaternion(root.quaternion).add(root.position);
}

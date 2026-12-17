import * as T from 'three';

// Each studio round consists of four rigid cuboids. The fifth cuboid
// between adjacent rounds is a separate link. Keep the supplied atlas.
const V=(...a)=>new T.Vector3(...a);
const buffers=new WeakMap();
const cube=24, stride=5*cube, capacity=24, pitch=.491;
const ease=(t,a,b)=>{
  const u=Math.max(0,Math.min(1,(t-a)/(b-a)));
  return u*u*(3-2*u);
};
const envelope=(t,a,b,c,d)=>ease(t,a,b)-ease(t,c,d);

function makeBuffer(source){
  if(!source?.index||source.attributes.position.count!==44*cube)return null;
  const mesh=new T.BufferGeometry();
  const indices=[],origin=new Float32Array(stride*3);
  for(const name of ['position','normal','uv']){
    const attr=source.attributes[name],k=attr.itemSize;
    const dst=new Float32Array(stride*k*capacity);
    for(let i=0;i<capacity;i++){
      dst.set(attr.array.subarray(0,stride*k),stride*k*i);
    }
    if(name==='position'){
      // Recenter only the small connector. The first round is already
      // centered at the box socket in the original pivot-relative mesh.
      origin.set(dst.subarray(0,stride*k));
      for(let j=0;j<2;j++){
        let lo=Infinity,hi=-Infinity;
        for(let v=cube*4;v<stride;v++){
          const x=origin[v*3+j];lo=Math.min(lo,x);hi=Math.max(hi,x);
        }
        for(let v=cube*4;v<stride;v++)origin[v*3+j]-=(lo+hi)*.5;
      }
    }
    const out=new T.BufferAttribute(dst,k);
    if(name!=='uv')out.setUsage(T.DynamicDrawUsage);
    mesh.setAttribute(name,out);
  }
  for(let i=0;i<capacity;i++){
    for(let j=0;j<180;j++)indices.push(i*stride+source.index.array[j]);
  }
  mesh.setIndex(indices);
  mesh.boundingSphere=new T.Sphere(V(),14);
  return {source,mesh,origin,normals:source.attributes.normal.array};
}

export function resetBelt(node){
  const cache=buffers.get(node);
  if(cache&&node.geometry===cache.mesh)node.geometry=cache.source;
}

// Each step is measured by chord length. This keeps round spacing
// constant even in sharply curved sections, without stretching the brass.
function samples(controls){
  const spline=new T.CatmullRomCurve3(controls,false,'centripetal');
  const pts=spline.getPoints(90), chain=[pts[0]];
  let at=1;
  while(at<pts.length&&chain.length<capacity){
    const last=chain[chain.length-1];
    if(pts[at].distanceToSquared(last)<pitch*pitch){at++;continue}
    const from=pts[at-1],axis=pts[at].clone().sub(from);
    const d=from.clone().sub(last),k=d.dot(axis),m=axis.lengthSq();
    const root=(-k+Math.sqrt(Math.max(0,k*k-m*(d.lengthSq()-pitch*pitch))))/m;
    chain.push(from.clone().addScaledVector(axis,Math.min(1,root)));
  }
  return chain;
}

function bend(node,chain){
  let cache=buffers.get(node);
  if(!cache){
    cache=makeBuffer(node.geometry);
    if(!cache)return;
    buffers.set(node,cache);
  }
  const {mesh,origin,normals}=cache;
  node.geometry=mesh;
  const {position,normal}=mesh.attributes;
  const v=V(),mid=V(),q=new T.Quaternion(),offset=V(),axis=V(0,-1,0);
  for(let i=0;i<chain.length;i++){
    const a=chain[i],b=chain[i+1];
    const tangent=offset.subVectors(b||a,chain[i-1]||a).normalize();
    q.setFromAxisAngle(V(0,0,1),Math.atan2(tangent.x,-tangent.y));
    const roll=Math.asin(Math.max(-1,Math.min(1,tangent.z)));
    q.multiply(new T.Quaternion().setFromAxisAngle(V(1,0,0),-roll));
    if(b)mid.lerpVectors(a,b,.5);
    for(let k=0;k<(b?stride:cube*4);k++){
      if(k===cube*4)q.setFromUnitVectors(axis,offset.subVectors(b,a).normalize());
      const j=i*stride+k;
      v.fromArray(origin,3*k).applyQuaternion(q).add(k<cube*4?a:mid);
      position.setXYZ(j,v.x,v.y,v.z);
      v.fromArray(normals,3*k).applyQuaternion(q);
      normal.setXYZ(j,v.x,v.y,v.z);
    }
  }
  position.needsUpdate=true;normal.needsUpdate=true;
  mesh.setDrawRange(0,chain.length*180-36);
}

// Feed one pitch under the cover per shot. Both end points are hidden.
// Sample against clip time to keep stepping backwards deterministic.
export function liveBelt(c,t,d,stride){
  const node=c.parts.belt,b=c.it.parts.find(p=>p.name==='belt');
  const h=b.bounds[4]-.2175-b.pivot[1],edge=Math.abs(b.pivot[0]);
  const sign=c.it.id==='s0_pkm'?1:-1;
  const at=(x,y,z=0)=>V(sign*x,y,z);
  const step=d<.076?ease(d,.006,.076):0;
  const kick=Math.sin(Math.max(0,d-.01)*44)*Math.exp(-14*d);
  const sway=.21*kick+.097*stride*Math.sin(t*12-.3);
  const twist=.089*stride*Math.cos(t*12)+.086*kick;
  bend(node,samples([at(-edge-.43-step*pitch,h),at(-edge+.71,h),at(0,h),
    at(.72+sway*.37,h*.75,twist*.42),at(1.009+sway,h*.5,twist),
    at(.72+sway*.42,h*.25,twist*.47),V(),at(-.11,-1)]));
}

// The leading round is the moving constraint. The free span lags
// behind it and the excess length disappears inside the supply box.
// Everything is evaluated at absolute clip time for reversible scrubbing.
export function articulatedBelt(c,t,empty){
  const node=c.parts.belt,mag=c.parts.mag;
  const belt=c.it.parts.find(p=>p.name==='belt');
  const box=c.it.parts.find(p=>p.name==='mag');
  const pkm=c.it.id==='s0_pkm',side=pkm?1:-1;
  const pivot=V(...belt.pivot);
  const top=({s0_pkm:9.94,s0_m249:10.17,s0_m240b:10.38})[c.it.id];
  const h=top-pivot.y,edge=Math.abs(pivot.x);
  const inside=empty?0:1-ease(t,.203,.250);
  const place=ease(t,.713,.773);
  const press=envelope(t,.763,.778,.784,.813);
  const remove=empty?0:1-ease(t,.245,.301);
  const rise=ease(t,.640,.715);
  const airborne=empty?0:envelope(t,.198,.240,.244,.301);
  const high=envelope(t,.645,.704,.712,.773)+airborne;
  const amount=remove+rise, seated=inside+place;
  const open=envelope(t,.084,.162,.810,.898);
  const wave=Math.sin((t-.23)*35)*envelope(t,.282,.346,.561,.666);
  const trail=envelope(t,.650,.711,.742,.805)+airborne;
  const hang=.19*wave+.2*trail;
  const at=(x,y,z=0)=>V(side*x,y,z);
  const start=at(2.97+.16*wave,-.66+.22*wave,.22);
  const up=at(pkm?4.07:4.67,h+(pkm?1.99:2.43),.38);
  const dock=at(-edge-.43,h-.10*press,0);
  const head=start.lerp(up,amount).lerp(dock,seated);
  const neck=at(3.00+.23*wave,.12,.27)
    .lerp(at(2.77,h+1.06,.32),amount)
    .lerp(at(-edge+.79,h-.06*press,0),seated);
  const corner=at(2.68+.21*wave,.80,.24)
    .lerp(at(1.48,h-.21,.31),amount)
    .lerp(at(.25+.43*trail,h-.02,.02),seated);
  const shoulder=at(1.89+hang,1.19,.15)
    .lerp(at(.93+.22*trail,h*.51,.18),amount)
    .lerp(at(.88+.47*trail,h-.69,.05),seated);
  const lower=at(1.02+hang,.98,.12)
    .lerp(at(.83+.31*trail,h*.28,.13),amount)
    .lerp(at(1.15+.28*trail,h*.46,.07),seated);
  const root=at(.42,.52,.06).lerp(at(.78,.68,.04),amount);
  const nodes=[head,neck,corner,shoulder,lower,root,V(),at(-.11,-1)];
  // When the lid is closed, let the visible arc match the original
  // silhouette. The hidden lead runs under the lid, not through the hand.
  if(seated>.999){
    const dy=belt.bounds[4]-.2175-pivot.y;
    const rest=[at(-edge-.43,dy),at(-edge+.71,dy),at(0,dy),
      at(.72,dy*.75),at(1.009,dy*.5),at(.72,dy*.25)];
    for(let i=0;i<rest.length;i++)nodes[i].lerp(rest[i],1-open);
  }
  const chain=samples(nodes);
  node.position.copy(pivot).sub(V(...box.pivot)).applyQuaternion(mag.quaternion).add(mag.position);
  node.quaternion.copy(mag.quaternion);
  bend(node,chain);
  const target=head.clone().add(pkm?at(5.42+.20*high,1.10-.16*press,-.46)
    :at(4.44-.32*seated,1.27+.79*seated-.16*press,-.15));
  return target.applyQuaternion(node.quaternion).add(node.position);
}

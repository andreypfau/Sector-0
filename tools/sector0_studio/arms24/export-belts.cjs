// Called by import-belts.py. Keep pack.cjs unchanged for the other 18 weapons.
const fs=require('node:fs'),path=require('node:path'),A=require('node:assert/strict');
const out=path.resolve(process.argv[2]);
process.chdir(__dirname);
const modules=process.env.SECTOR0_MODULES;
const T=require(modules+'/three');
const src=require(modules+'/esbuild').buildSync({
  stdin:{contents:"export * from './motion.js';export * from './belt.js'",resolveDir:process.cwd()},
  bundle:true,external:['three'],format:'cjs',write:false
}).outputFiles[0].text;
const mod={exports:{}};
new Function('module','exports','require',src)(mod,mod.exports,()=>T);
const {timeline,solve,V,Q,liveBelt}=mod.exports;
const db={...require('./avatar.json'),moves:require('./moves.json')};
const all=require('./allitems.json'),index=require('../arms20/export20/index.json');
const capacity=24;
globalThis.ars24New=true;
function init(it){
  const root=new T.Group(),model=new T.Group(),parts={},bench=new T.Group(),shell=new T.Group();
  root.add(model);model.add(shell);
  for(const p of it.parts){
    const g=new T.BufferGeometry();
    function decode(name,type){return new type(Uint8Array.from(Buffer.from(p[name],'base64')).buffer)}
    g.setAttribute('position',new T.BufferAttribute(decode('p',Float32Array),3));
    g.setAttribute('uv',new T.BufferAttribute(decode('u',Float32Array),2));
    g.setIndex(new T.BufferAttribute(decode('i',Uint16Array),1));
    g.translate(...p.pivot.map(x=>-x));g.computeVertexNormals();
    const obj=parts[p.name]=new T.Mesh(g);
    obj.position.fromArray(p.pivot);model.add(obj);
  }
  return {it,root,model,parts,bench,shell};
}

// The original renderer draws a chain of rigid cuboids. Recover their frames
// from the actual deformed mesh rather than maintaining a second curve solver.
function beltPose({it,parts},skipHead=false){
  const node=parts.belt,{drawRange,attributes:{position,normal}}=node.geometry;
  const n=(drawRange.count+36)/180;
  A(Number.isInteger(n)&&n>=2&&n+Number(skipHead)<=capacity);
  const local=p=>p.applyQuaternion(node.quaternion).add(node.position)
    .sub(V(0,it.anchor[1],it.anchor[0])).multiplyScalar(it.scale);
  const result=[];
  for(let i=0;i<n;i++){
    const j=i*120;
    const axis=k=>V().fromBufferAttribute(normal,j+k).normalize();
    const q=Q().setFromRotationMatrix(new T.Matrix4().makeBasis(axis(0),axis(8),axis(16))).normalize();
    const center=V();
    for(let k=0;k<24;k++)center.add(V().fromBufferAttribute(position,j+k));
    result.push({p:local(center.multiplyScalar(1/24)),q:q.premultiply(node.quaternion),show:node.visible});
  }
  // Recover the consumed link at the hidden end on the next shot, not by
  // interpolating every visible round backward at 76 ms.
  if(skipHead)result.unshift({...result[0],show:false});
  while(result.length<capacity)result.push({...result.at(-1),show:false});
  return result;
}
const measure=o=>[...o.position.toArray(),...o.quaternion.toArray(),...o.scale.toArray(),+o.visible];
for(const id of ['s0_pkm','s0_m249','s0_m240b']){
  const it=all[id],entry=index.models.find(x=>x.id===id);
  A.deepEqual(it,require('../arms20/export20/'+entry.folder+'/model.json'));
  const state=init(it),{root,parts,bench,shell}=state;
  const folder=path.join(out,id);
  fs.mkdirSync(folder,{recursive:true});
  A.deepEqual(entry.tracks.slice(25),Object.keys(parts));
  const idle=timeline(db,it,'idle');
  solve(db,state,idle,0);liveBelt(state,0,0,0);
  const bind=beltPose(state),links=[];
  fs.writeFileSync(path.join(folder,'bind.json'),JSON.stringify(bind.map(({p,q,show})=>[...p.toArray(),...q.toArray(),+show])));
  function writeFrame(poses){
    poses.forEach(({p,q,show},i)=>{
      const delta=q.clone().multiply(bind[i].q.clone().invert()).normalize();
      const xyz=p.clone().sub(bind[i].p.clone().applyQuaternion(delta));
      links.push(...xyz.toArray(),...delta.toArray(),+show);
    });
  }
  writeFrame(bind);
  for(const action of ['empty','reload']){
    const rec=entry.clips.find(c=>c.name===action),clip=timeline(db,it,action);
    A.equal(clip.duration,rec.duration);
    const data=new Float32Array(rec.stride*rec.frames);
    for(let i=0;i<rec.frames;i++){
      const frame=solve(db,state,clip,i*clip.duration/(rec.frames-1)),row=[];
      for(const b of frame.joints)row.push(...b.p.toArray(),...b.q.toArray(),b.s,b.s,b.s,1);
      row.push(...measure(root),...frame.eye.toArray(),...frame.eyeQ.toArray(),1,1,1,1,...measure(bench),...measure(shell));
      for(const part of Object.values(parts))row.push(...measure(part));
      row.push(frame.fov,frame.look,frame.aim);
      A.equal(row.length,rec.stride);A(row.every(Number.isFinite));
      data.set(row,i*rec.stride);
      writeFrame(beltPose(state));
    }
    fs.writeFileSync(path.join(folder,rec.file),Buffer.from(data.buffer));
  }
  solve(db,state,idle,0);
  for(let frame=0;frame<=12;frame++){
    liveBelt(state,frame/100,frame/100,0);
    writeFrame(beltPose(state,frame>=8));
  }
  A(links.every(Number.isFinite));
  fs.writeFileSync(path.join(folder,'belt.bin'),Buffer.from(Float32Array.from(links).buffer));
}

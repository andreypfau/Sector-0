// Continuous kinematic QA for all clips, using the same data and solver as the UI.
const fs=require('node:fs'),A=require('node:assert/strict'), crypto=require('node:crypto');
process.chdir(__dirname);
const modules=process.env.SECTOR0_MODULES,T=require(modules+'/three');
const src=require(modules+'/esbuild').buildSync({stdin:{contents:"export * from './motion.js';export * from './events.js'",resolveDir:process.cwd()},bundle:true,external:['three'],format:'cjs',write:false}).outputFiles[0].text;
const mod={exports:{}};
new Function('module','exports','require',src)(mod,mod.exports,()=>T);
const {catalog,timeline,solve,V,cueList}=mod.exports;
const db={...require('./avatar.json'),items:Object.values(require('./allitems.json')),moves:require('./moves.json')};
const fps=+(process.env.FPS||60),rows=[],failures=[],dupes=[],counts={},hidden={},partMoves={};
let frames=0,nShots=0;
const finite=x=>Number.isFinite(x);
const xyz=q=>finite(q.x)&&finite(q.y)&&finite(q.z)&&(q.w==null||finite(q.w)&&Math.abs(q.lengthSq()-1)<.0001);
function init(it){
 const root=new T.Group(),model=new T.Group(),parts={},bench=new T.Group(),shell=new T.Group();
 root.add(model);model.add(shell);
 for(const p of it.parts){
  const geo=new T.BufferGeometry();
  geo.setAttribute('position',new T.BufferAttribute(new Float32Array(Uint8Array.from(Buffer.from(p.p,'base64')).buffer),3));
  geo.translate(...p.pivot.map(x=>-x));
  const obj=parts[p.name]=new T.Mesh(geo);
  obj.position.fromArray(p.pivot);model.add(obj);
 }
 return {it,root,model,parts,bench,shell};
}

const dir='export20';
const makeDir=folder=>fs.mkdirSync(folder,{recursive:true});
const save=(name,data)=>fs.writeFileSync(dir+'/'+name,JSON.stringify(data,null,2));
makeDir(dir);makeDir(dir+'/src');makeDir(dir+'/sounds');
for(const f of ['events.js','motion.js','bipod.js','service.js','render.js','scene.js','app.js'])fs.copyFileSync(f,dir+'/src/'+f);
const data=JSON.parse(require('zlib').gunzipSync(Buffer.from(fs.readFileSync('../../outputs/Arsenal-20.html','utf8').match(/octet-stream">([^<]+)<\/script>/)[1],'base64')));
for(let [k,d] of Object.entries(data.sound))fs.writeFileSync(dir+'/sounds/'+k+'.ogg',Buffer.from(d,'base64'));
save('actor.json',{body:data.body,rest:data.rest});fs.copyFileSync('moves.json',dir+'/src/moves.json');
fs.copyFileSync(modules+'/three/LICENSE',dir+'/src/three-LICENSE.txt');
const index={version:20,format:'translation xyz + quaternion xyzw + scale xyz + visible',bones:require('./bones.json'),models:[]};
let exact=0,under=0,when=null,shifts=0,loaded=0;
for(const it of data.items){
 const state=init(it),{model,root,parts,bench,shell}=state;
 const folder='items/'+it.id;makeDir(dir+'/'+folder);
 fs.writeFileSync(dir+'/'+folder+'/model.json',JSON.stringify(it));
 const entries=[],names=[...index.bones,'weapon','camera','bench','shell',...Object.keys(parts)];
 index.models.push({id:it.id,title:it.title,category:it.category,folder,tracks:names,clips:entries});
 function measure(o){return [...o.position.toArray(),...o.quaternion.toArray(),...o.scale.toArray(),+o.visible]}
 for(let [category,labels] of catalog(it))for(let [name,label] of Object.entries(labels)){
  const clip=timeline(db,it,name),n=Math.ceil(clip.duration*60),stride=names.length*11+3;
  const blob=new Float32Array(stride*(n+1)),cues=cueList(it,clip);
  const rec={name,label,category,duration:clip.duration,frames:n+1,stride,shots:clip.shots,cues,file:name+'.f32'};
  entries.push(rec);
  for(const [t,k] of cues){A(t>=0&&t<=clip.duration);A(!k||data.sound[k],k)}
  for(let i=0;i<=n;i++){
   const k=solve(db,state,clip,i*clip.duration/n),j=k.joints;
   const row=[];
   for(let b of j)row.push(...b.p.toArray(),...b.q.toArray(),b.s,b.s,b.s,1);
   row.push(...measure(root),...k.eye.toArray(),...k.eyeQ.toArray(),1,1,1,1,...measure(bench),...measure(shell));
   for(let p of Object.values(parts))row.push(...measure(p));
   row.push(k.fov,k.look,k.aim);A.equal(row.length,stride);A(row.every(Number.isFinite));
   blob.set(row,i*stride);
   if(bench.visible){
     const x=bench.position.x,y=bench.position.y,z=bench.position.z;
     for(let [id,m] of Object.entries(parts)){
       const attr=m.geometry.attributes.position,pt=V(),leg=id==='legL'||id==='legR';
       let min=Infinity;
       for(let v=0;v<attr.count;v++){
        pt.fromBufferAttribute(attr,v).applyMatrix4(m.matrixWorld);
        if(Math.abs(x-pt.x)>bench.scale.x*.5||Math.abs(z-pt.z)>bench.scale.z*.5)continue;
        min=Math.min(min,pt.y-y);
       }
       if(min<-.001&&name==='deploy'&&i%7===0)console.log(it.id,name,i/n,id,min);
       if(min<under){under=min;when=[it.id,name,i/n,id]}
       if(leg&&k.action==='restfire'){
         loaded++;exact=Math.max(exact,Math.abs(min));
       }
     }
   }
   frames++;
  }
  fs.writeFileSync(dir+'/'+folder+'/'+rec.file,Buffer.from(blob.buffer));
 }
}
save('index.json',index);
console.log({weapons:index.models.length,scenes:index.models.flatMap(x=>x.clips).length,frames,loaded,exact,under,when});
A(exact<1e-4);A(under>-.001);

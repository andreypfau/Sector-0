const fs=require('fs'),path=require('path'),zlib=require('zlib');
process.chdir(__dirname);
const mod=process.env.SECTOR0_MODULES,T=require(mod+'/three');
const {buildSync}=require(mod+'/esbuild'), game=process.env.SECTOR0_SOUNDS+'/';
const read=f=>fs.readFileSync(f,'utf8').replace(/^\uFEFF/,''),load=f=>JSON.parse(read(f));
const v=(...a)=>new T.Vector3(...a),items=load('./allitems.json');
const list=['s0_pkm','s0_m249','s0_m240b','s0_rpk74','s0_sv98','s0_m24','awm_338','s0_m82','svds','ak12_2023','s0_ember','s0_cinder','m4a1_block2','s0_ochre','s0_dune','s0_slate','s0_rift','s0_taiga','s0_nocturne','s0_storm','glock17','deagle_50'];
const models=list.map(id=>items[id]);
for(let it of models){
 let min=Infinity,tip;it.back=-Infinity;
 for(let p of it.parts){
  const xyz=new Float32Array(Uint8Array.from(Buffer.from(p.p,'base64')).buffer);
  const a=v(Infinity,Infinity,Infinity),b=v(-Infinity,-Infinity,-Infinity);
  for(let j=0;j<xyz.length;j+=3){let x=v().fromArray(xyz,j);a.min(x);b.max(x)}
  p.bounds=[...a.toArray(),...b.toArray()];it.back=Math.max(it.back,b.z);
  if(!p.name.startsWith('leg')&&min>a.z){min=a.z;tip=xyz}
  if(!p.pivot||!p.bounds.every(Number.isFinite))throw Error('Missing data '+it.id+' '+p.name);
 }
 let h=[];for(let j=0;j<tip.length;j+=3)if(tip[j+2]<min+.11)h.push(tip[j+1]);
 it.muzzle=[0,(Math.min(...h)+Math.max(...h))*.5,min];if(it.id==='s0_rift')it.muzzle=[0,8.704,-24.319]; // The tube cap extends beyond the upper muzzle.
 it.bipod=it.parts.some(p=>p.name==='legL');
 console.log(it.title,it.muzzle.map(x=>+x.toFixed(2)),it.back.toFixed(1),it.parts.map(p=>p.name).join(' '));
}
fs.writeFileSync('allitems.json',JSON.stringify(items));const sound={};
for(const [id,file] of Object.entries({ak:'ak12_2023/shot',wood:'s0_ember/shot',ar:'tarkov_m4_shot_1p_1',ar2:'tarkov_m4_shot_1p_2',rifle:'svds_shot_1p',bolt:'awm_shot_1p',glock:'glock17_shot_1p',eagle:'deagle_shot_1p',sg:'tarkov_art09/shotgun_shot_1p_1',sg2:'tarkov_art09/shotgun_shot_1p_2',heavy:'ak12_shot_near_3',heavy2:'m4a1_shot_near_2',clack:'bolt_clack_1',release:'tarkov_art09/gen_mag_release',out:'tarkov_art09/gen_mag_out',seat:'tarkov_art09/gen_mag_in',back:'tarkov_art09/aiax_bolt_out',close:'tarkov_art09/aiax_bolt_in',in1:'tarkov_art09/mr133_shell_in1',in2:'tarkov_art09/mr133_shell_in2',pump1:'tarkov_art09/moss500_pump_out',pump2:'tarkov_art09/moss500_pump_in',lock:'tarkov_art09/gen_mag_shaftlock',slide:'tarkov_art09/ak74_slider_up'})){
 let p=game+file+'.ogg';
 sound[id]=fs.readFileSync(p).toString('base64')
}
const db={...load('./avatar.json'),items:models,moves:load('moves.json'),sound};
const blob=zlib.gzipSync(Buffer.from(JSON.stringify(db)),{level:6}).toString('base64');
if(process.argv.includes('--data'))return;
const js=buildSync({entryPoints:['app.js'],nodePaths:[mod],bundle:true,minify:true,write:false,legalComments:'none',target:'es2022'}).outputFiles[0].text;
let html=read('index.html').replace('@@DATA@@',()=>blob).replace('@@JS@@',()=>('/* Three.js\n'+read(mod+'/three/LICENSE')+'*/\n'+js.replaceAll('</script','<\\/script')));
fs.writeFileSync('../../outputs/Arsenal-20.html',html);
console.log('Bytes:',Buffer.byteLength(html));

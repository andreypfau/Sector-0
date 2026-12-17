import * as T from 'three';
import {bipod,supportTime} from './bipod.js';
import {service,serviceTime} from './service.js';
export const V=(...a)=>new T.Vector3(...a),Q=()=>new T.Quaternion(),E=(x,y,z)=>Q().setFromEuler(new T.Euler(x,y,z,'YXZ'));
export const clamp=(x,a=0,b=1)=>Math.max(a,Math.min(x,b)), ease=(a,b,t)=>{let x=clamp((t-a)/(b-a));return x*x*(3-2*x)};
const gate=(x,a,b,c,d)=>ease(a,b,x)*(1-ease(c,d,x)),P=Math.PI,sin=Math.sin;
// Kimodo-SOMA-RP-v1.2 torso trajectories [yaw, pitch, roll, dz, dy] extracted from bash_rifle_02 & bash_pistol_01
const BASH_RIFLE=[[0,0,0,0,0],[.0419,.0215,.0429,.0064,-.0033],[.2137,.0714,.1331,.0189,-.0084],[.5104,.1391,.1819,.0289,-.008],[.6366,.1945,.1168,.0337,-.0083],[.2911,.2601,-.0211,.051,-.014],[-.3203,.3077,-.0908,.0653,-.0226],[-.7985,.3156,-.0855,.0604,-.0361],[-1.1662,.3182,-.127,.0528,-.0371],[-1.3107,.3238,-.1524,.0551,-.0313],[-1.2491,.3163,-.1424,.0596,-.0324],[-1.0506,.3041,-.1531,.0639,-.0356],[-.7541,.2933,-.1685,.0675,-.0319],[-.4185,.2672,-.1642,.0644,-.0241],[-.11,.1895,-.0857,.0436,-.012],[.0267,.0546,-.0029,.0098,-.0013],[0,0,0,0,0]];
const BASH_PISTOL=[[0,0,0,0,0],[-.0823,.0057,.0213,.0028,-.0074],[-.2709,.0172,.029,.0079,-.0177],[-.5724,.0168,-.0193,.007,-.0314],[-.8471,.0008,-.0807,-.0025,-.0471],[-.8055,-.0202,.0135,-.0164,-.0653],[-.3566,-.038,.1722,-.0351,-.0764],[.2313,-.0426,.2145,-.0455,-.0948],[.6595,-.0354,.2241,-.046,-.1166],[.7722,-.0112,.1366,-.0472,-.125],[.7492,-.0028,.1308,-.0528,-.1307],[.659,-.0354,.1482,-.0649,-.1243],[.4835,-.0897,.0898,-.0799,-.1061],[.2803,-.1383,-.0217,-.0927,-.0737],[.1124,-.1333,-.0711,-.0857,-.034],[.0197,-.0512,-.0313,-.0332,-.0058],[0,0,0,0,0]];
function sampleKimodo(tbl,t){
 const u=clamp(t)*(tbl.length-1),i=Math.min(tbl.length-2,Math.floor(u)),f=u-i,a=tbl[i],b=tbl[i+1];
 return [a[0]+(b[0]-a[0])*f,a[1]+(b[1]-a[1])*f,a[2]+(b[2]-a[2])*f,a[3]+(b[3]-a[3])*f,a[4]+(b[4]-a[4])*f];
}
const weapons={
 // cadence in the preview, angular impulse, weight, feed capacity for demo, sound reference
 s0_pkm:[.102,.067,1.31,100,'heavy'],s0_m249:[.078,.045,1.14,100,'heavy2'],s0_m240b:[.092,.071,1.38,100,'rifle'],s0_rpk74:[.11,.042,1.07,45,'wood'],
 s0_sv98:[1.6,.118,1.14,10,'bolt'],s0_m24:[1.46,.104,1.06,5,'rifle'],awm_338:[1.78,.145,1.22,5,'bolt'],s0_m82:[.82,.181,1.52,10,'bolt'],svds:[.39,.097,1.09,10,'rifle'],
 ak12_2023:[.095,.055,1,30,'ak'],s0_ember:[.103,.064,.97,30,'wood'],s0_cinder:[.084,.049,.85,30,'ar2'],m4a1_block2:[.081,.047,.94,30,'ar'],
 s0_ochre:[.105,.085,1.08,20,'rifle'],s0_dune:[.097,.075,1.03,20,'heavy2'],s0_slate:[.093,.068,1.01,30,'heavy'],
 s0_rift:[1.02,.148,1.04,8,'sg'],s0_taiga:[.48,.126,1.035,5,'sg2'],s0_nocturne:[.39,.117,.99,7,'sg'],s0_storm:[.35,.122,1.1,8,'sg2'],
 glock17:[.245,.108,.65,17,'glock'],deagle_50:[.43,.197,.84,7,'eagle']
};
export function profile(it){
 const [step,kick,mass,cap,sfx]=weapons[it.id],pump=it.id==='s0_rift',manual=['s0_sv98','s0_m24','awm_338'].includes(it.id),pistol=it.category==='Пистолеты',scope=it.category==='Снайперские',heavy=it.category==='Пулемёты',shotgun=it.category==='Дробовики',auto=step<.18;
 const kind=pistol?'pistol':scope?'scope':heavy?'heavy':shotgun?'shotgun':it.family==='ak'?'ak':'ar';
 const text=pump?'Подвижное цевьё':manual?'Продольно-скользящий затвор':it.id==='s0_m82'?'Тяжёлый самозарядный профиль':it.id==='svds'?'Самозарядная винтовка':heavy&&it.id!=='s0_rpk74'?'Лента и откидная крышка':pistol?'Кожух-затвор':it.id==='s0_storm'?'Съёмный магазин':shotgun?'Поштучное снаряжение':['s0_ember','ak12_2023','s0_rpk74','s0_slate'].includes(it.id)?'Магазин с передним зацепом':'Прямой магазин';
 return {step,kick,mass,cap,sfx,pump,manual,pistol,scope,heavy,shotgun,auto,kind,text};
}
export function catalog(it){
 const p=profile(it),box=it.parts.some(x=>x.name==='mag'),belt=it.parts.some(x=>x.name==='lid');
 return [
 ['Стрельба',{fire:'Один выстрел',burst:p.auto?'Очередь':'Серия выстрелов',aimfire:'Огонь в прицеле',movefire:'Огонь на ходу',...(p.manual||p.pump?{cycle:p.pump?'Движение цевья':'Передёрнуть затвор'}:{}),...(p.pistol?{last:'Последний патрон'}:{})}],
 ...(it.bipod?[['Сошки',{deploy:'Разложить',restfire:'Огонь с сошек',fold:'Сложить',support:'Полный цикл'}]]:[]),
 ['Обращение',{check:belt?'Проверить ленту':box?'Проверить магазин':'Проверить патроны',reload:belt?'Сменить короб':box?'Сменить магазин':'Дозарядить',empty:'Полная перезарядка',inspect:'Осмотр',bash:'Удар прикладом',swap:'Смена плеча',draw:'Достать',stow:'Убрать'}],
 ['Стойка',{idle:'На месте',focus:'Прицеливание',wall:'У стены',lean:'Наклоны Q / E',aimlean:'Наклоны в прицеле',brace:'Приседание'}],
 ['Движение',{walk:'Шаг',sprint:'Бег',adswalk:'Шаг в прицеле',strafe:'Боковой шаг',jump:'Прыжок',roll:'Перекат'}],
 ['Паркур',{mantle:'Подъём на блок',climb:'Два блока',vault:'Через блок'}],
 ['Связки',{rush:'Бег → огонь от бедра',chain:'Бег → прицел → огонь'}]];
}
function track(db,p,name){const table=db.moves[name];return table&&(table[p.kind]||table[p.scope||p.heavy?'scope':'ak']||Object.values(table)[0])}
export function timeline(db,it,name){
 const p=profile(it),{mass,manual,pump,step,auto}=p;
 const phase=track(db,p,name);
 let duration=phase?.duration||({inspect:3.26*mass**.42,bash:.48,swap:.56*mass**.55,stow:.76*mass**.67,draw:.84*mass**.72,idle:3.6,focus:2.14,cycle:step+.3})[name]||2.3;
 if(['check','reload','empty'].includes(name))duration=serviceTime(it,name);
 if(['deploy','fold'].includes(name))duration=supportTime(it,name);
 const shots=[],add=(start,n)=>{for(let i=0;i<n;i++)shots.push(start+i*step)};
 const count=auto?(p.heavy?9:5):manual?2:pump?2:3;
 if(['fire','burst','aimfire','movefire','restfire','last','chain','rush','support'].includes(name)){
  const start=name==='rush'?1.78:name==='chain'?2.03:name==='support'?supportTime(it,'deploy')+.36:name==='aimfire'?.78:.38;
  add(start,['fire','last'].includes(name)?1:count);
  duration=shots.at(-1)+(manual||pump?step+.22:.96)+(name==='support'?supportTime(it,'fold'):0);
  if(name==='rush')duration+=.41;
 }
 return {duration,shots,name,phase,p};
}
function sample(seq,t,joints,root){
 const u=clamp(t)*(seq.frames.length-1),i=Math.floor(u),a=seq.frames[i],b=seq.frames[Math.min(i+1,seq.frames.length-1)],f=u-i;
 const at=k=>a[k]+(b[k]-a[k])*f;
 for(let j=0;j<=17;j++){
  const p=j===17?root.position:joints[j].p,r=j===17?root.quaternion:joints[j].q,k=8*j;
  if(j===17 && a[153]!==b[153]){
   const src=a[153]?b:a;
   p.fromArray(src,k).add(V(at(32),at(33),at(34))).sub(V().fromArray(src,32));r.fromArray(src,k+3).normalize();continue;
  }
  p.set(at(k),at(k+1),at(k+2));r.fromArray(a,k+3).normalize().slerp(Q().fromArray(b,k+3).normalize(),f);
  if(j<17)joints[j].s=at(k+7)
 }
 return {eye:V(at(144),at(145),at(146)),orientation:E(...a.slice(147,150)).slerp(E(...b.slice(147,150)),f),edge:at(152),hidden:!!(f>.5?b:a)[153]};
}
export function solve(db,sceneState,clip,seconds){
 const {it,root,model,parts,bench,shell}=sceneState,{p,duration,shots,name}=clip;
 if(parts.belt)service.resetBelt?.(parts.belt);
 const {step,manual,pump,pistol,heavy,scope,shotgun,mass}=p,[az,ay]=it.anchor,[sz,sy]=it.support,s=it.scale;
 const sec=clamp(seconds,0,duration),t=sec/duration;
 const weighted=globalThis.ars24New!==false&&!pistol&&!scope&&['idle','fire','burst','rush','walk','movefire','sprint','strafe','aimfire','adswalk','focus','chain','cycle'].includes(name);
 const heft=clamp((mass-.92)/.46),length=clamp(((az-it.muzzle[2])*s-.64)/.34);
 const hipFire=['fire','burst','movefire','rush','last'].includes(name);
 const ready=hipFire?gate(sec,name==='rush'?1.16:0,name==='rush'?1.69:.33,shots.at(-1)+(manual||pump?.87*step:.23),duration-(name==='rush'?.17:.014)):0;
 const joints=Array.from({length:21},(_,i)=>({p:V().fromArray(db.rest,8*i),q:Q().fromArray(db.rest,8*i+3).normalize(),s:db.rest[8*i+7]}));
 const rh=V((pistol?.061:.079)/s,ay-(pistol?.018:.033)/s,az-.039/s);
 const lh=pistol?V(-.070/s,ay-.021/s,az-.064/s):V(-.065/s,sy-.069/s,sz-.012/s);
 root.visible=true;root.position.set(.161,1.323,pistol?-.527:-.41);root.quaternion.copy(E(-.055,.128,-.045));
 model.position.set(0,-ay*s,-az*s);model.scale.setScalar(s);model.quaternion.identity();
 for(const part of it.parts){
  const node=parts[part.name];node.visible=true;node.position.fromArray(part.pivot);node.scale.setScalar(1);
  if(part.close)node.quaternion.fromArray(part.close);else node.quaternion.identity();
 }
 shell.visible=false;shell.position.setScalar(0);shell.quaternion.identity();shell.scale.setScalar(1);bench.visible=false;
 let action=name,local=t,aim=0,pitch=-.237,yaw=0,roll=0,eye=V(.029,1.638,-.213),eyeQ,raw,carry=0,guard=0,down=0,stepWave=0,bashTorso=null;
 let supporting=['restfire','deploy','fold','support'].includes(name);
 const servicing=['check','reload','empty'].includes(name);
 let sctx={it,root,model,parts,bench,shell,lh,rh,action,t,sec,duration,shots,aim,look:0};
 if(supporting){
  if(name==='support'){
   const a=supportTime(it,'deploy'),b=supportTime(it,'fold');
   action=sec<a?'deploy':sec>duration-b?'fold':'restfire';
   local=action==='deploy'?sec/a:action==='fold'?(sec-duration+b)/b:t;
   Object.assign(sctx,{action,t:local});
  }
  bipod(sctx);aim=sctx.aim;
  const w=action==='deploy'?local:action==='fold'?1-local:1;
  pitch-=.19*gate(w,.02,.23,.55,.81);yaw+=.26*gate(w,.01,.27,.54,.83);
 }else if(servicing){
  service(sctx);const k=gate(t,0,.19,.82,1);pitch-=.225*k;yaw+=.056*k;
 }else if(name==='inspect'){
  const lift=gate(t,.01,.27,.76,.98),turn=gate(t,.34,.55,.69,.94);
  root.position.add(V(.06,.029,.008).multiplyScalar(lift));
  root.quaternion.slerp(E(.225,.625,-.46),lift).slerp(E(.12,.365,.69),turn);
  pitch-=.109*lift;yaw+=.15*lift;
 }else if(name==='bash'){
  const [ky,kp,kr,kdz,kdy]=sampleKimodo(pistol?BASH_PISTOL:BASH_RIFLE,t);
  const heftB=clamp((mass-.92)/.55,0,1),peakT=.34+.05*heftB;
  const coil=gate(t,.0,.15,.22,.35);
  const strike=ease(.16,peakT,t)*(1-ease(peakT+.10,.95,t));
  const snap=gate(t,peakT-.08,peakT+.02,peakT+.06,peakT+.26);
  const whip=pistol?ky:-ky;
  if(pistol){
   root.position.add(V(.135*coil-.275*strike,.095*coil+.035*strike-.048*snap,.095*coil-.185*strike+.35*kdz));
   root.quaternion.multiply(E(.30*coil-.30*strike,-.44*coil+1.02*strike+.18*snap,-.54*coil+.88*strike+.14*snap));
   guard=gate(t,.05,.18,.68,.92);
   bashTorso={y:whip*.42,p:-.10*strike+kp*.30,r:kr*.42,z:-.045*strike+kdz*.35,dy:kdy*.35};
  }else{
   const reach=clamp(1-(mass-1)*.20,.82,1.06),lenTrim=clamp(((az-it.muzzle[2])*s-.66)*.32,0,.12);
   const lift=(heavy?.135:.105)*strike+.024*snap;
   root.position.add(V(.092*coil-.235*reach*strike,.026*coil+lift,.092*coil-(.225-.045*lenTrim)*strike));
   root.quaternion.multiply(E(.17*coil+.22*strike-.14*snap,.34*coil+1.44*strike+.22*snap,-.22*coil+.40*strike+.16*snap));
   bashTorso={y:whip*.36,p:-.15*strike-.04*snap,r:-kr*.45,z:-.055*strike,dy:kdy*.50};
  }
  eye.z-=.044*strike+.012*snap;eye.y+=kdy*.26-.014*snap;
  yaw+=-.052*coil+.088*strike+.032*snap;
  pitch+=.024*coil-.062*strike-.032*snap;
  roll+=-.042*coil+.082*strike+.028*snap;
 }else if(name==='swap'){
  const heft=clamp((mass-.65)/.85,0,1),lenTrim=clamp(((az-it.muzzle[2])*s-.55)/.5,0,1);
  const cross=ease(.14,.86,t),arc=gate(t,.03,.42,.58,.97),unseat=gate(t,.02,.22,.42,.70),settle=gate(t,.78,.89,.91,1);
  const bow=u=>16*u*u*(1-u)*(1-u);
  const q0=E(-.055,.128,-.045),q1=E(-.055,-.128,.045);
  root.position.x=.161*(1-2*cross);
  root.quaternion.copy(q0).slerp(q1,cross);
  if(pistol){
   root.position.add(V(0,.032*arc,.068*arc-.012*settle));
   root.quaternion.multiply(E(.24*arc-.035*settle,.28*sin(t*P)*(1-2*cross),-.34*sin(t*P)));
  }else if(heavy){
   root.position.add(V(0,.018*unseat-(.056+.025*heft)*arc-.010*settle,-.068*arc+.024*settle));
   root.quaternion.multiply(E(.20*arc-.040*settle,.30*(1-2*cross)*arc,-.42*sin(t*P)+.05*settle));
  }else if(scope){
   root.position.add(V(0,.016*unseat-(.038+.022*heft)*arc,-.062*arc-.026*lenTrim*arc+.020*settle));
   root.quaternion.multiply(E(.22*arc-.032*settle,.28*(1-2*cross)*arc,-.38*sin(t*P)+.045*settle));
  }else{
   root.position.add(V(0,.020*unseat-(.024+.020*heft)*arc,-(.048+.024*lenTrim)*arc+.016*settle));
   root.quaternion.multiply(E((.16+.06*heft)*arc-.028*settle,.24*(1-2*cross)*arc,-(.34+.08*heft)*sin(t*P)+.042*settle));
  }
  const rh0=rh.clone(),lh0=lh.clone(),lh1=V(-rh0.x,rh0.y,rh0.z),rh1=V(-lh0.x,lh0.y,lh0.z);
  const uL=ease(.08,.48,t),uR=ease(.46,.88,t);
  lh.lerp(lh1,uL).addScaledVector(V(-(pistol?.052:.068)/s,-(pistol?.045:.075)/s,(pistol?.022:.030)/s),bow(uL));
  rh.lerp(rh1,uR).addScaledVector(V((pistol?.052:.072)/s,-(pistol?.045:.072)/s,-(pistol?.012:.020)/s),bow(uR));
  eye.x=.029*(1-2*cross);eye.y-=.010*arc;eye.z+=.012*arc;
  pitch-=(.045+.025*heft)*arc;yaw+=.055*(1-2*cross)*arc;roll-=.045*sin(t*P);
  bashTorso={y:(.09+.04*heft)*(1-2*cross)*arc,p:-(.04+.03*heft)*arc,r:-(.05+.02*heft)*sin(t*P),z:.015*arc,dy:-.012*heft*arc};
 }else if(['stow','draw'].includes(name)){
  const u=name==='draw'?1-t:t;
  const k=ease(.03,.94,u);root.position.lerp(V(.341,.686,-.159),k);root.position.z-=.09*sin(k*P);
  root.quaternion.slerp(E(-1.095,-.17,-.41),k);
  carry=gate(u,.095,.46,1.2,1.3);root.visible=u<.975;pitch-=.154*sin(u*P);
 }else if(clip.phase&&!['walk','sprint','strafe','brace','lean','aimlean','adswalk'].includes(name)){
  raw=sample(clip.phase,t,joints,root);root.visible=!raw.hidden;
  eye=raw.eye;eyeQ=raw.orientation;
  if(name==='roll'){eye.addScaledVector(V(0,0,-1).applyQuaternion(eyeQ),.216)}
  else if(name==='wall'){
    eye.z-=.112;
    eyeQ.multiply(E(-.18,-.46*gate(t,.135,.329,.67,.866),0));
  }else if(name==='climb'){eye.z-=.078;eyeQ.multiply(E(-.13,0,0))}
  else if(name==='vault'||name==='mantle'){eye.z-=.072;eyeQ.multiply(E(-.198,-.094,0))}
  else {eye.z-=.152;eyeQ.multiply(E(-.165,0,0))}
  if(!pistol&&name!=='climb')root.position.y-=name==='roll'?.016:.037;
  if(name==='wall'){const extra=Math.max(0,(az-it.muzzle[2])*s-.72);root.position.z+=extra*.28}
 }else{
  if(['focus','aimfire','aimlean','adswalk','chain'].includes(name)){
   aim=name==='focus'?gate(t,.03,.31,.71,.99):name==='aimfire'?gate(sec,.035,.58,duration-.52,duration-.05):name==='chain'?gate(sec,1.28,1.87,duration-.56,duration-.04):gate(t,.005,.14,.86,.995);
  }
  // Base stance. The character's hands and sights stay attached to one rigid
  // weapon; only the head moves slightly closer when settling into the shot.
  if(weighted){
   root.position.set(.314+.026*heft,1.336-.031*heft,-.401-.045*length);
   root.quaternion.copy(E(-.062-.012*heft,.031,-.052-.015*heft));
   eye.set(.218,1.636,-.134);
   pitch=-.043;
  }
  const gait=['walk','adswalk','strafe','sprint','movefire','chain','rush'].includes(name);
  let sway=0,lift=0,rollStep=0;
  if(gait){
   const run=name==='sprint'||name==='chain'||name==='rush',stride=track(db,p,run?'sprint':name==='strafe'?'strafe':'walk');
   const strength=name==='rush'?gate(sec,0,.245,1.09,1.48):name==='chain'?1-ease(.93,1.44,sec):1;
   let j0=joints.map(j=>({p:j.p.clone(),q:j.q.clone(),s:j.s}));
   const cyc=sec/stride.duration%1;
   const tmp=new T.Group();sample(stride,cyc,joints,tmp);
   for(let i=0;i<17;i++){
    const w=i>=11?strength:0;
    joints[i].p.lerp(j0[i].p,1-w);joints[i].q.slerp(j0[i].q,1-w);joints[i].s=j0[i].s;
   }
   if(name==='strafe'){let x=(joints[11].p.x+joints[14].p.x)/2;for(let i=11;i<17;i++)joints[i].p.x-=x}
   joints[4].p.lerpVectors(joints[11].p,joints[14].p,.5);
   joints[3].p.addScaledVector(joints[4].p.clone().sub(j0[4].p),.55);
   const r=(run?4:3)*2*P*cyc;
   stepWave=strength*sin(r);const bob=.013*strength*sin(2*r-.8);
   if(weighted){
    // The stride drives the hips first. A heavier weapon responds later and
    // follows a smaller side arc, even when the legs are moving quickly.
    const lag=.48+.53*heft,travel=run?1:.53;
    const beat=r-lag,armWave=sin(beat),push=sin(2*beat-.26);
    sway=strength*travel*(.029-.008*heft)*armWave;
    lift=strength*travel*(.021+.006*heft)*(.82*push+.18*sin(beat+.86));
    rollStep=strength*travel*(.039-.009*heft)*Math.cos(beat);
    eye.y+=strength*travel*.013*sin(2*r-.92);
    eye.x+=strength*travel*.012*sin(r-.29);
    pitch+=strength*travel*.0044*sin(2*r-1.42);
    roll+=strength*travel*.007*sin(r-.48);
    if(run){
     const lagged=name==='rush'?gate(sec,.035,.28,1.14,1.55+.05*heft)
        :name==='chain'?1-ease(.96,1.48,sec):1;
     root.position.addScaledVector(V(.012,-.090-.018*heft,.052-.035*length),lagged);
     root.quaternion.slerp(E(-.138+.015*push,.292-.061*heft+.018*armWave,-.228+.033*heft),lagged);
     pitch-=.053*lagged;
     // Carry the shoulders through the last planted step on deceleration.
     if(name==='rush'||name==='chain'){
      const u=sec-(name==='rush'?1.11:.93);
      const dip=gate(u,0,.205,.214,.45+.05*heft);
      lift-=dip*(.019+.012*heft);
      root.position.z-=dip*.028;
      pitch-=dip*.011;
     }
    }
   }else{
    root.position.add(V(.027*stepWave,bob,.012*strength*Math.cos(r)));eye.y+=bob*.39;
    root.rotateZ(.035*stepWave);root.rotateX(.019*strength*Math.cos(2*r));
    if(run){root.position.add(V(.036,-.104,.035).multiplyScalar(strength));root.quaternion.slerp(E(.009+.026*stepWave,.56+.045*stepWave,-.23+.071*stepWave),strength)}
   }
  }
  if(name==='brace'){
   let f=gate(t,.04,.34,.64,.97);down=-.302*f;
   sample(clip.phase,t,joints,new T.Group());
   for(let i=0;i<11;i++){joints[i].p.fromArray(db.rest,i*8);joints[i].q.fromArray(db.rest,8*i+3);joints[i].s=db.rest[8*i+7]}
   for(let i=0;i<=10;i++)joints[i].p.y+=down*(i===4?.76:i===3?.9:1);
   joints[4].p.lerpVectors(joints[11].p,joints[14].p,.5);
   eye.y+=down;root.position.y+=down;
  }
  if(weighted){
   // Stay out of the sight picture and plant the stock to the right of
   // the voxel cheek. Frame the muzzle by eye relief rather than cant.
   const breath=sin(t*P*2)*(1-.83*ready);
   root.position.lerp(V(.338+.009*heft,1.376-.008*heft,-.436-.033*length),ready);
   eye.lerp(V(.252,1.627,-.143),ready);
   pitch*=1-ready;
   const float=1-.53*ready;
   root.position.add(V(sway*float,lift*float+.005*breath,.26*lift));
   const barrel=V(0,(it.muzzle[1]-ay)*s,0).add(root.position);
   const horizontal=Math.atan2(barrel.x-.352,12.011+barrel.z);
   const vertical=Math.atan2(1.61-barrel.y,12.011+barrel.z);
   root.quaternion.slerp(E(vertical,horizontal,-.022),ready);
   root.rotateZ(rollStep*float);
   root.rotateX(.003*breath+.43*lift*float);
   root.rotateY(.29*sway*float);
  }else if(hipFire){
   const up=ready;
   root.position.addScaledVector(V(pistol?.012:.031,heavy?.132:pistol?.098:.10,pistol?-.025:-.063),up);
   root.quaternion.slerp(E(.013,.01,-.014),up);
   if(!pistol)root.position.x+=.148*ease(0,.396,up);
   pitch+=.122*up;eye.x+=(pistol?.048:.138)*up;
  }
  if(!weighted&&(name==='idle'||shots.length)){let b=sin(t*P*2);root.position.y+=.006*b;root.rotateX(.007*b)}
  if(aim&&manual)for(const when of shots)aim*=1-.76*gate((sec-when)/step,.102,.331,.763,.993);
  if(aim){
   root.position.lerp(V(.245,1.61-(it.display[0]-ay)*s,pistol?-.663:-Math.max(.442,(it.back-az)*s+.068)),aim);
   root.quaternion.slerp(E(0,0,0),aim);
   if(name==='adswalk'){
    root.position.y+=.0032*aim*sin(t*12*P);root.position.x+=.0031*aim*stepWave;
    root.rotateX(.005*aim*sin(t*12*P+.15));root.rotateZ(.012*aim*stepWave);
   }
  }
 }
 if(!raw){
  eye.lerp(V(.352,1.61,-.204),aim);
  // Slide into the shoulder pocket before the cheek approaches the stock.
  root.position.x+=.107*ease(0,weighted?.74:.42,aim);
  if(supporting){
    bench.position.x+=.107;
    if(action!=='restfire')root.position.x+=.073*gate(action==='fold'?1-sctx.t:sctx.t,.1,.4,.69,.8);
  }
  if(!pistol){
    const lower=weighted?0:heavy?.068:.038;
    const free=1-ease(.05,.73,aim);
    root.position.y-=lower*free;
    if(supporting&&heavy){
     // Lift the folded feet clear of the leading edge before swinging them out.
     const reach=action==='fold'?1-local:action==='deploy'?local:1;
     root.position.y+=free*(.037+.019*gate(reach,.47,.59,.78,.86));
     root.position.x+=.061*(1-ease(0,.27,reach));
    }
  }
  pitch*=1-aim;
  const lean=(name==='aimlean'||name==='lean')?(.28*gate(t,.03,.18,.32,.49)-.28*gate(t,.51,.68,.82,.97)):0;
  let neck=joints[1].p.clone(),nod=E(pitch*.31+.02,-.038*aim,-.155*aim);
  for(let i of [0,1]){
    let j=joints[i];j.p.sub(neck).applyQuaternion(nod).add(neck).addScaledVector(V(-.005,-.018,.027),aim);j.q.premultiply(nod);
  }
  if(lean){
    const pivot=joints[4].p.clone(),z=E(0,0,lean);
    for(let i of [0,1,2,3,5,8]){let r=E(0,0,i===3?lean*.5:lean);joints[i].p.sub(pivot).applyQuaternion(r).add(pivot);joints[i].q.premultiply(r)}
    for(let point of [eye,root.position])point.sub(pivot).applyQuaternion(z).add(pivot);
    root.quaternion.premultiply(z);roll+=lean*.66;
  }
 }
 let recoil=0,twist=0,cycle=0,handle=0,drive=0;
 for(let [i,shot] of (name==='cycle'?[.07]:shots).entries()){
   const d=sec-shot;if(d<0)continue;
   if(weighted&&name!=='cycle'){
     // Independent compression and muzzle rise. Pulses accumulate without
     // restarting the previous shot's return or the support hand.
     const fast=.023+.010*heft,peak=.046+.014*heft;
     const u=Math.max(0,d-peak),v=Math.max(0,d-fast);
     const impact=ease(0,fast,d)*Math.exp(-v*(18.8-3.1*heft))*Math.cos(v*15);
     const recover=ease(0,peak,d)*Math.exp(-u*(12.7-1.6*heft))*Math.cos(u*(18.4-1.8*heft));
     const r=p.kick*recover*(.97-.11*heft);
     drive+=impact*p.kick;
     recoil+=r;
     twist+=r*(.042+.154*sin(3.772*i+.4));
   }else if(name!=='cycle'){
     const u=Math.max(0,d-.031),r=ease(0,.031,d)*Math.exp(-u*(pistol?9:10.4)/mass**.35)*Math.cos(u*14)*p.kick;
     recoil+=r;twist+=r*(.13+.18*sin(3.772*i+.4));
   }
   const f=d/step;
   if(manual||pump){
     cycle=Math.max(cycle,manual?gate(f,.343,.524,.614,.823):gate(f,.211,.436,.527,.803));
     handle=Math.max(handle,manual?gate(f,.136,.303,.845,.988):gate(f,.145,.32,.689,.937));
   }else{
     cycle=Math.max(cycle,gate(d,0,.024,.034,name==='last'?duration*2:Math.min(.098,step*.92)));
   }
 }
 if(name==='last')cycle=Math.max(cycle,ease(shots[0],shots[0]+.024,sec));
 if(weighted&&(recoil||drive)){
  const amplitude=(1-.31*aim)*recoil;
  root.position.z+=drive*(.53-.081*heft)*(1-.18*aim);
  root.position.y+=amplitude*.092;
  root.rotateX(amplitude);root.rotateY(twist);root.rotateZ(-twist*1.1-.095*drive);
 }else if(!supporting&&recoil){
  const amplitude=(aim?.79:1)*recoil;root.position.z+=amplitude*.325;root.position.y+=amplitude*.092;
  root.rotateX(amplitude);root.rotateY(twist);root.rotateZ(-twist*1.1);
 }
 if(!servicing){
  const shift=cycle*(pistol?.061:manual?.105:pump?.094:heavy?.055:.067)/s;
  const part=parts.bolt;if(part){
   part.position.z+=shift;
   if(manual){
    part.rotation.z=.87*handle;
    const bp=it.parts.find(x=>x.name==='bolt');
    if(bp&&bp.bounds){
     const b=bp.bounds,piv=bp.pivot;
     const knob=V(b[3]-piv[0],(b[1]+b[4])*.5-piv[1],b[5]-.36-piv[2]).applyAxisAngle(V(0,0,1),part.rotation.z).add(part.position);
     rh.lerp(V(knob.x+3.35,knob.y-.95,knob.z+1.45),handle);
     rh.x+=2.1*4*handle*(1-handle);
    }else{
     rh.lerp(V(part.position.x+.13/s,part.position.y+.018/s,part.position.z+.033/s),handle);
     rh.x+=.056/s*4*handle*(1-handle);
    }
   }
  }
  if(pump&&parts.pump){parts.pump.position.z+=shift;lh.z+=shift}
  if(parts.belt){parts.belt.position.x+=cycle*Math.sign(-parts.belt.position.x)*.21;parts.belt.rotation.z+=.044*cycle}
  if(handle&&weighted&&pump){
    // Let the fore-end move under a stable sight line.
    const brace=1-.94*aim;
    root.position.z+=.011*cycle*brace;
    root.rotateX(-.015*handle*brace);root.rotateZ(-.021*handle*brace);
  }else if(handle&&!supporting){
    root.rotateX(-.11*handle);root.rotateZ(-.083*handle);pitch-=(manual?.27:.098)*handle;yaw-=(manual?.202:.012)*handle
  }
  if(manual&&supporting&&handle){
    aim-=.93*handle;eye.addScaledVector(V(-.105,.075,.119),handle);
    pitch-=.31*handle;yaw-=.172*handle;
  }
 }
 if(!raw){
  // Let the shoulders and upper chest absorb successive impulses while the feet stay planted.
  stepWave*=name==='adswalk'?.045:1-.96*aim;
  const shift=stepWave*.018, settle=gate(t,.01,.17,.79,.99);
  const reach=servicing?.062*settle:supporting?.04*settle:0;
  const impulse=recoil*(supporting?.19:1);
  const tilt=bashTorso?E(bashTorso.p,bashTorso.y,bashTorso.r):E(-reach*.5+impulse*.29,-.06*stepWave+.23*twist,-.033*stepWave);
  const pivot=joints[4].p;
  for(const i of [0,1,2,3,5,8]){
    const j=joints[i],min=i===3?.48:1;
    const turn=Q().slerp(tilt,min);
    j.p.sub(pivot).applyQuaternion(turn).add(pivot);
    j.p.z+=min*(bashTorso?bashTorso.z:impulse*.13-.23*reach);
    if(bashTorso)j.p.y+=min*bashTorso.dy;
    j.p.x+=min*shift;j.q.premultiply(turn)
  }
  if(servicing||supporting){
    const nod=E(-reach*1.35,.055*settle,0);
    joints[0].p.sub(joints[1].p).applyQuaternion(nod).add(joints[1].p);
    for(const i of [0,1])joints[i].q.premultiply(nod);
  }
  if(!supporting)eye.z+=impulse*.084;
 }
 if(!eyeQ)eyeQ=E(pitch+recoil*(supporting?.083:.237),yaw+twist*.22,roll-.042*recoil);
 const fov=66-aim*(scope?31:pistol?23:22);
 root.updateMatrixWorld(true);
 const left=model.localToWorld(lh.clone()),right=model.localToWorld(rh.clone());
 if(carry)left.lerp(V(-.391,.754,-.176),carry);
 if(guard)left.lerp(V(-.235,1.24,-.325),guard);
 let misses=[];
 function arm(i,ring,goal,pole,lock){
  const a=joints[i],b=joints[i+1],c=joints[i+2];
  if(lock<1){
   const keep=lock>0?[a,b,c].map(j=>({p:j.p.clone(),q:j.q.clone()})):null;
   if(keep)goal.lerp(c.p,lock);
   const diff=goal.clone().sub(a.p),len=diff.length(),axis=diff.normalize();
   const drift=clamp(len-.724,0,i===8?.245:.199);
   a.p.addScaledVector(axis,drift);
   const reach=clamp(goal.distanceTo(a.p),.165,.7499);
   c.p.copy(a.p).addScaledVector(axis,reach);
   misses.push(c.p.distanceTo(goal));
   pole.addScaledVector(axis,-pole.dot(axis)).normalize();
   b.p.lerpVectors(a.p,c.p,.5).addScaledVector(pole,Math.sqrt(Math.max(0,.375**2-reach*reach*.25)));
   const d=b.p.clone().sub(a.p).normalize(),e=c.p.clone().sub(b.p).normalize();
   a.q.setFromUnitVectors(V(0,-1,0),d);const bend=Q().setFromUnitVectors(d,e);
   c.q.multiplyQuaternions(bend,a.q);b.q.identity().slerp(bend,.5).multiply(a.q);
   if(keep)for(const [ix,j] of [a,b,c].entries()){j.p.lerp(keep[ix].p,lock);j.q.slerp(keep[ix].q,lock)}
  }
  const d=b.p.clone().sub(a.p).normalize(),e=c.p.clone().sub(b.p).normalize();
  joints[ring].p.copy(b.p).addScaledVector(d,-.038);joints[ring].q.copy(a.q);
  joints[ring+1].p.copy(b.p).addScaledVector(e,.038);joints[ring+1].q.copy(c.q);
 }
 const high=name==='climb',drop=high?(clip.phase.frames.findIndex(x=>x[153])/(clip.phase.frames.length-1)):0;
 const rollLock=name==='roll'?gate(t,.105,.23,.747,.9):0;
 if(high)left.lerp(joints[4].p.clone().add(V(-.393,.077,-.16)),ease(0,drop*.72,t));
 const grip=high?ease(drop*.80,drop,t):name==='mantle'||name==='vault'?gate(t,.001,.101,.732,.99):pistol?0:rollLock;
 const poleT=name==='swap'?ease(.24,.76,t):0;
 arm(5,17,right,V(.72,-1,.27).lerp(V(.45,-1,.14),poleT),high?ease(drop-.075,drop,t):rollLock);
 arm(8,19,left,V(-.45,-1,.14).lerp(V(-.72,-1,.27),poleT),grip);
 return {joints,eye,eyeQ,aim,fov,recoil,cycle,misses,look:sctx.look,action,raw,t,sec,shots,shot:shots.filter(x=>x<=sec).length-1};
}

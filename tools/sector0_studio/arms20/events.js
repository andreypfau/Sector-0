import {supportTime} from './bipod.js';
import {serviceSounds} from './service.js';
export function cueList(it,clip){
  const {name,duration,p,shots}=clip;const a=shots.map(t=>[t,p.sfx,p.auto?.76:.98]);
  if(p.pump||p.manual)for(const t of name==='cycle'?[.07]:shots){
   a.push([t+p.step*(p.pump?.19:.24),p.pump?'pump1':'back',.65],[t+p.step*.61,p.pump?'pump2':'close',.66]);
  }
  if(['check','reload','empty'].includes(name))for(const [u,k] of serviceSounds(it,name))a.push([u*duration,k,.81]);
  if(['deploy','support'].includes(name)){
   const d=supportTime(it,'deploy');a.push([.28*d,'release',.48],[.66*d,'lock',.67],[.924*d,'clack',.43]);
  }
  if(['fold','support'].includes(name)){
   const d=supportTime(it,'fold');a.push([duration-.63*d,'release',.55],[duration-.26*d,'lock',.66])
  }
  if(name==='climb')a.push([duration-2.02,'','Пробел'],[duration-1.72,'','Пробел']);
  return a.sort((x,y)=>x[0]-y[0])
 }

import {catalog,timeline,profile,clamp} from './motion.js';
import {supportTime} from './bipod.js';
import {cueList} from './events.js';
import {makeView} from './render.js';
const ui=Object.fromEntries([...document.querySelectorAll('[id]')].map(e=>[e.id,e]));
const base64=s=>Uint8Array.from(atob(s),x=>x.charCodeAt(0));
const btn=(text,click,parent)=>{const b=document.createElement('button');b.textContent=text;b.onclick=click;parent.appendChild(b);return b};
const keyHints={check:'J',reload:'R',empty:'⇧ R',inspect:'I',fire:'F',deploy:'B',fold:'⇧ B',focus:'ПКМ',burst:'G'};
async function start(){
 const stream=new Blob([base64(ui.data.textContent)]).stream().pipeThrough(new DecompressionStream('gzip'));
 const db=await new Response(stream).json();ui.data.textContent='';
 const renderer=await makeView(ui,db),items=db.items;
 let pendingTrigger=null,id=0,clip,labels,sec=0,play=true,repeat=true,speed=1,now=0,last=-.001,audio=null,sounds={},enabled=false,cues=[],raf=0;
 let view={mode:'pair',zoom:[1,1],fpX:0,fpY:0,angle:-1.85,pitch:.16};
 const current=()=>items[id];
 function reset(){
  const n=clip.name;
  view.angle=({vault:-2.03,climb:1.75,mantle:-1.87,reload:-1.96,empty:-1.81,check:-2.09,deploy:1.13,support:1.16,fold:1.12,wall:1.53,cycle:1.95})[n]||1.93;
  view.pitch=['check','empty','reload'].includes(n)?.38:n==='vault'?.29:.11;
  view.fpX=view.fpY=0;view.zoom=[1,1];
 }
 async function soundOn(){
  if(!audio){audio=new AudioContext();const gain=audio.createGain();gain.gain.value=.43;const limiter=audio.createDynamicsCompressor();gain.connect(limiter);limiter.connect(audio.destination);audio.mix=gain;
   await Promise.all(Object.entries(db.sound).map(async([k,data])=>{sounds[k]=await audio.decodeAudioData(base64(data).buffer)}))}
  if(audio.state==='suspended')await audio.resume()
 }
 ui.sound.onclick=async()=>{enabled=!enabled;ui.sound.classList.toggle('on',enabled);ui.sound.textContent=enabled?'Звук вкл.':'Звук выкл.';
   if(enabled)try{await soundOn()}catch(e){console.warn(e);enabled=false;ui.sound.textContent='Нет аудио'}
   if(audio?.mix)audio.mix.gain.value=enabled?.43:0;
 };
 function playCues(){
  if(enabled&&audio?.mix)for(let [time,key,gain=1] of cues)if(time>last&&time<=sec&&sounds[key]){
   const src=audio.createBufferSource(),g=audio.createGain();src.buffer=sounds[key];g.gain.value=gain;src.connect(g);g.connect(audio.mix);src.start()
  }
  last=sec;
 }
 const fmt=x=>x.toFixed(2).replace('.',',');
 function render(){
  const f=renderer.paint(id,clip,sec,view);if(!f)return;
  ui.time.value=Math.round(sec/clip.duration*10000);ui.clock.textContent=fmt(sec)+' / '+fmt(clip.duration)+' с';
  ui.play.textContent=play?'Ⅱ':'▶';
  let text=labels[clip.name];
  if(clip.name==='support')text=labels[f.action];if(clip.name==='chain')text=sec<1.24?'Бег':sec<2.03?'Вскидка':sec<clip.duration-.57?'Стрельба':'Возврат';
  if(clip.name==='climb')text=sec<clip.duration-2.02?'Убрать вручную':sec<clip.duration-1.72?'Пробел · прыжок':'Пробел × 2 · подъём';
  if(clip.shots.length>1&&f.shot>=0&&f.action!=='fold')text+=' · '+(f.shot+1)+'/'+clip.shots.length;
  ui.cap.innerHTML='<b>'+current().title+'</b>'+text;
 }
 function tick(ts){
   const ds=now?Math.min((ts-now)*.001,.10)*speed:0;now=ts;raf=0;
   if(!play)return;
   sec+=ds;
   if(sec>=clip.duration){sec=clip.duration;playCues();
    if(pendingTrigger){const queued=clip.name==='deploy'?'restfire':pendingTrigger;choose(queued,true,0,true);return}
    if(repeat){sec=0;last=-.001}else play=false}
   if(clip.shots.some(x=>x>last&&x<=sec&&sec-x>.048))sec=clip.shots.find(x=>x>last&&x<=sec)+.026;
   playCues();render();if(play)raf=requestAnimationFrame(tick)
 }
 function run(on){
  play=on;now=0;if(raf)cancelAnimationFrame(raf);raf=0;
  if(play&&sec>=clip.duration){sec=0;last=-.001}
  render();if(on)raf=requestAnimationFrame(tick);
 }
 function seek(time){pendingTrigger=null;sec=clamp(time,0,clip.duration);last=sec;run(false)}
 function choose(name,auto=true,start=0,preserve=false){
  pendingTrigger=null;
  if(!labels[name])name='fire';
  clip=timeline(db,current(),name);cues=cueList(current(),clip);ui.marks.replaceChildren();
  for(let [time,k,hint] of cues){
   const d=document.createElement('i');d.style.left=100*time/clip.duration+'%';d.title=(!k?hint:clip.shots.includes(time)?'Выстрел':'Механика')+' · '+fmt(time)+' с';
   d.onclick=()=>seek(time+.026);ui.marks.append(d)
  }
  for(const b of ui.list.querySelectorAll('button')){
   const yes=b.dataset.name===name;b.classList.toggle('active',yes);
   if(yes){b.parentNode.open=true;if(b.offsetParent&&b.getBoundingClientRect().bottom>ui.list.getBoundingClientRect().bottom)b.scrollIntoView({block:'nearest'});}
  }
  ui.mobile.value=name;sec=clamp(start,0,clip.duration);last=sec-.0001;
  if(!preserve)reset();run(auto)
 }
 function change(n,name=clip?.name||'support',auto=true){
  id=(n+items.length)%items.length;
  const it=current(),sets=catalog(it);labels=Object.assign({},...sets.map(x=>x[1]));
  ui.weapon.value=id;ui.count.textContent=String(id+1).padStart(2,'0')+' / '+items.length;
  ui.type.textContent=profile(it).text;
  ui.list.replaceChildren();ui.mobile.replaceChildren();
  for(const [title,entries] of sets){
   const d=document.createElement('details'),head=document.createElement('summary');d.open=true;
   head.innerHTML=title+'<span>'+Object.keys(entries).length+'</span>';d.appendChild(head);
   const options=document.createElement('optgroup');options.label=title;
   for(const [k,l] of Object.entries(entries)){
    const b=btn(l,()=>choose(k),d);b.dataset.name=k;
    if(keyHints[k]){const kbd=document.createElement('kbd');kbd.textContent=keyHints[k];b.append(kbd)}
    options.append(new Option(l,k))
   }
   ui.mobile.append(options);ui.list.append(d);
  }
  for(const b of ui.cats.children)b.classList.toggle('active',b.dataset.cat===it.category);
  ui.list.scrollTop=0;choose(name,auto);
  if(['support','deploy','fold','restfire','burst','fire','aimfire','movefire'].includes(name))ui.list.scrollTop=0;
 }
 for(const cat of new Set(items.map(x=>x.category))){
  const k=items.findIndex(v=>v.category===cat);
  const b=btn(cat,()=>change(k),ui.cats);b.dataset.cat=cat;
  const o=document.createElement('optgroup');o.label=cat;
  items.forEach((v,i)=>{if(v.category===cat)o.append(new Option(v.title,i))});ui.weapon.append(o)
 }
 ui.weapon.onchange=()=>change(+ui.weapon.value);ui.mobile.onchange=()=>choose(ui.mobile.value);
 ui.prev.onclick=()=>change(id-1);ui.next.onclick=()=>change(id+1);
 ui.time.oninput=()=>seek(+ui.time.value*clip.duration/10000);
 ui.speed.onchange=()=>speed=+ui.speed.value;
 ui.play.onclick=()=>run(!play);ui.repeat.onclick=()=>{repeat=!repeat;ui.repeat.classList.toggle('active',repeat)};
 ui.before.onclick=()=>seek(sec-1/60);ui.after.onclick=()=>seek(sec+1/60);
 ui.reset.onclick=()=>{reset();render()};
 function mode(n){view.mode=n;for(const b of ui.modes.children)b.classList.toggle('active',n===b.dataset.mode);render()}
 for(const b of ui.modes.children)b.onclick=()=>mode(b.dataset.mode);
 function shoot(burst=false){
  if(play&&['draw','reload','empty','check','cycle','fold','deploy','stow','vault','mantle','climb','roll'].includes(clip.name)&&sec<clip.duration-.025){
    if(['draw','reload','empty','check','cycle','fold','deploy'].includes(clip.name))pendingTrigger=burst?'burst':'fire';
    return;
  }
  pendingTrigger=null;
  let name=burst?'burst':'fire';
  if((clip.name==='support'&&sec>supportTime(current(),'deploy')-.025&&sec<clip.duration-supportTime(current(),'fold')+.025)||clip.name==='restfire')name='restfire';
  else if(['focus','aimfire'].includes(clip.name))name='aimfire';
  else if(['walk','movefire'].includes(clip.name))name='movefire';
  const keep=name===clip.name||name==='restfire'||name==='aimfire';
  if(clip.name===name&&play&&sec>clip.shots[0]&&sec<clip.shots[0]+clip.p.step)return;
  const ready=play&&((clip.name==='restfire'&&name==='restfire')||(clip.name==='focus'&&name==='aimfire'&&sec>.6&&sec<1.46)||(clip.name==='support'&&name==='restfire'));
  choose(name,true,ready?(name==='aimfire'?.78:.38):0,keep);
 }
 ui.shoot.onclick=()=>shoot(false);
 let drag=null;
 const pick=e=>view.mode==='fp'||view.mode==='pair'&&(ui.panel.classList.contains('stack')?e.offsetY<ui.screen.clientHeight/2:e.offsetX<ui.screen.clientWidth/2);
 ui.screen.oncontextmenu=e=>e.preventDefault();
 ui.screen.onpointerdown=e=>{
  if(e.button===2){
   if(['focus','aimfire'].includes(clip.name))choose('idle',true,0,true);
   else choose('focus',true,0,true);
   return
  }
  ui.screen.setPointerCapture(e.pointerId);drag={x:e.clientX,y:e.clientY,fp:pick(e),d:0,stamp:performance.now()};
  const down=drag;
  if(clip.p.auto)window.setTimeout(()=>{if(drag===down&&drag.d<4){drag.fired=true;shoot(true)}},213);
 };
 ui.screen.onpointermove=e=>{
  if(!drag)return;
  const dx=e.clientX-drag.x,dy=e.clientY-drag.y;drag.x=e.clientX;drag.y=e.clientY;drag.d+=Math.abs(dx)+Math.abs(dy);
  if(drag.d<4)return;
  if(drag.fp){view.fpX-=dx*.0045;view.fpY=clamp(view.fpY-dy*.0045,-1.23,1.15)}
  else{view.angle-=dx*.01;view.pitch=clamp(view.pitch+dy*.01,-.74,1.43)}
  render()
 };
 ui.screen.onpointerup=e=>{if(drag&&drag.d<4&&!drag.fired)shoot();drag=null};
 ui.screen.onpointercancel=()=>drag=null;
 ui.screen.onwheel=e=>{e.preventDefault();const k=pick(e)?0:1;view.zoom[k]=clamp(view.zoom[k]*Math.exp(-e.deltaY*.0011),.54,3.8);render()};
 window.onkeydown=e=>{
  if(e.ctrlKey||e.altKey||e.metaKey)return;
  const m={KeyJ:'check',KeyR:e.shiftKey?'empty':'reload',KeyB:e.shiftKey?'fold':'deploy',KeyI:'inspect'};
  if(e.code==='Space'){e.preventDefault();run(!play)}
  else if(e.code==='ArrowLeft'||e.code==='ArrowRight'){e.preventDefault();seek(sec+(e.code==='ArrowLeft'?-1:1)/60)}
  else if(e.code==='KeyF'||e.code==='KeyG')shoot(e.code==='KeyG');
  else if(m[e.code]&&labels[m[e.code]])choose(m[e.code]);
 };
 window.onresize=render;
 ui.status.hidden=true;change(0,'support');
 window.arsenal={get cues(){return cues},db,renderer,change,choose,mode,seek,render,run,view,shoot,get clip(){return clip},get time(){return sec},get id(){return id},get labels(){return labels},get sounds(){return sounds}};
}
start().catch(e=>{ui.status.textContent='Ошибка загрузки · '+e.message;console.error(e)});

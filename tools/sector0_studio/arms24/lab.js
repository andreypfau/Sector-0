import {makeView} from './render.js';
import {timeline,clamp} from './motion.js';
const ui=Object.fromEntries([...document.querySelectorAll('[id]')].map(e=>[e.id,e]));
const finishes=[['Орех · воронёная сталь · олива','82472a','363839','515840'],['Матовая сталь · хаки','42413b','3c3b33','756442'],['Графит · тёмная олива','35393b','2d3030','535843'],['Вишнёвое дерево · бакелит','783520','343539','5b3027'],['Контрольная модель · АК-12','30343d','191921'],['Контрольная модель · помпа','565942','26272b']];
const perspectives={macro:'Крупно',pair:'Оба вида',fp:'От глаз',tp:'Со стороны',stand:'Модель'};
const el=(tag,p,txt)=>{const a=document.createElement(tag);p.appendChild(a);a.textContent=txt;return a};
const set=(a,on)=>{a.classList.toggle('on',on);a.setAttribute('aria-pressed',String(on))};
async function init(){
 const stream=new Blob([Uint8Array.from(atob(ui.data.textContent),x=>x.charCodeAt(0))]).stream().pipeThrough(new DecompressionStream('gzip'));
 const db=await new Response(stream).json();ui.data.textContent='';
 const renderer=await makeView(ui,db),items=db.items;
 let id=0,mode='macro',name='reload',clip,t=0,playing=false,stamp=0,marks=[],center=false;
 globalThis.ars24New=true;
 const v={mode,angle:0,pitch:0,zoom:[1,1],fpX:0,fpY:0};
 const fmt=x=>x.toFixed(2).replace('.',',');
 const actions=()=>[['Движение',{rush:'Бег → огонь от бедра',walk:'Ходьба',sprint:'Бег',movefire:'Огонь на ходу'}],['Стрельба',{burst:id===5?'Два выстрела':'Очередь',fire:'Одиночный',aimfire:'Огонь в прицеле',...(id<4?{restfire:'С сошек'}:{})}],['Обращение',{reload:id<3?'Укладка ленты':'Перезарядка',empty:'С пустым оружием',inspect:'Осмотр',idle:'Стойка'}]];
 const visible=()=>Object.assign({},...actions().map(e=>e[1]));
 function camera(){
  v.mode=mode; v.angle=(id===0?1:-1)*1.86;v.pitch=.27;v.fpX=v.fpY=0;v.zoom=[1,1];
  if(mode==='macro'){v.angle=id===0?.81:-.66;v.pitch=id===0?.075:.21;v.zoom[1]=.9}
  if(mode==='stand'){v.angle=(id===0?1:-1)*1.57;v.pitch=.082}
  if(['rush','movefire','sprint','walk'].includes(name)&&mode!=='stand'&&mode!=='macro'){v.angle=1.10;v.pitch=.09}
 }
 function resetMarks(){
  const d=clip.duration,k=name==='empty'?.831:1;
  if(['empty','reload'].includes(name)&&id<3)marks=[[.147*k*d,'Крышка'],[.464*k*d,'Смена короба'],[.655*k*d,'Хват'],[.706*k*d,'Укладка'],[.77*k*d,'Освобождение руки'],[.886*k*d,'Закрытие']];
  else if(name==='rush')marks=[[.72,'Бег'],[1.32,'Торможение'],[1.70,'Вынос'],[clip.shots[0]+.021,'Первый выстрел'],[clip.shots.at(-1)+.17,'Возврат']];
  else if(clip.shots.length)marks=[[Math.max(0,clip.shots[0]-.042),'До выстрела'],[clip.shots[0]+.022,'Вспышка'],[clip.shots[0]+.087,'Отдача'],[clip.shots.at(-1)+(id===5?.43:.23),id===5?'Цевьё':'Возврат']];
  else marks=[[.19*d,'Начало'],[.49*d,'Середина'],[.84*d,'Завершение']];
  ui.events.replaceChildren();el('span',ui.events,'Кадры').className='sub';
  for(let [s,k] of marks){let b=el('button',ui.events,k);b.onclick=()=>seek(s)}
 }
 function controls(){
  let group=finishes[id];if(!ars24New&&id<4)group=['Исходная палитра студии','383f4e','414a5b','846047'];
  ui.colors.replaceChildren();ui.grade.textContent=group[0];for(let color of group.slice(1))el('i',ui.colors,'').style.background='#'+color;
  ui.gun.textContent=items[id].title;
  [...ui.guns.children].forEach((a,i)=>set(a,i===id));
  for(let a of ui.views.children)set(a,a.dataset.mode===mode);
  for(let a of ui.actions.querySelectorAll('button'))set(a,a.dataset.action===name);
  set(ui.old,!ars24New);set(ui.fresh,ars24New);set(ui.center,center);
  ui.mode.value=mode;ui.mob.value=name;ui.center.disabled=!['pair','fp'].includes(mode);
 }
 function draw(){
  renderer.paint(id,clip,t,v);
  ui.v1.hidden=!['pair','fp'].includes(mode);ui.v3.hidden=!['pair','tp'].includes(mode);
  ui.cross.hidden=!center||ui.v1.hidden;ui.cross.className=mode;
  ui.run.textContent=playing?'Ⅱ':'▶';
  ui.pos.value=t/clip.duration;ui.clock.textContent=fmt(t)+' / '+fmt(clip.duration)+' с';
  ui.label.textContent=mode==='stand'?items[id].title+'   ·   '+(ars24New?'B':'A'):(mode==='macro'?'Крупный план   /   ':'')+visible()[name];
  for(let i=0;i<marks.length;i++)set(ui.events.children[i+1], Math.abs(marks[i][0]-t)<.036)
 }
 function seek(s){t=clamp(s,0,clip.duration);playing=false;draw()}
 function select(a,cam,auto=false,phase=0){
  name=a;mode=cam;clip=timeline(db,items[id],name);t=phase*clip.duration;playing=auto;stamp=0;resetMarks();camera();controls();draw()
 }
 function action(a){
  const cam=a==='reload'||a==='empty'?id<3?'macro':'pair':['sprint','walk','movefire','rush','aimfire','burst','fire','restfire'].includes(a)?'fp':'pair';
  select(a,cam,true);
 }
 function gun(n){
  id=n;ui.actions.replaceChildren();ui.mob.replaceChildren();
  for(let [grp,line] of actions()){
   el('div',ui.actions,grp).className='sub';
   for(let [a,txt] of Object.entries(line)){
    let b=el('button',ui.actions,'');el('span',b,txt);b.dataset.action=a;b.onclick=()=>action(a);
    const key={fire:'F',reload:'R',rush:'1',walk:'2',sprint:'3',movefire:'4',aimfire:'5'}[a];
    if(key)el('span',b,key).className='key';
    el('option',ui.mob,txt).value=a;
   }
  }
  let cam=mode==='macro'&&n>2?'pair':mode;
  select(visible()[name]?name:'rush',cam,playing,clip?t/clip.duration:.706)
 }
 function view(cam){
  if(cam==='stand'){select('idle','stand',false);return}
  mode=cam;camera();controls();draw()
 }
 function compare(fresh){
  let phase=t/clip.duration;globalThis.ars24New=fresh;clip=timeline(db,items[id],name);t=clip.duration*phase;resetMarks();controls();draw()
 }
 for(let [k,word] of Object.entries(perspectives)){
  const a=el('button',ui.views,word);a.dataset.mode=k;a.onclick=()=>view(k);el('option',ui.mode,word).value=k;
 }
 items.forEach((it,i)=>{const b=el('button',ui.guns,'');el('span',b,'0'+(i+1)).className='num';el('span',b,it.title);b.onclick=()=>gun(i)});
 ui.run.onclick=()=>{playing=!playing;if(t>=clip.duration)t=0;stamp=0;draw()};
 ui.back.onclick=()=>seek(t-1/60);ui.next.onclick=()=>seek(t+1/60);ui.pos.oninput=()=>seek(+ui.pos.value*clip.duration);
 ui.center.onclick=()=>{center=!center;controls();draw()};ui.reset.onclick=()=>{camera();draw()};
 ui.old.onclick=()=>compare(false);ui.fresh.onclick=()=>compare(true);
 ui.mob.onchange=()=>action(ui.mob.value);ui.mode.onchange=()=>view(ui.mode.value);
 let drag;
 const idx=e=>mode==='fp'||(mode==='pair'&&(ui.panel.classList.contains('stack')?e.offsetY<ui.screen.clientHeight/2:e.offsetX<ui.screen.clientWidth/2))?0:1;
 ui.screen.onpointerdown=e=>{drag={i:idx(e),x:e.clientX,y:e.clientY};ui.screen.setPointerCapture(e.pointerId)};
 ui.screen.onpointermove=e=>{if(!drag)return;const x=e.clientX-drag.x,y=e.clientY-drag.y;drag.x=e.clientX;drag.y=e.clientY;if(drag.i){v.angle-=x*.009;v.pitch=clamp(v.pitch+y*.007,-1.47,1.49)}else{v.fpX=clamp(v.fpX+x*.004,-1,1);v.fpY=clamp(v.fpY+y*.004,-1.24,.58)}draw()};
 ui.screen.onlostpointercapture=ui.screen.onpointerup=()=>drag=null;
 ui.screen.onwheel=e=>{e.preventDefault();const i=idx(e);v.zoom[i]=clamp(v.zoom[i]*Math.exp(-e.deltaY*.0011),.43,i?3.3:2);draw()};
 window.onkeydown=e=>{
  if(e.ctrlKey||e.altKey||e.metaKey||e.target.tagName==='SELECT')return;
  const f={KeyA:ui.old.onclick,KeyB:ui.fresh.onclick,Space:ui.run.onclick,ArrowLeft:ui.back.onclick,ArrowRight:ui.next.onclick,Digit1:()=>action('rush'),Digit2:()=>action('walk'),Digit3:()=>action('sprint'),Digit4:()=>action('movefire'),Digit5:()=>action('aimfire'),KeyR:()=>action('reload'),KeyF:()=>action('fire')}[e.code];
  if(f){e.preventDefault();f()}
 };
 function tick(ts){if(playing){let delta=stamp?Math.min(.075,(ts-stamp)*.001)*+ui.speed.value:0;stamp=ts;let next=t+delta;for(const x of clip.shots)if(t<x&&next>x+.045){next=x+.018;break}t=next%clip.duration;draw()}requestAnimationFrame(tick)}
 gun(0);ui.err.hidden=true;window.onresize=draw;requestAnimationFrame(tick);
 globalThis.lab24={jump:(n,a,m,p,b=true)=>{globalThis.ars24New=b;gun(n);select(a,m,false,p);return clip.duration},renderer,view:v,draw,seek,compare,clip:()=>clip};
}
init().catch(e=>{ui.err.textContent='Ошибка просмотра · '+e.message;console.error(e)})

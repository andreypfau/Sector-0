// A shared training lane. Static batches are reused by all four viewports.
export function rangeScene(T) {
  const scene=new T.Scene();
  scene.background=new T.Color(0xc9dce6);
  scene.fog=new T.FogExp2(0xd0e0e6,.043);
  const sun=new T.DirectionalLight(0xffefd7,2.03);
  sun.position.set(6,10,-7);
  sun.target.position.set(0,0,-2.5);
  sun.castShadow=true;
  sun.shadow.mapSize.set(1024,1024);
  Object.assign(sun.shadow.camera,{left:-7,right:7,bottom:-7,top:7,near:.1,far:28});
  sun.shadow.camera.updateProjectionMatrix();
  sun.shadow.normalBias=.012;
  sun.shadow.bias=-.0002;
  scene.add(sun,sun.target,new T.HemisphereLight(0xe4f6ff,0xd4c3a9,2.02));
  let seed=9100;
  const rnd=()=>((seed=(Math.imul(seed,1664525)+1013904223)>>>0)/4294967296);
  const pick=a=>a[Math.floor(rnd()*a.length)], int=n=>Math.floor(n*rnd());
  const rgb=n=>new T.Color(n);
  const sky=new T.SphereGeometry(66,48,36),colors=[];
  const from=rgb(0xfff0cc),to=rgb(0x5489bc),middle=rgb(0x99ccde),light=rgb(0xffefcf);
  const dir=new T.Vector3(),glow=sun.position.clone().normalize(),p=sky.attributes.position;
  for(let i=0;i<p.count;i++){
    dir.fromBufferAttribute(p,i).normalize();
    let y=Math.max(0,dir.y),c=from.clone().lerp(middle,Math.min(1,Math.sqrt(y/.27)));
    c.lerp(to,Math.min(1,Math.max(0,(y-.18)*1.45)));
    c.lerp(light,.56*Math.pow(Math.max(0,dir.dot(glow)),9));
    colors.push(c.r,c.g,c.b);
  }
  sky.setAttribute('color',new T.Float32BufferAttribute(colors,3));
  scene.add(new T.Mesh(sky,new T.MeshBasicMaterial({side:T.BackSide,vertexColors:true,depthWrite:false,fog:false})));
  const atlas=document.createElement('canvas');
  atlas.width=atlas.height=128;
  const ctx=atlas.getContext('2d');
  const paint=(x,y,w,h,c)=>{ctx.fillStyle=c;ctx.fillRect(x,y,w,h)};
  const palette=['#aba79a','#a7a69d','#afaea3','#797e7a','#505e5e','#89995a','#535f38','#4d7351',
    '#536e41','#405940','#95724d','#5b4636','#eae3c9','#f69344','#697f82','#827e70'];
  palette.forEach((color,i)=>{
    ctx.save();ctx.translate(i%4*32,(i>>2)*32);ctx.scale(2,2);
    ctx.beginPath();ctx.rect(0,0,16,16);ctx.clip();paint(0,0,16,16,color);
    for(let n=0;n<94;n++){
      const width=i===10?1:1+int(2),height=i===10?1+int(6):1;
      ctx.globalAlpha=(i>4&&i<10?.27:.115)*rnd();
      paint(int(16),int(16),width,height,rnd()<.48?'#121b1d':'#fff4cf');
    }
    ctx.globalAlpha=1;
    if(i<=4||i===15){
      paint(0,0,16,1,'#1519211b');paint(0,0,1,16,'#15192122');
      paint(1,1,15,1,'#fff2dc11');paint(1,1,1,15,'#fff2dc14');
      for(let j=0;j<4;j++)paint(int(14),int(16),1+int(3),1,'#263b3b14');
    }
    if(i===10||i===11)for(let y=0;y<16;y+=4){
      paint(0,y,16,1,'#21160e66');paint(0,y+1,16,1,'#ffecb518');
    }
    if(i===14)for(let x=0;x<16;x+=4){
      paint(x,0,1,16,'#1727284f');paint(x+1,0,1,16,'#fff5cd1f');
    }
    ctx.restore();
  });
  const tex=new T.CanvasTexture(atlas);tex.colorSpace=T.SRGBColorSpace;
  tex.magFilter=T.NearestFilter;tex.minFilter=T.NearestMipmapLinearFilter;
  function batch(){return {p:[],uv:[],col:[],idx:[]}}
  const terrain=batch(),objects=batch(),ledge=batch(),air=batch();
  function quad(b,i,c,a,e,f,g){
    const j=b.p.length/3, u=i%4/4+.004,v=1-(i>>2)/4-.004;
    b.p.push(...a,...e,...f,...g);b.idx.push(j,j+1,j+2,j,j+2,j+3);
    b.uv.push(u,v-.242,u+.242,v-.242,u+.242,v,u,v);
    for(let n=0;n<4;n++)b.col.push(c.r,c.g,c.b);
  }
  const white=rgb(0xffffff),tone=v=>white.clone().multiplyScalar(v);
  function block(x,y,z,w,h,d,i=12,c=white,side=i,b=objects,faces=31) {
    const l=x-w*.5,r=x+w*.5,n=z-d*.5,s=z+d*.5,t=y+h;
    if(faces&1)quad(b,i,c,[l,t,s],[r,t,s],[r,t,n],[l,t,n]);
    if(faces&2)quad(b,side,c,[l,y,s],[r,y,s],[r,t,s],[l,t,s]);
    if(faces&4)quad(b,side,c,[r,y,n],[l,y,n],[l,t,n],[r,t,n]);
    if(faces&8)quad(b,side,c,[r,y,s],[r,y,n],[r,t,n],[r,t,s]);
    if(faces&16)quad(b,side,c,[l,y,n],[l,y,s],[l,t,s],[l,t,n]);
    if(faces&32)quad(b,side,c,[l,y,n],[r,y,n],[r,y,s],[l,y,s]);
  }
  for(let i=0;i<18;i++){
    const a=i*2.39996,r=32+rnd()*14,x=Math.sin(a)*r,z=Math.cos(a)*r,y=6.2+rnd()*14;
    for(let j=-2;j<=2;j++)block(x+j*2.35,y+rnd()*.4,z+rnd()*2.8,4.7,(1.1+rnd()*2.5)*(1-.18*Math.abs(j)),5,12,rgb(0xfffaeb),12,air,63);
  }
  // A continuous horizon beneath the distant woods, including the rear of the runway.
  block(0,-.22,0,96,.205,96,7,tone(.68),7,terrain,1);
  for(let i=0;i<54;i++){
    const angle=i*2.39996,rad=22+rnd()*14,x=Math.sin(angle)*rad,z=Math.cos(angle)*rad;
    const h=3+int(6);
    for(let k=0;k<4;k++)block(x,k*h*.21,z,8-k,.22*h,7-k,8,tone(.52+.06*k),9,terrain);
  }
  for(let z=-24;z<20;z++)for(let x=-20;x<=20;x++){
    let lane=Math.abs(x)<=2, verge=Math.abs(x)===3;
    const i=lane?pick([0,1,2,1,0]):verge?15:pick([5,5,6,5]);
    const v=(.9+.11*rnd())*(lane?1:verge?.8:.73);
    block(x,-.25,z,1,.25,1,i,tone(v),i,terrain,1);
    if(verge)block(x*.86,0,z,.17,.13,.998,3,tone(.91),4,terrain);
    if(!lane&&!verge&&rnd()<.17)for(let k=0;k<4;k++){
      const x0=x+(rnd()-.5)*.43,z0=z+(rnd()-.5)*.4;
      block(x0,0,z0,.04,.08+rnd()*.20,.042,pick([5,7,8]),tone(.84),7,terrain);
    }
    if(Math.abs(x)===2){
      block(x*.99,0,z,.092,.002,.99,12,tone(.84),12,terrain,1);
      const big=z%5===0;
      block(x*.92,0,z,big?.41:.20,.0025,big?.085:.047,big?13:12,tone(.93),12,terrain,1);
      block(x*1.14,0,z,.127,.002,.68,13,tone(.82),13,terrain,1);
    }
  }
  // Pines around all sides keep the horizon populated as the review camera rotates.
  for(let i=0;i<81;i++){
    let a=i*2.39996,r=12+rnd()*12,x=Math.sin(a)*r,z=Math.cos(a)*r-2;
    if(Math.abs(x)<4&&z<0)z-=6;
    let h=4+rnd()*7;
    // Ground foliage masks the far horizon while keeping the foot track open.
    const low=1+rnd()*1.7;
    block(x,0,z,2.4,low,2.7,pick([7,9,8]),tone(.65),7,terrain);
    block(x-.5,.02,z,3.8,low*.66,2.1,8,tone(.75),7,terrain);
    block(x+.25,.01,z,1.8,low*1.14,1.9,8,tone(.85),8,terrain);
    block(x,0,z,.43,h*.77,.43,11,tone(.65),11,terrain);
    for(let j=0;j<5;j++){
      const w=(1.03-j*.18)*Math.sqrt(h)*1.19,t=h*(.33+j*.133),c=tone(.72+j*.087),idx=pick([7,9,7,8]);
      for(let k=0;k<2;k++){
        const d=w*(1-.37*k),b=w*(.58+.42*k);
        block(x+(rnd()-.5)*.19,t+rnd()*.17,z+(rnd()-.5)*.19,d,h*.152,b,idx,c,idx,terrain,63);
      }
    }
  }
  for(let i=-12;i<=12;i++){
    for(let j=0;j<2;j++)block(i,j,-14,1,1,1,j===0?4:3,tone(.8+rnd()*.12));
    block(i,2,-14,1,.16,1.08,4);
    if(i%4===0)block(i,0,-13.48,.29,2.21,.19,4);
  }
  for(const s of [-1,1]){
    for(let z=-12;z<=10;z++){
      const i=z%3===0;
      if(i||z===10)block(8*s,0,z,.18,1.44,.18,4);
      for(const y of [.39,.94])block(8*s,y,z,.1,.18,1,15);
    }
    for(const z of [-8,-3,2,7]){
      block(2.94*s,0,z,.35,.048,.35,4);
      for(let i=0;i<5;i++)block(2.94*s,.048+i*.087,z,.25-.035*i,.087,.25-.035*i,i===2?12:13);
    }
    const x=5.1*s;
    block(x,0,-11,5.1,2.4,2.37,14,tone(s<0?.94:.85));
    for(let j=0;j<2;j++){
      block(x,j*2.26,-11,5.18,.15,2.44,4);
      block(x+(j-.5)*4.98,0,-11,.14,2.42,2.45,3);
    }
    block(x+1.6,1.67,-9.79,.57,.3,.04,12);
    block(6.6*s,0,-12,.18,6,.18,4);
    block(6.6*s,6,-11.72,1.36,.25,.83,4,white,4,objects,63);
    block(6.6*s,5.94,-11.72,1.18,.064,.67,12,white,12,objects,63);
  }
  function crate(x,y,z){
    block(x,y,z,1.06,1.06,1.06,10,white,10,objects,63);
    for(const a of [-1,1]){
      block(x+.47*a,y,z,.089,1.084,1.108,11);
      block(x,y+.48+.472*a,z,1.112,.095,1.1,10,tone(.74));
    }
  }
  for(const [x,z] of [[-5,-8],[5.3,-4.8],[-5.7,3.8],[5,4.5]]){
    crate(x,0,z);crate(x,0,z-1.11);crate(x,1.085,z);
  }
  // Edges lie exactly at z=-0.42 and y=2. A small inset separates the two courses.
  for(let z=0;z<3;z++)for(let y=0;y<2;y++)for(let x=-1;x<=1;x++){
    const d=-.92-z;
    block(x,y,d,1,1,1,3,tone(.87+.09*rnd()),4,ledge);
    if(!z)block(x,y+.84,-.416,.985,.068,.008,13,white,13,ledge);
    if(Math.abs(x)===1)block(x*1.504,y+.84,d,.008,.068,.985,13,white,13,ledge);
    if(y===1&&!z)block(x,2,-.472,.992,.002,.103,13,white,13,ledge,1);
  }
  const rail=batch();
  for(let x=-1;x<=1;x++){
    block(x,0,-.92,1,1,1,3,tone(.91+.03*x),4,rail);
    for(const s of [-1,1]){
      block(x,.81,-.92+s*.504,.99,.065,.008,13,white,13,rail);
      block(x,1,-.92+s*.448,.994,.002,.103,13,white,13,rail,1);
    }
    if(x)block(x*1.504,.81,-.92,.008,.065,.989,13,white,13,rail);
  }
  let obstacle,barrier;
  for(const b of [terrain,objects,ledge,rail,air]){
    const g=new T.BufferGeometry();
    g.setAttribute('position',new T.Float32BufferAttribute(b.p,3));
    g.setAttribute('color',new T.Float32BufferAttribute(b.col,3));
    g.setAttribute('uv',new T.Float32BufferAttribute(b.uv,2));
    g.setIndex(b.idx);g.computeVertexNormals();
    const m=b===air?new T.MeshBasicMaterial({vertexColors:true}):new T.MeshLambertMaterial({vertexColors:true,map:tex});
    const mesh=new T.Mesh(g,m);
    mesh.castShadow=b===objects||b===ledge||b===rail;
    mesh.receiveShadow=b!==air;
    if(b===ledge)obstacle=mesh;
    if(b===rail)barrier=mesh;
    scene.add(mesh);
  }
  // Painted crate markings and lane numbers, drawn at the same texel density as the ground.
  for(const s of [-1,1]){
    const panel=document.createElement('canvas')
    panel.width=128;panel.height=56
    const g=panel.getContext('2d')
    g.fillStyle='#28363a';g.fillRect(0,0,128,56)
    g.fillStyle='#e87532';g.fillRect(0,0,9,56)
    g.fillStyle='#c2cdc7';g.fillRect(16,7,103,2)
    g.font='900 30px Consolas, monospace';g.fillStyle='#f8eed8';g.fillText(s>0?'02':'01',15,40)
    g.font='900 12px Consolas, monospace';g.fillText('SECTOR',62,24)
    g.fillStyle='#ec874d'
    for(let n=0;n<6;n++)for(let y=0;y<8;y++)g.fillRect(65+n*9-(y>>1),31+y,5,1)
    g.fillStyle='#c2cdc7';g.fillRect(16,46,103,2)
    const map=new T.CanvasTexture(panel);map.colorSpace=T.SRGBColorSpace
    map.magFilter=T.NearestFilter;map.minFilter=T.NearestMipmapLinearFilter
    const sign=new T.Mesh(new T.PlaneGeometry(1.75,.766),new T.MeshLambertMaterial({map}))
    sign.position.set(5*s,1.47,-9.73);scene.add(sign)
  }
  return {scene,obstacle,barrier};
}

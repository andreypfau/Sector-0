"""Second pass over a staged export. Run via rebuild.py."""
from pathlib import Path
import sys
import json
import runpy
import subprocess
import tempfile
import shutil
import numpy as np
from PIL import Image
from scipy.spatial.transform import Rotation

HERE = Path(__file__).resolve().parent
SOURCE = HERE.parent/'arms20/export20'
PALETTES = {
    's0_pkm': ('363839','82472a','515840'),
    's0_m249': ('42413b','3c3b33','756442'),
    's0_m240b': ('35393b','2d3030','535843'),
    's0_rpk74': ('343539','783520','5b3027')
}
check = runpy.run_path(str(HERE/'check-belts.py'))['check']

def linear(c):
    return np.where(c<=.04045,c/12.92,((c+.055)/1.055)**2.4)

def finish(color, xyz, part, piece, id_, low):
    """The material colors and grain in finish.js, baked before game lighting."""
    steel,wood,box=(linear(np.array(list(bytes.fromhex(c)))/255.) for c in PALETTES[id_])
    original = linear(color/255.)**.45454
    luma = original @ [.29,.56,.15]
    grain = np.clip((luma-.205)*3.95,-.65,1.22)
    a = np.clip((original[:,0]-original[:,2]-.04)/.097,0,1)
    honey = a*a*(3-2*a)
    y,z = xyz[:,1],xyz[:,2]
    tint = np.tile(steel,(len(xyz),1))
    tint[z<-8]*=.86
    tint[((z>11.1)|(y<5.56))&(honey<.06)]*=.68
    if id_ in ('s0_pkm','s0_rpk74'):
        tint+=(wood-tint)*honey[:,None]
        grain*=np.where((part==4)|(part==5),1.,1.-honey*.52)
    else:
        tint[(z<-2)&(z>-11)&(y<7.7)]=wood
    tint[part==8]*=1.56
    tint[part==3]*=1.19
    tint[part==5]=box
    tint[(part==5)&((y<low)|(luma<.09))]*=.5
    grain[part==5]*=.64
    belt=part==4
    tint[belt]=np.array([[.39,.21,.071],[.56,.36,.15],[.026,.028,.028],
                         [.395,.115,.044],[.026,.028,.028]])[piece[belt]]
    grain[belt]*=.33
    rgb=np.clip(tint*(1.+grain[:,None]),0,1)
    return np.rint(255*np.where(rgb<=.0031308,12.92*rgb,1.055*rgb**(1/2.4)-.055)).astype('u1')

def recolor(model, verts, file):
    # The source atlas reuses regions across parts. Allocate a separate tile
    # per original face, with a 1px replicated border against sampling seams.
    original=np.asarray(Image.open(file))
    h,w=original.shape[:2]
    faces=verts.reshape(-1,4,9)
    uv=faces[:,:,6:8]*[w,h]
    assert np.allclose(uv[:,0,0],uv[:,2,0]) and np.allclose(uv[:,0,1],uv[:,1,1])
    origin=uv[:,0].astype(int)
    extent=uv[:,3].astype(int)-origin+1
    assert (extent>=1).all()
    xy=np.empty_like(origin)
    x=y=line=0
    for i in np.argsort(-extent[:,1],kind='stable'):
        dx,dy=extent[i]+2
        if x+dx>w:
            y+=line
            x=line=0
        xy[i]=[x+1,y+1]
        x+=dx
        line=max(line,dy)
    height=int(y+line)
    atlas=np.zeros((height,w,4),'u1')
    square=extent+2
    counts=np.prod(square,axis=1)
    idx=np.repeat(np.arange(len(faces)),counts)
    off=np.arange(len(idx))-np.repeat(np.cumsum(counts)-counts,counts)
    target=np.column_stack((off%square[idx,0],off//square[idx,0]))-1
    cell=np.clip(target,0,extent[idx]-1)
    ox,oy=(cell+origin[idx]).T
    tx,ty=(target+xy[idx]).T
    # Each source quad uses four corners (0,0), (1,0), (0,1), (1,1).
    f=(cell+.5)/extent[idx]
    pos=faces[:,0,:3][idx].copy()
    for k in range(2):
        pos+=(faces[:,k+1,:3]-faces[:,0,:3])[idx]*f[:,k,None]
    az,ay=model['anchor']
    pos=pos/model['scale']+[0,ay,az]
    parts=faces[:,0,8].astype(int)
    piece=np.zeros(len(faces),int)
    piece[parts==4]=np.arange((parts==4).sum())//6%5
    mag=next(p for p in model['parts'] if p['name']=='mag')
    atlas[ty,tx,:3]=finish(original[oy,ox,:3],pos,parts[idx],piece[idx],model['id'],mag['bounds'][1]+.3)
    atlas[ty,tx,3]=original[oy,ox,3]
    faces[:,:,6:8]=(uv+(xy-origin)[:,None,:])/[w,height]
    Image.fromarray(atlas).save(file)

def articulated(model, vertices, indices, bind):
    # All links use the same five original cuboids. The connector sits half
    # a pitch behind each round and follows its local tangent. The atlas is shared.
    old=np.flatnonzero(vertices[:,8]==4)
    start=old[0]
    assert len(old)==44*24 and old[-1]==len(vertices)-1
    idx=indices[indices>=start]-start
    assert len(idx)==44*36 and idx[:180].max()==119
    unit=vertices[start:start+120].copy()
    pivot=next(p['pivot'] for p in model['parts'] if p['name']=='belt')
    scale=model['scale']
    az,ay=model['anchor']
    unit[:,:3]-=(np.array(pivot)-[0,ay,az])*scale
    unit[96:,:2]-=unit[96:,:2].mean(axis=0)+[0,scale*.491*.5]
    assert bind.shape==(24,8)
    parts=[vertices[:start]]
    triangles=[indices[indices<start]]
    for i,row in enumerate(bind):
        v=unit.copy()
        q=Rotation.from_quat(row[3:7])
        v[:,:3]=q.apply(v[:,:3])+row[:3]
        v[:,3:6]=q.apply(v[:,3:6])
        v[:,8]=11+i
        parts.append(v)
        triangles.append(idx[:180]+start+120*i)
    return np.concatenate(parts),np.concatenate(triangles).astype('<u4')

def prepare(bake, entry, folder, original):
    id_=entry['id']
    src=SOURCE/entry['folder']
    model=json.loads((src/'model.json').read_text('utf8'))
    stage=folder/id_
    stage.mkdir(exist_ok=True)
    # Use the same importer and the original source tracks for every other clip.
    for f in ['model.json']+[c['file'] for c in entry['clips'] if c['name'] in bake.CLIPS]:
        if not (stage/f).exists():
            shutil.copyfile(src/f,stage/f)
    bake.bake(stage,entry)
    out=folder/'assets/weapons'/id_/'arsenal20'
    manifest=out/'manifest.json'
    meta=json.loads(manifest.read_text('utf8'))
    existing=json.loads((original/'manifest.json').read_text('utf8'))
    assert meta['clips']==existing['clips']
    skip=sum(c['frames'] for c in meta['clips'][:2])*32*32 if id_!='s0_rpk74' else 0
    assert (original/'motion.bin').read_bytes()[skip:]==(out/'motion.bin').read_bytes()[skip:], 'unexpected non-reload motion edits'
    data=(out/'mesh.bin').read_bytes()
    n=meta['vertices']
    verts=np.frombuffer(data,'<f4',n*9).reshape(n,9).copy()
    indices=np.frombuffer(data,'<u4',offset=n*36)
    recolor(model,verts,out/'atlas.png')
    if id_!='s0_rpk74':
        bind=np.array(json.loads((stage/'bind.json').read_text('utf8')))
        verts,indices=articulated(model,verts,indices,bind)
        meta.update(belt_links=len(bind),vertices=len(verts))
        shutil.copyfile(stage/'belt.bin',out/'belt.bin')
        manifest.write_text(json.dumps(meta,indent=2)+'\n',encoding='utf8')
    (out/'mesh.bin').write_bytes(verts.tobytes()+indices.tobytes())
    check(out,id_)
    return out

def main(repo,write):
    sys.dont_write_bytecode=True
    sys.path.insert(0,str(repo/'tools'))
    import import_arsenal20 as bake
    index=json.loads((SOURCE/'index.json').read_text('utf8'))
    with tempfile.TemporaryDirectory(dir=repo,prefix='s0-belts-') as name:
        folder=Path(name)
        bake.ROOT=folder
        subprocess.run(['node',str(HERE/'export-belts.cjs'),name],check=True)
        changed=[]
        for id_ in PALETTES:
            entry=next(x for x in index['models'] if x['id']==id_)
            dst=repo/'assets/weapons'/id_/'arsenal20'
            out=prepare(bake,entry,folder,dst)
            for f in sorted(out.iterdir()):
                current=dst/f.name
                if current.exists() and current.read_bytes()==f.read_bytes():
                    continue
                changed.append((f,current))
        print(len(changed),'files to update')
        if write:
            for src,dst in changed:
                shutil.copyfile(src,dst)
                assert src.read_bytes()==dst.read_bytes()
            print('Updated and verified',len(changed),'files.')

if __name__=='__main__':
    main(Path(sys.argv[1]).resolve(),'--write' in sys.argv[2:])

"""Bake the unpacked Arsenal-20-Motion export into game assets. Python 3 + numpy, scipy, pillow.
Usage: python tools/import_arsenal20.py <directory containing index.json>
"""
import base64
import io
import json
from pathlib import Path
import sys
import numpy as np
from PIL import Image
from scipy.spatial.transform import Rotation

ROOT = Path(__file__).resolve().parents[1]
PARTS = ['body', 'legL', 'legR', 'lid', 'belt', 'mag', 'pump', 'camera', 'bolt', 'seat', 'round']
CLIPS = ['empty','reload','inspect','draw','focus','stow','idle','walk','sprint','fire',
         'check','adswalk','deploy','fold','cycle','last','wall','strafe','vault','mantle','jump','roll','bash','swap']
LOOSE = {'s0_m24':5.21, 's0_rift':4.78, 's0_taiga':4.39, 's0_nocturne':4.26}


def pixels(url):
    return Image.open(io.BytesIO(base64.b64decode(url.split(',')[1]))).convert('RGBA')


def bake(source, entry):
    model = json.loads((source/'model.json').read_text('utf8'))
    id_ = model['id']
    out = ROOT/'assets/weapons'/id_/'arsenal20'
    out.mkdir(parents=True, exist_ok=True)
    s = model['scale']
    az, ay = model['anchor']
    anchor = np.array([0,ay,az])
    def local(p):
        return (np.asarray(p)-anchor)*s

    tracks = entry['tracks']
    assert tracks[21:25] == ['weapon','camera','bench','shell']
    clips = {}
    for c in entry['clips']:
        if c['name'] not in CLIPS:
            continue
        data = np.fromfile(source/c['file'], '<f4').reshape(c['frames'], c['stride'])
        poses = data[:,:-3].reshape(c['frames'], len(tracks), 11)
        assert np.isfinite(data).all()
        clips[c['name']] = (c['duration'], poses)
    rest = clips['idle'][1][0]
    tex = pixels(model['texture'])
    w,h = tex.size
    atlas = Image.new('RGBA',(w,h+16))
    atlas.paste(tex)
    vertices, indices = [], []
    def add(part, xyz, uv, idx):
        tri = idx.astype(int).reshape(-1,3)
        a,b,c = xyz[tri].transpose(1,0,2)
        normals = np.zeros_like(xyz)
        np.add.at(normals, tri, np.cross(b-a,c-a)[:,None])
        norms = np.linalg.norm(normals,axis=-1)
        normals[norms<1.e-12] = [0,1,0]
        normals /= np.linalg.norm(normals,axis=-1,keepdims=True)
        indices.append(idx.astype('<u4')+sum(len(v) for v in vertices))
        vertices.append(np.column_stack((xyz,normals,uv,np.full(len(xyz),part))))

    meta = dict(id=id_,scale=s,muzzle=local(model['muzzle']).tolist(),
                iron=local([0,*model['display'][:2]]).tolist(), clips=[],
                scoped=id_ in ('s0_m24','s0_sv98','s0_m82','svds','awm_338'))
    pivots = np.zeros((11,3))
    for p in model['parts']:
        name = p['name']
        ix = PARTS.index(name)
        bind = rest[tracks.index(name)]
        def unpack(field,dim,dtype='<f4'):
            return np.frombuffer(base64.b64decode(p[field]),dtype).astype(np.float64).reshape(-1,dim)
        pos = unpack('p',3)
        pos = local(Rotation.from_quat(bind[3:7]).apply(pos-p['pivot'])+bind[:3])
        lo,hi = pos.min(axis=0),pos.max(axis=0)
        pivots[ix] = local(bind[:3])
        if name == 'mag':
            pivots[ix] = (lo+hi)*.5
        elif name == 'bolt':
            meta['port'] = [max(.022,hi[0]*.78),meta['muzzle'][1],(lo[2]+hi[2])*.5]
        uv = unpack('u',2)
        if 'texture' in p:
            x = 16*ix
            atlas.paste(pixels(p['texture']).resize((16,16),Image.Resampling.NEAREST),(x,h))
            uv[:,0] = (x+.5+uv[:,0]*15)/w
            uv[:,1] = (h+.5+(1-uv[:,1])*15)/(h+16)
        else:
            uv[:,1] = (1-uv[:,1])*h/(h+16)
        add(ix, pos, uv, unpack('i',1,'<u2').ravel())
    shells = [a[a[:,24,10]>.5,24,7:10] for _,a in clips.values() if a[:,24,10].max()>.5]
    if shells:
        assert 'round' not in tracks
        dims = shells[0][0]
        tube = dims[0]>.7
        # Three small hard-edged cuboids, in the same coordinates as the studio's loose round.
        tip = .91 if tube else .58
        for n,(width,length,z,color) in enumerate([
            (.97,.76,-.015,'#9e3b24' if tube else '#b57b37'),
            (1,.13,.42,'#e8b266'),(tip,.14,-.42,'#702d20' if tube else '#9b5632')]):
            atlas.paste(color,(16*n,h,16*n+16,h+16))
            for axis in range(3):
                for sign in (-1,1):
                    face = np.roll([[sign,a,b] for a,b in [(-1,-1),(1,-1),(1,1),(-1,1)]],axis,axis=1)
                    xyz = (face*[width,width,length]*.5+[0,0,z])*s*dims
                    idx = np.array([0,1,2,2,3,0])[::sign]
                    add(10,xyz,np.tile([(16*n+8)/w,(h+8)/(h+16)],(4,1)),idx)
    if 'mag' not in tracks:
        pivots[5] = meta['port']
    meta['pivots'] = pivots.tolist()
    atlas.save(out/'atlas.png')
    mesh = np.concatenate(vertices).astype('<f4')
    assert np.isfinite(mesh).all()
    meta['vertices'] = len(mesh)
    with (out/'mesh.bin').open('wb') as f:
        mesh.tofile(f)
        np.concatenate(indices).astype('<u4').tofile(f)
    with (out/'motion.bin').open('wb') as f:
        for name in CLIPS:
            if name not in clips:
                continue
            duration, a = clips[name]
            b = np.zeros((len(a),32,8),'<f4')
            b[:,:,6:] = 1
            b[:,:22,:7] = a[:,:22,:7]
            b[:,:21,7] = a[:,:21,7]
            b[:,21,7] = a[:,21,10]
            b[:,28,:7] = a[:,22,:7]
            for k,part in enumerate(tracks[26:],26):
                dest = b[:,21+PARTS.index(part)]
                delta = Rotation.from_quat(a[:,k,3:7])*Rotation.from_quat(rest[k,3:7]).inv()
                dest[:,:3] = local(a[:,k,:3])-delta.apply(local(rest[k,:3]))
                dest[:,3:7] = delta.as_quat()
                dest[:,7] = a[:,k,10]
            if shells:
                b[:,31,:7] = a[:,24,:7]
                b[:,31,:3] = local(a[:,24,:3])
                b[:,31,7] = a[:,24,10]
            rec = dict(name=name,duration=duration,frames=len(b))
            if name in ('deploy','fold'):
                rec['surface'] = float(a[-1 if name=='deploy' else 0,23,1])
            if name in ('empty','reload') and id_ in LOOSE:
                start,stop = (.205,.797) if id_=='s0_m24' else (.079,.756 if name=='empty' else .947)
                begin = start+(stop-start)*.134
                factor = LOOSE[id_]/duration if name=='empty' else 1
                rec['feed'] = [begin*factor,(stop-begin)*factor/(3 if name=='empty' else 2),1-(1-stop)*factor]
            meta['clips'].append(rec)
            assert np.isfinite(b).all()
            b.tofile(f)
    (out/'manifest.json').write_text(json.dumps(meta,indent=2)+'\n',encoding='utf8')
    print(id_, len(mesh), len(meta['clips']))


if __name__ == '__main__':
    source = Path(sys.argv[1])
    index = json.loads((source/'index.json').read_text('utf8'))
    assert index['version']==20 and len(index['models'])==22
    for item in index['models']:
        bake(source/item['folder'],item)

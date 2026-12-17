"""Verify the runtime binary data and reconstruct belt articulation at every frame."""
from pathlib import Path
import json
import sys
import numpy as np
from PIL import Image
from scipy.spatial.transform import Rotation

def check(out, id_):
    manifest = json.loads((out/'manifest.json').read_text('utf8'))
    assert manifest['id'] == id_
    raw = (out/'mesh.bin').read_bytes()
    n = manifest['vertices']
    verts = np.frombuffer(raw, '<f4', n * 9).reshape(n, 9)
    idx = np.frombuffer(raw, '<u4', offset=n*36)
    assert np.isfinite(verts).all() and len(idx)==n*3//2 and idx.max()<n
    assert (verts[:,6:8] > 0).all() and (verts[:,6:8] < 1).all()
    assert np.max(abs(np.linalg.norm(verts[:,3:6],axis=1)-1)) < .0001
    img = np.asarray(Image.open(out/'atlas.png'))
    xy = (verts[:,6:8]*img.shape[:2][::-1]).astype(int)
    assert np.all(img[xy[:,1],xy[:,0],3] == 255), 'transparent UV'
    clips = manifest['clips']
    motion = np.fromfile(out/'motion.bin','<f4').reshape(-1,32,8)
    assert np.isfinite(motion).all() and len(motion)==sum(c['frames'] for c in clips)
    if id_=='s0_rpk74':
        assert 'belt_links' not in manifest and (verts[:,8] < 11).all()
        print(id_, 'box magazine, palette OK')
        return
    assert manifest.get('belt_links') == 24, 'missing articulated links'
    assert [c['name'] for c in clips[:2]] == ['empty','reload']
    counts = [c['frames'] for c in clips[:2]]
    assert not np.any(verts[:,8]==4)
    links = [verts[verts[:,8]==i,:3] for i in range(11,35)]
    assert all(len(v)==120 for v in links)
    centers = np.array([v[:24].mean(axis=0) for v in links])
    frames = np.fromfile(out/'belt.bin','<f4').reshape(-1,24,8)
    assert len(frames) == 1+sum(counts)+13 and np.isfinite(frames).all()
    assert np.max(abs(np.linalg.norm(frames[:,:,3:7],axis=-1)-1)) < .0001
    shown = frames[:,:,7]>.5
    assert shown[0].sum()>7 and not shown[1].any()
    assert np.array_equal(shown[0],shown[counts[0]])
    assert np.array_equal(shown[0],shown[sum(counts)])
    rot = Rotation.from_quat(frames[:,:,3:7].reshape(-1,4))
    pos = rot.apply(np.tile(centers,(len(frames),1))).reshape(-1,24,3)+frames[:,:,:3]
    assert np.max(abs(pos[0]-centers)) < 1.e-6
    pitch = manifest['scale']*.491
    gap = np.linalg.norm(np.diff(pos,axis=1),axis=2)[shown[:,1:] & shown[:,:-1]]
    assert np.max(abs(gap-pitch))<1.e-6, 'stretched belt'
    fire = pos[-13:]
    steps = np.linalg.norm(np.diff(fire,axis=0),axis=2)
    assert .05 < np.max(steps[:,2:8])/pitch < .65, 'feed motion missing or jumping'
    for offset, length, end in [(0,counts[0],.831),(counts[0],counts[1],1)]:
        peak = int((length-1)*.706*end)+offset
        assert shown[peak+1,0] and shown[peak+1].sum()>=10
        assert pos[peak+1,0,1] > centers[0,1]+.045
        # Both wrist joints and link positions must be in the same frame.
        weapon = motion[peak,21]
        wrist = motion[peak,7 if id_=='s0_pkm' else 10,:3]
        lead = Rotation.from_quat(weapon[3:7]).apply(pos[peak+1,0])+weapon[:3]
        assert .05 < np.linalg.norm(wrist-lead) < .20
    print(id_,len(frames),'frames,',shown.sum(axis=1).max(),'max links, pitch error',
          round(float(np.max(abs(gap-pitch))*1.e6),3),'microns')

if __name__ == '__main__':
    root = Path(sys.argv[1])/'assets/weapons'
    for id_ in ('s0_pkm','s0_m249','s0_m240b','s0_rpk74'):
        check(root/id_/'arsenal20',id_)

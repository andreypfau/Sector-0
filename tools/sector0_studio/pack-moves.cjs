// Optional refresh of the actor tracks from SECTOR0_CARRY_PREVIEW. Writes a new file only.
const fs = require('node:fs');
const path = require('node:path');
const zlib = require('node:zlib');
const assert = require('node:assert/strict');
const T = require(path.join(process.env.SECTOR0_MODULES || path.join(__dirname, 'node_modules'), 'three'));

const [source, dest] = process.argv.slice(2);
if (!source || !dest) throw Error('Usage: node pack-moves.cjs carry.json new-moves.json.gz');
const baseline = JSON.parse(zlib.gunzipSync(fs.readFileSync(path.join(__dirname, 'data/moves.json.gz'))));
const moves = {};
const round = x => Math.round(x * 1e5) / 1e5;

function pack(frame) {
  const values = [], body = frame.body.flat();
  assert(body.length >= 17 * 16);
  for (let i = 0; i < 18; i++) {
    const matrix = new T.Matrix4();
    if (i < 17) matrix.fromArray(body, i * 16);
    else if (frame.held) matrix.fromArray(frame.held);
    const p = new T.Vector3(), q = new T.Quaternion(), s = new T.Vector3();
    if (matrix.determinant()) matrix.decompose(p, q, s);
    values.push(...p.toArray(), ...q.normalize().toArray(), s.x || 1);
  }
  values.push(...frame.eye, frame.pitch, frame.yaw, frame.roll, ...frame.edge, Number(!!frame.hide3p));
  assert(values.length === 154 && values.every(Number.isFinite));
  return values.map(round);
}

function family(label) {
  for (const [name, id] of [['СВДС', 'scope'], ['M249', 'heavy'], ['Тайга', 'shotgun'],
                            ['Glock', 'pistol'], ['M4', 'ar'], ['АК-', 'ak']]) {
    if (label.includes(name)) return id;
  }
  throw Error('Unknown movement family: ' + label);
}

const clips = JSON.parse(fs.readFileSync(source, 'utf8'));
for (const clip of clips) {
  const [name, label] = clip.name.split(' · ');
  const key = name.toLowerCase();
  if (!Object.hasOwn(baseline, key)) continue;
  const kind = family(label);
  assert(clip.frames.length > 1 && Number.isFinite(clip.duration) && clip.duration > 0);
  // As in the original capture, the last AK take wins when both AKs share a track.
  (moves[key] ??= {})[kind] = {duration: round(clip.duration), frames: clip.frames.map(pack)};
}
for (const [key, variants] of Object.entries(baseline)) {
  for (const kind of Object.keys(variants)) assert(moves[key]?.[kind], 'Missing track ' + key + '/' + kind);
}
fs.writeFileSync(dest, zlib.gzipSync(JSON.stringify(moves), {level: 9}), {flag: 'wx'});
console.log(clips.length, 'scenes,', Object.keys(moves).length, 'movement groups');

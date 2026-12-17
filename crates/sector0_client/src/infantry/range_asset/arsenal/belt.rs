//! Relative to the seated mesh. Each rigid round has its own orientation.
//! Only the links are sampled, so changing a pose never reskins the receiver.
use super::*;

pub(super) const LINKS: usize = 24;
const CYCLE: usize = 13;
type Chain = [RangeJoint; LINKS];
#[derive(Debug)]
pub(super) struct Belt {
    idle: Chain,
    empty: Vec<Chain>,
    reload: Vec<Chain>,
    feed: Vec<Chain>,
}

fn frame(bytes: &[u8]) -> Option<Chain> {
    if bytes.len() != LINKS * 32 {
        return None;
    }
    let mut dst = Chain::default();
    for (j, raw) in dst.iter_mut().zip(bytes.chunks_exact(32)) {
        let mut words = raw.chunks_exact(4);
        let mut next = || {
            let v = f32::from_le_bytes(words.next()?.try_into().ok()?);
            v.is_finite().then_some(v)
        };
        j.p = Vec3::new(next()?, next()?, next()?);
        let q = Quat::from_xyzw(next()?, next()?, next()?, next()?);
        j.scale = next()?;
        if j.p.length_squared() > 16.
            || !(0.9..=1.1).contains(&q.length_squared())
            || !matches!(j.scale, 0.0 | 1.0)
        {
            return None;
        }
        j.q = q.normalize();
    }
    Some(dst)
}

fn blend(a: RangeJoint, b: RangeJoint, t: f32) -> RangeJoint {
    if a.scale != b.scale {
        return if t < 0.5 { a } else { b };
    }
    RangeJoint {
        p: a.p.lerp(b.p, t),
        q: a.q.slerp(b.q, t),
        scale: a.scale,
    }
}
fn pose(track: &[Chain], phase: f32) -> Option<Chain> {
    let last = track.len().checked_sub(1)?;
    let f = phase.clamp(0., 1.) * last as f32;
    if !f.is_finite() {
        return None;
    }
    let idx = f as usize;
    let mut out = *track.get(idx)?;
    if let Some(b) = track.get(idx + 1) {
        for (x, y) in out.iter_mut().zip(b) {
            *x = blend(*x, *y, f.fract());
        }
    }
    Some(out)
}
impl Belt {
    pub(super) fn read(dir: &Path, clips: &[RangeMotionClip]) -> Option<Self> {
        let a = clips.get(RangeClip::ReloadEmpty as usize)?.frames.len();
        let b = clips.get(RangeClip::ReloadTactical as usize)?.frames.len();
        let file = dir.join("belt.bin");
        let size = (1 + a + b + CYCLE) * LINKS * 32;
        if std::fs::metadata(&file).ok()?.len() != size as u64 {
            return None;
        }
        let data = std::fs::read(file).ok()?;
        let mut iter = data.chunks_exact(LINKS * 32).map(frame);
        let idle = iter.next()??;
        let mut track = |n| (0..n).map(|_| iter.next()?).collect::<Option<Vec<Chain>>>();
        Some(Self {
            idle,
            empty: track(a)?,
            reload: track(b)?,
            feed: track(CYCLE)?,
        })
    }

    pub(super) fn apply(
        &self,
        out: &mut [Mat4],
        input: RangeEvalInput,
        phase: f32,
        live: Live,
        exit: Option<HandReturn>,
    ) {
        let age = live.shot_age.unwrap_or(input.fire_pulse * 0.15);
        let mut chain = match input.clip {
            RangeClip::ReloadEmpty => pose(&self.empty, phase),
            RangeClip::ReloadTactical => pose(&self.reload, phase),
            RangeClip::Idle if (0.0..0.12).contains(&age) => pose(&self.feed, age / 0.12),
            _ => None,
        }
        .unwrap_or(self.idle);
        if let Some(end) = exit
            && let ReturnPose::Reload { phase, empty, .. } = end.from
            && let Some(src) = pose(if empty { &self.empty } else { &self.reload }, phase)
        {
            for (dst, s) in chain.iter_mut().zip(src) {
                *dst = blend(*dst, s, end.weight());
            }
        }
        // The authority may withhold magazine state for distant observers.
        // During reload the box and leading round belong to the authored track.
        if !matches!(
            input.clip,
            RangeClip::ReloadTactical | RangeClip::ReloadEmpty
        ) && !matches!(exit.map(|e| e.from), Some(ReturnPose::Reload { .. }))
            && let Some(n) = live.belt_remaining
        {
            let count = usize::from(n) + usize::from(age < 0.08);
            for j in chain.iter_mut().skip(count) {
                j.scale = 0.;
            }
        }
        let swing = if input.clip == RangeClip::Idle && live.support == 0 && exit.is_none() {
            (input.step * std::f32::consts::TAU - 0.42).sin()
                * input.motion.clamp(0., 1.)
                * (0.0014 + 0.0018 * input.sprint.clamp(0., 1.))
        } else {
            0.
        };
        for (idx, (mat, j)) in out.iter_mut().skip(RANGE_PART_COUNT).zip(chain).enumerate() {
            let sag = (1. - (idx as f32 - 7.).abs() / 5.).max(0.);
            *mat = if j.scale < 0.5 {
                Mat4::ZERO
            } else {
                Mat4::from_rotation_translation(j.q, j.p + Vec3::new(swing, 0., swing * 0.48) * sag)
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_feed_is_rejected() {
        assert!(frame(&[0; LINKS * 32]).is_none());
        assert!(frame(&[0; 32]).is_none());
        assert!(frame(&[255; LINKS * 32]).is_none());
        assert!(pose(&[Chain::default()], f32::NAN).is_none());
    }
}

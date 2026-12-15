//! Collision limits of the rendered core, independent of the movement box.
use super::{Frames, bend, limb};
use glam::{DVec3, Quat, Vec3};

#[derive(Clone, Copy, Debug, Default)]
pub struct BodySpace {
    yaw: f32,
    // Plane distances to solid neighbours in -X, +X, -Z, +Z order.
    // Zero denotes an open side. The two bands straddle the next voxel top.
    low: [f32; 4],
    high: [f32; 4],
    split: f32,
}

const AXES: [Vec3; 4] = [Vec3::NEG_X, Vec3::X, Vec3::NEG_Z, Vec3::Z];

/// A slab or snow layer touching the soles is support, not a wall.
/// Input heights are the local upper bounds of the voxel's collision boxes.
pub fn above_support(feet_y: f64, cell_y: i32, mut tops: impl Iterator<Item = f32>) -> bool {
    let floor = (feet_y - f64::from(cell_y)) as f32;
    tops.any(|top| top > floor + 0.001)
}

#[test]
fn slabs_and_stair_treads_only_block_above_the_soles() {
    for h in [0.125_f32, 0.5, 0.875, 1.] {
        let feet = -60. + f64::from(h);
        assert!(!above_support(feet, -60, [h].into_iter()));
        assert!(above_support(feet - 0.1, -60, [h].into_iter()));
        assert!(above_support(feet, -59, [h].into_iter()));
    }
    assert!(above_support(-59.5, -60, [0.5, 1.].into_iter()));
    assert!(!above_support(-59.5, -60, [].into_iter()));
}

impl BodySpace {
    pub fn sample(feet: DVec3, yaw: f32, solid: impl Fn(i32, i32, i32) -> bool) -> Self {
        if !feet.is_finite() || !yaw.is_finite() || feet.abs().max_element() > 32_000_000. {
            return Self::default();
        }
        let cell = feet.floor().as_ivec3();
        let delta = (feet - feet.floor()).as_vec3() - Vec3::splat(0.5);
        let mut space = Self {
            yaw,
            split: 0.5 - delta.y,
            ..Self::default()
        };
        for ((lo, hi), axis) in space.low.iter_mut().zip(&mut space.high).zip(AXES) {
            let d = 0.5 - delta.dot(axis);
            if d < 0.001 {
                continue;
            }
            let n = cell + axis.as_ivec3();
            if solid(n.x, n.y, n.z) {
                *lo = d;
            }
            if solid(n.x, n.y + 1, n.z) {
                *hi = d;
            }
        }
        space
    }

    /// Keep a turned head and the three torso rings clear of nearby walls.
    /// The caller can still parent the local frames to the player's yaw.
    pub fn constrain(self, body: &mut Frames, prone: f32) {
        let mut offset = Vec3::ZERO;
        let turn = Quat::from_rotation_y(self.yaw);
        for ((lo, hi), axis) in self.low.into_iter().zip(self.high).zip(AXES) {
            if lo == 0. && hi == 0. {
                continue;
            }
            let normal = turn.inverse() * axis;
            let mut depth = 0_f32;
            for (i, m) in body.iter().take(5).enumerate() {
                let x = m.x_axis.truncate() * 0.25;
                let z = m.z_axis.truncate() * if i < 2 { 0.25 } else { 0.125 };
                let center = m.w_axis.truncate();
                let radius_y = x.y.abs() + z.y.abs();
                let end = center.dot(normal) + x.dot(normal).abs() + z.dot(normal).abs();
                if (lo > 0. && center.y - radius_y < self.split)
                    || (hi > 0. && center.y + radius_y > self.split)
                {
                    depth = depth.max(end + 0.006 - lo.max(hi));
                }
            }
            offset -= normal * depth;
        }
        if offset.length_squared() < 1e-10 {
            return;
        }
        shift_core(body, offset, prone);
    }
}

pub(super) fn shift_core(body: &mut Frames, offset: Vec3, prone: f32) {
    if prone >= 1. {
        for ring in body {
            ring.w_axis += offset.extend(0.);
        }
        return;
    }
    for ring in body.iter_mut().take(11) {
        ring.w_axis += offset.extend(0.);
    }
    // A prone pose translates along the ground as a whole. In an upright
    // pose keep the planted foot in place as far as leg length permits.
    for [a, b, c] in body
        .get_mut(11..)
        .unwrap_or_default()
        .as_chunks_mut::<3>()
        .0
    {
        let hip = a.w_axis.truncate();
        let foot = c.w_axis.truncate() + offset * prone.clamp(0., 1.);
        let knee_pole = (b.w_axis.truncate() - hip) + Vec3::NEG_Z * (0.25 * (1.0 - prone.clamp(0., 1.)));
        let adjusted = bend(hip + offset, foot, knee_pole);
        let [upper, joint, _] = limb(adjusted.root, adjusted.mid, adjusted.tip);
        *a = upper;
        *b = joint;
        c.w_axis = adjusted.tip.extend(1.);
    }
}

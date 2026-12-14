//! Only gather shapes near this body. Work relative to the spawn to retain
//! the fractional tread height even far from the world origin.
use super::{BlockPos, BlockVolume, Blocks, ColumnStore, DVec3, IVec3, Vec3};

#[derive(Clone, Copy)]
pub(super) struct Solid {
    pub min: Vec3,
    pub max: Vec3,
}
impl Solid {
    pub fn new(min: Vec3, max: Vec3) -> Self {
        Self { min, max }
    }

    pub fn below(&self, p: Vec3) -> bool {
        self.max.y <= p.y + 0.1
            && p.x >= self.min.x
            && p.x <= self.max.x
            && p.z >= self.min.z
            && p.z <= self.max.z
    }

    // Separating-axis test between a rotating cuboid and a voxel shape.
    // A sphere misses the corners of a square head when the face turns.
    pub fn resolve_box(&self, center: &mut Vec3, orientation: glam::Quat, half: Vec3) {
        let closest = center.clamp(self.min, self.max);
        if center.distance_squared(closest) >= half.length_squared() {
            return;
        }
        let delta = *center - (self.min + self.max) * 0.5;
        let extent = (self.max - self.min) * 0.5;
        let axes = [Vec3::X, Vec3::Y, Vec3::Z];
        let local = axes.map(|axis| orientation * axis);
        let mut depth = f32::INFINITY;
        let mut push = Vec3::ZERO;
        for axis in axes
            .into_iter()
            .chain(local)
            .chain(axes.into_iter().flat_map(|a| local.map(|b| a.cross(b))))
        {
            let len = axis.length_squared();
            if len < 1e-7 {
                continue;
            }
            let n = axis / len.sqrt();
            let r = half.dot(Vec3::from_array(local.map(|b| b.dot(n).abs()))) + extent.dot(n.abs());
            let distance = delta.dot(n);
            let d = r - distance.abs();
            if d <= 0. {
                return;
            }
            if d < depth {
                push = n * d.copysign(distance);
                depth = d;
            }
        }
        *center += push;
    }

    pub fn resolve(&self, p: &mut Vec3, radius: f32, previous: Vec3) {
        let d = *p - p.clamp(self.min, self.max);
        let d2 = d.length_squared();
        if d2 >= radius * radius {
            return;
        }
        if d2 > 1e-10 {
            *p += d * (radius / d2.sqrt() - 1.);
        } else {
            // Once inside, the nearest face can be a seam between two
            // neighbours. Prefer a face exposed to the last valid pose.
            let outside = previous - previous.clamp(self.min, self.max);
            if outside.length_squared() > 1e-10 {
                let axis = outside.abs().max_position();
                p[axis] = if outside[axis] > 0. {
                    self.max[axis] + radius
                } else {
                    self.min[axis] - radius
                };
                return;
            }
            // A joint can already be inside a thin shape when a chunk loads.
            let mut depth = f32::INFINITY;
            let mut normal = Vec3::Y;
            for axis in [Vec3::Y, Vec3::X, Vec3::Z] {
                for (gap, n) in [
                    ((self.max - *p).dot(axis), axis),
                    ((*p - self.min).dot(axis), -axis),
                ] {
                    if gap < depth {
                        depth = gap;
                        normal = n;
                    }
                }
            }
            *p += normal * (radius + depth);
        }
    }
}

fn shapes(
    cols: &ColumnStore,
    blocks: &Blocks,
    cell: IVec3,
    origin: DVec3,
    mut emit: impl FnMut(Solid),
) {
    if let Ok(id) = cols.block(BlockPos::new(cell.x, cell.y, cell.z)) {
        let offset = (cell.as_dvec3() - origin).as_vec3();
        for a in blocks.shape(blocks.state(id).collision_shape) {
            emit(Solid::new(
                offset + Vec3::from_array(a.min.to_array()),
                offset + Vec3::from_array(a.max.to_array()),
            ));
        }
    }
}

pub(super) fn collect(
    cols: &ColumnStore,
    blocks: &Blocks,
    origin: DVec3,
    bounds: (Vec3, Vec3),
    out: &mut Vec<Solid>,
) {
    let a = (origin + bounds.0.as_dvec3()).floor().as_ivec3() - IVec3::Y;
    let b = (origin + bounds.1.as_dvec3()).floor().as_ivec3();
    for x in a.x..=b.x {
        for z in a.z..=b.z {
            for y in a.y..=b.y {
                shapes(cols, blocks, IVec3::new(x, y, z), origin, |s| {
                    if s.max.cmpge(bounds.0).all() && s.min.cmple(bounds.1).all() {
                        out.push(s);
                    }
                });
            }
        }
    }
}

pub(super) fn surface(cols: &ColumnStore, blocks: &Blocks, point: DVec3) -> Option<(IVec3, f64)> {
    let base = (point + DVec3::Y * 0.1).floor().as_ivec3();
    let mut result = None;
    for dy in 0..=3 {
        let cell = base - IVec3::Y * dy;
        shapes(cols, blocks, cell, point, |s| {
            let top = point.y + f64::from(s.max.y);
            if s.below(Vec3::ZERO) && result.is_none_or(|(_, y)| top > y) {
                result = Some((cell, top));
            }
        });
    }
    result
}

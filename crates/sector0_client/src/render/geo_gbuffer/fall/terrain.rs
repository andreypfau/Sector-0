//! Only gather shapes near this body. Work relative to the spawn to retain
//! the fractional tread height even far from the world origin.
use super::{BlockPos, BlockVolume, Blocks, ColumnStore, DVec3, IVec3, Vec3};

pub(super) use sector0_medical::body_pose::fall::Solid;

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

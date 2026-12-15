//! Coarse multipliers for one active voxel cloud. There are no dense world grids.
//! The network layout is x-fastest, then y, then z, matching the GPU volume.
use glam::{DVec3, IVec3};
use sector0_protocol::limits::{DENSITY_CELLS as N, DENSITY_SIDE as SIDE};

#[derive(Clone, Copy, Debug)]
pub(super) enum Ripple {
    Streak(DVec3, DVec3),
    Burst(DVec3),
}

fn centre(i: usize) -> DVec3 {
    let v = DVec3::new(
        (i % SIDE) as f64,
        ((i / SIDE) % SIDE) as f64,
        (i / (SIDE * SIDE)) as f64,
    );
    (v + DVec3::splat(0.5)) * (2. / SIDE as f64) - DVec3::ONE
}

pub(super) struct Volume {
    source: DVec3,
    air: Box<[u8; N]>,
    brief: Box<[u8; N]>,
    broad: Box<[u8; N]>,
    combined: Option<Box<[u8; N]>>,
    recovering: bool,
}

impl Volume {
    pub(super) fn new(source: DVec3) -> Self {
        Self {
            source,
            air: Box::new([255; N]),
            brief: Box::new([0; N]),
            broad: Box::new([0; N]),
            combined: None,
            recovering: false,
        }
    }

    pub(super) fn grid(&self) -> Option<&[u8; N]> {
        self.combined.as_deref()
    }

    /// Sample normalized density `[0..1]` at `world_pos` matching the GPU 8×8×8 lattice.
    pub(super) fn sample_density(&self, origin: DVec3, radius: f32, world_pos: DVec3) -> f32 {
        let Some(grid) = self.combined.as_deref() else {
            return 1.0;
        };
        if !radius.is_finite() || radius <= 1e-4 {
            return 0.0;
        }
        let rel = (world_pos - origin) / f64::from(radius);
        let to_idx = |v: f64| -> usize {
            ((v * 0.5 + 0.5) * SIDE as f64)
                .floor()
                .clamp(0.0, (SIDE - 1) as f64) as usize
        };
        let x = to_idx(rel.x);
        let y = to_idx(rel.y);
        let z = to_idx(rel.z);
        f32::from(grid[x + SIDE * (y + SIDE * z)]) / 255.0
    }

    fn compose(&mut self) {
        let map = self.combined.get_or_insert_with(|| Box::new([255; N]));
        let mut implicit = true;
        self.recovering = false;
        for (((value, &air), &a), &b) in map
            .iter_mut()
            .zip(self.air.iter())
            .zip(self.brief.iter())
            .zip(self.broad.iter())
        {
            self.recovering |= a.max(b) != 0;
            *value = air.saturating_sub(a.max(b));
            implicit &= *value == 255;
        }
        if implicit {
            self.combined = None;
        }
    }

    /// Check the entire path from the emission voxel. Looking only at the
    /// eight cell centres misses a one-block partition in a larger cloud.
    pub(super) fn terrain(
        &mut self,
        origin: DVec3,
        radius: f32,
        mut solid: impl FnMut(IVec3) -> bool,
    ) -> bool {
        if !origin.is_finite() || !self.source.is_finite() || !radius.is_finite() || radius <= 0. {
            return false;
        }
        // Track drifting cloud centers so wind-carried clouds don't stay permanently occluded by old walls.
        if !solid(origin.floor().as_ivec3()) {
            self.source = origin;
        }
        let mut changed = false;
        for (i, dst) in self.air.iter_mut().enumerate() {
            let at = origin + centre(i) * f64::from(radius);
            let density = if crosses_wall(self.source, at, &mut solid) {
                0
            } else {
                255
            };
            changed |= *dst != density;
            *dst = density;
        }
        if changed {
            self.compose();
        }
        changed
    }

    pub(super) fn recover(&mut self) -> bool {
        if !self.recovering {
            return false;
        }
        let mut changed = false;
        for (brief, broad) in self.brief.iter_mut().zip(self.broad.iter_mut()) {
            // CS2-style slow refill: bullet tunnels linger ~2.6 s (`255 / 5 = 51` ticks),
            // blast clearings linger ~4.2 s (`255 / 3 = 85` ticks) before billowing back in.
            let nb = brief.saturating_sub(5);
            let nw = broad.saturating_sub(3);
            changed |= nb != *brief || nw != *broad;
            *brief = nb;
            *broad = nw;
        }
        if changed {
            self.compose();
        }
        changed
    }

    pub(super) fn imprint(&mut self, origin: DVec3, radius: f32, ripple: Ripple) -> bool {
        if !origin.is_finite() || !radius.is_finite() || radius <= 0. {
            return false;
        }
        let r = f64::from(radius);
        let (from, line, broad) = match ripple {
            Ripple::Streak(a, b)
                if a.is_finite() && b.is_finite() && a.distance_squared(b) > 1e-8 =>
            {
                (a, b - a, false)
            }
            Ripple::Burst(p) if p.is_finite() => (p, DVec3::ZERO, true),
            _ => return false,
        };
        let norm = line.length_squared().max(1e-8);
        let dist2 = |p: DVec3| {
            (p - from - line * ((p - from).dot(line) / norm).clamp(0., 1.)).length_squared()
        };
        let width = if broad {
            (0.84 * r).max(2.6)
        } else {
            (0.36 * r).max(1.35)
        };
        if dist2(origin) > (r + width).powi(2) {
            return false;
        }
        let cells = if broad {
            &mut self.broad
        } else {
            &mut self.brief
        };
        let mut changed = false;
        for (i, (dst, &air)) in cells.iter_mut().zip(self.air.iter()).enumerate() {
            if air == 0 {
                continue;
            }
            let d2 = dist2(origin + centre(i) * r) / (width * width);
            if d2 >= 1. {
                continue;
            }
            let strength = ((1. - d2) * 1.95).clamp(0., 1.);
            let weight = (strength * 255.).round() as u8;
            if *dst < weight {
                *dst = weight;
                changed = true;
            }
        }
        if changed {
            self.compose();
        }
        changed
    }
}

// Traverse actual voxel boundaries. Never skip a wall when a voxel is crossed
// diagonally. Invalid world data is bounded so one corrupt origin cannot stall a tick.
fn crosses_wall(from: DVec3, to: DVec3, solid: &mut impl FnMut(IVec3) -> bool) -> bool {
    let mut at = from.floor().as_ivec3();
    let end = to.floor().as_ivec3();
    let d = to - from;
    let step = |v: f64| {
        if v > 0. {
            1
        } else if v < 0. {
            -1
        } else {
            0
        }
    };
    let hop = IVec3::new(step(d.x), step(d.y), step(d.z));
    let stride = d.abs().max(DVec3::splat(1e-15)).recip();
    let edge = at.as_dvec3() + hop.max(IVec3::ZERO).as_dvec3();
    let mut next = (edge - from).abs() * stride;
    for _ in 0..256 {
        if at == end {
            return solid(at);
        }
        if at.x == end.x {
            next.x = f64::INFINITY;
        }
        if at.y == end.y {
            next.y = f64::INFINITY;
        }
        if at.z == end.z {
            next.z = f64::INFINITY;
        }
        let first = next.min_element();
        if next.x <= first {
            at.x += hop.x;
            next.x += stride.x;
        }
        if next.y <= first {
            at.y += hop.y;
            next.y += stride.y;
        }
        if next.z <= first {
            at.z += hop.z;
            next.z += stride.z;
        }
        if solid(at) {
            return true;
        }
        if at == end {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{DVec3, IVec3};
    use sector0_protocol::limits::DENSITY_CELLS;

    const ORIGIN: DVec3 = DVec3::new(0.5, 0.5, 0.5);

    fn missing(field: &Volume) -> usize {
        field
            .grid()
            .map_or(0, |v| v.iter().filter(|&&b| b < 230).count())
    }

    #[test]
    fn plain_air_is_implicit_and_x_is_the_fast_axis() {
        let mut v = Volume::new(ORIGIN);
        v.terrain(ORIGIN, 4., |_| false);
        assert!(v.grid().is_none());
        let points: Vec<_> = (0..DENSITY_CELLS).map(|i| centre(i)).collect();
        assert_eq!(points[0], DVec3::splat(-0.875));
        assert_eq!(points[1] - points[0], DVec3::X / 4.);
        assert_eq!(points[8] - points[0], DVec3::Y / 4.);
        assert_eq!(points[64] - points[0], DVec3::Z / 4.);
    }

    #[test]
    fn solid_sheet_thinner_than_a_cell_blocks_drift_and_opens_when_removed() {
        let mut v = Volume::new(ORIGIN);
        v.terrain(ORIGIN + DVec3::X * 0.4, 9., |b: IVec3| b.x == 1);
        let grid = v.grid().unwrap();
        for (i, &density) in grid.iter().enumerate() {
            if centre(i).x > 0. {
                assert_eq!(density, 0, "cell {i}");
            } else {
                assert_eq!(density, 255, "cell {i}");
            }
        }
        v.terrain(ORIGIN, 9., |_| false);
        assert!(v.grid().is_none());
    }

    #[test]
    fn wake_is_local_expansion_is_wider_and_both_refill() {
        let mut v = Volume::new(ORIGIN);
        let wake = Ripple::Streak(ORIGIN - DVec3::Z * 5., ORIGIN + DVec3::Z * 5.);
        assert!(v.imprint(ORIGIN, 4., wake));
        let thin = missing(&v);
        assert!((4..80).contains(&thin), "thin {thin}");
        let snapshot = v.grid().unwrap().to_owned();
        assert!(!v.imprint(ORIGIN, 4., wake));
        assert_eq!(v.grid(), Some(&snapshot));
        for _ in 0..55 {
            v.recover();
        }
        assert_eq!(missing(&v), 0);
        assert!(v.imprint(ORIGIN, 4., Ripple::Burst(ORIGIN)));
        assert!(missing(&v) > thin);
        for _ in 0..35 {
            v.recover();
        }
        assert!(missing(&v) > 0);
        for _ in 0..60 {
            v.recover();
        }
        assert!(v.grid().is_none());
    }

    #[test]
    fn distant_invalid_and_stationary_events_are_noops_and_solid_cells_stay_empty() {
        let mut v = Volume::new(ORIGIN);
        for r in [
            Ripple::Streak(ORIGIN, ORIGIN),
            Ripple::Streak(ORIGIN, DVec3::NAN),
            Ripple::Burst(DVec3::NAN),
            Ripple::Burst(DVec3::X * 100.),
        ] {
            assert!(!v.imprint(ORIGIN, 4., r));
        }
        assert!(v.grid().is_none());
        v.terrain(ORIGIN, 4., |b| b.y < 0);
        assert!(v.imprint(ORIGIN, 4., Ripple::Burst(ORIGIN)));
        for _ in 0..95 {
            v.recover();
        }
        for (i, &d) in v.grid().unwrap().iter().enumerate() {
            if centre(i).y < -0.13 {
                assert_eq!(d, 0);
            }
            if centre(i).y > 0. {
                assert_eq!(d, 255);
            }
        }
    }
}

//! Amortized 2-stage voxel cover search, lateral/overtop peek classification,
//! instant flank/destruction invalidation, and anti-repeat-peek tracking.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, Ordering};

use bevy_ecs::prelude::Resource;

use crate::destruct_plugin::is_block_ballistic_solid;
use crate::vehicle_plugin::McrsWorldVoxelQuery;

pub const MAX_COVER_SEARCHES_PER_TICK: u32 = 8;
pub const MAX_RAYS_PER_COVER_SEARCH: u32 = 12;

const STAGE1_RINGS_M: [f64; 4] = [2.5, 5.5, 9.5, 13.5];
const STAGE1_ANGLES: usize = 16;
const MAX_STAGE1_CANDIDATES: usize = 4;

const MIN_ALLY_SPACING_M: f64 = 1.8;
const MIN_SEARCH_THREAT_DIST_M: f64 = 2.5;
const MIN_VALID_COVER_THREAT_DIST_M: f64 = 2.2;
const COVER_FLANK_MIN_DOT: f32 = 0.55;

const COVER_FRONT_PROBE_M: f64 = 1.10;
const COVER_SNAP_PROBE_M: f64 = 1.75;
const COVER_WAIST_PROBE_Y: f64 = 0.75;
// Crouched torso protection height (0.80 m) sits below full 1-block walls (1.0 m)
// while rejecting half-slabs (0.5 m).
const CROUCH_PROTECT_Y: f64 = 0.80;
const STAND_PEEK_EYE_Y: f64 = 1.58;
const PEEK_EYE_Y: f64 = 1.48;
const PEEK_LATERAL_OFFSET_M: f64 = 0.95;
const THREAT_EYE_Y: f64 = 1.25;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CoverPeekKind {
    #[default]
    None,
    OverTop,
    LeftCorner,
    RightCorner,
    Both,
}

#[derive(Debug, Clone, Copy)]
pub struct ActiveCoverSlot {
    pub stand_pos: glam::DVec3,
    pub cover_block: [i32; 3],
    pub cover_normal_xz: glam::Vec3,
    pub peek_kind: CoverPeekKind,
    pub peek_left_pos: Option<glam::DVec3>,
    pub peek_right_pos: Option<glam::DVec3>,
    pub repeat_peek_count: u8,
    pub last_peek_side: i8,
}

#[derive(Debug, Clone, Default)]
pub struct NpcCoverState {
    pub slot: Option<ActiveCoverSlot>,
    pub peek_active: bool,
    pub peek_side: i8,
    pub peek_timer_s: f32,
    pub hit_while_peeking: bool,
    pub search_cooldown_s: f32,
}

/// Lock-free atomic budget shared by Phase 1 parallel cover searches.
#[derive(Resource, Debug, Default)]
pub struct CoverQueryBudget {
    pub searches_this_tick: AtomicU32,
}

impl CoverQueryBudget {
    pub fn reset_tick(&self) {
        self.searches_this_tick.store(0, Ordering::Relaxed);
    }

    pub fn try_claim_search(&self) -> bool {
        self.searches_this_tick
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                (cur < MAX_COVER_SEARCHES_PER_TICK).then_some(cur + 1)
            })
            .is_ok()
    }
}

/// Read-only voxel grid abstraction so 2-stage cover search is thread-safe in Phase 1
/// and directly unit-testable with an in-memory mock grid.
trait CoverVoxelGrid {
    fn walkable_ground_y(&self, x: f64, ref_y: f64, z: f64) -> Option<f64>;
    fn is_cover_block_solid(&self, bx: i32, by: i32, bz: i32) -> bool;
    fn is_point_solid(&self, p: glam::DVec3) -> bool;
    fn has_los(&self, from: glam::DVec3, to: glam::DVec3) -> bool;
}

impl CoverVoxelGrid for McrsWorldVoxelQuery<'_> {
    fn walkable_ground_y(&self, x: f64, ref_y: f64, z: f64) -> Option<f64> {
        super::is_tile_walkable(Some(self), x, ref_y, z)
    }

    fn is_cover_block_solid(&self, bx: i32, by: i32, bz: i32) -> bool {
        is_block_ballistic_solid(self.view, self.blocks, self.tick_broken, bx, by, bz)
    }

    fn is_point_solid(&self, p: glam::DVec3) -> bool {
        super::is_point_in_solid_block(self, p)
    }

    fn has_los(&self, from: glam::DVec3, to: glam::DVec3) -> bool {
        super::has_voxel_los(Some(self), from, to)
    }
}

#[derive(Debug, Clone, Copy)]
struct Stage1Candidate {
    stand_pos: glam::DVec3,
    cover_block: [i32; 3],
    dir_to_threat_xz: glam::DVec3,
    dist_to_threat_xz: f64,
    travel_dist: f64,
    is_tall: bool,
    stage1_score: f64,
}

/// Validates cover against enemy flanking (`dot < 0.55`), close-range rush (`< 2.2 m`),
/// and destructed cover blocks (`cover_block` or `[x, y + 1, z]` for tall cover).
#[must_use]
pub fn is_cover_valid(
    slot: &ActiveCoverSlot,
    threat_pos: glam::DVec3,
    broken: Option<&HashSet<[i32; 3]>>,
) -> bool {
    if !threat_pos.is_finite()
        || !slot.stand_pos.is_finite()
        || !slot.cover_normal_xz.is_finite()
    {
        return false;
    }
    let [bx, by, bz] = slot.cover_block;
    let is_tall_cover = !matches!(slot.peek_kind, CoverPeekKind::OverTop);
    if broken.is_some_and(|set| {
        !set.is_empty()
            && (set.contains(&[bx, by, bz])
                || (is_tall_cover && set.contains(&[bx, by.saturating_add(1), bz])))
    }) {
        return false;
    }
    let dx = threat_pos.x - slot.stand_pos.x;
    let dz = threat_pos.z - slot.stand_pos.z;
    let dist_xz = dx.hypot(dz);
    if !dist_xz.is_finite() || dist_xz < MIN_VALID_COVER_THREAT_DIST_M {
        return false;
    }
    let normal_xz = glam::Vec3::new(slot.cover_normal_xz.x, 0.0, slot.cover_normal_xz.z)
        .normalize_or_zero();
    if normal_xz.length_squared() < 1e-4 {
        return false;
    }
    let to_threat = glam::Vec3::new((dx / dist_xz) as f32, 0.0, (dz / dist_xz) as f32);
    normal_xz.dot(to_threat) >= COVER_FLANK_MIN_DOT
}

/// Picks the next peek side and world position (`-1` = left corner, `0` = over-top,
/// `+1` = right corner) with anti-repeat-peek tracking.
///
/// When `hit_while_peeking` is true or `repeat_peek_count >= max_repeat_peeks`:
/// - `CoverPeekKind::Both` flips to the opposite corner and resets the streak on the old side.
/// - Single-side cover (`OverTop`, `LeftCorner`, `RightCorner`) returns `None` so the brain
///   triggers `FlankReposition` or `FlushUtility` instead of re-peeking into a crosshair.
#[must_use]
pub fn choose_next_peek(
    slot: &mut ActiveCoverSlot,
    max_repeat_peeks: u8,
    hit_while_peeking: bool,
) -> Option<(i8, glam::DVec3)> {
    let limit = max_repeat_peeks.max(1);
    let must_switch = hit_while_peeking || slot.repeat_peek_count >= limit;

    match slot.peek_kind {
        CoverPeekKind::None => None,
        CoverPeekKind::OverTop => {
            if must_switch || !slot.stand_pos.is_finite() {
                return None;
            }
            slot.last_peek_side = 0;
            slot.repeat_peek_count = slot.repeat_peek_count.saturating_add(1);
            Some((0, slot.stand_pos))
        }
        CoverPeekKind::LeftCorner => {
            if must_switch {
                return None;
            }
            let pos = slot.peek_left_pos.filter(|p| p.is_finite())?;
            slot.last_peek_side = -1;
            slot.repeat_peek_count = slot.repeat_peek_count.saturating_add(1);
            Some((-1, pos))
        }
        CoverPeekKind::RightCorner => {
            if must_switch {
                return None;
            }
            let pos = slot.peek_right_pos.filter(|p| p.is_finite())?;
            slot.last_peek_side = 1;
            slot.repeat_peek_count = slot.repeat_peek_count.saturating_add(1);
            Some((1, pos))
        }
        CoverPeekKind::Both => {
            let left = slot.peek_left_pos.filter(|p| p.is_finite());
            let right = slot.peek_right_pos.filter(|p| p.is_finite());
            if must_switch {
                let (next_side, next_pos) = if slot.last_peek_side < 0 {
                    (1_i8, right?)
                } else {
                    (-1_i8, left?)
                };
                slot.last_peek_side = next_side;
                slot.repeat_peek_count = 1;
                Some((next_side, next_pos))
            } else {
                let (side, pos) = if slot.last_peek_side > 0 {
                    right
                        .map(|p| (1_i8, p))
                        .or_else(|| left.map(|p| (-1_i8, p)))?
                } else {
                    left.map(|p| (-1_i8, p))
                        .or_else(|| right.map(|p| (1_i8, p)))?
                };
                if side == slot.last_peek_side {
                    slot.repeat_peek_count = slot.repeat_peek_count.saturating_add(1);
                } else {
                    slot.last_peek_side = side;
                    slot.repeat_peek_count = 1;
                }
                Some((side, pos))
            }
        }
    }
}

/// Amortized 2-stage voxel cover search guaranteed to cast at most `MAX_RAYS_PER_COVER_SEARCH`
/// (12) LOS rays and safe for concurrent Phase 1 read-only execution.
#[must_use]
pub fn find_cover_slot(
    q: &McrsWorldVoxelQuery<'_>,
    origin: glam::DVec3,
    threat_pos: glam::DVec3,
    ally_positions: &[glam::DVec3],
    preferred_dist_m: f64,
) -> Option<(ActiveCoverSlot, u32)> {
    find_cover_slot_on_grid(q, origin, threat_pos, ally_positions, preferred_dist_m)
}

fn find_cover_slot_on_grid<G: CoverVoxelGrid>(
    grid: &G,
    origin: glam::DVec3,
    threat_pos: glam::DVec3,
    ally_positions: &[glam::DVec3],
    preferred_dist_m: f64,
) -> Option<(ActiveCoverSlot, u32)> {
    if !origin.is_finite() || !threat_pos.is_finite() || !preferred_dist_m.is_finite() {
        return None;
    }
    let otx = threat_pos.x - origin.x;
    let otz = threat_pos.z - origin.z;
    if otx.hypot(otz) < 1e-4 {
        return None;
    }
    let pref_dist = preferred_dist_m.max(MIN_SEARCH_THREAT_DIST_M);
    let base_angle = otz.atan2(otx);

    // Stage 1: zero-raycast local voxel scan across 4 rings (16 angles each) + current tile.
    let mut candidates: Vec<Stage1Candidate> = Vec::with_capacity(16);
    let mut sample_at = |cx: f64, cz: f64| {
        if let Some(cand) =
            evaluate_stage1_spot(grid, origin, threat_pos, ally_positions, pref_dist, (cx, cz))
        {
            upsert_stage1_candidate(&mut candidates, cand);
            let centered_xz = centered_stand_behind_block(cand.cover_block, cand.dir_to_threat_xz);
            if let Some(centered) = evaluate_stage1_spot(
                grid,
                origin,
                threat_pos,
                ally_positions,
                pref_dist,
                centered_xz,
            ) {
                upsert_stage1_candidate(&mut candidates, centered);
            }
            return;
        }
        // If a ring sample lands inside or just short of a wall, snap cleanly behind that block.
        let dx = threat_pos.x - cx;
        let dz = threat_pos.z - cz;
        let d = dx.hypot(dz);
        if !d.is_finite() || d < 1.5 {
            return;
        }
        let dir = glam::DVec3::new(dx / d, 0.0, dz / d);
        let waist_by = (origin.y + COVER_WAIST_PROBE_Y).floor() as i32;
        let hit_block = [cx.floor() as i32, waist_by, cz.floor() as i32];
        let snap_block = if grid.is_cover_block_solid(hit_block[0], hit_block[1], hit_block[2]) {
            Some(hit_block)
        } else {
            let fx = (cx + dir.x * COVER_SNAP_PROBE_M).floor() as i32;
            let fz = (cz + dir.z * COVER_SNAP_PROBE_M).floor() as i32;
            grid.is_cover_block_solid(fx, waist_by, fz)
                .then_some([fx, waist_by, fz])
        };
        if let Some(block) = snap_block {
            let snapped_xz = centered_stand_behind_block(block, dir);
            if let Some(snapped) = evaluate_stage1_spot(
                grid,
                origin,
                threat_pos,
                ally_positions,
                pref_dist,
                snapped_xz,
            ) {
                upsert_stage1_candidate(&mut candidates, snapped);
            }
        }
    };

    sample_at(origin.x, origin.z);
    for radius in STAGE1_RINGS_M {
        for i in 0..STAGE1_ANGLES {
            let ang = base_angle + (i as f64) * (std::f64::consts::TAU / (STAGE1_ANGLES as f64));
            sample_at(origin.x + ang.cos() * radius, origin.z + ang.sin() * radius);
        }
    }

    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by(|a, b| a.stage1_score.total_cmp(&b.stage1_score));
    candidates.truncate(MAX_STAGE1_CANDIDATES);

    // Stage 2: strict ray-budgeted protection verification & peek classification (<= 12 rays).
    let threat_eye = threat_pos + glam::DVec3::new(0.0, THREAT_EYE_Y, 0.0);
    let mut rays_used: u32 = 0;
    let mut best: Option<(f64, ActiveCoverSlot)> = None;

    for cand in candidates {
        if rays_used >= MAX_RAYS_PER_COVER_SEARCH {
            break;
        }
        // 1. Crouch-protection ray must be BLOCKED.
        let crouch_pos = cand.stand_pos + glam::DVec3::new(0.0, CROUCH_PROTECT_Y, 0.0);
        rays_used += 1;
        if grid.has_los(crouch_pos, threat_eye) {
            continue;
        }

        // 2. Classify OverTop vs lateral corner peeks within remaining ray budget.
        let eye_front = cand.stand_pos
            + cand.dir_to_threat_xz * COVER_FRONT_PROBE_M
            + glam::DVec3::new(0.0, 1.54, 0.0);
        let over_top_blocked_locally = cand.is_tall && grid.is_point_solid(eye_front);
        let over_top = if over_top_blocked_locally || rays_used >= MAX_RAYS_PER_COVER_SEARCH {
            false
        } else {
            rays_used += 1;
            grid.has_los(
                cand.stand_pos + glam::DVec3::new(0.0, STAND_PEEK_EYE_Y, 0.0),
                threat_eye,
            )
        };

        let (peek_kind, peek_left_pos, peek_right_pos) = if over_top {
            (CoverPeekKind::OverTop, None, None)
        } else {
            // Right-handed +Y up: right = fwd x Y = (-fwd.z, 0, fwd.x).
            let right_xz =
                glam::DVec3::new(-cand.dir_to_threat_xz.z, 0.0, cand.dir_to_threat_xz.x);
            let left_xz = -right_xz;

            let left_ok = lateral_peek_space(grid, cand.stand_pos, left_xz).and_then(|pos| {
                if rays_used >= MAX_RAYS_PER_COVER_SEARCH {
                    return None;
                }
                rays_used += 1;
                let peek_eye = pos + glam::DVec3::new(0.0, PEEK_EYE_Y, 0.0);
                grid.has_los(peek_eye, threat_eye).then_some(pos)
            });

            let right_ok = lateral_peek_space(grid, cand.stand_pos, right_xz).and_then(|pos| {
                if rays_used >= MAX_RAYS_PER_COVER_SEARCH {
                    return None;
                }
                rays_used += 1;
                let peek_eye = pos + glam::DVec3::new(0.0, PEEK_EYE_Y, 0.0);
                grid.has_los(peek_eye, threat_eye).then_some(pos)
            });

            let kind = match (left_ok.is_some(), right_ok.is_some()) {
                (true, true) => CoverPeekKind::Both,
                (true, false) => CoverPeekKind::LeftCorner,
                (false, true) => CoverPeekKind::RightCorner,
                (false, false) => CoverPeekKind::None,
            };
            (kind, left_ok, right_ok)
        };
        if peek_kind == CoverPeekKind::None {
            continue;
        }

        // 3. Final score: Both > LeftCorner/RightCorner > OverTop > None.
        let peek_bonus = match peek_kind {
            CoverPeekKind::Both => -5.0,
            CoverPeekKind::LeftCorner | CoverPeekKind::RightCorner => -3.5,
            CoverPeekKind::OverTop => -2.5,
            CoverPeekKind::None => 2.0,
        };
        let tall_bonus = if cand.is_tall { -0.8 } else { 0.0 };
        let range_err = (cand.dist_to_threat_xz - pref_dist).abs() * 0.35;
        let score = cand.travel_dist + range_err + peek_bonus + tall_bonus;

        let slot = ActiveCoverSlot {
            stand_pos: cand.stand_pos,
            cover_block: cand.cover_block,
            cover_normal_xz: glam::Vec3::new(
                cand.dir_to_threat_xz.x as f32,
                0.0,
                cand.dir_to_threat_xz.z as f32,
            )
            .normalize_or_zero(),
            peek_kind,
            peek_left_pos,
            peek_right_pos,
            repeat_peek_count: 0,
            last_peek_side: 0,
        };
        if best.is_none_or(|(best_score, _)| score < best_score) {
            best = Some((score, slot));
        }
    }

    best.map(|(_, slot)| (slot, rays_used))
}

fn centered_stand_behind_block(block: [i32; 3], dir_to_threat_xz: glam::DVec3) -> (f64, f64) {
    let max_axis = dir_to_threat_xz
        .x
        .abs()
        .max(dir_to_threat_xz.z.abs())
        .max(1e-4);
    let backoff = (0.98 / max_axis).clamp(1.05, 1.42);
    let cx = f64::from(block[0]) + 0.5 - dir_to_threat_xz.x * backoff;
    let cz = f64::from(block[2]) + 0.5 - dir_to_threat_xz.z * backoff;
    (cx, cz)
}

fn upsert_stage1_candidate(list: &mut Vec<Stage1Candidate>, cand: Stage1Candidate) {
    if let Some(existing) = list.iter_mut().find(|c| c.cover_block == cand.cover_block) {
        if cand.stage1_score < existing.stage1_score {
            *existing = cand;
        }
    } else {
        list.push(cand);
    }
}

fn evaluate_stage1_spot<G: CoverVoxelGrid>(
    grid: &G,
    origin: glam::DVec3,
    threat_pos: glam::DVec3,
    ally_positions: &[glam::DVec3],
    preferred_dist_m: f64,
    (cx, cz): (f64, f64),
) -> Option<Stage1Candidate> {
    if !cx.is_finite() || !cz.is_finite() {
        return None;
    }
    if ally_positions
        .iter()
        .any(|a| a.is_finite() && (a.x - cx).hypot(a.z - cz) < MIN_ALLY_SPACING_M)
    {
        return None;
    }
    let dx = threat_pos.x - cx;
    let dz = threat_pos.z - cz;
    let dist_to_threat_xz = dx.hypot(dz);
    if !dist_to_threat_xz.is_finite() || dist_to_threat_xz < MIN_SEARCH_THREAT_DIST_M {
        return None;
    }
    let gy = grid.walkable_ground_y(cx, origin.y, cz)?;
    if !gy.is_finite() {
        return None;
    }

    let stand_pos = glam::DVec3::new(cx, gy, cz);
    let dir_to_threat_xz = glam::DVec3::new(dx / dist_to_threat_xz, 0.0, dz / dist_to_threat_xz);
    let front_probe = stand_pos
        + dir_to_threat_xz * COVER_FRONT_PROBE_M
        + glam::DVec3::new(0.0, COVER_WAIST_PROBE_Y, 0.0);
    let bx = front_probe.x.floor() as i32;
    let by = front_probe.y.floor() as i32;
    let bz = front_probe.z.floor() as i32;
    if !grid.is_cover_block_solid(bx, by, bz) {
        return None;
    }

    let upper_by = by.saturating_add(1);
    let is_tall = grid.is_cover_block_solid(bx, upper_by, bz);
    let right_xz = glam::DVec3::new(-dir_to_threat_xz.z, 0.0, dir_to_threat_xz.x);
    let block_cx = f64::from(bx) + 0.5;
    let block_cz = f64::from(bz) + 0.5;
    let lateral_err = ((cx - block_cx) * right_xz.x + (cz - block_cz) * right_xz.z).abs();

    let peek_hint = if is_tall {
        let left_open = !grid.is_cover_block_solid(
            (block_cx - right_xz.x).floor() as i32,
            upper_by,
            (block_cz - right_xz.z).floor() as i32,
        );
        let right_open = !grid.is_cover_block_solid(
            (block_cx + right_xz.x).floor() as i32,
            upper_by,
            (block_cz + right_xz.z).floor() as i32,
        );
        match (left_open, right_open) {
            (true, true) => -1.8,
            (true, false) | (false, true) => -1.2,
            (false, false) => 1.2,
        }
    } else {
        -1.0
    };

    let travel_dist = (cx - origin.x).hypot(cz - origin.z);
    let range_err = (dist_to_threat_xz - preferred_dist_m).abs() * 0.30;
    let wall_bonus = if is_tall { -1.6 } else { -1.2 };
    let stage1_score = travel_dist + range_err + wall_bonus + peek_hint + lateral_err * 0.5;

    Some(Stage1Candidate {
        stand_pos,
        cover_block: [bx, by, bz],
        dir_to_threat_xz,
        dist_to_threat_xz,
        travel_dist,
        is_tall,
        stage1_score,
    })
}

fn lateral_peek_space<G: CoverVoxelGrid>(
    grid: &G,
    stand_pos: glam::DVec3,
    side_dir_xz: glam::DVec3,
) -> Option<glam::DVec3> {
    let px = stand_pos.x + side_dir_xz.x * PEEK_LATERAL_OFFSET_M;
    let pz = stand_pos.z + side_dir_xz.z * PEEK_LATERAL_OFFSET_M;
    let mid_x = stand_pos.x + side_dir_xz.x * (PEEK_LATERAL_OFFSET_M * 0.5);
    let mid_z = stand_pos.z + side_dir_xz.z * (PEEK_LATERAL_OFFSET_M * 0.5);

    if grid.is_point_solid(glam::DVec3::new(mid_x, stand_pos.y + 1.05, mid_z))
        || grid.is_point_solid(glam::DVec3::new(mid_x, stand_pos.y + PEEK_EYE_Y, mid_z))
    {
        return None;
    }

    if let Some(gy) = grid.walkable_ground_y(px, stand_pos.y, pz)
        && (gy - stand_pos.y).abs() <= 0.65
    {
        let peek_pos = glam::DVec3::new(px, gy, pz);
        return (!grid.is_point_solid(peek_pos + glam::DVec3::new(0.0, PEEK_EYE_Y, 0.0)))
            .then_some(peek_pos);
    }

    let peek_pos = glam::DVec3::new(px, stand_pos.y, pz);
    let torso_clear = !grid.is_point_solid(peek_pos + glam::DVec3::new(0.0, 0.85, 0.0))
        && !grid.is_point_solid(peek_pos + glam::DVec3::new(0.0, 1.25, 0.0))
        && !grid.is_point_solid(peek_pos + glam::DVec3::new(0.0, PEEK_EYE_Y, 0.0));
    torso_clear.then_some(peek_pos)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockCoverGrid {
        solid: HashSet<[i32; 3]>,
    }

    impl MockCoverGrid {
        fn with_flat_floor(
            xs: std::ops::RangeInclusive<i32>,
            zs: std::ops::RangeInclusive<i32>,
            floor_by: i32,
        ) -> Self {
            let mut solid = HashSet::new();
            for x in xs {
                for z in zs.clone() {
                    solid.insert([x, floor_by, z]);
                }
            }
            Self { solid }
        }

        fn fill_box(
            &mut self,
            xs: std::ops::RangeInclusive<i32>,
            ys: std::ops::RangeInclusive<i32>,
            zs: std::ops::RangeInclusive<i32>,
        ) {
            for x in xs {
                for y in ys.clone() {
                    for z in zs.clone() {
                        self.solid.insert([x, y, z]);
                    }
                }
            }
        }
    }

    impl CoverVoxelGrid for MockCoverGrid {
        fn walkable_ground_y(&self, x: f64, ref_y: f64, z: f64) -> Option<f64> {
            if !x.is_finite() || !ref_y.is_finite() || !z.is_finite() {
                return None;
            }
            let bx = x.floor() as i32;
            let bz = z.floor() as i32;
            let top_y = (ref_y + 1.6).floor() as i32;
            let min_y = (ref_y - 2.0).floor() as i32;
            let mut above_solid = self.solid.contains(&[bx, top_y + 1, bz]);
            let mut ground_y: Option<f64> = None;
            for by in (min_y..=top_y).rev() {
                let cur_solid = self.solid.contains(&[bx, by, bz]);
                if cur_solid && !above_solid {
                    let col_top = f64::from(by + 1);
                    if col_top <= ref_y + 1.6 + 1e-4 && (col_top - ref_y).abs() <= 2.2 {
                        ground_y = Some(col_top);
                        break;
                    }
                }
                above_solid = cur_solid;
            }
            let gy = ground_y?;
            let foot_by = (gy + 0.25).floor() as i32;
            if self.solid.contains(&[bx, foot_by, bz])
                || self.solid.contains(&[bx, foot_by + 1, bz])
            {
                return None;
            }
            let r = super::super::NPC_WALL_CLEARANCE_M;
            let min_bx = (x - r).floor() as i32;
            let max_bx = (x + r).floor() as i32;
            let min_bz = (z - r).floor() as i32;
            let max_bz = (z + r).floor() as i32;
            for py in [gy + 0.56, gy + 1.05, gy + 1.62] {
                let by = py.floor() as i32;
                for tx in min_bx..=max_bx {
                    for tz in min_bz..=max_bz {
                        if self.solid.contains(&[tx, by, tz]) {
                            return None;
                        }
                    }
                }
            }
            Some(gy)
        }

        fn is_cover_block_solid(&self, bx: i32, by: i32, bz: i32) -> bool {
            self.solid.contains(&[bx, by, bz])
        }

        fn is_point_solid(&self, p: glam::DVec3) -> bool {
            p.is_finite()
                && self
                    .solid
                    .contains(&[p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32])
        }

        fn has_los(&self, from: glam::DVec3, to: glam::DVec3) -> bool {
            if !from.is_finite() || !to.is_finite() {
                return false;
            }
            let delta = to - from;
            let dist = delta.length();
            if !dist.is_finite() || dist <= 0.12 {
                return true;
            }
            let dir = delta / dist;
            let start = from + dir * 0.12;
            let max_dist = (dist - 0.22).max(0.0);

            let mut vx = start.x.floor() as i32;
            let mut vy = start.y.floor() as i32;
            let mut vz = start.z.floor() as i32;
            if self.solid.contains(&[vx, vy, vz]) {
                return false;
            }
            if max_dist <= 0.0 {
                return true;
            }

            let axis = |o: f64, d: f64, v: i32| -> (i32, f64, f64) {
                if d.abs() < 1e-12 {
                    (0, f64::INFINITY, f64::INFINITY)
                } else if d > 0.0 {
                    (1, (f64::from(v) + 1.0 - o) / d, 1.0 / d)
                } else {
                    (-1, (f64::from(v) - o) / d, -1.0 / d)
                }
            };
            let (sx, mut t_max_x, t_dx) = axis(start.x, dir.x, vx);
            let (sy, mut t_max_y, t_dy) = axis(start.y, dir.y, vy);
            let (sz, mut t_max_z, t_dz) = axis(start.z, dir.z, vz);

            let max_iters = ((max_dist * 3.0) as usize).saturating_add(64).min(4096);
            for _ in 0..max_iters {
                let t = if t_max_x <= t_max_y && t_max_x <= t_max_z {
                    let t = t_max_x;
                    vx = vx.saturating_add(sx);
                    t_max_x += t_dx;
                    t
                } else if t_max_y <= t_max_z {
                    let t = t_max_y;
                    vy = vy.saturating_add(sy);
                    t_max_y += t_dy;
                    t
                } else {
                    let t = t_max_z;
                    vz = vz.saturating_add(sz);
                    t_max_z += t_dz;
                    t
                };
                if t > max_dist {
                    break;
                }
                if self.solid.contains(&[vx, vy, vz]) {
                    return false;
                }
            }
            true
        }
    }

    #[test]
    fn low_wall_classifies_overtop_within_ray_budget() {
        let mut grid = MockCoverGrid::with_flat_floor(-16..=16, -16..=20, -1);
        grid.fill_box(-3..=3, 0..=0, 5..=5);

        let origin = glam::DVec3::new(0.5, 0.0, 2.0);
        let threat = glam::DVec3::new(0.5, 0.0, 15.0);
        let (slot, rays) = find_cover_slot_on_grid(&grid, origin, threat, &[], 12.0)
            .expect("should find low-wall cover");

        assert_eq!(slot.peek_kind, CoverPeekKind::OverTop);
        assert_eq!(slot.cover_block[1], 0);
        assert_eq!(slot.cover_block[2], 5);
        assert!(slot.peek_left_pos.is_none());
        assert!(slot.peek_right_pos.is_none());
        assert!(rays > 0 && rays <= MAX_RAYS_PER_COVER_SEARCH);
        assert!(is_cover_valid(&slot, threat, None));
    }

    #[test]
    fn tall_pillar_classifies_both_corners_with_lateral_offsets() {
        let mut grid = MockCoverGrid::with_flat_floor(-16..=16, -16..=20, -1);
        grid.fill_box(0..=0, 0..=1, 5..=5);

        let origin = glam::DVec3::new(0.5, 0.0, 2.0);
        let threat = glam::DVec3::new(0.5, 0.0, 15.0);
        let (slot, rays) = find_cover_slot_on_grid(&grid, origin, threat, &[], 12.0)
            .expect("should find tall pillar cover");

        assert_eq!(slot.peek_kind, CoverPeekKind::Both);
        assert_eq!(slot.cover_block, [0, 0, 5]);
        assert!(rays > 0 && rays <= MAX_RAYS_PER_COVER_SEARCH);

        let left = slot.peek_left_pos.expect("left peek pos");
        let right = slot.peek_right_pos.expect("right peek pos");
        let left_off = (left.x - slot.stand_pos.x).hypot(left.z - slot.stand_pos.z);
        let right_off = (right.x - slot.stand_pos.x).hypot(right.z - slot.stand_pos.z);
        assert!((left_off - PEEK_LATERAL_OFFSET_M).abs() < 0.05);
        assert!((right_off - PEEK_LATERAL_OFFSET_M).abs() < 0.05);
        assert!(left.x > slot.stand_pos.x && right.x < slot.stand_pos.x);
    }

    #[test]
    fn tall_wall_edges_classify_left_and_right_corners() {
        let origin = glam::DVec3::new(0.5, 0.0, 2.0);
        let threat = glam::DVec3::new(0.5, 0.0, 15.0);

        // Wall extends right (-X when facing +Z), leaving left corner (+X) open.
        let mut left_open_grid = MockCoverGrid::with_flat_floor(-16..=16, -16..=20, -1);
        left_open_grid.fill_box(-6..=0, 0..=1, 5..=5);
        let (left_slot, left_rays) =
            find_cover_slot_on_grid(&left_open_grid, origin, threat, &[], 12.0)
                .expect("should find left-corner cover");
        assert_eq!(left_slot.peek_kind, CoverPeekKind::LeftCorner);
        assert!(left_slot.peek_left_pos.is_some());
        assert!(left_slot.peek_right_pos.is_none());
        assert!(left_rays <= MAX_RAYS_PER_COVER_SEARCH);

        // Wall extends left (+X when facing +Z), leaving right corner (-X) open.
        let mut right_open_grid = MockCoverGrid::with_flat_floor(-16..=16, -16..=20, -1);
        right_open_grid.fill_box(0..=6, 0..=1, 5..=5);
        let (right_slot, right_rays) =
            find_cover_slot_on_grid(&right_open_grid, origin, threat, &[], 12.0)
                .expect("should find right-corner cover");
        assert_eq!(right_slot.peek_kind, CoverPeekKind::RightCorner);
        assert!(right_slot.peek_left_pos.is_none());
        assert!(right_slot.peek_right_pos.is_some());
        assert!(right_rays <= MAX_RAYS_PER_COVER_SEARCH);
    }

    #[test]
    fn is_cover_valid_invalidates_on_flank_close_range_and_broken_blocks() {
        let slot = ActiveCoverSlot {
            stand_pos: glam::DVec3::new(0.5, 0.0, 4.5),
            cover_block: [0, 0, 5],
            cover_normal_xz: glam::Vec3::Z,
            peek_kind: CoverPeekKind::LeftCorner,
            peek_left_pos: Some(glam::DVec3::new(1.45, 0.0, 4.5)),
            peek_right_pos: None,
            repeat_peek_count: 0,
            last_peek_side: 0,
        };
        let threat_front = glam::DVec3::new(0.5, 0.0, 14.5);
        assert!(is_cover_valid(&slot, threat_front, None));

        // Flanked past dot < 0.55 (60 deg -> cos = 0.50).
        let angle = 60.0_f64.to_radians();
        let threat_flank = glam::DVec3::new(0.5 + 10.0 * angle.sin(), 0.0, 4.5 + 10.0 * angle.cos());
        assert!(!is_cover_valid(&slot, threat_flank, None));

        // Threat closed within 2.2 m.
        let threat_close = glam::DVec3::new(0.5, 0.0, 6.5);
        assert!(!is_cover_valid(&slot, threat_close, None));

        // Lower cover block destroyed.
        let mut broken = HashSet::new();
        broken.insert([0, 0, 5]);
        assert!(!is_cover_valid(&slot, threat_front, Some(&broken)));

        // Upper cover block destroyed on tall cover.
        broken.clear();
        broken.insert([0, 1, 5]);
        assert!(!is_cover_valid(&slot, threat_front, Some(&broken)));

        // Upper block above 1-block OverTop cover does not invalidate low cover.
        let mut low_slot = slot;
        low_slot.peek_kind = CoverPeekKind::OverTop;
        assert!(is_cover_valid(&low_slot, threat_front, Some(&broken)));

        // Non-finite threat position is rejected.
        assert!(!is_cover_valid(&slot, glam::DVec3::NAN, None));
    }

    #[test]
    fn choose_next_peek_flips_on_both_and_returns_none_on_single_side() {
        let left = glam::DVec3::new(1.45, 0.0, 4.5);
        let right = glam::DVec3::new(-0.45, 0.0, 4.5);
        let mut both_slot = ActiveCoverSlot {
            stand_pos: glam::DVec3::new(0.5, 0.0, 4.5),
            cover_block: [0, 0, 5],
            cover_normal_xz: glam::Vec3::Z,
            peek_kind: CoverPeekKind::Both,
            peek_left_pos: Some(left),
            peek_right_pos: Some(right),
            repeat_peek_count: 0,
            last_peek_side: 0,
        };

        // Two peeks left, then automatic flip to right.
        assert_eq!(choose_next_peek(&mut both_slot, 2, false), Some((-1, left)));
        assert_eq!(choose_next_peek(&mut both_slot, 2, false), Some((-1, left)));
        assert_eq!(choose_next_peek(&mut both_slot, 2, false), Some((1, right)));
        assert_eq!(both_slot.last_peek_side, 1);
        assert_eq!(both_slot.repeat_peek_count, 1);

        // Hit while peeking forces immediate flip back to left.
        assert_eq!(choose_next_peek(&mut both_slot, 2, true), Some((-1, left)));
        assert_eq!(both_slot.last_peek_side, -1);
        assert_eq!(both_slot.repeat_peek_count, 1);

        // Single-corner cover returns None after max_repeat_peeks or on hit.
        let mut single_slot = ActiveCoverSlot {
            peek_kind: CoverPeekKind::LeftCorner,
            peek_right_pos: None,
            repeat_peek_count: 0,
            last_peek_side: 0,
            ..both_slot
        };
        assert_eq!(choose_next_peek(&mut single_slot, 2, false), Some((-1, left)));
        assert_eq!(choose_next_peek(&mut single_slot, 2, false), Some((-1, left)));
        assert_eq!(choose_next_peek(&mut single_slot, 2, false), None);

        single_slot.repeat_peek_count = 0;
        assert_eq!(choose_next_peek(&mut single_slot, 2, true), None);

        // OverTop also forces reposition after max_repeat_peeks.
        let mut over_slot = ActiveCoverSlot {
            peek_kind: CoverPeekKind::OverTop,
            peek_left_pos: None,
            peek_right_pos: None,
            repeat_peek_count: 0,
            last_peek_side: 0,
            ..both_slot
        };
        let over_stand = over_slot.stand_pos;
        assert_eq!(choose_next_peek(&mut over_slot, 1, false), Some((0, over_stand)));
        assert_eq!(choose_next_peek(&mut over_slot, 1, false), None);
    }

    #[test]
    fn cover_query_budget_caps_searches_per_tick() {
        let budget = CoverQueryBudget::default();
        for _ in 0..MAX_COVER_SEARCHES_PER_TICK {
            assert!(budget.try_claim_search());
        }
        assert!(!budget.try_claim_search());
        assert!(!budget.try_claim_search());
        assert_eq!(
            budget.searches_this_tick.load(Ordering::Relaxed),
            MAX_COVER_SEARCHES_PER_TICK
        );

        budget.reset_tick();
        assert_eq!(budget.searches_this_tick.load(Ordering::Relaxed), 0);
        assert!(budget.try_claim_search());
    }

    #[test]
    fn search_guards_non_finite_same_pos_ally_spacing_and_ray_cap() {
        let mut grid = MockCoverGrid::with_flat_floor(-16..=16, -16..=20, -1);
        for x in [-6, -3, 0, 3, 6] {
            for z in [3, 6, 9] {
                grid.fill_box(x..=x, 0..=1, z..=z);
            }
        }
        let origin = glam::DVec3::new(0.5, 0.0, 0.5);
        let threat = glam::DVec3::new(0.5, 0.0, 16.0);

        assert!(find_cover_slot_on_grid(&grid, glam::DVec3::NAN, threat, &[], 10.0).is_none());
        assert!(find_cover_slot_on_grid(&grid, origin, glam::DVec3::INFINITY, &[], 10.0).is_none());
        assert!(find_cover_slot_on_grid(&grid, origin, threat, &[], f64::NAN).is_none());
        assert!(find_cover_slot_on_grid(&grid, origin, origin, &[], 10.0).is_none());

        let (slot, rays) = find_cover_slot_on_grid(&grid, origin, threat, &[], 12.0)
            .expect("cluttered grid should yield valid cover");
        assert!(rays <= MAX_RAYS_PER_COVER_SEARCH);

        // Occupying that spot with an ally forces a different slot (>= 1.8 m away).
        let (other_slot, other_rays) =
            find_cover_slot_on_grid(&grid, origin, threat, &[slot.stand_pos], 12.0)
                .expect("should pick an alternate cover slot away from ally");
        assert!(other_rays <= MAX_RAYS_PER_COVER_SEARCH);
        assert!(
            (other_slot.stand_pos.x - slot.stand_pos.x)
                .hypot(other_slot.stand_pos.z - slot.stand_pos.z)
                >= MIN_ALLY_SPACING_M
        );
    }

    #[test]
    fn unpeekable_solid_tall_wall_is_filtered_out_of_find_cover_slot() {
        // Endless 3-high wall at z=5 across the full search radius: every candidate behind it
        // has CoverPeekKind::None and must be rejected so bots never deadlock crouched forever.
        let mut grid = MockCoverGrid::with_flat_floor(-20..=20, -20..=20, -1);
        grid.fill_box(-20..=20, 0..=2, 5..=5);

        let origin = glam::DVec3::new(0.5, 0.0, 2.5);
        let threat = glam::DVec3::new(0.5, 0.0, 12.0);
        assert!(
            find_cover_slot_on_grid(&grid, origin, threat, &[], 10.0).is_none(),
            "find_cover_slot must filter out CoverPeekKind::None candidates"
        );
    }
}

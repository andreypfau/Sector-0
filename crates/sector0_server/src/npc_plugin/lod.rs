//! AI-LOD tiering (`T0..T4`), `8×8 m` spatial hash grid (`NpcSpatialIndex`),
//! per-player network sync filtering (never sending `RagdollNpcDespawn` for LOD!),
//! and live diagnostic metrics (`NpcAiMetrics`) for `/s0 npc debug`.

use std::collections::HashMap;
use std::fmt::Write as _;

use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::Resource;

pub const CELL_SIZE_M: f64 = 8.0;
const MAX_RETAINED_CELLS: usize = 4096;

/// Human-readable names aligned 1:1 with `brain::TacticalState` discriminants (`0..10`).
pub const TACTICAL_STATE_LABELS: [&str; 10] = [
    "Patrol",
    "Investigate",
    "EngageFromCover",
    "FlankReposition",
    "SuppressLkp",
    "FlushUtility",
    "EvadeHazard",
    "SuppressedPinned",
    "RetreatAndHeal",
    "SearchLkp",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(usize)]
pub enum AiLodTier {
    /// T0: `<= 56 m` or wounded / suppressed / grenade `< 18 m` — full combat cadence.
    #[default]
    ActiveCqb = 0,
    /// T1: `56..120 m` or alerted up to `160 m`.
    MidCombat = 1,
    /// T2: `120..200 m`, calm patrol.
    FarPatrol = 2,
    /// T3: `> 200 m` or chunk unloaded — minimal wakeup checks.
    Dormant = 3,
    /// T4: 0 living players in dimension — early exit fast-path.
    EmptyMap = 4,
}

impl AiLodTier {
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }

    #[must_use]
    pub const fn brain_stride(self) -> u32 {
        match self {
            Self::ActiveCqb => 1,
            Self::MidCombat => 4,
            Self::FarPatrol => 10,
            Self::Dormant => 40,
            Self::EmptyMap => u32::MAX,
        }
    }

    #[must_use]
    pub const fn los_stride(self) -> u32 {
        match self {
            Self::ActiveCqb => 2,
            Self::MidCombat => 4,
            Self::FarPatrol => 10,
            Self::Dormant => 40,
            Self::EmptyMap => u32::MAX,
        }
    }

    #[must_use]
    pub const fn physics_stride(self) -> u32 {
        match self {
            Self::ActiveCqb => 1,
            Self::MidCombat => 2,
            Self::FarPatrol => 4,
            Self::Dormant => 40,
            Self::EmptyMap => u32::MAX,
        }
    }

    #[must_use]
    pub const fn net_stride(self) -> u32 {
        match self {
            Self::ActiveCqb => 1,
            Self::MidCombat => 2,
            Self::FarPatrol => 5,
            Self::Dormant => 20,
            Self::EmptyMap => u32::MAX,
        }
    }

    /// Phase-shifted stride check so bots spread evenly across ticks.
    #[must_use]
    pub fn should_run(tick: u32, npc_id: u32, stride: u32) -> bool {
        if stride <= 1 {
            return true;
        }
        if stride == u32::MAX {
            return false;
        }
        tick.wrapping_add(npc_id).is_multiple_of(stride)
    }
}

#[must_use]
pub fn classify_lod(
    npc_pos: glam::DVec3,
    player_positions: &[glam::DVec3],
    chunk_loaded: bool,
    alerted: bool,
    injured_or_suppressed: bool,
    near_grenade: bool,
) -> AiLodTier {
    if player_positions.is_empty() {
        return AiLodTier::EmptyMap;
    }
    if !chunk_loaded || !npc_pos.is_finite() {
        return AiLodTier::Dormant;
    }
    let mut min_dist_sq = f64::INFINITY;
    for &p in player_positions {
        if !p.is_finite() {
            continue;
        }
        let d2 = (p.x - npc_pos.x).powi(2) + (p.z - npc_pos.z).powi(2);
        if d2.is_finite() && d2 < min_dist_sq {
            min_dist_sq = d2;
        }
    }
    if min_dist_sq <= 56.0 * 56.0 || injured_or_suppressed || near_grenade {
        AiLodTier::ActiveCqb
    } else if min_dist_sq <= 120.0 * 120.0 || (alerted && min_dist_sq <= 160.0 * 160.0) {
        AiLodTier::MidCombat
    } else if min_dist_sq <= 200.0 * 200.0 {
        AiLodTier::FarPatrol
    } else {
        AiLodTier::Dormant
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SpatialNpcRef {
    pub entity: Entity,
    pub npc_id: u32,
    pub team_id: u8,
    pub pos: glam::DVec3,
    pub alive: bool,
    pub alerted: bool,
    pub crouching: bool,
    pub speed_mps: f32,
    pub shared_target: Option<(glam::DVec3, u8, f32)>,
}

/// Preallocated `8×8 m` cell spatial hash grid for fast O(1) neighbor, comms, and vehicle proximity queries.
#[derive(Resource, Debug, Default)]
pub struct NpcSpatialIndex {
    npc_cells: HashMap<(i32, i32), Vec<SpatialNpcRef>>,
    vehicle_cells: HashMap<(i32, i32), Vec<glam::DVec3>>,
    npc_count: usize,
    vehicle_count: usize,
}

impl NpcSpatialIndex {
    #[inline]
    fn cell_coord(v: f64) -> i32 {
        (v / CELL_SIZE_M)
            .floor()
            .clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32
    }

    #[inline]
    fn cell_key(pos: glam::DVec3) -> (i32, i32) {
        (Self::cell_coord(pos.x), Self::cell_coord(pos.z))
    }

    #[inline]
    fn cell_bounds(center: glam::DVec3, radius_m: f64) -> Option<(i32, i32, i32, i32)> {
        if !center.is_finite() || !radius_m.is_finite() || radius_m <= 0.0 {
            return None;
        }
        let min_x = center.x - radius_m;
        let max_x = center.x + radius_m;
        let min_z = center.z - radius_m;
        let max_z = center.z + radius_m;
        if !min_x.is_finite() || !max_x.is_finite() || !min_z.is_finite() || !max_z.is_finite() {
            return None;
        }
        Some((
            Self::cell_coord(min_x),
            Self::cell_coord(max_x),
            Self::cell_coord(min_z),
            Self::cell_coord(max_z),
        ))
    }

    #[inline]
    fn should_scan_grid(bounds: (i32, i32, i32, i32), map_len: usize) -> bool {
        let (min_cx, max_cx, min_cz, max_cz) = bounds;
        let span_x = i64::from(max_cx) - i64::from(min_cx) + 1;
        let span_z = i64::from(max_cz) - i64::from(min_cz) + 1;
        span_x.saturating_mul(span_z) <= (map_len as i64).max(16)
    }

    /// Rebuilds the NPC grid while retaining existing bucket `Vec` capacities; prunes empty
    /// buckets only when the retained cell table exceeds `MAX_RETAINED_CELLS` (`4096`).
    pub fn clear_and_rebuild_npcs(&mut self, entries: impl IntoIterator<Item = SpatialNpcRef>) {
        for bucket in self.npc_cells.values_mut() {
            bucket.clear();
        }
        self.npc_count = 0;
        for entry in entries {
            if !entry.pos.is_finite() {
                continue;
            }
            let key = Self::cell_key(entry.pos);
            self.npc_cells.entry(key).or_default().push(entry);
            self.npc_count += 1;
        }
        if self.npc_cells.len() > MAX_RETAINED_CELLS {
            self.npc_cells.retain(|_, bucket| !bucket.is_empty());
        }
    }

    /// Rebuilds the vehicle grid while retaining bucket capacities, pruning empty excess cells
    /// only above `MAX_RETAINED_CELLS` (`4096`).
    pub fn clear_and_rebuild_vehicles(&mut self, positions: impl IntoIterator<Item = glam::DVec3>) {
        for bucket in self.vehicle_cells.values_mut() {
            bucket.clear();
        }
        self.vehicle_count = 0;
        for pos in positions {
            if !pos.is_finite() {
                continue;
            }
            let key = Self::cell_key(pos);
            self.vehicle_cells.entry(key).or_default().push(pos);
            self.vehicle_count += 1;
        }
        if self.vehicle_cells.len() > MAX_RETAINED_CELLS {
            self.vehicle_cells.retain(|_, bucket| !bucket.is_empty());
        }
    }

    pub fn query_npcs_within(&self, center: glam::DVec3, radius_m: f64, out: &mut Vec<SpatialNpcRef>) {
        out.clear();
        if self.npc_count == 0 {
            return;
        }
        let Some(bounds) = Self::cell_bounds(center, radius_m) else {
            return;
        };
        let r2 = radius_m * radius_m;
        if Self::should_scan_grid(bounds, self.npc_cells.len()) {
            let (min_cx, max_cx, min_cz, max_cz) = bounds;
            for cx in min_cx..=max_cx {
                for cz in min_cz..=max_cz {
                    if let Some(bucket) = self.npc_cells.get(&(cx, cz)) {
                        for &item in bucket {
                            let dx = item.pos.x - center.x;
                            let dz = item.pos.z - center.z;
                            if dx * dx + dz * dz <= r2 {
                                out.push(item);
                            }
                        }
                    }
                }
            }
        } else {
            for bucket in self.npc_cells.values() {
                for &item in bucket {
                    let dx = item.pos.x - center.x;
                    let dz = item.pos.z - center.z;
                    if dx * dx + dz * dz <= r2 {
                        out.push(item);
                    }
                }
            }
        }
    }

    /// Queries living NPCs within `radius_m` matching `is_hostile(other_team_id)` (excluding
    /// `exclude_entity`, if set), writing into caller-owned `out` with zero internal allocations.
    pub fn query_hostile_npcs_within(
        &self,
        center: glam::DVec3,
        radius_m: f64,
        exclude_entity: Option<Entity>,
        mut is_hostile: impl FnMut(u8) -> bool,
        out: &mut Vec<SpatialNpcRef>,
    ) {
        out.clear();
        if self.npc_count == 0 {
            return;
        }
        let Some(bounds) = Self::cell_bounds(center, radius_m) else {
            return;
        };
        let r2 = radius_m * radius_m;
        let mut visit_bucket = |bucket: &[SpatialNpcRef]| {
            for &item in bucket {
                if !item.alive || exclude_entity == Some(item.entity) {
                    continue;
                }
                let dx = item.pos.x - center.x;
                let dz = item.pos.z - center.z;
                if dx * dx + dz * dz <= r2 && is_hostile(item.team_id) {
                    out.push(item);
                }
            }
        };
        if Self::should_scan_grid(bounds, self.npc_cells.len()) {
            let (min_cx, max_cx, min_cz, max_cz) = bounds;
            for cx in min_cx..=max_cx {
                for cz in min_cz..=max_cz {
                    if let Some(bucket) = self.npc_cells.get(&(cx, cz)) {
                        visit_bucket(bucket);
                    }
                }
            }
        } else {
            for bucket in self.npc_cells.values() {
                visit_bucket(bucket);
            }
        }
    }

    #[must_use]
    pub fn has_vehicle_within(&self, center: glam::DVec3, radius_m: f64) -> bool {
        if self.vehicle_count == 0 {
            return false;
        }
        let Some(bounds) = Self::cell_bounds(center, radius_m) else {
            return false;
        };
        let r2 = radius_m * radius_m;
        if Self::should_scan_grid(bounds, self.vehicle_cells.len()) {
            let (min_cx, max_cx, min_cz, max_cz) = bounds;
            for cx in min_cx..=max_cx {
                for cz in min_cz..=max_cz {
                    if let Some(bucket) = self.vehicle_cells.get(&(cx, cz)) {
                        for &vpos in bucket {
                            let dx = vpos.x - center.x;
                            let dz = vpos.z - center.z;
                            if dx * dx + dz * dz <= r2 {
                                return true;
                            }
                        }
                    }
                }
            }
        } else {
            for bucket in self.vehicle_cells.values() {
                for &vpos in bucket {
                    let dx = vpos.x - center.x;
                    let dz = vpos.z - center.z;
                    if dx * dx + dz * dz <= r2 {
                        return true;
                    }
                }
            }
        }
        false
    }

    #[must_use]
    pub fn npc_count(&self) -> usize {
        self.npc_count
    }

    #[must_use]
    pub fn vehicle_count(&self) -> usize {
        self.vehicle_count
    }

    #[must_use]
    pub fn retained_cell_count(&self) -> usize {
        self.npc_cells.len()
    }
}

/// Per-player LOD filter for `RagdollNpcBatch`: lowers cadence at distance without EVER
/// emitting `RagdollNpcDespawn` (which permanently blacklists the ID on the client).
#[must_use]
pub fn should_send_npc_to_player(
    npc_pos: glam::DVec3,
    player_pos: glam::DVec3,
    tick: u32,
    npc_id: u32,
    event_changed: bool,
) -> bool {
    if event_changed {
        return true;
    }
    if !npc_pos.is_finite() || !player_pos.is_finite() {
        return AiLodTier::should_run(tick, npc_id, AiLodTier::Dormant.net_stride());
    }
    let d2 = (npc_pos.x - player_pos.x).powi(2) + (npc_pos.z - player_pos.z).powi(2);
    let stride = if d2 <= 56.0 * 56.0 {
        AiLodTier::ActiveCqb.net_stride()
    } else if d2 <= 120.0 * 120.0 {
        AiLodTier::MidCombat.net_stride()
    } else if d2 <= 200.0 * 200.0 {
        AiLodTier::FarPatrol.net_stride()
    } else {
        AiLodTier::Dormant.net_stride()
    };
    AiLodTier::should_run(tick, npc_id, stride)
}

#[derive(Resource, Debug, Default, Clone)]
pub struct NpcAiMetrics {
    pub total_npcs: usize,
    pub alive_npcs: usize,
    pub tier_counts: [usize; 5],
    pub state_histogram: [usize; 10],
    pub astar_solves_last_tick: u32,
    pub astar_expansions_last_tick: u32,
    pub optical_rays_last_tick: u32,
    pub cover_searches_last_tick: u32,
    pub phase1_parallel_us: u64,
    pub phase2_apply_us: u64,
    pub total_ai_tick_us: u64,
    pub avg_ai_tick_ms: f32,
    pub worker_threads_used: usize,
}

impl NpcAiMetrics {
    pub fn record_tick_us(&mut self, phase1_us: u64, phase2_us: u64) {
        self.phase1_parallel_us = phase1_us;
        self.phase2_apply_us = phase2_us;
        self.total_ai_tick_us = phase1_us.saturating_add(phase2_us);
        let ms = (self.total_ai_tick_us as f32) * 0.001;
        if self.avg_ai_tick_ms <= 0.0 {
            self.avg_ai_tick_ms = ms;
        } else {
            self.avg_ai_tick_ms = self.avg_ai_tick_ms * 0.85 + ms * 0.15;
        }
    }

    #[must_use]
    pub fn format_debug_summary(&self) -> String {
        let mut states = String::with_capacity(180);
        for (idx, label) in TACTICAL_STATE_LABELS.iter().enumerate() {
            if idx > 0 {
                states.push(' ');
            }
            let _ = write!(states, "{label}={}", self.state_histogram[idx]);
        }
        format!(
            "NPC AI: alive={}/{} | LOD T0={} T1={} T2={} T3={} T4={} | A*={}/{}exp rays={} cov={} | P1={}us P2={}us avg={:.2}ms ({}T) | states: {states}",
            self.alive_npcs,
            self.total_npcs,
            self.tier_counts[0],
            self.tier_counts[1],
            self.tier_counts[2],
            self.tier_counts[3],
            self.tier_counts[4],
            self.astar_solves_last_tick,
            self.astar_expansions_last_tick,
            self.optical_rays_last_tick,
            self.cover_searches_last_tick,
            self.phase1_parallel_us,
            self.phase2_apply_us,
            self.avg_ai_tick_ms,
            self.worker_threads_used,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_entity(id: u32) -> Entity {
        Entity::from_raw_u32(id).expect("valid test entity")
    }

    fn make_ref(id: u32, team_id: u8, pos: glam::DVec3, alive: bool) -> SpatialNpcRef {
        SpatialNpcRef {
            entity: test_entity(id),
            npc_id: id,
            team_id,
            pos,
            alive,
            alerted: false,
            crouching: false,
            speed_mps: 0.0,
            shared_target: None,
        }
    }

    #[test]
    fn classify_lod_covers_all_five_tiers_and_edge_cases() {
        let origin = glam::DVec3::ZERO;

        // T4: 0 living players -> EmptyMap (even with grenade/unloaded)
        assert_eq!(
            classify_lod(origin, &[], true, true, true, true),
            AiLodTier::EmptyMap
        );
        assert_eq!(
            classify_lod(origin, &[], false, false, false, false),
            AiLodTier::EmptyMap
        );

        // T3: unloaded chunk -> Dormant even if player is right next to bot
        assert_eq!(
            classify_lod(origin, &[glam::DVec3::new(10.0, 0.0, 0.0)], false, true, true, true),
            AiLodTier::Dormant
        );

        // T0: <= 56 m -> ActiveCqb
        assert_eq!(
            classify_lod(origin, &[glam::DVec3::new(56.0, 0.0, 0.0)], true, false, false, false),
            AiLodTier::ActiveCqb
        );

        // T0: grenade < 18 m override promotes distant bot to ActiveCqb
        assert_eq!(
            classify_lod(origin, &[glam::DVec3::new(150.0, 0.0, 0.0)], true, false, false, true),
            AiLodTier::ActiveCqb
        );

        // T0: injured or suppressed override promotes distant bot to ActiveCqb
        assert_eq!(
            classify_lod(origin, &[glam::DVec3::new(150.0, 0.0, 0.0)], true, false, true, false),
            AiLodTier::ActiveCqb
        );

        // T1: 56..=120 m calm OR 120..=160 m alerted -> MidCombat
        assert_eq!(
            classify_lod(origin, &[glam::DVec3::new(90.0, 0.0, 0.0)], true, false, false, false),
            AiLodTier::MidCombat
        );
        assert_eq!(
            classify_lod(origin, &[glam::DVec3::new(155.0, 0.0, 0.0)], true, true, false, false),
            AiLodTier::MidCombat
        );

        // T2: 120..=200 m calm -> FarPatrol
        assert_eq!(
            classify_lod(origin, &[glam::DVec3::new(155.0, 0.0, 0.0)], true, false, false, false),
            AiLodTier::FarPatrol
        );

        // T3: > 200 m -> Dormant
        assert_eq!(
            classify_lod(origin, &[glam::DVec3::new(240.0, 0.0, 0.0)], true, true, false, false),
            AiLodTier::Dormant
        );

        // NaN/infinite coords handled safely without panic
        assert_eq!(
            classify_lod(
                glam::DVec3::new(f64::NAN, 0.0, 0.0),
                &[origin],
                true,
                true,
                true,
                true
            ),
            AiLodTier::Dormant
        );
        assert_eq!(
            classify_lod(
                origin,
                &[glam::DVec3::NAN, glam::DVec3::new(40.0, 0.0, 0.0)],
                true,
                false,
                false,
                false
            ),
            AiLodTier::ActiveCqb
        );
    }

    #[test]
    fn spatial_index_radius_hostile_vehicle_proximity_and_retention() {
        let mut idx = NpcSpatialIndex::default();
        idx.clear_and_rebuild_npcs([
            make_ref(1, 2, glam::DVec3::new(0.0, 0.0, 0.0), true),
            make_ref(2, 4, glam::DVec3::new(10.0, 0.0, 0.0), true),
            make_ref(3, 4, glam::DVec3::new(5.0, 0.0, 0.0), false),
            make_ref(4, 3, glam::DVec3::new(30.0, 0.0, 0.0), true),
            make_ref(5, 3, glam::DVec3::new(f64::NAN, 0.0, 0.0), true),
        ]);
        assert_eq!(idx.npc_count(), 4);

        let mut out = Vec::new();
        idx.query_npcs_within(glam::DVec3::ZERO, 12.0, &mut out);
        let mut ids: Vec<u32> = out.iter().map(|r| r.npc_id).collect();
        ids.sort_unstable();
        assert_eq!(ids, vec![1, 2, 3]);

        // Hostile query excludes self, dead bots, friendly team, and out-of-range bots
        idx.query_hostile_npcs_within(
            glam::DVec3::ZERO,
            15.0,
            Some(test_entity(1)),
            |team| team != 2,
            &mut out,
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].npc_id, 2);

        // Non-finite query args return empty safely without hanging
        idx.query_npcs_within(glam::DVec3::NAN, 12.0, &mut out);
        assert!(out.is_empty());
        idx.query_npcs_within(glam::DVec3::ZERO, f64::NAN, &mut out);
        assert!(out.is_empty());
        idx.query_npcs_within(glam::DVec3::ZERO, f64::INFINITY, &mut out);
        assert!(out.is_empty());

        // Vehicle proximity at 14.0 m
        idx.clear_and_rebuild_vehicles([
            glam::DVec3::new(13.5, 0.0, 0.0),
            glam::DVec3::new(f64::INFINITY, 0.0, 0.0),
        ]);
        assert_eq!(idx.vehicle_count(), 1);
        assert!(idx.has_vehicle_within(glam::DVec3::ZERO, 14.0));
        assert!(!idx.has_vehicle_within(glam::DVec3::ZERO, 13.0));
        assert!(!idx.has_vehicle_within(glam::DVec3::new(50.0, 0.0, 0.0), 14.0));
        assert!(!idx.has_vehicle_within(glam::DVec3::NAN, 14.0));
        assert!(!idx.has_vehicle_within(glam::DVec3::ZERO, f64::INFINITY));

        // Bucket capacity retention under normal cell counts, pruning only above 4096 cells
        let cells_before = idx.retained_cell_count();
        idx.clear_and_rebuild_npcs([make_ref(1, 2, glam::DVec3::ZERO, true)]);
        assert_eq!(idx.retained_cell_count(), cells_before);

        idx.clear_and_rebuild_npcs((0..4200_u32).map(|i| {
            make_ref(
                i + 1,
                2,
                glam::DVec3::new(f64::from(i) * CELL_SIZE_M, 0.0, 0.0),
                true,
            )
        }));
        idx.clear_and_rebuild_npcs([make_ref(1, 2, glam::DVec3::ZERO, true)]);
        assert!(idx.retained_cell_count() <= MAX_RETAINED_CELLS);
        assert_eq!(idx.retained_cell_count(), 1);
    }

    #[test]
    fn should_run_distributes_phase_evenly_across_100_npcs() {
        const NUM_NPCS: u32 = 100;
        for stride in [1_u32, 2, 4, 5, 10, 20, 40] {
            let min_per_tick = (NUM_NPCS / stride) as usize;
            let max_per_tick = NUM_NPCS.div_ceil(stride) as usize;
            let mut per_npc_runs = [0_u32; NUM_NPCS as usize];

            for tick in 0..stride {
                let mut active_this_tick = 0_usize;
                for npc_id in 0..NUM_NPCS {
                    if AiLodTier::should_run(tick, npc_id, stride) {
                        active_this_tick += 1;
                        per_npc_runs[npc_id as usize] += 1;
                    }
                }
                assert!(
                    (min_per_tick..=max_per_tick).contains(&active_this_tick),
                    "stride={stride} tick={tick} ran {active_this_tick} bots (expected {min_per_tick}..={max_per_tick})"
                );
            }
            assert!(
                per_npc_runs.iter().all(|&c| c == 1),
                "every NPC must run exactly once per stride={stride} period"
            );
        }

        // EmptyMap stride never runs
        for npc_id in 0..NUM_NPCS {
            assert!(!AiLodTier::should_run(0, npc_id, AiLodTier::EmptyMap.brain_stride()));
        }
    }

    #[test]
    fn should_send_npc_to_player_gates_cadence_without_dropping() {
        let p = glam::DVec3::ZERO;
        // Event changes always transmit immediately regardless of distance
        assert!(should_send_npc_to_player(
            glam::DVec3::new(500.0, 0.0, 0.0),
            p,
            3,
            7,
            true
        ));

        let count_sends = |dist: f64| -> usize {
            (0..20_u32)
                .filter(|&tick| {
                    should_send_npc_to_player(glam::DVec3::new(dist, 0.0, 0.0), p, tick, 7, false)
                })
                .count()
        };
        assert_eq!(count_sends(30.0), 20);
        assert_eq!(count_sends(90.0), 10);
        assert_eq!(count_sends(150.0), 4);
        assert_eq!(count_sends(300.0), 1);
    }

    #[test]
    fn metrics_debug_summary_formats_all_ten_states_and_counters() {
        let mut metrics = NpcAiMetrics {
            total_npcs: 100,
            alive_npcs: 96,
            tier_counts: [24, 30, 22, 20, 0],
            state_histogram: [12, 6, 28, 10, 8, 4, 2, 11, 7, 8],
            astar_solves_last_tick: 9,
            astar_expansions_last_tick: 1450,
            optical_rays_last_tick: 210,
            cover_searches_last_tick: 6,
            worker_threads_used: 10,
            ..NpcAiMetrics::default()
        };
        metrics.record_tick_us(2400, 850);
        let summary = metrics.format_debug_summary();

        assert!(summary.contains("alive=96/100"));
        assert!(summary.contains("T0=24 T1=30 T2=22 T3=20 T4=0"));
        assert!(summary.contains("A*=9/1450exp"));
        assert!(summary.contains("rays=210"));
        assert!(summary.contains("cov=6"));
        assert!(summary.contains("P1=2400us P2=850us"));
        assert!(summary.contains("(10T)"));
        for (idx, label) in TACTICAL_STATE_LABELS.iter().enumerate() {
            let expected = format!("{label}={}", metrics.state_histogram[idx]);
            assert!(
                summary.contains(&expected),
                "debug summary missing `{expected}` in: {summary}"
            );
        }
    }
}

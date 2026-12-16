use std::collections::{HashMap, HashSet};

use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::prelude::*;
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue};
use bevy::render::{ExtractSchedule, MainWorld, RenderApp};
use bytemuck::{Pod, Zeroable};
use glam::{Mat3, Mat4, Quat, Vec3};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_client_world::client_terrain_set::ClientTerrainSet;
use mcrs_minecraft_client_world::column_change::ColumnChange;
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_entity_render::PlayerModel;
use mcrs_minecraft_entity_visual::Motion as EntityMotion;
use mcrs_minecraft_render::{DeferredFrame, FrameView, WorldPass};
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::{BlockPos, ColumnPos};

use crate::render::atmosphere::Sector0AtmosphereState;
use crate::render::config::Sector0RenderConfig;
use crate::render::depth_copy::Sector0DepthCopy;
use crate::render::geo_gbuffer::sphere_in_frustum;
use crate::render::hdr_lighting::{Sector0HdrTarget, run_hdr_lighting};
use crate::render::vfx_pass::rain::is_snowy_block;
use crate::render::water_pass::run_water_pass;
use crate::vehicle::control::VehicleControlState;

pub const MAX_DECALS: usize = 2048;
pub const MAX_VEHICLE_HIT_DECALS: usize = 256;
const MAX_GPU_DECALS: usize = MAX_DECALS + MAX_VEHICLE_HIT_DECALS;
pub const MAX_FOOTPRINTS: usize = sector0_protocol::limits::MAX_FOOTPRINTS;
pub const FOOTPRINT_LIFETIME_S: f32 = 45.0;
const FOOTPRINT_BASE_ALPHA: f32 = 0.78;
pub const MAX_TRACK_MARKS: usize = 480;
pub const TRACK_MARK_LIFETIME_S: f32 = 30.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecalKind {
    TrackMark = 0,
    ScorchCrater = 1,
    BulletHole = 2,
    BloodDecal = 3,
    ArmorHitDecal = 4,
    SnowFootprint = 5,
    BloodyTrackMark = 6,
}

#[derive(Clone, Debug)]
pub struct DecalEntry {
    pub pos_world: [f64; 3],
    pub yaw_rad: f32,
    /// Unit surface normal (`[0, 1, 0]` for ground, wall/armor normal for vertical surfaces).
    pub normal: [f32; 3],
    pub half_extents: [f32; 3],
    pub kind: DecalKind,
    pub color: [f32; 3],
    pub alpha: f32,
    pub seed: f32,
    /// Optional supporting voxel block below a ground decal; pruned automatically if blasted away.
    pub support_block: Option<IVec3>,
    /// Optional exact block-state id (e.g. doors); pruned immediately if the block toggles or breaks.
    pub support_state: Option<u16>,
}

impl DecalEntry {
    /// For `DecalKind::SnowFootprint`, `seed >= 0.0` encodes the right boot and `seed < 0.0` the left boot.
    #[must_use]
    pub fn is_right_foot(&self) -> bool {
        self.seed >= 0.0
    }
}

#[inline]
fn mat4_from_mat3_translation(m: Mat3, t: Vec3) -> Mat4 {
    Mat4::from_cols(
        m.x_axis.extend(0.0),
        m.y_axis.extend(0.0),
        m.z_axis.extend(0.0),
        t.extend(1.0),
    )
}

/// Cached decal linear basis + inverse (`Mat4::inverse()` computed once on creation/update)
/// and section-relative `model`/`inv_model` updated via one 3x3 multiply on section crossings.
#[derive(Clone, Copy, Debug)]
struct CachedDecalMatrix {
    linear: Mat3,
    inv_linear: Mat3,
    bound_radius: f32,
    cached_section: Option<IVec3>,
    cached_rel: Vec3,
    model: Mat4,
    inv_model: Mat4,
}

impl CachedDecalMatrix {
    fn from_entry(d: &DecalEntry) -> Self {
        let scale = Vec3::new(
            d.half_extents[0] * 2.0,
            d.half_extents[1] * 2.0,
            d.half_extents[2] * 2.0,
        );
        let n = Vec3::from_array(d.normal).normalize_or_zero();
        let align = if n.length_squared() > 0.25 {
            Quat::from_rotation_arc(Vec3::Y, n)
        } else {
            Quat::IDENTITY
        };
        let rs = Mat4::from_scale_rotation_translation(
            scale,
            align * Quat::from_rotation_y(d.yaw_rad),
            Vec3::ZERO,
        );
        let inv_rs = rs.inverse();
        let linear = Mat3::from_cols(
            rs.x_axis.truncate(),
            rs.y_axis.truncate(),
            rs.z_axis.truncate(),
        );
        let inv_linear = Mat3::from_cols(
            inv_rs.x_axis.truncate(),
            inv_rs.y_axis.truncate(),
            inv_rs.z_axis.truncate(),
        );
        Self {
            linear,
            inv_linear,
            bound_radius: Vec3::from_array(d.half_extents).length(),
            cached_section: None,
            cached_rel: Vec3::ZERO,
            model: Mat4::IDENTITY,
            inv_model: Mat4::IDENTITY,
        }
    }

    #[inline]
    fn section_rel(&self, pos_world: [f64; 3], cam_sec: IVec3) -> Vec3 {
        if self.cached_section == Some(cam_sec) {
            self.cached_rel
        } else {
            Vec3::new(
                (pos_world[0] - f64::from(cam_sec.x) * 16.0) as f32,
                (pos_world[1] - f64::from(cam_sec.y) * 16.0) as f32,
                (pos_world[2] - f64::from(cam_sec.z) * 16.0) as f32,
            )
        }
    }

    fn resolve_for_section(&mut self, pos_world: [f64; 3], cam_sec: IVec3) -> (Vec3, Mat4, Mat4) {
        if self.cached_section != Some(cam_sec) {
            let rel = Vec3::new(
                (pos_world[0] - f64::from(cam_sec.x) * 16.0) as f32,
                (pos_world[1] - f64::from(cam_sec.y) * 16.0) as f32,
                (pos_world[2] - f64::from(cam_sec.z) * 16.0) as f32,
            );
            let inv_t = -(self.inv_linear * rel);
            self.cached_rel = rel;
            self.model = mat4_from_mat3_translation(self.linear, rel);
            self.inv_model = mat4_from_mat3_translation(self.inv_linear, inv_t);
            self.cached_section = Some(cam_sec);
        }
        (self.cached_rel, self.model, self.inv_model)
    }
}

#[inline]
fn decal_in_frustum(clip_from_rel: &Mat4, rel: Vec3, bound_radius: f32) -> bool {
    sphere_in_frustum(clip_from_rel, [rel.x, rel.y, rel.z, bound_radius], true)
}

#[inline]
fn camera_overlaps_decal_box(inv_model: &Mat4, half_extents: [f32; 3], cam_off: Vec3) -> bool {
    let local = inv_model.transform_point3(cam_off);
    // Expand by 0.35 m world margin (exceeds camera near plane) in local unit-cube space.
    let mx = 0.5 + 0.35 / (half_extents[0] * 2.0).max(0.02);
    let my = 0.5 + 0.35 / (half_extents[1] * 2.0).max(0.02);
    let mz = 0.5 + 0.35 / (half_extents[2] * 2.0).max(0.02);
    local.x.abs() <= mx && local.y.abs() <= my && local.z.abs() <= mz
}

/// Order-preserving in-place compaction keeping `decals` and `cached_matrices` 1-to-1 aligned.
fn retain_parallel_mut(
    decals: &mut Vec<DecalEntry>,
    matrices: &mut Vec<CachedDecalMatrix>,
    mut keep: impl FnMut(&mut DecalEntry) -> bool,
) -> bool {
    let before = decals.len();
    let mut read = 0usize;
    let mut write = 0usize;
    while read < decals.len() {
        if keep(&mut decals[read]) {
            if write != read {
                decals.swap(write, read);
                if read < matrices.len() && write < matrices.len() {
                    matrices.swap(write, read);
                }
            }
            write += 1;
        }
        read += 1;
    }
    decals.truncate(write);
    matrices.truncate(write);
    decals.len() != before
}

#[derive(Resource, Default, Debug)]
pub struct Sector0DecalStore {
    pub decals: Vec<DecalEntry>,
    pub vehicle_hit_decals: Vec<DecalEntry>,
    cached_matrices: Vec<CachedDecalMatrix>,
    vehicle_cached_matrices: Vec<CachedDecalMatrix>,
    by_column: HashMap<ColumnPos, Vec<usize>>,
    next_slot: usize,
    footprint_ages: HashMap<u32, f32>,
    next_footprint_id: u32,
    track_mark_ages: HashMap<u32, (f32, f32)>,
    next_track_mark_id: u32,
    revision: u64,
}

impl Sector0DecalStore {
    #[inline]
    fn support_column(b: IVec3) -> ColumnPos {
        ColumnPos::new(b.x >> 4, b.z >> 4)
    }

    fn index_insert(&mut self, idx: usize) {
        if let Some(b) = self.decals.get(idx).and_then(|d| d.support_block) {
            self.by_column
                .entry(Self::support_column(b))
                .or_default()
                .push(idx);
        }
    }

    fn index_remove(&mut self, idx: usize) {
        let Some(b) = self.decals.get(idx).and_then(|d| d.support_block) else {
            return;
        };
        let col = Self::support_column(b);
        let mut empty = false;
        if let Some(bucket) = self.by_column.get_mut(&col) {
            if let Some(pos) = bucket.iter().position(|&i| i == idx) {
                bucket.swap_remove(pos);
            }
            empty = bucket.is_empty();
        }
        if empty {
            self.by_column.remove(&col);
        }
    }

    fn rebuild_column_index(&mut self) {
        self.by_column.clear();
        for (idx, d) in self.decals.iter().enumerate() {
            if let Some(b) = d.support_block {
                self.by_column
                    .entry(Self::support_column(b))
                    .or_default()
                    .push(idx);
            }
        }
    }

    fn remove_decal_at(&mut self, idx: usize) -> DecalEntry {
        let removed = self.decals.remove(idx);
        if idx < self.cached_matrices.len() {
            self.cached_matrices.remove(idx);
        }
        self.rebuild_column_index();
        removed
    }

    fn clear(&mut self) {
        self.decals.clear();
        self.cached_matrices.clear();
        self.by_column.clear();
        self.vehicle_hit_decals.clear();
        self.vehicle_cached_matrices.clear();
        self.footprint_ages.clear();
        self.track_mark_ages.clear();
        self.next_slot = 0;
        self.revision = self.revision.wrapping_add(1);
    }

    fn footprint_key(entry: &DecalEntry) -> u32 {
        entry.seed.abs().round() as u32
    }

    fn track_mark_key(entry: &DecalEntry) -> u32 {
        entry.seed.abs().round() as u32
    }

    fn track_mark_alpha(base_alpha: f32, age: f32) -> f32 {
        let frac = (age / TRACK_MARK_LIFETIME_S).clamp(0.0, 1.0);
        (base_alpha * (1.0 - frac * frac)).clamp(0.0, 1.0)
    }

    fn validate_entry(entry: &DecalEntry) -> bool {
        entry.pos_world.iter().all(|v| v.is_finite())
            && entry
                .half_extents
                .iter()
                .all(|v| v.is_finite() && *v > 0.01)
            && entry.alpha.is_finite()
            && entry.yaw_rad.is_finite()
            && entry.seed.is_finite()
            && entry.color.iter().all(|v| v.is_finite())
    }

    /// Replaces dynamic per-frame vehicle hit decals (moving hulls & rotating turrets)
    /// without touching static terrain decals, footprints, or `TrackMark` entries.
    pub fn replace_vehicle_hit_decals(&mut self, decals: Vec<DecalEntry>) {
        let mut next: Vec<DecalEntry> = decals
            .into_iter()
            .filter(Self::validate_entry)
            .take(MAX_VEHICLE_HIT_DECALS)
            .collect();
        if self.vehicle_hit_decals.is_empty() && next.is_empty() {
            return;
        }
        let mut next_mats: Vec<CachedDecalMatrix> =
            next.iter().map(CachedDecalMatrix::from_entry).collect();
        std::mem::swap(&mut self.vehicle_hit_decals, &mut next);
        std::mem::swap(&mut self.vehicle_cached_matrices, &mut next_mats);
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn push(&mut self, entry: DecalEntry) {
        if !Self::validate_entry(&entry) {
            return;
        }
        if entry.kind == DecalKind::TrackMark {
            self.push_track_mark(entry);
            return;
        }
        let mat = CachedDecalMatrix::from_entry(&entry);
        if self.decals.len() < MAX_DECALS {
            let idx = self.decals.len();
            self.decals.push(entry);
            self.cached_matrices.push(mat);
            self.index_insert(idx);
        } else {
            let idx = self.next_slot % MAX_DECALS;
            self.index_remove(idx);
            if self.decals[idx].kind == DecalKind::SnowFootprint {
                let key = Self::footprint_key(&self.decals[idx]);
                self.footprint_ages.remove(&key);
            } else if self.decals[idx].kind == DecalKind::TrackMark {
                let key = Self::track_mark_key(&self.decals[idx]);
                self.track_mark_ages.remove(&key);
            }
            self.decals[idx] = entry;
            if idx < self.cached_matrices.len() {
                self.cached_matrices[idx] = mat;
            } else {
                self.cached_matrices = self
                    .decals
                    .iter()
                    .map(CachedDecalMatrix::from_entry)
                    .collect();
            }
            self.index_insert(idx);
            self.next_slot = self.next_slot.wrapping_add(1);
        }
        self.revision = self.revision.wrapping_add(1);
    }

    /// Pushes a normal tank `DecalKind::TrackMark` under a dedicated 480-entry FIFO cap
    /// with 30-second smooth fade-out, never evicting combat scorches, bullet holes, or blood.
    pub fn push_track_mark(&mut self, mut entry: DecalEntry) {
        if !Self::validate_entry(&entry) {
            return;
        }
        entry.kind = DecalKind::TrackMark;
        let track_count = self
            .decals
            .iter()
            .filter(|d| d.kind == DecalKind::TrackMark)
            .count();
        if track_count == 0 && self.decals.len() >= MAX_DECALS {
            return;
        }
        if track_count >= MAX_TRACK_MARKS
            && let Some(oldest_idx) = self
                .decals
                .iter()
                .position(|d| d.kind == DecalKind::TrackMark)
        {
            let removed = self.remove_decal_at(oldest_idx);
            self.track_mark_ages.remove(&Self::track_mark_key(&removed));
        }
        let id = self.next_track_mark_id.max(1);
        self.next_track_mark_id = if id >= 8_000_000 { 1 } else { id + 1 };
        let base_alpha = entry.alpha.clamp(0.0, 1.0);
        entry.seed = id as f32;
        entry.alpha = base_alpha;
        let mat = CachedDecalMatrix::from_entry(&entry);
        self.track_mark_ages.insert(id, (0.0, base_alpha));
        if self.decals.len() < MAX_DECALS {
            let idx = self.decals.len();
            self.decals.push(entry);
            self.cached_matrices.push(mat);
            self.index_insert(idx);
        } else if let Some(oldest_idx) = self
            .decals
            .iter()
            .position(|d| d.kind == DecalKind::TrackMark)
        {
            let removed = self.remove_decal_at(oldest_idx);
            self.track_mark_ages.remove(&Self::track_mark_key(&removed));
            let idx = self.decals.len();
            self.decals.push(entry);
            self.cached_matrices.push(mat);
            self.index_insert(idx);
        } else {
            self.track_mark_ages.remove(&id);
            return;
        }
        self.revision = self.revision.wrapping_add(1);
    }

    /// Advances normal `DecalKind::TrackMark` ages and smoothly fades them out over `30.0 s`.
    pub fn tick_track_marks(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 || self.track_mark_ages.is_empty() {
            return;
        }
        let ages = &mut self.track_mark_ages;
        let removed = retain_parallel_mut(&mut self.decals, &mut self.cached_matrices, |d| {
            if d.kind != DecalKind::TrackMark {
                return true;
            }
            let key = Self::track_mark_key(d);
            let Some((age, base_alpha)) = ages.get_mut(&key) else {
                return true;
            };
            *age += dt;
            if *age >= TRACK_MARK_LIFETIME_S {
                ages.remove(&key);
                return false;
            }
            d.alpha = Self::track_mark_alpha(*base_alpha, *age);
            true
        });
        if removed {
            self.rebuild_column_index();
        }
        self.revision = self.revision.wrapping_add(1);
    }

    /// Returns true if an active `DecalKind::BloodyTrackMark` sits within `radius_m` of `pos_world`.
    #[must_use]
    pub fn has_bloody_track_near(&self, pos_world: [f64; 3], radius_m: f64) -> bool {
        if !pos_world.iter().all(|v| v.is_finite()) || !radius_m.is_finite() || radius_m <= 0.0 {
            return false;
        }
        let r2 = radius_m * radius_m;
        self.decals.iter().any(|d| {
            if d.kind != DecalKind::BloodyTrackMark {
                return false;
            }
            let dx = d.pos_world[0] - pos_world[0];
            let dy = d.pos_world[1] - pos_world[1];
            let dz = d.pos_world[2] - pos_world[2];
            dx * dx + dy * dy + dz * dz <= r2
        })
    }

    fn footprint(
        pos_world: [f64; 3],
        yaw_rad: f32,
        partial_step: bool,
        seed: f32,
        support_block: IVec3,
        age: f32,
    ) -> DecalEntry {
        DecalEntry {
            pos_world,
            yaw_rad,
            normal: [0.0, 1.0, 0.0],
            half_extents: [0.16, if partial_step { 0.11 } else { 0.18 }, 0.24],
            kind: DecalKind::SnowFootprint,
            color: [0.32, 0.40, 0.54],
            alpha: Self::opacity(age),
            seed,
            support_block: Some(support_block),
            support_state: None,
        }
    }

    fn opacity(age: f32) -> f32 {
        let frac = (age / FOOTPRINT_LIFETIME_S).clamp(0., 1.);
        FOOTPRINT_BASE_ALPHA * (1. - ((frac - 0.55) / 0.45).clamp(0., 1.))
    }

    /// Reconcile the small visible set in one linear pass without touching
    /// scorch, decals or the slot cursor used by other effects.
    fn hydrate(&mut self, clock: u32, footprints: &[sector0_protocol::Footprint]) {
        let removed = retain_parallel_mut(&mut self.decals, &mut self.cached_matrices, |d| {
            d.kind != DecalKind::SnowFootprint
        });
        self.footprint_ages.clear();
        let limit = MAX_FOOTPRINTS.min(MAX_DECALS.saturating_sub(self.decals.len()));
        let mut added = false;
        for stamp in footprints
            .iter()
            .skip(footprints.len().saturating_sub(limit))
        {
            let age = clock.wrapping_sub(stamp.born) as f32 * 0.025;
            if age >= FOOTPRINT_LIFETIME_S {
                continue;
            }
            let [x, _, z] = stamp.pos;
            let block = IVec3::new(x.floor() as i32, stamp.ground_y, z.floor() as i32);
            let seed = if stamp.right {
                stamp.id as f32
            } else {
                -(stamp.id as f32)
            };
            // Only legacy, locally predicted steps own a local clock.
            // Network stamps are retired by the common server clock.
            let entry = Self::footprint(stamp.pos, stamp.yaw, stamp.partial, seed, block, age);
            let mat = CachedDecalMatrix::from_entry(&entry);
            self.decals.push(entry);
            self.cached_matrices.push(mat);
            added = true;
        }
        if removed || added {
            self.rebuild_column_index();
        }
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn push_snow_footprint(
        &mut self,
        pos_world: [f64; 3],
        yaw_rad: f32,
        right_foot: bool,
        support_block: IVec3,
        partial_step: bool,
    ) {
        if !pos_world.iter().all(|v| v.is_finite()) || !yaw_rad.is_finite() {
            return;
        }
        let fp_count = self
            .decals
            .iter()
            .filter(|d| d.kind == DecalKind::SnowFootprint)
            .count();
        if fp_count == 0 && self.decals.len() >= MAX_DECALS {
            return;
        }
        if fp_count >= MAX_FOOTPRINTS
            && let Some(oldest_idx) = self
                .decals
                .iter()
                .position(|d| d.kind == DecalKind::SnowFootprint)
        {
            let removed = self.remove_decal_at(oldest_idx);
            self.footprint_ages.remove(&Self::footprint_key(&removed));
        }
        let id = self.next_footprint_id.max(1);
        self.next_footprint_id = if id >= 8_000_000 { 1 } else { id + 1 };
        let seed = if right_foot { id as f32 } else { -(id as f32) };
        self.footprint_ages.insert(id, 0.0);
        let entry = Self::footprint(pos_world, yaw_rad, partial_step, seed, support_block, 0.);
        let mat = CachedDecalMatrix::from_entry(&entry);
        if self.decals.len() < MAX_DECALS {
            let idx = self.decals.len();
            self.decals.push(entry);
            self.cached_matrices.push(mat);
            self.index_insert(idx);
        } else if let Some(oldest_fp) = self
            .decals
            .iter()
            .position(|d| d.kind == DecalKind::SnowFootprint)
        {
            let removed = self.remove_decal_at(oldest_fp);
            self.footprint_ages.remove(&Self::footprint_key(&removed));
            let idx = self.decals.len();
            self.decals.push(entry);
            self.cached_matrices.push(mat);
            self.index_insert(idx);
        }
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn tick_footprints(&mut self, dt: f32, snowfall_intensity: f32) {
        if !dt.is_finite() || dt <= 0.0 || self.footprint_ages.is_empty() {
            return;
        }
        let snow = if snowfall_intensity.is_finite() {
            snowfall_intensity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let age_step = dt * (1.0 + 3.5 * snow);
        let ages = &mut self.footprint_ages;
        let removed = retain_parallel_mut(&mut self.decals, &mut self.cached_matrices, |d| {
            if d.kind != DecalKind::SnowFootprint {
                return true;
            }
            let key = Self::footprint_key(d);
            let Some(age) = ages.get_mut(&key) else {
                return true;
            };
            *age += age_step;
            if *age >= FOOTPRINT_LIFETIME_S {
                ages.remove(&key);
                return false;
            }
            d.alpha = Self::opacity(*age);
            true
        });
        if removed {
            self.rebuild_column_index();
        }
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn push_scorch(&mut self, pos_world: [f64; 3], radius: f32) {
        let r = radius.clamp(0.4, 8.0);
        let support = IVec3::new(
            pos_world[0].floor() as i32,
            (pos_world[1] - 0.5).floor() as i32,
            pos_world[2].floor() as i32,
        );
        self.push(DecalEntry {
            pos_world,
            yaw_rad: (pos_world[0] * 1.7 + pos_world[2] * 3.1) as f32,
            normal: [0.0, 1.0, 0.0],
            half_extents: [r, 0.65, r],
            kind: DecalKind::ScorchCrater,
            color: [0.025, 0.022, 0.020],
            alpha: 0.85,
            seed: (self.decals.len() as f32) * 0.37,
            support_block: Some(support),
            support_state: None,
        });
    }

    /// Re-checks live voxel support so ground decals never float over craters or broken snow.
    pub fn prune_unsupported(&mut self, is_solid: impl Fn(IVec3) -> bool) {
        self.prune_with_support(|b, _expected_state| is_solid(b));
    }

    /// Re-checks live voxel support and optional exact block-state ids (e.g. doors toggled open/closed).
    /// `support_state_at(pos)` returns `Some(current_state_number)` while the voxel can support decals,
    /// or `None` if it became air/unsupported.
    pub fn prune_unsupported_states(&mut self, support_state_at: impl Fn(IVec3) -> Option<u16>) {
        self.prune_with_support(|b, expected| {
            let Some(current) = support_state_at(b) else {
                return false;
            };
            expected.is_none_or(|exp| current == exp)
        });
    }

    /// Re-checks live voxel support ONLY for decals indexed in `dirty_columns` instead of scanning
    /// all `MAX_DECALS` entries on every chunk update.
    pub fn prune_unsupported_states_in_columns(
        &mut self,
        dirty_columns: &HashSet<ColumnPos>,
        support_state_at: impl Fn(IVec3) -> Option<u16>,
    ) {
        if dirty_columns.is_empty() || self.decals.is_empty() || self.by_column.is_empty() {
            return;
        }
        let mut to_remove: Vec<usize> = Vec::new();
        for col in dirty_columns {
            let Some(indices) = self.by_column.get(col) else {
                continue;
            };
            for &idx in indices {
                let Some(d) = self.decals.get(idx) else {
                    continue;
                };
                let Some(support_block) = d.support_block else {
                    continue;
                };
                let keep = match support_state_at(support_block) {
                    Some(current) => d.support_state.is_none_or(|exp| current == exp),
                    None => false,
                };
                if !keep {
                    to_remove.push(idx);
                }
            }
        }
        if to_remove.is_empty() {
            return;
        }
        to_remove.sort_unstable();
        to_remove.dedup();
        let mut remove_cursor = 0usize;
        let mut cur_idx = 0usize;
        let mut write = 0usize;
        let ages = &mut self.footprint_ages;
        let track_ages = &mut self.track_mark_ages;
        while cur_idx < self.decals.len() {
            let drop_this =
                remove_cursor < to_remove.len() && to_remove[remove_cursor] == cur_idx;
            if drop_this {
                remove_cursor += 1;
                let d = &self.decals[cur_idx];
                if d.kind == DecalKind::SnowFootprint {
                    ages.remove(&Self::footprint_key(d));
                } else if d.kind == DecalKind::TrackMark {
                    track_ages.remove(&Self::track_mark_key(d));
                }
            } else {
                if write != cur_idx {
                    self.decals.swap(write, cur_idx);
                    if cur_idx < self.cached_matrices.len() && write < self.cached_matrices.len() {
                        self.cached_matrices.swap(write, cur_idx);
                    }
                }
                write += 1;
            }
            cur_idx += 1;
        }
        self.decals.truncate(write);
        self.cached_matrices.truncate(write);
        self.rebuild_column_index();
        self.revision = self.revision.wrapping_add(1);
    }

    fn prune_with_support(&mut self, is_supported: impl Fn(IVec3, Option<u16>) -> bool) {
        let ages = &mut self.footprint_ages;
        let track_ages = &mut self.track_mark_ages;
        let removed = retain_parallel_mut(&mut self.decals, &mut self.cached_matrices, |d| {
            let keep = d
                .support_block
                .is_none_or(|b| is_supported(b, d.support_state));
            if !keep {
                if d.kind == DecalKind::SnowFootprint {
                    ages.remove(&Self::footprint_key(d));
                } else if d.kind == DecalKind::TrackMark {
                    track_ages.remove(&Self::track_mark_key(d));
                }
            }
            keep
        });
        if removed {
            self.rebuild_column_index();
            self.revision = self.revision.wrapping_add(1);
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct SnowFootSurface {
    pub surface_y: f64,
    pub support_block: IVec3,
    pub partial_step: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct FootprintWalker {
    stride: sector0_medical::body_pose::gait::Stride,
    last: Option<glam::DVec3>,
    dt: f32,
}

impl FootprintWalker {
    /// Local fallback for previous servers. The render copy of the local
    /// player is explicitly excluded by network id in the caller.
    fn advance(
        &mut self,
        pos: glam::DVec3,
        yaw: f32,
        dt: f32,
        surface: impl FnOnce(glam::DVec3) -> Option<SnowFootSurface>,
        store: &mut Sector0DecalStore,
    ) {
        self.dt = (self.dt + dt).min(0.1);
        if self.last == Some(pos) {
            return;
        }
        self.last = Some(pos);
        if let Some(step) = self.stride.advance(pos, yaw, std::mem::take(&mut self.dt))
            && let Some(surf) = surface(step.sole)
        {
            store.push_snow_footprint(
                step.sole.with_y(surf.surface_y).to_array(),
                step.yaw,
                step.right,
                surf.support_block,
                surf.partial_step,
            );
        }
    }
}

fn block_foot_height(
    blocks: &Blocks,
    id: mcrs_voxel::BlockStateId,
    local_x: f32,
    local_z: f32,
) -> (f32, bool) {
    let (_, snow_layer_h) = is_snowy_block(blocks, id);
    let shape = blocks.shape(blocks.state(id).collision_shape);
    let h = sector0_medical::body_pose::gait::sole_height(
        local_x,
        local_z,
        shape.iter().map(|b| (b.min.to_array(), b.max.to_array())),
    )
    .max(snow_layer_h);
    let is_partial = h > 0.0 && h < 0.995 || shape.len() > 1;
    (h, is_partial)
}

fn has_adjacent_snow(columns: &ColumnStore, blocks: &Blocks, bp: IVec3) -> bool {
    const NEIGHBORS: [(i32, i32, i32); 8] = [
        (1, 0, 0),
        (-1, 0, 0),
        (0, 0, 1),
        (0, 0, -1),
        (1, -1, 0),
        (-1, -1, 0),
        (0, -1, 1),
        (0, -1, -1),
    ];
    NEIGHBORS.iter().any(|&(dx, dy, dz)| {
        columns
            .block(BlockPos::new(bp.x + dx, bp.y + dy, bp.z + dz))
            .is_ok_and(|id| is_snowy_block(blocks, id).0)
    })
}

fn resolve_snow_foot_surface(
    columns: &ColumnStore,
    blocks: &Blocks,
    pos: glam::DVec3,
) -> Option<SnowFootSurface> {
    let bx = pos.x.floor() as i32;
    let bz = pos.z.floor() as i32;
    let base_y = pos.y.floor() as i32;
    let lx = (pos.x - f64::from(bx)) as f32;
    let lz = (pos.z - f64::from(bz)) as f32;
    let mut best: Option<(f64, SnowFootSurface)> = None;
    for by in [base_y, base_y - 1, base_y + 1] {
        let Ok(id) = columns.block(BlockPos::new(bx, by, bz)) else {
            continue;
        };
        if blocks.state(id).flags.contains(BlockStateFlags::IS_AIR) {
            continue;
        }
        let (snowy, _) = is_snowy_block(blocks, id);
        let (h, partial_step) = block_foot_height(blocks, id, lx, lz);
        if h <= 0.0 {
            continue;
        }
        let bp = IVec3::new(bx, by, bz);
        let qualifies = snowy || (partial_step && has_adjacent_snow(columns, blocks, bp));
        if !qualifies {
            continue;
        }
        let surf_y = f64::from(by) + f64::from(h);
        let err = (pos.y - surf_y).abs();
        if err <= 0.45 && best.is_none_or(|(b_err, _)| err < b_err) {
            best = Some((
                err,
                SnowFootSurface {
                    surface_y: surf_y,
                    support_block: bp,
                    partial_step,
                },
            ));
        }
    }
    best.map(|(_, s)| s)
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DecalFrameUniforms {
    clip_from_relative: [[f32; 4]; 4],
    relative_from_clip: [[f32; 4]; 4],
    viewport: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DecalInstanceGpu {
    model_from_local: [[f32; 4]; 4],
    inv_model: [[f32; 4]; 4],
    color_alpha: [f32; 4],
    meta: [f32; 4],
}

#[derive(Resource, Default)]
struct ExtractedDecals {
    config: Sector0RenderConfig,
    decals: Vec<DecalEntry>,
    matrices: Vec<CachedDecalMatrix>,
    revision: u64,
}

#[derive(Resource)]
struct DecalGpuPipeline {
    /// Front-face reverse-Z `GreaterEqual` pipeline for normal decals outside the camera box
    /// (hardware early-Z rejects decals occluded behind walls, hills, and vehicles).
    pipeline: wgpu::RenderPipeline,
    /// Back-face reverse-Z `LessEqual` fallback for the 0..few decals overlapping the camera near plane.
    inside_pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    uniform_buf: wgpu::Buffer,
    instances_buf: wgpu::Buffer,
    cube_vb: wgpu::Buffer,
    cube_ib: wgpu::Buffer,
    index_count: u32,
    uploaded_key: Option<(u64, IVec3, [[f32; 4]; 4])>,
    uploaded_outside_count: u32,
    uploaded_inside_count: u32,
    outside_scratch: Vec<DecalInstanceGpu>,
    inside_scratch: Vec<DecalInstanceGpu>,
}

pub struct Sector0DecalPassPlugin;

impl Plugin for Sector0DecalPassPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Sector0DecalStore>().add_systems(
            Update,
            (
                prune_decals_on_chunk_change.after(ClientTerrainSet::Settle),
                emit_and_tick_snow_footprints.after(ClientTerrainSet::Settle),
            ),
        );

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedDecals>()
            .add_systems(ExtractSchedule, extract_decals)
            .add_systems(
                Core3d,
                run_decal_pass
                    .in_set(Core3dSystems::MainPass)
                    .after(WorldPass::Forward)
                    .after(run_hdr_lighting)
                    .before(run_water_pass)
                    .before(mcrs_minecraft_gui_render::draw_gui),
            );
    }
}

fn prune_decals_on_chunk_change(
    mut ended: MessageReader<mcrs_minecraft_network::client::ConnectionEnded>,
    mut changes: MessageReader<ColumnChange>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    mut store: ResMut<Sector0DecalStore>,
) {
    if ended.read().next().is_some() {
        store.clear();
    }
    if store.decals.is_empty() {
        let _ = changes.read().count();
        return;
    }
    let mut dirty_cols: HashSet<ColumnPos> = HashSet::new();
    for change in changes.read() {
        match change {
            ColumnChange::Arrived(p, _) | ColumnChange::Departed(p, _) => {
                dirty_cols.insert(*p);
            }
            ColumnChange::Filled(p) => {
                dirty_cols.insert(ColumnPos::new(p.0.x, p.0.z));
            }
            ColumnChange::Reblocked(p, _) => {
                dirty_cols.insert(ColumnPos::new(p.x >> 4, p.z >> 4));
            }
            ColumnChange::Relit(..) | ColumnChange::Signed(..) => {}
        }
    }
    if dirty_cols.is_empty() {
        return;
    }
    let (Some(columns), Some(blocks)) = (columns, blocks) else {
        return;
    };
    store.prune_unsupported_states_in_columns(&dirty_cols, |b| {
        columns.block(BlockPos::new(b.x, b.y, b.z)).ok().and_then(|id| {
            let flags = blocks.state(id).flags;
            let supported = !flags.contains(BlockStateFlags::IS_AIR)
                && (flags.contains(BlockStateFlags::IS_SOLID_RENDER)
                    || !blocks.shape(blocks.state(id).collision_shape).is_empty()
                    || is_snowy_block(&blocks, id).0);
            supported.then_some(id.number())
        })
    });
}

type Peers<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static EntityMotion,
        &'static mcrs_minecraft_entity_visual::ClientEntity,
    ),
    (With<PlayerModel>, Without<Player>),
>;

#[allow(clippy::too_many_arguments)]
fn emit_and_tick_snow_footprints(
    time: Res<Time>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    atmosphere: Option<Res<Sector0AtmosphereState>>,
    vehicle_ctrl: Option<Res<VehicleControlState>>,
    local_player: Query<&PhysicsTransform, With<Player>>,
    joined: Query<&mcrs_minecraft_client_world::joined_game::JoinedGame>,
    remote_players: Peers<'_, '_>,
    state: Option<Res<crate::protocol_bridge::Sector0ClientWorldState>>,
    mut last: Local<(u32, Option<u32>)>,
    mut walkers: Local<HashMap<u64, FootprintWalker>>,
    mut store: ResMut<Sector0DecalStore>,
) {
    let dt = time.delta_secs().min(0.1);
    let snowfall_intensity = atmosphere
        .as_deref()
        .map_or(0.0, |a| a.rain_level * a.snow_cover);
    store.tick_footprints(dt, snowfall_intensity);
    store.tick_track_marks(dt);
    if let Some(state) = state {
        let stamp = (state.environment.stamp().0, state.trails.sequence);
        if *last != stamp {
            walkers.clear();
            store.hydrate(state.trails.clock, &state.trails.entries);
            *last = stamp;
        }
        if stamp.1.is_some() {
            return;
        }
    }
    let (Some(columns), Some(blocks)) = (columns, blocks) else {
        return;
    };
    let surface = |at| resolve_snow_foot_surface(&columns, &blocks, at);
    let mut seen = HashSet::new();
    if !vehicle_ctrl.as_deref().is_some_and(|v| v.is_seated())
        && let Some(tf) = local_player.iter().next()
    {
        seen.insert(0_u64);
        let pos = glam::DVec3::from_array(tf.translation.to_array());
        walkers.entry(0_u64).or_default().advance(
            pos,
            -tf.rotation.yaw().to_radians(),
            dt,
            surface,
            &mut store,
        );
    }
    let local_id = joined.iter().next().map(|p| p.player_id);
    for (entity, motion, network) in &remote_players {
        if local_id == Some(network.network_id) {
            continue;
        }
        let key = entity.to_bits();
        seen.insert(key);
        let p = motion.current.position;
        let pos = glam::DVec3::new(p.x, p.y, p.z);
        walkers.entry(key).or_default().advance(
            pos,
            -motion.current.yaw.to_radians(),
            dt,
            surface,
            &mut store,
        );
    }
    walkers.retain(|k, _| seen.contains(k));
}

fn extract_decals(main: Res<MainWorld>, mut extracted: ResMut<ExtractedDecals>) {
    if let Some(cfg) = main.get_resource::<Sector0RenderConfig>() {
        extracted.config = *cfg;
    }
    if let Some(store) = main.get_resource::<Sector0DecalStore>() {
        let static_len = store.decals.len().min(MAX_DECALS);
        let dyn_len = store.vehicle_hit_decals.len().min(MAX_VEHICLE_HIT_DECALS);
        let total_len = static_len + dyn_len;
        if extracted.revision != store.revision
            || extracted.decals.len() != total_len
            || extracted.matrices.len() != total_len
        {
            extracted.decals.clear();
            extracted.matrices.clear();
            extracted.decals.reserve(total_len);
            extracted.matrices.reserve(total_len);
            for (i, d) in store.decals.iter().take(MAX_DECALS).enumerate() {
                extracted.decals.push(d.clone());
                extracted.matrices.push(
                    store
                        .cached_matrices
                        .get(i)
                        .copied()
                        .unwrap_or_else(|| CachedDecalMatrix::from_entry(d)),
                );
            }
            for (i, d) in store
                .vehicle_hit_decals
                .iter()
                .take(MAX_VEHICLE_HIT_DECALS)
                .enumerate()
            {
                extracted.decals.push(d.clone());
                extracted.matrices.push(
                    store
                        .vehicle_cached_matrices
                        .get(i)
                        .copied()
                        .unwrap_or_else(|| CachedDecalMatrix::from_entry(d)),
                );
            }
            extracted.revision = store.revision;
        }
    }
}

fn create_decal_pipeline(device: &wgpu::Device, queue: &wgpu::Queue) -> DecalGpuPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sector0_decal_wgsl"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/decal.wgsl").into()),
    });
    let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sector0_decal_bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sector0_decal_layout"),
        bind_group_layouts: &[Some(&bgl)],
        immediate_size: 0,
    });
    let vb_buffers = [Some(wgpu::VertexBufferLayout {
        array_stride: 12,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 0,
        }],
    })];
    let build_pipeline = |label, cull_mode, depth_compare| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &vb_buffers,
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: Some(cull_mode),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: CORE_3D_DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(depth_compare),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: Sector0HdrTarget::FORMAT,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::SrcAlpha,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                        // Preserve Sector0HdrTarget.a (smoke transmittance).
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::Zero,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    let pipeline = build_pipeline(
        "sector0_decal_pipeline",
        wgpu::Face::Back,
        wgpu::CompareFunction::GreaterEqual,
    );
    let inside_pipeline = build_pipeline(
        "sector0_decal_inside_pipeline",
        wgpu::Face::Front,
        wgpu::CompareFunction::LessEqual,
    );

    let verts: [[f32; 3]; 8] = [
        [-0.5, -0.5, -0.5],
        [0.5, -0.5, -0.5],
        [0.5, 0.5, -0.5],
        [-0.5, 0.5, -0.5],
        [-0.5, -0.5, 0.5],
        [0.5, -0.5, 0.5],
        [0.5, 0.5, 0.5],
        [-0.5, 0.5, 0.5],
    ];
    let indices: [u16; 36] = [
        0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 2, 3, 7, 2, 7, 6, 0, 4, 7, 0, 7, 3,
        1, 2, 6, 1, 6, 5,
    ];
    let cube_vb = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_decal_cube_vb"),
        size: std::mem::size_of_val(&verts) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&cube_vb, 0, bytemuck::cast_slice(&verts));
    let cube_ib = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_decal_cube_ib"),
        size: std::mem::size_of_val(&indices) as u64,
        usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    queue.write_buffer(&cube_ib, 0, bytemuck::cast_slice(&indices));

    let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_decal_uniforms"),
        size: std::mem::size_of::<DecalFrameUniforms>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let instances_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sector0_decal_instances"),
        size: (MAX_GPU_DECALS * std::mem::size_of::<DecalInstanceGpu>()) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    DecalGpuPipeline {
        pipeline,
        inside_pipeline,
        bgl,
        uniform_buf,
        instances_buf,
        cube_vb,
        cube_ib,
        index_count: indices.len() as u32,
        uploaded_key: None,
        uploaded_outside_count: 0,
        uploaded_inside_count: 0,
        outside_scratch: Vec::new(),
        inside_scratch: Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_decal_pass(
    mut commands: Commands,
    mut extracted: ResMut<ExtractedDecals>,
    frame: Option<Res<DeferredFrame>>,
    frame_view: Option<Res<FrameView>>,
    sky: Option<Res<mcrs_minecraft_render::sky::ExtractedSky>>,
    depth_copy: Option<Res<Sector0DepthCopy>>,
    hdr_target: Option<Res<Sector0HdrTarget>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipe_opt: Option<ResMut<DecalGpuPipeline>>,
    mut details: super::gpu_timers::Details,
    mut ctx: RenderContext,
) {
    let wgpu_dev = device.wgpu_device();
    if pipe_opt.is_none() {
        commands.insert_resource(create_decal_pipeline(wgpu_dev, &queue));
        return;
    }
    let plan = extracted.config.resolve();
    if !plan.use_hdr_pipeline || !plan.enable_decals || extracted.decals.is_empty() {
        return;
    }
    let (Some(frame), Some(frame_view), Some(depth_copy), Some(hdr_target), Some(mut pipe)) =
        (frame, frame_view, depth_copy, hdr_target, pipe_opt)
    else {
        return;
    };
    if hdr_target.size != depth_copy.size {
        return;
    }

    let cam_sec = frame_view.camera_section;
    let cam_off = Vec3::new(
        frame_view.camera_offset.x,
        frame_view.camera_offset.y,
        frame_view.camera_offset.z,
    );
    let clip_from_rel = Mat4::from_cols_array(&frame_view.clip_from_relative.to_cols_array());
    let clip_cols = clip_from_rel.to_cols_array_2d();
    let upload_key = (extracted.revision, cam_sec, clip_cols);
    let (outside_count, inside_count) = if pipe.uploaded_key == Some(upload_key) {
        (pipe.uploaded_outside_count, pipe.uploaded_inside_count)
    } else {
        let pipe = &mut *pipe;
        pipe.outside_scratch.clear();
        pipe.inside_scratch.clear();
        let extracted = &mut *extracted;
        for (d, cached) in extracted
            .decals
            .iter()
            .zip(extracted.matrices.iter_mut())
            .take(MAX_GPU_DECALS)
        {
            let rel = cached.section_rel(d.pos_world, cam_sec);
            // Skip distant decals (> 120 m) before frustum/matrix work.
            if rel.distance_squared(cam_off) > 120.0 * 120.0 {
                continue;
            }
            // CPU frustum cull decal box bounding sphere before uploading/drawing.
            if !decal_in_frustum(&clip_from_rel, rel, cached.bound_radius) {
                continue;
            }
            let (_, model, inv_model) = cached.resolve_for_section(d.pos_world, cam_sec);
            let inst = DecalInstanceGpu {
                model_from_local: model.to_cols_array_2d(),
                inv_model: inv_model.to_cols_array_2d(),
                color_alpha: [d.color[0], d.color[1], d.color[2], d.alpha.clamp(0.0, 1.0)],
                meta: [d.kind as u32 as f32, d.seed, 0.0, 0.0],
            };
            if camera_overlaps_decal_box(&inv_model, d.half_extents, cam_off) {
                pipe.inside_scratch.push(inst);
            } else {
                pipe.outside_scratch.push(inst);
            }
        }
        let outside_n = pipe.outside_scratch.len() as u32;
        let inside_n = pipe.inside_scratch.len() as u32;
        if outside_n > 0 {
            queue.write_buffer(
                &pipe.instances_buf,
                0,
                bytemuck::cast_slice(&pipe.outside_scratch),
            );
        }
        if inside_n > 0 {
            let byte_off = (outside_n as usize * std::mem::size_of::<DecalInstanceGpu>()) as u64;
            queue.write_buffer(
                &pipe.instances_buf,
                byte_off,
                bytemuck::cast_slice(&pipe.inside_scratch),
            );
        }
        pipe.uploaded_key = Some(upload_key);
        pipe.uploaded_outside_count = outside_n;
        pipe.uploaded_inside_count = inside_n;
        (outside_n, inside_n)
    };
    if outside_count == 0 && inside_count == 0 {
        return;
    }

    let day_factor = sky.as_deref().map_or(1.0, |s| {
        super::atmosphere::field_daylight(s.uniform.angles[0], s.uniform.sky_light[3])
    });
    let u = DecalFrameUniforms {
        clip_from_relative: clip_cols,
        relative_from_clip: clip_from_rel.inverse().to_cols_array_2d(),
        viewport: [
            hdr_target.size.x as f32,
            hdr_target.size.y as f32,
            day_factor,
            0.0,
        ],
    };
    queue.write_buffer(&pipe.uniform_buf, 0, bytemuck::bytes_of(&u));

    let bg = wgpu_dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sector0_decal_bg"),
        layout: &pipe.bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: pipe.uniform_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: pipe.instances_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(&depth_copy.view),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(&frame.targets[1]),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(&frame.targets[2]),
            },
        ],
    });

    let gpu_time = details.begin(wgpu_dev, "decals");
    let mut pass = ctx
        .command_encoder()
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sector0_decal_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &hdr_target.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_copy.view,
                // depth_ops: None marks attachment DEPTH_STENCIL_READ so depth_copy can also be sampled.
                depth_ops: None,
                stencil_ops: None,
            }),
            timestamp_writes: gpu_time.as_ref().map(|sample| sample.writes()),
            occlusion_query_set: None,
            multiview_mask: None,
        });
    pass.set_bind_group(0, &bg, &[]);
    pass.set_vertex_buffer(0, pipe.cube_vb.slice(..));
    pass.set_index_buffer(pipe.cube_ib.slice(..), wgpu::IndexFormat::Uint16);
    if outside_count > 0 {
        pass.set_pipeline(&pipe.pipeline);
        pass.draw_indexed(0..pipe.index_count, 0, 0..outside_count);
    }
    if inside_count > 0 {
        pass.set_pipeline(&pipe.inside_pipeline);
        pass.draw_indexed(
            0..pipe.index_count,
            0,
            outside_count..(outside_count + inside_count),
        );
    }
    drop(pass);
    if let Some(sample) = gpu_time {
        sample.finish(ctx.command_encoder());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decal_pruning_removes_floating_decals_over_craters() {
        let mut store = Sector0DecalStore::default();
        store.push_scorch([2.5, -60.0, 4.5], 2.0);
        store.push_scorch([10.5, -60.0, 4.5], 2.0);
        assert_eq!(store.decals.len(), 2);

        // Simulate crater blasting away block (2, -61, 4) while (10, -61, 4) stays solid.
        store.prune_unsupported(|b| b.x != 2);
        assert_eq!(store.decals.len(), 1);
        assert_eq!(store.decals[0].pos_world[0], 10.5);
    }

    #[test]
    fn test_decal_push_rejects_non_finite_fields() {
        let mut store = Sector0DecalStore::default();
        store.push(DecalEntry {
            pos_world: [0.0, 0.0, 0.0],
            yaw_rad: f32::NAN,
            normal: [0.0, 1.0, 0.0],
            half_extents: [1.0, 0.5, 1.0],
            kind: DecalKind::ScorchCrater,
            color: [0.1, 0.1, 0.1],
            alpha: 0.8,
            seed: 0.5,
            support_block: None,
            support_state: None,
        });
        store.push(DecalEntry {
            pos_world: [0.0, 0.0, 0.0],
            yaw_rad: 0.0,
            normal: [0.0, 1.0, 0.0],
            half_extents: [1.0, 0.5, 1.0],
            kind: DecalKind::ScorchCrater,
            color: [f32::INFINITY, 0.1, 0.1],
            alpha: 0.8,
            seed: 0.5,
            support_block: None,
            support_state: None,
        });
        assert!(store.decals.is_empty());
    }

    #[test]
    fn support_state_prunes_toggled_door_decals_and_keeps_unchanged_blocks() {
        let mut store = Sector0DecalStore::default();
        let door_block = IVec3::new(4, 64, 2);
        let wall_block = IVec3::new(5, 64, 2);
        let ground_block = IVec3::new(6, 63, 2);

        store.push(DecalEntry {
            pos_world: [4.5, 64.5, 2.05],
            yaw_rad: 0.0,
            normal: [0.0, 0.0, 1.0],
            half_extents: [0.12, 0.08, 0.12],
            kind: DecalKind::BulletHole,
            color: [0.12, 0.08, 0.05],
            alpha: 0.9,
            seed: 1.0,
            support_block: Some(door_block),
            support_state: Some(120),
        });
        store.push(DecalEntry {
            pos_world: [5.5, 64.5, 2.05],
            yaw_rad: 0.0,
            normal: [0.0, 0.0, 1.0],
            half_extents: [0.12, 0.08, 0.12],
            kind: DecalKind::BulletHole,
            color: [0.08, 0.08, 0.08],
            alpha: 0.9,
            seed: 2.0,
            support_block: Some(wall_block),
            support_state: Some(77),
        });
        store.push(DecalEntry {
            pos_world: [6.5, 64.0, 2.5],
            yaw_rad: 0.0,
            normal: [0.0, 1.0, 0.0],
            half_extents: [0.4, 0.15, 0.4],
            kind: DecalKind::BloodDecal,
            color: [0.22, 0.01, 0.01],
            alpha: 0.85,
            seed: 3.0,
            support_block: Some(ground_block),
            support_state: None,
        });

        // Door state toggles (120 -> 121): door decal is pruned while wall (77) and ground (None) remain.
        store.prune_unsupported_states(|b| {
            if b == door_block {
                Some(121)
            } else if b == wall_block {
                Some(77)
            } else if b == ground_block {
                Some(999)
            } else {
                None
            }
        });
        assert_eq!(store.decals.len(), 2);
        assert!(store.decals.iter().all(|d| d.support_block != Some(door_block)));
        assert!(store.decals.iter().any(|d| d.support_block == Some(wall_block)));
        assert!(store.decals.iter().any(|d| d.support_block == Some(ground_block)));

        // Wall block breaks to air (None): wall decal is pruned while ground decal remains.
        store.prune_unsupported_states(|b| (b == ground_block).then_some(999));
        assert_eq!(store.decals.len(), 1);
        assert_eq!(store.decals[0].support_block, Some(ground_block));
    }

    #[test]
    fn bloody_track_mark_kind_encodes_and_pushes_cleanly() {
        assert_eq!(DecalKind::BloodyTrackMark as u32, 6);
        let mut store = Sector0DecalStore::default();
        let ground = IVec3::new(12, 63, -4);
        store.push(DecalEntry {
            pos_world: [12.5, 64.02, -3.5],
            yaw_rad: 0.75,
            normal: [0.0, 1.0, 0.0],
            half_extents: [0.34, 0.18, 0.30],
            kind: DecalKind::BloodyTrackMark,
            color: [0.24, 0.008, 0.011],
            alpha: 0.92,
            seed: 4.25,
            support_block: Some(ground),
            support_state: None,
        });
        assert_eq!(store.decals.len(), 1);
        assert_eq!(store.decals[0].kind, DecalKind::BloodyTrackMark);
        assert_eq!(store.decals[0].support_block, Some(ground));
        assert_eq!(store.decals[0].support_state, None);

        store.prune_unsupported_states(|b| (b != ground).then_some(1));
        assert!(store.decals.is_empty());
    }

    #[test]
    fn published_contacts_replace_predictions_keep_other_marks_and_fade_from_server_time() {
        let mut store = Sector0DecalStore::default();
        store.push_scorch([2., 3., 1.], 1.);
        store.push_snow_footprint([0., 0., 0.], 0., false, IVec3::ZERO, false);
        let sample = sector0_protocol::Footprint {
            id: 9,
            pos: [-0.1, 2.5, 4.1],
            yaw: 0.33,
            ground_y: 2,
            right: true,
            partial: true,
            born: u32::MAX - 1499,
        };
        for _ in 0..2 {
            store.hydrate(0, &[sample]);
            assert_eq!(store.decals.len(), 2);
            let d = store
                .decals
                .iter()
                .find(|d| d.kind == DecalKind::SnowFootprint)
                .unwrap();
            assert_eq!(d.support_block, Some(IVec3::new(-1, 2, 4)));
            assert_eq!(d.pos_world, sample.pos);
            assert!(d.is_right_foot());
            assert!(d.alpha > 0. && d.alpha < 0.4);
            let opacity = d.alpha;
            // Rendering more frames or looking into a blizzard must not
            // independently age or delete an authoritative contact.
            store.tick_footprints(0.1, 1.);
            assert_eq!(
                store
                    .decals
                    .iter()
                    .find(|f| f.kind == DecalKind::SnowFootprint)
                    .map(|f| f.alpha),
                Some(opacity)
            );
        }
        store.hydrate(0, &[]);
        assert_eq!(store.decals.len(), 1);
        assert!(store.footprint_ages.is_empty());
    }

    #[test]
    fn snow_footprints_alternate_feet_fade_faster_in_snow_prune_and_cap_without_evicting_scorch() {
        let mut store = Sector0DecalStore::default();
        store.push_scorch([50.5, -60.0, 50.5], 2.0);
        let mut walker = FootprintWalker::default();

        // Walk 6.2m along +Z on snow at y=-60.0 -> alternating left/right prints aligned with +Z.
        for i in 0..=62 {
            let z = i as f64 * 0.1;
            walker.advance(
                glam::DVec3::new(10.5, -60.0, z),
                0.0,
                0.05,
                |_| {
                    Some(SnowFootSurface {
                        surface_y: -60.0,
                        support_block: IVec3::new(10, -61, z.floor() as i32),
                        partial_step: false,
                    })
                },
                &mut store,
            );
        }
        let prints: Vec<&DecalEntry> = store
            .decals
            .iter()
            .filter(|d| d.kind == DecalKind::SnowFootprint)
            .collect();
        // Six actual heel strikes (0.53, 1.59, …, 5.83). Each
        // footprint is centred where that boot subsequently rests.
        assert_eq!(prints.len(), 6);
        for (i, foot) in prints.iter().enumerate() {
            assert!((foot.pos_world[2] - 1.06 * (i + 1) as f64).abs() < 0.001);
        }
        // Alternating right_foot and opposite X offsets around x=10.5.
        assert_ne!(prints[0].is_right_foot(), prints[1].is_right_foot());
        assert!(
            (prints[0].pos_world[0] - 10.5) * (prints[1].pos_world[0] - 10.5) < 0.0,
            "left/right foot x offsets must sit on opposite sides of center"
        );

        // Micro-jitter in place must never emit overlapping tank-tread footprints.
        let before_jitter = store.decals.len();
        for i in 0..80 {
            let jz = 6.2 + if i % 2 == 0 { 0.04 } else { -0.04 };
            walker.advance(
                glam::DVec3::new(10.5, -60.0, jz),
                0.0,
                0.05,
                |_| {
                    Some(SnowFootSurface {
                        surface_y: -60.0,
                        support_block: IVec3::new(10, -61, 6),
                        partial_step: false,
                    })
                },
                &mut store,
            );
        }
        assert_eq!(
            store.decals.len(),
            before_jitter,
            "jitter must not spam footprints"
        );

        // Teleport > 3m must not stamp phantom trail.
        let before_tp = store.decals.len();
        walker.advance(
            glam::DVec3::new(25.5, -60.0, 25.0),
            0.0,
            0.05,
            |_| {
                Some(SnowFootSurface {
                    surface_y: -60.0,
                    support_block: IVec3::new(25, -61, 25),
                    partial_step: false,
                })
            },
            &mut store,
        );
        assert_eq!(store.decals.len(), before_tp);

        // Snowfall accelerates footprint aging > 3x compared to clear weather.
        let mut clear_store = Sector0DecalStore::default();
        let mut snow_store = Sector0DecalStore::default();
        clear_store.push_snow_footprint(
            [0.5, -60.0, 0.5],
            0.0,
            false,
            IVec3::new(0, -61, 0),
            false,
        );
        snow_store.push_snow_footprint([0.5, -60.0, 0.5], 0.0, false, IVec3::new(0, -61, 0), false);
        clear_store.tick_footprints(12.0, 0.0);
        snow_store.tick_footprints(12.0, 1.0);
        assert_eq!(clear_store.decals.len(), 1);
        assert!(
            snow_store.decals.is_empty(),
            "footprint should expire faster under snowfall"
        );

        // Breaking support block immediately removes the footprint.
        clear_store.prune_unsupported(|b| b != IVec3::new(0, -61, 0));
        assert!(clear_store.decals.is_empty());

        // Capping footprints at MAX_FOOTPRINTS never evicts combat scorch decals.
        for i in 0..(MAX_FOOTPRINTS + 80) {
            store.push_snow_footprint(
                [i as f64 * 0.5, -60.0, 0.5],
                0.0,
                i % 2 == 0,
                IVec3::new(i as i32, -61, 0),
                false,
            );
        }
        let fp_count = store
            .decals
            .iter()
            .filter(|d| d.kind == DecalKind::SnowFootprint)
            .count();
        assert_eq!(fp_count, MAX_FOOTPRINTS);
        assert!(
            store
                .decals
                .iter()
                .any(|d| d.kind == DecalKind::ScorchCrater),
            "scorch crater must not be evicted by footprint cap"
        );
    }

    #[test]
    fn track_marks_enforce_480_fifo_cap_fade_over_30s_and_never_evict_combat_decals() {
        let mut store = Sector0DecalStore::default();
        store.push_scorch([100.5, 64.0, 100.5], 2.5);
        store.push(DecalEntry {
            pos_world: [102.5, 64.5, 100.0],
            yaw_rad: 0.0,
            normal: [0.0, 0.0, 1.0],
            half_extents: [0.10, 0.10, 0.10],
            kind: DecalKind::BulletHole,
            color: [0.05, 0.05, 0.05],
            alpha: 0.90,
            seed: 0.25,
            support_block: Some(IVec3::new(102, 64, 99)),
            support_state: None,
        });
        store.push(DecalEntry {
            pos_world: [5.0, 64.02, 5.0],
            yaw_rad: 0.0,
            normal: [0.0, 1.0, 0.0],
            half_extents: [0.34, 0.22, 0.30],
            kind: DecalKind::BloodyTrackMark,
            color: [0.24, 0.008, 0.011],
            alpha: 0.92,
            seed: 1.5,
            support_block: Some(IVec3::new(5, 63, 5)),
            support_state: None,
        });

        assert!(store.has_bloody_track_near([5.2, 64.02, 5.2], 0.45));
        assert!(!store.has_bloody_track_near([6.0, 64.02, 5.0], 0.45));

        // Push 540 TrackMarks (exceeding 480 FIFO cap by 60).
        for i in 0..(MAX_TRACK_MARKS + 60) {
            store.push(DecalEntry {
                pos_world: [i as f64, 64.02, 0.0],
                yaw_rad: 0.0,
                normal: [0.0, 1.0, 0.0],
                half_extents: [0.34, 0.22, 0.32],
                kind: DecalKind::TrackMark,
                color: [0.06, 0.05, 0.035],
                alpha: 0.64,
                seed: 0.0,
                support_block: Some(IVec3::new(i as i32, 63, 0)),
                support_state: None,
            });
        }
        let tracks: Vec<&DecalEntry> = store
            .decals
            .iter()
            .filter(|d| d.kind == DecalKind::TrackMark)
            .collect();
        assert_eq!(tracks.len(), MAX_TRACK_MARKS);
        assert_eq!(tracks[0].pos_world[0], 60.0, "oldest 60 track marks must evict FIFO");
        assert_eq!(tracks[MAX_TRACK_MARKS - 1].pos_world[0], (MAX_TRACK_MARKS + 59) as f64);
        assert!(store.decals.iter().any(|d| d.kind == DecalKind::ScorchCrater));
        assert!(store.decals.iter().any(|d| d.kind == DecalKind::BulletHole));
        assert!(store.decals.iter().any(|d| d.kind == DecalKind::BloodyTrackMark));

        // Smooth fade-out at midpoint (15 s) and full expiry at >= 30 s.
        store.tick_track_marks(15.0);
        let mid_alpha = store
            .decals
            .iter()
            .find(|d| d.kind == DecalKind::TrackMark)
            .map(|d| d.alpha)
            .unwrap();
        assert!(mid_alpha > 0.05 && mid_alpha < 0.63, "mid_alpha={mid_alpha}");

        store.tick_track_marks(15.1);
        assert!(
            store.decals.iter().all(|d| d.kind != DecalKind::TrackMark),
            "all track marks must expire after 30 s"
        );
        assert_eq!(
            store.decals.len(),
            3,
            "scorch, bullet hole, and bloody track must survive track expiry"
        );
    }

    #[test]
    fn replace_vehicle_hit_decals_updates_dynamic_armor_hits_without_disturbing_static_or_track_marks()
    {
        let mut store = Sector0DecalStore::default();
        store.push_scorch([10.5, 64.0, 12.5], 2.0);
        store.push_track_mark(DecalEntry {
            pos_world: [5.0, 64.02, 5.0],
            yaw_rad: 0.4,
            normal: [0.0, 1.0, 0.0],
            half_extents: [0.34, 0.22, 0.32],
            kind: DecalKind::TrackMark,
            color: [0.06, 0.05, 0.035],
            alpha: 0.70,
            seed: 0.0,
            support_block: Some(IVec3::new(5, 63, 5)),
            support_state: None,
        });
        let rev_before = store.revision;
        let static_before = store.decals.len();

        // Replacing with empty when already empty is a no-op (no unnecessary GPU re-upload).
        store.replace_vehicle_hit_decals(Vec::new());
        assert_eq!(store.revision, rev_before);

        // Frame 1: attach two dynamic armor hits on a moving tank + one invalid NaN entry (dropped).
        let make_hit = |x: f64, seed: f32| DecalEntry {
            pos_world: [x, 65.8, -4.0],
            yaw_rad: 0.2,
            normal: [0.0, 0.0, 1.0],
            half_extents: [0.16, 0.16, 0.16],
            kind: DecalKind::ArmorHitDecal,
            color: [0.05, 0.04, 0.03],
            alpha: 0.92,
            seed,
            support_block: None,
            support_state: None,
        };
        let mut bad_hit = make_hit(20.0, 9.0);
        bad_hit.pos_world[0] = f64::NAN;
        store.replace_vehicle_hit_decals(vec![make_hit(18.0, 1.0), bad_hit, make_hit(18.5, 2.0)]);
        assert_eq!(store.vehicle_hit_decals.len(), 2);
        assert_eq!(store.decals.len(), static_before);
        assert_ne!(store.revision, rev_before);

        // Frame 2: tank moved; dynamic hits update in-place while static scorch & TrackMark stay untouched.
        let rev_frame1 = store.revision;
        store.replace_vehicle_hit_decals(vec![make_hit(19.2, 1.0)]);
        assert_eq!(store.vehicle_hit_decals.len(), 1);
        assert!((store.vehicle_hit_decals[0].pos_world[0] - 19.2).abs() < 1e-6);
        assert_ne!(store.revision, rev_frame1);
        assert_eq!(store.decals.len(), static_before);
        assert!(store.decals.iter().any(|d| d.kind == DecalKind::ScorchCrater));
        assert!(store.decals.iter().any(|d| d.kind == DecalKind::TrackMark));

        // Terrain pruning / track aging never disturbs dynamic vehicle hit decals.
        store.tick_track_marks(5.0);
        assert_eq!(store.vehicle_hit_decals.len(), 1);

        // Clearing dynamic hits bumps revision and leaves static decals intact.
        let rev_frame2 = store.revision;
        store.replace_vehicle_hit_decals(Vec::new());
        assert!(store.vehicle_hit_decals.is_empty());
        assert_ne!(store.revision, rev_frame2);
        assert_eq!(store.decals.len(), static_before);
    }

    #[test]
    fn g4_weather_and_decal_shaders_validate_with_naga() {
        use wgpu::naga::{
            front::wgsl,
            valid::{Capabilities, ValidationFlags, Validator},
        };
        let hdr_src = crate::render::hdr_lighting::shader_source();
        for (name, src) in [
            ("decal.wgsl", include_str!("../shaders/decal.wgsl")),
            (
                "vfx_particle.wgsl",
                include_str!("../shaders/vfx_particle.wgsl"),
            ),
            ("hdr_lighting.wgsl", hdr_src.as_str()),
        ] {
            let module = wgsl::parse_str(src)
                .unwrap_or_else(|e| panic!("{name}:\n{}", e.emit_to_string(src)));
            Validator::new(ValidationFlags::all(), Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{name}:\n{}", e.emit_to_string(src)));
        }
    }

    #[test]
    fn decal_column_index_prunes_only_dirty_columns_without_scanning_unrelated_decals() {
        let mut store = Sector0DecalStore::default();
        // Push decals in three distinct chunks: (0, 0), (3, -2), and (10, 5).
        store.push_scorch([4.5, 64.0, 4.5], 1.5); // col (0, 0), support (4, 63, 4)
        store.push_scorch([50.5, 64.0, -20.5], 2.0); // col (3, -2), support (50, 63, -21)
        store.push_scorch([162.5, 64.0, 82.5], 1.0); // col (10, 5), support (162, 63, 82)
        assert_eq!(store.decals.len(), 3);
        assert_eq!(store.cached_matrices.len(), 3);

        // Touching an unrelated chunk (99, 99) must not invoke support_state_at at all.
        let queried = std::cell::RefCell::new(Vec::<IVec3>::new());
        let unrelated = HashSet::from([ColumnPos::new(99, 99)]);
        store.prune_unsupported_states_in_columns(&unrelated, |b| {
            queried.borrow_mut().push(b);
            None
        });
        assert!(queried.borrow().is_empty(), "unrelated chunk must query 0 decals");
        assert_eq!(store.decals.len(), 3);

        // Blasting column (3, -2) must query ONLY the decal in (3, -2) and keep cached_matrices aligned.
        let dirty = HashSet::from([ColumnPos::new(3, -2)]);
        store.prune_unsupported_states_in_columns(&dirty, |b| {
            queried.borrow_mut().push(b);
            None
        });
        assert_eq!(*queried.borrow(), vec![IVec3::new(50, 63, -21)]);
        assert_eq!(store.decals.len(), 2);
        assert_eq!(store.cached_matrices.len(), 2);
        assert_eq!(store.decals[0].pos_world[0], 4.5);
        assert_eq!(store.decals[1].pos_world[0], 162.5);
    }

    #[test]
    fn cached_decal_inverse_matches_mat4_inverse_and_frustum_culls_behind_camera() {
        let entry = DecalEntry {
            pos_world: [104.25, 65.5, -38.75],
            yaw_rad: 1.13,
            normal: Vec3::new(0.25, 0.92, -0.30).normalize().to_array(),
            half_extents: [1.8, 0.45, 1.2],
            kind: DecalKind::ScorchCrater,
            color: [0.05, 0.04, 0.04],
            alpha: 0.85,
            seed: 2.5,
            support_block: Some(IVec3::new(104, 65, -39)),
            support_state: None,
        };
        let mut cached = CachedDecalMatrix::from_entry(&entry);
        for cam_sec in [IVec3::ZERO, IVec3::new(6, 4, -3), IVec3::new(-4, 0, 8)] {
            let (rel, model, inv_model) = cached.resolve_for_section(entry.pos_world, cam_sec);
            let scale = Vec3::new(
                entry.half_extents[0] * 2.0,
                entry.half_extents[1] * 2.0,
                entry.half_extents[2] * 2.0,
            );
            let n = Vec3::from_array(entry.normal).normalize();
            let align = Quat::from_rotation_arc(Vec3::Y, n);
            let expected_model = Mat4::from_scale_rotation_translation(
                scale,
                align * Quat::from_rotation_y(entry.yaw_rad),
                rel,
            );
            let expected_inv = expected_model.inverse();
            let max_model_err = model
                .to_cols_array()
                .iter()
                .zip(expected_model.to_cols_array().iter())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0_f32, f32::max);
            let max_inv_err = inv_model
                .to_cols_array()
                .iter()
                .zip(expected_inv.to_cols_array().iter())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0_f32, f32::max);
            assert!(max_model_err < 1e-4, "model err {max_model_err} at {cam_sec:?}");
            assert!(max_inv_err < 1e-4, "inv err {max_inv_err} at {cam_sec:?}");
        }

        // Reverse-Z infinite perspective camera at origin looking along -Z.
        let proj = Mat4::perspective_infinite_reverse_rh(std::f32::consts::FRAC_PI_2, 16.0 / 9.0, 0.1);
        let view = Mat4::look_to_rh(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
        let clip_from_rel = proj * view;

        // Decal ahead of camera passes; decal behind camera or far off to the side is rejected.
        assert!(decal_in_frustum(&clip_from_rel, Vec3::new(0.0, 0.0, -20.0), 2.0));
        assert!(!decal_in_frustum(&clip_from_rel, Vec3::new(0.0, 0.0, 15.0), 2.0));
        assert!(!decal_in_frustum(&clip_from_rel, Vec3::new(60.0, 0.0, -10.0), 2.0));

        // Camera-overlap classifier picks back-face fallback only when camera is inside/near box.
        let mut ground = DecalEntry {
            pos_world: [0.0, 0.0, -10.0],
            yaw_rad: 0.0,
            normal: [0.0, 1.0, 0.0],
            half_extents: [2.0, 0.65, 2.0],
            kind: DecalKind::ScorchCrater,
            color: [0.02, 0.02, 0.02],
            alpha: 0.85,
            seed: 0.0,
            support_block: None,
            support_state: None,
        };
        let mut gmat = CachedDecalMatrix::from_entry(&ground);
        let (_, _, inv_far) = gmat.resolve_for_section(ground.pos_world, IVec3::ZERO);
        assert!(!camera_overlaps_decal_box(&inv_far, ground.half_extents, Vec3::ZERO));
        ground.pos_world = [0.0, -0.2, 0.0];
        let mut gmat_near = CachedDecalMatrix::from_entry(&ground);
        let (_, _, inv_near) = gmat_near.resolve_for_section(ground.pos_world, IVec3::ZERO);
        assert!(camera_overlaps_decal_box(&inv_near, ground.half_extents, Vec3::ZERO));
    }
}

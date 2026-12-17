//! Honest NPC perception: thread-safe 3D Amanatides-Woo DDA with foliage/smoke/night/weather
//! attenuation, `AiAcousticBus` with wall occlusion & suppressor range, bullet-whiz suppression,
//! and multi-faction `BeliefMap` (up to 6 tracked threats with LKP drift).

use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::Resource;
use mcrs_minecraft_engine_world::session::PlayerSession;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::{BlockPos, BlockStateId};

use crate::destruct_plugin::is_foliage_block;
use crate::net_bridge::environment::EnvironmentClock;
use crate::vehicle_plugin::{McrsWorldVoxelQuery, SmokeClouds};
use crate::weather_plugin::WeatherMode;

use super::profile::{NpcBrainProfile, PerceptionProfile};

pub const MAX_OPTICAL_RAYS_PER_TICK: u32 = 320;
pub const MAX_BELIEFS_PER_NPC: usize = 6;
pub const MAX_BULLET_SEGMENTS_PER_TICK: usize = 128;
pub const MAX_DDA_STEPS: usize = 256;
pub const GLASS_BREAK_BASE_RANGE_M: f32 = 22.0;
pub const GLASS_BREAK_BASE_CONFIDENCE: f32 = 0.72;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThreatTargetId {
    Player(Entity),
    Npc(Entity),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AiSoundKind {
    Gunshot { suppressed: bool, is_rifle: bool },
    Reload,
    DoorToggle,
    Explosion { radius_m: f32 },
    GrenadeBounce,
    Footstep { sprinting: bool },
    GlassBreak,
}

#[derive(Debug, Clone, Copy)]
pub struct AiSoundEvent {
    pub pos: glam::DVec3,
    pub kind: AiSoundKind,
    pub source_team_id: Option<u8>,
    pub source_entity: Option<Entity>,
    pub base_range_m: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct BulletWhizSegment {
    pub start: glam::DVec3,
    pub end: glam::DVec3,
    pub shooter_team_id: u8,
    pub shooter_entity: Option<Entity>,
}

#[derive(Resource, Debug, Default)]
pub struct AiAcousticBus {
    pub sounds: Vec<AiSoundEvent>,
    pub bullets: Vec<BulletWhizSegment>,
}

impl AiAcousticBus {
    pub fn push_sound(&mut self, event: AiSoundEvent) {
        if event.pos.is_finite()
            && event.base_range_m.is_finite()
            && event.base_range_m > 0.0
            && self.sounds.len() < 256
        {
            self.sounds.push(event);
        }
    }

    pub fn push_bullet_segment(&mut self, seg: BulletWhizSegment) {
        if seg.start.is_finite()
            && seg.end.is_finite()
            && self.bullets.len() < MAX_BULLET_SEGMENTS_PER_TICK
        {
            self.bullets.push(seg);
        }
    }

    pub fn clear(&mut self) {
        self.sounds.clear();
        self.bullets.clear();
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ThreatBelief {
    pub id: ThreatTargetId,
    pub team_id: u8,
    pub last_pos: glam::DVec3,
    pub velocity_est: glam::Vec3,
    pub age_s: f32,
    pub confidence: f32,
    pub direct_los: bool,
    pub last_visual_age_s: f32,
    pub crouching: bool,
    pub speed_mps: f32,
    pub target_session: Option<PlayerSession>,
}

#[derive(Debug, Clone, Default)]
pub struct BeliefMap {
    pub entries: Vec<ThreatBelief>,
}

fn clamp_vec3_len(v: glam::Vec3, max_len: f32) -> glam::Vec3 {
    if !v.is_finite() || !max_len.is_finite() || max_len <= 0.0 {
        return glam::Vec3::ZERO;
    }
    let len = v.length();
    if len > max_len && len > 1e-6 {
        v * (max_len / len)
    } else {
        v
    }
}

impl BeliefMap {
    pub fn upsert(&mut self, mut belief: ThreatBelief) {
        if !belief.last_pos.is_finite() {
            return;
        }
        belief.age_s = if belief.age_s.is_finite() {
            belief.age_s.max(0.0)
        } else {
            0.0
        };
        belief.confidence = if belief.confidence.is_finite() {
            belief.confidence.clamp(0.0, 1.0)
        } else {
            0.0
        };
        belief.last_visual_age_s = if belief.last_visual_age_s.is_finite() {
            belief.last_visual_age_s.max(0.0)
        } else {
            f32::INFINITY
        };
        belief.velocity_est = clamp_vec3_len(belief.velocity_est, 12.0);

        if let Some(existing) = self.entries.iter_mut().find(|e| e.id == belief.id) {
            if !belief.last_visual_age_s.is_finite() && existing.last_visual_age_s.is_finite() {
                belief.last_visual_age_s = existing.last_visual_age_s;
            }
            // Estimate target velocity from consecutive observations when the caller did not supply one.
            if belief.velocity_est.length_squared() <= 1e-6 {
                let dt_obs = existing.age_s - belief.age_s;
                if (0.04..=4.0).contains(&dt_obs) {
                    let delta = belief.last_pos - existing.last_pos;
                    if delta.is_finite() {
                        let raw_vel = clamp_vec3_len((delta / f64::from(dt_obs)).as_vec3(), 12.0);
                        belief.velocity_est = if existing.velocity_est.length_squared() > 1e-6 {
                            existing.velocity_est.lerp(raw_vel, 0.55)
                        } else {
                            raw_vel
                        };
                    }
                } else if dt_obs < 0.04 {
                    belief.velocity_est = existing.velocity_est;
                }
            }
            *existing = belief;
            return;
        }
        if self.entries.len() < MAX_BELIEFS_PER_NPC {
            self.entries.push(belief);
            return;
        }
        if let Some((idx, lowest_conf)) = self
            .entries
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| a.confidence.total_cmp(&b.confidence))
            .map(|(i, e)| (i, e.confidence))
            && belief.confidence >= lowest_conf
        {
            self.entries[idx] = belief;
        }
    }

    pub fn age_and_prune(&mut self, dt: f32, max_memory_s: f32) {
        let safe_dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
        let safe_mem = if max_memory_s.is_finite() {
            max_memory_s.max(1.0)
        } else {
            16.0
        };
        for entry in &mut self.entries {
            entry.age_s = (entry.age_s + safe_dt).min(99.0);
            if entry.last_visual_age_s.is_finite() {
                entry.last_visual_age_s = (entry.last_visual_age_s + safe_dt).min(99.0);
            }
            entry.direct_los = false;
            entry.confidence = (entry.confidence - safe_dt / safe_mem).max(0.0);
        }
        self.entries
            .retain(|e| e.age_s <= safe_mem && e.confidence > 0.01);
    }

    #[must_use]
    pub fn primary(&self) -> Option<&ThreatBelief> {
        self.entries.iter().max_by(|a, b| {
            let sa = a.confidence + if a.direct_los { 0.5 } else { 0.0 };
            let sb = b.confidence + if b.direct_los { 0.5 } else { 0.0 };
            sa.total_cmp(&sb)
        })
    }

    /// Extrapolates last known position along `velocity_est` capped at `2.2 s` of drift.
    #[must_use]
    pub fn predicted_lkp(&self, id: ThreatTargetId) -> Option<glam::DVec3> {
        let entry = self.entries.iter().find(|e| e.id == id)?;
        let lead_s = f64::from(entry.age_s.clamp(0.0, 2.2));
        let vel = if entry.velocity_est.is_finite() {
            entry.velocity_est.as_dvec3()
        } else {
            glam::DVec3::ZERO
        };
        Some(entry.last_pos + vel * lead_s)
    }

    /// Incorporates squad radio/callout intel without clobbering fresher direct sightings.
    pub fn merge_ally_intel(
        &mut self,
        threat_pos: glam::DVec3,
        threat_team: u8,
        shared_age_s: f32,
        synthetic_id: ThreatTargetId,
    ) {
        if !threat_pos.is_finite() || !shared_age_s.is_finite() {
            return;
        }
        let age_s = shared_age_s.max(0.0);
        let confidence = (0.72 - age_s * 0.08).clamp(0.20, 0.72);
        if let Some(existing) = self.entries.iter().find(|e| e.id == synthetic_id)
            && (existing.direct_los || existing.age_s < age_s)
        {
            return;
        }
        // Avoid duplicating a threat on the same team already tracked nearby with fresher info.
        let duplicate_nearby = self.entries.iter().any(|e| {
            e.id != synthetic_id
                && e.team_id == threat_team
                && (e.last_pos - threat_pos).length_squared() <= 16.0
                && (e.direct_los || e.age_s <= age_s)
        });
        if duplicate_nearby {
            return;
        }
        self.upsert(ThreatBelief {
            id: synthetic_id,
            team_id: threat_team,
            last_pos: threat_pos,
            velocity_est: glam::Vec3::ZERO,
            age_s,
            confidence,
            direct_los: false,
            last_visual_age_s: f32::INFINITY,
            crouching: false,
            speed_mps: 0.0,
            target_session: None,
        });
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[derive(Debug, Clone, Default)]
pub struct NpcPerceptionState {
    pub beliefs: BeliefMap,
    pub suppression_01: f32,
    pub last_suppression_dir: glam::Vec3,
    pub last_ray_check_tick: u32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct DdaRayResult {
    pub clear: bool,
    pub foliage_blocks: u8,
    pub occluding_voxels: u8,
}

/// Pure read-only `Sync` perception snapshot usable concurrently across Phase 1 worker threads.
#[derive(Clone, Copy, Default)]
pub struct VisionContext<'a> {
    pub voxel_query: Option<&'a McrsWorldVoxelQuery<'a>>,
    pub(crate) env_clock: Option<&'a EnvironmentClock>,
    pub smoke_clouds: Option<&'a SmokeClouds>,
    pub night_darkness_01: f32,
    pub weather_mode: WeatherMode,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct TargetVisualSample {
    pub pos: glam::DVec3,
    pub crouching: bool,
    pub muzzle_flash_active: bool,
    pub flashlight_active: bool,
    pub speed_mps: f32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct VisualEvalResult {
    pub visible: bool,
    pub direct_los: bool,
    pub acquisition_speed_mult: f32,
    pub smoke_tau: f32,
    pub foliage_blocks: u8,
}

/// Ray vs axis-aligned box intersection over `[t_enter, t_exit]` with zero-axis safety (no inf/NaN).
#[inline]
fn ray_intersects_aabb_interval(
    origin: glam::DVec3,
    dir: glam::DVec3,
    min_b: glam::DVec3,
    max_b: glam::DVec3,
    t_enter: f64,
    t_exit: f64,
) -> bool {
    let mut t0 = t_enter;
    let mut t1 = t_exit;
    let eps = 1e-12;
    for axis in 0..3 {
        let d = dir[axis];
        let o = origin[axis];
        if d.abs() < eps {
            // Apply strict grazing margin only on sub-voxel faces (e.g. slab y=0.5) so rays along
            // integer voxel seams (x=5.0, z=3.0) never slip through cracks between adjacent blocks.
            let lo_sub = (min_b[axis] - min_b[axis].round()).abs() > 1e-4;
            let hi_sub = (max_b[axis] - max_b[axis].round()).abs() > 1e-4;
            let outside_lo = if lo_sub { o <= min_b[axis] + 1e-5 } else { o < min_b[axis] };
            let outside_hi = if hi_sub { o >= max_b[axis] - 1e-5 } else { o >= max_b[axis] };
            if outside_lo || outside_hi {
                return false;
            }
            continue;
        }
        let inv = 1.0 / d;
        let mut ta = (min_b[axis] - o) * inv;
        let mut tb = (max_b[axis] - o) * inv;
        if ta > tb {
            std::mem::swap(&mut ta, &mut tb);
        }
        if ta > t0 {
            t0 = ta;
        }
        if tb < t1 {
            t1 = tb;
        }
        if t0 > t1 {
            return false;
        }
    }
    t0 <= t1 && t1 > t_enter + 1e-7 && t0 < t_exit - 1e-7
}

#[inline]
fn dda_axis_setup(o: f64, comp: f64, v: i32, sentinel: f64) -> (i32, f64, f64) {
    if comp.abs() < 1e-12 {
        (0, sentinel, sentinel)
    } else if comp > 0.0 {
        let next_boundary = f64::from(v) + 1.0;
        (1, (next_boundary - o) / comp, 1.0 / comp)
    } else {
        let next_boundary = f64::from(v);
        (-1, (next_boundary - o) / comp, -1.0 / comp)
    }
}

/// Allocation-free, read-only 3D Amanatides-Woo DDA core shared by optical LOS and acoustic wall counting.
fn traverse_voxel_dda(
    q: &McrsWorldVoxelQuery<'_>,
    from: glam::DVec3,
    to: glam::DVec3,
    stop_on_first_solid: bool,
    max_occluding: u8,
) -> DdaRayResult {
    if !from.is_finite() || !to.is_finite() {
        return DdaRayResult::default();
    }
    let delta = to - from;
    let dist = delta.length();
    if !dist.is_finite() {
        return DdaRayResult::default();
    }
    if dist <= 1e-4 {
        return DdaRayResult {
            clear: true,
            foliage_blocks: 0,
            occluding_voxels: 0,
        };
    }
    let dir = delta / dist;
    let sentinel = dist + 1.0;

    let mut vx = from.x.floor() as i32;
    let mut vy = from.y.floor() as i32;
    let mut vz = from.z.floor() as i32;

    let (sx, mut t_max_x, t_dx) = dda_axis_setup(from.x, dir.x, vx, sentinel);
    let (sy, mut t_max_y, t_dy) = dda_axis_setup(from.y, dir.y, vy, sentinel);
    let (sz, mut t_max_z, t_dz) = dda_axis_setup(from.z, dir.z, vz, sentinel);

    let mut t_enter = 0.0_f64;
    let mut foliage_blocks = 0_u8;
    let mut occluding_voxels = 0_u8;

    for _ in 0..MAX_DDA_STEPS {
        if t_enter >= dist - 1e-6 {
            break;
        }
        let t_next = t_max_x.min(t_max_y).min(t_max_z);
        let t_exit = t_next.min(dist);

        if t_exit > t_enter + 1e-7 {
            let voxel = [vx, vy, vz];
            let broken = q
                .tick_broken
                .is_some_and(|set| !set.is_empty() && set.contains(&voxel));
            if !broken
                && let Ok(state_id) = q.view.block(BlockPos::new(vx, vy, vz))
                && state_id != BlockStateId::AIR
            {
                let foliage = is_foliage_block(q.blocks, state_id);
                if foliage {
                    foliage_blocks = foliage_blocks.saturating_add(1);
                }
                let optic_transparent = q.blocks.0.owner(state_id).is_some_and(|owner| {
                    let path = owner.identifier.path();
                    path.contains("leaves") || path.contains("glass") || path.contains("bush")
                });
                // Glass is optically transparent (`stop_on_first_solid == true`) but acoustically
                // solid (`stop_on_first_solid == false`) so closed windows muffle sound properly.
                let skip_solid = if stop_on_first_solid {
                    optic_transparent
                } else {
                    foliage
                };
                if !skip_solid {
                    let state = q.blocks.0.state(state_id);
                    let boxes = q.blocks.0.shape(state.collision_shape);
                    if !boxes.is_empty() {
                        let full_cube = boxes.len() == 1
                            && boxes.first().is_some_and(|b| {
                                b.min.x <= 0.001
                                    && b.min.y <= 0.001
                                    && b.min.z <= 0.001
                                    && b.max.x >= 0.999
                                    && b.max.y >= 0.999
                                    && b.max.z >= 0.999
                            });
                        let hits = if full_cube {
                            true
                        } else {
                            let base = glam::DVec3::new(
                                f64::from(vx),
                                f64::from(vy),
                                f64::from(vz),
                            );
                            boxes.iter().any(|b| {
                                let min_b = base
                                    + glam::DVec3::new(
                                        f64::from(b.min.x),
                                        f64::from(b.min.y),
                                        f64::from(b.min.z),
                                    );
                                let max_b = base
                                    + glam::DVec3::new(
                                        f64::from(b.max.x),
                                        f64::from(b.max.y),
                                        f64::from(b.max.z),
                                    );
                                ray_intersects_aabb_interval(
                                    from, dir, min_b, max_b, t_enter, t_exit,
                                )
                            })
                        };
                        if hits {
                            occluding_voxels = occluding_voxels.saturating_add(1);
                            if stop_on_first_solid || occluding_voxels >= max_occluding {
                                return DdaRayResult {
                                    clear: false,
                                    foliage_blocks,
                                    occluding_voxels,
                                };
                            }
                        }
                    }
                }
            }
        }

        if t_next >= dist - 1e-6 {
            t_enter = dist;
            break;
        }
        t_enter = t_next;
        if t_max_x <= t_max_y && t_max_x <= t_max_z {
            vx = vx.saturating_add(sx);
            t_max_x += t_dx;
        } else if t_max_y <= t_max_z {
            vy = vy.saturating_add(sy);
            t_max_y += t_dy;
        } else {
            vz = vz.saturating_add(sz);
            t_max_z += t_dz;
        }
    }

    DdaRayResult {
        clear: occluding_voxels == 0 && t_enter >= dist - 1e-5,
        foliage_blocks,
        occluding_voxels,
    }
}

/// Thread-safe, allocation-free 3D Amanatides-Woo DDA optical ray with foliage counting and
/// sub-voxel AABB precision for slabs, stairs, and open/closed doors.
#[must_use]
pub fn trace_voxel_dda(
    q: &McrsWorldVoxelQuery<'_>,
    from: glam::DVec3,
    to: glam::DVec3,
) -> DdaRayResult {
    traverse_voxel_dda(q, from, to, true, 1)
}

/// Counts distinct solid non-foliage/non-glass voxels intersecting `[from, to]` up to `max_count`
/// (used for `0.72^walls` acoustic occlusion).
#[must_use]
pub fn count_occluding_voxels(
    q: &McrsWorldVoxelQuery<'_>,
    from: glam::DVec3,
    to: glam::DVec3,
    max_count: u8,
) -> u8 {
    if max_count == 0 {
        return 0;
    }
    traverse_voxel_dda(q, from, to, false, max_count)
        .occluding_voxels
        .min(max_count)
}

#[must_use]
pub fn compute_night_darkness_01(day_time_ticks: Option<i64>) -> f32 {
    let Some(raw) = day_time_ticks else {
        return 0.0;
    };
    let tod = raw.rem_euclid(24_000) as f32;
    if (13_000.0..=23_000.0).contains(&tod) {
        1.0
    } else if (12_000.0..13_000.0).contains(&tod) {
        (tod - 12_000.0) / 1_000.0
    } else if tod > 23_000.0 {
        1.0 - (tod - 23_000.0) / 1_000.0
    } else {
        0.0
    }
}

#[must_use]
pub const fn weather_vision_mult(mode: WeatherMode) -> f32 {
    match mode {
        WeatherMode::Clear => 1.0,
        WeatherMode::Rain => 0.78,
        WeatherMode::Thunder => 0.62,
    }
}

#[must_use]
pub const fn weather_hearing_mult(mode: WeatherMode) -> f32 {
    match mode {
        WeatherMode::Clear => 1.0,
        WeatherMode::Rain => 0.72,
        WeatherMode::Thunder => 0.55,
    }
}

/// Honest optical evaluation combining FOV, crouch, night/NVG/flashlight, weather, 3D DDA
/// (chest primary + head fallback), foliage concealment, volumetric smoke, and unmasking signatures.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn evaluate_honest_vision(
    ctx: &VisionContext<'_>,
    npc_pos: glam::DVec3,
    npc_yaw_rad: f32,
    alerted: bool,
    npc_has_nvg: bool,
    npc_flashlight_on: bool,
    profile: &PerceptionProfile,
    target: &TargetVisualSample,
) -> VisualEvalResult {
    if !npc_pos.is_finite() || !target.pos.is_finite() || !npc_yaw_rad.is_finite() {
        return VisualEvalResult::default();
    }
    let delta = target.pos - npc_pos;
    let dist = delta.length();
    if !dist.is_finite() {
        return VisualEvalResult::default();
    }

    let horiz = glam::Vec3::new(delta.x as f32, 0.0, delta.z as f32).normalize_or_zero();
    let fwd = glam::Vec3::new(npc_yaw_rad.sin(), 0.0, npc_yaw_rad.cos());
    let dot = if horiz.length_squared() > 1e-4 {
        horiz.dot(fwd)
    } else {
        1.0
    };
    let min_dot = if alerted {
        profile.fov_alerted_cos
    } else {
        profile.fov_unalerted_cos
    };
    if dot < min_dot {
        return VisualEvalResult::default();
    }

    let unmasked = target.muzzle_flash_active || (target.flashlight_active && dist <= 45.0);
    let crouch_mult = if target.crouching && !unmasked {
        0.65
    } else {
        1.0
    };

    let darkness = if ctx.night_darkness_01.is_finite() {
        ctx.night_darkness_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let night_mult = if unmasked || darkness <= 0.0 {
        1.0_f32
    } else {
        let mut m = if darkness >= 0.999 {
            0.38
        } else {
            1.0 - 0.60 * darkness
        };
        if npc_has_nvg {
            m = m.max(0.80);
        }
        if npc_flashlight_on && dist <= 18.0 && dot >= 0.85 {
            m = m.max(0.85);
        }
        m
    };

    let weather_mult = f64::from(weather_vision_mult(ctx.weather_mode));
    let pre_ray_range =
        profile.vision_range_m.max(0.0) * crouch_mult * f64::from(night_mult) * weather_mult;
    if dist > pre_ray_range {
        return VisualEvalResult::default();
    }

    let eye = npc_pos + glam::DVec3::new(0.0, 1.55, 0.0);
    let chest_pt = target.pos + glam::DVec3::new(0.0, if target.crouching { 0.76 } else { 1.08 }, 0.0);
    let head_pt = target.pos + glam::DVec3::new(0.0, if target.crouching { 1.22 } else { 1.62 }, 0.0);

    let (target_pt, foliage_blocks) = if let Some(q) = ctx.voxel_query {
        let chest_dda = trace_voxel_dda(q, eye, chest_pt);
        if chest_dda.clear {
            (chest_pt, chest_dda.foliage_blocks)
        } else {
            let head_dda = trace_voxel_dda(q, eye, head_pt);
            if head_dda.clear {
                (head_pt, head_dda.foliage_blocks)
            } else {
                return VisualEvalResult {
                    visible: false,
                    direct_los: false,
                    acquisition_speed_mult: 0.0,
                    smoke_tau: 0.0,
                    foliage_blocks: chest_dda.foliage_blocks.min(head_dda.foliage_blocks),
                };
            }
        }
    } else {
        (chest_pt, 0_u8)
    };

    // Foliage concealment: >= 3 blocks hides target unless point-blank (<= 4 m) or unmasked.
    let (foliage_range_mult, acquisition_speed_mult) = if unmasked || foliage_blocks == 0 {
        (1.0_f64, 1.0_f32)
    } else if foliage_blocks >= 3 {
        if dist > 4.0 {
            return VisualEvalResult {
                visible: false,
                direct_los: false,
                acquisition_speed_mult: 0.0,
                smoke_tau: 0.0,
                foliage_blocks,
            };
        }
        (1.0_f64, 0.45_f32)
    } else {
        (0.50_f64, 0.45_f32)
    };

    let smoke_tau = match (ctx.env_clock, ctx.smoke_clouds) {
        (Some(clock), Some(clouds)) if !clouds.0.is_empty() => {
            clock.smoke_optical_depth(clouds, eye, target_pt, false)
        }
        _ => 0.0,
    };
    if smoke_tau >= 0.65 || (smoke_tau >= 0.45 && !unmasked) {
        return VisualEvalResult {
            visible: false,
            direct_los: false,
            acquisition_speed_mult: 0.0,
            smoke_tau,
            foliage_blocks,
        };
    }
    let smoke_range_mult = if smoke_tau >= 0.15 { 0.45_f64 } else { 1.0_f64 };

    let eff_range = pre_ray_range * foliage_range_mult * smoke_range_mult;
    if dist > eff_range {
        return VisualEvalResult {
            visible: false,
            direct_los: false,
            acquisition_speed_mult: 0.0,
            smoke_tau,
            foliage_blocks,
        };
    }

    VisualEvalResult {
        visible: true,
        direct_los: true,
        acquisition_speed_mult,
        smoke_tau,
        foliage_blocks,
    }
}

/// Deterministic spatial hash in `[-1.0, 1.0]` so parallel acoustic/whiz noise needs no mutable RNG.
#[inline]
fn deterministic_signed_noise(a: glam::DVec3, b: glam::DVec3, salt: u64) -> f32 {
    let mut h = salt
        ^ (a.x.to_bits().wrapping_mul(0x9E37_79B9_7F4A_7C15))
        ^ (a.z.to_bits().wrapping_mul(0xBF58_476D_1CE4_E5B9))
        ^ (b.x.to_bits().wrapping_mul(0x94D0_49BB_1331_11EB))
        ^ (b.z.to_bits().wrapping_mul(0xD6E8_FEB8_6659_FD93));
    h ^= h >> 30;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^= h >> 31;
    let unit = ((h >> 40) as f32) / ((1_u32 << 24) as f32);
    unit * 2.0 - 1.0
}

/// Honest acoustic hearing with team filtering, weather/profile scaling, and `0.72^walls` occlusion.
#[must_use]
pub fn evaluate_acoustic_hearing(
    ctx: &VisionContext<'_>,
    npc_pos: glam::DVec3,
    npc_team_id: u8,
    profile: &NpcBrainProfile,
    sound: &AiSoundEvent,
) -> Option<(glam::DVec3, f32)> {
    if !npc_pos.is_finite()
        || !sound.pos.is_finite()
        || !sound.base_range_m.is_finite()
        || sound.base_range_m <= 0.0
    {
        return None;
    }
    let is_explosion = matches!(sound.kind, AiSoundKind::Explosion { .. });
    if !is_explosion && sound.source_team_id == Some(npc_team_id) {
        return None;
    }

    let hearing_mult = if profile.perception.hearing_mult.is_finite() {
        profile.perception.hearing_mult.clamp(0.1, 3.0)
    } else {
        1.0
    };
    let base_eff = sound.base_range_m * weather_hearing_mult(ctx.weather_mode) * hearing_mult;
    let dist = (sound.pos - npc_pos).length() as f32;
    if !dist.is_finite() || dist > base_eff {
        return None;
    }

    let walls = if let Some(q) = ctx.voxel_query {
        let ear = npc_pos + glam::DVec3::new(0.0, 1.50, 0.0);
        let src = sound.pos + glam::DVec3::new(0.0, 0.50, 0.0);
        count_occluding_voxels(q, ear, src, 4)
    } else {
        0
    };
    // Quiet footstep/reload/door sounds are strongly muffled by solid walls (and inaudible
    // through >= 2 solid walls for walking), while gunshots/explosions still carry further.
    let loud = matches!(
        sound.kind,
        AiSoundKind::Gunshot { .. } | AiSoundKind::Explosion { .. }
    );
    if !loud && walls >= 2 && matches!(sound.kind, AiSoundKind::Footstep { sprinting: false }) {
        return None;
    }
    let wall_atten = if loud { 0.68_f32 } else { 0.45_f32 };
    let eff_range = base_eff * wall_atten.powi(i32::from(walls));
    if dist > eff_range || eff_range <= 1e-3 {
        return None;
    }

    let ratio = (1.0 - dist / eff_range).clamp(0.0, 1.0);
    let confidence = match sound.kind {
        AiSoundKind::GlassBreak => GLASS_BREAK_BASE_CONFIDENCE,
        _ => (0.25 + 0.65 * ratio).clamp(0.15, 0.90),
    };

    let jitter_m = if dist <= 3.0 && walls == 0 {
        0.0
    } else {
        (dist * 0.045 + f32::from(walls) * 0.65).clamp(0.0, 4.5)
    };
    let jx = f64::from(deterministic_signed_noise(npc_pos, sound.pos, 0x517C_C1B7_2722_0A95) * jitter_m);
    let jz = f64::from(deterministic_signed_noise(npc_pos, sound.pos, 0x9E37_79B9_7F4A_7C15) * jitter_m);
    let approx_pos = glam::DVec3::new(sound.pos.x + jx, sound.pos.y, sound.pos.z + jz);
    Some((approx_pos, confidence))
}

#[inline]
fn point_to_segment_dist(p: glam::DVec3, a: glam::DVec3, b: glam::DVec3) -> f64 {
    let ab = b - a;
    let len_sq = ab.length_squared();
    if !len_sq.is_finite() || len_sq <= 1e-10 {
        return (p - a).length();
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    let closest = a + ab * t;
    (p - closest).length()
}

/// Evaluates suppression decay and near-miss hostile bullet whiz (`d < 2.6 m` from chest/head),
/// returning updated `suppression_01` and an approximate noisy (`±12°`) azimuth toward the shooter.
#[must_use]
pub fn evaluate_bullet_suppression(
    npc_pos: glam::DVec3,
    npc_team_id: u8,
    profile: &NpcBrainProfile,
    bullets: &[BulletWhizSegment],
    current_suppression: f32,
    dt: f32,
) -> (f32, Option<glam::Vec3>) {
    let (supp, info) = evaluate_bullet_suppression_with_source(
        npc_pos,
        npc_team_id,
        profile,
        bullets,
        current_suppression,
        dt,
    );
    (supp, info.map(|(dir, _)| dir))
}

/// Same as `evaluate_bullet_suppression`, also returning the closest hostile shooter's `team_id`.
#[must_use]
pub(crate) fn evaluate_bullet_suppression_with_source(
    npc_pos: glam::DVec3,
    npc_team_id: u8,
    profile: &NpcBrainProfile,
    bullets: &[BulletWhizSegment],
    current_suppression: f32,
    dt: f32,
) -> (f32, Option<(glam::Vec3, u8)>) {
    let mut supp = if current_suppression.is_finite() {
        current_suppression.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let safe_dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
    let courage = if profile.courage.is_finite() {
        profile.courage.clamp(0.0, 1.0)
    } else {
        0.5
    };

    let decay_rate = 0.28 * (0.75 + 0.5 * courage);
    supp = (supp - decay_rate * safe_dt).max(0.0);

    if !npc_pos.is_finite() || bullets.is_empty() {
        return (supp, None);
    }

    let npc_target_pt = npc_pos + glam::DVec3::new(0.0, 1.35, 0.0);
    let courage_scale = 1.15 - 0.45 * courage;
    let mut best_whiz: Option<(f64, BulletWhizSegment)> = None;

    for &seg in bullets {
        if seg.shooter_team_id == npc_team_id || !seg.start.is_finite() || !seg.end.is_finite() {
            continue;
        }
        let d = point_to_segment_dist(npc_target_pt, seg.start, seg.end);
        if d.is_finite() && d < 2.6 {
            let prox = (1.0 - (d as f32) / 2.6).clamp(0.0, 1.0);
            let raw_add = 0.22 + 0.20 * prox;
            supp = (supp + raw_add * courage_scale).clamp(0.0, 1.0);
            if best_whiz.is_none_or(|(bd, _)| d < bd) {
                best_whiz = Some((d, seg));
            }
        }
    }

    let approx_info = best_whiz.and_then(|(_, seg)| {
        let mut to_start = glam::Vec3::new(
            (seg.start.x - npc_pos.x) as f32,
            0.0,
            (seg.start.z - npc_pos.z) as f32,
        )
        .normalize_or_zero();
        if to_start.length_squared() <= 1e-4 {
            to_start = glam::Vec3::new(
                (seg.start.x - seg.end.x) as f32,
                0.0,
                (seg.start.z - seg.end.z) as f32,
            )
            .normalize_or_zero();
        }
        if to_start.length_squared() <= 1e-4 {
            return None;
        }
        // Apply deterministic ±12 deg azimuth error so whiz audio never acts as exact wallhack.
        let jitter_rad =
            deterministic_signed_noise(npc_pos, seg.start + seg.end, 0xA076_1D64_78BD_642F)
                * 12.0_f32.to_radians();
        let (sin_a, cos_a) = jitter_rad.sin_cos();
        let rotated = glam::Vec3::new(
            to_start.x * cos_a + to_start.z * sin_a,
            0.0,
            -to_start.x * sin_a + to_start.z * cos_a,
        )
        .normalize_or_zero();
        (rotated.length_squared() > 1e-4).then_some((rotated, seg.shooter_team_id))
    });

    (supp, approx_info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intel_plugin::{TEAM_ENEMY, TEAM_FRIENDLY};
    use crate::npc_plugin::profile::NpcProfileRegistry;
    use crate::vehicle_plugin::SmokeCloudEntry;

    fn test_entity(id: u32) -> Entity {
        Entity::from_raw_u32(id).expect("valid test entity id")
    }

    fn make_belief(id: u32, pos: glam::DVec3, confidence: f32, age_s: f32) -> ThreatBelief {
        ThreatBelief {
            id: ThreatTargetId::Player(test_entity(id)),
            team_id: TEAM_FRIENDLY,
            last_pos: pos,
            velocity_est: glam::Vec3::ZERO,
            age_s,
            confidence,
            direct_los: false,
            last_visual_age_s: f32::INFINITY,
            crouching: false,
            speed_mps: 0.0,
            target_session: None,
        }
    }

    #[test]
    fn vision_context_is_sync() {
        fn assert_sync<T: Sync>() {}
        assert_sync::<VisionContext<'_>>();
    }

    #[test]
    fn night_darkness_curve_matches_day_dusk_midnight_dawn() {
        assert_eq!(compute_night_darkness_01(None), 0.0);
        assert!((compute_night_darkness_01(Some(6_000)) - 0.0).abs() < 1e-5);
        assert!((compute_night_darkness_01(Some(12_500)) - 0.5).abs() < 1e-5);
        assert!((compute_night_darkness_01(Some(18_000)) - 1.0).abs() < 1e-5);
        assert!((compute_night_darkness_01(Some(23_500)) - 0.5).abs() < 1e-5);
        assert!((compute_night_darkness_01(Some(24_000 + 6_000)) - 0.0).abs() < 1e-5);
    }

    #[test]
    fn honest_vision_respects_night_nvg_flashlight_weather_and_unmasking() {
        let profile = PerceptionProfile {
            vision_range_m: 50.0,
            ..PerceptionProfile::default()
        };
        let npc_pos = glam::DVec3::ZERO;
        let npc_yaw = 0.0_f32; // facing +Z

        // 1) Full night (0.38x -> 19.0 m): target at 25 m hidden, 16 m visible.
        let night_ctx = VisionContext {
            night_darkness_01: 1.0,
            weather_mode: WeatherMode::Clear,
            ..VisionContext::default()
        };
        let far_target = TargetVisualSample {
            pos: glam::DVec3::new(0.0, 0.0, 25.0),
            ..TargetVisualSample::default()
        };
        let close_target = TargetVisualSample {
            pos: glam::DVec3::new(0.0, 0.0, 16.0),
            ..TargetVisualSample::default()
        };
        assert!(
            !evaluate_honest_vision(
                &night_ctx, npc_pos, npc_yaw, false, false, false, &profile, &far_target
            )
            .visible
        );
        assert!(
            evaluate_honest_vision(
                &night_ctx, npc_pos, npc_yaw, false, false, false, &profile, &close_target
            )
            .visible
        );

        // 2) NVG (0.80x -> 40.0 m): target at 36 m visible, 44 m hidden.
        let nvg_in = TargetVisualSample {
            pos: glam::DVec3::new(0.0, 0.0, 36.0),
            ..TargetVisualSample::default()
        };
        let nvg_out = TargetVisualSample {
            pos: glam::DVec3::new(0.0, 0.0, 44.0),
            ..TargetVisualSample::default()
        };
        assert!(
            evaluate_honest_vision(
                &night_ctx, npc_pos, npc_yaw, false, true, false, &profile, &nvg_in
            )
            .visible
        );
        assert!(
            !evaluate_honest_vision(
                &night_ctx, npc_pos, npc_yaw, false, true, false, &profile, &nvg_out
            )
            .visible
        );

        // 3) Bot flashlight cone (0.85x inside 18 m & dot >= 0.85):
        // Use a shorter-range profile (30 m -> night 11.4 m, flashlight 25.5 m capped by 18 m cone).
        let short_profile = PerceptionProfile {
            vision_range_m: 30.0,
            ..PerceptionProfile::default()
        };
        let cone_in = TargetVisualSample {
            pos: glam::DVec3::new(0.0, 0.0, 16.0),
            ..TargetVisualSample::default()
        };
        let cone_off_axis = TargetVisualSample {
            pos: glam::DVec3::new(12.0, 0.0, 10.0), // dot ~0.64 (inside FOV >= 0.42, outside cone < 0.85)
            ..TargetVisualSample::default()
        };
        let cone_beyond_18m = TargetVisualSample {
            pos: glam::DVec3::new(0.0, 0.0, 19.0),
            ..TargetVisualSample::default()
        };
        assert!(
            !evaluate_honest_vision(
                &night_ctx, npc_pos, npc_yaw, false, false, false, &short_profile, &cone_in
            )
            .visible
        );
        assert!(
            evaluate_honest_vision(
                &night_ctx, npc_pos, npc_yaw, false, false, true, &short_profile, &cone_in
            )
            .visible
        );
        assert!(
            !evaluate_honest_vision(
                &night_ctx, npc_pos, npc_yaw, false, false, true, &short_profile, &cone_off_axis
            )
            .visible
        );
        assert!(
            !evaluate_honest_vision(
                &night_ctx, npc_pos, npc_yaw, false, false, true, &short_profile, &cone_beyond_18m
            )
            .visible
        );

        // 4) Weather attenuation (Rain 0.78x -> 39 m, Thunder 0.62x -> 31 m).
        let rain_ctx = VisionContext {
            weather_mode: WeatherMode::Rain,
            ..VisionContext::default()
        };
        let thunder_ctx = VisionContext {
            weather_mode: WeatherMode::Thunder,
            ..VisionContext::default()
        };
        let at_35m = TargetVisualSample {
            pos: glam::DVec3::new(0.0, 0.0, 35.0),
            ..TargetVisualSample::default()
        };
        let at_42m = TargetVisualSample {
            pos: glam::DVec3::new(0.0, 0.0, 42.0),
            ..TargetVisualSample::default()
        };
        assert!(
            evaluate_honest_vision(
                &rain_ctx, npc_pos, npc_yaw, false, false, false, &profile, &at_35m
            )
            .visible
        );
        assert!(
            !evaluate_honest_vision(
                &rain_ctx, npc_pos, npc_yaw, false, false, false, &profile, &at_42m
            )
            .visible
        );
        assert!(
            !evaluate_honest_vision(
                &thunder_ctx, npc_pos, npc_yaw, false, false, false, &profile, &at_35m
            )
            .visible
        );

        // 5) Unmasking at night: muzzle flash & flashlight (<= 45 m) pierce night darkness;
        // flashlight beyond 45 m does NOT unmask.
        let muzzle_target = TargetVisualSample {
            pos: glam::DVec3::new(0.0, 0.0, 38.0),
            muzzle_flash_active: true,
            ..TargetVisualSample::default()
        };
        let flash_target_in = TargetVisualSample {
            pos: glam::DVec3::new(0.0, 0.0, 38.0),
            flashlight_active: true,
            ..TargetVisualSample::default()
        };
        let flash_target_far = TargetVisualSample {
            pos: glam::DVec3::new(0.0, 0.0, 48.0),
            flashlight_active: true,
            ..TargetVisualSample::default()
        };
        assert!(
            evaluate_honest_vision(
                &night_ctx, npc_pos, npc_yaw, false, false, false, &profile, &muzzle_target
            )
            .visible
        );
        assert!(
            evaluate_honest_vision(
                &night_ctx, npc_pos, npc_yaw, false, false, false, &profile, &flash_target_in
            )
            .visible
        );
        assert!(
            !evaluate_honest_vision(
                &night_ctx, npc_pos, npc_yaw, false, false, false, &profile, &flash_target_far
            )
            .visible
        );

        // 6) Dense smoke blocks even unmasked targets once tau >= 0.65.
        let env_clock = EnvironmentClock::default();
        let clouds = SmokeClouds(vec![SmokeCloudEntry {
            cloud_id: 1,
            vehicle_id: 0,
            center: glam::DVec3::new(0.0, 1.2, 12.0),
            velocity: glam::Vec3::ZERO,
            radius_m: 6.5,
            remaining_s: 15.0,
            blocks_thermal: true,
        }]);
        let smoke_ctx = VisionContext {
            env_clock: Some(&env_clock),
            smoke_clouds: Some(&clouds),
            ..VisionContext::default()
        };
        let behind_smoke = TargetVisualSample {
            pos: glam::DVec3::new(0.0, 0.0, 24.0),
            muzzle_flash_active: true,
            ..TargetVisualSample::default()
        };
        let smoke_res = evaluate_honest_vision(
            &smoke_ctx,
            npc_pos,
            npc_yaw,
            false,
            false,
            false,
            &profile,
            &behind_smoke,
        );
        assert!(smoke_res.smoke_tau >= 0.65);
        assert!(!smoke_res.visible);
    }

    #[test]
    fn bullet_suppression_reacts_to_close_hostile_ignores_friendly_and_far_and_decays() {
        let reg = NpcProfileRegistry::default();
        let army = reg.get_or_default("army");
        let npc_pos = glam::DVec3::new(0.0, 0.0, 0.0);

        // Close hostile bullet passing 0.8 m beside chest/head (y = 1.35).
        let close_hostile = BulletWhizSegment {
            start: glam::DVec3::new(0.8, 1.35, 30.0),
            end: glam::DVec3::new(0.8, 1.35, -10.0),
            shooter_team_id: TEAM_FRIENDLY,
            shooter_entity: Some(test_entity(1)),
        };
        let (supp, dir) = evaluate_bullet_suppression(
            npc_pos,
            TEAM_ENEMY,
            army,
            &[close_hostile],
            0.0,
            0.05,
        );
        assert!(supp >= 0.20, "expected close hostile whiz to raise suppression, got {supp}");
        let approx_dir = dir.expect("expected approximate direction toward shooter");
        // Shooter started toward +Z; noisy azimuth (±12 deg) must remain roughly +Z (dot > 0.95).
        assert!(approx_dir.dot(glam::Vec3::Z) > 0.95);

        // Friendly bullet right next to head must be ignored.
        let close_friendly = BulletWhizSegment {
            shooter_team_id: TEAM_ENEMY,
            ..close_hostile
        };
        let (supp_f, dir_f) = evaluate_bullet_suppression(
            npc_pos,
            TEAM_ENEMY,
            army,
            &[close_friendly],
            0.0,
            0.05,
        );
        assert_eq!(supp_f, 0.0);
        assert!(dir_f.is_none());

        // Far hostile bullet (> 4 m) must be ignored.
        let far_hostile = BulletWhizSegment {
            start: glam::DVec3::new(6.0, 1.35, 30.0),
            end: glam::DVec3::new(6.0, 1.35, -10.0),
            shooter_team_id: TEAM_FRIENDLY,
            shooter_entity: Some(test_entity(2)),
        };
        let (supp_far, dir_far) = evaluate_bullet_suppression(
            npc_pos,
            TEAM_ENEMY,
            army,
            &[far_hostile],
            0.0,
            0.05,
        );
        assert_eq!(supp_far, 0.0);
        assert!(dir_far.is_none());

        // Decay smoothly over time with no bullets.
        let (decayed, _) =
            evaluate_bullet_suppression(npc_pos, TEAM_ENEMY, army, &[], supp, 1.0);
        assert!(decayed < supp);
        let (zeroed, _) =
            evaluate_bullet_suppression(npc_pos, TEAM_ENEMY, army, &[], supp, 10.0);
        assert_eq!(zeroed, 0.0);
    }

    #[test]
    fn belief_map_caps_evicts_ages_and_predicts_lkp_velocity_drift() {
        let mut map = BeliefMap::default();
        // Insert 6 entries with distinct confidences; id=4 has lowest confidence (0.15).
        let confs = [0.90_f32, 0.80, 0.70, 0.15, 0.60, 0.50];
        for (i, &c) in confs.iter().enumerate() {
            let id = (i + 1) as u32;
            map.upsert(make_belief(id, glam::DVec3::new(f64::from(id) * 5.0, 0.0, 0.0), c, 0.0));
        }
        assert_eq!(map.entries.len(), MAX_BELIEFS_PER_NPC);

        // 7th high-confidence entry evicts lowest-confidence entry (id=4).
        map.upsert(make_belief(7, glam::DVec3::new(40.0, 0.0, 0.0), 0.85, 0.0));
        assert_eq!(map.entries.len(), MAX_BELIEFS_PER_NPC);
        assert!(!map.entries.iter().any(|e| e.id == ThreatTargetId::Player(test_entity(4))));
        assert!(map.entries.iter().any(|e| e.id == ThreatTargetId::Player(test_entity(7))));

        // Velocity estimation on upsert + LKP prediction clamped at 2.2 s.
        let tracked = ThreatTargetId::Player(test_entity(1));
        map.age_and_prune(0.5, 16.0);
        // Moved +2.0 m in +X over 0.5 s => +4.0 m/s velocity estimate.
        map.upsert(make_belief(1, glam::DVec3::new(7.0, 0.0, 0.0), 0.95, 0.0));
        map.age_and_prune(1.0, 16.0);
        let pred_1s = map.predicted_lkp(tracked).expect("predicted LKP at 1s");
        assert!((pred_1s.x - 11.0).abs() < 0.05, "expected ~11.0, got {}", pred_1s.x);

        // Age to 4.0 s -> drift must clamp at 2.2 s (7.0 + 4.0 * 2.2 = 15.8).
        map.age_and_prune(3.0, 16.0);
        let pred_clamped = map.predicted_lkp(tracked).expect("predicted LKP clamped");
        assert!(
            (pred_clamped.x - 15.8).abs() < 0.05,
            "expected clamped ~15.8, got {}",
            pred_clamped.x
        );

        // Ally intel merges cleanly for a new threat without clobbering fresher direct LOS.
        let synth = ThreatTargetId::Npc(test_entity(99));
        map.merge_ally_intel(glam::DVec3::new(100.0, 0.0, 50.0), TEAM_FRIENDLY, 1.0, synth);
        assert!(map.entries.iter().any(|e| e.id == synth));

        // Aging past max_memory_s prunes all entries cleanly.
        map.age_and_prune(20.0, 16.0);
        assert!(map.entries.is_empty());
    }

    #[test]
    fn acoustic_bus_caps_bullet_segments_and_rejects_nan() {
        let mut bus = AiAcousticBus::default();
        bus.push_sound(AiSoundEvent {
            pos: glam::DVec3::new(f64::NAN, 0.0, 0.0),
            kind: AiSoundKind::Reload,
            source_team_id: Some(TEAM_FRIENDLY),
            source_entity: None,
            base_range_m: 12.0,
        });
        assert!(bus.sounds.is_empty());

        bus.push_bullet_segment(BulletWhizSegment {
            start: glam::DVec3::new(f64::NAN, 0.0, 0.0),
            end: glam::DVec3::ZERO,
            shooter_team_id: TEAM_FRIENDLY,
            shooter_entity: None,
        });
        bus.push_bullet_segment(BulletWhizSegment {
            start: glam::DVec3::ZERO,
            end: glam::DVec3::new(0.0, f64::INFINITY, 0.0),
            shooter_team_id: TEAM_FRIENDLY,
            shooter_entity: None,
        });
        assert!(bus.bullets.is_empty());

        for i in 0..(MAX_BULLET_SEGMENTS_PER_TICK + 32) {
            bus.push_bullet_segment(BulletWhizSegment {
                start: glam::DVec3::new(i as f64, 1.0, 0.0),
                end: glam::DVec3::new(i as f64, 1.0, 10.0),
                shooter_team_id: TEAM_FRIENDLY,
                shooter_entity: None,
            });
        }
        assert_eq!(bus.bullets.len(), MAX_BULLET_SEGMENTS_PER_TICK);
    }

    #[test]
    fn subvoxel_aabb_distinguishes_half_slab_and_open_vs_closed_door() {
        // Bottom half-slab in voxel [2, 0, 0]: [2..3, 0..0.5, 0..1].
        let slab_min = glam::DVec3::new(2.0, 0.0, 0.0);
        let slab_max = glam::DVec3::new(3.0, 0.5, 1.0);
        let dir_x = glam::DVec3::X;
        assert!(!ray_intersects_aabb_interval(
            glam::DVec3::new(0.5, 0.8, 0.5),
            dir_x,
            slab_min,
            slab_max,
            1.5,
            2.5,
        ));
        assert!(ray_intersects_aabb_interval(
            glam::DVec3::new(0.5, 0.25, 0.5),
            dir_x,
            slab_min,
            slab_max,
            1.5,
            2.5,
        ));

        // Closed door on west face [2.0..2.1875, 0..1, 0..1] blocks center ray;
        // Open door swung to north jamb [2..3, 0..1, 0..0.1875] allows center ray through.
        assert!(ray_intersects_aabb_interval(
            glam::DVec3::new(0.5, 0.8, 0.5),
            dir_x,
            glam::DVec3::new(2.0, 0.0, 0.0),
            glam::DVec3::new(2.1875, 1.0, 1.0),
            1.5,
            2.5,
        ));
        assert!(!ray_intersects_aabb_interval(
            glam::DVec3::new(0.5, 0.8, 0.5),
            dir_x,
            glam::DVec3::new(2.0, 0.0, 0.0),
            glam::DVec3::new(3.0, 1.0, 0.1875),
            1.5,
            2.5,
        ));
    }

    #[test]
    fn acoustic_hearing_respects_team_explosion_and_weather() {
        let reg = NpcProfileRegistry::default();
        let army = reg.get_or_default("army");
        let npc_pos = glam::DVec3::ZERO;
        let clear_ctx = VisionContext::default();
        let thunder_ctx = VisionContext {
            weather_mode: WeatherMode::Thunder,
            ..VisionContext::default()
        };

        // Friendly gunshot ignored, friendly explosion still heard.
        let friendly_shot = AiSoundEvent {
            pos: glam::DVec3::new(10.0, 0.0, 0.0),
            kind: AiSoundKind::Gunshot {
                suppressed: false,
                is_rifle: true,
            },
            source_team_id: Some(TEAM_ENEMY),
            source_entity: None,
            base_range_m: 75.0,
        };
        assert!(evaluate_acoustic_hearing(&clear_ctx, npc_pos, TEAM_ENEMY, army, &friendly_shot).is_none());

        let friendly_blast = AiSoundEvent {
            kind: AiSoundKind::Explosion { radius_m: 8.0 },
            ..friendly_shot
        };
        assert!(evaluate_acoustic_hearing(&clear_ctx, npc_pos, TEAM_ENEMY, army, &friendly_blast).is_some());

        // Hostile suppressed shot (18 m): heard at 14 m in Clear, masked in Thunder (18 * 0.55 = 9.9 m).
        let supp_shot = AiSoundEvent {
            pos: glam::DVec3::new(14.0, 0.0, 0.0),
            kind: AiSoundKind::Gunshot {
                suppressed: true,
                is_rifle: true,
            },
            source_team_id: Some(TEAM_FRIENDLY),
            source_entity: None,
            base_range_m: 18.0,
        };
        assert!(evaluate_acoustic_hearing(&clear_ctx, npc_pos, TEAM_ENEMY, army, &supp_shot).is_some());
        assert!(evaluate_acoustic_hearing(&thunder_ctx, npc_pos, TEAM_ENEMY, army, &supp_shot).is_none());
    }

    #[test]
    fn grazing_slab_ray_close_wall_hearing_and_visual_age_tracking() {
        use bevy_ecs::prelude::Res;
        use bevy_ecs::system::RunSystemOnce;
        use bevy_ecs::world::World;
        use mcrs_minecraft_block::definition::Blocks;
        use mcrs_minecraft_engine_registries::test_corpus;
        use mcrs_minecraft_engine_world::palette::{ChunkBlocks, SectionStates};
        use mcrs_minecraft_engine_world::world::dimension::{Dimension, DimensionTypeConfig};
        use mcrs_minecraft_engine_world::world::storage::section::SectionIndex;
        use mcrs_minecraft_engine_world::world::storage::view::WorldView;
        use mcrs_voxel::{LocalPos, SectionPos};

        // 1) Horizontal ray grazing the exact top face of a bottom half-slab (y = 0.5) must pass cleanly.
        let slab_min = glam::DVec3::new(2.0, 0.0, 0.0);
        let slab_max = glam::DVec3::new(3.0, 0.5, 1.0);
        assert!(
            !ray_intersects_aabb_interval(
                glam::DVec3::new(0.5, 0.5, 0.5),
                glam::DVec3::X,
                slab_min,
                slab_max,
                1.5,
                2.5,
            ),
            "horizontal ray grazing exact slab top face must not be falsely blocked"
        );
        assert!(
            ray_intersects_aabb_interval(
                glam::DVec3::new(0.5, 0.49, 0.5),
                glam::DVec3::X,
                slab_min,
                slab_max,
                1.5,
                2.5,
            ),
            "ray strictly inside slab height must still be blocked"
        );

        // 2) Close-range (<= 4 m) hearing MUST still count solid walls between bot and sound source.
        let (blocks, _) = test_corpus();
        let stone = blocks.default_state("minecraft:stone").unwrap();
        let mut states = SectionStates::homogeneous(BlockStateId::AIR);
        for z in 0..16 {
            states.set(LocalPos::new(5, 1, z), stone);
            states.set(LocalPos::new(5, 2, z), stone);
        }
        let mut world = World::new();
        let spos = SectionPos::new(0, 0, 0);
        let mut index = SectionIndex::new();
        let section = world.spawn_empty().id();
        index.insert(spos, section);
        index.land(spos, section, ChunkBlocks::new(states), None, false);
        let dim = world
            .spawn((Dimension, index, DimensionTypeConfig::new(0, 16)))
            .id();
        world.insert_resource(blocks.clone());

        let reg = NpcProfileRegistry::default();
        let army = reg.get_or_default("army").clone();
        let npc_pos = glam::DVec3::new(4.2, 1.0, 5.5);
        // Sound 2.6 m away across the solid stone wall at x=5, with tight range 3.0 m:
        // Without wall occlusion (eff=3.0 m) it would be heard; with 1 wall (3.0 * 0.72 = 2.16 m) it is blocked!
        let muffled_step = AiSoundEvent {
            pos: glam::DVec3::new(6.8, 1.0, 5.5),
            kind: AiSoundKind::Footstep { sprinting: false },
            source_team_id: Some(TEAM_FRIENDLY),
            source_entity: Some(test_entity(55)),
            base_range_m: 3.0,
        };
        let (heard_no_world, heard_through_wall) = world
            .run_system_once(move |wv: WorldView, blocks: Res<Blocks>| {
                let view = wv.get(dim).unwrap();
                let q = McrsWorldVoxelQuery {
                    view: &view,
                    blocks: &blocks,
                    tick_broken: None,
                };
                let open_ctx = VisionContext::default();
                let wall_ctx = VisionContext {
                    voxel_query: Some(&q),
                    ..VisionContext::default()
                };
                (
                    evaluate_acoustic_hearing(&open_ctx, npc_pos, TEAM_ENEMY, &army, &muffled_step),
                    evaluate_acoustic_hearing(&wall_ctx, npc_pos, TEAM_ENEMY, &army, &muffled_step),
                )
            })
            .unwrap();
        assert!(heard_no_world.is_some());
        assert!(
            heard_through_wall.is_none(),
            "solid wall within <= 4 m must still attenuate acoustic hearing"
        );

        // 3) ThreatBelief.last_visual_age_s stays INFINITY on ally/sound beliefs, advances when finite.
        let mut map = BeliefMap::default();
        let ally_id = ThreatTargetId::Npc(test_entity(77));
        map.merge_ally_intel(glam::DVec3::new(8.0, 1.0, 5.0), TEAM_FRIENDLY, 0.2, ally_id);
        map.age_and_prune(0.5, 16.0);
        assert!(
            map.entries
                .iter()
                .find(|e| e.id == ally_id)
                .unwrap()
                .last_visual_age_s
                .is_infinite()
        );
        let vis_id = ThreatTargetId::Player(test_entity(88));
        map.upsert(ThreatBelief {
            id: vis_id,
            direct_los: true,
            last_visual_age_s: 0.0,
            ..make_belief(88, glam::DVec3::new(10.0, 1.0, 5.0), 1.0, 0.0)
        });
        map.age_and_prune(0.75, 16.0);
        let vis_age = map
            .entries
            .iter()
            .find(|e| e.id == vis_id)
            .unwrap()
            .last_visual_age_s;
        assert!((vis_age - 0.75).abs() < 1e-4, "expected 0.75, got {vis_age}");
    }

    #[test]
    fn glass_break_sound_heard_within_22m_with_072_confidence() {
        let reg = NpcProfileRegistry::default();
        let army = reg.get_or_default("army");
        let npc_pos = glam::DVec3::ZERO;
        let clear_ctx = VisionContext::default();

        let glass_near = AiSoundEvent {
            pos: glam::DVec3::new(15.0, 1.0, 0.0),
            kind: AiSoundKind::GlassBreak,
            source_team_id: Some(TEAM_FRIENDLY),
            source_entity: Some(test_entity(12)),
            base_range_m: GLASS_BREAK_BASE_RANGE_M,
        };
        let (_, conf_near) = evaluate_acoustic_hearing(&clear_ctx, npc_pos, TEAM_ENEMY, army, &glass_near)
            .expect("GlassBreak within 22 m must be heard");
        assert!((conf_near - 0.72).abs() < 1e-5, "expected 0.72 confidence, got {conf_near}");

        let glass_edge = AiSoundEvent {
            pos: glam::DVec3::new(22.0, 0.0, 0.0),
            ..glass_near
        };
        let (_, conf_edge) = evaluate_acoustic_hearing(&clear_ctx, npc_pos, TEAM_ENEMY, army, &glass_edge)
            .expect("GlassBreak at exact 22 m must be heard");
        assert!((conf_edge - 0.72).abs() < 1e-5);

        let glass_far = AiSoundEvent {
            pos: glam::DVec3::new(23.0, 0.0, 0.0),
            ..glass_near
        };
        assert!(
            evaluate_acoustic_hearing(&clear_ctx, npc_pos, TEAM_ENEMY, army, &glass_far).is_none(),
            "GlassBreak beyond 22 m must not be heard"
        );

        // Same-team glass break is ignored; unattributed (None) glass break is heard as suspicious.
        let friendly_glass = AiSoundEvent {
            source_team_id: Some(TEAM_ENEMY),
            ..glass_near
        };
        assert!(evaluate_acoustic_hearing(&clear_ctx, npc_pos, TEAM_ENEMY, army, &friendly_glass).is_none());
        let unattributed_glass = AiSoundEvent {
            source_team_id: None,
            ..glass_near
        };
        assert!(evaluate_acoustic_hearing(&clear_ctx, npc_pos, TEAM_ENEMY, army, &unattributed_glass).is_some());
    }
}

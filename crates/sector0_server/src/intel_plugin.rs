use std::collections::HashMap;

use bevy_app::{App, Plugin};
use bevy_ecs::prelude::Resource;
use glam::DVec3;
use sector0_protocol::limits::{MAX_LASER_SPOTS, MAX_MAP_BLIPS};
use sector0_protocol::messages::{
    LaserSpotBlip, MapBlip, SpotFeedbackMsg, SpotTargetRequestMsg, TacticalMapSnapshotMsg,
};

use crate::add_dimension_scoped_plugin;

pub const TEAM_NEUTRAL: u8 = 0;
pub const TEAM_FRIENDLY: u8 = 1;
pub const TEAM_ENEMY: u8 = 2;
pub const TEAM_BANDIT: u8 = 3;
pub const TEAM_PMC: u8 = 4;

pub const UNIT_KIND_MBT: u8 = 0;
pub const UNIT_KIND_SPG: u8 = 1;
pub const UNIT_KIND_MLRS: u8 = 2;
pub const UNIT_KIND_INFANTRY: u8 = 3;
pub const UNIT_KIND_RECON_UAV: u8 = 4;
pub const UNIT_KIND_LOITERING_UAV: u8 = 5;
pub const UNIT_KIND_EW_JAMMER: u8 = 6;
pub const SPOT_FLAG_FROM_UAV: u8 = 1 << 0;

pub const SPOT_COOLDOWN_S: f32 = 5.0;
pub const SPOT_MISS_COOLDOWN_S: f32 = 0.4;
pub const SPOT_DURATION_S: f32 = 10.0;
pub const LASER_SPOT_DURATION_S: f32 = 8.0;
pub const SPOT_MAX_RANGE_M: f64 = 900.0;
pub const SPOT_HALF_CONE_RAD: f64 = 3.0_f64.to_radians();
pub const MAP_SNAPSHOT_INTERVAL_S: f32 = 0.25;

// Prevents accumulated 20 Hz f32 step drift from keeping an expired TTL alive by a few microseconds.
const TIMER_EPS_S: f32 = 1e-4;
const SNAPSHOT_EPS_S: f32 = 1e-5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpotCandidate {
    pub id: u32,
    pub team_id: u8,
    pub unit_kind: u8,
    pub pos: DVec3,
    pub yaw_rad: f32,
    pub radius_m: f64,
    pub alive: bool,
    pub occupied: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveSpotEntry {
    pub target_id: u32,
    pub spotted_by_team: u8,
    pub remaining_s: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveLaserSpot {
    pub spotter_id: u32,
    pub team_id: u8,
    pub pos: DVec3,
    pub remaining_s: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SmokeSphere {
    pub center: DVec3,
    pub radius_m: f64,
}

#[derive(Resource, Debug, Default)]
pub struct TacticalIntelState {
    player_cooldowns: HashMap<u64, f32>,
    active_spots: Vec<ActiveSpotEntry>,
    laser_spots: Vec<ActiveLaserSpot>,
    snapshot_timer_s: f32,
    server_tick: u32,
}

impl TacticalIntelState {
    pub fn player_cooldown_s(&self, spotter_key: u64) -> f32 {
        self.player_cooldowns
            .get(&spotter_key)
            .copied()
            .unwrap_or(0.0)
    }

    pub fn active_spots(&self) -> &[ActiveSpotEntry] {
        &self.active_spots
    }

    pub fn laser_spots(&self) -> &[ActiveLaserSpot] {
        &self.laser_spots
    }

    pub fn server_tick(&self) -> u32 {
        self.server_tick
    }

    /// Advances all cooldowns and spot TTLs by `dt_s`, returning `true` on the 4 Hz snapshot cadence.
    pub fn tick(&mut self, dt_s: f32) -> bool {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return false;
        }
        self.server_tick = self.server_tick.wrapping_add(1);

        self.player_cooldowns.retain(|_, remaining| {
            *remaining -= dt_s;
            remaining.is_finite() && *remaining > TIMER_EPS_S
        });
        self.active_spots.retain_mut(|entry| {
            entry.remaining_s -= dt_s;
            entry.remaining_s.is_finite() && entry.remaining_s > TIMER_EPS_S
        });
        self.laser_spots.retain_mut(|spot| {
            spot.remaining_s -= dt_s;
            spot.remaining_s.is_finite() && spot.remaining_s > TIMER_EPS_S
        });

        self.snapshot_timer_s += dt_s;
        if self.snapshot_timer_s + SNAPSHOT_EPS_S >= MAP_SNAPSHOT_INTERVAL_S {
            let rem = (self.snapshot_timer_s - MAP_SNAPSHOT_INTERVAL_S).max(0.0)
                % MAP_SNAPSHOT_INTERVAL_S;
            self.snapshot_timer_s = if rem < SNAPSHOT_EPS_S { 0.0 } else { rem };
            true
        } else {
            false
        }
    }

    /// Inserts or refreshes a recon UAV auto-spotted target entry without modifying player
    /// manual-spot cooldowns. Ignores `TEAM_NEUTRAL` or non-finite inputs.
    pub fn record_recon_auto_spot(
        &mut self,
        spotter_team: u8,
        unit_id: u32,
        pos: DVec3,
        ttl_s: f32,
    ) {
        if spotter_team == TEAM_NEUTRAL || !pos.is_finite() || !ttl_s.is_finite() || ttl_s <= 0.0 {
            return;
        }
        let clamped_ttl = ttl_s.clamp(0.0, SPOT_DURATION_S);
        if let Some(existing) = self
            .active_spots
            .iter_mut()
            .find(|e| e.target_id == unit_id && e.spotted_by_team == spotter_team)
        {
            existing.remaining_s = existing.remaining_s.max(clamped_ttl);
        } else {
            self.active_spots.push(ActiveSpotEntry {
                target_id: unit_id,
                spotted_by_team: spotter_team,
                remaining_s: clamped_ttl,
            });
        }
    }

    /// Inserts or refreshes an allied LRF laser designation (`8.0 s` TTL), capped at `MAX_LASER_SPOTS` per team.
    pub fn record_laser_spot(&mut self, spotter_id: u32, team_id: u8, pos: DVec3) {
        if !pos.is_finite() {
            return;
        }
        if let Some(existing) = self
            .laser_spots
            .iter_mut()
            .find(|spot| spot.spotter_id == spotter_id && spot.team_id == team_id)
        {
            existing.pos = pos;
            existing.remaining_s = LASER_SPOT_DURATION_S;
            return;
        }
        self.laser_spots
            .retain(|spot| !(spot.spotter_id == spotter_id && spot.team_id == team_id));

        let entry = ActiveLaserSpot {
            spotter_id,
            team_id,
            pos,
            remaining_s: LASER_SPOT_DURATION_S,
        };
        let team_count = self
            .laser_spots
            .iter()
            .filter(|spot| spot.team_id == team_id)
            .count();
        if team_count >= MAX_LASER_SPOTS {
            if let Some(oldest) = self
                .laser_spots
                .iter_mut()
                .filter(|spot| spot.team_id == team_id)
                .min_by(|a, b| a.remaining_s.total_cmp(&b.remaining_s))
            {
                *oldest = entry;
            }
        } else {
            self.laser_spots.push(entry);
        }
    }

    /// Returns the closest live allied laser spot within horizontal XZ capture radius (used by Krasnopol).
    pub fn nearest_laser_spot(
        &self,
        team_id: u8,
        ref_pos: DVec3,
        max_horiz_radius_m: f64,
    ) -> Option<DVec3> {
        if team_id == TEAM_NEUTRAL
            || !ref_pos.is_finite()
            || !max_horiz_radius_m.is_finite()
            || max_horiz_radius_m < 0.0
        {
            return None;
        }
        let max_r_sq = max_horiz_radius_m * max_horiz_radius_m;
        self.laser_spots
            .iter()
            .filter(|spot| {
                spot.team_id == team_id
                    && spot.remaining_s.is_finite()
                    && spot.remaining_s > 0.0
                    && spot.pos.is_finite()
            })
            .filter_map(|spot| {
                let dx = spot.pos.x - ref_pos.x;
                let dz = spot.pos.z - ref_pos.z;
                let horiz_sq = dx * dx + dz * dz;
                (horiz_sq.is_finite() && horiz_sq <= max_r_sq).then_some((horiz_sq, spot.pos))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, pos)| pos)
    }

    /// Resolves a manual `SpotTargetRequest` (`0x0A`) with default `SPOT_MAX_RANGE_M` (`900 m`).
    #[allow(clippy::too_many_arguments)]
    pub fn process_spot_request<F>(
        &mut self,
        spotter_key: u64,
        spotter_team: u8,
        spotter_own_unit_id: Option<u32>,
        req: &SpotTargetRequestMsg,
        candidates: &[SpotCandidate],
        smoke_clouds: &[SmokeSphere],
        voxel_occluded: F,
    ) -> SpotFeedbackMsg
    where
        F: FnMut(DVec3, DVec3) -> bool,
    {
        self.process_spot_request_with_range(
            spotter_key,
            spotter_team,
            spotter_own_unit_id,
            req,
            candidates,
            smoke_clouds,
            SPOT_MAX_RANGE_M,
            voxel_occluded,
        )
    }

    /// Resolves a manual `SpotTargetRequest` (`0x0A`) with configurable range (e.g., `1100 m` from UAV gimbal),
    /// 3.0° cone, smoke/voxel LOS checks, full 5.0 s cooldown on hits, and 0.4 s anti-spam guard on misses.
    #[allow(clippy::too_many_arguments)]
    pub fn process_spot_request_with_range<F>(
        &mut self,
        spotter_key: u64,
        spotter_team: u8,
        spotter_own_unit_id: Option<u32>,
        req: &SpotTargetRequestMsg,
        candidates: &[SpotCandidate],
        smoke_clouds: &[SmokeSphere],
        max_range_m: f64,
        mut voxel_occluded: F,
    ) -> SpotFeedbackMsg
    where
        F: FnMut(DVec3, DVec3) -> bool,
    {
        if let Some(&remaining) = self.player_cooldowns.get(&spotter_key)
            && remaining.is_finite()
            && remaining > 0.0
        {
            return SpotFeedbackMsg {
                hit: false,
                cooldown_s: remaining,
                target_id: None,
                target_pos: None,
            };
        }

        // Only arm the full 5.0 s cooldown on a confirmed spot; misses use a tiny 0.4 s anti-spam guard.
        let miss = |cooldowns: &mut HashMap<u64, f32>| {
            cooldowns.insert(spotter_key, SPOT_MISS_COOLDOWN_S);
            SpotFeedbackMsg {
                hit: false,
                cooldown_s: SPOT_MISS_COOLDOWN_S,
                target_id: None,
                target_pos: None,
            }
        };

        if spotter_team == TEAM_NEUTRAL {
            return miss(&mut self.player_cooldowns);
        }
        let eye_pos = DVec3::from_array(req.eye_pos);
        let raw_dir = DVec3::new(
            f64::from(req.look_dir[0]),
            f64::from(req.look_dir[1]),
            f64::from(req.look_dir[2]),
        );
        if !eye_pos.is_finite() || !raw_dir.is_finite() {
            return miss(&mut self.player_cooldowns);
        }
        let dir_len_sq = raw_dir.length_squared();
        if !dir_len_sq.is_finite() || dir_len_sq <= 1e-12 {
            return miss(&mut self.player_cooldowns);
        }
        let look_dir = raw_dir / dir_len_sq.sqrt();

        let mut in_cone: Vec<(f64, &SpotCandidate)> = candidates
            .iter()
            .filter_map(|c| {
                let is_spotter_own = spotter_own_unit_id == Some(c.id);
                let is_crewed_ally = c.team_id == spotter_team && c.occupied;
                if !c.alive
                    || c.team_id == TEAM_NEUTRAL
                    || is_spotter_own
                    || is_crewed_ally
                    || !c.pos.is_finite()
                    || !c.radius_m.is_finite()
                {
                    return None;
                }
                let to_target = c.pos - eye_pos;
                let dist_sq = to_target.length_squared();
                sphere_intersects_spot_cone(
                    to_target,
                    dist_sq,
                    look_dir,
                    c.radius_m.max(0.0),
                    max_range_m,
                )
                .then_some((dist_sq, c))
            })
            .collect();
        in_cone.sort_by(|a, b| a.0.total_cmp(&b.0));

        let Some((_, best)) = in_cone.into_iter().find(|(_, c)| {
            !smoke_blocks_segment(eye_pos, c.pos, smoke_clouds) && !voxel_occluded(eye_pos, c.pos)
        }) else {
            return miss(&mut self.player_cooldowns);
        };

        self.player_cooldowns.insert(spotter_key, SPOT_COOLDOWN_S);
        if let Some(existing) = self
            .active_spots
            .iter_mut()
            .find(|e| e.target_id == best.id && e.spotted_by_team == spotter_team)
        {
            existing.remaining_s = SPOT_DURATION_S;
        } else {
            self.active_spots.push(ActiveSpotEntry {
                target_id: best.id,
                spotted_by_team: spotter_team,
                remaining_s: SPOT_DURATION_S,
            });
        }

        SpotFeedbackMsg {
            hit: true,
            cooldown_s: SPOT_COOLDOWN_S,
            target_id: Some(best.id),
            target_pos: Some(best.pos.to_array()),
        }
    }

    /// Builds a team-filtered `TacticalMapSnapshotMsg` (`0x12`) with the viewer's own vehicle,
    /// alive crewed allies, and live actively-spotted enemies/unoccupied vehicles only.
    pub fn build_tactical_snapshot(
        &self,
        viewer_team: u8,
        viewer_own_unit_id: Option<u32>,
        live_units: &[SpotCandidate],
    ) -> TacticalMapSnapshotMsg {
        let mut blips = Vec::new();
        if viewer_team != TEAM_NEUTRAL {
            for u in live_units {
                if blips.len() >= MAX_MAP_BLIPS {
                    break;
                }
                if !u.alive || !u.pos.is_finite() || u.team_id == TEAM_NEUTRAL {
                    continue;
                }
                let is_own = viewer_own_unit_id == Some(u.id);
                let is_crewed_ally = u.team_id == viewer_team && u.occupied;
                if is_own || is_crewed_ally {
                    blips.push(MapBlip {
                        id: u.id,
                        team: viewer_team,
                        unit_kind: u.unit_kind,
                        pos: u.pos.to_array(),
                        yaw_rad: finite_f32(u.yaw_rad),
                        remaining_s: 0.0,
                    });
                } else if let Some(spot) = self.active_spots.iter().find(|s| {
                    s.target_id == u.id
                        && s.spotted_by_team == viewer_team
                        && s.remaining_s.is_finite()
                        && s.remaining_s > 0.0
                }) {
                    blips.push(MapBlip {
                        id: u.id,
                        team: if u.team_id == viewer_team {
                            TEAM_ENEMY
                        } else {
                            u.team_id
                        },
                        unit_kind: u.unit_kind,
                        pos: u.pos.to_array(),
                        yaw_rad: finite_f32(u.yaw_rad),
                        remaining_s: spot.remaining_s.clamp(0.0, SPOT_DURATION_S),
                    });
                }
            }
        }

        let laser_spots = if viewer_team == TEAM_NEUTRAL {
            Vec::new()
        } else {
            self.laser_spots
                .iter()
                .filter(|l| {
                    l.team_id == viewer_team
                        && l.remaining_s.is_finite()
                        && l.remaining_s > 0.0
                        && l.pos.is_finite()
                })
                .take(MAX_LASER_SPOTS)
                .map(|l| LaserSpotBlip {
                    spotter_id: l.spotter_id,
                    pos: l.pos.to_array(),
                    remaining_s: l.remaining_s.clamp(0.0, LASER_SPOT_DURATION_S),
                })
                .collect()
        };

        TacticalMapSnapshotMsg {
            server_tick: self.server_tick,
            blips,
            laser_spots,
        }
    }
}

#[inline]
fn finite_f32(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

fn sphere_intersects_spot_cone(
    to_target: DVec3,
    dist_sq: f64,
    look_dir: DVec3,
    radius_m: f64,
    max_range_m: f64,
) -> bool {
    if !dist_sq.is_finite() {
        return false;
    }
    let dist = dist_sq.sqrt();
    if dist > max_range_m {
        return false;
    }
    let along = to_target.dot(look_dir);
    if along <= 0.0 {
        return false;
    }
    if dist <= radius_m {
        return true;
    }
    let perp_sq = (dist_sq - along * along).max(0.0);
    let angle = perp_sq.sqrt().atan2(along);
    let angular_radius = (radius_m / dist).clamp(0.0, 1.0).asin();
    angle <= SPOT_HALF_CONE_RAD + angular_radius
}

fn smoke_blocks_segment(start: DVec3, end: DVec3, smoke_clouds: &[SmokeSphere]) -> bool {
    let seg = end - start;
    let seg_len_sq = seg.length_squared();
    smoke_clouds.iter().any(|smoke| {
        if !smoke.center.is_finite() || !smoke.radius_m.is_finite() || smoke.radius_m <= 0.0 {
            return false;
        }
        let closest = if seg_len_sq <= 1e-12 {
            start
        } else {
            let t = ((smoke.center - start).dot(seg) / seg_len_sq).clamp(0.0, 1.0);
            start + seg * t
        };
        closest.distance_squared(smoke.center) <= smoke.radius_m * smoke.radius_m
    })
}

#[derive(Clone, Default)]
pub struct Sector0IntelPlugin;

impl Plugin for Sector0IntelPlugin {
    fn build(&self, app: &mut App) {
        add_dimension_scoped_plugin(app, self.clone(), |sub_app| {
            sub_app.init_resource::<TacticalIntelState>();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sector0_protocol::{ServerMessage, encode_server};

    fn enemy_tank(id: u32, pos: DVec3) -> SpotCandidate {
        SpotCandidate {
            id,
            team_id: TEAM_ENEMY,
            unit_kind: UNIT_KIND_MBT,
            pos,
            yaw_rad: 0.25,
            radius_m: 2.0,
            alive: true,
            occupied: true,
        }
    }

    fn friendly_spg(id: u32, pos: DVec3) -> SpotCandidate {
        SpotCandidate {
            id,
            team_id: TEAM_FRIENDLY,
            unit_kind: UNIT_KIND_SPG,
            pos,
            yaw_rad: -0.5,
            radius_m: 2.2,
            alive: true,
            occupied: true,
        }
    }

    #[test]
    fn spot_miss_uses_short_guard_while_hit_arms_full_5s_cooldown_and_3deg_cone() {
        let mut intel = TacticalIntelState::default();
        let enemy = enemy_tank(200, DVec3::new(40.0, 0.0, -100.0));
        let out_of_range = enemy_tank(201, DVec3::new(0.0, 1.6, -950.0));
        let candidates = [enemy, out_of_range];

        // Aiming straight -Z misses enemy offset 40 m right and ignores target beyond 900 m range.
        // Miss must ONLY apply the tiny 0.4 s anti-spam guard, NOT the full 5.0 s cooldown.
        let miss_req = SpotTargetRequestMsg {
            eye_pos: [0.0, 1.6, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            flags: 0,
        };
        let fb = intel.process_spot_request(
            42,
            TEAM_FRIENDLY,
            None,
            &miss_req,
            &candidates,
            &[],
            |_, _| false,
        );
        assert!(!fb.hit);
        assert!((fb.cooldown_s - SPOT_MISS_COOLDOWN_S).abs() < 1e-4);
        assert_eq!(fb.target_id, None);
        assert_eq!(fb.target_pos, None);

        // Advance 0.2 s (4 ticks): still inside 0.4 s anti-spam guard.
        for _ in 0..4 {
            intel.tick(0.05);
        }
        let on_target_dir = (enemy.pos - DVec3::new(0.0, 1.6, 0.0)).normalize();
        let hit_req = SpotTargetRequestMsg {
            eye_pos: [0.0, 1.6, 0.0],
            look_dir: [
                on_target_dir.x as f32,
                on_target_dir.y as f32,
                on_target_dir.z as f32,
            ],
            flags: 1,
        };
        let spam_fb = intel.process_spot_request(
            42,
            TEAM_FRIENDLY,
            None,
            &hit_req,
            &candidates,
            &[],
            |_, _| false,
        );
        assert!(!spam_fb.hit);
        assert!(
            (spam_fb.cooldown_s - 0.2).abs() < 0.02,
            "expected ~0.2 s remaining on miss guard, got {}",
            spam_fb.cooldown_s
        );
        assert_eq!(spam_fb.target_id, None);
        assert!(intel.active_spots().is_empty());

        // Advance remaining 0.25 s (5 ticks) -> short miss guard expires cleanly!
        for _ in 0..5 {
            intel.tick(0.05);
        }
        assert_eq!(intel.player_cooldown_s(42), 0.0);

        // Valid hit MUST arm the full 5.0 s cooldown.
        let ok_fb = intel.process_spot_request(
            42,
            TEAM_FRIENDLY,
            None,
            &hit_req,
            &candidates,
            &[],
            |_, _| false,
        );
        assert!(ok_fb.hit);
        assert!((ok_fb.cooldown_s - SPOT_COOLDOWN_S).abs() < 1e-4);
        assert_eq!(ok_fb.target_id, Some(200));
        assert_eq!(ok_fb.target_pos, Some(enemy.pos.to_array()));

        // Advance 2.0 s -> still inside 5.0 s post-hit cooldown (~3.0 s remaining).
        for _ in 0..40 {
            intel.tick(0.05);
        }
        let post_hit_spam = intel.process_spot_request(
            42,
            TEAM_FRIENDLY,
            None,
            &hit_req,
            &candidates,
            &[],
            |_, _| false,
        );
        assert!(!post_hit_spam.hit);
        assert!(
            (post_hit_spam.cooldown_s - 3.0).abs() < 0.02,
            "expected ~3.0 s remaining after hit, got {}",
            post_hit_spam.cooldown_s
        );

        // 3.0° widened cone catches an enemy 2.4° off-axis at 300 m (outside old 1.5° cone!).
        let angled_enemy = enemy_tank(202, DVec3::new(12.5, 1.6, -300.0));
        let wide_fb = intel.process_spot_request(
            55,
            TEAM_FRIENDLY,
            None,
            &miss_req,
            &[angled_enemy],
            &[],
            |_, _| false,
        );
        assert!(
            wide_fb.hit && wide_fb.target_id == Some(202),
            "3.0 deg cone must catch target 2.4 deg off-axis at 300 m"
        );

        // Invalid/zero look direction on a fresh spotter uses the short miss anti-spam guard.
        let bad_req = SpotTargetRequestMsg {
            eye_pos: [0.0, 1.6, 0.0],
            look_dir: [0.0, 0.0, 0.0],
            flags: 0,
        };
        let bad_fb = intel.process_spot_request(
            99,
            TEAM_FRIENDLY,
            None,
            &bad_req,
            &candidates,
            &[],
            |_, _| false,
        );
        assert!(!bad_fb.hit);
        assert!((bad_fb.cooldown_s - SPOT_MISS_COOLDOWN_S).abs() < 1e-4);
        assert!(encode_server(&ServerMessage::SpotFeedback(bad_fb)).is_ok());
    }

    #[test]
    fn spot_hit_tracks_enemy_live_for_10s_then_expires_cleanly_without_ghost() {
        let mut intel = TacticalIntelState::default();
        // At 100 m, 1.5° cone half-width is 2.62 m + 2.0 m hull radius -> 4.0 m offset hits via bounding sphere.
        let mut enemy = enemy_tank(301, DVec3::new(4.0, 1.6, -100.0));
        let req = SpotTargetRequestMsg {
            eye_pos: [0.0, 1.6, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            flags: 1,
        };
        let fb =
            intel.process_spot_request(7, TEAM_FRIENDLY, None, &req, &[enemy], &[], |_, _| false);
        assert!(fb.hit);
        assert_eq!(fb.target_id, Some(301));
        assert_eq!(fb.target_pos, Some(enemy.pos.to_array()));

        // Non-finite or non-positive dt is safely ignored.
        assert!(!intel.tick(f32::NAN));
        assert!(!intel.tick(0.0));
        assert!(!intel.tick(-0.05));

        // Advance 4.0 s (80 ticks at 20 Hz -> 16 snapshots at 4 Hz).
        let mut snapshot_ticks = 0u32;
        for _ in 0..80 {
            if intel.tick(0.05) {
                snapshot_ticks += 1;
            }
        }
        assert_eq!(snapshot_ticks, 16);

        // Enemy moves & turns — snapshot must reflect LIVE coordinates & yaw.
        enemy.pos = DVec3::new(35.0, 2.0, -260.0);
        enemy.yaw_rad = 1.15;
        let snap = intel.build_tactical_snapshot(TEAM_FRIENDLY, None, &[enemy]);
        assert_eq!(snap.server_tick, 80);
        assert_eq!(snap.blips.len(), 1);
        assert_eq!(snap.blips[0].id, 301);
        assert_eq!(snap.blips[0].pos, [35.0, 2.0, -260.0]);
        assert!((snap.blips[0].yaw_rad - 1.15).abs() < 1e-5);
        assert!((snap.blips[0].remaining_s - 6.0).abs() < 0.02);

        // Another ally re-spotting refreshes TTL back to 10.0 s without duplicating entry.
        let refresh_dir = (enemy.pos - DVec3::new(0.0, 1.6, 0.0)).normalize();
        let refresh_req = SpotTargetRequestMsg {
            eye_pos: [0.0, 1.6, 0.0],
            look_dir: [
                refresh_dir.x as f32,
                refresh_dir.y as f32,
                refresh_dir.z as f32,
            ],
            flags: 0,
        };
        let refresh_fb = intel.process_spot_request(
            8,
            TEAM_FRIENDLY,
            None,
            &refresh_req,
            &[enemy],
            &[],
            |_, _| false,
        );
        assert!(refresh_fb.hit);
        assert_eq!(intel.active_spots().len(), 1);
        assert!((intel.active_spots()[0].remaining_s - SPOT_DURATION_S).abs() < 1e-4);

        // Advance 9.95 s (199 ticks): still tracked.
        for _ in 0..199 {
            intel.tick(0.05);
        }
        let almost_done = intel.build_tactical_snapshot(TEAM_FRIENDLY, None, &[enemy]);
        assert_eq!(almost_done.blips.len(), 1);
        assert!(almost_done.blips[0].remaining_s > 0.0);

        // One more tick hits 10.0 s exactly: must disappear completely (no ghost!).
        intel.tick(0.05);
        let expired = intel.build_tactical_snapshot(TEAM_FRIENDLY, None, &[enemy]);
        assert!(expired.blips.is_empty());
        assert!(intel.active_spots().is_empty());
    }

    #[test]
    fn smoke_cloud_and_voxel_wall_block_spotting_while_consuming_cooldown() {
        let mut intel = TacticalIntelState::default();
        let enemy = enemy_tank(401, DVec3::new(0.0, 1.6, -150.0));
        let req = SpotTargetRequestMsg {
            eye_pos: [0.0, 1.6, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            flags: 0,
        };

        // 1. Smoke cloud between spotter and enemy blocks spotting with short 0.4 s miss guard.
        let blocking_smoke = [SmokeSphere {
            center: DVec3::new(0.0, 1.6, -80.0),
            radius_m: 10.0,
        }];
        let fb_smoke = intel.process_spot_request(
            11,
            TEAM_FRIENDLY,
            None,
            &req,
            &[enemy],
            &blocking_smoke,
            |_, _| false,
        );
        assert!(!fb_smoke.hit);
        assert!((fb_smoke.cooldown_s - SPOT_MISS_COOLDOWN_S).abs() < 1e-4);
        assert!(intel.active_spots().is_empty());

        for _ in 0..10 {
            intel.tick(0.05);
        }

        // 2. Voxel wall between spotter and enemy blocks spotting with short 0.4 s miss guard.
        let smoke_behind_enemy = [SmokeSphere {
            center: DVec3::new(0.0, 1.6, -200.0),
            radius_m: 10.0,
        }];
        let fb_wall = intel.process_spot_request(
            11,
            TEAM_FRIENDLY,
            None,
            &req,
            &[enemy],
            &smoke_behind_enemy,
            |_, _| true,
        );
        assert!(!fb_wall.hit);
        assert!((fb_wall.cooldown_s - SPOT_MISS_COOLDOWN_S).abs() < 1e-4);
        assert!(intel.active_spots().is_empty());

        for _ in 0..10 {
            intel.tick(0.05);
        }

        // 3. Smoke behind enemy + clear voxel LOS succeeds!
        let fb_clear = intel.process_spot_request(
            11,
            TEAM_FRIENDLY,
            None,
            &req,
            &[enemy],
            &smoke_behind_enemy,
            |_, _| false,
        );
        assert!(fb_clear.hit);
        assert_eq!(fb_clear.target_id, Some(401));

        // 4. Closer enemy hidden behind a wall does not prevent spotting a clear enemy behind it in cone.
        let hidden_near = enemy_tank(402, DVec3::new(0.0, 1.6, -100.0));
        let visible_far = enemy_tank(403, DVec3::new(0.0, 3.0, -250.0));
        let fb_far = intel.process_spot_request(
            12,
            TEAM_FRIENDLY,
            None,
            &req,
            &[visible_far, hidden_near],
            &[],
            |_, target| (target.z - hidden_near.pos.z).abs() < 1.0,
        );
        assert!(fb_far.hit);
        assert_eq!(fb_far.target_id, Some(403));
    }

    #[test]
    fn tactical_snapshot_excludes_unspotted_enemies_and_filters_laser_spots_by_team() {
        let mut intel = TacticalIntelState::default();
        let ally_a = friendly_spg(1, DVec3::new(-10.0, 0.0, 20.0));
        let ally_b = SpotCandidate {
            id: 2,
            team_id: TEAM_FRIENDLY,
            unit_kind: UNIT_KIND_MLRS,
            pos: DVec3::new(15.0, 0.0, 30.0),
            yaw_rad: 0.7,
            radius_m: 2.0,
            alive: true,
            occupied: true,
        };
        let dead_ally = SpotCandidate {
            alive: false,
            ..friendly_spg(3, DVec3::new(5.0, 0.0, 10.0))
        };
        let neutral = SpotCandidate {
            id: 4,
            team_id: TEAM_NEUTRAL,
            unit_kind: UNIT_KIND_INFANTRY,
            pos: DVec3::new(0.0, 0.0, -50.0),
            yaw_rad: 0.0,
            radius_m: 0.5,
            alive: true,
            occupied: true,
        };
        let spotted_enemy = enemy_tank(10, DVec3::new(0.0, 1.6, -220.0));
        let unspotted_enemy = enemy_tank(11, DVec3::new(80.0, 1.6, -300.0));
        let mut dead_spotted_enemy = enemy_tank(12, DVec3::new(0.0, 1.6, -180.0));

        // Spot enemy 12 first, then mark it dead; spot enemy 10 while alive.
        let req = SpotTargetRequestMsg {
            eye_pos: [0.0, 1.6, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            flags: 0,
        };
        let fb12 = intel.process_spot_request(
            1,
            TEAM_FRIENDLY,
            None,
            &req,
            &[dead_spotted_enemy],
            &[],
            |_, _| false,
        );
        assert!(fb12.hit);
        dead_spotted_enemy.alive = false;

        let fb10 = intel.process_spot_request(
            2,
            TEAM_FRIENDLY,
            None,
            &req,
            &[spotted_enemy, unspotted_enemy],
            &[],
            |_, _| false,
        );
        assert!(fb10.hit);
        assert_eq!(fb10.target_id, Some(10));

        // Record allied and enemy laser spots.
        intel.record_laser_spot(100, TEAM_FRIENDLY, DVec3::new(5.0, 1.0, -220.0));
        intel.record_laser_spot(200, TEAM_ENEMY, DVec3::new(-10.0, 1.0, 20.0));

        let live_units = [
            ally_a,
            ally_b,
            dead_ally,
            neutral,
            spotted_enemy,
            unspotted_enemy,
            dead_spotted_enemy,
        ];
        let snap = intel.build_tactical_snapshot(TEAM_FRIENDLY, None, &live_units);

        let blip_ids: Vec<u32> = snap.blips.iter().map(|b| b.id).collect();
        assert_eq!(blip_ids, vec![1, 2, 10]);
        assert_eq!(snap.blips[0].remaining_s, 0.0);
        assert_eq!(snap.blips[1].remaining_s, 0.0);
        assert!((snap.blips[2].remaining_s - SPOT_DURATION_S).abs() < 1e-4);

        assert_eq!(snap.laser_spots.len(), 1);
        assert_eq!(snap.laser_spots[0].spotter_id, 100);
        assert!((snap.laser_spots[0].remaining_s - LASER_SPOT_DURATION_S).abs() < 1e-4);

        // Verify caps & wire encodability when overloaded.
        let many_allies: Vec<SpotCandidate> = (0..(MAX_MAP_BLIPS as u32 + 10))
            .map(|i| friendly_spg(1000 + i, DVec3::new(f64::from(i), 0.0, 0.0)))
            .collect();
        for i in 0..(MAX_LASER_SPOTS as u32 + 6) {
            intel.record_laser_spot(500 + i, TEAM_FRIENDLY, DVec3::new(f64::from(i), 0.0, -50.0));
        }
        let capped = intel.build_tactical_snapshot(TEAM_FRIENDLY, None, &many_allies);
        assert_eq!(capped.blips.len(), MAX_MAP_BLIPS);
        assert_eq!(capped.laser_spots.len(), MAX_LASER_SPOTS);
        assert!(encode_server(&ServerMessage::TacticalMapSnapshot(capped)).is_ok());
    }

    #[test]
    fn unoccupied_non_own_vehicle_hidden_until_spotted_and_appears_as_enemy_blip() {
        let mut intel = TacticalIntelState::default();
        let own_vehicle = SpotCandidate {
            id: 50,
            team_id: TEAM_FRIENDLY,
            unit_kind: UNIT_KIND_SPG,
            pos: DVec3::new(0.0, 1.6, 10.0),
            yaw_rad: 0.0,
            radius_m: 2.2,
            alive: true,
            occupied: true,
        };
        let crewed_ally = SpotCandidate {
            id: 51,
            team_id: TEAM_FRIENDLY,
            unit_kind: UNIT_KIND_MBT,
            pos: DVec3::new(20.0, 1.6, -60.0),
            yaw_rad: 0.0,
            radius_m: 2.2,
            alive: true,
            occupied: true,
        };
        let unoccupied_sandbox = SpotCandidate {
            id: 52,
            team_id: TEAM_FRIENDLY,
            unit_kind: UNIT_KIND_MBT,
            pos: DVec3::new(0.0, 1.6, -120.0),
            yaw_rad: 0.4,
            radius_m: 2.2,
            alive: true,
            occupied: false,
        };
        let live_units = [own_vehicle, crewed_ally, unoccupied_sandbox];

        // Before spotting: own vehicle and crewed ally are visible; unoccupied non-own vehicle is hidden.
        let before =
            intel.build_tactical_snapshot(TEAM_FRIENDLY, Some(own_vehicle.id), &live_units);
        let before_ids: Vec<u32> = before.blips.iter().map(|b| b.id).collect();
        assert_eq!(before_ids, vec![50, 51]);
        assert!(
            before
                .blips
                .iter()
                .all(|b| b.team == TEAM_FRIENDLY && b.remaining_s == 0.0)
        );

        // Own vehicle and crewed ally cannot be spotted as targets.
        let own_req = SpotTargetRequestMsg {
            eye_pos: [0.0, 1.6, 20.0],
            look_dir: [0.0, 0.0, -1.0],
            flags: 0,
        };
        let own_fb = intel.process_spot_request(
            1,
            TEAM_FRIENDLY,
            Some(own_vehicle.id),
            &own_req,
            &[own_vehicle],
            &[],
            |_, _| false,
        );
        assert!(!own_fb.hit);

        let ally_dir = (crewed_ally.pos - DVec3::new(0.0, 1.6, 0.0)).normalize();
        let ally_req = SpotTargetRequestMsg {
            eye_pos: [0.0, 1.6, 0.0],
            look_dir: [ally_dir.x as f32, ally_dir.y as f32, ally_dir.z as f32],
            flags: 0,
        };
        let ally_fb = intel.process_spot_request(
            2,
            TEAM_FRIENDLY,
            Some(own_vehicle.id),
            &ally_req,
            &[crewed_ally],
            &[],
            |_, _| false,
        );
        assert!(!ally_fb.hit);

        // Unoccupied non-own vehicle CAN be spotted and renders as TEAM_ENEMY with countdown timer.
        let spot_req = SpotTargetRequestMsg {
            eye_pos: [0.0, 1.6, 0.0],
            look_dir: [0.0, 0.0, -1.0],
            flags: 0,
        };
        let spot_fb = intel.process_spot_request(
            3,
            TEAM_FRIENDLY,
            Some(own_vehicle.id),
            &spot_req,
            &live_units,
            &[],
            |_, _| false,
        );
        assert!(spot_fb.hit);
        assert_eq!(spot_fb.target_id, Some(52));

        let after = intel.build_tactical_snapshot(TEAM_FRIENDLY, Some(own_vehicle.id), &live_units);
        let spotted_blip = after
            .blips
            .iter()
            .find(|b| b.id == 52)
            .expect("spotted unoccupied vehicle must appear in snapshot");
        assert_eq!(spotted_blip.team, TEAM_ENEMY);
        assert!(spotted_blip.remaining_s > 0.0);
    }

    #[test]
    fn nearest_laser_spot_finds_closest_allied_spot_within_capture_radius() {
        let mut intel = TacticalIntelState::default();
        let ref_pos = DVec3::new(100.0, 0.0, -250.0);
        let far_ally = DVec3::new(100.0, 20.0, -300.0); // horiz dist 50 m
        let near_ally = DVec3::new(115.0, 5.0, -250.0); // horiz dist 15 m
        let enemy_spot = DVec3::new(101.0, 0.0, -250.0); // horiz dist 1 m (wrong team!)
        let out_of_range_ally = DVec3::new(260.0, 0.0, -250.0); // horiz dist 160 m

        intel.record_laser_spot(1, TEAM_FRIENDLY, far_ally);
        intel.record_laser_spot(2, TEAM_FRIENDLY, near_ally);
        intel.record_laser_spot(3, TEAM_ENEMY, enemy_spot);
        intel.record_laser_spot(4, TEAM_FRIENDLY, out_of_range_ally);

        assert_eq!(
            intel.nearest_laser_spot(TEAM_FRIENDLY, ref_pos, 100.0),
            Some(near_ally)
        );
        assert_eq!(intel.nearest_laser_spot(TEAM_FRIENDLY, ref_pos, 10.0), None);
        assert_eq!(
            intel.nearest_laser_spot(TEAM_ENEMY, ref_pos, 10.0),
            Some(enemy_spot)
        );
        assert_eq!(
            intel.nearest_laser_spot(TEAM_FRIENDLY, DVec3::NAN, 100.0),
            None
        );

        // Advance 5.0 s and refresh spot 2 only.
        for _ in 0..100 {
            intel.tick(0.05);
        }
        intel.record_laser_spot(2, TEAM_FRIENDLY, near_ally);

        // Advance 3.0 s (total 8.0 s since spot 1 -> spot 1 expired, spot 2 still has 5.0 s).
        for _ in 0..60 {
            intel.tick(0.05);
        }
        assert_eq!(
            intel.nearest_laser_spot(TEAM_FRIENDLY, ref_pos, 100.0),
            Some(near_ally)
        );

        // Advance remaining 5.0 s -> spot 2 expires cleanly.
        for _ in 0..100 {
            intel.tick(0.05);
        }
        assert_eq!(
            intel.nearest_laser_spot(TEAM_FRIENDLY, ref_pos, 100.0),
            None
        );
    }

    #[test]
    fn record_recon_auto_spot_refreshes_ttl_without_touching_manual_cooldown() {
        let mut intel = TacticalIntelState::default();
        let enemy = enemy_tank(301, DVec3::new(20.0, 1.2, -80.0));
        let neutral_pos = DVec3::new(0.0, 1.2, -50.0);

        // Neutral team, non-finite pos, or non-positive TTL must be ignored cleanly.
        intel.record_recon_auto_spot(TEAM_NEUTRAL, enemy.id, enemy.pos, 6.0);
        intel.record_recon_auto_spot(TEAM_FRIENDLY, enemy.id, DVec3::NAN, 6.0);
        intel.record_recon_auto_spot(TEAM_FRIENDLY, enemy.id, neutral_pos, 0.0);
        intel.record_recon_auto_spot(TEAM_FRIENDLY, enemy.id, neutral_pos, f32::NAN);
        assert!(intel.active_spots().is_empty());

        // Valid recon auto-spot creates entry with ttl=6.0 s and leaves player cooldowns untouched.
        intel.record_recon_auto_spot(TEAM_FRIENDLY, enemy.id, enemy.pos, 6.0);
        assert_eq!(intel.active_spots().len(), 1);
        assert_eq!(intel.active_spots()[0].target_id, enemy.id);
        assert_eq!(intel.active_spots()[0].spotted_by_team, TEAM_FRIENDLY);
        assert!((intel.active_spots()[0].remaining_s - 6.0).abs() < 1e-4);
        assert_eq!(intel.player_cooldown_s(42), 0.0);

        // Snapshot immediately includes the recon-spotted target with countdown.
        let snap = intel.build_tactical_snapshot(TEAM_FRIENDLY, None, &[enemy]);
        let blip = snap
            .blips
            .iter()
            .find(|b| b.id == enemy.id)
            .expect("recon auto-spotted enemy must appear in TacticalMapSnapshot");
        assert_eq!(blip.team, TEAM_ENEMY);
        assert!((blip.remaining_s - 6.0).abs() < 1e-4);

        // Longer existing TTL (e.g. 9.0 s) must NOT be shortened by a 6.0 s recon refresh.
        intel.record_recon_auto_spot(TEAM_FRIENDLY, enemy.id, enemy.pos, 9.0);
        assert!((intel.active_spots()[0].remaining_s - 9.0).abs() < 1e-4);
        intel.record_recon_auto_spot(TEAM_FRIENDLY, enemy.id, enemy.pos, 6.0);
        assert!(
            (intel.active_spots()[0].remaining_s - 9.0).abs() < 1e-4,
            "refresh must keep existing.max(ttl_s)"
        );
    }

    #[test]
    fn record_laser_spot_preserves_other_team_with_same_spotter_id() {
        let mut intel = TacticalIntelState::default();
        let friendly_pos_1 = DVec3::new(100.0, 2.0, -200.0);
        let enemy_pos_1 = DVec3::new(110.0, 2.0, -200.0);
        let friendly_pos_2 = DVec3::new(125.0, 2.0, -210.0);

        // Two teams designating with the same spotter_id (e.g. vehicle #1 vs UAV #1) must coexist.
        intel.record_laser_spot(1, TEAM_FRIENDLY, friendly_pos_1);
        intel.record_laser_spot(1, TEAM_ENEMY, enemy_pos_1);

        assert_eq!(intel.laser_spots().len(), 2);
        assert_eq!(
            intel.nearest_laser_spot(TEAM_FRIENDLY, friendly_pos_1, 50.0),
            Some(friendly_pos_1)
        );
        assert_eq!(
            intel.nearest_laser_spot(TEAM_ENEMY, enemy_pos_1, 50.0),
            Some(enemy_pos_1)
        );

        // Advance 3.0 s, then replace TEAM_FRIENDLY's spotter_id=1 Krasnopol designation.
        for _ in 0..60 {
            intel.tick(0.05);
        }
        intel.record_laser_spot(1, TEAM_FRIENDLY, friendly_pos_2);

        // Same (spotter_id, team_id) replaces & refreshes cleanly; other team's spot stays intact.
        assert_eq!(intel.laser_spots().len(), 2);
        assert_eq!(
            intel.nearest_laser_spot(TEAM_FRIENDLY, friendly_pos_1, 5.0),
            None
        );
        assert_eq!(
            intel.nearest_laser_spot(TEAM_FRIENDLY, friendly_pos_2, 5.0),
            Some(friendly_pos_2)
        );
        assert_eq!(
            intel.nearest_laser_spot(TEAM_ENEMY, enemy_pos_1, 5.0),
            Some(enemy_pos_1)
        );

        let friendly_snap = intel.build_tactical_snapshot(TEAM_FRIENDLY, None, &[]);
        assert_eq!(friendly_snap.laser_spots.len(), 1);
        assert_eq!(friendly_snap.laser_spots[0].spotter_id, 1);
        assert_eq!(friendly_snap.laser_spots[0].pos, friendly_pos_2.to_array());
        assert!((friendly_snap.laser_spots[0].remaining_s - LASER_SPOT_DURATION_S).abs() < 1e-4);

        let enemy_snap = intel.build_tactical_snapshot(TEAM_ENEMY, None, &[]);
        assert_eq!(enemy_snap.laser_spots.len(), 1);
        assert_eq!(enemy_snap.laser_spots[0].spotter_id, 1);
        assert_eq!(enemy_snap.laser_spots[0].pos, enemy_pos_1.to_array());
        assert!((enemy_snap.laser_spots[0].remaining_s - 5.0).abs() < 0.02);
    }
}

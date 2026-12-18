use std::collections::VecDeque;

use bevy::prelude::*;
use glam::{DVec3, Quat, Vec3};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_network::client::ConnectionEnded;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;
use sector0_protocol::ServerMessage;

use crate::audio::PlaySoundRequest;
use crate::infantry::catalog::ClientWeaponCatalog;
use crate::protocol_bridge::{
    ClientActiveGrenade, Sector0ClientWorldState, Sector0ServerEvent, SmokeCarveQueue,
    SmokeCarveRayEvent, SmokeCarveSphereEvent,
};
use crate::render::config::Sector0RenderConfig;
use crate::render::decal_pass::Sector0DecalStore;
use crate::render::light_cluster::{DynamicLightInput, Sector0DynamicLights};
use crate::render::vfx_pass::{ActiveSmokeCloud, Particle, ParticleKind, Sector0VfxPool};
use crate::tactical::uav::UavControlState;
use crate::vehicle::catalog::{VehicleSpecCatalog, find_seat};
use crate::vehicle::control::VehicleControlState;

pub const SPEED_OF_SOUND_MPS: f32 = 343.0;
pub const MAX_SHELL_CASINGS: usize = 256;
pub const MAX_CLIENT_BULLETS: usize = 128;
pub const GRENADE_RADIUS_M: f64 = 0.06;
const MAX_ACOUSTIC_DELAY_S: f32 = 3.0;
const GRENADE_GRAVITY_MPS2: f32 = 9.81;
const GRENADE_FLOOR_SETTLE_VY_MPS: f32 = 0.55;
const GRENADE_ROLL_STOP_SPEED_MPS: f32 = 0.12;
const GRENADE_VISUAL_OFFSET_DECAY_RATE: f32 = 18.0;
const GRENADE_VISUAL_OFFSET_SNAP_EPS: f64 = 1e-4;
const LOCAL_1P_SHELL_PRUNE_S: f64 = 1.0;
const LOCAL_1P_SHELL_SEQ_WINDOW_S: f64 = 0.8;
const LOCAL_1P_SHELL_UNSEQ_WINDOW_S: f64 = 0.12;
const MAX_LOCAL_1P_SHELL_ENTRIES: usize = 32;

/// Emitted once when a tracked bullet or shell passes close to the listener's head.
#[derive(Message, Clone, Copy, Debug)]
pub struct BulletFlybyEvent {
    pub pos: DVec3,
    pub supersonic: bool,
    pub caliber_mm: f32,
    pub closest_dist_m: f32,
}

/// Emitted at the exact moment a delayed blast wave reaches the listener (`dist / 343 m/s`).
#[derive(Message, Clone, Copy, Debug)]
pub struct BlastWaveArrivalEvent {
    pub origin: [f64; 3],
    pub kpa: f32,
    pub concussion: f32,
    pub tnt_eq_kg: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CasingKind {
    Rifle545,
    Rifle556,
    Rifle762,
    Sniper338,
    Pistol9mm,
    Pistol50Ae,
    Shotgun12g,
    Artillery152,
    Tank120Stub,
    Mg127Brass,
}

impl CasingKind {
    #[must_use]
    pub fn from_weapon_kind(weapon_kind: u8) -> Self {
        match weapon_kind {
            1 => Self::Rifle556,
            2 => Self::Sniper338,
            3 => Self::Rifle762,
            4 => Self::Pistol9mm,
            5 => Self::Pistol50Ae,
            6 => Self::Shotgun12g,
            _ => Self::Rifle545,
        }
    }

    #[must_use]
    fn bounce_clip(self, sequence: &mut u32) -> &'static str {
        const CLIPS_545: [&str; 3] = [
            "weapon/casing_545_bounce_1.ogg",
            "weapon/casing_545_bounce_2.ogg",
            "weapon/casing_545_bounce_3.ogg",
        ];
        const CLIPS_556: [&str; 3] = [
            "weapon/casing_556_bounce_1.ogg",
            "weapon/casing_556_bounce_2.ogg",
            "weapon/casing_556_bounce_3.ogg",
        ];
        let bank = match self {
            Self::Rifle545 | Self::Rifle762 => &CLIPS_545,
            Self::Rifle556
            | Self::Sniper338
            | Self::Pistol9mm
            | Self::Pistol50Ae
            | Self::Shotgun12g
            | Self::Mg127Brass => &CLIPS_556,
            Self::Artillery152 | Self::Tank120Stub => return "artillery/casing_152_clang.ogg",
        };
        // Alternating shuffle bags. Keep the sequence across frames and despawns.
        const TAKES: [usize; 12] = [0, 2, 1, 2, 0, 1, 0, 1, 2, 1, 0, 2];
        let idx = TAKES[*sequence as usize % TAKES.len()];
        *sequence = (*sequence + 1) % TAKES.len() as u32;
        bank[idx]
    }

    #[cfg(test)]
    #[must_use]
    fn bounce_sound(self, sequence: &mut u32) -> String {
        self.bounce_clip(sequence).to_owned()
    }

    #[must_use]
    fn pitch_scale(self) -> f32 {
        match self {
            Self::Pistol9mm => 1.09,
            Self::Pistol50Ae => 0.96,
            Self::Rifle556 => 1.02,
            Self::Rifle545 => 0.99,
            Self::Rifle762 => 0.92,
            Self::Sniper338 => 0.85,
            Self::Shotgun12g => 0.82,
            Self::Artillery152 => 0.95,
            Self::Tank120Stub => 1.12,
            Self::Mg127Brass => 0.74,
        }
    }

    #[must_use]
    fn restitution_scale(self) -> f32 {
        match self {
            Self::Artillery152 | Self::Tank120Stub => 0.78,
            Self::Mg127Brass => 0.88,
            _ => 1.0,
        }
    }
}

/// Client-side tracked small-arms bullet used for pixel tracers, ricochet streaks, and flyby audio.
#[derive(Clone, Debug)]
pub struct ClientBullet {
    pub pos: DVec3,
    pub prev_pos: DVec3,
    pub vel: Vec3,
    pub drag_coeff: f32,
    pub tracer_rgb: Option<[f32; 3]>,
    pub tracer_ignition_m: f32,
    pub dist_traveled_m: f32,
    pub supersonic: bool,
    pub caliber_mm: f32,
    pub shooter_entity_id: u32,
    pub ricochet_glow_s: f32,
    pub age_s: f32,
    pub flyby_emitted: bool,
    pub carve_seed: f32,
}

#[derive(Clone, Debug)]
pub struct ShellCasing {
    pub pos: DVec3,
    pub vel: Vec3,
    pub rot: Quat,
    pub ang_vel: Vec3,
    pub kind: CasingKind,
    pub age_s: f32,
    pub bounces: u8,
    pub resting: bool,
}

#[derive(Clone, Debug)]
pub struct DelayedSoundEntry {
    pub relative_path: String,
    pub remaining_s: f32,
}

#[derive(Clone, Debug)]
pub struct PendingBlastWave {
    pub origin: [f64; 3],
    pub dir: [f32; 3],
    pub directivity: f32,
    pub tnt_eq_kg: f32,
    pub max_radius_m: f32,
    pub remaining_s: f32,
    /// `sector0_protocol::messages::BLAST_SOURCE_*` kind (`0 = explosion`, `1 = muzzle`, `2 = backblast`, etc.).
    pub source_kind: u8,
}

#[inline]
pub(crate) fn blast_source_can_detach_uav(source_kind: u8) -> bool {
    !matches!(
        source_kind,
        sector0_protocol::messages::BLAST_SOURCE_CANNON_MUZZLE
            | sector0_protocol::messages::BLAST_SOURCE_BACKBLAST
            | sector0_protocol::messages::BLAST_SOURCE_RATO_LAUNCH
    )
}

#[derive(Clone, Debug)]
pub struct PendingCasing {
    pub shooter_entity_id: u32,
    pub pos: DVec3,
    pub vel: Vec3,
    pub smoke_vel: Vec3,
    pub kind: CasingKind,
    pub suppressed: bool,
    pub fired_at_s: f64,
    pub delay_s: f32,
    pub predicted: bool,
}

/// Read from the same clock as the slide or bolt. An M82 and an AWM share
/// a wire class but only the latter waits for a manual action.
pub(crate) fn extraction_delay(id: Option<&str>, kind: CasingKind) -> f32 {
    if let Some(id) = id {
        if let Some(step) = sector0_protocol::arsenal::cycle_s(id) {
            return step * if id == "s0_rift" { 0.436 } else { 0.455 };
        }
        if sector0_protocol::arsenal::draw_s(id).is_some() {
            return 0.024;
        }
    }
    if kind == CasingKind::Sniper338 { 0.56 } else { 0.0 }
}

#[derive(Resource, Default, Debug)]
pub struct SecondaryPhysicsState {
    casing_sequence: u32,
    casing_rng: u32,
    carve_seed_seq: u32,
    local_1p_shells: VecDeque<(u32, f64)>,
    pub casings: Vec<ShellCasing>,
    pub pending_casings: Vec<PendingCasing>,
    pub bullets: Vec<ClientBullet>,
    pub delayed_sounds: Vec<DelayedSoundEntry>,
    pub delayed_ballistics: Vec<(f32, crate::audio::ballistics::BallisticSound)>,
    pub pending_blasts: Vec<PendingBlastWave>,
    pub concussion_trauma: f32,
    pub concussion_peak: f32,
    pub concussion_remaining_s: f32,
    pub concussion_duration_s: f32,
    /// Brief acoustic grace window so the triggering close-range blast crack plays crisp
    /// and unmuffled before master-bus cotton-ears LPF engages.
    pub audio_concussion_delay_s: f32,
    pub suppression_01: f32,
    pub hit_shock_01: f32,
    pub fuel_fire_vfx_accum_s: f32,
}

impl SecondaryPhysicsState {
    /// Clears all transient casings, bullets, delayed sounds, blast waves, and combat trauma.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    fn next_carve_seed(&mut self) -> f32 {
        self.carve_seed_seq = self.carve_seed_seq.wrapping_add(1);
        hash_carve_seed(self.carve_seed_seq)
    }

    fn next_bullet_carve_seed(&mut self) -> f32 {
        self.carve_seed_seq = self.carve_seed_seq.wrapping_add(1);
        encode_carve_id_seed(self.carve_seed_seq, false)
    }

    fn prune_local_1p_shells(&mut self, now_s: f64) {
        while self
            .local_1p_shells
            .front()
            .is_some_and(|&(_, t)| now_s < t || (now_s - t) > LOCAL_1P_SHELL_PRUNE_S)
        {
            self.local_1p_shells.pop_front();
        }
    }

    /// Records a locally spawned 1P brass shell so the echoing server `WeaponShotBroadcast`
    /// does not spawn a duplicate casing for the same shot.
    pub fn record_local_1p_shell(&mut self, shot_seq: u32, now_s: f64) {
        if !now_s.is_finite() {
            return;
        }
        self.prune_local_1p_shells(now_s);
        if self.local_1p_shells.len() >= MAX_LOCAL_1P_SHELL_ENTRIES {
            self.local_1p_shells.pop_front();
        }
        self.local_1p_shells.push_back((shot_seq, now_s));
    }

    /// Consumes a matching recorded 1P shell entry when a local `WeaponShotBroadcast` arrives.
    /// Sequenced shots match within `0.8 s`; unsequenced (`shot_seq == 0`) shots match within `0.12 s`.
    pub fn consume_local_1p_shell(&mut self, expected_shot_seq: u32, now_s: f64) -> bool {
        if !now_s.is_finite() {
            return false;
        }
        self.prune_local_1p_shells(now_s);
        if expected_shot_seq != 0
            && let Some(idx) = self.local_1p_shells.iter().position(|&(seq, t)| {
                seq == expected_shot_seq && (now_s - t) <= LOCAL_1P_SHELL_SEQ_WINDOW_S
            })
        {
            self.local_1p_shells.remove(idx);
            return true;
        }
        if let Some(idx) = self.local_1p_shells.iter().position(|&(seq, t)| {
            let age = now_s - t;
            if seq != 0 {
                age <= LOCAL_1P_SHELL_SEQ_WINDOW_S
                    && (expected_shot_seq == 0 || expected_shot_seq.wrapping_sub(seq) <= 16)
            } else {
                age <= LOCAL_1P_SHELL_UNSEQ_WINDOW_S
            }
        }) {
            self.local_1p_shells.remove(idx);
            return true;
        }
        false
    }

    fn next_casing_u01(&mut self) -> f32 {
        let mut x = if self.casing_rng == 0 {
            0x9E37_79B9
        } else {
            self.casing_rng
        };
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.casing_rng = x;
        (x as f32) / (u32::MAX as f32)
    }

    fn next_casing_signed(&mut self) -> f32 {
        self.next_casing_u01() * 2.0 - 1.0
    }

    /// Applies acute hit shock / tunnel-vision spike and optional combat concussion (headshot/helmet/near-snap).
    pub fn trigger_combat_shock(&mut self, shock: f32, concussion: f32, concussion_dur_s: f32) {
        if shock.is_finite() && shock > 0.0 {
            self.hit_shock_01 = (self.hit_shock_01 + shock).clamp(0.0, 1.0);
        }
        if concussion.is_finite() && concussion > 0.05 && concussion_dur_s.is_finite() && concussion_dur_s > 0.1 {
            let peak = self.concussion_trauma.max(concussion).min(1.0);
            self.concussion_peak = peak;
            self.concussion_duration_s = self.concussion_duration_s.max(concussion_dur_s);
            self.concussion_remaining_s = self.concussion_remaining_s.max(concussion_dur_s);
            self.concussion_trauma = peak;
        }
    }

    pub fn record_suppression(&mut self, amount: f32, close_concussion: f32) {
        if amount.is_finite() && amount > 0.0 {
            self.suppression_01 = (self.suppression_01 + amount).clamp(0.0, 1.0);
        }
        if close_concussion > 0.05 {
            self.trigger_combat_shock(0.0, close_concussion, 1.35);
        }
    }
    pub fn spawn_bullet(&mut self, mut bullet: ClientBullet) {
        if !bullet.pos.is_finite() || !bullet.vel.is_finite() || bullet.vel.length_squared() < 1.0 {
            return;
        }
        if !bullet.carve_seed.is_finite() || bullet.carve_seed <= 0.0 {
            bullet.carve_seed = self.next_bullet_carve_seed();
        }
        if self.bullets.len() >= MAX_CLIENT_BULLETS {
            self.bullets.swap_remove(0);
        }
        self.bullets.push(bullet);
    }

    fn find_matching_bullet_idx(&self, hit: DVec3) -> Option<usize> {
        if !hit.is_finite() {
            return None;
        }
        if let Some((idx, _)) = self
            .bullets
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                let d2 = point_segment_dist_sq(hit, b.prev_pos, b.pos);
                (d2 <= 8.5 * 8.5).then_some((i, d2))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
        {
            return Some(idx);
        }
        // Fallback for fast same-tick or sub-tick impacts where `hit` lies ahead of `b.pos`
        // along the bullet's velocity ray (up to ~1.3 server ticks = 0.065 s of travel).
        self.bullets
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                let spd = b.vel.length();
                if !spd.is_finite() || spd < 15.0 {
                    return None;
                }
                let forward_end = b.pos + b.vel.as_dvec3() * 0.065;
                let (q, d2) = closest_point_on_segment(hit, b.pos, forward_end);
                let along = (q - b.pos).dot(b.vel.as_dvec3());
                (along >= 0.0 && d2 <= 2.0 * 2.0).then_some((i, d2))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    pub fn terminate_or_penetrate_bullet(
        &mut self,
        hit: DVec3,
        exit: Option<DVec3>,
        material_class: u8,
    ) {
        let Some(idx) = self.find_matching_bullet_idx(hit) else {
            return;
        };
        if let Some(exit_pos) = exit.filter(|p| p.is_finite()) {
            if material_class != sector0_weapons::VoxelMaterialClass::Foliage.wire_tag() {
                let new_seed = self.next_bullet_carve_seed();
                let b = &mut self.bullets[idx];
                b.prev_pos = exit_pos;
                b.pos = exit_pos;
                b.vel *= 0.76;
                b.carve_seed = new_seed;
            }
        } else {
            self.bullets.swap_remove(idx);
        }
    }

    pub fn redirect_bullet_ricochet(&mut self, pos: DVec3, new_vel: Vec3, shooter_fallback: u32) {
        if !pos.is_finite() || !new_vel.is_finite() || new_vel.length_squared() < 4.0 {
            return;
        }
        if let Some((idx, _)) = self
            .bullets
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                let d2 = point_segment_dist_sq(pos, b.prev_pos, b.pos);
                (d2 <= 8.5 * 8.5).then_some((i, d2))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
        {
            let new_seed = self.next_bullet_carve_seed();
            let b = &mut self.bullets[idx];
            b.prev_pos = pos;
            b.pos = pos;
            b.vel = new_vel;
            b.ricochet_glow_s = 0.28;
            b.flyby_emitted = false;
            b.carve_seed = new_seed;
            return;
        }
        self.spawn_bullet(ClientBullet {
            pos,
            prev_pos: pos,
            vel: new_vel,
            drag_coeff: 0.0022,
            tracer_rgb: Some([6.2, 3.1, 0.85]),
            tracer_ignition_m: 0.0,
            dist_traveled_m: 20.0,
            supersonic: new_vel.length() > SPEED_OF_SOUND_MPS,
            caliber_mm: 5.56,
            shooter_entity_id: shooter_fallback,
            ricochet_glow_s: 0.28,
            age_s: 0.0,
            flyby_emitted: false,
            carve_seed: 0.0,
        });
    }

    pub fn spawn_casing(&mut self, pos: DVec3, vel: Vec3, kind: CasingKind) {
        if !pos.is_finite() || !vel.is_finite() {
            return;
        }
        if self.casings.len() >= MAX_SHELL_CASINGS {
            self.casings.swap_remove(0);
        }
        let seed = self.casings.len() as f32 * 1.73;
        self.casings.push(ShellCasing {
            pos,
            vel,
            rot: Quat::from_euler(glam::EulerRot::YXZ, seed, 0.3, 0.2),
            ang_vel: Vec3::new(14.0 + (seed.sin() * 4.0), 9.0, -18.0 + (seed.cos() * 5.0)),
            kind,
            age_s: 0.0,
            bounces: 0,
            resting: false,
        });
    }

    /// Queues a sound with authentic `c = 343 m/s` propagation delay (`< 8 m` plays immediately).
    pub fn enqueue_acoustic_sound(&mut self, path: impl Into<String>, dist_m: f32) {
        let delay = compute_acoustic_delay_s(dist_m);
        if self.delayed_sounds.len() >= 128 {
            self.delayed_sounds.remove(0);
        }
        self.delayed_sounds.push(DelayedSoundEntry {
            relative_path: path.into(),
            remaining_s: delay,
        });
    }

    /// Schedules `4..=10` delayed debris-rain micro-impacts (`0.45..2.4 s` after wave arrival)
    /// for blasts within `<= 45 m` of the listener using verified on-disk clips.
    fn schedule_debris_rain(
        &mut self,
        origin: DVec3,
        listener: DVec3,
        dist_m: f32,
        tnt_eq_kg: f32,
        wave_arrival_s: f32,
        near_water: bool,
    ) {
        if !dist_m.is_finite() || dist_m > 45.0 || !tnt_eq_kg.is_finite() || tnt_eq_kg <= 0.0 {
            return;
        }
        const DRY_CLIPS: [&str; 9] = [
            "weapon/impact_dirt.ogg",
            "weapon/impact_stone.ogg",
            "weapon/impact_wood.ogg",
            "weapon/impact_glass.ogg",
            "weapon/impact_metal.ogg",
            "player/steps/dirt_1.ogg",
            "player/steps/stone_1.ogg",
            "player/steps/wood_1.ogg",
            "ballistics/shrapnel_armor_ping.ogg",
        ];
        const WATER_CLIPS: [&str; 4] = [
            "player/feedback/fall_water.ogg",
            "weapon/impact_dirt.ogg",
            "player/feedback/fall_water.ogg",
            "ballistics/shrapnel_armor_ping.ogg",
        ];
        let prox = (1.0 - dist_m / 45.0).clamp(0.0, 1.0);
        let yield_norm = (tnt_eq_kg / 4.0).clamp(0.2, 1.0);
        let count = (4.0 + 6.0 * (prox * 0.65 + yield_norm * 0.35))
            .round()
            .clamp(4.0, 10.0) as usize;

        for _ in 0..count {
            if self.delayed_ballistics.len() >= 128 {
                break;
            }
            let rain_offset_s = 0.45 + self.next_casing_u01() * 1.95;
            let blend = 0.20 + self.next_casing_u01() * 0.55;
            let anchor = listener.lerp(origin, f64::from(blend));
            let angle = self.next_casing_u01() * std::f32::consts::TAU;
            let radius = 2.0 + self.next_casing_u01() * 10.0;
            let (sin_a, cos_a) = angle.sin_cos();
            let emit_pos = DVec3::new(
                anchor.x + f64::from(radius * cos_a),
                anchor.y - 0.5,
                anchor.z + f64::from(radius * sin_a),
            );
            let d_emit = listener.distance(emit_pos) as f32;
            let play_delay = if d_emit >= 6.0 {
                (d_emit / SPEED_OF_SOUND_MPS).min(4.5)
            } else {
                0.0
            };
            let sched_delay = (wave_arrival_s + rain_offset_s - play_delay).max(0.05);
            let pick = (self.next_casing_u01() * 1000.0) as usize;
            let clip = if near_water {
                WATER_CLIPS
                    .get(pick % WATER_CLIPS.len())
                    .copied()
                    .unwrap_or("player/feedback/fall_water.ogg")
            } else {
                DRY_CLIPS
                    .get(pick % DRY_CLIPS.len())
                    .copied()
                    .unwrap_or("weapon/impact_dirt.ogg")
            };
            let gain = (0.20 + 0.34 * prox * (0.60 + 0.40 * self.next_casing_u01())).clamp(0.14, 0.56);
            let rate = 0.82 + self.next_casing_u01() * 0.36;
            self.delayed_ballistics.push((
                sched_delay,
                crate::audio::ballistics::BallisticSound {
                    clip,
                    pos: emit_pos,
                    max_range_m: 38.0,
                    base_gain: gain,
                    rate,
                    enclosure_01: 0.0,
                    is_local: false,
                },
            ));
        }
    }
}

/// Steps pending blast waves by `dt`, returning `(peak_concussion_hit, warhead_detach_hit, arrived_events)`
/// where `warhead_detach_hit` excludes propellant/backblast sources so standing near a firing MLRS never
/// kicks an operator out of their UAV tablet/feed.
pub(crate) fn advance_pending_blasts(
    pending: &mut Vec<PendingBlastWave>,
    listener: DVec3,
    enclosed: bool,
    dt: f32,
) -> (f32, f32, Vec<BlastWaveArrivalEvent>) {
    let safe_dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
    let mut shock_hit = 0.0_f32;
    let mut detach_hit = 0.0_f32;
    let mut arrived = Vec::new();
    pending.retain_mut(|bw| {
        bw.remaining_s -= safe_dt;
        if bw.remaining_s <= 0.0 {
            if !enclosed {
                let origin = DVec3::from_array(bw.origin);
                let to_listener = (listener - origin).as_vec3();
                let dist = to_listener.length();
                if dist.is_finite() && dist <= bw.max_radius_m {
                    let dir_gain = sector0_ballistics::directional_factor(
                        bw.dir,
                        to_listener.to_array(),
                        bw.directivity,
                    );
                    let kpa = compute_overpressure_kpa(bw.tnt_eq_kg, dist) * dir_gain;
                    let concussion = overpressure_to_concussion(kpa, false);
                    if blast_source_can_detach_uav(bw.source_kind) {
                        shock_hit = shock_hit.max(concussion);
                        detach_hit = detach_hit.max(concussion);
                    } else {
                        // Propellant muzzle/backblast shakes the camera gently without severe concussion lockout.
                        shock_hit = shock_hit.max((concussion * 0.45).min(0.28));
                    }
                    if kpa.is_finite() && kpa > 0.15 {
                        arrived.push(BlastWaveArrivalEvent {
                            origin: bw.origin,
                            kpa,
                            concussion,
                            tnt_eq_kg: bw.tnt_eq_kg,
                        });
                    }
                }
            }
            false
        } else {
            true
        }
    });
    (shock_hit, detach_hit, arrived)
}

/// Computes speed-of-sound arrival delay (`0.0` below `8 m`, clamped to `3.0 s`).
#[must_use]
pub fn compute_acoustic_delay_s(dist_m: f32) -> f32 {
    if !dist_m.is_finite() || dist_m < 8.0 {
        0.0
    } else {
        (dist_m / SPEED_OF_SOUND_MPS).clamp(0.0, MAX_ACOUSTIC_DELAY_S)
    }
}

/// Hopkinson-Cranz / Sadovsky peak incident overpressure (`kPa`) for TNT equivalent mass (`kg`) at `dist_m`.
#[must_use]
pub fn compute_overpressure_kpa(tnt_eq_kg: f32, dist_m: f32) -> f32 {
    if !tnt_eq_kg.is_finite() || !dist_m.is_finite() || tnt_eq_kg <= 0.0 {
        return 0.0;
    }
    let r = dist_m.max(0.5);
    let z = r / tnt_eq_kg.cbrt().max(0.05);
    // Sadovsky empirical fit (kPa): 84/Z + 270/Z^2 + 700/Z^3.
    (84.0 / z + 270.0 / (z * z) + 700.0 / (z * z * z)).clamp(0.0, 500.0)
}

/// Maps incident overpressure (`kPa`) to `[0, 1]` concussion strength (mild `0.85..2.8`, severe `2.8..52 kPa`).
/// Enclosed armored vehicle seats are 100% shielded from exterior/muzzle blast concussion (Java `ConcussionController` parity).
#[must_use]
pub fn overpressure_to_concussion(kpa: f32, enclosed_vehicle: bool) -> f32 {
    if enclosed_vehicle {
        return 0.0;
    }
    let eff = kpa;
    if eff < 0.85 {
        0.0
    } else if eff < 2.8 {
        0.15 + 0.25 * ((eff - 0.85) / 1.95)
    } else {
        (0.40 + 0.60 * ((eff - 2.8) / 49.2).sqrt()).clamp(0.0, 1.0)
    }
}

fn is_enclosed_vehicle_seat(
    vehicle_ctrl: &VehicleControlState,
    world_state: &Sector0ClientWorldState,
    catalog: Option<&VehicleSpecCatalog>,
) -> bool {
    let Some(vid) = vehicle_ctrl.seated_vehicle_id else {
        return false;
    };
    if let Some(rec) = world_state.vehicles.get(&vid)
        && let Some(spec) = catalog.and_then(|c| c.get(&rec.spec_id))
    {
        if let Some(seat_id) = vehicle_ctrl.seated_seat_id.as_deref()
            && let Some(seat) = find_seat(spec, seat_id)
        {
            return seat.is_enclosed;
        }
        return spec.seats.first().is_none_or(|s| s.is_enclosed);
    }
    true
}

fn active_listener_world_pos(
    player_q: &Query<&PhysicsTransform, With<Player>>,
    vehicle_ctrl: &VehicleControlState,
    world_state: &Sector0ClientWorldState,
    eye_offset_m: f32,
) -> DVec3 {
    if let Some(vid) = vehicle_ctrl.seated_vehicle_id
        && let Some(rec) = world_state.vehicles.get(&vid)
    {
        let p = rec.smooth_pos();
        return DVec3::new(p[0], p[1] + 1.85, p[2]);
    }
    player_q
        .iter()
        .next()
        .map(|p| {
            DVec3::new(
                p.translation.x,
                p.translation.y + 1.62 + f64::from(eye_offset_m),
                p.translation.z,
            )
        })
        .unwrap_or(DVec3::ZERO)
}

#[must_use]
pub fn closest_point_on_segment(p: DVec3, a: DVec3, b: DVec3) -> (DVec3, f64) {
    let ab = b - a;
    let len2 = ab.length_squared();
    if len2 <= 1e-9 {
        return (a, p.distance_squared(a));
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    let q = a + ab * t;
    (q, p.distance_squared(q))
}

#[inline]
fn point_segment_dist_sq(p: DVec3, a: DVec3, b: DVec3) -> f64 {
    closest_point_on_segment(p, a, b).1
}

#[must_use]
fn default_caliber_mm(weapon_kind: u8) -> f32 {
    match weapon_kind {
        0 => 5.45,
        1 => 5.56,
        2 => 8.6,
        3 => 7.62,
        4 => 9.0,
        5 => 12.7,
        6 => 18.5,
        _ => 5.45,
    }
}

fn hash_carve_seed(seq: u32) -> f32 {
    let mut x = seq.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    (x & 0x00FF_FFFF) as f32 / 16_777_216.0
}

fn encode_carve_id_seed(id: u32, is_projectile: bool) -> f32 {
    // Bijective 23-bit odd multiplier mod 2^23 maps bullet/projectile IDs 1-to-1 into exact
    // non-zero IEEE-754 f32 values, with bit 23 separating vehicle projectiles from small arms.
    let id_nz = (id % 0x007F_FFFF) + 1;
    let mixed = id_nz.wrapping_mul(0x005B_D1E9) & 0x007F_FFFF;
    let tag = if is_projectile {
        mixed | 0x0080_0000
    } else if mixed == 0 {
        1
    } else {
        mixed
    };
    (tag as f32) / 16_777_216.0
}

/// Maps projectile caliber (`mm`) and rocket-motor flag to `(radius_m, max_age_s, flash_strength)`.
#[must_use]
pub(crate) fn smoke_carve_ray_params(caliber_mm: f32, is_rocket: bool) -> (f32, f32, f32) {
    let cal = if caliber_mm.is_finite() {
        caliber_mm.max(0.0)
    } else {
        5.56
    };
    if is_rocket || cal >= 25.0 {
        let t = ((cal - 30.0) / 120.0).clamp(0.0, 1.0);
        let radius_m = if is_rocket {
            (1.40 + 0.25 * t).clamp(1.35, 1.65)
        } else {
            (1.35 + 0.30 * t).clamp(1.35, 1.65)
        };
        (radius_m, 3.2, 1.0)
    } else if cal >= 15.0 {
        // 12-gauge buckshot / slug (~18.5 mm).
        (1.15, 2.8, 0.85)
    } else if (8.2..=8.8).contains(&cal) || cal >= 11.5 {
        // .338 Lapua (8.6 mm), .50 AE / .50 BMG / 14.5 mm.
        (1.15, 3.0, 0.90)
    } else if cal > 8.8 {
        // 9x19 / .45 ACP pistol calibers.
        (0.75, 2.4, 0.50)
    } else if cal >= 7.0 {
        // 7.62x39 / 7.62x51 / 7.62x54R full-power rifle rounds.
        (1.10, 2.9, 0.78)
    } else {
        // 5.45 / 5.56 intermediate rifle rounds.
        (0.98, 2.7, 0.72)
    }
}

/// Returns true iff segment `[p0, p1]` intersects any active smoke cloud bounding sphere
/// padded by `2.0 * r_cut`, preventing empty-air shots from evicting real bullet tunnels.
fn segment_intersects_any_smoke_cloud(
    clouds: &[ActiveSmokeCloud],
    p0: DVec3,
    p1: DVec3,
    r_cut: f32,
) -> bool {
    if clouds.is_empty() || !p0.is_finite() || !p1.is_finite() || !r_cut.is_finite() {
        return false;
    }
    let pad = f64::from(2.0 * r_cut.max(0.0));
    for cloud in clouds {
        let (center_arr, radius, _) = cloud.volume_bounds();
        if !radius.is_finite() || radius <= 0.05 {
            continue;
        }
        let center = DVec3::from_array(center_arr);
        if !center.is_finite() {
            continue;
        }
        let reach = f64::from(radius) + pad;
        if point_segment_dist_sq(center, p0, p1) <= reach * reach {
            return true;
        }
    }
    false
}

/// Extends an existing queued smoke-carve ray for the same bullet/projectile (`seed`) by updating
/// `p1 = seg_end`, or pushes a new ray if none exists yet in the queue.
fn push_or_extend_smoke_carve_ray(
    queue: &mut SmokeCarveQueue,
    p0: DVec3,
    p1: DVec3,
    radius_m: f32,
    max_age_s: f32,
    flash_strength: f32,
    seed: f32,
) {
    if !p0.is_finite() || !p1.is_finite() || p0.distance_squared(p1) < 1e-4 {
        return;
    }
    let p0_f = [p0.x as f32, p0.y as f32, p0.z as f32];
    let p1_f = [p1.x as f32, p1.y as f32, p1.z as f32];
    if seed > 0.0
        && let Some(existing) = queue
            .rays
            .iter_mut()
            .rev()
            .find(|r| r.seed.to_bits() == seed.to_bits())
    {
        existing.p1 = p1_f;
        existing.radius_m = existing.radius_m.max(radius_m);
        existing.max_age_s = existing.max_age_s.max(max_age_s);
        existing.flash_strength = existing.flash_strength.max(flash_strength);
        return;
    }
    queue.push_ray(SmokeCarveRayEvent {
        p0: p0_f,
        p1: p1_f,
        radius_m,
        max_age_s,
        flash_strength,
        seed,
    });
}

/// Maps blast wave `(source_kind, tnt_eq_kg)` to `(radius_m, max_age_s)` for smoke blowout spheres.
#[must_use]
pub(crate) fn smoke_carve_blast_params(source_kind: u8, tnt_eq_kg: f32) -> (f32, f32) {
    if source_kind == 5 {
        return (3.8, 2.8);
    }
    let tnt = if tnt_eq_kg.is_finite() {
        tnt_eq_kg.max(0.05)
    } else {
        0.2
    };
    let t = ((tnt.ln() - 0.2_f32.ln()) / (20.0_f32.ln() - 0.2_f32.ln())).clamp(0.0, 1.0);
    let radius_m = if tnt >= 2.0 {
        (5.0 + 0.5 * ((tnt - 2.0) / 18.0).clamp(0.0, 1.0)).clamp(5.0, 5.5)
    } else {
        (3.8 + 1.2 * ((tnt - 0.2) / 1.8).clamp(0.0, 1.0)).clamp(3.8, 5.0)
    };
    let max_age_s = (2.8 + 1.7 * t).clamp(2.8, 4.5);
    (radius_m, max_age_s)
}

fn clip_pending_smoke_rays_at_impact(queue: &mut SmokeCarveQueue, hit: DVec3) {
    let h = hit.as_vec3();
    for ray in queue.rays.iter_mut().rev().take(16) {
        let p0 = Vec3::from_array(ray.p0);
        let p1 = Vec3::from_array(ray.p1);
        let seg = p1 - p0;
        let len2 = seg.length_squared();
        if len2 <= 1e-4 {
            continue;
        }
        let t = (h - p0).dot(seg) / len2;
        if (0.0..1.0).contains(&t) {
            let proj = p0 + seg * t;
            if proj.distance_squared(h) <= 0.75 * 0.75 {
                ray.p1 = h.to_array();
            }
        }
    }
}

fn emit_or_clip_bullet_smoke_carve_at_hit(
    phys: &SecondaryPhysicsState,
    clouds: &[ActiveSmokeCloud],
    carve: &mut SmokeCarveQueue,
    hit: DVec3,
) {
    if let Some(idx) = phys.find_matching_bullet_idx(hit) {
        let b = &phys.bullets[idx];
        let is_secondary_pellet = b.caliber_mm >= 18.0 && b.flyby_emitted && b.age_s <= 0.15;
        let same_tick_unstepped = b.pos.distance_squared(b.prev_pos) < 1e-6;
        let ahead_of_pos =
            (hit - b.pos).dot(b.vel.as_dvec3()) > 0.0 && b.pos.distance_squared(hit) >= 0.04;
        if !is_secondary_pellet && (same_tick_unstepped || ahead_of_pos) {
            let (radius_m, max_age_s, flash_strength) =
                smoke_carve_ray_params(b.caliber_mm, false);
            let p0 = b.pos;
            if segment_intersects_any_smoke_cloud(clouds, p0, hit, radius_m) {
                push_or_extend_smoke_carve_ray(
                    carve,
                    p0,
                    hit,
                    radius_m,
                    max_age_s,
                    flash_strength,
                    b.carve_seed,
                );
            }
            return;
        }
    }
    clip_pending_smoke_rays_at_impact(carve, hit);
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct GrenadeSurfaceMaterial {
    floor_restitution: f32,
    wall_restitution: f32,
    floor_friction: f32,
    wall_friction: f32,
    roll_drag: f32,
}

impl GrenadeSurfaceMaterial {
    const HARD: Self = Self {
        floor_restitution: 0.38,
        wall_restitution: 0.54,
        floor_friction: 0.20,
        wall_friction: 0.10,
        roll_drag: 0.8,
    };

    const MEDIUM: Self = Self {
        floor_restitution: 0.28,
        wall_restitution: 0.42,
        floor_friction: 0.30,
        wall_friction: 0.16,
        roll_drag: 1.4,
    };

    const SOFT: Self = Self {
        floor_restitution: 0.18,
        wall_restitution: 0.28,
        floor_friction: 0.42,
        wall_friction: 0.24,
        roll_drag: 2.4,
    };

    fn restitution_for(self, is_wall: bool) -> f32 {
        if is_wall {
            self.wall_restitution
        } else {
            self.floor_restitution
        }
    }

    fn friction_for(self, is_wall: bool) -> f32 {
        if is_wall {
            self.wall_friction
        } else {
            self.floor_friction
        }
    }

    fn from_block_name(name: &str) -> Self {
        if matches!(
            name,
            "dirt"
                | "grass_block"
                | "coarse_dirt"
                | "podzol"
                | "rooted_dirt"
                | "mud"
                | "mycelium"
                | "sand"
                | "red_sand"
                | "snow"
                | "snow_block"
                | "moss_block"
                | "farmland"
                | "hay_block"
        ) || name.contains("leaves")
            || name.contains("wool")
            || name.contains("carpet")
        {
            Self::SOFT
        } else if matches!(name, "gravel" | "clay" | "soul_sand" | "soul_soil")
            || name.contains("planks")
            || name.contains("log")
            || name.contains("wood")
            || name.contains("oak")
            || name.contains("spruce")
            || name.contains("birch")
            || name.contains("jungle")
            || name.contains("acacia")
            || name.contains("cherry")
            || name.contains("mangrove")
            || name.contains("bamboo")
        {
            Self::MEDIUM
        } else {
            Self::HARD
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct ClientBounceHit {
    dist: f64,
    normal: Vec3,
    material: GrenadeSurfaceMaterial,
}

fn ray_aabb_hit_with_normal(
    origin: DVec3,
    dir: DVec3,
    bmin: DVec3,
    bmax: DVec3,
    max_dist: f64,
) -> Option<(f64, Vec3)> {
    if !origin.is_finite() || !dir.is_finite() || !max_dist.is_finite() || max_dist < 0.0 {
        return None;
    }
    let mut tmin = 0.0_f64;
    let mut tmax = max_dist;
    let mut hit_normal: Option<Vec3> = None;
    for axis in 0..3 {
        let o = origin[axis];
        let d = dir[axis];
        let lo = bmin[axis];
        let hi = bmax[axis];
        if d.abs() < 1e-12 {
            if o < lo || o > hi {
                return None;
            }
            continue;
        }
        let inv = 1.0 / d;
        let mut t1 = (lo - o) * inv;
        let mut t2 = (hi - o) * inv;
        let mut n = Vec3::ZERO;
        if t1 > t2 {
            std::mem::swap(&mut t1, &mut t2);
            n[axis] = 1.0;
        } else {
            n[axis] = -1.0;
        }
        if t1 > tmin {
            tmin = t1;
            hit_normal = Some(n);
        }
        tmax = tmax.min(t2);
        if tmin > tmax {
            return None;
        }
    }
    let normal = hit_normal.unwrap_or_else(|| {
        // Origin starts inside or on the boundary of an expanded AABB (e.g. concave corner):
        // return the signed axis normal with minimum penetration exit distance.
        let mut best_dist = f64::INFINITY;
        let mut best_dot = f64::INFINITY;
        let mut best_normal = Vec3::X;
        for axis in 0..3 {
            let candidates = [
                ((origin[axis] - bmin[axis]).max(0.0), -1.0_f32),
                ((bmax[axis] - origin[axis]).max(0.0), 1.0_f32),
            ];
            for (exit_dist, sign) in candidates {
                let mut n = Vec3::ZERO;
                n[axis] = sign;
                let dot = f64::from(sign) * dir[axis];
                if exit_dist + 1e-9 < best_dist
                    || ((exit_dist - best_dist).abs() <= 1e-9 && dot < best_dot)
                {
                    best_dist = exit_dist;
                    best_dot = dot;
                    best_normal = n;
                }
            }
        }
        best_normal
    });
    Some((tmin, normal))
}

fn is_grenade_passthrough_block(name: &str) -> bool {
    name.contains("glass")
        || name.contains("leaves")
        || name.contains("bush")
        || name.contains("vine")
}

/// 3D Amanatides-Woo DDA ray clip against solid non-pass-through voxel collision shapes.
fn clip_ray_to_solid_voxel(
    cols: &ColumnStore,
    blks: &Blocks,
    origin: DVec3,
    end: DVec3,
) -> Option<DVec3> {
    let delta = end - origin;
    let max_dist = delta.length();
    if !origin.is_finite() || !end.is_finite() || max_dist <= 1e-5 {
        return None;
    }
    let dir = delta / max_dist;
    let mut ix = origin.x.floor() as i32;
    let mut iy = origin.y.floor() as i32;
    let mut iz = origin.z.floor() as i32;

    let step_x = if dir.x > 0.0 {
        1
    } else if dir.x < 0.0 {
        -1
    } else {
        0
    };
    let step_y = if dir.y > 0.0 {
        1
    } else if dir.y < 0.0 {
        -1
    } else {
        0
    };
    let step_z = if dir.z > 0.0 {
        1
    } else if dir.z < 0.0 {
        -1
    } else {
        0
    };

    let t_delta_x = if dir.x.abs() > 1e-12 {
        (1.0 / dir.x).abs()
    } else {
        f64::INFINITY
    };
    let t_delta_y = if dir.y.abs() > 1e-12 {
        (1.0 / dir.y).abs()
    } else {
        f64::INFINITY
    };
    let t_delta_z = if dir.z.abs() > 1e-12 {
        (1.0 / dir.z).abs()
    } else {
        f64::INFINITY
    };

    let mut t_max_x = if step_x > 0 {
        (f64::from(ix + 1) - origin.x) / dir.x
    } else if step_x < 0 {
        (f64::from(ix) - origin.x) / dir.x
    } else {
        f64::INFINITY
    };
    let mut t_max_y = if step_y > 0 {
        (f64::from(iy + 1) - origin.y) / dir.y
    } else if step_y < 0 {
        (f64::from(iy) - origin.y) / dir.y
    } else {
        f64::INFINITY
    };
    let mut t_max_z = if step_z > 0 {
        (f64::from(iz + 1) - origin.z) / dir.z
    } else if step_z < 0 {
        (f64::from(iz) - origin.z) / dir.z
    } else {
        f64::INFINITY
    };

    let mut traveled = 0.0_f64;
    for _ in 0..96 {
        if let Ok(sid) = cols.block(BlockPos::new(ix, iy, iz)) {
            let state = blks.0.state(sid);
            if !state.flags.contains(BlockStateFlags::IS_AIR) && state.fluid.is_none() {
                let shapes = blks.0.shape(state.collision_shape);
                if !shapes.is_empty() {
                    let name = blks.0.owner(sid).map_or("", |o| o.identifier.as_str());
                    if !is_grenade_passthrough_block(name) {
                        let cell = DVec3::new(f64::from(ix), f64::from(iy), f64::from(iz));
                        let mut cell_best: Option<f64> = None;
                        for shape in shapes {
                            let bmin =
                                cell + DVec3::from_array(shape.min.to_array().map(f64::from));
                            let bmax =
                                cell + DVec3::from_array(shape.max.to_array().map(f64::from));
                            if let Some((t, _)) =
                                ray_aabb_hit_with_normal(origin, dir, bmin, bmax, max_dist)
                                && cell_best.is_none_or(|bt| t < bt)
                            {
                                cell_best = Some(t);
                            }
                        }
                        if let Some(t) = cell_best {
                            return Some(origin + dir * t);
                        }
                    }
                }
            }
        }
        if traveled >= max_dist {
            break;
        }
        if t_max_x <= t_max_y && t_max_x <= t_max_z {
            traveled = t_max_x;
            ix += step_x;
            t_max_x += t_delta_x;
        } else if t_max_y <= t_max_z {
            traveled = t_max_y;
            iy += step_y;
            t_max_y += t_delta_y;
        } else {
            traveled = t_max_z;
            iz += step_z;
            t_max_z += t_delta_z;
        }
        if traveled > max_dist {
            break;
        }
    }
    None
}

fn compute_grenade_bounce_velocity(
    vel: Vec3,
    normal: Vec3,
    restitution: f32,
    friction: f32,
    bounce_count: u8,
    grenade_id: u32,
) -> Vec3 {
    if !vel.is_finite() {
        return Vec3::ZERO;
    }
    if !normal.is_finite() || normal.length_squared() <= 1e-8 {
        return vel;
    }
    let v_n = vel.dot(normal);
    if v_n >= 0.0 {
        return vel;
    }
    let impact_vn = -v_n;
    let v_t = vel - normal * v_n;
    let is_wall = normal.y.abs() < 0.5;
    let steep_ratio = (impact_vn / vel.length().max(0.1)).clamp(0.0, 1.0);

    let (eff_restitution, eff_friction) = if is_wall {
        let repeat_decay = (1.0 - 0.09 * f32::from(bounce_count.min(4))).clamp(0.65, 1.0);
        let low_speed_damp = (impact_vn / 1.8).clamp(0.50, 1.0);
        let eff_r = (restitution * repeat_decay * low_speed_damp).clamp(0.06, 0.60);
        let eff_f = (friction + 0.06 * steep_ratio).clamp(0.06, 0.65);
        (eff_r, eff_f)
    } else {
        let repeat_decay = (1.0 - 0.18 * f32::from(bounce_count.min(4))).clamp(0.32, 1.0);
        let low_speed_damp = (impact_vn / 2.2).clamp(0.35, 1.0);
        let eff_r = (restitution * repeat_decay * low_speed_damp).clamp(0.04, 0.42);
        let eff_f = (friction + 0.12 * steep_ratio).clamp(0.12, 0.85);
        (eff_r, eff_f)
    };
    let mut out = v_t * (1.0 - eff_friction) - normal * (eff_restitution * v_n);

    let h = grenade_id
        .wrapping_mul(0x9E37_79B9)
        .wrapping_add(u32::from(bounce_count).wrapping_mul(0x85EB_CA6B));
    let jitter_a = (((h & 0xFF) as f32) / 127.5) - 1.0;
    let jitter_b = ((((h >> 8) & 0xFF) as f32) / 127.5) - 1.0;
    let ref_axis = if normal.y.abs() > 0.9 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let t1 = normal.cross(ref_axis).normalize_or_zero();
    let t2 = normal.cross(t1).normalize_or_zero();
    let scatter_mag = (impact_vn * 0.055).min(0.45);
    out += (t1 * jitter_a + t2 * jitter_b) * scatter_mag;
    if out.is_finite() { out } else { Vec3::ZERO }
}

fn step_grenade_rolling_velocity(vel: Vec3, mat: GrenadeSurfaceMaterial, dt: f32) -> Vec3 {
    if !vel.is_finite() || !dt.is_finite() || dt <= 0.0 {
        return Vec3::ZERO;
    }
    let prev_horiz = vel.x.hypot(vel.z);
    if prev_horiz <= 0.0 {
        return Vec3::ZERO;
    }
    let exp_damp = (-mat.roll_drag * dt).exp();
    let vx = vel.x * exp_damp;
    let vz = vel.z * exp_damp;
    let horiz_spd = vx.hypot(vz);
    let coulomb_decel = (1.1 + mat.floor_friction * 2.2) * dt;
    if horiz_spd <= coulomb_decel || horiz_spd <= GRENADE_ROLL_STOP_SPEED_MPS {
        return Vec3::ZERO;
    }
    let scale = (horiz_spd - coulomb_decel) / horiz_spd;
    Vec3::new(vx * scale, 0.0, vz * scale)
}

trait ClientGrenadeWorld {
    fn is_water(&self, pos: DVec3) -> bool;
    fn sweep_surface(&self, origin: DVec3, dir: DVec3, max_dist: f64) -> Option<ClientBounceHit>;
}

struct LiveClientGrenadeWorld<'a> {
    cols_blks: Option<(&'a ColumnStore, &'a Blocks)>,
}

impl LiveClientGrenadeWorld<'_> {
    fn sweep_chunk(
        cols: &ColumnStore,
        blks: &Blocks,
        origin: DVec3,
        dir: DVec3,
        max_dist: f64,
    ) -> Option<ClientBounceHit> {
        let end = origin + dir * max_dist;
        let pad = GRENADE_RADIUS_M + 0.05;
        let min_x = (origin.x.min(end.x) - pad).floor() as i32;
        let max_x = (origin.x.max(end.x) + pad).floor() as i32;
        let min_y = (origin.y.min(end.y) - pad).floor() as i32;
        let max_y = (origin.y.max(end.y) + pad).floor() as i32;
        let min_z = (origin.z.min(end.z) - pad).floor() as i32;
        let max_z = (origin.z.max(end.z) + pad).floor() as i32;
        let r = DVec3::splat(GRENADE_RADIUS_M);
        let mut best: Option<ClientBounceHit> = None;
        for y in min_y..=max_y {
            for z in min_z..=max_z {
                for x in min_x..=max_x {
                    let Ok(sid) = cols.block(BlockPos::new(x, y, z)) else {
                        continue;
                    };
                    let state = blks.0.state(sid);
                    let shapes = blks.0.shape(state.collision_shape);
                    if shapes.is_empty() {
                        continue;
                    }
                    let full_name = blks.0.owner(sid).map_or("", |o| o.identifier.as_str());
                    if is_grenade_passthrough_block(full_name) {
                        continue;
                    }
                    let cell = DVec3::new(f64::from(x), f64::from(y), f64::from(z));
                    let mut cell_hit: Option<(f64, Vec3)> = None;
                    for shape in shapes {
                        let bmin =
                            cell + DVec3::from_array(shape.min.to_array().map(f64::from)) - r;
                        let bmax =
                            cell + DVec3::from_array(shape.max.to_array().map(f64::from)) + r;
                        if let Some((t, n)) =
                            ray_aabb_hit_with_normal(origin, dir, bmin, bmax, max_dist)
                            && cell_hit.is_none_or(|(bt, _)| t < bt)
                        {
                            cell_hit = Some((t, n));
                        }
                    }
                    if let Some((t, n)) = cell_hit
                        && best.as_ref().is_none_or(|b| t < b.dist)
                    {
                        let path = blks.0.owner(sid).map_or("", |o| o.identifier.path());
                        best = Some(ClientBounceHit {
                            dist: t,
                            normal: n,
                            material: GrenadeSurfaceMaterial::from_block_name(path),
                        });
                    }
                }
            }
        }
        best
    }
}

impl ClientGrenadeWorld for LiveClientGrenadeWorld<'_> {
    fn is_water(&self, pos: DVec3) -> bool {
        let Some((cols, blks)) = self.cols_blks else {
            return false;
        };
        let bp = BlockPos::new(
            pos.x.floor() as i32,
            pos.y.floor() as i32,
            pos.z.floor() as i32,
        );
        let Ok(sid) = cols.block(bp) else {
            return false;
        };
        let full_name = blks.0.owner(sid).map_or("", |o| o.identifier.as_str());
        full_name.contains("water")
            || full_name.contains("bubble_column")
            || (blks.0.state(sid).fluid.is_some() && !full_name.contains("lava"))
    }

    fn sweep_surface(&self, origin: DVec3, dir: DVec3, max_dist: f64) -> Option<ClientBounceHit> {
        let (cols, blks) = self.cols_blks?;
        let end = origin + dir * max_dist;
        let pad = GRENADE_RADIUS_M + 0.05;
        let dx = i64::from((origin.x.max(end.x) + pad).floor() as i32)
            .saturating_sub(i64::from((origin.x.min(end.x) - pad).floor() as i32))
            .saturating_add(1);
        let dy = i64::from((origin.y.max(end.y) + pad).floor() as i32)
            .saturating_sub(i64::from((origin.y.min(end.y) - pad).floor() as i32))
            .saturating_add(1);
        let dz = i64::from((origin.z.max(end.z) + pad).floor() as i32)
            .saturating_sub(i64::from((origin.z.min(end.z) - pad).floor() as i32))
            .saturating_add(1);
        let volume = dx.saturating_mul(dy).saturating_mul(dz);
        if volume <= 256 {
            return Self::sweep_chunk(cols, blks, origin, dir, max_dist);
        }
        // Subdivide long high-velocity sweeps into narrow chunks so traversal stays bounded.
        let chunks = ((max_dist / 1.5).ceil() as usize).clamp(2, 8);
        let step = max_dist / (chunks as f64);
        for i in 0..chunks {
            let start_t = step * (i as f64);
            let sub_origin = origin + dir * start_t;
            if let Some(mut hit) = Self::sweep_chunk(cols, blks, sub_origin, dir, step) {
                hit.dist += start_t;
                return Some(hit);
            }
        }
        None
    }
}

/// Steps one client-predicted grenade using swept sub-voxel AABB collision, surface material
/// restitution/friction, glass passthrough, water drag, rolling spin, and `visual_offset` decay.
fn step_client_grenade_core(
    g: &mut ClientActiveGrenade,
    dt: f32,
    world: &impl ClientGrenadeWorld,
) {
    if !dt.is_finite() || dt <= 0.0 {
        return;
    }
    let mut pos = DVec3::from_array(g.pos);
    let mut vel = Vec3::from_array(g.vel);
    if !pos.is_finite() || !vel.is_finite() {
        return;
    }

    // Smoothly converge any bounce reconciliation offset every frame (even at rest).
    let decay = f64::from((-GRENADE_VISUAL_OFFSET_DECAY_RATE * dt).exp());
    let mut vo = DVec3::from_array(g.visual_offset) * decay;
    if !vo.is_finite() || vo.length() < GRENADE_VISUAL_OFFSET_SNAP_EPS {
        vo = DVec3::ZERO;
    }
    g.visual_offset = vo.to_array();

    // Water immersion: entry impulse damping + continuous hydrodynamic drag and reduced gravity.
    let water_now = world.is_water(pos);
    if water_now && !g.in_water {
        g.in_water = true;
        vel *= 0.36;
        vel.y = vel.y.max(-2.6);
    } else if !water_now {
        g.in_water = false;
    }

    let mut support_normal_for_roll: Option<Vec3> = None;
    if g.resting {
        let support_hit = world
            .sweep_surface(pos, DVec3::NEG_Y, 0.08)
            .filter(|h| h.normal.y > 0.5);
        if let Some(support) = support_hit {
            support_normal_for_roll = Some(support.normal);
            vel = step_grenade_rolling_velocity(vel, support.material, dt);
        } else {
            g.resting = false;
        }
    }

    let base_drag = if g.drag_coeff.is_finite() && g.drag_coeff > 0.0 {
        g.drag_coeff
    } else {
        0.0048
    };
    let eff_drag = if g.in_water {
        base_drag.max(5.8)
    } else {
        base_drag
    };
    let eff_grav = if g.in_water {
        3.2_f32
    } else {
        GRENADE_GRAVITY_MPS2
    };

    if !g.resting || vel.length_squared() > 1e-8 {
        let mut rem_dt = dt;
        for _ in 0..3 {
            if rem_dt <= 1e-5 {
                break;
            }
            let speed = vel.length();
            let drag_rate = (eff_drag * speed) / (1.0 + eff_drag * speed * rem_dt);
            let drag = -drag_rate * vel;
            let accel = if g.resting {
                drag
            } else {
                drag + Vec3::new(0.0, -eff_grav, 0.0)
            };

            let avg_vel = vel + accel * (0.5 * rem_dt);
            let seg = avg_vel * rem_dt;
            let seg_len = f64::from(seg.length());
            if seg_len <= 1e-6 || !seg_len.is_finite() {
                vel += accel * rem_dt;
                break;
            }
            let seg_dir = seg.as_dvec3() / seg_len;

            let Some(hit) = world.sweep_surface(pos, seg_dir, seg_len) else {
                pos += seg.as_dvec3();
                vel += accel * rem_dt;
                break;
            };

            let travel = hit.dist.max(0.0);
            let frac = (travel / seg_len).clamp(0.0, 1.0) as f32;
            pos += seg_dir * travel + hit.normal.as_dvec3() * 0.002;
            vel += accel * (rem_dt * frac);

            let v_n = vel.dot(hit.normal);
            if v_n < 0.0 {
                let is_wall = hit.normal.y.abs() < 0.5;
                let restitution = hit.material.restitution_for(is_wall);
                let friction = hit.material.friction_for(is_wall);
                vel = compute_grenade_bounce_velocity(
                    vel,
                    hit.normal,
                    restitution,
                    friction,
                    g.bounce_count,
                    g.msg.grenade_entity_id,
                );
                g.bounce_count = g.bounce_count.saturating_add(1);

                let settled_now =
                    hit.normal.y > 0.7 && vel.y.abs() < GRENADE_FLOOR_SETTLE_VY_MPS;
                if settled_now {
                    g.resting = true;
                    vel.y = 0.0;
                    support_normal_for_roll = Some(hit.normal);
                    if vel.x.hypot(vel.z) <= GRENADE_ROLL_STOP_SPEED_MPS {
                        vel = Vec3::ZERO;
                    }
                    break;
                } else if g.resting {
                    if vel.y > GRENADE_FLOOR_SETTLE_VY_MPS {
                        g.resting = false;
                    } else {
                        vel.y = 0.0;
                    }
                }
            }
            rem_dt *= (1.0 - frac).max(0.0);
        }
    }

    if g.resting {
        let normal = support_normal_for_roll.unwrap_or(Vec3::Y);
        let speed = vel.length();
        if speed > 1e-3 {
            let axis = normal.cross(vel).normalize_or_zero();
            if axis.length_squared() > 1e-6 {
                g.roll_axis = axis.to_array();
            }
            let d_angle = speed * dt / (GRENADE_RADIUS_M as f32);
            g.roll_angle_rad += d_angle;
            g.pitch_rad += d_angle;
            if vel.x.abs() + vel.z.abs() > GRENADE_ROLL_STOP_SPEED_MPS {
                g.yaw_rad = vel.x.atan2(vel.z);
            }
        }
        let target_roll = std::f32::consts::FRAC_PI_2;
        g.roll_rad += (target_roll - g.roll_rad) * (1.0 - (-10.0 * dt).exp());
    } else {
        let spin = (vel.length() * 1.15).clamp(2.0, 14.0);
        g.pitch_rad += spin * dt;
        g.roll_rad += spin * 0.65 * dt;
        g.roll_angle_rad += spin * dt;
        if vel.x.abs() + vel.z.abs() > 0.25 {
            g.yaw_rad = vel.x.atan2(vel.z);
        }
    }

    g.pos = pos.to_array();
    g.vel = vel.to_array();
}

/// Resolves UAV warhead explosion radius (`11.5 m` Shahed, `7.2 m` Lancet, `5.4 m` fallback)
/// using the post-despawn ring buffer first because `apply_server_message` removes the UAV
/// before `handle_secondary_physics_events` reads `Sector0ServerEvent`.
#[must_use]
pub(crate) fn resolve_uav_detonation_blast_radius(
    world_state: &Sector0ClientWorldState,
    uav_id: u32,
) -> f32 {
    let spec_id = world_state
        .recent_uav_spec_id(uav_id)
        .or_else(|| world_state.uavs.get(&uav_id).map(|rec| rec.spec_id.as_str()));
    spec_id.map_or(5.4_f32, |spec| {
        let sid = spec.to_ascii_lowercase();
        if sid.contains("shahed") {
            11.5
        } else if sid.contains("lancet") {
            7.2
        } else {
            5.4
        }
    })
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn handle_secondary_physics_events(
    time: Res<Time>,
    mut events: MessageReader<Sector0ServerEvent>,
    sockets: Option<Res<crate::render::geo_gbuffer::FxSockets>>,
    catalog: Option<Res<ClientWeaponCatalog>>,
    vehicle_catalog: Option<Res<VehicleSpecCatalog>>,
    vehicle_ctrl: Res<VehicleControlState>,
    world_state: Res<Sector0ClientWorldState>,
    inf: Option<Res<crate::infantry::state::InfantryControlState>>,
    (columns, blocks): (Option<Res<ColumnStore>>, Option<Res<Blocks>>),
    joined: Query<&JoinedGame>,
    player_q: Query<&PhysicsTransform, With<Player>>,
    mut phys: ResMut<SecondaryPhysicsState>,
    mut flyby_events: MessageWriter<BulletFlybyEvent>,
    (mut vfx, mut decals, mut lights, mut smoke_carve): (
        ResMut<Sector0VfxPool>,
        ResMut<Sector0DecalStore>,
        ResMut<Sector0DynamicLights>,
        Option<ResMut<SmokeCarveQueue>>,
    ),
) {
    let eye_off = inf.as_deref().map_or(0.0, |i| i.smooth_eye_offset_m);
    let listener = active_listener_world_pos(&player_q, &vehicle_ctrl, &world_state, eye_off);
    let local_player_id = joined.iter().next().and_then(|j| u32::try_from(j.player_id).ok());
    let enclosed = is_enclosed_vehicle_seat(&vehicle_ctrl, &world_state, vehicle_catalog.as_deref());

    for ev in events.read() {
        match &ev.message {
            ServerMessage::WeaponShotBroadcast(shot) => {
                if shot.muzzle_world.iter().all(|v| v.is_finite())
                    && shot.velocity.iter().all(|v| v.is_finite())
                {
                    let muzzle = DVec3::from_array(shot.muzzle_world);
                    let vel = Vec3::from_array(shot.velocity);
                    let fwd = vel.normalize_or(Vec3::NEG_Z);
                    let is_local_shooter = local_player_id == Some(shot.shooter_entity_id);
                    let skip_local_1p_casing = if is_local_shooter {
                        let local_shot_seq = inf.as_deref().map_or(0, |i| i.shot_seq);
                        phys.consume_local_1p_shell(local_shot_seq, time.elapsed_secs_f64())
                    } else {
                        false
                    };
                    if !skip_local_1p_casing {
                        let up_ref = if fwd.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
                        let right = fwd.cross(up_ref).normalize_or(Vec3::X);
                        let up = right.cross(fwd).normalize_or(Vec3::Y);
                        let eject_origin = sockets.as_deref().and_then(|s| s.get(shot)).map_or_else(
                            || muzzle + (right * 0.18 + fwd * 0.28 - up * 0.24).as_dvec3(),
                            |fx| fx.casing,
                        );
                        let kind = CasingKind::from_weapon_kind(shot.weapon_kind);
                        // Per-shot ejection jitter varies arc height & lateral throw so drop timings
                        // scatter organically (~150-240 ms spread) instead of hitting at identical intervals.
                        let jr = phys.next_casing_signed();
                        let ju = phys.next_casing_signed();
                        let jf = phys.next_casing_signed();
                        let eject_vel = match kind {
                            CasingKind::Rifle545 => {
                                right * (2.05 + jr * 0.65)
                                    + up * (1.35 + ju * 0.58)
                                    + fwd * (0.95 + jf * 0.42)
                            }
                            CasingKind::Rifle762 => {
                                right * (2.25 + jr * 0.70)
                                    + up * (1.50 + ju * 0.62)
                                    + fwd * (1.15 + jf * 0.45)
                            }
                            CasingKind::Sniper338 => {
                                right * (1.65 + jr * 0.50)
                                    + up * (1.15 + ju * 0.48)
                                    + fwd * (0.35 + jf * 0.28)
                            }
                            CasingKind::Pistol9mm => {
                                right * (1.80 + jr * 0.55)
                                    + up * (1.75 + ju * 0.65)
                                    - fwd * (0.35 - jf * 0.30)
                            }
                            CasingKind::Pistol50Ae => {
                                right * (2.15 + jr * 0.60)
                                    + up * (1.95 + ju * 0.68)
                                    - fwd * (0.50 - jf * 0.32)
                            }
                            CasingKind::Shotgun12g => {
                                right * (1.95 + jr * 0.58)
                                    + up * (1.35 + ju * 0.52)
                                    - fwd * (0.45 - jf * 0.30)
                            }
                            _ => {
                                right * (2.35 + jr * 0.65)
                                    + up * (1.45 + ju * 0.58)
                                    + fwd * (0.70 + jf * 0.38)
                            }
                        };
                        let smoke_vel = right * 0.55 + up * 0.38 + fwd * 0.12;
                        let shooter_id = if is_local_shooter {
                            world_state.local_weapon.as_ref().map(|w| w.weapon_id.as_str())
                        } else {
                            world_state.remote_weapon_visuals.get(&shot.shooter_entity_id)
                                .map(|w| w.weapon_id.as_str())
                        };
                        let delay_s = extraction_delay(shooter_id, kind);
                        if delay_s > 0.0 && phys.pending_casings.len() < MAX_SHELL_CASINGS {
                            phys.pending_casings.push(PendingCasing {
                                shooter_entity_id: shot.shooter_entity_id,
                                pos: eject_origin,
                                vel: eject_vel,
                                smoke_vel,
                                kind,
                                suppressed: shot.suppressed,
                                fired_at_s: time.elapsed_secs_f64(),
                                delay_s,
                                predicted: false,
                            });
                        } else {
                            phys.spawn_casing(eject_origin, eject_vel, kind);
                            // Subtle chamber gas puff out of the ejection port on every cycled shot.
                            vfx.push(Particle {
                                pos_world: [eject_origin.x, eject_origin.y, eject_origin.z],
                                vel: smoke_vel.to_array(),
                                size: if kind == CasingKind::Pistol50Ae {
                                    0.058
                                } else {
                                    0.042
                                },
                                grow_rate: 0.22,
                                color_hdr: [0.46, 0.46, 0.44],
                                alpha: if shot.suppressed { 0.42 } else { 0.30 },
                                kind: ParticleKind::Smoke,
                                rot_rad: jr * 6.0,
                                gravity: -0.25,
                                drag: 3.4,
                                age: 0.0,
                                lifetime: 0.26,
                                soft_fade: 0.15,
                            });
                        }
                    }

                    // Spawn client-side tracked bullet(s) for pixel tracers & supersonic/subsonic flyby cues.
                    let ammo = catalog
                        .as_deref()
                        .and_then(|c| c.catalog.as_ref())
                        .and_then(|cat| cat.ammo(shot.ammo_id));
                    let tracer_rgb = ammo.and_then(|a| a.tracer_rgb).map(|[r, g, b]| {
                        [
                            (f32::from(r) / 255.0) * 6.8 + 0.35,
                            (f32::from(g) / 255.0) * 6.8 + 0.35,
                            (f32::from(b) / 255.0) * 6.8 + 0.35,
                        ]
                    });
                    let (drag_coeff, tracer_ignition_m, supersonic, pellet_count, pellet_spread_deg) =
                        ammo.map_or_else(
                            || (0.00145, 12.0, vel.length() > SPEED_OF_SOUND_MPS, 1_u8, 0.0_f32),
                            |a| {
                                (
                                    a.drag_coeff.max(0.0004),
                                    a.tracer_ignition_m,
                                    a.supersonic,
                                    a.pellet_count.clamp(1, 8),
                                    if a.pellet_spread_deg.is_finite() {
                                        a.pellet_spread_deg.clamp(0.0, 25.0)
                                    } else {
                                        0.0
                                    },
                                )
                            },
                        );
                    let speed = vel.length();
                    let caliber_mm = default_caliber_mm(shot.weapon_kind);
                    if pellet_count > 1
                        && pellet_spread_deg > 0.0
                        && speed.is_finite()
                        && speed >= 1.0
                    {
                        let seed = u64::from(shot.shooter_entity_id)
                            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                            ^ muzzle.x.to_bits()
                            ^ muzzle.z.to_bits().rotate_left(17)
                            ^ u64::from(vel.x.to_bits()).rotate_left(31)
                            ^ u64::from(vel.y.to_bits()).rotate_left(7);
                        for (idx, dir) in sector0_weapons::sample_pellet_directions(
                            fwd.as_dvec3(),
                            pellet_count,
                            pellet_spread_deg,
                            seed,
                        )
                        .into_iter()
                        .enumerate()
                        {
                            phys.spawn_bullet(ClientBullet {
                                pos: muzzle,
                                prev_pos: muzzle,
                                vel: dir.as_vec3() * speed,
                                drag_coeff,
                                tracer_rgb,
                                tracer_ignition_m,
                                dist_traveled_m: 0.0,
                                supersonic,
                                caliber_mm,
                                shooter_entity_id: shot.shooter_entity_id,
                                ricochet_glow_s: 0.0,
                                age_s: 0.0,
                                flyby_emitted: idx > 0,
                                carve_seed: 0.0,
                            });
                        }
                    } else {
                        phys.spawn_bullet(ClientBullet {
                            pos: muzzle,
                            prev_pos: muzzle,
                            vel,
                            drag_coeff,
                            tracer_rgb,
                            tracer_ignition_m,
                            dist_traveled_m: 0.0,
                            supersonic,
                            caliber_mm,
                            shooter_entity_id: shot.shooter_entity_id,
                            ricochet_glow_s: 0.0,
                            age_s: 0.0,
                            flyby_emitted: false,
                            carve_seed: 0.0,
                        });
                    }
                }
            }
            ServerMessage::WeaponBulletImpact(imp) => {
                if imp.pos.iter().all(|v| v.is_finite()) {
                    let hit = DVec3::from_array(imp.pos);
                    // Close-range impacts arrive on the same tick before `step_secondary_physics`
                    // advances the bullet; evaluate flyby along `(prev_pos, hit)` BEFORE deletion.
                    let mut pre_flyby: Option<BulletFlybyEvent> = None;
                    for b in &mut phys.bullets {
                        if b.flyby_emitted
                            || local_player_id.is_some_and(|id| id == b.shooter_entity_id)
                        {
                            continue;
                        }
                        if point_segment_dist_sq(hit, b.prev_pos, b.pos) <= 9.0 * 9.0
                            && b.prev_pos.distance(hit) >= 1.2
                        {
                            let (closest_pt, dist2) = closest_point_on_segment(listener, b.prev_pos, hit);
                            let max_r = if b.supersonic { 9.5 } else { 4.8 };
                            if dist2 < f64::from(max_r * max_r) {
                                b.flyby_emitted = true;
                                pre_flyby = Some(BulletFlybyEvent {
                                    pos: closest_pt,
                                    supersonic: b.supersonic && b.vel.length() > SPEED_OF_SOUND_MPS * 0.90,
                                    caliber_mm: b.caliber_mm,
                                    closest_dist_m: dist2.sqrt() as f32,
                                });
                                break;
                            }
                        }
                    }
                    if let Some(fb) = pre_flyby {
                        if !enclosed {
                            let max_r = if fb.supersonic { 9.5 } else { 4.8 };
                            let prox = (1.0 - (fb.closest_dist_m / max_r).clamp(0.0, 1.0)).powf(0.85);
                            let sup = (0.30 + 0.58 * prox) * if fb.supersonic { 1.0 } else { 0.72 };
                            let snap_conc = if fb.supersonic && fb.closest_dist_m < 3.4 {
                                0.16 + 0.22 * prox
                            } else {
                                0.0
                            };
                            phys.record_suppression(sup, snap_conc);
                        }
                        flyby_events.write(fb);
                    }
                    if let Some(carve) = smoke_carve.as_deref_mut() {
                        emit_or_clip_bullet_smoke_carve_at_hit(
                            &phys,
                            &vfx.smoke_clouds,
                            carve,
                            hit,
                        );
                    }
                    let exit = imp
                        .penetrated
                        .then_some(imp.exit_pos)
                        .flatten()
                        .map(DVec3::from_array);
                    phys.terminate_or_penetrate_bullet(
                        hit,
                        exit,
                        imp.material_class,
                    );
                }
            }
            ServerMessage::WeaponBulletBounce(bounce) => {
                if bounce.pos.iter().all(|v| v.is_finite())
                    && bounce.new_vel.iter().all(|v| v.is_finite())
                {
                    let hit = DVec3::from_array(bounce.pos);
                    if let Some(carve) = smoke_carve.as_deref_mut() {
                        emit_or_clip_bullet_smoke_carve_at_hit(
                            &phys,
                            &vfx.smoke_clouds,
                            carve,
                            hit,
                        );
                    }
                    phys.redirect_bullet_ricochet(
                        hit,
                        Vec3::from_array(bounce.new_vel),
                        0,
                    );
                }
            }
            ServerMessage::ProjectileImpact(imp) => {
                if imp.pos.iter().all(|v| v.is_finite())
                    && let Some(carve) = smoke_carve.as_deref_mut()
                {
                    clip_pending_smoke_rays_at_impact(carve, DVec3::from_array(imp.pos));
                }
            }
            ServerMessage::ProjectileSpawn(proj) if proj.motor_burn_s <= 0.0 => {
                if proj.origin.iter().all(|v| v.is_finite()) {
                    let origin = DVec3::from_array(proj.origin);
                    let owner_rec = world_state.vehicles.get(&proj.owner_vehicle_id);
                    // Ignore distant ricochet respawn packets whose origin is far from the firing vehicle.
                    let is_distant_ricochet = owner_rec.is_some_and(|rec| {
                        let vpos = DVec3::from_array(rec.smooth_pos());
                        vpos.is_finite() && origin.distance_squared(vpos) > 14.0 * 14.0
                    });
                    if !is_distant_ricochet {
                        if proj.caliber_mm >= 145.0 {
                            phys.spawn_casing(
                                origin,
                                Vec3::new(0.8, 1.4, 1.1),
                                CasingKind::Artillery152,
                            );
                        } else if proj.caliber_mm >= 100.0 {
                            let jr = phys.next_casing_signed();
                            let ju = phys.next_casing_signed();
                            let jf = phys.next_casing_signed();
                            let (eject_pos, eject_vel) = if let Some(rec) = owner_rec {
                                let turret_q = rec.smooth_hull_quat()
                                    * Quat::from_rotation_y(rec.smooth_turret_yaw_rad());
                                let eject_p = DVec3::from_array(rec.smooth_pos())
                                    + (turret_q * Vec3::new(0.45, 2.35, 1.35)).as_dvec3();
                                let eject_v = turret_q
                                    * Vec3::new(
                                        0.75 + jr * 0.35,
                                        1.65 + ju * 0.40,
                                        1.35 + jf * 0.45,
                                    );
                                (eject_p, eject_v)
                            } else {
                                (
                                    origin,
                                    Vec3::new(
                                        0.65 + jr * 0.35,
                                        1.55 + ju * 0.40,
                                        1.10 + jf * 0.40,
                                    ),
                                )
                            };
                            phys.spawn_casing(eject_pos, eject_vel, CasingKind::Tank120Stub);
                        } else if (11.5..=14.5).contains(&proj.caliber_mm) {
                            let fwd = if proj.velocity.iter().all(|v| v.is_finite()) {
                                Vec3::from_array(proj.velocity).normalize_or(Vec3::NEG_Z)
                            } else {
                                Vec3::NEG_Z
                            };
                            let up_ref = if fwd.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
                            let right = fwd.cross(up_ref).normalize_or(Vec3::X);
                            let up = right.cross(fwd).normalize_or(Vec3::Y);
                            let jr = phys.next_casing_signed();
                            let ju = phys.next_casing_signed();
                            let jf = phys.next_casing_signed();
                            let eject_vel = right * (2.25 + jr * 0.60)
                                + up * (1.25 + ju * 0.45)
                                - fwd * (0.35 - jf * 0.25);
                            phys.spawn_casing(origin, eject_vel, CasingKind::Mg127Brass);
                        }
                    }
                }
            }
            ServerMessage::BlastWaveEvent(bw) => {
                if bw.origin.iter().all(|v| v.is_finite()) && bw.tnt_eq_kg.is_finite() {
                    if matches!(bw.source_kind, 0 | 4 | 5)
                        && let Some(carve) = smoke_carve.as_deref_mut()
                    {
                        let (radius_m, max_age_s) =
                            smoke_carve_blast_params(bw.source_kind, bw.tnt_eq_kg);
                        let seed = phys.next_carve_seed();
                        carve.push_sphere(SmokeCarveSphereEvent {
                            center: [bw.origin[0] as f32, bw.origin[1] as f32, bw.origin[2] as f32],
                            radius_m,
                            max_age_s,
                            flash_glow: 1.0,
                            seed,
                        });
                    }
                    let origin = DVec3::from_array(bw.origin);
                    let dist = listener.distance(origin) as f32;
                    // Align concussion arrival with `audio/ballistics.rs` (`dist < 6 m` instant)
                    // so cotton-ears never triggers ahead of the explosion sound at 6..8 m.
                    let delay = if !dist.is_finite() || dist < 6.0 {
                        0.0
                    } else {
                        (dist / SPEED_OF_SOUND_MPS).clamp(0.0, MAX_ACOUSTIC_DELAY_S)
                    };
                    let eff_tnt = if bw.source_kind == sector0_protocol::messages::BLAST_SOURCE_RATO_LAUNCH {
                        (bw.tnt_eq_kg * 0.12).clamp(0.01, 0.04)
                    } else {
                        bw.tnt_eq_kg.clamp(0.01, 500.0)
                    };
                    if phys.pending_blasts.len() < 32 {
                        // Offset concussion arrival by +25 ms to match Kira's delayed audio buffer so
                        // cotton-ears never triggers a frame ahead of the incoming explosion wave.
                        let blast_delay = if delay > 0.0 { delay + 0.025 } else { 0.0 };
                        phys.pending_blasts.push(PendingBlastWave {
                            origin: bw.origin,
                            dir: bw.dir,
                            directivity: bw.directivity,
                            tnt_eq_kg: eff_tnt,
                            max_radius_m: bw.max_radius_m.clamp(5.0, 250.0),
                            remaining_s: blast_delay,
                            source_kind: bw.source_kind,
                        });
                    }
                    // Java Sector0AudioEngine: delayed positional shrapnel whiz on nearby blasts (6..55 m).
                    if !enclosed
                        && matches!(bw.source_kind, 0 | 4 | 5)
                        && bw.tnt_eq_kg >= 0.05
                        && (6.0..=55.0).contains(&dist)
                        && phys.delayed_ballistics.len() < 32
                    {
                        let origin = DVec3::from_array(bw.origin);
                        let dir = (origin - listener).normalize_or_zero();
                        let emit_pos = listener + dir * f64::from((dist * 0.5).min(6.0));
                        let whiz_delay = (dist / 950.0).clamp(0.0, 1.5);
                        let vol = (0.85 * (1.0 - (dist - 6.0) / 55.0 * 0.45)).clamp(0.35, 0.95);
                        let rate = 0.92 + phys.next_casing_u01() * 0.16;
                        phys.delayed_ballistics.push((
                            whiz_delay,
                            crate::audio::ballistics::BallisticSound {
                                clip: "ballistics/shrapnel_whiz.ogg",
                                pos: emit_pos,
                                max_range_m: 48.0,
                                base_gain: vol,
                                rate,
                                enclosure_01: 0.0,
                                is_local: false,
                            },
                        ));
                    }
                    // 3-layer spatial explosion audio (Near Crack / Mid Boom / Far Tail + synth rumble);
                    // `play_ballistic_audio` applies `dist / 343.0` delay cleanly on the 6-band LPF buses.
                    let var_seed = bw.emitted_tick
                        ^ (bw.origin[0].to_bits() as u32)
                        ^ (bw.origin[2].to_bits() as u32).rotate_left(11);
                    for layer in crate::audio::ballistics::build_explosion_layers(
                        origin,
                        dist,
                        bw.source_kind,
                        bw.tnt_eq_kg,
                        var_seed,
                    ) {
                        // Never drop immediate explosion audio because debris rain filled the queue:
                        // evict the oldest delayed (>0) entry if needed so blasts ALWAYS ring out.
                        if phys.delayed_ballistics.len() >= 128
                            && let Some(idx) = phys
                                .delayed_ballistics
                                .iter()
                                .position(|(rem, _)| *rem > 0.05)
                        {
                            phys.delayed_ballistics.remove(idx);
                        }
                        if phys.delayed_ballistics.len() < 160 {
                            phys.delayed_ballistics.push((0.0, layer));
                        }
                    }
                    // Delayed debris-rain micro-impacts (`0.45..2.4 s` after wave arrival) within 45 m.
                    if matches!(bw.source_kind, 0 | 4 | 5) && dist <= 45.0 {
                        let near_water = columns
                            .as_deref()
                            .zip(blocks.as_deref())
                            .is_some_and(|(cols, blks)| {
                                let bx = origin.x.floor() as i32;
                                let by = origin.y.floor() as i32;
                                let bz = origin.z.floor() as i32;
                                [by, by - 1].into_iter().any(|y| {
                                    cols.block(BlockPos::new(bx, y, bz))
                                        .is_ok_and(|id| blks.state(id).fluid.is_some())
                                })
                            });
                        phys.schedule_debris_rain(
                            origin,
                            listener,
                            dist,
                            bw.tnt_eq_kg,
                            delay,
                            near_water,
                        );
                    }
                }
            }
            ServerMessage::GrenadeEvent(g) if g.event_kind == 4 => {
                if g.pos.iter().all(|v| v.is_finite())
                    && !g.grenade_id.to_ascii_lowercase().contains("smoke")
                    && let Some(carve) = smoke_carve.as_deref_mut()
                {
                    let seed = phys.next_carve_seed();
                    carve.push_sphere(SmokeCarveSphereEvent {
                        center: [g.pos[0] as f32, g.pos[1] as f32, g.pos[2] as f32],
                        radius_m: 3.8,
                        max_age_s: 2.8,
                        flash_glow: 1.0,
                        seed,
                    });
                }
            }
            ServerMessage::BackblastEvent(_) => {
                // Directional backblast cone VFX is handled with surface probing in `vfx_pass`.
            }
            ServerMessage::UavDespawn(d) if d.warhead_detonated => {
                if d.pos.iter().all(|v| v.is_finite()) {
                    let blast_r = resolve_uav_detonation_blast_radius(&world_state, d.uav_id);
                    vfx.spawn_explosion(d.pos, blast_r, Some(&mut lights), Some(&mut decals));
                }
            }
            ServerMessage::UavDropProjectile(drop) if drop.event_kind == 1 || drop.event_kind == 2 => {
                if drop.pos.iter().all(|v| v.is_finite()) {
                    let oid = drop.ordnance_id.to_ascii_lowercase();
                    let blast_r = if oid.contains("tm62") || oid.contains("kz6") {
                        6.8
                    } else if oid.contains("pg7") || oid.contains("og7") {
                        5.2
                    } else {
                        3.8
                    };
                    vfx.spawn_explosion(drop.pos, blast_r, Some(&mut lights), Some(&mut decals));
                }
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn step_secondary_physics(
    time: Res<Time>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    joined: Query<&JoinedGame>,
    player_q: Query<&PhysicsTransform, With<Player>>,
    mut connections: Query<&mut mcrs_minecraft_network::client::ClientConnection>,
    (vehicle_ctrl, vehicle_catalog, inf, sockets, live_muzzle, camera_mode): (
        Res<VehicleControlState>,
        Option<Res<VehicleSpecCatalog>>,
        Option<Res<crate::infantry::state::InfantryControlState>>,
        Option<Res<crate::render::geo_gbuffer::FxSockets>>,
        Option<Res<crate::render::viewmodel_pass::LiveMuzzlePoseShare>>,
        Option<Res<mcrs_minecraft_entity_visual::CameraMode>>,
    ),
    mut world_state: ResMut<Sector0ClientWorldState>,
    mut uav: ResMut<UavControlState>,
    mut phys: ResMut<SecondaryPhysicsState>,
    mut render_cfg: ResMut<Sector0RenderConfig>,
    (mut vfx, mut lights, mut smoke_carve): (
        ResMut<Sector0VfxPool>,
        ResMut<Sector0DynamicLights>,
        Option<ResMut<SmokeCarveQueue>>,
    ),
    (
        mut sound_requests,
        mut spatial_sounds,
        mut flyby_events,
        mut ballistic_sounds,
        mut casing_sounds,
        mut blast_arrivals,
    ): (
        MessageWriter<PlaySoundRequest>,
        MessageWriter<crate::audio::SpatialSound>,
        MessageWriter<BulletFlybyEvent>,
        Option<MessageWriter<crate::audio::ballistics::BallisticSound>>,
        Option<MessageWriter<crate::audio::ballistics::CasingBounceSound>>,
        Option<MessageWriter<BlastWaveArrivalEvent>>,
    ),
    (mut ended, mut owned_concussion): (Option<MessageReader<ConnectionEnded>>, Local<bool>),
) {
    if ended.as_mut().is_some_and(|r| r.read().count() > 0) {
        phys.reset();
        if *owned_concussion {
            render_cfg.concussion_strength = 0.0;
            *owned_concussion = false;
        }
        return;
    }
    let dt = time.delta_secs().clamp(0.0, 0.1);
    let local_player_id = joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());
    let eye_off = inf.as_deref().map_or(0.0, |i| i.smooth_eye_offset_m);
    let listener = active_listener_world_pos(&player_q, &vehicle_ctrl, &world_state, eye_off);

    // 0a. Expire stale grenades (18 s TTL) and integrate falling UAV drops under -9.81 m/s^2 (20 s TTL).
    world_state.advance_grenade_ttls(dt);
    world_state.step_uav_drops(dt);

    // 0b. Step live thrown grenades every frame with swept sub-voxel AABB collision, surface
    // material bounce/rolling physics, glass passthrough, water drag & visual_offset decay.
    let grenade_world = LiveClientGrenadeWorld {
        cols_blks: columns.as_deref().zip(blocks.as_deref()),
    };
    for g in world_state.active_grenades.values_mut() {
        step_client_grenade_core(g, dt, &grenade_world);
    }

    // Sample the current ejection port when the action opens, after player motion.
    let mut ready_casings: Vec<PendingCasing> = Vec::new();
    phys.pending_casings.retain(|pc| {
        let age = if pc.predicted && pc.delay_s > 0.1 && let Some(ctrl) = inf.as_deref() {
            // Holster/switch resets fire_anim_s to 5 seconds. Never eject a
            // previous weapon's shell out of the replacement.
            if ctrl.fire_anim_s >= 2.0 || ctrl.last_reload_state != 0 {
                return false;
            }
            ctrl.fire_anim_s
        } else {
            (time.elapsed_secs_f64() - pc.fired_at_s) as f32
        };
        if age >= pc.delay_s {
            ready_casings.push(pc.clone());
            false
        } else {
            true
        }
    });
    for pc in ready_casings {
        let local = pc.predicted || local_player_id == Some(pc.shooter_entity_id);
        let first = local && camera_mode.as_deref()
            .is_none_or(|m| *m == mcrs_minecraft_entity_visual::CameraMode::FirstPerson);
        let origin = if first {
            live_muzzle.as_deref()
                .and_then(|share| share.0.read().ok().and_then(|g| *g))
                .filter(|(p, d)| p.distance_squared(listener) < 9.0 && d.is_finite())
                .map_or(pc.pos, |(pos, dir)| {
                    let fwd = dir.normalize_or(Vec3::NEG_Z);
                    let axis = if fwd.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
                    let right = fwd.cross(axis).normalize_or(Vec3::X);
                    let up = right.cross(fwd);
                    let port = pos + (right * 0.11 - fwd * 0.34 - up * 0.05).as_dvec3();
                    if (port - listener).dot(fwd.as_dvec3()) < 0.22 {
                        listener + (fwd * 0.28 + right * 0.14 - up * 0.10).as_dvec3()
                    } else {
                        port
                    }
                })
        } else {
            sockets.as_deref()
                .and_then(|s| s.get_near(pc.shooter_entity_id, if local { listener } else { pc.pos }))
                .map_or(pc.pos, |fx| fx.casing)
        };
        phys.spawn_casing(origin, pc.vel, pc.kind);
        vfx.push(Particle {
            pos_world: [origin.x, origin.y, origin.z],
            vel: pc.smoke_vel.to_array(),
            size: if matches!(pc.kind, CasingKind::Pistol50Ae | CasingKind::Sniper338) {
                0.058
            } else {
                0.042
            },
            grow_rate: 0.22,
            color_hdr: [0.46, 0.46, 0.44],
            alpha: if pc.suppressed { 0.42 } else { 0.30 },
            kind: ParticleKind::Smoke,
            rot_rad: 0.4,
            gravity: -0.25,
            drag: 3.4,
            age: 0.0,
            lifetime: 0.26,
            soft_fade: 0.15,
        });
    }

    // 1. Step shell casings (`gravity = 9.81 m/s^2`, quaternion tumble, surface-aware ground bounce & 3D audio).
    use crate::audio::ballistics::{CasingBounceSound, CasingSurface, casing_surface_band};
    let mut bounced_sounds: Vec<(CasingKind, DVec3, f32, f32, CasingSurface)> = Vec::new();
    let cols_blks = columns.as_deref().zip(blocks.as_deref());
    phys.casings.retain_mut(|c| {
        c.age_s += dt;
        if c.age_s > 15.0 {
            return false;
        }
        if c.resting {
            return true;
        }
        c.vel.y -= 9.81 * dt;
        let ang_step = Quat::from_scaled_axis(c.ang_vel * dt);
        c.rot = (ang_step * c.rot).normalize();
        let next = c.pos + (c.vel * dt).as_dvec3();
        // (hit_solid, restitution, surface_gain, surface_pitch, surface_kind)
        let surface_hit = cols_blks.and_then(|(cols, blks)| {
            let bp = BlockPos::new(
                next.x.floor() as i32,
                next.y.floor() as i32,
                next.z.floor() as i32,
            );
            let id = cols.block(bp).ok()?;
            let st = blks.state(id);
            if st.fluid.is_some() {
                return Some((false, 0.0_f32, 0.0_f32, 1.0_f32, CasingSurface::DirtSoft));
            }
            let f = st.flags;
            if f.contains(BlockStateFlags::IS_AIR) || !f.contains(BlockStateFlags::IS_SOLID_RENDER) {
                return None;
            }
            let name = blks
                .owner(id)
                .map_or("", |o| o.identifier.path());
            let (rest, gain, pitch, surf) = if name.contains("grass")
                || name.contains("dirt")
                || name.contains("sand")
                || name.contains("snow")
                || name.contains("mud")
                || name.contains("wool")
                || name.contains("carpet")
                || name.contains("moss")
                || name.contains("leaves")
                || name.contains("hay")
            {
                (0.18, 0.14, 0.78, CasingSurface::DirtSoft)
            } else if name.contains("wood")
                || name.contains("plank")
                || name.contains("log")
                || name.contains("oak")
                || name.contains("spruce")
                || name.contains("birch")
                || name.contains("fence")
            {
                (0.32, 0.34, 0.90, CasingSurface::Wood)
            } else if name.contains("iron")
                || name.contains("metal")
                || name.contains("copper")
                || name.contains("anvil")
                || name.contains("rail")
            {
                (0.50, 0.62, 1.08, CasingSurface::Metal)
            } else {
                // Stone, concrete, brick, asphalt, deepslate, tile.
                (0.42, 0.48, 1.00, CasingSurface::Stone)
            };
            Some((true, rest, gain, pitch, surf))
        });
        if let Some((is_solid, rest, surf_gain, surf_pitch, surf_kind)) = surface_hit
            && c.vel.y < 0.0
        {
            if !is_solid {
                // Splashed into water — sink quietly without metallic clink.
                c.vel *= 0.25;
                c.bounces = 3;
                c.resting = true;
                return false;
            }
            if c.vel.y.abs() < 0.45 || c.bounces >= 2 {
                c.vel = Vec3::ZERO;
                c.ang_vel = Vec3::ZERO;
                c.pos.y = next.y.floor() + 1.015;
                c.resting = true;
            } else {
                let impact_speed = c.vel.y.abs();
                let eff_rest = (rest * c.kind.restitution_scale()).clamp(0.08, 0.55);
                c.vel.y = impact_speed * eff_rest;
                c.vel.x *= 0.56 + eff_rest * 0.20;
                c.vel.z *= 0.56 + eff_rest * 0.20;
                c.ang_vel *= 0.55;
                c.bounces += 1;
                let is_heavy_shell =
                    matches!(c.kind, CasingKind::Artillery152 | CasingKind::Tank120Stub);
                if (c.bounces == 1 || is_heavy_shell) && surf_gain > 0.02 {
                    let (gain_out, pitch_out) = match c.kind {
                        CasingKind::Artillery152 => {
                            // Match Java ShellCasingPool 152mm brass casing bounce volume & pitch.
                            ((0.45 + impact_speed * 0.12).clamp(0.45, 1.0), 1.0)
                        }
                        CasingKind::Tank120Stub => {
                            ((0.38 + impact_speed * 0.11).clamp(0.38, 0.92), surf_pitch)
                        }
                        CasingKind::Mg127Brass => {
                            let speed_scale = (impact_speed / 3.4).clamp(0.55, 1.25);
                            ((surf_gain * 1.18 * speed_scale).clamp(0.08, 0.95), surf_pitch)
                        }
                        _ => {
                            let speed_scale = (impact_speed / 3.8).clamp(0.45, 1.20);
                            (surf_gain * speed_scale, surf_pitch)
                        }
                    };
                    bounced_sounds.push((c.kind, c.pos, gain_out, pitch_out, surf_kind));
                }
            }
        } else {
            c.pos = next;
        }
        true
    });
    for (kind, pos, gain_base, pitch_base, surf_kind) in bounced_sounds.into_iter().take(4) {
        let max_aud_sq = match kind {
            CasingKind::Artillery152 | CasingKind::Tank120Stub => f64::INFINITY,
            CasingKind::Mg127Brass => 22.0 * 22.0,
            _ => 14.0 * 14.0,
        };
        if pos.distance_squared(listener) > max_aud_sq {
            continue;
        }
        let clip = kind.bounce_clip(&mut phys.casing_sequence);
        let is_plastic = kind == CasingKind::Shotgun12g;
        let surface_band = casing_surface_band(surf_kind, is_plastic) as u8;
        let (gain_final, rate_final) = if kind == CasingKind::Artillery152 {
            (gain_base.clamp(0.45, 1.0), 0.94 + phys.next_casing_u01() * 0.14)
        } else if kind == CasingKind::Tank120Stub {
            (
                gain_base.clamp(0.38, 0.92),
                (kind.pitch_scale() * (0.94 + phys.next_casing_u01() * 0.14)).clamp(0.95, 1.32),
            )
        } else if is_plastic {
            let gain_jit = 0.84 + phys.next_casing_u01() * 0.28;
            (
                (gain_base * gain_jit).clamp(0.04, 0.85),
                0.72 + phys.next_casing_u01() * 0.12,
            )
        } else {
            let gain_jit = 0.84 + phys.next_casing_u01() * 0.30;
            let rate_jit = 0.90 + phys.next_casing_u01() * 0.22;
            (
                (gain_base * gain_jit).clamp(0.04, 1.0),
                (pitch_base * kind.pitch_scale() * rate_jit).clamp(0.60, 1.45),
            )
        };
        if let Some(cw) = casing_sounds.as_mut() {
            cw.write(CasingBounceSound {
                clip,
                pos,
                gain: gain_final,
                rate: rate_final,
                surface_band,
            });
        } else {
            spatial_sounds.write(crate::audio::SpatialSound {
                npc_fall: None,
                clip: clip.into(),
                pos,
                gain: gain_final,
                rate: rate_final,
            });
        }
    }

    // 1b. Step client-side small-arms bullets (ballistic arc + ricochet glow + flyby cue + smoke carving).
    let mut pending_flybys: Vec<BulletFlybyEvent> = Vec::new();
    let mut bullet_carve_rays: Vec<(DVec3, DVec3, f32, f32, f32, f32)> = Vec::new();
    let smoke_clouds = &vfx.smoke_clouds;
    phys.bullets.retain_mut(|b| {
        b.age_s += dt;
        if b.age_s > 2.6 || b.dist_traveled_m > 550.0 {
            return false;
        }
        b.ricochet_glow_s = (b.ricochet_glow_s - dt).max(0.0);
        b.prev_pos = b.pos;
        let speed = b.vel.length();
        if speed < 15.0 {
            return false;
        }
        let drag_scale = (1.0 - b.drag_coeff * speed * dt).clamp(0.25, 1.0);
        b.vel *= drag_scale;
        b.vel.y -= 9.81 * dt;
        let step_vec = b.vel * dt;
        b.pos += step_vec.as_dvec3();
        b.dist_traveled_m += step_vec.length();

        let wall_hit = columns
            .as_deref()
            .zip(blocks.as_deref())
            .and_then(|(cols, blks)| clip_ray_to_solid_voxel(cols, blks, b.prev_pos, b.pos));
        let seg_end = wall_hit.unwrap_or(b.pos);

        // Emit one flyby event when another shooter's round whips near the listener's head.
        let is_own = local_player_id.is_some_and(|id| id == b.shooter_entity_id);
        if !is_own && !b.flyby_emitted && b.dist_traveled_m > 1.0 {
            let (closest_pt, dist2) = closest_point_on_segment(listener, b.prev_pos, seg_end);
            let max_r = if b.supersonic { 9.5 } else { 4.8 };
            if dist2 < f64::from(max_r * max_r) {
                b.flyby_emitted = true;
                pending_flybys.push(BulletFlybyEvent {
                    pos: closest_pt,
                    supersonic: b.supersonic && b.vel.length() > SPEED_OF_SOUND_MPS * 0.90,
                    caliber_mm: b.caliber_mm,
                    closest_dist_m: dist2.sqrt() as f32,
                });
            }
        }

        // Feed GPU smoke-carve tunnel ONLY when the bullet segment intersects an active smoke
        // cloud bounding sphere (padded by 2*r_cut), reusing `b.carve_seed` so multi-frame
        // traversal merges into ONE ray instead of evicting other tunnels.
        let is_secondary_pellet = b.caliber_mm >= 18.0 && b.flyby_emitted && b.age_s <= 0.15;
        if !is_secondary_pellet && b.prev_pos.distance_squared(seg_end) >= 0.04 {
            let (radius_m, max_age_s, flash_strength) =
                smoke_carve_ray_params(b.caliber_mm, false);
            if segment_intersects_any_smoke_cloud(smoke_clouds, b.prev_pos, seg_end, radius_m) {
                bullet_carve_rays.push((
                    b.prev_pos,
                    seg_end,
                    radius_m,
                    max_age_s,
                    flash_strength,
                    b.carve_seed,
                ));
            }
        }

        // Cull if the predicted bullet enters solid terrain (impact packet may lag by 1 tick).
        if let Some(wh) = wall_hit
            && (b.age_s > 0.035 || b.prev_pos.distance_squared(wh) >= 0.25)
        {
            return false;
        }
        true
    });
    if let Some(carve) = smoke_carve.as_deref_mut() {
        for (p0, p1, radius_m, max_age_s, flash_strength, seed) in bullet_carve_rays {
            push_or_extend_smoke_carve_ray(
                carve,
                p0,
                p1,
                radius_m,
                max_age_s,
                flash_strength,
                seed,
            );
        }
    }
    let enclosed =
        is_enclosed_vehicle_seat(&vehicle_ctrl, &world_state, vehicle_catalog.as_deref());
    for ev in pending_flybys {
        if !enclosed {
            let max_r = if ev.supersonic { 9.5 } else { 4.8 };
            let prox = (1.0 - (ev.closest_dist_m / max_r).clamp(0.0, 1.0)).powf(0.85);
            let sup = (0.30 + 0.58 * prox) * if ev.supersonic { 1.0 } else { 0.72 };
            let snap_conc = if ev.supersonic && ev.closest_dist_m < 3.4 {
                0.16 + 0.22 * prox
            } else {
                0.0
            };
            phys.record_suppression(sup, snap_conc);
        }
        flyby_events.write(ev);
    }
    if enclosed {
        phys.suppression_01 = 0.0;
        phys.hit_shock_01 *= (-2.5 * dt).exp();
    } else {
        phys.suppression_01 *= (-0.52 * dt).exp();
        if phys.suppression_01 < 0.004 {
            phys.suppression_01 = 0.0;
        }
        phys.hit_shock_01 *= (-0.38 * dt).exp();
        if phys.hit_shock_01 < 0.004 {
            phys.hit_shock_01 = 0.0;
        }
    }
    let mut ready_sounds: Vec<String> = Vec::new();
    phys.delayed_sounds.retain_mut(|entry| {
        entry.remaining_s -= dt;
        if entry.remaining_s <= 0.0 {
            ready_sounds.push(entry.relative_path.clone());
            false
        } else {
            true
        }
    });
    for path in ready_sounds {
        sound_requests.write(PlaySoundRequest {
            relative_path: path,
        });
    }
    let mut ready_ballistics: Vec<crate::audio::ballistics::BallisticSound> = Vec::new();
    phys.delayed_ballistics.retain_mut(|(rem, msg)| {
        *rem -= dt;
        if *rem <= 0.0 {
            ready_ballistics.push(*msg);
            false
        } else {
            true
        }
    });
    if let Some(bw) = ballistic_sounds.as_mut() {
        for msg in ready_ballistics {
            bw.write(msg);
        }
    }

    // 3. Process arriving blast waves -> Hopkinson-Cranz concussion + 1P arrival event + UAV auto-detach.
    let (shock_hit, detach_hit, arrived_blasts) =
        advance_pending_blasts(&mut phys.pending_blasts, listener, enclosed, dt);
    if let Some(bw_out) = blast_arrivals.as_mut() {
        for ev in arrived_blasts {
            bw_out.write(ev);
        }
    }
    if enclosed {
        phys.concussion_peak = 0.0;
        phys.concussion_duration_s = 0.0;
        phys.concussion_remaining_s = 0.0;
        phys.concussion_trauma = 0.0;
        phys.audio_concussion_delay_s = 0.0;
        if *owned_concussion {
            render_cfg.concussion_strength = 0.0;
            *owned_concussion = false;
        }
    } else if shock_hit > 0.1 {
        let new_peak = phys.concussion_trauma.max(shock_hit).min(1.0);
        // Realistic blast concussion duration (4.5 s mild .. 15.0 s severe), matching Java ConcussionController.
        let new_dur = (4.5 + new_peak * 10.5).clamp(4.5, 15.0);
        phys.concussion_peak = new_peak;
        phys.concussion_duration_s = phys.concussion_duration_s.max(new_dur);
        phys.concussion_remaining_s = phys.concussion_remaining_s.max(new_dur);
        phys.concussion_trauma = new_peak;
        // Let the full first 650 ms of the arriving explosion crack/boom (including heavy Shahed /
        // artillery shockwave attacks) ring out unmuffled before cotton-ears ducking closes in.
        phys.audio_concussion_delay_s = phys.audio_concussion_delay_s.max(0.65);
        // Only a fresh severe warhead explosion (never MLRS backblast or stale trauma latch) kicks UAV feed.
        if detach_hit >= 0.45 && uav.is_live_feed() {
            if let Some(uid) = uav.live_feed_uav_id
                && let Some(mut conn) = connections.iter_mut().next()
            {
                let _ = crate::protocol_bridge::send_sector0_client_message(
                    &mut conn,
                    &sector0_protocol::ClientMessage::UavCameraSwitch(
                        sector0_protocol::messages::UavCameraSwitchMsg {
                            action: 1,
                            uav_id: uid,
                        },
                    ),
                );
            }
            uav.detach_feed();
        }
    }
    phys.audio_concussion_delay_s = (phys.audio_concussion_delay_s - dt).max(0.0);
    if phys.concussion_remaining_s > 0.0 && phys.concussion_duration_s > 0.01 {
        phys.concussion_remaining_s = (phys.concussion_remaining_s - dt).max(0.0);
        let frac = (phys.concussion_remaining_s / phys.concussion_duration_s).clamp(0.0, 1.0);
        phys.concussion_trauma = phys.concussion_peak * frac * (0.45 + 0.55 * frac);
        if phys.concussion_remaining_s <= 0.0 {
            phys.concussion_peak = 0.0;
            phys.concussion_duration_s = 0.0;
            phys.concussion_trauma = 0.0;
        }
        render_cfg.concussion_strength = phys.concussion_trauma;
        *owned_concussion = phys.concussion_trauma > 0.0;
    } else if phys.concussion_trauma > 0.0 {
        phys.concussion_trauma = (phys.concussion_trauma - dt * 0.08).max(0.0);
        render_cfg.concussion_strength = phys.concussion_trauma;
        *owned_concussion = true;
    } else if *owned_concussion {
        render_cfg.concussion_strength = 0.0;
        *owned_concussion = false;
    }

    // 4. Integrate client-predicted vehicle projectiles (trapezoidal thrust + drag + 9.81 m/s^2
    // gravity, matching Java `ProjectileVisuals`) and trigger shell whistle & supersonic crack cues.
    world_state.projectiles.retain(|_, p| p.age_s < p.max_age_s);
    for proj in world_state.projectiles.values_mut() {
        proj.prev_pos = proj.pos;
        if dt > 0.0 {
            let v0 = Vec3::from_array(proj.vel);
            let speed0 = v0.length();
            let mut acc = Vec3::new(0.0, -9.81, 0.0);
            if speed0 > 1e-3
                && proj.motor_burn_s > 0.0
                && proj.age_s < proj.motor_burn_s
                && proj.motor_accel_mps2 > 0.0
            {
                acc += (v0 / speed0) * proj.motor_accel_mps2;
            }
            // Match server `sector0_ballistics::projectile` semi-implicit drag so long artillery
            // arcs stay aligned with server impacts instead of diverging under explicit Euler drag.
            let mut v1 = v0 + acc * dt;
            if proj.drag_coeff > 0.0 {
                let spd = v1.length();
                if spd > 1e-3 {
                    v1 /= 1.0 + proj.drag_coeff * spd * dt;
                }
            }
            let avg_v = (v0 + v1) * 0.5;
            proj.pos[0] += f64::from(avg_v.x * dt);
            proj.pos[1] += f64::from(avg_v.y * dt);
            proj.pos[2] += f64::from(avg_v.z * dt);
            proj.vel = v1.to_array();
        }
        proj.age_s += dt;
        let prev_p = DVec3::from_array(proj.prev_pos);
        let ppos = DVec3::from_array(proj.pos);
        if dt > 0.0
            && let Some(carve) = smoke_carve.as_deref_mut()
        {
            let seg_end = columns
                .as_deref()
                .zip(blocks.as_deref())
                .and_then(|(cols, blks)| clip_ray_to_solid_voxel(cols, blks, prev_p, ppos))
                .unwrap_or(ppos);
            if prev_p.distance_squared(seg_end) >= 0.04 {
                let is_rocket = proj.motor_burn_s > 0.0;
                let (radius_m, max_age_s, flash_strength) =
                    smoke_carve_ray_params(proj.caliber_mm, is_rocket);
                if segment_intersects_any_smoke_cloud(&vfx.smoke_clouds, prev_p, seg_end, radius_m)
                {
                    let seed = encode_carve_id_seed(proj.projectile_id, true);
                    push_or_extend_smoke_carve_ray(
                        carve,
                        prev_p,
                        seg_end,
                        radius_m,
                        max_age_s,
                        flash_strength,
                        seed,
                    );
                }
            }
        }
        let (closest_pt, dist2) = closest_point_on_segment(listener, prev_p, ppos);
        let dist = dist2.sqrt() as f32;
        let speed = Vec3::from_array(proj.vel).length();
        let own_vehicle = vehicle_ctrl
            .seated_vehicle_id
            .is_some_and(|vid| vid == proj.owner_vehicle_id);
        let motor_burning = proj.motor_burn_s > 0.0 && proj.age_s <= proj.motor_burn_s;
        if !own_vehicle && !proj.crack_played && proj.caliber_mm >= 40.0 && speed > SPEED_OF_SOUND_MPS && dist < 10.0 {
            proj.crack_played = true;
            // Shift emit point rearward along Mach cone (Java SupersonicCrackSolver).
            let seg = ppos - prev_p;
            let seg_len = seg.length();
            let emit_pt = if seg_len > 1e-4 {
                let mach = (speed / SPEED_OF_SOUND_MPS).max(1.05);
                let back = (f64::from(dist) / f64::from((mach * mach - 1.0).max(0.25).sqrt()))
                    .min(seg_len);
                closest_pt - (seg / seg_len) * back
            } else {
                closest_pt
            };
            flyby_events.write(BulletFlybyEvent {
                pos: emit_pt,
                supersonic: true,
                caliber_mm: proj.caliber_mm,
                closest_dist_m: dist,
            });
        }
        if !own_vehicle
            && !proj.flyby_played
            && motor_burning
            && proj.age_s >= 0.20
            && dist <= 72.0
        {
            proj.flyby_played = true;
            if let Some(bw) = ballistic_sounds.as_mut() {
                bw.write(crate::audio::ballistics::BallisticSound {
                    clip: "mlrs/rocket_flyby.ogg",
                    pos: ppos,
                    max_range_m: 96.0,
                    base_gain: 1.05,
                    rate: 0.96 + phys.next_casing_u01() * 0.08,
                    enclosure_01: 0.0,
                    is_local: false,
                });
            }
        }
        if !own_vehicle
            && !proj.whistle_played
            && !motor_burning
            && proj.caliber_mm >= 145.0
            && proj.vel[1] < -25.0
            && dist <= 90.0
        {
            proj.whistle_played = true;
            if let Some(bw) = ballistic_sounds.as_mut() {
                bw.write(crate::audio::ballistics::BallisticSound {
                    clip: "artillery/shell_whistle.ogg",
                    pos: ppos,
                    max_range_m: 110.0,
                    base_gain: 1.10,
                    rate: 0.96 + phys.next_casing_u01() * 0.08,
                    enclosure_01: 0.0,
                    is_local: false,
                });
            }
        }
    }

    // 5. Render active fuel-fire patches via Slice 1 VFX & steady warm fire lights (no 5.5 Hz strobe).
    phys.fuel_fire_vfx_accum_s += dt;
    if phys.fuel_fire_vfx_accum_s >= 0.14 && !world_state.fuel_fire_patches.is_empty() {
        phys.fuel_fire_vfx_accum_s = 0.0;
        let tick_seed = (time.elapsed_secs() * 19.0) as u32;
        for (idx, patch) in world_state.fuel_fire_patches.iter().take(8).enumerate() {
            if !patch.pos.iter().all(|v| v.is_finite()) {
                continue;
            }
            let h = tick_seed
                .wrapping_mul(747796405)
                .wrapping_add((idx as u32).wrapping_mul(2891336453))
                ^ (patch.pos[0].to_bits() as u32);
            let h2 = h.wrapping_mul(277803737).rotate_left(11);
            let u1 = (h & 0xFFFF) as f32 / 65535.0;
            let u2 = ((h >> 16) & 0xFFFF) as f32 / 65535.0;
            let u3 = (h2 & 0xFFFF) as f32 / 65535.0;
            let jx = f64::from((u1 - 0.5) * patch.radius_m.clamp(0.4, 2.0) * 0.45);
            let jz = f64::from((u2 - 0.5) * patch.radius_m.clamp(0.4, 2.0) * 0.45);
            vfx.push(Particle {
                pos_world: [patch.pos[0] + jx, patch.pos[1] + 0.25, patch.pos[2] + jz],
                vel: [(u1 - 0.5) * 0.45, 0.95 + u3 * 0.65, (u2 - 0.5) * 0.45],
                size: patch.radius_m.clamp(0.4, 2.5) * (0.44 + 0.24 * u3),
                grow_rate: 0.45,
                color_hdr: [2.8, 1.05, 0.20],
                alpha: 0.78,
                kind: ParticleKind::Fireball,
                rot_rad: u3 * std::f32::consts::TAU,
                gravity: -0.35,
                drag: 1.6,
                age: 0.0,
                lifetime: 0.68,
                soft_fade: 0.9,
            });
            // Smooth overlapping TTL (0.52 s) prevents 93% sawtooth light strobing inside blast smoke.
            lights.push_transient(
                DynamicLightInput::point(
                    [patch.pos[0], patch.pos[1] + 0.8, patch.pos[2]],
                    patch.radius_m.clamp(3.0, 10.0) * 2.2,
                    [1.0, 0.46, 0.14],
                    1.35 + 0.25 * u1,
                ),
                0.52,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn casing_audio_uses_all_samples_without_back_to_back_repeats() {
        for kind in [CasingKind::Rifle545, CasingKind::Rifle556] {
            let mut cursor = 0;
            let takes: Vec<_> = (0..25).map(|_| kind.bounce_sound(&mut cursor)).collect();
            assert!(takes.windows(2).all(|pair| pair[0] != pair[1]));
            assert_eq!(
                takes.iter().collect::<std::collections::HashSet<_>>().len(),
                3
            );
        }
    }

    #[test]
    fn acoustic_delay_follows_speed_of_sound_with_8m_near_threshold() {
        assert_eq!(compute_acoustic_delay_s(5.0), 0.0);
        assert!((compute_acoustic_delay_s(343.0) - 1.0).abs() < 0.001);
        assert_eq!(compute_acoustic_delay_s(5000.0), MAX_ACOUSTIC_DELAY_S);
    }

    #[test]
    fn blast_overpressure_and_concussion_scale_and_attenuate_in_armor() {
        let close_kpa = compute_overpressure_kpa(8.0, 6.0);
        let far_kpa = compute_overpressure_kpa(8.0, 80.0);
        assert!(close_kpa > far_kpa);
        let open = overpressure_to_concussion(close_kpa, false);
        let armor = overpressure_to_concussion(close_kpa, true);
        assert_eq!(armor, 0.0);
        assert!(open >= 0.45);
    }

    #[test]
    fn shell_casing_pool_enforces_256_cap() {
        let mut st = SecondaryPhysicsState::default();
        for i in 0..300 {
            st.spawn_casing(
                DVec3::new(i as f64, 0.0, 0.0),
                Vec3::new(1.0, 2.0, 0.0),
                CasingKind::Rifle545,
            );
        }
        assert_eq!(st.casings.len(), MAX_SHELL_CASINGS);
    }

    #[test]
    fn casing_kind_maps_every_infantry_weapon_class() {
        assert_eq!(CasingKind::from_weapon_kind(0), CasingKind::Rifle545);
        assert_eq!(CasingKind::from_weapon_kind(1), CasingKind::Rifle556);
        assert_eq!(CasingKind::from_weapon_kind(2), CasingKind::Sniper338);
        assert_eq!(CasingKind::from_weapon_kind(3), CasingKind::Rifle762);
        assert_eq!(CasingKind::from_weapon_kind(4), CasingKind::Pistol9mm);
        assert_eq!(CasingKind::from_weapon_kind(5), CasingKind::Pistol50Ae);
    }

    #[test]
    fn client_bullet_tracks_ricochet_and_terminates_on_impact() {
        let mut st = SecondaryPhysicsState::default();
        st.spawn_bullet(ClientBullet {
            pos: DVec3::new(0.0, 2.0, 20.0),
            prev_pos: DVec3::new(0.0, 2.0, 10.0),
            vel: Vec3::new(0.0, 0.0, 880.0),
            drag_coeff: 0.0015,
            tracer_rgb: Some([1.8, 6.8, 2.8]),
            tracer_ignition_m: 12.0,
            dist_traveled_m: 20.0,
            supersonic: true,
            caliber_mm: 5.45,
            shooter_entity_id: 7,
            ricochet_glow_s: 0.0,
            age_s: 0.02,
            flyby_emitted: false,
            carve_seed: 0.0,
        });
        st.redirect_bullet_ricochet(DVec3::new(0.0, 2.0, 18.0), Vec3::new(160.0, 90.0, -120.0), 7);
        assert_eq!(st.bullets.len(), 1);
        assert!(st.bullets[0].ricochet_glow_s > 0.2);
        assert!(st.bullets[0].vel.x > 100.0);

        st.terminate_or_penetrate_bullet(DVec3::new(0.0, 2.0, 18.0), None, 5);
        assert!(st.bullets.is_empty());
    }

    #[test]
    fn closest_point_on_segment_measures_perpendicular_pass() {
        let (pt, d2) = closest_point_on_segment(
            DVec3::new(2.0, 0.0, 5.0),
            DVec3::new(0.0, 0.0, 0.0),
            DVec3::new(0.0, 0.0, 10.0),
        );
        assert!((pt.z - 5.0).abs() < 1e-6);
        assert!((d2.sqrt() - 2.0).abs() < 1e-6);
    }

    #[test]
    fn blast_wave_arrival_event_emits_after_speed_of_sound_delay() {
        let listener = DVec3::new(0.0, 64.0, 0.0);
        let origin = [34.3, 64.0, 0.0]; // 34.3 m -> 0.10 s acoustic delay
        let delay = compute_acoustic_delay_s(34.3);
        assert!((delay - 0.10).abs() < 1e-4);

        let mut pending = vec![PendingBlastWave {
            origin,
            dir: [0.0, 1.0, 0.0],
            directivity: 0.0,
            tnt_eq_kg: 10.0,
            max_radius_m: 120.0,
            remaining_s: delay,
            source_kind: sector0_protocol::messages::BLAST_SOURCE_EXPLOSION,
        }];
        // Halfway through acoustic transit: no arrival event yet.
        let (shock_mid, detach_mid, arrived_mid) =
            advance_pending_blasts(&mut pending, listener, false, 0.05);
        assert_eq!(shock_mid, 0.0);
        assert_eq!(detach_mid, 0.0);
        assert!(arrived_mid.is_empty());
        assert_eq!(pending.len(), 1);

        // Acoustic wave arrives at `t = 0.10 s`.
        let (shock_arr, detach_arr, arrived) =
            advance_pending_blasts(&mut pending, listener, false, 0.055);
        assert!(pending.is_empty());
        assert_eq!(arrived.len(), 1);
        assert_eq!(arrived[0].origin, origin);
        assert!(arrived[0].kpa > 1.0 && arrived[0].kpa.is_finite());
        assert!(arrived[0].concussion > 0.1 && (arrived[0].concussion - shock_arr).abs() < 1e-6);
        assert!((detach_arr - shock_arr).abs() < 1e-6);
        assert!((arrived[0].tnt_eq_kg - 10.0).abs() < 1e-6);

        // MLRS backblast nearby must never produce UAV force-detach impulse.
        let mut bb_pending = vec![PendingBlastWave {
            origin: [6.0, 0.0, 0.0],
            dir: [-1.0, 0.0, 0.0],
            directivity: 0.85,
            tnt_eq_kg: 0.40,
            max_radius_m: 60.0,
            remaining_s: 0.0,
            source_kind: sector0_protocol::messages::BLAST_SOURCE_BACKBLAST,
        }];
        let (bb_shock, bb_detach, _) =
            advance_pending_blasts(&mut bb_pending, DVec3::ZERO, false, 0.05);
        assert_eq!(bb_detach, 0.0, "MLRS backblast must never detach UAV feed");
        assert!(bb_shock <= 0.28, "MLRS backblast concussion must stay mild");
    }

    #[test]
    fn debris_rain_schedules_four_to_ten_verified_micro_impacts_within_45m() {
        let mut st = SecondaryPhysicsState::default();
        st.schedule_debris_rain(
            DVec3::new(12.0, 64.0, 0.0),
            DVec3::new(0.0, 65.6, 0.0),
            12.0,
            4.0,
            0.035,
            false,
        );
        assert!((4..=10).contains(&st.delayed_ballistics.len()));
        for &(delay_s, ref sound) in &st.delayed_ballistics {
            assert!(delay_s >= 0.05 && delay_s <= 3.0);
            assert!(sound.base_gain > 0.0 && sound.base_gain <= 0.60);
            assert!(sound.pos.is_finite());
        }
        // Beyond 45 m: no debris rain scheduled.
        let before = st.delayed_ballistics.len();
        st.schedule_debris_rain(
            DVec3::new(60.0, 64.0, 0.0),
            DVec3::new(0.0, 65.6, 0.0),
            60.0,
            4.0,
            0.17,
            false,
        );
        assert_eq!(st.delayed_ballistics.len(), before);
    }

    #[derive(Clone, Copy)]
    enum MockVoxel {
        Solid(GrenadeSurfaceMaterial),
        Glass,
        Water,
    }

    struct MockGrenadeWorld {
        blocks: std::collections::HashMap<[i32; 3], MockVoxel>,
    }

    impl ClientGrenadeWorld for MockGrenadeWorld {
        fn is_water(&self, pos: DVec3) -> bool {
            let key = [
                pos.x.floor() as i32,
                pos.y.floor() as i32,
                pos.z.floor() as i32,
            ];
            matches!(self.blocks.get(&key), Some(MockVoxel::Water))
        }

        fn sweep_surface(
            &self,
            origin: DVec3,
            dir: DVec3,
            max_dist: f64,
        ) -> Option<ClientBounceHit> {
            let r = DVec3::splat(GRENADE_RADIUS_M);
            let mut best: Option<ClientBounceHit> = None;
            for (&[x, y, z], &kind) in &self.blocks {
                let MockVoxel::Solid(mat) = kind else {
                    // Glass & water are non-solid to swept grenade collision.
                    continue;
                };
                let cell = DVec3::new(f64::from(x), f64::from(y), f64::from(z));
                let bmin = cell - r;
                let bmax = cell + DVec3::ONE + r;
                if let Some((t, n)) = ray_aabb_hit_with_normal(origin, dir, bmin, bmax, max_dist)
                    && best.as_ref().is_none_or(|b| t < b.dist)
                {
                    best = Some(ClientBounceHit {
                        dist: t,
                        normal: n,
                        material: mat,
                    });
                }
            }
            best
        }
    }

    fn mk_test_grenade(id: u32, grenade_id: &str, pos: [f64; 3], vel: [f32; 3]) -> ClientActiveGrenade {
        ClientActiveGrenade::from_msg(
            sector0_protocol::messages::GrenadeEventMsg {
                grenade_entity_id: id,
                thrower_entity_id: 1,
                grenade_id: grenade_id.to_owned(),
                event_kind: 2,
                pos,
                vel,
                normal: [0.0, 1.0, 0.0],
                remaining_fuze_s: 3.5,
            },
            0,
            false,
        )
    }

    #[test]
    fn grenade_swept_aabb_rebounds_horizontally_off_vertical_wall_without_roof_teleport() {
        let mut blocks = std::collections::HashMap::new();
        for z in 0..=8 {
            blocks.insert([0, 0, z], MockVoxel::Solid(GrenadeSurfaceMaterial::HARD));
        }
        // Vertical 3-block-tall stone wall at z = 5.
        for y in 1..=3 {
            blocks.insert([0, y, 5], MockVoxel::Solid(GrenadeSurfaceMaterial::HARD));
        }
        let world = MockGrenadeWorld { blocks };

        // Negative vel.y used to trigger the whole-block floor snap onto the wall roof (y + 1.0).
        let mut g = mk_test_grenade(11, "m67_frag_grenade", [0.5, 1.5, 4.6], [0.0, -1.5, 12.0]);
        step_client_grenade_core(&mut g, 0.05, &world);

        assert!(
            g.vel[2] < -4.0,
            "expected horizontal Z rebound off vertical wall, got vel={:?}",
            g.vel
        );
        assert!(
            g.pos[2] < 5.0 - GRENADE_RADIUS_M + 0.01,
            "grenade must not penetrate wall face, pos={:?}",
            g.pos
        );
        assert!(
            g.pos[1] < 1.6,
            "grenade must NEVER teleport onto wall roof, pos={:?}",
            g.pos
        );
        assert!(!g.resting);

        // Floor rolling advances roll_angle_rad around normal.cross(vel) and decelerates to rest.
        let mut roll_g = mk_test_grenade(12, "m67_frag_grenade", [0.5, 1.062, 1.0], [0.0, 0.0, 3.0]);
        roll_g.resting = true;
        step_client_grenade_core(&mut roll_g, 0.05, &world);
        assert!(roll_g.resting);
        assert!((roll_g.roll_axis[0] - 1.0).abs() < 1e-4);
        assert!(roll_g.roll_axis[1].abs() < 1e-4);
        assert!(roll_g.roll_axis[2].abs() < 1e-4);
        assert!(roll_g.roll_angle_rad > 1.5);
        for _ in 0..80 {
            step_client_grenade_core(&mut roll_g, 0.05, &world);
        }
        assert_eq!(roll_g.vel, [0.0, 0.0, 0.0]);
    }

    #[test]
    fn grenade_passes_through_glass_and_slows_in_water() {
        let mut blocks = std::collections::HashMap::new();
        blocks.insert([0, 1, 3], MockVoxel::Glass);
        for z in 5..=9 {
            blocks.insert([0, 1, z], MockVoxel::Water);
            blocks.insert([0, 0, z], MockVoxel::Water);
        }
        let world = MockGrenadeWorld { blocks };

        let mut g = mk_test_grenade(21, "f1_frag_grenade", [0.5, 1.5, 2.6], [0.0, 0.0, 14.0]);
        // Pass straight through the glass voxel at z = 3 without bouncing back.
        for _ in 0..3 {
            step_client_grenade_core(&mut g, 0.04, &world);
        }
        assert!(g.pos[2] > 4.0, "expected pass through glass, pos={:?}", g.pos);
        assert!(g.vel[2] > 10.0, "glass must not rebound grenade, vel={:?}", g.vel);

        // Enter water at z = 5 and verify strong hydrodynamic drag slows the grenade sharply.
        for _ in 0..8 {
            step_client_grenade_core(&mut g, 0.05, &world);
        }
        assert!(g.in_water, "expected water immersion at pos={:?}", g.pos);
        let speed_in_water = Vec3::from_array(g.vel).length();
        assert!(
            speed_in_water < 2.5,
            "expected strong water drag slowing grenade, got speed={speed_in_water}"
        );
    }

    #[test]
    fn grenade_visual_offset_clamps_and_decays_exponentially() {
        let world = MockGrenadeWorld {
            blocks: std::collections::HashMap::new(),
        };
        let mut g = mk_test_grenade(31, "m67_frag_grenade", [0.0, 10.0, 5.0], [0.0, 0.0, 6.0]);
        // Apply bounce with 2.0 m divergence -> visual_offset clamped to 0.6 m.
        g.apply_bounce(
            sector0_protocol::messages::GrenadeEventMsg {
                grenade_entity_id: 31,
                thrower_entity_id: 1,
                grenade_id: "m67_frag_grenade".to_owned(),
                event_kind: 3,
                pos: [0.0, 10.0, 3.0],
                vel: [0.0, 0.0, 0.0],
                normal: [0.0, 1.0, 0.0],
                remaining_fuze_s: 3.0,
            },
            100,
        );
        assert!((DVec3::from_array(g.visual_offset).length() - 0.6).abs() < 1e-6);

        let dt = 0.05_f32;
        step_client_grenade_core(&mut g, dt, &world);
        let expected = 0.6 * f64::from((-18.0_f32 * dt).exp());
        let actual = DVec3::from_array(g.visual_offset).length();
        assert!(
            (actual - expected).abs() < 1e-5,
            "expected exp(-18*dt) decay {expected}, got {actual}"
        );

        // After enough frames, visual_offset snaps cleanly to exact zero (< 1e-4).
        for _ in 0..20 {
            step_client_grenade_core(&mut g, 0.05, &world);
        }
        assert_eq!(g.visual_offset, [0.0, 0.0, 0.0]);
    }

    fn build_secondary_physics_test_app(local_player_id: i32) -> App {
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<Sector0ClientWorldState>()
            .init_resource::<VehicleControlState>()
            .init_resource::<UavControlState>()
            .init_resource::<SecondaryPhysicsState>()
            .init_resource::<Sector0RenderConfig>()
            .init_resource::<Sector0VfxPool>()
            .init_resource::<Sector0DecalStore>()
            .init_resource::<Sector0DynamicLights>()
            .init_resource::<SmokeCarveQueue>()
            .add_message::<Sector0ServerEvent>()
            .add_message::<BulletFlybyEvent>()
            .add_message::<PlaySoundRequest>()
            .add_message::<crate::audio::SpatialSound>()
            .add_message::<ConnectionEnded>()
            .add_systems(
                Update,
                (handle_secondary_physics_events, step_secondary_physics).chain(),
            );
        app.world_mut().spawn((
            JoinedGame {
                player_id: local_player_id,
                dimensions: vec![],
            },
            Player,
            PhysicsTransform::default(),
        ));
        app
    }

    #[test]
    fn smoke_carve_queue_receives_clipped_bullet_ray_projectile_ray_and_blast_spheres() {
        let mut app = build_secondary_physics_test_app(7);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(20));

        // Spawn active smoke clouds intersecting both the rifle bullet and 125mm shell paths.
        {
            let mut vfx = app.world_mut().resource_mut::<Sector0VfxPool>();
            vfx.smoke_clouds.push(ActiveSmokeCloud::from_snapshot(
                &sector0_protocol::EnvironmentCloud {
                    event: sector0_protocol::messages::SmokeCloudMsg {
                        cloud_id: 1,
                        vehicle_id: 0,
                        center: [0.0, 2.0, 8.0],
                        velocity: [0.0; 3],
                        radius_m: 4.5,
                        duration_s: 18.0,
                        blocks_thermal: false,
                    },
                    age_ticks: 20,
                    density: None,
                },
            ));
            vfx.smoke_clouds.push(ActiveSmokeCloud::from_snapshot(
                &sector0_protocol::EnvironmentCloud {
                    event: sector0_protocol::messages::SmokeCloudMsg {
                        cloud_id: 2,
                        vehicle_id: 0,
                        center: [5.0, 3.0, 10.0],
                        velocity: [0.0; 3],
                        radius_m: 5.0,
                        duration_s: 18.0,
                        blocks_thermal: false,
                    },
                    age_ticks: 20,
                    density: None,
                },
            ));
        }

        // 1. Same-tick shot + wall impact at z=15: ray must be clipped at z=15, never past wall.
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::WeaponShotBroadcast(
                sector0_protocol::messages::WeaponShotBroadcastMsg {
                    shooter_entity_id: 99,
                    weapon_kind: 0, // 5.45mm -> 0.98 m
                    muzzle_kind: 0,
                    ammo_id: 0,
                    suppressed: false,
                    muzzle_world: [0.0, 2.0, 0.0],
                    velocity: [0.0, 0.0, 880.0],
                    enclosure_q: 0,
                },
            ),
        });
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::WeaponBulletImpact(
                sector0_protocol::messages::WeaponBulletImpactMsg {
                    pos: [0.0, 2.0, 15.0],
                    normal: [0.0, 0.0, -1.0],
                    material_class: 5,
                    ammo_id: 0,
                    penetrated: false,
                    exit_pos: None,
                    break_block: false,
                },
            ),
        });

        // 2. Blast wave (HE-125, 3.8 kg TNT) and grenade detonation at distinct positions.
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::BlastWaveEvent(
                sector0_protocol::messages::BlastWaveEventMsg {
                    origin: [20.0, 2.0, 10.0],
                    tnt_eq_kg: 3.8,
                    dir: [0.0, 1.0, 0.0],
                    directivity: 0.0,
                    source_kind: 0,
                    max_radius_m: 80.0,
                    emitted_tick: 1,
                },
            ),
        });
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::GrenadeEvent(
                sector0_protocol::messages::GrenadeEventMsg {
                    grenade_entity_id: 55,
                    thrower_entity_id: 7,
                    grenade_id: "m67_frag_grenade".to_owned(),
                    event_kind: 4,
                    pos: [-10.0, 1.5, 4.0],
                    vel: [0.0; 3],
                    normal: [0.0, 1.0, 0.0],
                    remaining_fuze_s: 0.0,
                },
            ),
        });

        // 3. Stepping 125mm tank shell projectile emits 1.35..1.65 m smoke-carve ray.
        app.world_mut()
            .resource_mut::<Sector0ClientWorldState>()
            .apply_server_message(&ServerMessage::ProjectileSpawn(
                sector0_protocol::messages::ProjectileSpawnMsg {
                    projectile_id: 404,
                    owner_vehicle_id: 1,
                    shell_id: String::new(),
                    origin: [5.0, 3.0, 0.0],
                    velocity: [0.0, 0.0, 900.0],
                    caliber_mm: 125.0,
                    drag_coeff: 0.0002,
                    motor_burn_s: 0.0,
                    motor_accel_mps2: 0.0,
                    guidance_mode: 0,
                    projectile_model_id: String::new(),
                    render_scale: 1.0,
                },
            ));

        app.update();

        let phys = app.world().resource::<SecondaryPhysicsState>();
        assert!(phys.bullets.is_empty(), "impacted bullet should be terminated");

        let queue = app.world().resource::<SmokeCarveQueue>();
        assert_eq!(queue.rays.len(), 2, "expected bullet ray + tank shell ray");
        let bullet_ray = queue.rays[0];
        assert_eq!(bullet_ray.p0, [0.0, 2.0, 0.0]);
        assert_eq!(bullet_ray.p1, [0.0, 2.0, 15.0]);
        assert!((bullet_ray.radius_m - 0.98).abs() < 1e-4);
        assert!((2.4..=3.2).contains(&bullet_ray.max_age_s));

        let shell_ray = queue.rays[1];
        assert!((1.35..=1.65).contains(&shell_ray.radius_m));
        assert!((shell_ray.max_age_s - 3.2).abs() < 1e-4);
        assert!(shell_ray.p1[2] > shell_ray.p0[2] + 5.0);

        assert_eq!(queue.spheres.len(), 2);
        let he_sphere = queue.spheres[0];
        assert!((5.0..=5.5).contains(&he_sphere.radius_m));
        assert!((2.8..=4.5).contains(&he_sphere.max_age_s));
        assert!((he_sphere.flash_glow - 1.0).abs() < 1e-6);

        let gren_sphere = queue.spheres[1];
        assert!((gren_sphere.radius_m - 3.8).abs() < 1e-6);
        assert!((gren_sphere.flash_glow - 1.0).abs() < 1e-6);
    }

    #[test]
    fn bullet_carve_ignores_empty_air_and_merges_multi_segment_traversal_into_one_ray() {
        // Verify CS2-style widened radii & 2.4-3.2 s lifetimes.
        let (r_556, age_556, _) = smoke_carve_ray_params(5.56, false);
        let (r_762, age_762, _) = smoke_carve_ray_params(7.62, false);
        let (r_pistol, age_pistol, _) = smoke_carve_ray_params(9.0, false);
        assert!((0.95..=1.15).contains(&r_556) && (2.4..=3.2).contains(&age_556));
        assert!((0.95..=1.15).contains(&r_762) && (2.4..=3.2).contains(&age_762));
        assert!((r_pistol - 0.75).abs() < 1e-4 && (2.4..=3.2).contains(&age_pistol));

        // 1. Bullets and projectiles flying in empty air (far from smoke) emit ZERO carve rays.
        let mut app = build_secondary_physics_test_app(7);
        app.world_mut()
            .resource_mut::<Sector0VfxPool>()
            .smoke_clouds
            .push(ActiveSmokeCloud::from_snapshot(
                &sector0_protocol::EnvironmentCloud {
                    event: sector0_protocol::messages::SmokeCloudMsg {
                        cloud_id: 10,
                        vehicle_id: 0,
                        center: [0.0, 2.0, 12.0],
                        velocity: [0.0; 3],
                        radius_m: 5.0,
                        duration_s: 18.0,
                        blocks_thermal: false,
                    },
                    age_ticks: 20,
                    density: None,
                },
            ));

        // Empty-air shot at x = 80 (far away from cloud at x = 0).
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::WeaponShotBroadcast(
                sector0_protocol::messages::WeaponShotBroadcastMsg {
                    shooter_entity_id: 99,
                    weapon_kind: 1,
                    muzzle_kind: 0,
                    ammo_id: 0,
                    suppressed: false,
                    muzzle_world: [80.0, 2.0, 0.0],
                    velocity: [0.0, 0.0, 200.0],
                    enclosure_q: 0,
                },
            ),
        });
        for _ in 0..4 {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(16));
            app.update();
        }
        assert!(
            app.world().resource::<SmokeCarveQueue>().rays.is_empty(),
            "empty-air bullets must not emit smoke carve rays"
        );

        // 2. Single bullet + single vehicle projectile traversing the smoke cloud over 4 frames
        // must each merge into ONE continuous ray (total 2 rays, NOT 8 duplicate segments).
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::WeaponShotBroadcast(
                sector0_protocol::messages::WeaponShotBroadcastMsg {
                    shooter_entity_id: 99,
                    weapon_kind: 3, // 7.62mm rifle
                    muzzle_kind: 0,
                    ammo_id: 0,
                    suppressed: false,
                    muzzle_world: [0.0, 2.0, 6.0],
                    velocity: [0.0, 0.0, 180.0], // ~2.88 m per 16 ms tick -> 4 ticks inside cloud
                    enclosure_q: 0,
                },
            ),
        });
        app.world_mut()
            .resource_mut::<Sector0ClientWorldState>()
            .apply_server_message(&ServerMessage::ProjectileSpawn(
                sector0_protocol::messages::ProjectileSpawnMsg {
                    projectile_id: 777,
                    owner_vehicle_id: 2,
                    shell_id: String::new(),
                    origin: [0.5, 2.0, 6.0],
                    velocity: [0.0, 0.0, 180.0],
                    caliber_mm: 30.0,
                    drag_coeff: 0.0,
                    motor_burn_s: 0.0,
                    motor_accel_mps2: 0.0,
                    guidance_mode: 0,
                    projectile_model_id: String::new(),
                    render_scale: 1.0,
                },
            ));

        for _ in 0..4 {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(16));
            app.update();
        }

        let queue = app.world().resource::<SmokeCarveQueue>();
        assert_eq!(
            queue.rays.len(),
            2,
            "multi-frame traversal of 1 bullet + 1 projectile must merge into 2 rays, got {}",
            queue.rays.len()
        );
        for ray in &queue.rays {
            assert!(
                ray.p0[2] <= 7.0 && ray.p1[2] >= 16.0,
                "merged ray must span from entry (~6) to exit (~17), got p0={:?} p1={:?}",
                ray.p0,
                ray.p1
            );
        }
    }

    #[test]
    fn arsenal_ejection_timing_follows_the_action_not_just_the_caliber() {
        assert_eq!(extraction_delay(Some("s0_m82"), CasingKind::Sniper338), 0.024);
        assert_eq!(extraction_delay(Some("s0_rift"), CasingKind::Shotgun12g), 1.02 * 0.436);
        assert_eq!(extraction_delay(Some("s0_storm"), CasingKind::Shotgun12g), 0.024);
        assert_eq!(extraction_delay(Some("s0_m24"), CasingKind::Sniper338), 1.46 * 0.455);
        assert_eq!(extraction_delay(None, CasingKind::Rifle545), 0.0);
    }

    #[test]
    fn record_local_1p_shell_deduplicates_local_broadcast_but_keeps_remote_casings() {
        // Direct window & pruning unit checks.
        let mut st = SecondaryPhysicsState::default();
        st.record_local_1p_shell(5, 10.0);
        assert!(st.consume_local_1p_shell(5, 10.75));
        assert!(!st.consume_local_1p_shell(5, 10.76));

        st.record_local_1p_shell(6, 10.0);
        assert!(!st.consume_local_1p_shell(6, 10.85)); // expired past 0.8 s

        st.record_local_1p_shell(0, 10.0);
        assert!(st.consume_local_1p_shell(0, 10.10)); // unsequenced within 0.12 s
        st.record_local_1p_shell(0, 10.0);
        assert!(!st.consume_local_1p_shell(0, 10.15)); // unsequenced past 0.12 s

        // System integration: local shooter broadcast is deduplicated while remote shooter spawns brass.
        let mut app = build_secondary_physics_test_app(42);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(50));
        let now_s = app.world().resource::<Time>().elapsed_secs_f64();
        app.world_mut()
            .resource_mut::<SecondaryPhysicsState>()
            .record_local_1p_shell(11, now_s);

        // Local player's echoed WeaponShotBroadcast -> skip brass casing, still track bullet.
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::WeaponShotBroadcast(
                sector0_protocol::messages::WeaponShotBroadcastMsg {
                    shooter_entity_id: 42,
                    weapon_kind: 1,
                    muzzle_kind: 0,
                    ammo_id: 0,
                    suppressed: false,
                    muzzle_world: [0.0, 2.0, 0.0],
                    velocity: [0.0, 0.0, 860.0],
                    enclosure_q: 0,
                },
            ),
        });
        // Remote shooter's WeaponShotBroadcast -> MUST spawn brass casing.
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::WeaponShotBroadcast(
                sector0_protocol::messages::WeaponShotBroadcastMsg {
                    shooter_entity_id: 99,
                    weapon_kind: 1,
                    muzzle_kind: 0,
                    ammo_id: 0,
                    suppressed: false,
                    muzzle_world: [4.0, 2.0, 0.0],
                    velocity: [0.0, 0.0, 860.0],
                    enclosure_q: 0,
                },
            ),
        });

        app.update();

        let phys = app.world().resource::<SecondaryPhysicsState>();
        assert_eq!(
            phys.casings.len(),
            1,
            "local 1P shot must be deduplicated while remote shooter spawns 1 casing"
        );
        assert!(
            (phys.casings[0].pos.x - 4.0).abs() < 1.0,
            "remaining casing must belong to remote shooter at x=4, got {:?}",
            phys.casings[0].pos
        );
        assert_eq!(phys.bullets.len(), 2, "both shots must still track bullets");
    }

    #[test]
    fn himars_rocket_launch_does_not_eject_artillery_casing_while_howitzer_does() {
        let mut app = build_secondary_physics_test_app(7);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));

        // 227mm HIMARS GMLRS rocket (motor_burn_s > 0): must NOT eject 152mm brass casing.
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::ProjectileSpawn(
                sector0_protocol::messages::ProjectileSpawnMsg {
                    projectile_id: 501,
                    owner_vehicle_id: 10,
                    shell_id: "m31_227_gmlrs".to_owned(),
                    origin: [0.0, 66.0, 0.0],
                    velocity: [0.0, 14.0, -24.0],
                    caliber_mm: 227.0,
                    drag_coeff: 0.00032,
                    motor_burn_s: 2.8,
                    motor_accel_mps2: 72.0,
                    guidance_mode: 1,
                    projectile_model_id: "rocket_227_gmlrs".to_owned(),
                    render_scale: 1.0,
                },
            ),
        });
        app.update();
        assert!(
            app.world().resource::<SecondaryPhysicsState>().casings.is_empty(),
            "rocket artillery with active motor burn must never eject a 152mm shell casing"
        );

        // 155mm howitzer shell (motor_burn_s == 0): MUST still eject an Artillery152 casing.
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::ProjectileSpawn(
                sector0_protocol::messages::ProjectileSpawnMsg {
                    projectile_id: 502,
                    owner_vehicle_id: 11,
                    shell_id: "l15a2_155_he".to_owned(),
                    origin: [4.0, 66.0, 0.0],
                    velocity: [0.0, 120.0, -320.0],
                    caliber_mm: 155.0,
                    drag_coeff: 0.00025,
                    motor_burn_s: 0.0,
                    motor_accel_mps2: 0.0,
                    guidance_mode: 0,
                    projectile_model_id: "artillery_155_he".to_owned(),
                    render_scale: 1.0,
                },
            ),
        });
        app.update();
        let casings = &app.world().resource::<SecondaryPhysicsState>().casings;
        assert_eq!(casings.len(), 1);
        assert_eq!(casings[0].kind, CasingKind::Artillery152);
    }

    #[test]
    fn uav_despawn_detonation_uses_recent_spec_buffer_for_shahed_and_lancet_radii() {
        let mut ws = Sector0ClientWorldState::default();
        for (id, spec_id) in [(101, "shahed_136"), (102, "lancet_3"), (103, "fpv_quad_10")] {
            ws.apply_server_message(&ServerMessage::UavSpawn(
                sector0_protocol::messages::UavSpawnMsg {
                    uav_id: id,
                    owner_launcher_id: 0,
                    owner_entity_id: 1,
                    team_id: 0,
                    spec_id: spec_id.to_owned(),
                    payload_id: String::new(),
                    flags: 0,
                    pos: [0.0, 60.0, 0.0],
                    vel: [0.0; 3],
                    yaw_rad: 0.0,
                    pitch_rad: 0.0,
                    roll_rad: 0.0,
                    terminal_mode: 0,
                    orbit_radius_m: 80.0,
                    waypoints: vec![],
                    target_pos: [0.0; 3],
                },
            ));
            ws.apply_server_message(&ServerMessage::UavDespawn(
                sector0_protocol::messages::UavDespawnMsg {
                    uav_id: id,
                    reason: 0,
                    pos: [0.0, 64.0, 0.0],
                    normal: [0.0, 1.0, 0.0],
                    hit_vehicle_id: None,
                    warhead_detonated: true,
                },
            ));
        }
        assert!(ws.uavs.is_empty());
        assert!((resolve_uav_detonation_blast_radius(&ws, 101) - 11.5).abs() < 1e-6);
        assert!((resolve_uav_detonation_blast_radius(&ws, 102) - 7.2).abs() < 1e-6);
        assert!((resolve_uav_detonation_blast_radius(&ws, 103) - 5.4).abs() < 1e-6);
        assert!((resolve_uav_detonation_blast_radius(&ws, 999) - 5.4).abs() < 1e-6);
    }

    #[test]
    fn connection_ended_resets_secondary_physics_state_cleanly() {
        let mut app = build_secondary_physics_test_app(7);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));
        {
            let mut phys = app.world_mut().resource_mut::<SecondaryPhysicsState>();
            phys.spawn_casing(
                DVec3::new(0.0, 2.0, 0.0),
                Vec3::new(1.0, 1.0, 0.0),
                CasingKind::Rifle556,
            );
            phys.pending_blasts.push(PendingBlastWave {
                origin: [10.0, 2.0, 0.0],
                dir: [0.0, 1.0, 0.0],
                directivity: 0.0,
                tnt_eq_kg: 5.0,
                max_radius_m: 60.0,
                remaining_s: 0.5,
                source_kind: sector0_protocol::messages::BLAST_SOURCE_EXPLOSION,
            });
            phys.enqueue_acoustic_sound("weapon/impact_stone.ogg", 50.0);
            phys.trigger_combat_shock(0.8, 0.7, 6.0);
            phys.record_suppression(0.6, 0.0);
        }
        // Step once so `owned_concussion` latches on `render_cfg.concussion_strength`.
        app.update();
        assert!(app.world().resource::<Sector0RenderConfig>().concussion_strength > 0.1);

        app.world_mut().write_message(ConnectionEnded {
            reason: mcrs_minecraft_network::client::ConnectionEnd::Left,
        });
        app.update();

        let phys = app.world().resource::<SecondaryPhysicsState>();
        assert!(phys.casings.is_empty());
        assert!(phys.pending_casings.is_empty());
        assert!(phys.bullets.is_empty());
        assert!(phys.pending_blasts.is_empty());
        assert!(phys.delayed_sounds.is_empty());
        assert!(phys.delayed_ballistics.is_empty());
        assert_eq!(phys.concussion_trauma, 0.0);
        assert_eq!(phys.suppression_01, 0.0);
        assert_eq!(phys.hit_shock_01, 0.0);
        assert_eq!(
            app.world().resource::<Sector0RenderConfig>().concussion_strength,
            0.0
        );
    }

    #[test]
    fn tank_120_stub_and_mg_127_brass_casings_spawn_and_have_heavy_bounce_audio() {
        let mut seq = 0;
        assert_eq!(
            CasingKind::Tank120Stub.bounce_sound(&mut seq),
            "artillery/casing_152_clang.ogg"
        );
        let mg_clip = CasingKind::Mg127Brass.bounce_sound(&mut seq);
        assert!(mg_clip.starts_with("weapon/casing_556_bounce_"));
        assert!(CasingKind::Tank120Stub.restitution_scale() < 0.85);
        assert!(CasingKind::Mg127Brass.pitch_scale() < CasingKind::Sniper338.pitch_scale());

        let mut app = build_secondary_physics_test_app(7);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_millis(16));

        // 120 mm tank cannon fires -> Tank120Stub.
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::ProjectileSpawn(
                sector0_protocol::messages::ProjectileSpawnMsg {
                    projectile_id: 601,
                    owner_vehicle_id: 20,
                    shell_id: "m829a4_apfsds".to_owned(),
                    origin: [0.0, 66.0, 0.0],
                    velocity: [0.0, 0.0, -1550.0],
                    caliber_mm: 120.0,
                    drag_coeff: 0.0001,
                    motor_burn_s: 0.0,
                    motor_accel_mps2: 0.0,
                    guidance_mode: 0,
                    projectile_model_id: "apfsds_120_125".to_owned(),
                    render_scale: 1.0,
                },
            ),
        });
        // 12.7 mm HMG fires -> Mg127Brass.
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::ProjectileSpawn(
                sector0_protocol::messages::ProjectileSpawnMsg {
                    projectile_id: 602,
                    owner_vehicle_id: 20,
                    shell_id: "m2hb_127".to_owned(),
                    origin: [0.5, 67.2, 0.0],
                    velocity: [0.0, 0.0, -890.0],
                    caliber_mm: 12.7,
                    drag_coeff: 0.0008,
                    motor_burn_s: 0.0,
                    motor_accel_mps2: 0.0,
                    guidance_mode: 0,
                    projectile_model_id: String::new(),
                    render_scale: 1.0,
                },
            ),
        });
        // 122 mm Grad rocket (motor_burn_s > 0) -> no casing!
        app.world_mut().write_message(Sector0ServerEvent {
            message: ServerMessage::ProjectileSpawn(
                sector0_protocol::messages::ProjectileSpawnMsg {
                    projectile_id: 603,
                    owner_vehicle_id: 21,
                    shell_id: "9m22u_grad".to_owned(),
                    origin: [5.0, 66.0, 0.0],
                    velocity: [0.0, 20.0, -40.0],
                    caliber_mm: 122.0,
                    drag_coeff: 0.0003,
                    motor_burn_s: 1.9,
                    motor_accel_mps2: 80.0,
                    guidance_mode: 0,
                    projectile_model_id: "rocket_122_grad".to_owned(),
                    render_scale: 1.0,
                },
            ),
        });

        app.update();
        let casings = &app.world().resource::<SecondaryPhysicsState>().casings;
        assert_eq!(casings.len(), 2);
        assert_eq!(casings[0].kind, CasingKind::Tank120Stub);
        assert_eq!(casings[1].kind, CasingKind::Mg127Brass);
    }
}

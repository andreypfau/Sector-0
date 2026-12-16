use bevy::prelude::*;
use glam::{DVec3, Quat, Vec3};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::joined_game::JoinedGame;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;
use sector0_protocol::ServerMessage;

use crate::audio::PlaySoundRequest;
use crate::infantry::catalog::ClientWeaponCatalog;
use crate::protocol_bridge::{Sector0ClientWorldState, Sector0ServerEvent};
use crate::render::config::Sector0RenderConfig;
use crate::render::decal_pass::Sector0DecalStore;
use crate::render::light_cluster::{DynamicLightInput, Sector0DynamicLights};
use crate::render::vfx_pass::{Particle, ParticleKind, Sector0VfxPool};
use crate::tactical::uav::UavControlState;
use crate::vehicle::catalog::{VehicleSpecCatalog, find_seat};
use crate::vehicle::control::VehicleControlState;

pub const SPEED_OF_SOUND_MPS: f32 = 343.0;
pub const MAX_SHELL_CASINGS: usize = 256;
pub const MAX_CLIENT_BULLETS: usize = 128;
const MAX_ACOUSTIC_DELAY_S: f32 = 3.0;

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
            | Self::Shotgun12g => &CLIPS_556,
            Self::Artillery152 => return "artillery/casing_152_clang.ogg",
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
}

#[derive(Clone, Debug)]
pub struct PendingCasing {
    pub shooter_entity_id: u32,
    pub pos: DVec3,
    pub vel: Vec3,
    pub smoke_vel: Vec3,
    pub kind: CasingKind,
    pub suppressed: bool,
    pub remaining_s: f32,
}

#[derive(Resource, Default, Debug)]
pub struct SecondaryPhysicsState {
    casing_sequence: u32,
    casing_rng: u32,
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
    pub suppression_01: f32,
    pub hit_shock_01: f32,
    pub fuel_fire_vfx_accum_s: f32,
}

impl SecondaryPhysicsState {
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
    pub fn spawn_bullet(&mut self, bullet: ClientBullet) {
        if !bullet.pos.is_finite() || !bullet.vel.is_finite() || bullet.vel.length_squared() < 1.0 {
            return;
        }
        if self.bullets.len() >= MAX_CLIENT_BULLETS {
            self.bullets.swap_remove(0);
        }
        self.bullets.push(bullet);
    }

    pub fn terminate_or_penetrate_bullet(
        &mut self,
        hit: DVec3,
        exit: Option<DVec3>,
        material_class: u8,
    ) {
        let Some((idx, _)) = self
            .bullets
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                let d2 = point_segment_dist_sq(hit, b.prev_pos, b.pos);
                (d2 <= 8.5 * 8.5).then_some((i, d2))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
        else {
            return;
        };
        if let Some(exit_pos) = exit.filter(|p| p.is_finite()) {
            let b = &mut self.bullets[idx];
            if material_class != sector0_weapons::VoxelMaterialClass::Foliage.wire_tag() {
                b.prev_pos = exit_pos;
                b.pos = exit_pos;
                b.vel *= 0.76;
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
            let b = &mut self.bullets[idx];
            b.prev_pos = pos;
            b.pos = pos;
            b.vel = new_vel;
            b.ricochet_glow_s = 0.28;
            b.flyby_emitted = false;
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

/// Steps pending blast waves by `dt`, returning the peak concussion hit and every
/// `BlastWaveArrivalEvent` whose acoustic travel delay expired on this step.
pub(crate) fn advance_pending_blasts(
    pending: &mut Vec<PendingBlastWave>,
    listener: DVec3,
    enclosed: bool,
    dt: f32,
) -> (f32, Vec<BlastWaveArrivalEvent>) {
    let safe_dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
    let mut shock_hit = 0.0_f32;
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
                    shock_hit = shock_hit.max(concussion);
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
    (shock_hit, arrived)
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

#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_secondary_physics_events(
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
    mut vfx: ResMut<Sector0VfxPool>,
    mut decals: ResMut<Sector0DecalStore>,
    mut lights: ResMut<Sector0DynamicLights>,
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
                    if kind == CasingKind::Sniper338 {
                        // Bolt-action (.338 AWM): eject brass casing when the bolt cycles back (~0.22s recoil + 0.34s bolt_back).
                        if phys.pending_casings.len() < 16 {
                            phys.pending_casings.push(PendingCasing {
                                shooter_entity_id: shot.shooter_entity_id,
                                pos: eject_origin,
                                vel: eject_vel,
                                smoke_vel,
                                kind,
                                suppressed: shot.suppressed,
                                remaining_s: 0.56,
                            });
                        }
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
                    phys.redirect_bullet_ricochet(
                        DVec3::from_array(bounce.pos),
                        Vec3::from_array(bounce.new_vel),
                        0,
                    );
                }
            }
            ServerMessage::ProjectileSpawn(proj) if proj.caliber_mm >= 145.0 => {
                if proj.origin.iter().all(|v| v.is_finite()) {
                    phys.spawn_casing(
                        DVec3::from_array(proj.origin),
                        Vec3::new(0.8, 1.4, 1.1),
                        CasingKind::Artillery152,
                    );
                }
            }
            ServerMessage::BlastWaveEvent(bw) => {
                if bw.origin.iter().all(|v| v.is_finite()) && bw.tnt_eq_kg.is_finite() {
                    let origin = DVec3::from_array(bw.origin);
                    let dist = listener.distance(origin) as f32;
                    let delay = compute_acoustic_delay_s(dist);
                    if phys.pending_blasts.len() < 32 {
                        phys.pending_blasts.push(PendingBlastWave {
                            origin: bw.origin,
                            dir: bw.dir,
                            directivity: bw.directivity,
                            tnt_eq_kg: bw.tnt_eq_kg.clamp(0.05, 500.0),
                            max_radius_m: bw.max_radius_m.clamp(5.0, 250.0),
                            remaining_s: delay,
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
                        if phys.delayed_ballistics.len() < 128 {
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
            ServerMessage::BackblastEvent(bb) => {
                if bb.origin.iter().all(|v| v.is_finite()) {
                    vfx.spawn_explosion(bb.origin, 2.2, Some(&mut lights), None);
                }
            }
            ServerMessage::UavDespawn(d) if d.warhead_detonated => {
                if d.pos.iter().all(|v| v.is_finite()) {
                    let blast_r = world_state
                        .uavs
                        .get(&d.uav_id)
                        .map_or(5.4_f32, |rec| {
                            let sid = rec.spec_id.to_ascii_lowercase();
                            if sid.contains("shahed") {
                                11.5
                            } else if sid.contains("lancet") {
                                7.2
                            } else {
                                5.4
                            }
                        });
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
pub fn step_secondary_physics(
    time: Res<Time>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    joined: Query<&JoinedGame>,
    player_q: Query<&PhysicsTransform, With<Player>>,
    mut connections: Query<&mut mcrs_minecraft_network::client::ClientConnection>,
    (vehicle_ctrl, vehicle_catalog, inf): (
        Res<VehicleControlState>,
        Option<Res<VehicleSpecCatalog>>,
        Option<Res<crate::infantry::state::InfantryControlState>>,
    ),
    mut world_state: ResMut<Sector0ClientWorldState>,
    mut uav: ResMut<UavControlState>,
    mut phys: ResMut<SecondaryPhysicsState>,
    mut render_cfg: ResMut<Sector0RenderConfig>,
    mut vfx: ResMut<Sector0VfxPool>,
    mut lights: ResMut<Sector0DynamicLights>,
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
    mut owned_concussion: Local<bool>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.1);
    let local_player_id = joined
        .iter()
        .next()
        .and_then(|j| u32::try_from(j.player_id).ok());
    let eye_off = inf.as_deref().map_or(0.0, |i| i.smooth_eye_offset_m);
    let listener = active_listener_world_pos(&player_q, &vehicle_ctrl, &world_state, eye_off);

    // 0b. Step live thrown grenades every frame with voxel collision, quadratic drag,
    // rolling friction & continuous centroid spin (matches server grenade_plugin kinematics).
    let voxel_solid = |p: DVec3| -> bool {
        columns
            .as_deref()
            .zip(blocks.as_deref())
            .is_some_and(|(cols, blks)| {
                let bp = BlockPos::new(
                    p.x.floor() as i32,
                    p.y.floor() as i32,
                    p.z.floor() as i32,
                );
                let Ok(st) = cols.block(bp) else {
                    return false;
                };
                if blks.0.shape(blks.0.state(st).collision_shape).is_empty() {
                    return false;
                }
                let name = blks.0.owner(st).map_or("", |o| o.identifier.as_str());
                !name.contains("leaves") && !name.contains("bush") && !name.contains("vine")
            })
    };
    const GREN_R: f64 = 0.055;
    for g in world_state.active_grenades.values_mut() {
        let mut pos = DVec3::from_array(g.pos);
        let mut vel = Vec3::from_array(g.vel);
        if !pos.is_finite() || !vel.is_finite() {
            continue;
        }
        if g.resting {
            let has_floor = voxel_solid(pos - DVec3::Y * (GREN_R + 0.04));
            if has_floor {
                vel.y = 0.0;
                let hspd = vel.x.hypot(vel.z);
                let decel = 3.2 * dt;
                if hspd <= decel || hspd <= 0.08 {
                    vel = Vec3::ZERO;
                } else {
                    let s = (hspd - decel) / hspd;
                    vel.x *= s;
                    vel.z *= s;
                    let next = pos + DVec3::new(f64::from(vel.x * dt), 0.0, f64::from(vel.z * dt));
                    if !voxel_solid(next) {
                        pos = next;
                    } else {
                        vel.x *= -0.35;
                        vel.z *= -0.35;
                    }
                    g.pitch_rad += hspd * dt / 0.055;
                }
                let target_roll = std::f32::consts::FRAC_PI_2;
                g.roll_rad += (target_roll - g.roll_rad) * (1.0 - (-10.0 * dt).exp());
            } else {
                g.resting = false;
            }
        }
        if !g.resting {
            let spd = vel.length();
            let drag = -0.0048 * spd * vel;
            let accel = drag + Vec3::new(0.0, -9.81, 0.0);
            let next_vel = vel + accel * dt;
            let avg_vel = (vel + next_vel) * 0.5;
            let mut next_pos = pos + avg_vel.as_dvec3() * f64::from(dt);
            // Resolve floor/wall collisions cleanly on axis probes so grenades never sink under floors.
            if avg_vel.y < 0.0 && voxel_solid(next_pos - DVec3::Y * GREN_R) {
                let floor_y = (next_pos.y - GREN_R).floor() + 1.0 + GREN_R;
                next_pos.y = floor_y;
                vel = next_vel;
                if vel.y.abs() * 0.28 < 0.85 {
                    vel.y = 0.0;
                    vel.x *= 0.72;
                    vel.z *= 0.72;
                    g.resting = true;
                } else {
                    vel.y = -vel.y * 0.28;
                    vel.x *= 0.72;
                    vel.z *= 0.72;
                }
            } else if voxel_solid(next_pos) {
                vel = next_vel;
                if voxel_solid(DVec3::new(next_pos.x, pos.y, pos.z)) {
                    vel.x = -vel.x * 0.30;
                    next_pos.x = pos.x;
                }
                if voxel_solid(DVec3::new(pos.x, pos.y, next_pos.z)) {
                    vel.z = -vel.z * 0.30;
                    next_pos.z = pos.z;
                }
                if voxel_solid(DVec3::new(pos.x, next_pos.y, pos.z)) {
                    vel.y = -vel.y * 0.28;
                    next_pos.y = pos.y;
                }
            } else {
                vel = next_vel;
            }
            pos = next_pos;
            let spin = (vel.length() * 1.15).clamp(2.0, 14.0);
            g.pitch_rad += spin * dt;
            g.roll_rad += spin * 0.65 * dt;
            if vel.x.abs() + vel.z.abs() > 0.25 {
                g.yaw_rad = vel.x.atan2(vel.z);
            }
        }
        g.pos = pos.to_array();
        g.vel = vel.to_array();
    }

    // 0. Release delayed bolt-action casings on bolt_back extraction timing.
    let mut ready_casings: Vec<PendingCasing> = Vec::new();
    phys.pending_casings.retain_mut(|pc| {
        pc.remaining_s -= dt;
        if pc.remaining_s <= 0.0 {
            ready_casings.push(pc.clone());
            false
        } else {
            true
        }
    });
    for pc in ready_casings {
        let origin = if local_player_id == Some(pc.shooter_entity_id) {
            listener + Vec3::new(0.16, -0.14, 0.0).as_dvec3()
        } else {
            pc.pos
        };
        phys.spawn_casing(origin, pc.vel, pc.kind);
        vfx.push(Particle {
            pos_world: [origin.x, origin.y, origin.z],
            vel: pc.smoke_vel.to_array(),
            size: 0.058,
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
                c.vel.y = impact_speed * rest;
                c.vel.x *= 0.56 + rest * 0.20;
                c.vel.z *= 0.56 + rest * 0.20;
                c.ang_vel *= 0.55;
                c.bounces += 1;
                if (c.bounces == 1 || c.kind == CasingKind::Artillery152) && surf_gain > 0.02 {
                    let (gain_out, pitch_out) = if c.kind == CasingKind::Artillery152 {
                        // Match Java ShellCasingPool 152mm brass casing bounce volume & pitch.
                        ((0.45 + impact_speed * 0.12).clamp(0.45, 1.0), 1.0)
                    } else {
                        let speed_scale = (impact_speed / 3.8).clamp(0.45, 1.20);
                        (surf_gain * speed_scale, surf_pitch)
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
        if pos.distance_squared(listener) > 14.0 * 14.0 && kind != CasingKind::Artillery152 {
            continue;
        }
        let clip = kind.bounce_clip(&mut phys.casing_sequence);
        let is_plastic = kind == CasingKind::Shotgun12g;
        let surface_band = casing_surface_band(surf_kind, is_plastic) as u8;
        let (gain_final, rate_final) = if kind == CasingKind::Artillery152 {
            (gain_base.clamp(0.45, 1.0), 0.94 + phys.next_casing_u01() * 0.14)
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
                clip,
                pos,
                gain: gain_final,
                rate: rate_final,
            });
        }
    }

    // 1b. Step client-side small-arms bullets (ballistic arc + ricochet glow + flyby cue).
    let mut pending_flybys: Vec<BulletFlybyEvent> = Vec::new();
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

        // Emit one flyby event when another shooter's round whips near the listener's head.
        let is_own = local_player_id.is_some_and(|id| id == b.shooter_entity_id);
        if !is_own && !b.flyby_emitted && b.dist_traveled_m > 1.0 {
            let (closest_pt, dist2) = closest_point_on_segment(listener, b.prev_pos, b.pos);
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

        // Cull if the predicted bullet enters solid terrain (impact packet may lag by 1 tick).
        if b.age_s > 0.035
            && let Some((cols, blks)) = columns.as_deref().zip(blocks.as_deref())
        {
            let bp = BlockPos::new(
                b.pos.x.floor() as i32,
                b.pos.y.floor() as i32,
                b.pos.z.floor() as i32,
            );
            if cols.block(bp).is_ok_and(|id| {
                let f = blks.state(id).flags;
                !f.contains(BlockStateFlags::IS_AIR) && f.contains(BlockStateFlags::IS_SOLID_RENDER)
            }) {
                return false;
            }
        }
        true
    });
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
    let (shock_hit, arrived_blasts) =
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
        if phys.concussion_trauma >= 0.45 && uav.is_live_feed() {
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
            if speed0 > 1e-3 {
                let dir = v0 / speed0;
                if proj.motor_burn_s > 0.0
                    && proj.age_s < proj.motor_burn_s
                    && proj.motor_accel_mps2 > 0.0
                {
                    acc += dir * proj.motor_accel_mps2;
                }
                if proj.drag_coeff > 0.0 {
                    acc -= dir * (proj.drag_coeff * speed0 * speed0);
                }
            }
            let v1 = v0 + acc * dt;
            let avg_v = (v0 + v1) * 0.5;
            proj.pos[0] += f64::from(avg_v.x * dt);
            proj.pos[1] += f64::from(avg_v.y * dt);
            proj.pos[2] += f64::from(avg_v.z * dt);
            proj.vel = v1.to_array();
        }
        proj.age_s += dt;
        let prev_p = DVec3::from_array(proj.prev_pos);
        let ppos = DVec3::from_array(proj.pos);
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

    // 5. Render active fuel-fire patches via Slice 1 VFX & transient fire lights.
    phys.fuel_fire_vfx_accum_s += dt;
    if phys.fuel_fire_vfx_accum_s >= 0.18 && !world_state.fuel_fire_patches.is_empty() {
        phys.fuel_fire_vfx_accum_s = 0.0;
        for patch in world_state.fuel_fire_patches.iter().take(8) {
            if !patch.pos.iter().all(|v| v.is_finite()) {
                continue;
            }
            vfx.push(Particle {
                pos_world: [patch.pos[0], patch.pos[1] + 0.35, patch.pos[2]],
                vel: [0.0, 1.4, 0.0],
                size: patch.radius_m.clamp(0.4, 2.5) * 0.55,
                grow_rate: 0.6,
                color_hdr: [3.6, 1.4, 0.25],
                alpha: 0.85,
                kind: ParticleKind::Fireball,
                rot_rad: 0.0,
                gravity: -0.4,
                drag: 1.5,
                age: 0.0,
                lifetime: 0.55,
                soft_fade: 0.8,
            });
            lights.push_transient(
                DynamicLightInput::point(
                    [patch.pos[0], patch.pos[1] + 0.8, patch.pos[2]],
                    patch.radius_m.clamp(3.0, 10.0) * 2.5,
                    [1.0, 0.48, 0.14],
                    2.2,
                ),
                0.22,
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
        }];
        // Halfway through acoustic transit: no arrival event yet.
        let (shock_mid, arrived_mid) = advance_pending_blasts(&mut pending, listener, false, 0.05);
        assert_eq!(shock_mid, 0.0);
        assert!(arrived_mid.is_empty());
        assert_eq!(pending.len(), 1);

        // Acoustic wave arrives at `t = 0.10 s`.
        let (shock_arr, arrived) = advance_pending_blasts(&mut pending, listener, false, 0.055);
        assert!(pending.is_empty());
        assert_eq!(arrived.len(), 1);
        assert_eq!(arrived[0].origin, origin);
        assert!(arrived[0].kpa > 1.0 && arrived[0].kpa.is_finite());
        assert!(arrived[0].concussion > 0.1 && (arrived[0].concussion - shock_arr).abs() < 1e-6);
        assert!((arrived[0].tnt_eq_kg - 10.0).abs() < 1e-6);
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
}

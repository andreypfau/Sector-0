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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CasingKind {
    Rifle545,
    Rifle556,
    Rifle762,
    Sniper338,
    Pistol9mm,
    Pistol50Ae,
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
            _ => Self::Rifle545,
        }
    }

    #[must_use]
    fn bounce_sound(self, sequence: &mut u32) -> String {
        let bank = match self {
            Self::Rifle545 | Self::Rifle762 => "545",
            Self::Rifle556 | Self::Sniper338 | Self::Pistol9mm | Self::Pistol50Ae => "556",
            Self::Artillery152 => return "artillery/casing_152_clang.ogg".to_owned(),
        };
        // Alternating shuffle bags. Keep the sequence across frames and despawns.
        const TAKES: [u8; 12] = [1, 3, 2, 3, 1, 2, 1, 2, 3, 2, 1, 3];
        let take = TAKES[*sequence as usize % TAKES.len()];
        *sequence = (*sequence + 1) % TAKES.len() as u32;
        format!("weapon/casing_{bank}_bounce_{take}.ogg")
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
    pub casings: Vec<ShellCasing>,
    pub pending_casings: Vec<PendingCasing>,
    pub bullets: Vec<ClientBullet>,
    pub delayed_sounds: Vec<DelayedSoundEntry>,
    pub pending_blasts: Vec<PendingBlastWave>,
    pub concussion_trauma: f32,
    pub concussion_peak: f32,
    pub concussion_remaining_s: f32,
    pub concussion_duration_s: f32,
    pub fuel_fire_vfx_accum_s: f32,
}

impl SecondaryPhysicsState {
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
        _ => 5.45,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_secondary_physics_events(
    mut events: MessageReader<Sector0ServerEvent>,
    sockets: Option<Res<crate::render::geo_gbuffer::FxSockets>>,
    catalog: Option<Res<ClientWeaponCatalog>>,
    vehicle_ctrl: Res<VehicleControlState>,
    world_state: Res<Sector0ClientWorldState>,
    inf: Option<Res<crate::infantry::state::InfantryControlState>>,
    player_q: Query<&PhysicsTransform, With<Player>>,
    mut phys: ResMut<SecondaryPhysicsState>,
    mut vfx: ResMut<Sector0VfxPool>,
    mut decals: ResMut<Sector0DecalStore>,
    mut lights: ResMut<Sector0DynamicLights>,
) {
    let eye_off = inf.as_deref().map_or(0.0, |i| i.smooth_eye_offset_m);
    let listener = active_listener_world_pos(&player_q, &vehicle_ctrl, &world_state, eye_off);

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
                    let jitter = ((phys.casings.len() as f32 * 2.17).sin()) * 0.22;
                    let eject_vel = match kind {
                        CasingKind::Rifle545 => {
                            right * (2.05 + jitter) + up * (1.32 + jitter * 0.5) + fwd * 0.95
                        }
                        CasingKind::Rifle762 => {
                            right * (2.25 + jitter) + up * (1.50 + jitter * 0.5) + fwd * 1.15
                        }
                        CasingKind::Sniper338 => {
                            right * (1.65 + jitter * 0.7) + up * (1.15 + jitter * 0.4) + fwd * 0.35
                        }
                        CasingKind::Pistol9mm => {
                            right * (1.80 + jitter) + up * (1.75 + jitter * 0.5) - fwd * 0.35
                        }
                        CasingKind::Pistol50Ae => {
                            right * (2.15 + jitter) + up * (1.95 + jitter * 0.5) - fwd * 0.50
                        }
                        _ => right * (2.35 + jitter) + up * (1.45 + jitter * 0.5) + fwd * 0.70,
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
                            rot_rad: jitter * 6.0,
                            gravity: -0.25,
                            drag: 3.4,
                            age: 0.0,
                            lifetime: 0.26,
                            soft_fade: 0.15,
                        });
                    }

                    // Spawn client-side tracked bullet for pixel tracers & supersonic/subsonic flyby cues.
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
                    let (drag_coeff, tracer_ignition_m, supersonic) = ammo.map_or_else(
                        || (0.00145, 12.0, vel.length() > SPEED_OF_SOUND_MPS),
                        |a| (a.drag_coeff.max(0.0004), a.tracer_ignition_m, a.supersonic),
                    );
                    phys.spawn_bullet(ClientBullet {
                        pos: muzzle,
                        prev_pos: muzzle,
                        vel,
                        drag_coeff,
                        tracer_rgb,
                        tracer_ignition_m,
                        dist_traveled_m: 0.0,
                        supersonic,
                        caliber_mm: default_caliber_mm(shot.weapon_kind),
                        shooter_entity_id: shot.shooter_entity_id,
                        ricochet_glow_s: 0.0,
                        age_s: 0.0,
                        flyby_emitted: false,
                    });
                }
            }
            ServerMessage::WeaponBulletImpact(imp) => {
                if imp.pos.iter().all(|v| v.is_finite()) {
                    let exit = imp
                        .penetrated
                        .then_some(imp.exit_pos)
                        .flatten()
                        .map(DVec3::from_array);
                    phys.terminate_or_penetrate_bullet(
                        DVec3::from_array(imp.pos),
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
                    let dist = listener.distance(DVec3::from_array(bw.origin)) as f32;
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
                    match bw.source_kind {
                        4 => phys.enqueue_acoustic_sound("uav/shahed_explosion.ogg", dist),
                        5 => phys.enqueue_acoustic_sound("grenade/frag_blast.ogg", dist),
                        0 if bw.tnt_eq_kg >= 0.35 => {
                            phys.enqueue_acoustic_sound("grenade/frag_blast.ogg", dist)
                        }
                        _ => {}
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
                    vfx.spawn_explosion(d.pos, 4.5, Some(&mut lights), Some(&mut decals));
                }
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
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
    mut sound_requests: MessageWriter<PlaySoundRequest>,
    mut flyby_events: MessageWriter<BulletFlybyEvent>,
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

    // 1. Step shell casings (`gravity = 9.81 m/s^2`, quaternion tumble, voxel ground bounce & floor settle).
    let mut bounced_sounds = Vec::new();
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
        let hit_solid = columns
            .as_deref()
            .zip(blocks.as_deref())
            .is_some_and(|(cols, blks)| {
                let bp = BlockPos::new(
                    next.x.floor() as i32,
                    next.y.floor() as i32,
                    next.z.floor() as i32,
                );
                cols.block(bp).is_ok_and(|id| {
                    let f = blks.state(id).flags;
                    !f.contains(BlockStateFlags::IS_AIR)
                        && f.contains(BlockStateFlags::IS_SOLID_RENDER)
                })
            });
        if hit_solid && c.vel.y < 0.0 {
            if c.vel.y.abs() < 0.45 || c.bounces >= 2 {
                c.vel = Vec3::ZERO;
                c.ang_vel = Vec3::ZERO;
                c.pos.y = next.y.floor() + 1.015;
                c.resting = true;
            } else {
                c.vel.y = -c.vel.y * 0.40;
                c.vel.x *= 0.62;
                c.vel.z *= 0.62;
                c.ang_vel *= 0.55;
                c.bounces += 1;
                // The samples include their own tail. Do not layer a second full
                // volume recording on the much smaller rebound.
                if c.bounces == 1 || c.kind == CasingKind::Artillery152 {
                    bounced_sounds.push(c.kind);
                }
            }
        } else {
            c.pos = next;
        }
        true
    });
    for kind in bounced_sounds.into_iter().take(3) {
        sound_requests.write(PlaySoundRequest {
            relative_path: kind.bounce_sound(&mut phys.casing_sequence),
        });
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
        if !is_own && !b.flyby_emitted && b.dist_traveled_m > 3.5 {
            let (closest_pt, dist2) = closest_point_on_segment(listener, b.prev_pos, b.pos);
            let max_r = if b.supersonic { 9.0 } else { 4.2 };
            if dist2 < f64::from(max_r * max_r) {
                b.flyby_emitted = true;
                pending_flybys.push(BulletFlybyEvent {
                    pos: closest_pt,
                    supersonic: b.supersonic && b.vel.length() > SPEED_OF_SOUND_MPS * 0.95,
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
    for ev in pending_flybys {
        flyby_events.write(ev);
    }

    // 2. Drain speed-of-sound delayed acoustic queue (`343 m/s`).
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

    // 3. Process arriving blast waves -> Hopkinson-Cranz concussion + tinnitus + UAV auto-detach.
    let enclosed =
        is_enclosed_vehicle_seat(&vehicle_ctrl, &world_state, vehicle_catalog.as_deref());
    let mut shock_hit = 0.0_f32;
    phys.pending_blasts.retain_mut(|bw| {
        bw.remaining_s -= dt;
        if bw.remaining_s <= 0.0 {
            if !enclosed {
                let origin = DVec3::from_array(bw.origin);
                let to_listener = (listener - origin).as_vec3();
                let dist = to_listener.length();
                if dist <= bw.max_radius_m {
                    let dir_gain = sector0_ballistics::directional_factor(
                        bw.dir,
                        to_listener.to_array(),
                        bw.directivity,
                    );
                    let kpa = compute_overpressure_kpa(bw.tnt_eq_kg, dist) * dir_gain;
                    shock_hit = shock_hit.max(overpressure_to_concussion(kpa, false));
                }
            }
            false
        } else {
            true
        }
    });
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
        if !own_vehicle && !proj.crack_played && proj.caliber_mm >= 40.0 && speed > 343.0 && dist < 12.0 {
            proj.crack_played = true;
            flyby_events.write(BulletFlybyEvent {
                pos: closest_pt,
                supersonic: true,
                caliber_mm: proj.caliber_mm,
                closest_dist_m: dist,
            });
        }
        if !own_vehicle && !proj.whistle_played && proj.caliber_mm >= 100.0 && proj.vel[1] < -12.0 && dist < 65.0 {
            proj.whistle_played = true;
            sound_requests.write(PlaySoundRequest {
                relative_path: "artillery/shell_whistle.ogg".to_owned(),
            });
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
}

use bevy::prelude::*;
use glam::{DVec3, Quat, Vec3};
use mcrs_minecraft_block::definition::{BlockStateFlags, Blocks};
use mcrs_minecraft_client_world::column_store::ColumnStore;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;
use sector0_protocol::ServerMessage;

use crate::audio::PlaySoundRequest;
use crate::protocol_bridge::{Sector0ClientWorldState, Sector0ServerEvent};
use crate::render::config::Sector0RenderConfig;
use crate::render::decal_pass::Sector0DecalStore;
use crate::render::light_cluster::{DynamicLightInput, Sector0DynamicLights};
use crate::render::vfx_pass::{Particle, ParticleKind, Sector0VfxPool};
use crate::tactical::uav::UavControlState;
use crate::vehicle::control::VehicleControlState;

pub const SPEED_OF_SOUND_MPS: f32 = 343.0;
pub const MAX_SHELL_CASINGS: usize = 256;
const MAX_ACOUSTIC_DELAY_S: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CasingKind {
    Rifle545,
    Rifle556,
    Artillery152,
}

impl CasingKind {
    #[must_use]
    fn bounce_sound(self, sequence: &mut u32) -> String {
        let bank = match self {
            Self::Rifle545 => "545",
            Self::Rifle556 => "556",
            Self::Artillery152 => return "artillery/casing_152_clang.ogg".to_owned(),
        };
        // Alternating shuffle bags. Keep the sequence across frames and despawns.
        const TAKES: [u8; 12] = [1, 3, 2, 3, 1, 2, 1, 2, 3, 2, 1, 3];
        let take = TAKES[*sequence as usize % TAKES.len()];
        *sequence = (*sequence + 1) % TAKES.len() as u32;
        format!("weapon/casing_{bank}_bounce_{take}.ogg")
    }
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
    pub tnt_eq_kg: f32,
    pub max_radius_m: f32,
    pub remaining_s: f32,
}

#[derive(Resource, Default, Debug)]
pub struct SecondaryPhysicsState {
    casing_sequence: u32,
    pub casings: Vec<ShellCasing>,
    pub delayed_sounds: Vec<DelayedSoundEntry>,
    pub pending_blasts: Vec<PendingBlastWave>,
    pub concussion_trauma: f32,
    pub fuel_fire_vfx_accum_s: f32,
}

impl SecondaryPhysicsState {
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
#[must_use]
pub fn overpressure_to_concussion(kpa: f32, enclosed_vehicle: bool) -> f32 {
    let eff = if enclosed_vehicle { kpa * 0.22 } else { kpa };
    if eff < 0.85 {
        0.0
    } else if eff < 2.8 {
        0.15 + 0.25 * ((eff - 0.85) / 1.95)
    } else {
        (0.40 + 0.60 * ((eff - 2.8) / 49.2).sqrt()).clamp(0.0, 1.0)
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_secondary_physics_events(
    mut events: MessageReader<Sector0ServerEvent>,
    sockets: Option<Res<crate::render::geo_gbuffer::FxSockets>>,
    player_q: Query<&PhysicsTransform, With<Player>>,
    mut phys: ResMut<SecondaryPhysicsState>,
    mut vfx: ResMut<Sector0VfxPool>,
    mut decals: ResMut<Sector0DecalStore>,
    mut lights: ResMut<Sector0DynamicLights>,
) {
    let listener = player_q
        .iter()
        .next()
        .map(|p| DVec3::new(p.translation.x, p.translation.y + 1.62, p.translation.z))
        .unwrap_or(DVec3::ZERO);

    for ev in events.read() {
        match &ev.message {
            ServerMessage::WeaponShotBroadcast(shot) => {
                if shot.muzzle_world.iter().all(|v| v.is_finite()) {
                    let muzzle = DVec3::from_array(shot.muzzle_world);
                    let fwd = Vec3::from_array(shot.velocity).normalize_or(Vec3::NEG_Z);
                    let up_ref = if fwd.y.abs() > 0.92 { Vec3::X } else { Vec3::Y };
                    let right = fwd.cross(up_ref).normalize_or(Vec3::X);
                    let up = right.cross(fwd).normalize_or(Vec3::Y);
                    let eject_origin = sockets.as_deref().and_then(|s| s.get(shot)).map_or_else(
                        || muzzle + (right * 0.18 + fwd * 0.28 - up * 0.24).as_dvec3(),
                        |fx| fx.casing,
                    );
                    let kind = if shot.weapon_kind == 1 {
                        CasingKind::Rifle556
                    } else {
                        CasingKind::Rifle545
                    };
                    let jitter = ((phys.casings.len() as f32 * 2.17).sin()) * 0.22;
                    let eject_vel = match kind {
                        CasingKind::Rifle545 => {
                            right * (2.05 + jitter) + up * (1.32 + jitter * 0.5) + fwd * 0.95
                        }
                        _ => right * (2.35 + jitter) + up * (1.45 + jitter * 0.5) + fwd * 0.70,
                    };
                    phys.spawn_casing(eject_origin, eject_vel, kind);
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
                            tnt_eq_kg: bw.tnt_eq_kg.clamp(0.05, 500.0),
                            max_radius_m: bw.max_radius_m.clamp(5.0, 250.0),
                            remaining_s: delay,
                        });
                    }
                    if bw.source_kind == 4 {
                        phys.enqueue_acoustic_sound("uav/shahed_explosion.ogg", dist);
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
            ServerMessage::ArmorImpactEvent(ai) if ai.pos.iter().all(|v| v.is_finite()) => {
                let dist = listener.distance(DVec3::from_array(ai.pos)) as f32;
                if ai.outcome == 2 {
                    phys.enqueue_acoustic_sound("gear/ricochet_helmet_1.ogg", dist);
                } else {
                    phys.enqueue_acoustic_sound("ballistics/shrapnel_armor_ping.ogg", dist);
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
    player_q: Query<&PhysicsTransform, With<Player>>,
    mut connections: Query<&mut mcrs_minecraft_network::client::ClientConnection>,
    vehicle_ctrl: Res<VehicleControlState>,
    mut world_state: ResMut<Sector0ClientWorldState>,
    mut uav: ResMut<UavControlState>,
    mut phys: ResMut<SecondaryPhysicsState>,
    mut render_cfg: ResMut<Sector0RenderConfig>,
    mut vfx: ResMut<Sector0VfxPool>,
    mut lights: ResMut<Sector0DynamicLights>,
    mut sound_requests: MessageWriter<PlaySoundRequest>,
    mut owned_concussion: Local<bool>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.1);
    let listener = player_q
        .iter()
        .next()
        .map(|p| DVec3::new(p.translation.x, p.translation.y + 1.62, p.translation.z))
        .unwrap_or(DVec3::ZERO);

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
    let enclosed = vehicle_ctrl.is_seated();
    let mut shock_hit = 0.0_f32;
    phys.pending_blasts.retain_mut(|bw| {
        bw.remaining_s -= dt;
        if bw.remaining_s <= 0.0 {
            let dist = listener.distance(DVec3::from_array(bw.origin)) as f32;
            if dist <= bw.max_radius_m {
                let kpa = compute_overpressure_kpa(bw.tnt_eq_kg, dist);
                shock_hit = shock_hit.max(overpressure_to_concussion(kpa, enclosed));
            }
            false
        } else {
            true
        }
    });
    if shock_hit > 0.1 {
        phys.concussion_trauma = phys.concussion_trauma.max(shock_hit).min(1.0);
        sound_requests.write(PlaySoundRequest {
            relative_path: "audio/tinnitus_mild.ogg".to_owned(),
        });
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
    if phys.concussion_trauma > 0.0 {
        phys.concussion_trauma = (phys.concussion_trauma - dt * 0.14).max(0.0);
        render_cfg.concussion_strength = phys.concussion_trauma;
        *owned_concussion = true;
    } else if *owned_concussion {
        render_cfg.concussion_strength = 0.0;
        *owned_concussion = false;
    }

    // 4. Incoming artillery shell whistle & supersonic flyby crack on tracked projectiles.
    world_state.projectiles.retain(|_, p| p.age_s < 45.0);
    for proj in world_state.projectiles.values_mut() {
        proj.age_s += dt;
        let ppos = DVec3::from_array(proj.pos);
        let dist = listener.distance(ppos) as f32;
        let speed = Vec3::from_array(proj.vel).length();
        if !proj.crack_played && proj.caliber_mm >= 40.0 && speed > 343.0 && dist < 12.0 {
            proj.crack_played = true;
            sound_requests.write(PlaySoundRequest {
                relative_path: "ballistics/supersonic_crack.ogg".to_owned(),
            });
        }
        if !proj.whistle_played && proj.caliber_mm >= 100.0 && proj.vel[1] < -12.0 && dist < 65.0 {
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
        assert!(open > armor);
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
}

//! Client-side physical dropped weapons spawned when NPCs or players die.
//! Purely visual + spatial clatter foley, rendered through the existing
//! `"weapon:{id}"` geo_gbuffer asset pipeline.
use super::{Blocks, ColumnStore, DVec3, Vec3, terrain};
use bevy::prelude::{MessageReader, MessageWriter, Res, ResMut, Resource, Time};
use mcrs_minecraft_network::client::ConnectionEnded;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;
use std::collections::VecDeque;
use std::f32::consts::{FRAC_PI_2, TAU};

const MAX_DROPPED_WEAPONS: usize = 32;
/// Seconds a dropped weapon persists on the ground before despawning (5 minutes).
const DROPPED_WEAPON_TTL_S: f32 = 300.0;
const GRAVITY: f32 = 9.81;
const RADIUS: f32 = 0.075;
const RESTITUTION: f32 = 0.34;
const FRICTION: f32 = 0.58;
const SUBSTEP_DT: f32 = 1.0 / 60.0;

const CLATTER_CLIPS: [&str; 3] = [
    "weapon/tarkov_art09/ak74_mag_hit.ogg",
    "weapon/tarkov_art09/saiga_mag_hit.ogg",
    "abrams/hatch_clank.ogg",
];

#[derive(Clone, Debug)]
pub struct DroppedWeaponDraw {
    pub id: u32,
    pub spec_id: String,
    pub pos: [f64; 3],
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub roll_rad: f32,
}

struct DroppedWeapon {
    id: u32,
    spec_id: String,
    pos: DVec3,
    vel: Vec3,
    yaw_rad: f32,
    pitch_rad: f32,
    roll_rad: f32,
    ang_vel: Vec3,
    delay_s: f32,
    age_s: f32,
    bounces: u8,
    settled: bool,
    settle_roll: f32,
    seed: u32,
}

#[derive(Resource, Default)]
pub struct DroppedWeapons {
    items: VecDeque<DroppedWeapon>,
    next_id: u32,
}

impl DroppedWeapons {
    pub(crate) fn spawn(
        &mut self,
        weapon_id: &str,
        pos: DVec3,
        vel: Vec3,
        yaw_rad: f32,
        delay_s: f32,
        seed: u32,
    ) {
        if weapon_id.is_empty()
            || !pos.is_finite()
            || !vel.is_finite()
            || !yaw_rad.is_finite()
        {
            return;
        }
        let spec_id = if weapon_id.starts_with("weapon:") {
            weapon_id.to_owned()
        } else {
            format!("weapon:{weapon_id}")
        };
        while self.items.len() >= MAX_DROPPED_WEAPONS {
            self.items.pop_front();
        }
        self.next_id = self.next_id.wrapping_add(1);
        if self.next_id == 0 {
            self.next_id = 1;
        }
        let settle_roll = if (seed & 1) == 0 {
            FRAC_PI_2
        } else {
            -FRAC_PI_2
        };
        let yaw_rate = ((seed % 11) as f32 - 5.0) * 0.45;
        let pitch_rate = (((seed >> 4) % 9) as f32 - 4.0) * 0.65;
        let roll_rate = settle_roll.signum() * (3.2 + ((seed >> 8) % 5) as f32 * 0.45);
        let clamped_delay = if delay_s.is_finite() {
            delay_s.clamp(0.0, 2.0)
        } else {
            0.0
        };
        self.items.push_back(DroppedWeapon {
            id: self.next_id,
            spec_id,
            pos,
            vel: vel.clamp_length_max(12.0),
            yaw_rad: yaw_rad.rem_euclid(TAU),
            pitch_rad: 0.0,
            roll_rad: 0.0,
            ang_vel: Vec3::new(yaw_rate, pitch_rate, roll_rate),
            delay_s: clamped_delay,
            age_s: 0.0,
            bounces: 0,
            settled: false,
            settle_roll,
            seed,
        });
    }

    pub(crate) fn step(
        &mut self,
        dt: f32,
        store: &ColumnStore,
        blocks: &Blocks,
        audio: &mut Vec<(DVec3, &'static str, f32)>,
    ) {
        self.step_with_solids(
            dt,
            |pos| {
                let p = pos.floor().as_ivec3();
                store.block(BlockPos::new(p.x, p.y, p.z)).is_ok()
            },
            |origin, bounds, out| terrain::collect(store, blocks, origin, bounds, out),
            audio,
        );
    }

    fn step_with_solids(
        &mut self,
        dt: f32,
        mut is_loaded: impl FnMut(DVec3) -> bool,
        mut collect_solids: impl FnMut(DVec3, (Vec3, Vec3), &mut Vec<terrain::Solid>),
        audio: &mut Vec<(DVec3, &'static str, f32)>,
    ) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let dt = dt.clamp(0.0, 0.1);
        let mut solids = Vec::new();
        for w in &mut self.items {
            if w.delay_s > 0.0 {
                w.delay_s = (w.delay_s - dt).max(0.0);
                continue;
            }
            w.age_s += dt;
            if !is_loaded(w.pos) {
                continue;
            }
            if w.settled {
                // Wake if terrain underneath is destroyed by an explosion or digging.
                solids.clear();
                collect_solids(
                    w.pos,
                    (Vec3::new(-0.15, -0.20, -0.15), Vec3::new(0.15, 0.08, 0.15)),
                    &mut solids,
                );
                let supported = solids.iter().any(|s| {
                    s.min.x <= 0.08
                        && s.max.x >= -0.08
                        && s.min.z <= 0.08
                        && s.max.z >= -0.08
                        && s.max.y >= -RADIUS - 0.06
                        && s.min.y <= 0.05
                });
                if !supported {
                    w.settled = false;
                    w.bounces = w.bounces.min(1);
                } else {
                    continue;
                }
            }

            let steps = ((dt / SUBSTEP_DT).ceil() as u32).clamp(1, 6);
            let h = dt / steps as f32;
            for _ in 0..steps {
                w.vel.y -= GRAVITY * h;
                w.vel *= (1.0 - 0.35 * h).max(0.0);
                let disp = w.vel * h;
                let lo = disp.min(Vec3::ZERO) - Vec3::splat(RADIUS + 0.05);
                let hi = disp.max(Vec3::ZERO) + Vec3::splat(RADIUS + 0.05);
                solids.clear();
                collect_solids(w.pos, (lo, hi), &mut solids);

                let mut next_local = disp;
                let mut hit_floor = false;
                let mut impact_speed = 0.0_f32;
                for s in &solids {
                    let closest = next_local.clamp(s.min, s.max);
                    let diff = next_local - closest;
                    let d2 = diff.length_squared();
                    if d2 >= RADIUS * RADIUS {
                        continue;
                    }
                    let normal = if d2 > 1e-10 {
                        let d = d2.sqrt();
                        let n = diff / d;
                        next_local += n * (RADIUS - d);
                        n
                    } else {
                        let before = next_local;
                        s.resolve(&mut next_local, RADIUS, Vec3::ZERO);
                        (next_local - before).normalize_or(Vec3::Y)
                    };
                    let vn = -w.vel.dot(normal);
                    if normal.y > 0.6 {
                        hit_floor = true;
                        impact_speed = impact_speed.max(vn.max(0.0));
                    } else if normal.y.abs() <= 0.6 {
                        if vn > 0.0 {
                            w.vel += normal * ((1.0 + RESTITUTION * 0.85) * vn);
                            w.ang_vel *= 0.7;
                        }
                    } else if w.vel.y > 0.0 {
                        w.vel.y = -w.vel.y * 0.25;
                    }
                }
                w.pos += next_local.as_dvec3();

                if hit_floor {
                    if w.bounces < 2 && impact_speed >= 0.45 {
                        let clip = CLATTER_CLIPS
                            [(w.seed.wrapping_add(u32::from(w.bounces)) as usize) % CLATTER_CLIPS.len()];
                        let gain = (0.18 + (impact_speed / 6.0).clamp(0.0, 1.0) * 0.34)
                            * if w.bounces == 0 { 1.0 } else { 0.62 };
                        audio.push((w.pos, clip, gain));
                    }
                    w.bounces = w.bounces.saturating_add(1);
                    w.vel.x *= FRICTION;
                    w.vel.z *= FRICTION;
                    if w.bounces <= 2 && impact_speed * RESTITUTION >= 0.35 {
                        w.vel.y = impact_speed * RESTITUTION;
                        w.ang_vel *= 0.45;
                    } else {
                        w.vel = Vec3::ZERO;
                        w.ang_vel = Vec3::ZERO;
                        w.pitch_rad = 0.0;
                        w.roll_rad = w.settle_roll;
                        w.settled = true;
                        break;
                    }
                } else {
                    w.yaw_rad = (w.yaw_rad + w.ang_vel.x * h).rem_euclid(TAU);
                    w.pitch_rad = (w.pitch_rad + w.ang_vel.y * h).clamp(-1.4, 1.4);
                    w.roll_rad += w.ang_vel.z * h;
                    if w.bounces > 0 {
                        let settle_t = (10.0 * h).clamp(0.0, 1.0);
                        w.pitch_rad += (0.0 - w.pitch_rad) * settle_t;
                        w.roll_rad += (w.settle_roll - w.roll_rad) * settle_t;
                    }
                }
            }
            if w.pos.y < -256.0 {
                w.age_s = DROPPED_WEAPON_TTL_S;
            }
        }
        self.items.retain(|w| w.age_s < DROPPED_WEAPON_TTL_S);
    }

    pub(crate) fn iter_draws(&self) -> impl Iterator<Item = DroppedWeaponDraw> + '_ {
        self.items
            .iter()
            .filter(|w| w.delay_s <= 0.0)
            .map(|w| DroppedWeaponDraw {
                id: w.id,
                spec_id: w.spec_id.clone(),
                pos: w.pos.to_array(),
                yaw_rad: w.yaw_rad,
                pitch_rad: w.pitch_rad,
                roll_rad: w.roll_rad,
            })
    }

    pub(crate) fn clear(&mut self) {
        self.items.clear();
        self.next_id = 0;
    }
}

pub(in crate::render::geo_gbuffer) fn step_system(
    time: Res<Time>,
    mut ended: MessageReader<ConnectionEnded>,
    mut dropped: ResMut<DroppedWeapons>,
    columns: Option<Res<ColumnStore>>,
    blocks: Option<Res<Blocks>>,
    mut sounds: MessageWriter<crate::audio::SpatialSound>,
) {
    if ended.read().count() > 0 {
        dropped.clear();
        return;
    }
    let (Some(store), Some(blocks)) = (columns.as_deref(), blocks.as_deref()) else {
        return;
    };
    let mut audio = Vec::new();
    dropped.step(time.delta_secs(), store, blocks, &mut audio);
    for (pos, clip, gain) in audio {
        let rate = 0.94 + ((pos.x.to_bits() as u32 ^ pos.z.to_bits() as u32) % 13) as f32 * 0.01;
        sounds.write(crate::audio::SpatialSound {
            npc_fall: None,
            clip: clip.into(),
            pos,
            gain,
            rate,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat_floor(origin: DVec3, _bounds: (Vec3, Vec3), out: &mut Vec<terrain::Solid>) {
        // World floor slab covering y in [-1, 0].
        let shift = (-origin).as_vec3();
        out.push(terrain::Solid::new(
            shift + Vec3::new(-32.0, -1.0, -32.0),
            shift + Vec3::new(32.0, 0.0, 32.0),
        ));
    }

    #[test]
    fn dropped_weapon_bounces_twice_emits_clatter_and_settles_flat_on_side() {
        let mut dropped = DroppedWeapons::default();
        dropped.spawn(
            "ak12_2023",
            DVec3::new(0.0, 1.25, 0.0),
            Vec3::new(0.9, 0.7, 0.0),
            0.5,
            0.0,
            42,
        );
        let initial: Vec<_> = dropped.iter_draws().collect();
        assert_eq!(initial.len(), 1);
        assert_eq!(initial[0].spec_id, "weapon:ak12_2023");

        let mut audio = Vec::new();
        for _ in 0..180 {
            dropped.step_with_solids(1.0 / 60.0, |_| true, flat_floor, &mut audio);
        }
        assert_eq!(audio.len(), 2, "expected exactly 2 clatter bounces, got {audio:?}");
        assert!(audio.iter().all(|(_, clip, _)| CLATTER_CLIPS.contains(clip)));
        assert!(
            audio[1].2 < audio[0].2,
            "second bounce gain ({}) must be quieter than first ({})",
            audio[1].2,
            audio[0].2
        );

        let settled: Vec<_> = dropped.iter_draws().collect();
        assert_eq!(settled.len(), 1);
        assert!(settled[0].pos[1] >= 0.04 && settled[0].pos[1] <= 0.14);
        assert!(settled[0].pitch_rad.abs() < 1e-4);
        assert!(
            (settled[0].roll_rad.abs() - FRAC_PI_2).abs() < 1e-4,
            "expected flat side roll ±FRAC_PI_2, got {}",
            settled[0].roll_rad
        );
        assert!(dropped.items[0].settled);

        // Removing the floor beneath a settled weapon wakes it into a crater drop.
        for _ in 0..30 {
            dropped.step_with_solids(1.0 / 60.0, |_| true, |_, _, _| {}, &mut audio);
        }
        assert!(dropped.items[0].pos.y < -0.5);
    }

    #[test]
    fn dropped_weapons_respect_delay_prefix_cap_32_and_ttl_60s() {
        let mut dropped = DroppedWeapons::default();
        dropped.spawn(
            "weapon:m4a1_block2",
            DVec3::new(0.0, 1.0, 0.0),
            Vec3::ZERO,
            0.0,
            0.14,
            1,
        );
        // Unreleased during delay_s.
        assert_eq!(dropped.iter_draws().count(), 0);
        let mut audio = Vec::new();
        dropped.step_with_solids(0.08, |_| true, flat_floor, &mut audio);
        assert_eq!(dropped.iter_draws().count(), 0);
        dropped.step_with_solids(0.08, |_| true, flat_floor, &mut audio);
        let draws: Vec<_> = dropped.iter_draws().collect();
        assert_eq!(draws.len(), 1);
        assert_eq!(draws[0].spec_id, "weapon:m4a1_block2");

        // Cap at 32 evicting oldest entries first.
        dropped.clear();
        for i in 0..40u32 {
            dropped.spawn(
                "svds",
                DVec3::new(f64::from(i), 1.0, 0.0),
                Vec3::ZERO,
                0.0,
                0.0,
                i,
            );
        }
        let draws: Vec<_> = dropped.iter_draws().collect();
        assert_eq!(draws.len(), MAX_DROPPED_WEAPONS);
        assert_eq!(draws.first().unwrap().id, 9);
        assert_eq!(draws.last().unwrap().id, 40);

        // TTL expires all entries after 300.0 s.
        for _ in 0..3005 {
            dropped.step_with_solids(0.1, |_| true, flat_floor, &mut audio);
        }
        assert_eq!(dropped.iter_draws().count(), 0);
    }
}

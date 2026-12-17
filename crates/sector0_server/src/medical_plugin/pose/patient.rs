//! Keep the server's patient pose alive from loss of balance through recovery.
//! The client already applies yaw to these frames, unlike upright poses.
use super::{PosePlayers, TickBrokenBlocks, TreatmentFrame};
use glam::{DVec3, IVec3, Vec3};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_player::player_network_id;
use mcrs_minecraft_engine_world::world::storage::view::DimensionView;
use mcrs_minecraft_volume::BlockVolume;
use mcrs_voxel::BlockPos;
use sector0_medical::{
    LifeState,
    body_pose::{
        BaseMotion, Frames,
        balance::Balance,
        fall::{Body, Solid},
    },
};
use sector0_weapons::PlayerStance;
use std::collections::HashMap;

struct Patient {
    tick: u32,
    feet: DVec3,
    motion: Balance,
    yaw: f32,
}

struct CorpseSim {
    tick: u32,
    generation: u16,
    event_seq: u32,
    feet: DVec3,
    body: Body,
    frames: Frames,
}

#[derive(Default)]
pub(super) struct Falls {
    live: HashMap<u32, Patient>,
    corpses: HashMap<u64, CorpseSim>,
    solids: Vec<Solid>,
}

/// World offsets use f64 until after subtraction. Keep the client's
/// traversal order because the last contact can affect the next one.
fn collect(
    view: &DimensionView<'_>,
    blocks: &Blocks,
    broken: &TickBrokenBlocks,
    feet: DVec3,
    bounds: (Vec3, Vec3),
    out: &mut Vec<Solid>,
) {
    out.clear();
    let a = (feet + bounds.0.as_dvec3()).floor().as_ivec3() - IVec3::Y;
    let b = (feet + bounds.1.as_dvec3()).floor().as_ivec3();
    for x in a.x..=b.x {
        for z in a.z..=b.z {
            for y in a.y..=b.y {
                if broken.0.contains(&[x, y, z]) {
                    continue;
                }
                let Ok(id) = view.block(BlockPos::new(x, y, z)) else {
                    continue;
                };
                let offset = (IVec3::new(x, y, z).as_dvec3() - feet).as_vec3();
                for shape in blocks.0.shape(blocks.0.state(id).collision_shape) {
                    let s = Solid::new(
                        offset + Vec3::from_array(shape.min.to_array()),
                        offset + Vec3::from_array(shape.max.to_array()),
                    );
                    if s.max.cmpge(bounds.0).all() && s.min.cmple(bounds.1).all() {
                        out.push(s);
                    }
                }
            }
        }
    }
}

impl Falls {
    pub(super) fn frames(&self, id: u32) -> Option<Box<Frames>> {
        let patient = self.live.get(&id)?;
        patient.motion.palette(patient.yaw, false)
    }

    pub(super) fn update(
        &mut self,
        tick: u32,
        players: &PosePlayers<'_, '_>,
        previous: &HashMap<u32, (TreatmentFrame, Frames)>,
        terrain: Option<(&DimensionView<'_>, &Blocks)>,
        broken: &TickBrokenBlocks,
    ) {
        for (owner, tf, stance, medical, posture) in players.iter() {
            let (mut phase, impulse) = posture.wire_posture_and_impulse();
            let id = player_network_id(owner.0) as u32;
            match medical.0.life_state {
                LifeState::Dead => continue,
                LifeState::Downed { .. } => phase = 1,
                LifeState::Alive if phase != 1 && !self.live.contains_key(&id) => continue,
                _ => {}
            }
            let feet = DVec3::from_array(tf.translation.to_array());
            let yaw = std::f32::consts::PI - tf.rotation.yaw().to_radians();
            let pitch = -tf.rotation.pitch().to_radians();
            if !feet.is_finite() || !yaw.is_finite() || !pitch.is_finite() {
                continue;
            }
            let patient = self.live.entry(id).or_insert_with(|| Patient {
                tick,
                feet,
                yaw,
                motion: Balance::default(),
            });
            if patient.tick.wrapping_add(1) != tick || patient.feet.distance_squared(feet) > 4. {
                patient.motion = Balance::default();
            }
            patient.tick = tick;
            patient.feet = feet;
            patient.yaw = yaw;
            let impulse = Vec3::from_array(impulse);
            patient.motion.advance(
                (phase, impulse),
                yaw,
                false,
                0.05,
                || {
                    if let Some((frame, skin)) = previous.get(&id)
                        && frame.tick.wrapping_add(1) == tick
                        && frame.feet.distance_squared(feet) <= 4.
                    {
                        // Previous treatment frames are already in world axes.
                        let local = skin.map(|m| glam::Mat4::from_rotation_y(-yaw) * m);
                        return Body::from_pose(
                            &local,
                            false,
                            yaw,
                            frame.base.prone,
                            frame.base.phase,
                            None,
                            impulse,
                        );
                    }
                    let stance = stance.map_or(PlayerStance::Standing, |s| s.controller.current);
                    let base = BaseMotion {
                        pitch,
                        crouch: f32::from(stance == PlayerStance::Crouching),
                        prone: f32::from(stance == PlayerStance::Prone),
                        ..Default::default()
                    };
                    Body::from_pose(
                        &base.solve(None),
                        false,
                        yaw,
                        base.prone,
                        base.phase,
                        None,
                        impulse,
                    )
                },
                |body, dt| {
                    let Some((view, blocks)) = terrain else {
                        return;
                    };
                    collect(
                        view,
                        blocks,
                        broken,
                        feet,
                        body.bounds(dt),
                        &mut self.solids,
                    );
                    if !self.solids.is_empty() {
                        body.advance_on(dt, &self.solids);
                    }
                },
            );
        }
        self.live
            .retain(|_, patient| patient.tick == tick && patient.motion.active());
    }

    pub(super) fn corpse_frames(&self, is_player: bool, id: u32) -> Option<(DVec3, &Frames)> {
        let key = (u64::from(is_player) << 32) | u64::from(id);
        let sim = self.corpses.get(&key)?;
        Some((sim.feet, &sim.frames))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn step_corpse(
        &mut self,
        tick: u32,
        is_player: bool,
        id: u32,
        generation: u16,
        event_seq: u32,
        feet: DVec3,
        s0_yaw: f32,
        prone: bool,
        stagger: Option<u8>,
        impulse: Vec3,
        terrain: Option<(&DimensionView<'_>, &Blocks)>,
        broken: &TickBrokenBlocks,
    ) {
        if !feet.is_finite() || !s0_yaw.is_finite() {
            return;
        }
        let key = (u64::from(is_player) << 32) | u64::from(id);
        let needs_spawn = self
            .corpses
            .get(&key)
            .is_none_or(|c| c.generation != generation || c.feet.distance_squared(feet) > 9.0);
        if needs_spawn {
            let base = BaseMotion {
                prone: f32::from(prone),
                ..Default::default()
            };
            // Match client `fall/npc.rs` blast impulse clamp (8.5 m/s) so server posed hitboxes
            // settle in the exact same spot as the rendered ragdoll after Shahed/FPV blasts.
            let sim_impulse = if is_player {
                impulse
            } else {
                impulse.clamp_length_max(8.5)
            };
            let body = Body::from_pose(
                &base.solve(None),
                false,
                s0_yaw,
                base.prone,
                0.0,
                stagger.map(u32::from),
                sim_impulse,
            );
            let frames = body.palette();
            self.corpses.insert(
                key,
                CorpseSim {
                    tick,
                    generation,
                    event_seq,
                    feet,
                    body,
                    frames,
                },
            );
        }
        let Some(sim) = self.corpses.get_mut(&key) else {
            return;
        };
        let delta = (feet - sim.feet).as_vec3();
        sim.feet = feet;
        sim.tick = tick;
        if delta.length_squared() > 1e-8 {
            if sim.body.variant().is_some() {
                sim.body.carry_root(delta);
                if delta.y.abs() > 1e-4 {
                    sim.body.shift_origin(Vec3::new(0.0, delta.y, 0.0));
                }
            } else {
                sim.body.shift_origin(delta);
            }
        }
        if event_seq != sim.event_seq {
            sim.event_seq = event_seq;
            if impulse.is_finite() && impulse.length_squared() > 1e-4 {
                if impulse.length() >= 4.5 {
                    sim.body.kick_blast(impulse);
                } else {
                    let chest = sim.body.chest();
                    sim.body.hit_joint_impulse(chest, impulse, false);
                }
            } else {
                sim.body.wake();
            }
        }
        if !sim.body.settled() {
            if let Some((view, blocks)) = terrain {
                collect(
                    view,
                    blocks,
                    broken,
                    feet,
                    sim.body.bounds(0.05),
                    &mut self.solids,
                );
                if !self.solids.is_empty() {
                    sim.body.advance_on(0.05, &self.solids);
                } else {
                    sim.body.advance(0.05, |_| Some(0.0));
                }
            } else {
                sim.body.advance(0.05, |_| Some(0.0));
            }
            sim.frames = sim.body.palette();
        }
    }

    pub(super) fn prune_corpses(&mut self, tick: u32) {
        self.corpses.retain(|_, sim| sim.tick == tick);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::npc_plugin::stagger_head_dir_rad;
    use sector0_medical::{BodyZone, body_pose::skin_contact};

    #[test]
    fn corpse_sim_head_shot_hits_head_not_leg_on_backward_fall() {
        let feet = DVec3::new(10.0, 0.0, 10.0);
        // Sector-0 yaw=0 faces -Z; NPC yaw=PI also faces -Z.
        // Backward staggers (k=1, 11, 14) tip the head toward +Z (behind the facing direction).
        for stagger in [1_u8, 11, 14] {
            let head_dir = stagger_head_dir_rad(std::f32::consts::PI, Some(stagger), false, [0.0; 3]);
            assert!(
                head_dir.cos() > 0.7,
                "stagger {stagger} should tip head toward +Z, got cos={:.3}",
                head_dir.cos()
            );

            let mut falls = Falls::default();
            let broken = TickBrokenBlocks::default();
            for tick in 1..=60_u32 {
                falls.step_corpse(
                    tick,
                    false,
                    77,
                    1,
                    0,
                    feet,
                    0.0,
                    false,
                    Some(stagger),
                    Vec3::ZERO,
                    None,
                    &broken,
                );
            }
            let (sim_feet, frames) = falls.corpse_frames(false, 77).expect("corpse sim present");
            let head_world = sim_feet + frames[0].w_axis.truncate().as_dvec3();
            let from = head_world + DVec3::new(0.0, 1.4, 0.0);
            let to = head_world - DVec3::new(0.0, 0.6, 0.0);
            let (_, hit) = skin_contact(frames, false, (from - sim_feet).as_vec3(), (to - sim_feet).as_vec3())
                .expect("vertical shot through rendered corpse head must register");
            assert_eq!(
                hit.zone,
                BodyZone::Head,
                "stagger {stagger}: shot at rendered corpse head hit {:?} instead of Head",
                hit.zone
            );
        }
    }

    #[test]
    fn shahed_blast_flung_corpse_beyond_3_5m_remains_shootable_via_corpse_contact() {
        let feet = DVec3::new(10.0, 0.0, 10.0);
        let mut bodies = crate::medical_plugin::pose::TreatmentBodies::default();
        let broken = TickBrokenBlocks::default();
        // 1) Player corpse flung by Shahed 45 kg blast + secondary shock travels well beyond old 3.5 m box.
        for tick in 1..=60_u32 {
            let seq = if tick >= 15 { 2 } else { 1 };
            bodies.falls.step_corpse(
                tick,
                true,
                88,
                1,
                seq,
                feet,
                0.0,
                false,
                None,
                Vec3::new(18.0, 5.5, 0.0),
                None,
                &broken,
            );
            bodies.falls.step_corpse(
                tick,
                false,
                89,
                1,
                1,
                feet,
                0.0,
                false,
                None,
                Vec3::new(18.0, 5.5, 0.0),
                None,
                &broken,
            );
        }
        let (p_feet, p_frames) = bodies.falls.corpse_frames(true, 88).expect("player blast sim");
        let p_torso = p_feet + p_frames[1].w_axis.truncate().as_dvec3();
        assert!(
            p_torso.distance(p_feet) > 4.0,
            "player blast ragdoll should travel beyond old 3.5 m rejection box, dist={:.2}m",
            p_torso.distance(p_feet)
        );
        let p_hit = crate::medical_plugin::pose::corpse_contact(
            Some(&bodies),
            true,
            88,
            feet,
            p_torso + DVec3::new(0.0, 1.5, 0.0),
            p_torso - DVec3::new(0.0, 0.6, 0.0),
        );
        assert!(
            matches!(p_hit, Some(Some(_))),
            "shot at Shahed-flung player corpse torso must hit posed ragdoll, got {p_hit:?}"
        );
        // 2) NPC blast corpse (clamped to client 8.5 m/s) also stays shootable where it lands.
        let (n_feet, n_frames) = bodies.falls.corpse_frames(false, 89).expect("npc blast sim");
        let n_torso = n_feet + n_frames[1].w_axis.truncate().as_dvec3();
        let n_hit = crate::medical_plugin::pose::corpse_contact(
            Some(&bodies),
            false,
            89,
            feet,
            n_torso + DVec3::new(0.0, 1.5, 0.0),
            n_torso - DVec3::new(0.0, 0.6, 0.0),
        );
        assert!(
            matches!(n_hit, Some(Some(_))),
            "shot at Shahed-flung NPC corpse torso must hit posed ragdoll, got {n_hit:?}"
        );
    }
}

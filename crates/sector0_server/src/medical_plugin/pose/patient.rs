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

#[derive(Default)]
pub(super) struct Falls {
    live: HashMap<u32, Patient>,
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
}

//! Server-side avatar samples for active treatments. The frames are relative
//! to the feet and already include yaw. They do not replace movement bounds.
use super::{MedicalRuntimeState, TickBrokenBlocks, is_block_solid};
use crate::weapon_plugin::PlayerStanceServerState;
use bevy_ecs::prelude::{Entity, Query, Res, ResMut, Resource, Single, With};
use mcrs_minecraft_block::definition::Blocks;
use mcrs_minecraft_engine_player::player_network_id;
use mcrs_minecraft_engine_world::{
    entity::{physics::Transform, player::Player},
    session::Owner,
    world::{dimension::Dimension, storage::view::WorldView},
};
use sector0_medical::body_pose::{
    BaseMotion, Frames, TimedTreatment, TreatmentMotion, front_obstruction,
};
use sector0_weapons::PlayerStance;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug)]
pub struct TreatmentFrame {
    session: u32,
    tick: u32,
    crouch_target: f32,
    pub feet: glam::DVec3,
    pub base: BaseMotion,
    pub motion: TreatmentMotion,
}
impl TreatmentFrame {
    fn at(
        feet: glam::DVec3,
        yaw_deg: f32,
        pitch_deg: f32,
        stance: PlayerStance,
        task: TimedTreatment,
        tick: u32,
        solid: impl Fn(i32, i32, i32) -> bool,
    ) -> Self {
        let yaw = std::f32::consts::PI - yaw_deg.to_radians();
        let base = BaseMotion {
            yaw,
            pitch: -pitch_deg.to_radians(),
            crouch: f32::from(stance == PlayerStance::Crouching),
            prone: f32::from(stance == PlayerStance::Prone),
            wall: front_obstruction(feet, yaw, &solid),
            space: sector0_medical::body_pose::BodySpace::sample(feet, yaw, solid),
            ..Default::default()
        };
        Self {
            session: 0,
            tick,
            crouch_target: base.crouch,
            feet,
            base,
            motion: task.sample(tick, 0., None),
        }
    }
    pub fn frames(self, slim: bool) -> Frames {
        BaseMotion { slim, ..self.base }.solve(Some(self.motion))
    }
}

/// Logical dimensions own independent simulation clocks and entity lists.
#[derive(Resource, Default)]
pub struct TreatmentBodies {
    pub tick: u32,
    pub players: HashMap<u32, TreatmentFrame>,
}

impl TreatmentBodies {
    fn store(&mut self, actor: u32, session: u32, mut frame: TreatmentFrame) -> TreatmentFrame {
        frame.session = session;
        frame.tick = self.tick;
        if let Some(prev) = self.players.get(&actor)
            && prev.session == session
            && prev.tick.wrapping_add(1) == self.tick
        {
            // The clients approach the target at the same rate. A stance packet
            // received within this step represents half a tick on average.
            let dt = if prev.crouch_target == frame.crouch_target {
                0.05_f32
            } else {
                0.025
            };
            frame.base.crouch = frame.crouch_target
                + (prev.base.crouch - frame.crouch_target)
                    * (-sector0_medical::body_pose::TREATMENT_CROUCH_RATE * dt).exp();
        }
        self.players.insert(actor, frame);
        frame
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn sample(
    runtime: Res<MedicalRuntimeState>,
    mut bodies: ResMut<TreatmentBodies>,
    dimension: Single<Entity, With<Dimension>>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    broken: Res<TickBrokenBlocks>,
    players: Query<(&Owner, &Transform, Option<&PlayerStanceServerState>), With<Player>>,
) {
    let tick = runtime.sync_tick;
    bodies.tick = tick;
    if runtime.holds.is_empty() {
        bodies.players.clear();
        return;
    }
    let view = world.get(*dimension);
    for (owner, tf, stance) in &players {
        let actor = player_network_id(owner.0) as u32;
        let Some(hold) = runtime.holds.get(&actor) else {
            continue;
        };
        let Some(task) = hold.session.timed_treatment() else {
            continue;
        };
        let feet = glam::DVec3::from_array(tf.translation.to_array());
        let yaw = tf.rotation.yaw();
        let pitch = tf.rotation.pitch();
        if !feet.is_finite() || !yaw.is_finite() || !pitch.is_finite() {
            continue;
        }
        let stance = stance.map_or(PlayerStance::Standing, |s| s.controller.current);
        let frame = TreatmentFrame::at(feet, yaw, pitch, stance, task, tick, |x, y, z| {
            view.as_ref()
                .zip(blocks.as_deref())
                .is_some_and(|(v, b)| is_block_solid(v, b, Some(&broken.0), x, y, z))
        });
        let _sampled = bodies.store(actor, hold.session.session_id, frame);
        #[cfg(debug_assertions)]
        if std::env::var("SECTOR0_QA_POSE").as_deref() == Ok("1") {
            // Trace both skin widths. The skin is presentation metadata
            // and cannot be selected by the player to change gameplay.
            use std::io::Write;
            let frame = _sampled;
            let points = |slim| {
                frame
                    .frames(slim)
                    .map(|m| (feet + m.w_axis.truncate().as_dvec3()).to_array())
            };
            let data = serde_json::json!({"actor":actor,"session":hold.session.session_id,
                "tick":tick,"start":task.started_tick,"elapsed":task.elapsed_ticks(tick),
                "duration":task.duration_ticks,"stance":stance.wire_tag(),"wall":frame.base.wall,
                "standard":points(false),"slim":points(true)});
            let _ = writeln!(std::io::stdout().lock(), "S0_POSE {data}");
        }
    }
    bodies.players.retain(|_, frame| frame.tick == tick);
}

#[cfg(test)]
mod tests {
    use super::*;
    use sector0_medical::{BodyZone, MedItemKind};
    #[test]
    fn stance_change_blends_for_same_session_only() {
        let task = TimedTreatment {
            started_tick: 10,
            duration_ticks: 61,
            item: MedItemKind::AsepticBandage,
            zone: BodyZone::RightLeg,
            other: false,
        };
        let sample = |tick, stance| {
            TreatmentFrame::at(glam::DVec3::ZERO, 0., 0., stance, task, tick, |_, _, _| {
                false
            })
        };
        let mut bodies = TreatmentBodies::default();
        bodies.tick = 10;
        bodies.store(1, 7, sample(10, PlayerStance::Standing));
        bodies.tick = 11;
        let first = bodies.store(1, 7, sample(11, PlayerStance::Crouching));
        assert!((0.17..0.19).contains(&first.base.crouch));
        bodies.tick = 12;
        let next = bodies.store(1, 7, sample(12, PlayerStance::Crouching));
        assert!((0.44..0.46).contains(&next.base.crouch));
        bodies.tick = 13;
        let back = bodies.store(1, 7, sample(13, PlayerStance::Standing));
        assert!(back.base.crouch > 0. && back.base.crouch < next.base.crouch);
        bodies.tick = 14;
        assert_eq!(
            bodies
                .store(1, 8, sample(14, PlayerStance::Standing))
                .base
                .crouch,
            0.
        );
        bodies.tick = 16;
        assert_eq!(
            bodies
                .store(1, 8, sample(16, PlayerStance::Crouching))
                .base
                .crouch,
            1.
        );
    }

    #[test]
    fn authoritative_pose_follows_only_server_ticks_and_uses_the_wall_probe() {
        let task = TimedTreatment {
            started_tick: 100,
            duration_ticks: 60,
            item: MedItemKind::AsepticBandage,
            zone: BodyZone::RightLeg,
            other: false,
        };
        let eye = glam::DVec3::new(0.5, -60., 24.62);
        let sample = |tick, blocked| {
            TreatmentFrame::at(
                eye,
                0.,
                0.,
                PlayerStance::Standing,
                task,
                tick,
                |_, y, z| blocked && y >= -60 && z == 25,
            )
        };
        let open = sample(130, false);
        let tucked = sample(130, true);
        assert_eq!(open.motion.progress, 0.5);
        assert_eq!(open.base.wall, 0.);
        assert_eq!(tucked.base.wall, 1.);
        assert_eq!(open.feet, tucked.feet);
        let f = open.frames(false);
        let w = tucked.frames(false);
        assert!(f[2].w_axis.z > w[2].w_axis.z + 0.25);
        assert!(
            f[7].w_axis
                .distance(sample(100, false).frames(false)[7].w_axis)
                > 0.3
        );
        assert!(w.iter().all(|m| m.is_finite()));
        assert!(tucked.frames(true)[5].w_axis.distance(w[5].w_axis) > 0.02);
    }
}

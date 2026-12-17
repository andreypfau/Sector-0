//! Authoritative samples for ordinary movement. These never write to the
//! network transform or movement envelope, even while a roll clears a wall.
use super::{BaseMotion, Frames, PlayerStance, PlayerStanceServerState};
use crate::weapon_plugin::PlayerWeaponRuntime;
use glam::{DVec3, Quat, Vec3};
use mcrs_minecraft_engine_player::PlayerSprinting;
use sector0_medical::body_pose::{
    BodySpace,
    footwork::Footwork,
    locomotion::{Turn, articulate},
    prop::Provision,
};
use sector0_protocol::motion::{self as wire, Motion};

#[derive(Default)]
pub(super) struct Track {
    feet: Footwork,
    pub last: Motion,
    pub body: Frames,
    pub base: BaseMotion,
    recent_speed: [f32; 8],
    running: bool,
    slowing: bool,
    sampled: bool,
    send: bool,
}
impl TreatmentBodies {
    /// Use the position from the same fixed tick as the feet. Trail
    /// publishing may precede the next pose update in this dimension.
    pub(crate) fn trail_sample(&self, owner: Owner) -> Option<Motion> {
        let id = player_network_id(owner.0) as u32;
        let sample = self.travel.get(&id)?.last;
        (sample.tick == self.tick).then_some(sample)
    }
}

#[derive(Default, Clone, Copy)]
struct Input {
    actor: u32,
    tick: u32,
    pos: DVec3,
    yaw: f32,
    pitch: f32,
    prone: bool,
    crouch: bool,
    sprint: bool,
    action: u8,
    progress: f32,
    anchor: Vec3,
    heading: f32,
    provision: Option<Provision>,
    space: BodySpace,
}

impl Track {
    fn sample(&mut self, p: Input) {
        let shifted = p.pos - DVec3::from_array(self.last.feet);
        let reset = !self.sampled
            || self.last.tick.wrapping_add(1) != p.tick
            || self.last.actor != p.actor
            || shifted.length_squared() > 1.44;
        if reset {
            self.feet = Footwork::default();
            self.recent_speed.fill(0.);
            self.running = false;
            self.base = BaseMotion {
                prone: f32::from(p.prone),
                crouch: f32::from(p.crouch),
                ..Default::default()
            };
        }
        let speed = if reset {
            0.
        } else {
            shifted.with_y(0.).length() as f32 * 20.
        };
        // A 30 Hz client often delivers two positions in one tick, then
        // none in the next. Keep the pose through two gaps but advance the
        // feet only by the actual displacement in this tick.
        self.recent_speed.rotate_right(1);
        self.recent_speed[0] = speed;
        let [now, last, older, ..] = self.recent_speed;
        let pace = now.max(last).max(older);
        // Some clients run without setting PlayerSprinting. Count six
        // ticks of travel. If the oldest displacement is a batch, include
        // the adjacent gap so that three walking steps cannot start a run.
        let gaps = self.recent_speed[6..]
            .iter()
            .take_while(|&&v| v < 0.001)
            .count();
        let mean = self.recent_speed[..6].iter().sum::<f32>() / (6 + gaps) as f32;
        let ordinary_run = |v: f32| (5.2..6.4).contains(&v);
        // A regular stride and another fast update can lead the average.
        let quick = ordinary_run(now) && (ordinary_run(last) || now + last + older > 3. * 5.2);
        if p.prone || p.crouch || pace <= 2.2 {
            self.running = false;
            self.slowing = false;
        } else if p.sprint || mean > 5.2 || quick {
            self.running = true;
            self.slowing = false;
        } else if self.running && now > 0.001 {
            // A gap while accelerating can briefly pull the mean below
            // walking speed. Confirm a slowdown on two actual updates.
            self.running = !self.slowing || mean > 4.5;
            self.slowing = mean <= 4.5;
        }
        let m = &mut self.base;
        let smooth = |x: &mut f32, target: f32, rate: f32| {
            *x += (target - *x) * (1. - (-0.05 * rate).exp());
            if (*x - target).abs() < 0.0005 {
                *x = target;
            }
        };
        m.space = p.space;
        m.pitch = p.pitch;
        m.yaw = p.yaw;
        smooth(&mut m.prone, f32::from(p.prone), 6.7);
        smooth(&mut m.crouch, f32::from(p.crouch), 8.);
        smooth(
            &mut m.moving,
            sector0_medical::body_pose::gait::strength(pace, m.prone),
            14.,
        );
        smooth(&mut m.sprint, f32::from(self.running), 12.);
        m.parkour_kind = match p.action {
            wire::MANTLE => 1,
            wire::VAULT => 2,
            wire::CLIMB => 3,
            _ => 0,
        };
        m.climbing = m.parkour_kind != 0;
        m.progress = p.progress;
        let local = Quat::from_rotation_y(-p.yaw);
        let forward = Quat::from_rotation_y(p.heading);
        let edge = local * p.anchor;
        // Keep the anchor through push-off, high jump apex, and landing without mid-vault drops.
        m.ledge = (m.climbing
            && edge.y > -1.25
            && edge.y < 2.65
            && edge.z < 2.8
            && edge.length_squared() < 12.)
            .then_some(edge);
        let span = m.ledge.map(|_| local * (forward * Vec3::X));
        let turn = match p.action {
            wire::ROLL | wire::PRONE_TURN => {
                let dir = forward.inverse() * p.anchor;
                Some(Turn::from_local(
                    p.progress,
                    p.action == wire::PRONE_TURN,
                    dir.x,
                    -dir.z,
                ))
            }
            _ => None,
        };
        self.feet.step(m, p.pos, p.yaw, speed.min(12.), 0.05, None);
        let prop = p.provision.or(match p.action {
            wire::MEAL => Some(Provision::Meal),
            wire::WATER => Some(Provision::Water),
            wire::SYRINGE => Some(Provision::Syringe),
            _ => None,
        });
        self.body = if let Some(item) = prop {
            item.solve(item.duration() * p.progress, *m).0
        } else {
            articulate(*m, turn, span)
        };
        let next = Motion {
            actor: p.actor,
            tick: p.tick,
            feet: p.pos.to_array(),
            yaw: p.yaw,
            pitch: p.pitch,
            phase: m.phase,
            steps: m.steps.map(|v| v.to_array()),
            moving: m.moving,
            sprint: m.sprint,
            prone: m.prone,
            crouch: m.crouch,
            action: p.action,
            progress: p.progress,
            anchor: p.anchor.to_array(),
            heading: p.heading,
        };
        // Idle actors send a heartbeat for late subscribers. Stop/teleport,
        // starting a gesture or changing gait must be visible immediately.
        self.send = reset
            || p.tick.is_multiple_of(4)
            || self.last.action != p.action
            || p.action != wire::IDLE
            || shifted.length_squared() > 0.000001
            || (self.last.pitch - next.pitch).abs() > 0.0005
            || (self.last.yaw - next.yaw).abs() > 0.0005
            || (self.last.moving - next.moving).abs() > 0.0005
            || (self.last.sprint - next.sprint).abs() > 0.0005
            || (self.last.prone - next.prone).abs() > 0.0005
            || (self.last.crouch - next.crouch).abs() > 0.0005;
        self.last = next;
        self.sampled = true;
    }
    fn publish(&self) -> bool {
        self.send
    }
}

use super::{
    BlockPos, BlockVolume, Blocks, Dimension, MedicalRuntimeState, Owner, Player, TickBrokenBlocks,
    Transform, TreatmentBodies, WorldView, player_network_id,
};
use crate::medical_plugin::{
    ANIM_SELF_EAT_DRINK, PEER_VISUAL_RANGE_M, PlayerMedical, PlayerPostureState,
};
use crate::vehicle_plugin::VehicleOccupant;
use bevy_ecs::prelude::{Entity, Query, Res, ResMut, Single, With, Without};

type Walkers<'w, 's> = Query<
    'w,
    's,
    (
        &'static Owner,
        &'static Transform,
        Option<&'static PlayerStanceServerState>,
        Option<&'static PlayerWeaponRuntime>,
        &'static PlayerMedical,
        &'static PlayerPostureState,
        Option<&'static PlayerSprinting>,
    ),
    (With<Player>, Without<VehicleOccupant>),
>;

fn angle(v: f32) -> f32 {
    v.sin().atan2(v.cos())
}

impl Input {
    fn choose(
        &mut self,
        stance: Option<&PlayerStanceServerState>,
        state: Option<&PlayerWeaponRuntime>,
        item: Option<(Provision, f32)>,
    ) {
        self.provision = None;
        if let Some(s) = stance {
            self.prone = s.controller.current == PlayerStance::Prone;
            self.crouch = s.controller.current == PlayerStance::Crouching;
            if s.is_rolling() {
                self.action = if s.roll_prone {
                    wire::PRONE_TURN
                } else {
                    wire::ROLL
                };
                self.heading = angle(s.roll_heading);
                self.progress = (s.rolling_elapsed_s / s.rolling_duration_s).clamp(0., 1.);
                self.anchor = Vec3::new(f32::from(s.roll_dir_x_q), 0., f32::from(s.roll_dir_z_q))
                    .normalize_or_zero();
                return;
            }
        }
        if let Some(v) = state
            && matches!(
                v.active_action_kind,
                wire::MANTLE | wire::VAULT | wire::CLIMB
            )
            && let Some((at, direction)) = v.parkour_support
            && at.distance_squared(self.pos) <= 12.
        {
            self.action = v.active_action_kind;
            self.heading = direction;
            self.anchor = (at - self.pos).as_vec3();
            self.progress =
                (v.active_action_elapsed_s / v.active_action_duration_s.max(0.05)).clamp(0., 1.);
            return;
        }
        if let Some((item, time)) = item
            && time < item.duration()
        {
            self.provision = Some(item);
            self.action = match item {
                Provision::Meal | Provision::Can | Provision::Bar => wire::MEAL,
                Provision::Water | Provision::Bottle | Provision::Drink => wire::WATER,
                Provision::Syringe => wire::SYRINGE,
            };
            self.progress = (time / item.duration()).clamp(0., 1.);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn sample(
    runtime: Res<MedicalRuntimeState>,
    mut bodies: ResMut<TreatmentBodies>,
    dimension: Single<Entity, With<Dimension>>,
    world: WorldView,
    blocks: Option<Res<Blocks>>,
    broken: Res<TickBrokenBlocks>,
    players: Walkers<'_, '_>,
    viewers: Query<(&Owner, &Transform), With<crate::net_bridge::MotionSubscriber>>,
    mut packets: bevy_ecs::message::MessageWriter<
        mcrs_minecraft_engine_shared::OutboundPlayerPacket,
    >,
) {
    let tick = runtime.sync_tick;
    let view = world.get(*dimension);
    let mut broadcast = |frame: Motion| {
        if viewers.is_empty() {
            return;
        }
        let pos = DVec3::from_array(frame.feet);
        let nearby = viewers.iter().filter_map(|(id, tf)| {
            let at = DVec3::from_array(tf.translation.to_array());
            (at.distance_squared(pos) <= PEER_VISUAL_RANGE_M.powi(2)).then_some(id.0)
        });
        crate::net_bridge::broadcast_motion(&mut packets, nearby, frame);
    };
    #[cfg(debug_assertions)]
    let trace = std::env::var("SECTOR0_QA_GAIT").as_deref() == Ok("1");
    for (owner, tf, stance, state, medical, posture, sprint) in &players {
        let actor = player_network_id(owner.0) as u32;
        if medical.0.life_state != sector0_medical::LifeState::Alive
            || posture.is_immobilized()
            || bodies.players.contains_key(&actor)
            || bodies.falls.frames(actor).is_some()
            || runtime.holds.contains_key(&actor)
        {
            continue;
        }
        let pos = DVec3::from_array(tf.translation.to_array());
        let yaw = angle(std::f32::consts::PI - tf.rotation.yaw().to_radians());
        let pitch = -tf.rotation.pitch().to_radians();
        if !pos.is_finite() || !yaw.is_finite() || !pitch.is_finite() {
            continue;
        }
        let space = BodySpace::sample(pos, yaw, |x, y, z| {
            view.as_ref().zip(blocks.as_deref()).is_some_and(|(v, b)| {
                !broken.0.contains(&[x, y, z])
                    && v.block(BlockPos::new(x, y, z)).is_ok_and(|id| {
                        let shapes = b.0.shape(b.0.state(id).collision_shape);
                        sector0_medical::body_pose::above_support(
                            pos.y,
                            y,
                            shapes.iter().map(|shape| shape.max.y),
                        )
                    })
            })
        });
        let mut p = Input {
            actor,
            tick,
            pos,
            yaw,
            pitch,
            sprint: sprint.is_some_and(|s| s.0)
                || stance.is_some_and(PlayerStanceServerState::is_tac_sprinting),
            space,
            ..Default::default()
        };
        let item = runtime
            .peer_visuals
            .get(&actor)
            .filter(|v| v.anim_kind == ANIM_SELF_EAT_DRINK)
            .and_then(|v| {
                Some((
                    Provision::from_id(&v.held_item_id)?,
                    tick.wrapping_sub(v.started_tick) as f32 * 0.05,
                ))
            });
        p.choose(stance, state, item);
        let track = bodies.travel.entry(actor).or_default();
        track.sample(p);
        if track.publish() {
            broadcast(track.last);
        }
        #[cfg(debug_assertions)]
        if trace {
            use std::io::Write;
            let xyz = track.body.map(|m| m.w_axis.truncate().to_array());
            let data = serde_json::json!({"actor":actor,"tick":tick,"feet":pos.to_array(),"yaw":yaw,
                "phase":track.last.phase,"action":track.last.action,"progress":track.last.progress,
                "steps":track.last.steps,"prone":track.last.prone,"crouch":track.last.crouch,
                "moving":track.last.moving,"sprint":track.last.sprint,"intent":p.sprint,
                "anchor":track.last.anchor,"points":xyz});
            let _ = writeln!(std::io::stdout().lock(), "S0_GAIT {data}");
        }
    }
    bodies.travel.retain(|_, track| {
        if track.last.tick == tick {
            return true;
        }
        broadcast(Motion {
            action: wire::STOP,
            tick,
            ..track.last
        });
        false
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_late_position_does_not_fold_the_running_arms_or_add_distance() {
        let mut track = Track::default();
        let mut z = 0.;
        let mut phase = 0.;
        for tick in 0..=48 {
            let count = if tick < 14 {
                1
            } else {
                [1, 0, 2, 1, 1, 0, 0, 3][tick % 8]
            };
            z += 0.28 * f64::from(count);
            track.sample(Input {
                actor: 2,
                tick: tick as u32,
                pos: -DVec3::Z * z,
                ..Default::default()
            });
            if tick > 12 {
                assert!(
                    track.last.sprint > 0.98 && track.last.moving > 0.98,
                    "tick {tick}, sprint {}, gait {}",
                    track.last.sprint,
                    track.last.moving
                );
                if count == 0 {
                    assert_eq!(track.last.phase, phase);
                }
            }
            phase = track.last.phase;
        }
        let mut stopped = Input {
            actor: 2,
            pos: -DVec3::Z * z,
            ..Default::default()
        };
        for tick in 49..=58 {
            stopped.tick = tick;
            track.sample(stopped);
        }
        assert!(track.last.sprint < 0.02 && track.last.moving < 0.02);
        assert_eq!(track.last.phase, phase);
    }

    #[test]
    fn paired_walk_updates_stay_a_walk_and_stopped_input_cannot_run_in_place() {
        let mut track = Track::default();
        for tick in 0..=35 {
            track.sample(Input {
                actor: 2,
                tick,
                pos: -DVec3::Z * (f64::from(tick / 2) * 0.432),
                sprint: false,
                ..Default::default()
            });
            assert_eq!(track.last.sprint, 0.);
            if tick > 10 {
                assert!(track.last.moving > 0.98);
            }
        }
        let mut sample = Input {
            actor: 2,
            sprint: true,
            pos: DVec3::X * 50.,
            ..Default::default()
        };
        for tick in 36..=44 {
            sample.tick = tick;
            track.sample(sample);
            assert_eq!(track.last.sprint, 0.);
            assert_eq!(track.last.moving, 0.);
        }
        for tick in 45..=60 {
            sample.tick = tick;
            sample.pos.z -= 0.2;
            track.sample(sample);
        }
        assert!(track.last.sprint > 0.98);
        sample.sprint = false;
        for tick in 61..=70 {
            sample.tick = tick;
            sample.pos.z -= 0.2;
            track.sample(sample);
        }
        assert!(track.last.sprint < 0.01);
        assert!(track.last.moving > 0.99);
    }

    #[test]
    fn captured_30_hz_stride_is_continuous_even_without_a_sprint_command() {
        // Number of position increments per server tick on a 30 Hz
        // offscreen traversal. The ordinary client sent no sprint flag.
        let cadence = b"101210121012101210121012101201120121012101210121012101210121012011201";
        for (dz, run) in [(0.2159, false), (0.2806, true)] {
            let mut track = Track::default();
            let mut z = 0.;
            for (tick, n) in cadence.iter().enumerate() {
                z += f64::from(n - b'0') * dz;
                track.sample(Input {
                    actor: 2,
                    tick: tick as u32,
                    pos: DVec3::Z * z,
                    sprint: false,
                    ..Default::default()
                });
                if !run {
                    assert_eq!(track.last.sprint, 0., "walk became a sprint at {tick}");
                } else if tick >= 14 {
                    assert!(
                        track.last.sprint > 0.98,
                        "tick {tick}, sprint {}",
                        track.last.sprint
                    );
                }
            }
        }
    }

    #[test]
    fn one_sparse_window_during_acceleration_cannot_reverse_the_arm_swing() {
        // Consecutive horizontal speeds measured in the front-view capture.
        let mut track = Track::default();
        let speeds = [
            0., 4.2, 0., 4.25, 8.58, 4.31, 0., 4.31, 4.31, 8.63, 0., 4.90, 10.63, 5.50, 0., 5.55,
            11.17, 5.60, 0., 5.61, 11.22, 5.61,
        ];
        let mut z = 0.;
        let mut last = 0.;
        for (i, speed) in speeds.into_iter().enumerate() {
            z += speed * 0.05;
            track.sample(Input {
                actor: 2,
                tick: i as u32,
                pos: DVec3::Z * z,
                ..Default::default()
            });
            let next = track.last.sprint;
            if i < 12 {
                assert_eq!(next, 0.);
            }
            assert!(next >= last, "sample {i}, {last} -> {next}");
            last = next;
        }
        assert!(last > 0.99);
        for i in 0..20 {
            z += if i % 2 == 0 { 0.432 } else { 0. };
            track.sample(Input {
                actor: 2,
                tick: speeds.len() as u32 + i,
                pos: DVec3::Z * z,
                ..Default::default()
            });
        }
        assert!(track.last.sprint < 0.01 && track.last.moving > 0.99);
    }

    #[test]
    fn a_three_step_walk_batch_does_not_start_a_run_as_the_gap_leaves_the_window() {
        let mut track = Track::default();
        for tick in 0..=30 {
            let at = if matches!(tick, 11 | 12) { 10 } else { tick };
            track.sample(Input {
                actor: 2,
                tick,
                pos: DVec3::Z * (f64::from(at) * 0.216),
                ..Default::default()
            });
            assert_eq!(track.last.sprint, 0., "tick {tick}");
        }
    }

    #[test]
    fn walking_uses_corrected_distance_and_does_not_drag_after_teleport() {
        let mut track = Track::default();
        for n in 0..=20 {
            track.sample(Input {
                actor: 2,
                tick: n,
                pos: DVec3::NEG_Z * (0.2 * f64::from(n)),
                ..Default::default()
            });
        }
        let m = track.last;
        // Four blocks of travel, independently of server ticks.
        let expected = 4.0 * std::f32::consts::PI / 1.06;
        assert!(
            (m.phase - expected.rem_euclid(std::f32::consts::TAU)).abs() < 0.001,
            "{}",
            m.phase
        );
        assert!(m.moving > 0.95);
        assert!(m.steps.iter().flatten().any(|d| d.abs() > 0.03));
        track.sample(Input {
            actor: 2,
            tick: 21,
            pos: DVec3::Z * 5.,
            ..Default::default()
        });
        assert_eq!(track.last.phase, 0.);
        assert_eq!(track.last.steps, [[0.; 3]; 2]);
        assert_eq!(track.last.moving, 0.);
    }
    #[test]
    fn only_a_short_heartbeat_for_unchanged_poses_and_no_smearing_across_gaps() {
        let mut track = Track::default();
        let mut sent = 0;
        for tick in 0..=20 {
            track.sample(Input {
                tick,
                prone: true,
                ..Default::default()
            });
            if track.publish() {
                sent += 1;
            }
        }
        assert!((4..=8).contains(&sent), "{sent}");
        track.sample(Input {
            tick: 41,
            crouch: true,
            ..Default::default()
        });
        assert_eq!(track.last.prone, 0.);
        assert_eq!(track.last.crouch, 1.);
        assert!(track.publish());
    }
    #[test]
    fn prone_gait_keeps_full_weight_transfer_at_the_project_crawl_speed() {
        let mut track = Track::default();
        for tick in 1..=31 {
            track.sample(Input {
                tick,
                prone: true,
                pos: -DVec3::Z
                    * (f64::from(tick)
                        * f64::from(sector0_weapons::PRONE_BASE_CRAWL_SPEED_MPS)
                        * 0.05),
                ..Default::default()
            });
        }
        assert!(track.last.moving > 0.99, "{:?}", track.last);
        assert!(
            track.last.phase > 3.8 && track.last.phase < 4.5,
            "{:?}",
            track.last
        );
    }

    #[test]
    fn turn_and_climb_follow_the_same_supports_as_an_observer() {
        let mut track = Track::default();
        let lift = Input {
            tick: 17,
            action: wire::CLIMB,
            progress: 0.31,
            anchor: Vec3::new(0., 0.87, -0.5),
            ..Default::default()
        };
        track.sample(lift);
        for (i, s) in [(7, 1.), (10, -1.)] {
            let at = track.body[i].w_axis.truncate();
            assert!(
                at.distance(lift.anchor + Vec3::new(0.28 * s, 0.115, 0.)) < 0.003,
                "{at:?}"
            );
        }
        track.sample(Input {
            tick: 18,
            action: wire::ROLL,
            progress: 0.5,
            anchor: Vec3::NEG_Z,
            ..Default::default()
        });
        assert!(track.body[0].w_axis.y < track.body[4].w_axis.y);
        assert_eq!(track.last.action, wire::ROLL);
    }
    #[test]
    fn item_skin_follows_the_drink_without_changing_travel_bounds() {
        let mut track = Track::default();
        let pos = DVec3::new(0.5, 15., 0.31);
        let space = BodySpace::sample(pos, 0., |_, _, z| z < 0);
        let p = Input {
            tick: 1,
            prone: true,
            space,
            pos,
            action: wire::WATER,
            progress: 0.5,
            ..Default::default()
        };
        track.sample(p);
        let (expected, _) = Provision::Water.solve(
            0.5 * Provision::Water.duration(),
            BaseMotion {
                prone: 1.,
                space,
                ..Default::default()
            },
        );
        assert_eq!(track.body, expected);
        assert_eq!(track.last.feet, pos.to_array());
    }
}

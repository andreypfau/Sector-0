//! Standalone client-only controller for the Swallow («Ласточка») wooden glider local demo.
//! Manages smooth Enter / Hold / Play / Exit phases, fixed scene basis, 1P camera pose,
//! single toy instance state, and local QA telemetry without touching server or gameplay items.
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use glam::{DVec3, Mat4, Quat, Vec3};
use mcrs_minecraft_client::local_player_body::LocalPlayerBody;
use mcrs_minecraft_client_world::attack_input::AttackInput;
use mcrs_minecraft_client_world::movement_input::MovementInput;
use mcrs_minecraft_client_world::player::Player;
use mcrs_minecraft_client_world::previous_position::PreviousPosition;
use mcrs_minecraft_client_world::screen::Screen;
use mcrs_minecraft_engine_world::entity::physics::Transform as PhysicsTransform;
use mcrs_minecraft_entity_render::PlayerModel;
use mcrs_minecraft_entity_visual::CameraMode;
use mcrs_minecraft_gui_screen::ScreenStack;
use sector0_medical::body_pose::Frames;
use serde::Serialize;

use super::{END, Pose, sample};
use crate::infantry::state::InfantryControlState;
use crate::menu::Sector0MenuState;
use crate::render::geo_gbuffer::{peer, pose};
use crate::tactical::TacticalInputGuard;
use crate::vehicle::control::VehicleControlState;

pub(crate) const TOY_SPEC_ID: &str = "demo:swallow";
pub(crate) const TOY_CASTER_ID: u32 = 0x8e00_0001;
pub const ENTER_DUR_S: f32 = 0.30;
pub const DEFAULT_HOLD_S: f32 = 0.30;
pub const EXIT_DUR_S: f32 = 0.35;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum SwallowPhase {
    #[default]
    Idle,
    Enter {
        t: f32,
        dur: f32,
    },
    Hold {
        remaining: f32,
    },
    Play {
        elapsed: f32,
        speed: f32,
    },
    Exit {
        t: f32,
        dur: f32,
    },
}

impl SwallowPhase {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Enter { .. } => "enter",
            Self::Hold { .. } => "hold",
            Self::Play { .. } => "play",
            Self::Exit { .. } => "exit",
        }
    }

    #[must_use]
    pub const fn is_active(self) -> bool {
        !matches!(self, Self::Idle)
    }

    #[must_use]
    pub const fn shows_toy(self) -> bool {
        matches!(self, Self::Enter { .. } | Self::Hold { .. } | Self::Play { .. })
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct SwallowDemoTelemetry {
    pub phase: &'static str,
    pub elapsed_s: f32,
    pub speed: f32,
    pub slim: bool,
    pub toy_pos: Option<[f64; 3]>,
    pub active_instances: u32,
}

#[derive(Clone, Copy, Debug)]
struct PendingStart {
    speed: f32,
    hold_s: f32,
    time_s: Option<f32>,
}

#[derive(Resource, Debug)]
pub struct SwallowDemoState {
    pub phase: SwallowPhase,
    pub speed: f32,
    pub hold_s: f32,
    pub slim_override: Option<bool>,
    resolved_slim: bool,
    scene_origin: DVec3,
    scene_yaw: f32,
    basis_captured: bool,
    enter_body: Frames,
    enter_eye: Mat4,
    exit_body: Frames,
    exit_eye: Mat4,
    current_body: Frames,
    current_eye: Mat4,
    current_toy: Option<Mat4>,
    last_toy_world: Option<[f64; 3]>,
    pending_start: Option<PendingStart>,
    pending_stop: bool,
}

impl Default for SwallowDemoState {
    fn default() -> Self {
        let initial = sample(0.0, false);
        Self {
            phase: SwallowPhase::Idle,
            speed: 1.0,
            hold_s: DEFAULT_HOLD_S,
            slim_override: None,
            resolved_slim: false,
            scene_origin: DVec3::ZERO,
            scene_yaw: 0.0,
            basis_captured: false,
            enter_body: initial.body,
            enter_eye: initial.eye,
            exit_body: initial.body,
            exit_eye: initial.eye,
            current_body: initial.body,
            current_eye: initial.eye,
            current_toy: None,
            last_toy_world: None,
            pending_start: None,
            pending_stop: false,
        }
    }
}

#[inline]
fn smoothstep01(t: f32) -> f32 {
    let u = t.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

#[must_use]
pub fn blend_rigid(a: Mat4, b: Mat4, alpha: f32) -> Mat4 {
    let u = alpha.clamp(0.0, 1.0);
    let pos = a.w_axis.truncate().lerp(b.w_axis.truncate(), u);
    let qa = Quat::from_mat4(&a).normalize();
    let qb = Quat::from_mat4(&b).normalize();
    let rot = qa.slerp(qb, u);
    Mat4::from_rotation_translation(rot, pos)
}

#[must_use]
pub fn blend_palette(a: &Frames, b: &Frames, alpha: f32) -> Frames {
    let u = alpha.clamp(0.0, 1.0);
    std::array::from_fn(|i| blend_rigid(a[i], b[i], u))
}

fn sanitize_speed(speed: Option<f32>, allow_zero: bool, default: f32) -> f32 {
    let Some(s) = speed.filter(|v| v.is_finite()) else {
        return default;
    };
    let lo = if allow_zero { 0.0 } else { 0.05 };
    s.clamp(lo, 4.0)
}

fn sanitize_hold(hold_s: Option<f32>) -> f32 {
    hold_s
        .filter(|v| v.is_finite())
        .map_or(DEFAULT_HOLD_S, |v| v.clamp(0.0, 10.0))
}

impl SwallowDemoState {
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.phase.is_active() || self.pending_start.is_some()
    }

    #[must_use]
    pub fn effective_slim(&self, model_slim: bool) -> bool {
        self.slim_override.unwrap_or(model_slim)
    }

    /// Configures or toggles the Swallow local demo (called from QA bridge or local shortcut).
    pub fn configure(
        &mut self,
        active: bool,
        speed: Option<f32>,
        hold_s: Option<f32>,
        slim: Option<bool>,
        time_s: Option<f32>,
    ) {
        if let Some(s) = slim {
            self.slim_override = Some(s);
            self.resolved_slim = s;
        }
        if !active {
            self.pending_start = None;
            if self.phase.is_active() && !matches!(self.phase, SwallowPhase::Exit { .. }) {
                self.pending_stop = true;
            }
            return;
        }
        self.pending_stop = false;
        let seek = time_s.filter(|v| v.is_finite()).map(|v| v.clamp(0.0, END));
        let resolved_speed = if seek.is_some() {
            // Seeking to an explicit timestamp freezes cleanly unless a playback speed was specified.
            sanitize_speed(speed, true, 0.0)
        } else {
            sanitize_speed(speed, false, 1.0)
        };
        let resolved_hold = sanitize_hold(hold_s);
        self.speed = resolved_speed;
        self.hold_s = resolved_hold;
        self.pending_start = Some(PendingStart {
            speed: resolved_speed,
            hold_s: resolved_hold,
            time_s: seek,
        });
    }

    pub fn toggle_local(&mut self, slow: bool) {
        if self.is_active() {
            self.configure(false, None, None, None, None);
        } else {
            let speed = if slow { 0.5 } else { 1.0 };
            self.slim_override = None;
            self.configure(true, Some(speed), Some(DEFAULT_HOLD_S), None, None);
        }
    }

    /// Advances the demo by `dt` seconds against the player's current world feet, look, and rest pose.
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        dt: f32,
        player_pos: DVec3,
        mc_yaw_deg: f32,
        mc_pitch_deg: f32,
        eye_height: f32,
        rest_body: Frames,
        model_slim: bool,
    ) {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        let slim = self.effective_slim(model_slim);
        self.resolved_slim = slim;

        let look_yaw = std::f32::consts::PI - mc_yaw_deg.to_radians();
        let eye_h = if eye_height.is_finite() {
            eye_height.clamp(0.4, 2.0)
        } else {
            1.62
        };

        if let Some(req) = self.pending_start.take() {
            let keep_basis = self.basis_captured && self.phase.is_active();
            if !keep_basis && player_pos.is_finite() && look_yaw.is_finite() {
                self.scene_origin = player_pos;
                self.scene_yaw = look_yaw;
                self.basis_captured = true;
            }
            let start_eye = self.rest_eye_local(mc_yaw_deg, mc_pitch_deg, eye_h);
            self.enter_body = rest_body;
            self.enter_eye = start_eye;
            if let Some(seek_t) = req.time_s {
                self.phase = SwallowPhase::Play {
                    elapsed: seek_t,
                    speed: req.speed,
                };
            } else {
                self.phase = SwallowPhase::Enter {
                    t: 0.0,
                    dur: ENTER_DUR_S,
                };
                self.hold_s = req.hold_s;
                self.speed = req.speed;
            }
        }

        if self.pending_stop {
            self.pending_stop = false;
            if self.phase.is_active() && !matches!(self.phase, SwallowPhase::Exit { .. }) {
                self.exit_body = self.current_body;
                self.exit_eye = self.current_eye;
                self.phase = SwallowPhase::Exit {
                    t: 0.0,
                    dur: EXIT_DUR_S,
                };
            }
        }

        if !self.phase.is_active() {
            self.current_toy = None;
            self.last_toy_world = None;
            self.basis_captured = false;
            return;
        }

        // Advance phase state machine continuously with fractional frame delta (no looping).
        match self.phase {
            SwallowPhase::Idle => {}
            SwallowPhase::Enter { t, dur } => {
                let next_t = t + dt;
                if next_t >= dur {
                    let overflow = next_t - dur;
                    if self.hold_s > 0.0 {
                        let rem = self.hold_s - overflow;
                        if rem > 0.0 {
                            self.phase = SwallowPhase::Hold { remaining: rem };
                        } else {
                            self.phase = SwallowPhase::Play {
                                elapsed: (-rem) * self.speed,
                                speed: self.speed,
                            };
                        }
                    } else {
                        self.phase = SwallowPhase::Play {
                            elapsed: overflow * self.speed,
                            speed: self.speed,
                        };
                    }
                } else {
                    self.phase = SwallowPhase::Enter { t: next_t, dur };
                }
            }
            SwallowPhase::Hold { remaining } => {
                let next_rem = remaining - dt;
                if next_rem <= 0.0 {
                    self.phase = SwallowPhase::Play {
                        elapsed: (-next_rem) * self.speed,
                        speed: self.speed,
                    };
                } else {
                    self.phase = SwallowPhase::Hold {
                        remaining: next_rem,
                    };
                }
            }
            SwallowPhase::Play { elapsed, speed } => {
                let next_elapsed = elapsed + dt * speed;
                if speed > 0.0 && next_elapsed >= END {
                    let end_pose = sample(END, slim);
                    self.exit_body = end_pose.body;
                    self.exit_eye = end_pose.eye;
                    let overflow = ((next_elapsed - END) / speed).min(EXIT_DUR_S * 0.5);
                    self.phase = SwallowPhase::Exit {
                        t: overflow,
                        dur: EXIT_DUR_S,
                    };
                } else {
                    self.phase = SwallowPhase::Play {
                        elapsed: next_elapsed.clamp(0.0, END),
                        speed,
                    };
                }
            }
            SwallowPhase::Exit { t, dur } => {
                let next_t = t + dt;
                if next_t >= dur {
                    self.phase = SwallowPhase::Idle;
                    self.current_toy = None;
                    self.last_toy_world = None;
                    self.basis_captured = false;
                    self.slim_override = None;
                    self.resolved_slim = model_slim;
                    return;
                }
                self.phase = SwallowPhase::Exit { t: next_t, dur };
            }
        }

        // Sample pose for the updated phase.
        let rest_eye = self.rest_eye_local(mc_yaw_deg, mc_pitch_deg, eye_h);
        match self.phase {
            SwallowPhase::Idle => {
                self.current_toy = None;
                self.last_toy_world = None;
            }
            SwallowPhase::Enter { t, dur } => {
                let target: Pose = sample(0.0, slim);
                let w = smoothstep01(t / dur.max(1e-4));
                self.current_body = blend_palette(&self.enter_body, &target.body, w);
                self.current_eye = blend_rigid(self.enter_eye, target.eye, w);
                self.current_toy = Some(target.toy);
                self.last_toy_world = Some(self.local_point_to_world(target.toy.w_axis.truncate()));
            }
            SwallowPhase::Hold { .. } => {
                let pose = sample(0.0, slim);
                self.current_body = pose.body;
                self.current_eye = pose.eye;
                self.current_toy = Some(pose.toy);
                self.last_toy_world = Some(self.local_point_to_world(pose.toy.w_axis.truncate()));
            }
            SwallowPhase::Play { elapsed, .. } => {
                let pose = sample(elapsed, slim);
                self.current_body = pose.body;
                self.current_eye = pose.eye;
                self.current_toy = Some(pose.toy);
                self.last_toy_world = Some(self.local_point_to_world(pose.toy.w_axis.truncate()));
            }
            SwallowPhase::Exit { t, dur } => {
                let w = smoothstep01(t / dur.max(1e-4));
                self.current_body = blend_palette(&self.exit_body, &rest_body, w);
                self.current_eye = blend_rigid(self.exit_eye, rest_eye, w);
                self.current_toy = None;
                self.last_toy_world = None;
            }
        }
    }

    fn rest_eye_local(&self, mc_yaw_deg: f32, mc_pitch_deg: f32, eye_h: f32) -> Mat4 {
        let cur_yaw = std::f32::consts::PI - mc_yaw_deg.to_radians();
        let yaw_rel = if self.basis_captured {
            cur_yaw - self.scene_yaw
        } else {
            0.0
        };
        let rot = Quat::from_rotation_y(yaw_rel) * Quat::from_rotation_x(-mc_pitch_deg.to_radians());
        Mat4::from_rotation_translation(rot, Vec3::new(0.0, eye_h, 0.0))
    }

    fn local_point_to_world(&self, p_local: Vec3) -> [f64; 3] {
        let rot = Quat::from_rotation_y(self.scene_yaw);
        (self.scene_origin + (rot * p_local).as_dvec3()).to_array()
    }

    /// World-space 1P camera `(position, rotation)` applying `scene_basis` once to `Pose.eye`.
    #[must_use]
    pub fn eye_world_pose(&self) -> Option<(DVec3, Quat)> {
        if !self.phase.is_active() || !self.basis_captured {
            return None;
        }
        let scene_rot = Quat::from_rotation_y(self.scene_yaw);
        let eye_pos = self.scene_origin + (scene_rot * self.current_eye.w_axis.truncate()).as_dvec3();
        let eye_rot = (scene_rot * Quat::from_mat4(&self.current_eye)).normalize();
        (eye_pos.is_finite() && eye_rot.is_finite()).then_some((eye_pos, eye_rot))
    }

    /// Body draw snapshot `(scene_origin, scene_yaw, body_palette, slim)` applying `scene_basis` once.
    #[must_use]
    pub fn body_draw_pose(&self) -> Option<(DVec3, f32, Frames, bool)> {
        if !self.phase.is_active() || !self.basis_captured {
            return None;
        }
        Some((
            self.scene_origin,
            self.scene_yaw,
            self.current_body,
            self.resolved_slim,
        ))
    }

    /// Single toy instance snapshot `(scene_origin, scene_yaw, toy_local, toy_world_pos)`.
    #[must_use]
    pub fn toy_draw_pose(&self) -> Option<(DVec3, f32, Mat4, [f64; 3])> {
        if !self.phase.shows_toy() || !self.basis_captured {
            return None;
        }
        let toy = self.current_toy?;
        let world = self.local_point_to_world(toy.w_axis.truncate());
        Some((self.scene_origin, self.scene_yaw, toy, world))
    }

    #[must_use]
    pub fn telemetry(&self) -> SwallowDemoTelemetry {
        let elapsed_s = match self.phase {
            SwallowPhase::Idle | SwallowPhase::Enter { .. } | SwallowPhase::Hold { .. } => 0.0,
            SwallowPhase::Play { elapsed, .. } => elapsed,
            SwallowPhase::Exit { .. } => END,
        };
        let speed = match self.phase {
            SwallowPhase::Play { speed, .. } => speed,
            _ => self.speed,
        };
        SwallowDemoTelemetry {
            phase: self.phase.as_str(),
            elapsed_s,
            speed,
            slim: self.resolved_slim,
            toy_pos: self.last_toy_world,
            active_instances: u32::from(self.toy_draw_pose().is_some()),
        }
    }
}

/// Optional local-only test shortcut (`F9` = 1.0x, `Shift+F9` = 0.5x) that never touches combat keys or server.
#[allow(clippy::too_many_arguments)]
pub(crate) fn poll_swallow_shortcut(
    keys: Res<ButtonInput<KeyCode>>,
    mut demo: ResMut<SwallowDemoState>,
    menu: Option<Res<Sector0MenuState>>,
    screen: Option<Res<Screen>>,
    screen_stack: Option<Res<ScreenStack>>,
    vehicle: Option<Res<VehicleControlState>>,
    tactical: TacticalInputGuard,
) {
    if !keys.just_pressed(KeyCode::F9) {
        return;
    }
    let blocked = menu.is_some_and(|m| m.visible)
        || screen.is_some_and(|s| *s != Screen::None)
        || screen_stack.is_some_and(|s| !s.is_empty())
        || vehicle.is_some_and(|v| v.is_seated())
        || tactical.captures_input();
    if blocked {
        return;
    }
    let slow = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    demo.toggle_local(slow);
}

/// Suppresses mouse-look accumulation in 1P while Swallow demo owns `Pose.eye` (F5 orbit stays free).
pub(crate) fn suppress_swallow_mouse_look(
    demo: Res<SwallowDemoState>,
    camera: Option<Res<CameraMode>>,
    mut motion: ResMut<AccumulatedMouseMotion>,
) {
    let first_person = camera
        .as_deref()
        .is_none_or(|m| *m == CameraMode::FirstPerson);
    if demo.is_active() && first_person {
        motion.delta = bevy::math::Vec2::ZERO;
    }
}

/// Suppresses walking and punching input while the local Swallow demo is playing.
pub(crate) fn suppress_swallow_movement(
    demo: Res<SwallowDemoState>,
    mut movement: Option<ResMut<MovementInput>>,
    mut attack: Option<ResMut<AttackInput>>,
) {
    if !demo.is_active() {
        return;
    }
    if let Some(m) = movement.as_mut() {
        m.set_if_neq(MovementInput::EMPTY);
    }
    if let Some(a) = attack.as_mut() {
        a.down = false;
        a.presses = 0;
    }
}

/// Advances `SwallowDemoState` once per frame in `Update` so 1P camera, body skin, and toy draw
/// all read the exact same frame-clock sample with zero 1-frame lag.
#[allow(clippy::too_many_arguments)]
pub(crate) fn advance_swallow_demo(
    time: Res<Time>,
    fixed: Res<Time<Fixed>>,
    mut demo: ResMut<SwallowDemoState>,
    inf: Option<Res<InfantryControlState>>,
    vehicle: Option<Res<VehicleControlState>>,
    players: Query<(&PhysicsTransform, Option<&PreviousPosition>), With<Player>>,
    hosts: Query<Option<&PlayerModel>, With<LocalPlayerBody>>,
) {
    if !demo.is_active() {
        return;
    }
    if vehicle.is_some_and(|v| v.is_seated()) {
        demo.configure(false, None, None, None, None);
    }
    let Some((ptf, prev)) = players.iter().next() else {
        return;
    };
    let feet = prev.map_or(ptf.translation, |p| {
        p.lerp(ptf.translation, fixed.overstep_fraction_f64())
    });
    let pos = DVec3::from_array(feet.to_array());
    let mc_yaw = ptf.rotation.yaw();
    let mc_pitch = ptf.rotation.pitch();
    let eye_h = inf
        .as_deref()
        .map_or(1.62, |i| 1.62 + i.smooth_eye_offset_m);
    let model_slim = hosts
        .iter()
        .next()
        .flatten()
        .is_some_and(|m| matches!(m, PlayerModel::Slim));
    let slim = demo.effective_slim(model_slim);
    let rest_pose = peer::Pose {
        pitch: -mc_pitch.to_radians(),
        ..Default::default()
    };
    let rest_body = pose::unarmed(rest_pose, slim);
    demo.step(
        time.delta_secs(),
        pos,
        mc_yaw,
        mc_pitch,
        eye_h,
        rest_body,
        model_slim,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::geo_gbuffer::swallow::RELEASE;

    fn standing_rest(slim: bool) -> Frames {
        pose::unarmed(peer::Pose::default(), slim)
    }

    #[test]
    fn lifecycle_enter_hold_play_exit_is_smooth_one_shot_and_never_loops() {
        for slim in [false, true] {
            let mut st = SwallowDemoState::default();
            let rest = standing_rest(slim);
            let origin = DVec3::new(10.5, -60.0, -4.25);
            st.configure(true, Some(1.0), Some(0.30), Some(slim), None);

            let dt = 1.0 / 60.0;
            let mut saw_enter = false;
            let mut saw_hold = false;
            let mut saw_play = false;
            let mut saw_exit = false;
            let mut prev_body: Option<Frames> = None;
            let mut prev_eye: Option<(DVec3, Quat)> = None;
            let mut prev_toy_release: Option<Vec3> = None;

            for step_idx in 0..420 {
                // Deliberately move/turn player inputs after start to verify scene_basis stays locked.
                let drift_pos = origin + DVec3::new(step_idx as f64 * 0.05, 0.0, 0.0);
                let drift_yaw = 45.0 + step_idx as f32 * 0.7;
                let yaw = if step_idx == 0 { 180.0 } else { drift_yaw };
                let pos = if step_idx == 0 { origin } else { drift_pos };
                st.step(dt, pos, yaw, 0.0, 1.62, rest, !slim);

                let tel = st.telemetry();
                match st.phase {
                    SwallowPhase::Enter { .. } => {
                        saw_enter = true;
                        assert_eq!(tel.active_instances, 1);
                    }
                    SwallowPhase::Hold { .. } => {
                        saw_hold = true;
                        assert_eq!(tel.active_instances, 1);
                    }
                    SwallowPhase::Play { elapsed, .. } => {
                        saw_play = true;
                        assert_eq!(tel.active_instances, 1);
                        let (_, _, toy, _) = st.toy_draw_pose().expect("toy during Play");
                        if (elapsed - RELEASE).abs() < 0.03 {
                            let p = toy.w_axis.truncate();
                            if let Some(prev) = prev_toy_release {
                                assert!(
                                    p.distance(prev) < 0.15,
                                    "toy jumped across RELEASE: {prev} -> {p}"
                                );
                            }
                            prev_toy_release = Some(p);
                        }
                    }
                    SwallowPhase::Exit { .. } => {
                        saw_exit = true;
                        assert_eq!(tel.active_instances, 0);
                        assert!(st.toy_draw_pose().is_none());
                    }
                    SwallowPhase::Idle => {
                        assert_eq!(tel.active_instances, 0);
                        assert!(st.toy_draw_pose().is_none());
                        assert!(st.body_draw_pose().is_none());
                        assert!(st.eye_world_pose().is_none());
                        if saw_exit {
                            // Verify it stays Idle forever (no looping!).
                            for _ in 0..30 {
                                st.step(dt, origin, 180.0, 0.0, 1.62, rest, slim);
                                assert_eq!(st.phase, SwallowPhase::Idle);
                                assert_eq!(st.telemetry().active_instances, 0);
                            }
                            break;
                        }
                    }
                }

                if let Some((draw_origin, draw_yaw, bones, resolved_slim)) = st.body_draw_pose() {
                    assert_eq!(draw_origin, origin, "scene_origin drifted");
                    assert!(
                        (draw_yaw - 0.0).abs() < 1e-5,
                        "scene_yaw drifted: {draw_yaw}"
                    );
                    assert_eq!(resolved_slim, slim);
                    if let Some(pb) = prev_body {
                        for i in 0..17 {
                            let dp = bones[i].w_axis.truncate().distance(pb[i].w_axis.truncate());
                            let dq = Quat::from_mat4(&bones[i])
                                .angle_between(Quat::from_mat4(&pb[i]));
                            assert!(dp < 0.12, "bone {i} snapped by {dp}m at step {step_idx}");
                            assert!(dq < 0.35, "bone {i} rotated by {dq}rad at step {step_idx}");
                        }
                    }
                    prev_body = Some(bones);
                }

                if let Some((ep, er)) = st.eye_world_pose() {
                    if let Some((pep, per)) = prev_eye {
                        assert!(
                            ep.distance(pep) < 0.08,
                            "eye snapped at step {step_idx}: {}m",
                            ep.distance(pep)
                        );
                        assert!(
                            er.angle_between(per) < 0.16,
                            "eye rotation snapped at step {step_idx}: {}rad",
                            er.angle_between(per)
                        );
                    }
                    prev_eye = Some((ep, er));
                }
            }

            assert!(saw_enter && saw_hold && saw_play && saw_exit);
            assert_eq!(st.phase, SwallowPhase::Idle);
        }
    }

    #[test]
    fn half_speed_runs_twice_as_long_and_seek_freezes_deterministically() {
        let mut st = SwallowDemoState::default();
        let rest = standing_rest(false);
        st.configure(true, Some(0.5), Some(0.0), Some(false), None);
        let dt = 1.0 / 60.0;
        let mut play_frames = 0u32;
        for _ in 0..700 {
            st.step(dt, DVec3::ZERO, 180.0, 0.0, 1.62, rest, false);
            if matches!(st.phase, SwallowPhase::Play { .. }) {
                play_frames += 1;
            }
            if st.phase == SwallowPhase::Idle && play_frames > 0 {
                break;
            }
        }
        let play_s = play_frames as f32 * dt;
        assert!(
            (play_s - END * 2.0).abs() < 0.1,
            "0.5x play duration should be ~{}s, got {play_s}s",
            END * 2.0
        );

        // Explicit seek freezes cleanly at RELEASE with 1 toy instance.
        st.configure(true, None, None, Some(true), Some(RELEASE));
        for _ in 0..5 {
            st.step(dt, DVec3::new(1.0, -60.0, 2.0), 90.0, 0.0, 1.62, rest, false);
        }
        let tel = st.telemetry();
        assert_eq!(tel.phase, "play");
        assert!((tel.elapsed_s - RELEASE).abs() < 1e-5);
        assert_eq!(tel.active_instances, 1);
        assert!(tel.slim);
    }
}

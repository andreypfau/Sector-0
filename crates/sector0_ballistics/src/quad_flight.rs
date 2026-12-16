//! Deterministic 6-DoF quadrotor flight physics (`fpv_quad_10`, `mavic_3t`),
//! arming gate, RTH failsafe, and fiber-optic spool length / bend-tension snap checks.

use std::f32::consts::{PI, TAU};

use glam::{DVec3, EulerRot, Quat, Vec2, Vec3};
use sector0_data::uav::UavSpec;
use sector0_protocol::messages::UavFlightPhase;

const GRAVITY_MPS2: f32 = 9.81;

/// Flight control mode for a quadrotor UAV.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum QuadFlightMode {
    #[default]
    Stabilized = 0,
    Acro = 1,
    HoverRecon = 2,
    FailsafeRthOrHover = 3,
}

impl From<u8> for QuadFlightMode {
    fn from(value: u8) -> Self {
        match value {
            1 => Self::Acro,
            2 => Self::HoverRecon,
            3 => Self::FailsafeRthOrHover,
            _ => Self::Stabilized,
        }
    }
}

/// Cause of an irreversible fiber-optic tether break.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FiberSnapReason {
    MaxLength,
    SharpBendTension,
    ExternalCut,
}

/// Cached aerodynamic, tether, and safety envelope extracted from [`UavSpec`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QuadFlightParams {
    pub max_thrust_accel_mps2: f32,
    pub drag_coeff_inv_m: f32,
    pub max_speed_mps: f32,
    pub fiber_max_length_m: f32,
    pub fiber_snap_bend_deg: f32,
    pub fiber_snap_min_speed_mps: f32,
    pub fiber_snap_warn_s: f32,
    pub stabilized_max_tilt_deg: f32,
    pub acro_yaw_rate_deg_per_s: f32,
    pub acro_pitch_rate_deg_per_s: f32,
    pub acro_roll_rate_deg_per_s: f32,
    pub cam_tilt_min_deg: f32,
    pub cam_tilt_max_deg: f32,
    pub arming_min_dist_m: f32,
    pub arming_min_time_s: f32,
    pub impact_detonate_min_speed_mps: f32,
    pub supports_acro: bool,
    pub supports_hover_hold: bool,
    pub supports_rth: bool,
    pub rpm_cruise: f32,
    pub rpm_dive: f32,
    pub total_mass_kg: f32,
}

impl QuadFlightParams {
    /// Extracts radio or fiber-optic quadrotor flight parameters from `spec`.
    pub fn from_spec(spec: &UavSpec, fiber_optic: bool) -> Self {
        let q = spec.quad.as_ref();
        let max_thrust_accel_mps2 = match q {
            Some(qd) if fiber_optic && qd.fiber_thrust_accel_mps2 > 0.0 => {
                qd.fiber_thrust_accel_mps2
            }
            Some(qd) => qd.max_thrust_accel_mps2.max(12.0),
            None => 34.0,
        };
        let drag_coeff_inv_m = q
            .map(|qd| qd.drag_coeff_inv_m)
            .filter(|v| *v > 0.0)
            .unwrap_or(spec.flight.drag_coeff_inv_m.max(0.01));
        let max_speed_mps = match q {
            Some(qd) if fiber_optic && qd.fiber_max_speed_mps > 0.0 => qd.fiber_max_speed_mps,
            Some(qd) => qd.max_speed_mps.max(1.0),
            None => spec.flight.cruise_speed_mps.max(1.0),
        };
        let supports_hover_hold = q.is_some_and(|qd| qd.supports_hover_hold);
        let default_tilt_deg = if supports_hover_hold { 28.0 } else { 50.0 };
        let base_mass_kg = if spec.flight.mass_kg.is_finite() && spec.flight.mass_kg > 0.0 {
            spec.flight.mass_kg
        } else {
            1.05
        };
        let fiber_mass_kg = if fiber_optic {
            q.map_or(0.0, |qd| qd.fiber_mass_kg.max(0.0))
        } else {
            0.0
        };
        Self {
            max_thrust_accel_mps2,
            drag_coeff_inv_m,
            max_speed_mps,
            fiber_max_length_m: q
                .map(|qd| qd.fiber_max_length_m)
                .filter(|v| *v > 0.0)
                .unwrap_or(1800.0),
            fiber_snap_bend_deg: q
                .map(|qd| qd.fiber_snap_bend_deg)
                .filter(|v| *v > 0.0)
                .unwrap_or(165.0),
            fiber_snap_min_speed_mps: q
                .map(|qd| qd.fiber_snap_min_speed_mps)
                .filter(|v| *v > 0.0)
                .unwrap_or(14.0),
            fiber_snap_warn_s: q
                .map(|qd| qd.fiber_snap_warn_s)
                .filter(|v| *v > 0.0)
                .unwrap_or(0.6),
            stabilized_max_tilt_deg: q
                .map(|qd| qd.stabilized_max_tilt_deg)
                .filter(|v| *v > 0.0)
                .unwrap_or(default_tilt_deg),
            acro_yaw_rate_deg_per_s: q
                .map(|qd| qd.acro_yaw_rate_deg_per_s)
                .filter(|v| *v > 0.0)
                .unwrap_or(360.0),
            acro_pitch_rate_deg_per_s: q
                .map(|qd| qd.acro_pitch_rate_deg_per_s)
                .filter(|v| *v > 0.0)
                .unwrap_or(540.0),
            acro_roll_rate_deg_per_s: q
                .map(|qd| qd.acro_roll_rate_deg_per_s)
                .filter(|v| *v > 0.0)
                .unwrap_or(540.0),
            cam_tilt_min_deg: q.map_or(15.0, |qd| qd.cam_tilt_min_deg),
            cam_tilt_max_deg: q.map_or(45.0, |qd| qd.cam_tilt_max_deg),
            arming_min_dist_m: q.map_or(0.0, |qd| qd.arming_min_dist_m.max(0.0)),
            arming_min_time_s: q.map_or(0.0, |qd| qd.arming_min_time_s.max(0.0)),
            impact_detonate_min_speed_mps: q.map_or(0.0, |qd| qd.impact_detonate_min_speed_mps),
            supports_acro: q.is_some_and(|qd| qd.supports_acro),
            supports_hover_hold,
            supports_rth: q.is_some_and(|qd| qd.supports_rth),
            rpm_cruise: spec.model.propeller_rpm_cruise.max(1200.0),
            rpm_dive: spec
                .model
                .propeller_rpm_dive
                .max(spec.model.propeller_rpm_cruise),
            total_mass_kg: (base_mass_kg + fiber_mass_kg).max(0.25),
        }
    }
}

/// Betaflight angular rate curve (`deg/s`) matching `FPVtoMinecraft`.
pub fn bf_rate(input: f32, rc_rate: f32, super_rate: f32, expo: f32) -> f32 {
    if !input.is_finite() || !rc_rate.is_finite() || !super_rate.is_finite() || !expo.is_finite() {
        return 0.0;
    }
    let abs_in = input.abs();
    let mut rc = rc_rate;
    if rc > 2.0 {
        rc += 14.54 * (rc - 2.0);
    }
    let mut x = input;
    if expo != 0.0 {
        x = x * abs_in * abs_in * abs_in * expo + x * (1.0 - expo);
    }
    let mut angle_rate = 200.0 * rc * x;
    if super_rate != 0.0 {
        let super_factor = 1.0 / (1.0 - abs_in * super_rate).clamp(0.01, 1.0);
        angle_rate *= super_factor;
    }
    angle_rate
}

/// Persistent kinematic, battery, arming, and tether state for one quadrotor UAV.
#[derive(Debug, Clone, PartialEq)]
pub struct QuadUavState {
    pub params: QuadFlightParams,
    pub phase: UavFlightPhase,
    pub mode: QuadFlightMode,
    pub pos: DVec3,
    pub prev_pos: DVec3,
    pub home_pos: DVec3,
    pub vel: DVec3,
    pub rot: Quat,
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub roll_rad: f32,
    pub cam_tilt_deg: f32,
    pub rotor_rpm: f32,
    pub engine_damaged: bool,
    pub remaining_battery_s: f32,
    pub max_battery_s: f32,
    pub flight_time_s: f32,
    pub distance_from_home_m: f32,
    pub warhead_armed: bool,
    pub fiber_optic: bool,
    pub fiber_used_m: f32,
    pub fiber_snapped: bool,
    pub fiber_tension_timer_s: f32,
    pub fiber_tension_01: f32,
    pub rth_altitude_target_y: Option<f64>,
    pub grounded_idle: bool,
    pub detached_hover: bool,
    pub smooth_yaw_rate: f32,
    pub smooth_pitch_rate: f32,
    pub smooth_roll_rate: f32,
}

/// Pilot control and environmental inputs consumed by [`step_quad_uav`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct QuadPilotInput {
    pub mode: QuadFlightMode,
    /// `[-1, 1]` vertical rate in `Stabilized`/`HoverRecon`, or `[0, 1]` collective in `Acro`.
    pub throttle: f32,
    /// `[-1, 1]` forward/aft cyclic in `Stabilized`/`HoverRecon`, or pitch rate in `Acro`.
    pub pitch: f32,
    /// `[-1, 1]` right/left strafe in `Stabilized`/`HoverRecon`, or roll rate in `Acro`.
    pub roll: f32,
    /// `[-1, 1]` yaw rate command.
    pub yaw: f32,
    pub cam_tilt_deg: Option<f32>,
    pub link_lost: bool,
    pub rth_requested: bool,
    pub manual_detonate: bool,
    pub motors_armed: bool,
    /// Optional tether snag bend angle (`deg`, `0..=180`) around a solid voxel corner.
    pub fiber_snag_bend_deg: Option<f32>,
}

/// Discrete transitions and tether/arming events returned by [`step_quad_uav`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct QuadStepEvents {
    pub warhead_armed_now: bool,
    pub fiber_tension_warning: bool,
    pub fiber_snapped: bool,
    pub fiber_snap_reason: Option<FiberSnapReason>,
    pub battery_exhausted: bool,
    pub failsafe_entered: bool,
    pub manual_detonate_requested: bool,
    pub step_distance_m: f32,
}

impl QuadUavState {
    /// Creates a quadrotor flight state from `spec` at launch origin `origin`.
    pub fn from_spec(spec: &UavSpec, origin: DVec3, yaw_rad: f32, fiber_optic: bool) -> Self {
        let safe_origin = if origin.is_finite() {
            origin
        } else {
            DVec3::ZERO
        };
        let safe_yaw = wrap_angle_rad(if yaw_rad.is_finite() { yaw_rad } else { 0.0 });
        let q = spec.quad.as_ref();
        let use_fiber = fiber_optic && q.is_some_and(|qd| qd.supports_fiber_spool);
        let params = QuadFlightParams::from_spec(spec, use_fiber);

        let battery_s = if use_fiber {
            q.map(|qd| qd.fiber_battery_s)
                .filter(|v| *v > 0.0)
                .unwrap_or(spec.flight.max_fuel_s)
        } else {
            spec.flight.max_fuel_s
        }
        .max(1.0);

        let initial_mode = if params.supports_hover_hold {
            QuadFlightMode::HoverRecon
        } else {
            QuadFlightMode::Stabilized
        };
        let initial_phase = if params.supports_hover_hold {
            UavFlightPhase::ManualHoverRecon
        } else {
            UavFlightPhase::ManualFpvFlight
        };
        let cam_default = q.map_or(25.0, |qd| qd.cam_tilt_default_deg);
        let warhead_armed = params.arming_min_dist_m <= 0.0 && params.arming_min_time_s <= 0.0;

        Self {
            params,
            phase: initial_phase,
            mode: initial_mode,
            pos: safe_origin,
            prev_pos: safe_origin,
            home_pos: safe_origin,
            vel: DVec3::ZERO,
            rot: Quat::from_rotation_y(safe_yaw),
            yaw_rad: safe_yaw,
            pitch_rad: 0.0,
            roll_rad: 0.0,
            cam_tilt_deg: cam_default.clamp(params.cam_tilt_min_deg, params.cam_tilt_max_deg),
            rotor_rpm: params.rpm_cruise,
            engine_damaged: false,
            remaining_battery_s: battery_s,
            max_battery_s: battery_s,
            flight_time_s: 0.0,
            distance_from_home_m: 0.0,
            warhead_armed,
            fiber_optic: use_fiber,
            fiber_used_m: 0.0,
            fiber_snapped: false,
            fiber_tension_timer_s: 0.0,
            fiber_tension_01: 0.0,
            rth_altitude_target_y: None,
            grounded_idle: false,
            detached_hover: false,
            smooth_yaw_rate: 0.0,
            smooth_pitch_rate: 0.0,
            smooth_roll_rate: 0.0,
        }
    }

    /// Creates a parked ground-placed quadrotor starting in [`UavFlightPhase::GroundedIdle`].
    pub fn from_spec_grounded(
        spec: &UavSpec,
        pos: DVec3,
        yaw_rad: f32,
        has_battery: bool,
        fiber_optic: bool,
    ) -> Self {
        let mut state = Self::from_spec(spec, pos, yaw_rad, fiber_optic);
        state.grounded_idle = true;
        state.phase = UavFlightPhase::GroundedIdle;
        state.rotor_rpm = 0.0;
        state.vel = DVec3::ZERO;
        if !has_battery {
            state.remaining_battery_s = 0.0;
        }
        state
    }

    /// Cuts the fiber-optic tether externally (e.g., nearby explosion or tank track crush).
    pub fn cut_fiber_externally(&mut self) {
        if self.fiber_optic && !self.fiber_snapped {
            self.fiber_snapped = true;
            self.fiber_tension_01 = 1.0;
            self.mode = QuadFlightMode::FailsafeRthOrHover;
            self.phase = UavFlightPhase::FailsafeRthOrHover;
        }
    }

    /// Permanently kills motors, battery/power, and flight control after lethal frame/motor AA fire,
    /// imparting a realistic asymmetric dead-motor tumble impulse.
    pub fn kill_motors(&mut self) {
        self.kill_motors_with_impulse(Vec3::new(0.0, -0.45, 0.0), Vec3::new(-4.8, 5.4, 7.6));
    }

    /// Permanently kills motors and applies physical projectile knockback and 3-axis tumble spin.
    pub fn kill_motors_with_impulse(&mut self, impact_vel_kick: Vec3, tumble_omega_rad_s: Vec3) {
        self.engine_damaged = true;
        self.grounded_idle = false;
        self.detached_hover = false;
        self.remaining_battery_s = 0.0;
        self.rotor_rpm = 0.0;
        self.rth_altitude_target_y = None;
        self.mode = QuadFlightMode::FailsafeRthOrHover;
        self.phase = UavFlightPhase::BurningSpiral;
        if impact_vel_kick.is_finite() {
            self.vel += impact_vel_kick.as_dvec3();
        }
        if tumble_omega_rad_s.is_finite() {
            self.smooth_pitch_rate = tumble_omega_rad_s.x.clamp(-14.0, 14.0);
            self.smooth_yaw_rate = tumble_omega_rad_s.y.clamp(-14.0, 14.0);
            self.smooth_roll_rate = tumble_omega_rad_s.z.clamp(-14.0, 14.0);
        }
        if self.fiber_optic {
            self.fiber_snapped = true;
            self.fiber_tension_01 = 1.0;
        }
    }
}

/// Integrates one 6-DoF quadrotor step of `dt_s` seconds, handling `GroundedIdle`,
/// `Stabilized`, `Acro`, `HoverRecon`, `FailsafeRthOrHover`, arming gate, fiber-optic spool length,
/// and bend snap.
pub fn step_quad_uav(state: &mut QuadUavState, input: QuadPilotInput, dt_s: f32) -> QuadStepEvents {
    let mut events = QuadStepEvents::default();
    if !dt_s.is_finite() || dt_s <= 0.0 || !state.pos.is_finite() || !state.vel.is_finite() {
        return events;
    }

    let prev_phase = state.phase;
    state.prev_pos = state.pos;

    if let Some(cam_deg) = input.cam_tilt_deg.filter(|v| v.is_finite()) {
        state.cam_tilt_deg =
            cam_deg.clamp(state.params.cam_tilt_min_deg, state.params.cam_tilt_max_deg);
    }

    let effective_link_lost = input.link_lost || state.fiber_snapped;
    let a_max = state.params.max_thrust_accel_mps2.max(GRAVITY_MPS2 + 1.0);
    if state.grounded_idle {
        let effective_mode = match input.mode {
            QuadFlightMode::Acro if state.params.supports_acro => QuadFlightMode::Acro,
            QuadFlightMode::Acro => QuadFlightMode::Stabilized,
            QuadFlightMode::HoverRecon if state.params.supports_hover_hold => {
                QuadFlightMode::HoverRecon
            }
            other => other,
        };
        let u_thr = if input.throttle.is_finite() {
            input.throttle.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let auto_arm_hover = effective_mode == QuadFlightMode::HoverRecon
            && state.params.supports_hover_hold
            && input.throttle.is_finite()
            && input.throttle > 0.10;
        let motors_powered = !state.engine_damaged
            && !effective_link_lost
            && state.remaining_battery_s > 0.0
            && (input.motors_armed || auto_arm_hover);
        let can_liftoff = match effective_mode {
            QuadFlightMode::Acro => {
                (state.rot * Vec3::Y).y.max(0.0) * a_max * u_thr > GRAVITY_MPS2 + 0.25
            }
            QuadFlightMode::Stabilized | QuadFlightMode::HoverRecon => {
                input.throttle.is_finite() && input.throttle > 0.10
            }
            QuadFlightMode::FailsafeRthOrHover => false,
        };
        if motors_powered && can_liftoff {
            state.grounded_idle = false;
            state.flight_time_s = 0.0;
            state.rotor_rpm = state.params.rpm_cruise;
        } else {
            state.phase = if state.engine_damaged {
                UavFlightPhase::BurningSpiral
            } else {
                UavFlightPhase::GroundedIdle
            };
            state.vel = DVec3::ZERO;
            state.rotor_rpm = if motors_powered {
                state.params.rpm_cruise * (0.25 + 0.75 * u_thr)
            } else {
                0.0
            };
            state.smooth_yaw_rate = 0.0;
            state.smooth_pitch_rate = 0.0;
            state.smooth_roll_rate = 0.0;
            let k_level = (12.0 * dt_s).min(1.0);
            state.pitch_rad += (0.0 - state.pitch_rad) * k_level;
            state.roll_rad += (0.0 - state.roll_rad) * k_level;
            state.rot = Quat::from_euler(
                EulerRot::YXZ,
                state.yaw_rad,
                state.pitch_rad,
                state.roll_rad,
            );
            return events;
        }
    }

    state.remaining_battery_s = (state.remaining_battery_s - dt_s).max(0.0);
    if state.remaining_battery_s <= 0.0 {
        events.battery_exhausted = true;
    }

    let want_failsafe = effective_link_lost
        || events.battery_exhausted
        || state.engine_damaged
        || input.mode == QuadFlightMode::FailsafeRthOrHover
        || (input.rth_requested && state.params.supports_rth);
    let active_detached_hover = state.detached_hover && !want_failsafe;

    if state.engine_damaged {
        state.mode = QuadFlightMode::FailsafeRthOrHover;
        state.phase = UavFlightPhase::BurningSpiral;
    } else if want_failsafe {
        state.mode = QuadFlightMode::FailsafeRthOrHover;
        state.phase = UavFlightPhase::FailsafeRthOrHover;
    } else if active_detached_hover {
        state.mode = QuadFlightMode::HoverRecon;
        state.phase = UavFlightPhase::ManualHoverRecon;
    } else {
        let requested = match input.mode {
            QuadFlightMode::Acro if state.params.supports_acro => QuadFlightMode::Acro,
            QuadFlightMode::Acro => QuadFlightMode::Stabilized,
            QuadFlightMode::HoverRecon if state.params.supports_hover_hold => {
                QuadFlightMode::HoverRecon
            }
            other => other,
        };
        state.mode = requested;
        state.phase = match requested {
            QuadFlightMode::HoverRecon => UavFlightPhase::ManualHoverRecon,
            QuadFlightMode::FailsafeRthOrHover => UavFlightPhase::FailsafeRthOrHover,
            QuadFlightMode::Stabilized | QuadFlightMode::Acro => UavFlightPhase::ManualFpvFlight,
        };
    }

    if state.phase == UavFlightPhase::FailsafeRthOrHover
        && prev_phase != UavFlightPhase::FailsafeRthOrHover
    {
        events.failsafe_entered = true;
    }
    if input.manual_detonate && !effective_link_lost && !state.engine_damaged && state.warhead_armed
    {
        events.manual_detonate_requested = true;
    }

    let prev_vel = state.vel.as_vec3();
    let speed = prev_vel.length();
    let k_d = state.params.drag_coeff_inv_m.max(0.0);
    let v_max = state.params.max_speed_mps.max(1.0);

    let new_vel = if active_detached_hover {
        step_stabilized_or_hover(
            state,
            prev_vel,
            k_d,
            a_max,
            v_max,
            Vec3::ZERO,
            0.0,
            25.0_f32.to_radians(),
            0.14,
            dt_s,
        )
    } else {
        match state.mode {
            QuadFlightMode::Stabilized | QuadFlightMode::HoverRecon => {
                let yaw_rate_rad = state.params.acro_yaw_rate_deg_per_s.to_radians() * 0.55;
                let yaw_in = sanitize_unit_stick(input.yaw);
                let pitch_in = sanitize_unit_stick(input.pitch);
                let roll_in = sanitize_unit_stick(input.roll);
                let stick_xz = Vec2::new(pitch_in, roll_in);
                let stick_xz = if stick_xz.length() > 1.0 {
                    stick_xz.normalize()
                } else {
                    stick_xz
                };

                let fwd = Vec3::new(-state.yaw_rad.sin(), 0.0, -state.yaw_rad.cos());
                let right = Vec3::new(state.yaw_rad.cos(), 0.0, -state.yaw_rad.sin());
                let v_des_xz = (fwd * stick_xz.x + right * stick_xz.y) * v_max;
                let climb_max = if state.params.supports_hover_hold {
                    6.0
                } else {
                    12.0
                };
                let v_des_y = sanitize_unit_stick(input.throttle) * climb_max;
                let v_des = Vec3::new(v_des_xz.x, v_des_y, v_des_xz.z);
                let is_hover_recon =
                    state.mode == QuadFlightMode::HoverRecon || state.params.supports_hover_hold;
                let max_tilt_rad = if is_hover_recon {
                    state.params.stabilized_max_tilt_deg.min(30.0).to_radians()
                } else {
                    state.params.stabilized_max_tilt_deg.min(55.0).to_radians()
                };
                let tau_tilt = if is_hover_recon { 0.14 } else { 0.07 };

                step_stabilized_or_hover(
                    state,
                    prev_vel,
                    k_d,
                    a_max,
                    v_max,
                    v_des,
                    -yaw_in * yaw_rate_rad,
                    max_tilt_rad,
                    tau_tilt,
                    dt_s,
                )
            }
            QuadFlightMode::Acro => {
                state.rth_altitude_target_y = None;
                let mass_scale = (1.05 / state.params.total_mass_kg.max(0.25)).sqrt();
                let target_yaw_rate = -bf_rate(sanitize_unit_stick(input.yaw), 1.15, 0.67, 0.0)
                    .to_radians()
                    * mass_scale;
                let target_pitch_rate = -bf_rate(sanitize_unit_stick(input.pitch), 1.15, 0.67, 0.0)
                    .to_radians()
                    * mass_scale;
                let target_roll_rate = -bf_rate(sanitize_unit_stick(input.roll), 1.15, 0.67, 0.0)
                    .to_radians()
                    * mass_scale;
                let alpha = dt_s / (dt_s + 0.04);
                state.smooth_yaw_rate += alpha * (target_yaw_rate - state.smooth_yaw_rate);
                state.smooth_pitch_rate += alpha * (target_pitch_rate - state.smooth_pitch_rate);
                state.smooth_roll_rate += alpha * (target_roll_rate - state.smooth_roll_rate);

                let delta_axis = Vec3::new(
                    state.smooth_pitch_rate,
                    state.smooth_yaw_rate,
                    state.smooth_roll_rate,
                ) * dt_s;
                state.rot = (state.rot * Quat::from_scaled_axis(delta_axis)).normalize();
                let (yaw, pitch, roll) = extract_yxz_euler(state.rot, state.yaw_rad);
                state.yaw_rad = yaw;
                state.pitch_rad = pitch;
                state.roll_rad = roll;

                let u_thr = if input.throttle.is_finite() {
                    input.throttle.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let thrust_vec = (state.rot * Vec3::Y) * (a_max * u_thr);
                let drag_vec = prev_vel * (-k_d * speed);
                let overspeed = (speed - v_max).max(0.0);
                let extra_drag = if overspeed > 0.0 && speed > 1e-3 {
                    prev_vel * (-2.5 * overspeed / speed)
                } else {
                    Vec3::ZERO
                };
                let a_net = thrust_vec + drag_vec + extra_drag - Vec3::new(0.0, GRAVITY_MPS2, 0.0);
                state.rotor_rpm = state.params.rpm_cruise * (0.35 + 0.65 * u_thr)
                    + (state.params.rpm_dive - state.params.rpm_cruise) * u_thr;
                prev_vel + a_net * dt_s
            }
            QuadFlightMode::FailsafeRthOrHover => {
                if state.params.supports_rth
                    && !state.fiber_snapped
                    && !events.battery_exhausted
                    && !state.engine_damaged
                {
                    let target_y = *state
                        .rth_altitude_target_y
                        .get_or_insert_with(|| state.pos.y.max(state.home_pos.y) + 40.0);
                    let to_home_xz = DVec3::new(
                        state.home_pos.x - state.pos.x,
                        0.0,
                        state.home_pos.z - state.pos.z,
                    );
                    let dist_xz = to_home_xz.length();
                    let rth_speed = (v_max * 0.72).min(14.0);
                    let v_des_xz = if dist_xz > 2.0 {
                        (to_home_xz / dist_xz).as_vec3() * rth_speed.min(dist_xz as f32 * 0.8)
                    } else {
                        Vec3::ZERO
                    };
                    let v_des_y = ((target_y - state.pos.y) as f32 * 0.8).clamp(-4.0, 5.0);
                    let v_des = Vec3::new(v_des_xz.x, v_des_y, v_des_xz.z);
                    if dist_xz > 3.0 {
                        state.yaw_rad =
                            wrap_angle_rad((-to_home_xz.x).atan2(-to_home_xz.z) as f32);
                    }
                    state.smooth_yaw_rate = 0.0;
                    state.smooth_pitch_rate = 0.0;
                    state.smooth_roll_rate = 0.0;
                    let drag_cancel = prev_vel * (k_d * speed);
                    let a_req = ((v_des - prev_vel) * 2.5
                        + drag_cancel
                        + Vec3::new(0.0, GRAVITY_MPS2, 0.0))
                    .clamp_length_max(a_max);
                    let rth_max_tilt_rad =
                        state.params.stabilized_max_tilt_deg.min(25.0).to_radians();
                    slew_orientation_to_thrust(state, a_req, rth_max_tilt_rad, 0.14, dt_s);
                    let a_net = a_req - drag_cancel - Vec3::new(0.0, GRAVITY_MPS2, 0.0);
                    state.rotor_rpm = state.params.rpm_cruise;
                    prev_vel + a_net * dt_s
                } else {
                    // Uncontrolled physical ballistic tumble after motor kill, fiber snap, radio link loss, or dead battery.
                    state.rotor_rpm = 0.0;
                    let omega_sum = state.smooth_pitch_rate.abs()
                        + state.smooth_yaw_rate.abs()
                        + state.smooth_roll_rate.abs();
                    if omega_sum < 0.75 {
                        state.smooth_pitch_rate = -4.2;
                        state.smooth_yaw_rate = 4.8;
                        state.smooth_roll_rate = 6.8;
                    }
                    let ang_damp = (-0.18 * dt_s).exp();
                    state.smooth_pitch_rate *= ang_damp;
                    state.smooth_yaw_rate *= ang_damp;
                    state.smooth_roll_rate *= ang_damp;
                    let delta_axis = Vec3::new(
                        state.smooth_pitch_rate,
                        state.smooth_yaw_rate,
                        state.smooth_roll_rate,
                    ) * dt_s;
                    state.rot = (state.rot * Quat::from_scaled_axis(delta_axis)).normalize();
                    let (yaw, pitch, roll) = extract_yxz_euler(state.rot, state.yaw_rad);
                    state.yaw_rad = yaw;
                    state.pitch_rad = pitch;
                    state.roll_rad = roll;

                    let drag_vec = prev_vel * (-k_d * speed);
                    let a_net = drag_vec - Vec3::new(0.0, GRAVITY_MPS2, 0.0);
                    prev_vel + a_net * dt_s
                }
            }
        }
    };

    state.vel = new_vel.as_dvec3();
    state.pos += (prev_vel.as_dvec3() + state.vel) * 0.5 * f64::from(dt_s);
    state.flight_time_s += dt_s;
    state.distance_from_home_m = state.pos.distance(state.home_pos) as f32;

    if !state.warhead_armed
        && state.distance_from_home_m >= state.params.arming_min_dist_m
        && state.flight_time_s >= state.params.arming_min_time_s
    {
        state.warhead_armed = true;
        events.warhead_armed_now = true;
    }

    let step_dist = state.pos.distance(state.prev_pos) as f32;
    events.step_distance_m = step_dist;

    if state.fiber_optic && !state.fiber_snapped {
        state.fiber_used_m += step_dist;
        if state.fiber_used_m >= state.params.fiber_max_length_m {
            state.fiber_snapped = true;
            state.fiber_tension_01 = 1.0;
            state.mode = QuadFlightMode::FailsafeRthOrHover;
            state.phase = UavFlightPhase::FailsafeRthOrHover;
            events.fiber_snapped = true;
            events.fiber_snap_reason = Some(FiberSnapReason::MaxLength);
            events.failsafe_entered = true;
        } else {
            let bend_deg = input
                .fiber_snag_bend_deg
                .filter(|v| v.is_finite())
                .unwrap_or(0.0);
            let cur_speed = state.vel.length() as f32;
            let warn_dur = state.params.fiber_snap_warn_s.max(0.05);
            if bend_deg >= state.params.fiber_snap_bend_deg
                && cur_speed > state.params.fiber_snap_min_speed_mps
            {
                state.fiber_tension_timer_s += dt_s;
                state.fiber_tension_01 = (state.fiber_tension_timer_s / warn_dur).clamp(0.0, 1.0);
                events.fiber_tension_warning = true;
                if state.fiber_tension_timer_s + 1e-4 >= warn_dur {
                    state.fiber_snapped = true;
                    state.mode = QuadFlightMode::FailsafeRthOrHover;
                    state.phase = UavFlightPhase::FailsafeRthOrHover;
                    events.fiber_snapped = true;
                    events.fiber_snap_reason = Some(FiberSnapReason::SharpBendTension);
                    events.failsafe_entered = true;
                }
            } else {
                state.fiber_tension_timer_s = (state.fiber_tension_timer_s - dt_s * 1.5).max(0.0);
                state.fiber_tension_01 = (state.fiber_tension_timer_s / warn_dur).clamp(0.0, 1.0);
            }
        }
    }

    events
}

fn extract_yxz_euler(rot: Quat, fallback_yaw: f32) -> (f32, f32, f32) {
    let fwd = rot * Vec3::NEG_Z;
    let right = rot * Vec3::X;
    let pitch = fwd.y.clamp(-1.0, 1.0).asin();
    let yaw = if fwd.y.abs() < 0.9995 {
        wrap_angle_rad((-fwd.x).atan2(-fwd.z))
    } else {
        fallback_yaw
    };
    let q_yp = Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0);
    let x_yp = q_yp * Vec3::X;
    let y_yp = q_yp * Vec3::Y;
    let roll = wrap_angle_rad(right.dot(y_yp).atan2(right.dot(x_yp)));
    (yaw, pitch, roll)
}

#[allow(clippy::too_many_arguments)]
fn step_stabilized_or_hover(
    state: &mut QuadUavState,
    prev_vel: Vec3,
    k_d: f32,
    a_max: f32,
    v_max: f32,
    v_des: Vec3,
    yaw_target_rate: f32,
    max_tilt_rad: f32,
    tau_tilt: f32,
    dt_s: f32,
) -> Vec3 {
    state.rth_altitude_target_y = None;
    let alpha_yaw = dt_s / (dt_s + 0.08);
    state.smooth_yaw_rate += alpha_yaw * (yaw_target_rate - state.smooth_yaw_rate);
    state.smooth_pitch_rate = 0.0;
    state.smooth_roll_rate = 0.0;
    state.yaw_rad = wrap_angle_rad(state.yaw_rad + state.smooth_yaw_rate * dt_s);

    let speed = prev_vel.length();
    let drag_cancel = prev_vel * (k_d * speed);
    let mut a_req = (v_des - prev_vel) * 3.0 + drag_cancel + Vec3::new(0.0, GRAVITY_MPS2, 0.0);

    // Preserve vertical lift within total thrust budget so horizontal acceleration never drops altitude.
    let ay_clamped = a_req.y.clamp(-a_max * 0.5, a_max * 0.95);
    let horiz_budget = (a_max * a_max - ay_clamped * ay_clamped).max(0.0).sqrt();
    let a_horiz = Vec2::new(a_req.x, a_req.z);
    let a_horiz_clamped = if a_horiz.length() > horiz_budget {
        a_horiz.normalize_or_zero() * horiz_budget
    } else {
        a_horiz
    };
    a_req = Vec3::new(a_horiz_clamped.x, ay_clamped, a_horiz_clamped.y);

    let a_net = a_req - drag_cancel - Vec3::new(0.0, GRAVITY_MPS2, 0.0);
    let next_v = prev_vel + a_net * dt_s;
    let clamped_v = if next_v.length() > v_max && v_des.y.abs() < 0.5 {
        let vh = Vec2::new(next_v.x, next_v.z);
        let vh_len = vh.length();
        if vh_len > v_max {
            let s = vh.normalize_or_zero() * v_max;
            Vec3::new(s.x, next_v.y, s.y)
        } else {
            next_v
        }
    } else {
        next_v
    };

    // Smoothly slew body orientation toward thrust direction without instantaneous tilt snaps.
    slew_orientation_to_thrust(state, a_req, max_tilt_rad, tau_tilt, dt_s);
    let thr_frac = (a_req.length() / a_max).clamp(0.0, 1.0);
    state.rotor_rpm =
        state.params.rpm_cruise + (state.params.rpm_dive - state.params.rpm_cruise) * thr_frac;
    clamped_v
}

fn slew_orientation_to_thrust(
    state: &mut QuadUavState,
    a_req: Vec3,
    max_tilt_rad: f32,
    tau_tilt: f32,
    dt_s: f32,
) {
    let thrust_dir = a_req.normalize_or_zero();
    let (target_pitch, target_roll) = if thrust_dir.length_squared() > 1e-6 {
        let fwd = Vec3::new(-state.yaw_rad.sin(), 0.0, -state.yaw_rad.cos());
        let right = Vec3::new(state.yaw_rad.cos(), 0.0, -state.yaw_rad.sin());
        (
            (-thrust_dir.dot(fwd))
                .clamp(-1.0, 1.0)
                .asin()
                .clamp(-max_tilt_rad, max_tilt_rad),
            (-thrust_dir.dot(right))
                .clamp(-1.0, 1.0)
                .asin()
                .clamp(-max_tilt_rad, max_tilt_rad),
        )
    } else {
        (0.0, 0.0)
    };
    let alpha_tilt = dt_s / (dt_s + tau_tilt.max(0.01));
    state.pitch_rad += alpha_tilt * (target_pitch - state.pitch_rad);
    state.roll_rad += alpha_tilt * (target_roll - state.roll_rad);
    state.rot = Quat::from_euler(
        EulerRot::YXZ,
        state.yaw_rad,
        state.pitch_rad,
        state.roll_rad,
    );
}

fn sanitize_unit_stick(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

fn wrap_angle_rad(a: f32) -> f32 {
    if !a.is_finite() {
        return 0.0;
    }
    let mut x = (a + PI).rem_euclid(TAU) - PI;
    if x < -PI {
        x += TAU;
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;
    use sector0_data::uav::parse_uav_spec;

    const FPV_UAV_JSON: &str = include_str!("../../../assets/uav/fpv_quad_10/fpv_quad_10.uav.json");
    const MAVIC_UAV_JSON: &str = include_str!("../../../assets/uav/mavic_3t/mavic_3t.uav.json");

    #[test]
    fn bf_rate_matches_betaflight_curve() {
        assert_eq!(bf_rate(0.0, 1.15, 0.67, 0.0), 0.0);
        let r25 = bf_rate(0.25, 1.15, 0.67, 0.0);
        assert!(
            (68.5..=69.6).contains(&r25),
            "bf_rate(0.25) expected ~69.07 deg/s, got {r25}"
        );
        let r100 = bf_rate(1.0, 1.15, 0.67, 0.0);
        assert!(
            (696.0..=698.0).contains(&r100),
            "bf_rate(1.0) expected ~696.97 deg/s, got {r100}"
        );
        assert!((bf_rate(-1.0, 1.15, 0.67, 0.0) + r100).abs() < 1e-4);
    }

    #[test]
    fn acro_angular_lpf_smooths_step_input() {
        let fpv = parse_uav_spec(FPV_UAV_JSON).expect("fpv spec");
        let mut state = QuadUavState::from_spec(&fpv, DVec3::new(0.0, 40.0, 0.0), 0.0, false);
        let mass_scale = (1.05 / state.params.total_mass_kg.max(0.25)).sqrt();
        let target_roll_rate = -bf_rate(1.0, 1.15, 0.67, 0.0).to_radians() * mass_scale;

        let _ = step_quad_uav(
            &mut state,
            QuadPilotInput {
                mode: QuadFlightMode::Acro,
                throttle: 0.5,
                roll: 1.0,
                ..QuadPilotInput::default()
            },
            0.05,
        );

        let frac = state.smooth_roll_rate.abs() / target_roll_rate.abs();
        assert!(
            (0.50..0.65).contains(&frac),
            "40 ms LPF after 1 tick (0.05 s) must reach ~55.6% (<65%), got {:.3}",
            frac
        );
    }

    #[test]
    fn stabilized_and_hover_respect_max_tilt_without_snap() {
        let fpv = parse_uav_spec(FPV_UAV_JSON).expect("fpv spec");
        let mavic = parse_uav_spec(MAVIC_UAV_JSON).expect("mavic spec");

        let mut fpv_state = QuadUavState::from_spec(&fpv, DVec3::new(0.0, 40.0, 0.0), 0.0, false);
        let _ = step_quad_uav(
            &mut fpv_state,
            QuadPilotInput {
                mode: QuadFlightMode::Stabilized,
                pitch: 1.0,
                ..QuadPilotInput::default()
            },
            0.05,
        );
        assert!(
            fpv_state.pitch_rad.abs() > 0.05 && fpv_state.pitch_rad.abs() < 0.65,
            "FPV Stabilized tick 1 pitch must slew smoothly without 1.35 snap, got {}",
            fpv_state.pitch_rad
        );
        for _ in 0..30 {
            let _ = step_quad_uav(
                &mut fpv_state,
                QuadPilotInput {
                    mode: QuadFlightMode::Stabilized,
                    pitch: 1.0,
                    ..QuadPilotInput::default()
                },
                0.05,
            );
            assert!(
                fpv_state.pitch_rad.abs() <= 55.0_f32.to_radians() + 1e-4,
                "FPV Stabilized must respect <= 55 deg tilt, got {} deg",
                fpv_state.pitch_rad.to_degrees()
            );
        }

        let mut mav_state = QuadUavState::from_spec(&mavic, DVec3::new(0.0, 40.0, 0.0), 0.0, false);
        let _ = step_quad_uav(
            &mut mav_state,
            QuadPilotInput {
                mode: QuadFlightMode::HoverRecon,
                pitch: 1.0,
                ..QuadPilotInput::default()
            },
            0.05,
        );
        assert!(
            mav_state.pitch_rad.abs() > 0.02 && mav_state.pitch_rad.abs() < 0.30,
            "Mavic HoverRecon tick 1 pitch must slew gently, got {}",
            mav_state.pitch_rad
        );
        for _ in 0..30 {
            let _ = step_quad_uav(
                &mut mav_state,
                QuadPilotInput {
                    mode: QuadFlightMode::HoverRecon,
                    pitch: 1.0,
                    ..QuadPilotInput::default()
                },
                0.05,
            );
            assert!(
                mav_state.pitch_rad.abs() <= 30.0_f32.to_radians() + 1e-4,
                "Mavic HoverRecon must cap tilt <= 30 deg, got {} deg",
                mav_state.pitch_rad.to_degrees()
            );
        }
    }

    #[test]
    fn grounded_idle_stays_parked_and_lifts_off_on_arm_throttle() {
        let fpv = parse_uav_spec(FPV_UAV_JSON).expect("fpv spec");
        let mut parked =
            QuadUavState::from_spec_grounded(&fpv, DVec3::new(0.0, 64.0, 0.0), 0.25, true, false);
        assert!(parked.grounded_idle);
        assert_eq!(parked.phase, UavFlightPhase::GroundedIdle);
        assert_eq!(parked.rotor_rpm, 0.0);
        assert_eq!(parked.vel, DVec3::ZERO);

        let initial_batt = parked.remaining_battery_s;
        for _ in 0..20 {
            let ev = step_quad_uav(
                &mut parked,
                QuadPilotInput {
                    mode: QuadFlightMode::Stabilized,
                    throttle: 0.9,
                    motors_armed: false,
                    ..QuadPilotInput::default()
                },
                0.05,
            );
            assert!(!ev.battery_exhausted);
            assert!(parked.grounded_idle);
            assert_eq!(parked.phase, UavFlightPhase::GroundedIdle);
            assert_eq!(parked.rotor_rpm, 0.0);
            assert_eq!(parked.vel, DVec3::ZERO);
            assert_eq!(parked.remaining_battery_s, initial_batt);
        }

        // Armed + high throttle wakes from GroundedIdle and begins climbing.
        let _ = step_quad_uav(
            &mut parked,
            QuadPilotInput {
                mode: QuadFlightMode::Stabilized,
                throttle: 0.5,
                motors_armed: true,
                ..QuadPilotInput::default()
            },
            0.05,
        );
        assert!(!parked.grounded_idle);
        assert_eq!(parked.phase, UavFlightPhase::ManualFpvFlight);
        assert!(parked.rotor_rpm > 0.0);
        assert!(parked.vel.y > 0.0);
    }

    #[test]
    fn grounded_acro_fpv_spools_props_and_lifts_off_cleanly_radio_and_fiber() {
        let fpv = parse_uav_spec(FPV_UAV_JSON).expect("fpv spec");
        let mut liftoff_throttles = Vec::new();

        for fiber_optic in [false, true] {
            let mut state = QuadUavState::from_spec_grounded(
                &fpv,
                DVec3::new(0.0, 64.0, 0.0),
                0.3,
                true,
                fiber_optic,
            );
            let initial_batt = state.remaining_battery_s;
            let a_max = state.params.max_thrust_accel_mps2.max(GRAVITY_MPS2 + 1.0);
            let mut saw_spooling_on_ground = false;
            let mut liftoff_throttle: Option<f32> = None;

            for tick in 1..=40_u32 {
                let throttle = (tick as f32 * 0.02).min(1.0);
                let armed = throttle > 0.10;
                let expected_liftoff = armed && a_max * throttle > GRAVITY_MPS2 + 0.25;
                let prev_y = state.pos.y;

                // Mid-spool disarm check: dropping motors_armed on pad must stop props cleanly.
                if tick == 10 {
                    assert!(state.grounded_idle);
                    let _ = step_quad_uav(
                        &mut state,
                        QuadPilotInput {
                            mode: QuadFlightMode::Acro,
                            throttle,
                            motors_armed: false,
                            ..QuadPilotInput::default()
                        },
                        0.05,
                    );
                    assert!(state.grounded_idle);
                    assert_eq!(
                        state.rotor_rpm, 0.0,
                        "disarmed grounded quad must stop props"
                    );
                    assert_eq!(state.vel, DVec3::ZERO);
                    assert_eq!(state.remaining_battery_s, initial_batt);
                }

                let _ = step_quad_uav(
                    &mut state,
                    QuadPilotInput {
                        mode: QuadFlightMode::Acro,
                        throttle,
                        motors_armed: armed,
                        ..QuadPilotInput::default()
                    },
                    0.05,
                );

                if !expected_liftoff && liftoff_throttle.is_none() {
                    assert!(
                        state.grounded_idle,
                        "fiber={fiber_optic} tick={tick} thr={throttle:.2} must stay grounded_idle before thrust > gravity"
                    );
                    assert_eq!(state.phase, UavFlightPhase::GroundedIdle);
                    assert_eq!(state.vel, DVec3::ZERO);
                    assert_eq!(state.pos.y, 64.0);
                    assert_eq!(state.remaining_battery_s, initial_batt);
                    if armed {
                        let expected_rpm = state.params.rpm_cruise * (0.25 + 0.75 * throttle);
                        assert!(
                            (state.rotor_rpm - expected_rpm).abs() < 1e-3,
                            "armed spooling props expected {expected_rpm}, got {}",
                            state.rotor_rpm
                        );
                        saw_spooling_on_ground = true;
                    } else {
                        assert_eq!(state.rotor_rpm, 0.0);
                    }
                } else {
                    if liftoff_throttle.is_none() {
                        liftoff_throttle = Some(throttle);
                    }
                    assert!(
                        !state.grounded_idle,
                        "fiber={fiber_optic} tick={tick} thr={throttle:.2} must exit grounded_idle once thrust > gravity"
                    );
                    assert_eq!(state.phase, UavFlightPhase::ManualFpvFlight);
                    assert!(
                        state.vel.y > 0.0,
                        "fiber={fiber_optic} tick={tick} thr={throttle:.2} must climb on liftoff, vel.y={}",
                        state.vel.y
                    );
                    assert!(
                        state.pos.y > prev_y,
                        "fiber={fiber_optic} tick={tick} thr={throttle:.2} must rise monotonically, pos.y={} <= prev_y={}",
                        state.pos.y,
                        prev_y
                    );
                }
            }

            assert!(
                saw_spooling_on_ground,
                "fiber={fiber_optic} must spool props on ground before liftoff"
            );
            let lt = liftoff_throttle.expect("quad must lift off");
            assert!(
                state.pos.y > 66.0,
                "fiber={fiber_optic} must climb well above pad after 40 ticks, got y={}",
                state.pos.y
            );
            liftoff_throttles.push(lt);
        }

        assert!(
            liftoff_throttles[1] > liftoff_throttles[0],
            "heavier fiber FPV ({:.2}) must lift off at higher throttle than radio FPV ({:.2})",
            liftoff_throttles[1],
            liftoff_throttles[0]
        );
    }

    #[test]
    fn detached_hover_holds_altitude_for_fpv() {
        let fpv = parse_uav_spec(FPV_UAV_JSON).expect("fpv spec");
        let mut fpv_state = QuadUavState::from_spec(&fpv, DVec3::new(0.0, 50.0, 0.0), 0.0, false);
        fpv_state.vel = DVec3::new(3.0, -1.5, -2.5);
        fpv_state.detached_hover = true;

        for _ in 0..60 {
            let ev = step_quad_uav(&mut fpv_state, QuadPilotInput::default(), 0.05);
            assert!(!ev.failsafe_entered);
            assert_ne!(fpv_state.phase, UavFlightPhase::FailsafeRthOrHover);
        }
        assert!(
            (fpv_state.pos.y - 50.0).abs() <= 2.0,
            "Detached hover FPV must hold altitude within 2 m over 3 s, got y={}",
            fpv_state.pos.y
        );
        assert!(
            fpv_state.vel.y.abs() < 1.5,
            "Detached hover FPV vertical speed must settle near 0, got vy={}",
            fpv_state.vel.y
        );

        // True link loss still forces failsafe even when detached_hover is set.
        let ev = step_quad_uav(
            &mut fpv_state,
            QuadPilotInput {
                link_lost: true,
                ..QuadPilotInput::default()
            },
            0.05,
        );
        assert!(ev.failsafe_entered);
        assert_eq!(fpv_state.phase, UavFlightPhase::FailsafeRthOrHover);
    }

    #[test]
    fn rth_smoothly_levels_pitch_roll_and_rebuilds_rot() {
        let mavic = parse_uav_spec(MAVIC_UAV_JSON).expect("mavic spec");

        // Near home: tilted Mavic entering RTH must smoothly level pitch & roll and rebuild rot.
        let mut state = QuadUavState::from_spec(&mavic, DVec3::new(0.0, 40.0, 0.0), 0.3, false);
        state.pitch_rad = 0.45;
        state.roll_rad = -0.40;
        let initial_rot =
            Quat::from_euler(EulerRot::YXZ, state.yaw_rad, state.pitch_rad, state.roll_rad);
        state.rot = initial_rot;

        let rth_input = QuadPilotInput {
            mode: QuadFlightMode::HoverRecon,
            rth_requested: true,
            ..QuadPilotInput::default()
        };
        let ev = step_quad_uav(&mut state, rth_input, 0.05);
        assert!(ev.failsafe_entered);
        assert_eq!(state.phase, UavFlightPhase::FailsafeRthOrHover);
        assert!(
            state.pitch_rad.abs() < 0.45 && state.roll_rad.abs() < 0.40,
            "RTH tick 1 must decay tilt toward level, got pitch={}, roll={}",
            state.pitch_rad,
            state.roll_rad
        );
        assert_ne!(state.rot, initial_rot, "RTH must rebuild state.rot");
        let expected_rot =
            Quat::from_euler(EulerRot::YXZ, state.yaw_rad, state.pitch_rad, state.roll_rad);
        assert!(state.rot.dot(expected_rot).abs() > 0.9999);

        for _ in 0..39 {
            let _ = step_quad_uav(&mut state, rth_input, 0.05);
        }
        assert!(
            state.pitch_rad.abs() < 0.01 && state.roll_rad.abs() < 0.01,
            "RTH over home must settle level, got pitch={}, roll={}",
            state.pitch_rad,
            state.roll_rad
        );
        let settled_rot =
            Quat::from_euler(EulerRot::YXZ, state.yaw_rad, state.pitch_rad, state.roll_rad);
        assert!(state.rot.dot(settled_rot).abs() > 0.9999);

        // Distant transit: Mavic entering RTH must align yaw/pitch with return flight, level roll,
        // and keep state.rot synchronized with (yaw, pitch, roll).
        let mut far = QuadUavState::from_spec(&mavic, DVec3::new(0.0, 40.0, 0.0), 0.0, false);
        far.pos = DVec3::new(80.0, 40.0, 0.0);
        far.pitch_rad = 0.45;
        far.roll_rad = -0.45;
        far.rot = Quat::from_euler(EulerRot::YXZ, far.yaw_rad, far.pitch_rad, far.roll_rad);
        for _ in 0..30 {
            let _ = step_quad_uav(&mut far, rth_input, 0.05);
        }
        assert!(
            far.roll_rad.abs() < 0.01,
            "RTH transit must level roll, got roll={}",
            far.roll_rad
        );
        assert!(
            far.pitch_rad < 0.0 && far.pitch_rad.abs() <= 25.0_f32.to_radians() + 1e-4,
            "RTH transit pitch must align into bounded forward tilt, got pitch={}",
            far.pitch_rad
        );
        let far_expected =
            Quat::from_euler(EulerRot::YXZ, far.yaw_rad, far.pitch_rad, far.roll_rad);
        assert!(far.rot.dot(far_expected).abs() > 0.9999);
    }
}

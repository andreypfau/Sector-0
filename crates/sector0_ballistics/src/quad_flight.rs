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
                .unwrap_or(55.0),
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
            supports_hover_hold: q.is_some_and(|qd| qd.supports_hover_hold),
            supports_rth: q.is_some_and(|qd| qd.supports_rth),
            rpm_cruise: spec.model.propeller_rpm_cruise.max(1200.0),
            rpm_dive: spec
                .model
                .propeller_rpm_dive
                .max(spec.model.propeller_rpm_cruise),
        }
    }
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
        }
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

    /// Permanently kills motors, battery/power, and flight control after lethal frame/motor AA fire.
    pub fn kill_motors(&mut self) {
        self.engine_damaged = true;
        self.remaining_battery_s = 0.0;
        self.rotor_rpm = 0.0;
        self.rth_altitude_target_y = None;
        self.mode = QuadFlightMode::FailsafeRthOrHover;
        self.phase = UavFlightPhase::BurningSpiral;
        if self.fiber_optic {
            self.fiber_snapped = true;
            self.fiber_tension_01 = 1.0;
        }
    }
}

/// Integrates one 6-DoF quadrotor step of `dt_s` seconds, handling `Stabilized`, `Acro`,
/// `HoverRecon`, `FailsafeRthOrHover`, arming gate, fiber-optic spool length, and bend snap.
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

    state.remaining_battery_s = (state.remaining_battery_s - dt_s).max(0.0);
    if state.remaining_battery_s <= 0.0 {
        events.battery_exhausted = true;
    }

    let effective_link_lost = input.link_lost || state.fiber_snapped;
    let want_failsafe = effective_link_lost
        || events.battery_exhausted
        || state.engine_damaged
        || input.mode == QuadFlightMode::FailsafeRthOrHover
        || (input.rth_requested && state.params.supports_rth);

    if state.engine_damaged {
        state.mode = QuadFlightMode::FailsafeRthOrHover;
        state.phase = UavFlightPhase::BurningSpiral;
    } else if want_failsafe {
        state.mode = QuadFlightMode::FailsafeRthOrHover;
        state.phase = UavFlightPhase::FailsafeRthOrHover;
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
    let a_max = state.params.max_thrust_accel_mps2.max(GRAVITY_MPS2 + 1.0);
    let v_max = state.params.max_speed_mps.max(1.0);

    let new_vel = match state.mode {
        QuadFlightMode::Stabilized | QuadFlightMode::HoverRecon => {
            state.rth_altitude_target_y = None;
            let yaw_rate_rad = state.params.acro_yaw_rate_deg_per_s.to_radians() * 0.55;
            let yaw_in = sanitize_unit_stick(input.yaw);
            state.yaw_rad = wrap_angle_rad(state.yaw_rad - yaw_in * yaw_rate_rad * dt_s);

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

            let drag_cancel = prev_vel * (k_d * speed);
            let mut a_req =
                (v_des - prev_vel) * 3.0 + drag_cancel + Vec3::new(0.0, GRAVITY_MPS2, 0.0);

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
            let clamped_v = if next_v.length() > v_max && v_des_y.abs() < 0.5 {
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

            // Derive body orientation from thrust vector and yaw.
            let thrust_dir = a_req.normalize_or_zero();
            if thrust_dir.length_squared() > 1e-6 {
                let forward_proj = thrust_dir.dot(fwd);
                let right_proj = thrust_dir.dot(right);
                state.pitch_rad = (-forward_proj).asin().clamp(-1.35, 1.35);
                state.roll_rad = (-right_proj).asin().clamp(-1.35, 1.35);
                state.rot = Quat::from_euler(
                    EulerRot::YXZ,
                    state.yaw_rad,
                    state.pitch_rad,
                    state.roll_rad,
                );
            }
            let thr_frac = (a_req.length() / a_max).clamp(0.0, 1.0);
            state.rotor_rpm = state.params.rpm_cruise
                + (state.params.rpm_dive - state.params.rpm_cruise) * thr_frac;
            clamped_v
        }
        QuadFlightMode::Acro => {
            state.rth_altitude_target_y = None;
            let d_yaw = -sanitize_unit_stick(input.yaw)
                * state.params.acro_yaw_rate_deg_per_s.to_radians()
                * dt_s;
            let d_pitch = -sanitize_unit_stick(input.pitch)
                * state.params.acro_pitch_rate_deg_per_s.to_radians()
                * dt_s;
            let d_roll = -sanitize_unit_stick(input.roll)
                * state.params.acro_roll_rate_deg_per_s.to_radians()
                * dt_s;
            let dq = Quat::from_euler(EulerRot::YXZ, d_yaw, d_pitch, d_roll);
            state.rot = (state.rot * dq).normalize();
            let (ey, ep, er) = state.rot.to_euler(EulerRot::YXZ);
            state.yaw_rad = wrap_angle_rad(ey);
            state.pitch_rad = ep;
            state.roll_rad = er;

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
                    state.yaw_rad = (-to_home_xz.x).atan2(-to_home_xz.z) as f32;
                }
                let drag_cancel = prev_vel * (k_d * speed);
                let a_req =
                    ((v_des - prev_vel) * 2.5 + drag_cancel + Vec3::new(0.0, GRAVITY_MPS2, 0.0))
                        .clamp_length_max(a_max);
                let a_net = a_req - drag_cancel - Vec3::new(0.0, GRAVITY_MPS2, 0.0);
                state.rotor_rpm = state.params.rpm_cruise;
                prev_vel + a_net * dt_s
            } else {
                // Uncontrolled ballistic tumble after fiber snap, radio link loss, or dead battery.
                state.rotor_rpm = 0.0;
                let drag_vec = prev_vel * (-k_d * speed);
                let a_net = drag_vec - Vec3::new(0.0, GRAVITY_MPS2, 0.0);
                prev_vel + a_net * dt_s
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

//! Deterministic fixed-wing UAV flight physics and guidance (`shahed_136`, `lancet_3`, `rq20_puma`).
//!
//! Coordinates follow Sector-0 world conventions (`-Z` forward, `+X` right, `+Y` up; yaw `+CCW`
//! from top so `yaw = 0` faces `-Z` and `yaw = +pi/2` faces `-X`).

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use glam::DVec3;
use sector0_data::uav::{UavClass, UavSpec};
use sector0_protocol::messages::{UavFlightPhase, UavWaypointEntry};

const GRAVITY_MPS2: f64 = 9.81;
const GPS_CEP_BASE_M: f32 = 3.0;
const GPS_CEP_JAMMED_MAX_M: f32 = 18.0;
const ORBIT_AUTO_DIVE_FUEL_S: f32 = 25.0;
const DIVE_SUBSTEPS: usize = 4;

/// Terminal engagement behavior once fixed-wing route waypoints complete.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FixedWingTerminalMode {
    #[default]
    DirectDive = 0,
    LoiterOrbit = 1,
}

impl From<u8> for FixedWingTerminalMode {
    fn from(value: u8) -> Self {
        match value {
            1 => Self::LoiterOrbit,
            _ => Self::DirectDive,
        }
    }
}

/// Persistent kinematic, navigation, and damage state for one fixed-wing UAV.
#[derive(Debug, Clone, PartialEq)]
pub struct FixedWingUavState {
    pub pos: DVec3,
    pub prev_pos: DVec3,
    pub vel: DVec3,
    pub yaw_rad: f32,
    pub pitch_rad: f32,
    pub roll_rad: f32,
    pub elevon_left_rad: f32,
    pub elevon_right_rad: f32,
    pub prop_rpm: f32,
    pub phase: UavFlightPhase,
    pub phase_time_s: f32,
    pub total_flight_s: f32,
    pub remaining_fuel_s: f32,
    pub rato_attached: bool,
    pub terminal_mode: FixedWingTerminalMode,
    pub orbit_radius_m: f32,
    pub default_cruise_alt_m: f32,
    pub dive_angle_deg: f32,
    pub waypoints: Vec<UavWaypointEntry>,
    pub active_waypoint_idx: usize,
    pub target_pos: DVec3,
    /// Normalized EW jammer intensity `[0, 1]` experienced along terminal approach.
    pub jammer_intensity_01: f32,
    /// Effective GPS circular error probable (`3.0..=18.0 m`) latched/updated from EW jamming.
    pub gps_cep_m: f32,
    /// Deterministic unit vector in the XZ plane along which GPS CEP drift displaces `TGT`.
    pub gps_cep_dir_xz: [f32; 2],
    pub wing_left_destroyed: bool,
    pub wing_right_destroyed: bool,
    /// Partial asymmetric wing bullet damage (`+1` = left wing damaged, `-1` = right wing damaged).
    pub wing_damage_bias: f32,
    pub engine_damaged: bool,
    /// Normalized engine thrust health (`1.0` nominal -> `0.0` killed); drops smoothly on bullet hits.
    pub engine_health_01: f32,
    pub fuel_leak: bool,
    pub warhead_armed: bool,
    /// Remaining fuel threshold (`s`) that triggers automatic dive from `LoiterOrbit` (`<= 0` disables).
    pub auto_dive_remaining_fuel_s: f32,
    dive_aligned: bool,
}

/// Discrete transitions and events emitted by [`step_fixed_wing_uav`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FixedWingStepEvents {
    pub phase_changed: bool,
    pub previous_phase: UavFlightPhase,
    pub new_phase: UavFlightPhase,
    pub rato_jettisoned: bool,
    pub waypoint_reached: Option<usize>,
    pub entered_orbit: bool,
    pub entered_dive: bool,
    pub fuel_exhausted: bool,
    pub ground_impact: bool,
    pub gps_cep_m: f32,
}

impl FixedWingUavState {
    /// Initializes a fixed-wing UAV at launch from rail (`RatoBoost`), catapult (`Climb`),
    /// or hand throw (`HandLaunchClimb`) according to `spec.flight`.
    #[allow(clippy::too_many_arguments)]
    pub fn from_launch(
        spec: &UavSpec,
        origin: DVec3,
        launch_yaw_rad: f32,
        launch_pitch_deg: f32,
        terminal_mode: FixedWingTerminalMode,
        waypoints: Vec<UavWaypointEntry>,
        target_pos: DVec3,
        orbit_radius_m: f32,
        default_cruise_alt_m: f32,
        dive_angle_deg: f32,
        cep_seed: u64,
    ) -> Self {
        let safe_origin = finite_dvec3(origin, DVec3::ZERO);
        let safe_target = finite_dvec3(target_pos, safe_origin + DVec3::new(0.0, 0.0, -500.0));
        let yaw = wrap_angle_rad(finite_f32(launch_yaw_rad, 0.0));
        let mut waypoints = waypoints;
        let mut resolved_default_alt = default_cruise_alt_m;
        while let Some(last) = waypoints.last() {
            if (last.x - safe_target.x).hypot(last.z - safe_target.z) <= 5.0 {
                if !resolved_default_alt.is_finite() && last.cruise_alt_m.is_finite() {
                    resolved_default_alt = last.cruise_alt_m;
                }
                waypoints.pop();
            } else {
                break;
            }
        }

        let (phase, init_speed, init_pitch_deg, rato_attached) =
            if spec.flight.rato_duration_s > 0.0 {
                (
                    UavFlightPhase::RatoBoost,
                    0.0_f32,
                    finite_f32(launch_pitch_deg, 18.0),
                    true,
                )
            } else if spec.flight.hand_launch_speed_mps > 0.0 {
                (
                    UavFlightPhase::HandLaunchClimb,
                    spec.flight.hand_launch_speed_mps,
                    if launch_pitch_deg.is_finite() && launch_pitch_deg > 0.0 {
                        launch_pitch_deg
                    } else {
                        spec.flight.hand_launch_pitch_deg.max(10.0)
                    },
                    false,
                )
            } else {
                let cat_speed = if spec.flight.catapult_exit_speed_mps > 0.0 {
                    spec.flight.catapult_exit_speed_mps
                } else {
                    spec.flight.cruise_speed_mps
                };
                (
                    UavFlightPhase::Climb,
                    cat_speed,
                    finite_f32(launch_pitch_deg, 22.0),
                    false,
                )
            };

        let pitch_rad = init_pitch_deg.to_radians().clamp(-1.4, 1.4);
        let init_dir = dir_from_yaw_pitch(yaw, pitch_rad);
        let vel = init_dir * f64::from(init_speed.max(0.0));

        let cruise_alt = sanitize_cruise_alt(resolved_default_alt, spec);
        let orbit_r = sanitize_orbit_radius(orbit_radius_m, spec);
        let dive_deg = sanitize_dive_angle(dive_angle_deg, spec);
        let cep_dir_xz = unit_dir_from_seed(cep_seed);
        let prop_rpm = if rato_attached {
            0.0
        } else {
            spec.model.propeller_rpm_cruise.max(0.0)
        };
        let auto_dive_fuel = if spec.class == UavClass::LoiteringHeavy {
            ORBIT_AUTO_DIVE_FUEL_S
        } else {
            0.0
        };

        Self {
            pos: safe_origin,
            prev_pos: safe_origin,
            vel,
            yaw_rad: yaw,
            pitch_rad,
            roll_rad: 0.0,
            elevon_left_rad: 0.0,
            elevon_right_rad: 0.0,
            prop_rpm,
            phase,
            phase_time_s: 0.0,
            total_flight_s: 0.0,
            remaining_fuel_s: spec.flight.max_fuel_s.max(1.0),
            rato_attached,
            terminal_mode,
            orbit_radius_m: orbit_r,
            default_cruise_alt_m: cruise_alt,
            dive_angle_deg: dive_deg,
            waypoints,
            active_waypoint_idx: 0,
            target_pos: safe_target,
            jammer_intensity_01: 0.0,
            gps_cep_m: GPS_CEP_BASE_M,
            gps_cep_dir_xz: cep_dir_xz,
            wing_left_destroyed: false,
            wing_right_destroyed: false,
            wing_damage_bias: 0.0,
            engine_damaged: false,
            engine_health_01: 1.0,
            fuel_leak: false,
            warhead_armed: spec.warhead.is_some(),
            auto_dive_remaining_fuel_s: auto_dive_fuel,
            dive_aligned: false,
        }
    }

    /// Commands an immediate transition from `LoiterOrbit` or `Cruise` into `TerminalDive`.
    pub fn command_dive_now(&mut self, spec: &UavSpec) {
        if matches!(
            self.phase,
            UavFlightPhase::BurningSpiral | UavFlightPhase::OpticalTerminalLock
        ) {
            return;
        }
        if spec.flight.dive_angle_max_deg > 0.0 || spec.warhead.is_some() {
            self.phase = UavFlightPhase::TerminalDive;
            self.phase_time_s = 0.0;
            self.dive_aligned = false;
        }
    }

    /// Engages onboard optical contrast lock (`OpticalTerminalLock`), making guidance immune to EW.
    pub fn engage_optical_lock(&mut self, locked_target_pos: DVec3) {
        if self.phase == UavFlightPhase::BurningSpiral {
            return;
        }
        if locked_target_pos.is_finite() {
            self.target_pos = locked_target_pos;
        }
        self.phase = UavFlightPhase::OpticalTerminalLock;
        self.phase_time_s = 0.0;
        self.dive_aligned = true;
    }

    /// Releases optical lock and falls back to `TerminalDive` or `Cruise`.
    pub fn clear_optical_lock(&mut self) {
        if self.phase == UavFlightPhase::OpticalTerminalLock {
            self.phase = UavFlightPhase::TerminalDive;
            self.phase_time_s = 0.0;
        }
    }

    /// Applies partial bullet damage to a wing so even a single rifle hit induces a smooth,
    /// inertial off-course banked descent rather than snapping instantly.
    pub fn apply_wing_bullet_damage(&mut self, is_left: bool, severity_01: f32) {
        let sign = if is_left { 1.0 } else { -1.0 };
        let sev = severity_01.clamp(0.30, 1.0);
        self.wing_damage_bias = (self.wing_damage_bias + sign * sev).clamp(-1.0, 1.0);
        self.rato_attached = false;
        if self.phase != UavFlightPhase::BurningSpiral {
            self.phase = UavFlightPhase::BurningSpiral;
            self.phase_time_s = 0.0;
        }
    }

    /// Applies bullet damage to the pusher engine so even a single hit degrades thrust and
    /// bleeds airspeed smoothly into a nose-down glide.
    pub fn apply_engine_bullet_damage(&mut self, severity_01: f32) {
        let sev = severity_01.clamp(0.45, 1.0);
        self.engine_health_01 = (self.engine_health_01 - sev).clamp(0.0, 1.0);
        if self.engine_health_01 <= 0.15 {
            self.engine_damaged = true;
            self.engine_health_01 = 0.0;
        }
        self.rato_attached = false;
        if self.phase != UavFlightPhase::BurningSpiral {
            self.phase = UavFlightPhase::BurningSpiral;
            self.phase_time_s = 0.0;
        }
    }

    /// Marks structural wing/engine damage and switches the UAV into `BurningSpiral` descent.
    pub fn trigger_burning_spiral(&mut self, wing_left: bool, wing_right: bool, engine: bool) {
        self.wing_left_destroyed |= wing_left;
        self.wing_right_destroyed |= wing_right;
        if wing_left && !wing_right {
            self.wing_damage_bias = 1.0;
        } else if wing_right && !wing_left {
            self.wing_damage_bias = -1.0;
        }
        self.engine_damaged |= engine;
        if self.engine_damaged {
            self.engine_health_01 = 0.0;
            self.prop_rpm = 0.0;
        }
        self.rato_attached = false;
        if self.phase != UavFlightPhase::BurningSpiral {
            self.phase = UavFlightPhase::BurningSpiral;
            self.phase_time_s = 0.0;
        }
    }
}

/// Computes GPS terminal CEP radius (`3.0 m -> 18.0 m`) from normalized jammer intensity `[0, 1]`.
pub fn compute_gps_cep_radius_m(jammer_intensity_01: f32) -> f32 {
    let j = if jammer_intensity_01.is_finite() {
        jammer_intensity_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    GPS_CEP_BASE_M + (GPS_CEP_JAMMED_MAX_M - GPS_CEP_BASE_M) * j
}

/// Integrates one fixed-wing UAV step of `dt_s` seconds across all autonomous phases,
/// updating position, velocity, attitude, elevons, fuel, and GPS CEP drift.
pub fn step_fixed_wing_uav(
    state: &mut FixedWingUavState,
    spec: &UavSpec,
    target_vel: Option<DVec3>,
    ground_y_m: f64,
    dt_s: f32,
) -> FixedWingStepEvents {
    let prev_phase = state.phase;
    let mut events = FixedWingStepEvents {
        phase_changed: false,
        previous_phase: prev_phase,
        new_phase: prev_phase,
        rato_jettisoned: false,
        waypoint_reached: None,
        entered_orbit: false,
        entered_dive: false,
        fuel_exhausted: false,
        ground_impact: false,
        gps_cep_m: state.gps_cep_m,
    };

    if !dt_s.is_finite() || dt_s <= 0.0 || !state.pos.is_finite() || !state.vel.is_finite() {
        return events;
    }

    let safe_ground = if ground_y_m.is_finite() {
        ground_y_m
    } else {
        0.0
    };

    // Latch/update GPS CEP when exposed to EW jamming (OpticalTerminalLock ignores RF/GPS EW).
    let instant_cep = compute_gps_cep_radius_m(state.jammer_intensity_01);
    if state.phase == UavFlightPhase::OpticalTerminalLock {
        state.gps_cep_m = 0.0;
    } else {
        state.gps_cep_m = state.gps_cep_m.max(instant_cep);
    }
    events.gps_cep_m = state.gps_cep_m;

    // Drain fuel/battery (3x drain when fuselage fuel tank is punctured).
    if state.phase != UavFlightPhase::RatoBoost {
        let drain_mult = if state.fuel_leak { 3.0 } else { 1.0 };
        state.remaining_fuel_s = (state.remaining_fuel_s - dt_s * drain_mult).max(0.0);
        if state.remaining_fuel_s <= 0.0 && !state.engine_damaged {
            state.engine_damaged = true;
            state.prop_rpm = 0.0;
            events.fuel_exhausted = true;
            if state.phase != UavFlightPhase::BurningSpiral {
                state.phase = UavFlightPhase::BurningSpiral;
                state.phase_time_s = 0.0;
            }
        }
    }

    if (state.wing_left_destroyed || state.wing_right_destroyed || state.engine_damaged)
        && state.phase != UavFlightPhase::BurningSpiral
    {
        state.phase = UavFlightPhase::BurningSpiral;
        state.phase_time_s = 0.0;
    }

    state.prev_pos = state.pos;
    let mut pitch_cmd_rad = state.pitch_rad;
    let mut roll_target_rad = 0.0_f32;

    match state.phase {
        UavFlightPhase::RatoBoost => {
            let rato_dur = spec.flight.rato_duration_s.max(0.0);
            let boost_dir = dir_from_yaw_pitch(state.yaw_rad, state.pitch_rad);
            let prev_vel = state.vel;
            let prev_speed = prev_vel.length() as f32;
            let accel = spec.flight.rato_accel_mps2.max(0.0);
            let max_exit = if spec.flight.rato_exit_speed_mps > 0.0 {
                spec.flight.rato_exit_speed_mps
            } else {
                f32::INFINITY
            };
            let new_speed = (prev_speed + accel * dt_s).min(max_exit);
            state.vel = boost_dir * f64::from(new_speed);
            state.pos += (prev_vel + state.vel) * 0.5 * f64::from(dt_s);
            state.phase_time_s += dt_s;
            state.total_flight_s += dt_s;
            pitch_cmd_rad = state.pitch_rad;
            roll_target_rad = 0.0;

            if state.phase_time_s + 1e-4 >= rato_dur {
                state.rato_attached = false;
                state.prop_rpm = spec.model.propeller_rpm_cruise.max(0.0);
                state.phase = UavFlightPhase::Climb;
                state.phase_time_s = 0.0;
                events.rato_jettisoned = true;
            }
        }
        UavFlightPhase::HandLaunchClimb => {
            let target_alt = desired_altitude_m(state, spec, safe_ground);
            let (aim_pt, reached_wp) = current_nav_point(state, spec);
            if let Some(wp_idx) = reached_wp {
                events.waypoint_reached = Some(wp_idx);
            }
            let (lat_acc, target_roll) =
                compute_l1_point_guidance(state, spec, aim_pt, spec.flight.cruise_speed_mps);
            roll_target_rad = target_roll;
            pitch_cmd_rad = step_cruise_kinematics(
                state,
                spec,
                spec.flight.cruise_speed_mps,
                target_alt,
                lat_acc,
                1.65,
                dt_s,
            );
            state.prop_rpm = spec.model.propeller_rpm_cruise.max(0.0);
            state.phase_time_s += dt_s;
            state.total_flight_s += dt_s;

            let speed = state.vel.length() as f32;
            if speed >= spec.flight.cruise_speed_mps * 0.92 || state.phase_time_s >= 4.5 {
                state.phase = if state.pos.y >= target_alt - 4.0 {
                    UavFlightPhase::Cruise
                } else {
                    UavFlightPhase::Climb
                };
                state.phase_time_s = 0.0;
            }
        }
        UavFlightPhase::Climb => {
            let target_alt = desired_altitude_m(state, spec, safe_ground);
            let (aim_pt, reached_wp) = current_nav_point(state, spec);
            if let Some(wp_idx) = reached_wp {
                events.waypoint_reached = Some(wp_idx);
            }
            let (lat_acc, target_roll) =
                compute_route_or_dive_approach_guidance(state, spec, aim_pt, spec.flight.cruise_speed_mps);
            roll_target_rad = target_roll;
            pitch_cmd_rad = step_cruise_kinematics(
                state,
                spec,
                spec.flight.cruise_speed_mps,
                target_alt,
                lat_acc,
                1.0,
                dt_s,
            );
            state.prop_rpm = spec.model.propeller_rpm_cruise.max(0.0);
            state.phase_time_s += dt_s;
            state.total_flight_s += dt_s;

            if try_enter_direct_dive(state, spec) {
                events.entered_dive = true;
            } else if state.pos.y >= target_alt - 4.0 {
                state.phase = UavFlightPhase::Cruise;
                state.phase_time_s = 0.0;
            } else if state.active_waypoint_idx >= state.waypoints.len()
                && state.terminal_mode == FixedWingTerminalMode::LoiterOrbit
            {
                let eff_tgt = effective_gps_target(state, spec);
                let d_horiz = (eff_tgt.x - state.pos.x).hypot(eff_tgt.z - state.pos.z);
                let r_orbit = f64::from(state.orbit_radius_m.max(40.0));
                let min_clear_alt =
                    safe_ground + f64::from(spec.flight.terrain_clearance_min_m.min(18.0));
                if d_horiz <= (r_orbit * 1.35).max(r_orbit + 35.0) && state.pos.y >= min_clear_alt {
                    state.phase = UavFlightPhase::LoiterOrbit;
                    state.phase_time_s = 0.0;
                    events.entered_orbit = true;
                }
            }
        }
        UavFlightPhase::Cruise => {
            let target_alt = desired_altitude_m(state, spec, safe_ground);
            let (aim_pt, reached_wp) = current_nav_point(state, spec);
            if let Some(wp_idx) = reached_wp {
                events.waypoint_reached = Some(wp_idx);
            }
            let (lat_acc, target_roll) =
                compute_route_or_dive_approach_guidance(state, spec, aim_pt, spec.flight.cruise_speed_mps);
            roll_target_rad = target_roll;
            pitch_cmd_rad = step_cruise_kinematics(
                state,
                spec,
                spec.flight.cruise_speed_mps,
                target_alt,
                lat_acc,
                1.0,
                dt_s,
            );
            state.prop_rpm = spec.model.propeller_rpm_cruise.max(0.0);
            state.phase_time_s += dt_s;
            state.total_flight_s += dt_s;

            if state.active_waypoint_idx >= state.waypoints.len() {
                match state.terminal_mode {
                    FixedWingTerminalMode::LoiterOrbit => {
                        let eff_tgt = effective_gps_target(state, spec);
                        let d_horiz = (eff_tgt.x - state.pos.x).hypot(eff_tgt.z - state.pos.z);
                        let r_orbit = f64::from(state.orbit_radius_m.max(40.0));
                        if d_horiz <= (r_orbit * 1.35).max(r_orbit + 35.0) {
                            state.phase = UavFlightPhase::LoiterOrbit;
                            state.phase_time_s = 0.0;
                            events.entered_orbit = true;
                        }
                    }
                    FixedWingTerminalMode::DirectDive => {
                        if try_enter_direct_dive(state, spec) {
                            events.entered_dive = true;
                        }
                    }
                }
            }
        }
        UavFlightPhase::LoiterOrbit => {
            let alt_ref_y = if state.target_pos.y.is_finite() {
                safe_ground.max(state.target_pos.y)
            } else {
                safe_ground
            };
            let target_alt = (alt_ref_y + f64::from(state.default_cruise_alt_m))
                .max(alt_ref_y + f64::from(spec.flight.terrain_clearance_min_m));
            let v_loiter = if spec.flight.loiter_speed_mps > 0.0 {
                spec.flight.loiter_speed_mps
            } else {
                spec.flight.cruise_speed_mps * 0.82
            };
            let (lat_acc, target_roll) = compute_orbit_l1_guidance(state, spec);
            roll_target_rad = target_roll;
            pitch_cmd_rad =
                step_cruise_kinematics(state, spec, v_loiter, target_alt, lat_acc, 1.0, dt_s);
            state.prop_rpm = spec.model.propeller_rpm_cruise.max(0.0);
            state.phase_time_s += dt_s;
            state.total_flight_s += dt_s;

            if state.auto_dive_remaining_fuel_s > 0.0
                && state.remaining_fuel_s <= state.auto_dive_remaining_fuel_s
                && (spec.flight.dive_angle_max_deg > 0.0 || spec.warhead.is_some())
            {
                state.phase = UavFlightPhase::TerminalDive;
                state.phase_time_s = 0.0;
                events.entered_dive = true;
            }
        }
        UavFlightPhase::TerminalDive | UavFlightPhase::OpticalTerminalLock => {
            let is_optical = state.phase == UavFlightPhase::OpticalTerminalLock;
            let aim_pt = if is_optical {
                state.target_pos
            } else {
                effective_gps_target(state, spec)
            };
            let nav_n = if is_optical { 4.0 } else { 3.5 };
            let (pitch_cmd, roll_cmd) =
                step_dive_pn_kinematics(state, spec, aim_pt, target_vel, nav_n, dt_s);
            pitch_cmd_rad = pitch_cmd;
            roll_target_rad = roll_cmd;
            state.prop_rpm = if spec.model.propeller_rpm_dive > 0.0 {
                spec.model.propeller_rpm_dive
            } else {
                spec.model.propeller_rpm_cruise
            };
            state.phase_time_s += dt_s;
            state.total_flight_s += dt_s;
        }
        UavFlightPhase::BurningSpiral => {
            let (pitch_cmd, roll_cmd) = step_burning_spiral_kinematics(state, spec, dt_s);
            pitch_cmd_rad = pitch_cmd;
            roll_target_rad = roll_cmd;
            let target_rpm = if state.engine_damaged || state.engine_health_01 <= 0.05 {
                0.0
            } else {
                spec.model.propeller_rpm_cruise.max(0.0) * state.engine_health_01.clamp(0.0, 1.0)
            };
            // Wind prop RPM down naturally (sputter/coast) instead of instant cliff drop.
            let rpm_alpha = (1.0 - (-2.2 * dt_s).exp()).clamp(0.0, 1.0);
            state.prop_rpm += (target_rpm - state.prop_rpm) * rpm_alpha;
            if state.prop_rpm < 80.0 && target_rpm <= 0.0 {
                state.prop_rpm = 0.0;
            }
            state.phase_time_s += dt_s;
            state.total_flight_s += dt_s;
        }
        _ => {
            state.phase_time_s += dt_s;
            state.total_flight_s += dt_s;
        }
    }

    // Smooth bank attitude tracking and elevon mixing.
    let bank_max = if spec.flight.bank_max_deg > 0.0 {
        spec.flight.bank_max_deg.to_radians()
    } else {
        52.0_f32.to_radians()
    };
    let clamped_roll_target = if state.phase == UavFlightPhase::BurningSpiral {
        roll_target_rad
    } else {
        roll_target_rad.clamp(-bank_max, bank_max)
    };
    let bank_tau = spec.flight.bank_tau_s.max(0.05);
    let alpha_roll = (1.0 - (-dt_s / bank_tau).exp()).clamp(0.0, 1.0);
    if state.phase == UavFlightPhase::BurningSpiral
        && (state.wing_left_destroyed ^ state.wing_right_destroyed)
    {
        state.roll_rad = wrap_angle_rad(clamped_roll_target);
    } else {
        // Shortest wrapped angular delta avoids violent ±π unwinding snaps during damaged flight.
        let delta_roll = wrap_angle_rad(clamped_roll_target - state.roll_rad);
        state.roll_rad = wrap_angle_rad(state.roll_rad + alpha_roll * delta_roll);
    }

    update_elevons(state, spec, pitch_cmd_rad, clamped_roll_target);

    if state.pos.y <= safe_ground {
        events.ground_impact = true;
    }
    if state.phase != prev_phase {
        events.phase_changed = true;
        events.new_phase = state.phase;
    }

    events
}

fn current_nav_point(state: &mut FixedWingUavState, spec: &UavSpec) -> (DVec3, Option<usize>) {
    let l1 = f64::from(spec.flight.l1_lookahead_m.max(25.0));
    if let Some(wp) = state.waypoints.get(state.active_waypoint_idx).copied() {
        let wp_pt = DVec3::new(wp.x, state.pos.y, wp.z);
        let d_wp = (wp_pt.x - state.pos.x).hypot(wp_pt.z - state.pos.z);
        if d_wp <= l1 {
            let idx = state.active_waypoint_idx;
            state.active_waypoint_idx += 1;
            let next_pt = state.waypoints.get(state.active_waypoint_idx).map_or_else(
                || effective_gps_target(state, spec),
                |n| DVec3::new(n.x, state.pos.y, n.z),
            );
            return (next_pt, Some(idx));
        }

        // Pure-pursuit L1 point along the active segment [prev_wp -> wp].
        let seg_start = if state.active_waypoint_idx > 0 {
            let p = state.waypoints[state.active_waypoint_idx - 1];
            DVec3::new(p.x, state.pos.y, p.z)
        } else {
            state.pos
        };
        let seg_vec = DVec3::new(wp_pt.x - seg_start.x, 0.0, wp_pt.z - seg_start.z);
        let seg_len = seg_vec.length();
        if seg_len > 1.0 {
            let seg_dir = seg_vec / seg_len;
            let proj = ((state.pos.x - seg_start.x) * seg_dir.x
                + (state.pos.z - seg_start.z) * seg_dir.z)
                .clamp(0.0, seg_len);
            let look_s = (proj + l1).min(seg_len);
            let look_pt = DVec3::new(
                seg_start.x + seg_dir.x * look_s,
                state.pos.y,
                seg_start.z + seg_dir.z * look_s,
            );
            return (look_pt, None);
        }
        return (wp_pt, None);
    }

    (effective_gps_target(state, spec), None)
}

fn desired_altitude_m(state: &FixedWingUavState, spec: &UavSpec, ground_y_m: f64) -> f64 {
    let rel_alt = state
        .waypoints
        .get(state.active_waypoint_idx)
        .map_or(state.default_cruise_alt_m, |w| w.cruise_alt_m);
    let safe_rel = if rel_alt.is_finite() && rel_alt > 0.0 {
        rel_alt
    } else {
        state.default_cruise_alt_m
    };
    let alt_ref_y = if state.target_pos.y.is_finite() {
        ground_y_m.max(state.target_pos.y)
    } else {
        ground_y_m
    };
    (alt_ref_y + f64::from(safe_rel))
        .max(alt_ref_y + f64::from(spec.flight.terrain_clearance_min_m))
}

fn effective_gps_target(state: &FixedWingUavState, spec: &UavSpec) -> DVec3 {
    if spec.class != UavClass::LoiteringHeavy || state.gps_cep_m <= 0.0 {
        return state.target_pos;
    }
    let dx = f64::from(state.gps_cep_dir_xz[0] * state.gps_cep_m);
    let dz = f64::from(state.gps_cep_dir_xz[1] * state.gps_cep_m);
    DVec3::new(
        state.target_pos.x + dx,
        state.target_pos.y,
        state.target_pos.z + dz,
    )
}

/// Computes physical pull-over arc lead distances `(d_horiz, d_min, d_entry, cos_horiz, h_rel)`
/// for a DirectDive attack on `eff_tgt`.
fn direct_dive_geometry(
    state: &FixedWingUavState,
    spec: &UavSpec,
    eff_tgt: DVec3,
) -> Option<(f64, f64, f64, f64, f64)> {
    let dive_deg = f64::from(sanitize_dive_angle(state.dive_angle_deg, spec));
    if dive_deg <= 1.0 {
        return None;
    }
    let to = DVec3::new(eff_tgt.x - state.pos.x, 0.0, eff_tgt.z - state.pos.z);
    let d_horiz = to.length();
    let fwd_h = DVec3::new(
        -f64::from(state.yaw_rad.sin()),
        0.0,
        -f64::from(state.yaw_rad.cos()),
    );
    let cos_horiz = if d_horiz > 1e-3 {
        (to.dot(fwd_h) / d_horiz).clamp(-1.0, 1.0)
    } else {
        1.0
    };
    let h_rel = state.pos.y - eff_tgt.y;
    let sp = state
        .vel
        .length()
        .max(f64::from(spec.flight.cruise_speed_mps) * 0.7)
        * 1.12;
    let dive_lat_max = f64::from(
        spec.flight
            .dive_lat_accel_max_mps2
            .max(spec.flight.lat_accel_max_mps2)
            .max(12.0),
    );
    let r_pull = (sp * sp) / dive_lat_max;
    let cur_p = f64::from(state.pitch_rad).max(0.0);
    let dive_rad = dive_deg.to_radians();
    let d_entry = r_pull * (cur_p.sin() + dive_rad.sin())
        + (h_rel.max(0.0) - r_pull * (cur_p.cos() - dive_rad.cos())).max(0.0)
            / dive_rad.tan().max(0.1)
        + 15.0;
    let max_dive = 70.0_f64.to_radians();
    let dx_min = r_pull * (cur_p.sin() + max_dive.sin());
    let dy_min = r_pull * (cur_p.cos() - max_dive.cos());
    let d_min = (dx_min + (h_rel.max(0.0) - dy_min).max(0.0) / max_dive.tan() - 8.0).max(15.0);
    Some((d_horiz, d_min, d_entry, cos_horiz, h_rel))
}

fn try_enter_direct_dive(state: &mut FixedWingUavState, spec: &UavSpec) -> bool {
    if state.active_waypoint_idx < state.waypoints.len()
        || state.terminal_mode != FixedWingTerminalMode::DirectDive
    {
        return false;
    }
    let eff_tgt = effective_gps_target(state, spec);
    let Some((d_horiz, d_min, d_entry, cos_horiz, h_rel)) =
        direct_dive_geometry(state, spec, eff_tgt)
    else {
        return false;
    };
    if h_rel >= 20.0 && cos_horiz >= 0.94 && d_horiz >= d_min && d_horiz <= d_entry {
        state.phase = UavFlightPhase::TerminalDive;
        state.phase_time_s = 0.0;
        state.dive_aligned = true;
        return true;
    }
    false
}

/// L1 point guidance with turning-circle limit-cycle escape (brief straight fly-out unwind
/// whenever a waypoint or final DirectDive target sits inside `R_min = v_h^2 / a_max`).
fn compute_route_or_dive_approach_guidance(
    state: &FixedWingUavState,
    spec: &UavSpec,
    aim_pt: DVec3,
    nominal_speed: f32,
) -> (f32, f32) {
    let to = DVec3::new(aim_pt.x - state.pos.x, 0.0, aim_pt.z - state.pos.z);
    let dh = to.length();
    if dh <= 1e-3 {
        return (0.0, 0.0);
    }
    let fwd_h = DVec3::new(
        -f64::from(state.yaw_rad.sin()),
        0.0,
        -f64::from(state.yaw_rad.cos()),
    );
    let left_h = DVec3::new(fwd_h.z, 0.0, -fwd_h.x);
    let dx = to.dot(fwd_h);
    let dy = to.dot(left_h);
    let cos_h = (dx / dh).clamp(-1.0, 1.0);
    let vh = state
        .vel
        .x
        .hypot(state.vel.z)
        .max(f64::from(nominal_speed) * 0.75);
    let a_max = f64::from(spec.flight.lat_accel_max_mps2.max(4.0));
    let r_min = (vh * vh) / a_max;
    let l1 = f64::from(spec.flight.l1_lookahead_m.max(20.0));
    let turn_center_dist = dx.hypot(dy.abs() - r_min);

    if state.active_waypoint_idx < state.waypoints.len() {
        // Waypoint trapped inside turning circle: fly straight briefly to unwind outside R_min.
        if turn_center_dist < (r_min - l1 * 0.5).max(0.0) {
            return (0.0, 0.0);
        }
    } else if state.terminal_mode == FixedWingTerminalMode::DirectDive {
        let eff_tgt = effective_gps_target(state, spec);
        if let Some((dh_t, d_min, d_entry, cos_t, _)) = direct_dive_geometry(state, spec, eff_tgt) {
            let standoff = (d_entry + 20.0).max(r_min * 0.8);
            let trapped_or_too_close = (turn_center_dist < r_min + 15.0 && cos_t < 0.94)
                || dh_t < d_min + 10.0
                || (dx < 0.0 && dh_t < standoff);
            if trapped_or_too_close {
                return (0.0, 0.0);
            }
        }
    }
    let _ = cos_h;
    compute_l1_point_guidance(state, spec, aim_pt, nominal_speed)
}

fn compute_l1_point_guidance(
    state: &FixedWingUavState,
    spec: &UavSpec,
    aim_pt: DVec3,
    nominal_speed: f32,
) -> (f32, f32) {
    let to_aim = DVec3::new(aim_pt.x - state.pos.x, 0.0, aim_pt.z - state.pos.z);
    let dist = to_aim.length();
    if dist <= 1e-3 {
        return (0.0, 0.0);
    }
    let aim_dir = to_aim / dist;
    let l1_dist = dist.min(f64::from(spec.flight.l1_lookahead_m.max(20.0)));
    l1_lateral_accel(state, spec, aim_dir, l1_dist, nominal_speed)
}

fn compute_orbit_l1_guidance(state: &FixedWingUavState, spec: &UavSpec) -> (f32, f32) {
    let r_orbit = f64::from(state.orbit_radius_m.max(40.0));
    let l1 = f64::from(spec.flight.l1_lookahead_m.max(25.0));
    let offset = DVec3::new(
        state.pos.x - state.target_pos.x,
        0.0,
        state.pos.z - state.target_pos.z,
    );
    let r = offset.length();
    let r_hat = if r > 1e-3 { offset / r } else { DVec3::X };
    // CCW tangent in Sector-0 world XZ (+X right, -Z forward).
    let t_ccw = DVec3::new(r_hat.z, 0.0, -r_hat.x);

    let look_pt = if r > r_orbit * 1.45 {
        let cos_a = (r_orbit / r).clamp(-1.0, 1.0);
        let sin_a = (1.0 - cos_a * cos_a).max(0.0).sqrt();
        DVec3::new(
            state.target_pos.x + r_orbit * (r_hat.x * cos_a + t_ccw.x * sin_a),
            state.pos.y,
            state.target_pos.z + r_orbit * (r_hat.z * cos_a + t_ccw.z * sin_a),
        )
    } else {
        let d_theta = (l1 / r_orbit).clamp(0.15, 0.75);
        DVec3::new(
            state.target_pos.x + r_orbit * (r_hat.x * d_theta.cos() + t_ccw.x * d_theta.sin()),
            state.pos.y,
            state.target_pos.z + r_orbit * (r_hat.z * d_theta.cos() + t_ccw.z * d_theta.sin()),
        )
    };

    let to_look = DVec3::new(look_pt.x - state.pos.x, 0.0, look_pt.z - state.pos.z);
    let d_look = to_look.length().max(1.0);
    let aim_dir = to_look / d_look;
    let loiter_v = if spec.flight.loiter_speed_mps > 0.0 {
        spec.flight.loiter_speed_mps
    } else {
        spec.flight.cruise_speed_mps * 0.82
    };
    l1_lateral_accel(state, spec, aim_dir, d_look, loiter_v)
}

fn l1_lateral_accel(
    state: &FixedWingUavState,
    spec: &UavSpec,
    aim_dir: DVec3,
    l1_dist: f64,
    nominal_speed: f32,
) -> (f32, f32) {
    let fwd = DVec3::new(
        -f64::from(state.yaw_rad.sin()),
        0.0,
        -f64::from(state.yaw_rad.cos()),
    );
    let left = DVec3::new(fwd.z, 0.0, -fwd.x);
    let cos_eta = aim_dir.dot(fwd);
    let mut sin_eta = aim_dir.dot(left);
    if cos_eta < 0.0 {
        sin_eta = if sin_eta >= 0.0 { 1.0 } else { -1.0 };
    }

    let v_horiz = state
        .vel
        .x
        .hypot(state.vel.z)
        .max(f64::from(nominal_speed * 0.5));
    let a_max = f64::from(if spec.flight.lat_accel_max_mps2 > 0.0 {
        spec.flight.lat_accel_max_mps2
    } else {
        22.0
    });
    let a_lat = (2.0 * v_horiz * v_horiz / l1_dist.max(10.0) * sin_eta).clamp(-a_max, a_max);
    let roll_target = (a_lat as f32).atan2(GRAVITY_MPS2 as f32);
    (a_lat as f32, roll_target)
}

fn step_cruise_kinematics(
    state: &mut FixedWingUavState,
    spec: &UavSpec,
    target_speed_mps: f32,
    target_alt_m: f64,
    lat_accel_mps2: f32,
    thrust_scale: f32,
    dt_s: f32,
) -> f32 {
    let dt = f64::from(dt_s);
    let prev_vel = state.vel;
    let speed = prev_vel.length() as f32;
    let v_horiz = prev_vel.x.hypot(prev_vel.z).max(1.0);

    // Thrust & drag speed regulation toward target_speed_mps.
    let thrust_max = if spec.flight.thrust_accel_mps2 > 0.0 {
        spec.flight.thrust_accel_mps2 * thrust_scale.max(0.5)
    } else {
        4.5 * thrust_scale.max(0.5)
    };
    let k_d = spec.flight.drag_coeff_inv_m.max(0.0);
    let eq_thrust = k_d * target_speed_mps * target_speed_mps;
    let throttle_cmd = if speed < target_speed_mps {
        thrust_max.max(eq_thrust)
    } else {
        (eq_thrust - (speed - target_speed_mps) * 1.5).max(0.0)
    };
    let a_long = throttle_cmd - k_d * speed * speed;
    let new_speed =
        (speed + a_long * dt_s).clamp(8.0, spec.flight.cruise_speed_mps.max(15.0) * 1.15);

    // Yaw turn from lateral acceleration.
    let yaw_rate = f64::from(lat_accel_mps2) / v_horiz;
    let next_yaw = wrap_angle_rad(state.yaw_rad + (yaw_rate * dt) as f32);

    // Vertical climb/descent rate toward target altitude.
    let climb_max = f64::from(if spec.flight.climb_rate_max_mps > 0.0 {
        spec.flight.climb_rate_max_mps
    } else {
        8.5
    });
    let descent_max = f64::from(if spec.flight.descent_rate_max_mps > 0.0 {
        spec.flight.descent_rate_max_mps
    } else {
        7.5
    });
    let vy_cmd = (0.45 * (target_alt_m - state.pos.y)).clamp(-descent_max, climb_max);
    let max_vy = f64::from(new_speed) * 0.65;
    let vy_clamped = vy_cmd.clamp(-max_vy, max_vy);
    let new_vh = (f64::from(new_speed) * f64::from(new_speed) - vy_clamped * vy_clamped)
        .max(1.0)
        .sqrt();

    let new_vel = DVec3::new(
        -f64::from(next_yaw.sin()) * new_vh,
        vy_clamped,
        -f64::from(next_yaw.cos()) * new_vh,
    );

    state.yaw_rad = next_yaw;
    state.pitch_rad = (vy_clamped / f64::from(new_speed)).clamp(-1.0, 1.0).asin() as f32;
    state.vel = new_vel;
    state.pos += (prev_vel + new_vel) * 0.5 * dt;
    state.pitch_rad
}

fn step_dive_pn_kinematics(
    state: &mut FixedWingUavState,
    spec: &UavSpec,
    aim_pt: DVec3,
    target_vel: Option<DVec3>,
    nav_constant: f64,
    dt_s: f32,
) -> (f32, f32) {
    let sub_dt_f32 = dt_s / (DIVE_SUBSTEPS as f32);
    let sub_dt = f64::from(sub_dt_f32);
    let safe_tvel = target_vel.filter(|v| v.is_finite()).unwrap_or(DVec3::ZERO);

    let lat_max = f64::from(if spec.flight.dive_lat_accel_max_mps2 > 0.0 {
        spec.flight.dive_lat_accel_max_mps2
    } else if spec.flight.lat_accel_max_mps2 > 0.0 {
        spec.flight.lat_accel_max_mps2
    } else {
        28.0
    });

    let rpm_cruise = spec.model.propeller_rpm_cruise.max(1.0);
    let rpm_dive = if spec.model.propeller_rpm_dive > rpm_cruise {
        spec.model.propeller_rpm_dive
    } else {
        rpm_cruise
    };
    let dive_boost = (rpm_dive / rpm_cruise).powi(2).max(1.50);
    let dive_thrust = f64::from(spec.flight.thrust_accel_mps2.max(4.0) * dive_boost);
    let v_dive_max = f64::from(if spec.flight.dive_speed_max_mps > 0.0 {
        spec.flight.dive_speed_max_mps
    } else {
        spec.flight.cruise_speed_mps.max(50.0)
    });
    let default_dive_sin = f64::from(sanitize_dive_angle(state.dive_angle_deg, spec))
        .to_radians()
        .sin()
        .max(0.5);
    let equilibrium_k_d =
        (dive_thrust + GRAVITY_MPS2 * default_dive_sin) / (v_dive_max * v_dive_max);
    let k_d_dive = f64::from(spec.flight.drag_coeff_inv_m.max(0.0005)).min(equilibrium_k_d);

    let mut last_roll_cmd = 0.0_f32;
    let mut last_pitch_cmd = state.pitch_rad;

    for sub_idx in 0..DIVE_SUBSTEPS {
        let prev_vel = state.vel;
        let speed = prev_vel.length().max(1.0);
        let vel_hat = prev_vel / speed;

        // Advance estimated moving target across internal substeps.
        let sub_target = aim_pt + safe_tvel * (sub_dt * (sub_idx as f64));
        let r = sub_target - state.pos;
        let dist = r.length().max(0.25);

        let r_horiz = r.x.hypot(r.z);
        let v_horiz = prev_vel.x.hypot(prev_vel.z);
        let cos_horiz = if r_horiz > 1.0 && v_horiz > 1.0 {
            (r.x * prev_vel.x + r.z * prev_vel.z) / (r_horiz * v_horiz)
        } else {
            1.0
        };

        // Execute a tight banked descending turn directly toward the target bearing without any
        // flat outward standoff loop; engage full 3D PN dive guidance once aligned.
        if !state.dive_aligned {
            let h_above_tgt = state.pos.y - sub_target.y;
            if cos_horiz >= 0.85
                || (h_above_tgt <= 20.0 && cos_horiz >= 0.45)
                || state.phase == UavFlightPhase::OpticalTerminalLock
            {
                state.dive_aligned = true;
            } else {
                let aim_h = DVec3::new(r.x / r_horiz.max(1.0), 0.0, r.z / r_horiz.max(1.0));
                let fwd_h = DVec3::new(
                    -f64::from(state.yaw_rad.sin()),
                    0.0,
                    -f64::from(state.yaw_rad.cos()),
                );
                let left_h = DVec3::new(fwd_h.z, 0.0, -fwd_h.x);
                let dot_fwd = aim_h.dot(fwd_h);
                let dot_left = aim_h.dot(left_h);
                let sin_turn = if dot_fwd < 0.35 {
                    if dot_left >= 0.0 { 1.0 } else { -1.0 }
                } else {
                    (dot_left * 2.0).clamp(-1.0, 1.0)
                };
                let lat_a = (sin_turn * lat_max).clamp(-lat_max, lat_max);
                let yaw_rate = lat_a / v_horiz.max(12.0);
                let next_yaw = wrap_angle_rad(state.yaw_rad + (yaw_rate * sub_dt) as f32);
                let hold_speed = f64::from(if spec.flight.loiter_speed_mps > 0.0 {
                    spec.flight.loiter_speed_mps
                } else {
                    spec.flight.cruise_speed_mps * 0.82
                });
                let next_speed =
                    (speed + (hold_speed - speed) * 1.5 * sub_dt).clamp(12.0, v_dive_max);

                let los_pitch = (r.y / dist).clamp(-0.98, 0.0).asin();
                let min_turn_pitch = if h_above_tgt <= 65.0 { -0.08 } else { -0.25 };
                let turn_pitch = (los_pitch * 0.45).clamp(-0.55, min_turn_pitch);
                let desired_pitch = if cos_horiz >= 0.35 {
                    let blend = ((cos_horiz - 0.35) / 0.50).clamp(0.0, 1.0);
                    (turn_pitch + (los_pitch - turn_pitch) * blend).min(min_turn_pitch)
                } else {
                    turn_pitch
                };
                let cur_pitch = (prev_vel.y / speed).clamp(-1.0, 1.0).asin();
                let pitch_alpha = sub_dt / (sub_dt + 0.30);
                let next_pitch = cur_pitch + (desired_pitch - cur_pitch) * pitch_alpha;

                let new_vel = dir_from_yaw_pitch(next_yaw, next_pitch as f32) * next_speed;
                state.yaw_rad = next_yaw;
                state.pitch_rad = next_pitch as f32;
                state.vel = new_vel;
                state.pos += (prev_vel + new_vel) * 0.5 * sub_dt;
                last_roll_cmd = (lat_a as f32).atan2(GRAVITY_MPS2 as f32);
                last_pitch_cmd = desired_pitch as f32;
                continue;
            }
        }

        let v_rel = safe_tvel - prev_vel;
        let v_c = (-(r.dot(v_rel)) / dist).max(speed * 0.5);
        let omega = r.cross(v_rel) / (dist * dist);
        let a_pn = clamp_dvec3_len(nav_constant * v_c * omega.cross(vel_hat), lat_max);

        // Gravity assists dive along velocity; wings balance perpendicular gravity inside lat_max.
        let g_along = GRAVITY_MPS2 * (-vel_hat.y);
        let a_long = dive_thrust + g_along - k_d_dive * speed * speed;
        let next_speed = (speed + a_long * sub_dt).clamp(10.0, v_dive_max);

        let turned_dir = (vel_hat * next_speed + a_pn * sub_dt).normalize_or_zero();
        let new_vel = if turned_dir.length_squared() > 1e-8 {
            turned_dir * next_speed
        } else {
            vel_hat * next_speed
        };

        state.vel = new_vel;
        state.pos += (prev_vel + new_vel) * 0.5 * sub_dt;

        let vh = new_vel.x.hypot(new_vel.z);
        if vh > 0.25 {
            state.yaw_rad = (-new_vel.x).atan2(-new_vel.z) as f32;
        }
        state.pitch_rad = (new_vel.y / next_speed).clamp(-1.0, 1.0).asin() as f32;

        let left_h = DVec3::new(
            -f64::from(state.yaw_rad.cos()),
            0.0,
            f64::from(state.yaw_rad.sin()),
        );
        let lat_signed = a_pn.dot(left_h) as f32;
        last_roll_cmd = lat_signed.atan2(GRAVITY_MPS2 as f32);
        last_pitch_cmd = (r.y / dist).clamp(-1.0, 1.0).asin() as f32;
    }

    (last_pitch_cmd, last_roll_cmd)
}

fn step_burning_spiral_kinematics(
    state: &mut FixedWingUavState,
    spec: &UavSpec,
    dt_s: f32,
) -> (f32, f32) {
    let dt = f64::from(dt_s);
    let prev_vel = state.vel;
    let speed = prev_vel.length().max(1.0);
    let both_wings_gone = state.wing_left_destroyed && state.wing_right_destroyed;
    let one_wing_gone = state.wing_left_destroyed ^ state.wing_right_destroyed;
    let k_d = f64::from(spec.flight.drag_coeff_inv_m.max(0.002));

    let (next_yaw, next_pitch, target_roll, next_speed) = if one_wing_gone {
        // Snapped-off wing: steep asymmetric roll & spiral into the missing wing.
        let sign = if state.wing_left_destroyed { 1.0_f32 } else { -1.0_f32 };
        let roll_rate = sign * 165.0_f32.to_radians();
        let roll = wrap_angle_rad(state.roll_rad + roll_rate * dt_s);
        let yaw = wrap_angle_rad(state.yaw_rad + (f64::from(roll_rate * 0.45) * dt) as f32);
        let pitch = state.pitch_rad + (-0.62 - state.pitch_rad) * (dt_s * 1.4).clamp(0.0, 1.0);
        let accel = -GRAVITY_MPS2 * f64::from(pitch.sin()) - k_d * speed * speed;
        let spd = (speed + accel * dt).clamp(32.0, 65.0);
        (yaw, pitch, roll, spd)
    } else if both_wings_gone {
        // Both wings sheared off: ballistic nose-down plunge.
        let pitch = state.pitch_rad + (-1.10 - state.pitch_rad) * (dt_s * 1.8).clamp(0.0, 1.0);
        let roll = wrap_angle_rad(state.roll_rad + 0.55 * dt_s);
        let accel = -GRAVITY_MPS2 * f64::from(pitch.sin()) - k_d * 0.8 * speed * speed;
        let spd = (speed + accel * dt).clamp(28.0, 78.0);
        (state.yaw_rad, pitch, roll, spd)
    } else if state.engine_damaged || state.engine_health_01 < 0.85 {
        // Engine shot/starved with intact wings: bleed airspeed smoothly under drag and pitch
        // nose-down into an unpowered glide (plus mild drift if a wing also took bullets).
        let thrust_frac = if state.engine_damaged {
            0.0
        } else {
            f64::from(state.engine_health_01.clamp(0.0, 1.0))
        };
        let v_cruise = f64::from(spec.flight.cruise_speed_mps.max(25.0));
        let drag_accel = k_d * speed * speed;
        let thrust_accel = thrust_frac * k_d * v_cruise * v_cruise * 0.72;
        let stall_frac = (1.0 - (speed / v_cruise).clamp(0.25, 1.0)) as f32;
        let wing_bias = state.wing_damage_bias.clamp(-1.0, 1.0);
        let target_pitch = (-0.12 - 0.28 * stall_frac - 0.10 * wing_bias.abs()).clamp(-0.55, -0.06);
        let pitch = state.pitch_rad + (target_pitch - state.pitch_rad) * (dt_s * 0.85).clamp(0.0, 1.0);
        let wobble = (state.phase_time_s * 1.35).sin() * 6.0_f32.to_radians();
        let target_roll = (wing_bias * 24.0_f32.to_radians() + wobble).clamp(-0.62, 0.62);
        let turn_rate = f64::from(state.roll_rad.sin()) * (GRAVITY_MPS2 / speed.max(12.0)) * 0.42;
        let yaw = wrap_angle_rad(state.yaw_rad + (turn_rate * dt) as f32);
        let accel = thrust_accel - drag_accel - GRAVITY_MPS2 * f64::from(pitch.sin());
        let spd = (speed + accel * dt).clamp(16.0, v_cruise * 1.15);
        (yaw, pitch, target_roll, spd)
    } else {
        // Bullet-damaged wing (still structurally attached): gentle asymmetric lift loss,
        // modest bank into the wounded wing, smooth inertial off-course curve & gradual descent.
        let bias = if state.wing_damage_bias.abs() > 0.05 {
            state.wing_damage_bias.clamp(-1.0, 1.0)
        } else {
            0.55
        };
        let target_roll = (bias * 26.0_f32.to_radians()).clamp(-0.58, 0.58);
        let target_pitch = (-0.11 - 0.17 * bias.abs()).clamp(-0.36, -0.08);
        let pitch = state.pitch_rad + (target_pitch - state.pitch_rad) * (dt_s * 0.75).clamp(0.0, 1.0);
        // Coordinated inertial turn into the wounded wing as lift drops asymmetrically.
        let turn_rate = f64::from(state.roll_rad.sin()) * (GRAVITY_MPS2 / speed.max(15.0)) * 0.65;
        let yaw = wrap_angle_rad(state.yaw_rad + (turn_rate * dt) as f32);
        let v_target = f64::from(spec.flight.cruise_speed_mps.max(25.0))
            * (1.0 - 0.18 * f64::from(bias.abs()));
        let spd = (speed + (v_target - speed) * 0.55 * dt).clamp(24.0, 62.0);
        (yaw, pitch, target_roll, spd)
    };

    let new_vel = dir_from_yaw_pitch(next_yaw, next_pitch) * next_speed;
    state.yaw_rad = next_yaw;
    state.pitch_rad = next_pitch;
    state.vel = new_vel;
    state.pos += (prev_vel + new_vel) * 0.5 * dt;
    (next_pitch, target_roll)
}

fn update_elevons(
    state: &mut FixedWingUavState,
    spec: &UavSpec,
    pitch_cmd_rad: f32,
    roll_target_rad: f32,
) {
    let max_rad = if spec.model.elevon_max_deg > 0.0 {
        spec.model.elevon_max_deg.to_radians()
    } else {
        22.0_f32.to_radians()
    };
    let scale = max_rad / 22.0_f32.to_radians();
    let u_pitch = ((pitch_cmd_rad - state.pitch_rad) / 0.35).clamp(-1.0, 1.0);
    let u_roll = ((roll_target_rad - state.roll_rad) / 0.50).clamp(-1.0, 1.0);
    let pitch_def = 18.0_f32.to_radians() * scale * u_pitch;
    let roll_def = 14.0_f32.to_radians() * scale * u_roll;
    state.elevon_left_rad = (pitch_def + roll_def).clamp(-max_rad, max_rad);
    state.elevon_right_rad = (pitch_def - roll_def).clamp(-max_rad, max_rad);
}

fn sanitize_cruise_alt(alt_m: f32, spec: &UavSpec) -> f32 {
    let default = if spec.flight.cruise_alt_default_m > 0.0 {
        spec.flight.cruise_alt_default_m
    } else {
        70.0
    };
    let raw = if alt_m.is_finite() && alt_m > 0.0 {
        alt_m
    } else {
        default
    };
    if spec.flight.cruise_alt_max_m > spec.flight.cruise_alt_min_m {
        raw.clamp(
            spec.flight.cruise_alt_min_m.max(10.0),
            spec.flight.cruise_alt_max_m,
        )
    } else {
        raw.max(10.0)
    }
}

fn sanitize_orbit_radius(radius_m: f32, spec: &UavSpec) -> f32 {
    let default = if spec.flight.loiter_orbit_radius_m > 0.0 {
        spec.flight.loiter_orbit_radius_m
    } else {
        120.0
    };
    let raw = if radius_m.is_finite() && radius_m > 0.0 {
        radius_m
    } else {
        default
    };
    if spec.flight.loiter_orbit_radius_max_m > spec.flight.loiter_orbit_radius_min_m {
        raw.clamp(
            spec.flight.loiter_orbit_radius_min_m.max(30.0),
            spec.flight.loiter_orbit_radius_max_m,
        )
    } else {
        raw.max(30.0)
    }
}

fn sanitize_dive_angle(deg: f32, spec: &UavSpec) -> f32 {
    let default = if spec.flight.dive_angle_default_deg > 0.0 {
        spec.flight.dive_angle_default_deg
    } else {
        48.0
    };
    let raw = if deg.is_finite() && deg > 0.0 {
        deg
    } else {
        default
    };
    if spec.flight.dive_angle_max_deg > spec.flight.dive_angle_min_deg {
        raw.clamp(
            spec.flight.dive_angle_min_deg,
            spec.flight.dive_angle_max_deg,
        )
    } else {
        raw.clamp(0.0, 85.0)
    }
}

fn dir_from_yaw_pitch(yaw_rad: f32, pitch_rad: f32) -> DVec3 {
    let y = f64::from(yaw_rad);
    let p = f64::from(pitch_rad.clamp(-FRAC_PI_2 + 0.01, FRAC_PI_2 - 0.01));
    let cp = p.cos();
    DVec3::new(-y.sin() * cp, p.sin(), -y.cos() * cp)
}

fn clamp_dvec3_len(v: DVec3, max_len: f64) -> DVec3 {
    let len_sq = v.length_squared();
    if !len_sq.is_finite() || len_sq <= max_len * max_len {
        v
    } else {
        v * (max_len / len_sq.sqrt())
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

fn finite_f32(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

fn finite_dvec3(v: DVec3, fallback: DVec3) -> DVec3 {
    if v.is_finite() { v } else { fallback }
}

fn unit_dir_from_seed(seed: u64) -> [f32; 2] {
    let mut s = seed ^ 0x9E37_79B9_7F4A_7C15;
    s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = s;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    let bits = ((z ^ (z >> 31)) >> 40) as u32;
    let angle = (bits as f32 / ((1_u32 << 24) as f32)) * TAU;
    [angle.cos(), angle.sin()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use sector0_data::uav::parse_uav_spec;

    const SHAHED_UAV_JSON: &str =
        include_str!("../../../assets/uav/shahed_136/shahed_136.uav.json");
    const LANCET_UAV_JSON: &str = include_str!("../../../assets/uav/lancet_3/lancet_3.uav.json");
    const PUMA_UAV_JSON: &str = include_str!("../../../assets/uav/rq20_puma/rq20_puma.uav.json");

    #[test]
    fn terminal_dive_descends_immediately_without_outward_standoff_loop() {
        let shahed = parse_uav_spec(SHAHED_UAV_JSON).expect("shahed spec");
        let target = DVec3::ZERO;
        let mut s_state = FixedWingUavState::from_launch(
            &shahed,
            DVec3::new(120.0, 100.0, 0.0),
            0.0,
            0.0,
            FixedWingTerminalMode::LoiterOrbit,
            Vec::new(),
            target,
            120.0,
            100.0,
            48.0,
            1,
        );
        s_state.phase = UavFlightPhase::LoiterOrbit;
        s_state.rato_attached = false;
        s_state.vel = DVec3::new(0.0, 0.0, -42.0);
        s_state.command_dive_now(&shahed);

        let mut max_r = 0.0_f64;
        for _ in 0..50 {
            let _ = step_fixed_wing_uav(&mut s_state, &shahed, None, 0.0, 0.05);
            max_r = max_r.max(s_state.pos.x.hypot(s_state.pos.z));
        }
        assert!(
            max_r <= 122.0,
            "Shahed dive must NOT loop outward past orbit radius (got max_r={max_r:.2} m)"
        );
        assert!(
            s_state.pos.y <= 85.0,
            "Shahed dive must drop >= 15 m in 2.5 s (got y={:.2} m)",
            s_state.pos.y
        );
        assert!(
            s_state.pos.x.hypot(s_state.pos.z) < 110.0,
            "Shahed dive must close horizontal range to target (got r={:.2} m)",
            s_state.pos.x.hypot(s_state.pos.z)
        );

        let lancet = parse_uav_spec(LANCET_UAV_JSON).expect("lancet spec");
        let mut l_state = FixedWingUavState::from_launch(
            &lancet,
            DVec3::new(95.0, 80.0, 0.0),
            0.0,
            0.0,
            FixedWingTerminalMode::LoiterOrbit,
            Vec::new(),
            target,
            95.0,
            80.0,
            55.0,
            1,
        );
        l_state.phase = UavFlightPhase::LoiterOrbit;
        l_state.vel = DVec3::new(0.0, 0.0, -27.0);
        l_state.command_dive_now(&lancet);

        let mut max_l_r = 0.0_f64;
        for _ in 0..50 {
            let _ = step_fixed_wing_uav(&mut l_state, &lancet, None, 0.0, 0.05);
            max_l_r = max_l_r.max(l_state.pos.x.hypot(l_state.pos.z));
        }
        assert!(
            max_l_r <= 97.0,
            "Lancet dive must NOT loop outward past orbit radius (got max_r={max_l_r:.2} m)"
        );
        assert!(
            l_state.pos.y <= 65.0,
            "Lancet dive must drop >= 15 m in 2.5 s (got y={:.2} m)",
            l_state.pos.y
        );
        assert!(
            l_state.pos.x.hypot(l_state.pos.z) < 85.0,
            "Lancet dive must close horizontal range to target (got r={:.2} m)",
            l_state.pos.x.hypot(l_state.pos.z)
        );
    }

    #[test]
    fn rq20_climb_steers_toward_orbit_and_enters_loiter_quickly() {
        let puma = parse_uav_spec(PUMA_UAV_JSON).expect("puma spec");
        let target = DVec3::new(0.0, 0.0, -120.0);
        let mut state = FixedWingUavState::from_launch(
            &puma,
            DVec3::new(0.0, 2.0, 0.0),
            0.45,
            22.0,
            FixedWingTerminalMode::LoiterOrbit,
            Vec::new(),
            target,
            90.0,
            75.0,
            0.0,
            7,
        );

        let mut entered_loiter_at_s = None;
        let mut max_dist_from_tgt = 0.0_f64;
        for tick in 1..=320 {
            let _ = step_fixed_wing_uav(&mut state, &puma, None, 0.0, 0.05);
            let d = (state.pos.x - target.x).hypot(state.pos.z - target.z);
            max_dist_from_tgt = max_dist_from_tgt.max(d);
            if state.phase == UavFlightPhase::LoiterOrbit && entered_loiter_at_s.is_none() {
                entered_loiter_at_s = Some(tick as f32 * 0.05);
                break;
            }
        }
        let loiter_s = entered_loiter_at_s.expect("RQ-20 must enter LoiterOrbit within 16 s");
        assert!(loiter_s <= 16.0);
        assert!(
            max_dist_from_tgt < 250.0,
            "RQ-20 must steer into orbit without flying 580 m past target (max_d={max_dist_from_tgt:.1})"
        );
    }

    #[test]
    fn wing_break_spiral_rolls_and_turns_toward_broken_wing_under_yxz() {
        let shahed = parse_uav_spec(SHAHED_UAV_JSON).expect("shahed spec");

        let mut left_broken = FixedWingUavState::from_launch(
            &shahed,
            DVec3::new(0.0, 200.0, 0.0),
            0.0,
            0.0,
            FixedWingTerminalMode::DirectDive,
            Vec::new(),
            DVec3::new(0.0, 0.0, -500.0),
            120.0,
            200.0,
            48.0,
            1,
        );
        left_broken.phase = UavFlightPhase::Cruise;
        left_broken.rato_attached = false;
        left_broken.vel = DVec3::new(0.0, 0.0, -51.0);
        left_broken.trigger_burning_spiral(true, false, false);
        let _ = step_fixed_wing_uav(&mut left_broken, &shahed, None, 0.0, 0.05);
        assert!(
            left_broken.roll_rad > 0.0 && left_broken.yaw_rad > 0.0,
            "left wing break must roll +left-down and spiral left (+yaw), got roll={}, yaw={}",
            left_broken.roll_rad,
            left_broken.yaw_rad
        );

        let mut right_broken = FixedWingUavState::from_launch(
            &shahed,
            DVec3::new(0.0, 200.0, 0.0),
            0.0,
            0.0,
            FixedWingTerminalMode::DirectDive,
            Vec::new(),
            DVec3::new(0.0, 0.0, -500.0),
            120.0,
            200.0,
            48.0,
            1,
        );
        right_broken.phase = UavFlightPhase::Cruise;
        right_broken.rato_attached = false;
        right_broken.vel = DVec3::new(0.0, 0.0, -51.0);
        right_broken.trigger_burning_spiral(false, true, false);
        let _ = step_fixed_wing_uav(&mut right_broken, &shahed, None, 0.0, 0.05);
        assert!(
            right_broken.roll_rad < 0.0 && right_broken.yaw_rad < 0.0,
            "right wing break must roll -right-down and spiral right (-yaw), got roll={}, yaw={}",
            right_broken.roll_rad,
            right_broken.yaw_rad
        );
    }

    #[test]
    fn single_bullet_wing_glides_off_course_and_engine_hit_bleeds_speed_smoothly() {
        let shahed = parse_uav_spec(SHAHED_UAV_JSON).expect("shahed spec");
        let make_cruising = || {
            let mut st = FixedWingUavState::from_launch(
                &shahed,
                DVec3::new(0.0, 200.0, 0.0),
                0.0,
                0.0,
                FixedWingTerminalMode::DirectDive,
                Vec::new(),
                DVec3::new(0.0, 0.0, -800.0),
                120.0,
                200.0,
                48.0,
                7,
            );
            st.phase = UavFlightPhase::Cruise;
            st.rato_attached = false;
            st.vel = DVec3::new(0.0, 0.0, -51.0);
            st.prop_rpm = 4200.0;
            st
        };

        // 1 bullet to left wing: smooth gentle banked descent + inertial yaw drift without barrel rolling.
        let mut wing_hit = make_cruising();
        wing_hit.apply_wing_bullet_damage(true, 0.45);
        for _ in 0..40 {
            let _ = step_fixed_wing_uav(&mut wing_hit, &shahed, None, 0.0, 0.05);
        }
        assert!(wing_hit.pos.y < 195.0 && wing_hit.pos.y > 140.0, "gentle glide y={}", wing_hit.pos.y);
        assert!(wing_hit.roll_rad > 0.1 && wing_hit.roll_rad < 0.65, "modest bank roll={}", wing_hit.roll_rad);
        assert!(wing_hit.yaw_rad > 0.025, "inertial drift left yaw={}", wing_hit.yaw_rad);
        assert!(wing_hit.prop_rpm > 3000.0, "engine still running on wing-only hit");

        // Engine kill: loses airspeed, winds RPM down to 0, glides nose-down without violent spiral roll.
        let mut eng_hit = make_cruising();
        eng_hit.apply_engine_bullet_damage(1.0);
        for _ in 0..60 {
            let _ = step_fixed_wing_uav(&mut eng_hit, &shahed, None, 0.0, 0.05);
        }
        assert!(eng_hit.vel.length() < 46.0, "engine kill must bleed airspeed, got {}", eng_hit.vel.length());
        assert!(eng_hit.prop_rpm < 500.0, "engine RPM must wind down, got {}", eng_hit.prop_rpm);
        assert!(eng_hit.roll_rad.abs() < 0.35, "engine-only kill must glide, not corkscrew: roll={}", eng_hit.roll_rad);
        assert!(eng_hit.pos.y < 192.0, "engine-out glide must lose altitude");
    }
}

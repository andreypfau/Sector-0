use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::DataError;
use crate::ammo::ShellKind;

fn default_one() -> f32 {
    1.0
}

fn default_units_per_meter() -> f32 {
    16.0
}

fn default_shell_kind_he() -> ShellKind {
    ShellKind::He
}

/// Tactical archetype of an unmanned aerial vehicle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UavClass {
    #[default]
    LoiteringHeavy,
    ReconFixedWing,
    LoiteringGuided,
    FpvQuad,
    HoverReconBomber,
}

/// Signal encoding mode fed into the client anti-cheat jamming post-shader (`s0_uav_signal.fsh`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UavSignalMode {
    #[default]
    None,
    AnalogFpv,
    DigitalHd,
    LancetCam,
}

/// Server-side consequence when a UAV structural hitbox reaches `0 HP`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UavHitZoneDestroyAction {
    AirburstWarhead,
    FireAndSpiral,
    EngineKillSpiral,
    WingBreakSpiral,
    GimbalBlind,
}

/// Either a 3D pivot offset `[x, y, z]` or a scalar reference height in model units (`16 u = 1 m`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PivotEntry {
    Vec3([f32; 3]),
    Scalar(f32),
}

/// 3D Bedrock model asset bindings, bone map, rotor/elevon rates, and FLIR signature for a UAV.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UavModelDef {
    pub geo: String,
    pub texture: String,
    #[serde(default)]
    pub animation_preview: Option<String>,
    pub geometry_id: String,
    pub dimensions_u: [f32; 3],
    #[serde(default)]
    pub bones: BTreeMap<String, String>,
    #[serde(default)]
    pub pivots_u: BTreeMap<String, PivotEntry>,
    #[serde(default)]
    pub propeller_rpm_cruise: f32,
    #[serde(default)]
    pub propeller_rpm_dive: f32,
    #[serde(default)]
    pub elevon_max_deg: f32,
    #[serde(default)]
    pub flir_engine_heat: f32,
    #[serde(default)]
    pub flir_detect_range_m: f32,
}

/// Aerodynamic envelope, launch profile, L1 guidance, orbit, and fuel/battery endurance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UavFlightDef {
    pub mass_kg: f32,
    #[serde(default)]
    pub rato_duration_s: f32,
    #[serde(default)]
    pub rato_accel_mps2: f32,
    #[serde(default)]
    pub rato_exit_speed_mps: f32,
    #[serde(default)]
    pub hand_launch_speed_mps: f32,
    #[serde(default)]
    pub hand_launch_pitch_deg: f32,
    #[serde(default)]
    pub catapult_exit_speed_mps: f32,
    pub cruise_speed_mps: f32,
    #[serde(default)]
    pub loiter_speed_mps: f32,
    #[serde(default)]
    pub dive_speed_max_mps: f32,
    #[serde(default)]
    pub thrust_accel_mps2: f32,
    #[serde(default)]
    pub drag_coeff_inv_m: f32,
    #[serde(default)]
    pub climb_rate_max_mps: f32,
    #[serde(default)]
    pub descent_rate_max_mps: f32,
    #[serde(default)]
    pub cruise_alt_min_m: f32,
    #[serde(default)]
    pub cruise_alt_max_m: f32,
    #[serde(default)]
    pub cruise_alt_default_m: f32,
    #[serde(default)]
    pub terrain_clearance_min_m: f32,
    #[serde(default)]
    pub l1_lookahead_m: f32,
    #[serde(default)]
    pub lat_accel_max_mps2: f32,
    #[serde(default)]
    pub dive_lat_accel_max_mps2: f32,
    #[serde(default)]
    pub bank_max_deg: f32,
    #[serde(default)]
    pub bank_tau_s: f32,
    #[serde(default)]
    pub loiter_orbit_radius_m: f32,
    #[serde(default)]
    pub loiter_orbit_radius_min_m: f32,
    #[serde(default)]
    pub loiter_orbit_radius_max_m: f32,
    #[serde(default)]
    pub dive_angle_min_deg: f32,
    #[serde(default)]
    pub dive_angle_max_deg: f32,
    #[serde(default)]
    pub dive_angle_default_deg: f32,
    pub max_fuel_s: f32,
    #[serde(default)]
    pub max_waypoints: u8,
    #[serde(default)]
    pub rth_capable: bool,
}

/// 6-DoF quadrotor dynamics, fiber-optic tether limits, arming gate, and payload compatibility.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuadFlightDef {
    pub max_thrust_accel_mps2: f32,
    #[serde(default)]
    pub fiber_thrust_accel_mps2: f32,
    pub drag_coeff_inv_m: f32,
    pub max_speed_mps: f32,
    #[serde(default)]
    pub fiber_max_speed_mps: f32,
    #[serde(default)]
    pub fiber_battery_s: f32,
    #[serde(default)]
    pub fiber_max_length_m: f32,
    #[serde(default)]
    pub fiber_mass_kg: f32,
    #[serde(default)]
    pub fiber_snap_bend_deg: f32,
    #[serde(default)]
    pub fiber_snap_min_speed_mps: f32,
    #[serde(default)]
    pub fiber_snap_warn_s: f32,
    pub stabilized_max_tilt_deg: f32,
    #[serde(default)]
    pub acro_yaw_rate_deg_per_s: f32,
    #[serde(default)]
    pub acro_pitch_rate_deg_per_s: f32,
    #[serde(default)]
    pub acro_roll_rate_deg_per_s: f32,
    #[serde(default)]
    pub cam_tilt_min_deg: f32,
    #[serde(default)]
    pub cam_tilt_max_deg: f32,
    #[serde(default)]
    pub cam_tilt_default_deg: f32,
    #[serde(default)]
    pub ceiling_agl_min_m: f32,
    #[serde(default)]
    pub ceiling_agl_max_m: f32,
    #[serde(default)]
    pub arming_min_dist_m: f32,
    #[serde(default)]
    pub arming_min_time_s: f32,
    #[serde(default)]
    pub impact_detonate_min_speed_mps: f32,
    #[serde(default)]
    pub supports_acro: bool,
    #[serde(default)]
    pub supports_hover_hold: bool,
    #[serde(default)]
    pub supports_rth: bool,
    #[serde(default)]
    pub supports_fiber_spool: bool,
    #[serde(default)]
    pub max_drops: u8,
    #[serde(default)]
    pub compatible_payloads: Vec<String>,
}

/// Onboard camera/gimbal sensor capabilities, zoom steps, laser designation, and optical lock.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UavOpticsDef {
    pub camera_bone: String,
    #[serde(default)]
    pub gimbal_yaw_bone: Option<String>,
    pub base_fov_deg: f32,
    pub zoom_levels: Vec<f32>,
    #[serde(default)]
    pub has_flir: bool,
    #[serde(default)]
    pub has_lrf: bool,
    #[serde(default)]
    pub lrf_range_m: f32,
    #[serde(default)]
    pub spot_range_m: f32,
    #[serde(default)]
    pub spot_cooldown_s: f32,
    #[serde(default)]
    pub supports_ground_lock: bool,
    #[serde(default)]
    pub supports_nadir_toggle: bool,
    #[serde(default)]
    pub gimbal_pitch_min_deg: f32,
    #[serde(default)]
    pub gimbal_pitch_max_deg: f32,
    #[serde(default)]
    pub optical_lock_range_m: Option<f32>,
    #[serde(default)]
    pub optical_lock_cone_deg: Option<f32>,
    #[serde(default)]
    pub signal_mode: UavSignalMode,
}

/// Physical fragment burst distribution shared by UAV warheads and ordnance munitions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FragmentProfileDef {
    pub ground_count: u16,
    pub airburst_count: u16,
    pub speed_min_mps: f32,
    pub speed_max_mps: f32,
    pub drag_min_inv_m: f32,
    pub drag_max_inv_m: f32,
    pub hitbox_radius_m: f32,
    pub mass_min_g: f32,
    pub mass_max_g: f32,
    pub rha_pen_min_mm: f32,
    pub rha_pen_max_mm: f32,
}

/// Integral warhead specification for fixed-wing loitering munitions (`shahed_136`, `lancet_3`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UavWarheadDef {
    pub shell_id: String,
    #[serde(default = "default_shell_kind_he")]
    pub shell_kind: ShellKind,
    pub tnt_eq_kg: f32,
    #[serde(default = "default_one")]
    pub blast_energy_frac: f32,
    #[serde(default)]
    pub residual_fuel_kg_max: f32,
    #[serde(default)]
    pub residual_fuel_kg_min: f32,
    pub caliber_mm: f32,
    pub pen_0deg_mm: f32,
    pub pen_60deg_mm: f32,
    #[serde(default)]
    pub spall_rays: u16,
    #[serde(default)]
    pub overpressure_plate_max_mm: f32,
    #[serde(default)]
    pub overpressure_reach_m: f32,
    pub blast_power: f32,
    pub blast_radius_m: f32,
    pub max_crater_depth: u8,
    #[serde(default)]
    pub fuel_fire_patches_min: u8,
    #[serde(default)]
    pub fuel_fire_patches_max: u8,
    #[serde(default)]
    pub fuel_fire_duration_s: f32,
    #[serde(default)]
    pub fuel_fire_dps: f32,
    pub fragments: FragmentProfileDef,
}

/// Anti-air damage hitbox attached to a UAV skeleton bone in model units (`16 u = 1 m`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UavHitZoneDef {
    pub id: String,
    pub bone: String,
    pub center_u: [f32; 3],
    pub half_extents_u: [f32; 3],
    pub hp: f32,
    pub on_destroy: UavHitZoneDestroyAction,
}

/// Sound event IDs and retarded-time acoustic attenuation parameters for a UAV.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UavAudioDef {
    pub engine_loop: String,
    #[serde(default)]
    pub dive_scream: Option<String>,
    #[serde(default)]
    pub rato_launch: Option<String>,
    #[serde(default)]
    pub explosion: Option<String>,
    #[serde(default)]
    pub drop_servo: Option<String>,
    pub audible_range_m: f32,
    pub nominal_speed_mps: f32,
}

/// Complete specification loaded from `assets/uav/<id>/<id>.uav.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UavSpec {
    pub id: String,
    pub display_name: String,
    #[serde(default)]
    pub nation: String,
    #[serde(default = "default_units_per_meter")]
    pub units_per_meter: f32,
    #[serde(default)]
    pub class: UavClass,
    pub model: UavModelDef,
    pub flight: UavFlightDef,
    #[serde(default)]
    pub quad: Option<QuadFlightDef>,
    #[serde(default)]
    pub optics: Option<UavOpticsDef>,
    #[serde(default)]
    pub warhead: Option<UavWarheadDef>,
    pub hitboxes: Vec<UavHitZoneDef>,
    #[serde(default)]
    pub radio_range_m: f32,
    #[serde(default)]
    pub ew_susceptibility: f32,
    pub audio: UavAudioDef,
}

/// 3D Bedrock model and rail kinematics for a ground UAV launcher.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LauncherModelDef {
    pub geo: String,
    pub texture: String,
    #[serde(default)]
    pub animation_preview: Option<String>,
    pub geometry_id: String,
    pub dimensions_u: [f32; 3],
    #[serde(default)]
    pub bones: BTreeMap<String, String>,
    pub rail_pivot_u: [f32; 3],
    pub rail_pitch_deg: f32,
    pub rail_bedrock_rotation_deg: [f32; 3],
    pub drone_mount_local_pivot_u: [f32; 3],
    #[serde(default)]
    pub drone_mount_world_pos_u: Option<[f32; 3]>,
    #[serde(default)]
    pub drone_mount_world_pos_m: Option<[f32; 3]>,
    pub rail_slide_length_m: f32,
    pub rail_slide_length_u: f32,
    pub rail_slide_duration_s: f32,
}

/// Deployment clearance, rotation, reload, and survivability parameters for a ground launcher.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LauncherOperationDef {
    pub interact_range_m: f32,
    pub tablet_remote_range_m: f32,
    pub max_slope_deg: f32,
    pub clear_forward_m: f32,
    pub clear_rear_m: f32,
    pub yaw_step_deg: f32,
    pub yaw_rotate_time_s: f32,
    pub auto_turn_tolerance_deg: f32,
    pub reload_time_s: f32,
    #[serde(default)]
    pub deploy_time_s: f32,
    pub field_ammo_capacity: u8,
    pub hp: f32,
}

/// Rear RATO exhaust hazard cone emitted on booster ignition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LauncherBackblastDef {
    pub origin_local_u: [f32; 3],
    pub cone_length_m: f32,
    pub cone_half_angle_deg: f32,
    pub max_damage_hp: f32,
    pub blast_tnt_eq_kg: f32,
}

/// Sound event IDs for a ground UAV launcher.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LauncherAudioDef {
    #[serde(default)]
    pub launch_beep: Option<String>,
    #[serde(default)]
    pub rato_launch: Option<String>,
    #[serde(default)]
    pub catapult_launch: Option<String>,
}

/// Complete specification loaded from `assets/uav/<id>/<id>.launcher.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LauncherSpec {
    pub id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub nation: String,
    #[serde(default = "default_units_per_meter")]
    pub units_per_meter: f32,
    pub uav_id: String,
    #[serde(default)]
    pub is_enclosed_armor: bool,
    pub model: LauncherModelDef,
    pub operation: LauncherOperationDef,
    #[serde(default)]
    pub backblast: Option<LauncherBackblastDef>,
    pub audio: LauncherAudioDef,
}

/// Tactical category of an ordnance item or drone-mounted module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrdnanceKind {
    FpvWarhead,
    FiberSpool,
    DropMunition,
    FragGrenade,
}

/// Complete specification loaded from `assets/ordnance/<id>/<id>.ordnance.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrdnanceSpec {
    pub id: String,
    #[serde(default)]
    pub display_name: String,
    pub kind: OrdnanceKind,
    #[serde(default)]
    pub is_smoke: bool,
    #[serde(default)]
    pub shell_kind: Option<ShellKind>,
    #[serde(default)]
    pub caliber_mm: f32,
    #[serde(default)]
    pub pen_0deg_mm: f32,
    #[serde(default)]
    pub pen_60deg_mm: f32,
    #[serde(default)]
    pub explosive_mass_kg: f32,
    #[serde(default = "default_one")]
    pub blast_energy_frac: f32,
    #[serde(default)]
    pub blast_power: f32,
    #[serde(default)]
    pub blast_radius_m: f32,
    #[serde(default)]
    pub max_crater_depth: u8,
    #[serde(default)]
    pub spall_rays: u16,
    #[serde(default)]
    pub fuze_time_s: Option<f32>,
    #[serde(default)]
    pub throw_speed_high_mps: f32,
    #[serde(default)]
    pub throw_speed_underhand_mps: f32,
    #[serde(default)]
    pub drag_coeff: f32,
    #[serde(default)]
    pub mass_kg: f32,
    #[serde(default)]
    pub max_drops_per_sortie: u8,
    #[serde(default)]
    pub fragments: Option<FragmentProfileDef>,
    #[serde(default)]
    pub fiber_length_m: Option<f32>,
    #[serde(default)]
    pub required_bones: Vec<String>,
}

/// Parses a `.uav.json` string into a [`UavSpec`].
pub fn parse_uav_spec(json: &str) -> Result<UavSpec, DataError> {
    let spec: UavSpec = serde_json::from_str(json)?;
    Ok(spec)
}

/// Parses a `.launcher.json` string into a [`LauncherSpec`].
pub fn parse_launcher_spec(json: &str) -> Result<LauncherSpec, DataError> {
    let spec: LauncherSpec = serde_json::from_str(json)?;
    Ok(spec)
}

/// Parses an `.ordnance.json` string into an [`OrdnanceSpec`].
pub fn parse_ordnance_spec(json: &str) -> Result<OrdnanceSpec, DataError> {
    let spec: OrdnanceSpec = serde_json::from_str(json)?;
    Ok(spec)
}

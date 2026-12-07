use serde::{Deserialize, Serialize};

use crate::DataError;
use crate::ammo::ShellDef;
use crate::armor::{ArmorPlateDef, ModuleBoxDef};

/// Tactical combat class of a vehicle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VehicleClass {
    #[default]
    Mbt,
    Spg,
    Mlrs,
}

/// Running-gear drivetrain architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChassisKind {
    #[default]
    Tracked,
    Wheeled,
}

/// Engine drivetrain family controlling spool dynamics, exhaust VFX, and sound profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineKind {
    Turbine,
    #[default]
    Diesel,
}

/// Vehicle nation governing crew voice packs and UI branding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NationId {
    #[default]
    Usa,
    Ru,
    De,
}

/// First-person gunner sight reticle family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReticleStyle {
    #[default]
    NatoAbrams,
    NatoLeopard,
    RuSosna,
    RuTshsm,
    NatoArtillery,
    RuArtillery,
    MlrsQuadrant,
}

fn default_true() -> bool {
    true
}

fn default_one() -> f32 {
    1.0
}

/// Crew/player seating role inside a vehicle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeatRole {
    DriverMain,
    RcwsMg,
    GunnerOverride,
    CommanderSight,
}

/// Seated occupant position and eye anchor attached to a bone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeatDef {
    pub id: String,
    pub role: SeatRole,
    pub parent_bone: String,
    pub eye_pos: [f32; 3],
    pub seat_pos: [f32; 3],
    #[serde(default)]
    pub optic_id: Option<String>,
    #[serde(default = "default_true")]
    pub is_enclosed: bool,
}

/// First-person optic station with zoom steps and sensor capabilities.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpticDef {
    pub id: String,
    pub parent_bone: String,
    pub pos: [f32; 3],
    pub zoom_levels: Vec<f32>,
    #[serde(default)]
    pub has_flir: bool,
    #[serde(default)]
    pub has_nvg: bool,
    #[serde(default)]
    pub has_lrf: bool,
    #[serde(default)]
    pub flir_gen: u8,
    #[serde(default)]
    pub reticle_style: ReticleStyle,
    #[serde(default)]
    pub has_ir_spotlight: bool,
}

/// Forward-facing vehicle headlight emitter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeadlightDef {
    pub id: String,
    pub parent_bone: String,
    pub pos: [f32; 3],
    pub dir: [f32; 3],
    pub cone_deg: f32,
    pub range_m: f32,
}

/// Main turret, elevation, stabilizer, engine-deck clamp, and RCWS gimbal parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TurretDef {
    pub yaw_bone: String,
    pub pitch_bone: String,
    pub max_traverse_deg_per_sec: f32,
    pub max_elevation_deg_per_sec: f32,
    pub min_pitch_deg: f32,
    pub max_pitch_deg: f32,
    #[serde(default)]
    pub min_yaw_deg: Option<f32>,
    #[serde(default)]
    pub max_yaw_deg: Option<f32>,
    pub engine_deck_min_pitch_deg: f32,
    pub engine_deck_arc_half_deg: f32,
    pub has_stabilizer: bool,
    #[serde(default = "default_true")]
    pub detaches_on_cookoff: bool,
    #[serde(default)]
    pub rcws_yaw_bone: Option<String>,
    #[serde(default)]
    pub rcws_pitch_bone: Option<String>,
    #[serde(default)]
    pub rcws_traverse_deg_per_sec: f32,
    #[serde(default)]
    pub rcws_min_pitch_deg: f32,
    #[serde(default)]
    pub rcws_max_pitch_deg: f32,
    #[serde(default = "default_true")]
    pub rcws_stabilized: bool,
}

/// Geometry and texture UV rectangle for one instanced pixel track link.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackLinkDef {
    pub size: [f32; 3],
    pub uv_origin: [f32; 2],
    pub uv_size: [f32; 2],
    pub link_spacing: f32,
}

/// Suspension roadwheels, idler, sprocket, and closed-loop track geometry for one side.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackSideDef {
    pub root_bone: String,
    pub belt_bone_to_hide: String,
    pub idler_bone: String,
    pub idler_center: [f32; 3],
    pub idler_radius: f32,
    pub sprocket_bone: String,
    pub sprocket_center: [f32; 3],
    pub sprocket_radius: f32,
    pub roadwheel_bones: Vec<String>,
    pub roadwheel_centers: Vec<[f32; 3]>,
    pub roadwheel_radius: f32,
    pub suspension_travel_up: f32,
    pub suspension_travel_down: f32,
    pub upper_sag: f32,
    pub link: TrackLinkDef,
}

/// Left/right chassis side for an independent wheeled hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WheelSide {
    Left,
    Right,
}

/// Independent wheel hub geometry, steering/drive flags, and tire hitbox link.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WheelDef {
    pub id: String,
    pub bone: String,
    pub module_id: String,
    pub center: [f32; 3],
    pub radius_u: f32,
    pub width_u: f32,
    pub side: WheelSide,
    pub axle_index: u8,
    pub steerable: bool,
    pub driven: bool,
    pub suspension_travel_up: f32,
    pub suspension_travel_down: f32,
}

/// Multi-axle wheeled running gear specification (e.g., 6x6 truck chassis).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WheeledChassisDef {
    pub root_bone: String,
    pub max_steer_deg: f32,
    pub steer_rate_deg_per_sec: f32,
    pub min_intact_wheels_to_drive: u8,
    pub wheels: Vec<WheelDef>,
}

/// Ground stabilization mechanism deployed prior to artillery/MLRS firing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeployKind {
    #[default]
    None,
    RearSpade,
    HydraulicOutriggers,
}

/// Keyframed bone rotation and translation driven by normalized deploy progress `[0, 1]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeployBoneAnimDef {
    pub bone: String,
    #[serde(default)]
    pub deployed_rotation_deg: [f32; 3],
    #[serde(default)]
    pub deployed_offset_u: [f32; 3],
    #[serde(default)]
    pub phase_start: f32,
    #[serde(default = "default_one")]
    pub phase_end: f32,
}

/// Firing stabilization deployment timing, dispersion/recoil modifiers, and bone animations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeploySpec {
    pub kind: DeployKind,
    pub deploy_time_s: f32,
    pub undeploy_time_s: f32,
    pub can_fire_undeployed: bool,
    pub recoil_reduction_deployed: f32,
    pub undeployed_dispersion_mult: f32,
    #[serde(default)]
    pub animated_bones: Vec<DeployBoneAnimDef>,
}

/// Salvo targeting pattern for MLRS vehicles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MlrsFireMode {
    #[default]
    None,
    AreaCreepingSalvo,
    MultiTargetGmlrs,
}

/// Forward cab azimuth/elevation sector where MLRS rocket launch is inhibited.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CabExclusionZoneDef {
    pub yaw_half_deg: f32,
    pub min_pitch_deg: f32,
}

/// Rear exhaust hazard cone emitted behind an MLRS launcher on rocket launch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackblastDef {
    pub parent_bone: String,
    pub pos: [f32; 3],
    pub dir: [f32; 3],
    pub length_m: f32,
    pub half_angle_deg: f32,
    pub max_infantry_dmg: f32,
    pub block_break_range_m: f32,
}

/// Resupply mechanism for replenishing an MLRS rocket pod or tube pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PodReloadMode {
    #[default]
    PerTube,
    PodSwap,
}

/// Supply-point pod/tube reload parameters and optional crane animation bones.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PodReloadDef {
    pub reload_mode: PodReloadMode,
    pub pod_reload_s: f32,
    pub supply_radius_m: f32,
    #[serde(default)]
    pub crane_bone: Option<String>,
    #[serde(default)]
    pub pod_bone: Option<String>,
}

/// Visual dial/backlighting theme for an in-cab interception radio panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CabRadioStyle {
    #[default]
    RuAnalogAmber,
    UsaTacticalGreen,
}

/// In-cab dashboard radio panel bounds, bone attachment, and visual theme.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CabRadioDef {
    pub parent_bone: String,
    pub panel_bone: String,
    pub center_u: [f32; 3],
    pub half_extents_u: [f32; 3],
    pub facing_dir: [f32; 3],
    pub style: CabRadioStyle,
}

/// Artillery/MLRS indirect-fire capabilities, dispersion, safety zones, and resupply.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndirectFireSpec {
    pub supports_artillery_map: bool,
    pub supports_direct_fire: bool,
    pub allow_high_angle: bool,
    #[serde(default)]
    pub mrsi_max_rounds: u8,
    #[serde(default)]
    pub mrsi_burst_reload_s: f32,
    #[serde(default)]
    pub mlrs_mode: MlrsFireMode,
    #[serde(default)]
    pub salvo_presets: Vec<u8>,
    #[serde(default)]
    pub salvo_interval_s: f32,
    #[serde(default)]
    pub max_targets: u8,
    pub base_dispersion_mrad: [f32; 2],
    pub aim_settle_time_s: f32,
    #[serde(default)]
    pub cab_exclusion_zone: Option<CabExclusionZoneDef>,
    #[serde(default)]
    pub backblast: Option<BackblastDef>,
    #[serde(default)]
    pub pod_reload: Option<PodReloadDef>,
}

/// Tube lattice geometry and firing sequence for multi-tube MLRS pods.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RocketPodGridDef {
    pub rows: u8,
    pub cols: u8,
    pub origin_u: [f32; 3],
    pub col_step_u: [f32; 3],
    pub row_step_u: [f32; 3],
    #[serde(default)]
    pub fire_order: Vec<u8>,
}

/// Weapon mount classification for solo/crew control routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WeaponRole {
    MainCannon,
    CoaxMg,
    RcwsMg,
    ArtilleryHowitzer,
    MlrsLauncher,
}

impl WeaponRole {
    /// Returns `true` for a vehicle's primary cannon, howitzer, or MLRS launcher.
    pub const fn is_primary(self) -> bool {
        matches!(
            self,
            Self::MainCannon | Self::ArtilleryHowitzer | Self::MlrsLauncher
        )
    }

    /// Returns `true` for weapons with an animated reciprocating gun barrel.
    pub const fn has_barrel_recoil(self) -> bool {
        matches!(self, Self::MainCannon | Self::ArtilleryHowitzer)
    }
}

/// Weapon muzzle, casing ejection, barrel heat, reload/RPM, and ammo binding.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeaponMountDef {
    pub id: String,
    pub display_name: String,
    pub role: WeaponRole,
    pub parent_bone: String,
    pub muzzle_pos: [f32; 3],
    pub muzzle_dir: [f32; 3],
    #[serde(default)]
    pub casing_eject_pos: Option<[f32; 3]>,
    #[serde(default)]
    pub casing_eject_dir: Option<[f32; 3]>,
    #[serde(default)]
    pub casing_model_id: Option<String>,
    #[serde(default = "default_one")]
    pub casing_render_scale: f32,
    #[serde(default)]
    pub recoil_impulse_kn_s: Option<f32>,
    #[serde(default)]
    pub rocket_pod_grid: Option<RocketPodGridDef>,
    #[serde(default)]
    pub heat_bone: Option<String>,
    #[serde(default)]
    pub heat_per_shot: f32,
    #[serde(default)]
    pub cool_rate_per_sec: f32,
    #[serde(default)]
    pub reload_time_s: f32,
    pub rpm: f32,
    pub ammo_ids: Vec<String>,
    pub seat_control: SeatRole,
    #[serde(default)]
    pub fire_with_secondary_when_unmanned: bool,
    #[serde(default)]
    pub mag_capacity: u16,
    #[serde(default)]
    pub reserve_ammo: u16,
    #[serde(default)]
    pub mag_reload_s: f32,
    #[serde(default)]
    pub default_shell_weights: Vec<u16>,
}

/// Smoke grenade discharger bank attached to the turret.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SmokeLauncherDef {
    pub id: String,
    pub parent_bone: String,
    pub pos: [f32; 3],
    pub dir: [f32; 3],
    pub charges: u8,
}

/// Engine/APU exhaust VFX emitter anchor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExhaustDef {
    pub id: String,
    pub parent_bone: String,
    pub pos: [f32; 3],
    pub dir: [f32; 3],
}

/// Chassis drivetrain, suspension spring-damper, and hull collision bounds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MobilitySpec {
    pub mass_tons: f32,
    pub engine_power_hp: f32,
    pub max_forward_speed_mps: f32,
    pub max_reverse_speed_mps: f32,
    pub neutral_steer_deg_per_sec: f32,
    pub suspension_stiffness: f32,
    pub suspension_damping: f32,
    pub hull_half_extents_u: [f32; 3],
    #[serde(default)]
    pub engine_kind: EngineKind,
    #[serde(default = "default_true")]
    pub can_neutral_steer: bool,
    #[serde(default)]
    pub has_ess: bool,
}

/// Complete vehicle data specification exported alongside `.geo.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VehicleSpec {
    pub id: String,
    pub display_name: String,
    #[serde(default)]
    pub vehicle_class: VehicleClass,
    #[serde(default)]
    pub chassis_kind: ChassisKind,
    #[serde(default)]
    pub nation: NationId,
    pub units_per_meter: f32,
    pub mobility: MobilitySpec,
    pub turret: TurretDef,
    #[serde(default)]
    pub deploy: Option<DeploySpec>,
    #[serde(default)]
    pub indirect_fire: Option<IndirectFireSpec>,
    #[serde(default)]
    pub cab_radio: Option<CabRadioDef>,
    #[serde(default)]
    pub tracks_left: Option<TrackSideDef>,
    #[serde(default)]
    pub tracks_right: Option<TrackSideDef>,
    #[serde(default)]
    pub wheeled: Option<WheeledChassisDef>,
    pub armor_plates: Vec<ArmorPlateDef>,
    pub modules: Vec<ModuleBoxDef>,
    pub seats: Vec<SeatDef>,
    pub optics: Vec<OpticDef>,
    pub headlights: Vec<HeadlightDef>,
    pub weapons: Vec<WeaponMountDef>,
    pub shells: Vec<ShellDef>,
    pub smoke_launchers: Vec<SmokeLauncherDef>,
    #[serde(default)]
    pub exhausts: Vec<ExhaustDef>,
}

impl VehicleSpec {
    pub fn find_shell(&self, id: &str) -> Option<&ShellDef> {
        self.shells.iter().find(|s| s.id == id)
    }

    pub fn find_weapon(&self, id: &str) -> Option<&WeaponMountDef> {
        self.weapons.iter().find(|w| w.id == id)
    }

    pub fn find_plate(&self, id: &str) -> Option<&ArmorPlateDef> {
        self.armor_plates.iter().find(|p| p.id == id)
    }

    pub fn find_module(&self, id: &str) -> Option<&ModuleBoxDef> {
        self.modules.iter().find(|m| m.id == id)
    }
}

/// Parses a `.sector0.json` string into a [`VehicleSpec`].
pub fn parse_vehicle_spec(json: &str) -> Result<VehicleSpec, DataError> {
    let spec: VehicleSpec = serde_json::from_str(json)?;
    Ok(spec)
}

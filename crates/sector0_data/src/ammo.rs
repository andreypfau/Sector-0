use serde::{Deserialize, Serialize};

/// Terminal ballistics family governing ricochet curves, ERA interaction, and spalling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellKind {
    Apfsds,
    Heat,
    He,
    Aphe,
    Bullet,
    Rocket,
    GuidedRocket,
    GuidedArtillery,
    SmokeShell,
}

impl ShellKind {
    /// Returns `true` for high-explosive / warhead rounds that detonate with blast and overpressure.
    pub const fn is_explosive(self) -> bool {
        matches!(
            self,
            Self::He
                | Self::Heat
                | Self::Aphe
                | Self::Rocket
                | Self::GuidedRocket
                | Self::GuidedArtillery
        )
    }
}

/// Terminal guidance law for precision artillery shells and guided rockets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuidanceMode {
    #[default]
    None,
    GpsTerminalPn,
    LaserDesignatorPn,
}

/// Selectable modular propellant charge overriding artillery muzzle velocity and recoil.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PropellantChargeDef {
    pub id: String,
    pub label: String,
    pub muzzle_velocity_mps: f32,
    #[serde(default = "default_one")]
    pub recoil_scale: f32,
}

/// Solid-rocket motor boost profile for MLRS projectiles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RocketMotorDef {
    pub exit_velocity_mps: f32,
    pub burn_time_s: f32,
    pub thrust_accel_mps2: f32,
    #[serde(default = "default_one")]
    pub plume_scale: f32,
}

/// Midcourse and terminal proportional-navigation parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GuidanceDef {
    pub mode: GuidanceMode,
    pub nav_constant: f32,
    pub max_lat_accel_mps2: f32,
    pub midcourse_lat_accel_mps2: f32,
    pub terminal_dive_angle_deg: f32,
    pub terminal_gate_height_m: f32,
    #[serde(default)]
    pub laser_capture_radius_m: f32,
}

/// Ballistic definition for a cannon round, artillery shell, rocket, or machine-gun cartridge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShellDef {
    pub id: String,
    pub display_name: String,
    pub kind: ShellKind,
    pub caliber_mm: f32,
    pub mass_kg: f32,
    pub muzzle_velocity_mps: f32,
    pub pen_0deg_mm: f32,
    pub pen_60deg_mm: f32,
    pub normalization_deg: f32,
    pub ricochet_start_deg: f32,
    pub ricochet_guaranteed_deg: f32,
    #[serde(default)]
    pub explosive_mass_kg: f32,
    #[serde(default)]
    pub blast_radius_m: f32,
    pub spall_cone_deg: f32,
    pub spall_rays: u16,
    pub drag_coeff: f32,
    #[serde(default = "default_max_flight_time_s")]
    pub max_flight_time_s: f32,
    #[serde(default)]
    pub projectile_model_id: Option<String>,
    #[serde(default = "default_one")]
    pub projectile_render_scale: f32,
    #[serde(default)]
    pub propellant_charges: Vec<PropellantChargeDef>,
    #[serde(default)]
    pub rocket_motor: Option<RocketMotorDef>,
    #[serde(default)]
    pub guidance: Option<GuidanceDef>,
    #[serde(default)]
    pub smoke_cloud_radius_m: f32,
    #[serde(default)]
    pub smoke_cloud_duration_s: f32,
    #[serde(default)]
    pub smoke_blocks_thermal: bool,
}

fn default_one() -> f32 {
    1.0
}

fn default_max_flight_time_s() -> f32 {
    6.0
}

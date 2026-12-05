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
}

/// Ballistic definition for a cannon round or machine-gun cartridge.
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
}

use glam::{EulerRot, Quat};
use serde::{Deserialize, Serialize};

/// Physical armor material controlling kinetic/chemical multipliers and ERA behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArmorMaterial {
    Rha,
    Composite,
    Era,
    Spaced,
    Structural,
}

/// Oriented bounding box representing an armor layer attached to a model bone.
///
/// Coordinates (`center`, `half_extents`) are in `.geo.json` rest-pose units (`16 u = 1 m`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArmorPlateDef {
    pub id: String,
    pub parent_bone: String,
    pub center: [f32; 3],
    pub half_extents: [f32; 3],
    #[serde(default)]
    pub rotation_deg: [f32; 3],
    pub thickness_mm: f32,
    pub material: ArmorMaterial,
    #[serde(default = "default_one")]
    pub ke_mult: f32,
    #[serde(default = "default_one")]
    pub ce_mult: f32,
    #[serde(default)]
    pub era_charges: u8,
    #[serde(default)]
    pub blast_door: bool,
}

impl ArmorPlateDef {
    /// Local OBB rotation relative to `parent_bone` in right-handed ZYX Euler order.
    pub fn local_rotation_quat(&self) -> Quat {
        euler_zyx_deg(self.rotation_deg)
    }
}

/// Internal vehicle module or crew position inside the hull/turret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleKind {
    AmmoRack,
    Breech,
    CannonBarrel,
    Optics,
    Engine,
    Transmission,
    FuelTank,
    TurretRing,
    TurretDrive,
    Driver,
    Gunner,
    Loader,
    Commander,
    WheelTire,
    RocketPod,
    StabilizerJack,
    FireControlComputer,
}

impl ModuleKind {
    /// Returns `true` for internal crew hitboxes.
    pub fn is_crew(self) -> bool {
        matches!(
            self,
            Self::Driver | Self::Gunner | Self::Loader | Self::Commander
        )
    }
}

/// Oriented bounding box for an internal module or crew member.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModuleBoxDef {
    pub id: String,
    pub kind: ModuleKind,
    pub parent_bone: String,
    pub center: [f32; 3],
    pub half_extents: [f32; 3],
    #[serde(default)]
    pub rotation_deg: [f32; 3],
    pub hp: f32,
    #[serde(default)]
    pub blowout_panel: bool,
    #[serde(default)]
    pub blast_door_id: Option<String>,
    #[serde(default)]
    pub ammo_capacity: u16,
    #[serde(default)]
    pub is_ready_rack: bool,
}

impl ModuleBoxDef {
    /// Local OBB rotation relative to `parent_bone` in right-handed ZYX Euler order.
    pub fn local_rotation_quat(&self) -> Quat {
        euler_zyx_deg(self.rotation_deg)
    }
}

fn default_one() -> f32 {
    1.0
}

fn euler_zyx_deg(deg: [f32; 3]) -> Quat {
    Quat::from_euler(
        EulerRot::ZYX,
        deg[2].to_radians(),
        deg[1].to_radians(),
        deg[0].to_radians(),
    )
}

use std::collections::HashMap;
use std::path::Path;

use bevy::prelude::*;
use sector0_weapons::{AttachmentDef, WeaponCatalog, WeaponClass, WeaponDef};
use serde::Deserialize;

#[derive(Clone, Debug, Default, Deserialize)]
pub struct WeaponAnchorsSpec {
    #[serde(default)]
    pub muzzle_point: [f32; 3],
    #[serde(default)]
    pub eject_port: [f32; 3],
    #[serde(default)]
    pub hand_right_ik: [f32; 3],
    #[serde(default)]
    pub hand_left_ik: [f32; 3],
    #[serde(default)]
    pub slot_optic: [f32; 3],
    #[serde(default)]
    pub slot_muzzle: [f32; 3],
    #[serde(default)]
    pub slot_underbarrel: [f32; 3],
    #[serde(default)]
    pub slot_tactical_side: [f32; 3],
    #[serde(default)]
    pub slot_mag: [f32; 3],
    #[serde(default)]
    pub slot_mag_extra: [f32; 3],
}

#[derive(Clone, Debug, Deserialize)]
pub struct WeaponRenderSpec {
    pub id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default = "default_upm")]
    pub units_per_meter: f32,
    #[serde(default = "default_one")]
    pub render_scale: f32,
    #[serde(default = "default_len")]
    pub length_m: f32,
    #[serde(default = "default_barrel")]
    pub base_barrel_len_m: f32,
    #[serde(default)]
    pub ads_iron_eye_offset_u: [f32; 3],
    #[serde(default = "default_relief")]
    pub ads_iron_eye_relief_m: f32,
    #[serde(default)]
    pub anchors: WeaponAnchorsSpec,
}

fn default_upm() -> f32 {
    32.0
}
fn default_one() -> f32 {
    1.0
}
fn default_len() -> f32 {
    0.85
}
fn default_barrel() -> f32 {
    0.65
}
fn default_relief() -> f32 {
    0.24
}

#[derive(Resource, Clone, Debug, Default)]
pub struct ClientWeaponCatalog {
    pub catalog: Option<WeaponCatalog>,
    pub render_specs: HashMap<String, WeaponRenderSpec>,
}

impl ClientWeaponCatalog {
    pub fn load_from_assets(assets_root: &Path) -> Self {
        let weapons_dir = assets_root.join("weapons");
        let catalog_path = weapons_dir.join("weapons_catalog.json");
        let catalog = std::fs::read_to_string(&catalog_path)
            .ok()
            .and_then(|raw| WeaponCatalog::load_from_json(&raw).ok());
        if catalog.is_none() {
            tracing::warn!(path = %catalog_path.display(), "failed to load weapons_catalog.json");
        }

        let mut render_specs = HashMap::new();
        if let Ok(entries) = std::fs::read_dir(&weapons_dir) {
            for entry in entries.flatten() {
                let dir = entry.path();
                if !dir.is_dir() {
                    continue;
                }
                let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let spec_path = dir.join(format!("{name}.sector0.json"));
                if !spec_path.is_file() {
                    continue;
                }
                if let Ok(raw) = std::fs::read_to_string(&spec_path)
                    && let Ok(spec) = serde_json::from_str::<WeaponRenderSpec>(&raw)
                {
                    render_specs.insert(spec.id.clone(), spec);
                }
            }
        }
        tracing::info!(
            weapons = catalog.as_ref().map(|c| c.weapons.len()).unwrap_or(0),
            render_specs = render_specs.len(),
            "loaded ClientWeaponCatalog"
        );
        Self {
            catalog,
            render_specs,
        }
    }

    pub fn weapon_def(&self, id: &str) -> Option<&WeaponDef> {
        self.catalog.as_ref()?.weapon(id)
    }

    pub fn attachment_def(&self, id: &str) -> Option<&AttachmentDef> {
        if id.is_empty() {
            return None;
        }
        self.catalog.as_ref()?.attachment(id)
    }

    pub fn render_spec(&self, id: &str) -> Option<&WeaponRenderSpec> {
        self.render_specs.get(id)
    }

    pub fn is_pistol(&self, id: &str) -> bool {
        self.weapon_def(id)
            .is_some_and(|w| w.weapon_class == WeaponClass::Pistol)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vehicle::catalog::default_assets_root;

    #[test]
    fn loads_real_weapon_catalog_and_ak12_anchors() {
        let cat = ClientWeaponCatalog::load_from_assets(&default_assets_root());
        let ak = cat.weapon_def("ak12_2023").expect("ak12_2023 def");
        assert!(ak.rpm > 600.0);
        let rs = cat.render_spec("ak12_2023").expect("ak12_2023 render spec");
        assert_eq!(rs.units_per_meter, 32.0);
        assert!(rs.anchors.muzzle_point[2] < -15.0);
        let acog = cat.attachment_def("optic_acog_ta31").expect("acog");
        assert!(acog.magnification >= 3.5);
    }
}

use std::collections::{HashMap, HashSet};
use std::path::Path;

use bevy::prelude::*;
use sector0_data::geo::parse_geo_json;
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
    /// Optional art direction for the unzoomed first-person pose only.
    #[serde(default)]
    pub view_offset_m: [f32; 3],
    #[serde(default)]
    pub view_rotation_deg: [f32; 3],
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
    /// Full-body inspect clips with animated contact points own their motion.
    pub authored_inspections: HashMap<String, f32>,
    /// Weapons whose `.animation.json` provides an authored `draw` clip.
    pub authored_draws: HashSet<String>,
    pub reload_cues: HashMap<String, [Vec<(f32, String)>; 2]>,
    pub bolt_cycle_clips: HashMap<String, (f32, Vec<(f32, String)>)>,
    pub catalog: Option<WeaponCatalog>,
    pub render_specs: HashMap<String, WeaponRenderSpec>,
    /// Parsed `sight_iron_aim` bone pivot `[x, y, z]` in model units per weapon.
    pub iron_eye_anchors: HashMap<String, [f32; 3]>,
    /// Parsed `eye_anchor` bone pivot `[x, y, z]` in model units (32 u = 1 m) per optic attachment.
    pub optic_eye_anchors: HashMap<String, [f32; 3]>,
    /// Render-only offsets exported with attachment meshes, in model units.
    visual_tips: HashMap<String, [f32; 3]>,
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
        let mut iron_eye_anchors = HashMap::new();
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
                    let geo_path = dir.join(format!("{name}.geo.json"));
                    if let Ok(geo_raw) = std::fs::read_to_string(&geo_path)
                        && let Ok(model) = parse_geo_json(&geo_raw)
                        && let Some(bone) = model
                            .bones
                            .iter()
                            .find(|b| b.name == "sight_iron_aim" && b.pivot.iter().all(|v| v.is_finite()))
                    {
                        iron_eye_anchors.insert(spec.id.clone(), bone.pivot);
                    }
                    render_specs.insert(spec.id.clone(), spec);
                }
            }
        }
        let mut optic_eye_anchors = HashMap::new();
        let mut visual_tips = HashMap::new();
        let attach_dir = weapons_dir.join("attachments");
        if let Ok(entries) = std::fs::read_dir(&attach_dir) {
            for entry in entries.flatten() {
                let dir = entry.path();
                if !dir.is_dir() {
                    continue;
                }
                let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let geo_path = dir.join(format!("{name}.geo.json"));
                if !geo_path.is_file() {
                    continue;
                }
                if let Ok(raw) = std::fs::read_to_string(&geo_path)
                    && let Ok(model) = parse_geo_json(&raw)
                {
                    let mut fallback_eye = None;
                    for bone in &model.bones {
                        if !bone.pivot.iter().all(|v| v.is_finite()) {
                            continue;
                        }
                        match bone.name.as_str() {
                            "eye_anchor" => {
                                optic_eye_anchors.insert(name.to_owned(), bone.pivot);
                            }
                            "lens_rear" | "reticle_plane" => {
                                fallback_eye.get_or_insert(bone.pivot);
                            }
                            "muzzle_tip" => {
                                visual_tips.insert(name.to_owned(), bone.pivot);
                            }
                            _ => {}
                        }
                    }
                    if !optic_eye_anchors.contains_key(name)
                        && let Some(pivot) = fallback_eye
                    {
                        optic_eye_anchors.insert(name.to_owned(), pivot);
                    }
                }
            }
        }
        tracing::info!(
            weapons = catalog.as_ref().map(|c| c.weapons.len()).unwrap_or(0),
            render_specs = render_specs.len(),
            optic_eye_anchors = optic_eye_anchors.len(),
            "loaded ClientWeaponCatalog"
        );
        let mut authored_inspections = HashMap::new();
        let mut authored_draws = HashSet::new();
        let mut bolt_cycle_clips = HashMap::new();
        let reload_cues = render_specs
            .keys()
            .map(|id| {
                let mut animations = super::anim::load_weapon_animation_set(assets_root, id);
                if animations.clips.get("draw").is_some_and(|c| c.length_s > 0.05) {
                    authored_draws.insert(id.clone());
                }
                if let Some(bc) = animations.clips.remove("bolt_cycle")
                    && bc.length_s.is_finite()
                    && bc.length_s > 0.1
                {
                    bolt_cycle_clips.insert(id.clone(), (bc.length_s, bc.cues));
                }
                if let Some(clip) = animations.clips.get("inspect")
                    && clip.length_s.is_finite()
                    && clip.length_s > 0.
                    && ["hand_left_ik", "hand_right_ik", "weapon_body"]
                        .iter()
                        .all(|name| {
                            clip.bones
                                .get(*name)
                                .is_some_and(|track| !track.position.is_empty())
                        })
                {
                    authored_inspections.insert(id.clone(), clip.length_s);
                }
                (
                    id.clone(),
                    ["reload_tactical", "reload_empty"].map(|name| {
                        animations
                            .clips
                            .remove(name)
                            .map_or_else(Vec::new, |c| c.cues)
                    }),
                )
            })
            .collect();
        Self {
            authored_inspections,
            authored_draws,
            reload_cues,
            bolt_cycle_clips,
            catalog,
            render_specs,
            iron_eye_anchors,
            optic_eye_anchors,
            visual_tips,
        }
    }

    pub fn weapon_def(&self, id: &str) -> Option<&WeaponDef> {
        self.catalog.as_ref()?.weapon(id)
    }

    pub(crate) fn reload_duration(&self, id: &str, empty: bool) -> f32 {
        self.weapon_def(id)
            .map_or(if empty { 2.60 } else { 2.15 }, |def| {
                if empty {
                    def.reload_dry_s
                } else {
                    def.reload_tactical_s
                }
            })
            .max(0.5)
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

    pub fn iron_eye_anchor(&self, id: &str) -> Option<[f32; 3]> {
        self.iron_eye_anchors.get(id).copied()
    }

    pub fn has_authored_draw(&self, id: &str) -> bool {
        self.authored_draws.contains(id)
    }

    pub fn optic_eye_anchor(&self, id: &str) -> Option<[f32; 3]> {
        self.optic_eye_anchors.get(id).copied()
    }

    pub(crate) fn visual_tip(&self, spec: &WeaponRenderSpec, attachment: &str) -> [f32; 3] {
        self.visual_tips
            .get(attachment)
            .map_or(spec.anchors.muzzle_point, |offset| {
                std::array::from_fn(|i| spec.anchors.slot_muzzle[i] + offset[i])
            })
    }

    pub fn is_pistol(&self, id: &str) -> bool {
        self.weapon_def(id)
            .is_some_and(|w| w.weapon_class == WeaponClass::Pistol)
    }

    pub fn is_bolt_action(&self, id: &str) -> bool {
        self.weapon_def(id).is_some_and(|w| w.bolt_action)
    }

    pub fn bolt_cycle_duration(&self, id: &str) -> f32 {
        self.bolt_cycle_clips
            .get(id)
            .map_or(1.28, |(dur, _)| *dur)
            .max(0.2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vehicle::catalog::default_assets_root;

    #[test]
    fn visual_motion_effect_tracks_the_attached_mesh_socket() {
        use glam::Vec3;
        let root = default_assets_root();
        let cat = ClientWeaponCatalog::load_from_assets(&root);
        let spec = cat.render_spec("awm_338").unwrap();
        assert_eq!(cat.visual_tip(spec, ""), spec.anchors.muzzle_point);
        for id in ["muzzle_awm_brake", "muzzle_awm_suppressor"] {
            let raw = std::fs::read_to_string(
                root.join(format!("weapons/attachments/{id}/{id}.geo.json")),
            )
            .unwrap();
            let mesh = crate::geo_mesh::bake_geo_model(
                &parse_geo_json(&raw).unwrap(),
                spec.units_per_meter,
            );
            let local = mesh.bones[mesh.bone_by_name["muzzle_tip"]].pivot_m;
            let tip = Vec3::from_array(cat.visual_tip(spec, id));
            let anchor = Vec3::from_array(spec.anchors.slot_muzzle);
            let offset = (tip - anchor) * Vec3::new(-1., 1., 1.) / spec.units_per_meter;
            assert!(offset.abs_diff_eq(local, 1e-5), "{id}: {offset:?}");
        }
    }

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
        let acog_eye = cat
            .optic_eye_anchor("optic_acog_ta31")
            .expect("acog eye_anchor");
        assert!(acog_eye[1] > 1.0 && acog_eye[2] > 1.0);
        let pm2_eye = cat
            .optic_eye_anchor("optic_pm2_8x")
            .expect("pm2 eye_anchor");
        assert!(
            pm2_eye[2] > 3.5,
            "pm2_8x ocular should sit far rearward: {pm2_eye:?}"
        );
    }
}

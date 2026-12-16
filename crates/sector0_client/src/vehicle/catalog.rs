use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bevy::prelude::*;
use glam::Vec3;
use sector0_data::ammo::ShellDef;
use sector0_data::geo::{GeoModel, parse_geo_json};
use sector0_data::vehicle::{
    OpticDef, ReticleStyle, SeatDef, SeatRole, VehicleSpec, WeaponMountDef, parse_vehicle_spec,
};

#[derive(Resource, Clone, Default, Debug)]
pub struct VehicleSpecCatalog {
    pub specs: HashMap<String, VehicleSpec>,
    pub geos: HashMap<String, GeoModel>,
    pub turret_pivots_m: HashMap<String, Vec3>,
}

impl VehicleSpecCatalog {
    pub fn load_from_assets(assets_root: &Path) -> Self {
        let mut specs = HashMap::new();
        let mut geos = HashMap::new();
        let mut turret_pivots_m = HashMap::new();
        let vehicles_dir = assets_root.join("vehicles");
        if let Ok(entries) = std::fs::read_dir(&vehicles_dir) {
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
                match std::fs::read_to_string(&spec_path)
                    .ok()
                    .and_then(|raw| parse_vehicle_spec(&raw).ok())
                {
                    Some(spec) => {
                        let geo_path = dir.join(format!("{name}.geo.json"));
                        if let Ok(geo_raw) = std::fs::read_to_string(&geo_path)
                            && let Ok(geo) = parse_geo_json(&geo_raw)
                        {
                            if let Some(bone) = geo.find_bone(&spec.turret.yaw_bone) {
                                let upm = if spec.units_per_meter.is_finite() && spec.units_per_meter > 0.0 {
                                    spec.units_per_meter
                                } else {
                                    16.0
                                };
                                turret_pivots_m.insert(
                                    spec.id.clone(),
                                    Vec3::new(
                                        -bone.pivot[0] / upm,
                                        bone.pivot[1] / upm,
                                        bone.pivot[2] / upm,
                                    ),
                                );
                            }
                            geos.insert(spec.id.clone(), geo);
                        }
                        specs.insert(spec.id.clone(), spec);
                    }
                    None => {
                        tracing::warn!(path = %spec_path.display(), "failed to parse vehicle spec");
                    }
                }
            }
        }
        tracing::info!(count = specs.len(), "loaded client VehicleSpecCatalog");
        Self {
            specs,
            geos,
            turret_pivots_m,
        }
    }

    pub fn get(&self, spec_id: &str) -> Option<&VehicleSpec> {
        self.specs.get(spec_id)
    }

    pub fn geo(&self, spec_id: &str) -> Option<&GeoModel> {
        self.geos.get(spec_id)
    }

    pub fn turret_pivot_local_m(&self, spec_id: &str) -> Vec3 {
        if let Some(&piv) = self.turret_pivots_m.get(spec_id) {
            return piv;
        }
        if let Some(spec) = self.specs.get(spec_id)
            && let Some(td) = spec
                .modules
                .iter()
                .find(|m| m.id == "turret_drive" && m.parent_bone == spec.turret.yaw_bone)
        {
            let upm = if spec.units_per_meter.is_finite() && spec.units_per_meter > 0.0 {
                spec.units_per_meter
            } else {
                16.0
            };
            return Vec3::new(-td.center[0] / upm, td.center[1] / upm, td.center[2] / upm);
        }
        Vec3::new(0.0, 1.45, -0.1875)
    }

    pub fn seat_order<'a>(&'a self, spec_id: &str) -> Vec<&'a str> {
        if let Some(spec) = self.specs.get(spec_id)
            && !spec.seats.is_empty()
        {
            return spec.seats.iter().map(|s| s.id.as_str()).collect();
        }
        vec![
            "driver_main",
            "rcws_mg",
            "gunner_override",
            "commander_sight",
        ]
    }
}

pub fn find_seat<'a>(spec: &'a VehicleSpec, seat_id: &str) -> Option<&'a SeatDef> {
    spec.seats.iter().find(|s| s.id == seat_id)
}

pub fn find_optic_for_seat<'a>(
    spec: &'a VehicleSpec,
    seat_id: &str,
    hunter_killer_active: bool,
) -> Option<&'a OpticDef> {
    if hunter_killer_active
        && let Some(cmd_optic) = spec.optics.iter().find(|o| {
            o.id.contains("commander")
                || o.id.contains("citv")
                || o.parent_bone == "commander_sight"
        })
    {
        return Some(cmd_optic);
    }
    if let Some(seat) = find_seat(spec, seat_id)
        && let Some(optic_id) = seat.optic_id.as_deref()
        && let Some(optic) = spec.optics.iter().find(|o| o.id == optic_id)
    {
        return Some(optic);
    }
    spec.optics.first()
}

/// Returns `true` for independent panoramic / MLRS fire-control optics whose camera
/// aims freely without being coupled to lagging gun/launcher boresight.
#[must_use]
pub fn is_independent_panoramic_optic(optic: &OpticDef) -> bool {
    optic.reticle_style == ReticleStyle::MlrsQuadrant
        || optic.id.contains("panoramic")
        || optic.id.contains("fire_control")
}

pub fn has_hunter_killer(spec: &VehicleSpec) -> bool {
    spec.optics.iter().any(|o| {
        (o.id.contains("commander") || o.id.contains("citv") || o.parent_bone == "commander_sight")
            && (o.has_flir || o.has_lrf)
    })
}

pub fn has_ir_spotlight(spec: &VehicleSpec) -> bool {
    spec.optics.iter().any(|o| o.has_ir_spotlight)
}

pub fn primary_weapon(spec: &VehicleSpec) -> Option<&WeaponMountDef> {
    spec.weapons.iter().find(|w| w.role.is_primary())
}

pub fn active_shell_for_slot(spec: &VehicleSpec, slot: u8) -> Option<&ShellDef> {
    let w = primary_weapon(spec)?;
    let ammo_id = w
        .ammo_ids
        .get(usize::from(slot))
        .or_else(|| w.ammo_ids.first())?;
    spec.find_shell(ammo_id)
}

pub fn main_ammo_slot_count(spec: &VehicleSpec) -> usize {
    primary_weapon(spec)
        .map(|w| w.ammo_ids.len().clamp(1, 4))
        .unwrap_or(1)
}

pub fn seat_role_label(spec: Option<&VehicleSpec>, seat_id: &str) -> &'static str {
    if let Some(seat) = spec.and_then(|s| find_seat(s, seat_id)) {
        match seat.role {
            SeatRole::DriverMain => "DRIVER/GUNNER",
            SeatRole::RcwsMg => "RCWS MG",
            SeatRole::GunnerOverride => "GUNNER",
            SeatRole::CommanderSight => "COMMANDER",
        }
    } else if seat_id.contains("rcws") {
        "RCWS MG"
    } else if seat_id.contains("commander") {
        "COMMANDER"
    } else if seat_id.contains("gunner") {
        "GUNNER"
    } else {
        "DRIVER/GUNNER"
    }
}

pub fn default_assets_root() -> PathBuf {
    for cand in [
        PathBuf::from("assets"),
        PathBuf::from("../../assets"),
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"),
    ] {
        if cand.join("vehicles").is_dir() {
            return cand;
        }
    }
    PathBuf::from("assets")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_real_vehicle_specs_from_assets() {
        let root = default_assets_root();
        let cat = VehicleSpecCatalog::load_from_assets(&root);
        let abrams = cat.get("m1a2_sepv3_abrams").expect("abrams spec");
        assert!(!abrams.seats.is_empty());
        assert!(!abrams.optics.is_empty());
        assert!(primary_weapon(abrams).is_some());
        assert!(active_shell_for_slot(abrams, 0).is_some());
        assert!(!is_independent_panoramic_optic(&abrams.optics[0]));

        let grad = cat.get("bm21_grad").expect("grad spec");
        assert!(is_independent_panoramic_optic(&grad.optics[0]));
        let himars = cat.get("m142_himars").expect("himars spec");
        assert!(is_independent_panoramic_optic(&himars.optics[0]));
    }
}

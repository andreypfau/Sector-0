use std::collections::HashSet;

use thiserror::Error;

use crate::ammo::{GuidanceMode, ShellKind};
use crate::armor::ModuleKind;
use crate::geo::GeoModel;
use crate::uav::{
    FragmentProfileDef, LauncherSpec, OrdnanceKind, OrdnanceSpec, PivotEntry, QuadFlightDef,
    UavClass, UavOpticsDef, UavSpec, UavWarheadDef,
};
use crate::vehicle::{
    CabRadioDef, ChassisKind, DeploySpec, IndirectFireSpec, TrackSideDef, VehicleSpec,
    WheeledChassisDef,
};

/// Structural, numerical, or cross-reference error found while validating a [`VehicleSpec`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ValidationError {
    #[error("{context}: referenced bone `{bone}` does not exist in geo model")]
    MissingBone { context: String, bone: String },
    #[error("{context}: expected finite value > 0, got {value}")]
    NonPositiveValue { context: String, value: String },
    #[error("{context}: expected finite value >= 0, got {value}")]
    NegativeOrNonFinite { context: String, value: String },
    #[error("{context}: vector contains non-finite component or zero length")]
    InvalidDirection { context: String },
    #[error("{context}: non-finite float value")]
    NonFinite { context: String },
    #[error("duplicate {kind} id `{id}`")]
    DuplicateId { kind: &'static str, id: String },
    #[error("{context}: broken reference `{target}` ({reason})")]
    BrokenReference {
        context: String,
        target: String,
        reason: String,
    },
    #[error("{context}: {reason}")]
    InvalidConstraint { context: String, reason: String },
}

fn check_bone(geo: &GeoModel, bone: &str, context: &str, errs: &mut Vec<ValidationError>) {
    if bone.is_empty() || geo.find_bone(bone).is_none() {
        errs.push(ValidationError::MissingBone {
            context: context.to_owned(),
            bone: bone.to_owned(),
        });
    }
}

fn check_finite_slice(vals: &[f32], context: &str, errs: &mut Vec<ValidationError>) {
    if !vals.iter().all(|v| v.is_finite()) {
        errs.push(ValidationError::NonFinite {
            context: context.to_owned(),
        });
    }
}

fn check_pos(val: f32, context: &str, errs: &mut Vec<ValidationError>) {
    if !(val.is_finite() && val > 0.0) {
        errs.push(ValidationError::NonPositiveValue {
            context: context.to_owned(),
            value: val.to_string(),
        });
    }
}

fn check_non_neg(val: f32, context: &str, errs: &mut Vec<ValidationError>) {
    if !(val.is_finite() && val >= 0.0) {
        errs.push(ValidationError::NegativeOrNonFinite {
            context: context.to_owned(),
            value: val.to_string(),
        });
    }
}

fn check_pos3(vals: [f32; 3], context: &str, errs: &mut Vec<ValidationError>) {
    for (idx, val) in vals.into_iter().enumerate() {
        check_pos(val, &format!("{context}[{idx}]"), errs);
    }
}

fn check_dir(dir: [f32; 3], context: &str, errs: &mut Vec<ValidationError>) {
    let len_sq = dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2];
    if !dir.iter().all(|v| v.is_finite()) || len_sq <= 1e-8 {
        errs.push(ValidationError::InvalidDirection {
            context: context.to_owned(),
        });
    }
}

fn check_unique_ids<'a>(
    kind: &'static str,
    ids: impl Iterator<Item = &'a str>,
    errs: &mut Vec<ValidationError>,
) -> HashSet<&'a str> {
    let mut seen = HashSet::new();
    for id in ids {
        if id.is_empty() || !seen.insert(id) {
            errs.push(ValidationError::DuplicateId {
                kind,
                id: id.to_owned(),
            });
        }
    }
    seen
}

fn validate_track_side(
    side: &TrackSideDef,
    label: &str,
    geo: &GeoModel,
    errs: &mut Vec<ValidationError>,
) {
    check_bone(geo, &side.root_bone, &format!("{label}.root_bone"), errs);
    check_bone(
        geo,
        &side.belt_bone_to_hide,
        &format!("{label}.belt_bone_to_hide"),
        errs,
    );
    check_bone(geo, &side.idler_bone, &format!("{label}.idler_bone"), errs);
    check_bone(
        geo,
        &side.sprocket_bone,
        &format!("{label}.sprocket_bone"),
        errs,
    );

    check_finite_slice(&side.idler_center, &format!("{label}.idler_center"), errs);
    check_finite_slice(
        &side.sprocket_center,
        &format!("{label}.sprocket_center"),
        errs,
    );
    check_pos(side.idler_radius, &format!("{label}.idler_radius"), errs);
    check_pos(
        side.sprocket_radius,
        &format!("{label}.sprocket_radius"),
        errs,
    );
    check_pos(
        side.roadwheel_radius,
        &format!("{label}.roadwheel_radius"),
        errs,
    );
    check_pos(
        side.suspension_travel_up,
        &format!("{label}.suspension_travel_up"),
        errs,
    );
    check_pos(
        side.suspension_travel_down,
        &format!("{label}.suspension_travel_down"),
        errs,
    );
    check_non_neg(side.upper_sag, &format!("{label}.upper_sag"), errs);

    check_pos3(side.link.size, &format!("{label}.link.size"), errs);
    check_finite_slice(
        &side.link.uv_origin,
        &format!("{label}.link.uv_origin"),
        errs,
    );
    check_finite_slice(&side.link.uv_size, &format!("{label}.link.uv_size"), errs);
    check_pos(
        side.link.link_spacing,
        &format!("{label}.link.link_spacing"),
        errs,
    );

    if side.roadwheel_bones.is_empty() {
        errs.push(ValidationError::InvalidConstraint {
            context: label.to_owned(),
            reason: "roadwheel_bones must not be empty".into(),
        });
    }
    if side.roadwheel_bones.len() != side.roadwheel_centers.len() {
        errs.push(ValidationError::InvalidConstraint {
            context: label.to_owned(),
            reason: format!(
                "roadwheel_bones ({}) and roadwheel_centers ({}) length mismatch",
                side.roadwheel_bones.len(),
                side.roadwheel_centers.len()
            ),
        });
    }
    for (idx, bone) in side.roadwheel_bones.iter().enumerate() {
        check_bone(geo, bone, &format!("{label}.roadwheel_bones[{idx}]"), errs);
    }
    for (idx, center) in side.roadwheel_centers.iter().enumerate() {
        check_finite_slice(center, &format!("{label}.roadwheel_centers[{idx}]"), errs);
    }
}

fn validate_wheeled_chassis(
    wheeled: &WheeledChassisDef,
    spec: &VehicleSpec,
    geo: &GeoModel,
    errs: &mut Vec<ValidationError>,
) {
    check_bone(geo, &wheeled.root_bone, "wheeled.root_bone", errs);
    if !(wheeled.max_steer_deg.is_finite()
        && wheeled.max_steer_deg > 0.0
        && wheeled.max_steer_deg <= 60.0)
    {
        errs.push(ValidationError::InvalidConstraint {
            context: "wheeled.max_steer_deg".into(),
            reason: format!(
                "must be finite and in (0, 60], got {}",
                wheeled.max_steer_deg
            ),
        });
    }
    check_pos(
        wheeled.steer_rate_deg_per_sec,
        "wheeled.steer_rate_deg_per_sec",
        errs,
    );
    if wheeled.wheels.len() < 4 {
        errs.push(ValidationError::InvalidConstraint {
            context: "wheeled.wheels".into(),
            reason: format!(
                "wheeled chassis requires at least 4 wheels, got {}",
                wheeled.wheels.len()
            ),
        });
    }
    let min_intact = usize::from(wheeled.min_intact_wheels_to_drive);
    if min_intact < 1 || min_intact > wheeled.wheels.len() {
        errs.push(ValidationError::InvalidConstraint {
            context: "wheeled.min_intact_wheels_to_drive".into(),
            reason: format!("must be in 1..={}, got {min_intact}", wheeled.wheels.len()),
        });
    }
    let _wheel_ids = check_unique_ids("wheel", wheeled.wheels.iter().map(|w| w.id.as_str()), errs);
    for wheel in &wheeled.wheels {
        let ctx = format!("wheel `{}`", wheel.id);
        check_bone(geo, &wheel.bone, &format!("{ctx}.bone"), errs);
        check_finite_slice(&wheel.center, &format!("{ctx}.center"), errs);
        check_pos(wheel.radius_u, &format!("{ctx}.radius_u"), errs);
        check_pos(wheel.width_u, &format!("{ctx}.width_u"), errs);
        check_non_neg(
            wheel.suspension_travel_up,
            &format!("{ctx}.suspension_travel_up"),
            errs,
        );
        check_non_neg(
            wheel.suspension_travel_down,
            &format!("{ctx}.suspension_travel_down"),
            errs,
        );
        match spec.find_module(&wheel.module_id) {
            None => errs.push(ValidationError::BrokenReference {
                context: ctx,
                target: wheel.module_id.clone(),
                reason: "module_id does not match any module".into(),
            }),
            Some(m) if m.kind != ModuleKind::WheelTire => {
                errs.push(ValidationError::BrokenReference {
                    context: ctx,
                    target: wheel.module_id.clone(),
                    reason: "referenced module does not have `kind: wheel_tire`".into(),
                })
            }
            Some(_) => {}
        }
    }
}

fn validate_deploy(deploy: &DeploySpec, geo: &GeoModel, errs: &mut Vec<ValidationError>) {
    check_non_neg(deploy.deploy_time_s, "deploy.deploy_time_s", errs);
    check_non_neg(deploy.undeploy_time_s, "deploy.undeploy_time_s", errs);
    if !(deploy.recoil_reduction_deployed.is_finite()
        && (0.0..=1.0).contains(&deploy.recoil_reduction_deployed))
    {
        errs.push(ValidationError::InvalidConstraint {
            context: "deploy.recoil_reduction_deployed".into(),
            reason: format!(
                "must be finite and in 0.0..=1.0, got {}",
                deploy.recoil_reduction_deployed
            ),
        });
    }
    if !(deploy.undeployed_dispersion_mult.is_finite() && deploy.undeployed_dispersion_mult >= 1.0)
    {
        errs.push(ValidationError::InvalidConstraint {
            context: "deploy.undeployed_dispersion_mult".into(),
            reason: format!(
                "must be finite and >= 1.0, got {}",
                deploy.undeployed_dispersion_mult
            ),
        });
    }
    for (idx, anim) in deploy.animated_bones.iter().enumerate() {
        let ctx = format!("deploy.animated_bones[{idx}]");
        check_bone(geo, &anim.bone, &format!("{ctx}.bone"), errs);
        check_finite_slice(
            &anim.deployed_rotation_deg,
            &format!("{ctx}.deployed_rotation_deg"),
            errs,
        );
        check_finite_slice(
            &anim.deployed_offset_u,
            &format!("{ctx}.deployed_offset_u"),
            errs,
        );
        if !(anim.phase_start.is_finite()
            && anim.phase_end.is_finite()
            && anim.phase_start >= 0.0
            && anim.phase_start < anim.phase_end
            && anim.phase_end <= 1.0)
        {
            errs.push(ValidationError::InvalidConstraint {
                context: format!("{ctx}.phase"),
                reason: "must satisfy 0.0 <= phase_start < phase_end <= 1.0".into(),
            });
        }
    }
}

fn validate_cab_radio(radio: &CabRadioDef, geo: &GeoModel, errs: &mut Vec<ValidationError>) {
    check_bone(geo, &radio.parent_bone, "cab_radio.parent_bone", errs);
    check_bone(geo, &radio.panel_bone, "cab_radio.panel_bone", errs);
    check_finite_slice(&radio.center_u, "cab_radio.center_u", errs);
    check_pos3(radio.half_extents_u, "cab_radio.half_extents_u", errs);
    check_dir(radio.facing_dir, "cab_radio.facing_dir", errs);
}

fn validate_indirect_fire(ind: &IndirectFireSpec, geo: &GeoModel, errs: &mut Vec<ValidationError>) {
    check_non_neg(
        ind.base_dispersion_mrad[0],
        "indirect_fire.base_dispersion_mrad[0]",
        errs,
    );
    check_non_neg(
        ind.base_dispersion_mrad[1],
        "indirect_fire.base_dispersion_mrad[1]",
        errs,
    );
    check_non_neg(
        ind.aim_settle_time_s,
        "indirect_fire.aim_settle_time_s",
        errs,
    );
    check_non_neg(
        ind.mrsi_burst_reload_s,
        "indirect_fire.mrsi_burst_reload_s",
        errs,
    );
    check_non_neg(ind.salvo_interval_s, "indirect_fire.salvo_interval_s", errs);

    if let Some(ref cab) = ind.cab_exclusion_zone {
        if !(cab.yaw_half_deg.is_finite() && cab.yaw_half_deg > 0.0 && cab.yaw_half_deg <= 180.0) {
            errs.push(ValidationError::InvalidConstraint {
                context: "indirect_fire.cab_exclusion_zone.yaw_half_deg".into(),
                reason: format!("must be finite and in (0, 180], got {}", cab.yaw_half_deg),
            });
        }
        check_finite_slice(
            &[cab.min_pitch_deg],
            "indirect_fire.cab_exclusion_zone.min_pitch_deg",
            errs,
        );
    }

    if let Some(ref bb) = ind.backblast {
        check_bone(
            geo,
            &bb.parent_bone,
            "indirect_fire.backblast.parent_bone",
            errs,
        );
        check_finite_slice(&bb.pos, "indirect_fire.backblast.pos", errs);
        check_dir(bb.dir, "indirect_fire.backblast.dir", errs);
        check_pos(bb.length_m, "indirect_fire.backblast.length_m", errs);
        if !(bb.half_angle_deg.is_finite() && bb.half_angle_deg > 0.0 && bb.half_angle_deg <= 80.0)
        {
            errs.push(ValidationError::InvalidConstraint {
                context: "indirect_fire.backblast.half_angle_deg".into(),
                reason: format!("must be finite and in (0, 80], got {}", bb.half_angle_deg),
            });
        }
        check_non_neg(
            bb.max_infantry_dmg,
            "indirect_fire.backblast.max_infantry_dmg",
            errs,
        );
        check_non_neg(
            bb.block_break_range_m,
            "indirect_fire.backblast.block_break_range_m",
            errs,
        );
    }

    if let Some(ref pr) = ind.pod_reload {
        check_pos(
            pr.pod_reload_s,
            "indirect_fire.pod_reload.pod_reload_s",
            errs,
        );
        check_pos(
            pr.supply_radius_m,
            "indirect_fire.pod_reload.supply_radius_m",
            errs,
        );
        if let Some(ref bone) = pr.crane_bone {
            check_bone(geo, bone, "indirect_fire.pod_reload.crane_bone", errs);
        }
        if let Some(ref bone) = pr.pod_bone {
            check_bone(geo, bone, "indirect_fire.pod_reload.pod_bone", errs);
        }
    }
}

/// Validates every bone reference, numeric invariant, and internal cross-reference of `spec`
/// against `geo`. Collects all validation errors instead of failing on the first one.
pub fn validate_vehicle_against_geo(
    spec: &VehicleSpec,
    geo: &GeoModel,
) -> Result<(), Vec<ValidationError>> {
    let mut errs = Vec::new();

    if spec.id.trim().is_empty() {
        errs.push(ValidationError::InvalidConstraint {
            context: "vehicle.id".into(),
            reason: "must not be empty".into(),
        });
    }
    check_pos(spec.units_per_meter, "vehicle.units_per_meter", &mut errs);

    // Mobility & hull bounds
    let mob = &spec.mobility;
    check_pos(mob.mass_tons, "mobility.mass_tons", &mut errs);
    check_pos(mob.engine_power_hp, "mobility.engine_power_hp", &mut errs);
    check_pos(
        mob.max_forward_speed_mps,
        "mobility.max_forward_speed_mps",
        &mut errs,
    );
    check_pos(
        mob.max_reverse_speed_mps,
        "mobility.max_reverse_speed_mps",
        &mut errs,
    );
    match spec.chassis_kind {
        ChassisKind::Tracked => check_pos(
            mob.neutral_steer_deg_per_sec,
            "mobility.neutral_steer_deg_per_sec",
            &mut errs,
        ),
        ChassisKind::Wheeled => check_non_neg(
            mob.neutral_steer_deg_per_sec,
            "mobility.neutral_steer_deg_per_sec",
            &mut errs,
        ),
    }
    check_pos(
        mob.suspension_stiffness,
        "mobility.suspension_stiffness",
        &mut errs,
    );
    check_pos(
        mob.suspension_damping,
        "mobility.suspension_damping",
        &mut errs,
    );
    check_pos3(
        mob.hull_half_extents_u,
        "mobility.hull_half_extents_u",
        &mut errs,
    );

    // Turret
    let t = &spec.turret;
    check_bone(geo, &t.yaw_bone, "turret.yaw_bone", &mut errs);
    check_bone(geo, &t.pitch_bone, "turret.pitch_bone", &mut errs);
    if let Some(ref b) = t.rcws_yaw_bone {
        check_bone(geo, b, "turret.rcws_yaw_bone", &mut errs);
    }
    if let Some(ref b) = t.rcws_pitch_bone {
        check_bone(geo, b, "turret.rcws_pitch_bone", &mut errs);
    }
    check_pos(
        t.max_traverse_deg_per_sec,
        "turret.max_traverse_deg_per_sec",
        &mut errs,
    );
    check_pos(
        t.max_elevation_deg_per_sec,
        "turret.max_elevation_deg_per_sec",
        &mut errs,
    );
    check_finite_slice(
        &[
            t.min_pitch_deg,
            t.max_pitch_deg,
            t.engine_deck_min_pitch_deg,
            t.engine_deck_arc_half_deg,
            t.rcws_traverse_deg_per_sec,
            t.rcws_min_pitch_deg,
            t.rcws_max_pitch_deg,
        ],
        "turret.angles",
        &mut errs,
    );
    check_non_neg(
        t.engine_deck_arc_half_deg,
        "turret.engine_deck_arc_half_deg",
        &mut errs,
    );
    if t.min_pitch_deg >= t.max_pitch_deg {
        errs.push(ValidationError::InvalidConstraint {
            context: "turret.pitch_limits".into(),
            reason: "min_pitch_deg must be < max_pitch_deg".into(),
        });
    }
    if let Some(min_yaw) = t.min_yaw_deg {
        check_finite_slice(&[min_yaw], "turret.min_yaw_deg", &mut errs);
    }
    if let Some(max_yaw) = t.max_yaw_deg {
        check_finite_slice(&[max_yaw], "turret.max_yaw_deg", &mut errs);
    }
    if let (Some(min_yaw), Some(max_yaw)) = (t.min_yaw_deg, t.max_yaw_deg)
        && min_yaw.is_finite()
        && max_yaw.is_finite()
        && min_yaw >= max_yaw
    {
        errs.push(ValidationError::InvalidConstraint {
            context: "turret.yaw_limits".into(),
            reason: "min_yaw_deg must be < max_yaw_deg".into(),
        });
    }
    let has_rcws = t.rcws_yaw_bone.is_some() || t.rcws_pitch_bone.is_some();
    if has_rcws {
        check_pos(
            t.rcws_traverse_deg_per_sec,
            "turret.rcws_traverse_deg_per_sec",
            &mut errs,
        );
        if t.rcws_min_pitch_deg >= t.rcws_max_pitch_deg {
            errs.push(ValidationError::InvalidConstraint {
                context: "turret.rcws_pitch_limits".into(),
                reason: "rcws_min_pitch_deg must be < rcws_max_pitch_deg".into(),
            });
        }
    }

    // Running gear (tracked vs wheeled)
    match spec.chassis_kind {
        ChassisKind::Tracked => {
            match spec.tracks_left {
                Some(ref side) => validate_track_side(side, "tracks_left", geo, &mut errs),
                None => errs.push(ValidationError::InvalidConstraint {
                    context: "tracks_left".into(),
                    reason: "tracked chassis requires tracks_left".into(),
                }),
            }
            match spec.tracks_right {
                Some(ref side) => validate_track_side(side, "tracks_right", geo, &mut errs),
                None => errs.push(ValidationError::InvalidConstraint {
                    context: "tracks_right".into(),
                    reason: "tracked chassis requires tracks_right".into(),
                }),
            }
            if spec.wheeled.is_some() {
                errs.push(ValidationError::InvalidConstraint {
                    context: "wheeled".into(),
                    reason: "tracked chassis must not define wheeled configuration".into(),
                });
            }
        }
        ChassisKind::Wheeled => {
            match spec.wheeled {
                Some(ref wheeled) => validate_wheeled_chassis(wheeled, spec, geo, &mut errs),
                None => errs.push(ValidationError::InvalidConstraint {
                    context: "wheeled".into(),
                    reason: "wheeled chassis requires wheeled configuration".into(),
                }),
            }
            if spec.tracks_left.is_some() || spec.tracks_right.is_some() {
                errs.push(ValidationError::InvalidConstraint {
                    context: "tracks".into(),
                    reason: "wheeled chassis must not define tracks_left or tracks_right".into(),
                });
            }
        }
    }

    // Deploy & indirect fire
    if let Some(ref deploy) = spec.deploy {
        validate_deploy(deploy, geo, &mut errs);
    }
    if let Some(ref ind) = spec.indirect_fire {
        validate_indirect_fire(ind, geo, &mut errs);
    }
    if let Some(ref cab_radio) = spec.cab_radio {
        validate_cab_radio(cab_radio, geo, &mut errs);
    }

    // Unique ID checks
    let _plate_ids = check_unique_ids(
        "armor_plate",
        spec.armor_plates.iter().map(|p| p.id.as_str()),
        &mut errs,
    );
    let _module_ids = check_unique_ids(
        "module",
        spec.modules.iter().map(|m| m.id.as_str()),
        &mut errs,
    );
    let _seat_ids = check_unique_ids("seat", spec.seats.iter().map(|s| s.id.as_str()), &mut errs);
    let optic_ids = check_unique_ids(
        "optic",
        spec.optics.iter().map(|o| o.id.as_str()),
        &mut errs,
    );
    let _light_ids = check_unique_ids(
        "headlight",
        spec.headlights.iter().map(|h| h.id.as_str()),
        &mut errs,
    );
    let _weapon_ids = check_unique_ids(
        "weapon",
        spec.weapons.iter().map(|w| w.id.as_str()),
        &mut errs,
    );
    let shell_ids = check_unique_ids(
        "shell",
        spec.shells.iter().map(|s| s.id.as_str()),
        &mut errs,
    );
    let _smoke_ids = check_unique_ids(
        "smoke_launcher",
        spec.smoke_launchers.iter().map(|s| s.id.as_str()),
        &mut errs,
    );
    let _exhaust_ids = check_unique_ids(
        "exhaust",
        spec.exhausts.iter().map(|e| e.id.as_str()),
        &mut errs,
    );

    // Armor plates
    for plate in &spec.armor_plates {
        let ctx = format!("armor_plate `{}`", plate.id);
        check_bone(geo, &plate.parent_bone, &ctx, &mut errs);
        check_finite_slice(&plate.center, &format!("{ctx}.center"), &mut errs);
        check_pos3(
            plate.half_extents,
            &format!("{ctx}.half_extents"),
            &mut errs,
        );
        check_finite_slice(
            &plate.rotation_deg,
            &format!("{ctx}.rotation_deg"),
            &mut errs,
        );
        check_pos(
            plate.thickness_mm,
            &format!("{ctx}.thickness_mm"),
            &mut errs,
        );
        check_pos(plate.ke_mult, &format!("{ctx}.ke_mult"), &mut errs);
        check_pos(plate.ce_mult, &format!("{ctx}.ce_mult"), &mut errs);
    }

    // Internal modules & crew boxes
    for module in &spec.modules {
        let ctx = format!("module `{}`", module.id);
        check_bone(geo, &module.parent_bone, &ctx, &mut errs);
        check_finite_slice(&module.center, &format!("{ctx}.center"), &mut errs);
        check_pos3(
            module.half_extents,
            &format!("{ctx}.half_extents"),
            &mut errs,
        );
        check_finite_slice(
            &module.rotation_deg,
            &format!("{ctx}.rotation_deg"),
            &mut errs,
        );
        check_pos(module.hp, &format!("{ctx}.hp"), &mut errs);

        if let Some(ref door_id) = module.blast_door_id {
            match spec.find_plate(door_id) {
                None => errs.push(ValidationError::BrokenReference {
                    context: ctx,
                    target: door_id.clone(),
                    reason: "blast_door_id does not match any armor_plate".into(),
                }),
                Some(plate) if !plate.blast_door => errs.push(ValidationError::BrokenReference {
                    context: ctx,
                    target: door_id.clone(),
                    reason: "referenced armor_plate does not have `blast_door: true`".into(),
                }),
                Some(_) => {}
            }
        }
    }

    // Optics
    for optic in &spec.optics {
        let ctx = format!("optic `{}`", optic.id);
        check_bone(geo, &optic.parent_bone, &ctx, &mut errs);
        check_finite_slice(&optic.pos, &format!("{ctx}.pos"), &mut errs);
        if optic.zoom_levels.is_empty() {
            errs.push(ValidationError::InvalidConstraint {
                context: ctx.clone(),
                reason: "zoom_levels must not be empty".into(),
            });
        }
        for (idx, z) in optic.zoom_levels.iter().enumerate() {
            check_pos(*z, &format!("{ctx}.zoom_levels[{idx}]"), &mut errs);
        }
        if optic.flir_gen > 3 {
            errs.push(ValidationError::InvalidConstraint {
                context: format!("{ctx}.flir_gen"),
                reason: format!("flir_gen must be in 0..=3, got {}", optic.flir_gen),
            });
        }
    }

    // Seats
    for seat in &spec.seats {
        let ctx = format!("seat `{}`", seat.id);
        check_bone(geo, &seat.parent_bone, &ctx, &mut errs);
        check_finite_slice(&seat.eye_pos, &format!("{ctx}.eye_pos"), &mut errs);
        check_finite_slice(&seat.seat_pos, &format!("{ctx}.seat_pos"), &mut errs);
        if let Some(ref optic_id) = seat.optic_id
            && !optic_ids.contains(optic_id.as_str())
        {
            errs.push(ValidationError::BrokenReference {
                context: ctx,
                target: optic_id.clone(),
                reason: "optic_id does not match any optic".into(),
            });
        }
    }

    // Headlights
    for light in &spec.headlights {
        let ctx = format!("headlight `{}`", light.id);
        check_bone(geo, &light.parent_bone, &ctx, &mut errs);
        check_finite_slice(&light.pos, &format!("{ctx}.pos"), &mut errs);
        check_dir(light.dir, &format!("{ctx}.dir"), &mut errs);
        check_pos(light.cone_deg, &format!("{ctx}.cone_deg"), &mut errs);
        check_pos(light.range_m, &format!("{ctx}.range_m"), &mut errs);
    }

    // Shells
    for shell in &spec.shells {
        let ctx = format!("shell `{}`", shell.id);
        check_pos(shell.caliber_mm, &format!("{ctx}.caliber_mm"), &mut errs);
        check_pos(shell.mass_kg, &format!("{ctx}.mass_kg"), &mut errs);
        check_pos(
            shell.muzzle_velocity_mps,
            &format!("{ctx}.muzzle_velocity_mps"),
            &mut errs,
        );
        check_non_neg(shell.pen_0deg_mm, &format!("{ctx}.pen_0deg_mm"), &mut errs);
        check_non_neg(
            shell.pen_60deg_mm,
            &format!("{ctx}.pen_60deg_mm"),
            &mut errs,
        );
        check_non_neg(
            shell.normalization_deg,
            &format!("{ctx}.normalization_deg"),
            &mut errs,
        );
        check_non_neg(
            shell.ricochet_start_deg,
            &format!("{ctx}.ricochet_start_deg"),
            &mut errs,
        );
        check_non_neg(
            shell.ricochet_guaranteed_deg,
            &format!("{ctx}.ricochet_guaranteed_deg"),
            &mut errs,
        );
        check_non_neg(
            shell.explosive_mass_kg,
            &format!("{ctx}.explosive_mass_kg"),
            &mut errs,
        );
        if shell.explosive_mass_kg.is_finite() && shell.explosive_mass_kg > 0.0 {
            check_pos(
                shell.blast_radius_m,
                &format!("{ctx}.blast_radius_m"),
                &mut errs,
            );
        } else {
            check_non_neg(
                shell.blast_radius_m,
                &format!("{ctx}.blast_radius_m"),
                &mut errs,
            );
        }
        check_pos(
            shell.spall_cone_deg,
            &format!("{ctx}.spall_cone_deg"),
            &mut errs,
        );
        check_non_neg(shell.drag_coeff, &format!("{ctx}.drag_coeff"), &mut errs);
        if shell.ricochet_start_deg > shell.ricochet_guaranteed_deg
            || shell.ricochet_guaranteed_deg > 90.0
        {
            errs.push(ValidationError::InvalidConstraint {
                context: format!("{ctx}.ricochet"),
                reason: "must satisfy 0 <= ricochet_start_deg <= ricochet_guaranteed_deg <= 90"
                    .into(),
            });
        }
        check_pos(
            shell.max_flight_time_s,
            &format!("{ctx}.max_flight_time_s"),
            &mut errs,
        );
        check_pos(
            shell.projectile_render_scale,
            &format!("{ctx}.projectile_render_scale"),
            &mut errs,
        );
        if shell.kind == ShellKind::SmokeShell {
            check_pos(
                shell.smoke_cloud_radius_m,
                &format!("{ctx}.smoke_cloud_radius_m"),
                &mut errs,
            );
            check_pos(
                shell.smoke_cloud_duration_s,
                &format!("{ctx}.smoke_cloud_duration_s"),
                &mut errs,
            );
        } else {
            check_non_neg(
                shell.smoke_cloud_radius_m,
                &format!("{ctx}.smoke_cloud_radius_m"),
                &mut errs,
            );
            check_non_neg(
                shell.smoke_cloud_duration_s,
                &format!("{ctx}.smoke_cloud_duration_s"),
                &mut errs,
            );
        }

        let _charge_ids = check_unique_ids(
            "propellant_charge",
            shell.propellant_charges.iter().map(|c| c.id.as_str()),
            &mut errs,
        );
        let mut prev_vel: Option<f32> = None;
        for (idx, charge) in shell.propellant_charges.iter().enumerate() {
            let cctx = format!("{ctx}.propellant_charges[{idx}]");
            check_pos(
                charge.muzzle_velocity_mps,
                &format!("{cctx}.muzzle_velocity_mps"),
                &mut errs,
            );
            check_pos(
                charge.recoil_scale,
                &format!("{cctx}.recoil_scale"),
                &mut errs,
            );
            if let Some(prev) = prev_vel
                && prev.is_finite()
                && charge.muzzle_velocity_mps.is_finite()
                && charge.muzzle_velocity_mps <= prev
            {
                errs.push(ValidationError::InvalidConstraint {
                    context: format!("{cctx}.muzzle_velocity_mps"),
                    reason: format!(
                        "propellant charge velocities must strictly increase ({} <= {prev})",
                        charge.muzzle_velocity_mps
                    ),
                });
            }
            prev_vel = Some(charge.muzzle_velocity_mps);
        }

        if let Some(ref motor) = shell.rocket_motor {
            let mctx = format!("{ctx}.rocket_motor");
            check_pos(
                motor.exit_velocity_mps,
                &format!("{mctx}.exit_velocity_mps"),
                &mut errs,
            );
            check_pos(motor.burn_time_s, &format!("{mctx}.burn_time_s"), &mut errs);
            check_pos(
                motor.thrust_accel_mps2,
                &format!("{mctx}.thrust_accel_mps2"),
                &mut errs,
            );
            check_pos(motor.plume_scale, &format!("{mctx}.plume_scale"), &mut errs);
        }

        if let Some(ref g) = shell.guidance {
            let gctx = format!("{ctx}.guidance");
            check_pos(g.nav_constant, &format!("{gctx}.nav_constant"), &mut errs);
            check_pos(
                g.max_lat_accel_mps2,
                &format!("{gctx}.max_lat_accel_mps2"),
                &mut errs,
            );
            check_non_neg(
                g.midcourse_lat_accel_mps2,
                &format!("{gctx}.midcourse_lat_accel_mps2"),
                &mut errs,
            );
            if !(g.terminal_dive_angle_deg.is_finite()
                && g.terminal_dive_angle_deg > 0.0
                && g.terminal_dive_angle_deg <= 90.0)
            {
                errs.push(ValidationError::InvalidConstraint {
                    context: format!("{gctx}.terminal_dive_angle_deg"),
                    reason: format!(
                        "must be finite and in (0, 90], got {}",
                        g.terminal_dive_angle_deg
                    ),
                });
            }
            check_non_neg(
                g.terminal_gate_height_m,
                &format!("{gctx}.terminal_gate_height_m"),
                &mut errs,
            );
            if g.mode == GuidanceMode::LaserDesignatorPn {
                check_pos(
                    g.laser_capture_radius_m,
                    &format!("{gctx}.laser_capture_radius_m"),
                    &mut errs,
                );
            } else {
                check_non_neg(
                    g.laser_capture_radius_m,
                    &format!("{gctx}.laser_capture_radius_m"),
                    &mut errs,
                );
            }
        }
    }

    // Weapons
    for weapon in &spec.weapons {
        let ctx = format!("weapon `{}`", weapon.id);
        check_bone(geo, &weapon.parent_bone, &ctx, &mut errs);
        if let Some(ref heat_bone) = weapon.heat_bone {
            check_bone(geo, heat_bone, &format!("{ctx}.heat_bone"), &mut errs);
        }
        check_finite_slice(&weapon.muzzle_pos, &format!("{ctx}.muzzle_pos"), &mut errs);
        check_dir(weapon.muzzle_dir, &format!("{ctx}.muzzle_dir"), &mut errs);
        if let Some(pos) = weapon.casing_eject_pos {
            check_finite_slice(&pos, &format!("{ctx}.casing_eject_pos"), &mut errs);
        }
        if let Some(dir) = weapon.casing_eject_dir {
            check_dir(dir, &format!("{ctx}.casing_eject_dir"), &mut errs);
        }
        check_pos(
            weapon.casing_render_scale,
            &format!("{ctx}.casing_render_scale"),
            &mut errs,
        );
        if let Some(impulse) = weapon.recoil_impulse_kn_s {
            check_pos(impulse, &format!("{ctx}.recoil_impulse_kn_s"), &mut errs);
        }
        if let Some(ref grid) = weapon.rocket_pod_grid {
            let gctx = format!("{ctx}.rocket_pod_grid");
            if grid.rows == 0 || grid.cols == 0 {
                errs.push(ValidationError::InvalidConstraint {
                    context: gctx.clone(),
                    reason: "rows and cols must both be > 0".into(),
                });
            }
            check_finite_slice(&grid.origin_u, &format!("{gctx}.origin_u"), &mut errs);
            check_finite_slice(&grid.col_step_u, &format!("{gctx}.col_step_u"), &mut errs);
            check_finite_slice(&grid.row_step_u, &format!("{gctx}.row_step_u"), &mut errs);
            let total_tubes = usize::from(grid.rows) * usize::from(grid.cols);
            let mut seen_tubes = HashSet::new();
            for &tube_idx in &grid.fire_order {
                if usize::from(tube_idx) >= total_tubes {
                    errs.push(ValidationError::InvalidConstraint {
                        context: format!("{gctx}.fire_order"),
                        reason: format!(
                            "tube index {tube_idx} out of bounds for {}x{} grid ({total_tubes} tubes)",
                            grid.rows, grid.cols
                        ),
                    });
                } else if !seen_tubes.insert(tube_idx) {
                    errs.push(ValidationError::InvalidConstraint {
                        context: format!("{gctx}.fire_order"),
                        reason: format!("duplicate tube index {tube_idx}"),
                    });
                }
            }
        }
        check_non_neg(
            weapon.heat_per_shot,
            &format!("{ctx}.heat_per_shot"),
            &mut errs,
        );
        check_pos(
            weapon.cool_rate_per_sec,
            &format!("{ctx}.cool_rate_per_sec"),
            &mut errs,
        );
        check_non_neg(
            weapon.reload_time_s,
            &format!("{ctx}.reload_time_s"),
            &mut errs,
        );
        check_non_neg(
            weapon.mag_reload_s,
            &format!("{ctx}.mag_reload_s"),
            &mut errs,
        );
        if !weapon.default_shell_weights.is_empty()
            && weapon.default_shell_weights.len() != weapon.ammo_ids.len()
        {
            errs.push(ValidationError::InvalidConstraint {
                context: format!("{ctx}.default_shell_weights"),
                reason: "length must match ammo_ids when non-empty".into(),
            });
        }
        check_pos(weapon.rpm, &format!("{ctx}.rpm"), &mut errs);
        if weapon.ammo_ids.is_empty() {
            errs.push(ValidationError::InvalidConstraint {
                context: ctx.clone(),
                reason: "ammo_ids must not be empty".into(),
            });
        }
        for ammo_id in &weapon.ammo_ids {
            if !shell_ids.contains(ammo_id.as_str()) {
                errs.push(ValidationError::BrokenReference {
                    context: ctx.clone(),
                    target: ammo_id.clone(),
                    reason: "ammo_id does not match any shell".into(),
                });
            }
        }
    }

    // Smoke launchers & exhausts
    for launcher in &spec.smoke_launchers {
        let ctx = format!("smoke_launcher `{}`", launcher.id);
        check_bone(geo, &launcher.parent_bone, &ctx, &mut errs);
        check_finite_slice(&launcher.pos, &format!("{ctx}.pos"), &mut errs);
        check_dir(launcher.dir, &format!("{ctx}.dir"), &mut errs);
        if launcher.charges == 0 {
            errs.push(ValidationError::InvalidConstraint {
                context: ctx,
                reason: "charges must be > 0".into(),
            });
        }
    }

    for exhaust in &spec.exhausts {
        let ctx = format!("exhaust `{}`", exhaust.id);
        check_bone(geo, &exhaust.parent_bone, &ctx, &mut errs);
        check_finite_slice(&exhaust.pos, &format!("{ctx}.pos"), &mut errs);
        check_dir(exhaust.dir, &format!("{ctx}.dir"), &mut errs);
    }

    if errs.is_empty() { Ok(()) } else { Err(errs) }
}

fn check_range_inclusive(
    val: f32,
    min: f32,
    max: f32,
    context: &str,
    errs: &mut Vec<ValidationError>,
) {
    if !(val.is_finite() && val >= min && val <= max) {
        errs.push(ValidationError::InvalidConstraint {
            context: context.to_owned(),
            reason: format!("must be finite and in {min}..={max}, got {val}"),
        });
    }
}

fn check_ordered_pair(lo: f32, hi: f32, context: &str, errs: &mut Vec<ValidationError>) {
    if lo.is_finite() && hi.is_finite() && lo > hi {
        errs.push(ValidationError::InvalidConstraint {
            context: context.to_owned(),
            reason: format!("expected min <= max, got {lo} > {hi}"),
        });
    }
}

fn validate_fragment_profile(
    frags: &FragmentProfileDef,
    ctx: &str,
    errs: &mut Vec<ValidationError>,
) {
    if frags.ground_count == 0 && frags.airburst_count == 0 {
        errs.push(ValidationError::InvalidConstraint {
            context: ctx.to_owned(),
            reason: "at least one of ground_count or airburst_count must be > 0".into(),
        });
    }
    check_pos(frags.speed_min_mps, &format!("{ctx}.speed_min_mps"), errs);
    check_pos(frags.speed_max_mps, &format!("{ctx}.speed_max_mps"), errs);
    check_ordered_pair(
        frags.speed_min_mps,
        frags.speed_max_mps,
        &format!("{ctx}.speed_range"),
        errs,
    );
    check_non_neg(frags.drag_min_inv_m, &format!("{ctx}.drag_min_inv_m"), errs);
    check_non_neg(frags.drag_max_inv_m, &format!("{ctx}.drag_max_inv_m"), errs);
    check_ordered_pair(
        frags.drag_min_inv_m,
        frags.drag_max_inv_m,
        &format!("{ctx}.drag_range"),
        errs,
    );
    check_pos(
        frags.hitbox_radius_m,
        &format!("{ctx}.hitbox_radius_m"),
        errs,
    );
    check_pos(frags.mass_min_g, &format!("{ctx}.mass_min_g"), errs);
    check_pos(frags.mass_max_g, &format!("{ctx}.mass_max_g"), errs);
    check_ordered_pair(
        frags.mass_min_g,
        frags.mass_max_g,
        &format!("{ctx}.mass_range"),
        errs,
    );
    check_non_neg(frags.rha_pen_min_mm, &format!("{ctx}.rha_pen_min_mm"), errs);
    check_non_neg(frags.rha_pen_max_mm, &format!("{ctx}.rha_pen_max_mm"), errs);
    check_ordered_pair(
        frags.rha_pen_min_mm,
        frags.rha_pen_max_mm,
        &format!("{ctx}.rha_pen_range"),
        errs,
    );
}

fn validate_uav_quad(
    quad: &QuadFlightDef,
    class: UavClass,
    geo: &GeoModel,
    errs: &mut Vec<ValidationError>,
) {
    check_pos(
        quad.max_thrust_accel_mps2,
        "uav.quad.max_thrust_accel_mps2",
        errs,
    );
    check_non_neg(
        quad.fiber_thrust_accel_mps2,
        "uav.quad.fiber_thrust_accel_mps2",
        errs,
    );
    check_non_neg(quad.drag_coeff_inv_m, "uav.quad.drag_coeff_inv_m", errs);
    check_pos(quad.max_speed_mps, "uav.quad.max_speed_mps", errs);
    check_non_neg(
        quad.fiber_max_speed_mps,
        "uav.quad.fiber_max_speed_mps",
        errs,
    );
    check_non_neg(quad.fiber_battery_s, "uav.quad.fiber_battery_s", errs);
    check_non_neg(quad.fiber_max_length_m, "uav.quad.fiber_max_length_m", errs);
    check_non_neg(quad.fiber_mass_kg, "uav.quad.fiber_mass_kg", errs);
    check_range_inclusive(
        quad.fiber_snap_bend_deg,
        0.0,
        180.0,
        "uav.quad.fiber_snap_bend_deg",
        errs,
    );
    check_non_neg(
        quad.fiber_snap_min_speed_mps,
        "uav.quad.fiber_snap_min_speed_mps",
        errs,
    );
    check_non_neg(quad.fiber_snap_warn_s, "uav.quad.fiber_snap_warn_s", errs);
    check_range_inclusive(
        quad.stabilized_max_tilt_deg,
        0.01,
        90.0,
        "uav.quad.stabilized_max_tilt_deg",
        errs,
    );
    check_non_neg(
        quad.acro_yaw_rate_deg_per_s,
        "uav.quad.acro_yaw_rate_deg_per_s",
        errs,
    );
    check_non_neg(
        quad.acro_pitch_rate_deg_per_s,
        "uav.quad.acro_pitch_rate_deg_per_s",
        errs,
    );
    check_non_neg(
        quad.acro_roll_rate_deg_per_s,
        "uav.quad.acro_roll_rate_deg_per_s",
        errs,
    );
    check_finite_slice(
        &[
            quad.cam_tilt_min_deg,
            quad.cam_tilt_default_deg,
            quad.cam_tilt_max_deg,
        ],
        "uav.quad.cam_tilt_deg",
        errs,
    );
    check_ordered_pair(
        quad.cam_tilt_min_deg,
        quad.cam_tilt_default_deg,
        "uav.quad.cam_tilt_min_default",
        errs,
    );
    check_ordered_pair(
        quad.cam_tilt_default_deg,
        quad.cam_tilt_max_deg,
        "uav.quad.cam_tilt_default_max",
        errs,
    );
    check_non_neg(quad.ceiling_agl_min_m, "uav.quad.ceiling_agl_min_m", errs);
    check_non_neg(quad.ceiling_agl_max_m, "uav.quad.ceiling_agl_max_m", errs);
    check_ordered_pair(
        quad.ceiling_agl_min_m,
        quad.ceiling_agl_max_m,
        "uav.quad.ceiling_agl",
        errs,
    );
    check_non_neg(quad.arming_min_dist_m, "uav.quad.arming_min_dist_m", errs);
    check_non_neg(quad.arming_min_time_s, "uav.quad.arming_min_time_s", errs);
    check_non_neg(
        quad.impact_detonate_min_speed_mps,
        "uav.quad.impact_detonate_min_speed_mps",
        errs,
    );
    let _payload_ids = check_unique_ids(
        "compatible_payload",
        quad.compatible_payloads.iter().map(String::as_str),
        errs,
    );

    match class {
        UavClass::FpvQuad => {
            check_bone(geo, "payload_mount", "uav.quad.payload_mount", errs);
            if quad.supports_fiber_spool {
                check_bone(geo, "spool_mount", "uav.quad.spool_mount", errs);
            }
        }
        UavClass::HoverReconBomber => {
            check_bone(geo, "drop_mount", "uav.quad.drop_mount", errs);
        }
        _ => {}
    }
}

fn validate_uav_optics(optics: &UavOpticsDef, geo: &GeoModel, errs: &mut Vec<ValidationError>) {
    check_bone(geo, &optics.camera_bone, "uav.optics.camera_bone", errs);
    if let Some(ref yaw_bone) = optics.gimbal_yaw_bone {
        check_bone(geo, yaw_bone, "uav.optics.gimbal_yaw_bone", errs);
    }
    check_range_inclusive(
        optics.base_fov_deg,
        0.1,
        179.9,
        "uav.optics.base_fov_deg",
        errs,
    );
    if optics.zoom_levels.is_empty() {
        errs.push(ValidationError::InvalidConstraint {
            context: "uav.optics.zoom_levels".into(),
            reason: "must not be empty".into(),
        });
    }
    for (idx, z) in optics.zoom_levels.iter().enumerate() {
        check_pos(*z, &format!("uav.optics.zoom_levels[{idx}]"), errs);
    }
    check_non_neg(optics.lrf_range_m, "uav.optics.lrf_range_m", errs);
    check_non_neg(optics.spot_range_m, "uav.optics.spot_range_m", errs);
    check_non_neg(optics.spot_cooldown_s, "uav.optics.spot_cooldown_s", errs);
    check_finite_slice(
        &[optics.gimbal_pitch_min_deg, optics.gimbal_pitch_max_deg],
        "uav.optics.gimbal_pitch",
        errs,
    );
    check_ordered_pair(
        optics.gimbal_pitch_min_deg,
        optics.gimbal_pitch_max_deg,
        "uav.optics.gimbal_pitch",
        errs,
    );
    if let Some(range) = optics.optical_lock_range_m {
        check_pos(range, "uav.optics.optical_lock_range_m", errs);
    }
    if let Some(cone) = optics.optical_lock_cone_deg {
        check_range_inclusive(cone, 0.05, 90.0, "uav.optics.optical_lock_cone_deg", errs);
    }
}

fn validate_uav_warhead(warhead: &UavWarheadDef, errs: &mut Vec<ValidationError>) {
    if warhead.shell_id.trim().is_empty() {
        errs.push(ValidationError::InvalidConstraint {
            context: "uav.warhead.shell_id".into(),
            reason: "must not be empty".into(),
        });
    }
    check_pos(warhead.tnt_eq_kg, "uav.warhead.tnt_eq_kg", errs);
    check_range_inclusive(
        warhead.blast_energy_frac,
        0.001,
        1.0,
        "uav.warhead.blast_energy_frac",
        errs,
    );
    check_non_neg(
        warhead.residual_fuel_kg_min,
        "uav.warhead.residual_fuel_kg_min",
        errs,
    );
    check_non_neg(
        warhead.residual_fuel_kg_max,
        "uav.warhead.residual_fuel_kg_max",
        errs,
    );
    check_ordered_pair(
        warhead.residual_fuel_kg_min,
        warhead.residual_fuel_kg_max,
        "uav.warhead.residual_fuel_kg",
        errs,
    );
    check_pos(warhead.caliber_mm, "uav.warhead.caliber_mm", errs);
    check_non_neg(warhead.pen_0deg_mm, "uav.warhead.pen_0deg_mm", errs);
    check_non_neg(warhead.pen_60deg_mm, "uav.warhead.pen_60deg_mm", errs);
    check_non_neg(
        warhead.overpressure_plate_max_mm,
        "uav.warhead.overpressure_plate_max_mm",
        errs,
    );
    check_non_neg(
        warhead.overpressure_reach_m,
        "uav.warhead.overpressure_reach_m",
        errs,
    );
    check_pos(warhead.blast_power, "uav.warhead.blast_power", errs);
    check_pos(warhead.blast_radius_m, "uav.warhead.blast_radius_m", errs);
    if warhead.fuel_fire_patches_min > warhead.fuel_fire_patches_max {
        errs.push(ValidationError::InvalidConstraint {
            context: "uav.warhead.fuel_fire_patches".into(),
            reason: format!(
                "min ({}) > max ({})",
                warhead.fuel_fire_patches_min, warhead.fuel_fire_patches_max
            ),
        });
    }
    check_non_neg(
        warhead.fuel_fire_duration_s,
        "uav.warhead.fuel_fire_duration_s",
        errs,
    );
    check_non_neg(warhead.fuel_fire_dps, "uav.warhead.fuel_fire_dps", errs);
    validate_fragment_profile(&warhead.fragments, "uav.warhead.fragments", errs);
}

/// Validates every bone reference, geometry identifier, and numeric invariant of a [`UavSpec`]
/// against `geo`.
pub fn validate_uav_against_geo(
    spec: &UavSpec,
    geo: &GeoModel,
) -> Result<(), Vec<ValidationError>> {
    let mut errs = Vec::new();

    if spec.id.trim().is_empty() {
        errs.push(ValidationError::InvalidConstraint {
            context: "uav.id".into(),
            reason: "must not be empty".into(),
        });
    }
    check_pos(spec.units_per_meter, "uav.units_per_meter", &mut errs);
    check_non_neg(spec.radio_range_m, "uav.radio_range_m", &mut errs);
    check_range_inclusive(
        spec.ew_susceptibility,
        0.0,
        1.0,
        "uav.ew_susceptibility",
        &mut errs,
    );

    let m = &spec.model;
    if !m.geometry_id.is_empty() && m.geometry_id != geo.identifier {
        errs.push(ValidationError::InvalidConstraint {
            context: "uav.model.geometry_id".into(),
            reason: format!(
                "expected `{}` matching .geo.json, got `{}`",
                geo.identifier, m.geometry_id
            ),
        });
    }
    check_pos3(m.dimensions_u, "uav.model.dimensions_u", &mut errs);
    if m.bones.is_empty() {
        errs.push(ValidationError::InvalidConstraint {
            context: "uav.model.bones".into(),
            reason: "must not be empty".into(),
        });
    }
    for (role, bone_name) in &m.bones {
        check_bone(
            geo,
            bone_name,
            &format!("uav.model.bones.{role}"),
            &mut errs,
        );
    }
    for (key, entry) in &m.pivots_u {
        let ctx = format!("uav.model.pivots_u.{key}");
        match entry {
            PivotEntry::Vec3(v) => check_finite_slice(v, &ctx, &mut errs),
            PivotEntry::Scalar(s) => check_finite_slice(&[*s], &ctx, &mut errs),
        }
    }
    check_non_neg(
        m.propeller_rpm_cruise,
        "uav.model.propeller_rpm_cruise",
        &mut errs,
    );
    check_non_neg(
        m.propeller_rpm_dive,
        "uav.model.propeller_rpm_dive",
        &mut errs,
    );
    check_non_neg(m.elevon_max_deg, "uav.model.elevon_max_deg", &mut errs);
    check_range_inclusive(
        m.flir_engine_heat,
        0.0,
        1.0,
        "uav.model.flir_engine_heat",
        &mut errs,
    );
    check_non_neg(
        m.flir_detect_range_m,
        "uav.model.flir_detect_range_m",
        &mut errs,
    );

    let f = &spec.flight;
    check_pos(f.mass_kg, "uav.flight.mass_kg", &mut errs);
    check_non_neg(f.rato_duration_s, "uav.flight.rato_duration_s", &mut errs);
    check_non_neg(f.rato_accel_mps2, "uav.flight.rato_accel_mps2", &mut errs);
    check_non_neg(
        f.rato_exit_speed_mps,
        "uav.flight.rato_exit_speed_mps",
        &mut errs,
    );
    check_non_neg(
        f.hand_launch_speed_mps,
        "uav.flight.hand_launch_speed_mps",
        &mut errs,
    );
    check_non_neg(
        f.hand_launch_pitch_deg,
        "uav.flight.hand_launch_pitch_deg",
        &mut errs,
    );
    check_non_neg(
        f.catapult_exit_speed_mps,
        "uav.flight.catapult_exit_speed_mps",
        &mut errs,
    );
    check_pos(f.cruise_speed_mps, "uav.flight.cruise_speed_mps", &mut errs);
    check_non_neg(f.loiter_speed_mps, "uav.flight.loiter_speed_mps", &mut errs);
    check_non_neg(
        f.dive_speed_max_mps,
        "uav.flight.dive_speed_max_mps",
        &mut errs,
    );
    check_non_neg(
        f.thrust_accel_mps2,
        "uav.flight.thrust_accel_mps2",
        &mut errs,
    );
    check_non_neg(f.drag_coeff_inv_m, "uav.flight.drag_coeff_inv_m", &mut errs);
    check_non_neg(
        f.climb_rate_max_mps,
        "uav.flight.climb_rate_max_mps",
        &mut errs,
    );
    check_non_neg(
        f.descent_rate_max_mps,
        "uav.flight.descent_rate_max_mps",
        &mut errs,
    );
    check_non_neg(f.cruise_alt_min_m, "uav.flight.cruise_alt_min_m", &mut errs);
    check_non_neg(f.cruise_alt_max_m, "uav.flight.cruise_alt_max_m", &mut errs);
    check_non_neg(
        f.cruise_alt_default_m,
        "uav.flight.cruise_alt_default_m",
        &mut errs,
    );
    if f.cruise_alt_max_m > 0.0 {
        check_ordered_pair(
            f.cruise_alt_min_m,
            f.cruise_alt_default_m,
            "uav.flight.cruise_alt_min_default",
            &mut errs,
        );
        check_ordered_pair(
            f.cruise_alt_default_m,
            f.cruise_alt_max_m,
            "uav.flight.cruise_alt_default_max",
            &mut errs,
        );
    }
    check_non_neg(
        f.terrain_clearance_min_m,
        "uav.flight.terrain_clearance_min_m",
        &mut errs,
    );
    check_non_neg(f.l1_lookahead_m, "uav.flight.l1_lookahead_m", &mut errs);
    check_non_neg(
        f.lat_accel_max_mps2,
        "uav.flight.lat_accel_max_mps2",
        &mut errs,
    );
    check_non_neg(
        f.dive_lat_accel_max_mps2,
        "uav.flight.dive_lat_accel_max_mps2",
        &mut errs,
    );
    check_non_neg(f.bank_max_deg, "uav.flight.bank_max_deg", &mut errs);
    check_non_neg(f.bank_tau_s, "uav.flight.bank_tau_s", &mut errs);
    check_non_neg(
        f.loiter_orbit_radius_m,
        "uav.flight.loiter_orbit_radius_m",
        &mut errs,
    );
    check_non_neg(
        f.loiter_orbit_radius_min_m,
        "uav.flight.loiter_orbit_radius_min_m",
        &mut errs,
    );
    check_non_neg(
        f.loiter_orbit_radius_max_m,
        "uav.flight.loiter_orbit_radius_max_m",
        &mut errs,
    );
    if f.loiter_orbit_radius_max_m > 0.0 {
        check_ordered_pair(
            f.loiter_orbit_radius_min_m,
            f.loiter_orbit_radius_m,
            "uav.flight.loiter_orbit_radius_min_default",
            &mut errs,
        );
        check_ordered_pair(
            f.loiter_orbit_radius_m,
            f.loiter_orbit_radius_max_m,
            "uav.flight.loiter_orbit_radius_default_max",
            &mut errs,
        );
    }
    check_non_neg(
        f.dive_angle_min_deg,
        "uav.flight.dive_angle_min_deg",
        &mut errs,
    );
    check_non_neg(
        f.dive_angle_max_deg,
        "uav.flight.dive_angle_max_deg",
        &mut errs,
    );
    check_non_neg(
        f.dive_angle_default_deg,
        "uav.flight.dive_angle_default_deg",
        &mut errs,
    );
    if f.dive_angle_max_deg > 0.0 {
        check_ordered_pair(
            f.dive_angle_min_deg,
            f.dive_angle_default_deg,
            "uav.flight.dive_angle_min_default",
            &mut errs,
        );
        check_ordered_pair(
            f.dive_angle_default_deg,
            f.dive_angle_max_deg,
            "uav.flight.dive_angle_default_max",
            &mut errs,
        );
        check_range_inclusive(
            f.dive_angle_max_deg,
            0.0,
            90.0,
            "uav.flight.dive_angle_max_deg",
            &mut errs,
        );
    }
    check_pos(f.max_fuel_s, "uav.flight.max_fuel_s", &mut errs);

    if let Some(ref quad) = spec.quad {
        validate_uav_quad(quad, spec.class, geo, &mut errs);
    } else if matches!(spec.class, UavClass::FpvQuad | UavClass::HoverReconBomber) {
        errs.push(ValidationError::InvalidConstraint {
            context: "uav.quad".into(),
            reason: "quadrotor UAV class requires a `quad` flight block".into(),
        });
    }

    if let Some(ref optics) = spec.optics {
        validate_uav_optics(optics, geo, &mut errs);
    }

    if let Some(ref warhead) = spec.warhead {
        validate_uav_warhead(warhead, &mut errs);
    }

    if spec.hitboxes.is_empty() {
        errs.push(ValidationError::InvalidConstraint {
            context: "uav.hitboxes".into(),
            reason: "must not be empty".into(),
        });
    }
    let _hb_ids = check_unique_ids(
        "uav_hitbox",
        spec.hitboxes.iter().map(|h| h.id.as_str()),
        &mut errs,
    );
    for hb in &spec.hitboxes {
        let ctx = format!("uav.hitbox `{}`", hb.id);
        check_bone(geo, &hb.bone, &ctx, &mut errs);
        check_finite_slice(&hb.center_u, &format!("{ctx}.center_u"), &mut errs);
        check_pos3(
            hb.half_extents_u,
            &format!("{ctx}.half_extents_u"),
            &mut errs,
        );
        check_pos(hb.hp, &format!("{ctx}.hp"), &mut errs);
    }

    if spec.audio.engine_loop.trim().is_empty() {
        errs.push(ValidationError::InvalidConstraint {
            context: "uav.audio.engine_loop".into(),
            reason: "must not be empty".into(),
        });
    }
    check_pos(
        spec.audio.audible_range_m,
        "uav.audio.audible_range_m",
        &mut errs,
    );
    check_pos(
        spec.audio.nominal_speed_mps,
        "uav.audio.nominal_speed_mps",
        &mut errs,
    );

    if errs.is_empty() { Ok(()) } else { Err(errs) }
}

/// Validates every bone reference, rail geometry invariant, operation bound, and backblast cone
/// of a [`LauncherSpec`] against `geo`.
pub fn validate_launcher_against_geo(
    spec: &LauncherSpec,
    geo: &GeoModel,
) -> Result<(), Vec<ValidationError>> {
    let mut errs = Vec::new();

    if spec.id.trim().is_empty() {
        errs.push(ValidationError::InvalidConstraint {
            context: "launcher.id".into(),
            reason: "must not be empty".into(),
        });
    }
    if spec.uav_id.trim().is_empty() {
        errs.push(ValidationError::InvalidConstraint {
            context: "launcher.uav_id".into(),
            reason: "must not be empty".into(),
        });
    }
    check_pos(spec.units_per_meter, "launcher.units_per_meter", &mut errs);

    let m = &spec.model;
    if !m.geometry_id.is_empty() && m.geometry_id != geo.identifier {
        errs.push(ValidationError::InvalidConstraint {
            context: "launcher.model.geometry_id".into(),
            reason: format!(
                "expected `{}` matching .geo.json, got `{}`",
                geo.identifier, m.geometry_id
            ),
        });
    }
    check_pos3(m.dimensions_u, "launcher.model.dimensions_u", &mut errs);
    if m.bones.is_empty() {
        errs.push(ValidationError::InvalidConstraint {
            context: "launcher.model.bones".into(),
            reason: "must not be empty".into(),
        });
    }
    for (role, bone_name) in &m.bones {
        check_bone(
            geo,
            bone_name,
            &format!("launcher.model.bones.{role}"),
            &mut errs,
        );
    }
    check_bone(geo, "drone_mount", "launcher.model.drone_mount", &mut errs);
    check_finite_slice(&m.rail_pivot_u, "launcher.model.rail_pivot_u", &mut errs);
    check_range_inclusive(
        m.rail_pitch_deg,
        -90.0,
        90.0,
        "launcher.model.rail_pitch_deg",
        &mut errs,
    );
    check_finite_slice(
        &m.rail_bedrock_rotation_deg,
        "launcher.model.rail_bedrock_rotation_deg",
        &mut errs,
    );
    check_finite_slice(
        &m.drone_mount_local_pivot_u,
        "launcher.model.drone_mount_local_pivot_u",
        &mut errs,
    );
    if let Some(pos_u) = m.drone_mount_world_pos_u {
        check_finite_slice(&pos_u, "launcher.model.drone_mount_world_pos_u", &mut errs);
    }
    if let Some(pos_m) = m.drone_mount_world_pos_m {
        check_finite_slice(&pos_m, "launcher.model.drone_mount_world_pos_m", &mut errs);
    }
    check_pos(
        m.rail_slide_length_m,
        "launcher.model.rail_slide_length_m",
        &mut errs,
    );
    check_pos(
        m.rail_slide_length_u,
        "launcher.model.rail_slide_length_u",
        &mut errs,
    );
    check_pos(
        m.rail_slide_duration_s,
        "launcher.model.rail_slide_duration_s",
        &mut errs,
    );

    let op = &spec.operation;
    check_pos(
        op.interact_range_m,
        "launcher.operation.interact_range_m",
        &mut errs,
    );
    check_pos(
        op.tablet_remote_range_m,
        "launcher.operation.tablet_remote_range_m",
        &mut errs,
    );
    check_range_inclusive(
        op.max_slope_deg,
        0.1,
        89.9,
        "launcher.operation.max_slope_deg",
        &mut errs,
    );
    check_pos(
        op.clear_forward_m,
        "launcher.operation.clear_forward_m",
        &mut errs,
    );
    check_non_neg(
        op.clear_rear_m,
        "launcher.operation.clear_rear_m",
        &mut errs,
    );
    check_pos(
        op.yaw_step_deg,
        "launcher.operation.yaw_step_deg",
        &mut errs,
    );
    check_pos(
        op.yaw_rotate_time_s,
        "launcher.operation.yaw_rotate_time_s",
        &mut errs,
    );
    check_pos(
        op.auto_turn_tolerance_deg,
        "launcher.operation.auto_turn_tolerance_deg",
        &mut errs,
    );
    check_pos(
        op.reload_time_s,
        "launcher.operation.reload_time_s",
        &mut errs,
    );
    check_non_neg(
        op.deploy_time_s,
        "launcher.operation.deploy_time_s",
        &mut errs,
    );
    if op.field_ammo_capacity == 0 {
        errs.push(ValidationError::InvalidConstraint {
            context: "launcher.operation.field_ammo_capacity".into(),
            reason: "must be > 0".into(),
        });
    }
    check_pos(op.hp, "launcher.operation.hp", &mut errs);

    if let Some(ref bb) = spec.backblast {
        check_finite_slice(
            &bb.origin_local_u,
            "launcher.backblast.origin_local_u",
            &mut errs,
        );
        check_pos(
            bb.cone_length_m,
            "launcher.backblast.cone_length_m",
            &mut errs,
        );
        check_range_inclusive(
            bb.cone_half_angle_deg,
            0.1,
            80.0,
            "launcher.backblast.cone_half_angle_deg",
            &mut errs,
        );
        check_non_neg(
            bb.max_damage_hp,
            "launcher.backblast.max_damage_hp",
            &mut errs,
        );
        check_non_neg(
            bb.blast_tnt_eq_kg,
            "launcher.backblast.blast_tnt_eq_kg",
            &mut errs,
        );
    }

    if errs.is_empty() { Ok(()) } else { Err(errs) }
}

/// Validates every required bone and ballistic/fragmentation invariant of an [`OrdnanceSpec`]
/// against `geo`.
pub fn validate_ordnance_against_geo(
    spec: &OrdnanceSpec,
    geo: &GeoModel,
) -> Result<(), Vec<ValidationError>> {
    let mut errs = Vec::new();

    if spec.id.trim().is_empty() {
        errs.push(ValidationError::InvalidConstraint {
            context: "ordnance.id".into(),
            reason: "must not be empty".into(),
        });
    }
    if spec.required_bones.is_empty() {
        errs.push(ValidationError::InvalidConstraint {
            context: "ordnance.required_bones".into(),
            reason: "must not be empty".into(),
        });
    }
    for (idx, bone) in spec.required_bones.iter().enumerate() {
        check_bone(
            geo,
            bone,
            &format!("ordnance.required_bones[{idx}]"),
            &mut errs,
        );
    }

    check_non_neg(spec.pen_0deg_mm, "ordnance.pen_0deg_mm", &mut errs);
    check_non_neg(spec.pen_60deg_mm, "ordnance.pen_60deg_mm", &mut errs);
    check_non_neg(
        spec.throw_speed_high_mps,
        "ordnance.throw_speed_high_mps",
        &mut errs,
    );
    check_non_neg(
        spec.throw_speed_underhand_mps,
        "ordnance.throw_speed_underhand_mps",
        &mut errs,
    );
    check_non_neg(spec.drag_coeff, "ordnance.drag_coeff", &mut errs);
    check_non_neg(spec.mass_kg, "ordnance.mass_kg", &mut errs);

    match spec.kind {
        OrdnanceKind::FiberSpool => {
            check_non_neg(spec.caliber_mm, "ordnance.caliber_mm", &mut errs);
            check_non_neg(
                spec.explosive_mass_kg,
                "ordnance.explosive_mass_kg",
                &mut errs,
            );
            check_non_neg(
                spec.blast_energy_frac,
                "ordnance.blast_energy_frac",
                &mut errs,
            );
            check_non_neg(spec.blast_power, "ordnance.blast_power", &mut errs);
            check_non_neg(spec.blast_radius_m, "ordnance.blast_radius_m", &mut errs);
            match spec.fiber_length_m {
                Some(len) => check_pos(len, "ordnance.fiber_length_m", &mut errs),
                None => errs.push(ValidationError::InvalidConstraint {
                    context: "ordnance.fiber_length_m".into(),
                    reason: "fiber_spool ordnance requires fiber_length_m > 0".into(),
                }),
            }
        }
        OrdnanceKind::FpvWarhead | OrdnanceKind::DropMunition | OrdnanceKind::FragGrenade => {
            if spec.shell_kind.is_none() {
                errs.push(ValidationError::InvalidConstraint {
                    context: "ordnance.shell_kind".into(),
                    reason: "explosive ordnance requires a shell_kind".into(),
                });
            }
            check_pos(spec.caliber_mm, "ordnance.caliber_mm", &mut errs);
            check_pos(
                spec.explosive_mass_kg,
                "ordnance.explosive_mass_kg",
                &mut errs,
            );
            check_range_inclusive(
                spec.blast_energy_frac,
                0.001,
                1.0,
                "ordnance.blast_energy_frac",
                &mut errs,
            );
            check_pos(spec.blast_power, "ordnance.blast_power", &mut errs);
            check_pos(spec.blast_radius_m, "ordnance.blast_radius_m", &mut errs);
            if let Some(len) = spec.fiber_length_m {
                check_pos(len, "ordnance.fiber_length_m", &mut errs);
            }
        }
    }

    if spec.kind == OrdnanceKind::FragGrenade {
        match spec.fuze_time_s {
            Some(t) => check_pos(t, "ordnance.fuze_time_s", &mut errs),
            None => errs.push(ValidationError::InvalidConstraint {
                context: "ordnance.fuze_time_s".into(),
                reason: "frag_grenade requires fuze_time_s > 0".into(),
            }),
        }
        check_pos(
            spec.throw_speed_high_mps,
            "ordnance.throw_speed_high_mps",
            &mut errs,
        );
        check_pos(
            spec.throw_speed_underhand_mps,
            "ordnance.throw_speed_underhand_mps",
            &mut errs,
        );
    } else if let Some(t) = spec.fuze_time_s {
        check_pos(t, "ordnance.fuze_time_s", &mut errs);
    }

    if let Some(ref frags) = spec.fragments {
        validate_fragment_profile(frags, "ordnance.fragments", &mut errs);
    }

    if errs.is_empty() { Ok(()) } else { Err(errs) }
}

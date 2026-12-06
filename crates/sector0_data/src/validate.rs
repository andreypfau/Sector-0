use std::collections::HashSet;

use thiserror::Error;

use crate::geo::GeoModel;
use crate::vehicle::{TrackSideDef, VehicleSpec};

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
    check_pos(
        mob.neutral_steer_deg_per_sec,
        "mobility.neutral_steer_deg_per_sec",
        &mut errs,
    );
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

    // Tracks
    validate_track_side(&spec.tracks_left, "tracks_left", geo, &mut errs);
    validate_track_side(&spec.tracks_right, "tracks_right", geo, &mut errs);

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

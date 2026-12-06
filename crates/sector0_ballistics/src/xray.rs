use sector0_data::ammo::ShellDef;
use sector0_data::vehicle::VehicleSpec;
use sector0_protocol::limits::{MAX_MODULE_DELTAS, MAX_PATH_POINTS, MAX_SPALL_RAYS};
use sector0_protocol::messages::{ImpactKind, ModuleDamageDelta, SpallRay, XRayHitMsg};

use crate::armor_trace::BoneWorldTransforms;

/// Builds a protocol-bounded, finite-float-sanitized [`XRayHitMsg`] from resolved hit telemetry.
#[allow(clippy::too_many_arguments)]
pub fn build_xray_hit(
    spec: &VehicleSpec,
    bones: &BoneWorldTransforms,
    shell: &ShellDef,
    impact_kind: ImpactKind,
    entry_point: [f32; 3],
    mut path_points: Vec<[f32; 3]>,
    mut spall_rays: Vec<SpallRay>,
    mut module_deltas: Vec<ModuleDamageDelta>,
    effective_armor_mm: f32,
    penetration_mm: f32,
    target_knocked_out: bool,
    aphe_burst_point: Option<[f32; 3]>,
    overpressure_kill: bool,
) -> XRayHitMsg {
    let entry_point = sanitize3(entry_point);

    path_points.truncate(MAX_PATH_POINTS);
    for pt in &mut path_points {
        *pt = sanitize3(*pt);
    }
    if path_points.is_empty() {
        path_points.push(entry_point);
    }

    spall_rays.truncate(MAX_SPALL_RAYS);
    for ray in &mut spall_rays {
        ray.origin = sanitize3(ray.origin);
        ray.end = sanitize3(ray.end);
    }

    module_deltas.truncate(MAX_MODULE_DELTAS);
    for delta in &mut module_deltas {
        delta.new_hp = finite_non_neg(delta.new_hp);
        delta.max_hp = finite_non_neg(delta.max_hp);
    }

    XRayHitMsg {
        target_vehicle_id: 0,
        target_spec_id: spec.id.clone(),
        shell_id: shell.id.clone(),
        impact_kind,
        target_turret_yaw_rad: finite_zero(bones.turret_yaw_rad()),
        target_turret_pitch_rad: finite_zero(bones.turret_pitch_rad()),
        entry_point,
        path_points,
        spall_rays,
        module_deltas,
        effective_armor_mm: finite_non_neg(effective_armor_mm),
        penetration_mm: finite_non_neg(penetration_mm),
        target_knocked_out,
        aphe_burst_point: aphe_burst_point.map(sanitize3),
        overpressure_kill,
    }
}

fn sanitize3(v: [f32; 3]) -> [f32; 3] {
    [finite_zero(v[0]), finite_zero(v[1]), finite_zero(v[2])]
}

fn finite_zero(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

fn finite_non_neg(v: f32) -> f32 {
    if v.is_finite() { v.max(0.0) } else { 0.0 }
}

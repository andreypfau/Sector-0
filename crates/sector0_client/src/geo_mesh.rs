use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec3};
use sector0_data::geo::{GeoBone, GeoCorner, GeoCube, GeoModel, GeoPolyMesh, GeoPolys, GeoUv};
use sector0_data::vehicle::VehicleSpec;

use crate::protocol_bridge::ClientVehicleRecord;

/// Maximum bones per GPU vehicle draw call (fits comfortably in a single uniform buffer).
pub const MAX_VEHICLE_BONES: usize = 128;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GeoVertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub bone_idx: u32,
    pub deco_bit: i32,
    pub heat: f32,
    pub _pad: f32,
}

/// Conjugates a Bedrock `.geo.json` quaternion by X-axis mirror `S = diag(-1, 1, 1)`.
#[inline]
#[must_use]
pub fn mirror_x_quat(q: Quat) -> Quat {
    Quat::from_xyzw(q.x, -q.y, -q.z, q.w)
}

/// Classifies per-bone FLIR thermal heat signature in `[0.0, 1.0]` from semantic bone names.
#[must_use]
pub fn classify_bone_thermal_heat(bone_name: &str) -> f32 {
    let lower = bone_name.to_ascii_lowercase();
    if lower.contains("engine")
        || lower.contains("exhaust")
        || lower.contains("louver")
        || lower.contains("muffler")
        || lower.contains("grille")
    {
        0.95
    } else if lower.contains("barrel")
        || lower.contains("muzzle")
        || lower.contains("mantlet")
        || lower.contains("gun")
        || lower.contains("breach")
    {
        0.88
    } else if lower.contains("wheel")
        || lower.contains("track")
        || lower.contains("sprocket")
        || lower.contains("idler")
        || lower.contains("turret")
    {
        0.64
    } else {
        0.52
    }
}

#[derive(Clone, Debug)]
pub struct BakedBone {
    pub name: String,
    pub parent: Option<usize>,
    pub pivot_m: Vec3,
    pub rest_rot: Quat,
}

#[derive(Clone, Debug)]
pub struct BakedGeoMesh {
    pub vertices: Vec<GeoVertex>,
    pub indices: Vec<u32>,
    pub bones: Vec<BakedBone>,
    pub bone_by_name: HashMap<String, usize>,
    pub units_per_meter: f32,
}

#[derive(Clone, Debug)]
pub struct TrackedSideRoles {
    pub idler_bone: Option<usize>,
    pub idler_radius: f32,
    pub sprocket_bone: Option<usize>,
    pub sprocket_radius: f32,
    pub roadwheel_bones: Vec<usize>,
    pub roadwheel_radius: f32,
    pub travel_up: f32,
    pub travel_down: f32,
}

#[derive(Clone, Debug)]
pub struct WheeledBoneRole {
    pub bone_idx: usize,
    pub is_left: bool,
    pub axle_index: usize,
    pub radius_u: f32,
    pub steerable: bool,
    pub travel_up: f32,
    pub travel_down: f32,
}

#[derive(Clone, Debug, Default)]
pub struct VehicleBoneRoles {
    pub turret_yaw_bone: Option<usize>,
    pub turret_pitch_bone: Option<usize>,
    pub rcws_yaw_bone: Option<usize>,
    pub rcws_pitch_bone: Option<usize>,
    pub recoil_barrel_bone: Option<usize>,
    pub steering_wheel_bone: Option<usize>,
    /// Outer cab walls in mirrored model meters, before applying the cab pose.
    pub cab_walls_x: Option<[f32; 2]>,
    pub door_left_bone: Option<usize>,
    pub door_right_bone: Option<usize>,
    pub max_steer_rad: f32,
    pub tracks_left: Option<TrackedSideRoles>,
    pub tracks_right: Option<TrackedSideRoles>,
    pub wheeled: Vec<WheeledBoneRole>,
    /// True for `turret_yaw_bone` and all its descendants (hidden on hull when detached).
    pub turret_subtree: Vec<bool>,
}

/// Converts a Bedrock `.geo.json` model into a static GPU vertex/index buffer with bone indices.
/// Coordinates follow Sector-0 convention (`16 u = 1 m`, forward `-Z`, right `+X`, up `+Y`).
pub fn bake_geo_model(model: &GeoModel, units_per_meter: f32) -> BakedGeoMesh {
    let scale = if units_per_meter.is_finite() && units_per_meter > 0.0 {
        1.0 / units_per_meter
    } else {
        1.0 / 16.0
    };
    let tex_w = model.texture_width.max(1) as f32;
    let tex_h = model.texture_height.max(1) as f32;

    let mut bone_by_name = HashMap::with_capacity(model.bones.len());
    for (idx, bone) in model.bones.iter().enumerate() {
        bone_by_name.insert(bone.name.clone(), idx);
    }

    let bones: Vec<BakedBone> = model
        .bones
        .iter()
        .map(|bone| BakedBone {
            name: bone.name.clone(),
            parent: bone
                .parent
                .as_deref()
                .and_then(|p| bone_by_name.get(p).copied()),
            pivot_m: Vec3::new(
                -bone.pivot[0] * scale,
                bone.pivot[1] * scale,
                bone.pivot[2] * scale,
            ),
            rest_rot: mirror_x_quat(bone.rotation_quat()),
        })
        .collect();

    let deco_cubes = model.collect_destructible_deco_cubes();
    let mut deco_lookup: HashMap<(&str, i32, i32, i32), i32> = HashMap::new();
    for deco in &deco_cubes {
        let key = (
            deco.parent_bone.as_str(),
            (deco.center[0] * 10.0).round() as i32,
            (deco.center[1] * 10.0).round() as i32,
            (deco.center[2] * 10.0).round() as i32,
        );
        deco_lookup.insert(key, i32::from(deco.bit));
    }

    let mut vertices = Vec::new();
    let mut indices = Vec::new();

    for (bone_idx, bone) in model.bones.iter().enumerate() {
        let clamped_bone_idx = bone_idx.min(MAX_VEHICLE_BONES - 1) as u32;
        let bone_heat = classify_bone_thermal_heat(&bone.name);
        if let Some(poly) = &bone.poly_mesh {
            emit_poly_mesh(
                poly,
                scale,
                [tex_w, tex_h],
                clamped_bone_idx,
                bone_heat,
                &mut vertices,
                &mut indices,
            );
        }
        for cube in &bone.cubes {
            let center_u = [
                cube.origin[0] + cube.size[0] * 0.5,
                cube.origin[1] + cube.size[1] * 0.5,
                cube.origin[2] + cube.size[2] * 0.5,
            ];
            let deco_bit = deco_lookup
                .get(&(
                    bone.name.as_str(),
                    (center_u[0] * 10.0).round() as i32,
                    (center_u[1] * 10.0).round() as i32,
                    (center_u[2] * 10.0).round() as i32,
                ))
                .copied()
                .unwrap_or(-1);
            emit_cube(
                bone,
                cube,
                scale,
                tex_w,
                tex_h,
                clamped_bone_idx,
                deco_bit,
                bone_heat,
                &mut vertices,
                &mut indices,
            );
        }
    }

    BakedGeoMesh {
        vertices,
        indices,
        bones,
        bone_by_name,
        units_per_meter: if units_per_meter.is_finite() && units_per_meter > 0.0 {
            units_per_meter
        } else {
            16.0
        },
    }
}

/// Bedrock mesh vertices use the same model space as cube corners. The GPU
/// applies the pivot/parent transforms once, using the existing bone palette.
fn emit_poly_mesh(
    mesh: &GeoPolyMesh,
    scale: f32,
    atlas: [f32; 2],
    bone_idx: u32,
    heat: f32,
    vertices: &mut Vec<GeoVertex>,
    indices: &mut Vec<u32>,
) {
    let [tw, th] = if mesh.normalized_uvs { [1., 1.] } else { atlas };
    let sample = |[p, n, t]: GeoCorner| {
        let [x, y, z] = *mesh.positions.get(p as usize)?;
        let [a, b, c] = *mesh.normals.get(n as usize)?;
        let [u, v] = *mesh.uvs.get(t as usize)?;
        let pos = Vec3::new(-x, y, z) * scale;
        if !pos.is_finite() {
            return None;
        }
        Some(GeoVertex {
            pos: pos.to_array(),
            normal: Vec3::new(-a, b, c).normalize_or_zero().to_array(),
            uv: [u / tw, 1. - v / th],
            bone_idx,
            deco_bit: -1,
            heat,
            _pad: 0.,
        })
    };
    let mut triangle = |a, b, c| {
        let (Some(a), Some(b), Some(c)) = (sample(a), sample(b), sample(c)) else {
            return;
        };
        let origin = Vec3::from_array(a.pos);
        let Some(face) = (Vec3::from_array(b.pos) - origin)
            .cross(Vec3::from_array(c.pos) - origin)
            .try_normalize()
        else {
            // Blockbench also encodes triangles as quads with a repeated corner.
            return;
        };
        let avg =
            Vec3::from_array(a.normal) + Vec3::from_array(b.normal) + Vec3::from_array(c.normal);
        let reverse = face.dot(avg) <= 0.;
        let fallback = if reverse { -face } else { face };
        let Ok(start) = u32::try_from(vertices.len()) else {
            return;
        };
        let Some(end) = start.checked_add(2) else {
            return;
        };
        for mut v in [a, b, c] {
            if v.normal == [0.; 3] {
                v.normal = fallback.to_array();
            }
            vertices.push(v);
        }
        indices.extend(if reverse {
            [start, end, start + 1]
        } else {
            [start, start + 1, end]
        });
    };
    let mut emit = |corners: &[GeoCorner]| match *corners {
        [a, b, c] => triangle(a, b, c),
        [a, b, c, d] => {
            triangle(a, b, c);
            triangle(a, c, d);
        }
        _ => {}
    };
    match &mesh.polys {
        GeoPolys::Indexed(faces) => faces.iter().for_each(|f| emit(f)),
        GeoPolys::Sequential(kind) => {
            let width = kind.width();
            for i in (0..mesh.positions.len()).step_by(width) {
                let corners: [GeoCorner; 4] = std::array::from_fn(|j| [(i + j) as u32; 3]);
                if let Some(face) = corners.get(..width) {
                    emit(face);
                }
            }
        }
    }
}

pub fn resolve_vehicle_bone_roles(
    mesh: &BakedGeoMesh,
    spec: Option<&VehicleSpec>,
) -> VehicleBoneRoles {
    let find = |name: &str| mesh.bone_by_name.get(name).copied();
    let cab_walls_x = find("cab").and_then(|idx| {
        let mut xs = mesh
            .vertices
            .iter()
            .filter(|v| v.bone_idx as usize == idx)
            .map(|v| {
                let [x, ..] = v.pos;
                x
            })
            .filter(|x| x.is_finite());
        let x = xs.next()?;
        let [lo, hi] = xs.fold([x, x], |[lo, hi], x| [lo.min(x), hi.max(x)]);
        (lo < hi).then_some([lo, hi])
    });
    let mut roles = if let Some(spec) = spec {
        let map_track = |ts: &sector0_data::vehicle::TrackSideDef| TrackedSideRoles {
            idler_bone: find(&ts.idler_bone),
            idler_radius: ts.idler_radius.max(0.1),
            sprocket_bone: find(&ts.sprocket_bone),
            sprocket_radius: ts.sprocket_radius.max(0.1),
            roadwheel_bones: ts.roadwheel_bones.iter().filter_map(|n| find(n)).collect(),
            roadwheel_radius: ts.roadwheel_radius.max(0.1),
            travel_up: ts.suspension_travel_up.max(0.0),
            travel_down: ts.suspension_travel_down.max(0.0),
        };
        let wheeled: Vec<WheeledBoneRole> = spec
            .wheeled
            .as_ref()
            .map(|wc| {
                wc.wheels
                    .iter()
                    .filter_map(|w| {
                        find(&w.bone).map(|bone_idx| WheeledBoneRole {
                            bone_idx,
                            is_left: w.side == sector0_data::vehicle::WheelSide::Left,
                            axle_index: usize::from(w.axle_index),
                            radius_u: w.radius_u.max(0.1),
                            steerable: w.steerable,
                            travel_up: w.suspension_travel_up.max(0.0),
                            travel_down: w.suspension_travel_down.max(0.0),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let recoil_barrel_bone = find("barrel").or_else(|| {
            spec.weapons
                .iter()
                .find(|w| w.role.has_barrel_recoil())
                .and_then(|w| find(&w.parent_bone))
        });
        VehicleBoneRoles {
            turret_yaw_bone: find(&spec.turret.yaw_bone),
            turret_pitch_bone: find(&spec.turret.pitch_bone),
            rcws_yaw_bone: spec.turret.rcws_yaw_bone.as_deref().and_then(find),
            rcws_pitch_bone: spec.turret.rcws_pitch_bone.as_deref().and_then(find),
            recoil_barrel_bone,
            steering_wheel_bone: find("steering_wheel"),
            cab_walls_x,
            door_left_bone: find("door_left")
                .or_else(|| find("cab_door_left"))
                .or_else(|| find("door_l")),
            door_right_bone: find("door_right")
                .or_else(|| find("cab_door_right"))
                .or_else(|| find("door_r")),
            max_steer_rad: spec
                .wheeled
                .as_ref()
                .map(|w| w.max_steer_deg.to_radians().max(0.1))
                .unwrap_or(0.55),
            tracks_left: spec.tracks_left.as_ref().map(map_track),
            tracks_right: spec.tracks_right.as_ref().map(map_track),
            wheeled,
            turret_subtree: vec![false; mesh.bones.len()],
        }
    } else {
        VehicleBoneRoles {
            turret_yaw_bone: find("turret"),
            turret_pitch_bone: find("gun_mantlet").or_else(|| find("barrel")),
            rcws_yaw_bone: find("rcws_mount"),
            rcws_pitch_bone: find("rcws_gun"),
            recoil_barrel_bone: find("barrel"),
            steering_wheel_bone: find("steering_wheel"),
            cab_walls_x,
            door_left_bone: find("door_left")
                .or_else(|| find("cab_door_left"))
                .or_else(|| find("door_l")),
            door_right_bone: find("door_right")
                .or_else(|| find("cab_door_right"))
                .or_else(|| find("door_r")),
            max_steer_rad: 0.55,
            tracks_left: None,
            tracks_right: None,
            wheeled: Vec::new(),
            turret_subtree: vec![false; mesh.bones.len()],
        }
    };

    if let Some(root) = roles.turret_yaw_bone {
        for (i, is_turret) in roles
            .turret_subtree
            .iter_mut()
            .enumerate()
            .take(mesh.bones.len())
        {
            let mut cur = Some(i);
            let mut hops = 0;
            while let Some(b) = cur {
                if b == root {
                    *is_turret = true;
                    break;
                }
                cur = mesh.bones.get(b).and_then(|bn| bn.parent);
                hops += 1;
                if hops > 32 {
                    break;
                }
            }
        }
    }
    roles
}

/// Evaluates barrel recoil slide in model units (`+Z` back into turret).
#[must_use]
pub fn evaluate_recoil_curve(elapsed_s: f32, peak_u: f32, kick_s: f32, return_s: f32) -> f32 {
    if !elapsed_s.is_finite() || elapsed_s < 0.0 || elapsed_s >= kick_s + return_s {
        return 0.0;
    }
    if elapsed_s < kick_s && kick_s > 1e-4 {
        peak_u * ((elapsed_s / kick_s) * std::f32::consts::FRAC_PI_2).sin()
    } else if return_s > 1e-4 {
        let u = ((elapsed_s - kick_s) / return_s).clamp(0.0, 1.0);
        peak_u * (1.0 - u) * (1.0 - u) * (-1.2 * u).exp()
    } else {
        0.0
    }
}

/// Evaluates world-space (relative to vehicle origin) bone transform matrices for a vehicle pose.
/// Vertex positions in [`BakedGeoMesh`] are stored in bone-rest model space (meters, X mirrored for
/// Bedrock convention), so each bone matrix transforms from model-rest space to posed model space.
pub fn evaluate_bone_matrices(
    mesh: &BakedGeoMesh,
    roles: &VehicleBoneRoles,
    record: &ClientVehicleRecord,
) -> Vec<Mat4> {
    let spin = steering_wheel_deg(record.smooth_steer_angle_rad(), roles.max_steer_rad);
    evaluate_steered_bone_matrices(mesh, roles, record, spin)
}

pub(crate) fn steering_wheel_deg(steer_rad: f32, max_rad: f32) -> f32 {
    if !steer_rad.is_finite() || !max_rad.is_finite() || max_rad <= 0. {
        return 0.;
    }
    (steer_rad / max_rad).clamp(-1., 1.) * 185.
}

/// Only the cab wheel uses the visual slew limiter. The road wheels always
/// follow the vehicle sample directly.
pub(crate) fn evaluate_steered_bone_matrices(
    mesh: &BakedGeoMesh,
    roles: &VehicleBoneRoles,
    record: &ClientVehicleRecord,
    spin_deg: f32,
) -> Vec<Mat4> {
    let count = mesh.bones.len().min(MAX_VEHICLE_BONES);
    let mut world_mats = vec![Mat4::IDENTITY; count];
    let mut computed = vec![false; count];
    let detached = record.is_turret_detached();

    for idx in 0..count {
        compute_bone_recursive(
            idx,
            mesh,
            roles,
            record,
            spin_deg,
            &mut world_mats,
            &mut computed,
            0,
        );
    }
    if detached {
        for (idx, m) in world_mats.iter_mut().enumerate() {
            if roles.turret_subtree.get(idx).copied().unwrap_or(false) {
                *m = Mat4::ZERO;
            }
        }
    }
    world_mats
}

/// Evaluates bone matrices for a detached turret rigid body: renders ONLY the turret subtree
/// recentered so `turret_yaw_bone.pivot_m` sits at `(0, 0, 0)`.
pub fn evaluate_detached_turret_matrices(
    mesh: &BakedGeoMesh,
    roles: &VehicleBoneRoles,
) -> Vec<Mat4> {
    let count = mesh.bones.len().min(MAX_VEHICLE_BONES);
    let mut raw_mats = vec![Mat4::IDENTITY; count];
    let mut computed = vec![false; count];
    let neutral = ClientVehicleRecord::default();

    for idx in 0..count {
        compute_bone_recursive(
            idx,
            mesh,
            roles,
            &neutral,
            0.,
            &mut raw_mats,
            &mut computed,
            0,
        );
    }

    let pivot = roles
        .turret_yaw_bone
        .and_then(|i| {
            mesh.bones
                .get(i)
                .map(|b| raw_mats[i].transform_point3(b.pivot_m))
        })
        .unwrap_or(Vec3::ZERO);
    let recenter = Mat4::from_translation(-pivot);

    let mut out = vec![Mat4::ZERO; count];
    for idx in 0..count {
        if roles.turret_subtree.get(idx).copied().unwrap_or(false) {
            out[idx] = recenter * raw_mats[idx];
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn compute_bone_recursive(
    idx: usize,
    mesh: &BakedGeoMesh,
    roles: &VehicleBoneRoles,
    record: &ClientVehicleRecord,
    spin_deg: f32,
    world_mats: &mut [Mat4],
    computed: &mut [bool],
    depth: usize,
) -> Mat4 {
    if idx >= world_mats.len() || depth > 32 {
        return Mat4::IDENTITY;
    }
    if computed[idx] {
        return world_mats[idx];
    }
    let Some(bone) = mesh.bones.get(idx) else {
        return Mat4::IDENTITY;
    };

    let parent_mat = match bone.parent {
        Some(p) if p < world_mats.len() && p != idx => compute_bone_recursive(
            p,
            mesh,
            roles,
            record,
            spin_deg,
            world_mats,
            computed,
            depth + 1,
        ),
        _ => Mat4::IDENTITY,
    };

    let u_per_m = mesh.units_per_meter.max(1.0);
    let mut anim_rot = Quat::IDENTITY;
    let mut offset_m = Vec3::ZERO;
    let mut recoil_z_m = 0.0_f32;
    let mut post_rot = Quat::IDENTITY;

    if roles.turret_yaw_bone == Some(idx) {
        anim_rot = Quat::from_rotation_y(record.smooth_turret_yaw_rad());
    } else if roles.turret_pitch_bone == Some(idx) {
        anim_rot = Quat::from_rotation_x(record.smooth_turret_pitch_rad());
    } else if roles.rcws_yaw_bone == Some(idx) {
        anim_rot = Quat::from_rotation_y(record.smooth_rcws_yaw_rad());
    } else if roles.rcws_pitch_bone == Some(idx) {
        anim_rot = Quat::from_rotation_x(record.smooth_rcws_pitch_rad());
        recoil_z_m = evaluate_recoil_curve(record.rcws_recoil_elapsed_s, 0.6, 0.04, 0.12) / u_per_m;
    }

    if roles.recoil_barrel_bone == Some(idx) {
        recoil_z_m +=
            evaluate_recoil_curve(record.main_recoil_elapsed_s, 5.5, 0.06, 0.65) / u_per_m;
    }

    if roles.steering_wheel_bone == Some(idx) {
        post_rot = Quat::from_rotation_z(-spin_deg.to_radians());
    } else if record.cab_doors_open && roles.door_left_bone == Some(idx) {
        anim_rot = Quat::from_rotation_y(-65.0_f32.to_radians());
    } else if record.cab_doors_open && roles.door_right_bone == Some(idx) {
        anim_rot = Quat::from_rotation_y(65.0_f32.to_radians());
    }

    // Tracked running gear animation (left & right).
    for (side_roles, track_dist, offsets) in [
        (
            roles.tracks_left.as_ref(),
            record.smooth_left_track_distance(),
            record.smooth_left_wheel_offsets(),
        ),
        (
            roles.tracks_right.as_ref(),
            record.smooth_right_track_distance(),
            record.smooth_right_wheel_offsets(),
        ),
    ] {
        let Some(tr) = side_roles else {
            continue;
        };
        if tr.idler_bone == Some(idx) {
            anim_rot = Quat::from_rotation_x(-track_dist / tr.idler_radius.max(0.1));
        } else if tr.sprocket_bone == Some(idx) {
            anim_rot = Quat::from_rotation_x(-track_dist / tr.sprocket_radius.max(0.1));
        } else if let Some(w_idx) = tr.roadwheel_bones.iter().position(|&b| b == idx) {
            let off_u = offsets
                .get(w_idx)
                .copied()
                .unwrap_or(0.0)
                .clamp(-tr.travel_down, tr.travel_up);
            offset_m.y += off_u / u_per_m;
            anim_rot = Quat::from_rotation_x(-track_dist / tr.roadwheel_radius.max(0.1));
        }
    }

    // Wheeled running gear animation (steer Y before spin X).
    if let Some(wb) = roles.wheeled.iter().find(|w| w.bone_idx == idx) {
        let (track_dist, offsets) = if wb.is_left {
            (
                record.smooth_left_track_distance(),
                record.smooth_left_wheel_offsets(),
            )
        } else {
            (
                record.smooth_right_track_distance(),
                record.smooth_right_wheel_offsets(),
            )
        };
        let off_u = offsets
            .get(wb.axle_index)
            .copied()
            .unwrap_or(0.0)
            .clamp(-wb.travel_down, wb.travel_up);
        offset_m.y += off_u / u_per_m;
        let steer_y = if wb.steerable {
            Quat::from_rotation_y(-record.smooth_steer_angle_rad())
        } else {
            Quat::IDENTITY
        };
        let spin_x = Quat::from_rotation_x(-track_dist / wb.radius_u.max(0.1));
        anim_rot = steer_y * spin_x;
    }

    let local_rot = anim_rot * bone.rest_rot * post_rot;
    let pivot = bone.pivot_m;
    let local_mat = Mat4::from_translation(pivot + offset_m)
        * Mat4::from_quat(local_rot)
        * Mat4::from_translation(-pivot + Vec3::new(0.0, 0.0, recoil_z_m));

    let result = parent_mat * local_mat;
    world_mats[idx] = result;
    computed[idx] = true;
    result
}

/// Builds the vehicle's hull-to-section-relative transform matrix matching `VehicleChassisState::rotation()`.
pub fn vehicle_hull_matrix(record: &ClientVehicleRecord, camera_section: [i32; 3]) -> Mat4 {
    let pos = record.smooth_pos();
    let rel_pos = Vec3::new(
        (pos[0] - f64::from(camera_section[0]) * 16.0) as f32,
        (pos[1] - f64::from(camera_section[1]) * 16.0) as f32,
        (pos[2] - f64::from(camera_section[2]) * 16.0) as f32,
    );
    let hull_rot = record.smooth_hull_quat();
    Mat4::from_rotation_translation(hull_rot, rel_pos)
}

#[allow(clippy::too_many_arguments)]
fn emit_cube(
    bone: &GeoBone,
    cube: &GeoCube,
    scale: f32,
    tex_w: f32,
    tex_h: f32,
    bone_idx: u32,
    deco_bit: i32,
    heat: f32,
    vertices: &mut Vec<GeoVertex>,
    indices: &mut Vec<u32>,
) {
    let inflate = if cube.inflate.is_finite() {
        cube.inflate
    } else {
        0.0
    };
    // Bedrock geo X axis is mirrored relative to right-handed +X right, -Z forward.
    let min_x = -(cube.origin[0] + cube.size[0] + inflate) * scale;
    let max_x = -(cube.origin[0] - inflate) * scale;
    let min_y = (cube.origin[1] - inflate) * scale;
    let max_y = (cube.origin[1] + cube.size[1] + inflate) * scale;
    let min_z = (cube.origin[2] - inflate) * scale;
    let max_z = (cube.origin[2] + cube.size[2] + inflate) * scale;

    let cube_rot = mirror_x_quat(cube.rotation_quat());
    let bone_pivot = Vec3::new(
        -bone.pivot[0] * scale,
        bone.pivot[1] * scale,
        bone.pivot[2] * scale,
    );
    let cube_pivot = cube.pivot.map_or(bone_pivot, |p| {
        Vec3::new(-p[0] * scale, p[1] * scale, p[2] * scale)
    });
    let cube_xform = if cube.rotation.is_some() {
        Mat4::from_translation(cube_pivot)
            * Mat4::from_quat(cube_rot)
            * Mat4::from_translation(-cube_pivot)
    } else {
        Mat4::IDENTITY
    };

    // 8 corners
    let p000 = Vec3::new(min_x, min_y, min_z);
    let p100 = Vec3::new(max_x, min_y, min_z);
    let p010 = Vec3::new(min_x, max_y, min_z);
    let p110 = Vec3::new(max_x, max_y, min_z);
    let p001 = Vec3::new(min_x, min_y, max_z);
    let p101 = Vec3::new(max_x, min_y, max_z);
    let p011 = Vec3::new(min_x, max_y, max_z);
    let p111 = Vec3::new(max_x, max_y, max_z);

    // 6 faces matching Bedrock/GeckoLib face names after X-mirror:
    // Bedrock +X ("east") mirrors to local -X, Bedrock -X ("west") mirrors to local +X,
    // wait: in Bedrock geo origin=[ox,oy,oz], min_x = -(ox+sx) is Bedrock +X ("east")?
    // Check: Blockbench/GeckoLib convention (GeoCubeBuilder.java):
    //   X is negated from geo -> MC world, so MC -X is geo +X = "west" face in Bedrock UV,
    //   and MC +X is geo -X = "east" face in Bedrock UV!
    // Corner order per face: [top-left, top-right, bottom-right, bottom-left] when viewed from outside
    // so CCW outward triangle indices are [0, 3, 2, 0, 2, 1].
    let faces: [(&str, [Vec3; 4], Vec3); 6] = [
        ("north", [p110, p010, p000, p100], Vec3::NEG_Z),
        ("south", [p011, p111, p101, p001], Vec3::Z),
        ("west", [p010, p011, p001, p000], Vec3::NEG_X),
        ("east", [p111, p110, p100, p101], Vec3::X),
        ("up", [p010, p110, p111, p011], Vec3::Y),
        ("down", [p001, p101, p100, p000], Vec3::NEG_Y),
    ];
    let is_per_face = matches!(cube.uv.as_ref(), Some(GeoUv::Faces(_)));

    for (face_name, corners, normal) in faces {
        let Some([u0, v0, u1, v1]) = resolve_face_uv(cube, face_name, tex_w, tex_h) else {
            continue;
        };
        let base_idx = vertices.len() as u32;
        let transformed_normal = (cube_rot * normal).normalize_or_zero();
        // Bedrock/GeckoLib per-face "up" and "down" UVs are stored rotated 180 deg relative to [p010,p110,p111,p011].
        let uvs = if is_per_face && matches!(face_name, "up" | "down") {
            [[u1, v1], [u0, v1], [u0, v0], [u1, v0]]
        } else {
            [[u0, v0], [u1, v0], [u1, v1], [u0, v1]]
        };
        for (corner, uv) in corners.into_iter().zip(uvs) {
            let p = cube_xform.transform_point3(corner);
            vertices.push(GeoVertex {
                pos: [p.x, p.y, p.z],
                normal: [
                    transformed_normal.x,
                    transformed_normal.y,
                    transformed_normal.z,
                ],
                uv,
                bone_idx,
                deco_bit,
                heat,
                _pad: 0.0,
            });
        }
        // CCW outward winding for backface culling parity with WebGPU FrontFace::Ccw.
        indices.extend_from_slice(&[
            base_idx,
            base_idx + 3,
            base_idx + 2,
            base_idx,
            base_idx + 2,
            base_idx + 1,
        ]);
    }
}

fn resolve_face_uv(cube: &GeoCube, face_name: &str, tex_w: f32, tex_h: f32) -> Option<[f32; 4]> {
    match cube.uv.as_ref() {
        Some(GeoUv::Faces(map)) => {
            let face = map.get(face_name)?;
            let u0 = face.uv[0] / tex_w;
            let v0 = face.uv[1] / tex_h;
            let u1 = (face.uv[0] + face.uv_size[0]) / tex_w;
            let v1 = (face.uv[1] + face.uv_size[1]) / tex_h;
            Some([u0, v0, u1, v1])
        }
        Some(GeoUv::Box([u, v])) => {
            let u = *u;
            let v = *v;
            let dx = cube.size[0].abs();
            let dy = cube.size[1].abs();
            let dz = cube.size[2].abs();
            let (fu, fv, fw, fh) = match face_name {
                "north" => (u + dz, v + dz, dx, dy),
                "south" => (u + dz + dx + dz, v + dz, dx, dy),
                "east" => {
                    if cube.mirror {
                        (u + dz + dx, v + dz, dz, dy)
                    } else {
                        (u, v + dz, dz, dy)
                    }
                }
                "west" => {
                    if cube.mirror {
                        (u, v + dz, dz, dy)
                    } else {
                        (u + dz + dx, v + dz, dz, dy)
                    }
                }
                "up" => (u + dz, v, dx, dz),
                "down" => (u + dz + dx, v, dx, dz),
                _ => return None,
            };
            let (u0, u1) = if cube.mirror {
                ((fu + fw) / tex_w, fu / tex_w)
            } else {
                (fu / tex_w, (fu + fw) / tex_w)
            };
            Some([u0, fv / tex_h, u1, (fv + fh) / tex_h])
        }
        None => Some([0.0, 0.0, 1.0, 1.0]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn poly_fixture(polys: &str, normalized: bool) -> String {
        r#"{"format_version":"1.12.0","minecraft:geometry":[{"description":{
        "identifier":"geometry.t","texture_width":64,"texture_height":32},"bones":[
        {"name":"base","cubes":[{"origin":[0,0,0],"size":[1,1,1],"uv":[0,0]}]},
        {"name":"leaf","parent":"base","poly_mesh":{
        "normalized_uvs":NORM,"positions":[[2,0,0],[4,0,0],[4,2,0],[2,2,0]],
        "normals":[[0,0,1],[0,0,1],[0,0,1],[0,0,1]],
        "uvs":[[0.25,0.75],[32,16],[32,0],[0,0]],"polys":POLYS}}]}]}"#
            .replace("NORM", &normalized.to_string())
            .replace("POLYS", polys)
    }

    #[test]
    fn poly_mesh_bakes_mixed_geometry_with_split_indices_and_mirrored_winding() {
        let json = poly_fixture("[[[0,0,1],[1,0,2],[2,0,3],[3,0,0]]]", false);
        let mesh = bake_geo_model(&sector0_data::geo::parse_geo_json(&json).unwrap(), 2.);
        assert_eq!(mesh.indices.len(), 36 + 6);
        let v = mesh
            .vertices
            .iter()
            .find(|v| v.bone_idx == 1 && v.pos == [-1., 0., 0.])
            .unwrap();
        assert_eq!(v.uv, [0.5, 0.5]);
        assert_eq!(v.deco_bit, -1);
        for tri in mesh.indices[36..].as_chunks::<3>().0 {
            let point = |n: usize| Vec3::from_array(mesh.vertices[tri[n] as usize].pos);
            assert!((point(1) - point(0)).cross(point(2) - point(0)).z > 0.);
        }
    }

    #[test]
    fn poly_mesh_normalized_uv_triangle_and_padded_triangle() {
        for faces in [
            "[[[0,0,0],[1,0,1],[2,0,2]]]",
            "[[[0,0,0],[1,0,1],[2,0,2],[2,0,2]]]",
        ] {
            let json = poly_fixture(faces, true);
            let mesh = bake_geo_model(&sector0_data::geo::parse_geo_json(&json).unwrap(), 16.);
            assert_eq!(mesh.indices.len(), 39);
            assert!(
                mesh.vertices
                    .iter()
                    .any(|v| v.bone_idx == 1 && v.uv == [0.25, 0.25])
            );
        }
    }

    #[test]
    fn poly_mesh_rejects_bad_indices_and_lists() {
        for bad in [
            "[[[4,0,0],[1,0,0],[2,0,2]]]",
            "[[[1,4,0],[0,0,0],[2,0,2]]]",
            "[[[1,0,4],[0,0,0],[2,0,2]]]",
            "[[[0,0,0]]]",
            r#""tri_list""#,
        ] {
            assert!(
                sector0_data::geo::parse_geo_json(&poly_fixture(bad, true)).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn poly_mesh_supports_unindexed_quad_list() {
        let json = poly_fixture(r#""quad_list""#, true);
        let mesh = bake_geo_model(&sector0_data::geo::parse_geo_json(&json).unwrap(), 16.);
        assert_eq!(mesh.indices.len(), 42);
    }

    #[test]
    fn bakes_real_abrams_geo_json_with_finite_geometry_and_turret_bones() {
        let workspace_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..");
        let geo_path = workspace_root
            .join("assets")
            .join("vehicles")
            .join("m1a2_sepv3_abrams")
            .join("m1a2_sepv3_abrams.geo.json");
        let spec_path = workspace_root
            .join("assets")
            .join("vehicles")
            .join("m1a2_sepv3_abrams")
            .join("m1a2_sepv3_abrams.sector0.json");

        let geo_raw = std::fs::read_to_string(&geo_path).expect("read abrams geo.json");
        let model = sector0_data::geo::parse_geo_json(&geo_raw).expect("parse abrams geo.json");
        let spec_raw = std::fs::read_to_string(&spec_path).expect("read abrams spec");
        let spec: VehicleSpec = serde_json::from_str(&spec_raw).expect("parse abrams spec");

        let baked = bake_geo_model(&model, spec.units_per_meter);
        assert!(
            baked.vertices.len() > 1000,
            "abrams should have >1000 vertices, got {}",
            baked.vertices.len()
        );
        assert_eq!(baked.indices.len() % 3, 0);
        for v in &baked.vertices {
            assert!(v.pos.iter().all(|c| c.is_finite()));
            assert!(v.normal.iter().all(|c| c.is_finite()));
            assert!(v.uv.iter().all(|c| c.is_finite()));
        }

        let roles = resolve_vehicle_bone_roles(&baked, Some(&spec));
        assert!(
            roles.turret_yaw_bone.is_some(),
            "turret bone should resolve"
        );
        assert!(
            roles.turret_pitch_bone.is_some(),
            "gun_mantlet bone should resolve"
        );

        let rec = ClientVehicleRecord {
            vehicle_id: 1,
            spec_id: spec.id.clone(),
            pos: [0.0, 64.0, 0.0],
            turret_yaw_rad: 1.0,
            turret_pitch_rad: 0.2,
            last_tick: 1,
            ..ClientVehicleRecord::default()
        };
        let mats = evaluate_bone_matrices(&baked, &roles, &rec);
        let turret_idx = roles.turret_yaw_bone.expect("turret idx");
        assert_ne!(
            mats[turret_idx],
            Mat4::IDENTITY,
            "rotated turret bone matrix should differ from identity"
        );

        // Verify recoil peak, roadwheel spin/offset, and detached turret collapse.
        assert!(evaluate_recoil_curve(0.06, 5.5, 0.06, 0.65) > 5.0);
        assert_eq!(evaluate_recoil_curve(1.0, 5.5, 0.06, 0.65), 0.0);

        let mut detached_rec = rec.clone();
        detached_rec.flags |= sector0_protocol::messages::FLAG_TURRET_DETACHED;
        let det_mats = evaluate_bone_matrices(&baked, &roles, &detached_rec);
        assert_eq!(
            det_mats[turret_idx],
            Mat4::ZERO,
            "detached turret subtree should collapse on hull"
        );
        let td_only = evaluate_detached_turret_matrices(&baked, &roles);
        assert_ne!(td_only[turret_idx], Mat4::ZERO);
        // Verify hull ancestor is strictly zeroed and child bone is NOT double-recentered.
        if let Some(hull_idx) = baked.bone_by_name.get("hull").copied() {
            assert_eq!(td_only[hull_idx], Mat4::ZERO);
        }
        let pitch_idx = roles.turret_pitch_bone.expect("pitch idx");
        assert_ne!(td_only[pitch_idx], Mat4::ZERO);
        let td_trans = td_only[pitch_idx].w_axis.truncate();
        assert!(
            td_trans.length() < 3.0,
            "detached turret child bone translation {td_trans:?} looks double-recentered"
        );
    }

    #[test]
    fn cube_faces_emit_outward_ccw_triangles_and_correct_east_west_normals() {
        let json = r#"{
            "format_version": "1.12.0",
            "minecraft:geometry": [{
                "description": {"identifier": "geometry.test", "texture_width": 64, "texture_height": 64},
                "bones": [{
                    "name": "root",
                    "pivot": [0, 0, 0],
                    "cubes": [{
                        "origin": [-4, 0, -4],
                        "size": [8, 8, 8],
                        "uv": {
                            "north": {"uv": [0, 0], "uv_size": [8, 8]},
                            "south": {"uv": [8, 0], "uv_size": [8, 8]},
                            "east":  {"uv": [16, 0], "uv_size": [8, 8]},
                            "west":  {"uv": [24, 0], "uv_size": [8, 8]},
                            "up":    {"uv": [32, 0], "uv_size": [8, 8]},
                            "down":  {"uv": [40, 0], "uv_size": [8, 8]}
                        }
                    }]
                }]
            }]
        }"#;
        let model = sector0_data::geo::parse_geo_json(json).expect("parse cube");
        let baked = bake_geo_model(&model, 16.0);
        assert_eq!(baked.indices.len(), 36);
        for tri in baked.indices.as_chunks::<3>().0 {
            let v0 = baked.vertices[tri[0] as usize];
            let v1 = baked.vertices[tri[1] as usize];
            let v2 = baked.vertices[tri[2] as usize];
            let p0 = Vec3::from_array(v0.pos);
            let p1 = Vec3::from_array(v1.pos);
            let p2 = Vec3::from_array(v2.pos);
            let n = Vec3::from_array(v0.normal);
            let geom_n = (p1 - p0).cross(p2 - p0);
            assert!(
                geom_n.dot(n) > 0.0,
                "triangle winding must be CCW outward for normal {n:?}, got cross {geom_n:?}"
            );
        }
        // Check east (+X) received east UV (u in [16/64..24/64]) and west (-X) received west UV ([24/64..32/64]).
        let east_v = baked
            .vertices
            .iter()
            .find(|v| v.normal[0] > 0.5)
            .expect("east face");
        assert!(east_v.uv[0] >= 16.0 / 64.0 - 1e-4 && east_v.uv[0] <= 24.0 / 64.0 + 1e-4);
        let west_v = baked
            .vertices
            .iter()
            .find(|v| v.normal[0] < -0.5)
            .expect("west face");
        assert!(west_v.uv[0] >= 24.0 / 64.0 - 1e-4 && west_v.uv[0] <= 32.0 / 64.0 + 1e-4);
    }
}

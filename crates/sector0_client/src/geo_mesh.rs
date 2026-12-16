use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use glam::{EulerRot, Mat4, Quat, Vec3};
use sector0_data::armor::ArmorMaterial;
use sector0_data::geo::{GeoBone, GeoCorner, GeoCube, GeoModel, GeoPolyMesh, GeoPolys, GeoUv};
use sector0_data::vehicle::{PodReloadMode, TrackSideDef, VehicleSpec};
use sector0_protocol::messages::{
    EXT_FLAG_POD_RELOADING, FLAG_BARREL_RUPTURED, UAV_FLAG_RATO_ATTACHED,
};
use sector0_vehicle_physics::tracks::{
    TrackLinkPose, compute_rest_track_len, solve_broken_track_links_into, solve_track_links_into,
    track_link_count,
};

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
    pub belt_bone_to_hide: Option<usize>,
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
pub enum RunningGearBone {
    #[default]
    None,
    TrackIdler {
        left: bool,
        radius: f32,
    },
    TrackSprocket {
        left: bool,
        radius: f32,
    },
    TrackRoadwheel {
        left: bool,
        wheel_idx: usize,
        radius: f32,
        travel_up: f32,
        travel_down: f32,
    },
    Wheeled {
        is_left: bool,
        axle_index: usize,
        radius_u: f32,
        steerable: bool,
        travel_up: f32,
        travel_down: f32,
    },
}

#[derive(Clone, Debug)]
pub struct DeployBoneRole {
    pub bone_idx: usize,
    pub deployed_rotation_deg: [f32; 3],
    pub deployed_offset_u: [f32; 3],
    pub phase_start: f32,
    pub phase_end: f32,
    pub skip_pitch_x: bool,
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
    /// Precomputed O(1) running-gear role per bone index.
    pub running_gear: Vec<RunningGearBone>,
    /// Keyframed deploy bones (spade, outriggers, cab shields) driven by `deploy_progress`.
    pub deploy_bones: Vec<DeployBoneRole>,
    pub pod_reload_mode: PodReloadMode,
    pub pod_crane_bone: Option<usize>,
    pub pod_box_bone: Option<usize>,
    /// True for `turret_yaw_bone` and all its descendants (hidden on hull when detached).
    pub turret_subtree: Vec<bool>,
    /// True for static `belt_bone_to_hide` bones and descendants (hidden when animated track links render).
    pub belt_subtree: Vec<bool>,
    /// `(era_bit, bone_idx)` pairs mapping `VehicleStateMsg::era_depleted_mask` bits to ERA brick bones.
    pub era_bones: Vec<(u8, usize)>,
    /// Outer barrel tip bone collapsed when `FLAG_BARREL_RUPTURED` is set.
    pub barrel_rupture_tip_bone: Option<usize>,
}

/// Static baked track-link mesh (left + right sides combined into one GPU draw call) whose
/// `bone_idx` indexes into per-frame link transforms solved by `sector0_vehicle_physics::tracks`.
#[derive(Clone, Debug)]
pub struct BakedTrackLinksMesh {
    pub vertices: Vec<GeoVertex>,
    pub indices: Vec<u32>,
    pub left_count: usize,
    pub right_count: usize,
    pub left_rest_len: f32,
    pub right_rest_len: f32,
    pub left_def: Option<TrackSideDef>,
    pub right_def: Option<TrackSideDef>,
    pub units_per_meter: f32,
}

fn emit_track_link_cube(
    half: Vec3,
    uv_rect: [f32; 4],
    bone_idx: u32,
    vertices: &mut Vec<GeoVertex>,
    indices: &mut Vec<u32>,
) {
    let [u0, v0, u1, v1] = uv_rect;
    let p000 = Vec3::new(-half.x, -half.y, -half.z);
    let p100 = Vec3::new(half.x, -half.y, -half.z);
    let p010 = Vec3::new(-half.x, half.y, -half.z);
    let p110 = Vec3::new(half.x, half.y, -half.z);
    let p001 = Vec3::new(-half.x, -half.y, half.z);
    let p101 = Vec3::new(half.x, -half.y, half.z);
    let p011 = Vec3::new(-half.x, half.y, half.z);
    let p111 = Vec3::new(half.x, half.y, half.z);

    let faces: [([Vec3; 4], Vec3); 6] = [
        ([p110, p010, p000, p100], Vec3::NEG_Z),
        ([p011, p111, p101, p001], Vec3::Z),
        ([p010, p011, p001, p000], Vec3::NEG_X),
        ([p111, p110, p100, p101], Vec3::X),
        ([p010, p110, p111, p011], Vec3::Y),
        ([p001, p101, p100, p000], Vec3::NEG_Y),
    ];
    let uvs = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
    for (corners, normal) in faces {
        let base = vertices.len() as u32;
        for (p, uv) in corners.into_iter().zip(uvs) {
            vertices.push(GeoVertex {
                pos: p.to_array(),
                normal: normal.to_array(),
                uv,
                bone_idx,
                deco_bit: -1,
                heat: 0.64,
                _pad: 0.0,
            });
        }
        indices.extend_from_slice(&[base, base + 3, base + 2, base, base + 2, base + 1]);
    }
}

/// Bakes all instanced pixel track links for a tracked vehicle into a single GPU-skinned mesh.
pub fn bake_track_links_mesh(
    spec: &VehicleSpec,
    tex_w: f32,
    tex_h: f32,
) -> Option<BakedTrackLinksMesh> {
    let left_def = spec.tracks_left.clone();
    let right_def = spec.tracks_right.clone();
    if left_def.is_none() && right_def.is_none() {
        return None;
    }
    let upm = if spec.units_per_meter.is_finite() && spec.units_per_meter > 0.0 {
        spec.units_per_meter
    } else {
        16.0
    };
    let inv_u = 1.0 / upm;
    let tw = tex_w.max(1.0);
    let th = tex_h.max(1.0);

    let left_rest_len = left_def.as_ref().map_or(0.0, compute_rest_track_len);
    let right_rest_len = right_def.as_ref().map_or(0.0, compute_rest_track_len);
    let left_count = left_def
        .as_ref()
        .map_or(0, |s| track_link_count(s, left_rest_len));
    let right_count = right_def
        .as_ref()
        .map_or(0, |s| track_link_count(s, right_rest_len));
    let total_links = left_count + right_count;
    if total_links == 0 {
        return None;
    }

    let mut vertices = Vec::with_capacity(total_links * 24);
    let mut indices = Vec::with_capacity(total_links * 36);
    let mut bone_cursor = 0_u32;

    let mut emit_side = |side: &TrackSideDef, count: usize| {
        let half = Vec3::new(
            (side.link.size[0].abs().max(0.2) * 0.5) * inv_u,
            (side.link.size[1].abs().max(0.1) * 0.5) * inv_u,
            (side.link.size[2].abs().max(0.2) * 0.5) * inv_u,
        );
        let u0 = side.link.uv_origin[0] / tw;
        let v0 = side.link.uv_origin[1] / th;
        let uw = side.link.uv_size[0].max(1.0) / tw;
        let vh = side.link.uv_size[1].max(1.0) / th;
        let uv_rect = [u0, v0, u0 + uw, v0 + vh];
        for _ in 0..count {
            emit_track_link_cube(half, uv_rect, bone_cursor, &mut vertices, &mut indices);
            bone_cursor += 1;
        }
    };
    if let Some(side) = left_def.as_ref()
        && left_count > 0
    {
        emit_side(side, left_count);
    }
    if let Some(side) = right_def.as_ref()
        && right_count > 0
    {
        emit_side(side, right_count);
    }

    Some(BakedTrackLinksMesh {
        vertices,
        indices,
        left_count,
        right_count,
        left_rest_len,
        right_rest_len,
        left_def,
        right_def,
        units_per_meter: upm,
    })
}

/// Solves conforming (or severed) track link poses for a vehicle and appends `left_count + right_count`
/// model-space bone matrices to `out_bones`, reusing caller `pose_buf` to avoid heap churn.
pub fn write_track_link_matrices(
    links: &BakedTrackLinksMesh,
    record: &ClientVehicleRecord,
    pose_buf: &mut Vec<TrackLinkPose>,
    out_bones: &mut Vec<[[f32; 4]; 4]>,
) {
    let inv_u = 1.0 / links.units_per_meter.max(1.0);
    let zero = Mat4::ZERO.to_cols_array_2d();
    out_bones.reserve(links.left_count + links.right_count);

    let mut push_side = |side_opt: Option<&TrackSideDef>,
                         count: usize,
                         rest_len: f32,
                         offsets: &[f32],
                         travel: f32,
                         broken: bool| {
        if count == 0 {
            return;
        }
        pose_buf.clear();
        if let Some(side) = side_opt {
            if broken {
                solve_broken_track_links_into(side, offsets, pose_buf);
            } else {
                solve_track_links_into(side, offsets, travel, rest_len, pose_buf);
            }
        }
        let written = pose_buf.len().min(count);
        for lp in pose_buf.iter().take(written) {
            let pos = Vec3::new(
                -lp.local_pos.x * inv_u,
                lp.local_pos.y * inv_u,
                lp.local_pos.z * inv_u,
            );
            let rot = Quat::from_rotation_x(lp.pitch_rad);
            out_bones.push(Mat4::from_rotation_translation(rot, pos).to_cols_array_2d());
        }
        for _ in written..count {
            out_bones.push(zero);
        }
    };

    push_side(
        links.left_def.as_ref(),
        links.left_count,
        links.left_rest_len,
        record.smooth_left_wheel_offsets(),
        record.smooth_left_track_distance(),
        record.is_module_destroyed("left_track"),
    );
    push_side(
        links.right_def.as_ref(),
        links.right_count,
        links.right_rest_len,
        record.smooth_right_wheel_offsets(),
        record.smooth_right_track_distance(),
        record.is_module_destroyed("right_track"),
    );
}

const ERA_SYNTHETIC_BONE_PREFIX: &str = "__era_bit_";
const BARREL_RUPTURE_TIP_BONE: &str = "__barrel_rupture_tip";

fn is_era_bone_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "era"
        || lower.starts_with("era_")
        || lower.ends_with("_era")
        || lower.contains("_era_")
}

/// Converts a Bedrock `.geo.json` model into a static GPU vertex/index buffer with bone indices.
/// Coordinates follow Sector-0 convention (`16 u = 1 m`, forward `-Z`, right `+X`, up `+Y`).
pub fn bake_geo_model(model: &GeoModel, units_per_meter: f32) -> BakedGeoMesh {
    bake_vehicle_geo_model(model, None, units_per_meter)
}

/// Converts a Bedrock `.geo.json` model into a GPU mesh, optionally splitting ERA brick cubes and
/// outer barrel tip cubes into synthetic child bones driven by `era_depleted_mask` and
/// `FLAG_BARREL_RUPTURED`.
pub fn bake_vehicle_geo_model(
    model: &GeoModel,
    spec: Option<&VehicleSpec>,
    units_per_meter: f32,
) -> BakedGeoMesh {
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

    let mut bones: Vec<BakedBone> = model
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

    let mut cube_bone_overrides: HashMap<(usize, usize), u32> = HashMap::new();
    if let Some(spec) = spec {
        // Assign each ERA armor plate's visual brick cubes to a synthetic child bone `__era_bit_{i}`
        // so depleting bit `i` in `era_depleted_mask` collapses only those bricks without hiding base armor.
        let mut era_bit = 0_u8;
        for plate in &spec.armor_plates {
            if plate.material != ArmorMaterial::Era || plate.era_charges == 0 {
                continue;
            }
            let bit = era_bit;
            era_bit = era_bit.saturating_add(1);
            if bit >= 32 || bones.len() >= MAX_VEHICLE_BONES {
                continue;
            }
            let Some(&parent_idx) = bone_by_name.get(&plate.parent_bone) else {
                continue;
            };
            let Some(parent_bone) = model.bones.get(parent_idx) else {
                continue;
            };
            let inv_rot = plate.local_rotation_quat().inverse();
            let plate_center = Vec3::from_array(plate.center);
            let margin = 0.35_f32;
            let mut matched: Vec<usize> = Vec::new();
            for (cube_idx, cube) in parent_bone.cubes.iter().enumerate() {
                if cube_bone_overrides.contains_key(&(parent_idx, cube_idx)) {
                    continue;
                }
                let center_u = Vec3::new(
                    cube.origin[0] + cube.size[0] * 0.5,
                    cube.origin[1] + cube.size[1] * 0.5,
                    cube.origin[2] + cube.size[2] * 0.5,
                );
                let local = inv_rot * (center_u - plate_center);
                if local.x.abs() <= plate.half_extents[0] + margin
                    && local.y.abs() <= plate.half_extents[1] + margin
                    && local.z.abs() <= plate.half_extents[2] + margin
                {
                    matched.push(cube_idx);
                }
            }
            // Never consume every cube of a structural parent bone (e.g. base cheek/skirt slab).
            if matched.len() == parent_bone.cubes.len()
                && parent_bone.cubes.len() > 1
                && !is_era_bone_name(&parent_bone.name)
                && let Some((largest_pos, _)) = matched.iter().enumerate().max_by(|(_, a), (_, b)| {
                    let vol = |idx: usize| {
                        parent_bone
                            .cubes
                            .get(idx)
                            .map_or(0.0, |c| (c.size[0] * c.size[1] * c.size[2]).abs())
                    };
                    vol(**a).total_cmp(&vol(**b))
                })
            {
                matched.swap_remove(largest_pos);
            }
            if matched.is_empty() {
                continue;
            }
            let synth_idx = bones.len();
            let synth_name = format!("{ERA_SYNTHETIC_BONE_PREFIX}{bit}");
            bones.push(BakedBone {
                name: synth_name.clone(),
                parent: Some(parent_idx),
                pivot_m: Vec3::ZERO,
                rest_rot: Quat::IDENTITY,
            });
            bone_by_name.insert(synth_name, synth_idx);
            for cube_idx in matched {
                cube_bone_overrides.insert((parent_idx, cube_idx), synth_idx as u32);
            }
        }

        // Split outer front barrel cubes into `__barrel_rupture_tip` so `FLAG_BARREL_RUPTURED`
        // visibly blows off the outer tube/muzzle while leaving the breech stub & bore evacuator.
        if bones.len() < MAX_VEHICLE_BONES
            && let Some(barrel_idx) = bone_by_name.get("barrel").copied().or_else(|| {
                spec.weapons
                    .iter()
                    .find(|w| w.role.has_barrel_recoil())
                    .and_then(|w| bone_by_name.get(&w.parent_bone).copied())
            })
            && let Some(barrel_bone) = model.bones.get(barrel_idx)
            && barrel_bone.cubes.len() >= 2
        {
            let mut min_z = f32::INFINITY;
            for cube in &barrel_bone.cubes {
                min_z = min_z.min(cube.origin[2]);
            }
            let pivot_z = barrel_bone.pivot[2];
            if min_z.is_finite() && pivot_z - min_z > 8.0 {
                let split_z = min_z + (pivot_z - min_z) * 0.40;
                let tip_cubes: Vec<usize> = barrel_bone
                    .cubes
                    .iter()
                    .enumerate()
                    .filter(|(cube_idx, cube)| {
                        !cube_bone_overrides.contains_key(&(barrel_idx, *cube_idx))
                            && (cube.origin[2] + cube.size[2] * 0.5) < split_z
                    })
                    .map(|(cube_idx, _)| cube_idx)
                    .collect();
                if !tip_cubes.is_empty() && tip_cubes.len() < barrel_bone.cubes.len() {
                    let tip_idx = bones.len();
                    bones.push(BakedBone {
                        name: BARREL_RUPTURE_TIP_BONE.to_owned(),
                        parent: Some(barrel_idx),
                        pivot_m: Vec3::ZERO,
                        rest_rot: Quat::IDENTITY,
                    });
                    bone_by_name.insert(BARREL_RUPTURE_TIP_BONE.to_owned(), tip_idx);
                    for cube_idx in tip_cubes {
                        cube_bone_overrides.insert((barrel_idx, cube_idx), tip_idx as u32);
                    }
                }
            }
        }
    }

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
        for (cube_idx, cube) in bone.cubes.iter().enumerate() {
            let cube_bone_idx = cube_bone_overrides
                .get(&(bone_idx, cube_idx))
                .copied()
                .unwrap_or(clamped_bone_idx);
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
                cube_bone_idx,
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
        let mut running_gear = vec![RunningGearBone::None; mesh.bones.len()];
        let mut map_track = |ts: &sector0_data::vehicle::TrackSideDef, left: bool| {
            let idler_bone = find(&ts.idler_bone);
            let sprocket_bone = find(&ts.sprocket_bone);
            let idler_radius = ts.idler_radius.max(0.1);
            let sprocket_radius = ts.sprocket_radius.max(0.1);
            let roadwheel_radius = ts.roadwheel_radius.max(0.1);
            let travel_up = ts.suspension_travel_up.max(0.0);
            let travel_down = ts.suspension_travel_down.max(0.0);
            if let Some(b) = idler_bone {
                running_gear[b] = RunningGearBone::TrackIdler {
                    left,
                    radius: idler_radius,
                };
            }
            if let Some(b) = sprocket_bone {
                running_gear[b] = RunningGearBone::TrackSprocket {
                    left,
                    radius: sprocket_radius,
                };
            }
            let mut roadwheel_bones = Vec::with_capacity(ts.roadwheel_bones.len());
            for (wheel_idx, name) in ts.roadwheel_bones.iter().enumerate() {
                if let Some(b) = find(name) {
                    roadwheel_bones.push(b);
                    running_gear[b] = RunningGearBone::TrackRoadwheel {
                        left,
                        wheel_idx,
                        radius: roadwheel_radius,
                        travel_up,
                        travel_down,
                    };
                }
            }
            TrackedSideRoles {
                belt_bone_to_hide: find(&ts.belt_bone_to_hide),
                idler_bone,
                idler_radius,
                sprocket_bone,
                sprocket_radius,
                roadwheel_bones,
                roadwheel_radius,
                travel_up,
                travel_down,
            }
        };
        let tracks_left = spec.tracks_left.as_ref().map(|ts| map_track(ts, true));
        let tracks_right = spec.tracks_right.as_ref().map(|ts| map_track(ts, false));
        let wheeled: Vec<WheeledBoneRole> = spec
            .wheeled
            .as_ref()
            .map(|wc| {
                wc.wheels
                    .iter()
                    .filter_map(|w| {
                        find(&w.bone).map(|bone_idx| {
                            let role = WheeledBoneRole {
                                bone_idx,
                                is_left: w.side == sector0_data::vehicle::WheelSide::Left,
                                axle_index: usize::from(w.axle_index),
                                radius_u: w.radius_u.max(0.1),
                                steerable: w.steerable,
                                travel_up: w.suspension_travel_up.max(0.0),
                                travel_down: w.suspension_travel_down.max(0.0),
                            };
                            running_gear[bone_idx] = RunningGearBone::Wheeled {
                                is_left: role.is_left,
                                axle_index: role.axle_index,
                                radius_u: role.radius_u,
                                steerable: role.steerable,
                                travel_up: role.travel_up,
                                travel_down: role.travel_down,
                            };
                            role
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let deploy_bones: Vec<DeployBoneRole> = spec
            .deploy
            .as_ref()
            .map(|d| {
                d.animated_bones
                    .iter()
                    .filter_map(|anim| {
                        find(&anim.bone).map(|bone_idx| DeployBoneRole {
                            bone_idx,
                            deployed_rotation_deg: anim.deployed_rotation_deg,
                            deployed_offset_u: anim.deployed_offset_u,
                            phase_start: anim.phase_start,
                            phase_end: anim.phase_end,
                            skip_pitch_x: anim.bone == spec.turret.pitch_bone,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let pod_reload_def = spec
            .indirect_fire
            .as_ref()
            .and_then(|i| i.pod_reload.as_ref());
        let pod_reload_mode = pod_reload_def
            .map(|pr| pr.reload_mode)
            .unwrap_or(PodReloadMode::PerTube);
        let pod_crane_bone = pod_reload_def
            .filter(|pr| pr.reload_mode == PodReloadMode::PodSwap)
            .and_then(|pr| pr.crane_bone.as_deref())
            .and_then(find);
        let pod_box_bone = pod_reload_def
            .filter(|pr| pr.reload_mode == PodReloadMode::PodSwap && pod_crane_bone.is_some())
            .and_then(|pr| pr.pod_bone.as_deref())
            .and_then(find);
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
            tracks_left,
            tracks_right,
            wheeled,
            running_gear,
            deploy_bones,
            pod_reload_mode,
            pod_crane_bone,
            pod_box_bone,
            turret_subtree: vec![false; mesh.bones.len()],
            belt_subtree: vec![false; mesh.bones.len()],
            era_bones: Vec::new(),
            barrel_rupture_tip_bone: None,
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
            running_gear: vec![RunningGearBone::None; mesh.bones.len()],
            deploy_bones: Vec::new(),
            pod_reload_mode: PodReloadMode::PerTube,
            pod_crane_bone: None,
            pod_box_bone: None,
            turret_subtree: vec![false; mesh.bones.len()],
            belt_subtree: vec![false; mesh.bones.len()],
            era_bones: Vec::new(),
            barrel_rupture_tip_bone: None,
        }
    };

    // Collect synthetic `__era_bit_{i}` bones from `bake_vehicle_geo_model` first; if none were
    // synthesized (e.g. a custom model with dedicated authored `era_*` bones), map those sequentially.
    for (idx, bone) in mesh.bones.iter().enumerate() {
        if let Some(rest) = bone.name.strip_prefix(ERA_SYNTHETIC_BONE_PREFIX)
            && let Ok(bit) = rest.parse::<u8>()
            && bit < 32
        {
            roles.era_bones.push((bit, idx));
        }
    }
    if roles.era_bones.is_empty() {
        let mut next_bit = 0_u8;
        for (idx, bone) in mesh.bones.iter().enumerate() {
            if is_era_bone_name(&bone.name) && next_bit < 32 {
                roles.era_bones.push((next_bit, idx));
                next_bit = next_bit.saturating_add(1);
            }
        }
    }
    roles.barrel_rupture_tip_bone = find(BARREL_RUPTURE_TIP_BONE)
        .or_else(|| find("barrel_tip"))
        .or_else(|| find("muzzle_brake"));

    let mark_subtree = |root: usize, dst: &mut [bool]| {
        for (i, flag) in dst.iter_mut().enumerate().take(mesh.bones.len()) {
            let mut cur = Some(i);
            let mut hops = 0;
            while let Some(b) = cur {
                if b == root {
                    *flag = true;
                    break;
                }
                cur = mesh.bones.get(b).and_then(|bn| bn.parent);
                hops += 1;
                if hops > 32 {
                    break;
                }
            }
        }
    };
    if let Some(root) = roles.turret_yaw_bone {
        mark_subtree(root, &mut roles.turret_subtree);
    }
    if let Some(root) = roles.tracks_left.as_ref().and_then(|t| t.belt_bone_to_hide) {
        mark_subtree(root, &mut roles.belt_subtree);
    }
    if let Some(root) = roles.tracks_right.as_ref().and_then(|t| t.belt_bone_to_hide) {
        mark_subtree(root, &mut roles.belt_subtree);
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
    let mut world_mats = Vec::new();
    let mut computed = Vec::new();
    evaluate_steered_bone_matrices_into(
        mesh,
        roles,
        record,
        spin_deg,
        false,
        &mut world_mats,
        &mut computed,
    );
    world_mats
}

/// Allocation-reusing bone matrix evaluator supporting static track-belt hiding when animated
/// conforming track links are drawn in a dedicated companion batch.
#[allow(clippy::too_many_arguments)]
pub(crate) fn evaluate_steered_bone_matrices_into(
    mesh: &BakedGeoMesh,
    roles: &VehicleBoneRoles,
    record: &ClientVehicleRecord,
    spin_deg: f32,
    hide_static_belts: bool,
    world_mats: &mut Vec<Mat4>,
    computed: &mut Vec<bool>,
) {
    let count = mesh.bones.len().min(MAX_VEHICLE_BONES);
    world_mats.clear();
    world_mats.resize(count, Mat4::IDENTITY);
    computed.clear();
    computed.resize(count, false);
    let detached = record.is_turret_detached();

    for idx in 0..count {
        compute_bone_recursive(
            idx,
            mesh,
            roles,
            record,
            spin_deg,
            world_mats,
            computed,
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
    if hide_static_belts {
        for (idx, m) in world_mats.iter_mut().enumerate() {
            if roles.belt_subtree.get(idx).copied().unwrap_or(false) {
                *m = Mat4::ZERO;
            }
        }
    }
    if record.era_depleted_mask != 0 {
        for &(era_bit, bone_idx) in &roles.era_bones {
            if era_bit < 32
                && (record.era_depleted_mask & (1_u32 << era_bit)) != 0
                && let Some(m) = world_mats.get_mut(bone_idx)
            {
                *m = Mat4::ZERO;
            }
        }
    }
    if (record.flags & FLAG_BARREL_RUPTURED) != 0
        && let Some(tip_idx) = roles.barrel_rupture_tip_bone
        && let Some(m) = world_mats.get_mut(tip_idx)
    {
        *m = Mat4::ZERO;
    }
}

/// Transforms a `.geo.json`-space bone-local point (`local_pos_u`, unmirrored geo units) and
/// normal (`local_normal`, unmirrored geo space) through a live evaluated vehicle bone matrix
/// into `(world_pos, world_normal, world_forward)`.
#[must_use]
pub fn transform_geo_bone_local_to_world(
    mesh: &BakedGeoMesh,
    bone_mats: &[Mat4],
    hull_pos: glam::DVec3,
    hull_rot: Quat,
    bone_name: &str,
    local_pos_u: [f32; 3],
    local_normal: [f32; 3],
) -> Option<(glam::DVec3, Vec3, Vec3)> {
    let bone_idx = if bone_name.is_empty() {
        0
    } else {
        mesh.bone_by_name.get(bone_name).copied()?
    };
    let bone_mat = *bone_mats.get(bone_idx)?;
    if bone_mat == Mat4::ZERO {
        return None;
    }
    let inv_u = 1.0 / mesh.units_per_meter.max(1.0);
    let p_m = Vec3::new(
        -local_pos_u[0] * inv_u,
        local_pos_u[1] * inv_u,
        local_pos_u[2] * inv_u,
    );
    let n_m = Vec3::new(-local_normal[0], local_normal[1], local_normal[2]);
    let model_pos = bone_mat.transform_point3(p_m);
    let world_pos = hull_pos + (hull_rot * model_pos).as_dvec3();
    let world_normal = (hull_rot * bone_mat.transform_vector3(n_m)).normalize_or(Vec3::Y);
    let world_fwd = (hull_rot * bone_mat.transform_vector3(Vec3::NEG_Z)).normalize_or(Vec3::NEG_Z);
    if !world_pos.is_finite() || !world_normal.is_finite() || !world_fwd.is_finite() {
        return None;
    }
    Some((world_pos, world_normal, world_fwd))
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

    let mut barrel_scale = Vec3::ONE;
    if roles.recoil_barrel_bone == Some(idx) {
        recoil_z_m +=
            evaluate_recoil_curve(record.main_recoil_elapsed_s, 5.5, 0.06, 0.65) / u_per_m;
        if (record.flags & FLAG_BARREL_RUPTURED) != 0 {
            anim_rot *= Quat::from_rotation_x(-4.5_f32.to_radians());
            if roles.barrel_rupture_tip_bone.is_none() {
                barrel_scale = Vec3::new(1.0, 1.0, 0.55);
            }
        }
    }

    if roles.steering_wheel_bone == Some(idx) {
        post_rot = Quat::from_rotation_z(-spin_deg.to_radians());
    } else if roles.door_left_bone == Some(idx) {
        anim_rot = cab_door_rotation(
            record.left_door.smooth_angle_rad(record.state_interp_t),
            true,
        );
    } else if roles.door_right_bone == Some(idx) {
        anim_rot = cab_door_rotation(
            record.right_door.smooth_angle_rad(record.state_interp_t),
            false,
        );
    }

    // O(1) running-gear animation (tracked idler/sprocket/roadwheels + wheeled steer/spin).
    match roles.running_gear.get(idx) {
        Some(&RunningGearBone::TrackIdler { left, radius }) => {
            let track_dist = if left {
                record.smooth_left_track_distance()
            } else {
                record.smooth_right_track_distance()
            };
            anim_rot = Quat::from_rotation_x(-track_dist / radius.max(0.1));
        }
        Some(&RunningGearBone::TrackSprocket { left, radius }) => {
            let track_dist = if left {
                record.smooth_left_track_distance()
            } else {
                record.smooth_right_track_distance()
            };
            anim_rot = Quat::from_rotation_x(-track_dist / radius.max(0.1));
        }
        Some(&RunningGearBone::TrackRoadwheel {
            left,
            wheel_idx,
            radius,
            travel_up,
            travel_down,
        }) => {
            let (track_dist, offsets) = if left {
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
                .get(wheel_idx)
                .copied()
                .unwrap_or(0.0)
                .clamp(-travel_down, travel_up);
            offset_m.y += off_u / u_per_m;
            anim_rot = Quat::from_rotation_x(-track_dist / radius.max(0.1));
        }
        Some(&RunningGearBone::Wheeled {
            is_left,
            axle_index,
            radius_u,
            steerable,
            travel_up,
            travel_down,
        }) => {
            let (track_dist, offsets) = if is_left {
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
                .get(axle_index)
                .copied()
                .unwrap_or(0.0)
                .clamp(-travel_down, travel_up);
            offset_m.y += off_u / u_per_m;
            let steer_y = if steerable {
                Quat::from_rotation_y(-record.smooth_steer_angle_rad())
            } else {
                Quat::IDENTITY
            };
            let spin_x = Quat::from_rotation_x(-track_dist / radius_u.max(0.1));
            anim_rot = steer_y * spin_x;
        }
        Some(RunningGearBone::None) | None => {}
    }

    // Deploy bone animations (rear spades, hydraulic outriggers, cab blast shields) matching server armor_trace.
    if !roles.deploy_bones.is_empty() {
        let dp = record.smooth_deploy_progress();
        if dp > 1e-4 {
            for anim in &roles.deploy_bones {
                if anim.bone_idx != idx {
                    continue;
                }
                let span = (anim.phase_end - anim.phase_start).max(1e-4);
                let u = ((dp - anim.phase_start) / span).clamp(0.0, 1.0);
                let s = u * u * (3.0 - 2.0 * u);
                if s <= 1e-4 {
                    continue;
                }
                offset_m += Vec3::new(
                    -anim.deployed_offset_u[0] * s / u_per_m,
                    anim.deployed_offset_u[1] * s / u_per_m,
                    anim.deployed_offset_u[2] * s / u_per_m,
                );
                let rx_deg = if anim.skip_pitch_x {
                    0.0
                } else {
                    anim.deployed_rotation_deg[0]
                };
                let ry_deg = anim.deployed_rotation_deg[1];
                let rz_deg = anim.deployed_rotation_deg[2];
                if rx_deg.abs() > 1e-4 || ry_deg.abs() > 1e-4 || rz_deg.abs() > 1e-4 {
                    anim_rot *= Quat::from_euler(
                        EulerRot::YXZ,
                        (ry_deg * s).to_radians(),
                        (rx_deg * s).to_radians(),
                        (rz_deg * s).to_radians(),
                    );
                }
            }
        }
    }

    // M142 HIMARS pod-swap reload crane & pod lift (never lifts BM-21 Grad per-tube pack).
    if (record.ext_flags & EXT_FLAG_POD_RELOADING) != 0
        && roles.pod_reload_mode == PodReloadMode::PodSwap
        && roles.pod_crane_bone.is_some()
    {
        let p = record.smooth_pod_reload_progress().clamp(0.0, 1.0);
        let arch = (p * std::f32::consts::PI).sin();
        if roles.pod_crane_bone == Some(idx) {
            offset_m.y += (arch * 2.0) / u_per_m;
            anim_rot *= Quat::from_rotation_y((-12.0_f32 * arch).to_radians());
        } else if roles.pod_box_bone == Some(idx) {
            offset_m.y += (arch * 4.0) / u_per_m;
        }
    }

    let local_rot = anim_rot * bone.rest_rot * post_rot;
    let pivot = bone.pivot_m;
    let local_mat = Mat4::from_translation(pivot + offset_m)
        * Mat4::from_quat(local_rot)
        * Mat4::from_scale(barrel_scale)
        * Mat4::from_translation(-pivot + Vec3::new(0.0, 0.0, recoil_z_m));

    let result = parent_mat * local_mat;
    world_mats[idx] = result;
    computed[idx] = true;
    result
}

/// Converts an independent cab door opening angle (`0..=75°` in radians) into its
/// outward-swinging Y-axis bone rotation (`-angle` for left door, `+angle` for right door).
#[inline]
#[must_use]
pub(crate) fn cab_door_rotation(angle_rad: f32, is_left: bool) -> Quat {
    if !angle_rad.is_finite() || angle_rad.abs() <= 1e-4 {
        return Quat::IDENTITY;
    }
    let clamped = angle_rad.clamp(0.0, 80.0_f32.to_radians());
    Quat::from_rotation_y(if is_left { -clamped } else { clamped })
}

#[inline]
fn smoothstep01(x: f32) -> f32 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Static baked per-tube MLRS rocket geometry (loaded 8-sided warheads + metallic rear nozzles
/// on bones `0..tube_count`, empty dark recessed bores on bones `tube_count..2*tube_count`).
#[derive(Clone, Debug)]
pub struct BakedRocketTubesMesh {
    pub mesh: BakedGeoMesh,
    pub parent_bone_idx: usize,
    pub tube_count: usize,
    pub slide_dist_m: f32,
}

#[allow(clippy::too_many_arguments)]
fn emit_oct_frustum(
    cx: f32,
    cy: f32,
    z0: f32,
    r0: f32,
    z1: f32,
    r1: f32,
    uv: [f32; 2],
    bone_idx: u32,
    heat: f32,
    vertices: &mut Vec<GeoVertex>,
    indices: &mut Vec<u32>,
) {
    const SIDES: usize = 8;
    for k in 0..SIDES {
        let a_ang = (k as f32) * (std::f32::consts::TAU / SIDES as f32);
        let b_ang = ((k + 1) % SIDES) as f32 * (std::f32::consts::TAU / SIDES as f32);
        let (sa, ca) = a_ang.sin_cos();
        let (sb, cb) = b_ang.sin_cos();
        let a0 = Vec3::new(cx + r0 * ca, cy + r0 * sa, z0);
        let a1 = Vec3::new(cx + r0 * cb, cy + r0 * sb, z0);
        let b0 = Vec3::new(cx + r1 * ca, cy + r1 * sa, z1);
        let b1 = Vec3::new(cx + r1 * cb, cy + r1 * sb, z1);
        let normal = ((a1 - a0) + (b1 - b0))
            .cross(b0 - a0)
            .normalize_or_zero();
        let Ok(base) = u32::try_from(vertices.len()) else {
            return;
        };
        if base.checked_add(3).is_none() {
            return;
        }
        for p in [a0, a1, b1, b0] {
            vertices.push(GeoVertex {
                pos: p.to_array(),
                normal: normal.to_array(),
                uv,
                bone_idx,
                deco_bit: -1,
                heat,
                _pad: 0.0,
            });
        }
        indices.extend_from_slice(&[base, base + 1, base + 3, base + 1, base + 2, base + 3]);
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_oct_cap(
    cx: f32,
    cy: f32,
    z: f32,
    r: f32,
    facing_neg_z: bool,
    uv: [f32; 2],
    bone_idx: u32,
    heat: f32,
    vertices: &mut Vec<GeoVertex>,
    indices: &mut Vec<u32>,
) {
    const SIDES: usize = 8;
    let Ok(base) = u32::try_from(vertices.len()) else {
        return;
    };
    if base.checked_add(SIDES as u32).is_none() {
        return;
    }
    let normal = if facing_neg_z {
        Vec3::NEG_Z.to_array()
    } else {
        Vec3::Z.to_array()
    };
    vertices.push(GeoVertex {
        pos: [cx, cy, z],
        normal,
        uv,
        bone_idx,
        deco_bit: -1,
        heat,
        _pad: 0.0,
    });
    for k in 0..SIDES {
        let ang = (k as f32) * (std::f32::consts::TAU / SIDES as f32);
        let (s, c) = ang.sin_cos();
        vertices.push(GeoVertex {
            pos: [cx + r * c, cy + r * s, z],
            normal,
            uv,
            bone_idx,
            deco_bit: -1,
            heat,
            _pad: 0.0,
        });
    }
    for k in 0..SIDES as u32 {
        let i0 = base + 1 + k;
        let i1 = base + 1 + ((k + 1) % SIDES as u32);
        if facing_neg_z {
            indices.extend_from_slice(&[base, i1, i0]);
        } else {
            indices.extend_from_slice(&[base, i0, i1]);
        }
    }
}

/// Bakes all 40 (BM-21 Grad) or 6 (M142 HIMARS) MLRS rocket tubes into a single GPU-skinned mesh
/// attached to the `rocket_pod_grid` weapon's `parent_bone`.
pub fn bake_rocket_tubes_mesh(
    spec: &VehicleSpec,
    vehicle_mesh: &BakedGeoMesh,
) -> Option<BakedRocketTubesMesh> {
    let weapon = spec
        .weapons
        .iter()
        .find(|w| w.rocket_pod_grid.is_some())?;
    let grid = weapon.rocket_pod_grid.as_ref()?;
    let parent_bone_idx = *vehicle_mesh.bone_by_name.get(&weapon.parent_bone)?;
    let rows = usize::from(grid.rows);
    let cols = usize::from(grid.cols);
    let tube_count = rows.saturating_mul(cols).min(64);
    if tube_count == 0 {
        return None;
    }
    let upm = if spec.units_per_meter.is_finite() && spec.units_per_meter > 0.0 {
        spec.units_per_meter
    } else {
        16.0
    };
    let inv_u = 1.0 / upm;
    let rear_z_u = spec
        .indirect_fire
        .as_ref()
        .and_then(|i| i.backblast.as_ref())
        .map(|b| b.pos[2])
        .filter(|z| z.is_finite() && *z > grid.origin_u[2] + 4.0)
        .unwrap_or(grid.origin_u[2] + 44.0);

    let col_step = Vec3::from_array(grid.col_step_u).length();
    let row_step = Vec3::from_array(grid.row_step_u).length();
    let pitch_u = col_step.min(row_step).max(1.5);
    let r_bore_m = if pitch_u > 4.0 {
        (pitch_u * 0.27).min(2.10) * inv_u
    } else {
        (pitch_u * 0.37) * inv_u
    };
    let r_warhead_m = r_bore_m * 0.90;
    let nose_len_m = (r_warhead_m * 2.75).clamp(0.11, 0.28);
    let slide_dist_m = if pitch_u > 4.0 { 0.65 } else { 0.50 };

    // Four horizontal palette swatches in `rocket_tubes_palette_rgba()`:
    // [0] olive warhead body, [1] brass/steel fuze tip, [2] gunmetal nozzle, [3] near-black bore.
    const UV_WARHEAD_BODY: [f32; 2] = [0.125, 0.5];
    const UV_FUZE_TIP: [f32; 2] = [0.375, 0.5];
    const UV_NOZZLE: [f32; 2] = [0.625, 0.5];
    const UV_HOLLOW: [f32; 2] = [0.875, 0.5];

    let mut vertices = Vec::with_capacity(tube_count * 240);
    let mut indices = Vec::with_capacity(tube_count * 384);
    let origin = Vec3::from_array(grid.origin_u);
    let col_vec = Vec3::from_array(grid.col_step_u);
    let row_vec = Vec3::from_array(grid.row_step_u);

    for tube_idx in 0..tube_count {
        let row = tube_idx / cols;
        let col = tube_idx % cols;
        let muzzle_u = origin + col_vec * (col as f32) + row_vec * (row as f32);
        let cx = -muzzle_u.x * inv_u;
        let cy = muzzle_u.y * inv_u;
        let front_z = muzzle_u.z * inv_u;
        let rear_z = rear_z_u * inv_u;

        // Loaded rocket: 8-sided tapered warhead sticking cleanly out the front + metallic rear nozzle.
        let loaded_bone = tube_idx as u32;
        emit_oct_frustum(
            cx,
            cy,
            front_z - 0.015,
            r_warhead_m,
            front_z + 0.08,
            r_warhead_m,
            UV_WARHEAD_BODY,
            loaded_bone,
            0.58,
            &mut vertices,
            &mut indices,
        );
        emit_oct_frustum(
            cx,
            cy,
            front_z - nose_len_m * 0.68,
            r_warhead_m * 0.48,
            front_z - 0.015,
            r_warhead_m,
            UV_WARHEAD_BODY,
            loaded_bone,
            0.58,
            &mut vertices,
            &mut indices,
        );
        emit_oct_frustum(
            cx,
            cy,
            front_z - nose_len_m,
            r_warhead_m * 0.20,
            front_z - nose_len_m * 0.68,
            r_warhead_m * 0.48,
            UV_FUZE_TIP,
            loaded_bone,
            0.62,
            &mut vertices,
            &mut indices,
        );
        emit_oct_cap(
            cx,
            cy,
            front_z - nose_len_m,
            r_warhead_m * 0.20,
            true,
            UV_FUZE_TIP,
            loaded_bone,
            0.62,
            &mut vertices,
            &mut indices,
        );
        emit_oct_frustum(
            cx,
            cy,
            rear_z - 0.09,
            r_warhead_m * 0.92,
            rear_z + 0.018,
            r_warhead_m * 0.72,
            UV_NOZZLE,
            loaded_bone,
            0.78,
            &mut vertices,
            &mut indices,
        );
        emit_oct_cap(
            cx,
            cy,
            rear_z + 0.018,
            r_warhead_m * 0.72,
            false,
            UV_NOZZLE,
            loaded_bone,
            0.78,
            &mut vertices,
            &mut indices,
        );
        emit_oct_cap(
            cx,
            cy,
            rear_z + 0.022,
            r_warhead_m * 0.44,
            false,
            UV_HOLLOW,
            loaded_bone,
            0.86,
            &mut vertices,
            &mut indices,
        );

        // Empty tube: dark recessed hollow tube sleeve/disc front & rear.
        let empty_bone = (tube_count + tube_idx) as u32;
        emit_oct_frustum(
            cx,
            cy,
            front_z - 0.010,
            r_bore_m * 1.02,
            front_z + 0.025,
            r_bore_m * 1.02,
            UV_NOZZLE,
            empty_bone,
            0.50,
            &mut vertices,
            &mut indices,
        );
        emit_oct_cap(
            cx,
            cy,
            front_z - 0.008,
            r_bore_m * 0.94,
            true,
            UV_HOLLOW,
            empty_bone,
            0.42,
            &mut vertices,
            &mut indices,
        );
        emit_oct_frustum(
            cx,
            cy,
            rear_z - 0.025,
            r_bore_m * 1.02,
            rear_z + 0.010,
            r_bore_m * 1.02,
            UV_NOZZLE,
            empty_bone,
            0.50,
            &mut vertices,
            &mut indices,
        );
        emit_oct_cap(
            cx,
            cy,
            rear_z + 0.008,
            r_bore_m * 0.94,
            false,
            UV_HOLLOW,
            empty_bone,
            0.42,
            &mut vertices,
            &mut indices,
        );
    }

    let bones: Vec<BakedBone> = (0..(tube_count * 2))
        .map(|i| BakedBone {
            name: format!("tube_{i}"),
            parent: None,
            pivot_m: Vec3::ZERO,
            rest_rot: Quat::IDENTITY,
        })
        .collect();

    Some(BakedRocketTubesMesh {
        mesh: BakedGeoMesh {
            vertices,
            indices,
            bones,
            bone_by_name: HashMap::new(),
            units_per_meter: upm,
        },
        parent_bone_idx,
        tube_count,
        slide_dist_m,
    })
}

/// Writes `2 * tube_count` bone matrices for an MLRS vehicle's per-tube rocket batch:
/// loaded warheads/nozzles slide forward along the tube axis over `0.25 s` via `tube_reload_anim`,
/// while empty tubes collapse their warhead and reveal the dark hollow tube recess.
pub fn write_rocket_tube_matrices(
    tube_count: usize,
    slide_dist_m: f32,
    parent_bone_mat: Mat4,
    record: &ClientVehicleRecord,
    out_bones: &mut Vec<[[f32; 4]; 4]>,
) {
    let count = tube_count.min(64);
    if count == 0 {
        return;
    }
    let mask = record.resolve_effective_rocket_tube_mask(count);
    let zero = Mat4::ZERO.to_cols_array_2d();
    let empty_mat = parent_bone_mat.to_cols_array_2d();
    let slide = if slide_dist_m.is_finite() && slide_dist_m > 0.0 {
        slide_dist_m
    } else {
        0.50
    };
    out_bones.reserve(count * 2);

    for i in 0..count {
        if (mask >> i) & 1 != 0 {
            let anim = record.tube_reload_anim.get(i).copied().unwrap_or(1.0);
            let anim = if anim.is_finite() {
                anim.clamp(0.0, 1.0)
            } else {
                1.0
            };
            let slide_z = (1.0 - anim) * slide;
            let mat = if slide_z > 1e-4 {
                parent_bone_mat * Mat4::from_translation(Vec3::new(0.0, 0.0, slide_z))
            } else {
                parent_bone_mat
            };
            out_bones.push(mat.to_cols_array_2d());
        } else {
            out_bones.push(zero);
        }
    }
    for i in 0..count {
        if (mask >> i) & 1 == 0 {
            out_bones.push(empty_mat);
        } else {
            out_bones.push(zero);
        }
    }
}

/// Snapshot of client-side animation parameters driving all 4 UAV launcher animation phases
/// (Idle BIT, Launch impulse/recoil, Deploy elevation, and Reload cycle).
#[derive(Clone, Copy, Debug, Default)]
pub struct LauncherBonePose {
    pub is_lancet: bool,
    pub state: u8,
    pub smooth_reload_p: f32,
    pub idle_t: f32,
    pub firing_t: f32,
    pub just_armed_t: f32,
    pub has_ever_been_empty: bool,
    pub deploy_t: f32,
}

fn launcher_reload_rail_drop_rad(is_lancet: bool, p: f32) -> f32 {
    let p = p.clamp(0.0, 1.0);
    let drop_rad = if is_lancet {
        18.0_f32.to_radians()
    } else {
        14.0_f32.to_radians()
    };
    if p < 0.20 {
        -smoothstep01(p / 0.20) * drop_rad
    } else if p < 0.82 {
        let lock_jolt = if p >= 0.72 {
            let u = ((p - 0.72) / 0.10).clamp(0.0, 1.0);
            (u * std::f32::consts::PI).sin() * 0.6_f32.to_radians()
        } else {
            0.0
        };
        -drop_rad + lock_jolt
    } else {
        -(1.0 - smoothstep01((p - 0.82) / 0.18)) * drop_rad
    }
}

fn launcher_child_reload_offset_m(pose: &LauncherBonePose) -> Vec3 {
    if pose.state != 2 || !pose.has_ever_been_empty || pose.smooth_reload_p < 0.20 {
        return Vec3::ZERO;
    }
    let p = pose.smooth_reload_p.clamp(0.20, 1.0);
    if p < 0.72 {
        let u = ((p - 0.20) / 0.52).clamp(0.0, 1.0);
        let s = smoothstep01(u);
        let back_z = (1.0 - s) * if pose.is_lancet { 0.95 } else { 1.35 };
        let lift_y = (1.0 - s) * (1.0 - s) * if pose.is_lancet { 0.24 } else { 0.28 };
        Vec3::new(0.0, lift_y, back_z)
    } else if p < 0.82 {
        let u = ((p - 0.72) / 0.10).clamp(0.0, 1.0);
        let clunk = (u * std::f32::consts::PI).sin() * 0.018;
        Vec3::new(0.0, -clunk, clunk * 0.5)
    } else {
        Vec3::ZERO
    }
}

/// Evaluates all bone matrices for a Shahed-136 or Lancet-3 field launcher across Deploy,
/// Reload, Launch recoil/catapult slide, and Idle phases, returning the exact launcher-local
/// transform matrix for mounting a child UAV at `rail_assembly * drone_mount`.
pub fn evaluate_launcher_bone_matrices(
    mesh: &BakedGeoMesh,
    pose: &LauncherBonePose,
    out_mats: &mut Vec<Mat4>,
) -> Option<Mat4> {
    let count = mesh.bones.len().min(MAX_VEHICLE_BONES);
    out_mats.clear();
    out_mats.resize(count, Mat4::IDENTITY);
    let mut computed = vec![false; count];

    let rest_pitch_rad = if pose.is_lancet {
        22.0_f32.to_radians()
    } else {
        18.0_f32.to_radians()
    };

    let mut rail_delta_pitch_rad = 0.0_f32;
    // Phase 3: Deploy (0° -> 18° Shahed / 22° Lancet).
    if pose.deploy_t.is_finite() && pose.deploy_t < 1.0 {
        let d = smoothstep01(pose.deploy_t);
        rail_delta_pitch_rad += -(1.0 - d) * rest_pitch_rad;
    }
    // Phase 4: Reload rail tilt down -> load/clamp -> elevate back.
    if pose.state == 2 && pose.has_ever_been_empty {
        rail_delta_pitch_rad += launcher_reload_rail_drop_rad(pose.is_lancet, pose.smooth_reload_p);
    }
    // Phase 2: Launch rail recoil oscillation.
    if pose.firing_t.is_finite() && pose.firing_t >= 0.0 {
        if pose.is_lancet && pose.firing_t < 0.45 {
            let t = pose.firing_t;
            let env = (-7.5 * t).exp() * (1.0 - (t / 0.45).clamp(0.0, 1.0));
            rail_delta_pitch_rad += (-1.35_f32 * (t * 26.0).sin() * env).to_radians();
        } else if !pose.is_lancet && pose.firing_t < 0.55 {
            let t = pose.firing_t;
            let env = (-6.5 * t).exp() * (1.0 - (t / 0.55).clamp(0.0, 1.0));
            rail_delta_pitch_rad += (-1.15_f32 * (t * 28.0).sin() * env).to_radians();
        }
    }

    let blast_shield_delta_pitch_rad =
        if !pose.is_lancet && pose.firing_t.is_finite() && (0.0..0.45).contains(&pose.firing_t) {
            let t = pose.firing_t;
            let env = (-7.0 * t).exp() * (1.0 - (t / 0.45).clamp(0.0, 1.0));
            (2.8_f32 * (t * 22.0).sin() * env).to_radians()
        } else {
            0.0
        };

    // Launch slide along local rail axis (-Z):
    // - Lancet: 8-cube shuttle carriage shoots 0 -> -1.85 m -> rebounds elastically to 0.
    // - Shahed: drone_mount locator slides 0 -> -3.2 m during active firing state.
    let mount_slide_z_m = if pose.is_lancet {
        if pose.firing_t.is_finite() && (0.0..0.75).contains(&pose.firing_t) {
            let t = pose.firing_t;
            if t < 0.22 {
                let u = (t / 0.22).clamp(0.0, 1.0);
                -1.85 * (1.0 - (1.0 - u) * (1.0 - u))
            } else {
                let u = ((t - 0.22) / 0.53).clamp(0.0, 1.0);
                let ret = smoothstep01(u);
                let bounce = (u * std::f32::consts::TAU).sin() * 0.12 * (1.0 - u);
                -1.85 * (1.0 - ret) + bounce
            }
        } else {
            0.0
        }
    } else if pose.state == 1 && pose.firing_t.is_finite() && pose.firing_t >= 0.0 {
        let u = (pose.firing_t / 0.275).clamp(0.0, 1.0);
        -3.2 * u * u
    } else {
        0.0
    };

    #[allow(clippy::too_many_arguments)]
    fn eval_rec(
        idx: usize,
        mesh: &BakedGeoMesh,
        rail_delta: f32,
        shield_delta: f32,
        mount_slide_z: f32,
        out: &mut [Mat4],
        computed: &mut [bool],
        depth: usize,
    ) -> Mat4 {
        if idx >= out.len() || depth > 32 {
            return Mat4::IDENTITY;
        }
        if computed[idx] {
            return out[idx];
        }
        let Some(bone) = mesh.bones.get(idx) else {
            return Mat4::IDENTITY;
        };
        let parent_mat = match bone.parent {
            Some(p) if p < out.len() && p != idx => eval_rec(
                p,
                mesh,
                rail_delta,
                shield_delta,
                mount_slide_z,
                out,
                computed,
                depth + 1,
            ),
            _ => Mat4::IDENTITY,
        };
        let extra_rot = match bone.name.as_str() {
            "rail_assembly" => Quat::from_rotation_x(rail_delta),
            "blast_shield" => Quat::from_rotation_x(shield_delta),
            _ => Quat::IDENTITY,
        };
        let offset_m = if bone.name == "drone_mount" {
            Vec3::new(0.0, 0.0, mount_slide_z)
        } else {
            Vec3::ZERO
        };
        let local_rot = extra_rot * bone.rest_rot;
        let pivot = bone.pivot_m;
        let local_mat = Mat4::from_translation(pivot + offset_m)
            * Mat4::from_quat(local_rot)
            * Mat4::from_translation(-pivot);
        let result = parent_mat * local_mat;
        out[idx] = result;
        computed[idx] = true;
        result
    }

    for idx in 0..count {
        eval_rec(
            idx,
            mesh,
            rail_delta_pitch_rad,
            blast_shield_delta_pitch_rad,
            mount_slide_z_m,
            out_mats,
            &mut computed,
            0,
        );
    }

    let child_reload_off = launcher_child_reload_offset_m(pose);
    mesh.bone_by_name
        .get("drone_mount")
        .copied()
        .and_then(|mount_idx| {
            let bone = mesh.bones.get(mount_idx)?;
            let mount_mat = *out_mats.get(mount_idx)?;
            Some(mount_mat * Mat4::from_translation(bone.pivot_m + child_reload_off))
        })
}

/// Applies Phase 1 Idle BIT & post-reload `just_armed_t` self-test animations to control surfaces
/// (`elevon_left`, `elevon_right`) and optical gimbal (`camera_nose`) of a UAV mounted on a launcher.
pub fn apply_mounted_uav_bone_animation(
    mesh: &BakedGeoMesh,
    pose: &LauncherBonePose,
    bone_mats: &mut [Mat4],
) {
    let (elevon_l, elevon_r, cam_yaw, cam_pitch) = if pose.state == 0 {
        if pose.just_armed_t.is_finite() && (0.0..1.4).contains(&pose.just_armed_t) {
            let u = pose.just_armed_t / 1.4;
            let amp = 18.0_f32.to_radians() * (1.0 - 0.25 * u);
            let (el, er) = if u < 0.5 {
                let s = (u * 2.0 * std::f32::consts::TAU).sin() * amp;
                (s, s)
            } else {
                let s = ((u - 0.5) * 2.0 * std::f32::consts::TAU).sin() * amp;
                (s, -s)
            };
            let cy = if pose.is_lancet {
                (u * std::f32::consts::TAU).sin() * 15.0_f32.to_radians()
            } else {
                0.0
            };
            let cp = if pose.is_lancet {
                (u * 2.0 * std::f32::consts::TAU).sin() * 8.0_f32.to_radians() * (1.0 - u)
            } else {
                0.0
            };
            (el, er, cy, cp)
        } else {
            let t = if pose.idle_t.is_finite() {
                pose.idle_t
            } else {
                0.0
            };
            let period = if pose.is_lancet { 5.0 } else { 5.5 };
            let cyc = t.rem_euclid(period);
            let (el, er) = if cyc < 1.3 {
                let u = cyc / 1.3;
                let env = (u * std::f32::consts::PI).sin();
                let amp = 11.0_f32.to_radians() * env;
                (
                    (u * std::f32::consts::TAU).sin() * amp,
                    (u * std::f32::consts::TAU + 0.65).sin() * amp,
                )
            } else {
                (0.0, 0.0)
            };
            let (cy, cp) = if pose.is_lancet {
                (
                    (t * 0.70).sin() * 8.0_f32.to_radians(),
                    (t * 1.10 + 0.4).sin() * 3.5_f32.to_radians(),
                )
            } else {
                (0.0, 0.0)
            };
            (el, er, cy, cp)
        }
    } else {
        (0.0, 0.0, 0.0, 0.0)
    };

    if elevon_l.abs() <= 1e-5
        && elevon_r.abs() <= 1e-5
        && cam_yaw.abs() <= 1e-5
        && cam_pitch.abs() <= 1e-5
    {
        return;
    }

    for (i, bone) in mesh.bones.iter().enumerate() {
        let rot = match bone.name.as_str() {
            "elevon_left" if elevon_l.abs() > 1e-5 => Quat::from_rotation_x(elevon_l),
            "elevon_right" if elevon_r.abs() > 1e-5 => Quat::from_rotation_x(elevon_r),
            "camera_nose" if cam_yaw.abs() > 1e-5 || cam_pitch.abs() > 1e-5 => {
                Quat::from_euler(EulerRot::YXZ, cam_yaw, cam_pitch, 0.0)
            }
            _ => continue,
        };
        let parent = bone
            .parent
            .and_then(|p| bone_mats.get(p))
            .copied()
            .unwrap_or(Mat4::IDENTITY);
        let pivot = bone.pivot_m;
        let q = rot * bone.rest_rot;
        if let Some(m) = bone_mats.get_mut(i) {
            *m = parent * Mat4::from_rotation_translation(q, pivot - q * pivot);
        }
    }
}

/// Applies live-flight UAV bone overrides:
/// - Hides `rato_booster` on `uav:shahed_136` once `UAV_FLAG_RATO_ATTACHED == 0`.
/// - Unfolds `front_wings` & `rear_wings` (and rear elevons) on `uav:lancet_3` over `0.0..0.28 s`.
pub fn apply_live_uav_bone_overrides(
    mesh: &BakedGeoMesh,
    spec_id: &str,
    flags: u16,
    age_s: f32,
    bone_mats: &mut [Mat4],
) {
    if spec_id == "uav:shahed_136" && (flags & UAV_FLAG_RATO_ATTACHED) == 0 {
        if let Some(&idx) = mesh.bone_by_name.get("rato_booster")
            && let Some(m) = bone_mats.get_mut(idx)
        {
            *m = Mat4::ZERO;
        }
        return;
    }
    if spec_id == "uav:lancet_3" && age_s.is_finite() && (0.0..0.28).contains(&age_s) {
        let u_front = (age_s / 0.24).clamp(0.0, 1.0);
        let ease_front = 1.0 - (1.0 - u_front).powi(3);
        let snap_front = (u_front * std::f32::consts::PI).sin() * 0.05;
        let s_front = (0.28 + 0.72 * ease_front + snap_front).min(1.05);
        let twist_front = Quat::from_rotation_z((1.0 - ease_front) * 0.35);
        let tuck_front_z = (1.0 - ease_front) * 0.14;

        let u_rear = ((age_s - 0.04) / 0.24).clamp(0.0, 1.0);
        let ease_rear = 1.0 - (1.0 - u_rear).powi(3);
        let snap_rear = (u_rear * std::f32::consts::PI).sin() * 0.05;
        let s_rear = (0.28 + 0.72 * ease_rear + snap_rear).min(1.05);
        let twist_rear = Quat::from_rotation_z(-(1.0 - ease_rear) * 0.35);
        let tuck_rear_z = (1.0 - ease_rear) * 0.10;

        let rear_pivot = mesh
            .bone_by_name
            .get("rear_wings")
            .and_then(|&idx| mesh.bones.get(idx))
            .map_or(Vec3::new(0.0, 0.0, 7.6 / 16.0), |b| b.pivot_m);
        let rear_xform = Mat4::from_translation(rear_pivot + Vec3::new(0.0, 0.0, tuck_rear_z))
            * Mat4::from_quat(twist_rear)
            * Mat4::from_scale(Vec3::new(s_rear, s_rear, 1.0))
            * Mat4::from_translation(-rear_pivot);

        if let Some(&idx) = mesh.bone_by_name.get("front_wings")
            && let (Some(bone), Some(m)) = (mesh.bones.get(idx), bone_mats.get_mut(idx))
        {
            let p = bone.pivot_m;
            let xf = Mat4::from_translation(p + Vec3::new(0.0, 0.0, tuck_front_z))
                * Mat4::from_quat(twist_front)
                * Mat4::from_scale(Vec3::new(s_front, s_front, 1.0))
                * Mat4::from_translation(-p);
            *m = xf * *m;
        }
        if let Some(&idx) = mesh.bone_by_name.get("rear_wings")
            && let Some(m) = bone_mats.get_mut(idx)
        {
            *m = rear_xform * *m;
        }
        for name in ["elevon_left", "elevon_right"] {
            if let Some(&idx) = mesh.bone_by_name.get(name)
                && let Some(m) = bone_mats.get_mut(idx)
            {
                *m = rear_xform * *m;
            }
        }
    }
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

    #[test]
    fn bakes_conforming_track_links_for_all_seven_tracked_vehicles_and_hides_static_belts() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        for id in [
            "m1a2_sepv3_abrams",
            "t90m_proryv",
            "t72b3",
            "t55am",
            "leopard_2a7v",
            "msta_s_2s19m2",
            "pzh_2000",
        ] {
            let dir = root.join("assets/vehicles").join(id);
            let geo = sector0_data::geo::parse_geo_json(
                &std::fs::read_to_string(dir.join(format!("{id}.geo.json"))).unwrap(),
            )
            .unwrap();
            let spec: VehicleSpec = serde_json::from_str(
                &std::fs::read_to_string(dir.join(format!("{id}.sector0.json"))).unwrap(),
            )
            .unwrap();
            let baked = bake_geo_model(&geo, spec.units_per_meter);
            let roles = resolve_vehicle_bone_roles(&baked, Some(&spec));
            let links = bake_track_links_mesh(
                &spec,
                geo.texture_width.max(1) as f32,
                geo.texture_height.max(1) as f32,
            )
            .unwrap_or_else(|| panic!("{id} must bake track links"));
            assert!(links.left_count >= 50 && links.right_count >= 50, "{id}");
            assert_eq!(links.vertices.len(), (links.left_count + links.right_count) * 24);
            assert_eq!(links.indices.len(), (links.left_count + links.right_count) * 36);

            let left_belt = roles
                .tracks_left
                .as_ref()
                .and_then(|t| t.belt_bone_to_hide)
                .unwrap_or_else(|| panic!("{id} missing left belt_bone_to_hide"));
            assert!(roles.belt_subtree[left_belt], "{id} belt_subtree must hide static belt");

            let rec = ClientVehicleRecord {
                vehicle_id: 1,
                spec_id: id.to_owned(),
                left_track_distance: 14.5,
                right_track_distance: 14.5,
                ..ClientVehicleRecord::default()
            };
            let mut hull_mats = Vec::new();
            let mut computed = Vec::new();
            evaluate_steered_bone_matrices_into(
                &baked,
                &roles,
                &rec,
                0.0,
                true,
                &mut hull_mats,
                &mut computed,
            );
            assert_eq!(hull_mats[left_belt], Mat4::ZERO, "{id} static belt must collapse");

            let mut pose_buf = Vec::new();
            let mut link_bones = Vec::new();
            write_track_link_matrices(&links, &rec, &mut pose_buf, &mut link_bones);
            assert_eq!(link_bones.len(), links.left_count + links.right_count);
            for m in &link_bones {
                for c in m {
                    assert!(c.iter().all(|v| v.is_finite()), "{id} non-finite track matrix");
                }
            }
        }
    }

    #[test]
    fn grad_pack_stays_seated_while_himars_crane_and_pod_lift_during_pod_reload() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let load = |id: &str| {
            let dir = root.join("assets/vehicles").join(id);
            let geo = sector0_data::geo::parse_geo_json(
                &std::fs::read_to_string(dir.join(format!("{id}.geo.json"))).unwrap(),
            )
            .unwrap();
            let spec: VehicleSpec = serde_json::from_str(
                &std::fs::read_to_string(dir.join(format!("{id}.sector0.json"))).unwrap(),
            )
            .unwrap();
            let baked = bake_geo_model(&geo, spec.units_per_meter);
            let roles = resolve_vehicle_bone_roles(&baked, Some(&spec));
            (spec, baked, roles)
        };

        // BM-21 Grad: per_tube reload must NEVER lift rocket_pack_40.
        let (_, grad_mesh, grad_roles) = load("bm21_grad");
        assert_eq!(grad_roles.pod_reload_mode, PodReloadMode::PerTube);
        assert!(grad_roles.pod_crane_bone.is_none());
        assert!(grad_roles.pod_box_bone.is_none());
        let pack_idx = *grad_mesh.bone_by_name.get("rocket_pack_40").unwrap();
        let rest_rec = ClientVehicleRecord {
            spec_id: "bm21_grad".to_owned(),
            ..ClientVehicleRecord::default()
        };
        let reload_rec = ClientVehicleRecord {
            spec_id: "bm21_grad".to_owned(),
            ext_flags: EXT_FLAG_POD_RELOADING,
            pod_reload_progress: 0.5,
            prev_pod_reload_progress: 0.5,
            ..ClientVehicleRecord::default()
        };
        let grad_rest = evaluate_bone_matrices(&grad_mesh, &grad_roles, &rest_rec)[pack_idx];
        let grad_reload = evaluate_bone_matrices(&grad_mesh, &grad_roles, &reload_rec)[pack_idx];
        assert!(
            (grad_reload.w_axis - grad_rest.w_axis).length() < 1e-6,
            "BM-21 Grad rocket_pack_40 must stay seated during reload"
        );

        // M142 HIMARS: pod_swap lifts crane +2u with -12 deg yaw and pod +4u at p=0.5.
        let (himars_spec, himars_mesh, himars_roles) = load("m142_himars");
        assert_eq!(himars_roles.pod_reload_mode, PodReloadMode::PodSwap);
        let crane_idx = himars_roles.pod_crane_bone.expect("himars crane bone");
        let pod_idx = himars_roles.pod_box_bone.expect("himars pod bone");
        let h_rest_rec = ClientVehicleRecord {
            spec_id: "m142_himars".to_owned(),
            ..ClientVehicleRecord::default()
        };
        let h_reload_rec = ClientVehicleRecord {
            spec_id: "m142_himars".to_owned(),
            ext_flags: EXT_FLAG_POD_RELOADING,
            pod_reload_progress: 0.5,
            prev_pod_reload_progress: 0.5,
            ..ClientVehicleRecord::default()
        };
        let h_rest = evaluate_bone_matrices(&himars_mesh, &himars_roles, &h_rest_rec);
        let h_reload = evaluate_bone_matrices(&himars_mesh, &himars_roles, &h_reload_rec);
        let crane_piv = himars_mesh.bones[crane_idx].pivot_m;
        let pod_piv = himars_mesh.bones[pod_idx].pivot_m;
        let crane_dy = h_reload[crane_idx].transform_point3(crane_piv).y
            - h_rest[crane_idx].transform_point3(crane_piv).y;
        let pod_dy = h_reload[pod_idx].transform_point3(pod_piv).y
            - h_rest[pod_idx].transform_point3(pod_piv).y;
        assert!((crane_dy - 2.0 / himars_spec.units_per_meter).abs() < 1e-4);
        assert!((pod_dy - 4.0 / himars_spec.units_per_meter).abs() < 1e-4);
        // Crane yaw rotates by -12 deg around Y (forward -Z tilts toward +X).
        let fwd_rot = h_reload[crane_idx].transform_vector3(Vec3::NEG_Z);
        assert!((fwd_rot.x - 12.0_f32.to_radians().sin()).abs() < 1e-3);
    }

    #[test]
    fn cab_doors_swing_outward_independently() {
        let angle = 60.0_f32.to_radians();
        let left_rear = cab_door_rotation(angle, true) * Vec3::Z;
        let right_rear = cab_door_rotation(angle, false) * Vec3::Z;
        // Left door sits at -X and swings outward (-X); right door sits at +X and swings outward (+X).
        assert!(left_rear.x < -0.5, "left door must swing outward to -X: {left_rear:?}");
        assert!(right_rear.x > 0.5, "right door must swing outward to +X: {right_rear:?}");
        assert_eq!(cab_door_rotation(0.0, true), Quat::IDENTITY);
        assert_eq!(cab_door_rotation(f32::NAN, false), Quat::IDENTITY);
    }

    #[test]
    fn bakes_40_grad_and_6_himars_rocket_tubes_with_outward_winding_and_slide_matrices() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        for (id, expected_tubes) in [("bm21_grad", 40_usize), ("m142_himars", 6_usize)] {
            let dir = root.join("assets/vehicles").join(id);
            let geo = sector0_data::geo::parse_geo_json(
                &std::fs::read_to_string(dir.join(format!("{id}.geo.json"))).unwrap(),
            )
            .unwrap();
            let spec: VehicleSpec = serde_json::from_str(
                &std::fs::read_to_string(dir.join(format!("{id}.sector0.json"))).unwrap(),
            )
            .unwrap();
            let baked = bake_geo_model(&geo, spec.units_per_meter);
            let tubes = bake_rocket_tubes_mesh(&spec, &baked).expect("bake tubes");
            assert_eq!(tubes.tube_count, expected_tubes);
            assert_eq!(tubes.mesh.bones.len(), expected_tubes * 2);
            assert!(!tubes.mesh.vertices.is_empty());
            for tri in tubes.mesh.indices.as_chunks::<3>().0 {
                let v0 = tubes.mesh.vertices[tri[0] as usize];
                let v1 = tubes.mesh.vertices[tri[1] as usize];
                let v2 = tubes.mesh.vertices[tri[2] as usize];
                let p0 = Vec3::from_array(v0.pos);
                let p1 = Vec3::from_array(v1.pos);
                let p2 = Vec3::from_array(v2.pos);
                let geom_n = (p1 - p0).cross(p2 - p0);
                let vn = Vec3::from_array(v0.normal);
                assert!(
                    geom_n.dot(vn) > 0.0,
                    "{id} tube triangle must be CCW outward: geom={geom_n:?} n={vn:?}"
                );
            }

            let mut rec = ClientVehicleRecord {
                spec_id: id.to_owned(),
                hull_ammo_count: 2,
                rocket_tube_mask: 0b0101,
                tube_reload_anim: [1.0; 64],
                ..ClientVehicleRecord::default()
            };
            rec.tube_reload_anim[2] = 0.0; // tube 2 newly reloaded -> offset +slide_dist_m along +Z
            let mut out = Vec::new();
            write_rocket_tube_matrices(
                tubes.tube_count,
                tubes.slide_dist_m,
                Mat4::IDENTITY,
                &rec,
                &mut out,
            );
            assert_eq!(out.len(), expected_tubes * 2);
            assert_eq!(Mat4::from_cols_array_2d(&out[0]), Mat4::IDENTITY);
            assert_eq!(Mat4::from_cols_array_2d(&out[1]), Mat4::ZERO);
            assert!((out[2][3][2] - tubes.slide_dist_m).abs() < 1e-5);
            assert_eq!(Mat4::from_cols_array_2d(&out[expected_tubes]), Mat4::ZERO);
            assert_eq!(
                Mat4::from_cols_array_2d(&out[expected_tubes + 1]),
                Mat4::IDENTITY
            );
        }
    }

    #[test]
    fn launcher_four_phases_and_uav_rato_hide_and_lancet_wing_unfold() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let load_uav = |id: &str| {
            let p = root.join("assets/uav").join(id).join(format!("{id}.geo.json"));
            let model = sector0_data::geo::parse_geo_json(&std::fs::read_to_string(p).unwrap())
                .unwrap();
            bake_geo_model(&model, 16.0)
        };

        // 1. Shahed launcher mount matches launcher.json [0, 1.528, -0.048] m at rest and slides -3.2 m on launch.
        let shahed_rail = load_uav("shahed_launcher_rail");
        let mut mats = Vec::new();
        let rest_mount = evaluate_launcher_bone_matrices(
            &shahed_rail,
            &LauncherBonePose {
                is_lancet: false,
                state: 0,
                deploy_t: 1.0,
                firing_t: 10.0,
                just_armed_t: 10.0,
                ..Default::default()
            },
            &mut mats,
        )
        .expect("shahed mount");
        let rest_origin = rest_mount.w_axis.truncate();
        assert!((rest_origin.y - 1.528).abs() < 0.01, "got {rest_origin:?}");
        assert!((rest_origin.z - (-0.048)).abs() < 0.01, "got {rest_origin:?}");

        let launch_mount = evaluate_launcher_bone_matrices(
            &shahed_rail,
            &LauncherBonePose {
                is_lancet: false,
                state: 1,
                deploy_t: 1.0,
                firing_t: 0.275,
                just_armed_t: 10.0,
                ..Default::default()
            },
            &mut mats,
        )
        .expect("shahed launch mount");
        assert!(
            (launch_mount.w_axis.truncate() - rest_origin).length() > 3.1,
            "shahed should slide ~3.2m along rail"
        );

        // 2. Lancet catapult deploy 0->22 deg and 8-cube carriage slide 0->-1.85m->0.
        let lancet_cat = load_uav("lancet_3_catapult");
        let mount_idx = *lancet_cat.bone_by_name.get("drone_mount").unwrap();
        let stowed_mount = evaluate_launcher_bone_matrices(
            &lancet_cat,
            &LauncherBonePose {
                is_lancet: true,
                state: 2,
                deploy_t: 0.0,
                firing_t: 10.0,
                just_armed_t: 10.0,
                ..Default::default()
            },
            &mut mats,
        )
        .expect("lancet stowed");
        let deployed_mount = evaluate_launcher_bone_matrices(
            &lancet_cat,
            &LauncherBonePose {
                is_lancet: true,
                state: 0,
                deploy_t: 1.0,
                firing_t: 10.0,
                just_armed_t: 10.0,
                ..Default::default()
            },
            &mut mats,
        )
        .expect("lancet deployed");
        assert!(deployed_mount.w_axis.y > stowed_mount.w_axis.y + 0.15);

        let _ = evaluate_launcher_bone_matrices(
            &lancet_cat,
            &LauncherBonePose {
                is_lancet: true,
                state: 1,
                deploy_t: 1.0,
                firing_t: 0.22,
                just_armed_t: 10.0,
                ..Default::default()
            },
            &mut mats,
        );
        let peak_carriage = mats[mount_idx].transform_point3(lancet_cat.bones[mount_idx].pivot_m);
        let rest_carriage = deployed_mount.w_axis.truncate();
        assert!(
            ((peak_carriage - rest_carriage).length() - 1.85).abs() < 0.08,
            "lancet carriage should slide ~1.85m: got {}",
            (peak_carriage - rest_carriage).length()
        );

        // 3. Shahed RATO booster hides when UAV_FLAG_RATO_ATTACHED == 0.
        let shahed = load_uav("shahed_136");
        let rato_idx = *shahed.bone_by_name.get("rato_booster").unwrap();
        let mut s_mats = vec![Mat4::IDENTITY; shahed.bones.len()];
        apply_live_uav_bone_overrides(&shahed, "uav:shahed_136", UAV_FLAG_RATO_ATTACHED, 0.2, &mut s_mats);
        assert_ne!(s_mats[rato_idx], Mat4::ZERO);
        apply_live_uav_bone_overrides(&shahed, "uav:shahed_136", 0, 0.6, &mut s_mats);
        assert_eq!(s_mats[rato_idx], Mat4::ZERO);

        // 4. Lancet X-wings unfold over 0.0..0.28 s and settle to identity after 0.28 s.
        let lancet = load_uav("lancet_3");
        let fw_idx = *lancet.bone_by_name.get("front_wings").unwrap();
        let rw_idx = *lancet.bone_by_name.get("rear_wings").unwrap();
        let mut l_mats = vec![Mat4::IDENTITY; lancet.bones.len()];
        apply_live_uav_bone_overrides(&lancet, "uav:lancet_3", 0, 0.02, &mut l_mats);
        assert_ne!(l_mats[fw_idx], Mat4::IDENTITY);
        assert_ne!(l_mats[rw_idx], Mat4::IDENTITY);
        let mut l_done = vec![Mat4::IDENTITY; lancet.bones.len()];
        apply_live_uav_bone_overrides(&lancet, "uav:lancet_3", 0, 0.30, &mut l_done);
        assert_eq!(l_done[fw_idx], Mat4::IDENTITY);
        assert_eq!(l_done[rw_idx], Mat4::IDENTITY);
    }

    #[test]
    fn era_depleted_mask_hides_only_depleted_era_bones_and_ruptured_barrel_modifies_geometry() {
        let root = crate::vehicle::catalog::default_assets_root();
        let catalog = crate::vehicle::catalog::VehicleSpecCatalog::load_from_assets(&root);
        for vehicle_id in ["m1a2_sepv3_abrams", "t72b3", "t90m_proryv"] {
            let spec = catalog.get(vehicle_id).expect("tank spec loaded");
            let geo = catalog.geo(vehicle_id).expect("tank geo loaded");
            let mesh = bake_vehicle_geo_model(geo, Some(spec), spec.units_per_meter);
            let roles = resolve_vehicle_bone_roles(&mesh, Some(spec));
            assert!(
                !roles.era_bones.is_empty(),
                "{vehicle_id} should bind ERA synthetic bones"
            );
            assert!(
                roles.barrel_rupture_tip_bone.is_some(),
                "{vehicle_id} should split outer barrel tip bone"
            );

            // Intact tank: all ERA bones and barrel tip are non-zero.
            let intact = ClientVehicleRecord::default();
            let intact_mats = evaluate_bone_matrices(&mesh, &roles, &intact);
            for &(_, idx) in &roles.era_bones {
                assert_ne!(intact_mats[idx], Mat4::ZERO);
            }
            let tip_idx = roles.barrel_rupture_tip_bone.unwrap();
            let barrel_idx = roles.recoil_barrel_bone.unwrap();
            assert_ne!(intact_mats[tip_idx], Mat4::ZERO);

            // Deplete ERA bit 0 only -> bit 0 collapses to Mat4::ZERO, others remain visible.
            let mut depleted = ClientVehicleRecord::default();
            depleted.era_depleted_mask = 1_u32 << roles.era_bones[0].0;
            let depleted_mats = evaluate_bone_matrices(&mesh, &roles, &depleted);
            assert_eq!(depleted_mats[roles.era_bones[0].1], Mat4::ZERO);
            for &(bit, idx) in &roles.era_bones[1..] {
                assert_ne!(
                    depleted_mats[idx],
                    Mat4::ZERO,
                    "{vehicle_id} intact ERA bit {bit} must remain visible"
                );
            }

            // Ruptured barrel collapses tip bone and droops remaining barrel stub.
            let mut ruptured = ClientVehicleRecord::default();
            ruptured.flags = FLAG_BARREL_RUPTURED;
            let ruptured_mats = evaluate_bone_matrices(&mesh, &roles, &ruptured);
            assert_eq!(ruptured_mats[tip_idx], Mat4::ZERO);
            assert_ne!(ruptured_mats[barrel_idx], intact_mats[barrel_idx]);
        }

        // Fallback without VehicleSpec (authored `era_front` bone & single-bone barrel) still works.
        let synthetic = GeoModel {
            format_version: "1.12.0".into(),
            identifier: "geometry.test_tank".into(),
            texture_width: 64,
            texture_height: 64,
            visible_bounds_width: 4.0,
            visible_bounds_height: 3.0,
            visible_bounds_offset: [0.0, 1.5, 0.0],
            bones: vec![
                GeoBone {
                    name: "hull".into(),
                    parent: None,
                    pivot: [0.0, 0.0, 0.0],
                    rotation: [0.0, 0.0, 0.0],
                    cubes: vec![],
                    poly_mesh: None,
                },
                GeoBone {
                    name: "camera_optic".into(),
                    parent: Some("hull".into()),
                    pivot: [0.0, 16.0, 0.0],
                    rotation: [0.0, 0.0, 0.0],
                    cubes: vec![],
                    poly_mesh: None,
                },
                GeoBone {
                    name: "era_front".into(),
                    parent: Some("hull".into()),
                    pivot: [0.0, 8.0, -16.0],
                    rotation: [0.0, 0.0, 0.0],
                    cubes: vec![],
                    poly_mesh: None,
                },
                GeoBone {
                    name: "barrel".into(),
                    parent: Some("hull".into()),
                    pivot: [0.0, 16.0, -16.0],
                    rotation: [0.0, 0.0, 0.0],
                    cubes: vec![],
                    poly_mesh: None,
                },
            ],
        };
        let mesh = bake_geo_model(&synthetic, 16.0);
        let roles = resolve_vehicle_bone_roles(&mesh, None);
        // `camera_optic` contains "era" as substring and MUST NOT be matched as ERA.
        assert_eq!(roles.era_bones, vec![(0, 2)]);
        assert!(roles.barrel_rupture_tip_bone.is_none());
        let mut dmg = ClientVehicleRecord::default();
        dmg.era_depleted_mask = 1;
        dmg.flags = FLAG_BARREL_RUPTURED;
        let mats = evaluate_bone_matrices(&mesh, &roles, &dmg);
        assert_ne!(mats[1], Mat4::ZERO);
        assert_eq!(mats[2], Mat4::ZERO);
        assert_ne!(mats[3], Mat4::IDENTITY);
    }

    #[test]
    fn transform_geo_bone_local_to_world_rotates_with_turret_yaw() {
        let model = GeoModel {
            format_version: "1.12.0".into(),
            identifier: "geometry.turret_test".into(),
            texture_width: 64,
            texture_height: 64,
            visible_bounds_width: 4.0,
            visible_bounds_height: 3.0,
            visible_bounds_offset: [0.0, 1.5, 0.0],
            bones: vec![
                GeoBone {
                    name: "hull".into(),
                    parent: None,
                    pivot: [0.0, 0.0, 0.0],
                    rotation: [0.0, 0.0, 0.0],
                    cubes: vec![],
                    poly_mesh: None,
                },
                GeoBone {
                    name: "turret".into(),
                    parent: Some("hull".into()),
                    pivot: [0.0, 16.0, 0.0],
                    rotation: [0.0, 0.0, 0.0],
                    cubes: vec![],
                    poly_mesh: None,
                },
            ],
        };
        let mesh = bake_geo_model(&model, 16.0);
        let roles = resolve_vehicle_bone_roles(&mesh, None);
        let hull_pos = glam::DVec3::new(100.0, 64.0, -50.0);

        let mut rec = ClientVehicleRecord::default();
        rec.turret_yaw_rad = 0.0;
        rec.prev_turret_yaw_rad = 0.0;
        let mats0 = evaluate_bone_matrices(&mesh, &roles, &rec);
        let (p0, n0, _) = transform_geo_bone_local_to_world(
            &mesh,
            &mats0,
            hull_pos,
            Quat::IDENTITY,
            "turret",
            [0.0, 16.0, -16.0],
            [0.0, 0.0, -1.0],
        )
        .expect("turret local transform");
        assert!((p0 - (hull_pos + glam::DVec3::new(0.0, 1.0, -1.0))).length() < 1e-4);
        assert!((n0 - Vec3::NEG_Z).length() < 1e-4);

        // Rotate turret +90 deg around Y -> forward (-Z) swings to -X.
        rec.turret_yaw_rad = std::f32::consts::FRAC_PI_2;
        rec.prev_turret_yaw_rad = std::f32::consts::FRAC_PI_2;
        let mats90 = evaluate_bone_matrices(&mesh, &roles, &rec);
        let (p90, n90, f90) = transform_geo_bone_local_to_world(
            &mesh,
            &mats90,
            hull_pos,
            Quat::IDENTITY,
            "turret",
            [0.0, 16.0, -16.0],
            [0.0, 0.0, -1.0],
        )
        .expect("rotated turret local transform");
        assert!((p90 - (hull_pos + glam::DVec3::new(-1.0, 1.0, 0.0))).length() < 1e-4);
        assert!((n90 - Vec3::NEG_X).length() < 1e-4);
        assert!((f90 - Vec3::NEG_X).length() < 1e-4);

        // Detached turret collapses to Mat4::ZERO and hides turret-attached items/decals.
        rec.flags = sector0_protocol::messages::FLAG_TURRET_DETACHED;
        let mats_det = evaluate_bone_matrices(&mesh, &roles, &rec);
        assert!(transform_geo_bone_local_to_world(
            &mesh,
            &mats_det,
            hull_pos,
            Quat::IDENTITY,
            "turret",
            [0.0, 16.0, -16.0],
            [0.0, 0.0, -1.0],
        )
        .is_none());
    }
}

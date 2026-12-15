use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use glam::{EulerRot, Mat4, Quat, Vec3};
use sector0_data::geo::{GeoBone, GeoCorner, GeoCube, GeoModel, GeoPolyMesh, GeoPolys, GeoUv};
use sector0_data::vehicle::{TrackSideDef, VehicleSpec};
use sector0_protocol::messages::EXT_FLAG_POD_RELOADING;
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
    pub pod_crane_bone: Option<usize>,
    pub pod_box_bone: Option<usize>,
    /// True for `turret_yaw_bone` and all its descendants (hidden on hull when detached).
    pub turret_subtree: Vec<bool>,
    /// True for static `belt_bone_to_hide` bones and descendants (hidden when animated track links render).
    pub belt_subtree: Vec<bool>,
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
        let pod_crane_bone = spec
            .indirect_fire
            .as_ref()
            .and_then(|i| i.pod_reload.as_ref())
            .and_then(|pr| pr.crane_bone.as_deref())
            .and_then(find);
        let pod_box_bone = spec
            .indirect_fire
            .as_ref()
            .and_then(|i| i.pod_reload.as_ref())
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
            pod_crane_bone,
            pod_box_bone,
            turret_subtree: vec![false; mesh.bones.len()],
            belt_subtree: vec![false; mesh.bones.len()],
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
            pod_crane_bone: None,
            pod_box_bone: None,
            turret_subtree: vec![false; mesh.bones.len()],
            belt_subtree: vec![false; mesh.bones.len()],
        }
    };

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

    // HIMARS / MLRS pod-swap reload crane & pod lift animation.
    if (record.ext_flags & EXT_FLAG_POD_RELOADING) != 0 {
        let arch = (record.smooth_pod_reload_progress().clamp(0.0, 1.0) * std::f32::consts::PI).sin();
        if roles.pod_crane_bone == Some(idx) {
            offset_m.z += (arch * 12.0) / u_per_m;
            offset_m.y += (arch * 3.0) / u_per_m;
        } else if roles.pod_box_bone == Some(idx) {
            offset_m.y += (arch * 5.0) / u_per_m;
        }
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
}

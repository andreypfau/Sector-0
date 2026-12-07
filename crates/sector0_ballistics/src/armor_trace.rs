use std::cmp::Ordering;
use std::collections::BTreeMap;

use glam::{DVec3, EulerRot, Mat4, Quat, Vec3};
use sector0_data::geo::{DestructibleDecoCube, GeoModel, bedrock_rotation_to_quat};
use sector0_data::vehicle::{VehicleSpec, WheelSide};

/// Extra pose inputs for deployable stabilizers, wheeled steering, and per-axle suspension.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BonePoseExtras {
    pub deploy_progress: f32,
    pub steer_angle_rad: f32,
    pub wheel_offsets_left_u: [f32; 7],
    pub wheel_offsets_right_u: [f32; 7],
}

/// World-space transforms for every bone in a vehicle's posed skeleton.
///
/// Each bone matrix transforms `.geo.json` rest-pose coordinates (`16 u = 1 m`, with Bedrock's
/// X-mirroring where left is `+X` and right is `-X`) directly into right-handed world coordinates
/// (meters, `-X` left, `+X` right, `+Y` up, `-Z` forward).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BoneWorldTransforms {
    chassis_pos: DVec3,
    chassis_rot: Quat,
    turret_yaw_rad: f32,
    turret_pitch_rad: f32,
    rcws_yaw_rad: f32,
    rcws_pitch_rad: f32,
    bones: BTreeMap<String, Mat4>,
    // Chassis-translation-subtracted matrices preserve sub-millimeter f32 precision far from origin.
    relative_bones: BTreeMap<String, Mat4>,
}

impl BoneWorldTransforms {
    /// Creates an empty transform map centered at the world origin.
    pub fn new() -> Self {
        Self {
            chassis_pos: DVec3::ZERO,
            chassis_rot: Quat::IDENTITY,
            turret_yaw_rad: 0.0,
            turret_pitch_rad: 0.0,
            rcws_yaw_rad: 0.0,
            rcws_pitch_rad: 0.0,
            bones: BTreeMap::new(),
            relative_bones: BTreeMap::new(),
        }
    }

    /// Converts `.geo.json` bone hierarchy + live chassis/turret/gun/RCWS pose into world space,
    /// mirroring X from `.geo.json` convention into right-handed world space and scaling by `1 / units_per_meter`.
    #[allow(clippy::too_many_arguments)]
    pub fn from_vehicle_pose(
        geo: &GeoModel,
        spec: &VehicleSpec,
        chassis_pos: DVec3,
        chassis_rot: Quat,
        turret_yaw_rad: f32,
        turret_pitch_rad: f32,
        rcws_yaw_rad: f32,
        rcws_pitch_rad: f32,
    ) -> Self {
        Self::from_vehicle_pose_with_extras(
            geo,
            spec,
            chassis_pos,
            chassis_rot,
            turret_yaw_rad,
            turret_pitch_rad,
            rcws_yaw_rad,
            rcws_pitch_rad,
            BonePoseExtras::default(),
        )
    }

    /// Same as [`Self::from_vehicle_pose`], also applying deployable bone animations,
    /// wheeled steering yaw, and per-axle wheel suspension offsets.
    #[allow(clippy::too_many_arguments)]
    pub fn from_vehicle_pose_with_extras(
        geo: &GeoModel,
        spec: &VehicleSpec,
        chassis_pos: DVec3,
        chassis_rot: Quat,
        turret_yaw_rad: f32,
        turret_pitch_rad: f32,
        rcws_yaw_rad: f32,
        rcws_pitch_rad: f32,
        extras: BonePoseExtras,
    ) -> Self {
        let safe_pos = if chassis_pos.is_finite() {
            chassis_pos
        } else {
            DVec3::ZERO
        };
        let safe_rot = if chassis_rot.is_finite() && chassis_rot.length_squared() > 1e-8 {
            chassis_rot.normalize()
        } else {
            Quat::IDENTITY
        };
        let t_yaw = finite_or(turret_yaw_rad, 0.0);
        let t_pitch = finite_or(turret_pitch_rad, 0.0);
        let r_yaw = finite_or(rcws_yaw_rad, 0.0);
        let r_pitch = finite_or(rcws_pitch_rad, 0.0);
        let u_per_m = if spec.units_per_meter.is_finite() && spec.units_per_meter > 0.0 {
            spec.units_per_meter
        } else {
            16.0
        };
        let inv_u = 1.0 / u_per_m;

        let mut geo_cache: Vec<Option<Mat4>> = vec![None; geo.bones.len()];
        let mut visiting: Vec<bool> = vec![false; geo.bones.len()];

        for idx in 0..geo.bones.len() {
            resolve_geo_bone(
                idx,
                geo,
                spec,
                t_yaw,
                t_pitch,
                r_yaw,
                r_pitch,
                &extras,
                &mut visiting,
                &mut geo_cache,
            );
        }

        // Mirror X (`+X_geo` left -> `-X_world` left) and scale `u -> m`.
        let rot_scale_mirror =
            Mat4::from_quat(safe_rot) * Mat4::from_scale(Vec3::new(-inv_u, inv_u, inv_u));
        let world_offset = Mat4::from_translation(safe_pos.as_vec3());

        let mut bones = BTreeMap::new();
        let mut relative_bones = BTreeMap::new();
        for (idx, bone) in geo.bones.iter().enumerate() {
            if let Some(m_geo) = geo_cache.get(idx).copied().flatten() {
                let rel_mat = rot_scale_mirror * m_geo;
                let world_mat = world_offset * rel_mat;
                bones.insert(bone.name.clone(), world_mat);
                relative_bones.insert(bone.name.clone(), rel_mat);
            }
        }

        Self {
            chassis_pos: safe_pos,
            chassis_rot: safe_rot,
            turret_yaw_rad: t_yaw,
            turret_pitch_rad: t_pitch,
            rcws_yaw_rad: r_yaw,
            rcws_pitch_rad: r_pitch,
            bones,
            relative_bones,
        }
    }

    /// Computes a single bone's world `Mat4` by walking only its ancestor chain (zero heap allocations
    /// or `BTreeMap` construction), matching [`Self::from_vehicle_pose_with_extras`] identically.
    #[allow(clippy::too_many_arguments)]
    pub fn single_bone_world_mat(
        geo: &GeoModel,
        spec: &VehicleSpec,
        bone_name: &str,
        chassis_pos: DVec3,
        chassis_rot: Quat,
        turret_yaw_rad: f32,
        turret_pitch_rad: f32,
        rcws_yaw_rad: f32,
        rcws_pitch_rad: f32,
        extras: &BonePoseExtras,
    ) -> Option<Mat4> {
        let target_idx = geo.bone_index(bone_name)?;
        let mut chain = [0usize; 16];
        let mut len = 0usize;
        let mut cur = Some(target_idx);
        while let Some(idx) = cur {
            if len >= chain.len() || chain[..len].contains(&idx) {
                return None;
            }
            chain[len] = idx;
            len += 1;
            cur = match geo.bones.get(idx)?.parent.as_deref() {
                Some(parent_name) => Some(geo.bone_index(parent_name)?),
                None => None,
            };
        }

        let safe_pos = if chassis_pos.is_finite() {
            chassis_pos
        } else {
            DVec3::ZERO
        };
        let safe_rot = if chassis_rot.is_finite() && chassis_rot.length_squared() > 1e-8 {
            chassis_rot.normalize()
        } else {
            Quat::IDENTITY
        };
        let t_yaw = finite_or(turret_yaw_rad, 0.0);
        let t_pitch = finite_or(turret_pitch_rad, 0.0);
        let r_yaw = finite_or(rcws_yaw_rad, 0.0);
        let r_pitch = finite_or(rcws_pitch_rad, 0.0);
        let u_per_m = if spec.units_per_meter.is_finite() && spec.units_per_meter > 0.0 {
            spec.units_per_meter
        } else {
            16.0
        };
        let inv_u = 1.0 / u_per_m;

        let mut m_geo = Mat4::IDENTITY;
        for &idx in chain[..len].iter().rev() {
            let bone = geo.bones.get(idx)?;
            m_geo *= local_geo_bone_mat(bone, spec, t_yaw, t_pitch, r_yaw, r_pitch, extras);
        }
        let rot_scale_mirror =
            Mat4::from_quat(safe_rot) * Mat4::from_scale(Vec3::new(-inv_u, inv_u, inv_u));
        Some(Mat4::from_translation(safe_pos.as_vec3()) * (rot_scale_mirror * m_geo))
    }

    /// Inserts or replaces a bone's world transform matrix.
    pub fn insert(&mut self, bone_name: impl Into<String>, world_mat: Mat4) {
        let name = bone_name.into();
        let rel = Mat4::from_translation((-self.chassis_pos).as_vec3()) * world_mat;
        self.bones.insert(name.clone(), world_mat);
        self.relative_bones.insert(name, rel);
    }

    /// Removes `root_bone` and all descendant bones (e.g. after catastrophic turret detachment).
    pub fn remove_bone_subtree(&mut self, geo: &GeoModel, root_bone: &str) {
        let max_depth = geo.bones.len();
        for bone in &geo.bones {
            let mut cur = Some(bone.name.as_str());
            let mut depth = 0;
            while let Some(name) = cur {
                if name == root_bone {
                    self.bones.remove(&bone.name);
                    self.relative_bones.remove(&bone.name);
                    break;
                }
                depth += 1;
                if depth >= max_depth {
                    break;
                }
                cur = geo.find_bone(name).and_then(|b| b.parent.as_deref());
            }
        }
    }

    /// Returns the world `Mat4` for `bone_name`, if present.
    pub fn get(&self, bone_name: &str) -> Option<Mat4> {
        self.bones.get(bone_name).copied()
    }

    /// Returns the full map of bone names to world `Mat4` matrices.
    pub fn world_bones(&self) -> &BTreeMap<String, Mat4> {
        &self.bones
    }

    pub fn chassis_pos(&self) -> DVec3 {
        self.chassis_pos
    }

    pub fn chassis_rot(&self) -> Quat {
        self.chassis_rot
    }

    pub fn turret_yaw_rad(&self) -> f32 {
        self.turret_yaw_rad
    }

    pub fn turret_pitch_rad(&self) -> f32 {
        self.turret_pitch_rad
    }

    pub fn rcws_yaw_rad(&self) -> f32 {
        self.rcws_yaw_rad
    }

    pub fn rcws_pitch_rad(&self) -> f32 {
        self.rcws_pitch_rad
    }

    /// Converts a world-space point (meters) into hull-local coordinates (meters) for `XRayHitMsg`.
    pub fn world_to_hull_local(&self, world_point: DVec3) -> [f32; 3] {
        let rel = (world_point - self.chassis_pos).as_vec3();
        (self.chassis_rot.inverse() * rel).to_array()
    }

    /// Converts a world-space point (meters) into `.geo.json` bone-local units (`16 u = 1 m`) for decals.
    pub fn world_to_bone_local(&self, bone_name: &str, world_point: DVec3) -> Option<[f32; 3]> {
        let bone_rel = self.relative_bone(bone_name)?;
        if !bone_rel.is_finite() || bone_rel.determinant().abs() < 1e-12 {
            return None;
        }
        let rel = (world_point - self.chassis_pos).as_vec3();
        let local = bone_rel.inverse().transform_point3(rel);
        local.is_finite().then(|| local.to_array())
    }

    /// Converts a world-space unit normal into `.geo.json` bone-local direction for decals.
    pub fn world_normal_to_bone_local(
        &self,
        bone_name: &str,
        world_normal: Vec3,
    ) -> Option<[f32; 3]> {
        let bone_rel = self.relative_bone(bone_name)?;
        if !bone_rel.is_finite() || bone_rel.determinant().abs() < 1e-12 {
            return None;
        }
        let local = bone_rel
            .inverse()
            .transform_vector3(world_normal)
            .normalize_or_zero();
        (local.is_finite() && local.length_squared() > 1e-6).then(|| local.to_array())
    }

    pub(crate) fn relative_bone(&self, bone_name: &str) -> Option<Mat4> {
        self.relative_bones.get(bone_name).copied()
    }
}

/// Ray intersection against a single armor plate OBB in world space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlateHit {
    pub plate_index: usize,
    pub t_enter: f32,
    pub t_exit: f32,
    pub entry_world: DVec3,
    pub exit_world: DVec3,
    pub normal_world: Vec3,
    pub incidence_deg: f32,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ObbHit {
    pub t_enter: f32,
    pub t_exit: f32,
    pub normal_world: Vec3,
}

/// Traces a world-space ray `(ray_origin, ray_dir)` against all armor plate OBBs on `spec`,
/// returning hits sorted along the ray by `t_enter` ascending (at most one hit per plate).
pub fn trace_armor_layers(
    spec: &VehicleSpec,
    bones: &BoneWorldTransforms,
    ray_origin: DVec3,
    ray_dir: DVec3,
) -> Vec<PlateHit> {
    if !ray_origin.is_finite() || !ray_dir.is_finite() || ray_dir.length_squared() <= 1e-12 {
        return Vec::new();
    }

    let dir_d = ray_dir.normalize();
    let dir_f = dir_d.as_vec3();
    let origin_rel = (ray_origin - bones.chassis_pos()).as_vec3();

    let mut hits = Vec::new();
    for (plate_index, plate) in spec.armor_plates.iter().enumerate() {
        let Some(bone_rel) = bones.relative_bone(&plate.parent_bone) else {
            continue;
        };
        let Some(obb) = trace_obb(
            bone_rel,
            plate.center,
            plate.half_extents,
            plate.local_rotation_quat(),
            origin_rel,
            dir_f,
            -0.05,
        ) else {
            continue;
        };
        let cos_raw = (-dir_f).dot(obb.normal_world).clamp(0.0, 1.0);
        let incidence_deg = cos_raw.acos().to_degrees();

        hits.push(PlateHit {
            plate_index,
            t_enter: obb.t_enter,
            t_exit: obb.t_exit,
            entry_world: ray_origin + dir_d * f64::from(obb.t_enter),
            exit_world: ray_origin + dir_d * f64::from(obb.t_exit),
            normal_world: obb.normal_world,
            incidence_deg,
        });
    }

    hits.sort_by(|a, b| {
        a.t_enter
            .partial_cmp(&b.t_enter)
            .unwrap_or(Ordering::Equal)
            .then_with(|| a.plate_index.cmp(&b.plate_index))
    });
    hits
}

/// Ray intersection against a single breakable exterior decorative cube in world space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DecoCubeHit {
    pub bit: u8,
    pub t_enter: f32,
    pub entry_world: DVec3,
    pub normal_world: Vec3,
}

/// Traces a world-space ray against all still-intact breakable decorative cubes on a vehicle,
/// returning hits sorted along the ray by `t_enter` ascending.
pub fn trace_deco_cubes(
    deco_cubes: &[DestructibleDecoCube],
    destroyed_mask: u64,
    bones: &BoneWorldTransforms,
    ray_origin: DVec3,
    ray_dir: DVec3,
    max_dist: f32,
) -> Vec<DecoCubeHit> {
    if deco_cubes.is_empty()
        || !ray_origin.is_finite()
        || !ray_dir.is_finite()
        || ray_dir.length_squared() <= 1e-12
        || !max_dist.is_finite()
        || max_dist <= 0.0
    {
        return Vec::new();
    }
    let dir_d = ray_dir.normalize();
    let dir_f = dir_d.as_vec3();
    let origin_rel = (ray_origin - bones.chassis_pos()).as_vec3();
    let mut hits = Vec::new();

    for dc in deco_cubes {
        if dc.bit >= 64 || ((destroyed_mask >> dc.bit) & 1) != 0 {
            continue;
        }
        let Some(bone_rel) = bones.relative_bone(&dc.parent_bone) else {
            continue;
        };
        let cube_rel = deco_cube_relative_matrix(bone_rel, dc);
        let Some(obb) = trace_obb(
            cube_rel,
            dc.center,
            dc.half_extents,
            Quat::IDENTITY,
            origin_rel,
            dir_f,
            -0.02,
        ) else {
            continue;
        };
        if obb.t_enter <= max_dist {
            hits.push(DecoCubeHit {
                bit: dc.bit,
                t_enter: obb.t_enter,
                entry_world: ray_origin + dir_d * f64::from(obb.t_enter),
                normal_world: obb.normal_world,
            });
        }
    }

    hits.sort_by(|a, b| {
        a.t_enter
            .partial_cmp(&b.t_enter)
            .unwrap_or(Ordering::Equal)
            .then_with(|| a.bit.cmp(&b.bit))
    });
    hits
}

/// Returns a bitmask of intact decorative cubes whose world center falls within `radius_m`
/// of `blast_world` (used for localized HE/HEAT blast shedding of nearby rack bars/louvers).
pub fn collect_blast_deco_bits(
    deco_cubes: &[DestructibleDecoCube],
    destroyed_mask: u64,
    bones: &BoneWorldTransforms,
    blast_world: DVec3,
    radius_m: f32,
) -> u64 {
    if deco_cubes.is_empty() || !blast_world.is_finite() || !radius_m.is_finite() || radius_m <= 0.0
    {
        return 0;
    }
    let blast_rel = (blast_world - bones.chassis_pos()).as_vec3();
    let r_sq = radius_m * radius_m;
    let mut mask = 0_u64;
    for dc in deco_cubes {
        if dc.bit >= 64 || ((destroyed_mask >> dc.bit) & 1) != 0 {
            continue;
        }
        let Some(bone_rel) = bones.relative_bone(&dc.parent_bone) else {
            continue;
        };
        let cube_rel = deco_cube_relative_matrix(bone_rel, dc);
        let center_rel = cube_rel.transform_point3(Vec3::from_array(dc.center));
        if (center_rel - blast_rel).length_squared() <= r_sq {
            mask |= 1_u64 << dc.bit;
        }
    }
    mask
}

fn deco_cube_relative_matrix(bone_rel: Mat4, dc: &DestructibleDecoCube) -> Mat4 {
    if dc.rotation_deg[0].abs() > 1e-4
        || dc.rotation_deg[1].abs() > 1e-4
        || dc.rotation_deg[2].abs() > 1e-4
    {
        let p = Vec3::from_array(dc.pivot);
        let q = bedrock_rotation_to_quat(dc.rotation_deg);
        bone_rel * Mat4::from_translation(p) * Mat4::from_quat(q) * Mat4::from_translation(-p)
    } else {
        bone_rel
    }
}

pub(crate) fn trace_obb(
    bone_rel_mat: Mat4,
    center: [f32; 3],
    half_extents: [f32; 3],
    local_rot: Quat,
    ray_origin_rel: Vec3,
    ray_dir: Vec3,
    min_t_enter: f32,
) -> Option<ObbHit> {
    if !center.iter().all(|v| v.is_finite())
        || !half_extents.iter().all(|v| v.is_finite() && *v > 0.0)
        || !local_rot.is_finite()
    {
        return None;
    }

    let mat = bone_rel_mat
        * Mat4::from_translation(Vec3::from_array(center))
        * Mat4::from_quat(local_rot);
    if !mat.is_finite() || mat.determinant().abs() < 1e-12 {
        return None;
    }

    let inv = mat.inverse();
    let o_local = inv.transform_point3(ray_origin_rel);
    let d_local = inv.transform_vector3(ray_dir);

    let mut t_enter = f32::NEG_INFINITY;
    let mut t_exit = f32::INFINITY;
    let mut hit_axis: Option<(usize, f32)> = None;

    for (axis, &h) in half_extents.iter().enumerate() {
        let d = d_local[axis];
        let o = o_local[axis];
        if d.abs() < 1e-8 {
            if o < -h || o > h {
                return None;
            }
            continue;
        }
        let inv_d = 1.0 / d;
        let t1 = (-h - o) * inv_d;
        let t2 = (h - o) * inv_d;
        let (t_min_i, sign_i, t_max_i) = if t1 <= t2 {
            (t1, -1.0_f32, t2)
        } else {
            (t2, 1.0_f32, t1)
        };
        if t_min_i > t_enter {
            t_enter = t_min_i;
            hit_axis = Some((axis, sign_i));
        }
        t_exit = t_exit.min(t_max_i);
        if t_enter > t_exit {
            return None;
        }
    }

    if t_exit <= 1e-5 || t_enter < min_t_enter {
        return None;
    }

    let n_local = match hit_axis {
        Some((0, s)) => Vec3::new(s, 0.0, 0.0),
        Some((1, s)) => Vec3::new(0.0, s, 0.0),
        Some((_, s)) => Vec3::new(0.0, 0.0, s),
        None => return None,
    };
    let n_world = mat.transform_vector3(n_local).normalize_or_zero();
    if !n_world.is_finite() || n_world.length_squared() < 1e-6 {
        return None;
    }

    let t_enter_clamped = t_enter.max(0.0);
    let t_exit_clamped = t_exit.max(t_enter_clamped);
    Some(ObbHit {
        t_enter: t_enter_clamped,
        t_exit: t_exit_clamped,
        normal_world: n_world,
    })
}

#[allow(clippy::too_many_arguments)]
fn resolve_geo_bone(
    idx: usize,
    geo: &GeoModel,
    spec: &VehicleSpec,
    t_yaw: f32,
    t_pitch: f32,
    r_yaw: f32,
    r_pitch: f32,
    extras: &BonePoseExtras,
    visiting: &mut [bool],
    cache: &mut [Option<Mat4>],
) -> Option<Mat4> {
    if let Some(cached) = cache.get(idx).copied().flatten() {
        return Some(cached);
    }
    if visiting.get(idx).copied().unwrap_or(true) {
        return None;
    }
    let bone = geo.bones.get(idx)?;

    if let Some(slot) = visiting.get_mut(idx) {
        *slot = true;
    }

    let parent_mat = match bone.parent.as_deref() {
        Some(parent_name) => {
            let parent_idx = geo.bone_index(parent_name)?;
            resolve_geo_bone(
                parent_idx, geo, spec, t_yaw, t_pitch, r_yaw, r_pitch, extras, visiting, cache,
            )?
        }
        None => Mat4::IDENTITY,
    };

    if let Some(slot) = visiting.get_mut(idx) {
        *slot = false;
    }

    let local = local_geo_bone_mat(bone, spec, t_yaw, t_pitch, r_yaw, r_pitch, extras);
    let mat = parent_mat * local;

    if let Some(slot) = cache.get_mut(idx) {
        *slot = Some(mat);
    }
    Some(mat)
}

#[allow(clippy::too_many_arguments)]
fn local_geo_bone_mat(
    bone: &sector0_data::geo::GeoBone,
    spec: &VehicleSpec,
    t_yaw: f32,
    t_pitch: f32,
    r_yaw: f32,
    r_pitch: f32,
    extras: &BonePoseExtras,
) -> Mat4 {
    let mut q_live = Quat::IDENTITY;
    let mut offset = Vec3::ZERO;
    if bone.name == spec.turret.yaw_bone {
        // World +yaw (CCW, -Z -> -X) mirrors to -yaw in `.geo.json` space.
        q_live *= Quat::from_rotation_y(-t_yaw);
    }
    if bone.name == spec.turret.pitch_bone {
        q_live *= Quat::from_rotation_x(t_pitch);
    }
    if spec.turret.rcws_yaw_bone.as_deref() == Some(bone.name.as_str()) {
        q_live *= Quat::from_rotation_y(-r_yaw);
    }
    if spec.turret.rcws_pitch_bone.as_deref() == Some(bone.name.as_str()) {
        q_live *= Quat::from_rotation_x(r_pitch);
    }

    if let Some(deploy) = spec.deploy.as_ref() {
        for anim in &deploy.animated_bones {
            if anim.bone != bone.name {
                continue;
            }
            let s = deploy_smoothstep(extras.deploy_progress, anim.phase_start, anim.phase_end);
            if s <= 0.0 {
                continue;
            }
            offset += Vec3::new(
                finite_or(anim.deployed_offset_u[0], 0.0),
                finite_or(anim.deployed_offset_u[1], 0.0),
                finite_or(anim.deployed_offset_u[2], 0.0),
            ) * s;
            // Pitch bone elevation is owned solely by `turret_pitch_rad` (avoids HIMARS double-rotation).
            let rx_deg = if anim.bone == spec.turret.pitch_bone {
                0.0
            } else {
                finite_or(anim.deployed_rotation_deg[0], 0.0)
            };
            let ry_deg = finite_or(anim.deployed_rotation_deg[1], 0.0);
            let rz_deg = finite_or(anim.deployed_rotation_deg[2], 0.0);
            if rx_deg.abs() > 1e-4 || ry_deg.abs() > 1e-4 || rz_deg.abs() > 1e-4 {
                q_live *= Quat::from_euler(
                    EulerRot::YXZ,
                    (-ry_deg * s).to_radians(),
                    (rx_deg * s).to_radians(),
                    (-rz_deg * s).to_radians(),
                );
            }
        }
    }

    if let Some(wheeled) = spec.wheeled.as_ref()
        && let Some(wheel) = wheeled.wheels.iter().find(|w| w.bone == bone.name)
    {
        let axle = usize::from(wheel.axle_index);
        let raw_off = match wheel.side {
            WheelSide::Left => extras
                .wheel_offsets_left_u
                .get(axle)
                .copied()
                .unwrap_or(0.0),
            WheelSide::Right => extras
                .wheel_offsets_right_u
                .get(axle)
                .copied()
                .unwrap_or(0.0),
        };
        let travel_up = finite_or(wheel.suspension_travel_up, 0.0).max(0.0);
        let travel_down = finite_or(wheel.suspension_travel_down, 0.0).max(0.0);
        offset.y += finite_or(raw_off, 0.0).clamp(-travel_down, travel_up);
        if wheel.steerable {
            let steer = finite_or(extras.steer_angle_rad, 0.0);
            if steer.abs() > 1e-6 {
                // Positive steer turns right (world CW yaw `-steer`), which mirrors to `+steer` in `.geo.json`.
                q_live *= Quat::from_rotation_y(steer);
            }
        }
    }

    let pivot = Vec3::from_array(bone.pivot);
    let rot = q_live * bone.rotation_quat();
    Mat4::from_translation(pivot + offset) * Mat4::from_quat(rot) * Mat4::from_translation(-pivot)
}

fn deploy_smoothstep(progress: f32, phase_start: f32, phase_end: f32) -> f32 {
    let p = finite_or(progress, 0.0).clamp(0.0, 1.0);
    let start = finite_or(phase_start, 0.0).clamp(0.0, 1.0);
    let end = finite_or(phase_end, 1.0).clamp(0.0, 1.0);
    if p <= start {
        return 0.0;
    }
    if p >= end || end <= start + 1e-6 {
        return 1.0;
    }
    let t = ((p - start) / (end - start)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn finite_or(val: f32, fallback: f32) -> f32 {
    if val.is_finite() { val } else { fallback }
}

use super::{
    GeoDrawBatch, GeoInstanceGpu, GpuGeoRegistry, VehicleBoneRoles, avatar, load_geo_asset, local,
    peer, pose, upload_geo_asset,
};
use glam::{Mat4, Quat, Vec3};
use sector0_protocol::messages::{
    BodyZone, MUTILATION_STAGE_CRUSHED, MUTILATION_STAGE_DESTROYED, MUTILATION_STAGE_PARTIAL,
    mutilation_stage,
};
use std::path::Path;

#[derive(Clone)]
pub(super) struct PeerDraw {
    pub local: Option<Box<local::Appearance>>,
    pub flinch: Option<super::fall::Flinch>,
    pub fallen: Option<Box<avatar::Palette>>,
    pub skin: peer::Skin,
    pub pose: peer::Pose,
    pub entity: u32,
    pub pos: [f64; 3],
    pub yaw: f32,
    pub weapon: String,
    pub attachments: [String; 5],
    pub light: [f32; 2],
    pub length: f32,
    pub destroyed_mask: u8,
    pub mutilation_mask: u16,
    pub crushed: bool,
}

const CRUSH_FLATTEN_SCALE: Vec3 = Vec3::new(1.30, 0.18, 1.30);

fn bone_zone(bone_idx: usize) -> BodyZone {
    match bone_idx {
        0..=1 => BodyZone::Head,
        2..=3 => BodyZone::Thorax,
        4 => BodyZone::Stomach,
        5..=7 => BodyZone::RightArm,
        8..=10 => BodyZone::LeftArm,
        11..=13 => BodyZone::RightLeg,
        _ => BodyZone::LeftLeg,
    }
}

fn is_bone_crushed(bone_idx: usize, mutilation_mask: u16, crushed: bool) -> bool {
    mutilation_stage(mutilation_mask, bone_zone(bone_idx)) == MUTILATION_STAGE_CRUSHED
        || (crushed && mutilation_mask == 0)
}

fn apply_per_zone_crush(
    bones: &avatar::Palette,
    mutilation_mask: u16,
    crushed: bool,
) -> avatar::Palette {
    let flatten = Mat4::from_scale(CRUSH_FLATTEN_SCALE);
    let mut out = *bones;
    for (idx, mat) in out.iter_mut().enumerate() {
        if is_bone_crushed(idx, mutilation_mask, crushed) {
            *mat = flatten * *mat;
        }
    }
    out
}

fn headgear_hidden(destroyed_mask: u8, mutilation_mask: u16) -> bool {
    mutilation_stage(mutilation_mask, BodyZone::Head) >= MUTILATION_STAGE_PARTIAL
        || (destroyed_mask & 0x01) != 0
}

fn gear_flap_bones(
    mesh: &crate::geo_mesh::BakedGeoMesh,
    slot_idx: usize,
    gear_flags: u8,
) -> Vec<Mat4> {
    use sector0_protocol::messages::{
        GEAR_FLAG_BACK_FLAP_OPEN, GEAR_FLAG_BACKPACK_OPEN, GEAR_FLAG_FRONT_FLAP_OPEN,
    };
    let front_open = slot_idx == 1 && (gear_flags & GEAR_FLAG_FRONT_FLAP_OPEN) != 0;
    let back_open = slot_idx == 1 && (gear_flags & GEAR_FLAG_BACK_FLAP_OPEN) != 0;
    let top_open = slot_idx == 2 && (gear_flags & GEAR_FLAG_BACKPACK_OPEN) != 0;
    if !front_open && !back_open && !top_open {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(mesh.bones.len());
    for bone in &mesh.bones {
        let angle_rad = match bone.name.as_str() {
            "flap_front" if front_open => 112.0_f32.to_radians(),
            "flap_back" if back_open => -112.0_f32.to_radians(),
            "flap_top" if top_open => -105.0_f32.to_radians(),
            _ => 0.0,
        };
        if angle_rad.abs() > 1e-4 {
            let pivot = bone.pivot_m;
            let rot = Quat::from_rotation_x(angle_rad);
            out.push(
                Mat4::from_translation(pivot)
                    * Mat4::from_quat(rot)
                    * Mat4::from_translation(-pivot),
            );
        } else {
            out.push(Mat4::IDENTITY);
        }
    }
    out
}

fn solve_unarmed_body(
    pose: peer::Pose,
    slim: bool,
    view: local::View,
    vest: bool,
) -> avatar::Palette {
    if matches!(view, local::View::First { .. }) && (pose.ledge.is_some() || pose.roll.is_some()) {
        sector0_medical::body_pose::locomotion::eye_motion(
            pose::base_motion(pose, slim),
            pose.roll.map(crate::infantry::roll::Roll::turn),
            pose.palm_side,
            vest,
        )
    } else {
        pose::unarmed(pose, slim)
    }
}

impl PeerDraw {
    pub fn preload(
        &self,
        reg: &mut GpuGeoRegistry,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        root: &Path,
    ) {
        if !reg.assets.contains_key(&self.skin.key) {
            let Some(mut rgba) = image::RgbaImage::from_raw(64, 64, self.skin.pixels.to_vec())
            else {
                return;
            };
            let mesh = match self.local.as_deref().map(|l| l.view) {
                view if self.pose.cab.is_some() => {
                    let first = matches!(view, Some(local::View::First { .. }));
                    avatar::seated_skin(self.skin.slim, first, &mut rgba)
                }
                Some(local::View::First { arms }) => {
                    avatar::visible_skin(self.skin.slim, Some(arms))
                }
                _ if self.destroyed_mask != 0 || self.mutilation_mask != 0 || self.crushed => {
                    avatar::dismembered_skin(
                        self.skin.slim,
                        self.destroyed_mask,
                        self.mutilation_mask,
                        self.crushed,
                        &mut rgba,
                    )
                }
                _ => avatar::skin_mesh(self.skin.slim),
            };
            let gpu = upload_geo_asset(
                device,
                queue,
                &reg.texture_layout,
                &reg.sampler,
                &self.skin.key,
                mesh,
                VehicleBoneRoles::default(),
                rgba,
            );
            reg.assets.insert(self.skin.key.clone(), gpu);
        }
        if self.pose.operator.worn > 0. && !reg.assets.contains_key("equip:fpv_goggles") {
            let key = "equip:fpv_goggles";
            let asset = load_geo_asset(device, queue, &reg.texture_layout, &reg.sampler, root, key);
            reg.assets.insert(key.to_owned(), asset);
        }
        super::medicine::visit_layers(self.pose, |_, key, _| {
            if !reg.assets.contains_key(key) {
                let gpu =
                    load_geo_asset(device, queue, &reg.texture_layout, &reg.sampler, root, key);
                reg.assets.insert(key.to_owned(), gpu);
            }
        });
        let gear = self.local.iter().flat_map(|l| l.gear.iter());
        let held = std::iter::once(&self.weapon)
            .chain(&self.attachments)
            .filter(|_| !self.weapon.is_empty());
        for key in gear.chain(held).filter(|s| !s.is_empty()) {
            if !reg.assets.contains_key(key) {
                let gpu =
                    load_geo_asset(device, queue, &reg.texture_layout, &reg.sampler, root, key);
                reg.assets.insert(key.clone(), gpu);
            }
        }
    }

    pub fn append(
        &self,
        reg: &GpuGeoRegistry,
        section: [i32; 3],
        gear_flags: u8,
        instances: &mut Vec<GeoInstanceGpu>,
        matrices: &mut Vec<[[f32; 4]; 4]>,
        batches: &mut Vec<GeoDrawBatch>,
    ) -> Option<super::fx::Origins> {
        let pos = Vec3::new(
            (self.pos[0] - f64::from(section[0]) * 16.) as f32,
            (self.pos[1] - f64::from(section[1]) * 16.) as f32,
            (self.pos[2] - f64::from(section[2]) * 16.) as f32,
        );
        let root = Mat4::from_rotation_translation(Quat::from_rotation_y(self.yaw), pos);
        let view = self
            .local
            .as_deref()
            .map(|l| l.view)
            .unwrap_or(local::View::World);
        let seated = if let Some(rider) = self.pose.cab {
            Some(rider.packed_pose(reg, instances, matrices, batches, self.skin.slim)?)
        } else {
            None
        };
        let mut push =
            |key: &str, id: u32, model: Mat4, bones: &[Mat4]| {
                let Some(asset) = reg.assets.get(key).and_then(Option::as_ref) else {
                    return;
                };
                let caster_id = id | (self.entity & 0x00ff_ffff);
                let offset = matrices.len() as u32;
                if let Some(hit) = self.flinch.filter(|_| key == self.skin.key) {
                    matrices.extend(bones.iter().enumerate().map(|(i, m)| {
                        (Mat4::from_translation(hit.offset(i)) * *m).to_cols_array_2d()
                    }));
                } else {
                    matrices.extend(bones.iter().map(Mat4::to_cols_array_2d));
                }
                matrices.resize(
                    matrices.len() + asset.baked.bones.len().max(1).saturating_sub(bones.len()),
                    Mat4::IDENTITY.to_cols_array_2d(),
                );
                let instance_index = instances.len() as u32;
                let m = model.to_cols_array_2d();
                let normal_mat = if self.crushed || self.mutilation_mask != 0 {
                    let m3 = glam::Mat3::from_mat4(model);
                    let det = m3.determinant();
                    if det.is_finite() && det.abs() > 1e-6 {
                        Mat4::from_mat3(m3.inverse().transpose()).to_cols_array_2d()
                    } else {
                        m
                    }
                } else {
                    m
                };
                let prev = reg.prev_hulls.get(&caster_id).copied().unwrap_or(model);
                instances.push(GeoInstanceGpu {
                    hull_from_model: m,
                    prev_hull_from_model: prev.to_cols_array_2d(),
                    hull_normal_mat: normal_mat,
                    // The intact shadow model must not block the player's own
                    // spotlight. Visible skin keeps the usual material id.
                    meta: [
                        offset,
                        0,
                        0,
                        if view == local::View::Shadow {
                            crate::infantry::state::LOCAL_PLAYER_CASTER_ID
                        } else {
                            caster_id
                        },
                    ],
                    light_heat: [self.light[0], self.light[1], 0.74, 0.],
                });
                let rel_p = model.w_axis.truncate();
                batches.push(GeoDrawBatch {
                    spec_id: key.to_owned(),
                    instance_index,
                    caster_id: match view {
                        local::View::World => caster_id,
                        local::View::Shadow => 0x8000_0000 | (caster_id & 0x00ff_ffff),
                        local::View::First { .. } => 0x8d00_0000 | (caster_id & 0x00ff_ffff),
                    },
                    is_track_links: false,
                    cull_sphere: [rel_p.x, rel_p.y + 1.0, rel_p.z, 3.5],
                });
            };
        if let Some((hull, body)) = seated {
            push(&self.skin.key, 0x8100_0000, hull, &body);
            return None;
        }
        let operator = self.pose.operator;
        let wearable = self.pose.gear_gesture.and_then(|play| {
            if self.fallen.is_some() || !self.weapon.is_empty() || self.pose.treatment.is_some() {
                return None;
            }
            let local = self.local.as_deref()?;
            let key = local.gear.get(play.slot())?;
            reg.assets.get(key)?.as_ref()?;
            play.sample(
                &local.gear,
                pose::base_motion(self.pose, self.skin.slim),
                matches!(view, local::View::First { arms: true }),
            )
        });
        let mut equipment = |body: &avatar::Palette, roll: Option<(usize, Vec3, f32)>| {
            super::medicine::visit_layers(self.pose, |zone, key, w| {
                if matches!(view, local::View::First { .. })
                    && (zone == 0
                        || (matches!(view, local::View::First { arms: false })
                            && (zone == 3 || zone == 4)))
                {
                    return;
                }
                let id = 0x5100_0000 + ((zone as u32) << 24);
                if key == super::medicine::wrap::KEY {
                    if let Some(strip) =
                        super::medicine::wrap::draw_frames(body, zone, w, self.skin.slim, roll)
                    {
                        push(key, id, root, &strip);
                    }
                } else {
                    let anchor = super::medicine::layer_frame(body, zone, key, w, self.skin.slim);
                    push(key, id, root * anchor, &[]);
                }
            });
            let neck = body[1];
            if let Some(local) = &self.local {
                let chest = body[2] * Mat4::from_translation(Vec3::NEG_Y * 0.75);
                let pack_z = if local.gear[1].is_empty() { 0. } else { 0.085 };
                let anchors = [
                    neck,
                    chest,
                    chest * Mat4::from_translation(Vec3::Z * pack_z),
                ];
                let head_hidden = headgear_hidden(self.destroyed_mask, self.mutilation_mask);
                let torso_torn = !self.crushed
                    && ((mutilation_stage(self.mutilation_mask, BodyZone::Thorax)
                        == MUTILATION_STAGE_DESTROYED
                        && mutilation_stage(self.mutilation_mask, BodyZone::Stomach)
                            == MUTILATION_STAGE_DESTROYED)
                        || (self.destroyed_mask & 0x06) == 0x06);
                for ((idx, (key, anchor)), id) in local
                    .gear
                    .iter()
                    .zip(anchors)
                    .enumerate()
                    .zip([0x7300_0000, 0x7400_0000, 0x7500_0000])
                {
                    if idx == 0 && head_hidden {
                        continue;
                    }
                    if idx >= 1 && torso_torn {
                        continue;
                    }
                    if let Some((slot, display)) = &wearable
                        && *slot == idx
                    {
                        // The animated item replaces the normal socket. Do
                        // not draw a second copy, even while the helmet hides.
                        if display.show {
                            let mut bones = Vec::new();
                            if idx == 2
                                && let Some(asset) = reg.assets.get(key).and_then(Option::as_ref)
                            {
                                bones.extend(
                                    asset.baked.bones.iter().map(|b| display.bone(&b.name)),
                                );
                            }
                            push(key, id, root * display.root, &bones);
                        }
                    } else if !key.is_empty() {
                        let bones = if gear_flags != 0
                            && (idx == 1 || idx == 2)
                            && let Some(asset) = reg.assets.get(key).and_then(Option::as_ref)
                        {
                            gear_flap_bones(&asset.baked, idx, gear_flags)
                        } else {
                            Vec::new()
                        };
                        push(key, id, root * anchor, &bones);
                    }
                }
            }
            let key = "equip:fpv_goggles";
            if operator.worn > 0.001
                && !headgear_hidden(self.destroyed_mask, self.mutilation_mask)
                && let Some(asset) = reg.assets.get(key).and_then(Option::as_ref)
            {
                push(
                    key,
                    0x8900_0000,
                    root * operator.headgear(neck),
                    &operator.bones(&asset.baked),
                );
            }
        };
        if let Some(bones) = &self.fallen {
            let crushed_bones = apply_per_zone_crush(bones, self.mutilation_mask, self.crushed);
            equipment(&crushed_bones, None);
            let skin_id = if self.local.is_some() {
                0x8100_0000
            } else {
                0x8c00_0000
            };
            push(&self.skin.key, skin_id, root, &crushed_bones);
            return None;
        }
        if let Some((_, display)) = &wearable {
            equipment(&display.body, None);
            push(&self.skin.key, 0x8100_0000, root, &display.body);
            return None;
        }
        if let Some(action) = self.pose.treatment {
            let (mut body, mut prop) = action.solve(self.pose, self.skin.slim);
            if matches!(view, local::View::First { .. }) {
                action.fit_to_eye(&mut body, self.pose);
                action.present_knee(&mut body, &mut prop, self.pose, self.skin.slim);
                prop = action.eye_prop(&body, self.pose, self.skin.slim, prop);
            }
            equipment(&body, action.roll(prop));
            push(&self.skin.key, 0x8100_0000, root, &body);
            if let Some(asset) = reg.assets.get(&self.weapon).and_then(Option::as_ref) {
                let mut bones = crate::infantry::anim::evaluate_weapon_bones(
                    &asset.baked,
                    &asset.clips,
                    action.clip(),
                );
                let prop = if let Some(face) = self.pose.aid {
                    action.on_surface(&body, prop, &asset.baked, &bones, face)
                } else {
                    action.held_prop(&body, self.skin.slim, prop, &asset.baked, &bones)
                };
                action.held_detail(&body, prop, &asset.baked, &mut bones);
                push(&self.weapon, 0x8200_0000, root * prop, &bones);
            }
            return None;
        }
        if self.weapon.is_empty() {
            let vest = self.local.as_ref().is_some_and(|l| !l.gear[1].is_empty());
            let body = solve_unarmed_body(self.pose, self.skin.slim, view, vest);
            equipment(&body, None);
            push(
                &self.skin.key,
                if self.pose.native_body {
                    0x8000_0000
                } else {
                    0x8100_0000
                },
                root,
                &body,
            );
            return None;
        }
        if let Some(device) = operator.held.filter(|_| self.pose.item.is_none()) {
            let (body, prop) = pose::carrying_device(self.pose, self.skin.slim, device);
            equipment(&body, None);
            push(&self.skin.key, 0x8100_0000, root, &body);
            if let Some(asset) = reg.assets.get(&self.weapon).and_then(Option::as_ref) {
                let rest = operator.bones(&asset.baked);
                push(&self.weapon, 0x8200_0000, root * prop, &rest);
            }
            return None;
        }
        let Some(gun) = reg.assets.get(&self.weapon).and_then(Option::as_ref) else {
            let body = pose::unarmed(self.pose, self.skin.slim);
            equipment(&body, None);
            push(&self.skin.key, 0x8100_0000, root, &body);
            return None;
        };
        if let Some(action) = self.pose.item {
            let (body, prop) = pose::using_item(self.pose, self.skin.slim, action);
            equipment(&body, None);
            let bones = action.bones(&gun.baked, &gun.clips);
            push(&self.skin.key, 0x8100_0000, root, &body);
            push(&self.weapon, 0x8200_0000, root * prop, &bones);
            return None;
        }
        let solved = if let Some(ref rmotion) = gun.range10 {
            let grip_key = &self.attachments[2];
            let grip_baked = (!grip_key.is_empty())
                .then(|| reg.assets.get(grip_key).and_then(Option::as_ref).map(|a| &a.baked))
                .flatten();
            let grip_id = grip_key.strip_prefix("attach:").unwrap_or(grip_key);
            pose::solve_range10_with_grip(
                self.pose,
                self.skin.slim,
                &gun.baked,
                rmotion,
                grip_baked,
                grip_id,
                !self.attachments[0].is_empty(),
            )
        } else {
            let scale = pose::weapon_scale_3p(self.length, gun.span);
            pose::solve(
                self.pose,
                self.skin.slim,
                &gun.baked,
                &gun.clips,
                !self.attachments[0].is_empty(),
                scale,
                gun.rear,
            )
        };
        equipment(&solved.body, None);
        push(&self.skin.key, 0x8100_0000, root, &solved.body);
        // The carried mesh stays attached throughout a vault. During a tall
        // climb the shared pose solver parks it on the avatar's back.
        push(&self.weapon, 0x7200_0000, root * solved.held, &solved.bones);
        for (i, (key, slot)) in self.attachments.iter().zip(solved.slots).enumerate() {
            if !key.is_empty()
                && !(i == 0 && gun.baked.bone_by_name.contains_key("integral_scope"))
                && !(i == 1
                    && gun.range10.is_some()
                    && key.strip_prefix("attach:").is_some_and(|att| {
                        let wid = self.weapon.strip_prefix("weapon:").unwrap_or(&self.weapon);
                        crate::infantry::catalog::is_baked_stock_muzzle(wid, att)
                    }))
                && let Some(local) = slot
            {
                push(
                    key,
                    0x8300_0000 + ((i as u32) << 24),
                    root * solved.held * local,
                    &[],
                );
            }
        }
        if view == local::View::Shadow {
            return None;
        }
        let rot_y = Quat::from_rotation_y(self.yaw);
        let tactical_light = solved.slots[3].or(solved.slots[1]).and_then(|slot_mat| {
            // Place emitter just past the front bezel of `tac_klesh2ps` / `tac_peq15` along rifle -Z.
            let front = reg
                .assets
                .get(&self.attachments[3])
                .and_then(Option::as_ref)
                .map_or(-0.06, |a| a.rear - a.span);
            let local_bezel = slot_mat.transform_point3(Vec3::new(0.0, 0.0, front));
            let local_dir = slot_mat.transform_vector3(Vec3::NEG_Z);
            let world_pos = glam::DVec3::from_array(self.pos)
                + (rot_y * solved.held.transform_point3(local_bezel)).as_dvec3();
            let world_dir = (rot_y * solved.held.transform_vector3(local_dir)).normalize_or_zero();
            (world_pos.is_finite() && world_dir.is_finite() && world_dir.length_squared() > 0.5)
                .then_some((world_pos, world_dir))
        });
        let world_point = |name: &str| {
            let idx = *gun.baked.bone_by_name.get(name)?;
            let local = solved
                .bones
                .get(idx)?
                .transform_point3(gun.baked.bones.get(idx)?.pivot_m);
            let delta = rot_y * solved.held.transform_point3(local);
            Some(glam::DVec3::from_array(self.pos) + delta.as_dvec3())
        };
        let extension = solved.slots[1].and_then(|slot| {
            let key = &self.attachments[1];
            if key.is_empty() || (gun.range10.is_some() && key == "attach:muzzle_ak12_brake") {
                return None;
            }
            let asset = reg.assets.get(key)?.as_ref()?;
            let at = slot.transform_point3(Vec3::Z * (asset.rear - asset.span));
            let delta = rot_y * solved.held.transform_point3(at);
            delta
                .is_finite()
                .then_some(glam::DVec3::from_array(self.pos) + delta.as_dvec3())
        });
        let flash = extension
            .or_else(|| world_point("muzzle_point"))
            .or_else(|| world_point("slot_muzzle"))?;
        let check = self.pose.check_elapsed.and_then(|time| {
            if self.local.is_none() || view != local::View::World {
                return None;
            }
            let point = if let Some(label) =
                crate::infantry::range_asset::check_label(&gun.baked, &solved.bones)
            {
                let offset = rot_y * solved.held.transform_point3(label);
                glam::DVec3::from_array(self.pos) + offset.as_dvec3()
            } else if let Some(sample) =
                crate::infantry::mag_inspect::sample(&gun.baked, Some(time))
            {
                let offset = rot_y * solved.held.transform_point3(sample.label);
                glam::DVec3::from_array(self.pos) + offset.as_dvec3()
            } else {
                world_point("slot_mag")?
            };
            Some((time, point))
        });
        Some(super::fx::Origins {
            flash,
            casing: world_point("eject_port").unwrap_or(flash),
            tactical_light,
            check,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sector0_protocol::messages::set_mutilation_stage;

    fn sample_rigid_palette() -> avatar::Palette {
        std::array::from_fn(|i| {
            let rot = Quat::from_rotation_y(0.15 * i as f32);
            let pos = Vec3::new(0.1 * (i as f32 - 8.0), 0.25 + 0.02 * i as f32, 0.05 * i as f32);
            Mat4::from_rotation_translation(rot, pos)
        })
    }

    #[test]
    fn per_zone_crush_flattens_only_stage3_bones_and_leaves_others_volumetric() {
        let base = sample_rigid_palette();
        let mask = set_mutilation_stage(
            set_mutilation_stage(0, BodyZone::LeftLeg, MUTILATION_STAGE_CRUSHED),
            BodyZone::Thorax,
            MUTILATION_STAGE_PARTIAL,
        );
        let crushed = apply_per_zone_crush(&base, mask, true);
        let expected_det = CRUSH_FLATTEN_SCALE.x * CRUSH_FLATTEN_SCALE.y * CRUSH_FLATTEN_SCALE.z;
        for i in 0..17 {
            let det = glam::Mat3::from_mat4(crushed[i]).determinant();
            if (14..=16).contains(&i) {
                assert!(
                    (det - expected_det).abs() < 1e-4,
                    "Stage-3 LeftLeg bone {i} expected flattened det {expected_det}, got {det}"
                );
                assert!(
                    (crushed[i].w_axis.y - base[i].w_axis.y * 0.18).abs() < 1e-5,
                    "Stage-3 bone {i} Y must flatten by 0.18"
                );
                assert!(
                    (crushed[i].w_axis.x - base[i].w_axis.x * 1.30).abs() < 1e-5,
                    "Stage-3 bone {i} X must spread by 1.30"
                );
                assert!(
                    (crushed[i].w_axis.z - base[i].w_axis.z * 1.30).abs() < 1e-5,
                    "Stage-3 bone {i} Z must spread by 1.30"
                );
            } else {
                assert!(
                    (det - 1.0).abs() < 1e-4,
                    "Non-Stage-3 bone {i} must stay volumetric (det ≈ 1.0), got {det}"
                );
                assert_eq!(crushed[i], base[i]);
            }
        }
    }

    #[test]
    fn legacy_crushed_without_mutilation_mask_flattens_all_bones() {
        let base = sample_rigid_palette();
        let crushed = apply_per_zone_crush(&base, 0, true);
        let expected_det = CRUSH_FLATTEN_SCALE.x * CRUSH_FLATTEN_SCALE.y * CRUSH_FLATTEN_SCALE.z;
        for (i, mat) in crushed.iter().enumerate() {
            let det = glam::Mat3::from_mat4(*mat).determinant();
            assert!(
                (det - expected_det).abs() < 1e-4,
                "legacy crushed bone {i} det={det}"
            );
        }
        // Intact corpse leaves every bone untouched.
        assert_eq!(apply_per_zone_crush(&base, 0, false), base);
    }

    #[test]
    fn headgear_hides_on_head_stage1_or_higher_and_legacy_head_bit() {
        assert!(!headgear_hidden(0, 0));
        assert!(!headgear_hidden(
            0x02,
            set_mutilation_stage(0, BodyZone::Thorax, MUTILATION_STAGE_CRUSHED)
        ));
        assert!(headgear_hidden(
            0,
            set_mutilation_stage(0, BodyZone::Head, MUTILATION_STAGE_PARTIAL)
        ));
        assert!(headgear_hidden(
            0,
            set_mutilation_stage(0, BodyZone::Head, MUTILATION_STAGE_DESTROYED)
        ));
        assert!(headgear_hidden(
            0,
            set_mutilation_stage(0, BodyZone::Head, MUTILATION_STAGE_CRUSHED)
        ));
        assert!(headgear_hidden(0x01, 0));
    }

    #[test]
    fn gear_flap_bones_open_vest_and_backpack_flaps_on_gear_flags() {
        use sector0_protocol::messages::{
            GEAR_FLAG_BACK_FLAP_OPEN, GEAR_FLAG_BACKPACK_OPEN, GEAR_FLAG_FRONT_FLAP_OPEN,
        };
        let root = crate::vehicle::catalog::default_assets_root();
        let load_gear = |id: &str| {
            let path = root.join("gear").join(id).join(format!("{id}.geo.json"));
            let raw = std::fs::read_to_string(&path).expect("read gear geo");
            let model = sector0_data::geo::parse_geo_json(&raw).expect("parse gear geo");
            crate::geo_mesh::bake_geo_model(&model, super::super::GEAR_UPM)
        };

        let vest = load_gear("vest_6b45");
        assert!(gear_flap_bones(&vest, 1, 0).is_empty());
        let front_idx = *vest.bone_by_name.get("flap_front").expect("flap_front");
        let back_idx = *vest.bone_by_name.get("flap_back").expect("flap_back");

        let front_mats = gear_flap_bones(&vest, 1, GEAR_FLAG_FRONT_FLAP_OPEN);
        assert_ne!(front_mats[front_idx], Mat4::IDENTITY);
        assert_eq!(front_mats[back_idx], Mat4::IDENTITY);

        let back_mats = gear_flap_bones(&vest, 1, GEAR_FLAG_BACK_FLAP_OPEN);
        assert_eq!(back_mats[front_idx], Mat4::IDENTITY);
        assert_ne!(back_mats[back_idx], Mat4::IDENTITY);

        let pack = load_gear("backpack_assault_small");
        let top_idx = *pack.bone_by_name.get("flap_top").expect("flap_top");
        assert!(gear_flap_bones(&pack, 2, 0).is_empty());
        let pack_mats = gear_flap_bones(&pack, 2, GEAR_FLAG_BACKPACK_OPEN);
        assert_ne!(pack_mats[top_idx], Mat4::IDENTITY);
        // Vest flags must not open backpack lid.
        assert!(gear_flap_bones(&pack, 2, GEAR_FLAG_FRONT_FLAP_OPEN).is_empty());
    }

    #[test]
    fn first_person_roll_and_parkour_use_eye_motion_for_both_armed_and_unarmed_views() {
        let mut roll = crate::infantry::roll::Roll::from_input(Vec3::NEG_Z, 0.0, 1.0, false);
        roll.elapsed = crate::infantry::roll::Roll::DURATION * 0.45;
        let pose = peer::Pose {
            roll: Some(roll),
            ..Default::default()
        };
        let unarmed_1p = solve_unarmed_body(pose, false, local::View::First { arms: true }, false);
        let armed_1p = solve_unarmed_body(pose, false, local::View::First { arms: false }, false);
        let world_3p = solve_unarmed_body(pose, false, local::View::World, false);
        assert_eq!(
            armed_1p, unarmed_1p,
            "armed 1P roll body must align with eye_motion chest-tucked roll pose"
        );
        assert_ne!(world_3p, unarmed_1p);
    }

    #[test]
    fn third_person_weapon_scale_matches_short_and_long_multipliers_and_bounds() {
        // Short weapons (< 0.50 m) use 1.50x multiplier; rifles (>= 0.50 m) use 1.40x.
        let pistol = pose::weapon_scale_3p(0.28, 0.42);
        assert!((pistol - 1.0).abs() < 1e-5, "pistol scale={pistol}");
        let rifle = pose::weapon_scale_3p(0.945, 1.118);
        assert!(
            (rifle - (0.945 * 1.40 / 1.118)).abs() < 1e-5,
            "rifle scale={rifle}"
        );
        let s0_rifle = pose::weapon_scale_3p(0.994, 0.994);
        assert!((s0_rifle - 1.40).abs() < 1e-5, "s0 rifle scale={s0_rifle}");
        // Clamped cleanly to [0.95, 1.60].
        assert_eq!(pose::weapon_scale_3p(0.10, 3.0), 0.95);
        assert_eq!(pose::weapon_scale_3p(1.50, 0.40), 1.60);
        assert_eq!(pose::weapon_scale_3p(0.80, 0.0), 1.60);
    }
}

use super::{
    GeoDrawBatch, GeoInstanceGpu, GpuGeoRegistry, VehicleBoneRoles, avatar, load_geo_asset, local,
    peer, pose, upload_geo_asset,
};
use glam::{Mat4, Quat, Vec3};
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
    pub crushed: bool,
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
                _ if self.destroyed_mask != 0 || self.crushed => avatar::dismembered_skin(
                    self.skin.slim,
                    self.destroyed_mask,
                    self.crushed,
                    &mut rgba,
                ),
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
        instances: &mut Vec<GeoInstanceGpu>,
        matrices: &mut Vec<[[f32; 4]; 4]>,
        batches: &mut Vec<GeoDrawBatch>,
    ) -> Option<super::fx::Origins> {
        let pos = Vec3::new(
            (self.pos[0] - f64::from(section[0]) * 16.) as f32,
            (self.pos[1] - f64::from(section[1]) * 16.) as f32,
            (self.pos[2] - f64::from(section[2]) * 16.) as f32,
        );
        let root = if self.crushed && self.fallen.is_some() {
            Mat4::from_rotation_translation(Quat::from_rotation_y(self.yaw), pos)
                * Mat4::from_scale(Vec3::new(1.28, 0.19, 1.28))
        } else {
            Mat4::from_rotation_translation(Quat::from_rotation_y(self.yaw), pos)
        };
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
                let normal_mat = if self.crushed {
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
                for ((idx, (key, anchor)), id) in local
                    .gear
                    .iter()
                    .zip(anchors)
                    .enumerate()
                    .zip([0x7300_0000, 0x7400_0000, 0x7500_0000])
                {
                    if idx == 0 && (self.destroyed_mask & 0x01) != 0 {
                        continue;
                    }
                    if idx >= 1 && !self.crushed && (self.destroyed_mask & 0x06) == 0x06 {
                        continue;
                    }
                    if !key.is_empty() {
                        push(key, id, root * anchor, &[]);
                    }
                }
            }
            let key = "equip:fpv_goggles";
            if operator.worn > 0.001
                && (self.destroyed_mask & 0x01) == 0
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
            equipment(bones, None);
            push(&self.skin.key, 0x8c00_0000, root, bones.as_ref());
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
                let bones = crate::infantry::anim::evaluate_weapon_bones(
                    &asset.baked,
                    &asset.clips,
                    action.clip(),
                );
                let prop = if let Some(face) = self.pose.aid {
                    action.on_surface(&body, prop, &asset.baked, &bones, face)
                } else {
                    action.held_prop(&body, self.skin.slim, prop, &asset.baked, &bones)
                };
                push(&self.weapon, 0x8200_0000, root * prop, &bones);
            }
            return None;
        }
        if self.weapon.is_empty() {
            let body = pose::unarmed(self.pose, self.skin.slim);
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
        let scale = (self.length / gun.span.max(0.01)).clamp(0.65, 1.35);
        let solved = pose::solve(
            self.pose,
            self.skin.slim,
            &gun.baked,
            &gun.clips,
            !self.attachments[0].is_empty(),
            scale,
            gun.rear,
        );
        equipment(&solved.body, None);
        push(&self.skin.key, 0x8100_0000, root, &solved.body);
        use sector0_protocol::messages::{BODY_ACTION_CLIMB_2B, BODY_ACTION_MANTLE_1B};
        if self.pose.roll.is_none()
            && (BODY_ACTION_MANTLE_1B..=BODY_ACTION_CLIMB_2B).contains(&self.pose.action)
            && (0.04..0.94).contains(&self.pose.progress)
        {
            return None;
        }
        push(&self.weapon, 0x7200_0000, root * solved.held, &solved.bones);
        for (i, (key, slot)) in self.attachments.iter().zip(solved.slots).enumerate() {
            if !key.is_empty()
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
        let world_point = |name: &str| {
            let idx = *gun.baked.bone_by_name.get(name)?;
            let local = solved
                .bones
                .get(idx)?
                .transform_point3(gun.baked.bones.get(idx)?.pivot_m);
            let delta = Quat::from_rotation_y(self.yaw) * solved.fx_held.transform_point3(local);
            Some(glam::DVec3::from_array(self.pos) + delta.as_dvec3())
        };
        Some(super::fx::Origins {
            flash: world_point("muzzle_point")?,
            casing: world_point("eject_port")?,
        })
    }
}

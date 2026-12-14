use super::{
    GeoDrawBatch, GeoInstanceGpu, GpuGeoRegistry, VehicleBoneRoles, avatar, load_geo_asset, peer,
    pose, upload_geo_asset,
};
use glam::{Mat4, Quat, Vec3};
use std::path::Path;

pub(super) struct PeerDraw {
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
            let Some(rgba) = image::RgbaImage::from_raw(64, 64, self.skin.pixels.to_vec()) else {
                return;
            };
            let mesh = avatar::skin_mesh(self.skin.slim);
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
        if self.weapon.is_empty() {
            return;
        }
        for key in
            std::iter::once(&self.weapon).chain(self.attachments.iter().filter(|s| !s.is_empty()))
        {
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
        let root = Mat4::from_rotation_translation(Quat::from_rotation_y(self.yaw), pos);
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
                let prev = reg.prev_hulls.get(&caster_id).copied().unwrap_or(model);
                instances.push(GeoInstanceGpu {
                    hull_from_model: m,
                    prev_hull_from_model: prev.to_cols_array_2d(),
                    hull_normal_mat: m,
                    meta: [offset, 0, 0, caster_id],
                    light_heat: [self.light[0], self.light[1], 0.74, 0.],
                });
                batches.push(GeoDrawBatch {
                    spec_id: key.to_owned(),
                    instance_index,
                    caster_id,
                });
            };
        if let Some(bones) = &self.fallen {
            push(&self.skin.key, 0x8c00_0000, root, bones.as_ref());
            return None;
        }
        let operator = self.pose.operator;
        let mut goggles = |neck: Mat4| {
            let key = "equip:fpv_goggles";
            if operator.worn > 0.001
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
        if self.weapon.is_empty() {
            let body = pose::unarmed(self.pose, self.skin.slim);
            goggles(body[1]);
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
            goggles(body[1]);
            push(&self.skin.key, 0x8100_0000, root, &body);
            if let Some(asset) = reg.assets.get(&self.weapon).and_then(Option::as_ref) {
                let rest = operator.bones(&asset.baked);
                push(&self.weapon, 0x8200_0000, root * prop, &rest);
            }
            return None;
        }
        let gun = reg.assets.get(&self.weapon)?.as_ref()?;
        if let Some(action) = self.pose.item {
            let (body, prop) = pose::using_item(self.pose, self.skin.slim, action);
            goggles(body[1]);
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
        goggles(solved.body[1]);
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

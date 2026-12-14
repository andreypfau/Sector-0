//! Visual state for Sector-0 aerial models, screens and carried props.
use crate::geo_mesh::BakedGeoMesh;
use glam::{Mat4, Quat, Vec3};

use crate::protocol_bridge::ClientUavRecord;
use sector0_protocol::messages::UavFlightPhase;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Lens {
    id: Option<u32>,
    pub fov: f32,
    pub tilt: f32,
}
impl Lens {
    pub fn advance(&mut self, id: u32, fov: f32, tilt: f32, dt: f32) {
        if self.id != Some(id) {
            *self = Self {
                id: Some(id),
                fov,
                tilt,
            };
            return;
        }
        if !dt.is_finite() || dt <= 0. {
            return;
        }
        let dt = dt.min(0.25);
        self.fov *= ((fov / self.fov).ln() * (1. - (-11. * dt).exp())).exp();
        self.tilt += (tilt - self.tilt) * (1. - (-14. * dt).exp());
    }
    pub fn current(self, id: u32) -> Option<Self> {
        (self.id == Some(id)).then_some(self)
    }
}

#[derive(Default, Debug, Clone, Copy)]
pub(crate) struct Motion {
    pub phase: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub flaps: [f32; 2],
    pub speed: f32,
}
impl Motion {
    pub fn advance(&mut self, rec: &ClientUavRecord, dt: f32) {
        let pose = rec.render_pose();
        let rpm = if rec.flight_phase == UavFlightPhase::GroundedIdle {
            0.
        } else {
            rec.prop_rpm
        };
        let speed = (rpm / 6000.).clamp(0., 1.4);
        self.speed += (speed - self.speed) * (1. - (-12. * dt).exp());
        // A limited apparent speed keeps the blades turning the same way at 30 Hz.
        self.phase =
            (self.phase + dt.min(0.06) * self.speed.sqrt() * 19.).rem_euclid(std::f32::consts::TAU);
        let local = pose.body.inverse()
            * Quat::from_euler(glam::EulerRot::YXZ, pose.gimbal_yaw, pose.gimbal_pitch, 0.);
        let (yaw, pitch, _) = local.to_euler(glam::EulerRot::YXZ);
        self.yaw = yaw;
        self.pitch = pitch;
        self.flaps = rec.surface_pose;
    }
    pub fn apply(self, mesh: &BakedGeoMesh, matrices: &mut [Mat4]) {
        for (i, bone) in mesh.bones.iter().enumerate() {
            let q = match bone.name.as_str() {
                "rotor_fl" | "rotor_rr" => Quat::from_rotation_y(self.phase),
                "rotor_fr" | "rotor_rl" => Quat::from_rotation_y(-self.phase),
                "propeller" => Quat::from_rotation_z(self.phase),
                "gimbal_yaw" => Quat::from_rotation_y(self.yaw),
                "gimbal_pitch" => Quat::from_rotation_x(self.pitch),
                "elevon_left" => Quat::from_rotation_x(self.flaps[0]),
                "elevon_right" => Quat::from_rotation_x(self.flaps[1]),
                _ => continue,
            };
            let parent = bone
                .parent
                .and_then(|n| matrices.get(n))
                .copied()
                .unwrap_or(Mat4::IDENTITY);
            let pivot = bone.pivot_m;
            let rot = bone.rest_rot * q;
            if let Some(m) = matrices.get_mut(i) {
                *m = parent * Mat4::from_rotation_translation(rot, pivot - rot * pivot);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Device {
    Mavic,
    Quad,
    Puma,
    Tablet,
    Controller,
    Remote,
    Goggles,
    Radio,
}
impl Device {
    pub fn folder(self) -> &'static str {
        match self {
            Self::Mavic | Self::Quad | Self::Puma => "uav",
            _ => "equipment",
        }
    }
    pub fn for_id(id: &str) -> Option<Self> {
        Some(match id {
            "mavic_3t" => Self::Mavic,
            "fpv_quad_10" => Self::Quad,
            "rq20_puma" => Self::Puma,
            "uav_tablet" => Self::Tablet,
            "fpv_controller" => Self::Controller,
            "mavic_rc" => Self::Remote,
            "fpv_goggles" => Self::Goggles,
            "tactical_radio" => Self::Radio,
            _ => return None,
        })
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::Mavic => "mavic_3t",
            Self::Quad => "fpv_quad_10",
            Self::Puma => "rq20_puma",
            Self::Tablet => "uav_tablet",
            Self::Controller => "fpv_controller",
            Self::Remote => "mavic_rc",
            Self::Goggles => "fpv_goggles",
            Self::Radio => "tactical_radio",
        }
    }
    pub fn pose(
        self,
        eye: Vec3,
        first_person: bool,
        time: f32,
        walking: f32,
    ) -> (Mat4, Vec3, Vec3) {
        let (height, width, grip, tilt) = match self {
            Self::Mavic => (1.5, 3.8, 0.2, 0.18),
            Self::Quad => (2.5, 3.5, 0.4, 0.2),
            Self::Puma => (1.1, 5.6, -0.5, 0.13),
            Self::Tablet => (5., 6.15, 3.8, -0.26),
            Self::Controller => (3., 5.42, 2.1, -0.63),
            Self::Remote => (3.7, 5.55, 2.3, -0.55),
            Self::Goggles => (2.6, 4.92, 2.0, -0.15),
            Self::Radio => (4.5, 2.2, 1.8, -0.12),
        };
        let sway = (time * 1.9).sin() * 0.005 + walking * (time * 9.).sin() * 0.012;
        let center = if first_person && self == Self::Radio {
            // Keep the antenna clear of the center of the screen and the open radio panel.
            Vec3::new(0.178 + sway, -0.143 + sway * 0.52, -0.51)
        } else if first_person {
            let y = if self == Self::Tablet { -0.078 } else { -0.112 };
            Vec3::new(0.008 + sway, y + sway * 0.52, -0.51)
        } else {
            eye + Vec3::new(0., -0.42 + sway, -0.398)
        };
        let aircraft = self.folder() == "uav";
        let center = if aircraft {
            center + Vec3::new(0., -0.017, -0.032)
        } else {
            center
        };
        let rot = Quat::from_euler(
            glam::EulerRot::YXZ,
            if aircraft { 0. } else { std::f32::consts::PI },
            tilt,
            sway * 1.45,
        );
        let scale = if self == Self::Puma {
            0.72
        } else if first_person {
            1.10
        } else {
            1.0
        };
        let model = Mat4::from_scale_rotation_translation(
            Vec3::splat(scale),
            rot,
            center - rot * Vec3::Y * height * scale / 32.,
        );
        let wrist = |side: f32| {
            model.transform_point3(
                Vec3::new(
                    (if aircraft { side } else { -side })
                        * (width + if first_person { 1.2 } else { 0.45 }),
                    grip,
                    if aircraft { 2.8 } else { -0.1 },
                ) / 32.,
            )
        };
        (model, wrist(1.), wrist(-1.))
    }
}

/// Append two short, textured, screen-door samples per blade once, when loading the
/// world mesh. Negative decoration IDs below -1 are reserved for these samples.
/// They share the original bone so no per-frame mesh uploads are required.
pub(crate) fn add_trails(mesh: &mut BakedGeoMesh) {
    let vertex_count = mesh.vertices.len();
    let index_count = mesh.indices.len();
    for sample in 1..=2 {
        let mut map = vec![None; vertex_count];
        for (i, dest) in map.iter_mut().enumerate() {
            let mut v = mesh.vertices[i];
            let Some(b) = mesh.bones.get(v.bone_idx as usize) else {
                continue;
            };
            let angle = sample as f32 * 0.19;
            let turn = match b.name.as_str() {
                "propeller" => Quat::from_rotation_z(-angle),
                "rotor_fl" | "rotor_rr" => Quat::from_rotation_y(-angle),
                "rotor_fr" | "rotor_rl" => Quat::from_rotation_y(angle),
                _ => continue,
            };
            v.pos = (b.pivot_m + turn * (Vec3::from(v.pos) - b.pivot_m)).to_array();
            v.normal = (turn * Vec3::from(v.normal)).to_array();
            v.deco_bit = -1 - sample;
            *dest = Some(mesh.vertices.len() as u32);
            mesh.vertices.push(v);
        }
        for i in (0..index_count).step_by(3) {
            let take = |j: usize| map.get(mesh.indices[j] as usize).copied().flatten();
            if let (Some(a), Some(b), Some(c)) = (take(i), take(i + 1), take(i + 2)) {
                mesh.indices.extend([a, b, c]);
            }
        }
    }
}

/// Slot transitions and operator actions share the same transform as the hand contacts.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Operator {
    pub held: Option<Device>,
    pub raise: f32,
    pub worn: f32,
    pub lowered: f32,
    pub sticks: [f32; 4],
    pub press: f32,
    live: bool,
}
fn smooth(x: f32) -> f32 {
    x * x * (3. - 2. * x)
}
fn ramp(x: f32, target: bool, dt: f32, seconds: f32) -> f32 {
    (x + if target { dt / seconds } else { -dt / seconds }).clamp(0., 1.)
}
impl Operator {
    pub fn advance(
        &mut self,
        wanted: Option<Device>,
        visual: Option<&sector0_protocol::messages::PeerUavVisualEntry>,
        dt: f32,
    ) {
        let dt = dt.clamp(0., 0.1);
        let live = visual.is_some_and(|p| p.operator_live);
        self.press = if live && !self.live {
            1.
        } else {
            (self.press - dt * 4.8).max(0.)
        };
        self.live = live;
        if self.held.is_none() {
            self.held = wanted;
        }
        if self.held != wanted {
            self.raise = ramp(self.raise, false, dt, 0.16);
            if self.raise <= 0. {
                self.held = wanted;
            }
        } else {
            self.raise = ramp(self.raise, self.held.is_some(), dt, 0.29);
        }
        let down = visual.is_some_and(|p| p.goggles_down);
        let worn = visual.is_some_and(|p| p.goggles_worn);
        self.worn = ramp(self.worn, worn || self.lowered > 0., dt, 0.3);
        self.lowered = ramp(self.lowered, down && self.worn > 0.72, dt, 0.27);
        let target = visual.filter(|p| p.operator_live).map_or([0.; 4], |p| {
            [
                p.stick_left_x,
                p.stick_left_y,
                p.stick_right_x,
                p.stick_right_y,
            ]
        });
        for (x, to) in self.sticks.iter_mut().zip(target) {
            *x += (to.clamp(-1., 1.) - *x) * (1. - (-17. * dt).exp());
        }
    }
    pub fn pose(
        self,
        d: Device,
        eye: Vec3,
        first: bool,
        time: f32,
        walk: f32,
    ) -> (Mat4, Vec3, Vec3) {
        let (base, mut r, l) = d.pose(eye, first, time, walk);
        let press = if matches!(d, Device::Remote | Device::Controller) {
            smooth(self.press)
        } else {
            0.
        };
        // A short wrist sweep onto the face of the handheld screen.
        let button = base.transform_point3(Vec3::new(-0.109, 0.102, -0.076));
        r = r.lerp(button, press) + Vec3::Z * (press * (1. - press) * 0.10);
        let t = 1. - smooth(self.raise);
        let [lx, ly, rx, ry] = self.sticks;
        let q = Quat::from_euler(
            glam::EulerRot::XYZ,
            -0.43 * t + 0.046 * (ly + ry) - 0.055 * press,
            0.17 * t,
            0.18 * t - 0.04 * (lx + rx),
        );
        let c = base.w_axis.truncate();
        let lower = Vec3::new(
            0.038 * t,
            if first { -0.52 * t } else { -0.31 * t },
            0.18 * t,
        );
        let shift = Mat4::from_rotation_translation(q, c - q * c + lower);
        let hand = |p: Vec3, x: f32, y: f32| {
            shift.transform_point3(p + Vec3::new(x * 0.012, y * 0.013, -y * 0.009))
        };
        (shift * base, hand(r, rx, ry), hand(l, lx, ly))
    }
    pub fn bones(self, mesh: &BakedGeoMesh) -> Vec<Mat4> {
        let mut mats = vec![Mat4::IDENTITY; mesh.bones.len()];
        for (i, b) in mesh.bones.iter().enumerate() {
            let q = match b.name.as_str() {
                "stick_right" | "stick_left" => {
                    let k = if b.name == "stick_right" { 0 } else { 2 };
                    let limit = 22f32.to_radians();
                    Quat::from_euler(
                        glam::EulerRot::XYZ,
                        self.sticks[k + 1] * limit,
                        self.sticks[k] * limit,
                        0.,
                    )
                }
                "visor" => Quat::from_rotation_x(32f32.to_radians() * (1. - smooth(self.lowered))),
                _ => Quat::IDENTITY,
            };
            let parent = b
                .parent
                .and_then(|j| mats.get(j))
                .copied()
                .unwrap_or(Mat4::IDENTITY);
            let rot = b.rest_rot * q;
            mats[i] = parent * Mat4::from_rotation_translation(rot, b.pivot_m - rot * b.pivot_m);
        }
        mats
    }
    pub fn headgear(self, neck: Mat4) -> Mat4 {
        let t = 1. - smooth(self.worn);
        neck * Mat4::from_translation(Vec3::new(0., 0.14 + 0.28 * t, -0.02 - 0.14 * t))
            * Mat4::from_rotation_x(-0.2 * t)
            * Mat4::from_scale(Vec3::new(1.06, 1.04, 1.24) * smooth(self.worn))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lens_smooths_steps_but_never_carries_over_between_feeds() {
        let mut f = Lens::default();
        f.advance(1, 62., 0., 0.016);
        f.advance(1, 31., 20., 0.016);
        assert!(f.fov > 31. && f.fov < 62. && (0.01..20.).contains(&f.tilt));
        f.advance(2, 70., 8., 0.016);
        assert_eq!((f.fov, f.tilt), (70., 8.));
    }
    #[test]
    fn moving_parts_stay_on_their_pivots() {
        for (id, joint) in [
            ("mavic_3t", "rotor_fl"),
            ("rq20_puma", "propeller"),
            ("fpv_quad_10", "rotor_rr"),
        ] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("../../assets/uav/{id}/{id}.geo.json"));
            let geo =
                sector0_data::geo::parse_geo_json(&std::fs::read_to_string(path).unwrap()).unwrap();
            let mut baked = crate::geo_mesh::bake_geo_model(&geo, 16.);
            let old = baked.vertices.len();
            add_trails(&mut baked);
            assert!(baked.vertices.len() > old);
            assert!(baked.vertices[old..].iter().all(|v| v.deco_bit < -1
                && matches!(
                    baked.bones[v.bone_idx as usize].name.as_str(),
                    "rotor_fl" | "rotor_fr" | "rotor_rr" | "rotor_rl" | "propeller"
                )));
            assert!(
                baked
                    .indices
                    .iter()
                    .all(|&i| (i as usize) < baked.vertices.len())
            );
            let mut transforms = vec![Mat4::IDENTITY; baked.bones.len()];
            Motion {
                phase: 1.04,
                ..Default::default()
            }
            .apply(&baked, &mut transforms);
            let idx = baked.bone_by_name[joint];
            let pivot = baked.bones[idx].pivot_m;
            assert!(transforms[idx].transform_point3(pivot).distance(pivot) < 1e-5);
            assert!(transforms[idx] != Mat4::IDENTITY);
            assert_eq!(transforms[0], Mat4::IDENTITY);
        }
    }
    #[test]
    fn handover_stows_old_model_before_raising_next() {
        let mut a = Operator::default();
        for _ in 0..30 {
            a.advance(Some(Device::Mavic), None, 0.016);
        }
        assert_eq!(a.held, Some(Device::Mavic));
        assert_eq!(a.raise, 1.);
        a.advance(Some(Device::Remote), None, 0.016);
        assert_eq!(a.held, Some(Device::Mavic));
        assert!(a.raise < 1.);
        for _ in 0..34 {
            a.advance(Some(Device::Remote), None, 0.016);
        }
        assert_eq!(a.held, Some(Device::Remote));
        assert_eq!(a.raise, 1.);
    }

    #[test]
    fn pilot_rig_preserves_pivots_and_moves_both_sticks() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/equipment");
        for id in ["mavic_rc", "fpv_controller", "fpv_goggles"] {
            let raw = std::fs::read_to_string(dir.join(id).join(format!("{id}.geo.json"))).unwrap();
            let b = crate::geo_mesh::bake_geo_model(
                &sector0_data::geo::parse_geo_json(&raw).unwrap(),
                16.,
            );
            let a = Operator {
                sticks: [1., -0.8, -1., 0.6],
                ..Default::default()
            };
            let mats = a.bones(&b);
            for name in if id == "fpv_goggles" {
                &["visor"][..]
            } else {
                &["stick_left", "stick_right"][..]
            } {
                let i = b.bone_by_name[*name];
                let p = b.bones[i].pivot_m;
                assert!(mats[i].transform_point3(p).distance(p) < 1e-5);
                assert!(mats[i].transform_vector3(Vec3::Z).distance(Vec3::Z) > 0.1);
            }
        }
    }

    #[test]
    fn radio_is_carried_to_the_side_only_in_first_person() {
        for step in 0..50 {
            let time = step as f32 * 0.1;
            let (m, r, l) = Device::Radio.pose(Vec3::ZERO, true, time, 1.);
            assert!(m.w_axis.x > 0.14 && r.x > l.x && l.x > 0.);
            let (other, _, _) = Device::Radio.pose(Vec3::ZERO, false, time, 1.);
            assert!(other.w_axis.x.abs() < 0.02);
        }
    }

    #[test]
    fn controller_contacts_follow_the_same_transform_as_the_screen() {
        for id in ["uav_tablet", "fpv_controller", "mavic_rc"] {
            let device = Device::for_id(id).unwrap();
            let mut anchor = None;
            for step in 0..24 {
                let (m, r, l) = device.pose(Vec3::ZERO, true, step as f32 * 0.1, 0.7);
                assert!(r.x > l.x && r.z < -0.15 && l.z < -0.15);
                let local = m.inverse().transform_point3(r);
                assert!(local.distance(*anchor.get_or_insert(local)) < 1e-5);
            }
        }
        assert!(Device::for_id("unrelated").is_none());
    }
}

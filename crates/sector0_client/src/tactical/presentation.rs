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
pub(crate) struct HeldProp {
    pub id: &'static str,
    pub folder: &'static str,
    pub geo_prefix: &'static str,
    pub one_handed: bool,
    /// Height offset in Bedrock units (Y center of mesh).
    pub center_y_x10: i16,
    /// Half-width for grip placement in Bedrock units (×10).
    pub half_w_x10: u16,
    /// Vertical grip point in Bedrock units (×10).
    pub grip_y_x10: i16,
    /// Visual scale at 32 UPM (milli-units, e.g. 1000 = 1.0).
    pub scale_milli: u16,
    /// World `geo_gbuffer` asset UPM (matches `load_geo_asset` default_upm).
    pub geo_upm: u16,
}

const fn prop(
    id: &'static str,
    folder: &'static str,
    geo_prefix: &'static str,
    one_handed: bool,
    center_y_x10: i16,
    half_w_x10: u16,
    grip_y_x10: i16,
    scale_milli: u16,
    geo_upm: u16,
) -> HeldProp {
    HeldProp {
        id,
        folder,
        geo_prefix,
        one_handed,
        center_y_x10,
        half_w_x10,
        grip_y_x10,
        scale_milli,
        geo_upm,
    }
}

/// All non-firearm Sector-0 creative items beyond the 8 core UAV/operator devices.
const HELD_PROPS: &[HeldProp] = &[
    // Equipment
    prop("ew_jammer_dome", "equipment", "equip", false, 36, 46, 20, 720, 16),
    prop("uav_battery", "equipment", "equip", true, 13, 20, 12, 950, 16),
    // Frag grenades (real ~10-12 cm size: 32 UPM * 0.45 = 71 UPM -> matches 72 UPM world mesh!)
    prop("m67_frag_grenade", "ordnance", "ordnance", true, 38, 22, 34, 460, 72),
    prop("f1_frag_grenade", "ordnance", "ordnance", true, 44, 20, 40, 440, 72),
    // UAV airframes & launchers
    prop("shahed_136", "uav", "uav", false, 0, 80, -10, 260, 16),
    prop("lancet_3", "uav", "uav", false, 0, 65, -5, 420, 16),
    prop("shahed_launcher_rail", "uav", "uav", false, 110, 75, 40, 240, 16),
    prop("lancet_3_catapult", "uav", "uav", false, 80, 60, 30, 360, 16),
    // Ordnance warheads & drops
    prop("pg7vl_warhead", "ordnance", "ordnance", false, 0, 24, 0, 950, 16),
    prop("og7v_warhead", "ordnance", "ordnance", false, 0, 22, 0, 950, 16),
    prop("fiber_spool_module", "ordnance", "ordnance", true, 0, 18, 0, 900, 16),
    prop("vog_17_drop", "ordnance", "ordnance", true, 44, 22, 36, 720, 16),
    prop("hedp_drop_mun", "ordnance", "ordnance", true, 48, 25, 40, 700, 16),
    // Wearable gear (held before equipping; 32 UPM in both 1P and 3P)
    prop("helmet_6b47", "gear", "gear", false, 85, 92, 45, 440, 32),
    prop("helmet_opscore_fast", "gear", "gear", false, 88, 92, 45, 440, 32),
    prop("vest_6b45", "gear", "gear", false, 138, 95, 110, 380, 32),
    prop("vest_jpc_avs", "gear", "gear", false, 150, 88, 120, 400, 32),
    prop("plate_uhmwpe_3", "gear", "gear", false, 0, 52, 0, 560, 32),
    prop("plate_ceramic_4", "gear", "gear", false, 0, 54, 0, 560, 32),
    prop("plate_steel_5", "gear", "gear", false, 0, 52, 0, 560, 32),
    prop("backpack_assault_small", "gear", "gear", false, 145, 84, 115, 380, 32),
    prop("backpack_tactical_med", "gear", "gear", false, 135, 92, 110, 360, 32),
    prop("backpack_raid_large", "gear", "gear", false, 130, 108, 105, 320, 32),
    // Medical (24 UPM in geo_gbuffer)
    prop("field_plaster", "medical", "medicine", true, 2, 14, 2, 950, 24),
    prop("aseptic_bandage", "medical", "medicine", true, 16, 16, 14, 920, 24),
    prop("tourniquet_cat", "medical", "medicine", true, 10, 14, 8, 920, 24),
    prop("alu_splint", "medical", "medicine", true, 6, 18, 6, 850, 24),
    prop("ifak_medkit", "medical", "medicine", false, 33, 28, 26, 900, 24),
    prop("cms_kit", "medical", "medicine", false, 11, 30, 10, 920, 24),
    prop("analgin_blister", "medical", "medicine", true, 4, 20, 4, 950, 24),
    prop("charcoal_blister", "medical", "medicine", true, 4, 18, 4, 950, 24),
    prop("adrenaline_syringe", "medical", "medicine", true, 7, 12, 6, 950, 24),
    prop("morphine_syringe", "medical", "medicine", true, 8, 12, 7, 950, 24),
    // Provisions (32 UPM in geo_gbuffer)
    prop("canteen_water", "provisions", "provision", true, 26, 18, 22, 960, 32),
    prop("water_bottle", "provisions", "provision", true, 31, 14, 28, 960, 32),
    prop("mre_ration", "provisions", "provision", false, 31, 27, 26, 960, 32),
    prop("tushonka_can", "provisions", "provision", true, 16, 17, 14, 960, 32),
    prop("ration_bar", "provisions", "provision", true, 4, 12, 4, 1050, 32),
    prop("energy_drink", "provisions", "provision", true, 25, 13, 22, 960, 32),
    // Ammo boxes (32 UPM in geo_gbuffer)
    prop("ammo_box_545", "weapons/ammo", "ammo", true, 11, 15, 10, 1150, 32),
    prop("ammo_box_556", "weapons/ammo", "ammo", true, 11, 15, 10, 1150, 32),
    prop("ammo_box_338", "weapons/ammo", "ammo", true, 11, 15, 10, 1150, 32),
    prop("ammo_box_762x54", "weapons/ammo", "ammo", true, 11, 15, 10, 1150, 32),
    prop("ammo_box_9x19", "weapons/ammo", "ammo", true, 11, 15, 10, 1150, 32),
    prop("ammo_box_50ae", "weapons/ammo", "ammo", true, 11, 15, 10, 1150, 32),
    // Weapon attachments (32 UPM in geo_gbuffer)
    prop("optic_1p87", "weapons/attachments", "attach", true, 11, 13, 6, 1150, 32),
    prop("optic_eotech_exps3", "weapons/attachments", "attach", true, 11, 12, 6, 1150, 32),
    prop("optic_1p78_kashtan", "weapons/attachments", "attach", true, 14, 14, 8, 1050, 32),
    prop("optic_acog_ta31", "weapons/attachments", "attach", true, 14, 13, 8, 1050, 32),
    prop("optic_pm2_8x", "weapons/attachments", "attach", true, 17, 16, 10, 820, 32),
    prop("optic_pso1_4x", "weapons/attachments", "attach", true, 10, 14, 8, 860, 32),
    prop("muzzle_ak12_brake", "weapons/attachments", "attach", true, 0, 8, 0, 1250, 32),
    prop("muzzle_ak12_suppressor", "weapons/attachments", "attach", true, 0, 10, 0, 1050, 32),
    prop("muzzle_m4_sf3p", "weapons/attachments", "attach", true, 0, 8, 0, 1250, 32),
    prop("muzzle_socom556_rc2", "weapons/attachments", "attach", true, 0, 10, 0, 1080, 32),
    prop("muzzle_awm_brake", "weapons/attachments", "attach", true, 0, 10, 0, 1150, 32),
    prop("muzzle_awm_suppressor", "weapons/attachments", "attach", true, 0, 12, 0, 920, 32),
    prop("muzzle_svds_flash", "weapons/attachments", "attach", true, 0, 9, 0, 1150, 32),
    prop("muzzle_pistol_9mm_supp", "weapons/attachments", "attach", true, 0, 10, 0, 1050, 32),
    prop("grip_rk1_vert", "weapons/attachments", "attach", true, -16, 10, -16, 1150, 32),
    prop("grip_afg2_angled", "weapons/attachments", "attach", true, -6, 10, -6, 1150, 32),
    prop("tac_perst4", "weapons/attachments", "attach", true, 0, 10, 0, 1200, 32),
    prop("tac_peq15", "weapons/attachments", "attach", true, 0, 10, 0, 1180, 32),
    prop("tac_klesh2ps", "weapons/attachments", "attach", true, 0, 10, 0, 1150, 32),
    prop("mag_ak12_30", "weapons/attachments", "attach", true, -36, 12, -36, 950, 32),
    prop("mag_ak_6l31_60", "weapons/attachments", "attach", true, -36, 14, -36, 920, 32),
    prop("mag_pmag_30", "weapons/attachments", "attach", true, -34, 12, -34, 950, 32),
    prop("mag_surefire_60", "weapons/attachments", "attach", true, -32, 14, -32, 940, 32),
    prop("mag_awm_5", "weapons/attachments", "attach", true, -22, 12, -22, 1020, 32),
    prop("mag_svds_10", "weapons/attachments", "attach", true, -28, 12, -28, 980, 32),
    prop("mag_glock_17", "weapons/attachments", "attach", true, -22, 10, -22, 1050, 32),
    prop("mag_deagle_7", "weapons/attachments", "attach", true, -24, 11, -24, 1020, 32),
];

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
    Prop(&'static HeldProp),
}
impl Device {
    pub fn folder(self) -> &'static str {
        match self {
            Self::Mavic | Self::Quad | Self::Puma => "uav",
            Self::Prop(p) => p.folder,
            _ => "equipment",
        }
    }
    pub fn geo_prefix(self) -> &'static str {
        match self {
            Self::Mavic | Self::Quad | Self::Puma => "uav",
            Self::Prop(p) => p.geo_prefix,
            _ => "equip",
        }
    }
    pub fn world_scale_fix(self) -> f32 {
        match self {
            Self::Prop(p) => f32::from(p.geo_upm) / 32.0,
            _ => 0.5,
        }
    }
    pub fn is_one_handed(self) -> bool {
        match self {
            Self::Radio => true,
            Self::Prop(p) => p.one_handed,
            _ => false,
        }
    }
    pub fn is_benchable(self) -> bool {
        !matches!(self, Self::Prop(_))
    }
    pub fn is_grenade(self) -> bool {
        matches!(
            self.id(),
            "m67_frag_grenade" | "f1_frag_grenade"
        )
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
            other => Self::Prop(HELD_PROPS.iter().find(|p| p.id == other)?),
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
            Self::Prop(p) => p.id,
        }
    }
    pub fn pose(
        self,
        eye: Vec3,
        first_person: bool,
        time: f32,
        walking: f32,
    ) -> (Mat4, Vec3, Vec3) {
        let sway = (time * 1.9).sin() * 0.005 + walking * (time * 9.).sin() * 0.012;
        if let Self::Prop(p) = self {
            let height = f32::from(p.center_y_x10) * 0.1;
            let width = f32::from(p.half_w_x10) * 0.1;
            let grip = f32::from(p.grip_y_x10) * 0.1;
            let base_scale = f32::from(p.scale_milli) * 0.001;
            let scale = if first_person {
                base_scale * 1.05
            } else {
                base_scale
            };
            let center = if p.one_handed {
                if first_person {
                    Vec3::new(0.205 + sway, -0.175 + sway * 0.55, -0.45)
                } else {
                    eye + Vec3::new(0.24 + sway * 0.5, -0.40 + sway * 0.4, -0.35)
                }
            } else if first_person {
                Vec3::new(0.01 + sway, -0.145 + sway * 0.52, -0.52)
            } else {
                eye + Vec3::new(0.0, -0.43 + sway * 0.5, -0.40)
            };
            let yaw = if p.folder == "uav" {
                0.0
            } else if p.one_handed {
                std::f32::consts::PI - 0.22
            } else {
                std::f32::consts::PI
            };
            let tilt = if p.one_handed { -0.14 } else { -0.18 };
            let rot = Quat::from_euler(glam::EulerRot::YXZ, yaw, tilt, sway * 1.45);
            let model = Mat4::from_scale_rotation_translation(
                Vec3::splat(scale),
                rot,
                center - rot * Vec3::Y * height * scale / 32.,
            );
            let r_wrist = model.transform_point3(
                Vec3::new(
                    if p.one_handed {
                        -width * 0.55
                    } else if p.folder == "uav" {
                        width + 0.6
                    } else {
                        -(width + 0.6)
                    },
                    grip,
                    if p.one_handed { 0.4 } else { 0.0 },
                ) / 32.,
            );
            let l_wrist = model.transform_point3(
                Vec3::new(
                    if p.folder == "uav" {
                        -(width + 0.6)
                    } else {
                        width + 0.6
                    },
                    grip,
                    0.0,
                ) / 32.,
            );
            return (model, r_wrist, l_wrist);
        }
        let (height, width, grip, tilt) = match self {
            Self::Mavic => (1.5, 3.8, 0.2, 0.18),
            Self::Quad => (2.5, 3.5, 0.4, 0.2),
            Self::Puma => (1.1, 5.6, -0.5, 0.13),
            Self::Tablet => (5., 6.15, 3.8, -0.26),
            Self::Controller => (3., 5.42, 2.1, -0.63),
            Self::Remote => (3.7, 5.55, 2.3, -0.55),
            Self::Goggles => (2.6, 4.92, 2.0, -0.15),
            Self::Radio => (4.5, 1.5, 2.2, -0.12),
            Self::Prop(_) => unreachable!(),
        };
        let center = if self == Self::Radio {
            if first_person {
                // Held one-handed on the right side, clear of center crosshair and open radio panel.
                Vec3::new(0.185 + sway, -0.148 + sway * 0.52, -0.49)
            } else {
                // One-handed right-side carry in 3P as well (never two-handed across chest).
                eye + Vec3::new(0.25 + sway * 0.5, -0.35 + sway * 0.4, -0.34)
            }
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
    pub grenade_pin: bool,
    pub grenade_cook: bool,
    pub grenade_underhand: bool,
    pub grenade_throw: f32,
    pub grenade_cook_t: f32,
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
        if let Some(v) = visual {
            self.grenade_pin = v.grenade_pin_pulled;
            self.grenade_cook = v.grenade_spoon_popped;
            if self.grenade_cook {
                self.grenade_cook_t = (self.grenade_cook_t + dt).min(5.0);
            } else {
                self.grenade_cook_t = 0.0;
            }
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
        let (mut base, mut r, mut l) = d.pose(eye, first, time, walk);
        if d.is_grenade() {
            // Dedicated 1P/3P grenade pin-pull, cook windup (overhand/underhand), and throw snap!
            if self.grenade_throw > 0.001 {
                let u = (1.0 - self.grenade_throw).clamp(0.0, 1.0);
                let whip = (u * std::f32::consts::PI).sin();
                let delta = if self.grenade_underhand {
                    Vec3::new(-0.04 * u, -0.10 + 0.24 * whip, -0.30 * whip)
                } else {
                    Vec3::new(-0.08 * u, 0.14 - 0.34 * u, -0.34 * whip)
                };
                let rot = Quat::from_euler(
                    glam::EulerRot::XYZ,
                    if self.grenade_underhand { 0.55 * whip } else { -0.85 * whip },
                    0.0,
                    0.22 * whip,
                );
                let shift = Mat4::from_rotation_translation(rot, delta);
                base = shift * base;
                r = shift.transform_point3(r);
                l = shift.transform_point3(l);
            } else if self.grenade_pin || self.grenade_cook {
                let tremor = if self.grenade_cook {
                    let freq = 26.0 + self.grenade_cook_t * 6.0;
                    Vec3::new((time * freq).sin(), (time * freq * 1.3).cos(), 0.0) * 0.004
                } else {
                    Vec3::ZERO
                };
                let wind = if self.grenade_underhand {
                    Vec3::new(0.05, -0.11, 0.09)
                } else if self.grenade_cook {
                    Vec3::new(0.11, 0.10, 0.14)
                } else {
                    Vec3::new(-0.04, 0.02, 0.02)
                };
                let tilt = if self.grenade_underhand {
                    Quat::from_euler(glam::EulerRot::XYZ, -0.35, 0.12, -0.18)
                } else if self.grenade_cook {
                    Quat::from_euler(glam::EulerRot::XYZ, 0.42, -0.22, -0.25)
                } else {
                    Quat::from_euler(glam::EulerRot::XYZ, 0.10, 0.28, 0.22)
                };
                let c = base.w_axis.truncate();
                let shift = Mat4::from_rotation_translation(tilt, c - tilt * c + wind + tremor);
                base = shift * base;
                r = shift.transform_point3(r);
                // Left hand pulls pin ring outward while pin is being pulled, then extends as guide.
                l = if self.grenade_cook {
                    eye + if first {
                        Vec3::new(-0.22, -0.10, -0.44)
                    } else {
                        Vec3::new(-0.24, -0.32, -0.42)
                    }
                } else {
                    base.transform_point3(Vec3::new(3.2, 6.2, 0.5) / 32.0)
                };
            }
        }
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
    fn radio_is_held_one_handed_on_right_side() {
        assert!(Device::Radio.is_one_handed());
        assert!(!Device::Tablet.is_one_handed());
        for step in 0..50 {
            let time = step as f32 * 0.1;
            let (m, r, _) = Device::Radio.pose(Vec3::ZERO, true, time, 1.);
            assert!(m.w_axis.x > 0.14 && r.x > 0.10);
            let (other, r3, _) = Device::Radio.pose(Vec3::ZERO, false, time, 1.);
            assert!(other.w_axis.x > 0.18 && r3.x > 0.15);
        }
    }

    #[test]
    fn all_creative_non_firearm_items_resolve_to_3d_devices() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/creative_items.json");
        let raw = std::fs::read_to_string(path).unwrap();
        let data: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let firearms = [
            "ak12_2023",
            "m4a1_block2",
            "awm_338",
            "svds",
            "glock17",
            "deagle_50",
        ];
        let mut count = 0;
        for (_, list) in data.as_object().unwrap() {
            for entry in list.as_array().unwrap() {
                let cd = &entry["components"]["minecraft:custom_data"];
                let id = cd["sector0_item_id"]
                    .as_str()
                    .or_else(|| cd["weapon_id"].as_str())
                    .unwrap();
                if firearms.contains(&id) {
                    continue;
                }
                let dev = Device::for_id(id)
                    .unwrap_or_else(|| panic!("creative item missing 3D Device pose: {id}"));
                let geo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
                    "../../assets/{}/{}/{}.geo.json",
                    dev.folder(),
                    dev.id(),
                    dev.id()
                ));
                assert!(geo.is_file(), "missing geo for {id}: {}", geo.display());
                count += 1;
            }
        }
        assert_eq!(count, 80);
        assert!(Device::for_id("m67_frag_grenade").unwrap().is_grenade());
        assert!(Device::for_id("f1_frag_grenade").unwrap().is_grenade());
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

//! Visual state for Sector-0 aerial models, screens and carried props.
use crate::geo_mesh::BakedGeoMesh;
use glam::{Mat4, Quat, Vec3};

use crate::protocol_bridge::ClientUavRecord;
use sector0_protocol::messages::{
    UAV_FLAG_GIMBAL_DESTROYED, UAV_FLAG_WING_LEFT_DESTROYED, UAV_FLAG_WING_RIGHT_DESTROYED,
    UavFlightPhase,
};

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
        if !dt.is_finite()
            || dt <= 0.
            || !fov.is_finite()
            || fov <= 0.
            || !self.fov.is_finite()
            || self.fov <= 0.
        {
            return;
        }
        let dt = dt.min(0.25);
        self.fov = (self.fov.ln() + (fov.ln() - self.fov.ln()) * (1. - (-7.5 * dt).exp())).exp();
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
    pub flags: u16,
}
impl Motion {
    fn hides_bone(self, bone_name: &str) -> bool {
        ((self.flags & UAV_FLAG_WING_LEFT_DESTROYED) != 0
            && matches!(bone_name, "wing_left" | "wingtip_left" | "elevon_left"))
            || ((self.flags & UAV_FLAG_WING_RIGHT_DESTROYED) != 0
                && matches!(bone_name, "wing_right" | "wingtip_right" | "elevon_right"))
            || ((self.flags & UAV_FLAG_GIMBAL_DESTROYED) != 0
                && matches!(
                    bone_name,
                    "gimbal_yaw" | "gimbal_pitch" | "fpv_cam" | "camera_nose" | "vtx_antenna"
                ))
    }

    pub fn advance(&mut self, rec: &ClientUavRecord, dt: f32) {
        let pose = rec.render_pose();
        let rpm = if rec.flight_phase == UavFlightPhase::GroundedIdle {
            0.
        } else {
            rec.prop_rpm
        };
        let speed = (rpm / 6000.).clamp(0., 1.4);
        self.speed += (speed - self.speed) * (1. - (-12. * dt).exp());
        // Fast multirotor/pusher-prop spin rate (~32–46 rad/s) while staying below 60 Hz blade aliasing.
        self.phase =
            (self.phase + dt.min(0.06) * self.speed.sqrt() * 44.).rem_euclid(std::f32::consts::TAU);
        let local = pose.body.inverse()
            * Quat::from_euler(glam::EulerRot::YXZ, pose.gimbal_yaw, pose.gimbal_pitch, 0.);
        let (yaw, pitch, _) = local.to_euler(glam::EulerRot::YXZ);
        self.yaw = yaw;
        self.pitch = pitch;
        self.flaps = rec.surface_pose;
        self.flags = rec.flags;
    }
    pub fn apply(self, mesh: &BakedGeoMesh, matrices: &mut [Mat4]) {
        for (i, bone) in mesh.bones.iter().enumerate() {
            if self.hides_bone(bone.name.as_str()) {
                if let Some(m) = matrices.get_mut(i) {
                    *m = Mat4::ZERO;
                }
                continue;
            }
            let q = match bone.name.as_str() {
                "rotor_fl" | "rotor_rr" => Quat::from_rotation_y(self.phase),
                "rotor_fr" | "rotor_rl" => Quat::from_rotation_y(-self.phase),
                "propeller" => Quat::from_rotation_z(self.phase),
                "gimbal_yaw" => Quat::from_rotation_y(self.yaw),
                "gimbal_pitch" => Quat::from_rotation_x(self.pitch),
                "elevon_left" => Quat::from_rotation_x(self.flaps[0]),
                "elevon_right" => Quat::from_rotation_x(self.flaps[1]),
                _ => {
                    if let Some(parent_mat) = bone.parent.and_then(|n| matrices.get(n)).copied()
                        && parent_mat == Mat4::ZERO
                        && let Some(m) = matrices.get_mut(i)
                    {
                        *m = Mat4::ZERO;
                    }
                    continue;
                }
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
    // Frag grenades (real ~7.5 cm diameter / ~11.5 cm tall with fuse & spoon; synced with 54 UPM world bake)
    prop("m67_frag_grenade", "ordnance", "ordnance", true, 38, 22, 22, 600, 54),
    prop("f1_frag_grenade", "ordnance", "ordnance", true, 44, 20, 26, 580, 54),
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
    prop("optic_aimpoint_t2", "weapons/attachments", "attach", true, 11, 13, 6, 1180, 32),
    prop("optic_okp7", "weapons/attachments", "attach", true, 11, 13, 6, 1180, 32),
    prop("optic_vortex_razor_6x", "weapons/attachments", "attach", true, 16, 15, 9, 860, 32),
    prop("optic_rmr_pistol", "weapons/attachments", "attach", true, 10, 12, 5, 1300, 32),
    prop("muzzle_ak12_brake", "weapons/attachments", "attach", true, 0, 8, 0, 1250, 32),
    prop("muzzle_ak12_suppressor", "weapons/attachments", "attach", true, 0, 10, 0, 1050, 32),
    prop("muzzle_m4_sf3p", "weapons/attachments", "attach", true, 0, 8, 0, 1250, 32),
    prop("muzzle_socom556_rc2", "weapons/attachments", "attach", true, 0, 10, 0, 1080, 32),
    prop("muzzle_awm_brake", "weapons/attachments", "attach", true, 0, 10, 0, 1150, 32),
    prop("muzzle_awm_suppressor", "weapons/attachments", "attach", true, 0, 12, 0, 920, 32),
    prop("muzzle_svds_flash", "weapons/attachments", "attach", true, 0, 9, 0, 1150, 32),
    prop("muzzle_pistol_9mm_supp", "weapons/attachments", "attach", true, 0, 10, 0, 1050, 32),
    prop("muzzle_salvo12_supp", "weapons/attachments", "attach", true, 0, 11, 0, 980, 32),
    prop("muzzle_gk02_brake", "weapons/attachments", "attach", true, 0, 10, 0, 1150, 32),
    prop("muzzle_762_pbs_supp", "weapons/attachments", "attach", true, 0, 11, 0, 960, 32),
    prop("muzzle_lmg_heavy_comp", "weapons/attachments", "attach", true, 0, 9, 0, 1180, 32),
    prop("grip_rk1_vert", "weapons/attachments", "attach", true, -16, 10, -16, 1150, 32),
    prop("grip_afg2_angled", "weapons/attachments", "attach", true, -6, 10, -6, 1150, 32),
    prop("grip_se5_express", "weapons/attachments", "attach", true, -10, 10, -10, 1150, 32),
    prop("grip_b25u_canted", "weapons/attachments", "attach", true, -14, 10, -14, 1120, 32),
    prop("tac_perst4", "weapons/attachments", "attach", true, 0, 10, 0, 1200, 32),
    prop("tac_peq15", "weapons/attachments", "attach", true, 0, 10, 0, 1180, 32),
    prop("tac_klesh2ps", "weapons/attachments", "attach", true, 0, 10, 0, 1150, 32),
    prop("tac_x400_ultra", "weapons/attachments", "attach", true, 0, 10, 0, 1160, 32),
    prop("tac_dbal_pl", "weapons/attachments", "attach", true, 0, 10, 0, 1220, 32),
    prop("mag_ak12_30", "weapons/attachments", "attach", true, -36, 12, -36, 950, 32),
    prop("mag_ak_6l31_60", "weapons/attachments", "attach", true, -36, 14, -36, 920, 32),
    prop("mag_pmag_30", "weapons/attachments", "attach", true, -34, 12, -34, 950, 32),
    prop("mag_surefire_60", "weapons/attachments", "attach", true, -32, 14, -32, 940, 32),
    prop("mag_awm_5", "weapons/attachments", "attach", true, -22, 12, -22, 1020, 32),
    prop("mag_svds_10", "weapons/attachments", "attach", true, -28, 12, -28, 980, 32),
    prop("mag_pkm_100", "weapons/attachments", "attach", true, -26, 12, -26, 895, 32),
    prop("mag_m249_100", "weapons/attachments", "attach", true, -25, 12, -25, 890, 32),
    prop("mag_m240b_100", "weapons/attachments", "attach", true, -28, 12, -28, 890, 32),
    prop("mag_rpk74_45", "weapons/attachments", "attach", true, -42, 12, -42, 820, 32),
    prop("mag_m24_5", "weapons/attachments", "attach", true, -12, 12, -12, 1030, 32),
    prop("mag_sv98_10", "weapons/attachments", "attach", true, -21, 12, -21, 1010, 32),
    prop("mag_m82_10", "weapons/attachments", "attach", true, -24, 12, -24, 970, 32),
    prop("mag_glock_17", "weapons/attachments", "attach", true, -22, 10, -22, 1050, 32),
    prop("mag_deagle_7", "weapons/attachments", "attach", true, -24, 11, -24, 1020, 32),
];

/// Living locomotion, mouse sway, strafe lean, and landing motion shared with held 1P/3P props.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct HandMotion {
    pub walk_phase: f32,
    pub walk_strength: f32,
    pub sprint: f32,
    pub sway_yaw_deg: f32,
    pub sway_pitch_deg: f32,
    pub strafe_lean_deg: f32,
    pub vertical_lag_m: f32,
    pub landing_dip_m: f32,
}

impl HandMotion {
    #[cfg(test)]
    pub(crate) fn from_walk(walking: f32) -> Self {
        Self {
            walk_strength: walking,
            ..Default::default()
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
            // 12g shotgun mags & ammo box reuse existing mag/box geo assets as held creative props.
            "mag_shotgun_tube_8" => Self::Prop(HELD_PROPS.iter().find(|p| p.id == "mag_svds_10")?),
            "mag_saiga12_8" => Self::Prop(HELD_PROPS.iter().find(|p| p.id == "mag_ak12_30")?),
            "ammo_box_12g" | "ammo_box_762x51" => {
                Self::Prop(HELD_PROPS.iter().find(|p| p.id == "ammo_box_762x54")?)
            }
            "ammo_box_127x99" => Self::Prop(HELD_PROPS.iter().find(|p| p.id == "ammo_box_338")?),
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
        motion: HandMotion,
    ) -> (Mat4, Vec3, Vec3) {
        let walk = motion.walk_strength.clamp(0.0, 1.0);
        let run = motion.sprint.clamp(0.0, 1.0);
        // Decouple 1P held-item bob cadence (0.58x) from 3P snow-footprint stride rate.
        let phase = if motion.walk_phase.abs() > 1e-4 {
            if first_person {
                motion.walk_phase * 0.58
            } else {
                motion.walk_phase
            }
        } else {
            time * if first_person { 2.6 } else { 4.5 }
        };
        let breath_x = (time * 1.9).sin() * 0.004;
        let breath_y = (time * 1.35 + 0.7).cos() * 0.003;
        let bob_x = phase.sin() * walk * if first_person { 0.0072 + 0.010 * run } else { 0.010 };
        let bob_y = (2.0 * phase).cos() * walk * if first_person { 0.0050 + 0.0072 * run } else { 0.006 }
            + phase.sin() * walk * if first_person { 0.0018 } else { 0.0 };
        let bob_z = (2.0 * phase).sin() * walk * if first_person { 0.0027 + 0.0050 * run } else { 0.0 };
        let sway_x = if first_person {
            (-motion.sway_yaw_deg * 0.0036).clamp(-0.045, 0.045)
        } else {
            0.0
        };
        let sway_y = if first_person {
            (motion.sway_pitch_deg * 0.0030
                + motion.vertical_lag_m * 0.78
                + motion.landing_dip_m * 0.72)
                .clamp(-0.085, 0.065)
        } else {
            0.0
        };
        let rot_pitch = if first_person {
            -0.12 * run
                + (motion.sway_pitch_deg * 0.010).clamp(-0.14, 0.14)
                + motion.landing_dip_m * 1.35
        } else {
            0.0
        };
        let rot_yaw = if first_person {
            (motion.sway_yaw_deg * 0.011).clamp(-0.16, 0.16)
                + phase.sin() * walk * (0.013 + 0.024 * run)
        } else {
            0.0
        };
        let rot_roll = if first_person {
            (-motion.strafe_lean_deg * 0.014).clamp(-0.16, 0.16)
                + phase.sin() * walk * (0.015 + 0.028 * run)
                + 0.09 * run
                + breath_x * 1.5
        } else {
            (breath_x + bob_x) * 1.45
        };
        let motion_shift = Vec3::new(breath_x + bob_x + sway_x, breath_y + bob_y + sway_y, bob_z);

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
                    Vec3::new(0.198, -0.158, -0.43) + motion_shift
                } else {
                    eye + Vec3::new(0.24, -0.40, -0.35) + motion_shift * 0.5
                }
            } else if first_person {
                Vec3::new(0.01, -0.145, -0.52) + motion_shift
            } else {
                eye + Vec3::new(0.0, -0.43, -0.40) + motion_shift * 0.5
            };
            let is_syringe = matches!(p.id, "adrenaline_syringe" | "morphine_syringe");
            let yaw = if p.folder == "uav" {
                0.0
            } else if is_syringe {
                std::f32::consts::PI - 0.55
            } else if p.one_handed {
                std::f32::consts::PI - 0.22
            } else {
                std::f32::consts::PI
            } + rot_yaw;
            let tilt = if is_syringe {
                -1.08
            } else if p.one_handed {
                -0.14
            } else {
                -0.18
            } + rot_pitch;
            let rot = Quat::from_euler(glam::EulerRot::YXZ, yaw, tilt, rot_roll);
            let model = Mat4::from_scale_rotation_translation(
                Vec3::splat(scale),
                rot,
                center - rot * Vec3::Y * height * scale / 32.,
            );
            // Physical fist/cuff clearance in meters (never shrunk by prop scale) so small
            // grenades, syringes, bandages, cans, and attachments sit cleanly in/above the hand
            // instead of being engulfed by the ~10 cm forearm cuff & protruding fist tip.
            let prop_half_w_m = (width * scale / 32.0).max(0.016);
            let grip_center = model.transform_point3(Vec3::new(0.0, grip, 0.0) / 32.0);
            let (r_wrist, l_wrist) = if p.one_handed {
                // Snug palm contact: glove face touches the grip without burying the item OR leaving a floating air gap.
                let clear = if first_person {
                    Vec3::new(
                        prop_half_w_m * 0.44 + 0.011,
                        -(prop_half_w_m * 0.24 + 0.024),
                        prop_half_w_m * 0.32 + 0.020,
                    )
                } else {
                    Vec3::new(
                        prop_half_w_m * 0.42 + 0.014,
                        -(prop_half_w_m * 0.24 + 0.018),
                        prop_half_w_m * 0.30 + 0.024,
                    )
                };
                let r_w = grip_center + clear;
                let l_w = grip_center + Vec3::new(-(prop_half_w_m + 0.022), -0.016, 0.016);
                (r_w, l_w)
            } else {
                let side_clear = prop_half_w_m + if first_person { 0.018 } else { 0.016 };
                let down_clear = if first_person { -0.014 } else { -0.010 };
                let rear_clear = if first_person { 0.022 } else { 0.016 };
                (
                    grip_center + Vec3::new(side_clear, down_clear, rear_clear),
                    grip_center + Vec3::new(-side_clear, down_clear, rear_clear),
                )
            };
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
                Vec3::new(0.185, -0.148, -0.49) + motion_shift
            } else {
                // One-handed right-side carry in 3P as well (never two-handed across chest).
                eye + Vec3::new(0.25, -0.35, -0.34) + motion_shift * 0.5
            }
        } else if first_person {
            let y = if self == Self::Tablet { -0.078 } else { -0.112 };
            Vec3::new(0.008, y, -0.51) + motion_shift
        } else {
            eye + Vec3::new(0., -0.42, -0.398) + motion_shift * 0.5
        };
        let aircraft = self.folder() == "uav";
        let center = if aircraft {
            center + Vec3::new(0., -0.017, -0.032)
        } else {
            center
        };
        let rot = Quat::from_euler(
            glam::EulerRot::YXZ,
            (if aircraft { 0. } else { std::f32::consts::PI }) + rot_yaw * 0.7,
            tilt + rot_pitch * 0.7,
            rot_roll,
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
            let side_pad = if first_person {
                if self == Self::Radio { 0.48 } else { 0.62 }
            } else {
                0.42
            };
            let base_w = model.transform_point3(
                Vec3::new(
                    (if aircraft { side } else { -side }) * (width + side_pad),
                    grip,
                    if aircraft { 2.8 } else { -0.1 },
                ) / 32.,
            );
            if self == Self::Radio && first_person && side > 0.0 {
                base_w + Vec3::new(-0.004, -0.008, 0.014)
            } else {
                base_w
            }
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

/// Total RQ-20 Puma hand-launch animation duration (`0.70 s`: windup -> throw -> release -> follow-through -> settle).
pub(crate) const PUMA_LAUNCH_DUR_S: f32 = 0.70;
/// Normalized RQ-20 Puma hand-launch progress where the UAV leaves the operator's right hand (`0.245 s`).
pub(crate) const PUMA_LAUNCH_RELEASE_U: f32 = 0.35;

/// Unified 1P + 3P biomechanical sample for the RQ-20 Puma hand-launch throw (`u in 0..=1`).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PumaLaunchSample {
    pub right_hand_1p: Vec3,
    pub left_hand_1p: Vec3,
    pub right_hand_3p: Vec3,
    pub left_hand_3p: Vec3,
    pub prop_rot: Quat,
    /// Torso coil/uncoil delta in YXZ radians (`[yaw, pitch, roll]`).
    pub torso_angles: Vec3,
    /// Subtle head gaze follow-up in YXZ radians (`[yaw, pitch, roll]`).
    pub head_angles: Vec3,
    /// Pelvis weight transfer in model space (`+X` right, `+Y` up, `-Z` forward).
    pub pelvis_shift: Vec3,
}

type HermiteKey = (f32, [f32; 3], [f32; 3]);
const HERMITE_STILL: [f32; 3] = [0.0; 3];

// C1 cubic Hermite evaluator (matches `swallow.rs` tangent convention in units per normalized `u`).
fn hermite_path(s: f32, keys: &[HermiteKey]) -> Vec3 {
    for pair in keys.windows(2) {
        let [(t0, p0, d0), (t1, p1, d1)] = pair else {
            continue;
        };
        if s <= *t1 {
            let dt = t1 - t0;
            let u = ((s - t0) / dt).clamp(0.0, 1.0);
            return Vec3::from_array(*p0).lerp((*p1).into(), u * u * (3.0 - 2.0 * u))
                + (Vec3::from_array(*d0) * (1.0 - u) - Vec3::from_array(*d1) * u)
                    * dt
                    * u
                    * (1.0 - u);
        }
    }
    keys.last().map_or(Vec3::ZERO, |k| k.1.into())
}

/// Evaluates the continuous C1 RQ-20 Puma hand-launch choreography at normalized progress `u in 0..=1`:
/// - `0.00..0.18`: coil torso right, lower left support hand, pull Puma back-right-up.
/// - `0.18..0.35`: uncoil torso forward-left, drive Puma forward-upward with nose pitch-up.
/// - `0.35`: release (Puma hides cleanly while empty right hand preserves full forward-upward tangent).
/// - `0.35..0.52`: empty-hand follow-through apex & gaze tracking upward.
/// - `0.52..1.00`: smooth return of body and hands to natural rest (zero snap at `u = 0` or `u = 1`).
#[must_use]
pub(crate) fn sample_puma_launch(u: f32) -> PumaLaunchSample {
    if !u.is_finite() || u <= 0.0 {
        return PumaLaunchSample {
            prop_rot: Quat::IDENTITY,
            ..Default::default()
        };
    }
    let s = u.clamp(0.0, 1.0);
    let right_hand_1p = hermite_path(
        s,
        &[
            (0.00, [0.000, 0.000, 0.000], HERMITE_STILL),
            (0.18, [0.130, 0.050, 0.095], [0.15, 0.15, 0.05]),
            (0.35, [0.015, 0.185, -0.160], [-0.85, 0.90, -1.35]),
            (0.50, [-0.060, 0.240, -0.220], [-0.05, -0.15, 0.15]),
            (0.76, [0.068, 0.045, -0.008], [0.44, -0.62, 0.85]),
            (1.00, [0.137, -0.041, 0.134], HERMITE_STILL),
        ],
    );
    let left_hand_1p = hermite_path(
        s,
        &[
            (0.00, [0.000, 0.000, 0.000], HERMITE_STILL),
            (0.18, [-0.140, -0.180, 0.160], [-0.55, -0.75, 0.75]),
            (0.35, [-0.200, -0.285, 0.265], [-0.20, -0.35, 0.35]),
            (0.52, [-0.220, -0.320, 0.305], [0.02, -0.05, 0.04]),
            (1.00, [-0.200, -0.325, 0.300], HERMITE_STILL),
        ],
    );
    let right_hand_3p = hermite_path(
        s,
        &[
            (0.00, [0.000, 0.000, 0.000], HERMITE_STILL),
            (0.18, [0.240, 0.105, 0.080], [0.25, 0.20, 0.05]),
            (0.35, [0.095, 0.285, -0.320], [-1.15, 1.15, -1.95]),
            (0.50, [-0.035, 0.365, -0.405], [-0.10, -0.20, 0.25]),
            (0.76, [0.140, -0.120, 0.080], [0.65, -1.65, 1.60]),
            (1.00, [0.235, -0.380, 0.318], HERMITE_STILL),
        ],
    );
    let left_hand_3p = hermite_path(
        s,
        &[
            (0.00, [0.000, 0.000, 0.000], HERMITE_STILL),
            (0.18, [-0.210, -0.210, 0.080], [-0.70, -0.85, 0.85]),
            (0.35, [-0.265, -0.335, 0.340], [-0.20, -0.45, 1.35]),
            (0.52, [-0.280, -0.375, 0.490], [0.05, -0.05, -0.15]),
            (0.76, [-0.255, -0.380, 0.385], [0.10, -0.02, -0.45]),
            (1.00, [-0.235, -0.380, 0.318], HERMITE_STILL),
        ],
    );
    let prop_angles = hermite_path(
        s,
        &[
            (0.00, [0.000, 0.000, 0.000], HERMITE_STILL),
            (0.18, [-0.18, -0.06, -0.14], [-0.20, 0.10, -0.10]),
            (0.35, [0.12, 0.36, 0.08], [1.40, 1.60, 0.85]),
            (0.50, [0.22, 0.44, 0.14], [0.10, -0.20, -0.10]),
            (1.00, [0.00, 0.00, 0.00], HERMITE_STILL),
        ],
    );
    let torso_angles = hermite_path(
        s,
        &[
            (0.00, [0.000, 0.000, 0.000], HERMITE_STILL),
            (0.18, [-0.34, 0.05, -0.07], [-0.20, 0.05, -0.05]),
            (0.35, [0.20, -0.13, 0.06], [2.40, -0.75, 0.55]),
            (0.50, [0.38, -0.17, 0.09], [0.15, 0.05, -0.05]),
            (0.76, [0.16, -0.06, 0.03], [-0.90, 0.42, -0.22]),
            (1.00, [0.00, 0.00, 0.00], HERMITE_STILL),
        ],
    );
    let head_angles = hermite_path(
        s,
        &[
            (0.00, [0.000, 0.000, 0.000], HERMITE_STILL),
            (0.18, [-0.08, -0.04, -0.03], [-0.05, 0.05, 0.00]),
            (0.35, [0.04, 0.10, 0.02], [0.40, 0.65, 0.18]),
            (0.52, [0.06, 0.16, 0.02], [-0.05, 0.05, -0.04]),
            (0.78, [0.02, 0.06, 0.01], [-0.15, -0.38, -0.04]),
            (1.00, [0.00, 0.00, 0.00], HERMITE_STILL),
        ],
    );
    let pelvis_shift = hermite_path(
        s,
        &[
            (0.00, [0.000, 0.000, 0.000], HERMITE_STILL),
            (0.18, [0.042, -0.025, 0.038], [0.04, -0.02, 0.04]),
            (0.35, [-0.018, -0.022, -0.048], [-0.30, 0.02, -0.45]),
            (0.50, [-0.036, -0.030, -0.068], [0.02, 0.02, 0.04]),
            (0.76, [-0.012, -0.012, -0.024], [0.08, 0.07, 0.16]),
            (1.00, [0.000, 0.000, 0.000], HERMITE_STILL),
        ],
    );
    PumaLaunchSample {
        right_hand_1p,
        left_hand_1p,
        right_hand_3p,
        left_hand_3p,
        prop_rot: Quat::from_euler(
            glam::EulerRot::YXZ,
            prop_angles.x,
            prop_angles.y,
            prop_angles.z,
        ),
        torso_angles,
        head_angles,
        pelvis_shift,
    }
}

pub(crate) const GRENADE_PIN_DURATION_S: f32 = 0.74;
pub(crate) const GRENADE_THROW_DURATION_S: f32 = 0.62;
pub(crate) const GRENADE_THROW_RELEASE_U: f32 = 0.44;
pub(crate) const GRENADE_SPOON_FLY_DURATION_S: f32 = 0.35;

/// Evaluates Kimodo-SOMA derived full-body torso/head/pelvis motion for grenade pin-pull,
/// cook coil, and overhand/underhand throw so 3P avatars animate with genuine athletic mechanics.
#[must_use]
pub(crate) fn sample_grenade_body(op: Operator) -> Option<(Vec3, Vec3, Vec3)> {
    let throwing = op.grenade_throw > 0.001;
    let under_w = smooth(op.grenade_under_w);
    if throwing {
        let u = (1.0 - op.grenade_throw).clamp(0.0, 1.0);
        let over_torso = hermite_path(
            u,
            &[
                (0.00, [-0.26, -0.05, -0.05], HERMITE_STILL),
                (0.22, [-0.62, -0.09, -0.10], [-0.40, -0.05, -0.05]),
                (0.44, [0.18, 0.14, 0.08], [3.10, 0.85, 0.65]),
                (0.62, [0.42, 0.20, 0.10], [0.10, 0.05, -0.05]),
                (1.00, [0.00, 0.00, 0.00], HERMITE_STILL),
            ],
        );
        let under_torso = hermite_path(
            u,
            &[
                (0.00, [-0.14, 0.08, -0.04], HERMITE_STILL),
                (0.22, [-0.30, 0.18, -0.06], [-0.20, 0.15, -0.04]),
                (0.44, [0.10, 0.24, 0.04], [1.45, 0.20, 0.30]),
                (0.62, [0.22, 0.16, 0.05], [0.05, -0.15, -0.05]),
                (1.00, [0.00, 0.00, 0.00], HERMITE_STILL),
            ],
        );
        let torso = over_torso.lerp(under_torso, under_w);
        // Counter-rotate head so eyes stay locked on target through torso coil and whip.
        let head = Vec3::new(-torso.x * 0.68, -torso.y * 0.35, -torso.z * 0.45);
        let pelvis = hermite_path(
            u,
            &[
                (0.00, [0.025, -0.015, 0.020], HERMITE_STILL),
                (0.22, [0.048, -0.032, 0.045], [0.05, -0.03, 0.05]),
                (0.44, [-0.015, -0.025, -0.045], [-0.28, 0.04, -0.40]),
                (0.62, [-0.030, -0.028, -0.055], [0.02, 0.02, 0.05]),
                (1.00, [0.000, 0.000, 0.000], HERMITE_STILL),
            ],
        );
        return Some((torso, head, pelvis));
    }
    let pin_w = smooth(op.grenade_pin_w);
    let cook_w = smooth(op.grenade_cook_w);
    let active = pin_w.max(cook_w);
    if active <= 0.005 {
        return None;
    }
    let u_pin = (op.grenade_pin_t / GRENADE_PIN_DURATION_S).clamp(0.0, 1.0);
    let pull_impulse = hermite_path(
        u_pin,
        &[
            (0.00, [0.00, 0.00, 0.00], HERMITE_STILL),
            (0.32, [0.16, 0.07, 0.04], [0.35, 0.10, 0.08]),
            (0.62, [0.24, 0.05, 0.06], [0.05, -0.08, -0.05]),
            (1.00, [-0.26, -0.05, -0.05], HERMITE_STILL),
        ],
    );
    let cook_coil = Vec3::new(-0.34, -0.06, -0.06).lerp(Vec3::new(-0.18, 0.10, -0.04), under_w);
    let torso = pull_impulse.lerp(cook_coil, cook_w) * active;
    let head = Vec3::new(-torso.x * 0.72, -torso.y * 0.30, -torso.z * 0.40);
    let pelvis = Vec3::new(0.022 * cook_w, -0.018 * active, 0.020 * cook_w);
    Some((torso, head, pelvis))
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
    pub grenade_pin_t: f32,
    pub grenade_cook_t: f32,
    /// Smoothed dt-independent blend weights (`0..1`) eliminating 1-frame grenade pose snaps.
    pub grenade_pin_w: f32,
    pub grenade_cook_w: f32,
    pub grenade_under_w: f32,
    /// Normalized RQ-20 Puma hand-launch progress (`0.0` when inactive, `0.0..=1.0` while launching).
    pub puma_launch: f32,
    live: bool,
}
fn smooth(x: f32) -> f32 {
    x * x * (3. - 2. * x)
}
fn ramp(x: f32, target: bool, dt: f32, seconds: f32) -> f32 {
    (x + if target { dt / seconds } else { -dt / seconds }).clamp(0., 1.)
}
fn smooth_approach(x: &mut f32, target: f32, dt: f32, rate: f32) {
    *x += (target - *x) * (1.0 - (-dt * rate).exp());
}
impl Operator {
    /// Advances non-grenade carrier state (raise/stow, goggles, sticks, button press).
    /// Local 1P/3P callers sync `grenade_*` from `InfantryControlState` and then call
    /// `advance_grenade_blends(dt)` once so `grenade_pin_t` never double-steps.
    pub fn advance_carrier(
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

    pub fn advance(
        &mut self,
        wanted: Option<Device>,
        visual: Option<&sector0_protocol::messages::PeerUavVisualEntry>,
        dt: f32,
    ) {
        self.advance_carrier(wanted, visual, dt);
        let dt = dt.clamp(0., 0.1);
        if let Some(v) = visual {
            self.grenade_pin = v.grenade_pin_pulled;
            self.grenade_cook = v.grenade_spoon_popped;
            if self.grenade_cook {
                self.grenade_cook_t = (self.grenade_cook_t + dt).min(5.0);
            } else {
                self.grenade_cook_t = 0.0;
            }
        }
        self.advance_grenade_blends(dt);
    }

    pub fn advance_grenade_blends(&mut self, dt: f32) {
        let dt = dt.clamp(0.0, 0.1);
        let throwing = self.grenade_throw > 0.001;
        if self.grenade_pin && !throwing {
            self.grenade_pin_t = (self.grenade_pin_t + dt).min(4.0);
        } else if !self.grenade_pin && !self.grenade_cook && !throwing {
            self.grenade_pin_t = 0.0;
        }
        let pin_target = if self.grenade_pin && !throwing { 1.0 } else { 0.0 };
        let cook_target = if self.grenade_cook && !throwing { 1.0 } else { 0.0 };
        smooth_approach(&mut self.grenade_pin_w, pin_target, dt, 13.0);
        smooth_approach(&mut self.grenade_cook_w, cook_target, dt, 10.5);
        smooth_approach(
            &mut self.grenade_under_w,
            f32::from(self.grenade_underhand),
            dt,
            10.0,
        );
    }

    pub fn show_grenade_left_hand(self) -> bool {
        self.grenade_pin_w > 0.02
            || self.grenade_cook_w > 0.02
            || self.grenade_pin
            || self.grenade_cook
            || self.grenade_throw > 0.02
    }

    /// True once the thrown grenade has physically left the right hand (`u >= 0.44`),
    /// shared identically between 1P viewmodel and 3P avatar so neither flashes it back at the end.
    #[must_use]
    pub fn grenade_throw_hides_prop(self) -> bool {
        self.grenade_throw > 0.0 && (1.0 - self.grenade_throw) >= GRENADE_THROW_RELEASE_U
    }

    /// True once the hand-launched RQ-20 Puma has left the right hand (`u >= 0.35`).
    #[must_use]
    pub fn puma_launch_hides_prop(self) -> bool {
        self.puma_launch >= PUMA_LAUNCH_RELEASE_U
    }

    /// Feeds normalized Puma hand-launch progress (`0.0` when idle, `(0.0..=1.0]` while active)
    /// and prevents a ghost Puma from reappearing during stow once the empty-hand follow-through finishes.
    pub fn sync_puma_launch(&mut self, progress_01: f32, resting_wanted: Option<Device>) {
        let prev = self.puma_launch;
        let next = if progress_01.is_finite() && progress_01 > 0.0 {
            progress_01.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.puma_launch = next;
        if next > 0.0 {
            self.held = Some(Device::Puma);
            self.raise = 1.0;
        } else if prev > 0.0 && self.held == Some(Device::Puma) {
            self.held = resting_wanted;
            self.raise = 0.0;
        }
    }

    pub fn pose(
        self,
        d: Device,
        eye: Vec3,
        first: bool,
        time: f32,
        motion: HandMotion,
    ) -> (Mat4, Vec3, Vec3) {
        let (mut base, mut r, mut l) = d.pose(eye, first, time, motion);
        if d == Device::Puma && self.puma_launch > 0.0 {
            let sample = sample_puma_launch(self.puma_launch);
            let hand_shift = if first {
                sample.right_hand_1p
            } else {
                sample.right_hand_3p
            };
            let left_shift = if first {
                sample.left_hand_1p
            } else {
                sample.left_hand_3p
            };
            let c = base.w_axis.truncate();
            let launch_shift = Mat4::from_rotation_translation(
                sample.prop_rot,
                c - sample.prop_rot * c + hand_shift,
            );
            base = launch_shift * base;
            r = launch_shift.transform_point3(r);
            l += left_shift;
        }
        if d.is_grenade() {
            // Tactile 4-beat 1P/3P grenade sequence:
            // 0.00..0.22 bring & index pin ring -> 0.22..0.42 twist/tug cotter resistance ->
            // 0.42..0.76 snap-yank ring clear of fuze -> 0.76..1.00 ready/cook coil with live sway ->
            // windup & forward whip (prop + server release synchronized at u=0.44) -> follow-through.
            let pin_w = smooth(self.grenade_pin_w);
            let cook_w = smooth(self.grenade_cook_w);
            let under_w = smooth(self.grenade_under_w);
            let active_prep = pin_w.max(cook_w);
            let u_pin = (self.grenade_pin_t / GRENADE_PIN_DURATION_S).clamp(0.0, 1.0);

            let tremor = if cook_w > 0.05 {
                let freq = 24.0 + self.grenade_cook_t * 5.0;
                Vec3::new((time * freq).sin(), (time * freq * 1.3).cos(), 0.0) * (0.0028 * cook_w)
            } else {
                Vec3::ZERO
            };

            // Right hand rolls grenade toward chest center so `pin_ring` faces camera-left, braces
            // against the split-pin tug (u=0.22..0.42), kicks back slightly as the pin pops loose
            // (u=0.42..0.72), then settles into an athletic overhand or underhand throw coil.
            let over_ready_pos = Vec3::new(0.078, 0.072, 0.095);
            let under_ready_pos = Vec3::new(0.048, -0.098, 0.076);
            let ready_pos = over_ready_pos.lerp(under_ready_pos, under_w);
            let pin_stage_pos = hermite_path(
                u_pin,
                &[
                    (0.00, [0.000, 0.000, 0.000], HERMITE_STILL),
                    (0.22, [-0.095, 0.044, 0.008], [-0.14, 0.06, 0.02]),
                    (0.42, [-0.108, 0.050, 0.012], [0.08, 0.03, 0.02]),
                    (0.62, [-0.046, 0.064, 0.034], [0.34, 0.08, 0.10]),
                    (0.80, [0.034, 0.072, 0.072], [0.32, 0.06, 0.18]),
                    (1.00, ready_pos.to_array(), HERMITE_STILL),
                ],
            );
            let prep_pos = pin_stage_pos.lerp(ready_pos, cook_w) * active_prep + tremor;

            let over_ready_rot = Vec3::new(0.46, -0.24, -0.28);
            let under_ready_rot = Vec3::new(-0.38, 0.16, -0.20);
            let ready_rot_v = over_ready_rot.lerp(under_ready_rot, under_w);
            let pin_stage_rot_v = hermite_path(
                u_pin,
                &[
                    (0.00, [0.00, 0.00, 0.00], HERMITE_STILL),
                    (0.22, [0.16, 0.42, 0.34], [0.18, 0.25, 0.20]),
                    (0.42, [0.22, 0.48, 0.42], [0.08, 0.05, 0.06]),
                    (0.66, [0.18, 0.14, 0.02], [0.24, -0.65, -0.75]),
                    (1.00, ready_rot_v.to_array(), HERMITE_STILL),
                ],
            );
            let prep_rot_v = pin_stage_rot_v.lerp(ready_rot_v, cook_w) * active_prep;
            let prep_rot = Quat::from_euler(
                glam::EulerRot::XYZ,
                prep_rot_v.x,
                prep_rot_v.y,
                prep_rot_v.z,
            );

            let (throw_pos, throw_rot, throw_blend) = if self.grenade_throw > 0.001 {
                let u = (1.0 - self.grenade_throw).clamp(0.0, 1.0);
                // Distinct cock-back windup (u=0..0.24) before explosive forward whip & release (u=0.44).
                let start_p = ready_pos;
                let over_p = hermite_path(
                    u,
                    &[
                        (0.00, start_p.to_array(), HERMITE_STILL),
                        (
                            0.20,
                            [start_p.x + 0.036, start_p.y + 0.046, start_p.z + 0.044],
                            [0.06, 0.12, 0.08],
                        ),
                        (0.47, [-0.054, 0.050, -0.232], [-0.48, -0.10, -0.88]),
                        (0.70, [-0.100, -0.150, -0.155], [-0.06, -0.40, 0.30]),
                        (1.00, [0.000, 0.000, 0.000], HERMITE_STILL),
                    ],
                );
                let under_p = hermite_path(
                    u,
                    &[
                        (0.00, start_p.to_array(), HERMITE_STILL),
                        (
                            0.20,
                            [start_p.x + 0.020, start_p.y - 0.060, start_p.z + 0.044],
                            [0.04, -0.12, 0.08],
                        ),
                        (0.47, [-0.032, 0.105, -0.224], [-0.34, 0.84, -0.86]),
                        (0.70, [-0.038, 0.138, -0.145], [0.04, 0.04, 0.25]),
                        (1.00, [0.000, 0.000, 0.000], HERMITE_STILL),
                    ],
                );
                let over_r = hermite_path(
                    u,
                    &[
                        (0.00, ready_rot_v.to_array(), HERMITE_STILL),
                        (0.22, [0.70, -0.30, -0.34], [0.40, -0.20, -0.20]),
                        (0.46, [-0.88, 0.14, 0.24], [-3.10, 1.05, 1.35]),
                        (0.68, [-1.04, 0.22, 0.28], [0.15, -0.10, -0.15]),
                        (1.00, [0.00, 0.00, 0.00], HERMITE_STILL),
                    ],
                );
                let under_r = hermite_path(
                    u,
                    &[
                        (0.00, ready_rot_v.to_array(), HERMITE_STILL),
                        (0.22, [-0.60, 0.18, -0.22], [-0.30, 0.10, -0.10]),
                        (0.46, [0.58, -0.06, 0.18], [2.35, -0.45, 0.82]),
                        (0.68, [0.64, -0.08, 0.16], [-0.15, 0.05, -0.10]),
                        (1.00, [0.00, 0.00, 0.00], HERMITE_STILL),
                    ],
                );
                let rp = over_p.lerp(under_p, under_w);
                let rr = over_r.lerp(under_r, under_w);
                let blend_in = smooth((u / 0.12).clamp(0.0, 1.0));
                (
                    rp,
                    Quat::from_euler(glam::EulerRot::XYZ, rr.x, rr.y, rr.z),
                    blend_in,
                )
            } else {
                (Vec3::ZERO, Quat::IDENTITY, 0.0)
            };

            let final_pos = prep_pos.lerp(throw_pos, throw_blend);
            let final_rot = prep_rot.slerp(throw_rot, throw_blend);
            let c = base.w_axis.truncate();
            let shift = Mat4::from_rotation_translation(final_rot, c - final_rot * c + final_pos);
            base = shift * base;
            r = shift.transform_point3(r);

            // Organic breathing + stride + look-lag so the off-hand stays alive instead of freezing.
            let walk_w = motion.walk_strength.clamp(0.0, 1.0);
            let live_left_sway = Vec3::new(
                (time * 1.45).cos() * 0.0075
                    - motion.walk_phase.sin() * 0.015 * walk_w
                    - motion.sway_yaw_deg.clamp(-14.0, 14.0) * 0.0014
                    - motion.strafe_lean_deg.clamp(-10.0, 10.0) * 0.0016,
                (time * 2.15).sin() * 0.0125
                    + (motion.walk_phase * 2.0).cos() * 0.010 * walk_w
                    - motion.sway_pitch_deg.clamp(-14.0, 14.0) * 0.0012
                    - motion.landing_dip_m * 0.55
                    - motion.vertical_lag_m * 0.35,
                (time * 1.15).sin() * 0.0055 + motion.walk_phase.cos() * 0.008 * walk_w,
            ) + tremor * 0.65;

            // Left hand: curves up onto the exact `pin_ring` pivot, twists/tugs against cotter
            // friction (u=0.22..0.42), snaps cleanly outward-left with the detached ring (u=0.42..0.74),
            // then lowers into a relaxed, breathing counter-balance aiming posture!
            let left_rest = eye
                + if first {
                    Vec3::new(-0.34, -0.44, -0.18)
                } else {
                    Vec3::new(-0.26, -0.52, -0.22)
                };
            let pin_ring_world = base.transform_point3(Vec3::new(0.9 / 32.0, 6.7 / 32.0, 0.0));
            let pin_tug_world = pin_ring_world + Vec3::new(-0.026, 0.008, 0.006);
            let pin_yank_world = pin_ring_world + Vec3::new(-0.215, -0.022, 0.032);
            let guide_base = eye
                + if first {
                    Vec3::new(-0.245, -0.165, -0.415).lerp(
                        Vec3::new(-0.215, -0.125, -0.455),
                        cook_w,
                    )
                } else {
                    Vec3::new(-0.22, -0.26, -0.48)
                };
            let guide_pt = guide_base + live_left_sway;
            let left_pin_arc = if u_pin < 0.22 {
                let s = smooth(u_pin / 0.22);
                let curve_arc = Vec3::new(-0.045, 0.055, -0.035) * (s * (1.0 - s) * 4.0);
                left_rest.lerp(pin_ring_world, s) + curve_arc
            } else if u_pin < 0.42 {
                let s = smooth((u_pin - 0.22) / 0.20);
                let twist_dip = Vec3::new(0.0, -0.012, 0.008) * (s * (1.0 - s) * 4.0);
                pin_ring_world.lerp(pin_tug_world, s) + twist_dip
            } else if u_pin < 0.74 {
                let s = smooth((u_pin - 0.42) / 0.32);
                let snap_arc = Vec3::new(-0.024, 0.018, 0.010) * (s * (1.0 - s) * 4.0);
                pin_tug_world.lerp(pin_yank_world, s) + snap_arc
            } else {
                let s = smooth((u_pin - 0.74) / 0.26);
                let drop_arc = Vec3::new(-0.035, -0.032, 0.015) * (s * (1.0 - s) * 4.0);
                pin_yank_world.lerp(guide_pt, s) + drop_arc
            };
            let left_prep = left_rest.lerp(left_pin_arc.lerp(guide_pt, cook_w), active_prep);
            if self.grenade_throw > 0.001 {
                let u = (1.0 - self.grenade_throw).clamp(0.0, 1.0);
                // Reach slightly forward to aim during windup, then counter-pull left arm back as right arm whips!
                let windup_sight = guide_pt + Vec3::new(0.018, 0.026, -0.048);
                let counter_pull = eye
                    + if first {
                        Vec3::new(-0.34, -0.35, -0.14)
                    } else {
                        Vec3::new(-0.34, -0.38, -0.06)
                    };
                let left_throw = if u < 0.24 {
                    left_prep.lerp(windup_sight, smooth(u / 0.24))
                } else if u < 0.56 {
                    windup_sight.lerp(counter_pull, smooth((u - 0.24) / 0.32))
                } else {
                    counter_pull.lerp(left_rest, smooth((u - 0.56) / 0.44))
                };
                l = left_throw;
            } else {
                l = left_prep;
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
        let u_pin = (self.grenade_pin_t / GRENADE_PIN_DURATION_S).clamp(0.0, 1.0);
        let u_spoon = (self.grenade_cook_t / GRENADE_SPOON_FLY_DURATION_S).clamp(0.0, 1.0);
        // Physically pull `pin_ring` out of the fuze while `grenade_pin_t` advances (`u_pin < 0.84`),
        // and spring `safety_spoon` open & flying off while `grenade_cook_t` advances (`u_spoon < 0.90`).
        // Static states with elapsed == 0 hide immediately to preserve snapshot/remote contract.
        let animating_pin = self.grenade_pin && self.grenade_pin_t > 0.0 && u_pin < 0.80;
        let animating_spoon = self.grenade_cook && self.grenade_cook_t > 0.0 && u_spoon < 0.90;
        let hide_pin = self.grenade_cook
            || self.grenade_throw > 0.001
            || (self.grenade_pin && !animating_pin);
        let hide_spoon = self.grenade_throw > 0.001 || (self.grenade_cook && !animating_spoon);
        for (i, b) in mesh.bones.iter().enumerate() {
            if (hide_pin && matches!(b.name.as_str(), "pin_ring" | "pin"))
                || (hide_spoon && matches!(b.name.as_str(), "safety_spoon" | "spoon"))
            {
                mats[i] = Mat4::ZERO;
                continue;
            }
            let mut local_shift = Vec3::ZERO;
            let q = match b.name.as_str() {
                "pin_ring" | "pin" if self.grenade_pin => {
                    // 2-stage pull matching the left hand: twist/tug cotter resistance (u=0.22..0.42),
                    // then pull ring completely out of the fuze (+8.6 u local +X = camera-left, u=0.42..0.78).
                    let tug = smooth(((u_pin - 0.22) / 0.20).clamp(0.0, 1.0));
                    let yank = smooth(((u_pin - 0.42) / 0.36).clamp(0.0, 1.0));
                    let pull_u = 1.25 * tug + 7.35 * yank;
                    local_shift = Vec3::new(
                        pull_u / 32.0,
                        (0.35 * tug - 0.95 * yank) / 32.0,
                        (0.45 * yank) / 32.0,
                    );
                    Quat::from_euler(
                        glam::EulerRot::XYZ,
                        (16.0_f32 * yank).to_radians(),
                        (24.0_f32 * tug + 34.0_f32 * yank).to_radians(),
                        (18.0_f32 * tug + 28.0_f32 * yank).to_radians(),
                    )
                }
                "safety_spoon" | "spoon" if self.grenade_cook => {
                    let s = smooth(u_spoon);
                    // Spring flies off to camera-right (local -X) and arches upward then down.
                    local_shift = Vec3::new(
                        -(4.4 / 32.0) * s,
                        (2.4 / 32.0) * s - (3.8 / 32.0) * s * s,
                        -(0.8 / 32.0) * s,
                    );
                    Quat::from_rotation_z((125.0_f32 * s).to_radians())
                }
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
            mats[i] = parent
                * Mat4::from_rotation_translation(rot, b.pivot_m - rot * b.pivot_m + local_shift);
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
            let (m, r, _) = Device::Radio.pose(Vec3::ZERO, true, time, HandMotion::from_walk(1.));
            assert!(m.w_axis.x > 0.14 && r.x > 0.10);
            let (other, r3, _) =
                Device::Radio.pose(Vec3::ZERO, false, time, HandMotion::from_walk(1.));
            assert!(other.w_axis.x > 0.18 && r3.x > 0.15);
        }
    }

    #[test]
    fn all_held_props_keep_fist_clear_of_item_interior_and_bob_while_walking() {
        for prop in HELD_PROPS {
            let dev = Device::Prop(prop);
            let (m0, r0, l0) = dev.pose(Vec3::ZERO, true, 0.0, HandMotion::default());
            let center = m0.transform_point3(
                Vec3::new(0.0, f32::from(prop.center_y_x10) * 0.1, 0.0) / 32.0,
            );
            assert!(
                r0.z > center.z + 0.008,
                "{}: right wrist z={} must stay behind prop center z={}",
                prop.id,
                r0.z,
                center.z
            );
            if prop.one_handed {
                let d = r0.distance(center);
                assert!(
                    (0.028..=0.14).contains(&d),
                    "{}: one-handed wrist must stay in snug palm contact ({d:.3}m)",
                    prop.id,
                );
            } else {
                assert!(r0.x > l0.x, "{}: two-handed right wrist must be right of left", prop.id);
            }
            let (m_walk, _, _) = dev.pose(
                Vec3::ZERO,
                true,
                0.0,
                HandMotion {
                    walk_phase: 1.57,
                    walk_strength: 1.0,
                    sprint: 1.0,
                    ..Default::default()
                },
            );
            let center_walk = m_walk.transform_point3(
                Vec3::new(0.0, f32::from(prop.center_y_x10) * 0.1, 0.0) / 32.0,
            );
            let walk_dist = center_walk.distance(center);
            assert!(
                walk_dist > 0.012 && walk_dist < 0.028,
                "{}: prop center sprint bob should stay calm yet alive (dist={walk_dist:.4})",
                prop.id,
            );
        }
    }

    #[test]
    fn grenade_throw_transitions_smoothly_without_single_frame_jumps() {
        let dev = Device::for_id("f1_frag_grenade").unwrap();
        let mut op = Operator {
            held: Some(dev),
            raise: 1.0,
            ..Default::default()
        };
        let dt = 1.0 / 60.0;
        let mut prev_pos = None;
        for step in 0..90 {
            if step == 10 {
                op.grenade_pin = true;
            } else if step == 28 {
                op.grenade_cook = true;
            } else if step == 46 {
                op.grenade_pin = false;
                op.grenade_cook = false;
                op.grenade_throw = 1.0;
            } else if step > 46 {
                op.grenade_throw = (op.grenade_throw - dt / 0.42).max(0.0);
            }
            op.advance_grenade_blends(dt);
            let (m, _, _) = op.pose(dev, Vec3::ZERO, true, step as f32 * dt, HandMotion::default());
            let pos = m.w_axis.truncate();
            if let Some(prev) = prev_pos {
                let jump = pos.distance(prev);
                assert!(
                    jump < 0.09,
                    "grenade snapped {:.3}m on step {step} (pin={} cook={} throw={:.2})",
                    jump,
                    op.grenade_pin,
                    op.grenade_cook,
                    op.grenade_throw
                );
            }
            prev_pos = Some(pos);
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
            "s0_nocturne",
            "s0_taiga",
            "s0_rift",
            "s0_storm",
            "s0_cinder",
            "s0_slate",
            "s0_ember",
            "s0_dune",
            "s0_ochre",
            "s0_pkm",
            "s0_m249",
            "s0_m240b",
            "s0_rpk74",
            "s0_sv98",
            "s0_m24",
            "s0_m82",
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
        assert_eq!(count, 114);
        assert!(Device::for_id("mag_shotgun_tube_8").is_some());
        assert!(Device::for_id("mag_saiga12_8").is_some());
        assert!(Device::for_id("ammo_box_12g").is_some());
        assert!(Device::for_id("m67_frag_grenade").unwrap().is_grenade());
        assert!(Device::for_id("f1_frag_grenade").unwrap().is_grenade());
    }

    #[test]
    fn controller_contacts_follow_the_same_transform_as_the_screen() {
        for id in ["uav_tablet", "fpv_controller", "mavic_rc"] {
            let device = Device::for_id(id).unwrap();
            let mut anchor = None;
            for step in 0..24 {
                let (m, r, l) =
                    device.pose(Vec3::ZERO, true, step as f32 * 0.1, HandMotion::from_walk(0.7));
                assert!(r.x > l.x && r.z < -0.15 && l.z < -0.15);
                let local = m.inverse().transform_point3(r);
                assert!(local.distance(*anchor.get_or_insert(local)) < 1e-5);
            }
        }
        assert!(Device::for_id("unrelated").is_none());
    }

    #[test]
    fn uav_motion_hides_broken_wings_and_gimbal_or_vtx_without_touching_rato_booster() {
        let uav_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/uav");
        let load = |id: &str| {
            let raw = std::fs::read_to_string(uav_dir.join(id).join(format!("{id}.geo.json")))
                .unwrap();
            crate::geo_mesh::bake_geo_model(&sector0_data::geo::parse_geo_json(&raw).unwrap(), 16.)
        };

        let shahed = load("shahed_136");
        let mut mats = vec![Mat4::IDENTITY; shahed.bones.len()];
        Motion {
            flags: UAV_FLAG_WING_LEFT_DESTROYED,
            ..Default::default()
        }
        .apply(&shahed, &mut mats);
        assert_eq!(mats[shahed.bone_by_name["wing_left"]], Mat4::ZERO);
        assert_eq!(mats[shahed.bone_by_name["wingtip_left"]], Mat4::ZERO);
        assert_eq!(mats[shahed.bone_by_name["elevon_left"]], Mat4::ZERO);
        assert_ne!(mats[shahed.bone_by_name["wing_right"]], Mat4::ZERO);
        assert_ne!(mats[shahed.bone_by_name["rato_booster"]], Mat4::ZERO);

        let mut mats_r = vec![Mat4::IDENTITY; shahed.bones.len()];
        Motion {
            flags: UAV_FLAG_WING_RIGHT_DESTROYED,
            ..Default::default()
        }
        .apply(&shahed, &mut mats_r);
        assert_eq!(mats_r[shahed.bone_by_name["wing_right"]], Mat4::ZERO);
        assert_eq!(mats_r[shahed.bone_by_name["wingtip_right"]], Mat4::ZERO);
        assert_eq!(mats_r[shahed.bone_by_name["elevon_right"]], Mat4::ZERO);
        assert_ne!(mats_r[shahed.bone_by_name["wing_left"]], Mat4::ZERO);

        let quad = load("fpv_quad_10");
        let mut qmats = vec![Mat4::IDENTITY; quad.bones.len()];
        Motion {
            flags: UAV_FLAG_GIMBAL_DESTROYED,
            ..Default::default()
        }
        .apply(&quad, &mut qmats);
        assert_eq!(qmats[quad.bone_by_name["fpv_cam"]], Mat4::ZERO);
        assert_eq!(qmats[quad.bone_by_name["vtx_antenna"]], Mat4::ZERO);
        assert_ne!(qmats[quad.bone_by_name["frame"]], Mat4::ZERO);
    }

    #[test]
    fn held_grenade_bones_hide_pin_ring_after_pull_and_safety_spoon_on_release_or_throw() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/ordnance");
        for id in ["m67_frag_grenade", "f1_frag_grenade"] {
            let raw = std::fs::read_to_string(dir.join(id).join(format!("{id}.geo.json"))).unwrap();
            let baked = crate::geo_mesh::bake_geo_model(
                &sector0_data::geo::parse_geo_json(&raw).unwrap(),
                54.,
            );
            let pin_i = baked.bone_by_name["pin_ring"];
            let spoon_i = baked.bone_by_name["safety_spoon"];
            let body_i = baked.bone_by_name["body"];

            // Idle: both pin_ring and safety_spoon visible.
            let idle = Operator::default().bones(&baked);
            assert_ne!(idle[pin_i], Mat4::ZERO);
            assert_ne!(idle[spoon_i], Mat4::ZERO);
            assert_ne!(idle[body_i], Mat4::ZERO);

            // Pin pulled (spoon still held): pin_ring scaled to 0, safety_spoon still visible.
            let pulled = Operator {
                grenade_pin: true,
                ..Default::default()
            }
            .bones(&baked);
            assert_eq!(pulled[pin_i], Mat4::ZERO);
            assert_ne!(pulled[spoon_i], Mat4::ZERO);
            assert_ne!(pulled[body_i], Mat4::ZERO);

            // Spoon popped / cooking: both pin_ring and safety_spoon scaled to 0.
            let cooking = Operator {
                grenade_pin: true,
                grenade_cook: true,
                ..Default::default()
            }
            .bones(&baked);
            assert_eq!(cooking[pin_i], Mat4::ZERO);
            assert_eq!(cooking[spoon_i], Mat4::ZERO);
            assert_ne!(cooking[body_i], Mat4::ZERO);

            // Throw animation after release: both pin_ring and safety_spoon scaled to 0.
            let thrown = Operator {
                grenade_throw: 0.75,
                ..Default::default()
            }
            .bones(&baked);
            assert_eq!(thrown[pin_i], Mat4::ZERO);
            assert_eq!(thrown[spoon_i], Mat4::ZERO);
            assert_ne!(thrown[body_i], Mat4::ZERO);
        }
    }

    #[test]
    fn puma_hand_launch_pose_is_c1_smooth_hides_at_release_and_clears_without_ghost_pop() {
        let mut op = Operator {
            held: Some(Device::Puma),
            raise: 1.0,
            ..Default::default()
        };
        let idle = op.pose(Device::Puma, Vec3::ZERO, true, 0.0, HandMotion::default());
        let steps = 42usize;
        let mut prev_r = idle.1;
        let mut prev_l = idle.2;
        let mut max_y = f32::NEG_INFINITY;
        let mut min_z = f32::INFINITY;
        for step in 1..=steps {
            let u = step as f32 / steps as f32;
            op.sync_puma_launch(u, None);
            assert_eq!(op.held, Some(Device::Puma));
            assert_eq!(op.puma_launch_hides_prop(), u >= PUMA_LAUNCH_RELEASE_U);
            let (m, r, l) = op.pose(Device::Puma, Vec3::ZERO, true, 0.0, HandMotion::default());
            assert!(m.is_finite() && r.is_finite() && l.is_finite());
            assert!(
                r.distance(prev_r) < 0.08,
                "1P right hand snapped {:.4}m at u={u:.3}",
                r.distance(prev_r)
            );
            assert!(
                l.distance(prev_l) < 0.08,
                "1P left hand snapped {:.4}m at u={u:.3}",
                l.distance(prev_l)
            );
            max_y = max_y.max(r.y);
            min_z = min_z.min(r.z);
            prev_r = r;
            prev_l = l;
        }
        // Right hand must surge visibly upward & forward during throw/follow-through,
        // then settle smoothly onto the 1P unarmed free-hand rest position at u = 1.0.
        assert!(max_y > idle.1.y + 0.18 && min_z < idle.1.z - 0.18);
        let free_rest = sector0_medical::body_pose::gait::free_wrist_offset(0.0, 0.0, 0.0);
        assert!(
            prev_r.distance(free_rest) < 0.02,
            "1P right hand should settle near unarmed free rest {free_rest:?}, got {prev_r:?}"
        );
        // Survival finish (resting_wanted = None): clears held cleanly with zero ghost Puma.
        op.sync_puma_launch(0.0, None);
        assert_eq!(op.held, None);
        assert_eq!(op.raise, 0.0);
        assert!(!op.puma_launch_hides_prop());
        // Creative finish (resting_wanted = Some(Puma)): raises next Puma from below (raise = 0).
        op.sync_puma_launch(0.5, Some(Device::Puma));
        op.sync_puma_launch(0.0, Some(Device::Puma));
        assert_eq!(op.held, Some(Device::Puma));
        assert_eq!(op.raise, 0.0);
    }

    #[test]
    fn studio_grenade_pin_pull_and_throw_animate_bones_and_release_smoothly() {
        let root = crate::vehicle::catalog::default_assets_root();
        let raw = std::fs::read_to_string(
            root.join("ordnance/m67_frag_grenade/m67_frag_grenade.geo.json"),
        )
        .expect("m67 geo");
        let parsed = sector0_data::geo::parse_geo_json(&raw).expect("parse m67");
        let mesh = crate::geo_mesh::bake_geo_model(&parsed, 32.0);
        let pin_idx = mesh.bone_by_name["pin_ring"];
        let spoon_idx = mesh.bone_by_name["safety_spoon"];

        let dev = Device::for_id("m67_frag_grenade").expect("m67 device");
        let mut op = Operator {
            held: Some(dev),
            raise: 1.0,
            grenade_pin: true,
            ..Default::default()
        };
        // Mid pin-pull (u_pin ≈ 0.405 -> tug, u_pin ≈ 0.65 -> full pull clear of fuze).
        for _ in 0..18 {
            op.advance_grenade_blends(1.0 / 60.0);
        }
        let mid_bones = op.bones(&mesh);
        assert_ne!(mid_bones[pin_idx], Mat4::ZERO, "pin_ring must still be animating mid-pull");
        assert!(mid_bones[pin_idx].w_axis.x > 0.02, "pin_ring must pull outward along +X");
        for _ in 0..11 {
            op.advance_grenade_blends(1.0 / 60.0);
        }
        let yank_bones = op.bones(&mesh);
        assert_ne!(yank_bones[pin_idx], Mat4::ZERO, "pin_ring must visibly clear fuze before drop");
        assert!(
            yank_bones[pin_idx].w_axis.x > 0.14,
            "pin_ring must detach far out along +X ({:.3}m)",
            yank_bones[pin_idx].w_axis.x
        );
        assert!(sample_grenade_body(op).is_some(), "3P torso must animate during pin pull");

        // Complete pin pull: pin hides cleanly, spoon still seated until cook starts.
        for _ in 0..18 {
            op.advance_grenade_blends(1.0 / 60.0);
        }
        let done_pin_bones = op.bones(&mesh);
        assert_eq!(done_pin_bones[pin_idx], Mat4::ZERO);
        assert_ne!(done_pin_bones[spoon_idx], Mat4::ZERO);

        // Held ready stance: left hand must stay alive with breathing motion instead of freezing static.
        let (_, _, l_t0) = op.pose(dev, Vec3::ZERO, true, 0.0, HandMotion::default());
        let (_, _, l_t1) = op.pose(dev, Vec3::ZERO, true, 0.75, HandMotion::default());
        assert!(
            l_t0.distance(l_t1) > 0.010,
            "left hand should breathe organically while holding pin-pulled grenade, delta={:.4}m",
            l_t0.distance(l_t1)
        );

        // Start cook: spoon flips off cleanly before disappearing.
        op.grenade_cook = true;
        op.grenade_cook_t = 0.14;
        let cook_bones = op.bones(&mesh);
        assert_ne!(cook_bones[spoon_idx], Mat4::ZERO);
        let spoon_piv = mesh.bones[spoon_idx].pivot_m;
        assert!(
            cook_bones[spoon_idx].transform_point3(spoon_piv).x < spoon_piv.x - 0.02,
            "safety_spoon must fly off to -X"
        );

        // Throw arc: prop stays visible during windup (u=0.20), hides cleanly at u>=0.44..0.99.
        op.grenade_pin = false;
        op.grenade_cook = false;
        op.grenade_throw = 0.80; // u = 0.20 (windup)
        assert!(!op.grenade_throw_hides_prop());
        op.grenade_throw = 0.50; // u = 0.50 (post-release)
        assert!(op.grenade_throw_hides_prop());
        op.grenade_throw = 0.005; // u = 0.995 (must never flash grenade back!)
        assert!(op.grenade_throw_hides_prop());
        assert!(sample_grenade_body(op).is_some());
    }
}

//! Timed presentation of existing Sector-0 provisions and self-treatment clips.
use super::anim::{
    ActiveWeaponClip, MAX_WEAPON_BONES, WeaponAnimPlayback, WeaponAnimSet, evaluate_weapon_bones,
    parse_weapon_animation_json,
};
use crate::geo_mesh::BakedGeoMesh;
use glam::{EulerRot, Mat4, Quat, Vec3};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Meal,
    Water,
    Syringe,
}

impl Kind {
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "mre_ration" => Some(Self::Meal),
            "canteen_water" => Some(Self::Water),
            "morphine_syringe" => Some(Self::Syringe),
            _ => None,
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::Meal => "mre_ration",
            Self::Water => "canteen_water",
            Self::Syringe => "morphine_syringe",
        }
    }
    pub fn folder(self) -> &'static str {
        if self == Self::Syringe {
            "medical"
        } else {
            "provisions"
        }
    }
    pub fn duration(self) -> f32 {
        match self {
            Self::Meal => 2.7,
            Self::Water => 2.15,
            Self::Syringe => 1.9,
        }
    }
    pub fn contact(self) -> f32 {
        match self {
            Self::Meal => 1.51,
            Self::Water => 1.09,
            Self::Syringe => 1.04,
        }
    }
    pub fn sounds(self) -> [&'static str; 2] {
        match self {
            Self::Meal => ["med/fx/mre_tear.ogg", "med/fx/eat_bite.ogg"],
            Self::Water => ["med/fx/canteen_open.ogg", "med/fx/drink_sip.ogg"],
            Self::Syringe => ["med/fx/syringe_cap_pop.ogg", "med/fx/syringe_inject.ogg"],
        }
    }
    pub fn clips(self, root: &Path) -> WeaponAnimSet {
        let path = root
            .join(self.folder())
            .join(self.id())
            .join(format!("{}.animation.json", self.id()));
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| parse_weapon_animation_json(&s))
            .unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Use {
    pub kind: Kind,
    pub elapsed: f32,
    pub slot: u8,
    pub accepted: bool,
    pub commit: bool,
    pub committed: bool,
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

// Coordinates in the baked ration model (Bedrock X already mirrored).
// The mouth of the pouch spans x = ±1.96 and z = ±0.54 at y = 5.2.
const BOWL: Vec3 = Vec3::new(0.62, 2.29, -0.05);
const HANDLE: Vec3 = Vec3::new(0.62, 4.61, -0.03);
const PORTION: Vec3 = Vec3::new(0., 1.28, 0.);
const UNITS: f32 = 32.;

struct Scoop {
    spoon: Mat4,
    food: Mat4,
    hand: Vec3,
}

fn scoop(t: f32) -> Scoop {
    let ramp = |a: f32, b: f32| smooth((t - a) / (b - a));
    let grasp = ramp(0.54, 0.81);
    let dip = ramp(0.80, 0.95);
    let up = ramp(0.97, 1.26);
    let turn = ramp(1.235, 1.48);
    let bite = ramp(1.26, 1.55);
    let return_hand = ramp(1.63, 2.19);
    let unfold = ramp(0.51, 0.77);
    let bowl = Vec3::new(
        0.34 - 0.45 * dip,
        2.32 + 0.50 * unfold - 0.88 * dip + 4.62 * up,
        0.,
    ) + Vec3::new(1.93, -0.10, 5.1) * bite
        + Vec3::new(2.92, -2.57, -3.92) * return_hand;
    // Approach the rim from the side so the forearm doesn't hide the spoon.
    let angle = -0.42 * unfold - 0.75 * ramp(1.075, 1.255) - 0.36 * turn - 0.34 * return_hand;
    let rotation = Quat::from_rotation_z(angle) * Quat::from_rotation_x(0.22 * turn);
    let scale = Vec3::new(1.34, 1.02 + 0.96 * unfold, 1.32);
    let spoon = Mat4::from_scale_rotation_translation(scale, rotation, bowl / UNITS)
        * Mat4::from_translation(-BOWL / UNITS);
    let held = spoon.transform_point3(HANDLE / UNITS);
    let hand = Vec3::new(3.43, 5.05, 0.58).lerp(held * UNITS, grasp) / UNITS;
    // Keep the portion small enough to fit inside the pouch, then carry
    // it on the spoon until the bite. Never rewind it through a side wall.
    let amount = ramp(0.83, 0.96) * (1. - ramp(Kind::Meal.contact(), 1.65));
    let food = if amount > 0.001 {
        Mat4::from_scale_rotation_translation(
            Vec3::new(0.44, 0.53, 0.78) * amount,
            Quat::from_rotation_z(-0.15 * turn),
            (bowl + Vec3::new(-0.20 * turn, 0.78, 0.)) / UNITS,
        ) * Mat4::from_translation(-PORTION / UNITS)
    } else {
        Mat4::ZERO
    };
    Scoop { spoon, food, hand }
}
impl Use {
    pub fn new(kind: Kind, slot: u8) -> Self {
        Self {
            kind,
            slot,
            elapsed: 0.,
            accepted: false,
            commit: kind != Kind::Syringe,
            committed: false,
        }
    }
    pub fn playback(self) -> WeaponAnimPlayback {
        let t = self.elapsed;
        let (clip, time_s) = match self.kind {
            Kind::Meal if t < 0.8 => ("animation.mre_ration.tear_open", t),
            Kind::Meal if t < 2.2 => ("animation.mre_ration.eat_spoon_loop", t - 0.8),
            Kind::Meal => ("animation.mre_ration.fold_close", t - 2.2),
            Kind::Water if t < 0.55 => ("animation.canteen_water.open_cap", t),
            Kind::Water if t < 1.65 => ("animation.canteen_water.drink_sip_loop", t - 0.55),
            Kind::Water => ("animation.canteen_water.close_cap", t - 1.65),
            Kind::Syringe => ("animation.morphine_syringe.uncap_inject", t),
        };
        WeaponAnimPlayback {
            clip: ActiveWeaponClip::Use(clip),
            time_s,
            ..Default::default()
        }
    }
    pub fn bones(self, mesh: &BakedGeoMesh, clips: &WeaponAnimSet) -> [Mat4; MAX_WEAPON_BONES] {
        let mut bones = evaluate_weapon_bones(mesh, clips, self.playback());
        if self.kind == Kind::Meal {
            let s = scoop(self.elapsed);
            for (name, value) in [("spoon", s.spoon), ("food_chunk", s.food)] {
                if let Some(bone) = mesh.bone_by_name.get(name).and_then(|i| bones.get_mut(*i)) {
                    *bone = value;
                }
            }
        }
        bones
    }

    // Position, orientation and wrist contacts in camera or player coordinates.
    pub fn pose(self, eye: Vec3, first_person: bool) -> (Mat4, Vec3, Vec3) {
        let t = self.elapsed;
        let hold = smooth(t / 0.32) * smooth((self.kind.duration() - t) / 0.38);
        let lift = smooth((t - self.kind.contact() + 0.63) / 0.55)
            * smooth((self.kind.contact() + 0.62 - t) / 0.54);
        let rest = if first_person {
            Vec3::new(0.113, -0.216, -0.465)
        } else {
            Vec3::new(0.18, -0.485, -0.465)
        };
        let lower = Vec3::Y * (1. - hold) * if first_person { 0.44 } else { 0.28 };
        let (target, angles, r, l) = match self.kind {
            Kind::Meal => {
                let scale = if first_person { 1.16 } else { 1.48 };
                let pos = if first_person {
                    Vec3::new(-0.089, -0.302, -0.476)
                } else {
                    Vec3::new(-0.10, -0.423, -0.553)
                };
                let tilt = Quat::from_rotation_x(0.12 - 0.13 * lift);
                let center = eye + pos + Vec3::Y * (0.017 * lift) - lower;
                let root = Mat4::from_scale_rotation_translation(Vec3::splat(scale), tilt, center);
                let right = root.transform_point3(scoop(t).hand);
                let left = root.transform_point3(Vec3::new(-2.61, 2.37, 0.23) / UNITS);
                return (root, right, left);
            }
            Kind::Water => (
                if first_person {
                    Vec3::new(0.048, -0.072, -0.422)
                } else {
                    Vec3::new(0.04, -0.09, -0.41)
                },
                Vec3::new(0.06 * lift, 0., 0.12),
                Vec3::new(0.088, 0.024, 0.038 * lift),
                Vec3::new(-0.096, 0.035, 0.051 * lift),
            ),
            Kind::Syringe => (
                if first_person {
                    Vec3::new(0.026, -0.147, -0.427)
                } else {
                    Vec3::new(0.04, -0.355, -0.48)
                },
                Vec3::new(-0.18, 1.30, 0.08),
                Vec3::new(0., 0., 0.074),
                Vec3::new(0., -0.034, -0.155),
            ),
        };
        let center = eye + rest.lerp(target, lift) - lower;
        let rot = Quat::from_euler(EulerRot::YXZ, angles.y, angles.x, angles.z);
        (
            Mat4::from_scale_rotation_translation(
                Vec3::splat(if first_person { 1.12 } else { 1.45 }),
                rot,
                center,
            ),
            center + rot * r,
            center + rot * l,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spoon_clears_rim_before_swing_and_portion_disappears_at_contact() {
        let path = crate::vehicle::catalog::default_assets_root()
            .join("provisions/mre_ration/mre_ration.geo.json");
        let model =
            sector0_data::geo::parse_geo_json(&std::fs::read_to_string(path).unwrap()).unwrap();
        let mesh = crate::geo_mesh::bake_geo_model(&model, 32.);
        let clips = Kind::Meal.clips(&crate::vehicle::catalog::default_assets_root());
        let mut u = Use::new(Kind::Meal, 0);
        for i in 0..=270 {
            u.elapsed = i as f32 * 0.01;
            let bones = u.bones(&mesh, &clips);
            let spoon = bones[mesh.bone_by_name["spoon"]];
            let food = bones[mesh.bone_by_name["food_chunk"]];
            let bowl = spoon.transform_point3(Vec3::new(0.62, 2.29, -0.05) / 32.);
            let bite = food.transform_point3(Vec3::new(0., 1.28, 0.) / 32.);
            if u.elapsed > 0.85 && u.elapsed < 1.48 {
                assert!(bowl.distance(bite) < 0.026, "{i} {bite:?} {bowl:?}");
            }
            if u.elapsed >= 1.67 {
                assert!(food.determinant().abs() < 0.00001);
            }
            if u.elapsed > 0.84 && u.elapsed < 2.1 {
                for fp in [true, false] {
                    let (root, hand, _) = u.pose(Vec3::ZERO, fp);
                    let handle = spoon.transform_point3(Vec3::new(0.62, 4.61, -0.03) / 32.);
                    assert!(
                        hand.distance(root.transform_point3(handle)) < 0.018,
                        "grip at {i}"
                    );
                }
            }
            if (0.85..1.55).contains(&u.elapsed) && bowl.y * 32. < 5.85 {
                assert!(bowl.x.abs() * 32. < 1.31 && bowl.z.abs() * 32. < 0.26);
            }
            if u.elapsed < 1.55 {
                for name in ["spoon", "food_chunk"] {
                    let bone = mesh.bone_by_name[name];
                    if bones[bone] == Mat4::ZERO {
                        continue;
                    }
                    for v in mesh.vertices.iter().filter(|v| v.bone_idx as usize == bone) {
                        let point = bones[bone].transform_point3(v.pos.into()) * UNITS;
                        if point.y < 5.2 {
                            assert!(
                                point.x.abs() < 1.96 && point.z.abs() < 0.54 && point.y > 0.44,
                                "{name} hit pouch at {i}: {point:?}"
                            );
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn all_use_phases_resolve_real_bedrock_keys() {
        for kind in [Kind::Meal, Kind::Water, Kind::Syringe] {
            let clips = kind.clips(&crate::vehicle::catalog::default_assets_root());
            let mut action = Use::new(kind, 1);
            for t in [0.15, kind.contact(), kind.duration() - 0.05] {
                action.elapsed = t;
                let clip = &clips.clips[action.playback().clip.clip_name()];
                assert!(!clip.bones.is_empty());
                assert!(action.pose(Vec3::ZERO, true).0.is_finite());
            }
        }
    }
}

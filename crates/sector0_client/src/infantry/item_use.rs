//! Timed presentation of existing Sector-0 provisions and self-treatment clips.
use super::anim::{
    ActiveWeaponClip, MAX_WEAPON_BONES, WeaponAnimPlayback, WeaponAnimSet, evaluate_weapon_bones,
    parse_weapon_animation_json,
};
use crate::geo_mesh::BakedGeoMesh;
use glam::{Mat4, Vec3};
use sector0_medical::body_pose::prop::{Provision, scoop};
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
    pub fn shared(self) -> Provision {
        match self {
            Self::Meal => Provision::Meal,
            Self::Water => Provision::Water,
            Self::Syringe => Provision::Syringe,
        }
    }
    pub fn duration(self) -> f32 {
        self.shared().duration()
    }
    pub fn contact(self) -> f32 {
        self.shared().contact()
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
    pub source: Option<u64>,
    pub direct: bool,
    pub commit: bool,
    pub committed: bool,
}

#[cfg(test)]
const UNITS: f32 = 32.;

impl Use {
    pub fn new(kind: Kind, slot: u8) -> Self {
        Self {
            kind,
            slot,
            elapsed: 0.,
            accepted: false,
            source: None,
            direct: false,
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

    pub fn pose(self, eye: Vec3, first_person: bool) -> (Mat4, Vec3, Vec3) {
        self.kind.shared().pose(self.elapsed, eye, first_person)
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

//! Timed presentation of existing Sector-0 provisions and self-treatment clips.
use super::anim::{
    ActiveWeaponClip, MAX_WEAPON_BONES, WeaponAnimPlayback, WeaponAnimSet, evaluate_weapon_bones,
    parse_weapon_animation_json,
};
use crate::geo_mesh::BakedGeoMesh;
use glam::{Mat4, Vec3};
use sector0_medical::body_pose::prop::Provision;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Meal,
    Water,
    Syringe,
    Bottle,
    Drink,
    Bar,
    Can,
}

impl Kind {
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "mre_ration" => Some(Self::Meal),
            "canteen_water" => Some(Self::Water),
            "morphine_syringe" => Some(Self::Syringe),
            "water_bottle" => Some(Self::Bottle),
            "energy_drink" => Some(Self::Drink),
            "ration_bar" => Some(Self::Bar),
            "tushonka_can" => Some(Self::Can),
            _ => None,
        }
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::Meal => "mre_ration",
            Self::Water => "canteen_water",
            Self::Syringe => "morphine_syringe",
            Self::Bottle => "water_bottle",
            Self::Drink => "energy_drink",
            Self::Bar => "ration_bar",
            Self::Can => "tushonka_can",
        }
    }
    pub fn drink(self) -> bool {
        matches!(self, Self::Water | Self::Drink | Self::Bottle)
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
            Self::Bottle => Provision::Bottle,
            Self::Drink => Provision::Drink,
            Self::Bar => Provision::Bar,
            Self::Can => Provision::Can,
        }
    }
    pub fn duration(self) -> f32 {
        self.shared().duration()
    }
    pub fn contact(self) -> f32 {
        self.shared().contact()
    }
    #[cfg(test)]
    pub fn sounds(self) -> [&'static str; 2] {
        self.sounds_variant(0)
    }
    pub fn sounds_variant(self, variant: usize) -> [&'static str; 2] {
        let eat = ["med/fx/eat_bite.ogg", "med/fx/eat_bite_2.ogg"][variant & 1];
        let sip = ["med/fx/drink_sip.ogg", "med/fx/drink_sip_2.ogg"][variant & 1];
        match self {
            Self::Meal | Self::Bar => ["med/fx/mre_tear.ogg", eat],
            Self::Can => ["med/fx/can_pop.ogg", eat],
            Self::Water | Self::Bottle => ["med/fx/canteen_open.ogg", sip],
            Self::Drink => ["med/fx/can_pop.ogg", sip],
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
            .map(|mut set| {
                // Both hands and prop follow the same root. Preserve the authored detail tracks.
                for clip in set.clips.values_mut() {
                    clip.bones.remove("root");
                    clip.looped = false;
                }
                set
            })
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
            Kind::Meal if t < 3.72 => ("animation.mre_ration.eat_spoon_loop", (t - 0.8) % 1.4),
            Kind::Meal => ("animation.mre_ration.fold_close", t - 3.72),
            Kind::Water if t < 0.55 => ("animation.canteen_water.open_cap", t),
            Kind::Water if t < 1.65 => ("animation.canteen_water.drink_sip_loop", t - 0.55),
            Kind::Water => ("animation.canteen_water.close_cap", t - 1.65),
            Kind::Syringe => ("animation.morphine_syringe.uncap_inject", t),
            Kind::Bottle if t < 0.45 => ("animation.water_bottle.open_cap", t),
            Kind::Bottle if t < 1.65 => {
                ("animation.water_bottle.drink_sip_loop", (t - 0.45) / 1.20)
            }
            Kind::Bottle => ("animation.water_bottle.close_cap", t - 1.65),
            Kind::Drink if t < 0.45 => ("animation.energy_drink.crack_tab", t),
            Kind::Drink => (
                "animation.energy_drink.drink_sip_loop",
                (t - 0.45).min(0.95),
            ),
            Kind::Bar if t < 1.05 => ("animation.ration_bar.unwrap_quick", t * 0.4 / 1.05),
            Kind::Bar => ("animation.ration_bar.bite_loop", (t - 1.05).min(0.90)),
            Kind::Can if t < 0.85 => ("animation.tushonka_can.pop_can", t),
            Kind::Can => ("animation.tushonka_can.eat_spoon_loop", (t - 0.85) % 1.45),
        };
        WeaponAnimPlayback {
            clip: ActiveWeaponClip::Use(clip),
            time_s,
            ..Default::default()
        }
    }
    pub fn bones(self, mesh: &BakedGeoMesh, clips: &WeaponAnimSet) -> [Mat4; MAX_WEAPON_BONES] {
        let mut bones = evaluate_weapon_bones(mesh, clips, self.playback());
        if matches!(self.kind, Kind::Meal | Kind::Can | Kind::Bar) {
            // Build the complete state explicitly. Switching authored clips must not
            // restore a closed lid, reset a bite, or detach a separate ring bone.
            bones.fill(Mat4::IDENTITY);
            let mut set = |name: &str, value: Mat4| {
                if let Some(b) = mesh.bone_by_name.get(name).and_then(|i| bones.get_mut(*i)) {
                    *b = value;
                }
            };
            let kind = self.kind.shared();
            if self.kind == Kind::Bar {
                let (top, piece) = kind.wrapper(self.elapsed);
                set(
                    "wrapper_top",
                    if self.elapsed < 1.46 { top } else { Mat4::ZERO },
                );
                set("bar_piece_1", piece);
            } else {
                let s = kind.serving(self.elapsed);
                set("spoon", s.spoon);
                set("food_chunk", s.food);
                set("meat_level", s.level);
                set("lid", s.seal);
                set("pull_ring", s.tab);
                set("tear_strip", s.seal);
            }
            return bones;
        }
        // The fluid level persists while the cap closes.
        if self.kind == Kind::Bottle && self.elapsed >= 1.65 {
            let last = WeaponAnimPlayback {
                clip: ActiveWeaponClip::Use("animation.water_bottle.drink_sip_loop"),
                time_s: 1.0,
                ..Default::default()
            };
            let sip = evaluate_weapon_bones(mesh, clips, last);
            if let Some(&j) = mesh.bone_by_name.get("liquid_lvl")
                && let (Some(dst), Some(src)) = (bones.get_mut(j), sip.get(j))
            {
                *dst = *src;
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
    fn one_portion_does_not_refill_when_the_hand_lowers() {
        let root = crate::vehicle::catalog::default_assets_root();
        for (kind, name, at) in [
            (Kind::Bottle, "liquid_lvl", 1.65),
            (Kind::Bar, "bar_piece_1", 2.1),
            (Kind::Can, "meat_level", 3.57),
        ] {
            let path = root
                .join("provisions")
                .join(kind.id())
                .join(format!("{}.geo.json", kind.id()));
            let geo =
                sector0_data::geo::parse_geo_json(&std::fs::read_to_string(path).unwrap()).unwrap();
            let baked = crate::geo_mesh::bake_geo_model(&geo, 32.);
            let set = kind.clips(&root);
            let value = |t| {
                let mut u = Use::new(kind, 0);
                u.elapsed = t;
                u.bones(&baked, &set)[baked.bone_by_name[name]]
            };
            let before = value(at - 0.001);
            assert!(
                value(kind.duration() - 0.001).abs_diff_eq(before, 0.002),
                "{name}"
            );
            assert!(!before.abs_diff_eq(value(0.), 0.00001), "{name}");
        }
    }

    #[test]
    fn all_use_phases_resolve_real_bedrock_keys() {
        for kind in [
            Kind::Meal,
            Kind::Water,
            Kind::Syringe,
            Kind::Bottle,
            Kind::Drink,
            Kind::Bar,
            Kind::Can,
        ] {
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

    #[test]
    fn canned_provisions_use_can_pop_and_alternate_verified_consume_variants() {
        let sounds_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../client/src/main/resources/assets/sector0/sounds");
        assert_eq!(Kind::Can.sounds()[0], "med/fx/can_pop.ogg");
        assert_eq!(Kind::Drink.sounds()[0], "med/fx/can_pop.ogg");
        assert_eq!(Kind::Meal.sounds()[0], "med/fx/mre_tear.ogg");
        assert_eq!(Kind::Water.sounds()[0], "med/fx/canteen_open.ogg");

        for kind in [
            Kind::Meal,
            Kind::Water,
            Kind::Syringe,
            Kind::Bottle,
            Kind::Drink,
            Kind::Bar,
            Kind::Can,
        ] {
            let v0 = kind.sounds_variant(0);
            let v1 = kind.sounds_variant(1);
            if kind != Kind::Syringe {
                assert_ne!(v0[1], v1[1], "{kind:?} should alternate _2 consume clip");
            }
            for clip in [v0[0], v0[1], v1[0], v1[1]] {
                assert!(
                    sounds_root.join(clip).is_file(),
                    "missing provision sound on disk: {clip}"
                );
            }
        }
    }
}

#[cfg(test)]
mod meals_11 {
    use super::*;
    use glam::Vec3;
    #[test]
    fn both_spoonfuls_reach_the_lips_and_clear_the_rim() {
        for (kind, bowl, grip, rim, inner) in [
            (
                Kind::Meal,
                Vec3::new(0.62, 2.29, -0.05),
                Vec3::new(0.62, 4.61, -0.03),
                5.2,
                Vec3::new(1.96, 0., 0.54),
            ),
            (
                Kind::Can,
                Vec3::new(0., 0.79, 1.81),
                Vec3::new(0., 2.85, 1.8),
                2.86,
                Vec3::new(1.36, 0., 1.36),
            ),
        ] {
            let path = crate::vehicle::catalog::default_assets_root();
            let raw = std::fs::read_to_string(
                path.join("provisions")
                    .join(kind.id())
                    .join(format!("{}.geo.json", kind.id())),
            )
            .unwrap();
            let mesh = crate::geo_mesh::bake_geo_model(
                &sector0_data::geo::parse_geo_json(&raw).unwrap(),
                32.,
            );
            let set = kind.clips(&path);
            let mut u = Use::new(kind, 0);
            let mut visits = 0;
            let mut loaded = 0;
            let mut near = false;
            let mut was_loaded = false;
            let mut dips = 0;
            let mut entering = false;
            let mut last = None::<Vec3>;
            for i in 0..=(kind.duration() * 100.) as i32 {
                u.elapsed = i as f32 / 100.;
                let bones = u.bones(&mesh, &set);
                let spoon = bones[mesh.bone_by_name["spoon"]];
                if spoon == Mat4::ZERO {
                    continue;
                }
                let (root, palm, _) = u.pose(Vec3::ZERO, true);
                let at = spoon.transform_point3(bowl / UNITS) * UNITS;
                let tip = root.transform_point3(at / UNITS);
                if let Some(prev) = last {
                    assert!(
                        tip.distance(prev) < 0.046,
                        "spoon jump {kind:?} {i} {tip:?} {prev:?}"
                    );
                }
                last = Some(tip);
                for fp in [true, false] {
                    let (p, r, _) = u.pose(Vec3::ZERO, fp);
                    assert!(
                        r.distance((p * spoon).transform_point3(grip / UNITS)) < 0.018,
                        "grip {kind:?} {i} {palm:?}"
                    );
                }
                let close = tip.z > -0.15 && tip.x.abs() < 0.042 && tip.y > -0.115;
                if close && !near {
                    visits += 1;
                }
                near = close;
                let down = at.y < rim - 0.42;
                if down && !entering {
                    dips += 1;
                }
                entering = down;
                let portion = bones[mesh.bone_by_name["food_chunk"]];
                let filled = portion != Mat4::ZERO;
                if filled && !was_loaded {
                    loaded += 1;
                }
                was_loaded = filled;
                if filled {
                    let center = portion.transform_point3(Vec3::new(0., 1.28, 0.) / UNITS);
                    assert!((at / UNITS).distance(center) < 0.027, "floating food {i}");
                }
                for name in ["spoon", "food_chunk"] {
                    let idx = mesh.bone_by_name[name];
                    if bones[idx] == Mat4::ZERO {
                        continue;
                    }
                    for v in mesh.vertices.iter().filter(|v| v.bone_idx as usize == idx) {
                        let p = bones[idx].transform_point3(v.pos.into()) * UNITS;
                        if p.y < rim {
                            assert!(
                                p.x.abs() < inner.x && p.z.abs() < inner.z && p.y > 0.44,
                                "{kind:?} {name} hit wall at {i}: {p:?}"
                            );
                        }
                    }
                }
            }
            assert_eq!((visits, loaded, dips), (2, 2, 2), "{kind:?}");
        }
    }

    #[test]
    fn opened_end_reaches_the_face_and_sleeve_does_not_float() {
        let kind = Kind::Bar;
        let path = crate::vehicle::catalog::default_assets_root();
        let raw = std::fs::read_to_string(path.join("provisions/ration_bar/ration_bar.geo.json"))
            .unwrap();
        let mesh =
            crate::geo_mesh::bake_geo_model(&sector0_data::geo::parse_geo_json(&raw).unwrap(), 32.);
        let set = kind.clips(&path);
        let mut u = Use::new(kind, 0);
        for first in [true, false] {
            for i in 0..=272 {
                u.elapsed = i as f32 / 100.;
                let (p, _, l) = u.pose(Vec3::ZERO, first);
                let bones = u.bones(&mesh, &set);
                let cap = bones[mesh.bone_by_name["wrapper_top"]];
                if cap != Mat4::ZERO {
                    assert!(
                        l.distance((p * cap).transform_point3(Vec3::new(0., 0.29, -2.14) / UNITS))
                            < 0.005
                    );
                }
                if (u.elapsed - kind.contact()).abs() < 0.005 {
                    let end = p.transform_point3(Vec3::new(0., 0.38, -1.56) / UNITS);
                    let wrapped = p.transform_point3(Vec3::new(0., 0.38, 1.56) / UNITS);
                    assert!(end.z > wrapped.z + 0.07);
                    assert!(end.x.abs() < 0.01 && end.y > -0.1);
                    assert_eq!(cap, Mat4::ZERO);
                }
            }
        }
    }

    #[test]
    fn pull_ring_stays_on_the_can_and_both_lids_stay_open() {
        for item in [Provision::Meal, Provision::Can] {
            let last = item.serving(item.duration());
            let pin = Vec3::new(0., 3.04, -0.61) / UNITS;
            let hinge = if item == Provision::Can {
                Vec3::new(0., 2.90, -1.44)
            } else {
                Vec3::new(0., 5.2, -0.62)
            } / UNITS;
            for i in 0..=400 {
                let s = item.serving(i as f32 / 100.);
                assert!(
                    s.seal
                        .transform_point3(pin)
                        .distance(s.tab.transform_point3(pin))
                        < 1e-5
                );
                assert!(s.seal.transform_point3(hinge).distance(hinge) < 1e-5);
                if i >= 100 {
                    assert!(s.seal.abs_diff_eq(last.seal, 1e-6));
                }
            }
        }
    }
}

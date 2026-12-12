use std::collections::HashMap;
use std::path::Path;

use glam::{Mat4, Quat, Vec3};
use sector0_data::geo::bedrock_rotation_to_quat;

use crate::geo_mesh::BakedGeoMesh;

pub const MAX_WEAPON_BONES: usize = 48;

#[derive(Clone, Debug)]
pub struct AnimKeyframe {
    pub time_s: f32,
    pub value: Vec3,
    pub smooth: bool,
}

#[derive(Clone, Debug, Default)]
pub struct BoneTrack {
    pub position: Vec<AnimKeyframe>,
    pub rotation: Vec<AnimKeyframe>,
}

#[derive(Clone, Debug, Default)]
pub struct WeaponAnimClip {
    pub length_s: f32,
    pub looped: bool,
    pub bones: HashMap<String, BoneTrack>,
}

#[derive(Clone, Debug, Default)]
pub struct WeaponAnimSet {
    pub clips: HashMap<String, WeaponAnimClip>,
}

/// Active weapon animation clip playback state evaluated by `viewmodel_pass`.
#[derive(Clone, Copy, Debug, Default)]
pub struct WeaponAnimPlayback {
    pub clip: ActiveWeaponClip,
    pub time_s: f32,
    pub bolt_kick_m: f32,
    pub fire_mode_auto: bool,
    pub has_optic: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActiveWeaponClip {
    #[default]
    Idle,
    Draw,
    Fire,
    FireAds,
    ReloadTactical,
    ReloadEmpty,
    Inspect,
    MeleeBash,
}

impl ActiveWeaponClip {
    #[must_use]
    pub const fn clip_name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Draw => "draw",
            Self::Fire => "fire",
            Self::FireAds => "fire_ads",
            Self::ReloadTactical => "reload_tactical",
            Self::ReloadEmpty => "reload_empty",
            Self::Inspect => "inspect",
            Self::MeleeBash => "melee_bash",
        }
    }
}

fn parse_vec3_value(v: &serde_json::Value) -> Option<(Vec3, bool)> {
    if let Some(arr) = v.as_array()
        && arr.len() >= 3
    {
        let x = arr[0].as_f64()? as f32;
        let y = arr[1].as_f64()? as f32;
        let z = arr[2].as_f64()? as f32;
        return Some((Vec3::new(x, y, z), false));
    }
    if let Some(obj) = v.as_object() {
        let post = obj.get("post")?.as_array()?;
        if post.len() < 3 {
            return None;
        }
        let x = post[0].as_f64()? as f32;
        let y = post[1].as_f64()? as f32;
        let z = post[2].as_f64()? as f32;
        let smooth = obj
            .get("lerp_mode")
            .and_then(|m| m.as_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("catmullrom"));
        return Some((Vec3::new(x, y, z), smooth));
    }
    None
}

fn parse_channel(val: Option<&serde_json::Value>) -> Vec<AnimKeyframe> {
    let Some(val) = val else {
        return Vec::new();
    };
    if let Some((v, smooth)) = parse_vec3_value(val) {
        return vec![AnimKeyframe {
            time_s: 0.0,
            value: v,
            smooth,
        }];
    }
    let Some(map) = val.as_object() else {
        return Vec::new();
    };
    let mut keys = Vec::with_capacity(map.len());
    for (k, v) in map {
        let Ok(t) = k.parse::<f32>() else {
            continue;
        };
        if !t.is_finite() {
            continue;
        }
        if let Some((vec, smooth)) = parse_vec3_value(v) {
            keys.push(AnimKeyframe {
                time_s: t,
                value: vec,
                smooth,
            });
        }
    }
    keys.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
    keys
}

/// Parses a Bedrock `*.animation.json` file into a lightweight keyframe table.
#[must_use]
pub fn parse_weapon_animation_json(raw: &str) -> Option<WeaponAnimSet> {
    let root: serde_json::Value = serde_json::from_str(raw).ok()?;
    let anims = root.get("animations")?.as_object()?;
    let mut clips = HashMap::with_capacity(anims.len());
    for (name, clip_val) in anims {
        let Some(clip_obj) = clip_val.as_object() else {
            continue;
        };
        let length_s = clip_obj
            .get("animation_length")
            .and_then(|v| v.as_f64())
            .unwrap_or(1.0) as f32;
        let looped = clip_obj
            .get("loop")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let mut bones = HashMap::new();
        if let Some(bmap) = clip_obj.get("bones").and_then(|v| v.as_object()) {
            for (bname, bval) in bmap {
                let track = BoneTrack {
                    position: parse_channel(bval.get("position")),
                    rotation: parse_channel(bval.get("rotation")),
                };
                if !track.position.is_empty() || !track.rotation.is_empty() {
                    bones.insert(bname.clone(), track);
                }
            }
        }
        clips.insert(
            name.clone(),
            WeaponAnimClip {
                length_s: length_s.max(0.01),
                looped,
                bones,
            },
        );
    }
    Some(WeaponAnimSet { clips })
}

#[must_use]
pub fn load_weapon_animation_set(assets_root: &Path, weapon_id: &str) -> WeaponAnimSet {
    let path = assets_root
        .join("weapons")
        .join(weapon_id)
        .join(format!("{weapon_id}.animation.json"));
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| parse_weapon_animation_json(&raw))
        .unwrap_or_default()
}

fn sample_channel(keys: &[AnimKeyframe], t: f32) -> Vec3 {
    if keys.is_empty() {
        return Vec3::ZERO;
    }
    if keys.len() == 1 || t <= keys[0].time_s {
        return keys[0].value;
    }
    let last = keys.len() - 1;
    if t >= keys[last].time_s {
        return keys[last].value;
    }
    let mut i = 0;
    while i + 1 < keys.len() && keys[i + 1].time_s <= t {
        i += 1;
    }
    let a = &keys[i];
    let b = &keys[i + 1];
    let span = (b.time_s - a.time_s).max(1e-5);
    let u = ((t - a.time_s) / span).clamp(0.0, 1.0);
    if a.smooth || b.smooth {
        // Hermite smoothstep-weighted cubic blend for smooth Catmull-Rom-style motion without overshoot.
        let p0 = if i > 0 { keys[i - 1].value } else { a.value };
        let p1 = a.value;
        let p2 = b.value;
        let p3 = if i + 2 < keys.len() {
            keys[i + 2].value
        } else {
            b.value
        };
        let u2 = u * u;
        let u3 = u2 * u;
        0.5 * ((2.0 * p1)
            + (-p0 + p2) * u
            + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * u2
            + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * u3)
    } else {
        a.value.lerp(b.value, u)
    }
}

fn mirror_x_quat(q: Quat) -> Quat {
    Quat::from_xyzw(q.x, -q.y, -q.z, q.w).normalize()
}

/// Evaluates up to `MAX_WEAPON_BONES` hierarchical bone matrices in mirrored weapon-local meters
/// from a `.geo.json` skeleton and `.animation.json` clip playback state.
#[must_use]
pub fn evaluate_weapon_bones(
    baked: &BakedGeoMesh,
    anims: &WeaponAnimSet,
    playback: WeaponAnimPlayback,
) -> [Mat4; MAX_WEAPON_BONES] {
    let n = baked.bones.len().min(MAX_WEAPON_BONES);
    let mut world = [Mat4::IDENTITY; MAX_WEAPON_BONES];
    let mut done = [false; MAX_WEAPON_BONES];
    let clip = anims.clips.get(playback.clip.clip_name());
    let sample_t = if let Some(c) = clip {
        if c.looped {
            playback.time_s.rem_euclid(c.length_s)
        } else {
            playback.time_s.clamp(0.0, c.length_s)
        }
    } else {
        0.0
    };
    let u_per_m = baked.units_per_meter.max(1.0);

    for i in 0..n {
        eval_bone_rec(
            i, baked, clip, sample_t, u_per_m, playback, &mut world, &mut done, 0,
        );
    }
    world
}

#[allow(clippy::too_many_arguments)]
fn eval_bone_rec(
    idx: usize,
    baked: &BakedGeoMesh,
    clip: Option<&WeaponAnimClip>,
    sample_t: f32,
    u_per_m: f32,
    playback: WeaponAnimPlayback,
    world: &mut [Mat4; MAX_WEAPON_BONES],
    done: &mut [bool; MAX_WEAPON_BONES],
    depth: usize,
) -> Mat4 {
    if idx >= MAX_WEAPON_BONES || depth > 24 {
        return Mat4::IDENTITY;
    }
    if done[idx] {
        return world[idx];
    }
    let Some(bone) = baked.bones.get(idx) else {
        return Mat4::IDENTITY;
    };
    let parent_mat = match bone.parent {
        Some(p) if p < MAX_WEAPON_BONES && p != idx => eval_bone_rec(
            p,
            baked,
            clip,
            sample_t,
            u_per_m,
            playback,
            world,
            done,
            depth + 1,
        ),
        _ => Mat4::IDENTITY,
    };

    // Hide rear iron sight cleanly when an optical sight is mounted.
    if playback.has_optic && bone.name == "irons_rear" {
        world[idx] = Mat4::ZERO;
        done[idx] = true;
        return Mat4::ZERO;
    }

    let mut pos_m = Vec3::ZERO;
    let mut anim_rot = Quat::IDENTITY;
    if let Some(track) = clip.and_then(|c| c.bones.get(&bone.name)) {
        if !track.position.is_empty() {
            let p_u = sample_channel(&track.position, sample_t);
            // Bedrock bone animation position: X is mirrored into weapon-local right-handed meters.
            pos_m += Vec3::new(-p_u.x / u_per_m, p_u.y / u_per_m, p_u.z / u_per_m);
        }
        if !track.rotation.is_empty() {
            let r_deg = sample_channel(&track.rotation, sample_t);
            anim_rot = mirror_x_quat(bedrock_rotation_to_quat([r_deg.x, r_deg.y, r_deg.z]));
        }
    }

    // Procedural bolt carrier & charging handle blowback (+Z rearward) overlaid on top of clip.
    if matches!(
        bone.name.as_str(),
        "bolt_carrier" | "charging_handle" | "slide"
    ) {
        pos_m.z += playback.bolt_kick_m;
    }
    // Live fire-selector lever angle (auto vs semi).
    if bone.name == "fire_selector" && playback.fire_mode_auto {
        anim_rot *= Quat::from_rotation_x(18.0_f32.to_radians());
    }

    let pivot = bone.pivot_m;
    let local_rot = anim_rot * bone.rest_rot;
    let local_mat = Mat4::from_translation(pivot + pos_m)
        * Mat4::from_quat(local_rot)
        * Mat4::from_translation(-pivot);

    let res = parent_mat * local_mat;
    world[idx] = res;
    done[idx] = true;
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn parses_real_ak12_animation_json_and_evaluates_reload_mag_motion() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets");
        let anims = load_weapon_animation_set(&root, "ak12_2023");
        assert!(anims.clips.contains_key("draw"));
        assert!(anims.clips.contains_key("fire"));
        assert!(anims.clips.contains_key("reload_tactical"));
        assert!(anims.clips.contains_key("reload_empty"));

        let geo_raw = std::fs::read_to_string(
            root.join("weapons")
                .join("ak12_2023")
                .join("ak12_2023.geo.json"),
        )
        .expect("read ak12 geo");
        let model = sector0_data::geo::parse_geo_json(&geo_raw).expect("parse ak12 geo");
        let baked = crate::geo_mesh::bake_geo_model(&model, 32.0);
        let mag_idx = baked
            .bone_by_name
            .get("slot_mag")
            .copied()
            .expect("slot_mag bone");
        let bones_t0 = evaluate_weapon_bones(
            &baked,
            &anims,
            WeaponAnimPlayback {
                clip: ActiveWeaponClip::ReloadTactical,
                time_s: 0.0,
                ..Default::default()
            },
        );
        let bones_mid = evaluate_weapon_bones(
            &baked,
            &anims,
            WeaponAnimPlayback {
                clip: ActiveWeaponClip::ReloadTactical,
                time_s: 0.85,
                ..Default::default()
            },
        );
        assert_ne!(bones_t0[mag_idx], bones_mid[mag_idx]);
    }
}

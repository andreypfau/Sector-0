use std::collections::HashMap;
use std::path::Path;

use glam::{EulerRot, Mat4, Quat, Vec3};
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
    /// Visibility uses discrete post values. Never interpolate a hidden slot.
    pub scale: Vec<AnimKeyframe>,
}

#[derive(Clone, Debug, Default)]
pub struct WeaponAnimClip {
    pub length_s: f32,
    pub looped: bool,
    pub bones: HashMap<String, BoneTrack>,
    pub cues: Vec<(f32, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct WeaponAnimSet {
    pub clips: HashMap<String, WeaponAnimClip>,
}

impl WeaponAnimSet {
    /// Dedicated wrist tracks replace the legacy procedural reach in both views.
    pub fn drives_left_wrist(&self, clip: ActiveWeaponClip) -> bool {
        self.clips
            .get(clip.clip_name())
            .and_then(|c| c.bones.get("hand_left_ik"))
            .is_some_and(|track| !track.position.is_empty())
    }

    /// Samples authored `"camera"` bone rotation (degrees) at `time_s` for subtle 1P camera follow.
    #[must_use]
    pub fn sample_camera_rot_deg(&self, clip_name: &str, time_s: f32) -> Vec3 {
        let Some(clip) = self.clips.get(clip_name) else {
            return Vec3::ZERO;
        };
        let Some(track) = clip.bones.get("camera") else {
            return Vec3::ZERO;
        };
        if track.rotation.is_empty() {
            return Vec3::ZERO;
        }
        let t = if clip.looped {
            time_s.rem_euclid(clip.length_s)
        } else {
            time_s.clamp(0.0, clip.length_s)
        };
        sample_channel(&track.rotation, t)
    }
}

/// Active weapon animation clip playback state evaluated by `viewmodel_pass`.
#[derive(Clone, Copy, Debug, Default)]
pub struct WeaponAnimPlayback {
    pub clip: ActiveWeaponClip,
    pub time_s: f32,
    pub bolt_kick_m: f32,
    pub fire_mode_auto: bool,
    /// Optional smooth fire-selector lever blend (`0.0` = semi, `1.0` = auto); falls back to `fire_mode_auto` when `None`.
    pub fire_selector_t: Option<f32>,
    pub has_optic: bool,
    /// Repeat counter for `ReloadLoop` (drives subtle per-shell variation).
    pub reload_cycle_index: u8,
    /// Variation amplitude from `ReloadProfile.loop_variation_amp` (0 = none).
    pub loop_variation_amp: f32,
    /// When true, `fire` / `fire_ads` skips `weapon_body` clip transform so procedural `RecoilSolverState` never double-stacks recoil.
    pub suppress_clip_recoil: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActiveWeaponClip {
    #[default]
    Idle,
    Draw,
    PutAway,
    Use(&'static str),
    Fire,
    FireAds,
    FireLastRound,
    BoltCycle,
    LandSoft,
    LandHeavy,
    ReloadTactical,
    ReloadEmpty,
    ReloadStart,
    ReloadEmptyStart,
    ReloadLoop,
    ReloadEnd,
    ReloadCancel,
    Inspect,
    MeleeBash,
}

impl ActiveWeaponClip {
    #[must_use]
    pub const fn clip_name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Draw => "draw",
            Self::PutAway => "put_away",
            Self::Use(name) => name,
            Self::Fire => "fire",
            Self::FireAds => "fire_ads",
            Self::FireLastRound => "fire_last_round",
            Self::BoltCycle => "bolt_cycle",
            Self::LandSoft => "land_soft",
            Self::LandHeavy => "land_heavy",
            Self::ReloadTactical => "reload_tactical",
            Self::ReloadEmpty => "reload_empty",
            Self::ReloadStart => "reload_start",
            Self::ReloadEmptyStart => "reload_empty_start",
            Self::ReloadLoop => "reload_loop",
            Self::ReloadEnd => "reload_end",
            Self::ReloadCancel => "reload_cancel",
            Self::Inspect => "inspect",
            Self::MeleeBash => "melee_bash",
        }
    }

    #[must_use]
    pub const fn is_reload(self) -> bool {
        matches!(
            self,
            Self::ReloadTactical
                | Self::ReloadEmpty
                | Self::ReloadStart
                | Self::ReloadEmptyStart
                | Self::ReloadLoop
                | Self::ReloadEnd
                | Self::ReloadCancel
        )
    }

    #[must_use]
    pub const fn is_cyclic_reload(self) -> bool {
        matches!(
            self,
            Self::ReloadStart
                | Self::ReloadEmptyStart
                | Self::ReloadLoop
                | Self::ReloadEnd
                | Self::ReloadCancel
        )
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
        let value = obj.get("post").or_else(|| obj.get("vector"))?;
        let post = value.get("vector").unwrap_or(value).as_array()?;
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
                    scale: parse_channel(bval.get("scale")),
                };
                if !track.position.is_empty()
                    || !track.rotation.is_empty()
                    || !track.scale.is_empty()
                {
                    bones.insert(bname.clone(), track);
                }
            }
        }
        let mut cues = Vec::new();
        if let Some(map) = clip_obj.get("sound_effects").and_then(|v| v.as_object()) {
            for (key, event) in map {
                if let Ok(t) = key.parse::<f32>()
                    && (0.0..=length_s).contains(&t)
                    && let Some(name) = event.get("effect").and_then(|v| v.as_str())
                {
                    cues.push((t, name.to_owned()));
                }
            }
            cues.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        clips.insert(
            name.clone(),
            WeaponAnimClip {
                cues,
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
        // Time-weighted monotone Hermite. Unevenly spaced keys must not pull a
        // stationary hand past its contact point before the next gesture.
        let tangent = |j: usize| {
            if j == 0 || j + 1 >= keys.len() {
                return Vec3::ZERO;
            }
            let prev = &keys[j - 1];
            let pivot = &keys[j];
            let next = &keys[j + 1];
            let left = (pivot.time_s - prev.time_s).max(1e-5);
            let right = (next.time_s - pivot.time_s).max(1e-5);
            let v0 = (pivot.value - prev.value) / left;
            let v1 = (next.value - pivot.value) / right;
            let w0 = left + 2. * right;
            let w1 = 2. * left + right;
            let slope = |x: f32, y: f32| {
                if x * y <= 0. {
                    0.
                } else {
                    (w0 + w1) / (w0 / x + w1 / y)
                }
            };
            Vec3::new(slope(v0.x, v1.x), slope(v0.y, v1.y), slope(v0.z, v1.z)) * span
        };
        let u2 = u * u;
        let u3 = u2 * u;
        a.value.lerp(b.value, 3. * u2 - 2. * u3)
            + tangent(i) * (u3 - 2. * u2 + u)
            + tangent(i + 1) * (u3 - u2)
    } else {
        a.value.lerp(b.value, u)
    }
}

fn mirror_x_quat(q: Quat) -> Quat {
    Quat::from_xyzw(q.x, -q.y, -q.z, q.w).normalize()
}

/// Shared bind-space path for older clips without wrist keys. Blend directly
/// between contacts instead of making a round trip to rest in two frames.
pub(crate) fn fallback_wrist(
    rest: Vec3,
    first: Option<Mat4>,
    second: Option<Mat4>,
    clip: ActiveWeaponClip,
    phase: f32,
) -> Vec3 {
    let blend = |start: f32, end: f32| {
        let t = ((phase - start) / (end - start)).clamp(0., 1.);
        t * t * (3. - 2. * t)
    };
    if clip.is_cyclic_reload() {
        let port = first.map_or(rest + Vec3::new(-0.02, -0.05, 0.04), |m| {
            m.w_axis.truncate() + Vec3::new(-0.024, -0.032, 0.014)
        });
        let w = match clip {
            ActiveWeaponClip::ReloadStart | ActiveWeaponClip::ReloadEmptyStart => blend(0.0, 0.85),
            ActiveWeaponClip::ReloadLoop => 1.0 - 0.18 * (phase * std::f32::consts::PI).sin(),
            ActiveWeaponClip::ReloadEnd | ActiveWeaponClip::ReloadCancel => 1.0 - blend(0.15, 0.98),
            _ => 0.0,
        };
        return rest.lerp(port, w);
    }
    let mut target = first.map_or(rest, |m| {
        m.w_axis.truncate() + Vec3::new(-0.027, -0.035, 0.015)
    });
    if clip == ActiveWeaponClip::ReloadEmpty
        && let Some(m) = second
    {
        let outside = m.w_axis.truncate().with_x(-0.074);
        target = target.lerp(outside, blend(0.58, 0.78));
    }
    let out = if clip == ActiveWeaponClip::ReloadEmpty {
        0.82
    } else {
        0.68
    };
    rest.lerp(target, blend(0., 0.16) * (1. - blend(out, 0.99)))
}

fn reload_track(track: &[AnimKeyframe], t: f32, duration: f32) -> Vec3 {
    let sample = |at: f32| sample_channel(track, at.clamp(0., duration));
    // Keep a light 28 ms anti-kink filter on body/wrist curves without blurring mag swaps.
    let radius = t.min(duration - t).clamp(0., 0.028);
    let inner = sample(t - radius * 0.5) + sample(t + radius * 0.5);
    let outer = sample(t - radius) + sample(t + radius);
    (sample(t) * 6. + inner * 4. + outer) / 16.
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
    } else if playback.clip == ActiveWeaponClip::ReloadLoop {
        playback.time_s.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let u_per_m = baked.units_per_meter.max(1.0);

    for i in 0..n {
        eval_bone_rec(
            i, baked, clip, sample_t, u_per_m, playback, &mut world, &mut done, 0,
        );
    }
    // Both perspectives draw exactly one attachment. The authored handoff
    // from old to new track must move the hand and the item together.
    if let Some(clip) = clip
        && let Some(&primary) = baked.bone_by_name.get("slot_mag")
        && let Some(&extra) = baked.bone_by_name.get("slot_mag_extra")
        && let Some(track) = clip.bones.get("slot_mag_extra")
        && track
            .scale
            .iter()
            .rev()
            .find(|k| k.time_s <= sample_t)
            .is_some_and(|k| k.value.x > 0.5)
        && let Some(m) = world.get(extra).copied()
        && let Some(target) = world.get_mut(primary)
    {
        *target = m;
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

    if playback.has_optic && matches!(bone.name.as_str(), "irons_rear" | "irons_front") {
        world[idx] = Mat4::ZERO;
        done[idx] = true;
        return Mat4::ZERO;
    }

    let mut pos_m = Vec3::ZERO;
    let mut anim_rot = Quat::IDENTITY;
    // The marker opts this rig into the Art visibility convention. Hide the
    // temporary pixel even when there is no clip, bone track or scale channel.
    let art_pixel = bone.name == "pixel_round" && baked.bone_by_name.contains_key("s0_art_v3");
    let hidden = Vec3::splat(0.0001);
    let mut anim_scale = if art_pixel { hidden } else { Vec3::ONE };
    let skip_clip_recoil = playback.suppress_clip_recoil
        && matches!(
            playback.clip,
            ActiveWeaponClip::Fire | ActiveWeaponClip::FireAds | ActiveWeaponClip::FireLastRound
        )
        && bone.name == "weapon_body";
    let duration = clip.map_or(1., |c| c.length_s.max(0.01));
    if let Some(track) = clip.and_then(|c| c.bones.get(&bone.name))
        && !skip_clip_recoil
    {
        if art_pixel && !track.scale.is_empty() {
            let value = sample_channel(&track.scale, sample_t);
            if value.is_finite() {
                anim_scale = value.clamp(hidden, Vec3::ONE);
            }
        } else if matches!(playback.clip, ActiveWeaponClip::Use(_)) && !track.scale.is_empty() {
            // Provision and medical clips retain their original range.
            anim_scale = sample_channel(&track.scale, sample_t).clamp(Vec3::ZERO, Vec3::splat(4.));
        }
        let reload = playback.clip.is_reload();
        let sample = |keys: &[AnimKeyframe]| {
            if reload
                && matches!(
                    bone.name.as_str(),
                    "weapon_body" | "hand_left_ik" | "hand_right_ik"
                )
            {
                reload_track(keys, sample_t, duration)
            } else {
                sample_channel(keys, sample_t)
            }
        };
        if !track.position.is_empty() {
            let mut p_u = sample(&track.position);
            // The authored panel trajectory already includes the glove clearance.
            if playback.clip == ActiveWeaponClip::ReloadEmpty
                && bone.name == "hand_left_ik"
                && !(baked.bone_by_name.contains_key("s0_art_v3")
                    && baked.bone_by_name.contains_key("panel")
                    && clip.and_then(|c| c.bones.get("panel")).is_some_and(|p| {
                        !p.position.is_empty() || !p.rotation.is_empty()
                    }))
            {
                // Point-like authored contacts cross the prop center on the
                // return arc (AK-12 over-top charging reach). Leave space for
                // the square glove without pulling forend-resting or left-side
                // bolt-catch hands sideways.
                let phase = sample_t / duration;
                let u = ((phase - 0.55) / 0.11)
                    .min((0.97 - phase) / 0.10)
                    .clamp(0., 1.);
                let side = u * u * (3. - 2. * u);
                let over_receiver = ((p_u.z - 4.0) / 3.0).clamp(0.0, 1.0);
                let cross_push = (2.35 - p_u.x).max(0.0) * side * over_receiver;
                p_u.x += cross_push;
                if cross_push > 0.01 {
                    p_u.y -= p_u.y.max(0.) * 0.45 * side * over_receiver;
                }
            }
            // Bedrock bone animation position: X is mirrored into weapon-local right-handed meters.
            pos_m += Vec3::new(-p_u.x / u_per_m, p_u.y / u_per_m, p_u.z / u_per_m);
        }
        if !track.rotation.is_empty() {
            let r_deg = sample(&track.rotation);
            anim_rot = mirror_x_quat(bedrock_rotation_to_quat([r_deg.x, r_deg.y, r_deg.z]));
        }
    }

    // Subtle per-repeat organic variation on cyclic `reload_loop` (strictly zero at loop boundaries).
    if playback.clip == ActiveWeaponClip::ReloadLoop
        && playback.loop_variation_amp.is_finite()
        && playback.loop_variation_amp > 1e-4
    {
        let u = (sample_t / duration).clamp(0.0, 1.0);
        let env = (u * std::f32::consts::PI).sin().powi(2);
        let amp = playback.loop_variation_amp.clamp(0.0, 0.25) * env;
        let seed = (f32::from(playback.reload_cycle_index) + 1.0) * (0.5 * (1.0 + 5.0_f32.sqrt()));
        let a = (seed * 2.3).sin();
        let b = (seed * 3.7).cos();
        match bone.name.as_str() {
            "weapon_body" => {
                pos_m += Vec3::new(a * 0.005 * amp, b * 0.004 * amp, a * 0.0025 * amp);
                let var_rot = Quat::from_euler(
                    EulerRot::YXZ,
                    (a * 6.5 * amp).to_radians(),
                    (b * 5.0 * amp).to_radians(),
                    (a * 12.0 * amp).to_radians(),
                );
                anim_rot = var_rot * anim_rot;
            }
            "hand_left_ik" | "hand_right_ik" => {
                pos_m += Vec3::new(b * 0.0035 * amp, a * 0.004 * amp, -b * 0.0025 * amp);
            }
            _ => {}
        }
    }

    // Procedural bolt carrier, charging handle & pistol slide blowback (+Z rearward) overlaid on top
    // of clip (also holds bolt/slide locked rearward on empty magazines during Idle/ADS).
    if matches!(
        bone.name.as_str(),
        "bolt_carrier" | "charging_handle" | "slide"
    ) && playback.bolt_kick_m.is_finite()
        && playback.bolt_kick_m > 0.0
    {
        pos_m.z += playback.bolt_kick_m;
    }
    // Live fire-selector lever angle (smooth 0..1 interpolation between semi and auto).
    if bone.name == "fire_selector" {
        let sel_t = playback
            .fire_selector_t
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 1.0))
            .unwrap_or(if playback.fire_mode_auto { 1.0 } else { 0.0 });
        if sel_t > 1e-4 {
            anim_rot *= Quat::from_rotation_x((18.0 * sel_t).to_radians());
        }
    }

    let pivot = bone.pivot_m;
    let local_rot = anim_rot * bone.rest_rot;
    let local_mat = Mat4::from_scale_rotation_translation(anim_scale, local_rot, pivot + pos_m)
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
    fn uneven_keys_do_not_move_a_planted_hand() {
        let keys =
            [(0., -8.), (0.06, 1.), (0.7, 1.), (0.75, -1.)].map(|(time_s, x)| AnimKeyframe {
                time_s,
                value: Vec3::splat(x),
                smooth: true,
            });
        for i in 0..64 {
            let value = sample_channel(&keys, 0.06 + i as f32 * 0.01);
            assert!(value.abs_diff_eq(Vec3::ONE, 0.00001));
        }
    }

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
        let clip = &anims.clips["reload_tactical"];
        let cue = |name: &str| {
            clip.cues
                .iter()
                .find(|(_, id)| id == name)
                .expect("missing animation cue")
                .0
        };
        let on = clip.bones["slot_mag_extra"]
            .scale
            .windows(2)
            .find(|pair| pair[0].value.x > 0.5 && pair[1].value.x <= 0.5)
            .expect("missing replacement visibility interval");
        let (show, hide) = (on[0].time_s, on[1].time_s);
        assert!(cue("mag_out") < show && show < cue("mag_in"));
        assert!(cue("mag_in") < cue("mag_slap") && cue("mag_slap") < hide);
        assert!(hide < clip.length_s);
        let bones_mid = evaluate_weapon_bones(
            &baked,
            &anims,
            WeaponAnimPlayback {
                clip: ActiveWeaponClip::ReloadTactical,
                time_s: show.midpoint(cue("mag_in")),
                ..Default::default()
            },
        );
        assert_ne!(bones_t0[mag_idx], bones_mid[mag_idx]);
        let extra = baked.bone_by_name["slot_mag_extra"];
        assert_eq!(clip.cues[2].1, "mag_in");
        assert_eq!(
            bones_mid[mag_idx], bones_mid[extra],
            "the replacement track must drive the single visible attachment"
        );
        let settled = evaluate_weapon_bones(
            &baked,
            &anims,
            WeaponAnimPlayback {
                clip: ActiveWeaponClip::ReloadTactical,
                time_s: hide.midpoint(clip.length_s),
                ..Default::default()
            },
        );
        assert_eq!(settled[mag_idx], settled[baked.bone_by_name["weapon_body"]]);
    }

    #[test]
    fn fire_selector_t_smoothly_interpolates_angle_and_falls_back_to_fire_mode_auto() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets");
        let geo_raw = std::fs::read_to_string(
            root.join("weapons")
                .join("ak12_2023")
                .join("ak12_2023.geo.json"),
        )
        .expect("read ak12 geo");
        let model = sector0_data::geo::parse_geo_json(&geo_raw).expect("parse ak12 geo");
        let baked = crate::geo_mesh::bake_geo_model(&model, 32.0);
        let anims = WeaponAnimSet::default();
        let sel_idx = baked.bone_by_name["fire_selector"];

        let eval = |fire_mode_auto: bool, fire_selector_t: Option<f32>| {
            evaluate_weapon_bones(
                &baked,
                &anims,
                WeaponAnimPlayback {
                    clip: ActiveWeaponClip::Idle,
                    fire_mode_auto,
                    fire_selector_t,
                    ..Default::default()
                },
            )[sel_idx]
        };

        let semi_fallback = eval(false, None);
        let auto_fallback = eval(true, None);
        let t0 = eval(true, Some(0.0));
        let t_mid = eval(false, Some(0.5));
        let t1 = eval(false, Some(1.0));
        let t_neg = eval(true, Some(-0.5));
        let t_over = eval(false, Some(1.8));
        let t_nan = eval(true, Some(f32::NAN));

        assert!(semi_fallback.abs_diff_eq(t0, 1e-5));
        assert!(auto_fallback.abs_diff_eq(t1, 1e-5));
        assert!(t_neg.abs_diff_eq(t0, 1e-5));
        assert!(t_over.abs_diff_eq(t1, 1e-5));
        assert!(t_nan.abs_diff_eq(auto_fallback, 1e-5));

        let q0 = Quat::from_mat4(&t0);
        let q_mid = Quat::from_mat4(&t_mid);
        let q1 = Quat::from_mat4(&t1);
        assert!(
            (q0.angle_between(q_mid) - 9.0_f32.to_radians()).abs() < 1e-4,
            "t=0.5 must rotate fire_selector by 9 deg, got {} deg",
            q0.angle_between(q_mid).to_degrees()
        );
        assert!(
            (q0.angle_between(q1) - 18.0_f32.to_radians()).abs() < 1e-4,
            "t=1.0 must rotate fire_selector by 18 deg, got {} deg",
            q0.angle_between(q1).to_degrees()
        );
    }

    #[test]
    fn bolt_and_charging_handle_hold_rearward_when_locked_open_in_idle() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets");
        let geo_raw = std::fs::read_to_string(
            root.join("weapons")
                .join("ak12_2023")
                .join("ak12_2023.geo.json"),
        )
        .expect("read ak12 geo");
        let model = sector0_data::geo::parse_geo_json(&geo_raw).expect("parse ak12 geo");
        let baked = crate::geo_mesh::bake_geo_model(&model, 32.0);
        let anims = load_weapon_animation_set(&root, "ak12_2023");

        let closed = evaluate_weapon_bones(
            &baked,
            &anims,
            WeaponAnimPlayback {
                clip: ActiveWeaponClip::Idle,
                time_s: 0.25,
                bolt_kick_m: 0.0,
                ..Default::default()
            },
        );
        let locked = evaluate_weapon_bones(
            &baked,
            &anims,
            WeaponAnimPlayback {
                clip: ActiveWeaponClip::Idle,
                time_s: 0.25,
                bolt_kick_m: 0.068,
                ..Default::default()
            },
        );
        for bone in ["bolt_carrier", "charging_handle"] {
            let idx = baked.bone_by_name[bone];
            let delta = locked[idx].w_axis.truncate() - closed[idx].w_axis.truncate();
            assert!(
                (delta.length() - 0.068).abs() < 1e-4 && delta.z > 0.06,
                "{bone} must hold rearward +Z when locked open during Idle: delta={delta:?}"
            );
        }
    }
}

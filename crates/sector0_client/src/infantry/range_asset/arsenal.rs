//! Studio bind-space meshes and live action layers shared by the two cameras.
//! Runtime movement is driven by the game clock. A shot only animates the
//! mechanism, since the renderer already applies recoil to the whole assembly.
use super::*;
mod belt;
use crate::infantry::state::{COUNT_GESTURE_S, HandReturn, ReturnPose};
use sector0_protocol::messages::*;

mod handling;
#[cfg(test)]
mod handling_tests;

type Frame = [RangeJoint; RANGE_NODE_COUNT];

#[cfg(test)]
#[test]
fn articulated_feed_follows_hand_and_cycles_in_both_reload_tracks() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    for id in ["s0_pkm", "s0_m249", "s0_m240b"] {
        let item = load(&root, id).unwrap();
        assert!(item.baked.bones.len() <= MAX_WEAPON_BONES);
        let first = item.baked.bone_by_name["belt_00"];
        assert!(
            item.baked
                .vertices
                .iter()
                .any(|v| v.bone_idx as usize == first)
        );
        let sample = |clip, phase, shot_age| {
            item.motion
                .live(
                    RangeEvalInput {
                        clip,
                        phase,
                        ..Default::default()
                    },
                    None,
                    Live {
                        shot_age,
                        ..Default::default()
                    },
                )
                .bone_mats
        };
        let rest = sample(RangeClip::Idle, 0., None);
        let empty = item.motion.live(
            RangeEvalInput::default(),
            None,
            Live {
                belt_remaining: Some(0),
                ..Default::default()
            },
        );
        assert!(
            empty
                .bone_mats
                .iter()
                .skip(first)
                .take(belt::LINKS)
                .all(|m| *m == Mat4::ZERO)
        );
        let kick = sample(RangeClip::Idle, 0., Some(0.04));
        assert!(
            !kick[first + 6].abs_diff_eq(rest[first + 6], 0.0001),
            "{id} no feed"
        );
        for (clip, k) in [
            (RangeClip::ReloadTactical, 1.),
            (RangeClip::ReloadEmpty, 0.831),
        ] {
            let lifted = sample(clip, 0.706 * k, None);
            assert!(
                lifted[first].w_axis.y > rest[first].w_axis.y + 0.01,
                "{id} {clip:?}"
            );
            assert!(!lifted[first].abs_diff_eq(lifted[first + 6], 0.001));
            for i in 0..=100 {
                let pose = sample(clip, i as f32 / 100., None);
                assert!(pose.iter().all(|m| m.is_finite()));
            }
            assert!(sample(clip, 1., None)[first].abs_diff_eq(rest[first], 0.001));
        }
    }
}

#[cfg(test)]
#[test]
fn all_non_scoped_weapons_mount_optics_grips_and_tacticals_flush() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let non_scoped = [
        "ak12_2023",
        "deagle_50",
        "glock17",
        "m4a1_block2",
        "s0_cinder",
        "s0_dune",
        "s0_ember",
        "s0_m240b",
        "s0_m249",
        "s0_nocturne",
        "s0_ochre",
        "s0_pkm",
        "s0_rift",
        "s0_rpk74",
        "s0_slate",
        "s0_storm",
        "s0_taiga",
    ];
    for id in non_scoped {
        let item = load(&root, id).expect(id);
        let optic_idx = item.baked.bone_by_name["slot_optic"];
        let optic_bone = &item.baked.bones[optic_idx];
        let ub_idx = item.baked.bone_by_name["slot_underbarrel"];
        let ub_bone = &item.baked.bones[ub_idx];
        let tac_idx = item.baked.bone_by_name["slot_tactical_side"];
        let tac_bone = &item.baked.bones[tac_idx];
        let iron = item.motion.iron_sight_body;
        // Optic rail must never sink deep into the receiver (> 5.5 cm below iron line).
        let below_iron = iron.y - optic_bone.pivot_m.y;
        assert!(
            below_iron > -0.006 && below_iron < 0.056,
            "{id}: optic rail y={} is buried or floating vs iron y={}",
            optic_bone.pivot_m.y,
            iron.y
        );
        if id == "glock17" {
            assert_eq!(optic_bone.parent, Some(8), "glock17 optic must ride slide bone 8");
        }
        if matches!(id, "s0_pkm" | "s0_m249" | "s0_m240b") {
            assert_eq!(optic_bone.parent, Some(3), "{id} optic must ride feed lid bone 3");
        }
        if !matches!(id, "glock17" | "deagle_50" | "s0_rift") {
            assert!(
                (ub_bone.pivot_m.z - item.motion.rest_wrist_l_body.z).abs() < 0.06,
                "{id}: grip z={} drifted off support hand z={}",
                ub_bone.pivot_m.z,
                item.motion.rest_wrist_l_body.z
            );
            assert!(
                tac_bone.pivot_m.x >= 0.018 && tac_bone.pivot_m.x <= 0.056,
                "{id}: tac_side x={} outside handguard bounds",
                tac_bone.pivot_m.x
            );
        }
    }
}
const ROOT: usize = RANGE_BONE_COUNT;
const CAMERA: usize = ROOT + 7;
const PARTS: [&str; 11] = [
    "body",
    "legL",
    "legR",
    "lid",
    "belt",
    "inset",
    "pump",
    "camera",
    "slider",
    "pixel_round",
    "inset_colour",
];
const MAIN: [&str; 10] = [
    "empty", "reload", "inspect", "draw", "focus", "stow", "idle", "walk", "sprint", "fire",
];

#[derive(Debug, Clone, Default, Copy)]
pub(crate) struct Live {
    pub ready: f32,
    pub check: Option<f32>,
    pub melee: Option<f32>,
    pub reload: u8,
    pub support: u8,
    pub progress: f32,
    pub last: bool,
    pub belt_remaining: Option<u8>,
    pub shot_age: Option<f32>,
    pub hide_irons: bool,
    pub left_hand: bool,
    /// Active shoulder-to-shoulder handoff clip `(progress_01, to_left)`.
    pub swap: Option<(f32, bool)>,
}

#[derive(Deserialize)]
struct Descriptor {
    id: String,
    scale: f32,
    vertices: usize,
    #[serde(default)]
    belt_links: usize,
    clips: Vec<Track>,
    scoped: bool,
    pivots: [[f32; 3]; RANGE_PART_COUNT],
    muzzle: [f32; 3],
    port: [f32; 3],
    iron: [f32; 3],
}
#[derive(Deserialize)]
struct Track {
    name: String,
    frames: usize,
    duration: f32,
    surface: Option<f32>,
    feed: Option<[f32; 3]>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Library {
    extra: HashMap<String, RangeMotionClip>,
    belt: Option<Arc<belt::Belt>>,
    leading: Vec3,
    feed: [Option<[f32; 3]>; 2],
    iron_rear: Option<(usize, usize)>,
    iron_front: Option<usize>,
    pub(super) surface: f32,
    pub(super) scoped: bool,
}

fn mesh_bytes(bytes: &[u8], count: usize, links: usize) -> Option<(Vec<GeoVertex>, Vec<u32>)> {
    if !(1..=200_000).contains(&count) {
        return None;
    }
    let (geo, faces) = bytes.split_at_checked(count * 36)?;
    if faces.is_empty() || faces.len() % 12 != 0 {
        return None;
    }
    let mut vertices = Vec::with_capacity(count);
    for chunk in geo.chunks_exact(36) {
        let mut words = chunk.chunks_exact(4);
        let mut next = || {
            let f = f32::from_le_bytes(words.next()?.try_into().ok()?);
            f.is_finite().then_some(f)
        };
        let pos = [next()?, next()?, next()?];
        let normal = [next()?, next()?, next()?];
        let uv = [next()?, next()?];
        let part = next()?;
        if !(0.0..(RANGE_PART_COUNT + links) as f32).contains(&part) || part.fract() != 0.0 {
            return None;
        }
        vertices.push(GeoVertex {
            pos,
            normal,
            uv,
            bone_idx: part as u32,
            deco_bit: -1,
            heat: 0.52,
            _pad: 0.,
        });
    }
    let indices = faces
        .chunks_exact(4)
        .map(|w| {
            let i = u32::from_le_bytes(w.try_into().ok()?);
            ((i as usize) < count).then_some(i)
        })
        .collect::<Option<Vec<_>>>()?;
    Some((vertices, indices))
}

pub(super) fn load(root: &Path, id: &str) -> Option<LoadedRangeWeapon> {
    let dir = root.join("weapons").join(id).join("arsenal20");
    let desc: Descriptor =
        serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).ok()?).ok()?;
    if desc.id != id || !(0.001..0.1).contains(&desc.scale) {
        return None;
    }
    let (mut vertices, mut indices) = mesh_bytes(
        &std::fs::read(dir.join("mesh.bin")).ok()?,
        desc.vertices,
        desc.belt_links.min(belt::LINKS),
    )?;
    let texture = image::open(dir.join("atlas.png")).ok()?.into_rgba8();
    let mut lib = Library {
        scoped: desc.scoped,
        ..Default::default()
    };
    let mut clips = Vec::new();
    let bytes = std::fs::read(dir.join("motion.bin")).ok()?;
    let mut chunks = bytes.chunks_exact(RANGE_NODE_COUNT * 32);
    if !chunks.remainder().is_empty() {
        return None;
    }
    for c in desc.clips {
        if !(2..=3600).contains(&c.frames) || !(0.01..=60.).contains(&c.duration) {
            return None;
        }
        let mut frames = Vec::with_capacity(c.frames);
        for _ in 0..c.frames {
            let mut raw = [0.; RANGE_NODE_COUNT * 8];
            for (dst, word) in raw.iter_mut().zip(chunks.next()?.chunks_exact(4)) {
                *dst = f32::from_le_bytes(word.try_into().ok()?);
            }
            frames.push(parse_frame(&raw)?);
        }
        let mut clip = RangeMotionClip {
            id: c.name.clone(),
            duration_s: c.duration,
            frames,
        };
        if let Some(main) = MAIN.get(clips.len()) {
            if *main != c.name {
                return None;
            }
            clip.id = RangeClip::ALL.get(clips.len())?.id().to_owned();
            if let Some(info) = lib.feed.get_mut(clips.len()) {
                *info = c.feed;
            }
            clips.push(clip);
        } else {
            if c.name == "deploy" {
                lib.surface = c.surface?;
            }
            lib.extra.insert(c.name, clip);
        }
    }
    if chunks.next().is_some() || !lib.extra.contains_key("check") {
        return None;
    }
    let clips: [RangeMotionClip; 10] = clips.try_into().ok()?;
    if desc.belt_links != 0 {
        if desc.belt_links != belt::LINKS || desc.scoped {
            return None;
        }
        lib.belt = Some(Arc::new(belt::Belt::read(&dir, &clips)?));
        let mut count = 0_u32;
        for v in vertices
            .iter()
            .filter(|v| v.bone_idx as usize == RANGE_PART_COUNT)
        {
            lib.leading += Vec3::from_array(v.pos);
            count += 1;
        }
        if count == 0 {
            return None;
        }
        lib.leading /= count as f32;
    }
    let rest = clips.get(RangeClip::Idle as usize)?.frames.first()?;
    let inv = rest.get(ROOT)?.rigid_mat4().inverse();
    let wrist = |idx| Some(inv.transform_point3(rest.get(idx as usize)?.p));
    let right = wrist(bone::WRIST_R)?;
    let left = wrist(bone::WRIST_L)?;
    let iron = Vec3::from_array(desc.iron);
    let muzzle = Vec3::from_array(desc.muzzle);
    let port = Vec3::from_array(desc.port);
    let is_pistol = matches!(id, "glock17" | "deagle_50");
    let has_lid_rail = matches!(id, "s0_pkm" | "s0_m249" | "s0_m240b");
    let is_pump = id == "s0_rift";

    // Measure actual surface-flush mount coordinates directly from baked `mesh.bin`
    // triangles (not sparse vertices, which miss long flat Picatinny top rails).
    let tri_max_top_y = |bone_id: u32, z_target: f32, z_tol: f32, x_tol: f32, y_cap: f32| -> f32 {
        let mut best = f32::NEG_INFINITY;
        for tri in indices.chunks_exact(3) {
            let (Some(a), Some(b), Some(c)) = (
                vertices.get(tri[0] as usize),
                vertices.get(tri[1] as usize),
                vertices.get(tri[2] as usize),
            ) else {
                continue;
            };
            if a.bone_idx != bone_id || b.bone_idx != bone_id || c.bone_idx != bone_id {
                continue;
            }
            if a.normal[1] + b.normal[1] + c.normal[1] <= 1.5 {
                continue;
            }
            let min_z = a.pos[2].min(b.pos[2]).min(c.pos[2]);
            let max_z = a.pos[2].max(b.pos[2]).max(c.pos[2]);
            if min_z > z_target + z_tol || max_z < z_target - z_tol {
                continue;
            }
            let min_x = a.pos[0].min(b.pos[0]).min(c.pos[0]);
            let max_x = a.pos[0].max(b.pos[0]).max(c.pos[0]);
            if min_x > x_tol || max_x < -x_tol {
                continue;
            }
            let y = (a.pos[1] + b.pos[1] + c.pos[1]) / 3.0;
            if y <= y_cap && y > best {
                best = y;
            }
        }
        best
    };
    let tri_min_y = |bone_id: u32, z_target: f32, z_tol: f32, x_tol: f32, y_lo: f32, y_hi: f32| -> f32 {
        let mut best = f32::INFINITY;
        for tri in indices.chunks_exact(3) {
            let (Some(a), Some(b), Some(c)) = (
                vertices.get(tri[0] as usize),
                vertices.get(tri[1] as usize),
                vertices.get(tri[2] as usize),
            ) else {
                continue;
            };
            if a.bone_idx != bone_id || b.bone_idx != bone_id || c.bone_idx != bone_id {
                continue;
            }
            let min_z = a.pos[2].min(b.pos[2]).min(c.pos[2]);
            let max_z = a.pos[2].max(b.pos[2]).max(c.pos[2]);
            if min_z > z_target + z_tol || max_z < z_target - z_tol {
                continue;
            }
            let min_x = a.pos[0].min(b.pos[0]).min(c.pos[0]);
            let max_x = a.pos[0].max(b.pos[0]).max(c.pos[0]);
            if min_x > x_tol || max_x < -x_tol {
                continue;
            }
            let y = a.pos[1].min(b.pos[1]).min(c.pos[1]);
            if y >= y_lo && y <= y_hi && y < best {
                best = y;
            }
        }
        best
    };
    let tri_max_x = |bone_id: u32, z_target: f32, z_tol: f32, y_mid: f32, y_tol: f32| -> f32 {
        let mut best = f32::NEG_INFINITY;
        for tri in indices.chunks_exact(3) {
            let (Some(a), Some(b), Some(c)) = (
                vertices.get(tri[0] as usize),
                vertices.get(tri[1] as usize),
                vertices.get(tri[2] as usize),
            ) else {
                continue;
            };
            if a.bone_idx != bone_id || b.bone_idx != bone_id || c.bone_idx != bone_id {
                continue;
            }
            let min_z = a.pos[2].min(b.pos[2]).min(c.pos[2]);
            let max_z = a.pos[2].max(b.pos[2]).max(c.pos[2]);
            if min_z > z_target + z_tol || max_z < z_target - z_tol {
                continue;
            }
            let mid_y = (a.pos[1] + b.pos[1] + c.pos[1]) / 3.0;
            if (mid_y - y_mid).abs() > y_tol {
                continue;
            }
            let x = a.pos[0].max(b.pos[0]).max(c.pos[0]);
            if x > best {
                best = x;
            }
        }
        best
    };

    let rail_z = if id == "glock17" {
        -0.045
    } else if id == "deagle_50" {
        -0.115
    } else if id == "s0_pkm" {
        -0.145
    } else {
        port.z.clamp(-0.20, -0.095)
    };
    // Glock 17 mounts its micro-reflex on the reciprocating slide (`slider`, bone 8);
    // belt-fed LMGs mount optics on the hinged feed-tray lid (`lid`, bone 3).
    let optic_bone: u32 = if has_lid_rail {
        3
    } else if id == "glock17" {
        8
    } else {
        0
    };
    let rail_y_cap = if is_pistol {
        iron.y + 0.005
    } else {
        iron.y - 0.003
    };
    let rail_y = tri_max_top_y(optic_bone, rail_z, 0.015, 0.018, rail_y_cap);
    let rail = Vec3::new(
        0.,
        if rail_y.is_finite() {
            rail_y
        } else {
            iron.y - 0.041
        },
        rail_z,
    );

    let fore_z = if is_pistol {
        (muzzle.z * 0.56).clamp(muzzle.z + 0.04, -0.08)
    } else if is_pump {
        let (sum, n) = vertices
            .iter()
            .filter(|v| v.bone_idx == 6)
            .map(|v| v.pos[2])
            .fold((0.0_f32, 0u32), |(sum, n), z| (sum + z, n + 1));
        if n > 0 {
            sum / n as f32
        } else {
            (muzzle.z * 0.62).min(port.z - 0.035)
        }
    } else {
        // Anchor grips at the authored Studio support-hand Z on the handguard rather than bare barrel.
        let z_hi = (port.z - 0.06).min(-0.24);
        let z_lo = (muzzle.z + 0.14).min(z_hi);
        left.z.clamp(z_lo, z_hi)
    };
    let fore = Vec3::new(0., muzzle.y, fore_z);
    let ub_bone: u32 = if is_pump { 6 } else { 0 };
    let ub_y_lo = muzzle.y - if is_pistol { 0.045 } else { 0.090 };
    let ub_y = tri_min_y(ub_bone, fore_z, 0.018, 0.022, ub_y_lo, muzzle.y + 0.015);
    let underbarrel = Vec3::new(
        0.,
        if ub_y.is_finite() {
            ub_y
        } else {
            fore.y - 0.045
        },
        fore_z,
    );
    let tac_side = if is_pistol {
        underbarrel
    } else {
        let tac_z_fwd = (fore_z - 0.065).max(muzzle.z + 0.11);
        let tac_x_fwd = tri_max_x(0, tac_z_fwd, 0.015, muzzle.y, 0.045);
        let (tac_z, tac_x) = if tac_x_fwd.is_finite() && tac_x_fwd >= 0.019 {
            (tac_z_fwd, tac_x_fwd)
        } else {
            (fore_z, tri_max_x(0, fore_z, 0.018, muzzle.y, 0.048))
        };
        let x = if tac_x.is_finite() {
            tac_x.clamp(0.018, 0.056)
        } else {
            0.035
        };
        Vec3::new(x, (muzzle.y + underbarrel.y) * 0.5, tac_z)
    };

    let mut bones = Vec::new();
    let mut bone_by_name = HashMap::new();
    let mut add_parented = |name: &str, pivot_m: Vec3, parent: Option<usize>| {
        bone_by_name.insert(name.to_owned(), bones.len());
        bones.push(BakedBone {
            name: name.to_owned(),
            parent,
            pivot_m,
            rest_rot: Quat::IDENTITY,
        });
    };
    for (i, (name, p)) in PARTS.into_iter().zip(desc.pivots).enumerate() {
        let parent = (i > 0).then_some(0);
        add_parented(name, Vec3::from_array(p), parent);
    }
    for i in 0..desc.belt_links {
        add_parented(&format!("belt_{i:02}"), Vec3::ZERO, Some(0));
    }
    let optic_parent = if has_lid_rail {
        Some(3)
    } else if id == "glock17" {
        Some(8)
    } else {
        Some(0)
    };
    let ub_parent = if is_pump { Some(6) } else { Some(0) };
    for (name, pos, parent) in [
        ("receiver", port, Some(0)),
        ("top_cover", rail, optic_parent),
        ("handguard", fore, Some(0)),
        ("pistol_grip", right, Some(0)),
        ("muzzle_point", muzzle, Some(0)),
        // The muzzle slot shares the same transform as muzzle_point.
        ("eject_port", port, Some(0)),
        ("slot_optic", rail, optic_parent),
        ("sight_iron_aim", iron, Some(0)),
        ("slot_underbarrel", underbarrel, ub_parent),
        ("slot_tactical_side", tac_side, Some(0)),
        (
            "slot_mag",
            Vec3::from_array(*desc.pivots.get(part::INSET)?),
            Some(0),
        ),
        ("hand_right_ik", right, Some(0)),
        ("hand_left_ik", left, Some(0)),
    ] {
        add_parented(name, pos, parent);
    }
    if desc.scoped {
        add_parented("integral_scope", iron, Some(0));
    }
    // Do not spend GPU matrices on markers or aliases.
    for name in ["arsenal20", "s0_art_v3", "weapon_body"] {
        bone_by_name.insert(name.to_owned(), 0);
    }
    bone_by_name.insert("slot_muzzle".into(), *bone_by_name.get("muzzle_point")?);
    if bones.len() > MAX_WEAPON_BONES {
        return None;
    }
    // Split raised rear/front flip-up iron sights onto unused marker slots (`sight_iron_aim` and
    // unused part 7 `camera`) so mounting any slot-0 optic cleanly hides them in 1P and 3P
    // without adding GPU bones past `MAX_WEAPON_BONES`.
    if !desc.scoped
        && let Some(&rear_bone_idx) = bone_by_name.get("sight_iron_aim")
    {
        let front_bone_idx: usize = 7;
        let mut has_rear = false;
        let mut has_front = false;
        for tri in indices.chunks_exact_mut(3) {
            let (a, b, c) = (
                vertices[tri[0] as usize],
                vertices[tri[1] as usize],
                vertices[tri[2] as usize],
            );
            let bn = a.bone_idx;
            if b.bone_idx != bn || c.bone_idx != bn || (bn != optic_bone && bn != 0) {
                continue;
            }
            let max_y = a.pos[1].max(b.pos[1]).max(c.pos[1]);
            let min_y = a.pos[1].min(b.pos[1]).min(c.pos[1]);
            if max_y <= rail.y + 0.004 || min_y < rail.y - 0.006 {
                continue;
            }
            let mid_z = (a.pos[2] + b.pos[2] + c.pos[2]) / 3.0;
            let max_abs_x = a.pos[0].abs().max(b.pos[0].abs()).max(c.pos[0].abs());
            let target = if bn == optic_bone && (mid_z - iron.z).abs() <= 0.032 && max_abs_x <= 0.024
            {
                has_rear = true;
                Some(rear_bone_idx as u32)
            } else if !is_pistol
                && bn == 0
                && mid_z < rail_z - 0.14
                && max_abs_x <= 0.021
                && max_y > rail.y + 0.012
            {
                has_front = true;
                Some(front_bone_idx as u32)
            } else {
                None
            };
            if let Some(target_bone) = target {
                for idx in tri.iter_mut() {
                    let mut v = vertices[*idx as usize];
                    v.bone_idx = target_bone;
                    *idx = vertices.len() as u32;
                    vertices.push(v);
                }
            }
        }
        if has_rear {
            lib.iron_rear = Some((rear_bone_idx, optic_bone as usize));
        }
        if has_front {
            lib.iron_front = Some(front_bone_idx);
        }
    }
    let baked = BakedGeoMesh {
        vertices,
        indices,
        bones,
        bone_by_name,
        units_per_meter: 1.0,
    };
    let motion = Arc::new(RangeMotionSet {
        arsenal: Some(lib),
        weapon_id: id.to_owned(),
        tag_scale: desc.scale,
        clips,
        rest_local_inv: [Mat4::IDENTITY; RANGE_PART_COUNT],
        rest_wrist_r_body: right,
        rest_wrist_l_body: left,
        visual_tip: muzzle,
        port_position: port,
        iron_sight_body: iron,
        optic_mount_body: rail,
    });
    Some(LoadedRangeWeapon {
        baked,
        texture,
        motion,
    })
}

fn sample(clip: &RangeMotionClip, t: f32) -> Frame {
    let mut out = Frame::default();
    sample_clip_into(clip, t, &mut out);
    out
}
/// In the studio the palm is narrower. Hold a detached magazine against
/// the inside face of the voxel hand instead of burying it in the wrist.
/// Use actual magazine travel so fixed tubes and belt boxes are untouched.
fn check_frame(clip: &RangeMotionClip, t: f32) -> Frame {
    let mut frame = sample(clip, t / COUNT_GESTURE_S);
    let travel = frame[ROOT + 5].p.length();
    let w = ease((travel - 0.045) / 0.137);
    frame[bone::WRIST_L].p += Vec3::new(-0.070, -0.037, 0.012) * w;
    frame[bone::ELBOW_L].p += Vec3::new(-0.033, -0.012, -0.009) * w;
    frame
}

fn mix(dst: &mut Frame, src: Frame, w: f32) {
    let w = w.clamp(0., 1.);
    for (a, b) in dst.iter_mut().zip(src) {
        if a.scale < 0.5 || b.scale < 0.5 {
            if w >= 0.5 {
                *a = b;
            }
        } else {
            a.p = a.p.lerp(b.p, w);
            a.q = a.q.slerp(b.q, w);
            a.scale += (b.scale - a.scale) * w;
        }
    }
}

impl Library {
    pub(super) fn swap_duration_s(&self) -> Option<f32> {
        self.extra.get("swap").map(|c| c.duration_s)
    }

    fn feed_time(&self, clip: RangeClip, stage: u8, t: f32) -> f32 {
        let Some(Some([begin, period, end])) = self.feed.get(clip as usize).copied() else {
            return t;
        };
        match stage {
            RELOAD_PHASE_CYCLIC_START => begin * t,
            RELOAD_PHASE_CYCLIC_EMPTY_START => (begin + period) * t,
            RELOAD_PHASE_CYCLIC_LOOP => begin + period * t,
            RELOAD_PHASE_CYCLIC_END | RELOAD_PHASE_CYCLIC_CANCEL => end + (1. - end) * t,
            _ => t,
        }
    }

    fn action(&self, set: &RangeMotionSet, clip: RangeClip, stage: u8, t: f32) -> Frame {
        let track = set.clip(clip);
        let phase = self.feed_time(clip, stage, t);
        let mut frame = sample(track, phase);
        // A loop ends at the pouch. Only the original last repetition returns
        // directly to the fore-end. Keep both junctions at the same wrist pose
        // even if the player changes the number of rounds or cancels early.
        if let Some(Some([begin, period, _])) = self.feed.get(clip as usize).copied() {
            let w = match stage {
                RELOAD_PHASE_CYCLIC_EMPTY_START | RELOAD_PHASE_CYCLIC_LOOP => {
                    ease(((phase - begin) / period - 0.77) / 0.23)
                }
                RELOAD_PHASE_CYCLIC_END | RELOAD_PHASE_CYCLIC_CANCEL => 1. - ease(t / 0.55),
                _ => 0.,
            };
            if w > 0. {
                mix(&mut frame, sample(track, begin), w);
            }
        }
        frame
    }

    pub(super) fn evaluate(
        &self,
        set: &RangeMotionSet,
        input: RangeEvalInput,
        exit: Option<HandReturn>,
        live: Live,
    ) -> RangeEvalPose {
        let clip = input.clip;
        let phase = self.feed_time(clip, live.reload, input.phase).clamp(0., 1.);
        let (joints, ads, moving) = self.live_pose(set, input, exit, live);
        let mut bone_mats = [Mat4::IDENTITY; MAX_WEAPON_BONES];
        for (i, (mat, j)) in bone_mats
            .iter_mut()
            .zip(joints.iter().skip(ROOT))
            .enumerate()
        {
            if i == 0 || i == 7 {
                continue;
            }
            *mat = if j.scale < 0.5 {
                Mat4::ZERO
            } else {
                j.rigid_mat4()
            };
        }
        if let Some(belt) = &self.belt {
            belt.apply(&mut bone_mats, input, phase, live, exit);
        }
        if let Some((rear_idx, parent_idx)) = self.iron_rear {
            bone_mats[rear_idx] = if live.hide_irons {
                Mat4::ZERO
            } else {
                bone_mats[parent_idx]
            };
        }
        if let Some(front_idx) = self.iron_front {
            bone_mats[front_idx] = if live.hide_irons {
                Mat4::ZERO
            } else {
                Mat4::IDENTITY
            };
        }
        let feed_grip = self.belt.as_ref().and_then(|_| {
            let empty = clip == RangeClip::ReloadEmpty;
            if !empty && clip != RangeClip::ReloadTactical {
                return None;
            }
            let t = if empty { phase / 0.831 } else { phase };
            let take = if empty {
                0.
            } else {
                ease((t - 0.155) / 0.052) * ease((0.342 - t) / 0.05)
            };
            let fit = ease((t - 0.600) / 0.052) * ease((0.828 - t) / 0.054);
            let weight = (take + fit) * (1. - exit.map_or(0., |e| e.weight()));
            let lead = bone_mats.get(RANGE_PART_COUNT)?;
            if weight <= 0. || *lead == Mat4::ZERO {
                return None;
            }
            Some((
                lead.transform_point3(self.leading),
                set.weapon_id != "s0_pkm",
                weight,
            ))
        });
        RangeEvalPose {
            studio: true,
            feed_grip,
            joints,
            bone_mats,
            clip,
            phase,
            ads,
            motion: moving,
            pitch_correction: 0.,
        }
    }
    fn mechanism(
        &self,
        set: &RangeMotionSet,
        joints: &mut Frame,
        input: RangeEvalInput,
        live: Live,
        resting: bool,
    ) {
        let basic = set.clip(RangeClip::Fire);
        let manual = self.extra.get("cycle");
        let last = live.last.then(|| self.extra.get("last")).flatten();
        let age = live.shot_age.unwrap_or(if input.fire_pulse < 1. {
            input.fire_pulse * 0.15
        } else {
            5.
        });
        // On manual bolt-action rifles (AWM, SV-98, M24), wait ~0.26 s after trigger pull so
        // the full shot recoil kick & follow-through play out cleanly before the right hand
        // detaches to cycle the bolt (fixes SV-98 hipfire recoil feeling swallowed immediately).
        let bolt_delay_s = if manual.is_some() && set.weapon_id != "s0_rift" {
            0.26
        } else {
            0.0
        };
        let eff_age = age - bolt_delay_s;
        if manual.is_some() && eff_age < 0.0 {
            return;
        }
        if last.is_none()
            && eff_age >= manual.map_or(0.15, |c| (c.duration_s - 0.23 - bolt_delay_s).max(0.25))
        {
            return;
        }
        let source = manual.or(last).unwrap_or(basic);
        let cycle_span = (source.duration_s - 0.30 - bolt_delay_s).max(0.30);
        let t = if manual.is_some() {
            let norm = (eff_age / cycle_span).clamp(0.0, 1.0);
            0.07 + norm * (source.duration_s - 0.30)
        } else {
            0.38 + age.min(0.16)
        };
        let frame = sample(source, (t / source.duration_s).clamp(0.0, 1.0));
        for idx in [ROOT + 4, ROOT + 6, ROOT + 8] {
            if let (Some(a), Some(b)) = (joints.get_mut(idx), frame.get(idx)) {
                *a = *b;
            }
        }
        if manual.is_none() {
            return;
        }
        // Transfer the wrist in weapon space, preserving sight and planted bipod contacts.
        let (Some(live_root), Some(ref_root)) = (joints.get(ROOT), frame.get(ROOT)) else {
            return;
        };
        // A pump strokes the fore-end without moving the shooter's eye
        // off the iron sights. Keep both camera and stock in the live pose.
        if set.weapon_id == "s0_rift" {
            if let Some(pump) = joints.get(ROOT + 6) {
                let mut rest_fore = set.rest_wrist_l_body;
                if live.left_hand {
                    rest_fore.x = -rest_fore.x;
                }
                let grip = pump.rigid_mat4().transform_point3(rest_fore);
                let wrist = live_root.rigid_mat4().transform_point3(grip);
                handling::fit_arm(joints, !live.left_hand, wrist);
            }
            return;
        }
        let start = bone::SHOULDER_R;
        let cycle = (eff_age / cycle_span).clamp(0., 1.);
        let w = ease(cycle / 0.145) * ease((1. - cycle) / 0.14);
        let transform = live_root.rigid_mat4() * ref_root.rigid_mat4().inverse();
        for index in [start + 1, start + 2] {
            if let (Some(a), Some(b)) = (joints.get_mut(index), frame.get(index)) {
                let k = if index == start + 1 { 0.90 } else { 1. };
                a.p = a.p.lerp(transform.transform_point3(b.p), w * k);
            }
        }
        if let Some(eye) = joints.get_mut(CAMERA) {
            // Gate bolt-cycle head/eye tilt strictly by ADS so hipfire recoil never gets tilted away.
            let ads_w = w * input.ads;
            let sign_x = if live.left_hand { -1.0 } else { 1.0 };
            eye.p += Vec3::new(-0.094 * sign_x, 0.038, 0.078) * ads_w;
            eye.q = eye.q.slerp(
                Quat::from_rotation_y(-0.14 * sign_x)
                    * Quat::from_rotation_x(if resting { -0.24 } else { -0.18 }),
                ads_w,
            );
        }
    }
}

//! Offline fixtures use the live client pose solvers. No world, input system or GPU.
use super::{peer::Pose, pose};
use crate::{
    geo_mesh::bake_geo_model,
    infantry::{
        anim::load_weapon_animation_set,
        catalog::ClientWeaponCatalog,
        range_asset::{RangeClip, is_range10_weapon, load_range10_weapon},
        state::{
            ActiveParkourAction, InfantryControlState, compute_viewmodel_pose, project_palm_with_z,
        },
        traversal::{Carry, smooth},
    },
    render::viewmodel_pass::{preview_carry, preview_unarmed},
    vehicle::catalog::default_assets_root,
};
use glam::{Mat4, Quat, Vec3};
use sector0_protocol::{messages::*, parkour::Move};
use serde_json::json;

fn fixture(action: u8, t: f32) -> (Vec3, Vec3, Vec3, f32) {
    let (kind, height, y, d) = match action {
        BODY_ACTION_MANTLE_1B => (
            1,
            1.,
            0.24 * smooth((t - 0.18) / 0.28) + 0.76 * smooth((t - 0.41) / 0.42),
            0.12 * smooth(t / 0.4) + 0.86 * smooth((t - 0.39) / 0.61),
        ),
        BODY_ACTION_VAULT_1B => (
            2,
            1.,
            0.89 * smooth((t - 0.15) / 0.31) * smooth((0.91 - t) / 0.27),
            0.08 * smooth(t / 0.24) + 2.17 * smooth((t - 0.19) / 0.81),
        ),
        BODY_ACTION_CLIMB_2B => (
            3,
            2.,
            0.37 * smooth((t - 0.08) / 0.21) + 1.63 * smooth((t - 0.31) / 0.47),
            0.11 * smooth(t / 0.56) + 0.90 * smooth((t - 0.56) / 0.44),
        ),
        _ => (0, 0., 0., 0.),
    };
    let feet = Vec3::new(0., y, -d);
    let edge = Vec3::new(0., height, -0.57);
    let (pitch, drop) = if kind != 0 {
        sector0_medical::body_pose::locomotion::ledge_view(kind, t, height - y)
    } else {
        (0., 0.)
    };
    (
        feet,
        edge,
        feet + Vec3::Y * (1.62 - drop),
        -pitch.to_radians(),
    )
}

#[test]
fn arsenal_both_views_sample_active_parts() {
    let dir = default_assets_root();
    let cat = ClientWeaponCatalog::load_from_assets(&dir);
    let mut audit = Vec::new();
    let out = std::env::var_os("SECTOR0_ARMS_PREVIEW");
    for id in cat.imported_motion.keys() {
        let item = load_range10_weapon(&dir, id).unwrap();
        let m = &item.motion;
        let clips = load_weapon_animation_set(&dir, id);
        for action in [
            "idle", "focus", "shot", "check", "empty", "inspect", "support", "rest", "sprint",
        ] {
            let support = matches!(action, "support" | "rest");
            if support && m.support_height().is_none() {
                continue;
            }
            let age = if action == "shot" {
                sector0_protocol::arsenal::cycle_s(id).map_or(0.032, |s| s * 0.47)
            } else {
                5.
            };
            let t = match action {
                "support" => 0.42,
                "rest" => 1.,
                "empty" if item.baked.bone_by_name.contains_key("belt_00") => 0.706 * 0.831,
                "empty" => 0.465,
                _ => 0.5,
            };
            let check = (action == "check").then_some(crate::infantry::state::COUNT_GESTURE_S * t);
            let ads = f32::from(action == "focus");
            let moving = f32::from(action == "sprint");
            let mut ctrl = InfantryControlState {
                mag_check_elapsed_s: check,
                inspect_elapsed_s: (action == "inspect")
                    .then_some(m.clip(RangeClip::Inspect).duration_s * t),
                ads_progress_01: ads,
                draw_elapsed_s: 5.,
                fire_anim_s: age,
                fire_ready: f32::from(action == "shot"),
                walk_bob_phase: 0.72,
                walk_bob_strength: moving,
                carry_sprint: moving,
                ..Default::default()
            };
            let kind = match action {
                "empty" => BODY_ACTION_RELOAD_DRY,
                "support" => BODY_ACTION_BIPOD_DEPLOY,
                "rest" => BODY_ACTION_BIPOD_REST,
                "inspect" => BODY_ACTION_INSPECT,
                _ => 0,
            };
            if support {
                ctrl.bipod.action = kind;
                ctrl.bipod.progress = t;
            }
            ctrl.viewmodel_pose = compute_viewmodel_pose(id, "", 0, &ctrl, &cat);
            if action == "empty" {
                ctrl.viewmodel_pose.reload_progress_01 = t;
                ctrl.viewmodel_pose.reload_is_empty = true;
            }
            let (fp, v, idx, fov, bones) =
                preview_carry(id, &cat, &ctrl, &item.baked, &clips, Some(m), None, 0.);
            if action == "empty" && item.baked.bone_by_name.contains_key("belt_00") {
                let idx = item.baked.bone_by_name["belt_00"];
                let lead = fp * bones[idx];
                let arm = if id == "s0_pkm" { &v[..v.len()/2] } else { &v[v.len()/2..] };
                let corners = &arm[32..48];
                let wrist = corners.iter().step_by(4).map(|p| Vec3::from(p.pos)).sum::<Vec3>() / 4.;
                let top = arm[48..52].iter().map(|p| Vec3::from(p.pos)).sum::<Vec3>() / 4.;
                let axis = (top - wrist).normalize();
                let x = (Vec3::from(corners[4].pos) - Vec3::from(corners[0].pos)).normalize();
                let y = x.cross(axis);
                let gap = item.baked.vertices.iter().filter(|v| v.bone_idx as usize == idx)
                    .map(|v| {
                        let p = lead.transform_point3(v.pos.into()) - wrist;
                        let offset = Vec3::new(p.dot(x), p.dot(y), p.dot(axis));
                        offset.distance(offset.clamp(Vec3::new(-0.078,-0.076,0.),Vec3::new(0.078,0.076,top.distance(wrist))))
                    }).fold(f32::INFINITY, f32::min);
                assert!(gap < 0.006, "{id}: leading round is {gap} m outside palm");
            }
            let p = Pose {
                action: kind,
                progress: t,
                ads,
                shot_age: Some(age),
                check_elapsed: check,
                ready: ctrl.fire_ready,
                phase: 0.72,
                moving,
                sprint: moving,
                ..Default::default()
            };
            let s = pose::solve_range10(p, false, &item.baked, m);
            assert!(
                s.held.is_finite() && fp.is_finite() && v.len() >= 100,
                "{id} {action}"
            );
            assert!(v.iter().all(|v| Vec3::from(v.pos).is_finite()));
            for (a, b) in s.bones.iter().zip(&bones) {
                assert!(
                    a.abs_diff_eq(*b, 0.0001),
                    "{id} {action} mismatched mechanism"
                );
            }
            if out.is_some() {
                let matrices = |b: &[Mat4]| b.iter().map(|m| m.to_cols_array()).collect::<Vec<_>>();
                audit.push(
                    json!({"id":id,"action":action,"fov":fov,"body":matrices(&s.body),
                    "fp":fp.to_cols_array(),"held":s.held.to_cols_array(),"bones":matrices(&bones),
                    "arms":v.iter().map(|v|v.pos).collect::<Vec<_>>(),
                    "uv":v.iter().map(|v|v.uv).collect::<Vec<_>>(),"idx":idx}));
            }
        }
    }
    if let Some(path) = out {
        std::fs::write(path, serde_json::to_vec(&audit).unwrap()).unwrap();
    }
}

#[test]
fn arsenal_support_anchors_both_feet_and_firing_cycles_move() {
    let root = default_assets_root();
    let cat = ClientWeaponCatalog::load_from_assets(&root);
    let mut faults = Vec::new();
    let mut fitted = 0;
    let mut tested = 0;
    for (id, motion) in &cat.imported_motion {
        let item = load_range10_weapon(&root, id).unwrap();
        let solve = |action, progress, shot_age, pitch| {
            pose::solve_range10(
                Pose {
                    action,
                    progress,
                    shot_age,
                    pitch,
                    ..Default::default()
                },
                false,
                &item.baked,
                motion,
            )
        };
        let rest = solve(0, 0., None, 0.);
        let cycle = sector0_protocol::arsenal::cycle_s(id);
        let fire = solve(0, 0., Some(cycle.map_or(0.033, |s| s * 0.49)), 0.);
        assert!(
            !rest.bones[8].abs_diff_eq(fire.bones[8], 0.001),
            "{id} bolt did not move"
        );
        if id == "s0_rift" {
            assert!(!fire.bones[6].abs_diff_eq(rest.bones[6], 0.02));
        }
        let mut p = Pose {
            check_elapsed: Some(crate::infantry::state::COUNT_GESTURE_S * 0.48),
            ..Default::default()
        };
        let check = pose::solve_range10(p, false, &item.baked, motion);
        assert!(
            check.held.is_finite() && !check.held.abs_diff_eq(rest.held, 0.01),
            "{id}"
        );
        // A detached magazine must touch the palm without crossing the wrist.
        let mag = check.bones[5];
        if mag.w_axis.truncate().length() > 0.18 {
            let hand = check.body[10].w_axis.truncate();
            let nearest = item
                .baked
                .vertices
                .iter()
                .filter(|v| v.bone_idx == 5)
                .map(|v| (check.held * mag).transform_point3(v.pos.into()).distance(hand))
                .fold(f32::MAX, f32::min);
            assert!((0.055..0.135).contains(&nearest), "{id} palm gap {nearest}");
        }
        p.check_elapsed = None;
        let mut worst = f32::MAX;
        for i in 0..=24 {
            p.ads = i as f32 / 24.;
            let s = pose::solve_range10(p, false, &item.baked, motion);
            let center = (s.body[0].w_axis.truncate() + s.body[1].w_axis.truncate()) * 0.5;
            let inv = Quat::from_mat4(&s.body[0]).inverse();
            for v in item
                .baked
                .vertices
                .iter()
                .filter(|v| v.bone_idx == 0 && v.pos[2] > 0.)
            {
                worst = worst.min(
                    (inv * (s.held.transform_point3(v.pos.into()) - center))
                        .abs()
                        .max_element(),
                );
            }
        }
        assert!(worst >= 0.25, "{id} stock intersects head at {worst}");
        tested += 1;
        if sector0_protocol::arsenal::bipod_timing(id).is_none() {
            continue;
        }
        fitted += 1;
        let seated = solve(BODY_ACTION_BIPOD_REST, 1., None, 0.);
        for action in [BODY_ACTION_BIPOD_DEPLOY, BODY_ACTION_BIPOD_FOLD] {
            for j in 0..=20 {
                let t = j as f32 / 20.;
                let s = solve(action, t, None, 0.);
                let center = (s.body[0].w_axis.truncate() + s.body[1].w_axis.truncate()) * 0.5;
                let inv = Quat::from_mat4(&s.body[0]).inverse();
                let gap = item
                    .baked
                    .vertices
                    .iter()
                    .filter(|v| v.bone_idx == 0)
                    .map(|v| {
                        (inv * (s.held.transform_point3(v.pos.into()) - center))
                            .abs()
                            .max_element()
                    })
                    .fold(f32::MAX, f32::min);
                if gap < 0.25 {
                    faults.push(format!("{id} {action} head clearance at {t} was {gap}"));
                }
            }
        }
        for (act, t) in [(BODY_ACTION_BIPOD_DEPLOY, 1.), (BODY_ACTION_BIPOD_FOLD, 0.)] {
            let from = solve(act, t, None, 0.);
            assert!(from.held.abs_diff_eq(seated.held, 0.002), "{id} mount join");
        }
        for pitch in [-0.23, 0., 0.23] {
            let s = solve(BODY_ACTION_BIPOD_REST, 1., Some(0.03), pitch);
            for leg in [1, 2] {
                let m = s.held * s.bones[leg];
                let sole = item
                    .baked
                    .vertices
                    .iter()
                    .filter(|v| v.bone_idx == leg as u32)
                    .map(|v| m.transform_point3(v.pos.into()).y)
                    .fold(f32::INFINITY, f32::min);
                assert!(
                    (sole - 1.).abs() < 0.012,
                    "{id} foot {leg} at {pitch}: {sole}"
                );
            }
        }
    }
    assert!(faults.is_empty(), "{faults:?}");
    assert_eq!((tested, fitted), (22, 9));
}

#[test]
fn traversal_both_views_stay_finite_and_recover() {
    let export = std::env::var_os("SECTOR0_CARRY_PREVIEW");
    let root = default_assets_root();
    let catalog = ClientWeaponCatalog::load_from_assets(&root);
    let mut scenes = Vec::new();
    let mut faults = vec![];
    for (name, id, action) in [
        ("Climb · АК-12", "ak12_2023", BODY_ACTION_CLIMB_2B),
        ("Mantle · АК-74", "s0_ember", BODY_ACTION_MANTLE_1B),
        ("Vault · АК-12", "ak12_2023", BODY_ACTION_VAULT_1B),
        ("Vault · M4A1", "m4a1_block2", BODY_ACTION_VAULT_1B),
        ("Vault · Тайга", "s0_taiga", BODY_ACTION_VAULT_1B),
        ("Vault · СВДС", "svds", BODY_ACTION_VAULT_1B),
        ("Vault · Glock 17", "glock17", BODY_ACTION_VAULT_1B),
        ("Climb · СВДС", "svds", BODY_ACTION_CLIMB_2B),
        ("Mantle · M4A1", "m4a1_block2", BODY_ACTION_MANTLE_1B),
        ("Focus · АК-12", "ak12_2023", 0),
        ("Focus · АК-74", "s0_ember", 0),
        ("Check · АК-12", "ak12_2023", 0),
        ("Check · АК-74", "s0_ember", 0),
        ("Check · M4A1", "m4a1_block2", 0),
        ("Jump · АК-12", "ak12_2023", 0),
        ("Roll · АК-12", "ak12_2023", 0),
        ("Brace · АК-74", "s0_ember", 0),
        ("Strafe · АК-12", "ak12_2023", 0),
        ("AimLean · АК-12", "ak12_2023", 0),
        ("Mantle · АК-12", "ak12_2023", BODY_ACTION_MANTLE_1B),
        ("Vault · АК-74", "s0_ember", BODY_ACTION_VAULT_1B),
        ("Idle · АК-12", "ak12_2023", 0),
        ("Walk · АК-74", "s0_ember", 0),
        ("Sprint · АК-12", "ak12_2023", 0),
        ("Lean · АК-74", "s0_ember", 0),
        ("ADSWalk · АК-12", "ak12_2023", 0),
        ("Draw · АК-74", "s0_ember", 0),
        ("Stow · АК-12", "ak12_2023", 0),
        ("Inspect · АК-74", "s0_ember", 0),
        ("Reload · АК-12", "ak12_2023", 0),
        ("Empty · АК-74", "s0_ember", 0),
        ("Fire · АК-12", "ak12_2023", 0),
        ("Chain · АК-74", "s0_ember", 0),
        ("Vault · M249", "s0_m249", BODY_ACTION_VAULT_1B),
        ("Wall · АК-12", "ak12_2023", 0),
        ("Wall · СВДС", "svds", 0),
    ] {
        let bundle = is_range10_weapon(id).then(|| load_range10_weapon(&root, id).unwrap());
        let clips = load_weapon_animation_set(&root, id);
        let mut mesh = if let Some(b) = bundle.as_ref() {
            b.baked.clone()
        } else {
            let raw =
                std::fs::read_to_string(root.join(format!("weapons/{id}/{id}.geo.json"))).unwrap();
            bake_geo_model(&sector0_data::geo::parse_geo_json(&raw).unwrap(), 32.)
        };
        // The base GEO deliberately omits the detachable attachment.
        let mut combined_texture = None;
        if id == "m4a1_block2" && bundle.is_none() {
            let folder = root.join("weapons/attachments/mag_pmag_30");
            let raw = std::fs::read_to_string(folder.join("mag_pmag_30.geo.json")).unwrap();
            let attachment = bake_geo_model(&sector0_data::geo::parse_geo_json(&raw).unwrap(), 32.);
            let joint = mesh.bone_by_name["slot_mag"];
            let pivot = mesh.bones[joint].pivot_m;
            let source = image::open(root.join(format!("weapons/{id}/{id}.png")))
                .unwrap()
                .to_rgba8();
            let extra = image::open(folder.join("mag_pmag_30.png"))
                .unwrap()
                .to_rgba8();
            let w = source.width() + extra.width();
            let h = source.height().max(extra.height());
            let mut atlas = image::RgbaImage::new(w, h);
            image::imageops::overlay(&mut atlas, &source, 0, 0);
            image::imageops::overlay(&mut atlas, &extra, source.width().into(), 0);
            for v in &mut mesh.vertices {
                v.uv[0] *= source.width() as f32 / w as f32;
                v.uv[1] *= source.height() as f32 / h as f32;
            }
            let start = mesh.vertices.len() as u32;
            mesh.indices
                .extend(attachment.indices.into_iter().map(|i| i + start));
            for mut v in attachment.vertices {
                v.bone_idx = joint as u32;
                v.pos = (Vec3::from(v.pos) + pivot).to_array();
                v.uv = [
                    (v.uv[0] * extra.width() as f32 + source.width() as f32) / w as f32,
                    v.uv[1] * extra.height() as f32 / h as f32,
                ];
                mesh.vertices.push(v);
            }
            combined_texture = Some(atlas);
        }
        let motion = bundle.as_ref().map(|b| b.motion.as_ref());
        let rear = mesh.vertices.iter().map(|v| v.pos[2]).fold(0., f32::max);
        let span = rear - mesh.vertices.iter().map(|v| v.pos[2]).fold(0., f32::min);
        let scale = pose::weapon_scale_3p(catalog.render_specs[id].length_m, span);
        let kind = Move::from_body_action(action);
        let profile = if name.contains("M249") {
            Carry::Heavy
        } else {
            Carry::from_item(&catalog, id)
        };
        let wall = name.starts_with("Wall");
        let tag = name.split_whitespace().next().unwrap();
        let clip_duration = |clip| motion.map_or(0.38, |m| m.clip(clip).duration_s);
        let high = action == BODY_ACTION_CLIMB_2B;
        let holster = clip_duration(RangeClip::Holster);
        let prelude = if high { holster + 0.30 } else { 0. };
        let duration = prelude
            + kind.map_or_else(
                || match tag {
                    "Wall" => 2.65,
                    "Check" => crate::infantry::state::COUNT_GESTURE_S,
                    "Inspect" => clip_duration(RangeClip::Inspect),
                    "Reload" => clip_duration(RangeClip::ReloadTactical),
                    "Empty" => clip_duration(RangeClip::ReloadEmpty),
                    "Draw" => clip_duration(RangeClip::Draw),
                    "Stow" => holster,
                    "Fire" => 1.2,
                    "Chain" => 4.5,
                    "Walk" | "ADSWalk" | "Sprint" => 2.0,
                    "Lean" | "AimLean" | "Strafe" => 2.6,
                    "Jump" => 1.14,
                    "Roll" => crate::infantry::roll::Roll::DURATION + 0.4,
                    "Brace" => 1.9,
                    _ => 1.4,
                },
                Move::duration_s,
            );
        let checking = tag == "Check";
        let middle = crate::infantry::mag_inspect::sample(&mesh, Some(1.));
        let mag_indices: Vec<_> = mesh
            .vertices
            .iter()
            .enumerate()
            .filter(|(_, v)| checking && middle.is_some_and(|s| s.moves(v.bone_idx as usize)))
            .map(|(i, _)| i)
            .collect();
        if checking {
            assert!(!mag_indices.is_empty(), "{name} missing magazine");
        }
        let mut group_ids = Vec::new();
        if matches!(
            tag,
            "Inspect" | "Empty" | "Reload" | "Fire" | "Chain" | "Draw" | "Stow"
        ) {
            for v in &mesh.vertices {
                let b = v.bone_idx as usize;
                if !group_ids.contains(&b) {
                    group_ids.push(b);
                }
            }
        }
        let groups:Vec<_>=group_ids.iter().map(|b|json!({"name":format!("part_{b}"),"indices":mesh.vertices.iter().enumerate().filter(|(_,v)|v.bone_idx as usize==*b).map(|(i,_)|i).collect::<Vec<_>>()})).collect();
        let n = (duration * 60.).ceil() as usize;
        let mut frames = Vec::new();
        let mut first = None;
        let mut last: Option<[Vec3; 3]> = None;
        let mut speeds = Vec3::ZERO;
        let mut positions = Vec::new();
        let mut clearance = 0.;
        let mut wall_motion = InfantryControlState::default();
        let mut roll_delta = Vec3::ZERO;
        let mut recoil = sector0_weapons::RecoilSolverState::default();
        for j in 0..=n {
            let time = j as f32 / n as f32 * duration;
            let t = ((time - prelude) / (duration - prelude)).clamp(0., 1.);
            let hidden = high && time >= holster;
            let stow = if tag == "Stow" {
                Some(t)
            } else if high && !hidden {
                Some(time / holster)
            } else {
                None
            };
            let kind = kind.filter(|_| time >= prelude);
            let jump = smooth((t - 0.12) / 0.36) * smooth((0.84 - t) / 0.36);
            let (feet, edge, eye, pitch) = if high && time < prelude {
                let approach = smooth((time - holster + 0.15) / 0.45);
                let feet = Vec3::new(0., 0., 1.60 * (1. - approach));
                let dip = smooth((time - holster - 0.12) / 0.09) * smooth((prelude - time) / 0.09);
                (
                    feet,
                    Vec3::new(0., 2., -0.57),
                    feet + Vec3::Y * (1.62 - 0.064 * dip),
                    0.,
                )
            } else if tag == "Jump" {
                let feet = Vec3::new(0., 1.02 * jump, -1.85 * t);
                (feet, Vec3::ZERO, feet + Vec3::Y * 1.62, 0.)
            } else if wall {
                let approach = smooth(t / 0.409) * smooth((1. - t) / 0.409);
                let feet = Vec3::new(0., 0., 1.67 * (1. - approach));
                (feet, Vec3::new(0., 2., -0.57), feet + Vec3::Y * 1.62, 0.)
            } else {
                fixture(action, t)
            };
            let surface = if action != 0 {
                edge + Vec3::Z * 0.15
            } else {
                edge
            };
            let obstruction = if wall {
                sector0_weapons::compute_obstruction_01(
                    catalog.render_specs[id].base_barrel_len_m,
                    feet.z - edge.z,
                )
            } else {
                0.
            };
            wall_motion.step_obstruction(obstruction, 1.2, false, duration / n as f32);
            let blocked = wall_motion.obstruction_01;
            let window =
                |a: f32, b: f32, fade: f32| smooth((time - a) / fade) * smooth((b - time) / fade);
            let ads = match tag {
                "Focus" | "ADSWalk" | "AimLean" => window(0., duration, 0.43),
                "Fire" => window(0., duration, 0.31),
                "Chain" => window(1.52, 3.98, 0.46),
                _ => 0.,
            };
            let moving = match tag {
                "Walk" | "ADSWalk" | "Sprint" => window(0., duration, 0.31),
                "Strafe" => window(0., 1.28, 0.25) + window(1.31, 2.60, 0.25),
                "Chain" => window(0., 2.6, 0.35),
                _ => 0.,
            };
            let sprint = match tag {
                "Sprint" => moving,
                "Chain" => window(0.35, 1.58, 0.38),
                _ => 0.,
            };
            let sideway = -window(0., 1.28, 0.38) + window(1.31, 2.60, 0.38);
            let lean = if matches!(tag, "Lean" | "AimLean") {
                sideway
            } else {
                0.
            };
            let strafe = if tag == "Strafe" { sideway } else { 0. };
            let crouch = if tag == "Brace" {
                window(0.13, 1.77, 0.52)
            } else {
                0.
            };
            let roll = (tag == "Roll").then(|| {
                let mut r = crate::infantry::roll::Roll::from_input(Vec3::NEG_Z, 0., 1., false);
                r.elapsed = (time - 0.2).clamp(0., crate::infantry::roll::Roll::DURATION);
                if time >= 0.2 && time < duration - 0.2 {
                    roll_delta += r.velocity().unwrap_or_default() * (20. * duration / n as f32);
                }
                r
            });
            let (camera_turn, dip) = roll.map_or((Quat::IDENTITY, 0.), |r| r.camera(false));
            let (yaw, tilt, bank) = camera_turn.to_euler(glam::EulerRot::YXZ);
            let pitch = pitch + tilt;
            let offset =
                roll_delta - Vec3::X * (0.95 * window(0., 2.60, 1.30) * f32::from(tag == "Strafe"));
            let feet = feet + offset;
            let eye = eye + offset + Vec3::X * (0.28 * lean) + Vec3::Y * (dip - 0.35 * crouch);
            let phase = time
                * std::f32::consts::TAU
                * if tag == "Sprint" {
                    2.
                } else if moving > 0. {
                    1.5
                } else {
                    0.
                };
            let stride = |sign: f32| {
                Vec3::new(
                    0.099 * strafe * phase.cos() * sign,
                    0.105 * (sign * phase.sin()).max(0.),
                    sign * phase.cos() * (0.17 + 0.13 * sprint) * (1. - strafe.abs()),
                ) * moving
            };
            let fire = if tag == "Fire" {
                [0.35, 0.46, 0.57]
            } else if tag == "Chain" {
                [2.62, 2.73, 2.84]
            } else {
                [12.; 3]
            };
            let since = fire
                .into_iter()
                .filter(|&s| s <= time)
                .map(|s| time - s)
                .fold(5., f32::min);
            let kick = (1. - since / clip_duration(RangeClip::Fire)).max(0.);
            let check = checking.then_some(time);
            let jumping = tag == "Jump";
            let landing = if jumping {
                window(0.83, 1.1, 0.093)
            } else {
                0.
            };
            let body_action = match tag {
                "Reload" => BODY_ACTION_RELOAD_TAC,
                "Empty" => BODY_ACTION_RELOAD_DRY,
                "Inspect" => BODY_ACTION_INSPECT,
                _ if time < prelude => 0,
                _ => action,
            };
            let palms = [edge + Vec3::X * 0.28, edge - Vec3::X * 0.28].map(|v| v.as_dvec3());
            let mut ctrl = InfantryControlState {
                parkour: kind.map(|kind| ActiveParkourAction {
                    kind,
                    elapsed_s: t * kind.duration_s(),
                    duration_s: kind.duration_s(),
                    ledge: None,
                    palms,
                    confirmed: true,
                }),
                obstruction_01: blocked,
                obstruction_stage2_01: wall_motion.obstruction_stage2_01,
                ads_progress_01: ads,
                mag_check_elapsed_s: check,
                draw_elapsed_s: if tag == "Draw" { time } else { 5. },
                inspect_elapsed_s: (tag == "Inspect").then_some(time),
                walk_bob_phase: phase,
                walk_bob_strength: moving,
                carry_sprint: sprint,
                sprint_blend_01: sprint,
                eff_lean_01: lean,
                landing_dip_m: landing * 0.055,
                strafe_lean_deg: -3.1 * strafe,
                roll,
                smooth_eye_offset_m: -0.35 * crouch,
                stance: if crouch > 0.5 {
                    sector0_weapons::PlayerStance::Crouching
                } else {
                    sector0_weapons::PlayerStance::Standing
                },
                fire_anim_s: since,
                fire_ready: smooth(since / 0.085) * smooth((0.55 - since) / 0.31),
                ..Default::default()
            };
            if matches!(tag, "Fire" | "Chain") {
                let dt = duration / n as f32;
                ctrl.recoil = recoil;
                if since < dt {
                    ctrl.trigger_recoil_kick(id, &catalog, 1.);
                    ctrl.fire_anim_s = since;
                }
                ctrl.recoil.step(dt, ads > 0.5, false, false, false);
                recoil = ctrl.recoil.clone();
            }
            let mut vm = compute_viewmodel_pose(id, "", 0, &ctrl, &catalog);
            if matches!(tag, "Reload" | "Empty") {
                vm.reload_progress_01 = t;
                vm.reload_is_empty = tag == "Empty";
            }
            if let Some(kind) = kind
                && profile == Carry::Heavy
            {
                let gesture = profile.sample(kind, t);
                vm.pos_m += gesture.shift - vm.traversal.shift;
                vm.rot_deg += gesture.turn - vm.traversal.turn;
                vm.traversal = gesture;
            }
            let view = Quat::from_rotation_x(pitch);
            if let [Some((r, z)), Some((l, u))] =
                palms.map(|v| project_palm_with_z(v, eye.as_dvec3(), view, 70.))
            {
                vm.palms = Some([r, l]);
                vm.palm_cam_z = Some(z.max(u));
                vm.left_surface = Some((l * (-u / 0.43), view.inverse() * Vec3::Y));
            }
            ctrl.viewmodel_pose = vm;
            let near = if wall {
                pose::wall_weight(catalog.render_specs[id].length_m, feet.z - edge.z)
            } else {
                0.
            };
            clearance += (near - clearance) * (1. - (-28.0_f32 / 60.).exp());
            let p = Pose {
                action: body_action,
                stow,
                moving,
                phase,
                sprint,
                carry_sprint: Some(sprint),
                steps: [stride(1.), stride(-1.)],
                lean_lat: lean,
                kick,
                shot_age: Some(since),
                ready: ctrl.fire_ready,
                roll,
                crouch,
                lower: if tag == "Draw" { (1. - t).powi(3) } else { 0. },
                airborne: if jumping {
                    window(0.125, 0.96, 0.116)
                } else {
                    0.
                },
                vy_mps: if jumping { (0.48 - t) * 11. } else { 0. },
                landing_01: landing,
                progress: t,
                ads,
                blocked,
                clearance,
                check_elapsed: check,
                carry_profile: profile,
                ledge: kind.map(|_| edge - feet),
                palm_side: Some(Vec3::X),
                ..Default::default()
            };
            let mut solved = if let Some(motion) = motion {
                pose::solve_range10(p, false, &mesh, motion)
            } else {
                pose::solve(p, false, &mesh, &clips, false, scale, rear)
            };
            let clock = if matches!(
                tag,
                "Idle" | "Chain" | "Walk" | "Sprint" | "ADSWalk" | "Fire"
            ) {
                time
            } else {
                0.
            };
            let (fp, mut v, mut idx, mut fov, fp_bones) =
                preview_carry(id, &catalog, &ctrl, &mesh, &clips, motion, stow, clock);
            if hidden {
                solved.body = pose::unarmed(p, false);
                let eyes = sector0_medical::body_pose::locomotion::eye_motion(
                    pose::base_motion(p, false),
                    None,
                    p.palm_side,
                    false,
                );
                (v, idx) = preview_unarmed(&eyes, view, eye - feet);
                fov = 70.;
            }
            assert!(
                solved.held.is_finite()
                    && fp.is_finite()
                    && solved.body.iter().all(|m| m.is_finite())
            );
            assert!(!v.is_empty() && v.iter().all(|v| Vec3::from_array(v.pos).is_finite()));
            // Test the whole physical model in head space, including the
            // shoulder transition, instead of checking only the final scope pose.
            if matches!(tag, "Focus" | "ADSWalk" | "AimLean" | "Roll") {
                let center =
                    (solved.body[0].w_axis.truncate() + solved.body[1].w_axis.truncate()) * 0.5;
                let local = Quat::from_mat4(&solved.body[0]).inverse();
                let nearest = mesh
                    .vertices
                    .iter()
                    .map(|v| {
                        let point = (solved.held * solved.bones[v.bone_idx as usize])
                            .transform_point3(v.pos.into());
                        (local * (point - center)).abs().max_element()
                    })
                    .fold(f32::INFINITY, f32::min);
                if nearest < 0.25 {
                    faults.push(format!(
                        "{name} stock through cheek {j} gap {:.4}",
                        nearest - 0.25
                    ));
                }
            }
            if action == BODY_ACTION_VAULT_1B && (0.2..=0.4).contains(&t) {
                let m = solved.body[10];
                let base = m.w_axis.y + feet.y - 0.125 * (m.x_axis.y.abs() + m.z_axis.y.abs());
                if (base - surface.y).abs() > 0.003 {
                    faults.push(format!("{name} hand left rim at {j} y={base}"));
                }
                let palm = [84, 88, 92, 96, 100, 101, 102, 103]
                    .map(|k| (eye + view * Vec3::from(v[k].pos)).y);
                let lowest = palm.into_iter().fold(f32::INFINITY, f32::min);
                if (lowest - surface.y).abs() > 0.008 {
                    faults.push(format!("{name} 1P hand left rim at {j} y={lowest}"));
                }
            }
            let cur = [
                solved.body[7].w_axis.truncate(),
                solved.body[10].w_axis.truncate(),
                solved.held.w_axis.truncate(),
            ];
            if let Some(prev) = last {
                speeds = speeds.max(Vec3::from_array(std::array::from_fn(|i| {
                    prev[i].distance(cur[i])
                })));
            }
            last = Some(cur);
            let start = first.get_or_insert((solved.held, fp));
            if wall || (high && !hidden) {
                let z = mesh
                    .vertices
                    .iter()
                    .map(|v| {
                        solved
                            .held
                            .transform_point3(
                                solved.bones[v.bone_idx as usize].transform_point3(v.pos.into()),
                            )
                            .z
                    })
                    .fold(0., f32::min);
                if feet.z + z < surface.z - 0.01 {
                    faults.push(format!(
                        "{name} wall frame {j} penetration {:.3}",
                        surface.z - feet.z - z
                    ));
                }
            }
            if j == n && matches!(tag, "Check" | "Wall" | "Focus" | "Vault" | "Mantle") {
                if !(start.0.abs_diff_eq(solved.held, 0.001) && start.1.abs_diff_eq(fp, 0.001)) {
                    faults.push(format!("{name} endpoints"));
                }
            }
            if export.is_some() {
                if j == 0 {
                    positions = mesh
                        .vertices
                        .iter()
                        .map(|v| {
                            if !group_ids.is_empty() {
                                return v.pos;
                            }
                            solved.bones[v.bone_idx as usize]
                                .transform_point3(v.pos.into())
                                .to_array()
                        })
                        .collect();
                }
                let world = Mat4::from_translation(feet);
                let body = solved
                    .body
                    .iter()
                    .map(|m| (world * *m).to_cols_array())
                    .collect::<Vec<_>>();
                let sample = crate::infantry::mag_inspect::sample(&mesh, check);
                let delta = if motion.is_some_and(|m| m.studio()) {
                    solved.bones[5]
                } else {
                    sample.map_or(Mat4::IDENTITY, |s| s.delta)
                };
                let parts: Vec<_> = group_ids
                    .iter()
                    .map(|&b| (world * solved.held * solved.bones[b]).to_cols_array())
                    .collect();
                let fp_parts: Vec<_> = group_ids
                    .iter()
                    .map(|&b| (fp * fp_bones[b]).to_cols_array())
                    .collect();
                frames.push(json!({
                    "parts":parts,"fp_parts":fp_parts,"mag":(world*solved.held*delta).to_cols_array(),
                    "fp_mag":(fp*delta).to_cols_array(),"fp_label":crate::infantry::range_asset::check_label(&mesh,&fp_bones).or_else(||sample.map(|s|s.label)).map(|l|fp.transform_point3(l).to_array()),
                    "hide3p":hidden,"phase":j as f32/n as f32,"edge":surface.to_array(),"eye":eye.to_array(),"pitch":pitch,
                    "yaw":yaw,"roll":bank-lean*9_f32.to_radians(),"fov":fov,
                    "body":body,"held":(world*solved.held).to_cols_array(),"fp_item":fp.to_cols_array(),
                    "fp_arms":v.iter().map(|v|v.pos).collect::<Vec<_>>(),"fp_indices":idx,"hide1p":hidden}));
            }
        }
        eprintln!("{name} max delta {speeds:?}");
        if let Some(path) = export.as_ref() {
            let png_path = if let Some(texture) = combined_texture.as_ref() {
                let out = std::path::Path::new(path).with_extension(format!("{id}.png"));
                texture.save(&out).unwrap();
                out
            } else if let Some(b) = bundle.as_ref() {
                let out = std::path::Path::new(path).with_extension(format!("{id}.png"));
                b.texture.save(&out).unwrap();
                out
            } else {
                root.join(format!("weapons/{id}/{id}.png"))
                    .canonicalize()
                    .unwrap()
            };
            scenes.push(json!({"name":name,"first_press":high.then_some(prelude),"second_press":high.then_some(prelude+0.36),"mag_indices":mag_indices,"groups":groups,"duration":duration,"frames":frames,"positions":positions,"indices":mesh.indices,
                "uv":mesh.vertices.iter().map(|v|v.uv).collect::<Vec<_>>(),"png_path":png_path}));
        }
    }
    if let Some(path) = export {
        std::fs::write(path, serde_json::to_vec(&scenes).unwrap()).unwrap();
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

use super::*;
use crate::vehicle::catalog::default_assets_root;

fn rig(id: &str) -> Arc<RangeMotionSet> {
    load_range10_weapon(&default_assets_root(), id)
        .unwrap()
        .motion
}

fn foreground(p: &RangeEvalPose) -> Mat4 {
    Mat4::from_quat(p.view_rotation())
        * Mat4::from_translation(-p.eye_pos_1p())
        * p.weapon_body_mat()
}

#[test]
fn first_shot_carry_points_forward_and_keeps_both_grips() {
    for id in [
        "s0_pkm",
        "s0_m249",
        "s0_m240b",
        "s0_rpk74",
        "s0_rift",
        "ak12_2023",
        "s0_ember",
        "s0_m24",
        "svds",
        "glock17",
    ] {
        let w = rig(id);
        for i in 0..=20 {
            let ready = i as f32 / 20.;
            let p = w.live(
                RangeEvalInput::default(),
                None,
                Live {
                    ready,
                    ..Default::default()
                },
            );
            let axis = foreground(&p).transform_vector3(Vec3::NEG_Z);
            assert!(
                axis.x.abs() < 0.024 && axis.y.abs() < 0.035 && axis.z < -0.998,
                "{id} {ready} {axis}"
            );
            for (idx, grip) in [
                (bone::WRIST_R, w.rest_wrist_r_body),
                (bone::WRIST_L, w.rest_wrist_l_body),
            ] {
                let miss = p.joints[idx]
                    .p
                    .distance(p.weapon_body_mat().transform_point3(grip));
                assert!(miss < 0.001, "{id} {ready} {idx} {miss}");
            }
        }
    }
}

#[test]
fn hand_actions_follow_footsteps_and_return_to_current_stride() {
    for id in ["s0_pkm", "ak12_2023", "s0_rift", "s0_m24", "glock17"] {
        let w = rig(id);
        for (clip, check) in [
            (RangeClip::ReloadTactical, false),
            (RangeClip::Inspect, false),
            (RangeClip::Idle, true),
        ] {
            let at = |step, phase, ads| {
                w.live(
                    RangeEvalInput {
                        clip,
                        step,
                        phase,
                        ads,
                        motion: 1.,
                        sprint: 1.,
                        ..Default::default()
                    },
                    None,
                    Live {
                        check: check.then_some(phase * COUNT_GESTURE_S),
                        ..Default::default()
                    },
                )
            };
            let a = at(0.17, 0.5, 0.);
            let b = at(0.62, 0.5, 0.);
            assert!(
                foreground(&a).w_axis.distance(foreground(&b).w_axis) > 0.005,
                "{id} {clip:?} no gait"
            );
            for (phase, ads) in [(0., 1.), (1., 0.)] {
                let edge = at(0.31, phase, ads);
                let before = w.live(
                    RangeEvalInput {
                        phase,
                        step: 0.31,
                        ads,
                        motion: 1.,
                        sprint: 1.,
                        ..Default::default()
                    },
                    None,
                    Live::default(),
                );
                assert!(
                    foreground(&edge).abs_diff_eq(foreground(&before), 0.001),
                    "{id} {clip:?} {phase}"
                );
                for i in [bone::WRIST_R, bone::WRIST_L] {
                    assert!(
                        edge.joints[i].p.distance(before.joints[i].p) < 0.001,
                        "{id} {clip:?} {phase}"
                    );
                }
            }
        }
    }
}

#[test]
fn pump_moves_under_sights_without_rotating_the_eye() {
    let w = rig("s0_rift");
    let at = |age| {
        w.live(
            RangeEvalInput {
                ads: 1.,
                ..Default::default()
            },
            None,
            Live {
                shot_age: Some(age),
                ..Default::default()
            },
        )
    };
    let idle = at(5.);
    for n in 0..=120 {
        let p = at(n as f32 / 120.);
        let eye = foreground(&p).transform_point3(w.iron_sight_body);
        assert!(eye.truncate().length() < 0.001, "{n} {eye}");
        assert!(foreground(&idle).abs_diff_eq(foreground(&p), 0.001));
    }
    let cycle = at(0.48);
    assert!(cycle.bone_mats[6].w_axis.z > 0.07);
    assert!(cycle.joints[bone::WRIST_L].p.z - idle.joints[bone::WRIST_L].p.z > 0.07);
}

#[test]
fn bipod_reload_keeps_legs_planted_while_moving_mechanism_and_hands() {
    for id in ["s0_pkm", "s0_m249", "s0_sv98", "awm_338"] {
        let w = rig(id);
        let rest_live = Live {
            support: BODY_ACTION_BIPOD_REST,
            progress: 1.,
            ..Default::default()
        };
        let idle = w.live(
            RangeEvalInput {
                clip: RangeClip::Idle,
                ..Default::default()
            },
            None,
            rest_live,
        );
        let mut max_part_motion = 0_f32;
        let mut max_hand_motion = 0_f32;
        for step in 1..=16 {
            let p = w.live(
                RangeEvalInput {
                    clip: RangeClip::ReloadTactical,
                    phase: step as f32 / 16.,
                    ..Default::default()
                },
                None,
                rest_live,
            );
            // Weapon root & deployed bipod legs stay anchored on the support ledge.
            assert!(
                p.weapon_body_mat().abs_diff_eq(idle.weapon_body_mat(), 1e-4),
                "{id} step={step}: bipod reload shifted planted weapon body"
            );
            for leg in [1usize, 2usize] {
                assert!(
                    p.bone_mats[leg].abs_diff_eq(idle.bone_mats[leg], 1e-4),
                    "{id} step={step}: bipod leg {leg} moved during reload"
                );
            }
            for bone_i in 3..RANGE_PART_COUNT {
                let d = p.bone_mats[bone_i]
                    .w_axis
                    .truncate()
                    .distance(idle.bone_mats[bone_i].w_axis.truncate());
                max_part_motion = max_part_motion.max(d);
            }
            for hand in [bone::WRIST_L, bone::WRIST_R] {
                max_hand_motion = max_hand_motion.max(p.joints[hand].p.distance(idle.joints[hand].p));
            }
        }
        assert!(
            max_part_motion > 0.03,
            "{id}: bipod reload mechanism stayed frozen ({max_part_motion})"
        );
        assert!(
            max_hand_motion > 0.04,
            "{id}: bipod reload hands stayed frozen ({max_hand_motion})"
        );
    }
}

#[test]
fn manual_bolt_cycle_right_wrist_clears_receiver_and_waits_for_shot_kick() {
    let root = default_assets_root();
    for id in ["awm_338", "s0_sv98", "s0_m24"] {
        let weapon = load_range10_weapon(&root, id).unwrap();
        let w = &weapon.motion;
        // Measure right-hand side half-width of the weapon body (bone 0) in body space.
        let body_max_x = weapon
            .baked
            .vertices
            .iter()
            .filter(|v| v.bone_idx == 0)
            .map(|v| v.pos[0])
            .fold(0.0_f32, f32::max);
        let idle = w.live(RangeEvalInput::default(), None, Live::default());
        // Right after firing (0.12 s), recoil plays BEFORE the hand detaches to work the bolt.
        let early = w.live(
            RangeEvalInput::default(),
            None,
            Live {
                shot_age: Some(0.12),
                ..Default::default()
            },
        );
        assert!(
            early.joints[bone::WRIST_R].p.distance(idle.joints[bone::WRIST_R].p) < 0.002,
            "{id}: bolt hand detached too early during shot recoil"
        );
        // During active bolt throw (0.30..2.10 s), the right wrist must swing strictly outside the receiver body.
        let mut peak_x = f32::NEG_INFINITY;
        let mut min_x_while_cycling = f32::INFINITY;
        let mut peak_bolt_z = 0_f32;
        for step in 0..=80 {
            let age = 0.26 + step as f32 * 0.025;
            let p = w.live(
                RangeEvalInput::default(),
                None,
                Live {
                    shot_age: Some(age),
                    ..Default::default()
                },
            );
            let inv_body = p.weapon_body_mat().inverse();
            let wrist_local = inv_body.transform_point3(p.joints[bone::WRIST_R].p);
            let bolt_z = p.bone_mats[part::SLIDER].w_axis.z;
            peak_bolt_z = peak_bolt_z.max(bolt_z);
            if bolt_z > 0.015 {
                peak_x = peak_x.max(wrist_local.x);
                min_x_while_cycling = min_x_while_cycling.min(wrist_local.x);
            }
        }
        assert!(peak_bolt_z > 0.06, "{id}: bolt did not cycle ({peak_bolt_z})");
        assert!(
            min_x_while_cycling > body_max_x + 0.065,
            "{id}: right wrist clipped into receiver during bolt cycle (min_x={min_x_while_cycling:.4}, body_max_x={body_max_x:.4}, peak_x={peak_x:.4})"
        );
    }
}

#[test]
fn all_22_weapons_have_bash_clip_with_finite_thrust_and_clean_return() {
    let ids = [
        "s0_pkm", "s0_m249", "s0_m240b", "s0_rpk74", "s0_sv98", "s0_m24", "awm_338", "s0_m82",
        "svds", "ak12_2023", "s0_ember", "s0_cinder", "m4a1_block2", "s0_ochre", "s0_dune",
        "s0_slate", "s0_rift", "s0_taiga", "s0_nocturne", "s0_storm", "glock17", "deagle_50",
    ];
    for id in ids {
        let w = rig(id);
        let idle = w.live(RangeEvalInput::default(), None, Live::default());
        let idle_fg = foreground(&idle).w_axis.truncate();
        let start = w.live(
            RangeEvalInput::default(),
            None,
            Live {
                melee: Some(0.0),
                ..Default::default()
            },
        );
        let end = w.live(
            RangeEvalInput::default(),
            None,
            Live {
                melee: Some(1.0),
                ..Default::default()
            },
        );
        assert!(
            foreground(&start).w_axis.truncate().distance(idle_fg) < 1e-3,
            "{id}: bash start drifted from idle"
        );
        assert!(
            foreground(&end).w_axis.truncate().distance(idle_fg) < 1e-3,
            "{id}: bash end drifted from idle"
        );
        let mut peak_sweep = 0_f32;
        for step in 1..30 {
            let t = step as f32 / 30.0;
            let p = w.live(
                RangeEvalInput {
                    ads: 0.9,
                    ..Default::default()
                },
                None,
                Live {
                    melee: Some(t),
                    ..Default::default()
                },
            );
            assert!(
                p.joints
                    .iter()
                    .all(|j| j.p.is_finite() && j.q.is_finite()),
                "{id} t={t}: non-finite bash joint"
            );
            let fg = foreground(&p).w_axis.truncate();
            peak_sweep = peak_sweep.max(fg.distance(idle_fg));
            if (0.20..=0.65).contains(&t) {
                assert!(p.ads < 0.01, "{id} t={t}: ADS stayed active during bash");
            }
        }
        assert!(
            peak_sweep > 0.18,
            "{id}: bash sweep too small ({peak_sweep:.3}m)"
        );
    }
}

#[test]
fn all_22_weapons_support_mirrored_left_hand_and_swap_clip_continuity() {
    let ids = [
        "s0_pkm", "s0_m249", "s0_m240b", "s0_rpk74", "s0_sv98", "s0_m24", "awm_338", "s0_m82",
        "svds", "ak12_2023", "s0_ember", "s0_cinder", "m4a1_block2", "s0_ochre", "s0_dune",
        "s0_slate", "s0_rift", "s0_taiga", "s0_nocturne", "s0_storm", "glock17", "deagle_50",
    ];
    for id in ids {
        let w = rig(id);
        let dur = w.swap_duration_s();
        assert!(
            (0.30..=1.20).contains(&dur),
            "{id}: swap duration out of range ({dur})"
        );
        let right_idle = w.live(RangeEvalInput::default(), None, Live::default());
        let left_idle = w.live(
            RangeEvalInput::default(),
            None,
            Live {
                left_hand: true,
                ..Default::default()
            },
        );
        // True YZ-plane mirror flips weapon root X and swaps trigger/support wrists symmetrically.
        assert!(
            (left_idle.joints[ROOT].p.x + right_idle.joints[ROOT].p.x).abs() < 1e-3,
            "{id}: left-hand root X did not mirror right-hand root X"
        );
        assert!(
            (left_idle.joints[bone::WRIST_L].p.x + right_idle.joints[bone::WRIST_R].p.x).abs() < 1e-3,
            "{id}: left wrist did not mirror right trigger grip"
        );
        assert!(
            (left_idle.joints[bone::WRIST_R].p.x + right_idle.joints[bone::WRIST_L].p.x).abs() < 1e-3,
            "{id}: right wrist did not mirror left support forend"
        );
        // Swap R->L and L->R match exact start/end carry poses with finite joints throughout.
        for to_left in [true, false] {
            let expected_start = if to_left { &right_idle } else { &left_idle };
            let expected_end = if to_left { &left_idle } else { &right_idle };
            let s0 = w.live(
                RangeEvalInput::default(),
                None,
                Live {
                    left_hand: to_left,
                    swap: Some((0.0, to_left)),
                    ..Default::default()
                },
            );
            let s1 = w.live(
                RangeEvalInput::default(),
                None,
                Live {
                    left_hand: to_left,
                    swap: Some((1.0, to_left)),
                    ..Default::default()
                },
            );
            assert!(
                s0.joints[ROOT].p.distance(expected_start.joints[ROOT].p) < 1e-3,
                "{id} to_left={to_left}: swap start snapped"
            );
            assert!(
                s1.joints[ROOT].p.distance(expected_end.joints[ROOT].p) < 1e-3,
                "{id} to_left={to_left}: swap end snapped"
            );
            for step in 1..20 {
                let u = step as f32 / 20.0;
                let mid = w.live(
                    RangeEvalInput {
                        ads: 0.7,
                        motion: 0.8,
                        step: 0.35,
                        ..Default::default()
                    },
                    None,
                    Live {
                        left_hand: to_left,
                        swap: Some((u, to_left)),
                        ..Default::default()
                    },
                );
                assert!(
                    mid.joints.iter().all(|j| j.p.is_finite() && j.q.is_finite()),
                    "{id} to_left={to_left} u={u}: non-finite swap joint"
                );
            }
        }
    }
}

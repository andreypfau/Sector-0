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

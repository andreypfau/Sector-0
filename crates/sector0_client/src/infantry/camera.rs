//! Presentation-only motion shared by the camera, held item and first-person body.
pub(crate) mod front;
use super::state::InfantryControlState;
use crate::tactical::TacticalInputGuard;
use crate::vehicle::control::VehicleControlState;
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use mcrs_minecraft_client::camera::FovOptions;
use mcrs_minecraft_entity_visual::CameraMode;
pub(crate) use sector0_medical::body_pose::gait::stride_rate;

/// MCRS consumes this delta in Update. Bound it before either weapon fire
/// or player look can observe a frame outside the mechanical travel.
pub(super) fn limit_mounted_input(
    state: Res<InfantryControlState>,
    options: Option<Res<mcrs_minecraft_client_options::ClientOptions>>,
    player: Query<
        &mcrs_minecraft_engine_world::entity::physics::Transform,
        With<mcrs_minecraft_client_world::player::Player>,
    >,
    mut motion: ResMut<AccumulatedMouseMotion>,
) {
    if state.bipod.action == 0 || motion.delta == Vec2::ZERO {
        return;
    }
    let (Some(tf), Some(opts)) = (player.iter().next(), options) else {
        return;
    };
    // Same conversion as mcrs_minecraft_client::input::apply_mouse_look.
    let scale = 0.15 * 8. * (0.6 * opts.sensitivity + 0.2).powi(3);
    if scale.is_finite() && scale > 0. {
        let start = Vec2::new(tf.rotation.yaw(), tf.rotation.pitch());
        let next = start + motion.delta * scale;
        let (y, p) = state.bipod.limit_look(next.x, next.y);
        motion.delta = (Vec2::new(y, p) - start) / scale;
    }
}

pub(super) fn zoom_ratio(base: f32, zoom: f32) -> f32 {
    if !(1.0..170.).contains(&base) || !(1.0..170.).contains(&zoom) {
        return 1.;
    }
    ((0.5 * zoom.to_radians()).tan() / (0.5 * base.to_radians()).tan()).min(1.)
}

// mcrs consumes the accumulated delta in Update. Scale the current frame once,
// using the projection the player actually saw, without modifying saved options.
pub(super) fn scale_zoom_input(
    state: Res<InfantryControlState>,
    vehicle: Res<VehicleControlState>,
    tactical: TacticalInputGuard,
    cursor: Query<&CursorOptions, With<PrimaryWindow>>,
    camera: Option<Res<CameraMode>>,
    fov: Option<Res<FovOptions>>,
    mut motion: ResMut<AccumulatedMouseMotion>,
) {
    if state.ads_progress_01 <= 0.
        || state.med_inspect_open
        || vehicle.is_seated()
        || tactical.captures_input()
        || camera
            .as_deref()
            .is_some_and(|m| *m != CameraMode::FirstPerson)
        || !cursor.iter().any(|c| c.grab_mode != CursorGrabMode::None)
    {
        return;
    }
    let base = fov.map_or(70., |options| f32::from(options.fov));
    motion.delta *= zoom_ratio(base, state.active_fov_deg);
}

#[allow(dead_code)]
pub(super) fn advance_gait(s: &mut InfantryControlState, speed: f32, sprint: bool, dt: f32) {
    advance_gait_scaled(s, speed, sprint, dt, 1.0);
}

pub(super) fn advance_gait_scaled(
    s: &mut InfantryControlState,
    speed: f32,
    sprint: bool,
    dt: f32,
    transition_mult: f32,
) {
    let speed = if speed.is_finite() && s.roll.is_none() && s.parkour.is_none() {
        speed.clamp(0., 8.)
    } else {
        0.
    };
    let scale = if transition_mult.is_finite() {
        transition_mult.clamp(0.4, 2.5)
    } else {
        1.0
    };
    let prone = ((-s.smooth_eye_offset_m - 0.35) / 0.85).clamp(0., 1.);
    let moving = sector0_medical::body_pose::gait::strength(speed, prone);
    let can_sprint = sprint && !(s.med_limp_mode > 0 && !s.med_pk_suppressed);
    let run = if can_sprint { moving } else { 0. };
    s.walk_bob_strength += (moving - s.walk_bob_strength) * (1. - (-11. * dt).exp());
    s.sprint_blend_01 += (run - s.sprint_blend_01) * (1. - (-10. * scale * dt).exp());
    // Wrap at 50*TAU (50 * 0.58 = 29 exact cycles) so 1P 0.58x weapon/item bob never snaps at wrap.
    s.walk_bob_phase = (s.walk_bob_phase + dt * stride_rate(speed, prone))
        .rem_euclid(50.0 * std::f32::consts::TAU);
}

/// Vertical displacement (m), pitch and roll (degrees), sampled in the same
/// phase as the feet. Two contacts and one weight transfer per stride.
/// Adds asymmetric limping dip/pitch/roll when legs are fractured/blacked out.
pub(super) fn step(s: &InfantryControlState) -> (f32, f32, f32) {
    let ads_damp = 1.0 - s.ads_progress_01.clamp(0.0, 1.0) * 0.62;
    let strength = s.walk_bob_strength
        * ads_damp
        * (1. + 0.58 * s.smooth_eye_offset_m).clamp(0., 1.);
    let run = s.sprint_blend_01;
    let p = s.walk_bob_phase;
    let (mut dy, mut pitch, mut roll) =
        sector0_medical::body_pose::gait::stride_view(p, strength, run);

    if s.med_limp_mode > 0 && !s.med_pk_suppressed && strength > 0.02 {
        let limp_damp = 1.0 - s.ads_progress_01.clamp(0.0, 1.0) * 0.45;
        let stride_s = s.walk_bob_strength * limp_damp * (1. + 0.58 * s.smooth_eye_offset_m).clamp(0., 1.);
        match s.med_limp_mode {
            1 | 2 => {
                // Single fractured/blacked leg: dips & tilts sharply on the injured half-stride.
                let side = if s.med_limp_mode == 1 { -1.0 } else { 1.0 };
                let hit = p.sin().max(0.0).powf(1.35);
                dy -= 0.075 * hit * stride_s;
                pitch += 1.35 * hit * stride_s;
                roll += side * 2.25 * hit * stride_s;
            }
            _ => {
                // Both legs fractured/blacked: heavy bilateral hobble.
                let hit = p.sin().abs().powf(1.2);
                dy -= 0.10 * hit * stride_s;
                pitch += 1.25 * hit * stride_s;
                roll += p.sin() * 2.65 * stride_s;
            }
        }
    }

    // Smooth pain heave when in significant pain without strong analgesics.
    if s.med_eff_pain_01 >= 0.20 && !s.med_pk_suppressed {
        let pain_w = ((s.med_eff_pain_01 - 0.18) / 0.82).clamp(0.0, 1.0);
        let t = s.breath_phase_s;
        pitch += (t * 2.3).sin() * 0.55 * pain_w + s.med_pain_wince_deg;
        roll += (t * 1.7 + 0.9).cos() * 0.65 * pain_w;
    } else if s.med_pain_wince_deg.abs() > 1e-3 {
        pitch += s.med_pain_wince_deg;
    }
    (dy, pitch, roll)
}

/// Follow the bend without crossing the horizontal movement envelope.
/// The view returns with the hands and never writes to the input rotation.
pub(super) fn assisted_ground_view(
    pitch: f32,
    t: f32,
    weight: f32,
    eye_offset: f32,
) -> (f32, f32, f32) {
    let u = (t / 0.18).min((1. - t) / 0.16).clamp(0., 1.);
    let w = u * u * (3. - 2. * u) * weight.clamp(0., 1.) * (1. + eye_offset).clamp(0., 1.);
    ((52. - pitch).clamp(0., 52.) * w, 0.39 * w, 0.24 * w)
}

/// A patient is in front of the player. Keep a shallower angle than
/// when looking down at one's own shin and leave the eye height unchanged.
pub(super) fn assisted_leg_view(pitch: f32, t: f32, weight: f32, eye_offset: f32) -> (f32, f32) {
    let u = (t / 0.23).min((1. - t) / 0.2).clamp(0., 1.);
    let w = u * u * (3. - 2. * u) * weight.clamp(0., 1.);
    let height = (1.62 + eye_offset - 0.21).max(0.);
    let target = height.atan2(1.15).to_degrees();
    ((target - pitch).clamp(0., target) * w, 0.)
}

/// Ease the eye toward the action without overriding a deeper manual look.
/// Both ends return to the exact input rotation, including release mid-action.
pub(crate) fn treatment_view(
    zone: u8,
    dressing: bool,
    pitch: f32,
    t: f32,
    weight: f32,
    eye_offset: f32,
) -> (f32, f32) {
    let u = (t / 0.23).min((1. - t) / 0.2).clamp(0., 1.);
    let w = u * u * (3. - 2. * u) * weight.clamp(0., 1.) * (1. + eye_offset).clamp(0., 1.);
    let (to, drop) = match zone {
        5 | 6 => (71., 0.28),
        3 | 4 => (31., 0.025),
        1 | 2 if dressing => (68., 0.),
        2 => (38., 0.028),
        _ => (18., 0.0),
    };
    ((to - pitch).clamp(0., to) * w, drop * w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knee_and_wrap_are_framed_at_eye_level_without_an_instant_camera_snap() {
        use sector0_medical::{BodyZone, MedItemKind, body_pose::TreatmentMotion};
        for zone in [BodyZone::RightLeg, BodyZone::LeftLeg] {
            for t in [0.26, 0.44, 0.61, 0.78] {
                let pose = TreatmentMotion {
                    zone,
                    item: MedItemKind::AsepticBandage,
                    progress: t,
                    weight: 1.,
                    other: false,
                }
                .sample(0., 0., false);
                let leg = if zone == BodyZone::RightLeg {
                    pose.right_leg
                } else {
                    pose.left_leg
                };
                let (angle, drop) = treatment_view(zone.wire_index(), false, 0., t, 1., 0.);
                for point in [leg.mid, leg.mid.lerp(leg.tip, 0.45)] {
                    let sight = (1.62 - drop - point.y).atan2(-point.z - 0.045).to_degrees();
                    assert!((sight - angle).abs() < 11., "{angle} vs {sight}");
                }
            }
        }
        let start = treatment_view(6, false, 0., 0.005, 1., 0.);
        assert!(start.0 < 0.25 && start.1 < 0.001);
        assert_eq!(treatment_view(6, false, 0., 1., 1., 0.), (0., 0.));
    }

    #[test]
    fn assisting_leg_view_includes_both_near_and_far_shins_and_respects_release() {
        for eye in [0., -0.35, -1.2] {
            for distance in [0.85_f32, 1.05, 2.4] {
                let (angle, drop) = assisted_leg_view(8., 0.6, 1., eye);
                let sight = (1.62 + eye - 0.21).atan2(distance).to_degrees();
                assert!((sight - angle - 8.).abs() < 23.);
                assert_eq!(drop, 0.);
            }
            assert_eq!(assisted_leg_view(8., 0.5, 0., eye), (0., 0.));
            assert_eq!(assisted_leg_view(8., 1., 1., eye), (0., 0.));
            assert_eq!(assisted_leg_view(75., 0.5, 1., eye), (0., 0.));
        }
    }

    #[test]
    fn only_a_torso_dressing_looks_down_at_the_chest() {
        for zone in [1, 2] {
            let view = |dressing, pitch, t| treatment_view(zone, dressing, pitch, t, 1., 0.).0;
            assert_eq!(view(true, 0., 0.5), 68.);
            assert_eq!(view(true, 78., 0.5), 0.);
            assert_eq!(view(true, 0., 0.), 0.);
            assert_eq!(view(true, 0., 1.), 0.);
            assert!(view(false, 0., 0.5) <= 38.);
        }
    }

    #[test]
    fn kneeling_view_returns_on_release_and_respects_deeper_look() {
        let view = |t, w| assisted_ground_view(55., t, w, 0.);
        for t in [0., 1.] {
            assert_eq!(view(t, 1.), (0., 0., 0.));
        }
        assert_eq!(view(0.5, 0.), (0., 0., 0.));
        assert_eq!(view(0.5, 1.), (0., 0.39, 0.24));
        assert_eq!(view(0.5, 0.5), (0., 0.195, 0.12));
        assert_eq!(assisted_ground_view(22., 0.5, 1., 0.).0, 30.);
        assert_eq!(assisted_ground_view(22., 0.5, 1., -1.2), (0., 0., 0.));
    }

    #[test]
    fn treatment_camera_respects_manual_downward_look_and_cancel() {
        let angle = |pitch: f32, weight: f32| treatment_view(6, false, pitch, 0.5, weight, 0.);
        assert!(angle(0., 1.).0 > 48.);
        assert_eq!(angle(80., 1.).0, 0.);
        assert_eq!(angle(0., 0.), (0., 0.));
        assert!(angle(0., 0.5).0 < angle(0., 1.).0);
        assert!(angle(0., 1.).1 > 0.15);
    }

    #[test]
    fn visual_motion_step_height_and_cadence_follow_ground_speed() {
        let run = |hz: u32| {
            let mut s = InfantryControlState::default();
            for _ in 0..hz {
                advance_gait(&mut s, 5.6, true, 1. / hz as f32);
            }
            s
        };
        let mut s = run(60);
        assert!((s.walk_bob_phase - run(144).walk_bob_phase).abs() < 0.001);
        assert!(s.sprint_blend_01 > 0.99);
        s.walk_bob_phase = 0.;
        let a = step(&s);
        s.walk_bob_phase = std::f32::consts::FRAC_PI_2;
        let b = step(&s);
        assert!(
            (a.0 - b.0).abs() > 0.014 && b.2.abs() > 0.22,
            "stride camera step height/roll out of range: a={a:?} b={b:?}"
        );
        s.ads_progress_01 = 1.;
        let ads_step = step(&s);
        assert!(
            ads_step.0.abs() > 0.002 && ads_step.0.abs() < 0.012,
            "ADS camera bob should stay subtle yet alive: {ads_step:?}"
        );
        s.ads_progress_01 = 0.;
        let phase = s.walk_bob_phase;
        for _ in 0..60 {
            advance_gait(&mut s, 0., true, 1. / 60.);
        }
        assert_eq!(s.walk_bob_phase, phase);
        assert!(step(&s).0.abs() < 0.0001);
    }

    #[test]
    fn visual_motion_lens_preserves_center_pixel_speed_at_varied_fov() {
        for base in [55_f32, 70., 105.] {
            assert_eq!(zoom_ratio(base, base), 1.);
            for zoom in [10., 21., 40.] {
                let speed = zoom_ratio(base, zoom);
                let pixel_scale = |fov: f32| 1. / (fov * 0.5).to_radians().tan();
                assert!((speed * pixel_scale(zoom) - pixel_scale(base)).abs() < 1e-5);
            }
        }
        assert_eq!(zoom_ratio(f32::NAN, 9.), 1.);
    }
}

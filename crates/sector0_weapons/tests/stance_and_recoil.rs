use sector0_medical::zones::{BodyZone, WeaponHandlingModifiers};
use sector0_weapons::{
    AttachSlotKind, ObstructionPose, PRONE_DROP_DURATION_S, PRONE_RISE_DURATION_S, PlayerStance,
    RecoilSolverState, SPRINT_DIVE_FIRE_LOCKOUT_S, SPRINT_DIVE_FORWARD_IMPULSE_MPS,
    StanceControllerState, StanceTransitionOutcome, WeaponCatalog, WeaponInstanceState,
    classify_obstruction, compute_obstruction_01, compute_rear_wall_pushback_m, cool_barrel_heat,
    is_muzzle_shot_blocked, is_obstruction_fire_blocked, resolve_anatomical_hit_for_stance,
};

const CATALOG_JSON: &str = include_str!("../../../assets/weapons/weapons_catalog.json");

fn load_catalog() -> WeaponCatalog {
    WeaponCatalog::load_from_json(CATALOG_JSON).expect("catalog JSON must load cleanly")
}

#[test]
fn prone_refuses_stand_under_one_block_ceiling_and_pushes_rear_legs() {
    let mut ctrl = StanceControllerState::new();
    let drop = ctrl.request_transition(PlayerStance::Prone, false, 2.5, 1.0);
    match drop {
        StanceTransitionOutcome::Started {
            from,
            to,
            duration_s,
            fire_lockout_s,
            dive_forward_impulse_mps,
        } => {
            assert_eq!(from, PlayerStance::Standing);
            assert_eq!(to, PlayerStance::Prone);
            assert!((duration_s - PRONE_DROP_DURATION_S).abs() < 1e-5);
            assert!((fire_lockout_s - 0.0).abs() < 1e-5);
            assert!((dive_forward_impulse_mps - 0.0).abs() < 1e-5);
        }
        other => panic!("expected Started dropping to Prone, got {other:?}"),
    }

    // Under a 1.05 m ceiling, both Prone -> Crouching (1.50 m) and Prone -> Standing (1.80 m) fail.
    let block_crouch = ctrl.request_transition(PlayerStance::Crouching, false, 1.05, 1.0);
    assert!(matches!(
        block_crouch,
        StanceTransitionOutcome::BlockedLowCeiling { .. }
    ));
    assert_eq!(ctrl.current, PlayerStance::Prone);

    let block_stand = ctrl.request_transition(PlayerStance::Standing, false, 1.05, 1.0);
    assert!(matches!(
        block_stand,
        StanceTransitionOutcome::BlockedLowCeiling { .. }
    ));
    assert_eq!(ctrl.current, PlayerStance::Prone);

    // With sufficient clearance (1.85 m), rising succeeds with 0.48 s duration.
    let rise = ctrl.request_transition(PlayerStance::Standing, false, 1.85, 1.0);
    match rise {
        StanceTransitionOutcome::Started { duration_s, to, .. } => {
            assert_eq!(to, PlayerStance::Standing);
            assert!((duration_s - PRONE_RISE_DURATION_S).abs() < 1e-5);
        }
        other => panic!("expected rise to succeed, got {other:?}"),
    }

    // Rear wall 0.30 m behind prone torso yields >= 0.65 m forward pushback for 0.95 m legs.
    let push = compute_rear_wall_pushback_m(0.30);
    assert!(
        push >= 0.65 - 1e-5,
        "expected pushback >= 0.65 m, got {push}"
    );
    assert_eq!(compute_rear_wall_pushback_m(1.10), 0.0);
}

#[test]
fn sprint_dive_locks_firing_for_550ms() {
    let mut ctrl = StanceControllerState::new();
    let outcome = ctrl.request_transition(PlayerStance::Prone, true, 2.5, 1.0);
    match outcome {
        StanceTransitionOutcome::Started {
            fire_lockout_s,
            dive_forward_impulse_mps,
            ..
        } => {
            assert!((fire_lockout_s - SPRINT_DIVE_FIRE_LOCKOUT_S).abs() < 1e-5);
            assert!((dive_forward_impulse_mps - SPRINT_DIVE_FORWARD_IMPULSE_MPS).abs() < 1e-5);
        }
        other => panic!("expected Started on sprint dive, got {other:?}"),
    }

    assert!(!ctrl.can_fire());
    ctrl.step(0.30, 0.0);
    assert!(!ctrl.can_fire());
    ctrl.step(0.26, 0.0);
    assert!(ctrl.can_fire());
}

#[test]
fn prone_anatomical_hit_routes_front_hits_to_head_arms_thorax_and_rear_to_legs() {
    // Player at origin, yaw = 0 faces -Z: forward (+local_z) is world -Z, right is +X.
    let foot = [0.0, 0.0, 0.0];
    let yaw = 0.0_f32;
    let from_front = [0.0, 0.0, 1.0]; // bullet traveling +Z hits front of -Z facing player

    let head = resolve_anatomical_hit_for_stance(
        foot,
        yaw,
        PlayerStance::Prone,
        [0.0, 0.30, -0.55], // local_z = +0.55, local_x = 0.0
        from_front,
    );
    assert_eq!(head.zone, BodyZone::Head);
    assert_eq!(head.surface_side, 0);

    let left_elbow = resolve_anatomical_hit_for_stance(
        foot,
        yaw,
        PlayerStance::Prone,
        [-0.25, 0.25, -0.55], // local_z = +0.55, local_x = -0.25
        from_front,
    );
    assert_eq!(left_elbow.zone, BodyZone::LeftArm);

    let thorax = resolve_anatomical_hit_for_stance(
        foot,
        yaw,
        PlayerStance::Prone,
        [0.0, 0.28, -0.20], // local_z = +0.20, local_x = 0.0
        from_front,
    );
    assert_eq!(thorax.zone, BodyZone::Thorax);

    let stomach = resolve_anatomical_hit_for_stance(
        foot,
        yaw,
        PlayerStance::Prone,
        [0.0, 0.24, 0.20], // local_z = -0.20
        from_front,
    );
    assert_eq!(stomach.zone, BodyZone::Stomach);

    let left_leg = resolve_anatomical_hit_for_stance(
        foot,
        yaw,
        PlayerStance::Prone,
        [-0.10, 0.20, 0.70], // local_z = -0.70, local_x = -0.10
        [0.0, 0.0, -1.0],
    );
    assert_eq!(left_leg.zone, BodyZone::LeftLeg);
}

#[test]
fn recoil_scales_with_stance_mount_and_medical_broken_arms() {
    let catalog = load_catalog();
    let ak = catalog.weapon("ak12_2023").expect("ak12");
    let healthy = WeaponHandlingModifiers::new();

    let mut stand_solver = RecoilSolverState::new();
    let stand_imp =
        stand_solver.on_shot(ak, 1.0, 1.0, PlayerStance::Standing, false, &healthy, 0.0);

    let mut prone_solver = RecoilSolverState::new();
    let prone_imp = prone_solver.on_shot(ak, 1.0, 1.0, PlayerStance::Prone, false, &healthy, 0.0);

    let mut mount_solver = RecoilSolverState::new();
    let mount_imp =
        mount_solver.on_shot(ak, 1.0, 1.0, PlayerStance::Crouching, true, &healthy, 0.0);

    assert!(
        (prone_imp.pitch_kick_deg / stand_imp.pitch_kick_deg - 0.46).abs() < 1e-4,
        "prone recoil ratio must be 0.46"
    );
    assert!(
        (mount_imp.pitch_kick_deg / stand_imp.pitch_kick_deg - 0.38).abs() < 1e-4,
        "mounted recoil ratio must be 0.38"
    );
    assert!(mount_imp.pitch_kick_deg < prone_imp.pitch_kick_deg);
    assert!(prone_imp.pitch_kick_deg < stand_imp.pitch_kick_deg);

    // Broken arm (med.recoil_mult = 1.45) amplifies kick by exact 1.45x.
    let mut broken_arm = WeaponHandlingModifiers::new();
    broken_arm.recoil_mult = 1.45;
    let mut injured_solver = RecoilSolverState::new();
    let injured_imp = injured_solver.on_shot(
        ak,
        1.0,
        1.0,
        PlayerStance::Standing,
        false,
        &broken_arm,
        0.0,
    );
    assert!(
        (injured_imp.pitch_kick_deg / stand_imp.pitch_kick_deg - 1.45).abs() < 1e-4,
        "broken arm must scale kick 1.45x"
    );

    // 55% of vertical camera kick recovers smoothly over 0.22 s (45% remains).
    let peak_pitch = stand_solver.camera_pitch_deg;
    for _ in 0..22 {
        stand_solver.step(0.01, true, false, false, false);
    }
    let expected_remaining = peak_pitch * 0.45;
    assert!(
        (stand_solver.camera_pitch_deg - expected_remaining).abs() < 1e-3,
        "expected {expected_remaining} deg remaining after 0.22s recovery, got {}",
        stand_solver.camera_pitch_deg
    );
    assert!(stand_solver.spring_z_m.is_finite());
    assert!(stand_solver.spring_pitch_deg.is_finite());

    // Sustained burst settles down to 0.78x vs 1.45x first-shot kick.
    let mut burst = RecoilSolverState::new();
    let first = burst.on_shot(ak, 1.0, 1.0, PlayerStance::Standing, false, &healthy, 0.0);
    for _ in 0..3 {
        burst.on_shot(ak, 1.0, 1.0, PlayerStance::Standing, false, &healthy, 0.0);
    }
    let fifth = burst.on_shot(ak, 1.0, 1.0, PlayerStance::Standing, false, &healthy, 0.0);
    assert!((fifth.pitch_kick_deg / first.pitch_kick_deg - (0.78 / 1.45)).abs() < 1e-4);

    // Block 3 CoD MW punchy tuning: omega_n in 36..=42, zeta = 0.72, FOV punch in 0.80..=1.40 deg, shock roll <= 0.45 deg
    assert!((36.0..=42.0).contains(&stand_solver.spring_omega_n));
    assert!((stand_solver.spring_zeta - 0.72).abs() < 1e-4);
    assert!((0.80..=1.40).contains(&stand_imp.fov_punch_deg));
    let roll_imp = stand_solver.on_shot(ak, 1.0, 1.0, PlayerStance::Standing, false, &healthy, 1.0);
    assert!(roll_imp.camera_shock_roll_deg > 0.15 && roll_imp.camera_shock_roll_deg <= 0.45);
    assert!(roll_imp.spring_roll_kick_deg.abs() <= 1.6 + 1e-4);
}

#[test]
fn wall_obstruction_grows_with_suppressor_and_blocks_wall_clipping() {
    let catalog = load_catalog();
    let m4 =
        WeaponInstanceState::from_catalog_default(&catalog, "m4a1_block2", Some(5)).expect("m4");
    let mut ak_supp =
        WeaponInstanceState::from_catalog_default(&catalog, "ak12_2023", Some(1)).expect("ak12");
    ak_supp
        .apply_attach_swap(
            &catalog,
            AttachSlotKind::Muzzle,
            Some("muzzle_ak12_suppressor".to_string()),
        )
        .expect("mount suppressor");

    let hit_dist = 0.68_f32;
    let m4_obs = compute_obstruction_01(m4.effective_barrel_len_m(&catalog), hit_dist);
    let ak_obs = compute_obstruction_01(ak_supp.effective_barrel_len_m(&catalog), hit_dist);

    // Unsuppressed M4 (0.78 m) at 0.68 m is Retracted and still allowed to fire.
    assert_eq!(
        classify_obstruction(m4_obs, 1.2),
        ObstructionPose::Retracted
    );
    assert!(!is_obstruction_fire_blocked(m4_obs));

    // Suppressed AK-12 (1.05 m) at 0.68 m exceeds 0.55 -> HighReady or SideTuck and blocks firing.
    assert!(
        ak_obs > 0.55,
        "expected suppressed AK obstruction > 0.55, got {ak_obs}"
    );
    assert_eq!(
        classify_obstruction(ak_obs, 0.80),
        ObstructionPose::HighReady
    );
    assert_eq!(
        classify_obstruction(ak_obs, 0.30),
        ObstructionPose::SideTuck
    );
    assert!(is_obstruction_fire_blocked(ak_obs));

    // Server eye -> muzzle segment check blocks forged wall-clipping shots.
    assert!(is_muzzle_shot_blocked(Some(0.6)));
    assert!(is_muzzle_shot_blocked(Some(f32::NAN)));
    assert!(!is_muzzle_shot_blocked(None));
    assert!(!is_muzzle_shot_blocked(Some(1.0)));
}

#[test]
fn barrel_heat_cools_faster_in_rain_and_water() {
    let dry = cool_barrel_heat(0.80, 2.0, false, false);
    let rain = cool_barrel_heat(0.80, 2.0, true, false);
    let water = cool_barrel_heat(0.80, 2.0, false, true);

    let rate = sector0_weapons::HEAT_COOL_RATE_PER_S;
    assert!((dry - (0.80 - rate * 2.0)).abs() < 1e-5);
    assert!((rain - (0.80 - rate * 1.35 * 2.0)).abs() < 1e-5);
    assert!((water - (0.80 - rate * 3.0 * 2.0)).abs() < 1e-5);
    assert!(water < rain && rain < dry);
}

#[test]
fn hold_breath_dampens_sway_and_exhausts_after_5_5s() {
    let mut normal = RecoilSolverState::new();
    let mut held = RecoilSolverState::new();

    // Advance to peak sway phase (0.22 Hz -> quarter period ~ 1.136 s).
    for _ in 0..114 {
        normal.step(0.01, true, false, false, false);
        held.step(0.01, true, true, false, false);
    }
    let ratio = held.breath_sway_deg[1].abs() / normal.breath_sway_deg[1].abs();
    assert!(
        (ratio - 0.18).abs() < 0.02,
        "expected ~0.18x sway while holding breath, got {ratio}"
    );

    // Holding past 5.5 s triggers exhaustion cooldown (4.0 s).
    for _ in 0..450 {
        held.step(0.01, true, true, false, false);
    }
    assert!(held.breath_exhausted_s > 0.0);
}

#[test]
fn crouching_and_prone_crawling_behave_per_spec() {
    let foot = [0.0, 0.0, 0.0];
    let head_crouch = resolve_anatomical_hit_for_stance(
        foot,
        0.0,
        PlayerStance::Crouching,
        [0.0, 1.25, 0.0],
        [0.0, 0.0, 1.0],
    );
    assert_eq!(head_crouch.zone, BodyZone::Head);

    let leg_crouch = resolve_anatomical_hit_for_stance(
        foot,
        0.0,
        PlayerStance::Crouching,
        [0.10, 0.30, 0.0],
        [0.0, 0.0, 1.0],
    );
    assert_eq!(leg_crouch.zone, BodyZone::RightLeg);

    let mut ctrl = StanceControllerState::new();
    ctrl.request_transition(PlayerStance::Prone, false, 2.5, 1.0);
    ctrl.step(0.05, 0.90);
    assert!(ctrl.crawling);
    assert!(!ctrl.can_fire());

    // Stopping crawl re-enables firing after 0.22 s settle delay.
    ctrl.step(0.10, 0.0);
    assert!(!ctrl.can_fire());
    ctrl.step(0.15, 0.0);
    assert!(ctrl.can_fire());
}

#[test]
fn catalog_optics_expose_non_fullscreen_zoom_and_ocular_metadata() {
    let raw = include_str!("../../../assets/weapons/weapons_catalog.json");
    let cat = sector0_weapons::WeaponCatalog::load_from_json(raw).expect("valid catalog");

    let kashtan = cat.attachment("optic_1p78_kashtan").expect("1p78");
    assert!((kashtan.ads_fov_mult - 0.42).abs() < 1e-4);
    assert!((kashtan.ocular_lens_radius_u - 0.72).abs() < 1e-4);
    assert!((kashtan.ads_eye_relief_z_m - 0.092).abs() < 1e-4);

    let acog = cat.attachment("optic_acog_ta31").expect("acog");
    assert!((acog.ads_fov_mult - 0.30).abs() < 1e-4);
    assert!((acog.ocular_lens_radius_u - 0.68).abs() < 1e-4);
    assert!((acog.ads_eye_relief_z_m - 0.088).abs() < 1e-4);

    let valday = cat.attachment("optic_1p87").expect("1p87");
    assert!((valday.ads_fov_mult - 0.85).abs() < 1e-4);
    assert!((valday.ocular_lens_radius_u - 0.52).abs() < 1e-4);
    assert!((valday.ads_eye_relief_z_m - 0.215).abs() < 1e-4);

    let eotech = cat.attachment("optic_eotech_exps3").expect("eotech");
    assert!((eotech.ads_fov_mult - 0.85).abs() < 1e-4);
    assert!((eotech.ocular_lens_radius_u - 0.58).abs() < 1e-4);
    assert!((eotech.ads_eye_relief_z_m - 0.215).abs() < 1e-4);
}

#[test]
fn negative_ocular_lens_radius_and_invalid_eye_relief_fail_validation() {
    let raw = include_str!("../../../assets/weapons/weapons_catalog.json");
    let neg_radius = raw.replace(
        "\"ocular_lens_radius_u\": 0.72",
        "\"ocular_lens_radius_u\": -0.5",
    );
    assert!(sector0_weapons::WeaponCatalog::load_from_json(&neg_radius).is_err());

    let bad_relief = raw.replace(
        "\"ads_eye_relief_z_m\": 0.092",
        "\"ads_eye_relief_z_m\": 0.01",
    );
    assert!(sector0_weapons::WeaponCatalog::load_from_json(&bad_relief).is_err());
}

#[test]
fn prone_front_and_rear_wall_niche_never_clips() {
    // Open front + close rear wall -> push forward cleanly with zero knee tuck.
    let rear_only = sector0_weapons::compute_prone_wall_adjustment(0.45, 2.0);
    assert!((rear_only.push_forward_m - 0.50).abs() < 1e-4);
    assert!(rear_only.knee_tuck_01 < 1e-4);

    // Narrow niche (rear 0.35 m AND front 0.70 m): only 0.05 m forward slack available
    // so player is NOT shoved into front wall, and knees tuck to absorb remaining deficit!
    let narrow = sector0_weapons::compute_prone_wall_adjustment(0.35, 0.70);
    assert!(
        narrow.push_forward_m <= 0.05 + 1e-4 && narrow.push_forward_m >= 0.0,
        "must not shove head into front wall, got {narrow:?}"
    );
    assert!(
        narrow.knee_tuck_01 >= 0.90,
        "narrow niche must fold knees, got {narrow:?}"
    );

    // Wall directly ahead (0.30 m) with open space behind -> nudge slightly back without clipping.
    let front_only = sector0_weapons::compute_prone_wall_adjustment(2.0, 0.30);
    assert!(
        front_only.push_forward_m <= -0.34,
        "front wall must nudge player back, got {front_only:?}"
    );
    assert!(front_only.knee_tuck_01 < 1e-4);
}

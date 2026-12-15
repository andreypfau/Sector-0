use sector0_medical::zones::WeaponHandlingModifiers;
use sector0_weapons::{
    PlayerStance, RecoilSolverState, ReloadKind, WeaponCatalog, WeaponClass,
};

const SHOTGUN_TEST_JSON: &str = include_str!("../../../assets/weapons/shotgun_test_profile.json");
const MAIN_CATALOG_JSON: &str = include_str!("../../../assets/weapons/weapons_catalog.json");

#[test]
fn shotgun_test_profiles_load_and_distinguish_compact_heavy_and_magfed() {
    let catalog =
        WeaponCatalog::load_from_json(SHOTGUN_TEST_JSON).expect("shotgun test catalog valid");
    assert_eq!(catalog.weapons.len(), 3);

    let compact = catalog.weapon("shotgun_compact_test").unwrap();
    let heavy = catalog.weapon("shotgun_heavy_test").unwrap();
    let magfed = catalog.weapon("shotgun_magfed_test").unwrap();

    for w in [compact, heavy, magfed] {
        assert_eq!(w.weapon_class, WeaponClass::Shotgun);
        assert!(w.visual_recoil.is_some());
    }
    assert_eq!(compact.reload_profile.kind, ReloadKind::CyclicShell);
    assert_eq!(heavy.reload_profile.kind, ReloadKind::CyclicShell);
    assert_eq!(magfed.reload_profile.kind, ReloadKind::Magazine);

    // Heavy shotgun must carry measurably more inertia, bob, landing dip, and slower transitions/equip.
    assert!(heavy.handling_feel.turn_inertia_mult > compact.handling_feel.turn_inertia_mult);
    assert!(heavy.handling_feel.pose_transition_mult < compact.handling_feel.pose_transition_mult);
    assert!(heavy.handling_feel.walk_bob_mult > compact.handling_feel.walk_bob_mult);
    assert!(heavy.handling_feel.sprint_motion_mult > compact.handling_feel.sprint_motion_mult);
    assert!(heavy.handling_feel.equip_speed_mult < compact.handling_feel.equip_speed_mult);
    assert!(heavy.handling_feel.landing_dip_mult > compact.handling_feel.landing_dip_mult);
    assert!(
        heavy.handling_feel.post_action_return_mult
            < compact.handling_feel.post_action_return_mult
    );
}

#[test]
fn shotgun_recoil_envelope_hits_timing_targets_and_decouples_hands_camera_and_model() {
    let catalog = WeaponCatalog::load_from_json(SHOTGUN_TEST_JSON).unwrap();
    let sg = catalog.weapon("shotgun_heavy_test").unwrap();
    let vr = sg.visual_recoil.unwrap();
    assert!((0.060..=0.090).contains(&vr.peak_time_s));
    assert!((0.350..=0.500).contains(&vr.main_return_s));
    assert!((0.100..=0.150).contains(&vr.residual_settle_s));
    assert!(vr.suppress_clip_recoil);

    let mut solver = RecoilSolverState::new();
    let med = WeaponHandlingModifiers::default();
    let impulse = solver.on_shot(sg, 1.0, 1.0, PlayerStance::Standing, false, &med, 0.25);

    assert!(impulse.pitch_kick_deg > 4.0, "noticeable vertical camera kick");
    assert!(
        impulse.camera_shock_roll_deg.abs() < 0.25,
        "minimal parasitic screen vibration: {}",
        impulse.camera_shock_roll_deg
    );
    assert!(solver.suppresses_clip_recoil());

    let mut peak_z = 0.0_f32;
    let mut peak_z_time = 0.0_f32;
    let mut max_hand_lag_z = 0.0_f32;
    let mut saw_residual_dip = false;
    let dt = 0.002_f32;
    for step in 1..=500 {
        solver.step(dt, false, false, false, false);
        let t = step as f32 * dt;
        if solver.spring_z_m > peak_z {
            peak_z = solver.spring_z_m;
            peak_z_time = t;
        }
        max_hand_lag_z = max_hand_lag_z.max(solver.hand_lag_delta_z_m().abs());
        if t > vr.peak_time_s + vr.main_return_s * 0.85
            && t < vr.peak_time_s + vr.main_return_s + vr.residual_settle_s * 0.85
            && solver.spring_pitch_deg < -0.1
        {
            saw_residual_dip = true;
        }
    }

    assert!(
        (0.060..=0.095).contains(&peak_z_time),
        "peak must occur in 60..90 ms window, got {peak_z_time:.4}s"
    );
    assert!(peak_z > 0.08, "pronounced model kick in frame, got {peak_z}");
    assert!(
        max_hand_lag_z > 0.015,
        "hands must visibly lag behind heavy impulse, got {max_hand_lag_z}"
    );
    assert!(saw_residual_dip, "must exhibit subtle residual inertia settle");
    assert!(solver.spring_z_m.abs() < 1e-4);
    assert!(solver.spring_pitch_deg.abs() < 1e-3);
    assert!(solver.hand_lag_delta_z_m().abs() < 1e-4);
    assert!(solver.shaped_profile.is_none());

    // Mid-recovery follow-up shot must stay continuous (zero 1-frame snap) and bounded.
    solver.on_shot(sg, 1.0, 1.0, PlayerStance::Standing, false, &med, -0.3);
    for _ in 0..80 {
        solver.step(dt, false, false, false, false);
    }
    let before_second = solver.spring_z_m;
    solver.on_shot(sg, 1.0, 1.0, PlayerStance::Standing, false, &med, 0.4);
    solver.step(dt, false, false, false, false);
    assert!(
        (solver.spring_z_m - before_second).abs() < 0.025,
        "mid-recovery follow-up shot must blend smoothly without a 1-frame snap"
    );
}

#[test]
fn existing_rifles_remain_completely_unaffected_by_shotgun_profiles() {
    let catalog = WeaponCatalog::load_from_json(MAIN_CATALOG_JSON).unwrap();
    for id in ["ak12_2023", "m4a1_block2", "svds", "awm_338", "glock17", "deagle_50"] {
        let w = catalog.weapon(id).unwrap();
        assert_ne!(w.weapon_class, WeaponClass::Shotgun);
        assert!(w.visual_recoil.is_none());
        assert_eq!(w.reload_profile.kind, ReloadKind::Magazine);
        assert_eq!(w.handling_feel.turn_inertia_mult, 1.0);
        assert_eq!(w.handling_feel.pose_transition_mult, 1.0);

        let mut solver = RecoilSolverState::new();
        solver.on_shot(
            w,
            1.0,
            1.0,
            PlayerStance::Standing,
            false,
            &WeaponHandlingModifiers::default(),
            0.1,
        );
        assert!(!solver.suppresses_clip_recoil());
        solver.step(0.03, false, false, false, false);
        assert_eq!(solver.hand_lag_delta_z_m(), 0.0);
        assert_eq!(solver.hand_lag_delta_pitch_deg(), 0.0);
    }
}

#[test]
fn invalid_shotgun_profile_parameters_fail_catalog_validation() {
    let bad = SHOTGUN_TEST_JSON.replace("\"shells_per_loop\": 1", "\"shells_per_loop\": 0");
    assert!(WeaponCatalog::load_from_json(&bad).is_err());

    let bad_peak = SHOTGUN_TEST_JSON.replace("\"peak_time_s\": 0.068", "\"peak_time_s\": 0.001");
    assert!(WeaponCatalog::load_from_json(&bad_peak).is_err());

    let bad_feel =
        SHOTGUN_TEST_JSON.replace("\"turn_inertia_mult\": 1.12", "\"turn_inertia_mult\": 0.0");
    assert!(WeaponCatalog::load_from_json(&bad_feel).is_err());
}

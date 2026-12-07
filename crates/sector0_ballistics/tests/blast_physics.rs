use sector0_ballistics::{
    CONCUSSION_MAX_OVERPRESSURE_KPA, CONCUSSION_MIN_OVERPRESSURE_KPA, SPEED_OF_SOUND_MPS,
    compute_overpressure_kpa, concussion_intensity_01, directional_factor,
    explosion_blast_max_radius_m, muzzle_blast_tnt_eq_kg, shockwave_arrival_time_s,
};

#[test]
fn overpressure_follows_hopkinson_cranz_sadovsky_and_gurney_bowen_scaling() {
    // 11.3 kg 155 mm HE (above 0.85 kg threshold -> pure Sadovsky).
    let p_12m = compute_overpressure_kpa(11.3, 12.0, 1.0);
    let p_20m = compute_overpressure_kpa(11.3, 20.0, 1.0);
    let p_45m = compute_overpressure_kpa(11.3, 45.0, 1.0);
    assert!(
        p_12m > 30.0 && p_12m < 50.0,
        "155mm HE at 12 m should be ~39.9 kPa, got {p_12m}"
    );
    assert!(p_12m > p_20m && p_20m > p_45m && p_45m > 2.8);

    // 45 kg heavy warhead exceeds 155 mm at every distance and saturates concussion at 12 m.
    let p45_12m = compute_overpressure_kpa(45.0, 12.0, 1.0);
    let p45_45m = compute_overpressure_kpa(45.0, 45.0, 1.0);
    assert!(p45_12m > p_12m * 2.0);
    assert_eq!(concussion_intensity_01(p45_12m), 1.0);
    assert!(concussion_intensity_01(p45_45m) > 0.35);

    // Continuity across small-charge Gurney-Bowen threshold (0.85 kg) and monotonicity.
    let just_below = compute_overpressure_kpa(0.849, 10.0, 1.0);
    let at_thresh = compute_overpressure_kpa(0.85, 10.0, 1.0);
    assert!(
        (just_below - at_thresh).abs() < 0.05,
        "small-charge scaling must be continuous at 0.85 kg: {just_below} vs {at_thresh}"
    );
    let small_12m = compute_overpressure_kpa(0.16, 12.0, 1.0);
    let small_20m = compute_overpressure_kpa(0.16, 20.0, 1.0);
    assert!(
        small_12m > 2.8 && small_12m < 6.0,
        "120mm muzzle blast at 12 m should be ~4 kPa, got {small_12m}"
    );
    assert!(
        small_20m < CONCUSSION_MIN_OVERPRESSURE_KPA,
        "120mm muzzle blast at 20 m should fall below concussion threshold, got {small_20m}"
    );

    // LOS occlusion attenuates linearly and zero/negative/NaN inputs return 0.0 safely.
    assert!((compute_overpressure_kpa(11.3, 20.0, 0.32) - p_20m * 0.32).abs() < 1e-4);
    assert_eq!(compute_overpressure_kpa(0.0, 10.0, 1.0), 0.0);
    assert_eq!(compute_overpressure_kpa(-5.0, 10.0, 1.0), 0.0);
    assert_eq!(compute_overpressure_kpa(f32::NAN, 10.0, 1.0), 0.0);
    assert_eq!(compute_overpressure_kpa(10.0, f32::INFINITY, 1.0), 0.0);
    assert_eq!(compute_overpressure_kpa(10.0, -1.0, 1.0), 0.0);
    assert_eq!(compute_overpressure_kpa(10.0, 10.0, 0.0), 0.0);
    assert_eq!(compute_overpressure_kpa(10.0, 10.0, f32::NAN), 0.0);

    // Distance clamp at 0.5 m avoids division-by-zero blowup at R = 0.
    let p_zero = compute_overpressure_kpa(10.0, 0.0, 1.0);
    let p_half = compute_overpressure_kpa(10.0, 0.5, 1.0);
    assert!(p_zero.is_finite() && (p_zero - p_half).abs() < 1e-4);
}

#[test]
fn muzzle_blast_tnt_eq_scales_smoothly_for_large_calibers() {
    assert_eq!(muzzle_blast_tnt_eq_kg(30.0, false), 0.0);
    assert_eq!(muzzle_blast_tnt_eq_kg(99.9, true), 0.0);
    assert_eq!(muzzle_blast_tnt_eq_kg(f32::NAN, false), 0.0);

    let c100 = muzzle_blast_tnt_eq_kg(100.0, false);
    let c120 = muzzle_blast_tnt_eq_kg(120.0, false);
    let c125 = muzzle_blast_tnt_eq_kg(125.0, false);
    let c152_brake = muzzle_blast_tnt_eq_kg(152.0, true);
    let c155_brake = muzzle_blast_tnt_eq_kg(155.0, true);
    let c155_plain = muzzle_blast_tnt_eq_kg(155.0, false);

    assert!(c100 > 0.0 && c100 < c120 && c120 < c125 && c125 < c155_plain);
    assert!(
        (0.5 * (c120 + c125) - 0.16).abs() < 0.01,
        "120/125 mm average should be ~0.16 kg, got ({c120}, {c125})"
    );
    assert!(
        (0.5 * (c152_brake + c155_brake) - 0.42).abs() < 0.015,
        "152/155 mm muzzle brake average should be ~0.42 kg, got ({c152_brake}, {c155_brake})"
    );
    assert!(c155_brake > c155_plain);
}

#[test]
fn directional_factor_arrival_time_and_concussion_intensity_match_spec() {
    // Omnidirectional explosion (directivity == 0.0) is invariant to angle.
    assert_eq!(
        directional_factor([0.0, 0.0, -1.0], [0.0, 0.0, 1.0], 0.0),
        1.0
    );
    assert_eq!(
        directional_factor([0.0, 0.0, -1.0], [0.0, 0.0, -1.0], 0.0),
        1.0
    );

    // Cannon muzzle (directivity == 0.65): strongest ahead (~1.25), medium abeam (~0.70), weakest behind (0.35).
    let ahead = directional_factor([0.0, 0.0, -1.0], [0.0, 0.0, -1.0], 0.65);
    let side = directional_factor([0.0, 0.0, -1.0], [1.0, 0.0, 0.0], 0.65);
    let behind = directional_factor([0.0, 0.0, -1.0], [0.0, 0.0, 1.0], 0.65);
    assert!(
        (ahead - 1.25).abs() < 0.02,
        "expected ~1.25 ahead, got {ahead}"
    );
    assert!(
        (side - 0.70).abs() < 0.02,
        "expected ~0.70 abeam, got {side}"
    );
    assert!(
        (behind - 0.35).abs() < 0.02,
        "expected ~0.35 behind, got {behind}"
    );

    // Backblast (directivity == 0.85): stronger forward along jet, strongly shielded in front of vehicle.
    let bb_in_cone = directional_factor([0.0, 0.0, 1.0], [0.0, 0.0, 1.0], 0.85);
    let bb_opposite = directional_factor([0.0, 0.0, 1.0], [0.0, 0.0, -1.0], 0.85);
    assert!(bb_in_cone > 1.25 && bb_opposite < 0.2);

    // Non-finite / zero vectors degrade safely to 1.0.
    assert_eq!(
        directional_factor([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 0.65),
        1.0
    );
    assert_eq!(
        directional_factor([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], 0.65),
        1.0
    );

    // Shockwave arrival delay = dist_m / 343.0.
    assert_eq!(shockwave_arrival_time_s(0.0), 0.0);
    assert_eq!(shockwave_arrival_time_s(-10.0), 0.0);
    assert_eq!(shockwave_arrival_time_s(f32::NAN), 0.0);
    assert!((shockwave_arrival_time_s(SPEED_OF_SOUND_MPS) - 1.0).abs() < 1e-6);
    assert!((shockwave_arrival_time_s(686.0) - 2.0).abs() < 1e-6);

    // Weber-Fechner concussion intensity [0, 1] across [2.8, 52.0] kPa.
    assert_eq!(concussion_intensity_01(f32::NAN), 0.0);
    assert_eq!(concussion_intensity_01(0.0), 0.0);
    assert_eq!(concussion_intensity_01(2.79), 0.0);
    assert_eq!(
        concussion_intensity_01(CONCUSSION_MIN_OVERPRESSURE_KPA),
        0.0
    );
    assert_eq!(
        concussion_intensity_01(CONCUSSION_MAX_OVERPRESSURE_KPA),
        1.0
    );
    assert_eq!(concussion_intensity_01(120.0), 1.0);
    let mid_geom = (CONCUSSION_MIN_OVERPRESSURE_KPA * CONCUSSION_MAX_OVERPRESSURE_KPA).sqrt();
    assert!(
        (concussion_intensity_01(mid_geom) - 0.5).abs() < 1e-5,
        "geometric mean of 2.8 and 52 kPa must map to 0.5"
    );

    // Broadcast radius formula matches [35, 260] m clamp.
    assert_eq!(explosion_blast_max_radius_m(0.25), 35.0);
    assert!((explosion_blast_max_radius_m(8.0) - 110.0).abs() < 1e-4);
    assert_eq!(explosion_blast_max_radius_m(500.0), 260.0);
}

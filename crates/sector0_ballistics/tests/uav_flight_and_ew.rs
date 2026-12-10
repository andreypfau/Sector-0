use glam::{DVec3, Quat, Vec3};
use sector0_ballistics::damage::{
    BlastSplashOutcome, FragmentHitParams, resolve_fragment_vehicle_hit_with_params,
    resolve_vehicle_blast_splash, resolve_vehicle_blast_splash_with_los,
};
use sector0_ballistics::ew_signal::{
    UavLinkQuery, UavLinkResult, compute_operator_signal_strength, compute_uav_link_quality,
    effective_ew_susceptibility,
};
use sector0_ballistics::quad_flight::{
    FiberSnapReason, QuadFlightMode, QuadPilotInput, QuadUavState, step_quad_uav,
};
use sector0_ballistics::uav_flight::{
    FixedWingTerminalMode, FixedWingUavState, compute_gps_cep_radius_m, step_fixed_wing_uav,
};
use sector0_ballistics::{BoneWorldTransforms, VehicleDamageState, resolve_vehicle_hit};
use sector0_data::ammo::{ShellDef, ShellKind};
use sector0_data::geo::parse_geo_json;
use sector0_data::uav::parse_uav_spec;
use sector0_data::vehicle::parse_vehicle_spec;
use sector0_protocol::messages::{ImpactKind, UavFlightPhase, UavWaypointEntry};
use sector0_radio::jamming::{JammerEmitter, compute_uav_jamming};
use sector0_radio::{EwJamMode, PlacementMode};

const SHAHED_UAV_JSON: &str = include_str!("../../../assets/uav/shahed_136/shahed_136.uav.json");
const LANCET_UAV_JSON: &str = include_str!("../../../assets/uav/lancet_3/lancet_3.uav.json");
const PUMA_UAV_JSON: &str = include_str!("../../../assets/uav/rq20_puma/rq20_puma.uav.json");
const FPV_UAV_JSON: &str = include_str!("../../../assets/uav/fpv_quad_10/fpv_quad_10.uav.json");
const MAVIC_UAV_JSON: &str = include_str!("../../../assets/uav/mavic_3t/mavic_3t.uav.json");

const ABRAMS_GEO_JSON: &str =
    include_str!("../../../assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.geo.json");
const ABRAMS_SPEC_JSON: &str =
    include_str!("../../../assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json");
const GRAD_GEO_JSON: &str = include_str!("../../../assets/vehicles/bm21_grad/bm21_grad.geo.json");
const GRAD_SPEC_JSON: &str =
    include_str!("../../../assets/vehicles/bm21_grad/bm21_grad.sector0.json");
const T55AM_GEO_JSON: &str = include_str!("../../../assets/vehicles/t55am/t55am.geo.json");
const T55AM_SPEC_JSON: &str = include_str!("../../../assets/vehicles/t55am/t55am.sector0.json");

fn segment_point_dist(a: DVec3, b: DVec3, p: DVec3) -> f64 {
    let ab = b - a;
    let len_sq = ab.length_squared();
    if len_sq <= 1e-12 {
        return a.distance(p);
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    (a + ab * t).distance(p)
}

fn shahed_warhead_shell() -> ShellDef {
    ShellDef {
        id: "shahed_136_warhead".to_owned(),
        display_name: "Shahed-136 45kg HE-Frag".to_owned(),
        kind: ShellKind::He,
        caliber_mm: 280.0,
        mass_kg: 45.0,
        muzzle_velocity_mps: 78.0,
        pen_0deg_mm: 92.0,
        pen_60deg_mm: 58.0,
        normalization_deg: 0.0,
        ricochet_start_deg: 78.0,
        ricochet_guaranteed_deg: 86.0,
        explosive_mass_kg: 45.0,
        blast_radius_m: 13.0,
        spall_cone_deg: 55.0,
        spall_rays: 0,
        drag_coeff: 0.0017,
        max_flight_time_s: 180.0,
        projectile_model_id: None,
        projectile_render_scale: 1.0,
        guidance: None,
        rocket_motor: None,
        propellant_charges: Vec::new(),
        smoke_cloud_radius_m: 0.0,
        smoke_cloud_duration_s: 0.0,
        smoke_blocks_thermal: false,
    }
}

#[test]
fn shahed_136_rato_boost_loiter_orbit_and_terminal_dive_48_deg() {
    let shahed = parse_uav_spec(SHAHED_UAV_JSON).expect("shahed spec");
    let target = DVec3::new(0.0, 0.0, -900.0);
    let mut state = FixedWingUavState::from_launch(
        &shahed,
        DVec3::new(0.0, 2.0, 0.0),
        0.0,
        18.0,
        FixedWingTerminalMode::LoiterOrbit,
        vec![UavWaypointEntry {
            x: 0.0,
            z: -400.0,
            cruise_alt_m: 120.0,
        }],
        target,
        120.0,
        120.0,
        48.0,
        77,
    );

    // 1) RatoBoost 0.45 s -> 38 +- 1 m/s and booster separation.
    assert_eq!(state.phase, UavFlightPhase::RatoBoost);
    assert!(state.rato_attached);
    let mut jettisoned = false;
    for _ in 0..9 {
        let ev = step_fixed_wing_uav(&mut state, &shahed, None, 0.0, 0.05);
        if ev.rato_jettisoned {
            jettisoned = true;
        }
        assert!(state.elevon_left_rad.is_finite() && state.elevon_right_rad.is_finite());
    }
    let exit_speed = state.vel.length();
    assert!(
        (37.0..=39.0).contains(&exit_speed),
        "RatoBoost at 0.45 s must reach 38 +- 1 m/s, got {exit_speed:.3}"
    );
    assert!(jettisoned, "RATO booster must jettison at 0.45 s");
    assert!(!state.rato_attached);
    assert_eq!(state.phase, UavFlightPhase::Climb);

    // 2) Fly through Climb -> Cruise -> LoiterOrbit around target and verify R = 120 +- 5 m.
    let mut entered_orbit = false;
    for _ in 0..900 {
        let ev = step_fixed_wing_uav(&mut state, &shahed, None, 0.0, 0.05);
        if ev.entered_orbit || state.phase == UavFlightPhase::LoiterOrbit {
            entered_orbit = true;
            break;
        }
    }
    assert!(entered_orbit, "Shahed-136 must enter LoiterOrbit");

    // Settle into orbit for 10 s, then assert radius stays in 120 +- 5 m for a full 18 s orbit.
    for _ in 0..200 {
        let _ = step_fixed_wing_uav(&mut state, &shahed, None, 0.0, 0.05);
    }
    let mut min_r = f64::INFINITY;
    let mut max_r = 0.0_f64;
    for _ in 0..360 {
        let _ = step_fixed_wing_uav(&mut state, &shahed, None, 0.0, 0.05);
        assert_eq!(state.phase, UavFlightPhase::LoiterOrbit);
        let r = (state.pos.x - target.x).hypot(state.pos.z - target.z);
        min_r = min_r.min(r);
        max_r = max_r.max(r);
        assert!(
            state.elevon_left_rad.abs() <= 22.1_f32.to_radians()
                && state.elevon_right_rad.abs() <= 22.1_f32.to_radians()
        );
    }
    assert!(
        min_r >= 115.0 && max_r <= 125.0,
        "LoiterOrbit must hold R = 120 +- 5 m, got [{min_r:.2}, {max_r:.2}]"
    );

    // 2b) Command DiveNow from LoiterOrbit with EW jamming -> GPS CEP shifts dive aim point to ~18 m.
    let mut jammed_dive = state.clone();
    jammed_dive.jammer_intensity_01 = 1.0;
    jammed_dive.command_dive_now(&shahed);
    assert_eq!(jammed_dive.phase, UavFlightPhase::TerminalDive);
    for _ in 0..240 {
        let ev = step_fixed_wing_uav(&mut jammed_dive, &shahed, None, 0.0, 0.05);
        if ev.ground_impact {
            break;
        }
    }
    let jammed_miss = (jammed_dive.pos.x - target.x).hypot(jammed_dive.pos.z - target.z);
    assert!(
        (10.0..=25.0).contains(&jammed_miss),
        "Jammed Shahed dive should miss near 18 m CEP, got {jammed_miss:.2} m"
    );

    // 3) TerminalDive 48 deg accelerates to 72..84 m/s.
    let dive_target = DVec3::new(0.0, 0.0, -500.0);
    let mut dive_state = FixedWingUavState::from_launch(
        &shahed,
        DVec3::new(0.0, 170.0, -346.9),
        0.0,
        0.0,
        FixedWingTerminalMode::DirectDive,
        Vec::new(),
        dive_target,
        120.0,
        170.0,
        48.0,
        99,
    );
    dive_state.phase = UavFlightPhase::Cruise;
    dive_state.rato_attached = false;
    dive_state.vel = DVec3::new(0.0, 0.0, -51.0);
    dive_state.pitch_rad = 0.0;

    let mut peak_dive_speed = 0.0_f64;
    let mut impacted = false;
    for _ in 0..200 {
        let ev = step_fixed_wing_uav(&mut dive_state, &shahed, None, 0.0, 0.05);
        if dive_state.phase == UavFlightPhase::TerminalDive {
            peak_dive_speed = peak_dive_speed.max(dive_state.vel.length());
        }
        if ev.ground_impact {
            impacted = true;
            break;
        }
    }
    assert!(impacted, "Shahed dive must impact target ground");
    assert!(
        (72.0..=84.0).contains(&peak_dive_speed),
        "TerminalDive 48 deg must reach 72..84 m/s, got {peak_dive_speed:.2}"
    );

    // 4) Full rail-launch DirectDive across close (240 m), medium (500 m), and tight 90-deg turn
    //    multi-waypoint routes (including duplicate trailing waypoint) must dive cleanly onto target
    //    with small ~3 m CEP scatter instead of circling forever.
    let scenarios: &[(&str, Vec<UavWaypointEntry>, DVec3)] = &[
        ("close_240m", Vec::new(), DVec3::new(0.0, 0.0, -240.0)),
        ("medium_550m", Vec::new(), DVec3::new(0.0, 0.0, -550.0)),
        ("hilltop_plus32m", Vec::new(), DVec3::new(0.0, 32.0, -440.0)),
        (
            "tight_90deg_dup_last_wp",
            vec![
                UavWaypointEntry {
                    x: 0.0,
                    z: -260.0,
                    cruise_alt_m: 70.0,
                },
                UavWaypointEntry {
                    x: 110.0,
                    z: -260.0,
                    cruise_alt_m: 70.0,
                },
            ],
            DVec3::new(110.0, 0.0, -260.0),
        ),
    ];
    for &(label, ref wps, tgt) in scenarios {
        let mut st = FixedWingUavState::from_launch(
            &shahed,
            DVec3::new(0.0, 2.0, 0.0),
            0.0,
            18.0,
            FixedWingTerminalMode::DirectDive,
            wps.clone(),
            tgt,
            120.0,
            70.0,
            48.0,
            77,
        );
        let mut hit = false;
        let mut entered_dive = false;
        for _ in 0..1600 {
            let ev = step_fixed_wing_uav(&mut st, &shahed, None, 0.0, 0.05);
            if ev.entered_dive || st.phase == UavFlightPhase::TerminalDive {
                entered_dive = true;
            }
            if ev.ground_impact || (st.phase == UavFlightPhase::TerminalDive && st.pos.y <= tgt.y) {
                hit = true;
                break;
            }
        }
        assert!(
            entered_dive && hit,
            "Shahed DirectDive scenario '{label}' must dive and impact instead of circling (phase={:?})",
            st.phase
        );
        let miss = (st.pos.x - tgt.x).hypot(st.pos.z - tgt.z);
        assert!(
            miss <= 7.5,
            "Shahed DirectDive '{label}' must hit near target (~3 m CEP), got miss={miss:.2} m"
        );
    }

    // GPS CEP drift scales cleanly from 3 m -> 18 m with jammer intensity.
    assert!((compute_gps_cep_radius_m(0.0) - 3.0).abs() < 1e-5);
    assert!((compute_gps_cep_radius_m(1.0) - 18.0).abs() < 1e-5);

    // HandLaunchClimb sanity for RQ-20 Puma.
    let puma = parse_uav_spec(PUMA_UAV_JSON).expect("puma spec");
    let mut puma_state = FixedWingUavState::from_launch(
        &puma,
        DVec3::new(0.0, 2.0, 0.0),
        0.0,
        22.0,
        FixedWingTerminalMode::LoiterOrbit,
        Vec::new(),
        DVec3::new(0.0, 0.0, -400.0),
        170.0,
        165.0,
        0.0,
        11,
    );
    assert_eq!(puma_state.phase, UavFlightPhase::HandLaunchClimb);
    assert!((puma_state.vel.length() - 11.0).abs() < 0.1);
    for _ in 0..100 {
        let _ = step_fixed_wing_uav(&mut puma_state, &puma, None, 0.0, 0.05);
    }
    assert!(puma_state.vel.length() >= 16.0);

    // BurningSpiral check when wing is destroyed: enters BurningSpiral while warhead stays armed.
    dive_state.trigger_burning_spiral(true, false, false);
    let start_y = dive_state.pos.y;
    for _ in 0..20 {
        let _ = step_fixed_wing_uav(&mut dive_state, &shahed, None, -500.0, 0.05);
    }
    assert_eq!(dive_state.phase, UavFlightPhase::BurningSpiral);
    assert!(dive_state.warhead_armed);
    assert!(dive_state.pos.y < start_y);
}

#[test]
fn lancet_3_optical_terminal_lock_hits_moving_target_under_10_mps() {
    let lancet = parse_uav_spec(LANCET_UAV_JSON).expect("lancet spec");
    let mut target_pos = DVec3::new(0.0, 0.0, -320.0);
    let target_vel = DVec3::new(10.0, 0.0, 0.0);

    let mut state = FixedWingUavState::from_launch(
        &lancet,
        DVec3::new(0.0, 150.0, -140.0),
        0.0,
        0.0,
        FixedWingTerminalMode::DirectDive,
        Vec::new(),
        target_pos,
        95.0,
        150.0,
        55.0,
        3,
    );
    state.phase = UavFlightPhase::Cruise;
    state.vel = DVec3::new(0.0, 0.0, -30.5);
    state.engage_optical_lock(target_pos);
    // Active EW jamming must NOT degrade OpticalTerminalLock guidance.
    state.jammer_intensity_01 = 1.0;

    assert_eq!(state.phase, UavFlightPhase::OpticalTerminalLock);

    let mut min_cpa_m = f64::INFINITY;
    for _ in 0..200 {
        let prev_uav = state.pos;
        let prev_tgt = target_pos;
        target_pos += target_vel * 0.05;
        state.target_pos = target_pos;
        let ev = step_fixed_wing_uav(&mut state, &lancet, Some(target_vel), 0.0, 0.05);

        // Closest approach in target-relative frame over the 0.05 s step.
        let rel_a = prev_uav - prev_tgt;
        let rel_b = state.pos - target_pos;
        min_cpa_m = min_cpa_m.min(segment_point_dist(rel_a, rel_b, DVec3::ZERO));
        if ev.ground_impact || state.pos.y <= 0.0 {
            break;
        }
    }

    assert!(
        min_cpa_m < 0.8,
        "Lancet-3 OpticalTerminalLock must hit 10 m/s moving target within < 0.8 m, got {min_cpa_m:.3} m"
    );
}

#[test]
fn fpv_quad_10_speeds_and_fiber_length_plus_sharp_bend_snap() {
    let fpv = parse_uav_spec(FPV_UAV_JSON).expect("fpv spec");
    let mavic = parse_uav_spec(MAVIC_UAV_JSON).expect("mavic spec");

    // 1) Radio FPV starts unarmed within 15 m and accelerates to 33..35 m/s once airborne.
    let mut radio = QuadUavState::from_spec(&fpv, DVec3::new(0.0, 40.0, 0.0), 0.0, false);
    assert!(!radio.warhead_armed);
    for _ in 0..160 {
        let _ = step_quad_uav(
            &mut radio,
            QuadPilotInput {
                mode: QuadFlightMode::Stabilized,
                pitch: 1.0,
                ..QuadPilotInput::default()
            },
            0.05,
        );
    }
    assert!(radio.warhead_armed);
    let radio_speed = radio.vel.length();
    assert!(
        (33.0..=35.0).contains(&radio_speed),
        "Radio FPV top speed must be 33..35 m/s, got {radio_speed:.2}"
    );

    // 2) Fiber-optic FPV accelerates to 25..27 m/s and snaps strictly at fiber_used_m >= 1800.0 m.
    let mut fiber = QuadUavState::from_spec(&fpv, DVec3::new(0.0, 40.0, 0.0), 0.0, true);
    for _ in 0..160 {
        let ev = step_quad_uav(
            &mut fiber,
            QuadPilotInput {
                mode: QuadFlightMode::Stabilized,
                pitch: 1.0,
                ..QuadPilotInput::default()
            },
            0.05,
        );
        assert!(!ev.fiber_snapped);
        assert!(!fiber.fiber_snapped);
    }
    let fiber_speed = fiber.vel.length();
    assert!(
        (25.0..=27.0).contains(&fiber_speed),
        "Fiber FPV top speed must be 25..27 m/s, got {fiber_speed:.2}"
    );

    let mut snapped_at_m = None;
    for _ in 0..1500 {
        let prev_used = fiber.fiber_used_m;
        let ev = step_quad_uav(
            &mut fiber,
            QuadPilotInput {
                mode: QuadFlightMode::Stabilized,
                pitch: 1.0,
                ..QuadPilotInput::default()
            },
            0.05,
        );
        if prev_used < 1800.0 && fiber.fiber_used_m < 1800.0 {
            assert!(
                !fiber.fiber_snapped,
                "Fiber must NOT snap before 1800.0 m (at {prev_used:.2} m)"
            );
        }
        if ev.fiber_snapped {
            assert_eq!(ev.fiber_snap_reason, Some(FiberSnapReason::MaxLength));
            snapped_at_m = Some(fiber.fiber_used_m);
            break;
        }
    }
    let snap_m = snapped_at_m.expect("Fiber must snap upon reaching 1800.0 m");
    assert!(
        snap_m >= 1800.0,
        "Fiber snap length must be >= 1800.0 m, got {snap_m:.3}"
    );

    // 3) Review Focus #4: sharp bend 170 deg @ 18 m/s snaps after 0.65 s tension warning.
    let mut bend_drone = QuadUavState::from_spec(&fpv, DVec3::new(0.0, 40.0, 0.0), 0.0, true);
    bend_drone.vel = DVec3::new(0.0, 0.0, -18.0);
    // Keep speed ~18 m/s while bending 170 deg around a corner.
    let mut warned = false;
    for tick in 0..11 {
        let ev = step_quad_uav(
            &mut bend_drone,
            QuadPilotInput {
                mode: QuadFlightMode::Stabilized,
                pitch: 0.55,
                fiber_snag_bend_deg: Some(170.0),
                ..QuadPilotInput::default()
            },
            0.05,
        );
        if ev.fiber_tension_warning {
            warned = true;
        }
        assert!(
            !bend_drone.fiber_snapped,
            "Must NOT snap before 0.60 s warning elapsed (tick {tick}, t = {:.2} s)",
            (tick + 1) as f32 * 0.05
        );
    }
    assert!(
        warned,
        "Sharp bend >= 165 deg @ > 14 m/s must emit tension warning"
    );
    // Step to 0.65 s (ticks 11 & 12).
    let mut bend_snapped = false;
    for _ in 0..3 {
        let ev = step_quad_uav(
            &mut bend_drone,
            QuadPilotInput {
                mode: QuadFlightMode::Stabilized,
                pitch: 0.55,
                fiber_snag_bend_deg: Some(170.0),
                ..QuadPilotInput::default()
            },
            0.05,
        );
        if ev.fiber_snapped {
            assert_eq!(
                ev.fiber_snap_reason,
                Some(FiberSnapReason::SharpBendTension)
            );
            bend_snapped = true;
            break;
        }
    }
    assert!(
        bend_snapped && bend_drone.fiber_snapped,
        "170 deg @ 18 m/s must snap after 0.65 s tension"
    );

    // Negative guards: < 165 deg @ 18 m/s or >= 165 deg @ <= 14 m/s must NOT snap.
    let mut sub_angle = QuadUavState::from_spec(&fpv, DVec3::new(0.0, 40.0, 0.0), 0.0, true);
    sub_angle.vel = DVec3::new(0.0, 0.0, -18.0);
    for _ in 0..20 {
        let _ = step_quad_uav(
            &mut sub_angle,
            QuadPilotInput {
                mode: QuadFlightMode::Stabilized,
                pitch: 0.55,
                fiber_snag_bend_deg: Some(150.0),
                ..QuadPilotInput::default()
            },
            0.05,
        );
    }
    assert!(!sub_angle.fiber_snapped);

    let mut sub_speed = QuadUavState::from_spec(&fpv, DVec3::new(0.0, 40.0, 0.0), 0.0, true);
    sub_speed.vel = DVec3::new(0.0, 0.0, -10.0);
    for _ in 0..20 {
        let _ = step_quad_uav(
            &mut sub_speed,
            QuadPilotInput {
                mode: QuadFlightMode::Stabilized,
                pitch: 0.25,
                fiber_snag_bend_deg: Some(170.0),
                ..QuadPilotInput::default()
            },
            0.05,
        );
    }
    assert!(!sub_speed.fiber_snapped);

    // Acro mode angular rate integration check.
    let mut acro = QuadUavState::from_spec(&fpv, DVec3::new(0.0, 40.0, 0.0), 0.0, false);
    let _ = step_quad_uav(
        &mut acro,
        QuadPilotInput {
            mode: QuadFlightMode::Acro,
            throttle: 0.8,
            pitch: 1.0,
            roll: 0.5,
            yaw: -0.5,
            ..QuadPilotInput::default()
        },
        0.05,
    );
    assert_eq!(acro.mode, QuadFlightMode::Acro);
    assert!(acro.rot != Quat::IDENTITY);

    // Mavic 3T HoverRecon & FailsafeRthOrHover check.
    let mut mav = QuadUavState::from_spec(&mavic, DVec3::new(0.0, 0.0, 0.0), 0.0, false);
    mav.pos = DVec3::new(80.0, 40.0, -80.0);
    let _ = step_quad_uav(
        &mut mav,
        QuadPilotInput {
            mode: QuadFlightMode::HoverRecon,
            link_lost: true,
            ..QuadPilotInput::default()
        },
        0.05,
    );
    assert_eq!(mav.phase, UavFlightPhase::FailsafeRthOrHover);
}

#[test]
fn ew_signal_fiber_immunity_radio_tier5_and_armor_faraday_cut() {
    let fpv = parse_uav_spec(FPV_UAV_JSON).expect("fpv spec");
    let shahed = parse_uav_spec(SHAHED_UAV_JSON).expect("shahed spec");

    assert_eq!(shahed.ew_susceptibility, 0.0);
    assert!((effective_ew_susceptibility(&shahed) - 0.45).abs() < 1e-6);

    let jammer = JammerEmitter {
        id: 1,
        team_id: 2,
        pos: DVec3::new(0.0, 2.0, 0.0),
        active: true,
        mode: EwJamMode::UavOnly,
        placement: PlacementMode::VehicleMounted,
        center_freq_khz: 58_000,
        half_bw_khz: 0,
    };

    // 1) Fiber-optic FPV at 2 m from active EW jammer -> strictly link_q == 1.0, jammer == 0.0, Tier 1.
    let j_at_2m = compute_uav_jamming(DVec3::new(2.0, 2.0, 0.0), 1, &[jammer], |_, _| 0);
    assert!(j_at_2m > 10.0);
    let fiber_res: UavLinkResult = compute_uav_link_quality(&UavLinkQuery::from_spec(
        &fpv, 1200.0, 8, true, true, false, j_at_2m,
    ));
    assert_eq!(fiber_res.link_q, 1.0);
    assert_eq!(fiber_res.jammer_intensity_01, 0.0);
    assert_eq!(fiber_res.signal_tier, 1);

    // 2) Radio FPV inside active EW jammer dome (12 m horizontal / 35 m overhead under 3x upward reach) -> link_q < 0.05 (Tier 5).
    let j_at_12m = compute_uav_jamming(DVec3::new(12.0, 2.0, 0.0), 1, &[jammer], |_, _| 0);
    let radio_res = compute_uav_link_quality(&UavLinkQuery::from_spec(
        &fpv, 500.0, 0, false, false, false, j_at_12m,
    ));
    assert!(
        radio_res.link_q < 0.05,
        "Radio FPV at 12 m from active EW jammer must have link_q < 0.05, got {}",
        radio_res.link_q
    );
    assert_eq!(radio_res.signal_tier, 5);
    let j_overhead_35m = compute_uav_jamming(DVec3::new(0.0, 37.0, 0.0), 1, &[jammer], |_, _| 0);
    let radio_overhead = compute_uav_link_quality(&UavLinkQuery::from_spec(
        &fpv,
        500.0,
        0,
        false,
        false,
        false,
        j_overhead_35m,
    ));
    assert!(
        radio_overhead.link_q < 0.05,
        "Radio FPV 35 m overhead (3x upward dome) must have link_q < 0.05, got {}",
        radio_overhead.link_q
    );

    // 3) operator_enclosed_in_armor == true cuts S_ctrl by 45% (multiplies by 0.55).
    let s_open = compute_operator_signal_strength(500.0, fpv.radio_range_m, 2, false);
    let s_enclosed = compute_operator_signal_strength(500.0, fpv.radio_range_m, 2, true);
    assert!(s_open > 0.0);
    assert!(
        (s_enclosed - 0.55 * s_open).abs() < 1e-6,
        "operator_enclosed_in_armor must cut S_ctrl by 45%: open={s_open}, enclosed={s_enclosed}"
    );
}

#[test]
fn damage_m67_ricochet_shahed_7m_vs_roof_and_open_crew() {
    let abrams_geo = parse_geo_json(ABRAMS_GEO_JSON).expect("abrams geo");
    let abrams_spec = parse_vehicle_spec(ABRAMS_SPEC_JSON).expect("abrams spec");
    let abrams_bones = BoneWorldTransforms::from_vehicle_pose(
        &abrams_geo,
        &abrams_spec,
        DVec3::ZERO,
        Quat::IDENTITY,
        0.0,
        0.0,
        0.0,
        0.0,
    );

    // 1) M67 fragment (7 mm RHA) ricochets off 85 mm Abrams front glacis with 0 crew damage.
    let mut glacis_dmg = VehicleDamageState::new(&abrams_spec);
    let glacis_hit = resolve_fragment_vehicle_hit_with_params(
        &abrams_spec,
        &mut glacis_dmg,
        &abrams_bones,
        DVec3::new(0.0, 3.0, -2.79),
        DVec3::NEG_Y,
        4.0,
        FragmentHitParams {
            mass_g: 9.0,
            speed_mps: 1250.0,
            rha_pen_mm: 7.0,
        },
        101,
    )
    .expect("M67 fragment hitting Abrams upper glacis must register");
    assert_eq!(glacis_hit.kind, ImpactKind::Ricochet);
    assert_eq!(glacis_dmg.surviving_crew_count(), 4);
    assert!(!glacis_dmg.knocked_out);

    // 2) Shahed 45 kg at 7 m breaks track and damages optics WITHOUT killing enclosed crew.
    let mut splash_dmg = VehicleDamageState::new(&abrams_spec);
    let track_before = splash_dmg.find_module("left_track").expect("track").hp;
    let optics_before = splash_dmg.find_module("gunner_optics").expect("optics").hp;
    let splash_out: BlastSplashOutcome = resolve_vehicle_blast_splash(
        &abrams_spec,
        &abrams_bones,
        &mut splash_dmg,
        DVec3::new(-7.0, 1.0, 0.0),
        45.0,
        13.0,
        65.0,
        2.4,
    );
    assert!(!splash_out.overpressure_kill);
    assert_eq!(splash_out.crew_blast_damage, 0.0);
    assert_eq!(splash_dmg.surviving_crew_count(), 4);
    assert!(!splash_dmg.knocked_out);
    assert!(
        splash_dmg.find_module("left_track").expect("track").hp < track_before,
        "Shahed 45 kg at 7 m must damage facing track"
    );
    assert!(
        splash_dmg.find_module("gunner_optics").expect("optics").hp < optics_before,
        "Shahed 45 kg at 7 m must damage optics"
    );

    // 3) Direct hit on 45 mm Abrams turret roof produces overpressure_kill.
    let mut roof_splash_dmg = VehicleDamageState::new(&abrams_spec);
    let roof_splash = resolve_vehicle_blast_splash(
        &abrams_spec,
        &abrams_bones,
        &mut roof_splash_dmg,
        DVec3::new(0.0, 2.55, -0.28),
        45.0,
        13.0,
        65.0,
        2.4,
    );
    assert!(
        roof_splash.overpressure_kill && roof_splash_dmg.knocked_out,
        "45 kg Shahed blast on 45 mm roof must produce overpressure_kill"
    );

    let mut roof_hit_dmg = VehicleDamageState::new(&abrams_spec);
    let shahed_shell = shahed_warhead_shell();
    let dive_dir = DVec3::new(
        0.0,
        -48.0_f64.to_radians().sin(),
        -48.0_f64.to_radians().cos(),
    )
    .normalize();
    let roof_target = DVec3::new(0.0, 2.38, -0.28);
    let direct_hit = resolve_vehicle_hit(
        &abrams_spec,
        &mut roof_hit_dmg,
        &abrams_bones,
        &shahed_shell,
        roof_target - dive_dir * 4.0,
        dive_dir,
        78.0,
        202,
    )
    .expect("Shahed 48 deg roof hit must register");
    assert!(
        direct_hit.overpressure_kill && roof_hit_dmg.knocked_out,
        "Direct Shahed hit on 45 mm roof must produce overpressure_kill"
    );

    // 4) Unenclosed crew (seat.is_enclosed == false) takes blast splash damage from nearby blast.
    let grad_geo = parse_geo_json(GRAD_GEO_JSON).expect("grad geo");
    let grad_spec = parse_vehicle_spec(GRAD_SPEC_JSON).expect("grad spec");
    let grad_bones = BoneWorldTransforms::from_vehicle_pose(
        &grad_geo,
        &grad_spec,
        DVec3::ZERO,
        Quat::IDENTITY,
        0.0,
        0.0,
        0.0,
        0.0,
    );
    let mut grad_dmg = VehicleDamageState::new(&grad_spec);
    let gunner_before = grad_dmg.find_module("gunner").expect("gunner").hp;
    let grad_splash = resolve_vehicle_blast_splash(
        &grad_spec,
        &grad_bones,
        &mut grad_dmg,
        DVec3::new(6.5, 1.5, 1.7),
        11.3,
        10.0,
        48.0,
        0.85,
    );
    assert!(
        grad_splash
            .exposed_seat_damage
            .iter()
            .any(|(seat_id, dmg)| seat_id == "gunner_override" && *dmg > 0.0),
        "Open seat gunner_override (is_enclosed == false) must receive blast splash damage"
    );
    assert!(
        grad_dmg.find_module("gunner").expect("gunner").hp < gunner_before,
        "Open gunner crew module must take blast damage"
    );

    // Also verify enclosed vs open seat isolation on an MBT with an open hatch seat.
    let mut open_abrams = abrams_spec.clone();
    open_abrams
        .seats
        .iter_mut()
        .find(|s| s.id == "commander_sight")
        .expect("commander_sight")
        .is_enclosed = false;
    let mut open_abrams_dmg = VehicleDamageState::new(&open_abrams);
    let cmd_before = open_abrams_dmg.find_module("commander").expect("cmd").hp;
    let drv_before = open_abrams_dmg.find_module("driver").expect("drv").hp;
    let open_out = resolve_vehicle_blast_splash(
        &open_abrams,
        &abrams_bones,
        &mut open_abrams_dmg,
        DVec3::new(6.0, 2.5, -0.5),
        45.0,
        13.0,
        65.0,
        2.4,
    );
    assert!(
        open_out
            .exposed_seat_damage
            .iter()
            .any(|(seat_id, dmg)| seat_id == "commander_sight" && *dmg > 0.0)
    );
    assert!(!open_out.overpressure_kill);
    assert!(open_abrams_dmg.find_module("commander").expect("cmd").hp < cmd_before);
    assert_eq!(
        open_abrams_dmg.find_module("driver").expect("drv").hp,
        drv_before
    );

    // 5) Fragment with 16 mm RHA pen penetrates thin 6 mm Grad cab armor (from driver's left side).
    let mut frag_grad_dmg = VehicleDamageState::new(&grad_spec);
    let driver_before = frag_grad_dmg.find_module("driver").expect("driver").hp;
    let cab_driver = grad_spec.find_module("driver").expect("driver");
    let driver_world = abrams_bones_point(&grad_bones, &cab_driver.parent_bone, cab_driver.center);
    let cab_frag = resolve_fragment_vehicle_hit_with_params(
        &grad_spec,
        &mut frag_grad_dmg,
        &grad_bones,
        DVec3::new(driver_world.x - 3.0, driver_world.y, driver_world.z),
        DVec3::X,
        5.0,
        FragmentHitParams {
            mass_g: 20.0,
            speed_mps: 1150.0,
            rha_pen_mm: 16.0,
        },
        303,
    )
    .expect("fragment hitting Grad cab must register");
    assert_eq!(cab_frag.kind, ImpactKind::Penetration);
    assert!(frag_grad_dmg.find_module("driver").expect("driver").hp < driver_before);
}

#[test]
fn t55am_skirt_plus_hull_stops_m67_fragment_before_crew_and_interior() {
    let t55_geo = parse_geo_json(T55AM_GEO_JSON).expect("t55 geo");
    let t55_spec = parse_vehicle_spec(T55AM_SPEC_JSON).expect("t55 spec");
    let t55_bones = BoneWorldTransforms::from_vehicle_pose(
        &t55_geo,
        &t55_spec,
        DVec3::ZERO,
        Quat::IDENTITY,
        0.0,
        0.0,
        0.0,
        0.0,
    );
    let driver_def = t55_spec.find_module("driver").expect("driver");
    let driver_world = abrams_bones_point(&t55_bones, &driver_def.parent_bone, driver_def.center);

    let m67 = FragmentHitParams {
        mass_g: 9.0,
        speed_mps: 1250.0,
        rha_pen_mm: 7.0,
    };

    // Pass horizontally through `hull_skirt_rubber_left` (4.2 mm eff KE, just above left_track at y = 1.082 m)
    // straight toward `hull_side_left` (80 mm RHA) + `driver`: 80 mm RHA stops the 7 mm fragment cleanly.
    let mut above_track_dmg = VehicleDamageState::new(&t55_spec);
    let hit = resolve_fragment_vehicle_hit_with_params(
        &t55_spec,
        &mut above_track_dmg,
        &t55_bones,
        DVec3::new(driver_world.x - 3.0, 1.082, driver_world.z),
        DVec3::X,
        6.0,
        m67,
        501,
    )
    .expect("M67 fragment hitting T-55AM skirt+hull must register");
    assert_eq!(
        hit.kind,
        ImpactKind::Ricochet,
        "M67 7 mm fragment piercing rubber skirt must ricochet off 80 mm hull_side_left"
    );
    assert_eq!(above_track_dmg.surviving_crew_count(), 4);
    assert!(!above_track_dmg.knocked_out);
    for m in &above_track_dmg.modules {
        assert_eq!(
            m.hp, m.max_hp,
            "No module ({}) may take damage behind T-55AM 80 mm hull wall",
            m.id
        );
    }

    // Even at `driver_world.y` (`0.8125 m`, passing skirt -> track -> 80 mm hull wall), crew & interior stay untouched.
    let mut track_lvl_dmg = VehicleDamageState::new(&t55_spec);
    let _ = resolve_fragment_vehicle_hit_with_params(
        &t55_spec,
        &mut track_lvl_dmg,
        &t55_bones,
        DVec3::new(driver_world.x - 3.0, driver_world.y, driver_world.z),
        DVec3::X,
        6.0,
        m67,
        502,
    )
    .expect("fragment hitting T-55AM side must register");
    assert_eq!(track_lvl_dmg.surviving_crew_count(), 4);
    assert!(!track_lvl_dmg.knocked_out);
    assert_eq!(
        track_lvl_dmg.find_module("driver").expect("driver").hp,
        track_lvl_dmg.find_module("driver").expect("driver").max_hp
    );
}

#[test]
fn blast_splash_overpressure_requires_armor_los_and_unoccluded_voxel_los() {
    let abrams_geo = parse_geo_json(ABRAMS_GEO_JSON).expect("abrams geo");
    let abrams_spec = parse_vehicle_spec(ABRAMS_SPEC_JSON).expect("abrams spec");
    let abrams_bones = BoneWorldTransforms::from_vehicle_pose(
        &abrams_geo,
        &abrams_spec,
        DVec3::ZERO,
        Quat::IDENTITY,
        0.0,
        0.0,
        0.0,
        0.0,
    );

    // (a1) 45 kg blast ~1.8..2.0 m in front of thick composite turret cheek (within 2.4 m of 45 mm roof / 32 mm belly
    // in raw distance, but occluded by thick turret_cheek / hull_glacis armor) must NOT overpressure-kill.
    for z in [-4.10_f64, -3.90_f64] {
        let mut front_dmg = VehicleDamageState::new(&abrams_spec);
        let front_out = resolve_vehicle_blast_splash(
            &abrams_spec,
            &abrams_bones,
            &mut front_dmg,
            DVec3::new(-1.05, 2.05, z),
            45.0,
            13.0,
            65.0,
            2.4,
        );
        assert!(
            !front_out.overpressure_kill && !front_dmg.knocked_out,
            "Blast in front of thick Abrams cheek (z={z}) must NOT overpressure-kill through cheek/glacis"
        );
        assert_eq!(front_dmg.surviving_crew_count(), 4);
    }

    // (a2) 45 kg blast outside Abrams hull_skirt_era + 80 mm hull_side must NOT overpressure-kill.
    for x in [-3.84_f64, -2.90_f64] {
        let mut side_dmg = VehicleDamageState::new(&abrams_spec);
        let side_out = resolve_vehicle_blast_splash(
            &abrams_spec,
            &abrams_bones,
            &mut side_dmg,
            DVec3::new(x, 1.25, 0.0),
            45.0,
            13.0,
            65.0,
            2.4,
        );
        assert!(
            !side_out.overpressure_kill && !side_dmg.knocked_out,
            "Side blast outside Abrams ERA/side hull (x={x}) must NOT overpressure-kill"
        );
        assert_eq!(side_dmg.surviving_crew_count(), 4);
    }

    // (b) 45 kg blast within 2.0 m of roof behind a solid voxel wall (los_mult = 0.1 or 0.3) must NOT overpressure-kill.
    for los in [0.1_f32, 0.3_f32] {
        let mut wall_dmg = VehicleDamageState::new(&abrams_spec);
        let wall_out = resolve_vehicle_blast_splash_with_los(
            &abrams_spec,
            &abrams_bones,
            &mut wall_dmg,
            DVec3::new(0.0, 2.55, -0.28),
            45.0,
            13.0,
            65.0,
            2.4,
            los,
        );
        assert!(
            !wall_out.overpressure_kill && !wall_dmg.knocked_out,
            "Blast behind solid voxel wall (los_mult={los}) must NOT overpressure-kill"
        );
        assert_eq!(wall_dmg.surviving_crew_count(), 4);
    }

    // (c) Direct unoccluded roof hit (los_mult = 1.0) still triggers overpressure_kill.
    let mut clear_dmg = VehicleDamageState::new(&abrams_spec);
    let clear_out = resolve_vehicle_blast_splash_with_los(
        &abrams_spec,
        &abrams_bones,
        &mut clear_dmg,
        DVec3::new(0.0, 2.55, -0.28),
        45.0,
        13.0,
        65.0,
        2.4,
        1.0,
    );
    assert!(
        clear_out.overpressure_kill && clear_dmg.knocked_out,
        "Direct unoccluded roof hit (los_mult=1.0) must still trigger overpressure_kill"
    );
}

fn abrams_bones_point(bones: &BoneWorldTransforms, bone: &str, center: [f32; 3]) -> DVec3 {
    bones
        .get(bone)
        .expect("bone")
        .transform_point3(Vec3::from_array(center))
        .as_dvec3()
}

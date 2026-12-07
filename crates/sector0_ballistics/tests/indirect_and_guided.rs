use glam::DVec3;
use sector0_ballistics::{
    ActiveGuidance, CANONICAL_DT_S, GuidanceFlightPhase, IndirectArc, IndirectRejectReason,
    IndirectSolveInput, ProjectileState, aim_dir_from_yaw_pitch, plan_mrsi_sequence,
    simulate_ballistic_2d, solve_indirect_ballistics, step_guided_projectile, step_projectile,
};
use sector0_data::ammo::ShellDef;
use sector0_data::vehicle::{VehicleSpec, parse_vehicle_spec};

const PZH_2000_JSON: &str = include_str!("../../../assets/vehicles/pzh_2000/pzh_2000.sector0.json");
const MSTA_S_JSON: &str =
    include_str!("../../../assets/vehicles/msta_s_2s19m2/msta_s_2s19m2.sector0.json");
const BM21_GRAD_JSON: &str =
    include_str!("../../../assets/vehicles/bm21_grad/bm21_grad.sector0.json");
const M142_HIMARS_JSON: &str =
    include_str!("../../../assets/vehicles/m142_himars/m142_himars.sector0.json");

fn load_spec(json: &str) -> VehicleSpec {
    parse_vehicle_spec(json).expect("vehicle spec json should parse")
}

fn launch_speed_for_charge(shell: &ShellDef, charge_idx: u8) -> f32 {
    if let Some(charge) = shell.propellant_charges.get(usize::from(charge_idx)) {
        charge.muzzle_velocity_mps
    } else if let Some(motor) = shell.rocket_motor.as_ref() {
        motor.exit_velocity_mps
    } else {
        shell.muzzle_velocity_mps
    }
}

struct ReplayImpact {
    pos: DVec3,
    flight_time_s: f32,
    impact_angle_deg: f32,
    saw_boost: bool,
    saw_midcourse: bool,
    saw_terminal: bool,
    peak_speed_mps: f64,
}

fn replay_3d_to_plane(
    mut proj: ProjectileState,
    target_y: f64,
    max_time_s: f32,
    mut laser_spot_fn: impl FnMut(f32) -> Option<DVec3>,
) -> Option<ReplayImpact> {
    let dt = CANONICAL_DT_S;
    let max_steps = (max_time_s / dt).ceil() as usize + 10;
    let mut saw_boost = false;
    let mut saw_midcourse = false;
    let mut saw_terminal = false;
    let mut peak_speed_mps = proj.vel.length();

    for _ in 0..max_steps {
        if let Some(g) = proj.guidance {
            match g.phase {
                GuidanceFlightPhase::Boost => saw_boost = true,
                GuidanceFlightPhase::Midcourse => saw_midcourse = true,
                GuidanceFlightPhase::TerminalDive => saw_terminal = true,
            }
        }
        let t_prev = proj.age_s;
        let spot = laser_spot_fn(proj.age_s);
        let (prev, cur) = step_guided_projectile(&mut proj, dt, spot);
        assert!(cur.is_finite() && proj.vel.is_finite());
        peak_speed_mps = peak_speed_mps.max(proj.vel.length());
        if let Some(g) = proj.guidance {
            match g.phase {
                GuidanceFlightPhase::Boost => saw_boost = true,
                GuidanceFlightPhase::Midcourse => saw_midcourse = true,
                GuidanceFlightPhase::TerminalDive => saw_terminal = true,
            }
        }

        if proj.vel.y <= 0.0 && prev.y >= target_y && cur.y <= target_y && prev.y > cur.y {
            let alpha = ((prev.y - target_y) / (prev.y - cur.y)).clamp(0.0, 1.0);
            let hit = prev.lerp(cur, alpha);
            let horiz_speed = proj.vel.x.hypot(proj.vel.z);
            let impact_angle_deg = (-proj.vel.y).atan2(horiz_speed.max(1e-9)).to_degrees() as f32;
            return Some(ReplayImpact {
                pos: hit,
                flight_time_s: t_prev + alpha as f32 * dt,
                impact_angle_deg,
                saw_boost,
                saw_midcourse,
                saw_terminal,
                peak_speed_mps,
            });
        }
    }
    None
}

fn spawn_ballistic_projectile(
    origin: DVec3,
    world_yaw_rad: f32,
    pitch_rad: f32,
    shell: &ShellDef,
    charge_idx: u8,
) -> ProjectileState {
    let dir = aim_dir_from_yaw_pitch(world_yaw_rad, pitch_rad);
    let v0 = launch_speed_for_charge(shell, charge_idx);
    let mut proj = ProjectileState::new(origin, dir * f64::from(v0), shell.drag_coeff);
    if let Some(motor) = sector0_ballistics::indirect_solver::scaled_rocket_motor(shell, v0) {
        proj = proj.with_rocket_motor(motor.burn_time_s, motor.thrust_accel_mps2);
    }
    proj
}

fn base_input(origin: DVec3, target: DVec3, arc: IndirectArc) -> IndirectSolveInput {
    IndirectSolveInput {
        origin,
        target,
        hull_yaw_rad: 0.0,
        arc,
        charge_index: None,
        is_deployed: true,
        jack_disabled: false,
        fcc_disabled: false,
        aim_bloom: 1.0,
    }
}

#[test]
fn unguided_solver_and_3d_replay_accuracy_across_ranges_and_elevations() {
    let pzh = load_spec(PZH_2000_JSON);
    let l15 = pzh.find_shell("l15a2_155_he").expect("l15a2_155_he");
    let msta = load_spec(MSTA_S_JSON);
    let of45 = msta.find_shell("3of45_152_he").expect("3of45_152_he");
    let grad = load_spec(BM21_GRAD_JSON);
    let rocket = grad
        .find_shell("9m22u_122_rocket")
        .expect("9m22u_122_rocket");

    let cases: Vec<(
        &str,
        &VehicleSpec,
        &ShellDef,
        DVec3,
        DVec3,
        IndirectArc,
        f32,
    )> = vec![
        (
            "pzh 150m low",
            &pzh,
            l15,
            DVec3::new(10.0, 64.0, 20.0),
            DVec3::new(10.0, 64.0, -130.0),
            IndirectArc::Low,
            0.0,
        ),
        (
            "pzh 600m low diag",
            &pzh,
            l15,
            DVec3::new(0.0, 64.0, 0.0),
            DVec3::new(360.0, 64.0, -480.0),
            IndirectArc::Low,
            0.5,
        ),
        (
            "pzh 800m high",
            &pzh,
            l15,
            DVec3::new(0.0, 64.0, 0.0),
            DVec3::new(0.0, 64.0, -800.0),
            IndirectArc::High,
            0.0,
        ),
        (
            "pzh 1350m low",
            &pzh,
            l15,
            DVec3::new(0.0, 64.0, 0.0),
            DVec3::new(-400.0, 64.0, -1289.3797),
            IndirectArc::Low,
            -0.3,
        ),
        (
            "pzh 600m elevated +20m",
            &pzh,
            l15,
            DVec3::new(0.0, 64.0, 0.0),
            DVec3::new(0.0, 84.0, -600.0),
            IndirectArc::Low,
            0.0,
        ),
        (
            "pzh 600m depressed -20m",
            &pzh,
            l15,
            DVec3::new(0.0, 84.0, 0.0),
            DVec3::new(0.0, 64.0, -600.0),
            IndirectArc::Low,
            0.0,
        ),
        (
            "msta 800m high depressed -20m",
            &msta,
            of45,
            DVec3::new(0.0, 84.0, 0.0),
            DVec3::new(200.0, 64.0, -774.5967),
            IndirectArc::High,
            0.25,
        ),
        (
            "grad 600m rocket motor",
            &grad,
            rocket,
            DVec3::new(0.0, 64.0, 0.0),
            DVec3::new(300.0, 64.0, -519.6152),
            IndirectArc::Low,
            0.0,
        ),
        (
            "grad 900m rocket elevated +20m",
            &grad,
            rocket,
            DVec3::new(0.0, 64.0, 0.0),
            DVec3::new(-450.0, 84.0, -779.4229),
            IndirectArc::Low,
            0.0,
        ),
    ];

    for (label, spec, shell, origin, target, arc, hull_yaw) in cases {
        let mut input = base_input(origin, target, arc);
        input.hull_yaw_rad = hull_yaw;
        let sol = solve_indirect_ballistics(spec, shell, &input, |_, _| None);
        assert!(
            sol.feasible && sol.reject_reason == IndirectRejectReason::None,
            "{label}: expected feasible solution, got {sol:?}"
        );

        let proj = spawn_ballistic_projectile(
            origin,
            sol.target_world_yaw_rad,
            sol.target_pitch_rad,
            shell,
            sol.resolved_charge,
        );
        let impact = replay_3d_to_plane(proj, target.y, shell.max_flight_time_s, |_| None)
            .unwrap_or_else(|| panic!("{label}: 3D replay never reached target_y"));
        let err_m = (impact.pos - target).length();
        assert!(
            err_m < 1.5,
            "{label}: 3D replay miss {err_m:.3} m (solved pitch={:.2} deg, chg={}, t_sol={:.2}s, t_rep={:.2}s)",
            sol.target_pitch_rad.to_degrees(),
            sol.resolved_charge,
            sol.flight_time_s,
            impact.flight_time_s
        );
        assert!(
            (impact.flight_time_s - sol.flight_time_s).abs() < 0.15,
            "{label}: flight time mismatch sol={:.3}s rep={:.3}s",
            sol.flight_time_s,
            impact.flight_time_s
        );
    }
}

#[test]
fn pzh_2000_mrsi_schedules_three_rounds_with_simultaneous_3d_impact() {
    let pzh = load_spec(PZH_2000_JSON);
    let l15 = pzh.find_shell("l15a2_155_he").expect("l15a2_155_he");
    let msta = load_spec(MSTA_S_JSON);
    let of45 = msta.find_shell("3of45_152_he").expect("3of45_152_he");

    let origin = DVec3::new(0.0, 64.0, 0.0);
    let target = DVec3::new(0.0, 64.0, -800.0);
    let input = base_input(origin, target, IndirectArc::High);

    // Non-MRSI SPG must produce an empty schedule.
    assert!(plan_mrsi_sequence(&msta, of45, &input, 3, |_, _| None).is_empty());

    let plan = plan_mrsi_sequence(&pzh, l15, &input, 3, |_, _| None);
    assert_eq!(
        plan.len(),
        3,
        "expected 3-round MRSI sequence at 800m for PzH 2000, got {plan:?}"
    );
    assert!(
        plan[0].fire_delay_s.abs() < 1e-4,
        "first MRSI round should fire immediately"
    );
    assert!(plan[1].fire_delay_s > plan[0].fire_delay_s);
    assert!(plan[2].fire_delay_s > plan[1].fire_delay_s);

    let world_yaw = (-(target.x - origin.x)).atan2(-(target.z - origin.z)) as f32;
    let mut impact_times = Vec::new();
    for shot in &plan {
        let proj =
            spawn_ballistic_projectile(origin, world_yaw, shot.pitch_rad, l15, shot.charge_idx);
        let impact = replay_3d_to_plane(proj, target.y, l15.max_flight_time_s, |_| None)
            .expect("MRSI round should land");
        let miss = (impact.pos - target).length();
        assert!(
            miss < 1.5,
            "MRSI shot chg={} arc={:?} missed by {miss:.3}m",
            shot.charge_idx,
            shot.arc
        );
        impact_times.push(shot.fire_delay_s + impact.flight_time_s);
    }

    let min_t = impact_times.iter().copied().fold(f32::INFINITY, f32::min);
    let max_t = impact_times
        .iter()
        .copied()
        .fold(f32::NEG_INFINITY, f32::max);
    let spread = max_t - min_t;
    assert!(
        spread <= 0.35,
        "expected all 3 MRSI rounds to impact within <= 0.35s, got spread={spread:.3}s ({impact_times:?})"
    );
}

#[test]
fn solver_rejects_cab_hazard_yaw_limit_obstacle_undeployed_and_fcc_disabled() {
    let grad = load_spec(BM21_GRAD_JSON);
    let rocket = grad
        .find_shell("9m22u_122_rocket")
        .expect("9m22u_122_rocket");
    let himars = load_spec(M142_HIMARS_JSON);
    let gmlrs = himars.find_shell("m31_227_gmlrs").expect("m31_227_gmlrs");
    let pzh = load_spec(PZH_2000_JSON);
    let l15 = pzh.find_shell("l15a2_155_he").expect("l15a2_155_he");

    let origin = DVec3::new(0.0, 64.0, 0.0);

    // 1. NotDeployed on HIMARS (can_fire_undeployed == false).
    let mut undeployed = base_input(origin, DVec3::new(600.0, 64.0, -1000.0), IndirectArc::Low);
    undeployed.is_deployed = false;
    let res = solve_indirect_ballistics(&himars, gmlrs, &undeployed, |_, _| None);
    assert!(!res.feasible);
    assert_eq!(res.reject_reason, IndirectRejectReason::NotDeployed);

    // 2. FccDisabled on PzH 2000.
    let mut no_fcc = base_input(origin, DVec3::new(0.0, 64.0, -600.0), IndirectArc::Low);
    no_fcc.fcc_disabled = true;
    let res = solve_indirect_ballistics(&pzh, l15, &no_fcc, |_, _| None);
    assert!(!res.feasible);
    assert_eq!(res.reject_reason, IndirectRejectReason::FccDisabled);

    // 3. YawLimit on BM-21 Grad (limits +/-102 deg) firing rearward (+Z = 180 deg).
    let rear_input = base_input(origin, DVec3::new(50.0, 64.0, 500.0), IndirectArc::Low);
    let res = solve_indirect_ballistics(&grad, rocket, &rear_input, |_, _| None);
    assert!(!res.feasible);
    assert_eq!(res.reject_reason, IndirectRejectReason::YawLimit);

    // 4. CabHazard on BM-21 Grad firing straight over cab (|yaw| < 22 deg, pitch < 14 deg at 200m).
    let cab_input = base_input(origin, DVec3::new(0.0, 64.0, -200.0), IndirectArc::Low);
    let res = solve_indirect_ballistics(&grad, rocket, &cab_input, |_, _| None);
    assert!(!res.feasible);
    assert_eq!(res.reject_reason, IndirectRejectReason::CabHazard);

    // Rotating the target 45 deg off the cab clears the cab exclusion zone.
    let side_input = base_input(origin, DVec3::new(141.42, 64.0, -141.42), IndirectArc::Low);
    let res = solve_indirect_ballistics(&grad, rocket, &side_input, |_, _| None);
    assert!(
        res.feasible && res.reject_reason == IndirectRejectReason::None,
        "45 deg off-cab Grad shot should be feasible, got {res:?}"
    );

    // 5. Low->High auto-fallback clears a 66m wall on PzH 2000, while an impassable wall or
    //    low-angle-only vehicle (BM-21 Grad) returns ObstacleBlocked with exact hit point.
    let low_wall_input = base_input(origin, DVec3::new(0.0, 64.0, -800.0), IndirectArc::Low);
    let expected_wall_hit = DVec3::new(0.0, 74.0, -100.0);
    let wall_check = |top_y: f64| {
        move |a: DVec3, b: DVec3| {
            if (a.z >= -100.0 && b.z <= -100.0) || (b.z >= -100.0 && a.z <= -100.0) {
                let t = ((-100.0 - a.z) / (b.z - a.z)).clamp(0.0, 1.0);
                let y_at_wall = a.y + t * (b.y - a.y);
                if y_at_wall <= top_y {
                    return Some(expected_wall_hit);
                }
            }
            None
        }
    };

    // Low-arc request on high-angle-capable PzH 2000 auto-switches to High arc over y <= 130 m.
    let auto_high = solve_indirect_ballistics(&pzh, l15, &low_wall_input, wall_check(130.0));
    assert!(
        auto_high.feasible && auto_high.obstacle_hit.is_none(),
        "Low->High auto-fallback should clear 66m wall on PzH 2000, got {auto_high:?}"
    );
    assert!(
        auto_high.target_pitch_rad > 45.0_f32.to_radians(),
        "auto-fallback should use High arc, got {:.1} deg",
        auto_high.target_pitch_rad.to_degrees()
    );

    // Explicit High arc also sails cleanly over y = 130 m.
    let mut high_wall_input = low_wall_input.clone();
    high_wall_input.arc = IndirectArc::High;
    let cleared = solve_indirect_ballistics(&pzh, l15, &high_wall_input, wall_check(130.0));
    assert!(
        cleared.feasible && cleared.obstacle_hit.is_none(),
        "High arc should clear 66m tall wall at 100m, got {cleared:?}"
    );

    // Impassable wall (blocks both Low and High arcs) returns ObstacleBlocked with exact hit point.
    let blocked = solve_indirect_ballistics(&pzh, l15, &low_wall_input, wall_check(1000.0));
    assert!(!blocked.feasible);
    assert_eq!(blocked.reject_reason, IndirectRejectReason::ObstacleBlocked);
    assert_eq!(blocked.obstacle_hit, Some(expected_wall_hit));

    // Low-angle-only MLRS variant (allow_high_angle = false) also returns ObstacleBlocked on y <= 130 m.
    let mut grad_low_only = grad.clone();
    if let Some(ind) = grad_low_only.indirect_fire.as_mut() {
        ind.allow_high_angle = false;
    }
    let blocked_grad =
        solve_indirect_ballistics(&grad_low_only, rocket, &low_wall_input, wall_check(130.0));
    assert!(!blocked_grad.feasible);
    assert_eq!(
        blocked_grad.reject_reason,
        IndirectRejectReason::ObstacleBlocked
    );
    assert_eq!(blocked_grad.obstacle_hit, Some(expected_wall_hit));

    // 6. OutOfRange & TooClose.
    let far = base_input(origin, DVec3::new(0.0, 64.0, -5000.0), IndirectArc::Low);
    assert_eq!(
        solve_indirect_ballistics(&pzh, l15, &far, |_, _| None).reject_reason,
        IndirectRejectReason::OutOfRange
    );
    let mut close_high = base_input(origin, DVec3::new(0.0, 64.0, -400.0), IndirectArc::High);
    close_high.charge_index = Some(2);
    assert_eq!(
        solve_indirect_ballistics(&pzh, l15, &close_high, |_, _| None).reject_reason,
        IndirectRejectReason::TooClose
    );
}

#[test]
fn mlrs_high_arc_covers_all_combat_ranges_without_dead_zones_and_low_arc_prefers_full_boost() {
    let himars = load_spec(M142_HIMARS_JSON);
    let gmlrs = himars.find_shell("m31_227_gmlrs").expect("m31_227_gmlrs");
    let grad = load_spec(BM21_GRAD_JSON);
    let rocket = grad
        .find_shell("9m22u_122_rocket")
        .expect("9m22u_122_rocket");
    let origin = DVec3::new(0.0, 64.0, 0.0);

    // HIMARS High Arc must solve cleanly across short, medium, and long ranges with zero dead zones.
    for step in 0..=48 {
        let range_m = 100.0 + step as f64 * 40.0; // 100 m .. 2020 m
        let target = DVec3::new(0.0, 64.0, -range_m);
        let sol = solve_indirect_ballistics(
            &himars,
            gmlrs,
            &base_input(origin, target, IndirectArc::High),
            |_, _| None,
        );
        assert!(
            sol.feasible && sol.target_pitch_rad > 45.0_f32.to_radians(),
            "HIMARS High arc at {range_m} m must solve steep lofted arc, got {sol:?}"
        );
    }

    // BM-21 Grad High Arc must solve cleanly across short, medium, and long ranges with zero dead zones.
    for step in 0..=23 {
        let range_m = 90.0 + step as f64 * 40.0; // 90 m .. 1010 m
        let target = DVec3::new(0.0, 64.0, -range_m);
        let sol = solve_indirect_ballistics(
            &grad,
            rocket,
            &base_input(origin, target, IndirectArc::High),
            |_, _| None,
        );
        assert!(
            sol.feasible && sol.target_pitch_rad > 42.0_f32.to_radians(),
            "Grad High arc at {range_m} m must solve steep lofted arc, got {sol:?}"
        );
    }

    // 3D replay parity check on a mid-range lofted High-Arc shot for both HIMARS (320 m) and Grad (300 m).
    for (label, spec, shell, range_m) in [
        ("HIMARS High 320m", &himars, gmlrs, 320.0_f64),
        ("Grad High 300m", &grad, rocket, 300.0_f64),
    ] {
        let target = DVec3::new(0.0, 64.0, -range_m);
        let sol = solve_indirect_ballistics(
            spec,
            shell,
            &base_input(origin, target, IndirectArc::High),
            |_, _| None,
        );
        assert!(sol.feasible, "{label} should solve");
        let proj = spawn_ballistic_projectile(
            origin,
            sol.target_world_yaw_rad,
            sol.target_pitch_rad,
            shell,
            sol.resolved_charge,
        );
        let impact = replay_3d_to_plane(proj, target.y, shell.max_flight_time_s, |_| None)
            .unwrap_or_else(|| panic!("{label}: 3D replay never reached ground"));
        let miss = (impact.pos - target).length();
        assert!(miss < 2.0, "{label}: 3D replay missed by {miss:.2} m");
    }

    // Low Arc on MLRS uses full-boost stage (last index = 3) at normal off-cab ranges.
    let low_himars = solve_indirect_ballistics(
        &himars,
        gmlrs,
        &base_input(origin, DVec3::new(424.26, 64.0, -424.26), IndirectArc::Low),
        |_, _| None,
    );
    assert!(
        low_himars.feasible,
        "off-cab HIMARS Low arc should solve, got {low_himars:?}"
    );
    assert_eq!(
        low_himars.resolved_charge, 3,
        "HIMARS Low arc should use full boost (index 3)"
    );

    let low_grad = solve_indirect_ballistics(
        &grad,
        rocket,
        &base_input(origin, DVec3::new(353.55, 64.0, -353.55), IndirectArc::Low),
        |_, _| None,
    );
    assert!(
        low_grad.feasible,
        "off-cab Grad Low arc should solve, got {low_grad:?}"
    );
    assert_eq!(
        low_grad.resolved_charge, 3,
        "Grad Low arc should use full boost (index 3)"
    );
}

#[test]
fn dispersion_ellipse_scales_with_undeployed_jack_disabled_and_bloom() {
    let msta = load_spec(MSTA_S_JSON);
    let of45 = msta.find_shell("3of45_152_he").expect("3of45_152_he");
    let origin = DVec3::new(0.0, 64.0, 0.0);
    let target = DVec3::new(0.0, 64.0, -700.0);

    let baseline = solve_indirect_ballistics(
        &msta,
        of45,
        &base_input(origin, target, IndirectArc::Low),
        |_, _| None,
    );
    assert!(baseline.feasible);
    assert!(baseline.disp_long_m > 0.0 && baseline.disp_lat_m > 0.0);

    let mut undeployed = base_input(origin, target, IndirectArc::Low);
    undeployed.is_deployed = false;
    let res_undep = solve_indirect_ballistics(&msta, of45, &undeployed, |_, _| None);
    assert!((res_undep.disp_lat_m / baseline.disp_lat_m - 1.60).abs() < 0.02);

    let mut jack_bad = base_input(origin, target, IndirectArc::Low);
    jack_bad.jack_disabled = true;
    let res_jack = solve_indirect_ballistics(&msta, of45, &jack_bad, |_, _| None);
    assert!((res_jack.disp_long_m / baseline.disp_long_m - 1.80).abs() < 0.02);

    let mut bloomed = base_input(origin, target, IndirectArc::Low);
    bloomed.aim_bloom = 2.5;
    let res_bloom = solve_indirect_ballistics(&msta, of45, &bloomed, |_, _| None);
    assert!((res_bloom.disp_lat_m / baseline.disp_lat_m - 2.5).abs() < 0.02);
}

#[test]
fn guided_excalibur_gps_terminal_dive_hits_steeply_within_cep() {
    let pzh = load_spec(PZH_2000_JSON);
    let excal = pzh
        .find_shell("m982_excalibur_155")
        .expect("m982_excalibur_155");
    let gdef = excal.guidance.as_ref().expect("excalibur guidance def");

    let origin = DVec3::new(0.0, 64.0, 0.0);
    for (range_m, cep_bias) in [
        (800.0_f64, DVec3::new(1.2, 0.0, -0.8)),
        (1450.0_f64, DVec3::new(-1.0, 0.0, 1.0)),
    ] {
        let target = DVec3::new(0.0, 64.0, -range_m);
        let sol = solve_indirect_ballistics(
            &pzh,
            excal,
            &base_input(origin, target, IndirectArc::High),
            |_, _| None,
        );
        assert!(sol.feasible, "Excalibur at {range_m}m should be feasible");

        // Perturb initial launch yaw by +1.5 deg to prove active guidance corrects launch dispersion.
        let proj = spawn_ballistic_projectile(
            origin,
            sol.target_world_yaw_rad + 1.5_f32.to_radians(),
            sol.target_pitch_rad,
            excal,
            sol.resolved_charge,
        )
        .with_guidance(ActiveGuidance {
            mode: gdef.mode,
            target_pos: target,
            cep_bias,
            nav_constant: gdef.nav_constant,
            max_lat_accel_mps2: gdef.max_lat_accel_mps2,
            midcourse_lat_accel_mps2: gdef.midcourse_lat_accel_mps2,
            terminal_dive_angle_deg: gdef.terminal_dive_angle_deg,
            terminal_gate_height_m: gdef.terminal_gate_height_m,
            laser_capture_radius_m: gdef.laser_capture_radius_m,
            expected_flight_time_s: sol.flight_time_s,
            phase: GuidanceFlightPhase::Midcourse,
            gate_passed: false,
        });

        let impact = replay_3d_to_plane(proj, target.y, excal.max_flight_time_s, |_| None)
            .expect("Excalibur should land");
        let miss = (impact.pos - target).length();
        assert!(
            miss <= 3.5,
            "Excalibur at {range_m}m missed by {miss:.2}m (> 3.5m)"
        );
        assert!(
            impact.impact_angle_deg >= 65.0,
            "Excalibur at {range_m}m impact angle {:.1} deg (< 65 deg)",
            impact.impact_angle_deg
        );
        assert!(impact.saw_midcourse && impact.saw_terminal);
    }
}

#[test]
fn guided_krasnopol_laser_shifts_25m_to_spot_and_ignores_out_of_radius_spot() {
    let msta = load_spec(MSTA_S_JSON);
    let kras = msta
        .find_shell("3of39_krasnopol_152")
        .expect("3of39_krasnopol_152");
    let gdef = kras.guidance.as_ref().expect("krasnopol guidance def");

    let origin = DVec3::new(0.0, 64.0, 0.0);
    let initial_aim = DVec3::new(0.0, 64.0, -800.0);
    let sol = solve_indirect_ballistics(
        &msta,
        kras,
        &base_input(origin, initial_aim, IndirectArc::High),
        |_, _| None,
    );
    assert!(sol.feasible);

    let make_kras = || {
        spawn_ballistic_projectile(
            origin,
            sol.target_world_yaw_rad,
            sol.target_pitch_rad,
            kras,
            sol.resolved_charge,
        )
        .with_guidance(ActiveGuidance {
            mode: gdef.mode,
            target_pos: initial_aim,
            cep_bias: DVec3::new(3.0, 0.0, -2.0), // Must be ignored when laser-locked!
            nav_constant: gdef.nav_constant,
            max_lat_accel_mps2: gdef.max_lat_accel_mps2,
            midcourse_lat_accel_mps2: gdef.midcourse_lat_accel_mps2,
            terminal_dive_angle_deg: gdef.terminal_dive_angle_deg,
            terminal_gate_height_m: gdef.terminal_gate_height_m,
            laser_capture_radius_m: gdef.laser_capture_radius_m,
            expected_flight_time_s: sol.flight_time_s,
            phase: GuidanceFlightPhase::Midcourse,
            gate_passed: false,
        })
    };

    // Case 1: Live laser spot 25 m laterally away from initial aim (<= 45 m capture radius).
    let lateral_spot = initial_aim + DVec3::new(25.0, 0.0, 0.0);
    let impact_lat = replay_3d_to_plane(make_kras(), initial_aim.y, kras.max_flight_time_s, |_| {
        Some(lateral_spot)
    })
    .expect("Krasnopol lateral laser shot should land");
    let miss_lat = (impact_lat.pos - lateral_spot).length();
    assert!(
        miss_lat <= 1.2,
        "Krasnopol missed 25m lateral laser spot by {miss_lat:.2}m (> 1.2m)"
    );

    // Case 2: Live laser spot 25 m longitudinally away.
    let long_spot = initial_aim + DVec3::new(0.0, 0.0, 25.0);
    let impact_long =
        replay_3d_to_plane(make_kras(), initial_aim.y, kras.max_flight_time_s, |_| {
            Some(long_spot)
        })
        .expect("Krasnopol longitudinal laser shot should land");
    let miss_long = (impact_long.pos - long_spot).length();
    assert!(
        miss_long <= 1.2,
        "Krasnopol missed 25m longitudinal laser spot by {miss_long:.2}m (> 1.2m)"
    );

    // Case 3: Laser spot 60 m away (> 45 m capture radius) -> flies ballistically to initial aim.
    let far_spot = initial_aim + DVec3::new(60.0, 0.0, 0.0);
    let impact_far = replay_3d_to_plane(make_kras(), initial_aim.y, kras.max_flight_time_s, |_| {
        Some(far_spot)
    })
    .expect("Krasnopol uncaptured shot should land ballistically");
    let miss_initial = (impact_far.pos - initial_aim).length();
    assert!(
        miss_initial < 1.5,
        "Uncaptured Krasnopol should land near initial ballistic aim, got {miss_initial:.2}m"
    );
}

#[test]
fn guided_m31_gmlrs_completes_boost_dives_steeply_and_hits_within_cep() {
    let himars = load_spec(M142_HIMARS_JSON);
    let gmlrs = himars.find_shell("m31_227_gmlrs").expect("m31_227_gmlrs");
    let gdef = gmlrs.guidance.as_ref().expect("gmlrs guidance def");

    let origin = DVec3::new(0.0, 64.0, 0.0);

    // Lofted GMLRS engagements (1200 m and 1350 m) achieving steep terminal top-attack dive.
    for (range_m, launch_pitch_deg, cep_bias) in [
        (1200.0_f64, 52.0_f32, DVec3::new(0.8, 0.0, -0.6)),
        (1350.0_f64, 50.0_f32, DVec3::new(-0.9, 0.0, 0.5)),
    ] {
        let target = DVec3::new(0.0, 64.0, -range_m);
        let proj = spawn_ballistic_projectile(
            origin,
            1.2_f32.to_radians(), // +1.2 deg initial cross-track launch error
            launch_pitch_deg.to_radians(),
            gmlrs,
            gmlrs.propellant_charges.len().saturating_sub(1) as u8,
        )
        .with_guidance(ActiveGuidance {
            mode: gdef.mode,
            target_pos: target,
            cep_bias,
            nav_constant: gdef.nav_constant,
            max_lat_accel_mps2: gdef.max_lat_accel_mps2,
            midcourse_lat_accel_mps2: gdef.midcourse_lat_accel_mps2,
            terminal_dive_angle_deg: gdef.terminal_dive_angle_deg,
            terminal_gate_height_m: gdef.terminal_gate_height_m,
            laser_capture_radius_m: gdef.laser_capture_radius_m,
            expected_flight_time_s: 16.0,
            phase: GuidanceFlightPhase::Boost,
            gate_passed: false,
        });

        let impact = replay_3d_to_plane(proj, target.y, gmlrs.max_flight_time_s, |_| None)
            .expect("GMLRS should land");
        let miss = (impact.pos - target).length();
        assert!(
            impact.saw_boost && impact.saw_midcourse && impact.saw_terminal,
            "GMLRS at {range_m}m must traverse Boost -> Midcourse -> TerminalDive"
        );
        assert!(
            impact.peak_speed_mps > 170.0,
            "GMLRS rocket motor must accelerate well past exit velocity, peak={:.1}",
            impact.peak_speed_mps
        );
        assert!(
            miss <= 2.5,
            "GMLRS at {range_m}m missed by {miss:.2}m (> 2.5m)"
        );
        assert!(
            impact.impact_angle_deg >= 70.0,
            "GMLRS at {range_m}m dive angle {:.1} deg (< 70 deg)",
            impact.impact_angle_deg
        );
    }

    // 800 m direct-solved Low-arc GMLRS engagement aimed off-cab (45 deg yaw) also hits within <= 2.5 m.
    let target_800 = DVec3::new(565.6854, 64.0, -565.6854);
    let sol_800 = solve_indirect_ballistics(
        &himars,
        gmlrs,
        &base_input(origin, target_800, IndirectArc::Low),
        |_, _| None,
    );
    assert!(sol_800.feasible, "800m off-cab HIMARS shot should solve");
    let proj_800 = spawn_ballistic_projectile(
        origin,
        sol_800.target_world_yaw_rad,
        sol_800.target_pitch_rad,
        gmlrs,
        sol_800.resolved_charge,
    )
    .with_guidance(ActiveGuidance {
        mode: gdef.mode,
        target_pos: target_800,
        cep_bias: DVec3::new(0.6, 0.0, -0.6),
        nav_constant: gdef.nav_constant,
        max_lat_accel_mps2: gdef.max_lat_accel_mps2,
        midcourse_lat_accel_mps2: gdef.midcourse_lat_accel_mps2,
        terminal_dive_angle_deg: gdef.terminal_dive_angle_deg,
        terminal_gate_height_m: gdef.terminal_gate_height_m,
        laser_capture_radius_m: gdef.laser_capture_radius_m,
        expected_flight_time_s: sol_800.flight_time_s,
        phase: GuidanceFlightPhase::Boost,
        gate_passed: false,
    });
    let impact_800 = replay_3d_to_plane(proj_800, target_800.y, gmlrs.max_flight_time_s, |_| None)
        .expect("800m GMLRS should land");
    let miss_800 = (impact_800.pos - target_800).length();
    assert!(
        impact_800.saw_boost && impact_800.saw_midcourse && impact_800.saw_terminal,
        "800m GMLRS should traverse all 3 phases"
    );
    assert!(
        miss_800 <= 2.5,
        "800m GMLRS missed by {miss_800:.2}m (> 2.5m)"
    );
}

#[test]
fn non_finite_inputs_and_step_projectile_parity_are_safe() {
    let pzh = load_spec(PZH_2000_JSON);
    let l15 = pzh.find_shell("l15a2_155_he").expect("l15a2_155_he");

    // Non-finite solver inputs fail cleanly without panics or NaN.
    let bad = base_input(DVec3::NAN, DVec3::ZERO, IndirectArc::Low);
    let res = solve_indirect_ballistics(&pzh, l15, &bad, |_, _| None);
    assert!(!res.feasible);
    assert!(res.target_pitch_rad.is_finite() && res.flight_time_s.is_finite());

    assert!(simulate_ballistic_2d(f32::NAN, 0.5, 0.00038, None, 0.0, 0.0, 30.0, 0.05).is_none());
    assert!(simulate_ballistic_2d(100.0, 0.5, 0.00038, None, 0.0, 0.0, 30.0, 0.0).is_none());

    // Exact bit-for-bit parity between step_projectile and step_guided_projectile(..., None).
    let mut p_legacy = ProjectileState::new(
        DVec3::new(0.0, 50.0, 0.0),
        DVec3::new(0.0, 80.0, -120.0),
        0.00038,
    );
    let mut p_guided = p_legacy.clone();
    for _ in 0..40 {
        step_projectile(&mut p_legacy, 0.05);
        let (prev, cur) = step_guided_projectile(&mut p_guided, 0.05, None);
        assert_eq!(prev, p_legacy.prev_pos);
        assert_eq!(cur, p_legacy.pos);
        assert_eq!(p_guided, p_legacy);
    }

    // NaN guidance fields must never corrupt state.
    let mut p_nan_g = ProjectileState::new(
        DVec3::new(0.0, 50.0, 0.0),
        DVec3::new(0.0, 10.0, -50.0),
        0.00038,
    )
    .with_guidance(ActiveGuidance {
        mode: sector0_data::ammo::GuidanceMode::GpsTerminalPn,
        target_pos: DVec3::NAN,
        cep_bias: DVec3::NAN,
        nav_constant: f32::NAN,
        max_lat_accel_mps2: f32::NAN,
        midcourse_lat_accel_mps2: f32::NAN,
        terminal_dive_angle_deg: f32::NAN,
        terminal_gate_height_m: f32::NAN,
        laser_capture_radius_m: f32::NAN,
        expected_flight_time_s: f32::NAN,
        phase: GuidanceFlightPhase::Midcourse,
        gate_passed: false,
    });
    let (_, cur) = step_guided_projectile(&mut p_nan_g, 0.05, Some(DVec3::NAN));
    assert!(cur.is_finite() && p_nan_g.vel.is_finite());
}

#[test]
fn himars_deploy_pitch_floor_and_high_arc_range_window() {
    let himars = load_spec(M142_HIMARS_JSON);
    let gmlrs = himars.find_shell("m31_227_gmlrs").expect("m31_227_gmlrs");
    let origin = DVec3::new(0.0, 64.0, 0.0);
    let deploy_floor_rad = 6.0_f32.to_radians();

    // 1) Targets below deployed 6-deg boom floor (~50 m off-cab) must reject cleanly with TooClose
    //    instead of returning a sub-floor pitch that deadlocks launcher alignment.
    let too_close = base_input(origin, DVec3::new(50.0, 64.0, 0.0), IndirectArc::Low);
    let res_close = solve_indirect_ballistics(&himars, gmlrs, &too_close, |_, _| None);
    assert!(!res_close.feasible);
    assert_eq!(res_close.reject_reason, IndirectRejectReason::TooClose);

    // 2) 150 m (Low, off-cab), 500 m (Low, off-cab), and 900 m (High / steep lofted dive) all solve
    //    above the 6-deg deployed floor and land accurately on 3D replay!
    for (label, target, arc, min_expected_deg) in [
        (
            "himars 150m low",
            DVec3::new(150.0, 64.0, 0.0),
            IndirectArc::Low,
            6.0_f32,
        ),
        (
            "himars 500m low",
            DVec3::new(353.5534, 64.0, -353.5534),
            IndirectArc::Low,
            6.0_f32,
        ),
        (
            "himars 900m high",
            DVec3::new(0.0, 64.0, -900.0),
            IndirectArc::High,
            60.0_f32,
        ),
    ] {
        let sol =
            solve_indirect_ballistics(&himars, gmlrs, &base_input(origin, target, arc), |_, _| {
                None
            });
        assert!(
            sol.feasible && sol.reject_reason == IndirectRejectReason::None,
            "{label}: expected feasible solution, got {sol:?}"
        );
        assert!(
            sol.target_pitch_rad >= deploy_floor_rad - 1e-4,
            "{label}: pitch {:.2} deg must be >= 6 deg deploy floor",
            sol.target_pitch_rad.to_degrees()
        );
        assert!(
            sol.target_pitch_rad >= min_expected_deg.to_radians() - 1e-3,
            "{label}: pitch {:.2} deg below expected {min_expected_deg} deg",
            sol.target_pitch_rad.to_degrees()
        );
        let proj = spawn_ballistic_projectile(
            origin,
            sol.target_world_yaw_rad,
            sol.target_pitch_rad,
            gmlrs,
            sol.resolved_charge,
        );
        let impact = replay_3d_to_plane(proj, target.y, gmlrs.max_flight_time_s, |_| None)
            .unwrap_or_else(|| panic!("{label}: 3D replay never reached target_y"));
        let miss = (impact.pos - target).length();
        assert!(
            miss < 2.0,
            "{label}: 3D replay missed by {miss:.2} m (pitch={:.2} deg)",
            sol.target_pitch_rad.to_degrees()
        );
    }
}

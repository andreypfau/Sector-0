use glam::{DVec3, Quat, Vec3};
use sector0_data::vehicle::{VehicleSpec, parse_vehicle_spec};
use sector0_vehicle_physics::{
    DeployPhase, DeployRuntimeState, DeployTransition, DriveInput, MobilityModifiers,
    SurfaceGripClass, TurretState, VehicleChassisState, VoxelSolidQuery, WheeledRuntimeModifiers,
    apply_deploy_pitch_floor, apply_recoil_impulse, smoothstep_phase, step_chassis,
    step_chassis_with_modifiers, step_deploy, step_turret, step_turret_to_angles,
};

const GRAD_JSON: &str = include_str!("../../../assets/vehicles/bm21_grad/bm21_grad.sector0.json");
const HIMARS_JSON: &str =
    include_str!("../../../assets/vehicles/m142_himars/m142_himars.sector0.json");
const MSTA_JSON: &str =
    include_str!("../../../assets/vehicles/msta_s_2s19m2/msta_s_2s19m2.sector0.json");
const PZH_JSON: &str = include_str!("../../../assets/vehicles/pzh_2000/pzh_2000.sector0.json");

fn load_spec(json: &str) -> VehicleSpec {
    parse_vehicle_spec(json).expect("vehicle .sector0.json should parse")
}

struct FlatSurface {
    y: f64,
    grip: SurfaceGripClass,
}

impl FlatSurface {
    fn new(y: f64, grip: SurfaceGripClass) -> Self {
        Self { y, grip }
    }
}

impl VoxelSolidQuery for FlatSurface {
    fn surface_height_below(&self, _x: f64, y_start: f64, _z: f64, max_drop: f64) -> Option<f64> {
        (self.y <= y_start && self.y >= y_start - max_drop).then_some(self.y)
    }

    fn is_solid(&self, _bx: i32, by: i32, _bz: i32) -> bool {
        f64::from(by + 1) <= self.y
    }

    fn surface_grip(&self, _x: i32, _y: i32, _z: i32) -> SurfaceGripClass {
        self.grip
    }
}

fn settle_vehicle(spec: &VehicleSpec, world: &impl VoxelSolidQuery) -> VehicleChassisState {
    let mut state = VehicleChassisState::new(spec, DVec3::new(0.0, 64.0, 0.0), 0.0);
    for _ in 0..20 {
        step_chassis(
            &mut state,
            &DriveInput::default(),
            spec,
            world,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    state
}

fn forward_speed(state: &VehicleChassisState) -> f32 {
    let fwd = state.rotation() * Vec3::NEG_Z;
    state.vel.as_vec3().dot(fwd)
}

#[test]
fn wheeled_six_by_six_has_strict_zero_neutral_steer_and_turns_with_ackermann() {
    let grad = load_spec(GRAD_JSON);
    let himars = load_spec(HIMARS_JSON);
    let paved = FlatSurface::new(64.0, SurfaceGripClass::Paved);

    // 0. Static rest equilibrium: 6x6 tandem rear axles must sit level with zero nose-dive.
    for spec in [&grad, &himars] {
        let settled = settle_vehicle(spec, &paved);
        assert!(
            settled.pitch_rad.abs() < 0.02 && settled.roll_rad.abs() < 0.02,
            "{}: expected level rest attitude, got pitch={}, roll={}",
            spec.id,
            settled.pitch_rad,
            settled.roll_rad
        );
    }

    // 1. Stationary full steering turns front wheels but NEVER rotates hull yaw (strict zero neutral steer).
    for spec in [&grad, &himars] {
        let mut state = settle_vehicle(spec, &paved);
        let initial_yaw = state.yaw_rad;
        let steer_only = DriveInput {
            throttle: 0.0,
            steer: 1.0,
            brake: false,
        };
        for _ in 0..40 {
            step_chassis(
                &mut state,
                &steer_only,
                spec,
                &paved,
                0.05,
                4,
                MobilityModifiers::default(),
            );
        }
        assert!(
            (state.yaw_rad - initial_yaw).abs() < 1e-4,
            "{}: stationary steer must not pivot hull (delta={})",
            spec.id,
            state.yaw_rad - initial_yaw
        );
        let max_steer_rad = spec
            .wheeled
            .as_ref()
            .expect("wheeled spec")
            .max_steer_deg
            .to_radians();
        assert!(
            state.steer_angle_rad > max_steer_rad * 0.85,
            "{}: front wheels should steer in place (got {}, max {})",
            spec.id,
            state.steer_angle_rad,
            max_steer_rad
        );
    }

    // 2. Driving forward with right steer (+1.0) turns clockwise (negative yaw_rad) and packs 3+3 wheel offsets.
    let mut state = settle_vehicle(&grad, &paved);
    let drive_right = DriveInput {
        throttle: 1.0,
        steer: 1.0,
        brake: false,
    };
    for _ in 0..60 {
        step_chassis(
            &mut state,
            &drive_right,
            &grad,
            &paved,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    assert_eq!(state.left_wheel_offsets.len(), 3);
    assert_eq!(state.right_wheel_offsets.len(), 3);
    assert!(
        state.yaw_rad < -0.35,
        "right steer while moving forward should rotate clockwise (yaw_rad={})",
        state.yaw_rad
    );
    assert!(
        state.left_track_distance > 1.0 && state.right_track_distance > 1.0,
        "wheel roll distance should accumulate in left/right_track_distance"
    );
    assert!(
        state.left_track_distance > state.right_track_distance,
        "outer left wheels should roll farther than inner right wheels on a right turn"
    );

    // 3. High-speed steering falloff reduces max steer angle at speed compared to standstill.
    let mut fast = settle_vehicle(&himars, &paved);
    let straight = DriveInput {
        throttle: 1.0,
        steer: 0.0,
        brake: false,
    };
    // 20 s of full throttle on Paved brings the 16.25t / 330hp HIMARS past 18 m/s (~65+ km/h).
    for _ in 0..400 {
        step_chassis(
            &mut fast,
            &straight,
            &himars,
            &paved,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    let cruise_speed = forward_speed(&fast);
    assert!(
        cruise_speed > 18.0,
        "HIMARS should reach high speed on Paved (got {cruise_speed})"
    );
    for _ in 0..30 {
        step_chassis(
            &mut fast,
            &DriveInput {
                throttle: 1.0,
                steer: 1.0,
                brake: false,
            },
            &himars,
            &paved,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    let max_steer_0 = himars
        .wheeled
        .as_ref()
        .expect("wheeled")
        .max_steer_deg
        .to_radians();
    assert!(
        fast.steer_angle_rad < max_steer_0 * 0.65,
        "high-speed steer falloff should cap steer angle (got {}, static max {})",
        fast.steer_angle_rad,
        max_steer_0
    );
}

#[test]
fn surface_grip_classes_order_acceleration_top_speed_and_coasting_drag() {
    let grad = load_spec(GRAD_JSON);
    let surfaces = [
        SurfaceGripClass::Paved,
        SurfaceGripClass::Dirt,
        SurfaceGripClass::Soft,
        SurfaceGripClass::MudCrater,
    ];

    let mut accel_2s = Vec::new();
    let mut top_speed = Vec::new();
    let mut coast_after_2s = Vec::new();

    for grip in surfaces {
        let world = FlatSurface::new(64.0, grip);
        let mut state = settle_vehicle(&grad, &world);
        let throttle = DriveInput {
            throttle: 1.0,
            steer: 0.0,
            brake: false,
        };
        for tick in 0..240 {
            step_chassis(
                &mut state,
                &throttle,
                &grad,
                &world,
                0.05,
                4,
                MobilityModifiers::default(),
            );
            if tick == 39 {
                accel_2s.push(forward_speed(&state));
            }
        }
        top_speed.push(forward_speed(&state));

        // Coast from equal initial speed (10 m/s) to compare rolling resistance directly.
        let mut coaster = settle_vehicle(&grad, &world);
        coaster.vel = DVec3::new(0.0, 0.0, -10.0);
        for _ in 0..40 {
            step_chassis(
                &mut coaster,
                &DriveInput::default(),
                &grad,
                &world,
                0.05,
                4,
                MobilityModifiers::default(),
            );
        }
        coast_after_2s.push(forward_speed(&coaster));
    }

    // Top speed strictly decreases: Paved > Dirt > Soft > MudCrater.
    assert!(
        top_speed[0] > top_speed[1] + 1.0
            && top_speed[1] > top_speed[2] + 1.0
            && top_speed[2] > top_speed[3] + 1.0,
        "expected Paved > Dirt > Soft > MudCrater top speed, got {top_speed:?}"
    );
    // Paved accelerates faster than MudCrater.
    assert!(
        accel_2s[0] > accel_2s[3] + 1.0,
        "expected Paved accel > MudCrater accel, got {accel_2s:?}"
    );
    // Paved retains more coasting speed (lower rolling drag) than MudCrater.
    assert!(
        coast_after_2s[0] > coast_after_2s[1]
            && coast_after_2s[1] > coast_after_2s[2]
            && coast_after_2s[2] > coast_after_2s[3],
        "expected lower rolling drag on firmer surfaces, coast speeds={coast_after_2s:?}"
    );
}

#[test]
fn blown_tires_reduce_speed_pull_steering_and_immobilize_below_threshold() {
    let grad = load_spec(GRAD_JSON);
    let paved = FlatSurface::new(64.0, SurfaceGripClass::Paved);
    let drive = DriveInput {
        throttle: 1.0,
        steer: 0.0,
        brake: false,
    };

    let run_with_mods = |mods: WheeledRuntimeModifiers| -> VehicleChassisState {
        let mut s = settle_vehicle(&grad, &paved);
        for _ in 0..220 {
            step_chassis_with_modifiers(
                &mut s,
                &drive,
                &grad,
                &paved,
                0.05,
                4,
                MobilityModifiers::default(),
                mods,
            );
        }
        s
    };

    let intact_state = run_with_mods(WheeledRuntimeModifiers::default());
    let speed_intact = forward_speed(&intact_state);

    // 1 blown front-right tire (bit 1 = wheel_fr): reduced top speed (~0.85x) AND pulls right (negative yaw).
    let one_blown_mods = WheeledRuntimeModifiers {
        intact_wheel_mask: !(1 << 1),
        ..Default::default()
    };
    let one_blown = run_with_mods(one_blown_mods);
    let speed_one = forward_speed(&one_blown);
    assert!(
        speed_one < speed_intact * 0.90 && speed_one > speed_intact * 0.50,
        "1 blown tire should cap speed near 0.85x (intact={speed_intact}, one={speed_one})"
    );
    assert!(
        one_blown.yaw_rad < -0.15,
        "blown front-right tire should pull truck right (negative yaw), got {}",
        one_blown.yaw_rad
    );

    // Explicit steer_pull_rad also steers left when negative.
    let left_pull = run_with_mods(WheeledRuntimeModifiers {
        intact_wheel_mask: !(1 << 0),
        steer_pull_rad: -4.5_f32.to_radians(),
        ..Default::default()
    });
    assert!(
        left_pull.yaw_rad > 0.15,
        "blown front-left tire should pull truck left (positive yaw), got {}",
        left_pull.yaw_rad
    );

    // 2 blown rear tires (bits 4 & 5 = wheel_rl + wheel_rr): further reduced speed (~0.65x).
    let two_blown = run_with_mods(WheeledRuntimeModifiers {
        intact_wheel_mask: !((1 << 4) | (1 << 5)),
        ..Default::default()
    });
    let speed_two = forward_speed(&two_blown);
    assert!(
        speed_two < speed_one * 0.85 && speed_two > 3.0,
        "2 blown tires should reduce speed further near 0.65x (one={speed_one}, two={speed_two})"
    );

    // 3 blown tires (only 3 intact < min_intact_wheels_to_drive = 4): immobilized.
    let three_blown = run_with_mods(WheeledRuntimeModifiers {
        intact_wheel_mask: !((1 << 2) | (1 << 4) | (1 << 5)),
        ..Default::default()
    });
    assert!(
        forward_speed(&three_blown).abs() < 0.2,
        "3 blown tires must immobilize 6x6 truck, got speed {}",
        forward_speed(&three_blown)
    );

    // Both front steerable tires blown (bits 0 & 1 = wheel_fl + wheel_fr): immobilized even with 4 intact rear wheels.
    let both_front_blown = run_with_mods(WheeledRuntimeModifiers {
        intact_wheel_mask: !((1 << 0) | (1 << 1)),
        ..Default::default()
    });
    assert!(
        forward_speed(&both_front_blown).abs() < 0.2,
        "both front steerable tires blown must immobilize truck, got speed {}",
        forward_speed(&both_front_blown)
    );
}

#[test]
fn deploy_fsm_handles_speed_gate_exact_timings_locks_jack_damage_and_pzh_none() {
    let pzh = load_spec(PZH_JSON);
    let msta = load_spec(MSTA_JSON);
    let grad = load_spec(GRAD_JSON);
    let himars = load_spec(HIMARS_JSON);

    // 1. PzH 2000 has DeployKind::None -> always Mobile, unlocked, ready to fire.
    let mut pzh_deploy = DeployRuntimeState::default();
    let pzh_out = step_deploy(&mut pzh_deploy, &pzh, true, 0.0, false, 0.05);
    assert_eq!(pzh_deploy.phase, DeployPhase::Mobile);
    assert_eq!(pzh_out.transition, DeployTransition::None);
    assert!(!pzh_out.movement_locked);
    assert!(pzh_out.can_fire);
    assert!((pzh_out.pitch_roll_damping_mult - 1.0).abs() < 1e-6);
    assert!((pzh_out.recoil_reduction - 0.0).abs() < 1e-6);
    assert!((pzh_out.dispersion_mult - 1.0).abs() < 1e-6);
    assert!(pzh_out.deploy_min_pitch_rad.is_none());

    // 2. Msta-S cannot start deploy while moving at 5.0 m/s.
    let mut msta_deploy = DeployRuntimeState::default();
    let blocked = step_deploy(&mut msta_deploy, &msta, true, 5.0, false, 0.05);
    assert_eq!(msta_deploy.phase, DeployPhase::Mobile);
    assert_eq!(blocked.transition, DeployTransition::None);
    assert!(!blocked.movement_locked);
    assert!(blocked.can_fire);
    assert!((blocked.dispersion_mult - 1.60).abs() < 1e-5);

    // 3. Msta-S deploys at 0 m/s in exact deploy_time_s = 2.0 s (40 ticks of 0.05 s).
    let first = step_deploy(&mut msta_deploy, &msta, true, 0.0, false, 0.05);
    assert_eq!(msta_deploy.phase, DeployPhase::Deploying);
    assert_eq!(first.transition, DeployTransition::StartedDeploying);
    assert!(first.movement_locked);
    assert!(!first.can_fire);

    for _ in 1..39 {
        let mid = step_deploy(&mut msta_deploy, &msta, true, 0.0, false, 0.05);
        assert_eq!(msta_deploy.phase, DeployPhase::Deploying);
        assert_eq!(mid.transition, DeployTransition::None);
        assert!(mid.movement_locked);
        assert!(!mid.can_fire);
    }
    let finished = step_deploy(&mut msta_deploy, &msta, true, 0.0, false, 0.05);
    assert_eq!(msta_deploy.phase, DeployPhase::Deployed);
    assert_eq!(finished.transition, DeployTransition::FinishedDeploying);
    assert!((msta_deploy.progress - 1.0).abs() < 1e-5);
    assert!(finished.movement_locked);
    assert!(finished.can_fire);
    assert!((finished.pitch_roll_damping_mult - 2.5).abs() < 1e-5);
    assert!((finished.recoil_reduction - 0.75).abs() < 1e-5);
    assert!((finished.dispersion_mult - 1.0).abs() < 1e-5);

    // 4. Jack disabled degrades recoil reduction to 0.15 and dispersion to 1.8.
    let damaged = step_deploy(&mut msta_deploy, &msta, true, 0.0, true, 0.05);
    assert_eq!(msta_deploy.phase, DeployPhase::Deployed);
    assert!((damaged.recoil_reduction - 0.15).abs() < 1e-5);
    assert!((damaged.dispersion_mult - 1.8).abs() < 1e-5);

    // 5. Movement lock holds tracked Msta-S and wheeled Grad stationary under full throttle,
    // and deployed damping dampens recoil rock faster than undeployed.
    let dirt = FlatSurface::new(64.0, SurfaceGripClass::Dirt);
    let mut locked_msta = settle_vehicle(&msta, &dirt);
    let mut locked_grad = settle_vehicle(&grad, &dirt);
    let full_gas = DriveInput {
        throttle: 1.0,
        steer: 1.0,
        brake: false,
    };
    let locked_mods = WheeledRuntimeModifiers {
        deploy_damping_mult: 2.5,
        movement_locked: true,
        ..Default::default()
    };
    for _ in 0..40 {
        step_chassis_with_modifiers(
            &mut locked_msta,
            &full_gas,
            &msta,
            &dirt,
            0.05,
            4,
            MobilityModifiers::default(),
            locked_mods,
        );
        step_chassis_with_modifiers(
            &mut locked_grad,
            &full_gas,
            &grad,
            &dirt,
            0.05,
            4,
            MobilityModifiers::default(),
            locked_mods,
        );
    }
    assert!(forward_speed(&locked_msta).abs() < 0.05);
    assert!(forward_speed(&locked_grad).abs() < 0.05);

    // Recoil damping comparison on Msta-S (deployed 2.5x vs mobile 1.0x).
    let mut msta_mobile_rec = settle_vehicle(&msta, &dirt);
    let mut msta_deploy_rec = settle_vehicle(&msta, &dirt);
    let muzzle = DVec3::new(0.0, 66.5, -5.0);
    apply_recoil_impulse(&mut msta_mobile_rec, &msta, muzzle, Vec3::NEG_Z, 54.0);
    apply_recoil_impulse(
        &mut msta_deploy_rec,
        &msta,
        muzzle,
        Vec3::NEG_Z,
        54.0 * (1.0 - 0.75),
    );
    let mut peak_pitch_mobile = 0.0_f32;
    let mut peak_pitch_deploy = 0.0_f32;
    for _ in 0..30 {
        step_chassis_with_modifiers(
            &mut msta_mobile_rec,
            &DriveInput::default(),
            &msta,
            &dirt,
            0.05,
            4,
            MobilityModifiers::default(),
            WheeledRuntimeModifiers::default(),
        );
        step_chassis_with_modifiers(
            &mut msta_deploy_rec,
            &DriveInput::default(),
            &msta,
            &dirt,
            0.05,
            4,
            MobilityModifiers::default(),
            locked_mods,
        );
        peak_pitch_mobile = peak_pitch_mobile.max(msta_mobile_rec.pitch_rad.abs());
        peak_pitch_deploy = peak_pitch_deploy.max(msta_deploy_rec.pitch_rad.abs());
    }
    assert!(
        peak_pitch_deploy < peak_pitch_mobile * 0.4,
        "deployed recoil rock ({peak_pitch_deploy}) should be much smaller than mobile ({peak_pitch_mobile})"
    );

    // 6. HIMARS launcher_boom floor ruling: lifts to >= 6 deg when deployed, stows to 0 deg when undeployed.
    let mut himars_deploy = DeployRuntimeState::default();
    let mut himars_turret = TurretState::default();
    // Cannot fire undeployed.
    let mobile_out = step_deploy(&mut himars_deploy, &himars, false, 0.0, false, 0.05);
    assert!(!mobile_out.can_fire);
    assert_eq!(mobile_out.deploy_min_pitch_rad, Some(0.0));

    // Deploy over 3.0 s = 60 ticks of 0.05 s.
    for tick in 0..60 {
        let out = step_deploy(&mut himars_deploy, &himars, true, 0.0, false, 0.05);
        apply_deploy_pitch_floor(
            &mut himars_turret,
            &himars.turret,
            himars_deploy.phase,
            out.deploy_min_pitch_rad,
            0.05,
        );
        if tick == 59 {
            assert_eq!(himars_deploy.phase, DeployPhase::Deployed);
            assert_eq!(out.transition, DeployTransition::FinishedDeploying);
        }
    }
    assert!(
        himars_turret.pitch_rad >= 6.0_f32.to_radians() - 1e-4,
        "HIMARS launcher_boom must lift to >= 6 deg when deployed (got {} deg)",
        himars_turret.pitch_rad.to_degrees()
    );

    // Undeploy over 2.5 s = 50 ticks of 0.05 s -> stows smoothly back to 0 deg.
    for tick in 0..50 {
        let out = step_deploy(&mut himars_deploy, &himars, false, 0.0, false, 0.05);
        apply_deploy_pitch_floor(
            &mut himars_turret,
            &himars.turret,
            himars_deploy.phase,
            out.deploy_min_pitch_rad,
            0.05,
        );
        if tick == 0 {
            assert_eq!(out.transition, DeployTransition::StartedUndeploying);
        }
        if tick == 49 {
            assert_eq!(himars_deploy.phase, DeployPhase::Mobile);
            assert_eq!(out.transition, DeployTransition::FinishedUndeploying);
        }
    }
    assert!(
        himars_turret.pitch_rad.abs() < 1e-3,
        "HIMARS launcher_boom must stow back to 0 deg when undeployed (got {} deg)",
        himars_turret.pitch_rad.to_degrees()
    );

    // Verify smoothstep_phase endpoints and midpoint.
    assert_eq!(smoothstep_phase(0.2, 0.35, 1.0), 0.0);
    assert!((smoothstep_phase(0.675, 0.35, 1.0) - 0.5).abs() < 1e-5);
    assert_eq!(smoothstep_phase(1.0, 0.35, 1.0), 1.0);

    // 7. Mid-deploy cancel smoothly reverses progress back to Mobile without snapping.
    let mut cancel_state = DeployRuntimeState::default();
    for _ in 0..20 {
        step_deploy(&mut cancel_state, &grad, true, 0.0, false, 0.05);
    }
    assert_eq!(cancel_state.phase, DeployPhase::Deploying);
    let mid_prog = cancel_state.progress;
    assert!(mid_prog > 0.3 && mid_prog < 0.5);
    let rev = step_deploy(&mut cancel_state, &grad, false, 0.0, false, 0.05);
    assert_eq!(cancel_state.phase, DeployPhase::Undeploying);
    assert_eq!(rev.transition, DeployTransition::StartedUndeploying);
    assert!(cancel_state.progress < mid_prog);
    for _ in 0..40 {
        step_deploy(&mut cancel_state, &grad, false, 0.0, false, 0.05);
    }
    assert_eq!(cancel_state.phase, DeployPhase::Mobile);
    assert_eq!(cancel_state.progress, 0.0);
}

#[test]
fn non_finite_inputs_are_guarded_across_wheeled_deploy_and_turret_apis() {
    let himars = load_spec(HIMARS_JSON);
    let paved = FlatSurface::new(64.0, SurfaceGripClass::Paved);

    let mut state = VehicleChassisState::new(&himars, DVec3::new(0.0, 64.0, 0.0), 0.0);
    step_chassis_with_modifiers(
        &mut state,
        &DriveInput {
            throttle: f32::NAN,
            steer: f32::INFINITY,
            brake: false,
        },
        &himars,
        &paved,
        0.05,
        4,
        MobilityModifiers {
            engine_power_mult: f32::NAN,
            max_speed_mult: f32::INFINITY,
            left_track_intact: true,
            right_track_intact: true,
        },
        WheeledRuntimeModifiers {
            intact_wheel_mask: 0xFF,
            steer_pull_rad: f32::NAN,
            deploy_damping_mult: f32::NEG_INFINITY,
            movement_locked: false,
        },
    );
    assert!(state.pos.is_finite());
    assert!(state.vel.is_finite());
    assert!(state.steer_angle_rad.is_finite());

    let mut deploy = DeployRuntimeState {
        phase: DeployPhase::Deploying,
        progress: f32::NAN,
    };
    let out = step_deploy(&mut deploy, &himars, true, f32::NAN, false, f32::NAN);
    assert!(deploy.progress.is_finite());
    assert!(out.recoil_reduction.is_finite() && out.dispersion_mult.is_finite());
    assert_eq!(smoothstep_phase(f32::NAN, 0.0, 1.0), 0.0);

    let mut turret = TurretState {
        yaw_rad: f32::NAN,
        pitch_rad: f32::INFINITY,
        ..Default::default()
    };
    step_turret_to_angles(
        &mut turret,
        Quat::IDENTITY,
        f32::NAN,
        0.2,
        &himars.turret,
        Some(f32::NAN),
        0.05,
        false,
        1.0,
    );
    apply_deploy_pitch_floor(
        &mut turret,
        &himars.turret,
        DeployPhase::Deploying,
        Some(0.2),
        0.05,
    );
    assert!(turret.yaw_rad.is_finite() && turret.pitch_rad.is_finite());
}

#[test]
fn turret_yaw_limits_never_wrap_through_forbidden_arc_and_indirect_slew_is_smooth() {
    let grad = load_spec(GRAD_JSON);
    let himars = load_spec(HIMARS_JSON);

    // 1. Grad (±102 deg): aiming directly behind (+Z) clamps cleanly inside ±102 deg.
    let mut grad_turret = TurretState {
        yaw_rad: 90.0_f32.to_radians(),
        ..Default::default()
    };
    let aim_rear_left = DVec3::new(-10.0, 64.0, 100.0); // ~+174 deg yaw
    for _ in 0..100 {
        step_turret(
            &mut grad_turret,
            Quat::IDENTITY,
            DVec3::new(0.0, 64.0, 0.0),
            aim_rear_left,
            &grad.turret,
            0.05,
            false,
            1.0,
        );
        assert!(
            grad_turret.yaw_rad.abs() <= 102.0_f32.to_radians() + 1e-4,
            "Grad yaw exceeded ±102 deg: {} deg",
            grad_turret.yaw_rad.to_degrees()
        );
    }
    assert!(
        (grad_turret.yaw_rad - 102.0_f32.to_radians()).abs() < 0.01,
        "Grad should settle on +102 deg stop, got {} deg",
        grad_turret.yaw_rad.to_degrees()
    );

    // 2. HIMARS (±165 deg): slewing from +150 deg to -150 deg MUST go through 0 deg, NEVER crossing ±180 deg!
    let mut himars_turret = TurretState {
        yaw_rad: 150.0_f32.to_radians(),
        pitch_rad: 12.0_f32.to_radians(),
        ..Default::default()
    };
    // Target at -150 deg hull yaw: world dir = (-sin(-150°), 0, -cos(-150°)) = (+0.5, 0, +0.866)
    let aim_neg_150 = DVec3::new(50.0, 64.0, 86.60254);
    let mut crossed_front_zero = false;
    let mut prev_yaw = himars_turret.yaw_rad;
    for _ in 0..400 {
        step_turret(
            &mut himars_turret,
            Quat::IDENTITY,
            DVec3::new(0.0, 64.0, 0.0),
            aim_neg_150,
            &himars.turret,
            0.05,
            false,
            1.0,
        );
        assert!(
            himars_turret.yaw_rad.abs() <= 165.0_f32.to_radians() + 1e-4,
            "HIMARS yaw exceeded ±165 deg deadzone: {} deg",
            himars_turret.yaw_rad.to_degrees()
        );
        if prev_yaw > 0.0 && himars_turret.yaw_rad <= 0.0 {
            crossed_front_zero = true;
        }
        prev_yaw = himars_turret.yaw_rad;
    }
    assert!(
        crossed_front_zero,
        "HIMARS must slew the long way through 0 deg instead of wrapping through the rear ±165..180 deg deadzone"
    );
    assert!(
        (himars_turret.yaw_rad - (-150.0_f32.to_radians())).abs() < 0.02,
        "HIMARS should arrive at -150 deg, got {} deg",
        himars_turret.yaw_rad.to_degrees()
    );

    // 3. step_turret_to_angles slews smoothly without snapping and honors deploy_min_pitch_rad floor + yaw limits.
    let mut indirect = TurretState {
        yaw_rad: 95.0_f32.to_radians(),
        pitch_rad: 12.0_f32.to_radians(),
        ..Default::default()
    };
    let floor = Some(12.0_f32.to_radians());
    // Request yaw = -95 deg, pitch = 5 deg (below 12 deg deploy floor) over 1 tick: must move by <= rate*dt (no snap!).
    step_turret_to_angles(
        &mut indirect,
        Quat::IDENTITY,
        -95.0_f32.to_radians(),
        5.0_f32.to_radians(),
        &himars.turret,
        floor,
        0.05,
        false,
        1.0,
    );
    let max_yaw_tick = himars.turret.max_traverse_deg_per_sec.to_radians() * 0.05;
    assert!(
        (indirect.yaw_rad - 95.0_f32.to_radians()).abs() <= max_yaw_tick + 1e-4,
        "step_turret_to_angles must not snap yaw"
    );
    assert!(
        indirect.pitch_rad >= 12.0_f32.to_radians() - 1e-4,
        "step_turret_to_angles must respect deploy_min_pitch_rad floor"
    );

    // Run until settled at target (-95 deg yaw, 42 deg pitch).
    for _ in 0..300 {
        step_turret_to_angles(
            &mut indirect,
            Quat::IDENTITY,
            -95.0_f32.to_radians(),
            42.0_f32.to_radians(),
            &himars.turret,
            floor,
            0.05,
            false,
            1.0,
        );
        assert!(indirect.yaw_rad.abs() <= 165.0_f32.to_radians() + 1e-4);
    }
    assert!((indirect.yaw_rad - (-95.0_f32.to_radians())).abs() < 0.01);
    assert!((indirect.pitch_rad - 42.0_f32.to_radians()).abs() < 0.01);
}

#[test]
fn mlrs_normal_cruise_turn_stays_upright_while_violent_high_speed_skid_can_roll_over() {
    let himars = load_spec(HIMARS_JSON);
    let paved = FlatSurface::new(64.0, SurfaceGripClass::Paved);

    // 1) Normal cruising turn at ~11 m/s (~40 km/h) leans noticeably but stays planted upright.
    let mut cruise = settle_vehicle(&himars, &paved);
    cruise.vel = DVec3::new(0.0, 0.0, -11.0);
    let mut max_cruise_roll = 0.0_f32;
    for _ in 0..80 {
        step_chassis(
            &mut cruise,
            &DriveInput {
                throttle: 0.4,
                steer: 1.0,
                brake: false,
            },
            &himars,
            &paved,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        max_cruise_roll = max_cruise_roll.max(cruise.roll_rad.abs());
    }
    assert!(
        max_cruise_roll < 0.55,
        "cruising turn at 11 m/s must NOT flip easily (max_roll={:.2} deg)",
        max_cruise_roll.to_degrees()
    );

    // 2) Violent high-speed Scandinavian flick + hard brake skid at 22 m/s builds lateral slip
    //    and rolls the tall MLRS cleanly onto its side without sinking into the ground!
    let mut reckless = settle_vehicle(&himars, &paved);
    reckless.vel = DVec3::new(0.0, 0.0, -22.5);
    let mut peak_roll = 0.0_f32;
    let mut peak_slip = 0.0_f32;
    for tick in 0..160 {
        let input = if tick < 12 {
            // Hard flick left to build roll/yaw momentum
            DriveInput {
                throttle: 1.0,
                steer: -1.0,
                brake: false,
            }
        } else if tick < 45 {
            // Violent snap counter-steer right + brake skid
            DriveInput {
                throttle: 0.0,
                steer: 1.0,
                brake: (18..30).contains(&tick),
            }
        } else {
            DriveInput {
                throttle: 0.0,
                steer: 0.0,
                brake: false,
            }
        };
        step_chassis(
            &mut reckless,
            &input,
            &himars,
            &paved,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        peak_roll = peak_roll.max(reckless.roll_rad.abs());
        peak_slip = peak_slip.max(reckless.left_slip.max(reckless.right_slip));
    }
    assert!(
        peak_slip > 0.35,
        "violent high-speed turn must generate lateral skid slip (got {peak_slip:.2})"
    );
    assert!(
        peak_roll > 1.25,
        "violent high-speed flick/skid on tall MLRS must be able to tip over (peak_roll={:.1} deg)",
        peak_roll.to_degrees()
    );
    assert!(
        reckless.pos.y >= 63.95 && reckless.pos.y.is_finite(),
        "tipped MLRS must rest solidly above ground without sinking (y={:.3})",
        reckless.pos.y
    );

    // 3) BM-21 Grad on grass/dirt (mu_lat=0.75): cruising at 11 m/s stays upright; violent flick at 20.5 m/s tips.
    let grad = load_spec(GRAD_JSON);
    let dirt = FlatSurface::new(64.0, SurfaceGripClass::Dirt);
    let mut grad_cruise = settle_vehicle(&grad, &dirt);
    grad_cruise.vel = DVec3::new(0.0, 0.0, -11.0);
    let mut max_grad_cruise = 0.0_f32;
    for _ in 0..80 {
        step_chassis(
            &mut grad_cruise,
            &DriveInput {
                throttle: 0.4,
                steer: 1.0,
                brake: false,
            },
            &grad,
            &dirt,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        max_grad_cruise = max_grad_cruise.max(grad_cruise.roll_rad.abs());
    }
    assert!(
        max_grad_cruise < 0.50,
        "Grad cruise turn on dirt must stay upright (max={:.1} deg)",
        max_grad_cruise.to_degrees()
    );

    let mut grad_reckless = settle_vehicle(&grad, &dirt);
    grad_reckless.vel = DVec3::new(0.0, 0.0, -20.5);
    let mut grad_peak_roll = 0.0_f32;
    for tick in 0..160 {
        let input = if tick < 12 {
            DriveInput {
                throttle: 1.0,
                steer: -1.0,
                brake: false,
            }
        } else if tick < 45 {
            DriveInput {
                throttle: 0.0,
                steer: 1.0,
                brake: (18..30).contains(&tick),
            }
        } else {
            DriveInput::default()
        };
        step_chassis(
            &mut grad_reckless,
            &input,
            &grad,
            &dirt,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        grad_peak_roll = grad_peak_roll.max(grad_reckless.roll_rad.abs());
    }
    assert!(
        grad_peak_roll > 1.25,
        "Grad violent high-speed skid/flick on dirt must be able to roll over (peak={:.1} deg)",
        grad_peak_roll.to_degrees()
    );
}

#[test]
fn deployed_grad_and_himars_stay_roll_stable_at_coarse_substep() {
    let dirt = FlatSurface::new(64.0, SurfaceGripClass::Dirt);
    let deployed = WheeledRuntimeModifiers {
        deploy_damping_mult: 2.5,
        movement_locked: true,
        ..Default::default()
    };
    for (name, raw) in [("grad", GRAD_JSON), ("himars", HIMARS_JSON)] {
        let spec = load_spec(raw);
        let mut st = settle_vehicle(&spec, &dirt);
        // Kick lateral roll velocity like broadside salvo recoil and step at coarse 0.02 s substeps.
        st.angular_vel.z = 0.25;
        let mut max_roll = 0.0_f32;
        for _ in 0..80 {
            step_chassis_with_modifiers(
                &mut st,
                &DriveInput::default(),
                &spec,
                &dirt,
                0.05,
                2,
                MobilityModifiers::default(),
                deployed,
            );
            assert!(st.roll_rad.is_finite() && st.angular_vel.is_finite());
            max_roll = max_roll.max(st.roll_rad.abs());
        }
        assert!(
            max_roll < 0.25 && st.roll_rad.abs() < 0.03 && st.angular_vel.z.abs() < 0.05,
            "{name} deployed roll must damp smoothly without explicit-Euler oscillation: max={max_roll:.3}, final_roll={:.4}, final_wz={:.4}",
            st.roll_rad,
            st.angular_vel.z
        );
    }
}

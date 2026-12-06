use glam::{DVec3, Quat, Vec3, Vec3Swizzles};
use sector0_data::vehicle::{VehicleSpec, parse_vehicle_spec};
use sector0_vehicle_physics::detached_turret::DETACHED_TURRET_LOCAL_POINTS;
use sector0_vehicle_physics::{
    BarrelHeatState, DetachedTurretState, DriveInput, MobilityModifiers, TurretState,
    VehicleChassisState, VoxelSolidQuery, add_shot_heat, apply_recoil_impulse, solve_track_links,
    spawn_detached_turret, step_chassis, step_detached_turret, step_heat, step_rcws, step_turret,
};

const ABRAMS_SECTOR0_JSON: &str =
    include_str!("../../../assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json");

fn load_abrams() -> VehicleSpec {
    parse_vehicle_spec(ABRAMS_SECTOR0_JSON).expect("abrams .sector0.json should parse")
}

/// Analytical terrain query supporting flat ground, a 1-block step bump, a ramp, and a left-side berm.
struct TestTerrain {
    base_y: f64,
    step_z_range: Option<(f64, f64, f64)>, // (z_min, z_max, delta_y)
    ramp_z_range: Option<(f64, f64, f64)>, // (z_start_low, z_end_high, delta_y)
    left_box_bump: Option<(f64, f64, f64, f64)>, // (x_max, z_min, z_max, delta_y)
}

impl TestTerrain {
    fn flat(base_y: f64) -> Self {
        Self {
            base_y,
            step_z_range: None,
            ramp_z_range: None,
            left_box_bump: None,
        }
    }

    fn height_at(&self, x: f64, z: f64) -> f64 {
        let mut h = self.base_y;
        if let Some((z_min, z_max, dy)) = self.step_z_range
            && z >= z_min
            && z <= z_max
        {
            h += dy;
        }
        if let Some((z_start, z_end, dy)) = self.ramp_z_range
            && ((z_start > z_end && z <= z_start) || (z_start < z_end && z >= z_start))
        {
            let t = ((z - z_start) / (z_end - z_start)).clamp(0.0, 1.0);
            h += dy * t;
        }
        if let Some((x_max, z_min, z_max, dy)) = self.left_box_bump
            && x <= x_max
            && z >= z_min
            && z <= z_max
        {
            h += dy;
        }
        h
    }
}

impl VoxelSolidQuery for TestTerrain {
    fn surface_height_below(&self, x: f64, y_start: f64, z: f64, max_drop: f64) -> Option<f64> {
        let h = self.height_at(x, z);
        if h <= y_start && (y_start - h) <= max_drop {
            Some(h)
        } else {
            None
        }
    }

    fn is_solid(&self, bx: i32, by: i32, bz: i32) -> bool {
        let h = self.height_at(bx as f64 + 0.5, bz as f64 + 0.5);
        (by as f64) < h
    }
}

#[test]
fn suspension_compresses_front_wheels_and_tilts_pitch_up_on_one_block_step() {
    let spec = load_abrams();
    // 1-block (1.0 m) bump spanning z in [-4.5, -1.5] ahead of spawn at z = 2.5.
    let terrain = TestTerrain {
        base_y: 64.0,
        step_z_range: Some((-4.5, -1.5, 1.0)),
        ramp_z_range: None,
        left_box_bump: None,
    };
    let mut state = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.0, 2.5), 0.0);

    // Let tank settle on flat ground first.
    let idle = DriveInput::default();
    for _ in 0..20 {
        step_chassis(
            &mut state,
            &idle,
            &spec,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    assert!((state.pos.y - 64.0).abs() < 0.25);
    assert!(state.pitch_rad.abs() < 0.02);

    // Drive forward onto the 1-block bump until front wheels sit on the step while rear remain lower.
    let drive = DriveInput {
        throttle: 1.0,
        steer: 0.0,
        brake: false,
    };
    let mut observed_front_compression = false;
    for _ in 0..80 {
        step_chassis(
            &mut state,
            &drive,
            &spec,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        assert!(state.pos.is_finite());
        assert!(state.vel.is_finite());
        assert!(state.pitch_rad.is_finite() && state.pitch_rad.abs() < 0.8);
        assert!(state.roll_rad.is_finite() && state.roll_rad.abs() < 0.5);

        let front_l = state.left_wheel_offsets[0].max(state.left_wheel_offsets[1]);
        let rear_l = state.left_wheel_offsets[5].max(state.left_wheel_offsets[6]);
        let front_r = state.right_wheel_offsets[0].max(state.right_wheel_offsets[1]);
        let rear_r = state.right_wheel_offsets[5].max(state.right_wheel_offsets[6]);
        if front_l > rear_l + 0.5 && front_r > rear_r + 0.5 && state.pitch_rad > 0.04 {
            observed_front_compression = true;
            break;
        }
    }
    assert!(
        observed_front_compression,
        "expected front wheels to compress more than rear wheels and pitch nose up on 1-block bump; state={state:?}"
    );
}

#[test]
fn suspension_climbs_ramp_smoothly() {
    let spec = load_abrams();
    let terrain = TestTerrain {
        base_y: 64.0,
        step_z_range: None,
        ramp_z_range: Some((-1.0, -11.0, 2.0)),
        left_box_bump: None,
    };
    let mut state = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.0, 2.0), 0.0);
    let drive = DriveInput {
        throttle: 1.0,
        steer: 0.0,
        brake: false,
    };
    for _ in 0..80 {
        step_chassis(
            &mut state,
            &drive,
            &spec,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    assert!(state.pos.z < -4.0, "tank should drive onto ramp");
    assert!(state.pos.y > 64.4, "tank should climb ramp height");
    assert!(state.pitch_rad > 0.05, "tank should pitch up on ramp");
}

#[test]
fn conforming_track_links_follow_compressed_wheels_and_shift_with_travel_distance() {
    let spec = load_abrams();
    let side = &spec.tracks_left;
    let neutral_offsets = vec![0.0_f32; side.roadwheel_centers.len()];
    let links_rest = solve_track_links(side, &neutral_offsets, 0.0);
    assert!(links_rest.len() > 60, "expected full closed loop of links");

    // Loop must span both bottom roadwheel Y (~1.35 u) and top return run Y (~18.8 u).
    let min_y = links_rest
        .iter()
        .map(|l| l.local_pos.y)
        .fold(f32::INFINITY, f32::min);
    let max_y = links_rest
        .iter()
        .map(|l| l.local_pos.y)
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(min_y < 2.5 && max_y > 17.5, "min_y={min_y}, max_y={max_y}");

    // Compressing wheel #2 (index 2 at z = -14.0) by +3.0 u raises bottom links near z = -14.0.
    let mut compressed_offsets = neutral_offsets.clone();
    compressed_offsets[2] = 3.0;
    let links_compressed = solve_track_links(side, &compressed_offsets, 0.0);
    let avg_y_near_wheel2 = |links: &[sector0_vehicle_physics::TrackLinkPose]| -> f32 {
        let ys: Vec<f32> = links
            .iter()
            .filter(|l| l.local_pos.y < 10.0 && (l.local_pos.z - (-14.0)).abs() < 4.0)
            .map(|l| l.local_pos.y)
            .collect();
        assert!(!ys.is_empty());
        ys.iter().sum::<f32>() / ys.len() as f32
    };
    assert!(
        avg_y_near_wheel2(&links_compressed) > avg_y_near_wheel2(&links_rest) + 1.5,
        "bottom track links must conform upward to compressed wheel"
    );

    // Increasing travel_distance shifts links smoothly along the loop (top links advance toward -Z, bottom plant toward +Z).
    let links_shifted = solve_track_links(side, &neutral_offsets, 0.8);
    assert_eq!(links_shifted.len(), links_rest.len());
    let top_link_idx = links_rest
        .iter()
        .position(|l| l.local_pos.y > 17.0 && l.local_pos.z.abs() < 10.0)
        .expect("mid-upper link should exist");
    let dz_top = links_shifted[top_link_idx].local_pos.z - links_rest[top_link_idx].local_pos.z;
    assert!(
        dz_top < -0.5 && dz_top > -1.2,
        "upper return link should shift forward (-Z) smoothly, dz_top={dz_top}"
    );
}

#[test]
fn neutral_steer_spins_tracks_in_opposite_directions_and_rotates_yaw() {
    let spec = load_abrams();
    let terrain = TestTerrain::flat(64.0);
    let mut state = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.0, 0.0), 0.0);

    let input = DriveInput {
        throttle: 0.0,
        steer: 1.0,
        brake: false,
    };
    for _ in 0..40 {
        step_chassis(
            &mut state,
            &input,
            &spec,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }

    assert!(
        state.left_track_distance * state.right_track_distance < -0.5,
        "tracks must spin in opposite directions during neutral steer: left={}, right={}",
        state.left_track_distance,
        state.right_track_distance
    );
    assert!(
        state.yaw_rad.abs() > 0.3,
        "yaw should rotate cleanly during 2s neutral steer, got {}",
        state.yaw_rad
    );
    assert!(
        state.pos.xz().length() < 0.5,
        "tank should pivot in place during neutral steer, moved to {:?}",
        state.pos
    );
}

#[test]
fn decoupled_turret_respects_traverse_rate_stabilizer_and_engine_deck_clamp() {
    let spec = load_abrams();
    let def = &spec.turret;

    // 1. Horizontal traverse speed respects max_traverse_deg_per_sec (40 deg/s).
    let mut turret = TurretState::default();
    let aim_side = DVec3::new(100.0, 0.0, 0.0);
    step_turret(
        &mut turret,
        Quat::IDENTITY,
        DVec3::ZERO,
        aim_side,
        def,
        0.5,
        true,
        1.0,
    );
    let max_expected_rad = (def.max_traverse_deg_per_sec * 0.5 + 0.1).to_radians();
    let min_expected_rad = (def.max_traverse_deg_per_sec * 0.5 - 1.0).to_radians();
    assert!(
        turret.yaw_rad.abs() <= max_expected_rad && turret.yaw_rad.abs() >= min_expected_rad,
        "expected ~20 deg traverse in 0.5s, got {} deg",
        turret.yaw_rad.to_degrees()
    );

    // 2. 2-axis stabilizer holds world aim pitch steady when chassis pitches +-8 deg,
    // while deliberate desired_aim elevation changes still respect max_elevation_deg_per_sec.
    let mut stab_turret = TurretState::default();
    let mut unstab_turret = TurretState::default();
    let aim_horizon = DVec3::new(0.0, 0.0, -100.0);
    // Initialize stabilizer baseline on flat hull.
    step_turret(
        &mut stab_turret,
        Quat::IDENTITY,
        DVec3::ZERO,
        aim_horizon,
        def,
        0.05,
        true,
        1.0,
    );
    step_turret(
        &mut unstab_turret,
        Quat::IDENTITY,
        DVec3::ZERO,
        aim_horizon,
        def,
        0.05,
        false,
        1.0,
    );

    for pitch_deg in [8.0_f32, 0.0_f32, -8.0_f32, 0.0_f32] {
        let chassis_rot = Quat::from_rotation_x(pitch_deg.to_radians());
        step_turret(
            &mut stab_turret,
            chassis_rot,
            DVec3::ZERO,
            aim_horizon,
            def,
            0.05,
            true,
            1.0,
        );
        let world_gun_dir_stab = chassis_rot
            * Quat::from_rotation_y(stab_turret.yaw_rad)
            * Quat::from_rotation_x(stab_turret.pitch_rad)
            * Vec3::NEG_Z;
        let world_pitch_deg = world_gun_dir_stab.y.asin().to_degrees();
        assert!(
            world_pitch_deg.abs() < 0.5,
            "stabilized turret drifted on {pitch_deg} deg chassis pitch: world_pitch={world_pitch_deg} deg"
        );
    }

    // Deliberate +18 deg aim change on stationary flat hull must still respect max_elevation_deg_per_sec.
    let aim_up_18 = DVec3::new(0.0, 100.0 * 18.0_f64.to_radians().tan(), -100.0);
    step_turret(
        &mut stab_turret,
        Quat::IDENTITY,
        DVec3::ZERO,
        aim_up_18,
        def,
        0.05,
        true,
        1.0,
    );
    let max_elev_step_rad = (def.max_elevation_deg_per_sec * 0.05 + 0.1).to_radians();
    assert!(
        stab_turret.pitch_rad > 0.005 && stab_turret.pitch_rad <= max_elev_step_rad,
        "stabilized aim change bypassed max_elevation_deg_per_sec: pitch={} deg",
        stab_turret.pitch_rad.to_degrees()
    );

    // Without stabilizer, a sudden +8 deg chassis pitch throws world gun pitch off target.
    let pitch_up = Quat::from_rotation_x(8.0_f32.to_radians());
    step_turret(
        &mut unstab_turret,
        pitch_up,
        DVec3::ZERO,
        aim_horizon,
        def,
        0.05,
        false,
        1.0,
    );
    let world_gun_dir_unstab = pitch_up
        * Quat::from_rotation_y(unstab_turret.yaw_rad)
        * Quat::from_rotation_x(unstab_turret.pitch_rad)
        * Vec3::NEG_Z;
    assert!(
        world_gun_dir_unstab.y.asin().to_degrees() > 4.0,
        "unstabilized turret should be deflected upward by +8 deg chassis pitch"
    );

    // 3. Rear engine-deck depression clamp: pointing rear (+Z) and downward forces pitch >= +2 deg.
    let mut rear_turret = TurretState {
        yaw_rad: std::f32::consts::PI,
        pitch_rad: -5.0_f32.to_radians(),
        ..Default::default()
    };
    let aim_rear_low = DVec3::new(0.0, -15.0, 100.0);
    step_turret(
        &mut rear_turret,
        Quat::IDENTITY,
        DVec3::ZERO,
        aim_rear_low,
        def,
        0.5,
        true,
        1.0,
    );
    assert!(
        rear_turret.pitch_rad >= def.engine_deck_min_pitch_deg.to_radians() - 1e-4,
        "rear barrel depression must clamp above engine deck (+2 deg), got {} deg",
        rear_turret.pitch_rad.to_degrees()
    );

    // 4. Decoupled main turret + independent 2nd-player RCWS aiming in the same tick.
    let mut dual_turret = TurretState::default();
    let p1_aim = DVec3::new(100.0, 0.0, -100.0);
    let p2_rcws_aim = DVec3::new(-100.0, 100.0, 0.0);
    step_turret(
        &mut dual_turret,
        Quat::IDENTITY,
        DVec3::ZERO,
        p1_aim,
        def,
        0.05,
        true,
        1.0,
    );
    // step_turret alone must not touch RCWS angles.
    assert_eq!(dual_turret.rcws_yaw_rad, 0.0);
    assert_eq!(dual_turret.rcws_pitch_rad, 0.0);

    for _ in 0..40 {
        step_turret(
            &mut dual_turret,
            Quat::IDENTITY,
            DVec3::ZERO,
            p1_aim,
            def,
            0.05,
            true,
            1.0,
        );
        let yaw_before_rcws = dual_turret.yaw_rad;
        let pitch_before_rcws = dual_turret.pitch_rad;
        step_rcws(
            &mut dual_turret,
            Quat::IDENTITY,
            DVec3::ZERO,
            p2_rcws_aim,
            def,
            0.05,
            true,
            1.0,
        );
        assert_eq!(dual_turret.yaw_rad, yaw_before_rcws);
        assert_eq!(dual_turret.pitch_rad, pitch_before_rcws);
    }
    assert!(dual_turret.yaw_rad < -0.5);
    assert!(dual_turret.rcws_pitch_rad > 30.0_f32.to_radians());
    assert!(dual_turret.rcws_pitch_rad <= def.rcws_max_pitch_deg.to_radians() + 1e-4);

    // 5. Slewing yaw across a pitched hull preserves world elevation at current azimuth.
    let pitched_hull = Quat::from_rotation_x(8.0_f32.to_radians());
    let mut slew_turret = TurretState {
        yaw_rad: 0.0,
        pitch_rad: -8.0_f32.to_radians(),
        ..Default::default()
    };
    step_turret(
        &mut slew_turret,
        pitched_hull,
        DVec3::ZERO,
        DVec3::new(0.0, 0.0, -100.0),
        def,
        0.05,
        true,
        1.0,
    );
    for _ in 0..10 {
        step_turret(
            &mut slew_turret,
            pitched_hull,
            DVec3::ZERO,
            aim_side,
            def,
            0.05,
            true,
            1.0,
        );
        let gun_world = pitched_hull
            * Quat::from_rotation_y(slew_turret.yaw_rad)
            * Quat::from_rotation_x(slew_turret.pitch_rad)
            * Vec3::NEG_Z;
        let world_elev_deg = gun_world.y.asin().to_degrees();
        assert!(
            world_elev_deg.abs() < 1.2,
            "barrel world elevation drifted while slewing yaw on pitched hull: {world_elev_deg} deg"
        );
    }
}

#[test]
fn barrel_heat_overheats_and_cools_and_detached_turret_tumbles_to_rest() {
    let spec = load_abrams();
    let crows = spec.find_weapon("crows_m2").unwrap();
    let mut heat = BarrelHeatState::default();

    for _ in 0..40 {
        add_shot_heat(&mut heat, crows.heat_per_shot);
    }
    assert!((heat.heat - 1.0).abs() < 1e-6);
    assert!(heat.overheated);

    // Partial cooling cools smoothly, full cooling clears overheat.
    step_heat(&mut heat, crows.cool_rate_per_sec, 1.0);
    assert!(heat.heat < 1.0 && heat.heat > 0.5);
    for _ in 0..20 {
        step_heat(&mut heat, crows.cool_rate_per_sec, 0.5);
    }
    assert_eq!(heat.heat, 0.0);
    assert!(!heat.overheated);

    // Detached turret launches upward, tumbles, and settles at rest on terrain.
    let terrain = TestTerrain::flat(64.0);
    let mut detached = spawn_detached_turret(
        DVec3::new(0.0, 64.0, 0.0),
        Quat::IDENTITY,
        Vec3::new(2.0, 0.0, -3.0),
        0.3,
        Vec3::new(0.0, 1.45, -0.1875),
        42,
    );
    assert!(detached.linear_vel.y > 5.0);
    assert!(detached.angular_vel.length() > 1.0);

    let mut max_y = detached.pos.y;
    for _ in 0..200 {
        step_detached_turret(&mut detached, &terrain, 0.05);
        max_y = max_y.max(detached.pos.y);
        assert!(detached.pos.is_finite());
        assert!(detached.linear_vel.is_finite());
        assert!(detached.angular_vel.is_finite());
    }
    assert!(
        max_y > 68.0,
        "detached turret should launch upward, max_y={max_y}"
    );
    assert!(detached.resting, "detached turret should come to rest");
    assert!(
        detached.pos.y >= 64.0,
        "detached turret must rest above ground: y={}",
        detached.pos.y
    );
}

#[test]
fn non_finite_inputs_zero_dt_and_empty_wheels_never_corrupt_state() {
    let mut spec = load_abrams();
    let terrain = TestTerrain::flat(64.0);
    let mut state = VehicleChassisState::new(&spec, DVec3::new(1.0, 64.0, 2.0), 0.25);

    let nan_drive = DriveInput {
        throttle: f32::NAN,
        steer: f32::INFINITY,
        brake: false,
    };
    step_chassis(
        &mut state,
        &nan_drive,
        &spec,
        &terrain,
        0.05,
        4,
        MobilityModifiers::default(),
    );
    step_chassis(
        &mut state,
        &DriveInput::default(),
        &spec,
        &terrain,
        0.0,
        0,
        MobilityModifiers::default(),
    );
    step_chassis(
        &mut state,
        &DriveInput::default(),
        &spec,
        &terrain,
        f32::NAN,
        2,
        MobilityModifiers::default(),
    );
    assert!(state.pos.is_finite());
    assert!(state.vel.is_finite());
    assert!(state.yaw_rad.is_finite() && state.pitch_rad.is_finite() && state.roll_rad.is_finite());

    let mut turret = TurretState::default();
    step_turret(
        &mut turret,
        Quat::IDENTITY,
        DVec3::ZERO,
        DVec3::splat(f64::NAN),
        &spec.turret,
        0.05,
        true,
        1.0,
    );
    step_turret(
        &mut turret,
        Quat::from_xyzw(f32::NAN, 0.0, 0.0, 1.0),
        DVec3::ZERO,
        DVec3::new(0.0, 0.0, -10.0),
        &spec.turret,
        0.0,
        true,
        f32::NAN,
    );
    assert!(turret.yaw_rad.is_finite() && turret.pitch_rad.is_finite());

    // Empty wheel list in TrackSideDef must not panic.
    spec.tracks_left.roadwheel_centers.clear();
    let links = solve_track_links(&spec.tracks_left, &[], f32::NAN);
    assert!(!links.is_empty());

    let mut heat = BarrelHeatState::default();
    add_shot_heat(&mut heat, f32::NAN);
    step_heat(&mut heat, f32::INFINITY, 0.05);
    assert!(heat.heat.is_finite());
}

#[test]
fn mobility_modifiers_braking_reverse_and_two_block_wall_collision() {
    let spec = load_abrams();
    // 2-block tall solid wall starting at z <= -6.0.
    let wall_terrain = TestTerrain {
        base_y: 64.0,
        step_z_range: Some((-50.0, -6.0, 2.0)),
        ramp_z_range: None,
        left_box_bump: None,
    };
    let mut state = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.0, 0.0), 0.0);

    // 1. Disabled engine prevents forward acceleration.
    let fwd = DriveInput {
        throttle: 1.0,
        steer: 0.0,
        brake: false,
    };
    for _ in 0..20 {
        step_chassis(
            &mut state,
            &fwd,
            &spec,
            &wall_terrain,
            0.05,
            4,
            MobilityModifiers {
                engine_power_mult: 0.0,
                ..Default::default()
            },
        );
    }
    assert!(state.vel.length() < 0.05 && state.gear == 0);

    // 2. Drive forward into 2-block wall and confirm hull stops ahead of z = -6.0.
    for _ in 0..80 {
        step_chassis(
            &mut state,
            &fwd,
            &spec,
            &wall_terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    let hull_half_l = spec.mobility.hull_half_extents_u[2] / spec.units_per_meter;
    assert!(
        state.pos.z - f64::from(hull_half_l) > -6.5,
        "tank must stop against 2-block wall, pos.z={}",
        state.pos.z
    );

    // 3. Reverse away, then brake to a halt.
    let rev = DriveInput {
        throttle: -1.0,
        steer: 0.0,
        brake: false,
    };
    for _ in 0..30 {
        step_chassis(
            &mut state,
            &rev,
            &spec,
            &wall_terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    assert!(state.vel.z > 1.0 && state.gear < 0);

    let brake = DriveInput {
        throttle: 0.0,
        steer: 0.0,
        brake: true,
    };
    for _ in 0..30 {
        step_chassis(
            &mut state,
            &brake,
            &spec,
            &wall_terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    assert!(state.vel.length() < 0.1);

    // 4. Broken left track induces yaw drift when driving forward.
    let yaw_before = state.yaw_rad;
    for _ in 0..30 {
        step_chassis(
            &mut state,
            &fwd,
            &spec,
            &wall_terrain,
            0.05,
            4,
            MobilityModifiers {
                left_track_intact: false,
                ..Default::default()
            },
        );
    }
    assert!((state.yaw_rad - yaw_before).abs() > 0.1);
}

#[test]
fn asymmetric_left_bump_compresses_left_wheels_and_rolls_right() {
    let spec = load_abrams();
    // Raised block strictly on world -X (tank left side) ahead of spawn so left front wheels climb it.
    let terrain = TestTerrain {
        base_y: 64.0,
        step_z_range: None,
        ramp_z_range: None,
        left_box_bump: Some((-0.4, -4.5, -1.5, 0.35)),
    };
    let mut state = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.0, 2.0), 0.0);

    let drive = DriveInput {
        throttle: 1.0,
        steer: 0.0,
        brake: false,
    };
    let mut observed = false;
    for _ in 0..80 {
        step_chassis(
            &mut state,
            &drive,
            &spec,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        let left_front = state.left_wheel_offsets[0].max(state.left_wheel_offsets[1]);
        let right_front = state.right_wheel_offsets[0].max(state.right_wheel_offsets[1]);
        if left_front > right_front + 0.5 && state.roll_rad < -0.02 {
            observed = true;
            break;
        }
    }
    assert!(
        observed,
        "world -X bump must compress left wheels more than right and roll toward +X: left={:?}, right={:?}, roll={}",
        state.left_wheel_offsets, state.right_wheel_offsets, state.roll_rad
    );
}

#[test]
fn detached_turret_landing_on_flat_ground_preserves_forward_velocity() {
    let terrain = TestTerrain::flat(64.0);
    let mut detached = DetachedTurretState {
        pos: DVec3::new(0.0, 64.25, 0.0),
        linear_vel: Vec3::new(0.0, -14.0, -6.0),
        angular_vel: Vec3::new(1.5, 0.5, 0.5),
        yaw_rad: 0.0,
        pitch_rad: 0.0,
        roll_rad: 0.0,
        resting: false,
    };

    for _ in 0..80 {
        step_detached_turret(&mut detached, &terrain, 0.05);
        assert!(
            detached.linear_vel.z <= 1e-5,
            "turret falling on flat ground bounced backward: linear_vel={:?}",
            detached.linear_vel
        );
    }
    assert!(detached.resting);
    assert!(
        detached.pos.z < -0.5,
        "turret should slide forward (-Z) after ground contact, z={}",
        detached.pos.z
    );
}

#[test]
fn one_block_stone_climb_stays_below_two_point_five_g_with_zero_static_sink_or_clipping() {
    let spec = load_abrams();
    // Staggered 1-block stone ridge like proving ground west lane (z in [-7.0, -6.0]).
    let terrain = TestTerrain {
        base_y: 64.0,
        step_z_range: Some((-7.0, -6.0, 1.0)),
        ramp_z_range: None,
        left_box_bump: None,
    };
    let mut state = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.0, 2.0), 0.0);

    // Preloaded torsion-bar ride height must sit flush on flat ground (zero static sink).
    let idle = DriveInput::default();
    for _ in 0..40 {
        step_chassis(
            &mut state,
            &idle,
            &spec,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    assert!(
        (state.pos.y - 64.0).abs() < 0.02,
        "expected ~0 static sink on flat ground, got y={}",
        state.pos.y
    );

    // Drive at cruise speed over the 1-block stone step and track peak vertical G and hull clearance.
    let drive = DriveInput {
        throttle: 1.0,
        steer: 0.0,
        brake: false,
    };
    let travel_up_m = spec.tracks_left.suspension_travel_up / spec.units_per_meter;
    let mut prev_vy = state.vel.y;
    let mut peak_g = 0.0_f64;
    let mut max_y = state.pos.y;
    let mut crossed = false;

    for _ in 0..100 {
        step_chassis(
            &mut state,
            &drive,
            &spec,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        let ay = (state.vel.y - prev_vy) / 0.05;
        peak_g = peak_g.max((ay + 9.81) / 9.81);
        prev_vy = state.vel.y;
        max_y = max_y.max(state.pos.y);

        // Belly must never sink below local ground minus suspension travel_up.
        let g_here = terrain.height_at(state.pos.x, state.pos.z);
        assert!(
            state.pos.y >= g_here - f64::from(travel_up_m) - 0.03,
            "hull clipped below ground: pos.y={}, g_here={g_here}",
            state.pos.y
        );
        if state.pos.z < -11.0 {
            crossed = true;
            break;
        }
    }
    assert!(
        crossed,
        "tank must cleanly cross 1-block stone bump; z={}",
        state.pos.z
    );
    assert!(
        peak_g < 2.5,
        "1-block stone step must never trampoline (>2.5G): peak_g={peak_g:.2}G"
    );
    assert!(
        max_y < 65.4,
        "tank must not launch airborne off 1-block stone step: max_y={max_y:.2}"
    );
}

#[test]
fn braking_pitches_nose_down_and_120mm_recoil_rocks_hull_forward_and_broadside() {
    let spec = load_abrams();
    let terrain = TestTerrain::flat(64.0);
    let mut state = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.0, 0.0), 0.0);

    // Accelerate with realistic heavy MBT spool & gearbox shifts.
    let drive = DriveInput {
        throttle: 1.0,
        steer: 0.0,
        brake: false,
    };
    for _ in 0..80 {
        step_chassis(
            &mut state,
            &drive,
            &spec,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    let cruise_speed = state.vel.length();
    assert!(
        cruise_speed > 5.0 && cruise_speed < 13.0,
        "expected realistic heavy MBT 4s launch speed (5..13 m/s), got {cruise_speed:.2} m/s"
    );
    assert!(state.turbine_spool > 0.9);
    assert!(state.gear >= 2);

    // Full braking must visibly dive the nose (2..4 deg -> pitch_rad < -0.025).
    let brake = DriveInput {
        throttle: 0.0,
        steer: 0.0,
        brake: true,
    };
    let mut min_pitch_deg = 0.0_f32;
    for _ in 0..30 {
        step_chassis(
            &mut state,
            &brake,
            &spec,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        min_pitch_deg = min_pitch_deg.min(state.pitch_rad.to_degrees());
    }
    assert!(
        (-6.5..=-1.5).contains(&min_pitch_deg),
        "expected visible 2..4 deg braking nose-dive, got min_pitch={min_pitch_deg:.2} deg"
    );

    // Settle, then fire 120mm straight forward -> pitches nose UP / squats rear.
    let mut recoil_fwd = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.0, 0.0), 0.0);
    let muzzle_fwd = DVec3::new(0.0, 66.05, -5.8);
    apply_recoil_impulse(&mut recoil_fwd, &spec, muzzle_fwd, Vec3::NEG_Z, 30.0);
    assert!(
        recoil_fwd.vel.z > 0.2,
        "forward recoil should push chassis rearward (+Z)"
    );
    let mut peak_pitch_deg = 0.0_f32;
    for _ in 0..12 {
        step_chassis(
            &mut recoil_fwd,
            &DriveInput::default(),
            &spec,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        peak_pitch_deg = peak_pitch_deg.max(recoil_fwd.pitch_rad.to_degrees());
    }
    assert!(
        peak_pitch_deg > 0.4,
        "forward 120mm recoil must rock nose upward, got {peak_pitch_deg:.2} deg"
    );

    // Fire 120mm broadside (+X right) -> rolls chassis visibly away (-X -> +roll).
    let mut recoil_side = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.0, 0.0), 0.0);
    let muzzle_side = DVec3::new(5.8, 66.05, 0.0);
    apply_recoil_impulse(&mut recoil_side, &spec, muzzle_side, Vec3::X, 30.0);
    let mut peak_roll_deg = 0.0_f32;
    for _ in 0..12 {
        step_chassis(
            &mut recoil_side,
            &DriveInput::default(),
            &spec,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        peak_roll_deg = peak_roll_deg.max(recoil_side.roll_rad.abs().to_degrees());
    }
    assert!(
        peak_roll_deg > 1.0,
        "broadside 120mm recoil must visibly roll hull, got {peak_roll_deg:.2} deg"
    );
}

#[test]
fn turret_yaw_stabilizer_rejects_hull_turning_disturbance() {
    let spec = load_abrams();
    let def = &spec.turret;
    let aim_north = DVec3::new(0.0, 0.0, -200.0);

    let mut stab = TurretState::default();
    let mut unstab = TurretState::default();
    step_turret(
        &mut stab,
        Quat::IDENTITY,
        DVec3::ZERO,
        aim_north,
        def,
        0.05,
        true,
        1.0,
    );
    step_turret(
        &mut unstab,
        Quat::IDENTITY,
        DVec3::ZERO,
        aim_north,
        def,
        0.05,
        false,
        1.0,
    );

    // Sudden 25 deg hull yaw turn in one tick exceeds 40 deg/s * 0.05s = 2 deg manual traverse:
    // stabilized turret must immediately counter-rotate in yaw to hold world aim steady!
    let turned_hull = Quat::from_rotation_y((-25.0_f32).to_radians());
    step_turret(
        &mut stab,
        turned_hull,
        DVec3::ZERO,
        aim_north,
        def,
        0.05,
        true,
        1.0,
    );
    step_turret(
        &mut unstab,
        turned_hull,
        DVec3::ZERO,
        aim_north,
        def,
        0.05,
        false,
        1.0,
    );

    let stab_dir = turned_hull * Quat::from_rotation_y(stab.yaw_rad) * Vec3::NEG_Z;
    let unstab_dir = turned_hull * Quat::from_rotation_y(unstab.yaw_rad) * Vec3::NEG_Z;
    let stab_err_deg = stab_dir.x.atan2(-stab_dir.z).abs().to_degrees();
    let unstab_err_deg = unstab_dir.x.atan2(-unstab_dir.z).abs().to_degrees();

    assert!(
        stab_err_deg < 0.5,
        "stabilized turret must reject hull yaw turn cleanly, got drift={stab_err_deg:.2} deg"
    );
    assert!(
        unstab_err_deg > 20.0,
        "unstabilized turret should be dragged by hull turn, got drift={unstab_err_deg:.2} deg"
    );
}

#[test]
fn detached_turret_eight_corners_and_barrel_never_sink_into_ground_or_wall() {
    // Ground at y = 64.0 with a 4-block vertical stone wall at z <= -4.0.
    let terrain = TestTerrain {
        base_y: 64.0,
        step_z_range: Some((-50.0, -4.0, 4.0)),
        ramp_z_range: None,
        left_box_bump: None,
    };
    let mut detached = spawn_detached_turret(
        DVec3::new(0.0, 64.0, 1.0),
        Quat::IDENTITY,
        Vec3::new(0.0, 0.0, -4.5),
        0.2,
        Vec3::new(0.0, 1.45, -0.1875),
        1337,
    );

    for _ in 0..240 {
        step_detached_turret(&mut detached, &terrain, 0.05);
        assert!(detached.pos.is_finite());
        assert!(detached.linear_vel.is_finite());
        assert!(detached.angular_vel.is_finite());
    }
    assert!(detached.resting, "detached turret must settle to rest");

    let rot = detached.rotation();
    for (i, &lp) in DETACHED_TURRET_LOCAL_POINTS.iter().enumerate() {
        let p = detached.pos + (rot * lp).as_dvec3();
        assert!(
            p.y >= 64.0 - 0.03,
            "detached turret sample point #{i} sank below ground: p={p:?}"
        );
        if p.y < 67.9 {
            assert!(
                p.z >= -4.05,
                "detached turret sample point #{i} clipped inside wall at z=-4: p={p:?}"
            );
        }
    }
}

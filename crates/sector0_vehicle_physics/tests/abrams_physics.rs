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
    let mut peak_pitch_on_ramp = 0.0_f32;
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
        if state.pos.z <= -1.0 && state.pos.z >= -11.0 {
            peak_pitch_on_ramp = peak_pitch_on_ramp.max(state.pitch_rad);
        }
    }
    assert!(state.pos.z < -4.0, "tank should drive onto ramp");
    assert!(state.pos.y > 64.4, "tank should climb ramp height");
    assert!(
        peak_pitch_on_ramp > 0.05,
        "tank should pitch up while climbing ramp, peak_pitch={peak_pitch_on_ramp:.3}"
    );
}

#[test]
fn conforming_track_links_follow_compressed_wheels_and_shift_with_travel_distance() {
    let spec = load_abrams();
    let side = spec.tracks_left.as_ref().expect("abrams has left track");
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
    let left_track = spec.tracks_left.as_mut().expect("abrams has left track");
    left_track.roadwheel_centers.clear();
    let links = solve_track_links(left_track, &[], f32::NAN);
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

    // 4. Broken left track pins forward travel and pivots hull toward the severed side.
    let yaw_before = state.yaw_rad;
    let pos_before = state.pos;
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
    assert!(
        (state.yaw_rad - yaw_before).abs() > 0.25,
        "broken left track should pivot hull strongly, dyaw={}",
        state.yaw_rad - yaw_before
    );
    assert!(
        (state.pos - pos_before).xz().length() < 1.8,
        "single broken track must prevent straight-line driving, moved={}",
        (state.pos - pos_before).xz().length()
    );

    // 5. Both tracks broken completely immobilizes the tank (zero forward movement, zero steer pivot).
    let mut immob = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.0, 0.0), 0.0);
    let steer_fwd = DriveInput {
        throttle: 1.0,
        steer: 1.0,
        brake: false,
    };
    for _ in 0..30 {
        step_chassis(
            &mut immob,
            &steer_fwd,
            &spec,
            &TestTerrain::flat(64.0),
            0.05,
            4,
            MobilityModifiers {
                left_track_intact: false,
                right_track_intact: false,
                ..Default::default()
            },
        );
    }
    assert!(
        immob.pos.xz().length() < 0.15 && immob.yaw_rad.abs() < 0.02,
        "both tracks broken must completely immobilize tank: pos={:?} yaw={}",
        immob.pos,
        immob.yaw_rad
    );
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
    let travel_up_m = spec
        .tracks_left
        .as_ref()
        .expect("abrams has left track")
        .suspension_travel_up
        / spec.units_per_meter;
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

/// Exact voxel model of the proving ground 2-block stepped dirt ramp (`proving_ground.rs`):
/// - Ground surface `y = -60.0` (solid blocks `by <= -61`)
/// - Step 1 (`x in -18..=-12`, `z in -24..=-22`): solid `by = -60` (surface `-59.0`)
/// - Step 2 (`x in -18..=-12`, `z in -27..=-25`): solid `by = -60, -59` (surface `-58.0`)
/// - Back drop-off (`z <= -28`): drops straight back to `-60.0`.
struct ProvingGroundDirtRamp;

impl VoxelSolidQuery for ProvingGroundDirtRamp {
    fn is_solid(&self, bx: i32, by: i32, bz: i32) -> bool {
        if by <= -61 {
            return true;
        }
        if (-18..=-12).contains(&bx) {
            if (-24..=-22).contains(&bz) && by == -60 {
                return true;
            }
            if (-27..=-25).contains(&bz) && (by == -60 || by == -59) {
                return true;
            }
        }
        false
    }

    fn surface_height_below(&self, x: f64, y_start: f64, z: f64, max_drop: f64) -> Option<f64> {
        let bx = x.floor() as i32;
        let bz = z.floor() as i32;
        let top_y = y_start.floor() as i32;
        let min_y = (y_start - max_drop).floor() as i32;
        for by in (min_y..=top_y).rev() {
            if self.is_solid(bx, by, bz) && !self.is_solid(bx, by + 1, bz) {
                let col_top = f64::from(by) + 1.0;
                if col_top <= y_start + 1e-4 && y_start - col_top <= max_drop + 1e-4 {
                    return Some(col_top);
                }
            }
        }
        None
    }
}

#[test]
fn abrams_climbs_crests_and_descends_two_block_stepped_dirt_ramp_without_stalling() {
    let spec = load_abrams();
    let ramp = ProvingGroundDirtRamp;
    let drive = DriveInput {
        throttle: 1.0,
        steer: 0.0,
        brake: false,
    };

    // 1) Full run: climb Step 1 -> Step 2 -> crest -> drive cleanly off back edge.
    let mut state = VehicleChassisState::new(&spec, DVec3::new(-15.0, -60.0, -14.0), 0.0);
    let mut max_y = state.pos.y;
    let mut min_pitch_on_descent = 0.0_f32;
    let mut speed_on_clear = 0.0_f64;
    for _ in 0..220 {
        step_chassis(
            &mut state,
            &drive,
            &spec,
            &ramp,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        max_y = max_y.max(state.pos.y);
        if state.pos.z < -26.0 && state.pos.z > -32.0 {
            min_pitch_on_descent = min_pitch_on_descent.min(state.pitch_rad);
        }
        if state.pos.z < -33.0 {
            speed_on_clear = state.vel.length();
            break;
        }
    }
    assert!(
        max_y > -58.6,
        "Abrams must climb onto 2-block top tier (-58.0), max_y={max_y:.2}, pos={:?}",
        state.pos
    );
    assert!(
        state.pos.z < -33.0,
        "Abrams stalled on 2-block stepped dirt ramp instead of clearing back edge: pos={:?}, vel={:?}, pitch={:.2}, gear={}, rpm={:.0}",
        state.pos,
        state.vel,
        state.pitch_rad,
        state.gear,
        state.rpm
    );
    assert!(
        speed_on_clear > 1.5,
        "Abrams must clear back edge cleanly at > 1.5 m/s, got {speed_on_clear:.2} m/s"
    );

    // 2) Dead-stop belly-hang recovery on back drop-off (pitch = -0.28 rad, front on -60, rear on -58).
    let mut hung = VehicleChassisState::new(&spec, DVec3::new(-15.0, -59.0, -28.0), 0.0);
    hung.pitch_rad = -0.28;
    let mut engaged_gear = false;
    let mut max_recovery_speed = 0.0_f64;
    for _ in 0..100 {
        step_chassis(
            &mut hung,
            &drive,
            &spec,
            &ramp,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        if hung.gear >= 1 && hung.rpm > 900.0 {
            engaged_gear = true;
        }
        max_recovery_speed = max_recovery_speed.max(hung.vel.length());
        if hung.pos.z < -33.0 {
            break;
        }
    }
    assert!(
        engaged_gear,
        "throttle on back drop-off must engage Gear >= 1 and spool RPM: gear={}, rpm={:.0}",
        hung.gear, hung.rpm
    );
    assert!(
        hung.pos.z < -33.0 && max_recovery_speed > 1.5,
        "Abrams stalled belly-hung on back drop-off: pos={:?}, vel={:?}, max_spd={max_recovery_speed:.2}, pitch={:.2}, gear={}, rpm={:.0}",
        hung.pos,
        hung.vel,
        hung.pitch_rad,
        hung.gear,
        hung.rpm
    );

    // 3) Diagonal climb onto stepped dirt ramp must not bog down to a crawl.
    let mut diag = VehicleChassisState::new(&spec, DVec3::new(-13.5, -60.0, -16.0), 0.30);
    let mut diag_max_y = diag.pos.y;
    for _ in 0..180 {
        step_chassis(
            &mut diag,
            &drive,
            &spec,
            &ramp,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        diag_max_y = diag_max_y.max(diag.pos.y);
        if diag.pos.z < -32.0 {
            break;
        }
    }
    assert!(
        diag_max_y > -58.8 && diag.pos.z < -31.0,
        "diagonal ramp climb bogged down: pos={:?}, vel={:?}, max_y={diag_max_y:.2}",
        diag.pos,
        diag.vel
    );

    // 4) Sweep slow starts and back-edge drop-offs across X/Z/yaw (spawned on the actual terrain surface)
    // to catch any belly-hang or diagonal-ramp stall.
    let mut stalled = Vec::new();
    for &start_x in &[-16.2_f64, -15.0, -13.8] {
        for &start_z in &[-21.0_f64, -24.0, -26.5, -28.0, -29.0, -30.0] {
            for &yaw in &[-0.45_f32, -0.2, 0.0, 0.2, 0.45] {
                let surf_y = ramp
                    .surface_height_below(start_x, -55.0, start_z, 10.0)
                    .unwrap_or(-60.0);
                let mut s =
                    VehicleChassisState::new(&spec, DVec3::new(start_x, surf_y, start_z), yaw);
                // Settle 10 ticks first, then hold full forward throttle for 3.5s (70 ticks).
                for _ in 0..10 {
                    step_chassis(
                        &mut s,
                        &DriveInput::default(),
                        &spec,
                        &ramp,
                        0.05,
                        4,
                        MobilityModifiers::default(),
                    );
                }
                let p0 = s.pos;
                let pitch0 = s.pitch_rad;
                for _ in 0..70 {
                    step_chassis(
                        &mut s,
                        &drive,
                        &spec,
                        &ramp,
                        0.05,
                        4,
                        MobilityModifiers::default(),
                    );
                }
                let moved = (s.pos - p0).xz().length();
                if moved < 2.0 {
                    stalled.push((
                        start_x,
                        start_z,
                        yaw,
                        pitch0,
                        p0,
                        s.pos,
                        s.vel.length(),
                        s.pitch_rad,
                        s.gear,
                        s.rpm,
                    ));
                }
            }
        }
    }
    assert!(
        stalled.is_empty(),
        "found {} ramp stall cases: {stalled:?}",
        stalled.len()
    );
}

/// Flat ground with a deep 2-block-wide trench (`z in [-1.0, 1.0]`, floor at `base_y - 3.0`)
/// so middle roadwheels hang unsupported while front and rear wheels remain supported.
struct TrenchTerrain {
    base_y: f64,
}

impl VoxelSolidQuery for TrenchTerrain {
    fn surface_height_below(&self, _x: f64, y_start: f64, z: f64, max_drop: f64) -> Option<f64> {
        let h = if (-1.0..=1.0).contains(&z) {
            self.base_y - 3.0
        } else {
            self.base_y
        };
        if h <= y_start && (y_start - h) <= max_drop {
            Some(h)
        } else {
            None
        }
    }

    fn is_solid(&self, _bx: i32, by: i32, bz: i32) -> bool {
        let z_mid = f64::from(bz) + 0.5;
        let h = if (-1.0..=1.0).contains(&z_mid) {
            self.base_y - 3.0
        } else {
            self.base_y
        };
        f64::from(by) < h
    }
}

#[test]
fn roadwheels_droop_smoothly_over_trench_with_lower_sag_and_steep_climb_triggers_wheelspin() {
    let spec = load_abrams();

    // 1) Center tank over a 2 m trench so middle roadwheels (index 3 at z = -0.5 u) hang unsupported.
    let trench = TrenchTerrain { base_y: 64.0 };
    let mut state = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.0, 0.0), 0.0);

    // After 1 tick (0.05 s), rate-limited droop (~45 u/s) must be smooth (not snapped instantly to -5.0 u).
    step_chassis(
        &mut state,
        &DriveInput::default(),
        &spec,
        &trench,
        0.05,
        4,
        MobilityModifiers::default(),
    );
    let mid_after_1 = state.left_wheel_offsets[3];
    assert!(
        mid_after_1 < -0.5 && mid_after_1 > -3.2,
        "unsupported roadwheel must droop smoothly over 1 tick, got {mid_after_1:.2} u"
    );

    // After 10 ticks (0.5 s), middle roadwheel must reach deep droop (< -3.5 u) while front/rear stay supported.
    for _ in 0..9 {
        step_chassis(
            &mut state,
            &DriveInput::default(),
            &spec,
            &trench,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    assert!(
        state.left_wheel_offsets[3] < -3.5 && state.right_wheel_offsets[3] < -3.5,
        "middle roadwheels over trench must droop below -3.5 u: left={:?}, right={:?}",
        state.left_wheel_offsets,
        state.right_wheel_offsets
    );
    assert!(
        state.left_wheel_offsets[0] > -1.0 && state.left_wheel_offsets[6] > -1.0,
        "supported front/rear roadwheels must stay near ride height: left={:?}",
        state.left_wheel_offsets
    );

    // Lower-run catenary sag between drooped middle wheels must drop links below straight chord.
    let left_track = spec.tracks_left.as_ref().expect("abrams has left track");
    let flat_links = solve_track_links(left_track, &[0.0; 7], 0.0);
    let droop_links = solve_track_links(left_track, &state.left_wheel_offsets, 0.0);
    let min_flat_y = flat_links
        .iter()
        .map(|l| l.local_pos.y)
        .fold(f32::INFINITY, f32::min);
    let min_droop_y = droop_links
        .iter()
        .map(|l| l.local_pos.y)
        .fold(f32::INFINITY, f32::min);
    assert!(
        min_droop_y < min_flat_y - 3.5,
        "drooped roadwheel track loop must sag cleanly into trench: flat={min_flat_y:.2}, droop={min_droop_y:.2}"
    );

    // 2) Steep uphill ramp climb (~18 deg, sin > 0.30) must trigger wheelspin slip > 0.35
    //    and spin track belt distance visibly faster than actual chassis ground travel.
    let steep_ramp = TestTerrain {
        base_y: 64.0,
        step_z_range: None,
        ramp_z_range: Some((2.0, -14.0, 5.2)),
        left_box_bump: None,
    };
    let mut climber = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.0, 3.0), 0.0);
    let drive = DriveInput {
        throttle: 1.0,
        steer: 0.0,
        brake: false,
    };
    let mut peak_slip = 0.0_f32;
    let mut chassis_travel_m = 0.0_f64;
    let mut prev_pos = climber.pos;
    for _ in 0..80 {
        step_chassis(
            &mut climber,
            &drive,
            &spec,
            &steep_ramp,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        chassis_travel_m += (climber.pos - prev_pos).length();
        prev_pos = climber.pos;
        peak_slip = peak_slip.max(climber.left_slip.max(climber.right_slip));
    }
    let track_belt_m = f64::from(climber.left_track_distance / spec.units_per_meter);
    assert!(
        peak_slip > 0.35,
        "steep ramp climb must produce visible track slip > 0.35, got {peak_slip:.2}"
    );
    assert!(
        track_belt_m > chassis_travel_m + 1.0,
        "track belt must spin faster than ground travel during steep climb: belt={track_belt_m:.2}m, chassis={chassis_travel_m:.2}m"
    );
    assert!(
        climber.pos.z < -4.0 && climber.pos.y > 65.5,
        "tank must still climb steep ramp reliably without stalling: pos={:?}",
        climber.pos
    );
}

#[test]
fn circular_wheel_envelope_rises_monotonically_without_sinking_across_step_edge() {
    let spec = load_abrams();
    // 0.35 m step (within suspension travel_up = 0.3875 m) starting at z <= 0.0 so we can observe
    // the exact circular wheel-rim arc without hitting the upper bump-stop clamp.
    let step_h = 0.35_f64;
    let terrain = TestTerrain {
        base_y: 64.0,
        step_z_range: Some((-50.0, 0.0, step_h)),
        ramp_z_range: None,
        left_box_bump: None,
    };

    let u_per_m = spec.units_per_meter;
    let left_track = spec.tracks_left.as_ref().expect("abrams has left track");
    let wheel0_local_z = left_track.roadwheel_centers[0][2] / u_per_m;
    let r_eff = (left_track.roadwheel_radius + left_track.link.size[1] * 0.5) / u_per_m;
    let rest_bot_u =
        left_track.roadwheel_centers[0][1] - (left_track.roadwheel_radius + left_track.link.size[1]);

    let mut prev_off = f32::NEG_INFINITY;
    let mut saw_partial_arc = false;
    // Sweep wheel #0 center from z = +r_eff + 0.10 down to z = -0.05 across the step edge at z = 0.
    for step_idx in 0..=20 {
        let wheel_z = f64::from(r_eff) + 0.10 - (step_idx as f64) * 0.025;
        let chassis_z = wheel_z - f64::from(wheel0_local_z);
        let mut s = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.0, chassis_z), 0.0);
        // Settle offset over 4 ticks at fixed kinematics? Step one tiny tick (0.05s) from rest:
        step_chassis(
            &mut s,
            &DriveInput::default(),
            &spec,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        let off_u = s.left_wheel_offsets[0];
        assert!(
            off_u >= prev_off - 0.15,
            "circular envelope must rise monotonically across step edge: step={step_idx}, wheel_z={wheel_z:.3}, prev={prev_off:.2}, cur={off_u:.2}"
        );
        prev_off = off_u;

        if wheel_z > 0.02 && wheel_z < f64::from(r_eff) - 0.02 && off_u > 0.3 && off_u < 5.2 {
            saw_partial_arc = true;
        }
        // Once the wheel center reaches the step top (z <= 0), outer track pad bottom must NOT sink into the block!
        if wheel_z <= -0.01 {
            let wheel_bot_y = s.pos.y + f64::from((off_u + rest_bot_u) / u_per_m);
            assert!(
                wheel_bot_y >= 64.0 + step_h - 0.04,
                "wheel sank into step top: wheel_z={wheel_z:.3}, wheel_bot_y={wheel_bot_y:.3}, target={:.3}",
                64.0 + step_h
            );
        }
    }
    assert!(
        saw_partial_arc,
        "expected smooth intermediate circular-arc rise before wheel center crosses step edge"
    );

    // Track-belt span clearance: place a narrow 0.30 m ridge strictly at the midpoint between
    // roadwheel #2 (z = -14 u = -0.875 m) and roadwheel #3 (z = -0.5 u = -0.03125 m).
    let mid_z =
        0.5 * (left_track.roadwheel_centers[2][2] + left_track.roadwheel_centers[3][2]) / u_per_m;
    let span_ridge = TestTerrain {
        base_y: 64.0,
        step_z_range: Some((f64::from(mid_z) - 0.08, f64::from(mid_z) + 0.08, 0.30)),
        ramp_z_range: None,
        left_box_bump: None,
    };
    let mut span_state = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.0, 0.0), 0.0);
    for _ in 0..4 {
        step_chassis(
            &mut span_state,
            &DriveInput::default(),
            &spec,
            &span_ridge,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    assert!(
        span_state.left_wheel_offsets[2] > 0.5 && span_state.left_wheel_offsets[3] > 0.5,
        "track-belt span clearance must lift adjacent wheels over mid-span block ridge: offsets={:?}",
        span_state.left_wheel_offsets
    );
}

#[test]
fn dropping_off_one_block_ledge_preserves_horizontal_speed_without_slam_stop() {
    let spec = load_abrams();
    // Elevated 1-block plateau for z >= -10.0 (`y = 65.0`), dropping to `y = 64.0` for z < -10.0.
    let ledge = TestTerrain {
        base_y: 64.0,
        step_z_range: Some((-10.0, 50.0, 1.0)),
        ramp_z_range: None,
        left_box_bump: None,
    };
    let mut state = VehicleChassisState::new(&spec, DVec3::new(0.0, 65.0, 12.0), 0.0);
    let drive = DriveInput {
        throttle: 1.0,
        steer: 0.0,
        brake: false,
    };

    let mut pre_drop_speed = 0.0_f64;
    let mut min_post_drop_speed = f64::INFINITY;
    let mut dropped = false;
    let mut landed_and_cleared = false;

    for _ in 0..160 {
        step_chassis(
            &mut state,
            &drive,
            &spec,
            &ledge,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        let horiz_speed = state.vel.xz().length();
        if state.pos.z > -8.0 && state.pos.z < -4.0 {
            pre_drop_speed = pre_drop_speed.max(horiz_speed);
        }
        if state.pos.z <= -10.0 {
            dropped = true;
            min_post_drop_speed = min_post_drop_speed.min(horiz_speed);
        }
        if state.pos.z < -18.0 && (state.pos.y - 64.0).abs() < 0.35 {
            landed_and_cleared = true;
            break;
        }
    }

    assert!(
        pre_drop_speed > 5.0,
        "expected tank to reach >5 m/s before ledge, got {pre_drop_speed:.2} m/s"
    );
    assert!(
        dropped && landed_and_cleared,
        "tank must drive off ledge and land cleanly: pos={:?}",
        state.pos
    );
    assert!(
        min_post_drop_speed >= pre_drop_speed * 0.70,
        "dropping off 1-block ledge must preserve >= 70% horizontal speed (no slam-stop): pre={pre_drop_speed:.2}, min_post={min_post_drop_speed:.2}"
    );
}

/// Flat ground at `64.0` with a 1-block-deep pit (`z in [-6.0, 6.0]` at `63.0`).
struct OneBlockPitTerrain;

impl VoxelSolidQuery for OneBlockPitTerrain {
    fn surface_height_below(&self, _x: f64, y_start: f64, z: f64, max_drop: f64) -> Option<f64> {
        let h = if (-6.0..=6.0).contains(&z) {
            63.0
        } else {
            64.0
        };
        if h <= y_start && (y_start - h) <= max_drop {
            Some(h)
        } else {
            None
        }
    }

    fn is_solid(&self, _bx: i32, by: i32, bz: i32) -> bool {
        let z_mid = f64::from(bz) + 0.5;
        let h = if (-6.0..=6.0).contains(&z_mid) {
            63.0
        } else {
            64.0
        };
        f64::from(by) < h
    }
}

#[test]
fn climbing_out_of_one_block_pit_stays_planted_without_hopping() {
    let spec = load_abrams();
    let pit = OneBlockPitTerrain;
    let mut state = VehicleChassisState::new(&spec, DVec3::new(0.0, 63.0, 1.0), 0.0);

    for _ in 0..10 {
        step_chassis(
            &mut state,
            &DriveInput::default(),
            &spec,
            &pit,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }

    let drive = DriveInput {
        throttle: 1.0,
        steer: 0.0,
        brake: false,
    };
    let mut max_vy = 0.0_f64;
    let mut max_y = state.pos.y;
    let mut climbed_out = false;

    for _ in 0..140 {
        step_chassis(
            &mut state,
            &drive,
            &spec,
            &pit,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        max_vy = max_vy.max(state.vel.y);
        max_y = max_y.max(state.pos.y);
        if state.pos.z < -10.0 && (state.pos.y - 64.0).abs() < 0.25 {
            climbed_out = true;
            break;
        }
    }

    assert!(
        climbed_out,
        "Abrams must climb smoothly out of 1-block pit: pos={:?}, vel={:?}, gear={}",
        state.pos, state.vel, state.gear
    );
    assert!(
        max_vy < 1.8,
        "pit climb must not bounce/hop violently (max vel_y < 1.8 m/s), got {max_vy:.2} m/s"
    );
    assert!(
        max_y < 64.5,
        "pit climb must stay planted without airborne launch, got max_y={max_y:.2}"
    );
}

#[test]
fn turret_yaw_stays_rock_steady_under_driving_pitch_and_roll_jitter() {
    let spec = load_abrams();
    let def = &spec.turret;
    let aim_target = DVec3::new(15.0, -4.0, -60.0);
    let mut turret = TurretState::default();

    // Let turret converge cleanly onto target on flat hull.
    for _ in 0..30 {
        step_turret(
            &mut turret,
            Quat::IDENTITY,
            DVec3::ZERO,
            aim_target,
            def,
            0.05,
            true,
            1.0,
        );
    }
    let settled_yaw = turret.yaw_rad;

    // Now oscillate hull pitch +-6 deg and roll +-5 deg (simulating driving over rough terrain)
    // with constant hull yaw = 0: turret yaw must stay rock-steady without left/right jitter!
    let mut max_yaw_delta = 0.0_f32;
    let mut prev_yaw = settled_yaw;
    for tick in 0..40 {
        let phase = (tick as f32) * 0.45;
        let pitch = (phase.sin() * 6.0).to_radians();
        let roll = ((phase * 1.3).cos() * 5.0).to_radians();
        let hull_rot = Quat::from_euler(glam::EulerRot::YXZ, 0.0, pitch, roll);
        step_turret(
            &mut turret,
            hull_rot,
            DVec3::ZERO,
            aim_target,
            def,
            0.05,
            true,
            1.0,
        );
        max_yaw_delta = max_yaw_delta.max((turret.yaw_rad - prev_yaw).abs());
        prev_yaw = turret.yaw_rad;
    }

    assert!(
        max_yaw_delta < 0.003,
        "turret yaw jittered during driving pitch/roll oscillations: max_delta={max_yaw_delta:.5} rad"
    );
    assert!(
        (turret.yaw_rad - settled_yaw).abs() < 0.003,
        "turret yaw drifted from target under pitch/roll ripples: settled={settled_yaw:.5}, cur={:.5}",
        turret.yaw_rad
    );
}

#[test]
fn diesel_engine_responds_without_turbine_lag_and_non_neutral_steer_blocks_pivot_in_place() {
    let turbine_spec = load_abrams();
    let mut diesel_spec = turbine_spec.clone();
    diesel_spec.mobility.engine_kind = sector0_data::vehicle::EngineKind::Diesel;
    diesel_spec.mobility.can_neutral_steer = false;

    let terrain = TestTerrain::flat(64.0);
    let mut turbine_state =
        VehicleChassisState::new(&turbine_spec, DVec3::new(0.0, 64.0, 0.0), 0.0);
    let mut diesel_state = VehicleChassisState::new(&diesel_spec, DVec3::new(0.0, 64.0, 0.0), 0.0);

    // Settle both tanks on flat ground first.
    for _ in 0..15 {
        step_chassis(
            &mut turbine_state,
            &DriveInput::default(),
            &turbine_spec,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        step_chassis(
            &mut diesel_state,
            &DriveInput::default(),
            &diesel_spec,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }

    // Brief 0.25s launch burst: diesel must launch with higher immediate speed than spooling turbine.
    let fwd = DriveInput {
        throttle: 1.0,
        steer: 0.0,
        brake: false,
    };
    for _ in 0..5 {
        step_chassis(
            &mut turbine_state,
            &fwd,
            &turbine_spec,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        step_chassis(
            &mut diesel_state,
            &fwd,
            &diesel_spec,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    assert!(
        diesel_state.vel.z.abs() > turbine_state.vel.z.abs() + 0.05,
        "diesel must deliver snappier off-the-line torque than spooling turbine: diesel={:.3} vs turbine={:.3}",
        diesel_state.vel.z.abs(),
        turbine_state.vel.z.abs()
    );

    // Zero-speed steer-only input with can_neutral_steer == false must NOT pivot in place!
    let mut stationary_diesel =
        VehicleChassisState::new(&diesel_spec, DVec3::new(0.0, 64.0, 0.0), 0.0);
    for _ in 0..15 {
        step_chassis(
            &mut stationary_diesel,
            &DriveInput::default(),
            &diesel_spec,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    let steer_only = DriveInput {
        throttle: 0.0,
        steer: 1.0,
        brake: false,
    };
    for _ in 0..20 {
        step_chassis(
            &mut stationary_diesel,
            &steer_only,
            &diesel_spec,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    assert!(
        stationary_diesel.yaw_rad.abs() < 0.05,
        "tank with can_neutral_steer=false must not pivot in place at zero speed, yaw={:.3}",
        stationary_diesel.yaw_rad
    );
}

#[test]
fn unstabilized_rcws_does_not_compensate_hull_yaw_and_lrf_elevation_matches_drop() {
    let mut spec = load_abrams();
    spec.turret.rcws_stabilized = false;
    let def = &spec.turret;

    // 1) With rcws_stabilized == false, turning the hull yaw by +30 deg drags the RCWS azimuth with it
    //    instead of counter-rotating to hold world azimuth instantaneously on tick 1 (traverse_mult=0.05).
    let mut turret = TurretState::default();
    let aim = DVec3::new(0.0, 2.0, -200.0);
    step_rcws(
        &mut turret,
        Quat::IDENTITY,
        DVec3::ZERO,
        aim,
        def,
        0.05,
        true,
        1.0,
    );
    let hull_turned = Quat::from_rotation_y(30.0_f32.to_radians());
    step_rcws(
        &mut turret,
        hull_turned,
        DVec3::ZERO,
        aim,
        def,
        0.05,
        true,
        0.05,
    );
    assert!(
        turret.rcws_yaw_rad.abs() < 0.05,
        "unstabilized RCWS must NOT instantaneously counter-stabilize hull yaw jump, got rcws_yaw={:.3}",
        turret.rcws_yaw_rad
    );

    // 2) compute_ballistic_elevation_rad matches 0.5*asin(g*d/v^2), handles invalid inputs safely,
    //    and gives larger elevation for slow HE than fast APFSDS at 1000 m.
    let elev_apfsds =
        sector0_vehicle_physics::compute_ballistic_elevation_rad(1000.0, 1680.0, 9.81);
    let elev_he = sector0_vehicle_physics::compute_ballistic_elevation_rad(1000.0, 820.0, 9.81);
    assert!(elev_apfsds > 0.001 && elev_apfsds < 0.005);
    assert!(
        elev_he > elev_apfsds * 3.5,
        "slow HE needs much higher elevation than APFSDS: he={elev_he}, ap={elev_apfsds}"
    );
    assert_eq!(
        sector0_vehicle_physics::compute_ballistic_elevation_rad(f32::NAN, 1680.0, 9.81),
        0.0
    );
    assert_eq!(
        sector0_vehicle_physics::compute_ballistic_elevation_rad(1000.0, 0.0, 9.81),
        0.0
    );
    assert!(
        sector0_vehicle_physics::compute_ballistic_elevation_rad(999_999.0, 100.0, 9.81) <= 0.25
    );
}

#[test]
fn rolled_sixty_deg_single_track_tank_settles_flat_onto_both_tracks() {
    let spec = load_abrams();
    let terrain = TestTerrain::flat(64.0);
    // Start tank tipped 60 deg laterally (~1.05 rad) slightly above flat ground (simulating ledge tip-over).
    let mut state = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.9, 0.0), 0.0);
    state.roll_rad = 60.0_f32.to_radians();
    let drive = DriveInput {
        throttle: 1.0,
        steer: 0.0,
        brake: false,
    };
    for _ in 0..50 {
        step_chassis(
            &mut state,
            &drive,
            &spec,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        assert!(state.pos.is_finite() && state.roll_rad.is_finite());
    }
    assert!(
        state.roll_rad.abs() < 0.08,
        "tank tipped 60 deg onto one track must settle flat onto both tracks (not ride tilted at 60 deg), final roll={:.2} deg",
        state.roll_rad.to_degrees()
    );
}

#[test]
fn turret_yaw_converges_sub_pixel_precisely_for_10x_gunner_optics() {
    let spec = load_abrams();
    let mut turret = TurretState::default();
    let target_yaw = 12.345_f32.to_radians();
    let aim = DVec3::new(
        f64::from(-target_yaw.sin()) * 500.0,
        0.0,
        f64::from(-target_yaw.cos()) * 500.0,
    );
    for _ in 0..40 {
        step_turret(
            &mut turret,
            Quat::IDENTITY,
            DVec3::ZERO,
            aim,
            &spec.turret,
            0.05,
            true,
            1.0,
        );
    }
    let err_deg = (turret.yaw_rad - target_yaw).abs().to_degrees();
    assert!(
        err_deg < 0.015,
        "turret must converge within 0.015 deg (<1 px at 10x zoom), got err={err_deg:.4} deg"
    );
}

#[test]
fn detached_turret_collides_with_hull_obb_and_is_shoved_by_live_tank() {
    use sector0_vehicle_physics::{
        TurretObstacleObb, resolve_vehicle_vs_detached_turret, step_detached_turret_with_obstacles,
    };

    let terrain = TestTerrain::flat(64.0);
    // Own hull OBB at (0, 64.75, 0) with half (1.8, 0.75, 3.9) -> hull top is y = 65.5.
    let own_hull = TurretObstacleObb {
        center: DVec3::new(0.0, 64.75, 0.0),
        rot: Quat::IDENTITY,
        half: Vec3::new(1.8, 0.75, 3.9),
    };
    let mut detached = sector0_vehicle_physics::DetachedTurretState {
        pos: DVec3::new(0.0, 68.5, 0.0),
        linear_vel: Vec3::new(0.0, -2.0, 0.0),
        angular_vel: Vec3::ZERO,
        yaw_rad: 0.0,
        pitch_rad: 0.0,
        roll_rad: 0.0,
        resting: false,
    };
    for _ in 0..160 {
        step_detached_turret_with_obstacles(&mut detached, &terrain, &[own_hull], 0.05);
    }
    assert!(
        detached.pos.y >= 65.45,
        "detached turret dropped onto hull must rest/bounce atop hull (y >= 65.45), not phase through: y={:.3}",
        detached.pos.y
    );
    // Bulldozing the supporting hull away must wake the perched turret so it falls to ground (never floats in mid-air).
    for _ in 0..80 {
        step_detached_turret_with_obstacles(&mut detached, &terrain, &[], 0.05);
    }
    assert!(
        detached.pos.y < 64.5,
        "perched detached turret must wake and fall to ground when hull underneath is moved away, got y={:.3}",
        detached.pos.y
    );

    // Now place the resting 20-ton turret on the flat ground and drive a 66.8-ton tank into it.
    let mut ground_turret = sector0_vehicle_physics::DetachedTurretState {
        pos: DVec3::new(0.0, 64.0, -5.0),
        linear_vel: Vec3::ZERO,
        angular_vel: Vec3::ZERO,
        yaw_rad: 0.0,
        pitch_rad: 0.0,
        roll_rad: 0.0,
        resting: true,
    };
    let mut veh_pos = DVec3::new(0.0, 64.0, 0.5);
    let mut veh_vel = DVec3::new(0.0, 0.0, -10.0);
    let mut veh_ang = Vec3::ZERO;
    let pushed = resolve_vehicle_vs_detached_turret(
        &mut veh_pos,
        Quat::IDENTITY,
        Vec3::new(1.8, 0.75, 3.9),
        66.8,
        &mut veh_vel,
        &mut veh_ang,
        &mut ground_turret,
    );
    assert!(
        pushed,
        "tank hull overlapping detached turret must collide and shove it"
    );
    assert!(
        !ground_turret.resting && ground_turret.linear_vel.z < -4.0,
        "shoved detached turret must wake and gain forward velocity, got {:?}",
        ground_turret.linear_vel
    );
    assert!(
        veh_vel.z > -9.5,
        "66.8-ton tank colliding with 20-ton turret must experience real momentum resistance, vel_z={:.2}",
        veh_vel.z
    );
}

#[test]
fn rear_engine_deck_clamp_ramps_smoothly_without_single_tick_snap() {
    let spec = load_abrams();
    let def = &spec.turret;
    let min_deck_rad = def.engine_deck_min_pitch_deg.to_radians();
    let half_arc_rad = def.engine_deck_arc_half_deg.to_radians();

    for sign in [1.0_f32, -1.0_f32] {
        // Start well outside the rear deck (yaw = +-100 deg) fully depressed at -10 deg.
        let mut turret = TurretState {
            yaw_rad: sign * 100.0_f32.to_radians(),
            pitch_rad: def.min_pitch_deg.to_radians(),
            ..Default::default()
        };
        // Aim straight rear (+Z) and steeply downward (-12 deg) so turret slews at full 40 deg/s
        // across the +-135 deg engine-deck boundary.
        let aim_rear_down = DVec3::new(
            f64::from(-sign) * 1.0,
            -200.0 * 12.0_f64.to_radians().tan(),
            200.0,
        );
        let mut prev_pitch_deg = turret.pitch_rad.to_degrees();
        let mut max_single_tick_jump_deg = 0.0_f32;
        let mut checked_inside_deck = false;

        for tick in 0..55 {
            step_turret(
                &mut turret,
                Quat::IDENTITY,
                DVec3::ZERO,
                aim_rear_down,
                def,
                0.05,
                true,
                1.0,
            );
            let cur_pitch_deg = turret.pitch_rad.to_degrees();
            let jump_deg = (cur_pitch_deg - prev_pitch_deg).abs();
            max_single_tick_jump_deg = max_single_tick_jump_deg.max(jump_deg);
            prev_pitch_deg = cur_pitch_deg;

            let rear_dist =
                (turret.yaw_rad - std::f32::consts::PI).rem_euclid(2.0 * std::f32::consts::PI);
            let rear_dist = if rear_dist > std::f32::consts::PI {
                2.0 * std::f32::consts::PI - rear_dist
            } else {
                rear_dist
            };
            if rear_dist <= half_arc_rad {
                checked_inside_deck = true;
                assert!(
                    turret.pitch_rad >= min_deck_rad - 1e-4,
                    "sign={sign} tick={tick}: barrel inside rear deck (rear_dist={:.2} deg) must never clip below +2 deg, got {:.3} deg",
                    rear_dist.to_degrees(),
                    cur_pitch_deg
                );
            }
        }

        assert!(
            checked_inside_deck,
            "turret should have entered the rear deck arc"
        );
        assert!(
            max_single_tick_jump_deg < 2.0,
            "sign={sign}: slewing depressed barrel across +-135 deg rear deck must ramp smoothly without >2 deg single-tick snap, max jump={max_single_tick_jump_deg:.2} deg"
        );
    }
}

/// Voxel 2-block-deep pit (`z in [6.0, 20.0]`, optional 1-block entry step `z in [6.0, 8.0]`, floor at `62.0`, surrounding terrain at `64.0`).
struct TwoBlockPitTerrain {
    x_half_width: Option<f64>,
    stepped_entry: bool,
}

impl VoxelSolidQuery for TwoBlockPitTerrain {
    fn is_solid(&self, bx: i32, by: i32, bz: i32) -> bool {
        let cx = f64::from(bx) + 0.5;
        let cz = f64::from(bz) + 0.5;
        let in_x = self.x_half_width.is_none_or(|hw| cx.abs() <= hw);
        let h = if in_x && (6.0..=20.0).contains(&cz) {
            if self.stepped_entry && cz < 8.0 {
                63.0
            } else {
                62.0
            }
        } else {
            64.0
        };
        f64::from(by) < h
    }

    fn surface_height_below(&self, x: f64, y_start: f64, z: f64, max_drop: f64) -> Option<f64> {
        let bx = x.floor() as i32;
        let bz = z.floor() as i32;
        let top_y = y_start.floor() as i32;
        let min_y = (y_start - max_drop).floor() as i32;
        for by in (min_y..=top_y).rev() {
            if self.is_solid(bx, by, bz) && !self.is_solid(bx, by + 1, bz) {
                let col_top = f64::from(by) + 1.0;
                if col_top <= y_start + 1e-4 && y_start - col_top <= max_drop + 1e-4 {
                    return Some(col_top);
                }
            }
        }
        None
    }
}

#[test]
fn slow_reverse_into_two_block_pit_is_smooth_and_never_yanks_ungrounded_wheels() {
    let spec = load_abrams();
    let u_per_m = spec.units_per_meter;
    let left_track = spec.tracks_left.as_ref().expect("abrams has left track");
    let r_eff_m = (left_track.roadwheel_radius + left_track.link.size[1] * 0.5) / u_per_m;
    let travel_down_m = left_track.suspension_travel_down / u_per_m;

    for (label, terrain, start_z, start_yaw) in [
        (
            "stepped_two_block_pit",
            TwoBlockPitTerrain {
                x_half_width: Some(3.2),
                stepped_entry: true,
            },
            3.0_f64,
            0.12_f32,
        ),
        (
            "sheer_rimmed_two_block_pit",
            TwoBlockPitTerrain {
                x_half_width: Some(3.2),
                stepped_entry: false,
            },
            3.5_f64,
            0.14_f32,
        ),
    ] {
        let mut state = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.0, start_z), start_yaw);
        for _ in 0..10 {
            step_chassis(
                &mut state,
                &DriveInput::default(),
                &spec,
                &terrain,
                0.05,
                4,
                MobilityModifiers::default(),
            );
        }

        let slow_rev = DriveInput {
            throttle: -0.3,
            steer: 0.0,
            brake: false,
        };
        let mut prev_y = state.pos.y;
        let mut prev_vy = state.vel.y;
        let mut prev_roll_deg = state.roll_rad.to_degrees();
        let mut prev_left_off = state.left_wheel_offsets.clone();
        let mut max_dy = 0.0_f64;
        let mut max_dy_up = 0.0_f64;
        let mut max_snap_err = 0.0_f64;
        let mut max_dy_signed = 0.0_f64;
        let mut max_dy_ctx = String::new();
        let mut max_droll_deg = 0.0_f32;
        let mut ungrounded_wheel_jump = 0.0_f32;
        let mut checked_airborne_wheel = false;

        for tick in 0..240 {
            step_chassis(
                &mut state,
                &slow_rev,
                &spec,
                &terrain,
                0.05,
                4,
                MobilityModifiers::default(),
            );
            assert!(
                state.pos.is_finite() && state.vel.is_finite() && state.roll_rad.is_finite(),
                "{label} tick={tick}: non-finite state"
            );
            let dy_signed = state.pos.y - prev_y;
            let dy = dy_signed.abs();
            let expected_dy = 0.5 * (prev_vy + state.vel.y) * 0.05;
            let snap_err = (dy_signed - expected_dy).abs();
            max_dy_up = max_dy_up.max(dy_signed);
            max_snap_err = max_snap_err.max(snap_err);
            let droll_deg = (state.roll_rad.to_degrees() - prev_roll_deg).abs();
            if dy > max_dy {
                max_dy = dy;
                max_dy_signed = dy_signed;
                max_dy_ctx = format!(
                    "tick={tick} pos={:?} vel={:?} pitch_deg={:.2} roll_deg={:.2}",
                    state.pos,
                    state.vel,
                    state.pitch_rad.to_degrees(),
                    state.roll_rad.to_degrees()
                );
            }
            max_droll_deg = max_droll_deg.max(droll_deg);

            // Check any rear roadwheel clearly hanging in empty air over the pit floor (well clear of rim).
            let floor_start_z = if terrain.stepped_entry { 8.0 } else { 6.0 };
            let rot = state.rotation();
            for (i, c) in left_track.roadwheel_centers.iter().enumerate() {
                let r_w = rot * Vec3::new(-c[0] / u_per_m, 0.0, c[2] / u_per_m);
                let w_pos = state.pos + r_w.as_dvec3();
                let in_pit_clear_of_rim = w_pos.z > floor_start_z + f64::from(r_eff_m) + 0.25
                    && w_pos.z < 19.0
                    && terrain
                        .x_half_width
                        .is_none_or(|hw| w_pos.x.abs() < hw - 0.5);
                if in_pit_clear_of_rim && (w_pos.y - 62.0) > f64::from(travel_down_m) + 0.20 {
                    checked_airborne_wheel = true;
                    let delta_up = state.left_wheel_offsets[i] - prev_left_off[i];
                    ungrounded_wheel_jump = ungrounded_wheel_jump.max(delta_up);
                }
            }

            prev_y = state.pos.y;
            prev_vy = state.vel.y;
            prev_roll_deg = state.roll_rad.to_degrees();
            prev_left_off.clone_from(&state.left_wheel_offsets);

            if state.pos.z > 12.0 && (state.pos.y - 62.0).abs() < 0.25 {
                break;
            }
        }

        assert!(
            checked_airborne_wheel,
            "{label}: expected to observe rear roadwheels hanging over 2-block pit"
        );
        assert!(
            max_dy <= 0.08,
            "{label}: per-tick |delta pos.y| exceeded 0.08 m (teleport/pop): max_dy={max_dy:.4} m (signed={max_dy_signed:.4} m, {max_dy_ctx})"
        );
        assert!(
            max_dy_up <= 0.035 && max_snap_err <= 0.035,
            "{label}: unexpected upward pop or positional snap: max_dy_up={max_dy_up:.4}, max_snap_err={max_snap_err:.4}"
        );
        assert!(
            max_droll_deg <= 3.0,
            "{label}: per-tick |delta roll| exceeded 3 deg (roll whip): max_droll={max_droll_deg:.2} deg"
        );
        assert!(
            ungrounded_wheel_jump <= 0.05,
            "{label}: ungrounded pit wheel jumped upward in empty air: jump={ungrounded_wheel_jump:.3} u"
        );
        assert!(
            state.pos.z > 10.5 && (state.pos.y - 62.0).abs() < 0.35,
            "{label}: tank failed to descend smoothly into 2-block pit: pos={:?}, vel={:?}",
            state.pos,
            state.vel
        );
    }
}

#[test]
fn straight_on_one_block_step_climb_has_zero_spurious_roll() {
    let spec = load_abrams();
    let terrain = TestTerrain {
        base_y: 64.0,
        step_z_range: Some((-10.0, -3.0, 1.0)),
        ramp_z_range: None,
        left_box_bump: None,
    };
    let mut state = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.0, 6.0), 0.0);
    let drive = DriveInput {
        throttle: 1.0,
        steer: 0.0,
        brake: false,
    };

    let mut max_abs_roll_deg = 0.0_f32;
    let mut max_y = state.pos.y;
    for _ in 0..140 {
        step_chassis(
            &mut state,
            &drive,
            &spec,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        max_abs_roll_deg = max_abs_roll_deg.max(state.roll_rad.abs().to_degrees());
        max_y = max_y.max(state.pos.y);
        if state.pos.z < -8.0 {
            break;
        }
    }

    assert!(
        max_y > 64.5 && state.pos.z < -6.0,
        "tank should climb straight onto 1-block step: pos={:?}, max_y={max_y:.2}",
        state.pos
    );
    assert!(
        max_abs_roll_deg < 1.0,
        "straight-on 1-block step climb must have |roll| < 1.0 deg (no left-edge ping-pong), got {max_abs_roll_deg:.3} deg"
    );
}

#[test]
fn deployed_msta_s_suspension_is_roll_stable_and_pzh_2000_end_chords_are_symmetric() {
    use sector0_vehicle_physics::{WheeledRuntimeModifiers, step_chassis_with_modifiers};

    let msta_json =
        include_str!("../../../assets/vehicles/msta_s_2s19m2/msta_s_2s19m2.sector0.json");
    let pzh_json = include_str!("../../../assets/vehicles/pzh_2000/pzh_2000.sector0.json");
    let msta = parse_vehicle_spec(msta_json).expect("msta spec should parse");
    let pzh = parse_vehicle_spec(pzh_json).expect("pzh spec should parse");

    // 1. Deployed Msta-S (deploy_damping_mult = 2.5) must stay completely roll-stable after disturbance/recoil.
    let flat = TestTerrain::flat(64.0);
    let mut msta_state = VehicleChassisState::new(&msta, DVec3::new(0.0, 64.0, 0.0), 0.0);
    let deployed_mods = WheeledRuntimeModifiers {
        deploy_damping_mult: 2.5,
        movement_locked: true,
        ..Default::default()
    };
    for _ in 0..10 {
        step_chassis_with_modifiers(
            &mut msta_state,
            &DriveInput::default(),
            &msta,
            &flat,
            0.05,
            4,
            MobilityModifiers::default(),
            deployed_mods,
        );
    }
    // Apply broadside firing recoil while deployed (even at coarser substeps=3 -> dt_sub=0.0167s)
    // to verify explicit Euler roll damping stays strictly non-oscillatory.
    apply_recoil_impulse(
        &mut msta_state,
        &msta,
        DVec3::new(5.0, 66.5, 0.0),
        Vec3::X,
        35.0,
    );
    msta_state.pos.y = 63.82;
    let mut prev_wz = msta_state.angular_vel.z;
    let mut sign_flips = 0usize;
    let mut peak_roll_rad = 0.0_f32;
    for _ in 0..80 {
        step_chassis_with_modifiers(
            &mut msta_state,
            &DriveInput::default(),
            &msta,
            &flat,
            0.05,
            3,
            MobilityModifiers::default(),
            deployed_mods,
        );
        peak_roll_rad = peak_roll_rad.max(msta_state.roll_rad.abs());
        if prev_wz.abs() > 0.02
            && msta_state.angular_vel.z.abs() > 0.02
            && prev_wz.signum() != msta_state.angular_vel.z.signum()
        {
            sign_flips += 1;
        }
        prev_wz = msta_state.angular_vel.z;
    }
    assert!(
        sign_flips <= 4,
        "deployed Msta-S exhibited roll oscillation (sign_flips={sign_flips}, peak_roll={:.2} deg)",
        peak_roll_rad.to_degrees()
    );
    assert!(
        msta_state.roll_rad.abs() < 0.01 && msta_state.angular_vel.z.abs() < 0.03,
        "deployed Msta-S failed to settle cleanly: roll={:.4} rad, wz={:.4}",
        msta_state.roll_rad,
        msta_state.angular_vel.z
    );

    // 2. PzH 2000 front-sprocket end-chord symmetry: bumps under front (-2.95 m) and rear (+2.95 m)
    //    end-chord midpoints must lift front wheel #0 and rear wheel #6 symmetrically without touching mid wheels.
    let pzh_track = pzh.tracks_left.as_ref().expect("pzh tracks_left");
    assert!(
        pzh_track.sprocket_center[2] < pzh_track.idler_center[2],
        "PzH 2000 must have front sprocket"
    );
    let u_per_m = pzh.units_per_meter;
    let front_chord_z =
        0.5 * (pzh_track.sprocket_center[2] + pzh_track.roadwheel_centers[0][2]) / u_per_m;
    let rear_chord_z =
        0.5 * (pzh_track.idler_center[2] + pzh_track.roadwheel_centers[6][2]) / u_per_m;

    let front_bump = TestTerrain {
        base_y: 64.0,
        step_z_range: Some((
            f64::from(front_chord_z) - 0.12,
            f64::from(front_chord_z) + 0.12,
            0.35,
        )),
        ramp_z_range: None,
        left_box_bump: None,
    };
    let rear_bump = TestTerrain {
        base_y: 64.0,
        step_z_range: Some((
            f64::from(rear_chord_z) - 0.12,
            f64::from(rear_chord_z) + 0.12,
            0.35,
        )),
        ramp_z_range: None,
        left_box_bump: None,
    };

    let mut pzh_front = VehicleChassisState::new(&pzh, DVec3::new(0.0, 64.0, 0.0), 0.0);
    let mut pzh_rear = VehicleChassisState::new(&pzh, DVec3::new(0.0, 64.0, 0.0), 0.0);
    for _ in 0..4 {
        step_chassis(
            &mut pzh_front,
            &DriveInput::default(),
            &pzh,
            &front_bump,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        step_chassis(
            &mut pzh_rear,
            &DriveInput::default(),
            &pzh,
            &rear_bump,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }

    let pzh_rest_off_u = -(pzh_track.roadwheel_centers[3][1]
        - (pzh_track.roadwheel_radius + pzh_track.link.size[1]));
    let front_w0 = pzh_front.left_wheel_offsets[0];
    let rear_w6 = pzh_rear.left_wheel_offsets[6];
    assert!(
        front_w0 > pzh_rest_off_u + 0.3 && rear_w6 > pzh_rest_off_u + 0.3,
        "PzH 2000 front/rear end-chord bumps must lift outer wheels #0 and #6 above rest ({pzh_rest_off_u:.2}): front_w0={front_w0:.2}, rear_w6={rear_w6:.2}"
    );
    assert!(
        (front_w0 - rear_w6).abs() < 0.35,
        "PzH 2000 front/rear end-chord response must be symmetric: front_w0={front_w0:.2}, rear_w6={rear_w6:.2}"
    );
    assert!(
        (pzh_front.left_wheel_offsets[3] - pzh_rest_off_u).abs() < 0.2
            && (pzh_rear.left_wheel_offsets[3] - pzh_rest_off_u).abs() < 0.2,
        "PzH 2000 end-chord probes must not falsely trigger middle wheel (rest={pzh_rest_off_u:.2}): front={:?}, rear={:?}",
        pzh_front.left_wheel_offsets,
        pzh_rear.left_wheel_offsets
    );
}

#[test]
fn high_drop_ten_blocks_never_tunnels_through_solid_ground() {
    let spec = load_abrams();
    struct ThickFloor {
        top_y: i32,
    }
    impl VoxelSolidQuery for ThickFloor {
        fn surface_height_below(&self, _x: f64, y_start: f64, _z: f64, max_drop: f64) -> Option<f64> {
            let top = f64::from(self.top_y);
            if top <= y_start + 1e-4 && (y_start - top) <= max_drop {
                Some(top)
            } else {
                None
            }
        }
        fn is_solid(&self, _bx: i32, by: i32, _bz: i32) -> bool {
            by < self.top_y
        }
    }
    let world = ThickFloor { top_y: 64 };
    let mut state = VehicleChassisState::new(&spec, DVec3::new(0.0, 74.0, 0.0), 0.0);
    for _ in 0..80 {
        step_chassis(
            &mut state,
            &DriveInput::default(),
            &spec,
            &world,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    assert!(
        state.pos.y >= 63.4 && state.pos.y <= 64.4,
        "10-block drop tunneled or bounced wildly: pos={:?} vel={:?}",
        state.pos,
        state.vel
    );
    assert!(
        state.vel.y.abs() < 0.5,
        "10-block drop should settle on ground: vel={:?}",
        state.vel
    );
}

#[test]
fn t55am_rests_level_and_reverse_steering_flips_and_t72_no_wall_pivot() {
    let terrain = TestTerrain::flat(64.0);
    // 1. T-55AM asymmetric forward roadwheel gap must sit level on flat ground (not +1.67 deg nose-up).
    let t55 = parse_vehicle_spec(include_str!(
        "../../../assets/vehicles/t55am/t55am.sector0.json"
    ))
    .expect("parse t55am");
    let mut t55_st = VehicleChassisState::new(&t55, DVec3::new(0.0, 64.0, 0.0), 0.0);
    for _ in 0..60 {
        step_chassis(
            &mut t55_st,
            &DriveInput::default(),
            &t55,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    assert!(
        t55_st.pitch_rad.to_degrees().abs() < 0.35,
        "T-55AM must rest level on flat ground, got {:.2} deg",
        t55_st.pitch_rad.to_degrees()
    );

    // 2. Abrams reversing with S + D (throttle < 0, steer > 0) must turn yaw positive (rear swings right).
    let abrams = load_abrams();
    let mut rev_st = VehicleChassisState::new(&abrams, DVec3::new(0.0, 64.0, 0.0), 0.0);
    let rev_right = DriveInput {
        throttle: -1.0,
        steer: 1.0,
        brake: false,
    };
    for _ in 0..30 {
        step_chassis(
            &mut rev_st,
            &rev_right,
            &abrams,
            &terrain,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    assert!(
        rev_st.yaw_rad > 0.15,
        "S+D reverse steering should produce positive yaw (rear swings right), got {:.3} rad",
        rev_st.yaw_rad
    );

    // 3. Non-neutral-steer T-72B3 pinned nose-first against a wall with W+D must not pivot in place.
    let t72 = parse_vehicle_spec(include_str!(
        "../../../assets/vehicles/t72b3/t72b3.sector0.json"
    ))
    .expect("parse t72b3");
    struct WallAtZ {
        base_y: i32,
        wall_z: i32,
    }
    impl VoxelSolidQuery for WallAtZ {
        fn surface_height_below(&self, _x: f64, y_start: f64, z: f64, max_drop: f64) -> Option<f64> {
            let h = if (z.floor() as i32) <= self.wall_z {
                f64::from(self.base_y + 4)
            } else {
                f64::from(self.base_y)
            };
            if h <= y_start + 1e-4 && (y_start - h) <= max_drop {
                Some(h)
            } else {
                None
            }
        }
        fn is_solid(&self, _bx: i32, by: i32, bz: i32) -> bool {
            by < self.base_y || (bz <= self.wall_z && by < self.base_y + 4)
        }
    }
    let wall = WallAtZ {
        base_y: 64,
        wall_z: -4,
    };
    let mut t72_st = VehicleChassisState::new(&t72, DVec3::new(0.0, 64.0, 0.35), 0.0);
    let drive_right = DriveInput {
        throttle: 1.0,
        steer: 1.0,
        brake: false,
    };
    for _ in 0..30 {
        step_chassis(
            &mut t72_st,
            &drive_right,
            &t72,
            &wall,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    assert!(
        t72_st.yaw_rad.abs() < 0.08,
        "non-neutral-steer T-72B3 pinned against wall must not pivot in place: yaw={:.3} rad",
        t72_st.yaw_rad
    );
}

#[test]
fn ice_surface_and_water_drag_affect_tracked_vehicles() {
    use sector0_vehicle_physics::SurfaceGripClass;
    struct SurfaceWorld {
        grip: SurfaceGripClass,
        water_y: Option<f64>,
    }
    impl VoxelSolidQuery for SurfaceWorld {
        fn surface_height_below(&self, _x: f64, y_start: f64, _z: f64, max_drop: f64) -> Option<f64> {
            if 64.0 <= y_start + 1e-4 && (y_start - 64.0) <= max_drop {
                Some(64.0)
            } else {
                None
            }
        }
        fn is_solid(&self, _bx: i32, by: i32, _bz: i32) -> bool {
            by < 64
        }
        fn surface_grip(&self, _x: i32, _y: i32, _z: i32) -> SurfaceGripClass {
            self.grip
        }
        fn water_surface_y(&self, _x: f64, _y_start: f64, _z: f64) -> Option<f64> {
            self.water_y
        }
    }
    let spec = load_abrams();
    let drive = DriveInput {
        throttle: 1.0,
        steer: 0.0,
        brake: false,
    };
    let dirt = SurfaceWorld {
        grip: SurfaceGripClass::Dirt,
        water_y: None,
    };
    let ice = SurfaceWorld {
        grip: SurfaceGripClass::Ice,
        water_y: None,
    };
    let water = SurfaceWorld {
        grip: SurfaceGripClass::Dirt,
        water_y: Some(65.3),
    };
    let mut s_dirt = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.0, 0.0), 0.0);
    let mut s_ice = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.0, 0.0), 0.0);
    let mut s_water = VehicleChassisState::new(&spec, DVec3::new(0.0, 64.0, 0.0), 0.0);
    for _ in 0..40 {
        step_chassis(&mut s_dirt, &drive, &spec, &dirt, 0.05, 4, MobilityModifiers::default());
        step_chassis(&mut s_ice, &drive, &spec, &ice, 0.05, 4, MobilityModifiers::default());
        step_chassis(&mut s_water, &drive, &spec, &water, 0.05, 4, MobilityModifiers::default());
    }
    assert!(
        s_ice.vel.length() < s_dirt.vel.length() * 0.85,
        "ice must reduce tracked acceleration: ice={:.2} vs dirt={:.2}",
        s_ice.vel.length(),
        s_dirt.vel.length()
    );
    assert!(
        s_water.vel.length() < s_dirt.vel.length() * 0.85,
        "deep water must add hydrodynamic drag: water={:.2} vs dirt={:.2}",
        s_water.vel.length(),
        s_dirt.vel.length()
    );
}

#[test]
fn abrams_full_throttle_inside_two_block_pit_never_bounces_or_catapults() {
    let spec = load_abrams();
    let left_track = spec.tracks_left.as_ref().expect("abrams has left track");
    let travel_up = left_track.suspension_travel_up + 1e-3;
    let travel_down = left_track.suspension_travel_down + 1e-3;

    for (label, x_half_width) in [
        ("standard_two_block_pit", 3.2_f64),
        ("narrow_wedged_two_block_pit", 1.95_f64),
    ] {
        let pit = TwoBlockPitTerrain {
            x_half_width: Some(x_half_width),
            stepped_entry: false,
        };
        let mut state = VehicleChassisState::new(&spec, DVec3::new(0.0, 62.0, 12.0), 0.0);

        // Settle cleanly onto pit floor (y = 62.0).
        for _ in 0..20 {
            step_chassis(
                &mut state,
                &DriveInput::default(),
                &spec,
                &pit,
                0.05,
                4,
                MobilityModifiers::default(),
            );
        }
        assert!(
            (state.pos.y - 62.0).abs() < 0.05,
            "{label}: failed to settle on pit floor: y={:.3}",
            state.pos.y
        );

        let phases = [
            // 1) Full throttle straight into sheer 2-block front wall.
            (
                120,
                DriveInput {
                    throttle: 1.0,
                    steer: 0.0,
                    brake: false,
                },
            ),
            // 2) Full throttle + steer to wedge corners/opposite flanks into pit walls.
            (
                80,
                DriveInput {
                    throttle: 1.0,
                    steer: 1.0,
                    brake: false,
                },
            ),
            // 3) Full reverse into sheer 2-block rear wall.
            (
                80,
                DriveInput {
                    throttle: -1.0,
                    steer: -0.5,
                    brake: false,
                },
            ),
        ];

        let mut max_vel_y = 0.0_f64;
        let mut max_y = state.pos.y;
        let mut min_y = state.pos.y;
        let mut max_abs_pitch_deg = 0.0_f32;
        let mut max_abs_roll_deg = 0.0_f32;

        for (ticks, input) in phases {
            for tick in 0..ticks {
                step_chassis(
                    &mut state,
                    &input,
                    &spec,
                    &pit,
                    0.05,
                    4,
                    MobilityModifiers::default(),
                );
                assert!(
                    state.pos.is_finite()
                        && state.vel.is_finite()
                        && state.angular_vel.is_finite()
                        && state.yaw_rad.is_finite()
                        && state.pitch_rad.is_finite()
                        && state.roll_rad.is_finite(),
                    "{label} tick={tick}: non-finite state: {state:?}"
                );
                assert!(
                    state
                        .left_wheel_offsets
                        .iter()
                        .chain(state.right_wheel_offsets.iter())
                        .all(|&o| o.is_finite() && o >= -travel_down && o <= travel_up),
                    "{label} tick={tick}: wheel offsets out of bounds: L={:?}, R={:?}",
                    state.left_wheel_offsets,
                    state.right_wheel_offsets
                );
                max_vel_y = max_vel_y.max(state.vel.y);
                max_y = max_y.max(state.pos.y);
                min_y = min_y.min(state.pos.y);
                max_abs_pitch_deg = max_abs_pitch_deg.max(state.pitch_rad.abs().to_degrees());
                max_abs_roll_deg = max_abs_roll_deg.max(state.roll_rad.abs().to_degrees());
            }
        }

        assert!(
            max_vel_y < 0.8,
            "{label}: tank hopped/bounced inside 2-block pit (max_vel_y={max_vel_y:.3} m/s >= 0.8)"
        );
        assert!(
            max_y < 62.75 && min_y > 61.4,
            "{label}: hull escaped or sank in 2-block pit: y in [{min_y:.3}, {max_y:.3}]"
        );
        assert!(
            state.pos.z > 6.0 && state.pos.z < 20.0 && state.pos.x.abs() < x_half_width + 0.5,
            "{label}: hull left 2-block pit bounds: pos={:?}",
            state.pos
        );
        assert!(
            max_abs_pitch_deg < 25.0 && max_abs_roll_deg < 20.0,
            "{label}: excessive pitch/roll rocking in pit: pitch={max_abs_pitch_deg:.1} deg, roll={max_abs_roll_deg:.1} deg"
        );
    }
}

#[test]
fn roadwheel_span_and_curb_conformity_keeps_track_pads_flush_on_blocks() {
    let abrams = load_abrams();
    let pzh = parse_vehicle_spec(include_str!(
        "../../../assets/vehicles/pzh_2000/pzh_2000.sector0.json"
    ))
    .expect("parse pzh_2000");
    let flat = TestTerrain::flat(64.0);

    // 1) Rest bottom compensation (±3.75 cm) places outer track pads flush on flat y = 64.0
    //    for both positive-rest (Abrams) and negative-rest (PzH 2000) hulls while preserving pos.y == 64.0.
    for (name, spec) in [("abrams", &abrams), ("pzh_2000", &pzh)] {
        let mut st = VehicleChassisState::new(spec, DVec3::new(0.0, 64.0, 0.0), 0.0);
        for _ in 0..40 {
            step_chassis(
                &mut st,
                &DriveInput::default(),
                spec,
                &flat,
                0.05,
                4,
                MobilityModifiers::default(),
            );
        }
        assert!(
            (st.pos.y - 64.0).abs() < 0.02,
            "{name}: flat settled pos.y drifted from 64.0: y={:.4}",
            st.pos.y
        );
        let side = spec.tracks_left.as_ref().expect("tracks_left");
        let half_t = side.link.size[1] * 0.5;
        let links = solve_track_links(side, &st.left_wheel_offsets, 0.0);
        let min_pad_y = links
            .iter()
            .filter(|l| l.local_pos.y < 10.0)
            .map(|l| st.pos.y + f64::from((l.local_pos.y - half_t) / spec.units_per_meter))
            .fold(f64::INFINITY, f64::min);
        assert!(
            (min_pad_y - 64.0).abs() < 0.02,
            "{name}: rendered outer track pad not flush on flat block (got {min_pad_y:.4} vs 64.0, offsets={:?})",
            st.left_wheel_offsets
        );
    }

    // 2) 2-point span bridging (0.33 / 0.67) catches a sharp curb corner at t = 0.33 between
    //    roadwheels #2 and #3 (missed by a midpoint-only probe) and lifts wheel #3 cleanly.
    let u_per_m = abrams.units_per_meter;
    let left_track = abrams.tracks_left.as_ref().expect("abrams tracks_left");
    let z2 = left_track.roadwheel_centers[2][2] / u_per_m;
    let z3 = left_track.roadwheel_centers[3][2] / u_per_m;
    let z_33 = z2 + 0.33 * (z3 - z2);
    let span_33_curb = TestTerrain {
        base_y: 64.0,
        step_z_range: Some((f64::from(z_33) - 0.04, f64::from(z_33) + 0.04, 0.30)),
        ramp_z_range: None,
        left_box_bump: None,
    };
    let mut span_st = VehicleChassisState::new(&abrams, DVec3::new(0.0, 64.0, 0.0), 0.0);
    for _ in 0..4 {
        step_chassis(
            &mut span_st,
            &DriveInput::default(),
            &abrams,
            &span_33_curb,
            0.05,
            4,
            MobilityModifiers::default(),
        );
    }
    assert!(
        span_st.left_wheel_offsets[3] > 0.8,
        "0.33 span bridge probe must lift wheel #3 over sharp off-center curb corner: offsets={:?}",
        span_st.left_wheel_offsets
    );

    // 3) Extended lateral probe (0.85 * half_w) detects an overhanging side curb strictly under
    //    the outer left track edge (x <= -1.55 m, beyond old 0.40 * half_w reach).
    let edge_curb = TestTerrain {
        base_y: 64.0,
        step_z_range: None,
        ramp_z_range: None,
        left_box_bump: Some((-1.55, -4.0, 4.0, 0.30)),
    };
    let mut edge_st = VehicleChassisState::new(&abrams, DVec3::new(0.0, 64.0, 0.0), 0.0);
    let mut peak_left_minus_right = f32::NEG_INFINITY;
    for _ in 0..6 {
        step_chassis(
            &mut edge_st,
            &DriveInput::default(),
            &abrams,
            &edge_curb,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        peak_left_minus_right = peak_left_minus_right
            .max(edge_st.left_wheel_offsets[3] - edge_st.right_wheel_offsets[3]);
    }
    assert!(
        peak_left_minus_right > 1.5 && edge_st.roll_rad < -0.01,
        "extended 0.85*half_w lateral probe must support overhanging left curb and roll right: peak_diff={peak_left_minus_right:.2}, roll={:.4}, L={:?}, R={:?}",
        edge_st.roll_rad,
        edge_st.left_wheel_offsets,
        edge_st.right_wheel_offsets
    );

    // 4) Climbing a 1-block curb with slope projection (/ up_y) + post-constraint visual resync
    //    keeps non-saturated grounded roadwheel track pads flush on the 65.0 block top.
    let curb_1m = TestTerrain {
        base_y: 64.0,
        step_z_range: Some((-15.0, -3.0, 1.0)),
        ramp_z_range: None,
        left_box_bump: None,
    };
    let mut climb_st = VehicleChassisState::new(&abrams, DVec3::new(0.0, 64.0, 3.0), 0.0);
    let slow_fwd = DriveInput {
        throttle: 0.65,
        steer: 0.0,
        brake: false,
    };
    let rest_bot_u =
        left_track.roadwheel_centers[0][1] - (left_track.roadwheel_radius + left_track.link.size[1]);
    let travel_up_u = left_track.suspension_travel_up;
    let travel_down_u = left_track.suspension_travel_down;
    let mut checked_pitched_pad = false;
    let mut max_pad_err = 0.0_f64;

    for _ in 0..160 {
        step_chassis(
            &mut climb_st,
            &slow_fwd,
            &abrams,
            &curb_1m,
            0.05,
            4,
            MobilityModifiers::default(),
        );
        if climb_st.pitch_rad > 0.05 {
            let rot = climb_st.rotation();
            for (i, c) in left_track.roadwheel_centers.iter().enumerate() {
                let off_u = climb_st.left_wheel_offsets[i];
                if off_u >= travel_up_u - 0.15 || off_u <= -travel_down_u + 0.15 {
                    continue;
                }
                let lx = -c[0] / u_per_m;
                let lz = c[2] / u_per_m;
                let pad_world = climb_st.pos
                    + (rot * Vec3::new(lx, (rest_bot_u + off_u) / u_per_m, lz)).as_dvec3();
                // Check wheels well onto the flat 65.0 curb plateau (away from the edge at -3.0).
                if pad_world.z < -3.6 && pad_world.z > -14.4 {
                    checked_pitched_pad = true;
                    max_pad_err = max_pad_err.max((pad_world.y - 65.0).abs());
                }
            }
        }
        if climb_st.pos.z < -7.5 {
            break;
        }
    }
    assert!(
        climb_st.pos.z < -7.0 && (climb_st.pos.y - 65.0).abs() < 0.25,
        "Abrams failed to climb cleanly onto 1-block curb: pos={:?}",
        climb_st.pos
    );
    assert!(
        checked_pitched_pad,
        "expected to inspect pitched roadwheels conforming atop 1-block curb"
    );
    assert!(
        max_pad_err < 0.04,
        "pitched roadwheel pad drifted from 65.0 curb surface: max_err={max_pad_err:.4} m"
    );
}

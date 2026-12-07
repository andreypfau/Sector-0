use glam::{DVec3, Quat};
use sector0_ballistics::{
    BoneWorldTransforms, ProjectileState, VehicleDamageState, resolve_vehicle_hit,
    step_damage_timers, step_projectile, trace_armor_layers, trigger_fpe,
};
use sector0_data::armor::ModuleKind;
use sector0_data::geo::{GeoModel, parse_geo_json};
use sector0_data::vehicle::{VehicleSpec, parse_vehicle_spec};
use sector0_protocol::messages::{ImpactKind, ServerMessage};
use sector0_protocol::{decode_server, encode_server};

const ABRAMS_GEO_JSON: &str =
    include_str!("../../../assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.geo.json");
const ABRAMS_SECTOR0_JSON: &str =
    include_str!("../../../assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json");

fn load_abrams() -> (GeoModel, VehicleSpec) {
    let geo = parse_geo_json(ABRAMS_GEO_JSON).expect("abrams geo should parse");
    let spec = parse_vehicle_spec(ABRAMS_SECTOR0_JSON).expect("abrams spec should parse");
    (geo, spec)
}

fn rest_bones(geo: &GeoModel, spec: &VehicleSpec) -> BoneWorldTransforms {
    BoneWorldTransforms::from_vehicle_pose(
        geo,
        spec,
        DVec3::ZERO,
        Quat::IDENTITY,
        0.0,
        0.0,
        0.0,
        0.0,
    )
}

#[test]
fn glancing_87_deg_apfsds_ricochets_cleanly_without_nan() {
    let (geo, spec) = load_abrams();
    let bones = rest_bones(&geo, &spec);
    let mut damage = VehicleDamageState::new(&spec);
    let apfsds = spec.find_shell("m829a4").unwrap();

    // Hit left bustle side (-X face at x = -(22.3 + 1.5)/16 = -1.4875 m) at 87 degrees off normal.
    let theta = 87.0_f64.to_radians();
    let ray_dir = DVec3::new(theta.cos(), 0.0, theta.sin()).normalize();
    let hit_point = DVec3::new(-1.4875, 2.09375, 1.8125);
    let ray_origin = hit_point - ray_dir * 0.45;

    let layers = trace_armor_layers(&spec, &bones, ray_origin, ray_dir);
    assert!(!layers.is_empty(), "expected ray to hit bustle_side_left");
    assert_eq!(
        spec.armor_plates[layers[0].plate_index].id,
        "bustle_side_left"
    );
    assert!(
        (layers[0].incidence_deg - 87.0).abs() < 0.25,
        "expected ~87 deg incidence, got {}",
        layers[0].incidence_deg
    );

    let outcome = resolve_vehicle_hit(
        &spec,
        &mut damage,
        &bones,
        apfsds,
        ray_origin,
        ray_dir,
        apfsds.muzzle_velocity_mps,
        42,
    )
    .expect("glancing hit should register");

    assert_eq!(outcome.kind, ImpactKind::Ricochet);
    let vel = outcome
        .ricochet_vel
        .expect("ricochet must return reflected velocity");
    assert!(vel.is_finite() && vel.length() > 100.0);
    assert!(vel.x < 0.0, "reflected shell should bounce back toward -X");
    assert!(outcome.xray.effective_armor_mm.is_finite());
    assert!(outcome.xray.penetration_mm.is_finite());
    assert!(outcome.xray.module_deltas.is_empty());
    assert!(!outcome.blowout_triggered);
    assert!(!outcome.detach_turret);
}

#[test]
fn heat_depletes_era_side_skirt_then_second_heat_penetrates_hull() {
    let (geo, spec) = load_abrams();
    let bones = rest_bones(&geo, &spec);
    let mut damage = VehicleDamageState::new(&spec);
    let heat = spec.find_shell("m830a1").unwrap();

    assert_eq!(damage.era_charges("hull_skirt_era_left_2"), 1);

    // Left ERA tile 2 is at x_geo = +28.4 -> world x = -1.775 m, y = 1.031 m, z = -1.531 m.
    // Directly behind it is hull_side_left (x = -0.9625 m) and fuel_tank_front_left (x = -0.719 m).
    let ray_origin = DVec3::new(-3.0, 0.94, -1.6);
    let ray_dir = DVec3::new(1.0, 0.0, 0.0);

    let layers = trace_armor_layers(&spec, &bones, ray_origin, ray_dir);
    let hit_ids: Vec<&str> = layers
        .iter()
        .map(|h| spec.armor_plates[h.plate_index].id.as_str())
        .collect();
    assert!(hit_ids.contains(&"hull_skirt_era_left_2"));
    assert!(hit_ids.contains(&"hull_side_left"));
    // No duplicate hit on the same plate.
    assert_eq!(
        hit_ids
            .iter()
            .filter(|&&id| id == "hull_skirt_era_left_2")
            .count(),
        1
    );

    // 1st HEAT hit: stopped by active ERA tile, depletes charge 1 -> 0.
    let first = resolve_vehicle_hit(
        &spec,
        &mut damage,
        &bones,
        heat,
        ray_origin,
        ray_dir,
        heat.muzzle_velocity_mps,
        7,
    )
    .expect("1st HEAT hit should resolve");

    assert_eq!(first.kind, ImpactKind::NonPenetration);
    assert_eq!(damage.era_charges("hull_skirt_era_left_2"), 0);
    let fuel_after_first = damage.find_module("fuel_tank_front_left").unwrap();
    assert_eq!(fuel_after_first.hp, fuel_after_first.max_hp);

    // 2nd HEAT hit on the exact same spot: ERA depleted, punches through skirt and hull_side_left.
    let second = resolve_vehicle_hit(
        &spec,
        &mut damage,
        &bones,
        heat,
        ray_origin,
        ray_dir,
        heat.muzzle_velocity_mps,
        8,
    )
    .expect("2nd HEAT hit should resolve");

    assert_eq!(second.kind, ImpactKind::Penetration);
    let fuel_after_second = damage.find_module("fuel_tank_front_left").unwrap();
    assert!(
        fuel_after_second.hp < fuel_after_second.max_hp,
        "2nd HEAT round should penetrate hull and damage fuel tank"
    );
}

#[test]
fn effective_thickness_penetrates_thin_rear_and_stops_on_thick_front_cheek() {
    let (geo, spec) = load_abrams();
    let bones = rest_bones(&geo, &spec);
    let mut damage = VehicleDamageState::new(&spec);
    let apfsds = spec.find_shell("m829a4").unwrap();

    // Thin rear hull shot into transmission & engine.
    let rear_hit = resolve_vehicle_hit(
        &spec,
        &mut damage,
        &bones,
        apfsds,
        DVec3::new(0.0, 0.95, 5.5),
        DVec3::new(0.0, 0.0, -1.0),
        apfsds.muzzle_velocity_mps,
        11,
    )
    .expect("rear hull shot should hit");
    assert_eq!(rear_hit.kind, ImpactKind::Penetration);
    assert!(!rear_hit.xray.spall_rays.is_empty());
    assert!(damage.find_module("transmission").unwrap().destroyed);
    assert!(damage.find_module("engine").unwrap().destroyed);
    assert!(!damage.mobility_factors().can_drive);

    // Thick front turret cheek composite shot at oblique angle.
    let mut front_damage = VehicleDamageState::new(&spec);
    let front_dir = DVec3::new(0.25, -0.05, 0.96).normalize();
    let cheek_target = DVec3::new(-1.05, 2.10, -1.70);
    let front_hit = resolve_vehicle_hit(
        &spec,
        &mut front_damage,
        &bones,
        apfsds,
        cheek_target - front_dir * 3.0,
        front_dir,
        apfsds.muzzle_velocity_mps,
        12,
    )
    .expect("front turret cheek shot should hit");

    assert!(
        matches!(
            front_hit.kind,
            ImpactKind::NonPenetration | ImpactKind::Ricochet
        ),
        "expected front composite cheek to stop/ricochet APFSDS, got {:?}",
        front_hit.kind
    );
    assert!(front_hit.xray.module_deltas.is_empty());
}

#[test]
fn abrams_bustle_blowout_vs_pierced_blast_door_and_hull_ammo_turret_toss() {
    let (geo, spec) = load_abrams();
    let bones = rest_bones(&geo, &spec);
    let apfsds = spec.find_shell("m829a4").unwrap();

    // 1) Side shot into bustle_ammo with intact turret_blast_door -> blowout venting, crew alive, no turret toss.
    let mut blowout_dmg = VehicleDamageState::new(&spec);
    let initial_bustle = blowout_dmg.bustle_ammo_count;
    assert!(initial_bustle > 0);

    let blowout_hit = resolve_vehicle_hit(
        &spec,
        &mut blowout_dmg,
        &bones,
        apfsds,
        DVec3::new(-3.0, 2.09375, 1.8125),
        DVec3::new(1.0, 0.0, 0.0),
        apfsds.muzzle_velocity_mps,
        21,
    )
    .expect("bustle side shot should hit");

    assert_eq!(blowout_hit.kind, ImpactKind::Blowout);
    assert!(blowout_hit.blowout_triggered);
    assert!(!blowout_hit.detach_turret);
    assert!(!blowout_hit.knocked_out_now);
    assert_eq!(blowout_hit.crew_blast_damage, 0.0);
    assert_eq!(blowout_dmg.bustle_ammo_count, 0);
    assert!(!blowout_dmg.turret_detached);
    assert!(!blowout_dmg.knocked_out);
    assert_eq!(blowout_dmg.surviving_crew_count(), 4);
    assert!(blowout_dmg.blowout_venting_s > 0.0);

    // Step through blowout venting duration; crew must stay unharmed.
    let mut finished = false;
    for _ in 0..200 {
        let ev = step_damage_timers(&mut blowout_dmg, 0.05);
        if ev.blowout_finished {
            finished = true;
            break;
        }
    }
    assert!(finished, "blowout venting should finish");
    assert_eq!(blowout_dmg.surviving_crew_count(), 4);

    // 2) Shot penetrating turret_blast_door into bustle_ammo -> catastrophic turret detachment.
    let mut pierced_dmg = VehicleDamageState::new(&spec);
    let door_target = DVec3::new(0.0, 2.09375, 0.90625);
    let pierced_dir = DVec3::new(0.7, 0.0, 0.7).normalize();
    let pierced_hit = resolve_vehicle_hit(
        &spec,
        &mut pierced_dmg,
        &bones,
        apfsds,
        door_target - pierced_dir * 3.0,
        pierced_dir,
        apfsds.muzzle_velocity_mps,
        22,
    )
    .expect("angled turret blast door shot should hit");

    assert_eq!(pierced_hit.kind, ImpactKind::TurretToss);
    assert!(pierced_hit.detach_turret);
    assert!(pierced_hit.knocked_out_now);
    assert!(pierced_hit.crew_blast_damage >= 100.0);
    assert!(pierced_dmg.turret_detached);
    assert!(pierced_dmg.knocked_out);
    assert_eq!(pierced_dmg.crew_alive_mask(), 0);
    assert_eq!(pierced_dmg.surviving_crew_count(), 0);
    assert!(!pierced_dmg.is_blast_door_intact("turret_blast_door"));

    // 3) Shot hitting hull_ammo -> catastrophic turret detachment.
    let mut hull_ammo_dmg = VehicleDamageState::new(&spec);
    let hull_ammo_hit = resolve_vehicle_hit(
        &spec,
        &mut hull_ammo_dmg,
        &bones,
        apfsds,
        DVec3::new(3.0, 0.875, 0.75),
        DVec3::new(-1.0, 0.0, 0.0),
        apfsds.muzzle_velocity_mps,
        23,
    )
    .expect("hull ammo shot should hit");

    assert_eq!(hull_ammo_hit.kind, ImpactKind::TurretToss);
    assert!(hull_ammo_hit.detach_turret);
    assert!(hull_ammo_hit.knocked_out_now);
    assert!(hull_ammo_hit.crew_blast_damage >= 100.0);
    assert!(hull_ammo_dmg.turret_detached);
    assert!(hull_ammo_dmg.knocked_out);
    assert_eq!(hull_ammo_dmg.hull_ammo_count, 0);
    assert_eq!(hull_ammo_dmg.crew_alive_mask(), 0);
    assert_eq!(hull_ammo_dmg.surviving_crew_count(), 0);
    for crew_id in ["driver", "gunner", "loader", "commander"] {
        let m = hull_ammo_dmg.find_module(crew_id).unwrap();
        assert!(
            m.destroyed && m.hp == 0.0,
            "{crew_id} must be destroyed on turret toss"
        );
    }
}

#[test]
fn module_failures_crew_swap_knockout_and_fuel_fire_fpe() {
    let (geo, spec) = load_abrams();
    let bones = rest_bones(&geo, &spec);
    let apfsds = spec.find_shell("m829a4").unwrap();
    let mut damage = VehicleDamageState::new(&spec);

    // 1) Kill gunner via turret right-side shot (gunner is at world x=+0.50, y=1.9375, z=-0.625).
    let hit_gunner = resolve_vehicle_hit(
        &spec,
        &mut damage,
        &bones,
        apfsds,
        DVec3::new(3.0, 1.9375, -0.625),
        DVec3::new(-1.0, 0.0, 0.0),
        apfsds.muzzle_velocity_mps,
        31,
    )
    .expect("gunner shot should hit");
    assert_eq!(hit_gunner.kind, ImpactKind::Penetration);
    assert!(!damage.is_crew_alive(ModuleKind::Gunner));
    assert!(!damage.knocked_out);
    assert!(damage.crew_swap_timer_s.is_some());
    assert!(!damage.firepower_factors().can_fire_main);

    // Step until crew swap finishes.
    let mut swapped = false;
    for _ in 0..400 {
        let ev = step_damage_timers(&mut damage, 0.05);
        if ev.crew_swap_completed {
            swapped = true;
            break;
        }
    }
    assert!(swapped, "loader or commander should swap into gunner seat");
    assert!(damage.crew_swap_timer_s.is_none());
    assert!(damage.is_crew_alive(ModuleKind::Gunner));
    assert!(damage.firepower_factors().can_fire_main);

    // Kill commander and driver -> surviving crew drops below 2 -> knocked_out.
    // Commander is at x=+0.50, y=2.0625, z=+0.0625.
    let _ = resolve_vehicle_hit(
        &spec,
        &mut damage,
        &bones,
        apfsds,
        DVec3::new(3.0, 2.0625, 0.0625),
        DVec3::new(-1.0, 0.0, 0.0),
        apfsds.muzzle_velocity_mps,
        32,
    );
    // Driver is at x=0.0, y=0.969, z=-2.125.
    let ko_hit = resolve_vehicle_hit(
        &spec,
        &mut damage,
        &bones,
        apfsds,
        DVec3::new(-3.0, 0.969, -2.125),
        DVec3::new(1.0, 0.0, 0.0),
        apfsds.muzzle_velocity_mps,
        33,
    )
    .expect("driver shot should hit");
    assert!(damage.surviving_crew_count() < 2);
    assert!(damage.knocked_out);
    assert!(ko_hit.knocked_out_now);

    // 2) Fuel tank ignition -> fire DoT -> FPE extinguishes fire.
    let mut fire_dmg = VehicleDamageState::new(&spec);
    let _ = resolve_vehicle_hit(
        &spec,
        &mut fire_dmg,
        &bones,
        apfsds,
        DVec3::new(-3.0, 0.94, -1.6),
        DVec3::new(1.0, 0.0, 0.0),
        apfsds.muzzle_velocity_mps,
        34,
    )
    .expect("fuel tank shot should hit");
    assert!(fire_dmg.fuel_fire_active);
    let driver_hp_before = fire_dmg.find_module("driver").unwrap().hp;
    let tick_ev = step_damage_timers(&mut fire_dmg, 1.0);
    assert!(tick_ev.fire_dot_applied > 0.0);
    assert!(fire_dmg.find_module("driver").unwrap().hp < driver_hp_before);

    let fpe_before = fire_dmg.fpe_charges;
    assert!(trigger_fpe(&mut fire_dmg));
    assert!(!fire_dmg.fuel_fire_active);
    assert_eq!(fire_dmg.fpe_charges, fpe_before - 1);
    assert!(!trigger_fpe(&mut fire_dmg));

    let after_fpe = step_damage_timers(&mut fire_dmg, 1.0);
    assert_eq!(after_fpe.fire_dot_applied, 0.0);
}

#[test]
fn xray_hitcam_and_pose_mirroring_work_with_rotated_turret_and_world_offset() {
    let (geo, spec) = load_abrams();
    // Place vehicle at (500, 64, -300), rotated 90 deg hull yaw, turret yaw +90 deg (aiming hull-left = -X_hull -> world -Z).
    let hull_pos = DVec3::new(500.0, 64.0, -300.0);
    let hull_rot = Quat::from_rotation_y(90.0_f32.to_radians());
    let turret_yaw = 90.0_f32.to_radians();
    let bones = BoneWorldTransforms::from_vehicle_pose(
        &geo, &spec, hull_pos, hull_rot, turret_yaw, 0.0, 0.0, 0.0,
    );

    // Check X-mirroring on hull_side_left: geo +X (+15.4 u) -> hull-local -X (-0.9625 m).
    // With hull yaw +90 deg (-Z_hull -> -X_world, -X_hull -> +Z_world): hull_side_left sits at world z = -300 + 0.9625.
    let hull_body_mat = bones.get("hull_body").expect("hull_body bone must exist");
    let left_pt_world = hull_body_mat.transform_point3(glam::Vec3::new(15.4, 15.25, 0.0));
    assert!(
        (left_pt_world.z - (-300.0 + 0.9625)).abs() < 0.05,
        "expected left hull side mirrored into world +Z under +90deg hull yaw, got {left_pt_world:?}"
    );

    // With hull yaw +90 and turret yaw +90 (total +180 deg relative to world -Z), turret faces world +Z,
    // so bustle faces world -Z (around z = -300 - 1.8125). Shoot bustle from world +X into bustle_side_left.
    let apfsds = spec.find_shell("m829a4").unwrap();
    let mut damage = VehicleDamageState::new(&spec);
    let target_world = DVec3::new(500.0, 64.0 + 2.09375, -300.0 - 1.8125);
    let hit = resolve_vehicle_hit(
        &spec,
        &mut damage,
        &bones,
        apfsds,
        target_world + DVec3::new(3.0, 0.0, 0.0),
        DVec3::new(-1.0, 0.0, 0.0),
        apfsds.muzzle_velocity_mps,
        99,
    )
    .expect("rotated turret bustle shot should hit");

    assert_eq!(hit.kind, ImpactKind::Blowout);
    assert!(hit.xray.path_points.len() >= 2);
    assert!(!hit.xray.spall_rays.is_empty());
    assert!(!hit.xray.module_deltas.is_empty());
    // Entry point in XRayHitMsg is hull-local (bounded within ~5m of vehicle origin, not 500m).
    assert!(
        hit.xray.entry_point[0].abs() < 6.0 && hit.xray.entry_point[2].abs() < 6.0,
        "expected hull-local X-ray entry_point, got {:?}",
        hit.xray.entry_point
    );

    // Must encode/decode cleanly via sector0_protocol.
    let bytes = encode_server(&ServerMessage::XRayHit(hit.xray.clone()))
        .expect("XRayHitMsg must satisfy sector0_protocol bounds and finite checks");
    let decoded = decode_server(&bytes).expect("XRayHitMsg must decode cleanly");
    assert_eq!(decoded, ServerMessage::XRayHit(hit.xray));
}

#[test]
fn projectile_flight_and_invalid_inputs_are_safe() {
    let (geo, spec) = load_abrams();
    let bones = rest_bones(&geo, &spec);
    let apfsds = spec.find_shell("m829a4").unwrap();
    let mut proj = ProjectileState::from_shell(
        DVec3::new(0.0, 10.0, 0.0),
        DVec3::new(0.0, 0.0, -1.0),
        apfsds,
    );
    let v0 = proj.vel.length();
    for _ in 0..20 {
        step_projectile(&mut proj, 0.05);
    }
    assert!(proj.pos.z < -1000.0);
    assert!(proj.pos.y < 10.0, "gravity should pull projectile down");
    assert!(proj.vel.length() < v0, "air drag should slow projectile");

    let mut damage = VehicleDamageState::new(&spec);
    assert!(
        resolve_vehicle_hit(
            &spec,
            &mut damage,
            &bones,
            apfsds,
            DVec3::NAN,
            DVec3::NEG_Z,
            1680.0,
            1,
        )
        .is_none()
    );
    assert!(
        resolve_vehicle_hit(
            &spec,
            &mut damage,
            &bones,
            apfsds,
            DVec3::ZERO,
            DVec3::ZERO,
            1680.0,
            1,
        )
        .is_none()
    );
    assert!(
        resolve_vehicle_hit(
            &spec,
            &mut damage,
            &bones,
            apfsds,
            DVec3::new(-3.0, 1.0, 0.0),
            DVec3::X,
            -10.0,
            1,
        )
        .is_none()
    );
    step_projectile(&mut proj, f32::NAN);
    assert!(proj.pos.is_finite());
}

#[test]
fn pose_elevation_rcws_flags_breached_door_persistence_and_turret_removal() {
    let (geo, spec) = load_abrams();
    let apfsds = spec.find_shell("m829a4").unwrap();

    // 1) Verify gun_mantlet pitch (+15 deg up) and rcws_gun pitch (+20 deg up) + rcws_mount yaw (+90 deg left).
    let posed = BoneWorldTransforms::from_vehicle_pose(
        &geo,
        &spec,
        DVec3::ZERO,
        Quat::IDENTITY,
        0.0,
        15.0_f32.to_radians(),
        90.0_f32.to_radians(),
        20.0_f32.to_radians(),
    );
    let barrel_mat = posed.get("barrel").unwrap();
    let muzzle_world = barrel_mat.transform_point3(glam::Vec3::new(0.0, 32.8, -92.92));
    // At 0 pitch, muzzle Y is 32.8/16 = 2.05 m; elevated +15 deg forward of mantlet pivot (-28 u) lifts muzzle +Y.
    assert!(
        muzzle_world.y > 2.8,
        "expected +15 deg gun pitch to elevate muzzle Y above 2.8m, got {muzzle_world:?}"
    );
    let rcws_mat = posed.get("rcws_gun").unwrap();
    let rcws_muzzle = rcws_mat.transform_point3(glam::Vec3::new(-9.6, 45.85, -21.6));
    let rcws_pivot = rcws_mat.transform_point3(glam::Vec3::new(-9.5, 45.2, -3.5));
    // With rcws_yaw = +90 deg (aiming left = -X) and rcws_pitch = +20 deg (up = +Y):
    assert!(
        rcws_muzzle.x < rcws_pivot.x - 0.5 && rcws_muzzle.y > rcws_pivot.y + 0.2,
        "expected RCWS +90 yaw / +20 pitch to point -X and +Y, got muzzle={rcws_muzzle:?} pivot={rcws_pivot:?}"
    );

    // 2) Verify prior breach of turret_blast_door makes a subsequent side bustle shot detonate catastrophically.
    let bones = rest_bones(&geo, &spec);
    let mut dmg = VehicleDamageState::new(&spec);
    // Hit turret_blast_door horizontally from left-to-right at z = 0.90625 (missing bustle_ammo at z >= 1.09).
    let door_only = resolve_vehicle_hit(
        &spec,
        &mut dmg,
        &bones,
        apfsds,
        DVec3::new(-3.0, 2.09375, 0.90625),
        DVec3::new(1.0, 0.0, 0.0),
        apfsds.muzzle_velocity_mps,
        51,
    )
    .expect("blast door side shot should hit");
    assert_eq!(door_only.kind, ImpactKind::Penetration);
    assert!(!dmg.is_blast_door_intact("turret_blast_door"));
    assert!(!dmg.turret_detached);

    // Now shoot bustle_ammo cleanly from the side: breached door -> turret toss!
    let followup = resolve_vehicle_hit(
        &spec,
        &mut dmg,
        &bones,
        apfsds,
        DVec3::new(-3.0, 2.09375, 1.8125),
        DVec3::new(1.0, 0.0, 0.0),
        apfsds.muzzle_velocity_mps,
        52,
    )
    .expect("followup bustle shot should hit");
    assert_eq!(followup.kind, ImpactKind::TurretToss);
    assert!(followup.detach_turret);
    assert!(followup.knocked_out_now);

    // 3) Verify state_flags, module_status_entries, and remove_bone_subtree.
    let flags = dmg.state_flags();
    assert_ne!(flags & sector0_protocol::messages::FLAG_TURRET_DETACHED, 0);
    assert_ne!(flags & sector0_protocol::messages::FLAG_KNOCKED_OUT, 0);
    assert_ne!(flags & sector0_protocol::messages::FLAG_FIRE_ACTIVE, 0);
    assert_eq!(dmg.module_status_entries().len(), spec.modules.len());

    let mut hulled_bones = rest_bones(&geo, &spec);
    hulled_bones.remove_bone_subtree(&geo, &spec.turret.yaw_bone);
    assert!(hulled_bones.get("hull_body").is_some());
    assert!(hulled_bones.get("turret").is_none());
    assert!(hulled_bones.get("bustle").is_none());
    assert!(hulled_bones.get("barrel").is_none());
}

#[test]
fn intact_blast_door_blocks_angled_spall_from_front_bustle_side_he_and_heat() {
    let (geo, spec) = load_abrams();
    let bones = rest_bones(&geo, &spec);

    // Fire into front edge of bustle_side_left angled slightly forward (-Z) so the main ray
    // clears turret_blast_door (z <= 0.9625 m) while its wide spall cone fans toward commander/loader.
    let dir = DVec3::new(0.992, 0.0, -0.125).normalize();
    let entry_target = DVec3::new(-1.30, 2.09375, 1.24);
    let origin = entry_target - dir * 2.0;

    for shell_id in ["m908_he", "m830a1"] {
        let shell = spec.find_shell(shell_id).unwrap();
        for seed in 100..108 {
            let mut dmg = VehicleDamageState::new(&spec);
            let outcome = resolve_vehicle_hit(
                &spec,
                &mut dmg,
                &bones,
                shell,
                origin,
                dir,
                shell.muzzle_velocity_mps,
                seed,
            )
            .expect("front bustle side shot should hit");

            assert!(
                dmg.is_blast_door_intact("turret_blast_door"),
                "main ray should clear turret_blast_door for {shell_id}"
            );
            assert!(
                !outcome.xray.spall_rays.is_empty(),
                "penetrating hit should emit spall rays inside bustle"
            );
            for ray in &outcome.xray.spall_rays {
                assert!(
                    ray.end[2] >= 0.84,
                    "spall ray leaked past intact turret_blast_door/turret_side ({shell_id}, seed={seed}): {:?}",
                    ray
                );
            }
            for crew_id in ["driver", "gunner", "loader", "commander"] {
                let c = dmg.find_module(crew_id).unwrap();
                assert_eq!(
                    c.hp, c.max_hp,
                    "crew `{crew_id}` should not be hit through intact blast door ({shell_id}, seed={seed})"
                );
            }
            assert_eq!(dmg.surviving_crew_count(), 4);
        }
    }
}

#[test]
fn rear_to_front_bustle_apfsds_piercing_blast_door_escalates_to_turret_toss() {
    let (geo, spec) = load_abrams();
    let bones = rest_bones(&geo, &spec);
    let apfsds = spec.find_shell("m829a4").unwrap();
    let mut dmg = VehicleDamageState::new(&spec);

    // Travels rear-to-front: bustle_rear -> bustle_ammo -> turret_blast_door.
    let outcome = resolve_vehicle_hit(
        &spec,
        &mut dmg,
        &bones,
        apfsds,
        DVec3::new(0.0, 2.09375, 4.0),
        DVec3::new(0.0, 0.0, -1.0),
        apfsds.muzzle_velocity_mps,
        77,
    )
    .expect("rear-to-front bustle shot should hit");

    assert_eq!(outcome.kind, ImpactKind::TurretToss);
    assert!(outcome.detach_turret);
    assert!(outcome.knocked_out_now);
    assert!(!outcome.blowout_triggered);
    assert!(outcome.crew_blast_damage >= 100.0);
    assert!(dmg.turret_detached);
    assert!(dmg.knocked_out);
    assert_eq!(dmg.blowout_venting_s, 0.0);
    assert_eq!(dmg.bustle_ammo_count, 0);
    assert!(!dmg.is_blast_door_intact("turret_blast_door"));
}

#[test]
fn grazing_outer_era_or_spaced_skirt_does_not_penetrate_or_spall_open_air() {
    let (geo, spec) = load_abrams();
    let bones = rest_bones(&geo, &spec);
    let apfsds = spec.find_shell("m829a4").unwrap();

    // 1) Graze ONLY outer ERA skirt (`hull_skirt_era_left_1` at x in [-1.844, -1.706], z in [-3.513, -2.363])
    //    at ~37 deg incidence outward (-X) into open air without striking any hull plate or internal module.
    let era_dir = DVec3::new(-0.8, 0.0, 0.6).normalize();
    let era_origin = DVec3::new(-1.35, 1.03125, -3.20);
    let era_layers = trace_armor_layers(&spec, &bones, era_origin, era_dir);
    assert_eq!(era_layers.len(), 1, "expected ray to graze only ERA skirt");
    assert_eq!(
        spec.armor_plates[era_layers[0].plate_index].id,
        "hull_skirt_era_left_1"
    );
    assert!(era_layers[0].incidence_deg < 40.0);

    let mut era_dmg = VehicleDamageState::new(&spec);
    let era_outcome = resolve_vehicle_hit(
        &spec,
        &mut era_dmg,
        &bones,
        apfsds,
        era_origin,
        era_dir,
        apfsds.muzzle_velocity_mps,
        301,
    )
    .expect("grazing ERA skirt hit should resolve");
    assert_eq!(
        era_outcome.kind,
        ImpactKind::NonPenetration,
        "grazing only outer ERA skirt into open air must not report Penetration"
    );
    assert!(
        era_outcome.xray.spall_rays.is_empty(),
        "grazing only outer ERA skirt must not spray open-air spall cone: {:?}",
        era_outcome.xray.spall_rays
    );
    assert!(era_outcome.xray.module_deltas.is_empty());

    // 2) Graze ONLY outer Spaced skirt (`hull_skirt_spaced_left_4` at x in [-1.838, -1.713], z in [1.188, 3.688]).
    let spaced_dir = DVec3::new(-0.8, 0.0, 0.6).normalize();
    let spaced_origin = DVec3::new(-1.35, 1.125, 3.30);
    let spaced_layers = trace_armor_layers(&spec, &bones, spaced_origin, spaced_dir);
    assert_eq!(
        spaced_layers.len(),
        1,
        "expected ray to graze only spaced skirt"
    );
    assert_eq!(
        spec.armor_plates[spaced_layers[0].plate_index].id,
        "hull_skirt_spaced_left_4"
    );
    assert!(spaced_layers[0].incidence_deg < 40.0);

    let mut spaced_dmg = VehicleDamageState::new(&spec);
    let spaced_outcome = resolve_vehicle_hit(
        &spec,
        &mut spaced_dmg,
        &bones,
        apfsds,
        spaced_origin,
        spaced_dir,
        apfsds.muzzle_velocity_mps,
        302,
    )
    .expect("grazing spaced skirt hit should resolve");
    assert_eq!(
        spaced_outcome.kind,
        ImpactKind::NonPenetration,
        "grazing only outer spaced skirt into open air must not report Penetration"
    );
    assert!(
        spaced_outcome.xray.spall_rays.is_empty(),
        "grazing only outer spaced skirt must not spray open-air spall cone: {:?}",
        spaced_outcome.xray.spall_rays
    );
    assert!(spaced_outcome.xray.module_deltas.is_empty());
}

#[test]
fn abrams_side_survivability_blocks_single_heat_and_avoids_one_shot_spall_cookoff() {
    let (geo, spec) = load_abrams();
    let bones = rest_bones(&geo, &spec);
    let heat = spec.find_shell("m830a1").unwrap();
    let apfsds = spec.find_shell("m829a4").unwrap();

    // 1) Side HEAT shot aimed across mid-hull ERA right above hull_ammo (z = 12 u = 0.75 m, y = 14 u = 0.875 m)
    //    must be stopped by hull_skirt_era_right_3 rather than leaking through a gap to 1-shot hull_ammo.
    let mut heat_dmg = VehicleDamageState::new(&spec);
    let heat_hit = resolve_vehicle_hit(
        &spec,
        &mut heat_dmg,
        &bones,
        heat,
        DVec3::new(3.0, 0.875, 0.75),
        DVec3::new(-1.0, 0.0, 0.0),
        heat.muzzle_velocity_mps,
        401,
    )
    .expect("side HEAT shot should hit ERA skirt");
    assert_eq!(heat_hit.kind, ImpactKind::NonPenetration);
    assert!(!heat_dmg.knocked_out);
    assert!(!heat_dmg.turret_detached);
    assert_eq!(heat_dmg.find_module("hull_ammo").unwrap().hp, 185.0);

    // 2) Single penetrating APFSDS side-hull shot into center hull (z = 0.0, missing hull_ammo at z in [0.41, 1.09])
    //    must damage modules/crew realistically WITHOUT instant 1-shot knockout or turret toss.
    let mut center_dmg = VehicleDamageState::new(&spec);
    let center_hit = resolve_vehicle_hit(
        &spec,
        &mut center_dmg,
        &bones,
        apfsds,
        DVec3::new(3.0, 1.0, 0.0),
        DVec3::new(-1.0, 0.0, 0.0),
        apfsds.muzzle_velocity_mps,
        402,
    )
    .expect("center hull APFSDS shot should hit");
    assert_eq!(center_hit.kind, ImpactKind::Penetration);
    assert!(
        !center_dmg.knocked_out && !center_dmg.turret_detached,
        "single center-hull APFSDS missing hull_ammo must not 1-shot kill Abrams: crew={}, ammo_hp={}",
        center_dmg.surviving_crew_count(),
        center_dmg.find_module("hull_ammo").unwrap().hp
    );

    // 3) Lightweight ballistic shrapnel fragments chip exposed tracks (4..12 HP) and bounce off heavy armor.
    let mut frag_dmg = VehicleDamageState::new(&spec);
    let track_before = frag_dmg.find_module("right_track").unwrap().hp;
    let track_frag = sector0_ballistics::resolve_fragment_vehicle_hit(
        &spec,
        &mut frag_dmg,
        &bones,
        DVec3::new(3.0, 0.42, 0.0),
        DVec3::new(-1.0, 0.0, 0.0),
        4.0,
        403,
    )
    .expect("shrapnel fragment aimed at exposed lower track should hit");
    assert_eq!(track_frag.kind, ImpactKind::NonPenetration);
    let track_loss = track_before - frag_dmg.find_module("right_track").unwrap().hp;
    assert!(
        (4.0..=12.0).contains(&track_loss),
        "track shrapnel chip damage must be 4..12 HP, got {track_loss}"
    );
    assert!(!frag_dmg.knocked_out && !frag_dmg.turret_detached);

    // Shrapnel fragment hitting thick composite turret cheek deals ZERO internal damage.
    let cheek_frag = sector0_ballistics::resolve_fragment_vehicle_hit(
        &spec,
        &mut frag_dmg,
        &bones,
        DVec3::new(-1.05, 2.10, -4.0),
        DVec3::new(0.0, 0.0, 1.0),
        4.0,
        404,
    )
    .expect("shrapnel fragment aimed at turret cheek should hit");
    assert!(matches!(
        cheek_frag.kind,
        ImpactKind::NonPenetration | ImpactKind::Ricochet
    ));
    assert_eq!(frag_dmg.surviving_crew_count(), 4);
}

#[test]
fn front_upper_glacis_ricochets_apfsds_and_unextinguished_fire_cooks_off_hull_ammo() {
    let (geo, spec) = load_abrams();
    let bones = rest_bones(&geo, &spec);
    let apfsds = spec.find_shell("m829a4").unwrap();

    // 1) Horizontal front shot hitting the steeply sloped (~80.7 deg) Abrams upper glacis ricochets upward.
    let mut glacis_dmg = VehicleDamageState::new(&spec);
    let glacis_hit = resolve_vehicle_hit(
        &spec,
        &mut glacis_dmg,
        &bones,
        apfsds,
        DVec3::new(0.0, 1.28, -5.5),
        DVec3::new(0.0, 0.0, 1.0),
        apfsds.muzzle_velocity_mps,
        501,
    )
    .expect("front upper glacis shot should hit");
    assert_eq!(
        glacis_hit.kind,
        ImpactKind::Ricochet,
        "80.7 deg upper glacis should ricochet APFSDS, got {:?}",
        glacis_hit.kind
    );
    let refl = glacis_hit
        .ricochet_vel
        .expect("glacis ricochet must return reflected velocity");
    assert!(
        refl.y > 100.0 && refl.z > 0.0,
        "upper glacis ricochet must deflect upward & aft, got {refl:?}"
    );
    assert_eq!(glacis_dmg.surviving_crew_count(), 4);

    // 2) Unextinguished fuel fire cooks off hull_ammo into catastrophic turret detachment.
    let mut burn_dmg = VehicleDamageState::new(&spec);
    burn_dmg.fuel_fire_active = true;
    let mut detached_by_fire = false;
    for _ in 0..300 {
        let ev = step_damage_timers(&mut burn_dmg, 0.05);
        if ev.detach_turret {
            detached_by_fire = true;
            assert!(ev.knocked_out_now);
            break;
        }
    }
    assert!(
        detached_by_fire,
        "unextinguished fuel fire with live hull_ammo must eventually cook off and detach turret"
    );
    assert!(burn_dmg.turret_detached);
    assert!(burn_dmg.knocked_out);
    assert_eq!(burn_dmg.hull_ammo_count, 0);

    // 3) Shallow angled shot grazing an outer skirt + exterior track before striking hull_side_right
    //    at ~81 deg incidence must STILL ricochet off the main hull side instead of bypassing ricochet.
    let mut track_ricochet_dmg = VehicleDamageState::new(&spec);
    let theta = 81.5_f64.to_radians();
    let angled_dir = DVec3::new(-theta.cos(), 0.0, theta.sin()).normalize();
    let hull_side_pt = DVec3::new(0.9625, 0.72, -1.20);
    let track_ricochet = resolve_vehicle_hit(
        &spec,
        &mut track_ricochet_dmg,
        &bones,
        apfsds,
        hull_side_pt - angled_dir * 4.5,
        angled_dir,
        apfsds.muzzle_velocity_mps,
        502,
    )
    .expect("angled skirt+track+hull_side shot should hit");
    assert_eq!(
        track_ricochet.kind,
        ImpactKind::Ricochet,
        "grazing exterior track must not disable hull_side ricochet at 81.5 deg, got {:?}",
        track_ricochet.kind
    );
    assert_eq!(track_ricochet_dmg.surviving_crew_count(), 4);
}

#[test]
fn three_crew_autoloader_has_no_loader_reload_penalty_and_ready_rack_drains_first() {
    let (_geo, mut spec) = load_abrams();
    // Simulate a 3-crew autoloader tank (e.g. T-90M): remove Loader crew module, mark hull_ammo as ready-rack carousel.
    spec.modules
        .retain(|m| m.kind != sector0_data::armor::ModuleKind::Loader);
    for m in &mut spec.modules {
        if m.id == "bustle_ammo" {
            m.is_ready_rack = false;
        }
        if m.id == "hull_ammo" {
            m.is_ready_rack = true;
        }
    }

    let mut dmg = VehicleDamageState::new(&spec);
    let fp = dmg.firepower_factors();
    assert_eq!(
        fp.reload_time_mult, 1.0,
        "3-crew autoloader without Loader module must not receive 2x dead-loader reload penalty"
    );

    let initial_hull = dmg.hull_ammo_count;
    let initial_bustle = dmg.bustle_ammo_count;
    assert!(dmg.consume_main_ammo());
    assert_eq!(
        dmg.hull_ammo_count,
        initial_hull - 1,
        "ready-rack carousel (hull_ammo) must drain before reserve bustle_ammo"
    );
    assert_eq!(dmg.bustle_ammo_count, initial_bustle);
}

#[test]
fn aphe_detonates_spherically_inside_compartment_and_sets_xray_burst_point() {
    let (geo, spec) = load_abrams();
    let bones = rest_bones(&geo, &spec);
    let mut aphe = spec.find_shell("m829a4").unwrap().clone();
    aphe.id = "br412d_aphe".into();
    aphe.kind = sector0_data::ammo::ShellKind::Aphe;
    aphe.caliber_mm = 100.0;
    aphe.muzzle_velocity_mps = 887.0;
    aphe.pen_0deg_mm = 260.0;
    aphe.pen_60deg_mm = 105.0;
    aphe.explosive_mass_kg = 0.16;

    let mut dmg = VehicleDamageState::new(&spec);
    // Flanking 100mm APHE shot into Abrams 80mm hull side next to driver/crew (y=0.90m, z=-1.5m).
    let hit = resolve_vehicle_hit(
        &spec,
        &mut dmg,
        &bones,
        &aphe,
        DVec3::new(-3.2, 0.90, -1.5),
        DVec3::new(1.0, 0.0, 0.0),
        aphe.muzzle_velocity_mps,
        601,
    )
    .expect("flanking APHE shot into hull side should hit");

    assert_eq!(hit.kind, ImpactKind::Penetration);
    assert!(
        hit.xray.aphe_burst_point.is_some(),
        "penetrating APHE must populate xray.aphe_burst_point"
    );
    assert!(
        hit.xray.spall_rays.len() >= 12,
        "APHE 360-deg spherical burst must generate dense internal frag rays, got {}",
        hit.xray.spall_rays.len()
    );
    assert!(
        dmg.surviving_crew_count() < 4,
        "APHE spherical burst inside turret must injure/knock out crew"
    );
}

#[test]
fn heavy_he_on_thin_roof_triggers_overpressure_crew_knockout() {
    let (geo, spec) = load_abrams();
    let bones = rest_bones(&geo, &spec);
    let he = spec.find_shell("m908_he").unwrap();
    let mut dmg = VehicleDamageState::new(&spec);

    // Shoot straight down onto turret roof above crew compartment (thin ~38mm roof, unobstructed to crew).
    let hit = resolve_vehicle_hit(
        &spec,
        &mut dmg,
        &bones,
        he,
        DVec3::new(0.0, 5.0, -0.35),
        DVec3::new(0.0, -1.0, 0.0),
        he.muzzle_velocity_mps,
        602,
    )
    .expect("top-down HE shot on turret roof should hit");

    assert!(
        hit.overpressure_kill,
        "heavy HE (>=1.5 kg TNT) on thin crew roof must trigger overpressure_kill"
    );
    assert!(hit.xray.overpressure_kill);
    assert!(dmg.knocked_out, "overpressure must knock out crew/vehicle");
    assert_eq!(dmg.surviving_crew_count(), 0);
}

#[test]
fn cannon_barrel_destruction_sets_ruptured_flag_and_era_hit_sets_depleted_mask() {
    let (geo, spec) = load_abrams();
    let bones = rest_bones(&geo, &spec);
    let apfsds = spec.find_shell("m829a4").unwrap();
    let heat = spec.find_shell("m830a1").unwrap();

    // 1) Direct cannon shot hitting exposed barrel_tube (y=2.05m, z=-3.8m) ruptures barrel.
    let mut barrel_dmg = VehicleDamageState::new(&spec);
    let barrel_hit = resolve_vehicle_hit(
        &spec,
        &mut barrel_dmg,
        &bones,
        apfsds,
        DVec3::new(-2.0, 2.05, -3.8),
        DVec3::new(1.0, 0.0, 0.0),
        apfsds.muzzle_velocity_mps,
        603,
    )
    .expect("shot into exposed cannon barrel_tube must hit");
    assert!(barrel_hit.barrel_damaged_now);
    assert!(barrel_dmg.firepower_factors().barrel_ruptured);
    assert_ne!(
        barrel_dmg.state_flags() & sector0_protocol::messages::FLAG_BARREL_RUPTURED,
        0
    );

    // Field repair restores ruptured barrel to operational >= 65% HP and clears FLAG_BARREL_RUPTURED.
    let repaired = barrel_dmg.repair_damaged_modules();
    assert!(repaired >= 1);
    assert!(!barrel_dmg.firepower_factors().barrel_ruptured);
    assert_eq!(
        barrel_dmg.state_flags() & sector0_protocol::messages::FLAG_BARREL_RUPTURED,
        0
    );

    // 2) Shooting an ERA skirt sets its bit in era_depleted_mask and returns era_detonated_pos.
    let mut era_dmg = VehicleDamageState::new(&spec);
    assert_eq!(era_dmg.era_depleted_mask(&spec), 0);
    let era_hit = resolve_vehicle_hit(
        &spec,
        &mut era_dmg,
        &bones,
        heat,
        DVec3::new(3.0, 0.875, 0.75),
        DVec3::new(-1.0, 0.0, 0.0),
        heat.muzzle_velocity_mps,
        604,
    )
    .expect("side HEAT shot should hit ERA skirt");
    assert!(era_hit.era_detonated_pos.is_some());
    assert_ne!(era_dmg.era_depleted_mask(&spec), 0);
    assert!(!era_hit.hit_plate_bone.is_empty());
}

#[test]
fn realistic_m830a1_heat_and_m908_he_behavior_against_abrams_and_deco_tracing() {
    let (geo, spec) = load_abrams();
    let bones = rest_bones(&geo, &spec);
    let heat = spec.find_shell("m830a1").unwrap();
    let he = spec.find_shell("m908_he").unwrap();

    // 1) M830A1 HEAT-MP-T (480 mm CE) realistically CANNOT pen Abrams front composite cheek (962 mm CE).
    let mut dmg_front = VehicleDamageState::new(&spec);
    let cheek_hit = resolve_vehicle_hit(
        &spec,
        &mut dmg_front,
        &bones,
        heat,
        DVec3::new(-1.04, 2.11, -5.0),
        DVec3::new(0.0, 0.0, 1.0),
        heat.muzzle_velocity_mps,
        701,
    )
    .expect("front cheek shot must hit");
    assert_eq!(cheek_hit.kind, ImpactKind::NonPenetration);

    // 2) M830A1 cleanly penetrates Abrams turret side (319 mm CE < 480 mm CE).
    let mut dmg_side = VehicleDamageState::new(&spec);
    let side_hit = resolve_vehicle_hit(
        &spec,
        &mut dmg_side,
        &bones,
        heat,
        DVec3::new(-4.0, 2.0, -0.1),
        DVec3::new(1.0, 0.0, 0.0),
        heat.muzzle_velocity_mps,
        702,
    )
    .expect("turret side shot must hit");
    assert_eq!(
        side_hit.kind,
        ImpactKind::Penetration,
        "M830A1 (480mm CE) must penetrate Abrams turret side (319mm CE)"
    );

    // 3) M830A1 vs front ERA skirt: shot 1 strips ERA (non-pen), shot 2 penetrates depleted skirt + 80 mm hull side!
    let mut dmg_era = VehicleDamageState::new(&spec);
    let s1 = resolve_vehicle_hit(
        &spec,
        &mut dmg_era,
        &bones,
        heat,
        DVec3::new(-4.0, 0.98, -1.5),
        DVec3::new(1.0, 0.0, 0.0),
        heat.muzzle_velocity_mps,
        703,
    )
    .unwrap();
    assert_eq!(s1.kind, ImpactKind::NonPenetration);
    assert!(s1.era_detonated_pos.is_some());
    let s2 = resolve_vehicle_hit(
        &spec,
        &mut dmg_era,
        &bones,
        heat,
        DVec3::new(-4.0, 0.98, -1.5),
        DVec3::new(1.0, 0.0, 0.0),
        heat.muzzle_velocity_mps,
        704,
    )
    .unwrap();
    assert_eq!(
        s2.kind,
        ImpactKind::Penetration,
        "second M830A1 through depleted ERA skirt must cleanly penetrate"
    );

    // 4) M908 HE (75 mm / 3.4 kg TNT) mid front cheek fails without fake overpressure (blocked by 520 mm cheek).
    let mut dmg_he_cheek = VehicleDamageState::new(&spec);
    let he_cheek = resolve_vehicle_hit(
        &spec,
        &mut dmg_he_cheek,
        &bones,
        he,
        DVec3::new(-1.04, 2.11, -5.0),
        DVec3::new(0.0, 0.0, 1.0),
        he.muzzle_velocity_mps,
        705,
    )
    .unwrap();
    assert_eq!(he_cheek.kind, ImpactKind::NonPenetration);
    assert!(!he_cheek.overpressure_kill);

    // 5) M908 HE hitting exposed gunner_optics directly atop the 45 mm turret roof triggers realistic overpressure!
    let mut dmg_he_opt = VehicleDamageState::new(&spec);
    let he_opt = resolve_vehicle_hit(
        &spec,
        &mut dmg_he_opt,
        &bones,
        he,
        DVec3::new(0.75, 2.47, -5.0),
        DVec3::new(0.0, 0.0, 1.0),
        he.muzzle_velocity_mps,
        706,
    )
    .expect("shot into gunner_optics atop turret roof should hit");
    assert!(
        he_opt.overpressure_kill && dmg_he_opt.knocked_out,
        "3.4 kg M908 HE detonating on gunner_optics directly over 45 mm roof must overpressure crew"
    );

    // 6) Abrams collects 61 breakable decorative cubes (<= 64) and tracing a bustle bar hits only local cube(s).
    let deco = geo.collect_destructible_deco_cubes();
    assert_eq!(
        deco.len(),
        61,
        "Abrams should expose 61 deterministic deco bits"
    );
    let deco_hits = sector0_ballistics::trace_deco_cubes(
        &deco,
        0,
        &bones,
        DVec3::new(0.0, 2.15, 5.5),
        DVec3::new(0.0, 0.0, -1.0),
        5.0,
    );
    assert!(
        !deco_hits.is_empty() && deco_hits.len() <= 4,
        "single rear bustle shot should break only 1..4 rack bars along the ray, got {}",
        deco_hits.len()
    );
}

fn load_vehicle_pack(id: &str) -> (GeoModel, VehicleSpec) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/vehicles")
        .join(id);
    let geo_str = std::fs::read_to_string(dir.join(format!("{id}.geo.json")))
        .unwrap_or_else(|e| panic!("failed to read {id}.geo.json: {e}"));
    let spec_str = std::fs::read_to_string(dir.join(format!("{id}.sector0.json")))
        .unwrap_or_else(|e| panic!("failed to read {id}.sector0.json: {e}"));
    (
        parse_geo_json(&geo_str).unwrap_or_else(|e| panic!("failed to parse {id} geo: {e}")),
        parse_vehicle_spec(&spec_str).unwrap_or_else(|e| panic!("failed to parse {id} spec: {e}")),
    )
}

fn plate_world_center(spec: &VehicleSpec, bones: &BoneWorldTransforms, plate_id: &str) -> DVec3 {
    let plate = spec
        .armor_plates
        .iter()
        .find(|p| p.id == plate_id)
        .unwrap_or_else(|| panic!("missing armor plate `{plate_id}` in {}", spec.id));
    let mat = bones
        .get(&plate.parent_bone)
        .unwrap_or_else(|| panic!("missing bone `{}` in {}", plate.parent_bone, spec.id));
    mat.transform_point3(glam::Vec3::from_array(plate.center))
        .as_dvec3()
}

fn module_world_center(spec: &VehicleSpec, bones: &BoneWorldTransforms, module_id: &str) -> DVec3 {
    let module = spec
        .find_module(module_id)
        .unwrap_or_else(|| panic!("missing module `{module_id}` in {}", spec.id));
    let mat = bones
        .get(&module.parent_bone)
        .unwrap_or_else(|| panic!("missing bone `{}` in {}", module.parent_bone, spec.id));
    mat.transform_point3(glam::Vec3::from_array(module.center))
        .as_dvec3()
}

#[test]
fn t90m_relikt_era_carousel_turret_toss_bustle_blowout_and_autoloader() {
    let (_abrams_geo, abrams_spec) = load_abrams();
    let m830a1 = abrams_spec.find_shell("m830a1").unwrap();

    let (geo, spec) = load_vehicle_pack("t90m_proryv");
    let bones = rest_bones(&geo, &spec);
    let apfsds = spec.find_shell("3bm60_apfsds").unwrap();

    // 1) Relikt side skirt ERA stops M830A1 HEAT (480 mm CE < 65 * 7.5 = 487.5 mm CE),
    //    depletes its charge, then a 2nd M830A1 punches through cleanly.
    let mut era_dmg = VehicleDamageState::new(&spec);
    assert_eq!(
        era_dmg.firepower_factors().reload_time_mult,
        1.0,
        "3-crew T-90M autoloader must keep reload_time_mult == 1.0 without a Loader seat"
    );
    let era_center = plate_world_center(&spec, &bones, "hull_skirt_era_left_1");
    let ray_dir = DVec3::X;
    let ray_origin = era_center - ray_dir * 2.0;

    let hit1 = resolve_vehicle_hit(
        &spec,
        &mut era_dmg,
        &bones,
        m830a1,
        ray_origin,
        ray_dir,
        m830a1.muzzle_velocity_mps,
        901,
    )
    .expect("1st HEAT shot into T-90M Relikt must hit");
    assert_eq!(hit1.kind, ImpactKind::NonPenetration);
    assert!(hit1.era_detonated_pos.is_some());
    assert_eq!(era_dmg.era_charges("hull_skirt_era_left_1"), 0);

    let hit2 = resolve_vehicle_hit(
        &spec,
        &mut era_dmg,
        &bones,
        m830a1,
        ray_origin,
        ray_dir,
        m830a1.muzzle_velocity_mps,
        902,
    )
    .expect("2nd HEAT shot through depleted Relikt must hit");
    assert_eq!(hit2.kind, ImpactKind::Penetration);

    // 2) Hitting hull_carousel_ammo triggers catastrophic TurretToss.
    let mut carousel_dmg = VehicleDamageState::new(&spec);
    let carousel_center = module_world_center(&spec, &bones, "hull_carousel_ammo");
    let carousel_hit = resolve_vehicle_hit(
        &spec,
        &mut carousel_dmg,
        &bones,
        apfsds,
        carousel_center - DVec3::X * 3.0,
        DVec3::X,
        apfsds.muzzle_velocity_mps,
        903,
    )
    .expect("side shot into T-90M hull_carousel_ammo must hit");
    assert_eq!(carousel_hit.kind, ImpactKind::TurretToss);
    assert!(carousel_hit.detach_turret);
    assert!(carousel_dmg.turret_detached);
    assert!(carousel_dmg.knocked_out);

    // 3) Hitting bustle_ammo with intact turret_blast_door triggers Blowout without turret toss.
    let mut bustle_dmg = VehicleDamageState::new(&spec);
    let bustle_center = module_world_center(&spec, &bones, "bustle_ammo");
    let bustle_hit = resolve_vehicle_hit(
        &spec,
        &mut bustle_dmg,
        &bones,
        apfsds,
        bustle_center - DVec3::X * 3.0,
        DVec3::X,
        apfsds.muzzle_velocity_mps,
        904,
    )
    .expect("side shot into T-90M bustle_ammo must hit");
    assert_eq!(bustle_hit.kind, ImpactKind::Blowout);
    assert!(bustle_hit.blowout_triggered);
    assert!(!bustle_hit.detach_turret);
    assert!(!bustle_dmg.knocked_out);
    assert_eq!(bustle_dmg.surviving_crew_count(), 3);
    assert_eq!(bustle_dmg.firepower_factors().reload_time_mult, 1.0);
}

#[test]
fn leopard_2a7v_spaced_wedge_attenuates_heat_and_ammo_blowout_vs_turret_toss() {
    let (_abrams_geo, abrams_spec) = load_abrams();
    let m830a1 = abrams_spec.find_shell("m830a1").unwrap();

    let (geo, spec) = load_vehicle_pack("leopard_2a7v");
    let bones = rest_bones(&geo, &spec);
    let apfsds = spec.find_shell("dm63a1_apfsds").unwrap();

    // 1) Front shot into spaced turret cheek wedge attenuates & stops M830A1 HEAT.
    let mut wedge_dmg = VehicleDamageState::new(&spec);
    let wedge_center = plate_world_center(&spec, &bones, "turret_cheek_wedge_left");
    let wedge_origin = DVec3::new(wedge_center.x, wedge_center.y, wedge_center.z - 3.0);
    let layers = trace_armor_layers(&spec, &bones, wedge_origin, DVec3::Z);
    let layer_ids: Vec<&str> = layers
        .iter()
        .map(|h| spec.armor_plates[h.plate_index].id.as_str())
        .collect();
    assert!(
        layer_ids.contains(&"turret_cheek_wedge_left") && layer_ids.contains(&"turret_cheek_left"),
        "expected ray to traverse spaced wedge + composite cheek, got {layer_ids:?}"
    );
    let wedge_hit = resolve_vehicle_hit(
        &spec,
        &mut wedge_dmg,
        &bones,
        m830a1,
        wedge_origin,
        DVec3::Z,
        m830a1.muzzle_velocity_mps,
        911,
    )
    .expect("front shot into Leopard spaced wedge must hit");
    assert_eq!(wedge_hit.kind, ImpactKind::NonPenetration);
    assert!(
        wedge_hit.xray.effective_armor_mm > m830a1.pen_0deg_mm,
        "spaced wedge + composite cheek must exceed M830A1 penetration, got {} mm",
        wedge_hit.xray.effective_armor_mm
    );
    assert_eq!(wedge_dmg.surviving_crew_count(), 4);
    for m in &wedge_dmg.modules {
        if m.kind.is_crew() || matches!(m.kind, ModuleKind::Breech | ModuleKind::AmmoRack) {
            assert_eq!(
                m.hp, m.max_hp,
                "non-penetrating HEAT on Leopard wedge must not damage interior module {}",
                m.id
            );
        }
    }

    // 2) Hitting hull_front_ammo triggers TurretToss.
    let mut hull_dmg = VehicleDamageState::new(&spec);
    let hull_ammo_center = module_world_center(&spec, &bones, "hull_front_ammo");
    let hull_hit = resolve_vehicle_hit(
        &spec,
        &mut hull_dmg,
        &bones,
        apfsds,
        hull_ammo_center - DVec3::X * 3.0,
        DVec3::X,
        apfsds.muzzle_velocity_mps,
        912,
    )
    .expect("side shot into Leopard hull_front_ammo must hit");
    assert_eq!(hull_hit.kind, ImpactKind::TurretToss);
    assert!(hull_hit.detach_turret);
    assert!(hull_dmg.turret_detached);

    // 3) Hitting bustle_ammo with intact blast door triggers safe Blowout.
    let mut bustle_dmg = VehicleDamageState::new(&spec);
    let bustle_center = module_world_center(&spec, &bones, "bustle_ammo");
    let bustle_hit = resolve_vehicle_hit(
        &spec,
        &mut bustle_dmg,
        &bones,
        apfsds,
        bustle_center - DVec3::X * 3.0,
        DVec3::X,
        apfsds.muzzle_velocity_mps,
        913,
    )
    .expect("side shot into Leopard bustle_ammo must hit");
    assert_eq!(bustle_hit.kind, ImpactKind::Blowout);
    assert!(bustle_hit.blowout_triggered);
    assert!(!bustle_hit.detach_turret);
    assert_eq!(bustle_dmg.surviving_crew_count(), 4);
}

#[test]
fn t72b3_kontakt5_attenuates_heat_and_radiator_destruction_derates_without_fire_or_immobilize() {
    let (_abrams_geo, abrams_spec) = load_abrams();
    let m830a1 = abrams_spec.find_shell("m830a1").unwrap();
    let (_t55_geo, t55_spec) = load_vehicle_pack("t55am");
    let heat_100 = t55_spec.find_shell("3bk17m_heat").unwrap();

    let (geo, spec) = load_vehicle_pack("t72b3");
    let bones = rest_bones(&geo, &spec);
    let heat_125 = spec.find_shell("3bk18m_heat").unwrap();

    // 1) Kontakt-5 ERA on turret cheek attenuates & stops M830A1 HEAT and depletes ERA charge.
    let mut cheek_dmg = VehicleDamageState::new(&spec);
    let cheek_era_center = plate_world_center(&spec, &bones, "turret_cheek_era_left");
    let cheek_hit = resolve_vehicle_hit(
        &spec,
        &mut cheek_dmg,
        &bones,
        m830a1,
        cheek_era_center - DVec3::Z * 2.5,
        DVec3::Z,
        m830a1.muzzle_velocity_mps,
        921,
    )
    .expect("front shot into T-72B3 Kontakt-5 cheek must hit");
    assert_eq!(cheek_hit.kind, ImpactKind::NonPenetration);
    assert!(cheek_hit.era_detonated_pos.is_some());
    assert_eq!(cheek_dmg.era_charges("turret_cheek_era_left"), 0);

    // Kontakt-5 side skirt stops 390 mm HEAT on shot 1, then depleted skirt is penetrated on shot 2.
    let mut skirt_dmg = VehicleDamageState::new(&spec);
    let skirt_center = plate_world_center(&spec, &bones, "hull_skirt_era_k5_left");
    let skirt_origin = skirt_center - DVec3::X * 2.0;
    let s1 = resolve_vehicle_hit(
        &spec,
        &mut skirt_dmg,
        &bones,
        heat_100,
        skirt_origin,
        DVec3::X,
        heat_100.muzzle_velocity_mps,
        922,
    )
    .expect("1st HEAT shot into T-72B3 K-5 skirt must hit");
    assert_eq!(s1.kind, ImpactKind::NonPenetration);
    assert!(s1.era_detonated_pos.is_some());
    assert_eq!(skirt_dmg.era_charges("hull_skirt_era_k5_left"), 0);
    let s2 = resolve_vehicle_hit(
        &spec,
        &mut skirt_dmg,
        &bones,
        heat_100,
        skirt_origin,
        DVec3::X,
        heat_100.muzzle_velocity_mps,
        923,
    )
    .expect("2nd HEAT shot through depleted K-5 skirt must hit");
    assert_eq!(s2.kind, ImpactKind::Penetration);

    // 2) Destroying `radiator` (kind: Engine) with HEAT must NOT immobilize, NOT set
    //    FLAG_ENGINE_DISABLED, and NOT ignite a fuel fire, while derating engine_power_mult < 1.0.
    let mut rad_dmg = VehicleDamageState::new(&spec);
    // Aim horizontally through upper rear side at radiator height (y=20.2 u > engine top 18.4 u)
    // and z=44.5 u (behind engine rear 42.3 u), so only radiator is destroyed while engine stays intact.
    let rad_y = 20.2 / 16.0;
    let rad_z = 44.5 / 16.0;
    let rad_hit = resolve_vehicle_hit(
        &spec,
        &mut rad_dmg,
        &bones,
        heat_125,
        DVec3::new(-3.0, rad_y, rad_z),
        DVec3::X,
        heat_125.muzzle_velocity_mps,
        924,
    )
    .expect("side shot into T-72B3 radiator must hit");
    assert_eq!(rad_hit.kind, ImpactKind::Penetration);
    assert!(
        rad_dmg.find_module("radiator").unwrap().destroyed,
        "radiator module must be destroyed by direct HEAT jet"
    );
    assert!(
        !rad_dmg.find_module("engine").unwrap().destroyed,
        "main engine block must remain intact for isolated radiator test"
    );
    let mob = rad_dmg.mobility_factors();
    assert!(
        mob.can_drive,
        "destroying coolant radiator alone must NOT immobilize T-72B3"
    );
    assert!(
        mob.engine_power_mult < 1.0 && mob.engine_power_mult > 0.0,
        "destroyed radiator must derate engine_power_mult, got {}",
        mob.engine_power_mult
    );
    assert_eq!(
        rad_dmg.state_flags() & sector0_protocol::messages::FLAG_ENGINE_DISABLED,
        0,
        "destroyed radiator must NOT set FLAG_ENGINE_DISABLED"
    );
    assert!(
        !rad_dmg.fuel_fire_active,
        "puncturing coolant radiator with HEAT must NOT ignite an engine fuel fire"
    );
}

#[test]
fn t55am_aphe_internal_burst_and_dead_loader_doubles_reload_time() {
    let (geo, spec) = load_vehicle_pack("t55am");
    let bones = rest_bones(&geo, &spec);
    let aphe = spec.find_shell("br412d_aphe").unwrap();
    let apfsds = spec.find_shell("3bm25_apfsds").unwrap();

    // 1) BR-412D APHE penetrating side hull bursts internally after fuse delay, damaging multiple modules/crew.
    let mut burst_dmg = VehicleDamageState::new(&spec);
    let hit = resolve_vehicle_hit(
        &spec,
        &mut burst_dmg,
        &bones,
        aphe,
        DVec3::new(-3.0, 13.0 / 16.0, -21.0 / 16.0),
        DVec3::X,
        aphe.muzzle_velocity_mps,
        931,
    )
    .expect("BR-412D side hull shot on T-55AM must hit");
    assert!(
        matches!(hit.kind, ImpactKind::Penetration | ImpactKind::TurretToss),
        "expected APHE penetration/detonation, got {:?}",
        hit.kind
    );
    assert!(
        hit.xray.aphe_burst_point.is_some(),
        "BR-412D APHE must record an internal burst point"
    );
    assert!(
        hit.xray.spall_rays.len() >= 12,
        "APHE spherical burst must generate fragment rays, got {}",
        hit.xray.spall_rays.len()
    );
    assert!(
        hit.xray.module_deltas.len() >= 2,
        "APHE internal burst must damage multiple crew/modules, got {:?}",
        hit.xray.module_deltas
    );

    // 2) Killing T-55AM loader (4-crew manual loader) doubles reload_time_mult (~2.0).
    let mut loader_dmg = VehicleDamageState::new(&spec);
    assert!((loader_dmg.firepower_factors().reload_time_mult - 1.0).abs() < 1e-4);
    let loader_center = module_world_center(&spec, &bones, "loader");
    let loader_hit = resolve_vehicle_hit(
        &spec,
        &mut loader_dmg,
        &bones,
        apfsds,
        DVec3::new(loader_center.x + 3.0, loader_center.y, loader_center.z),
        DVec3::NEG_X,
        apfsds.muzzle_velocity_mps,
        932,
    )
    .expect("turret right-side shot into T-55AM loader must hit");
    assert_eq!(loader_hit.kind, ImpactKind::Penetration);
    assert!(
        !loader_dmg.is_crew_alive(ModuleKind::Loader),
        "T-55AM loader must be killed"
    );
    assert!(
        !loader_dmg.knocked_out,
        "T-55AM must stay operational (not knocked out) with 3 surviving crew"
    );
    assert!(
        (loader_dmg.firepower_factors().reload_time_mult - 2.0).abs() < 1e-4,
        "killing T-55AM loader must double reload_time_mult, got {}",
        loader_dmg.firepower_factors().reload_time_mult
    );
}

#[test]
fn single_bone_world_mat_matches_full_bone_hierarchy_for_all_bones() {
    let (geo, spec) = load_abrams();
    let pos = DVec3::new(12.5, -59.75, -34.25);
    let rot = Quat::from_euler(glam::EulerRot::YXZ, 0.73, -0.09, 0.06);
    let extras = sector0_ballistics::armor_trace::BonePoseExtras::default();
    let full = BoneWorldTransforms::from_vehicle_pose_with_extras(
        &geo, &spec, pos, rot, 0.85, 0.18, -1.12, 0.24, extras,
    );
    for bone in &geo.bones {
        let expected = full
            .get(&bone.name)
            .unwrap_or_else(|| panic!("full bones missing {}", bone.name));
        let single = BoneWorldTransforms::single_bone_world_mat(
            &geo, &spec, &bone.name, pos, rot, 0.85, 0.18, -1.12, 0.24, &extras,
        )
        .unwrap_or_else(|| panic!("single_bone_world_mat missing {}", bone.name));
        let max_diff = expected
            .to_cols_array()
            .into_iter()
            .zip(single.to_cols_array())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_diff < 1e-4,
            "single_bone_world_mat diverged on {}: max_diff={max_diff}",
            bone.name
        );
    }
}

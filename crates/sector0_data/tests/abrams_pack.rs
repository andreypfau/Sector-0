use sector0_data::geo::{GeoModel, parse_geo_json};
use sector0_data::validate::validate_vehicle_against_geo;
use sector0_data::vehicle::{VehicleSpec, parse_vehicle_spec};

const ABRAMS_GEO_JSON: &str =
    include_str!("../../../assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.geo.json");
const ABRAMS_SECTOR0_JSON: &str =
    include_str!("../../../assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json");

fn load_abrams() -> (GeoModel, VehicleSpec) {
    let geo = parse_geo_json(ABRAMS_GEO_JSON).expect("abrams .geo.json should parse");
    let spec = parse_vehicle_spec(ABRAMS_SECTOR0_JSON).expect("abrams .sector0.json should parse");
    (geo, spec)
}

#[test]
fn parses_and_validates_abrams_geo_and_sector0_spec() {
    let geo = parse_geo_json(ABRAMS_GEO_JSON).unwrap();
    let spec = parse_vehicle_spec(ABRAMS_SECTOR0_JSON).unwrap();
    assert!(geo.bones.len() >= 50);
    assert!(geo.total_cubes() >= 475);
    assert_eq!(spec.tracks_left.as_ref().unwrap().roadwheel_bones.len(), 7);
    assert_eq!(spec.tracks_right.as_ref().unwrap().roadwheel_bones.len(), 7);
    assert!(validate_vehicle_against_geo(&spec, &geo).is_ok());
}

#[test]
fn rejects_spec_referencing_missing_bone_or_negative_armor() {
    let geo = parse_geo_json(ABRAMS_GEO_JSON).unwrap();
    let mut spec = parse_vehicle_spec(ABRAMS_SECTOR0_JSON).unwrap();
    spec.armor_plates[0].parent_bone = "nonexistent_bone".into();
    spec.armor_plates[0].thickness_mm = -5.0;
    let errs = validate_vehicle_against_geo(&spec, &geo).unwrap_err();
    assert!(errs.len() >= 2);
}

#[test]
fn rejects_non_finite_duplicate_ids_and_broken_cross_references() {
    let (geo, mut spec) = load_abrams();
    spec.armor_plates[0].half_extents[0] = f32::NAN;
    let dup_id = spec.armor_plates[0].id.clone();
    spec.armor_plates[1].id = dup_id;
    spec.modules[0].blast_door_id = Some("hull_glacis_upper".into()); // not a blast door
    spec.weapons[0].ammo_ids.push("missing_shell".into());
    spec.headlights[0].dir = [0.0, 0.0, 0.0];
    let errs = validate_vehicle_against_geo(&spec, &geo).unwrap_err();
    assert!(errs.len() >= 5);
}

#[test]
fn rejects_bad_json_without_panicking() {
    assert!(parse_geo_json("{not json").is_err());
    assert!(parse_vehicle_spec("{\"format_version\":\"1.0\"}").is_err());
    assert!(parse_geo_json("{\"format_version\":\"1.12.0\",\"minecraft:geometry\":[]}").is_err());
}

#[test]
fn geo_bone_rotation_matches_bedrock_export_signs() {
    let (geo, _spec) = load_abrams();
    let glacis_upper = geo.find_bone("glacis_upper").unwrap();
    let q_upper = glacis_upper.rotation_quat();
    // Rearward vector +Z from pivot (0, 17.5, -62) must pitch UP (+Y) for upper glacis.
    let v_up = q_upper * glam::Vec3::new(0.0, 0.0, 10.0);
    assert!(
        v_up.y > 1.0,
        "expected glacis_upper to slope upward, got {v_up:?}"
    );

    let glacis_lower = geo.find_bone("glacis_lower").unwrap();
    let q_lower = glacis_lower.rotation_quat();
    // Rearward vector +Z from pivot (0, 17.5, -62) must slope DOWN (-Y) for lower glacis.
    let v_down = q_lower * glam::Vec3::new(0.0, 0.0, 10.0);
    assert!(
        v_down.y < -5.0,
        "expected glacis_lower to slope downward, got {v_down:?}"
    );

    let cheek_yaw = geo.find_bone("cheek_left_yaw").unwrap();
    let q_cheek = cheek_yaw.rotation_quat();
    // Outward left (+X in geo) must sweep rearward (+Z).
    let v_cheek = q_cheek * glam::Vec3::new(10.0, 0.0, 0.0);
    assert!(
        v_cheek.z > 3.0,
        "expected cheek_left_yaw to sweep back, got {v_cheek:?}"
    );

    let side_left = geo.find_bone("turret_side_left").unwrap();
    let q_side = side_left.rotation_quat();
    // Top (+Y above pivot) must lean inward (-X in geo).
    let v_side = q_side * glam::Vec3::new(0.0, 10.0, 0.0);
    assert!(
        v_side.x < -1.0,
        "expected turret_side_left to lean inward, got {v_side:?}"
    );
}

#[test]
fn abrams_spec_contains_blowout_crew_weapons_and_matching_bone_transforms() {
    let (geo, spec) = load_abrams();
    let bustle_ammo = spec.find_module("bustle_ammo").unwrap();
    assert!(bustle_ammo.blowout_panel);
    assert_eq!(
        bustle_ammo.blast_door_id.as_deref(),
        Some("turret_blast_door")
    );
    let hull_ammo = spec.find_module("hull_ammo").unwrap();
    assert!(!hull_ammo.blowout_panel);
    assert_eq!(spec.modules.iter().filter(|m| m.kind.is_crew()).count(), 4);
    assert_eq!(spec.seats.len(), 4);
    let main_gun = spec.find_weapon("m256_120mm").unwrap();
    assert!((main_gun.heat_per_shot - 0.24).abs() < 1e-6);
    assert!((main_gun.cool_rate_per_sec - 0.025).abs() < 1e-6);
    assert!(spec.find_weapon("coax_m240").is_some());
    assert!(spec.find_weapon("crows_m2").is_some());

    // Verify M1C optics clearance, softer torsion-bar suspension, and track mobility modules.
    assert!((spec.mobility.suspension_stiffness - 290.0).abs() < 1e-6);
    assert!((spec.mobility.suspension_damping - 52.0).abs() < 1e-6);
    let left = spec.tracks_left.as_ref().unwrap();
    let right = spec.tracks_right.as_ref().unwrap();
    assert!((left.suspension_travel_up - 6.2).abs() < 1e-6);
    assert!((right.suspension_travel_up - 6.2).abs() < 1e-6);
    assert!((left.suspension_travel_down - 5.0).abs() < 1e-6);
    assert!((right.suspension_travel_down - 5.0).abs() < 1e-6);

    let gunner_optic = spec
        .optics
        .iter()
        .find(|o| o.id == "gunner_primary")
        .unwrap();
    assert_eq!(gunner_optic.parent_bone, "gun_mantlet");
    assert_eq!(gunner_optic.pos, [-4.6, 33.0, -39.5]);
    let citv = spec
        .optics
        .iter()
        .find(|o| o.id == "commander_citv")
        .unwrap();
    assert_eq!(citv.pos, [11.5, 50.0, -15.5]);
    // Verify CITV anchor clears the highest CITV cap (45.2 u), RCWS (46.9 u), and front roof at +10 deg depression.
    assert!(citv.pos[1] >= 49.5);
    let crows_sight = spec
        .optics
        .iter()
        .find(|o| o.id == "rcws_crows_sight")
        .unwrap();
    assert_eq!(crows_sight.pos, [-6.85, 47.6, -10.5]);
    assert!(crows_sight.pos[1] > 47.0);

    let left_track = spec.find_module("left_track").unwrap();
    assert_eq!(left_track.parent_bone, "tracks_left");
    assert!((left_track.hp - 150.0).abs() < 1e-6);
    let right_track = spec.find_module("right_track").unwrap();
    assert_eq!(right_track.parent_bone, "tracks_right");
    assert!((right_track.hp - 150.0).abs() < 1e-6);

    // Verify full parent-chain rest transform on nested cheek_left places outer edge near Blockbench world bounds.
    let cheek_mat = geo.rest_bone_world_transform("cheek_left").unwrap();
    let cheek_bone = geo.find_bone("cheek_left").unwrap();
    let c0 = &cheek_bone.cubes[0];
    let outer_top_front = cheek_mat.transform_point3(glam::Vec3::new(
        c0.origin[0] + c0.size[0],
        c0.origin[1] + c0.size[1],
        c0.origin[2],
    ));
    assert!(
        outer_top_front.z > -35.0 && outer_top_front.z < -12.0,
        "unexpected cheek transformed z: {outer_top_front:?}"
    );
    assert!(
        outer_top_front.x > 15.0 && outer_top_front.x < 27.0,
        "unexpected cheek transformed x: {outer_top_front:?}"
    );

    assert_eq!(spec.smoke_launchers.len(), 2);
    for launcher in &spec.smoke_launchers {
        assert_eq!(launcher.dir, [0.0, 0.0, -1.0]);
    }
    let smoke_l_mat = geo.rest_bone_world_transform("smoke_left").unwrap();
    let smoke_l_world_dir = smoke_l_mat.transform_vector3(glam::Vec3::new(0.0, 0.0, -1.0));
    assert!(smoke_l_world_dir.x > 0.1 && smoke_l_world_dir.y > 0.3 && smoke_l_world_dir.z < -0.5);
    let smoke_r_mat = geo.rest_bone_world_transform("smoke_right").unwrap();
    let smoke_r_world_dir = smoke_r_mat.transform_vector3(glam::Vec3::new(0.0, 0.0, -1.0));
    assert!(smoke_r_world_dir.x < -0.1 && smoke_r_world_dir.y > 0.3 && smoke_r_world_dir.z < -0.5);
}

#[test]
fn validates_rcws_turret_and_shell_blast_radius_rules() {
    let (geo, mut spec) = load_abrams();
    // Kinetic shell with serde-default explosive_mass_kg = 0.0 and blast_radius_m = 0.0 is valid.
    spec.shells[0].explosive_mass_kg = 0.0;
    spec.shells[0].blast_radius_m = 0.0;
    assert!(validate_vehicle_against_geo(&spec, &geo).is_ok());

    // Explosive shell with blast_radius_m == 0.0 must fail.
    spec.shells[1].explosive_mass_kg = 2.0;
    spec.shells[1].blast_radius_m = 0.0;
    // RCWS pitch bone alone still enforces traverse rate > 0 and min < max pitch, plus engine_deck_arc_half_deg >= 0.
    spec.turret.rcws_yaw_bone = None;
    spec.turret.rcws_traverse_deg_per_sec = 0.0;
    spec.turret.rcws_min_pitch_deg = 15.0;
    spec.turret.rcws_max_pitch_deg = 10.0;
    spec.turret.engine_deck_arc_half_deg = -1.0;

    let errs = validate_vehicle_against_geo(&spec, &geo).unwrap_err();
    assert_eq!(errs.len(), 4, "expected 4 validation errors, got: {errs:?}");
}

#[test]
fn parses_multi_tank_optional_fields_and_defaults() {
    use sector0_data::armor::ModuleKind;
    use sector0_data::vehicle::{EngineKind, NationId, ReticleStyle};

    let (geo, spec) = load_abrams();
    assert_eq!(spec.nation, NationId::Usa);
    assert_eq!(spec.mobility.engine_kind, EngineKind::Turbine);
    assert!(spec.mobility.can_neutral_steer);
    assert!(spec.mobility.has_ess);
    assert!(spec.turret.rcws_stabilized);
    assert!(spec.find_module("bustle_ammo").unwrap().is_ready_rack);
    assert!(
        spec.modules
            .iter()
            .any(|m| m.kind == ModuleKind::CannonBarrel),
        "Abrams must define a CannonBarrel hitbox module"
    );
    assert!(
        spec.modules.iter().any(|m| m.kind == ModuleKind::Optics),
        "Abrams must define a gunner Optics hitbox module"
    );
    let gunner = spec
        .optics
        .iter()
        .find(|o| o.id == "gunner_primary")
        .unwrap();
    assert_eq!(gunner.flir_gen, 3);
    assert_eq!(gunner.reticle_style, ReticleStyle::NatoAbrams);
    assert!(!gunner.has_ir_spotlight);

    let cannon = spec.find_weapon("m256_120mm").unwrap();
    assert_eq!(cannon.default_shell_weights, vec![24, 10, 8]);
    let coax = spec.find_weapon("coax_m240").unwrap();
    assert_eq!(coax.mag_capacity, 200);
    assert_eq!(coax.reserve_ammo, 2000);
    assert!((coax.mag_reload_s - 5.5).abs() < 1e-4);
    let crows = spec.find_weapon("crows_m2").unwrap();
    assert_eq!(crows.mag_capacity, 100);
    assert_eq!(crows.reserve_ammo, 400);
    assert!((crows.mag_reload_s - 6.0).abs() < 1e-4);

    // Stripping optional new fields must still deserialize cleanly with backward-compatible defaults.
    let mut raw: serde_json::Value = serde_json::from_str(ABRAMS_SECTOR0_JSON).unwrap();
    let obj = raw.as_object_mut().unwrap();
    obj.remove("nation");
    let mob = obj.get_mut("mobility").unwrap().as_object_mut().unwrap();
    mob.remove("engine_kind");
    mob.remove("can_neutral_steer");
    mob.remove("has_ess");
    let minimal: VehicleSpec = serde_json::from_value(raw).unwrap();
    assert_eq!(minimal.nation, NationId::Usa);
    assert_eq!(minimal.mobility.engine_kind, EngineKind::Diesel);
    assert!(minimal.mobility.can_neutral_steer);
    assert!(!minimal.mobility.has_ess);
    assert!(validate_vehicle_against_geo(&minimal, &geo).is_ok());
}

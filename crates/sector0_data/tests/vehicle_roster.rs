use std::path::Path;

use sector0_data::geo::{GeoCube, is_destructible_deco_cube, parse_geo_json};
use sector0_data::validate::validate_vehicle_against_geo;
use sector0_data::vehicle::{EngineKind, NationId, parse_vehicle_spec};
use sector0_data::{
    CabRadioStyle, ChassisKind, DeployKind, GuidanceMode, MlrsFireMode, ModuleKind, PodReloadMode,
    ReticleStyle, ShellKind, VehicleClass, WeaponRole, WheelSide,
};

struct RosterCase {
    id: &'static str,
    nation: NationId,
    engine_kind: EngineKind,
    can_neutral_steer: bool,
    has_ess: bool,
    roadwheels: usize,
    crew_count: usize,
    main_shell_count: usize,
    gunner_flir_gen: u8,
    reticle_style: ReticleStyle,
    has_ir_spotlight: bool,
    has_hunter_killer: bool,
}

// Note: M1A2 SEPv3 Abrams defines `has_ess: true` (VEESS) in its pack and `abrams_pack.rs`.
const TANK_ROSTER: [RosterCase; 5] = [
    RosterCase {
        id: "m1a2_sepv3_abrams",
        nation: NationId::Usa,
        engine_kind: EngineKind::Turbine,
        can_neutral_steer: true,
        has_ess: true,
        roadwheels: 7,
        crew_count: 4,
        main_shell_count: 3,
        gunner_flir_gen: 3,
        reticle_style: ReticleStyle::NatoAbrams,
        has_ir_spotlight: false,
        has_hunter_killer: true,
    },
    RosterCase {
        id: "t90m_proryv",
        nation: NationId::Ru,
        engine_kind: EngineKind::Diesel,
        can_neutral_steer: false,
        has_ess: true,
        roadwheels: 6,
        crew_count: 3,
        main_shell_count: 3,
        gunner_flir_gen: 3,
        reticle_style: ReticleStyle::RuSosna,
        has_ir_spotlight: false,
        has_hunter_killer: true,
    },
    RosterCase {
        id: "leopard_2a7v",
        nation: NationId::De,
        engine_kind: EngineKind::Diesel,
        can_neutral_steer: true,
        has_ess: false,
        roadwheels: 7,
        crew_count: 4,
        main_shell_count: 3,
        gunner_flir_gen: 3,
        reticle_style: ReticleStyle::NatoLeopard,
        has_ir_spotlight: false,
        has_hunter_killer: true,
    },
    RosterCase {
        id: "t72b3",
        nation: NationId::Ru,
        engine_kind: EngineKind::Diesel,
        can_neutral_steer: false,
        has_ess: true,
        roadwheels: 6,
        crew_count: 3,
        main_shell_count: 3,
        gunner_flir_gen: 2,
        reticle_style: ReticleStyle::RuSosna,
        has_ir_spotlight: false,
        has_hunter_killer: false,
    },
    RosterCase {
        id: "t55am",
        nation: NationId::Ru,
        engine_kind: EngineKind::Diesel,
        can_neutral_steer: false,
        has_ess: true,
        roadwheels: 5,
        crew_count: 4,
        main_shell_count: 4,
        gunner_flir_gen: 0,
        reticle_style: ReticleStyle::RuTshsm,
        has_ir_spotlight: true,
        has_hunter_killer: false,
    },
];

#[test]
fn five_tank_roster_packs_validate_and_match_invariants() {
    let vehicles_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/vehicles");

    for case in &TANK_ROSTER {
        let dir = vehicles_root.join(case.id);
        let spec_str = std::fs::read_to_string(dir.join(format!("{}.sector0.json", case.id)))
            .unwrap_or_else(|e| panic!("failed to read {}.sector0.json: {e}", case.id));
        let geo_str = std::fs::read_to_string(dir.join(format!("{}.geo.json", case.id)))
            .unwrap_or_else(|e| panic!("failed to read {}.geo.json: {e}", case.id));

        let spec = parse_vehicle_spec(&spec_str)
            .unwrap_or_else(|e| panic!("failed to parse {} spec: {e}", case.id));
        let geo = parse_geo_json(&geo_str)
            .unwrap_or_else(|e| panic!("failed to parse {} geo: {e}", case.id));

        assert_eq!(
            validate_vehicle_against_geo(&spec, &geo),
            Ok(()),
            "{} must pass full geo validation",
            case.id
        );
        assert_eq!(spec.id, case.id);
        assert_eq!(spec.nation, case.nation, "{}: nation mismatch", case.id);
        assert_eq!(
            spec.mobility.engine_kind, case.engine_kind,
            "{}: engine_kind mismatch",
            case.id
        );
        assert_eq!(
            spec.mobility.can_neutral_steer, case.can_neutral_steer,
            "{}: can_neutral_steer mismatch",
            case.id
        );
        assert_eq!(
            spec.mobility.has_ess, case.has_ess,
            "{}: has_ess mismatch",
            case.id
        );
        assert_eq!(
            spec.tracks_left.as_ref().unwrap().roadwheel_bones.len(),
            case.roadwheels,
            "{}: left roadwheel count mismatch",
            case.id
        );
        assert_eq!(
            spec.tracks_right.as_ref().unwrap().roadwheel_bones.len(),
            case.roadwheels,
            "{}: right roadwheel count mismatch",
            case.id
        );
        assert_eq!(spec.vehicle_class, VehicleClass::Mbt);
        assert_eq!(spec.chassis_kind, ChassisKind::Tracked);
        assert!(spec.wheeled.is_none());
        assert!(spec.turret.detaches_on_cookoff);

        let crew_count = spec.modules.iter().filter(|m| m.kind.is_crew()).count();
        assert_eq!(
            crew_count, case.crew_count,
            "{}: crew count mismatch",
            case.id
        );

        let main_cannon = spec
            .weapons
            .iter()
            .find(|w| w.role == WeaponRole::MainCannon)
            .unwrap_or_else(|| panic!("{}: missing MainCannon weapon", case.id));
        assert_eq!(
            main_cannon.ammo_ids.len(),
            case.main_shell_count,
            "{}: main shell count mismatch",
            case.id
        );
        assert_eq!(
            main_cannon.default_shell_weights.len(),
            case.main_shell_count,
            "{}: default_shell_weights length mismatch",
            case.id
        );
        let weights_sum: u32 = main_cannon
            .default_shell_weights
            .iter()
            .map(|&w| u32::from(w))
            .sum();
        let ammo_cap_sum: u32 = spec
            .modules
            .iter()
            .filter(|m| m.kind == ModuleKind::AmmoRack)
            .map(|m| u32::from(m.ammo_capacity))
            .sum();
        assert_eq!(
            weights_sum, ammo_cap_sum,
            "{}: default_shell_weights sum ({weights_sum}) must equal total ammo_capacity ({ammo_cap_sum})",
            case.id
        );

        assert!(
            spec.modules
                .iter()
                .any(|m| m.kind == ModuleKind::AmmoRack && m.is_ready_rack),
            "{}: must define at least one is_ready_rack ammo module",
            case.id
        );
        assert!(
            spec.modules
                .iter()
                .any(|m| m.kind == ModuleKind::CannonBarrel),
            "{}: must define an exposed CannonBarrel module",
            case.id
        );
        assert!(
            spec.modules.iter().any(|m| m.kind == ModuleKind::Optics),
            "{}: must define an exposed Optics module",
            case.id
        );

        // Verify raw JSON explicitly specifies `flir_gen` and `reticle_style` on every optic.
        let raw: serde_json::Value = serde_json::from_str(&spec_str).unwrap();
        let raw_optics = raw["optics"]
            .as_array()
            .unwrap_or_else(|| panic!("{}: optics array missing in JSON", case.id));
        assert!(
            !raw_optics.is_empty(),
            "{}: optics must not be empty",
            case.id
        );
        for opt in raw_optics {
            assert!(
                opt.get("flir_gen").is_some(),
                "{}: optic {:?} must explicitly declare flir_gen",
                case.id,
                opt.get("id")
            );
            assert!(
                opt.get("reticle_style").is_some(),
                "{}: optic {:?} must explicitly declare reticle_style",
                case.id,
                opt.get("id")
            );
        }

        let gunner_optic = spec
            .optics
            .iter()
            .find(|o| o.id.contains("gunner"))
            .unwrap_or_else(|| panic!("{}: missing gunner optic", case.id));
        assert_eq!(
            gunner_optic.flir_gen, case.gunner_flir_gen,
            "{}: gunner flir_gen mismatch",
            case.id
        );
        assert_eq!(
            gunner_optic.reticle_style, case.reticle_style,
            "{}: gunner reticle_style mismatch",
            case.id
        );
        assert_eq!(
            spec.optics.iter().any(|o| o.has_ir_spotlight),
            case.has_ir_spotlight,
            "{}: has_ir_spotlight mismatch (should be true only on t55am)",
            case.id
        );

        let has_panoramic_hk = spec.optics.iter().any(|o| {
            (o.id.contains("commander") || o.id.contains("citv")) && (o.has_flir || o.has_lrf)
        });
        assert_eq!(
            has_panoramic_hk, case.has_hunter_killer,
            "{}: panoramic Hunter-Killer capability mismatch",
            case.id
        );
        assert_no_dropped_json_keys(case.id, &raw, &serde_json::to_value(&spec).unwrap());
    }
}

fn assert_no_dropped_json_keys(
    label: &str,
    original: &serde_json::Value,
    roundtripped: &serde_json::Value,
) {
    fn walk(label: &str, path: &str, orig: &serde_json::Value, rt: &serde_json::Value) {
        match (orig, rt) {
            (serde_json::Value::Object(o_map), serde_json::Value::Object(r_map)) => {
                for (k, o_val) in o_map {
                    let next_path = if path.is_empty() {
                        k.clone()
                    } else {
                        format!("{path}.{k}")
                    };
                    let r_val = r_map.get(k).unwrap_or_else(|| {
                        panic!("{label}: JSON key `{next_path}` was dropped during deserialization")
                    });
                    walk(label, &next_path, o_val, r_val);
                }
            }
            (serde_json::Value::Array(o_arr), serde_json::Value::Array(r_arr)) => {
                assert_eq!(
                    o_arr.len(),
                    r_arr.len(),
                    "{label}: array length mismatch at `{path}`"
                );
                for (i, (o_item, r_item)) in o_arr.iter().zip(r_arr.iter()).enumerate() {
                    walk(label, &format!("{path}[{i}]"), o_item, r_item);
                }
            }
            _ => {}
        }
    }
    walk(label, "", original, roundtripped);
}

fn load_vehicle_pack(
    id: &str,
) -> (
    sector0_data::geo::GeoModel,
    sector0_data::vehicle::VehicleSpec,
    serde_json::Value,
) {
    let vehicles_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/vehicles");
    let dir = vehicles_root.join(id);
    let spec_str = std::fs::read_to_string(dir.join(format!("{id}.sector0.json")))
        .unwrap_or_else(|e| panic!("failed to read {id}.sector0.json: {e}"));
    let geo_str = std::fs::read_to_string(dir.join(format!("{id}.geo.json")))
        .unwrap_or_else(|e| panic!("failed to read {id}.geo.json: {e}"));
    let raw: serde_json::Value = serde_json::from_str(&spec_str).unwrap();
    let spec =
        parse_vehicle_spec(&spec_str).unwrap_or_else(|e| panic!("failed to parse {id} spec: {e}"));
    let geo = parse_geo_json(&geo_str).unwrap_or_else(|e| panic!("failed to parse {id} geo: {e}"));
    (geo, spec, raw)
}

#[test]
fn artillery_and_mlrs_packs_validate_with_zero_dropped_keys() {
    // 1. PzH 2000 (tracked SPG, MRSI, no spade, Excalibur GPS + DM105 smoke)
    let (geo, pzh, raw) = load_vehicle_pack("pzh_2000");
    assert_eq!(validate_vehicle_against_geo(&pzh, &geo), Ok(()));
    assert_no_dropped_json_keys("pzh_2000", &raw, &serde_json::to_value(&pzh).unwrap());
    assert_eq!(pzh.vehicle_class, VehicleClass::Spg);
    assert_eq!(pzh.chassis_kind, ChassisKind::Tracked);
    assert_eq!(pzh.nation, NationId::De);
    assert_eq!(pzh.tracks_left.as_ref().unwrap().roadwheel_bones.len(), 7);
    assert_eq!(pzh.tracks_right.as_ref().unwrap().roadwheel_bones.len(), 7);
    assert!(pzh.wheeled.is_none());
    assert!(pzh.turret.detaches_on_cookoff);
    assert_eq!(pzh.deploy.as_ref().unwrap().kind, DeployKind::None);
    let pzh_if = pzh.indirect_fire.as_ref().unwrap();
    assert_eq!(pzh_if.mrsi_max_rounds, 3);
    assert_eq!(pzh_if.mlrs_mode, MlrsFireMode::None);
    let rh155 = pzh.find_weapon("rh155_l52").unwrap();
    assert_eq!(rh155.role, WeaponRole::ArtilleryHowitzer);
    assert!(rh155.role.is_primary());
    assert!(rh155.role.has_barrel_recoil());
    assert_eq!(rh155.recoil_impulse_kn_s, Some(52.0));
    let excalibur = pzh.find_shell("m982_excalibur_155").unwrap();
    assert_eq!(excalibur.kind, ShellKind::GuidedArtillery);
    assert!(excalibur.kind.is_explosive());
    assert_eq!(excalibur.propellant_charges.len(), 3);
    assert_eq!(
        excalibur.guidance.as_ref().unwrap().mode,
        GuidanceMode::GpsTerminalPn
    );
    let dm105 = pzh.find_shell("dm105_155_smoke").unwrap();
    assert_eq!(dm105.kind, ShellKind::SmokeShell);
    assert!(!dm105.kind.is_explosive());
    assert!(dm105.smoke_blocks_thermal);
    assert_eq!(pzh.optics[0].reticle_style, ReticleStyle::NatoArtillery);

    // 2. 2S19M2 Msta-S (tracked SPG, rear spade deploy, Krasnopol laser, 152mm brass casing)
    let (geo, msta, raw) = load_vehicle_pack("msta_s_2s19m2");
    assert_eq!(validate_vehicle_against_geo(&msta, &geo), Ok(()));
    assert_no_dropped_json_keys("msta_s_2s19m2", &raw, &serde_json::to_value(&msta).unwrap());
    assert_eq!(msta.vehicle_class, VehicleClass::Spg);
    assert_eq!(msta.chassis_kind, ChassisKind::Tracked);
    assert_eq!(msta.nation, NationId::Ru);
    assert_eq!(msta.tracks_left.as_ref().unwrap().roadwheel_bones.len(), 6);
    assert_eq!(msta.deploy.as_ref().unwrap().kind, DeployKind::RearSpade);
    assert_eq!(msta.deploy.as_ref().unwrap().animated_bones.len(), 1);
    assert!(
        msta.modules
            .iter()
            .any(|m| m.kind == ModuleKind::StabilizerJack)
    );
    assert!(
        msta.modules
            .iter()
            .any(|m| m.kind == ModuleKind::FireControlComputer)
    );
    let gun_2a64 = msta.find_weapon("2a64_152mm").unwrap();
    assert_eq!(
        gun_2a64.casing_model_id.as_deref(),
        Some("casing_152_brass")
    );
    let krasnopol = msta.find_shell("3of39_krasnopol_152").unwrap();
    assert_eq!(
        krasnopol.guidance.as_ref().unwrap().mode,
        GuidanceMode::LaserDesignatorPn
    );
    assert!((krasnopol.guidance.as_ref().unwrap().laser_capture_radius_m - 45.0).abs() < 1e-4);
    assert_eq!(msta.optics[0].reticle_style, ReticleStyle::RuArtillery);

    // 3. BM-21 Grad (wheeled 6x6 MLRS, creeping salvo, 4x10 pod, cab exclusion, zero engine_deck)
    let (geo, grad, raw) = load_vehicle_pack("bm21_grad");
    assert_eq!(validate_vehicle_against_geo(&grad, &geo), Ok(()));
    assert_no_dropped_json_keys("bm21_grad", &raw, &serde_json::to_value(&grad).unwrap());
    assert_eq!(grad.vehicle_class, VehicleClass::Mlrs);
    assert_eq!(grad.chassis_kind, ChassisKind::Wheeled);
    assert!(grad.tracks_left.is_none() && grad.tracks_right.is_none());
    assert_eq!(grad.turret.min_yaw_deg, Some(-102.0));
    assert_eq!(grad.turret.max_yaw_deg, Some(102.0));
    assert_eq!(grad.turret.engine_deck_min_pitch_deg, 0.0);
    assert_eq!(grad.turret.engine_deck_arc_half_deg, 0.0);
    assert!(!grad.turret.detaches_on_cookoff);
    let grad_wheeled = grad.wheeled.as_ref().unwrap();
    assert_eq!(grad_wheeled.wheels.len(), 6);
    assert_eq!(grad_wheeled.wheels[0].side, WheelSide::Left);
    assert_eq!(grad_wheeled.wheels[1].side, WheelSide::Right);
    assert_eq!(
        grad.deploy.as_ref().unwrap().kind,
        DeployKind::HydraulicOutriggers
    );
    let grad_if = grad.indirect_fire.as_ref().unwrap();
    assert_eq!(grad_if.mlrs_mode, MlrsFireMode::AreaCreepingSalvo);
    assert_eq!(grad_if.salvo_presets, vec![1, 6, 12, 20, 40]);
    assert!(grad_if.cab_exclusion_zone.is_some());
    assert!(grad_if.backblast.is_some());
    assert_eq!(
        grad_if.pod_reload.as_ref().unwrap().reload_mode,
        PodReloadMode::PerTube
    );
    let grad_launcher = grad.find_weapon("mlrs_9k51_40").unwrap();
    assert_eq!(grad_launcher.role, WeaponRole::MlrsLauncher);
    assert!(grad_launcher.role.is_primary());
    assert!(!grad_launcher.role.has_barrel_recoil());
    let grad_grid = grad_launcher.rocket_pod_grid.as_ref().unwrap();
    assert_eq!((grad_grid.rows, grad_grid.cols), (4, 10));
    let grad_rocket = grad.find_shell("9m22u_122_rocket").unwrap();
    assert_eq!(grad_rocket.kind, ShellKind::Rocket);
    assert!(grad_rocket.kind.is_explosive());
    assert!(grad_rocket.rocket_motor.is_some());
    assert_eq!(grad.optics[0].reticle_style, ReticleStyle::MlrsQuadrant);
    let grad_driver = grad
        .seats
        .iter()
        .find(|s| s.id == "driver_main")
        .expect("bm21_grad must define driver_main seat");
    let grad_gunner = grad
        .seats
        .iter()
        .find(|s| s.id == "gunner_override")
        .expect("bm21_grad must define gunner_override seat");
    assert!(
        grad_driver.is_enclosed,
        "bm21_grad driver_main must default to enclosed"
    );
    assert!(
        !grad_gunner.is_enclosed,
        "bm21_grad exterior gunner_override seat must be is_enclosed == false"
    );

    // 4. M142 HIMARS (wheeled 6x6 MLRS, multi-target GMLRS, 2x3 pod swap, zero engine_deck)
    let (geo, himars, raw) = load_vehicle_pack("m142_himars");
    assert_eq!(validate_vehicle_against_geo(&himars, &geo), Ok(()));
    assert_no_dropped_json_keys("m142_himars", &raw, &serde_json::to_value(&himars).unwrap());
    assert_eq!(himars.vehicle_class, VehicleClass::Mlrs);
    assert_eq!(himars.chassis_kind, ChassisKind::Wheeled);
    assert_eq!(himars.nation, NationId::Usa);
    assert_eq!(himars.turret.min_yaw_deg, Some(-165.0));
    assert_eq!(himars.turret.max_yaw_deg, Some(165.0));
    assert_eq!(himars.turret.engine_deck_min_pitch_deg, 0.0);
    assert_eq!(himars.turret.engine_deck_arc_half_deg, 0.0);
    assert!(!himars.turret.detaches_on_cookoff);
    assert!(!himars.deploy.as_ref().unwrap().can_fire_undeployed);
    let himars_if = himars.indirect_fire.as_ref().unwrap();
    assert_eq!(himars_if.mlrs_mode, MlrsFireMode::MultiTargetGmlrs);
    assert_eq!(himars_if.max_targets, 6);
    assert_eq!(
        himars_if.pod_reload.as_ref().unwrap().reload_mode,
        PodReloadMode::PodSwap
    );
    assert_eq!(
        himars_if.pod_reload.as_ref().unwrap().crane_bone.as_deref(),
        Some("reload_crane")
    );
    let pod6 = himars.find_weapon("mlrs_m142_pod6").unwrap();
    let grid6 = pod6.rocket_pod_grid.as_ref().unwrap();
    assert_eq!((grid6.rows, grid6.cols), (2, 3));
    assert_eq!(grid6.fire_order, vec![0, 5, 2, 3, 1, 4]);
    let gmlrs = himars.find_shell("m31_227_gmlrs").unwrap();
    assert_eq!(gmlrs.kind, ShellKind::GuidedRocket);
    assert!(gmlrs.kind.is_explosive());
    assert!(gmlrs.rocket_motor.is_some());
    assert_eq!(
        gmlrs.guidance.as_ref().unwrap().mode,
        GuidanceMode::GpsTerminalPn
    );
    assert!(
        himars
            .modules
            .iter()
            .any(|m| m.kind == ModuleKind::RocketPod)
    );
}

#[test]
fn weapon_role_and_shell_kind_helpers_cover_all_variants() {
    assert!(WeaponRole::MainCannon.is_primary());
    assert!(WeaponRole::ArtilleryHowitzer.is_primary());
    assert!(WeaponRole::MlrsLauncher.is_primary());
    assert!(!WeaponRole::CoaxMg.is_primary());
    assert!(!WeaponRole::RcwsMg.is_primary());

    assert!(WeaponRole::MainCannon.has_barrel_recoil());
    assert!(WeaponRole::ArtilleryHowitzer.has_barrel_recoil());
    assert!(!WeaponRole::MlrsLauncher.has_barrel_recoil());
    assert!(!WeaponRole::CoaxMg.has_barrel_recoil());
    assert!(!WeaponRole::RcwsMg.has_barrel_recoil());

    assert!(!ShellKind::Apfsds.is_explosive());
    assert!(!ShellKind::Bullet.is_explosive());
    assert!(!ShellKind::SmokeShell.is_explosive());
    assert!(ShellKind::He.is_explosive());
    assert!(ShellKind::Heat.is_explosive());
    assert!(ShellKind::Aphe.is_explosive());
    assert!(ShellKind::Rocket.is_explosive());
    assert!(ShellKind::GuidedRocket.is_explosive());
    assert!(ShellKind::GuidedArtillery.is_explosive());
}

#[test]
fn rejects_invalid_wheeled_deploy_indirect_fire_and_ordnance_constraints() {
    // Wheeled chassis missing `wheeled` block fails.
    let (geo, mut grad, _) = load_vehicle_pack("bm21_grad");
    grad.wheeled = None;
    let errs = validate_vehicle_against_geo(&grad, &geo).unwrap_err();
    assert!(
        errs.iter().any(|e| e.to_string().contains("wheeled")),
        "expected missing wheeled error, got {errs:?}"
    );

    // Invalid wheel module_id, steer bounds, deploy bone/phase, fire_order duplicate & OOB, yaw limits.
    let (geo, mut himars, _) = load_vehicle_pack("m142_himars");
    let wheeled = himars.wheeled.as_mut().unwrap();
    wheeled.max_steer_deg = 75.0;
    wheeled.min_intact_wheels_to_drive = 9;
    wheeled.wheels[0].module_id = "engine".into(); // not WheelTire
    himars.turret.min_yaw_deg = Some(100.0);
    himars.turret.max_yaw_deg = Some(-100.0);
    let deploy = himars.deploy.as_mut().unwrap();
    deploy.recoil_reduction_deployed = 1.5;
    deploy.undeployed_dispersion_mult = 0.5;
    deploy.animated_bones[0].bone = "missing_outrigger".into();
    deploy.animated_bones[0].phase_start = 0.8;
    deploy.animated_bones[0].phase_end = 0.5;
    himars
        .indirect_fire
        .as_mut()
        .unwrap()
        .backblast
        .as_mut()
        .unwrap()
        .dir = [0.0, 0.0, 0.0];
    himars
        .indirect_fire
        .as_mut()
        .unwrap()
        .pod_reload
        .as_mut()
        .unwrap()
        .crane_bone = Some("nonexistent_crane".into());
    let grid = himars.weapons[0].rocket_pod_grid.as_mut().unwrap();
    grid.fire_order = vec![0, 0, 9]; // duplicate + OOB
    himars.shells[0].max_flight_time_s = 0.0;
    himars.shells[0].projectile_render_scale = -1.0;
    himars.shells[0].rocket_motor.as_mut().unwrap().burn_time_s = 0.0;
    himars.shells[0].guidance.as_mut().unwrap().nav_constant = -2.0;

    let errs = validate_vehicle_against_geo(&himars, &geo).unwrap_err();
    assert!(
        errs.len() >= 14,
        "expected >= 14 validation errors, got {} ({errs:?})",
        errs.len()
    );

    // Tracked chassis missing tracks_left and non-increasing propellant charges fail.
    let (geo, mut pzh, _) = load_vehicle_pack("pzh_2000");
    pzh.tracks_left = None;
    pzh.shells[0].propellant_charges[1].muzzle_velocity_mps = 50.0; // less than charge 0 (55.0)
    let errs = validate_vehicle_against_geo(&pzh, &geo).unwrap_err();
    assert!(
        errs.len() >= 2,
        "expected >= 2 validation errors, got {errs:?}"
    );
}

#[test]
fn mlrs_cab_bones_excluded_from_deco_and_all_nine_packs_validate() {
    const ALL_NINE_VEHICLES: [&str; 9] = [
        "m1a2_sepv3_abrams",
        "t90m_proryv",
        "leopard_2a7v",
        "t72b3",
        "t55am",
        "pzh_2000",
        "msta_s_2s19m2",
        "bm21_grad",
        "m142_himars",
    ];

    for id in ALL_NINE_VEHICLES {
        let (geo, spec, _) = load_vehicle_pack(id);
        assert_eq!(
            validate_vehicle_against_geo(&spec, &geo),
            Ok(()),
            "{id} must pass validate_vehicle_against_geo"
        );
    }

    // Interactive cab bones must never be classified as breakable exterior deco.
    let slim_vertical_bar = GeoCube {
        origin: [0.0, 32.8, -25.2],
        size: [1.2, 8.6, 0.8],
        pivot: None,
        rotation: None,
        inflate: 0.0,
        mirror: false,
        uv: None,
    };
    assert!(!is_destructible_deco_cube("door_left", &slim_vertical_bar));
    assert!(!is_destructible_deco_cube("door_right", &slim_vertical_bar));
    assert!(!is_destructible_deco_cube(
        "steering_wheel",
        &slim_vertical_bar
    ));

    for id in ["bm21_grad", "m142_himars"] {
        let (geo, _, _) = load_vehicle_pack(id);
        for bone in ["cab", "door_left", "door_right", "steering_wheel"] {
            assert!(
                geo.find_bone(bone).is_some(),
                "{id}.geo.json must contain `{bone}` bone"
            );
        }
        let deco = geo.collect_destructible_deco_cubes();
        for cube in &deco {
            let lower = cube.parent_bone.to_ascii_lowercase();
            assert!(
                !lower.contains("steering_wheel")
                    && !lower.starts_with("door_")
                    && !lower.starts_with("radio_"),
                "{id}: interactive cab bone `{}` leaked into destructible deco cubes",
                cube.parent_bone
            );
        }
    }
}

#[test]
fn mlrs_vehicles_define_valid_cab_radio_panels() {
    let (_, abrams, _) = load_vehicle_pack("m1a2_sepv3_abrams");
    assert!(
        abrams.cab_radio.is_none(),
        "MBTs without cab radios must deserialize with cab_radio = None"
    );

    let cases = [
        (
            "bm21_grad",
            CabRadioStyle::RuAnalogAmber,
            [0.0f32, 30.5, -25.0],
            [3.5f32, 1.8, 1.1],
            [0.0f32, 0.12, 1.0],
        ),
        (
            "m142_himars",
            CabRadioStyle::UsaTacticalGreen,
            [-7.2f32, 30.8, -47.1],
            [3.4f32, 1.9, 1.1],
            [0.0f32, 0.12, 1.0],
        ),
    ];

    for (id, expected_style, expected_center, expected_half, expected_dir) in cases {
        let (geo, spec, raw) = load_vehicle_pack(id);
        assert_eq!(validate_vehicle_against_geo(&spec, &geo), Ok(()));
        assert_no_dropped_json_keys(id, &raw, &serde_json::to_value(&spec).unwrap());

        let radio = spec
            .cab_radio
            .as_ref()
            .unwrap_or_else(|| panic!("{id} must define cab_radio"));
        assert_eq!(radio.parent_bone, "cab");
        assert_eq!(radio.panel_bone, "radio_panel");
        assert_eq!(radio.style, expected_style);
        assert_eq!(radio.center_u, expected_center);
        assert_eq!(radio.half_extents_u, expected_half);
        assert_eq!(radio.facing_dir, expected_dir);

        let panel_bone = geo
            .find_bone("radio_panel")
            .unwrap_or_else(|| panic!("{id}.geo.json missing `radio_panel`"));
        assert_eq!(panel_bone.parent.as_deref(), Some("cab"));
        assert!(
            !panel_bone.cubes.is_empty(),
            "{id}: `radio_panel` must have 3D geometry cubes"
        );
        for child_name in ["radio_knob_vol", "radio_knob_tune", "radio_led"] {
            let child = geo
                .find_bone(child_name)
                .unwrap_or_else(|| panic!("{id}.geo.json missing `{child_name}`"));
            assert_eq!(
                child.parent.as_deref(),
                Some("radio_panel"),
                "{id}: `{child_name}` must be parented under `radio_panel`"
            );
            assert!(
                !child.cubes.is_empty(),
                "{id}: `{child_name}` must have at least one cube"
            );
        }
    }
}

#[test]
fn rejects_invalid_cab_radio_spec() {
    // Unknown cab_radio style or malformed JSON must return Err(DataError) on parse.
    let (_, _, mut raw) = load_vehicle_pack("bm21_grad");
    raw["cab_radio"] = serde_json::json!({
        "parent_bone": "cab",
        "panel_bone": "radio_panel",
        "center_u": [0.0, 30.5, -25.0],
        "half_extents_u": [3.5, 1.8, 1.1],
        "facing_dir": [0.0, 0.12, 1.0],
        "style": "neon_cyberpunk"
    });
    assert!(
        parse_vehicle_spec(&raw.to_string()).is_err(),
        "unknown cab_radio.style must fail parsing with DataError"
    );

    let (geo, base_grad, _) = load_vehicle_pack("bm21_grad");

    // NaN center_u
    let mut bad_nan = base_grad.clone();
    bad_nan.cab_radio.as_mut().unwrap().center_u[0] = f32::NAN;
    let errs = validate_vehicle_against_geo(&bad_nan, &geo).unwrap_err();
    assert!(
        errs.iter()
            .any(|e| e.to_string().contains("cab_radio.center_u")),
        "expected cab_radio.center_u error, got {errs:?}"
    );

    // Zero half_extents_u
    let mut bad_extents = base_grad.clone();
    bad_extents.cab_radio.as_mut().unwrap().half_extents_u[1] = 0.0;
    let errs = validate_vehicle_against_geo(&bad_extents, &geo).unwrap_err();
    assert!(
        errs.iter()
            .any(|e| e.to_string().contains("cab_radio.half_extents_u")),
        "expected cab_radio.half_extents_u error, got {errs:?}"
    );

    // Zero facing_dir
    let mut bad_dir = base_grad.clone();
    bad_dir.cab_radio.as_mut().unwrap().facing_dir = [0.0, 0.0, 0.0];
    let errs = validate_vehicle_against_geo(&bad_dir, &geo).unwrap_err();
    assert!(
        errs.iter()
            .any(|e| e.to_string().contains("cab_radio.facing_dir")),
        "expected cab_radio.facing_dir error, got {errs:?}"
    );

    // Missing panel_bone
    let mut bad_panel = base_grad.clone();
    bad_panel.cab_radio.as_mut().unwrap().panel_bone = "missing_radio_panel".into();
    let errs = validate_vehicle_against_geo(&bad_panel, &geo).unwrap_err();
    assert!(
        errs.iter()
            .any(|e| e.to_string().contains("cab_radio.panel_bone")),
        "expected cab_radio.panel_bone error, got {errs:?}"
    );

    // Missing parent_bone
    let mut bad_parent = base_grad;
    bad_parent.cab_radio.as_mut().unwrap().parent_bone = "missing_cab".into();
    let errs = validate_vehicle_against_geo(&bad_parent, &geo).unwrap_err();
    assert!(
        errs.iter()
            .any(|e| e.to_string().contains("cab_radio.parent_bone")),
        "expected cab_radio.parent_bone error, got {errs:?}"
    );

    // Radio bones must never be classified as breakable exterior deco.
    let tall_radio_cube = GeoCube {
        origin: [0.0, 29.0, -25.8],
        size: [1.0, 6.0, 1.0],
        pivot: None,
        rotation: None,
        inflate: 0.0,
        mirror: false,
        uv: None,
    };
    for bone in [
        "radio_panel",
        "radio_knob_vol",
        "radio_knob_tune",
        "radio_led",
    ] {
        assert!(!is_destructible_deco_cube(bone, &tall_radio_cube));
    }
}

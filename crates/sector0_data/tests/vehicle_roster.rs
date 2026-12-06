use std::path::Path;

use sector0_data::armor::ModuleKind;
use sector0_data::geo::parse_geo_json;
use sector0_data::validate::validate_vehicle_against_geo;
use sector0_data::vehicle::{EngineKind, NationId, ReticleStyle, WeaponRole, parse_vehicle_spec};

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
            spec.tracks_left.roadwheel_bones.len(),
            case.roadwheels,
            "{}: left roadwheel count mismatch",
            case.id
        );
        assert_eq!(
            spec.tracks_right.roadwheel_bones.len(),
            case.roadwheels,
            "{}: right roadwheel count mismatch",
            case.id
        );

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
    }
}

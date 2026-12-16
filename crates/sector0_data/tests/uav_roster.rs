use std::path::Path;

use sector0_data::ShellKind;
use sector0_data::geo::parse_geo_json;
use sector0_data::uav::{
    OrdnanceKind, PivotEntry, UavClass, UavHitZoneDestroyAction, UavSignalMode,
    parse_launcher_spec, parse_ordnance_spec, parse_uav_spec,
};
use sector0_data::validate::{
    validate_launcher_against_geo, validate_ordnance_against_geo, validate_uav_against_geo,
};

fn read_asset(rel_path: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets")
        .join(rel_path);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read asset `{}`: {e}", path.display()))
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

#[test]
fn all_uavs_launchers_and_ordnance_validate_against_geo_assets() {
    for id in [
        "shahed_136",
        "rq20_puma",
        "lancet_3",
        "fpv_quad_10",
        "mavic_3t",
    ] {
        let spec_str = read_asset(&format!("uav/{id}/{id}.uav.json"));
        let raw: serde_json::Value = serde_json::from_str(&spec_str).unwrap();
        let spec = parse_uav_spec(&spec_str).unwrap_or_else(|e| panic!("{id}: {e}"));
        let geo = parse_geo_json(&read_asset(&format!("uav/{id}/{id}.geo.json")))
            .unwrap_or_else(|e| panic!("{id} geo: {e}"));
        validate_uav_against_geo(&spec, &geo).unwrap_or_else(|e| panic!("{id}: {e:?}"));
        assert_no_dropped_json_keys(id, &raw, &serde_json::to_value(&spec).unwrap());
    }

    for id in ["shahed_launcher_rail", "lancet_3_catapult"] {
        let spec_str = read_asset(&format!("uav/{id}/{id}.launcher.json"));
        let raw: serde_json::Value = serde_json::from_str(&spec_str).unwrap();
        let spec = parse_launcher_spec(&spec_str).unwrap_or_else(|e| panic!("{id}: {e}"));
        let geo = parse_geo_json(&read_asset(&format!("uav/{id}/{id}.geo.json")))
            .unwrap_or_else(|e| panic!("{id} geo: {e}"));
        validate_launcher_against_geo(&spec, &geo).unwrap_or_else(|e| panic!("{id}: {e:?}"));
        assert_no_dropped_json_keys(id, &raw, &serde_json::to_value(&spec).unwrap());
    }

    for id in [
        "pg7vl_warhead",
        "og7v_warhead",
        "fiber_spool_module",
        "vog_17_drop",
        "hedp_drop_mun",
        "m67_frag_grenade",
        "f1_frag_grenade",
    ] {
        let spec_str = read_asset(&format!("ordnance/{id}/{id}.ordnance.json"));
        let raw: serde_json::Value = serde_json::from_str(&spec_str).unwrap();
        let spec = parse_ordnance_spec(&spec_str).unwrap_or_else(|e| panic!("{id}: {e}"));
        let geo = parse_geo_json(&read_asset(&format!("ordnance/{id}/{id}.geo.json")))
            .unwrap_or_else(|e| panic!("{id} geo: {e}"));
        validate_ordnance_against_geo(&spec, &geo).unwrap_or_else(|e| panic!("{id}: {e:?}"));
        assert_no_dropped_json_keys(id, &raw, &serde_json::to_value(&spec).unwrap());
    }
}

#[test]
fn all_nineteen_geo_models_parse_and_have_expected_bones() {
    let equipment_bones: [(&str, &[&str]); 5] = [
        (
            "ew_jammer_dome",
            &[
                "root",
                "chassis",
                "mag_base",
                "dome_fl",
                "dome_fr",
                "dome_rl",
                "dome_rr",
                "handle",
                "led_status",
            ],
        ),
        (
            "uav_tablet",
            &["root", "body", "screen", "ant_left", "ant_right"],
        ),
        (
            "fpv_goggles",
            &["root", "visor", "ant_patch", "ant_omni", "strap"],
        ),
        (
            "fpv_controller",
            &[
                "root",
                "body",
                "stick_left",
                "stick_right",
                "ant_left",
                "ant_right",
                "screen",
            ],
        ),
        (
            "mavic_rc",
            &["root", "body", "screen", "stick_left", "stick_right"],
        ),
    ];

    for (id, bones) in equipment_bones {
        let geo = parse_geo_json(&read_asset(&format!("equipment/{id}/{id}.geo.json")))
            .unwrap_or_else(|e| panic!("{id} geo: {e}"));
        assert_eq!(geo.identifier, format!("geometry.{id}"));
        for bone in bones {
            assert!(
                geo.find_bone(bone).is_some(),
                "{id}.geo.json missing expected bone `{bone}`"
            );
        }
    }
}

#[test]
fn uav_launcher_and_ordnance_match_specification_invariants() {
    // 1. Shahed-136 backward-compatible parse
    let shahed = parse_uav_spec(&read_asset("uav/shahed_136/shahed_136.uav.json")).unwrap();
    assert_eq!(shahed.class, UavClass::LoiteringHeavy);
    assert!(shahed.optics.is_none());
    assert!(shahed.quad.is_none());
    let shahed_wh = shahed.warhead.as_ref().unwrap();
    assert!((shahed_wh.tnt_eq_kg - 45.0).abs() < 1e-4);
    assert!((shahed_wh.blast_power - 14.5).abs() < 1e-4);
    assert_eq!(shahed_wh.max_crater_depth, 5);
    assert_eq!(shahed_wh.fragments.ground_count, 80);
    assert_eq!(shahed_wh.fragments.airburst_count, 96);
    assert_eq!(shahed.hitboxes.len(), 5);

    // 2. RQ-20 Puma
    let puma = parse_uav_spec(&read_asset("uav/rq20_puma/rq20_puma.uav.json")).unwrap();
    assert_eq!(puma.class, UavClass::ReconFixedWing);
    assert!(puma.warhead.is_none());
    assert!((puma.flight.cruise_speed_mps - 18.5).abs() < 1e-4);
    assert!((puma.flight.max_fuel_s - 240.0).abs() < 1e-4);
    assert!((puma.flight.cruise_alt_default_m - 75.0).abs() < 1e-4);
    assert!((puma.flight.loiter_orbit_radius_m - 90.0).abs() < 1e-4);
    assert!((puma.model.flir_engine_heat - 0.22).abs() < 1e-4);
    assert!((puma.radio_range_m - 6000.0).abs() < 1e-4);
    assert!((puma.ew_susceptibility - 0.55).abs() < 1e-4);
    let puma_opt = puma.optics.as_ref().unwrap();
    assert_eq!(puma_opt.camera_bone, "gimbal_pitch");
    assert_eq!(puma_opt.gimbal_yaw_bone.as_deref(), Some("gimbal_yaw"));
    assert_eq!(puma_opt.zoom_levels, vec![1.0, 4.0, 8.0, 16.0]);
    assert!(puma_opt.has_flir);
    assert!(puma_opt.has_lrf);
    assert_eq!(puma_opt.signal_mode, UavSignalMode::DigitalHd);
    assert!(
        puma.hitboxes
            .iter()
            .any(|h| h.id == "gimbal" && h.on_destroy == UavHitZoneDestroyAction::GimbalBlind)
    );

    // 3. Lancet-3 + Catapult
    let lancet = parse_uav_spec(&read_asset("uav/lancet_3/lancet_3.uav.json")).unwrap();
    assert_eq!(lancet.class, UavClass::LoiteringGuided);
    assert!((lancet.flight.cruise_speed_mps - 30.5).abs() < 1e-4);
    assert!((lancet.flight.dive_speed_max_mps - 83.0).abs() < 1e-4);
    assert_eq!(lancet.flight.max_waypoints, 4);
    assert!((lancet.radio_range_m - 4500.0).abs() < 1e-4);
    assert!((lancet.ew_susceptibility - 0.70).abs() < 1e-4);
    let lancet_opt = lancet.optics.as_ref().unwrap();
    assert_eq!(lancet_opt.camera_bone, "camera_nose");
    assert_eq!(lancet_opt.zoom_levels, vec![1.0, 2.0, 4.0]);
    assert!(!lancet_opt.has_flir);
    assert_eq!(lancet_opt.optical_lock_range_m, Some(420.0));
    assert_eq!(lancet_opt.optical_lock_cone_deg, Some(3.0));
    assert_eq!(lancet_opt.signal_mode, UavSignalMode::LancetCam);
    let kz6 = lancet.warhead.as_ref().unwrap();
    assert_eq!(kz6.shell_kind, ShellKind::Heat);
    assert!((kz6.pen_0deg_mm - 300.0).abs() < 1e-4);
    assert!((kz6.tnt_eq_kg - 3.0).abs() < 1e-4);
    assert!((kz6.blast_energy_frac - 0.80).abs() < 1e-4);

    let catapult = parse_launcher_spec(&read_asset(
        "uav/lancet_3_catapult/lancet_3_catapult.launcher.json",
    ))
    .unwrap();
    assert_eq!(catapult.uav_id, "lancet_3");
    assert!(catapult.backblast.is_none());
    assert!((catapult.model.rail_pitch_deg - 22.0).abs() < 1e-4);
    assert!((catapult.model.rail_slide_length_m - 1.85).abs() < 1e-4);

    // 4. FPV Quad 10"
    let fpv = parse_uav_spec(&read_asset("uav/fpv_quad_10/fpv_quad_10.uav.json")).unwrap();
    assert_eq!(fpv.class, UavClass::FpvQuad);
    assert!(fpv.warhead.is_none());
    assert!((fpv.radio_range_m - 1600.0).abs() < 1e-4);
    assert!((fpv.ew_susceptibility - 1.0).abs() < 1e-4);
    assert_eq!(
        fpv.optics.as_ref().unwrap().signal_mode,
        UavSignalMode::AnalogFpv
    );
    let fpv_q = fpv.quad.as_ref().unwrap();
    assert!((fpv_q.arming_min_dist_m - 2.5).abs() < 1e-4);
    assert!((fpv_q.max_speed_mps - 34.0).abs() < 1e-4);
    assert!((fpv_q.fiber_max_speed_mps - 26.0).abs() < 1e-4);
    assert!((fpv_q.fiber_max_length_m - 1800.0).abs() < 1e-4);
    assert!(fpv_q.supports_acro);
    assert!(fpv_q.supports_fiber_spool);
    assert_eq!(
        fpv_q.compatible_payloads,
        vec!["pg7vl_warhead", "og7v_warhead"]
    );

    // 5. Mavic 3T
    let mavic = parse_uav_spec(&read_asset("uav/mavic_3t/mavic_3t.uav.json")).unwrap();
    assert_eq!(mavic.class, UavClass::HoverReconBomber);
    assert!(mavic.warhead.is_none());
    assert!((mavic.radio_range_m - 2200.0).abs() < 1e-4);
    assert!((mavic.ew_susceptibility - 0.85).abs() < 1e-4);
    let mavic_opt = mavic.optics.as_ref().unwrap();
    assert_eq!(mavic_opt.zoom_levels, vec![1.0, 4.0, 12.0, 28.0]);
    assert!(mavic_opt.has_flir);
    assert!(mavic_opt.supports_nadir_toggle);
    let mavic_q = mavic.quad.as_ref().unwrap();
    assert!((mavic_q.max_speed_mps - 18.0).abs() < 1e-4);
    assert!(mavic_q.supports_hover_hold);
    assert!(!mavic_q.supports_fiber_spool);
    assert_eq!(mavic_q.max_drops, 2);
    assert_eq!(
        mavic_q.compatible_payloads,
        vec![
            "vog_17_drop",
            "hedp_drop_mun",
            "m67_frag_grenade",
            "f1_frag_grenade"
        ]
    );

    // 6. Ordnance specs
    let pg7 = parse_ordnance_spec(&read_asset(
        "ordnance/pg7vl_warhead/pg7vl_warhead.ordnance.json",
    ))
    .unwrap();
    assert_eq!(pg7.kind, OrdnanceKind::FpvWarhead);
    assert_eq!(pg7.shell_kind, Some(ShellKind::Heat));
    assert!((pg7.pen_0deg_mm - 500.0).abs() < 1e-4);

    let og7 = parse_ordnance_spec(&read_asset(
        "ordnance/og7v_warhead/og7v_warhead.ordnance.json",
    ))
    .unwrap();
    assert_eq!(og7.kind, OrdnanceKind::FpvWarhead);
    assert_eq!(og7.shell_kind, Some(ShellKind::He));
    assert_eq!(og7.fragments.as_ref().unwrap().ground_count, 60);

    let spool = parse_ordnance_spec(&read_asset(
        "ordnance/fiber_spool_module/fiber_spool_module.ordnance.json",
    ))
    .unwrap();
    assert_eq!(spool.kind, OrdnanceKind::FiberSpool);
    assert_eq!(spool.fiber_length_m, Some(1800.0));

    let vog = parse_ordnance_spec(&read_asset(
        "ordnance/vog_17_drop/vog_17_drop.ordnance.json",
    ))
    .unwrap();
    assert_eq!(vog.kind, OrdnanceKind::DropMunition);
    assert!(vog.fuze_time_s.is_none());
    assert_eq!(vog.max_drops_per_sortie, 2);
    assert_eq!(vog.fragments.as_ref().unwrap().ground_count, 40);

    let hedp = parse_ordnance_spec(&read_asset(
        "ordnance/hedp_drop_mun/hedp_drop_mun.ordnance.json",
    ))
    .unwrap();
    assert_eq!(hedp.kind, OrdnanceKind::DropMunition);
    assert_eq!(hedp.shell_kind, Some(ShellKind::Heat));
    assert!((hedp.pen_0deg_mm - 58.0).abs() < 1e-4);

    let m67 = parse_ordnance_spec(&read_asset(
        "ordnance/m67_frag_grenade/m67_frag_grenade.ordnance.json",
    ))
    .unwrap();
    assert_eq!(m67.kind, OrdnanceKind::FragGrenade);
    assert_eq!(m67.fuze_time_s, Some(4.2));
    assert_eq!(m67.fragments.as_ref().unwrap().ground_count, 88);
    assert!(m67.required_bones.contains(&"pin_ring".to_owned()));
    assert!(m67.required_bones.contains(&"safety_spoon".to_owned()));

    let f1 = parse_ordnance_spec(&read_asset(
        "ordnance/f1_frag_grenade/f1_frag_grenade.ordnance.json",
    ))
    .unwrap();
    assert_eq!(f1.kind, OrdnanceKind::FragGrenade);
    assert_eq!(f1.fuze_time_s, Some(3.8));
    assert_eq!(f1.fragments.as_ref().unwrap().ground_count, 110);
}

#[test]
fn rejects_invalid_uav_launcher_and_ordnance_specs() {
    assert!(parse_uav_spec("{invalid").is_err());
    assert!(parse_launcher_spec("{invalid").is_err());
    assert!(parse_ordnance_spec("{invalid").is_err());

    // UAV negative cases
    let geo_shahed = parse_geo_json(&read_asset("uav/shahed_136/shahed_136.geo.json")).unwrap();
    let mut bad_uav = parse_uav_spec(&read_asset("uav/shahed_136/shahed_136.uav.json")).unwrap();
    bad_uav.hitboxes[0].bone = "nonexistent_bone".into();
    bad_uav.hitboxes[0].hp = -10.0;
    bad_uav.flight.cruise_speed_mps = f32::NAN;
    bad_uav.ew_susceptibility = 1.5;
    let uav_errs = validate_uav_against_geo(&bad_uav, &geo_shahed).unwrap_err();
    assert!(
        uav_errs.len() >= 4,
        "expected >= 4 UAV validation errors, got {uav_errs:?}"
    );

    // Launcher negative cases
    let geo_rail = parse_geo_json(&read_asset(
        "uav/shahed_launcher_rail/shahed_launcher_rail.geo.json",
    ))
    .unwrap();
    let mut bad_launcher = parse_launcher_spec(&read_asset(
        "uav/shahed_launcher_rail/shahed_launcher_rail.launcher.json",
    ))
    .unwrap();
    bad_launcher
        .model
        .bones
        .insert("bad_slot".into(), "missing_bone".into());
    bad_launcher.operation.hp = 0.0;
    bad_launcher.backblast.as_mut().unwrap().cone_length_m = -2.0;
    let launcher_errs = validate_launcher_against_geo(&bad_launcher, &geo_rail).unwrap_err();
    assert!(
        launcher_errs.len() >= 3,
        "expected >= 3 launcher validation errors, got {launcher_errs:?}"
    );

    // Ordnance negative cases: missing bone, NaN throw speed, missing fuze on FragGrenade
    let geo_m67 = parse_geo_json(&read_asset(
        "ordnance/m67_frag_grenade/m67_frag_grenade.geo.json",
    ))
    .unwrap();
    let mut bad_m67 = parse_ordnance_spec(&read_asset(
        "ordnance/m67_frag_grenade/m67_frag_grenade.ordnance.json",
    ))
    .unwrap();
    bad_m67.required_bones.push("ghost_bone".into());
    bad_m67.throw_speed_high_mps = f32::NAN;
    bad_m67.fuze_time_s = None;
    let ord_errs = validate_ordnance_against_geo(&bad_m67, &geo_m67).unwrap_err();
    assert!(
        ord_errs.len() >= 3,
        "expected >= 3 ordnance validation errors, got {ord_errs:?}"
    );

    // Fiber spool without fiber_length_m must fail
    let geo_spool = parse_geo_json(&read_asset(
        "ordnance/fiber_spool_module/fiber_spool_module.geo.json",
    ))
    .unwrap();
    let mut bad_spool = parse_ordnance_spec(&read_asset(
        "ordnance/fiber_spool_module/fiber_spool_module.ordnance.json",
    ))
    .unwrap();
    bad_spool.fiber_length_m = None;
    assert!(validate_ordnance_against_geo(&bad_spool, &geo_spool).is_err());

    // Quadrotor class without `quad` block and out-of-range orbit bounds must fail
    let geo_fpv = parse_geo_json(&read_asset("uav/fpv_quad_10/fpv_quad_10.geo.json")).unwrap();
    let mut bad_fpv = parse_uav_spec(&read_asset("uav/fpv_quad_10/fpv_quad_10.uav.json")).unwrap();
    bad_fpv.quad = None;
    assert!(validate_uav_against_geo(&bad_fpv, &geo_fpv).is_err());

    let geo_puma = parse_geo_json(&read_asset("uav/rq20_puma/rq20_puma.geo.json")).unwrap();
    let mut bad_puma = parse_uav_spec(&read_asset("uav/rq20_puma/rq20_puma.uav.json")).unwrap();
    bad_puma.flight.loiter_orbit_radius_m = 300.0; // > loiter_orbit_radius_max_m (220.0)
    assert!(validate_uav_against_geo(&bad_puma, &geo_puma).is_err());
}

#[test]
fn puma_and_shahed_wing_hitboxes_and_pivots_follow_x_mirror_convention() {
    let shahed = parse_uav_spec(&read_asset("uav/shahed_136/shahed_136.uav.json")).unwrap();
    let s_left = shahed
        .hitboxes
        .iter()
        .find(|h| h.id == "wing_left")
        .expect("shahed wing_left");
    let s_right = shahed
        .hitboxes
        .iter()
        .find(|h| h.id == "wing_right")
        .expect("shahed wing_right");
    assert!(s_left.center_u[0] < 0.0 && s_right.center_u[0] > 0.0);

    let puma = parse_uav_spec(&read_asset("uav/rq20_puma/rq20_puma.uav.json")).unwrap();
    let p_left = puma
        .hitboxes
        .iter()
        .find(|h| h.id == "wing_left")
        .expect("puma wing_left");
    let p_right = puma
        .hitboxes
        .iter()
        .find(|h| h.id == "wing_right")
        .expect("puma wing_right");
    assert!(
        p_left.center_u[0] < 0.0 && p_right.center_u[0] > 0.0,
        "rq20_puma wing hitboxes must match X-mirrored -X left / +X right: left={:?}, right={:?}",
        p_left.center_u,
        p_right.center_u
    );
    assert!((p_left.center_u[0] + p_right.center_u[0]).abs() < 1e-4);

    match (
        puma.model.pivots_u.get("wing_left"),
        puma.model.pivots_u.get("wing_right"),
    ) {
        (Some(PivotEntry::Vec3(pl)), Some(PivotEntry::Vec3(pr))) => {
            assert!(
                pl[0] < 0.0 && pr[0] > 0.0,
                "rq20_puma pivots_u wings must match -X left / +X right: left={pl:?}, right={pr:?}"
            );
        }
        other => panic!("expected Vec3 wing pivots on rq20_puma, got {other:?}"),
    }
}

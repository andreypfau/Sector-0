use glam::{DVec3, Quat, Vec3};
use sector0_ballistics::armor_trace::BonePoseExtras;
use sector0_ballistics::damage::WheeledDamageSummary;
use sector0_ballistics::{
    BoneWorldTransforms, VehicleDamageState, resolve_fragment_vehicle_hit, resolve_vehicle_hit,
    step_damage_timers,
};
use sector0_data::ammo::ShellKind;
use sector0_data::armor::ModuleKind;
use sector0_data::geo::{GeoModel, parse_geo_json};
use sector0_data::vehicle::{VehicleSpec, parse_vehicle_spec};
use sector0_protocol::messages::{FLAG_TURRET_DETACHED, ImpactKind};

const PZH_GEO_JSON: &str = include_str!("../../../assets/vehicles/pzh_2000/pzh_2000.geo.json");
const PZH_SPEC_JSON: &str = include_str!("../../../assets/vehicles/pzh_2000/pzh_2000.sector0.json");
const MSTA_GEO_JSON: &str =
    include_str!("../../../assets/vehicles/msta_s_2s19m2/msta_s_2s19m2.geo.json");
const MSTA_SPEC_JSON: &str =
    include_str!("../../../assets/vehicles/msta_s_2s19m2/msta_s_2s19m2.sector0.json");
const GRAD_GEO_JSON: &str = include_str!("../../../assets/vehicles/bm21_grad/bm21_grad.geo.json");
const GRAD_SPEC_JSON: &str =
    include_str!("../../../assets/vehicles/bm21_grad/bm21_grad.sector0.json");
const HIMARS_GEO_JSON: &str =
    include_str!("../../../assets/vehicles/m142_himars/m142_himars.geo.json");
const HIMARS_SPEC_JSON: &str =
    include_str!("../../../assets/vehicles/m142_himars/m142_himars.sector0.json");
const ABRAMS_SPEC_JSON: &str =
    include_str!("../../../assets/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json");

fn load_pack(geo_json: &str, spec_json: &str) -> (GeoModel, VehicleSpec) {
    let geo = parse_geo_json(geo_json).expect("geo should parse");
    let spec = parse_vehicle_spec(spec_json).expect("spec should parse");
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

fn module_world_center(spec: &VehicleSpec, bones: &BoneWorldTransforms, id: &str) -> DVec3 {
    let m = spec
        .find_module(id)
        .unwrap_or_else(|| panic!("missing module `{id}`"));
    let mat = bones
        .get(&m.parent_bone)
        .unwrap_or_else(|| panic!("missing bone `{}`", m.parent_bone));
    mat.transform_point3(Vec3::from_array(m.center)).as_dvec3()
}

fn destroy_module(damage: &mut VehicleDamageState, id: &str) {
    let m = damage
        .modules
        .iter_mut()
        .find(|m| m.id == id)
        .unwrap_or_else(|| panic!("missing module `{id}`"));
    m.hp = 0.0;
    m.destroyed = true;
}

#[test]
fn grad_and_himars_rocket_pod_cookoff_knocks_out_without_detaching_turret() {
    let abrams_spec = parse_vehicle_spec(ABRAMS_SPEC_JSON).expect("abrams spec");
    let apfsds = abrams_spec.find_shell("m829a4").expect("m829a4 shell");

    for (name, geo_json, spec_json, expected_ammo) in [
        ("bm21_grad", GRAD_GEO_JSON, GRAD_SPEC_JSON, 40_u16),
        ("m142_himars", HIMARS_GEO_JSON, HIMARS_SPEC_JSON, 6_u16),
    ] {
        let (geo, spec) = load_pack(geo_json, spec_json);
        let bones = rest_bones(&geo, &spec);
        let mut damage = VehicleDamageState::new(&spec);

        assert_eq!(
            damage.hull_ammo_count + damage.bustle_ammo_count,
            expected_ammo,
            "{name} must spawn with {expected_ammo} rockets"
        );
        assert!(!damage.is_rocket_pod_disabled(&spec));

        // Direct APFSDS shot through the side of the loaded rocket pod triggers catastrophic cookoff.
        let pod_center = module_world_center(&spec, &bones, "rocket_pod_main");
        let outcome = resolve_vehicle_hit(
            &spec,
            &mut damage,
            &bones,
            apfsds,
            DVec3::new(pod_center.x - 4.0, pod_center.y, pod_center.z),
            DVec3::X,
            apfsds.muzzle_velocity_mps,
            101,
        )
        .unwrap_or_else(|| panic!("{name} rocket pod shot must hit"));

        assert_eq!(outcome.kind, ImpactKind::TurretToss);
        assert!(outcome.knocked_out_now, "{name} pod cookoff must knock out");
        assert!(damage.knocked_out, "{name} must be knocked out");
        assert!(damage.fuel_fire_active, "{name} must ignite burn-down fire");
        assert_eq!(damage.hull_ammo_count + damage.bustle_ammo_count, 0);
        assert!(damage.is_rocket_pod_disabled(&spec));
        assert!(
            !damage.turret_detached,
            "{name} has detaches_on_cookoff=false so turret_detached must stay false"
        );
        assert!(
            !outcome.detach_turret,
            "{name} outcome.detach_turret must stay false"
        );
        assert_eq!(
            damage.state_flags() & FLAG_TURRET_DETACHED,
            0,
            "{name} must not set FLAG_TURRET_DETACHED"
        );

        // Destroying an EMPTY rocket pod must disable it without triggering catastrophic detonation.
        let mut empty_dmg = VehicleDamageState::new(&spec);
        for _ in 0..expected_ammo {
            assert!(empty_dmg.consume_main_ammo());
        }
        assert_eq!(empty_dmg.hull_ammo_count + empty_dmg.bustle_ammo_count, 0);
        let empty_hit = resolve_vehicle_hit(
            &spec,
            &mut empty_dmg,
            &bones,
            apfsds,
            DVec3::new(pod_center.x - 4.0, pod_center.y, pod_center.z),
            DVec3::X,
            apfsds.muzzle_velocity_mps,
            102,
        )
        .expect("empty pod shot must hit");
        assert!(empty_dmg.is_rocket_pod_disabled(&spec));
        assert!(
            !empty_dmg.knocked_out,
            "{name} empty pod destruction must not cook off"
        );
        assert!(!empty_hit.detach_turret);
        assert!(!empty_dmg.firepower_factors().can_fire_main);

        // Unextinguished fuel fire cooking off loaded rocket pod also respects detaches_on_cookoff=false.
        let mut fire_dmg = VehicleDamageState::new(&spec);
        fire_dmg.fuel_fire_active = true;
        for _ in 0..20 {
            let ev = step_damage_timers(&mut fire_dmg, 1.0);
            assert!(
                !ev.detach_turret,
                "{name} fire cookoff must never detach turret"
            );
            if fire_dmg.knocked_out {
                break;
            }
        }
        assert!(fire_dmg.knocked_out);
        assert!(!fire_dmg.turret_detached);
    }
}

#[test]
fn pzh2000_vs_msta_s_dead_loader_ruling_and_mrsi_gating() {
    let abrams_spec = parse_vehicle_spec(ABRAMS_SPEC_JSON).expect("abrams spec");
    let apfsds = abrams_spec.find_shell("m829a4").expect("m829a4 shell");

    // 1) PzH 2000: dead loader preserves autoloader reload (1.0x) but disables MRSI.
    let (pzh_geo, pzh_spec) = load_pack(PZH_GEO_JSON, PZH_SPEC_JSON);
    let pzh_bones = rest_bones(&pzh_geo, &pzh_spec);
    let mut pzh_dmg = VehicleDamageState::new(&pzh_spec);
    assert!((pzh_dmg.firepower_factors().reload_time_mult - 1.0).abs() < 1e-4);
    assert!(!pzh_dmg.is_mrsi_disabled(&pzh_spec));

    let pzh_loader = module_world_center(&pzh_spec, &pzh_bones, "loader");
    let hit = resolve_vehicle_hit(
        &pzh_spec,
        &mut pzh_dmg,
        &pzh_bones,
        apfsds,
        DVec3::new(pzh_loader.x - 4.0, pzh_loader.y, pzh_loader.z),
        DVec3::X,
        apfsds.muzzle_velocity_mps,
        201,
    )
    .expect("shot into PzH 2000 loader must hit");
    assert_eq!(hit.kind, ImpactKind::Penetration);
    assert!(!pzh_dmg.is_crew_alive(ModuleKind::Loader));
    assert!(!pzh_dmg.knocked_out);
    assert!(
        (pzh_dmg.firepower_factors().reload_time_mult - 1.0).abs() < 1e-4,
        "PzH 2000 dead loader must keep reload_time_mult == 1.0, got {}",
        pzh_dmg.firepower_factors().reload_time_mult
    );
    assert!(
        pzh_dmg.is_mrsi_disabled(&pzh_spec),
        "PzH 2000 dead loader must disable MRSI"
    );

    // 2) PzH 2000: destroying FCC with alive loader also disables MRSI.
    let mut pzh_fcc_dmg = VehicleDamageState::new(&pzh_spec);
    assert!(!pzh_fcc_dmg.is_fcc_disabled(&pzh_spec));
    destroy_module(&mut pzh_fcc_dmg, "fire_control_computer");
    assert!(pzh_fcc_dmg.is_fcc_disabled(&pzh_spec));
    assert!(pzh_fcc_dmg.is_mrsi_disabled(&pzh_spec));

    // 3) Msta-S: dead loader slows reload to 1.75x (6.0 s -> 10.5 s).
    let (msta_geo, msta_spec) = load_pack(MSTA_GEO_JSON, MSTA_SPEC_JSON);
    let msta_bones = rest_bones(&msta_geo, &msta_spec);
    let mut msta_dmg = VehicleDamageState::new(&msta_spec);
    assert!((msta_dmg.firepower_factors().reload_time_mult - 1.0).abs() < 1e-4);

    let msta_loader = module_world_center(&msta_spec, &msta_bones, "loader");
    let msta_hit = resolve_vehicle_hit(
        &msta_spec,
        &mut msta_dmg,
        &msta_bones,
        apfsds,
        DVec3::new(msta_loader.x - 4.0, msta_loader.y, msta_loader.z),
        DVec3::X,
        apfsds.muzzle_velocity_mps,
        202,
    )
    .expect("shot into Msta-S loader must hit");
    assert_eq!(msta_hit.kind, ImpactKind::Penetration);
    assert!(!msta_dmg.is_crew_alive(ModuleKind::Loader));
    assert!(!msta_dmg.knocked_out);
    assert!(
        (msta_dmg.firepower_factors().reload_time_mult - 1.75).abs() < 1e-4,
        "Msta-S dead loader must set reload_time_mult == 1.75, got {}",
        msta_dmg.firepower_factors().reload_time_mult
    );
}

#[test]
fn wheeled_tire_damage_summary_mobility_and_exposed_hits() {
    let pzh_spec = parse_vehicle_spec(PZH_SPEC_JSON).expect("pzh spec");
    let bullet = pzh_spec.find_shell("762x51_dm41").expect("7.62 bullet");
    let he_shell = pzh_spec.find_shell("l15a2_155_he").expect("155mm HE");

    for (name, geo_json, spec_json) in [
        ("bm21_grad", GRAD_GEO_JSON, GRAD_SPEC_JSON),
        ("m142_himars", HIMARS_GEO_JSON, HIMARS_SPEC_JSON),
    ] {
        let (geo, spec) = load_pack(geo_json, spec_json);
        let bones = rest_bones(&geo, &spec);
        let mut dmg = VehicleDamageState::new(&spec);

        // Undamaged: all 6 wheels intact, speed_mult 1.0, steer pull 0.0.
        let s0: WheeledDamageSummary = dmg.wheeled_damage_state(&spec);
        assert_eq!(s0.intact_wheel_mask, 0b0011_1111, "{name}");
        assert_eq!(s0.intact_count, 6);
        assert_eq!(s0.total_count, 6);
        assert!(!s0.front_axle_disabled);
        assert!((s0.steer_pull_rad).abs() < 1e-6);
        assert!(s0.can_drive);
        assert!((s0.speed_mult - 1.0).abs() < 1e-5);
        assert!(dmg.mobility_factors().can_drive);
        assert!((dmg.mobility_factors().max_speed_mult - 1.0).abs() < 1e-5);

        // 1 blown tire (front-left): 0.85x speed, pulls left (-4.5 deg).
        destroy_module(&mut dmg, "wheel_tire_fl");
        let s1 = dmg.wheeled_damage_state(&spec);
        assert_eq!(s1.intact_count, 5);
        assert_eq!(s1.intact_wheel_mask & (1 << 0), 0);
        assert!(!s1.front_axle_disabled);
        assert!(s1.can_drive);
        assert!((s1.speed_mult - 0.85).abs() < 1e-5);
        assert!(
            (s1.steer_pull_rad - (-4.5_f32).to_radians()).abs() < 1e-4,
            "{name} blown FL should pull -4.5 deg, got {} deg",
            s1.steer_pull_rad.to_degrees()
        );
        assert!(dmg.mobility_factors().can_drive);
        assert!((dmg.mobility_factors().max_speed_mult - 0.85).abs() < 1e-5);

        // 2 blown tires (FL + ML): 0.65x speed, pulls left (-6.5 deg).
        destroy_module(&mut dmg, "wheel_tire_ml");
        let s2 = dmg.wheeled_damage_state(&spec);
        assert_eq!(s2.intact_count, 4);
        assert!(s2.can_drive);
        assert!((s2.speed_mult - 0.65).abs() < 1e-5);
        assert!(
            (s2.steer_pull_rad - (-6.5_f32).to_radians()).abs() < 1e-4,
            "{name} blown FL+ML should pull -6.5 deg, got {} deg",
            s2.steer_pull_rad.to_degrees()
        );
        assert!((dmg.mobility_factors().max_speed_mult - 0.65).abs() < 1e-5);

        // 3 blown tires (FL + ML + RL): below min_intact_wheels_to_drive (4) -> immobilized.
        destroy_module(&mut dmg, "wheel_tire_rl");
        let s3 = dmg.wheeled_damage_state(&spec);
        assert_eq!(s3.intact_count, 3);
        assert!(!s3.can_drive);
        assert!((s3.speed_mult - 0.0).abs() < 1e-5);
        assert!(!dmg.mobility_factors().can_drive);
        assert!((dmg.mobility_factors().max_speed_mult - 0.0).abs() < 1e-5);

        // Blown right-side tire (FR) pulls right (+4.5 deg), opposite sign to blown FL.
        let mut right_dmg = VehicleDamageState::new(&spec);
        destroy_module(&mut right_dmg, "wheel_tire_fr");
        let sr = right_dmg.wheeled_damage_state(&spec);
        assert!(
            (sr.steer_pull_rad - 4.5_f32.to_radians()).abs() < 1e-4,
            "{name} blown FR should pull +4.5 deg, got {} deg",
            sr.steer_pull_rad.to_degrees()
        );

        // Both front steerable tires blown (only 2 total blown, intact == 4) -> front_axle_disabled -> immobilized.
        let mut front_dmg = VehicleDamageState::new(&spec);
        destroy_module(&mut front_dmg, "wheel_tire_fl");
        destroy_module(&mut front_dmg, "wheel_tire_fr");
        let sf = front_dmg.wheeled_damage_state(&spec);
        assert_eq!(sf.intact_count, 4);
        assert!(sf.front_axle_disabled);
        assert!(!sf.can_drive);
        assert!((sf.speed_mult - 0.0).abs() < 1e-5);
        assert!(
            sf.steer_pull_rad.abs() < 1e-5,
            "symmetric FL+FR pull cancels"
        );
        assert!(!front_dmg.mobility_factors().can_drive);

        // Exposed tire direct hit (7.62mm bullet grazing tire cleanly without hitting chassis armor).
        let mut hit_dmg = VehicleDamageState::new(&spec);
        let tire_center = module_world_center(&spec, &bones, "wheel_tire_fl");
        let tire_before = hit_dmg.find_module("wheel_tire_fl").expect("fl tire").hp;
        // Aim from outside front-left along +Z through the lower half of the tire (y = 0.25 m, below chassis frame).
        let tire_hit = resolve_vehicle_hit(
            &spec,
            &mut hit_dmg,
            &bones,
            bullet,
            DVec3::new(tire_center.x, 0.25, tire_center.z - 2.0),
            DVec3::Z,
            bullet.muzzle_velocity_mps,
            301,
        )
        .unwrap_or_else(|| panic!("{name} direct exposed tire shot must hit"));
        assert!(
            tire_hit
                .xray
                .module_deltas
                .iter()
                .any(|d| d.id == "wheel_tire_fl"),
            "{name} exposed tire shot must record wheel_tire_fl delta"
        );
        assert!(
            hit_dmg.find_module("wheel_tire_fl").expect("fl tire").hp < tire_before,
            "{name} exposed tire must take damage"
        );

        // Shrapnel fragment hitting exposed tire chips 4..12 HP.
        let mut frag_dmg = VehicleDamageState::new(&spec);
        let frag_before = frag_dmg.find_module("wheel_tire_fr").expect("fr tire").hp;
        let fr_center = module_world_center(&spec, &bones, "wheel_tire_fr");
        let frag_hit = resolve_fragment_vehicle_hit(
            &spec,
            &mut frag_dmg,
            &bones,
            DVec3::new(fr_center.x + 2.0, 0.25, fr_center.z),
            DVec3::NEG_X,
            3.0,
            302,
        )
        .unwrap_or_else(|| panic!("{name} fragment hit on exposed tire must register"));
        assert_eq!(frag_hit.kind, ImpactKind::NonPenetration);
        let loss = frag_before - frag_dmg.find_module("wheel_tire_fr").expect("fr tire").hp;
        assert!(
            (4.0..=12.0).contains(&loss),
            "{name} tire fragment chip must be 4..12 HP, got {loss}"
        );

        // HE splash near front tire damages WheelTire.
        let mut splash_dmg = VehicleDamageState::new(&spec);
        let ml_before = splash_dmg.find_module("wheel_tire_ml").expect("ml tire").hp;
        let rl_center = module_world_center(&spec, &bones, "wheel_tire_rl");
        let _ = resolve_vehicle_hit(
            &spec,
            &mut splash_dmg,
            &bones,
            he_shell,
            DVec3::new(rl_center.x - 2.0, 0.25, rl_center.z),
            DVec3::X,
            he_shell.muzzle_velocity_mps,
            303,
        )
        .expect("HE hit on rear-left tire must register");
        assert!(
            splash_dmg.find_module("wheel_tire_ml").expect("ml tire").hp < ml_before,
            "{name} 155mm HE detonation on RL tire must splash adjacent ML tire"
        );
    }
}

#[test]
fn stabilizer_jack_and_fcc_destruction_flip_helper_flags() {
    let abrams_spec = parse_vehicle_spec(ABRAMS_SPEC_JSON).expect("abrams spec");
    let apfsds = abrams_spec.find_shell("m829a4").expect("m829a4 shell");

    // 1) Msta-S spade_jack (StabilizerJack) and fire_control_computer (FireControlComputer).
    let (msta_geo, msta_spec) = load_pack(MSTA_GEO_JSON, MSTA_SPEC_JSON);
    let msta_bones = rest_bones(&msta_geo, &msta_spec);
    let mut msta_dmg = VehicleDamageState::new(&msta_spec);
    assert!(!msta_dmg.is_stabilizer_jack_disabled(&msta_spec));
    assert!(!msta_dmg.is_fcc_disabled(&msta_spec));

    let jack_center = module_world_center(&msta_spec, &msta_bones, "spade_jack");
    let _ = resolve_vehicle_hit(
        &msta_spec,
        &mut msta_dmg,
        &msta_bones,
        apfsds,
        DVec3::new(jack_center.x, jack_center.y, jack_center.z + 3.0),
        DVec3::NEG_Z,
        apfsds.muzzle_velocity_mps,
        401,
    )
    .expect("shot into Msta-S rear spade must hit");
    assert!(
        msta_dmg.is_stabilizer_jack_disabled(&msta_spec),
        "destroying spade_jack must flip is_stabilizer_jack_disabled"
    );

    let fcc_center = module_world_center(&msta_spec, &msta_bones, "fire_control_computer");
    let _ = resolve_vehicle_hit(
        &msta_spec,
        &mut msta_dmg,
        &msta_bones,
        apfsds,
        DVec3::new(fcc_center.x + 3.0, fcc_center.y, fcc_center.z),
        DVec3::NEG_X,
        apfsds.muzzle_velocity_mps,
        402,
    )
    .expect("shot into Msta-S FCC must hit");
    assert!(
        msta_dmg.is_fcc_disabled(&msta_spec),
        "destroying fire_control_computer must flip is_fcc_disabled"
    );

    // 2) HIMARS exposed outrigger_jacks (no enclosing armor plate) and cab FCC.
    let (himars_geo, himars_spec) = load_pack(HIMARS_GEO_JSON, HIMARS_SPEC_JSON);
    let himars_bones = rest_bones(&himars_geo, &himars_spec);
    let mut himars_dmg = VehicleDamageState::new(&himars_spec);
    assert!(!himars_dmg.is_stabilizer_jack_disabled(&himars_spec));
    assert!(!himars_dmg.is_fcc_disabled(&himars_spec));

    let outrigger_center = module_world_center(&himars_spec, &himars_bones, "outrigger_jacks");
    let _ = resolve_vehicle_hit(
        &himars_spec,
        &mut himars_dmg,
        &himars_bones,
        apfsds,
        DVec3::new(
            outrigger_center.x,
            outrigger_center.y,
            outrigger_center.z + 2.5,
        ),
        DVec3::NEG_Z,
        apfsds.muzzle_velocity_mps,
        403,
    )
    .expect("shot into HIMARS exposed outrigger_jacks must hit");
    assert!(himars_dmg.is_stabilizer_jack_disabled(&himars_spec));

    let himars_fcc = module_world_center(&himars_spec, &himars_bones, "fire_control_computer");
    let _ = resolve_vehicle_hit(
        &himars_spec,
        &mut himars_dmg,
        &himars_bones,
        apfsds,
        DVec3::new(himars_fcc.x, himars_fcc.y, himars_fcc.z - 2.5),
        DVec3::Z,
        apfsds.muzzle_velocity_mps,
        404,
    )
    .expect("shot into HIMARS FCC through cab must hit");
    assert!(himars_dmg.is_fcc_disabled(&himars_spec));
}

#[test]
fn he_warheads_overpressure_thin_roof_while_smoke_shell_never_does() {
    let (msta_geo, msta_spec) = load_pack(MSTA_GEO_JSON, MSTA_SPEC_JSON);
    let msta_bones = rest_bones(&msta_geo, &msta_spec);
    let pzh_spec = parse_vehicle_spec(PZH_SPEC_JSON).expect("pzh spec");
    let grad_spec = parse_vehicle_spec(GRAD_SPEC_JSON).expect("grad spec");
    let himars_spec = parse_vehicle_spec(HIMARS_SPEC_JSON).expect("himars spec");

    // Top-down strike onto Msta-S thin 15mm turret roof (clear of hull_ammo <=16u and bustle_ammo >=28.5u).
    let roof_origin = DVec3::new(0.0, 6.0, 22.0 / 16.0);
    let roof_dir = DVec3::NEG_Y;

    // 1) All explosive artillery/MLRS warheads (He, GuidedArtillery, Rocket, GuidedRocket) trigger overpressure.
    let warheads = [
        pzh_spec.find_shell("l15a2_155_he").expect("HE"),
        pzh_spec
            .find_shell("m982_excalibur_155")
            .expect("GuidedArtillery"),
        grad_spec.find_shell("9m22u_122_rocket").expect("Rocket"),
        himars_spec
            .find_shell("m31_227_gmlrs")
            .expect("GuidedRocket"),
    ];
    for shell in warheads {
        let mut dmg = VehicleDamageState::new(&msta_spec);
        let hit = resolve_vehicle_hit(
            &msta_spec,
            &mut dmg,
            &msta_bones,
            shell,
            roof_origin,
            roof_dir,
            shell.muzzle_velocity_mps.max(120.0),
            501,
        )
        .unwrap_or_else(|| panic!("{} must hit Msta-S roof", shell.id));
        assert!(
            hit.overpressure_kill,
            "{} ({:?}) must trigger HE overpressure on thin 15mm roof",
            shell.id, shell.kind
        );
        assert!(dmg.knocked_out);
    }

    // 2) Real SmokeShell (DM105 / 3D4) and even a synthetic high-explosive-mass SmokeShell NEVER overpressure or splash.
    let mut heavy_smoke = pzh_spec
        .find_shell("dm105_155_smoke")
        .expect("smoke shell")
        .clone();
    assert_eq!(heavy_smoke.kind, ShellKind::SmokeShell);
    heavy_smoke.explosive_mass_kg = 12.0; // Stress-test guard: even huge explosive_mass must be ignored for SmokeShell.

    for smoke in [
        pzh_spec.find_shell("dm105_155_smoke").expect("dm105"),
        msta_spec.find_shell("3d4_152_smoke").expect("3d4"),
        &heavy_smoke,
    ] {
        let mut dmg = VehicleDamageState::new(&msta_spec);
        let optics_before = dmg.find_module("gunner_optics").expect("optics").hp;
        let hit = resolve_vehicle_hit(
            &msta_spec,
            &mut dmg,
            &msta_bones,
            smoke,
            roof_origin,
            roof_dir,
            smoke.muzzle_velocity_mps,
            502,
        )
        .expect("smoke shell must register surface hit");
        assert!(
            !hit.overpressure_kill,
            "{} SmokeShell must NEVER trigger HE overpressure",
            smoke.id
        );
        assert!(
            !dmg.knocked_out,
            "{} SmokeShell must not knock out vehicle via overpressure",
            smoke.id
        );
        assert_eq!(
            dmg.find_module("gunner_optics").expect("optics").hp,
            optics_before,
            "{} SmokeShell must not deal explosive splash damage to exterior optics",
            smoke.id
        );
    }
}

#[test]
fn bone_world_transforms_deploy_and_wheeled_pose_parity() {
    // 1) Msta-S deployed rear spade rotates downward (+115 deg around X).
    let (msta_geo, msta_spec) = load_pack(MSTA_GEO_JSON, MSTA_SPEC_JSON);
    let msta_rest = rest_bones(&msta_geo, &msta_spec);
    let msta_dep = BoneWorldTransforms::from_vehicle_pose_with_extras(
        &msta_geo,
        &msta_spec,
        DVec3::ZERO,
        Quat::IDENTITY,
        0.0,
        0.0,
        0.0,
        0.0,
        BonePoseExtras {
            deploy_progress: 1.0,
            ..BonePoseExtras::default()
        },
    );
    let spade_top_geo = Vec3::new(0.0, 21.8, 59.5);
    let rest_pt = msta_rest
        .get("spade_rear")
        .expect("spade_rear")
        .transform_point3(spade_top_geo);
    let dep_pt = msta_dep
        .get("spade_rear")
        .expect("spade_rear")
        .transform_point3(spade_top_geo);
    assert!(
        dep_pt.y < rest_pt.y - 0.8,
        "deployed Msta-S spade must swing downward: rest_y={}, dep_y={}",
        rest_pt.y,
        dep_pt.y
    );
    assert!(
        dep_pt.z > rest_pt.z + 0.2,
        "deployed Msta-S spade must swing rearward (+Z) behind hull, not into engine: rest_z={}, dep_z={}",
        rest_pt.z,
        dep_pt.z
    );

    // 2) HIMARS deployed outriggers lower by -9.0 u (-0.5625 m), and launcher_boom does NOT double-rotate.
    let (himars_geo, himars_spec) = load_pack(HIMARS_GEO_JSON, HIMARS_SPEC_JSON);
    let pitch_rad = 25.0_f32.to_radians();
    let himars_rest = BoneWorldTransforms::from_vehicle_pose(
        &himars_geo,
        &himars_spec,
        DVec3::ZERO,
        Quat::IDENTITY,
        0.0,
        pitch_rad,
        0.0,
        0.0,
    );
    let himars_dep = BoneWorldTransforms::from_vehicle_pose_with_extras(
        &himars_geo,
        &himars_spec,
        DVec3::ZERO,
        Quat::IDENTITY,
        0.0,
        pitch_rad,
        0.0,
        0.0,
        BonePoseExtras {
            deploy_progress: 1.0,
            ..BonePoseExtras::default()
        },
    );
    for bone_name in ["outrigger_left", "outrigger_right"] {
        let probe = Vec3::new(0.0, 16.5, 54.0);
        let p0 = himars_rest
            .get(bone_name)
            .expect(bone_name)
            .transform_point3(probe);
        let p1 = himars_dep
            .get(bone_name)
            .expect(bone_name)
            .transform_point3(probe);
        assert!(
            ((p1.y - p0.y) - (-9.0 / 16.0)).abs() < 1e-4,
            "HIMARS {bone_name} must lower by -9.0/16 m, got dy={}",
            p1.y - p0.y
        );
    }
    let boom_rest = himars_rest.get("launcher_boom").expect("launcher_boom");
    let boom_dep = himars_dep.get("launcher_boom").expect("launcher_boom");
    assert!(
        boom_rest.abs_diff_eq(boom_dep, 1e-5),
        "HIMARS launcher_boom must NOT double-rotate when deploy_progress=1.0 (turret_pitch_rad is single source of truth)"
    );

    // 3) Grad front steerable wheel_fl rotates yaw and honors suspension offset; rear wheel_rl does not yaw.
    let (grad_geo, grad_spec) = load_pack(GRAD_GEO_JSON, GRAD_SPEC_JSON);
    let steer_right_rad = 24.0_f32.to_radians();
    let grad_rest = rest_bones(&grad_geo, &grad_spec);
    let grad_steered = BoneWorldTransforms::from_vehicle_pose_with_extras(
        &grad_geo,
        &grad_spec,
        DVec3::ZERO,
        Quat::IDENTITY,
        0.0,
        0.0,
        0.0,
        0.0,
        BonePoseExtras {
            deploy_progress: 1.0,
            steer_angle_rad: steer_right_rad,
            wheel_offsets_left_u: [2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            wheel_offsets_right_u: [0.0; 7],
        },
    );
    let fl_rest_mat = grad_rest.get("wheel_fl").expect("wheel_fl");
    let fl_steered_mat = grad_steered.get("wheel_fl").expect("wheel_fl");
    let fl_hub = Vec3::new(16.4, 8.8, -37.0);
    let fl_front_tread = Vec3::new(16.4, 8.8, -45.8); // 8.8 u in front of hub (-Z)

    let hub_rest = fl_rest_mat.transform_point3(fl_hub);
    let hub_steered = fl_steered_mat.transform_point3(fl_hub);
    assert!(
        ((hub_steered.y - hub_rest.y) - (2.0 / 16.0)).abs() < 1e-4,
        "wheel_fl must lift by +2.0/16 m from suspension offset, got dy={}",
        hub_steered.y - hub_rest.y
    );

    let fwd_vec = (fl_steered_mat.transform_point3(fl_front_tread) - hub_steered).normalize();
    let expected_fwd = Vec3::new(steer_right_rad.sin(), 0.0, -steer_right_rad.cos());
    assert!(
        (fwd_vec - expected_fwd).length() < 1e-4,
        "positive steer_angle_rad must turn wheel_fl front toward +X (right): got {fwd_vec:?}, expected {expected_fwd:?}"
    );

    // Non-steerable rear wheel_rl must stay aligned with -Z.
    let rl_mat = grad_steered.get("wheel_rl").expect("wheel_rl");
    let rl_hub = Vec3::new(16.4, 8.8, 40.5);
    let rl_fwd = (rl_mat.transform_point3(Vec3::new(16.4, 8.8, 31.7))
        - rl_mat.transform_point3(rl_hub))
    .normalize();
    assert!(
        (rl_fwd - Vec3::NEG_Z).length() < 1e-4,
        "non-steerable wheel_rl must not yaw, got {rl_fwd:?}"
    );

    // Grad deployed cab shields rotate down and outriggers lower by -8.5 u.
    let out_rest = grad_rest
        .get("outrigger_left")
        .expect("outrigger_left")
        .transform_point3(Vec3::new(13.5, 16.0, 54.0));
    let out_dep = grad_steered
        .get("outrigger_left")
        .expect("outrigger_left")
        .transform_point3(Vec3::new(13.5, 16.0, 54.0));
    assert!(((out_dep.y - out_rest.y) - (-8.5 / 16.0)).abs() < 1e-4);

    // Non-finite extras must never produce NaN matrices.
    let nan_bones = BoneWorldTransforms::from_vehicle_pose_with_extras(
        &grad_geo,
        &grad_spec,
        DVec3::ZERO,
        Quat::IDENTITY,
        0.0,
        0.0,
        0.0,
        0.0,
        BonePoseExtras {
            deploy_progress: f32::NAN,
            steer_angle_rad: f32::INFINITY,
            wheel_offsets_left_u: [f32::NAN; 7],
            wheel_offsets_right_u: [f32::NEG_INFINITY; 7],
        },
    );
    for (name, mat) in nan_bones.world_bones() {
        assert!(
            mat.is_finite(),
            "bone `{name}` became non-finite on NaN extras"
        );
    }
}

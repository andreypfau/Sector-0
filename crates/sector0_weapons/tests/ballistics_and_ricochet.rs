use glam::DVec3;
use sector0_medical::damage::DamageCause;
use sector0_medical::zones::BodyZone;
use sector0_weapons::{
    BulletFlightState, MAX_RICOCHET_BOUNCES, MaterialImpactOutcome, VoxelMaterialClass,
    WeaponCatalog, effective_terminal_stats, resolve_voxel_impact, to_medical_hit_input,
};

const CATALOG_JSON: &str = include_str!("../../../assets/weapons/weapons_catalog.json");

fn load_catalog() -> WeaponCatalog {
    WeaponCatalog::load_from_json(CATALOG_JSON).expect("catalog JSON must load cleanly")
}

#[test]
fn catalog_loads_all_15_weapons_17_ammo_types_and_29_attachments() {
    let catalog = load_catalog();
    assert_eq!(catalog.weapons.len(), 15);
    assert_eq!(catalog.ammo.len(), 17);
    assert_eq!(catalog.attachments.len(), 29);
    assert_eq!(catalog.ammo_boxes.len(), 7);
    assert_eq!(catalog.material_ballistics.len(), 8);

    let ak12 = catalog.weapon("ak12_2023").expect("ak12_2023 present");
    assert!((ak12.rpm - 650.0).abs() < 1e-3);
    assert!(!ak12.has_bolt_hold_open);
    assert!((ak12.base_barrel_len_m - 0.86).abs() < 1e-4);

    let m4a1 = catalog.weapon("m4a1_block2").expect("m4a1_block2 present");
    assert!((m4a1.rpm - 800.0).abs() < 1e-3);
    assert!(m4a1.has_bolt_hold_open);
    assert!((m4a1.base_barrel_len_m - 0.78).abs() < 1e-4);

    let awm = catalog.weapon("awm_338").expect("awm_338 present");
    assert!(awm.bolt_action);
    assert!(awm.head_pop_unhelmeted);
    assert_eq!(awm.weapon_class, sector0_weapons::WeaponClass::Sniper);

    let svds = catalog.weapon("svds").expect("svds present");
    assert!(!svds.bolt_action);
    assert!(svds.head_pop_unhelmeted);
    assert_eq!(svds.weapon_class, sector0_weapons::WeaponClass::Sniper);

    let glock = catalog.weapon("glock17").expect("glock17 present");
    assert!(glock.has_bolt_hold_open);
    assert!(!glock.head_pop_unhelmeted);
    assert_eq!(glock.weapon_class, sector0_weapons::WeaponClass::Pistol);

    let deagle = catalog.weapon("deagle_50").expect("deagle_50 present");
    assert!(deagle.has_bolt_hold_open);
    assert!(deagle.head_pop_unhelmeted);
    assert_eq!(deagle.weapon_class, sector0_weapons::WeaponClass::Pistol);

    for sg_id in ["s0_nocturne", "s0_taiga", "s0_rift"] {
        let sg = catalog.weapon(sg_id).expect("cyclic shotgun present");
        assert_eq!(sg.weapon_class, sector0_weapons::WeaponClass::Shotgun);
        assert_eq!(
            sg.reload_profile.kind,
            sector0_weapons::ReloadKind::CyclicShell
        );
        assert!(sg.visual_recoil.is_some_and(|vr| vr.suppress_clip_recoil));
        assert!(sg.default_attachments.muzzle.is_none());
    }
    let storm = catalog.weapon("s0_storm").expect("s0_storm present");
    assert_eq!(storm.weapon_class, sector0_weapons::WeaponClass::Shotgun);
    assert_eq!(
        storm.reload_profile.kind,
        sector0_weapons::ReloadKind::Magazine
    );
    assert!(storm.visual_recoil.is_some_and(|vr| vr.suppress_clip_recoil));
    assert!(storm.default_attachments.muzzle.is_none());

    for rifle_id in ["s0_cinder", "s0_slate", "s0_ember", "s0_dune", "s0_ochre"] {
        let rifle = catalog.weapon(rifle_id).expect("s0 rifle present");
        assert_eq!(rifle.weapon_class, sector0_weapons::WeaponClass::Rifle);
        assert_eq!(
            rifle.reload_profile.kind,
            sector0_weapons::ReloadKind::Magazine
        );
        assert!(rifle.visual_recoil.is_some_and(|vr| vr.suppress_clip_recoil));
        assert!(rifle.default_attachments.muzzle.is_none());
    }

    let buck_12g = catalog.ammo(16).expect("12g_buck present");
    assert_eq!(buck_12g.id, "12g_buck");
    assert_eq!(buck_12g.caliber, "18.5x70");
    let slug_12g = catalog.ammo(17).expect("12g_slug present");
    assert_eq!(slug_12g.id, "12g_slug");
    assert_eq!(slug_12g.caliber, "18.5x70");
    assert!(catalog.mag_accepts_ammo("mag_shotgun_tube_8", 16));
    assert!(catalog.mag_accepts_ammo("mag_saiga12_8", 17));
    assert!(catalog.ammo_box("ammo_box_12g").is_some());

    let us_545 = catalog.ammo(4).expect("545_us present");
    assert_eq!(us_545.id, "545_us");
    assert!((us_545.muzzle_velocity_mps - 303.0).abs() < 1e-3);
    assert!(!us_545.supersonic);
    assert!((us_545.caliber_mm() - 5.45).abs() < 1e-3);
}

#[test]
fn energy_and_pen_decay_at_300m() {
    let catalog = load_catalog();
    let pp = catalog.ammo(1).expect("545_pp");
    let v_at_300m = pp.muzzle_velocity_mps * 0.68;
    let (dmg, pen) = effective_terminal_stats(pp, v_at_300m);

    assert!((dmg - 29.53).abs() < 0.2, "expected dmg ~29.5, got {dmg}");
    assert!((pen - 20.20).abs() < 0.2, "expected pen ~20.2, got {pen}");
}

#[test]
fn grazing_concrete_and_steel_ricochet_and_cap_at_2_bounces() {
    let catalog = load_catalog();
    let pp = catalog.ammo(1).expect("545_pp");

    // 10 deg grazing angle into wall with normal +Y -> dir = (cos(10°), -sin(10°), 0).
    let angle_concrete = 10.0_f64.to_radians();
    let dir_concrete = DVec3::new(angle_concrete.cos(), -angle_concrete.sin(), 0.0);
    let mut bullet = BulletFlightState::spawn(DVec3::ZERO, dir_concrete, pp, 1.0);
    let initial_speed = bullet.proj.vel.length();

    let outcome1 = resolve_voxel_impact(
        &mut bullet,
        pp,
        VoxelMaterialClass::StoneConcrete,
        DVec3::Y,
        1.0,
        0.05,
        [0.2, -0.1],
    );
    match outcome1 {
        MaterialImpactOutcome::Ricochet {
            new_vel,
            damage_mult,
            pen_mult,
            bleed_mult,
        } => {
            assert!(new_vel.is_finite());
            let ratio = new_vel.length() / initial_speed;
            assert!(
                (0.58..=0.72).contains(&ratio),
                "speed retention {ratio} out of [0.58, 0.72]"
            );
            assert!((damage_mult - 0.65).abs() < 1e-5);
            assert!((pen_mult - 0.45).abs() < 1e-5);
            assert!((bleed_mult - 1.25).abs() < 1e-5);
            assert!(new_vel.y > 0.0, "reflected bullet must move away from wall");
        }
        other => panic!("expected Ricochet on 10° concrete, got {other:?}"),
    }
    assert_eq!(bullet.bounces_used, 1);

    // 18 deg grazing hit on MetalArmor (< 28 deg max) -> 2nd ricochet allowed.
    let angle_steel = 18.0_f64.to_radians();
    let speed_before_2 = bullet.proj.vel.length();
    bullet.proj.vel = DVec3::new(angle_steel.cos(), -angle_steel.sin(), 0.0) * speed_before_2;
    let outcome2 = resolve_voxel_impact(
        &mut bullet,
        pp,
        VoxelMaterialClass::MetalArmor,
        DVec3::Y,
        1.0,
        0.05,
        [-0.3, 0.25],
    );
    match outcome2 {
        MaterialImpactOutcome::Ricochet {
            new_vel,
            bleed_mult,
            ..
        } => {
            assert!(new_vel.is_finite());
            let ratio = new_vel.length() / speed_before_2;
            assert!(
                (0.58..=0.72).contains(&ratio),
                "2nd bounce speed retention {ratio} out of [0.58, 0.72]"
            );
            assert!((bleed_mult - 1.25 * 1.25).abs() < 1e-5);
        }
        other => panic!("expected 2nd Ricochet on 18° steel, got {other:?}"),
    }
    assert_eq!(bullet.bounces_used, MAX_RICOCHET_BOUNCES);

    // 3rd impact after bounces_used == 2 MUST return Stopped (no infinite bounce loop).
    let speed_before_3 = bullet.proj.vel.length();
    bullet.proj.vel = DVec3::new(angle_steel.cos(), -angle_steel.sin(), 0.0) * speed_before_3;
    let outcome3 = resolve_voxel_impact(
        &mut bullet,
        pp,
        VoxelMaterialClass::MetalArmor,
        DVec3::Y,
        0.1,
        0.0,
        [0.0, 0.0],
    );
    assert_eq!(outcome3, MaterialImpactOutcome::Stopped);
    assert!(!bullet.proj.alive);
}

#[test]
fn wood_penetration_vs_concrete_stop_and_glass_shatter() {
    let catalog = load_catalog();
    let bs = catalog.ammo(2).expect("545_bs");
    assert!((bs.pen_power - 51.0).abs() < 1e-3);

    // 0.4 m Wood penetration (cost = 24 * 0.4 = 9.6 < 51).
    let mut wood_bullet = BulletFlightState::spawn(DVec3::ZERO, DVec3::NEG_Z, bs, 1.0);
    let wood_out = resolve_voxel_impact(
        &mut wood_bullet,
        bs,
        VoxelMaterialClass::Wood,
        DVec3::Z,
        0.4,
        0.99,
        [0.0, 0.0],
    );
    match wood_out {
        MaterialImpactOutcome::Penetrated {
            exit_vel,
            remaining_pen,
            break_block,
        } => {
            assert!(exit_vel.is_finite() && exit_vel.length() > 500.0);
            assert!((remaining_pen - (51.0 - 9.6)).abs() < 0.1);
            assert!(!break_block);
        }
        other => panic!("expected Penetrated through 0.4m wood, got {other:?}"),
    }

    // 1.0 m StoneConcrete stop (cost = 85 > 51).
    let mut concrete_bullet = BulletFlightState::spawn(DVec3::ZERO, DVec3::NEG_Z, bs, 1.0);
    let concrete_out = resolve_voxel_impact(
        &mut concrete_bullet,
        bs,
        VoxelMaterialClass::StoneConcrete,
        DVec3::Z,
        1.0,
        0.99,
        [0.0, 0.0],
    );
    assert_eq!(concrete_out, MaterialImpactOutcome::Stopped);
    assert!(!concrete_bullet.proj.alive);

    // 0.1 m Glass shatter (break_block == true, ~0.92x speed, zero deflection).
    let mut glass_bullet = BulletFlightState::spawn(DVec3::ZERO, DVec3::NEG_Z, bs, 1.0);
    let init_speed = glass_bullet.proj.vel.length();
    let glass_out = resolve_voxel_impact(
        &mut glass_bullet,
        bs,
        VoxelMaterialClass::Glass,
        DVec3::Z,
        0.1,
        0.0,
        [0.5, -0.5],
    );
    match glass_out {
        MaterialImpactOutcome::Penetrated {
            exit_vel,
            remaining_pen,
            break_block,
        } => {
            assert!(break_block);
            let ratio = exit_vel.length() / init_speed;
            assert!(
                (ratio - 0.92).abs() < 0.02,
                "expected ~0.92x speed after glass shatter, got {ratio}"
            );
            assert!(remaining_pen > 45.0);
        }
        other => panic!("expected Glass Penetrated with break_block, got {other:?}"),
    }
}

#[test]
fn non_finite_inputs_return_stopped_without_panic() {
    let catalog = load_catalog();
    let pp = catalog.ammo(1).expect("545_pp");

    let mut b1 = BulletFlightState::spawn(DVec3::ZERO, DVec3::NEG_Z, pp, 1.0);
    assert_eq!(
        resolve_voxel_impact(
            &mut b1,
            pp,
            VoxelMaterialClass::Wood,
            DVec3::new(f64::NAN, 0.0, 1.0),
            0.2,
            0.5,
            [0.0, 0.0],
        ),
        MaterialImpactOutcome::Stopped
    );

    let mut b2 = BulletFlightState::spawn(DVec3::ZERO, DVec3::NEG_Z, pp, 1.0);
    assert_eq!(
        resolve_voxel_impact(
            &mut b2,
            pp,
            VoxelMaterialClass::Wood,
            DVec3::Z,
            f32::NAN,
            0.5,
            [0.0, 0.0],
        ),
        MaterialImpactOutcome::Stopped
    );

    let mut b3 = BulletFlightState::spawn(DVec3::ZERO, DVec3::NEG_Z, pp, 1.0);
    assert_eq!(
        resolve_voxel_impact(
            &mut b3,
            pp,
            VoxelMaterialClass::StoneConcrete,
            DVec3::Z,
            0.5,
            f32::INFINITY,
            [f32::NEG_INFINITY, 0.0],
        ),
        MaterialImpactOutcome::Stopped
    );
}

#[test]
fn medical_hit_input_maps_ricochet_and_caliber_accurately() {
    let catalog = load_catalog();
    let m855a1 = catalog.ammo(5).expect("556_m855a1");
    let angle = 12.0_f64.to_radians();
    let mut bullet = BulletFlightState::spawn(
        DVec3::ZERO,
        DVec3::new(angle.cos(), -angle.sin(), 0.0),
        m855a1,
        1.0,
    );

    let direct = to_medical_hit_input(&bullet, m855a1, BodyZone::Thorax, 0, 0.5, 0.5);
    assert_eq!(direct.zone, BodyZone::Thorax);
    assert_eq!(direct.cause, DamageCause::Ballistic);
    assert!((direct.caliber_mm - 5.56).abs() < 1e-3);
    assert!((direct.flesh_damage - m855a1.flesh_damage).abs() < 0.05);
    assert!((direct.pen_power - m855a1.pen_power).abs() < 0.05);

    let bounce = resolve_voxel_impact(
        &mut bullet,
        m855a1,
        VoxelMaterialClass::MetalArmor,
        DVec3::Y,
        1.0,
        0.01,
        [0.0, 0.0],
    );
    assert!(matches!(bounce, MaterialImpactOutcome::Ricochet { .. }));

    let ric_hit = to_medical_hit_input(&bullet, m855a1, BodyZone::Head, 0, f32::NAN, 0.99);
    assert!(ric_hit.flesh_damage < direct.flesh_damage * 0.5);
    assert!(ric_hit.pen_power < direct.pen_power * 0.4);
    assert!(ric_hit.bleed_chance > direct.bleed_chance);
    assert!((ric_hit.surface_u - 0.5).abs() < 1e-5);
    assert!((ric_hit.surface_v - 0.85).abs() < 1e-5);
}

#[test]
fn catalog_validation_rejects_negative_rpm() {
    let bad_json = CATALOG_JSON.replace("\"rpm\": 650.0", "\"rpm\": -10.0");
    assert!(WeaponCatalog::load_from_json(&bad_json).is_err());
}

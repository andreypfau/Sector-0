use glam::DVec3;
use sector0_medical::damage::DamageCause;
use sector0_medical::zones::BodyZone;
use sector0_weapons::{
    BulletFlightState, MAX_RICOCHET_BOUNCES, MaterialImpactOutcome, VoxelMaterialClass,
    WeaponCatalog, effective_terminal_stats, resolve_voxel_impact, sample_pellet_directions,
    shotgun_barrel_spread_mult, to_medical_hit_input,
};

const CATALOG_JSON: &str = include_str!("../../../assets/weapons/weapons_catalog.json");

fn load_catalog() -> WeaponCatalog {
    WeaponCatalog::load_from_json(CATALOG_JSON).expect("catalog JSON must load cleanly")
}

#[test]
fn catalog_loads_all_weapon_and_ammunition_types() {
    let catalog = load_catalog();
    assert_eq!(catalog.weapons.len(), 22);
    assert_eq!(catalog.ammo.len(), 19);
    assert_eq!(catalog.attachments.len(), 36);
    assert_eq!(catalog.ammo_boxes.len(), 9);
    assert_eq!(catalog.material_ballistics.len(), 8);

    for (weapon, magazine, capacity, ammo) in [
        ("s0_pkm", "mag_pkm_100", 100, 10),
        ("s0_m249", "mag_m249_100", 100, 5),
        ("s0_m240b", "mag_m240b_100", 100, 18),
        ("s0_rpk74", "mag_rpk74_45", 45, 1),
        ("s0_sv98", "mag_sv98_10", 10, 10),
        ("s0_m24", "mag_m24_5", 5, 18),
        ("s0_m82", "mag_m82_10", 10, 19),
    ] {
        let w = catalog.weapon(weapon).unwrap();
        assert_eq!(w.default_attachments.mag.as_deref(), Some(magazine));
        assert_eq!(catalog.attachment(magazine).unwrap().capacity, capacity);
        assert!(catalog.mag_accepts_ammo(magazine, ammo));
    }
    assert!(!catalog.mag_accepts_ammo("mag_m82_10", 8));
    assert!(!catalog.mag_accepts_ammo("mag_m24_5", 10));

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
    assert!((pen - 21.39).abs() < 0.2, "expected pen ~21.4, got {pen}");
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

#[test]
fn shotgun_buckshot_fires_8_pellets_with_steep_distance_ballistics_and_slug_decays_at_range() {
    let catalog = load_catalog();
    let buck = catalog.ammo(16).expect("12g_buck");
    let slug = catalog.ammo(17).expect("12g_slug");
    let rifle = catalog.ammo(1).expect("545_pp");

    assert_eq!(buck.pellet_count, 8);
    assert!(buck.pellet_spread_deg >= 1.5 && buck.pellet_spread_deg <= 3.5);
    assert_eq!(slug.pellet_count, 1);
    assert_eq!(slug.pellet_spread_deg, 0.0);
    assert!(buck.projectile_caliber_mm() < 10.0 && buck.projectile_caliber_mm() > 6.0);
    assert!((slug.projectile_caliber_mm() - 18.5).abs() < 0.2);

    // Stratified 8-pellet pattern stays inside the cone and spreads across multiple angles.
    let spread = buck.pellet_spread_deg * shotgun_barrel_spread_mult(0.80625);
    let pellets = sample_pellet_directions(DVec3::NEG_Z, buck.pellet_count, spread, 0x1234_5678);
    assert_eq!(pellets.len(), 8);
    let max_rad = f64::from(spread.to_radians()) + 1e-4;
    let mut outer_count = 0usize;
    for (idx, d) in pellets.iter().enumerate() {
        assert!(d.is_finite() && (d.length() - 1.0).abs() < 1e-6);
        let ang = d.dot(DVec3::NEG_Z).clamp(-1.0, 1.0).acos();
        assert!(ang <= max_rad, "pellet {idx} exceeded cone: {ang} > {max_rad}");
        if idx == 0 {
            assert!(ang <= max_rad * 0.40, "core pellet must stay near center");
        } else if ang > max_rad * 0.30 {
            outer_count += 1;
        }
    }
    assert_eq!(outer_count, 7, "all 7 outer pellets must form the outer spread ring");

    // Longer barrel (MP-155 Taiga) tightens buckshot pattern relative to short barrel (Saiga-12K Storm).
    let taiga = catalog.weapon("s0_taiga").expect("s0_taiga");
    let storm = catalog.weapon("s0_storm").expect("s0_storm");
    assert!(
        shotgun_barrel_spread_mult(taiga.base_barrel_len_m)
            < shotgun_barrel_spread_mult(storm.base_barrel_len_m)
    );

    // Real aerodynamic drag + kinetic falloff: buckshot loses most of its lethality by 50..80 m.
    let sample_at_dist = |ammo: &sector0_weapons::AmmoDef, target_dist_m: f32| -> (f32, f32, f64) {
        let mut b = BulletFlightState::spawn(DVec3::ZERO, DVec3::NEG_Z, ammo, 1.0);
        for _ in 0..400 {
            b.step(0.01);
            if b.traveled_m >= target_dist_m {
                break;
            }
        }
        let (dmg, pen) = effective_terminal_stats(ammo, b.current_speed_mps());
        (dmg, pen, -b.proj.pos.y)
    };

    let (buck_0_dmg, buck_0_pen) = effective_terminal_stats(buck, buck.muzzle_velocity_mps);
    let (buck_15_dmg, _, _) = sample_at_dist(buck, 15.0);
    let (buck_50_dmg, buck_50_pen, buck_50_drop) = sample_at_dist(buck, 50.0);
    let (buck_80_dmg, _, buck_80_drop) = sample_at_dist(buck, 80.0);

    assert!(buck_0_dmg * 8.0 > 240.0, "point-blank full pattern must be lethal");
    assert!(buck_15_dmg < buck_0_dmg * 0.82 && buck_15_dmg > buck_0_dmg * 0.55);
    assert!(
        buck_50_dmg < buck_0_dmg * 0.36,
        "buckshot pellet at 50m must drop sharply: 0m={buck_0_dmg}, 50m={buck_50_dmg}"
    );
    assert!(buck_50_pen < buck_0_pen * 0.30);
    assert!(
        buck_80_dmg < buck_0_dmg * 0.16,
        "buckshot pellet at 80m must deal minimal scratch damage: {buck_80_dmg}"
    );
    assert!(
        buck_80_drop > buck_50_drop * 2.5 && buck_80_drop > 0.45,
        "buckshot drop must accelerate downrange: 50m={buck_50_drop:.3}m, 80m={buck_80_drop:.3}m"
    );

    // 12g slug retains more punch than buckshot at 50m but drops far steeper than 5.45 rifle at 100m.
    let (slug_0_dmg, _) = effective_terminal_stats(slug, slug.muzzle_velocity_mps);
    let (slug_100_dmg, _, slug_100_drop) = sample_at_dist(slug, 100.0);
    let (rifle_0_dmg, _) = effective_terminal_stats(rifle, rifle.muzzle_velocity_mps);
    let (rifle_100_dmg, _, _) = sample_at_dist(rifle, 100.0);
    assert!(
        (slug_100_dmg / slug_0_dmg) < (rifle_100_dmg / rifle_0_dmg) * 0.72,
        "12g slug must decay much faster at 100m than 5.45 rifle"
    );
    assert!(slug_100_drop > 0.35, "12g slug must exhibit noticeable drop at 100m");
}

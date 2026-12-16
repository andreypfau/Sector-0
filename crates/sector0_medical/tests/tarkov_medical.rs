use sector0_medical::armor_hook::{
    ALL_GEAR_ITEM_IDS, ArmorLoadout, ArmorMaterial, ArmorSurfaceResult, ArmorZonePlate,
    BallisticHitInput, GEAR_ID_HELMET_6B47, GEAR_ID_HELMET_OPSCORE_FAST, GEAR_ID_PLATE_CERAMIC_4,
    GEAR_ID_PLATE_STEEL_5, GEAR_ID_PLATE_UHMWPE_3, GEAR_ID_VEST_6B45, evaluate_armored_hit,
    evaluate_armored_hit_with_angle, evaluate_environmental_armor_mitigation, lookup_gear_spec,
    resolve_armored_hit, resolve_armored_hit_detailed,
};
use sector0_medical::{
    AnatomicalBatchHit, AnatomicalHit, BodyZone, DEFAULT_BLEEDOUT_S, DRESS_BANDAGE, DRESS_PLASTER,
    DRESS_SPLINT, DRESS_STAPLES, DRESS_TAMPONADE, DRESS_TOURNIQUET, DamageCause, DismembermentKind,
    LifeState, LimpMode, MAX_WOUNDS_PER_ZONE, OVERKILL_ZONE_DESTROYED, PlayerMedicalState,
    WoundKind, apply_anatomical_damage, apply_anatomical_damage_batch,
    apply_blacked_leg_sprint_tick, apply_zone_damage, classify_unified_dismemberment,
    resolve_anatomical_hit, step_medical,
};

#[test]
fn leg_blackout_drops_movement_speed_and_keeps_player_alive() {
    let mut state = PlayerMedicalState::default();
    assert_eq!(state.zone(BodyZone::Head).max_hp, 35.0);
    assert_eq!(state.zone(BodyZone::Thorax).max_hp, 85.0);
    assert_eq!(state.zone(BodyZone::Stomach).max_hp, 70.0);
    assert_eq!(state.zone(BodyZone::LeftArm).max_hp, 60.0);
    assert_eq!(state.zone(BodyZone::RightArm).max_hp, 60.0);
    assert_eq!(state.zone(BodyZone::LeftLeg).max_hp, 65.0);
    assert_eq!(state.zone(BodyZone::RightLeg).max_hp, 65.0);
    assert_eq!(DEFAULT_BLEEDOUT_S, 60.0);
    assert_eq!(OVERKILL_ZONE_DESTROYED, 5.0);
    assert_eq!(MAX_WOUNDS_PER_ZONE, 4);

    let outcome = apply_zone_damage(&mut state, BodyZone::LeftLeg, 65.0, false);

    assert_eq!(outcome.life_state, LifeState::Alive);
    assert_eq!(outcome.ragdoll, None);
    assert!(!outcome.spawn_blood_pool);

    let leg = state.zone(BodyZone::LeftLeg);
    assert_eq!(leg.hp, 0.0);
    assert!(leg.fractured);
    assert!(leg.bleeding);
    assert_eq!(state.limp_mode, LimpMode::SingleLeg { left_injured: true });
    assert!(
        (state.movement_speed_mult - 0.55).abs() < 1e-3,
        "expected SingleLeg movement_speed_mult == 0.55, got {}",
        state.movement_speed_mult
    );
}

#[test]
fn arm_blackout_increases_aim_sway_and_weapon_penalties_while_alive() {
    let mut state = PlayerMedicalState::default();
    let outcome = apply_zone_damage(&mut state, BodyZone::RightArm, 60.0, false);

    assert_eq!(outcome.life_state, LifeState::Alive);
    assert!(state.zone(BodyZone::RightArm).fractured);
    assert!(state.aim_sway_mult >= 2.2);
    assert!(state.weapon_mods.right_arm_impaired);
    assert!(!state.weapon_mods.left_arm_impaired);
    assert!((state.weapon_mods.recoil_mult - 1.45).abs() < 1e-3);
    assert!((state.weapon_mods.ads_speed_mult - 0.70).abs() < 1e-3);
    assert!((state.weapon_mods.reload_speed_mult - 0.72).abs() < 1e-3);
    assert!((state.weapon_mods.med_procedure_speed_mult - 0.80).abs() < 1e-3);

    // Black out second arm too -> double-arm penalties.
    apply_zone_damage(&mut state, BodyZone::LeftArm, 60.0, false);
    assert!(state.weapon_mods.left_arm_impaired);
    assert!((state.weapon_mods.recoil_mult - 2.10).abs() < 1e-3);
    assert!((state.weapon_mods.ads_speed_mult - 0.45).abs() < 1e-3);
    assert!((state.weapon_mods.reload_speed_mult - 0.48).abs() < 1e-3);
    assert!((state.weapon_mods.med_procedure_speed_mult - 0.62).abs() < 1e-3);
}

#[test]
fn moderate_overkill_transitions_to_downed_not_dead() {
    let mut state = PlayerMedicalState::default();
    let first = apply_zone_damage(&mut state, BodyZone::Thorax, 65.0, false);
    assert_eq!(first.life_state, LifeState::Alive);
    assert_eq!(state.zone(BodyZone::Thorax).hp, 20.0);

    let finishing = apply_zone_damage(&mut state, BodyZone::Thorax, 25.0, false);
    assert!(
        matches!(finishing.life_state, LifeState::Downed { bleedout_s } if (bleedout_s - 60.0).abs() < 1e-3),
        "expected Downed(60.0), got {:?}",
        finishing.life_state
    );
    assert_eq!(finishing.ragdoll, None);
    assert!(!finishing.spawn_blood_pool);
}

#[test]
fn extreme_overkill_headshot_destroys_zone_and_spawns_blood_pool() {
    let mut state = PlayerMedicalState::default();
    let chip = apply_zone_damage(&mut state, BodyZone::Head, 7.0, false);
    assert_eq!(chip.life_state, LifeState::Alive);
    assert!((state.zone(BodyZone::Head).hp - 28.0).abs() < 1e-4);

    // 180 / 35 = 5.14 >= 5.0 strict zone destruction threshold against base_max_hp.
    let shell = apply_zone_damage(&mut state, BodyZone::Head, 180.0, false);
    assert_eq!(shell.life_state, LifeState::Dead);
    assert_eq!(
        shell.ragdoll,
        Some(DismembermentKind::ZoneDestroyed(BodyZone::Head))
    );
    assert!(shell.spawn_blood_pool);
}

#[test]
fn moderate_overkill_headshot_yields_intact_ragdoll() {
    let mut state = PlayerMedicalState::default();
    // 90 / 35 = 2.57 (>= 2.5 instant death, < 5.0 zone destruction)
    let hit = apply_zone_damage(&mut state, BodyZone::Head, 90.0, false);
    assert_eq!(hit.life_state, LifeState::Dead);
    assert_eq!(hit.ragdoll, Some(DismembermentKind::IntactRagdoll));
    assert!(hit.spawn_blood_pool);
}

#[test]
fn massive_explosive_yields_full_blast_scatter() {
    let mut state = PlayerMedicalState::default();
    let blast = apply_anatomical_damage(
        &mut state,
        AnatomicalHit::default_for(BodyZone::Thorax),
        300.0,
        DamageCause::Blast,
        0.0,
        650.0,
        2.0,
        0.5,
    );
    assert_eq!(blast.life_state, LifeState::Dead);
    assert_eq!(blast.ragdoll, Some(DismembermentKind::FullBlastScatter));
    assert!(blast.spawn_blood_pool);
}

#[test]
fn anatomical_hit_splits_left_right_arms_and_legs_by_local_x() {
    // Facing -Z (yaw_rad = 0): right is +X, left is -X.
    let foot = [10.0, 0.0, 20.0];
    let left_arm = resolve_anatomical_hit(foot, 0.0, [9.70, 1.15, 20.0], [0.0, 0.0, 1.0]);
    assert_eq!(left_arm.zone, BodyZone::LeftArm);
    assert!((0.15..=0.85).contains(&left_arm.surface_u));
    assert!((0.15..=0.85).contains(&left_arm.surface_v));

    let right_arm = resolve_anatomical_hit(foot, 0.0, [10.30, 1.15, 20.0], [0.0, 0.0, 1.0]);
    assert_eq!(right_arm.zone, BodyZone::RightArm);

    let thorax = resolve_anatomical_hit(foot, 0.0, [10.05, 1.20, 20.0], [0.0, 0.0, 1.0]);
    assert_eq!(thorax.zone, BodyZone::Thorax);

    let stomach = resolve_anatomical_hit(foot, 0.0, [10.05, 0.85, 20.0], [0.0, 0.0, 1.0]);
    assert_eq!(stomach.zone, BodyZone::Stomach);

    let left_leg = resolve_anatomical_hit(foot, 0.0, [9.82, 0.40, 20.0], [0.0, 0.0, 1.0]);
    assert_eq!(left_leg.zone, BodyZone::LeftLeg);

    let right_leg = resolve_anatomical_hit(foot, 0.0, [10.18, 0.40, 20.0], [0.0, 0.0, 1.0]);
    assert_eq!(right_leg.zone, BodyZone::RightLeg);

    let head = resolve_anatomical_hit(foot, 0.0, [10.0, 1.55, 20.0], [0.0, 0.0, 1.0]);
    assert_eq!(head.zone, BodyZone::Head);
}

#[test]
fn single_vs_double_leg_fracture_limp_modes_and_sprint_tick() {
    let mut state = PlayerMedicalState::default();
    apply_anatomical_damage(
        &mut state,
        AnatomicalHit::default_for(BodyZone::RightLeg),
        65.0,
        DamageCause::Fall,
        0.0,
        0.0,
        0.0,
        0.1,
    );
    assert_eq!(
        state.limp_mode,
        LimpMode::SingleLeg {
            left_injured: false
        }
    );
    assert!((state.movement_speed_mult - 0.55).abs() < 1e-3);

    let hp_before = state.total_hp();
    apply_blacked_leg_sprint_tick(&mut state, 0.75);
    // 2.5 HP * 0.70 limb overflow = 1.75 HP total lost across live zones.
    let lost = hp_before - state.total_hp();
    assert!(
        (lost - 1.75).abs() < 0.05,
        "expected ~1.75 HP overflow on single blacked leg sprint, lost {lost}"
    );

    apply_anatomical_damage(
        &mut state,
        AnatomicalHit::default_for(BodyZone::LeftLeg),
        65.0,
        DamageCause::Fall,
        0.0,
        0.0,
        0.0,
        0.1,
    );
    assert_eq!(state.limp_mode, LimpMode::BothLegs);
    assert!((state.movement_speed_mult - 0.32).abs() < 1e-3);

    let hp_before_2 = state.total_hp();
    apply_blacked_leg_sprint_tick(&mut state, 0.75);
    // 4.5 HP * 0.70 limb overflow = 3.15 HP lost.
    let lost_2 = hp_before_2 - state.total_hp();
    assert!(
        (lost_2 - 3.15).abs() < 0.05,
        "expected ~3.15 HP overflow on double blacked leg sprint, lost {lost_2}"
    );
}

#[test]
fn stomach_zero_hp_overflow_is_1_5x_and_limb_is_0_7x() {
    let mut s_limb = PlayerMedicalState::default();
    apply_zone_damage(&mut s_limb, BodyZone::LeftArm, 60.0, false);
    let before_limb = s_limb.total_hp();
    apply_zone_damage(&mut s_limb, BodyZone::LeftArm, 20.0, false);
    assert!((before_limb - s_limb.total_hp() - 14.0).abs() < 0.05);

    let mut s_stomach = PlayerMedicalState::default();
    apply_zone_damage(&mut s_stomach, BodyZone::Stomach, 70.0, false);
    let before_stomach = s_stomach.total_hp();
    apply_zone_damage(&mut s_stomach, BodyZone::Stomach, 20.0, false);
    assert!((before_stomach - s_stomach.total_hp() - 30.0).abs() < 0.05);
}

#[test]
fn strict_dismemberment_threshold_for_living_downed_and_postmortem() {
    // 12.7 mm bullet lethal hit (< 30 mm, overkill < 5.0) -> IntactRagdoll.
    assert_eq!(
        classify_unified_dismemberment(BodyZone::Head, 2.8, DamageCause::Ballistic, 12.7, 0.0, 0.0),
        DismembermentKind::IntactRagdoll
    );
    // 30 mm cannon direct hit -> ZoneDestroyed.
    assert_eq!(
        classify_unified_dismemberment(
            BodyZone::RightArm,
            1.2,
            DamageCause::Ballistic,
            30.0,
            0.0,
            0.0
        ),
        DismembermentKind::ZoneDestroyed(BodyZone::RightArm)
    );
    // Tank track crush (including post-mortem) -> Crushed.
    assert_eq!(
        classify_unified_dismemberment(
            BodyZone::Thorax,
            1.0,
            DamageCause::TrackCrush,
            0.0,
            0.0,
            0.0
        ),
        DismembermentKind::Crushed
    );
    // Point-blank blast epicenter (>= 600 kPa, dist <= 3.5 m) -> FullBlastScatter.
    assert_eq!(
        classify_unified_dismemberment(BodyZone::Thorax, 1.5, DamageCause::Blast, 0.0, 620.0, 2.5),
        DismembermentKind::FullBlastScatter
    );
    // Distant blast (> 3.5 m) -> IntactRagdoll.
    assert_eq!(
        classify_unified_dismemberment(BodyZone::Thorax, 1.5, DamageCause::Blast, 0.0, 620.0, 5.0),
        DismembermentKind::IntactRagdoll
    );
    // Post-mortem crush on already-Dead state still reports Crushed.
    let mut dead_state = PlayerMedicalState {
        life_state: LifeState::Dead,
        ..PlayerMedicalState::default()
    };
    let pm = apply_anatomical_damage(
        &mut dead_state,
        AnatomicalHit::default_for(BodyZone::Thorax),
        200.0,
        DamageCause::TrackCrush,
        0.0,
        0.0,
        0.0,
        0.5,
    );
    assert_eq!(pm.life_state, LifeState::Dead);
    assert_eq!(pm.ragdoll, Some(DismembermentKind::Crushed));
}

#[test]
fn armor_hook_stops_sub_pen_round_and_applies_blunt_without_bleed() {
    let mut state = PlayerMedicalState::default();
    let mut armor = ArmorLoadout {
        front_plate: Some(ArmorZonePlate {
            zone_mask: (1 << BodyZone::Thorax.wire_index()) | (1 << BodyZone::Stomach.wire_index()),
            armor_class: 4,
            durability: 50.0,
            max_durability: 50.0,
            blunt_throughput: 0.15,
            ..ArmorZonePlate::default()
        }),
        ..ArmorLoadout::default()
    };
    let hit = BallisticHitInput {
        zone: BodyZone::Thorax,
        surface_side: 0, // Front
        surface_u: 0.5,
        surface_v: 0.5,
        caliber_mm: 5.45,
        pen_power: 28.0, // < class 4 * 10 = 40.0
        flesh_damage: 50.0,
        armor_damage: 12.0,
        bleed_chance: 0.9,
        fracture_chance: 0.0,
        cause: DamageCause::Ballistic,
    };

    let out = resolve_armored_hit(&mut state, &mut armor, hit, 0.2);
    assert_eq!(out.life_state, LifeState::Alive);
    // 50 * 0.15 = 7.5 blunt damage -> Thorax 85 - 7.5 = 77.5
    assert!((state.zone(BodyZone::Thorax).hp - 77.5).abs() < 0.05);
    assert!(!state.zone(BodyZone::Thorax).bleeding);
    assert_eq!(state.zone(BodyZone::Thorax).wound_count(), 0);
    // Material destructibility wear: 12.0 * 0.55 * 0.50 (Aramid) = 3.30 -> 46.70
    assert!((armor.front_plate.unwrap().durability - 46.70).abs() < 0.05);

    // Verify all 6 dressing bitflags are distinct non-zero powers of two.
    let masks = [
        DRESS_PLASTER,
        DRESS_BANDAGE,
        DRESS_TOURNIQUET,
        DRESS_SPLINT,
        DRESS_STAPLES,
        DRESS_TAMPONADE,
    ];
    let combined = masks.iter().fold(0u8, |acc, &m| acc | m);
    assert_eq!(combined.count_ones(), 6);
}

#[test]
fn shrapnel_creates_lodged_shrapnel_and_bleed_wounds() {
    let mut state = PlayerMedicalState::default();
    let hit = AnatomicalHit {
        zone: BodyZone::RightArm,
        surface_side: 2,
        surface_u: 0.4,
        surface_v: 0.6,
    };
    apply_anatomical_damage(
        &mut state,
        hit,
        24.0,
        DamageCause::Shrapnel,
        0.0,
        0.0,
        0.0,
        0.2,
    );
    let arm = state.zone(BodyZone::RightArm);
    assert!(arm.has_wound(WoundKind::HeavyBleed) || arm.has_wound(WoundKind::LightBleed));
    assert!(arm.has_wound(WoundKind::LodgedShrapnel));
}

#[test]
fn zero_hp_guard_never_nan_and_downed_followup_transitions_to_dead() {
    let mut state = PlayerMedicalState::default();
    apply_zone_damage(&mut state, BodyZone::LeftLeg, 65.0, false);
    assert_eq!(state.zone(BodyZone::LeftLeg).hp, 0.0);

    let zero_hit = apply_zone_damage(&mut state, BodyZone::LeftLeg, 5.0, false);
    assert_eq!(zero_hit.life_state, LifeState::Alive);
    for z in &state.zones {
        assert!(z.hp.is_finite());
        assert!(!z.hp.is_nan());
    }
    assert!(state.movement_speed_mult.is_finite());
    assert!(state.aim_sway_mult.is_finite());

    apply_zone_damage(&mut state, BodyZone::Thorax, 60.0, false);
    let downed = apply_zone_damage(&mut state, BodyZone::Thorax, 25.0, false);
    assert!(matches!(downed.life_state, LifeState::Downed { .. }));

    assert_eq!(step_medical(&mut state, 2.0), None);
    assert!(matches!(state.life_state, LifeState::Downed { .. }));

    let mut state_head = state.clone();
    let finish_head = apply_zone_damage(&mut state_head, BodyZone::Head, 35.0, false);
    assert_eq!(finish_head.life_state, LifeState::Dead);
    assert_eq!(finish_head.ragdoll, Some(DismembermentKind::IntactRagdoll));
    assert!(finish_head.spawn_blood_pool);

    let finish_thorax = apply_zone_damage(&mut state, BodyZone::Thorax, 15.0, false);
    assert_eq!(finish_thorax.life_state, LifeState::Dead);
    assert!(finish_thorax.ragdoll.is_some());
    assert!(finish_thorax.spawn_blood_pool);
}

#[test]
fn downed_bleedout_ticks_to_death_and_ignores_invalid_inputs() {
    let mut state = PlayerMedicalState::default();
    apply_zone_damage(&mut state, BodyZone::Thorax, 65.0, false);
    apply_zone_damage(&mut state, BodyZone::Thorax, 20.0, false);
    assert!(matches!(state.life_state, LifeState::Downed { .. }));

    let before = state.clone();
    let nan_out = apply_zone_damage(&mut state, BodyZone::Head, f32::NAN, false);
    assert_eq!(nan_out.life_state, before.life_state);
    assert_eq!(nan_out.ragdoll, None);
    let neg_out = apply_zone_damage(&mut state, BodyZone::Head, -10.0, false);
    assert_eq!(neg_out.life_state, before.life_state);
    assert_eq!(step_medical(&mut state, f32::NAN), None);
    assert_eq!(step_medical(&mut state, f32::INFINITY), None);
    assert_eq!(step_medical(&mut state, -1.0), None);
    assert_eq!(state, before);

    // Advance bleedout to completion (works even if bleeds slowed or active).
    let ragdoll = step_medical(&mut state, DEFAULT_BLEEDOUT_S * 3.0);
    assert_eq!(ragdoll, Some(DismembermentKind::IntactRagdoll));
    assert_eq!(state.life_state, LifeState::Dead);
    assert_eq!(state.movement_speed_mult, 0.0);

    assert_eq!(step_medical(&mut state, 1.0), None);
    // Normal ballistic hit on already-dead body does not trigger dismemberment.
    let after_dead = apply_anatomical_damage(
        &mut state,
        AnatomicalHit::default_for(BodyZone::Head),
        40.0,
        DamageCause::Ballistic,
        7.62,
        0.0,
        0.0,
        0.5,
    );
    assert_eq!(after_dead.life_state, LifeState::Dead);
    assert_eq!(after_dead.ragdoll, None);
}

#[test]
fn active_bleeding_drains_hp_and_can_down_player() {
    let mut state = PlayerMedicalState::default();
    apply_zone_damage(&mut state, BodyZone::LeftLeg, 65.0, false);
    apply_zone_damage(&mut state, BodyZone::Thorax, 84.0, false);
    assert_eq!(state.life_state, LifeState::Alive);

    assert_eq!(step_medical(&mut state, 25.0), None);
    assert!(
        matches!(state.life_state, LifeState::Downed { .. }),
        "expected bleeding overflow to down low-Thorax player, got {:?}",
        state.life_state
    );
}

#[test]
fn worn_down_head_hit_by_small_round_downs_without_decapitation() {
    let mut state = PlayerMedicalState::default();
    state.zone_mut(BodyZone::Head).hp = 1.0;
    let out = apply_anatomical_damage(
        &mut state,
        AnatomicalHit::default_for(BodyZone::Head),
        6.0,
        DamageCause::Ballistic,
        7.62,
        0.0,
        0.0,
        0.5,
    );
    assert!(matches!(out.life_state, LifeState::Downed { .. }));
    assert_eq!(out.ragdoll, None);
}

#[test]
fn single_blast_batch_thorax_and_head_downs_instead_of_instant_kill() {
    let mut state = PlayerMedicalState::default();
    let batch = [
        AnatomicalBatchHit {
            hit: AnatomicalHit::default_for(BodyZone::Thorax),
            damage: 90.0,
            rng_unit: 0.2,
        },
        AnatomicalBatchHit {
            hit: AnatomicalHit::default_for(BodyZone::Head),
            damage: 25.0,
            rng_unit: 0.3,
        },
    ];
    let out =
        apply_anatomical_damage_batch(&mut state, &batch, DamageCause::Blast, 0.0, 120.0, 6.0);
    assert!(
        matches!(out.life_state, LifeState::Downed { .. }),
        "single survivable blast batch must leave victim Downed, got {:?}",
        out.life_state
    );
    assert_eq!(out.ragdoll, None);
}

#[test]
fn ballistic_ammo_bleed_and_fracture_chances_differentiate_rounds_and_armor_surfaces() {
    // 1) Unarmored high-bleed/fracture round on LeftLeg produces both Bleed and Fracture.
    let mut leg_state = PlayerMedicalState::default();
    let mut no_armor = ArmorLoadout::default();
    let sp_leg_hit = BallisticHitInput {
        zone: BodyZone::LeftLeg,
        surface_side: 0,
        surface_u: 0.5,
        surface_v: 0.5,
        caliber_mm: 5.45,
        pen_power: 12.0,
        flesh_damage: 42.0,
        armor_damage: 10.0,
        bleed_chance: 0.85,
        fracture_chance: 0.80,
        cause: DamageCause::Ballistic,
    };
    let (_, eval_unarmored) =
        resolve_armored_hit_detailed(&mut leg_state, &mut no_armor, sp_leg_hit, 0.15);
    assert_eq!(eval_unarmored.surface, ArmorSurfaceResult::Unarmored);
    assert!(!eval_unarmored.exit_armored);
    assert!(leg_state.zone(BodyZone::LeftLeg).bleeding);
    assert!(leg_state.zone(BodyZone::LeftLeg).fractured);

    // 2) Low-bleed round with high rng roll produces zero bleed & zero fracture on non-blacked limb.
    let mut clean_state = PlayerMedicalState::default();
    let ap_leg_hit = BallisticHitInput {
        bleed_chance: 0.15,
        fracture_chance: 0.10,
        flesh_damage: 25.0,
        ..sp_leg_hit
    };
    resolve_armored_hit_detailed(&mut clean_state, &mut no_armor, ap_leg_hit, 0.80);
    assert!(!clean_state.zone(BodyZone::LeftLeg).bleeding);
    assert!(!clean_state.zone(BodyZone::LeftLeg).fractured);

    // 3) Front plate stops bullet -> StoppedByArmor, zero bleeding, zero wounds even with high bleed_chance!
    let mut armored_state = PlayerMedicalState::default();
    let thorax_mask = 1u8 << BodyZone::Thorax.wire_index();
    let mut front_only_armor = ArmorLoadout {
        front_plate: Some(ArmorZonePlate {
            zone_mask: thorax_mask,
            armor_class: 4,
            durability: 60.0,
            max_durability: 60.0,
            blunt_throughput: 0.15,
            ..ArmorZonePlate::default()
        }),
        ..ArmorLoadout::default()
    };
    let stopped_hit = BallisticHitInput {
        zone: BodyZone::Thorax,
        surface_side: 0,
        pen_power: 25.0,
        flesh_damage: 55.0,
        bleed_chance: 1.0,
        fracture_chance: 1.0,
        ..sp_leg_hit
    };
    let (_, eval_stop) =
        resolve_armored_hit_detailed(&mut armored_state, &mut front_only_armor, stopped_hit, 0.01);
    assert_eq!(eval_stop.surface, ArmorSurfaceResult::StoppedByArmor);
    assert!(!armored_state.zone(BodyZone::Thorax).bleeding);
    assert_eq!(armored_state.zone(BodyZone::Thorax).wound_count(), 0);

    // 4) High-pen round pierces front plate; back is unarmored -> PenetratedArmor with exit_armored = false.
    let pen_hit = BallisticHitInput {
        pen_power: 52.0,
        ..stopped_hit
    };
    let (_, eval_pen) =
        resolve_armored_hit_detailed(&mut armored_state, &mut front_only_armor, pen_hit, 0.05);
    assert_eq!(eval_pen.surface, ArmorSurfaceResult::PenetratedArmor);
    assert!(!eval_pen.exit_armored);
    assert!(armored_state.zone(BodyZone::Thorax).bleeding);
}

#[test]
fn block5_open_face_ears_ricochet_independent_plates_and_environmental_mitigation() {
    assert_eq!(ALL_GEAR_ITEM_IDS.len(), 10);
    for id in ALL_GEAR_ITEM_IDS {
        assert!(lookup_gear_spec(id).is_some(), "missing gear spec for {id}");
    }

    // 1) Open face bypasses helmet (side=0, v<=0.68), while helmet dome (v=0.82) stops 5.45 PS (pen 31 < 32)
    let mut helm_6b47 = ArmorLoadout {
        helmet: ArmorZonePlate::from_gear_id(GEAR_ID_HELMET_6B47, None),
        ..ArmorLoadout::default()
    };
    let face_hit = BallisticHitInput {
        zone: BodyZone::Head,
        surface_side: 0,
        surface_u: 0.5,
        surface_v: 0.42,
        caliber_mm: 5.45,
        pen_power: 31.0,
        flesh_damage: 50.0,
        armor_damage: 14.0,
        bleed_chance: 0.5,
        fracture_chance: 0.2,
        cause: DamageCause::Ballistic,
    };
    assert_eq!(
        evaluate_armored_hit(&mut helm_6b47, face_hit).surface,
        ArmorSurfaceResult::Unarmored
    );
    let dome_hit = BallisticHitInput {
        surface_v: 0.82,
        ..face_hit
    };
    let dome_eval = evaluate_armored_hit(&mut helm_6b47, dome_hit);
    assert_eq!(dome_eval.surface, ArmorSurfaceResult::StoppedByArmor);
    assert_eq!(dome_eval.hit_material, Some(ArmorMaterial::Aramid));

    // 2) 6B47 protects ears (side=2, v=0.40), whereas high-cut Ops-Core FAST exposes ears!
    let ear_hit = BallisticHitInput {
        surface_side: 2,
        surface_v: 0.40,
        ..face_hit
    };
    let mut helm_6b47_ear = ArmorLoadout {
        helmet: ArmorZonePlate::from_gear_id(GEAR_ID_HELMET_6B47, None),
        ..ArmorLoadout::default()
    };
    assert_eq!(
        evaluate_armored_hit(&mut helm_6b47_ear, ear_hit).surface,
        ArmorSurfaceResult::StoppedByArmor
    );
    let mut helm_fast = ArmorLoadout {
        helmet: ArmorZonePlate::from_gear_id(GEAR_ID_HELMET_OPSCORE_FAST, None),
        ..ArmorLoadout::default()
    };
    assert_eq!(
        evaluate_armored_hit(&mut helm_fast, ear_hit).surface,
        ArmorSurfaceResult::Unarmored
    );

    // 3) Grazing helmet dome shot (12 deg <= 28 deg, rng=0.10) ricochets with 0 flesh damage and 15% dur wear!
    let dur_before = helm_6b47.helmet.unwrap().durability;
    let ric_eval = evaluate_armored_hit_with_angle(&mut helm_6b47, dome_hit, 12.0, 0.10);
    assert_eq!(ric_eval.surface, ArmorSurfaceResult::RicochetedOffArmor);
    assert_eq!(ric_eval.effective_damage, 0.0);
    assert_eq!(ric_eval.bleed_chance, 0.0);
    assert!(helm_6b47.helmet.unwrap().durability < dur_before);
    assert!(dur_before - helm_6b47.helmet.unwrap().durability < 0.6);

    // 4) Independent front vs back plates & class stop curves (Class 3=32, 4=44.5, 5=54)
    let mut vest = ArmorLoadout {
        soft_aramid: ArmorZonePlate::from_gear_id(GEAR_ID_VEST_6B45, None),
        front_plate: ArmorZonePlate::from_gear_id(GEAR_ID_PLATE_STEEL_5, None),
        back_plate: ArmorZonePlate::from_gear_id(GEAR_ID_PLATE_UHMWPE_3, None),
        helmet: ArmorZonePlate::from_gear_id(GEAR_ID_HELMET_6B47, None),
    };
    let ap_545_bs = BallisticHitInput {
        zone: BodyZone::Thorax,
        surface_side: 0,
        surface_u: 0.5,
        surface_v: 0.5,
        caliber_mm: 5.45,
        pen_power: 51.0, // stopped by fresh Steel Class 5 (54.0), pierces UHMWPE Class 3 (32.0)!
        flesh_damage: 42.0,
        armor_damage: 26.0,
        bleed_chance: 0.4,
        fracture_chance: 0.2,
        cause: DamageCause::Ballistic,
    };
    assert_eq!(
        evaluate_armored_hit(&mut vest, ap_545_bs).surface,
        ArmorSurfaceResult::StoppedByArmor
    );
    let back_hit = BallisticHitInput {
        surface_side: 1,
        ..ap_545_bs
    };
    assert_eq!(
        evaluate_armored_hit(&mut vest, back_hit).surface,
        ArmorSurfaceResult::PenetratedArmor
    );

    // Class 4 ceramic stops 5.56 M855A1 (pen 44 < 44.5) when fresh, pierced by 5.45 BP (45)
    let mut cer_vest = ArmorLoadout {
        front_plate: ArmorZonePlate::from_gear_id(GEAR_ID_PLATE_CERAMIC_4, None),
        ..ArmorLoadout::default()
    };
    assert_eq!(
        evaluate_armored_hit(&mut cer_vest, BallisticHitInput { pen_power: 44.0, ..ap_545_bs }).surface,
        ArmorSurfaceResult::StoppedByArmor
    );
    assert_eq!(
        evaluate_armored_hit(&mut cer_vest, BallisticHitInput { pen_power: 45.0, ..ap_545_bs }).surface,
        ArmorSurfaceResult::PenetratedArmor
    );

    // 5) Environmental mitigation: Blast (0.72 torso / 0.78 head), Blunt (0.55 class 5), Fire (0.60 torso)
    let (blast_torso, _) = evaluate_environmental_armor_mitigation(
        &mut vest,
        BodyZone::Thorax,
        0,
        0.5,
        DamageCause::Blast,
        100.0,
    );
    assert!((blast_torso - 72.0).abs() < 0.05);
    let (blast_head, _) = evaluate_environmental_armor_mitigation(
        &mut vest,
        BodyZone::Head,
        0,
        0.85,
        DamageCause::Blast,
        100.0,
    );
    assert!((blast_head - 78.0).abs() < 0.05);
    let (blunt_torso, _) = evaluate_environmental_armor_mitigation(
        &mut vest,
        BodyZone::Thorax,
        0,
        0.5,
        DamageCause::BluntImpact,
        20.0,
    );
    assert!((blunt_torso - 11.0).abs() < 0.05);
    let (fire_torso, _) = evaluate_environmental_armor_mitigation(
        &mut vest,
        BodyZone::Stomach,
        0,
        0.5,
        DamageCause::Fire,
        10.0,
    );
    assert!((fire_torso - 6.0).abs() < 0.05);
}

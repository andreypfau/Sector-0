use sector0_medical::{
    BodyZone, DEFAULT_BLEEDOUT_S, DismembermentKind, LifeState, PlayerMedicalState,
    apply_zone_damage, step_medical,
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

    let outcome = apply_zone_damage(&mut state, BodyZone::LeftLeg, 65.0, false);

    assert_eq!(outcome.life_state, LifeState::Alive);
    assert_eq!(outcome.ragdoll, None);
    assert!(!outcome.spawn_blood_pool);

    let leg = state.zone(BodyZone::LeftLeg);
    assert_eq!(leg.hp, 0.0);
    assert!(leg.fractured);
    assert!(leg.bleeding);
    assert!(
        state.movement_speed_mult <= 0.45 && state.movement_speed_mult > 0.0,
        "expected movement_speed_mult <= 0.45 and > 0.0, got {}",
        state.movement_speed_mult
    );
}

#[test]
fn arm_blackout_increases_aim_sway_while_alive() {
    let mut state = PlayerMedicalState::default();
    let outcome = apply_zone_damage(&mut state, BodyZone::RightArm, 60.0, false);

    assert_eq!(outcome.life_state, LifeState::Alive);
    assert!(state.zone(BodyZone::RightArm).fractured);
    assert!(state.aim_sway_mult > 1.5);
}

#[test]
fn moderate_overkill_transitions_to_downed_not_dead() {
    let mut state = PlayerMedicalState::default();
    let first = apply_zone_damage(&mut state, BodyZone::Thorax, 65.0, false);
    assert_eq!(first.life_state, LifeState::Alive);
    assert_eq!(state.zone(BodyZone::Thorax).hp, 20.0);

    let finishing = apply_zone_damage(&mut state, BodyZone::Thorax, 25.0, false);
    assert!(
        matches!(finishing.life_state, LifeState::Downed { bleedout_s } if bleedout_s > 0.0),
        "expected Downed, got {:?}",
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

    let shell = apply_zone_damage(&mut state, BodyZone::Head, 140.0, false);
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
    // 90 / 35 = 2.57 (>= 2.5 instant death, < 4.0 zone destruction)
    let hit = apply_zone_damage(&mut state, BodyZone::Head, 90.0, false);
    assert_eq!(hit.life_state, LifeState::Dead);
    assert_eq!(hit.ragdoll, Some(DismembermentKind::IntactRagdoll));
    assert!(hit.spawn_blood_pool);
}

#[test]
fn massive_explosive_yields_full_blast_scatter() {
    let mut state = PlayerMedicalState::default();
    // 300 / 85 = 3.53 (>= 3.0 explosive threshold)
    let blast = apply_zone_damage(&mut state, BodyZone::Thorax, 300.0, true);
    assert_eq!(blast.life_state, LifeState::Dead);
    assert_eq!(blast.ragdoll, Some(DismembermentKind::FullBlastScatter));
    assert!(blast.spawn_blood_pool);
}

#[test]
fn zero_hp_guard_never_nan_and_downed_followup_transitions_to_dead() {
    let mut state = PlayerMedicalState::default();
    apply_zone_damage(&mut state, BodyZone::LeftLeg, 65.0, false);
    assert_eq!(state.zone(BodyZone::LeftLeg).hp, 0.0);

    // Follow-up hit to an already-0.0 HP zone must not divide by zero or produce NaN.
    let zero_hit = apply_zone_damage(&mut state, BodyZone::LeftLeg, 5.0, false);
    assert_eq!(zero_hit.life_state, LifeState::Alive);
    for z in &state.zones {
        assert!(z.hp.is_finite());
        assert!(!z.hp.is_nan());
    }
    assert!(state.movement_speed_mult.is_finite());
    assert!(state.aim_sway_mult.is_finite());

    // Down the player via Thorax depletion.
    apply_zone_damage(&mut state, BodyZone::Thorax, 60.0, false);
    let downed = apply_zone_damage(&mut state, BodyZone::Thorax, 25.0, false);
    assert!(matches!(downed.life_state, LifeState::Downed { .. }));

    // Tick bleedout partially.
    assert_eq!(step_medical(&mut state, 2.0), None);
    assert!(matches!(state.life_state, LifeState::Downed { .. }));

    // Lethal follow-up to Head (even with overkill_ratio = 1.0) must transition to Dead,
    // NOT re-enter Downed.
    let mut state_head = state.clone();
    let finish_head = apply_zone_damage(&mut state_head, BodyZone::Head, 35.0, false);
    assert_eq!(finish_head.life_state, LifeState::Dead);
    assert_eq!(finish_head.ragdoll, Some(DismembermentKind::IntactRagdoll));
    assert!(finish_head.spawn_blood_pool);

    // Lethal follow-up to already-0.0 Thorax while Downed must also transition cleanly to Dead.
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

    // Non-finite or non-positive inputs are safely ignored.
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

    // Advance bleedout to completion.
    let ragdoll = step_medical(&mut state, DEFAULT_BLEEDOUT_S + 0.5);
    assert_eq!(ragdoll, Some(DismembermentKind::IntactRagdoll));
    assert_eq!(state.life_state, LifeState::Dead);
    assert_eq!(state.movement_speed_mult, 0.0);

    // Further ticks/hits after death do nothing.
    assert_eq!(step_medical(&mut state, 1.0), None);
    let after_dead = apply_zone_damage(&mut state, BodyZone::Head, 100.0, true);
    assert_eq!(after_dead.life_state, LifeState::Dead);
    assert_eq!(after_dead.ragdoll, None);
    assert!(!after_dead.spawn_blood_pool);
}

#[test]
fn active_bleeding_drains_hp_and_can_down_player() {
    let mut state = PlayerMedicalState::default();
    // Black out LeftLeg -> bleeding = true, and chip Thorax low so bleed overflow downs player.
    apply_zone_damage(&mut state, BodyZone::LeftLeg, 65.0, false);
    apply_zone_damage(&mut state, BodyZone::Thorax, 84.0, false);
    assert_eq!(state.life_state, LifeState::Alive);

    // Tick 10s of bleeding from LeftLeg (0.0 HP) -> overflows across live zones including Thorax.
    assert_eq!(step_medical(&mut state, 10.0), None);
    assert!(
        matches!(state.life_state, LifeState::Downed { .. }),
        "expected bleeding overflow to down low-Thorax player, got {:?}",
        state.life_state
    );
}

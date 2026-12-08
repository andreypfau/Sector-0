use sector0_medical::metabolism::{
    ActivityLevel, BlisterDrug, ProvisionKind, SyringeDrug, apply_blister_pills,
    apply_provision_portion, apply_syringe_dose, revive_downed_with_adrenaline,
    revive_downed_with_ifak, step_physiology,
};
use sector0_medical::{
    AnatomicalHit, BodyZone, DamageCause, LifeState, PlayerMedicalState, WoundInstance, WoundKind,
    apply_anatomical_damage,
};

#[test]
fn stomach_zero_hp_accelerates_drain_and_triggers_cough() {
    let mut state = PlayerMedicalState::default();
    state.zone_mut(BodyZone::Stomach).hp = 0.0;
    state.recompute_modifiers();

    let h0 = state.meta.hydration;
    let e0 = state.meta.energy;
    let mut coughed = false;
    for _ in 0..25 {
        let ev = step_physiology(&mut state, 1.0, ActivityLevel::Idle);
        coughed |= ev.coughed;
    }

    // 25s idle with Stomach==0: hydration loses 0.042*4.5*25 = 4.725, energy loses 0.028*3.0*25 = 2.10.
    let h_lost = h0 - state.meta.hydration;
    let e_lost = e0 - state.meta.energy;
    assert!(
        (h_lost - 4.725).abs() < 0.15,
        "expected ~4.725 hydration loss, got {h_lost}"
    );
    assert!(
        (e_lost - 2.10).abs() < 0.15,
        "expected ~2.10 energy loss, got {e_lost}"
    );
    assert!(coughed, "expected stomach blackout cough event within 25s");
    assert!(state.meta.cough_event_seq >= 1);
}

#[test]
fn dehydration_and_starvation_damage_and_penalties() {
    let mut dehydrated = PlayerMedicalState::default();
    dehydrated.meta.hydration = 0.0;
    let hp_before = dehydrated.total_hp();
    step_physiology(&mut dehydrated, 2.0, ActivityLevel::Idle);
    // 0.45 HP/s * 2.0 s = 0.90 HP total across live zones.
    let lost = hp_before - dehydrated.total_hp();
    assert!(
        (lost - 0.90).abs() < 0.08,
        "expected ~0.90 dehydration HP loss, got {lost}"
    );

    let mut starved = PlayerMedicalState::default();
    starved.meta.energy = 0.0;
    let hp_before_s = starved.total_hp();
    step_physiology(&mut starved, 2.0, ActivityLevel::Idle);
    let lost_s = hp_before_s - starved.total_hp();
    assert!(
        (lost_s - 0.60).abs() < 0.08,
        "expected ~0.60 starvation HP loss, got {lost_s}"
    );
    assert!((starved.movement_speed_mult - 0.72).abs() < 0.05);
    assert!(starved.aim_sway_mult >= 1.75);
}

#[test]
fn overdose_from_pills_and_adrenaline_triggers_vomit_and_charcoal_clears_it() {
    let mut state = PlayerMedicalState::default();
    // 3 analgin pills (+0.58 tox, -20 hydration) + 0.50 ml adrenaline (+0.20 tox) -> 0.78 >= 0.75.
    apply_blister_pills(&mut state, BlisterDrug::Analgin, 3);
    assert!((state.meta.toxicity_01 - 0.58).abs() < 1e-3);
    assert!((state.meta.hydration - 80.0).abs() < 1e-3);

    apply_syringe_dose(&mut state, SyringeDrug::Adrenaline, 50);
    assert!((state.meta.toxicity_01 - 0.78).abs() < 1e-3);

    let h_pre_vomit = state.meta.hydration;
    let e_pre_vomit = state.meta.energy;
    let mut vomited = false;
    for _ in 0..30 {
        let ev = step_physiology(&mut state, 1.0, ActivityLevel::Idle);
        if ev.vomited {
            vomited = true;
            break;
        }
    }
    assert!(vomited, "expected vomit episode at toxicity >= 0.75");
    assert!(state.meta.vomit_event_seq >= 1);
    assert!(h_pre_vomit - state.meta.hydration >= 17.5);
    assert!(e_pre_vomit - state.meta.energy >= 13.5);

    // Take 2 charcoal pills -> removes 0.35 toxicity and 0.60 nausea.
    state.meta.toxicity_01 = 0.65;
    state.meta.nausea_01 = 0.80;
    apply_blister_pills(&mut state, BlisterDrug::Charcoal, 2);
    assert!((state.meta.toxicity_01 - 0.30).abs() < 1e-3);
    assert!((state.meta.nausea_01 - 0.20).abs() < 1e-3);
}

#[test]
fn energy_drink_plus_adrenaline_synergy_adds_0_22_toxicity() {
    let mut state = PlayerMedicalState::default();
    apply_provision_portion(&mut state, ProvisionKind::EnergyDrink);
    assert!((state.meta.toxicity_01 - 0.08).abs() < 1e-3);

    // Injecting 0.50 ml adrenaline within 120s window adds +0.20 + 0.22 cardiac synergy.
    apply_syringe_dose(&mut state, SyringeDrug::Adrenaline, 50);
    assert!(
        (state.meta.toxicity_01 - 0.50).abs() < 1e-3,
        "expected 0.08 + 0.20 + 0.22 = 0.50 toxicity, got {}",
        state.meta.toxicity_01
    );
}

#[test]
fn downed_bleedout_ticks_realtime_doubles_on_heavy_bleed_slows_when_stopped_and_revives() {
    let mut state = PlayerMedicalState::default();
    // Put player into Downed with HeavyBleed on Thorax.
    apply_anatomical_damage(
        &mut state,
        AnatomicalHit::default_for(BodyZone::Thorax),
        65.0,
        DamageCause::Ballistic,
        7.62,
        0.0,
        0.0,
        0.5,
    );
    apply_anatomical_damage(
        &mut state,
        AnatomicalHit::default_for(BodyZone::Thorax),
        20.0,
        DamageCause::Ballistic,
        7.62,
        0.0,
        0.0,
        0.5,
    );
    assert!(
        matches!(state.life_state, LifeState::Downed { bleedout_s } if (bleedout_s - 60.0).abs() < 1e-3)
    );

    // Ensure a HeavyBleed is active on Thorax.
    state.zone_mut(BodyZone::Thorax).wounds = [None; 4];
    let wid = state.alloc_wound_id();
    state.zone_mut(BodyZone::Thorax).add_wound(WoundInstance {
        wound_id: wid,
        kind: WoundKind::HeavyBleed,
        severity_01: 0.8,
        surface_side: 0,
        surface_u: 0.5,
        surface_v: 0.5,
    });

    // Ticking 2.0s with HeavyBleed drains bleedout_s at 2.0x -> -4.0s (56.0s remaining).
    step_physiology(&mut state, 2.0, ActivityLevel::Idle);
    assert!(
        matches!(state.life_state, LifeState::Downed { bleedout_s } if (bleedout_s - 56.0).abs() < 0.05),
        "expected 56.0s remaining, got {:?}",
        state.life_state
    );

    // IFAK revive must fail while bleeding is still active!
    assert!(!revive_downed_with_ifak(&mut state, BodyZone::Thorax));

    // Morphine 0.50 ml extends bleedout_s by +15.0s -> 71.0s.
    apply_syringe_dose(&mut state, SyringeDrug::Morphine, 50);
    assert!(
        matches!(state.life_state, LifeState::Downed { bleedout_s } if (bleedout_s - 71.0).abs() < 0.05),
        "expected 71.0s after morphine, got {:?}",
        state.life_state
    );

    // Stop active bleeding -> bleedout ticks at 0.35x over 2.0s (-0.70s -> 70.3s).
    state.zone_mut(BodyZone::Thorax).remove_wound_by_id(wid);
    step_physiology(&mut state, 2.0, ActivityLevel::Idle);
    assert!(
        matches!(state.life_state, LifeState::Downed { bleedout_s } if (bleedout_s - 70.3).abs() < 0.05),
        "expected 70.3s after bleeding stopped, got {:?}",
        state.life_state
    );

    // IFAK revive now succeeds and restores Thorax to 25% of max_hp (21.25 HP).
    assert!(revive_downed_with_ifak(&mut state, BodyZone::Thorax));
    assert_eq!(state.life_state, LifeState::Alive);
    assert!((state.zone(BodyZone::Thorax).hp - 21.25).abs() < 0.05);

    // Emergency adrenaline revive works even while bleeding and restores to 20% of max_hp (17.0 HP).
    let mut state_adren = PlayerMedicalState::default();
    state_adren.zone_mut(BodyZone::Thorax).hp = 0.0;
    state_adren.life_state = LifeState::Downed { bleedout_s: 12.0 };
    let bid = state_adren.alloc_wound_id();
    state_adren
        .zone_mut(BodyZone::LeftArm)
        .add_wound(WoundInstance {
            wound_id: bid,
            kind: WoundKind::HeavyBleed,
            severity_01: 0.7,
            surface_side: 0,
            surface_u: 0.5,
            surface_v: 0.5,
        });
    assert!(revive_downed_with_adrenaline(&mut state_adren, 50));
    assert_eq!(state_adren.life_state, LifeState::Alive);
    assert!((state_adren.zone(BodyZone::Thorax).hp - 17.0).abs() < 0.05);
    assert!(
        state_adren.any_heavy_bleeding(),
        "adrenaline revive must NOT magically stop bleeds"
    );
}

#[test]
fn downed_torso_heavy_bleed_allows_ifak_tamponade_then_revive_and_bare_shrapnel_wounds() {
    use sector0_medical::{CabContext, MedItemKind, SessionMode, TargetRef, TreatmentLedger};

    // 1) Bare-skin light drone shrapnel (7.0 HP on LeftArm) reliably leaves LightBleed + LodgedShrapnel.
    let mut shrap = PlayerMedicalState::default();
    apply_anatomical_damage(
        &mut shrap,
        AnatomicalHit::default_for(BodyZone::LeftArm),
        7.0,
        DamageCause::Shrapnel,
        0.0,
        0.0,
        100.0,
        0.2,
    );
    assert!(shrap.zone(BodyZone::LeftArm).bleeding);
    assert!(
        shrap
            .zone(BodyZone::LeftArm)
            .has_wound(WoundKind::LodgedShrapnel)
    );

    // 2) Downed target with HeavyBleed on Thorax: IFAK starts IfakTorsoTamponade (not rejected!),
    // then after bleed stops, IFAK starts IfakReviveDowned.
    let medic = PlayerMedicalState::default();
    let mut downed = PlayerMedicalState::default();
    downed.zone_mut(BodyZone::Thorax).hp = 0.0;
    downed.life_state = LifeState::Downed { bleedout_s: 60.0 };
    let wid = downed.alloc_wound_id();
    downed.zone_mut(BodyZone::Thorax).add_wound(WoundInstance {
        wound_id: wid,
        kind: WoundKind::HeavyBleed,
        severity_01: 0.75,
        surface_side: 0,
        surface_u: 0.5,
        surface_v: 0.5,
    });
    let mut ledger = TreatmentLedger::default();
    let s1 = ledger
        .start_session(
            1,
            &medic,
            TargetRef::AllyPlayer(2),
            &downed,
            BodyZone::Thorax,
            wid,
            MedItemKind::IfakMedkit,
            0,
            CabContext::OnFoot,
            0.0,
        )
        .expect("IFAK tamponade must be allowed on downed bleeding torso");
    assert_eq!(s1.mode, SessionMode::IfakTorsoTamponade);
    assert!(ledger.cancel_session(s1.session_id, 1));

    // Once bleeding stops, IFAK starts IfakReviveDowned.
    downed.zone_mut(BodyZone::Thorax).remove_wound_by_id(wid);
    let s2 = ledger
        .start_session(
            1,
            &medic,
            TargetRef::AllyPlayer(2),
            &downed,
            BodyZone::Thorax,
            0,
            MedItemKind::IfakMedkit,
            0,
            CabContext::OnFoot,
            1.0,
        )
        .expect("IFAK revive must start once all bleeds are stopped");
    assert_eq!(s2.mode, SessionMode::IfakReviveDowned);
}

#[test]
fn repeat_knockout_in_same_vital_zone_kills_immediately_after_revive() {
    let mut state = PlayerMedicalState::default();

    // 1) First headshot knockout (35 dmg zeroes Head without 2x overkill) -> Downed.
    let ko1 = apply_anatomical_damage(
        &mut state,
        AnatomicalHit::default_for(BodyZone::Head),
        36.0,
        DamageCause::Ballistic,
        5.45,
        0.0,
        100.0,
        0.5,
    );
    assert!(matches!(ko1.life_state, LifeState::Downed { .. }));

    // Clear bleeds & revive with IFAK -> Alive, Head restored to 25% HP, Head KO bit remembered.
    state.zone_mut(BodyZone::Head).wounds = [None; 4];
    state.zone_mut(BodyZone::Head).sync_legacy_flags();
    assert!(revive_downed_with_ifak(&mut state, BodyZone::Head));
    assert_eq!(state.life_state, LifeState::Alive);
    assert!(state.zone(BodyZone::Head).hp > 0.0);

    // 2) Second headshot knockout -> MUST die immediately instead of entering Downed again!
    let ko2 = apply_anatomical_damage(
        &mut state,
        AnatomicalHit::default_for(BodyZone::Head),
        20.0,
        DamageCause::Ballistic,
        5.45,
        0.0,
        100.0,
        0.5,
    );
    assert_eq!(ko2.life_state, LifeState::Dead);
    assert!(ko2.ragdoll.is_some());
    assert!(ko2.spawn_blood_pool);

    // 3) Separate target: Head KO -> revive -> Thorax KO (different zone!) still downs once,
    // then revive -> second Thorax KO kills immediately!
    let mut other = PlayerMedicalState::default();
    let head_ko = apply_anatomical_damage(
        &mut other,
        AnatomicalHit::default_for(BodyZone::Head),
        36.0,
        DamageCause::Ballistic,
        5.45,
        0.0,
        100.0,
        0.5,
    );
    assert!(matches!(head_ko.life_state, LifeState::Downed { .. }));
    assert!(revive_downed_with_adrenaline(&mut other, 50));
    assert_eq!(other.life_state, LifeState::Alive);

    let thorax_ko1 = apply_anatomical_damage(
        &mut other,
        AnatomicalHit::default_for(BodyZone::Thorax),
        90.0,
        DamageCause::Ballistic,
        5.45,
        0.0,
        100.0,
        0.5,
    );
    assert!(
        matches!(thorax_ko1.life_state, LifeState::Downed { .. }),
        "first Thorax KO after prior Head KO is a different zone and should still down once"
    );
    assert!(revive_downed_with_adrenaline(&mut other, 50));
    let thorax_ko2 = apply_anatomical_damage(
        &mut other,
        AnatomicalHit::default_for(BodyZone::Thorax),
        30.0,
        DamageCause::Ballistic,
        5.45,
        0.0,
        100.0,
        0.5,
    );
    assert_eq!(
        thorax_ko2.life_state,
        LifeState::Dead,
        "second Thorax KO must kill immediately"
    );
}

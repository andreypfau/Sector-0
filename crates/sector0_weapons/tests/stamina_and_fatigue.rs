use sector0_weapons::{
    PlayerStaminaState, PlayerStance, StaminaStepInput, compute_encumbrance_profile,
};

#[test]
fn jump_series_degrades_across_all_four_tarkov_tiers_and_recovers() {
    let mut st = PlayerStaminaState::new();

    // 1st jump: fresh (1.00x height, 1.00x horiz, 0.12s @ 0.88x slow, 0.20s cooldown)
    let j1 = st.try_consume_jump();
    assert!(j1.allowed);
    assert!((j1.height_mult - 1.00).abs() < 1e-4);
    assert!((j1.horiz_mult - 1.00).abs() < 1e-4);
    assert!((j1.landing_slow_s - 0.12).abs() < 1e-4);
    assert!((j1.landing_slow_mult - 0.88).abs() < 1e-4);
    assert!((j1.cooldown_s - 0.20).abs() < 1e-4);
    assert_eq!(j1.effort_tier, 0);

    // Jumping during cooldown is blocked
    assert!(!st.peek_jump_profile().allowed);

    // Wait out 0.21s airborne so cooldown clears while fatigue stack stays >= 0.6
    st.step(StaminaStepInput {
        dt_s: 0.21,
        on_ground: false,
        ..Default::default()
    });
    let j2 = st.try_consume_jump();
    assert!(j2.allowed);
    assert!((j2.height_mult - 0.86).abs() < 1e-4);
    assert!((j2.horiz_mult - 0.82).abs() < 1e-4);
    assert!((j2.landing_slow_s - 0.24).abs() < 1e-4);
    assert!((j2.landing_slow_mult - 0.72).abs() < 1e-4);
    assert!((j2.cooldown_s - 0.38).abs() < 1e-4);
    assert_eq!(j2.effort_tier, 1);

    // Wait out 0.40s airborne -> 3rd jump in series: 0.72x height, 0.65x horiz, 0.42s @ 0.55x slow
    st.step(StaminaStepInput {
        dt_s: 0.20,
        on_ground: false,
        ..Default::default()
    });
    st.step(StaminaStepInput {
        dt_s: 0.20,
        on_ground: false,
        ..Default::default()
    });
    let j3 = st.try_consume_jump();
    assert!(j3.allowed);
    assert!((j3.height_mult - 0.72).abs() < 1e-4);
    assert!((j3.horiz_mult - 0.65).abs() < 1e-4);
    assert!((j3.landing_slow_s - 0.42).abs() < 1e-4);
    assert!((j3.landing_slow_mult - 0.55).abs() < 1e-4);
    assert!((j3.cooldown_s - 0.65).abs() < 1e-4);
    assert_eq!(j3.effort_tier, 2);

    // With 2x endurance (12 base leg cost), drain remaining leg stamina with 3 more rapid jumps to verify exhaustion!
    for _ in 0..3 {
        for _ in 0..4 {
            st.step(StaminaStepInput {
                dt_s: 0.20,
                on_ground: false,
                ..Default::default()
            });
        }
        let _ = st.try_consume_jump();
    }
    assert!(st.leg_stamina < 12.0);
    assert!(st.leg_exhausted);
    assert!(!st.can_sprint());
    for _ in 0..4 {
        st.step(StaminaStepInput {
            dt_s: 0.20,
            on_ground: false,
            ..Default::default()
        });
    }
    assert!(!st.try_consume_jump().allowed);

    // Standing recovery clears exhaustion once leg_stamina >= 28.0
    for _ in 0..30 {
        st.step(StaminaStepInput {
            dt_s: 0.10,
            on_ground: true,
            ..Default::default()
        });
    }
    assert!(!st.leg_exhausted);
    assert!(st.can_sprint());
    assert!(st.peek_jump_profile().allowed);
}

#[test]
fn arm_stamina_drains_by_stance_and_rests_when_mounted_and_blocks_ads_when_exhausted() {
    let mut stand = PlayerStaminaState::new();
    let mut prone = PlayerStaminaState::new();
    let mut mounted = PlayerStaminaState::new();
    let mut fractured = PlayerStaminaState::new();

    for _ in 0..20 {
        stand.step(StaminaStepInput {
            dt_s: 0.10,
            ads_held: true,
            weapon_ergo: 50.0,
            ..Default::default()
        });
        prone.step(StaminaStepInput {
            dt_s: 0.10,
            stance: PlayerStance::Prone,
            ads_held: true,
            weapon_ergo: 50.0,
            ..Default::default()
        });
        mounted.step(StaminaStepInput {
            dt_s: 0.10,
            ads_held: true,
            mounted: true,
            weapon_ergo: 50.0,
            ..Default::default()
        });
        fractured.step(StaminaStepInput {
            dt_s: 0.10,
            ads_held: true,
            weapon_ergo: 50.0,
            arm_injury_drain_mult: 1.8,
            ..Default::default()
        });
    }

    assert!(mounted.arm_stamina > 99.5, "mounted ADS must rest arms");
    assert!(
        prone.arm_stamina > stand.arm_stamina,
        "prone drains 0.20x vs standing"
    );
    assert!(
        fractured.arm_stamina < stand.arm_stamina,
        "injured arm drains faster"
    );

    // Exhaust arms via hold-breath (2x endurance hits exhaustion at ~8.2 s before arm recovery begins)
    let mut ex = PlayerStaminaState::new();
    for _ in 0..85 {
        ex.step(StaminaStepInput {
            dt_s: 0.10,
            ads_held: true,
            hold_breath: true,
            ..Default::default()
        });
    }
    assert!(ex.arm_exhausted);
    assert!(!ex.can_ads());
    assert!(!ex.can_hold_breath());
    assert!(!ex.try_consume_melee_bash());
}

#[test]
fn creative_and_spectator_exemption_resets_and_never_drains_stamina() {
    let mut st = PlayerStaminaState::new();
    st.leg_stamina = 5.0;
    st.arm_stamina = 4.0;
    st.leg_exhausted = true;
    st.arm_exhausted = true;
    st.jump_fatigue_stack = 2.5;

    st.step(StaminaStepInput {
        dt_s: 0.05,
        sprinting: true,
        tac_sprinting: true,
        ads_held: true,
        hold_breath: true,
        total_gear_kg: 50.0,
        creative_exempt: true,
        ..Default::default()
    });
    assert!((st.leg_stamina - 100.0).abs() < 1e-4);
    assert!((st.arm_stamina - 100.0).abs() < 1e-4);
    assert!(!st.leg_exhausted && !st.arm_exhausted);
    assert!(st.can_tac_sprint(false));
    assert!(st.try_consume_roll());
    assert!(st.try_consume_melee_bash());
    let j = st.try_consume_jump();
    assert!(j.allowed && (j.height_mult - 1.0).abs() < 1e-4);
}

#[test]
fn encumbrance_bands_match_spec_7_3_and_disable_tac_sprint_above_42kg() {
    let light = compute_encumbrance_profile(10.0);
    assert!((light.stamina_drain_mult - 1.0).abs() < 1e-4);
    assert!((light.jump_height_mult - 1.0).abs() < 1e-4);
    assert!(light.tac_sprint_allowed);

    let combat = compute_encumbrance_profile(26.0);
    assert!((combat.stamina_drain_mult - 1.24).abs() < 1e-3);
    assert!((combat.jump_height_mult - 0.92).abs() < 1e-3);
    assert!((combat.move_speed_mult - 0.94).abs() < 1e-3);

    let heavy = compute_encumbrance_profile(42.0);
    assert!((heavy.stamina_drain_mult - 1.58).abs() < 1e-3);
    assert!((heavy.jump_height_mult - 0.80).abs() < 1e-3);
    assert!((heavy.move_speed_mult - 0.84).abs() < 1e-3);

    let overloaded = compute_encumbrance_profile(46.0);
    assert!((overloaded.stamina_drain_mult - 1.85).abs() < 1e-3);
    assert!((overloaded.jump_height_mult - 0.70).abs() < 1e-3);
    assert!((overloaded.move_speed_mult - 0.76).abs() < 1e-3);
    assert!(!overloaded.tac_sprint_allowed);

    // NaN safety
    let nan = compute_encumbrance_profile(f32::NAN);
    assert!((nan.stamina_drain_mult - 1.0).abs() < 1e-4);
}

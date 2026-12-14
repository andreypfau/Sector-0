use sector0_medical::treatment::{
    CabContext, MedItemKind, SessionCommitOutcome, SessionRejectReason, StepCommitKind, TargetRef,
    TreatmentLedger, can_treat_target,
};
use sector0_medical::{
    BodyZone, DRESS_STAPLES, DRESS_TAMPONADE, DRESS_TOURNIQUET, LifeState, PlayerMedicalState,
    WoundInstance, WoundKind,
};

fn add_wound(state: &mut PlayerMedicalState, zone: BodyZone, kind: WoundKind, sev: f32) -> u8 {
    let id = state.alloc_wound_id();
    state.zone_mut(zone).add_wound(WoundInstance {
        wound_id: id,
        kind,
        severity_01: sev,
        surface_side: 0,
        surface_u: 0.5,
        surface_v: 0.5,
    });
    id
}

#[test]
fn heavy_bleed_limb_requires_tourniquet_while_head_torso_uses_tamponade() {
    let mut ledger = TreatmentLedger::new();
    let medic = PlayerMedicalState::default();
    let mut target = PlayerMedicalState::default();
    let head_wid = add_wound(&mut target, BodyZone::Head, WoundKind::HeavyBleed, 0.8);
    let thorax_wid = add_wound(&mut target, BodyZone::Thorax, WoundKind::HeavyBleed, 0.9);
    let leg_wid = add_wound(&mut target, BodyZone::LeftLeg, WoundKind::HeavyBleed, 0.7);

    // Tourniquet is forbidden on Head & Thorax!
    assert_eq!(
        ledger.start_session(
            1,
            &medic,
            TargetRef::SelfPlayer(1),
            &target,
            BodyZone::Head,
            head_wid,
            MedItemKind::TourniquetCat,
            0,
            CabContext::OnFoot,
            0.0,
        ),
        Err(SessionRejectReason::InvalidItemOrTarget)
    );
    assert_eq!(
        ledger.start_session(
            1,
            &medic,
            TargetRef::SelfPlayer(1),
            &target,
            BodyZone::Thorax,
            thorax_wid,
            MedItemKind::TourniquetCat,
            0,
            CabContext::OnFoot,
            0.0,
        ),
        Err(SessionRejectReason::InvalidItemOrTarget)
    );

    // Bandage tamponade stops HeavyBleed on Thorax in 6..=8 steps and applies DRESS_TAMPONADE.
    let session = ledger
        .start_session(
            1,
            &medic,
            TargetRef::SelfPlayer(1),
            &target,
            BodyZone::Thorax,
            thorax_wid,
            MedItemKind::AsepticBandage,
            1,
            CabContext::OnFoot,
            1.0,
        )
        .expect("thorax tamponade must start");
    assert!((6..=8).contains(&session.required_steps));

    let mut now = 1.0_f32;
    let mut completed = false;
    for step in 1..=session.required_steps {
        now += 0.45;
        let outcome = ledger
            .commit_step(
                session.session_id,
                1,
                &mut target,
                StepCommitKind::TamponadeStep,
                step,
                0,
                now,
            )
            .expect("valid tamponade step");
        if matches!(outcome, SessionCommitOutcome::Completed { .. }) {
            completed = true;
        }
    }
    assert!(completed);
    assert!(
        !target
            .zone(BodyZone::Thorax)
            .has_wound(WoundKind::HeavyBleed)
    );
    assert_ne!(
        target.zone(BodyZone::Thorax).dressings_mask & DRESS_TAMPONADE,
        0
    );

    // Limb HeavyBleed succeeds with TourniquetCat (ratchet turns + lock).
    let t_sess = ledger
        .start_session(
            1,
            &medic,
            TargetRef::SelfPlayer(1),
            &target,
            BodyZone::LeftLeg,
            leg_wid,
            MedItemKind::TourniquetCat,
            2,
            CabContext::OnFoot,
            now + 0.5,
        )
        .expect("limb tourniquet must start");
    let mut t_now = now + 0.5;
    for step in 1..t_sess.required_steps {
        t_now += 0.45;
        let _ = ledger
            .commit_step(
                t_sess.session_id,
                1,
                &mut target,
                StepCommitKind::TourniquetTurn,
                step,
                0,
                t_now,
            )
            .expect("turn");
    }
    t_now += 0.45;
    let done = ledger
        .commit_step(
            t_sess.session_id,
            1,
            &mut target,
            StepCommitKind::TourniquetLock,
            t_sess.required_steps,
            0,
            t_now,
        )
        .expect("lock");
    assert!(matches!(
        done,
        SessionCommitOutcome::Completed { consume_charges: 1 }
    ));
    assert!(
        !target
            .zone(BodyZone::LeftLeg)
            .has_wound(WoundKind::HeavyBleed)
    );
    assert_ne!(
        target.zone(BodyZone::LeftLeg).dressings_mask & DRESS_TOURNIQUET,
        0
    );
}

#[test]
fn enclosed_cab_allows_upper_body_and_quick_meds_blocks_leg_splint_and_cms() {
    let mut ledger = TreatmentLedger::new();
    let medic = PlayerMedicalState::default();
    let mut target = PlayerMedicalState::default();
    let leg_frac = add_wound(&mut target, BodyZone::LeftLeg, WoundKind::Fracture, 0.6);
    let arm_bleed = add_wound(&mut target, BodyZone::RightArm, WoundKind::LightBleed, 0.5);
    target.zone_mut(BodyZone::RightArm).hp = 0.0;

    let cab = CabContext::EnclosedVehicle { speed_mps: 6.0 };

    // Blocked in cramped cab: leg splint and CMS.
    assert_eq!(
        ledger.start_session(
            1,
            &medic,
            TargetRef::SelfPlayer(1),
            &target,
            BodyZone::LeftLeg,
            leg_frac,
            MedItemKind::AluSplint,
            0,
            cab,
            1.0,
        ),
        Err(SessionRejectReason::CabCramped)
    );
    assert_eq!(
        ledger.start_session(
            1,
            &medic,
            TargetRef::SelfPlayer(1),
            &target,
            BodyZone::RightArm,
            0,
            MedItemKind::CmsKit,
            1,
            cab,
            1.0,
        ),
        Err(SessionRejectReason::CabCramped)
    );

    // Allowed in cramped cab: arm bandage, analgin blister, adrenaline syringe.
    let s1 = ledger
        .start_session(
            1,
            &medic,
            TargetRef::SelfPlayer(1),
            &target,
            BodyZone::RightArm,
            arm_bleed,
            MedItemKind::AsepticBandage,
            2,
            cab,
            1.0,
        )
        .expect("arm bandage allowed in enclosed cab");
    ledger.cancel_session(s1.session_id, 1);

    let s2 = ledger
        .start_session(
            1,
            &medic,
            TargetRef::SelfPlayer(1),
            &target,
            BodyZone::Head,
            0,
            MedItemKind::AnalginBlister,
            3,
            cab,
            2.0,
        )
        .expect("analgin allowed in enclosed cab");
    ledger.cancel_session(s2.session_id, 1);

    let s3 = ledger
        .start_session(
            1,
            &medic,
            TargetRef::SelfPlayer(1),
            &target,
            BodyZone::RightArm,
            0,
            MedItemKind::AdrenalineSyringe,
            4,
            cab,
            3.0,
        )
        .expect("syringe allowed in enclosed cab");
    ledger.cancel_session(s3.session_id, 1);
}

#[test]
fn cms_extracts_shrapnel_then_staples_and_reduces_max_hp_cap() {
    let mut ledger = TreatmentLedger::new();
    let medic = PlayerMedicalState::default();
    let mut target = PlayerMedicalState::default();
    target.zone_mut(BodyZone::RightArm).hp = 0.0;
    let shard_id = add_wound(
        &mut target,
        BodyZone::RightArm,
        WoundKind::LodgedShrapnel,
        0.7,
    );

    let sess = ledger
        .start_session(
            1,
            &medic,
            TargetRef::SelfPlayer(1),
            &target,
            BodyZone::RightArm,
            shard_id,
            MedItemKind::CmsKit,
            0,
            CabContext::OnFoot,
            0.0,
        )
        .expect("CMS must start on 0 HP arm");

    // Trying to staple BEFORE extracting shrapnel must fail!
    assert_eq!(
        ledger.commit_step(
            sess.session_id,
            1,
            &mut target,
            StepCommitKind::CmsStaple,
            1,
            0,
            1.0,
        ),
        Err(SessionRejectReason::InvalidItemOrTarget)
    );

    // Extract shrapnel first, then complete stapler clicks.
    let mut now = 1.5_f32;
    let extract_out = ledger
        .commit_step(
            sess.session_id,
            1,
            &mut target,
            StepCommitKind::CmsExtract,
            1,
            0,
            now,
        )
        .expect("shrapnel extraction");
    assert!(matches!(
        extract_out,
        SessionCommitOutcome::StepProgress {
            consume_charges: 1,
            ..
        }
    ));
    assert!(
        !target
            .zone(BodyZone::RightArm)
            .has_wound(WoundKind::LodgedShrapnel)
    );

    let mut finished = false;
    for step in 2..=sess.required_steps {
        now += 0.6;
        let out = ledger
            .commit_step(
                sess.session_id,
                1,
                &mut target,
                StepCommitKind::CmsStaple,
                step,
                0,
                now,
            )
            .expect("staple click");
        if matches!(out, SessionCommitOutcome::Completed { consume_charges: 0 }) {
            finished = true;
        }
    }
    assert!(finished);
    assert!((target.zone(BodyZone::RightArm).hp - 1.0).abs() < 1e-3);
    assert!((target.zone(BodyZone::RightArm).max_hp - 39.0).abs() < 0.05);
    assert_ne!(
        target.zone(BodyZone::RightArm).dressings_mask & DRESS_STAPLES,
        0
    );

    // Second CMS on same blacked arm degrades max_hp to 80% of 39.0 = 31.2.
    target.zone_mut(BodyZone::RightArm).hp = 0.0;
    let sess2 = ledger
        .start_session(
            1,
            &medic,
            TargetRef::SelfPlayer(1),
            &target,
            BodyZone::RightArm,
            0,
            MedItemKind::CmsKit,
            0,
            CabContext::OnFoot,
            now + 1.0,
        )
        .expect("2nd CMS");
    let mut now2 = now + 1.0;
    for step in 1..=sess2.required_steps {
        now2 += 0.6;
        let _ = ledger
            .commit_step(
                sess2.session_id,
                1,
                &mut target,
                StepCommitKind::CmsStaple,
                step,
                0,
                now2,
            )
            .expect("2nd staple");
    }
    assert!((target.zone(BodyZone::RightArm).max_hp - 31.2).abs() < 0.05);
}

#[test]
fn concurrent_medic_lock_rejects_second_and_releases_on_disconnect() {
    assert!(can_treat_target(None, None));
    let mut ledger = TreatmentLedger::new();
    let medic_a = PlayerMedicalState::default();
    let medic_b = PlayerMedicalState::default();
    let mut ally = PlayerMedicalState::default();
    let bleed_id = add_wound(&mut ally, BodyZone::Thorax, WoundKind::HeavyBleed, 0.8);

    let s_a = ledger
        .start_session(
            10,
            &medic_a,
            TargetRef::AllyPlayer(20),
            &ally,
            BodyZone::Thorax,
            bleed_id,
            MedItemKind::AsepticBandage,
            0,
            CabContext::OnFoot,
            0.0,
        )
        .expect("medic A locks ally Thorax");

    // Medic B attempting same target + zone gets TargetBusy!
    assert_eq!(
        ledger.start_session(
            11,
            &medic_b,
            TargetRef::AllyPlayer(20),
            &ally,
            BodyZone::Thorax,
            bleed_id,
            MedItemKind::AsepticBandage,
            0,
            CabContext::OnFoot,
            0.2,
        ),
        Err(SessionRejectReason::TargetBusy)
    );
    // Target player trying to self-treat the exact same zone locked by an ally also gets TargetBusy!
    assert_eq!(
        ledger.start_session(
            20,
            &ally,
            TargetRef::SelfPlayer(20),
            &ally,
            BodyZone::Thorax,
            bleed_id,
            MedItemKind::AsepticBandage,
            0,
            CabContext::OnFoot,
            0.25,
        ),
        Err(SessionRejectReason::TargetBusy)
    );

    // Medic A disconnects -> lock released immediately so Medic B can take over.
    let released = ledger.release_medic(10);
    assert_eq!(released, vec![s_a.session_id]);
    let s_b = ledger
        .start_session(
            11,
            &medic_b,
            TargetRef::AllyPlayer(20),
            &ally,
            BodyZone::Thorax,
            bleed_id,
            MedItemKind::AsepticBandage,
            0,
            CabContext::OnFoot,
            0.3,
        )
        .expect("medic B acquires after A disconnects");
    assert_ne!(s_b.session_id, s_a.session_id);
}

#[test]
fn anti_speedhack_and_forged_params_rejected() {
    let mut ledger = TreatmentLedger::new();
    let medic = PlayerMedicalState::default();
    let mut target = PlayerMedicalState::default();
    let bleed_id = add_wound(&mut target, BodyZone::LeftArm, WoundKind::LightBleed, 0.5);

    let s = ledger
        .start_session(
            1,
            &medic,
            TargetRef::SelfPlayer(1),
            &target,
            BodyZone::LeftArm,
            bleed_id,
            MedItemKind::AsepticBandage,
            0,
            CabContext::OnFoot,
            10.0,
        )
        .expect("bandage start");

    // Committing after 0.05s (< 0.35s minimum dwell) is rejected with StepTooFast.
    assert_eq!(
        ledger.commit_step(
            s.session_id,
            1,
            &mut target,
            StepCommitKind::BandageWrapStep,
            1,
            0,
            10.05,
        ),
        Err(SessionRejectReason::StepTooFast)
    );
    ledger.cancel_session(s.session_id, 1);

    // Forged blister pill counts (0 or 7) and invalid syringe dose (33) rejected.
    let sb = ledger
        .start_session(
            1,
            &medic,
            TargetRef::SelfPlayer(1),
            &target,
            BodyZone::Head,
            0,
            MedItemKind::AnalginBlister,
            1,
            CabContext::OnFoot,
            11.0,
        )
        .expect("blister start");
    assert_eq!(
        ledger.commit_step(
            sb.session_id,
            1,
            &mut target,
            StepCommitKind::BlisterTake,
            1,
            0,
            12.5
        ),
        Err(SessionRejectReason::InvalidItemOrTarget)
    );
    assert_eq!(
        ledger.commit_step(
            sb.session_id,
            1,
            &mut target,
            StepCommitKind::BlisterTake,
            1,
            7,
            12.5
        ),
        Err(SessionRejectReason::InvalidItemOrTarget)
    );
    ledger.cancel_session(sb.session_id, 1);

    let ss = ledger
        .start_session(
            1,
            &medic,
            TargetRef::SelfPlayer(1),
            &target,
            BodyZone::LeftArm,
            0,
            MedItemKind::AdrenalineSyringe,
            2,
            CabContext::OnFoot,
            13.0,
        )
        .expect("syringe start");
    assert_eq!(
        ledger.commit_step(
            ss.session_id,
            1,
            &mut target,
            StepCommitKind::SyringeInject,
            1,
            33,
            14.5
        ),
        Err(SessionRejectReason::InvalidItemOrTarget)
    );
}

#[test]
fn target_dying_mid_session_cancels_active_session() {
    let mut ledger = TreatmentLedger::new();
    let medic = PlayerMedicalState::default();
    let mut ally = PlayerMedicalState {
        life_state: LifeState::Downed { bleedout_s: 2.0 },
        ..PlayerMedicalState::default()
    };
    ally.zone_mut(BodyZone::Thorax).hp = 0.0;

    let s = ledger
        .start_session(
            5,
            &medic,
            TargetRef::AllyPlayer(6),
            &ally,
            BodyZone::Thorax,
            0,
            MedItemKind::IfakMedkit,
            0,
            CabContext::OnFoot,
            0.0,
        )
        .expect("downed IFAK revive starts");

    ally.life_state = LifeState::Dead;
    let cancelled = ledger.cancel_sessions_for_target(TargetRef::AllyPlayer(6));
    assert_eq!(cancelled, vec![(s.session_id, 5)]);
    assert_eq!(
        ledger.commit_step(
            s.session_id,
            5,
            &mut ally,
            StepCommitKind::IfakReviveTick,
            1,
            0,
            1.0
        ),
        Err(SessionRejectReason::InvalidItemOrTarget)
    );
}

#[test]
fn blister_fast_commit_within_100ms_succeeds_and_consumes_exact_pills() {
    let mut ledger = TreatmentLedger::new();
    let medic = PlayerMedicalState::default();
    let mut target = PlayerMedicalState::default();

    let s = ledger
        .start_session(
            1,
            &medic,
            TargetRef::SelfPlayer(1),
            &target,
            BodyZone::Head,
            0,
            MedItemKind::AnalginBlister,
            0,
            CabContext::OnFoot,
            10.0,
        )
        .expect("blister start");

    // Fast click+confirm (100 ms after opening screen) must NOT be rejected by dwell guard.
    let outcome = ledger
        .commit_step(
            s.session_id,
            1,
            &mut target,
            StepCommitKind::BlisterTake,
            1,
            0x80 | 0b0000_0101,
            10.10,
        )
        .expect("fast blister take must succeed");
    assert_eq!(
        outcome,
        SessionCommitOutcome::Completed { consume_charges: 2 }
    );
    assert!(target.meta.painkiller_s > 60.0);
    assert!((target.meta.painkiller_strength - 0.78).abs() < 1e-3);
}

use sector0_medical::treatment::HeldMedicalItem;

fn held(kind: MedItemKind) -> HeldMedicalItem {
    HeldMedicalItem {
        kind,
        slot: 1,
        stack: 123,
        count: 1,
        charges: 100,
        cells: None,
    }
}

#[test]
fn hold_is_timed_bound_to_one_stack_and_cannot_be_advanced_with_legacy_steps() {
    let medic = PlayerMedicalState::new();
    let mut target = medic.clone();
    add_wound(&mut target, BodyZone::LeftLeg, WoundKind::LightBleed, 0.6);
    let mut ledger = TreatmentLedger::new();
    let item = held(MedItemKind::AsepticBandage);
    let s = ledger
        .start_hold(
            1,
            &medic,
            TargetRef::AllyPlayer(2),
            &target,
            None,
            item,
            CabContext::OnFoot,
            26,
        )
        .unwrap();
    assert_eq!(s.zone, BodyZone::LeftLeg);
    let initial = target.clone();
    assert!(
        ledger
            .commit_step(
                s.session_id,
                1,
                &mut target,
                StepCommitKind::BandageWrapStep,
                1,
                0,
                45.
            )
            .is_err()
    );
    assert_eq!(ledger.session(s.session_id), Some(&s));
    assert!(
        ledger
            .start_hold(
                1,
                &medic,
                TargetRef::AllyPlayer(2),
                &target,
                None,
                item,
                CabContext::OnFoot,
                29
            )
            .is_err()
    );
    assert!(
        ledger
            .advance_hold(
                s.session_id,
                1,
                &medic,
                &mut target,
                item,
                CabContext::OnFoot,
                27,
                Some(1)
            )
            .unwrap()
            .is_none()
    );
    assert!(
        ledger
            .advance_hold(
                s.session_id,
                1,
                &medic,
                &mut target,
                HeldMedicalItem { stack: 124, ..item },
                CabContext::OnFoot,
                28,
                Some(2)
            )
            .is_err()
    );
    assert_eq!(initial, target);
    assert!(ledger.session(s.session_id).is_none());
}

#[test]
fn hold_all_items_cancel_or_complete_atomically_only_on_fresh_input() {
    use MedItemKind::*;
    for (kind, wound) in [
        (FieldPlaster, Some(WoundKind::LightBleed)),
        (AsepticBandage, Some(WoundKind::LightBleed)),
        (TourniquetCat, Some(WoundKind::HeavyBleed)),
        (AluSplint, Some(WoundKind::Fracture)),
        (IfakMedkit, None),
        (CmsKit, Some(WoundKind::LodgedShrapnel)),
        (AnalginBlister, None),
        (CharcoalBlister, None),
        (AdrenalineSyringe, None),
        (MorphineSyringe, None),
    ] {
        let medic = PlayerMedicalState::new();
        let mut initial = medic.clone();
        let zone = BodyZone::RightArm;
        initial.zone_mut(zone).hp = if kind == CmsKit { 0. } else { 23. };
        if let Some(w) = wound {
            add_wound(&mut initial, zone, w, 0.5);
        }
        let mut ledger = TreatmentLedger::new();
        let item = held(kind);
        assert!(
            ledger
                .start_hold(
                    1,
                    &medic,
                    TargetRef::SelfPlayer(1),
                    &initial,
                    None,
                    HeldMedicalItem { charges: 0, ..item },
                    CabContext::OnFoot,
                    0
                )
                .is_err()
        );
        for attempt in 0..4 {
            let mut target = initial.clone();
            let start = u32::MAX - 3;
            let session = ledger
                .start_hold(
                    1,
                    &medic,
                    TargetRef::SelfPlayer(1),
                    &target,
                    Some(zone),
                    item,
                    CabContext::OnFoot,
                    start,
                )
                .unwrap();
            let sid = session.session_id;
            let duration = session.duration_ticks();
            let until = match attempt {
                0 => 1,
                1 => duration / 2,
                _ => duration - 1,
            };
            for t in 1..=until {
                assert_eq!(
                    ledger.advance_hold(
                        sid,
                        1,
                        &medic,
                        &mut target,
                        item,
                        CabContext::OnFoot,
                        start.wrapping_add(t.into()),
                        Some(t)
                    ),
                    Ok(None)
                );
                assert_eq!(initial, target);
            }
            if attempt < 3 {
                assert!(ledger.cancel_session(sid, 1));
                assert_eq!(initial, target);
                continue;
            }
            let end = start.wrapping_add(duration.into());
            assert_eq!(
                ledger.advance_hold(
                    sid,
                    1,
                    &medic,
                    &mut target,
                    item,
                    CabContext::OnFoot,
                    end,
                    Some(until)
                ),
                Ok(None)
            );
            assert_eq!(initial, target);
            let cost = ledger
                .advance_hold(
                    sid,
                    1,
                    &medic,
                    &mut target,
                    item,
                    CabContext::OnFoot,
                    end,
                    Some(duration),
                )
                .unwrap()
                .unwrap();
            assert_eq!(
                cost,
                match kind {
                    IfakMedkit => 37,
                    AdrenalineSyringe | MorphineSyringe => 50,
                    _ => 1,
                }
            );
            assert_ne!(target, initial, "{kind:?}");
            let finished = target.clone();
            assert!(
                ledger
                    .advance_hold(
                        sid,
                        1,
                        &medic,
                        &mut target,
                        item,
                        CabContext::OnFoot,
                        end,
                        Some(duration + 1)
                    )
                    .is_err()
            );
            assert_eq!(target, finished);
        }
    }
}

#[test]
fn hold_selects_urgent_compatible_zone_with_stable_ties_and_respects_choice() {
    let medic = PlayerMedicalState::new();
    let mut state = medic.clone();
    let mut ledger = TreatmentLedger::new();
    let item = held(MedItemKind::AsepticBandage);
    let start = |l: &mut TreatmentLedger, zone| {
        l.start_hold(
            1,
            &medic,
            TargetRef::SelfPlayer(1),
            &state,
            zone,
            item,
            CabContext::OnFoot,
            1,
        )
    };
    assert!(start(&mut ledger, None).is_err());
    add_wound(&mut state, BodyZone::LeftLeg, WoundKind::LightBleed, 0.9);
    add_wound(&mut state, BodyZone::Stomach, WoundKind::HeavyBleed, 0.6);
    let wid = add_wound(&mut state, BodyZone::Thorax, WoundKind::HeavyBleed, 0.6);
    let s = ledger
        .start_hold(
            1,
            &medic,
            TargetRef::SelfPlayer(1),
            &state,
            Some(BodyZone::Head),
            item,
            CabContext::OnFoot,
            1,
        )
        .unwrap();
    assert_eq!((s.zone, s.wound_id), (BodyZone::Thorax, wid));
    assert!(
        ledger
            .advance_hold(
                s.session_id,
                1,
                &medic,
                &mut state,
                item,
                CabContext::OnFoot,
                20,
                Some(1)
            )
            .is_err(),
        "timeout"
    );
    let s = ledger
        .start_hold(
            1,
            &medic,
            TargetRef::SelfPlayer(1),
            &state,
            Some(BodyZone::LeftLeg),
            item,
            CabContext::OnFoot,
            22,
        )
        .unwrap();
    assert_eq!(s.zone, BodyZone::LeftLeg);
    state.zone_mut(s.zone).remove_wound_by_id(s.wound_id);
    assert!(
        ledger
            .advance_hold(
                s.session_id,
                1,
                &medic,
                &mut state,
                item,
                CabContext::OnFoot,
                23,
                Some(1)
            )
            .is_err()
    );
}

#[test]
fn hold_resolves_the_pinned_wound_within_a_zone_and_skips_unaffordable_ifak() {
    let medic = PlayerMedicalState::new();
    for (item, zone, wound) in [
        (
            MedItemKind::IfakMedkit,
            BodyZone::Thorax,
            WoundKind::HeavyBleed,
        ),
        (
            MedItemKind::CmsKit,
            BodyZone::LeftArm,
            WoundKind::LodgedShrapnel,
        ),
    ] {
        let mut ledger = TreatmentLedger::new();
        let mut target = medic.clone();
        let first = add_wound(&mut target, zone, wound, 0.2);
        let pinned = add_wound(&mut target, zone, wound, 0.9);
        let session = ledger
            .start_hold(
                1,
                &medic,
                TargetRef::SelfPlayer(1),
                &target,
                None,
                held(item),
                CabContext::OnFoot,
                0,
            )
            .unwrap();
        assert_eq!(session.wound_id, pinned);
        for tick in 1..=session.duration_ticks() {
            ledger
                .advance_hold(
                    session.session_id,
                    1,
                    &medic,
                    &mut target,
                    held(item),
                    CabContext::OnFoot,
                    tick.into(),
                    Some(tick),
                )
                .unwrap();
        }
        assert!(target.zone(zone).find_wound(pinned).is_none());
        assert!(target.zone(zone).find_wound(first).is_some());
    }
    let mut target = medic.clone();
    target.zone_mut(BodyZone::LeftLeg).hp -= 26.;
    target.zone_mut(BodyZone::RightLeg).hp -= 6.;
    let depleted = HeldMedicalItem {
        charges: 7,
        ..held(MedItemKind::IfakMedkit)
    };
    let session = TreatmentLedger::new()
        .start_hold(
            1,
            &medic,
            TargetRef::SelfPlayer(1),
            &target,
            None,
            depleted,
            CabContext::OnFoot,
            0,
        )
        .unwrap();
    assert_eq!(session.zone, BodyZone::RightLeg);
}

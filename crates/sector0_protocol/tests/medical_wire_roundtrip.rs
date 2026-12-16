use sector0_protocol::limits::{MAX_MED_ITEM_ID_LEN, MAX_WOUNDS_PER_ZONE};
use sector0_protocol::messages::*;
use sector0_protocol::{ProtocolError, decode_client, decode_server, encode_client, encode_server};

fn sample_zones() -> [DetailedZoneEntry; 7] {
    let mut zones = [
        BodyZone::Head,
        BodyZone::Thorax,
        BodyZone::Stomach,
        BodyZone::LeftArm,
        BodyZone::RightArm,
        BodyZone::LeftLeg,
        BodyZone::RightLeg,
    ]
    .map(|z| DetailedZoneEntry {
        zone: z,
        hp: 60.0,
        max_hp_cap: 60.0,
        base_max_hp: 60.0,
        dressings_mask: 0,
        wounds: Vec::new(),
    });
    zones[0].hp = 35.0;
    zones[0].max_hp_cap = 35.0;
    zones[0].base_max_hp = 35.0;
    zones[1].hp = 72.5;
    zones[1].max_hp_cap = 85.0;
    zones[1].base_max_hp = 85.0;
    zones[1].dressings_mask = 0x20;
    zones[4].hp = 34.0;
    zones[4].max_hp_cap = 39.0;
    zones[4].dressings_mask = 0x12;
    zones[4].wounds.push(WoundWireEntry {
        wound_id: 3,
        kind: 0,
        severity_01: 0.45,
        surface_side: 2,
        surface_u: 0.40,
        surface_v: 0.65,
    });
    zones
}

#[test]
fn roundtrips_all_medical_client_messages_0x28_to_0x2c() {
    let msgs = vec![
        ClientMessage::MedicalSessionRequest(MedicalSessionRequestMsg {
            action: 2,
            target_kind: 1,
            target_id: 42,
            zone: BodyZone::RightArm,
            wound_id: 3,
            item_slot: 4,
            item_id: "aseptic_bandage".to_owned(),
        }),
        ClientMessage::MedicalActionCommit(MedicalActionCommitMsg {
            session_id: 77,
            step_kind: 1,
            step_index: 2,
            param_u8: 50,
            zone: BodyZone::RightArm,
            wound_id: 3,
        }),
        ClientMessage::ProvisionConsumeAction(ProvisionConsumeActionMsg {
            action: 1,
            item_slot: 8,
            item_id: "canteen_water".to_owned(),
        }),
        ClientMessage::MedicalInspectQuery(MedicalInspectQueryMsg {
            target_kind: 2,
            target_id: 99,
        }),
        ClientMessage::MedicalRespawnRequest,
    ];

    for msg in msgs {
        let bytes = encode_client(&msg).expect("encode client");
        assert_eq!(decode_client(&bytes), Ok(msg));
    }
}

#[test]
fn roundtrips_all_medical_server_messages_0x28_to_0x2c_and_crushed_dismember() {
    assert_eq!(
        DismembermentKind::try_from(3),
        Ok(DismembermentKind::Crushed)
    );

    let detailed = ServerMessage::MedicalDetailedState(MedicalDetailedStateMsg {
        entity_id: 7,
        life_state: LifeStateKind::Alive,
        bleedout_s: 0.0,
        death_elapsed_s: 0.0,
        posture: 1,
        knockdown_impulse: [4.5, 2.0, -3.5],
        energy: 82.5,
        hydration: 74.0,
        pain_01: 0.42,
        effective_pain_01: 0.09,
        painkiller_s: 150.0,
        painkiller_strength: 0.78,
        toxicity_01: 0.34,
        nausea_01: 0.0,
        adrenaline_s: 22.0,
        vomit_event_seq: 1,
        cough_event_seq: 2,
        limp_mode: 1,
        movement_speed_mult: 0.55,
        weapon_mods: WeaponModsWire {
            aim_sway_mult: 2.25,
            recoil_mult: 1.45,
            ads_speed_mult: 0.70,
            reload_speed_mult: 0.72,
            med_procedure_speed_mult: 0.80,
            impaired_arm_flags: 0x02,
        },
        zones: sample_zones(),
    });

    let inspect = ServerMessage::MedicalInspectSnapshot(MedicalInspectSnapshotMsg {
        target_kind: 2,
        target_id: 19,
        life_state: LifeStateKind::Downed,
        bleedout_s: 24.5,
        pain_01: 0.85,
        toxicity_01: 0.20,
        zones: sample_zones(),
    });

    let ack = ServerMessage::MedicalSessionAck(MedicalSessionAckMsg {
        session_id: 77,
        status: 1,
        required_steps: 5,
        completed_steps: 2,
    });

    let peer = ServerMessage::PeerMedicalVisualSync(PeerMedicalVisualSyncMsg {
        entity_id: 11,
        anim_kind: 6,
        held_item_id: "tourniquet_cat".to_owned(),
        target_kind: 2,
        target_id: 19,
        zone_dressings: [0, 0x20, 0, 0x02, 0x10, 0x04, 0x08],
        posture: 0,
        knockdown_impulse: [0.0, 0.0, 0.0],
        event_seq: 5,
    });

    let pm = ServerMessage::CorpsePostMortemUpdate(CorpsePostMortemUpdateMsg {
        corpse_id: 301,
        owner_entity_id: 7,
        posture: NpcPosture::DeadCrushed,
        destroyed_zones_mask: 0x07,
        impulse: [1.0, 0.5, -2.0],
        event_seq: 2,
        mutilation_mask: 0,
        hit_zone: CORPSE_HIT_ZONE_UNKNOWN,
    });
    let pm_v4 = ServerMessage::CorpsePostMortemUpdate(CorpsePostMortemUpdateMsg {
        corpse_id: 302,
        owner_entity_id: 8,
        posture: NpcPosture::DeadTornOpen,
        destroyed_zones_mask: 0x01,
        impulse: [0.2, 1.5, -0.8],
        event_seq: 3,
        mutilation_mask: set_mutilation_quadrant(
            set_mutilation_stage(0, BodyZone::Head, MUTILATION_STAGE_PARTIAL),
            2,
        ),
        hit_zone: BodyZone::Head as u8,
    });
    assert_eq!(encode_server(&pm).unwrap()[2], 0x2C);
    assert_eq!(encode_server(&pm_v4).unwrap()[2], 0x48);

    for msg in [detailed, inspect, ack, peer, pm, pm_v4] {
        let bytes = encode_server(&msg).expect("encode server");
        assert_eq!(decode_server(&bytes), Ok(msg));
    }
    let mut bad_pm = encode_server(&ServerMessage::CorpsePostMortemUpdate(
        CorpsePostMortemUpdateMsg {
            corpse_id: 302,
            owner_entity_id: 8,
            posture: NpcPosture::DeadIntact,
            destroyed_zones_mask: 0,
            impulse: [0.0; 3],
            event_seq: 1,
            mutilation_mask: 1,
            hit_zone: 0,
        },
    ))
    .unwrap();
    *bad_pm.last_mut().unwrap() = 7; // invalid hit_zone
    assert!(decode_server(&bad_pm).is_err());

    let mut mask = set_mutilation_stage(0, BodyZone::Head, MUTILATION_STAGE_PARTIAL);
    assert_eq!(mutilation_stage(mask, BodyZone::Head), MUTILATION_STAGE_PARTIAL);
    assert_eq!(sync_destroyed_mask_from_mutilation(0, mask), 0);
    mask = raise_mutilation_stage(mask, BodyZone::Head, MUTILATION_STAGE_INTACT);
    assert_eq!(mutilation_stage(mask, BodyZone::Head), MUTILATION_STAGE_PARTIAL);
    mask = raise_mutilation_stage(mask, BodyZone::RightLeg, MUTILATION_STAGE_CRUSHED);
    mask = set_mutilation_quadrant(mask, 3);
    assert_eq!(mutilation_quadrant(mask), 3);
    assert_eq!(mutilation_stage(mask, BodyZone::RightLeg), MUTILATION_STAGE_CRUSHED);
    assert_eq!(sync_destroyed_mask_from_mutilation(0x80, mask), 0x80 | (1 << 6));
}

#[test]
fn rejects_malformed_tags_oversized_wounds_and_non_finite_floats() {
    assert_eq!(MAX_WOUNDS_PER_ZONE, 4);
    assert_eq!(MAX_MED_ITEM_ID_LEN, 32);

    // Oversized item_id > 32
    let bad_req = ClientMessage::MedicalSessionRequest(MedicalSessionRequestMsg {
        action: 2,
        target_kind: 0,
        target_id: 1,
        zone: BodyZone::Head,
        wound_id: 0,
        item_slot: 0,
        item_id: "x".repeat(MAX_MED_ITEM_ID_LEN + 1),
    });
    assert!(matches!(
        encode_client(&bad_req),
        Err(ProtocolError::LimitExceeded {
            field: "item_id",
            ..
        })
    ));

    // Invalid action tag (> 3)
    let bad_tag = ClientMessage::MedicalSessionRequest(MedicalSessionRequestMsg {
        action: 9,
        target_kind: 0,
        target_id: 1,
        zone: BodyZone::Head,
        wound_id: 0,
        item_slot: 0,
        item_id: "field_plaster".to_owned(),
    });
    assert!(matches!(
        encode_client(&bad_tag),
        Err(ProtocolError::InvalidTag {
            field: "action",
            value: 9
        })
    ));

    // Too many wounds (> 4) and NaN float rejected
    let mut bad_zones = sample_zones();
    for i in 0..5 {
        bad_zones[0].wounds.push(WoundWireEntry {
            wound_id: i + 1,
            kind: 0,
            severity_01: 0.5,
            surface_side: 0,
            surface_u: 0.5,
            surface_v: 0.5,
        });
    }
    let bad_snap = ServerMessage::MedicalInspectSnapshot(MedicalInspectSnapshotMsg {
        target_kind: 1,
        target_id: 2,
        life_state: LifeStateKind::Alive,
        bleedout_s: 0.0,
        pain_01: 0.1,
        toxicity_01: 0.0,
        zones: bad_zones,
    });
    assert!(matches!(
        encode_server(&bad_snap),
        Err(ProtocolError::LimitExceeded {
            field: "wounds",
            ..
        })
    ));

    let bad_nan = ServerMessage::MedicalInspectSnapshot(MedicalInspectSnapshotMsg {
        target_kind: 1,
        target_id: 2,
        life_state: LifeStateKind::Alive,
        bleedout_s: 0.0,
        pain_01: f32::NAN,
        toxicity_01: 0.0,
        zones: sample_zones(),
    });
    assert!(matches!(
        encode_server(&bad_nan),
        Err(ProtocolError::NonFiniteFloat { field: "pain_01" })
    ));

    // Golden byte header check for MedicalActionCommit (0x29) & MedicalRespawnRequest (0x2C)
    let respawn = encode_client(&ClientMessage::MedicalRespawnRequest).expect("respawn");
    assert_eq!(respawn, [0x00, 0x02, 0x2C]);

    let commit = encode_client(&ClientMessage::MedicalActionCommit(
        MedicalActionCommitMsg {
            session_id: 0x0000_0007,
            step_kind: 9,
            step_index: 1,
            param_u8: 50,
            zone: BodyZone::LeftArm,
            wound_id: 0,
        },
    ))
    .expect("commit");
    assert_eq!(
        commit,
        [
            0x00, 0x02, 0x29, 0x00, 0x00, 0x00, 0x07, 0x09, 0x01, 0x32, 0x03, 0x00
        ]
    );
}

#[test]
fn medical_hold_frames_have_stable_big_endian_layout_and_validate_input() {
    let m = ClientMessage::MedicalHold(MedicalHoldMsg {
        request_id: 0x01020304,
        action: 0,
        pulse: 0,
        target_kind: 1,
        target_id: 9,
        zone: None,
        item_slot: 3,
        item_id: "a".into(),
    });
    let mut b = encode_client(&m).unwrap();
    assert_eq!(
        b,
        [
            0, 2, 45, 1, 2, 3, 4, 0, 0, 0, 1, 0, 0, 0, 9, 255, 3, 0, 1, 97
        ]
    );
    assert_eq!(decode_client(&b), Ok(m));
    b[15] = 7;
    assert!(decode_client(&b).is_err());
    let m = ServerMessage::MedicalHoldSync(MedicalHoldSyncMsg {
        entity_id: 9,
        session_id: 10,
        request_id: 11,
        status: 0,
        target_kind: 0,
        target_id: 9,
        zone: BodyZone::RightArm,
        elapsed_ticks: 23,
        duration_ticks: 48,
        steps: 4,
        item_id: "a".into(),
    });
    let mut b = encode_server(&m).unwrap();
    assert_eq!(
        b,
        [
            0, 2, 45, 0, 0, 0, 9, 0, 0, 0, 10, 0, 0, 0, 11, 0, 0, 0, 0, 0, 9, 4, 0, 23, 0, 48, 4,
            0, 1, 97
        ]
    );
    assert_eq!(decode_server(&b), Ok(m));
    b[23] = 55;
    assert!(decode_server(&b).is_err());
}

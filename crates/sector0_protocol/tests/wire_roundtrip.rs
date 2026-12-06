use sector0_protocol::limits::{
    MAX_AMMO_SLOTS, MAX_CLIENTBOUND_FRAME, MAX_DECAL_BATCH, MAX_RAGDOLL_NPCS, MAX_SEAT_OCCUPANTS,
    MAX_SERVERBOUND_FRAME, MAX_SPALL_RAYS, MAX_STR_LEN, MAX_WEAPONS, MAX_WHEELS_PER_SIDE,
};
use sector0_protocol::messages::*;
use sector0_protocol::{
    CHANNEL, PROTOCOL_VERSION, ProtocolError, decode_client, decode_server, encode_client,
    encode_server,
};

fn sample_vehicle_input() -> VehicleInputMsg {
    VehicleInputMsg {
        vehicle_id: 7,
        seq: 42,
        throttle: 0.85,
        steer: -0.25,
        brake: false,
        aim_world: [120.5, 65.25, -310.0],
        fire_primary: true,
        fire_secondary: false,
        selected_ammo_slot: 1,
        headlights_on: true,
        stabilizer_on: true,
        optic_mode: OpticMode::Flir,
        optic_zoom_index: 2,
        repair_requested: false,
        ess_on: true,
        ir_spotlight_on: false,
        hunter_killer_active: true,
        commander_slew_requested: true,
        commander_aim_world: [240.0, 66.5, -180.25],
    }
}

fn sample_vehicle_state() -> VehicleStateMsg {
    VehicleStateMsg {
        vehicle_id: 7,
        tick: 1200,
        pos: [100.125, 64.0, -250.5],
        vel: [8.5, -0.1, -12.25],
        yaw_rad: 0.45,
        pitch_rad: -0.03,
        roll_rad: 0.02,
        turret_yaw_rad: 1.2,
        turret_pitch_rad: 0.08,
        rcws_yaw_rad: -0.6,
        rcws_pitch_rad: 0.15,
        gear: 4,
        engine_rpm: 2150.0,
        left_wheel_offsets: vec![-0.12, -0.08, 0.0, 0.04, 0.06, -0.02, -0.1],
        right_wheel_offsets: vec![-0.10, -0.05, 0.02, 0.03, 0.05, 0.0, -0.08],
        left_track_distance: 48.25,
        right_track_distance: 49.1,
        left_slip: 0.05,
        right_slip: 0.08,
        barrel_heat: vec![0.1, 0.45, 0.82],
        lrf_distance_m: Some(1420.5),
        reload_progress: 0.75,
        crew_swap_timer_s: Some(4.5),
        flags: FLAG_HEADLIGHTS
            | FLAG_STABILIZER
            | FLAG_BLOWOUT_VENTING
            | FLAG_ESS_ACTIVE
            | FLAG_HUNTER_KILLER,
        selected_ammo_slot: 1,
        bustle_ammo_count: 34,
        hull_ammo_count: 6,
        smoke_charges: 8,
        fpe_charges: 2,
        crew_alive_mask: 0b1111,
        module_health: vec![
            ModuleStatusEntry {
                id: "engine".into(),
                hp_ratio: 0.92,
                destroyed: false,
            },
            ModuleStatusEntry {
                id: "bustle_ammo".into(),
                hp_ratio: 0.0,
                destroyed: true,
            },
        ],
        loaded_ammo_slot: 0,
        per_slot_ammo: vec![24, 10, 8],
        mg_mag_ammo: vec![0, 185, 92],
        mg_reserve_ammo: vec![0, 1800, 300],
        mg_reload_progress: vec![0.0, 0.0, 0.45],
        era_depleted_mask: 0b0010_0101,
        repair_progress: 0.35,
        lrf_zero_m: Some(1420.5),
        destroyed_deco_mask: 0x0000_00A5_0010_0003,
    }
}

fn sample_xray_hit() -> XRayHitMsg {
    XRayHitMsg {
        target_vehicle_id: 9,
        target_spec_id: "m1a2_sepv3_abrams".into(),
        shell_id: "m829a4".into(),
        impact_kind: ImpactKind::Penetration,
        target_turret_yaw_rad: 0.35,
        target_turret_pitch_rad: -0.04,
        entry_point: [12.0, 28.0, -34.0],
        path_points: vec![[12.0, 28.0, -34.0], [4.0, 26.5, -18.0], [-1.0, 25.0, -2.0]],
        spall_rays: vec![
            SpallRay {
                origin: [4.0, 26.5, -18.0],
                end: [0.5, 24.0, -6.0],
            },
            SpallRay {
                origin: [4.0, 26.5, -18.0],
                end: [7.5, 29.0, -5.0],
            },
        ],
        module_deltas: vec![
            ModuleDamageDelta {
                id: "breech".into(),
                new_hp: 40.0,
                max_hp: 100.0,
                destroyed: false,
            },
            ModuleDamageDelta {
                id: "gunner".into(),
                new_hp: 0.0,
                max_hp: 100.0,
                destroyed: true,
            },
        ],
        effective_armor_mm: 520.0,
        penetration_mm: 680.0,
        target_knocked_out: false,
        aphe_burst_point: Some([1.5, 25.5, -8.0]),
        overpressure_kill: false,
    }
}

#[test]
fn protocol_constants_match_contract() {
    assert_eq!(CHANNEL, "sector0:v1");
    assert_eq!(PROTOCOL_VERSION, 1);
    assert_eq!(MAX_SERVERBOUND_FRAME, 32_767);
    assert_eq!(MAX_CLIENTBOUND_FRAME, 262_144);
    assert_eq!(MAX_AMMO_SLOTS, 8);
    assert_eq!(MAX_WEAPONS, 8);
    assert_eq!(FLAG_ESS_ACTIVE, 1 << 10);
    assert_eq!(FLAG_REPAIRING, 1 << 11);
    assert_eq!(FLAG_BARREL_RUPTURED, 1 << 12);
    assert_eq!(FLAG_OPTICS_DAMAGED, 1 << 13);
    assert_eq!(FLAG_IR_SPOTLIGHT, 1 << 14);
    assert_eq!(FLAG_HUNTER_KILLER, 1 << 15);
}

#[test]
fn roundtrips_every_client_message_variant() {
    let cases = vec![
        ClientMessage::VehicleInput(sample_vehicle_input()),
        ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::SwitchSeat,
            vehicle_id: 7,
            seat_id: "rcws_mg".into(),
        }),
        ClientMessage::LrfPing(LrfPingMsg {
            vehicle_id: 7,
            aim_world: [512.0, 72.5, -1024.25],
        }),
        ClientMessage::SmokeDeploy,
        ClientMessage::FireExtinguisher,
    ];

    for msg in cases {
        let bytes = encode_client(&msg).expect("encode_client should succeed");
        assert!(bytes.len() <= MAX_SERVERBOUND_FRAME);
        let decoded = decode_client(&bytes).expect("decode_client should succeed");
        assert_eq!(decoded, msg);
    }
}

#[test]
fn roundtrips_every_server_message_variant() {
    let mut state_none = sample_vehicle_state();
    state_none.lrf_distance_m = None;
    state_none.crew_swap_timer_s = None;
    state_none.lrf_zero_m = None;

    let mut xray_overpressure = sample_xray_hit();
    xray_overpressure.aphe_burst_point = None;
    xray_overpressure.overpressure_kill = true;

    let cases = vec![
        ServerMessage::VehicleSpawn(VehicleSpawnMsg {
            vehicle_id: 7,
            spec_id: "m1a2_sepv3_abrams".into(),
            pos: [10.0, 64.0, -20.0],
            yaw_rad: 0.1,
            pitch_rad: -0.02,
            roll_rad: 0.01,
            turret_yaw_rad: 0.5,
            turret_pitch_rad: 0.05,
            rcws_yaw_rad: -0.3,
            rcws_pitch_rad: 0.1,
        }),
        ServerMessage::VehicleDespawn(7),
        ServerMessage::VehicleState(sample_vehicle_state()),
        ServerMessage::VehicleState(state_none),
        ServerMessage::ProjectileSpawn(ProjectileSpawnMsg {
            projectile_id: 99,
            owner_vehicle_id: 7,
            shell_id: "m829a4".into(),
            origin: [10.5, 66.2, -23.0],
            velocity: [0.0, 12.0, -1650.0],
            caliber_mm: 120.0,
        }),
        ServerMessage::ProjectileImpact(ProjectileImpactMsg {
            projectile_id: 99,
            pos: [10.5, 65.0, -820.0],
            normal: [0.0, 0.2, 0.98],
            kind: ImpactKind::Ricochet,
            hit_vehicle_id: Some(9),
        }),
        ServerMessage::XRayHit(sample_xray_hit()),
        ServerMessage::XRayHit(xray_overpressure),
        ServerMessage::TurretDetach(TurretDetachMsg {
            vehicle_id: 9,
            pos: [10.0, 66.5, -820.0],
            linear_vel: [1.5, 11.0, -0.8],
            angular_vel: [2.4, 1.1, -3.2],
            yaw_rad: 0.35,
            pitch_rad: 0.12,
            roll_rad: -0.25,
        }),
        ServerMessage::SmokeCloud(SmokeCloudMsg {
            cloud_id: 3,
            vehicle_id: 7,
            center: [18.0, 66.0, -28.0],
            velocity: [2.5, 0.5, -4.0],
            radius_m: 6.5,
            duration_s: 15.0,
            blocks_thermal: true,
        }),
        ServerMessage::BlockDecalBatch(BlockDecalBatchMsg {
            decals: vec![
                BlockDecalEntry {
                    pos: [10, 63, -820],
                    face: 1,
                    kind: DecalKind::BlastScorch,
                },
                BlockDecalEntry {
                    pos: [11, 64, -821],
                    face: 4,
                    kind: DecalKind::ShrapnelChips,
                },
            ],
        }),
        ServerMessage::MedicalState(MedicalStateMsg {
            entity_id: 101,
            life_state: LifeStateKind::Downed,
            bleedout_s: 45.0,
            movement_speed_mult: 0.35,
            aim_sway_mult: 2.2,
            zones: [
                ZoneHealthEntry {
                    zone: BodyZone::Head,
                    hp: 35.0,
                    max_hp: 35.0,
                    fractured: false,
                    bleeding: false,
                },
                ZoneHealthEntry {
                    zone: BodyZone::Thorax,
                    hp: 40.0,
                    max_hp: 85.0,
                    fractured: false,
                    bleeding: true,
                },
                ZoneHealthEntry {
                    zone: BodyZone::Stomach,
                    hp: 70.0,
                    max_hp: 70.0,
                    fractured: false,
                    bleeding: false,
                },
                ZoneHealthEntry {
                    zone: BodyZone::LeftArm,
                    hp: 30.0,
                    max_hp: 60.0,
                    fractured: true,
                    bleeding: false,
                },
                ZoneHealthEntry {
                    zone: BodyZone::RightArm,
                    hp: 60.0,
                    max_hp: 60.0,
                    fractured: false,
                    bleeding: false,
                },
                ZoneHealthEntry {
                    zone: BodyZone::LeftLeg,
                    hp: 0.0,
                    max_hp: 65.0,
                    fractured: true,
                    bleeding: true,
                },
                ZoneHealthEntry {
                    zone: BodyZone::RightLeg,
                    hp: 65.0,
                    max_hp: 65.0,
                    fractured: false,
                    bleeding: false,
                },
            ],
        }),
        ServerMessage::CorpseRagdoll(CorpseRagdollMsg {
            entity_id: 101,
            pos: [10.0, 64.0, -818.0],
            impulse: [0.0, 6.0, 12.0],
            dismemberment: DismembermentKind::ZoneDestroyed,
            destroyed_zone: Some(BodyZone::Head),
            spawn_blood_pool: true,
        }),
        ServerMessage::SeatOccupancy(SeatOccupancyMsg {
            vehicle_id: 7,
            occupants: vec![
                SeatOccupantEntry {
                    seat_id: "driver_main".into(),
                    player_entity_id: 101,
                },
                SeatOccupantEntry {
                    seat_id: "rcws_mg".into(),
                    player_entity_id: 202,
                },
            ],
        }),
        ServerMessage::SeatOccupancy(SeatOccupancyMsg {
            vehicle_id: 9,
            occupants: Vec::new(),
        }),
        ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg {
            npcs: vec![
                RagdollNpcEntry {
                    npc_id: 1,
                    pos: [0.0, -60.0, -5.0],
                    vel: [0.0, 0.0, 0.0],
                    yaw_rad: 0.0,
                    posture: NpcPosture::Standing,
                    lean_dir_rad: 0.0,
                    anim_progress: 0.0,
                    destroyed_zones_mask: 0,
                    impulse: [0.0, 0.0, 0.0],
                    event_seq: 0,
                },
                RagdollNpcEntry {
                    npc_id: 2,
                    pos: [4.5, -60.0, -10.0],
                    vel: [1.5, 0.0, -2.5],
                    yaw_rad: 0.5,
                    posture: NpcPosture::Leaning,
                    lean_dir_rad: std::f32::consts::PI,
                    anim_progress: 0.625,
                    destroyed_zones_mask: 0,
                    impulse: [0.0, 0.0, -2.0],
                    event_seq: 1,
                },
                RagdollNpcEntry {
                    npc_id: 3,
                    pos: [-5.5, -60.0, -22.0],
                    vel: [0.0, 2.5, -9.5],
                    yaw_rad: 0.0,
                    posture: NpcPosture::DeadTornOpen,
                    lean_dir_rad: std::f32::consts::PI,
                    anim_progress: 1.0,
                    destroyed_zones_mask: (1 << 1) | (1 << 2) | (1 << 3),
                    impulse: [0.0, 2.5, -9.5],
                    event_seq: 4,
                },
            ],
        }),
        ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg { npcs: Vec::new() }),
        ServerMessage::RagdollNpcDespawn(42),
        ServerMessage::VehicleHitDecal(VehicleHitDecalMsg {
            vehicle_id: 9,
            parent_bone: "turret".into(),
            local_pos: [0.45, 1.85, -1.2],
            local_normal: [0.0, 0.25, -0.968],
            caliber_mm: 120.0,
            kind: ImpactKind::Penetration,
        }),
        ServerMessage::VehicleCue(VehicleCueMsg {
            vehicle_id: 7,
            kind: VehicleCueKind::EraDetonate,
            pos: [12.5, 65.0, -32.25],
            intensity: 1.0,
        }),
        ServerMessage::VehicleCue(VehicleCueMsg {
            vehicle_id: 7,
            kind: VehicleCueKind::CrewVoice(CrewVoiceKind::RangeMeasured),
            pos: [12.5, 65.0, -32.25],
            intensity: 0.85,
        }),
    ];

    for msg in cases {
        let bytes = encode_server(&msg).expect("encode_server should succeed");
        assert!(bytes.len() <= MAX_CLIENTBOUND_FRAME);
        let decoded = decode_server(&bytes).expect("decode_server should succeed");
        assert_eq!(decoded, msg);
    }
}

#[test]
fn golden_bytes_match_big_endian_header_for_java_parity() {
    // Client SmokeDeploy: version=1 (0x00 0x01), discriminant=0x04
    let smoke = encode_client(&ClientMessage::SmokeDeploy).unwrap();
    assert_eq!(smoke, [0x00, 0x01, 0x04]);

    // Client LrfPing: version=1 (0x00 0x01), discriminant=0x03, vehicle_id=0x01020304, aim=[1.0, -2.0, 0.5]
    let lrf = encode_client(&ClientMessage::LrfPing(LrfPingMsg {
        vehicle_id: 0x0102_0304,
        aim_world: [1.0, -2.0, 0.5],
    }))
    .unwrap();
    assert_eq!(
        lrf,
        [
            0x00, 0x01, // PROTOCOL_VERSION = 1 (BE)
            0x03, // LrfPing discriminant
            0x01, 0x02, 0x03, 0x04, // vehicle_id (BE)
            0x3F, 0x80, 0x00, 0x00, // 1.0f32 (BE)
            0xC0, 0x00, 0x00, 0x00, // -2.0f32 (BE)
            0x3F, 0x00, 0x00, 0x00, // 0.5f32 (BE)
        ]
    );

    // Server VehicleDespawn(0x11223344): version=1, discriminant=0x02, vehicle_id=0x11223344
    let despawn = encode_server(&ServerMessage::VehicleDespawn(0x1122_3344)).unwrap();
    assert_eq!(despawn, [0x00, 0x01, 0x02, 0x11, 0x22, 0x33, 0x44]);

    // Server SeatOccupancy(0x0C): version=1, disc=0x0C, vehicle_id=7, count=1, str="ab", entity_id=0x0000002A
    let occ = encode_server(&ServerMessage::SeatOccupancy(SeatOccupancyMsg {
        vehicle_id: 7,
        occupants: vec![SeatOccupantEntry {
            seat_id: "ab".into(),
            player_entity_id: 42,
        }],
    }))
    .unwrap();
    assert_eq!(
        occ,
        [
            0x00, 0x01, // PROTOCOL_VERSION = 1
            0x0C, // SeatOccupancy discriminant
            0x00, 0x00, 0x00, 0x07, // vehicle_id = 7
            0x00, 0x01, // count = 1
            0x00, 0x02, b'a', b'b', // seat_id = "ab"
            0x00, 0x00, 0x00, 0x2A, // player_entity_id = 42
        ]
    );

    // Server RagdollNpcDespawn(0x01020304): version=1, disc=0x0E, npc_id=0x01020304
    let npc_despawn = encode_server(&ServerMessage::RagdollNpcDespawn(0x0102_0304)).unwrap();
    assert_eq!(npc_despawn, [0x00, 0x01, 0x0E, 0x01, 0x02, 0x03, 0x04]);

    // Server RagdollNpcBatch(0x0D): version=1, disc=0x0D, u8 count=1, exact 68-byte BE entry
    let npc_batch = encode_server(&ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg {
        npcs: vec![RagdollNpcEntry {
            npc_id: 5,
            pos: [1.0, -60.0, -5.0],
            vel: [0.5, 0.0, -2.0],
            yaw_rad: 0.0,
            posture: NpcPosture::DeadTornOpen,
            lean_dir_rad: 1.0,
            anim_progress: 0.75,
            destroyed_zones_mask: 0x06,
            impulse: [0.0, 2.0, -8.0],
            event_seq: 0x0012,
        }],
    }))
    .unwrap();
    let mut expected_npc = vec![0x00, 0x01, 0x0D, 0x01];
    expected_npc.extend_from_slice(&5_u32.to_be_bytes());
    for v in [1.0_f64, -60.0, -5.0] {
        expected_npc.extend_from_slice(&v.to_be_bytes());
    }
    for v in [0.5_f32, 0.0, -2.0] {
        expected_npc.extend_from_slice(&v.to_be_bytes());
    }
    expected_npc.extend_from_slice(&0.0_f32.to_be_bytes());
    expected_npc.push(6); // DeadTornOpen
    expected_npc.extend_from_slice(&1.0_f32.to_be_bytes());
    expected_npc.extend_from_slice(&0.75_f32.to_be_bytes());
    expected_npc.push(0x06);
    for v in [0.0_f32, 2.0, -8.0] {
        expected_npc.extend_from_slice(&v.to_be_bytes());
    }
    expected_npc.extend_from_slice(&0x0012_u16.to_be_bytes());
    assert_eq!(npc_batch.len(), 72);
    assert_eq!(npc_batch, expected_npc);

    // Server VehicleHitDecal(0x0F): version=1, disc=0x0F, vid=9, bone="tu", pos=[1,2,-3], norm=[0,0,-1], cal=120.0, kind=Ricochet(1)
    let decal_bytes = encode_server(&ServerMessage::VehicleHitDecal(VehicleHitDecalMsg {
        vehicle_id: 9,
        parent_bone: "tu".into(),
        local_pos: [1.0, 2.0, -3.0],
        local_normal: [0.0, 0.0, -1.0],
        caliber_mm: 120.0,
        kind: ImpactKind::Ricochet,
    }))
    .unwrap();
    let mut expected_decal = vec![0x00, 0x01, 0x0F];
    expected_decal.extend_from_slice(&9_u32.to_be_bytes());
    expected_decal.extend_from_slice(&2_u16.to_be_bytes());
    expected_decal.extend_from_slice(b"tu");
    for v in [1.0_f32, 2.0, -3.0, 0.0, 0.0, -1.0, 120.0] {
        expected_decal.extend_from_slice(&v.to_be_bytes());
    }
    expected_decal.push(1); // Ricochet
    assert_eq!(decal_bytes, expected_decal);

    // Server VehicleCue(0x10) non-voice EraDetonate(1)
    let cue_era = encode_server(&ServerMessage::VehicleCue(VehicleCueMsg {
        vehicle_id: 7,
        kind: VehicleCueKind::EraDetonate,
        pos: [1.0, -2.0, 0.5],
        intensity: 0.75,
    }))
    .unwrap();
    let mut expected_era = vec![0x00, 0x01, 0x10];
    expected_era.extend_from_slice(&7_u32.to_be_bytes());
    expected_era.push(1); // EraDetonate
    for v in [1.0_f64, -2.0, 0.5] {
        expected_era.extend_from_slice(&v.to_be_bytes());
    }
    expected_era.extend_from_slice(&0.75_f32.to_be_bytes());
    assert_eq!(cue_era, expected_era);

    // Server VehicleCue(0x10) CrewVoice(5) + RangeMeasured(8)
    let cue_voice = encode_server(&ServerMessage::VehicleCue(VehicleCueMsg {
        vehicle_id: 7,
        kind: VehicleCueKind::CrewVoice(CrewVoiceKind::RangeMeasured),
        pos: [1.0, -2.0, 0.5],
        intensity: 1.0,
    }))
    .unwrap();
    let mut expected_voice = vec![0x00, 0x01, 0x10];
    expected_voice.extend_from_slice(&7_u32.to_be_bytes());
    expected_voice.push(5); // CrewVoice
    expected_voice.push(8); // RangeMeasured
    for v in [1.0_f64, -2.0, 0.5] {
        expected_voice.extend_from_slice(&v.to_be_bytes());
    }
    expected_voice.extend_from_slice(&1.0_f32.to_be_bytes());
    assert_eq!(cue_voice, expected_voice);
}

#[test]
fn validates_ragdoll_npc_batch_limits_tags_and_floats() {
    let valid_entry = RagdollNpcEntry {
        npc_id: 7,
        pos: [0.0, -60.0, -5.0],
        vel: [0.0, 0.0, 0.0],
        yaw_rad: 0.0,
        posture: NpcPosture::KnockedDown,
        lean_dir_rad: 0.5,
        anim_progress: 0.5,
        destroyed_zones_mask: 0x01,
        impulse: [1.0, 2.0, -3.0],
        event_seq: 3,
    };

    // Every NpcPosture discriminant 0..=6 roundtrips cleanly
    for (tag, posture) in [
        (0_u8, NpcPosture::Standing),
        (1, NpcPosture::Leaning),
        (2, NpcPosture::KnockedDown),
        (3, NpcPosture::GettingUp),
        (4, NpcPosture::DeadIntact),
        (5, NpcPosture::DeadCrushed),
        (6, NpcPosture::DeadTornOpen),
    ] {
        assert_eq!(NpcPosture::try_from(tag), Ok(posture));
        let mut e = valid_entry;
        e.posture = posture;
        let msg = ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg { npcs: vec![e] });
        let bytes = encode_server(&msg).unwrap();
        assert_eq!(decode_server(&bytes), Ok(msg));
    }

    // Count > MAX_RAGDOLL_NPCS rejected on encode and raw wire decode
    let over_batch = RagdollNpcBatchMsg {
        npcs: vec![valid_entry; MAX_RAGDOLL_NPCS + 1],
    };
    assert!(matches!(
        encode_server(&ServerMessage::RagdollNpcBatch(over_batch)),
        Err(ProtocolError::LimitExceeded { field: "npcs", .. })
    ));
    let raw_over_count = vec![0x00, 0x01, 0x0D, (MAX_RAGDOLL_NPCS as u8) + 1];
    assert!(matches!(
        decode_server(&raw_over_count),
        Err(ProtocolError::LimitExceeded { field: "npcs", .. })
    ));

    // Invalid posture tag rejected on decode (byte offset: 4 + 4 + 24 + 12 + 4 = 48)
    let mut bad_posture = encode_server(&ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg {
        npcs: vec![valid_entry],
    }))
    .unwrap();
    bad_posture[48] = 7;
    assert_eq!(
        decode_server(&bad_posture),
        Err(ProtocolError::InvalidTag {
            field: "npc_posture",
            value: 7,
        })
    );

    // Out-of-range anim_progress (< 0.0 or > 1.0) rejected on encode and decode
    for bad_prog in [-0.01_f32, 1.01_f32] {
        let mut e = valid_entry;
        e.anim_progress = bad_prog;
        assert_eq!(
            encode_server(&ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg {
                npcs: vec![e],
            })),
            Err(ProtocolError::OutOfRange {
                field: "anim_progress",
            })
        );
        let mut raw = encode_server(&ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg {
            npcs: vec![valid_entry],
        }))
        .unwrap();
        // anim_progress offset: 48 (posture) + 1 + 4 (lean_dir_rad) = 53..57
        raw[53..57].copy_from_slice(&bad_prog.to_be_bytes());
        assert_eq!(
            decode_server(&raw),
            Err(ProtocolError::OutOfRange {
                field: "anim_progress",
            })
        );
    }

    // Non-finite floats (NaN / Inf) rejected in pos, vel, anim_progress, impulse
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut e = valid_entry;
        e.anim_progress = bad;
        assert!(matches!(
            encode_server(&ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg {
                npcs: vec![e],
            })),
            Err(ProtocolError::NonFiniteFloat {
                field: "anim_progress"
            })
        ));

        let mut e_imp = valid_entry;
        e_imp.impulse = [0.0, bad, 0.0];
        assert!(matches!(
            encode_server(&ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg {
                npcs: vec![e_imp],
            })),
            Err(ProtocolError::NonFiniteFloat { field: "impulse" })
        ));
    }

    let mut raw_nan_pos = encode_server(&ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg {
        npcs: vec![valid_entry],
    }))
    .unwrap();
    // pos[0] offset: 4 (header+count) + 4 (npc_id) = 8..16
    raw_nan_pos[8..16].copy_from_slice(&f64::NAN.to_be_bytes());
    assert_eq!(
        decode_server(&raw_nan_pos),
        Err(ProtocolError::NonFiniteFloat { field: "pos" })
    );

    // Prefix truncations rejected
    let valid_bytes = encode_server(&ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg {
        npcs: vec![valid_entry],
    }))
    .unwrap();
    for len in 0..valid_bytes.len() {
        assert!(decode_server(&valid_bytes[..len]).is_err());
    }
}

#[test]
fn rejects_truncated_buffers_unknown_discriminants_and_wrong_version() {
    // Empty and partial headers
    assert_eq!(decode_client(&[]), Err(ProtocolError::UnexpectedEof));
    assert_eq!(decode_client(&[0x00]), Err(ProtocolError::UnexpectedEof));
    assert_eq!(
        decode_client(&[0x00, 0x01]),
        Err(ProtocolError::UnexpectedEof)
    );
    assert_eq!(decode_server(&[]), Err(ProtocolError::UnexpectedEof));

    // Wrong protocol version
    assert_eq!(
        decode_client(&[0x00, 0x02, 0x04]),
        Err(ProtocolError::UnsupportedVersion {
            expected: 1,
            got: 2
        })
    );
    assert_eq!(
        decode_server(&[0x00, 0x00, 0x02, 0, 0, 0, 1]),
        Err(ProtocolError::UnsupportedVersion {
            expected: 1,
            got: 0
        })
    );

    // Unknown discriminants
    assert_eq!(
        decode_client(&[0x00, 0x01, 0xFF]),
        Err(ProtocolError::UnknownDiscriminant(0xFF))
    );
    assert_eq!(
        decode_server(&[0x00, 0x01, 0x7F]),
        Err(ProtocolError::UnknownDiscriminant(0x7F))
    );

    // Every strict prefix truncation of a complex server and client frame must return Err
    let client_bytes = encode_client(&ClientMessage::VehicleInput(sample_vehicle_input())).unwrap();
    for len in 0..client_bytes.len() {
        assert!(
            decode_client(&client_bytes[..len]).is_err(),
            "truncated client frame len={len} should fail"
        );
    }

    let server_bytes = encode_server(&ServerMessage::XRayHit(sample_xray_hit())).unwrap();
    for len in 0..server_bytes.len() {
        assert!(
            decode_server(&server_bytes[..len]).is_err(),
            "truncated server frame len={len} should fail"
        );
    }

    // Trailing unread bytes rejected
    let mut with_trailing = encode_client(&ClientMessage::SmokeDeploy).unwrap();
    with_trailing.push(0xAA);
    assert_eq!(
        decode_client(&with_trailing),
        Err(ProtocolError::TrailingBytes(1))
    );
}

#[test]
fn rejects_oversized_collections_and_frames_without_panic() {
    // Oversized decal batch count encoded in raw wire bytes (u16 count = MAX_DECAL_BATCH + 1)
    let over_decals = (MAX_DECAL_BATCH as u16) + 1;
    let mut raw_decals = vec![0x00, 0x01, 0x09];
    raw_decals.extend_from_slice(&over_decals.to_be_bytes());
    assert!(matches!(
        decode_server(&raw_decals),
        Err(ProtocolError::LimitExceeded {
            field: "decals",
            ..
        })
    ));

    // Oversized spall rays count encoded in raw wire bytes inside XRayHit
    let mut base_xray = encode_server(&ServerMessage::XRayHit(XRayHitMsg {
        target_vehicle_id: 1,
        target_spec_id: "a".into(),
        shell_id: "b".into(),
        impact_kind: ImpactKind::Penetration,
        target_turret_yaw_rad: 0.0,
        target_turret_pitch_rad: 0.0,
        entry_point: [0.0; 3],
        path_points: vec![],
        spall_rays: vec![],
        module_deltas: vec![],
        effective_armor_mm: 10.0,
        penetration_mm: 20.0,
        target_knocked_out: false,
        aphe_burst_point: None,
        overpressure_kill: false,
    }))
    .unwrap();
    // Replace spall_rays count (bytes right before trailing 2 bytes of module_deltas count and 9 bytes tail):
    // Easier: verify encode_server rejects oversized Vecs cleanly as well.
    let over_spall = vec![
        SpallRay {
            origin: [0.0; 3],
            end: [1.0; 3]
        };
        MAX_SPALL_RAYS + 1
    ];
    let mut bad_xray = sample_xray_hit();
    bad_xray.spall_rays = over_spall;
    assert!(matches!(
        encode_server(&ServerMessage::XRayHit(bad_xray)),
        Err(ProtocolError::LimitExceeded {
            field: "spall_rays",
            ..
        })
    ));

    // Craft raw XRayHit wire bytes with spall_rays len = MAX_SPALL_RAYS + 1
    // Layout tail of base_xray: path_points_len(2=0), spall_rays_len(2=0), module_deltas_len(2=0), eff(4), pen(4), ko(1), aphe(1=None), overpressure(1) => offset len-15..len-13
    let spall_count_offset = base_xray.len() - 15;
    let over_spall_u16 = (MAX_SPALL_RAYS as u16) + 1;
    base_xray[spall_count_offset..spall_count_offset + 2]
        .copy_from_slice(&over_spall_u16.to_be_bytes());
    assert!(matches!(
        decode_server(&base_xray),
        Err(ProtocolError::LimitExceeded {
            field: "spall_rays",
            ..
        })
    ));

    // Oversized string and wheel list on encode
    let bad_seat = ClientMessage::SeatAction(SeatActionMsg {
        kind: SeatActionKind::Enter,
        vehicle_id: 1,
        seat_id: "x".repeat(MAX_STR_LEN + 1),
    });
    assert!(matches!(
        encode_client(&bad_seat),
        Err(ProtocolError::LimitExceeded { .. })
    ));

    let mut bad_state = sample_vehicle_state();
    bad_state.left_wheel_offsets = vec![0.0; MAX_WHEELS_PER_SIDE + 1];
    assert!(matches!(
        encode_server(&ServerMessage::VehicleState(bad_state)),
        Err(ProtocolError::LimitExceeded { .. })
    ));

    // Oversized SeatOccupancy list rejected on both encode and raw wire decode
    let over_occ = SeatOccupancyMsg {
        vehicle_id: 1,
        occupants: (0..=MAX_SEAT_OCCUPANTS)
            .map(|i| SeatOccupantEntry {
                seat_id: format!("s{i}"),
                player_entity_id: i as u32,
            })
            .collect(),
    };
    assert!(matches!(
        encode_server(&ServerMessage::SeatOccupancy(over_occ)),
        Err(ProtocolError::LimitExceeded {
            field: "occupants",
            ..
        })
    ));
    let mut raw_over_occ = vec![0x00, 0x01, 0x0C, 0, 0, 0, 1];
    raw_over_occ.extend_from_slice(&((MAX_SEAT_OCCUPANTS as u16) + 1).to_be_bytes());
    assert!(matches!(
        decode_server(&raw_over_occ),
        Err(ProtocolError::LimitExceeded {
            field: "occupants",
            ..
        })
    ));

    // Oversized total frame rejected immediately
    let too_big = vec![0u8; MAX_SERVERBOUND_FRAME + 1];
    assert_eq!(
        decode_client(&too_big),
        Err(ProtocolError::FrameTooLarge {
            len: MAX_SERVERBOUND_FRAME + 1,
            max: MAX_SERVERBOUND_FRAME,
        })
    );

    let too_big_srv = vec![0u8; MAX_CLIENTBOUND_FRAME + 1];
    assert_eq!(
        decode_server(&too_big_srv),
        Err(ProtocolError::FrameTooLarge {
            len: MAX_CLIENTBOUND_FRAME + 1,
            max: MAX_CLIENTBOUND_FRAME,
        })
    );
}

#[test]
fn rejects_invalid_tags_and_invalid_utf8() {
    // Invalid bool tag (0x02) on VehicleInput.brake (offset 19)
    let mut input_bytes =
        encode_client(&ClientMessage::VehicleInput(sample_vehicle_input())).unwrap();
    input_bytes[19] = 0x02;
    assert_eq!(
        decode_client(&input_bytes),
        Err(ProtocolError::InvalidTag {
            field: "brake",
            value: 0x02,
        })
    );

    // Invalid OpticMode enum tag (0x09) at fixed offset 37
    let mut optic_bytes =
        encode_client(&ClientMessage::VehicleInput(sample_vehicle_input())).unwrap();
    optic_bytes[37] = 0x09;
    assert_eq!(
        decode_client(&optic_bytes),
        Err(ProtocolError::InvalidTag {
            field: "optic_mode",
            value: 0x09,
        })
    );

    // Invalid UTF-8 in SeatAction.seat_id: version(2)+disc(1)+kind(1)+vehicle_id(4)+len(2)=10
    let mut seat_bytes = encode_client(&ClientMessage::SeatAction(SeatActionMsg {
        kind: SeatActionKind::Enter,
        vehicle_id: 1,
        seat_id: "ab".into(),
    }))
    .unwrap();
    seat_bytes[10] = 0xFF;
    seat_bytes[11] = 0xFE;
    assert_eq!(
        decode_client(&seat_bytes),
        Err(ProtocolError::InvalidUtf8 { field: "seat_id" })
    );

    // Invalid Option tag on CorpseRagdoll.destroyed_zone (second-to-last byte when None)
    let mut ragdoll_bytes = encode_server(&ServerMessage::CorpseRagdoll(CorpseRagdollMsg {
        entity_id: 1,
        pos: [0.0; 3],
        impulse: [0.0; 3],
        dismemberment: DismembermentKind::IntactRagdoll,
        destroyed_zone: None,
        spawn_blood_pool: false,
    }))
    .unwrap();
    let opt_idx = ragdoll_bytes.len() - 2;
    ragdoll_bytes[opt_idx] = 0x05;
    assert_eq!(
        decode_server(&ragdoll_bytes),
        Err(ProtocolError::InvalidTag {
            field: "destroyed_zone",
            value: 0x05,
        })
    );
}

#[test]
fn rejects_nan_and_infinity_in_aim_world_and_other_floats() {
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut msg = sample_vehicle_input();
        msg.aim_world = [0.0, bad, 0.0];
        assert!(matches!(
            encode_client(&ClientMessage::VehicleInput(msg)),
            Err(ProtocolError::NonFiniteFloat { .. })
        ));
    }

    // Raw wire bytes containing NaN / +Inf inside VehicleInput.aim_world must fail decode_client
    let mut valid_bytes =
        encode_client(&ClientMessage::VehicleInput(sample_vehicle_input())).unwrap();
    // VehicleInput layout: version(2) + disc(1) + vehicle_id(4) + seq(4) + throttle(4) + steer(4) + brake(1) = 20
    let aim_offset = 20;
    for bad_bits in [f32::NAN.to_be_bytes(), f32::INFINITY.to_be_bytes()] {
        valid_bytes[aim_offset..aim_offset + 4].copy_from_slice(&bad_bits);
        assert!(matches!(
            decode_client(&valid_bytes),
            Err(ProtocolError::NonFiniteFloat { .. })
        ));
    }

    // Raw f64::NAN in VehicleState.pos must fail decode_server
    let mut state_bytes =
        encode_server(&ServerMessage::VehicleState(sample_vehicle_state())).unwrap();
    // version(2) + disc(1) + vehicle_id(4) + tick(4) = 11
    state_bytes[11..19].copy_from_slice(&f64::NAN.to_be_bytes());
    assert!(matches!(
        decode_server(&state_bytes),
        Err(ProtocolError::NonFiniteFloat { .. })
    ));
}

#[test]
fn validates_m2a_extended_fields_cues_and_decals() {
    // Every VehicleCueKind & CrewVoiceKind tag roundtrips cleanly
    let voice_kinds = [
        CrewVoiceKind::Penetration,
        CrewVoiceKind::Ricochet,
        CrewVoiceKind::NonPen,
        CrewVoiceKind::TargetDestroyed,
        CrewVoiceKind::Loaded,
        CrewVoiceKind::TrackBroken,
        CrewVoiceKind::FireAlert,
        CrewVoiceKind::BarrelDamaged,
        CrewVoiceKind::RangeMeasured,
        CrewVoiceKind::RepairStarted,
        CrewVoiceKind::RepairDone,
    ];
    for kind in [
        VehicleCueKind::BarrelBlockThud,
        VehicleCueKind::EraDetonate,
        VehicleCueKind::TrackSnap,
        VehicleCueKind::ConcussionNonPen,
        VehicleCueKind::CookoffPop,
    ]
    .into_iter()
    .chain(voice_kinds.into_iter().map(VehicleCueKind::CrewVoice))
    {
        let msg = ServerMessage::VehicleCue(VehicleCueMsg {
            vehicle_id: 3,
            kind,
            pos: [1.0, 2.0, 3.0],
            intensity: 0.9,
        });
        let bytes = encode_server(&msg).unwrap();
        assert_eq!(decode_server(&bytes), Ok(msg));
        for len in 0..bytes.len() {
            assert!(decode_server(&bytes[..len]).is_err());
        }
    }

    // Invalid cue tag and invalid crew voice tag rejected
    let mut bad_cue = encode_server(&ServerMessage::VehicleCue(VehicleCueMsg {
        vehicle_id: 1,
        kind: VehicleCueKind::BarrelBlockThud,
        pos: [0.0; 3],
        intensity: 1.0,
    }))
    .unwrap();
    bad_cue[7] = 6;
    assert_eq!(
        decode_server(&bad_cue),
        Err(ProtocolError::InvalidTag {
            field: "vehicle_cue_kind",
            value: 6,
        })
    );

    let mut bad_voice = encode_server(&ServerMessage::VehicleCue(VehicleCueMsg {
        vehicle_id: 1,
        kind: VehicleCueKind::CrewVoice(CrewVoiceKind::Penetration),
        pos: [0.0; 3],
        intensity: 1.0,
    }))
    .unwrap();
    bad_voice[8] = 11;
    assert_eq!(
        decode_server(&bad_voice),
        Err(ProtocolError::InvalidTag {
            field: "crew_voice_kind",
            value: 11,
        })
    );

    // Oversized per_slot_ammo and mg_mag_ammo rejected on encode
    let mut over_slots = sample_vehicle_state();
    over_slots.per_slot_ammo = vec![1; MAX_AMMO_SLOTS + 1];
    assert!(matches!(
        encode_server(&ServerMessage::VehicleState(over_slots)),
        Err(ProtocolError::LimitExceeded {
            field: "per_slot_ammo",
            ..
        })
    ));

    let mut over_mg = sample_vehicle_state();
    over_mg.mg_mag_ammo = vec![100; MAX_WEAPONS + 1];
    assert!(matches!(
        encode_server(&ServerMessage::VehicleState(over_mg)),
        Err(ProtocolError::LimitExceeded {
            field: "mg_mag_ammo",
            ..
        })
    ));

    // Non-finite float rejected in commander_aim_world, decal local_pos, cue intensity
    let mut nan_cmd = sample_vehicle_input();
    nan_cmd.commander_aim_world = [0.0, f32::NAN, 0.0];
    assert!(matches!(
        encode_client(&ClientMessage::VehicleInput(nan_cmd)),
        Err(ProtocolError::NonFiniteFloat {
            field: "commander_aim_world"
        })
    ));

    let nan_decal = ServerMessage::VehicleHitDecal(VehicleHitDecalMsg {
        vehicle_id: 1,
        parent_bone: "hull".into(),
        local_pos: [f32::INFINITY, 0.0, 0.0],
        local_normal: [0.0, 1.0, 0.0],
        caliber_mm: 120.0,
        kind: ImpactKind::Penetration,
    });
    assert!(matches!(
        encode_server(&nan_decal),
        Err(ProtocolError::NonFiniteFloat { field: "local_pos" })
    ));

    let decal_bytes = encode_server(&ServerMessage::VehicleHitDecal(VehicleHitDecalMsg {
        vehicle_id: 2,
        parent_bone: "turret".into(),
        local_pos: [0.1, 0.2, 0.3],
        local_normal: [0.0, 0.0, -1.0],
        caliber_mm: 120.0,
        kind: ImpactKind::NonPenetration,
    }))
    .unwrap();
    for len in 0..decal_bytes.len() {
        assert!(decode_server(&decal_bytes[..len]).is_err());
    }
}

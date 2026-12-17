use sector0_protocol::limits::{
    MAX_AMMO_SLOTS, MAX_ATTACH_ID_LEN, MAX_CLIENTBOUND_FRAME, MAX_DECAL_BATCH, MAX_EXTRA_TARGETS,
    MAX_FIBER_NODES, MAX_FUEL_FIRE_PATCHES, MAX_GUIDED_UPDATES, MAX_JAMMED_BANDS, MAX_LASER_SPOTS,
    MAX_MAG_ROUNDS, MAX_MAP_BLIPS, MAX_MAP_TILE_BYTES, MAX_MAP_TILE_REQUESTS, MAX_MRSI_ROUNDS,
    MAX_NEARBY_VEHICLE_RADIOS, MAX_ORDNANCE_ID_LEN, MAX_PEER_RADIO_VISUALS, MAX_PEER_UAV_VISUALS,
    MAX_RADIO_JAMMERS, MAX_RAGDOLL_NPCS, MAX_SEAT_OCCUPANTS, MAX_SERVERBOUND_FRAME, MAX_SPALL_RAYS,
    MAX_SPECTRUM_PEAKS, MAX_STR_LEN, MAX_UAV_STATES, MAX_UAV_WAYPOINTS, MAX_WEAPON_ID_LEN,
    MAX_WEAPONS, MAX_WHEELS_PER_SIDE, RADIO_FREQ_MAX_KHZ, RADIO_FREQ_MIN_KHZ,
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
        ext_flags: EXT_FLAG_DEPLOYED | EXT_FLAG_MRSI_ACTIVE | EXT_FLAG_CAB_HAZARD,
        deploy_progress: 1.0,
        steer_angle_rad: -0.35,
        pod_reload_progress: 0.4,
        active_charge_index: 2,
        remaining_salvo_rounds: 3,
        rocket_tube_mask: 0x0000_00AA_5500_003F,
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
    assert_eq!(PROTOCOL_VERSION, 2);
    assert_eq!(MAX_SERVERBOUND_FRAME, 32_767);
    assert_eq!(MAX_CLIENTBOUND_FRAME, 262_144);
    assert_eq!(MAX_AMMO_SLOTS, 8);
    assert_eq!(MAX_WEAPONS, 8);
    assert_eq!(MAX_EXTRA_TARGETS, 6);
    assert_eq!(MAX_MRSI_ROUNDS, 4);
    assert_eq!(MAX_MAP_BLIPS, 64);
    assert_eq!(MAX_LASER_SPOTS, 16);
    assert_eq!(MAX_GUIDED_UPDATES, 32);
    assert_eq!(MAX_MAP_TILE_REQUESTS, 16);
    assert_eq!(MAX_MAP_TILE_BYTES, 16_384);
    assert_eq!(MAX_ORDNANCE_ID_LEN, 64);
    assert_eq!(FLAG_ESS_ACTIVE, 1 << 10);
    assert_eq!(FLAG_REPAIRING, 1 << 11);
    assert_eq!(FLAG_BARREL_RUPTURED, 1 << 12);
    assert_eq!(FLAG_OPTICS_DAMAGED, 1 << 13);
    assert_eq!(FLAG_IR_SPOTLIGHT, 1 << 14);
    assert_eq!(FLAG_HUNTER_KILLER, 1 << 15);
    assert_eq!(EXT_FLAG_DEPLOYING, 1 << 0);
    assert_eq!(EXT_FLAG_DEPLOYED, 1 << 1);
    assert_eq!(EXT_FLAG_UNDEPLOYING, 1 << 2);
    assert_eq!(EXT_FLAG_CAB_HAZARD, 1 << 3);
    assert_eq!(EXT_FLAG_MRSI_ACTIVE, 1 << 4);
    assert_eq!(EXT_FLAG_SALVO_ACTIVE, 1 << 5);
    assert_eq!(EXT_FLAG_POD_RELOADING, 1 << 6);
    assert_eq!(EXT_FLAG_FCC_DISABLED, 1 << 7);
    assert_eq!(EXT_FLAG_JACK_DISABLED, 1 << 8);
    assert_eq!(EXT_FLAG_POD_DISABLED, 1 << 9);
    assert_eq!(EXT_FLAG_EW_JAMMER_MOUNTED, 1 << 10);
    assert_eq!(MAX_SPECTRUM_PEAKS, 16);
    assert_eq!(MAX_JAMMED_BANDS, 8);
    assert_eq!(MAX_NEARBY_VEHICLE_RADIOS, 16);
    assert_eq!(MAX_PEER_RADIO_VISUALS, 32);
    assert_eq!(MAX_RADIO_JAMMERS, 32);
    assert_eq!(RADIO_FREQ_MIN_KHZ, 30_000);
    assert_eq!(RADIO_FREQ_MAX_KHZ, 108_000);
    assert_eq!(MAX_MAG_ROUNDS, 100);
    assert_eq!(MAX_ATTACH_ID_LEN, 48);
    assert_eq!(MAX_WEAPON_ID_LEN, 48);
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
        ClientMessage::DeployToggle(DeployToggleMsg {
            vehicle_id: 7,
            deploy: true,
        }),
        ClientMessage::DeployToggle(DeployToggleMsg {
            vehicle_id: 7,
            deploy: false,
        }),
        ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
            vehicle_id: 7,
            mode: 4,
            arc: 1,
            charge_index: 0xFF,
            mrsi_rounds: 3,
            salvo_count: 6,
            zone_radius_m: 45.0,
            target_a: [500.0, 64.0, -800.5],
            target_b: Some([620.0, 64.0, -850.0]),
            extra_targets: vec![[510.25, 65.0, -810.5], [520.5, 66.0, -820.75]],
        }),
        ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
            vehicle_id: 9,
            mode: 0,
            arc: 0,
            charge_index: 2,
            mrsi_rounds: 0,
            salvo_count: 1,
            zone_radius_m: 0.0,
            target_a: [100.0, -60.0, -300.0],
            target_b: None,
            extra_targets: Vec::new(),
        }),
        ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
            vehicle_id: 7,
            action: 0,
        }),
        ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
            vehicle_id: 7,
            action: 2,
        }),
        ClientMessage::ManualQuadrantInput(ManualQuadrantInputMsg {
            vehicle_id: 7,
            charge_index: 2,
            arc: 1,
            salvo_count: 12,
            azimuth_delta_rad: 0.125,
            elevation_delta_rad: -0.0625,
        }),
        ClientMessage::SpotTargetRequest(SpotTargetRequestMsg {
            eye_pos: [10.25, 68.5, -15.75],
            look_dir: [0.0, -0.25, -1.0],
            flags: 0x01,
        }),
        ClientMessage::MapTilesRequest(MapTilesRequestMsg {
            tiles: vec![
                MapTileRequestEntry {
                    tile_x: -2,
                    tile_z: 3,
                    known_revision: 0,
                },
                MapTileRequestEntry {
                    tile_x: 0,
                    tile_z: -1,
                    known_revision: 42,
                },
            ],
        }),
        ClientMessage::MapTilesRequest(MapTilesRequestMsg { tiles: Vec::new() }),
    ];

    for msg in cases {
        let bytes = encode_client(&msg).expect("encode_client should succeed");
        assert!(bytes.len() <= MAX_SERVERBOUND_FRAME);
        let decoded = decode_client(&bytes).expect("decode_client should succeed");
        assert_eq!(decoded, msg);
        for len in 0..bytes.len() {
            assert!(
                decode_client(&bytes[..len]).is_err(),
                "truncated client frame len={len} should fail"
            );
        }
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
            team_id: 1,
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
            drag_coeff: 0.00018,
            motor_burn_s: 0.0,
            motor_accel_mps2: 0.0,
            guidance_mode: 0,
            projectile_model_id: "apfsds_120_125".into(),
            render_scale: 1.35,
        }),
        ServerMessage::ProjectileSpawn(ProjectileSpawnMsg {
            projectile_id: 100,
            owner_vehicle_id: 8,
            shell_id: "m31_227_gmlrs".into(),
            origin: [10.5, 66.25, -23.0],
            velocity: [0.0, 24.0, -18.5],
            caliber_mm: 227.0,
            drag_coeff: 0.00032,
            motor_burn_s: 2.8,
            motor_accel_mps2: 72.0,
            guidance_mode: 1,
            projectile_model_id: String::new(),
            render_scale: 1.0,
        }),
        ServerMessage::ProjectileImpact(ProjectileImpactMsg {
            projectile_id: 99,
            pos: [10.5, 65.0, -820.0],
            normal: [0.0, 0.2, 0.98],
            kind: ImpactKind::Ricochet,
            hit_vehicle_id: Some(9),
            in_dir: [0.25, -0.1, -0.96],
            caliber_mm: 120.0,
            tnt_eq_kg: 0.0,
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
            binding: None,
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
                    fall: None,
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
                    helmet_visual_id: 0,
                    vest_visual_id: 0,
                    weapon_visual_id: 1,
                    ai_flags: NPC_AI_FLAG_AIMING,
                    ai_ext_flags: 0,
                    skin_visual_id: 0,
                    mutilation_mask: 0,
                },
                RagdollNpcEntry {
                    fall: None,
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
                    helmet_visual_id: 1,
                    vest_visual_id: 1,
                    weapon_visual_id: 2,
                    ai_flags: NPC_AI_FLAG_CROUCHING | NPC_AI_FLAG_FIRING,
                    ai_ext_flags: 0,
                    skin_visual_id: 0,
                    mutilation_mask: 0,
                },
                RagdollNpcEntry {
                    fall: None,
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
                    helmet_visual_id: 2,
                    vest_visual_id: 2,
                    weapon_visual_id: 0,
                    ai_flags: 0,
                    ai_ext_flags: 0,
                    skin_visual_id: 0,
                    mutilation_mask: 0,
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
            local_dir: [0.1, -0.2, -0.97],
            shell_style: SHELL_STYLE_KINETIC_AP,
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
        ServerMessage::IndirectSolution(IndirectSolutionMsg {
            vehicle_id: 7,
            feasible: true,
            reject_reason: 0,
            resolved_charge: 1,
            target_yaw_rad: 0.5,
            target_pitch_rad: 1.0,
            flight_time_s: 18.5,
            apex_y: 245.25,
            disp_long_m: 8.5,
            disp_lat_m: 4.25,
            aim_bloom: 1.25,
            obstacle_hit: Some([200.5, 92.0, -350.0]),
            mrsi_schedule: vec![
                MrsiRoundPlan {
                    charge_idx: 1,
                    pitch_rad: 1.0,
                    fire_delay_s: 0.0,
                    flight_time_s: 18.5,
                },
                MrsiRoundPlan {
                    charge_idx: 2,
                    pitch_rad: 0.25,
                    fire_delay_s: 9.25,
                    flight_time_s: 9.25,
                },
            ],
            salvo_first_impact_s: 18.5,
            salvo_last_impact_s: 19.0,
        }),
        ServerMessage::IndirectSolution(IndirectSolutionMsg {
            vehicle_id: 8,
            feasible: false,
            reject_reason: 7,
            resolved_charge: 0xFF,
            target_yaw_rad: 0.0,
            target_pitch_rad: 0.0,
            flight_time_s: 0.0,
            apex_y: -60.0,
            disp_long_m: 0.0,
            disp_lat_m: 0.0,
            aim_bloom: 1.0,
            obstacle_hit: None,
            mrsi_schedule: Vec::new(),
            salvo_first_impact_s: 0.0,
            salvo_last_impact_s: 0.0,
        }),
        ServerMessage::TacticalMapSnapshot(TacticalMapSnapshotMsg {
            server_tick: 2400,
            blips: vec![
                MapBlip {
                    id: 7,
                    team: 1,
                    unit_kind: 2,
                    pos: [10.5, 64.0, -20.25],
                    yaw_rad: 0.5,
                    remaining_s: 0.0,
                },
                MapBlip {
                    id: 9,
                    team: 2,
                    unit_kind: 1,
                    pos: [450.0, 64.0, -780.5],
                    yaw_rad: -1.5,
                    remaining_s: 7.5,
                },
            ],
            laser_spots: vec![LaserSpotBlip {
                spotter_id: 101,
                pos: [450.25, 65.5, -780.75],
                remaining_s: 6.25,
            }],
        }),
        ServerMessage::TacticalMapSnapshot(TacticalMapSnapshotMsg {
            server_tick: 2401,
            blips: Vec::new(),
            laser_spots: Vec::new(),
        }),
        ServerMessage::ProjectileUpdateBatch(ProjectileUpdateBatchMsg {
            updates: vec![
                ProjectileUpdateEntry {
                    projectile_id: 99,
                    pos: [150.5, 180.25, -420.75],
                    vel: [25.0, -40.5, -95.25],
                    flight_phase: 2,
                },
                ProjectileUpdateEntry {
                    projectile_id: 100,
                    pos: [12.0, 75.0, -45.0],
                    vel: [0.0, 35.0, -60.0],
                    flight_phase: 0,
                },
            ],
        }),
        ServerMessage::ProjectileUpdateBatch(ProjectileUpdateBatchMsg {
            updates: Vec::new(),
        }),
        ServerMessage::BackblastEvent(BackblastEventMsg {
            vehicle_id: 7,
            origin: [10.0, 66.5, -16.25],
            dir: [0.0, -0.25, 1.0],
            length_m: 18.0,
            half_angle_deg: 28.0,
            intensity: 1.0,
        }),
        ServerMessage::SpotFeedback(SpotFeedbackMsg {
            hit: true,
            cooldown_s: 5.0,
            target_id: Some(9),
            target_pos: Some([450.0, 65.5, -780.5]),
        }),
        ServerMessage::SpotFeedback(SpotFeedbackMsg {
            hit: false,
            cooldown_s: 5.0,
            target_id: None,
            target_pos: None,
        }),
        ServerMessage::MapTileChunk(MapTileChunkMsg {
            tile_x: -2,
            tile_z: 3,
            revision: 5,
            step_blocks: 1,
            side_cells: 64,
            zlib_payload: vec![0x78, 0x9C, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
        }),
        ServerMessage::MapTileChunk(MapTileChunkMsg {
            tile_x: 0,
            tile_z: 0,
            revision: 0,
            step_blocks: 2,
            side_cells: 64,
            zlib_payload: Vec::new(),
        }),
        ServerMessage::BlastWaveEvent(BlastWaveEventMsg {
            origin: [120.5, 64.0, -300.25],
            tnt_eq_kg: 11.5,
            dir: [0.0, 0.25, -1.0],
            directivity: 0.75,
            source_kind: BLAST_SOURCE_CANNON_MUZZLE,
            max_radius_m: 180.0,
            emitted_tick: 2400,
        }),
        ServerMessage::BlastWaveEvent(BlastWaveEventMsg {
            origin: [0.0, -60.0, 0.0],
            tnt_eq_kg: 45.0,
            dir: [0.0, 1.0, 0.0],
            directivity: 0.0,
            source_kind: BLAST_SOURCE_EXPLOSION,
            max_radius_m: 750.0,
            emitted_tick: 0,
        }),
        ServerMessage::BlastWaveEvent(BlastWaveEventMsg {
            origin: [-10.0, 66.5, 52.0],
            tnt_eq_kg: 0.5,
            dir: [0.0, -0.25, 1.0],
            directivity: 1.5,
            source_kind: BLAST_SOURCE_BACKBLAST,
            max_radius_m: 36.0,
            emitted_tick: u32::MAX,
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
    // Client SmokeDeploy: version=2 (0x00 0x02), discriminant=0x04
    let smoke = encode_client(&ClientMessage::SmokeDeploy).unwrap();
    assert_eq!(smoke, [0x00, 0x02, 0x04]);

    // Client LrfPing: version=2 (0x00 0x02), discriminant=0x03, vehicle_id=0x01020304, aim=[1.0, -2.0, 0.5]
    let lrf = encode_client(&ClientMessage::LrfPing(LrfPingMsg {
        vehicle_id: 0x0102_0304,
        aim_world: [1.0, -2.0, 0.5],
    }))
    .unwrap();
    assert_eq!(
        lrf,
        [
            0x00, 0x02, // PROTOCOL_VERSION = 2 (BE)
            0x03, // LrfPing discriminant
            0x01, 0x02, 0x03, 0x04, // vehicle_id (BE)
            0x3F, 0x80, 0x00, 0x00, // 1.0f32 (BE)
            0xC0, 0x00, 0x00, 0x00, // -2.0f32 (BE)
            0x3F, 0x00, 0x00, 0x00, // 0.5f32 (BE)
        ]
    );

    // Server VehicleDespawn(0x11223344): version=2, discriminant=0x02, vehicle_id=0x11223344
    let despawn = encode_server(&ServerMessage::VehicleDespawn(0x1122_3344)).unwrap();
    assert_eq!(despawn, [0x00, 0x02, 0x02, 0x11, 0x22, 0x33, 0x44]);

    // Server SeatOccupancy(0x0C): version=2, disc=0x0C, vehicle_id=7, count=1, str="ab", entity_id=0x0000002A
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
            0x00, 0x02, // PROTOCOL_VERSION = 2
            0x0C, // SeatOccupancy discriminant
            0x00, 0x00, 0x00, 0x07, // vehicle_id = 7
            0x00, 0x01, // count = 1
            0x00, 0x02, b'a', b'b', // seat_id = "ab"
            0x00, 0x00, 0x00, 0x2A, // player_entity_id = 42
        ]
    );

    // Server RagdollNpcDespawn(0x01020304): version=2, disc=0x0E, npc_id=0x01020304
    let npc_despawn = encode_server(&ServerMessage::RagdollNpcDespawn(0x0102_0304)).unwrap();
    assert_eq!(npc_despawn, [0x00, 0x02, 0x0E, 0x01, 0x02, 0x03, 0x04]);

    // Server RagdollNpcBatch(0x0D): version=2, disc=0x0D, u8 count=1, exact 68-byte BE entry
    let npc_batch = encode_server(&ServerMessage::RagdollNpcBatch(RagdollNpcBatchMsg {
        npcs: vec![RagdollNpcEntry {
            fall: None,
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
            helmet_visual_id: 1,
            vest_visual_id: 1,
            weapon_visual_id: 1,
            ai_flags: NPC_AI_FLAG_CROUCHING | NPC_AI_FLAG_AIMING,
            ai_ext_flags: 0,
            skin_visual_id: 0,
            mutilation_mask: 0,
        }],
    }))
    .unwrap();
    let mut expected_npc = vec![0x00, 0x02, 0x0D, 0x01];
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
    expected_npc.push(1); // helmet_visual_id = 6B47
    expected_npc.push(1); // vest_visual_id = 6B45
    expected_npc.push(1); // weapon_visual_id = AK12
    expected_npc.push(NPC_AI_FLAG_CROUCHING | NPC_AI_FLAG_AIMING);
    assert_eq!(npc_batch.len(), 76);
    assert_eq!(npc_batch, expected_npc);
    let mut extended = expected_npc;
    extended[2] = 0x44;
    extended.extend([0, 7, 0x12, 0x34, 3]);
    let restored = decode_server(&extended).unwrap();
    assert_eq!(encode_server(&restored).unwrap(), extended);
    extended[80] = MAX_STAGGER_VARIANT + 1; // stagger = 17 (max valid)
    let restored_max = decode_server(&extended).unwrap();
    assert_eq!(encode_server(&restored_max).unwrap(), extended);
    for (i, v) in [(77, 0), (80, MAX_STAGGER_VARIANT + 2)] {
        let mut bad = extended.clone();
        bad[i] = v;
        assert!(decode_server(&bad).is_err());
    }
    extended[80] = 3;
    let mut ext_v45 = extended.clone();
    ext_v45[2] = 0x45;
    ext_v45.extend([
        NPC_AI_EXT_HEALING | (NPC_AI_EXT_MED_TOURNIQUET << NPC_AI_EXT_MED_SHIFT),
        NPC_SKIN_VISUAL_NATO_PMC,
    ]);
    let restored_v45 = decode_server(&ext_v45).unwrap();
    assert_eq!(encode_server(&restored_v45).unwrap(), ext_v45);
    let mut bad_skin = ext_v45.clone();
    *bad_skin.last_mut().unwrap() = MAX_NPC_SKIN_VISUAL + 1;
    assert!(decode_server(&bad_skin).is_err());
    // 0x46 v4 RagdollNpcBatch with mutilation_mask: u16
    let mut ext_v46 = ext_v45.clone();
    ext_v46[2] = 0x46;
    ext_v46.extend_from_slice(&0xC5A1_u16.to_be_bytes());
    let restored_v46 = decode_server(&ext_v46).unwrap();
    assert_eq!(encode_server(&restored_v46).unwrap(), ext_v46);
    if let ServerMessage::RagdollNpcBatch(batch) = restored_v46 {
        assert_eq!(batch.npcs[0].mutilation_mask, 0xC5A1);
    } else {
        panic!("expected RagdollNpcBatch");
    }

    // Server VehicleHitDecal(0x0F): version=2, disc=0x0F, vid=9, bone="tu", pos=[1,2,-3], norm=[0,0,-1], cal=120.0, kind=Ricochet(1), local_dir=[0.5,0,-0.866], shell_style=0
    let decal_bytes = encode_server(&ServerMessage::VehicleHitDecal(VehicleHitDecalMsg {
        vehicle_id: 9,
        parent_bone: "tu".into(),
        local_pos: [1.0, 2.0, -3.0],
        local_normal: [0.0, 0.0, -1.0],
        caliber_mm: 120.0,
        kind: ImpactKind::Ricochet,
        local_dir: [0.5, 0.0, -0.866],
        shell_style: SHELL_STYLE_KINETIC_AP,
    }))
    .unwrap();
    let mut expected_decal = vec![0x00, 0x02, 0x0F];
    expected_decal.extend_from_slice(&9_u32.to_be_bytes());
    expected_decal.extend_from_slice(&2_u16.to_be_bytes());
    expected_decal.extend_from_slice(b"tu");
    for v in [1.0_f32, 2.0, -3.0, 0.0, 0.0, -1.0, 120.0] {
        expected_decal.extend_from_slice(&v.to_be_bytes());
    }
    expected_decal.push(1); // Ricochet
    for v in [0.5_f32, 0.0, -0.866] {
        expected_decal.extend_from_slice(&v.to_be_bytes());
    }
    expected_decal.push(SHELL_STYLE_KINETIC_AP);
    assert_eq!(decal_bytes, expected_decal);

    // Server VehicleCue(0x10) non-voice EraDetonate(1)
    let cue_era = encode_server(&ServerMessage::VehicleCue(VehicleCueMsg {
        vehicle_id: 7,
        kind: VehicleCueKind::EraDetonate,
        pos: [1.0, -2.0, 0.5],
        intensity: 0.75,
    }))
    .unwrap();
    let mut expected_era = vec![0x00, 0x02, 0x10];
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
    let mut expected_voice = vec![0x00, 0x02, 0x10];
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
        fall: None,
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
        helmet_visual_id: 0,
        vest_visual_id: 0,
        weapon_visual_id: 0,
        ai_flags: 0,
        ai_ext_flags: 0,
        skin_visual_id: 0,
        mutilation_mask: 0,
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
        assert_eq!(decode_server(&bytes), Ok(msg.clone()));
    }

    // Count > MAX_RAGDOLL_NPCS rejected on encode and raw wire decode
    let over_batch = RagdollNpcBatchMsg {
        npcs: vec![valid_entry; MAX_RAGDOLL_NPCS + 1],
    };
    assert!(matches!(
        encode_server(&ServerMessage::RagdollNpcBatch(over_batch)),
        Err(ProtocolError::LimitExceeded { field: "npcs", .. })
    ));
    let raw_over_count = vec![0x00, 0x02, 0x0D, (MAX_RAGDOLL_NPCS as u8) + 1];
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
        decode_client(&[0x00, 0x02]),
        Err(ProtocolError::UnexpectedEof)
    );
    assert_eq!(decode_server(&[]), Err(ProtocolError::UnexpectedEof));

    // Wrong protocol version (including legacy v1 rejection on both directions)
    assert_eq!(
        decode_client(&[0x00, 0x01, 0x04]),
        Err(ProtocolError::UnsupportedVersion {
            expected: 2,
            got: 1
        })
    );
    assert_eq!(
        decode_server(&[0x00, 0x01, 0x02, 0, 0, 0, 1]),
        Err(ProtocolError::UnsupportedVersion {
            expected: 2,
            got: 1
        })
    );
    assert_eq!(
        decode_client(&[0x00, 0x03, 0x04]),
        Err(ProtocolError::UnsupportedVersion {
            expected: 2,
            got: 3
        })
    );
    assert_eq!(
        decode_server(&[0x00, 0x00, 0x02, 0, 0, 0, 1]),
        Err(ProtocolError::UnsupportedVersion {
            expected: 2,
            got: 0
        })
    );

    // Unknown discriminants
    assert_eq!(
        decode_client(&[0x00, 0x02, 0xFF]),
        Err(ProtocolError::UnknownDiscriminant(0xFF))
    );
    assert_eq!(
        decode_server(&[0x00, 0x02, 0x7F]),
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
    let mut raw_decals = vec![0x00, 0x02, 0x09];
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
    let mut raw_over_occ = vec![0x00, 0x02, 0x0C, 0, 0, 0, 1];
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
        binding: None,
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
        CrewVoiceKind::Deploying,
        CrewVoiceKind::Deployed,
        CrewVoiceKind::SalvoAway,
        CrewVoiceKind::TargetBlocked,
        CrewVoiceKind::CabHazard,
        CrewVoiceKind::PodReloading,
        CrewVoiceKind::TireBlown,
    ];
    for (idx, &voice) in voice_kinds.iter().enumerate() {
        assert_eq!(CrewVoiceKind::try_from(idx as u8), Ok(voice));
        assert_eq!(voice as u8, idx as u8);
    }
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
        assert_eq!(decode_server(&bytes), Ok(msg.clone()));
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
    bad_voice[8] = 18;
    assert_eq!(
        decode_server(&bad_voice),
        Err(ProtocolError::InvalidTag {
            field: "crew_voice_kind",
            value: 18,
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
        local_dir: [0.0, 0.0, -1.0],
        shell_style: SHELL_STYLE_KINETIC_AP,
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
        local_dir: [0.0, -0.1, -0.99],
        shell_style: SHELL_STYLE_HE_BLAST,
    }))
    .unwrap();
    for len in 0..decal_bytes.len() {
        assert!(decode_server(&decal_bytes[..len]).is_err());
    }
}

#[test]
fn validates_protocol_v2_limits_tags_ranges_and_non_finite_floats() {
    // 1. VehicleStateMsg v2 tail: deploy_progress & pod_reload_progress in 0.0..=1.0, steer_angle finite
    for bad_prog in [-0.01_f32, 1.01_f32] {
        let mut s = sample_vehicle_state();
        s.deploy_progress = bad_prog;
        assert_eq!(
            encode_server(&ServerMessage::VehicleState(s)),
            Err(ProtocolError::OutOfRange {
                field: "deploy_progress"
            })
        );

        let mut s = sample_vehicle_state();
        s.pod_reload_progress = bad_prog;
        assert_eq!(
            encode_server(&ServerMessage::VehicleState(s)),
            Err(ProtocolError::OutOfRange {
                field: "pod_reload_progress"
            })
        );
    }
    for bad_float in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut s = sample_vehicle_state();
        s.deploy_progress = bad_float;
        assert_eq!(
            encode_server(&ServerMessage::VehicleState(s)),
            Err(ProtocolError::NonFiniteFloat {
                field: "deploy_progress"
            })
        );
        let mut s = sample_vehicle_state();
        s.steer_angle_rad = bad_float;
        assert_eq!(
            encode_server(&ServerMessage::VehicleState(s)),
            Err(ProtocolError::NonFiniteFloat {
                field: "steer_angle_rad"
            })
        );
        let mut s = sample_vehicle_state();
        s.pod_reload_progress = bad_float;
        assert_eq!(
            encode_server(&ServerMessage::VehicleState(s)),
            Err(ProtocolError::NonFiniteFloat {
                field: "pod_reload_progress"
            })
        );
    }
    // Raw wire out-of-range check on VehicleState tail:
    // Tail bytes from end: rocket_tube_mask(8), remaining_salvo(1), active_charge(1), pod_reload(4), steer(4), deploy(4), ext_flags(2) => 24 bytes
    let valid_state_bytes =
        encode_server(&ServerMessage::VehicleState(sample_vehicle_state())).unwrap();
    let tail_start = valid_state_bytes.len() - 24;
    let mut bad_deploy_wire = valid_state_bytes.clone();
    bad_deploy_wire[tail_start + 2..tail_start + 6].copy_from_slice(&1.5_f32.to_be_bytes());
    assert_eq!(
        decode_server(&bad_deploy_wire),
        Err(ProtocolError::OutOfRange {
            field: "deploy_progress"
        })
    );
    let mut bad_pod_wire = valid_state_bytes.clone();
    bad_pod_wire[tail_start + 10..tail_start + 14].copy_from_slice(&(-0.1_f32).to_be_bytes());
    assert_eq!(
        decode_server(&bad_pod_wire),
        Err(ProtocolError::OutOfRange {
            field: "pod_reload_progress"
        })
    );

    // 2. ProjectileSpawnMsg v2 tail: drag/motor >= 0, guidance_mode 0..=2, model_id <= 64, render_scale > 0
    let base_proj = ProjectileSpawnMsg {
        projectile_id: 1,
        owner_vehicle_id: 2,
        shell_id: "m31".into(),
        origin: [0.0; 3],
        velocity: [0.0, 10.0, -50.0],
        caliber_mm: 227.0,
        drag_coeff: 0.0005,
        motor_burn_s: 2.5,
        motor_accel_mps2: 70.0,
        guidance_mode: 1,
        projectile_model_id: "rocket_227_gmlrs".into(),
        render_scale: 1.0,
    };
    let mut p = base_proj.clone();
    p.drag_coeff = -0.001;
    assert_eq!(
        encode_server(&ServerMessage::ProjectileSpawn(p)),
        Err(ProtocolError::OutOfRange {
            field: "drag_coeff"
        })
    );
    let mut p = base_proj.clone();
    p.motor_burn_s = -1.0;
    assert_eq!(
        encode_server(&ServerMessage::ProjectileSpawn(p)),
        Err(ProtocolError::OutOfRange {
            field: "motor_burn_s"
        })
    );
    let mut p = base_proj.clone();
    p.motor_accel_mps2 = -0.5;
    assert_eq!(
        encode_server(&ServerMessage::ProjectileSpawn(p)),
        Err(ProtocolError::OutOfRange {
            field: "motor_accel_mps2"
        })
    );
    let mut p = base_proj.clone();
    p.guidance_mode = 3;
    assert_eq!(
        encode_server(&ServerMessage::ProjectileSpawn(p)),
        Err(ProtocolError::InvalidTag {
            field: "guidance_mode",
            value: 3
        })
    );
    let mut p = base_proj.clone();
    p.projectile_model_id = "m".repeat(MAX_ORDNANCE_ID_LEN + 1);
    assert!(matches!(
        encode_server(&ServerMessage::ProjectileSpawn(p)),
        Err(ProtocolError::LimitExceeded {
            field: "projectile_model_id",
            ..
        })
    ));
    for bad_scale in [0.0_f32, -0.5_f32] {
        let mut p = base_proj.clone();
        p.render_scale = bad_scale;
        assert_eq!(
            encode_server(&ServerMessage::ProjectileSpawn(p)),
            Err(ProtocolError::OutOfRange {
                field: "render_scale"
            })
        );
    }
    let mut p = base_proj.clone();
    p.render_scale = f32::NAN;
    assert_eq!(
        encode_server(&ServerMessage::ProjectileSpawn(p)),
        Err(ProtocolError::NonFiniteFloat {
            field: "render_scale"
        })
    );
    // Raw wire checks for ProjectileSpawn tail (guidance_mode & render_scale & model len)
    let valid_proj_bytes = encode_server(&ServerMessage::ProjectileSpawn(base_proj)).unwrap();
    let mut raw_bad_scale = valid_proj_bytes.clone();
    let scale_off = raw_bad_scale.len() - 4;
    raw_bad_scale[scale_off..].copy_from_slice(&0.0_f32.to_be_bytes());
    assert_eq!(
        decode_server(&raw_bad_scale),
        Err(ProtocolError::OutOfRange {
            field: "render_scale"
        })
    );
    // model_id len is right before 16 bytes of "rocket_227_gmlrs" + 4 bytes render_scale
    let mut raw_over_model = valid_proj_bytes.clone();
    let model_len_off = raw_over_model.len() - 4 - 16 - 2;
    raw_over_model[model_len_off..model_len_off + 2]
        .copy_from_slice(&((MAX_ORDNANCE_ID_LEN as u16) + 1).to_be_bytes());
    assert!(matches!(
        decode_server(&raw_over_model),
        Err(ProtocolError::LimitExceeded {
            field: "projectile_model_id",
            ..
        })
    ));
    let mut raw_bad_guidance = valid_proj_bytes;
    raw_bad_guidance[model_len_off - 1] = 3;
    assert_eq!(
        decode_server(&raw_bad_guidance),
        Err(ProtocolError::InvalidTag {
            field: "guidance_mode",
            value: 3
        })
    );

    // 3. IndirectAimRequest (0x07): mode, arc, charge_index, mrsi_rounds, zone_radius_m, extra_targets
    let base_aim = IndirectAimRequestMsg {
        vehicle_id: 7,
        mode: 0,
        arc: 0,
        charge_index: 0,
        mrsi_rounds: 3,
        salvo_count: 1,
        zone_radius_m: 10.0,
        target_a: [100.0, 64.0, -200.0],
        target_b: None,
        extra_targets: Vec::new(),
    };
    // Valid charge_index values: 0..=7 and 0xFF
    for ci in (0..=7).chain([0xFF]) {
        let mut m = base_aim.clone();
        m.charge_index = ci;
        let b = encode_client(&ClientMessage::IndirectAimRequest(m.clone())).unwrap();
        assert_eq!(decode_client(&b), Ok(ClientMessage::IndirectAimRequest(m)));
    }
    // Invalid charge_index: 8 and 0xFE
    for bad_ci in [8_u8, 0xFE] {
        let mut m = base_aim.clone();
        m.charge_index = bad_ci;
        assert_eq!(
            encode_client(&ClientMessage::IndirectAimRequest(m)),
            Err(ProtocolError::InvalidTag {
                field: "charge_index",
                value: bad_ci
            })
        );
    }
    let mut m = base_aim.clone();
    m.mode = 5;
    assert_eq!(
        encode_client(&ClientMessage::IndirectAimRequest(m)),
        Err(ProtocolError::InvalidTag {
            field: "mode",
            value: 5
        })
    );
    let mut m = base_aim.clone();
    m.arc = 2;
    assert_eq!(
        encode_client(&ClientMessage::IndirectAimRequest(m)),
        Err(ProtocolError::InvalidTag {
            field: "arc",
            value: 2
        })
    );
    let mut m = base_aim.clone();
    m.mrsi_rounds = (MAX_MRSI_ROUNDS as u8) + 1;
    assert!(matches!(
        encode_client(&ClientMessage::IndirectAimRequest(m)),
        Err(ProtocolError::LimitExceeded {
            field: "mrsi_rounds",
            ..
        })
    ));
    let mut m = base_aim.clone();
    m.zone_radius_m = -1.0;
    assert_eq!(
        encode_client(&ClientMessage::IndirectAimRequest(m)),
        Err(ProtocolError::OutOfRange {
            field: "zone_radius_m"
        })
    );
    let mut m = base_aim.clone();
    m.extra_targets = vec![[0.0; 3]; MAX_EXTRA_TARGETS + 1];
    assert!(matches!(
        encode_client(&ClientMessage::IndirectAimRequest(m)),
        Err(ProtocolError::LimitExceeded {
            field: "extra_targets",
            ..
        })
    ));
    let mut m = base_aim.clone();
    m.target_a = [f64::NAN, 0.0, 0.0];
    assert_eq!(
        encode_client(&ClientMessage::IndirectAimRequest(m)),
        Err(ProtocolError::NonFiniteFloat { field: "target_a" })
    );
    // Raw wire extra_targets cap rejection
    let mut raw_aim = encode_client(&ClientMessage::IndirectAimRequest(base_aim)).unwrap();
    let last_idx = raw_aim.len() - 1;
    raw_aim[last_idx] = (MAX_EXTRA_TARGETS as u8) + 1;
    assert!(matches!(
        decode_client(&raw_aim),
        Err(ProtocolError::LimitExceeded {
            field: "extra_targets",
            ..
        })
    ));

    // 4. IndirectFireOrder (0x08) & ManualQuadrantInput (0x09) & SpotTargetRequest (0x0A) & MapTilesRequest (0x0B)
    assert_eq!(
        encode_client(&ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
            vehicle_id: 1,
            action: 3,
        })),
        Err(ProtocolError::InvalidTag {
            field: "action",
            value: 3
        })
    );
    assert_eq!(
        decode_client(&[0x00, 0x02, 0x08, 0, 0, 0, 1, 3]),
        Err(ProtocolError::InvalidTag {
            field: "action",
            value: 3
        })
    );
    assert_eq!(
        encode_client(&ClientMessage::ManualQuadrantInput(
            ManualQuadrantInputMsg {
                vehicle_id: 1,
                charge_index: 9,
                arc: 0,
                salvo_count: 1,
                azimuth_delta_rad: 0.0,
                elevation_delta_rad: 0.0,
            }
        )),
        Err(ProtocolError::InvalidTag {
            field: "charge_index",
            value: 9
        })
    );
    assert_eq!(
        encode_client(&ClientMessage::ManualQuadrantInput(
            ManualQuadrantInputMsg {
                vehicle_id: 1,
                charge_index: 0,
                arc: 0,
                salvo_count: 1,
                azimuth_delta_rad: f32::INFINITY,
                elevation_delta_rad: 0.0,
            }
        )),
        Err(ProtocolError::NonFiniteFloat {
            field: "azimuth_delta_rad"
        })
    );
    assert_eq!(
        encode_client(&ClientMessage::SpotTargetRequest(SpotTargetRequestMsg {
            eye_pos: [0.0, 0.0, 0.0],
            look_dir: [0.0, f32::NAN, -1.0],
            flags: 0,
        })),
        Err(ProtocolError::NonFiniteFloat { field: "look_dir" })
    );
    let over_tile_req = MapTilesRequestMsg {
        tiles: vec![
            MapTileRequestEntry {
                tile_x: 0,
                tile_z: 0,
                known_revision: 0,
            };
            MAX_MAP_TILE_REQUESTS + 1
        ],
    };
    assert!(matches!(
        encode_client(&ClientMessage::MapTilesRequest(over_tile_req)),
        Err(ProtocolError::LimitExceeded { field: "tiles", .. })
    ));
    assert!(matches!(
        decode_client(&[0x00, 0x02, 0x0B, (MAX_MAP_TILE_REQUESTS as u8) + 1]),
        Err(ProtocolError::LimitExceeded { field: "tiles", .. })
    ));

    // 5. IndirectSolution (0x11): reject_reason 0..=7, mrsi_schedule <= MAX_MRSI_ROUNDS
    let base_sol = IndirectSolutionMsg {
        vehicle_id: 7,
        feasible: true,
        reject_reason: 0,
        resolved_charge: 1,
        target_yaw_rad: 0.0,
        target_pitch_rad: 0.5,
        flight_time_s: 12.0,
        apex_y: 120.0,
        disp_long_m: 4.0,
        disp_lat_m: 2.0,
        aim_bloom: 1.0,
        obstacle_hit: None,
        mrsi_schedule: Vec::new(),
        salvo_first_impact_s: 12.0,
        salvo_last_impact_s: 12.0,
    };
    let mut bad_sol = base_sol.clone();
    bad_sol.reject_reason = 8;
    assert_eq!(
        encode_server(&ServerMessage::IndirectSolution(bad_sol)),
        Err(ProtocolError::InvalidTag {
            field: "reject_reason",
            value: 8
        })
    );
    let mut over_mrsi = base_sol.clone();
    over_mrsi.mrsi_schedule = vec![
        MrsiRoundPlan {
            charge_idx: 0,
            pitch_rad: 0.5,
            fire_delay_s: 0.0,
            flight_time_s: 10.0,
        };
        MAX_MRSI_ROUNDS + 1
    ];
    assert!(matches!(
        encode_server(&ServerMessage::IndirectSolution(over_mrsi)),
        Err(ProtocolError::LimitExceeded {
            field: "mrsi_schedule",
            ..
        })
    ));
    let mut raw_sol = encode_server(&ServerMessage::IndirectSolution(base_sol)).unwrap();
    // mrsi_schedule count is 9 bytes before end (1 byte count + 4 salvo_first + 4 salvo_last)
    let mrsi_off = raw_sol.len() - 9;
    raw_sol[mrsi_off] = (MAX_MRSI_ROUNDS as u8) + 1;
    assert!(matches!(
        decode_server(&raw_sol),
        Err(ProtocolError::LimitExceeded {
            field: "mrsi_schedule",
            ..
        })
    ));

    // 6. TacticalMapSnapshot (0x12): blips <= 64, laser_spots <= 16
    let over_blips = TacticalMapSnapshotMsg {
        server_tick: 1,
        blips: vec![
            MapBlip {
                id: 1,
                team: 1,
                unit_kind: 0,
                pos: [0.0; 3],
                yaw_rad: 0.0,
                remaining_s: 0.0,
            };
            MAX_MAP_BLIPS + 1
        ],
        laser_spots: Vec::new(),
    };
    assert!(matches!(
        encode_server(&ServerMessage::TacticalMapSnapshot(over_blips)),
        Err(ProtocolError::LimitExceeded { field: "blips", .. })
    ));
    assert!(matches!(
        decode_server(&[0x00, 0x02, 0x12, 0, 0, 0, 1, (MAX_MAP_BLIPS as u8) + 1]),
        Err(ProtocolError::LimitExceeded { field: "blips", .. })
    ));
    let over_lasers = TacticalMapSnapshotMsg {
        server_tick: 1,
        blips: Vec::new(),
        laser_spots: vec![
            LaserSpotBlip {
                spotter_id: 1,
                pos: [0.0; 3],
                remaining_s: 5.0,
            };
            MAX_LASER_SPOTS + 1
        ],
    };
    assert!(matches!(
        encode_server(&ServerMessage::TacticalMapSnapshot(over_lasers)),
        Err(ProtocolError::LimitExceeded {
            field: "laser_spots",
            ..
        })
    ));
    assert!(matches!(
        decode_server(&[0x00, 0x02, 0x12, 0, 0, 0, 1, 0, (MAX_LASER_SPOTS as u8) + 1]),
        Err(ProtocolError::LimitExceeded {
            field: "laser_spots",
            ..
        })
    ));

    // 7. ProjectileUpdateBatch (0x13): updates <= 32, flight_phase 0..=2
    let over_guided = ProjectileUpdateBatchMsg {
        updates: vec![
            ProjectileUpdateEntry {
                projectile_id: 1,
                pos: [0.0; 3],
                vel: [0.0; 3],
                flight_phase: 0,
            };
            MAX_GUIDED_UPDATES + 1
        ],
    };
    assert!(matches!(
        encode_server(&ServerMessage::ProjectileUpdateBatch(over_guided)),
        Err(ProtocolError::LimitExceeded {
            field: "updates",
            ..
        })
    ));
    assert!(matches!(
        decode_server(&[0x00, 0x02, 0x13, (MAX_GUIDED_UPDATES as u8) + 1]),
        Err(ProtocolError::LimitExceeded {
            field: "updates",
            ..
        })
    ));
    assert_eq!(
        encode_server(&ServerMessage::ProjectileUpdateBatch(
            ProjectileUpdateBatchMsg {
                updates: vec![ProjectileUpdateEntry {
                    projectile_id: 1,
                    pos: [0.0; 3],
                    vel: [0.0; 3],
                    flight_phase: 3,
                }],
            }
        )),
        Err(ProtocolError::InvalidTag {
            field: "flight_phase",
            value: 3
        })
    );

    // 8. BackblastEvent (0x14), SpotFeedback (0x15), MapTileChunk (0x16)
    assert_eq!(
        encode_server(&ServerMessage::BackblastEvent(BackblastEventMsg {
            vehicle_id: 1,
            origin: [0.0; 3],
            dir: [0.0, 0.0, 1.0],
            length_m: 12.0,
            half_angle_deg: f32::NAN,
            intensity: 1.0,
        })),
        Err(ProtocolError::NonFiniteFloat {
            field: "half_angle_deg"
        })
    );
    assert_eq!(
        encode_server(&ServerMessage::SpotFeedback(SpotFeedbackMsg {
            hit: false,
            cooldown_s: -0.1,
            target_id: None,
            target_pos: None,
        })),
        Err(ProtocolError::OutOfRange {
            field: "cooldown_s"
        })
    );
    assert_eq!(
        encode_server(&ServerMessage::SpotFeedback(SpotFeedbackMsg {
            hit: false,
            cooldown_s: f32::INFINITY,
            target_id: None,
            target_pos: None,
        })),
        Err(ProtocolError::NonFiniteFloat {
            field: "cooldown_s"
        })
    );
    assert!(matches!(
        encode_server(&ServerMessage::MapTileChunk(MapTileChunkMsg {
            tile_x: 0,
            tile_z: 0,
            revision: 1,
            step_blocks: 1,
            side_cells: 64,
            zlib_payload: vec![0u8; MAX_MAP_TILE_BYTES + 1],
        })),
        Err(ProtocolError::LimitExceeded {
            field: "zlib_payload",
            ..
        })
    ));
    let mut raw_over_tile = vec![0x00, 0x02, 0x16];
    raw_over_tile.extend_from_slice(&0_i32.to_be_bytes());
    raw_over_tile.extend_from_slice(&0_i32.to_be_bytes());
    raw_over_tile.extend_from_slice(&1_u32.to_be_bytes());
    raw_over_tile.push(1);
    raw_over_tile.push(64);
    raw_over_tile.extend_from_slice(&((MAX_MAP_TILE_BYTES as u16) + 1).to_be_bytes());
    assert!(matches!(
        decode_server(&raw_over_tile),
        Err(ProtocolError::LimitExceeded {
            field: "zlib_payload",
            ..
        })
    ));

    // 9. BlastWaveEvent (0x1B): finite floats, non-negative tnt/directivity/max_radius, source_kind 0..=5
    let base_blast = BlastWaveEventMsg {
        origin: [10.0, 64.0, -20.0],
        tnt_eq_kg: 11.5,
        dir: [0.0, 0.0, -1.0],
        directivity: 0.0,
        source_kind: BLAST_SOURCE_EXPLOSION,
        max_radius_m: 180.0,
        emitted_tick: 120,
    };
    let mut bad_blast = base_blast;
    bad_blast.origin = [f64::NAN, 64.0, 0.0];
    assert_eq!(
        encode_server(&ServerMessage::BlastWaveEvent(bad_blast)),
        Err(ProtocolError::NonFiniteFloat { field: "origin" })
    );
    let mut bad_blast = base_blast;
    bad_blast.tnt_eq_kg = -1.0;
    assert_eq!(
        encode_server(&ServerMessage::BlastWaveEvent(bad_blast)),
        Err(ProtocolError::OutOfRange { field: "tnt_eq_kg" })
    );
    let mut bad_blast = base_blast;
    bad_blast.dir = [0.0, f32::INFINITY, 0.0];
    assert_eq!(
        encode_server(&ServerMessage::BlastWaveEvent(bad_blast)),
        Err(ProtocolError::NonFiniteFloat { field: "dir" })
    );
    let mut bad_blast = base_blast;
    bad_blast.directivity = -0.1;
    assert_eq!(
        encode_server(&ServerMessage::BlastWaveEvent(bad_blast)),
        Err(ProtocolError::OutOfRange {
            field: "directivity"
        })
    );
    let mut bad_blast = base_blast;
    bad_blast.source_kind = 6;
    assert_eq!(
        encode_server(&ServerMessage::BlastWaveEvent(bad_blast)),
        Err(ProtocolError::InvalidTag {
            field: "source_kind",
            value: 6
        })
    );
    let mut bad_blast = base_blast;
    bad_blast.max_radius_m = f32::NAN;
    assert_eq!(
        encode_server(&ServerMessage::BlastWaveEvent(bad_blast)),
        Err(ProtocolError::NonFiniteFloat {
            field: "max_radius_m"
        })
    );
    let mut bad_blast = base_blast;
    bad_blast.max_radius_m = -5.0;
    assert_eq!(
        encode_server(&ServerMessage::BlastWaveEvent(bad_blast)),
        Err(ProtocolError::OutOfRange {
            field: "max_radius_m"
        })
    );
    // Raw wire decode validation on BlastWaveEvent (source_kind at offset 3 + 24 + 4 + 12 + 4 = 47)
    let valid_blast_wire = encode_server(&ServerMessage::BlastWaveEvent(base_blast)).unwrap();
    assert_eq!(valid_blast_wire.len(), 56);
    let mut bad_kind_wire = valid_blast_wire.clone();
    bad_kind_wire[47] = 6;
    assert_eq!(
        decode_server(&bad_kind_wire),
        Err(ProtocolError::InvalidTag {
            field: "source_kind",
            value: 6
        })
    );
    let mut bad_tnt_wire = valid_blast_wire.clone();
    bad_tnt_wire[27..31].copy_from_slice(&f32::INFINITY.to_be_bytes());
    assert_eq!(
        decode_server(&bad_tnt_wire),
        Err(ProtocolError::NonFiniteFloat { field: "tnt_eq_kg" })
    );

    // Strict prefix truncation check on every new server message (0x11..=0x16, 0x1B)
    let new_server_msgs = [
        ServerMessage::IndirectSolution(IndirectSolutionMsg {
            vehicle_id: 7,
            feasible: true,
            reject_reason: 0,
            resolved_charge: 1,
            target_yaw_rad: 0.5,
            target_pitch_rad: 1.0,
            flight_time_s: 18.5,
            apex_y: 245.25,
            disp_long_m: 8.5,
            disp_lat_m: 4.25,
            aim_bloom: 1.25,
            obstacle_hit: Some([200.5, 92.0, -350.0]),
            mrsi_schedule: vec![MrsiRoundPlan {
                charge_idx: 1,
                pitch_rad: 1.0,
                fire_delay_s: 0.0,
                flight_time_s: 18.5,
            }],
            salvo_first_impact_s: 18.5,
            salvo_last_impact_s: 19.0,
        }),
        ServerMessage::TacticalMapSnapshot(TacticalMapSnapshotMsg {
            server_tick: 100,
            blips: vec![MapBlip {
                id: 7,
                team: 1,
                unit_kind: 2,
                pos: [1.0, 2.0, 3.0],
                yaw_rad: 0.5,
                remaining_s: 0.0,
            }],
            laser_spots: vec![LaserSpotBlip {
                spotter_id: 5,
                pos: [4.0, 5.0, 6.0],
                remaining_s: 4.0,
            }],
        }),
        ServerMessage::ProjectileUpdateBatch(ProjectileUpdateBatchMsg {
            updates: vec![ProjectileUpdateEntry {
                projectile_id: 99,
                pos: [1.0, 2.0, 3.0],
                vel: [4.0, 5.0, 6.0],
                flight_phase: 2,
            }],
        }),
        ServerMessage::BackblastEvent(BackblastEventMsg {
            vehicle_id: 7,
            origin: [1.0, 2.0, 3.0],
            dir: [0.0, 0.0, 1.0],
            length_m: 12.0,
            half_angle_deg: 25.0,
            intensity: 1.0,
        }),
        ServerMessage::SpotFeedback(SpotFeedbackMsg {
            hit: true,
            cooldown_s: 5.0,
            target_id: Some(9),
            target_pos: Some([10.0, 64.0, -20.0]),
        }),
        ServerMessage::MapTileChunk(MapTileChunkMsg {
            tile_x: -1,
            tile_z: 2,
            revision: 3,
            step_blocks: 1,
            side_cells: 64,
            zlib_payload: vec![0x78, 0x9C, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
        }),
        ServerMessage::BlastWaveEvent(base_blast),
    ];
    for msg in new_server_msgs {
        let bytes = encode_server(&msg).unwrap();
        for len in 0..bytes.len() {
            assert!(
                decode_server(&bytes[..len]).is_err(),
                "truncated server frame len={len} should fail"
            );
        }
    }
}

fn to_lower_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

#[test]
fn golden_v2_hex_vectors_for_java_parity() {
    let client_vectors: Vec<(&str, ClientMessage, &str)> = vec![
        (
            "client_0x06_deploy_toggle",
            ClientMessage::DeployToggle(DeployToggleMsg {
                vehicle_id: 7,
                deploy: true,
            }),
            "0002060000000701",
        ),
        (
            "client_0x07_indirect_aim_request",
            ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
                vehicle_id: 7,
                mode: 4,
                arc: 1,
                charge_index: 0xFF,
                mrsi_rounds: 3,
                salvo_count: 6,
                zone_radius_m: 45.0,
                target_a: [500.0, 64.0, -800.5],
                target_b: Some([620.0, 64.0, -850.0]),
                extra_targets: vec![[510.25, 65.0, -810.5], [520.5, 66.0, -820.75]],
            }),
            "000207000000070401ff030642340000407f4000000000004050000000000000c0890400000000000140836000000000004050000000000000c08a90000000000002407fe400000000004050400000000000c08954000000000040804400000000004050800000000000c089a60000000000",
        ),
        (
            "client_0x08_indirect_fire_order",
            ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
                vehicle_id: 7,
                action: 0,
            }),
            "0002080000000700",
        ),
        (
            "client_0x09_manual_quadrant_input",
            ClientMessage::ManualQuadrantInput(ManualQuadrantInputMsg {
                vehicle_id: 7,
                charge_index: 2,
                arc: 1,
                salvo_count: 12,
                azimuth_delta_rad: 0.125,
                elevation_delta_rad: -0.0625,
            }),
            "0002090000000702010c3e000000bd800000",
        ),
        (
            "client_0x0A_spot_target_request",
            ClientMessage::SpotTargetRequest(SpotTargetRequestMsg {
                eye_pos: [10.25, 68.5, -15.75],
                look_dir: [0.0, -0.25, -1.0],
                flags: 0x01,
            }),
            "00020a40248000000000004051200000000000c02f80000000000000000000be800000bf80000001",
        ),
        (
            "client_0x0B_map_tiles_request",
            ClientMessage::MapTilesRequest(MapTilesRequestMsg {
                tiles: vec![
                    MapTileRequestEntry {
                        tile_x: -2,
                        tile_z: 3,
                        known_revision: 0,
                    },
                    MapTileRequestEntry {
                        tile_x: 0,
                        tile_z: -1,
                        known_revision: 42,
                    },
                ],
            }),
            "00020b02fffffffe000000030000000000000000ffffffff0000002a",
        ),
    ];

    let server_vectors: Vec<(&str, ServerMessage, &str)> = vec![
        (
            "server_0x01_vehicle_spawn",
            ServerMessage::VehicleSpawn(VehicleSpawnMsg {
                vehicle_id: 7,
                spec_id: "pzh_2000".into(),
                pos: [10.5, 64.0, -20.25],
                yaw_rad: 0.5,
                pitch_rad: -0.25,
                roll_rad: 0.125,
                turret_yaw_rad: 1.0,
                turret_pitch_rad: 0.75,
                rcws_yaw_rad: -0.5,
                rcws_pitch_rad: 0.25,
                team_id: 1,
            }),
            "000201000000070008707a685f3230303040250000000000004050000000000000c0344000000000003f000000be8000003e0000003f8000003f400000bf0000003e80000001",
        ),
        (
            "server_0x03_vehicle_state",
            ServerMessage::VehicleState(VehicleStateMsg {
                vehicle_id: 7,
                tick: 1200,
                pos: [100.5, 64.0, -250.25],
                vel: [8.5, 0.0, -12.25],
                yaw_rad: 0.5,
                pitch_rad: -0.25,
                roll_rad: 0.125,
                turret_yaw_rad: 1.25,
                turret_pitch_rad: 0.5,
                rcws_yaw_rad: -0.5,
                rcws_pitch_rad: 0.25,
                gear: 3,
                engine_rpm: 1800.0,
                left_wheel_offsets: vec![-0.25, 0.0],
                right_wheel_offsets: vec![-0.125, 0.125],
                left_track_distance: 12.5,
                right_track_distance: 13.0,
                left_slip: 0.0625,
                right_slip: 0.125,
                barrel_heat: vec![0.25],
                lrf_distance_m: Some(1200.5),
                reload_progress: 0.75,
                crew_swap_timer_s: None,
                flags: FLAG_HEADLIGHTS | FLAG_ESS_ACTIVE,
                selected_ammo_slot: 1,
                bustle_ammo_count: 30,
                hull_ammo_count: 10,
                smoke_charges: 8,
                fpe_charges: 2,
                crew_alive_mask: 0x0F,
                module_health: vec![ModuleStatusEntry {
                    id: "fcc".into(),
                    hp_ratio: 1.0,
                    destroyed: false,
                }],
                loaded_ammo_slot: 0,
                per_slot_ammo: vec![20, 10],
                mg_mag_ammo: vec![100],
                mg_reserve_ammo: vec![500],
                mg_reload_progress: vec![0.5],
                era_depleted_mask: 0x0000_0005,
                repair_progress: 0.25,
                lrf_zero_m: Some(1200.0),
                destroyed_deco_mask: 0x0000_0000_0000_00A5,
                ext_flags: EXT_FLAG_DEPLOYED | EXT_FLAG_MRSI_ACTIVE,
                deploy_progress: 1.0,
                steer_angle_rad: -0.25,
                pod_reload_progress: 0.5,
                active_charge_index: 2,
                remaining_salvo_rounds: 3,
                rocket_tube_mask: 0x0000_00FF_0000_003F,
            }),
            "00020300000007000004b040592000000000004050000000000000c06f4800000000004108000000000000c14400003f000000be8000003e0000003fa000003f000000bf0000003e8000000344e100000002be800000000000000002be0000003e00000041480000415000003d8000003e00000000013e80000001449610003f40000000040101001e000a08020f000100036663633f800000000000020014000a00010064000101f400013f000000000000053e800000014496000000000000000000a500123f800000be8000003f0000000203000000ff0000003f",
        ),
        (
            "server_0x04_projectile_spawn",
            ServerMessage::ProjectileSpawn(ProjectileSpawnMsg {
                projectile_id: 99,
                owner_vehicle_id: 7,
                shell_id: "m31_227_gmlrs".into(),
                origin: [10.5, 66.25, -23.0],
                velocity: [0.0, 24.0, -18.5],
                caliber_mm: 227.0,
                drag_coeff: 0.0005,
                motor_burn_s: 2.75,
                motor_accel_mps2: 72.0,
                guidance_mode: 1,
                projectile_model_id: "rocket_227_gmlrs".into(),
                render_scale: 1.0,
            }),
            "0002040000006300000007000d6d33315f3232375f676d6c727340250000000000004050900000000000c0370000000000000000000041c00000c1940000436300003a03126f4030000042900000010010726f636b65745f3232375f676d6c72733f800000",
        ),
        (
            "server_0x11_indirect_solution",
            ServerMessage::IndirectSolution(IndirectSolutionMsg {
                vehicle_id: 7,
                feasible: true,
                reject_reason: 0,
                resolved_charge: 1,
                target_yaw_rad: 0.5,
                target_pitch_rad: 1.0,
                flight_time_s: 18.5,
                apex_y: 245.25,
                disp_long_m: 8.5,
                disp_lat_m: 4.25,
                aim_bloom: 1.25,
                obstacle_hit: Some([200.5, 92.0, -350.0]),
                mrsi_schedule: vec![
                    MrsiRoundPlan {
                        charge_idx: 1,
                        pitch_rad: 1.0,
                        fire_delay_s: 0.0,
                        flight_time_s: 18.5,
                    },
                    MrsiRoundPlan {
                        charge_idx: 2,
                        pitch_rad: 0.25,
                        fire_delay_s: 9.25,
                        flight_time_s: 9.25,
                    },
                ],
                salvo_first_impact_s: 18.5,
                salvo_last_impact_s: 19.0,
            }),
            "000211000000070100013f0000003f800000419400004375400041080000408800003fa000000140691000000000004057000000000000c075e0000000000002013f8000000000000041940000023e80000041140000411400004194000041980000",
        ),
        (
            "server_0x12_tactical_map_snapshot",
            ServerMessage::TacticalMapSnapshot(TacticalMapSnapshotMsg {
                server_tick: 2400,
                blips: vec![
                    MapBlip {
                        id: 7,
                        team: 1,
                        unit_kind: 2,
                        pos: [10.5, 64.0, -20.25],
                        yaw_rad: 0.5,
                        remaining_s: 0.0,
                    },
                    MapBlip {
                        id: 9,
                        team: 2,
                        unit_kind: 1,
                        pos: [450.0, 64.0, -780.5],
                        yaw_rad: -1.5,
                        remaining_s: 7.5,
                    },
                ],
                laser_spots: vec![LaserSpotBlip {
                    spotter_id: 101,
                    pos: [450.25, 65.5, -780.75],
                    remaining_s: 6.25,
                }],
            }),
            "000212000009600200000007010240250000000000004050000000000000c0344000000000003f00000000000000000000090201407c2000000000004050000000000000c088640000000000bfc0000040f000000100000065407c2400000000004050600000000000c08866000000000040c80000",
        ),
        (
            "server_0x13_projectile_update_batch",
            ServerMessage::ProjectileUpdateBatch(ProjectileUpdateBatchMsg {
                updates: vec![ProjectileUpdateEntry {
                    projectile_id: 99,
                    pos: [150.5, 180.25, -420.75],
                    vel: [25.0, -40.5, -95.25],
                    flight_phase: 2,
                }],
            }),
            "00021301000000634062d000000000004066880000000000c07a4c000000000041c80000c2220000c2be800002",
        ),
        (
            "server_0x14_backblast_event",
            ServerMessage::BackblastEvent(BackblastEventMsg {
                vehicle_id: 7,
                origin: [10.0, 66.5, -16.25],
                dir: [0.0, -0.25, 1.0],
                length_m: 18.0,
                half_angle_deg: 28.0,
                intensity: 1.0,
            }),
            "0002140000000740240000000000004050a00000000000c03040000000000000000000be8000003f8000004190000041e000003f800000",
        ),
        (
            "server_0x15_spot_feedback",
            ServerMessage::SpotFeedback(SpotFeedbackMsg {
                hit: true,
                cooldown_s: 5.0,
                target_id: Some(9),
                target_pos: Some([450.0, 65.5, -780.5]),
            }),
            "0002150140a00000010000000901407c2000000000004050600000000000c088640000000000",
        ),
        (
            "server_0x16_map_tile_chunk",
            ServerMessage::MapTileChunk(MapTileChunkMsg {
                tile_x: -2,
                tile_z: 3,
                revision: 5,
                step_blocks: 1,
                side_cells: 64,
                zlib_payload: vec![0x78, 0x9C, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01],
            }),
            "000216fffffffe000000030000000501400008789c030000000001",
        ),
        (
            "server_0x1B_blast_wave_event",
            ServerMessage::BlastWaveEvent(BlastWaveEventMsg {
                origin: [120.5, 64.0, -300.25],
                tnt_eq_kg: 11.5,
                dir: [0.0, 0.25, -1.0],
                directivity: 0.75,
                source_kind: BLAST_SOURCE_CANNON_MUZZLE,
                max_radius_m: 180.0,
                emitted_tick: 2400,
            }),
            "00021b405e2000000000004050000000000000c072c4000000000041380000000000003e800000bf8000003f400000014334000000000960",
        ),
    ];

    for (name, msg, expected_hex) in client_vectors {
        let bytes = encode_client(&msg).unwrap();
        assert_eq!(
            to_lower_hex(&bytes),
            expected_hex,
            "hex mismatch for {name}"
        );
        assert_eq!(decode_client(&bytes).unwrap(), msg);
    }
    for (name, msg, expected_hex) in server_vectors {
        let bytes = encode_server(&msg).unwrap();
        assert_eq!(
            to_lower_hex(&bytes),
            expected_hex,
            "hex mismatch for {name}"
        );
        assert_eq!(decode_server(&bytes).unwrap(), msg);
    }
}

#[test]
fn roundtrips_and_matches_golden_hex_for_radio_and_ew_messages() {
    let client_vectors: Vec<(&str, ClientMessage, &str)> = vec![
        (
            "client_0x15_radio_device_control",
            ClientMessage::RadioDeviceControl(RadioDeviceControlMsg {
                target: 1,
                vehicle_id: 7,
                power_on: true,
                freq_khz: 88_000,
                volume_01: 0.75,
                squelch_on: true,
                scan_request: false,
            }),
            "000215010000000701000157c03f4000000100",
        ),
        (
            "client_0x16_radio_ptt_state",
            ClientMessage::RadioPttState(RadioPttStateMsg { transmitting: true }),
            "00021601",
        ),
        (
            "client_0x17_ew_jammer_config",
            ClientMessage::EwJammerConfig(EwJammerConfigMsg {
                jammer_id: 42,
                active: true,
                jam_mode: 1,
                center_freq_khz: 88_000,
                bandwidth_khz: 500,
            }),
            "0002170000002a0101000157c001f4",
        ),
        (
            "client_0x18_ew_jammer_mount_action",
            ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
                action: 0,
                target_jammer_id: 9,
                vehicle_id: 7,
                eye_pos: [10.5, 64.0, -20.25],
                look_dir: [0.0, -0.25, -1.0],
            }),
            "00021800000000090000000740250000000000004050000000000000c03440000000000000000000be800000bf800000",
        ),
        (
            "client_0x19_radio_udp_auth_request",
            ClientMessage::RadioUdpAuthRequest(RadioUdpAuthRequestMsg {
                client_nonce: 0x1234_5678,
            }),
            "00021912345678",
        ),
    ];

    for (name, msg, expected_hex) in client_vectors {
        let bytes = encode_client(&msg).unwrap();
        assert!(bytes.len() <= MAX_SERVERBOUND_FRAME);
        assert_eq!(
            to_lower_hex(&bytes),
            expected_hex,
            "hex mismatch for {name}"
        );
        assert_eq!(decode_client(&bytes).unwrap(), msg);
        for len in 0..bytes.len() {
            assert!(
                decode_client(&bytes[..len]).is_err(),
                "truncated {name} len={len} should fail"
            );
        }
    }

    let server_vectors: Vec<(&str, ServerMessage, &str)> = vec![
        (
            "server_0x21_radio_udp_session",
            ServerMessage::RadioUdpSession(RadioUdpSessionMsg {
                udp_port: 25565,
                session_token: 0x0102_0304_0506_0708,
                sample_rate_hz: 16_000,
                frame_ms: 40,
            }),
            "00022163dd01020304050607083e8028",
        ),
        (
            "server_0x22_radio_state_sync",
            ServerMessage::RadioStateSync(RadioStateSyncMsg {
                handheld_present: true,
                handheld_power: true,
                handheld_freq_khz: 47_300,
                handheld_vol: 0.5,
                handheld_squelch: true,
                handheld_tx: false,
                handheld_scanning: false,
                nearby_vehicle_radios: vec![VehicleRadioVisual {
                    vehicle_id: 7,
                    power_on: true,
                    freq_khz: 88_000,
                    vol_01: 0.75,
                    scanning: true,
                }],
                active_peers_tx: vec![PeerRadioVisual {
                    entity_id: 101,
                    radio_held: true,
                    radio_power: true,
                    handheld_vol_u8: 200,
                    tx_active: true,
                    jammer_held: false,
                }],
            }),
            "00022201010000b8c43f000000010000010000000701000157c03f4000000101000000650101c80100",
        ),
        (
            "server_0x23_radio_spectrum_snapshot",
            ServerMessage::RadioSpectrumSnapshot(RadioSpectrumSnapshotMsg {
                device_kind: 1,
                signal_q: 0.75,
                detune_01: 0.125,
                jammer_01: 0.25,
                rx_kind: 1,
                peaks: vec![SpectrumPeak {
                    freq_khz: 88_000,
                    strength_u8: 220,
                    kind: 1,
                }],
                jammed_bands: vec![JammedBand {
                    center_khz: 88_000,
                    half_bw_khz: 500,
                    intensity_u8: 180,
                }],
            }),
            "000223013f4000003e0000003e8000000101000157c0dc0101000157c001f4b4",
        ),
        (
            "server_0x24_radio_scan_result",
            ServerMessage::RadioScanResult(RadioScanResultMsg {
                target: 0,
                state: 1,
                current_freq_khz: 88_000,
            }),
            "0002240001000157c0",
        ),
        (
            "server_0x25_ew_jammer_radio_sync",
            ServerMessage::EwJammerRadioSync(EwJammerRadioSyncMsg {
                jammers: vec![EwJammerEntry {
                    jammer_id: 3,
                    owner_entity_id: 101,
                    team_id: 1,
                    placement_mode: 2,
                    active: true,
                    jam_mode: 1,
                    center_freq_khz: 88_000,
                    half_bw_khz: 500,
                    pos: [10.5, 64.0, -20.25],
                    yaw_rad: 0.5,
                    attach_vehicle_id: 7,
                    attach_bone: "cab".into(),
                    attach_local_pos: [0.0, 1.5, -0.5],
                    attach_local_normal: [0.0, 1.0, 0.0],
                    radius_m: 350.0,
                    battery_ratio: -1.0,
                    hp_ratio: 0.75,
                    just_destroyed: false,
                }],
            }),
            "00022501000000030000006501020101000157c001f440250000000000004050000000000000c0344000000000003f000000000000070003636162000000003fc00000bf000000000000003f8000000000000043af0000bf8000003f40000000",
        ),
    ];

    for (name, msg, expected_hex) in server_vectors {
        let bytes = encode_server(&msg).unwrap();
        assert!(bytes.len() <= MAX_CLIENTBOUND_FRAME);
        assert_eq!(
            to_lower_hex(&bytes),
            expected_hex,
            "hex mismatch for {name}"
        );
        assert_eq!(decode_server(&bytes).unwrap(), msg);
        for len in 0..bytes.len() {
            assert!(
                decode_server(&bytes[..len]).is_err(),
                "truncated {name} len={len} should fail"
            );
        }
    }

    // Additional boundary round-trips (empty lists, battery_ratio in 0..=1, min/max freq & bw, 64B attach_bone)
    let boundary_client = [
        ClientMessage::RadioDeviceControl(RadioDeviceControlMsg {
            target: 0,
            vehicle_id: 0,
            power_on: false,
            freq_khz: RADIO_FREQ_MIN_KHZ,
            volume_01: 0.0,
            squelch_on: false,
            scan_request: true,
        }),
        ClientMessage::RadioDeviceControl(RadioDeviceControlMsg {
            target: 1,
            vehicle_id: u32::MAX,
            power_on: true,
            freq_khz: RADIO_FREQ_MAX_KHZ,
            volume_01: 1.0,
            squelch_on: true,
            scan_request: false,
        }),
        ClientMessage::EwJammerConfig(EwJammerConfigMsg {
            jammer_id: 0,
            active: false,
            jam_mode: 2,
            center_freq_khz: RADIO_FREQ_MAX_KHZ,
            bandwidth_khz: 24_000,
        }),
    ];
    for msg in boundary_client {
        let bytes = encode_client(&msg).unwrap();
        assert_eq!(decode_client(&bytes).unwrap(), msg);
    }

    let boundary_server = [
        ServerMessage::RadioStateSync(RadioStateSyncMsg {
            handheld_present: false,
            handheld_power: false,
            handheld_freq_khz: RADIO_FREQ_MIN_KHZ,
            handheld_vol: 0.0,
            handheld_squelch: false,
            handheld_tx: false,
            handheld_scanning: false,
            nearby_vehicle_radios: Vec::new(),
            active_peers_tx: Vec::new(),
        }),
        ServerMessage::RadioSpectrumSnapshot(RadioSpectrumSnapshotMsg {
            device_kind: 0,
            signal_q: 0.0,
            detune_01: 1.0,
            jammer_01: 1.0,
            rx_kind: 0,
            peaks: Vec::new(),
            jammed_bands: Vec::new(),
        }),
        ServerMessage::EwJammerRadioSync(EwJammerRadioSyncMsg {
            jammers: vec![EwJammerEntry {
                jammer_id: 1,
                owner_entity_id: 2,
                team_id: 0,
                placement_mode: 0,
                active: false,
                jam_mode: 0,
                center_freq_khz: RADIO_FREQ_MIN_KHZ,
                half_bw_khz: 24_000,
                pos: [0.0; 3],
                yaw_rad: 0.0,
                attach_vehicle_id: 0,
                attach_bone: "b".repeat(64),
                attach_local_pos: [0.0; 3],
                attach_local_normal: [0.0, 1.0, 0.0],
                radius_m: 0.0,
                battery_ratio: 0.5,
                hp_ratio: 1.0,
                just_destroyed: true,
            }],
        }),
        ServerMessage::EwJammerRadioSync(EwJammerRadioSyncMsg {
            jammers: Vec::new(),
        }),
    ];
    for msg in boundary_server {
        let bytes = encode_server(&msg).unwrap();
        assert_eq!(decode_server(&bytes).unwrap(), msg);
    }
}

#[test]
fn validates_radio_ew_bounds_tags_floats_caps_and_reserved_uav_gaps() {
    // 1. Remaining unallocated discriminant slots MUST return UnknownDiscriminant
    for gap in 0x1A_u8..=0x1F_u8 {
        assert_eq!(
            decode_client(&[0x00, 0x02, gap]),
            Err(ProtocolError::UnknownDiscriminant(gap))
        );
    }
    // BenchSnapshot and MedicalHoldSync are allocated and require their payloads.
    for allocated in [0x27_u8, 0x2D] {
        assert_eq!(
            decode_server(&[0x00, 0x02, allocated]),
            Err(ProtocolError::UnexpectedEof)
        );
    }
    for gap in [0x2E_u8, 0x2F] {
        assert_eq!(
            decode_server(&[0x00, 0x02, gap]),
            Err(ProtocolError::UnknownDiscriminant(gap))
        );
    }

    // 2. RadioDeviceControl (0x15): target, freq_khz, volume_01 (NaN, Inf, <0, >1)
    let base_ctrl = RadioDeviceControlMsg {
        target: 0,
        vehicle_id: 0,
        power_on: true,
        freq_khz: 88_000,
        volume_01: 0.5,
        squelch_on: true,
        scan_request: false,
    };
    let mut m = base_ctrl;
    m.target = 2;
    assert_eq!(
        encode_client(&ClientMessage::RadioDeviceControl(m)),
        Err(ProtocolError::InvalidTag {
            field: "target",
            value: 2
        })
    );
    for bad_freq in [29_999_u32, 108_001_u32] {
        let mut m = base_ctrl;
        m.freq_khz = bad_freq;
        assert_eq!(
            encode_client(&ClientMessage::RadioDeviceControl(m)),
            Err(ProtocolError::OutOfRange { field: "freq_khz" })
        );
    }
    for bad_nan in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut m = base_ctrl;
        m.volume_01 = bad_nan;
        assert_eq!(
            encode_client(&ClientMessage::RadioDeviceControl(m)),
            Err(ProtocolError::NonFiniteFloat { field: "volume_01" })
        );
    }
    for bad_vol in [-0.01_f32, 1.01_f32] {
        let mut m = base_ctrl;
        m.volume_01 = bad_vol;
        assert_eq!(
            encode_client(&ClientMessage::RadioDeviceControl(m)),
            Err(ProtocolError::OutOfRange { field: "volume_01" })
        );
    }
    // Raw wire validation for 0x15 decode
    let valid_ctrl = encode_client(&ClientMessage::RadioDeviceControl(base_ctrl)).unwrap();
    let mut raw = valid_ctrl.clone();
    raw[3] = 2;
    assert_eq!(
        decode_client(&raw),
        Err(ProtocolError::InvalidTag {
            field: "target",
            value: 2
        })
    );
    let mut raw = valid_ctrl.clone();
    raw[9..13].copy_from_slice(&29_999_u32.to_be_bytes());
    assert_eq!(
        decode_client(&raw),
        Err(ProtocolError::OutOfRange { field: "freq_khz" })
    );
    let mut raw = valid_ctrl.clone();
    raw[9..13].copy_from_slice(&108_001_u32.to_be_bytes());
    assert_eq!(
        decode_client(&raw),
        Err(ProtocolError::OutOfRange { field: "freq_khz" })
    );
    let mut raw = valid_ctrl.clone();
    raw[13..17].copy_from_slice(&f32::NAN.to_be_bytes());
    assert_eq!(
        decode_client(&raw),
        Err(ProtocolError::NonFiniteFloat { field: "volume_01" })
    );
    let mut raw = valid_ctrl;
    raw[13..17].copy_from_slice(&1.05_f32.to_be_bytes());
    assert_eq!(
        decode_client(&raw),
        Err(ProtocolError::OutOfRange { field: "volume_01" })
    );

    // 3. RadioPttState (0x16): invalid bool tag
    assert_eq!(
        decode_client(&[0x00, 0x02, 0x16, 0x02]),
        Err(ProtocolError::InvalidTag {
            field: "transmitting",
            value: 0x02
        })
    );

    // 4. EwJammerConfig (0x17): jam_mode, center_freq_khz, bandwidth_khz
    let base_cfg = EwJammerConfigMsg {
        jammer_id: 0,
        active: true,
        jam_mode: 1,
        center_freq_khz: 88_000,
        bandwidth_khz: 500,
    };
    let mut m = base_cfg;
    m.jam_mode = 3;
    assert_eq!(
        encode_client(&ClientMessage::EwJammerConfig(m)),
        Err(ProtocolError::InvalidTag {
            field: "jam_mode",
            value: 3
        })
    );
    let mut m = base_cfg;
    m.center_freq_khz = 29_999;
    assert_eq!(
        encode_client(&ClientMessage::EwJammerConfig(m)),
        Err(ProtocolError::OutOfRange {
            field: "center_freq_khz"
        })
    );
    let mut m = base_cfg;
    m.bandwidth_khz = 24_001;
    assert_eq!(
        encode_client(&ClientMessage::EwJammerConfig(m)),
        Err(ProtocolError::OutOfRange {
            field: "bandwidth_khz"
        })
    );
    let mut raw_cfg = encode_client(&ClientMessage::EwJammerConfig(base_cfg)).unwrap();
    raw_cfg[13..15].copy_from_slice(&24_001_u16.to_be_bytes());
    assert_eq!(
        decode_client(&raw_cfg),
        Err(ProtocolError::OutOfRange {
            field: "bandwidth_khz"
        })
    );

    // 5. EwJammerMountAction (0x18): action > 3, NaN eye_pos / look_dir
    let base_act = EwJammerMountActionMsg {
        action: 0,
        target_jammer_id: 0,
        vehicle_id: 1,
        eye_pos: [0.0; 3],
        look_dir: [0.0, 0.0, -1.0],
    };
    let mut m = base_act;
    m.action = 4;
    assert_eq!(
        encode_client(&ClientMessage::EwJammerMountAction(m)),
        Err(ProtocolError::InvalidTag {
            field: "action",
            value: 4
        })
    );
    let mut m = base_act;
    m.eye_pos = [f64::NAN, 0.0, 0.0];
    assert_eq!(
        encode_client(&ClientMessage::EwJammerMountAction(m)),
        Err(ProtocolError::NonFiniteFloat { field: "eye_pos" })
    );
    let mut m = base_act;
    m.look_dir = [0.0, f32::INFINITY, 0.0];
    assert_eq!(
        encode_client(&ClientMessage::EwJammerMountAction(m)),
        Err(ProtocolError::NonFiniteFloat { field: "look_dir" })
    );

    // 6. RadioUdpSession (0x21): sample_rate_hz == 0, frame_ms == 0
    assert_eq!(
        encode_server(&ServerMessage::RadioUdpSession(RadioUdpSessionMsg {
            udp_port: 25565,
            session_token: 1,
            sample_rate_hz: 0,
            frame_ms: 40,
        })),
        Err(ProtocolError::OutOfRange {
            field: "sample_rate_hz"
        })
    );
    assert_eq!(
        encode_server(&ServerMessage::RadioUdpSession(RadioUdpSessionMsg {
            udp_port: 25565,
            session_token: 1,
            sample_rate_hz: 16_000,
            frame_ms: 0,
        })),
        Err(ProtocolError::OutOfRange { field: "frame_ms" })
    );
    let mut raw_sess = encode_server(&ServerMessage::RadioUdpSession(RadioUdpSessionMsg {
        udp_port: 25565,
        session_token: 1,
        sample_rate_hz: 16_000,
        frame_ms: 40,
    }))
    .unwrap();
    raw_sess[15] = 0;
    assert_eq!(
        decode_server(&raw_sess),
        Err(ProtocolError::OutOfRange { field: "frame_ms" })
    );

    // 7. RadioStateSync (0x22): freq/vol bounds + list caps (17 vehicle radios, 33 peers)
    let base_sync = RadioStateSyncMsg {
        handheld_present: true,
        handheld_power: true,
        handheld_freq_khz: 88_000,
        handheld_vol: 0.5,
        handheld_squelch: false,
        handheld_tx: false,
        handheld_scanning: false,
        nearby_vehicle_radios: Vec::new(),
        active_peers_tx: Vec::new(),
    };
    let mut s = base_sync.clone();
    s.handheld_freq_khz = 108_001;
    assert_eq!(
        encode_server(&ServerMessage::RadioStateSync(s)),
        Err(ProtocolError::OutOfRange {
            field: "handheld_freq_khz"
        })
    );
    let mut s = base_sync.clone();
    s.handheld_vol = 1.1;
    assert_eq!(
        encode_server(&ServerMessage::RadioStateSync(s)),
        Err(ProtocolError::OutOfRange {
            field: "handheld_vol"
        })
    );
    let mut s = base_sync.clone();
    s.nearby_vehicle_radios = vec![
        VehicleRadioVisual {
            vehicle_id: 1,
            power_on: true,
            freq_khz: 88_000,
            vol_01: 0.5,
            scanning: false,
        };
        MAX_NEARBY_VEHICLE_RADIOS + 1
    ];
    assert!(matches!(
        encode_server(&ServerMessage::RadioStateSync(s)),
        Err(ProtocolError::LimitExceeded {
            field: "nearby_vehicle_radios",
            ..
        })
    ));
    let mut s = base_sync;
    s.active_peers_tx = vec![
        PeerRadioVisual {
            entity_id: 1,
            radio_held: true,
            radio_power: true,
            handheld_vol_u8: 128,
            tx_active: false,
            jammer_held: false,
        };
        MAX_PEER_RADIO_VISUALS + 1
    ];
    assert!(matches!(
        encode_server(&ServerMessage::RadioStateSync(s)),
        Err(ProtocolError::LimitExceeded {
            field: "active_peers_tx",
            ..
        })
    ));

    // 8. RadioSpectrumSnapshot (0x23): tags, [0,1] floats, peaks.len() == 17, jammed_bands.len() == 9, peak/band limits
    let base_spec = RadioSpectrumSnapshotMsg {
        device_kind: 1,
        signal_q: 0.5,
        detune_01: 0.0,
        jammer_01: 0.0,
        rx_kind: 1,
        peaks: Vec::new(),
        jammed_bands: Vec::new(),
    };
    let mut s = base_spec.clone();
    s.device_kind = 3;
    assert_eq!(
        encode_server(&ServerMessage::RadioSpectrumSnapshot(s)),
        Err(ProtocolError::InvalidTag {
            field: "device_kind",
            value: 3
        })
    );
    let mut s = base_spec.clone();
    s.rx_kind = 3;
    assert_eq!(
        encode_server(&ServerMessage::RadioSpectrumSnapshot(s)),
        Err(ProtocolError::InvalidTag {
            field: "rx_kind",
            value: 3
        })
    );
    let mut s = base_spec.clone();
    s.signal_q = f32::NAN;
    assert_eq!(
        encode_server(&ServerMessage::RadioSpectrumSnapshot(s)),
        Err(ProtocolError::NonFiniteFloat { field: "signal_q" })
    );
    let mut s = base_spec.clone();
    s.jammer_01 = 1.01;
    assert_eq!(
        encode_server(&ServerMessage::RadioSpectrumSnapshot(s)),
        Err(ProtocolError::OutOfRange { field: "jammer_01" })
    );
    let mut s = base_spec.clone();
    s.peaks = vec![
        SpectrumPeak {
            freq_khz: 88_000,
            strength_u8: 100,
            kind: 1,
        };
        MAX_SPECTRUM_PEAKS + 1
    ];
    assert!(matches!(
        encode_server(&ServerMessage::RadioSpectrumSnapshot(s)),
        Err(ProtocolError::LimitExceeded { field: "peaks", .. })
    ));
    let mut raw_over_peaks =
        encode_server(&ServerMessage::RadioSpectrumSnapshot(base_spec.clone())).unwrap();
    // tail bytes: peaks_len(1) + jammed_bands_len(1) -> peaks_len is len - 2
    let peaks_off = raw_over_peaks.len() - 2;
    raw_over_peaks[peaks_off] = (MAX_SPECTRUM_PEAKS as u8) + 1;
    assert!(matches!(
        decode_server(&raw_over_peaks),
        Err(ProtocolError::LimitExceeded { field: "peaks", .. })
    ));
    let mut s = base_spec.clone();
    s.peaks = vec![SpectrumPeak {
        freq_khz: 29_999,
        strength_u8: 100,
        kind: 1,
    }];
    assert_eq!(
        encode_server(&ServerMessage::RadioSpectrumSnapshot(s)),
        Err(ProtocolError::OutOfRange { field: "freq_khz" })
    );
    let mut s = base_spec.clone();
    s.peaks = vec![SpectrumPeak {
        freq_khz: 88_000,
        strength_u8: 100,
        kind: 3,
    }];
    assert_eq!(
        encode_server(&ServerMessage::RadioSpectrumSnapshot(s)),
        Err(ProtocolError::InvalidTag {
            field: "kind",
            value: 3
        })
    );
    let mut s = base_spec.clone();
    s.jammed_bands = vec![
        JammedBand {
            center_khz: 88_000,
            half_bw_khz: 500,
            intensity_u8: 200,
        };
        MAX_JAMMED_BANDS + 1
    ];
    assert!(matches!(
        encode_server(&ServerMessage::RadioSpectrumSnapshot(s)),
        Err(ProtocolError::LimitExceeded {
            field: "jammed_bands",
            ..
        })
    ));
    let mut s = base_spec;
    s.jammed_bands = vec![JammedBand {
        center_khz: 88_000,
        half_bw_khz: 24_001,
        intensity_u8: 200,
    }];
    assert_eq!(
        encode_server(&ServerMessage::RadioSpectrumSnapshot(s)),
        Err(ProtocolError::OutOfRange {
            field: "half_bw_khz"
        })
    );

    // 9. RadioScanResult (0x24): target > 1, state > 2, freq out of range
    assert_eq!(
        encode_server(&ServerMessage::RadioScanResult(RadioScanResultMsg {
            target: 2,
            state: 0,
            current_freq_khz: 88_000,
        })),
        Err(ProtocolError::InvalidTag {
            field: "target",
            value: 2
        })
    );
    assert_eq!(
        encode_server(&ServerMessage::RadioScanResult(RadioScanResultMsg {
            target: 0,
            state: 3,
            current_freq_khz: 88_000,
        })),
        Err(ProtocolError::InvalidTag {
            field: "state",
            value: 3
        })
    );
    assert_eq!(
        encode_server(&ServerMessage::RadioScanResult(RadioScanResultMsg {
            target: 0,
            state: 0,
            current_freq_khz: 108_001,
        })),
        Err(ProtocolError::OutOfRange {
            field: "current_freq_khz"
        })
    );

    // 10. EwJammerRadioSync (0x25): list cap (33), attach_bone > 64, tags, half_bw, radius, battery_ratio, hp_ratio
    let valid_jammer = EwJammerEntry {
        jammer_id: 1,
        owner_entity_id: 2,
        team_id: 1,
        placement_mode: 2,
        active: true,
        jam_mode: 1,
        center_freq_khz: 88_000,
        half_bw_khz: 500,
        pos: [0.0; 3],
        yaw_rad: 0.0,
        attach_vehicle_id: 7,
        attach_bone: "cab".into(),
        attach_local_pos: [0.0; 3],
        attach_local_normal: [0.0, 1.0, 0.0],
        radius_m: 350.0,
        battery_ratio: -1.0,
        hp_ratio: 1.0,
        just_destroyed: false,
    };
    assert!(matches!(
        encode_server(&ServerMessage::EwJammerRadioSync(EwJammerRadioSyncMsg {
            jammers: vec![valid_jammer.clone(); MAX_RADIO_JAMMERS + 1],
        })),
        Err(ProtocolError::LimitExceeded {
            field: "jammers",
            ..
        })
    ));
    assert!(matches!(
        decode_server(&[0x00, 0x02, 0x25, (MAX_RADIO_JAMMERS as u8) + 1]),
        Err(ProtocolError::LimitExceeded {
            field: "jammers",
            ..
        })
    ));
    let mut j = valid_jammer.clone();
    j.attach_bone = "x".repeat(65);
    assert!(matches!(
        encode_server(&ServerMessage::EwJammerRadioSync(EwJammerRadioSyncMsg {
            jammers: vec![j],
        })),
        Err(ProtocolError::LimitExceeded {
            field: "attach_bone",
            ..
        })
    ));
    let mut j = valid_jammer.clone();
    j.placement_mode = 3;
    assert_eq!(
        encode_server(&ServerMessage::EwJammerRadioSync(EwJammerRadioSyncMsg {
            jammers: vec![j],
        })),
        Err(ProtocolError::InvalidTag {
            field: "placement_mode",
            value: 3
        })
    );
    let mut j = valid_jammer.clone();
    j.radius_m = -0.1;
    assert_eq!(
        encode_server(&ServerMessage::EwJammerRadioSync(EwJammerRadioSyncMsg {
            jammers: vec![j],
        })),
        Err(ProtocolError::OutOfRange { field: "radius_m" })
    );
    let mut j = valid_jammer.clone();
    j.battery_ratio = 1.01;
    assert_eq!(
        encode_server(&ServerMessage::EwJammerRadioSync(EwJammerRadioSyncMsg {
            jammers: vec![j],
        })),
        Err(ProtocolError::OutOfRange {
            field: "battery_ratio"
        })
    );
    let mut j = valid_jammer.clone();
    j.battery_ratio = f32::NAN;
    assert_eq!(
        encode_server(&ServerMessage::EwJammerRadioSync(EwJammerRadioSyncMsg {
            jammers: vec![j],
        })),
        Err(ProtocolError::NonFiniteFloat {
            field: "battery_ratio"
        })
    );
    let mut j = valid_jammer;
    j.hp_ratio = -0.05;
    assert_eq!(
        encode_server(&ServerMessage::EwJammerRadioSync(EwJammerRadioSyncMsg {
            jammers: vec![j],
        })),
        Err(ProtocolError::OutOfRange { field: "hp_ratio" })
    );
}

#[test]
fn projectile_impact_and_vehicle_hit_decal_v2_roundtrip_and_reject_invalid_fields() {
    let impact = ServerMessage::ProjectileImpact(ProjectileImpactMsg {
        projectile_id: 707,
        pos: [12.5, -60.0, -140.25],
        normal: [0.0, 1.0, 0.0],
        kind: ImpactKind::TerrainBlast,
        hit_vehicle_id: None,
        in_dir: [0.0, -0.7, -0.714],
        caliber_mm: 155.0,
        tnt_eq_kg: 11.3,
    });
    let impact_bytes = encode_server(&impact).expect("0x05 encodes");
    assert_eq!(decode_server(&impact_bytes).expect("0x05 decodes"), impact);
    for len in 0..impact_bytes.len() {
        assert!(decode_server(&impact_bytes[..len]).is_err());
    }

    let decal = ServerMessage::VehicleHitDecal(VehicleHitDecalMsg {
        vehicle_id: 14,
        parent_bone: "turret".into(),
        local_pos: [0.5, 1.2, -0.8],
        local_normal: [0.0, 0.3, -0.95],
        caliber_mm: 120.0,
        kind: ImpactKind::Ricochet,
        local_dir: [0.2, -0.1, -0.97],
        shell_style: SHELL_STYLE_HEAT,
    });
    let decal_bytes = encode_server(&decal).expect("0x0F encodes");
    assert_eq!(decode_server(&decal_bytes).expect("0x0F decodes"), decal);

    // Reject negative caliber/tnt, NaN in_dir/local_dir, and out-of-range shell_style.
    let bad_impacts = [
        ProjectileImpactMsg {
            projectile_id: 1,
            pos: [0.0; 3],
            normal: [0.0, 1.0, 0.0],
            kind: ImpactKind::TerrainBlast,
            hit_vehicle_id: None,
            in_dir: [f32::NAN, -1.0, 0.0],
            caliber_mm: 155.0,
            tnt_eq_kg: 11.3,
        },
        ProjectileImpactMsg {
            projectile_id: 1,
            pos: [0.0; 3],
            normal: [0.0, 1.0, 0.0],
            kind: ImpactKind::TerrainBlast,
            hit_vehicle_id: None,
            in_dir: [0.0, -1.0, 0.0],
            caliber_mm: -1.0,
            tnt_eq_kg: 11.3,
        },
        ProjectileImpactMsg {
            projectile_id: 1,
            pos: [0.0; 3],
            normal: [0.0, 1.0, 0.0],
            kind: ImpactKind::TerrainBlast,
            hit_vehicle_id: None,
            in_dir: [0.0, -1.0, 0.0],
            caliber_mm: 155.0,
            tnt_eq_kg: -0.5,
        },
    ];
    for bad in bad_impacts {
        assert!(encode_server(&ServerMessage::ProjectileImpact(bad)).is_err());
    }

    let bad_decals = [
        VehicleHitDecalMsg {
            vehicle_id: 1,
            parent_bone: "hull".into(),
            local_pos: [0.0; 3],
            local_normal: [0.0, 1.0, 0.0],
            caliber_mm: 120.0,
            kind: ImpactKind::Ricochet,
            local_dir: [f32::INFINITY, 0.0, -1.0],
            shell_style: SHELL_STYLE_KINETIC_AP,
        },
        VehicleHitDecalMsg {
            vehicle_id: 1,
            parent_bone: "hull".into(),
            local_pos: [0.0; 3],
            local_normal: [0.0, 1.0, 0.0],
            caliber_mm: 120.0,
            kind: ImpactKind::Ricochet,
            local_dir: [0.0, 0.0, -1.0],
            shell_style: 4,
        },
    ];
    for bad in bad_decals {
        assert!(encode_server(&ServerMessage::VehicleHitDecal(bad)).is_err());
    }

    // Raw mutated-wire decode rejections (verifies decoder-side bounds independently of encoder).
    let mut bad_impact_nan_dir = impact_bytes.clone();
    let dir_off = impact_bytes.len() - 20; // in_dir[0] (12 bytes) + caliber (4) + tnt (4)
    bad_impact_nan_dir[dir_off..dir_off + 4].copy_from_slice(&f32::NAN.to_be_bytes());
    assert!(decode_server(&bad_impact_nan_dir).is_err());

    let mut bad_impact_neg_cal = impact_bytes.clone();
    let cal_off = impact_bytes.len() - 8;
    bad_impact_neg_cal[cal_off..cal_off + 4].copy_from_slice(&(-1.0_f32).to_be_bytes());
    assert!(decode_server(&bad_impact_neg_cal).is_err());

    let mut bad_impact_neg_tnt = impact_bytes.clone();
    let tnt_off = impact_bytes.len() - 4;
    bad_impact_neg_tnt[tnt_off..tnt_off + 4].copy_from_slice(&(-0.5_f32).to_be_bytes());
    assert!(decode_server(&bad_impact_neg_tnt).is_err());

    let mut bad_decal_inf_dir = decal_bytes.clone();
    let ddir_off = decal_bytes.len() - 13; // local_dir (12 bytes) + shell_style (1 byte)
    bad_decal_inf_dir[ddir_off..ddir_off + 4].copy_from_slice(&f32::INFINITY.to_be_bytes());
    assert!(decode_server(&bad_decal_inf_dir).is_err());

    let mut bad_decal_style = decal_bytes.clone();
    let last = bad_decal_style.len() - 1;
    bad_decal_style[last] = 4;
    assert!(decode_server(&bad_decal_style).is_err());

    // Cross-language golden hex vectors mirrored verbatim in Sector0CodecTest.java.
    let golden_impact = ServerMessage::ProjectileImpact(ProjectileImpactMsg {
        projectile_id: 707,
        pos: [12.5, -60.0, -140.25],
        normal: [0.0, 1.0, 0.0],
        kind: ImpactKind::TerrainBlast,
        hit_vehicle_id: None,
        in_dir: [0.0, -0.5, -0.8660254],
        caliber_mm: 155.0,
        tnt_eq_kg: 11.25,
    });
    let golden_impact_hex = "000205000002c34029000000000000c04e000000000000c061880000000000000000003f80000000000000050000000000bf000000bf5db3d7431b000041340000";
    let golden_impact_bytes = encode_server(&golden_impact).unwrap();
    assert_eq!(
        to_lower_hex(&golden_impact_bytes),
        golden_impact_hex,
        "0x05 golden hex parity"
    );
    assert_eq!(decode_server(&golden_impact_bytes).unwrap(), golden_impact);

    let golden_decal = ServerMessage::VehicleHitDecal(VehicleHitDecalMsg {
        vehicle_id: 14,
        parent_bone: "turret".into(),
        local_pos: [0.5, 1.25, -0.75],
        local_normal: [0.0, 0.5, -0.8660254],
        caliber_mm: 120.0,
        kind: ImpactKind::Ricochet,
        local_dir: [0.25, -0.125, -0.9609375],
        shell_style: SHELL_STYLE_HEAT,
    });
    let golden_decal_hex = "00020f0000000e00067475727265743f0000003fa00000bf400000000000003f000000bf5db3d742f00000013e800000be000000bf76000001";
    let golden_decal_bytes = encode_server(&golden_decal).unwrap();
    assert_eq!(
        to_lower_hex(&golden_decal_bytes),
        golden_decal_hex,
        "0x0F golden hex parity"
    );
    assert_eq!(decode_server(&golden_decal_bytes).unwrap(), golden_decal);
}

#[test]
fn roundtrips_all_firearms_and_stance_messages_0x30_to_0x37_with_golden_hex() {
    let client_cases = vec![
        ClientMessage::WeaponFireRequest(WeaponFireRequestMsg {
            shot_seq: 42,
            muzzle_world: [10.5, 65.25, -20.0],
            aim_dir: [0.0, 0.25, -1.0],
            ads_active: true,
            mounted: false,
            obstruction_q: 0x1A,
        }),
        ClientMessage::WeaponFireRequest(WeaponFireRequestMsg {
            shot_seq: u32::MAX,
            muzzle_world: [-512.75, -60.0, 1024.125],
            aim_dir: [0.5, -0.5, 0.707],
            ads_active: false,
            mounted: true,
            obstruction_q: 255,
        }),
        ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
            action: 0,
            preferred_mag_slot: -1,
        }),
        ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
            action: 6,
            preferred_mag_slot: 12,
        }),
        ClientMessage::WeaponAttachSwapRequest(WeaponAttachSwapRequestMsg {
            weapon_slot: 0,
            slot_kind: 4,
            target_inv_slot: -1,
        }),
        ClientMessage::WeaponAttachSwapRequest(WeaponAttachSwapRequestMsg {
            weapon_slot: 8,
            slot_kind: 0,
            target_inv_slot: 24,
        }),
        ClientMessage::MagPackAction(MagPackActionMsg {
            op: 3,
            mag_slot: 5,
            box_slot: 12,
        }),
        ClientMessage::MagPackAction(MagPackActionMsg {
            op: 4,
            mag_slot: 0,
            box_slot: 35,
        }),
        ClientMessage::PlayerStanceRequest(PlayerStanceRequestMsg {
            target_stance: 2,
            from_sprint: true,
        }),
        ClientMessage::PlayerStanceRequest(PlayerStanceRequestMsg {
            target_stance: 0,
            from_sprint: false,
        }),
        ClientMessage::WeaponObstructionSync(WeaponObstructionSyncMsg {
            obstruction_q: 180,
            ads_01_q: 255,
            tactical_flags: 0x0B,
        }),
    ];

    for msg in client_cases {
        let bytes = encode_client(&msg).expect("encode_client firearms msg");
        assert!(bytes.len() <= MAX_SERVERBOUND_FRAME);
        assert_eq!(
            decode_client(&bytes).expect("decode_client firearms msg"),
            msg
        );
        for len in 0..bytes.len() {
            assert!(
                decode_client(&bytes[..len]).is_err(),
                "truncated firearms client frame len={len} should fail"
            );
        }
        let mut trailing = bytes.clone();
        trailing.push(0x00);
        assert_eq!(
            decode_client(&trailing),
            Err(ProtocolError::TrailingBytes(1))
        );
    }

    let max_rounds: Vec<u8> = (0..MAX_MAG_ROUNDS as u8)
        .map(|i| if i % 2 == 0 { 1 } else { 0xFF })
        .collect();
    let server_cases = vec![
        ServerMessage::WeaponStateSync(WeaponStateSyncMsg {
            weapon_id: "ak12_2023".into(),
            chamber_ammo_id: 1,
            mag_id: "mag_ak12_30".into(),
            mag_count: 29,
            mag_cap: 30,
            fire_mode: 2,
            tactical_mode: 3,
            bolt_locked_open: false,
            heat_q: 48,
            reload_state: 1,
            reload_remaining_ms: 1250,
            equipped_attachments: [
                "1p87".into(),
                "dtk".into(),
                String::new(),
                "perst4".into(),
                "mag_ak12_30".into(),
            ],
            reject_reason: 0,
        }),
        ServerMessage::WeaponStateSync(WeaponStateSyncMsg {
            weapon_id: "m4a1_block2".into(),
            chamber_ammo_id: 0,
            mag_id: String::new(),
            mag_count: 60,
            mag_cap: 60,
            fire_mode: 0,
            tactical_mode: 0,
            bolt_locked_open: true,
            heat_q: 255,
            reload_state: 3,
            reload_remaining_ms: u16::MAX,
            equipped_attachments: [
                "acog_ta31".into(),
                "rc2_suppressor".into(),
                "tangodown_grip".into(),
                "peq15".into(),
                "mag_stanag_60".into(),
            ],
            reject_reason: 4,
        }),
        ServerMessage::WeaponShotBroadcast(WeaponShotBroadcastMsg {
            shooter_entity_id: 101,
            weapon_kind: 1,
            muzzle_kind: 2,
            ammo_id: 3,
            suppressed: true,
            muzzle_world: [12.5, 66.0, -40.25],
            velocity: [0.0, 12.5, -830.0],
            enclosure_q: 192,
        }),
        ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
            pos: [1.0, 2.0, -4.0],
            normal: [0.0, 1.0, 0.0],
            material_class: 3,
            ammo_id: 2,
            penetrated: true,
            exit_pos: Some([1.5, 2.0, -4.5]),
            break_block: false,
        }),
        ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
            pos: [14.25, 64.5, -88.0],
            normal: [-1.0, 0.0, 0.0],
            material_class: 5,
            ammo_id: 1,
            penetrated: false,
            exit_pos: None,
            break_block: true,
        }),
        ServerMessage::WeaponBulletBounce(WeaponBulletBounceMsg {
            pos: [22.0, 64.25, -55.5],
            normal: [0.0, 1.0, 0.0],
            new_vel: [120.5, 45.25, -480.0],
            material_class: 4,
            ammo_id: 2,
            bounce_index: 2,
        }),
        ServerMessage::MagPackSessionSync(MagPackSessionSyncMsg {
            active: true,
            mag_slot: 5,
            box_slot: 12,
            mag_id: "mag_pmag_30".into(),
            mag_cap: 30,
            mag_rounds: vec![1, 1, 2, 3],
            box_ammo_id: 2,
            box_count: 26,
            box_cap: 30,
            reject_reason: 0,
        }),
        ServerMessage::MagPackSessionSync(MagPackSessionSyncMsg {
            active: false,
            mag_slot: 0,
            box_slot: 0,
            mag_id: "mag_ak12_60".into(),
            mag_cap: 60,
            mag_rounds: max_rounds,
            box_ammo_id: 0,
            box_count: 0,
            box_cap: 30,
            reject_reason: 2,
        }),
        ServerMessage::PlayerStanceSync(PlayerStanceSyncMsg {
            entity_id: 202,
            stance: 2,
            transition_ms: 420,
            crawling: true,
        }),
        ServerMessage::PlayerWeaponVisualSync(PlayerWeaponVisualSyncMsg {
            entity_id: 101,
            weapon_id: "ak12_2023".into(),
            equipped_attachments: [
                "1p87".into(),
                "pbs_suppressor".into(),
                "rk1".into(),
                "perst4".into(),
                "mag_ak12_30".into(),
            ],
            tactical_flags: 0x09,
            obstruction_q: 96,
            ads_01_q: 240,
            heat_q: 64,
            bolt_locked_open: true,
        }),
        ServerMessage::WeaponHitFeedback(WeaponHitFeedbackMsg {
            target_entity_id: 303,
            body_zone: 1,
            penetrated_armor: true,
            target_downed: true,
        }),
    ];

    for msg in server_cases {
        let bytes = encode_server(&msg).expect("encode_server firearms msg");
        assert!(bytes.len() <= MAX_CLIENTBOUND_FRAME);
        assert_eq!(
            decode_server(&bytes).expect("decode_server firearms msg"),
            msg
        );
        for len in 0..bytes.len() {
            assert!(
                decode_server(&bytes[..len]).is_err(),
                "truncated firearms server frame len={len} should fail"
            );
        }
        let mut trailing = bytes.clone();
        trailing.push(0x00);
        assert_eq!(
            decode_server(&trailing),
            Err(ProtocolError::TrailingBytes(1))
        );
    }

    // Golden hex vectors mirrored verbatim in Sector0CodecTest.java.
    let golden_fire = ClientMessage::WeaponFireRequest(WeaponFireRequestMsg {
        shot_seq: 42,
        muzzle_world: [10.5, 65.25, -20.0],
        aim_dir: [0.0, 0.25, -1.0],
        ads_active: true,
        mounted: false,
        obstruction_q: 0x1A,
    });
    let golden_fire_hex = "0002300000002a40250000000000004050500000000000c034000000000000000000003e800000bf80000001001a";
    let golden_fire_bytes = encode_client(&golden_fire).unwrap();
    assert_eq!(to_lower_hex(&golden_fire_bytes), golden_fire_hex);
    assert_eq!(decode_client(&golden_fire_bytes).unwrap(), golden_fire);

    let golden_action = ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
        action: 0,
        preferred_mag_slot: -1,
    });
    let golden_action_hex = "00023100ff";
    let golden_action_bytes = encode_client(&golden_action).unwrap();
    assert_eq!(to_lower_hex(&golden_action_bytes), golden_action_hex);
    assert_eq!(decode_client(&golden_action_bytes).unwrap(), golden_action);

    let golden_state = ServerMessage::WeaponStateSync(WeaponStateSyncMsg {
        weapon_id: "ak12_2023".into(),
        chamber_ammo_id: 1,
        mag_id: "mag_ak12_30".into(),
        mag_count: 29,
        mag_cap: 30,
        fire_mode: 2,
        tactical_mode: 3,
        bolt_locked_open: false,
        heat_q: 48,
        reload_state: 1,
        reload_remaining_ms: 1250,
        equipped_attachments: [
            "1p87".into(),
            "dtk".into(),
            String::new(),
            "perst4".into(),
            "mag_ak12_30".into(),
        ],
        reject_reason: 0,
    });
    let golden_state_hex = "0002300009616b31325f3230323301000b6d61675f616b31325f33301d1e020300300104e2000431703837000364746b00000006706572737434000b6d61675f616b31325f333000";
    let golden_state_bytes = encode_server(&golden_state).unwrap();
    assert_eq!(to_lower_hex(&golden_state_bytes), golden_state_hex);
    assert_eq!(decode_server(&golden_state_bytes).unwrap(), golden_state);

    let golden_impact = ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
        pos: [1.0, 2.0, -4.0],
        normal: [0.0, 1.0, 0.0],
        material_class: 3,
        ammo_id: 2,
        penetrated: true,
        exit_pos: Some([1.5, 2.0, -4.5]),
        break_block: false,
    });
    let golden_impact_hex = "0002323ff00000000000004000000000000000c010000000000000000000003f80000000000000030201013ff80000000000004000000000000000c01200000000000000";
    let golden_impact_bytes = encode_server(&golden_impact).unwrap();
    assert_eq!(to_lower_hex(&golden_impact_bytes), golden_impact_hex);
    assert_eq!(decode_server(&golden_impact_bytes).unwrap(), golden_impact);

    let golden_mag_pack = ServerMessage::MagPackSessionSync(MagPackSessionSyncMsg {
        active: true,
        mag_slot: 5,
        box_slot: 12,
        mag_id: "mag_pmag_30".into(),
        mag_cap: 30,
        mag_rounds: vec![1, 1, 2, 3],
        box_ammo_id: 2,
        box_count: 26,
        box_cap: 30,
        reject_reason: 0,
    });
    let golden_mag_pack_hex = "00023401050c000b6d61675f706d61675f33301e0401010203021a1e00";
    let golden_mag_pack_bytes = encode_server(&golden_mag_pack).unwrap();
    assert_eq!(to_lower_hex(&golden_mag_pack_bytes), golden_mag_pack_hex);
    assert_eq!(
        decode_server(&golden_mag_pack_bytes).unwrap(),
        golden_mag_pack
    );
}

#[test]
fn rejects_malformed_firearms_and_stance_frames_0x30_to_0x37() {
    // Unknown discriminants beyond defined ranges remain rejected.
    assert_eq!(
        decode_client(&[0x00, 0x02, 0x38]),
        Err(ProtocolError::UnknownDiscriminant(0x38))
    );
    assert_eq!(
        decode_server(&[0x00, 0x02, 0x3F]),
        Err(ProtocolError::UnknownDiscriminant(0x3F))
    );

    // Cross-language golden hex vectors for Block 5 packets 0x37 / 0x3C / 0x3D / 0x3E
    let golden_gear_req = ClientMessage::GearActionRequest(GearActionRequestMsg {
        action_kind: GEAR_ACTION_SWAP_FRONT_PLATE,
        param_a: 12,
        param_b: 0,
        flags: 1,
    });
    let gear_req_bytes = encode_client(&golden_gear_req).unwrap();
    assert_eq!(to_lower_hex(&gear_req_bytes), "000237040c0001");
    assert_eq!(decode_client(&gear_req_bytes).unwrap(), golden_gear_req);
    assert!(
        encode_client(&ClientMessage::GearActionRequest(GearActionRequestMsg {
            action_kind: MAX_GEAR_ACTION_KIND + 1,
            param_a: 0,
            param_b: 0,
            flags: 0,
        }))
        .is_err()
    );

    let golden_gear_sync = ServerMessage::PlayerGearSync(PlayerGearSyncMsg {
        entity_id: 7,
        helmet_id: "helmet_6b47".to_owned(),
        helmet_dur_q: 200,
        vest_id: "vest_6b45".to_owned(),
        vest_dur_q: 240,
        front_plate_id: "plate_ceramic_4".to_owned(),
        front_plate_dur_q: 180,
        back_plate_id: String::new(),
        back_plate_dur_q: 0,
        backpack_id: "backpack_assault_small".to_owned(),
        gear_flags: GEAR_FLAG_NVG_ACTIVE,
        active_action_kind: GEAR_ACTION_NONE,
        active_action_progress_q: 0,
        total_gear_kg_q: 1450,
    });
    let gear_sync_bytes = encode_server(&golden_gear_sync).unwrap();
    assert_eq!(gear_sync_bytes[2], 0x3C);
    assert_eq!(decode_server(&gear_sync_bytes).unwrap(), golden_gear_sync);

    let golden_bp = ServerMessage::BackpackContentsSync(BackpackContentsSyncMsg {
        backpack_id: "backpack_assault_small".to_owned(),
        capacity: 12,
        open: true,
        total_weight_kg_q: 420,
        slots: vec![BackpackSlotEntry {
            slot_index: 0,
            item_id: "plate_steel_5".to_owned(),
            display_name: "BR5".to_owned(),
            count: 1,
            durability_q: 255,
        }],
    });
    let bp_bytes = encode_server(&golden_bp).unwrap();
    assert_eq!(bp_bytes[2], 0x3D);
    assert_eq!(decode_server(&bp_bytes).unwrap(), golden_bp);

    let golden_armor_imp = ServerMessage::ArmorImpactEvent(ArmorImpactEventMsg {
        target_entity_id: 42,
        body_zone: 0,
        outcome: ARMOR_IMPACT_RICOCHETED,
        material: 0,
        pos: [1.0, 65.5, -2.0],
        normal: [0.0, 1.0, 0.0],
    });
    let armor_imp_bytes = encode_server(&golden_armor_imp).unwrap();
    assert_eq!(
        to_lower_hex(&armor_imp_bytes),
        "00023e0000002a0002003ff00000000000004050600000000000c000000000000000000000003f80000000000000"
    );
    assert_eq!(decode_server(&armor_imp_bytes).unwrap(), golden_armor_imp);
    for trunc in 0..armor_imp_bytes.len() {
        assert!(decode_server(&armor_imp_bytes[..trunc]).is_err());
    }

    // Cross-language golden hex vector for Block 4 packet 0x3A PlayerVocalEventMsg
    let golden_vocal = ServerMessage::PlayerVocalEvent(PlayerVocalEventMsg {
        entity_id: 42,
        vocal_kind: VOCAL_EXERTION_BREATH,
        intensity_q: 200,
        pos: [12.5, 64.0, -3.25],
    });
    let golden_vocal_bytes = encode_server(&golden_vocal).unwrap();
    assert_eq!(
        to_lower_hex(&golden_vocal_bytes),
        "00023a0000002a05c840290000000000004050000000000000c00a000000000000"
    );
    assert_eq!(decode_server(&golden_vocal_bytes).unwrap(), golden_vocal);
    for trunc in 0..golden_vocal_bytes.len() {
        assert!(decode_server(&golden_vocal_bytes[..trunc]).is_err());
    }
    assert!(
        encode_server(&ServerMessage::PlayerVocalEvent(PlayerVocalEventMsg {
            entity_id: 42,
            vocal_kind: MAX_VOCAL_KIND + 1,
            intensity_q: 100,
            pos: [0.0, 64.0, 0.0],
        }))
        .is_err()
    );
    assert!(
        encode_server(&ServerMessage::PlayerVocalEvent(PlayerVocalEventMsg {
            entity_id: 42,
            vocal_kind: VOCAL_PAIN_BURN,
            intensity_q: 100,
            pos: [f64::NAN, 64.0, 0.0],
        }))
        .is_err()
    );

    // Cross-language golden hex vector for Block 3 packet 0x38 PlayerStaminaSyncMsg
    let golden_stamina = ServerMessage::PlayerStaminaSync(PlayerStaminaSyncMsg {
        leg_stamina_q: 192,
        arm_stamina_q: 128,
        jump_fatigue_q: 85,
        flags: STAMINA_FLAG_LEG_EXHAUSTED | STAMINA_FLAG_EXERTION_HEAVY,
        jump_cooldown_ms: 380,
        roll_cooldown_ms: 1150,
        landing_slow_ms: 240,
        landing_slow_mult_q: 184,
        total_weight_kg_q: 1850,
    });
    let golden_stamina_bytes = encode_server(&golden_stamina).unwrap();
    assert_eq!(
        to_lower_hex(&golden_stamina_bytes),
        "000238c0805509017c047e00f0b8073a"
    );
    assert_eq!(
        decode_server(&golden_stamina_bytes).unwrap(),
        golden_stamina
    );
    for trunc in 0..golden_stamina_bytes.len() {
        assert!(decode_server(&golden_stamina_bytes[..trunc]).is_err());
    }

    // Cross-language golden hex vectors for Block 2 packets 0x36 / 0x39 / 0x3B (mirrored byte-for-byte in Sector0CodecTest.java)
    let golden_move = ClientMessage::PlayerMovementEvent(PlayerMovementEventMsg {
        movement_flags: MOVEMENT_FLAG_SPRINTING | MOVEMENT_FLAG_TAC_SPRINTING,
        event_kind: MOVEMENT_EVENT_ROLL,
        roll_dir_x_q: -90,
        roll_dir_z_q: 90,
    });
    let golden_move_bytes = encode_client(&golden_move).unwrap();
    assert_eq!(to_lower_hex(&golden_move_bytes), "0002360302a65a");
    assert_eq!(decode_client(&golden_move_bytes).unwrap(), golden_move);

    let golden_body = ServerMessage::PlayerBodyAnimSync(PlayerBodyAnimSyncMsg {
        entity_id: 42,
        locomotion_flags: BODY_FLAG_PRONE | BODY_FLAG_CRAWLING | BODY_FLAG_MOVING,
        action_kind: BODY_ACTION_MELEE_BASH,
        action_progress_q: 128,
        roll_dir_x_q: 0,
        roll_dir_z_q: -127,
        roll_progress_q: 64,
        fire_seq: 17,
    });
    let golden_body_bytes = encode_server(&golden_body).unwrap();
    assert_eq!(
        to_lower_hex(&golden_body_bytes),
        "0002390000002a041808800081400011"
    );
    assert_eq!(decode_server(&golden_body_bytes).unwrap(), golden_body);

    let golden_flinch = ServerMessage::PlayerCombatFlinch(PlayerCombatFlinchMsg {
        attacker_id: 7,
        dir: [0.0, 0.5, -1.0],
        strength_01: 0.75,
        cancel_ads: true,
    });
    let golden_flinch_bytes = encode_server(&golden_flinch).unwrap();
    assert_eq!(
        to_lower_hex(&golden_flinch_bytes),
        "00023b00000007000000003f000000bf8000003f40000001"
    );
    assert_eq!(decode_server(&golden_flinch_bytes).unwrap(), golden_flinch);

    // 1. Non-finite floats on encode & mutated wire decode.
    let valid_fire = WeaponFireRequestMsg {
        shot_seq: 1,
        muzzle_world: [1.0, 2.0, 3.0],
        aim_dir: [0.0, 0.0, -1.0],
        ads_active: false,
        mounted: false,
        obstruction_q: 0,
    };
    let mut bad_fire = valid_fire;
    bad_fire.muzzle_world[1] = f64::NAN;
    assert_eq!(
        encode_client(&ClientMessage::WeaponFireRequest(bad_fire)),
        Err(ProtocolError::NonFiniteFloat {
            field: "muzzle_world"
        })
    );
    let mut bad_fire = valid_fire;
    bad_fire.aim_dir[2] = f32::INFINITY;
    assert_eq!(
        encode_client(&ClientMessage::WeaponFireRequest(bad_fire)),
        Err(ProtocolError::NonFiniteFloat { field: "aim_dir" })
    );
    let fire_bytes = encode_client(&ClientMessage::WeaponFireRequest(valid_fire)).unwrap();
    let mut raw_nan_muzzle = fire_bytes.clone();
    raw_nan_muzzle[7..15].copy_from_slice(&f64::NAN.to_be_bytes());
    assert_eq!(
        decode_client(&raw_nan_muzzle),
        Err(ProtocolError::NonFiniteFloat {
            field: "muzzle_world"
        })
    );
    let mut raw_inf_dir = fire_bytes.clone();
    raw_inf_dir[31..35].copy_from_slice(&f32::NEG_INFINITY.to_be_bytes());
    assert_eq!(
        decode_client(&raw_inf_dir),
        Err(ProtocolError::NonFiniteFloat { field: "aim_dir" })
    );
    let mut raw_bad_bool = fire_bytes;
    raw_bad_bool[43] = 2;
    assert_eq!(
        decode_client(&raw_bad_bool),
        Err(ProtocolError::InvalidTag {
            field: "ads_active",
            value: 2
        })
    );

    // S2C non-finite floats (shot broadcast, impact pos/exit_pos, bounce new_vel).
    assert_eq!(
        encode_server(&ServerMessage::WeaponShotBroadcast(
            WeaponShotBroadcastMsg {
                shooter_entity_id: 1,
                weapon_kind: 0,
                muzzle_kind: 0,
                ammo_id: 1,
                suppressed: false,
                muzzle_world: [f64::INFINITY, 0.0, 0.0],
                velocity: [0.0, 0.0, -800.0],
                enclosure_q: 0,
            }
        )),
        Err(ProtocolError::NonFiniteFloat {
            field: "muzzle_world"
        })
    );
    assert_eq!(
        encode_server(&ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
            pos: [0.0; 3],
            normal: [0.0, 1.0, 0.0],
            material_class: 1,
            ammo_id: 1,
            penetrated: true,
            exit_pos: Some([0.0, f64::NAN, 0.0]),
            break_block: false,
        })),
        Err(ProtocolError::NonFiniteFloat { field: "exit_pos" })
    );
    assert_eq!(
        encode_server(&ServerMessage::WeaponBulletBounce(WeaponBulletBounceMsg {
            pos: [0.0; 3],
            normal: [0.0, 1.0, 0.0],
            new_vel: [0.0, f32::NAN, 0.0],
            material_class: 1,
            ammo_id: 1,
            bounce_index: 1,
        })),
        Err(ProtocolError::NonFiniteFloat { field: "new_vel" })
    );

    // 2. Unknown action / slot_kind / op / stance tags on encode & decode.
    assert_eq!(
        encode_client(&ClientMessage::WeaponActionRequest(
            WeaponActionRequestMsg {
                action: 7,
                preferred_mag_slot: -1,
            }
        )),
        Err(ProtocolError::InvalidTag {
            field: "action",
            value: 7
        })
    );
    assert_eq!(
        decode_client(&[0x00, 0x02, 0x31, 0x07, 0xFF]),
        Err(ProtocolError::InvalidTag {
            field: "action",
            value: 7
        })
    );
    assert_eq!(
        encode_client(&ClientMessage::WeaponAttachSwapRequest(
            WeaponAttachSwapRequestMsg {
                weapon_slot: 0,
                slot_kind: 5,
                target_inv_slot: -1,
            }
        )),
        Err(ProtocolError::InvalidTag {
            field: "slot_kind",
            value: 5
        })
    );
    assert_eq!(
        decode_client(&[0x00, 0x02, 0x32, 0x00, 0x05, 0xFF]),
        Err(ProtocolError::InvalidTag {
            field: "slot_kind",
            value: 5
        })
    );
    assert_eq!(
        encode_client(&ClientMessage::MagPackAction(MagPackActionMsg {
            op: 5,
            mag_slot: 0,
            box_slot: 1,
        })),
        Err(ProtocolError::InvalidTag {
            field: "op",
            value: 5
        })
    );
    assert_eq!(
        decode_client(&[0x00, 0x02, 0x33, 0x05, 0x00, 0x01]),
        Err(ProtocolError::InvalidTag {
            field: "op",
            value: 5
        })
    );
    assert_eq!(
        encode_client(&ClientMessage::PlayerStanceRequest(
            PlayerStanceRequestMsg {
                target_stance: 3,
                from_sprint: false,
            }
        )),
        Err(ProtocolError::InvalidTag {
            field: "target_stance",
            value: 3
        })
    );
    assert_eq!(
        decode_client(&[0x00, 0x02, 0x34, 0x03, 0x00]),
        Err(ProtocolError::InvalidTag {
            field: "target_stance",
            value: 3
        })
    );
    assert_eq!(
        encode_server(&ServerMessage::PlayerStanceSync(PlayerStanceSyncMsg {
            entity_id: 7,
            stance: 3,
            transition_ms: 200,
            crawling: false,
        })),
        Err(ProtocolError::InvalidTag {
            field: "stance",
            value: 3
        })
    );
    assert_eq!(
        decode_server(&[
            0x00, 0x02, 0x35, 0x00, 0x00, 0x00, 0x07, 0x03, 0x00, 0xC8, 0x00
        ]),
        Err(ProtocolError::InvalidTag {
            field: "stance",
            value: 3
        })
    );

    // 3. Magazine rounds > 100 & mag_count / mag_cap > 100 (encode & wire decode).
    assert_eq!(
        encode_server(&ServerMessage::MagPackSessionSync(MagPackSessionSyncMsg {
            active: true,
            mag_slot: 1,
            box_slot: 2,
            mag_id: "mag_ak12_60".into(),
            mag_cap: 60,
            mag_rounds: vec![1; MAX_MAG_ROUNDS + 1],
            box_ammo_id: 1,
            box_count: 10,
            box_cap: 30,
            reject_reason: 0,
        })),
        Err(ProtocolError::LimitExceeded {
            field: "mag_rounds",
            len: 101,
            max: MAX_MAG_ROUNDS
        })
    );
    let raw_over_mag_rounds = [
        0x00, 0x02, 0x34, // header
        0x01, 0x01, 0x02, // active, mag_slot, box_slot
        0x00, 0x01, b'm', // mag_id = "m"
        60,   // mag_cap = 60
        101,   // mag_rounds len = 101 (> MAX_MAG_ROUNDS)
    ];
    assert_eq!(
        decode_server(&raw_over_mag_rounds),
        Err(ProtocolError::LimitExceeded {
            field: "mag_rounds",
            len: 101,
            max: MAX_MAG_ROUNDS
        })
    );
    assert_eq!(
        encode_server(&ServerMessage::MagPackSessionSync(MagPackSessionSyncMsg {
            active: true,
            mag_slot: 1,
            box_slot: 2,
            mag_id: "mag".into(),
            mag_cap: 101,
            mag_rounds: Vec::new(),
            box_ammo_id: 1,
            box_count: 10,
            box_cap: 30,
            reject_reason: 0,
        })),
        Err(ProtocolError::LimitExceeded {
            field: "mag_cap",
            len: 101,
            max: MAX_MAG_ROUNDS
        })
    );

    // 4. Overlong weapon_id / mag_id / equipped_attachment (> 48 bytes) & mag_count > 100.
    let base_state = WeaponStateSyncMsg {
        weapon_id: "ak12_2023".into(),
        chamber_ammo_id: 1,
        mag_id: "mag_ak12_30".into(),
        mag_count: 30,
        mag_cap: 30,
        fire_mode: 1,
        tactical_mode: 0,
        bolt_locked_open: false,
        heat_q: 0,
        reload_state: 0,
        reload_remaining_ms: 0,
        equipped_attachments: [
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        ],
        reject_reason: 0,
    };
    let mut s = base_state.clone();
    s.mag_count = 101;
    assert_eq!(
        encode_server(&ServerMessage::WeaponStateSync(s)),
        Err(ProtocolError::LimitExceeded {
            field: "mag_count",
            len: 101,
            max: MAX_MAG_ROUNDS
        })
    );
    let mut s = base_state.clone();
    s.weapon_id = "w".repeat(MAX_WEAPON_ID_LEN + 1);
    assert_eq!(
        encode_server(&ServerMessage::WeaponStateSync(s)),
        Err(ProtocolError::LimitExceeded {
            field: "weapon_id",
            len: 49,
            max: MAX_WEAPON_ID_LEN
        })
    );
    let mut s = base_state;
    s.equipped_attachments[2] = "a".repeat(MAX_ATTACH_ID_LEN + 1);
    assert_eq!(
        encode_server(&ServerMessage::WeaponStateSync(s)),
        Err(ProtocolError::LimitExceeded {
            field: "equipped_attachment",
            len: 49,
            max: MAX_ATTACH_ID_LEN
        })
    );
    assert_eq!(
        encode_server(&ServerMessage::PlayerWeaponVisualSync(
            PlayerWeaponVisualSyncMsg {
                entity_id: 1,
                weapon_id: "ak12_2023".into(),
                equipped_attachments: [
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    "x".repeat(MAX_ATTACH_ID_LEN + 1),
                ],
                tactical_flags: 0,
                obstruction_q: 0,
                ads_01_q: 0,
                heat_q: 0,
                bolt_locked_open: false,
            }
        )),
        Err(ProtocolError::LimitExceeded {
            field: "equipped_attachment",
            len: 49,
            max: MAX_ATTACH_ID_LEN
        })
    );
    // Raw wire decode rejection for weapon_id length 49.
    assert_eq!(
        decode_server(&[0x00, 0x02, 0x30, 0x00, 49]),
        Err(ProtocolError::LimitExceeded {
            field: "weapon_id",
            len: 49,
            max: MAX_WEAPON_ID_LEN
        })
    );
}

#[test]
fn uav_ecosystem_constants_flags_and_roundtrips() {
    assert_eq!(MAX_UAV_WAYPOINTS, 8);
    assert_eq!(MAX_UAV_STATES, 16);
    assert_eq!(MAX_FIBER_NODES, 96);
    assert_eq!(MAX_FUEL_FIRE_PATCHES, 24);
    assert_eq!(MAX_PEER_UAV_VISUALS, 32);

    assert_eq!(UAV_FLAG_RATO_ATTACHED, 1 << 0);
    assert_eq!(UAV_FLAG_ENGINE_DAMAGED, 1 << 1);
    assert_eq!(UAV_FLAG_WING_LEFT_DESTROYED, 1 << 2);
    assert_eq!(UAV_FLAG_WING_RIGHT_DESTROYED, 1 << 3);
    assert_eq!(UAV_FLAG_ON_FIRE, 1 << 4);
    assert_eq!(UAV_FLAG_FUEL_LEAK, 1 << 5);
    assert_eq!(UAV_FLAG_WARHEAD_ARMED, 1 << 6);
    assert_eq!(UAV_FLAG_FIBER_OPTIC, 1 << 7);
    assert_eq!(UAV_FLAG_OPTICAL_LOCK, 1 << 8);
    assert_eq!(UAV_FLAG_PAYLOAD_ATTACHED, 1 << 9);
    assert_eq!(UAV_FLAG_FLIR_FEED, 1 << 10);
    assert_eq!(UAV_FLAG_EW_DEGRADED, 1 << 11);
    assert_eq!(UAV_FLAG_EW_LOST_LINK, 1 << 12);
    assert_eq!(UAV_FLAG_OPERATOR_LIVE, 1 << 13);
    assert_eq!(UAV_FLAG_ACRO_MODE, 1 << 14);
    assert_eq!(UAV_FLAG_GIMBAL_DESTROYED, 1 << 15);

    assert_eq!(BLAST_SOURCE_RATO_LAUNCH, 3);
    assert_eq!(BLAST_SOURCE_SHAHED_DETONATION, 4);
    assert_eq!(BLAST_SOURCE_GRENADE_BLAST, 5);

    assert_eq!(UavFlightPhase::try_from(0), Ok(UavFlightPhase::RatoBoost));
    assert_eq!(
        UavFlightPhase::try_from(10),
        Ok(UavFlightPhase::HandLaunchClimb)
    );
    assert_eq!(
        UavFlightPhase::try_from(11),
        Ok(UavFlightPhase::GroundedIdle)
    );
    assert_eq!(
        UavFlightPhase::try_from(12),
        Err(ProtocolError::InvalidTag {
            field: "flight_phase",
            value: 12,
        })
    );

    let client_cases = vec![
        ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: 11,
            action: 1,
            target_yaw_rad: -0.75,
        }),
        ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
            launcher_id: 11,
            uav_spec_id: "shahed_136".into(),
            terminal_mode: 1,
            default_cruise_alt_m: 90.0,
            dive_angle_deg: 48.0,
            orbit_radius_m: 120.0,
            waypoints: vec![
                UavWaypointEntry {
                    x: 150.0,
                    z: -240.0,
                    cruise_alt_m: 60.0,
                },
                UavWaypointEntry {
                    x: 420.0,
                    z: -510.0,
                    cruise_alt_m: 140.0,
                },
            ],
            target_pos: [600.0, 64.0, -800.0],
        }),
        ClientMessage::UavCommand(UavCommandMsg {
            uav_id: 42,
            action: 1,
            new_target_pos: Some([615.5, 65.0, -790.25]),
        }),
        ClientMessage::UavCommand(UavCommandMsg {
            uav_id: 42,
            action: 0,
            new_target_pos: None,
        }),
        ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: "m67_frag_grenade".into(),
            action: 2,
            eye_pos: [12.5, 65.62, -18.25],
            throw_dir: [0.0, 0.25, -0.968],
        }),
        ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [10.0, 65.62, -14.0],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: "fpv_quad_10".into(),
            battery_installed: true,
            payload_id: "pg7vl_warhead".into(),
            fiber_spool: true,
        }),
        ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 0,
            target_uav_id: 0,
            eye_pos: [10.0, 65.62, -14.0],
            look_dir: [0.25, 0.125, -0.96],
            drone_id: String::new(),
            battery_installed: false,
            payload_id: String::new(),
            fiber_spool: false,
        }),
        ClientMessage::FpvControlInput(FpvControlInputMsg {
            uav_id: 77,
            seq: 512,
            flight_mode: 1,
            throttle: 0.85,
            pitch: -0.45,
            roll: 0.35,
            yaw: -0.15,
            cam_tilt_deg: 25.0,
            flags: FPV_INPUT_FLAG_DETONATE_MANUAL,
        }),
        ClientMessage::UavGimbalControl(UavGimbalControlMsg {
            uav_id: 55,
            gimbal_yaw_rad: 1.5,
            gimbal_pitch_rad: -0.75,
            zoom_index: 3,
            sensor_mode: 2,
            action: 5,
        }),
        ClientMessage::UavPayloadDrop(UavPayloadDropMsg {
            uav_id: 88,
            slot_index: 1,
        }),
        ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: 0,
            uav_id: 55,
        }),
    ];

    for msg in client_cases {
        let bytes = encode_client(&msg).expect("uav client encode should succeed");
        assert!(bytes.len() <= MAX_SERVERBOUND_FRAME);
        assert_eq!(
            decode_client(&bytes).expect("uav client decode should succeed"),
            msg
        );
        for len in 0..bytes.len() {
            assert!(
                decode_client(&bytes[..len]).is_err(),
                "truncated client frame len={len} should fail"
            );
        }
        let mut trailing = bytes.clone();
        trailing.push(0xAA);
        assert_eq!(
            decode_client(&trailing),
            Err(ProtocolError::TrailingBytes(1))
        );
    }

    let server_cases = vec![
        ServerMessage::UavLauncherState(UavLauncherStateMsg {
            launcher_id: 11,
            team_id: 1,
            spec_id: "shahed_launcher_rail".into(),
            pos: [-14.0, -60.0, 6.0],
            yaw_rad: 0.5,
            state: 2,
            reload_progress: 0.65,
            reserve_drones: 3,
        }),
        ServerMessage::UavSpawn(UavSpawnMsg {
            uav_id: 77,
            owner_launcher_id: 0,
            owner_entity_id: 101,
            team_id: 1,
            spec_id: "fpv_quad_10".into(),
            payload_id: "pg7vl_warhead".into(),
            flags: UAV_FLAG_FIBER_OPTIC | UAV_FLAG_PAYLOAD_ATTACHED,
            pos: [10.5, 65.0, -20.25],
            vel: [0.0, 2.5, -12.0],
            yaw_rad: 0.1,
            pitch_rad: -0.15,
            roll_rad: 0.0,
            terminal_mode: 0,
            orbit_radius_m: 0.0,
            waypoints: vec![UavWaypointEntry {
                x: 200.0,
                z: -300.0,
                cruise_alt_m: 165.0,
            }],
            target_pos: [400.0, 64.0, -600.0],
        }),
        ServerMessage::UavStateBatch(UavStateBatchMsg {
            server_tick: 4242,
            entries: vec![UavStateEntry {
                uav_id: 42,
                pos: [100.5, 64.0, -250.25],
                vel: [8.5, 0.0, -12.25],
                yaw_rad: 0.5,
                pitch_rad: -0.25,
                roll_rad: 0.125,
                elevon_left_rad: 0.25,
                elevon_right_rad: -0.25,
                gimbal_yaw_rad: 1.25,
                gimbal_pitch_rad: -0.5,
                prop_rpm: 3600.0,
                flight_phase: UavFlightPhase::Cruise,
                flags: UAV_FLAG_FIBER_OPTIC | UAV_FLAG_OPERATOR_LIVE,
                remaining_fuel_s: 120.0,
                active_waypoint_idx: 3,
            }],
        }),
        ServerMessage::UavStateBatch(UavStateBatchMsg {
            server_tick: 0,
            entries: Vec::new(),
        }),
        ServerMessage::UavDespawn(UavDespawnMsg {
            uav_id: 42,
            reason: 1,
            pos: [600.0, 110.0, -800.0],
            normal: [0.0, 1.0, 0.0],
            hit_vehicle_id: Some(7),
            warhead_detonated: true,
        }),
        ServerMessage::BlastWaveEvent(BlastWaveEventMsg {
            origin: [10.0, 64.0, -20.0],
            tnt_eq_kg: 0.08,
            dir: [0.0, 1.0, 0.0],
            directivity: 0.0,
            source_kind: BLAST_SOURCE_GRENADE_BLAST,
            max_radius_m: 60.0,
            emitted_tick: 400,
        }),
        ServerMessage::GrenadeEvent(GrenadeEventMsg {
            grenade_entity_id: 301,
            thrower_entity_id: 101,
            grenade_id: "f1_frag_grenade".into(),
            event_kind: 3,
            pos: [24.5, 64.1, -35.25],
            vel: [4.0, 2.5, -6.0],
            normal: [0.0, 1.0, 0.0],
            remaining_fuze_s: 2.35,
        }),
        ServerMessage::UavDropProjectile(UavDropProjectileMsg {
            drop_id: 401,
            source_uav_id: 88,
            ordnance_id: "vog_17_drop".into(),
            event_kind: 2,
            pos: [120.0, 68.5, -240.0],
            vel: [1.5, -28.0, -2.0],
            remaining_fuze_s: 0.0,
        }),
        ServerMessage::FpvLinkTelemetry(FpvLinkTelemetryMsg {
            uav_id: 77,
            signal_mode: 1,
            link_q: 0.75,
            jammer_intensity: 0.25,
            fiber_optic: true,
            fiber_used_m: 512.5,
            fiber_max_m: 1800.0,
            fiber_tension_01: 0.125,
            battery_ratio: 0.5,
            agl_altitude_m: 64.0,
            drop_fall_time_s: 2.5,
            optical_lock_vehicle_id: 9,
            optical_lock_world_pos: [10.5, 64.0, -20.25],
            remaining_drops: 2,
            loaded_payload_id: "pg7vl_warhead".into(),
        }),
        ServerMessage::FpvLinkTelemetry(FpvLinkTelemetryMsg {
            uav_id: 0,
            signal_mode: 0,
            link_q: 0.0,
            jammer_intensity: 0.0,
            fiber_optic: false,
            fiber_used_m: 0.0,
            fiber_max_m: 0.0,
            fiber_tension_01: 0.0,
            battery_ratio: 0.0,
            agl_altitude_m: 0.0,
            drop_fall_time_s: 0.0,
            optical_lock_vehicle_id: 0,
            optical_lock_world_pos: [0.0; 3],
            remaining_drops: 0,
            loaded_payload_id: String::new(),
        }),
        ServerMessage::FuelFirePatchSync(FuelFirePatchSyncMsg {
            patches: vec![
                FuelFirePatchEntry {
                    patch_id: 1,
                    pos: [600.0, 64.0, -800.0],
                    radius_m: 2.5,
                    remaining_s: 11.5,
                },
                FuelFirePatchEntry {
                    patch_id: 2,
                    pos: [604.0, 64.0, -797.5],
                    radius_m: 1.8,
                    remaining_s: 9.25,
                },
            ],
        }),
        ServerMessage::FiberFilamentSync(FiberFilamentSyncMsg {
            uav_id: 77,
            snapped: false,
            total_length_m: 142.5,
            nodes: vec![
                [10.0, 65.0, -14.0],
                [45.0, 82.0, -68.0],
                [95.0, 74.0, -135.0],
            ],
        }),
        ServerMessage::PeerUavVisualSync(PeerUavVisualSyncMsg {
            peers: vec![PeerUavVisualEntry {
                entity_id: 101,
                held_item_id: "fpv_controller".into(),
                goggles_worn: true,
                goggles_down: true,
                operator_live: true,
                stick_left_x: -0.25,
                stick_left_y: 0.85,
                stick_right_x: 0.3,
                stick_right_y: -0.4,
                grenade_pin_pulled: false,
                grenade_spoon_popped: false,
            }],
        }),
    ];

    for msg in server_cases {
        let bytes = encode_server(&msg).expect("uav server encode should succeed");
        assert!(bytes.len() <= MAX_CLIENTBOUND_FRAME);
        assert_eq!(
            decode_server(&bytes).expect("uav server decode should succeed"),
            msg
        );
        for len in 0..bytes.len() {
            assert!(
                decode_server(&bytes[..len]).is_err(),
                "truncated server frame len={len} should fail"
            );
        }
        let mut trailing = bytes.clone();
        trailing.push(0xBB);
        assert_eq!(
            decode_server(&trailing),
            Err(ProtocolError::TrailingBytes(1))
        );
    }
}

#[test]
fn uav_ecosystem_bounds_and_golden_hex_fixtures() {
    // 1. NaN / Inf rejection
    assert_eq!(
        encode_client(&ClientMessage::UavLauncherInteract(
            UavLauncherInteractMsg {
                launcher_id: 1,
                action: 0,
                target_yaw_rad: f32::NAN,
            }
        )),
        Err(ProtocolError::NonFiniteFloat {
            field: "target_yaw_rad",
        })
    );
    assert_eq!(
        encode_client(&ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: "m67_frag_grenade".into(),
            action: 2,
            eye_pos: [f64::INFINITY, 64.0, 0.0],
            throw_dir: [0.0, 0.0, -1.0],
        })),
        Err(ProtocolError::NonFiniteFloat { field: "eye_pos" })
    );
    assert_eq!(
        encode_server(&ServerMessage::FiberFilamentSync(FiberFilamentSyncMsg {
            uav_id: 1,
            snapped: false,
            total_length_m: f32::NEG_INFINITY,
            nodes: Vec::new(),
        })),
        Err(ProtocolError::NonFiniteFloat {
            field: "total_length_m",
        })
    );

    // 2. waypoints.len() > 8 reject (encode + raw decode)
    let over_waypoints = vec![
        UavWaypointEntry {
            x: 100.0,
            z: -200.0,
            cruise_alt_m: 80.0,
        };
        MAX_UAV_WAYPOINTS + 1
    ];
    let valid_order = UavLaunchOrderMsg {
        launcher_id: 1,
        uav_spec_id: "shahed_136".into(),
        terminal_mode: 0,
        default_cruise_alt_m: 80.0,
        dive_angle_deg: 48.0,
        orbit_radius_m: 120.0,
        waypoints: vec![UavWaypointEntry {
            x: 100.0,
            z: -200.0,
            cruise_alt_m: 80.0,
        }],
        target_pos: [500.0, 64.0, -500.0],
    };
    let mut bad_order_over_wp = valid_order.clone();
    bad_order_over_wp.waypoints = over_waypoints.clone();
    assert!(matches!(
        encode_client(&ClientMessage::UavLaunchOrder(bad_order_over_wp)),
        Err(ProtocolError::LimitExceeded {
            field: "waypoints",
            ..
        })
    ));
    let valid_order_bytes = encode_client(&ClientMessage::UavLaunchOrder(valid_order)).unwrap();
    // waypoints count byte is right before 1 waypoint (20 bytes) + target_pos (24 bytes) = len - 45
    let wp_count_off = valid_order_bytes.len() - 45;
    let mut raw_over_wp = valid_order_bytes.clone();
    raw_over_wp[wp_count_off] = (MAX_UAV_WAYPOINTS as u8) + 1;
    assert!(matches!(
        decode_client(&raw_over_wp),
        Err(ProtocolError::LimitExceeded {
            field: "waypoints",
            ..
        })
    ));
    // Raw decode rejection of waypoint cruise_alt_m outside [20, 300]
    let mut raw_bad_wp_alt = valid_order_bytes.clone();
    let wp_alt_off = valid_order_bytes.len() - 28;
    raw_bad_wp_alt[wp_alt_off..wp_alt_off + 4].copy_from_slice(&301.0_f32.to_be_bytes());
    assert_eq!(
        decode_client(&raw_bad_wp_alt),
        Err(ProtocolError::OutOfRange {
            field: "cruise_alt_m",
        })
    );

    let valid_spawn = UavSpawnMsg {
        uav_id: 1,
        owner_launcher_id: 1,
        owner_entity_id: 2,
        team_id: 1,
        spec_id: "shahed_136".into(),
        payload_id: String::new(),
        flags: 0,
        pos: [0.0; 3],
        vel: [0.0; 3],
        yaw_rad: 0.0,
        pitch_rad: 0.0,
        roll_rad: 0.0,
        terminal_mode: 0,
        orbit_radius_m: 120.0,
        waypoints: vec![UavWaypointEntry {
            x: 100.0,
            z: -200.0,
            cruise_alt_m: 80.0,
        }],
        target_pos: [0.0; 3],
    };
    let mut bad_spawn_over_wp = valid_spawn.clone();
    bad_spawn_over_wp.waypoints = over_waypoints;
    assert!(matches!(
        encode_server(&ServerMessage::UavSpawn(bad_spawn_over_wp)),
        Err(ProtocolError::LimitExceeded {
            field: "waypoints",
            ..
        })
    ));
    let valid_spawn_bytes = encode_server(&ServerMessage::UavSpawn(valid_spawn)).unwrap();
    let spawn_wp_off = valid_spawn_bytes.len() - 45;
    let mut raw_spawn_over_wp = valid_spawn_bytes;
    raw_spawn_over_wp[spawn_wp_off] = (MAX_UAV_WAYPOINTS as u8) + 1;
    assert!(matches!(
        decode_server(&raw_spawn_over_wp),
        Err(ProtocolError::LimitExceeded {
            field: "waypoints",
            ..
        })
    ));

    // 3. nodes.len() > 96 reject (encode + raw decode)
    let over_nodes = vec![[1.0_f32, 64.0, -2.0]; MAX_FIBER_NODES + 1];
    assert!(matches!(
        encode_server(&ServerMessage::FiberFilamentSync(FiberFilamentSyncMsg {
            uav_id: 1,
            snapped: false,
            total_length_m: 500.0,
            nodes: over_nodes,
        })),
        Err(ProtocolError::LimitExceeded { field: "nodes", .. })
    ));
    assert!(matches!(
        decode_server(&[
            0x00,
            0x02,
            0x20,
            0,
            0,
            0,
            1,
            0,
            0x42,
            0xC8,
            0,
            0,
            (MAX_FIBER_NODES as u8) + 1
        ]),
        Err(ProtocolError::LimitExceeded { field: "nodes", .. })
    ));

    // 4. link_q outside [0, 1] reject (encode + raw decode)
    let valid_telem = FpvLinkTelemetryMsg {
        uav_id: 1,
        signal_mode: 1,
        link_q: 0.75,
        jammer_intensity: 0.0,
        fiber_optic: false,
        fiber_used_m: 0.0,
        fiber_max_m: 0.0,
        fiber_tension_01: 0.0,
        battery_ratio: 1.0,
        agl_altitude_m: 50.0,
        drop_fall_time_s: 0.0,
        optical_lock_vehicle_id: 0,
        optical_lock_world_pos: [0.0; 3],
        remaining_drops: 0,
        loaded_payload_id: String::new(),
    };
    for bad_lq in [-0.01_f32, 1.01, f32::NAN] {
        let mut bad_t = valid_telem.clone();
        bad_t.link_q = bad_lq;
        assert!(encode_server(&ServerMessage::FpvLinkTelemetry(bad_t)).is_err());
    }
    let valid_telem_bytes = encode_server(&ServerMessage::FpvLinkTelemetry(valid_telem)).unwrap();
    let mut raw_bad_lq = valid_telem_bytes;
    // link_q offset: 2(ver) + 1(disc) + 4(uav_id) + 1(signal_mode) = 8
    raw_bad_lq[8..12].copy_from_slice(&1.5_f32.to_be_bytes());
    assert_eq!(
        decode_server(&raw_bad_lq),
        Err(ProtocolError::OutOfRange { field: "link_q" })
    );

    // 4b. Collection caps & axis/string bounds on UavStateBatch, FuelFirePatchSync, PeerUavVisualSync, FpvControlInput, UavEquipmentAction
    let sample_entry = UavStateEntry {
        uav_id: 1,
        pos: [0.0; 3],
        vel: [0.0; 3],
        yaw_rad: 0.0,
        pitch_rad: 0.0,
        roll_rad: 0.0,
        elevon_left_rad: 0.0,
        elevon_right_rad: 0.0,
        gimbal_yaw_rad: 0.0,
        gimbal_pitch_rad: 0.0,
        prop_rpm: 1000.0,
        flight_phase: UavFlightPhase::Cruise,
        flags: 0,
        remaining_fuel_s: 60.0,
        active_waypoint_idx: 0,
    };
    assert!(matches!(
        encode_server(&ServerMessage::UavStateBatch(UavStateBatchMsg {
            server_tick: 1,
            entries: vec![sample_entry; MAX_UAV_STATES + 1],
        })),
        Err(ProtocolError::LimitExceeded {
            field: "entries",
            ..
        })
    ));
    assert!(matches!(
        decode_server(&[0x00, 0x02, 0x19, 0, 0, 0, 1, (MAX_UAV_STATES as u8) + 1]),
        Err(ProtocolError::LimitExceeded {
            field: "entries",
            ..
        })
    ));
    let mut batch_bytes = encode_server(&ServerMessage::UavStateBatch(UavStateBatchMsg {
        server_tick: 1,
        entries: vec![sample_entry],
    }))
    .unwrap();
    // flight_phase offset: len - 1(active_wp) - 4(fuel) - 2(flags) - 1(flight_phase) = len - 8
    let phase_off = batch_bytes.len() - 8;
    batch_bytes[phase_off] = 12;
    assert_eq!(
        decode_server(&batch_bytes),
        Err(ProtocolError::InvalidTag {
            field: "flight_phase",
            value: 12,
        })
    );

    assert!(matches!(
        encode_server(&ServerMessage::FuelFirePatchSync(FuelFirePatchSyncMsg {
            patches: vec![
                FuelFirePatchEntry {
                    patch_id: 1,
                    pos: [0.0; 3],
                    radius_m: 1.0,
                    remaining_s: 5.0,
                };
                MAX_FUEL_FIRE_PATCHES + 1
            ],
        })),
        Err(ProtocolError::LimitExceeded {
            field: "patches",
            ..
        })
    ));
    assert!(matches!(
        decode_server(&[0x00, 0x02, 0x1F, (MAX_FUEL_FIRE_PATCHES as u8) + 1]),
        Err(ProtocolError::LimitExceeded {
            field: "patches",
            ..
        })
    ));

    let sample_peer = PeerUavVisualEntry {
        entity_id: 1,
        held_item_id: "fpv_controller".into(),
        goggles_worn: true,
        goggles_down: false,
        operator_live: false,
        stick_left_x: 0.0,
        stick_left_y: 0.0,
        stick_right_x: 0.0,
        stick_right_y: 0.0,
        grenade_pin_pulled: false,
        grenade_spoon_popped: false,
    };
    assert!(matches!(
        encode_server(&ServerMessage::PeerUavVisualSync(PeerUavVisualSyncMsg {
            peers: vec![sample_peer.clone(); MAX_PEER_UAV_VISUALS + 1],
        })),
        Err(ProtocolError::LimitExceeded { field: "peers", .. })
    ));
    assert!(matches!(
        decode_server(&[0x00, 0x02, 0x26, (MAX_PEER_UAV_VISUALS as u8) + 1]),
        Err(ProtocolError::LimitExceeded { field: "peers", .. })
    ));
    let mut bad_peer = sample_peer;
    bad_peer.stick_left_x = 1.25;
    assert_eq!(
        encode_server(&ServerMessage::PeerUavVisualSync(PeerUavVisualSyncMsg {
            peers: vec![bad_peer],
        })),
        Err(ProtocolError::OutOfRange {
            field: "stick_left_x",
        })
    );
    assert_eq!(
        encode_client(&ClientMessage::FpvControlInput(FpvControlInputMsg {
            uav_id: 1,
            seq: 1,
            flight_mode: 0,
            throttle: 1.5,
            pitch: 0.0,
            roll: 0.0,
            yaw: 0.0,
            cam_tilt_deg: 20.0,
            flags: 0,
        })),
        Err(ProtocolError::OutOfRange { field: "throttle" })
    );
    assert!(matches!(
        encode_client(&ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 5,
            target_uav_id: 0,
            eye_pos: [0.0; 3],
            look_dir: [0.0, 0.0, -1.0],
            drone_id: "x".repeat(MAX_ORDNANCE_ID_LEN + 1),
            battery_installed: true,
            payload_id: String::new(),
            fiber_spool: false,
        })),
        Err(ProtocolError::LimitExceeded {
            field: "drone_id",
            ..
        })
    ));

    // 5. cruise_alt_m outside [20, 300] reject
    for bad_alt in [19.9_f32, 300.1, f32::INFINITY] {
        assert!(
            encode_client(&ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
                launcher_id: 1,
                uav_spec_id: "shahed_136".into(),
                terminal_mode: 0,
                default_cruise_alt_m: bad_alt,
                dive_angle_deg: 48.0,
                orbit_radius_m: 120.0,
                waypoints: Vec::new(),
                target_pos: [500.0, 64.0, -500.0],
            }))
            .is_err()
        );
        assert!(
            encode_client(&ClientMessage::UavLaunchOrder(UavLaunchOrderMsg {
                launcher_id: 1,
                uav_spec_id: "shahed_136".into(),
                terminal_mode: 0,
                default_cruise_alt_m: 80.0,
                dive_angle_deg: 48.0,
                orbit_radius_m: 120.0,
                waypoints: vec![UavWaypointEntry {
                    x: 100.0,
                    z: -100.0,
                    cruise_alt_m: bad_alt,
                }],
                target_pos: [500.0, 64.0, -500.0],
            }))
            .is_err()
        );
    }

    // 6. BlastWaveEvent source_kind = 3..=5 valid, 6 rejected
    for valid_sk in [
        BLAST_SOURCE_RATO_LAUNCH,
        BLAST_SOURCE_SHAHED_DETONATION,
        BLAST_SOURCE_GRENADE_BLAST,
    ] {
        let msg = ServerMessage::BlastWaveEvent(BlastWaveEventMsg {
            origin: [0.0, 64.0, 0.0],
            tnt_eq_kg: 1.0,
            dir: [0.0, 0.0, -1.0],
            directivity: 0.0,
            source_kind: valid_sk,
            max_radius_m: 50.0,
            emitted_tick: 1,
        });
        let encoded = encode_server(&msg).unwrap();
        assert_eq!(decode_server(&encoded).unwrap(), msg);
    }
    assert_eq!(
        encode_server(&ServerMessage::BlastWaveEvent(BlastWaveEventMsg {
            origin: [0.0, 64.0, 0.0],
            tnt_eq_kg: 1.0,
            dir: [0.0, 0.0, -1.0],
            directivity: 0.0,
            source_kind: 6,
            max_radius_m: 50.0,
            emitted_tick: 1,
        })),
        Err(ProtocolError::InvalidTag {
            field: "source_kind",
            value: 6,
        })
    );

    // 7. Cross-language golden byte fixtures for UavStateBatch (0x19) and FpvLinkTelemetry (0x1E)
    let golden_uav_batch = ServerMessage::UavStateBatch(UavStateBatchMsg {
        server_tick: 4242,
        entries: vec![UavStateEntry {
            uav_id: 42,
            pos: [100.5, 64.0, -250.25],
            vel: [8.5, 0.0, -12.25],
            yaw_rad: 0.5,
            pitch_rad: -0.25,
            roll_rad: 0.125,
            elevon_left_rad: 0.25,
            elevon_right_rad: -0.25,
            gimbal_yaw_rad: 1.25,
            gimbal_pitch_rad: -0.5,
            prop_rpm: 3600.0,
            flight_phase: UavFlightPhase::Cruise,
            flags: UAV_FLAG_FIBER_OPTIC | UAV_FLAG_OPERATOR_LIVE,
            remaining_fuel_s: 120.0,
            active_waypoint_idx: 3,
        }],
    });
    let golden_uav_batch_hex = "00021900001092010000002a40592000000000004050000000000000c06f4800000000004108000000000000c14400003f000000be8000003e0000003e800000be8000003fa00000bf0000004561000002208042f0000003";
    let golden_uav_batch_bytes = encode_server(&golden_uav_batch).unwrap();
    assert_eq!(to_lower_hex(&golden_uav_batch_bytes), golden_uav_batch_hex);
    assert_eq!(
        decode_server(&golden_uav_batch_bytes).unwrap(),
        golden_uav_batch
    );

    let golden_telemetry = ServerMessage::FpvLinkTelemetry(FpvLinkTelemetryMsg {
        uav_id: 77,
        signal_mode: 1,
        link_q: 0.75,
        jammer_intensity: 0.25,
        fiber_optic: true,
        fiber_used_m: 512.5,
        fiber_max_m: 1800.0,
        fiber_tension_01: 0.125,
        battery_ratio: 0.5,
        agl_altitude_m: 64.0,
        drop_fall_time_s: 2.5,
        optical_lock_vehicle_id: 9,
        optical_lock_world_pos: [10.5, 64.0, -20.25],
        remaining_drops: 2,
        loaded_payload_id: "pg7vl_warhead".into(),
    });
    let golden_telemetry_hex = "00021e0000004d013f4000003e800000014400200044e100003e0000003f00000042800000402000000000000940250000000000004050000000000000c03440000000000002000d706737766c5f77617268656164";
    let golden_telemetry_bytes = encode_server(&golden_telemetry).unwrap();
    assert_eq!(to_lower_hex(&golden_telemetry_bytes), golden_telemetry_hex);
    assert_eq!(
        decode_server(&golden_telemetry_bytes).unwrap(),
        golden_telemetry
    );
}

#[test]
fn keyed_corpse_matches_java_and_rejects_bad_age_and_id() {
    let msg = ServerMessage::CorpseRagdoll(CorpseRagdollMsg {
        binding: Some(CorpseBinding {
            corpse_id: 42,
            age_ms: 12500,
            event_seq: 2,
            yaw_rad: 1.,
            prone: true,
            stagger: None,
            destroyed_mask: 0,
            mutilation_mask: 0,
        }),
        entity_id: 7,
        pos: [0.; 3],
        impulse: [0.; 3],
        dismemberment: DismembermentKind::IntactRagdoll,
        destroyed_zone: None,
        spawn_blood_pool: false,
    });
    let bytes = encode_server(&msg).unwrap();
    let mut expected = vec![
        0, 2, 0x42, 0, 0, 0, 42, 0x30, 0xd4, 0, 2, 0x3f, 0x80, 0, 0, 1, 0, 0, 0, 0, 7,
    ];
    expected.extend([0; 39]);
    assert_eq!(bytes, expected);
    assert_eq!(decode_server(&bytes), Ok(msg.clone()));
    let mut stagger = bytes.clone();
    stagger[2] = 0x43;
    for variant in 0..=MAX_STAGGER_VARIANT {
        stagger[15] = variant;
        let decoded = decode_server(&stagger).unwrap();
        assert_eq!(encode_server(&decoded).unwrap(), stagger);
    }
    stagger[15] = MAX_STAGGER_VARIANT + 1;
    assert!(decode_server(&stagger).is_err());
    // 0x47 v4 CorpseBinding with mutilation_mask (both stagger and prone variants)
    let mut mut_msg = msg.clone();
    if let ServerMessage::CorpseRagdoll(ref mut r) = mut_msg {
        let b = r.binding.as_mut().unwrap();
        b.prone = false;
        b.stagger = Some(MAX_STAGGER_VARIANT);
        b.mutilation_mask = 0x4155;
    }
    let v47_bytes = encode_server(&mut_msg).unwrap();
    assert_eq!(v47_bytes[2], 0x47);
    assert_eq!(decode_server(&v47_bytes), Ok(mut_msg));
    let mut mut_prone = msg.clone();
    if let ServerMessage::CorpseRagdoll(ref mut r) = mut_prone {
        let b = r.binding.as_mut().unwrap();
        b.prone = true;
        b.stagger = None;
        b.mutilation_mask = 0x0003;
    }
    let v47_prone = encode_server(&mut_prone).unwrap();
    assert_eq!(v47_prone[2], 0x47);
    assert_eq!(decode_server(&v47_prone), Ok(mut_prone));
    for (index, value) in [(6, 0), (7, 255), (11, 0x7f), (15, 2)] {
        let mut bad = bytes.clone();
        bad[index] = value;
        if index == 11 {
            bad[12] = 0x80;
        }
        assert!(decode_server(&bad).is_err());
    }
    assert!(decode_server(&bytes[..bytes.len() - 1]).is_err());
}

#[test]
fn cyclic_reload_phase_and_cycle_index_roundtrip_in_0x30_and_0x39() {
    let packed = pack_reload_state(RELOAD_PHASE_CYCLIC_LOOP, 5);
    assert_eq!(reload_state_phase(packed), RELOAD_PHASE_CYCLIC_LOOP);
    assert_eq!(reload_state_cycle(packed), 5);
    assert_eq!(pack_reload_state(RELOAD_PHASE_IDLE, 0), 0);
    assert_eq!(pack_reload_state(RELOAD_PHASE_TACTICAL, 0), 1);
    assert_eq!(pack_reload_state(RELOAD_PHASE_DRY, 0), 2);

    let ws = ServerMessage::WeaponStateSync(WeaponStateSyncMsg {
        weapon_id: "shotgun_compact_test".into(),
        chamber_ammo_id: 201,
        mag_id: "mag_shotgun_tube_6".into(),
        mag_count: 3,
        mag_cap: 6,
        fire_mode: 0,
        tactical_mode: 0,
        bolt_locked_open: false,
        heat_q: 12,
        reload_state: packed,
        reload_remaining_ms: 440,
        equipped_attachments: [
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            "mag_shotgun_tube_6".into(),
        ],
        reject_reason: 0,
    });
    let ws_bytes = encode_server(&ws).expect("encode cyclic 0x30");
    assert_eq!(decode_server(&ws_bytes), Ok(ws));

    let flags = pack_body_action_cycle(BODY_FLAG_CROUCHING | BODY_FLAG_MOVING, 5);
    assert_eq!(unpack_body_action_cycle(flags), 5);
    for act in [
        BODY_ACTION_RELOAD_START,
        BODY_ACTION_RELOAD_EMPTY_START,
        BODY_ACTION_RELOAD_LOOP,
        BODY_ACTION_RELOAD_END,
        BODY_ACTION_RELOAD_CANCEL,
    ] {
        let body = ServerMessage::PlayerBodyAnimSync(PlayerBodyAnimSyncMsg {
            entity_id: 99,
            locomotion_flags: flags,
            action_kind: act,
            action_progress_q: 140,
            roll_dir_x_q: 0,
            roll_dir_z_q: 0,
            roll_progress_q: 0,
            fire_seq: 3,
        });
        let b = encode_server(&body).expect("encode cyclic 0x39");
        assert_eq!(decode_server(&b), Ok(body));
    }
    let golden_cyclic_body = ServerMessage::PlayerBodyAnimSync(PlayerBodyAnimSyncMsg {
        entity_id: 99,
        locomotion_flags: flags,
        action_kind: BODY_ACTION_RELOAD_LOOP,
        action_progress_q: 140,
        roll_dir_x_q: 0,
        roll_dir_z_q: 0,
        roll_progress_q: 0,
        fire_seq: 3,
    });
    let hex: String = encode_server(&golden_cyclic_body)
        .unwrap()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(hex, "0002390000006354041d8c0000000003");
}

#[test]
fn validates_c2s_world_bounds_input_ranges_and_npc_vocals() {
    assert_eq!(UAV_FLAG_GIMBAL_DESTROYED, 1 << 15);
    assert_eq!(GEAR_PARAM_CURSOR_SLOT, 255);
    assert_eq!(GEAR_FLAG_CREATIVE_CURSOR_ITEM, 1);
    assert_eq!(VOCAL_COMBAT_HEARD_SQUAD, 15);
    assert_eq!(VOCAL_COMBAT_HEARD_SOLO, 16);
    assert_eq!(VOCAL_COMBAT_GRENADE_INCOMING, 17);
    assert_eq!(VOCAL_COMBAT_SEARCHING, 18);
    assert_eq!(VOCAL_COMBAT_HURT, 19);
    assert_eq!(VOCAL_COMBAT_DEATH, 20);
    assert_eq!(MAX_VOCAL_KIND, 20);

    // 1. IndirectAimRequest (0x07): world coords <= 32_000_000.0 & zone_radius_m in 0.0..=2_000.0
    let valid_aim = IndirectAimRequestMsg {
        vehicle_id: 7,
        mode: 4,
        arc: 1,
        charge_index: 0xFF,
        mrsi_rounds: 2,
        salvo_count: 4,
        zone_radius_m: 2_000.0,
        target_a: [32_000_000.0, 64.0, -32_000_000.0],
        target_b: Some([100.0, 64.0, -200.0]),
        extra_targets: vec![[150.0, 65.0, -250.0]],
    };
    let valid_aim_bytes = encode_client(&ClientMessage::IndirectAimRequest(valid_aim.clone()))
        .expect("boundary IndirectAimRequest encodes");
    assert_eq!(valid_aim_bytes.len(), 90);
    assert_eq!(
        decode_client(&valid_aim_bytes),
        Ok(ClientMessage::IndirectAimRequest(valid_aim.clone()))
    );
    for bad_coord in [1e200_f64, 33_000_000.0, -33_000_000.0] {
        let mut m_a = valid_aim.clone();
        m_a.target_a[0] = bad_coord;
        assert_eq!(
            encode_client(&ClientMessage::IndirectAimRequest(m_a)),
            Err(ProtocolError::OutOfRange { field: "target_a" })
        );
        let mut raw_a = valid_aim_bytes.clone();
        raw_a[16..24].copy_from_slice(&bad_coord.to_be_bytes());
        assert_eq!(
            decode_client(&raw_a),
            Err(ProtocolError::OutOfRange { field: "target_a" })
        );

        let mut m_b = valid_aim.clone();
        m_b.target_b = Some([bad_coord, 64.0, -200.0]);
        assert_eq!(
            encode_client(&ClientMessage::IndirectAimRequest(m_b)),
            Err(ProtocolError::OutOfRange { field: "target_b" })
        );
        let mut raw_b = valid_aim_bytes.clone();
        raw_b[41..49].copy_from_slice(&bad_coord.to_be_bytes());
        assert_eq!(
            decode_client(&raw_b),
            Err(ProtocolError::OutOfRange { field: "target_b" })
        );

        let mut m_ex = valid_aim.clone();
        m_ex.extra_targets = vec![[bad_coord, 65.0, -250.0]];
        assert_eq!(
            encode_client(&ClientMessage::IndirectAimRequest(m_ex)),
            Err(ProtocolError::OutOfRange {
                field: "extra_target"
            })
        );
        let mut raw_ex = valid_aim_bytes.clone();
        raw_ex[66..74].copy_from_slice(&bad_coord.to_be_bytes());
        assert_eq!(
            decode_client(&raw_ex),
            Err(ProtocolError::OutOfRange {
                field: "extra_target"
            })
        );
    }
    for bad_radius in [1e9_f32, 2_000.1, -1.0] {
        let mut m = valid_aim.clone();
        m.zone_radius_m = bad_radius;
        assert_eq!(
            encode_client(&ClientMessage::IndirectAimRequest(m)),
            Err(ProtocolError::OutOfRange {
                field: "zone_radius_m"
            })
        );
        let mut raw = valid_aim_bytes.clone();
        raw[12..16].copy_from_slice(&bad_radius.to_be_bytes());
        assert_eq!(
            decode_client(&raw),
            Err(ProtocolError::OutOfRange {
                field: "zone_radius_m"
            })
        );
    }
    for bad_nf in [f32::NAN, f32::INFINITY] {
        let mut m = valid_aim.clone();
        m.zone_radius_m = bad_nf;
        assert_eq!(
            encode_client(&ClientMessage::IndirectAimRequest(m)),
            Err(ProtocolError::NonFiniteFloat {
                field: "zone_radius_m"
            })
        );
        let mut raw = valid_aim_bytes.clone();
        raw[12..16].copy_from_slice(&bad_nf.to_be_bytes());
        assert_eq!(
            decode_client(&raw),
            Err(ProtocolError::NonFiniteFloat {
                field: "zone_radius_m"
            })
        );
    }

    // 2. SpotTargetRequest (0x0A): eye_pos world bounds
    let valid_spot = SpotTargetRequestMsg {
        eye_pos: [10.0, 68.0, -20.0],
        look_dir: [0.0, 0.0, -1.0],
        flags: 0,
    };
    let valid_spot_bytes = encode_client(&ClientMessage::SpotTargetRequest(valid_spot)).unwrap();
    assert_eq!(valid_spot_bytes.len(), 40);
    for bad_coord in [1e200_f64, 33_000_000.0, -33_000_000.0] {
        let mut m = valid_spot;
        m.eye_pos[0] = bad_coord;
        assert_eq!(
            encode_client(&ClientMessage::SpotTargetRequest(m)),
            Err(ProtocolError::OutOfRange { field: "eye_pos" })
        );
        let mut raw = valid_spot_bytes.clone();
        raw[3..11].copy_from_slice(&bad_coord.to_be_bytes());
        assert_eq!(
            decode_client(&raw),
            Err(ProtocolError::OutOfRange { field: "eye_pos" })
        );
    }

    // 3. ThrowGrenade (0x0F): eye_pos world bounds
    let valid_grenade = ThrowGrenadeMsg {
        grenade_id: "m67".into(),
        action: 2,
        eye_pos: [10.0, 65.0, -15.0],
        throw_dir: [0.0, 0.25, -0.968],
    };
    let valid_grenade_bytes =
        encode_client(&ClientMessage::ThrowGrenade(valid_grenade.clone())).unwrap();
    let grenade_eye_off = valid_grenade_bytes.len() - 36;
    assert_eq!(grenade_eye_off, 9);
    for bad_coord in [1e200_f64, 33_000_000.0, -33_000_000.0] {
        let mut m = valid_grenade.clone();
        m.eye_pos[2] = bad_coord;
        assert_eq!(
            encode_client(&ClientMessage::ThrowGrenade(m)),
            Err(ProtocolError::OutOfRange { field: "eye_pos" })
        );
        let mut raw = valid_grenade_bytes.clone();
        raw[grenade_eye_off + 16..grenade_eye_off + 24].copy_from_slice(&bad_coord.to_be_bytes());
        assert_eq!(
            decode_client(&raw),
            Err(ProtocolError::OutOfRange { field: "eye_pos" })
        );
    }

    // 4. UavCommand (0x0E): new_target_pos world bounds
    let valid_cmd = UavCommandMsg {
        uav_id: 42,
        action: 1,
        new_target_pos: Some([100.0, 64.0, -200.0]),
    };
    let valid_cmd_bytes = encode_client(&ClientMessage::UavCommand(valid_cmd)).unwrap();
    assert_eq!(valid_cmd_bytes.len(), 33);
    for bad_coord in [1e200_f64, 33_000_000.0, -33_000_000.0] {
        let mut m = valid_cmd;
        m.new_target_pos = Some([bad_coord, 64.0, -200.0]);
        assert_eq!(
            encode_client(&ClientMessage::UavCommand(m)),
            Err(ProtocolError::OutOfRange {
                field: "new_target_pos"
            })
        );
        let mut raw = valid_cmd_bytes.clone();
        raw[9..17].copy_from_slice(&bad_coord.to_be_bytes());
        assert_eq!(
            decode_client(&raw),
            Err(ProtocolError::OutOfRange {
                field: "new_target_pos"
            })
        );
    }

    // 5. UavLaunchOrder (0x0D): target_pos & waypoint x/z world bounds
    let valid_launch = UavLaunchOrderMsg {
        launcher_id: 11,
        uav_spec_id: "shahed_136".into(),
        terminal_mode: 0,
        default_cruise_alt_m: 80.0,
        dive_angle_deg: 48.0,
        orbit_radius_m: 120.0,
        waypoints: vec![UavWaypointEntry {
            x: 100.0,
            z: -200.0,
            cruise_alt_m: 80.0,
        }],
        target_pos: [500.0, 64.0, -500.0],
    };
    let valid_launch_bytes =
        encode_client(&ClientMessage::UavLaunchOrder(valid_launch.clone())).unwrap();
    let target_off = valid_launch_bytes.len() - 24;
    let wp_x_off = valid_launch_bytes.len() - 44;
    let wp_z_off = valid_launch_bytes.len() - 36;
    for bad_coord in [1e200_f64, 33_000_000.0, -33_000_000.0] {
        let mut m = valid_launch.clone();
        m.target_pos[1] = bad_coord;
        assert_eq!(
            encode_client(&ClientMessage::UavLaunchOrder(m)),
            Err(ProtocolError::OutOfRange {
                field: "target_pos"
            })
        );
        let mut raw_t = valid_launch_bytes.clone();
        raw_t[target_off + 8..target_off + 16].copy_from_slice(&bad_coord.to_be_bytes());
        assert_eq!(
            decode_client(&raw_t),
            Err(ProtocolError::OutOfRange {
                field: "target_pos"
            })
        );

        let mut m_wp_x = valid_launch.clone();
        m_wp_x.waypoints[0].x = bad_coord;
        assert_eq!(
            encode_client(&ClientMessage::UavLaunchOrder(m_wp_x)),
            Err(ProtocolError::OutOfRange { field: "x" })
        );
        let mut raw_x = valid_launch_bytes.clone();
        raw_x[wp_x_off..wp_x_off + 8].copy_from_slice(&bad_coord.to_be_bytes());
        assert_eq!(
            decode_client(&raw_x),
            Err(ProtocolError::OutOfRange { field: "x" })
        );

        let mut m_wp_z = valid_launch.clone();
        m_wp_z.waypoints[0].z = bad_coord;
        assert_eq!(
            encode_client(&ClientMessage::UavLaunchOrder(m_wp_z)),
            Err(ProtocolError::OutOfRange { field: "z" })
        );
        let mut raw_z = valid_launch_bytes.clone();
        raw_z[wp_z_off..wp_z_off + 8].copy_from_slice(&bad_coord.to_be_bytes());
        assert_eq!(
            decode_client(&raw_z),
            Err(ProtocolError::OutOfRange { field: "z" })
        );
    }

    // 6. VehicleInput (0x01): throttle & steer in [-1.0, 1.0]
    let mut boundary_in = sample_vehicle_input();
    boundary_in.throttle = -1.0;
    boundary_in.steer = 1.0;
    let valid_in_bytes = encode_client(&ClientMessage::VehicleInput(boundary_in.clone())).unwrap();
    assert_eq!(
        decode_client(&valid_in_bytes),
        Ok(ClientMessage::VehicleInput(boundary_in))
    );
    for bad_throttle in [5.0_f32, -1.01, 1.01] {
        let mut m = sample_vehicle_input();
        m.throttle = bad_throttle;
        assert_eq!(
            encode_client(&ClientMessage::VehicleInput(m)),
            Err(ProtocolError::OutOfRange { field: "throttle" })
        );
        let mut raw = valid_in_bytes.clone();
        raw[11..15].copy_from_slice(&bad_throttle.to_be_bytes());
        assert_eq!(
            decode_client(&raw),
            Err(ProtocolError::OutOfRange { field: "throttle" })
        );
    }
    for bad_steer in [-2.0_f32, 1.5, -1.01] {
        let mut m = sample_vehicle_input();
        m.steer = bad_steer;
        assert_eq!(
            encode_client(&ClientMessage::VehicleInput(m)),
            Err(ProtocolError::OutOfRange { field: "steer" })
        );
        let mut raw = valid_in_bytes.clone();
        raw[15..19].copy_from_slice(&bad_steer.to_be_bytes());
        assert_eq!(
            decode_client(&raw),
            Err(ProtocolError::OutOfRange { field: "steer" })
        );
    }

    // 7. StrategicViewCenter (0x20): radius <= 64
    let max_svc = ClientMessage::StrategicViewCenter(StrategicViewCenterMsg {
        active: true,
        chunk_x: 10,
        chunk_z: -20,
        radius: 64,
    });
    let svc_bytes = encode_client(&max_svc).expect("radius=64 should encode");
    assert_eq!(svc_bytes.len(), 13);
    assert_eq!(decode_client(&svc_bytes), Ok(max_svc));
    for bad_radius in [65_u8, 255] {
        assert_eq!(
            encode_client(&ClientMessage::StrategicViewCenter(
                StrategicViewCenterMsg {
                    active: true,
                    chunk_x: 10,
                    chunk_z: -20,
                    radius: bad_radius,
                }
            )),
            Err(ProtocolError::LimitExceeded {
                field: "radius",
                len: usize::from(bad_radius),
                max: 64,
            })
        );
        let mut raw = svc_bytes.clone();
        raw[12] = bad_radius;
        assert_eq!(
            decode_client(&raw),
            Err(ProtocolError::LimitExceeded {
                field: "radius",
                len: usize::from(bad_radius),
                max: 64,
            })
        );
    }

    // 8. ManualQuadrantInput (0x09): finite and bounded deltas (|delta| <= TAU)
    let valid_quad = ManualQuadrantInputMsg {
        vehicle_id: 7,
        charge_index: 2,
        arc: 1,
        salvo_count: 6,
        azimuth_delta_rad: std::f32::consts::TAU,
        elevation_delta_rad: -std::f32::consts::TAU,
    };
    let valid_quad_bytes = encode_client(&ClientMessage::ManualQuadrantInput(valid_quad)).unwrap();
    assert_eq!(valid_quad_bytes.len(), 18);
    assert_eq!(
        decode_client(&valid_quad_bytes),
        Ok(ClientMessage::ManualQuadrantInput(valid_quad))
    );
    for bad_delta in [10.0_f32, -10.0, 400.0] {
        let mut m_az = valid_quad;
        m_az.azimuth_delta_rad = bad_delta;
        assert_eq!(
            encode_client(&ClientMessage::ManualQuadrantInput(m_az)),
            Err(ProtocolError::OutOfRange {
                field: "azimuth_delta_rad"
            })
        );
        let mut raw_az = valid_quad_bytes.clone();
        raw_az[10..14].copy_from_slice(&bad_delta.to_be_bytes());
        assert_eq!(
            decode_client(&raw_az),
            Err(ProtocolError::OutOfRange {
                field: "azimuth_delta_rad"
            })
        );

        let mut m_el = valid_quad;
        m_el.elevation_delta_rad = bad_delta;
        assert_eq!(
            encode_client(&ClientMessage::ManualQuadrantInput(m_el)),
            Err(ProtocolError::OutOfRange {
                field: "elevation_delta_rad"
            })
        );
        let mut raw_el = valid_quad_bytes.clone();
        raw_el[14..18].copy_from_slice(&bad_delta.to_be_bytes());
        assert_eq!(
            decode_client(&raw_el),
            Err(ProtocolError::OutOfRange {
                field: "elevation_delta_rad"
            })
        );
    }
    for bad_nf in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut m_el = valid_quad;
        m_el.elevation_delta_rad = bad_nf;
        assert_eq!(
            encode_client(&ClientMessage::ManualQuadrantInput(m_el)),
            Err(ProtocolError::NonFiniteFloat {
                field: "elevation_delta_rad"
            })
        );
        let mut raw_el = valid_quad_bytes.clone();
        raw_el[14..18].copy_from_slice(&bad_nf.to_be_bytes());
        assert_eq!(
            decode_client(&raw_el),
            Err(ProtocolError::NonFiniteFloat {
                field: "elevation_delta_rad"
            })
        );
    }

    // 9. PlayerVocalEvent (0x3A): accepts vocal_kind 15..=20 (incl. VOCAL_COMBAT_DEATH), rejects 21
    for kind in VOCAL_COMBAT_HEARD_SQUAD..=VOCAL_COMBAT_DEATH {
        let vocal = ServerMessage::PlayerVocalEvent(PlayerVocalEventMsg {
            entity_id: 99,
            vocal_kind: kind,
            intensity_q: 180,
            pos: [12.5, 64.0, -3.25],
        });
        let bytes = encode_server(&vocal).expect("vocal_kind <= 20 should encode");
        assert_eq!(decode_server(&bytes), Ok(vocal));
    }
    let death_vocal = ServerMessage::PlayerVocalEvent(PlayerVocalEventMsg {
        entity_id: 99,
        vocal_kind: VOCAL_COMBAT_DEATH,
        intensity_q: 255,
        pos: [12.5, 64.0, -3.25],
    });
    let death_bytes = encode_server(&death_vocal).expect("VOCAL_COMBAT_DEATH encodes");
    assert_eq!(death_bytes.len(), 33);
    assert_eq!(decode_server(&death_bytes), Ok(death_vocal));

    assert_eq!(
        encode_server(&ServerMessage::PlayerVocalEvent(PlayerVocalEventMsg {
            entity_id: 99,
            vocal_kind: 21,
            intensity_q: 100,
            pos: [0.0, 64.0, 0.0],
        })),
        Err(ProtocolError::InvalidTag {
            field: "vocal_kind",
            value: 21,
        })
    );
    let mut raw_bad_vocal = death_bytes;
    raw_bad_vocal[7] = 21;
    assert_eq!(
        decode_server(&raw_bad_vocal),
        Err(ProtocolError::InvalidTag {
            field: "vocal_kind",
            value: 21,
        })
    );
}

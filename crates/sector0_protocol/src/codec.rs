use thiserror::Error;

use crate::PROTOCOL_VERSION;
use crate::limits::*;
use crate::messages::*;

/// Errors returned while encoding or decoding `sector0:v1` frames.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProtocolError {
    #[error("frame too large: {len} bytes (max {max})")]
    FrameTooLarge { len: usize, max: usize },
    #[error("unexpected end of frame")]
    UnexpectedEof,
    #[error("unsupported protocol version: expected {expected}, got {got}")]
    UnsupportedVersion { expected: u16, got: u16 },
    #[error("unknown message discriminant: {0}")]
    UnknownDiscriminant(u8),
    #[error("invalid tag for {field}: {value}")]
    InvalidTag { field: &'static str, value: u8 },
    #[error("limit exceeded for {field}: {len} > {max}")]
    LimitExceeded {
        field: &'static str,
        len: usize,
        max: usize,
    },
    #[error("non-finite float in {field}")]
    NonFiniteFloat { field: &'static str },
    #[error("float out of range in {field}")]
    OutOfRange { field: &'static str },
    #[error("invalid UTF-8 string in {field}")]
    InvalidUtf8 { field: &'static str },
    #[error("trailing unread bytes: {0}")]
    TrailingBytes(usize),
}

/// Encode a `ClientMessage` into a versioned big-endian `sector0:v1` frame.
pub fn encode_client(msg: &ClientMessage) -> Result<Vec<u8>, ProtocolError> {
    let mut w = Writer::new(MAX_SERVERBOUND_FRAME);
    w.write_u16(PROTOCOL_VERSION);
    match msg {
        ClientMessage::VehicleInput(m) => {
            w.write_u8(0x01);
            w.write_u32(m.vehicle_id);
            w.write_u32(m.seq);
            w.write_f32("throttle", m.throttle)?;
            w.write_f32("steer", m.steer)?;
            w.write_bool(m.brake);
            w.write_vec3_f32("aim_world", m.aim_world)?;
            w.write_bool(m.fire_primary);
            w.write_bool(m.fire_secondary);
            w.write_u8(m.selected_ammo_slot);
            w.write_bool(m.headlights_on);
            w.write_bool(m.stabilizer_on);
            w.write_u8(m.optic_mode as u8);
            w.write_u8(m.optic_zoom_index);
            w.write_bool(m.repair_requested);
            w.write_bool(m.ess_on);
            w.write_bool(m.ir_spotlight_on);
            w.write_bool(m.hunter_killer_active);
            w.write_bool(m.commander_slew_requested);
            w.write_vec3_f32("commander_aim_world", m.commander_aim_world)?;
        }
        ClientMessage::SeatAction(m) => {
            w.write_u8(0x02);
            w.write_u8(m.kind as u8);
            w.write_u32(m.vehicle_id);
            w.write_str("seat_id", &m.seat_id)?;
        }
        ClientMessage::LrfPing(m) => {
            w.write_u8(0x03);
            w.write_u32(m.vehicle_id);
            w.write_vec3_f32("aim_world", m.aim_world)?;
        }
        ClientMessage::SmokeDeploy => w.write_u8(0x04),
        ClientMessage::FireExtinguisher => w.write_u8(0x05),
    }
    w.finish()
}

/// Decode a versioned big-endian `sector0:v1` serverbound frame.
pub fn decode_client(bytes: &[u8]) -> Result<ClientMessage, ProtocolError> {
    let mut r = Reader::new(bytes, MAX_SERVERBOUND_FRAME)?;
    let version = r.read_u16()?;
    if version != PROTOCOL_VERSION {
        return Err(ProtocolError::UnsupportedVersion {
            expected: PROTOCOL_VERSION,
            got: version,
        });
    }
    let disc = r.read_u8()?;
    let msg = match disc {
        0x01 => ClientMessage::VehicleInput(VehicleInputMsg {
            vehicle_id: r.read_u32()?,
            seq: r.read_u32()?,
            throttle: r.read_f32("throttle")?,
            steer: r.read_f32("steer")?,
            brake: r.read_bool("brake")?,
            aim_world: r.read_vec3_f32("aim_world")?,
            fire_primary: r.read_bool("fire_primary")?,
            fire_secondary: r.read_bool("fire_secondary")?,
            selected_ammo_slot: r.read_u8()?,
            headlights_on: r.read_bool("headlights_on")?,
            stabilizer_on: r.read_bool("stabilizer_on")?,
            optic_mode: OpticMode::try_from(r.read_u8()?)?,
            optic_zoom_index: r.read_u8()?,
            repair_requested: r.read_bool("repair_requested")?,
            ess_on: r.read_bool("ess_on")?,
            ir_spotlight_on: r.read_bool("ir_spotlight_on")?,
            hunter_killer_active: r.read_bool("hunter_killer_active")?,
            commander_slew_requested: r.read_bool("commander_slew_requested")?,
            commander_aim_world: r.read_vec3_f32("commander_aim_world")?,
        }),
        0x02 => ClientMessage::SeatAction(SeatActionMsg {
            kind: SeatActionKind::try_from(r.read_u8()?)?,
            vehicle_id: r.read_u32()?,
            seat_id: r.read_str("seat_id")?,
        }),
        0x03 => ClientMessage::LrfPing(LrfPingMsg {
            vehicle_id: r.read_u32()?,
            aim_world: r.read_vec3_f32("aim_world")?,
        }),
        0x04 => ClientMessage::SmokeDeploy,
        0x05 => ClientMessage::FireExtinguisher,
        _ => return Err(ProtocolError::UnknownDiscriminant(disc)),
    };
    r.finish()?;
    Ok(msg)
}

/// Encode a `ServerMessage` into a versioned big-endian `sector0:v1` frame.
pub fn encode_server(msg: &ServerMessage) -> Result<Vec<u8>, ProtocolError> {
    let mut w = Writer::new(MAX_CLIENTBOUND_FRAME);
    w.write_u16(PROTOCOL_VERSION);
    match msg {
        ServerMessage::VehicleSpawn(m) => {
            w.write_u8(0x01);
            w.write_u32(m.vehicle_id);
            w.write_str("spec_id", &m.spec_id)?;
            w.write_vec3_f64("pos", m.pos)?;
            w.write_f32("yaw_rad", m.yaw_rad)?;
            w.write_f32("pitch_rad", m.pitch_rad)?;
            w.write_f32("roll_rad", m.roll_rad)?;
            w.write_f32("turret_yaw_rad", m.turret_yaw_rad)?;
            w.write_f32("turret_pitch_rad", m.turret_pitch_rad)?;
            w.write_f32("rcws_yaw_rad", m.rcws_yaw_rad)?;
            w.write_f32("rcws_pitch_rad", m.rcws_pitch_rad)?;
        }
        ServerMessage::VehicleDespawn(id) => {
            w.write_u8(0x02);
            w.write_u32(*id);
        }
        ServerMessage::VehicleState(m) => {
            w.write_u8(0x03);
            encode_vehicle_state(&mut w, m)?;
        }
        ServerMessage::ProjectileSpawn(m) => {
            w.write_u8(0x04);
            w.write_u32(m.projectile_id);
            w.write_u32(m.owner_vehicle_id);
            w.write_str("shell_id", &m.shell_id)?;
            w.write_vec3_f64("origin", m.origin)?;
            w.write_vec3_f32("velocity", m.velocity)?;
            w.write_f32("caliber_mm", m.caliber_mm)?;
        }
        ServerMessage::ProjectileImpact(m) => {
            w.write_u8(0x05);
            w.write_u32(m.projectile_id);
            w.write_vec3_f64("pos", m.pos)?;
            w.write_vec3_f32("normal", m.normal)?;
            w.write_u8(m.kind as u8);
            w.write_opt(m.hit_vehicle_id, |w, id| {
                w.write_u32(id);
                Ok(())
            })?;
        }
        ServerMessage::XRayHit(m) => {
            w.write_u8(0x06);
            encode_xray_hit(&mut w, m)?;
        }
        ServerMessage::TurretDetach(m) => {
            w.write_u8(0x07);
            w.write_u32(m.vehicle_id);
            w.write_vec3_f64("pos", m.pos)?;
            w.write_vec3_f32("linear_vel", m.linear_vel)?;
            w.write_vec3_f32("angular_vel", m.angular_vel)?;
            w.write_f32("yaw_rad", m.yaw_rad)?;
            w.write_f32("pitch_rad", m.pitch_rad)?;
            w.write_f32("roll_rad", m.roll_rad)?;
        }
        ServerMessage::SmokeCloud(m) => {
            w.write_u8(0x08);
            w.write_u32(m.cloud_id);
            w.write_u32(m.vehicle_id);
            w.write_vec3_f64("center", m.center)?;
            w.write_vec3_f32("velocity", m.velocity)?;
            w.write_f32("radius_m", m.radius_m)?;
            w.write_f32("duration_s", m.duration_s)?;
            w.write_bool(m.blocks_thermal);
        }
        ServerMessage::BlockDecalBatch(m) => {
            w.write_u8(0x09);
            w.write_slice("decals", &m.decals, MAX_DECAL_BATCH, |w, d| {
                w.write_vec3_i32(d.pos);
                w.write_u8(d.face);
                w.write_u8(d.kind as u8);
                Ok(())
            })?;
        }
        ServerMessage::MedicalState(m) => {
            w.write_u8(0x0A);
            w.write_u32(m.entity_id);
            w.write_u8(m.life_state as u8);
            w.write_f32("bleedout_s", m.bleedout_s)?;
            w.write_f32("movement_speed_mult", m.movement_speed_mult)?;
            w.write_f32("aim_sway_mult", m.aim_sway_mult)?;
            for z in &m.zones {
                w.write_u8(z.zone as u8);
                w.write_f32("zone_hp", z.hp)?;
                w.write_f32("zone_max_hp", z.max_hp)?;
                w.write_bool(z.fractured);
                w.write_bool(z.bleeding);
            }
        }
        ServerMessage::CorpseRagdoll(m) => {
            w.write_u8(0x0B);
            w.write_u32(m.entity_id);
            w.write_vec3_f64("pos", m.pos)?;
            w.write_vec3_f32("impulse", m.impulse)?;
            w.write_u8(m.dismemberment as u8);
            w.write_opt(m.destroyed_zone, |w, z| {
                w.write_u8(z as u8);
                Ok(())
            })?;
            w.write_bool(m.spawn_blood_pool);
        }
        ServerMessage::SeatOccupancy(m) => {
            w.write_u8(0x0C);
            w.write_u32(m.vehicle_id);
            w.write_slice("occupants", &m.occupants, MAX_SEAT_OCCUPANTS, |w, entry| {
                w.write_str("seat_id", &entry.seat_id)?;
                w.write_u32(entry.player_entity_id);
                Ok(())
            })?;
        }
        ServerMessage::RagdollNpcBatch(m) => {
            w.write_u8(0x0D);
            encode_ragdoll_npc_batch(&mut w, m)?;
        }
        ServerMessage::RagdollNpcDespawn(npc_id) => {
            w.write_u8(0x0E);
            w.write_u32(*npc_id);
        }
        ServerMessage::VehicleHitDecal(m) => {
            w.write_u8(0x0F);
            w.write_u32(m.vehicle_id);
            w.write_str("parent_bone", &m.parent_bone)?;
            w.write_vec3_f32("local_pos", m.local_pos)?;
            w.write_vec3_f32("local_normal", m.local_normal)?;
            w.write_f32("caliber_mm", m.caliber_mm)?;
            w.write_u8(m.kind as u8);
        }
        ServerMessage::VehicleCue(m) => {
            w.write_u8(0x10);
            w.write_u32(m.vehicle_id);
            match m.kind {
                VehicleCueKind::BarrelBlockThud => w.write_u8(0),
                VehicleCueKind::EraDetonate => w.write_u8(1),
                VehicleCueKind::TrackSnap => w.write_u8(2),
                VehicleCueKind::ConcussionNonPen => w.write_u8(3),
                VehicleCueKind::CookoffPop => w.write_u8(4),
                VehicleCueKind::CrewVoice(voice) => {
                    w.write_u8(5);
                    w.write_u8(voice as u8);
                }
            }
            w.write_vec3_f64("pos", m.pos)?;
            w.write_f32("intensity", m.intensity)?;
        }
    }
    w.finish()
}

/// Decode a versioned big-endian `sector0:v1` clientbound frame.
pub fn decode_server(bytes: &[u8]) -> Result<ServerMessage, ProtocolError> {
    let mut r = Reader::new(bytes, MAX_CLIENTBOUND_FRAME)?;
    let version = r.read_u16()?;
    if version != PROTOCOL_VERSION {
        return Err(ProtocolError::UnsupportedVersion {
            expected: PROTOCOL_VERSION,
            got: version,
        });
    }
    let disc = r.read_u8()?;
    let msg = match disc {
        0x01 => ServerMessage::VehicleSpawn(VehicleSpawnMsg {
            vehicle_id: r.read_u32()?,
            spec_id: r.read_str("spec_id")?,
            pos: r.read_vec3_f64("pos")?,
            yaw_rad: r.read_f32("yaw_rad")?,
            pitch_rad: r.read_f32("pitch_rad")?,
            roll_rad: r.read_f32("roll_rad")?,
            turret_yaw_rad: r.read_f32("turret_yaw_rad")?,
            turret_pitch_rad: r.read_f32("turret_pitch_rad")?,
            rcws_yaw_rad: r.read_f32("rcws_yaw_rad")?,
            rcws_pitch_rad: r.read_f32("rcws_pitch_rad")?,
        }),
        0x02 => ServerMessage::VehicleDespawn(r.read_u32()?),
        0x03 => ServerMessage::VehicleState(decode_vehicle_state(&mut r)?),
        0x04 => ServerMessage::ProjectileSpawn(ProjectileSpawnMsg {
            projectile_id: r.read_u32()?,
            owner_vehicle_id: r.read_u32()?,
            shell_id: r.read_str("shell_id")?,
            origin: r.read_vec3_f64("origin")?,
            velocity: r.read_vec3_f32("velocity")?,
            caliber_mm: r.read_f32("caliber_mm")?,
        }),
        0x05 => ServerMessage::ProjectileImpact(ProjectileImpactMsg {
            projectile_id: r.read_u32()?,
            pos: r.read_vec3_f64("pos")?,
            normal: r.read_vec3_f32("normal")?,
            kind: ImpactKind::try_from(r.read_u8()?)?,
            hit_vehicle_id: r.read_opt("hit_vehicle_id", |r| r.read_u32())?,
        }),
        0x06 => ServerMessage::XRayHit(decode_xray_hit(&mut r)?),
        0x07 => ServerMessage::TurretDetach(TurretDetachMsg {
            vehicle_id: r.read_u32()?,
            pos: r.read_vec3_f64("pos")?,
            linear_vel: r.read_vec3_f32("linear_vel")?,
            angular_vel: r.read_vec3_f32("angular_vel")?,
            yaw_rad: r.read_f32("yaw_rad")?,
            pitch_rad: r.read_f32("pitch_rad")?,
            roll_rad: r.read_f32("roll_rad")?,
        }),
        0x08 => ServerMessage::SmokeCloud(SmokeCloudMsg {
            cloud_id: r.read_u32()?,
            vehicle_id: r.read_u32()?,
            center: r.read_vec3_f64("center")?,
            velocity: r.read_vec3_f32("velocity")?,
            radius_m: r.read_f32("radius_m")?,
            duration_s: r.read_f32("duration_s")?,
            blocks_thermal: r.read_bool("blocks_thermal")?,
        }),
        0x09 => ServerMessage::BlockDecalBatch(BlockDecalBatchMsg {
            decals: r.read_vec("decals", MAX_DECAL_BATCH, |r| {
                Ok(BlockDecalEntry {
                    pos: r.read_vec3_i32()?,
                    face: r.read_u8()?,
                    kind: DecalKind::try_from(r.read_u8()?)?,
                })
            })?,
        }),
        0x0A => ServerMessage::MedicalState(decode_medical_state(&mut r)?),
        0x0B => ServerMessage::CorpseRagdoll(CorpseRagdollMsg {
            entity_id: r.read_u32()?,
            pos: r.read_vec3_f64("pos")?,
            impulse: r.read_vec3_f32("impulse")?,
            dismemberment: DismembermentKind::try_from(r.read_u8()?)?,
            destroyed_zone: r.read_opt("destroyed_zone", |r| BodyZone::try_from(r.read_u8()?))?,
            spawn_blood_pool: r.read_bool("spawn_blood_pool")?,
        }),
        0x0C => ServerMessage::SeatOccupancy(SeatOccupancyMsg {
            vehicle_id: r.read_u32()?,
            occupants: r.read_vec("occupants", MAX_SEAT_OCCUPANTS, |r| {
                Ok(SeatOccupantEntry {
                    seat_id: r.read_str("seat_id")?,
                    player_entity_id: r.read_u32()?,
                })
            })?,
        }),
        0x0D => ServerMessage::RagdollNpcBatch(decode_ragdoll_npc_batch(&mut r)?),
        0x0E => ServerMessage::RagdollNpcDespawn(r.read_u32()?),
        0x0F => ServerMessage::VehicleHitDecal(VehicleHitDecalMsg {
            vehicle_id: r.read_u32()?,
            parent_bone: r.read_str("parent_bone")?,
            local_pos: r.read_vec3_f32("local_pos")?,
            local_normal: r.read_vec3_f32("local_normal")?,
            caliber_mm: r.read_f32("caliber_mm")?,
            kind: ImpactKind::try_from(r.read_u8()?)?,
        }),
        0x10 => {
            let vehicle_id = r.read_u32()?;
            let cue_tag = r.read_u8()?;
            let kind = match cue_tag {
                0 => VehicleCueKind::BarrelBlockThud,
                1 => VehicleCueKind::EraDetonate,
                2 => VehicleCueKind::TrackSnap,
                3 => VehicleCueKind::ConcussionNonPen,
                4 => VehicleCueKind::CookoffPop,
                5 => VehicleCueKind::CrewVoice(CrewVoiceKind::try_from(r.read_u8()?)?),
                value => {
                    return Err(ProtocolError::InvalidTag {
                        field: "vehicle_cue_kind",
                        value,
                    });
                }
            };
            let pos = r.read_vec3_f64("pos")?;
            let intensity = r.read_f32("intensity")?;
            ServerMessage::VehicleCue(VehicleCueMsg {
                vehicle_id,
                kind,
                pos,
                intensity,
            })
        }
        _ => return Err(ProtocolError::UnknownDiscriminant(disc)),
    };
    r.finish()?;
    Ok(msg)
}

fn encode_vehicle_state(w: &mut Writer, m: &VehicleStateMsg) -> Result<(), ProtocolError> {
    w.write_u32(m.vehicle_id);
    w.write_u32(m.tick);
    w.write_vec3_f64("pos", m.pos)?;
    w.write_vec3_f32("vel", m.vel)?;
    w.write_f32("yaw_rad", m.yaw_rad)?;
    w.write_f32("pitch_rad", m.pitch_rad)?;
    w.write_f32("roll_rad", m.roll_rad)?;
    w.write_f32("turret_yaw_rad", m.turret_yaw_rad)?;
    w.write_f32("turret_pitch_rad", m.turret_pitch_rad)?;
    w.write_f32("rcws_yaw_rad", m.rcws_yaw_rad)?;
    w.write_f32("rcws_pitch_rad", m.rcws_pitch_rad)?;
    w.write_i8(m.gear);
    w.write_f32("engine_rpm", m.engine_rpm)?;
    w.write_slice(
        "left_wheel_offsets",
        &m.left_wheel_offsets,
        MAX_WHEELS_PER_SIDE,
        |w, &v| w.write_f32("left_wheel_offset", v),
    )?;
    w.write_slice(
        "right_wheel_offsets",
        &m.right_wheel_offsets,
        MAX_WHEELS_PER_SIDE,
        |w, &v| w.write_f32("right_wheel_offset", v),
    )?;
    w.write_f32("left_track_distance", m.left_track_distance)?;
    w.write_f32("right_track_distance", m.right_track_distance)?;
    w.write_f32("left_slip", m.left_slip)?;
    w.write_f32("right_slip", m.right_slip)?;
    w.write_slice("barrel_heat", &m.barrel_heat, MAX_BARREL_HEATS, |w, &v| {
        w.write_f32("barrel_heat", v)
    })?;
    w.write_opt(m.lrf_distance_m, |w, v| w.write_f32("lrf_distance_m", v))?;
    w.write_f32("reload_progress", m.reload_progress)?;
    w.write_opt(m.crew_swap_timer_s, |w, v| {
        w.write_f32("crew_swap_timer_s", v)
    })?;
    w.write_u16(m.flags);
    w.write_u8(m.selected_ammo_slot);
    w.write_u16(m.bustle_ammo_count);
    w.write_u16(m.hull_ammo_count);
    w.write_u8(m.smoke_charges);
    w.write_u8(m.fpe_charges);
    w.write_u8(m.crew_alive_mask);
    w.write_slice(
        "module_health",
        &m.module_health,
        MAX_MODULE_STATES,
        |w, entry| {
            w.write_str("module_id", &entry.id)?;
            w.write_f32("hp_ratio", entry.hp_ratio)?;
            w.write_bool(entry.destroyed);
            Ok(())
        },
    )?;
    w.write_u8(m.loaded_ammo_slot);
    w.write_slice(
        "per_slot_ammo",
        &m.per_slot_ammo,
        MAX_AMMO_SLOTS,
        |w, &v| {
            w.write_u16(v);
            Ok(())
        },
    )?;
    w.write_slice("mg_mag_ammo", &m.mg_mag_ammo, MAX_WEAPONS, |w, &v| {
        w.write_u16(v);
        Ok(())
    })?;
    w.write_slice(
        "mg_reserve_ammo",
        &m.mg_reserve_ammo,
        MAX_WEAPONS,
        |w, &v| {
            w.write_u16(v);
            Ok(())
        },
    )?;
    w.write_slice(
        "mg_reload_progress",
        &m.mg_reload_progress,
        MAX_WEAPONS,
        |w, &v| w.write_f32("mg_reload_progress", v),
    )?;
    w.write_u32(m.era_depleted_mask);
    w.write_f32("repair_progress", m.repair_progress)?;
    w.write_opt(m.lrf_zero_m, |w, v| w.write_f32("lrf_zero_m", v))?;
    w.write_u64(m.destroyed_deco_mask);
    Ok(())
}

fn decode_vehicle_state(r: &mut Reader<'_>) -> Result<VehicleStateMsg, ProtocolError> {
    Ok(VehicleStateMsg {
        vehicle_id: r.read_u32()?,
        tick: r.read_u32()?,
        pos: r.read_vec3_f64("pos")?,
        vel: r.read_vec3_f32("vel")?,
        yaw_rad: r.read_f32("yaw_rad")?,
        pitch_rad: r.read_f32("pitch_rad")?,
        roll_rad: r.read_f32("roll_rad")?,
        turret_yaw_rad: r.read_f32("turret_yaw_rad")?,
        turret_pitch_rad: r.read_f32("turret_pitch_rad")?,
        rcws_yaw_rad: r.read_f32("rcws_yaw_rad")?,
        rcws_pitch_rad: r.read_f32("rcws_pitch_rad")?,
        gear: r.read_i8()?,
        engine_rpm: r.read_f32("engine_rpm")?,
        left_wheel_offsets: r.read_vec("left_wheel_offsets", MAX_WHEELS_PER_SIDE, |r| {
            r.read_f32("left_wheel_offset")
        })?,
        right_wheel_offsets: r.read_vec("right_wheel_offsets", MAX_WHEELS_PER_SIDE, |r| {
            r.read_f32("right_wheel_offset")
        })?,
        left_track_distance: r.read_f32("left_track_distance")?,
        right_track_distance: r.read_f32("right_track_distance")?,
        left_slip: r.read_f32("left_slip")?,
        right_slip: r.read_f32("right_slip")?,
        barrel_heat: r.read_vec("barrel_heat", MAX_BARREL_HEATS, |r| {
            r.read_f32("barrel_heat")
        })?,
        lrf_distance_m: r.read_opt("lrf_distance_m", |r| r.read_f32("lrf_distance_m"))?,
        reload_progress: r.read_f32("reload_progress")?,
        crew_swap_timer_s: r.read_opt("crew_swap_timer_s", |r| r.read_f32("crew_swap_timer_s"))?,
        flags: r.read_u16()?,
        selected_ammo_slot: r.read_u8()?,
        bustle_ammo_count: r.read_u16()?,
        hull_ammo_count: r.read_u16()?,
        smoke_charges: r.read_u8()?,
        fpe_charges: r.read_u8()?,
        crew_alive_mask: r.read_u8()?,
        module_health: r.read_vec("module_health", MAX_MODULE_STATES, |r| {
            Ok(ModuleStatusEntry {
                id: r.read_str("module_id")?,
                hp_ratio: r.read_f32("hp_ratio")?,
                destroyed: r.read_bool("destroyed")?,
            })
        })?,
        loaded_ammo_slot: r.read_u8()?,
        per_slot_ammo: r.read_vec("per_slot_ammo", MAX_AMMO_SLOTS, |r| r.read_u16())?,
        mg_mag_ammo: r.read_vec("mg_mag_ammo", MAX_WEAPONS, |r| r.read_u16())?,
        mg_reserve_ammo: r.read_vec("mg_reserve_ammo", MAX_WEAPONS, |r| r.read_u16())?,
        mg_reload_progress: r.read_vec("mg_reload_progress", MAX_WEAPONS, |r| {
            r.read_f32("mg_reload_progress")
        })?,
        era_depleted_mask: r.read_u32()?,
        repair_progress: r.read_f32("repair_progress")?,
        lrf_zero_m: r.read_opt("lrf_zero_m", |r| r.read_f32("lrf_zero_m"))?,
        destroyed_deco_mask: r.read_u64()?,
    })
}

fn encode_xray_hit(w: &mut Writer, m: &XRayHitMsg) -> Result<(), ProtocolError> {
    w.write_u32(m.target_vehicle_id);
    w.write_str("target_spec_id", &m.target_spec_id)?;
    w.write_str("shell_id", &m.shell_id)?;
    w.write_u8(m.impact_kind as u8);
    w.write_f32("target_turret_yaw_rad", m.target_turret_yaw_rad)?;
    w.write_f32("target_turret_pitch_rad", m.target_turret_pitch_rad)?;
    w.write_vec3_f32("entry_point", m.entry_point)?;
    w.write_slice("path_points", &m.path_points, MAX_PATH_POINTS, |w, &pt| {
        w.write_vec3_f32("path_point", pt)
    })?;
    w.write_slice("spall_rays", &m.spall_rays, MAX_SPALL_RAYS, |w, ray| {
        w.write_vec3_f32("spall_origin", ray.origin)?;
        w.write_vec3_f32("spall_end", ray.end)
    })?;
    w.write_slice(
        "module_deltas",
        &m.module_deltas,
        MAX_MODULE_DELTAS,
        |w, d| {
            w.write_str("module_id", &d.id)?;
            w.write_f32("new_hp", d.new_hp)?;
            w.write_f32("max_hp", d.max_hp)?;
            w.write_bool(d.destroyed);
            Ok(())
        },
    )?;
    w.write_f32("effective_armor_mm", m.effective_armor_mm)?;
    w.write_f32("penetration_mm", m.penetration_mm)?;
    w.write_bool(m.target_knocked_out);
    w.write_opt(m.aphe_burst_point, |w, pt| {
        w.write_vec3_f32("aphe_burst_point", pt)
    })?;
    w.write_bool(m.overpressure_kill);
    Ok(())
}

fn decode_xray_hit(r: &mut Reader<'_>) -> Result<XRayHitMsg, ProtocolError> {
    Ok(XRayHitMsg {
        target_vehicle_id: r.read_u32()?,
        target_spec_id: r.read_str("target_spec_id")?,
        shell_id: r.read_str("shell_id")?,
        impact_kind: ImpactKind::try_from(r.read_u8()?)?,
        target_turret_yaw_rad: r.read_f32("target_turret_yaw_rad")?,
        target_turret_pitch_rad: r.read_f32("target_turret_pitch_rad")?,
        entry_point: r.read_vec3_f32("entry_point")?,
        path_points: r.read_vec("path_points", MAX_PATH_POINTS, |r| {
            r.read_vec3_f32("path_point")
        })?,
        spall_rays: r.read_vec("spall_rays", MAX_SPALL_RAYS, |r| {
            Ok(SpallRay {
                origin: r.read_vec3_f32("spall_origin")?,
                end: r.read_vec3_f32("spall_end")?,
            })
        })?,
        module_deltas: r.read_vec("module_deltas", MAX_MODULE_DELTAS, |r| {
            Ok(ModuleDamageDelta {
                id: r.read_str("module_id")?,
                new_hp: r.read_f32("new_hp")?,
                max_hp: r.read_f32("max_hp")?,
                destroyed: r.read_bool("destroyed")?,
            })
        })?,
        effective_armor_mm: r.read_f32("effective_armor_mm")?,
        penetration_mm: r.read_f32("penetration_mm")?,
        target_knocked_out: r.read_bool("target_knocked_out")?,
        aphe_burst_point: r
            .read_opt("aphe_burst_point", |r| r.read_vec3_f32("aphe_burst_point"))?,
        overpressure_kill: r.read_bool("overpressure_kill")?,
    })
}

fn decode_medical_state(r: &mut Reader<'_>) -> Result<MedicalStateMsg, ProtocolError> {
    let entity_id = r.read_u32()?;
    let life_state = LifeStateKind::try_from(r.read_u8()?)?;
    let bleedout_s = r.read_f32("bleedout_s")?;
    let movement_speed_mult = r.read_f32("movement_speed_mult")?;
    let aim_sway_mult = r.read_f32("aim_sway_mult")?;
    let zones = [
        decode_zone(r)?,
        decode_zone(r)?,
        decode_zone(r)?,
        decode_zone(r)?,
        decode_zone(r)?,
        decode_zone(r)?,
        decode_zone(r)?,
    ];
    Ok(MedicalStateMsg {
        entity_id,
        life_state,
        bleedout_s,
        movement_speed_mult,
        aim_sway_mult,
        zones,
    })
}

fn decode_zone(r: &mut Reader<'_>) -> Result<ZoneHealthEntry, ProtocolError> {
    Ok(ZoneHealthEntry {
        zone: BodyZone::try_from(r.read_u8()?)?,
        hp: r.read_f32("zone_hp")?,
        max_hp: r.read_f32("zone_max_hp")?,
        fractured: r.read_bool("fractured")?,
        bleeding: r.read_bool("bleeding")?,
    })
}

fn validate_unit_progress(v: f32) -> Result<f32, ProtocolError> {
    if !v.is_finite() {
        return Err(ProtocolError::NonFiniteFloat {
            field: "anim_progress",
        });
    }
    if !(0.0..=1.0).contains(&v) {
        return Err(ProtocolError::OutOfRange {
            field: "anim_progress",
        });
    }
    Ok(v)
}

fn encode_ragdoll_npc_batch(w: &mut Writer, m: &RagdollNpcBatchMsg) -> Result<(), ProtocolError> {
    let len = m.npcs.len();
    if len > MAX_RAGDOLL_NPCS {
        return Err(ProtocolError::LimitExceeded {
            field: "npcs",
            len,
            max: MAX_RAGDOLL_NPCS,
        });
    }
    let count = u8::try_from(len).map_err(|_| ProtocolError::LimitExceeded {
        field: "npcs",
        len,
        max: MAX_RAGDOLL_NPCS,
    })?;
    w.write_u8(count);
    for entry in &m.npcs {
        w.write_u32(entry.npc_id);
        w.write_vec3_f64("pos", entry.pos)?;
        w.write_vec3_f32("vel", entry.vel)?;
        w.write_f32("yaw_rad", entry.yaw_rad)?;
        w.write_u8(entry.posture as u8);
        w.write_f32("lean_dir_rad", entry.lean_dir_rad)?;
        let anim_progress = validate_unit_progress(entry.anim_progress)?;
        w.write_f32("anim_progress", anim_progress)?;
        w.write_u8(entry.destroyed_zones_mask);
        w.write_vec3_f32("impulse", entry.impulse)?;
        w.write_u16(entry.event_seq);
    }
    Ok(())
}

fn decode_ragdoll_npc_batch(r: &mut Reader<'_>) -> Result<RagdollNpcBatchMsg, ProtocolError> {
    let count = usize::from(r.read_u8()?);
    if count > MAX_RAGDOLL_NPCS {
        return Err(ProtocolError::LimitExceeded {
            field: "npcs",
            len: count,
            max: MAX_RAGDOLL_NPCS,
        });
    }
    let mut npcs = Vec::with_capacity(count);
    for _ in 0..count {
        let npc_id = r.read_u32()?;
        let pos = r.read_vec3_f64("pos")?;
        let vel = r.read_vec3_f32("vel")?;
        let yaw_rad = r.read_f32("yaw_rad")?;
        let posture = NpcPosture::try_from(r.read_u8()?)?;
        let lean_dir_rad = r.read_f32("lean_dir_rad")?;
        let anim_progress = validate_unit_progress(r.read_f32("anim_progress")?)?;
        let destroyed_zones_mask = r.read_u8()?;
        let impulse = r.read_vec3_f32("impulse")?;
        let event_seq = r.read_u16()?;
        npcs.push(RagdollNpcEntry {
            npc_id,
            pos,
            vel,
            yaw_rad,
            posture,
            lean_dir_rad,
            anim_progress,
            destroyed_zones_mask,
            impulse,
            event_seq,
        });
    }
    Ok(RagdollNpcBatchMsg { npcs })
}

struct Writer {
    buf: Vec<u8>,
    max_frame: usize,
}

impl Writer {
    fn new(max_frame: usize) -> Self {
        Self {
            buf: Vec::with_capacity(64),
            max_frame,
        }
    }

    fn finish(self) -> Result<Vec<u8>, ProtocolError> {
        if self.buf.len() > self.max_frame {
            return Err(ProtocolError::FrameTooLarge {
                len: self.buf.len(),
                max: self.max_frame,
            });
        }
        Ok(self.buf)
    }

    fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    fn write_i8(&mut self, v: i8) {
        self.buf.push(v as u8);
    }

    fn write_bool(&mut self, v: bool) {
        self.buf.push(u8::from(v));
    }

    fn write_u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn write_u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn write_u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn write_i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    fn write_f32(&mut self, field: &'static str, v: f32) -> Result<(), ProtocolError> {
        if !v.is_finite() {
            return Err(ProtocolError::NonFiniteFloat { field });
        }
        self.buf.extend_from_slice(&v.to_be_bytes());
        Ok(())
    }

    fn write_f64(&mut self, field: &'static str, v: f64) -> Result<(), ProtocolError> {
        if !v.is_finite() {
            return Err(ProtocolError::NonFiniteFloat { field });
        }
        self.buf.extend_from_slice(&v.to_be_bytes());
        Ok(())
    }

    fn write_vec3_f32(&mut self, field: &'static str, v: [f32; 3]) -> Result<(), ProtocolError> {
        self.write_f32(field, v[0])?;
        self.write_f32(field, v[1])?;
        self.write_f32(field, v[2])
    }

    fn write_vec3_f64(&mut self, field: &'static str, v: [f64; 3]) -> Result<(), ProtocolError> {
        self.write_f64(field, v[0])?;
        self.write_f64(field, v[1])?;
        self.write_f64(field, v[2])
    }

    fn write_vec3_i32(&mut self, v: [i32; 3]) {
        self.write_i32(v[0]);
        self.write_i32(v[1]);
        self.write_i32(v[2]);
    }

    fn write_str(&mut self, field: &'static str, s: &str) -> Result<(), ProtocolError> {
        let len = s.len();
        if len > MAX_STR_LEN {
            return Err(ProtocolError::LimitExceeded {
                field,
                len,
                max: MAX_STR_LEN,
            });
        }
        let len_u16 = u16::try_from(len).map_err(|_| ProtocolError::LimitExceeded {
            field,
            len,
            max: MAX_STR_LEN,
        })?;
        self.write_u16(len_u16);
        self.buf.extend_from_slice(s.as_bytes());
        Ok(())
    }

    fn write_opt<T>(
        &mut self,
        opt: Option<T>,
        f: impl FnOnce(&mut Self, T) -> Result<(), ProtocolError>,
    ) -> Result<(), ProtocolError> {
        match opt {
            None => {
                self.write_u8(0);
                Ok(())
            }
            Some(v) => {
                self.write_u8(1);
                f(self, v)
            }
        }
    }

    fn write_slice<T>(
        &mut self,
        field: &'static str,
        items: &[T],
        max: usize,
        mut f: impl FnMut(&mut Self, &T) -> Result<(), ProtocolError>,
    ) -> Result<(), ProtocolError> {
        let len = items.len();
        if len > max {
            return Err(ProtocolError::LimitExceeded { field, len, max });
        }
        let len_u16 =
            u16::try_from(len).map_err(|_| ProtocolError::LimitExceeded { field, len, max })?;
        self.write_u16(len_u16);
        for item in items {
            f(self, item)?;
        }
        Ok(())
    }
}

struct Reader<'a> {
    buf: &'a [u8],
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8], max_frame: usize) -> Result<Self, ProtocolError> {
        if bytes.len() > max_frame {
            return Err(ProtocolError::FrameTooLarge {
                len: bytes.len(),
                max: max_frame,
            });
        }
        Ok(Self { buf: bytes })
    }

    fn finish(self) -> Result<(), ProtocolError> {
        if !self.buf.is_empty() {
            return Err(ProtocolError::TrailingBytes(self.buf.len()));
        }
        Ok(())
    }

    fn read_exact<const N: usize>(&mut self) -> Result<[u8; N], ProtocolError> {
        let Some((head, tail)) = self.buf.split_first_chunk::<N>() else {
            return Err(ProtocolError::UnexpectedEof);
        };
        self.buf = tail;
        Ok(*head)
    }

    fn read_slice(&mut self, len: usize) -> Result<&'a [u8], ProtocolError> {
        let Some((head, tail)) = self.buf.split_at_checked(len) else {
            return Err(ProtocolError::UnexpectedEof);
        };
        self.buf = tail;
        Ok(head)
    }

    fn read_u8(&mut self) -> Result<u8, ProtocolError> {
        let [b] = self.read_exact::<1>()?;
        Ok(b)
    }

    fn read_i8(&mut self) -> Result<i8, ProtocolError> {
        Ok(self.read_u8()? as i8)
    }

    fn read_bool(&mut self, field: &'static str) -> Result<bool, ProtocolError> {
        match self.read_u8()? {
            0 => Ok(false),
            1 => Ok(true),
            value => Err(ProtocolError::InvalidTag { field, value }),
        }
    }

    fn read_u16(&mut self) -> Result<u16, ProtocolError> {
        Ok(u16::from_be_bytes(self.read_exact::<2>()?))
    }

    fn read_u32(&mut self) -> Result<u32, ProtocolError> {
        Ok(u32::from_be_bytes(self.read_exact::<4>()?))
    }

    fn read_u64(&mut self) -> Result<u64, ProtocolError> {
        Ok(u64::from_be_bytes(self.read_exact::<8>()?))
    }

    fn read_i32(&mut self) -> Result<i32, ProtocolError> {
        Ok(i32::from_be_bytes(self.read_exact::<4>()?))
    }

    fn read_f32(&mut self, field: &'static str) -> Result<f32, ProtocolError> {
        let v = f32::from_be_bytes(self.read_exact::<4>()?);
        if !v.is_finite() {
            return Err(ProtocolError::NonFiniteFloat { field });
        }
        Ok(v)
    }

    fn read_f64(&mut self, field: &'static str) -> Result<f64, ProtocolError> {
        let v = f64::from_be_bytes(self.read_exact::<8>()?);
        if !v.is_finite() {
            return Err(ProtocolError::NonFiniteFloat { field });
        }
        Ok(v)
    }

    fn read_vec3_f32(&mut self, field: &'static str) -> Result<[f32; 3], ProtocolError> {
        Ok([
            self.read_f32(field)?,
            self.read_f32(field)?,
            self.read_f32(field)?,
        ])
    }

    fn read_vec3_f64(&mut self, field: &'static str) -> Result<[f64; 3], ProtocolError> {
        Ok([
            self.read_f64(field)?,
            self.read_f64(field)?,
            self.read_f64(field)?,
        ])
    }

    fn read_vec3_i32(&mut self) -> Result<[i32; 3], ProtocolError> {
        Ok([self.read_i32()?, self.read_i32()?, self.read_i32()?])
    }

    fn read_str(&mut self, field: &'static str) -> Result<String, ProtocolError> {
        let len = usize::from(self.read_u16()?);
        if len > MAX_STR_LEN {
            return Err(ProtocolError::LimitExceeded {
                field,
                len,
                max: MAX_STR_LEN,
            });
        }
        let raw = self.read_slice(len)?;
        let s = std::str::from_utf8(raw).map_err(|_| ProtocolError::InvalidUtf8 { field })?;
        Ok(s.to_owned())
    }

    fn read_opt<T>(
        &mut self,
        field: &'static str,
        f: impl FnOnce(&mut Self) -> Result<T, ProtocolError>,
    ) -> Result<Option<T>, ProtocolError> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => Ok(Some(f(self)?)),
            value => Err(ProtocolError::InvalidTag { field, value }),
        }
    }

    fn read_vec<T>(
        &mut self,
        field: &'static str,
        max: usize,
        mut f: impl FnMut(&mut Self) -> Result<T, ProtocolError>,
    ) -> Result<Vec<T>, ProtocolError> {
        let len = usize::from(self.read_u16()?);
        if len > max {
            return Err(ProtocolError::LimitExceeded { field, len, max });
        }
        // Cap preallocation to remaining bytes so malformed short frames cannot preallocate.
        let mut out = Vec::with_capacity(len.min(self.buf.len()));
        for _ in 0..len {
            out.push(f(self)?);
        }
        Ok(out)
    }
}

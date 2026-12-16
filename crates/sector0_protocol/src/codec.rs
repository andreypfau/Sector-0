pub mod environment;
pub mod trails;

use thiserror::Error;

use crate::PROTOCOL_VERSION;
use crate::limits::*;
use crate::messages::*;

const MAX_EW_BW_KHZ: u16 = 24_000;
const MAX_EW_BONE_LEN: usize = 64;
const MAX_WORLD_COORD_F64: f64 = 32_000_000.0;
const MAX_ZONE_RADIUS_M: f32 = 2_000.0;
const MAX_STRATEGIC_VIEW_RADIUS: usize = 64;
const MAX_QUADRANT_DELTA_RAD: f32 = std::f32::consts::TAU;

fn validate_corpse_binding(binding: CorpseBinding) -> Result<CorpseBinding, ProtocolError> {
    if binding.corpse_id == 0
        || binding.age_ms > 60_000
        || binding
            .stagger
            .is_some_and(|k| k > MAX_STAGGER_VARIANT || binding.prone)
    {
        return Err(ProtocolError::OutOfRange {
            field: "corpse_binding",
        });
    }
    Ok(binding)
}

fn validate_corpse_hit_zone(hit_zone: u8) -> Result<u8, ProtocolError> {
    if hit_zone <= 6 || hit_zone == CORPSE_HIT_ZONE_UNKNOWN {
        Ok(hit_zone)
    } else {
        Err(ProtocolError::InvalidTag {
            field: "hit_zone",
            value: hit_zone,
        })
    }
}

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
            w.write_f32(
                "throttle",
                validate_range_f32("throttle", m.throttle, -1.0, 1.0)?,
            )?;
            w.write_f32("steer", validate_range_f32("steer", m.steer, -1.0, 1.0)?)?;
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
        ClientMessage::DeployToggle(m) => {
            w.write_u8(0x06);
            w.write_u32(m.vehicle_id);
            w.write_bool(m.deploy);
        }
        ClientMessage::IndirectAimRequest(m) => {
            w.write_u8(0x07);
            w.write_u32(m.vehicle_id);
            w.write_u8(validate_tag_max("mode", m.mode, 4)?);
            w.write_u8(validate_tag_max("arc", m.arc, 1)?);
            w.write_u8(validate_charge_index(m.charge_index)?);
            let mrsi_len = usize::from(m.mrsi_rounds);
            if mrsi_len > MAX_MRSI_ROUNDS {
                return Err(ProtocolError::LimitExceeded {
                    field: "mrsi_rounds",
                    len: mrsi_len,
                    max: MAX_MRSI_ROUNDS,
                });
            }
            w.write_u8(m.mrsi_rounds);
            w.write_u8(m.salvo_count);
            w.write_f32(
                "zone_radius_m",
                validate_range_f32("zone_radius_m", m.zone_radius_m, 0.0, MAX_ZONE_RADIUS_M)?,
            )?;
            w.write_vec3_f64("target_a", validate_world_pos_f64("target_a", m.target_a)?)?;
            w.write_opt(m.target_b, |w, pt| {
                w.write_vec3_f64("target_b", validate_world_pos_f64("target_b", pt)?)
            })?;
            w.write_slice_u8(
                "extra_targets",
                &m.extra_targets,
                MAX_EXTRA_TARGETS,
                |w, &pt| {
                    w.write_vec3_f64(
                        "extra_target",
                        validate_world_pos_f64("extra_target", pt)?,
                    )
                },
            )?;
        }
        ClientMessage::IndirectFireOrder(m) => {
            w.write_u8(0x08);
            w.write_u32(m.vehicle_id);
            w.write_u8(validate_tag_max("action", m.action, 2)?);
        }
        ClientMessage::ManualQuadrantInput(m) => {
            w.write_u8(0x09);
            w.write_u32(m.vehicle_id);
            w.write_u8(validate_charge_index(m.charge_index)?);
            w.write_u8(validate_tag_max("arc", m.arc, 1)?);
            w.write_u8(m.salvo_count);
            w.write_f32(
                "azimuth_delta_rad",
                validate_range_f32(
                    "azimuth_delta_rad",
                    m.azimuth_delta_rad,
                    -MAX_QUADRANT_DELTA_RAD,
                    MAX_QUADRANT_DELTA_RAD,
                )?,
            )?;
            w.write_f32(
                "elevation_delta_rad",
                validate_range_f32(
                    "elevation_delta_rad",
                    m.elevation_delta_rad,
                    -MAX_QUADRANT_DELTA_RAD,
                    MAX_QUADRANT_DELTA_RAD,
                )?,
            )?;
        }
        ClientMessage::SpotTargetRequest(m) => {
            w.write_u8(0x0A);
            w.write_vec3_f64("eye_pos", validate_world_pos_f64("eye_pos", m.eye_pos)?)?;
            w.write_vec3_f32("look_dir", m.look_dir)?;
            w.write_u8(m.flags);
        }
        ClientMessage::MapTilesRequest(m) => {
            w.write_u8(0x0B);
            w.write_slice_u8("tiles", &m.tiles, MAX_MAP_TILE_REQUESTS, |w, entry| {
                w.write_i32(entry.tile_x);
                w.write_i32(entry.tile_z);
                w.write_u32(entry.known_revision);
                Ok(())
            })?;
        }
        ClientMessage::UavLauncherInteract(m) => {
            w.write_u8(0x0C);
            w.write_u32(m.launcher_id);
            w.write_u8(validate_tag_max("action", m.action, 3)?);
            w.write_f32("target_yaw_rad", m.target_yaw_rad)?;
        }
        ClientMessage::UavLaunchOrder(m) => {
            w.write_u8(0x0D);
            encode_uav_launch_order(&mut w, m)?;
        }
        ClientMessage::UavCommand(m) => {
            w.write_u8(0x0E);
            w.write_u32(m.uav_id);
            w.write_u8(validate_tag_max("action", m.action, 3)?);
            w.write_opt(m.new_target_pos, |w, pos| {
                w.write_vec3_f64(
                    "new_target_pos",
                    validate_world_pos_f64("new_target_pos", pos)?,
                )
            })?;
        }
        ClientMessage::ThrowGrenade(m) => {
            w.write_u8(0x0F);
            w.write_str_max("grenade_id", &m.grenade_id, MAX_ORDNANCE_ID_LEN)?;
            w.write_u8(validate_tag_max("action", m.action, 4)?);
            w.write_vec3_f64("eye_pos", validate_world_pos_f64("eye_pos", m.eye_pos)?)?;
            w.write_vec3_f32("throw_dir", m.throw_dir)?;
        }
        ClientMessage::UavEquipmentAction(m) => {
            w.write_u8(0x10);
            w.write_u8(validate_tag_max("action", m.action, PLACE_CAMERA_ONLY)?);
            w.write_u32(m.target_uav_id);
            w.write_vec3_f64("eye_pos", validate_world_pos_f64("eye_pos", m.eye_pos)?)?;
            w.write_vec3_f32("look_dir", m.look_dir)?;
            w.write_str_max("drone_id", &m.drone_id, MAX_ORDNANCE_ID_LEN)?;
            w.write_bool(m.battery_installed);
            w.write_str_max("payload_id", &m.payload_id, MAX_ORDNANCE_ID_LEN)?;
            w.write_bool(m.fiber_spool);
        }
        ClientMessage::FpvControlInput(m) => {
            w.write_u8(0x11);
            w.write_u32(m.uav_id);
            w.write_u32(m.seq);
            w.write_u8(validate_tag_max("flight_mode", m.flight_mode, 2)?);
            w.write_f32(
                "throttle",
                validate_range_f32("throttle", m.throttle, -1.0, 1.0)?,
            )?;
            w.write_f32("pitch", validate_range_f32("pitch", m.pitch, -1.0, 1.0)?)?;
            w.write_f32("roll", validate_range_f32("roll", m.roll, -1.0, 1.0)?)?;
            w.write_f32("yaw", validate_range_f32("yaw", m.yaw, -1.0, 1.0)?)?;
            w.write_f32(
                "cam_tilt_deg",
                validate_range_f32("cam_tilt_deg", m.cam_tilt_deg, -90.0, 60.0)?,
            )?;
            w.write_u8(m.flags);
        }
        ClientMessage::UavGimbalControl(m) => {
            w.write_u8(0x12);
            w.write_u32(m.uav_id);
            w.write_f32("gimbal_yaw_rad", m.gimbal_yaw_rad)?;
            w.write_f32("gimbal_pitch_rad", m.gimbal_pitch_rad)?;
            w.write_u8(validate_tag_max("zoom_index", m.zoom_index, 3)?);
            w.write_u8(validate_tag_max("sensor_mode", m.sensor_mode, 2)?);
            w.write_u8(validate_tag_max("action", m.action, 5)?);
        }
        ClientMessage::UavPayloadDrop(m) => {
            w.write_u8(0x13);
            w.write_u32(m.uav_id);
            w.write_u8(validate_tag_max("slot_index", m.slot_index, 1)?);
        }
        ClientMessage::UavCameraSwitch(m) => {
            w.write_u8(0x14);
            w.write_u8(validate_tag_max("action", m.action, 3)?);
            w.write_u32(m.uav_id);
        }
        ClientMessage::RadioDeviceControl(m) => {
            w.write_u8(0x15);
            w.write_u8(validate_tag_max("target", m.target, 1)?);
            w.write_u32(m.vehicle_id);
            w.write_bool(m.power_on);
            w.write_u32(validate_freq_khz("freq_khz", m.freq_khz)?);
            w.write_f32(
                "volume_01",
                validate_unit_progress("volume_01", m.volume_01)?,
            )?;
            w.write_bool(m.squelch_on);
            w.write_bool(m.scan_request);
        }
        ClientMessage::RadioPttState(m) => {
            w.write_u8(0x16);
            w.write_bool(m.transmitting);
        }
        ClientMessage::EwJammerConfig(m) => {
            w.write_u8(0x17);
            w.write_u32(m.jammer_id);
            w.write_bool(m.active);
            w.write_u8(validate_tag_max("jam_mode", m.jam_mode, 2)?);
            w.write_u32(validate_freq_khz("center_freq_khz", m.center_freq_khz)?);
            w.write_u16(validate_u16_max(
                "bandwidth_khz",
                m.bandwidth_khz,
                MAX_EW_BW_KHZ,
            )?);
        }
        ClientMessage::EwJammerMountAction(m) => {
            w.write_u8(0x18);
            w.write_u8(validate_tag_max("action", m.action, 3)?);
            w.write_u32(m.target_jammer_id);
            w.write_u32(m.vehicle_id);
            w.write_vec3_f64("eye_pos", validate_world_pos_f64("eye_pos", m.eye_pos)?)?;
            w.write_vec3_f32("look_dir", m.look_dir)?;
        }
        ClientMessage::RadioUdpAuthRequest(m) => {
            w.write_u8(0x19);
            w.write_u32(m.client_nonce);
        }
        ClientMessage::StrategicViewCenter(m) => {
            w.write_u8(CLIENT_MSG_STRATEGIC_VIEW_CENTER);
            w.write_bool(m.active);
            w.write_i32(m.chunk_x);
            w.write_i32(m.chunk_z);
            w.write_u8(validate_u8_limit(
                "radius",
                m.radius,
                MAX_STRATEGIC_VIEW_RADIUS,
            )?);
        }
        ClientMessage::MedicalSessionRequest(m) => {
            w.write_u8(0x28);
            w.write_u8(validate_tag_max("action", m.action, 3)?);
            w.write_u8(validate_tag_max("target_kind", m.target_kind, 2)?);
            w.write_u32(m.target_id);
            w.write_u8(m.zone as u8);
            w.write_u8(m.wound_id);
            w.write_u8(validate_tag_max("item_slot", m.item_slot, 35)?);
            w.write_str_max("item_id", &m.item_id, MAX_MED_ITEM_ID_LEN)?;
        }
        ClientMessage::MedicalHold(m) => {
            w.write_u8(0x2D);
            w.write_u32(m.request_id);
            w.write_u8(validate_tag_max("action", m.action, 2)?);
            w.write_u16(m.pulse);
            w.write_u8(validate_tag_max("target_kind", m.target_kind, 2)?);
            w.write_u32(m.target_id);
            w.write_u8(m.zone.map_or(255, |z| z as u8));
            w.write_u8(validate_tag_max("item_slot", m.item_slot, 8)?);
            w.write_str_max("item_id", &m.item_id, MAX_MED_ITEM_ID_LEN)?;
        }
        ClientMessage::MedicalActionCommit(m) => {
            w.write_u8(0x29);
            w.write_u32(m.session_id);
            w.write_u8(validate_tag_max("step_kind", m.step_kind, 11)?);
            w.write_u8(m.step_index);
            w.write_u8(m.param_u8);
            w.write_u8(m.zone as u8);
            w.write_u8(m.wound_id);
        }
        ClientMessage::ProvisionConsumeAction(m) => {
            w.write_u8(0x2A);
            w.write_u8(validate_tag_max("action", m.action, 2)?);
            w.write_u8(validate_tag_max("item_slot", m.item_slot, 35)?);
            w.write_str_max("item_id", &m.item_id, MAX_MED_ITEM_ID_LEN)?;
        }
        ClientMessage::MedicalInspectQuery(m) => {
            w.write_u8(0x2B);
            w.write_u8(validate_tag_max("target_kind", m.target_kind, 2)?);
            w.write_u32(m.target_id);
        }
        ClientMessage::MedicalRespawnRequest => {
            w.write_u8(0x2C);
        }
        ClientMessage::WeaponFireRequest(m) => {
            w.write_u8(0x30);
            w.write_u32(m.shot_seq);
            w.write_vec3_f64(
                "muzzle_world",
                validate_world_pos_f64("muzzle_world", m.muzzle_world)?,
            )?;
            w.write_vec3_f32("aim_dir", m.aim_dir)?;
            w.write_bool(m.ads_active);
            w.write_bool(m.mounted);
            w.write_u8(m.obstruction_q);
        }
        ClientMessage::WeaponActionRequest(m) => {
            w.write_u8(0x31);
            w.write_u8(validate_tag_max("action", m.action, 6)?);
            w.write_i8(m.preferred_mag_slot);
        }
        ClientMessage::WeaponAttachSwapRequest(m) => {
            w.write_u8(0x32);
            w.write_u8(m.weapon_slot);
            w.write_u8(validate_tag_max("slot_kind", m.slot_kind, 4)?);
            w.write_i8(m.target_inv_slot);
        }
        ClientMessage::MagPackAction(m) => {
            w.write_u8(0x33);
            w.write_u8(validate_tag_max("op", m.op, 4)?);
            w.write_u8(m.mag_slot);
            w.write_u8(m.box_slot);
        }
        ClientMessage::PlayerStanceRequest(m) => {
            w.write_u8(0x34);
            w.write_u8(validate_tag_max("target_stance", m.target_stance, 2)?);
            w.write_bool(m.from_sprint);
        }
        ClientMessage::WeaponObstructionSync(m) => {
            w.write_u8(0x35);
            w.write_u8(m.obstruction_q);
            w.write_u8(m.ads_01_q);
            w.write_u8(m.tactical_flags);
        }
        ClientMessage::PlayerMovementEvent(m) => {
            w.write_u8(0x36);
            w.write_u8(m.movement_flags);
            w.write_u8(validate_tag_max(
                "event_kind",
                m.event_kind,
                MAX_MOVEMENT_EVENT_KIND,
            )?);
            w.write_i8(m.roll_dir_x_q);
            w.write_i8(m.roll_dir_z_q);
        }
        ClientMessage::GearActionRequest(m) => {
            w.write_u8(0x37);
            w.write_u8(validate_tag_max(
                "action_kind",
                m.action_kind,
                MAX_GEAR_ACTION_KIND,
            )?);
            w.write_u8(m.param_a);
            w.write_u8(m.param_b);
            w.write_u8(m.flags);
        }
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
            throttle: validate_range_f32("throttle", r.read_f32("throttle")?, -1.0, 1.0)?,
            steer: validate_range_f32("steer", r.read_f32("steer")?, -1.0, 1.0)?,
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
        0x06 => ClientMessage::DeployToggle(DeployToggleMsg {
            vehicle_id: r.read_u32()?,
            deploy: r.read_bool("deploy")?,
        }),
        0x07 => {
            let vehicle_id = r.read_u32()?;
            let mode = validate_tag_max("mode", r.read_u8()?, 4)?;
            let arc = validate_tag_max("arc", r.read_u8()?, 1)?;
            let charge_index = validate_charge_index(r.read_u8()?)?;
            let mrsi_rounds = r.read_u8()?;
            let mrsi_len = usize::from(mrsi_rounds);
            if mrsi_len > MAX_MRSI_ROUNDS {
                return Err(ProtocolError::LimitExceeded {
                    field: "mrsi_rounds",
                    len: mrsi_len,
                    max: MAX_MRSI_ROUNDS,
                });
            }
            let salvo_count = r.read_u8()?;
            let zone_radius_m = validate_range_f32(
                "zone_radius_m",
                r.read_f32("zone_radius_m")?,
                0.0,
                MAX_ZONE_RADIUS_M,
            )?;
            let target_a = validate_world_pos_f64("target_a", r.read_vec3_f64("target_a")?)?;
            let target_b = r.read_opt("target_b", |r| {
                validate_world_pos_f64("target_b", r.read_vec3_f64("target_b")?)
            })?;
            let extra_targets = r.read_vec_u8("extra_targets", MAX_EXTRA_TARGETS, |r| {
                validate_world_pos_f64("extra_target", r.read_vec3_f64("extra_target")?)
            })?;
            ClientMessage::IndirectAimRequest(IndirectAimRequestMsg {
                vehicle_id,
                mode,
                arc,
                charge_index,
                mrsi_rounds,
                salvo_count,
                zone_radius_m,
                target_a,
                target_b,
                extra_targets,
            })
        }
        0x08 => ClientMessage::IndirectFireOrder(IndirectFireOrderMsg {
            vehicle_id: r.read_u32()?,
            action: validate_tag_max("action", r.read_u8()?, 2)?,
        }),
        0x09 => ClientMessage::ManualQuadrantInput(ManualQuadrantInputMsg {
            vehicle_id: r.read_u32()?,
            charge_index: validate_charge_index(r.read_u8()?)?,
            arc: validate_tag_max("arc", r.read_u8()?, 1)?,
            salvo_count: r.read_u8()?,
            azimuth_delta_rad: validate_range_f32(
                "azimuth_delta_rad",
                r.read_f32("azimuth_delta_rad")?,
                -MAX_QUADRANT_DELTA_RAD,
                MAX_QUADRANT_DELTA_RAD,
            )?,
            elevation_delta_rad: validate_range_f32(
                "elevation_delta_rad",
                r.read_f32("elevation_delta_rad")?,
                -MAX_QUADRANT_DELTA_RAD,
                MAX_QUADRANT_DELTA_RAD,
            )?,
        }),
        0x0A => ClientMessage::SpotTargetRequest(SpotTargetRequestMsg {
            eye_pos: validate_world_pos_f64("eye_pos", r.read_vec3_f64("eye_pos")?)?,
            look_dir: r.read_vec3_f32("look_dir")?,
            flags: r.read_u8()?,
        }),
        0x0B => ClientMessage::MapTilesRequest(MapTilesRequestMsg {
            tiles: r.read_vec_u8("tiles", MAX_MAP_TILE_REQUESTS, |r| {
                Ok(MapTileRequestEntry {
                    tile_x: r.read_i32()?,
                    tile_z: r.read_i32()?,
                    known_revision: r.read_u32()?,
                })
            })?,
        }),
        0x0C => ClientMessage::UavLauncherInteract(UavLauncherInteractMsg {
            launcher_id: r.read_u32()?,
            action: validate_tag_max("action", r.read_u8()?, 3)?,
            target_yaw_rad: r.read_f32("target_yaw_rad")?,
        }),
        0x0D => ClientMessage::UavLaunchOrder(decode_uav_launch_order(&mut r)?),
        0x0E => ClientMessage::UavCommand(UavCommandMsg {
            uav_id: r.read_u32()?,
            action: validate_tag_max("action", r.read_u8()?, 3)?,
            new_target_pos: r.read_opt("new_target_pos", |r| {
                validate_world_pos_f64("new_target_pos", r.read_vec3_f64("new_target_pos")?)
            })?,
        }),
        0x0F => ClientMessage::ThrowGrenade(ThrowGrenadeMsg {
            grenade_id: r.read_str_max("grenade_id", MAX_ORDNANCE_ID_LEN)?,
            action: validate_tag_max("action", r.read_u8()?, 4)?,
            eye_pos: validate_world_pos_f64("eye_pos", r.read_vec3_f64("eye_pos")?)?,
            throw_dir: r.read_vec3_f32("throw_dir")?,
        }),
        0x10 => ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: validate_tag_max("action", r.read_u8()?, PLACE_CAMERA_ONLY)?,
            target_uav_id: r.read_u32()?,
            eye_pos: validate_world_pos_f64("eye_pos", r.read_vec3_f64("eye_pos")?)?,
            look_dir: r.read_vec3_f32("look_dir")?,
            drone_id: r.read_str_max("drone_id", MAX_ORDNANCE_ID_LEN)?,
            battery_installed: r.read_bool("battery_installed")?,
            payload_id: r.read_str_max("payload_id", MAX_ORDNANCE_ID_LEN)?,
            fiber_spool: r.read_bool("fiber_spool")?,
        }),
        0x11 => ClientMessage::FpvControlInput(FpvControlInputMsg {
            uav_id: r.read_u32()?,
            seq: r.read_u32()?,
            flight_mode: validate_tag_max("flight_mode", r.read_u8()?, 2)?,
            throttle: validate_range_f32("throttle", r.read_f32("throttle")?, -1.0, 1.0)?,
            pitch: validate_range_f32("pitch", r.read_f32("pitch")?, -1.0, 1.0)?,
            roll: validate_range_f32("roll", r.read_f32("roll")?, -1.0, 1.0)?,
            yaw: validate_range_f32("yaw", r.read_f32("yaw")?, -1.0, 1.0)?,
            cam_tilt_deg: validate_range_f32(
                "cam_tilt_deg",
                r.read_f32("cam_tilt_deg")?,
                -90.0,
                60.0,
            )?,
            flags: r.read_u8()?,
        }),
        0x12 => ClientMessage::UavGimbalControl(UavGimbalControlMsg {
            uav_id: r.read_u32()?,
            gimbal_yaw_rad: r.read_f32("gimbal_yaw_rad")?,
            gimbal_pitch_rad: r.read_f32("gimbal_pitch_rad")?,
            zoom_index: validate_tag_max("zoom_index", r.read_u8()?, 3)?,
            sensor_mode: validate_tag_max("sensor_mode", r.read_u8()?, 2)?,
            action: validate_tag_max("action", r.read_u8()?, 5)?,
        }),
        0x13 => ClientMessage::UavPayloadDrop(UavPayloadDropMsg {
            uav_id: r.read_u32()?,
            slot_index: validate_tag_max("slot_index", r.read_u8()?, 1)?,
        }),
        0x14 => ClientMessage::UavCameraSwitch(UavCameraSwitchMsg {
            action: validate_tag_max("action", r.read_u8()?, 3)?,
            uav_id: r.read_u32()?,
        }),
        0x15 => ClientMessage::RadioDeviceControl(RadioDeviceControlMsg {
            target: validate_tag_max("target", r.read_u8()?, 1)?,
            vehicle_id: r.read_u32()?,
            power_on: r.read_bool("power_on")?,
            freq_khz: validate_freq_khz("freq_khz", r.read_u32()?)?,
            volume_01: validate_unit_progress("volume_01", r.read_f32("volume_01")?)?,
            squelch_on: r.read_bool("squelch_on")?,
            scan_request: r.read_bool("scan_request")?,
        }),
        0x16 => ClientMessage::RadioPttState(RadioPttStateMsg {
            transmitting: r.read_bool("transmitting")?,
        }),
        0x17 => ClientMessage::EwJammerConfig(EwJammerConfigMsg {
            jammer_id: r.read_u32()?,
            active: r.read_bool("active")?,
            jam_mode: validate_tag_max("jam_mode", r.read_u8()?, 2)?,
            center_freq_khz: validate_freq_khz("center_freq_khz", r.read_u32()?)?,
            bandwidth_khz: validate_u16_max("bandwidth_khz", r.read_u16()?, MAX_EW_BW_KHZ)?,
        }),
        0x18 => ClientMessage::EwJammerMountAction(EwJammerMountActionMsg {
            action: validate_tag_max("action", r.read_u8()?, 3)?,
            target_jammer_id: r.read_u32()?,
            vehicle_id: r.read_u32()?,
            eye_pos: validate_world_pos_f64("eye_pos", r.read_vec3_f64("eye_pos")?)?,
            look_dir: r.read_vec3_f32("look_dir")?,
        }),
        0x19 => ClientMessage::RadioUdpAuthRequest(RadioUdpAuthRequestMsg {
            client_nonce: r.read_u32()?,
        }),
        CLIENT_MSG_STRATEGIC_VIEW_CENTER => {
            ClientMessage::StrategicViewCenter(StrategicViewCenterMsg {
                active: r.read_bool("active")?,
                chunk_x: r.read_i32()?,
                chunk_z: r.read_i32()?,
                radius: validate_u8_limit("radius", r.read_u8()?, MAX_STRATEGIC_VIEW_RADIUS)?,
            })
        }
        0x28 => ClientMessage::MedicalSessionRequest(MedicalSessionRequestMsg {
            action: validate_tag_max("action", r.read_u8()?, 3)?,
            target_kind: validate_tag_max("target_kind", r.read_u8()?, 2)?,
            target_id: r.read_u32()?,
            zone: BodyZone::try_from(r.read_u8()?)?,
            wound_id: r.read_u8()?,
            item_slot: validate_tag_max("item_slot", r.read_u8()?, 35)?,
            item_id: r.read_str_max("item_id", MAX_MED_ITEM_ID_LEN)?,
        }),
        0x2D => ClientMessage::MedicalHold(MedicalHoldMsg {
            request_id: r.read_u32()?,
            action: validate_tag_max("action", r.read_u8()?, 2)?,
            pulse: r.read_u16()?,
            target_kind: validate_tag_max("target_kind", r.read_u8()?, 2)?,
            target_id: r.read_u32()?,
            zone: match r.read_u8()? {
                255 => None,
                z => Some(BodyZone::try_from(z)?),
            },
            item_slot: validate_tag_max("item_slot", r.read_u8()?, 8)?,
            item_id: r.read_str_max("item_id", MAX_MED_ITEM_ID_LEN)?,
        }),
        0x29 => ClientMessage::MedicalActionCommit(MedicalActionCommitMsg {
            session_id: r.read_u32()?,
            step_kind: validate_tag_max("step_kind", r.read_u8()?, 11)?,
            step_index: r.read_u8()?,
            param_u8: r.read_u8()?,
            zone: BodyZone::try_from(r.read_u8()?)?,
            wound_id: r.read_u8()?,
        }),
        0x2A => ClientMessage::ProvisionConsumeAction(ProvisionConsumeActionMsg {
            action: validate_tag_max("action", r.read_u8()?, 2)?,
            item_slot: validate_tag_max("item_slot", r.read_u8()?, 35)?,
            item_id: r.read_str_max("item_id", MAX_MED_ITEM_ID_LEN)?,
        }),
        0x2B => ClientMessage::MedicalInspectQuery(MedicalInspectQueryMsg {
            target_kind: validate_tag_max("target_kind", r.read_u8()?, 2)?,
            target_id: r.read_u32()?,
        }),
        0x2C => ClientMessage::MedicalRespawnRequest,
        0x30 => ClientMessage::WeaponFireRequest(WeaponFireRequestMsg {
            shot_seq: r.read_u32()?,
            muzzle_world: validate_world_pos_f64("muzzle_world", r.read_vec3_f64("muzzle_world")?)?,
            aim_dir: r.read_vec3_f32("aim_dir")?,
            ads_active: r.read_bool("ads_active")?,
            mounted: r.read_bool("mounted")?,
            obstruction_q: r.read_u8()?,
        }),
        0x31 => ClientMessage::WeaponActionRequest(WeaponActionRequestMsg {
            action: validate_tag_max("action", r.read_u8()?, 6)?,
            preferred_mag_slot: r.read_i8()?,
        }),
        0x32 => ClientMessage::WeaponAttachSwapRequest(WeaponAttachSwapRequestMsg {
            weapon_slot: r.read_u8()?,
            slot_kind: validate_tag_max("slot_kind", r.read_u8()?, 4)?,
            target_inv_slot: r.read_i8()?,
        }),
        0x33 => ClientMessage::MagPackAction(MagPackActionMsg {
            op: validate_tag_max("op", r.read_u8()?, 4)?,
            mag_slot: r.read_u8()?,
            box_slot: r.read_u8()?,
        }),
        0x34 => ClientMessage::PlayerStanceRequest(PlayerStanceRequestMsg {
            target_stance: validate_tag_max("target_stance", r.read_u8()?, 2)?,
            from_sprint: r.read_bool("from_sprint")?,
        }),
        0x35 => ClientMessage::WeaponObstructionSync(WeaponObstructionSyncMsg {
            obstruction_q: r.read_u8()?,
            ads_01_q: r.read_u8()?,
            tactical_flags: r.read_u8()?,
        }),
        0x36 => ClientMessage::PlayerMovementEvent(PlayerMovementEventMsg {
            movement_flags: r.read_u8()?,
            event_kind: validate_tag_max("event_kind", r.read_u8()?, MAX_MOVEMENT_EVENT_KIND)?,
            roll_dir_x_q: r.read_i8()?,
            roll_dir_z_q: r.read_i8()?,
        }),
        0x37 => ClientMessage::GearActionRequest(GearActionRequestMsg {
            action_kind: validate_tag_max("action_kind", r.read_u8()?, MAX_GEAR_ACTION_KIND)?,
            param_a: r.read_u8()?,
            param_b: r.read_u8()?,
            flags: r.read_u8()?,
        }),
        _ => return Err(ProtocolError::UnknownDiscriminant(disc)),
    };
    r.finish()?;
    Ok(msg)
}

/// Encode a `ServerMessage` into a versioned big-endian `sector0:v1` frame.
pub fn encode_server(msg: &ServerMessage) -> Result<Vec<u8>, ProtocolError> {
    let init_cap = match msg {
        ServerMessage::VehicleState(_) => 640,
        _ => 64,
    };
    let mut w = Writer::with_capacity(init_cap, MAX_CLIENTBOUND_FRAME);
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
            w.write_u8(m.team_id);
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
            w.write_f32(
                "drag_coeff",
                validate_non_negative("drag_coeff", m.drag_coeff)?,
            )?;
            w.write_f32(
                "motor_burn_s",
                validate_non_negative("motor_burn_s", m.motor_burn_s)?,
            )?;
            w.write_f32(
                "motor_accel_mps2",
                validate_non_negative("motor_accel_mps2", m.motor_accel_mps2)?,
            )?;
            w.write_u8(validate_tag_max("guidance_mode", m.guidance_mode, 2)?);
            w.write_str_max(
                "projectile_model_id",
                &m.projectile_model_id,
                MAX_ORDNANCE_ID_LEN,
            )?;
            w.write_f32(
                "render_scale",
                validate_positive("render_scale", m.render_scale)?,
            )?;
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
            w.write_vec3_f32("in_dir", m.in_dir)?;
            w.write_f32(
                "caliber_mm",
                validate_non_negative("caliber_mm", m.caliber_mm)?,
            )?;
            w.write_f32(
                "tnt_eq_kg",
                validate_non_negative("tnt_eq_kg", m.tnt_eq_kg)?,
            )?;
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
            environment::write_cloud(&mut w, m)?;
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
        ServerMessage::PlayerImpactCue {
            entity_id,
            corpse_id,
            event_seq,
            zone,
            side,
        } => {
            w.write_u8(0x41);
            w.write_u32(*entity_id);
            w.write_u32(*corpse_id);
            w.write_u16(*event_seq);
            w.write_u8(*zone as u8);
            w.write_u8(*side);
        }
        ServerMessage::PlayerFallCue(m) => {
            w.write_u8(0x40);
            w.write_u32(m.entity_id);
            w.write_u8(m.zone as u8);
            w.write_u8(m.side);
            w.write_u8(m.u);
            w.write_u8(m.v);
            w.write_bool(m.upright);
        }
        ServerMessage::CorpseRagdoll(m) => {
            if let Some(b) = m.binding {
                validate_corpse_binding(b)?;
                if b.mutilation_mask != 0 {
                    w.write_u8(0x47);
                    w.write_u32(b.corpse_id);
                    w.write_u16(b.age_ms);
                    w.write_u16(b.event_seq);
                    w.write_f32("corpse_yaw", b.yaw_rad)?;
                    w.write_bool(b.prone);
                    w.write_u8(b.stagger.map_or(0, |k| k + 1));
                    w.write_u8(b.destroyed_mask);
                    w.write_u16(b.mutilation_mask);
                } else {
                    w.write_u8(if b.stagger.is_some() { 0x43 } else { 0x42 });
                    w.write_u32(b.corpse_id);
                    w.write_u16(b.age_ms);
                    w.write_u16(b.event_seq);
                    w.write_f32("corpse_yaw", b.yaw_rad)?;
                    w.write_u8(b.stagger.unwrap_or(u8::from(b.prone)));
                    w.write_u8(b.destroyed_mask);
                }
            } else {
                w.write_u8(0x0B);
            }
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
            let has_mutilation = m.npcs.iter().any(|e| e.mutilation_mask != 0);
            let has_ext = has_mutilation
                || m.npcs
                    .iter()
                    .any(|e| e.ai_ext_flags != 0 || e.skin_visual_id != 0);
            let has_fall = has_ext || m.npcs.iter().any(|e| e.fall.is_some());
            let disc = if has_mutilation {
                0x46
            } else if has_ext {
                0x45
            } else if has_fall {
                0x44
            } else {
                0x0D
            };
            w.write_u8(disc);
            encode_ragdoll_npc_batch(&mut w, m, has_fall, has_ext, has_mutilation)?;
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
            w.write_f32(
                "caliber_mm",
                validate_non_negative("caliber_mm", m.caliber_mm)?,
            )?;
            w.write_u8(m.kind as u8);
            w.write_vec3_f32("local_dir", m.local_dir)?;
            w.write_u8(validate_tag_max("shell_style", m.shell_style, 3)?);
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
        ServerMessage::IndirectSolution(m) => {
            w.write_u8(0x11);
            encode_indirect_solution(&mut w, m)?;
        }
        ServerMessage::TacticalMapSnapshot(m) => {
            w.write_u8(0x12);
            encode_tactical_map_snapshot(&mut w, m)?;
        }
        ServerMessage::ProjectileUpdateBatch(m) => {
            w.write_u8(0x13);
            w.write_slice_u8("updates", &m.updates, MAX_GUIDED_UPDATES, |w, entry| {
                w.write_u32(entry.projectile_id);
                w.write_vec3_f64("pos", entry.pos)?;
                w.write_vec3_f32("vel", entry.vel)?;
                w.write_u8(validate_tag_max("flight_phase", entry.flight_phase, 2)?);
                Ok(())
            })?;
        }
        ServerMessage::BackblastEvent(m) => {
            w.write_u8(0x14);
            w.write_u32(m.vehicle_id);
            w.write_vec3_f64("origin", m.origin)?;
            w.write_vec3_f32("dir", m.dir)?;
            w.write_f32("length_m", m.length_m)?;
            w.write_f32("half_angle_deg", m.half_angle_deg)?;
            w.write_f32("intensity", m.intensity)?;
        }
        ServerMessage::SpotFeedback(m) => {
            w.write_u8(0x15);
            w.write_bool(m.hit);
            w.write_f32(
                "cooldown_s",
                validate_non_negative("cooldown_s", m.cooldown_s)?,
            )?;
            w.write_opt(m.target_id, |w, id| {
                w.write_u32(id);
                Ok(())
            })?;
            w.write_opt(m.target_pos, |w, pos| w.write_vec3_f64("target_pos", pos))?;
        }
        ServerMessage::MapTileChunk(m) => {
            w.write_u8(0x16);
            w.write_i32(m.tile_x);
            w.write_i32(m.tile_z);
            w.write_u32(m.revision);
            w.write_u8(m.step_blocks);
            w.write_u8(m.side_cells);
            w.write_bytes("zlib_payload", &m.zlib_payload, MAX_MAP_TILE_BYTES)?;
        }
        ServerMessage::UavLauncherState(m) => {
            w.write_u8(0x17);
            w.write_u32(m.launcher_id);
            w.write_u8(m.team_id);
            w.write_str_max("spec_id", &m.spec_id, MAX_ORDNANCE_ID_LEN)?;
            w.write_vec3_f64("pos", m.pos)?;
            w.write_f32("yaw_rad", m.yaw_rad)?;
            w.write_u8(validate_tag_max("state", m.state, 4)?);
            w.write_f32(
                "reload_progress",
                validate_unit_progress("reload_progress", m.reload_progress)?,
            )?;
            w.write_u8(m.reserve_drones);
        }
        ServerMessage::UavSpawn(m) => {
            w.write_u8(0x18);
            encode_uav_spawn(&mut w, m)?;
        }
        ServerMessage::UavStateBatch(m) => {
            w.write_u8(0x19);
            encode_uav_state_batch(&mut w, m)?;
        }
        ServerMessage::UavDespawn(m) => {
            w.write_u8(0x1A);
            w.write_u32(m.uav_id);
            w.write_u8(validate_tag_max("reason", m.reason, 5)?);
            w.write_vec3_f64("pos", m.pos)?;
            w.write_vec3_f32("normal", m.normal)?;
            w.write_opt(m.hit_vehicle_id, |w, id| {
                w.write_u32(id);
                Ok(())
            })?;
            w.write_bool(m.warhead_detonated);
        }
        ServerMessage::BlastWaveEvent(m) => {
            w.write_u8(0x1B);
            w.write_vec3_f64("origin", m.origin)?;
            w.write_f32(
                "tnt_eq_kg",
                validate_non_negative("tnt_eq_kg", m.tnt_eq_kg)?,
            )?;
            w.write_vec3_f32("dir", m.dir)?;
            w.write_f32(
                "directivity",
                validate_non_negative("directivity", m.directivity)?,
            )?;
            w.write_u8(validate_tag_max("source_kind", m.source_kind, 5)?);
            w.write_f32(
                "max_radius_m",
                validate_non_negative("max_radius_m", m.max_radius_m)?,
            )?;
            w.write_u32(m.emitted_tick);
        }
        ServerMessage::GrenadeEvent(m) => {
            w.write_u8(0x1C);
            w.write_u32(m.grenade_entity_id);
            w.write_u32(m.thrower_entity_id);
            w.write_str_max("grenade_id", &m.grenade_id, MAX_ORDNANCE_ID_LEN)?;
            w.write_u8(validate_tag_max("event_kind", m.event_kind, 6)?);
            w.write_vec3_f64("pos", m.pos)?;
            w.write_vec3_f32("vel", m.vel)?;
            w.write_vec3_f32("normal", m.normal)?;
            w.write_f32(
                "remaining_fuze_s",
                validate_non_negative("remaining_fuze_s", m.remaining_fuze_s)?,
            )?;
        }
        ServerMessage::UavDropProjectile(m) => {
            w.write_u8(0x1D);
            w.write_u32(m.drop_id);
            w.write_u32(m.source_uav_id);
            w.write_str_max("ordnance_id", &m.ordnance_id, MAX_ORDNANCE_ID_LEN)?;
            w.write_u8(validate_tag_max("event_kind", m.event_kind, 2)?);
            w.write_vec3_f64("pos", m.pos)?;
            w.write_vec3_f32("vel", m.vel)?;
            w.write_f32(
                "remaining_fuze_s",
                validate_non_negative("remaining_fuze_s", m.remaining_fuze_s)?,
            )?;
        }
        ServerMessage::FpvLinkTelemetry(m) => {
            w.write_u8(0x1E);
            encode_fpv_link_telemetry(&mut w, m)?;
        }
        ServerMessage::FuelFirePatchSync(m) => {
            w.write_u8(0x1F);
            w.write_slice_u8("patches", &m.patches, MAX_FUEL_FIRE_PATCHES, |w, p| {
                w.write_u32(p.patch_id);
                w.write_vec3_f64("pos", p.pos)?;
                w.write_f32("radius_m", validate_non_negative("radius_m", p.radius_m)?)?;
                w.write_f32(
                    "remaining_s",
                    validate_non_negative("remaining_s", p.remaining_s)?,
                )?;
                Ok(())
            })?;
        }
        ServerMessage::FiberFilamentSync(m) => {
            w.write_u8(0x20);
            w.write_u32(m.uav_id);
            w.write_bool(m.snapped);
            w.write_f32(
                "total_length_m",
                validate_non_negative("total_length_m", m.total_length_m)?,
            )?;
            w.write_slice_u8("nodes", &m.nodes, MAX_FIBER_NODES, |w, &node| {
                w.write_vec3_f32("node", node)
            })?;
        }
        ServerMessage::RadioUdpSession(m) => {
            w.write_u8(0x21);
            w.write_u16(m.udp_port);
            w.write_u64(m.session_token);
            w.write_u16(validate_positive_u16("sample_rate_hz", m.sample_rate_hz)?);
            w.write_u8(validate_positive_u8("frame_ms", m.frame_ms)?);
        }
        ServerMessage::RadioStateSync(m) => {
            w.write_u8(0x22);
            encode_radio_state_sync(&mut w, m)?;
        }
        ServerMessage::RadioSpectrumSnapshot(m) => {
            w.write_u8(0x23);
            encode_radio_spectrum_snapshot(&mut w, m)?;
        }
        ServerMessage::RadioScanResult(m) => {
            w.write_u8(0x24);
            w.write_u8(validate_tag_max("target", m.target, 1)?);
            w.write_u8(validate_tag_max("state", m.state, 2)?);
            w.write_u32(validate_freq_khz("current_freq_khz", m.current_freq_khz)?);
        }
        ServerMessage::EwJammerRadioSync(m) => {
            w.write_u8(0x25);
            encode_ew_jammer_radio_sync(&mut w, m)?;
        }
        ServerMessage::BenchSnapshot(m) => {
            w.write_u8(0x27);
            w.write_str_max("drone_id", &m.drone_id, MAX_ORDNANCE_ID_LEN)?;
            w.write_bool(m.battery_installed);
            w.write_str_max("item_id", &m.item_id, MAX_ORDNANCE_ID_LEN)?;
        }
        ServerMessage::PeerUavVisualSync(m) => {
            w.write_u8(0x26);
            encode_peer_uav_visual_sync(&mut w, m)?;
        }
        ServerMessage::MedicalDetailedState(m) => {
            w.write_u8(0x28);
            encode_medical_detailed_state(&mut w, m)?;
        }
        ServerMessage::MedicalInspectSnapshot(m) => {
            w.write_u8(0x29);
            encode_medical_inspect_snapshot(&mut w, m)?;
        }
        ServerMessage::MedicalHoldSync(m) => {
            if m.duration_ticks == 0 || m.elapsed_ticks > m.duration_ticks {
                return Err(ProtocolError::OutOfRange {
                    field: "medical_ticks",
                });
            }
            w.write_u8(0x2D);
            w.write_u32(m.entity_id);
            w.write_u32(m.session_id);
            w.write_u32(m.request_id);
            w.write_u8(validate_tag_max("status", m.status, 2)?);
            w.write_u8(validate_tag_max("target_kind", m.target_kind, 2)?);
            w.write_u32(m.target_id);
            w.write_u8(m.zone as u8);
            w.write_u16(m.elapsed_ticks);
            w.write_u16(m.duration_ticks);
            w.write_u8(m.steps);
            w.write_str_max("item_id", &m.item_id, MAX_MED_ITEM_ID_LEN)?;
        }
        ServerMessage::MedicalSessionAck(m) => {
            w.write_u8(0x2A);
            w.write_u32(m.session_id);
            w.write_u8(validate_tag_max("status", m.status, 7)?);
            w.write_u8(m.required_steps);
            w.write_u8(m.completed_steps);
        }
        ServerMessage::PeerMedicalVisualSync(m) => {
            w.write_u8(0x2B);
            w.write_u32(m.entity_id);
            w.write_u8(validate_tag_max("anim_kind", m.anim_kind, 7)?);
            w.write_str_max("held_item_id", &m.held_item_id, MAX_MED_ITEM_ID_LEN)?;
            w.write_u8(validate_tag_max("target_kind", m.target_kind, 2)?);
            w.write_u32(m.target_id);
            for d in m.zone_dressings {
                w.write_u8(d);
            }
            w.write_u8(validate_tag_max("posture", m.posture, 2)?);
            w.write_vec3_f32("knockdown_impulse", m.knockdown_impulse)?;
            w.write_u16(m.event_seq);
        }
        ServerMessage::CorpsePostMortemUpdate(m) => {
            let hit_zone = validate_corpse_hit_zone(m.hit_zone)?;
            let v4 = m.mutilation_mask != 0 || hit_zone != CORPSE_HIT_ZONE_UNKNOWN;
            w.write_u8(if v4 { 0x48 } else { 0x2C });
            w.write_u32(m.corpse_id);
            w.write_u32(m.owner_entity_id);
            w.write_u8(m.posture as u8);
            w.write_u8(m.destroyed_zones_mask);
            w.write_vec3_f32("impulse", m.impulse)?;
            w.write_u16(m.event_seq);
            if v4 {
                w.write_u16(m.mutilation_mask);
                w.write_u8(hit_zone);
            }
        }
        ServerMessage::WeaponStateSync(m) => {
            w.write_u8(0x30);
            w.write_str_max("weapon_id", &m.weapon_id, MAX_WEAPON_ID_LEN)?;
            w.write_u8(m.chamber_ammo_id);
            w.write_str_max("mag_id", &m.mag_id, MAX_ATTACH_ID_LEN)?;
            w.write_u8(validate_u8_limit("mag_count", m.mag_count, MAX_MAG_ROUNDS)?);
            w.write_u8(validate_u8_limit("mag_cap", m.mag_cap, MAX_MAG_ROUNDS)?);
            w.write_u8(m.fire_mode);
            w.write_u8(m.tactical_mode);
            w.write_bool(m.bolt_locked_open);
            w.write_u8(m.heat_q);
            w.write_u8(m.reload_state);
            w.write_u16(m.reload_remaining_ms);
            encode_equipped_attachments(&mut w, &m.equipped_attachments)?;
            w.write_u8(m.reject_reason);
        }
        ServerMessage::WeaponShotBroadcast(m) => {
            w.write_u8(0x31);
            w.write_u32(m.shooter_entity_id);
            w.write_u8(m.weapon_kind);
            w.write_u8(m.muzzle_kind);
            w.write_u8(m.ammo_id);
            w.write_bool(m.suppressed);
            w.write_vec3_f64("muzzle_world", m.muzzle_world)?;
            w.write_vec3_f32("velocity", m.velocity)?;
            w.write_u8(m.enclosure_q);
        }
        ServerMessage::WeaponBulletImpact(m) => {
            w.write_u8(0x32);
            w.write_vec3_f64("pos", m.pos)?;
            w.write_vec3_f32("normal", m.normal)?;
            w.write_u8(m.material_class);
            w.write_u8(m.ammo_id);
            w.write_bool(m.penetrated);
            w.write_opt(m.exit_pos, |w, pt| w.write_vec3_f64("exit_pos", pt))?;
            w.write_bool(m.break_block);
        }
        ServerMessage::WeaponBulletBounce(m) => {
            w.write_u8(0x33);
            w.write_vec3_f64("pos", m.pos)?;
            w.write_vec3_f32("normal", m.normal)?;
            w.write_vec3_f32("new_vel", m.new_vel)?;
            w.write_u8(m.material_class);
            w.write_u8(m.ammo_id);
            w.write_u8(m.bounce_index);
        }
        ServerMessage::MagPackSessionSync(m) => {
            w.write_u8(0x34);
            w.write_bool(m.active);
            w.write_u8(m.mag_slot);
            w.write_u8(m.box_slot);
            w.write_str_max("mag_id", &m.mag_id, MAX_ATTACH_ID_LEN)?;
            w.write_u8(validate_u8_limit("mag_cap", m.mag_cap, MAX_MAG_ROUNDS)?);
            w.write_bytes_u8("mag_rounds", &m.mag_rounds, MAX_MAG_ROUNDS)?;
            w.write_u8(m.box_ammo_id);
            w.write_u8(m.box_count);
            w.write_u8(m.box_cap);
            w.write_u8(m.reject_reason);
        }
        ServerMessage::PlayerStanceSync(m) => {
            w.write_u8(0x35);
            w.write_u32(m.entity_id);
            w.write_u8(validate_tag_max("stance", m.stance, 2)?);
            w.write_u16(m.transition_ms);
            w.write_bool(m.crawling);
        }
        ServerMessage::PlayerWeaponVisualSync(m) => {
            w.write_u8(0x36);
            w.write_u32(m.entity_id);
            w.write_str_max("weapon_id", &m.weapon_id, MAX_WEAPON_ID_LEN)?;
            encode_equipped_attachments(&mut w, &m.equipped_attachments)?;
            w.write_u8(m.tactical_flags);
            w.write_u8(m.obstruction_q);
            w.write_u8(m.ads_01_q);
            w.write_u8(m.heat_q);
            w.write_bool(m.bolt_locked_open);
        }
        ServerMessage::WeaponHitFeedback(m) => {
            w.write_u8(0x37);
            w.write_u32(m.target_entity_id);
            w.write_u8(m.body_zone);
            w.write_bool(m.penetrated_armor);
            w.write_bool(m.target_downed);
        }
        ServerMessage::PlayerStaminaSync(m) => {
            w.write_u8(0x38);
            w.write_u8(m.leg_stamina_q);
            w.write_u8(m.arm_stamina_q);
            w.write_u8(m.jump_fatigue_q);
            w.write_u8(m.flags);
            w.write_u16(m.jump_cooldown_ms);
            w.write_u16(m.roll_cooldown_ms);
            w.write_u16(m.landing_slow_ms);
            w.write_u8(m.landing_slow_mult_q);
            w.write_u16(m.total_weight_kg_q);
        }
        ServerMessage::PlayerBodyAnimSync(m) => {
            w.write_u8(0x39);
            w.write_u32(m.entity_id);
            w.write_u16(m.locomotion_flags);
            w.write_u8(validate_tag_max(
                "action_kind",
                m.action_kind,
                MAX_BODY_ACTION_KIND,
            )?);
            w.write_u8(m.action_progress_q);
            w.write_i8(m.roll_dir_x_q);
            w.write_i8(m.roll_dir_z_q);
            w.write_u8(m.roll_progress_q);
            w.write_u16(m.fire_seq);
        }
        ServerMessage::PlayerVocalEvent(m) => {
            w.write_u8(0x3A);
            w.write_u32(m.entity_id);
            w.write_u8(validate_tag_max(
                "vocal_kind",
                m.vocal_kind,
                MAX_VOCAL_KIND,
            )?);
            w.write_u8(m.intensity_q);
            w.write_vec3_f64("pos", m.pos)?;
        }
        ServerMessage::PlayerCombatFlinch(m) => {
            w.write_u8(0x3B);
            w.write_u32(m.attacker_id);
            w.write_vec3_f32("dir", m.dir)?;
            w.write_f32("strength_01", m.strength_01)?;
            w.write_bool(m.cancel_ads);
        }
        ServerMessage::PlayerGearSync(m) => {
            w.write_u8(0x3C);
            w.write_u32(m.entity_id);
            w.write_str("helmet_id", &m.helmet_id)?;
            w.write_u8(m.helmet_dur_q);
            w.write_str("vest_id", &m.vest_id)?;
            w.write_u8(m.vest_dur_q);
            w.write_str("front_plate_id", &m.front_plate_id)?;
            w.write_u8(m.front_plate_dur_q);
            w.write_str("back_plate_id", &m.back_plate_id)?;
            w.write_u8(m.back_plate_dur_q);
            w.write_str("backpack_id", &m.backpack_id)?;
            w.write_u8(m.gear_flags);
            let act = m.active_action_kind;
            if act != GEAR_ACTION_NONE && act > MAX_GEAR_ACTION_KIND {
                return Err(ProtocolError::InvalidTag {
                    field: "active_action_kind",
                    value: act,
                });
            }
            w.write_u8(act);
            w.write_u8(m.active_action_progress_q);
            w.write_u16(m.total_gear_kg_q);
        }
        ServerMessage::BackpackContentsSync(m) => {
            w.write_u8(0x3D);
            w.write_str("backpack_id", &m.backpack_id)?;
            if usize::from(m.capacity) > MAX_BACKPACK_SLOTS {
                return Err(ProtocolError::LimitExceeded {
                    field: "capacity",
                    len: usize::from(m.capacity),
                    max: MAX_BACKPACK_SLOTS,
                });
            }
            if m.slots.len() > MAX_BACKPACK_SLOTS {
                return Err(ProtocolError::LimitExceeded {
                    field: "slots",
                    len: m.slots.len(),
                    max: MAX_BACKPACK_SLOTS,
                });
            }
            w.write_u8(m.capacity);
            w.write_bool(m.open);
            w.write_u16(m.total_weight_kg_q);
            w.write_u8(m.slots.len() as u8);
            for slot in &m.slots {
                if usize::from(slot.slot_index) >= MAX_BACKPACK_SLOTS {
                    return Err(ProtocolError::InvalidTag {
                        field: "slot_index",
                        value: slot.slot_index,
                    });
                }
                w.write_u8(slot.slot_index);
                w.write_str("item_id", &slot.item_id)?;
                w.write_str("display_name", &slot.display_name)?;
                w.write_u16(slot.count);
                w.write_u8(slot.durability_q);
            }
        }
        ServerMessage::ArmorImpactEvent(m) => {
            w.write_u8(0x3E);
            w.write_u32(m.target_entity_id);
            w.write_u8(validate_tag_max("body_zone", m.body_zone, 6)?);
            w.write_u8(validate_tag_max(
                "outcome",
                m.outcome,
                MAX_ARMOR_IMPACT_OUTCOME,
            )?);
            w.write_u8(validate_tag_max(
                "material",
                m.material,
                MAX_ARMOR_MATERIAL_TAG,
            )?);
            w.write_vec3_f64("pos", m.pos)?;
            w.write_vec3_f32("normal", m.normal)?;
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
            team_id: r.read_u8()?,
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
            drag_coeff: validate_non_negative("drag_coeff", r.read_f32("drag_coeff")?)?,
            motor_burn_s: validate_non_negative("motor_burn_s", r.read_f32("motor_burn_s")?)?,
            motor_accel_mps2: validate_non_negative(
                "motor_accel_mps2",
                r.read_f32("motor_accel_mps2")?,
            )?,
            guidance_mode: validate_tag_max("guidance_mode", r.read_u8()?, 2)?,
            projectile_model_id: r.read_str_max("projectile_model_id", MAX_ORDNANCE_ID_LEN)?,
            render_scale: validate_positive("render_scale", r.read_f32("render_scale")?)?,
        }),
        0x05 => ServerMessage::ProjectileImpact(ProjectileImpactMsg {
            projectile_id: r.read_u32()?,
            pos: r.read_vec3_f64("pos")?,
            normal: r.read_vec3_f32("normal")?,
            kind: ImpactKind::try_from(r.read_u8()?)?,
            hit_vehicle_id: r.read_opt("hit_vehicle_id", |r| r.read_u32())?,
            in_dir: r.read_vec3_f32("in_dir")?,
            caliber_mm: validate_non_negative("caliber_mm", r.read_f32("caliber_mm")?)?,
            tnt_eq_kg: validate_non_negative("tnt_eq_kg", r.read_f32("tnt_eq_kg")?)?,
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
        0x08 => ServerMessage::SmokeCloud(environment::read_cloud(&mut r)?),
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
        0x41 => ServerMessage::PlayerImpactCue {
            entity_id: r.read_u32()?,
            corpse_id: r.read_u32()?,
            event_seq: r.read_u16()?,
            zone: BodyZone::try_from(r.read_u8()?)?,
            side: r.read_u8()?,
        },
        0x40 => ServerMessage::PlayerFallCue(PlayerFallCueMsg {
            entity_id: r.read_u32()?,
            zone: BodyZone::try_from(r.read_u8()?)?,
            side: r.read_u8()?,
            u: r.read_u8()?,
            v: r.read_u8()?,
            upright: r.read_bool("upright")?,
        }),
        0x0B | 0x42 | 0x43 | 0x47 => ServerMessage::CorpseRagdoll(CorpseRagdollMsg {
            binding: if disc != 0x0B {
                let corpse_id = r.read_u32()?;
                let age_ms = r.read_u16()?;
                let event_seq = r.read_u16()?;
                let yaw_rad = r.read_f32("corpse_yaw")?;
                let (prone, stagger, destroyed_mask, mutilation_mask) = if disc == 0x47 {
                    let prone = r.read_bool("corpse_prone")?;
                    let code = r.read_u8()?;
                    if code > MAX_STAGGER_VARIANT + 1 {
                        return Err(ProtocolError::OutOfRange {
                            field: "corpse_binding",
                        });
                    }
                    (prone, code.checked_sub(1), r.read_u8()?, r.read_u16()?)
                } else {
                    (
                        disc == 0x42 && r.read_bool("corpse_prone")?,
                        (disc == 0x43).then(|| r.read_u8()).transpose()?,
                        r.read_u8()?,
                        0,
                    )
                };
                Some(validate_corpse_binding(CorpseBinding {
                    corpse_id,
                    age_ms,
                    event_seq,
                    yaw_rad,
                    prone,
                    stagger,
                    destroyed_mask,
                    mutilation_mask,
                })?)
            } else {
                None
            },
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
        0x0D | 0x44 | 0x45 | 0x46 => ServerMessage::RagdollNpcBatch(decode_ragdoll_npc_batch(
            &mut r,
            disc != 0x0D,
            disc == 0x45 || disc == 0x46,
            disc == 0x46,
        )?),
        0x0E => ServerMessage::RagdollNpcDespawn(r.read_u32()?),
        0x0F => ServerMessage::VehicleHitDecal(VehicleHitDecalMsg {
            vehicle_id: r.read_u32()?,
            parent_bone: r.read_str("parent_bone")?,
            local_pos: r.read_vec3_f32("local_pos")?,
            local_normal: r.read_vec3_f32("local_normal")?,
            caliber_mm: validate_non_negative("caliber_mm", r.read_f32("caliber_mm")?)?,
            kind: ImpactKind::try_from(r.read_u8()?)?,
            local_dir: r.read_vec3_f32("local_dir")?,
            shell_style: validate_tag_max("shell_style", r.read_u8()?, 3)?,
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
        0x11 => ServerMessage::IndirectSolution(decode_indirect_solution(&mut r)?),
        0x12 => ServerMessage::TacticalMapSnapshot(decode_tactical_map_snapshot(&mut r)?),
        0x13 => ServerMessage::ProjectileUpdateBatch(ProjectileUpdateBatchMsg {
            updates: r.read_vec_u8("updates", MAX_GUIDED_UPDATES, |r| {
                Ok(ProjectileUpdateEntry {
                    projectile_id: r.read_u32()?,
                    pos: r.read_vec3_f64("pos")?,
                    vel: r.read_vec3_f32("vel")?,
                    flight_phase: validate_tag_max("flight_phase", r.read_u8()?, 2)?,
                })
            })?,
        }),
        0x14 => ServerMessage::BackblastEvent(BackblastEventMsg {
            vehicle_id: r.read_u32()?,
            origin: r.read_vec3_f64("origin")?,
            dir: r.read_vec3_f32("dir")?,
            length_m: r.read_f32("length_m")?,
            half_angle_deg: r.read_f32("half_angle_deg")?,
            intensity: r.read_f32("intensity")?,
        }),
        0x15 => ServerMessage::SpotFeedback(SpotFeedbackMsg {
            hit: r.read_bool("hit")?,
            cooldown_s: validate_non_negative("cooldown_s", r.read_f32("cooldown_s")?)?,
            target_id: r.read_opt("target_id", |r| r.read_u32())?,
            target_pos: r.read_opt("target_pos", |r| r.read_vec3_f64("target_pos"))?,
        }),
        0x16 => ServerMessage::MapTileChunk(MapTileChunkMsg {
            tile_x: r.read_i32()?,
            tile_z: r.read_i32()?,
            revision: r.read_u32()?,
            step_blocks: r.read_u8()?,
            side_cells: r.read_u8()?,
            zlib_payload: r.read_bytes("zlib_payload", MAX_MAP_TILE_BYTES)?,
        }),
        0x17 => ServerMessage::UavLauncherState(UavLauncherStateMsg {
            launcher_id: r.read_u32()?,
            team_id: r.read_u8()?,
            spec_id: r.read_str_max("spec_id", MAX_ORDNANCE_ID_LEN)?,
            pos: r.read_vec3_f64("pos")?,
            yaw_rad: r.read_f32("yaw_rad")?,
            state: validate_tag_max("state", r.read_u8()?, 4)?,
            reload_progress: validate_unit_progress(
                "reload_progress",
                r.read_f32("reload_progress")?,
            )?,
            reserve_drones: r.read_u8()?,
        }),
        0x18 => ServerMessage::UavSpawn(decode_uav_spawn(&mut r)?),
        0x19 => ServerMessage::UavStateBatch(decode_uav_state_batch(&mut r)?),
        0x1A => ServerMessage::UavDespawn(UavDespawnMsg {
            uav_id: r.read_u32()?,
            reason: validate_tag_max("reason", r.read_u8()?, 5)?,
            pos: r.read_vec3_f64("pos")?,
            normal: r.read_vec3_f32("normal")?,
            hit_vehicle_id: r.read_opt("hit_vehicle_id", |r| r.read_u32())?,
            warhead_detonated: r.read_bool("warhead_detonated")?,
        }),
        0x1B => ServerMessage::BlastWaveEvent(BlastWaveEventMsg {
            origin: r.read_vec3_f64("origin")?,
            tnt_eq_kg: validate_non_negative("tnt_eq_kg", r.read_f32("tnt_eq_kg")?)?,
            dir: r.read_vec3_f32("dir")?,
            directivity: validate_non_negative("directivity", r.read_f32("directivity")?)?,
            source_kind: validate_tag_max("source_kind", r.read_u8()?, 5)?,
            max_radius_m: validate_non_negative("max_radius_m", r.read_f32("max_radius_m")?)?,
            emitted_tick: r.read_u32()?,
        }),
        0x1C => ServerMessage::GrenadeEvent(GrenadeEventMsg {
            grenade_entity_id: r.read_u32()?,
            thrower_entity_id: r.read_u32()?,
            grenade_id: r.read_str_max("grenade_id", MAX_ORDNANCE_ID_LEN)?,
            event_kind: validate_tag_max("event_kind", r.read_u8()?, 6)?,
            pos: r.read_vec3_f64("pos")?,
            vel: r.read_vec3_f32("vel")?,
            normal: r.read_vec3_f32("normal")?,
            remaining_fuze_s: validate_non_negative(
                "remaining_fuze_s",
                r.read_f32("remaining_fuze_s")?,
            )?,
        }),
        0x1D => ServerMessage::UavDropProjectile(UavDropProjectileMsg {
            drop_id: r.read_u32()?,
            source_uav_id: r.read_u32()?,
            ordnance_id: r.read_str_max("ordnance_id", MAX_ORDNANCE_ID_LEN)?,
            event_kind: validate_tag_max("event_kind", r.read_u8()?, 2)?,
            pos: r.read_vec3_f64("pos")?,
            vel: r.read_vec3_f32("vel")?,
            remaining_fuze_s: validate_non_negative(
                "remaining_fuze_s",
                r.read_f32("remaining_fuze_s")?,
            )?,
        }),
        0x1E => ServerMessage::FpvLinkTelemetry(decode_fpv_link_telemetry(&mut r)?),
        0x1F => ServerMessage::FuelFirePatchSync(FuelFirePatchSyncMsg {
            patches: r.read_vec_u8("patches", MAX_FUEL_FIRE_PATCHES, |r| {
                Ok(FuelFirePatchEntry {
                    patch_id: r.read_u32()?,
                    pos: r.read_vec3_f64("pos")?,
                    radius_m: validate_non_negative("radius_m", r.read_f32("radius_m")?)?,
                    remaining_s: validate_non_negative("remaining_s", r.read_f32("remaining_s")?)?,
                })
            })?,
        }),
        0x20 => ServerMessage::FiberFilamentSync(FiberFilamentSyncMsg {
            uav_id: r.read_u32()?,
            snapped: r.read_bool("snapped")?,
            total_length_m: validate_non_negative("total_length_m", r.read_f32("total_length_m")?)?,
            nodes: r.read_vec_u8("nodes", MAX_FIBER_NODES, |r| r.read_vec3_f32("node"))?,
        }),
        0x21 => ServerMessage::RadioUdpSession(RadioUdpSessionMsg {
            udp_port: r.read_u16()?,
            session_token: r.read_u64()?,
            sample_rate_hz: validate_positive_u16("sample_rate_hz", r.read_u16()?)?,
            frame_ms: validate_positive_u8("frame_ms", r.read_u8()?)?,
        }),
        0x22 => ServerMessage::RadioStateSync(decode_radio_state_sync(&mut r)?),
        0x23 => ServerMessage::RadioSpectrumSnapshot(decode_radio_spectrum_snapshot(&mut r)?),
        0x24 => ServerMessage::RadioScanResult(RadioScanResultMsg {
            target: validate_tag_max("target", r.read_u8()?, 1)?,
            state: validate_tag_max("state", r.read_u8()?, 2)?,
            current_freq_khz: validate_freq_khz("current_freq_khz", r.read_u32()?)?,
        }),
        0x25 => ServerMessage::EwJammerRadioSync(decode_ew_jammer_radio_sync(&mut r)?),
        0x26 => ServerMessage::PeerUavVisualSync(decode_peer_uav_visual_sync(&mut r)?),
        0x27 => ServerMessage::BenchSnapshot(BenchSnapshotMsg {
            drone_id: r.read_str_max("drone_id", MAX_ORDNANCE_ID_LEN)?,
            battery_installed: r.read_bool("battery_installed")?,
            item_id: r.read_str_max("item_id", MAX_ORDNANCE_ID_LEN)?,
        }),
        0x28 => ServerMessage::MedicalDetailedState(decode_medical_detailed_state(&mut r)?),
        0x29 => ServerMessage::MedicalInspectSnapshot(decode_medical_inspect_snapshot(&mut r)?),
        0x2D => {
            let m = MedicalHoldSyncMsg {
                entity_id: r.read_u32()?,
                session_id: r.read_u32()?,
                request_id: r.read_u32()?,
                status: validate_tag_max("status", r.read_u8()?, 2)?,
                target_kind: validate_tag_max("target_kind", r.read_u8()?, 2)?,
                target_id: r.read_u32()?,
                zone: BodyZone::try_from(r.read_u8()?)?,
                elapsed_ticks: r.read_u16()?,
                duration_ticks: r.read_u16()?,
                steps: r.read_u8()?,
                item_id: r.read_str_max("item_id", MAX_MED_ITEM_ID_LEN)?,
            };
            if m.duration_ticks == 0 || m.elapsed_ticks > m.duration_ticks {
                return Err(ProtocolError::OutOfRange {
                    field: "medical_ticks",
                });
            }
            ServerMessage::MedicalHoldSync(m)
        }
        0x2A => ServerMessage::MedicalSessionAck(MedicalSessionAckMsg {
            session_id: r.read_u32()?,
            status: validate_tag_max("status", r.read_u8()?, 7)?,
            required_steps: r.read_u8()?,
            completed_steps: r.read_u8()?,
        }),
        0x2B => {
            let entity_id = r.read_u32()?;
            let anim_kind = validate_tag_max("anim_kind", r.read_u8()?, 7)?;
            let held_item_id = r.read_str_max("held_item_id", MAX_MED_ITEM_ID_LEN)?;
            let target_kind = validate_tag_max("target_kind", r.read_u8()?, 2)?;
            let target_id = r.read_u32()?;
            let zone_dressings = [
                r.read_u8()?,
                r.read_u8()?,
                r.read_u8()?,
                r.read_u8()?,
                r.read_u8()?,
                r.read_u8()?,
                r.read_u8()?,
            ];
            let posture = validate_tag_max("posture", r.read_u8()?, 2)?;
            let knockdown_impulse = r.read_vec3_f32("knockdown_impulse")?;
            let event_seq = r.read_u16()?;
            ServerMessage::PeerMedicalVisualSync(PeerMedicalVisualSyncMsg {
                entity_id,
                anim_kind,
                held_item_id,
                target_kind,
                target_id,
                zone_dressings,
                posture,
                knockdown_impulse,
                event_seq,
            })
        }
        0x2C | 0x48 => ServerMessage::CorpsePostMortemUpdate(CorpsePostMortemUpdateMsg {
            corpse_id: r.read_u32()?,
            owner_entity_id: r.read_u32()?,
            posture: NpcPosture::try_from(r.read_u8()?)?,
            destroyed_zones_mask: r.read_u8()?,
            impulse: r.read_vec3_f32("impulse")?,
            event_seq: r.read_u16()?,
            mutilation_mask: if disc == 0x48 { r.read_u16()? } else { 0 },
            hit_zone: if disc == 0x48 {
                validate_corpse_hit_zone(r.read_u8()?)?
            } else {
                CORPSE_HIT_ZONE_UNKNOWN
            },
        }),
        0x30 => ServerMessage::WeaponStateSync(WeaponStateSyncMsg {
            weapon_id: r.read_str_max("weapon_id", MAX_WEAPON_ID_LEN)?,
            chamber_ammo_id: r.read_u8()?,
            mag_id: r.read_str_max("mag_id", MAX_ATTACH_ID_LEN)?,
            mag_count: validate_u8_limit("mag_count", r.read_u8()?, MAX_MAG_ROUNDS)?,
            mag_cap: validate_u8_limit("mag_cap", r.read_u8()?, MAX_MAG_ROUNDS)?,
            fire_mode: r.read_u8()?,
            tactical_mode: r.read_u8()?,
            bolt_locked_open: r.read_bool("bolt_locked_open")?,
            heat_q: r.read_u8()?,
            reload_state: r.read_u8()?,
            reload_remaining_ms: r.read_u16()?,
            equipped_attachments: decode_equipped_attachments(&mut r)?,
            reject_reason: r.read_u8()?,
        }),
        0x31 => ServerMessage::WeaponShotBroadcast(WeaponShotBroadcastMsg {
            shooter_entity_id: r.read_u32()?,
            weapon_kind: r.read_u8()?,
            muzzle_kind: r.read_u8()?,
            ammo_id: r.read_u8()?,
            suppressed: r.read_bool("suppressed")?,
            muzzle_world: r.read_vec3_f64("muzzle_world")?,
            velocity: r.read_vec3_f32("velocity")?,
            enclosure_q: r.read_u8()?,
        }),
        0x32 => ServerMessage::WeaponBulletImpact(WeaponBulletImpactMsg {
            pos: r.read_vec3_f64("pos")?,
            normal: r.read_vec3_f32("normal")?,
            material_class: r.read_u8()?,
            ammo_id: r.read_u8()?,
            penetrated: r.read_bool("penetrated")?,
            exit_pos: r.read_opt("exit_pos", |r| r.read_vec3_f64("exit_pos"))?,
            break_block: r.read_bool("break_block")?,
        }),
        0x33 => ServerMessage::WeaponBulletBounce(WeaponBulletBounceMsg {
            pos: r.read_vec3_f64("pos")?,
            normal: r.read_vec3_f32("normal")?,
            new_vel: r.read_vec3_f32("new_vel")?,
            material_class: r.read_u8()?,
            ammo_id: r.read_u8()?,
            bounce_index: r.read_u8()?,
        }),
        0x34 => ServerMessage::MagPackSessionSync(MagPackSessionSyncMsg {
            active: r.read_bool("active")?,
            mag_slot: r.read_u8()?,
            box_slot: r.read_u8()?,
            mag_id: r.read_str_max("mag_id", MAX_ATTACH_ID_LEN)?,
            mag_cap: validate_u8_limit("mag_cap", r.read_u8()?, MAX_MAG_ROUNDS)?,
            mag_rounds: r.read_bytes_u8("mag_rounds", MAX_MAG_ROUNDS)?,
            box_ammo_id: r.read_u8()?,
            box_count: r.read_u8()?,
            box_cap: r.read_u8()?,
            reject_reason: r.read_u8()?,
        }),
        0x35 => ServerMessage::PlayerStanceSync(PlayerStanceSyncMsg {
            entity_id: r.read_u32()?,
            stance: validate_tag_max("stance", r.read_u8()?, 2)?,
            transition_ms: r.read_u16()?,
            crawling: r.read_bool("crawling")?,
        }),
        0x36 => ServerMessage::PlayerWeaponVisualSync(PlayerWeaponVisualSyncMsg {
            entity_id: r.read_u32()?,
            weapon_id: r.read_str_max("weapon_id", MAX_WEAPON_ID_LEN)?,
            equipped_attachments: decode_equipped_attachments(&mut r)?,
            tactical_flags: r.read_u8()?,
            obstruction_q: r.read_u8()?,
            ads_01_q: r.read_u8()?,
            heat_q: r.read_u8()?,
            bolt_locked_open: r.read_bool("bolt_locked_open")?,
        }),
        0x37 => ServerMessage::WeaponHitFeedback(WeaponHitFeedbackMsg {
            target_entity_id: r.read_u32()?,
            body_zone: r.read_u8()?,
            penetrated_armor: r.read_bool("penetrated_armor")?,
            target_downed: r.read_bool("target_downed")?,
        }),
        0x38 => ServerMessage::PlayerStaminaSync(PlayerStaminaSyncMsg {
            leg_stamina_q: r.read_u8()?,
            arm_stamina_q: r.read_u8()?,
            jump_fatigue_q: r.read_u8()?,
            flags: r.read_u8()?,
            jump_cooldown_ms: r.read_u16()?,
            roll_cooldown_ms: r.read_u16()?,
            landing_slow_ms: r.read_u16()?,
            landing_slow_mult_q: r.read_u8()?,
            total_weight_kg_q: r.read_u16()?,
        }),
        0x39 => ServerMessage::PlayerBodyAnimSync(PlayerBodyAnimSyncMsg {
            entity_id: r.read_u32()?,
            locomotion_flags: r.read_u16()?,
            action_kind: validate_tag_max("action_kind", r.read_u8()?, MAX_BODY_ACTION_KIND)?,
            action_progress_q: r.read_u8()?,
            roll_dir_x_q: r.read_i8()?,
            roll_dir_z_q: r.read_i8()?,
            roll_progress_q: r.read_u8()?,
            fire_seq: r.read_u16()?,
        }),
        0x3A => ServerMessage::PlayerVocalEvent(PlayerVocalEventMsg {
            entity_id: r.read_u32()?,
            vocal_kind: validate_tag_max("vocal_kind", r.read_u8()?, MAX_VOCAL_KIND)?,
            intensity_q: r.read_u8()?,
            pos: r.read_vec3_f64("pos")?,
        }),
        0x3B => ServerMessage::PlayerCombatFlinch(PlayerCombatFlinchMsg {
            attacker_id: r.read_u32()?,
            dir: r.read_vec3_f32("dir")?,
            strength_01: r.read_f32("strength_01")?,
            cancel_ads: r.read_bool("cancel_ads")?,
        }),
        0x3C => {
            let entity_id = r.read_u32()?;
            let helmet_id = r.read_str("helmet_id")?;
            let helmet_dur_q = r.read_u8()?;
            let vest_id = r.read_str("vest_id")?;
            let vest_dur_q = r.read_u8()?;
            let front_plate_id = r.read_str("front_plate_id")?;
            let front_plate_dur_q = r.read_u8()?;
            let back_plate_id = r.read_str("back_plate_id")?;
            let back_plate_dur_q = r.read_u8()?;
            let backpack_id = r.read_str("backpack_id")?;
            let gear_flags = r.read_u8()?;
            let act = r.read_u8()?;
            if act != GEAR_ACTION_NONE && act > MAX_GEAR_ACTION_KIND {
                return Err(ProtocolError::InvalidTag {
                    field: "active_action_kind",
                    value: act,
                });
            }
            let active_action_progress_q = r.read_u8()?;
            let total_gear_kg_q = r.read_u16()?;
            ServerMessage::PlayerGearSync(PlayerGearSyncMsg {
                entity_id,
                helmet_id,
                helmet_dur_q,
                vest_id,
                vest_dur_q,
                front_plate_id,
                front_plate_dur_q,
                back_plate_id,
                back_plate_dur_q,
                backpack_id,
                gear_flags,
                active_action_kind: act,
                active_action_progress_q,
                total_gear_kg_q,
            })
        }
        0x3D => {
            let backpack_id = r.read_str("backpack_id")?;
            let capacity = r.read_u8()?;
            if usize::from(capacity) > MAX_BACKPACK_SLOTS {
                return Err(ProtocolError::LimitExceeded {
                    field: "capacity",
                    len: usize::from(capacity),
                    max: MAX_BACKPACK_SLOTS,
                });
            }
            let open = r.read_bool("open")?;
            let total_weight_kg_q = r.read_u16()?;
            let slot_count = usize::from(r.read_u8()?);
            if slot_count > MAX_BACKPACK_SLOTS {
                return Err(ProtocolError::LimitExceeded {
                    field: "slots",
                    len: slot_count,
                    max: MAX_BACKPACK_SLOTS,
                });
            }
            let mut slots = Vec::with_capacity(slot_count);
            for _ in 0..slot_count {
                let slot_index = r.read_u8()?;
                if usize::from(slot_index) >= MAX_BACKPACK_SLOTS {
                    return Err(ProtocolError::InvalidTag {
                        field: "slot_index",
                        value: slot_index,
                    });
                }
                slots.push(BackpackSlotEntry {
                    slot_index,
                    item_id: r.read_str("item_id")?,
                    display_name: r.read_str("display_name")?,
                    count: r.read_u16()?,
                    durability_q: r.read_u8()?,
                });
            }
            ServerMessage::BackpackContentsSync(BackpackContentsSyncMsg {
                backpack_id,
                capacity,
                open,
                total_weight_kg_q,
                slots,
            })
        }
        0x3E => ServerMessage::ArmorImpactEvent(ArmorImpactEventMsg {
            target_entity_id: r.read_u32()?,
            body_zone: validate_tag_max("body_zone", r.read_u8()?, 6)?,
            outcome: validate_tag_max("outcome", r.read_u8()?, MAX_ARMOR_IMPACT_OUTCOME)?,
            material: validate_tag_max("material", r.read_u8()?, MAX_ARMOR_MATERIAL_TAG)?,
            pos: r.read_vec3_f64("pos")?,
            normal: r.read_vec3_f32("normal")?,
        }),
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
    w.write_u16(m.ext_flags);
    w.write_f32(
        "deploy_progress",
        validate_unit_progress("deploy_progress", m.deploy_progress)?,
    )?;
    w.write_f32("steer_angle_rad", m.steer_angle_rad)?;
    w.write_f32(
        "pod_reload_progress",
        validate_unit_progress("pod_reload_progress", m.pod_reload_progress)?,
    )?;
    w.write_u8(m.active_charge_index);
    w.write_u8(m.remaining_salvo_rounds);
    w.write_u64(m.rocket_tube_mask);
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
        ext_flags: r.read_u16()?,
        deploy_progress: validate_unit_progress("deploy_progress", r.read_f32("deploy_progress")?)?,
        steer_angle_rad: r.read_f32("steer_angle_rad")?,
        pod_reload_progress: validate_unit_progress(
            "pod_reload_progress",
            r.read_f32("pod_reload_progress")?,
        )?,
        active_charge_index: r.read_u8()?,
        remaining_salvo_rounds: r.read_u8()?,
        rocket_tube_mask: r.read_u64()?,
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

fn validate_world_coord_f64(field: &'static str, v: f64) -> Result<f64, ProtocolError> {
    if !v.is_finite() {
        return Err(ProtocolError::NonFiniteFloat { field });
    }
    if v.abs() > MAX_WORLD_COORD_F64 {
        return Err(ProtocolError::OutOfRange { field });
    }
    Ok(v)
}

fn validate_world_pos_f64(field: &'static str, pos: [f64; 3]) -> Result<[f64; 3], ProtocolError> {
    for v in pos {
        validate_world_coord_f64(field, v)?;
    }
    Ok(pos)
}

fn validate_range_f32(
    field: &'static str,
    v: f32,
    min: f32,
    max: f32,
) -> Result<f32, ProtocolError> {
    if !v.is_finite() {
        return Err(ProtocolError::NonFiniteFloat { field });
    }
    if !(min..=max).contains(&v) {
        return Err(ProtocolError::OutOfRange { field });
    }
    Ok(v)
}

fn validate_unit_progress(field: &'static str, v: f32) -> Result<f32, ProtocolError> {
    validate_range_f32(field, v, 0.0, 1.0)
}

fn validate_non_negative(field: &'static str, v: f32) -> Result<f32, ProtocolError> {
    if !v.is_finite() {
        return Err(ProtocolError::NonFiniteFloat { field });
    }
    if v < 0.0 {
        return Err(ProtocolError::OutOfRange { field });
    }
    Ok(v)
}

fn validate_positive(field: &'static str, v: f32) -> Result<f32, ProtocolError> {
    if !v.is_finite() {
        return Err(ProtocolError::NonFiniteFloat { field });
    }
    if v <= 0.0 {
        return Err(ProtocolError::OutOfRange { field });
    }
    Ok(v)
}

fn validate_tag_max(field: &'static str, value: u8, max: u8) -> Result<u8, ProtocolError> {
    if value > max {
        return Err(ProtocolError::InvalidTag { field, value });
    }
    Ok(value)
}

fn validate_u8_limit(field: &'static str, v: u8, max: usize) -> Result<u8, ProtocolError> {
    let len = usize::from(v);
    if len > max {
        return Err(ProtocolError::LimitExceeded { field, len, max });
    }
    Ok(v)
}

fn encode_equipped_attachments(
    w: &mut Writer,
    attachments: &[String; 5],
) -> Result<(), ProtocolError> {
    for att in attachments {
        w.write_str_max("equipped_attachment", att, MAX_ATTACH_ID_LEN)?;
    }
    Ok(())
}

fn decode_equipped_attachments(r: &mut Reader<'_>) -> Result<[String; 5], ProtocolError> {
    Ok([
        r.read_str_max("equipped_attachment", MAX_ATTACH_ID_LEN)?,
        r.read_str_max("equipped_attachment", MAX_ATTACH_ID_LEN)?,
        r.read_str_max("equipped_attachment", MAX_ATTACH_ID_LEN)?,
        r.read_str_max("equipped_attachment", MAX_ATTACH_ID_LEN)?,
        r.read_str_max("equipped_attachment", MAX_ATTACH_ID_LEN)?,
    ])
}

fn validate_charge_index(value: u8) -> Result<u8, ProtocolError> {
    if value <= 7 || value == 0xFF {
        Ok(value)
    } else {
        Err(ProtocolError::InvalidTag {
            field: "charge_index",
            value,
        })
    }
}

fn validate_freq_khz(field: &'static str, v: u32) -> Result<u32, ProtocolError> {
    if !(RADIO_FREQ_MIN_KHZ..=RADIO_FREQ_MAX_KHZ).contains(&v) {
        return Err(ProtocolError::OutOfRange { field });
    }
    Ok(v)
}

fn validate_u16_max(field: &'static str, v: u16, max: u16) -> Result<u16, ProtocolError> {
    if v > max {
        return Err(ProtocolError::OutOfRange { field });
    }
    Ok(v)
}

fn validate_positive_u16(field: &'static str, v: u16) -> Result<u16, ProtocolError> {
    if v == 0 {
        return Err(ProtocolError::OutOfRange { field });
    }
    Ok(v)
}

fn validate_positive_u8(field: &'static str, v: u8) -> Result<u8, ProtocolError> {
    if v == 0 {
        return Err(ProtocolError::OutOfRange { field });
    }
    Ok(v)
}

fn validate_battery_ratio(field: &'static str, v: f32) -> Result<f32, ProtocolError> {
    if !v.is_finite() {
        return Err(ProtocolError::NonFiniteFloat { field });
    }
    if v > 1.0 {
        return Err(ProtocolError::OutOfRange { field });
    }
    Ok(v)
}

fn encode_radio_state_sync(w: &mut Writer, m: &RadioStateSyncMsg) -> Result<(), ProtocolError> {
    w.write_bool(m.handheld_present);
    w.write_bool(m.handheld_power);
    w.write_u32(validate_freq_khz("handheld_freq_khz", m.handheld_freq_khz)?);
    w.write_f32(
        "handheld_vol",
        validate_unit_progress("handheld_vol", m.handheld_vol)?,
    )?;
    w.write_bool(m.handheld_squelch);
    w.write_bool(m.handheld_tx);
    w.write_bool(m.handheld_scanning);
    w.write_slice_u8(
        "nearby_vehicle_radios",
        &m.nearby_vehicle_radios,
        MAX_NEARBY_VEHICLE_RADIOS,
        |w, vr| {
            w.write_u32(vr.vehicle_id);
            w.write_bool(vr.power_on);
            w.write_u32(validate_freq_khz("freq_khz", vr.freq_khz)?);
            w.write_f32("vol_01", validate_unit_progress("vol_01", vr.vol_01)?)?;
            w.write_bool(vr.scanning);
            Ok(())
        },
    )?;
    w.write_slice_u8(
        "active_peers_tx",
        &m.active_peers_tx,
        MAX_PEER_RADIO_VISUALS,
        |w, p| {
            w.write_u32(p.entity_id);
            w.write_bool(p.radio_held);
            w.write_bool(p.radio_power);
            w.write_u8(p.handheld_vol_u8);
            w.write_bool(p.tx_active);
            w.write_bool(p.jammer_held);
            Ok(())
        },
    )?;
    Ok(())
}

fn decode_radio_state_sync(r: &mut Reader<'_>) -> Result<RadioStateSyncMsg, ProtocolError> {
    Ok(RadioStateSyncMsg {
        handheld_present: r.read_bool("handheld_present")?,
        handheld_power: r.read_bool("handheld_power")?,
        handheld_freq_khz: validate_freq_khz("handheld_freq_khz", r.read_u32()?)?,
        handheld_vol: validate_unit_progress("handheld_vol", r.read_f32("handheld_vol")?)?,
        handheld_squelch: r.read_bool("handheld_squelch")?,
        handheld_tx: r.read_bool("handheld_tx")?,
        handheld_scanning: r.read_bool("handheld_scanning")?,
        nearby_vehicle_radios: r.read_vec_u8(
            "nearby_vehicle_radios",
            MAX_NEARBY_VEHICLE_RADIOS,
            |r| {
                Ok(VehicleRadioVisual {
                    vehicle_id: r.read_u32()?,
                    power_on: r.read_bool("power_on")?,
                    freq_khz: validate_freq_khz("freq_khz", r.read_u32()?)?,
                    vol_01: validate_unit_progress("vol_01", r.read_f32("vol_01")?)?,
                    scanning: r.read_bool("scanning")?,
                })
            },
        )?,
        active_peers_tx: r.read_vec_u8("active_peers_tx", MAX_PEER_RADIO_VISUALS, |r| {
            Ok(PeerRadioVisual {
                entity_id: r.read_u32()?,
                radio_held: r.read_bool("radio_held")?,
                radio_power: r.read_bool("radio_power")?,
                handheld_vol_u8: r.read_u8()?,
                tx_active: r.read_bool("tx_active")?,
                jammer_held: r.read_bool("jammer_held")?,
            })
        })?,
    })
}

fn encode_radio_spectrum_snapshot(
    w: &mut Writer,
    m: &RadioSpectrumSnapshotMsg,
) -> Result<(), ProtocolError> {
    w.write_u8(validate_tag_max("device_kind", m.device_kind, 2)?);
    w.write_f32("signal_q", validate_unit_progress("signal_q", m.signal_q)?)?;
    w.write_f32(
        "detune_01",
        validate_unit_progress("detune_01", m.detune_01)?,
    )?;
    w.write_f32(
        "jammer_01",
        validate_unit_progress("jammer_01", m.jammer_01)?,
    )?;
    w.write_u8(validate_tag_max("rx_kind", m.rx_kind, 2)?);
    w.write_slice_u8("peaks", &m.peaks, MAX_SPECTRUM_PEAKS, |w, peak| {
        w.write_u32(validate_freq_khz("freq_khz", peak.freq_khz)?);
        w.write_u8(peak.strength_u8);
        w.write_u8(validate_tag_max("kind", peak.kind, 2)?);
        Ok(())
    })?;
    w.write_slice_u8(
        "jammed_bands",
        &m.jammed_bands,
        MAX_JAMMED_BANDS,
        |w, band| {
            w.write_u32(validate_freq_khz("center_khz", band.center_khz)?);
            w.write_u16(validate_u16_max(
                "half_bw_khz",
                band.half_bw_khz,
                MAX_EW_BW_KHZ,
            )?);
            w.write_u8(band.intensity_u8);
            Ok(())
        },
    )?;
    Ok(())
}

fn decode_radio_spectrum_snapshot(
    r: &mut Reader<'_>,
) -> Result<RadioSpectrumSnapshotMsg, ProtocolError> {
    Ok(RadioSpectrumSnapshotMsg {
        device_kind: validate_tag_max("device_kind", r.read_u8()?, 2)?,
        signal_q: validate_unit_progress("signal_q", r.read_f32("signal_q")?)?,
        detune_01: validate_unit_progress("detune_01", r.read_f32("detune_01")?)?,
        jammer_01: validate_unit_progress("jammer_01", r.read_f32("jammer_01")?)?,
        rx_kind: validate_tag_max("rx_kind", r.read_u8()?, 2)?,
        peaks: r.read_vec_u8("peaks", MAX_SPECTRUM_PEAKS, |r| {
            Ok(SpectrumPeak {
                freq_khz: validate_freq_khz("freq_khz", r.read_u32()?)?,
                strength_u8: r.read_u8()?,
                kind: validate_tag_max("kind", r.read_u8()?, 2)?,
            })
        })?,
        jammed_bands: r.read_vec_u8("jammed_bands", MAX_JAMMED_BANDS, |r| {
            Ok(JammedBand {
                center_khz: validate_freq_khz("center_khz", r.read_u32()?)?,
                half_bw_khz: validate_u16_max("half_bw_khz", r.read_u16()?, MAX_EW_BW_KHZ)?,
                intensity_u8: r.read_u8()?,
            })
        })?,
    })
}

fn encode_ew_jammer_radio_sync(
    w: &mut Writer,
    m: &EwJammerRadioSyncMsg,
) -> Result<(), ProtocolError> {
    w.write_slice_u8("jammers", &m.jammers, MAX_RADIO_JAMMERS, |w, j| {
        w.write_u32(j.jammer_id);
        w.write_u32(j.owner_entity_id);
        w.write_u8(j.team_id);
        w.write_u8(validate_tag_max("placement_mode", j.placement_mode, 2)?);
        w.write_bool(j.active);
        w.write_u8(validate_tag_max("jam_mode", j.jam_mode, 2)?);
        w.write_u32(validate_freq_khz("center_freq_khz", j.center_freq_khz)?);
        w.write_u16(validate_u16_max(
            "half_bw_khz",
            j.half_bw_khz,
            MAX_EW_BW_KHZ,
        )?);
        w.write_vec3_f64("pos", j.pos)?;
        w.write_f32("yaw_rad", j.yaw_rad)?;
        w.write_u32(j.attach_vehicle_id);
        w.write_str_max("attach_bone", &j.attach_bone, MAX_EW_BONE_LEN)?;
        w.write_vec3_f32("attach_local_pos", j.attach_local_pos)?;
        w.write_vec3_f32("attach_local_normal", j.attach_local_normal)?;
        w.write_f32("radius_m", validate_non_negative("radius_m", j.radius_m)?)?;
        w.write_f32(
            "battery_ratio",
            validate_battery_ratio("battery_ratio", j.battery_ratio)?,
        )?;
        w.write_f32("hp_ratio", validate_unit_progress("hp_ratio", j.hp_ratio)?)?;
        w.write_bool(j.just_destroyed);
        Ok(())
    })
}

fn decode_ew_jammer_radio_sync(r: &mut Reader<'_>) -> Result<EwJammerRadioSyncMsg, ProtocolError> {
    Ok(EwJammerRadioSyncMsg {
        jammers: r.read_vec_u8("jammers", MAX_RADIO_JAMMERS, |r| {
            Ok(EwJammerEntry {
                jammer_id: r.read_u32()?,
                owner_entity_id: r.read_u32()?,
                team_id: r.read_u8()?,
                placement_mode: validate_tag_max("placement_mode", r.read_u8()?, 2)?,
                active: r.read_bool("active")?,
                jam_mode: validate_tag_max("jam_mode", r.read_u8()?, 2)?,
                center_freq_khz: validate_freq_khz("center_freq_khz", r.read_u32()?)?,
                half_bw_khz: validate_u16_max("half_bw_khz", r.read_u16()?, MAX_EW_BW_KHZ)?,
                pos: r.read_vec3_f64("pos")?,
                yaw_rad: r.read_f32("yaw_rad")?,
                attach_vehicle_id: r.read_u32()?,
                attach_bone: r.read_str_max("attach_bone", MAX_EW_BONE_LEN)?,
                attach_local_pos: r.read_vec3_f32("attach_local_pos")?,
                attach_local_normal: r.read_vec3_f32("attach_local_normal")?,
                radius_m: validate_non_negative("radius_m", r.read_f32("radius_m")?)?,
                battery_ratio: validate_battery_ratio(
                    "battery_ratio",
                    r.read_f32("battery_ratio")?,
                )?,
                hp_ratio: validate_unit_progress("hp_ratio", r.read_f32("hp_ratio")?)?,
                just_destroyed: r.read_bool("just_destroyed")?,
            })
        })?,
    })
}

fn encode_uav_waypoints(
    w: &mut Writer,
    waypoints: &[UavWaypointEntry],
) -> Result<(), ProtocolError> {
    w.write_slice_u8("waypoints", waypoints, MAX_UAV_WAYPOINTS, |w, wp| {
        w.write_f64("x", validate_world_coord_f64("x", wp.x)?)?;
        w.write_f64("z", validate_world_coord_f64("z", wp.z)?)?;
        w.write_f32(
            "cruise_alt_m",
            validate_range_f32("cruise_alt_m", wp.cruise_alt_m, 20.0, 300.0)?,
        )?;
        Ok(())
    })
}

fn decode_uav_waypoints(r: &mut Reader<'_>) -> Result<Vec<UavWaypointEntry>, ProtocolError> {
    r.read_vec_u8("waypoints", MAX_UAV_WAYPOINTS, |r| {
        Ok(UavWaypointEntry {
            x: validate_world_coord_f64("x", r.read_f64("x")?)?,
            z: validate_world_coord_f64("z", r.read_f64("z")?)?,
            cruise_alt_m: validate_range_f32(
                "cruise_alt_m",
                r.read_f32("cruise_alt_m")?,
                20.0,
                300.0,
            )?,
        })
    })
}

fn encode_uav_launch_order(w: &mut Writer, m: &UavLaunchOrderMsg) -> Result<(), ProtocolError> {
    w.write_u32(m.launcher_id);
    w.write_str_max("uav_spec_id", &m.uav_spec_id, MAX_ORDNANCE_ID_LEN)?;
    w.write_u8(validate_tag_max("terminal_mode", m.terminal_mode, 1)?);
    w.write_f32(
        "default_cruise_alt_m",
        validate_range_f32("default_cruise_alt_m", m.default_cruise_alt_m, 20.0, 300.0)?,
    )?;
    w.write_f32(
        "dive_angle_deg",
        validate_range_f32("dive_angle_deg", m.dive_angle_deg, 20.0, 80.0)?,
    )?;
    w.write_f32(
        "orbit_radius_m",
        validate_range_f32("orbit_radius_m", m.orbit_radius_m, 50.0, 300.0)?,
    )?;
    encode_uav_waypoints(w, &m.waypoints)?;
    w.write_vec3_f64(
        "target_pos",
        validate_world_pos_f64("target_pos", m.target_pos)?,
    )?;
    Ok(())
}

fn decode_uav_launch_order(r: &mut Reader<'_>) -> Result<UavLaunchOrderMsg, ProtocolError> {
    Ok(UavLaunchOrderMsg {
        launcher_id: r.read_u32()?,
        uav_spec_id: r.read_str_max("uav_spec_id", MAX_ORDNANCE_ID_LEN)?,
        terminal_mode: validate_tag_max("terminal_mode", r.read_u8()?, 1)?,
        default_cruise_alt_m: validate_range_f32(
            "default_cruise_alt_m",
            r.read_f32("default_cruise_alt_m")?,
            20.0,
            300.0,
        )?,
        dive_angle_deg: validate_range_f32(
            "dive_angle_deg",
            r.read_f32("dive_angle_deg")?,
            20.0,
            80.0,
        )?,
        orbit_radius_m: validate_range_f32(
            "orbit_radius_m",
            r.read_f32("orbit_radius_m")?,
            50.0,
            300.0,
        )?,
        waypoints: decode_uav_waypoints(r)?,
        target_pos: validate_world_pos_f64("target_pos", r.read_vec3_f64("target_pos")?)?,
    })
}

fn encode_uav_spawn(w: &mut Writer, m: &UavSpawnMsg) -> Result<(), ProtocolError> {
    w.write_u32(m.uav_id);
    w.write_u32(m.owner_launcher_id);
    w.write_u32(m.owner_entity_id);
    w.write_u8(m.team_id);
    w.write_str_max("spec_id", &m.spec_id, MAX_ORDNANCE_ID_LEN)?;
    w.write_str_max("payload_id", &m.payload_id, MAX_ORDNANCE_ID_LEN)?;
    w.write_u16(m.flags);
    w.write_vec3_f64("pos", m.pos)?;
    w.write_vec3_f32("vel", m.vel)?;
    w.write_f32("yaw_rad", m.yaw_rad)?;
    w.write_f32("pitch_rad", m.pitch_rad)?;
    w.write_f32("roll_rad", m.roll_rad)?;
    w.write_u8(validate_tag_max("terminal_mode", m.terminal_mode, 1)?);
    w.write_f32(
        "orbit_radius_m",
        validate_non_negative("orbit_radius_m", m.orbit_radius_m)?,
    )?;
    encode_uav_waypoints(w, &m.waypoints)?;
    w.write_vec3_f64("target_pos", m.target_pos)?;
    Ok(())
}

fn decode_uav_spawn(r: &mut Reader<'_>) -> Result<UavSpawnMsg, ProtocolError> {
    Ok(UavSpawnMsg {
        uav_id: r.read_u32()?,
        owner_launcher_id: r.read_u32()?,
        owner_entity_id: r.read_u32()?,
        team_id: r.read_u8()?,
        spec_id: r.read_str_max("spec_id", MAX_ORDNANCE_ID_LEN)?,
        payload_id: r.read_str_max("payload_id", MAX_ORDNANCE_ID_LEN)?,
        flags: r.read_u16()?,
        pos: r.read_vec3_f64("pos")?,
        vel: r.read_vec3_f32("vel")?,
        yaw_rad: r.read_f32("yaw_rad")?,
        pitch_rad: r.read_f32("pitch_rad")?,
        roll_rad: r.read_f32("roll_rad")?,
        terminal_mode: validate_tag_max("terminal_mode", r.read_u8()?, 1)?,
        orbit_radius_m: validate_non_negative("orbit_radius_m", r.read_f32("orbit_radius_m")?)?,
        waypoints: decode_uav_waypoints(r)?,
        target_pos: r.read_vec3_f64("target_pos")?,
    })
}

fn encode_uav_state_batch(w: &mut Writer, m: &UavStateBatchMsg) -> Result<(), ProtocolError> {
    w.write_u32(m.server_tick);
    w.write_slice_u8("entries", &m.entries, MAX_UAV_STATES, |w, e| {
        w.write_u32(e.uav_id);
        w.write_vec3_f64("pos", e.pos)?;
        w.write_vec3_f32("vel", e.vel)?;
        w.write_f32("yaw_rad", e.yaw_rad)?;
        w.write_f32("pitch_rad", e.pitch_rad)?;
        w.write_f32("roll_rad", e.roll_rad)?;
        w.write_f32("elevon_left_rad", e.elevon_left_rad)?;
        w.write_f32("elevon_right_rad", e.elevon_right_rad)?;
        w.write_f32("gimbal_yaw_rad", e.gimbal_yaw_rad)?;
        w.write_f32("gimbal_pitch_rad", e.gimbal_pitch_rad)?;
        w.write_f32("prop_rpm", validate_non_negative("prop_rpm", e.prop_rpm)?)?;
        w.write_u8(e.flight_phase.as_u8());
        w.write_u16(e.flags);
        w.write_f32(
            "remaining_fuel_s",
            validate_non_negative("remaining_fuel_s", e.remaining_fuel_s)?,
        )?;
        w.write_u8(e.active_waypoint_idx);
        Ok(())
    })
}

fn decode_uav_state_batch(r: &mut Reader<'_>) -> Result<UavStateBatchMsg, ProtocolError> {
    Ok(UavStateBatchMsg {
        server_tick: r.read_u32()?,
        entries: r.read_vec_u8("entries", MAX_UAV_STATES, |r| {
            Ok(UavStateEntry {
                uav_id: r.read_u32()?,
                pos: r.read_vec3_f64("pos")?,
                vel: r.read_vec3_f32("vel")?,
                yaw_rad: r.read_f32("yaw_rad")?,
                pitch_rad: r.read_f32("pitch_rad")?,
                roll_rad: r.read_f32("roll_rad")?,
                elevon_left_rad: r.read_f32("elevon_left_rad")?,
                elevon_right_rad: r.read_f32("elevon_right_rad")?,
                gimbal_yaw_rad: r.read_f32("gimbal_yaw_rad")?,
                gimbal_pitch_rad: r.read_f32("gimbal_pitch_rad")?,
                prop_rpm: validate_non_negative("prop_rpm", r.read_f32("prop_rpm")?)?,
                flight_phase: UavFlightPhase::try_from(r.read_u8()?)?,
                flags: r.read_u16()?,
                remaining_fuel_s: validate_non_negative(
                    "remaining_fuel_s",
                    r.read_f32("remaining_fuel_s")?,
                )?,
                active_waypoint_idx: r.read_u8()?,
            })
        })?,
    })
}

fn encode_fpv_link_telemetry(w: &mut Writer, m: &FpvLinkTelemetryMsg) -> Result<(), ProtocolError> {
    w.write_u32(m.uav_id);
    w.write_u8(validate_tag_max("signal_mode", m.signal_mode, 3)?);
    w.write_f32("link_q", validate_unit_progress("link_q", m.link_q)?)?;
    w.write_f32(
        "jammer_intensity",
        validate_unit_progress("jammer_intensity", m.jammer_intensity)?,
    )?;
    w.write_bool(m.fiber_optic);
    w.write_f32(
        "fiber_used_m",
        validate_non_negative("fiber_used_m", m.fiber_used_m)?,
    )?;
    w.write_f32(
        "fiber_max_m",
        validate_non_negative("fiber_max_m", m.fiber_max_m)?,
    )?;
    w.write_f32(
        "fiber_tension_01",
        validate_unit_progress("fiber_tension_01", m.fiber_tension_01)?,
    )?;
    w.write_f32(
        "battery_ratio",
        validate_unit_progress("battery_ratio", m.battery_ratio)?,
    )?;
    w.write_f32("agl_altitude_m", m.agl_altitude_m)?;
    w.write_f32(
        "drop_fall_time_s",
        validate_non_negative("drop_fall_time_s", m.drop_fall_time_s)?,
    )?;
    w.write_u32(m.optical_lock_vehicle_id);
    w.write_vec3_f64("optical_lock_world_pos", m.optical_lock_world_pos)?;
    w.write_u8(m.remaining_drops);
    w.write_str_max(
        "loaded_payload_id",
        &m.loaded_payload_id,
        MAX_ORDNANCE_ID_LEN,
    )?;
    Ok(())
}

fn decode_fpv_link_telemetry(r: &mut Reader<'_>) -> Result<FpvLinkTelemetryMsg, ProtocolError> {
    Ok(FpvLinkTelemetryMsg {
        uav_id: r.read_u32()?,
        signal_mode: validate_tag_max("signal_mode", r.read_u8()?, 3)?,
        link_q: validate_unit_progress("link_q", r.read_f32("link_q")?)?,
        jammer_intensity: validate_unit_progress(
            "jammer_intensity",
            r.read_f32("jammer_intensity")?,
        )?,
        fiber_optic: r.read_bool("fiber_optic")?,
        fiber_used_m: validate_non_negative("fiber_used_m", r.read_f32("fiber_used_m")?)?,
        fiber_max_m: validate_non_negative("fiber_max_m", r.read_f32("fiber_max_m")?)?,
        fiber_tension_01: validate_unit_progress(
            "fiber_tension_01",
            r.read_f32("fiber_tension_01")?,
        )?,
        battery_ratio: validate_unit_progress("battery_ratio", r.read_f32("battery_ratio")?)?,
        agl_altitude_m: r.read_f32("agl_altitude_m")?,
        drop_fall_time_s: validate_non_negative(
            "drop_fall_time_s",
            r.read_f32("drop_fall_time_s")?,
        )?,
        optical_lock_vehicle_id: r.read_u32()?,
        optical_lock_world_pos: r.read_vec3_f64("optical_lock_world_pos")?,
        remaining_drops: r.read_u8()?,
        loaded_payload_id: r.read_str_max("loaded_payload_id", MAX_ORDNANCE_ID_LEN)?,
    })
}

fn encode_peer_uav_visual_sync(
    w: &mut Writer,
    m: &PeerUavVisualSyncMsg,
) -> Result<(), ProtocolError> {
    w.write_slice_u8("peers", &m.peers, MAX_PEER_UAV_VISUALS, |w, p| {
        w.write_u32(p.entity_id);
        w.write_str_max("held_item_id", &p.held_item_id, MAX_ORDNANCE_ID_LEN)?;
        w.write_bool(p.goggles_worn);
        w.write_bool(p.goggles_down);
        w.write_bool(p.operator_live);
        w.write_f32(
            "stick_left_x",
            validate_range_f32("stick_left_x", p.stick_left_x, -1.0, 1.0)?,
        )?;
        w.write_f32(
            "stick_left_y",
            validate_range_f32("stick_left_y", p.stick_left_y, -1.0, 1.0)?,
        )?;
        w.write_f32(
            "stick_right_x",
            validate_range_f32("stick_right_x", p.stick_right_x, -1.0, 1.0)?,
        )?;
        w.write_f32(
            "stick_right_y",
            validate_range_f32("stick_right_y", p.stick_right_y, -1.0, 1.0)?,
        )?;
        w.write_bool(p.grenade_pin_pulled);
        w.write_bool(p.grenade_spoon_popped);
        Ok(())
    })
}

fn decode_peer_uav_visual_sync(r: &mut Reader<'_>) -> Result<PeerUavVisualSyncMsg, ProtocolError> {
    Ok(PeerUavVisualSyncMsg {
        peers: r.read_vec_u8("peers", MAX_PEER_UAV_VISUALS, |r| {
            Ok(PeerUavVisualEntry {
                entity_id: r.read_u32()?,
                held_item_id: r.read_str_max("held_item_id", MAX_ORDNANCE_ID_LEN)?,
                goggles_worn: r.read_bool("goggles_worn")?,
                goggles_down: r.read_bool("goggles_down")?,
                operator_live: r.read_bool("operator_live")?,
                stick_left_x: validate_range_f32(
                    "stick_left_x",
                    r.read_f32("stick_left_x")?,
                    -1.0,
                    1.0,
                )?,
                stick_left_y: validate_range_f32(
                    "stick_left_y",
                    r.read_f32("stick_left_y")?,
                    -1.0,
                    1.0,
                )?,
                stick_right_x: validate_range_f32(
                    "stick_right_x",
                    r.read_f32("stick_right_x")?,
                    -1.0,
                    1.0,
                )?,
                stick_right_y: validate_range_f32(
                    "stick_right_y",
                    r.read_f32("stick_right_y")?,
                    -1.0,
                    1.0,
                )?,
                grenade_pin_pulled: r.read_bool("grenade_pin_pulled")?,
                grenade_spoon_popped: r.read_bool("grenade_spoon_popped")?,
            })
        })?,
    })
}

fn encode_indirect_solution(w: &mut Writer, m: &IndirectSolutionMsg) -> Result<(), ProtocolError> {
    w.write_u32(m.vehicle_id);
    w.write_bool(m.feasible);
    w.write_u8(validate_tag_max("reject_reason", m.reject_reason, 7)?);
    w.write_u8(m.resolved_charge);
    w.write_f32("target_yaw_rad", m.target_yaw_rad)?;
    w.write_f32("target_pitch_rad", m.target_pitch_rad)?;
    w.write_f32("flight_time_s", m.flight_time_s)?;
    w.write_f32("apex_y", m.apex_y)?;
    w.write_f32("disp_long_m", m.disp_long_m)?;
    w.write_f32("disp_lat_m", m.disp_lat_m)?;
    w.write_f32("aim_bloom", m.aim_bloom)?;
    w.write_opt(m.obstacle_hit, |w, pt| w.write_vec3_f64("obstacle_hit", pt))?;
    w.write_slice_u8(
        "mrsi_schedule",
        &m.mrsi_schedule,
        MAX_MRSI_ROUNDS,
        |w, entry| {
            w.write_u8(entry.charge_idx);
            w.write_f32("pitch_rad", entry.pitch_rad)?;
            w.write_f32("fire_delay_s", entry.fire_delay_s)?;
            w.write_f32("flight_time_s", entry.flight_time_s)?;
            Ok(())
        },
    )?;
    w.write_f32("salvo_first_impact_s", m.salvo_first_impact_s)?;
    w.write_f32("salvo_last_impact_s", m.salvo_last_impact_s)?;
    Ok(())
}

fn decode_indirect_solution(r: &mut Reader<'_>) -> Result<IndirectSolutionMsg, ProtocolError> {
    Ok(IndirectSolutionMsg {
        vehicle_id: r.read_u32()?,
        feasible: r.read_bool("feasible")?,
        reject_reason: validate_tag_max("reject_reason", r.read_u8()?, 7)?,
        resolved_charge: r.read_u8()?,
        target_yaw_rad: r.read_f32("target_yaw_rad")?,
        target_pitch_rad: r.read_f32("target_pitch_rad")?,
        flight_time_s: r.read_f32("flight_time_s")?,
        apex_y: r.read_f32("apex_y")?,
        disp_long_m: r.read_f32("disp_long_m")?,
        disp_lat_m: r.read_f32("disp_lat_m")?,
        aim_bloom: r.read_f32("aim_bloom")?,
        obstacle_hit: r.read_opt("obstacle_hit", |r| r.read_vec3_f64("obstacle_hit"))?,
        mrsi_schedule: r.read_vec_u8("mrsi_schedule", MAX_MRSI_ROUNDS, |r| {
            Ok(MrsiRoundPlan {
                charge_idx: r.read_u8()?,
                pitch_rad: r.read_f32("pitch_rad")?,
                fire_delay_s: r.read_f32("fire_delay_s")?,
                flight_time_s: r.read_f32("flight_time_s")?,
            })
        })?,
        salvo_first_impact_s: r.read_f32("salvo_first_impact_s")?,
        salvo_last_impact_s: r.read_f32("salvo_last_impact_s")?,
    })
}

fn encode_tactical_map_snapshot(
    w: &mut Writer,
    m: &TacticalMapSnapshotMsg,
) -> Result<(), ProtocolError> {
    w.write_u32(m.server_tick);
    w.write_slice_u8("blips", &m.blips, MAX_MAP_BLIPS, |w, b| {
        w.write_u32(b.id);
        w.write_u8(b.team);
        w.write_u8(b.unit_kind);
        w.write_vec3_f64("pos", b.pos)?;
        w.write_f32("yaw_rad", b.yaw_rad)?;
        w.write_f32("remaining_s", b.remaining_s)?;
        Ok(())
    })?;
    w.write_slice_u8("laser_spots", &m.laser_spots, MAX_LASER_SPOTS, |w, s| {
        w.write_u32(s.spotter_id);
        w.write_vec3_f64("pos", s.pos)?;
        w.write_f32("remaining_s", s.remaining_s)?;
        Ok(())
    })?;
    Ok(())
}

fn decode_tactical_map_snapshot(
    r: &mut Reader<'_>,
) -> Result<TacticalMapSnapshotMsg, ProtocolError> {
    Ok(TacticalMapSnapshotMsg {
        server_tick: r.read_u32()?,
        blips: r.read_vec_u8("blips", MAX_MAP_BLIPS, |r| {
            Ok(MapBlip {
                id: r.read_u32()?,
                team: r.read_u8()?,
                unit_kind: r.read_u8()?,
                pos: r.read_vec3_f64("pos")?,
                yaw_rad: r.read_f32("yaw_rad")?,
                remaining_s: r.read_f32("remaining_s")?,
            })
        })?,
        laser_spots: r.read_vec_u8("laser_spots", MAX_LASER_SPOTS, |r| {
            Ok(LaserSpotBlip {
                spotter_id: r.read_u32()?,
                pos: r.read_vec3_f64("pos")?,
                remaining_s: r.read_f32("remaining_s")?,
            })
        })?,
    })
}

fn encode_ragdoll_npc_batch(
    w: &mut Writer,
    m: &RagdollNpcBatchMsg,
    has_fall: bool,
    has_ext: bool,
    has_mutilation: bool,
) -> Result<(), ProtocolError> {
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
        let anim_progress = validate_unit_progress("anim_progress", entry.anim_progress)?;
        w.write_f32("anim_progress", anim_progress)?;
        w.write_u8(entry.destroyed_zones_mask);
        w.write_vec3_f32("impulse", entry.impulse)?;
        w.write_u16(entry.event_seq);
        if entry.helmet_visual_id > crate::messages::MAX_NPC_HELMET_VISUAL {
            return Err(ProtocolError::InvalidTag {
                field: "helmet_visual_id",
                value: entry.helmet_visual_id,
            });
        }
        if entry.vest_visual_id > crate::messages::MAX_NPC_VEST_VISUAL {
            return Err(ProtocolError::InvalidTag {
                field: "vest_visual_id",
                value: entry.vest_visual_id,
            });
        }
        if entry.weapon_visual_id > crate::messages::MAX_NPC_WEAPON_VISUAL {
            return Err(ProtocolError::InvalidTag {
                field: "weapon_visual_id",
                value: entry.weapon_visual_id,
            });
        }
        w.write_u8(entry.helmet_visual_id);
        w.write_u8(entry.vest_visual_id);
        w.write_u8(entry.weapon_visual_id);
        w.write_u8(entry.ai_flags);
        if has_fall {
            if let Some(f) = entry.fall {
                if f.generation == 0 || f.stagger.is_some_and(|k| k > MAX_STAGGER_VARIANT) {
                    return Err(ProtocolError::OutOfRange { field: "npc_fall" });
                }
                w.write_u16(f.generation);
                w.write_u16(f.age_ms);
                w.write_u8(f.stagger.map_or(0, |k| k + 1));
            } else {
                w.write_u16(0);
                w.write_u16(0);
                w.write_u8(0);
            }
        }
        if has_ext {
            if entry.skin_visual_id > crate::messages::MAX_NPC_SKIN_VISUAL {
                return Err(ProtocolError::InvalidTag {
                    field: "skin_visual_id",
                    value: entry.skin_visual_id,
                });
            }
            w.write_u8(entry.ai_ext_flags);
            w.write_u8(entry.skin_visual_id);
        }
        if has_mutilation {
            w.write_u16(entry.mutilation_mask);
        }
    }
    Ok(())
}

fn decode_ragdoll_npc_batch(
    r: &mut Reader<'_>,
    has_fall: bool,
    has_ext: bool,
    has_mutilation: bool,
) -> Result<RagdollNpcBatchMsg, ProtocolError> {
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
        let anim_progress = validate_unit_progress("anim_progress", r.read_f32("anim_progress")?)?;
        let destroyed_zones_mask = r.read_u8()?;
        let impulse = r.read_vec3_f32("impulse")?;
        let event_seq = r.read_u16()?;
        let helmet_visual_id = r.read_u8()?;
        if helmet_visual_id > crate::messages::MAX_NPC_HELMET_VISUAL {
            return Err(ProtocolError::InvalidTag {
                field: "helmet_visual_id",
                value: helmet_visual_id,
            });
        }
        let vest_visual_id = r.read_u8()?;
        if vest_visual_id > crate::messages::MAX_NPC_VEST_VISUAL {
            return Err(ProtocolError::InvalidTag {
                field: "vest_visual_id",
                value: vest_visual_id,
            });
        }
        let weapon_visual_id = r.read_u8()?;
        if weapon_visual_id > crate::messages::MAX_NPC_WEAPON_VISUAL {
            return Err(ProtocolError::InvalidTag {
                field: "weapon_visual_id",
                value: weapon_visual_id,
            });
        }
        let ai_flags = r.read_u8()?;
        let fall = if has_fall {
            let generation = r.read_u16()?;
            let age_ms = r.read_u16()?;
            let code = r.read_u8()?;
            if code > MAX_STAGGER_VARIANT + 1 || (generation == 0 && (age_ms != 0 || code != 0)) {
                return Err(ProtocolError::OutOfRange { field: "npc_fall" });
            }
            (generation != 0).then_some(NpcFall {
                generation,
                age_ms,
                stagger: code.checked_sub(1),
            })
        } else {
            None
        };
        let (ai_ext_flags, skin_visual_id) = if has_ext {
            let ext = r.read_u8()?;
            let skin = r.read_u8()?;
            if skin > crate::messages::MAX_NPC_SKIN_VISUAL {
                return Err(ProtocolError::InvalidTag {
                    field: "skin_visual_id",
                    value: skin,
                });
            }
            (ext, skin)
        } else {
            (0, 0)
        };
        let mutilation_mask = if has_mutilation { r.read_u16()? } else { 0 };
        npcs.push(RagdollNpcEntry {
            fall,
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
            helmet_visual_id,
            vest_visual_id,
            weapon_visual_id,
            ai_flags,
            ai_ext_flags,
            skin_visual_id,
            mutilation_mask,
        });
    }
    Ok(RagdollNpcBatchMsg { npcs })
}

fn encode_detailed_zones(
    w: &mut Writer,
    zones: &[DetailedZoneEntry; 7],
) -> Result<(), ProtocolError> {
    for z in zones {
        w.write_u8(z.zone as u8);
        w.write_f32("hp", z.hp)?;
        w.write_f32("max_hp_cap", z.max_hp_cap)?;
        w.write_f32("base_max_hp", z.base_max_hp)?;
        w.write_u8(z.dressings_mask);
        w.write_slice_u8("wounds", &z.wounds, MAX_WOUNDS_PER_ZONE, |w, wound| {
            w.write_u8(wound.wound_id);
            w.write_u8(validate_tag_max("wound_kind", wound.kind, 4)?);
            w.write_f32(
                "severity_01",
                validate_unit_progress("severity_01", wound.severity_01)?,
            )?;
            w.write_u8(validate_tag_max("surface_side", wound.surface_side, 3)?);
            w.write_f32(
                "surface_u",
                validate_unit_progress("surface_u", wound.surface_u)?,
            )?;
            w.write_f32(
                "surface_v",
                validate_unit_progress("surface_v", wound.surface_v)?,
            )?;
            Ok(())
        })?;
    }
    Ok(())
}

fn decode_detailed_zones(r: &mut Reader<'_>) -> Result<[DetailedZoneEntry; 7], ProtocolError> {
    let mut vec = Vec::with_capacity(7);
    for _ in 0..7 {
        let zone = BodyZone::try_from(r.read_u8()?)?;
        let hp = r.read_f32("hp")?;
        let max_hp_cap = r.read_f32("max_hp_cap")?;
        let base_max_hp = r.read_f32("base_max_hp")?;
        let dressings_mask = r.read_u8()?;
        let wounds = r.read_vec_u8("wounds", MAX_WOUNDS_PER_ZONE, |r| {
            Ok(WoundWireEntry {
                wound_id: r.read_u8()?,
                kind: validate_tag_max("wound_kind", r.read_u8()?, 4)?,
                severity_01: validate_unit_progress("severity_01", r.read_f32("severity_01")?)?,
                surface_side: validate_tag_max("surface_side", r.read_u8()?, 3)?,
                surface_u: validate_unit_progress("surface_u", r.read_f32("surface_u")?)?,
                surface_v: validate_unit_progress("surface_v", r.read_f32("surface_v")?)?,
            })
        })?;
        vec.push(DetailedZoneEntry {
            zone,
            hp,
            max_hp_cap,
            base_max_hp,
            dressings_mask,
            wounds,
        });
    }
    vec.try_into().map_err(|_| ProtocolError::UnexpectedEof)
}

fn encode_medical_detailed_state(
    w: &mut Writer,
    m: &MedicalDetailedStateMsg,
) -> Result<(), ProtocolError> {
    w.write_u32(m.entity_id);
    w.write_u8(m.life_state as u8);
    w.write_f32(
        "bleedout_s",
        validate_non_negative("bleedout_s", m.bleedout_s)?,
    )?;
    w.write_f32(
        "death_elapsed_s",
        validate_non_negative("death_elapsed_s", m.death_elapsed_s)?,
    )?;
    w.write_u8(validate_tag_max("posture", m.posture, 2)?);
    w.write_vec3_f32("knockdown_impulse", m.knockdown_impulse)?;
    w.write_f32("energy", validate_non_negative("energy", m.energy)?)?;
    w.write_f32(
        "hydration",
        validate_non_negative("hydration", m.hydration)?,
    )?;
    w.write_f32("pain_01", validate_unit_progress("pain_01", m.pain_01)?)?;
    w.write_f32(
        "effective_pain_01",
        validate_unit_progress("effective_pain_01", m.effective_pain_01)?,
    )?;
    w.write_f32(
        "painkiller_s",
        validate_non_negative("painkiller_s", m.painkiller_s)?,
    )?;
    w.write_f32(
        "painkiller_strength",
        validate_unit_progress("painkiller_strength", m.painkiller_strength)?,
    )?;
    w.write_f32(
        "toxicity_01",
        validate_non_negative("toxicity_01", m.toxicity_01)?,
    )?;
    w.write_f32(
        "nausea_01",
        validate_unit_progress("nausea_01", m.nausea_01)?,
    )?;
    w.write_f32(
        "adrenaline_s",
        validate_non_negative("adrenaline_s", m.adrenaline_s)?,
    )?;
    w.write_u16(m.vomit_event_seq);
    w.write_u16(m.cough_event_seq);
    w.write_u8(validate_tag_max("limp_mode", m.limp_mode, 3)?);
    w.write_f32(
        "movement_speed_mult",
        validate_non_negative("movement_speed_mult", m.movement_speed_mult)?,
    )?;
    w.write_f32(
        "aim_sway_mult",
        validate_non_negative("aim_sway_mult", m.weapon_mods.aim_sway_mult)?,
    )?;
    w.write_f32(
        "recoil_mult",
        validate_non_negative("recoil_mult", m.weapon_mods.recoil_mult)?,
    )?;
    w.write_f32(
        "ads_speed_mult",
        validate_non_negative("ads_speed_mult", m.weapon_mods.ads_speed_mult)?,
    )?;
    w.write_f32(
        "reload_speed_mult",
        validate_non_negative("reload_speed_mult", m.weapon_mods.reload_speed_mult)?,
    )?;
    w.write_f32(
        "med_procedure_speed_mult",
        validate_non_negative(
            "med_procedure_speed_mult",
            m.weapon_mods.med_procedure_speed_mult,
        )?,
    )?;
    w.write_u8(validate_tag_max(
        "impaired_arm_flags",
        m.weapon_mods.impaired_arm_flags,
        3,
    )?);
    encode_detailed_zones(w, &m.zones)
}

fn decode_medical_detailed_state(
    r: &mut Reader<'_>,
) -> Result<MedicalDetailedStateMsg, ProtocolError> {
    let entity_id = r.read_u32()?;
    let life_state = LifeStateKind::try_from(r.read_u8()?)?;
    let bleedout_s = validate_non_negative("bleedout_s", r.read_f32("bleedout_s")?)?;
    let death_elapsed_s = validate_non_negative("death_elapsed_s", r.read_f32("death_elapsed_s")?)?;
    let posture = validate_tag_max("posture", r.read_u8()?, 2)?;
    let knockdown_impulse = r.read_vec3_f32("knockdown_impulse")?;
    let energy = validate_non_negative("energy", r.read_f32("energy")?)?;
    let hydration = validate_non_negative("hydration", r.read_f32("hydration")?)?;
    let pain_01 = validate_unit_progress("pain_01", r.read_f32("pain_01")?)?;
    let effective_pain_01 =
        validate_unit_progress("effective_pain_01", r.read_f32("effective_pain_01")?)?;
    let painkiller_s = validate_non_negative("painkiller_s", r.read_f32("painkiller_s")?)?;
    let painkiller_strength =
        validate_unit_progress("painkiller_strength", r.read_f32("painkiller_strength")?)?;
    let toxicity_01 = validate_non_negative("toxicity_01", r.read_f32("toxicity_01")?)?;
    let nausea_01 = validate_unit_progress("nausea_01", r.read_f32("nausea_01")?)?;
    let adrenaline_s = validate_non_negative("adrenaline_s", r.read_f32("adrenaline_s")?)?;
    let vomit_event_seq = r.read_u16()?;
    let cough_event_seq = r.read_u16()?;
    let limp_mode = validate_tag_max("limp_mode", r.read_u8()?, 3)?;
    let movement_speed_mult =
        validate_non_negative("movement_speed_mult", r.read_f32("movement_speed_mult")?)?;
    let weapon_mods = WeaponModsWire {
        aim_sway_mult: validate_non_negative("aim_sway_mult", r.read_f32("aim_sway_mult")?)?,
        recoil_mult: validate_non_negative("recoil_mult", r.read_f32("recoil_mult")?)?,
        ads_speed_mult: validate_non_negative("ads_speed_mult", r.read_f32("ads_speed_mult")?)?,
        reload_speed_mult: validate_non_negative(
            "reload_speed_mult",
            r.read_f32("reload_speed_mult")?,
        )?,
        med_procedure_speed_mult: validate_non_negative(
            "med_procedure_speed_mult",
            r.read_f32("med_procedure_speed_mult")?,
        )?,
        impaired_arm_flags: validate_tag_max("impaired_arm_flags", r.read_u8()?, 3)?,
    };
    let zones = decode_detailed_zones(r)?;
    Ok(MedicalDetailedStateMsg {
        entity_id,
        life_state,
        bleedout_s,
        death_elapsed_s,
        posture,
        knockdown_impulse,
        energy,
        hydration,
        pain_01,
        effective_pain_01,
        painkiller_s,
        painkiller_strength,
        toxicity_01,
        nausea_01,
        adrenaline_s,
        vomit_event_seq,
        cough_event_seq,
        limp_mode,
        movement_speed_mult,
        weapon_mods,
        zones,
    })
}

fn encode_medical_inspect_snapshot(
    w: &mut Writer,
    m: &MedicalInspectSnapshotMsg,
) -> Result<(), ProtocolError> {
    w.write_u8(validate_tag_max("target_kind", m.target_kind, 2)?);
    w.write_u32(m.target_id);
    w.write_u8(m.life_state as u8);
    w.write_f32(
        "bleedout_s",
        validate_non_negative("bleedout_s", m.bleedout_s)?,
    )?;
    w.write_f32("pain_01", validate_unit_progress("pain_01", m.pain_01)?)?;
    w.write_f32(
        "toxicity_01",
        validate_non_negative("toxicity_01", m.toxicity_01)?,
    )?;
    encode_detailed_zones(w, &m.zones)
}

fn decode_medical_inspect_snapshot(
    r: &mut Reader<'_>,
) -> Result<MedicalInspectSnapshotMsg, ProtocolError> {
    Ok(MedicalInspectSnapshotMsg {
        target_kind: validate_tag_max("target_kind", r.read_u8()?, 2)?,
        target_id: r.read_u32()?,
        life_state: LifeStateKind::try_from(r.read_u8()?)?,
        bleedout_s: validate_non_negative("bleedout_s", r.read_f32("bleedout_s")?)?,
        pain_01: validate_unit_progress("pain_01", r.read_f32("pain_01")?)?,
        toxicity_01: validate_non_negative("toxicity_01", r.read_f32("toxicity_01")?)?,
        zones: decode_detailed_zones(r)?,
    })
}

struct Writer {
    buf: Vec<u8>,
    max_frame: usize,
}

impl Writer {
    fn new(max_frame: usize) -> Self {
        Self::with_capacity(64, max_frame)
    }

    fn with_capacity(cap: usize, max_frame: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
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
        self.write_str_max(field, s, MAX_STR_LEN)
    }

    fn write_str_max(
        &mut self,
        field: &'static str,
        s: &str,
        max: usize,
    ) -> Result<(), ProtocolError> {
        let len = s.len();
        if len > max {
            return Err(ProtocolError::LimitExceeded { field, len, max });
        }
        let len_u16 =
            u16::try_from(len).map_err(|_| ProtocolError::LimitExceeded { field, len, max })?;
        self.write_u16(len_u16);
        self.buf.extend_from_slice(s.as_bytes());
        Ok(())
    }

    fn write_bytes(
        &mut self,
        field: &'static str,
        bytes: &[u8],
        max: usize,
    ) -> Result<(), ProtocolError> {
        let len = bytes.len();
        if len > max {
            return Err(ProtocolError::LimitExceeded { field, len, max });
        }
        let len_u16 =
            u16::try_from(len).map_err(|_| ProtocolError::LimitExceeded { field, len, max })?;
        self.write_u16(len_u16);
        self.buf.extend_from_slice(bytes);
        Ok(())
    }

    fn write_bytes_u8(
        &mut self,
        field: &'static str,
        bytes: &[u8],
        max: usize,
    ) -> Result<(), ProtocolError> {
        let len = bytes.len();
        if len > max {
            return Err(ProtocolError::LimitExceeded { field, len, max });
        }
        let len_u8 =
            u8::try_from(len).map_err(|_| ProtocolError::LimitExceeded { field, len, max })?;
        self.write_u8(len_u8);
        self.buf.extend_from_slice(bytes);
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

    fn write_slice_u8<T>(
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
        let len_u8 =
            u8::try_from(len).map_err(|_| ProtocolError::LimitExceeded { field, len, max })?;
        self.write_u8(len_u8);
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
        self.read_str_max(field, MAX_STR_LEN)
    }

    fn read_str_max(&mut self, field: &'static str, max: usize) -> Result<String, ProtocolError> {
        let len = usize::from(self.read_u16()?);
        if len > max {
            return Err(ProtocolError::LimitExceeded { field, len, max });
        }
        let raw = self.read_slice(len)?;
        let s = std::str::from_utf8(raw).map_err(|_| ProtocolError::InvalidUtf8 { field })?;
        Ok(s.to_owned())
    }

    fn read_bytes(&mut self, field: &'static str, max: usize) -> Result<Vec<u8>, ProtocolError> {
        let len = usize::from(self.read_u16()?);
        if len > max {
            return Err(ProtocolError::LimitExceeded { field, len, max });
        }
        Ok(self.read_slice(len)?.to_vec())
    }

    fn read_bytes_u8(&mut self, field: &'static str, max: usize) -> Result<Vec<u8>, ProtocolError> {
        let len = usize::from(self.read_u8()?);
        if len > max {
            return Err(ProtocolError::LimitExceeded { field, len, max });
        }
        Ok(self.read_slice(len)?.to_vec())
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

    fn read_vec_u8<T>(
        &mut self,
        field: &'static str,
        max: usize,
        mut f: impl FnMut(&mut Self) -> Result<T, ProtocolError>,
    ) -> Result<Vec<T>, ProtocolError> {
        let len = usize::from(self.read_u8()?);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strategic_view_center_roundtrip_and_validation() {
        let active_msg = ClientMessage::StrategicViewCenter(StrategicViewCenterMsg {
            active: true,
            chunk_x: -12,
            chunk_z: 345,
            radius: 8,
        });
        let bytes = encode_client(&active_msg).expect("encode active StrategicViewCenter");
        let mut expected = vec![0x00, 0x02, CLIENT_MSG_STRATEGIC_VIEW_CENTER, 0x01];
        expected.extend_from_slice(&(-12_i32).to_be_bytes());
        expected.extend_from_slice(&345_i32.to_be_bytes());
        expected.push(8);
        assert_eq!(bytes, expected);
        assert_eq!(decode_client(&bytes), Ok(active_msg));

        let inactive_msg = ClientMessage::StrategicViewCenter(StrategicViewCenterMsg {
            active: false,
            chunk_x: 0,
            chunk_z: 0,
            radius: 0,
        });
        let inactive_bytes =
            encode_client(&inactive_msg).expect("encode inactive StrategicViewCenter");
        assert_eq!(decode_client(&inactive_bytes), Ok(inactive_msg));

        let mut bad_bool = bytes.clone();
        bad_bool[3] = 2;
        assert_eq!(
            decode_client(&bad_bool),
            Err(ProtocolError::InvalidTag {
                field: "active",
                value: 2,
            })
        );

        for len in 0..bytes.len() {
            assert!(decode_client(&bytes[..len]).is_err());
        }
    }

    #[test]
    fn impact_cue_preserves_identity_and_rejects_bad_zone() {
        let msg = ServerMessage::PlayerImpactCue {
            entity_id: 42,
            corpse_id: 19,
            event_seq: 258,
            zone: BodyZone::LeftArm,
            side: 2,
        };
        let mut bytes = encode_server(&msg).unwrap();
        assert_eq!(bytes, [0, 2, 0x41, 0, 0, 0, 42, 0, 0, 0, 19, 1, 2, 3, 2]);
        assert_eq!(decode_server(&bytes), Ok(msg));
        bytes[13] = 9;
        assert!(decode_server(&bytes).is_err());
    }

    #[test]
    fn fall_cue_keeps_zone_and_surface_coordinates_on_wire() {
        let msg = ServerMessage::PlayerFallCue(PlayerFallCueMsg {
            entity_id: 42,
            zone: BodyZone::Thorax,
            side: 1,
            u: 128,
            v: 77,
            upright: true,
        });
        let bytes = encode_server(&msg).unwrap();
        assert_eq!(bytes, [0, 2, 0x40, 0, 0, 0, 42, 1, 1, 128, 77, 1]);
        assert_eq!(decode_server(&bytes), Ok(msg));
        for n in 0..bytes.len() {
            assert!(decode_server(&bytes[..n]).is_err());
        }
    }

    #[test]
    fn bench_snapshot_roundtrip_and_bounds() {
        let snap = ServerMessage::BenchSnapshot(BenchSnapshotMsg {
            drone_id: "rq20_puma".into(),
            battery_installed: true,
            item_id: String::new(),
        });
        let mut bytes = encode_server(&snap).unwrap();
        assert_eq!(decode_server(&bytes), Ok(snap));
        bytes.pop();
        assert!(decode_server(&bytes).is_err());
        assert!(
            encode_server(&ServerMessage::BenchSnapshot(BenchSnapshotMsg {
                drone_id: "a".repeat(300),
                ..Default::default()
            }))
            .is_err()
        );
    }

    #[test]
    fn uav_state_batch_server_tick_and_grounded_idle_roundtrip() {
        assert_eq!(FPV_INPUT_FLAG_MOTORS_ARMED, 0x04);
        assert_eq!(
            UavFlightPhase::try_from(11),
            Ok(UavFlightPhase::GroundedIdle)
        );
        assert_eq!(UavFlightPhase::GroundedIdle.as_u8(), 11);
        assert!(UavFlightPhase::try_from(12).is_err());

        let batch = ServerMessage::UavStateBatch(UavStateBatchMsg {
            server_tick: 4242,
            entries: vec![UavStateEntry {
                uav_id: 7,
                pos: [12.0, 64.08, -18.5],
                vel: [0.0, 0.0, 0.0],
                yaw_rad: 0.75,
                pitch_rad: 0.0,
                roll_rad: 0.0,
                elevon_left_rad: 0.0,
                elevon_right_rad: 0.0,
                gimbal_yaw_rad: 0.75,
                gimbal_pitch_rad: -0.4,
                prop_rpm: 0.0,
                flight_phase: UavFlightPhase::GroundedIdle,
                flags: UAV_FLAG_FIBER_OPTIC,
                remaining_fuel_s: 105.0,
                active_waypoint_idx: 0,
            }],
        });
        let bytes = encode_server(&batch).expect("encode UavStateBatch with server_tick");
        assert_eq!(&bytes[3..7], &4242_u32.to_be_bytes());
        assert_eq!(decode_server(&bytes).expect("decode UavStateBatch"), batch);

        let rth_cmd = ClientMessage::UavCommand(UavCommandMsg {
            uav_id: 7,
            action: 3,
            new_target_pos: None,
        });
        let cmd_bytes = encode_client(&rth_cmd).expect("encode UavCommand RTH");
        assert_eq!(decode_client(&cmd_bytes), Ok(rth_cmd));

        let place_cmd = ClientMessage::UavEquipmentAction(UavEquipmentActionMsg {
            action: 6,
            target_uav_id: 0,
            eye_pos: [1.0, 65.62, -2.0],
            look_dir: [0.0, -0.5, -0.866],
            drone_id: "fpv_quad_10".into(),
            battery_installed: true,
            payload_id: "pg7vl_warhead".into(),
            fiber_spool: false,
        });
        let place_bytes = encode_client(&place_cmd).expect("encode PlaceQuadGround");
        assert_eq!(decode_client(&place_bytes), Ok(place_cmd));
    }

    #[test]
    fn player_body_anim_movement_and_flinch_roundtrip_and_validation() {
        let mov = ClientMessage::PlayerMovementEvent(PlayerMovementEventMsg {
            movement_flags: MOVEMENT_FLAG_SPRINTING | MOVEMENT_FLAG_TAC_SPRINTING,
            event_kind: MOVEMENT_EVENT_ROLL,
            roll_dir_x_q: -90,
            roll_dir_z_q: 90,
        });
        let mov_bytes = encode_client(&mov).expect("encode 0x36 PlayerMovementEvent");
        assert_eq!(mov_bytes[2], 0x36);
        assert_eq!(decode_client(&mov_bytes), Ok(mov));

        let bad_mov = ClientMessage::PlayerMovementEvent(PlayerMovementEventMsg {
            movement_flags: 0,
            event_kind: MAX_MOVEMENT_EVENT_KIND + 1,
            roll_dir_x_q: 0,
            roll_dir_z_q: 0,
        });
        assert!(encode_client(&bad_mov).is_err());

        for kind in [
            MOVEMENT_EVENT_MANTLE_1B,
            MOVEMENT_EVENT_VAULT_1B,
            MOVEMENT_EVENT_CLIMB_2B,
        ] {
            let pk = ClientMessage::PlayerMovementEvent(PlayerMovementEventMsg {
                movement_flags: MOVEMENT_FLAG_SPRINTING,
                event_kind: kind,
                roll_dir_x_q: 0,
                roll_dir_z_q: -127,
            });
            let pk_bytes = encode_client(&pk).expect("encode parkour movement event");
            assert_eq!(decode_client(&pk_bytes), Ok(pk));
        }

        let sync = ServerMessage::PlayerBodyAnimSync(PlayerBodyAnimSyncMsg {
            entity_id: 42,
            locomotion_flags: BODY_FLAG_PRONE | BODY_FLAG_CRAWLING | BODY_FLAG_MOVING,
            action_kind: BODY_ACTION_MELEE_BASH,
            action_progress_q: 128,
            roll_dir_x_q: 0,
            roll_dir_z_q: -127,
            roll_progress_q: 64,
            fire_seq: 17,
        });
        let sync_bytes = encode_server(&sync).expect("encode 0x39 PlayerBodyAnimSync");
        assert_eq!(sync_bytes[2], 0x39);
        assert_eq!(decode_server(&sync_bytes), Ok(sync));

        let bad_sync = ServerMessage::PlayerBodyAnimSync(PlayerBodyAnimSyncMsg {
            entity_id: 42,
            locomotion_flags: 0,
            action_kind: MAX_BODY_ACTION_KIND + 1,
            action_progress_q: 0,
            roll_dir_x_q: 0,
            roll_dir_z_q: 0,
            roll_progress_q: 0,
            fire_seq: 0,
        });
        assert!(encode_server(&bad_sync).is_err());

        let flinch = ServerMessage::PlayerCombatFlinch(PlayerCombatFlinchMsg {
            attacker_id: 7,
            dir: [0.0, 0.2, -0.98],
            strength_01: 0.85,
            cancel_ads: true,
        });
        let flinch_bytes = encode_server(&flinch).expect("encode 0x3B PlayerCombatFlinch");
        assert_eq!(flinch_bytes[2], 0x3B);
        assert_eq!(decode_server(&flinch_bytes), Ok(flinch));

        let nan_flinch = ServerMessage::PlayerCombatFlinch(PlayerCombatFlinchMsg {
            attacker_id: 7,
            dir: [f32::NAN, 0.0, 1.0],
            strength_01: 0.5,
            cancel_ads: false,
        });
        assert!(encode_server(&nan_flinch).is_err());
    }
}

package com.sector0.client.protocol;

import com.sector0.client.protocol.Sector0Messages.BlockDecalBatch;
import com.sector0.client.protocol.Sector0Messages.BlockDecalEntry;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.CorpseRagdoll;
import com.sector0.client.protocol.Sector0Messages.CrewVoiceKind;
import com.sector0.client.protocol.Sector0Messages.DecalKind;
import com.sector0.client.protocol.Sector0Messages.DismembermentKind;
import com.sector0.client.protocol.Sector0Messages.FireExtinguisher;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.LrfPing;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.protocol.Sector0Messages.ModuleDamageDelta;
import com.sector0.client.protocol.Sector0Messages.ModuleStatusEntry;
import com.sector0.client.protocol.Sector0Messages.NpcPosture;
import com.sector0.client.protocol.Sector0Messages.OpticMode;
import com.sector0.client.protocol.Sector0Messages.ProjectileImpact;
import com.sector0.client.protocol.Sector0Messages.ProjectileSpawn;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcBatch;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcDespawn;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcEntry;
import com.sector0.client.protocol.Sector0Messages.SeatAction;
import com.sector0.client.protocol.Sector0Messages.SeatActionKind;
import com.sector0.client.protocol.Sector0Messages.SeatOccupancy;
import com.sector0.client.protocol.Sector0Messages.SeatOccupantEntry;
import com.sector0.client.protocol.Sector0Messages.ServerMessage;
import com.sector0.client.protocol.Sector0Messages.SmokeCloud;
import com.sector0.client.protocol.Sector0Messages.SmokeDeploy;
import com.sector0.client.protocol.Sector0Messages.SpallRay;
import com.sector0.client.protocol.Sector0Messages.TurretDetach;
import com.sector0.client.protocol.Sector0Messages.VehicleCue;
import com.sector0.client.protocol.Sector0Messages.VehicleCueKind;
import com.sector0.client.protocol.Sector0Messages.VehicleDespawn;
import com.sector0.client.protocol.Sector0Messages.VehicleHitDecal;
import com.sector0.client.protocol.Sector0Messages.VehicleInput;
import com.sector0.client.protocol.Sector0Messages.VehicleSpawn;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.protocol.Sector0Messages.XRayHit;
import com.sector0.client.protocol.Sector0Messages.ZoneHealthEntry;
import java.io.ByteArrayOutputStream;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.CharacterCodingException;
import java.nio.charset.CharsetDecoder;
import java.nio.charset.CodingErrorAction;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.Optional;

/**
 * Big-endian binary codec for {@code sector0:v1}, matching {@code crates/sector0_protocol/src/codec.rs}.
 */
public final class Sector0Codec {
	public static final int MAX_SEAT_OCCUPANTS = 16;
	public static final int MAX_RAGDOLL_NPCS = Sector0Limits.MAX_RAGDOLL_NPCS;
	private static final int MEDICAL_ZONES_COUNT = 7;

	private Sector0Codec() {
	}

	public static byte[] encodeClient(ClientMessage msg) throws Sector0ProtocolException {
		if (msg == null) {
			throw new Sector0ProtocolException("client message must not be null");
		}
		Writer w = new Writer(Sector0Limits.MAX_SERVERBOUND_FRAME);
		w.writeU16(Sector0Limits.PROTOCOL_VERSION);
		switch (msg) {
			case VehicleInput m -> {
				w.writeU8(0x01);
				w.writeU32(m.vehicleId());
				w.writeU32(m.seq());
				w.writeF32("throttle", m.throttle());
				w.writeF32("steer", m.steer());
				w.writeBool(m.brake());
				w.writeVec3f("aim_world", m.aimWorld());
				w.writeBool(m.firePrimary());
				w.writeBool(m.fireSecondary());
				w.writeU8Checked("selected_ammo_slot", m.selectedAmmoSlot());
				w.writeBool(m.headlightsOn());
				w.writeBool(m.stabilizerOn());
				w.writeU8(m.opticMode().wireTag());
				w.writeU8Checked("optic_zoom_index", m.opticZoomIndex());
				w.writeBool(m.repairRequested());
				w.writeBool(m.essOn());
				w.writeBool(m.irSpotlightOn());
				w.writeBool(m.hunterKillerActive());
				w.writeBool(m.commanderSlewRequested());
				w.writeVec3f("commander_aim_world", m.commanderAimWorld());
			}
			case SeatAction m -> {
				w.writeU8(0x02);
				w.writeU8(m.kind().wireTag());
				w.writeU32(m.vehicleId());
				w.writeStr("seat_id", m.seatId());
			}
			case LrfPing m -> {
				w.writeU8(0x03);
				w.writeU32(m.vehicleId());
				w.writeVec3f("aim_world", m.aimWorld());
			}
			case SmokeDeploy ignored -> w.writeU8(0x04);
			case FireExtinguisher ignored -> w.writeU8(0x05);
		}
		return w.finish();
	}

	public static ClientMessage decodeClient(byte[] bytes) throws Sector0ProtocolException {
		Reader r = new Reader(bytes, Sector0Limits.MAX_SERVERBOUND_FRAME);
		readAndVerifyVersion(r);
		int disc = r.readU8();
		ClientMessage msg = switch (disc) {
			case 0x01 -> new VehicleInput(
				r.readU32(),
				r.readU32(),
				r.readF32("throttle"),
				r.readF32("steer"),
				r.readBool("brake"),
				r.readVec3f("aim_world"),
				r.readBool("fire_primary"),
				r.readBool("fire_secondary"),
				r.readU8(),
				r.readBool("headlights_on"),
				r.readBool("stabilizer_on"),
				OpticMode.fromWire(r.readU8()),
				r.readU8(),
				r.readBool("repair_requested"),
				r.readBool("ess_on"),
				r.readBool("ir_spotlight_on"),
				r.readBool("hunter_killer_active"),
				r.readBool("commander_slew_requested"),
				r.readVec3f("commander_aim_world")
			);
			case 0x02 -> new SeatAction(
				SeatActionKind.fromWire(r.readU8()),
				r.readU32(),
				r.readStr("seat_id")
			);
			case 0x03 -> new LrfPing(
				r.readU32(),
				r.readVec3f("aim_world")
			);
			case 0x04 -> new SmokeDeploy();
			case 0x05 -> new FireExtinguisher();
			default -> throw new Sector0ProtocolException("unknown message discriminant: " + disc);
		};
		r.finish();
		return msg;
	}

	public static byte[] encodeServer(ServerMessage msg) throws Sector0ProtocolException {
		if (msg == null) {
			throw new Sector0ProtocolException("server message must not be null");
		}
		Writer w = new Writer(Sector0Limits.MAX_CLIENTBOUND_FRAME);
		w.writeU16(Sector0Limits.PROTOCOL_VERSION);
		switch (msg) {
			case VehicleSpawn m -> {
				w.writeU8(0x01);
				w.writeU32(m.vehicleId());
				w.writeStr("spec_id", m.specId());
				w.writeVec3d("pos", m.pos());
				w.writeF32("yaw_rad", m.yawRad());
				w.writeF32("pitch_rad", m.pitchRad());
				w.writeF32("roll_rad", m.rollRad());
				w.writeF32("turret_yaw_rad", m.turretYawRad());
				w.writeF32("turret_pitch_rad", m.turretPitchRad());
				w.writeF32("rcws_yaw_rad", m.rcwsYawRad());
				w.writeF32("rcws_pitch_rad", m.rcwsPitchRad());
			}
			case VehicleDespawn m -> {
				w.writeU8(0x02);
				w.writeU32(m.vehicleId());
			}
			case VehicleState m -> {
				w.writeU8(0x03);
				encodeVehicleState(w, m);
			}
			case ProjectileSpawn m -> {
				w.writeU8(0x04);
				w.writeU32(m.projectileId());
				w.writeU32(m.ownerVehicleId());
				w.writeStr("shell_id", m.shellId());
				w.writeVec3d("origin", m.origin());
				w.writeVec3f("velocity", m.velocity());
				w.writeF32("caliber_mm", m.caliberMm());
			}
			case ProjectileImpact m -> {
				w.writeU8(0x05);
				w.writeU32(m.projectileId());
				w.writeVec3d("pos", m.pos());
				w.writeVec3f("normal", m.normal());
				w.writeU8(m.kind().wireTag());
				w.writeOpt(m.hitVehicleId(), (writer, id) -> writer.writeU32(id));
			}
			case XRayHit m -> {
				w.writeU8(0x06);
				encodeXRayHit(w, m);
			}
			case TurretDetach m -> {
				w.writeU8(0x07);
				w.writeU32(m.vehicleId());
				w.writeVec3d("pos", m.pos());
				w.writeVec3f("linear_vel", m.linearVel());
				w.writeVec3f("angular_vel", m.angularVel());
				w.writeF32("yaw_rad", m.yawRad());
				w.writeF32("pitch_rad", m.pitchRad());
				w.writeF32("roll_rad", m.rollRad());
			}
			case SmokeCloud m -> {
				w.writeU8(0x08);
				w.writeU32(m.cloudId());
				w.writeU32(m.vehicleId());
				w.writeVec3d("center", m.center());
				w.writeVec3f("velocity", m.velocity());
				w.writeF32("radius_m", m.radiusM());
				w.writeF32("duration_s", m.durationS());
				w.writeBool(m.blocksThermal());
			}
			case BlockDecalBatch m -> {
				w.writeU8(0x09);
				w.writeList("decals", m.decals(), Sector0Limits.MAX_DECAL_BATCH, (writer, d) -> {
					writer.writeVec3i(d.pos());
					writer.writeU8Checked("face", d.face());
					writer.writeU8(d.kind().wireTag());
				});
			}
			case MedicalState m -> {
				w.writeU8(0x0A);
				encodeMedicalState(w, m);
			}
			case CorpseRagdoll m -> {
				w.writeU8(0x0B);
				w.writeU32(m.entityId());
				w.writeVec3d("pos", m.pos());
				w.writeVec3f("impulse", m.impulse());
				w.writeU8(m.dismemberment().wireTag());
				w.writeOpt(m.destroyedZone(), (writer, z) -> writer.writeU8(z.wireTag()));
				w.writeBool(m.spawnBloodPool());
			}
			case SeatOccupancy m -> {
				w.writeU8(0x0C);
				w.writeU32(m.vehicleId());
				w.writeList("occupants", m.occupants(), MAX_SEAT_OCCUPANTS, (writer, entry) -> {
					writer.writeStr("seat_id", entry.seatId());
					writer.writeU32(entry.playerEntityId());
				});
			}
			case RagdollNpcBatch m -> {
				w.writeU8(0x0D);
				encodeRagdollNpcBatch(w, m);
			}
			case RagdollNpcDespawn m -> {
				w.writeU8(0x0E);
				w.writeU32(m.npcId());
			}
			case VehicleHitDecal m -> {
				w.writeU8(0x0F);
				w.writeU32(m.vehicleId());
				w.writeStr("parent_bone", m.parentBone());
				w.writeVec3f("local_pos", m.localPos());
				w.writeVec3f("local_normal", m.localNormal());
				w.writeF32("caliber_mm", m.caliberMm());
				w.writeU8(m.kind().wireTag());
			}
			case VehicleCue m -> {
				w.writeU8(0x10);
				w.writeU32(m.vehicleId());
				w.writeU8(m.kind().wireTag());
				if (m.kind() == VehicleCueKind.CREW_VOICE) {
					w.writeU8(m.crewVoice().orElseThrow(
						() -> new Sector0ProtocolException("missing crew_voice_kind")
					).wireTag());
				}
				w.writeVec3d("pos", m.pos());
				w.writeF32("intensity", m.intensity());
			}
		}
		return w.finish();
	}

	public static ServerMessage decodeServer(byte[] bytes) throws Sector0ProtocolException {
		Reader r = new Reader(bytes, Sector0Limits.MAX_CLIENTBOUND_FRAME);
		readAndVerifyVersion(r);
		int disc = r.readU8();
		ServerMessage msg = switch (disc) {
			case 0x01 -> new VehicleSpawn(
				r.readU32(),
				r.readStr("spec_id"),
				r.readVec3d("pos"),
				r.readF32("yaw_rad"),
				r.readF32("pitch_rad"),
				r.readF32("roll_rad"),
				r.readF32("turret_yaw_rad"),
				r.readF32("turret_pitch_rad"),
				r.readF32("rcws_yaw_rad"),
				r.readF32("rcws_pitch_rad")
			);
			case 0x02 -> new VehicleDespawn(r.readU32());
			case 0x03 -> decodeVehicleState(r);
			case 0x04 -> new ProjectileSpawn(
				r.readU32(),
				r.readU32(),
				r.readStr("shell_id"),
				r.readVec3d("origin"),
				r.readVec3f("velocity"),
				r.readF32("caliber_mm")
			);
			case 0x05 -> new ProjectileImpact(
				r.readU32(),
				r.readVec3d("pos"),
				r.readVec3f("normal"),
				ImpactKind.fromWire(r.readU8()),
				r.readOpt("hit_vehicle_id", Reader::readU32)
			);
			case 0x06 -> decodeXRayHit(r);
			case 0x07 -> new TurretDetach(
				r.readU32(),
				r.readVec3d("pos"),
				r.readVec3f("linear_vel"),
				r.readVec3f("angular_vel"),
				r.readF32("yaw_rad"),
				r.readF32("pitch_rad"),
				r.readF32("roll_rad")
			);
			case 0x08 -> new SmokeCloud(
				r.readU32(),
				r.readU32(),
				r.readVec3d("center"),
				r.readVec3f("velocity"),
				r.readF32("radius_m"),
				r.readF32("duration_s"),
				r.readBool("blocks_thermal")
			);
			case 0x09 -> new BlockDecalBatch(r.readList(
				"decals",
				Sector0Limits.MAX_DECAL_BATCH,
				reader -> new BlockDecalEntry(
					reader.readVec3i(),
					reader.readU8(),
					DecalKind.fromWire(reader.readU8())
				)
			));
			case 0x0A -> decodeMedicalState(r);
			case 0x0B -> new CorpseRagdoll(
				r.readU32(),
				r.readVec3d("pos"),
				r.readVec3f("impulse"),
				DismembermentKind.fromWire(r.readU8()),
				r.readOpt("destroyed_zone", reader -> BodyZone.fromWire(reader.readU8())),
				r.readBool("spawn_blood_pool")
			);
			case 0x0C -> new SeatOccupancy(
				r.readU32(),
				r.readList("occupants", MAX_SEAT_OCCUPANTS, reader -> new SeatOccupantEntry(
					reader.readStr("seat_id"),
					reader.readU32()
				))
			);
			case 0x0D -> decodeRagdollNpcBatch(r);
			case 0x0E -> new RagdollNpcDespawn(r.readU32());
			case 0x0F -> new VehicleHitDecal(
				r.readU32(),
				r.readStr("parent_bone"),
				r.readVec3f("local_pos"),
				r.readVec3f("local_normal"),
				r.readF32("caliber_mm"),
				ImpactKind.fromWire(r.readU8())
			);
			case 0x10 -> decodeVehicleCue(r);
			default -> throw new Sector0ProtocolException("unknown message discriminant: " + disc);
		};
		r.finish();
		return msg;
	}

	private static void readAndVerifyVersion(Reader r) throws Sector0ProtocolException {
		int version = r.readU16();
		if (version != Sector0Limits.PROTOCOL_VERSION) {
			throw new Sector0ProtocolException(
				"unsupported protocol version: expected " + Sector0Limits.PROTOCOL_VERSION + ", got " + version
			);
		}
	}

	private static void encodeVehicleState(Writer w, VehicleState m) throws Sector0ProtocolException {
		w.writeU32(m.vehicleId());
		w.writeU32(m.tick());
		w.writeVec3d("pos", m.pos());
		w.writeVec3f("vel", m.vel());
		w.writeF32("yaw_rad", m.yawRad());
		w.writeF32("pitch_rad", m.pitchRad());
		w.writeF32("roll_rad", m.rollRad());
		w.writeF32("turret_yaw_rad", m.turretYawRad());
		w.writeF32("turret_pitch_rad", m.turretPitchRad());
		w.writeF32("rcws_yaw_rad", m.rcwsYawRad());
		w.writeF32("rcws_pitch_rad", m.rcwsPitchRad());
		w.writeI8(m.gear());
		w.writeF32("engine_rpm", m.engineRpm());
		w.writeFloatArray("left_wheel_offsets", "left_wheel_offset", m.leftWheelOffsets(), Sector0Limits.MAX_WHEELS_PER_SIDE);
		w.writeFloatArray("right_wheel_offsets", "right_wheel_offset", m.rightWheelOffsets(), Sector0Limits.MAX_WHEELS_PER_SIDE);
		w.writeF32("left_track_distance", m.leftTrackDistance());
		w.writeF32("right_track_distance", m.rightTrackDistance());
		w.writeF32("left_slip", m.leftSlip());
		w.writeF32("right_slip", m.rightSlip());
		w.writeFloatArray("barrel_heat", "barrel_heat", m.barrelHeat(), Sector0Limits.MAX_BARREL_HEATS);
		w.writeOpt(m.lrfDistanceM(), (writer, v) -> writer.writeF32("lrf_distance_m", v));
		w.writeF32("reload_progress", m.reloadProgress());
		w.writeOpt(m.crewSwapTimerS(), (writer, v) -> writer.writeF32("crew_swap_timer_s", v));
		w.writeU16Checked("flags", m.flags());
		w.writeU8Checked("selected_ammo_slot", m.selectedAmmoSlot());
		w.writeU16Checked("bustle_ammo_count", m.bustleAmmoCount());
		w.writeU16Checked("hull_ammo_count", m.hullAmmoCount());
		w.writeU8Checked("smoke_charges", m.smokeCharges());
		w.writeU8Checked("fpe_charges", m.fpeCharges());
		w.writeU8Checked("crew_alive_mask", m.crewAliveMask());
		w.writeList("module_health", m.moduleHealth(), Sector0Limits.MAX_MODULE_STATES, (writer, entry) -> {
			writer.writeStr("module_id", entry.id());
			writer.writeF32("hp_ratio", entry.hpRatio());
			writer.writeBool(entry.destroyed());
		});
		w.writeU8Checked("loaded_ammo_slot", m.loadedAmmoSlot());
		w.writeU16Array("per_slot_ammo", m.perSlotAmmo(), Sector0Limits.MAX_AMMO_SLOTS);
		w.writeU16Array("mg_mag_ammo", m.mgMagAmmo(), Sector0Limits.MAX_WEAPONS);
		w.writeU16Array("mg_reserve_ammo", m.mgReserveAmmo(), Sector0Limits.MAX_WEAPONS);
		w.writeFloatArray("mg_reload_progress", "mg_reload_progress", m.mgReloadProgress(), Sector0Limits.MAX_WEAPONS);
		w.writeU32(m.eraDepletedMask());
		w.writeF32("repair_progress", m.repairProgress());
		w.writeOpt(m.lrfZeroM(), (writer, v) -> writer.writeF32("lrf_zero_m", v));
		w.writeU64(m.destroyedDecoMask());
	}

	private static VehicleState decodeVehicleState(Reader r) throws Sector0ProtocolException {
		return new VehicleState(
			r.readU32(),
			r.readU32(),
			r.readVec3d("pos"),
			r.readVec3f("vel"),
			r.readF32("yaw_rad"),
			r.readF32("pitch_rad"),
			r.readF32("roll_rad"),
			r.readF32("turret_yaw_rad"),
			r.readF32("turret_pitch_rad"),
			r.readF32("rcws_yaw_rad"),
			r.readF32("rcws_pitch_rad"),
			r.readI8(),
			r.readF32("engine_rpm"),
			r.readFloatArray("left_wheel_offsets", "left_wheel_offset", Sector0Limits.MAX_WHEELS_PER_SIDE),
			r.readFloatArray("right_wheel_offsets", "right_wheel_offset", Sector0Limits.MAX_WHEELS_PER_SIDE),
			r.readF32("left_track_distance"),
			r.readF32("right_track_distance"),
			r.readF32("left_slip"),
			r.readF32("right_slip"),
			r.readFloatArray("barrel_heat", "barrel_heat", Sector0Limits.MAX_BARREL_HEATS),
			r.readOpt("lrf_distance_m", reader -> reader.readF32("lrf_distance_m")),
			r.readF32("reload_progress"),
			r.readOpt("crew_swap_timer_s", reader -> reader.readF32("crew_swap_timer_s")),
			r.readU16(),
			r.readU8(),
			r.readU16(),
			r.readU16(),
			r.readU8(),
			r.readU8(),
			r.readU8(),
			r.readList("module_health", Sector0Limits.MAX_MODULE_STATES, reader -> new ModuleStatusEntry(
				reader.readStr("module_id"),
				reader.readF32("hp_ratio"),
				reader.readBool("destroyed")
			)),
			r.readU8(),
			r.readU16Array("per_slot_ammo", Sector0Limits.MAX_AMMO_SLOTS),
			r.readU16Array("mg_mag_ammo", Sector0Limits.MAX_WEAPONS),
			r.readU16Array("mg_reserve_ammo", Sector0Limits.MAX_WEAPONS),
			r.readFloatArray("mg_reload_progress", "mg_reload_progress", Sector0Limits.MAX_WEAPONS),
			r.readU32(),
			r.readF32("repair_progress"),
			r.readOpt("lrf_zero_m", reader -> reader.readF32("lrf_zero_m")),
			r.readU64()
		);
	}

	private static void encodeXRayHit(Writer w, XRayHit m) throws Sector0ProtocolException {
		w.writeU32(m.targetVehicleId());
		w.writeStr("target_spec_id", m.targetSpecId());
		w.writeStr("shell_id", m.shellId());
		w.writeU8(m.impactKind().wireTag());
		w.writeF32("target_turret_yaw_rad", m.targetTurretYawRad());
		w.writeF32("target_turret_pitch_rad", m.targetTurretPitchRad());
		w.writeVec3f("entry_point", m.entryPoint());
		w.writeList("path_points", m.pathPoints(), Sector0Limits.MAX_PATH_POINTS,
			(writer, pt) -> writer.writeVec3f("path_point", pt));
		w.writeList("spall_rays", m.spallRays(), Sector0Limits.MAX_SPALL_RAYS, (writer, ray) -> {
			writer.writeVec3f("spall_origin", ray.origin());
			writer.writeVec3f("spall_end", ray.end());
		});
		w.writeList("module_deltas", m.moduleDeltas(), Sector0Limits.MAX_MODULE_DELTAS, (writer, d) -> {
			writer.writeStr("module_id", d.id());
			writer.writeF32("new_hp", d.newHp());
			writer.writeF32("max_hp", d.maxHp());
			writer.writeBool(d.destroyed());
		});
		w.writeF32("effective_armor_mm", m.effectiveArmorMm());
		w.writeF32("penetration_mm", m.penetrationMm());
		w.writeBool(m.targetKnockedOut());
		w.writeOpt(m.apheBurstPoint(), (writer, pt) -> writer.writeVec3f("aphe_burst_point", pt));
		w.writeBool(m.overpressureKill());
	}

	private static XRayHit decodeXRayHit(Reader r) throws Sector0ProtocolException {
		return new XRayHit(
			r.readU32(),
			r.readStr("target_spec_id"),
			r.readStr("shell_id"),
			ImpactKind.fromWire(r.readU8()),
			r.readF32("target_turret_yaw_rad"),
			r.readF32("target_turret_pitch_rad"),
			r.readVec3f("entry_point"),
			r.readList("path_points", Sector0Limits.MAX_PATH_POINTS, reader -> reader.readVec3f("path_point")),
			r.readList("spall_rays", Sector0Limits.MAX_SPALL_RAYS, reader -> new SpallRay(
				reader.readVec3f("spall_origin"),
				reader.readVec3f("spall_end")
			)),
			r.readList("module_deltas", Sector0Limits.MAX_MODULE_DELTAS, reader -> new ModuleDamageDelta(
				reader.readStr("module_id"),
				reader.readF32("new_hp"),
				reader.readF32("max_hp"),
				reader.readBool("destroyed")
			)),
			r.readF32("effective_armor_mm"),
			r.readF32("penetration_mm"),
			r.readBool("target_knocked_out"),
			r.readOpt("aphe_burst_point", reader -> reader.readVec3f("aphe_burst_point")),
			r.readBool("overpressure_kill")
		);
	}

	private static VehicleCue decodeVehicleCue(Reader r) throws Sector0ProtocolException {
		int vehicleId = r.readU32();
		VehicleCueKind kind = VehicleCueKind.fromWire(r.readU8());
		Optional<CrewVoiceKind> voice = kind == VehicleCueKind.CREW_VOICE
			? Optional.of(CrewVoiceKind.fromWire(r.readU8()))
			: Optional.empty();
		double[] pos = r.readVec3d("pos");
		float intensity = r.readF32("intensity");
		return new VehicleCue(vehicleId, kind, voice, pos, intensity);
	}

	private static void encodeMedicalState(Writer w, MedicalState m) throws Sector0ProtocolException {
		if (m.zones().size() != MEDICAL_ZONES_COUNT) {
			throw new Sector0ProtocolException(
				"medical_state zones must have exactly " + MEDICAL_ZONES_COUNT + " entries, got " + m.zones().size()
			);
		}
		w.writeU32(m.entityId());
		w.writeU8(m.lifeState().wireTag());
		w.writeF32("bleedout_s", m.bleedoutS());
		w.writeF32("movement_speed_mult", m.movementSpeedMult());
		w.writeF32("aim_sway_mult", m.aimSwayMult());
		for (ZoneHealthEntry z : m.zones()) {
			w.writeU8(z.zone().wireTag());
			w.writeF32("zone_hp", z.hp());
			w.writeF32("zone_max_hp", z.maxHp());
			w.writeBool(z.fractured());
			w.writeBool(z.bleeding());
		}
	}

	private static MedicalState decodeMedicalState(Reader r) throws Sector0ProtocolException {
		int entityId = r.readU32();
		LifeStateKind lifeState = LifeStateKind.fromWire(r.readU8());
		float bleedoutS = r.readF32("bleedout_s");
		float movementSpeedMult = r.readF32("movement_speed_mult");
		float aimSwayMult = r.readF32("aim_sway_mult");
		List<ZoneHealthEntry> zones = new ArrayList<>(MEDICAL_ZONES_COUNT);
		for (int i = 0; i < MEDICAL_ZONES_COUNT; i++) {
			zones.add(new ZoneHealthEntry(
				BodyZone.fromWire(r.readU8()),
				r.readF32("zone_hp"),
				r.readF32("zone_max_hp"),
				r.readBool("fractured"),
				r.readBool("bleeding")
			));
		}
		return new MedicalState(entityId, lifeState, bleedoutS, movementSpeedMult, aimSwayMult, zones);
	}

	private static void encodeRagdollNpcBatch(Writer w, RagdollNpcBatch m) throws Sector0ProtocolException {
		List<RagdollNpcEntry> npcs = m.npcs();
		if (npcs.size() > MAX_RAGDOLL_NPCS) {
			throw new Sector0ProtocolException(
				"limit exceeded for npcs: " + npcs.size() + " > " + MAX_RAGDOLL_NPCS
			);
		}
		w.writeU8(npcs.size());
		for (RagdollNpcEntry e : npcs) {
			w.writeU32(e.npcId());
			w.writeVec3d("pos", e.pos());
			w.writeVec3f("vel", e.vel());
			w.writeF32("yaw_rad", e.yawRad());
			w.writeU8(e.posture().wireTag());
			w.writeF32("lean_dir_rad", e.leanDirRad());
			w.writeF32("anim_progress", validateUnitProgress(e.animProgress()));
			w.writeU8Checked("destroyed_zones_mask", e.destroyedZonesMask());
			w.writeVec3f("impulse", e.impulse());
			w.writeU16Checked("event_seq", e.eventSeq());
		}
	}

	private static RagdollNpcBatch decodeRagdollNpcBatch(Reader r) throws Sector0ProtocolException {
		int count = r.readU8();
		if (count > MAX_RAGDOLL_NPCS) {
			throw new Sector0ProtocolException(
				"limit exceeded for npcs: " + count + " > " + MAX_RAGDOLL_NPCS
			);
		}
		List<RagdollNpcEntry> npcs = new ArrayList<>(count);
		for (int i = 0; i < count; i++) {
			npcs.add(new RagdollNpcEntry(
				r.readU32(),
				r.readVec3d("pos"),
				r.readVec3f("vel"),
				r.readF32("yaw_rad"),
				NpcPosture.fromWire(r.readU8()),
				r.readF32("lean_dir_rad"),
				validateUnitProgress(r.readF32("anim_progress")),
				r.readU8(),
				r.readVec3f("impulse"),
				r.readU16()
			));
		}
		return new RagdollNpcBatch(npcs);
	}

	private static float validateUnitProgress(float v) throws Sector0ProtocolException {
		if (!Float.isFinite(v)) {
			throw new Sector0ProtocolException("non-finite float in anim_progress");
		}
		if (v < 0.0f || v > 1.0f) {
			throw new Sector0ProtocolException("out of range anim_progress: " + v);
		}
		return v;
	}

	@FunctionalInterface
	private interface WriterFn<T> {
		void write(Writer w, T value) throws Sector0ProtocolException;
	}

	@FunctionalInterface
	private interface ReaderFn<T> {
		T read(Reader r) throws Sector0ProtocolException;
	}

	private static final class Writer {
		private final ByteArrayOutputStream out = new ByteArrayOutputStream(64);
		private final byte[] scratch = new byte[8];
		private final ByteBuffer scratchBuf = ByteBuffer.wrap(scratch).order(ByteOrder.BIG_ENDIAN);
		private final int maxFrame;

		Writer(int maxFrame) {
			this.maxFrame = maxFrame;
		}

		byte[] finish() throws Sector0ProtocolException {
			byte[] bytes = out.toByteArray();
			if (bytes.length > maxFrame) {
				throw new Sector0ProtocolException("frame too large: " + bytes.length + " bytes (max " + maxFrame + ")");
			}
			return bytes;
		}

		void writeU8(int v) {
			out.write(v & 0xFF);
		}

		void writeU8Checked(String field, int v) throws Sector0ProtocolException {
			if ((v & ~0xFF) != 0) {
				throw new Sector0ProtocolException("u8 out of range for " + field + ": " + v);
			}
			out.write(v);
		}

		void writeI8(byte v) {
			out.write(v & 0xFF);
		}

		void writeBool(boolean v) {
			out.write(v ? 1 : 0);
		}

		void writeU16(int v) {
			out.write((v >>> 8) & 0xFF);
			out.write(v & 0xFF);
		}

		void writeU16Checked(String field, int v) throws Sector0ProtocolException {
			if ((v & ~0xFFFF) != 0) {
				throw new Sector0ProtocolException("u16 out of range for " + field + ": " + v);
			}
			writeU16(v);
		}

		void writeU32(int v) {
			scratchBuf.putInt(0, v);
			out.write(scratch, 0, 4);
		}

		void writeU64(long v) {
			scratchBuf.putLong(0, v);
			out.write(scratch, 0, 8);
		}

		void writeF32(String field, float v) throws Sector0ProtocolException {
			if (!Float.isFinite(v)) {
				throw new Sector0ProtocolException("non-finite float in " + field);
			}
			scratchBuf.putFloat(0, v);
			out.write(scratch, 0, 4);
		}

		void writeF64(String field, double v) throws Sector0ProtocolException {
			if (!Double.isFinite(v)) {
				throw new Sector0ProtocolException("non-finite float in " + field);
			}
			scratchBuf.putDouble(0, v);
			out.write(scratch, 0, 8);
		}

		void writeVec3f(String field, float[] v) throws Sector0ProtocolException {
			writeF32(field, v[0]);
			writeF32(field, v[1]);
			writeF32(field, v[2]);
		}

		void writeVec3d(String field, double[] v) throws Sector0ProtocolException {
			writeF64(field, v[0]);
			writeF64(field, v[1]);
			writeF64(field, v[2]);
		}

		void writeVec3i(int[] v) {
			writeU32(v[0]);
			writeU32(v[1]);
			writeU32(v[2]);
		}

		void writeStr(String field, String s) throws Sector0ProtocolException {
			byte[] utf8 = s.getBytes(StandardCharsets.UTF_8);
			if (utf8.length > Sector0Limits.MAX_STR_LEN) {
				throw new Sector0ProtocolException(
					"limit exceeded for " + field + ": " + utf8.length + " > " + Sector0Limits.MAX_STR_LEN
				);
			}
			writeU16(utf8.length);
			out.writeBytes(utf8);
		}

		<T> void writeOpt(Optional<T> opt, WriterFn<T> fn) throws Sector0ProtocolException {
			if (opt.isEmpty()) {
				writeU8(0);
			} else {
				writeU8(1);
				fn.write(this, opt.get());
			}
		}

		void writeFloatArray(String field, String elemField, float[] items, int max)
			throws Sector0ProtocolException {
			if (items.length > max) {
				throw new Sector0ProtocolException("limit exceeded for " + field + ": " + items.length + " > " + max);
			}
			writeU16(items.length);
			for (float v : items) {
				writeF32(elemField, v);
			}
		}

		void writeU16Array(String field, int[] items, int max) throws Sector0ProtocolException {
			if (items.length > max) {
				throw new Sector0ProtocolException("limit exceeded for " + field + ": " + items.length + " > " + max);
			}
			writeU16(items.length);
			for (int v : items) {
				writeU16Checked(field, v);
			}
		}

		<T> void writeList(String field, List<T> items, int max, WriterFn<T> fn) throws Sector0ProtocolException {
			if (items.size() > max) {
				throw new Sector0ProtocolException("limit exceeded for " + field + ": " + items.size() + " > " + max);
			}
			writeU16(items.size());
			for (T item : items) {
				fn.write(this, item);
			}
		}
	}

	private static final class Reader {
		private final ByteBuffer buf;
		private final CharsetDecoder utf8Decoder = StandardCharsets.UTF_8
			.newDecoder()
			.onMalformedInput(CodingErrorAction.REPORT)
			.onUnmappableCharacter(CodingErrorAction.REPORT);

		Reader(byte[] bytes, int maxFrame) throws Sector0ProtocolException {
			if (bytes == null) {
				throw new Sector0ProtocolException("frame must not be null");
			}
			if (bytes.length > maxFrame) {
				throw new Sector0ProtocolException(
					"frame too large: " + bytes.length + " bytes (max " + maxFrame + ")"
				);
			}
			this.buf = ByteBuffer.wrap(bytes).order(ByteOrder.BIG_ENDIAN);
		}

		void finish() throws Sector0ProtocolException {
			if (buf.hasRemaining()) {
				throw new Sector0ProtocolException("trailing unread bytes: " + buf.remaining());
			}
		}

		private void require(int needed) throws Sector0ProtocolException {
			if (buf.remaining() < needed) {
				throw new Sector0ProtocolException("unexpected end of frame");
			}
		}

		int readU8() throws Sector0ProtocolException {
			require(1);
			return buf.get() & 0xFF;
		}

		byte readI8() throws Sector0ProtocolException {
			require(1);
			return buf.get();
		}

		boolean readBool(String field) throws Sector0ProtocolException {
			int tag = readU8();
			return switch (tag) {
				case 0 -> false;
				case 1 -> true;
				default -> throw new Sector0ProtocolException("invalid tag for " + field + ": " + tag);
			};
		}

		int readU16() throws Sector0ProtocolException {
			require(2);
			return buf.getShort() & 0xFFFF;
		}

		int readU32() throws Sector0ProtocolException {
			require(4);
			return buf.getInt();
		}

		long readU64() throws Sector0ProtocolException {
			require(8);
			return buf.getLong();
		}

		float readF32(String field) throws Sector0ProtocolException {
			require(4);
			float v = buf.getFloat();
			if (!Float.isFinite(v)) {
				throw new Sector0ProtocolException("non-finite float in " + field);
			}
			return v;
		}

		double readF64(String field) throws Sector0ProtocolException {
			require(8);
			double v = buf.getDouble();
			if (!Double.isFinite(v)) {
				throw new Sector0ProtocolException("non-finite float in " + field);
			}
			return v;
		}

		float[] readVec3f(String field) throws Sector0ProtocolException {
			return new float[] {readF32(field), readF32(field), readF32(field)};
		}

		double[] readVec3d(String field) throws Sector0ProtocolException {
			return new double[] {readF64(field), readF64(field), readF64(field)};
		}

		int[] readVec3i() throws Sector0ProtocolException {
			return new int[] {readU32(), readU32(), readU32()};
		}

		String readStr(String field) throws Sector0ProtocolException {
			int len = readU16();
			if (len > Sector0Limits.MAX_STR_LEN) {
				throw new Sector0ProtocolException(
					"limit exceeded for " + field + ": " + len + " > " + Sector0Limits.MAX_STR_LEN
				);
			}
			require(len);
			ByteBuffer slice = buf.slice(buf.position(), len);
			buf.position(buf.position() + len);
			try {
				return utf8Decoder.reset().decode(slice).toString();
			} catch (CharacterCodingException e) {
				throw new Sector0ProtocolException("invalid UTF-8 string in " + field, e);
			}
		}

		<T> Optional<T> readOpt(String field, ReaderFn<T> fn) throws Sector0ProtocolException {
			int tag = readU8();
			return switch (tag) {
				case 0 -> Optional.empty();
				case 1 -> Optional.of(fn.read(this));
				default -> throw new Sector0ProtocolException("invalid tag for " + field + ": " + tag);
			};
		}

		float[] readFloatArray(String field, String elemField, int max) throws Sector0ProtocolException {
			int len = readU16();
			if (len > max) {
				throw new Sector0ProtocolException("limit exceeded for " + field + ": " + len + " > " + max);
			}
			// Guard allocation before reading elements so short frames fail before allocating.
			if (len > buf.remaining() / 4) {
				throw new Sector0ProtocolException("unexpected end of frame");
			}
			float[] out = new float[len];
			for (int i = 0; i < len; i++) {
				out[i] = readF32(elemField);
			}
			return out;
		}

		int[] readU16Array(String field, int max) throws Sector0ProtocolException {
			int len = readU16();
			if (len > max) {
				throw new Sector0ProtocolException("limit exceeded for " + field + ": " + len + " > " + max);
			}
			if (len > buf.remaining() / 2) {
				throw new Sector0ProtocolException("unexpected end of frame");
			}
			int[] out = new int[len];
			for (int i = 0; i < len; i++) {
				out[i] = readU16();
			}
			return out;
		}

		<T> List<T> readList(String field, int max, ReaderFn<T> fn) throws Sector0ProtocolException {
			int len = readU16();
			if (len > max) {
				throw new Sector0ProtocolException("limit exceeded for " + field + ": " + len + " > " + max);
			}
			List<T> out = new ArrayList<>(Math.min(len, buf.remaining()));
			for (int i = 0; i < len; i++) {
				out.add(fn.read(this));
			}
			return out;
		}
	}
}

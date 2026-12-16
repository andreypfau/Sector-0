package com.sector0.client.protocol;

import com.sector0.client.protocol.Sector0Messages.BackblastEvent;
import com.sector0.client.protocol.Sector0Messages.BlastWaveEvent;
import com.sector0.client.protocol.Sector0Messages.BlockDecalBatch;
import com.sector0.client.protocol.Sector0Messages.BlockDecalEntry;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.CorpsePostMortemUpdate;
import com.sector0.client.protocol.Sector0Messages.CorpseRagdoll;
import com.sector0.client.protocol.Sector0Messages.PlayerFallCue;
import com.sector0.client.protocol.Sector0Messages.PlayerImpactCue;
import com.sector0.client.protocol.Sector0Messages.CrewVoiceKind;
import com.sector0.client.protocol.Sector0Messages.DecalKind;
import com.sector0.client.protocol.Sector0Messages.DeployToggle;
import com.sector0.client.protocol.Sector0Messages.DetailedZoneEntry;
import com.sector0.client.protocol.Sector0Messages.DismembermentKind;
import com.sector0.client.protocol.Sector0Messages.EwJammerConfig;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.EwJammerMountAction;
import com.sector0.client.protocol.Sector0Messages.EwJammerRadioSync;
import com.sector0.client.protocol.Sector0Messages.FiberFilamentSync;
import com.sector0.client.protocol.Sector0Messages.FireExtinguisher;
import com.sector0.client.protocol.Sector0Messages.FpvControlInput;
import com.sector0.client.protocol.Sector0Messages.FpvLinkTelemetry;
import com.sector0.client.protocol.Sector0Messages.FuelFirePatchEntry;
import com.sector0.client.protocol.Sector0Messages.FuelFirePatchSync;
import com.sector0.client.protocol.Sector0Messages.GrenadeEvent;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.IndirectAimRequest;
import com.sector0.client.protocol.Sector0Messages.IndirectFireOrder;
import com.sector0.client.protocol.Sector0Messages.IndirectSolution;
import com.sector0.client.protocol.Sector0Messages.JammedBand;
import com.sector0.client.protocol.Sector0Messages.LaserSpotBlip;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.LrfPing;
import com.sector0.client.protocol.Sector0Messages.MagPackAction;
import com.sector0.client.protocol.Sector0Messages.MagPackSessionSync;
import com.sector0.client.protocol.Sector0Messages.ManualQuadrantInput;
import com.sector0.client.protocol.Sector0Messages.MapBlip;
import com.sector0.client.protocol.Sector0Messages.MapTileChunk;
import com.sector0.client.protocol.Sector0Messages.MapTileRequestEntry;
import com.sector0.client.protocol.Sector0Messages.MapTilesRequest;
import com.sector0.client.protocol.Sector0Messages.MedicalActionCommit;
import com.sector0.client.protocol.Sector0Messages.MedicalHold;
import com.sector0.client.protocol.Sector0Messages.MedicalHoldSync;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.protocol.Sector0Messages.MedicalInspectQuery;
import com.sector0.client.protocol.Sector0Messages.MedicalInspectSnapshot;
import com.sector0.client.protocol.Sector0Messages.MedicalRespawnRequest;
import com.sector0.client.protocol.Sector0Messages.MedicalSessionAck;
import com.sector0.client.protocol.Sector0Messages.MedicalSessionRequest;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.protocol.Sector0Messages.ModuleDamageDelta;
import com.sector0.client.protocol.Sector0Messages.ModuleStatusEntry;
import com.sector0.client.protocol.Sector0Messages.MrsiRoundPlan;
import com.sector0.client.protocol.Sector0Messages.NpcPosture;
import com.sector0.client.protocol.Sector0Messages.OpticMode;
import com.sector0.client.protocol.Sector0Messages.PeerMedicalVisualSync;
import com.sector0.client.protocol.Sector0Messages.PeerRadioVisual;
import com.sector0.client.protocol.Sector0Messages.PeerUavVisualEntry;
import com.sector0.client.protocol.Sector0Messages.BenchSnapshot;
import com.sector0.client.protocol.Sector0Messages.PeerUavVisualSync;
import com.sector0.client.protocol.Sector0Messages.ArmorImpactEvent;
import com.sector0.client.protocol.Sector0Messages.BackpackContentsSync;
import com.sector0.client.protocol.Sector0Messages.BackpackSlotEntry;
import com.sector0.client.protocol.Sector0Messages.GearActionRequest;
import com.sector0.client.protocol.Sector0Messages.PlayerBodyAnimSync;
import com.sector0.client.protocol.Sector0Messages.PlayerGearSync;
import com.sector0.client.protocol.Sector0Messages.PlayerVocalEvent;
import com.sector0.client.protocol.Sector0Messages.PlayerCombatFlinch;
import com.sector0.client.protocol.Sector0Messages.PlayerStaminaSync;
import com.sector0.client.protocol.Sector0Messages.PlayerMovementEvent;
import com.sector0.client.protocol.Sector0Messages.PlayerStanceRequest;
import com.sector0.client.protocol.Sector0Messages.PlayerStanceSync;
import com.sector0.client.protocol.Sector0Messages.PlayerWeaponVisualSync;
import com.sector0.client.protocol.Sector0Messages.ProjectileImpact;
import com.sector0.client.protocol.Sector0Messages.ProjectileSpawn;
import com.sector0.client.protocol.Sector0Messages.ProjectileUpdateBatch;
import com.sector0.client.protocol.Sector0Messages.ProjectileUpdateEntry;
import com.sector0.client.protocol.Sector0Messages.ProvisionConsumeAction;
import com.sector0.client.protocol.Sector0Messages.RadioDeviceControl;
import com.sector0.client.protocol.Sector0Messages.RadioPttState;
import com.sector0.client.protocol.Sector0Messages.RadioScanResult;
import com.sector0.client.protocol.Sector0Messages.RadioSpectrumSnapshot;
import com.sector0.client.protocol.Sector0Messages.RadioStateSync;
import com.sector0.client.protocol.Sector0Messages.RadioUdpAuthRequest;
import com.sector0.client.protocol.Sector0Messages.RadioUdpSession;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcBatch;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcDespawn;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcEntry;
import com.sector0.client.protocol.Sector0Messages.SeatAction;
import com.sector0.client.protocol.Sector0Messages.SeatActionKind;
import com.sector0.client.protocol.Sector0Messages.SeatOccupancy;
import com.sector0.client.protocol.Sector0Messages.SeatOccupantEntry;
import com.sector0.client.protocol.Sector0Messages.ServerMessage;
import com.sector0.client.protocol.Sector0Messages.Footprint;
import com.sector0.client.protocol.Sector0Messages.TrailDelta;
import com.sector0.client.protocol.Sector0Messages.EnvironmentCloud;
import com.sector0.client.protocol.Sector0Messages.EnvironmentSnapshot;
import com.sector0.client.protocol.Sector0Messages.SmokeCloud;
import com.sector0.client.protocol.Sector0Messages.SmokeDeploy;
import com.sector0.client.protocol.Sector0Messages.SpallRay;
import com.sector0.client.protocol.Sector0Messages.SpectrumPeak;
import com.sector0.client.protocol.Sector0Messages.SpotFeedback;
import com.sector0.client.protocol.Sector0Messages.SpotTargetRequest;
import com.sector0.client.protocol.Sector0Messages.StrategicViewCenter;
import com.sector0.client.protocol.Sector0Messages.TacticalMapSnapshot;
import com.sector0.client.protocol.Sector0Messages.ThrowGrenade;
import com.sector0.client.protocol.Sector0Messages.WeaponModsWire;
import com.sector0.client.protocol.Sector0Messages.WoundWireEntry;
import com.sector0.client.protocol.Sector0Messages.TurretDetach;
import com.sector0.client.protocol.Sector0Messages.UavCameraSwitch;
import com.sector0.client.protocol.Sector0Messages.UavCommand;
import com.sector0.client.protocol.Sector0Messages.UavDespawn;
import com.sector0.client.protocol.Sector0Messages.UavDropProjectile;
import com.sector0.client.protocol.Sector0Messages.UavEquipmentAction;
import com.sector0.client.protocol.Sector0Messages.UavFlightPhase;
import com.sector0.client.protocol.Sector0Messages.UavGimbalControl;
import com.sector0.client.protocol.Sector0Messages.UavLaunchOrder;
import com.sector0.client.protocol.Sector0Messages.UavLauncherInteract;
import com.sector0.client.protocol.Sector0Messages.UavLauncherState;
import com.sector0.client.protocol.Sector0Messages.UavPayloadDrop;
import com.sector0.client.protocol.Sector0Messages.UavSpawn;
import com.sector0.client.protocol.Sector0Messages.UavStateBatch;
import com.sector0.client.protocol.Sector0Messages.UavStateEntry;
import com.sector0.client.protocol.Sector0Messages.UavWaypointEntry;
import com.sector0.client.protocol.Sector0Messages.VehicleCue;
import com.sector0.client.protocol.Sector0Messages.VehicleCueKind;
import com.sector0.client.protocol.Sector0Messages.VehicleDespawn;
import com.sector0.client.protocol.Sector0Messages.VehicleHitDecal;
import com.sector0.client.protocol.Sector0Messages.VehicleInput;
import com.sector0.client.protocol.Sector0Messages.VehicleRadioVisual;
import com.sector0.client.protocol.Sector0Messages.VehicleSpawn;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.protocol.Sector0Messages.WeaponActionRequest;
import com.sector0.client.protocol.Sector0Messages.WeaponAttachSwapRequest;
import com.sector0.client.protocol.Sector0Messages.WeaponBulletBounce;
import com.sector0.client.protocol.Sector0Messages.WeaponBulletImpact;
import com.sector0.client.protocol.Sector0Messages.WeaponFireRequest;
import com.sector0.client.protocol.Sector0Messages.WeaponHitFeedback;
import com.sector0.client.protocol.Sector0Messages.WeaponObstructionSync;
import com.sector0.client.protocol.Sector0Messages.WeaponShotBroadcast;
import com.sector0.client.protocol.Sector0Messages.WeaponStateSync;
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
	public static final int CLIENT_MSG_STRATEGIC_VIEW_CENTER = 0x20;
	private static final int MEDICAL_ZONES_COUNT = 7;
	private static final int MAX_EW_BW_KHZ = 24_000;
	private static final int MAX_EW_BONE_LEN = 64;

	private Sector0Codec() {
	}

	private static void validateTrail(TrailDelta m) throws Sector0ProtocolException {
		if (m.generation() == 0 || m.add().size() > Sector0Limits.MAX_FOOTPRINTS
				|| m.remove().size() > Sector0Limits.MAX_FOOTPRINTS || (m.reset() && !m.remove().isEmpty())) {
			throw new Sector0ProtocolException("invalid trail bounds");
		}
		var ids = new java.util.HashSet<Integer>();
		for (Footprint f : m.add()) {
			double height = f.y() - f.groundY();
			if (f.id() < 1 || f.id() > 8_000_000 || !ids.add(f.id())
					|| Integer.compareUnsigned(m.clock() - f.born(), 1800) >= 0
					|| !(height > 0 && height <= 1.5 && Math.abs(f.yaw()) <= (float)Math.PI
						&& Math.abs(f.x()) <= 32_000_000 && Math.abs(f.z()) <= 32_000_000
						&& Math.abs(f.y()) <= 32_000_000)) {
				throw new Sector0ProtocolException("invalid footprint");
			}
		}
		for (int id : m.remove()) {
			if (id < 1 || id > 8_000_000 || !ids.add(id)) throw new Sector0ProtocolException("invalid removal");
		}
	}

	public static byte[] encodeTrail(TrailDelta m) throws Sector0ProtocolException {
		validateTrail(m);
		Writer w = new Writer(Sector0Limits.MAX_TRAIL_BYTES);
		w.out.writeBytes(environmentSubscribe(m.generation()));
		w.writeU32(m.sequence());
		w.writeU32(m.clock());
		w.writeBool(m.reset());
		w.writeList("footprints", m.add(), Sector0Limits.MAX_FOOTPRINTS, (writer, f) -> {
			writer.writeU32(f.id());
			writer.writeF64("x", f.x());
			writer.writeF64("y", f.y());
			writer.writeF64("z", f.z());
			writer.writeF32("yaw", f.yaw());
			writer.writeU32(f.groundY());
			writer.writeU8((f.right() ? 1 : 0) | (f.partial() ? 2 : 0));
			writer.writeU32(f.born());
		});
		w.writeList("removed", m.remove(), Sector0Limits.MAX_FOOTPRINTS, Writer::writeU32);
		return w.finish();
	}

	public static TrailDelta decodeTrail(byte[] bytes) throws Sector0ProtocolException {
		Reader r = new Reader(bytes, Sector0Limits.MAX_TRAIL_BYTES);
		if (r.readU8() != 1) throw new Sector0ProtocolException("invalid trail version");
		int generation = r.readU32(), sequence = r.readU32(), clock = r.readU32();
		boolean reset = r.readBool("reset");
		var add = r.readList("footprints", Sector0Limits.MAX_FOOTPRINTS, reader -> {
			int id = reader.readU32();
			double x = reader.readF64("x"), y = reader.readF64("y"), z = reader.readF64("z");
			float yaw = reader.readF32("yaw");
			int groundY = reader.readU32();
			int flags = reader.readU8();
			if (flags > 3) throw new Sector0ProtocolException("invalid footprint flags");
			return new Footprint(id, x, y, z, yaw, groundY, (flags & 1) != 0, (flags & 2) != 0, reader.readU32());
		});
		var remove = r.readList("removed", Sector0Limits.MAX_FOOTPRINTS, Reader::readU32);
		r.finish();
		var frame = new TrailDelta(generation, sequence, clock, reset, add, remove);
		validateTrail(frame);
		return frame;
	}

	private static void writeCloud(Writer w, SmokeCloud m) throws Sector0ProtocolException {
		w.writeU32(m.cloudId());
		w.writeU32(m.vehicleId());
		w.writeVec3d("center", m.center());
		w.writeVec3f("velocity", m.velocity());
		w.writeF32("radius_m", m.radiusM());
		w.writeF32("duration_s", m.durationS());
		w.writeBool(m.blocksThermal());
	}

	private static SmokeCloud readCloud(Reader r) throws Sector0ProtocolException {
		return new SmokeCloud(
			r.readU32(),
			r.readU32(),
			r.readVec3d("center"),
			r.readVec3f("velocity"),
			r.readF32("radius_m"),
			r.readF32("duration_s"),
			r.readBool("blocks_thermal")
		);
	}

	public static byte[] environmentSubscribe(int generation) throws Sector0ProtocolException {
		if (generation == 0) throw new Sector0ProtocolException("zero environment generation");
		Writer w = new Writer(5);
		w.writeU8(1);
		w.writeU32(generation);
		return w.finish();
	}

	private static void validateClouds(List<EnvironmentCloud> clouds) throws Sector0ProtocolException {
		if (clouds.size() > Sector0Limits.MAX_ENVIRONMENT_CLOUDS) {
			throw new Sector0ProtocolException("too many clouds");
		}
		for (int i = 0; i < clouds.size(); i++) {
			EnvironmentCloud c = clouds.get(i);
			SmokeCloud m = c.event();
			for (int k = 0; k < i; k++) {
				if (clouds.get(k).event().cloudId() == m.cloudId()) {
					throw new Sector0ProtocolException("duplicate cloud");
				}
			}
			if (!(m.radiusM() > 0 && m.radiusM() <= 64 && c.ageTicks() >= 0
					&& m.durationS() > c.ageTicks() * .05f && m.durationS() <= 300)
					|| c.density().filter(d -> d.length != Sector0Limits.DENSITY_CELLS).isPresent()) {
				throw new Sector0ProtocolException("invalid environment cloud");
			}
			for (double v : m.center()) if (Math.abs(v) > 32_000_000) throw new Sector0ProtocolException("invalid centre");
			for (float v : m.velocity()) if (Math.abs(v) > 1024) throw new Sector0ProtocolException("invalid velocity");
		}
	}

	public static byte[] encodeEnvironment(EnvironmentSnapshot m) throws Sector0ProtocolException {
		validateClouds(m.clouds());
		Writer w = new Writer(Sector0Limits.MAX_ENVIRONMENT_BYTES);
		w.out.writeBytes(environmentSubscribe(m.generation()));
		w.writeU32(m.sequence());
		w.writeU32(m.decor());
		w.writeU8(m.clouds().size());
		for (EnvironmentCloud c : m.clouds()) {
			writeCloud(w, c.event());
			w.writeU16(c.ageTicks());
			w.writeBool(c.density().isPresent());
			c.density().ifPresent(w.out::writeBytes);
		}
		return w.finish();
	}

	public static EnvironmentSnapshot decodeEnvironment(byte[] bytes) throws Sector0ProtocolException {
		Reader r = new Reader(bytes, Sector0Limits.MAX_ENVIRONMENT_BYTES);
		if (r.readU8() != 1) throw new Sector0ProtocolException("unknown environment version");
		int generation = r.readU32();
		if (generation == 0) throw new Sector0ProtocolException("invalid environment generation");
		int sequence = r.readU32();
		int decor = r.readU32();
		int count = r.readU8();
		if (count > Sector0Limits.MAX_ENVIRONMENT_CLOUDS) throw new Sector0ProtocolException("too many clouds");
		List<EnvironmentCloud> clouds = new ArrayList<>(count);
		for (int i = 0; i < count; i++) {
			SmokeCloud m = readCloud(r);
			int age = r.readU16();
			Optional<byte[]> density = Optional.empty();
			if (r.readBool("density_mode")) {
				r.require(Sector0Limits.DENSITY_CELLS);
				byte[] cells = new byte[Sector0Limits.DENSITY_CELLS];
				r.buf.get(cells);
				density = Optional.of(cells);
			}
			clouds.add(new EnvironmentCloud(m, age, density));
		}
		r.finish();
		validateClouds(clouds);
		return new EnvironmentSnapshot(generation, sequence, decor, clouds);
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
			case DeployToggle m -> {
				w.writeU8(0x06);
				w.writeU32(m.vehicleId());
				w.writeBool(m.deploy());
			}
			case IndirectAimRequest m -> {
				w.writeU8(0x07);
				w.writeU32(m.vehicleId());
				w.writeU8(validateTagMax("mode", m.mode(), 4));
				w.writeU8(validateTagMax("arc", m.arc(), 1));
				w.writeU8(validateChargeIndex(m.chargeIndex()));
				if (m.mrsiRounds() < 0 || m.mrsiRounds() > Sector0Limits.MAX_MRSI_ROUNDS) {
					throw new Sector0ProtocolException(
						"limit exceeded for mrsi_rounds: " + m.mrsiRounds() + " > " + Sector0Limits.MAX_MRSI_ROUNDS
					);
				}
				w.writeU8(m.mrsiRounds());
				w.writeU8Checked("salvo_count", m.salvoCount());
				w.writeF32("zone_radius_m", validateNonNegative("zone_radius_m", m.zoneRadiusM()));
				w.writeVec3d("target_a", m.targetA());
				w.writeOpt(m.targetB(), (writer, pt) -> writer.writeVec3d("target_b", pt));
				w.writeListU8("extra_targets", m.extraTargets(), Sector0Limits.MAX_EXTRA_TARGETS,
					(writer, pt) -> writer.writeVec3d("extra_target", pt));
			}
			case IndirectFireOrder m -> {
				w.writeU8(0x08);
				w.writeU32(m.vehicleId());
				w.writeU8(validateTagMax("action", m.action(), 2));
			}
			case ManualQuadrantInput m -> {
				w.writeU8(0x09);
				w.writeU32(m.vehicleId());
				w.writeU8(validateChargeIndex(m.chargeIndex()));
				w.writeU8(validateTagMax("arc", m.arc(), 1));
				w.writeU8Checked("salvo_count", m.salvoCount());
				w.writeF32("azimuth_delta_rad", m.azimuthDeltaRad());
				w.writeF32("elevation_delta_rad", m.elevationDeltaRad());
			}
			case SpotTargetRequest m -> {
				w.writeU8(0x0A);
				w.writeVec3d("eye_pos", m.eyePos());
				w.writeVec3f("look_dir", m.lookDir());
				w.writeU8Checked("flags", m.flags());
			}
			case MapTilesRequest m -> {
				w.writeU8(0x0B);
				w.writeListU8("tiles", m.tiles(), Sector0Limits.MAX_MAP_TILE_REQUESTS, (writer, entry) -> {
					writer.writeU32(entry.tileX());
					writer.writeU32(entry.tileZ());
					writer.writeU32(entry.knownRevision());
				});
			}
			case UavLauncherInteract m -> {
				w.writeU8(0x0C);
				w.writeU32(m.launcherId());
				w.writeU8(validateTagMax("action", m.action(), 3));
				w.writeF32("target_yaw_rad", m.targetYawRad());
			}
			case UavLaunchOrder m -> {
				w.writeU8(0x0D);
				encodeUavLaunchOrder(w, m);
			}
			case UavCommand m -> {
				w.writeU8(0x0E);
				w.writeU32(m.uavId());
				w.writeU8(validateTagMax("action", m.action(), 3));
				w.writeOpt(m.newTargetPos(), (writer, pos) -> writer.writeVec3d("new_target_pos", pos));
			}
			case ThrowGrenade m -> {
				w.writeU8(0x0F);
				w.writeStrMax("grenade_id", m.grenadeId(), Sector0Limits.MAX_ORDNANCE_ID_LEN);
				w.writeU8(validateTagMax("action", m.action(), 4));
				w.writeVec3d("eye_pos", m.eyePos());
				w.writeVec3f("throw_dir", m.throwDir());
			}
			case UavEquipmentAction m -> {
				w.writeU8(0x10);
				w.writeU8(validateTagMax("action", m.action(), 8));
				w.writeU32(m.targetUavId());
				w.writeVec3d("eye_pos", m.eyePos());
				w.writeVec3f("look_dir", m.lookDir());
				w.writeStrMax("drone_id", m.droneId(), Sector0Limits.MAX_ORDNANCE_ID_LEN);
				w.writeBool(m.batteryInstalled());
				w.writeStrMax("payload_id", m.payloadId(), Sector0Limits.MAX_ORDNANCE_ID_LEN);
				w.writeBool(m.fiberSpool());
			}
			case FpvControlInput m -> {
				w.writeU8(0x11);
				w.writeU32(m.uavId());
				w.writeU32(m.seq());
				w.writeU8(validateTagMax("flight_mode", m.flightMode(), 2));
				w.writeF32("throttle", validateRangeF32("throttle", m.throttle(), -1.0f, 1.0f));
				w.writeF32("pitch", validateRangeF32("pitch", m.pitch(), -1.0f, 1.0f));
				w.writeF32("roll", validateRangeF32("roll", m.roll(), -1.0f, 1.0f));
				w.writeF32("yaw", validateRangeF32("yaw", m.yaw(), -1.0f, 1.0f));
				w.writeF32("cam_tilt_deg", validateRangeF32("cam_tilt_deg", m.camTiltDeg(), -90.0f, 60.0f));
				w.writeU8Checked("flags", m.flags());
			}
			case UavGimbalControl m -> {
				w.writeU8(0x12);
				w.writeU32(m.uavId());
				w.writeF32("gimbal_yaw_rad", m.gimbalYawRad());
				w.writeF32("gimbal_pitch_rad", m.gimbalPitchRad());
				w.writeU8(validateTagMax("zoom_index", m.zoomIndex(), 3));
				w.writeU8(validateTagMax("sensor_mode", m.sensorMode(), 2));
				w.writeU8(validateTagMax("action", m.action(), 5));
			}
			case UavPayloadDrop m -> {
				w.writeU8(0x13);
				w.writeU32(m.uavId());
				w.writeU8(validateTagMax("slot_index", m.slotIndex(), 1));
			}
			case UavCameraSwitch m -> {
				w.writeU8(0x14);
				w.writeU8(validateTagMax("action", m.action(), 3));
				w.writeU32(m.uavId());
			}
			case RadioDeviceControl m -> {
				w.writeU8(0x15);
				w.writeU8(validateTagMax("target", m.target(), 1));
				w.writeU32(m.vehicleId());
				w.writeBool(m.powerOn());
				w.writeU32(validateFreqKhz("freq_khz", m.freqKhz()));
				w.writeF32("volume_01", validateUnitProgress("volume_01", m.volume01()));
				w.writeBool(m.squelchOn());
				w.writeBool(m.scanRequest());
			}
			case RadioPttState m -> {
				w.writeU8(0x16);
				w.writeBool(m.transmitting());
			}
			case EwJammerConfig m -> {
				w.writeU8(0x17);
				w.writeU32(m.jammerId());
				w.writeBool(m.active());
				w.writeU8(validateTagMax("jam_mode", m.jamMode(), 2));
				w.writeU32(validateFreqKhz("center_freq_khz", m.centerFreqKhz()));
				w.writeU16(validateU16Max("bandwidth_khz", m.bandwidthKhz(), MAX_EW_BW_KHZ));
			}
			case EwJammerMountAction m -> {
				w.writeU8(0x18);
				w.writeU8(validateTagMax("action", m.action(), 3));
				w.writeU32(m.targetJammerId());
				w.writeU32(m.vehicleId());
				w.writeVec3d("eye_pos", m.eyePos());
				w.writeVec3f("look_dir", m.lookDir());
			}
			case RadioUdpAuthRequest m -> {
				w.writeU8(0x19);
				w.writeU32(m.clientNonce());
			}
			case StrategicViewCenter m -> {
				w.writeU8(CLIENT_MSG_STRATEGIC_VIEW_CENTER);
				w.writeBool(m.active());
				w.writeU32(m.chunkX());
				w.writeU32(m.chunkZ());
				w.writeU8Checked("radius", m.radius());
			}
			case MedicalSessionRequest m -> {
				w.writeU8(0x28);
				w.writeU8(validateTagMax("action", m.action(), 3));
				w.writeU8(validateTagMax("target_kind", m.targetKind(), 2));
				w.writeU32(m.targetId());
				w.writeU8(m.zone().wireTag());
				w.writeU8Checked("wound_id", m.woundId());
				w.writeU8(validateTagMax("item_slot", m.itemSlot(), 35));
				w.writeStrMax("item_id", m.itemId(), Sector0Limits.MAX_MED_ITEM_ID_LEN);
			}
			case MedicalHold m -> {
				w.writeU8(0x2D);
				w.writeU32(m.requestId());
				w.writeU8(validateTagMax("action", m.action(), 2));
				w.writeU16Checked("pulse", m.pulse());
				w.writeU8(validateTagMax("target_kind", m.targetKind(), 2));
				w.writeU32(m.targetId());
				w.writeU8(m.zone() == null ? 255 : m.zone().wireTag());
				w.writeU8(validateTagMax("item_slot", m.itemSlot(), 8));
				w.writeStrMax("item_id", m.itemId(), Sector0Limits.MAX_MED_ITEM_ID_LEN);
			}
			case MedicalActionCommit m -> {
				w.writeU8(0x29);
				w.writeU32(m.sessionId());
				w.writeU8(validateTagMax("step_kind", m.stepKind(), 11));
				w.writeU8Checked("step_index", m.stepIndex());
				w.writeU8Checked("param_u8", m.paramU8());
				w.writeU8(m.zone().wireTag());
				w.writeU8Checked("wound_id", m.woundId());
			}
			case ProvisionConsumeAction m -> {
				w.writeU8(0x2A);
				w.writeU8(validateTagMax("action", m.action(), 2));
				w.writeU8(validateTagMax("item_slot", m.itemSlot(), 35));
				w.writeStrMax("item_id", m.itemId(), Sector0Limits.MAX_MED_ITEM_ID_LEN);
			}
			case MedicalInspectQuery m -> {
				w.writeU8(0x2B);
				w.writeU8(validateTagMax("target_kind", m.targetKind(), 2));
				w.writeU32(m.targetId());
			}
			case MedicalRespawnRequest ignored -> w.writeU8(0x2C);
			case WeaponFireRequest m -> {
				w.writeU8(0x30);
				w.writeU32(m.shotSeq());
				w.writeVec3d("muzzle_world", m.muzzleWorld());
				w.writeVec3f("aim_dir", m.aimDir());
				w.writeBool(m.adsActive());
				w.writeBool(m.mounted());
				w.writeU8Checked("obstruction_q", m.obstructionQ());
			}
			case WeaponActionRequest m -> {
				w.writeU8(0x31);
				w.writeU8(validateTagMax("action", m.action(), 6));
				w.writeI8(m.preferredMagSlot());
			}
			case WeaponAttachSwapRequest m -> {
				w.writeU8(0x32);
				w.writeU8Checked("weapon_slot", m.weaponSlot());
				w.writeU8(validateTagMax("slot_kind", m.slotKind(), 4));
				w.writeI8(m.targetInvSlot());
			}
			case MagPackAction m -> {
				w.writeU8(0x33);
				w.writeU8(validateTagMax("op", m.op(), 4));
				w.writeU8Checked("mag_slot", m.magSlot());
				w.writeU8Checked("box_slot", m.boxSlot());
			}
			case PlayerStanceRequest m -> {
				w.writeU8(0x34);
				w.writeU8(validateTagMax("target_stance", m.targetStance(), 2));
				w.writeBool(m.fromSprint());
			}
			case WeaponObstructionSync m -> {
				w.writeU8(0x35);
				w.writeU8Checked("obstruction_q", m.obstructionQ());
				w.writeU8Checked("ads_01_q", m.ads01Q());
				w.writeU8Checked("tactical_flags", m.tacticalFlags());
			}
			case PlayerMovementEvent m -> {
				w.writeU8(0x36);
				w.writeU8Checked("movement_flags", m.movementFlags());
				w.writeU8(validateTagMax("event_kind", m.eventKind(), Sector0Messages.MAX_MOVEMENT_EVENT_KIND));
				w.writeI8(m.rollDirXQ());
				w.writeI8(m.rollDirZQ());
			}
			case GearActionRequest m -> {
				w.writeU8(0x37);
				w.writeU8(validateTagMax("action_kind", m.actionKind(), Sector0Messages.MAX_GEAR_ACTION_KIND));
				w.writeU8Checked("param_a", m.paramA());
				w.writeU8Checked("param_b", m.paramB());
				w.writeU8Checked("flags", m.flags());
			}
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
			case 0x06 -> new DeployToggle(r.readU32(), r.readBool("deploy"));
			case 0x07 -> decodeIndirectAimRequest(r);
			case 0x08 -> new IndirectFireOrder(r.readU32(), validateTagMax("action", r.readU8(), 2));
			case 0x09 -> new ManualQuadrantInput(
				r.readU32(),
				validateChargeIndex(r.readU8()),
				validateTagMax("arc", r.readU8(), 1),
				r.readU8(),
				r.readF32("azimuth_delta_rad"),
				r.readF32("elevation_delta_rad")
			);
			case 0x0A -> new SpotTargetRequest(
				r.readVec3d("eye_pos"),
				r.readVec3f("look_dir"),
				r.readU8()
			);
			case 0x0B -> new MapTilesRequest(r.readListU8(
				"tiles",
				Sector0Limits.MAX_MAP_TILE_REQUESTS,
				reader -> new MapTileRequestEntry(reader.readU32(), reader.readU32(), reader.readU32())
			));
			case 0x0C -> new UavLauncherInteract(
				r.readU32(),
				validateTagMax("action", r.readU8(), 3),
				r.readF32("target_yaw_rad")
			);
			case 0x0D -> decodeUavLaunchOrder(r);
			case 0x0E -> new UavCommand(
				r.readU32(),
				validateTagMax("action", r.readU8(), 3),
				r.readOpt("new_target_pos", reader -> reader.readVec3d("new_target_pos"))
			);
			case 0x0F -> new ThrowGrenade(
				r.readStrMax("grenade_id", Sector0Limits.MAX_ORDNANCE_ID_LEN),
				validateTagMax("action", r.readU8(), 4),
				r.readVec3d("eye_pos"),
				r.readVec3f("throw_dir")
			);
			case 0x10 -> new UavEquipmentAction(
				validateTagMax("action", r.readU8(), 8),
				r.readU32(),
				r.readVec3d("eye_pos"),
				r.readVec3f("look_dir"),
				r.readStrMax("drone_id", Sector0Limits.MAX_ORDNANCE_ID_LEN),
				r.readBool("battery_installed"),
				r.readStrMax("payload_id", Sector0Limits.MAX_ORDNANCE_ID_LEN),
				r.readBool("fiber_spool")
			);
			case 0x11 -> new FpvControlInput(
				r.readU32(),
				r.readU32(),
				validateTagMax("flight_mode", r.readU8(), 2),
				validateRangeF32("throttle", r.readF32("throttle"), -1.0f, 1.0f),
				validateRangeF32("pitch", r.readF32("pitch"), -1.0f, 1.0f),
				validateRangeF32("roll", r.readF32("roll"), -1.0f, 1.0f),
				validateRangeF32("yaw", r.readF32("yaw"), -1.0f, 1.0f),
				validateRangeF32("cam_tilt_deg", r.readF32("cam_tilt_deg"), -90.0f, 60.0f),
				r.readU8()
			);
			case 0x12 -> new UavGimbalControl(
				r.readU32(),
				r.readF32("gimbal_yaw_rad"),
				r.readF32("gimbal_pitch_rad"),
				validateTagMax("zoom_index", r.readU8(), 3),
				validateTagMax("sensor_mode", r.readU8(), 2),
				validateTagMax("action", r.readU8(), 5)
			);
			case 0x13 -> new UavPayloadDrop(
				r.readU32(),
				validateTagMax("slot_index", r.readU8(), 1)
			);
			case 0x14 -> new UavCameraSwitch(
				validateTagMax("action", r.readU8(), 3),
				r.readU32()
			);
			case 0x15 -> new RadioDeviceControl(
				validateTagMax("target", r.readU8(), 1),
				r.readU32(),
				r.readBool("power_on"),
				validateFreqKhz("freq_khz", r.readU32()),
				validateUnitProgress("volume_01", r.readF32("volume_01")),
				r.readBool("squelch_on"),
				r.readBool("scan_request")
			);
			case 0x16 -> new RadioPttState(r.readBool("transmitting"));
			case 0x17 -> new EwJammerConfig(
				r.readU32(),
				r.readBool("active"),
				validateTagMax("jam_mode", r.readU8(), 2),
				validateFreqKhz("center_freq_khz", r.readU32()),
				validateU16Max("bandwidth_khz", r.readU16(), MAX_EW_BW_KHZ)
			);
			case 0x18 -> new EwJammerMountAction(
				validateTagMax("action", r.readU8(), 3),
				r.readU32(),
				r.readU32(),
				r.readVec3d("eye_pos"),
				r.readVec3f("look_dir")
			);
			case 0x19 -> new RadioUdpAuthRequest(r.readU32());
			case CLIENT_MSG_STRATEGIC_VIEW_CENTER -> new StrategicViewCenter(
				r.readBool("active"),
				r.readU32(),
				r.readU32(),
				r.readU8()
			);
			case 0x28 -> new MedicalSessionRequest(
				validateTagMax("action", r.readU8(), 3),
				validateTagMax("target_kind", r.readU8(), 2),
				r.readU32(),
				BodyZone.fromWire(r.readU8()),
				r.readU8(),
				validateTagMax("item_slot", r.readU8(), 35),
				r.readStrMax("item_id", Sector0Limits.MAX_MED_ITEM_ID_LEN)
			);
			case 0x2D -> {
				int id = r.readU32();
				int action = validateTagMax("action", r.readU8(), 2);
				int pulse = r.readU16();
				int targetKind = validateTagMax("target_kind", r.readU8(), 2);
				int targetId = r.readU32();
				int zone = r.readU8();
				yield new MedicalHold(id, action, pulse, targetKind, targetId,
					zone == 255 ? null : BodyZone.fromWire(zone), validateTagMax("item_slot", r.readU8(), 8),
					r.readStrMax("item_id", Sector0Limits.MAX_MED_ITEM_ID_LEN));
			}
			case 0x29 -> new MedicalActionCommit(
				r.readU32(),
				validateTagMax("step_kind", r.readU8(), 11),
				r.readU8(),
				r.readU8(),
				BodyZone.fromWire(r.readU8()),
				r.readU8()
			);
			case 0x2A -> new ProvisionConsumeAction(
				validateTagMax("action", r.readU8(), 2),
				validateTagMax("item_slot", r.readU8(), 35),
				r.readStrMax("item_id", Sector0Limits.MAX_MED_ITEM_ID_LEN)
			);
			case 0x2B -> new MedicalInspectQuery(
				validateTagMax("target_kind", r.readU8(), 2),
				r.readU32()
			);
			case 0x2C -> new MedicalRespawnRequest();
			case 0x30 -> new WeaponFireRequest(
				r.readU32(),
				r.readVec3d("muzzle_world"),
				r.readVec3f("aim_dir"),
				r.readBool("ads_active"),
				r.readBool("mounted"),
				r.readU8()
			);
			case 0x31 -> new WeaponActionRequest(
				validateTagMax("action", r.readU8(), 6),
				r.readI8()
			);
			case 0x32 -> new WeaponAttachSwapRequest(
				r.readU8(),
				validateTagMax("slot_kind", r.readU8(), 4),
				r.readI8()
			);
			case 0x33 -> new MagPackAction(
				validateTagMax("op", r.readU8(), 4),
				r.readU8(),
				r.readU8()
			);
			case 0x34 -> new PlayerStanceRequest(
				validateTagMax("target_stance", r.readU8(), 2),
				r.readBool("from_sprint")
			);
			case 0x35 -> new WeaponObstructionSync(
				r.readU8(),
				r.readU8(),
				r.readU8()
			);
			case 0x36 -> new PlayerMovementEvent(
				r.readU8(),
				validateTagMax("event_kind", r.readU8(), Sector0Messages.MAX_MOVEMENT_EVENT_KIND),
				r.readI8(),
				r.readI8()
			);
			case 0x37 -> new GearActionRequest(
				validateTagMax("action_kind", r.readU8(), Sector0Messages.MAX_GEAR_ACTION_KIND),
				r.readU8(),
				r.readU8(),
				r.readU8()
			);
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
				w.writeU8Checked("team_id", m.teamId());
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
				w.writeF32("drag_coeff", validateNonNegative("drag_coeff", m.dragCoeff()));
				w.writeF32("motor_burn_s", validateNonNegative("motor_burn_s", m.motorBurnS()));
				w.writeF32("motor_accel_mps2", validateNonNegative("motor_accel_mps2", m.motorAccelMps2()));
				w.writeU8(validateTagMax("guidance_mode", m.guidanceMode(), 2));
				w.writeStrMax("projectile_model_id", m.projectileModelId(), Sector0Limits.MAX_ORDNANCE_ID_LEN);
				w.writeF32("render_scale", validatePositive("render_scale", m.renderScale()));
			}
			case ProjectileImpact m -> {
				w.writeU8(0x05);
				w.writeU32(m.projectileId());
				w.writeVec3d("pos", m.pos());
				w.writeVec3f("normal", m.normal());
				w.writeU8(m.kind().wireTag());
				w.writeOpt(m.hitVehicleId(), (writer, id) -> writer.writeU32(id));
				w.writeVec3f("in_dir", m.inDir());
				w.writeF32("caliber_mm", validateNonNegative("caliber_mm", m.caliberMm()));
				w.writeF32("tnt_eq_kg", validateNonNegative("tnt_eq_kg", m.tntEqKg()));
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
				writeCloud(w, m);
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
			case PlayerImpactCue m -> {
				w.writeU8(0x41);
				w.writeU32(m.entityId());
				w.writeU32(m.corpseId());
				w.writeU16(m.eventSeq());
				w.writeU8(m.zone().wireTag());
				w.writeU8Checked("side", m.side());
			}
			case PlayerFallCue m -> {
				w.writeU8(0x40);
				w.writeU32(m.entityId());
				w.writeU8(m.zone().wireTag());
				w.writeU8Checked("side", m.side());
				w.writeU8Checked("u", m.u());
				w.writeU8Checked("v", m.v());
				w.writeBool(m.upright());
			}
			case CorpseRagdoll m -> {
				if (m.binding().isPresent()) {
					var b = checkedBinding(m.binding().orElseThrow());
					if (b.mutilationMask() != 0) {
						w.writeU8(0x47);
						w.writeU32(b.corpseId());
						w.writeU16(b.ageMs());
						w.writeU16(b.eventSeq());
						w.writeF32("corpse_yaw", b.yawRad());
						w.writeBool(b.prone());
						w.writeU8(b.stagger() + 1);
						w.writeU8(b.destroyedMask());
						w.writeU16Checked("mutilation_mask", b.mutilationMask());
					} else {
						w.writeU8(b.stagger() < 0 ? 0x42 : 0x43);
						w.writeU32(b.corpseId());
						w.writeU16(b.ageMs());
						w.writeU16(b.eventSeq());
						w.writeF32("corpse_yaw", b.yawRad());
						if (b.stagger() < 0) w.writeBool(b.prone());
						else w.writeU8(b.stagger());
						w.writeU8(b.destroyedMask());
					}
				} else {
					w.writeU8(0x0B);
				}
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
				boolean hasMutilation = m.npcs().stream().anyMatch(e -> e.mutilationMask() != 0);
				boolean hasExt = hasMutilation || m.npcs().stream().anyMatch(e -> e.aiExtFlags() != 0 || e.skinVisualId() != 0);
				boolean hasFall = hasExt || m.npcs().stream().anyMatch(e -> e.fall().isPresent());
				w.writeU8(hasMutilation ? 0x46 : (hasExt ? 0x45 : (hasFall ? 0x44 : 0x0D)));
				encodeRagdollNpcBatch(w, m, hasFall, hasExt, hasMutilation);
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
				w.writeF32("caliber_mm", validateNonNegative("caliber_mm", m.caliberMm()));
				w.writeU8(m.kind().wireTag());
				w.writeVec3f("local_dir", m.localDir());
				w.writeU8(validateTagMax("shell_style", m.shellStyle(), 3));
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
			case IndirectSolution m -> {
				w.writeU8(0x11);
				encodeIndirectSolution(w, m);
			}
			case TacticalMapSnapshot m -> {
				w.writeU8(0x12);
				encodeTacticalMapSnapshot(w, m);
			}
			case ProjectileUpdateBatch m -> {
				w.writeU8(0x13);
				w.writeListU8("updates", m.updates(), Sector0Limits.MAX_GUIDED_UPDATES, (writer, entry) -> {
					writer.writeU32(entry.projectileId());
					writer.writeVec3d("pos", entry.pos());
					writer.writeVec3f("vel", entry.vel());
					writer.writeU8(validateTagMax("flight_phase", entry.flightPhase(), 2));
				});
			}
			case BackblastEvent m -> {
				w.writeU8(0x14);
				w.writeU32(m.vehicleId());
				w.writeVec3d("origin", m.origin());
				w.writeVec3f("dir", m.dir());
				w.writeF32("length_m", m.lengthM());
				w.writeF32("half_angle_deg", m.halfAngleDeg());
				w.writeF32("intensity", m.intensity());
			}
			case SpotFeedback m -> {
				w.writeU8(0x15);
				w.writeBool(m.hit());
				w.writeF32("cooldown_s", validateNonNegative("cooldown_s", m.cooldownS()));
				w.writeOpt(m.targetId(), (writer, id) -> writer.writeU32(id));
				w.writeOpt(m.targetPos(), (writer, pos) -> writer.writeVec3d("target_pos", pos));
			}
			case MapTileChunk m -> {
				w.writeU8(0x16);
				w.writeU32(m.tileX());
				w.writeU32(m.tileZ());
				w.writeU32(m.revision());
				w.writeU8Checked("step_blocks", m.stepBlocks());
				w.writeU8Checked("side_cells", m.sideCells());
				w.writeBytes("zlib_payload", m.zlibPayload(), Sector0Limits.MAX_MAP_TILE_BYTES);
			}
			case UavLauncherState m -> {
				w.writeU8(0x17);
				w.writeU32(m.launcherId());
				w.writeU8Checked("team_id", m.teamId());
				w.writeStrMax("spec_id", m.specId(), Sector0Limits.MAX_ORDNANCE_ID_LEN);
				w.writeVec3d("pos", m.pos());
				w.writeF32("yaw_rad", m.yawRad());
				w.writeU8(validateTagMax("state", m.state(), 4));
				w.writeF32("reload_progress", validateUnitProgress("reload_progress", m.reloadProgress()));
				w.writeU8Checked("reserve_drones", m.reserveDrones());
			}
			case UavSpawn m -> {
				w.writeU8(0x18);
				encodeUavSpawn(w, m);
			}
			case UavStateBatch m -> {
				w.writeU8(0x19);
				encodeUavStateBatch(w, m);
			}
			case UavDespawn m -> {
				w.writeU8(0x1A);
				w.writeU32(m.uavId());
				w.writeU8(validateTagMax("reason", m.reason(), 5));
				w.writeVec3d("pos", m.pos());
				w.writeVec3f("normal", m.normal());
				w.writeOpt(m.hitVehicleId(), (writer, id) -> writer.writeU32(id));
				w.writeBool(m.warheadDetonated());
			}
			case BlastWaveEvent m -> {
				w.writeU8(0x1B);
				w.writeVec3d("origin", m.origin());
				w.writeF32("tnt_eq_kg", validateNonNegative("tnt_eq_kg", m.tntEqKg()));
				w.writeVec3f("dir", m.dir());
				w.writeF32("directivity", validateNonNegative("directivity", m.directivity()));
				w.writeU8(validateTagMax("source_kind", m.sourceKind(), 5));
				w.writeF32("max_radius_m", validateNonNegative("max_radius_m", m.maxRadiusM()));
				w.writeU32(m.emittedTick());
			}
			case GrenadeEvent m -> {
				w.writeU8(0x1C);
				w.writeU32(m.grenadeEntityId());
				w.writeU32(m.throwerEntityId());
				w.writeStrMax("grenade_id", m.grenadeId(), Sector0Limits.MAX_ORDNANCE_ID_LEN);
				w.writeU8(validateTagMax("event_kind", m.eventKind(), 6));
				w.writeVec3d("pos", m.pos());
				w.writeVec3f("vel", m.vel());
				w.writeVec3f("normal", m.normal());
				w.writeF32("remaining_fuze_s", validateNonNegative("remaining_fuze_s", m.remainingFuzeS()));
			}
			case UavDropProjectile m -> {
				w.writeU8(0x1D);
				w.writeU32(m.dropId());
				w.writeU32(m.sourceUavId());
				w.writeStrMax("ordnance_id", m.ordnanceId(), Sector0Limits.MAX_ORDNANCE_ID_LEN);
				w.writeU8(validateTagMax("event_kind", m.eventKind(), 2));
				w.writeVec3d("pos", m.pos());
				w.writeVec3f("vel", m.vel());
				w.writeF32("remaining_fuze_s", validateNonNegative("remaining_fuze_s", m.remainingFuzeS()));
			}
			case FpvLinkTelemetry m -> {
				w.writeU8(0x1E);
				encodeFpvLinkTelemetry(w, m);
			}
			case FuelFirePatchSync m -> {
				w.writeU8(0x1F);
				w.writeListU8("patches", m.patches(), Sector0Limits.MAX_FUEL_FIRE_PATCHES, (writer, p) -> {
					writer.writeU32(p.patchId());
					writer.writeVec3d("pos", p.pos());
					writer.writeF32("radius_m", validateNonNegative("radius_m", p.radiusM()));
					writer.writeF32("remaining_s", validateNonNegative("remaining_s", p.remainingS()));
				});
			}
			case FiberFilamentSync m -> {
				w.writeU8(0x20);
				w.writeU32(m.uavId());
				w.writeBool(m.snapped());
				w.writeF32("total_length_m", validateNonNegative("total_length_m", m.totalLengthM()));
				w.writeListU8("nodes", m.nodes(), Sector0Limits.MAX_FIBER_NODES,
					(writer, node) -> writer.writeVec3f("node", node));
			}
			case RadioUdpSession m -> {
				w.writeU8(0x21);
				w.writeU16Checked("udp_port", m.udpPort());
				w.writeU64(m.sessionToken());
				w.writeU16(validatePositiveU16("sample_rate_hz", m.sampleRateHz()));
				w.writeU8(validatePositiveU8("frame_ms", m.frameMs()));
			}
			case RadioStateSync m -> {
				w.writeU8(0x22);
				encodeRadioStateSync(w, m);
			}
			case RadioSpectrumSnapshot m -> {
				w.writeU8(0x23);
				encodeRadioSpectrumSnapshot(w, m);
			}
			case RadioScanResult m -> {
				w.writeU8(0x24);
				w.writeU8(validateTagMax("target", m.target(), 1));
				w.writeU8(validateTagMax("state", m.state(), 2));
				w.writeU32(validateFreqKhz("current_freq_khz", m.currentFreqKhz()));
			}
			case EwJammerRadioSync m -> {
				w.writeU8(0x25);
				encodeEwJammerRadioSync(w, m);
			}
			case BenchSnapshot m -> {
				w.writeU8(0x27);
				w.writeStrMax("drone_id", m.droneId(), Sector0Limits.MAX_ORDNANCE_ID_LEN);
				w.writeBool(m.batteryInstalled());
				w.writeStrMax("item_id", m.itemId(), Sector0Limits.MAX_ORDNANCE_ID_LEN);
			}
			case PeerUavVisualSync m -> {
				w.writeU8(0x26);
				encodePeerUavVisualSync(w, m);
			}
			case MedicalDetailedState m -> {
				w.writeU8(0x28);
				encodeMedicalDetailedState(w, m);
			}
			case MedicalInspectSnapshot m -> {
				w.writeU8(0x29);
				encodeMedicalInspectSnapshot(w, m);
			}
			case MedicalHoldSync m -> {
				if (m.durationTicks() == 0 || m.elapsedTicks() > m.durationTicks()) {
					throw new Sector0ProtocolException("invalid medical_ticks");
				}
				w.writeU8(0x2D);
				w.writeU32(m.entityId());
				w.writeU32(m.sessionId());
				w.writeU32(m.requestId());
				w.writeU8(validateTagMax("status", m.status(), 2));
				w.writeU8(validateTagMax("target_kind", m.targetKind(), 2));
				w.writeU32(m.targetId());
				w.writeU8(m.zone().wireTag());
				w.writeU16Checked("elapsed_ticks", m.elapsedTicks());
				w.writeU16Checked("duration_ticks", m.durationTicks());
				w.writeU8Checked("steps", m.steps());
				w.writeStrMax("item_id", m.itemId(), Sector0Limits.MAX_MED_ITEM_ID_LEN);
			}
			case MedicalSessionAck m -> {
				w.writeU8(0x2A);
				w.writeU32(m.sessionId());
				w.writeU8(validateTagMax("status", m.status(), 7));
				w.writeU8Checked("required_steps", m.requiredSteps());
				w.writeU8Checked("completed_steps", m.completedSteps());
			}
			case PeerMedicalVisualSync m -> {
				w.writeU8(0x2B);
				w.writeU32(m.entityId());
				w.writeU8(validateTagMax("anim_kind", m.animKind(), 7));
				w.writeStrMax("held_item_id", m.heldItemId(), Sector0Limits.MAX_MED_ITEM_ID_LEN);
				w.writeU8(validateTagMax("target_kind", m.targetKind(), 2));
				w.writeU32(m.targetId());
				for (int d : m.zoneDressings()) {
					w.writeU8Checked("zone_dressing", d);
				}
				w.writeU8(validateTagMax("posture", m.posture(), 2));
				w.writeVec3f("knockdown_impulse", m.knockdownImpulse());
				w.writeU16Checked("event_seq", m.eventSeq());
			}
			case CorpsePostMortemUpdate m -> {
				int hitZone = validateCorpseHitZone(m.hitZone());
				boolean v4 = m.mutilationMask() != 0 || hitZone != Sector0Messages.CORPSE_HIT_ZONE_UNKNOWN;
				w.writeU8(v4 ? 0x48 : 0x2C);
				w.writeU32(m.corpseId());
				w.writeU32(m.ownerEntityId());
				w.writeU8(m.posture().wireTag());
				w.writeU8Checked("destroyed_zones_mask", m.destroyedZonesMask());
				w.writeVec3f("impulse", m.impulse());
				w.writeU16Checked("event_seq", m.eventSeq());
				if (v4) {
					w.writeU16Checked("mutilation_mask", m.mutilationMask());
					w.writeU8(hitZone);
				}
			}
			case WeaponStateSync m -> {
				w.writeU8(0x30);
				w.writeStrMax("weapon_id", m.weaponId(), Sector0Limits.MAX_WEAPON_ID_LEN);
				w.writeU8Checked("chamber_ammo_id", m.chamberAmmoId());
				w.writeStrMax("mag_id", m.magId(), Sector0Limits.MAX_ATTACH_ID_LEN);
				w.writeU8(validateU8Limit("mag_count", m.magCount(), Sector0Limits.MAX_MAG_ROUNDS));
				w.writeU8(validateU8Limit("mag_cap", m.magCap(), Sector0Limits.MAX_MAG_ROUNDS));
				w.writeU8Checked("fire_mode", m.fireMode());
				w.writeU8Checked("tactical_mode", m.tacticalMode());
				w.writeBool(m.boltLockedOpen());
				w.writeU8Checked("heat_q", m.heatQ());
				w.writeU8Checked("reload_state", m.reloadState());
				w.writeU16Checked("reload_remaining_ms", m.reloadRemainingMs());
				encodeEquippedAttachments(w, m.equippedAttachments());
				w.writeU8Checked("reject_reason", m.rejectReason());
			}
			case WeaponShotBroadcast m -> {
				w.writeU8(0x31);
				w.writeU32(m.shooterEntityId());
				w.writeU8Checked("weapon_kind", m.weaponKind());
				w.writeU8Checked("muzzle_kind", m.muzzleKind());
				w.writeU8Checked("ammo_id", m.ammoId());
				w.writeBool(m.suppressed());
				w.writeVec3d("muzzle_world", m.muzzleWorld());
				w.writeVec3f("velocity", m.velocity());
				w.writeU8Checked("enclosure_q", m.enclosureQ());
			}
			case WeaponBulletImpact m -> {
				w.writeU8(0x32);
				w.writeVec3d("pos", m.pos());
				w.writeVec3f("normal", m.normal());
				w.writeU8Checked("material_class", m.materialClass());
				w.writeU8Checked("ammo_id", m.ammoId());
				w.writeBool(m.penetrated());
				w.writeOpt(m.exitPos(), (writer, pt) -> writer.writeVec3d("exit_pos", pt));
				w.writeBool(m.breakBlock());
			}
			case WeaponBulletBounce m -> {
				w.writeU8(0x33);
				w.writeVec3d("pos", m.pos());
				w.writeVec3f("normal", m.normal());
				w.writeVec3f("new_vel", m.newVel());
				w.writeU8Checked("material_class", m.materialClass());
				w.writeU8Checked("ammo_id", m.ammoId());
				w.writeU8Checked("bounce_index", m.bounceIndex());
			}
			case MagPackSessionSync m -> {
				w.writeU8(0x34);
				w.writeBool(m.active());
				w.writeU8Checked("mag_slot", m.magSlot());
				w.writeU8Checked("box_slot", m.boxSlot());
				w.writeStrMax("mag_id", m.magId(), Sector0Limits.MAX_ATTACH_ID_LEN);
				w.writeU8(validateU8Limit("mag_cap", m.magCap(), Sector0Limits.MAX_MAG_ROUNDS));
				w.writeBytesU8("mag_rounds", m.magRounds(), Sector0Limits.MAX_MAG_ROUNDS);
				w.writeU8Checked("box_ammo_id", m.boxAmmoId());
				w.writeU8Checked("box_count", m.boxCount());
				w.writeU8Checked("box_cap", m.boxCap());
				w.writeU8Checked("reject_reason", m.rejectReason());
			}
			case PlayerStanceSync m -> {
				w.writeU8(0x35);
				w.writeU32(m.entityId());
				w.writeU8(validateTagMax("stance", m.stance(), 2));
				w.writeU16Checked("transition_ms", m.transitionMs());
				w.writeBool(m.crawling());
			}
			case PlayerWeaponVisualSync m -> {
				w.writeU8(0x36);
				w.writeU32(m.entityId());
				w.writeStrMax("weapon_id", m.weaponId(), Sector0Limits.MAX_WEAPON_ID_LEN);
				encodeEquippedAttachments(w, m.equippedAttachments());
				w.writeU8Checked("tactical_flags", m.tacticalFlags());
				w.writeU8Checked("obstruction_q", m.obstructionQ());
				w.writeU8Checked("ads_01_q", m.ads01Q());
				w.writeU8Checked("heat_q", m.heatQ());
				w.writeBool(m.boltLockedOpen());
			}
			case WeaponHitFeedback m -> {
				w.writeU8(0x37);
				w.writeU32(m.targetEntityId());
				w.writeU8Checked("body_zone", m.bodyZone());
				w.writeBool(m.penetratedArmor());
				w.writeBool(m.targetDowned());
			}
			case PlayerStaminaSync m -> {
				w.writeU8(0x38);
				w.writeU8Checked("leg_stamina_q", m.legStaminaQ());
				w.writeU8Checked("arm_stamina_q", m.armStaminaQ());
				w.writeU8Checked("jump_fatigue_q", m.jumpFatigueQ());
				w.writeU8Checked("flags", m.flags());
				w.writeU16Checked("jump_cooldown_ms", m.jumpCooldownMs());
				w.writeU16Checked("roll_cooldown_ms", m.rollCooldownMs());
				w.writeU16Checked("landing_slow_ms", m.landingSlowMs());
				w.writeU8Checked("landing_slow_mult_q", m.landingSlowMultQ());
				w.writeU16Checked("total_weight_kg_q", m.totalWeightKgQ());
			}
			case PlayerBodyAnimSync m -> {
				w.writeU8(0x39);
				w.writeU32(m.entityId());
				w.writeU16Checked("locomotion_flags", m.locomotionFlags());
				w.writeU8(validateTagMax("action_kind", m.actionKind(), Sector0Messages.MAX_BODY_ACTION_KIND));
				w.writeU8Checked("action_progress_q", m.actionProgressQ());
				w.writeI8(m.rollDirXQ());
				w.writeI8(m.rollDirZQ());
				w.writeU8Checked("roll_progress_q", m.rollProgressQ());
				w.writeU16Checked("fire_seq", m.fireSeq());
			}
			case PlayerVocalEvent m -> {
				w.writeU8(0x3A);
				w.writeU32(m.entityId());
				w.writeU8(validateTagMax("vocal_kind", m.vocalKind(), Sector0Messages.MAX_VOCAL_KIND));
				w.writeU8Checked("intensity_q", m.intensityQ());
				w.writeVec3d("pos", m.pos());
			}
			case PlayerCombatFlinch m -> {
				w.writeU8(0x3B);
				w.writeU32(m.attackerId());
				w.writeVec3f("dir", m.dir());
				w.writeF32("strength_01", m.strength01());
				w.writeBool(m.cancelAds());
			}
			case PlayerGearSync m -> {
				w.writeU8(0x3C);
				w.writeU32(m.entityId());
				w.writeStr("helmet_id", m.helmetId());
				w.writeU8Checked("helmet_dur_q", m.helmetDurQ());
				w.writeStr("vest_id", m.vestId());
				w.writeU8Checked("vest_dur_q", m.vestDurQ());
				w.writeStr("front_plate_id", m.frontPlateId());
				w.writeU8Checked("front_plate_dur_q", m.frontPlateDurQ());
				w.writeStr("back_plate_id", m.backPlateId());
				w.writeU8Checked("back_plate_dur_q", m.backPlateDurQ());
				w.writeStr("backpack_id", m.backpackId());
				w.writeU8Checked("gear_flags", m.gearFlags());
				int act = m.activeActionKind();
				if (act != Sector0Messages.GEAR_ACTION_NONE && (act < 0 || act > Sector0Messages.MAX_GEAR_ACTION_KIND)) {
					throw new Sector0ProtocolException("invalid active_action_kind: " + act);
				}
				w.writeU8(act);
				w.writeU8Checked("active_action_progress_q", m.activeActionProgressQ());
				w.writeU16Checked("total_gear_kg_q", m.totalGearKgQ());
			}
			case BackpackContentsSync m -> {
				w.writeU8(0x3D);
				w.writeStr("backpack_id", m.backpackId());
				if (m.capacity() < 0 || m.capacity() > Sector0Messages.MAX_BACKPACK_SLOTS) {
					throw new Sector0ProtocolException("invalid capacity: " + m.capacity());
				}
				if (m.slots().size() > Sector0Messages.MAX_BACKPACK_SLOTS) {
					throw new Sector0ProtocolException("slots limit exceeded: " + m.slots().size());
				}
				w.writeU8(m.capacity());
				w.writeBool(m.open());
				w.writeU16Checked("total_weight_kg_q", m.totalWeightKgQ());
				w.writeU8(m.slots().size());
				for (BackpackSlotEntry s : m.slots()) {
					if (s.slotIndex() < 0 || s.slotIndex() >= Sector0Messages.MAX_BACKPACK_SLOTS) {
						throw new Sector0ProtocolException("invalid slot_index: " + s.slotIndex());
					}
					w.writeU8(s.slotIndex());
					w.writeStr("item_id", s.itemId());
					w.writeStr("display_name", s.displayName());
					w.writeU16Checked("count", s.count());
					w.writeU8Checked("durability_q", s.durabilityQ());
				}
			}
			case ArmorImpactEvent m -> {
				w.writeU8(0x3E);
				w.writeU32(m.targetEntityId());
				w.writeU8(validateTagMax("body_zone", m.bodyZone(), 6));
				w.writeU8(validateTagMax("outcome", m.outcome(), Sector0Messages.MAX_ARMOR_IMPACT_OUTCOME));
				w.writeU8(validateTagMax("material", m.material(), Sector0Messages.MAX_ARMOR_MATERIAL_TAG));
				w.writeVec3d("pos", m.pos());
				w.writeVec3f("normal", m.normal());
			}
		}
		return w.finish();
	}

	private static Sector0Messages.CorpseBinding checkedBinding(Sector0Messages.CorpseBinding b)
			throws Sector0ProtocolException {
		if (b.corpseId() == 0 || b.ageMs() < 0 || b.ageMs() > 60000
				|| b.stagger() < -1 || b.stagger() > Sector0Messages.MAX_STAGGER_VARIANT || (b.stagger() >= 0 && b.prone())
				|| b.eventSeq() < 0 || b.eventSeq() > 65535 || b.destroyedMask() < 0 || b.destroyedMask() > 255
				|| b.mutilationMask() < 0 || b.mutilationMask() > 65535) {
			throw new Sector0ProtocolException("invalid corpse_binding");
		}
		return b;
	}

	private static int validateCorpseHitZone(int hitZone) throws Sector0ProtocolException {
		if ((hitZone >= 0 && hitZone <= 6) || hitZone == Sector0Messages.CORPSE_HIT_ZONE_UNKNOWN) {
			return hitZone;
		}
		throw new Sector0ProtocolException("invalid tag for hit_zone: " + hitZone);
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
				r.readF32("rcws_pitch_rad"),
				r.readU8()
			);
			case 0x02 -> new VehicleDespawn(r.readU32());
			case 0x03 -> decodeVehicleState(r);
			case 0x04 -> new ProjectileSpawn(
				r.readU32(),
				r.readU32(),
				r.readStr("shell_id"),
				r.readVec3d("origin"),
				r.readVec3f("velocity"),
				r.readF32("caliber_mm"),
				validateNonNegative("drag_coeff", r.readF32("drag_coeff")),
				validateNonNegative("motor_burn_s", r.readF32("motor_burn_s")),
				validateNonNegative("motor_accel_mps2", r.readF32("motor_accel_mps2")),
				validateTagMax("guidance_mode", r.readU8(), 2),
				r.readStrMax("projectile_model_id", Sector0Limits.MAX_ORDNANCE_ID_LEN),
				validatePositive("render_scale", r.readF32("render_scale"))
			);
			case 0x05 -> new ProjectileImpact(
				r.readU32(),
				r.readVec3d("pos"),
				r.readVec3f("normal"),
				ImpactKind.fromWire(r.readU8()),
				r.readOpt("hit_vehicle_id", Reader::readU32),
				r.readVec3f("in_dir"),
				validateNonNegative("caliber_mm", r.readF32("caliber_mm")),
				validateNonNegative("tnt_eq_kg", r.readF32("tnt_eq_kg"))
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
			case 0x08 -> readCloud(r);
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
			case 0x41 -> new PlayerImpactCue(r.readU32(), r.readU32(), r.readU16(), BodyZone.fromWire(r.readU8()), r.readU8());
			case 0x40 -> new PlayerFallCue(r.readU32(), BodyZone.fromWire(r.readU8()), r.readU8(),
				r.readU8(), r.readU8(), r.readBool("upright"));
			case 0x0B, 0x42, 0x43, 0x47 -> {
				Optional<Sector0Messages.CorpseBinding> binding = Optional.empty();
				if (disc != 0x0B) {
					int corpseId = r.readU32(), age = r.readU16(), seq = r.readU16();
					float yaw = r.readF32("corpse_yaw");
					boolean prone;
					int stagger;
					int destroyedMask;
					int mutilationMask;
					if (disc == 0x47) {
						prone = r.readBool("corpse_prone");
						int code = r.readU8();
						if (code > Sector0Messages.MAX_STAGGER_VARIANT + 1) {
							throw new Sector0ProtocolException("invalid corpse_binding");
						}
						stagger = code - 1;
						destroyedMask = r.readU8();
						mutilationMask = r.readU16();
					} else {
						prone = disc == 0x42 && r.readBool("corpse_prone");
						stagger = disc == 0x43 ? r.readU8() : -1;
						destroyedMask = r.readU8();
						mutilationMask = 0;
					}
					binding = Optional.of(checkedBinding(new Sector0Messages.CorpseBinding(
						corpseId, age, seq, yaw, prone, destroyedMask, stagger, mutilationMask)));
				}
				yield new CorpseRagdoll(
					r.readU32(), r.readVec3d("pos"), r.readVec3f("impulse"),
					DismembermentKind.fromWire(r.readU8()),
					r.readOpt("destroyed_zone", reader -> BodyZone.fromWire(reader.readU8())),
					r.readBool("spawn_blood_pool"), binding);
			}
			case 0x0C -> new SeatOccupancy(
				r.readU32(),
				r.readList("occupants", MAX_SEAT_OCCUPANTS, reader -> new SeatOccupantEntry(
					reader.readStr("seat_id"),
					reader.readU32()
				))
			);
			case 0x0D, 0x44, 0x45, 0x46 -> decodeRagdollNpcBatch(r, disc != 0x0D, disc == 0x45 || disc == 0x46, disc == 0x46);
			case 0x0E -> new RagdollNpcDespawn(r.readU32());
			case 0x0F -> new VehicleHitDecal(
				r.readU32(),
				r.readStr("parent_bone"),
				r.readVec3f("local_pos"),
				r.readVec3f("local_normal"),
				validateNonNegative("caliber_mm", r.readF32("caliber_mm")),
				ImpactKind.fromWire(r.readU8()),
				r.readVec3f("local_dir"),
				validateTagMax("shell_style", r.readU8(), 3)
			);
			case 0x10 -> decodeVehicleCue(r);
			case 0x11 -> decodeIndirectSolution(r);
			case 0x12 -> decodeTacticalMapSnapshot(r);
			case 0x13 -> new ProjectileUpdateBatch(r.readListU8(
				"updates",
				Sector0Limits.MAX_GUIDED_UPDATES,
				reader -> new ProjectileUpdateEntry(
					reader.readU32(),
					reader.readVec3d("pos"),
					reader.readVec3f("vel"),
					validateTagMax("flight_phase", reader.readU8(), 2)
				)
			));
			case 0x14 -> new BackblastEvent(
				r.readU32(),
				r.readVec3d("origin"),
				r.readVec3f("dir"),
				r.readF32("length_m"),
				r.readF32("half_angle_deg"),
				r.readF32("intensity")
			);
			case 0x15 -> new SpotFeedback(
				r.readBool("hit"),
				validateNonNegative("cooldown_s", r.readF32("cooldown_s")),
				r.readOpt("target_id", Reader::readU32),
				r.readOpt("target_pos", reader -> reader.readVec3d("target_pos"))
			);
			case 0x16 -> new MapTileChunk(
				r.readU32(),
				r.readU32(),
				r.readU32(),
				r.readU8(),
				r.readU8(),
				r.readBytes("zlib_payload", Sector0Limits.MAX_MAP_TILE_BYTES)
			);
			case 0x17 -> new UavLauncherState(
				r.readU32(),
				r.readU8(),
				r.readStrMax("spec_id", Sector0Limits.MAX_ORDNANCE_ID_LEN),
				r.readVec3d("pos"),
				r.readF32("yaw_rad"),
				validateTagMax("state", r.readU8(), 4),
				validateUnitProgress("reload_progress", r.readF32("reload_progress")),
				r.readU8()
			);
			case 0x18 -> decodeUavSpawn(r);
			case 0x19 -> decodeUavStateBatch(r);
			case 0x1A -> new UavDespawn(
				r.readU32(),
				validateTagMax("reason", r.readU8(), 5),
				r.readVec3d("pos"),
				r.readVec3f("normal"),
				r.readOpt("hit_vehicle_id", Reader::readU32),
				r.readBool("warhead_detonated")
			);
			case 0x1B -> new BlastWaveEvent(
				r.readVec3d("origin"),
				validateNonNegative("tnt_eq_kg", r.readF32("tnt_eq_kg")),
				r.readVec3f("dir"),
				validateNonNegative("directivity", r.readF32("directivity")),
				validateTagMax("source_kind", r.readU8(), 5),
				validateNonNegative("max_radius_m", r.readF32("max_radius_m")),
				r.readU32()
			);
			case 0x1C -> new GrenadeEvent(
				r.readU32(),
				r.readU32(),
				r.readStrMax("grenade_id", Sector0Limits.MAX_ORDNANCE_ID_LEN),
				validateTagMax("event_kind", r.readU8(), 6),
				r.readVec3d("pos"),
				r.readVec3f("vel"),
				r.readVec3f("normal"),
				validateNonNegative("remaining_fuze_s", r.readF32("remaining_fuze_s"))
			);
			case 0x1D -> new UavDropProjectile(
				r.readU32(),
				r.readU32(),
				r.readStrMax("ordnance_id", Sector0Limits.MAX_ORDNANCE_ID_LEN),
				validateTagMax("event_kind", r.readU8(), 2),
				r.readVec3d("pos"),
				r.readVec3f("vel"),
				validateNonNegative("remaining_fuze_s", r.readF32("remaining_fuze_s"))
			);
			case 0x1E -> decodeFpvLinkTelemetry(r);
			case 0x1F -> new FuelFirePatchSync(r.readListU8(
				"patches",
				Sector0Limits.MAX_FUEL_FIRE_PATCHES,
				reader -> new FuelFirePatchEntry(
					reader.readU32(),
					reader.readVec3d("pos"),
					validateNonNegative("radius_m", reader.readF32("radius_m")),
					validateNonNegative("remaining_s", reader.readF32("remaining_s"))
				)
			));
			case 0x20 -> new FiberFilamentSync(
				r.readU32(),
				r.readBool("snapped"),
				validateNonNegative("total_length_m", r.readF32("total_length_m")),
				r.readListU8("nodes", Sector0Limits.MAX_FIBER_NODES, reader -> reader.readVec3f("node"))
			);
			case 0x21 -> new RadioUdpSession(
				r.readU16(),
				r.readU64(),
				validatePositiveU16("sample_rate_hz", r.readU16()),
				validatePositiveU8("frame_ms", r.readU8())
			);
			case 0x22 -> decodeRadioStateSync(r);
			case 0x23 -> decodeRadioSpectrumSnapshot(r);
			case 0x24 -> new RadioScanResult(
				validateTagMax("target", r.readU8(), 1),
				validateTagMax("state", r.readU8(), 2),
				validateFreqKhz("current_freq_khz", r.readU32())
			);
			case 0x25 -> decodeEwJammerRadioSync(r);
			case 0x26 -> decodePeerUavVisualSync(r);
			case 0x27 -> new BenchSnapshot(
				r.readStrMax("drone_id", Sector0Limits.MAX_ORDNANCE_ID_LEN),
				r.readBool("battery_installed"),
				r.readStrMax("item_id", Sector0Limits.MAX_ORDNANCE_ID_LEN));
			case 0x28 -> decodeMedicalDetailedState(r);
			case 0x29 -> decodeMedicalInspectSnapshot(r);
			case 0x2D -> {
				MedicalHoldSync m = new MedicalHoldSync(r.readU32(), r.readU32(), r.readU32(),
					validateTagMax("status", r.readU8(), 2), validateTagMax("target_kind", r.readU8(), 2),
					r.readU32(), BodyZone.fromWire(r.readU8()), r.readU16(), r.readU16(), r.readU8(),
					r.readStrMax("item_id", Sector0Limits.MAX_MED_ITEM_ID_LEN));
				if (m.durationTicks() == 0 || m.elapsedTicks() > m.durationTicks()) {
					throw new Sector0ProtocolException("invalid medical_ticks");
				}
				yield m;
			}
			case 0x2A -> new MedicalSessionAck(
				r.readU32(),
				validateTagMax("status", r.readU8(), 7),
				r.readU8(),
				r.readU8()
			);
			case 0x2B -> decodePeerMedicalVisualSync(r);
			case 0x2C, 0x48 -> new CorpsePostMortemUpdate(
				r.readU32(),
				r.readU32(),
				NpcPosture.fromWire(r.readU8()),
				r.readU8(),
				r.readVec3f("impulse"),
				r.readU16(),
				disc == 0x48 ? r.readU16() : 0,
				disc == 0x48 ? validateCorpseHitZone(r.readU8()) : Sector0Messages.CORPSE_HIT_ZONE_UNKNOWN
			);
			case 0x30 -> new WeaponStateSync(
				r.readStrMax("weapon_id", Sector0Limits.MAX_WEAPON_ID_LEN),
				r.readU8(),
				r.readStrMax("mag_id", Sector0Limits.MAX_ATTACH_ID_LEN),
				validateU8Limit("mag_count", r.readU8(), Sector0Limits.MAX_MAG_ROUNDS),
				validateU8Limit("mag_cap", r.readU8(), Sector0Limits.MAX_MAG_ROUNDS),
				r.readU8(),
				r.readU8(),
				r.readBool("bolt_locked_open"),
				r.readU8(),
				r.readU8(),
				r.readU16(),
				decodeEquippedAttachments(r),
				r.readU8()
			);
			case 0x31 -> new WeaponShotBroadcast(
				r.readU32(),
				r.readU8(),
				r.readU8(),
				r.readU8(),
				r.readBool("suppressed"),
				r.readVec3d("muzzle_world"),
				r.readVec3f("velocity"),
				r.readU8()
			);
			case 0x32 -> new WeaponBulletImpact(
				r.readVec3d("pos"),
				r.readVec3f("normal"),
				r.readU8(),
				r.readU8(),
				r.readBool("penetrated"),
				r.readOpt("exit_pos", reader -> reader.readVec3d("exit_pos")),
				r.readBool("break_block")
			);
			case 0x33 -> new WeaponBulletBounce(
				r.readVec3d("pos"),
				r.readVec3f("normal"),
				r.readVec3f("new_vel"),
				r.readU8(),
				r.readU8(),
				r.readU8()
			);
			case 0x34 -> new MagPackSessionSync(
				r.readBool("active"),
				r.readU8(),
				r.readU8(),
				r.readStrMax("mag_id", Sector0Limits.MAX_ATTACH_ID_LEN),
				validateU8Limit("mag_cap", r.readU8(), Sector0Limits.MAX_MAG_ROUNDS),
				r.readBytesU8("mag_rounds", Sector0Limits.MAX_MAG_ROUNDS),
				r.readU8(),
				r.readU8(),
				r.readU8(),
				r.readU8()
			);
			case 0x35 -> new PlayerStanceSync(
				r.readU32(),
				validateTagMax("stance", r.readU8(), 2),
				r.readU16(),
				r.readBool("crawling")
			);
			case 0x36 -> new PlayerWeaponVisualSync(
				r.readU32(),
				r.readStrMax("weapon_id", Sector0Limits.MAX_WEAPON_ID_LEN),
				decodeEquippedAttachments(r),
				r.readU8(),
				r.readU8(),
				r.readU8(),
				r.readU8(),
				r.readBool("bolt_locked_open")
			);
			case 0x37 -> new WeaponHitFeedback(
				r.readU32(),
				r.readU8(),
				r.readBool("penetrated_armor"),
				r.readBool("target_downed")
			);
			case 0x38 -> new PlayerStaminaSync(
				r.readU8(),
				r.readU8(),
				r.readU8(),
				r.readU8(),
				r.readU16(),
				r.readU16(),
				r.readU16(),
				r.readU8(),
				r.readU16()
			);
			case 0x39 -> new PlayerBodyAnimSync(
				r.readU32(),
				r.readU16(),
				validateTagMax("action_kind", r.readU8(), Sector0Messages.MAX_BODY_ACTION_KIND),
				r.readU8(),
				r.readI8(),
				r.readI8(),
				r.readU8(),
				r.readU16()
			);
			case 0x3A -> new PlayerVocalEvent(
				r.readU32(),
				validateTagMax("vocal_kind", r.readU8(), Sector0Messages.MAX_VOCAL_KIND),
				r.readU8(),
				r.readVec3d("pos")
			);
			case 0x3B -> new PlayerCombatFlinch(
				r.readU32(),
				r.readVec3f("dir"),
				r.readF32("strength_01"),
				r.readBool("cancel_ads")
			);
			case 0x3C -> decodePlayerGearSync(r);
			case 0x3D -> decodeBackpackContentsSync(r);
			case 0x3E -> new ArmorImpactEvent(
				r.readU32(),
				validateTagMax("body_zone", r.readU8(), 6),
				validateTagMax("outcome", r.readU8(), Sector0Messages.MAX_ARMOR_IMPACT_OUTCOME),
				validateTagMax("material", r.readU8(), Sector0Messages.MAX_ARMOR_MATERIAL_TAG),
				r.readVec3d("pos"),
				r.readVec3f("normal")
			);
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
		w.writeU16Checked("ext_flags", m.extFlags());
		w.writeF32("deploy_progress", validateUnitProgress("deploy_progress", m.deployProgress()));
		w.writeF32("steer_angle_rad", m.steerAngleRad());
		w.writeF32("pod_reload_progress", validateUnitProgress("pod_reload_progress", m.podReloadProgress()));
		w.writeU8Checked("active_charge_index", m.activeChargeIndex());
		w.writeU8Checked("remaining_salvo_rounds", m.remainingSalvoRounds());
		w.writeU64(m.rocketTubeMask());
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
			r.readU64(),
			r.readU16(),
			validateUnitProgress("deploy_progress", r.readF32("deploy_progress")),
			r.readF32("steer_angle_rad"),
			validateUnitProgress("pod_reload_progress", r.readF32("pod_reload_progress")),
			r.readU8(),
			r.readU8(),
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

	private static PlayerGearSync decodePlayerGearSync(Reader r) throws Sector0ProtocolException {
		int entityId = r.readU32();
		String helmetId = r.readStr("helmet_id");
		int helmetDurQ = r.readU8();
		String vestId = r.readStr("vest_id");
		int vestDurQ = r.readU8();
		String frontPlateId = r.readStr("front_plate_id");
		int frontPlateDurQ = r.readU8();
		String backPlateId = r.readStr("back_plate_id");
		int backPlateDurQ = r.readU8();
		String backpackId = r.readStr("backpack_id");
		int gearFlags = r.readU8();
		int act = r.readU8();
		if (act != Sector0Messages.GEAR_ACTION_NONE && act > Sector0Messages.MAX_GEAR_ACTION_KIND) {
			throw new Sector0ProtocolException("invalid active_action_kind: " + act);
		}
		int actProgQ = r.readU8();
		int totalKgQ = r.readU16();
		return new PlayerGearSync(
			entityId, helmetId, helmetDurQ, vestId, vestDurQ,
			frontPlateId, frontPlateDurQ, backPlateId, backPlateDurQ,
			backpackId, gearFlags, act, actProgQ, totalKgQ
		);
	}

	private static BackpackContentsSync decodeBackpackContentsSync(Reader r) throws Sector0ProtocolException {
		String backpackId = r.readStr("backpack_id");
		int capacity = r.readU8();
		if (capacity > Sector0Messages.MAX_BACKPACK_SLOTS) {
			throw new Sector0ProtocolException("capacity limit exceeded: " + capacity);
		}
		boolean open = r.readBool("open");
		int totalWeightKgQ = r.readU16();
		int count = r.readU8();
		if (count > Sector0Messages.MAX_BACKPACK_SLOTS) {
			throw new Sector0ProtocolException("slots limit exceeded: " + count);
		}
		List<BackpackSlotEntry> slots = new ArrayList<>(count);
		for (int i = 0; i < count; i++) {
			int slotIdx = r.readU8();
			if (slotIdx >= Sector0Messages.MAX_BACKPACK_SLOTS) {
				throw new Sector0ProtocolException("invalid slot_index: " + slotIdx);
			}
			slots.add(new BackpackSlotEntry(
				slotIdx,
				r.readStr("item_id"),
				r.readStr("display_name"),
				r.readU16(),
				r.readU8()
			));
		}
		return new BackpackContentsSync(backpackId, capacity, open, totalWeightKgQ, slots);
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

	private static void encodeRagdollNpcBatch(Writer w, RagdollNpcBatch m, boolean hasFall, boolean hasExt, boolean hasMutilation) throws Sector0ProtocolException {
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
			w.writeF32("anim_progress", validateUnitProgress("anim_progress", e.animProgress()));
			w.writeU8Checked("destroyed_zones_mask", e.destroyedZonesMask());
			w.writeVec3f("impulse", e.impulse());
			w.writeU16Checked("event_seq", e.eventSeq());
			w.writeU8(validateTagMax("helmet_visual_id", e.helmetVisualId(), Sector0Messages.MAX_NPC_HELMET_VISUAL));
			w.writeU8(validateTagMax("vest_visual_id", e.vestVisualId(), Sector0Messages.MAX_NPC_VEST_VISUAL));
			w.writeU8(validateTagMax("weapon_visual_id", e.weaponVisualId(), Sector0Messages.MAX_NPC_WEAPON_VISUAL));
			w.writeU8Checked("ai_flags", e.aiFlags());
			if (hasFall) {
				var f = e.fall().orElse(new Sector0Messages.NpcFall(0, 0, -1));
				if (e.fall().isPresent() && (f.generation() == 0 || f.stagger() < -1 || f.stagger() > Sector0Messages.MAX_STAGGER_VARIANT)) {
					throw new Sector0ProtocolException("invalid npc_fall");
				}
				w.writeU16Checked("generation", f.generation());
				w.writeU16Checked("age_ms", f.ageMs());
				w.writeU8(f.stagger() + 1);
			}
			if (hasExt) {
				w.writeU8Checked("ai_ext_flags", e.aiExtFlags());
				w.writeU8(validateTagMax("skin_visual_id", e.skinVisualId(), Sector0Messages.MAX_NPC_SKIN_VISUAL));
			}
			if (hasMutilation) {
				w.writeU16Checked("mutilation_mask", e.mutilationMask());
			}
		}
	}

	private static Optional<Sector0Messages.NpcFall> readNpcFall(Reader r) throws Sector0ProtocolException {
		int generation = r.readU16(), age = r.readU16(), code = r.readU8();
		if (code > Sector0Messages.MAX_STAGGER_VARIANT + 1 || (generation == 0 && (age != 0 || code != 0))) {
			throw new Sector0ProtocolException("invalid npc_fall");
		}
		return generation == 0 ? Optional.empty()
			: Optional.of(new Sector0Messages.NpcFall(generation, age, code - 1));
	}

	private static RagdollNpcBatch decodeRagdollNpcBatch(Reader r, boolean hasFall, boolean hasExt, boolean hasMutilation) throws Sector0ProtocolException {
		int count = r.readU8();
		if (count > MAX_RAGDOLL_NPCS) {
			throw new Sector0ProtocolException(
				"limit exceeded for npcs: " + count + " > " + MAX_RAGDOLL_NPCS
			);
		}
		List<RagdollNpcEntry> npcs = new ArrayList<>(count);
		for (int i = 0; i < count; i++) {
			int npcId = r.readU32();
			double[] pos = r.readVec3d("pos");
			float[] vel = r.readVec3f("vel");
			float yawRad = r.readF32("yaw_rad");
			NpcPosture posture = NpcPosture.fromWire(r.readU8());
			float leanDirRad = r.readF32("lean_dir_rad");
			float animProgress = validateUnitProgress("anim_progress", r.readF32("anim_progress"));
			int destroyedZonesMask = r.readU8();
			float[] impulse = r.readVec3f("impulse");
			int eventSeq = r.readU16();
			int helmetVisualId = validateTagMax("helmet_visual_id", r.readU8(), Sector0Messages.MAX_NPC_HELMET_VISUAL);
			int vestVisualId = validateTagMax("vest_visual_id", r.readU8(), Sector0Messages.MAX_NPC_VEST_VISUAL);
			int weaponVisualId = validateTagMax("weapon_visual_id", r.readU8(), Sector0Messages.MAX_NPC_WEAPON_VISUAL);
			int aiFlags = r.readU8();
			Optional<Sector0Messages.NpcFall> fall = hasFall ? readNpcFall(r) : Optional.empty();
			int aiExtFlags = hasExt ? r.readU8() : 0;
			int skinVisualId = hasExt
				? validateTagMax("skin_visual_id", r.readU8(), Sector0Messages.MAX_NPC_SKIN_VISUAL)
				: 0;
			int mutilationMask = hasMutilation ? r.readU16() : 0;
			npcs.add(new RagdollNpcEntry(
				npcId, pos, vel, yawRad, posture, leanDirRad, animProgress,
				destroyedZonesMask, impulse, eventSeq,
				helmetVisualId, vestVisualId, weaponVisualId, aiFlags,
				fall, aiExtFlags, skinVisualId, mutilationMask
			));
		}
		return new RagdollNpcBatch(npcs);
	}

	private static IndirectAimRequest decodeIndirectAimRequest(Reader r) throws Sector0ProtocolException {
		int vehicleId = r.readU32();
		int mode = validateTagMax("mode", r.readU8(), 4);
		int arc = validateTagMax("arc", r.readU8(), 1);
		int chargeIndex = validateChargeIndex(r.readU8());
		int mrsiRounds = r.readU8();
		if (mrsiRounds > Sector0Limits.MAX_MRSI_ROUNDS) {
			throw new Sector0ProtocolException(
				"limit exceeded for mrsi_rounds: " + mrsiRounds + " > " + Sector0Limits.MAX_MRSI_ROUNDS
			);
		}
		int salvoCount = r.readU8();
		float zoneRadiusM = validateNonNegative("zone_radius_m", r.readF32("zone_radius_m"));
		double[] targetA = r.readVec3d("target_a");
		Optional<double[]> targetB = r.readOpt("target_b", reader -> reader.readVec3d("target_b"));
		List<double[]> extraTargets = r.readListU8(
			"extra_targets",
			Sector0Limits.MAX_EXTRA_TARGETS,
			reader -> reader.readVec3d("extra_target")
		);
		return new IndirectAimRequest(
			vehicleId, mode, arc, chargeIndex, mrsiRounds, salvoCount,
			zoneRadiusM, targetA, targetB, extraTargets
		);
	}

	private static void encodeIndirectSolution(Writer w, IndirectSolution m) throws Sector0ProtocolException {
		w.writeU32(m.vehicleId());
		w.writeBool(m.feasible());
		w.writeU8(validateTagMax("reject_reason", m.rejectReason(), 7));
		w.writeU8Checked("resolved_charge", m.resolvedCharge());
		w.writeF32("target_yaw_rad", m.targetYawRad());
		w.writeF32("target_pitch_rad", m.targetPitchRad());
		w.writeF32("flight_time_s", m.flightTimeS());
		w.writeF32("apex_y", m.apexY());
		w.writeF32("disp_long_m", m.dispLongM());
		w.writeF32("disp_lat_m", m.dispLatM());
		w.writeF32("aim_bloom", m.aimBloom());
		w.writeOpt(m.obstacleHit(), (writer, pt) -> writer.writeVec3d("obstacle_hit", pt));
		w.writeListU8("mrsi_schedule", m.mrsiSchedule(), Sector0Limits.MAX_MRSI_ROUNDS, (writer, entry) -> {
			writer.writeU8Checked("charge_idx", entry.chargeIdx());
			writer.writeF32("pitch_rad", entry.pitchRad());
			writer.writeF32("fire_delay_s", entry.fireDelayS());
			writer.writeF32("flight_time_s", entry.flightTimeS());
		});
		w.writeF32("salvo_first_impact_s", m.salvoFirstImpactS());
		w.writeF32("salvo_last_impact_s", m.salvoLastImpactS());
	}

	private static IndirectSolution decodeIndirectSolution(Reader r) throws Sector0ProtocolException {
		return new IndirectSolution(
			r.readU32(),
			r.readBool("feasible"),
			validateTagMax("reject_reason", r.readU8(), 7),
			r.readU8(),
			r.readF32("target_yaw_rad"),
			r.readF32("target_pitch_rad"),
			r.readF32("flight_time_s"),
			r.readF32("apex_y"),
			r.readF32("disp_long_m"),
			r.readF32("disp_lat_m"),
			r.readF32("aim_bloom"),
			r.readOpt("obstacle_hit", reader -> reader.readVec3d("obstacle_hit")),
			r.readListU8("mrsi_schedule", Sector0Limits.MAX_MRSI_ROUNDS, reader -> new MrsiRoundPlan(
				reader.readU8(),
				reader.readF32("pitch_rad"),
				reader.readF32("fire_delay_s"),
				reader.readF32("flight_time_s")
			)),
			r.readF32("salvo_first_impact_s"),
			r.readF32("salvo_last_impact_s")
		);
	}

	private static void encodeTacticalMapSnapshot(Writer w, TacticalMapSnapshot m) throws Sector0ProtocolException {
		w.writeU32(m.serverTick());
		w.writeListU8("blips", m.blips(), Sector0Limits.MAX_MAP_BLIPS, (writer, b) -> {
			writer.writeU32(b.id());
			writer.writeU8Checked("team", b.team());
			writer.writeU8Checked("unit_kind", b.unitKind());
			writer.writeVec3d("pos", b.pos());
			writer.writeF32("yaw_rad", b.yawRad());
			writer.writeF32("remaining_s", b.remainingS());
		});
		w.writeListU8("laser_spots", m.laserSpots(), Sector0Limits.MAX_LASER_SPOTS, (writer, s) -> {
			writer.writeU32(s.spotterId());
			writer.writeVec3d("pos", s.pos());
			writer.writeF32("remaining_s", s.remainingS());
		});
	}

	private static TacticalMapSnapshot decodeTacticalMapSnapshot(Reader r) throws Sector0ProtocolException {
		return new TacticalMapSnapshot(
			r.readU32(),
			r.readListU8("blips", Sector0Limits.MAX_MAP_BLIPS, reader -> new MapBlip(
				reader.readU32(),
				reader.readU8(),
				reader.readU8(),
				reader.readVec3d("pos"),
				reader.readF32("yaw_rad"),
				reader.readF32("remaining_s")
			)),
			r.readListU8("laser_spots", Sector0Limits.MAX_LASER_SPOTS, reader -> new LaserSpotBlip(
				reader.readU32(),
				reader.readVec3d("pos"),
				reader.readF32("remaining_s")
			))
		);
	}

	private static float validateRangeF32(String field, float v, float min, float max)
		throws Sector0ProtocolException {
		if (!Float.isFinite(v)) {
			throw new Sector0ProtocolException("non-finite float in " + field);
		}
		if (v < min || v > max) {
			throw new Sector0ProtocolException("out of range " + field + ": " + v);
		}
		return v;
	}

	private static float validateUnitProgress(String field, float v) throws Sector0ProtocolException {
		return validateRangeF32(field, v, 0.0f, 1.0f);
	}

	private static float validateNonNegative(String field, float v) throws Sector0ProtocolException {
		if (!Float.isFinite(v)) {
			throw new Sector0ProtocolException("non-finite float in " + field);
		}
		if (v < 0.0f) {
			throw new Sector0ProtocolException("out of range " + field + ": " + v);
		}
		return v;
	}

	private static float validatePositive(String field, float v) throws Sector0ProtocolException {
		if (!Float.isFinite(v)) {
			throw new Sector0ProtocolException("non-finite float in " + field);
		}
		if (v <= 0.0f) {
			throw new Sector0ProtocolException("out of range " + field + ": " + v);
		}
		return v;
	}

	private static int validateTagMax(String field, int value, int max) throws Sector0ProtocolException {
		if (value < 0 || value > max) {
			throw new Sector0ProtocolException("invalid tag for " + field + ": " + value);
		}
		return value;
	}

	private static int validateU8Limit(String field, int value, int max) throws Sector0ProtocolException {
		if (value < 0 || value > max) {
			throw new Sector0ProtocolException("limit exceeded for " + field + ": " + value + " > " + max);
		}
		return value;
	}

	private static void encodeEquippedAttachments(Writer w, List<String> attachments) throws Sector0ProtocolException {
		if (attachments.size() != 5) {
			throw new Sector0ProtocolException("equipped_attachments must have length 5");
		}
		for (String att : attachments) {
			w.writeStrMax("equipped_attachment", att, Sector0Limits.MAX_ATTACH_ID_LEN);
		}
	}

	private static List<String> decodeEquippedAttachments(Reader r) throws Sector0ProtocolException {
		List<String> out = new ArrayList<>(5);
		for (int i = 0; i < 5; i++) {
			out.add(r.readStrMax("equipped_attachment", Sector0Limits.MAX_ATTACH_ID_LEN));
		}
		return out;
	}

	private static int validateChargeIndex(int value) throws Sector0ProtocolException {
		if ((value >= 0 && value <= 7) || value == 0xFF) {
			return value;
		}
		throw new Sector0ProtocolException("invalid tag for charge_index: " + value);
	}

	private static int validateFreqKhz(String field, int value) throws Sector0ProtocolException {
		if (value < Sector0Limits.RADIO_FREQ_MIN_KHZ || value > Sector0Limits.RADIO_FREQ_MAX_KHZ) {
			throw new Sector0ProtocolException("out of range " + field + ": " + value);
		}
		return value;
	}

	private static int validateU16Max(String field, int value, int max) throws Sector0ProtocolException {
		if (value < 0 || value > max) {
			throw new Sector0ProtocolException("out of range " + field + ": " + value);
		}
		return value;
	}

	private static int validatePositiveU16(String field, int value) throws Sector0ProtocolException {
		if (value <= 0 || value > 0xFFFF) {
			throw new Sector0ProtocolException("out of range " + field + ": " + value);
		}
		return value;
	}

	private static int validatePositiveU8(String field, int value) throws Sector0ProtocolException {
		if (value <= 0 || value > 0xFF) {
			throw new Sector0ProtocolException("out of range " + field + ": " + value);
		}
		return value;
	}

	private static float validateBatteryRatio(String field, float v) throws Sector0ProtocolException {
		if (!Float.isFinite(v)) {
			throw new Sector0ProtocolException("non-finite float in " + field);
		}
		if (v > 1.0f) {
			throw new Sector0ProtocolException("out of range " + field + ": " + v);
		}
		return v;
	}

	private static void encodeRadioStateSync(Writer w, RadioStateSync m) throws Sector0ProtocolException {
		w.writeBool(m.handheldPresent());
		w.writeBool(m.handheldPower());
		w.writeU32(validateFreqKhz("handheld_freq_khz", m.handheldFreqKhz()));
		w.writeF32("handheld_vol", validateUnitProgress("handheld_vol", m.handheldVol()));
		w.writeBool(m.handheldSquelch());
		w.writeBool(m.handheldTx());
		w.writeBool(m.handheldScanning());
		w.writeListU8("nearby_vehicle_radios", m.nearbyVehicleRadios(), Sector0Limits.MAX_NEARBY_VEHICLE_RADIOS, (writer, vr) -> {
			writer.writeU32(vr.vehicleId());
			writer.writeBool(vr.powerOn());
			writer.writeU32(validateFreqKhz("freq_khz", vr.freqKhz()));
			writer.writeF32("vol_01", validateUnitProgress("vol_01", vr.vol01()));
			writer.writeBool(vr.scanning());
		});
		w.writeListU8("active_peers_tx", m.activePeersTx(), Sector0Limits.MAX_PEER_RADIO_VISUALS, (writer, p) -> {
			writer.writeU32(p.entityId());
			writer.writeBool(p.radioHeld());
			writer.writeBool(p.radioPower());
			writer.writeU8Checked("handheld_vol_u8", p.handheldVolU8());
			writer.writeBool(p.txActive());
			writer.writeBool(p.jammerHeld());
		});
	}

	private static RadioStateSync decodeRadioStateSync(Reader r) throws Sector0ProtocolException {
		return new RadioStateSync(
			r.readBool("handheld_present"),
			r.readBool("handheld_power"),
			validateFreqKhz("handheld_freq_khz", r.readU32()),
			validateUnitProgress("handheld_vol", r.readF32("handheld_vol")),
			r.readBool("handheld_squelch"),
			r.readBool("handheld_tx"),
			r.readBool("handheld_scanning"),
			r.readListU8("nearby_vehicle_radios", Sector0Limits.MAX_NEARBY_VEHICLE_RADIOS, reader -> new VehicleRadioVisual(
				reader.readU32(),
				reader.readBool("power_on"),
				validateFreqKhz("freq_khz", reader.readU32()),
				validateUnitProgress("vol_01", reader.readF32("vol_01")),
				reader.readBool("scanning")
			)),
			r.readListU8("active_peers_tx", Sector0Limits.MAX_PEER_RADIO_VISUALS, reader -> new PeerRadioVisual(
				reader.readU32(),
				reader.readBool("radio_held"),
				reader.readBool("radio_power"),
				reader.readU8(),
				reader.readBool("tx_active"),
				reader.readBool("jammer_held")
			))
		);
	}

	private static void encodeRadioSpectrumSnapshot(Writer w, RadioSpectrumSnapshot m) throws Sector0ProtocolException {
		w.writeU8(validateTagMax("device_kind", m.deviceKind(), 2));
		w.writeF32("signal_q", validateUnitProgress("signal_q", m.signalQ()));
		w.writeF32("detune_01", validateUnitProgress("detune_01", m.detune01()));
		w.writeF32("jammer_01", validateUnitProgress("jammer_01", m.jammer01()));
		w.writeU8(validateTagMax("rx_kind", m.rxKind(), 2));
		w.writeListU8("peaks", m.peaks(), Sector0Limits.MAX_SPECTRUM_PEAKS, (writer, peak) -> {
			writer.writeU32(validateFreqKhz("freq_khz", peak.freqKhz()));
			writer.writeU8Checked("strength_u8", peak.strengthU8());
			writer.writeU8(validateTagMax("kind", peak.kind(), 2));
		});
		w.writeListU8("jammed_bands", m.jammedBands(), Sector0Limits.MAX_JAMMED_BANDS, (writer, band) -> {
			writer.writeU32(validateFreqKhz("center_khz", band.centerKhz()));
			writer.writeU16(validateU16Max("half_bw_khz", band.halfBwKhz(), MAX_EW_BW_KHZ));
			writer.writeU8Checked("intensity_u8", band.intensityU8());
		});
	}

	private static RadioSpectrumSnapshot decodeRadioSpectrumSnapshot(Reader r) throws Sector0ProtocolException {
		return new RadioSpectrumSnapshot(
			validateTagMax("device_kind", r.readU8(), 2),
			validateUnitProgress("signal_q", r.readF32("signal_q")),
			validateUnitProgress("detune_01", r.readF32("detune_01")),
			validateUnitProgress("jammer_01", r.readF32("jammer_01")),
			validateTagMax("rx_kind", r.readU8(), 2),
			r.readListU8("peaks", Sector0Limits.MAX_SPECTRUM_PEAKS, reader -> new SpectrumPeak(
				validateFreqKhz("freq_khz", reader.readU32()),
				reader.readU8(),
				validateTagMax("kind", reader.readU8(), 2)
			)),
			r.readListU8("jammed_bands", Sector0Limits.MAX_JAMMED_BANDS, reader -> new JammedBand(
				validateFreqKhz("center_khz", reader.readU32()),
				validateU16Max("half_bw_khz", reader.readU16(), MAX_EW_BW_KHZ),
				reader.readU8()
			))
		);
	}

	private static void encodeEwJammerRadioSync(Writer w, EwJammerRadioSync m) throws Sector0ProtocolException {
		w.writeListU8("jammers", m.jammers(), Sector0Limits.MAX_RADIO_JAMMERS, (writer, j) -> {
			writer.writeU32(j.jammerId());
			writer.writeU32(j.ownerEntityId());
			writer.writeU8Checked("team_id", j.teamId());
			writer.writeU8(validateTagMax("placement_mode", j.placementMode(), 2));
			writer.writeBool(j.active());
			writer.writeU8(validateTagMax("jam_mode", j.jamMode(), 2));
			writer.writeU32(validateFreqKhz("center_freq_khz", j.centerFreqKhz()));
			writer.writeU16(validateU16Max("half_bw_khz", j.halfBwKhz(), MAX_EW_BW_KHZ));
			writer.writeVec3d("pos", j.pos());
			writer.writeF32("yaw_rad", j.yawRad());
			writer.writeU32(j.attachVehicleId());
			writer.writeStrMax("attach_bone", j.attachBone(), MAX_EW_BONE_LEN);
			writer.writeVec3f("attach_local_pos", j.attachLocalPos());
			writer.writeVec3f("attach_local_normal", j.attachLocalNormal());
			writer.writeF32("radius_m", validateNonNegative("radius_m", j.radiusM()));
			writer.writeF32("battery_ratio", validateBatteryRatio("battery_ratio", j.batteryRatio()));
			writer.writeF32("hp_ratio", validateUnitProgress("hp_ratio", j.hpRatio()));
			writer.writeBool(j.justDestroyed());
		});
	}

	private static EwJammerRadioSync decodeEwJammerRadioSync(Reader r) throws Sector0ProtocolException {
		return new EwJammerRadioSync(r.readListU8("jammers", Sector0Limits.MAX_RADIO_JAMMERS, reader -> new EwJammerEntry(
			reader.readU32(),
			reader.readU32(),
			reader.readU8(),
			validateTagMax("placement_mode", reader.readU8(), 2),
			reader.readBool("active"),
			validateTagMax("jam_mode", reader.readU8(), 2),
			validateFreqKhz("center_freq_khz", reader.readU32()),
			validateU16Max("half_bw_khz", reader.readU16(), MAX_EW_BW_KHZ),
			reader.readVec3d("pos"),
			reader.readF32("yaw_rad"),
			reader.readU32(),
			reader.readStrMax("attach_bone", MAX_EW_BONE_LEN),
			reader.readVec3f("attach_local_pos"),
			reader.readVec3f("attach_local_normal"),
			validateNonNegative("radius_m", reader.readF32("radius_m")),
			validateBatteryRatio("battery_ratio", reader.readF32("battery_ratio")),
			validateUnitProgress("hp_ratio", reader.readF32("hp_ratio")),
			reader.readBool("just_destroyed")
		)));
	}

	private static void encodeUavWaypoints(Writer w, List<UavWaypointEntry> waypoints)
		throws Sector0ProtocolException {
		w.writeListU8("waypoints", waypoints, Sector0Limits.MAX_UAV_WAYPOINTS, (writer, wp) -> {
			writer.writeF64("x", wp.x());
			writer.writeF64("z", wp.z());
			writer.writeF32("cruise_alt_m", validateRangeF32("cruise_alt_m", wp.cruiseAltM(), 20.0f, 300.0f));
		});
	}

	private static List<UavWaypointEntry> decodeUavWaypoints(Reader r) throws Sector0ProtocolException {
		return r.readListU8("waypoints", Sector0Limits.MAX_UAV_WAYPOINTS, reader -> new UavWaypointEntry(
			reader.readF64("x"),
			reader.readF64("z"),
			validateRangeF32("cruise_alt_m", reader.readF32("cruise_alt_m"), 20.0f, 300.0f)
		));
	}

	private static void encodeUavLaunchOrder(Writer w, UavLaunchOrder m) throws Sector0ProtocolException {
		w.writeU32(m.launcherId());
		w.writeStrMax("uav_spec_id", m.uavSpecId(), Sector0Limits.MAX_ORDNANCE_ID_LEN);
		w.writeU8(validateTagMax("terminal_mode", m.terminalMode(), 1));
		w.writeF32(
			"default_cruise_alt_m",
			validateRangeF32("default_cruise_alt_m", m.defaultCruiseAltM(), 20.0f, 300.0f)
		);
		w.writeF32("dive_angle_deg", validateRangeF32("dive_angle_deg", m.diveAngleDeg(), 20.0f, 80.0f));
		w.writeF32("orbit_radius_m", validateRangeF32("orbit_radius_m", m.orbitRadiusM(), 50.0f, 300.0f));
		encodeUavWaypoints(w, m.waypoints());
		w.writeVec3d("target_pos", m.targetPos());
	}

	private static UavLaunchOrder decodeUavLaunchOrder(Reader r) throws Sector0ProtocolException {
		return new UavLaunchOrder(
			r.readU32(),
			r.readStrMax("uav_spec_id", Sector0Limits.MAX_ORDNANCE_ID_LEN),
			validateTagMax("terminal_mode", r.readU8(), 1),
			validateRangeF32("default_cruise_alt_m", r.readF32("default_cruise_alt_m"), 20.0f, 300.0f),
			validateRangeF32("dive_angle_deg", r.readF32("dive_angle_deg"), 20.0f, 80.0f),
			validateRangeF32("orbit_radius_m", r.readF32("orbit_radius_m"), 50.0f, 300.0f),
			decodeUavWaypoints(r),
			r.readVec3d("target_pos")
		);
	}

	private static void encodeUavSpawn(Writer w, UavSpawn m) throws Sector0ProtocolException {
		w.writeU32(m.uavId());
		w.writeU32(m.ownerLauncherId());
		w.writeU32(m.ownerEntityId());
		w.writeU8Checked("team_id", m.teamId());
		w.writeStrMax("spec_id", m.specId(), Sector0Limits.MAX_ORDNANCE_ID_LEN);
		w.writeStrMax("payload_id", m.payloadId(), Sector0Limits.MAX_ORDNANCE_ID_LEN);
		w.writeU16Checked("flags", m.flags());
		w.writeVec3d("pos", m.pos());
		w.writeVec3f("vel", m.vel());
		w.writeF32("yaw_rad", m.yawRad());
		w.writeF32("pitch_rad", m.pitchRad());
		w.writeF32("roll_rad", m.rollRad());
		w.writeU8(validateTagMax("terminal_mode", m.terminalMode(), 1));
		w.writeF32("orbit_radius_m", validateNonNegative("orbit_radius_m", m.orbitRadiusM()));
		encodeUavWaypoints(w, m.waypoints());
		w.writeVec3d("target_pos", m.targetPos());
	}

	private static UavSpawn decodeUavSpawn(Reader r) throws Sector0ProtocolException {
		return new UavSpawn(
			r.readU32(),
			r.readU32(),
			r.readU32(),
			r.readU8(),
			r.readStrMax("spec_id", Sector0Limits.MAX_ORDNANCE_ID_LEN),
			r.readStrMax("payload_id", Sector0Limits.MAX_ORDNANCE_ID_LEN),
			r.readU16(),
			r.readVec3d("pos"),
			r.readVec3f("vel"),
			r.readF32("yaw_rad"),
			r.readF32("pitch_rad"),
			r.readF32("roll_rad"),
			validateTagMax("terminal_mode", r.readU8(), 1),
			validateNonNegative("orbit_radius_m", r.readF32("orbit_radius_m")),
			decodeUavWaypoints(r),
			r.readVec3d("target_pos")
		);
	}

	private static void encodeUavStateBatch(Writer w, UavStateBatch m) throws Sector0ProtocolException {
		w.writeU32(m.serverTick());
		w.writeListU8("entries", m.entries(), Sector0Limits.MAX_UAV_STATES, (writer, e) -> {
			writer.writeU32(e.uavId());
			writer.writeVec3d("pos", e.pos());
			writer.writeVec3f("vel", e.vel());
			writer.writeF32("yaw_rad", e.yawRad());
			writer.writeF32("pitch_rad", e.pitchRad());
			writer.writeF32("roll_rad", e.rollRad());
			writer.writeF32("elevon_left_rad", e.elevonLeftRad());
			writer.writeF32("elevon_right_rad", e.elevonRightRad());
			writer.writeF32("gimbal_yaw_rad", e.gimbalYawRad());
			writer.writeF32("gimbal_pitch_rad", e.gimbalPitchRad());
			writer.writeF32("prop_rpm", validateNonNegative("prop_rpm", e.propRpm()));
			writer.writeU8(e.flightPhase().wireTag());
			writer.writeU16Checked("flags", e.flags());
			writer.writeF32("remaining_fuel_s", validateNonNegative("remaining_fuel_s", e.remainingFuelS()));
			writer.writeU8Checked("active_waypoint_idx", e.activeWaypointIdx());
		});
	}

	private static UavStateBatch decodeUavStateBatch(Reader r) throws Sector0ProtocolException {
		return new UavStateBatch(
			r.readU32(),
			r.readListU8("entries", Sector0Limits.MAX_UAV_STATES, reader -> new UavStateEntry(
			reader.readU32(),
			reader.readVec3d("pos"),
			reader.readVec3f("vel"),
			reader.readF32("yaw_rad"),
			reader.readF32("pitch_rad"),
			reader.readF32("roll_rad"),
			reader.readF32("elevon_left_rad"),
			reader.readF32("elevon_right_rad"),
			reader.readF32("gimbal_yaw_rad"),
			reader.readF32("gimbal_pitch_rad"),
			validateNonNegative("prop_rpm", reader.readF32("prop_rpm")),
			UavFlightPhase.fromWire(reader.readU8()),
			reader.readU16(),
			validateNonNegative("remaining_fuel_s", reader.readF32("remaining_fuel_s")),
			reader.readU8()
		)));
	}

	private static void encodeFpvLinkTelemetry(Writer w, FpvLinkTelemetry m) throws Sector0ProtocolException {
		w.writeU32(m.uavId());
		w.writeU8(validateTagMax("signal_mode", m.signalMode(), 3));
		w.writeF32("link_q", validateUnitProgress("link_q", m.linkQ()));
		w.writeF32("jammer_intensity", validateUnitProgress("jammer_intensity", m.jammerIntensity()));
		w.writeBool(m.fiberOptic());
		w.writeF32("fiber_used_m", validateNonNegative("fiber_used_m", m.fiberUsedM()));
		w.writeF32("fiber_max_m", validateNonNegative("fiber_max_m", m.fiberMaxM()));
		w.writeF32("fiber_tension_01", validateUnitProgress("fiber_tension_01", m.fiberTension01()));
		w.writeF32("battery_ratio", validateUnitProgress("battery_ratio", m.batteryRatio()));
		w.writeF32("agl_altitude_m", m.aglAltitudeM());
		w.writeF32("drop_fall_time_s", validateNonNegative("drop_fall_time_s", m.dropFallTimeS()));
		w.writeU32(m.opticalLockVehicleId());
		w.writeVec3d("optical_lock_world_pos", m.opticalLockWorldPos());
		w.writeU8Checked("remaining_drops", m.remainingDrops());
		w.writeStrMax("loaded_payload_id", m.loadedPayloadId(), Sector0Limits.MAX_ORDNANCE_ID_LEN);
	}

	private static FpvLinkTelemetry decodeFpvLinkTelemetry(Reader r) throws Sector0ProtocolException {
		return new FpvLinkTelemetry(
			r.readU32(),
			validateTagMax("signal_mode", r.readU8(), 3),
			validateUnitProgress("link_q", r.readF32("link_q")),
			validateUnitProgress("jammer_intensity", r.readF32("jammer_intensity")),
			r.readBool("fiber_optic"),
			validateNonNegative("fiber_used_m", r.readF32("fiber_used_m")),
			validateNonNegative("fiber_max_m", r.readF32("fiber_max_m")),
			validateUnitProgress("fiber_tension_01", r.readF32("fiber_tension_01")),
			validateUnitProgress("battery_ratio", r.readF32("battery_ratio")),
			r.readF32("agl_altitude_m"),
			validateNonNegative("drop_fall_time_s", r.readF32("drop_fall_time_s")),
			r.readU32(),
			r.readVec3d("optical_lock_world_pos"),
			r.readU8(),
			r.readStrMax("loaded_payload_id", Sector0Limits.MAX_ORDNANCE_ID_LEN)
		);
	}

	private static void encodePeerUavVisualSync(Writer w, PeerUavVisualSync m) throws Sector0ProtocolException {
		w.writeListU8("peers", m.peers(), Sector0Limits.MAX_PEER_UAV_VISUALS, (writer, p) -> {
			writer.writeU32(p.entityId());
			writer.writeStrMax("held_item_id", p.heldItemId(), Sector0Limits.MAX_ORDNANCE_ID_LEN);
			writer.writeBool(p.gogglesWorn());
			writer.writeBool(p.gogglesDown());
			writer.writeBool(p.operatorLive());
			writer.writeF32("stick_left_x", validateRangeF32("stick_left_x", p.stickLeftX(), -1.0f, 1.0f));
			writer.writeF32("stick_left_y", validateRangeF32("stick_left_y", p.stickLeftY(), -1.0f, 1.0f));
			writer.writeF32("stick_right_x", validateRangeF32("stick_right_x", p.stickRightX(), -1.0f, 1.0f));
			writer.writeF32("stick_right_y", validateRangeF32("stick_right_y", p.stickRightY(), -1.0f, 1.0f));
			writer.writeBool(p.grenadePinPulled());
			writer.writeBool(p.grenadeSpoonPopped());
		});
	}

	private static PeerUavVisualSync decodePeerUavVisualSync(Reader r) throws Sector0ProtocolException {
		return new PeerUavVisualSync(r.readListU8("peers", Sector0Limits.MAX_PEER_UAV_VISUALS, reader -> new PeerUavVisualEntry(
			reader.readU32(),
			reader.readStrMax("held_item_id", Sector0Limits.MAX_ORDNANCE_ID_LEN),
			reader.readBool("goggles_worn"),
			reader.readBool("goggles_down"),
			reader.readBool("operator_live"),
			validateRangeF32("stick_left_x", reader.readF32("stick_left_x"), -1.0f, 1.0f),
			validateRangeF32("stick_left_y", reader.readF32("stick_left_y"), -1.0f, 1.0f),
			validateRangeF32("stick_right_x", reader.readF32("stick_right_x"), -1.0f, 1.0f),
			validateRangeF32("stick_right_y", reader.readF32("stick_right_y"), -1.0f, 1.0f),
			reader.readBool("grenade_pin_pulled"),
			reader.readBool("grenade_spoon_popped")
		)));
	}

	private static void encodeDetailedZones(Writer w, List<DetailedZoneEntry> zones) throws Sector0ProtocolException {
		if (zones.size() != 7) {
			throw new Sector0ProtocolException("zones must have length 7");
		}
		for (DetailedZoneEntry z : zones) {
			w.writeU8(z.zone().wireTag());
			w.writeF32("hp", z.hp());
			w.writeF32("max_hp_cap", z.maxHpCap());
			w.writeF32("base_max_hp", z.baseMaxHp());
			w.writeU8Checked("dressings_mask", z.dressingsMask());
			w.writeListU8("wounds", z.wounds(), Sector0Limits.MAX_WOUNDS_PER_ZONE, (writer, wound) -> {
				writer.writeU8Checked("wound_id", wound.woundId());
				writer.writeU8(validateTagMax("wound_kind", wound.kind(), 4));
				writer.writeF32("severity_01", validateUnitProgress("severity_01", wound.severity01()));
				writer.writeU8(validateTagMax("surface_side", wound.surfaceSide(), 3));
				writer.writeF32("surface_u", validateUnitProgress("surface_u", wound.surfaceU()));
				writer.writeF32("surface_v", validateUnitProgress("surface_v", wound.surfaceV()));
			});
		}
	}

	private static List<DetailedZoneEntry> decodeDetailedZones(Reader r) throws Sector0ProtocolException {
		List<DetailedZoneEntry> out = new ArrayList<>(7);
		for (int i = 0; i < 7; i++) {
			BodyZone zone = BodyZone.fromWire(r.readU8());
			float hp = r.readF32("hp");
			float maxHpCap = r.readF32("max_hp_cap");
			float baseMaxHp = r.readF32("base_max_hp");
			int dressingsMask = r.readU8();
			List<WoundWireEntry> wounds = r.readListU8("wounds", Sector0Limits.MAX_WOUNDS_PER_ZONE, reader -> new WoundWireEntry(
				reader.readU8(),
				validateTagMax("wound_kind", reader.readU8(), 4),
				validateUnitProgress("severity_01", reader.readF32("severity_01")),
				validateTagMax("surface_side", reader.readU8(), 3),
				validateUnitProgress("surface_u", reader.readF32("surface_u")),
				validateUnitProgress("surface_v", reader.readF32("surface_v"))
			));
			out.add(new DetailedZoneEntry(zone, hp, maxHpCap, baseMaxHp, dressingsMask, wounds));
		}
		return out;
	}

	private static void encodeMedicalDetailedState(Writer w, MedicalDetailedState m) throws Sector0ProtocolException {
		w.writeU32(m.entityId());
		w.writeU8(m.lifeState().wireTag());
		w.writeF32("bleedout_s", validateNonNegative("bleedout_s", m.bleedoutS()));
		w.writeF32("death_elapsed_s", validateNonNegative("death_elapsed_s", m.deathElapsedS()));
		w.writeU8(validateTagMax("posture", m.posture(), 2));
		w.writeVec3f("knockdown_impulse", m.knockdownImpulse());
		w.writeF32("energy", validateNonNegative("energy", m.energy()));
		w.writeF32("hydration", validateNonNegative("hydration", m.hydration()));
		w.writeF32("pain_01", validateUnitProgress("pain_01", m.pain01()));
		w.writeF32("effective_pain_01", validateUnitProgress("effective_pain_01", m.effectivePain01()));
		w.writeF32("painkiller_s", validateNonNegative("painkiller_s", m.painkillerS()));
		w.writeF32("painkiller_strength", validateUnitProgress("painkiller_strength", m.painkillerStrength()));
		w.writeF32("toxicity_01", validateNonNegative("toxicity_01", m.toxicity01()));
		w.writeF32("nausea_01", validateUnitProgress("nausea_01", m.nausea01()));
		w.writeF32("adrenaline_s", validateNonNegative("adrenaline_s", m.adrenalineS()));
		w.writeU16Checked("vomit_event_seq", m.vomitEventSeq());
		w.writeU16Checked("cough_event_seq", m.coughEventSeq());
		w.writeU8(validateTagMax("limp_mode", m.limpMode(), 3));
		w.writeF32("movement_speed_mult", validateNonNegative("movement_speed_mult", m.movementSpeedMult()));
		w.writeF32("aim_sway_mult", validateNonNegative("aim_sway_mult", m.weaponMods().aimSwayMult()));
		w.writeF32("recoil_mult", validateNonNegative("recoil_mult", m.weaponMods().recoilMult()));
		w.writeF32("ads_speed_mult", validateNonNegative("ads_speed_mult", m.weaponMods().adsSpeedMult()));
		w.writeF32("reload_speed_mult", validateNonNegative("reload_speed_mult", m.weaponMods().reloadSpeedMult()));
		w.writeF32("med_procedure_speed_mult", validateNonNegative("med_procedure_speed_mult", m.weaponMods().medProcedureSpeedMult()));
		w.writeU8(validateTagMax("impaired_arm_flags", m.weaponMods().impairedArmFlags(), 3));
		encodeDetailedZones(w, m.zones());
	}

	private static MedicalDetailedState decodeMedicalDetailedState(Reader r) throws Sector0ProtocolException {
		int entityId = r.readU32();
		LifeStateKind lifeState = LifeStateKind.fromWire(r.readU8());
		float bleedoutS = validateNonNegative("bleedout_s", r.readF32("bleedout_s"));
		float deathElapsedS = validateNonNegative("death_elapsed_s", r.readF32("death_elapsed_s"));
		int posture = validateTagMax("posture", r.readU8(), 2);
		float[] knockdownImpulse = r.readVec3f("knockdown_impulse");
		float energy = validateNonNegative("energy", r.readF32("energy"));
		float hydration = validateNonNegative("hydration", r.readF32("hydration"));
		float pain01 = validateUnitProgress("pain_01", r.readF32("pain_01"));
		float effectivePain01 = validateUnitProgress("effective_pain_01", r.readF32("effective_pain_01"));
		float painkillerS = validateNonNegative("painkiller_s", r.readF32("painkiller_s"));
		float painkillerStrength = validateUnitProgress("painkiller_strength", r.readF32("painkiller_strength"));
		float toxicity01 = validateNonNegative("toxicity_01", r.readF32("toxicity_01"));
		float nausea01 = validateUnitProgress("nausea_01", r.readF32("nausea_01"));
		float adrenalineS = validateNonNegative("adrenaline_s", r.readF32("adrenaline_s"));
		int vomitEventSeq = r.readU16();
		int coughEventSeq = r.readU16();
		int limpMode = validateTagMax("limp_mode", r.readU8(), 3);
		float movementSpeedMult = validateNonNegative("movement_speed_mult", r.readF32("movement_speed_mult"));
		WeaponModsWire weaponMods = new WeaponModsWire(
			validateNonNegative("aim_sway_mult", r.readF32("aim_sway_mult")),
			validateNonNegative("recoil_mult", r.readF32("recoil_mult")),
			validateNonNegative("ads_speed_mult", r.readF32("ads_speed_mult")),
			validateNonNegative("reload_speed_mult", r.readF32("reload_speed_mult")),
			validateNonNegative("med_procedure_speed_mult", r.readF32("med_procedure_speed_mult")),
			validateTagMax("impaired_arm_flags", r.readU8(), 3)
		);
		List<DetailedZoneEntry> zones = decodeDetailedZones(r);
		return new MedicalDetailedState(
			entityId, lifeState, bleedoutS, deathElapsedS, posture, knockdownImpulse,
			energy, hydration, pain01, effectivePain01, painkillerS, painkillerStrength,
			toxicity01, nausea01, adrenalineS, vomitEventSeq, coughEventSeq, limpMode,
			movementSpeedMult, weaponMods, zones
		);
	}

	private static void encodeMedicalInspectSnapshot(Writer w, MedicalInspectSnapshot m) throws Sector0ProtocolException {
		w.writeU8(validateTagMax("target_kind", m.targetKind(), 2));
		w.writeU32(m.targetId());
		w.writeU8(m.lifeState().wireTag());
		w.writeF32("bleedout_s", validateNonNegative("bleedout_s", m.bleedoutS()));
		w.writeF32("pain_01", validateUnitProgress("pain_01", m.pain01()));
		w.writeF32("toxicity_01", validateNonNegative("toxicity_01", m.toxicity01()));
		encodeDetailedZones(w, m.zones());
	}

	private static MedicalInspectSnapshot decodeMedicalInspectSnapshot(Reader r) throws Sector0ProtocolException {
		return new MedicalInspectSnapshot(
			validateTagMax("target_kind", r.readU8(), 2),
			r.readU32(),
			LifeStateKind.fromWire(r.readU8()),
			validateNonNegative("bleedout_s", r.readF32("bleedout_s")),
			validateUnitProgress("pain_01", r.readF32("pain_01")),
			validateNonNegative("toxicity_01", r.readF32("toxicity_01")),
			decodeDetailedZones(r)
		);
	}

	private static PeerMedicalVisualSync decodePeerMedicalVisualSync(Reader r) throws Sector0ProtocolException {
		int entityId = r.readU32();
		int animKind = validateTagMax("anim_kind", r.readU8(), 7);
		String heldItemId = r.readStrMax("held_item_id", Sector0Limits.MAX_MED_ITEM_ID_LEN);
		int targetKind = validateTagMax("target_kind", r.readU8(), 2);
		int targetId = r.readU32();
		int[] zoneDressings = new int[7];
		for (int i = 0; i < 7; i++) {
			zoneDressings[i] = r.readU8();
		}
		int posture = validateTagMax("posture", r.readU8(), 2);
		float[] knockdownImpulse = r.readVec3f("knockdown_impulse");
		int eventSeq = r.readU16();
		return new PeerMedicalVisualSync(
			entityId, animKind, heldItemId, targetKind, targetId, zoneDressings, posture, knockdownImpulse, eventSeq
		);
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
			writeStrMax(field, s, Sector0Limits.MAX_STR_LEN);
		}

		void writeStrMax(String field, String s, int max) throws Sector0ProtocolException {
			byte[] utf8 = s.getBytes(StandardCharsets.UTF_8);
			if (utf8.length > max) {
				throw new Sector0ProtocolException(
					"limit exceeded for " + field + ": " + utf8.length + " > " + max
				);
			}
			writeU16(utf8.length);
			out.writeBytes(utf8);
		}

		void writeBytes(String field, byte[] bytes, int max) throws Sector0ProtocolException {
			if (bytes.length > max) {
				throw new Sector0ProtocolException(
					"limit exceeded for " + field + ": " + bytes.length + " > " + max
				);
			}
			writeU16(bytes.length);
			out.writeBytes(bytes);
		}

		void writeBytesU8(String field, byte[] bytes, int max) throws Sector0ProtocolException {
			if (bytes.length > max || bytes.length > 0xFF) {
				throw new Sector0ProtocolException(
					"limit exceeded for " + field + ": " + bytes.length + " > " + max
				);
			}
			writeU8(bytes.length);
			out.writeBytes(bytes);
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

		<T> void writeListU8(String field, List<T> items, int max, WriterFn<T> fn) throws Sector0ProtocolException {
			if (items.size() > max || items.size() > 0xFF) {
				throw new Sector0ProtocolException("limit exceeded for " + field + ": " + items.size() + " > " + max);
			}
			writeU8(items.size());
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
			return readStrMax(field, Sector0Limits.MAX_STR_LEN);
		}

		String readStrMax(String field, int max) throws Sector0ProtocolException {
			int len = readU16();
			if (len > max) {
				throw new Sector0ProtocolException(
					"limit exceeded for " + field + ": " + len + " > " + max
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

		byte[] readBytes(String field, int max) throws Sector0ProtocolException {
			int len = readU16();
			if (len > max) {
				throw new Sector0ProtocolException(
					"limit exceeded for " + field + ": " + len + " > " + max
				);
			}
			require(len);
			byte[] out = new byte[len];
			buf.get(out);
			return out;
		}

		byte[] readBytesU8(String field, int max) throws Sector0ProtocolException {
			int len = readU8();
			if (len > max) {
				throw new Sector0ProtocolException(
					"limit exceeded for " + field + ": " + len + " > " + max
				);
			}
			require(len);
			byte[] out = new byte[len];
			buf.get(out);
			return out;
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

		<T> List<T> readListU8(String field, int max, ReaderFn<T> fn) throws Sector0ProtocolException {
			int len = readU8();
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

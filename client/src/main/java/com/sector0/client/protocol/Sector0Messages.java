package com.sector0.client.protocol;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.Objects;
import java.util.Optional;

/**
 * Strongly typed enums and message records mirroring {@code crates/sector0_protocol/src/messages.rs}.
 */
public final class Sector0Messages {
	private Sector0Messages() {
	}

	private interface WireTagged {
		int wireTag();
	}

	private static <E extends Enum<E> & WireTagged> E fromWireTag(E[] values, int raw, String field)
		throws Sector0ProtocolException {
		for (E value : values) {
			if (value.wireTag() == raw) {
				return value;
			}
		}
		throw new Sector0ProtocolException("invalid tag for " + field + ": " + raw);
	}

	public enum OpticMode implements WireTagged {
		NORMAL(0),
		NVG(1),
		FLIR(2);

		private final int wireTag;

		OpticMode(int wireTag) {
			this.wireTag = wireTag;
		}

		@Override
		public int wireTag() {
			return wireTag;
		}

		public static OpticMode fromWire(int raw) throws Sector0ProtocolException {
			return fromWireTag(values(), raw, "optic_mode");
		}
	}

	public enum SeatActionKind implements WireTagged {
		ENTER(0),
		EXIT(1),
		SWITCH_SEAT(2);

		private final int wireTag;

		SeatActionKind(int wireTag) {
			this.wireTag = wireTag;
		}

		@Override
		public int wireTag() {
			return wireTag;
		}

		public static SeatActionKind fromWire(int raw) throws Sector0ProtocolException {
			return fromWireTag(values(), raw, "seat_action_kind");
		}
	}

	public enum ImpactKind implements WireTagged {
		PENETRATION(0),
		RICOCHET(1),
		NON_PENETRATION(2),
		BLOWOUT(3),
		TURRET_TOSS(4),
		TERRAIN_BLAST(5);

		private final int wireTag;

		ImpactKind(int wireTag) {
			this.wireTag = wireTag;
		}

		@Override
		public int wireTag() {
			return wireTag;
		}

		public static ImpactKind fromWire(int raw) throws Sector0ProtocolException {
			return fromWireTag(values(), raw, "impact_kind");
		}
	}

	public enum DecalKind implements WireTagged {
		BLAST_SCORCH(0),
		SHRAPNEL_CHIPS(1),
		TRACK_RUT(2),
		BLOOD_POOL(3);

		private final int wireTag;

		DecalKind(int wireTag) {
			this.wireTag = wireTag;
		}

		@Override
		public int wireTag() {
			return wireTag;
		}

		public static DecalKind fromWire(int raw) throws Sector0ProtocolException {
			return fromWireTag(values(), raw, "decal_kind");
		}
	}

	public enum BodyZone implements WireTagged {
		HEAD(0),
		THORAX(1),
		STOMACH(2),
		LEFT_ARM(3),
		RIGHT_ARM(4),
		LEFT_LEG(5),
		RIGHT_LEG(6);

		private final int wireTag;

		BodyZone(int wireTag) {
			this.wireTag = wireTag;
		}

		@Override
		public int wireTag() {
			return wireTag;
		}

		public static BodyZone fromWire(int raw) throws Sector0ProtocolException {
			return fromWireTag(values(), raw, "body_zone");
		}
	}

	public enum LifeStateKind implements WireTagged {
		ALIVE(0),
		DOWNED(1),
		DEAD(2);

		private final int wireTag;

		LifeStateKind(int wireTag) {
			this.wireTag = wireTag;
		}

		@Override
		public int wireTag() {
			return wireTag;
		}

		public static LifeStateKind fromWire(int raw) throws Sector0ProtocolException {
			return fromWireTag(values(), raw, "life_state");
		}
	}

	public enum DismembermentKind implements WireTagged {
		INTACT_RAGDOLL(0),
		ZONE_DESTROYED(1),
		FULL_BLAST_SCATTER(2);

		private final int wireTag;

		DismembermentKind(int wireTag) {
			this.wireTag = wireTag;
		}

		@Override
		public int wireTag() {
			return wireTag;
		}

		public static DismembermentKind fromWire(int raw) throws Sector0ProtocolException {
			return fromWireTag(values(), raw, "dismemberment_kind");
		}
	}

	public enum NpcPosture implements WireTagged {
		STANDING(0),
		LEANING(1),
		KNOCKED_DOWN(2),
		GETTING_UP(3),
		DEAD_INTACT(4),
		DEAD_CRUSHED(5),
		DEAD_TORN_OPEN(6);

		private final int wireTag;

		NpcPosture(int wireTag) {
			this.wireTag = wireTag;
		}

		@Override
		public int wireTag() {
			return wireTag;
		}

		public static NpcPosture fromWire(int raw) throws Sector0ProtocolException {
			return fromWireTag(values(), raw, "npc_posture");
		}
	}

	public enum CrewVoiceKind implements WireTagged {
		PENETRATION(0),
		RICOCHET(1),
		NON_PEN(2),
		TARGET_DESTROYED(3),
		LOADED(4),
		TRACK_BROKEN(5),
		FIRE_ALERT(6),
		BARREL_DAMAGED(7),
		RANGE_MEASURED(8),
		REPAIR_STARTED(9),
		REPAIR_DONE(10);

		private final int wireTag;

		CrewVoiceKind(int wireTag) {
			this.wireTag = wireTag;
		}

		@Override
		public int wireTag() {
			return wireTag;
		}

		public static CrewVoiceKind fromWire(int raw) throws Sector0ProtocolException {
			return fromWireTag(values(), raw, "crew_voice_kind");
		}
	}

	public enum VehicleCueKind implements WireTagged {
		BARREL_BLOCK_THUD(0),
		ERA_DETONATE(1),
		TRACK_SNAP(2),
		CONCUSSION_NON_PEN(3),
		COOKOFF_POP(4),
		CREW_VOICE(5);

		private final int wireTag;

		VehicleCueKind(int wireTag) {
			this.wireTag = wireTag;
		}

		@Override
		public int wireTag() {
			return wireTag;
		}

		public static VehicleCueKind fromWire(int raw) throws Sector0ProtocolException {
			return fromWireTag(values(), raw, "vehicle_cue_kind");
		}
	}

	private static float[] copyVec3(float[] vec, String name) {
		Objects.requireNonNull(vec, name);
		if (vec.length != 3) {
			throw new IllegalArgumentException(name + " must have length 3");
		}
		return vec.clone();
	}

	private static double[] copyVec3(double[] vec, String name) {
		Objects.requireNonNull(vec, name);
		if (vec.length != 3) {
			throw new IllegalArgumentException(name + " must have length 3");
		}
		return vec.clone();
	}

	private static int[] copyVec3(int[] vec, String name) {
		Objects.requireNonNull(vec, name);
		if (vec.length != 3) {
			throw new IllegalArgumentException(name + " must have length 3");
		}
		return vec.clone();
	}

	private static boolean floatListsEqual(List<float[]> a, List<float[]> b) {
		if (a.size() != b.size()) {
			return false;
		}
		for (int i = 0; i < a.size(); i++) {
			if (!Arrays.equals(a.get(i), b.get(i))) {
				return false;
			}
		}
		return true;
	}

	private static int floatListsHash(List<float[]> list) {
		int h = 1;
		for (float[] arr : list) {
			h = 31 * h + Arrays.hashCode(arr);
		}
		return h;
	}

	private static String floatListsToString(List<float[]> list) {
		StringBuilder sb = new StringBuilder("[");
		for (int i = 0; i < list.size(); i++) {
			if (i > 0) {
				sb.append(", ");
			}
			sb.append(Arrays.toString(list.get(i)));
		}
		return sb.append(']').toString();
	}

	public sealed interface ClientMessage
		permits VehicleInput, SeatAction, LrfPing, SmokeDeploy, FireExtinguisher {
	}

	public record VehicleInput(
		int vehicleId,
		int seq,
		float throttle,
		float steer,
		boolean brake,
		float[] aimWorld,
		boolean firePrimary,
		boolean fireSecondary,
		int selectedAmmoSlot,
		boolean headlightsOn,
		boolean stabilizerOn,
		OpticMode opticMode,
		int opticZoomIndex,
		boolean repairRequested,
		boolean essOn,
		boolean irSpotlightOn,
		boolean hunterKillerActive,
		boolean commanderSlewRequested,
		float[] commanderAimWorld
	) implements ClientMessage {
		public VehicleInput {
			aimWorld = copyVec3(aimWorld, "aimWorld");
			Objects.requireNonNull(opticMode, "opticMode");
			commanderAimWorld = copyVec3(commanderAimWorld, "commanderAimWorld");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof VehicleInput other
				&& vehicleId == other.vehicleId
				&& seq == other.seq
				&& Float.compare(throttle, other.throttle) == 0
				&& Float.compare(steer, other.steer) == 0
				&& brake == other.brake
				&& Arrays.equals(aimWorld, other.aimWorld)
				&& firePrimary == other.firePrimary
				&& fireSecondary == other.fireSecondary
				&& selectedAmmoSlot == other.selectedAmmoSlot
				&& headlightsOn == other.headlightsOn
				&& stabilizerOn == other.stabilizerOn
				&& opticMode == other.opticMode
				&& opticZoomIndex == other.opticZoomIndex
				&& repairRequested == other.repairRequested
				&& essOn == other.essOn
				&& irSpotlightOn == other.irSpotlightOn
				&& hunterKillerActive == other.hunterKillerActive
				&& commanderSlewRequested == other.commanderSlewRequested
				&& Arrays.equals(commanderAimWorld, other.commanderAimWorld);
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				vehicleId, seq, throttle, steer, brake, Arrays.hashCode(aimWorld),
				firePrimary, fireSecondary, selectedAmmoSlot, headlightsOn,
				stabilizerOn, opticMode, opticZoomIndex, repairRequested, essOn,
				irSpotlightOn, hunterKillerActive, commanderSlewRequested, Arrays.hashCode(commanderAimWorld)
			);
		}

		@Override
		public String toString() {
			return "VehicleInput[vehicleId=" + vehicleId + ", seq=" + seq + ", throttle=" + throttle
				+ ", steer=" + steer + ", brake=" + brake + ", aimWorld=" + Arrays.toString(aimWorld)
				+ ", firePrimary=" + firePrimary + ", fireSecondary=" + fireSecondary
				+ ", selectedAmmoSlot=" + selectedAmmoSlot + ", headlightsOn=" + headlightsOn
				+ ", stabilizerOn=" + stabilizerOn + ", opticMode=" + opticMode
				+ ", opticZoomIndex=" + opticZoomIndex + ", repairRequested=" + repairRequested
				+ ", essOn=" + essOn + ", irSpotlightOn=" + irSpotlightOn
				+ ", hunterKillerActive=" + hunterKillerActive + ", commanderSlewRequested=" + commanderSlewRequested
				+ ", commanderAimWorld=" + Arrays.toString(commanderAimWorld) + "]";
		}
	}

	public record SeatAction(SeatActionKind kind, int vehicleId, String seatId) implements ClientMessage {
		public SeatAction {
			Objects.requireNonNull(kind, "kind");
			Objects.requireNonNull(seatId, "seatId");
		}
	}

	public record LrfPing(int vehicleId, float[] aimWorld) implements ClientMessage {
		public LrfPing {
			aimWorld = copyVec3(aimWorld, "aimWorld");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof LrfPing other
				&& vehicleId == other.vehicleId
				&& Arrays.equals(aimWorld, other.aimWorld);
		}

		@Override
		public int hashCode() {
			return 31 * Integer.hashCode(vehicleId) + Arrays.hashCode(aimWorld);
		}

		@Override
		public String toString() {
			return "LrfPing[vehicleId=" + vehicleId + ", aimWorld=" + Arrays.toString(aimWorld) + "]";
		}
	}

	public record SmokeDeploy() implements ClientMessage {
	}

	public record FireExtinguisher() implements ClientMessage {
	}

	public sealed interface ServerMessage permits
		VehicleSpawn, VehicleDespawn, VehicleState, ProjectileSpawn, ProjectileImpact,
		XRayHit, TurretDetach, SmokeCloud, BlockDecalBatch, MedicalState, CorpseRagdoll, SeatOccupancy,
		RagdollNpcBatch, RagdollNpcDespawn, VehicleHitDecal, VehicleCue {
	}

	public record VehicleSpawn(
		int vehicleId,
		String specId,
		double[] pos,
		float yawRad,
		float pitchRad,
		float rollRad,
		float turretYawRad,
		float turretPitchRad,
		float rcwsYawRad,
		float rcwsPitchRad
	) implements ServerMessage {
		public VehicleSpawn {
			Objects.requireNonNull(specId, "specId");
			pos = copyVec3(pos, "pos");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof VehicleSpawn other
				&& vehicleId == other.vehicleId
				&& specId.equals(other.specId)
				&& Arrays.equals(pos, other.pos)
				&& Float.compare(yawRad, other.yawRad) == 0
				&& Float.compare(pitchRad, other.pitchRad) == 0
				&& Float.compare(rollRad, other.rollRad) == 0
				&& Float.compare(turretYawRad, other.turretYawRad) == 0
				&& Float.compare(turretPitchRad, other.turretPitchRad) == 0
				&& Float.compare(rcwsYawRad, other.rcwsYawRad) == 0
				&& Float.compare(rcwsPitchRad, other.rcwsPitchRad) == 0;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				vehicleId, specId, Arrays.hashCode(pos), yawRad, pitchRad, rollRad,
				turretYawRad, turretPitchRad, rcwsYawRad, rcwsPitchRad
			);
		}

		@Override
		public String toString() {
			return "VehicleSpawn[vehicleId=" + vehicleId + ", specId=" + specId
				+ ", pos=" + Arrays.toString(pos) + ", yawRad=" + yawRad + "]";
		}
	}

	public record VehicleDespawn(int vehicleId) implements ServerMessage {
	}

	public record ModuleStatusEntry(String id, float hpRatio, boolean destroyed) {
		public ModuleStatusEntry {
			Objects.requireNonNull(id, "id");
		}
	}

	public record VehicleState(
		int vehicleId,
		int tick,
		double[] pos,
		float[] vel,
		float yawRad,
		float pitchRad,
		float rollRad,
		float turretYawRad,
		float turretPitchRad,
		float rcwsYawRad,
		float rcwsPitchRad,
		byte gear,
		float engineRpm,
		float[] leftWheelOffsets,
		float[] rightWheelOffsets,
		float leftTrackDistance,
		float rightTrackDistance,
		float leftSlip,
		float rightSlip,
		float[] barrelHeat,
		Optional<Float> lrfDistanceM,
		float reloadProgress,
		Optional<Float> crewSwapTimerS,
		int flags,
		int selectedAmmoSlot,
		int bustleAmmoCount,
		int hullAmmoCount,
		int smokeCharges,
		int fpeCharges,
		int crewAliveMask,
		List<ModuleStatusEntry> moduleHealth,
		int loadedAmmoSlot,
		int[] perSlotAmmo,
		int[] mgMagAmmo,
		int[] mgReserveAmmo,
		float[] mgReloadProgress,
		int eraDepletedMask,
		float repairProgress,
		Optional<Float> lrfZeroM,
		long destroyedDecoMask
	) implements ServerMessage {
		public VehicleState(
			int vehicleId,
			int tick,
			double[] pos,
			float[] vel,
			float yawRad,
			float pitchRad,
			float rollRad,
			float turretYawRad,
			float turretPitchRad,
			float rcwsYawRad,
			float rcwsPitchRad,
			byte gear,
			float engineRpm,
			float[] leftWheelOffsets,
			float[] rightWheelOffsets,
			float leftTrackDistance,
			float rightTrackDistance,
			float leftSlip,
			float rightSlip,
			float[] barrelHeat,
			Optional<Float> lrfDistanceM,
			float reloadProgress,
			Optional<Float> crewSwapTimerS,
			int flags,
			int selectedAmmoSlot,
			int bustleAmmoCount,
			int hullAmmoCount,
			int smokeCharges,
			int fpeCharges,
			int crewAliveMask,
			List<ModuleStatusEntry> moduleHealth,
			int loadedAmmoSlot,
			int[] perSlotAmmo,
			int[] mgMagAmmo,
			int[] mgReserveAmmo,
			float[] mgReloadProgress,
			int eraDepletedMask,
			float repairProgress,
			Optional<Float> lrfZeroM
		) {
			this(
				vehicleId, tick, pos, vel, yawRad, pitchRad, rollRad,
				turretYawRad, turretPitchRad, rcwsYawRad, rcwsPitchRad,
				gear, engineRpm, leftWheelOffsets, rightWheelOffsets,
				leftTrackDistance, rightTrackDistance, leftSlip, rightSlip,
				barrelHeat, lrfDistanceM, reloadProgress, crewSwapTimerS,
				flags, selectedAmmoSlot, bustleAmmoCount, hullAmmoCount,
				smokeCharges, fpeCharges, crewAliveMask, moduleHealth,
				loadedAmmoSlot, perSlotAmmo, mgMagAmmo, mgReserveAmmo,
				mgReloadProgress, eraDepletedMask, repairProgress, lrfZeroM, 0L
			);
		}

		public VehicleState {
			pos = copyVec3(pos, "pos");
			vel = copyVec3(vel, "vel");
			leftWheelOffsets = Objects.requireNonNull(leftWheelOffsets, "leftWheelOffsets").clone();
			rightWheelOffsets = Objects.requireNonNull(rightWheelOffsets, "rightWheelOffsets").clone();
			barrelHeat = Objects.requireNonNull(barrelHeat, "barrelHeat").clone();
			lrfDistanceM = Objects.requireNonNull(lrfDistanceM, "lrfDistanceM");
			crewSwapTimerS = Objects.requireNonNull(crewSwapTimerS, "crewSwapTimerS");
			moduleHealth = List.copyOf(Objects.requireNonNull(moduleHealth, "moduleHealth"));
			perSlotAmmo = Objects.requireNonNull(perSlotAmmo, "perSlotAmmo").clone();
			mgMagAmmo = Objects.requireNonNull(mgMagAmmo, "mgMagAmmo").clone();
			mgReserveAmmo = Objects.requireNonNull(mgReserveAmmo, "mgReserveAmmo").clone();
			mgReloadProgress = Objects.requireNonNull(mgReloadProgress, "mgReloadProgress").clone();
			lrfZeroM = Objects.requireNonNull(lrfZeroM, "lrfZeroM");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof VehicleState other
				&& vehicleId == other.vehicleId
				&& tick == other.tick
				&& Arrays.equals(pos, other.pos)
				&& Arrays.equals(vel, other.vel)
				&& Float.compare(yawRad, other.yawRad) == 0
				&& Float.compare(pitchRad, other.pitchRad) == 0
				&& Float.compare(rollRad, other.rollRad) == 0
				&& Float.compare(turretYawRad, other.turretYawRad) == 0
				&& Float.compare(turretPitchRad, other.turretPitchRad) == 0
				&& Float.compare(rcwsYawRad, other.rcwsYawRad) == 0
				&& Float.compare(rcwsPitchRad, other.rcwsPitchRad) == 0
				&& gear == other.gear
				&& Float.compare(engineRpm, other.engineRpm) == 0
				&& Arrays.equals(leftWheelOffsets, other.leftWheelOffsets)
				&& Arrays.equals(rightWheelOffsets, other.rightWheelOffsets)
				&& Float.compare(leftTrackDistance, other.leftTrackDistance) == 0
				&& Float.compare(rightTrackDistance, other.rightTrackDistance) == 0
				&& Float.compare(leftSlip, other.leftSlip) == 0
				&& Float.compare(rightSlip, other.rightSlip) == 0
				&& Arrays.equals(barrelHeat, other.barrelHeat)
				&& lrfDistanceM.equals(other.lrfDistanceM)
				&& Float.compare(reloadProgress, other.reloadProgress) == 0
				&& crewSwapTimerS.equals(other.crewSwapTimerS)
				&& flags == other.flags
				&& selectedAmmoSlot == other.selectedAmmoSlot
				&& bustleAmmoCount == other.bustleAmmoCount
				&& hullAmmoCount == other.hullAmmoCount
				&& smokeCharges == other.smokeCharges
				&& fpeCharges == other.fpeCharges
				&& crewAliveMask == other.crewAliveMask
				&& moduleHealth.equals(other.moduleHealth)
				&& loadedAmmoSlot == other.loadedAmmoSlot
				&& Arrays.equals(perSlotAmmo, other.perSlotAmmo)
				&& Arrays.equals(mgMagAmmo, other.mgMagAmmo)
				&& Arrays.equals(mgReserveAmmo, other.mgReserveAmmo)
				&& Arrays.equals(mgReloadProgress, other.mgReloadProgress)
				&& eraDepletedMask == other.eraDepletedMask
				&& Float.compare(repairProgress, other.repairProgress) == 0
				&& lrfZeroM.equals(other.lrfZeroM)
				&& destroyedDecoMask == other.destroyedDecoMask;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				vehicleId, tick, Arrays.hashCode(pos), Arrays.hashCode(vel),
				yawRad, pitchRad, rollRad, turretYawRad, turretPitchRad, rcwsYawRad, rcwsPitchRad,
				gear, engineRpm, Arrays.hashCode(leftWheelOffsets), Arrays.hashCode(rightWheelOffsets),
				leftTrackDistance, rightTrackDistance, leftSlip, rightSlip, Arrays.hashCode(barrelHeat),
				lrfDistanceM, reloadProgress, crewSwapTimerS, flags, selectedAmmoSlot,
				bustleAmmoCount, hullAmmoCount, smokeCharges, fpeCharges, crewAliveMask, moduleHealth,
				loadedAmmoSlot, Arrays.hashCode(perSlotAmmo), Arrays.hashCode(mgMagAmmo),
				Arrays.hashCode(mgReserveAmmo), Arrays.hashCode(mgReloadProgress),
				eraDepletedMask, repairProgress, lrfZeroM, destroyedDecoMask
			);
		}

		@Override
		public String toString() {
			return "VehicleState[vehicleId=" + vehicleId + ", tick=" + tick
				+ ", pos=" + Arrays.toString(pos) + ", flags=0x" + Integer.toHexString(flags) + "]";
		}
	}

	public record ProjectileSpawn(
		int projectileId,
		int ownerVehicleId,
		String shellId,
		double[] origin,
		float[] velocity,
		float caliberMm
	) implements ServerMessage {
		public ProjectileSpawn {
			Objects.requireNonNull(shellId, "shellId");
			origin = copyVec3(origin, "origin");
			velocity = copyVec3(velocity, "velocity");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof ProjectileSpawn other
				&& projectileId == other.projectileId
				&& ownerVehicleId == other.ownerVehicleId
				&& shellId.equals(other.shellId)
				&& Arrays.equals(origin, other.origin)
				&& Arrays.equals(velocity, other.velocity)
				&& Float.compare(caliberMm, other.caliberMm) == 0;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				projectileId, ownerVehicleId, shellId,
				Arrays.hashCode(origin), Arrays.hashCode(velocity), caliberMm
			);
		}

		@Override
		public String toString() {
			return "ProjectileSpawn[projectileId=" + projectileId + ", shellId=" + shellId + "]";
		}
	}

	public record ProjectileImpact(
		int projectileId,
		double[] pos,
		float[] normal,
		ImpactKind kind,
		Optional<Integer> hitVehicleId
	) implements ServerMessage {
		public ProjectileImpact {
			pos = copyVec3(pos, "pos");
			normal = copyVec3(normal, "normal");
			Objects.requireNonNull(kind, "kind");
			hitVehicleId = Objects.requireNonNull(hitVehicleId, "hitVehicleId");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof ProjectileImpact other
				&& projectileId == other.projectileId
				&& Arrays.equals(pos, other.pos)
				&& Arrays.equals(normal, other.normal)
				&& kind == other.kind
				&& hitVehicleId.equals(other.hitVehicleId);
		}

		@Override
		public int hashCode() {
			return Objects.hash(projectileId, Arrays.hashCode(pos), Arrays.hashCode(normal), kind, hitVehicleId);
		}

		@Override
		public String toString() {
			return "ProjectileImpact[projectileId=" + projectileId + ", kind=" + kind
				+ ", hitVehicleId=" + hitVehicleId + "]";
		}
	}

	public record SpallRay(float[] origin, float[] end) {
		public SpallRay {
			origin = copyVec3(origin, "origin");
			end = copyVec3(end, "end");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof SpallRay other
				&& Arrays.equals(origin, other.origin)
				&& Arrays.equals(end, other.end);
		}

		@Override
		public int hashCode() {
			return 31 * Arrays.hashCode(origin) + Arrays.hashCode(end);
		}

		@Override
		public String toString() {
			return "SpallRay[origin=" + Arrays.toString(origin) + ", end=" + Arrays.toString(end) + "]";
		}
	}

	public record ModuleDamageDelta(String id, float newHp, float maxHp, boolean destroyed) {
		public ModuleDamageDelta {
			Objects.requireNonNull(id, "id");
		}
	}

	public record XRayHit(
		int targetVehicleId,
		String targetSpecId,
		String shellId,
		ImpactKind impactKind,
		float targetTurretYawRad,
		float targetTurretPitchRad,
		float[] entryPoint,
		List<float[]> pathPoints,
		List<SpallRay> spallRays,
		List<ModuleDamageDelta> moduleDeltas,
		float effectiveArmorMm,
		float penetrationMm,
		boolean targetKnockedOut,
		Optional<float[]> apheBurstPoint,
		boolean overpressureKill
	) implements ServerMessage {
		public XRayHit {
			Objects.requireNonNull(targetSpecId, "targetSpecId");
			Objects.requireNonNull(shellId, "shellId");
			Objects.requireNonNull(impactKind, "impactKind");
			entryPoint = copyVec3(entryPoint, "entryPoint");
			Objects.requireNonNull(pathPoints, "pathPoints");
			List<float[]> copiedPath = new ArrayList<>(pathPoints.size());
			for (float[] pt : pathPoints) {
				copiedPath.add(copyVec3(pt, "pathPoint"));
			}
			pathPoints = List.copyOf(copiedPath);
			spallRays = List.copyOf(Objects.requireNonNull(spallRays, "spallRays"));
			moduleDeltas = List.copyOf(Objects.requireNonNull(moduleDeltas, "moduleDeltas"));
			Objects.requireNonNull(apheBurstPoint, "apheBurstPoint");
			apheBurstPoint = apheBurstPoint.map(pt -> copyVec3(pt, "apheBurstPoint"));
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof XRayHit other
				&& targetVehicleId == other.targetVehicleId
				&& targetSpecId.equals(other.targetSpecId)
				&& shellId.equals(other.shellId)
				&& impactKind == other.impactKind
				&& Float.compare(targetTurretYawRad, other.targetTurretYawRad) == 0
				&& Float.compare(targetTurretPitchRad, other.targetTurretPitchRad) == 0
				&& Arrays.equals(entryPoint, other.entryPoint)
				&& floatListsEqual(pathPoints, other.pathPoints)
				&& spallRays.equals(other.spallRays)
				&& moduleDeltas.equals(other.moduleDeltas)
				&& Float.compare(effectiveArmorMm, other.effectiveArmorMm) == 0
				&& Float.compare(penetrationMm, other.penetrationMm) == 0
				&& targetKnockedOut == other.targetKnockedOut
				&& (apheBurstPoint.isEmpty() == other.apheBurstPoint.isEmpty()
					&& (apheBurstPoint.isEmpty() || Arrays.equals(apheBurstPoint.get(), other.apheBurstPoint.get())))
				&& overpressureKill == other.overpressureKill;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				targetVehicleId, targetSpecId, shellId, impactKind,
				targetTurretYawRad, targetTurretPitchRad, Arrays.hashCode(entryPoint),
				floatListsHash(pathPoints), spallRays, moduleDeltas,
				effectiveArmorMm, penetrationMm, targetKnockedOut,
				apheBurstPoint.map(Arrays::hashCode).orElse(0), overpressureKill
			);
		}

		@Override
		public String toString() {
			return "XRayHit[targetVehicleId=" + targetVehicleId + ", targetSpecId=" + targetSpecId
				+ ", shellId=" + shellId + ", impactKind=" + impactKind
				+ ", pathPoints=" + floatListsToString(pathPoints) + "]";
		}
	}

	public record TurretDetach(
		int vehicleId,
		double[] pos,
		float[] linearVel,
		float[] angularVel,
		float yawRad,
		float pitchRad,
		float rollRad
	) implements ServerMessage {
		public TurretDetach {
			pos = copyVec3(pos, "pos");
			linearVel = copyVec3(linearVel, "linearVel");
			angularVel = copyVec3(angularVel, "angularVel");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof TurretDetach other
				&& vehicleId == other.vehicleId
				&& Arrays.equals(pos, other.pos)
				&& Arrays.equals(linearVel, other.linearVel)
				&& Arrays.equals(angularVel, other.angularVel)
				&& Float.compare(yawRad, other.yawRad) == 0
				&& Float.compare(pitchRad, other.pitchRad) == 0
				&& Float.compare(rollRad, other.rollRad) == 0;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				vehicleId, Arrays.hashCode(pos), Arrays.hashCode(linearVel),
				Arrays.hashCode(angularVel), yawRad, pitchRad, rollRad
			);
		}

		@Override
		public String toString() {
			return "TurretDetach[vehicleId=" + vehicleId + ", pos=" + Arrays.toString(pos) + "]";
		}
	}

	public record SmokeCloud(
		int cloudId,
		int vehicleId,
		double[] center,
		float[] velocity,
		float radiusM,
		float durationS,
		boolean blocksThermal
	) implements ServerMessage {
		public SmokeCloud {
			center = copyVec3(center, "center");
			velocity = copyVec3(velocity, "velocity");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof SmokeCloud other
				&& cloudId == other.cloudId
				&& vehicleId == other.vehicleId
				&& Arrays.equals(center, other.center)
				&& Arrays.equals(velocity, other.velocity)
				&& Float.compare(radiusM, other.radiusM) == 0
				&& Float.compare(durationS, other.durationS) == 0
				&& blocksThermal == other.blocksThermal;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				cloudId, vehicleId, Arrays.hashCode(center), Arrays.hashCode(velocity),
				radiusM, durationS, blocksThermal
			);
		}

		@Override
		public String toString() {
			return "SmokeCloud[cloudId=" + cloudId + ", vehicleId=" + vehicleId
				+ ", blocksThermal=" + blocksThermal + "]";
		}
	}

	public record BlockDecalEntry(int[] pos, int face, DecalKind kind) {
		public BlockDecalEntry {
			pos = copyVec3(pos, "pos");
			Objects.requireNonNull(kind, "kind");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof BlockDecalEntry other
				&& Arrays.equals(pos, other.pos)
				&& face == other.face
				&& kind == other.kind;
		}

		@Override
		public int hashCode() {
			return Objects.hash(Arrays.hashCode(pos), face, kind);
		}

		@Override
		public String toString() {
			return "BlockDecalEntry[pos=" + Arrays.toString(pos) + ", face=" + face + ", kind=" + kind + "]";
		}
	}

	public record BlockDecalBatch(List<BlockDecalEntry> decals) implements ServerMessage {
		public BlockDecalBatch {
			decals = List.copyOf(Objects.requireNonNull(decals, "decals"));
		}
	}

	public record ZoneHealthEntry(BodyZone zone, float hp, float maxHp, boolean fractured, boolean bleeding) {
		public ZoneHealthEntry {
			Objects.requireNonNull(zone, "zone");
		}
	}

	public record MedicalState(
		int entityId,
		LifeStateKind lifeState,
		float bleedoutS,
		float movementSpeedMult,
		float aimSwayMult,
		List<ZoneHealthEntry> zones
	) implements ServerMessage {
		public MedicalState {
			Objects.requireNonNull(lifeState, "lifeState");
			zones = List.copyOf(Objects.requireNonNull(zones, "zones"));
		}
	}

	public record CorpseRagdoll(
		int entityId,
		double[] pos,
		float[] impulse,
		DismembermentKind dismemberment,
		Optional<BodyZone> destroyedZone,
		boolean spawnBloodPool
	) implements ServerMessage {
		public CorpseRagdoll {
			pos = copyVec3(pos, "pos");
			impulse = copyVec3(impulse, "impulse");
			Objects.requireNonNull(dismemberment, "dismemberment");
			destroyedZone = Objects.requireNonNull(destroyedZone, "destroyedZone");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof CorpseRagdoll other
				&& entityId == other.entityId
				&& Arrays.equals(pos, other.pos)
				&& Arrays.equals(impulse, other.impulse)
				&& dismemberment == other.dismemberment
				&& destroyedZone.equals(other.destroyedZone)
				&& spawnBloodPool == other.spawnBloodPool;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				entityId, Arrays.hashCode(pos), Arrays.hashCode(impulse),
				dismemberment, destroyedZone, spawnBloodPool
			);
		}

		@Override
		public String toString() {
			return "CorpseRagdoll[entityId=" + entityId + ", dismemberment=" + dismemberment
				+ ", destroyedZone=" + destroyedZone + ", spawnBloodPool=" + spawnBloodPool + "]";
		}
	}

	public record SeatOccupantEntry(String seatId, int playerEntityId) {
		public SeatOccupantEntry {
			Objects.requireNonNull(seatId, "seatId");
		}
	}

	public record SeatOccupancy(int vehicleId, List<SeatOccupantEntry> occupants) implements ServerMessage {
		public SeatOccupancy {
			occupants = List.copyOf(Objects.requireNonNull(occupants, "occupants"));
		}
	}

	public record RagdollNpcEntry(
		int npcId,
		double[] pos,
		float[] vel,
		float yawRad,
		NpcPosture posture,
		float leanDirRad,
		float animProgress,
		int destroyedZonesMask,
		float[] impulse,
		int eventSeq
	) {
		public RagdollNpcEntry {
			pos = copyVec3(pos, "pos");
			vel = copyVec3(vel, "vel");
			Objects.requireNonNull(posture, "posture");
			impulse = copyVec3(impulse, "impulse");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof RagdollNpcEntry other
				&& npcId == other.npcId
				&& Arrays.equals(pos, other.pos)
				&& Arrays.equals(vel, other.vel)
				&& Float.compare(yawRad, other.yawRad) == 0
				&& posture == other.posture
				&& Float.compare(leanDirRad, other.leanDirRad) == 0
				&& Float.compare(animProgress, other.animProgress) == 0
				&& destroyedZonesMask == other.destroyedZonesMask
				&& Arrays.equals(impulse, other.impulse)
				&& eventSeq == other.eventSeq;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				npcId, Arrays.hashCode(pos), Arrays.hashCode(vel), yawRad,
				posture, leanDirRad, animProgress, destroyedZonesMask,
				Arrays.hashCode(impulse), eventSeq
			);
		}

		@Override
		public String toString() {
			return "RagdollNpcEntry[npcId=" + npcId + ", pos=" + Arrays.toString(pos)
				+ ", posture=" + posture + ", animProgress=" + animProgress
				+ ", destroyedZonesMask=0x" + Integer.toHexString(destroyedZonesMask)
				+ ", eventSeq=" + eventSeq + "]";
		}
	}

	public record RagdollNpcBatch(List<RagdollNpcEntry> npcs) implements ServerMessage {
		public RagdollNpcBatch {
			npcs = List.copyOf(Objects.requireNonNull(npcs, "npcs"));
		}
	}

	public record RagdollNpcDespawn(int npcId) implements ServerMessage {
	}

	public record VehicleHitDecal(
		int vehicleId,
		String parentBone,
		float[] localPos,
		float[] localNormal,
		float caliberMm,
		ImpactKind kind
	) implements ServerMessage {
		public VehicleHitDecal {
			Objects.requireNonNull(parentBone, "parentBone");
			localPos = copyVec3(localPos, "localPos");
			localNormal = copyVec3(localNormal, "localNormal");
			Objects.requireNonNull(kind, "kind");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof VehicleHitDecal other
				&& vehicleId == other.vehicleId
				&& parentBone.equals(other.parentBone)
				&& Arrays.equals(localPos, other.localPos)
				&& Arrays.equals(localNormal, other.localNormal)
				&& Float.compare(caliberMm, other.caliberMm) == 0
				&& kind == other.kind;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				vehicleId, parentBone, Arrays.hashCode(localPos), Arrays.hashCode(localNormal), caliberMm, kind
			);
		}

		@Override
		public String toString() {
			return "VehicleHitDecal[vehicleId=" + vehicleId + ", parentBone=" + parentBone
				+ ", caliberMm=" + caliberMm + ", kind=" + kind + "]";
		}
	}

	public record VehicleCue(
		int vehicleId,
		VehicleCueKind kind,
		Optional<CrewVoiceKind> crewVoice,
		double[] pos,
		float intensity
	) implements ServerMessage {
		public VehicleCue {
			Objects.requireNonNull(kind, "kind");
			Objects.requireNonNull(crewVoice, "crewVoice");
			if (kind == VehicleCueKind.CREW_VOICE && crewVoice.isEmpty()) {
				throw new IllegalArgumentException("CREW_VOICE cue requires crewVoice");
			}
			if (kind != VehicleCueKind.CREW_VOICE && crewVoice.isPresent()) {
				throw new IllegalArgumentException("non-CREW_VOICE cue must not carry crewVoice");
			}
			pos = copyVec3(pos, "pos");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof VehicleCue other
				&& vehicleId == other.vehicleId
				&& kind == other.kind
				&& crewVoice.equals(other.crewVoice)
				&& Arrays.equals(pos, other.pos)
				&& Float.compare(intensity, other.intensity) == 0;
		}

		@Override
		public int hashCode() {
			return Objects.hash(vehicleId, kind, crewVoice, Arrays.hashCode(pos), intensity);
		}

		@Override
		public String toString() {
			return "VehicleCue[vehicleId=" + vehicleId + ", kind=" + kind
				+ ", crewVoice=" + crewVoice + ", intensity=" + intensity + "]";
		}
	}
}

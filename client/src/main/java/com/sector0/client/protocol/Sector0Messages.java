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
		FULL_BLAST_SCATTER(2),
		CRUSHED(3);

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
		REPAIR_DONE(10),
		DEPLOYING(11),
		DEPLOYED(12),
		SALVO_AWAY(13),
		TARGET_BLOCKED(14),
		CAB_HAZARD(15),
		POD_RELOADING(16),
		TIRE_BLOWN(17);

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

	public enum UavFlightPhase implements WireTagged {
		RATO_BOOST(0),
		CLIMB(1),
		CRUISE(2),
		LOITER_ORBIT(3),
		TERMINAL_DIVE(4),
		BURNING_SPIRAL(5),
		MANUAL_FPV_FLIGHT(6),
		MANUAL_HOVER_RECON(7),
		OPTICAL_TERMINAL_LOCK(8),
		FAILSAFE_RTH_OR_HOVER(9),
		HAND_LAUNCH_CLIMB(10),
		GROUNDED_IDLE(11);

		private final int wireTag;

		UavFlightPhase(int wireTag) {
			this.wireTag = wireTag;
		}

		@Override
		public int wireTag() {
			return wireTag;
		}

		public static UavFlightPhase fromWire(int raw) throws Sector0ProtocolException {
			return fromWireTag(values(), raw, "flight_phase");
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

	private static boolean doubleListsEqual(List<double[]> a, List<double[]> b) {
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

	private static int doubleListsHash(List<double[]> list) {
		int h = 1;
		for (double[] arr : list) {
			h = 31 * h + Arrays.hashCode(arr);
		}
		return h;
	}

	private static boolean optDoubleArrayEqual(Optional<double[]> a, Optional<double[]> b) {
		return a.isEmpty() == b.isEmpty() && (a.isEmpty() || Arrays.equals(a.get(), b.get()));
	}

	private static int optDoubleArrayHash(Optional<double[]> opt) {
		return opt.map(Arrays::hashCode).orElse(0);
	}

	public sealed interface ClientMessage permits
		VehicleInput, SeatAction, LrfPing, SmokeDeploy, FireExtinguisher,
		DeployToggle, IndirectAimRequest, IndirectFireOrder, ManualQuadrantInput,
		SpotTargetRequest, MapTilesRequest,
		UavLauncherInteract, UavLaunchOrder, UavCommand, ThrowGrenade, UavEquipmentAction,
		FpvControlInput, UavGimbalControl, UavPayloadDrop, UavCameraSwitch,
		StrategicViewCenter,
		RadioDeviceControl, RadioPttState, EwJammerConfig, EwJammerMountAction, RadioUdpAuthRequest,
		MedicalSessionRequest, MedicalHold, MedicalActionCommit, ProvisionConsumeAction, MedicalInspectQuery, MedicalRespawnRequest,
		WeaponFireRequest, WeaponActionRequest, WeaponAttachSwapRequest, MagPackAction, PlayerStanceRequest, WeaponObstructionSync,
		PlayerMovementEvent, GearActionRequest {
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

	public record DeployToggle(int vehicleId, boolean deploy) implements ClientMessage {
	}

	public record IndirectAimRequest(
		int vehicleId,
		int mode,
		int arc,
		int chargeIndex,
		int mrsiRounds,
		int salvoCount,
		float zoneRadiusM,
		double[] targetA,
		Optional<double[]> targetB,
		List<double[]> extraTargets
	) implements ClientMessage {
		public IndirectAimRequest {
			targetA = copyVec3(targetA, "targetA");
			Objects.requireNonNull(targetB, "targetB");
			targetB = targetB.map(pt -> copyVec3(pt, "targetB"));
			Objects.requireNonNull(extraTargets, "extraTargets");
			List<double[]> copied = new ArrayList<>(extraTargets.size());
			for (double[] pt : extraTargets) {
				copied.add(copyVec3(pt, "extraTarget"));
			}
			extraTargets = List.copyOf(copied);
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof IndirectAimRequest other
				&& vehicleId == other.vehicleId
				&& mode == other.mode
				&& arc == other.arc
				&& chargeIndex == other.chargeIndex
				&& mrsiRounds == other.mrsiRounds
				&& salvoCount == other.salvoCount
				&& Float.compare(zoneRadiusM, other.zoneRadiusM) == 0
				&& Arrays.equals(targetA, other.targetA)
				&& optDoubleArrayEqual(targetB, other.targetB)
				&& doubleListsEqual(extraTargets, other.extraTargets);
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				vehicleId, mode, arc, chargeIndex, mrsiRounds, salvoCount, zoneRadiusM,
				Arrays.hashCode(targetA), optDoubleArrayHash(targetB), doubleListsHash(extraTargets)
			);
		}

		@Override
		public String toString() {
			return "IndirectAimRequest[vehicleId=" + vehicleId + ", mode=" + mode + ", arc=" + arc
				+ ", chargeIndex=" + chargeIndex + ", targetA=" + Arrays.toString(targetA) + "]";
		}
	}

	public record IndirectFireOrder(int vehicleId, int action) implements ClientMessage {
	}

	public record ManualQuadrantInput(
		int vehicleId,
		int chargeIndex,
		int arc,
		int salvoCount,
		float azimuthDeltaRad,
		float elevationDeltaRad
	) implements ClientMessage {
	}

	public record SpotTargetRequest(
		double[] eyePos,
		float[] lookDir,
		int flags
	) implements ClientMessage {
		public SpotTargetRequest {
			eyePos = copyVec3(eyePos, "eyePos");
			lookDir = copyVec3(lookDir, "lookDir");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof SpotTargetRequest other
				&& Arrays.equals(eyePos, other.eyePos)
				&& Arrays.equals(lookDir, other.lookDir)
				&& flags == other.flags;
		}

		@Override
		public int hashCode() {
			return Objects.hash(Arrays.hashCode(eyePos), Arrays.hashCode(lookDir), flags);
		}

		@Override
		public String toString() {
			return "SpotTargetRequest[eyePos=" + Arrays.toString(eyePos)
				+ ", lookDir=" + Arrays.toString(lookDir) + ", flags=0x" + Integer.toHexString(flags) + "]";
		}
	}

	public record MapTileRequestEntry(int tileX, int tileZ, int knownRevision) {
	}

	public record MapTilesRequest(List<MapTileRequestEntry> tiles) implements ClientMessage {
		public MapTilesRequest {
			tiles = List.copyOf(Objects.requireNonNull(tiles, "tiles"));
		}
	}

	public record RadioDeviceControl(
		int target,
		int vehicleId,
		boolean powerOn,
		int freqKhz,
		float volume01,
		boolean squelchOn,
		boolean scanRequest
	) implements ClientMessage {
	}

	public record RadioPttState(boolean transmitting) implements ClientMessage {
	}

	public record EwJammerConfig(
		int jammerId,
		boolean active,
		int jamMode,
		int centerFreqKhz,
		int bandwidthKhz
	) implements ClientMessage {
	}

	public record EwJammerMountAction(
		int action,
		int targetJammerId,
		int vehicleId,
		double[] eyePos,
		float[] lookDir
	) implements ClientMessage {
		public EwJammerMountAction {
			eyePos = copyVec3(eyePos, "eyePos");
			lookDir = copyVec3(lookDir, "lookDir");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof EwJammerMountAction other
				&& action == other.action
				&& targetJammerId == other.targetJammerId
				&& vehicleId == other.vehicleId
				&& Arrays.equals(eyePos, other.eyePos)
				&& Arrays.equals(lookDir, other.lookDir);
		}

		@Override
		public int hashCode() {
			return Objects.hash(action, targetJammerId, vehicleId, Arrays.hashCode(eyePos), Arrays.hashCode(lookDir));
		}

		@Override
		public String toString() {
			return "EwJammerMountAction[action=" + action + ", targetJammerId=" + targetJammerId
				+ ", vehicleId=" + vehicleId + ", eyePos=" + Arrays.toString(eyePos)
				+ ", lookDir=" + Arrays.toString(lookDir) + "]";
		}
	}

	public record RadioUdpAuthRequest(int clientNonce) implements ClientMessage {
	}

	public record StrategicViewCenter(boolean active, int chunkX, int chunkZ, int radius) implements ClientMessage {
	}

	public record MedicalSessionRequest(
		int action,
		int targetKind,
		int targetId,
		BodyZone zone,
		int woundId,
		int itemSlot,
		String itemId
	) implements ClientMessage {
		public MedicalSessionRequest {
			Objects.requireNonNull(zone, "zone");
			Objects.requireNonNull(itemId, "itemId");
		}
	}

	public record MedicalHold(int requestId, int action, int pulse, int targetKind,
		int targetId, BodyZone zone, int itemSlot, String itemId) implements ClientMessage {
		public MedicalHold { Objects.requireNonNull(itemId, "itemId"); }
	}

	public record MedicalHoldSync(int entityId, int sessionId, int requestId,
		int status, int targetKind, int targetId, BodyZone zone, int elapsedTicks,
		int durationTicks, int steps, String itemId) implements ServerMessage {
		public MedicalHoldSync {
			Objects.requireNonNull(zone, "zone");
			Objects.requireNonNull(itemId, "itemId");
		}
	}

	public record MedicalActionCommit(
		int sessionId,
		int stepKind,
		int stepIndex,
		int paramU8,
		BodyZone zone,
		int woundId
	) implements ClientMessage {
		public MedicalActionCommit {
			Objects.requireNonNull(zone, "zone");
		}
	}

	public record ProvisionConsumeAction(
		int action,
		int itemSlot,
		String itemId
	) implements ClientMessage {
		public ProvisionConsumeAction {
			Objects.requireNonNull(itemId, "itemId");
		}
	}

	public record MedicalInspectQuery(
		int targetKind,
		int targetId
	) implements ClientMessage {
	}

	public record MedicalRespawnRequest() implements ClientMessage {
	}

	public record WeaponFireRequest(
		int shotSeq,
		double[] muzzleWorld,
		float[] aimDir,
		boolean adsActive,
		boolean mounted,
		int obstructionQ
	) implements ClientMessage {
		public WeaponFireRequest {
			muzzleWorld = copyVec3(muzzleWorld, "muzzleWorld");
			aimDir = copyVec3(aimDir, "aimDir");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof WeaponFireRequest other
				&& shotSeq == other.shotSeq
				&& Arrays.equals(muzzleWorld, other.muzzleWorld)
				&& Arrays.equals(aimDir, other.aimDir)
				&& adsActive == other.adsActive
				&& mounted == other.mounted
				&& obstructionQ == other.obstructionQ;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				shotSeq, Arrays.hashCode(muzzleWorld), Arrays.hashCode(aimDir), adsActive, mounted, obstructionQ
			);
		}

		@Override
		public String toString() {
			return "WeaponFireRequest[shotSeq=" + shotSeq + ", muzzleWorld=" + Arrays.toString(muzzleWorld)
				+ ", aimDir=" + Arrays.toString(aimDir) + ", adsActive=" + adsActive
				+ ", mounted=" + mounted + ", obstructionQ=" + obstructionQ + "]";
		}
	}

	public record WeaponActionRequest(
		int action,
		byte preferredMagSlot
	) implements ClientMessage {
	}

	public record WeaponAttachSwapRequest(
		int weaponSlot,
		int slotKind,
		byte targetInvSlot
	) implements ClientMessage {
	}

	public record MagPackAction(
		int op,
		int magSlot,
		int boxSlot
	) implements ClientMessage {
	}

	public record PlayerStanceRequest(
		int targetStance,
		boolean fromSprint
	) implements ClientMessage {
	}

	public record WeaponObstructionSync(
		int obstructionQ,
		int ads01Q,
		int tacticalFlags
	) implements ClientMessage {
	}

	public static final int MOVEMENT_FLAG_SPRINTING = 1 << 0;
	public static final int MOVEMENT_FLAG_TAC_SPRINTING = 1 << 1;
	public static final int MOVEMENT_FLAG_HOLD_BREATH = 1 << 2;
	public static final int MOVEMENT_FLAG_ADS_HELD = 1 << 3;
	public static final int MOVEMENT_FLAG_MOUNTED = 1 << 4;

	public static final int MOVEMENT_EVENT_STATE_UPDATE = 0;
	public static final int MOVEMENT_EVENT_JUMP = 1;
	public static final int MOVEMENT_EVENT_ROLL = 2;
	public static final int MOVEMENT_EVENT_INSPECT = 3;
	public static final int MOVEMENT_EVENT_MELEE_BASH = 4;
	public static final int MOVEMENT_EVENT_HOLSTER_START = 5;
	public static final int MOVEMENT_EVENT_DRAW_START = 6;
	public static final int MOVEMENT_EVENT_MANTLE_1B = 7;
	public static final int MOVEMENT_EVENT_VAULT_1B = 8;
	public static final int MOVEMENT_EVENT_CLIMB_2B = 9;
	public static final int MOVEMENT_EVENT_PUNCH_AIR = 10;
	public static final int MOVEMENT_EVENT_PUNCH_HIT = 11;
	public static final int MOVEMENT_EVENT_MINE_BLOCK = 12;
	public static final int MOVEMENT_EVENT_GRENADE_PIN = 13;
	public static final int MOVEMENT_EVENT_GRENADE_COOK = 14;
	public static final int MOVEMENT_EVENT_GRENADE_CANCEL = 15;
	public static final int MOVEMENT_EVENT_BIPOD_DEPLOY = 16;
	public static final int MOVEMENT_EVENT_BIPOD_FOLD = 17;
	public static final int MAX_MOVEMENT_EVENT_KIND = MOVEMENT_EVENT_BIPOD_FOLD;

	public static final int GEAR_ACTION_EQUIP_HELMET = 0;
	public static final int GEAR_ACTION_UNEQUIP_HELMET = 1;
	public static final int GEAR_ACTION_EQUIP_VEST = 2;
	public static final int GEAR_ACTION_UNEQUIP_VEST = 3;
	public static final int GEAR_ACTION_SWAP_FRONT_PLATE = 4;
	public static final int GEAR_ACTION_SWAP_BACK_PLATE = 5;
	public static final int GEAR_ACTION_REMOVE_FRONT_PLATE = 6;
	public static final int GEAR_ACTION_REMOVE_BACK_PLATE = 7;
	public static final int GEAR_ACTION_OPEN_BACKPACK = 8;
	public static final int GEAR_ACTION_CLOSE_BACKPACK = 9;
	public static final int GEAR_ACTION_EQUIP_BACKPACK = 10;
	public static final int GEAR_ACTION_UNEQUIP_BACKPACK = 11;
	public static final int GEAR_ACTION_BACKPACK_MOVE = 12;
	public static final int GEAR_ACTION_TOGGLE_NVG = 13;
	public static final int GEAR_ACTION_CANCEL = 14;
	public static final int MAX_GEAR_ACTION_KIND = GEAR_ACTION_CANCEL;
	public static final int GEAR_ACTION_NONE = 255;
	public static final int GEAR_PARAM_CURSOR_SLOT = 255;
	public static final int GEAR_FLAG_CREATIVE_CURSOR_ITEM = 1;

	public static final int GEAR_FLAG_NVG_ACTIVE = 1 << 0;
	public static final int GEAR_FLAG_BACKPACK_OPEN = 1 << 1;
	public static final int GEAR_FLAG_FRONT_FLAP_OPEN = 1 << 2;
	public static final int GEAR_FLAG_BACK_FLAP_OPEN = 1 << 3;

	public static final int ARMOR_IMPACT_STOPPED = 0;
	public static final int ARMOR_IMPACT_PENETRATED = 1;
	public static final int ARMOR_IMPACT_RICOCHETED = 2;
	public static final int MAX_ARMOR_IMPACT_OUTCOME = ARMOR_IMPACT_RICOCHETED;
	public static final int MAX_ARMOR_MATERIAL_TAG = 3;
	public static final int MAX_BACKPACK_SLOTS = 30;

	public record GearActionRequest(
		int actionKind,
		int paramA,
		int paramB,
		int flags
	) implements ClientMessage {
	}

	public record PlayerMovementEvent(
		int movementFlags,
		int eventKind,
		byte rollDirXQ,
		byte rollDirZQ
	) implements ClientMessage {
	}

	public sealed interface ServerMessage permits
		VehicleSpawn, VehicleDespawn, VehicleState, ProjectileSpawn, ProjectileImpact,
		XRayHit, TurretDetach, SmokeCloud, BlockDecalBatch, MedicalState, CorpseRagdoll, SeatOccupancy,
		RagdollNpcBatch, RagdollNpcDespawn, VehicleHitDecal, VehicleCue,
		IndirectSolution, TacticalMapSnapshot, ProjectileUpdateBatch, BackblastEvent,
		SpotFeedback, MapTileChunk,
		UavLauncherState, UavSpawn, UavStateBatch, UavDespawn,
		BlastWaveEvent, GrenadeEvent, UavDropProjectile, FpvLinkTelemetry,
		FuelFirePatchSync, FiberFilamentSync,
		RadioUdpSession, RadioStateSync, RadioSpectrumSnapshot, RadioScanResult, EwJammerRadioSync,
		PeerUavVisualSync,
		BenchSnapshot, PlayerFallCue, PlayerImpactCue,
		MedicalDetailedState, MedicalInspectSnapshot, MedicalSessionAck, MedicalHoldSync, PeerMedicalVisualSync, CorpsePostMortemUpdate,
		WeaponStateSync, WeaponShotBroadcast, WeaponBulletImpact, WeaponBulletBounce,
		MagPackSessionSync, PlayerStanceSync, PlayerWeaponVisualSync, WeaponHitFeedback,
		PlayerStaminaSync, PlayerBodyAnimSync, PlayerVocalEvent, PlayerCombatFlinch,
		PlayerGearSync, BackpackContentsSync, ArmorImpactEvent {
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
		float rcwsPitchRad,
		int teamId
	) implements ServerMessage {
		public VehicleSpawn(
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
		) {
			this(
				vehicleId, specId, pos, yawRad, pitchRad, rollRad,
				turretYawRad, turretPitchRad, rcwsYawRad, rcwsPitchRad, 1
			);
		}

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
				&& Float.compare(rcwsPitchRad, other.rcwsPitchRad) == 0
				&& teamId == other.teamId;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				vehicleId, specId, Arrays.hashCode(pos), yawRad, pitchRad, rollRad,
				turretYawRad, turretPitchRad, rcwsYawRad, rcwsPitchRad, teamId
			);
		}

		@Override
		public String toString() {
			return "VehicleSpawn[vehicleId=" + vehicleId + ", specId=" + specId
				+ ", pos=" + Arrays.toString(pos) + ", yawRad=" + yawRad + ", teamId=" + teamId + "]";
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
		long destroyedDecoMask,
		int extFlags,
		float deployProgress,
		float steerAngleRad,
		float podReloadProgress,
		int activeChargeIndex,
		int remainingSalvoRounds,
		long rocketTubeMask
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
				mgReloadProgress, eraDepletedMask, repairProgress, lrfZeroM, 0L,
				0, 0.0f, 0.0f, 0.0f, 0, 0, 0L
			);
		}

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
			Optional<Float> lrfZeroM,
			long destroyedDecoMask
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
				mgReloadProgress, eraDepletedMask, repairProgress, lrfZeroM, destroyedDecoMask,
				0, 0.0f, 0.0f, 0.0f, 0, 0, 0L
			);
		}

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
			Optional<Float> lrfZeroM,
			long destroyedDecoMask,
			int extFlags,
			float deployProgress,
			float steerAngleRad,
			float podReloadProgress,
			int activeChargeIndex,
			int remainingSalvoRounds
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
				mgReloadProgress, eraDepletedMask, repairProgress, lrfZeroM, destroyedDecoMask,
				extFlags, deployProgress, steerAngleRad, podReloadProgress, activeChargeIndex, remainingSalvoRounds,
				0L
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
				&& destroyedDecoMask == other.destroyedDecoMask
				&& extFlags == other.extFlags
				&& Float.compare(deployProgress, other.deployProgress) == 0
				&& Float.compare(steerAngleRad, other.steerAngleRad) == 0
				&& Float.compare(podReloadProgress, other.podReloadProgress) == 0
				&& activeChargeIndex == other.activeChargeIndex
				&& remainingSalvoRounds == other.remainingSalvoRounds
				&& rocketTubeMask == other.rocketTubeMask;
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
				eraDepletedMask, repairProgress, lrfZeroM, destroyedDecoMask,
				extFlags, deployProgress, steerAngleRad, podReloadProgress, activeChargeIndex, remainingSalvoRounds,
				rocketTubeMask
			);
		}

		@Override
		public String toString() {
			return "VehicleState[vehicleId=" + vehicleId + ", tick=" + tick
				+ ", pos=" + Arrays.toString(pos) + ", flags=0x" + Integer.toHexString(flags)
				+ ", extFlags=0x" + Integer.toHexString(extFlags) + "]";
		}
	}

	public record ProjectileSpawn(
		int projectileId,
		int ownerVehicleId,
		String shellId,
		double[] origin,
		float[] velocity,
		float caliberMm,
		float dragCoeff,
		float motorBurnS,
		float motorAccelMps2,
		int guidanceMode,
		String projectileModelId,
		float renderScale
	) implements ServerMessage {
		public ProjectileSpawn(
			int projectileId,
			int ownerVehicleId,
			String shellId,
			double[] origin,
			float[] velocity,
			float caliberMm
		) {
			this(
				projectileId, ownerVehicleId, shellId, origin, velocity, caliberMm,
				caliberMm >= 40.0f ? 0.00018f : 0.00045f, 0.0f, 0.0f, 0, "", 1.0f
			);
		}

		public ProjectileSpawn {
			Objects.requireNonNull(shellId, "shellId");
			origin = copyVec3(origin, "origin");
			velocity = copyVec3(velocity, "velocity");
			Objects.requireNonNull(projectileModelId, "projectileModelId");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof ProjectileSpawn other
				&& projectileId == other.projectileId
				&& ownerVehicleId == other.ownerVehicleId
				&& shellId.equals(other.shellId)
				&& Arrays.equals(origin, other.origin)
				&& Arrays.equals(velocity, other.velocity)
				&& Float.compare(caliberMm, other.caliberMm) == 0
				&& Float.compare(dragCoeff, other.dragCoeff) == 0
				&& Float.compare(motorBurnS, other.motorBurnS) == 0
				&& Float.compare(motorAccelMps2, other.motorAccelMps2) == 0
				&& guidanceMode == other.guidanceMode
				&& projectileModelId.equals(other.projectileModelId)
				&& Float.compare(renderScale, other.renderScale) == 0;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				projectileId, ownerVehicleId, shellId,
				Arrays.hashCode(origin), Arrays.hashCode(velocity), caliberMm,
				dragCoeff, motorBurnS, motorAccelMps2, guidanceMode, projectileModelId, renderScale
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
		Optional<Integer> hitVehicleId,
		float[] inDir,
		float caliberMm,
		float tntEqKg
	) implements ServerMessage {
		public ProjectileImpact(
			int projectileId,
			double[] pos,
			float[] normal,
			ImpactKind kind,
			Optional<Integer> hitVehicleId
		) {
			this(projectileId, pos, normal, kind, hitVehicleId, new float[] {0.0f, -1.0f, 0.0f}, 0.0f, 0.0f);
		}

		public ProjectileImpact {
			pos = copyVec3(pos, "pos");
			normal = copyVec3(normal, "normal");
			Objects.requireNonNull(kind, "kind");
			hitVehicleId = Objects.requireNonNull(hitVehicleId, "hitVehicleId");
			inDir = copyVec3(inDir, "inDir");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof ProjectileImpact other
				&& projectileId == other.projectileId
				&& Arrays.equals(pos, other.pos)
				&& Arrays.equals(normal, other.normal)
				&& kind == other.kind
				&& hitVehicleId.equals(other.hitVehicleId)
				&& Arrays.equals(inDir, other.inDir)
				&& Float.compare(caliberMm, other.caliberMm) == 0
				&& Float.compare(tntEqKg, other.tntEqKg) == 0;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				projectileId, Arrays.hashCode(pos), Arrays.hashCode(normal), kind, hitVehicleId,
				Arrays.hashCode(inDir), caliberMm, tntEqKg
			);
		}

		@Override
		public String toString() {
			return "ProjectileImpact[projectileId=" + projectileId + ", kind=" + kind
				+ ", hitVehicleId=" + hitVehicleId + ", caliberMm=" + caliberMm
				+ ", tntEqKg=" + tntEqKg + "]";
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

	public record Footprint(int id, double x, double y, double z, float yaw,
			int groundY, boolean right, boolean partial, int born) {
	}

	public record TrailDelta(int generation, int sequence, int clock, boolean reset,
			List<Footprint> add, List<Integer> remove) {
		public TrailDelta {
			add = List.copyOf(add);
			remove = List.copyOf(remove);
		}
	}

	/** Optional channel. Not a sector0:v1 message or action. */
	public record EnvironmentSnapshot(int generation, int sequence, int decor, List<EnvironmentCloud> clouds) {
		public EnvironmentSnapshot {
			clouds = List.copyOf(clouds);
		}
	}

	public record EnvironmentCloud(SmokeCloud event, int ageTicks, Optional<byte[]> density) {
		public EnvironmentCloud {
			Objects.requireNonNull(event);
			density = density.map(byte[]::clone);
		}

		@Override
		public Optional<byte[]> density() {
			return density.map(byte[]::clone);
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

	public record PlayerImpactCue(int entityId, int corpseId, int eventSeq, BodyZone zone, int side) implements ServerMessage {}
	public record PlayerFallCue(int entityId, BodyZone zone, int side, int u, int v, boolean upright) implements ServerMessage {}

	public static final int CORPSE_HIT_ZONE_UNKNOWN = 0xFF;
	public static final int MAX_STAGGER_VARIANT = 17;
	public static final int STAGGER_COUNT = 18;

	/** Snapshot ages are milliseconds. 60000 removes the exact body. */
	public record CorpseBinding(int corpseId, int ageMs, int eventSeq, float yawRad, boolean prone, int destroyedMask, int stagger, int mutilationMask) {
		public CorpseBinding(int corpseId, int ageMs, int eventSeq, float yawRad, boolean prone, int destroyedMask, int stagger) {
			this(corpseId, ageMs, eventSeq, yawRad, prone, destroyedMask, stagger, 0);
		}
		public CorpseBinding(int corpseId, int ageMs, int eventSeq, float yawRad, boolean prone, int destroyedMask) {
			this(corpseId, ageMs, eventSeq, yawRad, prone, destroyedMask, -1, 0);
		}
	}

	public record CorpseRagdoll(
		int entityId,
		double[] pos,
		float[] impulse,
		DismembermentKind dismemberment,
		Optional<BodyZone> destroyedZone,
		boolean spawnBloodPool,
		Optional<CorpseBinding> binding
	) implements ServerMessage {
		public CorpseRagdoll(int entityId, double[] pos, float[] impulse, DismembermentKind kind,
			Optional<BodyZone> zone, boolean pool) {
			this(entityId, pos, impulse, kind, zone, pool, Optional.empty());
		}

		public CorpseRagdoll {
			Objects.requireNonNull(binding, "binding");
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
				&& spawnBloodPool == other.spawnBloodPool && binding.equals(other.binding);
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				entityId, Arrays.hashCode(pos), Arrays.hashCode(impulse),
				dismemberment, destroyedZone, spawnBloodPool, binding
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

	public static final int NPC_HELMET_VISUAL_NONE = 0;
	public static final int NPC_HELMET_VISUAL_6B47 = 1;
	public static final int NPC_HELMET_VISUAL_FAST = 2;
	public static final int MAX_NPC_HELMET_VISUAL = NPC_HELMET_VISUAL_FAST;

	public static final int NPC_VEST_VISUAL_NONE = 0;
	public static final int NPC_VEST_VISUAL_6B45 = 1;
	public static final int NPC_VEST_VISUAL_JPC = 2;
	public static final int MAX_NPC_VEST_VISUAL = NPC_VEST_VISUAL_JPC;

	public static final int NPC_WEAPON_VISUAL_NONE = 0;
	public static final int NPC_WEAPON_VISUAL_AK12 = 1;
	public static final int NPC_WEAPON_VISUAL_M4A1 = 2;
	public static final int NPC_WEAPON_VISUAL_AWM = 3;
	public static final int NPC_WEAPON_VISUAL_SVDS = 4;
	public static final int NPC_WEAPON_VISUAL_GLOCK17 = 5;
	public static final int NPC_WEAPON_VISUAL_DEAGLE = 6;
	public static final int MAX_NPC_WEAPON_VISUAL = NPC_WEAPON_VISUAL_DEAGLE;

	public static final int NPC_AI_FLAG_CROUCHING = 1 << 0;
	public static final int NPC_AI_FLAG_AIMING = 1 << 1;
	public static final int NPC_AI_FLAG_FIRING = 1 << 2;
	public static final int NPC_AI_FLAG_SPRINTING = 1 << 3;
	public static final int NPC_AI_FLAG_RELOADING = 1 << 4;
	public static final int NPC_AI_FLAG_LIMPING = 1 << 5;
	public static final int NPC_AI_FLAG_DOWNED = 1 << 6;
	public static final int NPC_AI_FLAG_FLASHLIGHT = 1 << 7;

	public static final int NPC_AI_EXT_HEALING = 1 << 0;
	public static final int NPC_AI_EXT_THROWING_GRENADE = 1 << 1;
	public static final int NPC_AI_EXT_PEEK_LEFT = 1 << 2;
	public static final int NPC_AI_EXT_PEEK_RIGHT = 1 << 3;
	public static final int NPC_AI_EXT_MED_SHIFT = 4;
	public static final int NPC_AI_EXT_MED_MASK = 0b11 << 4;
	public static final int NPC_AI_EXT_MED_BANDAGE = 0;
	public static final int NPC_AI_EXT_MED_TOURNIQUET = 1;
	public static final int NPC_AI_EXT_MED_PAINKILLER = 2;
	public static final int NPC_AI_EXT_THROW_SMOKE = 1 << 4;

	public static final int NPC_SKIN_VISUAL_DEFAULT = 0;
	public static final int NPC_SKIN_VISUAL_RU_RATNIK = 1;
	public static final int NPC_SKIN_VISUAL_NATO_PMC = 2;
	public static final int NPC_SKIN_VISUAL_BANDIT = 3;
	public static final int MAX_NPC_SKIN_VISUAL = NPC_SKIN_VISUAL_BANDIT;

	public record NpcFall(int generation, int ageMs, int stagger) {}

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
		int eventSeq,
		int helmetVisualId,
		int vestVisualId,
		int weaponVisualId,
		int aiFlags,
		Optional<NpcFall> fall,
		int aiExtFlags,
		int skinVisualId,
		int mutilationMask
	) {
		public RagdollNpcEntry(int npcId, double[] pos, float[] vel, float yawRad, NpcPosture posture,
				float leanDirRad, float animProgress, int destroyedZonesMask, float[] impulse, int eventSeq,
				int helmetVisualId, int vestVisualId, int weaponVisualId, int aiFlags, Optional<NpcFall> fall,
				int aiExtFlags, int skinVisualId) {
			this(npcId, pos, vel, yawRad, posture, leanDirRad, animProgress, destroyedZonesMask,
				impulse, eventSeq, helmetVisualId, vestVisualId, weaponVisualId, aiFlags, fall, aiExtFlags, skinVisualId, 0);
		}

		public RagdollNpcEntry(int npcId, double[] pos, float[] vel, float yawRad, NpcPosture posture,
				float leanDirRad, float animProgress, int destroyedZonesMask, float[] impulse, int eventSeq,
				int helmetVisualId, int vestVisualId, int weaponVisualId, int aiFlags, Optional<NpcFall> fall) {
			this(npcId, pos, vel, yawRad, posture, leanDirRad, animProgress, destroyedZonesMask,
				impulse, eventSeq, helmetVisualId, vestVisualId, weaponVisualId, aiFlags, fall, 0, 0, 0);
		}

		public RagdollNpcEntry(int npcId, double[] pos, float[] vel, float yawRad, NpcPosture posture,
				float leanDirRad, float animProgress, int destroyedZonesMask, float[] impulse, int eventSeq,
				int helmetVisualId, int vestVisualId, int weaponVisualId, int aiFlags) {
			this(npcId, pos, vel, yawRad, posture, leanDirRad, animProgress, destroyedZonesMask,
				impulse, eventSeq, helmetVisualId, vestVisualId, weaponVisualId, aiFlags, Optional.empty(), 0, 0, 0);
		}

		public RagdollNpcEntry(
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
			this(npcId, pos, vel, yawRad, posture, leanDirRad, animProgress, destroyedZonesMask, impulse, eventSeq, 0, 0, 0, 0);
		}

		public RagdollNpcEntry(
			int npcId,
			double[] pos,
			float[] vel,
			float yawRad,
			NpcPosture posture,
			float leanDirRad,
			float animProgress,
			int destroyedZonesMask,
			float[] impulse,
			int eventSeq,
			int helmetVisualId,
			int vestVisualId
		) {
			this(npcId, pos, vel, yawRad, posture, leanDirRad, animProgress, destroyedZonesMask, impulse, eventSeq, helmetVisualId, vestVisualId, 0, 0);
		}

		public RagdollNpcEntry {
			Objects.requireNonNull(fall, "fall");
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
				&& eventSeq == other.eventSeq
				&& helmetVisualId == other.helmetVisualId
				&& vestVisualId == other.vestVisualId
				&& weaponVisualId == other.weaponVisualId
				&& aiFlags == other.aiFlags
				&& fall.equals(other.fall)
				&& aiExtFlags == other.aiExtFlags
				&& skinVisualId == other.skinVisualId
				&& mutilationMask == other.mutilationMask;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				npcId, Arrays.hashCode(pos), Arrays.hashCode(vel), yawRad,
				posture, leanDirRad, animProgress, destroyedZonesMask,
				Arrays.hashCode(impulse), eventSeq, helmetVisualId, vestVisualId,
				weaponVisualId, aiFlags, fall, aiExtFlags, skinVisualId, mutilationMask
			);
		}

		@Override
		public String toString() {
			return "RagdollNpcEntry[npcId=" + npcId + ", pos=" + Arrays.toString(pos)
				+ ", posture=" + posture + ", animProgress=" + animProgress
				+ ", destroyedZonesMask=0x" + Integer.toHexString(destroyedZonesMask)
				+ ", eventSeq=" + eventSeq
				+ ", helmet=" + helmetVisualId + ", vest=" + vestVisualId + "]";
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
		ImpactKind kind,
		float[] localDir,
		int shellStyle
	) implements ServerMessage {
		public static final int SHELL_STYLE_KINETIC_AP = 0;
		public static final int SHELL_STYLE_HEAT = 1;
		public static final int SHELL_STYLE_HE_BLAST = 2;
		public static final int SHELL_STYLE_AUTOCANNON_BULLET = 3;

		public VehicleHitDecal(
			int vehicleId,
			String parentBone,
			float[] localPos,
			float[] localNormal,
			float caliberMm,
			ImpactKind kind
		) {
			this(
				vehicleId, parentBone, localPos, localNormal, caliberMm, kind,
				new float[] {0.0f, 0.0f, -1.0f}, SHELL_STYLE_KINETIC_AP
			);
		}

		public VehicleHitDecal {
			Objects.requireNonNull(parentBone, "parentBone");
			localPos = copyVec3(localPos, "localPos");
			localNormal = copyVec3(localNormal, "localNormal");
			Objects.requireNonNull(kind, "kind");
			localDir = copyVec3(localDir, "localDir");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof VehicleHitDecal other
				&& vehicleId == other.vehicleId
				&& parentBone.equals(other.parentBone)
				&& Arrays.equals(localPos, other.localPos)
				&& Arrays.equals(localNormal, other.localNormal)
				&& Float.compare(caliberMm, other.caliberMm) == 0
				&& kind == other.kind
				&& Arrays.equals(localDir, other.localDir)
				&& shellStyle == other.shellStyle;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				vehicleId, parentBone, Arrays.hashCode(localPos), Arrays.hashCode(localNormal),
				caliberMm, kind, Arrays.hashCode(localDir), shellStyle
			);
		}

		@Override
		public String toString() {
			return "VehicleHitDecal[vehicleId=" + vehicleId + ", parentBone=" + parentBone
				+ ", caliberMm=" + caliberMm + ", kind=" + kind + ", shellStyle=" + shellStyle + "]";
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

	public record MrsiRoundPlan(
		int chargeIdx,
		float pitchRad,
		float fireDelayS,
		float flightTimeS
	) {
	}

	public record IndirectSolution(
		int vehicleId,
		boolean feasible,
		int rejectReason,
		int resolvedCharge,
		float targetYawRad,
		float targetPitchRad,
		float flightTimeS,
		float apexY,
		float dispLongM,
		float dispLatM,
		float aimBloom,
		Optional<double[]> obstacleHit,
		List<MrsiRoundPlan> mrsiSchedule,
		float salvoFirstImpactS,
		float salvoLastImpactS
	) implements ServerMessage {
		public IndirectSolution {
			Objects.requireNonNull(obstacleHit, "obstacleHit");
			obstacleHit = obstacleHit.map(pt -> copyVec3(pt, "obstacleHit"));
			mrsiSchedule = List.copyOf(Objects.requireNonNull(mrsiSchedule, "mrsiSchedule"));
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof IndirectSolution other
				&& vehicleId == other.vehicleId
				&& feasible == other.feasible
				&& rejectReason == other.rejectReason
				&& resolvedCharge == other.resolvedCharge
				&& Float.compare(targetYawRad, other.targetYawRad) == 0
				&& Float.compare(targetPitchRad, other.targetPitchRad) == 0
				&& Float.compare(flightTimeS, other.flightTimeS) == 0
				&& Float.compare(apexY, other.apexY) == 0
				&& Float.compare(dispLongM, other.dispLongM) == 0
				&& Float.compare(dispLatM, other.dispLatM) == 0
				&& Float.compare(aimBloom, other.aimBloom) == 0
				&& optDoubleArrayEqual(obstacleHit, other.obstacleHit)
				&& mrsiSchedule.equals(other.mrsiSchedule)
				&& Float.compare(salvoFirstImpactS, other.salvoFirstImpactS) == 0
				&& Float.compare(salvoLastImpactS, other.salvoLastImpactS) == 0;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				vehicleId, feasible, rejectReason, resolvedCharge,
				targetYawRad, targetPitchRad, flightTimeS, apexY,
				dispLongM, dispLatM, aimBloom, optDoubleArrayHash(obstacleHit),
				mrsiSchedule, salvoFirstImpactS, salvoLastImpactS
			);
		}

		@Override
		public String toString() {
			return "IndirectSolution[vehicleId=" + vehicleId + ", feasible=" + feasible
				+ ", rejectReason=" + rejectReason + ", flightTimeS=" + flightTimeS + "]";
		}
	}

	public record MapBlip(
		int id,
		int team,
		int unitKind,
		double[] pos,
		float yawRad,
		float remainingS
	) {
		public MapBlip {
			pos = copyVec3(pos, "pos");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof MapBlip other
				&& id == other.id
				&& team == other.team
				&& unitKind == other.unitKind
				&& Arrays.equals(pos, other.pos)
				&& Float.compare(yawRad, other.yawRad) == 0
				&& Float.compare(remainingS, other.remainingS) == 0;
		}

		@Override
		public int hashCode() {
			return Objects.hash(id, team, unitKind, Arrays.hashCode(pos), yawRad, remainingS);
		}

		@Override
		public String toString() {
			return "MapBlip[id=" + id + ", team=" + team + ", pos=" + Arrays.toString(pos) + "]";
		}
	}

	public record LaserSpotBlip(
		int spotterId,
		double[] pos,
		float remainingS
	) {
		public LaserSpotBlip {
			pos = copyVec3(pos, "pos");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof LaserSpotBlip other
				&& spotterId == other.spotterId
				&& Arrays.equals(pos, other.pos)
				&& Float.compare(remainingS, other.remainingS) == 0;
		}

		@Override
		public int hashCode() {
			return Objects.hash(spotterId, Arrays.hashCode(pos), remainingS);
		}

		@Override
		public String toString() {
			return "LaserSpotBlip[spotterId=" + spotterId + ", pos=" + Arrays.toString(pos) + "]";
		}
	}

	public record TacticalMapSnapshot(
		int serverTick,
		List<MapBlip> blips,
		List<LaserSpotBlip> laserSpots
	) implements ServerMessage {
		public TacticalMapSnapshot {
			blips = List.copyOf(Objects.requireNonNull(blips, "blips"));
			laserSpots = List.copyOf(Objects.requireNonNull(laserSpots, "laserSpots"));
		}
	}

	public record ProjectileUpdateEntry(
		int projectileId,
		double[] pos,
		float[] vel,
		int flightPhase
	) {
		public ProjectileUpdateEntry {
			pos = copyVec3(pos, "pos");
			vel = copyVec3(vel, "vel");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof ProjectileUpdateEntry other
				&& projectileId == other.projectileId
				&& Arrays.equals(pos, other.pos)
				&& Arrays.equals(vel, other.vel)
				&& flightPhase == other.flightPhase;
		}

		@Override
		public int hashCode() {
			return Objects.hash(projectileId, Arrays.hashCode(pos), Arrays.hashCode(vel), flightPhase);
		}

		@Override
		public String toString() {
			return "ProjectileUpdateEntry[projectileId=" + projectileId
				+ ", pos=" + Arrays.toString(pos) + ", flightPhase=" + flightPhase + "]";
		}
	}

	public record ProjectileUpdateBatch(List<ProjectileUpdateEntry> updates) implements ServerMessage {
		public ProjectileUpdateBatch {
			updates = List.copyOf(Objects.requireNonNull(updates, "updates"));
		}
	}

	public record BackblastEvent(
		int vehicleId,
		double[] origin,
		float[] dir,
		float lengthM,
		float halfAngleDeg,
		float intensity
	) implements ServerMessage {
		public BackblastEvent {
			origin = copyVec3(origin, "origin");
			dir = copyVec3(dir, "dir");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof BackblastEvent other
				&& vehicleId == other.vehicleId
				&& Arrays.equals(origin, other.origin)
				&& Arrays.equals(dir, other.dir)
				&& Float.compare(lengthM, other.lengthM) == 0
				&& Float.compare(halfAngleDeg, other.halfAngleDeg) == 0
				&& Float.compare(intensity, other.intensity) == 0;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				vehicleId, Arrays.hashCode(origin), Arrays.hashCode(dir),
				lengthM, halfAngleDeg, intensity
			);
		}

		@Override
		public String toString() {
			return "BackblastEvent[vehicleId=" + vehicleId + ", lengthM=" + lengthM + "]";
		}
	}

	public record SpotFeedback(
		boolean hit,
		float cooldownS,
		Optional<Integer> targetId,
		Optional<double[]> targetPos
	) implements ServerMessage {
		public SpotFeedback {
			targetId = Objects.requireNonNull(targetId, "targetId");
			Objects.requireNonNull(targetPos, "targetPos");
			targetPos = targetPos.map(pt -> copyVec3(pt, "targetPos"));
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof SpotFeedback other
				&& hit == other.hit
				&& Float.compare(cooldownS, other.cooldownS) == 0
				&& targetId.equals(other.targetId)
				&& optDoubleArrayEqual(targetPos, other.targetPos);
		}

		@Override
		public int hashCode() {
			return Objects.hash(hit, cooldownS, targetId, optDoubleArrayHash(targetPos));
		}

		@Override
		public String toString() {
			return "SpotFeedback[hit=" + hit + ", cooldownS=" + cooldownS + ", targetId=" + targetId + "]";
		}
	}

	public record MapTileChunk(
		int tileX,
		int tileZ,
		int revision,
		int stepBlocks,
		int sideCells,
		byte[] zlibPayload
	) implements ServerMessage {
		public MapTileChunk {
			zlibPayload = Objects.requireNonNull(zlibPayload, "zlibPayload").clone();
		}

		@Override
		public byte[] zlibPayload() {
			return zlibPayload.clone();
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof MapTileChunk other
				&& tileX == other.tileX
				&& tileZ == other.tileZ
				&& revision == other.revision
				&& stepBlocks == other.stepBlocks
				&& sideCells == other.sideCells
				&& Arrays.equals(zlibPayload, other.zlibPayload);
		}

		@Override
		public int hashCode() {
			return Objects.hash(tileX, tileZ, revision, stepBlocks, sideCells, Arrays.hashCode(zlibPayload));
		}

		@Override
		public String toString() {
			return "MapTileChunk[tileX=" + tileX + ", tileZ=" + tileZ
				+ ", revision=" + revision + ", payloadBytes=" + zlibPayload.length + "]";
		}
	}

	public record BlastWaveEvent(
		double[] origin,
		float tntEqKg,
		float[] dir,
		float directivity,
		int sourceKind,
		float maxRadiusM,
		int emittedTick
	) implements ServerMessage {
		public static final int SOURCE_EXPLOSION = 0;
		public static final int SOURCE_CANNON_MUZZLE = 1;
		public static final int SOURCE_BACKBLAST = 2;
		public static final int SOURCE_RATO_LAUNCH = 3;
		public static final int SOURCE_SHAHED_DETONATION = 4;
		public static final int SOURCE_GRENADE_BLAST = 5;

		public BlastWaveEvent {
			origin = copyVec3(origin, "origin");
			dir = copyVec3(dir, "dir");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof BlastWaveEvent other
				&& Arrays.equals(origin, other.origin)
				&& Float.compare(tntEqKg, other.tntEqKg) == 0
				&& Arrays.equals(dir, other.dir)
				&& Float.compare(directivity, other.directivity) == 0
				&& sourceKind == other.sourceKind
				&& Float.compare(maxRadiusM, other.maxRadiusM) == 0
				&& emittedTick == other.emittedTick;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				Arrays.hashCode(origin), tntEqKg, Arrays.hashCode(dir),
				directivity, sourceKind, maxRadiusM, emittedTick
			);
		}

		@Override
		public String toString() {
			return "BlastWaveEvent[origin=" + Arrays.toString(origin)
				+ ", tntEqKg=" + tntEqKg + ", sourceKind=" + sourceKind
				+ ", maxRadiusM=" + maxRadiusM + ", emittedTick=" + emittedTick + "]";
		}
	}

	public record RadioUdpSession(
		int udpPort,
		long sessionToken,
		int sampleRateHz,
		int frameMs
	) implements ServerMessage {
	}

	public record VehicleRadioVisual(
		int vehicleId,
		boolean powerOn,
		int freqKhz,
		float vol01,
		boolean scanning
	) {
	}

	public record PeerRadioVisual(
		int entityId,
		boolean radioHeld,
		boolean radioPower,
		int handheldVolU8,
		boolean txActive,
		boolean jammerHeld
	) {
	}

	public record RadioStateSync(
		boolean handheldPresent,
		boolean handheldPower,
		int handheldFreqKhz,
		float handheldVol,
		boolean handheldSquelch,
		boolean handheldTx,
		boolean handheldScanning,
		List<VehicleRadioVisual> nearbyVehicleRadios,
		List<PeerRadioVisual> activePeersTx
	) implements ServerMessage {
		public RadioStateSync {
			nearbyVehicleRadios = List.copyOf(Objects.requireNonNull(nearbyVehicleRadios, "nearbyVehicleRadios"));
			activePeersTx = List.copyOf(Objects.requireNonNull(activePeersTx, "activePeersTx"));
		}
	}

	public record SpectrumPeak(
		int freqKhz,
		int strengthU8,
		int kind
	) {
	}

	public record JammedBand(
		int centerKhz,
		int halfBwKhz,
		int intensityU8
	) {
	}

	public record RadioSpectrumSnapshot(
		int deviceKind,
		float signalQ,
		float detune01,
		float jammer01,
		int rxKind,
		List<SpectrumPeak> peaks,
		List<JammedBand> jammedBands
	) implements ServerMessage {
		public RadioSpectrumSnapshot {
			peaks = List.copyOf(Objects.requireNonNull(peaks, "peaks"));
			jammedBands = List.copyOf(Objects.requireNonNull(jammedBands, "jammedBands"));
		}
	}

	public record RadioScanResult(
		int target,
		int state,
		int currentFreqKhz
	) implements ServerMessage {
	}

	public record EwJammerEntry(
		int jammerId,
		int ownerEntityId,
		int teamId,
		int placementMode,
		boolean active,
		int jamMode,
		int centerFreqKhz,
		int halfBwKhz,
		double[] pos,
		float yawRad,
		int attachVehicleId,
		String attachBone,
		float[] attachLocalPos,
		float[] attachLocalNormal,
		float radiusM,
		float batteryRatio,
		float hpRatio,
		boolean justDestroyed
	) {
		public EwJammerEntry {
			pos = copyVec3(pos, "pos");
			Objects.requireNonNull(attachBone, "attachBone");
			attachLocalPos = copyVec3(attachLocalPos, "attachLocalPos");
			attachLocalNormal = copyVec3(attachLocalNormal, "attachLocalNormal");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof EwJammerEntry other
				&& jammerId == other.jammerId
				&& ownerEntityId == other.ownerEntityId
				&& teamId == other.teamId
				&& placementMode == other.placementMode
				&& active == other.active
				&& jamMode == other.jamMode
				&& centerFreqKhz == other.centerFreqKhz
				&& halfBwKhz == other.halfBwKhz
				&& Arrays.equals(pos, other.pos)
				&& Float.compare(yawRad, other.yawRad) == 0
				&& attachVehicleId == other.attachVehicleId
				&& attachBone.equals(other.attachBone)
				&& Arrays.equals(attachLocalPos, other.attachLocalPos)
				&& Arrays.equals(attachLocalNormal, other.attachLocalNormal)
				&& Float.compare(radiusM, other.radiusM) == 0
				&& Float.compare(batteryRatio, other.batteryRatio) == 0
				&& Float.compare(hpRatio, other.hpRatio) == 0
				&& justDestroyed == other.justDestroyed;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				jammerId, ownerEntityId, teamId, placementMode, active, jamMode,
				centerFreqKhz, halfBwKhz, Arrays.hashCode(pos), yawRad,
				attachVehicleId, attachBone, Arrays.hashCode(attachLocalPos),
				Arrays.hashCode(attachLocalNormal), radiusM, batteryRatio, hpRatio, justDestroyed
			);
		}

		@Override
		public String toString() {
			return "EwJammerEntry[jammerId=" + jammerId + ", teamId=" + teamId
				+ ", placementMode=" + placementMode + ", active=" + active
				+ ", jamMode=" + jamMode + ", centerFreqKhz=" + centerFreqKhz + "]";
		}
	}

	public record EwJammerRadioSync(List<EwJammerEntry> jammers) implements ServerMessage {
		public EwJammerRadioSync {
			jammers = List.copyOf(Objects.requireNonNull(jammers, "jammers"));
		}
	}

	public record UavWaypointEntry(
		double x,
		double z,
		float cruiseAltM
	) {
	}

	public record UavLauncherInteract(
		int launcherId,
		int action,
		float targetYawRad
	) implements ClientMessage {
	}

	public record UavLaunchOrder(
		int launcherId,
		String uavSpecId,
		int terminalMode,
		float defaultCruiseAltM,
		float diveAngleDeg,
		float orbitRadiusM,
		List<UavWaypointEntry> waypoints,
		double[] targetPos
	) implements ClientMessage {
		public UavLaunchOrder {
			Objects.requireNonNull(uavSpecId, "uavSpecId");
			waypoints = List.copyOf(Objects.requireNonNull(waypoints, "waypoints"));
			targetPos = copyVec3(targetPos, "targetPos");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof UavLaunchOrder other
				&& launcherId == other.launcherId
				&& uavSpecId.equals(other.uavSpecId)
				&& terminalMode == other.terminalMode
				&& Float.compare(defaultCruiseAltM, other.defaultCruiseAltM) == 0
				&& Float.compare(diveAngleDeg, other.diveAngleDeg) == 0
				&& Float.compare(orbitRadiusM, other.orbitRadiusM) == 0
				&& waypoints.equals(other.waypoints)
				&& Arrays.equals(targetPos, other.targetPos);
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				launcherId, uavSpecId, terminalMode, defaultCruiseAltM,
				diveAngleDeg, orbitRadiusM, waypoints, Arrays.hashCode(targetPos)
			);
		}

		@Override
		public String toString() {
			return "UavLaunchOrder[launcherId=" + launcherId + ", uavSpecId=" + uavSpecId
				+ ", terminalMode=" + terminalMode + ", waypoints=" + waypoints.size() + "]";
		}
	}

	public record UavCommand(
		int uavId,
		int action,
		Optional<double[]> newTargetPos
	) implements ClientMessage {
		public UavCommand {
			Objects.requireNonNull(newTargetPos, "newTargetPos");
			newTargetPos = newTargetPos.map(pt -> copyVec3(pt, "newTargetPos"));
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof UavCommand other
				&& uavId == other.uavId
				&& action == other.action
				&& optDoubleArrayEqual(newTargetPos, other.newTargetPos);
		}

		@Override
		public int hashCode() {
			return Objects.hash(uavId, action, optDoubleArrayHash(newTargetPos));
		}

		@Override
		public String toString() {
			return "UavCommand[uavId=" + uavId + ", action=" + action + "]";
		}
	}

	public record ThrowGrenade(
		String grenadeId,
		int action,
		double[] eyePos,
		float[] throwDir
	) implements ClientMessage {
		public ThrowGrenade {
			Objects.requireNonNull(grenadeId, "grenadeId");
			eyePos = copyVec3(eyePos, "eyePos");
			throwDir = copyVec3(throwDir, "throwDir");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof ThrowGrenade other
				&& grenadeId.equals(other.grenadeId)
				&& action == other.action
				&& Arrays.equals(eyePos, other.eyePos)
				&& Arrays.equals(throwDir, other.throwDir);
		}

		@Override
		public int hashCode() {
			return Objects.hash(grenadeId, action, Arrays.hashCode(eyePos), Arrays.hashCode(throwDir));
		}

		@Override
		public String toString() {
			return "ThrowGrenade[grenadeId=" + grenadeId + ", action=" + action + "]";
		}
	}

	public record UavEquipmentAction(
		int action,
		int targetUavId,
		double[] eyePos,
		float[] lookDir,
		String droneId,
		boolean batteryInstalled,
		String payloadId,
		boolean fiberSpool
	) implements ClientMessage {
		public UavEquipmentAction {
			eyePos = copyVec3(eyePos, "eyePos");
			lookDir = copyVec3(lookDir, "lookDir");
			Objects.requireNonNull(droneId, "droneId");
			Objects.requireNonNull(payloadId, "payloadId");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof UavEquipmentAction other
				&& action == other.action
				&& targetUavId == other.targetUavId
				&& Arrays.equals(eyePos, other.eyePos)
				&& Arrays.equals(lookDir, other.lookDir)
				&& droneId.equals(other.droneId)
				&& batteryInstalled == other.batteryInstalled
				&& payloadId.equals(other.payloadId)
				&& fiberSpool == other.fiberSpool;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				action, targetUavId, Arrays.hashCode(eyePos), Arrays.hashCode(lookDir),
				droneId, batteryInstalled, payloadId, fiberSpool
			);
		}

		@Override
		public String toString() {
			return "UavEquipmentAction[action=" + action + ", targetUavId=" + targetUavId
				+ ", droneId=" + droneId + ", batteryInstalled=" + batteryInstalled
				+ ", payloadId=" + payloadId + ", fiberSpool=" + fiberSpool + "]";
		}
	}

	public record FpvControlInput(
		int uavId,
		int seq,
		int flightMode,
		float throttle,
		float pitch,
		float roll,
		float yaw,
		float camTiltDeg,
		int flags
	) implements ClientMessage {
	}

	public record UavGimbalControl(
		int uavId,
		float gimbalYawRad,
		float gimbalPitchRad,
		int zoomIndex,
		int sensorMode,
		int action
	) implements ClientMessage {
	}

	public record UavPayloadDrop(
		int uavId,
		int slotIndex
	) implements ClientMessage {
	}

	public record UavCameraSwitch(
		int action,
		int uavId
	) implements ClientMessage {
	}

	public record UavLauncherState(
		int launcherId,
		int teamId,
		String specId,
		double[] pos,
		float yawRad,
		int state,
		float reloadProgress,
		int reserveDrones
	) implements ServerMessage {
		public UavLauncherState {
			Objects.requireNonNull(specId, "specId");
			pos = copyVec3(pos, "pos");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof UavLauncherState other
				&& launcherId == other.launcherId
				&& teamId == other.teamId
				&& specId.equals(other.specId)
				&& Arrays.equals(pos, other.pos)
				&& Float.compare(yawRad, other.yawRad) == 0
				&& state == other.state
				&& Float.compare(reloadProgress, other.reloadProgress) == 0
				&& reserveDrones == other.reserveDrones;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				launcherId, teamId, specId, Arrays.hashCode(pos),
				yawRad, state, reloadProgress, reserveDrones
			);
		}

		@Override
		public String toString() {
			return "UavLauncherState[launcherId=" + launcherId + ", specId=" + specId + ", state=" + state + "]";
		}
	}

	public record UavSpawn(
		int uavId,
		int ownerLauncherId,
		int ownerEntityId,
		int teamId,
		String specId,
		String payloadId,
		int flags,
		double[] pos,
		float[] vel,
		float yawRad,
		float pitchRad,
		float rollRad,
		int terminalMode,
		float orbitRadiusM,
		List<UavWaypointEntry> waypoints,
		double[] targetPos
	) implements ServerMessage {
		public UavSpawn {
			Objects.requireNonNull(specId, "specId");
			Objects.requireNonNull(payloadId, "payloadId");
			pos = copyVec3(pos, "pos");
			vel = copyVec3(vel, "vel");
			waypoints = List.copyOf(Objects.requireNonNull(waypoints, "waypoints"));
			targetPos = copyVec3(targetPos, "targetPos");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof UavSpawn other
				&& uavId == other.uavId
				&& ownerLauncherId == other.ownerLauncherId
				&& ownerEntityId == other.ownerEntityId
				&& teamId == other.teamId
				&& specId.equals(other.specId)
				&& payloadId.equals(other.payloadId)
				&& flags == other.flags
				&& Arrays.equals(pos, other.pos)
				&& Arrays.equals(vel, other.vel)
				&& Float.compare(yawRad, other.yawRad) == 0
				&& Float.compare(pitchRad, other.pitchRad) == 0
				&& Float.compare(rollRad, other.rollRad) == 0
				&& terminalMode == other.terminalMode
				&& Float.compare(orbitRadiusM, other.orbitRadiusM) == 0
				&& waypoints.equals(other.waypoints)
				&& Arrays.equals(targetPos, other.targetPos);
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				uavId, ownerLauncherId, ownerEntityId, teamId, specId, payloadId, flags,
				Arrays.hashCode(pos), Arrays.hashCode(vel), yawRad, pitchRad, rollRad,
				terminalMode, orbitRadiusM, waypoints, Arrays.hashCode(targetPos)
			);
		}

		@Override
		public String toString() {
			return "UavSpawn[uavId=" + uavId + ", specId=" + specId + ", payloadId=" + payloadId + "]";
		}
	}

	public record UavStateEntry(
		int uavId,
		double[] pos,
		float[] vel,
		float yawRad,
		float pitchRad,
		float rollRad,
		float elevonLeftRad,
		float elevonRightRad,
		float gimbalYawRad,
		float gimbalPitchRad,
		float propRpm,
		UavFlightPhase flightPhase,
		int flags,
		float remainingFuelS,
		int activeWaypointIdx
	) {
		public UavStateEntry {
			pos = copyVec3(pos, "pos");
			vel = copyVec3(vel, "vel");
			Objects.requireNonNull(flightPhase, "flightPhase");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof UavStateEntry other
				&& uavId == other.uavId
				&& Arrays.equals(pos, other.pos)
				&& Arrays.equals(vel, other.vel)
				&& Float.compare(yawRad, other.yawRad) == 0
				&& Float.compare(pitchRad, other.pitchRad) == 0
				&& Float.compare(rollRad, other.rollRad) == 0
				&& Float.compare(elevonLeftRad, other.elevonLeftRad) == 0
				&& Float.compare(elevonRightRad, other.elevonRightRad) == 0
				&& Float.compare(gimbalYawRad, other.gimbalYawRad) == 0
				&& Float.compare(gimbalPitchRad, other.gimbalPitchRad) == 0
				&& Float.compare(propRpm, other.propRpm) == 0
				&& flightPhase == other.flightPhase
				&& flags == other.flags
				&& Float.compare(remainingFuelS, other.remainingFuelS) == 0
				&& activeWaypointIdx == other.activeWaypointIdx;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				uavId, Arrays.hashCode(pos), Arrays.hashCode(vel),
				yawRad, pitchRad, rollRad, elevonLeftRad, elevonRightRad,
				gimbalYawRad, gimbalPitchRad, propRpm, flightPhase, flags,
				remainingFuelS, activeWaypointIdx
			);
		}

		@Override
		public String toString() {
			return "UavStateEntry[uavId=" + uavId + ", flightPhase=" + flightPhase + ", flags=0x"
				+ Integer.toHexString(flags) + "]";
		}
	}

	public record UavStateBatch(int serverTick, List<UavStateEntry> entries) implements ServerMessage {
		public UavStateBatch {
			entries = List.copyOf(Objects.requireNonNull(entries, "entries"));
		}
	}

	public record UavDespawn(
		int uavId,
		int reason,
		double[] pos,
		float[] normal,
		Optional<Integer> hitVehicleId,
		boolean warheadDetonated
	) implements ServerMessage {
		public UavDespawn {
			pos = copyVec3(pos, "pos");
			normal = copyVec3(normal, "normal");
			Objects.requireNonNull(hitVehicleId, "hitVehicleId");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof UavDespawn other
				&& uavId == other.uavId
				&& reason == other.reason
				&& Arrays.equals(pos, other.pos)
				&& Arrays.equals(normal, other.normal)
				&& hitVehicleId.equals(other.hitVehicleId)
				&& warheadDetonated == other.warheadDetonated;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				uavId, reason, Arrays.hashCode(pos), Arrays.hashCode(normal),
				hitVehicleId, warheadDetonated
			);
		}

		@Override
		public String toString() {
			return "UavDespawn[uavId=" + uavId + ", reason=" + reason
				+ ", warheadDetonated=" + warheadDetonated + "]";
		}
	}

	public record GrenadeEvent(
		int grenadeEntityId,
		int throwerEntityId,
		String grenadeId,
		int eventKind,
		double[] pos,
		float[] vel,
		float[] normal,
		float remainingFuzeS
	) implements ServerMessage {
		public GrenadeEvent {
			Objects.requireNonNull(grenadeId, "grenadeId");
			pos = copyVec3(pos, "pos");
			vel = copyVec3(vel, "vel");
			normal = copyVec3(normal, "normal");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof GrenadeEvent other
				&& grenadeEntityId == other.grenadeEntityId
				&& throwerEntityId == other.throwerEntityId
				&& grenadeId.equals(other.grenadeId)
				&& eventKind == other.eventKind
				&& Arrays.equals(pos, other.pos)
				&& Arrays.equals(vel, other.vel)
				&& Arrays.equals(normal, other.normal)
				&& Float.compare(remainingFuzeS, other.remainingFuzeS) == 0;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				grenadeEntityId, throwerEntityId, grenadeId, eventKind,
				Arrays.hashCode(pos), Arrays.hashCode(vel), Arrays.hashCode(normal), remainingFuzeS
			);
		}

		@Override
		public String toString() {
			return "GrenadeEvent[grenadeEntityId=" + grenadeEntityId + ", grenadeId=" + grenadeId
				+ ", eventKind=" + eventKind + "]";
		}
	}

	public record UavDropProjectile(
		int dropId,
		int sourceUavId,
		String ordnanceId,
		int eventKind,
		double[] pos,
		float[] vel,
		float remainingFuzeS
	) implements ServerMessage {
		public UavDropProjectile {
			Objects.requireNonNull(ordnanceId, "ordnanceId");
			pos = copyVec3(pos, "pos");
			vel = copyVec3(vel, "vel");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof UavDropProjectile other
				&& dropId == other.dropId
				&& sourceUavId == other.sourceUavId
				&& ordnanceId.equals(other.ordnanceId)
				&& eventKind == other.eventKind
				&& Arrays.equals(pos, other.pos)
				&& Arrays.equals(vel, other.vel)
				&& Float.compare(remainingFuzeS, other.remainingFuzeS) == 0;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				dropId, sourceUavId, ordnanceId, eventKind,
				Arrays.hashCode(pos), Arrays.hashCode(vel), remainingFuzeS
			);
		}

		@Override
		public String toString() {
			return "UavDropProjectile[dropId=" + dropId + ", ordnanceId=" + ordnanceId
				+ ", eventKind=" + eventKind + "]";
		}
	}

	public record FpvLinkTelemetry(
		int uavId,
		int signalMode,
		float linkQ,
		float jammerIntensity,
		boolean fiberOptic,
		float fiberUsedM,
		float fiberMaxM,
		float fiberTension01,
		float batteryRatio,
		float aglAltitudeM,
		float dropFallTimeS,
		int opticalLockVehicleId,
		double[] opticalLockWorldPos,
		int remainingDrops,
		String loadedPayloadId
	) implements ServerMessage {
		public FpvLinkTelemetry {
			opticalLockWorldPos = copyVec3(opticalLockWorldPos, "opticalLockWorldPos");
			Objects.requireNonNull(loadedPayloadId, "loadedPayloadId");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof FpvLinkTelemetry other
				&& uavId == other.uavId
				&& signalMode == other.signalMode
				&& Float.compare(linkQ, other.linkQ) == 0
				&& Float.compare(jammerIntensity, other.jammerIntensity) == 0
				&& fiberOptic == other.fiberOptic
				&& Float.compare(fiberUsedM, other.fiberUsedM) == 0
				&& Float.compare(fiberMaxM, other.fiberMaxM) == 0
				&& Float.compare(fiberTension01, other.fiberTension01) == 0
				&& Float.compare(batteryRatio, other.batteryRatio) == 0
				&& Float.compare(aglAltitudeM, other.aglAltitudeM) == 0
				&& Float.compare(dropFallTimeS, other.dropFallTimeS) == 0
				&& opticalLockVehicleId == other.opticalLockVehicleId
				&& Arrays.equals(opticalLockWorldPos, other.opticalLockWorldPos)
				&& remainingDrops == other.remainingDrops
				&& loadedPayloadId.equals(other.loadedPayloadId);
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				uavId, signalMode, linkQ, jammerIntensity, fiberOptic,
				fiberUsedM, fiberMaxM, fiberTension01, batteryRatio, aglAltitudeM,
				dropFallTimeS, opticalLockVehicleId, Arrays.hashCode(opticalLockWorldPos),
				remainingDrops, loadedPayloadId
			);
		}

		@Override
		public String toString() {
			return "FpvLinkTelemetry[uavId=" + uavId + ", signalMode=" + signalMode
				+ ", linkQ=" + linkQ + ", fiberOptic=" + fiberOptic + "]";
		}
	}

	public record FuelFirePatchEntry(
		int patchId,
		double[] pos,
		float radiusM,
		float remainingS
	) {
		public FuelFirePatchEntry {
			pos = copyVec3(pos, "pos");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof FuelFirePatchEntry other
				&& patchId == other.patchId
				&& Arrays.equals(pos, other.pos)
				&& Float.compare(radiusM, other.radiusM) == 0
				&& Float.compare(remainingS, other.remainingS) == 0;
		}

		@Override
		public int hashCode() {
			return Objects.hash(patchId, Arrays.hashCode(pos), radiusM, remainingS);
		}

		@Override
		public String toString() {
			return "FuelFirePatchEntry[patchId=" + patchId + ", radiusM=" + radiusM + "]";
		}
	}

	public record FuelFirePatchSync(List<FuelFirePatchEntry> patches) implements ServerMessage {
		public FuelFirePatchSync {
			patches = List.copyOf(Objects.requireNonNull(patches, "patches"));
		}
	}

	public record FiberFilamentSync(
		int uavId,
		boolean snapped,
		float totalLengthM,
		List<float[]> nodes
	) implements ServerMessage {
		public FiberFilamentSync {
			Objects.requireNonNull(nodes, "nodes");
			List<float[]> copied = new ArrayList<>(nodes.size());
			for (float[] node : nodes) {
				copied.add(copyVec3(node, "node"));
			}
			nodes = List.copyOf(copied);
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof FiberFilamentSync other
				&& uavId == other.uavId
				&& snapped == other.snapped
				&& Float.compare(totalLengthM, other.totalLengthM) == 0
				&& floatListsEqual(nodes, other.nodes);
		}

		@Override
		public int hashCode() {
			return Objects.hash(uavId, snapped, totalLengthM, floatListsHash(nodes));
		}

		@Override
		public String toString() {
			return "FiberFilamentSync[uavId=" + uavId + ", snapped=" + snapped
				+ ", nodes=" + floatListsToString(nodes) + "]";
		}
	}

	public record PeerUavVisualEntry(
		int entityId,
		String heldItemId,
		boolean gogglesWorn,
		boolean gogglesDown,
		boolean operatorLive,
		float stickLeftX,
		float stickLeftY,
		float stickRightX,
		float stickRightY,
		boolean grenadePinPulled,
		boolean grenadeSpoonPopped
	) {
		public PeerUavVisualEntry {
			Objects.requireNonNull(heldItemId, "heldItemId");
		}
	}

	public record BenchSnapshot(String droneId, boolean batteryInstalled, String itemId) implements ServerMessage {}

	public record PeerUavVisualSync(List<PeerUavVisualEntry> peers) implements ServerMessage {
		public PeerUavVisualSync {
			peers = List.copyOf(Objects.requireNonNull(peers, "peers"));
		}
	}

	public record WoundWireEntry(
		int woundId,
		int kind,
		float severity01,
		int surfaceSide,
		float surfaceU,
		float surfaceV
	) {
	}

	public record DetailedZoneEntry(
		BodyZone zone,
		float hp,
		float maxHpCap,
		float baseMaxHp,
		int dressingsMask,
		List<WoundWireEntry> wounds
	) {
		public DetailedZoneEntry {
			Objects.requireNonNull(zone, "zone");
			wounds = List.copyOf(Objects.requireNonNull(wounds, "wounds"));
		}
	}

	public record WeaponModsWire(
		float aimSwayMult,
		float recoilMult,
		float adsSpeedMult,
		float reloadSpeedMult,
		float medProcedureSpeedMult,
		int impairedArmFlags
	) {
	}

	public record MedicalDetailedState(
		int entityId,
		LifeStateKind lifeState,
		float bleedoutS,
		float deathElapsedS,
		int posture,
		float[] knockdownImpulse,
		float energy,
		float hydration,
		float pain01,
		float effectivePain01,
		float painkillerS,
		float painkillerStrength,
		float toxicity01,
		float nausea01,
		float adrenalineS,
		int vomitEventSeq,
		int coughEventSeq,
		int limpMode,
		float movementSpeedMult,
		WeaponModsWire weaponMods,
		List<DetailedZoneEntry> zones
	) implements ServerMessage {
		public MedicalDetailedState {
			Objects.requireNonNull(lifeState, "lifeState");
			knockdownImpulse = copyVec3(knockdownImpulse, "knockdownImpulse");
			Objects.requireNonNull(weaponMods, "weaponMods");
			zones = List.copyOf(Objects.requireNonNull(zones, "zones"));
			if (zones.size() != 7) {
				throw new IllegalArgumentException("zones must have length 7");
			}
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof MedicalDetailedState other
				&& entityId == other.entityId
				&& lifeState == other.lifeState
				&& Float.compare(bleedoutS, other.bleedoutS) == 0
				&& Float.compare(deathElapsedS, other.deathElapsedS) == 0
				&& posture == other.posture
				&& Arrays.equals(knockdownImpulse, other.knockdownImpulse)
				&& Float.compare(energy, other.energy) == 0
				&& Float.compare(hydration, other.hydration) == 0
				&& Float.compare(pain01, other.pain01) == 0
				&& Float.compare(effectivePain01, other.effectivePain01) == 0
				&& Float.compare(painkillerS, other.painkillerS) == 0
				&& Float.compare(painkillerStrength, other.painkillerStrength) == 0
				&& Float.compare(toxicity01, other.toxicity01) == 0
				&& Float.compare(nausea01, other.nausea01) == 0
				&& Float.compare(adrenalineS, other.adrenalineS) == 0
				&& vomitEventSeq == other.vomitEventSeq
				&& coughEventSeq == other.coughEventSeq
				&& limpMode == other.limpMode
				&& Float.compare(movementSpeedMult, other.movementSpeedMult) == 0
				&& weaponMods.equals(other.weaponMods)
				&& zones.equals(other.zones);
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				entityId, lifeState, bleedoutS, deathElapsedS, posture, Arrays.hashCode(knockdownImpulse),
				energy, hydration, pain01, effectivePain01, painkillerS, painkillerStrength,
				toxicity01, nausea01, adrenalineS, vomitEventSeq, coughEventSeq, limpMode,
				movementSpeedMult, weaponMods, zones
			);
		}
	}

	public record MedicalInspectSnapshot(
		int targetKind,
		int targetId,
		LifeStateKind lifeState,
		float bleedoutS,
		float pain01,
		float toxicity01,
		List<DetailedZoneEntry> zones
	) implements ServerMessage {
		public MedicalInspectSnapshot {
			Objects.requireNonNull(lifeState, "lifeState");
			zones = List.copyOf(Objects.requireNonNull(zones, "zones"));
			if (zones.size() != 7) {
				throw new IllegalArgumentException("zones must have length 7");
			}
		}
	}

	public record MedicalSessionAck(
		int sessionId,
		int status,
		int requiredSteps,
		int completedSteps
	) implements ServerMessage {
	}

	public record PeerMedicalVisualSync(
		int entityId,
		int animKind,
		String heldItemId,
		int targetKind,
		int targetId,
		int[] zoneDressings,
		int posture,
		float[] knockdownImpulse,
		int eventSeq
	) implements ServerMessage {
		public PeerMedicalVisualSync {
			Objects.requireNonNull(heldItemId, "heldItemId");
			Objects.requireNonNull(zoneDressings, "zoneDressings");
			if (zoneDressings.length != 7) {
				throw new IllegalArgumentException("zoneDressings must have length 7");
			}
			zoneDressings = zoneDressings.clone();
			knockdownImpulse = copyVec3(knockdownImpulse, "knockdownImpulse");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof PeerMedicalVisualSync other
				&& entityId == other.entityId
				&& animKind == other.animKind
				&& heldItemId.equals(other.heldItemId)
				&& targetKind == other.targetKind
				&& targetId == other.targetId
				&& Arrays.equals(zoneDressings, other.zoneDressings)
				&& posture == other.posture
				&& Arrays.equals(knockdownImpulse, other.knockdownImpulse)
				&& eventSeq == other.eventSeq;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				entityId, animKind, heldItemId, targetKind, targetId,
				Arrays.hashCode(zoneDressings), posture, Arrays.hashCode(knockdownImpulse), eventSeq
			);
		}
	}

	public record CorpsePostMortemUpdate(
		int corpseId,
		int ownerEntityId,
		NpcPosture posture,
		int destroyedZonesMask,
		float[] impulse,
		int eventSeq,
		int mutilationMask,
		int hitZone
	) implements ServerMessage {
		public CorpsePostMortemUpdate(
			int corpseId,
			int ownerEntityId,
			NpcPosture posture,
			int destroyedZonesMask,
			float[] impulse,
			int eventSeq
		) {
			this(corpseId, ownerEntityId, posture, destroyedZonesMask, impulse, eventSeq, 0, CORPSE_HIT_ZONE_UNKNOWN);
		}

		public CorpsePostMortemUpdate {
			Objects.requireNonNull(posture, "posture");
			impulse = copyVec3(impulse, "impulse");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof CorpsePostMortemUpdate other
				&& corpseId == other.corpseId
				&& ownerEntityId == other.ownerEntityId
				&& posture == other.posture
				&& destroyedZonesMask == other.destroyedZonesMask
				&& Arrays.equals(impulse, other.impulse)
				&& eventSeq == other.eventSeq
				&& mutilationMask == other.mutilationMask
				&& hitZone == other.hitZone;
		}

		@Override
		public int hashCode() {
			return Objects.hash(corpseId, ownerEntityId, posture, destroyedZonesMask, Arrays.hashCode(impulse), eventSeq, mutilationMask, hitZone);
		}
	}

	public record WeaponStateSync(
		String weaponId,
		int chamberAmmoId,
		String magId,
		int magCount,
		int magCap,
		int fireMode,
		int tacticalMode,
		boolean boltLockedOpen,
		int heatQ,
		int reloadState,
		int reloadRemainingMs,
		List<String> equippedAttachments,
		int rejectReason
	) implements ServerMessage {
		public WeaponStateSync {
			Objects.requireNonNull(weaponId, "weaponId");
			Objects.requireNonNull(magId, "magId");
			equippedAttachments = List.copyOf(Objects.requireNonNull(equippedAttachments, "equippedAttachments"));
			if (equippedAttachments.size() != 5) {
				throw new IllegalArgumentException("equippedAttachments must have length 5");
			}
		}
	}

	public record WeaponShotBroadcast(
		int shooterEntityId,
		int weaponKind,
		int muzzleKind,
		int ammoId,
		boolean suppressed,
		double[] muzzleWorld,
		float[] velocity,
		int enclosureQ
	) implements ServerMessage {
		public WeaponShotBroadcast {
			muzzleWorld = copyVec3(muzzleWorld, "muzzleWorld");
			velocity = copyVec3(velocity, "velocity");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof WeaponShotBroadcast other
				&& shooterEntityId == other.shooterEntityId
				&& weaponKind == other.weaponKind
				&& muzzleKind == other.muzzleKind
				&& ammoId == other.ammoId
				&& suppressed == other.suppressed
				&& Arrays.equals(muzzleWorld, other.muzzleWorld)
				&& Arrays.equals(velocity, other.velocity)
				&& enclosureQ == other.enclosureQ;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				shooterEntityId, weaponKind, muzzleKind, ammoId, suppressed,
				Arrays.hashCode(muzzleWorld), Arrays.hashCode(velocity), enclosureQ
			);
		}

		@Override
		public String toString() {
			return "WeaponShotBroadcast[shooterEntityId=" + shooterEntityId + ", weaponKind=" + weaponKind
				+ ", muzzleKind=" + muzzleKind + ", ammoId=" + ammoId + ", suppressed=" + suppressed
				+ ", muzzleWorld=" + Arrays.toString(muzzleWorld) + ", velocity=" + Arrays.toString(velocity)
				+ ", enclosureQ=" + enclosureQ + "]";
		}
	}

	public record WeaponBulletImpact(
		double[] pos,
		float[] normal,
		int materialClass,
		int ammoId,
		boolean penetrated,
		Optional<double[]> exitPos,
		boolean breakBlock
	) implements ServerMessage {
		public WeaponBulletImpact {
			pos = copyVec3(pos, "pos");
			normal = copyVec3(normal, "normal");
			Objects.requireNonNull(exitPos, "exitPos");
			exitPos = exitPos.map(pt -> copyVec3(pt, "exitPos"));
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof WeaponBulletImpact other
				&& Arrays.equals(pos, other.pos)
				&& Arrays.equals(normal, other.normal)
				&& materialClass == other.materialClass
				&& ammoId == other.ammoId
				&& penetrated == other.penetrated
				&& optDoubleArrayEqual(exitPos, other.exitPos)
				&& breakBlock == other.breakBlock;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				Arrays.hashCode(pos), Arrays.hashCode(normal), materialClass, ammoId,
				penetrated, optDoubleArrayHash(exitPos), breakBlock
			);
		}

		@Override
		public String toString() {
			return "WeaponBulletImpact[pos=" + Arrays.toString(pos) + ", normal=" + Arrays.toString(normal)
				+ ", materialClass=" + materialClass + ", ammoId=" + ammoId + ", penetrated=" + penetrated
				+ ", exitPos=" + exitPos.map(Arrays::toString).orElse("empty")
				+ ", breakBlock=" + breakBlock + "]";
		}
	}

	public record WeaponBulletBounce(
		double[] pos,
		float[] normal,
		float[] newVel,
		int materialClass,
		int ammoId,
		int bounceIndex
	) implements ServerMessage {
		public WeaponBulletBounce {
			pos = copyVec3(pos, "pos");
			normal = copyVec3(normal, "normal");
			newVel = copyVec3(newVel, "newVel");
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof WeaponBulletBounce other
				&& Arrays.equals(pos, other.pos)
				&& Arrays.equals(normal, other.normal)
				&& Arrays.equals(newVel, other.newVel)
				&& materialClass == other.materialClass
				&& ammoId == other.ammoId
				&& bounceIndex == other.bounceIndex;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				Arrays.hashCode(pos), Arrays.hashCode(normal), Arrays.hashCode(newVel),
				materialClass, ammoId, bounceIndex
			);
		}

		@Override
		public String toString() {
			return "WeaponBulletBounce[pos=" + Arrays.toString(pos) + ", normal=" + Arrays.toString(normal)
				+ ", newVel=" + Arrays.toString(newVel) + ", materialClass=" + materialClass
				+ ", ammoId=" + ammoId + ", bounceIndex=" + bounceIndex + "]";
		}
	}

	public record MagPackSessionSync(
		boolean active,
		int magSlot,
		int boxSlot,
		String magId,
		int magCap,
		byte[] magRounds,
		int boxAmmoId,
		int boxCount,
		int boxCap,
		int rejectReason
	) implements ServerMessage {
		public MagPackSessionSync {
			Objects.requireNonNull(magId, "magId");
			magRounds = Objects.requireNonNull(magRounds, "magRounds").clone();
		}

		@Override
		public byte[] magRounds() {
			return magRounds.clone();
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof MagPackSessionSync other
				&& active == other.active
				&& magSlot == other.magSlot
				&& boxSlot == other.boxSlot
				&& magId.equals(other.magId)
				&& magCap == other.magCap
				&& Arrays.equals(magRounds, other.magRounds)
				&& boxAmmoId == other.boxAmmoId
				&& boxCount == other.boxCount
				&& boxCap == other.boxCap
				&& rejectReason == other.rejectReason;
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				active, magSlot, boxSlot, magId, magCap, Arrays.hashCode(magRounds),
				boxAmmoId, boxCount, boxCap, rejectReason
			);
		}

		@Override
		public String toString() {
			return "MagPackSessionSync[active=" + active + ", magSlot=" + magSlot + ", boxSlot=" + boxSlot
				+ ", magId=" + magId + ", magCap=" + magCap + ", magRoundsLen=" + magRounds.length
				+ ", boxAmmoId=" + boxAmmoId + ", boxCount=" + boxCount + ", boxCap=" + boxCap
				+ ", rejectReason=" + rejectReason + "]";
		}
	}

	public record PlayerStanceSync(
		int entityId,
		int stance,
		int transitionMs,
		boolean crawling
	) implements ServerMessage {
	}

	public record PlayerWeaponVisualSync(
		int entityId,
		String weaponId,
		List<String> equippedAttachments,
		int tacticalFlags,
		int obstructionQ,
		int ads01Q,
		int heatQ,
		boolean boltLockedOpen
	) implements ServerMessage {
		public PlayerWeaponVisualSync {
			Objects.requireNonNull(weaponId, "weaponId");
			equippedAttachments = List.copyOf(Objects.requireNonNull(equippedAttachments, "equippedAttachments"));
			if (equippedAttachments.size() != 5) {
				throw new IllegalArgumentException("equippedAttachments must have length 5");
			}
		}
	}

	public record WeaponHitFeedback(
		int targetEntityId,
		int bodyZone,
		boolean penetratedArmor,
		boolean targetDowned
	) implements ServerMessage {
	}

	public static final int STAMINA_FLAG_LEG_EXHAUSTED = 1 << 0;
	public static final int STAMINA_FLAG_ARM_EXHAUSTED = 1 << 1;
	public static final int STAMINA_FLAG_CREATIVE_EXEMPT = 1 << 2;
	public static final int STAMINA_FLAG_EXERTION_HEAVY = 1 << 3;

	public record PlayerStaminaSync(
		int legStaminaQ,
		int armStaminaQ,
		int jumpFatigueQ,
		int flags,
		int jumpCooldownMs,
		int rollCooldownMs,
		int landingSlowMs,
		int landingSlowMultQ,
		int totalWeightKgQ
	) implements ServerMessage {
	}

	public static final int RELOAD_PHASE_IDLE = 0;
	public static final int RELOAD_PHASE_TACTICAL = 1;
	public static final int RELOAD_PHASE_DRY = 2;
	public static final int RELOAD_PHASE_CYCLIC_START = 3;
	public static final int RELOAD_PHASE_CYCLIC_EMPTY_START = 4;
	public static final int RELOAD_PHASE_CYCLIC_LOOP = 5;
	public static final int RELOAD_PHASE_CYCLIC_END = 6;
	public static final int RELOAD_PHASE_CYCLIC_CANCEL = 7;
	public static final int RELOAD_PHASE_MASK = 0x07;
	public static final int RELOAD_CYCLE_SHIFT = 3;
	public static final int MAX_RELOAD_CYCLE_INDEX = 31;

	public static int packReloadState(int phase, int cycleIndex) {
		int p = phase & RELOAD_PHASE_MASK;
		int c = Math.max(0, Math.min(cycleIndex, MAX_RELOAD_CYCLE_INDEX));
		return p | (c << RELOAD_CYCLE_SHIFT);
	}

	public static int reloadStatePhase(int raw) {
		return raw & RELOAD_PHASE_MASK;
	}

	public static int reloadStateCycle(int raw) {
		return (raw & 0xFF) >>> RELOAD_CYCLE_SHIFT;
	}

	public static final int BODY_FLAG_SPRINTING = 1 << 0;
	public static final int BODY_FLAG_TAC_SPRINTING = 1 << 1;
	public static final int BODY_FLAG_CROUCHING = 1 << 2;
	public static final int BODY_FLAG_PRONE = 1 << 3;
	public static final int BODY_FLAG_CRAWLING = 1 << 4;
	public static final int BODY_FLAG_ADS = 1 << 5;
	public static final int BODY_FLAG_ROLLING = 1 << 6;
	public static final int BODY_FLAG_ROLL_PRONE = 1 << 7;
	public static final int BODY_FLAG_LIMP_SHIFT = 8;
	public static final int BODY_FLAG_LIMP_MASK = 0b11 << BODY_FLAG_LIMP_SHIFT;
	public static final int BODY_FLAG_MOVING = 1 << 10;
	public static final int BODY_FLAG_AIRBORNE = 1 << 11;
	public static final int BODY_FLAG_CYCLE_SHIFT = 12;
	public static final int BODY_FLAG_CYCLE_MASK = 0x0F << BODY_FLAG_CYCLE_SHIFT;

	public static int packBodyActionCycle(int flags, int cycleIndex) {
		return (flags & ~BODY_FLAG_CYCLE_MASK) | ((cycleIndex & 0x0F) << BODY_FLAG_CYCLE_SHIFT);
	}

	public static int unpackBodyActionCycle(int flags) {
		return (flags & BODY_FLAG_CYCLE_MASK) >>> BODY_FLAG_CYCLE_SHIFT;
	}

	public static final int BODY_ACTION_NONE = 0;
	public static final int BODY_ACTION_HOLSTER = 1;
	public static final int BODY_ACTION_DRAW = 2;
	public static final int BODY_ACTION_DRAW_FIRST = 3;
	public static final int BODY_ACTION_RELOAD_TAC = 4;
	public static final int BODY_ACTION_RELOAD_DRY = 5;
	public static final int BODY_ACTION_MAG_CHECK = 6;
	public static final int BODY_ACTION_INSPECT = 7;
	public static final int BODY_ACTION_MELEE_BASH = 8;
	public static final int BODY_ACTION_FIRE_MODE = 9;
	public static final int BODY_ACTION_TAC_TOGGLE = 10;
	public static final int BODY_ACTION_CUSTOMIZE = 11;
	public static final int BODY_ACTION_MAG_PACK = 12;
	public static final int BODY_ACTION_ITEM_THROW = 13;
	public static final int BODY_ACTION_ITEM_PLACE = 14;
	public static final int BODY_ACTION_ITEM_RECOVER = 15;
	public static final int BODY_ACTION_GOGGLES_TOGGLE = 16;
	public static final int BODY_ACTION_MANTLE_1B = 17;
	public static final int BODY_ACTION_VAULT_1B = 18;
	public static final int BODY_ACTION_CLIMB_2B = 19;
	public static final int BODY_ACTION_PUNCH_AIR_R = 20;
	public static final int BODY_ACTION_PUNCH_AIR_L = 21;
	public static final int BODY_ACTION_PUNCH_HIT = 22;
	public static final int BODY_ACTION_MINE_BLOCK = 23;
	public static final int BODY_ACTION_GRENADE_PIN = 24;
	public static final int BODY_ACTION_GRENADE_COOK = 25;
	public static final int BODY_ACTION_GRENADE_WINDUP_UNDERHAND = 26;
	public static final int BODY_ACTION_RELOAD_START = 27;
	public static final int BODY_ACTION_RELOAD_EMPTY_START = 28;
	public static final int BODY_ACTION_RELOAD_LOOP = 29;
	public static final int BODY_ACTION_RELOAD_END = 30;
	public static final int BODY_ACTION_RELOAD_CANCEL = 31;
	public static final int BODY_ACTION_BIPOD_DEPLOY = 32;
	public static final int BODY_ACTION_BIPOD_REST = 33;
	public static final int BODY_ACTION_BIPOD_FOLD = 34;
	public static final int MAX_BODY_ACTION_KIND = BODY_ACTION_BIPOD_FOLD;

	public record PlayerBodyAnimSync(
		int entityId,
		int locomotionFlags,
		int actionKind,
		int actionProgressQ,
		byte rollDirXQ,
		byte rollDirZQ,
		int rollProgressQ,
		int fireSeq
	) implements ServerMessage {
	}

	public static final int VOCAL_PAIN_SHARP_HIT = 0;
	public static final int VOCAL_PAIN_FRACTURE = 1;
	public static final int VOCAL_PAIN_BLEED_WEAK = 2;
	public static final int VOCAL_PAIN_BURN = 3;
	public static final int VOCAL_PAIN_STOMACH_NAUSEA = 4;
	public static final int VOCAL_EXERTION_BREATH = 5;
	public static final int VOCAL_JUMP_EFFORT = 6;
	public static final int VOCAL_COMBAT_CONTACT = 7;
	public static final int VOCAL_COMBAT_RELOADING = 8;
	public static final int VOCAL_COMBAT_GRENADE_OUT = 9;
	public static final int VOCAL_COMBAT_SMOKE_OUT = 10;
	public static final int VOCAL_COMBAT_FLANKING = 11;
	public static final int VOCAL_COMBAT_SUPPRESSING = 12;
	public static final int VOCAL_COMBAT_MAN_DOWN = 13;
	public static final int VOCAL_COMBAT_HEALING = 14;
	public static final int MAX_VOCAL_KIND = VOCAL_COMBAT_HEALING;

	public record PlayerVocalEvent(
		int entityId,
		int vocalKind,
		int intensityQ,
		double[] pos
	) implements ServerMessage {
		public PlayerVocalEvent {
			pos = copyVec3(pos, "pos");
		}

		@Override
		public double[] pos() {
			return pos.clone();
		}

		@Override
		public boolean equals(Object o) {
			if (this == o) {
				return true;
			}
			if (!(o instanceof PlayerVocalEvent other)) {
				return false;
			}
			return entityId == other.entityId
				&& vocalKind == other.vocalKind
				&& intensityQ == other.intensityQ
				&& Arrays.equals(pos, other.pos);
		}

		@Override
		public int hashCode() {
			int h = Integer.hashCode(entityId);
			h = 31 * h + Integer.hashCode(vocalKind);
			h = 31 * h + Integer.hashCode(intensityQ);
			h = 31 * h + Arrays.hashCode(pos);
			return h;
		}
	}

	public record PlayerCombatFlinch(
		int attackerId,
		float[] dir,
		float strength01,
		boolean cancelAds
	) implements ServerMessage {
		public PlayerCombatFlinch {
			dir = copyVec3(dir, "dir");
		}

		@Override
		public float[] dir() {
			return dir.clone();
		}

		@Override
		public boolean equals(Object o) {
			if (this == o) {
				return true;
			}
			if (!(o instanceof PlayerCombatFlinch other)) {
				return false;
			}
			return attackerId == other.attackerId
				&& Arrays.equals(dir, other.dir)
				&& Float.compare(strength01, other.strength01) == 0
				&& cancelAds == other.cancelAds;
		}

		@Override
		public int hashCode() {
			int h = Integer.hashCode(attackerId);
			h = 31 * h + Arrays.hashCode(dir);
			h = 31 * h + Float.hashCode(strength01);
			h = 31 * h + Boolean.hashCode(cancelAds);
			return h;
		}
	}

	public record PlayerGearSync(
		int entityId,
		String helmetId,
		int helmetDurQ,
		String vestId,
		int vestDurQ,
		String frontPlateId,
		int frontPlateDurQ,
		String backPlateId,
		int backPlateDurQ,
		String backpackId,
		int gearFlags,
		int activeActionKind,
		int activeActionProgressQ,
		int totalGearKgQ
	) implements ServerMessage {
		public PlayerGearSync {
			helmetId = helmetId == null ? "" : helmetId;
			vestId = vestId == null ? "" : vestId;
			frontPlateId = frontPlateId == null ? "" : frontPlateId;
			backPlateId = backPlateId == null ? "" : backPlateId;
			backpackId = backpackId == null ? "" : backpackId;
		}
	}

	public record BackpackSlotEntry(
		int slotIndex,
		String itemId,
		String displayName,
		int count,
		int durabilityQ
	) {
		public BackpackSlotEntry {
			itemId = itemId == null ? "" : itemId;
			displayName = displayName == null ? "" : displayName;
		}
	}

	public record BackpackContentsSync(
		String backpackId,
		int capacity,
		boolean open,
		int totalWeightKgQ,
		List<BackpackSlotEntry> slots
	) implements ServerMessage {
		public BackpackContentsSync {
			backpackId = backpackId == null ? "" : backpackId;
			slots = slots == null ? List.of() : List.copyOf(slots);
		}
	}

	public record ArmorImpactEvent(
		int targetEntityId,
		int bodyZone,
		int outcome,
		int material,
		double[] pos,
		float[] normal
	) implements ServerMessage {
		public ArmorImpactEvent {
			pos = copyVec3(pos, "pos");
			normal = copyVec3(normal, "normal");
		}

		@Override
		public double[] pos() {
			return pos.clone();
		}

		@Override
		public float[] normal() {
			return normal.clone();
		}

		@Override
		public boolean equals(Object o) {
			if (this == o) {
				return true;
			}
			if (!(o instanceof ArmorImpactEvent other)) {
				return false;
			}
			return targetEntityId == other.targetEntityId
				&& bodyZone == other.bodyZone
				&& outcome == other.outcome
				&& material == other.material
				&& Arrays.equals(pos, other.pos)
				&& Arrays.equals(normal, other.normal);
		}

		@Override
		public int hashCode() {
			int h = Integer.hashCode(targetEntityId);
			h = 31 * h + Integer.hashCode(bodyZone);
			h = 31 * h + Integer.hashCode(outcome);
			h = 31 * h + Integer.hashCode(material);
			h = 31 * h + Arrays.hashCode(pos);
			h = 31 * h + Arrays.hashCode(normal);
			return h;
		}
	}
}

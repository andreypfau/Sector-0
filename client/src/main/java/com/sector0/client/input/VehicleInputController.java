package com.sector0.client.input;

import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.DeployKind;
import com.sector0.client.model.VehicleSpec.IndirectFireSpec;
import com.sector0.client.model.VehicleSpec.MlrsFireMode;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.model.VehicleSpec.SeatRole;
import com.sector0.client.model.VehicleSpec.ShellDef;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.model.VehicleSpec.WeaponRole;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.DeployToggle;
import com.sector0.client.protocol.Sector0Messages.FireExtinguisher;
import com.sector0.client.protocol.Sector0Messages.IndirectFireOrder;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.LrfPing;
import com.sector0.client.protocol.Sector0Messages.ManualQuadrantInput;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.protocol.Sector0Messages.SeatAction;
import com.sector0.client.protocol.Sector0Messages.SeatActionKind;
import com.sector0.client.protocol.Sector0Messages.SeatOccupancy;
import com.sector0.client.protocol.Sector0Messages.ServerMessage;
import com.sector0.client.protocol.Sector0Messages.SmokeDeploy;
import com.sector0.client.protocol.Sector0Messages.SpotFeedback;
import com.sector0.client.protocol.Sector0Messages.SpotTargetRequest;
import com.sector0.client.protocol.Sector0Messages.VehicleDespawn;
import com.sector0.client.protocol.Sector0Messages.VehicleInput;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.render.InterpolationMath;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.VehicleClientEntity;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
import java.util.function.Consumer;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Pure-Java War Thunder vehicle input controller emitting per-tick 20 Hz {@link VehicleInput} frames,
 * LOS/OBB-gated {@link SeatAction}, {@link LrfPing}, {@link SmokeDeploy}, and {@link FireExtinguisher},
 * while reconciling authoritative {@link SeatOccupancy} and enforcing immediate optics/seat reset.
 */
public final class VehicleInputController {
	public static final double ENTER_RADIUS_M = VehicleCollisionHelper.ENTER_SURFACE_REACH_M;
	public static final long INPUT_INTERVAL_MS = 50L;
	public static final long SEAT_CONFIRM_TIMEOUT_MS = 750L;
	public static final long REPAIR_ACK_TIMEOUT_MS = 400L;
	public static final float MAX_AIM_DISTANCE_M = 2000.0f;
	public static final int ACTION_RELOAD_POD = 2;
	public static final int CHARGE_AUTO = 0xFF;
	public static final int ARC_LOW = 0;
	public static final int ARC_HIGH = 1;
	public static final float QUADRANT_COARSE_DEG = 0.5f;
	public static final float QUADRANT_FINE_DEG = 0.1f;

	private static final double DEFAULT_EYE_HEIGHT_M = 1.62;
	private static final List<String> DEFAULT_SEAT_ORDER = List.of(
		"driver_main", "rcws_mg", "gunner_override", "commander_sight"
	);

	public record InputSnapshot(
		boolean forward,
		boolean backward,
		boolean left,
		boolean right,
		boolean brake,
		boolean firePrimary,
		boolean fireSecondary,
		boolean enterExitPressed,
		boolean shiftHeld,
		boolean cycleSeatNextPressed,
		boolean cycleSeatPrevPressed,
		boolean lrfPingPressed,
		boolean smokeDeployPressed,
		boolean fireExtinguisherPressed,
		boolean headlightsTogglePressed,
		boolean stabilizerTogglePressed,
		boolean repairTogglePressed,
		boolean essTogglePressed,
		boolean hunterKillerTogglePressed,
		boolean commanderSlewPressed,
		boolean irSpotlightTogglePressed,
		boolean deployTogglePressed,
		boolean podReloadPressed,
		boolean spotTargetPressed,
		boolean indirectChargeCyclePressed,
		boolean indirectArcTogglePressed,
		int quadrantAzimuthStep,
		int quadrantElevationStep,
		int ammoSlotRequested,
		boolean opticsTogglePressed,
		boolean zoomCyclePressed,
		int scrollZoomDelta,
		boolean sensorModeTogglePressed,
		boolean freeLookHeld,
		float[] aimWorld,
		double playerX,
		double playerY,
		double playerZ,
		double eyeX,
		double eyeY,
		double eyeZ,
		float[] lookDir,
		boolean hasExplicitLookTarget,
		int explicitLookTargetVehicleId,
		int localPlayerEntityId,
		boolean cabDoorsPressed,
		boolean rmbBoardPressed,
		boolean enterExitSharesCabDoorsKey
	) {
		public InputSnapshot {
			aimWorld = sanitizeAimWorld(aimWorld);
			lookDir = sanitizeLookDir(lookDir, eyeX, eyeY, eyeZ, aimWorld);
		}

		public static Builder builder() {
			return new Builder();
		}

		public static final class Builder {
			private boolean forward;
			private boolean backward;
			private boolean left;
			private boolean right;
			private boolean brake;
			private boolean firePrimary;
			private boolean fireSecondary;
			private boolean enterExitPressed;
			private boolean shiftHeld;
			private boolean cycleSeatNextPressed;
			private boolean cycleSeatPrevPressed;
			private boolean lrfPingPressed;
			private boolean smokeDeployPressed;
			private boolean fireExtinguisherPressed;
			private boolean headlightsTogglePressed;
			private boolean stabilizerTogglePressed;
			private boolean repairTogglePressed;
			private boolean essTogglePressed;
			private boolean hunterKillerTogglePressed;
			private boolean commanderSlewPressed;
			private boolean irSpotlightTogglePressed;
			private boolean deployTogglePressed;
			private boolean podReloadPressed;
			private boolean spotTargetPressed;
			private boolean indirectChargeCyclePressed;
			private boolean indirectArcTogglePressed;
			private int quadrantAzimuthStep;
			private int quadrantElevationStep;
			private int ammoSlotRequested = -1;
			private boolean opticsTogglePressed;
			private boolean zoomCyclePressed;
			private int scrollZoomDelta;
			private boolean sensorModeTogglePressed;
			private boolean freeLookHeld;
			private float[] aimWorld = new float[] {0.0f, 0.0f, -MAX_AIM_DISTANCE_M};
			private double playerX;
			private double playerY;
			private double playerZ;
			private boolean eyeSet;
			private double eyeX;
			private double eyeY;
			private double eyeZ;
			private float[] lookDir;
			private boolean hasExplicitLookTarget;
			private int explicitLookTargetVehicleId = -1;
			private int localPlayerEntityId;
			private boolean cabDoorsPressed;
			private boolean rmbBoardPressed;
			private boolean enterExitSharesCabDoorsKey;

			public Builder forward(boolean v) { this.forward = v; return this; }
			public Builder backward(boolean v) { this.backward = v; return this; }
			public Builder left(boolean v) { this.left = v; return this; }
			public Builder right(boolean v) { this.right = v; return this; }
			public Builder brake(boolean v) { this.brake = v; return this; }
			public Builder firePrimary(boolean v) { this.firePrimary = v; return this; }
			public Builder fireSecondary(boolean v) { this.fireSecondary = v; return this; }
			public Builder enterExitPressed(boolean v) { this.enterExitPressed = v; return this; }
			public Builder shiftHeld(boolean v) { this.shiftHeld = v; return this; }
			public Builder cycleSeatNextPressed(boolean v) { this.cycleSeatNextPressed = v; return this; }
			public Builder cycleSeatPrevPressed(boolean v) { this.cycleSeatPrevPressed = v; return this; }
			public Builder lrfPingPressed(boolean v) { this.lrfPingPressed = v; return this; }
			public Builder smokeDeployPressed(boolean v) { this.smokeDeployPressed = v; return this; }
			public Builder fireExtinguisherPressed(boolean v) { this.fireExtinguisherPressed = v; return this; }
			public Builder headlightsTogglePressed(boolean v) { this.headlightsTogglePressed = v; return this; }
			public Builder stabilizerTogglePressed(boolean v) { this.stabilizerTogglePressed = v; return this; }
			public Builder repairTogglePressed(boolean v) { this.repairTogglePressed = v; return this; }
			public Builder essTogglePressed(boolean v) { this.essTogglePressed = v; return this; }
			public Builder hunterKillerTogglePressed(boolean v) { this.hunterKillerTogglePressed = v; return this; }
			public Builder commanderSlewPressed(boolean v) { this.commanderSlewPressed = v; return this; }
			public Builder irSpotlightTogglePressed(boolean v) { this.irSpotlightTogglePressed = v; return this; }
			public Builder deployTogglePressed(boolean v) { this.deployTogglePressed = v; return this; }
			public Builder podReloadPressed(boolean v) { this.podReloadPressed = v; return this; }
			public Builder spotTargetPressed(boolean v) { this.spotTargetPressed = v; return this; }
			public Builder indirectChargeCyclePressed(boolean v) { this.indirectChargeCyclePressed = v; return this; }
			public Builder indirectArcTogglePressed(boolean v) { this.indirectArcTogglePressed = v; return this; }
			public Builder quadrantAzimuthStep(int v) { this.quadrantAzimuthStep = v; return this; }
			public Builder quadrantElevationStep(int v) { this.quadrantElevationStep = v; return this; }
			public Builder ammoSlotRequested(int v) { this.ammoSlotRequested = v; return this; }
			public Builder opticsTogglePressed(boolean v) { this.opticsTogglePressed = v; return this; }
			public Builder zoomCyclePressed(boolean v) { this.zoomCyclePressed = v; return this; }
			public Builder scrollZoomDelta(int v) { this.scrollZoomDelta = v; return this; }
			public Builder sensorModeTogglePressed(boolean v) { this.sensorModeTogglePressed = v; return this; }
			public Builder freeLookHeld(boolean v) { this.freeLookHeld = v; return this; }
			public Builder aimWorld(float[] v) { this.aimWorld = v; return this; }
			public Builder playerPos(double x, double y, double z) {
				this.playerX = x;
				this.playerY = y;
				this.playerZ = z;
				return this;
			}
			public Builder eyePos(double x, double y, double z) {
				this.eyeSet = true;
				this.eyeX = x;
				this.eyeY = y;
				this.eyeZ = z;
				return this;
			}
			public Builder lookDir(float dx, float dy, float dz) {
				this.lookDir = new float[] {dx, dy, dz};
				return this;
			}
			public Builder explicitLookTargetVehicleId(int vehicleId) {
				this.hasExplicitLookTarget = true;
				this.explicitLookTargetVehicleId = vehicleId;
				return this;
			}
			public Builder localPlayerEntityId(int v) { this.localPlayerEntityId = v; return this; }
			public Builder cabDoorsPressed(boolean v) { this.cabDoorsPressed = v; return this; }
			public Builder rmbBoardPressed(boolean v) { this.rmbBoardPressed = v; return this; }
			public Builder enterExitSharesCabDoorsKey(boolean v) { this.enterExitSharesCabDoorsKey = v; return this; }

			public InputSnapshot build() {
				double ex = eyeSet ? eyeX : playerX;
				double ey = eyeSet ? eyeY : playerY + DEFAULT_EYE_HEIGHT_M;
				double ez = eyeSet ? eyeZ : playerZ;
				return new InputSnapshot(
					forward, backward, left, right, brake,
					firePrimary, fireSecondary,
					enterExitPressed, shiftHeld,
					cycleSeatNextPressed, cycleSeatPrevPressed,
					lrfPingPressed, smokeDeployPressed, fireExtinguisherPressed,
					headlightsTogglePressed, stabilizerTogglePressed,
					repairTogglePressed, essTogglePressed,
					hunterKillerTogglePressed, commanderSlewPressed, irSpotlightTogglePressed,
					deployTogglePressed, podReloadPressed, spotTargetPressed,
					indirectChargeCyclePressed, indirectArcTogglePressed,
					quadrantAzimuthStep, quadrantElevationStep,
					ammoSlotRequested, opticsTogglePressed, zoomCyclePressed,
					scrollZoomDelta, sensorModeTogglePressed, freeLookHeld,
					aimWorld, playerX, playerY, playerZ,
					ex, ey, ez, lookDir,
					hasExplicitLookTarget, explicitLookTargetVehicleId,
					localPlayerEntityId, cabDoorsPressed, rmbBoardPressed, enterExitSharesCabDoorsKey
				);
			}
		}
	}

	private final ClientWorldState worldState;
	private final VehicleAssetRegistry assets;
	private final OpticsState optics;
	private final Consumer<ClientMessage> sink;

	private int inputSeq;
	private long lastInputSentMs = Long.MIN_VALUE;
	private boolean lastInputWasNeutral;
	private float[] lastAimWorld = new float[] {0.0f, 0.0f, -MAX_AIM_DISTANCE_M};
	private float[] lastCommanderAimWorld = new float[] {0.0f, 0.0f, -MAX_AIM_DISTANCE_M};
	private int localPlayerEntityId = Integer.MIN_VALUE;
	private int selectedAmmoSlot;
	private boolean headlightsOn;
	private boolean stabilizerOn = true;
	private boolean repairRequested;
	private long repairRequestedAtMs = Long.MIN_VALUE;
	private boolean essOn;
	private boolean irSpotlightOn;
	private boolean hunterKillerActive;
	private boolean prevFirePrimaryDown;
	private SeatBinding observedServerSeat;
	private int observedServerAmmoSlot;
	private boolean observedServerHeadlights;
	private boolean observedServerStabilizer = true;
	private boolean observedServerRepairing;
	private boolean observedServerEss;
	private boolean observedServerIrSpotlight;
	private double[] pendingExitPos;
	private Integer lookTargetVehicleId;
	private boolean seatConfirmationPending;
	private long pendingSeatSinceMs = Long.MIN_VALUE;
	private int manualChargeIndex = CHARGE_AUTO;
	private int manualArc = ARC_LOW;
	private int manualSalvoCount = 1;
	private String quadrantSpecId;
	private boolean spotFeedbackDirty;
	private SpotFeedback observedSpotFeedback;
	private long spotCooldownUntilMs = Long.MIN_VALUE;
	private long lastSpotFeedbackAtMs = Long.MIN_VALUE;
	private String enterExitKeyLabel = "E";
	private String cabDoorsKeyLabel = "F";
	private boolean enterExitSharesCabDoorsKey;
	private boolean cabDoorsSharesFpeKey;
	private boolean lookTargetLeftSide = true;
	private boolean pendingCabDoorSound;

	public VehicleInputController(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		OpticsState optics,
		Consumer<ClientMessage> sink
	) {
		this.worldState = Objects.requireNonNull(worldState, "worldState");
		this.assets = Objects.requireNonNull(assets, "assets");
		this.optics = Objects.requireNonNull(optics, "optics");
		this.sink = Objects.requireNonNull(sink, "sink");
		this.worldState.addClearListener(this::onWorldCleared);
		this.worldState.addApplyListener(this::onServerMessage);
	}

	public void setLocalPlayerEntityId(int localPlayerEntityId) {
		this.localPlayerEntityId = localPlayerEntityId;
		this.worldState.setLocalPlayerEntityId(localPlayerEntityId);
		reconcileState(localPlayerEntityId);
	}

	public void tick(InputSnapshot input, long nowMs) {
		Objects.requireNonNull(input, "input");
		this.localPlayerEntityId = input.localPlayerEntityId();
		this.enterExitSharesCabDoorsKey = input.enterExitSharesCabDoorsKey();
		this.worldState.setLocalPlayerEntityId(input.localPlayerEntityId());
		reconcileState(input.localPlayerEntityId());
		syncSpotFeedback(nowMs);

		if (seatConfirmationPending
			&& worldState.localSeat().isPresent()
			&& pendingSeatSinceMs != Long.MIN_VALUE
			&& nowMs - pendingSeatSinceMs >= SEAT_CONFIRM_TIMEOUT_MS) {
			unseatAndReset();
		}

		Optional<SeatBinding> seatOpt = worldState.localSeat();
		if (seatOpt.isPresent()) {
			lookTargetVehicleId = null;
		} else {
			updateLookTarget(input, nowMs);
		}

		if (input.spotTargetPressed()
			&& !isLocalPlayerIncapacitated(input.localPlayerEntityId())
			&& nowMs >= spotCooldownUntilMs) {
			int spotFlags = (seatOpt.isPresent() ? 1 : 0) | (optics.firstPersonOptics() ? 2 : 0);
			sink.accept(new SpotTargetRequest(
				new double[] {input.eyeX(), input.eyeY(), input.eyeZ()},
				input.lookDir(),
				spotFlags
			));
		}

		if (seatOpt.isEmpty()) {
			VehicleClientEntity target = lookTargetVehicle().orElse(null);
			VehicleAssets targetAssets = target != null ? resolveAssets(target.specId()) : null;
			if (target != null && hasCabDoors(targetAssets)) {
				boolean leftSide = isPlayerOnLeftDoorSide(target, null, input.playerX(), input.playerY(), input.playerZ());
				lookTargetLeftSide = leftSide;
				boolean doorOpen = target.isCabDoorOpen(leftSide);
				if (!doorOpen) {
					if (input.cabDoorsPressed() || (input.enterExitPressed() && input.enterExitSharesCabDoorsKey())) {
						target.toggleCabDoor(leftSide);
						pendingCabDoorSound = true;
					}
					return;
				}
				if (input.rmbBoardPressed() || (input.enterExitPressed() && !input.enterExitSharesCabDoorsKey())) {
					VehicleSpec targetSpec = targetAssets.spec();
					String seatId = pickCabSideEntrySeatId(
						targetSpec, leftSide, input.shiftHeld(),
						worldState.seatOccupants(target.vehicleId()), input.localPlayerEntityId()
					);
					if (tryEnterVehicleSeat(target, targetAssets, seatId, nowMs)) {
						target.setCabDoorOpen(leftSide, false);
					}
					return;
				}
				if (input.cabDoorsPressed()) {
					target.toggleCabDoor(leftSide);
					pendingCabDoorSound = true;
				}
				return;
			}
			if (input.enterExitPressed()) {
				tryEnterLookTargetVehicle(input, nowMs);
			}
			return;
		}

		if (input.enterExitPressed()) {
			SeatBinding seat = seatOpt.get();
			VehicleClientEntity exitVeh = worldState.vehicle(seat.vehicleId()).orElse(null);
			VehicleAssets exitAssets = exitVeh != null ? resolveAssets(exitVeh.specId()) : null;
			SeatDef exitSeatDef = exitAssets == null ? null : exitAssets.spec().findSeat(seat.seatId()).orElse(null);
			boolean cabDoorExit = exitVeh != null
				&& hasCabDoors(exitAssets)
				&& OpticsState.hasCabInterior(exitAssets, exitSeatDef)
				&& Math.abs(exitVeh.currState().rollRad()) <= 0.85f;
			boolean leftDoor = isLeftCabDoorSeat(exitSeatDef, seat.seatId());
			if (cabDoorExit && !exitVeh.isCabDoorOpen(leftDoor)) {
				if (!input.cabDoorsPressed()) {
					exitVeh.triggerCabDoorExitHint(nowMs);
				}
			} else {
				if (exitVeh != null) {
					exitVeh.clearCabDoorExitHint();
					VehicleSpec exitSpec = exitAssets != null ? exitAssets.spec() : null;
					pendingExitPos = computeLocalExitPosition(exitVeh, exitSpec, seat.seatId());
					if (cabDoorExit) {
						exitVeh.swingCabDoorForExit(leftDoor, nowMs);
					}
				}
				sink.accept(new SeatAction(SeatActionKind.EXIT, seat.vehicleId(), seat.seatId()));
				unseatAndReset();
				return;
			}
		}

		SeatBinding seat = seatOpt.get();
		VehicleClientEntity vehicle = worldState.vehicle(seat.vehicleId()).orElse(null);
		if (vehicle == null || vehicle.isKnockedOut()) {
			unseatAndReset();
			return;
		}

		VehicleAssets vehicleAssets = resolveAssets(vehicle.specId());
		VehicleSpec spec = vehicleAssets != null ? vehicleAssets.spec() : null;
		SeatDef preSwitchSeatDef = spec == null ? null : spec.findSeat(seat.seatId()).orElse(null);

		if (input.cabDoorsPressed() && hasCabDoors(vehicleAssets) && OpticsState.hasCabInterior(vehicleAssets, preSwitchSeatDef)) {
			boolean leftDoor = isLeftCabDoorSeat(preSwitchSeatDef, seat.seatId());
			vehicle.toggleCabDoor(leftDoor);
			pendingCabDoorSound = true;
		}

		if (input.cycleSeatNextPressed() || input.cycleSeatPrevPressed()) {
			int step = input.cycleSeatNextPressed() ? 1 : -1;
			List<String> seatIds = seatOrderForSpec(spec);
			int currentIdx = seatIds.indexOf(seat.seatId());
			if (currentIdx >= 0 && seatIds.size() > 1) {
				Map<String, Integer> occupants = worldState.seatOccupants(seat.vehicleId());
				String nextSeatId = null;
				for (int attempt = 1; attempt < seatIds.size(); attempt++) {
					String candidate = seatIds.get(Math.floorMod(currentIdx + step * attempt, seatIds.size()));
					Integer occId = occupants.get(candidate);
					if (occId == null || occId == localPlayerEntityId) {
						nextSeatId = candidate;
						break;
					}
				}
				if (nextSeatId != null && !nextSeatId.equals(seat.seatId())) {
					worldState.setLocalSeat(seat.vehicleId(), nextSeatId);
					seat = new SeatBinding(seat.vehicleId(), nextSeatId);
					seatConfirmationPending = true;
					pendingSeatSinceMs = nowMs;
					seedObservedServerState(seat, vehicle.currState());
					SeatDef nextSeatDef = spec == null ? null : spec.findSeat(nextSeatId).orElse(null);
					OpticDef nextOptic = resolveOptic(spec, nextSeatId).orElse(null);
					optics.setActiveSeatContext(
						seat.vehicleId(),
						nextOptic != null ? nextOptic.id() : "",
						nextSeatDef != null ? nextSeatDef.role() : null
					);
					optics.clampToOptic(nextOptic);
					optics.clampVehicleCameraMode(OpticsState.hasCabInterior(vehicleAssets, nextSeatDef));
					sink.accept(new SeatAction(SeatActionKind.SWITCH_SEAT, seat.vehicleId(), nextSeatId));
				}
			}
		}

		SeatDef activeSeatDef = spec == null ? null : spec.findSeat(seat.seatId()).orElse(null);
		OpticDef activeOptic = resolveOptic(spec, seat.seatId()).orElse(null);
		optics.setActiveSeatContext(
			seat.vehicleId(),
			activeOptic != null ? activeOptic.id() : "",
			activeSeatDef != null ? activeSeatDef.role() : null
		);
		optics.clampVehicleCameraMode(OpticsState.hasCabInterior(vehicleAssets, activeSeatDef));

		if (input.headlightsTogglePressed()) {
			headlightsOn = !headlightsOn;
		}
		if (input.stabilizerTogglePressed()) {
			stabilizerOn = !stabilizerOn;
		}
		if (input.repairTogglePressed()) {
			repairRequested = !repairRequested;
			repairRequestedAtMs = repairRequested ? nowMs : Long.MIN_VALUE;
		}
		expireUnackedRepair(vehicle, nowMs);
		if (input.essTogglePressed() && hasEss(spec)) {
			essOn = !essOn;
		}
		if (input.irSpotlightTogglePressed() && hasIrSpotlight(spec)) {
			irSpotlightOn = !irSpotlightOn;
		}
		if (input.hunterKillerTogglePressed() && OpticsState.hasHunterKiller(spec)) {
			hunterKillerActive = !hunterKillerActive;
		}
		if (input.ammoSlotRequested() >= 0) {
			int maxSlots = mainAmmoCount(spec);
			if (input.ammoSlotRequested() < maxSlots) {
				selectedAmmoSlot = input.ammoSlotRequested();
			}
		}
		if (input.opticsTogglePressed()) {
			optics.toggleFirstPersonOptics();
		}
		if (input.zoomCyclePressed() && optics.firstPersonOptics()) {
			optics.cycleZoom(activeOptic, 1);
		}
		if (input.scrollZoomDelta() != 0) {
			if (optics.firstPersonOptics()) {
				optics.stepZoomClamped(activeOptic, Integer.signum(input.scrollZoomDelta()));
			} else if (!optics.isFirstPersonCab()) {
				optics.adjustThirdPersonZoom(input.scrollZoomDelta());
			}
		}
		if (input.sensorModeTogglePressed() && optics.firstPersonOptics()) {
			optics.cycleSensorMode(activeOptic);
		}

		optics.setFreeLookActive(input.freeLookHeld());
		optics.setHunterKillerActive(hunterKillerActive);

		boolean lmbRising = input.firePrimary() && !prevFirePrimaryDown;
		prevFirePrimaryDown = input.firePrimary();

		float[] aimWorld;
		float[] commanderAimWorld;
		boolean commanderSlewRequested = false;
		boolean effectiveFirePrimary = input.firePrimary();
		if (hunterKillerActive) {
			commanderAimWorld = input.aimWorld();
			lastCommanderAimWorld = commanderAimWorld;
			commanderSlewRequested = input.commanderSlewPressed() || lmbRising || input.lrfPingPressed();
			if (commanderSlewRequested) {
				lastAimWorld = commanderAimWorld;
			}
			aimWorld = lastAimWorld;
			effectiveFirePrimary = false;
		} else if (optics.isFreeLookActive() || optics.isNonAimingCameraMode()) {
			aimWorld = lastAimWorld;
			commanderAimWorld = aimWorld;
		} else {
			aimWorld = input.aimWorld();
			lastAimWorld = aimWorld;
			commanderAimWorld = aimWorld;
			lastCommanderAimWorld = aimWorld;
		}

		if (input.lrfPingPressed() && (activeOptic == null || activeOptic.hasLrf())) {
			sink.accept(new LrfPing(seat.vehicleId(), hunterKillerActive ? commanderAimWorld : aimWorld));
		}
		if (input.smokeDeployPressed()) {
			sink.accept(new SmokeDeploy());
		}
		if (input.fireExtinguisherPressed()) {
			sink.accept(new FireExtinguisher());
		}

		syncQuadrantSpecDefaults(spec);
		if (input.deployTogglePressed()) {
			buildDeployToggle(vehicle, spec).ifPresent(sink);
		}
		if (input.podReloadPressed()) {
			buildPodReloadOrder(seat.vehicleId(), spec).ifPresent(sink);
		}
		if (spec != null && spec.indirectFire() != null) {
			handleManualQuadrantInputs(seat.vehicleId(), spec, input);
		}

		// Emit on every client tick (20 Hz) — removing the 50 ms wall-clock gate prevents 49 ms tick skips (10 Hz stutter).
		float throttle = (input.forward() ? 1.0f : 0.0f) - (input.backward() ? 1.0f : 0.0f);
		float steer = (input.right() ? 1.0f : 0.0f) - (input.left() ? 1.0f : 0.0f);
		lastInputSentMs = nowMs;
		lastInputWasNeutral = throttle == 0.0f
			&& steer == 0.0f
			&& !input.brake()
			&& !effectiveFirePrimary
			&& !input.fireSecondary();
		sink.accept(new VehicleInput(
			seat.vehicleId(),
			++inputSeq,
			throttle,
			steer,
			input.brake(),
			aimWorld,
			effectiveFirePrimary,
			input.fireSecondary(),
			selectedAmmoSlot,
			headlightsOn,
			stabilizerOn,
			optics.effectiveOpticMode(),
			optics.effectiveZoomIndex(),
			repairRequested,
			essOn,
			irSpotlightOn,
			hunterKillerActive,
			commanderSlewRequested,
			commanderAimWorld
		));
	}

	/**
	 * Sends a zeroed {@link VehicleInput} (throttle=0, steer=0, brake=false, fire=false)
	 * preserving the last aim point and toggle/optic state when a modal GUI interrupts driving.
	 */
	public void sendNeutralInput(int localPlayerEntityId, long nowMs) {
		this.localPlayerEntityId = localPlayerEntityId;
		this.worldState.setLocalPlayerEntityId(localPlayerEntityId);
		reconcileState(localPlayerEntityId);
		Optional<SeatBinding> seatOpt = worldState.localSeat();
		if (seatOpt.isEmpty()) {
			return;
		}
		worldState.vehicle(seatOpt.get().vehicleId()).ifPresent(veh -> expireUnackedRepair(veh, nowMs));
		if (!lastInputWasNeutral || lastInputSentMs == Long.MIN_VALUE || nowMs - lastInputSentMs >= INPUT_INTERVAL_MS) {
			lastInputSentMs = nowMs;
			lastInputWasNeutral = true;
			sink.accept(new VehicleInput(
				seatOpt.get().vehicleId(),
				++inputSeq,
				0.0f,
				0.0f,
				false,
				lastAimWorld,
				false,
				false,
				selectedAmmoSlot,
				headlightsOn,
				stabilizerOn,
				optics.effectiveOpticMode(),
				optics.effectiveZoomIndex(),
				repairRequested,
				essOn,
				irSpotlightOn,
				hunterKillerActive,
				false,
				lastCommanderAimWorld
			));
		}
	}

	/**
	 * Enforces immediate optics/seat reset on knockout, non-alive medical state, or missing vehicle.
	 */
	public void reconcileState(int localPlayerEntityId) {
		Optional<MedicalState> med = worldState.localMedical(localPlayerEntityId);
		if (med.isPresent() && med.get().lifeState() != LifeStateKind.ALIVE) {
			unseatAndReset();
			return;
		}
		Optional<SeatBinding> seat = worldState.localSeat();
		if (seat.isEmpty()) {
			optics.resetAll();
			resetControlDefaults();
			return;
		}
		Optional<VehicleClientEntity> veh = worldState.vehicle(seat.get().vehicleId());
		if (veh.isEmpty() || veh.get().isKnockedOut()) {
			unseatAndReset();
			return;
		}
		VehicleAssets va = resolveAssets(veh.get().specId());
		VehicleSpec spec = va != null ? va.spec() : null;
		SeatDef activeSeatDef = spec == null ? null : spec.findSeat(seat.get().seatId()).orElse(null);
		OpticDef activeOptic = resolveOptic(spec, seat.get().seatId()).orElse(null);
		optics.setActiveSeatContext(
			seat.get().vehicleId(),
			activeOptic != null ? activeOptic.id() : "",
			activeSeatDef != null ? activeSeatDef.role() : null
		);
		optics.clampVehicleCameraMode(OpticsState.hasCabInterior(va, activeSeatDef));
	}

	/**
	 * Returns the vehicle currently under the unseated player's crosshair within boarding reach and clear LOS.
	 */
	public boolean isSeatConfirmationPending() {
		return seatConfirmationPending;
	}

	public Optional<VehicleClientEntity> lookTargetVehicle() {
		if (worldState.localSeat().isPresent()
			|| lookTargetVehicleId == null
			|| isLocalPlayerIncapacitated(localPlayerEntityId)) {
			return Optional.empty();
		}
		return worldState.vehicle(lookTargetVehicleId).filter(v -> !v.isKnockedOut());
	}

	public static boolean hasCabDoors(VehicleAssets va) {
		return va != null
			&& (va.geo().findBone("door_left").isPresent() || va.geo().findBone("door_right").isPresent());
	}

	/**
	 * Determines whether a world position lies on the left ({@code door_left} / {@code driver_main}, hull-local {@code X <= 0})
	 * or right ({@code door_right} / {@code commander_sight}, hull-local {@code X > 0}) side of a vehicle.
	 */
	public static boolean isPlayerOnLeftDoorSide(
		VehicleClientEntity vehicle,
		InterpolatedVehiclePose interp,
		double px,
		double py,
		double pz
	) {
		if (vehicle == null && interp == null) {
			return true;
		}
		double hx;
		double hy;
		double hz;
		Quaternionf rot;
		if (interp != null) {
			hx = interp.x();
			hy = interp.y();
			hz = interp.z();
			rot = interp.chassisRot();
		} else {
			VehicleState st = vehicle.currState();
			hx = st.pos()[0];
			hy = st.pos()[1];
			hz = st.pos()[2];
			rot = InterpolationMath.chassisRotationYXZ(st.yawRad(), st.pitchRad(), st.rollRad());
		}
		Vector3f local = new Quaternionf(rot).conjugate().transform(
			new Vector3f((float) (px - hx), (float) (py - hy), (float) (pz - hz))
		);
		return local.x <= 0.0f;
	}

	public void setKeyLabels(String enterExitLabel, String cabDoorsLabel) {
		if (enterExitLabel != null && !enterExitLabel.isBlank()) {
			this.enterExitKeyLabel = enterExitLabel;
		}
		if (cabDoorsLabel != null && !cabDoorsLabel.isBlank()) {
			this.cabDoorsKeyLabel = cabDoorsLabel;
		}
	}

	public void setKeyConflicts(boolean enterExitSharesCabDoors, boolean cabDoorsSharesFpe) {
		this.enterExitSharesCabDoorsKey = enterExitSharesCabDoors;
		this.cabDoorsSharesFpeKey = cabDoorsSharesFpe;
	}

	public boolean isInsideCabDoorPromptAllowed(VehicleClientEntity vehicle) {
		if (enterExitSharesCabDoorsKey) {
			return false;
		}
		return !(cabDoorsSharesFpeKey && vehicle != null && vehicle.isFireActive());
	}

	public boolean consumePendingCabDoorSound() {
		boolean out = pendingCabDoorSound;
		pendingCabDoorSound = false;
		return out;
	}

	public String cabDoorsKeyLabel() {
		return cabDoorsKeyLabel;
	}

	/**
	 * Computes hull-relative head look yaw in degrees, positive when looking LEFT (CCW) and negative when looking RIGHT (CW).
	 */
	public static float computeHullRelativeYawDeg(InterpolatedVehiclePose interp, float playerYawDeg) {
		if (interp == null || !Float.isFinite(playerYawDeg)) {
			return 0.0f;
		}
		float[] hullFwd = interp.toWorldDirection(null, new float[] {0.0f, 0.0f, -1.0f});
		float hullYawDeg = (float) Math.toDegrees(Math.atan2(-hullFwd[0], hullFwd[2]));
		return -InterpolationMath.wrapDegrees(playerYawDeg - hullYawDeg);
	}

	public static boolean isLeftCabDoorSeat(SeatDef seatDef, String seatId) {
		if (seatDef != null) {
			return seatDef.seatPos()[0] >= 0.0f;
		}
		return !"commander_sight".equals(seatId);
	}

	/**
	 * Contextual inside-cab door prompt: immediately displays {@code "[F] Сначала откройте дверь"}
	 * when the player attempts to exit with a closed door, and in {@code FIRST_PERSON_CAB} displays
	 * open/close prompts when looking toward their adjacent side door (> 35 deg left / < -35 deg right).
	 */
	public static Optional<String> computeInsideCabDoorPrompt(
		VehicleClientEntity vehicle,
		VehicleAssets va,
		SeatDef seatDef,
		OpticsState optics,
		float hullRelYawDeg,
		String cabDoorsKeyLabel
	) {
		return computeInsideCabDoorPrompt(vehicle, va, seatDef, optics, hullRelYawDeg, cabDoorsKeyLabel, true, System.currentTimeMillis());
	}

	public static Optional<String> computeInsideCabDoorPrompt(
		VehicleClientEntity vehicle,
		VehicleAssets va,
		SeatDef seatDef,
		OpticsState optics,
		float hullRelYawDeg,
		String cabDoorsKeyLabel,
		boolean cabDoorPromptAllowed
	) {
		return computeInsideCabDoorPrompt(vehicle, va, seatDef, optics, hullRelYawDeg, cabDoorsKeyLabel, cabDoorPromptAllowed, System.currentTimeMillis());
	}

	public static Optional<String> computeInsideCabDoorPrompt(
		VehicleClientEntity vehicle,
		VehicleAssets va,
		SeatDef seatDef,
		OpticsState optics,
		float hullRelYawDeg,
		String cabDoorsKeyLabel,
		boolean cabDoorPromptAllowed,
		long nowMs
	) {
		if (!cabDoorPromptAllowed || vehicle == null || va == null || seatDef == null || optics == null
			|| !hasCabDoors(va) || !OpticsState.hasCabInterior(va, seatDef)) {
			return Optional.empty();
		}
		String key = (cabDoorsKeyLabel == null || cabDoorsKeyLabel.isBlank()) ? "F" : cabDoorsKeyLabel;
		boolean leftDoor = isLeftCabDoorSeat(seatDef, seatDef.id());
		if (vehicle.isCabDoorExitHintActive(nowMs) && !vehicle.isCabDoorOpen(leftDoor)) {
			return Optional.of("[" + key + "] Сначала откройте дверь");
		}
		if (!optics.isFirstPersonCab() || !Float.isFinite(hullRelYawDeg)) {
			return Optional.empty();
		}
		float seatGeoX = seatDef.seatPos()[0];
		if (seatGeoX > 1.0f && hullRelYawDeg > 35.0f) {
			boolean open = vehicle.isCabDoorOpen(true);
			return Optional.of("[" + key + "] " + (open ? "Закрыть дверь" : "Открыть дверь"));
		}
		if (seatGeoX < -1.0f && hullRelYawDeg < -35.0f) {
			boolean open = vehicle.isCabDoorOpen(false);
			return Optional.of("[" + key + "] " + (open ? "Закрыть дверь" : "Открыть дверь"));
		}
		return Optional.empty();
	}

	public record CalloutAction(String keyLabel, String label) {
	}

	public record InteractionCallout(
		String vehicleName,
		String partLabel,
		List<CalloutAction> actions,
		boolean cabDoor,
		boolean leftSide
	) {
	}

	public boolean lookTargetLeftSide() {
		return lookTargetLeftSide;
	}

	/**
	 * Structured inside-cab door callout matching the world-anchored tooltip style.
	 */
	public static Optional<InteractionCallout> computeInsideCabDoorCallout(
		VehicleClientEntity vehicle,
		VehicleAssets va,
		SeatDef seatDef,
		OpticsState optics,
		float hullRelYawDeg,
		String cabDoorsKeyLabel,
		boolean cabDoorPromptAllowed,
		long nowMs
	) {
		if (!cabDoorPromptAllowed || vehicle == null || va == null || seatDef == null || optics == null
			|| !hasCabDoors(va) || !OpticsState.hasCabInterior(va, seatDef)) {
			return Optional.empty();
		}
		String key = (cabDoorsKeyLabel == null || cabDoorsKeyLabel.isBlank()) ? "F" : cabDoorsKeyLabel;
		String vehName = va.spec().displayName();
		boolean leftDoor = isLeftCabDoorSeat(seatDef, seatDef.id());
		String partLabel = leftDoor ? "Левая дверь" : "Правая дверь";
		if (vehicle.isCabDoorExitHintActive(nowMs) && !vehicle.isCabDoorOpen(leftDoor)) {
			return Optional.of(new InteractionCallout(
				vehName, partLabel, List.of(new CalloutAction(key, "Сначала откройте дверь")), true, leftDoor
			));
		}
		if (!optics.isFirstPersonCab() || !Float.isFinite(hullRelYawDeg)) {
			return Optional.empty();
		}
		float seatGeoX = seatDef.seatPos()[0];
		if (seatGeoX > 1.0f && hullRelYawDeg > 35.0f) {
			boolean open = vehicle.isCabDoorOpen(true);
			return Optional.of(new InteractionCallout(
				vehName, "Левая дверь", List.of(new CalloutAction(key, open ? "Закрыть дверь" : "Открыть дверь")), true, true
			));
		}
		if (seatGeoX < -1.0f && hullRelYawDeg < -35.0f) {
			boolean open = vehicle.isCabDoorOpen(false);
			return Optional.of(new InteractionCallout(
				vehName, "Правая дверь", List.of(new CalloutAction(key, open ? "Закрыть дверь" : "Открыть дверь")), true, false
			));
		}
		return Optional.empty();
	}

	/**
	 * Structured on-foot interaction callout (vehicle name + door/hatch part + keycap action lines).
	 */
	public Optional<InteractionCallout> enterableCallout(boolean holdingTacticalRadio) {
		return lookTargetVehicle().map(veh -> {
			VehicleAssets va = resolveAssets(veh.specId());
			VehicleSpec spec = va != null ? va.spec() : null;
			String name = spec != null ? spec.displayName() : veh.specId();
			if (hasCabDoors(va)) {
				String partLabel = lookTargetLeftSide ? "Левая дверь" : "Правая дверь";
				if (veh.isCabDoorOpen(lookTargetLeftSide)) {
					String seatId = pickCabSideEntrySeatId(
						spec, lookTargetLeftSide, false,
						worldState.seatOccupants(veh.vehicleId()), localPlayerEntityId
					);
					if (seatId == null) {
						return new InteractionCallout(
							name, partLabel, List.of(new CalloutAction(cabDoorsKeyLabel, "Закрыть дверь")), true, lookTargetLeftSide
						);
					}
					String seatLabel = formatSeatPromptLabel(spec, seatId);
					String boardKey = holdingTacticalRadio ? enterExitKeyLabel : "ПКМ";
					return new InteractionCallout(
						name,
						partLabel,
						List.of(
							new CalloutAction(boardKey, "Сесть (" + seatLabel + ")"),
							new CalloutAction(cabDoorsKeyLabel, "Закрыть дверь")
						),
						true,
						lookTargetLeftSide
					);
				}
				return new InteractionCallout(
					name, partLabel, List.of(new CalloutAction(cabDoorsKeyLabel, "Открыть дверь")), true, lookTargetLeftSide
				);
			}
			return new InteractionCallout(
				name, "Люк", List.of(new CalloutAction(enterExitKeyLabel, "Сесть")), false, true
			);
		});
	}

	/**
	 * Dynamic HUD boarding prompt reflecting cab door state and bound key labels:
	 * {@code "[F] Открыть дверь"} -> {@code "[ПКМ] Сесть (Водитель) | [F] Закрыть дверь"} (or {@code "[E] ..."}
	 * when holding {@code tactical_radio}, since RMB opens the radio screen) for cabbed vehicles,
	 * or {@code "[<enterKey>] Сесть в <name>"} for non-cab armor.
	 */
	public Optional<String> enterablePrompt() {
		return enterablePrompt(false);
	}

	public Optional<String> enterablePrompt(boolean holdingTacticalRadio) {
		return lookTargetVehicle().map(veh -> {
			VehicleAssets va = resolveAssets(veh.specId());
			VehicleSpec spec = va != null ? va.spec() : null;
			String name = spec != null ? spec.displayName() : veh.specId();
			if (hasCabDoors(va)) {
				if (veh.isCabDoorOpen(lookTargetLeftSide)) {
					String seatId = pickCabSideEntrySeatId(
						spec, lookTargetLeftSide, false,
						worldState.seatOccupants(veh.vehicleId()), localPlayerEntityId
					);
					if (seatId == null) {
						return "[" + cabDoorsKeyLabel + "] Закрыть дверь";
					}
					String seatLabel = formatSeatPromptLabel(spec, seatId);
					return formatOpenCabDoorPrompt(
						holdingTacticalRadio ? enterExitKeyLabel : "ПКМ",
						seatLabel,
						cabDoorsKeyLabel
					);
				}
				return "[" + cabDoorsKeyLabel + "] Открыть дверь";
			}
			return "[" + enterExitKeyLabel + "] Сесть в " + name;
		});
	}

	static String formatOpenCabDoorPrompt(String boardKeyLabel, String seatLabel, String cabDoorsKeyLabel) {
		return "[" + boardKeyLabel + "] Сесть (" + seatLabel + ") | [" + cabDoorsKeyLabel + "] Закрыть дверь";
	}

	private static String formatSeatPromptLabel(VehicleSpec spec, String seatId) {
		if (seatId == null) {
			return "Место";
		}
		SeatDef def = spec == null ? null : spec.findSeat(seatId).orElse(null);
		if (def != null) {
			return switch (def.role()) {
				case DRIVER_MAIN -> "Водитель";
				case COMMANDER_SIGHT -> "Командир";
				case GUNNER_OVERRIDE, RCWS_MG -> "Наводчик";
			};
		}
		return "commander_sight".equals(seatId) ? "Командир" : "Водитель";
	}

	public boolean isHeadlightsOn() {
		return headlightsOn;
	}

	public boolean isStabilizerOn() {
		return stabilizerOn;
	}

	public boolean isRepairRequested() {
		return repairRequested;
	}

	public boolean isEssOn() {
		return essOn;
	}

	public boolean isIrSpotlightOn() {
		return irSpotlightOn;
	}

	public boolean isHunterKillerActive() {
		return hunterKillerActive;
	}

	public int selectedAmmoSlot() {
		return selectedAmmoSlot;
	}

	public int manualChargeIndex() {
		return manualChargeIndex;
	}

	public int manualArc() {
		return manualArc;
	}

	public int manualSalvoCount() {
		return manualSalvoCount;
	}

	public Optional<SpotFeedback> latestSpotFeedback() {
		return Optional.ofNullable(observedSpotFeedback != null ? observedSpotFeedback : worldState.latestSpotFeedback().orElse(null));
	}

	public float spotCooldownRemainingS(long nowMs) {
		syncSpotFeedback(nowMs);
		if (spotCooldownUntilMs == Long.MIN_VALUE || nowMs >= spotCooldownUntilMs) {
			return 0.0f;
		}
		return (spotCooldownUntilMs - nowMs) / 1000.0f;
	}

	public float spotFeedbackAgeS(long nowMs) {
		syncSpotFeedback(nowMs);
		if (lastSpotFeedbackAtMs == Long.MIN_VALUE || nowMs < lastSpotFeedbackAtMs) {
			return Float.POSITIVE_INFINITY;
		}
		return (nowMs - lastSpotFeedbackAtMs) / 1000.0f;
	}

	public static int cycleChargeIndex(int currentChargeIndex, int chargeCount) {
		if (chargeCount <= 0) {
			return CHARGE_AUTO;
		}
		int clampedCount = Math.min(8, chargeCount);
		if (currentChargeIndex == CHARGE_AUTO || currentChargeIndex < 0 || currentChargeIndex >= clampedCount) {
			return 0;
		}
		int next = currentChargeIndex + 1;
		return next >= clampedCount ? CHARGE_AUTO : next;
	}

	public static int cycleSalvoPreset(int currentSalvo, List<Integer> presets) {
		if (presets == null || presets.isEmpty()) {
			return Math.max(1, currentSalvo);
		}
		int idx = presets.indexOf(currentSalvo);
		if (idx < 0) {
			return Math.clamp(presets.getFirst(), 1, 255);
		}
		return Math.clamp(presets.get((idx + 1) % presets.size()), 1, 255);
	}

	public static int toggleArc(int currentArc, boolean allowHighAngle) {
		if (!allowHighAngle) {
			return ARC_LOW;
		}
		return currentArc == ARC_LOW ? ARC_HIGH : ARC_LOW;
	}

	public static float quadrantStepRadians(int stepDirection, boolean fineShift) {
		int dir = Integer.signum(stepDirection);
		if (dir == 0) {
			return 0.0f;
		}
		return (float) Math.toRadians(dir * (fineShift ? QUADRANT_FINE_DEG : QUADRANT_COARSE_DEG));
	}

	public static Optional<DeployToggle> buildDeployToggle(VehicleClientEntity vehicle, VehicleSpec spec) {
		if (vehicle == null || spec == null || spec.deploy() == null || spec.deploy().kind() == DeployKind.NONE) {
			return Optional.empty();
		}
		int ext = vehicle.extFlags();
		boolean deployedOrDeploying = (ext & (Sector0Flags.EXT_FLAG_DEPLOYED | Sector0Flags.EXT_FLAG_DEPLOYING)) != 0;
		return Optional.of(new DeployToggle(vehicle.vehicleId(), !deployedOrDeploying));
	}

	public static Optional<IndirectFireOrder> buildPodReloadOrder(int vehicleId, VehicleSpec spec) {
		if (spec == null || spec.indirectFire() == null || spec.indirectFire().podReload() == null) {
			return Optional.empty();
		}
		return Optional.of(new IndirectFireOrder(vehicleId, ACTION_RELOAD_POD));
	}

	public Optional<double[]> consumePendingExitPos() {
		double[] out = pendingExitPos;
		pendingExitPos = null;
		return Optional.ofNullable(out);
	}

	public Optional<SeatDef> currentSeat() {
		Optional<SeatBinding> binding = worldState.localSeat();
		if (binding.isEmpty()) {
			return Optional.empty();
		}
		Optional<VehicleClientEntity> veh = worldState.vehicle(binding.get().vehicleId());
		if (veh.isEmpty()) {
			return Optional.empty();
		}
		VehicleSpec spec = resolveSpec(veh.get().specId());
		return spec == null ? Optional.empty() : spec.findSeat(binding.get().seatId());
	}

	public Optional<OpticDef> currentOptic() {
		Optional<SeatBinding> binding = worldState.localSeat();
		if (binding.isEmpty()) {
			return Optional.empty();
		}
		Optional<VehicleClientEntity> veh = worldState.vehicle(binding.get().vehicleId());
		if (veh.isEmpty()) {
			return Optional.empty();
		}
		return resolveOptic(resolveSpec(veh.get().specId()), binding.get().seatId());
	}

	/**
	 * Computes {@code chassisPos + right * 3m} at {@code chassisPos.y} matching server fallback exit offset.
	 */
	public static double[] computeLocalExitPosition(VehicleClientEntity vehicle) {
		return computeLocalExitPosition(vehicle, null, null);
	}

	/**
	 * Computes the side-accurate local dismount position: cabbed seats exit strictly beside their own door
	 * (left door {@code -X_hull} for {@code driver_main} / center seat; right door {@code +X_hull} for
	 * {@code commander_sight}) aligned with the cab seat Z; non-cab armor keeps the standard {@code +right * 3 m} exit.
	 */
	public static double[] computeLocalExitPosition(VehicleClientEntity vehicle, VehicleSpec spec, String seatId) {
		VehicleState s = vehicle.currState();
		boolean tipped = Math.abs(s.rollRad()) > 0.70f;
		Quaternionf rot = tipped
			? InterpolationMath.chassisRotationYXZ(s.yawRad(), 0.0f, 0.0f)
			: InterpolationMath.chassisRotationYXZ(s.yawRad(), s.pitchRad(), s.rollRad());
		SeatDef seatDef = (spec != null && seatId != null) ? spec.findSeat(seatId).orElse(null) : null;
		if (seatDef != null && "cab".equals(seatDef.parentBone())) {
			float unitsPerMeter = Float.isFinite(spec.unitsPerMeter()) && spec.unitsPerMeter() > 0.0f
				? spec.unitsPerMeter()
				: 16.0f;
			float halfWidth = spec.mobility().hullHalfExtentsU()[0] / unitsPerMeter;
			float halfHeight = spec.mobility().hullHalfExtentsU()[1] / unitsPerMeter;
			boolean leftDoor = isLeftCabDoorSeat(seatDef, seatId);
			float clearance = tipped ? Math.max(halfWidth, halfHeight) + 1.45f : halfWidth + 1.15f;
			float sideOffset = leftDoor ? -clearance : clearance;
			float seatZ = seatDef.seatPos()[2] / unitsPerMeter;
			Vector3f worldOff = rot.transform(new Vector3f(sideOffset, 0.0f, seatZ));
			return new double[] {
				s.pos()[0] + worldOff.x,
				s.pos()[1],
				s.pos()[2] + worldOff.z
			};
		}
		Vector3f right = rot.transform(new Vector3f(1.0f, 0.0f, 0.0f));
		return new double[] {
			s.pos()[0] + right.x * 3.0,
			s.pos()[1],
			s.pos()[2] + right.z * 3.0
		};
	}

	public static float[] sanitizeAimWorld(float[] raw) {
		if (raw == null || raw.length != 3) {
			return new float[] {0.0f, 0.0f, -MAX_AIM_DISTANCE_M};
		}
		float x = Float.isFinite(raw[0]) ? raw[0] : 0.0f;
		float y = Float.isFinite(raw[1]) ? raw[1] : 0.0f;
		float z = Float.isFinite(raw[2]) ? raw[2] : -MAX_AIM_DISTANCE_M;
		return new float[] {x, y, z};
	}

	private static float[] sanitizeLookDir(float[] raw, double eyeX, double eyeY, double eyeZ, float[] aimWorld) {
		double dx;
		double dy;
		double dz;
		if (raw != null && raw.length == 3
			&& Float.isFinite(raw[0]) && Float.isFinite(raw[1]) && Float.isFinite(raw[2])) {
			dx = raw[0];
			dy = raw[1];
			dz = raw[2];
		} else {
			dx = aimWorld[0] - eyeX;
			dy = aimWorld[1] - eyeY;
			dz = aimWorld[2] - eyeZ;
		}
		double lenSq = dx * dx + dy * dy + dz * dz;
		if (!Double.isFinite(lenSq) || lenSq < 1e-8) {
			return new float[] {0.0f, 0.0f, -1.0f};
		}
		double inv = 1.0 / Math.sqrt(lenSq);
		return new float[] {(float) (dx * inv), (float) (dy * inv), (float) (dz * inv)};
	}

	private boolean isLocalPlayerIncapacitated(int entityId) {
		if (entityId == Integer.MIN_VALUE) {
			return false;
		}
		Optional<MedicalState> med = worldState.localMedical(entityId);
		return med.isPresent() && med.get().lifeState() != LifeStateKind.ALIVE;
	}

	private void updateLookTarget(InputSnapshot input, long nowMs) {
		if (isLocalPlayerIncapacitated(input.localPlayerEntityId())) {
			lookTargetVehicleId = null;
			return;
		}
		if (input.hasExplicitLookTarget()) {
			lookTargetVehicleId = input.explicitLookTargetVehicleId() >= 0
				? input.explicitLookTargetVehicleId()
				: null;
			return;
		}
		float[] dir = input.lookDir();
		Optional<VehicleClientEntity> found = VehicleCollisionHelper.findLookTargetVehicle(
			input.eyeX(), input.eyeY(), input.eyeZ(),
			dir[0], dir[1], dir[2],
			worldState, assets, nowMs * 1_000_000L, null
		);
		lookTargetVehicleId = found.map(VehicleClientEntity::vehicleId).orElse(null);
	}

	private void tryEnterLookTargetVehicle(InputSnapshot input, long nowMs) {
		if (isLocalPlayerIncapacitated(input.localPlayerEntityId())) {
			lookTargetVehicleId = null;
			return;
		}
		VehicleClientEntity target = lookTargetVehicle().orElse(null);
		if (target == null) {
			return;
		}
		VehicleAssets va = resolveAssets(target.specId());
		VehicleSpec spec = va != null ? va.spec() : null;
		Map<String, Integer> occupants = worldState.seatOccupants(target.vehicleId());
		String seatId = pickEntrySeatId(spec, input.shiftHeld(), occupants, input.localPlayerEntityId());
		tryEnterVehicleSeat(target, va, seatId, nowMs);
	}

	private boolean tryEnterVehicleSeat(
		VehicleClientEntity target,
		VehicleAssets va,
		String seatId,
		long nowMs
	) {
		if (target == null || seatId == null) {
			return false;
		}
		VehicleSpec spec = va != null ? va.spec() : null;
		worldState.setLocalSeat(target.vehicleId(), seatId);
		resetControlDefaults();
		seatConfirmationPending = true;
		pendingSeatSinceMs = nowMs;
		lookTargetVehicleId = null;

		SeatBinding enteredSeat = new SeatBinding(target.vehicleId(), seatId);
		SeatDef enteredSeatDef = spec == null ? null : spec.findSeat(seatId).orElse(null);
		OpticDef optic = resolveOptic(spec, seatId).orElse(null);
		optics.setActiveSeatContext(
			target.vehicleId(),
			optic != null ? optic.id() : "",
			enteredSeatDef != null ? enteredSeatDef.role() : null
		);
		optics.clampVehicleCameraMode(OpticsState.hasCabInterior(va, enteredSeatDef));
		if (target.currState().tick() > 0) {
			int flags = target.currState().flags();
			headlightsOn = (flags & Sector0Flags.FLAG_HEADLIGHTS) != 0;
			stabilizerOn = (flags & Sector0Flags.FLAG_STABILIZER) != 0;
			essOn = (flags & Sector0Flags.FLAG_ESS_ACTIVE) != 0;
			irSpotlightOn = (flags & Sector0Flags.FLAG_IR_SPOTLIGHT) != 0;
			selectedAmmoSlot = Math.max(0, target.currState().selectedAmmoSlot());
			seedObservedServerState(enteredSeat, target.currState());
		}
		sink.accept(new SeatAction(SeatActionKind.ENTER, target.vehicleId(), seatId));
		return true;
	}

	private void onServerMessage(ServerMessage msg) {
		switch (msg) {
			case VehicleDespawn despawn -> {
				if (lookTargetVehicleId != null && lookTargetVehicleId == despawn.vehicleId()) {
					lookTargetVehicleId = null;
				}
				if (worldState.localSeat().isEmpty()) {
					optics.resetAll();
					resetControlDefaults();
				}
			}
			case VehicleState state -> {
				Optional<SeatBinding> seat = worldState.localSeat();
				if (seat.isPresent() && seat.get().vehicleId() == state.vehicleId()) {
					if ((state.flags() & Sector0Flags.FLAG_KNOCKED_OUT) != 0) {
						unseatAndReset();
					} else {
						syncFromServerState(seat.get(), state);
					}
				}
			}
			case MedicalState med -> {
				if (med.entityId() == localPlayerEntityId && med.lifeState() != LifeStateKind.ALIVE) {
					unseatAndReset();
				}
			}
			case SeatOccupancy occ -> {
				Optional<SeatBinding> seat = worldState.localSeat();
				if (seat.isEmpty()) {
					seatConfirmationPending = false;
					pendingSeatSinceMs = Long.MIN_VALUE;
					optics.resetAll();
					resetControlDefaults();
				} else if (seat.get().vehicleId() == occ.vehicleId()) {
					seatConfirmationPending = false;
					pendingSeatSinceMs = Long.MIN_VALUE;
					VehicleClientEntity veh = worldState.vehicle(occ.vehicleId()).orElse(null);
					VehicleAssets va = veh == null ? null : resolveAssets(veh.specId());
					VehicleSpec spec = va == null ? null : va.spec();
					SeatDef seatDef = spec == null ? null : spec.findSeat(seat.get().seatId()).orElse(null);
					OpticDef optic = resolveOptic(spec, seat.get().seatId()).orElse(null);
					optics.setActiveSeatContext(
						occ.vehicleId(),
						optic != null ? optic.id() : "",
						seatDef != null ? seatDef.role() : null
					);
					optics.clampToOptic(optic);
					optics.clampVehicleCameraMode(OpticsState.hasCabInterior(va, seatDef));
				}
			}
			case SpotFeedback ignored -> spotFeedbackDirty = true;
			default -> {
			}
		}
	}

	private void unseatAndReset() {
		worldState.clearLocalSeat();
		lookTargetVehicleId = null;
		optics.resetAll();
		resetControlDefaults();
	}

	private void onWorldCleared() {
		optics.resetAll();
		resetControlDefaults();
		pendingExitPos = null;
		lookTargetVehicleId = null;
		spotFeedbackDirty = false;
		observedSpotFeedback = null;
		spotCooldownUntilMs = Long.MIN_VALUE;
		lastSpotFeedbackAtMs = Long.MIN_VALUE;
		pendingCabDoorSound = false;
	}

	private void resetControlDefaults() {
		lastInputSentMs = Long.MIN_VALUE;
		lastInputWasNeutral = false;
		lastAimWorld = new float[] {0.0f, 0.0f, -MAX_AIM_DISTANCE_M};
		lastCommanderAimWorld = new float[] {0.0f, 0.0f, -MAX_AIM_DISTANCE_M};
		selectedAmmoSlot = 0;
		headlightsOn = false;
		stabilizerOn = true;
		repairRequested = false;
		repairRequestedAtMs = Long.MIN_VALUE;
		essOn = false;
		irSpotlightOn = false;
		hunterKillerActive = false;
		prevFirePrimaryDown = false;
		observedServerSeat = null;
		observedServerAmmoSlot = 0;
		observedServerHeadlights = false;
		observedServerStabilizer = true;
		observedServerRepairing = false;
		observedServerEss = false;
		observedServerIrSpotlight = false;
		seatConfirmationPending = false;
		pendingSeatSinceMs = Long.MIN_VALUE;
		manualChargeIndex = CHARGE_AUTO;
		manualArc = ARC_LOW;
		manualSalvoCount = 1;
		quadrantSpecId = null;
	}

	private void syncSpotFeedback(long nowMs) {
		SpotFeedback latest = worldState.latestSpotFeedback().orElse(null);
		if (latest != null && (spotFeedbackDirty || latest != observedSpotFeedback)) {
			spotFeedbackDirty = false;
			observedSpotFeedback = latest;
			lastSpotFeedbackAtMs = nowMs;
			float cdS = Float.isFinite(latest.cooldownS()) ? Math.max(0.0f, latest.cooldownS()) : 0.0f;
			spotCooldownUntilMs = nowMs + Math.round(cdS * 1000.0);
		}
	}

	private void syncQuadrantSpecDefaults(VehicleSpec spec) {
		String id = spec == null ? null : spec.id();
		if (Objects.equals(id, quadrantSpecId)) {
			return;
		}
		quadrantSpecId = id;
		manualChargeIndex = CHARGE_AUTO;
		manualArc = ARC_LOW;
		if (spec != null && spec.indirectFire() != null && !spec.indirectFire().salvoPresets().isEmpty()) {
			manualSalvoCount = Math.clamp(spec.indirectFire().salvoPresets().getFirst(), 1, 255);
		} else {
			manualSalvoCount = 1;
		}
	}

	private void handleManualQuadrantInputs(int vehicleId, VehicleSpec spec, InputSnapshot input) {
		IndirectFireSpec indirect = spec.indirectFire();
		boolean isMlrs = indirect.mlrsMode() != MlrsFireMode.NONE;
		boolean changed = false;

		if (input.indirectChargeCyclePressed()) {
			if (isMlrs) {
				manualSalvoCount = cycleSalvoPreset(manualSalvoCount, indirect.salvoPresets());
			} else {
				manualChargeIndex = cycleChargeIndex(manualChargeIndex, activeChargeCount(spec, selectedAmmoSlot));
			}
			changed = true;
		}
		if (input.indirectArcTogglePressed() && indirect.allowHighAngle()) {
			manualArc = toggleArc(manualArc, true);
			changed = true;
		}
		// Right (+azimuth) / Left (-azimuth) and Up (+elevation) / Down (-elevation), 0.5 deg normal or 0.1 deg with Shift.
		float azDeltaRad = quadrantStepRadians(input.quadrantAzimuthStep(), input.shiftHeld());
		float elDeltaRad = quadrantStepRadians(input.quadrantElevationStep(), input.shiftHeld());
		if (changed || azDeltaRad != 0.0f || elDeltaRad != 0.0f) {
			int chargeWire = isMlrs ? CHARGE_AUTO : manualChargeIndex;
			int arcWire = indirect.allowHighAngle() ? manualArc : ARC_LOW;
			int salvoWire = Math.clamp(manualSalvoCount, 1, 255);
			sink.accept(new ManualQuadrantInput(vehicleId, chargeWire, arcWire, salvoWire, azDeltaRad, elDeltaRad));
		}
	}

	private static int activeChargeCount(VehicleSpec spec, int ammoSlot) {
		if (spec == null) {
			return 3;
		}
		for (WeaponDef w : spec.weapons()) {
			if (w.role().isPrimary() && !w.ammoIds().isEmpty()) {
				int idx = Math.clamp(ammoSlot, 0, w.ammoIds().size() - 1);
				ShellDef shell = spec.findShell(w.ammoIds().get(idx)).orElse(null);
				if (shell != null && !shell.propellantCharges().isEmpty()) {
					return Math.min(8, shell.propellantCharges().size());
				}
				break;
			}
		}
		return 3;
	}

	private void seedObservedServerState(SeatBinding seat, VehicleState state) {
		if (state.tick() <= 0) {
			observedServerSeat = null;
			observedServerAmmoSlot = 0;
			observedServerHeadlights = false;
			observedServerStabilizer = true;
			observedServerRepairing = false;
			observedServerEss = false;
			observedServerIrSpotlight = false;
			return;
		}
		observedServerSeat = seat;
		observedServerAmmoSlot = Math.max(0, state.selectedAmmoSlot());
		observedServerHeadlights = (state.flags() & Sector0Flags.FLAG_HEADLIGHTS) != 0;
		observedServerStabilizer = (state.flags() & Sector0Flags.FLAG_STABILIZER) != 0;
		observedServerRepairing = (state.flags() & Sector0Flags.FLAG_REPAIRING) != 0;
		observedServerEss = (state.flags() & Sector0Flags.FLAG_ESS_ACTIVE) != 0;
		observedServerIrSpotlight = (state.flags() & Sector0Flags.FLAG_IR_SPOTLIGHT) != 0;
	}

	private void syncFromServerState(SeatBinding seat, VehicleState state) {
		if (!seat.equals(observedServerSeat)) {
			observedServerSeat = seat;
			observedServerAmmoSlot = 0;
			observedServerHeadlights = false;
			observedServerStabilizer = true;
			observedServerRepairing = false;
			observedServerEss = false;
			observedServerIrSpotlight = false;
		}
		int serverAmmo = Math.max(0, state.selectedAmmoSlot());
		boolean serverHeadlights = (state.flags() & Sector0Flags.FLAG_HEADLIGHTS) != 0;
		boolean serverStabilizer = (state.flags() & Sector0Flags.FLAG_STABILIZER) != 0;
		boolean serverRepairing = (state.flags() & Sector0Flags.FLAG_REPAIRING) != 0;
		boolean serverEss = (state.flags() & Sector0Flags.FLAG_ESS_ACTIVE) != 0;
		boolean serverIrSpotlight = (state.flags() & Sector0Flags.FLAG_IR_SPOTLIGHT) != 0;
		if (serverAmmo != observedServerAmmoSlot) {
			selectedAmmoSlot = serverAmmo;
			observedServerAmmoSlot = serverAmmo;
		}
		if (serverHeadlights != observedServerHeadlights) {
			headlightsOn = serverHeadlights;
			observedServerHeadlights = serverHeadlights;
		}
		if (serverStabilizer != observedServerStabilizer) {
			stabilizerOn = serverStabilizer;
			observedServerStabilizer = serverStabilizer;
		}
		if (observedServerRepairing && !serverRepairing) {
			repairRequested = false;
			repairRequestedAtMs = Long.MIN_VALUE;
		}
		if (serverRepairing) {
			repairRequestedAtMs = Long.MIN_VALUE;
		}
		observedServerRepairing = serverRepairing;
		if (serverEss != observedServerEss) {
			essOn = serverEss;
			observedServerEss = serverEss;
		}
		if (serverIrSpotlight != observedServerIrSpotlight) {
			irSpotlightOn = serverIrSpotlight;
			observedServerIrSpotlight = serverIrSpotlight;
		}
	}

	private void expireUnackedRepair(VehicleClientEntity vehicle, long nowMs) {
		if (!repairRequested) {
			return;
		}
		boolean serverRepairing = vehicle != null
			&& (vehicle.currState().flags() & Sector0Flags.FLAG_REPAIRING) != 0;
		if (serverRepairing) {
			repairRequestedAtMs = Long.MIN_VALUE;
		} else if (repairRequestedAtMs != Long.MIN_VALUE
			&& nowMs >= repairRequestedAtMs
			&& nowMs - repairRequestedAtMs >= REPAIR_ACK_TIMEOUT_MS) {
			// Auto-clear stale toggle when server rejects repair (undamaged / moving) so next R starts in 1 press.
			repairRequested = false;
			repairRequestedAtMs = Long.MIN_VALUE;
		}
	}

	private VehicleAssets resolveAssets(String specId) {
		try {
			return assets.get(specId);
		} catch (RuntimeException ex) {
			return null;
		}
	}

	private VehicleSpec resolveSpec(String specId) {
		VehicleAssets va = resolveAssets(specId);
		return va != null ? va.spec() : null;
	}

	private static String pickCabSideEntrySeatId(
		VehicleSpec spec,
		boolean leftSide,
		boolean shiftHeld,
		Map<String, Integer> occupants,
		int localPlayerEntityId
	) {
		if (!leftSide && !shiftHeld && spec != null && spec.findSeat("commander_sight").isPresent()) {
			Integer occ = occupants.get("commander_sight");
			if (occ == null || occ == localPlayerEntityId) {
				return "commander_sight";
			}
		}
		return pickEntrySeatId(spec, shiftHeld, occupants, localPlayerEntityId);
	}

	private static String pickEntrySeatId(
		VehicleSpec spec,
		boolean shiftHeld,
		Map<String, Integer> occupants,
		int localPlayerEntityId
	) {
		List<String> order = seatOrderForSpec(spec);
		String preferred = null;
		if (spec == null || spec.seats().isEmpty()) {
			preferred = shiftHeld ? "rcws_mg" : "driver_main";
		} else {
			SeatRole targetRole = shiftHeld ? SeatRole.RCWS_MG : SeatRole.DRIVER_MAIN;
			for (SeatDef s : spec.seats()) {
				if (s.role() == targetRole) {
					preferred = s.id();
					break;
				}
			}
			if (preferred == null) {
				preferred = spec.seats().getFirst().id();
			}
		}
		Integer prefOcc = occupants.get(preferred);
		if (prefOcc == null || prefOcc == localPlayerEntityId) {
			return preferred;
		}
		for (String candidate : order) {
			Integer occ = occupants.get(candidate);
			if (occ == null || occ == localPlayerEntityId) {
				return candidate;
			}
		}
		return null;
	}

	private static List<String> seatOrderForSpec(VehicleSpec spec) {
		if (spec == null || spec.seats().isEmpty()) {
			return DEFAULT_SEAT_ORDER;
		}
		List<String> ids = new ArrayList<>(spec.seats().size());
		for (SeatDef s : spec.seats()) {
			ids.add(s.id());
		}
		return ids;
	}

	private static Optional<OpticDef> resolveOptic(VehicleSpec spec, String seatId) {
		if (spec == null) {
			return Optional.empty();
		}
		return spec.findSeat(seatId)
			.map(SeatDef::opticId)
			.flatMap(spec::findOptic);
	}

	private static int mainAmmoCount(VehicleSpec spec) {
		if (spec == null) {
			return 3;
		}
		for (WeaponDef w : spec.weapons()) {
			if (w.role().isPrimary()) {
				return Math.max(1, w.ammoIds().size());
			}
		}
		return 3;
	}

	private static boolean hasEss(VehicleSpec spec) {
		return spec == null || spec.mobility().hasEss();
	}

	private static boolean hasIrSpotlight(VehicleSpec spec) {
		if (spec == null) {
			return false;
		}
		for (OpticDef o : spec.optics()) {
			if (o.hasIrSpotlight()) {
				return true;
			}
		}
		return false;
	}
}

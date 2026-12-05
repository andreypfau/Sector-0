package com.sector0.client.input;

import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.model.VehicleSpec.SeatRole;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.model.VehicleSpec.WeaponRole;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.FireExtinguisher;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.LrfPing;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.protocol.Sector0Messages.SeatAction;
import com.sector0.client.protocol.Sector0Messages.SeatActionKind;
import com.sector0.client.protocol.Sector0Messages.ServerMessage;
import com.sector0.client.protocol.Sector0Messages.SmokeDeploy;
import com.sector0.client.protocol.Sector0Messages.VehicleDespawn;
import com.sector0.client.protocol.Sector0Messages.VehicleInput;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.render.InterpolationMath;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.VehicleClientEntity;
import java.util.ArrayList;
import java.util.List;
import java.util.Objects;
import java.util.Optional;
import java.util.function.Consumer;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Pure-Java War Thunder vehicle input controller emitting 20 Hz {@link VehicleInput} frames,
 * {@link SeatAction}, {@link LrfPing}, {@link SmokeDeploy}, and {@link FireExtinguisher} messages,
 * while enforcing immediate optics/seat reset on knockout, downed/dead, despawn, exit, or disconnect.
 */
public final class VehicleInputController {
	public static final double ENTER_RADIUS_M = 12.0;
	public static final long INPUT_INTERVAL_MS = 50L;
	public static final float MAX_AIM_DISTANCE_M = 2000.0f;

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
		int ammoSlotRequested,
		boolean opticsTogglePressed,
		boolean zoomCyclePressed,
		int scrollZoomDelta,
		boolean sensorModeTogglePressed,
		float[] aimWorld,
		double playerX,
		double playerY,
		double playerZ,
		int localPlayerEntityId
	) {
		public InputSnapshot {
			aimWorld = sanitizeAimWorld(aimWorld);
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
			private int ammoSlotRequested = -1;
			private boolean opticsTogglePressed;
			private boolean zoomCyclePressed;
			private int scrollZoomDelta;
			private boolean sensorModeTogglePressed;
			private float[] aimWorld = new float[] {0.0f, 0.0f, -MAX_AIM_DISTANCE_M};
			private double playerX;
			private double playerY;
			private double playerZ;
			private int localPlayerEntityId;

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
			public Builder ammoSlotRequested(int v) { this.ammoSlotRequested = v; return this; }
			public Builder opticsTogglePressed(boolean v) { this.opticsTogglePressed = v; return this; }
			public Builder zoomCyclePressed(boolean v) { this.zoomCyclePressed = v; return this; }
			public Builder scrollZoomDelta(int v) { this.scrollZoomDelta = v; return this; }
			public Builder sensorModeTogglePressed(boolean v) { this.sensorModeTogglePressed = v; return this; }
			public Builder aimWorld(float[] v) { this.aimWorld = v; return this; }
			public Builder playerPos(double x, double y, double z) {
				this.playerX = x;
				this.playerY = y;
				this.playerZ = z;
				return this;
			}
			public Builder localPlayerEntityId(int v) { this.localPlayerEntityId = v; return this; }

			public InputSnapshot build() {
				return new InputSnapshot(
					forward, backward, left, right, brake,
					firePrimary, fireSecondary,
					enterExitPressed, shiftHeld,
					cycleSeatNextPressed, cycleSeatPrevPressed,
					lrfPingPressed, smokeDeployPressed, fireExtinguisherPressed,
					headlightsTogglePressed, stabilizerTogglePressed,
					ammoSlotRequested, opticsTogglePressed, zoomCyclePressed,
					scrollZoomDelta, sensorModeTogglePressed,
					aimWorld, playerX, playerY, playerZ, localPlayerEntityId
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
	private int localPlayerEntityId = Integer.MIN_VALUE;
	private int selectedAmmoSlot;
	private boolean headlightsOn;
	private boolean stabilizerOn = true;
	private SeatBinding observedServerSeat;
	private int observedServerAmmoSlot;
	private boolean observedServerHeadlights;
	private boolean observedServerStabilizer = true;
	private double[] pendingExitPos;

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
		reconcileState(localPlayerEntityId);
	}

	public void tick(InputSnapshot input, long nowMs) {
		Objects.requireNonNull(input, "input");
		this.localPlayerEntityId = input.localPlayerEntityId();
		reconcileState(input.localPlayerEntityId());

		Optional<SeatBinding> seatOpt = worldState.localSeat();
		if (input.enterExitPressed()) {
			if (seatOpt.isPresent()) {
				SeatBinding seat = seatOpt.get();
				worldState.vehicle(seat.vehicleId()).ifPresent(v -> pendingExitPos = computeLocalExitPosition(v));
				sink.accept(new SeatAction(SeatActionKind.EXIT, seat.vehicleId(), seat.seatId()));
				unseatAndReset();
				return;
			}
			tryEnterNearestVehicle(input);
			return;
		}

		if (seatOpt.isEmpty()) {
			return;
		}

		SeatBinding seat = seatOpt.get();
		VehicleClientEntity vehicle = worldState.vehicle(seat.vehicleId()).orElse(null);
		if (vehicle == null || vehicle.isKnockedOut()) {
			unseatAndReset();
			return;
		}

		VehicleSpec spec = resolveSpec(vehicle.specId());

		if (input.cycleSeatNextPressed() || input.cycleSeatPrevPressed()) {
			int step = input.cycleSeatNextPressed() ? 1 : -1;
			List<String> seatIds = seatOrderForSpec(spec);
			int currentIdx = seatIds.indexOf(seat.seatId());
			if (currentIdx >= 0 && seatIds.size() > 1) {
				String nextSeatId = seatIds.get(Math.floorMod(currentIdx + step, seatIds.size()));
				if (!nextSeatId.equals(seat.seatId())) {
					worldState.setLocalSeat(seat.vehicleId(), nextSeatId);
					seat = new SeatBinding(seat.vehicleId(), nextSeatId);
					seedObservedServerState(seat, vehicle.currState());
					optics.clampToOptic(resolveOptic(spec, nextSeatId).orElse(null));
					sink.accept(new SeatAction(SeatActionKind.SWITCH_SEAT, seat.vehicleId(), nextSeatId));
				}
			}
		}

		OpticDef activeOptic = resolveOptic(spec, seat.seatId()).orElse(null);

		if (input.headlightsTogglePressed()) {
			headlightsOn = !headlightsOn;
		}
		if (input.stabilizerTogglePressed()) {
			stabilizerOn = !stabilizerOn;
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
		if (input.scrollZoomDelta() != 0 && optics.firstPersonOptics()) {
			optics.stepZoomClamped(activeOptic, Integer.signum(input.scrollZoomDelta()));
		}
		if (input.sensorModeTogglePressed() && optics.firstPersonOptics()) {
			optics.cycleSensorMode(activeOptic);
		}

		float[] aimWorld = input.aimWorld();
		lastAimWorld = aimWorld;
		if (input.lrfPingPressed() && (activeOptic == null || activeOptic.hasLrf())) {
			sink.accept(new LrfPing(seat.vehicleId(), aimWorld));
		}
		if (input.smokeDeployPressed()) {
			sink.accept(new SmokeDeploy());
		}
		if (input.fireExtinguisherPressed()) {
			sink.accept(new FireExtinguisher());
		}

		if (lastInputSentMs == Long.MIN_VALUE || nowMs - lastInputSentMs >= INPUT_INTERVAL_MS) {
			float throttle = (input.forward() ? 1.0f : 0.0f) - (input.backward() ? 1.0f : 0.0f);
			float steer = (input.right() ? 1.0f : 0.0f) - (input.left() ? 1.0f : 0.0f);
			lastInputSentMs = nowMs;
			lastInputWasNeutral = throttle == 0.0f
				&& steer == 0.0f
				&& !input.brake()
				&& !input.firePrimary()
				&& !input.fireSecondary();
			sink.accept(new VehicleInput(
				seat.vehicleId(),
				++inputSeq,
				throttle,
				steer,
				input.brake(),
				aimWorld,
				input.firePrimary(),
				input.fireSecondary(),
				selectedAmmoSlot,
				headlightsOn,
				stabilizerOn,
				optics.effectiveOpticMode(),
				optics.effectiveZoomIndex()
			));
		}
	}

	/**
	 * Sends a zeroed {@link VehicleInput} (throttle=0, steer=0, brake=false, fire=false)
	 * preserving the last aim point and toggle/optic state when a modal GUI interrupts driving.
	 */
	public void sendNeutralInput(int localPlayerEntityId, long nowMs) {
		this.localPlayerEntityId = localPlayerEntityId;
		reconcileState(localPlayerEntityId);
		Optional<SeatBinding> seatOpt = worldState.localSeat();
		if (seatOpt.isEmpty()) {
			return;
		}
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
				optics.effectiveZoomIndex()
			));
		}
	}

	/**
	 * Enforces Review Focus #4 invariants: any knockout, non-alive medical state, or missing vehicle
	 * immediately resets optics/FOV/FLIR and clears local seat state.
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
		}
	}

	public boolean isHeadlightsOn() {
		return headlightsOn;
	}

	public boolean isStabilizerOn() {
		return stabilizerOn;
	}

	public int selectedAmmoSlot() {
		return selectedAmmoSlot;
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
	 * Computes {@code chassisPos + right * 3m} at {@code chassisPos.y} matching {@code vehicle_plugin.rs:831}.
	 */
	public static double[] computeLocalExitPosition(VehicleClientEntity vehicle) {
		VehicleState s = vehicle.currState();
		Quaternionf rot = InterpolationMath.chassisRotationYXZ(s.yawRad(), s.pitchRad(), s.rollRad());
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

	private void tryEnterNearestVehicle(InputSnapshot input) {
		Optional<MedicalState> med = worldState.localMedical(input.localPlayerEntityId());
		if (med.isPresent() && med.get().lifeState() != LifeStateKind.ALIVE) {
			return;
		}
		if (!Double.isFinite(input.playerX()) || !Double.isFinite(input.playerY()) || !Double.isFinite(input.playerZ())) {
			return;
		}
		VehicleClientEntity nearest = null;
		double bestDistSq = ENTER_RADIUS_M * ENTER_RADIUS_M;
		for (VehicleClientEntity veh : worldState.vehicles()) {
			if (veh.isKnockedOut()) {
				continue;
			}
			double[] pos = veh.currState().pos();
			double dx = input.playerX() - pos[0];
			double dy = input.playerY() - pos[1];
			double dz = input.playerZ() - pos[2];
			double dSq = dx * dx + dy * dy + dz * dz;
			if (dSq <= bestDistSq) {
				bestDistSq = dSq;
				nearest = veh;
			}
		}
		if (nearest == null) {
			return;
		}
		VehicleSpec spec = resolveSpec(nearest.specId());
		String seatId = pickEntrySeatId(spec, input.shiftHeld());
		worldState.setLocalSeat(nearest.vehicleId(), seatId);
		resetControlDefaults();
		SeatBinding enteredSeat = new SeatBinding(nearest.vehicleId(), seatId);
		if (nearest.currState().tick() > 0) {
			int flags = nearest.currState().flags();
			headlightsOn = (flags & Sector0Flags.FLAG_HEADLIGHTS) != 0;
			stabilizerOn = (flags & Sector0Flags.FLAG_STABILIZER) != 0;
			selectedAmmoSlot = Math.max(0, nearest.currState().selectedAmmoSlot());
			seedObservedServerState(enteredSeat, nearest.currState());
		}
		sink.accept(new SeatAction(SeatActionKind.ENTER, nearest.vehicleId(), seatId));
	}

	private void onServerMessage(ServerMessage msg) {
		switch (msg) {
			case VehicleDespawn despawn -> {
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
			default -> {
			}
		}
	}

	private void unseatAndReset() {
		worldState.clearLocalSeat();
		optics.resetAll();
		resetControlDefaults();
	}

	private void onWorldCleared() {
		optics.resetAll();
		resetControlDefaults();
		pendingExitPos = null;
	}

	private void resetControlDefaults() {
		lastInputSentMs = Long.MIN_VALUE;
		lastInputWasNeutral = false;
		lastAimWorld = new float[] {0.0f, 0.0f, -MAX_AIM_DISTANCE_M};
		selectedAmmoSlot = 0;
		headlightsOn = false;
		stabilizerOn = true;
		observedServerSeat = null;
		observedServerAmmoSlot = 0;
		observedServerHeadlights = false;
		observedServerStabilizer = true;
	}

	private void seedObservedServerState(SeatBinding seat, VehicleState state) {
		if (state.tick() <= 0) {
			observedServerSeat = null;
			observedServerAmmoSlot = 0;
			observedServerHeadlights = false;
			observedServerStabilizer = true;
			return;
		}
		observedServerSeat = seat;
		observedServerAmmoSlot = Math.max(0, state.selectedAmmoSlot());
		observedServerHeadlights = (state.flags() & Sector0Flags.FLAG_HEADLIGHTS) != 0;
		observedServerStabilizer = (state.flags() & Sector0Flags.FLAG_STABILIZER) != 0;
	}

	private void syncFromServerState(SeatBinding seat, VehicleState state) {
		if (!seat.equals(observedServerSeat)) {
			observedServerSeat = seat;
			observedServerAmmoSlot = 0;
			observedServerHeadlights = false;
			observedServerStabilizer = true;
		}
		int serverAmmo = Math.max(0, state.selectedAmmoSlot());
		boolean serverHeadlights = (state.flags() & Sector0Flags.FLAG_HEADLIGHTS) != 0;
		boolean serverStabilizer = (state.flags() & Sector0Flags.FLAG_STABILIZER) != 0;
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
	}

	private VehicleSpec resolveSpec(String specId) {
		try {
			return assets.get(specId).spec();
		} catch (RuntimeException ex) {
			return null;
		}
	}

	private static String pickEntrySeatId(VehicleSpec spec, boolean shiftHeld) {
		if (spec == null || spec.seats().isEmpty()) {
			return shiftHeld ? "rcws_mg" : "driver_main";
		}
		SeatRole targetRole = shiftHeld ? SeatRole.RCWS_MG : SeatRole.DRIVER_MAIN;
		for (SeatDef s : spec.seats()) {
			if (s.role() == targetRole) {
				return s.id();
			}
		}
		return spec.seats().getFirst().id();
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
			if (w.role() == WeaponRole.MAIN_CANNON) {
				return Math.max(1, w.ammoIds().size());
			}
		}
		return 3;
	}
}

package com.sector0.client.qa;

import java.util.Objects;

/**
 * Thread-safe synthetic input queue for the dev-gated QA bridge.
 * Holds continuous inputs with TTL auto-release and one-shot edge pulses consumed per client tick.
 */
public final class QaControlState {
	public static final long DEFAULT_HOLD_MS = 1000L;
	public static final long MAX_HOLD_MS = 10_000L;
	private static final float AXIS_DEADZONE = 0.1f;

	public record Command(
		Long holdMs,
		Float throttle,
		Float steer,
		Boolean brake,
		Boolean forward,
		Boolean backward,
		Boolean left,
		Boolean right,
		Boolean jump,
		Boolean sprint,
		Boolean sneak,
		Boolean firePrimary,
		Boolean fireSecondary,
		Boolean shiftHeld,
		Boolean pttHeld,
		boolean useItem,
		boolean cabDoors,
		boolean ewToggle,
		boolean enterExit,
		boolean seatNext,
		boolean seatPrev,
		boolean opticsToggle,
		boolean zoomCycle,
		boolean sensorToggle,
		boolean lrfPing,
		boolean smoke,
		boolean fpe,
		boolean headlights,
		boolean stabilizer,
		boolean repair,
		boolean ess,
		boolean hunterKiller,
		boolean commanderSlew,
		boolean irSpotlight,
		Integer ammoSlot,
		boolean togglePerspective,
		boolean openPauseScreen,
		boolean closeScreen,
		boolean clear
	) {
		public boolean hasContinuousField() {
			return throttle != null || steer != null || brake != null
				|| forward != null || backward != null || left != null || right != null
				|| jump != null || sprint != null || sneak != null
				|| firePrimary != null || fireSecondary != null || shiftHeld != null
				|| pttHeld != null;
		}

		public static Builder builder() {
			return new Builder();
		}

		public static final class Builder {
			private Long holdMs;
			private Float throttle;
			private Float steer;
			private Boolean brake;
			private Boolean forward;
			private Boolean backward;
			private Boolean left;
			private Boolean right;
			private Boolean jump;
			private Boolean sprint;
			private Boolean sneak;
			private Boolean firePrimary;
			private Boolean fireSecondary;
			private Boolean shiftHeld;
			private Boolean pttHeld;
			private boolean useItem;
			private boolean cabDoors;
			private boolean ewToggle;
			private boolean enterExit;
			private boolean seatNext;
			private boolean seatPrev;
			private boolean opticsToggle;
			private boolean zoomCycle;
			private boolean sensorToggle;
			private boolean lrfPing;
			private boolean smoke;
			private boolean fpe;
			private boolean headlights;
			private boolean stabilizer;
			private boolean repair;
			private boolean ess;
			private boolean hunterKiller;
			private boolean commanderSlew;
			private boolean irSpotlight;
			private Integer ammoSlot;
			private boolean togglePerspective;
			private boolean openPauseScreen;
			private boolean closeScreen;
			private boolean clear;

			public Builder holdMs(Long v) { this.holdMs = v; return this; }
			public Builder throttle(Float v) { this.throttle = v; return this; }
			public Builder steer(Float v) { this.steer = v; return this; }
			public Builder brake(Boolean v) { this.brake = v; return this; }
			public Builder forward(Boolean v) { this.forward = v; return this; }
			public Builder backward(Boolean v) { this.backward = v; return this; }
			public Builder left(Boolean v) { this.left = v; return this; }
			public Builder right(Boolean v) { this.right = v; return this; }
			public Builder jump(Boolean v) { this.jump = v; return this; }
			public Builder sprint(Boolean v) { this.sprint = v; return this; }
			public Builder sneak(Boolean v) { this.sneak = v; return this; }
			public Builder firePrimary(Boolean v) { this.firePrimary = v; return this; }
			public Builder fireSecondary(Boolean v) { this.fireSecondary = v; return this; }
			public Builder shiftHeld(Boolean v) { this.shiftHeld = v; return this; }
			public Builder pttHeld(Boolean v) { this.pttHeld = v; return this; }
			public Builder useItem(boolean v) { this.useItem = v; return this; }
			public Builder cabDoors(boolean v) { this.cabDoors = v; return this; }
			public Builder ewToggle(boolean v) { this.ewToggle = v; return this; }
			public Builder enterExit(boolean v) { this.enterExit = v; return this; }
			public Builder seatNext(boolean v) { this.seatNext = v; return this; }
			public Builder seatPrev(boolean v) { this.seatPrev = v; return this; }
			public Builder opticsToggle(boolean v) { this.opticsToggle = v; return this; }
			public Builder zoomCycle(boolean v) { this.zoomCycle = v; return this; }
			public Builder sensorToggle(boolean v) { this.sensorToggle = v; return this; }
			public Builder lrfPing(boolean v) { this.lrfPing = v; return this; }
			public Builder smoke(boolean v) { this.smoke = v; return this; }
			public Builder fpe(boolean v) { this.fpe = v; return this; }
			public Builder headlights(boolean v) { this.headlights = v; return this; }
			public Builder stabilizer(boolean v) { this.stabilizer = v; return this; }
			public Builder repair(boolean v) { this.repair = v; return this; }
			public Builder ess(boolean v) { this.ess = v; return this; }
			public Builder hunterKiller(boolean v) { this.hunterKiller = v; return this; }
			public Builder commanderSlew(boolean v) { this.commanderSlew = v; return this; }
			public Builder irSpotlight(boolean v) { this.irSpotlight = v; return this; }
			public Builder ammoSlot(Integer v) { this.ammoSlot = v; return this; }
			public Builder togglePerspective(boolean v) { this.togglePerspective = v; return this; }
			public Builder openPauseScreen(boolean v) { this.openPauseScreen = v; return this; }
			public Builder closeScreen(boolean v) { this.closeScreen = v; return this; }
			public Builder clear(boolean v) { this.clear = v; return this; }

			public Command build() {
				return new Command(
					holdMs, throttle, steer, brake,
					forward, backward, left, right, jump, sprint, sneak,
					firePrimary, fireSecondary, shiftHeld, pttHeld,
					useItem, cabDoors, ewToggle,
					enterExit, seatNext, seatPrev,
					opticsToggle, zoomCycle, sensorToggle,
					lrfPing, smoke, fpe, headlights, stabilizer,
					repair, ess, hunterKiller, commanderSlew, irSpotlight, ammoSlot,
					togglePerspective, openPauseScreen, closeScreen, clear
				);
			}
		}
	}

	public record ScreenPulse(boolean togglePerspective, boolean openPauseScreen, boolean closeScreen) {
		public static final ScreenPulse NONE = new ScreenPulse(false, false, false);
	}

	public record HeldMovement(
		boolean active,
		boolean forward,
		boolean backward,
		boolean left,
		boolean right,
		boolean jump,
		boolean sneak,
		boolean sprint
	) {
		public static final HeldMovement INACTIVE = new HeldMovement(false, false, false, false, false, false, false, false);
	}

	public record VehicleFrame(
		boolean forward,
		boolean backward,
		boolean left,
		boolean right,
		boolean brake,
		boolean firePrimary,
		boolean fireSecondary,
		boolean shiftHeld,
		boolean pttHeld,
		boolean useItem,
		boolean cabDoors,
		boolean ewToggle,
		boolean enterExit,
		boolean seatNext,
		boolean seatPrev,
		boolean opticsToggle,
		boolean zoomCycle,
		boolean sensorToggle,
		boolean lrfPing,
		boolean smoke,
		boolean fpe,
		boolean headlights,
		boolean stabilizer,
		boolean repair,
		boolean ess,
		boolean hunterKiller,
		boolean commanderSlew,
		boolean irSpotlight,
		int ammoSlot
	) {
		public static final VehicleFrame EMPTY = new VehicleFrame(
			false, false, false, false, false, false, false, false,
			false, false, false, false,
			false, false, false, false, false, false, false, false, false, false, false,
			false, false, false, false, false, -1
		);
	}

	private volatile boolean active;

	private long holdExpiresAtMs;
	private boolean forward;
	private boolean backward;
	private boolean left;
	private boolean right;
	private boolean brake;
	private boolean jump;
	private boolean sprint;
	private boolean sneak;
	private boolean firePrimary;
	private boolean fireSecondary;
	private boolean shiftHeld;
	private boolean pttHeld;

	private boolean pulseUseItem;
	private boolean pulseCabDoors;
	private boolean pulseEwToggle;
	private boolean pulseEnterExit;
	private boolean pulseSeatNext;
	private boolean pulseSeatPrev;
	private boolean pulseOpticsToggle;
	private boolean pulseZoomCycle;
	private boolean pulseSensorToggle;
	private boolean pulseLrfPing;
	private boolean pulseSmoke;
	private boolean pulseFpe;
	private boolean pulseHeadlights;
	private boolean pulseStabilizer;
	private boolean pulseRepair;
	private boolean pulseEss;
	private boolean pulseHunterKiller;
	private boolean pulseCommanderSlew;
	private boolean pulseIrSpotlight;
	private int pulseAmmoSlot = -1;
	private boolean pulseTogglePerspective;
	private boolean pulseOpenPauseScreen;
	private boolean pulseCloseScreen;

	public boolean isActive() {
		return active;
	}

	public synchronized long holdExpiresAtMs() {
		return holdExpiresAtMs;
	}

	public synchronized void clear() {
		clearHoldsLocked();
		clearPulsesLocked();
		active = false;
	}

	public synchronized void apply(Command cmd, long nowMs) {
		Objects.requireNonNull(cmd, "cmd");
		if (cmd.clear()) {
			clearHoldsLocked();
			clearPulsesLocked();
		}

		if (cmd.hasContinuousField()) {
			long duration = cmd.holdMs() == null
				? DEFAULT_HOLD_MS
				: Math.clamp(cmd.holdMs(), 0L, MAX_HOLD_MS);

			float thr = cmd.throttle() != null && Float.isFinite(cmd.throttle()) ? cmd.throttle() : 0.0f;
			float str = cmd.steer() != null && Float.isFinite(cmd.steer()) ? cmd.steer() : 0.0f;

			this.forward = cmd.forward() != null ? cmd.forward() : thr > AXIS_DEADZONE;
			this.backward = cmd.backward() != null ? cmd.backward() : thr < -AXIS_DEADZONE;
			this.right = cmd.right() != null ? cmd.right() : str > AXIS_DEADZONE;
			this.left = cmd.left() != null ? cmd.left() : str < -AXIS_DEADZONE;
			this.brake = Boolean.TRUE.equals(cmd.brake());
			this.jump = Boolean.TRUE.equals(cmd.jump());
			this.sprint = Boolean.TRUE.equals(cmd.sprint());
			this.sneak = Boolean.TRUE.equals(cmd.sneak());
			this.firePrimary = Boolean.TRUE.equals(cmd.firePrimary());
			this.fireSecondary = Boolean.TRUE.equals(cmd.fireSecondary());
			this.shiftHeld = Boolean.TRUE.equals(cmd.shiftHeld());
			this.pttHeld = Boolean.TRUE.equals(cmd.pttHeld());

			if (duration > 0L && anyHoldSetLocked()) {
				this.holdExpiresAtMs = nowMs + duration;
			} else {
				clearHoldsLocked();
			}
		}

		this.pulseUseItem |= cmd.useItem();
		this.pulseCabDoors |= cmd.cabDoors();
		this.pulseEwToggle |= cmd.ewToggle();
		this.pulseEnterExit |= cmd.enterExit();
		this.pulseSeatNext |= cmd.seatNext();
		this.pulseSeatPrev |= cmd.seatPrev();
		this.pulseOpticsToggle |= cmd.opticsToggle();
		this.pulseZoomCycle |= cmd.zoomCycle();
		this.pulseSensorToggle |= cmd.sensorToggle();
		this.pulseLrfPing |= cmd.lrfPing();
		this.pulseSmoke |= cmd.smoke();
		this.pulseFpe |= cmd.fpe();
		this.pulseHeadlights |= cmd.headlights();
		this.pulseStabilizer |= cmd.stabilizer();
		this.pulseRepair |= cmd.repair();
		this.pulseEss |= cmd.ess();
		this.pulseHunterKiller |= cmd.hunterKiller();
		this.pulseCommanderSlew |= cmd.commanderSlew();
		this.pulseIrSpotlight |= cmd.irSpotlight();
		if (cmd.ammoSlot() != null && cmd.ammoSlot() >= 0 && cmd.ammoSlot() <= 7) {
			this.pulseAmmoSlot = cmd.ammoSlot();
		}
		this.pulseTogglePerspective |= cmd.togglePerspective();
		if (cmd.closeScreen()) {
			this.pulseCloseScreen = true;
			this.pulseOpenPauseScreen = false;
		} else if (cmd.openPauseScreen()) {
			this.pulseOpenPauseScreen = true;
			this.pulseCloseScreen = false;
		}

		recomputeActiveLocked(nowMs);
	}

	public ScreenPulse consumeScreenPulses(long nowMs) {
		if (!active) {
			return ScreenPulse.NONE;
		}
		synchronized (this) {
			expireIfNeededLocked(nowMs);
			if (!pulseTogglePerspective && !pulseOpenPauseScreen && !pulseCloseScreen) {
				recomputeActiveLocked(nowMs);
				return ScreenPulse.NONE;
			}
			ScreenPulse out = new ScreenPulse(pulseTogglePerspective, pulseOpenPauseScreen, pulseCloseScreen);
			pulseTogglePerspective = false;
			pulseOpenPauseScreen = false;
			pulseCloseScreen = false;
			recomputeActiveLocked(nowMs);
			return out;
		}
	}

	/** Read-only query for live QA primary-attack hold (does not consume one-shot pulses). */
	public boolean isFirePrimaryHeld(long nowMs) {
		if (!active) {
			return false;
		}
		synchronized (this) {
			expireIfNeededLocked(nowMs);
			return nowMs < holdExpiresAtMs && firePrimary;
		}
	}

	public VehicleFrame sampleVehicleTick(long nowMs) {
		if (!active) {
			return VehicleFrame.EMPTY;
		}
		synchronized (this) {
			expireIfNeededLocked(nowMs);
			boolean holdsLive = nowMs < holdExpiresAtMs && anyHoldSetLocked();
			VehicleFrame frame = new VehicleFrame(
				holdsLive && forward,
				holdsLive && backward,
				holdsLive && left,
				holdsLive && right,
				holdsLive && brake,
				holdsLive && firePrimary,
				holdsLive && fireSecondary,
				holdsLive && shiftHeld,
				holdsLive && pttHeld,
				pulseUseItem,
				pulseCabDoors,
				pulseEwToggle,
				pulseEnterExit,
				pulseSeatNext,
				pulseSeatPrev,
				pulseOpticsToggle,
				pulseZoomCycle,
				pulseSensorToggle,
				pulseLrfPing,
				pulseSmoke,
				pulseFpe,
				pulseHeadlights,
				pulseStabilizer,
				pulseRepair,
				pulseEss,
				pulseHunterKiller,
				pulseCommanderSlew,
				pulseIrSpotlight,
				pulseAmmoSlot
			);
			clearVehiclePulsesLocked();
			recomputeActiveLocked(nowMs);
			return frame;
		}
	}

	public HeldMovement sampleMovementHolds(long nowMs) {
		if (!active) {
			return HeldMovement.INACTIVE;
		}
		synchronized (this) {
			expireIfNeededLocked(nowMs);
			if (nowMs >= holdExpiresAtMs) {
				recomputeActiveLocked(nowMs);
				return HeldMovement.INACTIVE;
			}
			boolean anyMove = forward || backward || left || right || jump || sneak || sprint;
			if (!anyMove) {
				return HeldMovement.INACTIVE;
			}
			return new HeldMovement(true, forward, backward, left, right, jump, sneak, sprint);
		}
	}

	private void expireIfNeededLocked(long nowMs) {
		if (holdExpiresAtMs > 0L && nowMs >= holdExpiresAtMs) {
			clearHoldsLocked();
		}
	}

	private boolean anyHoldSetLocked() {
		return forward || backward || left || right || brake || jump || sprint || sneak
			|| firePrimary || fireSecondary || shiftHeld || pttHeld;
	}

	private boolean anyPulsePendingLocked() {
		return pulseUseItem || pulseCabDoors || pulseEwToggle
			|| pulseEnterExit || pulseSeatNext || pulseSeatPrev
			|| pulseOpticsToggle || pulseZoomCycle || pulseSensorToggle
			|| pulseLrfPing || pulseSmoke || pulseFpe || pulseHeadlights || pulseStabilizer
			|| pulseRepair || pulseEss || pulseHunterKiller || pulseCommanderSlew || pulseIrSpotlight
			|| pulseAmmoSlot >= 0
			|| pulseTogglePerspective || pulseOpenPauseScreen || pulseCloseScreen;
	}

	private void clearHoldsLocked() {
		holdExpiresAtMs = 0L;
		forward = false;
		backward = false;
		left = false;
		right = false;
		brake = false;
		jump = false;
		sprint = false;
		sneak = false;
		firePrimary = false;
		fireSecondary = false;
		shiftHeld = false;
		pttHeld = false;
	}

	private void clearVehiclePulsesLocked() {
		pulseUseItem = false;
		pulseCabDoors = false;
		pulseEwToggle = false;
		pulseEnterExit = false;
		pulseSeatNext = false;
		pulseSeatPrev = false;
		pulseOpticsToggle = false;
		pulseZoomCycle = false;
		pulseSensorToggle = false;
		pulseLrfPing = false;
		pulseSmoke = false;
		pulseFpe = false;
		pulseHeadlights = false;
		pulseStabilizer = false;
		pulseRepair = false;
		pulseEss = false;
		pulseHunterKiller = false;
		pulseCommanderSlew = false;
		pulseIrSpotlight = false;
		pulseAmmoSlot = -1;
	}

	private void clearPulsesLocked() {
		clearVehiclePulsesLocked();
		pulseTogglePerspective = false;
		pulseOpenPauseScreen = false;
		pulseCloseScreen = false;
	}

	private void recomputeActiveLocked(long nowMs) {
		active = (holdExpiresAtMs > nowMs && anyHoldSetLocked()) || anyPulsePendingLocked();
	}
}

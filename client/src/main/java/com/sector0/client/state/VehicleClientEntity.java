package com.sector0.client.state;

import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.TurretDetach;
import com.sector0.client.protocol.Sector0Messages.VehicleHitDecal;
import com.sector0.client.protocol.Sector0Messages.VehicleSpawn;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.render.InterpolationMath;
import java.util.ArrayDeque;
import java.util.List;
import java.util.Objects;
import java.util.Optional;

/**
 * Client-side mirror of a spawned Sector-0 vehicle holding a monotonic {@code nanoTime()}
 * snapshot jitter buffer (85 ms behind live arrival), barrel recoil envelopes, and detached turret state.
 */
public final class VehicleClientEntity {
	public static final long SERVER_TICK_NS = 50_000_000L;
	public static final long JITTER_BUFFER_NS = 85_000_000L;

	private static final long CLOCK_RESET_THRESHOLD_NS = 250_000_000L;
	private static final long MIN_SNAPSHOT_STEP_NS = 1_000_000L;
	private static final double CLOCK_DRIFT_GAIN = 0.05;
	private static final int SNAPSHOT_CAPACITY = 8;

	private static final float MAIN_RECOIL_PEAK_U = 5.5f;
	private static final float MAIN_RECOIL_KICK_MS = 60.0f;
	private static final float MAIN_RECOIL_RETURN_MS = 650.0f;

	private static final float RCWS_RECOIL_PEAK_U = 0.6f;
	private static final float RCWS_RECOIL_KICK_MS = 40.0f;
	private static final float RCWS_RECOIL_RETURN_MS = 120.0f;

	public static final int DEFAULT_DIRT_TINT_RGB = 0x5A432B;
	private static final float DIRT_DECAY_PER_S = 0.0085f;
	public static final int MAX_HIT_DECALS = 24;
	private static final float OPTIC_SMOKE_VEIL_DURATION_S = 0.75f;
	private static final float OPTIC_RECOIL_KICK_RAD = 0.032f;
	public static final float CAB_DOOR_ANIM_DURATION_S = 0.35f;
	public static final long CAB_DOOR_EXIT_AUTO_CLOSE_MS = 1200L;
	public static final float CAB_DOOR_OPEN_THRESHOLD = 0.25f;

	public record TimedHitDecal(VehicleHitDecal decal, long createdAtNs) {
		public TimedHitDecal {
			Objects.requireNonNull(decal, "decal");
		}

		public float ageSeconds(long nowNs) {
			return Math.max(0.0f, (float) ((nowNs - createdAtNs) * 1e-9));
		}
	}

	public record TimedSnapshot(VehicleState state, long timelineNs) {
		public TimedSnapshot {
			Objects.requireNonNull(state, "state");
		}
	}

	public record SnapshotBracket(VehicleState prev, VehicleState next, float alpha) {
		public SnapshotBracket {
			Objects.requireNonNull(prev, "prev");
			Objects.requireNonNull(next, "next");
		}
	}

	private final int vehicleId;
	private final String specId;
	private final int teamId;
	private final TimedSnapshot[] ring = new TimedSnapshot[SNAPSHOT_CAPACITY];
	private int ringHead;
	private int ringSize;
	private boolean clockAnchored;
	private long clockOffsetNs;

	private VehicleState prevState;
	private VehicleState currState;
	private long prevStateTimeMs;
	private long currStateTimeMs;
	private TurretDetach turretDetach;
	private DetachedTurretSim detachedTurretSim;

	private long mainRecoilStartNs;
	private boolean mainRecoilActive;
	private long rcwsRecoilStartNs;
	private boolean rcwsRecoilActive;
	private float dirtLevel;
	private int dirtTintRgb = DEFAULT_DIRT_TINT_RGB;
	private final ArrayDeque<TimedHitDecal> hitDecals = new ArrayDeque<>(MAX_HIT_DECALS);
	private float opticSmokeVeilSec;
	private float opticRecoilKickRad;
	private float barrelThudShake;
	private float concussionAlpha;
	private boolean leftDoorTargetOpen;
	private boolean rightDoorTargetOpen;
	private float leftDoorProgress;
	private float rightDoorProgress;
	private long leftDoorAutoCloseAtMs;
	private long rightDoorAutoCloseAtMs;

	public VehicleClientEntity(VehicleSpawn spawn, long nowMs) {
		this(spawn, nowMs, nowMs * 1_000_000L);
	}

	public VehicleClientEntity(VehicleSpawn spawn, long nowMs, long nowNs) {
		Objects.requireNonNull(spawn, "spawn");
		this.vehicleId = spawn.vehicleId();
		this.specId = spawn.specId();
		this.teamId = spawn.teamId();
		VehicleState initial = new VehicleState(
			spawn.vehicleId(),
			0,
			spawn.pos(),
			new float[3],
			spawn.yawRad(),
			spawn.pitchRad(),
			spawn.rollRad(),
			spawn.turretYawRad(),
			spawn.turretPitchRad(),
			spawn.rcwsYawRad(),
			spawn.rcwsPitchRad(),
			(byte) 0,
			0.0f,
			new float[0],
			new float[0],
			0.0f,
			0.0f,
			0.0f,
			0.0f,
			new float[0],
			Optional.empty(),
			1.0f,
			Optional.empty(),
			0,
			0,
			0,
			0,
			0,
			0,
			0,
			List.of(),
			0,
			new int[0],
			new int[0],
			new int[0],
			new float[0],
			0,
			0.0f,
			Optional.empty()
		);
		this.prevState = initial;
		this.currState = initial;
		this.prevStateTimeMs = nowMs;
		this.currStateTimeMs = nowMs;
		pushRing(new TimedSnapshot(initial, nowNs));
	}

	public int vehicleId() {
		return vehicleId;
	}

	public String specId() {
		return specId;
	}

	public int teamId() {
		return teamId;
	}

	public int extFlags() {
		return currState.extFlags();
	}

	public float deployProgress() {
		return currState.deployProgress();
	}

	public float steerAngleRad() {
		return currState.steerAngleRad();
	}

	public float podReloadProgress() {
		return currState.podReloadProgress();
	}

	public int activeChargeIndex() {
		return currState.activeChargeIndex();
	}

	public int remainingSalvoRounds() {
		return currState.remainingSalvoRounds();
	}

	public VehicleState prevState() {
		return prevState;
	}

	public VehicleState currState() {
		return currState;
	}

	public long prevStateTimeMs() {
		return prevStateTimeMs;
	}

	public long currStateTimeMs() {
		return currStateTimeMs;
	}

	public int snapshotCount() {
		return ringSize;
	}

	public long latestSnapshotTimeNs() {
		return ringSize == 0 ? 0L : getRing(ringSize - 1).timelineNs();
	}

	public Optional<TurretDetach> turretDetach() {
		return Optional.ofNullable(turretDetach);
	}

	public Optional<DetachedTurretSim> detachedTurretSim() {
		return Optional.ofNullable(detachedTurretSim);
	}

	public boolean isTurretDetached() {
		return (currState.flags() & Sector0Flags.FLAG_TURRET_DETACHED) != 0 || turretDetach != null;
	}

	public boolean isKnockedOut() {
		return (currState.flags() & Sector0Flags.FLAG_KNOCKED_OUT) != 0;
	}

	public boolean isFireActive() {
		return (currState.flags() & Sector0Flags.FLAG_FIRE_ACTIVE) != 0;
	}

	public float leftDoorProgress() {
		return leftDoorProgress;
	}

	public float rightDoorProgress() {
		return rightDoorProgress;
	}

	public boolean leftDoorTargetOpen() {
		return leftDoorTargetOpen;
	}

	public boolean rightDoorTargetOpen() {
		return rightDoorTargetOpen;
	}

	public boolean isCabDoorOpen(boolean left) {
		return left
			? (leftDoorTargetOpen || leftDoorProgress >= CAB_DOOR_OPEN_THRESHOLD)
			: (rightDoorTargetOpen || rightDoorProgress >= CAB_DOOR_OPEN_THRESHOLD);
	}

	public boolean toggleCabDoor(boolean left) {
		if (left) {
			leftDoorTargetOpen = !leftDoorTargetOpen;
			leftDoorAutoCloseAtMs = 0L;
			return leftDoorTargetOpen;
		}
		rightDoorTargetOpen = !rightDoorTargetOpen;
		rightDoorAutoCloseAtMs = 0L;
		return rightDoorTargetOpen;
	}

	public void setCabDoorOpen(boolean left, boolean open) {
		if (left) {
			leftDoorTargetOpen = open;
			leftDoorAutoCloseAtMs = 0L;
		} else {
			rightDoorTargetOpen = open;
			rightDoorAutoCloseAtMs = 0L;
		}
	}

	public void swingCabDoorForExit(boolean left, long nowMs) {
		long closeAt = nowMs + CAB_DOOR_EXIT_AUTO_CLOSE_MS;
		if (left) {
			leftDoorTargetOpen = true;
			leftDoorAutoCloseAtMs = closeAt;
		} else {
			rightDoorTargetOpen = true;
			rightDoorAutoCloseAtMs = closeAt;
		}
	}

	public void stepDoorAnimations(float dtS, long nowMs) {
		if (leftDoorAutoCloseAtMs > 0L && nowMs >= leftDoorAutoCloseAtMs) {
			leftDoorTargetOpen = false;
			leftDoorAutoCloseAtMs = 0L;
		}
		if (rightDoorAutoCloseAtMs > 0L && nowMs >= rightDoorAutoCloseAtMs) {
			rightDoorTargetOpen = false;
			rightDoorAutoCloseAtMs = 0L;
		}
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return;
		}
		float step = dtS / CAB_DOOR_ANIM_DURATION_S;
		leftDoorProgress = stepTowards(leftDoorProgress, leftDoorTargetOpen ? 1.0f : 0.0f, step);
		rightDoorProgress = stepTowards(rightDoorProgress, rightDoorTargetOpen ? 1.0f : 0.0f, step);
	}

	private static float stepTowards(float current, float target, float maxDelta) {
		if (current < target) {
			return Math.min(target, current + maxDelta);
		}
		if (current > target) {
			return Math.max(target, current - maxDelta);
		}
		return target;
	}

	/**
	 * Returns true when the server has reported {@code left_track} or {@code right_track} destroyed.
	 */
	public boolean isTrackDestroyed(boolean rightTrack) {
		String targetId = rightTrack ? "right_track" : "left_track";
		for (var m : currState.moduleHealth()) {
			if (targetId.equals(m.id())) {
				return m.destroyed() || m.hpRatio() <= 0.0f;
			}
		}
		return false;
	}

	public float dirtLevel() {
		return dirtLevel;
	}

	public int dirtTintRgb() {
		return dirtTintRgb;
	}

	public void accumulateDirt(float amount, int targetTintRgb) {
		if (!Float.isFinite(amount) || amount <= 0.0f) {
			return;
		}
		int target = targetTintRgb & 0xFFFFFF;
		float blend = Math.clamp(amount / Math.max(dirtLevel + amount, 1e-4f), 0.0f, 1.0f);
		int r0 = (dirtTintRgb >> 16) & 0xFF;
		int g0 = (dirtTintRgb >> 8) & 0xFF;
		int b0 = dirtTintRgb & 0xFF;
		int r1 = (target >> 16) & 0xFF;
		int g1 = (target >> 8) & 0xFF;
		int b1 = target & 0xFF;
		int r = Math.clamp(Math.round(r0 + (r1 - r0) * blend), 0, 255);
		int g = Math.clamp(Math.round(g0 + (g1 - g0) * blend), 0, 255);
		int b = Math.clamp(Math.round(b0 + (b1 - b0) * blend), 0, 255);
		this.dirtTintRgb = (r << 16) | (g << 8) | b;
		this.dirtLevel = Math.clamp(this.dirtLevel + amount, 0.0f, 1.0f);
	}

	public void decayDirt(float dtSeconds) {
		if (!Float.isFinite(dtSeconds) || dtSeconds <= 0.0f || this.dirtLevel <= 0.0f) {
			return;
		}
		this.dirtLevel = Math.max(0.0f, this.dirtLevel - DIRT_DECAY_PER_S * dtSeconds);
		if (this.dirtLevel == 0.0f) {
			this.dirtTintRgb = DEFAULT_DIRT_TINT_RGB;
		}
	}

	public void applyState(VehicleState next, long nowMs) {
		applyState(next, nowMs, nowMs * 1_000_000L);
	}

	public void applyState(VehicleState next, long nowMs, long nowNs) {
		Objects.requireNonNull(next, "next");
		this.prevState = this.currState;
		this.currState = next;
		if ((next.flags() & Sector0Flags.FLAG_TURRET_DETACHED) == 0
			&& (this.prevState.flags() & Sector0Flags.FLAG_TURRET_DETACHED) != 0) {
			this.turretDetach = null;
			this.detachedTurretSim = null;
		}
		this.prevStateTimeMs = this.currStateTimeMs;
		this.currStateTimeMs = nowMs;

		long timelineNs;
		if (next.tick() == 0) {
			timelineNs = nowNs;
		} else {
			long serverTimeNs = Integer.toUnsignedLong(next.tick()) * SERVER_TICK_NS;
			long rawOffsetNs = nowNs - serverTimeNs;
			if (!clockAnchored) {
				clockOffsetNs = rawOffsetNs;
				clockAnchored = true;
			} else if (Math.abs(rawOffsetNs - clockOffsetNs) > CLOCK_RESET_THRESHOLD_NS) {
				clockOffsetNs = rawOffsetNs;
				ringHead = 0;
				ringSize = 0;
			} else {
				clockOffsetNs += Math.round((rawOffsetNs - clockOffsetNs) * CLOCK_DRIFT_GAIN);
			}
			timelineNs = serverTimeNs + clockOffsetNs;
		}

		if (ringSize > 0) {
			TimedSnapshot last = getRing(ringSize - 1);
			if (next.tick() != 0 && next.tick() == last.state().tick()) {
				setRing(ringSize - 1, new TimedSnapshot(next, Math.max(timelineNs, last.timelineNs())));
				return;
			}
			if (timelineNs <= last.timelineNs()) {
				timelineNs = last.timelineNs() + MIN_SNAPSHOT_STEP_NS;
			}
		}
		pushRing(new TimedSnapshot(next, timelineNs));
	}

	/**
	 * Samples the interpolation bracket at {@code frameTimeNs - JITTER_BUFFER_NS}.
	 */
	public SnapshotBracket sampleAtFrameNs(long frameTimeNs) {
		return sampleAtRenderNs(frameTimeNs - JITTER_BUFFER_NS);
	}

	/**
	 * Samples the interpolation bracket directly at {@code renderTimeNs} inside the snapshot ring buffer.
	 */
	public SnapshotBracket sampleAtRenderNs(long renderTimeNs) {
		if (ringSize == 0) {
			return new SnapshotBracket(currState, currState, 1.0f);
		}
		TimedSnapshot first = getRing(0);
		if (ringSize == 1 || renderTimeNs <= first.timelineNs()) {
			return new SnapshotBracket(first.state(), first.state(), 1.0f);
		}
		TimedSnapshot last = getRing(ringSize - 1);
		if (renderTimeNs >= last.timelineNs()) {
			return new SnapshotBracket(last.state(), last.state(), 1.0f);
		}
		for (int i = 0; i < ringSize - 1; i++) {
			TimedSnapshot a = getRing(i);
			TimedSnapshot b = getRing(i + 1);
			if (renderTimeNs >= a.timelineNs() && renderTimeNs <= b.timelineNs()) {
				float alpha = InterpolationMath.snapshotAlphaNs(a.timelineNs(), b.timelineNs(), renderTimeNs);
				return new SnapshotBracket(a.state(), b.state(), alpha);
			}
		}
		return new SnapshotBracket(last.state(), last.state(), 1.0f);
	}

	public void triggerCannonRecoil(float caliberMm, long nowNs) {
		if (!Float.isFinite(caliberMm) || caliberMm < 10.0f) {
			return;
		}
		if (caliberMm >= 40.0f) {
			this.mainRecoilStartNs = nowNs;
			this.mainRecoilActive = true;
			this.opticSmokeVeilSec = OPTIC_SMOKE_VEIL_DURATION_S;
			this.opticRecoilKickRad = OPTIC_RECOIL_KICK_RAD;
		} else {
			this.rcwsRecoilStartNs = nowNs;
			this.rcwsRecoilActive = true;
		}
	}

	public void addHitDecal(VehicleHitDecal decal, long nowNs) {
		Objects.requireNonNull(decal, "decal");
		while (hitDecals.size() >= MAX_HIT_DECALS) {
			hitDecals.pollFirst();
		}
		hitDecals.addLast(new TimedHitDecal(decal, nowNs));
	}

	public List<TimedHitDecal> hitDecals() {
		return List.copyOf(hitDecals);
	}

	public float opticSmokeVeilSec() {
		return opticSmokeVeilSec;
	}

	public float opticRecoilKickRad() {
		return opticRecoilKickRad;
	}

	public float barrelThudShake() {
		return barrelThudShake;
	}

	public float concussionAlpha() {
		return concussionAlpha;
	}

	public void triggerBarrelThud(float intensity) {
		float clamped = Float.isFinite(intensity) ? Math.clamp(intensity, 0.25f, 1.0f) : 0.6f;
		this.barrelThudShake = Math.max(this.barrelThudShake, clamped);
	}

	public void triggerConcussion(float intensity) {
		float clamped = Float.isFinite(intensity) ? Math.clamp(intensity, 0.35f, 1.0f) : 0.7f;
		this.concussionAlpha = Math.max(this.concussionAlpha, clamped);
	}

	public void tickEffects(float dtSeconds) {
		if (!Float.isFinite(dtSeconds) || dtSeconds <= 0.0f) {
			return;
		}
		if (opticSmokeVeilSec > 0.0f) {
			opticSmokeVeilSec = Math.max(0.0f, opticSmokeVeilSec - dtSeconds);
		}
		if (opticRecoilKickRad > 0.0f) {
			opticRecoilKickRad *= (float) Math.exp(-8.5 * dtSeconds);
			if (opticRecoilKickRad < 1e-4f) {
				opticRecoilKickRad = 0.0f;
			}
		}
		if (barrelThudShake > 0.0f) {
			barrelThudShake = Math.max(0.0f, barrelThudShake - dtSeconds * 2.8f);
		}
		if (concussionAlpha > 0.0f) {
			concussionAlpha = Math.max(0.0f, concussionAlpha - dtSeconds * 0.75f);
		}
	}

	/**
	 * Main cannon barrel rearward recoil translation in geo units (+5.5 u in 60 ms, damped return over 650 ms).
	 */
	public float barrelRecoilOffsetU(long nowNs) {
		if (!mainRecoilActive) {
			return 0.0f;
		}
		return evaluateRecoilCurve(mainRecoilStartNs, nowNs, MAIN_RECOIL_PEAK_U, MAIN_RECOIL_KICK_MS, MAIN_RECOIL_RETURN_MS);
	}

	/**
	 * RCWS 12.7mm rearward recoil translation in geo units (+0.6 u in 40 ms, damped return over 120 ms).
	 */
	public float rcwsRecoilOffsetU(long nowNs) {
		if (!rcwsRecoilActive) {
			return 0.0f;
		}
		return evaluateRecoilCurve(rcwsRecoilStartNs, nowNs, RCWS_RECOIL_PEAK_U, RCWS_RECOIL_KICK_MS, RCWS_RECOIL_RETURN_MS);
	}

	public void applyTurretDetach(TurretDetach detach) {
		Objects.requireNonNull(detach, "detach");
		this.turretDetach = detach;
		if (this.detachedTurretSim != null) {
			this.detachedTurretSim.syncFromMessage(detach);
		} else {
			this.detachedTurretSim = DetachedTurretSim.fromMessage(detach);
		}
	}

	private static float evaluateRecoilCurve(
		long startNs,
		long nowNs,
		float peakU,
		float kickMs,
		float returnMs
	) {
		double elapsedMs = (double) (nowNs - startNs) * 1e-6;
		if (elapsedMs < 0.0 || elapsedMs >= (double) (kickMs + returnMs)) {
			return 0.0f;
		}
		if (elapsedMs < kickMs) {
			double phase = elapsedMs / kickMs;
			return (float) (peakU * Math.sin(phase * (Math.PI * 0.5)));
		}
		double u = (elapsedMs - kickMs) / returnMs;
		double rem = 1.0 - u;
		return (float) (peakU * rem * rem * Math.exp(-1.2 * u));
	}

	private TimedSnapshot getRing(int index) {
		return ring[(ringHead + index) % SNAPSHOT_CAPACITY];
	}

	private void setRing(int index, TimedSnapshot snap) {
		ring[(ringHead + index) % SNAPSHOT_CAPACITY] = snap;
	}

	private void pushRing(TimedSnapshot snap) {
		if (ringSize < SNAPSHOT_CAPACITY) {
			ring[(ringHead + ringSize) % SNAPSHOT_CAPACITY] = snap;
			ringSize++;
		} else {
			ring[ringHead] = snap;
			ringHead = (ringHead + 1) % SNAPSHOT_CAPACITY;
		}
	}
}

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
	private static final float RCWS_ANIM_EXTRA_RECOIL_U = 1.65f;
	private static final float RCWS_ANIM_KICK_MS = 24.0f;
	private static final float RCWS_ANIM_RETURN_MS = 115.0f;
	private static final float RCWS_ANIM_TOTAL_MS = 240.0f;
	private static final long RCWS_BURST_RESET_NS = 320_000_000L;

	public record RcwsFireAnimPose(
		float extraRecoilZU,
		float pitchKickRad,
		float rollShakeRad,
		float yawShakeRad,
		float mountPitchTremorRad,
		float mountYawTremorRad
	) {
		public static final RcwsFireAnimPose NONE = new RcwsFireAnimPose(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f);

		public boolean isActive() {
			return Math.abs(extraRecoilZU) > 1e-4f
				|| Math.abs(pitchKickRad) > 1e-4f
				|| Math.abs(rollShakeRad) > 1e-4f
				|| Math.abs(yawShakeRad) > 1e-4f
				|| Math.abs(mountPitchTremorRad) > 1e-4f
				|| Math.abs(mountYawTremorRad) > 1e-4f;
		}
	}

	public static final int DEFAULT_DIRT_TINT_RGB = 0x5A432B;
	private static final float DIRT_DECAY_PER_S = 0.0085f;
	public static final int MAX_HIT_DECALS = 24;
	private static final float OPTIC_SMOKE_VEIL_DURATION_S = 0.75f;
	private static final float OPTIC_RECOIL_KICK_RAD = 0.032f;
	public static final float CAB_DOOR_ANIM_DURATION_S = 0.35f;
	public static final long CAB_DOOR_EXIT_AUTO_CLOSE_MS = 1200L;
	public static final long CAB_DOOR_EXIT_HINT_MS = 1600L;
	public static final float CAB_DOOR_OPEN_THRESHOLD = 0.25f;
	public static final float MAX_DOOR_SWING_DEG = 75.0f;
	public static final float MAX_DOOR_SWING_RAD = (float) Math.toRadians(MAX_DOOR_SWING_DEG);

	private static final float DOOR_EFF_LENGTH_M = 0.73f;
	private static final float DOOR_DAMPING_PER_S = 2.4f;
	private static final float DOOR_AERO_COEFF = 0.045f;
	private static final float DOOR_HINGE_RESTITUTION = 0.28f;
	private static final float DOOR_OPEN_IMPULSE_RAD_S = 4.2f;
	private static final float DOOR_CLOSE_IMPULSE_RAD_S = -4.5f;
	private static final float DOOR_OPEN_ASSIST_S = 0.36f;
	private static final float DOOR_OPEN_ASSIST_ACCEL = 8.5f;
	private static final float DOOR_CLOSE_PULL_ACCEL = -16.0f;
	private static final float DOOR_SLAM_ANGLE_RAD = 0.015f;
	private static final float DOOR_SLAM_VEL_RAD_S = -0.35f;
	private static final float MAX_DOOR_ANG_VEL_RAD_S = 12.0f;
	private static final float MAX_CHASSIS_ACCEL_MPS2 = 25.0f;
	private static final float GRAVITY_MPS2 = 9.81f;
	private static final float MAX_DOOR_SUBSTEP_S = 0.02f;
	private static final float MAX_DOOR_STEP_S = 0.5f;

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
	private long rcwsFireAnimStartNs;
	private boolean rcwsFireAnimActive;
	private int lastRcwsProjectileId = Integer.MIN_VALUE;
	private int rcwsBurstShotIndex;
	private float rcwsBurstHeat;
	private float rcwsCaliberScale = 1.0f;
	private float dirtLevel;
	private int dirtTintRgb = DEFAULT_DIRT_TINT_RGB;
	private final ArrayDeque<TimedHitDecal> hitDecals = new ArrayDeque<>(MAX_HIT_DECALS);
	private float opticSmokeVeilSec;
	private float opticRecoilKickRad;
	private float barrelThudShake;
	private float concussionAlpha;
	private float leftDoorAngleRad;
	private float leftDoorAngVelRadS;
	private boolean leftDoorLatched = true;
	private boolean leftDoorClosingCommanded;
	private float leftDoorOpenAssistS;
	private float rightDoorAngleRad;
	private float rightDoorAngVelRadS;
	private boolean rightDoorLatched = true;
	private boolean rightDoorClosingCommanded;
	private float rightDoorOpenAssistS;
	private boolean pendingDoorSlamSound;
	private long cabDoorExitHintUntilMs;
	private float chassisAccelWorldX;
	private float chassisAccelWorldY;
	private float chassisAccelWorldZ;
	private float chassisYawRateRadS;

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
		return Math.clamp(leftDoorAngleRad / MAX_DOOR_SWING_RAD, 0.0f, 1.0f);
	}

	public float rightDoorProgress() {
		return Math.clamp(rightDoorAngleRad / MAX_DOOR_SWING_RAD, 0.0f, 1.0f);
	}

	public float leftDoorAngleRad() {
		return leftDoorAngleRad;
	}

	public float rightDoorAngleRad() {
		return rightDoorAngleRad;
	}

	public float leftDoorAngVelRadS() {
		return leftDoorAngVelRadS;
	}

	public float rightDoorAngVelRadS() {
		return rightDoorAngVelRadS;
	}

	public boolean isCabDoorLatched(boolean left) {
		return left ? leftDoorLatched : rightDoorLatched;
	}

	public boolean leftDoorTargetOpen() {
		return !leftDoorLatched && !leftDoorClosingCommanded;
	}

	public boolean rightDoorTargetOpen() {
		return !rightDoorLatched && !rightDoorClosingCommanded;
	}

	public boolean isCabDoorOpen(boolean left) {
		return left
			? (!leftDoorLatched && (!leftDoorClosingCommanded || leftDoorProgress() >= CAB_DOOR_OPEN_THRESHOLD))
			: (!rightDoorLatched && (!rightDoorClosingCommanded || rightDoorProgress() >= CAB_DOOR_OPEN_THRESHOLD));
	}

	public boolean isCabDoorOpen() {
		return isCabDoorOpen(true) || isCabDoorOpen(false);
	}

	public boolean consumePendingDoorSlamSound() {
		boolean out = pendingDoorSlamSound;
		pendingDoorSlamSound = false;
		return out;
	}

	public void triggerCabDoorExitHint(long nowMs) {
		this.cabDoorExitHintUntilMs = nowMs + CAB_DOOR_EXIT_HINT_MS;
	}

	public void clearCabDoorExitHint() {
		this.cabDoorExitHintUntilMs = 0L;
	}

	public boolean isCabDoorExitHintActive(long nowMs) {
		return cabDoorExitHintUntilMs > 0L && nowMs < cabDoorExitHintUntilMs;
	}

	public boolean toggleCabDoor(boolean left) {
		boolean currentlyOpen = left ? leftDoorTargetOpen() : rightDoorTargetOpen();
		boolean nextOpen = !currentlyOpen;
		setCabDoorOpen(left, nextOpen);
		return nextOpen;
	}

	public void setCabDoorOpen(boolean left, boolean open) {
		if (left) {
			if (open) {
				leftDoorLatched = false;
				leftDoorClosingCommanded = false;
				leftDoorOpenAssistS = DOOR_OPEN_ASSIST_S;
				leftDoorAngVelRadS = Math.clamp(
					Math.max(leftDoorAngVelRadS, DOOR_OPEN_IMPULSE_RAD_S),
					-MAX_DOOR_ANG_VEL_RAD_S, MAX_DOOR_ANG_VEL_RAD_S
				);
				cabDoorExitHintUntilMs = 0L;
			} else if (!leftDoorLatched) {
				leftDoorOpenAssistS = 0.0f;
				if (leftDoorAngleRad <= DOOR_SLAM_ANGLE_RAD) {
					leftDoorAngleRad = 0.0f;
					leftDoorAngVelRadS = 0.0f;
					leftDoorLatched = true;
					leftDoorClosingCommanded = false;
				} else {
					leftDoorClosingCommanded = true;
					leftDoorAngVelRadS = Math.clamp(
						Math.min(leftDoorAngVelRadS, DOOR_CLOSE_IMPULSE_RAD_S),
						-MAX_DOOR_ANG_VEL_RAD_S, MAX_DOOR_ANG_VEL_RAD_S
					);
				}
			}
		} else {
			if (open) {
				rightDoorLatched = false;
				rightDoorClosingCommanded = false;
				rightDoorOpenAssistS = DOOR_OPEN_ASSIST_S;
				rightDoorAngVelRadS = Math.clamp(
					Math.max(rightDoorAngVelRadS, DOOR_OPEN_IMPULSE_RAD_S),
					-MAX_DOOR_ANG_VEL_RAD_S, MAX_DOOR_ANG_VEL_RAD_S
				);
				cabDoorExitHintUntilMs = 0L;
			} else if (!rightDoorLatched) {
				rightDoorOpenAssistS = 0.0f;
				if (rightDoorAngleRad <= DOOR_SLAM_ANGLE_RAD) {
					rightDoorAngleRad = 0.0f;
					rightDoorAngVelRadS = 0.0f;
					rightDoorLatched = true;
					rightDoorClosingCommanded = false;
				} else {
					rightDoorClosingCommanded = true;
					rightDoorAngVelRadS = Math.clamp(
						Math.min(rightDoorAngVelRadS, DOOR_CLOSE_IMPULSE_RAD_S),
						-MAX_DOOR_ANG_VEL_RAD_S, MAX_DOOR_ANG_VEL_RAD_S
					);
				}
			}
		}
	}

	/**
	 * Leaves the door unlatched and gently nudged open on cab exit (no forced auto-close timer)
	 * so it remains subject to hinge pendulum physics, driving inertia, and player bumps.
	 */
	public void swingCabDoorForExit(boolean left, long nowMs) {
		cabDoorExitHintUntilMs = 0L;
		if (left) {
			if (leftDoorLatched) {
				setCabDoorOpen(true, true);
			} else {
				leftDoorClosingCommanded = false;
				if (leftDoorAngleRad < MAX_DOOR_SWING_RAD * 0.75f) {
					leftDoorAngVelRadS = Math.clamp(
						Math.max(leftDoorAngVelRadS, 2.2f),
						-MAX_DOOR_ANG_VEL_RAD_S, MAX_DOOR_ANG_VEL_RAD_S
					);
				}
			}
		} else {
			if (rightDoorLatched) {
				setCabDoorOpen(false, true);
			} else {
				rightDoorClosingCommanded = false;
				if (rightDoorAngleRad < MAX_DOOR_SWING_RAD * 0.75f) {
					rightDoorAngVelRadS = Math.clamp(
						Math.max(rightDoorAngVelRadS, 2.2f),
						-MAX_DOOR_ANG_VEL_RAD_S, MAX_DOOR_ANG_VEL_RAD_S
					);
				}
			}
		}
	}

	/**
	 * Applies an angular velocity impulse (rad/s) to an unlatched cab door (e.g. from player body bump).
	 */
	public void applyCabDoorImpulse(boolean leftSide, float deltaOmegaRadS) {
		if (!Float.isFinite(deltaOmegaRadS) || Math.abs(deltaOmegaRadS) < 1e-4f) {
			return;
		}
		if (leftSide) {
			if (leftDoorLatched) {
				if (leftDoorAngleRad <= DOOR_SLAM_ANGLE_RAD) {
					return;
				}
				leftDoorLatched = false;
			}
			leftDoorOpenAssistS = 0.0f;
			if (deltaOmegaRadS > 0.0f) {
				leftDoorClosingCommanded = false;
			}
			leftDoorAngVelRadS = Math.clamp(
				leftDoorAngVelRadS + deltaOmegaRadS,
				-MAX_DOOR_ANG_VEL_RAD_S, MAX_DOOR_ANG_VEL_RAD_S
			);
		} else {
			if (rightDoorLatched) {
				if (rightDoorAngleRad <= DOOR_SLAM_ANGLE_RAD) {
					return;
				}
				rightDoorLatched = false;
			}
			rightDoorOpenAssistS = 0.0f;
			if (deltaOmegaRadS > 0.0f) {
				rightDoorClosingCommanded = false;
			}
			rightDoorAngVelRadS = Math.clamp(
				rightDoorAngVelRadS + deltaOmegaRadS,
				-MAX_DOOR_ANG_VEL_RAD_S, MAX_DOOR_ANG_VEL_RAD_S
			);
		}
	}

	public void stepDoorAnimations(float dtS, long nowMs) {
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return;
		}
		if (leftDoorLatched && rightDoorLatched) {
			return;
		}
		float totalDt = Math.min(dtS, MAX_DOOR_STEP_S);
		// Decay stale snapshot acceleration smoothly if no fresh vehicle state arrived recently.
		if (nowMs > currStateTimeMs + 150L) {
			float decay = (float) Math.exp(-8.0 * totalDt);
			chassisAccelWorldX *= decay;
			chassisAccelWorldY *= decay;
			chassisAccelWorldZ *= decay;
			chassisYawRateRadS *= decay;
		}

		org.joml.Quaternionf invRot = InterpolationMath.chassisRotationYXZ(
			currState.yawRad(), currState.pitchRad(), currState.rollRad()
		).conjugate();
		org.joml.Vector3f accelHull = invRot.transform(
			new org.joml.Vector3f(chassisAccelWorldX, chassisAccelWorldY, chassisAccelWorldZ)
		);
		float ax = Float.isFinite(accelHull.x) ? Math.clamp(accelHull.x, -MAX_CHASSIS_ACCEL_MPS2, MAX_CHASSIS_ACCEL_MPS2) : 0.0f;
		float az = Float.isFinite(accelHull.z) ? Math.clamp(accelHull.z, -MAX_CHASSIS_ACCEL_MPS2, MAX_CHASSIS_ACCEL_MPS2) : 0.0f;

		org.joml.Vector3f gravHull = invRot.transform(new org.joml.Vector3f(0.0f, -GRAVITY_MPS2, 0.0f));
		float gx = Float.isFinite(gravHull.x) ? gravHull.x : 0.0f;
		float gz = Float.isFinite(gravHull.z) ? gravHull.z : 0.0f;

		float[] velW = currState.vel();
		org.joml.Vector3f velHull = invRot.transform(new org.joml.Vector3f(
			velW.length >= 3 && Float.isFinite(velW[0]) ? velW[0] : 0.0f,
			velW.length >= 3 && Float.isFinite(velW[1]) ? velW[1] : 0.0f,
			velW.length >= 3 && Float.isFinite(velW[2]) ? velW[2] : 0.0f
		));
		float forwardSpeedMps = Float.isFinite(velHull.z) ? -velHull.z : 0.0f;
		float yawRate = Float.isFinite(chassisYawRateRadS) ? chassisYawRateRadS : 0.0f;

		int substeps = Math.max(1, (int) Math.ceil(totalDt / MAX_DOOR_SUBSTEP_S));
		float h = totalDt / substeps;
		for (int s = 0; s < substeps; s++) {
			if (!leftDoorLatched) {
				stepSingleDoor(true, h, ax, az, gx, gz, forwardSpeedMps, yawRate);
			}
			if (!rightDoorLatched) {
				stepSingleDoor(false, h, ax, az, gx, gz, forwardSpeedMps, yawRate);
			}
		}
	}

	private void stepSingleDoor(
		boolean left,
		float dt,
		float ax,
		float az,
		float gx,
		float gz,
		float forwardSpeedMps,
		float yawRate
	) {
		float angle = left ? leftDoorAngleRad : rightDoorAngleRad;
		float omega = left ? leftDoorAngVelRadS : rightDoorAngVelRadS;
		boolean closing = left ? leftDoorClosingCommanded : rightDoorClosingCommanded;
		float openAssist = left ? leftDoorOpenAssistS : rightDoorOpenAssistS;
		boolean latched = false;

		float sideSign = left ? -1.0f : 1.0f;
		float sinT = (float) Math.sin(angle);
		float cosT = (float) Math.cos(angle);

		// Inertial force (-a_hull) + gravity (+g_hull) projected onto opening tangent (sideSign*cosT, 0, -sinT).
		float alphaInertial = (-sideSign * ax * cosT + az * sinT) / DOOR_EFF_LENGTH_M;
		float alphaGravity = (sideSign * gx * cosT - gz * sinT) / DOOR_EFF_LENGTH_M;
		float alphaAero = -DOOR_AERO_COEFF * forwardSpeedMps * Math.abs(forwardSpeedMps) * sinT * Math.abs(sinT);
		float alphaYawCentrifugal = 0.12f * yawRate * yawRate * cosT;
		float alphaManual = 0.0f;
		if (closing) {
			alphaManual = DOOR_CLOSE_PULL_ACCEL;
		} else if (openAssist > 0.0f) {
			alphaManual = DOOR_OPEN_ASSIST_ACCEL;
			openAssist = Math.max(0.0f, openAssist - dt);
		}

		float alpha = alphaInertial + alphaGravity + alphaAero + alphaYawCentrifugal + alphaManual - DOOR_DAMPING_PER_S * omega;
		if (!Float.isFinite(alpha)) {
			alpha = 0.0f;
		}
		omega = Math.clamp(omega + alpha * dt, -MAX_DOOR_ANG_VEL_RAD_S, MAX_DOOR_ANG_VEL_RAD_S);
		angle += omega * dt;

		if (angle >= MAX_DOOR_SWING_RAD) {
			angle = MAX_DOOR_SWING_RAD;
			openAssist = 0.0f;
			if (omega > 0.0f) {
				omega = -omega * DOOR_HINGE_RESTITUTION;
			}
		} else if (angle <= DOOR_SLAM_ANGLE_RAD) {
			if (closing || omega < DOOR_SLAM_VEL_RAD_S) {
				angle = 0.0f;
				omega = 0.0f;
				latched = true;
				closing = false;
				openAssist = 0.0f;
				pendingDoorSlamSound = true;
			} else if (angle < 0.0f) {
				angle = 0.0f;
				omega = Math.max(0.0f, -omega * 0.2f);
			}
		} else if (!closing && openAssist <= 0.0f && Math.abs(omega) < 0.03f && Math.abs(alpha) < 0.12f) {
			omega = 0.0f;
		}

		if (left) {
			leftDoorAngleRad = angle;
			leftDoorAngVelRadS = omega;
			leftDoorLatched = latched;
			leftDoorClosingCommanded = closing;
			leftDoorOpenAssistS = openAssist;
		} else {
			rightDoorAngleRad = angle;
			rightDoorAngVelRadS = omega;
			rightDoorLatched = latched;
			rightDoorClosingCommanded = closing;
			rightDoorOpenAssistS = openAssist;
		}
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
		updateChassisDynamics(this.prevState, next, this.currStateTimeMs, nowMs);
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
		triggerCannonRecoil(Integer.MIN_VALUE, caliberMm, nowNs);
	}

	public void triggerCannonRecoil(int projectileId, float caliberMm, long nowNs) {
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
			triggerRcwsFire(projectileId, caliberMm, nowNs);
		}
	}

	public void triggerRcwsFire(float caliberMm, long nowNs) {
		triggerRcwsFire(Integer.MIN_VALUE, caliberMm, nowNs);
	}

	/**
	 * Triggers 144 Hz roof/RCWS machine-gun firing animation (receiver blowback, muzzle climb, alternating
	 * burst rattle, mount tremor, and subtle 1P sight kick). Deduplicates by {@code projectileId} so
	 * packet arrival and 20 Hz particle tick never double-fire the same round.
	 */
	public void triggerRcwsFire(int projectileId, float caliberMm, long nowNs) {
		if (projectileId != Integer.MIN_VALUE && projectileId == this.lastRcwsProjectileId) {
			return;
		}
		if (projectileId != Integer.MIN_VALUE) {
			this.lastRcwsProjectileId = projectileId;
		}
		float scale = (Float.isFinite(caliberMm) && caliberMm >= 10.0f) ? 1.0f : 0.68f;
		if (!rcwsFireAnimActive || nowNs < rcwsFireAnimStartNs || (nowNs - rcwsFireAnimStartNs) > RCWS_BURST_RESET_NS) {
			this.rcwsBurstShotIndex = 0;
			this.rcwsBurstHeat = 0.28f;
		} else {
			this.rcwsBurstShotIndex++;
			this.rcwsBurstHeat = Math.min(1.0f, this.rcwsBurstHeat + 0.24f);
		}
		this.rcwsFireAnimStartNs = nowNs;
		this.rcwsFireAnimActive = true;
		this.rcwsCaliberScale = scale;
		this.rcwsRecoilStartNs = nowNs;
		this.rcwsRecoilActive = true;
		this.opticRecoilKickRad = Math.max(this.opticRecoilKickRad, 0.0075f * scale);
		this.opticSmokeVeilSec = Math.max(this.opticSmokeVeilSec, 0.16f * scale);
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
		if (rcwsBurstHeat > 0.0f) {
			rcwsBurstHeat *= (float) Math.exp(-4.5 * dtSeconds);
			if (rcwsBurstHeat < 1e-3f) {
				rcwsBurstHeat = 0.0f;
			}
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

	/**
	 * Visual-only 144 Hz roof/RCWS MG firing pose overlay applied to {@code renderHullBones}
	 * (keeps {@code hullBones} boresight clean for 1P RCWS aiming).
	 */
	public RcwsFireAnimPose sampleRcwsFireAnim(long nowNs) {
		if (!rcwsFireAnimActive) {
			return RcwsFireAnimPose.NONE;
		}
		double elapsedMs = (double) (nowNs - rcwsFireAnimStartNs) * 1e-6;
		if (elapsedMs < 0.0) {
			return RcwsFireAnimPose.NONE;
		}
		float sustain = rcwsBurstHeat * (float) Math.exp(-Math.max(0.0, elapsedMs) * 0.0045);
		if (elapsedMs >= RCWS_ANIM_TOTAL_MS && sustain < 0.005f) {
			return RcwsFireAnimPose.NONE;
		}
		float scale = rcwsCaliberScale;
		float kickEnv = evaluateRecoilCurve(rcwsFireAnimStartNs, nowNs, 1.0f, RCWS_ANIM_KICK_MS, RCWS_ANIM_RETURN_MS);
		float rattleDecay = (float) Math.exp(-elapsedMs * 0.020);
		float rattleWave = (float) (Math.cos(elapsedMs * 0.115) * rattleDecay);
		float rollSign = ((rcwsBurstShotIndex & 1) == 0) ? 1.0f : -1.0f;
		float yawSign = (((rcwsBurstShotIndex + 1) & 2) == 0) ? 1.0f : -1.0f;

		float extraRecoilZU = RCWS_ANIM_EXTRA_RECOIL_U * kickEnv * scale;
		float pitchKickRad = (float) Math.toRadians((5.2f * kickEnv + 2.4f * sustain) * scale);
		float rollShakeRad = (float) Math.toRadians(3.4f * rollSign * rattleWave * scale);
		float yawShakeRad = (float) Math.toRadians(1.8f * yawSign * kickEnv * scale);
		float mountPitchRad = (float) Math.toRadians((1.4f * kickEnv + 0.65f * sustain) * scale);
		float mountYawRad = (float) Math.toRadians(1.1f * -yawSign * kickEnv * scale);
		return new RcwsFireAnimPose(extraRecoilZU, pitchKickRad, rollShakeRad, yawShakeRad, mountPitchRad, mountYawRad);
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

	private void updateChassisDynamics(VehicleState prev, VehicleState next, long prevMs, long nowMs) {
		float dtStateS = 0.0f;
		if (prev.tick() > 0 && next.tick() > prev.tick()) {
			dtStateS = (next.tick() - prev.tick()) * 0.05f;
		} else if (nowMs > prevMs) {
			dtStateS = (nowMs - prevMs) * 0.001f;
		}
		double[] p0 = prev.pos();
		double[] p1 = next.pos();
		double jumpSq = 0.0;
		if (p0.length >= 3 && p1.length >= 3) {
			double dx = p1[0] - p0[0];
			double dy = p1[1] - p0[1];
			double dz = p1[2] - p0[2];
			jumpSq = dx * dx + dy * dy + dz * dz;
		}
		if (!Float.isFinite(dtStateS) || dtStateS < 0.015f || dtStateS > 0.5f || !Double.isFinite(jumpSq) || jumpSq > 36.0) {
			chassisAccelWorldX = 0.0f;
			chassisAccelWorldY = 0.0f;
			chassisAccelWorldZ = 0.0f;
			chassisYawRateRadS = 0.0f;
			return;
		}
		float[] v0 = prev.vel();
		float[] v1 = next.vel();
		if (v0.length >= 3 && v1.length >= 3
			&& Float.isFinite(v0[0]) && Float.isFinite(v0[1]) && Float.isFinite(v0[2])
			&& Float.isFinite(v1[0]) && Float.isFinite(v1[1]) && Float.isFinite(v1[2])) {
			chassisAccelWorldX = Math.clamp((v1[0] - v0[0]) / dtStateS, -MAX_CHASSIS_ACCEL_MPS2, MAX_CHASSIS_ACCEL_MPS2);
			chassisAccelWorldY = Math.clamp((v1[1] - v0[1]) / dtStateS, -MAX_CHASSIS_ACCEL_MPS2, MAX_CHASSIS_ACCEL_MPS2);
			chassisAccelWorldZ = Math.clamp((v1[2] - v0[2]) / dtStateS, -MAX_CHASSIS_ACCEL_MPS2, MAX_CHASSIS_ACCEL_MPS2);
		} else {
			chassisAccelWorldX = 0.0f;
			chassisAccelWorldY = 0.0f;
			chassisAccelWorldZ = 0.0f;
		}
		if (Float.isFinite(prev.yawRad()) && Float.isFinite(next.yawRad())) {
			double dYaw = ((double) next.yawRad() - (double) prev.yawRad() + Math.PI) % (2.0 * Math.PI);
			if (dYaw < 0.0) {
				dYaw += 2.0 * Math.PI;
			}
			dYaw -= Math.PI;
			chassisYawRateRadS = Math.clamp((float) (dYaw / dtStateS), -6.0f, 6.0f);
		} else {
			chassisYawRateRadS = 0.0f;
		}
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

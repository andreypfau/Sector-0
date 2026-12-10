package com.sector0.client.uav;

import com.sector0.client.input.CameraShakeController;
import com.sector0.client.input.CameraShakeController.ShakeOffset;
import com.sector0.client.input.OpticsState;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.FpvLinkTelemetry;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.protocol.Sector0Messages.ServerMessage;
import com.sector0.client.protocol.Sector0Messages.UavDespawn;
import com.sector0.client.protocol.Sector0Messages.UavFlightPhase;
import com.sector0.client.protocol.Sector0Messages.UavSpawn;
import com.sector0.client.protocol.Sector0Messages.UavStateEntry;
import com.sector0.client.protocol.Sector0Messages.ZoneHealthEntry;
import com.sector0.client.render.InterpolationMath;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.UavClientEntity;
import com.sector0.client.state.ClientWorldState.UavClientEntity.UavSnapshotBracket;
import com.sector0.client.uav.UavAssetRegistry.UavAssets;
import java.util.Objects;
import java.util.Optional;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Pure-Java client live UAV camera state and pose solver for {@code fpv_quad_10},
 * {@code mavic_3t}, {@code rq20_puma}, and {@code lancet_3}. Tracks zoom, FLIR gating,
 * ACRO/Nadir/GroundLock modes, flight-feel propwash/dive vibration, and forced detach guards.
 */
public final class UavCameraState {
	public enum CameraFeedMode {
		FPV_CAM,
		MAVIC_GIMBAL,
		PUMA_GIMBAL,
		LANCET_NOSE
	}

	public record CameraPose(
		double x,
		double y,
		double z,
		float yawDeg,
		float pitchDeg,
		float rollDeg,
		float fovDeg
	) {
	}

	public record PilotControlAxes(
		int flightMode,
		float throttle,
		float pitch,
		float roll,
		float yaw,
		float camTiltDeg,
		boolean hasActiveInput
	) {
	}

	public static final int SWITCH_ENTER_FEED = 0;
	public static final int SWITCH_EXIT_FEED = 1;
	public static final int SWITCH_CYCLE_NEXT = 2;
	public static final int SWITCH_CYCLE_PREV = 3;

	public static final int SENSOR_NORMAL = 0;
	public static final int SENSOR_NVG = 1;
	public static final int SENSOR_FLIR = 2;

	public static final int FLIGHT_MODE_STABILIZED = 0;
	public static final int FLIGHT_MODE_ACRO = 1;
	public static final int FLIGHT_MODE_HOVER_RECON = 2;

	public static final float FORCE_DETACH_CONCUSSION_THRESHOLD = 0.45f;
	public static final float IMPACT_STATIC_HOLD_DURATION_S = 0.65f;
	public static final float BASE_FOV_FPV_DEG = 110.0f;
	public static final float BASE_FOV_OPTIC_DEG = 62.0f;

	public static final float FPV_DEFAULT_CAM_TILT_DEG = 25.0f;
	public static final float FPV_MIN_CAM_TILT_DEG = -15.0f;
	public static final float FPV_MAX_CAM_TILT_DEG = 55.0f;
	public static final float FPV_CAM_TILT_SCROLL_STEP_DEG = 5.0f;
	private static final float FPV_RADIO_MASS_KG = 1.8f;
	private static final float FPV_FIBER_MASS_KG = 2.65f;
	public static final float MAVIC_DEFAULT_PITCH_DEG = -25.0f;
	public static final float MAVIC_MIN_PITCH_DEG = -90.0f;
	public static final float MAVIC_MAX_PITCH_DEG = 0.0f;
	public static final float PUMA_DEFAULT_PITCH_DEG = -20.0f;
	public static final float PUMA_MIN_PITCH_DEG = -90.0f;
	public static final float PUMA_MAX_PITCH_DEG = 10.0f;

	public static final float ZOOM_SMOOTH_RATE_HZ = 11.0f;
	public static final float ZOOM_SCROLL_STEP_FACTOR = 1.35f;
	private static final float FPV_TILT_SMOOTH_RATE_HZ = 14.0f;

	private static final float[] ZOOM_FPV = {1.0f};
	private static final float[] ZOOM_LANCET = {1.0f, 2.0f, 4.0f};
	private static final float[] ZOOM_PUMA = {1.0f, 4.0f, 8.0f, 16.0f};
	private static final float[] ZOOM_MAVIC = {1.0f, 4.0f, 12.0f, 28.0f};

	private static final float[] EYE_FPV_U = {0.0f, 1.85f, -3.1f};
	private static final float[] EYE_LANCET_U = {0.0f, 0.0f, -12.6f};
	private static final float[] EYE_PUMA_U = {0.0f, -2.35f, -5.0f};
	private static final float[] EYE_MAVIC_U = {0.0f, 1.25f, -3.1f};

	private static final UavCameraState SHARED = new UavCameraState();

	private final FpvFlightPredictor predictor = new FpvFlightPredictor();
	private final Quaternionf lastServerBodyRot = new Quaternionf();
	private boolean lastGroundedIdle;
	private boolean liveForwardDown;
	private boolean liveBackwardDown;
	private boolean liveLeftDown;
	private boolean liveRightDown;
	private boolean liveClimbDown;
	private boolean liveDescendDown;

	private boolean active;
	private int uavId = -1;
	private int pendingAttachUavId = -1;
	private int lastAttachedUavId = -1;
	private int pendingServerExitUavId = -1;
	private CameraFeedMode feedMode = CameraFeedMode.FPV_CAM;
	private int zoomIndex;
	private float targetZoomFactor = 1.0f;
	private float smoothZoomFactor = 1.0f;
	private float smoothCamTiltDeg = FPV_DEFAULT_CAM_TILT_DEG;
	private boolean flirActive;
	private boolean acroMode;
	private boolean nadirMode;
	private boolean groundLock;
	private float camTiltDeg = FPV_DEFAULT_CAM_TILT_DEG;
	private float gimbalYawRad;
	private float gimbalPitchRad;
	private float propwashShakeIntensity;
	private float diveBuffetIntensity;
	private int fpvSeq;
	private FpvLinkTelemetry latestTelemetry;
	private float pendingYawRateAxis;
	private float pendingPitchRateAxis;
	private boolean lancetManualEngaged;
	private float lastLocalHp = Float.NaN;
	private float lastLocalDetailedHp = Float.NaN;
	private float impactStaticHoldRemainingS;
	private CameraPose frozenImpactPose;
	private CameraPose lastComputedPose;

	public UavCameraState() {
	}

	public static UavCameraState shared() {
		return SHARED;
	}

	public boolean isActive() {
		return active && uavId > 0;
	}

	public int activeUavId() {
		return isActive() ? uavId : -1;
	}

	public int lastAttachedUavId() {
		return lastAttachedUavId;
	}

	public boolean isCameraAttachedTo(int candidateUavId) {
		return isActive() && uavId == candidateUavId;
	}

	public boolean isImpactStaticHoldActive() {
		return active && impactStaticHoldRemainingS > 0.0f && frozenImpactPose != null;
	}

	public float impactStaticHoldRemainingS() {
		return isImpactStaticHoldActive() ? impactStaticHoldRemainingS : 0.0f;
	}

	public float impactStaticElapsed01() {
		if (!isImpactStaticHoldActive()) {
			return 0.0f;
		}
		return 1.0f - Math.clamp(impactStaticHoldRemainingS / IMPACT_STATIC_HOLD_DURATION_S, 0.0f, 1.0f);
	}

	public boolean tickImpactStaticHold(float dtSeconds) {
		if (!isImpactStaticHoldActive()) {
			return false;
		}
		if (Float.isFinite(dtSeconds) && dtSeconds > 0.0f) {
			impactStaticHoldRemainingS = Math.max(0.0f, impactStaticHoldRemainingS - dtSeconds);
		}
		if (impactStaticHoldRemainingS <= 0.0f) {
			detachFromServer();
			return false;
		}
		return true;
	}

	public CameraFeedMode feedMode() {
		return feedMode;
	}

	public int zoomIndex() {
		return zoomIndex;
	}

	public boolean supportsFlir() {
		return feedMode == CameraFeedMode.PUMA_GIMBAL || feedMode == CameraFeedMode.MAVIC_GIMBAL;
	}

	public boolean isFlirActive() {
		return isActive() && supportsFlir() && flirActive;
	}

	public int sensorModeWire() {
		return isFlirActive() ? SENSOR_FLIR : SENSOR_NORMAL;
	}

	public boolean isAcroMode() {
		return active && feedMode == CameraFeedMode.FPV_CAM && acroMode;
	}

	public boolean isNadirMode() {
		return active && feedMode == CameraFeedMode.MAVIC_GIMBAL && nadirMode;
	}

	public boolean isGroundLock() {
		return active && feedMode == CameraFeedMode.PUMA_GIMBAL && groundLock;
	}

	public float camTiltDeg() {
		return camTiltDeg;
	}

	public float gimbalYawRad() {
		return gimbalYawRad;
	}

	public float gimbalPitchRad() {
		return gimbalPitchRad;
	}

	public float propwashShakeIntensity() {
		return propwashShakeIntensity;
	}

	public float diveBuffetIntensity() {
		return diveBuffetIntensity;
	}

	public float acroThrottle() {
		return predictor.throttle01();
	}

	public void setAcroThrottle(float throttle01) {
		predictor.setThrottle01(throttle01);
	}

	public FpvFlightPredictor flightPredictor() {
		return predictor;
	}

	public boolean isMotorsArmed() {
		return predictor.isMotorsArmed();
	}

	public void setMotorsArmed(boolean armed) {
		predictor.setMotorsArmed(armed);
	}

	public boolean toggleMotorsArmed() {
		if (!isActive() || (feedMode != CameraFeedMode.FPV_CAM && feedMode != CameraFeedMode.MAVIC_GIMBAL)) {
			return false;
		}
		return predictor.toggleMotorsArmed();
	}

	public float getLeftStickX() {
		return predictor.getLeftStickX();
	}

	public float getLeftStickY() {
		return predictor.getLeftStickY();
	}

	public float getRightStickX() {
		return predictor.getRightStickX();
	}

	public float getRightStickY() {
		return predictor.getRightStickY();
	}

	public float predictedMavicYawRad() {
		return predictor.predictedMavicYawRad();
	}

	public float targetMavicYawRad() {
		return predictor.targetMavicYawRad();
	}

	public void adjustFpvCamTilt(float deltaDeg) {
		if (!isActive() || feedMode != CameraFeedMode.FPV_CAM || !Float.isFinite(deltaDeg)) {
			return;
		}
		this.camTiltDeg = Math.clamp(this.camTiltDeg + deltaDeg, FPV_MIN_CAM_TILT_DEG, FPV_MAX_CAM_TILT_DEG);
		this.gimbalPitchRad = (float) Math.toRadians(this.camTiltDeg);
	}

	public void setLiveKeyInputs(
		boolean forwardDown,
		boolean backwardDown,
		boolean leftDown,
		boolean rightDown,
		boolean climbDown,
		boolean descendDown
	) {
		this.liveForwardDown = forwardDown;
		this.liveBackwardDown = backwardDown;
		this.liveLeftDown = leftDown;
		this.liveRightDown = rightDown;
		this.liveClimbDown = climbDown;
		this.liveDescendDown = descendDown;
	}

	public int nextFpvSeq() {
		fpvSeq++;
		return fpvSeq;
	}

	public Optional<FpvLinkTelemetry> latestTelemetry() {
		return Optional.ofNullable(latestTelemetry);
	}

	public boolean shouldSuppressVanillaControls() {
		return isActive();
	}

	public int consumePendingServerExitUavId() {
		int out = pendingServerExitUavId;
		pendingServerExitUavId = -1;
		return out;
	}

	public static Optional<CameraFeedMode> feedModeForSpec(String specId) {
		if (specId == null) {
			return Optional.empty();
		}
		return switch (specId) {
			case UavAssetRegistry.ID_FPV_QUAD_10 -> Optional.of(CameraFeedMode.FPV_CAM);
			case UavAssetRegistry.ID_MAVIC_3T -> Optional.of(CameraFeedMode.MAVIC_GIMBAL);
			case UavAssetRegistry.ID_RQ20_PUMA -> Optional.of(CameraFeedMode.PUMA_GIMBAL);
			case UavAssetRegistry.ID_LANCET_3 -> Optional.of(CameraFeedMode.LANCET_NOSE);
			default -> Optional.empty();
		};
	}

	public static float[] zoomDivisors(CameraFeedMode mode) {
		if (mode == null) {
			return ZOOM_FPV;
		}
		return switch (mode) {
			case FPV_CAM -> ZOOM_FPV;
			case LANCET_NOSE -> ZOOM_LANCET;
			case PUMA_GIMBAL -> ZOOM_PUMA;
			case MAVIC_GIMBAL -> ZOOM_MAVIC;
		};
	}

	public static float fovFor(CameraFeedMode mode, int zoomIndex) {
		if (mode == null || mode == CameraFeedMode.FPV_CAM) {
			return BASE_FOV_FPV_DEG;
		}
		float[] table = zoomDivisors(mode);
		int idx = Math.clamp(zoomIndex, 0, table.length - 1);
		return Math.clamp(BASE_FOV_OPTIC_DEG / table[idx], 1.0f, 170.0f);
	}

	public float targetZoomFactor() {
		if (feedMode == null || feedMode == CameraFeedMode.FPV_CAM) {
			return 1.0f;
		}
		float[] table = zoomDivisors(feedMode);
		float maxZoom = table[table.length - 1];
		return Math.clamp(Float.isFinite(targetZoomFactor) ? targetZoomFactor : 1.0f, 1.0f, maxZoom);
	}

	public float currentZoomFactor() {
		if (feedMode == null || feedMode == CameraFeedMode.FPV_CAM) {
			return 1.0f;
		}
		float[] table = zoomDivisors(feedMode);
		float maxZoom = table[table.length - 1];
		return Math.clamp(Float.isFinite(smoothZoomFactor) ? smoothZoomFactor : 1.0f, 1.0f, maxZoom);
	}

	public float currentFovDeg() {
		if (feedMode == null || feedMode == CameraFeedMode.FPV_CAM) {
			return BASE_FOV_FPV_DEG;
		}
		return Math.clamp(BASE_FOV_OPTIC_DEG / currentZoomFactor(), 1.0f, 170.0f);
	}

	/**
	 * Advances 144 Hz log-space zoom smoothing (and FPV tilt damping) without snapping on {@code dtS <= 0}.
	 */
	public void stepZoomSmoothing(float dtS) {
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return;
		}
		float clampedDt = Math.min(dtS, 0.25f);
		float target = targetZoomFactor();
		if (feedMode == null || feedMode == CameraFeedMode.FPV_CAM) {
			smoothZoomFactor = 1.0f;
		} else {
			float cur = currentZoomFactor();
			float alpha = 1.0f - (float) Math.exp(-ZOOM_SMOOTH_RATE_HZ * (double) clampedDt);
			double logCur = Math.log(Math.max(1.0, cur));
			double logTarget = Math.log(Math.max(1.0, target));
			float next = (float) Math.exp(logCur + (logTarget - logCur) * alpha);
			if (Math.abs(next - target) < 1e-3f) {
				next = target;
			}
			smoothZoomFactor = next;
		}
		float tiltAlpha = 1.0f - (float) Math.exp(-FPV_TILT_SMOOTH_RATE_HZ * (double) clampedDt);
		smoothCamTiltDeg += (camTiltDeg - smoothCamTiltDeg) * tiltAlpha;
		if (Math.abs(smoothCamTiltDeg - camTiltDeg) < 1e-3f) {
			smoothCamTiltDeg = camTiltDeg;
		}
	}

	private static int nearestZoomIndex(float[] table, float zoom) {
		int bestIdx = 0;
		double bestDist = Double.POSITIVE_INFINITY;
		double logZ = Math.log(Math.max(1.0, zoom));
		for (int i = 0; i < table.length; i++) {
			double d = Math.abs(Math.log(Math.max(1.0, table[i])) - logZ);
			if (d < bestDist) {
				bestDist = d;
				bestIdx = i;
			}
		}
		return bestIdx;
	}

	public void attach(UavClientEntity uav) {
		if (uav == null) {
			return;
		}
		CameraFeedMode resolved = feedModeForSpec(uav.specId()).orElse(null);
		if (resolved == null) {
			return;
		}
		boolean sameUav = active && this.uavId == uav.uavId() && this.feedMode == resolved && !isImpactStaticHoldActive();
		this.impactStaticHoldRemainingS = 0.0f;
		this.frozenImpactPose = null;
		this.active = true;
		this.uavId = uav.uavId();
		this.pendingAttachUavId = -1;
		this.lastAttachedUavId = uav.uavId();
		this.pendingServerExitUavId = -1;
		if (sameUav) {
			return;
		}
		UavStateEntry curr = uav.currEntry();
		this.feedMode = resolved;
		this.zoomIndex = 0;
		this.targetZoomFactor = 1.0f;
		this.smoothZoomFactor = 1.0f;
		this.flirActive = false;
		this.acroMode = resolved == CameraFeedMode.FPV_CAM;
		this.nadirMode = false;
		this.groundLock = false;
		this.propwashShakeIntensity = 0.0f;
		this.diveBuffetIntensity = 0.0f;
		this.pendingYawRateAxis = 0.0f;
		this.pendingPitchRateAxis = 0.0f;
		this.lancetManualEngaged = resolved == CameraFeedMode.LANCET_NOSE
			&& curr.flightPhase() == UavFlightPhase.MANUAL_FPV_FLIGHT;
		this.liveForwardDown = false;
		this.liveBackwardDown = false;
		this.liveLeftDown = false;
		this.liveRightDown = false;
		this.liveClimbDown = false;
		this.liveDescendDown = false;
		boolean hasBatch = uav.hasStateBatch();
		boolean groundedIdle = curr.flightPhase() == UavFlightPhase.GROUNDED_IDLE;
		this.lastGroundedIdle = groundedIdle;
		Quaternionf initRot = InterpolationMath.chassisRotationYXZ(curr.yawRad(), curr.pitchRad(), curr.rollRad());
		this.lastServerBodyRot.set(initRot);
		switch (resolved) {
			case FPV_CAM -> {
				if (hasBatch) {
					float gPitchDeg = (float) Math.toDegrees(curr.gimbalPitchRad());
					this.camTiltDeg = (gPitchDeg >= FPV_MIN_CAM_TILT_DEG && gPitchDeg <= FPV_MAX_CAM_TILT_DEG)
						? gPitchDeg
						: FPV_DEFAULT_CAM_TILT_DEG;
				} else {
					this.camTiltDeg = FPV_DEFAULT_CAM_TILT_DEG;
				}
				this.gimbalYawRad = curr.yawRad();
				this.gimbalPitchRad = (float) Math.toRadians(this.camTiltDeg);
				float massKg = (curr.flags() & Sector0Flags.UAV_FLAG_FIBER_OPTIC) != 0
					? FPV_FIBER_MASS_KG
					: FPV_RADIO_MASS_KG;
				this.predictor.resetForFpvAttach(initRot, groundedIdle, massKg);
			}
			case MAVIC_GIMBAL -> {
				if (hasBatch) {
					float gPitchDeg = (float) Math.toDegrees(curr.gimbalPitchRad());
					this.camTiltDeg = (gPitchDeg >= MAVIC_MIN_PITCH_DEG && gPitchDeg <= MAVIC_MAX_PITCH_DEG)
						? gPitchDeg
						: MAVIC_DEFAULT_PITCH_DEG;
				} else {
					this.camTiltDeg = MAVIC_DEFAULT_PITCH_DEG;
				}
				this.nadirMode = this.camTiltDeg <= -88.0f;
				this.gimbalYawRad = curr.yawRad();
				this.gimbalPitchRad = (float) Math.toRadians(this.camTiltDeg);
				this.predictor.resetForMavicAttach(curr.yawRad(), this.camTiltDeg, groundedIdle);
			}
			case PUMA_GIMBAL -> {
				if (hasBatch) {
					this.gimbalYawRad = wrapAngleRad(curr.gimbalYawRad());
					this.gimbalPitchRad = clampPumaPitchRad(curr.gimbalPitchRad());
				} else {
					this.gimbalYawRad = wrapAngleRad(curr.yawRad());
					this.gimbalPitchRad = (float) Math.toRadians(PUMA_DEFAULT_PITCH_DEG);
				}
				this.camTiltDeg = (float) Math.toDegrees(this.gimbalPitchRad);
				this.predictor.reset();
			}
			case LANCET_NOSE -> {
				this.gimbalYawRad = wrapAngleRad(curr.yawRad());
				this.gimbalPitchRad = curr.pitchRad();
				this.camTiltDeg = 0.0f;
				this.predictor.reset();
			}
		}
		this.smoothCamTiltDeg = this.camTiltDeg;
	}

	public void detach() {
		detachLocal(false);
	}

	public void detachFromServer() {
		detachLocal(false);
	}

	private void detachWithServerNotify() {
		detachLocal(true);
	}

	private void detachLocal(boolean notifyServer) {
		boolean wasImpactHold = isImpactStaticHoldActive();
		if (notifyServer && this.active && this.uavId > 0 && !wasImpactHold) {
			this.pendingServerExitUavId = this.uavId;
		}
		this.active = false;
		this.uavId = -1;
		this.pendingAttachUavId = -1;
		this.impactStaticHoldRemainingS = 0.0f;
		this.frozenImpactPose = null;
		this.lastComputedPose = null;
		this.zoomIndex = 0;
		this.targetZoomFactor = 1.0f;
		this.smoothZoomFactor = 1.0f;
		this.smoothCamTiltDeg = FPV_DEFAULT_CAM_TILT_DEG;
		this.flirActive = false;
		this.acroMode = false;
		this.nadirMode = false;
		this.groundLock = false;
		this.propwashShakeIntensity = 0.0f;
		this.diveBuffetIntensity = 0.0f;
		this.pendingYawRateAxis = 0.0f;
		this.pendingPitchRateAxis = 0.0f;
		this.lancetManualEngaged = false;
		this.liveForwardDown = false;
		this.liveBackwardDown = false;
		this.liveLeftDown = false;
		this.liveRightDown = false;
		this.liveClimbDown = false;
		this.liveDescendDown = false;
		this.lastGroundedIdle = false;
		this.lastServerBodyRot.identity();
		this.predictor.reset();
	}

	public void reset() {
		detachLocal(false);
		this.lastAttachedUavId = -1;
		this.pendingServerExitUavId = -1;
		this.latestTelemetry = null;
		this.fpvSeq = 0;
		this.lastLocalHp = Float.NaN;
		this.lastLocalDetailedHp = Float.NaN;
	}

	public void setFlirActive(boolean requested) {
		if (!isActive() || !supportsFlir()) {
			this.flirActive = false;
			return;
		}
		this.flirActive = requested;
	}

	public boolean toggleFlir() {
		if (!isActive() || !supportsFlir()) {
			this.flirActive = false;
			return false;
		}
		this.flirActive = !this.flirActive;
		return this.flirActive;
	}

	public int adjustZoom(int delta) {
		if (!isActive() || delta == 0) {
			return zoomIndex;
		}
		if (feedMode == CameraFeedMode.FPV_CAM) {
			adjustFpvCamTilt(delta > 0 ? FPV_CAM_TILT_SCROLL_STEP_DEG : -FPV_CAM_TILT_SCROLL_STEP_DEG);
			return 0;
		}
		float[] table = zoomDivisors(feedMode);
		float maxZoom = table[table.length - 1];
		float step = (float) Math.pow(ZOOM_SCROLL_STEP_FACTOR, delta);
		targetZoomFactor = Math.clamp(targetZoomFactor() * step, 1.0f, maxZoom);
		if (targetZoomFactor < 1.02f) {
			targetZoomFactor = 1.0f;
		} else if (maxZoom - targetZoomFactor < 0.05f) {
			targetZoomFactor = maxZoom;
		}
		zoomIndex = nearestZoomIndex(table, targetZoomFactor);
		return zoomIndex;
	}

	public int cycleZoom() {
		if (!isActive()) {
			return zoomIndex;
		}
		float[] table = zoomDivisors(feedMode);
		if (table.length <= 1) {
			zoomIndex = 0;
			targetZoomFactor = 1.0f;
			return 0;
		}
		zoomIndex = (zoomIndex + 1) % table.length;
		targetZoomFactor = table[zoomIndex];
		return zoomIndex;
	}

	public boolean toggleAcroMode() {
		if (!isActive() || feedMode != CameraFeedMode.FPV_CAM) {
			return false;
		}
		acroMode = !acroMode;
		predictor.setAcroMode(acroMode, lastGroundedIdle, lastServerBodyRot);
		pendingYawRateAxis = 0.0f;
		pendingPitchRateAxis = 0.0f;
		return acroMode;
	}

	public boolean toggleNadirMode() {
		if (!isActive() || feedMode != CameraFeedMode.MAVIC_GIMBAL) {
			return false;
		}
		nadirMode = !nadirMode;
		camTiltDeg = nadirMode ? MAVIC_MIN_PITCH_DEG : MAVIC_DEFAULT_PITCH_DEG;
		gimbalPitchRad = (float) Math.toRadians(camTiltDeg);
		predictor.snapMavicPitchDeg(camTiltDeg);
		return nadirMode;
	}

	public boolean toggleGroundLock() {
		if (!isActive() || feedMode != CameraFeedMode.PUMA_GIMBAL) {
			return false;
		}
		groundLock = !groundLock;
		return groundLock;
	}

	public void onServerMessage(ServerMessage msg, ClientWorldState worldState) {
		if (msg == null) {
			return;
		}
		switch (msg) {
			case FpvLinkTelemetry tel -> {
				if (tel.uavId() <= 0) {
					if (!isImpactStaticHoldActive()) {
						this.latestTelemetry = tel;
						detachFromServer();
					}
				} else {
					this.latestTelemetry = tel;
					boolean same = isActive() && !isImpactStaticHoldActive() && this.uavId == tel.uavId();
					if (!same) {
						UavClientEntity uav = worldState != null
							? worldState.activeUav(tel.uavId()).orElse(null)
							: null;
						if (uav != null) {
							attach(uav);
						} else {
							this.pendingAttachUavId = tel.uavId();
						}
					}
				}
			}
			case UavSpawn spawn -> {
				if (this.pendingAttachUavId == spawn.uavId() && worldState != null) {
					UavClientEntity uav = worldState.activeUav(spawn.uavId()).orElse(null);
					if (uav != null) {
						attach(uav);
					}
				}
			}
			case UavDespawn despawn -> {
				if (despawn.uavId() == this.uavId) {
					if (this.active && despawn.warheadDetonated()) {
						enterImpactStaticHold(despawn);
					} else {
						detachFromServer();
					}
				} else if (despawn.uavId() == this.pendingAttachUavId) {
					detachFromServer();
				}
			}
			case MedicalState med -> {
				if (worldState != null && med.entityId() == worldState.localPlayerEntityId()) {
					float totalHp = totalZoneHp(med);
					boolean damaged = Float.isFinite(lastLocalHp) && totalHp + 1e-3f < lastLocalHp;
					lastLocalHp = totalHp;
					if (isActive() && (med.lifeState() != LifeStateKind.ALIVE || damaged)) {
						detachWithServerNotify();
					}
				}
			}
			case MedicalDetailedState det -> {
				if (worldState != null && det.entityId() == worldState.localPlayerEntityId()) {
					float totalHp = MedicalClientState.totalHp(det.zones());
					boolean damaged = Float.isFinite(lastLocalDetailedHp) && totalHp + 1e-3f < lastLocalDetailedHp;
					lastLocalDetailedHp = totalHp;
					if (isActive() && (det.lifeState() != LifeStateKind.ALIVE || damaged)) {
						detachWithServerNotify();
					}
				}
			}
			default -> {
			}
		}
	}

	public boolean reconcile(ClientWorldState worldState, float concussionIntensity01) {
		if (worldState == null) {
			if (isActive()) {
				detachWithServerNotify();
			}
			return false;
		}
		boolean seated = worldState.localSeat().isPresent();
		int localId = worldState.localPlayerEntityId();
		boolean incapacitated = localId != Integer.MIN_VALUE && (
			worldState.isEntityDead(localId)
				|| worldState.localMedical(localId).map(m -> m.lifeState() != LifeStateKind.ALIVE).orElse(false)
				|| worldState.localDetailedMedical()
					.filter(d -> d.entityId() == localId && d.lifeState() != LifeStateKind.ALIVE)
					.isPresent()
		);
		boolean concussed = Float.isFinite(concussionIntensity01)
			&& concussionIntensity01 >= FORCE_DETACH_CONCUSSION_THRESHOLD;

		if (!isActive() && pendingAttachUavId > 0 && !seated && !incapacitated && !concussed) {
			UavClientEntity pendingUav = worldState.activeUav(pendingAttachUavId).orElse(null);
			if (pendingUav != null) {
				attach(pendingUav);
			}
		}
		if (!isActive()) {
			return false;
		}
		if (seated || incapacitated || concussed) {
			detachWithServerNotify();
			return false;
		}
		if (isImpactStaticHoldActive()) {
			return true;
		}
		UavClientEntity uav = worldState.activeUav(uavId).orElse(null);
		if (uav == null || feedModeForSpec(uav.specId()).isEmpty()) {
			detachFromServer();
			return false;
		}
		return true;
	}

	/**
	 * Routes on-foot mouse movement (in screen degrees, matching MC sensitivity) directly into the
	 * active UAV camera or control axes without rotating the operator's physical head.
	 *
	 * @param yawDeltaDeg   positive = mouse moved right
	 * @param pitchDeltaDeg positive = mouse moved down
	 */
	public void consumeMouseDelta(double yawDeltaDeg, double pitchDeltaDeg) {
		if (!isActive() || !Double.isFinite(yawDeltaDeg) || !Double.isFinite(pitchDeltaDeg)) {
			return;
		}
		float dx = (float) yawDeltaDeg;
		float dy = (float) pitchDeltaDeg;
		switch (feedMode) {
			case PUMA_GIMBAL -> {
				if (!groundLock) {
					double sensScale = OpticsState.scopeSensitivityMultiplier(currentZoomFactor());
					float dYaw = (float) Math.toRadians(dx * sensScale);
					float dPitch = (float) Math.toRadians(dy * sensScale);
					gimbalYawRad = wrapAngleRad(gimbalYawRad - dYaw);
					gimbalPitchRad = clampPumaPitchRad(gimbalPitchRad - dPitch);
					camTiltDeg = (float) Math.toDegrees(gimbalPitchRad);
				}
			}
			case MAVIC_GIMBAL -> {
				predictor.consumeMavicMouseDelta(dx, dy, currentZoomFactor(), nadirMode);
				if (!nadirMode) {
					camTiltDeg = predictor.targetMavicPitchDeg();
					gimbalPitchRad = (float) Math.toRadians(camTiltDeg);
				}
			}
			case FPV_CAM -> {
				if (acroMode) {
					predictor.accumulateMouseDelta(dx, dy);
				} else {
					predictor.accumulateMouseDelta(dx, 0.0f);
					adjustFpvCamTilt(-dy * 0.25f);
				}
			}
			case LANCET_NOSE -> {
				if (Math.abs(dx) > 1e-4f || Math.abs(dy) > 1e-4f) {
					lancetManualEngaged = true;
				}
				pendingYawRateAxis = Math.clamp(pendingYawRateAxis + dx * 0.09f, -1.0f, 1.0f);
				// Server step_manual_lancet_kinematics adds pitch_in: positive raises nose, so mouse UP (-dy) -> +pitchAxis.
				pendingPitchRateAxis = Math.clamp(pendingPitchRateAxis - dy * 0.09f, -1.0f, 1.0f);
			}
		}
	}

	/**
	 * Computes 20 Hz {@code FpvControlInput} axes from smoothly ramped predictor state (updated at
	 * render framerate with tick-fallback when no render frame ran) or Lancet manual dive controls.
	 */
	public PilotControlAxes sampleAndConsumePilotAxes(
		UavClientEntity uav,
		boolean forwardDown,
		boolean backwardDown,
		boolean leftDown,
		boolean rightDown,
		boolean climbDown,
		boolean descendDown,
		float dtS
	) {
		setLiveKeyInputs(forwardDown, backwardDown, leftDown, rightDown, climbDown, descendDown);
		float safeDt = Float.isFinite(dtS) ? Math.clamp(dtS, 0.0f, 0.1f) : 0.05f;

		if (feedMode == CameraFeedMode.LANCET_NOSE) {
			float mouseYaw = pendingYawRateAxis;
			float mousePitch = pendingPitchRateAxis;
			pendingYawRateAxis *= 0.25f;
			pendingPitchRateAxis *= 0.25f;
			if (Math.abs(pendingYawRateAxis) < 0.01f) {
				pendingYawRateAxis = 0.0f;
			}
			if (Math.abs(pendingPitchRateAxis) < 0.01f) {
				pendingPitchRateAxis = 0.0f;
			}
			boolean anyKey = forwardDown || backwardDown || leftDown || rightDown || climbDown || descendDown;
			boolean anyMouse = Math.abs(mouseYaw) > 0.01f || Math.abs(mousePitch) > 0.01f;
			UavStateEntry curr = uav != null ? uav.currEntry() : null;
			boolean opticalLocked = curr != null && (
				curr.flightPhase() == UavFlightPhase.OPTICAL_TERMINAL_LOCK
					|| (curr.flags() & Sector0Flags.UAV_FLAG_OPTICAL_LOCK) != 0
			);
			if (opticalLocked) {
				lancetManualEngaged = false;
				return new PilotControlAxes(FLIGHT_MODE_STABILIZED, 0.7f, 0.0f, 0.0f, 0.0f, 0.0f, false);
			}
			if (curr != null && curr.flightPhase() == UavFlightPhase.MANUAL_FPV_FLIGHT) {
				lancetManualEngaged = true;
			}
			if (!lancetManualEngaged && !anyKey && !anyMouse) {
				return new PilotControlAxes(FLIGHT_MODE_STABILIZED, 0.7f, 0.0f, 0.0f, 0.0f, 0.0f, false);
			}
			lancetManualEngaged = true;
			float thr = forwardDown ? 1.0f : (backwardDown ? 0.4f : 0.7f);
			float rollKey = (rightDown ? 1.0f : 0.0f) - (leftDown ? 1.0f : 0.0f);
			float yaw = Math.clamp(mouseYaw + rollKey * 0.65f, -1.0f, 1.0f);
			float pitch = Math.clamp(mousePitch, -1.0f, 1.0f);
			return new PilotControlAxes(FLIGHT_MODE_STABILIZED, thr, pitch, rollKey, yaw, 0.0f, true);
		}

		if (feedMode == CameraFeedMode.PUMA_GIMBAL) {
			return new PilotControlAxes(FLIGHT_MODE_STABILIZED, 0.0f, 0.0f, 0.0f, 0.0f, camTiltDeg, false);
		}

		UavStateEntry curr = uav != null ? uav.currEntry() : null;
		boolean groundedIdle = curr != null && curr.flightPhase() == UavFlightPhase.GROUNDED_IDLE;
		boolean angularLocked = curr != null && isFpvLocalIntegrationLocked(curr.flightPhase());
		this.lastGroundedIdle = groundedIdle;

		if (feedMode == CameraFeedMode.FPV_CAM && acroMode) {
			if (!predictor.hasSteppedSinceLastTick()) {
				Quaternionf srvRot = curr != null
					? InterpolationMath.chassisRotationYXZ(curr.yawRad(), curr.pitchRad(), curr.rollRad())
					: null;
				predictor.stepAcroTickFallback(
					safeDt, forwardDown, backwardDown, leftDown, rightDown, groundedIdle, angularLocked, srvRot
				);
			}
			float thr = predictor.throttle01();
			float yaw = predictor.yawAxis();
			float roll = predictor.consumeTickAvgRoll();
			float pitch = predictor.consumeTickAvgPitch();
			predictor.resetTickAccumulators();
			return new PilotControlAxes(FLIGHT_MODE_ACRO, thr, pitch, roll, yaw, camTiltDeg, true);
		}

		if (feedMode == CameraFeedMode.MAVIC_GIMBAL) {
			float serverYaw = curr != null ? curr.yawRad() : predictor.targetMavicYawRad();
			boolean forceSnapYaw = curr != null && curr.flightPhase() == UavFlightPhase.FAILSAFE_RTH_OR_HOVER;
			if (!predictor.hasSteppedSinceLastTick()) {
				predictor.stepMavic(
					safeDt, forwardDown, backwardDown, leftDown, rightDown,
					climbDown, descendDown, groundedIdle, serverYaw, nadirMode, forceSnapYaw
				);
			} else {
				predictor.refreshMavicYawCommand(serverYaw, groundedIdle, forceSnapYaw);
			}
			float fwd = predictor.forwardAxis();
			float str = predictor.strafeAxis();
			float vert = predictor.verticalAxis();
			float yaw = predictor.stabYawAxis();
			predictor.resetTickAccumulators();
			return new PilotControlAxes(
				FLIGHT_MODE_HOVER_RECON,
				vert,
				fwd,
				str,
				yaw,
				nadirMode ? MAVIC_MIN_PITCH_DEG : camTiltDeg,
				true
			);
		}

		// Smooth Stabilized FPV mode.
		if (!predictor.hasSteppedSinceLastTick()) {
			predictor.stepStabilizedTickFallback(
				safeDt, forwardDown, backwardDown, leftDown, rightDown, climbDown, descendDown, groundedIdle
			);
		}
		float fwd = predictor.forwardAxis();
		float str = predictor.strafeAxis();
		float vert = predictor.verticalAxis();
		float yaw = predictor.consumeTickAvgStabYaw();
		predictor.resetTickAccumulators();
		return new PilotControlAxes(FLIGHT_MODE_STABILIZED, vert, fwd, str, yaw, camTiltDeg, true);
	}

	public Optional<CameraPose> computeCameraPose(
		ClientWorldState worldState,
		UavAssetRegistry uavAssets,
		long frameTimeNs,
		float dtS,
		CameraShakeController shakeController
	) {
		if (!isActive() || worldState == null) {
			return Optional.empty();
		}
		if (isImpactStaticHoldActive()) {
			CameraPose pose = frozenImpactPose;
			if (!tickImpactStaticHold(dtS)) {
				return Optional.empty();
			}
			return Optional.of(pose);
		}
		UavClientEntity uav = worldState.activeUav(uavId).orElse(null);
		if (uav == null) {
			return Optional.empty();
		}
		UavSnapshotBracket bracket = uav.sampleAtFrameNs(frameTimeNs);
		UavStateEntry prev = bracket.prev();
		UavStateEntry curr = bracket.next();
		float alpha = bracket.alpha();

		double x = InterpolationMath.lerp(prev.pos()[0], curr.pos()[0], alpha);
		double y = InterpolationMath.lerp(prev.pos()[1], curr.pos()[1], alpha);
		double z = InterpolationMath.lerp(prev.pos()[2], curr.pos()[2], alpha);
		Quaternionf prevRot = InterpolationMath.chassisRotationYXZ(prev.yawRad(), prev.pitchRad(), prev.rollRad());
		Quaternionf nextRot = InterpolationMath.chassisRotationYXZ(curr.yawRad(), curr.pitchRad(), curr.rollRad());
		Quaternionf serverBodyRot = new Quaternionf(prevRot).slerp(nextRot, alpha).normalize();
		float serverYawRad = InterpolationMath.lerpAngleRad(prev.yawRad(), curr.yawRad(), alpha);
		float gimbalYawInterp = InterpolationMath.lerpAngleRad(prev.gimbalYawRad(), curr.gimbalYawRad(), alpha);
		float gimbalPitchInterp = InterpolationMath.lerpAngleRad(prev.gimbalPitchRad(), curr.gimbalPitchRad(), alpha);
		float vx = InterpolationMath.lerp(prev.vel()[0], curr.vel()[0], alpha);
		float vy = InterpolationMath.lerp(prev.vel()[1], curr.vel()[1], alpha);
		float vz = InterpolationMath.lerp(prev.vel()[2], curr.vel()[2], alpha);
		float propRpm = InterpolationMath.lerp(prev.propRpm(), curr.propRpm(), alpha);

		UavStateEntry latest = uav.currEntry();
		boolean groundedIdle = latest.flightPhase() == UavFlightPhase.GROUNDED_IDLE;
		boolean fpvAngularLocked = isFpvLocalIntegrationLocked(curr.flightPhase())
			|| isFpvLocalIntegrationLocked(latest.flightPhase());
		this.lastGroundedIdle = groundedIdle;
		this.lastServerBodyRot.set(serverBodyRot);

		if (feedMode == CameraFeedMode.FPV_CAM) {
			float massKg = (curr.flags() & Sector0Flags.UAV_FLAG_FIBER_OPTIC) != 0
				? FPV_FIBER_MASS_KG
				: FPV_RADIO_MASS_KG;
			predictor.setMassKg(massKg);
		}

		if (Float.isFinite(dtS) && dtS > 0.0f) {
			if (feedMode == CameraFeedMode.FPV_CAM) {
				if (acroMode) {
					predictor.stepAcro(
						dtS, liveForwardDown, liveBackwardDown, liveLeftDown, liveRightDown,
						groundedIdle, fpvAngularLocked, serverBodyRot
					);
				} else {
					predictor.stepStabilized(
						dtS, liveForwardDown, liveBackwardDown, liveLeftDown, liveRightDown,
						liveClimbDown, liveDescendDown, groundedIdle
					);
				}
			} else if (feedMode == CameraFeedMode.MAVIC_GIMBAL) {
				// Close Mavic yaw P-controller feedback against latest unbuffered server yaw (not 85 ms jitter-buffered bracket).
				boolean forceSnap = latest.flightPhase() == UavFlightPhase.FAILSAFE_RTH_OR_HOVER;
				predictor.stepMavic(
					dtS, liveForwardDown, liveBackwardDown, liveLeftDown, liveRightDown,
					liveClimbDown, liveDescendDown, groundedIdle, latest.yawRad(), nadirMode, forceSnap
				);
			}
		}

		stepZoomSmoothing(dtS);
		float dAng = Math.abs(wrapAngleRad(curr.yawRad() - prev.yawRad()))
			+ Math.abs(wrapAngleRad(curr.pitchRad() - prev.pitchRad()))
			+ Math.abs(wrapAngleRad(curr.rollRad() - prev.rollRad()));
		float angRateNorm = Math.clamp(dAng / 0.25f, 0.0f, 1.0f);
		float speedMps = (float) Math.sqrt(vx * vx + vy * vy + vz * vz);
		float sqrtZoom = (float) Math.sqrt(Math.max(1.0f, currentZoomFactor()));

		updateFlightFeel(speedMps, vy, propRpm, angRateNorm, sqrtZoom);

		ShakeOffset shake = shakeController != null
			? shakeController.sampleUavShake(dtS, propwashShakeIntensity, diveBuffetIntensity)
			: ShakeOffset.ZERO;

		float effectiveMavicYawRad = (feedMode == CameraFeedMode.MAVIC_GIMBAL && predictor.hasMavicYawInitialized())
			? predictor.predictedMavicYawRad()
			: serverYawRad;
		Quaternionf bodyRot;
		if (feedMode == CameraFeedMode.FPV_CAM && acroMode && predictor.hasOrientationInitialized()) {
			bodyRot = predictor.bodyOrientation(new Quaternionf());
		} else if (feedMode == CameraFeedMode.MAVIC_GIMBAL) {
			// Stabilized gimbal eye follows level Mavic yaw only so body pitch/roll tilts never jerk eye position.
			bodyRot = new Quaternionf().rotationY(effectiveMavicYawRad);
		} else {
			bodyRot = serverBodyRot;
		}
		Vector3f localEyeM = resolveCameraBoneOffsetMeters(uav.specId(), uavAssets);
		bodyRot.transform(localEyeM);
		double eyeX = x + localEyeM.x;
		double eyeY = y + localEyeM.y;
		double eyeZ = z + localEyeM.z;

		float fovDeg = currentFovDeg();
		float outYawDeg;
		float outPitchDeg;
		float outRollDeg;

		switch (feedMode) {
			case FPV_CAM -> {
				Quaternionf qCam = new Quaternionf(bodyRot)
					.rotateX((float) Math.toRadians(smoothCamTiltDeg));
				if (!shake.isZero()) {
					qCam.rotateYXZ(
						(float) Math.toRadians(-shake.yawDeg()),
						(float) Math.toRadians(-shake.pitchDeg()),
						(float) Math.toRadians(shake.rollDeg())
					);
				}
				Vector3f euler = qCam.getEulerAnglesYXZ(new Vector3f());
				outYawDeg = InterpolationMath.wrapDegrees(180.0f - (float) Math.toDegrees(euler.y));
				outPitchDeg = Float.isFinite(euler.x) ? (float) -Math.toDegrees(euler.x) : 0.0f;
				outRollDeg = InterpolationMath.wrapDegrees((float) Math.toDegrees(euler.z));
			}
			case LANCET_NOSE -> {
				Quaternionf qCam = new Quaternionf(bodyRot);
				if (!shake.isZero()) {
					float invZ = 1.0f / sqrtZoom;
					qCam.rotateYXZ(
						(float) Math.toRadians(-shake.yawDeg() * invZ),
						(float) Math.toRadians(-shake.pitchDeg() * invZ),
						(float) Math.toRadians(shake.rollDeg() * invZ)
					);
				}
				Vector3f euler = qCam.getEulerAnglesYXZ(new Vector3f());
				outYawDeg = InterpolationMath.wrapDegrees(180.0f - (float) Math.toDegrees(euler.y));
				outPitchDeg = Float.isFinite(euler.x) ? (float) -Math.toDegrees(euler.x) : 0.0f;
				outRollDeg = InterpolationMath.wrapDegrees((float) Math.toDegrees(euler.z));
			}
			case PUMA_GIMBAL -> {
				if (groundLock) {
					gimbalYawRad = gimbalYawInterp;
					gimbalPitchRad = gimbalPitchInterp;
					camTiltDeg = (float) Math.toDegrees(gimbalPitchRad);
				}
				float invZ = 1.0f / sqrtZoom;
				outYawDeg = InterpolationMath.wrapDegrees(180.0f - (float) Math.toDegrees(gimbalYawRad) + shake.yawDeg() * invZ);
				outPitchDeg = Math.clamp((float) -Math.toDegrees(gimbalPitchRad) + shake.pitchDeg() * invZ, -89.95f, 89.95f);
				outRollDeg = 0.0f;
			}
			case MAVIC_GIMBAL -> {
				float invZ = 1.0f / sqrtZoom;
				float targetPitchDeg = predictor.hasMavicYawInitialized()
					? predictor.smoothMavicPitchDeg()
					: (nadirMode ? MAVIC_MIN_PITCH_DEG : camTiltDeg);
				outYawDeg = InterpolationMath.wrapDegrees(180.0f - (float) Math.toDegrees(effectiveMavicYawRad) + shake.yawDeg() * invZ);
				outPitchDeg = Math.clamp(-targetPitchDeg + shake.pitchDeg() * invZ, -89.95f, 90.0f);
				outRollDeg = 0.0f;
			}
			default -> {
				Vector3f euler = serverBodyRot.getEulerAnglesYXZ(new Vector3f());
				outYawDeg = InterpolationMath.wrapDegrees(180.0f - (float) Math.toDegrees(euler.y));
				outPitchDeg = (float) -Math.toDegrees(euler.x);
				outRollDeg = InterpolationMath.wrapDegrees((float) Math.toDegrees(euler.z));
			}
		}

		CameraPose pose = new CameraPose(eyeX, eyeY, eyeZ, outYawDeg, outPitchDeg, outRollDeg, fovDeg);
		this.lastComputedPose = pose;
		return Optional.of(pose);
	}

	private void enterImpactStaticHold(UavDespawn despawn) {
		CameraPose ref = this.lastComputedPose;
		float yawDeg = ref != null ? ref.yawDeg() : InterpolationMath.wrapDegrees(180.0f - (float) Math.toDegrees(gimbalYawRad));
		float pitchDeg = ref != null ? ref.pitchDeg() : 0.0f;
		float rollDeg = ref != null ? ref.rollDeg() : 0.0f;
		float fovDeg = ref != null ? ref.fovDeg() : currentFovDeg();
		double[] dp = despawn.pos();
		double ax = (dp != null && dp.length >= 3 && Double.isFinite(dp[0])) ? dp[0] : (ref != null ? ref.x() : 0.0);
		double ay = (dp != null && dp.length >= 3 && Double.isFinite(dp[1])) ? dp[1] : (ref != null ? ref.y() : 0.0);
		double az = (dp != null && dp.length >= 3 && Double.isFinite(dp[2])) ? dp[2] : (ref != null ? ref.z() : 0.0);
		// Pull camera back ~1.35 m along -forward (plus slight upward clearance) so blast flash/smoke stays visible.
		double yawRad = Math.toRadians(yawDeg);
		double pitchRad = Math.toRadians(pitchDeg);
		double cosP = Math.cos(pitchRad);
		double fwdX = -Math.sin(yawRad) * cosP;
		double fwdY = -Math.sin(pitchRad);
		double fwdZ = Math.cos(yawRad) * cosP;
		double holdX = ax - fwdX * 1.35;
		double holdY = Math.max(ay + 0.25, ay - fwdY * 1.35);
		double holdZ = az - fwdZ * 1.35;
		this.frozenImpactPose = new CameraPose(holdX, holdY, holdZ, yawDeg, pitchDeg, rollDeg, fovDeg);
		this.impactStaticHoldRemainingS = IMPACT_STATIC_HOLD_DURATION_S;
		this.liveForwardDown = false;
		this.liveBackwardDown = false;
		this.liveLeftDown = false;
		this.liveRightDown = false;
		this.liveClimbDown = false;
		this.liveDescendDown = false;
	}

	private void updateFlightFeel(
		float speedMps,
		float velYMps,
		float propRpm,
		float angRateNorm,
		float sqrtZoom
	) {
		switch (feedMode) {
			case FPV_CAM -> {
				float rpmNorm = Math.clamp((propRpm - 2200.0f) / 4300.0f, 0.0f, 1.0f);
				float thrBoost = acroMode ? Math.max(rpmNorm, predictor.throttle01()) : rpmNorm;
				propwashShakeIntensity = Math.clamp(
					0.08f + 0.42f * thrBoost + 0.35f * Math.clamp(speedMps / 34.0f, 0.0f, 1.0f) + 0.25f * angRateNorm,
					0.0f, 1.0f
				);
				diveBuffetIntensity = (speedMps > 24.0f && velYMps < -6.0f)
					? Math.clamp(((speedMps - 24.0f) / 14.0f) * Math.min(1.0f, -velYMps / 15.0f) * 0.45f, 0.0f, 0.55f)
					: 0.0f;
			}
			case LANCET_NOSE -> {
				propwashShakeIntensity = Math.clamp(
					0.06f + 0.22f * Math.clamp(speedMps / 50.0f, 0.0f, 1.0f) + 0.16f * angRateNorm,
					0.0f, 0.50f
				);
				diveBuffetIntensity = speedMps > 50.0f
					? Math.clamp((speedMps - 50.0f) / 33.0f, 0.0f, 1.0f)
					: 0.0f;
			}
			case MAVIC_GIMBAL -> {
				propwashShakeIntensity = Math.clamp(
					(0.04f + 0.12f * Math.clamp(speedMps / 18.0f, 0.0f, 1.0f)) / sqrtZoom,
					0.0f, 0.25f
				);
				diveBuffetIntensity = 0.0f;
			}
			case PUMA_GIMBAL -> {
				propwashShakeIntensity = Math.clamp(
					(0.03f + 0.10f * Math.clamp(speedMps / 22.0f, 0.0f, 1.0f)) / sqrtZoom,
					0.0f, 0.20f
				);
				diveBuffetIntensity = 0.0f;
			}
		}
	}

	private static Vector3f resolveCameraBoneOffsetMeters(String specId, UavAssetRegistry uavAssets) {
		String boneName;
		float[] fallbackU;
		switch (specId) {
			case UavAssetRegistry.ID_FPV_QUAD_10 -> {
				boneName = "fpv_cam";
				fallbackU = EYE_FPV_U;
			}
			case UavAssetRegistry.ID_LANCET_3 -> {
				boneName = "camera_nose";
				fallbackU = EYE_LANCET_U;
			}
			case UavAssetRegistry.ID_RQ20_PUMA -> {
				boneName = "gimbal_pitch";
				fallbackU = EYE_PUMA_U;
			}
			case UavAssetRegistry.ID_MAVIC_3T -> {
				boneName = "gimbal_pitch";
				fallbackU = EYE_MAVIC_U;
			}
			default -> {
				return new Vector3f();
			}
		}
		float invU = 1.0f / UavAssetRegistry.UAV_UNITS_PER_METER;
		float[] pivot = fallbackU;
		if (uavAssets != null) {
			UavAssets assets = uavAssets.tryGet(specId).orElse(null);
			if (assets != null) {
				invU = 1.0f / Math.max(assets.unitsPerMeter(), 1.0f);
				GeoBone bone = assets.geo().findBone(boneName).orElse(null);
				if (bone != null) {
					pivot = bone.pivot();
				}
			}
		}
		// Match Bedrock X-mirror convention used across EquipmentWorldRenderer & UavWorldRenderer.
		return new Vector3f(-pivot[0] * invU, pivot[1] * invU, pivot[2] * invU);
	}

	private static boolean isFpvLocalIntegrationLocked(UavFlightPhase phase) {
		return phase == UavFlightPhase.GROUNDED_IDLE
			|| phase == UavFlightPhase.FAILSAFE_RTH_OR_HOVER
			|| phase == UavFlightPhase.BURNING_SPIRAL;
	}

	private static float clampPumaPitchRad(float pitchRad) {
		float minR = (float) Math.toRadians(PUMA_MIN_PITCH_DEG);
		float maxR = (float) Math.toRadians(PUMA_MAX_PITCH_DEG);
		return Float.isFinite(pitchRad) ? Math.clamp(pitchRad, minR, maxR) : (float) Math.toRadians(PUMA_DEFAULT_PITCH_DEG);
	}

	private static float totalZoneHp(MedicalState med) {
		float sum = 0.0f;
		for (ZoneHealthEntry z : med.zones()) {
			if (Float.isFinite(z.hp())) {
				sum += z.hp();
			}
		}
		return sum;
	}

	private static float wrapAngleRad(float angle) {
		if (!Float.isFinite(angle)) {
			return 0.0f;
		}
		double wrapped = ((double) angle + Math.PI) % (2.0 * Math.PI);
		if (wrapped < 0.0) {
			wrapped += 2.0 * Math.PI;
		}
		return (float) (wrapped - Math.PI);
	}
}

package com.sector0.client.uav;

import org.joml.Quaternionf;

/**
 * Pure-Java 128 Hz render-frame flight predictor implementing {@code FPVtoMinecraft} Mode-2 Acro
 * feel (Betaflight {@code bfRate} curve + 40 ms 1st-order angular inertia LPF, sticky throttle,
 * spring-centered yaw, body-local quaternion integration with soft server slerp reconciliation),
 * smooth Stabilized FPV mode, and zoom-scaled DJI Mavic 3T local yaw / gimbal smoothing.
 */
public final class FpvFlightPredictor {
	public static final float DEFAULT_RC_RATE = 1.15f;
	public static final float DEFAULT_SUPER_RATE = 0.67f;
	public static final float DEFAULT_EXPO = 0.0f;

	public static final float ANGULAR_INERTIA_TAU_S = 0.04f;
	public static final float MAX_SUBSTEP_DT_S = 1.0f / 128.0f;
	public static final float REFERENCE_MASS_KG = 1.05f;
	public static final float MIN_MASS_KG = 0.25f;

	public static final float THROTTLE_RAMP_SPEED = 0.40f;
	public static final float YAW_RAMP_SPEED = 2.0f;
	public static final float YAW_DECAY_SPEED = 3.5f;
	public static final float MOUSE_AXIS_SCALE = 0.067f;
	public static final float DEFAULT_AIRBORNE_THROTTLE = 0.45f;
	public static final float AUTO_ARM_THROTTLE_THRESHOLD = 0.10f;

	public static final float STAB_MOVE_RAMP_SPEED = 3.5f;
	public static final float STAB_MOVE_DECAY_SPEED = 5.0f;
	public static final float MAVIC_CLIMB_RAMP_SPEED = 3.5f;
	public static final float MAVIC_CLIMB_DECAY_SPEED = 5.5f;

	public static final float RECONCILE_STEADY_TAU_S = 0.14f;
	public static final float RECONCILE_FAST_TAU_S = 0.045f;
	public static final float FAST_RECONCILE_ERROR_RAD = (float) Math.toRadians(15.0);

	public static final float MAVIC_LOOK_SENS_DEG_PER_DEG = 0.55f;
	public static final float MAVIC_GIMBAL_SMOOTH_TAU_S = 0.035f;
	public static final float MAVIC_YAW_KP_INV_DEG = 26.0f;
	public static final float MAVIC_MAX_YAW_LEAD_RAD = (float) Math.toRadians(60.0);

	private static final float ACRO_MOUSE_SMOOTH_TAU_S = 0.008f;
	private static final float MAX_RAW_MOUSE_PULSE_AXIS = 4.0f;
	private static final float STAB_YAW_SMOOTH_TAU_S = 0.035f;
	private static final float REFERENCE_FRAME_DT_S = 1.0f / 60.0f;
	private static final float MAVIC_IDLE_RECONCILE_DELAY_S = 0.35f;
	private static final float MAVIC_IDLE_RECONCILE_TAU_S = 0.40f;
	private static final float MAVIC_FAST_RECONCILE_RAD = (float) Math.toRadians(20.0);

	private float massKg = REFERENCE_MASS_KG;
	private boolean acroMode = true;
	private boolean mavicMode;
	private boolean motorsArmed;

	// Mode-2 Acro stick state
	private float throttle01;
	private float yawAxis;
	private float rollAxisRaw;
	private float pitchAxisRaw;
	private float rollAxis;
	private float pitchAxis;

	// Smooth Stabilized / Mavic stick state
	private float forwardAxis;
	private float strafeAxis;
	private float verticalAxis;
	private float stabYawAxisRaw;
	private float stabYawAxis;

	// 40 ms angular inertia LPF state (deg/s)
	private float smoothYawRate;
	private float smoothPitchRate;
	private float smoothRollRate;

	// Predicted body quaternion (Acro)
	private final Quaternionf bodyOrientation = new Quaternionf();
	private final Quaternionf tmpDeltaQ = new Quaternionf();
	private boolean orientationInitialized;

	// Render-frame mouse accumulators and 20 Hz tick weighted averages
	private float pendingMouseDxDeg;
	private float pendingMouseDyDeg;
	private float tickRollWeightedSum;
	private float tickPitchWeightedSum;
	private float tickStabYawWeightedSum;
	private float tickAccumDtS;

	// DJI Mavic local yaw & gimbal pitch prediction
	private float targetMavicYawRad;
	private float predictedMavicYawRad;
	private float lastServerMavicYawRad;
	private boolean mavicYawInitialized;
	private float targetMavicPitchDeg = UavCameraState.MAVIC_DEFAULT_PITCH_DEG;
	private float smoothMavicPitchDeg = UavCameraState.MAVIC_DEFAULT_PITCH_DEG;
	private float mavicMouseIdleS;

	/**
	 * Betaflight angular rate curve (deg/s), matching {@code FPVtoMinecraft} and Rust
	 * {@code quad_flight::bf_rate} verbatim.
	 */
	public static float bfRate(float input, float rcRate, float superRate, float expo) {
		if (!Float.isFinite(input) || !Float.isFinite(rcRate)
			|| !Float.isFinite(superRate) || !Float.isFinite(expo)) {
			return 0.0f;
		}
		float absIn = Math.abs(input);
		float rc = rcRate;
		if (rc > 2.0f) {
			rc += 14.54f * (rc - 2.0f);
		}
		float x = input;
		if (expo != 0.0f) {
			x = x * absIn * absIn * absIn * expo + x * (1.0f - expo);
		}
		float angleRate = 200.0f * rc * x;
		if (superRate != 0.0f) {
			float superFactor = 1.0f / Math.clamp(1.0f - absIn * superRate, 0.01f, 1.0f);
			angleRate *= superFactor;
		}
		return angleRate;
	}

	public static float massInertiaScale(float massKg) {
		float safeMass = Float.isFinite(massKg) ? Math.max(MIN_MASS_KG, massKg) : REFERENCE_MASS_KG;
		return (float) Math.sqrt(REFERENCE_MASS_KG / safeMass);
	}

	public static float moveToward(float current, float target, float maxDelta) {
		if (!Float.isFinite(current) || !Float.isFinite(target) || !Float.isFinite(maxDelta) || maxDelta <= 0.0f) {
			return Float.isFinite(current) ? current : 0.0f;
		}
		float diff = target - current;
		if (Math.abs(diff) <= maxDelta) {
			return target;
		}
		return current + Math.copySign(maxDelta, diff);
	}

	public void resetForFpvAttach(Quaternionf initialOrientation, boolean groundedIdle, float massKg) {
		reset();
		this.acroMode = true;
		this.mavicMode = false;
		this.massKg = Float.isFinite(massKg) ? Math.max(MIN_MASS_KG, massKg) : REFERENCE_MASS_KG;
		this.throttle01 = groundedIdle ? 0.0f : DEFAULT_AIRBORNE_THROTTLE;
		this.motorsArmed = !groundedIdle;
		if (initialOrientation != null) {
			this.bodyOrientation.set(initialOrientation).normalize();
			this.orientationInitialized = true;
		}
	}

	public void resetForMavicAttach(float initialYawRad, float initialGimbalPitchDeg, boolean groundedIdle) {
		reset();
		this.acroMode = false;
		this.mavicMode = true;
		this.motorsArmed = !groundedIdle;
		float wrappedYaw = wrapAngleRad(initialYawRad);
		this.targetMavicYawRad = wrappedYaw;
		this.predictedMavicYawRad = wrappedYaw;
		this.lastServerMavicYawRad = wrappedYaw;
		this.mavicYawInitialized = true;
		float clampedPitch = Math.clamp(
			Float.isFinite(initialGimbalPitchDeg) ? initialGimbalPitchDeg : UavCameraState.MAVIC_DEFAULT_PITCH_DEG,
			UavCameraState.MAVIC_MIN_PITCH_DEG,
			UavCameraState.MAVIC_MAX_PITCH_DEG
		);
		this.targetMavicPitchDeg = clampedPitch;
		this.smoothMavicPitchDeg = clampedPitch;
	}

	public void reset() {
		this.massKg = REFERENCE_MASS_KG;
		this.acroMode = true;
		this.mavicMode = false;
		this.motorsArmed = false;
		this.throttle01 = 0.0f;
		this.yawAxis = 0.0f;
		this.rollAxisRaw = 0.0f;
		this.pitchAxisRaw = 0.0f;
		this.rollAxis = 0.0f;
		this.pitchAxis = 0.0f;
		this.forwardAxis = 0.0f;
		this.strafeAxis = 0.0f;
		this.verticalAxis = 0.0f;
		this.stabYawAxisRaw = 0.0f;
		this.stabYawAxis = 0.0f;
		this.smoothYawRate = 0.0f;
		this.smoothPitchRate = 0.0f;
		this.smoothRollRate = 0.0f;
		this.bodyOrientation.identity();
		this.orientationInitialized = false;
		clearMouseAndTickAccumulators();
		this.targetMavicYawRad = 0.0f;
		this.predictedMavicYawRad = 0.0f;
		this.lastServerMavicYawRad = 0.0f;
		this.mavicYawInitialized = false;
		this.targetMavicPitchDeg = UavCameraState.MAVIC_DEFAULT_PITCH_DEG;
		this.smoothMavicPitchDeg = UavCameraState.MAVIC_DEFAULT_PITCH_DEG;
		this.mavicMouseIdleS = 0.0f;
	}

	public void setMassKg(float massKg) {
		this.massKg = Float.isFinite(massKg) ? Math.max(MIN_MASS_KG, massKg) : REFERENCE_MASS_KG;
	}

	public void setAcroMode(boolean acro, boolean groundedIdle, Quaternionf serverOrientation) {
		this.acroMode = acro;
		this.mavicMode = false;
		if (acro) {
			this.throttle01 = groundedIdle ? 0.0f : DEFAULT_AIRBORNE_THROTTLE;
			this.smoothYawRate = 0.0f;
			this.smoothPitchRate = 0.0f;
			this.smoothRollRate = 0.0f;
			if (serverOrientation != null) {
				this.bodyOrientation.set(serverOrientation).normalize();
				this.orientationInitialized = true;
			}
		} else {
			this.forwardAxis = 0.0f;
			this.strafeAxis = 0.0f;
			this.verticalAxis = 0.0f;
			this.stabYawAxisRaw = 0.0f;
			this.stabYawAxis = 0.0f;
		}
		this.yawAxis = 0.0f;
		this.rollAxisRaw = 0.0f;
		this.pitchAxisRaw = 0.0f;
		this.rollAxis = 0.0f;
		this.pitchAxis = 0.0f;
		clearMouseAndTickAccumulators();
	}

	public boolean isAcroMode() {
		return acroMode && !mavicMode;
	}

	public boolean isMotorsArmed() {
		return motorsArmed;
	}

	public void setMotorsArmed(boolean armed) {
		this.motorsArmed = armed;
	}

	public boolean toggleMotorsArmed() {
		this.motorsArmed = !this.motorsArmed;
		return this.motorsArmed;
	}

	public float throttle01() {
		return throttle01;
	}

	public void setThrottle01(float throttle01) {
		this.throttle01 = Float.isFinite(throttle01)
			? Math.clamp(throttle01, 0.0f, 1.0f)
			: DEFAULT_AIRBORNE_THROTTLE;
	}

	public float smoothYawRateDegS() {
		return smoothYawRate;
	}

	public float smoothPitchRateDegS() {
		return smoothPitchRate;
	}

	public float smoothRollRateDegS() {
		return smoothRollRate;
	}

	public Quaternionf bodyOrientation(Quaternionf dest) {
		Quaternionf out = dest != null ? dest : new Quaternionf();
		return out.set(bodyOrientation);
	}

	public boolean hasOrientationInitialized() {
		return orientationInitialized;
	}

	public boolean hasMavicYawInitialized() {
		return mavicYawInitialized;
	}

	public float targetMavicYawRad() {
		return targetMavicYawRad;
	}

	public float predictedMavicYawRad() {
		return predictedMavicYawRad;
	}

	public float targetMavicPitchDeg() {
		return targetMavicPitchDeg;
	}

	public float smoothMavicPitchDeg() {
		return smoothMavicPitchDeg;
	}

	public void snapMavicPitchDeg(float pitchDeg) {
		float clamped = Math.clamp(
			Float.isFinite(pitchDeg) ? pitchDeg : UavCameraState.MAVIC_DEFAULT_PITCH_DEG,
			UavCameraState.MAVIC_MIN_PITCH_DEG,
			UavCameraState.MAVIC_MAX_PITCH_DEG
		);
		this.targetMavicPitchDeg = clamped;
		this.smoothMavicPitchDeg = clamped;
	}

	public void accumulateMouseDelta(float dxDeg, float dyDeg) {
		if (Float.isFinite(dxDeg)) {
			pendingMouseDxDeg += dxDeg;
		}
		if (Float.isFinite(dyDeg)) {
			pendingMouseDyDeg += dyDeg;
		}
	}

	/**
	 * Applies zoom-scaled mouse delta directly into DJI Mavic target yaw and gimbal pitch.
	 * Both axes scale linearly by {@code 1.0f / currentZoomFactor()}.
	 */
	public void consumeMavicMouseDelta(float dxDeg, float dyDeg, float zoomFactor, boolean nadirMode) {
		if (!Float.isFinite(dxDeg) || !Float.isFinite(dyDeg)) {
			return;
		}
		float safeZoom = Float.isFinite(zoomFactor) ? Math.max(1.0f, zoomFactor) : 1.0f;
		float sensScale = 1.0f / safeZoom;
		float scaledDxDeg = dxDeg * sensScale * MAVIC_LOOK_SENS_DEG_PER_DEG;
		float scaledDyDeg = dyDeg * sensScale * MAVIC_LOOK_SENS_DEG_PER_DEG;

		if (Math.abs(dxDeg) > 1e-5f) {
			float rawTargetYaw = wrapAngleRad(targetMavicYawRad - (float) Math.toRadians(scaledDxDeg));
			float lead = Math.clamp(
				wrapAngleRad(rawTargetYaw - lastServerMavicYawRad),
				-MAVIC_MAX_YAW_LEAD_RAD,
				MAVIC_MAX_YAW_LEAD_RAD
			);
			targetMavicYawRad = wrapAngleRad(lastServerMavicYawRad + lead);
			mavicMouseIdleS = 0.0f;
		}
		if (!nadirMode && Math.abs(dyDeg) > 1e-5f) {
			targetMavicPitchDeg = Math.clamp(
				targetMavicPitchDeg - scaledDyDeg,
				UavCameraState.MAVIC_MIN_PITCH_DEG,
				UavCameraState.MAVIC_MAX_PITCH_DEG
			);
		}
	}

	/**
	 * Advances Mode-2 Acro state over {@code dtS} using {@code <= 1/128 s} sub-steps.
	 */
	public void stepAcro(
		float dtS,
		boolean throttleUp,
		boolean throttleDown,
		boolean yawLeft,
		boolean yawRight,
		boolean groundedIdle,
		Quaternionf serverOrientation
	) {
		stepAcroInternal(
			dtS, throttleUp, throttleDown, yawLeft, yawRight,
			groundedIdle, groundedIdle, serverOrientation, true
		);
	}

	public void stepAcro(
		float dtS,
		boolean throttleUp,
		boolean throttleDown,
		boolean yawLeft,
		boolean yawRight,
		boolean groundedIdle,
		boolean angularIntegrationLocked,
		Quaternionf serverOrientation
	) {
		stepAcroInternal(
			dtS, throttleUp, throttleDown, yawLeft, yawRight,
			groundedIdle, groundedIdle || angularIntegrationLocked, serverOrientation, true
		);
	}

	void stepAcroTickFallback(
		float dtS,
		boolean throttleUp,
		boolean throttleDown,
		boolean yawLeft,
		boolean yawRight,
		boolean groundedIdle,
		boolean angularIntegrationLocked,
		Quaternionf serverOrientation
	) {
		stepAcroInternal(
			dtS, throttleUp, throttleDown, yawLeft, yawRight,
			groundedIdle, groundedIdle || angularIntegrationLocked, serverOrientation, false
		);
	}

	private void stepAcroInternal(
		float dtS,
		boolean throttleUp,
		boolean throttleDown,
		boolean yawLeft,
		boolean yawRight,
		boolean groundedIdle,
		boolean angularIntegrationLocked,
		Quaternionf serverOrientation,
		boolean normalizeMouseTo60Hz
	) {
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return;
		}
		float clampedDt = Math.min(dtS, 0.1f);
		float frameScale = normalizeMouseTo60Hz
			? (REFERENCE_FRAME_DT_S / Math.clamp(clampedDt, 1.0f / 480.0f, 0.05f))
			: 1.0f;

		// Continuous-time EMA toward every frame's velocity-equivalent mouse pulse (including 0 on empty frames)
		// keeps time-averaged stick deflection invariant across 60..240+ Hz frame rates and 125..1000 Hz mice.
		float mouseAlpha = normalizeMouseTo60Hz
			? (1.0f - (float) Math.exp(-clampedDt / ACRO_MOUSE_SMOOTH_TAU_S))
			: 1.0f;

		float rawRoll = 0.0f;
		if (Math.abs(pendingMouseDxDeg) > 1e-6f) {
			rawRoll = Math.clamp(pendingMouseDxDeg * MOUSE_AXIS_SCALE * frameScale, -MAX_RAW_MOUSE_PULSE_AXIS, MAX_RAW_MOUSE_PULSE_AXIS);
			pendingMouseDxDeg = 0.0f;
		}
		rollAxisRaw += mouseAlpha * (rawRoll - rollAxisRaw);
		if (Math.abs(rollAxisRaw) < 0.005f && rawRoll == 0.0f) {
			rollAxisRaw = 0.0f;
		}
		rollAxis = Math.clamp(rollAxisRaw, -1.0f, 1.0f);

		float rawPitch = 0.0f;
		if (Math.abs(pendingMouseDyDeg) > 1e-6f) {
			rawPitch = Math.clamp(pendingMouseDyDeg * MOUSE_AXIS_SCALE * frameScale, -MAX_RAW_MOUSE_PULSE_AXIS, MAX_RAW_MOUSE_PULSE_AXIS);
			pendingMouseDyDeg = 0.0f;
		}
		pitchAxisRaw += mouseAlpha * (rawPitch - pitchAxisRaw);
		if (Math.abs(pitchAxisRaw) < 0.005f && rawPitch == 0.0f) {
			pitchAxisRaw = 0.0f;
		}
		pitchAxis = Math.clamp(pitchAxisRaw, -1.0f, 1.0f);

		if (!groundedIdle) {
			motorsArmed = true;
		}

		float throttleDir = (throttleUp ? 1.0f : 0.0f) - (throttleDown ? 1.0f : 0.0f);
		float yawTarget = (yawRight ? 1.0f : 0.0f) - (yawLeft ? 1.0f : 0.0f);
		float massScale = massInertiaScale(massKg);

		int subSteps = Math.max(1, (int) Math.ceil(clampedDt / MAX_SUBSTEP_DT_S));
		float subDt = clampedDt / subSteps;
		float lpfAlpha = subDt / (subDt + ANGULAR_INERTIA_TAU_S);

		for (int s = 0; s < subSteps; s++) {
			throttle01 = Math.clamp(throttle01 + throttleDir * THROTTLE_RAMP_SPEED * subDt, 0.0f, 1.0f);
			if (groundedIdle && throttleDir > 0.0f && throttle01 > AUTO_ARM_THROTTLE_THRESHOLD) {
				motorsArmed = true;
			}

			float yawStepSpeed = yawTarget != 0.0f ? YAW_RAMP_SPEED : YAW_DECAY_SPEED;
			yawAxis = moveToward(yawAxis, yawTarget, yawStepSpeed * subDt);

			if (angularIntegrationLocked) {
				smoothYawRate = 0.0f;
				smoothPitchRate = 0.0f;
				smoothRollRate = 0.0f;
			} else {
				float targetYawRateDegS = bfRate(yawAxis, DEFAULT_RC_RATE, DEFAULT_SUPER_RATE, DEFAULT_EXPO) * massScale;
				float targetPitchRateDegS = bfRate(pitchAxis, DEFAULT_RC_RATE, DEFAULT_SUPER_RATE, DEFAULT_EXPO) * massScale;
				float targetRollRateDegS = bfRate(rollAxis, DEFAULT_RC_RATE, DEFAULT_SUPER_RATE, DEFAULT_EXPO) * massScale;

				smoothYawRate += lpfAlpha * (targetYawRateDegS - smoothYawRate);
				smoothPitchRate += lpfAlpha * (targetPitchRateDegS - smoothPitchRate);
				smoothRollRate += lpfAlpha * (targetRollRateDegS - smoothRollRate);

				// Body-local rotation matching Rust quad_flight: rot = (rot * Quat::from_scaled_axis(delta)).normalize().
				float rx = (float) Math.toRadians(-smoothPitchRate) * subDt;
				float ry = (float) Math.toRadians(-smoothYawRate) * subDt;
				float rz = (float) Math.toRadians(-smoothRollRate) * subDt;
				float ang = (float) Math.sqrt(rx * rx + ry * ry + rz * rz);
				if (ang > 1e-7f) {
					tmpDeltaQ.rotationAxis(ang, rx / ang, ry / ang, rz / ang);
					bodyOrientation.mul(tmpDeltaQ).normalize();
				}
			}
		}

		if (serverOrientation != null) {
			if (!orientationInitialized) {
				bodyOrientation.set(serverOrientation).normalize();
				orientationInitialized = true;
			} else if (angularIntegrationLocked) {
				float blend = 1.0f - (float) Math.exp(-clampedDt / 0.05f);
				bodyOrientation.slerp(serverOrientation, blend).normalize();
			} else {
				float dot = Math.abs(bodyOrientation.dot(serverOrientation));
				float errRad = 2.0f * (float) Math.acos(Math.clamp(dot, 0.0f, 1.0f));
				float tau = errRad > FAST_RECONCILE_ERROR_RAD ? RECONCILE_FAST_TAU_S : RECONCILE_STEADY_TAU_S;
				float blend = 1.0f - (float) Math.exp(-clampedDt / tau);
				bodyOrientation.slerp(serverOrientation, blend).normalize();
			}
		}

		tickRollWeightedSum += rollAxis * clampedDt;
		tickPitchWeightedSum += pitchAxis * clampedDt;
		tickAccumDtS += clampedDt;
	}

	/**
	 * Advances smooth Stabilized FPV mode (ramped WASD / vertical throttle + smoothly damped mouse yaw).
	 */
	public void stepStabilized(
		float dtS,
		boolean forwardDown,
		boolean backwardDown,
		boolean leftDown,
		boolean rightDown,
		boolean climbDown,
		boolean descendDown,
		boolean groundedIdle
	) {
		stepStabilizedInternal(dtS, forwardDown, backwardDown, leftDown, rightDown, climbDown, descendDown, groundedIdle, true);
	}

	void stepStabilizedTickFallback(
		float dtS,
		boolean forwardDown,
		boolean backwardDown,
		boolean leftDown,
		boolean rightDown,
		boolean climbDown,
		boolean descendDown,
		boolean groundedIdle
	) {
		stepStabilizedInternal(dtS, forwardDown, backwardDown, leftDown, rightDown, climbDown, descendDown, groundedIdle, false);
	}

	private void stepStabilizedInternal(
		float dtS,
		boolean forwardDown,
		boolean backwardDown,
		boolean leftDown,
		boolean rightDown,
		boolean climbDown,
		boolean descendDown,
		boolean groundedIdle,
		boolean normalizeMouseTo60Hz
	) {
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return;
		}
		float clampedDt = Math.min(dtS, 0.1f);
		float frameScale = normalizeMouseTo60Hz
			? (REFERENCE_FRAME_DT_S / Math.clamp(clampedDt, 1.0f / 240.0f, 0.05f))
			: 1.0f;

		float fwdTarget = (forwardDown ? 1.0f : 0.0f) - (backwardDown ? 1.0f : 0.0f);
		float strTarget = (rightDown ? 1.0f : 0.0f) - (leftDown ? 1.0f : 0.0f);
		float vertTarget = (climbDown ? 1.0f : 0.0f) - (descendDown ? 1.0f : 0.0f);

		forwardAxis = moveToward(forwardAxis, fwdTarget, (fwdTarget != 0.0f ? STAB_MOVE_RAMP_SPEED : STAB_MOVE_DECAY_SPEED) * clampedDt);
		strafeAxis = moveToward(strafeAxis, strTarget, (strTarget != 0.0f ? STAB_MOVE_RAMP_SPEED : STAB_MOVE_DECAY_SPEED) * clampedDt);
		verticalAxis = moveToward(verticalAxis, vertTarget, (vertTarget != 0.0f ? STAB_MOVE_RAMP_SPEED : STAB_MOVE_DECAY_SPEED) * clampedDt);

		if (!groundedIdle || verticalAxis > AUTO_ARM_THROTTLE_THRESHOLD) {
			motorsArmed = true;
		}

		float rawYaw = 0.0f;
		if (Math.abs(pendingMouseDxDeg) > 1e-6f) {
			rawYaw = Math.clamp(pendingMouseDxDeg * MOUSE_AXIS_SCALE * frameScale, -MAX_RAW_MOUSE_PULSE_AXIS, MAX_RAW_MOUSE_PULSE_AXIS);
			pendingMouseDxDeg = 0.0f;
		}
		pendingMouseDyDeg = 0.0f;
		float yawAlpha = 1.0f - (float) Math.exp(-clampedDt / STAB_YAW_SMOOTH_TAU_S);
		stabYawAxisRaw += yawAlpha * (rawYaw - stabYawAxisRaw);
		if (Math.abs(stabYawAxisRaw) < 0.005f && rawYaw == 0.0f) {
			stabYawAxisRaw = 0.0f;
		}
		stabYawAxis = Math.clamp(stabYawAxisRaw, -1.0f, 1.0f);

		tickStabYawWeightedSum += stabYawAxis * clampedDt;
		tickAccumDtS += clampedDt;
	}

	/**
	 * Advances smooth DJI Mavic 3T Cine/Hover movement, local yaw prediction, and gimbal pitch smoothing.
	 */
	public void stepMavic(
		float dtS,
		boolean forwardDown,
		boolean backwardDown,
		boolean leftDown,
		boolean rightDown,
		boolean climbDown,
		boolean descendDown,
		boolean groundedIdle,
		float serverYawRad,
		boolean nadirMode,
		boolean forceSnapYaw
	) {
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return;
		}
		float clampedDt = Math.min(dtS, 0.1f);
		float fwdTarget = (forwardDown ? 1.0f : 0.0f) - (backwardDown ? 1.0f : 0.0f);
		float strTarget = (rightDown ? 1.0f : 0.0f) - (leftDown ? 1.0f : 0.0f);
		float vertTarget = (climbDown ? 1.0f : 0.0f) - (descendDown ? 1.0f : 0.0f);

		forwardAxis = moveToward(forwardAxis, fwdTarget, (fwdTarget != 0.0f ? STAB_MOVE_RAMP_SPEED : STAB_MOVE_DECAY_SPEED) * clampedDt);
		strafeAxis = moveToward(strafeAxis, strTarget, (strTarget != 0.0f ? STAB_MOVE_RAMP_SPEED : STAB_MOVE_DECAY_SPEED) * clampedDt);
		verticalAxis = moveToward(verticalAxis, vertTarget, (vertTarget != 0.0f ? MAVIC_CLIMB_RAMP_SPEED : MAVIC_CLIMB_DECAY_SPEED) * clampedDt);

		if (!groundedIdle || verticalAxis > AUTO_ARM_THROTTLE_THRESHOLD) {
			motorsArmed = true;
		}

		float wrappedServerYaw = wrapAngleRad(serverYawRad);
		lastServerMavicYawRad = wrappedServerYaw;

		if (!mavicYawInitialized || forceSnapYaw || groundedIdle) {
			targetMavicYawRad = wrappedServerYaw;
			predictedMavicYawRad = wrappedServerYaw;
			mavicYawInitialized = true;
		} else {
			float lead = Math.clamp(
				wrapAngleRad(targetMavicYawRad - wrappedServerYaw),
				-MAVIC_MAX_YAW_LEAD_RAD,
				MAVIC_MAX_YAW_LEAD_RAD
			);
			targetMavicYawRad = wrapAngleRad(wrappedServerYaw + lead);

			mavicMouseIdleS += clampedDt;
			if (mavicMouseIdleS >= MAVIC_IDLE_RECONCILE_DELAY_S) {
				float recTau = Math.abs(lead) > MAVIC_FAST_RECONCILE_RAD ? 0.12f : MAVIC_IDLE_RECONCILE_TAU_S;
				float recAlpha = 1.0f - (float) Math.exp(-clampedDt / recTau);
				targetMavicYawRad = wrapAngleRad(targetMavicYawRad - lead * recAlpha);
			}

			float camAlpha = 1.0f - (float) Math.exp(-clampedDt / MAVIC_GIMBAL_SMOOTH_TAU_S);
			float predDiff = wrapAngleRad(targetMavicYawRad - predictedMavicYawRad);
			predictedMavicYawRad = wrapAngleRad(predictedMavicYawRad + predDiff * camAlpha);
		}

		float desiredPitch = nadirMode ? UavCameraState.MAVIC_MIN_PITCH_DEG : targetMavicPitchDeg;
		float pitchAlpha = 1.0f - (float) Math.exp(-clampedDt / MAVIC_GIMBAL_SMOOTH_TAU_S);
		smoothMavicPitchDeg += (desiredPitch - smoothMavicPitchDeg) * pitchAlpha;

		refreshMavicYawCommand(wrappedServerYaw, groundedIdle, forceSnapYaw);

		tickAccumDtS += clampedDt;
	}

	void refreshMavicYawCommand(float authoritativeServerYawRad, boolean groundedIdle, boolean forceSnapYaw) {
		float wrappedServerYaw = wrapAngleRad(authoritativeServerYawRad);
		lastServerMavicYawRad = wrappedServerYaw;
		if (groundedIdle || forceSnapYaw) {
			targetMavicYawRad = wrappedServerYaw;
			predictedMavicYawRad = wrappedServerYaw;
			stabYawAxis = 0.0f;
			return;
		}
		float yawErrDeg = (float) Math.toDegrees(-wrapAngleRad(targetMavicYawRad - wrappedServerYaw));
		stabYawAxis = Math.abs(yawErrDeg) < 1e-4f
			? 0.0f
			: Math.clamp(yawErrDeg / MAVIC_YAW_KP_INV_DEG, -1.0f, 1.0f);
	}

	boolean hasSteppedSinceLastTick() {
		return tickAccumDtS > 1e-5f;
	}

	float consumeTickAvgRoll() {
		return tickAccumDtS > 1e-5f ? Math.clamp(tickRollWeightedSum / tickAccumDtS, -1.0f, 1.0f) : rollAxis;
	}

	float consumeTickAvgPitch() {
		return tickAccumDtS > 1e-5f ? Math.clamp(tickPitchWeightedSum / tickAccumDtS, -1.0f, 1.0f) : pitchAxis;
	}

	float consumeTickAvgStabYaw() {
		return tickAccumDtS > 1e-5f ? Math.clamp(tickStabYawWeightedSum / tickAccumDtS, -1.0f, 1.0f) : stabYawAxis;
	}

	void resetTickAccumulators() {
		tickRollWeightedSum = 0.0f;
		tickPitchWeightedSum = 0.0f;
		tickStabYawWeightedSum = 0.0f;
		tickAccumDtS = 0.0f;
	}

	float forwardAxis() {
		return forwardAxis;
	}

	float strafeAxis() {
		return strafeAxis;
	}

	float verticalAxis() {
		return verticalAxis;
	}

	float yawAxis() {
		return yawAxis;
	}

	float stabYawAxis() {
		return stabYawAxis;
	}

	/** Left stick X axis ({@code -1..+1}): yaw in Mode-2 Acro or yaw turn rate in Stabilized/Mavic. */
	public float getLeftStickX() {
		return isAcroMode() ? yawAxis : stabYawAxis;
	}

	/** Left stick Y axis ({@code -1..+1}): throttle mapped {@code throttle01 * 2 - 1} in Acro, vertical climb in Stabilized/Mavic. */
	public float getLeftStickY() {
		return isAcroMode() ? (throttle01 * 2.0f - 1.0f) : verticalAxis;
	}

	/** Right stick X axis ({@code -1..+1}): roll in Mode-2 Acro, lateral strafe in Stabilized/Mavic. */
	public float getRightStickX() {
		return isAcroMode() ? rollAxis : strafeAxis;
	}

	/** Right stick Y axis ({@code -1..+1}): pitch in Mode-2 Acro, forward/aft cyclic in Stabilized/Mavic. */
	public float getRightStickY() {
		return isAcroMode() ? pitchAxis : forwardAxis;
	}

	private void clearMouseAndTickAccumulators() {
		pendingMouseDxDeg = 0.0f;
		pendingMouseDyDeg = 0.0f;
		resetTickAccumulators();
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

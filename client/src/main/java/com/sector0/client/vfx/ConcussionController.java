package com.sector0.client.vfx;

import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.VehicleClientEntity;

/**
 * Stateful client-side blast concussion (shell-shock) controller driving post-process visuals,
 * vestibular head sway, tinnitus gain, and world audio ducking.
 * Enforces strict 100% immunity when the local player is inside an enclosed armored seat.
 */
public final class ConcussionController {
	public static final float OVERPRESSURE_MIN_KPA = 2.8f;
	public static final float OVERPRESSURE_MAX_KPA = 52.0f;
	public static final float MIN_DURATION_S = 3.0f;
	public static final float MAX_DURATION_S = 15.0f;
	public static final float FLASH_DURATION_S = 0.45f;
	public static final float ACTIVE_EPS = 0.002f;
	public static final float MAX_SWAY_DEG = 1.8f;

	private static final double LN_PRESSURE_SPAN = Math.log(OVERPRESSURE_MAX_KPA / OVERPRESSURE_MIN_KPA);
	private static final ConcussionController SHARED = new ConcussionController();

	public record SwayDeg(float yawDeg, float pitchDeg, float rollDeg) {
		public static final SwayDeg ZERO = new SwayDeg(0.0f, 0.0f, 0.0f);

		public boolean isZero() {
			return yawDeg == 0.0f && pitchDeg == 0.0f && rollDeg == 0.0f;
		}
	}

	private float intensity;
	private float peakIntensity;
	private float flashIntensity;
	private float flashPeak;
	private float flashRemainingS;
	private float remainingDurationS;
	private float baseDurationS;
	private float elapsedS;

	public ConcussionController() {
	}

	public static ConcussionController shared() {
		return SHARED;
	}

	/**
	 * Weber-Fechner concussion intensity in {@code [0, 1]} for overpressure {@code >= 2.8 kPa}.
	 */
	public static float computeIntensity(float overpressureKpa) {
		if (!Float.isFinite(overpressureKpa) || overpressureKpa < OVERPRESSURE_MIN_KPA) {
			return 0.0f;
		}
		double raw = Math.log(Math.max(overpressureKpa, 1.0f) / OVERPRESSURE_MIN_KPA) / LN_PRESSURE_SPAN;
		return Math.clamp((float) raw, 0.0f, 1.0f);
	}

	/**
	 * Recovery duration in {@code [3, 15]} seconds from normalized concussion intensity.
	 */
	public static float computeDurationS(float concussionIntensity) {
		if (!Float.isFinite(concussionIntensity) || concussionIntensity <= 0.0f) {
			return 0.0f;
		}
		float c = Math.clamp(concussionIntensity, 0.0f, 1.0f);
		return Math.clamp(MIN_DURATION_S + 12.0f * c, MIN_DURATION_S, MAX_DURATION_S);
	}

	/**
	 * Charge-scaled recovery duration in {@code [3, 15]} seconds reflecting positive-phase impulse length.
	 */
	public static float computeDurationS(float concussionIntensity, float tntEqKg) {
		if (!Float.isFinite(concussionIntensity) || concussionIntensity <= 0.0f) {
			return 0.0f;
		}
		if (!Float.isFinite(tntEqKg) || tntEqKg <= 0.0f) {
			return computeDurationS(concussionIntensity);
		}
		float c = Math.clamp(concussionIntensity, 0.0f, 1.0f);
		float chargeScale = Math.clamp((float) Math.pow(tntEqKg / 10.0, 0.14), 0.65f, 1.22f);
		return Math.clamp((MIN_DURATION_S + 10.5f * c) * chargeScale, MIN_DURATION_S, MAX_DURATION_S);
	}

	/**
	 * Returns true iff the local player occupies an enclosed armored vehicle seat.
	 */
	public static boolean isLocalPlayerEnclosed(ClientWorldState worldState, VehicleAssetRegistry assetRegistry) {
		if (worldState == null) {
			return false;
		}
		SeatBinding seat = worldState.localSeat().orElse(null);
		if (seat == null) {
			return false;
		}
		VehicleClientEntity veh = worldState.vehicle(seat.vehicleId()).orElse(null);
		if (veh == null) {
			return false;
		}
		if (assetRegistry == null) {
			return true;
		}
		try {
			SeatDef seatDef = assetRegistry.get(veh.specId()).spec().findSeat(seat.seatId()).orElse(null);
			return seatDef == null || seatDef.isEnclosed();
		} catch (RuntimeException ignored) {
			return true;
		}
	}

	public void applyBlast(float overpressureKpa, boolean seatEnclosed, float dirX, float dirY, float dirZ) {
		applyBlast(overpressureKpa, Float.NaN, seatEnclosed, dirX, dirY, dirZ);
	}

	public void applyBlast(
		float overpressureKpa,
		float tntEqKg,
		boolean seatEnclosed,
		float dirX,
		float dirY,
		float dirZ
	) {
		// Strict 100% enclosed armor immunity: zero visual or audio concussion inside armored hulls/cabs.
		if (seatEnclosed) {
			return;
		}
		float c = computeIntensity(overpressureKpa);
		if (c <= 0.0f) {
			return;
		}
		float dur = computeDurationS(c, tntEqKg);
		float combined = Math.clamp(Math.max(intensity, c) + Math.min(intensity, c) * 0.25f, 0.0f, 1.0f);
		intensity = combined;
		peakIntensity = combined;
		remainingDurationS = Math.clamp(Math.max(remainingDurationS, dur), MIN_DURATION_S, MAX_DURATION_S);
		baseDurationS = remainingDurationS;

		float newFlash = Math.clamp(c, 0.0f, 1.0f);
		if (newFlash >= flashIntensity) {
			flashPeak = newFlash;
			flashIntensity = newFlash;
			flashRemainingS = FLASH_DURATION_S;
		}
	}

	public void tick(float dtS) {
		tick(dtS, false);
	}

	public void tick(float dtS, boolean seatEnclosed) {
		if (seatEnclosed) {
			reset();
			return;
		}
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return;
		}
		float dt = Math.min(dtS, 0.25f);
		if (!isActive() && remainingDurationS <= 0.0f && flashRemainingS <= 0.0f) {
			return;
		}

		elapsedS += dt;

		if (flashRemainingS > 0.0f) {
			flashRemainingS = Math.max(0.0f, flashRemainingS - dt);
			float u = flashRemainingS / FLASH_DURATION_S;
			flashIntensity = flashPeak * u * u;
			if (flashIntensity < ACTIVE_EPS) {
				flashIntensity = 0.0f;
				flashRemainingS = 0.0f;
				flashPeak = 0.0f;
			}
		} else {
			flashIntensity = 0.0f;
		}

		if (remainingDurationS > 0.0f) {
			remainingDurationS = Math.max(0.0f, remainingDurationS - dt);
			float frac = baseDurationS > 0.0f ? (remainingDurationS / baseDurationS) : 0.0f;
			intensity = peakIntensity * frac * (0.45f + 0.55f * frac);
			if (remainingDurationS <= 0.0f || intensity < ACTIVE_EPS) {
				intensity = 0.0f;
				peakIntensity = 0.0f;
				remainingDurationS = 0.0f;
				baseDurationS = 0.0f;
			}
		} else {
			intensity = 0.0f;
		}

		if (!isActive()) {
			elapsedS = 0.0f;
		}
	}

	public void reset() {
		intensity = 0.0f;
		peakIntensity = 0.0f;
		flashIntensity = 0.0f;
		flashPeak = 0.0f;
		flashRemainingS = 0.0f;
		remainingDurationS = 0.0f;
		baseDurationS = 0.0f;
		elapsedS = 0.0f;
	}

	public float intensity() {
		return intensity;
	}

	public float flash() {
		return flashIntensity;
	}

	public float flashIntensity() {
		return flashIntensity;
	}

	public float remainingDurationS() {
		return remainingDurationS;
	}

	public float elapsedS() {
		return elapsedS;
	}

	public boolean isActive() {
		return intensity > ACTIVE_EPS || flashIntensity > ACTIVE_EPS;
	}

	public float tinnitusGain() {
		if (intensity <= ACTIVE_EPS) {
			return 0.0f;
		}
		return Math.clamp(0.85f * (float) Math.pow(intensity, 0.90), 0.0f, 0.85f);
	}

	public float worldDuckGain() {
		return Math.clamp(1.0f - 0.72f * intensity, 0.28f, 1.0f);
	}

	/**
	 * Smooth low-frequency vestibular head sway bounded within {@code +/-1.8 deg * intensity}.
	 * Single source of truth shared with {@link com.sector0.client.input.CameraShakeController}.
	 */
	public static SwayDeg sampleSwayDeg(double timeS, float concussionIntensity) {
		if (!Float.isFinite(concussionIntensity) || concussionIntensity <= ACTIVE_EPS) {
			return SwayDeg.ZERO;
		}
		double t = Double.isFinite(timeS) ? timeS : 0.0;
		float c = Math.clamp(concussionIntensity, 0.0f, 1.0f);
		float yaw = 1.6f * c * (float) (0.65 * Math.sin(t * 2.9 + 0.4) + 0.35 * Math.cos(t * 4.7));
		float pitch = 1.2f * c * (float) (0.60 * Math.cos(t * 2.3 + 1.1) + 0.40 * Math.sin(t * 3.8));
		float roll = MAX_SWAY_DEG * c * (float) (0.70 * Math.sin(t * 2.1) + 0.30 * Math.sin(t * 3.5 + 0.9));
		return new SwayDeg(yaw, pitch, roll);
	}

	public SwayDeg sampleSwayDeg(float timeS) {
		return sampleSwayDeg(Float.isFinite(timeS) ? timeS : elapsedS, intensity);
	}
}

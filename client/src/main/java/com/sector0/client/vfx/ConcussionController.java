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
	public static final float MILD_ONSET_MIN_KPA = 0.85f;
	public static final float MILD_ONSET_DURATION_S = 4.5f;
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
	private float blastIntensity;
	private float blastPeakIntensity;
	private float blastRemainingDurationS;
	private float blastBaseDurationS;
	private float mildOnsetIntensity;
	private float mildOnsetPeak;
	private float mildOnsetRemainingS;
	private float pendingOnsetTinnitusStrength;
	private float acousticMildRing01;
	private float acousticMildPeak;
	private float acousticMildRemainingS;
	private float acousticMildDurationS;
	private float pendingAcousticRingGain;
	private float flashIntensity;
	private float flashPeak;
	private float flashRemainingS;
	private float remainingDurationS;
	private float baseDurationS;
	private float elapsedS;
	private float visualGlare;
	private float visualGlarePeak;
	private float visualGlareRemainingS;
	private float visualGlareDurationS;
	private double glareX;
	private double glareY;
	private double glareZ;
	private boolean hasGlareWorldPos;
	private boolean glareCloseWash;

	public ConcussionController() {
	}

	public static ConcussionController shared() {
		return SHARED;
	}

	/**
	 * Maps peak blast overpressure across the first-stage mild onset band {@code [0.85, 2.8] kPa}
	 * into {@code [0, 1]}, matching {@code sector0_ballistics::blast_physics::concussion_mild_onset_01}.
	 */
	public static float mildOnsetFromOverpressure(float overpressureKpa) {
		if (!Float.isFinite(overpressureKpa) || overpressureKpa <= MILD_ONSET_MIN_KPA) {
			return 0.0f;
		}
		if (overpressureKpa >= OVERPRESSURE_MIN_KPA) {
			return 1.0f;
		}
		return Math.clamp(
			(overpressureKpa - MILD_ONSET_MIN_KPA) / (OVERPRESSURE_MIN_KPA - MILD_ONSET_MIN_KPA),
			0.0f,
			1.0f
		);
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
		if (seatEnclosed || !Float.isFinite(overpressureKpa)) {
			return;
		}
		boolean wasClean = this.intensity <= ACTIVE_EPS && this.mildOnsetIntensity <= ACTIVE_EPS;
		if (overpressureKpa >= MILD_ONSET_MIN_KPA) {
			float mild01 = mildOnsetFromOverpressure(overpressureKpa);
			float nextMild = Math.max(mildOnsetIntensity, Math.max(0.25f, mild01));
			mildOnsetIntensity = nextMild;
			mildOnsetPeak = nextMild;
			mildOnsetRemainingS = MILD_ONSET_DURATION_S;
			if (wasClean) {
				pendingOnsetTinnitusStrength = Math.max(pendingOnsetTinnitusStrength, 0.22f + 0.16f * mild01);
			}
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
		float combinedBlast = Math.clamp(Math.max(blastIntensity, c) + Math.min(blastIntensity, c) * 0.25f, 0.0f, 1.0f);
		blastIntensity = combinedBlast;
		blastPeakIntensity = combinedBlast;
		blastRemainingDurationS = Math.clamp(Math.max(blastRemainingDurationS, dur), MIN_DURATION_S, MAX_DURATION_S);
		blastBaseDurationS = blastRemainingDurationS;

		float newFlash = Math.clamp(c, 0.0f, 1.0f);
		if (newFlash >= flashIntensity) {
			flashPeak = newFlash;
			flashIntensity = newFlash;
			flashRemainingS = FLASH_DURATION_S;
		}
	}

	/**
	 * Adds mild temporary acoustic ear ringing from sustained unsuppressed indoor gunfire
	 * ({@code >= 8} shots in {@code 1.5 s} inside {@code enclosure > 0.75}) without triggering blast flash.
	 */
	public void addAcousticMild(float amount) {
		addAcousticMild(amount, false);
	}

	public void addAcousticMild(float amount, boolean seatEnclosed) {
		if (seatEnclosed || !Float.isFinite(amount) || amount <= 0.0f) {
			return;
		}
		float capped = Math.clamp(amount, 0.0f, 0.28f);
		float combined = Math.min(0.28f, Math.max(intensity, capped) + Math.min(intensity, capped) * 0.25f);
		if (combined > intensity) {
			intensity = combined;
			peakIntensity = Math.max(peakIntensity, combined);
		}
		float mildDur = Math.clamp(1.8f + capped * 5.0f, 1.8f, 3.2f);
		if (mildDur > remainingDurationS) {
			remainingDurationS = mildDur;
			baseDurationS = Math.max(baseDurationS, mildDur);
		}
		float ringNorm = Math.clamp(capped / 0.28f, 0.25f, 1.0f);
		if (ringNorm > acousticMildRing01) {
			acousticMildRing01 = ringNorm;
			acousticMildPeak = ringNorm;
			acousticMildRemainingS = Math.max(acousticMildRemainingS, mildDur);
			acousticMildDurationS = acousticMildRemainingS;
		}
		pendingAcousticRingGain = Math.max(pendingAcousticRingGain, Math.clamp(0.18f + 0.34f * ringNorm, 0.18f, 0.52f));
	}

	/**
	 * Applies a first-person cranial impact stun from a helmet ricochet or dead-on helmet stop:
	 * drives brief white-flash glare, vestibular blur/diplopia/sway, OpenAL EFX low-pass muffling,
	 * and immediate ear ringing without being capped to mild acoustic gunfire levels.
	 */
	public void applyHelmetImpact(boolean ricochet, float intensity01, float flash01, boolean seatEnclosed) {
		if (seatEnclosed || !Float.isFinite(intensity01) || intensity01 <= 0.0f) {
			return;
		}
		float c = Math.clamp(intensity01, 0.15f, 0.85f);
		float dur = ricochet ? 3.8f : 4.6f;
		float combined = Math.clamp(Math.max(intensity, c) + Math.min(intensity, c) * 0.20f, 0.0f, 1.0f);
		intensity = combined;
		peakIntensity = combined;
		remainingDurationS = Math.clamp(Math.max(remainingDurationS, dur), MIN_DURATION_S, MAX_DURATION_S);
		baseDurationS = remainingDurationS;

		float ringC = c * (ricochet ? 0.68f : 0.60f);
		float combinedBlast = Math.clamp(Math.max(blastIntensity, ringC) + Math.min(blastIntensity, ringC) * 0.20f, 0.0f, 1.0f);
		blastIntensity = combinedBlast;
		blastPeakIntensity = combinedBlast;
		blastRemainingDurationS = Math.clamp(Math.max(blastRemainingDurationS, dur), MIN_DURATION_S, MAX_DURATION_S);
		blastBaseDurationS = blastRemainingDurationS;

		float f = Float.isFinite(flash01) ? Math.clamp(flash01, 0.0f, 0.75f) : 0.0f;
		if (f > flashIntensity) {
			flashPeak = f;
			flashIntensity = f;
			flashRemainingS = FLASH_DURATION_S;
		}
		pendingAcousticRingGain = Math.max(pendingAcousticRingGain, ricochet ? 0.78f : 0.68f);
	}

	/**
	 * Triggers a brief localized optical flash glare from a detonation without inducing shell-shock
	 * concussion, tinnitus, or audio ducking. Enclosed 3P armor receives strict 0.0 glare;
	 * enclosed 1P day optics receive strictly localized glare capped at <= 0.22.
	 */
	public void triggerVisualGlare(
		double worldX,
		double worldY,
		double worldZ,
		float strength01,
		float durationS,
		boolean closeFullWash,
		boolean seatEnclosed,
		boolean firstPersonDayOptic
	) {
		if (!Float.isFinite(strength01) || strength01 <= 0.0f || !Float.isFinite(durationS) || durationS <= 0.0f) {
			return;
		}
		float effStrength;
		boolean effCloseWash;
		if (seatEnclosed) {
			if (!firstPersonDayOptic) {
				return;
			}
			effStrength = Math.min(Math.clamp(strength01, 0.0f, 1.0f), 0.22f);
			effCloseWash = false;
		} else {
			effStrength = Math.clamp(strength01, 0.0f, 1.0f);
			effCloseWash = closeFullWash;
		}
		if (effStrength < ACTIVE_EPS || effStrength < visualGlare) {
			return;
		}
		visualGlare = effStrength;
		visualGlarePeak = effStrength;
		visualGlareDurationS = Math.clamp(durationS, 0.04f, 0.60f);
		visualGlareRemainingS = visualGlareDurationS;
		if (Double.isFinite(worldX) && Double.isFinite(worldY) && Double.isFinite(worldZ)) {
			glareX = worldX;
			glareY = worldY;
			glareZ = worldZ;
			hasGlareWorldPos = true;
		} else {
			hasGlareWorldPos = false;
		}
		glareCloseWash = effCloseWash;
	}

	public void tick(float dtS) {
		tick(dtS, false);
	}

	public void tick(float dtS, boolean seatEnclosed) {
		if (seatEnclosed) {
			clearConcussionOnly();
			if (visualGlare > 0.22f) {
				visualGlare = 0.22f;
				visualGlarePeak = Math.min(visualGlarePeak, 0.22f);
				glareCloseWash = false;
			}
		}
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return;
		}
		float dt = Math.min(dtS, 0.25f);
		if (visualGlareRemainingS > 0.0f) {
			visualGlareRemainingS = Math.max(0.0f, visualGlareRemainingS - dt);
			float u = visualGlareDurationS > 0.0f ? (visualGlareRemainingS / visualGlareDurationS) : 0.0f;
			visualGlare = visualGlarePeak * u * u;
			if (visualGlareRemainingS <= 0.0f || visualGlare < ACTIVE_EPS) {
				clearVisualGlare();
			}
		} else {
			visualGlare = 0.0f;
		}
		if (seatEnclosed) {
			return;
		}
		if (mildOnsetRemainingS > 0.0f) {
			mildOnsetRemainingS = Math.max(0.0f, mildOnsetRemainingS - dt);
			float frac = mildOnsetRemainingS / MILD_ONSET_DURATION_S;
			mildOnsetIntensity = mildOnsetPeak * frac * (0.45f + 0.55f * frac);
			if (mildOnsetRemainingS <= 0.0f || mildOnsetIntensity < ACTIVE_EPS) {
				mildOnsetIntensity = 0.0f;
				mildOnsetPeak = 0.0f;
				mildOnsetRemainingS = 0.0f;
				pendingOnsetTinnitusStrength = 0.0f;
			}
		} else {
			mildOnsetIntensity = 0.0f;
			mildOnsetPeak = 0.0f;
		}
		if (acousticMildRemainingS > 0.0f) {
			acousticMildRemainingS = Math.max(0.0f, acousticMildRemainingS - dt);
			float frac = acousticMildDurationS > 0.0f ? (acousticMildRemainingS / acousticMildDurationS) : 0.0f;
			acousticMildRing01 = acousticMildPeak * frac * (0.40f + 0.60f * frac);
			if (acousticMildRemainingS <= 0.0f || acousticMildRing01 < ACTIVE_EPS) {
				acousticMildRing01 = 0.0f;
				acousticMildPeak = 0.0f;
				acousticMildRemainingS = 0.0f;
				acousticMildDurationS = 0.0f;
			}
		} else {
			acousticMildRing01 = 0.0f;
			acousticMildPeak = 0.0f;
		}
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

		if (blastRemainingDurationS > 0.0f) {
			blastRemainingDurationS = Math.max(0.0f, blastRemainingDurationS - dt);
			float frac = blastBaseDurationS > 0.0f ? (blastRemainingDurationS / blastBaseDurationS) : 0.0f;
			blastIntensity = blastPeakIntensity * frac * (0.45f + 0.55f * frac);
			if (blastRemainingDurationS <= 0.0f || blastIntensity < ACTIVE_EPS) {
				blastIntensity = 0.0f;
				blastPeakIntensity = 0.0f;
				blastRemainingDurationS = 0.0f;
				blastBaseDurationS = 0.0f;
			}
		} else {
			blastIntensity = 0.0f;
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

	private void clearConcussionOnly() {
		intensity = 0.0f;
		peakIntensity = 0.0f;
		blastIntensity = 0.0f;
		blastPeakIntensity = 0.0f;
		blastRemainingDurationS = 0.0f;
		blastBaseDurationS = 0.0f;
		mildOnsetIntensity = 0.0f;
		mildOnsetPeak = 0.0f;
		mildOnsetRemainingS = 0.0f;
		pendingOnsetTinnitusStrength = 0.0f;
		acousticMildRing01 = 0.0f;
		acousticMildPeak = 0.0f;
		acousticMildRemainingS = 0.0f;
		acousticMildDurationS = 0.0f;
		pendingAcousticRingGain = 0.0f;
		flashIntensity = 0.0f;
		flashPeak = 0.0f;
		flashRemainingS = 0.0f;
		remainingDurationS = 0.0f;
		baseDurationS = 0.0f;
		elapsedS = 0.0f;
	}

	private void clearVisualGlare() {
		visualGlare = 0.0f;
		visualGlarePeak = 0.0f;
		visualGlareRemainingS = 0.0f;
		visualGlareDurationS = 0.0f;
		hasGlareWorldPos = false;
		glareCloseWash = false;
	}

	public void reset() {
		clearConcussionOnly();
		clearVisualGlare();
	}

	public float visualGlare() {
		return visualGlare;
	}

	public boolean hasVisualGlare() {
		return visualGlare > ACTIVE_EPS;
	}

	public boolean hasGlareWorldPos() {
		return hasGlareWorldPos;
	}

	public double glareX() {
		return glareX;
	}

	public double glareY() {
		return glareY;
	}

	public double glareZ() {
		return glareZ;
	}

	public boolean glareCloseWash() {
		return glareCloseWash;
	}

	public boolean hasAnyPostEffect() {
		return isActive() || hasVisualGlare();
	}

	public float intensity() {
		return intensity;
	}

	/** Explosive blast concussion intensity only (excludes mild acoustic gunfire/flyby ringing). */
	public float blastConcussionIntensity() {
		return blastIntensity;
	}

	public boolean isMildOnsetActive() {
		return mildOnsetIntensity > ACTIVE_EPS;
	}

	public float mildOnsetIntensity() {
		return mildOnsetIntensity;
	}

	public float consumeOnsetTinnitusStrength() {
		float strength = pendingOnsetTinnitusStrength;
		pendingOnsetTinnitusStrength = 0.0f;
		return strength;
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
	 * Block 4 acoustic OpenAL EFX low-pass HF gain ({@code 1.0 -> 0.28}) driven by ultra-close
	 * bullet flyby, indoor/adjacent unsuppressed gunfire, or blast concussion with smooth recovery.
	 */
	public float acousticLowPassGainHf() {
		float drive = Math.max(acousticMildRing01, intensity);
		if (drive <= ACTIVE_EPS) {
			return 1.0f;
		}
		return Math.clamp(1.0f - 0.72f * drive, 0.28f, 1.0f);
	}

	public float consumePendingAcousticRingGain() {
		float g = pendingAcousticRingGain;
		pendingAcousticRingGain = 0.0f;
		return g;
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

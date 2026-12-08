package com.sector0.client.weapon;

import com.sector0.client.weapon.WeaponSpecLoader.PlayerStance;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponDef;

/**
 * Pure, deterministic client-side procedural firearms physics:
 * <ul>
 *   <li>3-layer recoil ({@code CameraKick} with {@code 55%} vertical recovery over {@code 0.22 s},
 *       substepped 2nd-order {@code WeaponSpring} damper {@code ω_n = 28..34, ζ = 0.68},
 *       weight lag proportional to {@code 100 - ergo}, and Lissajous {@code 0.22/0.11 Hz} breath
 *       damped {@code 82%} during {@code LCtrl} hold-breath up to {@code 5.5 s}).</li>
 *   <li>3-ray {@code WallObstruction} solver ({@code L_eff = base + muzzle.delta}) and cover-mount detector.</li>
 *   <li>Smooth {@code Prone} eye-height interpolator ({@code 1.62 ↔ 1.27 ↔ 0.42 m}), dive nod, and pitch clamp.</li>
 * </ul>
 */
public final class WeaponProceduralPhysics {
	public static final float CAMERA_RECOVERY_FRACTION = 0.55f;
	public static final float CAMERA_RECOVERY_DURATION_S = 0.22f;
	public static final float MOUNTED_RECOIL_MULT = 0.38f;
	public static final float MOUNTED_SWAY_MULT = 0.32f;

	public static final float SPRING_OMEGA_MIN = 28.0f;
	public static final float SPRING_OMEGA_DEFAULT = 30.0f;
	public static final float SPRING_OMEGA_MAX = 34.0f;
	public static final float SPRING_DAMPING_ZETA = 0.68f;

	public static final float HOLD_BREATH_MAX_S = 5.5f;
	public static final float HOLD_BREATH_EXHAUST_S = 4.0f;
	public static final float HOLD_BREATH_DAMPING_MULT = 0.18f; // 82% damping

	public static final float HEAT_COOL_RATE_PER_S = 0.045f;
	public static final float HEAT_COOL_RAIN_MULT = 1.35f;
	public static final float HEAT_COOL_WATER_MULT = 3.0f;

	public static final float OBSTRUCTION_SPAN_M = 0.42f;
	public static final float OBSTRUCTION_CLEAR_MAX = 0.15f;
	public static final float OBSTRUCTION_FIRE_BLOCK_THRESHOLD = 0.55f;
	public static final float OBSTRUCTION_HIGH_READY_UP_CLEARANCE_M = 0.45f;
	public static final float OBSTRUCTION_RAY_SPREAD_M = 0.035f;

	public static final float PRONE_DROP_DURATION_S = 0.42f;
	public static final float PRONE_RISE_DURATION_S = 0.48f;
	public static final float SPRINT_DIVE_FIRE_LOCKOUT_S = 0.55f;
	public static final float PRONE_CRAWL_STOP_READY_S = 0.22f;
	public static final float PRONE_DIVE_NOD_PEAK_DEG = 3.5f;

	public static final float COVER_MOUNT_MIN_DIST_M = 0.35f;
	public static final float COVER_MOUNT_MAX_DIST_M = 0.78f;
	public static final float COVER_MOUNT_MIN_DROP_M = 0.15f;
	public static final float COVER_MOUNT_MAX_DROP_M = 0.52f;
	public static final float COVER_MOUNT_MIN_SIGHTLINE_M = 1.20f;

	private static final float BURST_RESET_IDLE_S = 0.35f;
	private static final float MAX_SPRING_SUBSTEP_S = 0.008f;

	public enum ObstructionPose {
		CLEAR,
		RETRACTED,
		HIGH_READY,
		SIDE_TUCK
	}

	public record WallObstructionResult(
		float obstruction01,
		float nearestHitDistM,
		ObstructionPose pose,
		boolean fireBlocked,
		boolean adsCancelled
	) {
	}

	public record RecoilImpulse(
		float pitchKickDeg,
		float yawKickDeg,
		float springZKickM,
		float springPitchKickDeg,
		float springRollKickDeg
	) {
	}

	// Layer 1: Camera kick + 55% recovery
	private float cameraPitchDeg;
	private float cameraYawDeg;
	private float pendingRecoveryDeg;
	private float recoveryRemainingS;
	private float pendingApplyPitchDeltaDeg;
	private float pendingApplyYawDeltaDeg;
	private int burstCount;
	private float timeSinceShotS = 10.0f;

	// Layer 2: 2nd-order weapon spring-damper
	private float springZM;
	private float springZVel;
	private float springPitchDeg;
	private float springPitchVel;
	private float springRollDeg;
	private float springRollVel;
	private float springOmegaN = SPRING_OMEGA_DEFAULT;
	private float springZeta = SPRING_DAMPING_ZETA;

	// Layer 3: Weight lag & Lissajous breath sway
	private float lagYawDeg;
	private float lagPitchDeg;
	private float breathPhaseS;
	private float holdBreathUsedS;
	private float breathExhaustedS;
	private float breathSwayXDeg;
	private float breathSwayYDeg;
	private float walkBobPhaseS;
	private float walkBobStrength01;

	// Barrel heat & smoothed obstruction
	private float heat01;
	private float smoothedObstruction01;

	// Stance eye-height & prone transitions
	private PlayerStance prevStance = PlayerStance.STANDING;
	private PlayerStance currStance = PlayerStance.STANDING;
	private float stanceTransElapsedS;
	private float stanceTransDurationS;
	private float fireLockoutS;
	private float crawlReadyDelayS;
	private boolean crawling;
	private float diveNodTimerS = 1.0f;
	private boolean diveNodActive;

	public void reset() {
		cameraPitchDeg = 0.0f;
		cameraYawDeg = 0.0f;
		pendingRecoveryDeg = 0.0f;
		recoveryRemainingS = 0.0f;
		pendingApplyPitchDeltaDeg = 0.0f;
		pendingApplyYawDeltaDeg = 0.0f;
		burstCount = 0;
		timeSinceShotS = 10.0f;
		springZM = 0.0f;
		springZVel = 0.0f;
		springPitchDeg = 0.0f;
		springPitchVel = 0.0f;
		springRollDeg = 0.0f;
		springRollVel = 0.0f;
		springOmegaN = SPRING_OMEGA_DEFAULT;
		springZeta = SPRING_DAMPING_ZETA;
		lagYawDeg = 0.0f;
		lagPitchDeg = 0.0f;
		breathPhaseS = 0.0f;
		holdBreathUsedS = 0.0f;
		breathExhaustedS = 0.0f;
		breathSwayXDeg = 0.0f;
		breathSwayYDeg = 0.0f;
		walkBobPhaseS = 0.0f;
		walkBobStrength01 = 0.0f;
		heat01 = 0.0f;
		smoothedObstruction01 = 0.0f;
		prevStance = PlayerStance.STANDING;
		currStance = PlayerStance.STANDING;
		stanceTransElapsedS = 0.0f;
		stanceTransDurationS = 0.0f;
		fireLockoutS = 0.0f;
		crawlReadyDelayS = 0.0f;
		crawling = false;
		diveNodTimerS = 1.0f;
		diveNodActive = false;
	}

	/**
	 * Applies one fired shot across CameraKick (Layer 1), 2nd-order WeaponSpring (Layer 2), and barrel heat.
	 */
	public RecoilImpulse onShot(
		WeaponDef weapon,
		float attachVMult,
		float attachHMult,
		PlayerStance stance,
		boolean mounted,
		float medRecoilMult,
		float rngSigned
	) {
		float av = sanitizeClamped(attachVMult, 0.25f, 2.5f, 1.0f);
		float ah = sanitizeClamped(attachHMult, 0.25f, 2.5f, 1.0f);
		float medR = sanitizeClamped(medRecoilMult, 0.5f, 4.0f, 1.0f);
		float r = sanitizeClamped(rngSigned, -1.0f, 1.0f, 0.0f);
		PlayerStance safeStance = stance == null ? PlayerStance.STANDING : stance;

		float postureMult = mounted
			? Math.min(safeStance.recoilMult(), MOUNTED_RECOIL_MULT)
			: safeStance.recoilMult();

		float first = weapon != null ? sanitizeClamped(weapon.firstShotMult(), 0.5f, 3.0f, 1.35f) : 1.35f;
		float sustained = weapon != null ? sanitizeClamped(weapon.sustainedMult(), 0.3f, 2.0f, 0.78f) : 0.78f;
		float phaseMult = switch (burstCount) {
			case 0 -> first;
			case 1 -> first + (1.0f - first) * 0.45f;
			case 2 -> 1.0f;
			case 3 -> 1.0f + (sustained - 1.0f) * 0.60f;
			default -> sustained;
		};

		float baseV = weapon != null ? sanitizeClamped(weapon.baseRecoilV(), 0.0f, 15.0f, 1.25f) : 1.25f;
		float baseH = weapon != null ? sanitizeClamped(weapon.baseRecoilH(), 0.0f, 15.0f, 0.42f) : 0.42f;
		float yawBias = weapon != null ? sanitizeClamped(weapon.recoilYawBiasDeg(), -5.0f, 5.0f, 0.0f) : 0.0f;
		float profile = weapon != null ? sanitizeClamped(weapon.recoilProfileScale(), 0.4f, 2.0f, 1.0f) : 1.0f;

		float pitchKickDeg = baseV * postureMult * av * medR * phaseMult;
		float yawKickDeg = (yawBias + r * baseH) * postureMult * ah * medR;

		cameraPitchDeg += pitchKickDeg;
		cameraYawDeg += yawKickDeg;
		pendingApplyPitchDeltaDeg += pitchKickDeg;
		pendingApplyYawDeltaDeg += yawKickDeg;
		pendingRecoveryDeg += pitchKickDeg * CAMERA_RECOVERY_FRACTION;
		recoveryRemainingS = CAMERA_RECOVERY_DURATION_S;
		burstCount = Math.min(burstCount + 1, 1000);
		timeSinceShotS = 0.0f;

		float ergo01 = weapon != null ? sanitizeClamped(weapon.baseErgo(), 0.0f, 100.0f, 60.0f) / 100.0f : 0.60f;
		springOmegaN = SPRING_OMEGA_MIN + (SPRING_OMEGA_MAX - SPRING_OMEGA_MIN) * ergo01;
		springZeta = SPRING_DAMPING_ZETA;

		float springScale = Math.clamp(postureMult * av * medR * profile, 0.25f, 2.5f);
		float springZKickM = Math.clamp(0.038f * springScale, 0.015f, 0.048f);
		float springPitchKickDeg = Math.clamp(4.2f * springScale, 1.6f, 5.5f);
		float springRollKickDeg = Math.clamp(r * 1.4f * springScale, -1.4f, 1.4f);

		springZM = Math.min(0.08f, springZM + springZKickM);
		springZVel += springZKickM * 10.0f;
		springPitchDeg = Math.min(15.0f, springPitchDeg + springPitchKickDeg);
		springPitchVel += springPitchKickDeg * 8.0f;
		springRollDeg = Math.clamp(springRollDeg + springRollKickDeg, -6.0f, 6.0f);
		springRollVel += springRollKickDeg * 8.0f;

		float heatAdd = weapon != null ? sanitizeClamped(weapon.heatPerShot(), 0.0f, 0.25f, 0.0115f) : 0.0115f;
		heat01 = Math.clamp(heat01 + heatAdd, 0.0f, 1.0f);

		return new RecoilImpulse(pitchKickDeg, yawKickDeg, springZKickM, springPitchKickDeg, springRollKickDeg);
	}

	/**
	 * Adds camera look turn delta to weapon weight inertia lag (scaled by {@code 100 - effectiveErgo}).
	 */
	public void addMouseLookDelta(float dYawDeg, float dPitchDeg, float effectiveErgo) {
		if (!Float.isFinite(dYawDeg) || !Float.isFinite(dPitchDeg)) {
			return;
		}
		float weightFactor = Math.clamp((100.0f - sanitizeClamped(effectiveErgo, 0.0f, 100.0f, 58.0f)) / 100.0f, 0.15f, 1.0f);
		float gain = 0.08f + 0.18f * weightFactor;
		lagYawDeg = Math.clamp(lagYawDeg - dYawDeg * gain, -7.5f, 7.5f);
		lagPitchDeg = Math.clamp(lagPitchDeg - dPitchDeg * gain, -5.5f, 5.5f);
	}

	public void beginStanceTransition(PlayerStance from, PlayerStance to, float durationS, boolean fromSprint) {
		PlayerStance safeFrom = from == null ? currStance : from;
		PlayerStance safeTo = to == null ? PlayerStance.STANDING : to;
		if (safeFrom == safeTo) {
			return;
		}
		this.prevStance = safeFrom;
		this.currStance = safeTo;
		this.stanceTransElapsedS = 0.0f;
		this.stanceTransDurationS = Math.max(0.05f, Float.isFinite(durationS) ? durationS : PRONE_DROP_DURATION_S);
		if (safeTo == PlayerStance.PRONE) {
			this.diveNodActive = true;
			this.diveNodTimerS = 0.0f;
			if (fromSprint) {
				this.fireLockoutS = Math.max(this.fireLockoutS, SPRINT_DIVE_FIRE_LOCKOUT_S);
			}
		} else {
			this.crawling = false;
			this.crawlReadyDelayS = 0.0f;
		}
	}

	/**
	 * Steps recovery, 2nd-order spring-damper, weight lag, Lissajous breath, stance timers, and barrel cooling.
	 */
	public void step(
		float dtS,
		boolean ads,
		boolean holdBreath,
		PlayerStance stance,
		boolean mounted,
		float horizSpeedMps,
		boolean inRain,
		boolean inWater
	) {
		step(dtS, ads, holdBreath, stance, mounted, 1.0f, horizSpeedMps, inRain, inWater);
	}

	public void step(
		float dtS,
		boolean ads,
		boolean holdBreath,
		PlayerStance stance,
		boolean mounted,
		float medAimSwayMult,
		float horizSpeedMps,
		boolean inRain,
		boolean inWater
	) {
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return;
		}
		PlayerStance safeStance = stance == null ? currStance : stance;
		float safeMedSway = sanitizeClamped(medAimSwayMult, 0.5f, 5.0f, 1.0f);

		timeSinceShotS += dtS;
		if (timeSinceShotS >= BURST_RESET_IDLE_S) {
			burstCount = 0;
		}

		// Layer 1: 55% vertical camera kick recovery over 0.22 s
		if (pendingRecoveryDeg > 0.0f && recoveryRemainingS > 0.0f) {
			float stepDt = Math.min(dtS, recoveryRemainingS);
			float frac = Math.clamp(stepDt / recoveryRemainingS, 0.0f, 1.0f);
			float recovered = pendingRecoveryDeg * frac;
			pendingRecoveryDeg = Math.max(0.0f, pendingRecoveryDeg - recovered);
			recoveryRemainingS = Math.max(0.0f, recoveryRemainingS - stepDt);
			cameraPitchDeg -= recovered;
			pendingApplyPitchDeltaDeg -= recovered;
		}

		// Layer 2: substepped 2nd-order weapon spring-damper
		float omega = Math.clamp(springOmegaN, SPRING_OMEGA_MIN, SPRING_OMEGA_MAX);
		float zeta = Math.clamp(springZeta, 0.2f, 2.0f);
		float remaining = dtS;
		while (remaining > 0.0f) {
			float sub = Math.min(remaining, MAX_SPRING_SUBSTEP_S);
			stepSpringZ(omega, zeta, sub);
			stepSpringPitch(omega, zeta, sub);
			stepSpringRoll(omega, zeta, sub);
			remaining -= sub;
		}

		// Layer 3a: exponential weight lag damping
		float lagDecay = (float) Math.exp(-11.0 * dtS);
		lagYawDeg *= lagDecay;
		lagPitchDeg *= lagDecay;

		// Layer 3b: Lissajous breath (0.11 Hz X, 0.22 Hz Y) + LCtrl hold-breath up to 5.5 s
		breathPhaseS = (breathPhaseS + dtS) % 1000.0f;
		float breathScale;
		if (breathExhaustedS > 0.0f) {
			breathExhaustedS = Math.max(0.0f, breathExhaustedS - dtS);
			holdBreathUsedS = Math.max(0.0f, holdBreathUsedS - dtS);
			breathScale = 1.65f;
		} else if (ads && holdBreath && holdBreathUsedS < HOLD_BREATH_MAX_S) {
			holdBreathUsedS += dtS;
			if (holdBreathUsedS >= HOLD_BREATH_MAX_S) {
				breathExhaustedS = HOLD_BREATH_EXHAUST_S;
			}
			breathScale = HOLD_BREATH_DAMPING_MULT;
		} else {
			holdBreathUsedS = Math.max(0.0f, holdBreathUsedS - dtS * 1.2f);
			breathScale = 1.0f;
		}

		float postureSway = mounted
			? Math.min(safeStance.swayMult(), MOUNTED_SWAY_MULT)
			: safeStance.swayMult();
		float baseAmpDeg = ads ? 0.14f : 0.24f;
		float totalAmp = baseAmpDeg * breathScale * postureSway * safeMedSway;
		breathSwayXDeg = (float) Math.sin(Math.PI * 2.0 * 0.11 * breathPhaseS) * totalAmp;
		breathSwayYDeg = (float) Math.sin(Math.PI * 2.0 * 0.22 * breathPhaseS) * totalAmp;

		float safeSpeed = Float.isFinite(horizSpeedMps) ? Math.max(0.0f, horizSpeedMps) : 0.0f;
		float targetBob = Math.clamp(safeSpeed / 4.3f, 0.0f, 1.0f);
		walkBobStrength01 += (targetBob - walkBobStrength01) * Math.min(1.0f, dtS * 10.0f);
		float bobFreq = safeStance == PlayerStance.PRONE ? 1.8f : (safeSpeed > 4.6f ? 2.6f : 1.9f);
		walkBobPhaseS = (walkBobPhaseS + dtS * bobFreq * (float) (Math.PI * 2.0)) % (float) (Math.PI * 200.0);

		// Stance eye-height & prone crawl settle timers
		if (stanceTransDurationS > 0.0f) {
			stanceTransElapsedS = Math.min(stanceTransDurationS, stanceTransElapsedS + dtS);
		}
		fireLockoutS = Math.max(0.0f, fireLockoutS - dtS);
		if (safeStance == PlayerStance.PRONE) {
			if (safeSpeed > 0.25f) {
				crawling = true;
				crawlReadyDelayS = PRONE_CRAWL_STOP_READY_S;
			} else {
				crawling = false;
				crawlReadyDelayS = Math.max(0.0f, crawlReadyDelayS - dtS);
			}
		} else {
			crawling = false;
			crawlReadyDelayS = 0.0f;
		}

		if (diveNodActive) {
			diveNodTimerS += dtS;
			if (diveNodTimerS >= PRONE_DROP_DURATION_S + 0.30f) {
				diveNodActive = false;
			}
		}

		// Barrel cooling
		float coolMult = inWater ? HEAT_COOL_WATER_MULT : (inRain ? HEAT_COOL_RAIN_MULT : 1.0f);
		heat01 = Math.clamp(heat01 - HEAT_COOL_RATE_PER_S * coolMult * dtS, 0.0f, 1.0f);
	}

	public void stepSmoothedObstruction(float targetObstruction01, float dtS) {
		float target = sanitizeClamped(targetObstruction01, 0.0f, 1.0f, 0.0f);
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			smoothedObstruction01 = target;
			return;
		}
		float alpha = 1.0f - (float) Math.exp(-18.0 * dtS);
		smoothedObstruction01 += (target - smoothedObstruction01) * alpha;
	}

	public float consumePendingApplyPitchDeltaDeg() {
		float d = pendingApplyPitchDeltaDeg;
		pendingApplyPitchDeltaDeg = 0.0f;
		return d;
	}

	public float consumePendingApplyYawDeltaDeg() {
		float d = pendingApplyYawDeltaDeg;
		pendingApplyYawDeltaDeg = 0.0f;
		return d;
	}

	public float cameraPitchDeg() {
		return cameraPitchDeg;
	}

	public float cameraYawDeg() {
		return cameraYawDeg;
	}

	public float pendingRecoveryDeg() {
		return pendingRecoveryDeg;
	}

	public float springZM() {
		return springZM;
	}

	public float springPitchDeg() {
		return springPitchDeg;
	}

	public float springRollDeg() {
		return springRollDeg;
	}

	public float lagYawDeg() {
		return lagYawDeg;
	}

	public float lagPitchDeg() {
		return lagPitchDeg;
	}

	public float breathSwayXDeg() {
		return breathSwayXDeg;
	}

	public float breathSwayYDeg() {
		return breathSwayYDeg;
	}

	public float walkBobPhaseRad() {
		return walkBobPhaseS;
	}

	public float walkBobStrength01() {
		return walkBobStrength01;
	}

	public float heat01() {
		return heat01;
	}

	public float smoothedObstruction01() {
		return smoothedObstruction01;
	}

	public boolean isHoldingBreathActive() {
		return holdBreathUsedS > 0.0f && breathExhaustedS <= 0.0f;
	}

	public float stanceTransitionProgress01() {
		if (stanceTransDurationS <= 0.0f) {
			return 1.0f;
		}
		float t = Math.clamp(stanceTransElapsedS / stanceTransDurationS, 0.0f, 1.0f);
		return t * t * (3.0f - 2.0f * t);
	}

	public float currentEyeHeightM() {
		float t = stanceTransitionProgress01();
		float a = prevStance.eyeHeightM();
		float b = currStance.eyeHeightM();
		return a + (b - a) * t;
	}

	public float proneProgress01() {
		float t = stanceTransitionProgress01();
		float a = prevStance == PlayerStance.PRONE ? 1.0f : 0.0f;
		float b = currStance == PlayerStance.PRONE ? 1.0f : 0.0f;
		return a + (b - a) * t;
	}

	/**
	 * Returns subtle positive downward dive nod ({@code +3.5°} peak when touching down into prone).
	 */
	public float diveNodPitchDeg() {
		if (!diveNodActive) {
			return 0.0f;
		}
		float touchDown = PRONE_DROP_DURATION_S * 0.85f;
		if (diveNodTimerS < touchDown) {
			float u = Math.clamp(diveNodTimerS / Math.max(0.05f, touchDown), 0.0f, 1.0f);
			return PRONE_DIVE_NOD_PEAK_DEG * u * u;
		}
		float decay = Math.clamp((diveNodTimerS - touchDown) / 0.28f, 0.0f, 1.0f);
		return PRONE_DIVE_NOD_PEAK_DEG * (1.0f - decay) * (1.0f - decay);
	}

	public boolean canFireFromStance() {
		return fireLockoutS <= 0.0f && !crawling && crawlReadyDelayS <= 0.0f;
	}

	public boolean isCrawling() {
		return crawling;
	}

	/**
	 * 3-ray wall-obstruction solver: uses nearest hit among center and {@code ±0.035 m} spread rays.
	 * {@code obstruction01 = clamp((L_eff - nearestHit) / 0.42, 0, 1)}.
	 * Classification: {@code CLEAR (0..0.15)}, {@code RETRACTED (0.15..0.55)},
	 * {@code HIGH_READY (>0.55, upClear >= 0.45)}, {@code SIDE_TUCK (>0.55, upClear < 0.45)}.
	 */
	public static WallObstructionResult solveWallObstruction(
		float effectiveBarrelLenM,
		float rayCenterDistM,
		float rayLeftDistM,
		float rayRightDistM,
		float upClearanceM
	) {
		float nearest = Float.POSITIVE_INFINITY;
		if (Float.isFinite(rayCenterDistM) && rayCenterDistM >= 0.0f) {
			nearest = Math.min(nearest, rayCenterDistM);
		}
		if (Float.isFinite(rayLeftDistM) && rayLeftDistM >= 0.0f) {
			nearest = Math.min(nearest, rayLeftDistM);
		}
		if (Float.isFinite(rayRightDistM) && rayRightDistM >= 0.0f) {
			nearest = Math.min(nearest, rayRightDistM);
		}
		if (!Float.isFinite(effectiveBarrelLenM) || effectiveBarrelLenM <= 0.0f || !Float.isFinite(nearest)) {
			return new WallObstructionResult(0.0f, Float.POSITIVE_INFINITY, ObstructionPose.CLEAR, false, false);
		}
		float obs = Math.clamp((effectiveBarrelLenM - nearest) / OBSTRUCTION_SPAN_M, 0.0f, 1.0f);
		ObstructionPose pose = classifyObstruction(obs, upClearanceM);
		boolean blocked = isObstructionFireBlocked(obs);
		return new WallObstructionResult(obs, nearest, pose, blocked, blocked);
	}

	public static ObstructionPose classifyObstruction(float obstruction01, float upClearanceM) {
		if (!Float.isFinite(obstruction01) || obstruction01 <= OBSTRUCTION_CLEAR_MAX) {
			return ObstructionPose.CLEAR;
		}
		if (obstruction01 <= OBSTRUCTION_FIRE_BLOCK_THRESHOLD) {
			return ObstructionPose.RETRACTED;
		}
		if (Float.isFinite(upClearanceM) && upClearanceM >= OBSTRUCTION_HIGH_READY_UP_CLEARANCE_M) {
			return ObstructionPose.HIGH_READY;
		}
		return ObstructionPose.SIDE_TUCK;
	}

	public static boolean isObstructionFireBlocked(float obstruction01) {
		return !Float.isFinite(obstruction01) || obstruction01 > OBSTRUCTION_FIRE_BLOCK_THRESHOLD;
	}

	/**
	 * Pure cover-mount detector: solid waist/chest-high block directly under the barrel
	 * ({@code 0.35..0.78 m} ahead, {@code 0.15..0.52 m} below eyes) with clear sightline {@code >= 1.2 m}.
	 */
	public static boolean detectCoverMount(
		PlayerStance stance,
		boolean adsActive,
		boolean moving,
		boolean hasSupportBlock,
		float supportDistM,
		float supportDropBelowEyeM,
		float sightlineClearM
	) {
		if (!adsActive || moving || !hasSupportBlock || stance == null || stance == PlayerStance.PRONE) {
			return false;
		}
		if (!Float.isFinite(supportDistM) || !Float.isFinite(supportDropBelowEyeM) || !Float.isFinite(sightlineClearM)) {
			return false;
		}
		return supportDistM >= COVER_MOUNT_MIN_DIST_M
			&& supportDistM <= COVER_MOUNT_MAX_DIST_M
			&& supportDropBelowEyeM >= COVER_MOUNT_MIN_DROP_M
			&& supportDropBelowEyeM <= COVER_MOUNT_MAX_DROP_M
			&& sightlineClearM >= COVER_MOUNT_MIN_SIGHTLINE_M;
	}

	/**
	 * Clamps mathematical pitch (positive = up, negative = down) to {@code [-30°, +55°]} in {@code Prone}.
	 */
	public static float clampMathPitchDeg(float pitchDeg, PlayerStance stance) {
		PlayerStance s = stance == null ? PlayerStance.STANDING : stance;
		return Math.clamp(Float.isFinite(pitchDeg) ? pitchDeg : 0.0f, s.minPitchDeg(), s.maxPitchDeg());
	}

	/**
	 * Clamps Minecraft {@code xRot} (negative = looking up, positive = looking down) to {@code [-55°, +30°]} in {@code Prone}.
	 */
	public static float clampMinecraftXRotDeg(float xRotDeg, PlayerStance stance) {
		PlayerStance s = stance == null ? PlayerStance.STANDING : stance;
		float minXRot = -s.maxPitchDeg();
		float maxXRot = -s.minPitchDeg();
		return Math.clamp(Float.isFinite(xRotDeg) ? xRotDeg : 0.0f, minXRot, maxXRot);
	}

	private void stepSpringZ(float omega, float zeta, float dt) {
		float acc = -(omega * omega) * springZM - 2.0f * zeta * omega * springZVel;
		springZVel += acc * dt;
		springZM += springZVel * dt;
		if (!Float.isFinite(springZM) || !Float.isFinite(springZVel)) {
			springZM = 0.0f;
			springZVel = 0.0f;
		}
	}

	private void stepSpringPitch(float omega, float zeta, float dt) {
		float acc = -(omega * omega) * springPitchDeg - 2.0f * zeta * omega * springPitchVel;
		springPitchVel += acc * dt;
		springPitchDeg += springPitchVel * dt;
		if (!Float.isFinite(springPitchDeg) || !Float.isFinite(springPitchVel)) {
			springPitchDeg = 0.0f;
			springPitchVel = 0.0f;
		}
	}

	private void stepSpringRoll(float omega, float zeta, float dt) {
		float acc = -(omega * omega) * springRollDeg - 2.0f * zeta * omega * springRollVel;
		springRollVel += acc * dt;
		springRollDeg += springRollVel * dt;
		if (!Float.isFinite(springRollDeg) || !Float.isFinite(springRollVel)) {
			springRollDeg = 0.0f;
			springRollVel = 0.0f;
		}
	}

	private static float sanitizeClamped(float v, float min, float max, float fallback) {
		return Float.isFinite(v) ? Math.clamp(v, min, max) : fallback;
	}
}

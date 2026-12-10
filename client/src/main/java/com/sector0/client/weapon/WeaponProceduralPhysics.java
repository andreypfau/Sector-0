package com.sector0.client.weapon;

import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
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
	public static final float CAMERA_RECOVERY_FRACTION = 0.34f;
	public static final float CAMERA_RECOVERY_DURATION_S = 0.36f;
	public static final float CAMERA_RECOVERY_DELAY_S = 0.135f;
	public static final float CAMERA_RECOVERY_TAU_S = 0.24f;
	public static final float CAMERA_RECOVERY_CAP_DEG = 2.6f;
	private static final float CAMERA_KICK_RISE_TAU_S = 0.022f;
	public static final float MOUNTED_RECOIL_MULT = 0.38f;
	public static final float MOUNTED_SWAY_MULT = 0.32f;

	public static final float SPRING_OMEGA_MIN = 23.0f;
	public static final float SPRING_OMEGA_DEFAULT = 26.5f;
	public static final float SPRING_OMEGA_MAX = 30.0f;
	public static final float SPRING_DAMPING_ZETA = 0.82f;
	public static final float FOV_PUNCH_RISE_S = 0.03f;
	public static final float FOV_PUNCH_DECAY_S = 0.11f;
	public static final float FLYBY_FLINCH_DECAY_TAU_S = 0.11f;

	public static final float HOLD_BREATH_MAX_S = 5.5f;
	public static final float HOLD_BREATH_EXHAUST_S = 4.0f;
	public static final float HOLD_BREATH_DAMPING_MULT = 0.18f; // 82% damping

	public static final float SHOT_HEAT_BASE = 0.0060f;
	public static final float SHOT_HEAT_SUPPRESSED = 0.0080f;
	public static final float HEAT_COOL_RATE_PER_S = 0.015f;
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

	public static final float ROLL_DURATION_S = 0.56f;
	public static final float ROLL_COOLDOWN_S = 1.05f;
	public static final float ROLL_IMPULSE_WINDOW_S = 0.34f;
	public static final float ROLL_PRONE_SPEED_MPS = 4.5f;
	public static final float ROLL_UPRIGHT_SPEED_MPS = 5.4f;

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
		float springRollKickDeg,
		float fovPunchDeg,
		float cameraShockRollDeg
	) {
		public RecoilImpulse(
			float pitchKickDeg,
			float yawKickDeg,
			float springZKickM,
			float springPitchKickDeg,
			float springRollKickDeg
		) {
			this(pitchKickDeg, yawKickDeg, springZKickM, springPitchKickDeg, springRollKickDeg, 0.0f, 0.0f);
		}
	}

	/**
	 * 5-channel physiological state feeding Block 3 weapon &amp; camera aim dynamics:
	 * pain tremor/spasms, arm injury cant/sag/lag, exertion/low stamina heave, concussion/flyby flinch,
	 * and adrenaline cardiac pulse / morphine viscosity.
	 */
	public record PhysioAimInput(
		float effectivePain01,
		float leftArmHpRatio,
		float rightArmHpRatio,
		boolean leftArmFractured,
		boolean rightArmFractured,
		float legStamina01,
		float armStamina01,
		boolean legExhausted,
		boolean armExhausted,
		float energy01,
		float concussion01,
		float adrenaline01,
		float morphine01,
		boolean mounted,
		boolean prone,
		float adsT
	) {
		public static final PhysioAimInput HEALTHY = new PhysioAimInput(
			0.0f, 1.0f, 1.0f, false, false,
			1.0f, 1.0f, false, false, 1.0f,
			0.0f, 0.0f, 0.0f, false, false, 0.0f
		);
	}

	// Layer 1: Camera kick (smooth rise) + pause-gated 55% recovery
	private float cameraPitchDeg;
	private float cameraYawDeg;
	private float queuedKickPitchDeg;
	private float queuedKickYawDeg;
	private float pendingRecoveryDeg;
	private float recoveryRemainingS;
	private float pendingApplyPitchDeltaDeg;
	private float pendingApplyYawDeltaDeg;
	private int burstCount;
	private float timeSinceShotS = 10.0f;

	// Layer 2: Critically damped 2nd-order weapon spring-damper (zero downward overshoot)
	private float springZM;
	private float springZVel;
	private float springYM;
	private float springYVel;
	private float springPitchDeg;
	private float springPitchVel;
	private float springYawDeg;
	private float springYawVel;
	private float springRollDeg;
	private float springRollVel;
	private float springOmegaN = SPRING_OMEGA_DEFAULT;
	private float springZeta = SPRING_DAMPING_ZETA;

	// CoD MW punchy mechanical bolt vibration, FOV punch (+0.8..1.4 deg) & camera shock roll (±0.45 deg)
	private float boltVibePhaseS;
	private float boltVibeAmp;
	private float fovPunchDeg;
	private float fovPunchPeakDeg;
	private float fovPunchElapsedS = 1.0f;
	private float cameraShockRollDeg;
	private float cameraShockRollVel;

	// Block 3: 5 independent physiological aim & hand channels
	private float physioClockS;
	private float painSpasmTimerS = 3.2f;
	private float painSpasmPitchDeg;
	private float painSpasmYawDeg;
	private float painSpasmRollDeg;
	private float flybyFlinchPitchDeg;
	private float flybyFlinchYawDeg;
	private float flybyFlinchRollDeg;
	private float physioWeaponPitchDeg;
	private float physioWeaponYawDeg;
	private float physioWeaponRollDeg;
	private float physioWeaponShiftXM;
	private float physioWeaponShiftYM;
	private float physioCameraRollDeg;
	private float physioCardiacPitchDeg;
	private float physioMouseLagMult = 1.0f;
	private float physioAdsSpeedMult = 1.0f;
	private float physioHoldBreathCapMult = 1.0f;
	private float physioBreathHeavePhaseS;

	// Layer 3: Spring-damped weight lag, Lissajous breath sway & full on-foot movement kinematics
	private float lagYawDeg;
	private float lagYawVel;
	private float lagPitchDeg;
	private float lagPitchVel;
	private float lagRollDeg;
	private float lagRollVel;
	private float lagShiftXM;
	private float lagShiftXVel;
	private float lagShiftYM;
	private float lagShiftYVel;
	private float breathPhaseS;
	private float holdBreathUsedS;
	private float breathExhaustedS;
	private float breathSwayXDeg;
	private float breathSwayYDeg;
	private float walkBobPhaseS;
	private float walkBobStrength01;
	private float crawlPhaseRad;
	private float sprintBlend01;
	private float crouchBlend01;
	private float crawlBlend01;
	private float strafeSmooth;
	private float forwardSmooth;
	private float verticalLagYM;
	private float verticalLagPitchDeg;
	private float landingDipYM;
	private float landingDipVel;
	private float landingBodyComp01;
	private float landingBodyCompVel;
	private float crawlSpeedSmoothMps;
	private float crawlStopHoldS;
	private float pendingLandingSoundImpact01;
	private float landingSoundCooldownS;
	private boolean prevOnGround = true;
	private float prevVelYMps;
	private float peakAirFallSpeedMps;
	private float airTimeS;
	private float camPitchKickDeg;
	private float camPitchKickVel;
	private float adsBobBlend01;
	private boolean lastMounted;
	private float cameraBobOffsetXM;
	private float cameraBobOffsetYM;
	private float cameraBobRollDeg;
	private float cameraPitchKickDeg;

	// Tactical combat roll (CapsLock, works armed & unarmed, standing/crouching/prone)
	public static final float PRONE_ROLL_FIRE_READY_S = 0.22f;
	private static final float POST_ROLL_CRAWL_GRACE_S = 0.28f;
	private boolean rollActive;
	private boolean rollProne;
	private float rollDirSide;
	private float rollDirFwd;
	private float rollElapsedS;
	private float rollCooldownS;
	private float postRollCrawlGraceS;
	private float rollWorldDirX;
	private float rollWorldDirZ;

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
		queuedKickPitchDeg = 0.0f;
		queuedKickYawDeg = 0.0f;
		pendingRecoveryDeg = 0.0f;
		recoveryRemainingS = 0.0f;
		pendingApplyPitchDeltaDeg = 0.0f;
		pendingApplyYawDeltaDeg = 0.0f;
		burstCount = 0;
		timeSinceShotS = 10.0f;
		springZM = 0.0f;
		springZVel = 0.0f;
		springYM = 0.0f;
		springYVel = 0.0f;
		springPitchDeg = 0.0f;
		springPitchVel = 0.0f;
		springYawDeg = 0.0f;
		springYawVel = 0.0f;
		springRollDeg = 0.0f;
		springRollVel = 0.0f;
		springOmegaN = SPRING_OMEGA_DEFAULT;
		springZeta = SPRING_DAMPING_ZETA;
		boltVibePhaseS = 0.0f;
		boltVibeAmp = 0.0f;
		fovPunchDeg = 0.0f;
		fovPunchPeakDeg = 0.0f;
		fovPunchElapsedS = 1.0f;
		cameraShockRollDeg = 0.0f;
		cameraShockRollVel = 0.0f;
		physioClockS = 0.0f;
		painSpasmTimerS = 3.2f;
		painSpasmPitchDeg = 0.0f;
		painSpasmYawDeg = 0.0f;
		painSpasmRollDeg = 0.0f;
		flybyFlinchPitchDeg = 0.0f;
		flybyFlinchYawDeg = 0.0f;
		flybyFlinchRollDeg = 0.0f;
		physioWeaponPitchDeg = 0.0f;
		physioWeaponYawDeg = 0.0f;
		physioWeaponRollDeg = 0.0f;
		physioWeaponShiftXM = 0.0f;
		physioWeaponShiftYM = 0.0f;
		physioCameraRollDeg = 0.0f;
		physioCardiacPitchDeg = 0.0f;
		physioMouseLagMult = 1.0f;
		physioAdsSpeedMult = 1.0f;
		physioHoldBreathCapMult = 1.0f;
		physioBreathHeavePhaseS = 0.0f;
		lagYawDeg = 0.0f;
		lagYawVel = 0.0f;
		lagPitchDeg = 0.0f;
		lagPitchVel = 0.0f;
		lagRollDeg = 0.0f;
		lagRollVel = 0.0f;
		lagShiftXM = 0.0f;
		lagShiftXVel = 0.0f;
		lagShiftYM = 0.0f;
		lagShiftYVel = 0.0f;
		breathPhaseS = 0.0f;
		holdBreathUsedS = 0.0f;
		breathExhaustedS = 0.0f;
		breathSwayXDeg = 0.0f;
		breathSwayYDeg = 0.0f;
		walkBobPhaseS = 0.0f;
		walkBobStrength01 = 0.0f;
		crawlPhaseRad = 0.0f;
		sprintBlend01 = 0.0f;
		crouchBlend01 = 0.0f;
		crawlBlend01 = 0.0f;
		strafeSmooth = 0.0f;
		forwardSmooth = 0.0f;
		verticalLagYM = 0.0f;
		verticalLagPitchDeg = 0.0f;
		landingDipYM = 0.0f;
		landingDipVel = 0.0f;
		landingBodyComp01 = 0.0f;
		landingBodyCompVel = 0.0f;
		crawlSpeedSmoothMps = 0.0f;
		crawlStopHoldS = 0.0f;
		pendingLandingSoundImpact01 = 0.0f;
		landingSoundCooldownS = 0.0f;
		prevOnGround = true;
		prevVelYMps = 0.0f;
		peakAirFallSpeedMps = 0.0f;
		airTimeS = 0.0f;
		camPitchKickDeg = 0.0f;
		camPitchKickVel = 0.0f;
		adsBobBlend01 = 0.0f;
		lastMounted = false;
		cameraBobOffsetXM = 0.0f;
		cameraBobOffsetYM = 0.0f;
		cameraBobRollDeg = 0.0f;
		cameraPitchKickDeg = 0.0f;
		rollActive = false;
		rollProne = false;
		rollDirSide = 0.0f;
		rollDirFwd = 0.0f;
		rollElapsedS = 0.0f;
		rollCooldownS = 0.0f;
		postRollCrawlGraceS = 0.0f;
		rollWorldDirX = 0.0f;
		rollWorldDirZ = 0.0f;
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
		// Smoothly rise camera over ~22 ms and bank modest exponential recovery (never snapping down in 85 ms!)
		queuedKickPitchDeg += pitchKickDeg;
		queuedKickYawDeg += yawKickDeg;
		pendingRecoveryDeg = Math.min(CAMERA_RECOVERY_CAP_DEG, pendingRecoveryDeg + pitchKickDeg * CAMERA_RECOVERY_FRACTION);
		recoveryRemainingS = Math.max(0.18f, CAMERA_RECOVERY_DURATION_S);
		burstCount = Math.min(burstCount + 1, 1000);
		timeSinceShotS = 0.0f;

		float ergo01 = weapon != null ? sanitizeClamped(weapon.baseErgo(), 0.0f, 100.0f, 60.0f) / 100.0f : 0.60f;
		springOmegaN = SPRING_OMEGA_MIN + (SPRING_OMEGA_MAX - SPRING_OMEGA_MIN) * ergo01;
		springZeta = SPRING_DAMPING_ZETA;

		float springScale = Math.clamp(postureMult * av * medR * profile, 0.25f, 2.0f);
		// Tarkov-style recoil drives crisply BACK into the shoulder & elbow (+Z) instead of merely flipping the barrel up!
		float springZKickM = Math.clamp(0.062f * springScale, 0.032f, 0.088f);
		float springYKickM = Math.clamp(0.0024f * springScale, 0.0008f, 0.0048f);
		float springPitchKickDeg = Math.clamp(2.05f * springScale, 0.9f, 3.2f);
		float springYawKickDeg = Math.clamp((yawBias * 0.5f + r * 0.72f) * springScale, -1.05f, 1.05f);
		float springRollKickDeg = Math.clamp(r * 1.45f * springScale, -1.65f, 1.65f);
		float fovPunch = Math.clamp(0.75f + 0.45f * Math.clamp(springScale - 0.5f, 0.0f, 1.0f), 0.65f, 1.25f);
		float shockRoll = Math.clamp(r * 0.38f * Math.clamp(springScale, 0.5f, 1.2f), -0.40f, 0.40f);

		springZM = Math.min(0.105f, springZM + springZKickM * 0.78f);
		springZVel += springZKickM * 11.5f;
		springYM = Math.min(0.009f, springYM + springYKickM * 0.65f);
		springYVel += springYKickM * 4.2f;
		springPitchDeg = Math.min(4.6f, springPitchDeg + springPitchKickDeg * 0.54f);
		springPitchVel += springPitchKickDeg * 4.4f;
		springYawDeg = Math.clamp(springYawDeg + springYawKickDeg * 0.78f, -3.4f, 3.4f);
		springYawVel += springYawKickDeg * 5.6f;
		springRollDeg = Math.clamp(springRollDeg + springRollKickDeg * 0.80f, -4.6f, 4.6f);
		springRollVel += springRollKickDeg * 6.4f;

		// Crisp high-frequency bolt cycling impulse, subtle FOV punch & camera shock roll
		boltVibeAmp = 0.85f;
		boltVibePhaseS = 0.0f;
		fovPunchPeakDeg = Math.max(fovPunch, fovPunchDeg);
		fovPunchElapsedS = 0.0f;
		cameraShockRollDeg = Math.clamp(cameraShockRollDeg + shockRoll, -0.65f, 0.65f);
		cameraShockRollVel = Math.clamp(cameraShockRollVel + shockRoll * 12.0f, -18.0f, 18.0f);

		float rawHeat = weapon != null ? sanitizeClamped(weapon.heatPerShot(), 0.0f, 0.25f, SHOT_HEAT_BASE) : SHOT_HEAT_BASE;
		float heatAdd = rawHeat > 1e-5f ? rawHeat : SHOT_HEAT_BASE;
		heat01 = Math.clamp(heat01 + heatAdd, 0.0f, 1.0f);

		return new RecoilImpulse(
			pitchKickDeg, yawKickDeg, springZKickM, springPitchKickDeg, springRollKickDeg, fovPunch, shockRoll
		);
	}

	/**
	 * Applies a directional reflexive flinch impulse on the weapon (1.2..2.8 deg, decaying over ~0.28 s)
	 * when a supersonic round snaps close past the head or concussion strikes.
	 */
	public void triggerFlybyFlinch(float awaySideSign, float strength01) {
		float s = sanitizeClamped(strength01, 0.0f, 1.0f, 0.0f);
		if (s <= 1e-4f) {
			return;
		}
		float sign = awaySideSign < 0.0f ? -1.0f : 1.0f;
		float magDeg = 1.2f + 1.6f * s;
		flybyFlinchYawDeg = Math.clamp(flybyFlinchYawDeg + sign * magDeg, -3.4f, 3.4f);
		flybyFlinchRollDeg = Math.clamp(flybyFlinchRollDeg + sign * magDeg * 0.85f, -3.2f, 3.2f);
		flybyFlinchPitchDeg = Math.clamp(flybyFlinchPitchDeg - magDeg * 0.45f, -2.0f, 2.0f);
	}

	/**
	 * Evaluates the 5 independent Block 3 physiological aim/hand channels (Spec §5.2):
	 * <ol>
	 *   <li>Pain tremor (5–8 Hz irregular harmonics) + sporadic spasms (0.4..1.2 deg every 2.5..5.5 s) + ADS slowdown;</li>
	 *   <li>Arm injury/fracture cant (-2.5..-5.5 deg) &amp; sag, 1.6–2.4x turn lag, 50–80% shorter hold-breath (65% compensated by mount/prone);</li>
	 *   <li>Exertion/low stamina vertical breathing heave &amp; arm-fatigue ADS shake;</li>
	 *   <li>Concussion vestibular roll + directional bullet-flyby flinch decay;</li>
	 *   <li>Pharmacology: Adrenaline (-85% pain tremor, +15% ADS speed, 120–145 BPM cardiac pulse) &amp; Morphine (-100% pain tremor, +25% turn lag).</li>
	 * </ol>
	 */
	public void stepPhysioAim(float dtS, PhysioAimInput in) {
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return;
		}
		dtS = Math.min(dtS, 0.25f);
		PhysioAimInput p = in == null ? PhysioAimInput.HEALTHY : in;
		physioClockS = (physioClockS + dtS) % 10000.0f;

		float adren = sanitizeClamped(p.adrenaline01(), 0.0f, 1.0f, 0.0f);
		float morph = sanitizeClamped(p.morphine01(), 0.0f, 1.0f, 0.0f);
		float ads = sanitizeClamped(p.adsT(), 0.0f, 1.0f, 0.0f);
		float braceComp = (p.mounted() || p.prone()) ? 0.35f : 1.0f; // 65% compensation on cover mount or prone

		// Channel 1: Pain tremor (5-8 Hz incommensurate harmonics) + sporadic sharp spasms
		float rawPain = sanitizeClamped(p.effectivePain01(), 0.0f, 1.0f, 0.0f);
		float painDrugMask = (1.0f - 0.85f * adren) * (1.0f - morph);
		float activePain = rawPain > 0.12f ? ((rawPain - 0.12f) / 0.88f) * painDrugMask : 0.0f;
		float tremorPitch = 0.0f;
		float tremorYaw = 0.0f;
		float tremorRoll = 0.0f;
		if (activePain > 1e-4f) {
			float t = physioClockS;
			float h1 = (float) Math.sin(t * 33.7);
			float h2 = (float) Math.sin(t * 46.3 + 1.1);
			float h3 = (float) Math.cos(t * 51.9 + 2.3);
			float amp = activePain * (0.28f + 0.18f * ads) * (p.mounted() ? 0.45f : 1.0f);
			tremorYaw = (h1 * 0.55f + h2 * 0.30f + h3 * 0.15f) * amp;
			tremorPitch = (h2 * 0.50f - h1 * 0.25f + h3 * 0.25f) * amp;
			tremorRoll = (h3 * 0.60f + h1 * 0.40f) * amp * 2.2f;

			painSpasmTimerS -= dtS;
			if (painSpasmTimerS <= 0.0f) {
				float hash = (float) Math.sin(physioClockS * 17.31 + activePain * 13.7);
				float dir = hash >= 0.0f ? 1.0f : -1.0f;
				float mag = (0.40f + 0.80f * activePain) * (p.mounted() ? 0.45f : 1.0f);
				painSpasmPitchDeg = dir * mag * 0.85f;
				painSpasmYawDeg = -dir * mag * 0.70f;
				painSpasmRollDeg = dir * mag * 1.10f;
				painSpasmTimerS = 5.5f - 3.0f * activePain; // 2.5..5.5 s interval
			}
		} else {
			painSpasmTimerS = Math.max(painSpasmTimerS, 2.5f);
		}
		float spasmDecay = (float) Math.exp(-dtS / 0.11f);
		painSpasmPitchDeg *= spasmDecay;
		painSpasmYawDeg *= spasmDecay;
		painSpasmRollDeg *= spasmDecay;

		// Channel 2: Arm injury / fracture persistent cant (-2.5..-5.5 deg), sag, turn lag (1.6-2.4x) & hold-breath penalty
		float leftSev = computeArmInjurySeverity(p.leftArmHpRatio(), p.leftArmFractured());
		float rightSev = computeArmInjurySeverity(p.rightArmHpRatio(), p.rightArmFractured());
		float maxArmSev = Math.max(leftSev, rightSev);
		float armCantDeg = 0.0f;
		float armSagYM = 0.0f;
		float armSagPitch = 0.0f;
		if (maxArmSev > 1e-4f) {
			// In OpenGL +Z camera space, positive Z rotation tilts top-left (CCW toward left arm), negative tilts top-right.
			float sideSign = rightSev > leftSev + 0.05f ? -1.0f : 1.0f;
			armCantDeg = sideSign * (2.5f + 3.0f * maxArmSev) * braceComp;
			armSagYM = -(0.008f + 0.014f * maxArmSev) * braceComp;
			armSagPitch = -(0.45f + 0.95f * maxArmSev) * braceComp;
		}
		float armLagMult = maxArmSev > 1e-4f
			? 1.0f + (0.60f + 0.80f * maxArmSev) * braceComp
			: 1.0f;
		physioHoldBreathCapMult = maxArmSev > 1e-4f
			? Math.clamp(1.0f - (0.50f + 0.30f * maxArmSev) * braceComp, 0.20f, 1.0f)
			: 1.0f;

		// Channel 3: Exertion / low stamina (leg heave + arm shake/droop)
		float legStam = sanitizeClamped(p.legStamina01(), 0.0f, 1.0f, 1.0f);
		float armStam = sanitizeClamped(p.armStamina01(), 0.0f, 1.0f, 1.0f);
		float energy = sanitizeClamped(p.energy01(), 0.0f, 1.0f, 1.0f);
		float legExert = p.legExhausted() ? 1.0f : Math.clamp((0.40f - legStam) / 0.40f, 0.0f, 1.0f);
		float energyExert = Math.clamp((0.30f - energy) / 0.30f, 0.0f, 1.0f);
		float totalLegExert = Math.max(legExert, energyExert * 0.75f);
		float heaveFreqHz = 0.32f + 0.53f * totalLegExert; // 0.32..0.85 Hz living breathing cadence
		physioBreathHeavePhaseS = (physioBreathHeavePhaseS + dtS * heaveFreqHz * (float) (Math.PI * 2.0))
			% (float) (Math.PI * 200.0);
		float heaveSin = (float) Math.sin(physioBreathHeavePhaseS);
		float heavePitch = heaveSin * (0.65f * totalLegExert) * (p.mounted() ? 0.30f : 1.0f);
		float heaveYM = heaveSin * (0.0075f * totalLegExert) * (1.0f - ads * 0.45f) * (p.mounted() ? 0.25f : 1.0f);

		float armFatigue = p.armExhausted() ? 1.0f : Math.clamp((0.40f - armStam) / 0.40f, 0.0f, 1.0f);
		float armShakeYaw = 0.0f;
		float armShakePitch = 0.0f;
		float armDroopYM = 0.0f;
		if (armFatigue > 1e-4f) {
			float fScale = armFatigue * (p.mounted() ? 0.15f : 1.0f);
			armShakeYaw = (float) Math.sin(physioClockS * 19.4) * 0.32f * fScale;
			armShakePitch = (float) Math.cos(physioClockS * 23.1) * 0.28f * fScale - 0.55f * fScale * ads;
			armDroopYM = -0.009f * fScale * (0.4f + 0.6f * ads);
		}

		// Channel 4: Concussion vestibular roll & bullet-flyby directional flinch (0.28 s decay)
		float flinchDecay = (float) Math.exp(-dtS / FLYBY_FLINCH_DECAY_TAU_S);
		flybyFlinchPitchDeg *= flinchDecay;
		flybyFlinchYawDeg *= flinchDecay;
		flybyFlinchRollDeg *= flinchDecay;
		float conc = sanitizeClamped(p.concussion01(), 0.0f, 1.0f, 0.0f);
		float vestibularRoll = conc > 0.01f
			? ((float) Math.sin(physioClockS * 1.15) * 2.4f + (float) Math.sin(physioClockS * 2.05) * 0.7f) * conc
			: 0.0f;

		// Channel 5: Pharmacology (Adrenaline 120-145 BPM cardiac pulse & +15% ADS; Morphine +25% mouse lag viscosity)
		float cardiacPulsePitch = 0.0f;
		if (adren > 0.01f) {
			float bpm = 120.0f + 25.0f * adren;
			float beatPhase = (physioClockS * (bpm / 60.0f)) % 1.0f;
			float systolic = beatPhase < 0.18f
				? (float) Math.sin((beatPhase / 0.18f) * Math.PI)
				: (beatPhase < 0.32f ? 0.35f * (float) Math.sin(((beatPhase - 0.18f) / 0.14f) * Math.PI) : 0.0f);
			cardiacPulsePitch = systolic * 0.24f * adren * (0.45f + 0.55f * ads);
		}
		float painAdsMult = 1.0f / (1.0f + 0.35f * activePain);
		float adrenAdsMult = 1.0f + 0.15f * adren;
		physioAdsSpeedMult = Math.clamp(painAdsMult * adrenAdsMult, 0.55f, 1.35f);
		physioMouseLagMult = Math.clamp(armLagMult * (1.0f + 0.25f * morph), 1.0f, 3.0f);

		// Combine all 5 physiological channels cleanly
		physioWeaponPitchDeg = tremorPitch + painSpasmPitchDeg + armSagPitch + heavePitch + armShakePitch + flybyFlinchPitchDeg + cardiacPulsePitch;
		physioWeaponYawDeg = tremorYaw + painSpasmYawDeg + armShakeYaw + flybyFlinchYawDeg;
		physioWeaponRollDeg = tremorRoll + painSpasmRollDeg + armCantDeg + flybyFlinchRollDeg + vestibularRoll * 0.55f;
		physioWeaponShiftXM = (tremorYaw * 0.0024f) - (flybyFlinchYawDeg * 0.0032f);
		physioWeaponShiftYM = armSagYM + heaveYM + armDroopYM;
		physioCameraRollDeg = vestibularRoll * (1.0f - ads * 0.45f);
		physioCardiacPitchDeg = cardiacPulsePitch * (0.35f + 0.65f * ads);
	}

	private static float computeArmInjurySeverity(float hpRatio, boolean fractured) {
		float hp = sanitizeClamped(hpRatio, 0.0f, 1.0f, 1.0f);
		float hpSev = hp < 0.50f ? (0.50f - hp) / 0.50f : 0.0f;
		if (fractured) {
			return Math.max(0.65f, hpSev);
		}
		return hpSev;
	}

	/**
	 * Adds camera look turn delta to weapon weight inertia lag (scaled by {@code 100 - effectiveErgo}).
	 */
	public void addMouseLookDelta(float dYawDeg, float dPitchDeg, float effectiveErgo) {
		if (!Float.isFinite(dYawDeg) || !Float.isFinite(dPitchDeg)) {
			return;
		}
		float dy = Math.clamp(dYawDeg, -35.0f, 35.0f);
		float dp = Math.clamp(dPitchDeg, -35.0f, 35.0f);
		float weightFactor = Math.clamp((100.0f - sanitizeClamped(effectiveErgo, 0.0f, 100.0f, 58.0f)) / 100.0f, 0.15f, 1.0f);
		float physLag = physioMouseLagMult;
		float rotGain = (0.14f + 0.24f * weightFactor) * physLag;
		float shiftGain = (0.00115f + 0.00145f * weightFactor) * Math.min(physLag, 2.0f);
		lagYawDeg = Math.clamp(lagYawDeg - dy * rotGain, -10.5f, 10.5f);
		lagYawVel = Math.clamp(lagYawVel - dy * rotGain * 4.5f, -95.0f, 95.0f);
		lagPitchDeg = Math.clamp(lagPitchDeg + dp * rotGain, -7.8f, 7.8f);
		lagPitchVel = Math.clamp(lagPitchVel + dp * rotGain * 4.5f, -80.0f, 80.0f);
		lagRollDeg = Math.clamp(lagRollDeg - dy * rotGain * 0.72f, -7.5f, 7.5f);
		lagRollVel = Math.clamp(lagRollVel - dy * rotGain * 3.4f, -85.0f, 85.0f);
		lagShiftXM = Math.clamp(lagShiftXM - dy * shiftGain, -0.044f, 0.044f);
		lagShiftXVel = Math.clamp(lagShiftXVel - dy * shiftGain * 4.0f, -0.45f, 0.45f);
		lagShiftYM = Math.clamp(lagShiftYM + dp * shiftGain, -0.032f, 0.032f);
		lagShiftYVel = Math.clamp(lagShiftYVel + dp * shiftGain * 4.0f, -0.38f, 0.38f);
	}

	/**
	 * Starts a directional tactical combat roll ({@code CapsLock}) in any stance (standing, crouching, or prone)
	 * and regardless of whether a weapon is held.
	 */
	public boolean tryStartCombatRoll(
		boolean prone,
		float moveRight,
		float moveFwd,
		float worldDirX,
		float worldDirZ
	) {
		if (rollActive || rollCooldownS > 0.0f) {
			return false;
		}
		float safeRight = Float.isFinite(moveRight) ? Math.clamp(moveRight, -1.0f, 1.0f) : 0.0f;
		float safeFwd = Float.isFinite(moveFwd) ? Math.clamp(moveFwd, -1.0f, 1.0f) : 0.0f;
		if (prone) {
			// Prone rolls laterally left/right (defaults right when no strafe key is held)
			this.rollDirSide = safeRight < -0.15f ? -1.0f : 1.0f;
			this.rollDirFwd = 0.0f;
		} else {
			if (Math.abs(safeRight) < 0.15f && Math.abs(safeFwd) < 0.15f) {
				this.rollDirFwd = 1.0f;
				this.rollDirSide = 0.35f;
			} else {
				this.rollDirSide = safeRight;
				this.rollDirFwd = safeFwd;
			}
		}
		float len = (float) Math.hypot(worldDirX, worldDirZ);
		if (Float.isFinite(len) && len > 1e-4f) {
			this.rollWorldDirX = worldDirX / len;
			this.rollWorldDirZ = worldDirZ / len;
		} else {
			this.rollWorldDirX = 0.0f;
			this.rollWorldDirZ = 0.0f;
		}
		this.rollActive = true;
		this.rollProne = prone;
		this.rollElapsedS = 0.0f;
		this.rollCooldownS = ROLL_COOLDOWN_S;
		this.postRollCrawlGraceS = POST_ROLL_CRAWL_GRACE_S;
		this.crawling = false;
		this.crawlSpeedSmoothMps = 0.0f;
		this.crawlStopHoldS = 0.0f;
		this.crawlReadyDelayS = 0.0f;
		this.fireLockoutS = Math.max(this.fireLockoutS, prone ? PRONE_ROLL_FIRE_READY_S : (ROLL_DURATION_S * 0.85f));
		return true;
	}

	public boolean isPostRollCrawlGraceActive() {
		return postRollCrawlGraceS > 0.0f;
	}

	public boolean isRolling() {
		return rollActive;
	}

	public boolean isRollProne() {
		return rollProne;
	}

	public float rollProgress01() {
		return rollActive ? Math.clamp(rollElapsedS / ROLL_DURATION_S, 0.0f, 1.0f) : 0.0f;
	}

	public float rollCooldownRemainingS() {
		return rollCooldownS;
	}

	public float rollWorldDirX() {
		return rollWorldDirX;
	}

	public float rollWorldDirZ() {
		return rollWorldDirZ;
	}

	/**
	 * Smoothly tapered horizontal push multiplier during the active roll impulse window.
	 */
	public float rollImpulseSpeedMps() {
		if (!rollActive || rollElapsedS >= ROLL_IMPULSE_WINDOW_S) {
			return 0.0f;
		}
		float u = Math.clamp(rollElapsedS / ROLL_IMPULSE_WINDOW_S, 0.0f, 1.0f);
		float env = (float) Math.sin(u * Math.PI);
		float peak = rollProne ? ROLL_PRONE_SPEED_MPS : ROLL_UPRIGHT_SPEED_MPS;
		return peak * (0.35f + 0.65f * env);
	}

	/**
	 * Full smooth 360-degree 1P camera roll (degrees) during a prone or pure-lateral barrel roll,
	 * and subtle shoulder-tuck cant (±22 deg) during a forward/back combat somersault roll.
	 * Sign convention matches Minecraft Camera.rotation.rotateZ(+rad) = CCW/LEFT bank, so rolling RIGHT (D, +1)
	 * uses negative rollDeg (-360 deg) and rolling LEFT (A, -1) uses positive rollDeg (+360 deg).
	 */
	public float rollCameraRollDeg() {
		if (!rollActive) {
			return 0.0f;
		}
		float u = rollProgress01();
		float smoothU = u * u * (3.0f - 2.0f * u);
		float arch = (float) Math.sin(u * Math.PI);
		boolean lateralRoll = rollProne || (Math.abs(rollDirSide) > 0.55f && Math.abs(rollDirFwd) < 0.35f);
		float camRollSign = rollDirSide < -0.1f ? 1.0f : -1.0f;
		if (rollProne || lateralRoll) {
			return 360.0f * smoothU * camRollSign;
		}
		return 22.0f * arch * camRollSign;
	}

	/**
	 * Full smooth 360-degree 1P forward/back shoulder-tumble pitch (degrees) during a standing combat roll,
	 * or gentle horizon nod during a lateral barrel roll.
	 */
	public float rollCameraPitchDeg() {
		if (!rollActive) {
			return 0.0f;
		}
		float u = rollProgress01();
		float smoothU = u * u * (3.0f - 2.0f * u);
		float arch = (float) Math.sin(u * Math.PI);
		boolean lateralRoll = rollProne || (Math.abs(rollDirSide) > 0.55f && Math.abs(rollDirFwd) < 0.35f);
		if (rollProne) {
			return 5.5f * arch;
		}
		if (lateralRoll) {
			return 14.0f * arch;
		}
		float fwdSign = rollDirFwd >= -0.1f ? 1.0f : -1.0f;
		return 360.0f * smoothU * fwdSign;
	}

	/**
	 * Step-by-step AABB wall-safe displacement clamp for combat roll horizontal motion:
	 * slides cleanly along walls and halts perpendicular velocity before entering any solid block.
	 */
	public static double[] clampRollDisplacementAgainstWalls(
		double x,
		double y,
		double z,
		double dx,
		double dz,
		SolidBlockQuery world
	) {
		return clampRollDisplacementAgainstWalls(x, y, z, dx, dz, false, world);
	}

	public static double[] clampRollDisplacementAgainstWalls(
		double x,
		double y,
		double z,
		double dx,
		double dz,
		boolean prone,
		SolidBlockQuery world
	) {
		if (world == null || !Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)
			|| !Double.isFinite(dx) || !Double.isFinite(dz)) {
			return new double[] {0.0, 0.0};
		}
		final double radius = 0.32;
		final int steps = 4;
		double curX = x;
		double curZ = z;
		double stepX = dx / steps;
		double stepZ = dz / steps;
		for (int i = 0; i < steps; i++) {
			double tryX = curX + stepX;
			if (!isBodyCylinderBlocked(tryX, y, curZ, radius, prone, world)) {
				curX = tryX;
			} else {
				stepX = 0.0;
			}
			double tryZ = curZ + stepZ;
			if (!isBodyCylinderBlocked(curX, y, tryZ, radius, prone, world)) {
				curZ = tryZ;
			} else {
				stepZ = 0.0;
			}
		}
		return new double[] {curX - x, curZ - z};
	}

	private static boolean isBodyCylinderBlocked(
		double cx,
		double footY,
		double cz,
		double radius,
		boolean prone,
		SolidBlockQuery world
	) {
		int minBx = (int) Math.floor(cx - radius);
		int maxBx = (int) Math.floor(cx + radius);
		int minBz = (int) Math.floor(cz - radius);
		int maxBz = (int) Math.floor(cz + radius);
		int byLow = (int) Math.floor(footY + 0.15);
		int byHigh = (int) Math.floor(footY + 0.58);
		int byChest = (int) Math.floor(footY + 1.05);
		int byHead = (int) Math.floor(footY + 1.50);
		for (int bx = minBx; bx <= maxBx; bx++) {
			for (int bz = minBz; bz <= maxBz; bz++) {
				if (world.isSolid(bx, byLow, bz) || world.isSolid(bx, byHigh, bz)) {
					return true;
				}
				if (!prone && (world.isSolid(bx, byChest, bz) || world.isSolid(bx, byHead, bz))) {
					return true;
				}
			}
		}
		return false;
	}

	/**
	 * Smooth vertical camera tuck offset (meters) during a combat roll (dips to ground/shoulder height and rebounds).
	 */
	public float rollCameraEyeDyM() {
		if (!rollActive) {
			return 0.0f;
		}
		float u = rollProgress01();
		float arch = (float) Math.sin(u * Math.PI);
		if (rollProne) {
			return 0.09f * arch;
		}
		float dipDepth = currStance == PlayerStance.CROUCHING ? -0.56f : -0.84f;
		return dipDepth * arch;
	}

	/**
	 * 3rd-person body barrel-roll rotation angle (degrees) for F5 / avatar rendering.
	 */
	public float rollBodyAngleDeg() {
		if (!rollActive) {
			return 0.0f;
		}
		float u = rollProgress01();
		float smoothU = u * u * (3.0f - 2.0f * u);
		float sign = rollDirSide < -0.1f ? -1.0f : 1.0f;
		return 360.0f * smoothU * sign;
	}

	public float consumeLandingSoundImpact01() {
		float v = pendingLandingSoundImpact01;
		pendingLandingSoundImpact01 = 0.0f;
		return v;
	}

	/** Smooth critically-damped body landing compression [0..1] for unified 1P/3P knee/pelvis/torso shock absorption. */
	public float landingBodyCompression01() {
		return Math.clamp(landingBodyComp01, 0.0f, 1.0f);
	}

	/**
	 * Steps smooth movement reactivity (sprint/crawl blend, strafe roll, forward inertia, jump/fall/landing spring)
	 * at render frame rate so the held firearm/prop responds organically to every player movement.
	 */
	public void stepMovementKinematics(
		float dtS,
		boolean sprinting,
		boolean crawlingActive,
		float strafeMps,
		float forwardMps,
		float velYMps,
		boolean onGround
	) {
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return;
		}
		float targetSprint = sprinting ? 1.0f : 0.0f;
		float sprintAlpha = 1.0f - (float) Math.exp(-dtS / (sprinting ? 0.085f : 0.038f));
		sprintBlend01 += (targetSprint - sprintBlend01) * sprintAlpha;
		if (Math.abs(targetSprint - sprintBlend01) < 1e-4f) {
			sprintBlend01 = targetSprint;
		}

		if (rollCooldownS > 0.0f) {
			rollCooldownS = Math.max(0.0f, rollCooldownS - dtS);
		}
		if (rollActive) {
			rollElapsedS += dtS;
			if (rollElapsedS >= ROLL_DURATION_S) {
				rollActive = false;
				rollElapsedS = 0.0f;
				postRollCrawlGraceS = POST_ROLL_CRAWL_GRACE_S;
			}
		} else if (postRollCrawlGraceS > 0.0f) {
			postRollCrawlGraceS = Math.max(0.0f, postRollCrawlGraceS - dtS);
		}

		float targetCrawl = crawlingActive ? 1.0f : 0.0f;
		float crawlAlpha = 1.0f - (float) Math.exp(-dtS / 0.16f);
		crawlBlend01 += (targetCrawl - crawlBlend01) * crawlAlpha;
		if (Math.abs(targetCrawl - crawlBlend01) < 1e-4f) {
			crawlBlend01 = targetCrawl;
		}
		if (crawlBlend01 > 0.002f) {
			float horiz = (float) Math.hypot(
				Float.isFinite(strafeMps) ? strafeMps : 0.0f,
				Float.isFinite(forwardMps) ? forwardMps : 0.0f
			);
			// Calm, heavy low-crawl alternating elbow cadence (~0.75 Hz, zero erratic shaking)
			float crawlRate = Math.clamp(horiz, 0.45f, 1.8f) * 3.15f;
			crawlPhaseRad = (crawlPhaseRad + dtS * crawlRate) % (float) (Math.PI * 200.0);
		}

		float targetCrouch = (currStance == PlayerStance.CROUCHING) ? 1.0f : 0.0f;
		float crouchAlpha = 1.0f - (float) Math.exp(-dtS / 0.10f);
		crouchBlend01 += (targetCrouch - crouchBlend01) * crouchAlpha;
		if (Math.abs(targetCrouch - crouchBlend01) < 1e-4f) {
			crouchBlend01 = targetCrouch;
		}

		float normStrafe = Float.isFinite(strafeMps) ? Math.clamp(strafeMps / 4.3f, -1.25f, 1.25f) : 0.0f;
		float normFwd = Float.isFinite(forwardMps) ? Math.clamp(forwardMps / 5.5f, -1.0f, 1.25f) : 0.0f;
		float moveAlpha = 1.0f - (float) Math.exp(-dtS / 0.115f);
		strafeSmooth += (normStrafe - strafeSmooth) * moveAlpha;
		forwardSmooth += (normFwd - forwardSmooth) * moveAlpha;

		landingSoundCooldownS = Math.max(0.0f, landingSoundCooldownS - dtS);
		float safeVy = Float.isFinite(velYMps) ? Math.clamp(velYMps, -18.0f, 12.0f) : 0.0f;
		if (prevOnGround && !onGround) {
			// Crisp jump push-off inertia dip on weapon + subtle upward camera lift
			peakAirFallSpeedMps = 0.0f;
			airTimeS = 0.0f;
			if (safeVy > 1.8f) {
				float jumpScale = Math.clamp(safeVy / 8.5f, 0.35f, 1.15f);
				landingDipVel -= 0.24f * jumpScale;
				camPitchKickVel -= 15.0f * jumpScale;
			}
		}
		if (!onGround) {
			airTimeS += dtS;
			if (safeVy < 0.0f) {
				peakAirFallSpeedMps = Math.max(peakAirFallSpeedMps, -safeVy);
			}
		} else if (!prevOnGround) {
			// Use peakAirFallSpeedMps so 20 Hz landing ticks with dm.y == 0 still trigger weighty landing dip
			float fallSpeed = Math.max(peakAirFallSpeedMps, Math.max(0.0f, -prevVelYMps));
			if (fallSpeed > 1.6f || airTimeS > 0.18f) {
				float visualSpeed = Math.max(fallSpeed, airTimeS * 5.0f);
				float impact = Math.clamp((visualSpeed - 1.4f) / 10.0f, 0.22f, 1.0f);
				verticalLagYM *= 0.20f;
				landingDipYM -= 0.011f * impact;
				landingDipVel -= 0.72f * impact;
				landingBodyComp01 = Math.max(landingBodyComp01, Math.min(1.0f, impact * 0.55f));
				landingBodyCompVel = Math.max(landingBodyCompVel, 5.8f * impact);
				camPitchKickDeg = Math.clamp(camPitchKickDeg + 0.65f * impact, -3.5f, 5.2f);
				camPitchKickVel += 28.0f * impact;
				// Heavy landing thud requires real drop velocity (>= 5.2 m/s) + 0.70 s cooldown (never flat hops!)
				if (fallSpeed >= 5.2f && landingSoundCooldownS <= 0.0f) {
					float soundImpact = Math.clamp((fallSpeed - 3.0f) / 8.0f, 0.28f, 1.0f);
					pendingLandingSoundImpact01 = Math.max(pendingLandingSoundImpact01, soundImpact);
					landingSoundCooldownS = 0.70f;
				}
			}
			peakAirFallSpeedMps = 0.0f;
			airTimeS = 0.0f;
		}
		prevOnGround = onGround;
		prevVelYMps = safeVy;

		float targetVertY = onGround ? 0.0f : Math.clamp(-safeVy * 0.0042f, -0.024f, 0.028f);
		float targetVertPitch = onGround ? 0.0f : Math.clamp(-safeVy * 0.55f, -3.5f, 4.2f);
		float vertAlpha = 1.0f - (float) Math.exp(-dtS / 0.075f);
		verticalLagYM += (targetVertY - verticalLagYM) * vertAlpha;
		verticalLagPitchDeg += (targetVertPitch - verticalLagPitchDeg) * vertAlpha;

		// Critically damped landing dip-and-rebound & camera pitch-kick springs
		float remaining = Math.min(dtS, 0.25f);
		while (remaining > 0.0f) {
			float sub = Math.min(remaining, MAX_SPRING_SUBSTEP_S);
			float w = 17.5f;
			float acc = -(w * w) * landingDipYM - 2.0f * 0.90f * w * landingDipVel;
			landingDipVel += acc * sub;
			landingDipYM = Math.clamp(landingDipYM + landingDipVel * sub, -0.048f, 0.020f);

			float wk = 17.0f;
			float kAcc = -(wk * wk) * camPitchKickDeg - 2.0f * 0.90f * wk * camPitchKickVel;
			camPitchKickVel += kAcc * sub;
			camPitchKickDeg = Math.clamp(camPitchKickDeg + camPitchKickVel * sub, -3.5f, 5.2f);

			float wb = 13.5f;
			float bAcc = -(wb * wb) * landingBodyComp01 - 2.0f * 0.96f * wb * landingBodyCompVel;
			landingBodyCompVel += bAcc * sub;
			landingBodyComp01 = Math.clamp(landingBodyComp01 + landingBodyCompVel * sub, 0.0f, 1.0f);
			if (landingBodyComp01 < 1e-3f && Math.abs(landingBodyCompVel) < 1e-2f) {
				landingBodyComp01 = 0.0f;
				landingBodyCompVel = 0.0f;
			}
			remaining -= sub;
		}

		// Update grounded camera bob telemetry (read per-frame by CameraMixin — works armed & unarmed!)
		float adsDamp = 1.0f - adsBobBlend01 * 0.50f;
		float mountDamp = lastMounted ? 0.15f : 1.0f;
		float groundWeight = onGround ? 1.0f : 0.15f;
		float rollDamp = rollActive ? 0.15f : 1.0f;
		float strideAmp = walkBobStrength01 * groundWeight * (1.0f - crawlBlend01) * mountDamp * rollDamp;
		float sinBob = (float) Math.sin(walkBobPhaseS);
		float cos2Bob = (float) Math.cos(walkBobPhaseS * 2.0f);
		float sinCrawl = (float) Math.sin(crawlPhaseRad);
		float cos2Crawl = (float) Math.cos(crawlPhaseRad * 2.0f);
		float crawlCamScale = crawlBlend01 * (1.0f - adsBobBlend01 * 0.70f) * rollDamp;

		cameraBobOffsetXM = (sinBob * (0.013f + 0.014f * sprintBlend01) * strideAmp + sinCrawl * 0.011f * crawlCamScale) * adsDamp;
		cameraBobOffsetYM = ((cos2Bob - 1.0f) * (0.014f + 0.016f * sprintBlend01) * strideAmp
			+ (cos2Crawl - 1.0f) * 0.0045f * crawlCamScale
			+ landingDipYM * 1.25f) * adsDamp;
		float strafeCamRoll = -strafeSmooth * ((0.95f + 0.60f * adsBobBlend01) * mountDamp * rollDamp);
		cameraBobRollDeg = (sinBob * (0.46f + 0.72f * sprintBlend01) * strideAmp
			+ sinCrawl * 1.05f * crawlCamScale)
			* (1.0f - adsBobBlend01 * 0.44f)
			+ strafeCamRoll;
		cameraPitchKickDeg = camPitchKickDeg * (1.0f - adsBobBlend01 * 0.45f) * rollDamp;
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

		// Layer 1a: Smoothly emit queued camera kick over ~45 ms (crisp climb, zero 1-frame snap)
		if (Math.abs(queuedKickPitchDeg) > 1e-4f || Math.abs(queuedKickYawDeg) > 1e-4f) {
			float kickAlpha = 1.0f - (float) Math.exp(-dtS / CAMERA_KICK_RISE_TAU_S);
			float dp = Math.abs(queuedKickPitchDeg) < 0.015f ? queuedKickPitchDeg : queuedKickPitchDeg * kickAlpha;
			float dy = Math.abs(queuedKickYawDeg) < 0.015f ? queuedKickYawDeg : queuedKickYawDeg * kickAlpha;
			queuedKickPitchDeg -= dp;
			queuedKickYawDeg -= dy;
			pendingApplyPitchDeltaDeg += dp;
			pendingApplyYawDeltaDeg += dy;
		}

		// Layer 1b: Smooth exponential settle after firing pauses (> 135 ms) with gentle 60 ms ease-in
		// so stopping a burst NEVER yanks or teleports the muzzle downward!
		if (pendingRecoveryDeg > 1e-4f && timeSinceShotS >= CAMERA_RECOVERY_DELAY_S) {
			float idleSinceDelay = timeSinceShotS - CAMERA_RECOVERY_DELAY_S;
			float activeDt = Math.min(dtS, idleSinceDelay);
			if (activeDt > 0.0f) {
				float ramp = Math.clamp(idleSinceDelay / 0.06f, 0.12f, 1.0f);
				float expAlpha = 1.0f - (float) Math.exp(-(activeDt * ramp) / CAMERA_RECOVERY_TAU_S);
				float recovered = pendingRecoveryDeg < 0.015f ? pendingRecoveryDeg : (pendingRecoveryDeg * expAlpha);
				pendingRecoveryDeg = Math.max(0.0f, pendingRecoveryDeg - recovered);
				cameraPitchDeg -= recovered;
				pendingApplyPitchDeltaDeg -= recovered;
			}
		}

		// Layer 2: substepped critically-damped 2nd-order weapon spring-damper (omega_n = 22..28, zeta = 0.94) + shock roll
		float omega = Math.clamp(springOmegaN, SPRING_OMEGA_MIN, SPRING_OMEGA_MAX);
		float zeta = Math.clamp(springZeta, 0.5f, 2.0f);
		float remaining = Math.min(dtS, 0.25f);
		while (remaining > 0.0f) {
			float sub = Math.min(remaining, MAX_SPRING_SUBSTEP_S);
			stepSpringZ(omega, zeta, sub);
			stepSpringY(omega, zeta, sub);
			stepSpringPitch(omega, zeta, sub);
			stepSpringYaw(omega, zeta, sub);
			stepSpringRoll(omega, zeta, sub);
			float wShock = 34.0f;
			float zShock = 0.72f;
			float shockAcc = -(wShock * wShock) * cameraShockRollDeg - 2.0f * zShock * wShock * cameraShockRollVel;
			cameraShockRollVel += shockAcc * sub;
			cameraShockRollDeg = Math.clamp(cameraShockRollDeg + cameraShockRollVel * sub, -1.2f, 1.2f);
			remaining -= sub;
		}
		if (boltVibeAmp > 1e-4f) {
			boltVibePhaseS += dtS;
			boltVibeAmp *= (float) Math.exp(-dtS / 0.032f);
			if (boltVibeAmp < 1e-3f) {
				boltVibeAmp = 0.0f;
			}
		}
		if (fovPunchPeakDeg > 1e-4f) {
			fovPunchElapsedS += dtS;
			if (fovPunchElapsedS <= FOV_PUNCH_RISE_S) {
				float u = Math.clamp(fovPunchElapsedS / FOV_PUNCH_RISE_S, 0.0f, 1.0f);
				fovPunchDeg = fovPunchPeakDeg * (float) Math.sin(u * Math.PI * 0.5);
			} else if (fovPunchElapsedS <= FOV_PUNCH_RISE_S + FOV_PUNCH_DECAY_S) {
				float u = Math.clamp((fovPunchElapsedS - FOV_PUNCH_RISE_S) / FOV_PUNCH_DECAY_S, 0.0f, 1.0f);
				float smooth = 1.0f - (u * u * (3.0f - 2.0f * u));
				fovPunchDeg = fovPunchPeakDeg * smooth;
			} else {
				fovPunchDeg = 0.0f;
				fovPunchPeakDeg = 0.0f;
			}
		}

		// Layer 3a: lively 2nd-order spring-damped weight lag (subtle tactile settle overshoot like MCSP/SBW)
		float lagOmega = 14.5f;
		float lagZeta = 0.72f;
		float lagRem = dtS;
		while (lagRem > 0.0f) {
			float sub = Math.min(lagRem, MAX_SPRING_SUBSTEP_S);
			float k = lagOmega * lagOmega;
			float c = 2.0f * lagZeta * lagOmega;

			lagYawVel += (-k * lagYawDeg - c * lagYawVel) * sub;
			lagYawDeg = Math.clamp(lagYawDeg + lagYawVel * sub, -12.0f, 12.0f);

			lagPitchVel += (-k * lagPitchDeg - c * lagPitchVel) * sub;
			lagPitchDeg = Math.clamp(lagPitchDeg + lagPitchVel * sub, -9.0f, 9.0f);

			lagRollVel += (-k * lagRollDeg - c * lagRollVel) * sub;
			lagRollDeg = Math.clamp(lagRollDeg + lagRollVel * sub, -9.0f, 9.0f);

			lagShiftXVel += (-k * lagShiftXM - c * lagShiftXVel) * sub;
			lagShiftXM = Math.clamp(lagShiftXM + lagShiftXVel * sub, -0.052f, 0.052f);

			lagShiftYVel += (-k * lagShiftYM - c * lagShiftYVel) * sub;
			lagShiftYM = Math.clamp(lagShiftYM + lagShiftYVel * sub, -0.038f, 0.038f);
			lagRem -= sub;
		}

		// Layer 3b: Lissajous breath (0.11 Hz X, 0.22 Hz Y) + LCtrl hold-breath scaled by arm injury cap
		breathPhaseS = (breathPhaseS + dtS) % 1000.0f;
		float effectiveHoldMaxS = Math.max(0.8f, HOLD_BREATH_MAX_S * physioHoldBreathCapMult);
		float breathScale;
		if (breathExhaustedS > 0.0f) {
			breathExhaustedS = Math.max(0.0f, breathExhaustedS - dtS);
			holdBreathUsedS = Math.max(0.0f, holdBreathUsedS - dtS);
			breathScale = 1.65f;
		} else if (ads && holdBreath && holdBreathUsedS < effectiveHoldMaxS) {
			holdBreathUsedS += dtS;
			if (holdBreathUsedS >= effectiveHoldMaxS) {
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
		float bobFreq;
		if (safeStance == PlayerStance.PRONE) {
			bobFreq = 1.05f;
		} else if (safeSpeed > 4.6f) {
			bobFreq = 1.55f;
		} else if (ads) {
			bobFreq = 0.92f;
		} else {
			bobFreq = 1.15f;
		}
		walkBobPhaseS = (walkBobPhaseS + dtS * bobFreq * (float) (Math.PI * 2.0)) % (float) (Math.PI * 200.0);
		float targetAdsBob = ads ? 1.0f : 0.0f;
		adsBobBlend01 += (targetAdsBob - adsBobBlend01) * (1.0f - (float) Math.exp(-dtS / 0.08f));
		lastMounted = mounted;

		// Stance eye-height & prone crawl settle timers
		if (stanceTransDurationS > 0.0f) {
			stanceTransElapsedS = Math.min(stanceTransDurationS, stanceTransElapsedS + dtS);
		}
		fireLockoutS = Math.max(0.0f, fireLockoutS - dtS);
		if (safeStance == PlayerStance.PRONE) {
			if (rollActive || postRollCrawlGraceS > 0.0f) {
				crawling = false;
				crawlSpeedSmoothMps = 0.0f;
				crawlStopHoldS = 0.0f;
				crawlReadyDelayS = 0.0f;
			} else {
				float speedAlpha = 1.0f - (float) Math.exp(-dtS / 0.10f);
				crawlSpeedSmoothMps += (safeSpeed - crawlSpeedSmoothMps) * speedAlpha;
				if (crawling) {
					if (crawlSpeedSmoothMps < 0.09f && safeSpeed < 0.10f) {
						crawlStopHoldS += dtS;
						if (crawlStopHoldS >= 0.16f) {
							crawling = false;
							crawlStopHoldS = 0.0f;
						}
					} else {
						crawlStopHoldS = 0.0f;
						crawlReadyDelayS = PRONE_CRAWL_STOP_READY_S;
					}
				} else if (crawlSpeedSmoothMps > 0.18f || safeSpeed > 0.24f) {
					crawling = true;
					crawlStopHoldS = 0.0f;
					crawlReadyDelayS = PRONE_CRAWL_STOP_READY_S;
				} else {
					crawlReadyDelayS = Math.max(0.0f, crawlReadyDelayS - dtS);
				}
			}
		} else {
			crawling = false;
			crawlSpeedSmoothMps = 0.0f;
			crawlStopHoldS = 0.0f;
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

	public float springYM() {
		return springYM;
	}

	public float timeSinceLastShotS() {
		return timeSinceShotS;
	}

	public float springPitchDeg() {
		return springPitchDeg;
	}

	public float springYawDeg() {
		return springYawDeg;
	}

	public float springRollDeg() {
		return springRollDeg;
	}

	public float boltVibeOffsetZM() {
		if (boltVibeAmp <= 1e-4f) {
			return 0.0f;
		}
		return (float) Math.sin(boltVibePhaseS * Math.PI * 2.0 * 55.0) * 0.0042f * boltVibeAmp;
	}

	public float boltVibePitchDeg() {
		if (boltVibeAmp <= 1e-4f) {
			return 0.0f;
		}
		return (float) Math.sin(boltVibePhaseS * Math.PI * 2.0 * 55.0 + 0.6) * 0.42f * boltVibeAmp;
	}

	public float fovPunchDeg() {
		return fovPunchDeg;
	}

	public float cameraShockRollDeg() {
		return cameraShockRollDeg;
	}

	public float physioWeaponPitchDeg() {
		return physioWeaponPitchDeg;
	}

	public float physioWeaponYawDeg() {
		return physioWeaponYawDeg;
	}

	public float physioWeaponRollDeg() {
		return physioWeaponRollDeg;
	}

	public float physioWeaponShiftXM() {
		return physioWeaponShiftXM;
	}

	public float physioWeaponShiftYM() {
		return physioWeaponShiftYM;
	}

	public float physioCameraRollDeg() {
		return physioCameraRollDeg;
	}

	public float physioCardiacPitchDeg() {
		return physioCardiacPitchDeg;
	}

	public float physioMouseLagMult() {
		return physioMouseLagMult;
	}

	public float physioAdsSpeedMult() {
		return physioAdsSpeedMult;
	}

	public float physioHoldBreathCapMult() {
		return physioHoldBreathCapMult;
	}

	public float lagYawDeg() {
		return lagYawDeg;
	}

	public float lagPitchDeg() {
		return lagPitchDeg;
	}

	public float lagRollDeg() {
		return lagRollDeg;
	}

	public float lagShiftXM() {
		return lagShiftXM;
	}

	public float lagShiftYM() {
		return lagShiftYM;
	}

	public float sprintBlend01() {
		return sprintBlend01;
	}

	public float crouchBlend01() {
		return crouchBlend01;
	}

	public float crawlBlend01() {
		return crawlBlend01;
	}

	public float crawlPhaseRad() {
		return crawlPhaseRad;
	}

	public float breathPhaseS() {
		return breathPhaseS;
	}

	public float strafeSmooth() {
		return strafeSmooth;
	}

	public float forwardSmooth() {
		return forwardSmooth;
	}

	public float verticalLagYM() {
		return verticalLagYM + landingDipYM;
	}

	public float verticalLagPitchDeg() {
		return verticalLagPitchDeg + landingDipYM * 95.0f;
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

	public void addHeat(float delta) {
		if (Float.isFinite(delta)) {
			heat01 = Math.clamp(heat01 + delta, 0.0f, 1.0f);
		}
	}

	public void setHeat01(float value) {
		if (Float.isFinite(value)) {
			heat01 = Math.clamp(value, 0.0f, 1.0f);
		}
	}

	/** Subtle vertical stride &amp; landing dip in meters, damped during ADS. */
	public float cameraBobOffsetYM() {
		return cameraBobOffsetYM;
	}

	/** Subtle stride &amp; strafe roll tilt in degrees. */
	public float cameraBobRollDeg() {
		return cameraBobRollDeg;
	}

	/** Crisp jump-lift (negative) / landing-nod (positive) camera pitch impulse in degrees. */
	public float cameraPitchKickDeg() {
		return cameraPitchKickDeg;
	}

	/** Subtle horizontal stride weight-shift in meters. */
	public float cameraBobOffsetXM() {
		return cameraBobOffsetXM;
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
		boolean rollBlocks = rollActive && (!rollProne || rollElapsedS < PRONE_ROLL_FIRE_READY_S);
		return !rollBlocks && fireLockoutS <= 0.0f && !crawling && crawlReadyDelayS <= 0.0f;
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
		return new WallObstructionResult(obs, nearest, pose, false, false);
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
		return false;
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
		if (springZM < 0.0f) {
			springZM = 0.0f;
			if (springZVel < 0.0f) {
				springZVel = 0.0f;
			}
		}
		if (!Float.isFinite(springZM) || !Float.isFinite(springZVel)) {
			springZM = 0.0f;
			springZVel = 0.0f;
		}
	}

	private void stepSpringY(float omega, float zeta, float dt) {
		float acc = -(omega * omega) * springYM - 2.0f * zeta * omega * springYVel;
		springYVel += acc * dt;
		springYM += springYVel * dt;
		if (springYM < 0.0f) {
			springYM = 0.0f;
			if (springYVel < 0.0f) {
				springYVel = 0.0f;
			}
		}
		if (!Float.isFinite(springYM) || !Float.isFinite(springYVel)) {
			springYM = 0.0f;
			springYVel = 0.0f;
		}
	}

	private void stepSpringPitch(float omega, float zeta, float dt) {
		float acc = -(omega * omega) * springPitchDeg - 2.0f * zeta * omega * springPitchVel;
		springPitchVel += acc * dt;
		springPitchDeg += springPitchVel * dt;
		// Clamp non-negative so muzzle never dips downward below rest after a shot.
		if (springPitchDeg < 0.0f) {
			springPitchDeg = 0.0f;
			if (springPitchVel < 0.0f) {
				springPitchVel = 0.0f;
			}
		}
		if (!Float.isFinite(springPitchDeg) || !Float.isFinite(springPitchVel)) {
			springPitchDeg = 0.0f;
			springPitchVel = 0.0f;
		}
	}

	private void stepSpringYaw(float omega, float zeta, float dt) {
		float acc = -(omega * omega) * springYawDeg - 2.0f * zeta * omega * springYawVel;
		springYawVel += acc * dt;
		springYawDeg += springYawVel * dt;
		if (!Float.isFinite(springYawDeg) || !Float.isFinite(springYawVel)) {
			springYawDeg = 0.0f;
			springYawVel = 0.0f;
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

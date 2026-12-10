package com.sector0.client.input;

import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.vfx.ConcussionController;
import com.sector0.client.vfx.ConcussionController.SwayDeg;

/**
 * Pure-Java trauma-based camera shake and recoil kick controller for armored vehicles.
 * Drives decaying pitch/yaw/roll kicks on cannon fire, incoming hits, nearby blasts, and hard landings.
 */
public final class CameraShakeController {
	private static final float TRAUMA_DECAY_PER_S = 2.35f;
	private static final float MAX_PITCH_DEG = 3.2f;
	private static final float MAX_YAW_DEG = 1.9f;
	private static final float MAX_ROLL_DEG = 3.8f;
	private static final double EXPLOSION_MAX_RANGE_M = 48.0;
	private static final float BLAST_GUNFIRE_RANGE_M = 120.0f;
	private static final float CLOSE_BLAST_BOOST_MAX_RANGE_M = 24.0f;
	private static final float CLOSE_BLAST_RAMP_START_KPA = 1.0f;
	private static final float CLOSE_BLAST_RAMP_SPAN_KPA = 0.5f;
	private static final double CLOSE_BLAST_LOG_REF_KPA = Math.log(12.0);
	private static final float GUNFIRE_SWAY_DECAY_PER_S = 1.0f / 1.4f;
	private static final float ENCLOSED_BLAST_SCALE = 0.25f;
	private static final float ENCLOSED_KICK_SCALE = 0.55f;
	private static final float OPTIC_BLAST_SHAKE_SCALE = 0.65f;
	private static final float SEISMIC_DURATION_S = 0.18f;
	private static final float FOV_KICK_DURATION_S = 0.18f;
	private static final float MAX_FOV_KICK_DEG = 3.5f;
	private static final float MAX_OPTIC_FOV_KICK_DEG = 1.2f;
	private static final float AIM_SWAY_ACTIVE_THRESHOLD = 1.05f;
	private static final float INERTIA_SPRING_K = 42.0f;
	private static final float INERTIA_DAMPING = 10.5f;
	private static final float INERTIA_TARGET_DECAY_PER_S = 5.5f;
	private static final float MAX_INERTIA_PITCH_DEG = 3.2f;
	private static final float MAX_INERTIA_ROLL_DEG = 2.4f;

	public record ShakeOffset(float yawDeg, float pitchDeg, float rollDeg) {
		public static final ShakeOffset ZERO = new ShakeOffset(0.0f, 0.0f, 0.0f);

		public boolean isZero() {
			return yawDeg == 0.0f && pitchDeg == 0.0f && rollDeg == 0.0f;
		}
	}

	private float trauma;
	private float kickPitchDeg;
	private float kickYawDeg;
	private float kickRollDeg;
	private float kickAgeS;
	private float kickDurationS;
	private boolean kickIsBlast;
	private float seismicPitchDeg;
	private float seismicRollDeg;
	private float seismicAgeS;
	private float seismicDurationS;
	private float flinchPitchDeg;
	private float flinchYawDeg;
	private float flinchRollDeg;
	private float flinchAgeS;
	private float flinchDurationS;
	private float fovKickPeakDeg;
	private float fovKickAgeS;
	private float fovKickDurationS;
	private double timeS;
	private double uavTimeS;
	private int kickParity = 1;
	private float targetInertiaPitchDeg;
	private float targetInertiaRollDeg;
	private float inertiaPitchDeg;
	private float inertiaPitchVel;
	private float inertiaRollDeg;
	private float inertiaRollVel;
	private float gunfireSwayIntensity;

	public void addTrauma(float amount) {
		if (!Float.isFinite(amount) || amount <= 0.0f) {
			return;
		}
		trauma = Math.clamp(trauma + amount, 0.0f, 1.0f);
	}

	/**
	 * Applies a crisp directional flinch / aim-punch impulse (near-miss supersonic bullet crack or incoming bullet hit)
	 * that snaps immediately and settles smoothly without disturbing vehicle blast kicks.
	 */
	public void addFlinchKick(float pitchDeg, float yawDeg, float rollDeg, float durationS) {
		float safeP = Float.isFinite(pitchDeg) ? Math.clamp(pitchDeg, -8.0f, 8.0f) : 0.0f;
		float safeY = Float.isFinite(yawDeg) ? Math.clamp(yawDeg, -8.0f, 8.0f) : 0.0f;
		float safeR = Float.isFinite(rollDeg) ? Math.clamp(rollDeg, -10.0f, 10.0f) : 0.0f;
		float safeDur = Float.isFinite(durationS) ? Math.clamp(durationS, 0.08f, 0.65f) : 0.24f;
		if (Math.abs(safeP) < 1e-4f && Math.abs(safeY) < 1e-4f && Math.abs(safeR) < 1e-4f) {
			return;
		}
		if (flinchDurationS > 0.0f && flinchAgeS < flinchDurationS) {
			float u = flinchAgeS / flinchDurationS;
			float curEnv = (float) Math.exp(-3.0 * u) * (1.0f - u);
			flinchPitchDeg = Math.clamp(flinchPitchDeg * curEnv + safeP, -8.5f, 8.5f);
			flinchYawDeg = Math.clamp(flinchYawDeg * curEnv + safeY, -8.5f, 8.5f);
			flinchRollDeg = Math.clamp(flinchRollDeg * curEnv + safeR, -11.0f, 11.0f);
		} else {
			flinchPitchDeg = safeP;
			flinchYawDeg = safeY;
			flinchRollDeg = safeR;
		}
		flinchAgeS = 0.0f;
		flinchDurationS = safeDur;
	}

	/**
	 * Applies a crisp temporary FOV impact punch (e.g. chest armor plate blunt hit or helmet ricochet).
	 */
	public void addFovKick(float peakDeg, float durationS) {
		if (!Float.isFinite(peakDeg) || peakDeg <= 0.0f) {
			return;
		}
		float clamped = Math.clamp(peakDeg, 0.0f, MAX_FOV_KICK_DEG);
		float safeDur = Float.isFinite(durationS) ? Math.clamp(durationS, 0.06f, 0.45f) : FOV_KICK_DURATION_S;
		float activeCur = (fovKickDurationS > 0.0f && fovKickAgeS < fovKickDurationS)
			? fovKickPeakDeg * (1.0f - fovKickAgeS / fovKickDurationS)
			: 0.0f;
		float prevRemaining = Math.max(0.0f, fovKickDurationS - fovKickAgeS);
		fovKickPeakDeg = Math.min(MAX_FOV_KICK_DEG, Math.max(clamped, activeCur + clamped * 0.45f));
		fovKickAgeS = 0.0f;
		fovKickDurationS = Math.max(safeDur, prevRemaining);
	}

	public float trauma() {
		return trauma;
	}

	public void onOwnCannonFire(float caliberMm, boolean firstPersonOptics) {
		if (!Float.isFinite(caliberMm) || caliberMm <= 0.0f) {
			return;
		}
		kickParity = -kickParity;
		if (caliberMm >= 40.0f) {
			addTrauma(firstPersonOptics ? 0.62f : 0.42f);
			// Negative xRot pitches camera nose upward in Minecraft.
			kickPitchDeg = firstPersonOptics ? -1.85f : -1.15f;
			kickYawDeg = kickParity * (firstPersonOptics ? 0.25f : 0.15f);
			kickRollDeg = kickParity * (firstPersonOptics ? 0.70f : 0.42f);
			kickAgeS = 0.0f;
			kickDurationS = 0.28f;
			kickIsBlast = false;
		} else if (caliberMm >= 15.0f) {
			float target = Math.min(0.28f, trauma + (firstPersonOptics ? 0.08f : 0.05f));
			trauma = Math.max(trauma, target);
			if (kickDurationS <= 0.0f || kickAgeS >= kickDurationS) {
				kickPitchDeg = firstPersonOptics ? -0.14f : -0.08f;
				kickYawDeg = kickParity * 0.05f;
				kickRollDeg = kickParity * 0.07f;
				kickAgeS = 0.0f;
				kickDurationS = 0.08f;
				kickIsBlast = false;
			}
		} else if (caliberMm >= 10.0f) {
			// 12.7mm heavy MG: subtle micro-vibration only (capped <= 0.09 trauma).
			float cap = firstPersonOptics ? 0.09f : 0.065f;
			trauma = Math.max(trauma, Math.min(cap, trauma + 0.035f));
			if (kickDurationS <= 0.0f || kickAgeS >= kickDurationS) {
				kickPitchDeg = -0.04f;
				kickYawDeg = kickParity * 0.015f;
				kickRollDeg = kickParity * 0.02f;
				kickAgeS = 0.0f;
				kickDurationS = 0.05f;
				kickIsBlast = false;
			}
		} else {
			// 7.62mm coax MG: ultra-subtle tactile rumble with zero pitch kick.
			float cap = firstPersonOptics ? 0.06f : 0.04f;
			trauma = Math.max(trauma, Math.min(cap, trauma + 0.025f));
		}
	}

	public void onOwnVehicleHit(ImpactKind kind) {
		if (kind == null) {
			addTrauma(0.35f);
			return;
		}
		kickParity = -kickParity;
		switch (kind) {
			case PENETRATION, BLOWOUT, TURRET_TOSS -> {
				addTrauma(0.85f);
				kickPitchDeg = -1.6f;
				kickYawDeg = kickParity * 1.1f;
				kickRollDeg = kickParity * 2.2f;
				kickAgeS = 0.0f;
				kickDurationS = 0.38f;
				kickIsBlast = true;
			}
			case RICOCHET, NON_PENETRATION -> {
				addTrauma(0.45f);
				kickPitchDeg = -0.65f;
				kickYawDeg = kickParity * 0.55f;
				kickRollDeg = kickParity * 0.95f;
				kickAgeS = 0.0f;
				kickDurationS = 0.22f;
				kickIsBlast = true;
			}
			case TERRAIN_BLAST -> addTrauma(0.40f);
		}
	}

	public void onNearbyImpact(double distanceM, ImpactKind kind) {
		// Only explosive/catastrophic impacts shake nearby vehicles; bullet hits must not trigger blast shake.
		if (kind == ImpactKind.TERRAIN_BLAST
			|| kind == ImpactKind.TURRET_TOSS
			|| kind == ImpactKind.BLOWOUT) {
			onNearbyExplosion(distanceM, 0.60f);
		}
	}

	public void onNearbyExplosion(double distanceM, float power) {
		if (!Double.isFinite(distanceM) || distanceM < 0.0 || !Float.isFinite(power) || power <= 0.0f) {
			return;
		}
		if (distanceM >= EXPLOSION_MAX_RANGE_M) {
			return;
		}
		float falloff = Math.clamp(1.0f - (float) (distanceM / EXPLOSION_MAX_RANGE_M), 0.0f, 1.0f);
		addTrauma(power * falloff * falloff);
	}

	public void onHardBump(float verticalDeltaMps) {
		if (!Float.isFinite(verticalDeltaMps) || verticalDeltaMps <= 2.2f) {
			return;
		}
		float bump = Math.clamp((verticalDeltaMps - 2.2f) * 0.085f, 0.0f, 0.30f);
		addTrauma(bump);
	}

	/**
	 * Applies Stage-1 crisp vertical seismic ground shock arriving ahead of the air shockwave
	 * (~1600 m/s in soil, <= 75 m). Uses its own short impulse state without modifying blast trauma.
	 */
	public void onSeismicGroundShock(float tntEqKg, float distM, boolean seatEnclosed) {
		if (!Float.isFinite(tntEqKg) || tntEqKg < 1.5f || !Float.isFinite(distM) || distM < 0.0f || distM > 75.0f) {
			return;
		}
		float scale = Math.clamp((float) Math.cbrt(tntEqKg / 2.5), 0.55f, 2.45f);
		float prox = Math.clamp(1.0f - distM / 75.0f, 0.0f, 1.0f);
		float amp = Math.clamp(
			prox * prox * (0.55f + 0.45f * Math.min(scale, 1.85f)) * (seatEnclosed ? 0.50f : 1.0f),
			0.0f, 1.5f
		);
		if (amp <= 0.02f) {
			return;
		}
		float nextPitch = -amp * 2.4f;
		if (seismicDurationS <= 0.0f || seismicAgeS >= seismicDurationS || Math.abs(nextPitch) >= Math.abs(seismicPitchDeg)) {
			seismicPitchDeg = nextPitch;
			seismicRollDeg = kickParity * amp * 0.65f;
			seismicAgeS = 0.0f;
			seismicDurationS = SEISMIC_DURATION_S;
		}
	}

	/**
	 * Returns transient outward FOV micro-punch in degrees from recent air shockwave arrival.
	 */
	public float sampleFovKickDeg(boolean firstPersonOptics) {
		if (fovKickDurationS <= 0.0f || fovKickAgeS >= fovKickDurationS || fovKickPeakDeg <= 1e-4f) {
			return 0.0f;
		}
		float u = Math.clamp(fovKickAgeS / fovKickDurationS, 0.0f, 1.0f);
		float env = (1.0f - u) * (1.0f - u);
		float cap = firstPersonOptics ? MAX_OPTIC_FOV_KICK_DEG : MAX_FOV_KICK_DEG;
		return Math.clamp(fovKickPeakDeg * env, 0.0f, cap);
	}

	/**
	 * Applies shockwave arrival impulse, trauma, and decaying low-frequency gunfire/blast sway.
	 * Enclosed armored seats keep exact 0.25x blast trauma while receiving a tactile 0.55x hull kick on nearby blasts.
	 */
	public void onBlastWaveArrival(
		float overpressureKpa,
		float distM,
		float[] dirToListener,
		boolean seatEnclosed,
		int sourceKind
	) {
		onBlastWaveArrival(overpressureKpa, distM, dirToListener, 0.0f, seatEnclosed, sourceKind);
	}

	public void onBlastWaveArrival(
		float overpressureKpa,
		float distM,
		float[] dirToListener,
		float listenerYawDeg,
		boolean seatEnclosed,
		int sourceKind
	) {
		if (!Float.isFinite(distM) || distM < 0.0f) {
			return;
		}
		float safeP = Float.isFinite(overpressureKpa) && overpressureKpa > 0.0f ? overpressureKpa : 0.0f;
		float baseTrauma = safeP > 0.05f
			? Math.clamp(0.18f * (float) Math.log(1.0 + safeP / 1.5), 0.0f, 1.0f)
			: 0.0f;
		// Boost close-range high-overpressure impulses (VOG-17/HEDP drops, FPV warheads within <= 24 m)
		// without amplifying distant blasts (P <= 1.0 kPa) or breaking enclosed 0.25x trauma scaling.
		float closeBlastBoost = 0.0f;
		if (safeP > CLOSE_BLAST_RAMP_START_KPA && distM < CLOSE_BLAST_BOOST_MAX_RANGE_M) {
			float closeProx = Math.clamp(1.0f - distM / CLOSE_BLAST_BOOST_MAX_RANGE_M, 0.0f, 1.0f);
			float pGate = Math.clamp((safeP - CLOSE_BLAST_RAMP_START_KPA) / CLOSE_BLAST_RAMP_SPAN_KPA, 0.0f, 1.0f);
			float pressureNorm = Math.clamp((float) (Math.log(safeP) / CLOSE_BLAST_LOG_REF_KPA), 0.0f, 1.0f);
			closeBlastBoost = pGate * (0.18f + 0.34f * pressureNorm) * (0.35f + 0.65f * closeProx);
		}
		float nearProx = distM < BLAST_GUNFIRE_RANGE_M
			? Math.clamp(1.0f - distM / BLAST_GUNFIRE_RANGE_M, 0.0f, 1.0f)
			: 0.0f;
		float nearFloor = (nearProx > 0.0f && safeP > 0.05f)
			? (0.06f + 0.14f * nearProx * nearProx)
			: 0.0f;
		float rawStrength = Math.clamp(Math.max(baseTrauma + closeBlastBoost, nearFloor), 0.0f, 1.0f);
		if (rawStrength <= 0.0f) {
			return;
		}

		float armorScale = seatEnclosed ? ENCLOSED_BLAST_SCALE : 1.0f;
		float scaledStrength = Math.clamp(rawStrength * armorScale, 0.0f, 1.0f);
		addTrauma(scaledStrength);

		kickParity = -kickParity;
		float localRight = kickParity * 0.4f;
		float localForward = 0.5f;
		if (dirToListener != null && dirToListener.length >= 3
			&& Float.isFinite(dirToListener[0]) && Float.isFinite(dirToListener[1]) && Float.isFinite(dirToListener[2])) {
			float lenSq = dirToListener[0] * dirToListener[0]
				+ dirToListener[1] * dirToListener[1]
				+ dirToListener[2] * dirToListener[2];
			if (lenSq > 1e-8f) {
				float inv = 1.0f / (float) Math.sqrt(lenSq);
				float nx = dirToListener[0] * inv;
				float nz = dirToListener[2] * inv;
				// Rotate world push dir (blast -> listener) into Minecraft camera basis:
				// camFwd = (-sin(yaw), cos(yaw)), camRight = (-cos(yaw), -sin(yaw)).
				double yawRad = Math.toRadians(Float.isFinite(listenerYawDeg) ? listenerYawDeg : 0.0f);
				float sinY = (float) Math.sin(yawRad);
				float cosY = (float) Math.cos(yawRad);
				float projRight = nx * (-cosY) + nz * (-sinY);
				float projForward = nx * (-sinY) + nz * cosY;
				if (Math.abs(projRight) > 1e-3f || Math.abs(projForward) > 1e-3f) {
					localRight = projRight;
					localForward = projForward;
				}
			}
		}

		float kickScale = (seatEnclosed && safeP >= 2.0f)
			? Math.clamp(rawStrength * ENCLOSED_KICK_SCALE, 0.0f, 1.0f)
			: scaledStrength;
		float newRoll = -localRight * 3.8f * kickScale;
		float newPitch = (localForward * 1.8f - 1.35f) * kickScale;
		float newYaw = localRight * 1.15f * kickScale;
		boolean kickExpired = kickDurationS <= 0.0f || kickAgeS >= kickDurationS;
		if (kickExpired || Math.abs(newRoll) + Math.abs(newPitch) >= Math.abs(kickRollDeg) + Math.abs(kickPitchDeg)) {
			kickRollDeg = newRoll;
			kickPitchDeg = newPitch;
			kickYawDeg = newYaw;
			kickAgeS = 0.0f;
			kickDurationS = seatEnclosed ? 0.34f : 0.52f;
			kickIsBlast = true;
		}

		float nextFov = Math.clamp(rawStrength * MAX_FOV_KICK_DEG, 0.0f, MAX_FOV_KICK_DEG)
			* (seatEnclosed ? 0.35f : 1.0f);
		if (nextFov > 0.05f && (fovKickDurationS <= 0.0f || fovKickAgeS >= fovKickDurationS || nextFov >= fovKickPeakDeg)) {
			fovKickPeakDeg = nextFov;
			fovKickAgeS = 0.0f;
			fovKickDurationS = FOV_KICK_DURATION_S;
		}

		float rawSway = nearProx > 0.0f
			? Math.max(nearProx * 0.85f, rawStrength)
			: (safeP >= 0.5f ? rawStrength * 0.8f : 0.0f);
		gunfireSwayIntensity = Math.clamp(Math.max(gunfireSwayIntensity, rawSway * armorScale), 0.0f, 1.0f);
	}

	public float gunfireSwayIntensity() {
		return gunfireSwayIntensity;
	}

	/**
	 * Feeds local-frame chassis motion to drive gentle inertial camera tilt on acceleration,
	 * hard braking, turning, falling, and touchdown compression.
	 */
	public void updateVehicleMotion(
		float accelFwdMps2,
		float accelRightMps2,
		float velYMps,
		float dvYMps,
		boolean firstPersonOptics
	) {
		float scale = firstPersonOptics ? 0.35f : 1.0f;
		float safeFwd = Float.isFinite(accelFwdMps2) ? Math.clamp(accelFwdMps2, -14.0f, 12.0f) : 0.0f;
		float safeRight = Float.isFinite(accelRightMps2) ? Math.clamp(accelRightMps2, -12.0f, 12.0f) : 0.0f;
		float safeVy = Float.isFinite(velYMps) ? Math.clamp(velYMps, -20.0f, 10.0f) : 0.0f;
		float safeDvY = Float.isFinite(dvYMps) ? Math.clamp(dvYMps, -15.0f, 15.0f) : 0.0f;

		// Forward acceleration tilts view gently back (-pitch); sudden braking pitches forward (+pitch).
		float longPitch = safeFwd >= 0.0f ? -safeFwd * 0.24f : -safeFwd * 0.34f;
		// Falling raises view slightly as the hull drops away underneath.
		float fallPitch = safeVy < -1.0f ? Math.max(-1.6f, (safeVy + 1.0f) * 0.28f) : 0.0f;
		targetInertiaPitchDeg = Math.clamp((longPitch + fallPitch) * scale, -MAX_INERTIA_PITCH_DEG, MAX_INERTIA_PITCH_DEG);
		targetInertiaRollDeg = Math.clamp(safeRight * 0.24f * scale, -MAX_INERTIA_ROLL_DEG, MAX_INERTIA_ROLL_DEG);

		// Touchdown impulse kicks the spring downward (+pitch) for a cushioned suspension dip.
		if (safeDvY > 1.2f) {
			float dipVel = Math.clamp((safeDvY - 1.2f) * 5.2f * scale, 0.0f, 24.0f);
			inertiaPitchVel = Math.min(28.0f, inertiaPitchVel + dipVel);
		}
	}

	public void clearMotionInertia() {
		targetInertiaPitchDeg = 0.0f;
		targetInertiaRollDeg = 0.0f;
	}

	public void reset() {
		trauma = 0.0f;
		kickPitchDeg = 0.0f;
		kickYawDeg = 0.0f;
		kickRollDeg = 0.0f;
		kickAgeS = 0.0f;
		kickDurationS = 0.0f;
		kickIsBlast = false;
		seismicPitchDeg = 0.0f;
		seismicRollDeg = 0.0f;
		seismicAgeS = 0.0f;
		seismicDurationS = 0.0f;
		flinchPitchDeg = 0.0f;
		flinchYawDeg = 0.0f;
		flinchRollDeg = 0.0f;
		flinchAgeS = 0.0f;
		flinchDurationS = 0.0f;
		fovKickPeakDeg = 0.0f;
		fovKickAgeS = 0.0f;
		fovKickDurationS = 0.0f;
		targetInertiaPitchDeg = 0.0f;
		targetInertiaRollDeg = 0.0f;
		inertiaPitchDeg = 0.0f;
		inertiaPitchVel = 0.0f;
		inertiaRollDeg = 0.0f;
		inertiaRollVel = 0.0f;
		gunfireSwayIntensity = 0.0f;
		timeS = 0.0;
		uavTimeS = 0.0;
	}

	/**
	 * Samples subtle propwash micro-tremor and high-speed aerodynamic dive buffeting for live UAV cameras
	 * without touching armored-vehicle trauma or motion inertia state.
	 */
	public ShakeOffset sampleUavShake(
		float dtSeconds,
		float propwashIntensity01,
		float diveBuffetIntensity01
	) {
		float dt = Float.isFinite(dtSeconds) ? Math.clamp(dtSeconds, 0.0f, 0.1f) : 0.0f;
		float prop = Float.isFinite(propwashIntensity01) ? Math.clamp(propwashIntensity01, 0.0f, 1.0f) : 0.0f;
		float dive = Float.isFinite(diveBuffetIntensity01) ? Math.clamp(diveBuffetIntensity01, 0.0f, 1.0f) : 0.0f;
		uavTimeS += dt;
		if (prop <= 1e-4f && dive <= 1e-4f) {
			return ShakeOffset.ZERO;
		}
		float p = prop * (0.45f + 0.55f * prop);
		float d = dive * (0.50f + 0.50f * dive);
		float yawDeg = 0.055f * p * (float) (0.6 * Math.sin(uavTimeS * 53.0 + 0.4) + 0.4 * Math.cos(uavTimeS * 89.0))
			+ 0.18f * d * (float) (0.65 * Math.sin(uavTimeS * 29.0 + 1.1) + 0.35 * Math.cos(uavTimeS * 47.0));
		float pitchDeg = 0.075f * p * (float) (0.65 * Math.sin(uavTimeS * 61.0 + 1.3) + 0.35 * Math.sin(uavTimeS * 97.0))
			+ 0.28f * d * (float) (0.60 * Math.sin(uavTimeS * 34.0 + 2.2) + 0.40 * Math.cos(uavTimeS * 58.0));
		float rollDeg = 0.110f * p * (float) (0.60 * Math.cos(uavTimeS * 47.0 + 0.7) + 0.40 * Math.sin(uavTimeS * 79.0))
			+ 0.34f * d * (float) (0.70 * Math.sin(uavTimeS * 26.0 + 0.2) + 0.30 * Math.cos(uavTimeS * 51.0));
		return new ShakeOffset(yawDeg, pitchDeg, rollDeg);
	}

	/**
	 * Steps and samples only operator blast shock (blast directional kick, Stage-1 seismic shock,
	 * and blast trauma tremor) for blending onto active UAV camera feeds when normal camera sampling
	 * returns early. Returns {@link ShakeOffset#ZERO} when no operator blast shock is active.
	 */
	public ShakeOffset sampleOperatorBlastOverlay(float dtSeconds) {
		float dt = Float.isFinite(dtSeconds) ? Math.clamp(dtSeconds, 0.0f, 0.1f) : 0.0f;
		timeS += dt;
		if (trauma > 0.0f) {
			trauma = Math.max(0.0f, trauma - TRAUMA_DECAY_PER_S * dt);
		}
		if (gunfireSwayIntensity > 0.0f) {
			gunfireSwayIntensity = Math.max(0.0f, gunfireSwayIntensity - GUNFIRE_SWAY_DECAY_PER_S * dt);
			if (gunfireSwayIntensity < 1e-4f) {
				gunfireSwayIntensity = 0.0f;
			}
		}

		float kPitch = 0.0f;
		float kYaw = 0.0f;
		float kRoll = 0.0f;
		if (kickDurationS > 0.0f && kickAgeS < kickDurationS) {
			kickAgeS += dt;
			if (kickAgeS < kickDurationS) {
				if (kickIsBlast) {
					float u = kickAgeS / kickDurationS;
					float env = (float) (Math.exp(-2.4 * u) * Math.cos(u * 2.2 * Math.PI)) * (1.0f - u);
					kPitch = kickPitchDeg * env;
					kYaw = kickYawDeg * env;
					kRoll = kickRollDeg * env;
				}
			} else {
				kickDurationS = 0.0f;
				kickIsBlast = false;
			}
		}

		if (seismicDurationS > 0.0f && seismicAgeS < seismicDurationS) {
			seismicAgeS += dt;
			if (seismicAgeS < seismicDurationS) {
				float u = seismicAgeS / seismicDurationS;
				float env = (float) (Math.exp(-2.0 * u) * Math.cos(u * 3.5 * Math.PI)) * (1.0f - u);
				kPitch += seismicPitchDeg * env;
				kRoll += seismicRollDeg * env;
			} else {
				seismicDurationS = 0.0f;
			}
		}

		if (fovKickDurationS > 0.0f && fovKickAgeS < fovKickDurationS) {
			fovKickAgeS += dt;
			if (fovKickAgeS >= fovKickDurationS) {
				fovKickDurationS = 0.0f;
				fovKickPeakDeg = 0.0f;
			}
		}

		if (trauma <= 1e-4f && kPitch == 0.0f && kYaw == 0.0f && kRoll == 0.0f) {
			return ShakeOffset.ZERO;
		}
		float shake = trauma * trauma;
		return new ShakeOffset(
			kYaw + sampleTremorYaw(shake),
			kPitch + sampleTremorPitch(shake),
			kRoll + sampleTremorRoll(shake)
		);
	}

	private float sampleTremorPitch(float shake) {
		return shake * MAX_PITCH_DEG
			* (float) (0.65 * Math.sin(timeS * 41.0) + 0.35 * Math.sin(timeS * 73.0 + 1.1));
	}

	private float sampleTremorYaw(float shake) {
		return shake * MAX_YAW_DEG
			* (float) (0.65 * Math.sin(timeS * 37.0 + 0.7) + 0.35 * Math.cos(timeS * 67.0));
	}

	private float sampleTremorRoll(float shake) {
		return shake * MAX_ROLL_DEG
			* (float) (0.65 * Math.sin(timeS * 47.0 + 2.3) + 0.35 * Math.sin(timeS * 83.0));
	}

	public ShakeOffset sample(float dtSeconds) {
		return sampleWithSway(dtSeconds, 0.0f, 1.0f, false);
	}

	public ShakeOffset sampleWithSway(float dtSeconds, float concussionIntensity, float aimSwayMult) {
		return sampleWithSway(dtSeconds, concussionIntensity, aimSwayMult, false);
	}

	public ShakeOffset sampleWithSway(
		float dtSeconds,
		float concussionIntensity,
		float aimSwayMult,
		boolean firstPersonOptics
	) {
		float dt = Float.isFinite(dtSeconds) ? Math.clamp(dtSeconds, 0.0f, 0.1f) : 0.0f;
		float conc = Float.isFinite(concussionIntensity) ? Math.clamp(concussionIntensity, 0.0f, 1.0f) : 0.0f;
		float aimMult = Float.isFinite(aimSwayMult) ? Math.max(1.0f, aimSwayMult) : 1.0f;
		float opticBlastScale = firstPersonOptics ? OPTIC_BLAST_SHAKE_SCALE : 1.0f;
		timeS += dt;
		if (trauma > 0.0f) {
			trauma = Math.max(0.0f, trauma - TRAUMA_DECAY_PER_S * dt);
		}
		if (gunfireSwayIntensity > 0.0f) {
			gunfireSwayIntensity = Math.max(0.0f, gunfireSwayIntensity - GUNFIRE_SWAY_DECAY_PER_S * dt);
			if (gunfireSwayIntensity < 1e-4f) {
				gunfireSwayIntensity = 0.0f;
			}
		}
		if (dt > 0.0f) {
			float decay = (float) Math.exp(-INERTIA_TARGET_DECAY_PER_S * dt);
			targetInertiaPitchDeg *= decay;
			targetInertiaRollDeg *= decay;

			float pitchAcc = (targetInertiaPitchDeg - inertiaPitchDeg) * INERTIA_SPRING_K - inertiaPitchVel * INERTIA_DAMPING;
			inertiaPitchVel += pitchAcc * dt;
			inertiaPitchDeg = Math.clamp(inertiaPitchDeg + inertiaPitchVel * dt, -MAX_INERTIA_PITCH_DEG, MAX_INERTIA_PITCH_DEG);

			float rollAcc = (targetInertiaRollDeg - inertiaRollDeg) * INERTIA_SPRING_K - inertiaRollVel * INERTIA_DAMPING;
			inertiaRollVel += rollAcc * dt;
			inertiaRollDeg = Math.clamp(inertiaRollDeg + inertiaRollVel * dt, -MAX_INERTIA_ROLL_DEG, MAX_INERTIA_ROLL_DEG);

			if (Math.abs(targetInertiaPitchDeg) < 1e-4f && Math.abs(inertiaPitchDeg) < 1e-4f && Math.abs(inertiaPitchVel) < 1e-3f) {
				inertiaPitchDeg = 0.0f;
				inertiaPitchVel = 0.0f;
			}
			if (Math.abs(targetInertiaRollDeg) < 1e-4f && Math.abs(inertiaRollDeg) < 1e-4f && Math.abs(inertiaRollVel) < 1e-3f) {
				inertiaRollDeg = 0.0f;
				inertiaRollVel = 0.0f;
			}
		}

		float kPitch = 0.0f;
		float kYaw = 0.0f;
		float kRoll = 0.0f;
		if (kickDurationS > 0.0f && kickAgeS < kickDurationS) {
			kickAgeS += dt;
			if (kickAgeS < kickDurationS) {
				float u = kickAgeS / kickDurationS;
				float env = kickIsBlast
					? (float) (Math.exp(-2.4 * u) * Math.cos(u * 2.2 * Math.PI)) * (1.0f - u)
					: (1.0f - u) * (1.0f - u);
				// Attenuate external blast kicks in 1P optics (0.65x) while keeping own cannon recoil intact.
				float kickScale = kickIsBlast ? opticBlastScale : 1.0f;
				kPitch = kickPitchDeg * env * kickScale;
				kYaw = kickYawDeg * env * kickScale;
				kRoll = kickRollDeg * env * kickScale;
			} else {
				kickDurationS = 0.0f;
				kickIsBlast = false;
			}
		}

		if (seismicDurationS > 0.0f && seismicAgeS < seismicDurationS) {
			seismicAgeS += dt;
			if (seismicAgeS < seismicDurationS) {
				float u = seismicAgeS / seismicDurationS;
				float env = (float) (Math.exp(-2.0 * u) * Math.cos(u * 3.5 * Math.PI)) * (1.0f - u);
				kPitch += seismicPitchDeg * env * opticBlastScale;
				kRoll += seismicRollDeg * env * opticBlastScale;
			} else {
				seismicDurationS = 0.0f;
			}
		}

		if (flinchDurationS > 0.0f && flinchAgeS < flinchDurationS) {
			flinchAgeS += dt;
			if (flinchAgeS < flinchDurationS) {
				float u = flinchAgeS / flinchDurationS;
				float env = (float) Math.exp(-3.0 * u) * (1.0f - u);
				kPitch += flinchPitchDeg * env;
				kYaw += flinchYawDeg * env;
				kRoll += flinchRollDeg * env;
			} else {
				flinchDurationS = 0.0f;
			}
		}

		if (fovKickDurationS > 0.0f && fovKickAgeS < fovKickDurationS) {
			fovKickAgeS += dt;
			if (fovKickAgeS >= fovKickDurationS) {
				fovKickDurationS = 0.0f;
				fovKickPeakDeg = 0.0f;
			}
		}

		boolean hasConcussion = conc > 0.002f;
		boolean hasGunfireSway = gunfireSwayIntensity > 1e-4f;
		boolean hasMedicalSway = aimMult > AIM_SWAY_ACTIVE_THRESHOLD;
		if (trauma <= 1e-4f && kPitch == 0.0f && kYaw == 0.0f && kRoll == 0.0f
			&& inertiaPitchDeg == 0.0f && inertiaRollDeg == 0.0f
			&& !hasConcussion && !hasGunfireSway && !hasMedicalSway) {
			return ShakeOffset.ZERO;
		}

		float shake = trauma * trauma * opticBlastScale;
		float tremorPitch = sampleTremorPitch(shake);
		float tremorYaw = sampleTremorYaw(shake);
		float tremorRoll = sampleTremorRoll(shake);

		SwayDeg concSway = hasConcussion ? ConcussionController.sampleSwayDeg(timeS, conc) : SwayDeg.ZERO;
		float concYaw = concSway.yawDeg();
		float concPitch = concSway.pitchDeg();
		float concRoll = concSway.rollDeg();

		float gfYaw = 0.0f;
		float gfPitch = 0.0f;
		float gfRoll = 0.0f;
		if (hasGunfireSway) {
			float gf = gunfireSwayIntensity * (0.45f + 0.55f * gunfireSwayIntensity) * opticBlastScale;
			gfYaw = 0.32f * gf * (float) (0.65 * Math.sin(timeS * 11.5 + 0.3) + 0.35 * Math.cos(timeS * 19.0));
			gfPitch = 0.40f * gf * (float) (0.60 * Math.sin(timeS * 13.0 + 1.4) + 0.40 * Math.cos(timeS * 21.5));
			gfRoll = 0.55f * gf * (float) (0.65 * Math.sin(timeS * 9.5 + 2.1) + 0.35 * Math.sin(timeS * 16.5));
		}

		float medYaw = 0.0f;
		float medPitch = 0.0f;
		float medRoll = 0.0f;
		if (hasMedicalSway) {
			float excess = Math.clamp(aimMult - 1.0f, 0.0f, 3.0f);
			medYaw = 0.35f * excess * (float) (0.65 * Math.sin(timeS * 1.7 + 0.9) + 0.35 * Math.cos(timeS * 3.1));
			medPitch = 0.28f * excess * (float) (0.60 * Math.sin(timeS * 1.3 + 2.0) + 0.40 * Math.cos(timeS * 2.6));
			medRoll = 0.22f * excess * (float) (0.70 * Math.cos(timeS * 1.1 + 0.4) + 0.30 * Math.sin(timeS * 2.2));
		}

		return new ShakeOffset(
			kYaw + tremorYaw + concYaw + gfYaw + medYaw,
			kPitch + tremorPitch + inertiaPitchDeg + concPitch + gfPitch + medPitch,
			kRoll + tremorRoll + inertiaRollDeg + concRoll + gfRoll + medRoll
		);
	}
}

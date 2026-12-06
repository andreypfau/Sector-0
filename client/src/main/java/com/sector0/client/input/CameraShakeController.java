package com.sector0.client.input;

import com.sector0.client.protocol.Sector0Messages.ImpactKind;

/**
 * Pure-Java trauma-based camera shake and recoil kick controller for armored vehicles.
 * Drives decaying pitch/yaw/roll kicks on cannon fire, incoming hits, nearby blasts, and hard landings.
 */
public final class CameraShakeController {
	private static final float TRAUMA_DECAY_PER_S = 1.65f;
	private static final float MAX_PITCH_DEG = 2.1f;
	private static final float MAX_YAW_DEG = 1.25f;
	private static final float MAX_ROLL_DEG = 2.4f;
	private static final double EXPLOSION_MAX_RANGE_M = 48.0;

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
	private double timeS;
	private int kickParity = 1;

	public void addTrauma(float amount) {
		if (!Float.isFinite(amount) || amount <= 0.0f) {
			return;
		}
		trauma = Math.clamp(trauma + amount, 0.0f, 1.0f);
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
		} else if (caliberMm >= 15.0f) {
			float target = Math.min(0.28f, trauma + (firstPersonOptics ? 0.08f : 0.05f));
			trauma = Math.max(trauma, target);
			if (kickDurationS <= 0.0f || kickAgeS >= kickDurationS) {
				kickPitchDeg = firstPersonOptics ? -0.14f : -0.08f;
				kickYawDeg = kickParity * 0.05f;
				kickRollDeg = kickParity * 0.07f;
				kickAgeS = 0.0f;
				kickDurationS = 0.08f;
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
			}
			case RICOCHET, NON_PENETRATION -> {
				addTrauma(0.45f);
				kickPitchDeg = -0.65f;
				kickYawDeg = kickParity * 0.55f;
				kickRollDeg = kickParity * 0.95f;
				kickAgeS = 0.0f;
				kickDurationS = 0.22f;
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

	public void reset() {
		trauma = 0.0f;
		kickPitchDeg = 0.0f;
		kickYawDeg = 0.0f;
		kickRollDeg = 0.0f;
		kickAgeS = 0.0f;
		kickDurationS = 0.0f;
	}

	public ShakeOffset sample(float dtSeconds) {
		float dt = Float.isFinite(dtSeconds) ? Math.clamp(dtSeconds, 0.0f, 0.1f) : 0.0f;
		timeS += dt;
		if (trauma > 0.0f) {
			trauma = Math.max(0.0f, trauma - TRAUMA_DECAY_PER_S * dt);
		}

		float kPitch = 0.0f;
		float kYaw = 0.0f;
		float kRoll = 0.0f;
		if (kickDurationS > 0.0f && kickAgeS < kickDurationS) {
			kickAgeS += dt;
			if (kickAgeS < kickDurationS) {
				float u = kickAgeS / kickDurationS;
				float env = (1.0f - u) * (1.0f - u);
				kPitch = kickPitchDeg * env;
				kYaw = kickYawDeg * env;
				kRoll = kickRollDeg * env;
			} else {
				kickDurationS = 0.0f;
			}
		}

		if (trauma <= 1e-4f && kPitch == 0.0f && kYaw == 0.0f && kRoll == 0.0f) {
			return ShakeOffset.ZERO;
		}

		float shake = trauma * trauma;
		float tremorPitch = shake * MAX_PITCH_DEG
			* (float) (0.65 * Math.sin(timeS * 41.0) + 0.35 * Math.sin(timeS * 73.0 + 1.1));
		float tremorYaw = shake * MAX_YAW_DEG
			* (float) (0.65 * Math.sin(timeS * 37.0 + 0.7) + 0.35 * Math.cos(timeS * 67.0));
		float tremorRoll = shake * MAX_ROLL_DEG
			* (float) (0.65 * Math.sin(timeS * 47.0 + 2.3) + 0.35 * Math.sin(timeS * 83.0));

		return new ShakeOffset(kYaw + tremorYaw, kPitch + tremorPitch, kRoll + tremorRoll);
	}
}

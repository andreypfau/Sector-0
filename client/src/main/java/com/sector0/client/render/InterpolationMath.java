package com.sector0.client.render;

import org.joml.Quaternionf;

/**
 * High-precision interpolation helpers for double-precision world coordinates, wrapped angles,
 * and YXZ vehicle chassis orientations.
 */
public final class InterpolationMath {
	private InterpolationMath() {
	}

	public static double lerp(double a, double b, float t) {
		if (!Double.isFinite(a) || !Double.isFinite(b)) {
			return 0.0;
		}
		float ct = Float.isFinite(t) ? Math.clamp(t, 0.0f, 1.0f) : 0.0f;
		return a + (b - a) * (double) ct;
	}

	public static float lerp(float a, float b, float t) {
		if (!Float.isFinite(a) || !Float.isFinite(b)) {
			return 0.0f;
		}
		float ct = Float.isFinite(t) ? Math.clamp(t, 0.0f, 1.0f) : 0.0f;
		return a + (b - a) * ct;
	}

	public static float lerpAngleRad(float a, float b, float t) {
		if (!Float.isFinite(a) || !Float.isFinite(b)) {
			return 0.0f;
		}
		float ct = Float.isFinite(t) ? Math.clamp(t, 0.0f, 1.0f) : 0.0f;
		double diff = ((double) b - (double) a + Math.PI) % (2.0 * Math.PI);
		if (diff < 0.0) {
			diff += 2.0 * Math.PI;
		}
		diff -= Math.PI;
		return wrapAngleRad((double) a + diff * (double) ct);
	}

	public static Quaternionf chassisRotationYXZ(float yawRad, float pitchRad, float rollRad) {
		return new Quaternionf().rotationYXZ(
			finiteOrZero(yawRad),
			finiteOrZero(pitchRad),
			finiteOrZero(rollRad)
		);
	}

	public static float snapshotAlpha(long prevTimeMs, long currTimeMs, long nowMs) {
		if (currTimeMs <= prevTimeMs) {
			return 1.0f;
		}
		long spanMs = Math.clamp(currTimeMs - prevTimeMs, 20L, 250L);
		return Math.clamp((float) (nowMs - currTimeMs) / (float) spanMs, 0.0f, 1.0f);
	}

	public static float snapshotAlphaNs(long prevTimeNs, long nextTimeNs, long renderTimeNs) {
		if (nextTimeNs <= prevTimeNs) {
			return 1.0f;
		}
		double span = (double) (nextTimeNs - prevTimeNs);
		double elapsed = (double) (renderTimeNs - prevTimeNs);
		return Math.clamp((float) (elapsed / span), 0.0f, 1.0f);
	}

	public static float wrapDegrees(float deg) {
		if (!Float.isFinite(deg)) {
			return 0.0f;
		}
		double wrapped = ((double) deg + 180.0) % 360.0;
		if (wrapped < 0.0) {
			wrapped += 360.0;
		}
		return (float) (wrapped - 180.0);
	}

	public static float expSmoothingAlpha(float rateHz, float dtSeconds) {
		if (!Float.isFinite(rateHz) || rateHz <= 0.0f || !Float.isFinite(dtSeconds) || dtSeconds <= 0.0f) {
			return 1.0f;
		}
		return Math.clamp((float) (1.0 - Math.exp(-rateHz * (double) dtSeconds)), 0.0f, 1.0f);
	}

	private static float wrapAngleRad(double angle) {
		double wrapped = (angle + Math.PI) % (2.0 * Math.PI);
		if (wrapped < 0.0) {
			wrapped += 2.0 * Math.PI;
		}
		return (float) (wrapped - Math.PI);
	}

	private static float finiteOrZero(float v) {
		return Float.isFinite(v) ? v : 0.0f;
	}
}

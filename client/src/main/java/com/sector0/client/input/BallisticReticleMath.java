package com.sector0.client.input;

import java.util.Objects;
import java.util.Optional;
import org.joml.Matrix4f;
import org.joml.Vector3f;
import org.joml.Vector4f;

/**
 * Pure-Java ballistic drop estimation (matching {@code sector0_ballistics/src/projectile.rs})
 * and world-to-screen reticle projection math.
 */
public final class BallisticReticleMath {
	private static final float GRAVITY_MPS2 = 9.81f;
	private static final double STEP_DT_S = 0.005;
	private static final int MAX_STEPS = 2400; // 12 seconds max flight horizon
	private static final float MAX_RANGE_M = 6000.0f;

	private BallisticReticleMath() {
	}

	/**
	 * Computes gravity drop (meters) at horizontal range {@code distanceM} using quadratic
	 * aerodynamic drag {@code dragCoeff} matching the server projectile integrator.
	 */
	public static float ballisticDropMeters(float distanceM, float muzzleVelMps, float dragCoeff) {
		if (!Float.isFinite(distanceM) || distanceM <= 0.0f
			|| !Float.isFinite(muzzleVelMps) || muzzleVelMps <= 1e-3f) {
			return 0.0f;
		}
		double targetDist = Math.min(distanceM, MAX_RANGE_M);
		double k = (Float.isFinite(dragCoeff) && dragCoeff > 0.0f) ? dragCoeff : 0.0;
		double x = 0.0;
		double y = 0.0;
		double vx = muzzleVelMps;
		double vy = 0.0;

		for (int i = 0; i < MAX_STEPS; i++) {
			double prevX = x;
			double prevY = y;
			double prevVx = vx;
			double prevVy = vy;

			double speed = Math.hypot(prevVx, prevVy);
			double dragFactor = 1.0 / (1.0 + k * speed * STEP_DT_S);
			vx = prevVx * dragFactor;
			vy = prevVy * dragFactor - GRAVITY_MPS2 * STEP_DT_S;

			x += 0.5 * (prevVx + vx) * STEP_DT_S;
			y += 0.5 * (prevVy + vy) * STEP_DT_S;

			if (x >= targetDist) {
				double span = x - prevX;
				double frac = span > 1e-9 ? Math.clamp((targetDist - prevX) / span, 0.0, 1.0) : 1.0;
				double drop = -(prevY + (y - prevY) * frac);
				return Float.isFinite((float) drop) ? (float) Math.max(0.0, drop) : 0.0f;
			}
		}
		double fallbackDrop = -y;
		return Double.isFinite(fallbackDrop) ? (float) Math.max(0.0, fallbackDrop) : 0.0f;
	}

	/**
	 * Converts ballistic drop in meters at {@code distanceM} into vertical HUD pixel offset below boresight.
	 */
	public static float dropPixels(
		float distanceM,
		float muzzleVelMps,
		float dragCoeff,
		float verticalFovDeg,
		int screenH
	) {
		if (!Float.isFinite(distanceM) || distanceM <= 0.5f
			|| !Float.isFinite(verticalFovDeg) || verticalFovDeg <= 0.1f
			|| screenH <= 0) {
			return 0.0f;
		}
		float dropM = ballisticDropMeters(distanceM, muzzleVelMps, dragCoeff);
		double halfFovRad = Math.toRadians(Math.clamp(verticalFovDeg, 1.0f, 170.0f) * 0.5f);
		double focalY = (screenH * 0.5) / Math.tan(halfFovRad);
		double px = (dropM / distanceM) * focalY;
		return Double.isFinite(px) ? (float) px : 0.0f;
	}

	/**
	 * Projects a camera-relative 3D point onto 2D screen pixels {@code [sx, sy]} (origin top-left).
	 * Returns empty when the point is behind the camera or non-finite.
	 */
	public static Optional<float[]> projectWorldToScreen(
		Vector3f camRelWorld,
		Matrix4f viewProj,
		int screenW,
		int screenH
	) {
		Objects.requireNonNull(camRelWorld, "camRelWorld");
		Objects.requireNonNull(viewProj, "viewProj");
		if (screenW <= 0 || screenH <= 0 || !camRelWorld.isFinite()) {
			return Optional.empty();
		}
		Vector4f clip = viewProj.transform(new Vector4f(camRelWorld.x, camRelWorld.y, camRelWorld.z, 1.0f));
		if (!Float.isFinite(clip.w) || clip.w <= 1e-4f) {
			return Optional.empty();
		}
		float ndcX = clip.x / clip.w;
		float ndcY = clip.y / clip.w;
		if (!Float.isFinite(ndcX) || !Float.isFinite(ndcY)) {
			return Optional.empty();
		}
		float sx = (ndcX * 0.5f + 0.5f) * screenW;
		float sy = (0.5f - ndcY * 0.5f) * screenH;
		if (!Float.isFinite(sx) || !Float.isFinite(sy)) {
			return Optional.empty();
		}
		return Optional.of(new float[] {sx, sy});
	}
}

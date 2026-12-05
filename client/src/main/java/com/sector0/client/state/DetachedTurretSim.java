package com.sector0.client.state;

import com.sector0.client.protocol.Sector0Messages.TurretDetach;
import com.sector0.client.render.InterpolationMath;
import java.util.Objects;
import java.util.OptionalDouble;
import org.joml.Quaternionf;

/**
 * Local ballistic simulation of a turret blown off by catastrophic ammunition detonation.
 * Mirrors {@code crates/sector0_vehicle_physics/src/detached_turret.rs}.
 */
public final class DetachedTurretSim {
	private static final float GRAVITY_MPS2 = 9.81f;
	private static final float AIR_DRAG_PER_S = 0.15f;
	private static final float BOUNCE_RESTITUTION = 0.22f;
	private static final float BOUNCE_MIN_VEL_MPS = 0.85f;
	private static final float GROUND_FRICTION_PER_S = 6.0f;
	private static final float ANGULAR_DAMPING_PER_S = 7.5f;
	private static final float WALL_BOUNCE_RESTITUTION = 0.35f;
	private static final float REST_SPEED_SQ = 0.04f;
	private static final double TURRET_CONTACT_CLEARANCE_M = 0.4;

	@FunctionalInterface
	public interface SolidBlockQuery {
		boolean isSolid(int x, int y, int z);

		default OptionalDouble surfaceHeightBelow(double x, double yStart, double z, double maxDrop) {
			if (!Double.isFinite(x) || !Double.isFinite(yStart) || !Double.isFinite(z)
				|| !Double.isFinite(maxDrop) || maxDrop < 0.0) {
				return OptionalDouble.empty();
			}
			int bx = (int) Math.floor(x);
			int bz = (int) Math.floor(z);
			int topY = (int) Math.floor(yStart);
			int minY = (int) Math.floor(yStart - maxDrop);
			for (int by = topY; by >= minY; by--) {
				if (isSolid(bx, by, bz) && !isSolid(bx, by + 1, bz)) {
					double colTop = (double) by + 1.0;
					if (colTop <= yStart + 1e-4 && yStart - colTop <= maxDrop + 1e-4) {
						return OptionalDouble.of(colTop);
					}
				}
			}
			return OptionalDouble.empty();
		}
	}

	private double prevX;
	private double prevY;
	private double prevZ;
	private double x;
	private double y;
	private double z;
	private float vx;
	private float vy;
	private float vz;
	private float ax;
	private float ay;
	private float az;
	private final Quaternionf prevRotation;
	private final Quaternionf rotation;
	private boolean resting;

	public DetachedTurretSim(
		double x, double y, double z,
		float vx, float vy, float vz,
		float ax, float ay, float az,
		float yawRad, float pitchRad, float rollRad
	) {
		this.x = Double.isFinite(x) ? x : 0.0;
		this.y = Double.isFinite(y) ? y : 0.0;
		this.z = Double.isFinite(z) ? z : 0.0;
		this.prevX = this.x;
		this.prevY = this.y;
		this.prevZ = this.z;
		this.vx = finiteOrZero(vx);
		this.vy = finiteOrZero(vy);
		this.vz = finiteOrZero(vz);
		this.ax = finiteOrZero(ax);
		this.ay = finiteOrZero(ay);
		this.az = finiteOrZero(az);
		this.rotation = InterpolationMath.chassisRotationYXZ(yawRad, pitchRad, rollRad).normalize();
		this.prevRotation = new Quaternionf(this.rotation);
	}

	public static DetachedTurretSim fromMessage(TurretDetach msg) {
		Objects.requireNonNull(msg, "msg");
		double[] pos = msg.pos();
		float[] lin = msg.linearVel();
		float[] ang = msg.angularVel();
		return new DetachedTurretSim(
			pos[0], pos[1], pos[2],
			lin[0], lin[1], lin[2],
			ang[0], ang[1], ang[2],
			msg.yawRad(), msg.pitchRad(), msg.rollRad()
		);
	}

	public void step(float dt, SolidBlockQuery world) {
		Objects.requireNonNull(world, "world");
		this.prevX = this.x;
		this.prevY = this.y;
		this.prevZ = this.z;
		this.prevRotation.set(this.rotation);

		if (!Float.isFinite(dt) || dt <= 0.0f || resting) {
			return;
		}
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)
			|| !Float.isFinite(vx) || !Float.isFinite(vy) || !Float.isFinite(vz)
			|| !Float.isFinite(ax) || !Float.isFinite(ay) || !Float.isFinite(az)) {
			vx = 0.0f;
			vy = 0.0f;
			vz = 0.0f;
			ax = 0.0f;
			ay = 0.0f;
			az = 0.0f;
			resting = true;
			return;
		}

		vy -= GRAVITY_MPS2 * dt;
		float drag = Math.clamp(1.0f - AIR_DRAG_PER_S * dt, 0.0f, 1.0f);
		vx *= drag;
		vy *= drag;
		vz *= drag;
		x += (double) vx * (double) dt;
		y += (double) vy * (double) dt;
		z += (double) vz * (double) dt;

		float wx = ax * dt;
		float wy = ay * dt;
		float wz = az * dt;
		float angle = (float) Math.sqrt(wx * wx + wy * wy + wz * wz);
		if (angle > 1e-6f) {
			float inv = 1.0f / angle;
			Quaternionf deltaQ = new Quaternionf().fromAxisAngleRad(wx * inv, wy * inv, wz * inv, angle);
			deltaQ.mul(rotation, rotation).normalize();
		}

		OptionalDouble groundY = world.surfaceHeightBelow(x, y + 1.5, z, 3.5);
		if (groundY.isPresent()) {
			double gy = groundY.getAsDouble();
			double minY = gy + TURRET_CONTACT_CLEARANCE_M;
			if (y <= minY) {
				y = minY;
				if (vy < 0.0f) {
					if (Math.abs(vy) < BOUNCE_MIN_VEL_MPS) {
						vy = 0.0f;
					} else {
						vy = -vy * BOUNCE_RESTITUTION;
					}
				}
				float friction = Math.clamp(1.0f - GROUND_FRICTION_PER_S * dt, 0.0f, 1.0f);
				vx *= friction;
				vz *= friction;
				float angDamp = Math.clamp(1.0f - ANGULAR_DAMPING_PER_S * dt, 0.0f, 1.0f);
				ax *= angDamp;
				ay *= angDamp;
				az *= angDamp;

				float linSq = vx * vx + vy * vy + vz * vz;
				float angSq = ax * ax + ay * ay + az * az;
				if (linSq < REST_SPEED_SQ && angSq < REST_SPEED_SQ) {
					vx = 0.0f;
					vy = 0.0f;
					vz = 0.0f;
					ax = 0.0f;
					ay = 0.0f;
					az = 0.0f;
					resting = true;
				}
			}
		}

		int bx = (int) Math.floor(x);
		int by = (int) Math.floor(y + 0.3);
		int bz = (int) Math.floor(z);
		boolean aboveGround = groundY.isEmpty() || (double) by >= groundY.getAsDouble();
		if (aboveGround && world.isSolid(bx, by, bz)) {
			vx *= -WALL_BOUNCE_RESTITUTION;
			vz *= -WALL_BOUNCE_RESTITUTION;
			x += (double) vx * (double) dt;
			z += (double) vz * (double) dt;
		}
	}

	public double prevX() {
		return prevX;
	}

	public double prevY() {
		return prevY;
	}

	public double prevZ() {
		return prevZ;
	}

	public double x() {
		return x;
	}

	public double y() {
		return y;
	}

	public double z() {
		return z;
	}

	public Quaternionf prevRotation() {
		return new Quaternionf(prevRotation);
	}

	public Quaternionf rotation() {
		return new Quaternionf(rotation);
	}

	public boolean resting() {
		return resting;
	}

	private static float finiteOrZero(float v) {
		return Float.isFinite(v) ? v : 0.0f;
	}
}

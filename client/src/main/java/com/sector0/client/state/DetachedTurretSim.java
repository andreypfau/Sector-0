package com.sector0.client.state;

import com.sector0.client.protocol.Sector0Messages.TurretDetach;
import com.sector0.client.render.InterpolationMath;
import java.util.Objects;
import java.util.OptionalDouble;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Local 3D rigid-body ballistic simulation of a turret blown off by catastrophic ammunition detonation.
 * Collides 8 rotated turret-hull OBB corners + 2 barrel points against solid world voxels with
 * multi-corner ground support, exact wall MTV pushout, and contact angular impulses.
 * Mirrors {@code crates/sector0_vehicle_physics/src/detached_turret.rs}.
 */
public final class DetachedTurretSim {
	private static final float GRAVITY_MPS2 = 9.81f;
	private static final float AIR_DRAG_PER_S = 0.15f;
	private static final float TURRET_MASS_TONS = 20.0f;
	private static final float INV_MASS = 1.0f / TURRET_MASS_TONS;

	private static final float OBB_CX = 0.0f;
	private static final float OBB_CY = 0.55f;
	private static final float OBB_CZ = 0.35f;
	private static final float OBB_HX = 1.45f;
	private static final float OBB_HY = 0.55f;
	private static final float OBB_HZ = 2.10f;

	private static final float INV_IX;
	private static final float INV_IY;
	private static final float INV_IZ;

	static {
		float factor = TURRET_MASS_TONS / 12.0f;
		INV_IX = 1.0f / (factor * (4.0f * OBB_HY * OBB_HY + 4.0f * OBB_HZ * OBB_HZ));
		INV_IY = 1.0f / (factor * (4.0f * OBB_HX * OBB_HX + 4.0f * OBB_HZ * OBB_HZ));
		INV_IZ = 1.0f / (factor * (4.0f * OBB_HX * OBB_HX + 4.0f * OBB_HY * OBB_HY));
	}

	/**
	 * 8 turret-hull OBB corners + 2 barrel sample points in turret-local meters.
	 */
	public static final float[][] LOCAL_SAMPLE_POINTS = {
		{OBB_CX - OBB_HX, OBB_CY - OBB_HY, OBB_CZ - OBB_HZ},
		{OBB_CX + OBB_HX, OBB_CY - OBB_HY, OBB_CZ - OBB_HZ},
		{OBB_CX - OBB_HX, OBB_CY + OBB_HY, OBB_CZ - OBB_HZ},
		{OBB_CX + OBB_HX, OBB_CY + OBB_HY, OBB_CZ - OBB_HZ},
		{OBB_CX - OBB_HX, OBB_CY - OBB_HY, OBB_CZ + OBB_HZ},
		{OBB_CX + OBB_HX, OBB_CY - OBB_HY, OBB_CZ + OBB_HZ},
		{OBB_CX - OBB_HX, OBB_CY + OBB_HY, OBB_CZ + OBB_HZ},
		{OBB_CX + OBB_HX, OBB_CY + OBB_HY, OBB_CZ + OBB_HZ},
		{0.0f, 0.60f, -3.2f},
		{0.0f, 0.60f, -5.2f}
	};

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
			stopAtRest();
			return;
		}

		int substeps = Math.clamp((int) Math.ceil(dt / 0.025f), 1, 8);
		float dtSub = dt / substeps;

		Vector3f rWorld = new Vector3f();
		Vector3f cgWorld = new Vector3f();
		Vector3f rCg = new Vector3f();
		Vector3f vC = new Vector3f();
		Vector3f fallback = new Vector3f();
		Vector3f pushDirScratch = new Vector3f();
		Vector3f bestWallDir = new Vector3f();
		Vector3f bestWallRcg = new Vector3f();
		Quaternionf deltaQ = new Quaternionf();
		Quaternionf invRot = new Quaternionf();

		Vector3f[] hitR = new Vector3f[LOCAL_SAMPLE_POINTS.length];
		for (int i = 0; i < hitR.length; i++) {
			hitR[i] = new Vector3f();
		}
		double[] hitPen = new double[LOCAL_SAMPLE_POINTS.length];

		for (int s = 0; s < substeps; s++) {
			if (resting) {
				break;
			}
			vy -= GRAVITY_MPS2 * dtSub;
			float drag = Math.clamp(1.0f - AIR_DRAG_PER_S * dtSub, 0.0f, 1.0f);
			vx *= drag;
			vy *= drag;
			vz *= drag;
			x += (double) vx * (double) dtSub;
			y += (double) vy * (double) dtSub;
			z += (double) vz * (double) dtSub;

			float wx = ax * dtSub;
			float wy = ay * dtSub;
			float wz = az * dtSub;
			float angle = (float) Math.sqrt(wx * wx + wy * wy + wz * wz);
			if (angle > 1e-6f) {
				float inv = 1.0f / angle;
				deltaQ.fromAxisAngleRad(wx * inv, wy * inv, wz * inv, angle);
				deltaQ.mul(rotation, rotation).normalize();
			}

			rotation.transform(cgWorld.set(OBB_CX, OBB_CY, OBB_CZ));

			// 1) Resolve deepest vertical ground penetration across all 8 OBB corners + 2 barrel points.
			double maxGroundPen = 0.0;
			int hitCount = 0;
			for (float[] lp : LOCAL_SAMPLE_POINTS) {
				rotation.transform(rWorld.set(lp[0], lp[1], lp[2]));
				double px = x + rWorld.x;
				double py = y + rWorld.y;
				double pz = z + rWorld.z;
				OptionalDouble groundY = world.surfaceHeightBelow(px, py + 1.5, pz, 3.5);
				if (groundY.isEmpty()) {
					continue;
				}
				double gy = groundY.getAsDouble();
				if (!Double.isFinite(gy)) {
					continue;
				}
				double pen = gy - py;
				if (pen > 0.0) {
					if (pen > maxGroundPen) {
						maxGroundPen = pen;
					}
					hitR[hitCount].set(rWorld);
					hitPen[hitCount] = pen;
					hitCount++;
				}
			}

			if (maxGroundPen > 0.0) {
				y += maxGroundPen;
				float maxImpactVy = 0.0f;
				rotation.conjugate(invRot);
				for (int i = 0; i < hitCount; i++) {
					if (hitPen[i] + 0.04 < maxGroundPen) {
						continue;
					}
					hitR[i].sub(cgWorld, rCg);
					contactVelocity(rCg, vC);
					if (vC.y < 0.0f) {
						maxImpactVy = Math.max(maxImpactVy, -vC.y);
						float restitution = -vC.y < 1.1f ? 0.0f : 0.22f;
						applyContactImpulse(invRot, rCg, 0.0f, 1.0f, 0.0f, vC.y, restitution);
					}
				}

				float friction = Math.clamp(1.0f - 5.0f * dtSub, 0.0f, 1.0f);
				vx *= friction;
				vz *= friction;
				float angDamp = maxImpactVy < 1.2f
					? Math.clamp(1.0f - 9.0f * dtSub, 0.0f, 1.0f)
					: Math.clamp(1.0f - 4.5f * dtSub, 0.0f, 1.0f);
				ax *= angDamp;
				ay *= angDamp;
				az *= angDamp;

				float linSq = vx * vx + vy * vy + vz * vz;
				float angSq = ax * ax + ay * ay + az * az;
				if (linSq < 0.05f && angSq < 0.08f) {
					stopAtRest();
					break;
				}
			}

			// 2) Resolve horizontal wall overlap across all 10 rotated sample points with exact MTV.
			double bestWallDepth = 0.0;
			boolean hasWallHit = false;
			for (float[] lp : LOCAL_SAMPLE_POINTS) {
				rotation.transform(rWorld.set(lp[0], lp[1], lp[2]));
				double px = x + rWorld.x;
				double py = y + rWorld.y;
				double pz = z + rWorld.z;
				int bx = (int) Math.floor(px);
				int by = (int) Math.floor(py + 0.02);
				int bz = (int) Math.floor(pz);
				if (!world.isSolid(bx, by, bz)) {
					continue;
				}
				if (!world.isSolid(bx, by + 1, bz) && (double) by + 1.0 <= py + 0.04) {
					continue;
				}
				rWorld.sub(cgWorld, rCg);
				fallback.set(-rCg.x, 0.0f, -rCg.z);
				if (fallback.lengthSquared() > 1e-8f) {
					fallback.normalize();
				} else {
					fallback.zero();
				}
				double depth = wallMtv(world, bx, by, bz, px, pz, fallback, pushDirScratch);
				if (depth > 0.0 && (!hasWallHit || depth > bestWallDepth)) {
					hasWallHit = true;
					bestWallDepth = depth;
					bestWallDir.set(pushDirScratch);
					bestWallRcg.set(rCg);
				}
			}

			if (hasWallHit) {
				double clampedDepth = Math.min(bestWallDepth, 0.6);
				x += (double) bestWallDir.x * clampedDepth;
				z += (double) bestWallDir.z * clampedDepth;
				contactVelocity(bestWallRcg, vC);
				float vn = vC.dot(bestWallDir);
				if (vn < 0.0f) {
					rotation.conjugate(invRot);
					applyContactImpulse(invRot, bestWallRcg, bestWallDir.x, bestWallDir.y, bestWallDir.z, vn, 0.30f);
				}
			}
		}
	}

	/**
	 * Computes the world-space coordinates of all 10 collision points (8 OBB corners + 2 barrel tips).
	 */
	public double[][] worldSamplePoints() {
		double[][] out = new double[LOCAL_SAMPLE_POINTS.length][3];
		Vector3f r = new Vector3f();
		for (int i = 0; i < LOCAL_SAMPLE_POINTS.length; i++) {
			float[] lp = LOCAL_SAMPLE_POINTS[i];
			rotation.transform(r.set(lp[0], lp[1], lp[2]));
			out[i][0] = x + r.x;
			out[i][1] = y + r.y;
			out[i][2] = z + r.z;
		}
		return out;
	}

	private void contactVelocity(Vector3f rCg, Vector3f out) {
		out.set(
			vx + (ay * rCg.z - az * rCg.y),
			vy + (az * rCg.x - ax * rCg.z),
			vz + (ax * rCg.y - ay * rCg.x)
		);
	}

	private void applyContactImpulse(
		Quaternionf invRot,
		Vector3f rCg,
		float nx, float ny, float nz,
		float vn,
		float restitution
	) {
		float rcx = rCg.y * nz - rCg.z * ny;
		float rcy = rCg.z * nx - rCg.x * nz;
		float rcz = rCg.x * ny - rCg.y * nx;

		Vector3f localRn = invRot.transform(new Vector3f(rcx, rcy, rcz));
		localRn.mul(INV_IX, INV_IY, INV_IZ);
		Vector3f invIRn = rotation.transform(localRn);

		float denom = INV_MASS + (rcx * invIRn.x + rcy * invIRn.y + rcz * invIRn.z);
		if (denom <= 1e-6f) {
			return;
		}
		float j = -(1.0f + restitution) * vn / denom;
		vx += nx * (j * INV_MASS);
		vy += ny * (j * INV_MASS);
		vz += nz * (j * INV_MASS);
		ax += invIRn.x * j;
		ay += invIRn.y * j;
		az += invIRn.z * j;
	}

	private static double wallMtv(
		SolidBlockQuery world,
		int bx, int by, int bz,
		double wx, double wz,
		Vector3f fallback,
		Vector3f outDir
	) {
		final double eps = 0.004;
		double bestDepth = Double.POSITIVE_INFINITY;
		boolean found = false;

		if (!world.isSolid(bx - 1, by, bz)) {
			double d = (wx - (double) bx) + eps;
			if (d < bestDepth) {
				bestDepth = d;
				outDir.set(-1.0f, 0.0f, 0.0f);
				found = true;
			}
		}
		if (!world.isSolid(bx + 1, by, bz)) {
			double d = ((double) (bx + 1) - wx) + eps;
			if (d < bestDepth) {
				bestDepth = d;
				outDir.set(1.0f, 0.0f, 0.0f);
				found = true;
			}
		}
		if (!world.isSolid(bx, by, bz - 1)) {
			double d = (wz - (double) bz) + eps;
			if (d < bestDepth) {
				bestDepth = d;
				outDir.set(0.0f, 0.0f, -1.0f);
				found = true;
			}
		}
		if (!world.isSolid(bx, by, bz + 1)) {
			double d = ((double) (bz + 1) - wz) + eps;
			if (d < bestDepth) {
				bestDepth = d;
				outDir.set(0.0f, 0.0f, 1.0f);
				found = true;
			}
		}

		if (found) {
			return bestDepth;
		}
		if (fallback.lengthSquared() > 1e-6f) {
			outDir.set(fallback);
			return 0.15;
		}
		return 0.0;
	}

	private void stopAtRest() {
		vx = 0.0f;
		vy = 0.0f;
		vz = 0.0f;
		ax = 0.0f;
		ay = 0.0f;
		az = 0.0f;
		resting = true;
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

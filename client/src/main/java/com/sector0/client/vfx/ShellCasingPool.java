package com.sector0.client.vfx;

import com.sector0.client.input.VehicleCollisionHelper.WorldObb;
import com.sector0.client.model.OrdnanceAssetRegistry;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Iterator;
import java.util.List;
import java.util.Objects;
import java.util.OptionalDouble;
import org.joml.Quaternionf;

/**
 * Client-side pool of physical 3D ejected shell casings with gravity, tumble spin,
 * voxel ground/wall bounce, vehicle & ragdoll OBB collision, resting settlement, and FIFO cap eviction.
 */
public final class ShellCasingPool {
	public static final int MAX_CASINGS = 256;
	public static final float LIFETIME_S = 15.0f;
	public static final float LARGE_STUB_WIDTH_M = 0.24f;
	public static final float LARGE_STUB_LENGTH_M = 0.19f;
	public static final float BRASS_152_WIDTH_M = 0.20f;
	public static final float BRASS_152_LENGTH_M = 0.56f;
	public static final float SMALL_CARTRIDGE_WIDTH_M = 0.062f;
	public static final float SMALL_CARTRIDGE_LENGTH_M = 0.205f;
	public static final float RIFLE_CASING_WIDTH_M = 0.014f;
	public static final float RIFLE_CASING_LENGTH_M = 0.048f;
	public static final String CASING_545_STEEL = "casing_545_steel";
	public static final String CASING_556_BRASS = "casing_556_brass";
	private static final int MAX_PENDING_BOUNCES = 16;

	public record CasingBounce(double x, double y, double z, float caliberMm, float impactSpeed) {
	}

	private static final float GRAVITY_MPS2 = 9.81f;
	private static final float AIR_DRAG_PER_S = 0.2f;
	private static final float BOUNCE_RESTITUTION = 0.44f;
	private static final float BOUNCE_MIN_VEL_MPS = 0.55f;
	private static final float GROUND_FRICTION_PER_S = 6.5f;
	private static final float ANGULAR_DAMPING_PER_S = 7.5f;
	private static final float WALL_BOUNCE_RESTITUTION = 0.42f;
	private static final float REST_LIN_SQ = 0.015f;
	private static final float REST_ANG_SQ = 0.08f;

	public static final class ShellCasing {
		private final float caliberMm;
		private final String casingModelId;
		private final float renderScale;
		private final float clearanceM;
		private final float lengthM;
		private final float widthM;
		private final int colorArgb;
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
		private float ageSeconds;
		private boolean resting;

		ShellCasing(
			double x, double y, double z,
			float vx, float vy, float vz,
			float ax, float ay, float az,
			float caliberMm,
			String casingModelId,
			float renderScale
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
			this.ax = ax;
			this.ay = ay;
			this.az = az;
			this.caliberMm = Float.isFinite(caliberMm) && caliberMm > 0.0f ? caliberMm : 12.7f;
			boolean isRifle545 = CASING_545_STEEL.equals(casingModelId)
				|| (casingModelId == null && this.caliberMm > 0.0f && this.caliberMm <= 5.50f);
			boolean isRifle556 = CASING_556_BRASS.equals(casingModelId)
				|| (casingModelId == null && this.caliberMm > 5.50f && this.caliberMm <= 6.5f);
			if (isRifle545) {
				this.casingModelId = CASING_545_STEEL;
				this.renderScale = 1.0f;
				this.widthM = RIFLE_CASING_WIDTH_M;
				this.lengthM = RIFLE_CASING_LENGTH_M;
				this.colorArgb = 0xFF5A6254;
			} else if (isRifle556) {
				this.casingModelId = CASING_556_BRASS;
				this.renderScale = 1.0f;
				this.widthM = RIFLE_CASING_WIDTH_M;
				this.lengthM = RIFLE_CASING_LENGTH_M;
				this.colorArgb = 0xFFD4AE4E;
			} else {
				this.casingModelId = OrdnanceAssetRegistry.resolveCasingModelId(casingModelId, null, this.caliberMm);
				this.renderScale = OrdnanceAssetRegistry.resolveCasingRenderScale(renderScale, this.caliberMm);
				boolean isBrass152 = "casing_152_brass".equals(this.casingModelId) || this.caliberMm >= 145.0f;
				boolean largeStub = !isBrass152 && this.caliberMm >= 40.0f;
				if (isBrass152) {
					float ratio = this.caliberMm < 120.0f ? 0.74f : 1.0f;
					this.widthM = BRASS_152_WIDTH_M * ratio;
					this.lengthM = BRASS_152_LENGTH_M * ratio;
					this.colorArgb = 0xFFD2AA4E;
				} else if (largeStub) {
					// Readable 120mm combustible-case steel/brass stub.
					this.widthM = LARGE_STUB_WIDTH_M;
					this.lengthM = LARGE_STUB_LENGTH_M;
					this.colorArgb = 0xFFC8A658;
				} else {
					// Small-caliber bottleneck brass cartridge.
					this.widthM = SMALL_CARTRIDGE_WIDTH_M;
					this.lengthM = SMALL_CARTRIDGE_LENGTH_M;
					this.colorArgb = 0xFFDDB652;
				}
			}
			this.clearanceM = this.widthM * 0.5f;
			this.rotation = new Quaternionf().rotationYXZ(ax * 0.1f, ay * 0.1f, az * 0.1f).normalize();
			this.prevRotation = new Quaternionf(this.rotation);
		}

		public float caliberMm() {
			return caliberMm;
		}

		public String casingModelId() {
			return casingModelId;
		}

		public float renderScale() {
			return renderScale;
		}

		public float lengthM() {
			return lengthM;
		}

		public float widthM() {
			return widthM;
		}

		public int colorArgb() {
			return colorArgb;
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

		public float vx() {
			return vx;
		}

		public float vy() {
			return vy;
		}

		public float vz() {
			return vz;
		}

		public Quaternionf prevRotation() {
			return new Quaternionf(prevRotation);
		}

		public Quaternionf rotation() {
			return new Quaternionf(rotation);
		}

		public float ageSeconds() {
			return ageSeconds;
		}

		public boolean resting() {
			return resting;
		}
	}

	private final ArrayDeque<ShellCasing> casings = new ArrayDeque<>(MAX_CASINGS);
	private final List<CasingBounce> pendingBounces = new ArrayList<>(MAX_PENDING_BOUNCES);
	private int spawnCounter;

	public void spawn(double x, double y, double z, float vx, float vy, float vz, float caliberMm) {
		spawn(x, y, z, vx, vy, vz, caliberMm, null, 1.0f);
	}

	public void spawn(
		double x, double y, double z,
		float vx, float vy, float vz,
		float caliberMm,
		String casingModelId,
		float renderScale
	) {
		while (casings.size() >= MAX_CASINGS) {
			casings.pollFirst();
		}
		int seed = ++spawnCounter;
		float ax = ((seed * 73 % 29) - 14) * 0.85f;
		float ay = ((seed * 41 % 23) - 11) * 0.75f;
		float az = ((seed * 97 % 31) - 15) * 0.90f;
		casings.addLast(new ShellCasing(x, y, z, vx, vy, vz, ax, ay, az, caliberMm, casingModelId, renderScale));
	}

	public void spawnRifleCasing(
		double x, double y, double z,
		float fwdX, float fwdY, float fwdZ,
		boolean isM4A1
	) {
		spawnRifleCasing(x, y, z, fwdX, fwdY, fwdZ, 0.0f, 0.0f, 0.0f, isM4A1);
	}

	/**
	 * Spawns an authentic small-arms rifle casing ({@code casing_545_steel} for AK-12 ejected forward-right
	 * at ~2:30 o'clock; {@code casing_556_brass} for M4A1 ejected right-forward at ~3:30 o'clock so brass
	 * arcs visibly across the right periphery instead of vanishing behind the camera) inheriting shooter velocity.
	 */
	public void spawnRifleCasing(
		double x, double y, double z,
		float fwdX, float fwdY, float fwdZ,
		float shooterVx, float shooterVy, float shooterVz,
		boolean isM4A1
	) {
		while (casings.size() >= MAX_CASINGS) {
			casings.pollFirst();
		}
		float fLen = (float) Math.sqrt(fwdX * fwdX + fwdY * fwdY + fwdZ * fwdZ);
		float fx = fLen > 1e-5f ? fwdX / fLen : 0.0f;
		float fy = fLen > 1e-5f ? fwdY / fLen : 0.0f;
		float fz = fLen > 1e-5f ? fwdZ / fLen : -1.0f;
		// Right vector = normalize(forward x worldUp)
		float rx = -fz;
		float ry = 0.0f;
		float rz = fx;
		float rLen = (float) Math.sqrt(rx * rx + rz * rz);
		if (rLen > 1e-5f) {
			rx /= rLen;
			rz /= rLen;
		} else {
			rx = 1.0f;
			rz = 0.0f;
		}
		// Up vector = right x forward
		float ux = ry * fz - rz * fy;
		float uy = rz * fx - rx * fz;
		float uz = rx * fy - ry * fx;

		int seed = ++spawnCounter;
		float j0 = ((seed * 37 % 19) - 9) * 0.042f;
		float j1 = ((seed * 53 % 17) - 8) * 0.045f;
		float j2 = ((seed * 67 % 23) - 11) * 0.038f;

		float localR = (isM4A1 ? 1.90f : 2.05f) + j0;
		float localU = (isM4A1 ? 1.25f : 1.32f) + j1;
		float localF = (isM4A1 ? 0.30f : 0.95f) + j2;

		float svx = Float.isFinite(shooterVx) ? shooterVx : 0.0f;
		float svy = Float.isFinite(shooterVy) ? shooterVy : 0.0f;
		float svz = Float.isFinite(shooterVz) ? shooterVz : 0.0f;

		float vx = svx + rx * localR + ux * localU + fx * localF;
		float vy = svy + ry * localR + uy * localU + fy * localF;
		float vz = svz + rz * localR + uz * localU + fz * localF;

		// Brisk realistic 18-38 rad/s rifle ejection tumble spin
		float ax = ((seed & 1) == 0 ? 1.0f : -1.0f) * (18.0f + (seed * 29 % 20));
		float ay = ((seed & 2) == 0 ? 1.0f : -1.0f) * (16.0f + (seed * 41 % 18));
		float az = ((seed & 4) == 0 ? 1.0f : -1.0f) * (20.0f + (seed * 59 % 18));

		float caliber = isM4A1 ? 5.56f : 5.45f;
		String modelId = isM4A1 ? CASING_556_BRASS : CASING_545_STEEL;
		casings.addLast(new ShellCasing(x, y, z, vx, vy, vz, ax, ay, az, caliber, modelId, 1.0f));
	}

	public void step(float dt, SolidBlockQuery world) {
		step(dt, world, List.of());
	}

	public void step(float dt, SolidBlockQuery world, List<WorldObb> solidColliders) {
		Objects.requireNonNull(world, "world");
		if (!Float.isFinite(dt) || dt <= 0.0f || casings.isEmpty()) {
			return;
		}
		List<WorldObb> colliders = solidColliders != null ? solidColliders : List.of();

		Iterator<ShellCasing> it = casings.iterator();
		while (it.hasNext()) {
			ShellCasing c = it.next();
			c.ageSeconds += dt;
			if (c.ageSeconds >= LIFETIME_S) {
				it.remove();
				continue;
			}
			c.prevX = c.x;
			c.prevY = c.y;
			c.prevZ = c.z;
			c.prevRotation.set(c.rotation);

			if (c.resting) {
				boolean supportedByTerrain = world.surfaceHeightBelow(c.x, c.y + 0.15, c.z, 0.35).isPresent();
				boolean supportedByObb = !supportedByTerrain && isSupportedByAnyObb(c.x, c.y, c.z, c.clearanceM, colliders);
				boolean sweptByObb = !colliders.isEmpty() && isPenetratedByAnyObb(c.x, c.y, c.z, c.clearanceM, colliders);
				if ((!supportedByTerrain && !supportedByObb) || sweptByObb) {
					c.resting = false;
				} else {
					continue;
				}
			}

			c.vy -= GRAVITY_MPS2 * dt;
			float drag = Math.clamp(1.0f - AIR_DRAG_PER_S * dt, 0.0f, 1.0f);
			c.vx *= drag;
			c.vy *= drag;
			c.vz *= drag;
			c.x += (double) c.vx * (double) dt;
			c.y += (double) c.vy * (double) dt;
			c.z += (double) c.vz * (double) dt;

			integrateRotation(c.rotation, c.ax, c.ay, c.az, dt);

			double queryStart = Math.max(c.prevY, c.y) + 0.25;
			double queryDrop = Math.abs(c.prevY - c.y) + 1.5;
			OptionalDouble groundY = world.surfaceHeightBelow(c.x, queryStart, c.z, queryDrop);
			if (groundY.isPresent()) {
				double gy = groundY.getAsDouble();
				double minY = gy + c.clearanceM;
				if (c.y <= minY) {
					c.y = minY;
					if (c.vy < 0.0f) {
						float impactSpeed = Math.abs(c.vy);
						if (impactSpeed < BOUNCE_MIN_VEL_MPS) {
							c.vy = 0.0f;
						} else {
							if (pendingBounces.size() < MAX_PENDING_BOUNCES) {
								pendingBounces.add(new CasingBounce(c.x, c.y, c.z, c.caliberMm, impactSpeed));
							}
							c.vy = -c.vy * BOUNCE_RESTITUTION;
						}
					}
					applySurfaceFrictionAndRest(c, dt);
				}
			}

			int bx = (int) Math.floor(c.x);
			int by = (int) Math.floor(c.y + 0.05);
			int bz = (int) Math.floor(c.z);
			boolean aboveGround = groundY.isEmpty() || (double) by >= groundY.getAsDouble();
			if (aboveGround && world.isSolid(bx, by, bz)) {
				c.vx *= -WALL_BOUNCE_RESTITUTION;
				c.vz *= -WALL_BOUNCE_RESTITUTION;
				c.x = c.prevX + (double) c.vx * (double) dt;
				c.z = c.prevZ + (double) c.vz * (double) dt;
			}

			// Collide and bounce against own/all tank hulls, turrets, barrels, and ragdoll NPC/corpse limbs.
			if (!colliders.isEmpty()) {
				resolveObbCollisions(c, colliders, dt);
			}
		}
	}

	private void resolveObbCollisions(ShellCasing c, List<WorldObb> colliders, float dt) {
		float r = c.clearanceM;
		for (WorldObb obb : colliders) {
			double rx = c.x - obb.cx();
			double ry = c.y - obb.cy();
			double rz = c.z - obb.cz();
			double maxExtent = obb.hx() + obb.hy() + obb.hz() + r + 0.25;
			if (rx * rx + ry * ry + rz * rz > maxExtent * maxExtent) {
				continue;
			}

			var ax = obb.axisX();
			var ay = obb.axisY();
			var az = obb.axisZ();
			double lx = rx * ax.x + ry * ax.y + rz * ax.z;
			double ly = rx * ay.x + ry * ay.y + rz * ay.z;
			double lz = rx * az.x + ry * az.y + rz * az.z;

			double ex = obb.hx() + r;
			double ey = obb.hy() + r;
			double ez = obb.hz() + r;
			if (Math.abs(lx) >= ex || Math.abs(ly) >= ey || Math.abs(lz) >= ez) {
				continue;
			}

			double penX = ex - Math.abs(lx);
			double penY = ey - Math.abs(ly);
			double penZ = ez - Math.abs(lz);

			double nx;
			double ny;
			double nz;
			double push;
			if (penY <= penX && penY <= penZ) {
				double s = ly >= 0.0 ? 1.0 : -1.0;
				nx = ay.x * s;
				ny = ay.y * s;
				nz = ay.z * s;
				push = penY;
			} else if (penX <= penZ) {
				double s = lx >= 0.0 ? 1.0 : -1.0;
				nx = ax.x * s;
				ny = ax.y * s;
				nz = ax.z * s;
				push = penX;
			} else {
				double s = lz >= 0.0 ? 1.0 : -1.0;
				nx = az.x * s;
				ny = az.y * s;
				nz = az.z * s;
				push = penZ;
			}

			c.x += nx * (push + 0.004);
			c.y += ny * (push + 0.004);
			c.z += nz * (push + 0.004);

			double vn = c.vx * nx + c.vy * ny + c.vz * nz;
			if (vn < 0.0) {
				float impactSpeed = (float) (-vn);
				float restitution = ny > 0.55 ? BOUNCE_RESTITUTION : WALL_BOUNCE_RESTITUTION;
				if (impactSpeed < BOUNCE_MIN_VEL_MPS && ny > 0.55) {
					c.vx -= (float) (vn * nx);
					c.vy -= (float) (vn * ny);
					c.vz -= (float) (vn * nz);
				} else {
					if (pendingBounces.size() < MAX_PENDING_BOUNCES && impactSpeed >= BOUNCE_MIN_VEL_MPS) {
						pendingBounces.add(new CasingBounce(c.x, c.y, c.z, c.caliberMm, impactSpeed));
					}
					double impulse = -(1.0 + restitution) * vn;
					c.vx += (float) (impulse * nx);
					c.vy += (float) (impulse * ny);
					c.vz += (float) (impulse * nz);
					// Metallic ricochet tumble impulse.
					c.ax += (float) (nz * impactSpeed * 2.4);
					c.az -= (float) (nx * impactSpeed * 2.4);
				}
			}
			if (ny > 0.82) {
				applySurfaceFrictionAndRest(c, dt);
			}
		}
	}

	private static boolean isPenetratedByAnyObb(
		double x, double y, double z,
		float clearanceM,
		List<WorldObb> colliders
	) {
		for (WorldObb obb : colliders) {
			if (obb.containsPoint(x, y, z, clearanceM * 0.6f)) {
				return true;
			}
		}
		return false;
	}

	public boolean isEmpty() {
		return casings.isEmpty();
	}

	private static boolean isSupportedByAnyObb(
		double x, double y, double z,
		float clearanceM,
		List<WorldObb> colliders
	) {
		double probeY = y - clearanceM - 0.08;
		for (WorldObb obb : colliders) {
			if (obb.containsPoint(x, probeY, z, 0.06f)) {
				return true;
			}
		}
		return false;
	}

	private static void applySurfaceFrictionAndRest(ShellCasing c, float dt) {
		float friction = Math.clamp(1.0f - GROUND_FRICTION_PER_S * dt, 0.0f, 1.0f);
		c.vx *= friction;
		c.vz *= friction;
		float angDamp = Math.clamp(1.0f - ANGULAR_DAMPING_PER_S * dt, 0.0f, 1.0f);
		c.ax *= angDamp;
		c.ay *= angDamp;
		c.az *= angDamp;

		float linSq = c.vx * c.vx + c.vy * c.vy + c.vz * c.vz;
		float angSq = c.ax * c.ax + c.ay * c.ay + c.az * c.az;
		if (Math.abs(c.vy) < 0.05f && linSq < REST_LIN_SQ && angSq < REST_ANG_SQ) {
			c.vx = 0.0f;
			c.vy = 0.0f;
			c.vz = 0.0f;
			c.ax = 0.0f;
			c.ay = 0.0f;
			c.az = 0.0f;
			c.resting = true;
		}
	}

	public List<ShellCasing> active() {
		return List.copyOf(casings);
	}

	public List<CasingBounce> drainBounces() {
		if (pendingBounces.isEmpty()) {
			return List.of();
		}
		List<CasingBounce> copy = List.copyOf(pendingBounces);
		pendingBounces.clear();
		return copy;
	}

	public void clear() {
		casings.clear();
		pendingBounces.clear();
	}

	private static void integrateRotation(Quaternionf q, float ax, float ay, float az, float dt) {
		float wx = ax * dt;
		float wy = ay * dt;
		float wz = az * dt;
		float angle = (float) Math.sqrt(wx * wx + wy * wy + wz * wz);
		if (angle > 1e-6f) {
			float inv = 1.0f / angle;
			Quaternionf delta = new Quaternionf().fromAxisAngleRad(wx * inv, wy * inv, wz * inv, angle);
			delta.mul(q, q).normalize();
		}
	}

	private static float finiteOrZero(float v) {
		return Float.isFinite(v) ? v : 0.0f;
	}
}

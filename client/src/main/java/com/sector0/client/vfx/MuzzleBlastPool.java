package com.sector0.client.vfx;

import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.ProjectileImpact;
import com.sector0.client.protocol.Sector0Messages.ProjectileSpawn;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import java.util.ArrayDeque;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.OptionalDouble;
import org.joml.Vector3f;

/**
 * Client-side pool of procedural 3D GPU VFX: oriented additive muzzle blast cones,
 * expanding ground blast shockwave rings, gravity-affected molten impact spark streaks,
 * vertical blowout ammunition flame jets, and brief forward-only instant-impact tracers.
 */
public final class MuzzleBlastPool {
	public static final int MAX_MUZZLE_FLASHES = 64;
	public static final int MAX_SHOCKWAVES = 32;
	public static final int MAX_SPARKS = 256;
	public static final int MAX_INSTANT_TRACERS = 64;
	public static final float CANNON_FLASH_LIFETIME_S = 0.095f;
	public static final float MG_FLASH_LIFETIME_S = 0.055f;
	public static final float SHOCKWAVE_LIFETIME_S = 0.48f;
	public static final float INSTANT_TRACER_LIFETIME_S = 0.11f;

	private static final int MAX_TRACKED_SHOT_ORIGINS = 256;
	private static final float SHOT_ORIGIN_TTL_S = 0.45f;
	private static final float GROUND_SHOCKWAVE_MAX_HEIGHT_M = 4.0f;
	private static final float SPARK_GRAVITY_MPS2 = 14.0f;
	private static final float SPARK_DRAG_PER_S = 1.55f;
	private static final float BLOWOUT_JET_REFRESH_S = 0.14f;

	public static final class MuzzleFlash {
		private final double x;
		private final double y;
		private final double z;
		private final float dirX;
		private final float dirY;
		private final float dirZ;
		private final float lengthM;
		private final float radiusM;
		private final float sideFinRadiusM;
		private final boolean mainCannon;
		private final float lifetimeS;
		private float ageS;

		MuzzleFlash(
			double x, double y, double z,
			float dirX, float dirY, float dirZ,
			float lengthM, float radiusM, float sideFinRadiusM,
			boolean mainCannon, float lifetimeS
		) {
			this.x = x;
			this.y = y;
			this.z = z;
			this.dirX = dirX;
			this.dirY = dirY;
			this.dirZ = dirZ;
			this.lengthM = lengthM;
			this.radiusM = radiusM;
			this.sideFinRadiusM = sideFinRadiusM;
			this.mainCannon = mainCannon;
			this.lifetimeS = lifetimeS;
		}

		public double x() { return x; }
		public double y() { return y; }
		public double z() { return z; }
		public float dirX() { return dirX; }
		public float dirY() { return dirY; }
		public float dirZ() { return dirZ; }
		public float lengthM() { return lengthM; }
		public float radiusM() { return radiusM; }
		public float sideFinRadiusM() { return sideFinRadiusM; }
		public boolean mainCannon() { return mainCannon; }
		public float ageS() { return ageS; }
		public float lifetimeS() { return lifetimeS; }
	}

	public static final class ShockwaveRing {
		private final double x;
		private final double y;
		private final double z;
		private final float startRadiusM;
		private final float endRadiusM;
		private final float lifetimeS;
		private final int baseRgb;
		private float ageS;

		ShockwaveRing(
			double x, double y, double z,
			float startRadiusM, float endRadiusM,
			float lifetimeS, int baseRgb
		) {
			this.x = x;
			this.y = y;
			this.z = z;
			this.startRadiusM = startRadiusM;
			this.endRadiusM = endRadiusM;
			this.lifetimeS = lifetimeS;
			this.baseRgb = baseRgb & 0x00FFFFFF;
		}

		public double x() { return x; }
		public double y() { return y; }
		public double z() { return z; }
		public float startRadiusM() { return startRadiusM; }
		public float endRadiusM() { return endRadiusM; }
		public float ageS() { return ageS; }
		public float lifetimeS() { return lifetimeS; }
		public int baseRgb() { return baseRgb; }
	}

	public static final class SparkStreak {
		private double prevX;
		private double prevY;
		private double prevZ;
		private double x;
		private double y;
		private double z;
		private float vx;
		private float vy;
		private float vz;
		private final float lifetimeS;
		private final int coreRgb;
		private float ageS;

		SparkStreak(
			double x, double y, double z,
			float vx, float vy, float vz,
			float lifetimeS, int coreRgb
		) {
			this.prevX = x;
			this.prevY = y;
			this.prevZ = z;
			this.x = x;
			this.y = y;
			this.z = z;
			this.vx = vx;
			this.vy = vy;
			this.vz = vz;
			this.lifetimeS = lifetimeS;
			this.coreRgb = coreRgb & 0x00FFFFFF;
		}

		public double prevX() { return prevX; }
		public double prevY() { return prevY; }
		public double prevZ() { return prevZ; }
		public double x() { return x; }
		public double y() { return y; }
		public double z() { return z; }
		public float vx() { return vx; }
		public float vy() { return vy; }
		public float vz() { return vz; }
		public float ageS() { return ageS; }
		public float lifetimeS() { return lifetimeS; }
		public int coreRgb() { return coreRgb; }
	}

	public static final class BlowoutJet {
		private final int vehicleId;
		private double x;
		private double y;
		private double z;
		private final float heightM;
		private final float radiusM;
		private float remainingS;

		BlowoutJet(int vehicleId, double x, double y, double z, float heightM, float radiusM, float remainingS) {
			this.vehicleId = vehicleId;
			this.x = x;
			this.y = y;
			this.z = z;
			this.heightM = heightM;
			this.radiusM = radiusM;
			this.remainingS = remainingS;
		}

		public int vehicleId() { return vehicleId; }
		public double x() { return x; }
		public double y() { return y; }
		public double z() { return z; }
		public float heightM() { return heightM; }
		public float radiusM() { return radiusM; }
		public float remainingS() { return remainingS; }
	}

	public static final class InstantTracer {
		private final double originX;
		private final double originY;
		private final double originZ;
		private final double endX;
		private final double endY;
		private final double endZ;
		private final float caliberMm;
		private final String shellId;
		private final float lifetimeS;
		private float ageS;

		InstantTracer(
			double originX, double originY, double originZ,
			double endX, double endY, double endZ,
			float caliberMm, String shellId, float lifetimeS
		) {
			this.originX = originX;
			this.originY = originY;
			this.originZ = originZ;
			this.endX = endX;
			this.endY = endY;
			this.endZ = endZ;
			this.caliberMm = caliberMm;
			this.shellId = shellId;
			this.lifetimeS = lifetimeS;
		}

		public double originX() { return originX; }
		public double originY() { return originY; }
		public double originZ() { return originZ; }
		public double endX() { return endX; }
		public double endY() { return endY; }
		public double endZ() { return endZ; }
		public float caliberMm() { return caliberMm; }
		public String shellId() { return shellId; }
		public float ageS() { return ageS; }
		public float lifetimeS() { return lifetimeS; }
	}

	private static final class TrackedShot {
		final double ox;
		final double oy;
		final double oz;
		final float caliberMm;
		final String shellId;
		float ageS;

		TrackedShot(double ox, double oy, double oz, float caliberMm, String shellId) {
			this.ox = ox;
			this.oy = oy;
			this.oz = oz;
			this.caliberMm = caliberMm;
			this.shellId = shellId;
		}
	}

	private final ArrayDeque<MuzzleFlash> muzzleFlashes = new ArrayDeque<>(MAX_MUZZLE_FLASHES);
	private final ArrayDeque<ShockwaveRing> shockwaveRings = new ArrayDeque<>(MAX_SHOCKWAVES);
	private final ArrayDeque<SparkStreak> sparkStreaks = new ArrayDeque<>(MAX_SPARKS);
	private final Map<Integer, BlowoutJet> blowoutJets = new LinkedHashMap<>();
	private final ArrayDeque<InstantTracer> instantTracers = new ArrayDeque<>(MAX_INSTANT_TRACERS);
	private final Map<Integer, TrackedShot> recentShotOrigins = new LinkedHashMap<>();
	private int rngCounter;

	public void onProjectileSpawn(ProjectileSpawn shot, SolidBlockQuery ground) {
		Objects.requireNonNull(shot, "shot");
		double[] origin = shot.origin();
		float[] vel = shot.velocity();
		recordShotOrigin(shot.projectileId(), origin[0], origin[1], origin[2], shot.caliberMm(), shot.shellId());
		spawnMuzzleFlash(origin[0], origin[1], origin[2], vel[0], vel[1], vel[2], shot.caliberMm(), ground);
	}

	public void recordShotOrigin(int projectileId, double ox, double oy, double oz, float caliberMm, String shellId) {
		if (recentShotOrigins.size() >= MAX_TRACKED_SHOT_ORIGINS && !recentShotOrigins.containsKey(projectileId)) {
			Iterator<Integer> it = recentShotOrigins.keySet().iterator();
			if (it.hasNext()) {
				it.next();
				it.remove();
			}
		}
		recentShotOrigins.put(projectileId, new TrackedShot(ox, oy, oz, caliberMm, shellId == null ? "" : shellId));
	}

	public void spawnMuzzleFlash(
		double ox, double oy, double oz,
		float vx, float vy, float vz,
		float caliberMm,
		SolidBlockQuery ground
	) {
		if (!Double.isFinite(ox) || !Double.isFinite(oy) || !Double.isFinite(oz)) {
			return;
		}
		Vector3f dir = new Vector3f(finiteOrZero(vx), finiteOrZero(vy), finiteOrZero(vz));
		if (dir.lengthSquared() < 1e-6f) {
			dir.set(0.0f, 0.0f, -1.0f);
		} else {
			dir.normalize();
		}
		boolean mainCannon = Float.isFinite(caliberMm) && caliberMm >= 40.0f;
		float lengthM = mainCannon ? 2.85f : 0.56f;
		float radiusM = mainCannon ? 0.82f : 0.22f;
		float sideFinM = mainCannon ? 1.55f : 0.30f;
		float lifetimeS = mainCannon ? CANNON_FLASH_LIFETIME_S : MG_FLASH_LIFETIME_S;

		pushBounded(muzzleFlashes, new MuzzleFlash(
			ox, oy, oz, dir.x, dir.y, dir.z, lengthM, radiusM, sideFinM, mainCannon, lifetimeS
		), MAX_MUZZLE_FLASHES);

		if (mainCannon && ground != null) {
			OptionalDouble groundY = ground.surfaceHeightBelow(ox, oy, oz, GROUND_SHOCKWAVE_MAX_HEIGHT_M);
			if (groundY.isPresent()) {
				double gy = groundY.getAsDouble() + 0.06;
				pushBounded(shockwaveRings, new ShockwaveRing(
					ox, gy, oz, 1.2f, 7.2f, SHOCKWAVE_LIFETIME_S, 0xFFE2B4
				), MAX_SHOCKWAVES);
			}
		}
	}

	public void onProjectileImpact(ProjectileImpact impact, SolidBlockQuery ground) {
		Objects.requireNonNull(impact, "impact");
		double[] pos = impact.pos();
		float[] n = impact.normal();

		TrackedShot origin = recentShotOrigins.remove(impact.projectileId());
		if (origin != null && origin.ageS <= SHOT_ORIGIN_TTL_S) {
			double dx = pos[0] - origin.ox;
			double dy = pos[1] - origin.oy;
			double dz = pos[2] - origin.oz;
			double distSq = dx * dx + dy * dy + dz * dz;
			if (distSq >= 0.25 * 0.25) {
				pushBounded(instantTracers, new InstantTracer(
					origin.ox, origin.oy, origin.oz,
					pos[0], pos[1], pos[2],
					origin.caliberMm, origin.shellId, INSTANT_TRACER_LIFETIME_S
				), MAX_INSTANT_TRACERS);
			}
		}

		spawnImpactSparks(pos[0], pos[1], pos[2], n[0], n[1], n[2], impact.kind());

		if (impact.kind() == ImpactKind.TERRAIN_BLAST
			|| impact.kind() == ImpactKind.BLOWOUT
			|| impact.kind() == ImpactKind.TURRET_TOSS) {
			double ry = pos[1] + 0.08;
			if (ground != null) {
				OptionalDouble gy = ground.surfaceHeightBelow(pos[0], pos[1] + 0.6, pos[2], 2.5);
				if (gy.isPresent()) {
					ry = gy.getAsDouble() + 0.08;
				}
			}
			float endR = impact.kind() == ImpactKind.TERRAIN_BLAST ? 5.6f : 7.5f;
			int rgb = impact.kind() == ImpactKind.TERRAIN_BLAST ? 0xFFC278 : 0xFF9642;
			pushBounded(shockwaveRings, new ShockwaveRing(
				pos[0], ry, pos[2], 0.6f, endR, 0.42f, rgb
			), MAX_SHOCKWAVES);
		}
	}

	public void spawnImpactSparks(
		double x, double y, double z,
		float nx, float ny, float nz,
		ImpactKind kind
	) {
		Vector3f normal = new Vector3f(finiteOrZero(nx), finiteOrZero(ny), finiteOrZero(nz));
		if (normal.lengthSquared() < 1e-6f) {
			normal.set(0.0f, 1.0f, 0.0f);
		} else {
			normal.normalize();
		}
		Vector3f refUp = Math.abs(normal.y) > 0.92f ? new Vector3f(1.0f, 0.0f, 0.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f tangentA = normal.cross(refUp, new Vector3f()).normalize();
		Vector3f tangentB = normal.cross(tangentA, new Vector3f()).normalize();

		int count = switch (kind) {
			case PENETRATION, BLOWOUT, TURRET_TOSS -> 22;
			case RICOCHET -> 18;
			case TERRAIN_BLAST -> 16;
			case NON_PENETRATION -> 12;
		};
		float minSpeed = kind == ImpactKind.RICOCHET ? 11.0f : 8.5f;
		float maxSpeed = kind == ImpactKind.RICOCHET ? 23.0f : 19.5f;
		float coneSpread = kind == ImpactKind.RICOCHET ? 0.95f : 0.72f;

		for (int i = 0; i < count; i++) {
			float u0 = nextUnitFloat();
			float u1 = nextUnitFloat();
			float u2 = nextUnitFloat();
			double phi = 2.0 * Math.PI * ((i + u0) / count);
			float spread = (0.22f + 0.78f * u1) * coneSpread;
			float c = (float) Math.cos(phi) * spread;
			float s = (float) Math.sin(phi) * spread;

			float dx = normal.x + tangentA.x * c + tangentB.x * s;
			float dy = normal.y + tangentA.y * c + tangentB.y * s + 0.18f;
			float dz = normal.z + tangentA.z * c + tangentB.z * s;
			float invLen = 1.0f / (float) Math.max(Math.sqrt(dx * dx + dy * dy + dz * dz), 1e-4);
			float speed = minSpeed + (maxSpeed - minSpeed) * u2;
			float life = 0.35f + 0.40f * nextUnitFloat();
			int rgb = (i % 3 == 0) ? 0xFFF2B8 : 0xFF8C24;

			pushBounded(sparkStreaks, new SparkStreak(
				x, y, z,
				dx * invLen * speed, dy * invLen * speed, dz * invLen * speed,
				life, rgb
			), MAX_SPARKS);
		}
	}

	public void refreshBlowoutJet(int vehicleId, double x, double y, double z) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)) {
			return;
		}
		BlowoutJet existing = blowoutJets.get(vehicleId);
		if (existing != null) {
			existing.x = x;
			existing.y = y;
			existing.z = z;
			existing.remainingS = BLOWOUT_JET_REFRESH_S;
		} else {
			blowoutJets.put(vehicleId, new BlowoutJet(vehicleId, x, y, z, 7.4f, 0.78f, BLOWOUT_JET_REFRESH_S));
		}
	}

	public void step(float dt) {
		if (!Float.isFinite(dt) || dt <= 0.0f) {
			return;
		}

		Iterator<MuzzleFlash> flashIt = muzzleFlashes.iterator();
		while (flashIt.hasNext()) {
			MuzzleFlash f = flashIt.next();
			f.ageS += dt;
			if (f.ageS >= f.lifetimeS) {
				flashIt.remove();
			}
		}

		Iterator<ShockwaveRing> ringIt = shockwaveRings.iterator();
		while (ringIt.hasNext()) {
			ShockwaveRing r = ringIt.next();
			r.ageS += dt;
			if (r.ageS >= r.lifetimeS) {
				ringIt.remove();
			}
		}

		float sparkDrag = Math.clamp(1.0f - SPARK_DRAG_PER_S * dt, 0.0f, 1.0f);
		Iterator<SparkStreak> sparkIt = sparkStreaks.iterator();
		while (sparkIt.hasNext()) {
			SparkStreak s = sparkIt.next();
			s.ageS += dt;
			if (s.ageS >= s.lifetimeS) {
				sparkIt.remove();
				continue;
			}
			s.prevX = s.x;
			s.prevY = s.y;
			s.prevZ = s.z;
			s.vy -= SPARK_GRAVITY_MPS2 * dt;
			s.vx *= sparkDrag;
			s.vy *= sparkDrag;
			s.vz *= sparkDrag;
			s.x += (double) s.vx * (double) dt;
			s.y += (double) s.vy * (double) dt;
			s.z += (double) s.vz * (double) dt;
		}

		Iterator<BlowoutJet> jetIt = blowoutJets.values().iterator();
		while (jetIt.hasNext()) {
			BlowoutJet j = jetIt.next();
			j.remainingS -= dt;
			if (j.remainingS <= 0.0f) {
				jetIt.remove();
			}
		}

		Iterator<InstantTracer> tracerIt = instantTracers.iterator();
		while (tracerIt.hasNext()) {
			InstantTracer t = tracerIt.next();
			t.ageS += dt;
			if (t.ageS >= t.lifetimeS) {
				tracerIt.remove();
			}
		}

		Iterator<TrackedShot> originIt = recentShotOrigins.values().iterator();
		while (originIt.hasNext()) {
			TrackedShot ts = originIt.next();
			ts.ageS += dt;
			if (ts.ageS >= SHOT_ORIGIN_TTL_S) {
				originIt.remove();
			}
		}
	}

	public boolean isEmpty() {
		return muzzleFlashes.isEmpty()
			&& shockwaveRings.isEmpty()
			&& sparkStreaks.isEmpty()
			&& blowoutJets.isEmpty()
			&& instantTracers.isEmpty();
	}

	public List<MuzzleFlash> muzzleFlashes() {
		return List.copyOf(muzzleFlashes);
	}

	public List<ShockwaveRing> shockwaveRings() {
		return List.copyOf(shockwaveRings);
	}

	public List<SparkStreak> sparkStreaks() {
		return List.copyOf(sparkStreaks);
	}

	public List<BlowoutJet> blowoutJets() {
		return List.copyOf(blowoutJets.values());
	}

	public List<InstantTracer> instantTracers() {
		return List.copyOf(instantTracers);
	}

	public void clear() {
		muzzleFlashes.clear();
		shockwaveRings.clear();
		sparkStreaks.clear();
		blowoutJets.clear();
		instantTracers.clear();
		recentShotOrigins.clear();
	}

	private float nextUnitFloat() {
		int h = (++rngCounter) * 747796405 + 289133645;
		h = ((h >>> ((h >>> 28) + 4)) ^ h) * 277803737;
		h = h ^ (h >>> 22);
		return (h & 0xFFFF) / 65535.0f;
	}

	private static <T> void pushBounded(ArrayDeque<T> deque, T item, int max) {
		while (deque.size() >= max) {
			deque.pollFirst();
		}
		deque.addLast(item);
	}

	private static float finiteOrZero(float v) {
		return Float.isFinite(v) ? v : 0.0f;
	}
}

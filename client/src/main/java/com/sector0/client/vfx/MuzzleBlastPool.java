package com.sector0.client.vfx;

import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.ProjectileImpact;
import com.sector0.client.protocol.Sector0Messages.ProjectileSpawn;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import java.util.ArrayDeque;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
import java.util.OptionalDouble;
import org.joml.Vector3f;

/**
 * Client-side pool of procedural 3D GPU VFX: oriented additive muzzle blast cones,
 * expanding ground blast shockwave rings, gravity-affected molten impact spark streaks,
 * vertical blowout ammunition flame jets, brief forward-only instant-impact tracers,
 * free-oriented fading track treads, custom volumetric smoke/fire/dust billboards, and 3D tumbling dirt clods.
 */
public final class MuzzleBlastPool {
	public static final int MAX_MUZZLE_FLASHES = 128;
	public static final int MAX_SHOCKWAVES = 64;
	public static final int MAX_SPARKS = 640;
	public static final int MAX_INSTANT_TRACERS = 64;
	public static final int MAX_TRACK_MARKS = 480;
	public static final int MAX_BLOOD_DECALS = 320;
	public static final int MAX_BILLBOARDS = 1400;
	public static final int MAX_DIRT_CLODS = 480;
	public static final float CANNON_FLASH_LIFETIME_S = 0.13f;
	public static final float MG_FLASH_LIFETIME_S = 0.08f;
	public static final float SHOCKWAVE_LIFETIME_S = 0.48f;

	public enum SpriteKind {
		SMOKE,
		EJECTA_CLUMP,
		FIRE,
		FLASH,
		SHOCKWAVE,
		SHOCK_DOME,
		EJECTA_PLUME,
		WISP
	}
	public static final float INSTANT_TRACER_LIFETIME_S = 0.14f;
	public static final float CANNON_INSTANT_TRACER_LIFETIME_S = 0.24f;
	public static final float TRACK_MARK_LIFETIME_S = 30.0f;
	public static final float TRACK_MARK_FADE_S = 8.0f;
	public static final float BLOOD_DECAL_LIFETIME_S = 60.0f;
	public static final float BLOOD_DECAL_FADE_S = 10.0f;

	private static final int MAX_TRACKED_SHOT_ORIGINS = 256;
	private static final float SHOT_ORIGIN_TTL_S = 0.45f;
	private static final float SPARK_GRAVITY_MPS2 = 14.0f;
	private static final float SPARK_DRAG_PER_S = 1.55f;
	private static final float CLOD_GRAVITY_MPS2 = 15.2f;
	private static final float CLOD_DRAG_PER_S = 0.55f;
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
		private final float rollRad;
		private final float lifetimeS;
		private float ageS;

		MuzzleFlash(
			double x, double y, double z,
			float dirX, float dirY, float dirZ,
			float lengthM, float radiusM, float sideFinRadiusM,
			boolean mainCannon, float rollRad, float lifetimeS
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
			this.rollRad = rollRad;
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
		public float rollRad() { return rollRad; }
		public float ageS() { return ageS; }
		public float lifetimeS() { return lifetimeS; }
	}

	public static final class ShockwaveRing {
		private final double x;
		private final double y;
		private final double z;
		private final float nx;
		private final float ny;
		private final float nz;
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
			this(x, y, z, 0.0f, 1.0f, 0.0f, startRadiusM, endRadiusM, lifetimeS, baseRgb);
		}

		ShockwaveRing(
			double x, double y, double z,
			float nx, float ny, float nz,
			float startRadiusM, float endRadiusM,
			float lifetimeS, int baseRgb
		) {
			this.x = x;
			this.y = y;
			this.z = z;
			float nLen = (float) Math.sqrt(nx * nx + ny * ny + nz * nz);
			if (Float.isFinite(nLen) && nLen > 1e-5f) {
				this.nx = nx / nLen;
				this.ny = ny / nLen;
				this.nz = nz / nLen;
			} else {
				this.nx = 0.0f;
				this.ny = 1.0f;
				this.nz = 0.0f;
			}
			this.startRadiusM = startRadiusM;
			this.endRadiusM = endRadiusM;
			this.lifetimeS = lifetimeS;
			this.baseRgb = baseRgb & 0x00FFFFFF;
		}

		public double x() { return x; }
		public double y() { return y; }
		public double z() { return z; }
		public float nx() { return nx; }
		public float ny() { return ny; }
		public float nz() { return nz; }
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

	public static final class TrackMark {
		private final double x;
		private final double y;
		private final double z;
		private final float yawRad;
		private final float widthM;
		private final float lengthM;
		private final int tintRgb;
		private final float maxAlpha;
		private final float lifetimeS;
		private float ageS;

		TrackMark(
			double x, double y, double z,
			float yawRad, float widthM, float lengthM,
			int tintRgb, float maxAlpha, float lifetimeS
		) {
			this.x = x;
			this.y = y;
			this.z = z;
			this.yawRad = yawRad;
			this.widthM = widthM;
			this.lengthM = lengthM;
			this.tintRgb = tintRgb & 0x00FFFFFF;
			this.maxAlpha = Math.clamp(maxAlpha, 0.0f, 1.0f);
			this.lifetimeS = Math.max(0.5f, lifetimeS);
		}

		public double x() { return x; }
		public double y() { return y; }
		public double z() { return z; }
		public float yawRad() { return yawRad; }
		public float widthM() { return widthM; }
		public float lengthM() { return lengthM; }
		public int tintRgb() { return tintRgb; }
		public float maxAlpha() { return maxAlpha; }
		public float lifetimeS() { return lifetimeS; }
		public float ageS() { return ageS; }

		public float currentAlpha(float partialTick) {
			float rem = lifetimeS - (ageS + partialTick * 0.05f);
			if (rem <= 0.0f) {
				return 0.0f;
			}
			float fadeSpan = Math.min(TRACK_MARK_FADE_S, lifetimeS * 0.5f);
			if (rem >= fadeSpan) {
				return maxAlpha;
			}
			float t = Math.clamp(rem / Math.max(fadeSpan, 0.05f), 0.0f, 1.0f);
			return maxAlpha * t * t * (3.0f - 2.0f * t);
		}
	}

	public static final class BloodDecal {
		private final double x;
		private final double y;
		private final double z;
		private final float yawRad;
		private final float startRadiusX;
		private final float maxRadiusX;
		private final float startRadiusZ;
		private final float maxRadiusZ;
		private final float growDurationS;
		private final int tintRgb;
		private final float maxAlpha;
		private final float lifetimeS;
		private float ageS;

		BloodDecal(
			double x, double y, double z,
			float yawRad,
			float startRadiusX, float maxRadiusX,
			float startRadiusZ, float maxRadiusZ,
			float growDurationS,
			int tintRgb,
			float maxAlpha,
			float lifetimeS
		) {
			this.x = x;
			this.y = y;
			this.z = z;
			this.yawRad = yawRad;
			this.startRadiusX = Math.max(0.06f, startRadiusX);
			this.maxRadiusX = Math.max(this.startRadiusX, maxRadiusX);
			this.startRadiusZ = Math.max(0.06f, startRadiusZ);
			this.maxRadiusZ = Math.max(this.startRadiusZ, maxRadiusZ);
			this.growDurationS = Math.max(0.0f, growDurationS);
			this.tintRgb = tintRgb & 0x00FFFFFF;
			this.maxAlpha = Math.clamp(maxAlpha, 0.0f, 1.0f);
			this.lifetimeS = Math.max(1.0f, lifetimeS);
		}

		public double x() { return x; }
		public double y() { return y; }
		public double z() { return z; }
		public float yawRad() { return yawRad; }
		public float startRadiusX() { return startRadiusX; }
		public float maxRadiusX() { return maxRadiusX; }
		public float startRadiusZ() { return startRadiusZ; }
		public float maxRadiusZ() { return maxRadiusZ; }
		public float growDurationS() { return growDurationS; }
		public int tintRgb() { return tintRgb; }
		public float maxAlpha() { return maxAlpha; }
		public float lifetimeS() { return lifetimeS; }
		public float ageS() { return ageS; }

		public float currentRadiusX(float partialTick) {
			return lerpGrowth(startRadiusX, maxRadiusX, partialTick);
		}

		public float currentRadiusZ(float partialTick) {
			return lerpGrowth(startRadiusZ, maxRadiusZ, partialTick);
		}

		private float lerpGrowth(float start, float max, float partialTick) {
			if (growDurationS <= 1e-4f || max <= start) {
				return max;
			}
			float g = Math.clamp((ageS + partialTick * 0.05f) / growDurationS, 0.0f, 1.0f);
			float ease = 1.0f - (1.0f - g) * (1.0f - g);
			return start + (max - start) * ease;
		}

		public float currentAlpha(float partialTick) {
			float rem = lifetimeS - (ageS + partialTick * 0.05f);
			if (rem <= 0.0f) {
				return 0.0f;
			}
			float fadeSpan = Math.min(BLOOD_DECAL_FADE_S, lifetimeS * 0.5f);
			if (rem >= fadeSpan) {
				return maxAlpha;
			}
			float t = Math.clamp(rem / Math.max(fadeSpan, 0.05f), 0.0f, 1.0f);
			return maxAlpha * t * t * (3.0f - 2.0f * t);
		}
	}

	public static final class CustomBillboard {
		private double prevX;
		private double prevY;
		private double prevZ;
		private double x;
		private double y;
		private double z;
		private float vx;
		private float vy;
		private float vz;
		private final float dragPerS;
		private final float buoyancyMps2;
		private final float startRadiusM;
		private final float endRadiusM;
		private float prevSpinRad;
		private float spinRad;
		private final float spinRateRadPerS;
		private final int startRgb;
		private final int endRgb;
		private final float maxAlpha;
		private final boolean additive;
		private final boolean hotThermal;
		private final SpriteKind spriteKind;
		private final float lifetimeS;
		private float ageS;

		CustomBillboard(
			double x, double y, double z,
			float vx, float vy, float vz,
			float dragPerS, float buoyancyMps2,
			float startRadiusM, float endRadiusM,
			float initialSpinRad, float spinRateRadPerS,
			int startRgb, int endRgb,
			float maxAlpha, boolean additive, boolean hotThermal,
			SpriteKind spriteKind,
			float lifetimeS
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
			this.dragPerS = Math.max(0.0f, dragPerS);
			this.buoyancyMps2 = buoyancyMps2;
			this.startRadiusM = Math.max(0.03f, startRadiusM);
			this.endRadiusM = Math.max(0.03f, endRadiusM);
			this.prevSpinRad = initialSpinRad;
			this.spinRad = initialSpinRad;
			this.spinRateRadPerS = spinRateRadPerS;
			this.startRgb = startRgb & 0x00FFFFFF;
			this.endRgb = endRgb & 0x00FFFFFF;
			this.maxAlpha = Math.clamp(maxAlpha, 0.0f, 1.0f);
			this.additive = additive;
			this.hotThermal = hotThermal;
			this.spriteKind = spriteKind != null ? spriteKind : (additive ? SpriteKind.FIRE : SpriteKind.SMOKE);
			this.lifetimeS = Math.max(0.08f, lifetimeS);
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
		public float startRadiusM() { return startRadiusM; }
		public float endRadiusM() { return endRadiusM; }
		public float prevSpinRad() { return prevSpinRad; }
		public float spinRad() { return spinRad; }
		public int startRgb() { return startRgb; }
		public int endRgb() { return endRgb; }
		public float maxAlpha() { return maxAlpha; }
		public boolean additive() { return additive; }
		public boolean hotThermal() { return hotThermal; }
		public SpriteKind spriteKind() { return spriteKind; }
		public float lifetimeS() { return lifetimeS; }
		public float ageS() { return ageS; }
	}

	public static final class DirtClod {
		private double prevX;
		private double prevY;
		private double prevZ;
		private double x;
		private double y;
		private double z;
		private float vx;
		private float vy;
		private float vz;
		private double floorY;
		private final float sizeM;
		private float prevRotX;
		private float prevRotY;
		private float prevRotZ;
		private float rotX;
		private float rotY;
		private float rotZ;
		private float rotVelX;
		private float rotVelY;
		private float rotVelZ;
		private final int argb;
		private final float lifetimeS;
		private float ageS;

		DirtClod(
			double x, double y, double z,
			float vx, float vy, float vz,
			double floorY, float sizeM,
			float rotVelX, float rotVelY, float rotVelZ,
			int rgb, float lifetimeS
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
			this.floorY = floorY;
			this.sizeM = Math.clamp(sizeM, 0.03f, 0.16f);
			this.rotVelX = rotVelX;
			this.rotVelY = rotVelY;
			this.rotVelZ = rotVelZ;
			this.argb = 0xFF000000 | (rgb & 0x00FFFFFF);
			this.lifetimeS = Math.max(0.2f, lifetimeS);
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
		public float sizeM() { return sizeM; }
		public float prevRotX() { return prevRotX; }
		public float prevRotY() { return prevRotY; }
		public float prevRotZ() { return prevRotZ; }
		public float rotX() { return rotX; }
		public float rotY() { return rotY; }
		public float rotZ() { return rotZ; }
		public int argb() { return argb; }
		public float lifetimeS() { return lifetimeS; }
		public float ageS() { return ageS; }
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

	private static final class BloodyTrackState {
		final double crushX;
		final double crushZ;
		float remainM;
		boolean armed;

		BloodyTrackState(double crushX, double crushZ, float remainM, boolean armed) {
			this.crushX = crushX;
			this.crushZ = crushZ;
			this.remainM = remainM;
			this.armed = armed;
		}
	}

	private final ArrayDeque<MuzzleFlash> muzzleFlashes = new ArrayDeque<>(MAX_MUZZLE_FLASHES);
	private final ArrayDeque<ShockwaveRing> shockwaveRings = new ArrayDeque<>(MAX_SHOCKWAVES);
	private final ArrayDeque<SparkStreak> sparkStreaks = new ArrayDeque<>(MAX_SPARKS);
	private final Map<Integer, BlowoutJet> blowoutJets = new LinkedHashMap<>();
	private final ArrayDeque<InstantTracer> instantTracers = new ArrayDeque<>(MAX_INSTANT_TRACERS);
	private final ArrayDeque<TrackMark> trackMarks = new ArrayDeque<>(MAX_TRACK_MARKS);
	private final ArrayDeque<BloodDecal> bloodDecals = new ArrayDeque<>(MAX_BLOOD_DECALS);
	private final Map<Long, BloodyTrackState> bloodyTrackByKey = new LinkedHashMap<>();
	private final ArrayDeque<CustomBillboard> customBillboards = new ArrayDeque<>(MAX_BILLBOARDS);
	private final ArrayDeque<DirtClod> dirtClods = new ArrayDeque<>(MAX_DIRT_CLODS);
	private final Map<Integer, TrackedShot> recentShotOrigins = new LinkedHashMap<>();
	private int rngCounter;

	public static boolean isRocketShot(ProjectileSpawn shot) {
		if (shot == null) {
			return false;
		}
		if (Float.isFinite(shot.motorBurnS()) && shot.motorBurnS() > 0.0f) {
			return true;
		}
		String modelId = shot.projectileModelId();
		if (modelId != null && modelId.toLowerCase(Locale.ROOT).contains("rocket")) {
			return true;
		}
		String shellId = shot.shellId();
		if (shellId != null) {
			String lower = shellId.toLowerCase(Locale.ROOT);
			return lower.contains("rocket") || lower.contains("gmlrs")
				|| lower.contains("9m22") || lower.contains("m31");
		}
		return false;
	}

	public void onProjectileSpawn(ProjectileSpawn shot, SolidBlockQuery ground) {
		onProjectileSpawn(shot, ground, isRocketShot(shot));
	}

	public void onProjectileSpawn(ProjectileSpawn shot, SolidBlockQuery ground, boolean rocketLaunch) {
		Objects.requireNonNull(shot, "shot");
		double[] origin = shot.origin();
		float[] vel = shot.velocity();
		recordShotOrigin(shot.projectileId(), origin[0], origin[1], origin[2], shot.caliberMm(), shot.shellId());
		if (rocketLaunch) {
			spawnRocketTubeIgnition(origin[0], origin[1], origin[2], vel[0], vel[1], vel[2], shot.caliberMm());
		} else {
			spawnMuzzleFlash(origin[0], origin[1], origin[2], vel[0], vel[1], vel[2], shot.caliberMm(), ground);
		}
	}

	/**
	 * Spawns a compact, petal-free forward ignition cone at an MLRS tube mouth (replacing tank main-cannon blast).
	 */
	public void spawnRocketTubeIgnition(
		double ox, double oy, double oz,
		float vx, float vy, float vz,
		float caliberMm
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
		boolean heavyRocket = Float.isFinite(caliberMm) && caliberMm >= 200.0f;
		float lengthM = heavyRocket ? 0.92f : 0.65f;
		float radiusM = heavyRocket ? 0.26f : 0.19f;
		pushBounded(muzzleFlashes, new MuzzleFlash(
			ox, oy, oz, dir.x, dir.y, dir.z,
			lengthM, radiusM, 0.0f,
			false, nextUnitFloat() * (float) (Math.PI * 2.0), 0.075f
		), MAX_MUZZLE_FLASHES);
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
		float lengthM = mainCannon ? 3.25f : 0.62f;
		float radiusM = mainCannon ? 0.95f : 0.28f;
		float sideFinM = mainCannon ? 1.80f : 0.36f;
		float lifetimeS = mainCannon ? CANNON_FLASH_LIFETIME_S : MG_FLASH_LIFETIME_S;
		float rollRad = nextUnitFloat() * (float) (Math.PI * 2.0);

		pushBounded(muzzleFlashes, new MuzzleFlash(
			ox, oy, oz, dir.x, dir.y, dir.z, lengthM, radiusM, sideFinM, mainCannon, rollRad, lifetimeS
		), MAX_MUZZLE_FLASHES);

		if (mainCannon) {
			// Orient cannon blast pressure wave ring right at the muzzle tip perpendicular to the barrel axis
			// (never floating as an awkward yellow disc on the grass under the middle of the barrel).
			pushBounded(shockwaveRings, new ShockwaveRing(
				ox + dir.x * 0.65,
				oy + dir.y * 0.65,
				oz + dir.z * 0.65,
				dir.x, dir.y, dir.z,
				0.38f, 3.1f, 0.24f, 0xFFEED0
			), MAX_SHOCKWAVES);
		}
	}

	/**
	 * Spawns a narrow directional MLRS rear rocket exhaust cone (no sideways cannon petals or floating
	 * perpendicular shockwave ring): white-hot throat core, fast gray-brown smoke stream, sparks, and dirt clods.
	 */
	public void spawnBackblast(
		double ox, double oy, double oz,
		float dx, float dy, float dz,
		float lengthM,
		float halfAngleDeg,
		float intensity
	) {
		if (!Double.isFinite(ox) || !Double.isFinite(oy) || !Double.isFinite(oz)) {
			return;
		}
		Vector3f dir = new Vector3f(finiteOrZero(dx), finiteOrZero(dy), finiteOrZero(dz));
		if (dir.lengthSquared() < 1e-6f) {
			dir.set(0.0f, 0.0f, 1.0f);
		} else {
			dir.normalize();
		}
		float safeLen = Math.clamp(Float.isFinite(lengthM) ? lengthM : 12.0f, 2.0f, 32.0f);
		float safeHalfDeg = Math.clamp(Float.isFinite(halfAngleDeg) ? halfAngleDeg : 25.0f, 8.0f, 65.0f);
		float safeIntensity = Math.clamp(Float.isFinite(intensity) ? intensity : 1.0f, 0.25f, 2.5f);
		float jetHalfDeg = Math.clamp(safeHalfDeg * 0.55f, 7.0f, 16.0f);
		float tanJet = (float) Math.tan(Math.toRadians(jetHalfDeg));

		Vector3f refUp = Math.abs(dir.y) > 0.92f ? new Vector3f(1.0f, 0.0f, 0.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f tangentA = dir.cross(refUp, new Vector3f()).normalize();
		Vector3f tangentB = dir.cross(tangentA, new Vector3f()).normalize();

		// 1) Narrow directional rear exhaust flame cone (sideFinRadiusM=0, no cannon petals or shockwave ring).
		float flashLen = Math.clamp(safeLen * 0.22f, 2.8f, 4.5f);
		float flashRad = Math.clamp(0.32f + safeLen * 0.010f, 0.35f, 0.55f);
		pushBounded(muzzleFlashes, new MuzzleFlash(
			ox, oy, oz, dir.x, dir.y, dir.z,
			flashLen, flashRad, 0.0f,
			false, nextUnitFloat() * (float) (Math.PI * 2.0), 0.16f
		), MAX_MUZZLE_FLASHES);

		// 2) Tight incandescent throat/core flame billows streaming down the narrow exhaust cone.
		for (int i = 0; i < 5; i++) {
			float dist = 0.20f + i * (flashLen * 0.16f);
			float spd = (12.0f + i * 2.2f) * safeIntensity;
			float spreadA = (nextUnitFloat() - 0.5f) * 0.20f * tanJet;
			float spreadB = (nextUnitFloat() - 0.5f) * 0.20f * tanJet;
			float vx = (dir.x + tangentA.x * spreadA + tangentB.x * spreadB) * spd;
			float vy = (dir.y + tangentA.y * spreadA + tangentB.y * spreadB) * spd + 0.18f;
			float vz = (dir.z + tangentA.z * spreadA + tangentB.z * spreadB) * spd;
			spawnBillboard(
				ox + dir.x * dist, oy + dir.y * dist, oz + dir.z * dist,
				vx, vy, vz,
				3.8f, 0.35f,
				0.22f + i * 0.055f, 0.58f + i * 0.12f,
				(nextUnitFloat() - 0.5f) * 3.0f,
				(i < 2) ? 0xFFFCE0 : 0xFFA230, 0xE8420C,
				0.90f, true, true,
				(i == 0) ? SpriteKind.FLASH : SpriteKind.FIRE,
				0.12f + nextUnitFloat() * 0.09f
			);
		}

		// 3) High-velocity gray-brown backblast smoke stream tightly expanding rearward along dir.
		int smokeCount = Math.clamp(Math.round(14.0f * safeIntensity), 12, 24);
		for (int i = 0; i < smokeCount; i++) {
			float u = 0.04f + 0.34f * ((float) i / smokeCount) + nextUnitFloat() * 0.04f;
			double phi = 2.0 * Math.PI * ((i + nextUnitFloat()) / smokeCount);
			float radialFrac = (0.14f + 0.86f * nextUnitFloat()) * tanJet;
			float c = (float) Math.cos(phi) * radialFrac;
			float s = (float) Math.sin(phi) * radialFrac;
			float coneX = dir.x + tangentA.x * c + tangentB.x * s;
			float coneY = dir.y + tangentA.y * c + tangentB.y * s;
			float coneZ = dir.z + tangentA.z * c + tangentB.z * s;
			float invCone = 1.0f / (float) Math.max(Math.sqrt(coneX * coneX + coneY * coneY + coneZ * coneZ), 1e-4);
			float spd = (10.5f + nextUnitFloat() * 9.0f) * safeIntensity;
			double dist = u * safeLen;
			spawnBillboard(
				ox + dir.x * dist + (tangentA.x * c + tangentB.x * s) * (dist * 0.35),
				oy + dir.y * dist + (tangentA.y * c + tangentB.y * s) * (dist * 0.35),
				oz + dir.z * dist + (tangentA.z * c + tangentB.z * s) * (dist * 0.35),
				coneX * invCone * spd,
				coneY * invCone * spd + 0.32f,
				coneZ * invCone * spd,
				2.05f, 0.38f,
				0.26f + nextUnitFloat() * 0.14f,
				1.30f + nextUnitFloat() * 0.78f,
				(nextUnitFloat() - 0.5f) * 1.8f,
				(i % 3 == 0) ? 0xC6BCAE : 0xA69D90, 0x6C6862,
				0.70f, false, true,
				SpriteKind.SMOKE,
				1.45f + nextUnitFloat() * 0.95f
			);
		}

		// 4) High-velocity incandescent propellant sparks fanning along the tight exhaust cone.
		int sparkCount = Math.clamp(Math.round(20.0f * safeIntensity), 16, 32);
		for (int i = 0; i < sparkCount; i++) {
			double phi = 2.0 * Math.PI * ((i + nextUnitFloat()) / sparkCount);
			float radialFrac = (0.10f + 0.90f * nextUnitFloat()) * (tanJet * 1.15f);
			float c = (float) Math.cos(phi) * radialFrac;
			float s = (float) Math.sin(phi) * radialFrac;
			float vx = dir.x + tangentA.x * c + tangentB.x * s;
			float vy = dir.y + tangentA.y * c + tangentB.y * s + 0.06f;
			float vz = dir.z + tangentA.z * c + tangentB.z * s;
			float invLen = 1.0f / (float) Math.max(Math.sqrt(vx * vx + vy * vy + vz * vz), 1e-4);
			float spd = (14.0f + nextUnitFloat() * 14.0f) * safeIntensity;
			int rgb = (i % 3 == 0) ? 0xFFF2B0 : 0xFF7E1C;
			spawnSpark(
				ox + dir.x * 0.35, oy + dir.y * 0.35, oz + dir.z * 0.35,
				vx * invLen * spd, vy * invLen * spd, vz * invLen * spd,
				0.24f + nextUnitFloat() * 0.28f, rgb
			);
		}

		// 5) Blasted debris & dirt clods kicked rearward out of the backblast jet.
		int clodCount = Math.clamp(Math.round(12.0f * safeIntensity), 10, 20);
		double floorY = Math.floor(oy - 1.5);
		for (int i = 0; i < clodCount; i++) {
			double phi = 2.0 * Math.PI * ((i + nextUnitFloat()) / clodCount);
			float radialFrac = (0.16f + 0.84f * nextUnitFloat()) * (tanJet * 1.25f);
			float c = (float) Math.cos(phi) * radialFrac;
			float s = (float) Math.sin(phi) * radialFrac;
			float vx = dir.x + tangentA.x * c + tangentB.x * s;
			float vy = dir.y + tangentA.y * c + tangentB.y * s;
			float vz = dir.z + tangentA.z * c + tangentB.z * s;
			float invLen = 1.0f / (float) Math.max(Math.sqrt(vx * vx + vy * vy + vz * vz), 1e-4);
			float spd = (5.5f + nextUnitFloat() * 7.5f) * safeIntensity;
			spawnDirtClod(
				ox + dir.x * (0.7 + nextUnitFloat() * 1.2),
				oy + dir.y * 0.7,
				oz + dir.z * (0.7 + nextUnitFloat() * 1.2),
				vx * invLen * spd,
				Math.max(1.6f, vy * invLen * spd + 2.2f + nextUnitFloat() * 2.0f),
				vz * invLen * spd,
				floorY,
				0.050f + nextUnitFloat() * 0.055f,
				(i & 1) == 0 ? 0x5A4632 : 0x3A322A,
				0.75f + nextUnitFloat() * 0.55f
			);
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
				boolean cannon = origin.caliberMm >= 40.0f;
				float tracerLife = cannon ? CANNON_INSTANT_TRACER_LIFETIME_S : INSTANT_TRACER_LIFETIME_S;
				pushBounded(instantTracers, new InstantTracer(
					origin.ox, origin.oy, origin.oz,
					pos[0], pos[1], pos[2],
					origin.caliberMm, origin.shellId, tracerLife
				), MAX_INSTANT_TRACERS);

				// Spawn gradually settling & dissolving pixel smoke wake puffs along both cannon AND bullet flights.
				double dist = Math.sqrt(distSq);
				if (cannon) {
					int puffs = Math.clamp((int) Math.round(dist / 3.8), 5, 14);
					for (int i = 1; i <= puffs; i++) {
						double u = (double) i / (puffs + 1);
						spawnBillboard(
							origin.ox + dx * u,
							origin.oy + dy * u,
							origin.oz + dz * u,
							(nextUnitFloat() - 0.5f) * 0.24f,
							0.08f + nextUnitFloat() * 0.14f,
							(nextUnitFloat() - 0.5f) * 0.24f,
							0.95f, -0.14f,
							0.17f, 1.32f + nextUnitFloat() * 0.42f,
							(nextUnitFloat() - 0.5f) * 0.85f,
							0xF0ECE0, 0x9CA2AA,
							0.44f, false, false,
							SpriteKind.SMOKE,
							2.80f + nextUnitFloat() * 1.25f
						);
					}
				} else if (dist >= 2.0) {
					int puffs = Math.clamp((int) Math.round(dist / 6.5), 2, 7);
					for (int i = 1; i <= puffs; i++) {
						double u = (double) i / (puffs + 1);
						spawnBillboard(
							origin.ox + dx * u,
							origin.oy + dy * u,
							origin.oz + dz * u,
							(nextUnitFloat() - 0.5f) * 0.14f,
							0.02f + nextUnitFloat() * 0.06f,
							(nextUnitFloat() - 0.5f) * 0.14f,
							1.15f, -0.16f,
							0.055f, 0.34f + nextUnitFloat() * 0.12f,
							(nextUnitFloat() - 0.5f) * 0.70f,
							0xE6E4DC, 0x90969E,
							0.24f, false, false,
							SpriteKind.SMOKE,
							1.45f + nextUnitFloat() * 0.75f
						);
					}
				}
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
			case TURRET_TOSS -> 36;
			case RICOCHET -> 28;
			case PENETRATION, BLOWOUT -> 22;
			case TERRAIN_BLAST -> 16;
			case NON_PENETRATION -> 12;
		};
		float minSpeed = switch (kind) {
			case TURRET_TOSS -> 10.0f;
			case RICOCHET -> 13.0f;
			default -> 8.5f;
		};
		float maxSpeed = switch (kind) {
			case TURRET_TOSS -> 26.0f;
			case RICOCHET -> 27.0f;
			default -> 19.5f;
		};
		float coneSpread = switch (kind) {
			case TURRET_TOSS -> 1.15f;
			case RICOCHET -> 1.05f;
			default -> 0.72f;
		};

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

	public void spawnTrackMark(
		double x, double y, double z,
		float yawRad,
		float widthM,
		float lengthM,
		int tintRgb,
		float maxAlpha,
		float lifetimeS
	) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z) || !Float.isFinite(yawRad)) {
			return;
		}
		pushBounded(trackMarks, new TrackMark(
			x, y, z, yawRad,
			Math.clamp(finiteOrZero(widthM), 0.25f, 1.4f),
			Math.clamp(finiteOrZero(lengthM), 0.30f, 1.8f),
			tintRgb, maxAlpha, lifetimeS
		), MAX_TRACK_MARKS);
	}

	public void spawnBloodPool(
		double x, double y, double z,
		float yawRad,
		float startRadiusM,
		float maxRadiusM,
		float growDurationS,
		float maxAlpha
	) {
		spawnBloodDecal(
			x, y, z, yawRad,
			startRadiusM, maxRadiusM,
			startRadiusM, maxRadiusM,
			growDurationS,
			0xFFFFFF,
			maxAlpha,
			BLOOD_DECAL_LIFETIME_S
		);
	}

	public void spawnBloodSplatter(
		double x, double y, double z,
		float yawRad,
		float radiusXM,
		float radiusZM,
		float maxAlpha
	) {
		spawnBloodDecal(
			x, y, z, yawRad,
			radiusXM, radiusXM,
			radiusZM, radiusZM,
			0.0f,
			0xFFFFFF,
			maxAlpha,
			BLOOD_DECAL_LIFETIME_S
		);
	}

	public void spawnBloodDecal(
		double x, double y, double z,
		float yawRad,
		float startRadiusX, float maxRadiusX,
		float startRadiusZ, float maxRadiusZ,
		float growDurationS,
		int tintRgb,
		float maxAlpha,
		float lifetimeS
	) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z) || !Float.isFinite(yawRad)) {
			return;
		}
		float sx = Math.clamp(finiteOrZero(startRadiusX), 0.08f, 2.8f);
		float mx = Math.clamp(finiteOrZero(maxRadiusX), sx, 3.2f);
		float sz = Math.clamp(finiteOrZero(startRadiusZ), 0.08f, 3.8f);
		float mz = Math.clamp(finiteOrZero(maxRadiusZ), sz, 4.2f);
		pushBounded(bloodDecals, new BloodDecal(
			x, y, z, yawRad,
			sx, mx, sz, mz,
			Math.clamp(finiteOrZero(growDurationS), 0.0f, 10.0f),
			tintRgb,
			maxAlpha,
			lifetimeS
		), MAX_BLOOD_DECALS);
	}

	public void spawnBloodMist(
		double x, double y, double z,
		float vx, float vy, float vz,
		float startRadiusM,
		float endRadiusM,
		float lifetimeS
	) {
		spawnBillboard(
			x, y, z,
			vx, vy, vz,
			2.6f, -0.35f,
			startRadiusM, endRadiusM,
			(nextUnitFloat() - 0.5f) * 2.2f,
			0x9E0E14, 0x520609,
			0.74f,
			false,
			true,
			lifetimeS
		);
	}

	public void markVehicleTracksBloody(int vehicleId, float trailDistanceM) {
		if (!Float.isFinite(trailDistanceM) || trailDistanceM <= 0.0f) {
			return;
		}
		float dist = Math.clamp(trailDistanceM, 0.5f, 12.0f);
		putBloodyTrackState(vehicleId, false, Double.NaN, Double.NaN, dist, true);
		putBloodyTrackState(vehicleId, true, Double.NaN, Double.NaN, dist, true);
	}

	/**
	 * Arms bloody track staining strictly for the crushing track side, activating once that track's
	 * stamp wheel reaches the crush site so prints never appear meters behind the corpse.
	 */
	public void markVehicleTrackSideBloody(
		int vehicleId,
		boolean rightTrack,
		double crushX,
		double crushZ,
		float trailDistanceM
	) {
		if (!Float.isFinite(trailDistanceM) || trailDistanceM <= 0.0f
			|| !Double.isFinite(crushX) || !Double.isFinite(crushZ)) {
			return;
		}
		float dist = Math.clamp(trailDistanceM, 0.5f, 12.0f);
		putBloodyTrackState(vehicleId, rightTrack, crushX, crushZ, dist, false);
	}

	private void putBloodyTrackState(
		int vehicleId,
		boolean rightTrack,
		double crushX,
		double crushZ,
		float dist,
		boolean armed
	) {
		long key = trackSideKey(vehicleId, rightTrack);
		BloodyTrackState existing = bloodyTrackByKey.get(key);
		if (existing != null && existing.armed) {
			existing.remainM = Math.max(existing.remainM, dist);
		} else {
			bloodyTrackByKey.put(key, new BloodyTrackState(crushX, crushZ, dist, armed));
		}
	}

	public float consumeBloodyTrackRatio(int vehicleId, float rolledDistM) {
		return consumeBloodyTrackRatio(vehicleId, false, Double.NaN, Double.NaN, rolledDistM);
	}

	/**
	 * Consumes distance traveled by one specific vehicle track side and returns blood tint blend ratio in {@code [0, 1]}.
	 */
	public float consumeBloodyTrackRatio(
		int vehicleId,
		boolean rightTrack,
		double stampX,
		double stampZ,
		float rolledDistM
	) {
		long key = trackSideKey(vehicleId, rightTrack);
		BloodyTrackState st = bloodyTrackByKey.get(key);
		if (st == null || st.remainM <= 0.0f) {
			return 0.0f;
		}
		if (!st.armed) {
			if (Double.isFinite(stampX) && Double.isFinite(stampZ)
				&& Double.isFinite(st.crushX) && Double.isFinite(st.crushZ)) {
				double dx = stampX - st.crushX;
				double dz = stampZ - st.crushZ;
				double distSq = dx * dx + dz * dz;
				if (distSq > 7.0 * 7.0) {
					bloodyTrackByKey.remove(key);
					return 0.0f;
				}
				if (distSq > 1.55 * 1.55) {
					return 0.0f;
				}
			}
			st.armed = true;
		}
		float ratio = Math.clamp(st.remainM / 6.0f, 0.0f, 1.0f);
		float next = st.remainM - Math.max(0.0f, finiteOrZero(rolledDistM));
		if (next <= 0.05f) {
			bloodyTrackByKey.remove(key);
		} else {
			st.remainM = next;
		}
		return ratio;
	}

	private static long trackSideKey(int vehicleId, boolean rightTrack) {
		return (((long) vehicleId) << 1) | (rightTrack ? 1L : 0L);
	}

	public void spawnBillboard(
		double x, double y, double z,
		float vx, float vy, float vz,
		float dragPerS, float buoyancyMps2,
		float startRadiusM, float endRadiusM,
		float spinRateRadPerS,
		int startRgb, int endRgb,
		float maxAlpha,
		boolean additive,
		boolean hotThermal,
		float lifetimeS
	) {
		spawnBillboard(
			x, y, z, vx, vy, vz, dragPerS, buoyancyMps2,
			startRadiusM, endRadiusM, spinRateRadPerS,
			startRgb, endRgb, maxAlpha, additive, hotThermal,
			additive ? SpriteKind.FIRE : SpriteKind.SMOKE,
			lifetimeS
		);
	}

	public void spawnBillboard(
		double x, double y, double z,
		float vx, float vy, float vz,
		float dragPerS, float buoyancyMps2,
		float startRadiusM, float endRadiusM,
		float spinRateRadPerS,
		int startRgb, int endRgb,
		float maxAlpha,
		boolean additive,
		boolean hotThermal,
		SpriteKind spriteKind,
		float lifetimeS
	) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)) {
			return;
		}
		float initSpin = nextUnitFloat() * (float) (Math.PI * 2.0);
		pushBounded(customBillboards, new CustomBillboard(
			x, y, z,
			finiteOrZero(vx), finiteOrZero(vy), finiteOrZero(vz),
			finiteOrZero(dragPerS), finiteOrZero(buoyancyMps2),
			finiteOrZero(startRadiusM), finiteOrZero(endRadiusM),
			initSpin, finiteOrZero(spinRateRadPerS),
			startRgb, endRgb,
			maxAlpha, additive, hotThermal,
			spriteKind,
			lifetimeS
		), MAX_BILLBOARDS);
	}

	public void spawnDirtClod(
		double x, double y, double z,
		float vx, float vy, float vz,
		double floorY,
		float sizeM,
		int rgb,
		float lifetimeS
	) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)) {
			return;
		}
		float rvx = (nextUnitFloat() - 0.5f) * 16.0f;
		float rvy = (nextUnitFloat() - 0.5f) * 16.0f;
		float rvz = (nextUnitFloat() - 0.5f) * 16.0f;
		double safeFloor = Double.isFinite(floorY) ? floorY : y - 4.0;
		pushBounded(dirtClods, new DirtClod(
			x, y, z,
			finiteOrZero(vx), finiteOrZero(vy), finiteOrZero(vz),
			safeFloor, sizeM,
			rvx, rvy, rvz,
			rgb, lifetimeS
		), MAX_DIRT_CLODS);
	}

	public void spawnSpark(double x, double y, double z, float vx, float vy, float vz, float lifetimeS, int coreRgb) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)) {
			return;
		}
		pushBounded(sparkStreaks, new SparkStreak(
			x, y, z,
			finiteOrZero(vx), finiteOrZero(vy), finiteOrZero(vz),
			Math.max(0.08f, lifetimeS), coreRgb
		), MAX_SPARKS);
	}

	public void step(float dt) {
		step(dt, null);
	}

	/**
	 * Advances all transient VFX pools. When {@code world} is provided, removes any ground blood decals
	 * or track marks whose supporting block underneath has been destroyed so they never float over craters.
	 */
	public void step(float dt, SolidBlockQuery world) {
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

		Iterator<TrackMark> trackIt = trackMarks.iterator();
		while (trackIt.hasNext()) {
			TrackMark tm = trackIt.next();
			tm.ageS += dt;
			if (tm.ageS >= tm.lifetimeS || !hasSolidSupportBelow(world, tm.x, tm.y, tm.z)) {
				trackIt.remove();
			}
		}

		Iterator<BloodDecal> bloodIt = bloodDecals.iterator();
		while (bloodIt.hasNext()) {
			BloodDecal bd = bloodIt.next();
			bd.ageS += dt;
			if (bd.ageS >= bd.lifetimeS || !hasSolidSupportBelow(world, bd.x, bd.y, bd.z)) {
				bloodIt.remove();
			}
		}

		Iterator<CustomBillboard> bbIt = customBillboards.iterator();
		while (bbIt.hasNext()) {
			CustomBillboard b = bbIt.next();
			b.ageS += dt;
			if (b.ageS >= b.lifetimeS) {
				bbIt.remove();
				continue;
			}
			b.prevX = b.x;
			b.prevY = b.y;
			b.prevZ = b.z;
			b.prevSpinRad = b.spinRad;
			float drag = Math.clamp(1.0f - b.dragPerS * dt, 0.0f, 1.0f);
			b.vy += b.buoyancyMps2 * dt;
			b.vx *= drag;
			b.vy *= drag;
			b.vz *= drag;
			b.x += (double) b.vx * (double) dt;
			b.y += (double) b.vy * (double) dt;
			b.z += (double) b.vz * (double) dt;
			b.spinRad += b.spinRateRadPerS * dt;
		}

		float clodDrag = Math.clamp(1.0f - CLOD_DRAG_PER_S * dt, 0.0f, 1.0f);
		Iterator<DirtClod> clodIt = dirtClods.iterator();
		while (clodIt.hasNext()) {
			DirtClod c = clodIt.next();
			c.ageS += dt;
			if (c.ageS >= c.lifetimeS) {
				clodIt.remove();
				continue;
			}
			c.prevX = c.x;
			c.prevY = c.y;
			c.prevZ = c.z;
			c.prevRotX = c.rotX;
			c.prevRotY = c.rotY;
			c.prevRotZ = c.rotZ;
			c.vy -= CLOD_GRAVITY_MPS2 * dt;
			c.vx *= clodDrag;
			c.vz *= clodDrag;
			c.x += (double) c.vx * (double) dt;
			c.y += (double) c.vy * (double) dt;
			c.z += (double) c.vz * (double) dt;
			double floorY = c.floorY;
			if (world != null) {
				OptionalDouble surface = world.surfaceHeightBelow(c.x, c.y + 0.15, c.z, 6.0);
				if (surface.isPresent()) {
					floorY = surface.getAsDouble();
					c.floorY = floorY;
				} else {
					floorY = c.y - 6.0;
				}
			}
			double restY = floorY + c.sizeM * 0.5;
			if (c.y < restY) {
				c.y = restY;
				if (c.vy < -1.1f) {
					c.vy = -c.vy * 0.24f;
					c.vx *= 0.55f;
					c.vz *= 0.55f;
				} else {
					c.vy = 0.0f;
					c.vx *= 0.40f;
					c.vz *= 0.40f;
					c.rotVelX *= 0.35f;
					c.rotVelY *= 0.35f;
					c.rotVelZ *= 0.35f;
				}
			}
			c.rotX += c.rotVelX * dt;
			c.rotY += c.rotVelY * dt;
			c.rotZ += c.rotVelZ * dt;
		}
	}

	public boolean isEmpty() {
		return !hasAdditiveEffects()
			&& trackMarks.isEmpty()
			&& bloodDecals.isEmpty()
			&& customBillboards.isEmpty()
			&& dirtClods.isEmpty();
	}

	public boolean hasAdditiveEffects() {
		return !muzzleFlashes.isEmpty()
			|| !shockwaveRings.isEmpty()
			|| !sparkStreaks.isEmpty()
			|| !blowoutJets.isEmpty()
			|| !instantTracers.isEmpty();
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

	public List<TrackMark> trackMarks() {
		return List.copyOf(trackMarks);
	}

	public List<BloodDecal> bloodDecals() {
		return List.copyOf(bloodDecals);
	}

	public List<CustomBillboard> customBillboards() {
		return List.copyOf(customBillboards);
	}

	public List<DirtClod> dirtClods() {
		return List.copyOf(dirtClods);
	}

	public void clear() {
		muzzleFlashes.clear();
		shockwaveRings.clear();
		sparkStreaks.clear();
		blowoutJets.clear();
		instantTracers.clear();
		trackMarks.clear();
		bloodDecals.clear();
		bloodyTrackByKey.clear();
		customBillboards.clear();
		dirtClods.clear();
		recentShotOrigins.clear();
	}

	private static boolean hasSolidSupportBelow(SolidBlockQuery world, double x, double y, double z) {
		if (world == null) {
			return true;
		}
		int bx = (int) Math.floor(x);
		int by = (int) Math.floor(y - 0.10);
		int bz = (int) Math.floor(z);
		return world.isSolid(bx, by, bz);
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

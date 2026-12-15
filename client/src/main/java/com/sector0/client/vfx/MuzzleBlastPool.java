package com.sector0.client.vfx;

import com.sector0.client.protocol.Sector0Messages.ArmorImpactEvent;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.ProjectileImpact;
import com.sector0.client.protocol.Sector0Messages.ProjectileSpawn;
import com.sector0.client.protocol.Sector0Messages.WeaponBulletBounce;
import com.sector0.client.protocol.Sector0Messages.WeaponBulletImpact;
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
	public static final int MAX_SPARKS = 800;
	public static final int MAX_INSTANT_TRACERS = 64;
	public static final int MAX_VAPOR_TRAILS = 144;
	public static final float SMALL_ARMS_VAPOR_TRAIL_LIFETIME_S = 0.24f;
	public static final float SMALL_ARMS_TRACER_TRAIL_LIFETIME_S = 0.30f;
	public static final int MAX_TRACK_MARKS = 480;
	public static final int MAX_BLOOD_DECALS = 320;
	public static final int MAX_BULLET_HOLES = 256;
	public static final int MAX_BILLBOARDS = 1800;
	public static final float BULLET_HOLE_LIFETIME_S = 60.0f;
	public static final float BULLET_HOLE_SIZE_M = 0.15f;

	public enum MuzzleFlashStyle {
		STANDARD,
		AK12_BRAKE_SIDE_FINS,
		M4_THREE_PRONG_STAR,
		SUPPRESSED
	}

	public static final class BulletHoleDecal {
		private final double x;
		private final double y;
		private final double z;
		private final float nx;
		private final float ny;
		private final float nz;
		private final int materialClass;
		private final float rollRad;
		private final float sizeM;
		private final float lifetimeS;
		private float ageS;

		BulletHoleDecal(
			double x, double y, double z,
			float nx, float ny, float nz,
			int materialClass, float rollRad, float sizeM, float lifetimeS
		) {
			this.x = x;
			this.y = y;
			this.z = z;
			float len = (float) Math.sqrt(nx * nx + ny * ny + nz * nz);
			if (Float.isFinite(len) && len > 1e-5f) {
				this.nx = nx / len;
				this.ny = ny / len;
				this.nz = nz / len;
			} else {
				this.nx = 0.0f;
				this.ny = 1.0f;
				this.nz = 0.0f;
			}
			this.materialClass = materialClass;
			this.rollRad = rollRad;
			this.sizeM = sizeM;
			this.lifetimeS = lifetimeS;
		}

		public double x() { return x; }
		public double y() { return y; }
		public double z() { return z; }
		public float nx() { return nx; }
		public float ny() { return ny; }
		public float nz() { return nz; }
		public int materialClass() { return materialClass; }
		public float rollRad() { return rollRad; }
		public float sizeM() { return sizeM; }
		public float ageS() { return ageS; }
		public float lifetimeS() { return lifetimeS; }
	}
	public static final int MAX_DIRT_CLODS = 640;
	public static final int MAX_BLAST_FLASHES = 32;
	public static final int MAX_CRATER_SMOLDERS = 16;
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
		WISP,
		PIXEL_FLASH,
		AIRBURST_STAR,
		SHAPED_JET,
		FRAG_SPARK,
		VOXEL_FLAME,
		PROP_DUST,
		EW_PULSE,
		RATO_PLUME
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
		private final MuzzleFlashStyle style;
		private final float rollRad;
		private final float lifetimeS;
		private float ageS;

		MuzzleFlash(
			double x, double y, double z,
			float dirX, float dirY, float dirZ,
			float lengthM, float radiusM, float sideFinRadiusM,
			boolean mainCannon, float rollRad, float lifetimeS
		) {
			this(x, y, z, dirX, dirY, dirZ, lengthM, radiusM, sideFinRadiusM, mainCannon, MuzzleFlashStyle.STANDARD, rollRad, lifetimeS);
		}

		MuzzleFlash(
			double x, double y, double z,
			float dirX, float dirY, float dirZ,
			float lengthM, float radiusM, float sideFinRadiusM,
			boolean mainCannon, MuzzleFlashStyle style, float rollRad, float lifetimeS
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
			this.style = style != null ? style : MuzzleFlashStyle.STANDARD;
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
		public MuzzleFlashStyle style() { return style; }
		public boolean isSuppressed() { return style == MuzzleFlashStyle.SUPPRESSED; }
		public boolean isSmallArms() { return style != MuzzleFlashStyle.STANDARD; }
		public float rollRad() { return rollRad; }
		public float ageS() { return ageS; }
		public float lifetimeS() { return lifetimeS; }
	}

	/**
	 * Transient detonation point light with two-stage thermal decay:
	 * bright white-gold flash peak (0..25% life) followed by a rapid warm-orange tail (25..100% life).
	 */
	public static final class BlastFlash {
		private final double x;
		private final double y;
		private final double z;
		private final float rangeM;
		private final float peakIntensity;
		private final float lifetimeS;
		private float ageS;

		BlastFlash(double x, double y, double z, float rangeM, float peakIntensity, float lifetimeS) {
			this.x = x;
			this.y = y;
			this.z = z;
			this.rangeM = Math.max(2.0f, rangeM);
			this.peakIntensity = Math.max(0.05f, peakIntensity);
			this.lifetimeS = Math.max(0.04f, lifetimeS);
		}

		private float normalizedT(float partialTick) {
			float pt = Float.isFinite(partialTick) ? Math.clamp(partialTick, 0.0f, 1.0f) : 0.0f;
			return Math.clamp((ageS + pt * 0.05f) / lifetimeS, 0.0f, 1.0f);
		}

		public double x() { return x; }
		public double y() { return y; }
		public double z() { return z; }
		public float rangeM() { return rangeM; }
		public float peakIntensity() { return peakIntensity; }
		public float ageS() { return ageS; }
		public float lifetimeS() { return lifetimeS; }

		public float currentIntensity(float partialTick) {
			float t = normalizedT(partialTick);
			if (t >= 1.0f) {
				return 0.0f;
			}
			if (t < 0.25f) {
				return peakIntensity * (1.0f - 0.15f * (t / 0.25f));
			}
			float u = (t - 0.25f) / 0.75f;
			float tail = (1.0f - u) * (1.0f - u) * (1.0f - 0.35f * u);
			return peakIntensity * 0.85f * tail;
		}

		public float currentR(float partialTick) {
			return 1.0f;
		}

		public float currentG(float partialTick) {
			float t = normalizedT(partialTick);
			if (t < 0.25f) {
				float u = t / 0.25f;
				return 0.97f + (0.86f - 0.97f) * u;
			}
			float u = (t - 0.25f) / 0.75f;
			return 0.86f + (0.34f - 0.86f) * u;
		}

		public float currentB(float partialTick) {
			float t = normalizedT(partialTick);
			if (t < 0.25f) {
				float u = t / 0.25f;
				return 0.85f + (0.52f - 0.85f) * u;
			}
			float u = (t - 0.25f) / 0.75f;
			return 0.52f + (0.06f - 0.52f) * u;
		}
	}

	private static final class CraterSmolder {
		final double x;
		double y;
		final double z;
		final float radiusM;
		final float durationS;
		float ageS;
		float emitCooldownS;

		CraterSmolder(double x, double y, double z, float radiusM, float durationS) {
			this.x = x;
			this.y = y;
			this.z = z;
			this.radiusM = Math.clamp(radiusM, 0.3f, 6.0f);
			this.durationS = Math.clamp(durationS, 1.0f, 12.0f);
			this.emitCooldownS = 0.22f;
		}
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
		private final float sizeScale;
		private float ageS;

		SparkStreak(
			double x, double y, double z,
			float vx, float vy, float vz,
			float lifetimeS, int coreRgb
		) {
			this(x, y, z, vx, vy, vz, lifetimeS, coreRgb, 1.0f);
		}

		SparkStreak(
			double x, double y, double z,
			float vx, float vy, float vz,
			float lifetimeS, int coreRgb, float sizeScale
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
			this.sizeScale = Math.clamp(Float.isFinite(sizeScale) ? sizeScale : 1.0f, 0.10f, 2.0f);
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
		public float sizeScale() { return sizeScale; }
	}

	public static final class SmallArmsVaporTrail {
		private final double x0;
		private final double y0;
		private final double z0;
		private final double x1;
		private final double y1;
		private final double z1;
		private final boolean tracer;
		private final int rgb;
		private final float lifetimeS;
		private float ageS;

		SmallArmsVaporTrail(
			double x0, double y0, double z0,
			double x1, double y1, double z1,
			boolean tracer, int rgb, float lifetimeS
		) {
			this.x0 = x0;
			this.y0 = y0;
			this.z0 = z0;
			this.x1 = x1;
			this.y1 = y1;
			this.z1 = z1;
			this.tracer = tracer;
			this.rgb = rgb & 0x00FFFFFF;
			this.lifetimeS = Math.max(0.04f, lifetimeS);
		}

		public double x0() { return x0; }
		public double y0() { return y0; }
		public double z0() { return z0; }
		public double x1() { return x1; }
		public double y1() { return y1; }
		public double z1() { return z1; }
		public boolean isTracer() { return tracer; }
		public int rgb() { return rgb; }
		public float ageS() { return ageS; }
		public float lifetimeS() { return lifetimeS; }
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
	private final ArrayDeque<SmallArmsVaporTrail> smallArmsVaporTrails = new ArrayDeque<>(MAX_VAPOR_TRAILS);
	private final ArrayDeque<TrackMark> trackMarks = new ArrayDeque<>(MAX_TRACK_MARKS);
	private final ArrayDeque<BloodDecal> bloodDecals = new ArrayDeque<>(MAX_BLOOD_DECALS);
	private final ArrayDeque<BulletHoleDecal> bulletHoleDecals = new ArrayDeque<>(MAX_BULLET_HOLES);
	private final Map<Long, BloodyTrackState> bloodyTrackByKey = new LinkedHashMap<>();
	private final ArrayDeque<CustomBillboard> customBillboards = new ArrayDeque<>(MAX_BILLBOARDS);
	private final ArrayDeque<DirtClod> dirtClods = new ArrayDeque<>(MAX_DIRT_CLODS);
	private static final class DelayedShahedBurst {
		final double x;
		final double y;
		final double z;
		final boolean airburst;
		final float delayS;
		float ageS;

		DelayedShahedBurst(double x, double y, double z, boolean airburst, float delayS) {
			this.x = x;
			this.y = y;
			this.z = z;
			this.airburst = airburst;
			this.delayS = Math.max(0.05f, delayS);
		}
	}

	private final ArrayDeque<BlastFlash> blastFlashes = new ArrayDeque<>(MAX_BLAST_FLASHES);
	private final ArrayDeque<CraterSmolder> craterSmolders = new ArrayDeque<>(MAX_CRATER_SMOLDERS);
	private final ArrayDeque<DelayedShahedBurst> delayedShahedBursts = new ArrayDeque<>(16);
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

	/**
	 * Spawns authentic per-muzzle small-arms flash (AK-12 side gas brake fins, M4A1 3-prong star,
	 * or -85% suppressed subtle flash) plus ejection-port/muzzle cordite gas wisp.
	 */
	public void spawnSmallArmsMuzzleFlash(
		double ox, double oy, double oz,
		float dx, float dy, float dz,
		int weaponKind,
		int muzzleKind,
		boolean suppressed
	) {
		if (!Double.isFinite(ox) || !Double.isFinite(oy) || !Double.isFinite(oz)) {
			return;
		}
		Vector3f dir = new Vector3f(finiteOrZero(dx), finiteOrZero(dy), finiteOrZero(dz));
		if (dir.lengthSquared() < 1e-6f) {
			dir.set(0.0f, 0.0f, -1.0f);
		} else {
			dir.normalize();
		}
		boolean isSupp = suppressed || muzzleKind == 3;
		MuzzleFlashStyle style;
		float lenM;
		float radM;
		float sideM;
		float lifeS;
		if (isSupp) {
			// -85% muzzle flash reduction for suppressors
			style = MuzzleFlashStyle.SUPPRESSED;
			lenM = 0.14f;
			radM = 0.08f;
			sideM = 0.0f;
			lifeS = 0.052f;
		} else if (weaponKind == 2) {
			// AWM .338 Lapua Magnum: massive wide twin-baffle side-jet muzzle blast!
			style = MuzzleFlashStyle.AK12_BRAKE_SIDE_FINS;
			lenM = 0.68f;
			radM = 0.34f;
			sideM = 0.46f;
			lifeS = 0.135f;
		} else if (weaponKind == 3) {
			// SVDS 7.62x54R: crisp high-powered prong flash hider flare
			style = MuzzleFlashStyle.M4_THREE_PRONG_STAR;
			lenM = 0.56f;
			radM = 0.27f;
			sideM = 0.28f;
			lifeS = 0.120f;
		} else if (weaponKind == 4) {
			// Glock 17 9x19: snappy compact pistol flash
			style = MuzzleFlashStyle.M4_THREE_PRONG_STAR;
			lenM = 0.24f;
			radM = 0.14f;
			sideM = 0.12f;
			lifeS = 0.075f;
		} else if (weaponKind == 5) {
			// Desert Eagle .50 AE: huge dramatic magnum hand-cannon fireball!
			style = MuzzleFlashStyle.AK12_BRAKE_SIDE_FINS;
			lenM = 0.58f;
			radM = 0.34f;
			sideM = 0.32f;
			lifeS = 0.130f;
		} else if (weaponKind == 6) {
			// 12-gauge Shotgun: wide bright cone blast
			style = MuzzleFlashStyle.M4_THREE_PRONG_STAR;
			lenM = 0.62f;
			radM = 0.34f;
			sideM = 0.22f;
			lifeS = 0.125f;
		} else if (weaponKind == 1 || muzzleKind == 2) {
			style = MuzzleFlashStyle.M4_THREE_PRONG_STAR;
			lenM = 0.42f;
			radM = 0.22f;
			sideM = 0.24f;
			lifeS = 0.108f;
		} else {
			style = MuzzleFlashStyle.AK12_BRAKE_SIDE_FINS;
			lenM = 0.46f;
			radM = 0.24f;
			sideM = 0.28f;
			lifeS = 0.112f;
		}
		pushBounded(muzzleFlashes, new MuzzleFlash(
			ox, oy, oz, dir.x, dir.y, dir.z,
			lenM, radM, sideM,
			false, style, nextUnitFloat() * (float) (Math.PI * 2.0), lifeS
		), MAX_MUZZLE_FLASHES);

		// Warm translucent powder-gas bloom right in front of an unsuppressed muzzle (MCSP/SBW night/day punch!)
		if (!isSupp) {
			spawnBillboard(
				ox + dir.x * 0.22, oy + dir.y * 0.22, oz + dir.z * 0.22,
				dir.x * 4.5f, dir.y * 4.5f + 0.25f, dir.z * 4.5f,
				6.5f, 0.20f,
				0.18f, 0.56f,
				(nextUnitFloat() - 0.5f) * 2.2f,
				0xFF9C38, 0xD84A14,
				0.52f, true, true,
				SpriteKind.FLASH,
				0.075f
			);
		}

		// Cordite muzzle / suppressed gas wisp
		float wispSpeed = isSupp ? 1.4f : 2.6f;
		spawnBillboard(
			ox + dir.x * 0.08, oy + dir.y * 0.08, oz + dir.z * 0.08,
			dir.x * wispSpeed + (nextUnitFloat() - 0.5f) * 0.45f,
			dir.y * wispSpeed + 0.32f,
			dir.z * wispSpeed + (nextUnitFloat() - 0.5f) * 0.45f,
			3.2f, 0.45f,
			isSupp ? 0.06f : 0.08f,
			isSupp ? 0.26f : 0.34f,
			(nextUnitFloat() - 0.5f) * 1.6f,
			0x9DA8B2, 0xBCC4CC,
			isSupp ? 0.38f : 0.26f,
			false, true,
			SpriteKind.WISP,
			isSupp ? 0.85f : 0.55f
		);

		// Compact small-arms propellant muzzle sparks (6-8 bright orange-gold unsuppressed, 1-2 faint embers suppressed)
		Vector3f refUp = Math.abs(dir.y) > 0.92f ? new Vector3f(1.0f, 0.0f, 0.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f right = dir.cross(refUp, new Vector3f()).normalize();
		Vector3f up = right.cross(dir, new Vector3f()).normalize();
		int sparkCount = isSupp ? (1 + (Math.floorMod(rngCounter, 2))) : (6 + Math.floorMod(rngCounter, 3));
		for (int i = 0; i < sparkCount; i++) {
			float spreadR;
			float spreadU;
			if (!isSupp && style == MuzzleFlashStyle.AK12_BRAKE_SIDE_FINS && i < 2) {
				// Side-port brake spark venting slightly wider left/right
				spreadR = (i == 0 ? -1.0f : 1.0f) * (0.48f + nextUnitFloat() * 0.25f);
				spreadU = (nextUnitFloat() - 0.5f) * 0.26f;
			} else {
				float cone = isSupp ? 0.22f : 0.38f;
				spreadR = (nextUnitFloat() - 0.5f) * 2.0f * cone;
				spreadU = (nextUnitFloat() - 0.45f) * 2.0f * cone;
			}
			float sx = dir.x + right.x * spreadR + up.x * spreadU;
			float sy = dir.y + right.y * spreadR + up.y * spreadU;
			float sz = dir.z + right.z * spreadR + up.z * spreadU;
			float inv = 1.0f / (float) Math.max(Math.sqrt(sx * sx + sy * sy + sz * sz), 1e-4);
			float spd = isSupp ? (4.5f + nextUnitFloat() * 4.0f) : (10.5f + nextUnitFloat() * 10.5f);
			float sparkLife = isSupp ? (0.06f + nextUnitFloat() * 0.05f) : (0.06f + nextUnitFloat() * 0.07f);
			int sparkRgb = isSupp ? 0xE07422 : ((i % 3 == 0) ? 0xFFF2AA : ((i & 1) == 0 ? 0xFFAE34 : 0xFF7E1C));
			float sparkScale = isSupp ? 0.18f : 0.22f;
			pushBounded(sparkStreaks, new SparkStreak(
				ox + dir.x * 0.04, oy + dir.y * 0.04, oz + dir.z * 0.04,
				sx * inv * spd, sy * inv * spd, sz * inv * spd,
				sparkLife, sparkRgb, sparkScale
			), MAX_SPARKS);
		}
	}

	/**
	 * Spawns a crisp short-lived fading small-arms ballistic air-vapor / close-range tracer trail from
	 * muzzle to impact so close-range instant-hit shots visually read across the air.
	 */
	public void spawnSmallArmsVaporTrail(
		double x0, double y0, double z0,
		double x1, double y1, double z1,
		boolean isTracer,
		int ammoId
	) {
		if (!Double.isFinite(x0) || !Double.isFinite(y0) || !Double.isFinite(z0)
			|| !Double.isFinite(x1) || !Double.isFinite(y1) || !Double.isFinite(z1)) {
			return;
		}
		double dx = x1 - x0;
		double dy = y1 - y0;
		double dz = z1 - z0;
		double distSq = dx * dx + dy * dy + dz * dz;
		if (distSq < 0.15 * 0.15) {
			return;
		}
		double dist = Math.sqrt(distSq);
		double leadOffset = Math.min(0.35, dist * 0.30);
		double invDist = 1.0 / dist;
		double sx = x0 + dx * invDist * leadOffset;
		double sy = y0 + dy * invDist * leadOffset;
		double sz = z0 + dz * invDist * leadOffset;
		int rgb = isTracer
			? (ammoId == 3 ? 0x42FF68 : (ammoId == 7 ? 0xFF4828 : 0xFFE680))
			: 0xE8F1F8;
		float life = isTracer ? SMALL_ARMS_TRACER_TRAIL_LIFETIME_S : SMALL_ARMS_VAPOR_TRAIL_LIFETIME_S;
		pushBounded(smallArmsVaporTrails, new SmallArmsVaporTrail(
			sx, sy, sz, x1, y1, z1, isTracer, rgb, life
		), MAX_VAPOR_TRAILS);
	}

	/**
	 * Spawns a thin rising blue-grey smoke wisp from an overheated rifle barrel ({@code heat01 > 0.35}).
	 */
	public void spawnBarrelOverheatWisp(double x, double y, double z, float heat01) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z) || heat01 <= 0.35f) {
			return;
		}
		float strength = Math.clamp((heat01 - 0.35f) / 0.65f, 0.0f, 1.0f);
		spawnBillboard(
			x, y, z,
			(nextUnitFloat() - 0.5f) * 0.14f,
			0.35f + 0.25f * strength,
			(nextUnitFloat() - 0.5f) * 0.14f,
			1.2f, 0.30f,
			0.035f,
			0.14f + 0.08f * strength,
			(nextUnitFloat() - 0.5f) * 0.9f,
			0x8FA0AC, 0xB8C2CC,
			0.18f + 0.22f * strength,
			false, true,
			SpriteKind.WISP,
			1.2f + 0.8f * strength
		);
	}

	/**
	 * Spawns 2-4 translucent icy-white voxel steam puffs drifting from a soldier's mouth in cold air
	 * (1.1-1.8 s lifetime, rises softly with player momentum; subtle in 1P and auto-lowered during ADS).
	 */
	public void spawnColdBreathPuff(
		double x, double y, double z,
		float fwdX, float fwdY, float fwdZ,
		float inheritVx, float inheritVy, float inheritVz,
		float exertion01,
		boolean firstPerson
	) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)) {
			return;
		}
		float ex = Float.isFinite(exertion01) ? Math.clamp(exertion01, 0.0f, 1.0f) : 0.0f;
		int count = 2 + Math.round(ex * 2.0f);
		float fLen = (float) Math.sqrt(fwdX * fwdX + fwdY * fwdY + fwdZ * fwdZ);
		float nx = fLen > 1e-4f ? fwdX / fLen : 0.0f;
		float ny = fLen > 1e-4f ? fwdY / fLen : 0.0f;
		float nz = fLen > 1e-4f ? fwdZ / fLen : -1.0f;
		float baseAlpha = (firstPerson ? 0.16f : 0.24f) + 0.16f * ex;
		for (int i = 0; i < count; i++) {
			float spread = 0.03f + 0.025f * i;
			float ox = (nextUnitFloat() - 0.5f) * spread;
			float oy = (nextUnitFloat() - 0.5f) * 0.025f;
			float oz = (nextUnitFloat() - 0.5f) * spread;
			float push = (0.34f + 0.36f * ex) * (0.80f + 0.40f * nextUnitFloat());
			float horizInherit = firstPerson ? 1.15f : 0.45f;
			float vx = inheritVx * horizInherit + nx * push + (nextUnitFloat() - 0.5f) * 0.14f;
			float vy = inheritVy * 0.30f + ny * push * 0.35f + 0.16f + 0.12f * nextUnitFloat();
			float vz = inheritVz * horizInherit + nz * push + (nextUnitFloat() - 0.5f) * 0.14f;
			float startSize = (firstPerson ? 0.045f : 0.055f) + 0.020f * ex;
			float endSize = (firstPerson ? 0.18f : 0.22f) + 0.09f * ex;
			float lifeS = 1.10f + 0.70f * nextUnitFloat();
			spawnBillboard(
				x + ox, y + oy, z + oz,
				vx, vy, vz,
				2.4f, 0.22f,
				startSize,
				endSize,
				(nextUnitFloat() - 0.5f) * 0.65f,
				0xDDEBF5, 0xEFF7FC,
				Math.clamp(baseAlpha * (0.85f + 0.30f * nextUnitFloat()), 0.10f, 0.46f),
				false, true,
				SpriteKind.WISP,
				lifeS
			);
		}
	}

	/**
	 * Spawns low terrain-matched voxel dust/snow micro-puffs on combat roll, prone dive, or heavy fatigued landing.
	 */
	public void spawnTacticalMovementDust(
		double x, double y, double z,
		int dustRgb, int endRgb,
		float intensity01,
		int count
	) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z) || count <= 0) {
			return;
		}
		float s = Float.isFinite(intensity01) ? Math.clamp(intensity01, 0.15f, 1.0f) : 0.5f;
		int n = Math.clamp(count, 2, 10);
		for (int i = 0; i < n; i++) {
			double theta = (2.0 * Math.PI * i) / n + nextUnitFloat() * 0.55;
			float spd = (0.55f + 0.95f * s) * (0.65f + 0.70f * nextUnitFloat());
			float vx = (float) Math.cos(theta) * spd;
			float vz = (float) Math.sin(theta) * spd;
			float vy = 0.22f + 0.45f * s * nextUnitFloat();
			spawnBillboard(
				x + (nextUnitFloat() - 0.5f) * 0.35,
				y + 0.08 + nextUnitFloat() * 0.08,
				z + (nextUnitFloat() - 0.5f) * 0.35,
				vx, vy, vz,
				2.8f, 0.08f,
				0.09f + 0.06f * s,
				0.34f + 0.22f * s,
				(nextUnitFloat() - 0.5f) * 1.1f,
				dustRgb, endRgb,
				Math.clamp(0.28f + 0.26f * s, 0.20f, 0.58f),
				false, true,
				SpriteKind.WISP,
				0.55f + 0.45f * nextUnitFloat()
			);
		}
	}

	/**
	 * Spawns per-material small-arms impact VFX (dust, wood chips, concrete chips, metal sparks,
	 * exit splinters/blood on penetration, and surface bullet-hole decals).
	 */
	public void onWeaponBulletImpact(WeaponBulletImpact impact, SolidBlockQuery world) {
		if (impact == null) {
			return;
		}
		double[] p = impact.pos();
		float[] n = impact.normal();
		int mat = impact.materialClass();
		double floorY = p[1] - 1.0;
		if (world != null) {
			floorY = world.surfaceHeightBelow(p[0], p[1] + 0.2, p[2], 6.0).orElse(p[1] - 1.0);
		}
		boolean solidEntrySurface = hasSolidSurfaceNear(world, p[0], p[1], p[2], n[0], n[1], n[2]);
		switch (mat) {
			case 0 -> { // Glass
				spawnMaterialDust(p[0], p[1], p[2], n[0], n[1], n[2], 0xD8F0FF, 0xEEF8FF, 0.14f, 0.42f, 0.40f, 3);
				spawnMaterialChips(p[0], p[1], p[2], n[0], n[1], n[2], floorY, 0xCBE8F8, 6, 0.045f);
			}
			case 1 -> { // Foliage
				spawnMaterialDust(p[0], p[1], p[2], n[0], n[1], n[2], 0x4E7238, 0x628848, 0.14f, 0.38f, 0.45f, 2);
				spawnMaterialChips(p[0], p[1], p[2], n[0], n[1], n[2], floorY, 0x456930, 4, 0.04f);
			}
			case 2 -> { // Wood
				spawnMaterialDust(p[0], p[1], p[2], n[0], n[1], n[2], 0x9E7A54, 0xB69672, 0.15f, 0.48f, 0.55f, 3);
				spawnRisingImpactDustWisp(p[0], p[1], p[2], n[0], n[1], n[2], 0xA88862, 0xC4B094, 0.14f, 0.52f, 0.34f, 2);
				spawnMaterialChips(p[0], p[1], p[2], n[0], n[1], n[2], floorY, 0x8F683E, 6, 0.05f);
				if (solidEntrySurface) {
					addBulletHoleDecal(p[0], p[1], p[2], n[0], n[1], n[2], 2);
				}
			}
			case 3, 7 -> { // Dirt / Sand / Water
				int rgb = mat == 7 ? 0xB8D8EE : 0x7A6244;
				spawnMaterialDust(p[0], p[1], p[2], n[0], n[1], n[2], rgb, 0x9C886C, 0.18f, 0.65f, 0.65f, 4);
				if (mat == 3) {
					spawnRisingImpactDustWisp(p[0], p[1], p[2], n[0], n[1], n[2], 0x8A7456, 0xB4A286, 0.18f, 0.68f, 0.40f, 3);
				}
				spawnMaterialChips(p[0], p[1], p[2], n[0], n[1], n[2], floorY, mat == 7 ? 0xCBE6F8 : 0x5A452C, 5, 0.055f);
				if (mat == 3 && solidEntrySurface) {
					addBulletHoleDecal(p[0], p[1], p[2], n[0], n[1], n[2], 3);
				}
			}
			case 4, 5 -> { // BrickPlaster / StoneConcrete
				int dustRgb = mat == 4 ? 0xB46B54 : 0x969A9E;
				int chipRgb = mat == 4 ? 0x96523E : 0x787C82;
				spawnMaterialDust(p[0], p[1], p[2], n[0], n[1], n[2], dustRgb, 0xB2B6BA, 0.16f, 0.62f, 0.65f, 4);
				spawnRisingImpactDustWisp(
					p[0], p[1], p[2], n[0], n[1], n[2],
					mat == 4 ? 0xC2826C : 0xA6AAAE, 0xC6C8CC,
					0.16f, 0.66f, 0.38f, 3
				);
				spawnMaterialChips(p[0], p[1], p[2], n[0], n[1], n[2], floorY, chipRgb, 6, 0.048f);
				if (solidEntrySurface) {
					addBulletHoleDecal(p[0], p[1], p[2], n[0], n[1], n[2], 5);
				}
			}
			case 6 -> { // MetalArmor
				spawnSmallArmsSparkFan(p[0], p[1], p[2], n[0], n[1], n[2], 12, 7.5f);
				spawnRisingImpactDustWisp(p[0], p[1], p[2], n[0], n[1], n[2], 0x9A9EA4, 0xBEC2C8, 0.11f, 0.42f, 0.28f, 2);
				if (solidEntrySurface) {
					addBulletHoleDecal(p[0], p[1], p[2], n[0], n[1], n[2], 6);
				}
			}
			case 8 -> { // Flesh (unarmored entry impact)
				spawnMaterialDust(p[0], p[1], p[2], n[0], n[1], n[2], 0x8A0E14, 0x56080C, 0.11f, 0.38f, 0.80f, 5);
				spawnMaterialChips(p[0], p[1], p[2], n[0], n[1], n[2], floorY, 0x7E0B10, 7, 0.036f);
				if (world != null) {
					double gY = world.surfaceHeightBelow(p[0], p[1] + 0.2, p[2], 4.0).orElse(Double.NaN);
					if (Double.isFinite(gY)) {
						spawnBloodSplatter(p[0], gY + 0.014, p[2], nextUnitFloat() * (float) (Math.PI * 2.0), 0.18f, 0.24f, 0.72f);
					}
				}
			}
			default -> {
				spawnMaterialDust(p[0], p[1], p[2], n[0], n[1], n[2], 0x969A9E, 0xB2B6BA, 0.15f, 0.50f, 0.55f, 3);
				if (solidEntrySurface) {
					addBulletHoleDecal(p[0], p[1], p[2], n[0], n[1], n[2], 5);
				}
			}
		}

		// Through-and-through exit burst on reverse side of penetrated cover or flesh
		if (impact.penetrated() && impact.exitPos().isPresent()) {
			double[] ex = impact.exitPos().get();
			float exNx = -n[0];
			float exNy = -n[1];
			float exNz = -n[2];
			boolean solidExitSurface = hasSolidSurfaceNear(world, ex[0], ex[1], ex[2], exNx, exNy, exNz);
			if (mat == 2) {
				spawnMaterialDust(ex[0], ex[1], ex[2], exNx, exNy, exNz, 0x9E7A54, 0xB69672, 0.14f, 0.45f, 0.52f, 3);
				spawnMaterialChips(ex[0], ex[1], ex[2], exNx, exNy, exNz, floorY, 0x8F683E, 5, 0.048f);
				if (solidExitSurface) {
					addBulletHoleDecal(ex[0], ex[1], ex[2], exNx, exNy, exNz, 2);
				}
			} else if (mat == 8) {
				spawnMaterialDust(ex[0], ex[1], ex[2], exNx, exNy, exNz, 0x7A0C12, 0x4A060A, 0.14f, 0.46f, 0.84f, 6);
				spawnMaterialChips(ex[0], ex[1], ex[2], exNx, exNy, exNz, floorY, 0x74090E, 9, 0.042f);
				if (world != null) {
					double gY = world.surfaceHeightBelow(ex[0], ex[1] + 0.2, ex[2], 4.0).orElse(Double.NaN);
					if (Double.isFinite(gY)) {
						spawnBloodSplatter(ex[0], gY + 0.014, ex[2], nextUnitFloat() * (float) (Math.PI * 2.0), 0.26f, 0.36f, 0.84f);
					}
				}
			} else if (mat == 6) {
				spawnSmallArmsSparkFan(ex[0], ex[1], ex[2], exNx, exNy, exNz, 8, 6.0f);
				if (solidExitSurface) {
					addBulletHoleDecal(ex[0], ex[1], ex[2], exNx, exNy, exNz, 6);
				}
			} else {
				spawnMaterialDust(ex[0], ex[1], ex[2], exNx, exNy, exNz, 0x969A9E, 0xB2B6BA, 0.14f, 0.48f, 0.55f, 3);
			}
		}
	}

	/**
	 * Spawns material-specific armor impact particles (ceramic spall dust vs steel/helmet ricochet spark fan
	 * vs aramid/UHMWPE fabric puff) from {@code 0x3E ArmorImpactEvent}.
	 */
	public void onArmorImpact(ArmorImpactEvent ev) {
		if (ev == null) {
			return;
		}
		double[] p = ev.pos();
		float[] n = ev.normal();
		if (ev.outcome() == 2) {
			// Grazing ricochet off helmet dome or steel plate: bright directional spark fan!
			spawnSmallArmsSparkFan(p[0], p[1], p[2], n[0], n[1], n[2], 16, 8.8f);
		} else if (ev.material() == 3) {
			// Steel BR5 plate stop/pen: crisp hot sparks
			spawnSmallArmsSparkFan(p[0], p[1], p[2], n[0], n[1], n[2], 11, 6.8f);
		} else if (ev.material() == 2) {
			// Ceramic BR4 plate shatter: pale ceramic dust & tiny shards
			spawnMaterialDust(p[0], p[1], p[2], n[0], n[1], n[2], 0xD2D6DC, 0xEAECEF, 0.14f, 0.45f, 0.62f, 5);
			spawnSmallArmsSparkFan(p[0], p[1], p[2], n[0], n[1], n[2], 4, 4.5f);
		} else {
			// Aramid / UHMWPE fiber puff
			spawnMaterialDust(p[0], p[1], p[2], n[0], n[1], n[2], 0x8A9086, 0xB4B8AE, 0.12f, 0.36f, 0.50f, 3);
		}
	}

	/**
	 * Spawns a bright directional ricochet spark fan stretched along the reflected velocity vector.
	 */
	public void onWeaponBulletBounce(WeaponBulletBounce bounce) {
		onWeaponBulletBounce(bounce, null);
	}

	public void onWeaponBulletBounce(WeaponBulletBounce bounce, SolidBlockQuery world) {
		if (bounce == null) {
			return;
		}
		double[] p = bounce.pos();
		float[] n = bounce.normal();
		float[] nv = bounce.newVel();
		Vector3f refl = new Vector3f(finiteOrZero(nv[0]), finiteOrZero(nv[1]), finiteOrZero(nv[2]));
		if (refl.lengthSquared() < 1e-4f) {
			refl.set(n[0], n[1], n[2]);
		}
		if (refl.lengthSquared() > 1e-6f) {
			refl.normalize();
		} else {
			refl.set(0.0f, 1.0f, 0.0f);
		}
		spawnSmallArmsSparkFan(p[0], p[1], p[2], refl.x, refl.y, refl.z, 12, 9.5f);
		if (hasSolidSurfaceNear(world, p[0], p[1], p[2], n[0], n[1], n[2])) {
			addBulletHoleDecal(p[0], p[1], p[2], n[0], n[1], n[2], bounce.materialClass() == 6 ? 6 : 5);
		}
	}

	/** Guards world bullet-hole decals so impacts on moving armored NPCs/players/vehicles never leave floating marks in mid-air. */
	private static boolean hasSolidSurfaceNear(
		SolidBlockQuery world,
		double px,
		double py,
		double pz,
		float nx,
		float ny,
		float nz
	) {
		if (world == null) {
			return true;
		}
		int bx = (int) Math.floor(px - nx * 0.10);
		int by = (int) Math.floor(py - ny * 0.10);
		int bz = (int) Math.floor(pz - nz * 0.10);
		if (world.isSolid(bx, by, bz)) {
			return true;
		}
		int bx2 = (int) Math.floor(px - nx * 0.22);
		int by2 = (int) Math.floor(py - ny * 0.22);
		int bz2 = (int) Math.floor(pz - nz * 0.22);
		return world.isSolid(bx2, by2, bz2);
	}

	private void addBulletHoleDecal(double x, double y, double z, float nx, float ny, float nz, int materialClass) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)) {
			return;
		}
		pushBounded(bulletHoleDecals, new BulletHoleDecal(
			x, y, z, nx, ny, nz,
			materialClass,
			nextUnitFloat() * (float) (Math.PI * 2.0),
			BULLET_HOLE_SIZE_M,
			BULLET_HOLE_LIFETIME_S
		), MAX_BULLET_HOLES);
	}

	private void spawnMaterialDust(
		double x, double y, double z,
		float nx, float ny, float nz,
		int startRgb, int endRgb,
		float startR, float endR, float alpha, int count
	) {
		for (int i = 0; i < count; i++) {
			float sp = 0.8f + nextUnitFloat() * 1.4f;
			spawnBillboard(
				x + nx * 0.04, y + ny * 0.04, z + nz * 0.04,
				nx * sp + (nextUnitFloat() - 0.5f) * 1.1f,
				ny * sp + 0.35f + nextUnitFloat() * 0.6f,
				nz * sp + (nextUnitFloat() - 0.5f) * 1.1f,
				2.6f, 0.15f,
				startR, endR,
				(nextUnitFloat() - 0.5f) * 2.4f,
				startRgb, endRgb,
				alpha, false, false,
				SpriteKind.SMOKE,
				0.55f + nextUnitFloat() * 0.35f
			);
		}
	}

	/**
	 * Spawns subtle, buoyant surface-tinted dust wisps that gently rise and linger after a bullet/shell hit.
	 */
	private void spawnRisingImpactDustWisp(
		double x, double y, double z,
		float nx, float ny, float nz,
		int startRgb, int endRgb,
		float startR, float endR, float alpha, int count
	) {
		for (int i = 0; i < count; i++) {
			float kick = 0.25f + nextUnitFloat() * 0.45f;
			spawnBillboard(
				x + nx * 0.06 + (nextUnitFloat() - 0.5f) * 0.08,
				y + ny * 0.06 + 0.04 + nextUnitFloat() * 0.06,
				z + nz * 0.06 + (nextUnitFloat() - 0.5f) * 0.08,
				nx * kick + (nextUnitFloat() - 0.5f) * 0.36f,
				Math.max(0.0f, ny * kick) + 0.48f + nextUnitFloat() * 0.48f,
				nz * kick + (nextUnitFloat() - 0.5f) * 0.36f,
				1.35f, 0.34f + nextUnitFloat() * 0.14f,
				startR, endR + nextUnitFloat() * 0.16f,
				(nextUnitFloat() - 0.5f) * 1.2f,
				startRgb, endRgb,
				alpha, false, false,
				SpriteKind.SMOKE,
				1.25f + nextUnitFloat() * 0.85f
			);
		}
	}

	private void spawnMaterialChips(
		double x, double y, double z,
		float nx, float ny, float nz,
		double floorY, int rgb, int count, float sizeM
	) {
		for (int i = 0; i < count; i++) {
			float sp = 1.6f + nextUnitFloat() * 3.0f;
			pushBounded(dirtClods, new DirtClod(
				x + nx * 0.03, y + ny * 0.03, z + nz * 0.03,
				nx * sp + (nextUnitFloat() - 0.5f) * 2.2f,
				ny * sp + 1.0f + nextUnitFloat() * 1.8f,
				nz * sp + (nextUnitFloat() - 0.5f) * 2.2f,
				floorY,
				sizeM * (0.75f + nextUnitFloat() * 0.55f),
				(nextUnitFloat() - 0.5f) * 14.0f,
				(nextUnitFloat() - 0.5f) * 14.0f,
				(nextUnitFloat() - 0.5f) * 14.0f,
				rgb,
				0.85f + nextUnitFloat() * 0.65f
			), MAX_DIRT_CLODS);
		}
	}

	public void spawnSmallArmsSparkFan(
		double x, double y, double z,
		float dirX, float dirY, float dirZ,
		int count, float baseSpeedMps
	) {
		for (int i = 0; i < count; i++) {
			float sp = baseSpeedMps * (0.45f + nextUnitFloat() * 0.95f);
			float spread = 0.55f;
			float vx = (dirX + (nextUnitFloat() - 0.5f) * spread) * sp;
			float vy = (dirY + (nextUnitFloat() - 0.35f) * spread) * sp + 0.8f;
			float vz = (dirZ + (nextUnitFloat() - 0.5f) * spread) * sp;
			int rgb = (i & 1) == 0 ? 0xFFF2A6 : 0xFF9C2C;
			pushBounded(sparkStreaks, new SparkStreak(
				x + dirX * 0.03, y + dirY * 0.03, z + dirZ * 0.03,
				vx, vy, vz,
				0.18f + nextUnitFloat() * 0.22f,
				rgb
			), MAX_SPARKS);
		}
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

	public float computeAdaptiveBudgetScale(double distToCamM) {
		double dist = (Double.isFinite(distToCamM) && distToCamM >= 0.0) ? distToCamM : 0.0;
		float distScale;
		if (dist <= 50.0) {
			distScale = 1.0f;
		} else if (dist <= 140.0) {
			float t = (float) ((dist - 50.0) / 90.0);
			distScale = 1.0f - 0.50f * t;
		} else if (dist <= 280.0) {
			float t = (float) ((dist - 140.0) / 140.0);
			distScale = 0.50f - 0.28f * t;
		} else {
			distScale = 0.22f;
		}

		float occ = customBillboards.size() / (float) MAX_BILLBOARDS;
		float poolScale;
		if (occ <= 0.45f) {
			poolScale = 1.0f;
		} else if (occ <= 0.55f) {
			float t = (occ - 0.45f) / 0.10f;
			poolScale = 1.0f - 0.55f * t;
		} else {
			float t = Math.clamp((occ - 0.55f) / 0.35f, 0.0f, 1.0f);
			poolScale = 0.45f - 0.23f * t;
		}
		return Math.clamp(distScale * poolScale, 0.20f, 1.0f);
	}

	public void spawnBlastFlash(
		double x, double y, double z,
		float rangeM,
		float peakIntensity,
		float lifetimeS
	) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)
			|| !Float.isFinite(rangeM) || !Float.isFinite(peakIntensity) || !Float.isFinite(lifetimeS)) {
			return;
		}
		if (rangeM <= 0.5f || peakIntensity <= 0.02f || lifetimeS <= 0.01f) {
			return;
		}
		pushBounded(blastFlashes, new BlastFlash(x, y, z, rangeM, peakIntensity, lifetimeS), MAX_BLAST_FLASHES);
	}

	public void spawnShockwaveRing(
		double x, double y, double z,
		float startRadiusM,
		float endRadiusM,
		float lifetimeS,
		int baseRgb
	) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)
			|| !Float.isFinite(startRadiusM) || !Float.isFinite(endRadiusM) || !Float.isFinite(lifetimeS)) {
			return;
		}
		pushBounded(shockwaveRings, new ShockwaveRing(
			x, y, z, Math.max(0.05f, startRadiusM), Math.max(0.2f, endRadiusM), Math.max(0.05f, lifetimeS), baseRgb
		), MAX_SHOCKWAVES);
	}

	public void scheduleShahedStage2(double x, double y, double z, boolean airburst, float delayS) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)) {
			return;
		}
		pushBounded(delayedShahedBursts, new DelayedShahedBurst(x, y, z, airburst, delayS), 16);
	}

	public void spawnCraterSmolder(double x, double y, double z, float radiusM, float durationS) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)
			|| !Float.isFinite(radiusM) || !Float.isFinite(durationS)) {
			return;
		}
		if (durationS <= 0.25f) {
			return;
		}
		pushBounded(craterSmolders, new CraterSmolder(x, y, z, radiusM, durationS), MAX_CRATER_SMOLDERS);
	}

	public void onProjectileImpact(ProjectileImpact impact, SolidBlockQuery ground) {
		onProjectileImpact(impact, ground, 1.0f, 0.0, true);
	}

	public void onProjectileImpact(ProjectileImpact impact, SolidBlockQuery ground, float budgetScale) {
		onProjectileImpact(impact, ground, budgetScale, 0.0, true);
	}

	public void onProjectileImpact(
		ProjectileImpact impact,
		SolidBlockQuery ground,
		float budgetScale,
		double camDistM,
		boolean sparkableTerrain
	) {
		Objects.requireNonNull(impact, "impact");
		double[] pos = impact.pos();
		float[] n = impact.normal();
		float[] inDir = impact.inDir();
		float safeBudget = Float.isFinite(budgetScale) ? Math.clamp(budgetScale, 0.20f, 1.0f) : 1.0f;
		double safeCamDist = Double.isFinite(camDistM) ? Math.max(0.0, camDistM) : 0.0;
		float scale = impact.tntEqKg() > 0.0f
			? Sector0ParticleEmitter.computeBlastVisualScale(impact.tntEqKg())
			: (impact.caliberMm() >= 40.0f ? 1.0f : 0.65f);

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
					int puffs = Math.max(2, Math.round(Math.clamp((int) Math.round(dist / 3.8), 5, 14) * safeBudget));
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
					int puffs = Math.max(1, Math.round(Math.clamp((int) Math.round(dist / 6.5), 2, 7) * safeBudget));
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

		boolean shouldSpawnSparks = safeCamDist <= 96.0
			&& (impact.hitVehicleId().isPresent()
				|| impact.tntEqKg() > 0.0f
				|| impact.kind() == ImpactKind.TERRAIN_BLAST
				|| impact.kind() == ImpactKind.RICOCHET
				|| impact.kind() == ImpactKind.BLOWOUT
				|| impact.kind() == ImpactKind.TURRET_TOSS
				|| sparkableTerrain);
		if (shouldSpawnSparks) {
			// Explosive non-penetrations on thick armor (e.g. 155mm HE) get full warhead spark scaling.
			ImpactKind sparkKind = (impact.kind() == ImpactKind.NON_PENETRATION && impact.tntEqKg() > 0.0f)
				? ImpactKind.PENETRATION
				: impact.kind();
			spawnDirectionalImpactSparks(
				pos[0], pos[1], pos[2],
				n[0], n[1], n[2],
				inDir[0], inDir[1], inDir[2],
				sparkKind,
				scale,
				safeBudget
			);
		}

		boolean groundExplosive = (impact.tntEqKg() > 0.0f && impact.hitVehicleId().isEmpty())
			|| impact.kind() == ImpactKind.TERRAIN_BLAST
			|| impact.kind() == ImpactKind.BLOWOUT
			|| impact.kind() == ImpactKind.TURRET_TOSS;
		if (groundExplosive && impact.kind() != ImpactKind.RICOCHET) {
			double ry = pos[1] + 0.08;
			if (ground != null) {
				OptionalDouble gy = ground.surfaceHeightBelow(pos[0], pos[1] + 0.6, pos[2], 2.5);
				if (gy.isPresent()) {
					ry = gy.getAsDouble() + 0.08;
				}
			}
			float effScale = impact.kind() == ImpactKind.TERRAIN_BLAST && impact.tntEqKg() <= 0.0f ? 1.15f : scale;
			float endR = (impact.kind() == ImpactKind.TURRET_TOSS || impact.kind() == ImpactKind.BLOWOUT)
				? Math.max(6.8f, 4.6f * effScale)
				: Math.clamp(4.6f * effScale, 3.0f, 11.5f);
			float ringLife = Math.clamp(0.34f + 0.08f * effScale, 0.34f, 0.55f);
			int rgb = impact.kind() == ImpactKind.TERRAIN_BLAST || impact.tntEqKg() > 0.0f ? 0xFFC882 : 0xFF9642;
			pushBounded(shockwaveRings, new ShockwaveRing(
				pos[0], ry, pos[2], 0.55f * effScale, endR, ringLife, rgb
			), MAX_SHOCKWAVES);
		}
	}

	public void spawnImpactSparks(
		double x, double y, double z,
		float nx, float ny, float nz,
		ImpactKind kind
	) {
		spawnDirectionalImpactSparks(x, y, z, nx, ny, nz, -nx, -ny, -nz, kind, 1.0f, 1.0f);
	}

	public void spawnDirectionalImpactSparks(
		double x, double y, double z,
		float nx, float ny, float nz,
		float inX, float inY, float inZ,
		ImpactKind kind,
		float scale,
		float budgetScale
	) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)) {
			return;
		}
		float safeScale = Float.isFinite(scale) ? Math.clamp(scale, 0.50f, 2.50f) : 1.0f;
		float safeBudget = Float.isFinite(budgetScale) ? Math.clamp(budgetScale, 0.20f, 1.0f) : 1.0f;
		Vector3f normal = new Vector3f(finiteOrZero(nx), finiteOrZero(ny), finiteOrZero(nz));
		if (normal.lengthSquared() < 1e-6f) {
			normal.set(0.0f, 1.0f, 0.0f);
		} else {
			normal.normalize();
		}
		Vector3f refUp = Math.abs(normal.y) > 0.92f ? new Vector3f(1.0f, 0.0f, 0.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f tangentA = normal.cross(refUp, new Vector3f()).normalize();
		Vector3f tangentB = normal.cross(tangentA, new Vector3f()).normalize();

		Vector3f inDir = new Vector3f(finiteOrZero(inX), finiteOrZero(inY), finiteOrZero(inZ));
		if (inDir.lengthSquared() < 1e-6f) {
			inDir.set(-normal.x, -normal.y, -normal.z);
		} else {
			inDir.normalize();
		}

		if (kind == ImpactKind.RICOCHET) {
			float inDotN = Math.min(inDir.dot(normal), 0.0f);
			Vector3f tangent = new Vector3f(
				inDir.x - normal.x * inDotN,
				inDir.y - normal.y * inDotN,
				inDir.z - normal.z * inDotN
			);
			if (tangent.lengthSquared() < 1e-4f) {
				tangent.set(tangentA);
			} else {
				tangent.normalize();
			}
			Vector3f reflected = new Vector3f(
				inDir.x - 2.0f * inDotN * normal.x,
				inDir.y - 2.0f * inDotN * normal.y,
				inDir.z - 2.0f * inDotN * normal.z
			);
			if (reflected.lengthSquared() < 1e-4f) {
				reflected.set(normal);
			} else {
				reflected.normalize();
			}
			Vector3f side = normal.cross(tangent, new Vector3f());
			if (side.lengthSquared() < 1e-4f) {
				side.set(tangentB);
			} else {
				side.normalize();
			}
			Vector3f deflected = new Vector3f(
				reflected.x * 0.65f + tangent.x * 0.35f,
				reflected.y * 0.65f + tangent.y * 0.35f,
				reflected.z * 0.65f + tangent.z * 0.35f
			);
			if (deflected.lengthSquared() < 1e-4f) {
				deflected.set(tangent);
			} else {
				deflected.normalize();
			}

			int total = Math.max(6, Math.round((28.0f + 14.0f * Math.clamp(safeScale - 0.6f, 0.0f, 1.0f)) * safeBudget));
			int whiteCount = Math.max(2, total / 5);
			for (int i = 0; i < total; i++) {
				boolean slowTangent = i < whiteCount;
				float u0 = nextUnitFloat() - 0.5f;
				float u1 = nextUnitFloat() - 0.5f;
				float u2 = nextUnitFloat();
				float dx;
				float dy;
				float dz;
				float speed;
				float life;
				int rgb;
				if (slowTangent) {
					// 20% slow white-hot tangent sparks skimming right along the scrape.
					dx = tangent.x + normal.x * (0.10f + Math.abs(u0) * 0.18f) + side.x * (u1 * 0.28f);
					dy = tangent.y + normal.y * (0.10f + Math.abs(u0) * 0.18f) + side.y * (u1 * 0.28f);
					dz = tangent.z + normal.z * (0.10f + Math.abs(u0) * 0.18f) + side.z * (u1 * 0.28f);
					speed = 7.5f + 5.5f * u2;
					life = 0.44f + 0.32f * nextUnitFloat();
					rgb = 0xFFFFEE;
				} else {
					// 80% fast orange-gold streaks concentrated along 0.65*R + 0.35*T.
					dx = deflected.x + normal.x * (u0 * 0.28f) + side.x * (u1 * 0.36f);
					dy = deflected.y + normal.y * (u0 * 0.28f) + side.y * (u1 * 0.36f);
					dz = deflected.z + normal.z * (u0 * 0.28f) + side.z * (u1 * 0.36f);
					speed = 15.0f + 13.0f * u2;
					life = 0.30f + 0.32f * nextUnitFloat();
					rgb = (i % 4 == 0) ? 0xFFE898 : 0xFF9224;
				}
				float invLen = 1.0f / (float) Math.max(Math.sqrt(dx * dx + dy * dy + dz * dz), 1e-4);
				pushBounded(sparkStreaks, new SparkStreak(
					x, y, z,
					dx * invLen * speed, dy * invLen * speed, dz * invLen * speed,
					life, rgb
				), MAX_SPARKS);
			}
			return;
		}

		int baseCount = switch (kind) {
			case TURRET_TOSS -> 36;
			case TERRAIN_BLAST -> Math.clamp(Math.round(14.0f + 10.0f * safeScale), 14, 32);
			case PENETRATION, BLOWOUT -> Math.clamp(Math.round(18.0f + 6.0f * safeScale), 18, 30);
			case NON_PENETRATION -> 10;
			case RICOCHET -> 28;
		};
		int count = Math.max(3, Math.round(baseCount * safeBudget));
		float minSpeed = kind == ImpactKind.TURRET_TOSS ? 10.0f : (kind == ImpactKind.TERRAIN_BLAST ? 9.5f : 8.5f);
		float maxSpeed = kind == ImpactKind.TURRET_TOSS ? 26.0f : (kind == ImpactKind.TERRAIN_BLAST ? 22.0f * Math.min(safeScale, 1.35f) : 19.5f);
		float coneSpread = kind == ImpactKind.TURRET_TOSS ? 1.15f : 0.78f;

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
		// Keep tall tapered ejecta spires upright (+/-6 deg) so they never pinwheel sideways or upside-down.
		float initSpin = spriteKind == SpriteKind.EJECTA_PLUME
			? (nextUnitFloat() - 0.5f) * 0.20f
			: nextUnitFloat() * (float) (Math.PI * 2.0);
		float safeSpinRate = spriteKind == SpriteKind.EJECTA_PLUME ? 0.0f : finiteOrZero(spinRateRadPerS);
		pushBounded(customBillboards, new CustomBillboard(
			x, y, z,
			finiteOrZero(vx), finiteOrZero(vy), finiteOrZero(vz),
			finiteOrZero(dragPerS), finiteOrZero(buoyancyMps2),
			finiteOrZero(startRadiusM), finiteOrZero(endRadiusM),
			initSpin, safeSpinRate,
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
		spawnSpark(x, y, z, vx, vy, vz, lifetimeS, coreRgb, 1.0f);
	}

	public void spawnSpark(
		double x, double y, double z,
		float vx, float vy, float vz,
		float lifetimeS, int coreRgb, float sizeScale
	) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)) {
			return;
		}
		pushBounded(sparkStreaks, new SparkStreak(
			x, y, z,
			finiteOrZero(vx), finiteOrZero(vy), finiteOrZero(vz),
			Math.max(0.04f, lifetimeS), coreRgb, sizeScale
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

		Iterator<BlastFlash> blastFlashIt = blastFlashes.iterator();
		while (blastFlashIt.hasNext()) {
			BlastFlash bf = blastFlashIt.next();
			bf.ageS += dt;
			if (bf.ageS >= bf.lifetimeS) {
				blastFlashIt.remove();
			}
		}

		Iterator<CraterSmolder> smolderIt = craterSmolders.iterator();
		while (smolderIt.hasNext()) {
			CraterSmolder sm = smolderIt.next();
			sm.ageS += dt;
			if (sm.ageS >= sm.durationS) {
				smolderIt.remove();
				continue;
			}
			if (world != null) {
				// Resettle onto newly excavated crater floors (up to 6 blocks below); prune over deep void.
				OptionalDouble floor = world.surfaceHeightBelow(sm.x, sm.y + 0.25, sm.z, 6.0);
				if (floor.isEmpty()) {
					smolderIt.remove();
					continue;
				}
				sm.y = floor.getAsDouble() + 0.05;
			}
			sm.emitCooldownS -= dt;
			if (sm.emitCooldownS <= 0.0f) {
				sm.emitCooldownS += 0.45f;
				if (customBillboards.size() < (MAX_BILLBOARDS * 85) / 100) {
					double ox = (nextUnitFloat() - 0.5f) * sm.radiusM;
					double oz = (nextUnitFloat() - 0.5f) * sm.radiusM;
					spawnBillboard(
						sm.x + ox, sm.y + 0.18, sm.z + oz,
						(nextUnitFloat() - 0.5f) * 0.35f,
						0.55f + nextUnitFloat() * 0.45f,
						(nextUnitFloat() - 0.5f) * 0.35f,
						0.75f, 0.22f,
						0.34f + nextUnitFloat() * 0.14f,
						1.40f + nextUnitFloat() * 0.48f,
						(nextUnitFloat() - 0.5f) * 0.65f,
						0x625E5A, 0x7E7A76,
						0.42f, false, sm.ageS < sm.durationS * 0.55f,
						SpriteKind.WISP,
						2.6f + nextUnitFloat() * 1.2f
					);
				}
			}
		}

		Iterator<DelayedShahedBurst> delayedIt = delayedShahedBursts.iterator();
		while (delayedIt.hasNext()) {
			DelayedShahedBurst db = delayedIt.next();
			db.ageS += dt;
			if (db.ageS >= db.delayS) {
				delayedIt.remove();
				emitShahedStage2Expansion(db);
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

		Iterator<SmallArmsVaporTrail> vaporIt = smallArmsVaporTrails.iterator();
		while (vaporIt.hasNext()) {
			SmallArmsVaporTrail vt = vaporIt.next();
			vt.ageS += dt;
			if (vt.ageS >= vt.lifetimeS) {
				vaporIt.remove();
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
			if (tm.ageS >= tm.lifetimeS
				|| !hasFootprintSupportBelow(world, tm.x, tm.y, tm.z, tm.yawRad, tm.widthM * 0.5f, tm.lengthM * 0.5f)) {
				trackIt.remove();
			}
		}

		Iterator<BloodDecal> bloodIt = bloodDecals.iterator();
		while (bloodIt.hasNext()) {
			BloodDecal bd = bloodIt.next();
			bd.ageS += dt;
			if (bd.ageS >= bd.lifetimeS
				|| !hasFootprintSupportBelow(world, bd.x, bd.y, bd.z, bd.yawRad, bd.currentRadiusX(0.0f), bd.currentRadiusZ(0.0f))) {
				bloodIt.remove();
			}
		}

		Iterator<BulletHoleDecal> holeIt = bulletHoleDecals.iterator();
		while (holeIt.hasNext()) {
			BulletHoleDecal bh = holeIt.next();
			bh.ageS += dt;
			if (bh.ageS >= bh.lifetimeS) {
				holeIt.remove();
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

	private void emitShahedStage2Expansion(DelayedShahedBurst db) {
		// ~30 m billowing mushroom crown, soot stem & incandescent ember tongues (~22 s cloud persistence).
		int capCount = 18;
		for (int i = 0; i < capCount; i++) {
			double theta = (2.0 * Math.PI * i) / capCount + (nextUnitFloat() - 0.5) * 0.25;
			float rOff = 1.6f + nextUnitFloat() * 4.2f;
			float rSpd = 3.6f + nextUnitFloat() * 4.8f;
			float upSpd = 3.8f + nextUnitFloat() * 4.6f;
			boolean ember = i < 5;
			int startRgb = ember ? 0x9C4418 : ((i & 1) == 0 ? 0x1E1C1A : 0x36322E);
			float lifeS = 18.5f + nextUnitFloat() * 5.0f;
			spawnBillboard(
				db.x + Math.cos(theta) * rOff,
				db.y + 1.8 + nextUnitFloat() * 3.5,
				db.z + Math.sin(theta) * rOff,
				(float) Math.cos(theta) * rSpd,
				upSpd,
				(float) Math.sin(theta) * rSpd,
				0.52f, 0.62f,
				2.6f + nextUnitFloat() * 0.9f,
				7.8f + nextUnitFloat() * 3.8f,
				(nextUnitFloat() - 0.5f) * 0.75f,
				startRgb, 0x524E4A,
				0.84f, false, true,
				SpriteKind.SMOKE,
				lifeS
			);
		}
		for (int i = 0; i < 8; i++) {
			double theta = (2.0 * Math.PI * i) / 8.0 + nextUnitFloat() * 0.3;
			float rSpd = 2.2f + nextUnitFloat() * 3.2f;
			spawnBillboard(
				db.x + Math.cos(theta) * 1.8,
				db.y + 1.4 + nextUnitFloat() * 2.6,
				db.z + Math.sin(theta) * 1.8,
				(float) Math.cos(theta) * rSpd,
				4.8f + nextUnitFloat() * 4.2f,
				(float) Math.sin(theta) * rSpd,
				0.95f, 1.45f,
				1.6f + nextUnitFloat() * 0.6f,
				4.8f + nextUnitFloat() * 1.8f,
				(nextUnitFloat() - 0.5f) * 1.8f,
				0xFFD452, 0xD82E08,
				0.88f, true, true,
				SpriteKind.VOXEL_FLAME,
				0.85f + nextUnitFloat() * 0.55f
			);
		}
		if (!db.airburst) {
			for (int i = 0; i < 16; i++) {
				double theta = (2.0 * Math.PI * i) / 16.0;
				float spd = 5.0f + nextUnitFloat() * 8.0f;
				spawnSpark(
					db.x + Math.cos(theta) * 2.2,
					db.y + 2.4,
					db.z + Math.sin(theta) * 2.2,
					(float) Math.cos(theta) * spd,
					6.5f + nextUnitFloat() * 6.5f,
					(float) Math.sin(theta) * spd,
					0.95f + nextUnitFloat() * 0.55f,
					(i & 1) == 0 ? 0xFFF2AA : 0xFF7B1C
				);
			}
		}
	}

	public boolean isEmpty() {
		return !hasAdditiveEffects()
			&& trackMarks.isEmpty()
			&& bloodDecals.isEmpty()
			&& bulletHoleDecals.isEmpty()
			&& customBillboards.isEmpty()
			&& dirtClods.isEmpty()
			&& blastFlashes.isEmpty()
			&& craterSmolders.isEmpty()
			&& delayedShahedBursts.isEmpty();
	}

	public boolean hasAdditiveEffects() {
		return !muzzleFlashes.isEmpty()
			|| !shockwaveRings.isEmpty()
			|| !sparkStreaks.isEmpty()
			|| !blowoutJets.isEmpty()
			|| !instantTracers.isEmpty()
			|| !smallArmsVaporTrails.isEmpty();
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

	public List<SmallArmsVaporTrail> smallArmsVaporTrails() {
		return List.copyOf(smallArmsVaporTrails);
	}

	public List<TrackMark> trackMarks() {
		return List.copyOf(trackMarks);
	}

	public List<BloodDecal> bloodDecals() {
		return List.copyOf(bloodDecals);
	}

	public List<BulletHoleDecal> bulletHoleDecals() {
		return List.copyOf(bulletHoleDecals);
	}

	public List<CustomBillboard> customBillboards() {
		return List.copyOf(customBillboards);
	}

	public List<DirtClod> dirtClods() {
		return List.copyOf(dirtClods);
	}

	public List<BlastFlash> blastFlashes() {
		return List.copyOf(blastFlashes);
	}

	public int craterSmolderCount() {
		return craterSmolders.size();
	}

	public void clear() {
		muzzleFlashes.clear();
		shockwaveRings.clear();
		sparkStreaks.clear();
		blowoutJets.clear();
		instantTracers.clear();
		smallArmsVaporTrails.clear();
		trackMarks.clear();
		bloodDecals.clear();
		bulletHoleDecals.clear();
		bloodyTrackByKey.clear();
		customBillboards.clear();
		dirtClods.clear();
		blastFlashes.clear();
		craterSmolders.clear();
		delayedShahedBursts.clear();
		recentShotOrigins.clear();
	}

	/**
	 * Verifies that both the center and all four inset footprint corners rest on solid terrain at
	 * {@code by = floor(y - 0.10)} (and that the center is not buried inside a block at {@code by + 1}),
	 * so treads and blood smears never overhang freshly carved crater edges.
	 */
	private static boolean hasFootprintSupportBelow(
		SolidBlockQuery world,
		double x,
		double y,
		double z,
		float yawRad,
		float halfX,
		float halfZ
	) {
		if (world == null) {
			return true;
		}
		int by = (int) Math.floor(y - 0.10);
		int cbx = (int) Math.floor(x);
		int cbz = (int) Math.floor(z);
		if (!world.isSolid(cbx, by, cbz) || world.isSolid(cbx, by + 1, cbz)) {
			return false;
		}
		float hx = Math.max(0.0f, halfX) * 0.94f;
		float hz = Math.max(0.0f, halfZ) * 0.94f;
		if (hx < 1e-3f && hz < 1e-3f) {
			return true;
		}
		double fx = Math.sin(yawRad);
		double fz = Math.cos(yawRad);
		double rx = -fz;
		double rz = fx;
		return world.isSolid((int) Math.floor(x - rx * hx - fx * hz), by, (int) Math.floor(z - rz * hx - fz * hz))
			&& world.isSolid((int) Math.floor(x + rx * hx - fx * hz), by, (int) Math.floor(z + rz * hx - fz * hz))
			&& world.isSolid((int) Math.floor(x + rx * hx + fx * hz), by, (int) Math.floor(z + rz * hx + fz * hz))
			&& world.isSolid((int) Math.floor(x - rx * hx + fx * hz), by, (int) Math.floor(z - rz * hx + fz * hz));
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

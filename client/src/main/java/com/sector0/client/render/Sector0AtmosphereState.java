package com.sector0.client.render;

import com.sector0.client.render.Sector0ShaderConfig.ShaderTier;

/**
 * Pure-Java per-frame atmosphere, solar kinematics, weather/biome smoothing, combat intensity,
 * shockwave refraction ring, water ripple, and optics attenuation state.
 */
public final class Sector0AtmosphereState {
	public static final int MAX_SHOCK_RINGS = 4;
	public static final int MAX_WATER_RIPPLES = 8;

	private static final float WETNESS_BUILD_RATE = 1.0f / 8.0f;
	private static final float WETNESS_DRY_RATE = 1.0f / 25.0f;
	private static final float BIOME_SMOOTH_RATE = 1.6f;
	private static final float SKY_EXPOSURE_SMOOTH_RATE = 1.35f;
	private static final float COMBAT_HAZE_DRY_DECAY = 1.0f / 14.0f;
	private static final float COMBAT_HAZE_WET_DECAY = 1.0f / 7.0f;
	private static final float BLAST_VEIL_DECAY = 1.0f / 4.5f;
	private static final float SHOCK_RING_SPEED_MPS = 88.0f;

	public record OpticsProfile(
		float scopeAtten01,
		float vignetteScale,
		float glareScale,
		float rainBeadsScale,
		boolean allowWaterOverlay,
		boolean allowAmbientMotes,
		boolean suppressFog
	) {
		public static final OpticsProfile NORMAL_ON_FOOT = new OpticsProfile(
			1.0f, 1.0f, 1.0f, 1.0f, true, true, false
		);
		public static final OpticsProfile SUPPRESSED = new OpticsProfile(
			0.0f, 0.0f, 0.0f, 0.0f, false, false, true
		);
	}

	public static final class ShockRing {
		public double x, y, z;
		public float ageS;
		public float maxAgeS;
		public float maxRadiusM;
		public float peakStrength;
		public boolean active;

		void reset() {
			active = false;
			ageS = 0.0f;
			maxAgeS = 0.0f;
			maxRadiusM = 0.0f;
			peakStrength = 0.0f;
		}

		public float currentRadiusM() {
			return Math.min(maxRadiusM, 0.8f + ageS * SHOCK_RING_SPEED_MPS);
		}

		public float currentStrength() {
			if (!active || maxAgeS <= 1e-4f) {
				return 0.0f;
			}
			float t = Math.clamp(ageS / maxAgeS, 0.0f, 1.0f);
			float fade = (1.0f - t) * (1.0f - t);
			return peakStrength * fade;
		}
	}

	public static final class WaterRipple {
		public double x, y, z;
		public float ageS;
		public float maxAgeS;
		public float maxRadiusM;
		public float strength;
		public boolean active;

		void reset() {
			active = false;
			ageS = 0.0f;
			maxAgeS = 0.0f;
			maxRadiusM = 0.0f;
			strength = 0.0f;
		}

		public float currentRadiusM() {
			if (!active || maxAgeS <= 1e-4f) {
				return 0.0f;
			}
			float t = Math.clamp(ageS / maxAgeS, 0.0f, 1.0f);
			return 0.25f + t * maxRadiusM;
		}

		public float currentStrength() {
			if (!active || maxAgeS <= 1e-4f) {
				return 0.0f;
			}
			float t = Math.clamp(ageS / maxAgeS, 0.0f, 1.0f);
			return strength * (1.0f - t) * (1.0f - t);
		}
	}

	private static final Sector0AtmosphereState SHARED = new Sector0AtmosphereState();

	private float sunDirX;
	private float sunDirY = 1.0f;
	private float sunDirZ;
	private float moonDirX;
	private float moonDirY = -1.0f;
	private float moonDirZ;
	private float sunElevation = 1.0f;
	private float goldenHour01;

	private float skyR = 0.52f;
	private float skyG = 0.68f;
	private float skyB = 0.92f;
	private float horizonR = 0.72f;
	private float horizonG = 0.80f;
	private float horizonB = 0.92f;
	private float sunColR = 1.00f;
	private float sunColG = 0.96f;
	private float sunColB = 0.88f;

	private float rainLevel01;
	private float thunderLevel01;
	private float snow01;
	private float liquidRain01;
	private float wetness01;
	private float arid01;
	private float lightningFlash01;
	private float skyExposure01 = 1.0f;
	private float windX = 0.25f;
	private float windZ = 0.12f;
	private float windClockS;

	private float cameraWorldY = 64.0f;
	private float smoothedLocalGroundY = 64.0f;
	private float groundMistBaseY = 63.0f;
	private boolean groundInitialized;

	private float combatHaze01;
	private float blastDustVeil01;

	private final ShockRing[] shockRings = new ShockRing[MAX_SHOCK_RINGS];
	private final WaterRipple[] waterRipples = new WaterRipple[MAX_WATER_RIPPLES];

	public Sector0AtmosphereState() {
		for (int i = 0; i < MAX_SHOCK_RINGS; i++) {
			shockRings[i] = new ShockRing();
		}
		for (int i = 0; i < MAX_WATER_RIPPLES; i++) {
			waterRipples[i] = new WaterRipple();
		}
	}

	public static Sector0AtmosphereState shared() {
		return SHARED;
	}

	public void reset() {
		sunDirX = 0.0f;
		sunDirY = 1.0f;
		sunDirZ = 0.0f;
		moonDirX = 0.0f;
		moonDirY = -1.0f;
		moonDirZ = 0.0f;
		sunElevation = 1.0f;
		goldenHour01 = 0.0f;
		skyR = 0.52f;
		skyG = 0.68f;
		skyB = 0.92f;
		horizonR = 0.72f;
		horizonG = 0.80f;
		horizonB = 0.92f;
		sunColR = 1.00f;
		sunColG = 0.96f;
		sunColB = 0.88f;
		rainLevel01 = 0.0f;
		thunderLevel01 = 0.0f;
		snow01 = 0.0f;
		liquidRain01 = 0.0f;
		wetness01 = 0.0f;
		arid01 = 0.0f;
		lightningFlash01 = 0.0f;
		skyExposure01 = 1.0f;
		windX = 0.25f;
		windZ = 0.12f;
		windClockS = 0.0f;
		cameraWorldY = 64.0f;
		smoothedLocalGroundY = 64.0f;
		groundMistBaseY = 63.0f;
		groundInitialized = false;
		combatHaze01 = 0.0f;
		blastDustVeil01 = 0.0f;
		for (ShockRing r : shockRings) {
			r.reset();
		}
		for (WaterRipple r : waterRipples) {
			r.reset();
		}
	}

	public static float computeGroundMistBaseY(float seaLevelY, float localGroundY) {
		float sea = Float.isFinite(seaLevelY) ? seaLevelY : 63.0f;
		float gnd = Float.isFinite(localGroundY) ? localGroundY : sea;
		return Math.min(sea, gnd);
	}

	public static OpticsProfile resolveOpticsProfile(
		ShaderTier tier,
		boolean irisActive,
		boolean flirActive,
		boolean nvgActive,
		boolean uavActive,
		boolean strategicActive,
		boolean scopeAdsActive,
		boolean tankDayOpticActive,
		boolean enclosedInVehicle
	) {
		if (tier == null || tier == ShaderTier.OFF || irisActive || flirActive || nvgActive || uavActive || strategicActive) {
			return OpticsProfile.SUPPRESSED;
		}
		if (scopeAdsActive) {
			return new OpticsProfile(0.30f, 0.0f, 0.30f, 0.0f, true, true, false);
		}
		if (tankDayOpticActive) {
			return new OpticsProfile(0.35f, 0.0f, 0.35f, 0.0f, true, true, false);
		}
		float rainBeads = enclosedInVehicle ? 0.0f : 1.0f;
		return new OpticsProfile(1.0f, 1.0f, 1.0f, rainBeads, true, true, false);
	}

	public void stepEnvironment(
		float rawDtS,
		float rawSunAngleRad,
		float rawMoonAngleRad,
		float rawSkyR, float rawSkyG, float rawSkyB,
		float rawSunriseR, float rawSunriseG, float rawSunriseB, float rawSunriseA,
		float rawRainLevel,
		float rawThunderLevel,
		boolean isSnowBiome,
		boolean isAridBiome,
		int skyFlashTicks,
		float rawSkyExposure01,
		float rawCameraWorldY,
		float rawSeaLevelY,
		float rawLocalGroundY
	) {
		float dt = sanitizeFinite(rawDtS, 0.016f, 0.001f, 0.25f);
		float sunA = Float.isFinite(rawSunAngleRad) ? rawSunAngleRad : 0.0f;
		float moonA = Float.isFinite(rawMoonAngleRad) ? rawMoonAngleRad : (sunA + (float) Math.PI);

		// Verified against MC 26.4 SkyRenderer.renderSunMoonAndStars: rotateY(-90deg) * rotateX(angle) * (0, 1, 0)
		sunDirX = -(float) Math.sin(sunA);
		sunDirY = (float) Math.cos(sunA);
		sunDirZ = 0.0f;
		moonDirX = -(float) Math.sin(moonA);
		moonDirY = (float) Math.cos(moonA);
		moonDirZ = 0.0f;
		sunElevation = Math.clamp(sunDirY, -1.0f, 1.0f);

		// Broad golden-hour envelope centered on the horizon so early dawn and deep sunset stay vivid until full dusk.
		float ghDist = Math.abs(sunElevation) / 0.38f;
		goldenHour01 = Math.clamp(1.0f - ghDist * ghDist, 0.0f, 1.0f);
		goldenHour01 = goldenHour01 * (0.55f + 0.45f * goldenHour01);

		float rain = sanitizeFinite(rawRainLevel, 0.0f, 0.0f, 1.0f);
		float thunder = sanitizeFinite(rawThunderLevel, 0.0f, 0.0f, 1.0f);
		float targetSkyExp = sanitizeFinite(rawSkyExposure01, 1.0f, 0.0f, 1.0f);
		float smoothExp = 1.0f - (float) Math.exp(-dt * SKY_EXPOSURE_SMOOTH_RATE);
		skyExposure01 = Math.clamp(lerp(skyExposure01, targetSkyExp, smoothExp), 0.0f, 1.0f);

		float smoothBiome = 1.0f - (float) Math.exp(-dt * BIOME_SMOOTH_RATE);
		rainLevel01 = rain;
		thunderLevel01 = thunder;
		float targetSnow = isSnowBiome ? rain : 0.0f;
		snow01 = Math.clamp(lerp(snow01, targetSnow, smoothBiome), 0.0f, 1.0f);
		liquidRain01 = Math.clamp(rain * (1.0f - snow01), 0.0f, 1.0f);

		float targetArid = (isAridBiome && rain < 0.25f && !isSnowBiome) ? 1.0f : 0.0f;
		arid01 = Math.clamp(lerp(arid01, targetArid, smoothBiome), 0.0f, 1.0f);

		// Wetness builds during outdoor liquid rain and dries gradually; shelters stay dry
		float outdoorWetTarget = (skyExposure01 < 0.15f) ? 0.0f : (liquidRain01 * skyExposure01);
		if (outdoorWetTarget > wetness01) {
			wetness01 = Math.min(outdoorWetTarget, wetness01 + dt * WETNESS_BUILD_RATE);
		} else {
			float dryRate = (skyExposure01 < 0.15f) ? (WETNESS_DRY_RATE * 6.0f) : WETNESS_DRY_RATE;
			wetness01 = Math.max(outdoorWetTarget, wetness01 - dt * dryRate);
		}
		wetness01 = Math.clamp(wetness01, 0.0f, 1.0f);

		if (skyFlashTicks > 0) {
			lightningFlash01 = 1.0f;
		} else {
			lightningFlash01 *= (float) Math.exp(-dt * 7.5f);
			if (lightningFlash01 < 0.002f) {
				lightningFlash01 = 0.0f;
			}
		}

		// Real sky & horizon colors smoothly adapted so crossing indoor/outdoor thresholds never snaps grading.
		float targetSkyR = sanitizeFinite(rawSkyR, 0.52f, 0.0f, 1.0f);
		float targetSkyG = sanitizeFinite(rawSkyG, 0.68f, 0.0f, 1.0f);
		float targetSkyB = sanitizeFinite(rawSkyB, 0.92f, 0.0f, 1.0f);
		if (!groundInitialized) {
			skyR = targetSkyR;
			skyG = targetSkyG;
			skyB = targetSkyB;
		} else {
			skyR = Math.clamp(lerp(skyR, targetSkyR, smoothExp), 0.0f, 1.0f);
			skyG = Math.clamp(lerp(skyG, targetSkyG, smoothExp), 0.0f, 1.0f);
			skyB = Math.clamp(lerp(skyB, targetSkyB, smoothExp), 0.0f, 1.0f);
		}
		float srR = sanitizeFinite(rawSunriseR, 0.95f, 0.0f, 1.0f);
		float srG = sanitizeFinite(rawSunriseG, 0.52f, 0.0f, 1.0f);
		float srB = sanitizeFinite(rawSunriseB, 0.26f, 0.0f, 1.0f);
		float srA = sanitizeFinite(rawSunriseA, 0.0f, 0.0f, 1.0f);
		float horizonSunset = Math.clamp(Math.max(srA * 0.85f, goldenHour01 * (1.0f - rain * 0.7f) * 0.65f), 0.0f, 0.90f);

		float baseHorR = lerp(skyR, 0.78f, 0.35f);
		float baseHorG = lerp(skyG, 0.84f, 0.35f);
		float baseHorB = lerp(skyB, 0.92f, 0.35f);
		horizonR = Math.clamp(lerp(baseHorR, srR, horizonSunset), 0.02f, 1.0f);
		horizonG = Math.clamp(lerp(baseHorG, srG, horizonSunset), 0.02f, 1.0f);
		horizonB = Math.clamp(lerp(baseHorB, srB, horizonSunset), 0.03f, 1.0f);

		// Direct celestial color: distinct fresh rose-champagne dawn (+X) vs warm amber-copper evening (-X) vs silver moon.
		float day01 = smoothstep(-0.28f, -0.06f, sunElevation);
		float dawn01 = smoothstep(-0.15f, 0.15f, sunDirX);
		float ghR = lerp(1.00f, 1.00f, dawn01);
		float ghG = lerp(0.62f, 0.80f, dawn01);
		float ghB = lerp(0.28f, 0.66f, dawn01);
		float daySunR = lerp(1.00f, ghR, goldenHour01);
		float daySunG = lerp(0.96f, ghG, goldenHour01);
		float daySunB = lerp(0.88f, ghB, goldenHour01);
		sunColR = lerp(0.46f, daySunR, day01);
		sunColG = lerp(0.58f, daySunG, day01);
		sunColB = lerp(0.82f, daySunB, day01);

		// Gently oscillating wind vector, stronger in storms and deserts
		windClockS += dt;
		float windAmp = 0.24f + 0.55f * rain + 0.45f * thunder + 0.28f * arid01;
		float windAng = 0.48f + 0.35f * (float) Math.sin(windClockS * 0.11f);
		windX = (float) Math.cos(windAng) * windAmp;
		windZ = (float) Math.sin(windAng) * windAmp;

		cameraWorldY = sanitizeFinite(rawCameraWorldY, 64.0f, -512.0f, 1024.0f);
		float seaY = sanitizeFinite(rawSeaLevelY, 63.0f, -512.0f, 1024.0f);
		float localGnd = sanitizeFinite(rawLocalGroundY, cameraWorldY, -512.0f, 1024.0f);
		if (!groundInitialized) {
			smoothedLocalGroundY = localGnd;
			groundInitialized = true;
		} else {
			smoothedLocalGroundY = lerp(smoothedLocalGroundY, localGnd, Math.min(1.0f, dt * 1.8f));
		}
		groundMistBaseY = computeGroundMistBaseY(seaY, smoothedLocalGroundY);
	}

	public void recordExplosion(
		double x, double y, double z,
		float tntEqKg,
		double camX, double camY, double camZ
	) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)
			|| !Double.isFinite(camX) || !Double.isFinite(camY) || !Double.isFinite(camZ)
			|| !Float.isFinite(tntEqKg) || tntEqKg <= 0.05f) {
			return;
		}
		double dx = x - camX;
		double dy = y - camY;
		double dz = z - camZ;
		float dist = (float) Math.sqrt(dx * dx + dy * dy + dz * dz);
		float scale = Math.clamp((float) Math.cbrt(tntEqKg / 2.0), 0.35f, 2.5f);

		if (dist < 95.0f) {
			float prox = 1.0f - dist / 95.0f;
			float damp = 1.0f - 0.45f * wetness01;
			combatHaze01 = Math.clamp(combatHaze01 + prox * prox * 0.38f * scale * damp, 0.0f, 1.0f);
		}
		if (dist < 42.0f) {
			float closeProx = 1.0f - dist / 42.0f;
			blastDustVeil01 = Math.clamp(blastDustVeil01 + closeProx * 0.42f * scale, 0.0f, 1.0f);
		}
		if (tntEqKg >= 1.5f && dist < 160.0f) {
			float maxR = Math.clamp(10.0f + scale * 11.0f, 12.0f, 38.0f);
			float maxAge = Math.clamp(maxR / SHOCK_RING_SPEED_MPS + 0.14f, 0.24f, 0.58f);
			float strength = Math.clamp(0.45f + 0.25f * scale, 0.45f, 1.0f) * Math.clamp(1.0f - dist / 165.0f, 0.2f, 1.0f);
			spawnShockRing(x, y, z, maxR, maxAge, strength);
		}
	}

	public void recordCannonShot(
		double x, double y, double z,
		float caliberMm,
		double camX, double camY, double camZ
	) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)
			|| !Double.isFinite(camX) || !Double.isFinite(camY) || !Double.isFinite(camZ)
			|| !Float.isFinite(caliberMm) || caliberMm < 20.0f) {
			return;
		}
		double dx = x - camX;
		double dy = y - camY;
		double dz = z - camZ;
		float dist = (float) Math.sqrt(dx * dx + dy * dy + dz * dz);
		if (dist < 65.0f) {
			float prox = 1.0f - dist / 65.0f;
			float weight = caliberMm >= 100.0f ? 0.18f : 0.04f;
			combatHaze01 = Math.clamp(combatHaze01 + prox * weight * (1.0f - 0.4f * wetness01), 0.0f, 1.0f);
		}
		if (caliberMm >= 100.0f && dist < 85.0f) {
			float strength = 0.55f * Math.clamp(1.0f - dist / 90.0f, 0.2f, 1.0f);
			spawnShockRing(x, y, z, 14.0f, 0.24f, strength);
		}
	}

	public void recordWaterRipple(double x, double y, double z, float strength, float maxRadiusM) {
		if (!Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)
			|| !Float.isFinite(strength) || strength <= 0.02f) {
			return;
		}
		int slot = -1;
		float oldestAge = -1.0f;
		for (int i = 0; i < MAX_WATER_RIPPLES; i++) {
			if (!waterRipples[i].active) {
				slot = i;
				break;
			}
			if (waterRipples[i].ageS > oldestAge) {
				oldestAge = waterRipples[i].ageS;
				slot = i;
			}
		}
		if (slot < 0) {
			return;
		}
		WaterRipple r = waterRipples[slot];
		r.x = x;
		r.y = y;
		r.z = z;
		r.ageS = 0.0f;
		r.maxRadiusM = sanitizeFinite(maxRadiusM, 3.2f, 0.8f, 12.0f);
		r.maxAgeS = Math.clamp(0.75f + r.maxRadiusM * 0.22f, 0.8f, 2.8f);
		r.strength = Math.clamp(strength, 0.05f, 1.0f);
		r.active = true;
	}

	private void spawnShockRing(double x, double y, double z, float maxRadiusM, float maxAgeS, float strength) {
		int slot = -1;
		float oldestAge = -1.0f;
		for (int i = 0; i < MAX_SHOCK_RINGS; i++) {
			if (!shockRings[i].active) {
				slot = i;
				break;
			}
			if (shockRings[i].ageS > oldestAge) {
				oldestAge = shockRings[i].ageS;
				slot = i;
			}
		}
		if (slot < 0) {
			return;
		}
		ShockRing ring = shockRings[slot];
		ring.x = x;
		ring.y = y;
		ring.z = z;
		ring.ageS = 0.0f;
		ring.maxRadiusM = maxRadiusM;
		ring.maxAgeS = maxAgeS;
		ring.peakStrength = strength;
		ring.active = true;
	}

	public void stepCombat(float rawDtS, float rawConcussion01, boolean enclosedInVehicle) {
		float dt = sanitizeFinite(rawDtS, 0.016f, 0.001f, 0.25f);
		float conc = sanitizeFinite(rawConcussion01, 0.0f, 0.0f, 1.0f);

		float hazeDecay = lerp(COMBAT_HAZE_DRY_DECAY, COMBAT_HAZE_WET_DECAY, liquidRain01);
		combatHaze01 = Math.max(0.0f, combatHaze01 - dt * hazeDecay);

		float targetConcVeil = enclosedInVehicle ? 0.0f : (conc * 0.72f);
		if (enclosedInVehicle) {
			blastDustVeil01 = Math.max(0.0f, blastDustVeil01 - dt * BLAST_VEIL_DECAY * 3.0f);
		} else {
			blastDustVeil01 = Math.max(targetConcVeil, Math.max(0.0f, blastDustVeil01 - dt * BLAST_VEIL_DECAY));
		}

		for (ShockRing ring : shockRings) {
			if (!ring.active) {
				continue;
			}
			ring.ageS += dt;
			if (ring.ageS >= ring.maxAgeS) {
				ring.reset();
			}
		}
		for (WaterRipple ripple : waterRipples) {
			if (!ripple.active) {
				continue;
			}
			ripple.ageS += dt;
			if (ripple.ageS >= ripple.maxAgeS) {
				ripple.reset();
			}
		}
	}

	public void addCombatHazeImpulse(float amount) {
		if (Float.isFinite(amount) && amount > 0.0f) {
			combatHaze01 = Math.clamp(combatHaze01 + amount * (1.0f - 0.4f * wetness01), 0.0f, 1.0f);
		}
	}

	public int activeShockRingCount() {
		int c = 0;
		for (ShockRing r : shockRings) {
			if (r.active) {
				c++;
			}
		}
		return c;
	}

	public int activeWaterRippleCount() {
		int c = 0;
		for (WaterRipple r : waterRipples) {
			if (r.active) {
				c++;
			}
		}
		return c;
	}

	public ShockRing[] shockRings() {
		return shockRings;
	}

	public WaterRipple[] waterRipples() {
		return waterRipples;
	}

	public float sunDirX() { return sunDirX; }
	public float sunDirY() { return sunDirY; }
	public float sunDirZ() { return sunDirZ; }
	public float moonDirX() { return moonDirX; }
	public float moonDirY() { return moonDirY; }
	public float moonDirZ() { return moonDirZ; }
	public float sunElevation() { return sunElevation; }
	public float goldenHour01() { return goldenHour01; }
	public float skyR() { return skyR; }
	public float skyG() { return skyG; }
	public float skyB() { return skyB; }
	public float horizonR() { return horizonR; }
	public float horizonG() { return horizonG; }
	public float horizonB() { return horizonB; }
	public float sunColR() { return sunColR; }
	public float sunColG() { return sunColG; }
	public float sunColB() { return sunColB; }
	public float rainLevel01() { return rainLevel01; }
	public float thunderLevel01() { return thunderLevel01; }
	public float snow01() { return snow01; }
	public float liquidRain01() { return liquidRain01; }
	public float wetness01() { return wetness01; }
	public float arid01() { return arid01; }
	public float lightningFlash01() { return lightningFlash01; }
	public float skyExposure01() { return skyExposure01; }
	public float windX() { return windX; }
	public float windZ() { return windZ; }
	public float cameraWorldY() { return cameraWorldY; }
	public float groundMistBaseY() { return groundMistBaseY; }
	public float combatHaze01() { return combatHaze01; }
	public float blastDustVeil01() { return blastDustVeil01; }

	private static float sanitizeFinite(float v, float fallback, float min, float max) {
		return Float.isFinite(v) ? Math.clamp(v, min, max) : fallback;
	}

	private static float lerp(float a, float b, float t) {
		return a + (b - a) * t;
	}

	private static float smoothstep(float edge0, float edge1, float x) {
		float t = Math.clamp((x - edge0) / (edge1 - edge0), 0.0f, 1.0f);
		return t * t * (3.0f - 2.0f * t);
	}
}

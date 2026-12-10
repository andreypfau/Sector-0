package com.sector0.client.vfx;

import com.sector0.client.render.Sector0AtmosphereState;
import com.sector0.client.render.Sector0AtmosphereState.OpticsProfile;
import com.sector0.client.render.Sector0ShaderConfig.ShaderTier;
import com.sector0.client.vfx.MuzzleBlastPool.SpriteKind;
import java.util.List;

/**
 * Budget-capped ambient, weather, and combat micro-VFX driver feeding {@link MuzzleBlastPool}.
 * All faint ambient motes (sunlit dust, sand wisps, snow flurries) emit as {@code OIT_ADDITIVE}
 * ({@code additive = true}, {@code hotThermal = false}) so ultra-low-alpha particles never write
 * false {@code OIT_DEPTH_BOUNDS} holes into {@code MainDepth} and never glow in FLIR thermal vision.
 */
public final class Sector0AmbientVfxController {
	private int rngState = 0x5E0A_1234;
	private int tickCounter;

	public static int ambientBudgetForTier(ShaderTier tier) {
		if (tier == null) {
			return 0;
		}
		return switch (tier) {
			case OFF -> 0;
			case LOW -> 40;
			case MEDIUM -> 96;
			case HIGH -> 140;
		};
	}

	public void tick(
		MuzzleBlastPool pool,
		Sector0AtmosphereState atm,
		OpticsProfile optics,
		ShaderTier tier,
		boolean sunRaysAndWeatherEnabled,
		double camX, double camY, double camZ,
		double localGroundY,
		boolean nearSandGround,
		List<double[]> fireOrigins
	) {
		tickCounter++;
		if (pool == null || atm == null || optics == null || !optics.allowAmbientMotes()) {
			return;
		}
		int budget = ambientBudgetForTier(tier);
		if (budget <= 0 || !sunRaysAndWeatherEnabled) {
			return;
		}
		if (!Double.isFinite(camX) || !Double.isFinite(camY) || !Double.isFinite(camZ)) {
			return;
		}
		int remaining = budget - pool.customBillboards().size();

		float skyExp = atm.skyExposure01();
		float rain = atm.liquidRain01();
		float snow = atm.snow01();
		float arid = atm.arid01();
		float wetness = atm.wetness01();
		float windX = atm.windX();
		float windZ = atm.windZ();
		float dayVis = Math.clamp((atm.sunElevation() + 0.06f) / 0.22f, 0.0f, 1.0f);

		// 1) Sunlit floating dust motes catching sunlight & godrays outdoors on clear/dry days.
		if (remaining > 0 && skyExp > 0.45f && rain < 0.22f && snow < 0.25f && dayVis > 0.15f) {
			int count = (tier == ShaderTier.HIGH ? 2 : 1);
			if (tier == ShaderTier.LOW && (tickCounter & 1) != 0) {
				count = 0;
			}
			int moteCol = atm.goldenHour01() > 0.35f ? 0xFFE6B4 : 0xF8F2DC;
			for (int i = 0; i < count && remaining > 0; i++) {
				double ox = (nextUnit() - 0.5f) * 20.0;
				double oz = (nextUnit() - 0.5f) * 20.0;
				double oy = (nextUnit() - 0.35f) * 7.5;
				pool.spawnBillboard(
					camX + ox, camY + oy, camZ + oz,
					windX * 0.45f + (nextUnit() - 0.5f) * 0.12f,
					0.04f + (nextUnit() - 0.5f) * 0.08f,
					windZ * 0.45f + (nextUnit() - 0.5f) * 0.12f,
					0.35f, 0.03f,
					0.035f, 0.075f,
					(nextUnit() - 0.5f) * 0.8f,
					moteCol, moteCol,
					(0.14f + 0.10f * atm.goldenHour01()) * dayVis,
					true, false,
					SpriteKind.WISP,
					2.8f + nextUnit() * 1.8f
				);
				remaining--;
			}
		}

		// 2) Wind-blown sand wisps hugging dry arid / sandy ground.
		if (remaining > 0 && skyExp > 0.35f && (arid > 0.35f || nearSandGround) && wetness < 0.20f) {
			int wisps = (tier == ShaderTier.HIGH ? 2 : 1);
			for (int i = 0; i < wisps && remaining > 0; i++) {
				double ox = (nextUnit() - 0.5f) * 24.0;
				double oz = (nextUnit() - 0.5f) * 24.0;
				double y = localGroundY + 0.18 + nextUnit() * 1.45;
				pool.spawnBillboard(
					camX + ox, y, camZ + oz,
					windX * (2.6f + nextUnit() * 1.4f),
					0.08f + nextUnit() * 0.12f,
					windZ * (2.6f + nextUnit() * 1.4f),
					0.55f, 0.02f,
					0.24f, 0.92f + nextUnit() * 0.45f,
					(nextUnit() - 0.5f) * 0.6f,
					0xDFC896, 0xC4AA74,
					0.16f + 0.08f * Math.max(arid, 0.4f),
					true, false,
					SpriteKind.WISP,
					1.6f + nextUnit() * 1.1f
				);
				remaining--;
			}
		}

		// 3) Gentle wind-drifted snow flurries in cold snow biomes.
		if (remaining > 0 && skyExp > 0.35f && snow > 0.30f) {
			int flakes = (tier == ShaderTier.HIGH ? 3 : 2);
			for (int i = 0; i < flakes && remaining > 0; i++) {
				double ox = (nextUnit() - 0.5f) * 22.0;
				double oz = (nextUnit() - 0.5f) * 22.0;
				double oy = 1.5 + nextUnit() * 8.0;
				pool.spawnBillboard(
					camX + ox, camY + oy, camZ + oz,
					windX * 1.35f + (nextUnit() - 0.5f) * 0.35f,
					-0.85f - nextUnit() * 0.55f,
					windZ * 1.35f + (nextUnit() - 0.5f) * 0.35f,
					0.25f, -0.05f,
					0.045f, 0.065f,
					(nextUnit() - 0.5f) * 1.4f,
					0xEEF6FF, 0xDCEAF8,
					0.28f * snow,
					true, false,
					SpriteKind.WISP,
					2.4f + nextUnit() * 1.2f
				);
				remaining--;
			}
		}

		// 4) Rising glowing embers & dark floating ash around nearby fires and burning vehicle wrecks.
		if (fireOrigins != null && !fireOrigins.isEmpty() && (tickCounter % 2 == 0)) {
			int emitted = 0;
			for (double[] fp : fireOrigins) {
				if (fp == null || fp.length < 3 || emitted >= 4) {
					continue;
				}
				double dx = fp[0] - camX;
				double dy = fp[1] - camY;
				double dz = fp[2] - camZ;
				if (dx * dx + dy * dy + dz * dz > 58.0 * 58.0) {
					continue;
				}
				pool.spawnSpark(
					fp[0] + (nextUnit() - 0.5f) * 1.3,
					fp[1] + 0.35 + nextUnit() * 0.8,
					fp[2] + (nextUnit() - 0.5f) * 1.3,
					windX * 1.2f + (nextUnit() - 0.5f) * 0.8f,
					2.2f + nextUnit() * 2.0f,
					windZ * 1.2f + (nextUnit() - 0.5f) * 0.8f,
					0.9f + nextUnit() * 0.9f,
					(emitted & 1) == 0 ? 0xFFAE34 : 0xFF6B18,
					0.75f
				);
				emitted++;
			}
		}
	}

	/**
	 * Emits a lingering (6-12 s) post-explosion suspended dust/ash veil tinted by ground material and
	 * damped automatically by outdoor rain wetness.
	 */
	public static void emitLingeringBlastDust(
		MuzzleBlastPool pool,
		Sector0AtmosphereState atm,
		double x, double y, double z,
		float tntEqKg,
		int dustRgb,
		int seed
	) {
		if (pool == null || !Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)
			|| !Float.isFinite(tntEqKg) || tntEqKg < 0.5f) {
			return;
		}
		float wetness = atm != null ? atm.wetness01() : 0.0f;
		float windX = atm != null ? atm.windX() : 0.2f;
		float windZ = atm != null ? atm.windZ() : 0.1f;
		float scale = Math.clamp((float) Math.cbrt(tntEqKg / 2.5), 0.65f, 2.2f);
		int baseCount = Math.clamp(Math.round(5.0f * scale), 4, 10);
		int count = Math.max(1, Math.round(baseCount * (1.0f - 0.62f * wetness)));
		float lifeScale = 1.0f - 0.38f * wetness;
		int rng = seed * 7919 + 104729;

		for (int i = 0; i < count; i++) {
			rng = rng * 1664525 + 1013904223;
			float r0 = ((rng >>> 8) & 0xFFFF) / 65535.0f;
			rng = rng * 1664525 + 1013904223;
			float r1 = ((rng >>> 8) & 0xFFFF) / 65535.0f;
			rng = rng * 1664525 + 1013904223;
			float r2 = ((rng >>> 8) & 0xFFFF) / 65535.0f;

			double theta = (Math.PI * 2.0 * i) / count + r0 * 0.6;
			double spread = (0.8 + r1 * 2.6) * scale;
			pool.spawnBillboard(
				x + Math.cos(theta) * spread,
				y + 0.45 + r2 * 1.4 * scale,
				z + Math.sin(theta) * spread,
				windX * 1.4f + (float) Math.cos(theta) * (0.65f + r1 * 0.85f),
				0.22f + r0 * 0.32f,
				windZ * 1.4f + (float) Math.sin(theta) * (0.65f + r1 * 0.85f),
				0.65f, 0.04f,
				(0.95f + r0 * 0.45f) * scale,
				(3.2f + r1 * 1.6f) * scale,
				(r2 - 0.5f) * 0.45f,
				dustRgb, 0x8E8B84,
				(0.30f - 0.10f * wetness),
				false, false,
				SpriteKind.SMOKE,
				(6.2f + r2 * 4.8f) * lifeScale
			);
		}
	}

	/**
	 * Emits crisp pixel-art water spray plumes and mist droplets for shell/grenade/bullet water impacts
	 * and registers an expanding surface ripple on {@link Sector0AtmosphereState}.
	 */
	public static void emitWaterImpactSplash(
		MuzzleBlastPool pool,
		Sector0AtmosphereState atm,
		double x, double y, double z,
		float scale,
		int seed
	) {
		if (pool == null || !Double.isFinite(x) || !Double.isFinite(y) || !Double.isFinite(z)) {
			return;
		}
		float s = Math.clamp(Float.isFinite(scale) ? scale : 1.0f, 0.35f, 2.5f);
		if (atm != null) {
			atm.recordWaterRipple(x, y, z, Math.clamp(0.45f + 0.30f * s, 0.35f, 1.0f), Math.clamp(2.5f * s, 1.6f, 10.0f));
		}
		int puffs = Math.clamp(Math.round(5.0f * s), 3, 12);
		int rng = seed * 3571 + 2917;
		for (int i = 0; i < puffs; i++) {
			rng = rng * 1664525 + 1013904223;
			float r0 = ((rng >>> 8) & 0xFFFF) / 65535.0f;
			rng = rng * 1664525 + 1013904223;
			float r1 = ((rng >>> 8) & 0xFFFF) / 65535.0f;
			double theta = (Math.PI * 2.0 * i) / puffs + r0 * 0.45;
			float radSpd = (1.1f + r1 * 1.9f) * s;
			pool.spawnBillboard(
				x + Math.cos(theta) * 0.25 * s,
				y + 0.15,
				z + Math.sin(theta) * 0.25 * s,
				(float) Math.cos(theta) * radSpd,
				(2.4f + r0 * 3.4f) * s,
				(float) Math.sin(theta) * radSpd,
				1.35f, -3.4f,
				0.26f * s, (1.15f + r1 * 0.55f) * s,
				(r0 - 0.5f) * 1.6f,
				0xE6F4FF, 0x9AC8E8,
				0.58f, false, false,
				SpriteKind.SMOKE,
				0.85f + r1 * 0.55f
			);
		}
	}

	private float nextUnit() {
		rngState = rngState * 1664525 + 1013904223;
		return ((rngState >>> 8) & 0xFFFF) / 65535.0f;
	}
}

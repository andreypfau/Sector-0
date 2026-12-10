package com.sector0.client.vfx;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.render.Sector0AtmosphereState;
import com.sector0.client.render.Sector0AtmosphereState.OpticsProfile;
import com.sector0.client.render.Sector0ShaderConfig.ShaderTier;
import java.util.List;
import org.junit.jupiter.api.Test;

final class Sector0AmbientVfxTest {

	@Test
	void budgetCapScalesByShaderTier() {
		assertEquals(0, Sector0AmbientVfxController.ambientBudgetForTier(ShaderTier.OFF));
		assertEquals(40, Sector0AmbientVfxController.ambientBudgetForTier(ShaderTier.LOW));
		assertEquals(96, Sector0AmbientVfxController.ambientBudgetForTier(ShaderTier.MEDIUM));
		assertEquals(140, Sector0AmbientVfxController.ambientBudgetForTier(ShaderTier.HIGH));
	}

	@Test
	void sunlitDustMotesSpawnOutdoorsInClearDaylightAndSuppressInRainIndoorsOrOptics() {
		Sector0AtmosphereState clearDay = new Sector0AtmosphereState();
		clearDay.stepEnvironment(
			1.0f, 0.25f, 3.39f,
			0.50f, 0.68f, 0.94f, 0, 0, 0, 0,
			0.0f, 0.0f, false, false, 0, 1.0f, 65.0f, 63.0f, 64.0f
		);

		MuzzleBlastPool pool = new MuzzleBlastPool();
		Sector0AmbientVfxController ctrl = new Sector0AmbientVfxController();
		for (int i = 0; i < 40; i++) {
			ctrl.tick(
				pool, clearDay, OpticsProfile.NORMAL_ON_FOOT, ShaderTier.MEDIUM, true,
				0.0, 65.0, 0.0, 64.0, false, List.of()
			);
		}
		assertFalse(pool.customBillboards().isEmpty(), "Clear outdoor day must spawn sunlit dust motes");
		assertTrue(
			pool.customBillboards().size() <= Sector0AmbientVfxController.ambientBudgetForTier(ShaderTier.MEDIUM),
			"Ambient motes must obey tier budget"
		);
		for (var bb : pool.customBillboards()) {
			assertTrue(bb.additive(), "Sunlit dust motes must be OIT_ADDITIVE so they never write MainDepth holes");
			assertFalse(bb.hotThermal(), "Ambient dust motes must never appear hot in FLIR");
		}

		// Suppressed in FLIR/NVG/UAV/Strategic/OFF
		MuzzleBlastPool suppressedPool = new MuzzleBlastPool();
		Sector0AmbientVfxController supCtrl = new Sector0AmbientVfxController();
		for (int i = 0; i < 20; i++) {
			supCtrl.tick(
				suppressedPool, clearDay, OpticsProfile.SUPPRESSED, ShaderTier.HIGH, true,
				0.0, 65.0, 0.0, 64.0, false, List.of()
			);
		}
		assertTrue(suppressedPool.customBillboards().isEmpty(), "OpticsProfile.SUPPRESSED must emit zero ambient motes");

		// Suppressed indoors (skyExposure ~ 0)
		Sector0AtmosphereState indoor = new Sector0AtmosphereState();
		for (int i = 0; i < 80; i++) {
			indoor.stepEnvironment(
				0.05f, 0.25f, 3.39f, 0.50f, 0.68f, 0.94f, 0, 0, 0, 0,
				0.0f, 0.0f, false, false, 0, 0.0f, 65.0f, 63.0f, 64.0f
			);
		}
		MuzzleBlastPool indoorPool = new MuzzleBlastPool();
		Sector0AmbientVfxController indoorCtrl = new Sector0AmbientVfxController();
		for (int i = 0; i < 25; i++) {
			indoorCtrl.tick(
				indoorPool, indoor, OpticsProfile.NORMAL_ON_FOOT, ShaderTier.HIGH, true,
				0.0, 65.0, 0.0, 64.0, false, List.of()
			);
		}
		assertTrue(indoorPool.customBillboards().isEmpty(), "Indoors must not spawn sunlit outdoor dust motes");
	}

	@Test
	void aridSandWispsSnowFlurriesAndFireEmbersRespondToEnvironment() {
		// Desert sand wisps
		Sector0AtmosphereState desert = new Sector0AtmosphereState();
		for (int i = 0; i < 60; i++) {
			desert.stepEnvironment(
				0.05f, 0.4f, 3.5f, 0.56f, 0.68f, 0.88f, 0, 0, 0, 0,
				0.0f, 0.0f, false, true, 0, 1.0f, 65.0f, 63.0f, 64.0f
			);
		}
		MuzzleBlastPool desertPool = new MuzzleBlastPool();
		Sector0AmbientVfxController desertCtrl = new Sector0AmbientVfxController();
		for (int i = 0; i < 20; i++) {
			desertCtrl.tick(
				desertPool, desert, OpticsProfile.NORMAL_ON_FOOT, ShaderTier.HIGH, true,
				0.0, 65.0, 0.0, 64.0, true, List.of()
			);
		}
		assertTrue(desertPool.customBillboards().size() >= 6, "Dry sandy terrain must emit blowing sand wisps");

		// Snow flurries
		Sector0AtmosphereState snowy = new Sector0AtmosphereState();
		for (int i = 0; i < 80; i++) {
			snowy.stepEnvironment(
				0.05f, 0.4f, 3.5f, 0.72f, 0.78f, 0.86f, 0, 0, 0, 0,
				1.0f, 0.0f, true, false, 0, 1.0f, 70.0f, 63.0f, 69.0f
			);
		}
		MuzzleBlastPool snowPool = new MuzzleBlastPool();
		Sector0AmbientVfxController snowCtrl = new Sector0AmbientVfxController();
		for (int i = 0; i < 20; i++) {
			snowCtrl.tick(
				snowPool, snowy, OpticsProfile.NORMAL_ON_FOOT, ShaderTier.MEDIUM, true,
				0.0, 70.0, 0.0, 69.0, false, List.of()
			);
		}
		assertFalse(snowPool.customBillboards().isEmpty(), "Active snowfall must emit drifting snow flurries");

		// Fire/wreck rising embers
		MuzzleBlastPool firePool = new MuzzleBlastPool();
		Sector0AmbientVfxController fireCtrl = new Sector0AmbientVfxController();
		List<double[]> firePoints = List.of(new double[] {5.0, 64.0, -8.0});
		for (int i = 0; i < 16; i++) {
			fireCtrl.tick(
				firePool, desert, OpticsProfile.NORMAL_ON_FOOT, ShaderTier.MEDIUM, true,
				0.0, 65.0, 0.0, 64.0, false, firePoints
			);
		}
		assertFalse(firePool.sparkStreaks().isEmpty(), "Active fires/wrecks must emit rising glowing embers");
	}

	@Test
	void lingeringBlastDustDampsInRainAndWaterImpactRegistersSplashAndRipple() {
		Sector0AtmosphereState dry = new Sector0AtmosphereState();
		MuzzleBlastPool dryPool = new MuzzleBlastPool();
		Sector0AmbientVfxController.emitLingeringBlastDust(dryPool, dry, 0.0, 64.0, -15.0, 5.0f, 0xCBB27A, 1);
		int dryCount = dryPool.customBillboards().size();
		assertTrue(dryCount >= 4, "Dry blast must emit lingering suspended dust veil");
		assertTrue(
			dryPool.customBillboards().stream().anyMatch(b -> b.lifetimeS() >= 5.5f),
			"Lingering post-blast dust must hang for >= 5.5s"
		);

		Sector0AtmosphereState wet = new Sector0AtmosphereState();
		for (int i = 0; i < 160; i++) {
			wet.stepEnvironment(
				0.05f, 0.2f, 3.3f, 0.35f, 0.40f, 0.48f, 0, 0, 0, 0,
				1.0f, 0.0f, false, false, 0, 1.0f, 64.0f, 63.0f, 64.0f
			);
		}
		MuzzleBlastPool wetPool = new MuzzleBlastPool();
		Sector0AmbientVfxController.emitLingeringBlastDust(wetPool, wet, 0.0, 64.0, -15.0, 5.0f, 0xCBB27A, 1);
		assertTrue(wetPool.customBillboards().size() < dryCount, "Rain wetness must damp dry blast dust volume");

		// Water impact splash + ripple registration
		MuzzleBlastPool waterPool = new MuzzleBlastPool();
		Sector0AmbientVfxController.emitWaterImpactSplash(waterPool, dry, 4.0, 63.0, -12.0, 1.4f, 7);
		assertFalse(waterPool.customBillboards().isEmpty(), "Water impact must emit spray plume");
		assertEquals(1, dry.activeWaterRippleCount(), "Water impact must register water ripple");
	}
}

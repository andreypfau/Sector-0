package com.sector0.client.render;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.sector0.client.render.Sector0AtmosphereState.OpticsProfile;
import com.sector0.client.render.Sector0ShaderConfig.ShaderTier;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import org.joml.Matrix4f;
import org.junit.jupiter.api.Test;

final class Sector0AtmosphereTest {

	@Test
	void uboLayoutContractsStayLockedAndSeparate() {
		assertEquals(57, Sector0ShaderBridge.UBO_VEC4_COUNT, "Sector0ShaderData must stay 57 vec4");
		assertEquals(912, Sector0ShaderBridge.UBO_SIZE_BYTES, "Sector0ShaderData must stay 912 bytes");
		assertEquals(16, Sector0AtmosphereBridge.UBO_VEC4_COUNT, "Sector0AtmosphereData must be 16 vec4");
		assertEquals(256, Sector0AtmosphereBridge.UBO_SIZE_BYTES, "Sector0AtmosphereData must be 256 bytes");
	}

	@Test
	void solarKinematicsMatchMinecraftAxesAndClampNonFiniteInputs() {
		Sector0AtmosphereState state = new Sector0AtmosphereState();

		// Noon: sunAngle = 0 => zenith (0, +1, 0), goldenHour ~ 0
		state.stepEnvironment(
			1.0f, 0.0f, (float) Math.PI,
			0.48f, 0.66f, 0.96f, 0.0f, 0.0f, 0.0f, 0.0f,
			0.0f, 0.0f, false, false, 0, 1.0f, 64.0f, 63.0f, 64.0f
		);
		assertEquals(0.0f, state.sunDirX(), 1e-4f);
		assertEquals(1.0f, state.sunDirY(), 1e-4f);
		assertEquals(0.0f, state.sunDirZ(), 1e-4f);
		assertTrue(state.goldenHour01() < 0.05f, "Noon must not be golden hour");

		// Sunset: sunAngle = PI/2 => West (-1, 0, 0), goldenHour near peak
		state.stepEnvironment(
			1.0f, (float) (Math.PI * 0.5), (float) (Math.PI * 1.5),
			0.55f, 0.45f, 0.48f, 0.95f, 0.48f, 0.22f, 0.9f,
			0.0f, 0.0f, false, false, 0, 1.0f, 64.0f, 63.0f, 64.0f
		);
		assertEquals(-1.0f, state.sunDirX(), 1e-4f);
		assertEquals(0.0f, state.sunDirY(), 1e-4f);
		assertTrue(state.goldenHour01() > 0.70f, "Sunset must activate golden hour");

		// Non-finite inputs must clamp cleanly without poisoning state
		state.stepEnvironment(
			Float.NaN, Float.POSITIVE_INFINITY, Float.NEGATIVE_INFINITY,
			Float.NaN, Float.NaN, Float.NaN, Float.NaN, Float.NaN, Float.NaN, Float.NaN,
			Float.NaN, Float.POSITIVE_INFINITY, false, false, -5, Float.NaN, Float.NaN, Float.NaN, Float.NaN
		);
		assertTrue(Float.isFinite(state.sunDirX()) && Float.isFinite(state.sunDirY()) && Float.isFinite(state.sunDirZ()));
		assertTrue(Float.isFinite(state.wetness01()) && Float.isFinite(state.groundMistBaseY()));
	}

	@Test
	void groundMistAnchorsCleanlyOnSuperflatAndNormalWorlds() {
		assertEquals(-60.0f, Sector0AtmosphereState.computeGroundMistBaseY(63.0f, -60.0f), 1e-4f);
		assertEquals(63.0f, Sector0AtmosphereState.computeGroundMistBaseY(63.0f, 92.0f), 1e-4f);
		assertEquals(58.0f, Sector0AtmosphereState.computeGroundMistBaseY(63.0f, 58.0f), 1e-4f);
	}

	@Test
	void weatherCurvesHandleLiquidRainDryDownSnowSeparationAndIndoors() {
		Sector0AtmosphereState state = new Sector0AtmosphereState();

		// Outdoor rain builds wetness over ~8s
		for (int i = 0; i < 160; i++) {
			state.stepEnvironment(
				0.05f, 0.2f, 3.3f,
				0.35f, 0.40f, 0.48f, 0.0f, 0.0f, 0.0f, 0.0f,
				1.0f, 0.0f, false, false, 0, 1.0f, 64.0f, 63.0f, 64.0f
			);
		}
		assertTrue(state.liquidRain01() > 0.90f, "Liquid rain should approach 1.0");
		assertTrue(state.wetness01() > 0.85f, "Outdoor rain should build wetness");
		assertEquals(0.0f, state.snow01(), 1e-3f);

		// Rain stops => gradual drying (still partially wet after 5s, nearly dry after 30s)
		for (int i = 0; i < 100; i++) {
			state.stepEnvironment(
				0.05f, 0.2f, 3.3f,
				0.48f, 0.66f, 0.96f, 0.0f, 0.0f, 0.0f, 0.0f,
				0.0f, 0.0f, false, false, 0, 1.0f, 64.0f, 63.0f, 64.0f
			);
		}
		assertTrue(state.wetness01() > 0.45f && state.wetness01() < 0.85f, "Wetness should dry gradually");

		// Snow biome keeps liquid rain & wetness at 0 while raising snow01
		Sector0AtmosphereState snowState = new Sector0AtmosphereState();
		for (int i = 0; i < 120; i++) {
			snowState.stepEnvironment(
				0.05f, 0.3f, 3.4f,
				0.72f, 0.78f, 0.85f, 0.0f, 0.0f, 0.0f, 0.0f,
				1.0f, 0.0f, true, false, 0, 1.0f, 70.0f, 63.0f, 70.0f
			);
		}
		assertTrue(snowState.snow01() > 0.90f);
		assertTrue(snowState.liquidRain01() < 0.05f);
		assertTrue(snowState.wetness01() < 0.05f, "Snow must not create glossy liquid wetness");

		// Indoor shelter suppresses skyExposure and outdoor wetness
		Sector0AtmosphereState indoor = new Sector0AtmosphereState();
		for (int i = 0; i < 120; i++) {
			indoor.stepEnvironment(
				0.05f, 0.2f, 3.3f,
				0.35f, 0.40f, 0.48f, 0.0f, 0.0f, 0.0f, 0.0f,
				1.0f, 0.8f, false, false, 2, 0.0f, 64.0f, 63.0f, 64.0f
			);
		}
		assertTrue(indoor.skyExposure01() < 0.05f);
		assertTrue(indoor.wetness01() < 0.05f, "Indoors must stay dry");
		assertTrue(indoor.lightningFlash01() > 0.5f, "Active lightning triggers flash scalar");
	}

	@Test
	void combatHazeShockRingsAndWaterRipplesRespectCapsAndRainWashout() {
		Sector0AtmosphereState dry = new Sector0AtmosphereState();
		Sector0AtmosphereState wet = new Sector0AtmosphereState();
		for (int i = 0; i < 40; i++) {
			wet.stepEnvironment(
				0.05f, 0.2f, 3.3f,
				0.35f, 0.40f, 0.48f, 0, 0, 0, 0,
				1.0f, 0.0f, false, false, 0, 1.0f, 64.0f, 63.0f, 64.0f
			);
		}

		// Trigger 6 explosions => shockwave pool capped at MAX_SHOCK_RINGS (4)
		for (int i = 0; i < 6; i++) {
			dry.recordExplosion(10.0 + i * 2.0, 64.0, -20.0, 5.0f, 0.0, 64.0, 0.0);
			wet.recordExplosion(10.0 + i * 2.0, 64.0, -20.0, 5.0f, 0.0, 64.0, 0.0);
		}
		assertEquals(Sector0AtmosphereState.MAX_SHOCK_RINGS, dry.activeShockRingCount());
		assertTrue(dry.combatHaze01() > 0.5f);

		// Rain washes out combat haze faster than dry air
		for (int i = 0; i < 100; i++) {
			dry.stepCombat(0.05f, 0.0f, false);
			wet.stepCombat(0.05f, 0.0f, false);
		}
		assertTrue(wet.combatHaze01() < dry.combatHaze01(), "Liquid rain must clear combat haze faster");
		assertEquals(0, dry.activeShockRingCount(), "Shock rings must expire within 5 seconds");

		// Concussion feeds blastDustVeil01 when exposed, not when enclosed
		dry.stepCombat(0.05f, 0.85f, false);
		float exposedVeil = dry.blastDustVeil01();
		Sector0AtmosphereState enclosed = new Sector0AtmosphereState();
		enclosed.stepCombat(0.05f, 0.85f, true);
		assertTrue(exposedVeil > 0.35f);
		assertTrue(enclosed.blastDustVeil01() < 0.05f, "Enclosed armor must suppress blast dust veil");

		// Water ripple pool capped at MAX_WATER_RIPPLES (8)
		for (int i = 0; i < 12; i++) {
			dry.recordWaterRipple(i * 2.0, 63.0, -10.0, 0.8f, 4.0f);
		}
		assertEquals(Sector0AtmosphereState.MAX_WATER_RIPPLES, dry.activeWaterRippleCount());
	}

	@Test
	void opticsAndConflictMatrixMatchesSpecContract() {
		// Normal on-foot
		OpticsProfile foot = Sector0AtmosphereState.resolveOpticsProfile(
			ShaderTier.HIGH, false, false, false, false, false, false, false, false
		);
		assertEquals(1.0f, foot.scopeAtten01(), 1e-4f);
		assertEquals(1.0f, foot.vignetteScale(), 1e-4f);
		assertEquals(1.0f, foot.rainBeadsScale(), 1e-4f);
		assertTrue(foot.allowWaterOverlay());
		assertTrue(foot.allowAmbientMotes());
		assertFalse(foot.suppressFog());

		// 3D Magnified Scope ADS
		OpticsProfile scope = Sector0AtmosphereState.resolveOpticsProfile(
			ShaderTier.HIGH, false, false, false, false, false, true, false, false
		);
		assertEquals(0.30f, scope.scopeAtten01(), 1e-4f);
		assertEquals(0.0f, scope.vignetteScale(), 1e-4f);
		assertEquals(0.0f, scope.rainBeadsScale(), 1e-4f);
		assertTrue(scope.allowWaterOverlay());

		// Tank DAY magnified optic
		OpticsProfile tankDay = Sector0AtmosphereState.resolveOpticsProfile(
			ShaderTier.HIGH, false, false, false, false, false, false, true, true
		);
		assertEquals(0.35f, tankDay.scopeAtten01(), 1e-4f);
		assertEquals(0.0f, tankDay.vignetteScale(), 1e-4f);
		assertEquals(0.0f, tankDay.rainBeadsScale(), 1e-4f);
		assertTrue(tankDay.allowWaterOverlay());

		// Tank 3P enclosed (no rain beads on interior glass/camera, full water & rays)
		OpticsProfile tankEnclosed = Sector0AtmosphereState.resolveOpticsProfile(
			ShaderTier.HIGH, false, false, false, false, false, false, false, true
		);
		assertEquals(1.0f, tankEnclosed.scopeAtten01(), 1e-4f);
		assertEquals(0.0f, tankEnclosed.rainBeadsScale(), 1e-4f);

		// FLIR, NVG, UAV, Strategic, Iris, OFF all suppress water overlay and ambient motes
		OpticsProfile[] suppressed = {
			Sector0AtmosphereState.resolveOpticsProfile(ShaderTier.HIGH, false, true, false, false, false, false, false, true),
			Sector0AtmosphereState.resolveOpticsProfile(ShaderTier.HIGH, false, false, true, false, false, false, false, false),
			Sector0AtmosphereState.resolveOpticsProfile(ShaderTier.HIGH, false, false, false, true, false, false, false, false),
			Sector0AtmosphereState.resolveOpticsProfile(ShaderTier.HIGH, false, false, false, false, true, false, false, false),
			Sector0AtmosphereState.resolveOpticsProfile(ShaderTier.HIGH, true, false, false, false, false, false, false, false),
			Sector0AtmosphereState.resolveOpticsProfile(ShaderTier.OFF, false, false, false, false, false, false, false, false)
		};
		for (OpticsProfile p : suppressed) {
			assertFalse(p.allowWaterOverlay(), "Water overlay must yield in FLIR/NVG/UAV/Strategic/Iris/OFF");
			assertFalse(p.allowAmbientMotes(), "Ambient motes must yield in FLIR/NVG/UAV/Strategic/Iris/OFF");
			assertEquals(0.0f, p.rainBeadsScale(), 1e-4f);
			assertTrue(p.suppressFog());
		}
	}

	@Test
	void sunRaysAndWeatherToggleIndependentlyActivatesCinemaChain() {
		ShaderTier prevTier = Sector0ShaderConfig.tier();
		boolean prevDyn = Sector0ShaderConfig.dynamicLightsEnabled();
		boolean prevBloom = Sector0ShaderConfig.bloomEnabled();
		boolean prevAtm = Sector0ShaderConfig.atmosphereEnabled();
		boolean prevSun = Sector0ShaderConfig.sunRaysAndWeatherEnabled();
		boolean prevWater = Sector0ShaderConfig.waterReflectionsEnabled();
		boolean prevShadows = Sector0ShaderConfig.entityShadowsEnabled();
		try {
			Sector0ShaderBridge.setIrisShaderActiveForTest(false);
			Sector0ShaderConfig.setTier(ShaderTier.MEDIUM);
			Sector0ShaderConfig.setDynamicLightsEnabled(false);
			Sector0ShaderConfig.setBloomEnabled(false);
			Sector0ShaderConfig.setAtmosphereEnabled(false);
			Sector0ShaderConfig.setEntityShadowsEnabled(false);
			Sector0ShaderConfig.setSunRaysAndWeatherEnabled(true);
			assertNotNull(
				Sector0ShaderBridge.resolveActivePostEffect(null, false, false),
				"sunRaysAndWeatherEnabled alone must keep cinema_* active"
			);

			Sector0ShaderConfig.setSunRaysAndWeatherEnabled(false);
			assertNull(
				Sector0ShaderBridge.resolveActivePostEffect(null, false, false),
				"Disabling all 5 cinema toggles must return null"
			);

			Sector0ShaderConfig.setWaterReflectionsEnabled(false);
			assertFalse(Sector0ShaderConfig.waterReflectionsEnabled());
			Sector0ShaderConfig.setWaterReflectionsEnabled(true);
			assertTrue(Sector0ShaderConfig.waterReflectionsEnabled());
		} finally {
			Sector0ShaderBridge.setIrisShaderActiveForTest(null);
			Sector0ShaderConfig.setTier(prevTier);
			Sector0ShaderConfig.setDynamicLightsEnabled(prevDyn);
			Sector0ShaderConfig.setBloomEnabled(prevBloom);
			Sector0ShaderConfig.setAtmosphereEnabled(prevAtm);
			Sector0ShaderConfig.setSunRaysAndWeatherEnabled(prevSun);
			Sector0ShaderConfig.setWaterReflectionsEnabled(prevWater);
			Sector0ShaderConfig.setEntityShadowsEnabled(prevShadows);
		}
	}

	@Test
	void atmosphereBridgePacks64FiniteFloatsIncludingShockRings() {
		Sector0AtmosphereState state = new Sector0AtmosphereState();
		state.stepEnvironment(
			0.5f, (float) (Math.PI * 0.4), (float) (Math.PI * 1.4),
			0.52f, 0.64f, 0.88f, 0.92f, 0.50f, 0.26f, 0.6f,
			0.0f, 0.0f, false, false, 0, 1.0f, 65.0f, 63.0f, 64.0f
		);
		state.recordExplosion(0.0, 65.0, -24.0, 8.0f, 0.0, 65.0, 0.0);
		state.stepCombat(0.05f, 0.0f, false);

		Matrix4f viewProj = new Matrix4f().perspective((float) Math.toRadians(70.0), 16.0f / 9.0f, 0.05f, 256.0f);
		float[] packed = new float[Sector0AtmosphereBridge.UBO_VEC4_COUNT * 4];
		Sector0AtmosphereBridge.packUniforms(
			state,
			OpticsProfile.NORMAL_ON_FOOT,
			viewProj,
			0.0, 65.0, 0.0,
			ShaderTier.HIGH,
			true,
			true,
			packed
		);
		for (int i = 0; i < packed.length; i++) {
			assertTrue(Float.isFinite(packed[i]), "Packed UBO float[" + i + "] must be finite");
		}
		// ShockRing[0] at slot 8 (index 32..35): centered in front of camera (u~0.5, v~0.5, strength > 0)
		assertEquals(0.5f, packed[32], 0.05f);
		assertEquals(0.5f, packed[33], 0.05f);
		assertTrue(packed[34] > 0.0f, "Shock ring radius must be positive");
		assertTrue(packed[35] > 0.0f, "Shock ring strength must be positive");

		// Late sunset (sunElev ~ -0.18 while disc still sits on western horizon) retains warm godrays
		Sector0AtmosphereState dusk = new Sector0AtmosphereState();
		dusk.stepEnvironment(
			1.0f, (float) (Math.PI * 0.5 + 0.18), (float) (Math.PI * 1.5 + 0.18),
			0.45f, 0.35f, 0.42f, 0.96f, 0.46f, 0.22f, 0.92f,
			0.0f, 0.0f, false, false, 0, 1.0f, 65.0f, 63.0f, 64.0f
		);
		Matrix4f lookWestVp = new Matrix4f()
			.perspective((float) Math.toRadians(70.0), 16.0f / 9.0f, 0.05f, 256.0f)
			.lookAt(0.0f, 0.0f, 0.0f, -1.0f, 0.0f, 0.0f, 0.0f, 1.0f, 0.0f);
		float[] duskPacked = new float[Sector0AtmosphereBridge.UBO_VEC4_COUNT * 4];
		Sector0AtmosphereBridge.packUniforms(
			dusk, OpticsProfile.NORMAL_ON_FOOT, lookWestVp, 0.0, 65.0, 0.0, ShaderTier.HIGH, true, true, duskPacked
		);
		assertTrue(duskPacked[7] > 0.12f, "Late sunset with disc on horizon should keep godrays active, got " + duskPacked[7]);

		// Early dawn (sunElev ~ -0.18 peeking over eastern horizon, +X) activates distinct cooler-rose dawn rays
		Sector0AtmosphereState dawn = new Sector0AtmosphereState();
		dawn.stepEnvironment(
			1.0f, (float) (Math.PI * 1.5 - 0.18), (float) (Math.PI * 0.5 - 0.18),
			0.48f, 0.42f, 0.54f, 0.94f, 0.62f, 0.50f, 0.85f,
			0.0f, 0.0f, false, false, 0, 1.0f, 65.0f, 63.0f, 64.0f
		);
		Matrix4f lookEastVp = new Matrix4f()
			.perspective((float) Math.toRadians(70.0), 16.0f / 9.0f, 0.05f, 256.0f)
			.lookAt(0.0f, 0.0f, 0.0f, 1.0f, 0.0f, 0.0f, 0.0f, 1.0f, 0.0f);
		float[] dawnPacked = new float[Sector0AtmosphereBridge.UBO_VEC4_COUNT * 4];
		Sector0AtmosphereBridge.packUniforms(
			dawn, OpticsProfile.NORMAL_ON_FOOT, lookEastVp, 0.0, 65.0, 0.0, ShaderTier.HIGH, true, true, dawnPacked
		);
		assertTrue(dawnPacked[7] > 0.12f, "Early dawn peeking over horizon should activate godrays, got " + dawnPacked[7]);
		assertTrue(dawn.sunColB() > dusk.sunColB() + 0.10f, "Dawn sun tint should be crisper/cooler than evening amber");
	}

	@Test
	void postEffectChainsWireAtmosphereUboAndGodraysWithoutTouchingShaderDataSize() throws Exception {
		String[] chains = {
			"assets/sector0/post_effect/cinema_low.json",
			"assets/sector0/post_effect/cinema_medium.json",
			"assets/sector0/post_effect/cinema_high.json",
			"assets/sector0/post_effect/concussion.json"
		};
		for (String path : chains) {
			String raw = readResource(path);
			JsonObject root = JsonParser.parseString(raw).getAsJsonObject();
			JsonArray passes = root.getAsJsonArray("passes");
			boolean foundAtm = false;
			boolean foundGodrays = false;
			for (JsonElement el : passes) {
				JsonObject pass = el.getAsJsonObject();
				String frag = pass.get("fragment_shader").getAsString();
				if ("sector0:post/s0_godrays".equals(frag)) {
					foundGodrays = true;
				}
				if (pass.has("uniforms")) {
					JsonObject uniforms = pass.getAsJsonObject("uniforms");
					if (uniforms.has("Sector0ShaderData")) {
						assertEquals(
							57, uniforms.getAsJsonArray("Sector0ShaderData").size(),
							path + " Sector0ShaderData must stay 57 vec4"
						);
					}
					if (uniforms.has("Sector0AtmosphereData")) {
						assertEquals(
							16, uniforms.getAsJsonArray("Sector0AtmosphereData").size(),
							path + " Sector0AtmosphereData must declare 16 vec4"
						);
						foundAtm = true;
					}
				}
			}
			assertTrue(foundAtm, path + " must declare Sector0AtmosphereData");
			if (path.contains("cinema_medium") || path.contains("cinema_high")) {
				assertTrue(foundGodrays, path + " must include sector0:post/s0_godrays pass");
			}
		}
		assertTrue(readResource("assets/sector0/shaders/post/s0_godrays.fsh").contains("Sector0AtmosphereData"));
		String atmSrc = readResource("assets/sector0/shaders/post/s0_atmosphere.fsh");
		String dynSrc = readResource("assets/sector0/shaders/post/s0_dynamic_light.fsh");
		assertTrue(atmSrc.contains("Sector0AtmosphereData"));
		assertTrue(dynSrc.contains("Sector0AtmosphereData"));
		assertFalse(atmSrc.contains("dist < 1.25"), "Hard 1.25m cutoff projects a bright circle onto nearby walls");
		assertFalse(dynSrc.contains("surfDist < 1.25"), "Hard 1.25m cutoff punches a dark circle into nearby wall lights");
		assertTrue(readResource("assets/sector0/shaders/post/s0_concussion.fsh").contains("Sector0AtmosphereData"));
	}

	private static String readResource(String path) throws Exception {
		try (InputStream in = Sector0AtmosphereTest.class.getClassLoader().getResourceAsStream(path)) {
			assertNotNull(in, "Missing resource: " + path);
			return new String(in.readAllBytes(), StandardCharsets.UTF_8);
		}
	}
}

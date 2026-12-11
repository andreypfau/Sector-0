package com.sector0.client.weapon;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.sector0.client.render.MedicalShaderBridge;
import com.sector0.client.render.Sector0ShaderBridge;
import com.sector0.client.render.Sector0ShaderConfig.ShaderTier;
import com.sector0.client.vfx.DecalTextureAtlas;
import com.sector0.client.vfx.ShellCasingPool;
import com.sector0.client.weapon.WeaponShaderBridge.WeaponFxUniforms;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.List;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.Test;

final class FlashlightGlareSolverTest {

	@AfterEach
	void resetStaticBridges() {
		Sector0ShaderBridge.setIrisShaderActiveForTest(null);
		WeaponShaderBridge.reset();
	}

	@Test
	void flashlightBlindsStronglyInDarknessAndMildlyInBrightDaylight() {
		// Same 8 m head-on flashlight beam: blinding in dark corridor (ambient=0.05), mild glint at noon (ambient=1.0).
		float darkGlare = FlashlightGlareSolver.evaluate(
			1.0f, 1.0f, 8.0f, 0.05f, false, false, true
		);
		float daylightGlare = FlashlightGlareSolver.evaluate(
			1.0f, 1.0f, 8.0f, 1.0f, false, false, true
		);

		assertTrue(darkGlare > 0.85f, "expected >0.85 glare at 8 m head-on in darkness, got " + darkGlare);
		assertTrue(daylightGlare <= 0.16f, "expected <=0.16 glare at 8 m in bright daylight, got " + daylightGlare);
		assertTrue(daylightGlare > 0.05f, "expected subtle daytime lens glint >0.05, got " + daylightGlare);

		// Off-axis beam (> 26 deg) or viewer looking away (> 42 deg) yields zero glare.
		float beamOffAxis = FlashlightGlareSolver.evaluate(
			(float) Math.cos(Math.toRadians(30.0)), 1.0f, 8.0f, 0.05f, false, false, true
		);
		float viewAway = FlashlightGlareSolver.evaluate(
			1.0f, (float) Math.cos(Math.toRadians(48.0)), 8.0f, 0.05f, false, false, true
		);
		assertEquals(0.0f, beamOffAxis, 1e-6f);
		assertEquals(0.0f, viewAway, 1e-6f);

		// Asymmetric pupil dynamics: fast 0.06 s blinding attack vs smooth 0.48 s afterimage recovery.
		float afterAttack = FlashlightGlareSolver.stepPupil(0.0f, 1.0f, 0.06f);
		float afterBriefDecay = FlashlightGlareSolver.stepPupil(1.0f, 0.0f, 0.06f);
		float afterFullRecovery = FlashlightGlareSolver.stepPupil(1.0f, 0.0f, 2.40f);
		assertTrue(afterAttack > 0.60f, "pupil attack over 0.06 s must reach >0.60, got " + afterAttack);
		assertTrue(afterBriefDecay > 0.85f, "pupil recovery over 0.06 s must retain afterimage >0.85, got " + afterBriefDecay);
		assertTrue(afterFullRecovery < 0.02f, "pupil must recover after 2.4 s, got " + afterFullRecovery);
	}

	@Test
	void nvgAmplifiesFlashlightAndIrFloodBy2_5xAndWallOccludesToZero() {
		// At 15 m head-on in darkness, NVG 2.5x boost saturates both visible flashlight and PEQ-15 IR flood to 1.0.
		float noNvgVisible = FlashlightGlareSolver.evaluate(
			1.0f, 1.0f, 15.0f, 0.05f, false, false, true
		);
		float nvgVisible = FlashlightGlareSolver.evaluate(
			1.0f, 1.0f, 15.0f, 0.05f, true, false, true
		);
		float noNvgIrFlood = FlashlightGlareSolver.evaluate(
			1.0f, 1.0f, 15.0f, 0.05f, false, true, true
		);
		float nvgIrFlood = FlashlightGlareSolver.evaluate(
			1.0f, 1.0f, 15.0f, 0.05f, true, true, true
		);
		float occludedByWall = FlashlightGlareSolver.evaluate(
			1.0f, 1.0f, 4.0f, 0.05f, true, false, false
		);

		assertTrue(noNvgVisible > 0.35f && noNvgVisible < 0.80f, "expected mid-high 15 m dark glare without NVG, got " + noNvgVisible);
		assertEquals(1.0f, nvgVisible, 1e-6f, "NVG 2.5x boost must saturate visible flashlight to 1.0 at 15 m");
		assertEquals(0.0f, noNvgIrFlood, 1e-6f, "IR flood must be strictly invisible (0.0) without NVG");
		assertEquals(1.0f, nvgIrFlood, 1e-6f, "NVG must amplify PEQ-15 IR flood by 2.5x to 1.0 saturation at 15 m");
		assertEquals(0.0f, occludedByWall, 1e-6f, "blocked wall LOS must strictly zero glare even under NVG");
	}

	@Test
	void weaponFxActiveEvenAtShaderTierOffAndIrisUsesHudGlareFallback() throws IOException {
		// Standalone UBO invariants: WeaponFxData is strictly 12 vec4 = 192 bytes (6 core + 6 heat plumes); existing UBOs untouched!
		assertEquals(192, WeaponShaderBridge.UBO_SIZE_BYTES);
		assertEquals(12, WeaponShaderBridge.UBO_VEC4_COUNT);
		assertEquals("WeaponFxData", WeaponShaderBridge.UNIFORM_BLOCK_NAME);
		assertEquals(57, Sector0ShaderBridge.UBO_VEC4_COUNT);
		assertEquals(32, MedicalShaderBridge.UBO_SIZE_BYTES);

		// Idle uniforms produce zero extra FBO pass.
		assertNull(WeaponShaderBridge.resolveActivePostEffect(ShaderTier.OFF, false, WeaponFxUniforms.INACTIVE));
		assertNull(WeaponShaderBridge.resolveActivePostEffect(ShaderTier.HIGH, false, WeaponFxUniforms.INACTIVE));

		// Active glare runs unconditionally EVEN AT ShaderTier.OFF (anti-cheat invariant!).
		WeaponFxUniforms blinded = new WeaponFxUniforms(
			0.75f, 0.5f, 0.5f, 0.0f,
			0.0f, 0.0f, 0.0f, 1.0f,
			0.0f, 0.0f, 0.0f, 0.0f,
			0.0f, 0.0f, -1.0f, 0.9135f,
			0.933f, 0.961f, 1.0f, 0.0f,
			0.0f, 0.0f, 0.38f, 0.0f
		);
		assertEquals(
			WeaponShaderBridge.WEAPON_FX_POST_EFFECT_ID,
			WeaponShaderBridge.resolveActivePostEffect(ShaderTier.OFF, false, blinded),
			"weapon_fx.json MUST run even when ShaderTier is OFF!"
		);

		// When Iris shaders are active, post-pass yields to Iris and 2D HUD glare fallback takes over!
		assertNull(WeaponShaderBridge.resolveActivePostEffect(ShaderTier.OFF, true, blinded));
		assertTrue(WeaponShaderBridge.shouldUseIrisHudGlareFallback(true, 0.75f, 0.0f));
		assertFalse(WeaponShaderBridge.shouldUseIrisHudGlareFallback(false, 0.75f, 0.0f));
		assertFalse(WeaponShaderBridge.shouldUseIrisHudGlareFallback(true, 0.0f, 0.0f));

		Sector0ShaderBridge.setIrisShaderActiveForTest(true);
		WeaponShaderBridge.setUniformsForTest(blinded);
		assertTrue(Sector0ShaderBridge.isIrisShaderActive());
		assertNull(WeaponShaderBridge.resolveActivePostEffect(null, false));
		assertTrue(WeaponShaderBridge.shouldUseIrisHudGlareFallback());

		// Validate weapon_fx.json & s0_weapon_fx.fsh exist as clean UTF-8 without BOM and declare exact 6 vec4 uniforms.
		byte[] jsonBytes = readResourceBytes("/assets/sector0/post_effect/weapon_fx.json");
		assertNoUtf8Bom(jsonBytes, "weapon_fx.json");
		JsonObject root = JsonParser.parseString(new String(jsonBytes, StandardCharsets.UTF_8)).getAsJsonObject();
		JsonArray passes = root.getAsJsonArray("passes");
		assertNotNull(passes);
		assertTrue(passes.size() >= 2);
		JsonObject firstPass = passes.get(0).getAsJsonObject();
		JsonArray uboFields = firstPass.getAsJsonObject("uniforms").getAsJsonArray("WeaponFxData");
		assertNotNull(uboFields, "weapon_fx.json must declare WeaponFxData uniform block");
		assertEquals(12, uboFields.size(), "WeaponFxData must contain exactly 12 vec4 uniforms (192 bytes)");
		List<String> expectedNames = List.of(
			"Glare0", "Glare1", "SpotPosR", "SpotDirC", "SpotColI", "ScopeParams",
			"HeatPlume0", "HeatPlume1", "HeatPlume2", "HeatPlume3", "HeatPlume4", "HeatPlume5"
		);
		for (int i = 0; i < expectedNames.size(); i++) {
			assertEquals(expectedNames.get(i), uboFields.get(i).getAsJsonObject().get("name").getAsString());
			assertEquals("vec4", uboFields.get(i).getAsJsonObject().get("type").getAsString());
		}

		// Fire / campfire heat refraction plumes activate weapon_fx even at ShaderTier.OFF and cap at 6 strongest!
		WeaponShaderBridge.reset();
		for (int i = 0; i < 8; i++) {
			WeaponShaderBridge.addHeatPlumeScreen(0.2f + i * 0.08f, 0.45f, 3.0f + i, 1.0f);
		}
		assertEquals(WeaponShaderBridge.MAX_HEAT_PLUMES, WeaponShaderBridge.activeHeatPlumeCount());
		WeaponFxUniforms heatSnap = WeaponShaderBridge.snapshotCurrentUniforms(2.0f);
		assertTrue(heatSnap.hasActiveHeatPlume());
		assertTrue(heatSnap.isActive());
		assertEquals(
			WeaponShaderBridge.WEAPON_FX_POST_EFFECT_ID,
			WeaponShaderBridge.resolveActivePostEffect(ShaderTier.OFF, false, heatSnap),
			"fire heat refraction must run even at ShaderTier.OFF"
		);

		byte[] fshBytes = readResourceBytes("/assets/sector0/shaders/post/s0_weapon_fx.fsh");
		assertNoUtf8Bom(fshBytes, "s0_weapon_fx.fsh");
		String fsh = new String(fshBytes, StandardCharsets.UTF_8);
		assertTrue(fsh.contains("#version 330"));
		assertTrue(fsh.contains("uniform WeaponFxData"));
		assertTrue(fsh.contains("MainDepthSampler"));

		// Verify bullet hole & optic reticle textures and rifle casing presets are registered cleanly.
		assertEquals(DecalTextureAtlas.BULLET_HOLE_STONE_TEXTURE, DecalTextureAtlas.bulletHoleTextureForMaterial(5));
		assertEquals(DecalTextureAtlas.BULLET_HOLE_METAL_TEXTURE, DecalTextureAtlas.bulletHoleTextureForMaterial(6));
		assertEquals(DecalTextureAtlas.BULLET_HOLE_WOOD_TEXTURE, DecalTextureAtlas.bulletHoleTextureForMaterial(2));

		ShellCasingPool casings = new ShellCasingPool();
		casings.spawnRifleCasing(0, 1.5, 0, 0, 0, -1, false);
		casings.spawnRifleCasing(0, 1.5, 0, 0, 0, -1, true);
		assertEquals(2, casings.active().size());
		assertEquals(ShellCasingPool.CASING_545_STEEL, casings.active().get(0).casingModelId());
		assertEquals(ShellCasingPool.CASING_556_BRASS, casings.active().get(1).casingModelId());
		assertEquals(ShellCasingPool.RIFLE_CASING_WIDTH_M, casings.active().get(0).widthM(), 1e-5f);
		assertEquals(ShellCasingPool.RIFLE_CASING_LENGTH_M, casings.active().get(0).lengthM(), 1e-5f);
	}

	@Test
	void weaponFxShaderRemovesFullscreenBlackoutAndGuardsForegroundDof() throws IOException {
		assertEquals(192, WeaponShaderBridge.UBO_SIZE_BYTES);
		assertEquals(12, WeaponShaderBridge.UBO_VEC4_COUNT);

		byte[] fshBytes = readResourceBytes("/assets/sector0/shaders/post/s0_weapon_fx.fsh");
		assertNoUtf8Bom(fshBytes, "s0_weapon_fx.fsh");
		String fsh = new String(fshBytes, StandardCharsets.UTF_8);

		assertFalse(fsh.contains("vec3(0.015, 0.018, 0.022)"),
			"s0_weapon_fx.fsh must not paint the outer viewport black during ADS");
		assertFalse(fsh.contains("outerTube * 0.94"),
			"legacy fullscreen black outerTube mask must be removed");
		assertTrue(fsh.contains("MainDepthSampler") && fsh.contains("linearizeViewZ"),
			"s0_weapon_fx.fsh must guard peripheral DoF with MainDepthSampler + linearizeViewZ");

		// Verify peripheral DoF strength contract: 0 at OFF, 0 below 0.65 ADS, 0 when config disabled, <= 0.45 at HIGH.
		assertEquals(0.0f, WeaponShaderBridge.computeScopePeripheralDof01(1.0f, ShaderTier.OFF, true), 1e-6f);
		assertEquals(0.0f, WeaponShaderBridge.computeScopePeripheralDof01(0.65f, ShaderTier.HIGH, true), 1e-6f);
		assertEquals(0.0f, WeaponShaderBridge.computeScopePeripheralDof01(1.0f, ShaderTier.HIGH, false), 1e-6f);
		assertEquals(0.0f, WeaponShaderBridge.computeScopePeripheralDof01(Float.NaN, ShaderTier.HIGH, true), 1e-6f);

		float highDof = WeaponShaderBridge.computeScopePeripheralDof01(1.0f, ShaderTier.HIGH, true);
		float medDof = WeaponShaderBridge.computeScopePeripheralDof01(1.0f, ShaderTier.MEDIUM, true);
		float lowDof = WeaponShaderBridge.computeScopePeripheralDof01(1.0f, ShaderTier.LOW, true);
		assertTrue(highDof > 0.20f && highDof <= 0.45f, "HIGH peripheral DoF must be gentle (0.20..0.45), got " + highDof);
		assertTrue(medDof > 0.15f && medDof <= highDof, "MEDIUM DoF must scale cleanly <= HIGH, got " + medDof);
		assertTrue(lowDof > 0.05f && lowDof <= medDof, "LOW DoF must scale cleanly <= MEDIUM, got " + lowDof);

		// F5 third-person or hidden-hand screens must NEVER apply stale 1P ocular scope post-FX!
		assertTrue(WeaponShaderBridge.shouldApplyOcularScopePostFx(true, false, true, true));
		assertFalse(WeaponShaderBridge.shouldApplyOcularScopePostFx(false, false, true, true),
			"F5 third-person camera must suppress stale 1P ocular scope FX");
		assertFalse(WeaponShaderBridge.shouldApplyOcularScopePostFx(true, true, true, true),
			"hidden 1P hands must suppress stale 1P ocular scope FX");
		assertFalse(WeaponShaderBridge.shouldApplyOcularScopePostFx(true, false, false, true));
	}

	@Test
	void tarkovGlareFlashesSharplyFirstSecondThenAdaptsToSteadyFlashlight() {
		float dt = 1.0f / 60.0f;
		float glare = 0.0f;
		float adapt = 0.0f;
		float peakFirstQuarterSec = 0.0f;

		// First 0.25 s under continuous dark-room beam: sharp blinding spike (> 0.78).
		for (int i = 0; i < 15; i++) {
			var step = FlashlightGlareSolver.stepTarkovAdaptation(glare, adapt, 1.0f, false, dt);
			glare = step.glare01();
			adapt = step.adaptation01();
			peakFirstQuarterSec = Math.max(peakFirstQuarterSec, glare);
		}
		assertTrue(peakFirstQuarterSec > 0.78f,
			"expected sharp initial flash peak > 0.78 in first 0.25 s, got " + peakFirstQuarterSec);

		// Continue holding the flashlight on the victim until t = 1.5 s: eyes adapt down to steady diode (~0.34).
		for (int i = 0; i < 75; i++) {
			var step = FlashlightGlareSolver.stepTarkovAdaptation(glare, adapt, 1.0f, false, dt);
			glare = step.glare01();
			adapt = step.adaptation01();
		}
		assertTrue(glare <= 0.37f && glare >= 0.30f,
			"after 1.5 s continuous beam glare must settle to steady visible flashlight (0.30..0.37), got " + glare);
		assertTrue(adapt > 0.95f, "pupils must be adapted > 0.95 after 1.5 s, got " + adapt);

		// Brief 0.4 s flick off/on must NOT re-trigger full flash whiteout (anti-strobe).
		for (int i = 0; i < 24; i++) {
			var step = FlashlightGlareSolver.stepTarkovAdaptation(glare, adapt, 0.0f, false, dt);
			glare = step.glare01();
			adapt = step.adaptation01();
		}
		float strobePeak = 0.0f;
		for (int i = 0; i < 12; i++) {
			var step = FlashlightGlareSolver.stepTarkovAdaptation(glare, adapt, 1.0f, false, dt);
			glare = step.glare01();
			adapt = step.adaptation01();
			strobePeak = Math.max(strobePeak, glare);
		}
		assertTrue(strobePeak < 0.45f, "brief 0.4 s flicker must stay adapted (< 0.45), got " + strobePeak);

		// After 5.0 s in darkness, pupils dark-adapt and a fresh beam triggers another sharp ~1 s flash!
		for (int i = 0; i < 300; i++) {
			var step = FlashlightGlareSolver.stepTarkovAdaptation(glare, adapt, 0.0f, false, dt);
			glare = step.glare01();
			adapt = step.adaptation01();
		}
		assertEquals(0.0f, adapt, 1e-4f, "pupils must fully dark-adapt after 5 s out of light");
		float reFlashPeak = 0.0f;
		for (int i = 0; i < 15; i++) {
			var step = FlashlightGlareSolver.stepTarkovAdaptation(glare, adapt, 1.0f, false, dt);
			glare = step.glare01();
			adapt = step.adaptation01();
			reFlashPeak = Math.max(reFlashPeak, glare);
		}
		assertTrue(reFlashPeak > 0.78f,
			"fresh beam after dark re-adaptation must trigger a new sharp flash > 0.78, got " + reFlashPeak);
	}

	private static byte[] readResourceBytes(String path) throws IOException {
		try (var in = FlashlightGlareSolverTest.class.getResourceAsStream(path)) {
			assertNotNull(in, "Missing resource: " + path);
			return in.readAllBytes();
		}
	}

	private static void assertNoUtf8Bom(byte[] raw, String name) {
		assertFalse(
			raw.length >= 3 && (raw[0] & 0xFF) == 0xEF && (raw[1] & 0xFF) == 0xBB && (raw[2] & 0xFF) == 0xBF,
			name + " must be UTF-8 without BOM"
		);
	}
}

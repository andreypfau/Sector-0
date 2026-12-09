package com.sector0.client.vfx;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.vfx.SupersonicCrackSolver.FlybyOutcome;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import org.junit.jupiter.api.Test;

class ColdBreathControllerTest {
	@Test
	void coldPredicateMatchesBiomeSnowNightAltitudeAndIndoorWarmthSuppression() {
		// Cold snowy taiga (temp 0.15) outdoors -> cold
		assertTrue(ColdBreathController.isColdEnvironment(0.15f, false, false, 64.0, false));
		// Active snowfall even at moderate temp -> cold
		assertTrue(ColdBreathController.isColdEnvironment(0.30f, true, false, 70.0, false));
		// High-altitude night (y >= 95, temp < 0.38) -> cold; daytime or low altitude -> not cold
		assertTrue(ColdBreathController.isColdEnvironment(0.32f, false, true, 102.0, false));
		assertFalse(ColdBreathController.isColdEnvironment(0.32f, false, false, 102.0, false));
		assertFalse(ColdBreathController.isColdEnvironment(0.32f, false, true, 64.0, false));
		// Warm biome (plains 0.80) -> never cold
		assertFalse(ColdBreathController.isColdEnvironment(0.80f, false, true, 120.0, false));
		// Indoor heat source within 5 blocks suppresses cold breath completely
		assertFalse(ColdBreathController.isColdEnvironment(-0.50f, true, true, 140.0, true));
	}

	@Test
	void breathCadenceScalesWithExertionAndPainAndDropsBelowAdsSightline() {
		assertEquals(0.28f, ColdBreathController.computeBreathRateHz(1.0f, false, 0.0f), 1e-4f);
		float midExert = ColdBreathController.computeBreathRateHz(0.20f, false, 0.0f);
		assertTrue(midExert > 0.50f && midExert < 0.65f, "mid exertion breath rate should accelerate, got " + midExert);
		assertEquals(0.85f, ColdBreathController.computeBreathRateHz(0.05f, true, 0.0f), 1e-4f);
		assertTrue(ColdBreathController.computeBreathRateHz(1.0f, false, 0.9f) > 0.60f, "high pain must elevate breath rate");

		// 1P hipfire vs ADS sightline protection
		var hip1p = ColdBreathController.computeMouthEmitOffset(true, 0.0f);
		var ads1p = ColdBreathController.computeMouthEmitOffset(true, 1.0f);
		assertTrue(ads1p.verticalM() <= -0.34f, "ADS breath must drop well below optic sightline, got " + ads1p.verticalM());
		assertTrue(ads1p.verticalM() < hip1p.verticalM() - 0.18f);

		// 3P mouth position sits 0.15 m in front of head
		var peer3p = ColdBreathController.computeMouthEmitOffset(false, 1.0f);
		assertEquals(0.15f, peer3p.forwardM(), 1e-4f);
	}

	@Test
	void block4AcousticTinnitusLowPassFlybyRangeAndAllSoundsJsonOggsExistAndAreValidVorbis() throws Exception {
		// Ultra-close flyby (< 1.35 m) triggers earFlinch + mild acoustic tinnitus + OpenAL EFX low-pass -> 0.28
		assertEquals(1.35, SupersonicCrackSolver.SMALL_ARMS_EAR_FLINCH_DIST_M, 1e-4);
		SupersonicCrackSolver solver = new SupersonicCrackSolver();
		var evOpt = solver.evaluateSmallArmsFlyby(
			777, 0.0, 1.6, 10.0, 0.0, 1.6, -10.0, 880.0f, 5.45f,
			1.25, 1.6, 0.0, false, false, null
		);
		assertTrue(evOpt.isPresent());
		assertEquals(FlybyOutcome.SUPERSONIC_CRACK, evOpt.get().outcome());
		assertTrue(evOpt.get().earFlinch(), "supersonic pass at 1.25 m (< 1.35 m) must trigger earFlinch");

		ConcussionController conc = new ConcussionController();
		assertEquals(1.0f, conc.acousticLowPassGainHf(), 1e-4f);
		conc.addAcousticMild(0.28f, false);
		assertEquals(0.28f, conc.acousticLowPassGainHf(), 0.02f, "peak mild acoustic tinnitus must dip EFX low-pass to 0.28");
		assertEquals(0.0f, conc.blastConcussionIntensity(), 1e-5f,
			"acoustic mild ringing must NOT raise blastConcussionIntensity or double-play abrams.concussion_ring");
		assertTrue(conc.consumePendingAcousticRingGain() > 0.20f);
		// Mid-decay weaker acoustic hit must NEVER step low-pass gain backward (downward jump)
		for (int i = 0; i < 20; i++) {
			conc.tick(0.05f, false);
		}
		float midGain = conc.acousticLowPassGainHf();
		conc.addAcousticMild(0.10f, false);
		conc.tick(0.05f, false);
		assertTrue(conc.acousticLowPassGainHf() >= midGain - 1e-3f,
			"weaker acoustic refresh during decay must not step ringing upward");
		// Enclosed armor remains 100% immune
		ConcussionController enc = new ConcussionController();
		enc.addAcousticMild(0.28f, true);
		assertEquals(1.0f, enc.acousticLowPassGainHf(), 1e-4f);
		// Smooth recovery back to 1.0 over 3.5 s
		for (int i = 0; i < 70; i++) {
			conc.tick(0.05f, false);
		}
		assertEquals(1.0f, conc.acousticLowPassGainHf(), 1e-3f);

		// Unified world low-pass combines external gear hook cleanly via Math.min
		try {
			Sector0AudioEngine.setGearLowPassGainHf(0.62f);
			assertTrue(Sector0AudioEngine.computeWorldLowPassGainHf() <= 0.62f + 1e-4f);
		} finally {
			Sector0AudioEngine.setGearLowPassGainHf(1.0f);
		}

		// Cold breath & tactical dust spawn cleanly in MuzzleBlastPool
		MuzzleBlastPool pool = new MuzzleBlastPool();
		pool.spawnColdBreathPuff(0.0, 1.6, 0.0, 0.0f, 0.0f, -1.0f, 0.0f, 0.0f, 0.0f, 0.8f, false);
		assertTrue(pool.customBillboards().size() >= 2 && pool.customBillboards().size() <= 4);
		int beforeDust = pool.customBillboards().size();
		pool.spawnTacticalMovementDust(0.0, 0.0, 0.0, 0xE2EEF8, 0xDCE8F2, 0.75f, 5);
		assertEquals(beforeDust + 5, pool.customBillboards().size());

		// Validate EVERY sound referenced in assets/sector0/sounds.json exists on classpath and starts with valid OggS header!
		ClassLoader cl = ColdBreathControllerTest.class.getClassLoader();
		try (InputStream is = cl.getResourceAsStream("assets/sector0/sounds.json")) {
			assertTrue(is != null, "assets/sector0/sounds.json must exist on classpath");
			JsonObject root = JsonParser.parseReader(new InputStreamReader(is, StandardCharsets.UTF_8)).getAsJsonObject();
			assertTrue(root.has("audio.tinnitus_mild"));
			assertTrue(root.has("player.roll_whoosh"));
			assertTrue(root.has("player.land_heavy"));
			assertTrue(root.has("med.voice.pain_sharp_hit"));
			assertTrue(root.has("med.voice.pain_fracture"));
			assertTrue(root.has("med.voice.pain_bleed_weak"));
			assertTrue(root.has("med.voice.pain_burn"));
			assertTrue(root.has("med.voice.pain_stomach_nausea"));
			assertTrue(root.has("player.voice.exertion_breath"));
			assertTrue(root.has("player.voice.jump_effort"));

			List<String> failures = new ArrayList<>();
			for (Map.Entry<String, JsonElement> entry : root.entrySet()) {
				JsonObject ev = entry.getValue().getAsJsonObject();
				for (JsonElement sEl : ev.getAsJsonArray("sounds")) {
					String name = sEl.isJsonObject()
						? sEl.getAsJsonObject().get("name").getAsString()
						: sEl.getAsString();
					if (!name.startsWith("sector0:")) {
						continue;
					}
					String res = "assets/sector0/sounds/" + name.substring("sector0:".length()) + ".ogg";
					try (InputStream ogg = cl.getResourceAsStream(res)) {
						if (ogg == null) {
							failures.add("MISSING: " + res);
							continue;
						}
						byte[] hdr = ogg.readNBytes(4);
						if (hdr.length < 4 || hdr[0] != 'O' || hdr[1] != 'g' || hdr[2] != 'g' || hdr[3] != 'S') {
							failures.add("INVALID_OGG: " + res);
						}
					}
				}
			}
			assertTrue(failures.isEmpty(), "Invalid/missing sounds.json OGG files: " + failures);
		}
	}
}

package com.sector0.client.render;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.sector0.client.audio.MedicalAudioController;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.DetailedZoneEntry;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.protocol.Sector0Messages.WeaponModsWire;
import com.sector0.client.render.MedicalShaderBridge.MedicalFxUniforms;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.List;
import org.junit.jupiter.api.Test;

final class MedicalFxAndHudTest {
	@Test
	void healthy_player_disables_medical_post_pass_zero_fbo_overhead() {
		MedicalDetailedState healthy = makeDetailedState(440.0f, 100.0f, 100.0f, 0.0f, 0.0f, 0.0f, 0.0f);
		MedicalFxUniforms u = MedicalShaderBridge.computeFxUniforms(healthy, false, 1.0f);
		assertFalse(u.isActive(), "healthy 440 HP player must disable medical post-pass (zero FBO overhead)");
		assertFalse(com.sector0.client.hud.Sector0HudRenderer.hasAnyBodyInjury(healthy), "healthy player must hide top-left X-Ray body HUD");
		MedicalDetailedState injured = makeDetailedState(360.0f, 100.0f, 100.0f, 0.2f, 0.0f, 0.0f, 0.0f);
		assertTrue(com.sector0.client.hud.Sector0HudRenderer.hasAnyBodyInjury(injured), "injured player must show top-left X-Ray body HUD");
		assertEquals(32, MedicalShaderBridge.UBO_SIZE_BYTES);
		assertEquals("MedicalFxData", MedicalShaderBridge.UNIFORM_BLOCK_NAME);
	}

	@Test
	void low_hp_scales_capillaries_and_tunnel_and_yields_to_flir() {
		MedicalDetailedState critical = makeDetailedState(110.0f, 80.0f, 80.0f, 0.65f, 0.0f, 0.0f, 0.0f);
		MedicalFxUniforms normal = MedicalShaderBridge.computeFxUniforms(critical, false, 2.5f);
		assertTrue(normal.isActive());
		assertTrue(normal.lowHp01() > 0.6f, "at 25% HP lowHp01 must be > 0.6, got " + normal.lowHp01());
		assertTrue(normal.tunnel01() > 0.4f, "at 25% HP tunnel01 must be > 0.4, got " + normal.tunnel01());
		assertEquals(1.0f, normal.tintScale(), 1e-4f);

		MedicalFxUniforms flir = MedicalShaderBridge.computeFxUniforms(critical, true, 2.5f);
		assertTrue(flir.isActive());
		assertEquals(0.25f, flir.tintScale(), 1e-4f, "FLIR/NVG active must scale color tint to 0.25x");
		assertTrue(flir.tunnel01() > 0.4f, "tunnel edge cue must persist under FLIR/NVG");
	}

	@Test
	void heartbeat_bpm_scales_from_65_to_145_with_low_hp_and_adrenaline() {
		float healthyBpm = MedicalAudioController.computeHeartbeatBpm(440.0f, 440.0f, 0.0f, 0.0f);
		float lowHpBpm = MedicalAudioController.computeHeartbeatBpm(88.0f, 440.0f, 0.6f, 0.0f);
		float adrenalineBpm = MedicalAudioController.computeHeartbeatBpm(88.0f, 440.0f, 0.6f, 15.0f);

		assertTrue(Float.isFinite(healthyBpm) && healthyBpm >= 64.0f && healthyBpm <= 72.0f, "healthy BPM: " + healthyBpm);
		assertTrue(Float.isFinite(lowHpBpm) && lowHpBpm > 105.0f && lowHpBpm <= 145.0f, "low HP BPM: " + lowHpBpm);
		assertTrue(Float.isFinite(adrenalineBpm) && adrenalineBpm >= 130.0f && adrenalineBpm <= 145.0f, "adrenaline BPM: " + adrenalineBpm);

		// NaN/zero defense
		float safeBpm = MedicalAudioController.computeHeartbeatBpm(Float.NaN, 0.0f, Float.POSITIVE_INFINITY, -5.0f);
		assertTrue(Float.isFinite(safeBpm) && safeBpm >= 65.0f && safeBpm <= 145.0f);
	}

	@Test
	void all_med_sound_events_exist_in_sounds_json_and_ogg_files() throws Exception {
		ClassLoader cl = MedicalFxAndHudTest.class.getClassLoader();
		try (InputStream is = cl.getResourceAsStream("assets/sector0/sounds.json")) {
			assertNotNull(is, "assets/sector0/sounds.json must exist on classpath");
			JsonObject root = JsonParser.parseString(new String(is.readAllBytes(), StandardCharsets.UTF_8)).getAsJsonObject();

			int medEventCount = 0;
			for (String eventKey : MedicalAudioController.ALL_MED_SOUND_EVENT_KEYS) {
				assertTrue(root.has(eventKey), "sounds.json missing medical event: " + eventKey);
				JsonArray sounds = root.getAsJsonObject(eventKey).getAsJsonArray("sounds");
				assertTrue(sounds.size() >= 1, "event " + eventKey + " must declare >= 1 sound entry");
				for (JsonElement el : sounds) {
					String name = el.isJsonObject() ? el.getAsJsonObject().get("name").getAsString() : el.getAsString();
					String relPath = name.startsWith("sector0:") ? name.substring("sector0:".length()) : name;
					String resourcePath = "assets/sector0/sounds/" + relPath + ".ogg";
					try (InputStream ogg = cl.getResourceAsStream(resourcePath)) {
						assertNotNull(ogg, "missing .ogg file for " + eventKey + " -> " + resourcePath);
					}
				}
				medEventCount++;
			}
			assertTrue(medEventCount >= 24, "expected >= 24 registered medical voice & FX events, got " + medEventCount);
		}
	}

	@Test
	void hit_flash_triggers_crimson_pain_and_tunnel_even_above_65_percent_hp_and_decays() {
		MedicalDetailedState healthy = makeDetailedState(420.0f, 100.0f, 100.0f, 0.0f, 0.0f, 0.0f, 0.0f);
		MedicalFxUniforms base = MedicalShaderBridge.computeFxUniforms(healthy, false, 1.0f);
		assertFalse(base.isActive());

		MedicalFxUniforms flashed = MedicalShaderBridge.applyHitFlash(base, 0.80f);
		assertTrue(flashed.isActive(), "incoming hit flash must activate medical FX even on healthy player");
		assertTrue(flashed.lowHp01() >= 0.65f);
		assertTrue(flashed.pain01() >= 0.70f);
		assertTrue(flashed.tunnel01() >= 0.45f);

		MedicalShaderBridge.resetHitFlash();
		MedicalShaderBridge.triggerHitFlash(0.75f);
		assertTrue(MedicalShaderBridge.hitFlash01() > 0.7f);
		MedicalShaderBridge.tickHitFlash(0.6f);
		assertEquals(0.0f, MedicalShaderBridge.hitFlash01(), 1e-4f, "hit flash must decay cleanly to zero");
	}

	@Test
	void drug_ramps_separate_analgin_from_morphine_and_smoothly_ramp_adrenaline() {
		MedicalShaderBridge.resetDrugRamps();
		try {
			// 1) Analgin (0.78) must keep morphineIntensity01 == 0 and pass pk=0.78 below shader's 0.84 threshold.
			MedicalDetailedState analgin = makeDetailedState(440.0f, 100.0f, 100.0f, 0.0f, 0.78f, 0.0f, 0.0f);
			for (int i = 0; i < 30; i++) {
				MedicalShaderBridge.stepDrugRamps(analgin, 0.05f);
			}
			assertEquals(0.0f, MedicalShaderBridge.morphineIntensity01(), 1e-5f, "Analgin must not trigger Morphine FX");
			assertEquals(0.0f, MedicalShaderBridge.adrenalineIntensity01(), 1e-5f);
			MedicalFxUniforms analginU = MedicalShaderBridge.applyDrugRamps(
				MedicalShaderBridge.computeFxUniforms(analgin, false, 1.0f),
				MedicalShaderBridge.adrenalineIntensity01(),
				MedicalShaderBridge.morphineIntensity01()
			);
			assertEquals(0.78f, analginU.painkiller01(), 1e-4f);

			// 2) Morphine (0.95) ramps smoothly over ~0.9s above 0.8 and lifts pk toward 0.95.
			MedicalDetailedState morphine = makeDetailedState(440.0f, 100.0f, 100.0f, 0.0f, 0.95f, 0.0f, 0.0f);
			MedicalShaderBridge.stepDrugRamps(morphine, 0.05f);
			float earlyMorph = MedicalShaderBridge.morphineIntensity01();
			assertTrue(earlyMorph > 0.0f && earlyMorph < 0.25f, "Morphine onset must ramp smoothly, got " + earlyMorph);
			for (int i = 0; i < 20; i++) {
				MedicalShaderBridge.stepDrugRamps(morphine, 0.05f);
			}
			assertTrue(MedicalShaderBridge.morphineIntensity01() > 0.8f, "Morphine must reach >0.8 after ~1s");
			MedicalFxUniforms morphineU = MedicalShaderBridge.applyDrugRamps(
				MedicalShaderBridge.computeFxUniforms(morphine, false, 2.0f),
				MedicalShaderBridge.adrenalineIntensity01(),
				MedicalShaderBridge.morphineIntensity01()
			);
			assertTrue(morphineU.painkiller01() >= 0.94f, "Morphine UBO painkiller01 must cross shader smoothstep: " + morphineU.painkiller01());

			// 3) Adrenaline eases in over ~0.55s, pulses heartbeat in [0,1], and fades cleanly over ~1.5s.
			MedicalShaderBridge.resetDrugRamps();
			MedicalDetailedState adren = makeDetailedState(440.0f, 100.0f, 100.0f, 0.0f, 0.0f, 0.0f, 15.0f);
			MedicalShaderBridge.stepDrugRamps(adren, 0.05f);
			float earlyAdren = MedicalShaderBridge.adrenalineIntensity01();
			assertTrue(earlyAdren > 0.0f && earlyAdren < 0.35f, "Adrenaline onset must not 1-frame snap, got " + earlyAdren);
			for (int i = 0; i < 12; i++) {
				MedicalShaderBridge.stepDrugRamps(adren, 0.05f);
			}
			assertTrue(MedicalShaderBridge.adrenalineIntensity01() >= 0.95f, "Adrenaline must reach peak by ~0.65s");

			float maxPulse = 0.0f;
			for (int i = 0; i <= 40; i++) {
				float p = MedicalShaderBridge.adrenalineHeartbeatPulse01(i * 0.05f);
				assertTrue(Float.isFinite(p) && p >= 0.0f && p <= 1.0f, "heartbeat pulse out of [0,1]: " + p);
				maxPulse = Math.max(maxPulse, p);
			}
			assertTrue(maxPulse > 0.8f, "heartbeat pulse must peak > 0.8");
			assertEquals(0.0f, MedicalShaderBridge.adrenalineHeartbeatPulse01(Float.NaN), 1e-6f);

			MedicalDetailedState healthy = makeDetailedState(440.0f, 100.0f, 100.0f, 0.0f, 0.0f, 0.0f, 0.0f);
			for (int i = 0; i < 10; i++) {
				MedicalShaderBridge.stepDrugRamps(healthy, 0.05f);
			}
			float midFade = MedicalShaderBridge.adrenalineIntensity01();
			assertTrue(midFade > 0.1f && midFade < 0.95f, "Adrenaline fade must be smooth at 0.5s, got " + midFade);
			for (int i = 0; i < 24; i++) {
				MedicalShaderBridge.stepDrugRamps(healthy, 0.05f);
			}
			assertEquals(0.0f, MedicalShaderBridge.adrenalineIntensity01(), 1e-5f, "Adrenaline must fade cleanly to 0");
		} finally {
			MedicalShaderBridge.resetDrugRamps();
		}
	}

	@Test
	void drug_audio_pitch_distortion_and_lowpass_gainhf_stay_bounded_and_neutral_when_inactive() {
		// Neutral when inactive
		assertEquals(1.0f, MedicalAudioController.computeDrugVolumeMultiplier(0.0f, 0.0f), 1e-5f);
		assertEquals(1.0f, MedicalAudioController.computeDrugPitchMultiplier(0.0f, 0.0f, 1.5f), 1e-5f);
		assertEquals(1.0f, MedicalAudioController.computeDrugLowPassGainHf(0.0f, 0.0f), 1e-5f);

		// Adrenaline: mild volume focus, taut pitch, genuine low-pass muffling (~0.44), strong healthy BPM (112..136)
		assertEquals(0.70f, MedicalAudioController.computeDrugVolumeMultiplier(1.0f, 0.0f), 1e-4f);
		assertEquals(0.97f, MedicalAudioController.computeDrugPitchMultiplier(1.0f, 0.0f, 2.0f), 1e-4f);
		float adrenHf = MedicalAudioController.computeDrugLowPassGainHf(1.0f, 0.0f);
		assertTrue(Float.isFinite(adrenHf) && adrenHf >= 0.15f && adrenHf <= 1.0f && Math.abs(adrenHf - 0.44f) < 1e-3f);
		float healthyAdrenBpm = MedicalAudioController.computeHeartbeatBpm(440.0f, 440.0f, 0.0f, 15.0f);
		assertTrue(healthyAdrenBpm >= 112.0f && healthyAdrenBpm <= 136.0f, "healthy adrenaline BPM: " + healthyAdrenBpm);

		// Morphine: noticeable woozy pitch warp in [0.5, 2.0] and deep low-pass GainHF (~0.22) in [0.15, 1.0]
		float minPitch = Float.POSITIVE_INFINITY;
		float maxPitch = Float.NEGATIVE_INFINITY;
		for (int i = 0; i <= 100; i++) {
			float pitch = MedicalAudioController.computeDrugPitchMultiplier(0.0f, 1.0f, i * 0.1f);
			assertTrue(Float.isFinite(pitch) && pitch >= 0.5f && pitch <= 2.0f, "Morphine pitch out of bounds: " + pitch);
			minPitch = Math.min(minPitch, pitch);
			maxPitch = Math.max(maxPitch, pitch);
		}
		assertTrue(minPitch < 0.82f && maxPitch > minPitch + 0.05f, "Morphine pitch must wobble downward: " + minPitch + ".." + maxPitch);
		float morphHf = MedicalAudioController.computeDrugLowPassGainHf(0.0f, 1.0f);
		assertTrue(Float.isFinite(morphHf) && morphHf >= 0.15f && morphHf <= 1.0f && Math.abs(morphHf - 0.22f) < 1e-3f);
		assertEquals(0.72f, MedicalAudioController.computeDrugVolumeMultiplier(0.0f, 1.0f), 1e-4f);

		// NaN / extreme bounds safety
		float nanPitch = MedicalAudioController.computeDrugPitchMultiplier(Float.NaN, Float.POSITIVE_INFINITY, Float.NaN);
		float nanHf = MedicalAudioController.computeDrugLowPassGainHf(Float.NaN, -3.0f);
		float extremeHf = MedicalAudioController.computeDrugLowPassGainHf(5.0f, 5.0f);
		assertTrue(Float.isFinite(nanPitch) && nanPitch >= 0.5f && nanPitch <= 2.0f);
		assertTrue(Float.isFinite(nanHf) && nanHf >= 0.15f && nanHf <= 1.0f);
		assertTrue(Float.isFinite(extremeHf) && extremeHf >= 0.15f && extremeHf <= 1.0f);
	}

	private static MedicalDetailedState makeDetailedState(
		float totalHp,
		float energy,
		float hydration,
		float effectivePain01,
		float painkillerStrength,
		float nausea01,
		float adrenalineS
	) {
		float scale = Math.clamp(totalHp / 440.0f, 0.0f, 1.0f);
		List<DetailedZoneEntry> zones = List.of(
			new DetailedZoneEntry(BodyZone.HEAD, 35.0f * scale, 35.0f, 35.0f, 0, List.of()),
			new DetailedZoneEntry(BodyZone.THORAX, 85.0f * scale, 85.0f, 85.0f, 0, List.of()),
			new DetailedZoneEntry(BodyZone.STOMACH, 70.0f * scale, 70.0f, 70.0f, 0, List.of()),
			new DetailedZoneEntry(BodyZone.LEFT_ARM, 60.0f * scale, 60.0f, 60.0f, 0, List.of()),
			new DetailedZoneEntry(BodyZone.RIGHT_ARM, 60.0f * scale, 60.0f, 60.0f, 0, List.of()),
			new DetailedZoneEntry(BodyZone.LEFT_LEG, 65.0f * scale, 65.0f, 65.0f, 0, List.of()),
			new DetailedZoneEntry(BodyZone.RIGHT_LEG, 65.0f * scale, 65.0f, 65.0f, 0, List.of())
		);
		return new MedicalDetailedState(
			1, LifeStateKind.ALIVE, 0.0f, 0.0f, 0, new float[3],
			energy, hydration, effectivePain01, effectivePain01,
			painkillerStrength > 0.0f ? 60.0f : 0.0f, painkillerStrength,
			nausea01, nausea01, adrenalineS, 0, 0, 0, 1.0f,
			new WeaponModsWire(1, 1, 1, 1, 1, 0), zones
		);
	}
}

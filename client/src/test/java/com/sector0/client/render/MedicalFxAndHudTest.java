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

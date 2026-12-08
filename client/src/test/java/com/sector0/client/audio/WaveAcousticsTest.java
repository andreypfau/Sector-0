package com.sector0.client.audio;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.google.gson.stream.JsonReader;
import com.google.gson.stream.JsonToken;
import com.sector0.client.audio.AcousticTrackBuffer.EmissionSolution;
import com.sector0.client.audio.Sector0AudioEngine.DetonationMarker;
import com.sector0.client.audio.Sector0AudioEngine.DetonationSourceKind;
import com.sector0.client.audio.Sector0AudioEngine.HeadsetAlertKind;
import com.sector0.client.audio.Sector0AudioEngine.HeadsetAlertState;
import com.sector0.client.audio.Sector0AudioEngine.PairedEventSlot;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.BlastWaveEvent;
import com.sector0.client.protocol.Sector0Messages.GrenadeEvent;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.ProjectileImpact;
import com.sector0.client.protocol.Sector0Messages.UavDespawn;
import com.sector0.client.protocol.Sector0Messages.UavDropProjectile;
import com.sector0.client.protocol.Sector0Messages.UavSpawn;
import com.sector0.client.radio.RadioOpenAlMixer;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.RecordedImpact;
import com.sector0.client.uav.UavAssetRegistry;
import com.sector0.client.uav.UavCameraState;
import java.io.InputStream;
import java.io.StringReader;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayDeque;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import net.minecraft.client.resources.sounds.SoundInstance.Attenuation;
import net.minecraft.sounds.SoundEvent;
import net.minecraft.sounds.SoundSource;
import net.minecraft.world.phys.Vec3;
import org.junit.jupiter.api.Test;

final class WaveAcousticsTest {

	private static final List<String> ALL_23_AUDIO_KEYS = List.of(
		"uav.shahed_engine_loop",
		"uav.shahed_dive_scream",
		"uav.rato_launch",
		"uav.shahed_explosion",
		"uav.puma_motor_loop",
		"uav.lancet_dive_whine",
		"uav.fpv_scream_loop",
		"uav.mavic_buzz_loop",
		"uav.catapult_launch",
		"uav.drop_servo_click",
		"ew.jammer_hum_loop",
		"ew.mag_clamp",
		"ew.destroyed_sparks",
		"ew.radio_static_loop",
		"ew.signal_lost_beep",
		"grenade.pin_pull",
		"grenade.spoon_pop",
		"grenade.bounce",
		"grenade.frag_blast",
		"ballistics.supersonic_crack",
		"ballistics.shrapnel_whiz",
		"ballistics.shrapnel_armor_ping",
		"ui.uav_launch_beep"
	);

	@Test
	void acousticTrackBufferConvergesWithinFiveMsAndComputesExactDoppler() {
		// 1) Approaching source at v = 51 m/s, current distance d = 800 m at t_now = 10.0 s.
		// Exact analytical emission time: t_now - t_e = 800 / (343 - 51) = 2.739726027 s.
		AcousticTrackBuffer approach = new AcousticTrackBuffer();
		double tNow = 10.0;
		double speed = 51.0;
		for (int i = 0; i <= 140; i++) { // 7.0 s at 20 Hz -> wraps 128-slot ring buffer cleanly.
			double t = 3.0 + i * 0.05;
			double x = 800.0 + speed * (tNow - t);
			approach.recordSample(t, x, 120.0, 0.0, -speed, 0.0, 0.0);
		}
		assertEquals(AcousticTrackBuffer.CAPACITY, approach.size());

		EmissionSolution appSol = approach.solveRetardedEmission(tNow, 0.0, 120.0, 0.0);
		assertTrue(appSol.valid());
		double exactDelayApp = 800.0 / (343.0 - 51.0);
		double exactEmitApp = tNow - exactDelayApp;
		assertTrue(
			Math.abs(appSol.emissionTimeSec() - exactEmitApp) < 0.005,
			"retarded-time solver must converge within < 5 ms, error="
				+ Math.abs(appSol.emissionTimeSec() - exactEmitApp) * 1000.0 + " ms"
		);
		assertEquals(1.175f, appSol.dopplerRatio(), 0.01f, "approaching Doppler at 51 m/s");

		// 2) Receding source at v = 51 m/s, current distance d = 800 m at t_now = 10.0 s.
		AcousticTrackBuffer recede = new AcousticTrackBuffer();
		for (int i = 0; i <= 140; i++) {
			double t = 3.0 + i * 0.05;
			double x = 800.0 - speed * (tNow - t);
			recede.recordSample(t, x, 120.0, 0.0, speed, 0.0, 0.0);
		}
		EmissionSolution recSol = recede.solveRetardedEmission(tNow, 0.0, 120.0, 0.0);
		assertTrue(recSol.valid());
		double exactDelayRec = 800.0 / (343.0 + 51.0);
		double exactEmitRec = tNow - exactDelayRec;
		assertTrue(
			Math.abs(recSol.emissionTimeSec() - exactEmitRec) < 0.005,
			"receding retarded-time solver must converge within < 5 ms, error="
				+ Math.abs(recSol.emissionTimeSec() - exactEmitRec) * 1000.0 + " ms"
		);
		assertEquals(0.871f, recSol.dopplerRatio(), 0.01f, "receding Doppler at 51 m/s");

		// 3) Clamping [0.55, 1.85] at extreme speeds and non-finite input safety.
		AcousticTrackBuffer extreme = new AcousticTrackBuffer();
		extreme.recordSample(1.0, 500.0, 0.0, 0.0, -330.0, 0.0, 0.0);
		extreme.recordSample(2.0, 170.0, 0.0, 0.0, -330.0, 0.0, 0.0);
		EmissionSolution fastApp = extreme.solveRetardedEmission(2.0, 0.0, 0.0, 0.0);
		assertTrue(fastApp.valid());
		assertEquals(1.85f, fastApp.dopplerRatio(), 1e-5f);

		AcousticTrackBuffer extremeRec = new AcousticTrackBuffer();
		extremeRec.recordSample(1.0, 170.0, 0.0, 0.0, 400.0, 0.0, 0.0);
		extremeRec.recordSample(2.0, 570.0, 0.0, 0.0, 400.0, 0.0, 0.0);
		EmissionSolution fastRec = extremeRec.solveRetardedEmission(2.0, 0.0, 0.0, 0.0);
		assertTrue(fastRec.valid());
		assertEquals(0.55f, fastRec.dopplerRatio(), 1e-5f);

		extremeRec.recordSample(Double.NaN, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
		extremeRec.recordSample(3.0, Double.POSITIVE_INFINITY, 0.0, 0.0, 0.0, 0.0, 0.0);
		EmissionSolution nanListener = extremeRec.solveRetardedEmission(2.0, Double.NaN, 0.0, 0.0);
		assertFalse(nanListener.valid());
		assertEquals(1.0f, nanListener.dopplerRatio(), 1e-5f);

		// 4) Backward timestamp jump clears stale timeline and continues tracking cleanly.
		AcousticTrackBuffer clockReset = new AcousticTrackBuffer();
		clockReset.recordSample(10.0, 100.0, 0.0, 0.0, -51.0, 0.0, 0.0);
		clockReset.recordSample(10.05, 97.45, 0.0, 0.0, -51.0, 0.0, 0.0);
		assertEquals(2, clockReset.size());
		clockReset.recordSample(1.0, 300.0, 0.0, 0.0, -51.0, 0.0, 0.0);
		assertEquals(1, clockReset.size(), "backward timestamp jump must reset stale track");
		clockReset.recordSample(1.05, 297.45, 0.0, 0.0, -51.0, 0.0, 0.0);
		assertEquals(2, clockReset.size());
		EmissionSolution resetSol = clockReset.solveRetardedEmission(1.05, 0.0, 0.0, 0.0);
		assertTrue(resetSol.valid());
		assertEquals(1.175f, resetSol.dopplerRatio(), 0.015f);
	}

	@Test
	void all23UavEwGrenadeShrapnelAcousticsKeysAndValidOggResourcesExist() throws Exception {
		Path soundsJsonPath = Path.of("src/main/resources/assets/sector0/sounds.json");
		byte[] rawBytes = Files.readAllBytes(soundsJsonPath);
		assertFalse(
			rawBytes.length >= 3 && (rawBytes[0] & 0xFF) == 0xEF && (rawBytes[1] & 0xFF) == 0xBB && (rawBytes[2] & 0xFF) == 0xBF,
			"sounds.json MUST be UTF-8 without BOM"
		);
		String soundsJson = new String(rawBytes, StandardCharsets.UTF_8);

		// Strict top-level duplicate-key check.
		Set<String> seenTopKeys = new HashSet<>();
		try (JsonReader reader = new JsonReader(new StringReader(soundsJson))) {
			reader.beginObject();
			while (reader.hasNext() && reader.peek() != JsonToken.END_OBJECT) {
				String key = reader.nextName();
				assertTrue(seenTopKeys.add(key), "duplicate key in sounds.json: " + key);
				reader.skipValue();
			}
		}

		JsonObject root = JsonParser.parseString(soundsJson).getAsJsonObject();
		assertEquals(23, ALL_23_AUDIO_KEYS.size());

		for (String key : ALL_23_AUDIO_KEYS) {
			assertTrue(root.has(key), "missing key in sounds.json: " + key);
			JsonObject entry = root.getAsJsonObject(key);
			JsonArray soundsArr = entry.getAsJsonArray("sounds");
			assertNotNull(soundsArr);
			assertTrue(soundsArr.size() > 0);
			for (JsonElement elem : soundsArr) {
				String name = elem.isJsonPrimitive() ? elem.getAsString() : elem.getAsJsonObject().get("name").getAsString();
				assertTrue(name.startsWith("sector0:"));
				String rel = name.substring("sector0:".length());
				String resourcePath = "/assets/sector0/sounds/" + rel + ".ogg";
				try (InputStream in = WaveAcousticsTest.class.getResourceAsStream(resourcePath)) {
					assertNotNull(in, "missing classpath OGG resource: " + resourcePath);
					byte[] ogg = in.readAllBytes();
					assertTrue(ogg.length > 64, "empty/tiny OGG resource: " + resourcePath);
					assertEquals((byte) 'O', ogg[0], "invalid OggS header[0] in " + resourcePath);
					assertEquals((byte) 'g', ogg[1], "invalid OggS header[1] in " + resourcePath);
					assertEquals((byte) 'g', ogg[2], "invalid OggS header[2] in " + resourcePath);
					assertEquals((byte) 'S', ogg[3], "invalid OggS header[3] in " + resourcePath);
				}
			}
		}

		// Verify all 23 SoundEvent constants in Sector0AudioEngine match sounds.json.
		SoundEvent[] events = {
			Sector0AudioEngine.UAV_SHAHED_ENGINE_LOOP,
			Sector0AudioEngine.UAV_SHAHED_DIVE_SCREAM,
			Sector0AudioEngine.UAV_RATO_LAUNCH,
			Sector0AudioEngine.UAV_SHAHED_EXPLOSION,
			Sector0AudioEngine.UAV_PUMA_MOTOR_LOOP,
			Sector0AudioEngine.UAV_LANCET_DIVE_WHINE,
			Sector0AudioEngine.UAV_FPV_SCREAM_LOOP,
			Sector0AudioEngine.UAV_MAVIC_BUZZ_LOOP,
			Sector0AudioEngine.UAV_CATAPULT_LAUNCH,
			Sector0AudioEngine.UAV_DROP_SERVO_CLICK,
			Sector0AudioEngine.EW_JAMMER_HUM_LOOP,
			Sector0AudioEngine.EW_MAG_CLAMP,
			Sector0AudioEngine.EW_DESTROYED_SPARKS,
			Sector0AudioEngine.EW_RADIO_STATIC_LOOP,
			Sector0AudioEngine.EW_SIGNAL_LOST_BEEP,
			Sector0AudioEngine.GRENADE_PIN_PULL,
			Sector0AudioEngine.GRENADE_SPOON_POP,
			Sector0AudioEngine.GRENADE_BOUNCE,
			Sector0AudioEngine.GRENADE_FRAG_BLAST,
			Sector0AudioEngine.SUPERSONIC_CRACK,
			Sector0AudioEngine.BALLISTICS_SHRAPNEL_WHIZ,
			Sector0AudioEngine.BALLISTICS_SHRAPNEL_ARMOR_PING,
			Sector0AudioEngine.UI_UAV_LAUNCH_BEEP
		};
		for (SoundEvent ev : events) {
			assertNotNull(ev);
			assertEquals("sector0", ev.location().getNamespace());
			assertTrue(root.has(ev.location().getPath()), "missing SoundEvent in sounds.json: " + ev.location());
		}

		// Check attenuation distances match the specs across all 23 keys and tickUavLoops cutoffs.
		Map<String, Integer> expectedAtten = Map.ofEntries(
			Map.entry("uav.shahed_engine_loop", 1000),
			Map.entry("uav.shahed_dive_scream", 1000),
			Map.entry("uav.rato_launch", 950),
			Map.entry("uav.shahed_explosion", 1400),
			Map.entry("ballistics.supersonic_crack", 64),
			Map.entry("ballistics.shrapnel_whiz", 48),
			Map.entry("ballistics.shrapnel_armor_ping", 64),
			Map.entry("uav.puma_motor_loop", 360),
			Map.entry("uav.lancet_dive_whine", 520),
			Map.entry("uav.fpv_scream_loop", 260),
			Map.entry("uav.mavic_buzz_loop", 180),
			Map.entry("uav.catapult_launch", 96),
			Map.entry("uav.drop_servo_click", 24),
			Map.entry("ew.jammer_hum_loop", 32),
			Map.entry("ew.mag_clamp", 36),
			Map.entry("ew.destroyed_sparks", 48),
			Map.entry("ew.radio_static_loop", 8),
			Map.entry("ew.signal_lost_beep", 8),
			Map.entry("grenade.pin_pull", 16),
			Map.entry("grenade.spoon_pop", 20),
			Map.entry("grenade.bounce", 28),
			Map.entry("grenade.frag_blast", 320),
			Map.entry("ui.uav_launch_beep", 8)
		);
		assertEquals(ALL_23_AUDIO_KEYS.size(), expectedAtten.size());
		for (var e : expectedAtten.entrySet()) {
			int actual = root.getAsJsonObject(e.getKey())
				.getAsJsonArray("sounds").get(0).getAsJsonObject()
				.get("attenuation_distance").getAsInt();
			assertEquals(e.getValue().intValue(), actual, "attenuation_distance mismatch for " + e.getKey());
		}

		assertEquals(
			expectedAtten.get("uav.shahed_engine_loop").doubleValue(),
			Sector0AudioEngine.uavLoopAttenuationDistanceM(UavAssetRegistry.ID_SHAHED_136), 1e-6
		);
		assertEquals(
			expectedAtten.get("uav.puma_motor_loop").doubleValue(),
			Sector0AudioEngine.uavLoopAttenuationDistanceM(UavAssetRegistry.ID_RQ20_PUMA), 1e-6
		);
		assertEquals(
			expectedAtten.get("uav.lancet_dive_whine").doubleValue(),
			Sector0AudioEngine.uavLoopAttenuationDistanceM(UavAssetRegistry.ID_LANCET_3), 1e-6
		);
		assertEquals(
			expectedAtten.get("uav.fpv_scream_loop").doubleValue(),
			Sector0AudioEngine.uavLoopAttenuationDistanceM(UavAssetRegistry.ID_FPV_QUAD_10), 1e-6
		);
		assertEquals(
			expectedAtten.get("uav.mavic_buzz_loop").doubleValue(),
			Sector0AudioEngine.uavLoopAttenuationDistanceM(UavAssetRegistry.ID_MAVIC_3T), 1e-6
		);
	}

	@Test
	void operatorWorldSoundDuckingIsQuarterWhenUavCameraActiveAndFullWhenInactive() {
		assertEquals(0.25f, Sector0AudioEngine.computeOperatorWorldDuckGain(true), 1e-6f);
		assertEquals(1.0f, Sector0AudioEngine.computeOperatorWorldDuckGain(false), 1e-6f);
		assertEquals(0.25f, Sector0AudioEngine.computeWorldDuckGain(1.0f, true), 1e-6f);
		assertEquals(1.0f, Sector0AudioEngine.computeWorldDuckGain(1.0f, false), 1e-6f);
		assertEquals(0.125f, Sector0AudioEngine.computeWorldDuckGain(0.50f, true), 1e-6f);

		ClientWorldState world = new ClientWorldState();
		UavCameraState uavCam = new UavCameraState();
		Sector0AudioEngine engine = new Sector0AudioEngine(world, null, uavCam);
		assertEquals(1.0f, engine.effectiveWorldDuckGain(), 1e-6f);

		world.apply(
			new UavSpawn(
				77, 0, 10, 1, UavAssetRegistry.ID_FPV_QUAD_10, "pg7vl_warhead", 0,
				new double[] {0.0, 70.0, 0.0}, new float[] {0.0f, 0.0f, 0.0f},
				0.0f, 0.0f, 0.0f, 0, 0.0f, List.of(), new double[] {0.0, 70.0, 0.0}
			),
			1000L
		);
		uavCam.attach(world.activeUav(77).orElseThrow());
		assertTrue(uavCam.isActive());
		assertEquals(0.25f, engine.effectiveWorldDuckGain(), 1e-6f);
		assertFalse(Sector0AudioEngine.isSoundDuckedByOperatorCamera(Sector0AudioEngine.EW_RADIO_STATIC_LOOP));
		assertFalse(Sector0AudioEngine.isSoundDuckedByOperatorCamera(Sector0AudioEngine.EW_SIGNAL_LOST_BEEP));
		assertTrue(Sector0AudioEngine.isSoundDuckedByOperatorCamera(Sector0AudioEngine.UAV_DROP_SERVO_CLICK));
		assertFalse(Sector0AudioEngine.isSoundDuckedByOperatorCamera(Sector0AudioEngine.UI_UAV_LAUNCH_BEEP));
		assertTrue(Sector0AudioEngine.isSoundDuckedByOperatorCamera(Sector0AudioEngine.UAV_SHAHED_ENGINE_LOOP));
		assertTrue(Sector0AudioEngine.isSoundDuckedByOperatorCamera(Sector0AudioEngine.GRENADE_FRAG_BLAST));

		// Operator body listener anchoring when UAV camera is far away.
		Vec3 droneCamPos = new Vec3(1200.0, 140.0, -900.0);
		Vec3 bodyEyePos = new Vec3(10.0, 65.62, 12.0);
		assertEquals(bodyEyePos, Sector0AudioEngine.selectListenerPosition(true, droneCamPos, bodyEyePos));
		assertEquals(droneCamPos, Sector0AudioEngine.selectListenerPosition(false, droneCamPos, bodyEyePos));
		assertEquals(bodyEyePos, Sector0AudioEngine.selectListenerPosition(false, null, bodyEyePos));

		// RadioOpenAlMixer keeps own headset un-ducked while world cab/peer speakers duck by 0.25x.
		assertEquals(0.80f, RadioOpenAlMixer.computeOwnHandheldGain(0.80f, 1.0f), 1e-5f);
		assertEquals(0.25f * 0.55f, RadioOpenAlMixer.computePeerHandheldGain(1.0f, 0.0, 0.25f), 1e-5f);

		uavCam.detach();
		assertEquals(1.0f, engine.effectiveWorldDuckGain(), 1e-6f);
	}

	@Test
	void fpvThrottleModulationRadioStaticAndHeadsetEdgeBeepsBehaveCorrectly() {
		// 1) FPV throttle pitch modulation [0.80..1.45x] alongside Doppler.
		assertEquals(0.80f, Sector0AudioEngine.computeFpvThrottlePitch(0.0f), 1e-5f);
		assertEquals(1.125f, Sector0AudioEngine.computeFpvThrottlePitch(0.5f), 1e-5f);
		assertEquals(1.45f, Sector0AudioEngine.computeFpvThrottlePitch(1.0f), 1e-5f);
		assertEquals(0.80f, Sector0AudioEngine.computeFpvThrottlePitch(-0.5f), 1e-5f);
		assertEquals(1.45f, Sector0AudioEngine.computeFpvThrottlePitch(2.0f), 1e-5f);

		float hoverPitch = Sector0AudioEngine.computeFpvLoopPitch(1.0f, 0.0f);
		float fullDivePitch = Sector0AudioEngine.computeFpvLoopPitch(1.15f, 1.0f);
		assertEquals(0.80f, hoverPitch, 1e-5f);
		assertTrue(fullDivePitch > 1.45f && fullDivePitch <= 2.0f);

		// 2) Radio static loop scales with (1 - link_q), muted when inactive or intact fiber.
		assertEquals(0.0f, Sector0AudioEngine.computeRadioStaticVolume(false, false, false, 0.1f), 1e-6f);
		assertEquals(0.0f, Sector0AudioEngine.computeRadioStaticVolume(true, true, false, 0.0f), 1e-6f);
		assertTrue(Sector0AudioEngine.computeRadioStaticVolume(true, true, true, 1.0f) > 0.80f);
		assertEquals(0.0f, Sector0AudioEngine.computeRadioStaticVolume(true, false, false, 1.0f), 1e-6f);
		float lowInterf = Sector0AudioEngine.computeRadioStaticVolume(true, false, false, 0.70f);
		float midInterf = Sector0AudioEngine.computeRadioStaticVolume(true, false, false, 0.40f);
		float lostInterf = Sector0AudioEngine.computeRadioStaticVolume(true, false, false, 0.02f);
		assertTrue(lowInterf > 0.10f && midInterf > lowInterf && lostInterf > midInterf);

		// 3) Edge transitions for ew.signal_lost_beep (lost-link <= 0.08, fiber snap, OpticalLock).
		HeadsetAlertState s0 = HeadsetAlertState.INACTIVE;
		var r1 = Sector0AudioEngine.evaluateHeadsetAlert(s0, true, 5, 0.80f, false, false, false);
		assertEquals(HeadsetAlertKind.NONE, r1.alert());

		var r2 = Sector0AudioEngine.evaluateHeadsetAlert(r1.nextState(), true, 5, 0.07f, false, false, false);
		assertEquals(HeadsetAlertKind.LINK_LOST, r2.alert());
		var r2Steady = Sector0AudioEngine.evaluateHeadsetAlert(r2.nextState(), true, 5, 0.03f, false, false, false);
		assertEquals(HeadsetAlertKind.NONE, r2Steady.alert(), "must trigger on edge only, not every tick");

		var r3 = Sector0AudioEngine.evaluateHeadsetAlert(r1.nextState(), true, 5, 1.0f, true, true, false);
		assertEquals(HeadsetAlertKind.FIBER_SNAPPED, r3.alert());

		var r4 = Sector0AudioEngine.evaluateHeadsetAlert(r1.nextState(), true, 5, 0.90f, false, false, true);
		assertEquals(HeadsetAlertKind.OPTICAL_LOCK, r4.alert());
		var r4Steady = Sector0AudioEngine.evaluateHeadsetAlert(r4.nextState(), true, 5, 0.90f, false, false, true);
		assertEquals(HeadsetAlertKind.NONE, r4Steady.alert(), "optical lock beep must not spam continuously");
	}

	@Test
	void nonCompetingAudioQueuesPreserveEventsAlongsideVfxDrain() {
		ClientWorldState world = new ClientWorldState();
		long now = 5_000L;

		UavSpawn spawn = new UavSpawn(
			10, 1, 2, 1, UavAssetRegistry.ID_SHAHED_136, "shahed_136_warhead",
			Sector0Flags.UAV_FLAG_RATO_ATTACHED,
			new double[] {0, 65, 0}, new float[] {0, 0, -20},
			0f, 0.3f, 0f, 0, 120f, List.of(), new double[] {0, 64, -500}
		);
		UavDespawn despawn = new UavDespawn(
			10, 0, new double[] {0, 64, -500}, new float[] {0, 1, 0}, Optional.of(3), true
		);
		GrenadeEvent grenade = new GrenadeEvent(
			20, 2, "m67_frag_grenade", 3,
			new double[] {5, 64, 5}, new float[] {2, -1, 0}, new float[] {0, 1, 0}, 2.1f
		);
		UavDropProjectile drop = new UavDropProjectile(
			30, 11, "vog_17_drop", 0, new double[] {12, 100, 12}, new float[] {0, -1, 0}, 0f
		);
		BlastWaveEvent blast = new BlastWaveEvent(
			new double[] {0, 64, -500}, 45f, new float[] {0, 1, 0}, 0f,
			BlastWaveEvent.SOURCE_SHAHED_DETONATION, 195f, 42
		);
		ProjectileImpact fragPing = new ProjectileImpact(
			999, new double[] {1, 65, 1}, new float[] {0, 1, 0},
			ImpactKind.RICOCHET, Optional.of(3), new float[] {0, -1, 0}, 0.0f, 0.0f
		);

		world.apply(spawn, now);
		world.apply(despawn, now);
		world.apply(grenade, now);
		world.apply(drop, now);
		world.apply(blast, now);
		world.apply(fragPing, now);

		// Simulate VFX draining first: audio queues MUST still retain 100% of events.
		assertEquals(1, world.drainPendingUavSpawns().size());
		assertEquals(1, world.drainPendingUavDespawns().size());
		assertEquals(1, world.drainPendingGrenadeEvents().size());
		assertEquals(1, world.drainPendingUavDropEvents().size());
		assertEquals(1, world.drainPendingImpactRecords().size());

		assertEquals(1, world.drainPendingAudioUavSpawns().size());
		assertEquals(1, world.drainPendingAudioUavDespawns().size());
		assertEquals(1, world.drainPendingAudioGrenadeEvents().size());
		assertEquals(1, world.drainPendingAudioUavDropEvents().size());
		assertEquals(1, world.drainPendingAudioBlastWaveEvents().size());
		assertEquals(1, world.drainPendingAudioImpactRecords().size());

		// Second audio drain is empty; clear() wipes queues cleanly.
		assertTrue(world.drainPendingAudioGrenadeEvents().isEmpty());
		assertTrue(Sector0AudioEngine.isShrapnelArmorHit(fragPing, false));
		assertEquals(0.90f, Sector0AudioEngine.selectGrenadeBouncePitch(0.0f), 1e-5f);
		assertEquals(1.15f, Sector0AudioEngine.selectGrenadeBouncePitch(1.0f), 1e-5f);
		assertEquals(10.0f / 950.0f, Sector0AudioEngine.computeShrapnelWhizDelaySeconds(10.0), 1e-5f);

		world.apply(grenade, now + 50L);
		world.clear();
		assertTrue(world.drainPendingAudioGrenadeEvents().isEmpty());

		// Negative guards for shrapnel armor ping & sub-30m continuous wave arrival delay.
		ProjectileImpact cannonHeat = new ProjectileImpact(
			100, new double[] {1, 65, 1}, new float[] {0, 1, 0},
			ImpactKind.RICOCHET, Optional.of(3), new float[] {0, -1, 0}, 120.0f, 0.0f
		);
		assertFalse(Sector0AudioEngine.isShrapnelArmorHit(cannonHeat, false));
		assertFalse(Sector0AudioEngine.isShrapnelArmorHit(fragPing, true));
		assertEquals(0.05f, Sector0AudioEngine.waveArrivalDelaySeconds(17.15), 1e-4f);
	}

	@Test
	void retardedLoopImmunityAndPairedCrossSourceDeduplication() {
		// 1) RetardedLoopSound preserves relative/attenuation mode and clamps volume [0.0, 1.0].
		RetardedLoopSound worldLoop = new RetardedLoopSound(
			Sector0AudioEngine.UAV_FPV_SCREAM_LOOP, SoundSource.PLAYERS, 10.0, 70.0, 20.0, 1.45f, 1.2f, false
		);
		assertFalse(worldLoop.isRelative());
		assertEquals(Attenuation.LINEAR, worldLoop.getAttenuation());
		assertEquals(1.0f, worldLoop.currentVolume(), 1e-5f);
		worldLoop.updateTarget(12.0, 72.0, 22.0, 2.0f, 1.5f);
		worldLoop.tick();
		assertFalse(worldLoop.isRelative());
		assertEquals(Attenuation.LINEAR, worldLoop.getAttenuation());
		assertTrue(worldLoop.currentVolume() <= 1.0f && worldLoop.targetVolume() <= 1.0f);

		RetardedLoopSound headsetLoop = new RetardedLoopSound(
			Sector0AudioEngine.EW_RADIO_STATIC_LOOP, SoundSource.PLAYERS, 0.0, 0.0, 0.0, 0.5f, 1.0f, true
		);
		assertTrue(headsetLoop.isRelative());
		assertEquals(Attenuation.NONE, headsetLoop.getAttenuation());

		// 2) Two simultaneous grenades/VOG-17 blasts at identical coordinates within 100 ms BOTH play once.
		ArrayDeque<PairedEventSlot> blastSlots = new ArrayDeque<>();
		long t0 = 1_000_000_000L;
		long t1 = t0 + 100_000_000L;
		assertTrue(Sector0AudioEngine.claimOrConsumePairedSlot(
			blastSlots, Sector0AudioEngine.BLAST_KIND_ORDNANCE, Sector0AudioEngine.PAIR_BLAST_WAVE,
			Sector0AudioEngine.PAIR_BLAST_ALL, 10.0, 64.0, 10.0, 8.0, t0, Sector0AudioEngine.PAIR_DEDUP_TTL_NS
		));
		assertTrue(Sector0AudioEngine.claimOrConsumePairedSlot(
			blastSlots, Sector0AudioEngine.BLAST_KIND_ORDNANCE, Sector0AudioEngine.PAIR_BLAST_WAVE,
			Sector0AudioEngine.PAIR_BLAST_ALL, 10.0, 64.0, 10.0, 8.0, t1, Sector0AudioEngine.PAIR_DEDUP_TTL_NS
		), "second blast at same position must NOT be silenced");
		assertFalse(Sector0AudioEngine.claimOrConsumePairedSlot(
			blastSlots, Sector0AudioEngine.BLAST_KIND_ORDNANCE, Sector0AudioEngine.PAIR_BLAST_FALLBACK,
			Sector0AudioEngine.PAIR_BLAST_ALL, 10.0, 64.0, 10.0, 8.0, t1, Sector0AudioEngine.PAIR_DEDUP_TTL_NS
		));
		assertFalse(Sector0AudioEngine.claimOrConsumePairedSlot(
			blastSlots, Sector0AudioEngine.BLAST_KIND_ORDNANCE, Sector0AudioEngine.PAIR_BLAST_FALLBACK,
			Sector0AudioEngine.PAIR_BLAST_ALL, 10.0, 64.0, 10.0, 8.0, t1, Sector0AudioEngine.PAIR_DEDUP_TTL_NS
		));

		// Reverse order (fallback arrives before BlastWaveEvent) also plays once cleanly.
		assertTrue(Sector0AudioEngine.claimOrConsumePairedSlot(
			blastSlots, Sector0AudioEngine.BLAST_KIND_ORDNANCE, Sector0AudioEngine.PAIR_BLAST_FALLBACK,
			Sector0AudioEngine.PAIR_BLAST_ALL, 50.0, 64.0, 50.0, 8.0, t1 + 50_000_000L, Sector0AudioEngine.PAIR_DEDUP_TTL_NS
		));
		assertFalse(Sector0AudioEngine.claimOrConsumePairedSlot(
			blastSlots, Sector0AudioEngine.BLAST_KIND_ORDNANCE, Sector0AudioEngine.PAIR_BLAST_WAVE,
			Sector0AudioEngine.PAIR_BLAST_ALL, 50.0, 64.0, 50.0, 8.0, t1 + 60_000_000L, Sector0AudioEngine.PAIR_DEDUP_TTL_NS
		));

		// 3) Two nearby RATO launchers firing within 5 m and 100 ms BOTH play once.
		ArrayDeque<PairedEventSlot> launchSlots = new ArrayDeque<>();
		assertTrue(Sector0AudioEngine.claimOrConsumePairedSlot(
			launchSlots, Sector0AudioEngine.LAUNCH_KIND_RATO, Sector0AudioEngine.PAIR_LAUNCH_SPAWN,
			Sector0AudioEngine.PAIR_LAUNCH_ALL_RATO, 0.0, 64.0, 0.0, 12.0, t0, Sector0AudioEngine.PAIR_DEDUP_TTL_NS
		));
		assertTrue(Sector0AudioEngine.claimOrConsumePairedSlot(
			launchSlots, Sector0AudioEngine.LAUNCH_KIND_RATO, Sector0AudioEngine.PAIR_LAUNCH_SPAWN,
			Sector0AudioEngine.PAIR_LAUNCH_ALL_RATO, 4.5, 64.0, 0.0, 12.0, t1, Sector0AudioEngine.PAIR_DEDUP_TTL_NS
		), "second launcher 4.5 m away must also play launch sound");
		assertFalse(Sector0AudioEngine.claimOrConsumePairedSlot(
			launchSlots, Sector0AudioEngine.LAUNCH_KIND_RATO, Sector0AudioEngine.PAIR_LAUNCH_STATE,
			Sector0AudioEngine.PAIR_LAUNCH_ALL_RATO, 0.0, 64.0, 0.0, 12.0, t1, Sector0AudioEngine.PAIR_DEDUP_TTL_NS
		));
		assertFalse(Sector0AudioEngine.claimOrConsumePairedSlot(
			launchSlots, Sector0AudioEngine.LAUNCH_KIND_RATO, Sector0AudioEngine.PAIR_LAUNCH_STATE,
			Sector0AudioEngine.PAIR_LAUNCH_ALL_RATO, 4.5, 64.0, 0.0, 12.0, t1, Sector0AudioEngine.PAIR_DEDUP_TTL_NS
		));

		// 4) Namespace-isolated UAV vs DROP detonation markers preserve distinct matching impacts.
		ArrayDeque<DetonationMarker> detMarkers = new ArrayDeque<>();
		Sector0AudioEngine.recordAudioDetonation(detMarkers, DetonationSourceKind.UAV, 1, new double[] {10.0, 64.0, 10.0}, t0);
		Sector0AudioEngine.recordAudioDetonation(detMarkers, DetonationSourceKind.DROP, 1, new double[] {10.0, 64.0, 10.0}, t0);
		assertEquals(2, detMarkers.size());
		RecordedImpact dropImpact = new RecordedImpact(
			new ProjectileImpact(1, new double[] {10.5, 64.0, 10.0}, new float[] {0, 1, 0}, ImpactKind.PENETRATION, Optional.of(9), new float[] {0, -1, 0}, 40.0f, 0.5f),
			false, 1000L
		);
		RecordedImpact uavImpact = new RecordedImpact(
			new ProjectileImpact(1, new double[] {10.0, 64.0, 10.0}, new float[] {0, 1, 0}, ImpactKind.PENETRATION, Optional.of(9), new float[] {0, -1, 0}, 280.0f, 45.0f),
			false, 1000L
		);
		assertTrue(Sector0AudioEngine.tryConsumeAudioDetonation(detMarkers, dropImpact, t0 + 10_000_000L));
		assertEquals(1, detMarkers.size());
		assertEquals(DetonationSourceKind.UAV, detMarkers.peekFirst().sourceKind());
		assertTrue(Sector0AudioEngine.tryConsumeAudioDetonation(detMarkers, uavImpact, t0 + 10_000_000L));
		assertTrue(detMarkers.isEmpty());
	}
}

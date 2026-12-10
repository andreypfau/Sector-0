package com.sector0.client.vfx;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.sector0.client.audio.ConcussionAudioMixer;
import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.input.CameraShakeController;
import com.sector0.client.input.CameraShakeController.ShakeOffset;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.protocol.Sector0Messages.BlastWaveEvent;
import com.sector0.client.protocol.Sector0Messages.VehicleSpawn;
import com.sector0.client.render.Sector0ShaderBridge;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.vfx.ConcussionController.SwayDeg;
import com.sector0.client.vfx.SupersonicCrackSolver.CrackEvent;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Optional;
import org.joml.Matrix4f;
import org.junit.jupiter.api.Test;

final class ConcussionAndBlastWaveTest {

	@Test
	void blastWaveArrivesAtPhysicalSpeedOfSoundDelay() {
		assertEquals(1.0f, BlastWaveScheduler.arrivalDelaySeconds(343.0), 1e-4f);
		assertEquals(0.0f, BlastWaveScheduler.arrivalDelaySeconds(0.0), 1e-6f);
		assertEquals(0.0f, BlastWaveScheduler.arrivalDelaySeconds(Double.NaN), 1e-6f);

		BlastWaveScheduler scheduler = new BlastWaveScheduler();
		CameraShakeController shake = new CameraShakeController();
		ConcussionController concussion = new ConcussionController();

		// Large 45 kg blast 343 m away: arrives at ~1.0 s.
		BlastWaveEvent event = new BlastWaveEvent(
			new double[] {343.0, 64.0, 0.0},
			45.0f,
			new float[] {0.0f, 1.0f, 0.0f},
			0.0f,
			BlastWaveEvent.SOURCE_EXPLOSION,
			800.0f,
			100
		);
		scheduler.enqueue(event, 0.0, 64.0, 0.0);
		assertEquals(1, scheduler.pendingCount());

		// Advance 0.90 s in 0.05 s steps: shockwave has not arrived yet.
		for (int i = 0; i < 18; i++) {
			int arrived = scheduler.tick(0.05f, 0.0, 64.0, 0.0, false, shake, concussion);
			assertEquals(0, arrived, "blast wave at 343 m must not arrive before ~1.0 s (tick " + i + ")");
		}
		assertEquals(0.0f, shake.trauma(), 1e-6f);
		assertEquals(0.0f, concussion.intensity(), 1e-6f);
		assertEquals(1, scheduler.pendingCount());

		// Advance another 0.15 s (total 1.05 s): shockwave arrives and triggers rumble/shake.
		int totalArrived = 0;
		for (int i = 0; i < 3; i++) {
			totalArrived += scheduler.tick(0.05f, 0.0, 64.0, 0.0, false, shake, concussion);
		}
		assertEquals(1, totalArrived, "blast wave at 343 m must arrive right around 1.0 s");
		assertEquals(0, scheduler.pendingCount());
		assertTrue(shake.trauma() > 0.05f, "45 kg blast at 343 m should still produce noticeable shockwave tremor");
	}

	@Test
	void enclosedArmorGrantsCompleteConcussionImmunityAndQuarterShake() {
		BlastWaveScheduler exposedSched = new BlastWaveScheduler();
		BlastWaveScheduler enclosedSched = new BlastWaveScheduler();
		CameraShakeController exposedShake = new CameraShakeController();
		CameraShakeController enclosedShake = new CameraShakeController();
		ConcussionController exposedConc = new ConcussionController();
		ConcussionController enclosedConc = new ConcussionController();

		BlastWaveEvent closeBlast = new BlastWaveEvent(
			new double[] {20.0, 64.0, 0.0},
			45.0f,
			new float[] {0.0f, 1.0f, 0.0f},
			0.0f,
			BlastWaveEvent.SOURCE_EXPLOSION,
			750.0f,
			200
		);
		exposedSched.enqueue(closeBlast, 0.0, 64.0, 0.0);
		enclosedSched.enqueue(closeBlast, 0.0, 64.0, 0.0);

		int expArr = exposedSched.tick(0.10f, 0.0, 64.0, 0.0, false, exposedShake, exposedConc);
		int encArr = enclosedSched.tick(0.10f, 0.0, 64.0, 0.0, true, enclosedShake, enclosedConc);
		assertEquals(1, expArr);
		assertEquals(1, encArr);

		// Enclosed armor: strict 0.0 concussion, 0.0 flash, 0.0 tinnitus, 1.0 world audio gain.
		assertEquals(0.0f, enclosedConc.intensity(), 1e-6f, "enclosed seat must have 0.0 concussion");
		assertEquals(0.0f, enclosedConc.flash(), 1e-6f, "enclosed seat must have 0.0 flash");
		assertEquals(0.0f, enclosedConc.tinnitusGain(), 1e-6f);
		assertEquals(1.0f, enclosedConc.worldDuckGain(), 1e-6f);
		assertFalse(enclosedConc.isActive());

		// Exposed player: severe concussion from 45 kg blast at 20 m.
		assertTrue(exposedConc.intensity() > 0.85f, "expected heavy concussion at 20 m from 45 kg blast, got " + exposedConc.intensity());
		assertTrue(exposedShake.trauma() > 0.50f);

		// Enclosed armor receives exact 0.25x damped hull shake relative to exposed listener.
		assertEquals(exposedShake.trauma() * 0.25f, enclosedShake.trauma(), 1e-5f,
			"enclosed crew must receive 0.25x damped camera shake trauma");

		// ConcussionAudioMixer enforces enclosed cutoff even if concussion state were non-zero.
		assertEquals(0.0f, ConcussionAudioMixer.computeTinnitusVolume(exposedConc, true), 1e-6f);
		assertEquals(1.0f, ConcussionAudioMixer.computeWorldDuckGain(exposedConc, true), 1e-6f);
		assertTrue(ConcussionAudioMixer.computeTinnitusVolume(exposedConc, false) > 0.6f);
		assertTrue(ConcussionAudioMixer.computeWorldDuckGain(exposedConc, false) < 0.45f);

		// Boarding an enclosed seat immediately clears active on-foot concussion.
		exposedConc.tick(0.05f, true);
		assertEquals(0.0f, exposedConc.intensity(), 1e-6f);
		assertFalse(exposedConc.isActive());

		// ClientWorldState helper classifies on-foot as exposed and Abrams seat as enclosed.
		ClientWorldState world = new ClientWorldState();
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		assertFalse(ConcussionController.isLocalPlayerEnclosed(world, assets));
		world.apply(
			new VehicleSpawn(1, "m1a2_sepv3_abrams", new double[] {0.0, 64.0, 0.0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f),
			1000L
		);
		world.setLocalSeat(1, "driver");
		assertTrue(ConcussionController.isLocalPlayerEnclosed(world, assets));
	}

	@Test
	void exposedCloseBlastProducesConcussionDecayFlashSwayAndNearbyCannonGivesSubtleTremor() {
		// 1) Close 45 kg explosion at 20 m: Sadovsky overpressure ~36.54 kPa (matching blast_physics.rs) -> concussion ~0.88, duration 3..15 s.
		float p20 = BlastWaveScheduler.computeOverpressureKpa(
			20.0, 45.0f, new float[] {0f, 1f, 0f}, 0.0f, BlastWaveEvent.SOURCE_EXPLOSION, new float[] {1f, 0f, 0f}
		);
		assertEquals(36.54f, p20, 0.5f);

		ConcussionController conc = new ConcussionController();
		conc.applyBlast(p20, false, 1.0f, 0.0f, 0.0f);
		float initIntensity = conc.intensity();
		float initDuration = conc.remainingDurationS();
		assertTrue(initIntensity > 0.0f && initIntensity <= 1.0f);
		assertTrue(initDuration >= 3.0f && initDuration <= 15.0f, "duration must lie in [3, 15] s, got " + initDuration);
		assertTrue(conc.flash() > 0.5f, "expected bright initial flash");
		assertEquals(1.0f - 0.72f * initIntensity, conc.worldDuckGain(), 1e-5f);

		// Vestibular head sway is active and strictly bounded within +/-1.8 deg * intensity.
		boolean sawNonZeroSway = false;
		for (int i = 0; i < 20; i++) {
			SwayDeg sway = conc.sampleSwayDeg(i * 0.25f);
			if (!sway.isZero()) {
				sawNonZeroSway = true;
			}
			float bound = ConcussionController.MAX_SWAY_DEG * conc.intensity() + 1e-4f;
			assertTrue(Math.abs(sway.yawDeg()) <= bound, "yaw sway exceeded bound: " + sway.yawDeg());
			assertTrue(Math.abs(sway.pitchDeg()) <= bound, "pitch sway exceeded bound: " + sway.pitchDeg());
			assertTrue(Math.abs(sway.rollDeg()) <= bound, "roll sway exceeded bound: " + sway.rollDeg());
		}
		assertTrue(sawNonZeroSway, "active concussion must produce vestibular head sway");

		// Flash decays rapidly (~0.45 s) while concussion intensity remains active.
		for (int i = 0; i < 10; i++) {
			conc.tick(0.05f); // 0.50 s total
		}
		assertEquals(0.0f, conc.flash(), 1e-5f, "flash must decay cleanly by ~0.45 s");
		assertTrue(conc.intensity() > 0.5f, "concussion should still persist after 0.5 s");

		// Full duration decays cleanly to exact zero.
		for (int i = 0; i < 320; i++) {
			conc.tick(0.05f); // +16 s
		}
		assertEquals(0.0f, conc.intensity(), 1e-6f);
		assertFalse(conc.isActive());
		assertEquals(SwayDeg.ZERO, conc.sampleSwayDeg(5.0f));

		// 2) Nearby cannon shot (50 m away, 0.16 kg muzzle blast): below 2.8 kPa concussion threshold,
		//    yet still triggers distinct physical tremor & decaying gunfire sway.
		BlastWaveScheduler sched = new BlastWaveScheduler();
		CameraShakeController shake = new CameraShakeController();
		ConcussionController cannonConc = new ConcussionController();

		BlastWaveEvent cannonFront = new BlastWaveEvent(
			new double[] {0.0, 65.0, 50.0},
			0.16f,
			new float[] {0.0f, 0.0f, -1.0f}, // aimed toward listener at z=0
			0.65f,
			BlastWaveEvent.SOURCE_CANNON_MUZZLE,
			150.0f,
			300
		);
		float pFront = BlastWaveScheduler.computeOverpressureKpa(cannonFront, 0.0, 65.0, 0.0);
		float pRear = BlastWaveScheduler.computeOverpressureKpa(
			new BlastWaveEvent(
				new double[] {0.0, 65.0, 50.0}, 0.16f, new float[] {0.0f, 0.0f, 1.0f}, 0.65f,
				BlastWaveEvent.SOURCE_CANNON_MUZZLE, 150.0f, 300
			),
			0.0, 65.0, 0.0
		);
		assertTrue(pFront > pRear * 2.0f, "muzzle blast must be significantly stronger in front than behind");
		assertTrue(pFront > 0.2f && pFront < ConcussionController.OVERPRESSURE_MIN_KPA,
			"50 m tank cannon shot should stay below concussion threshold, got " + pFront + " kPa");

		sched.enqueue(cannonFront, 0.0, 65.0, 0.0);
		int arr = sched.tick(0.20f, 0.0, 65.0, 0.0, false, shake, cannonConc);
		assertEquals(1, arr);
		assertEquals(0.0f, cannonConc.intensity(), 1e-6f, "50 m cannon shot must not concuss");
		assertTrue(shake.trauma() > 0.05f, "50 m cannon shot must trigger physical trauma");
		assertTrue(shake.gunfireSwayIntensity() > 0.25f, "50 m cannon shot must trigger nearby-gunfire rumble sway");

		ShakeOffset shotFrame = shake.sampleWithSway(0.05f, 0.0f, 1.0f);
		assertFalse(shotFrame.isZero(), "50 m cannon shot must produce non-zero camera offset");

		// Decays cleanly back to zero after ~2 s.
		for (int i = 0; i < 50; i++) {
			shake.sampleWithSway(0.05f, 0.0f, 1.0f);
		}
		assertEquals(0.0f, shake.gunfireSwayIntensity(), 1e-5f);
		assertEquals(ShakeOffset.ZERO, shake.sampleWithSway(0.05f, 0.0f, 1.0f));

		// Helmet ricochet / direct stop triggers real concussion flash + tinnitus + FOV punch, respecting enclosed immunity.
		ConcussionController helmetConc = new ConcussionController();
		helmetConc.applyHelmetImpact(true, 0.56f, 0.52f, true);
		assertEquals(0.0f, helmetConc.intensity(), 1e-6f, "enclosed vehicle seat must stay immune to helmet impact concussion");
		helmetConc.applyHelmetImpact(true, 0.56f, 0.52f, false);
		assertTrue(helmetConc.intensity() >= 0.55f, "helmet ricochet must drive strong concussion intensity > 0.28 mild cap");
		assertTrue(helmetConc.flashIntensity() >= 0.50f, "helmet ricochet must emit cranial stun flash");
		assertTrue(helmetConc.consumePendingAcousticRingGain() >= 0.70f, "helmet ricochet must trigger immediate tinnitus ring");
		shake.addFovKick(2.2f, 0.18f);
		assertTrue(shake.sampleFovKickDeg(false) >= 2.0f, "armor/helmet hit must drive crisp 1P FOV impact punch");
	}

	@Test
	void medicalAimSwayMultProducesSmoothLowFrequencyCameraSway() {
		CameraShakeController shake = new CameraShakeController();

		// Healthy player (aimSwayMult <= 1.05): exact zero sway and zero drift.
		assertEquals(ShakeOffset.ZERO, shake.sampleWithSway(0.05f, 0.0f, 1.0f));
		assertEquals(ShakeOffset.ZERO, shake.sampleWithSway(0.05f, 0.0f, 1.05f));

		// Injured player (aimSwayMult = 1.6 vs 2.6): smooth low-frequency sway scales with injury severity.
		double maxMild = 0.0;
		double maxSevere = 0.0;
		CameraShakeController mildShake = new CameraShakeController();
		CameraShakeController severeShake = new CameraShakeController();
		for (int i = 0; i < 40; i++) {
			ShakeOffset m = mildShake.sampleWithSway(0.05f, 0.0f, 1.6f);
			ShakeOffset s = severeShake.sampleWithSway(0.05f, 0.0f, 2.6f);
			maxMild = Math.max(maxMild, Math.hypot(m.yawDeg(), m.pitchDeg()));
			maxSevere = Math.max(maxSevere, Math.hypot(s.yawDeg(), s.pitchDeg()));
		}
		assertTrue(maxMild > 0.10, "aimSwayMult=1.6 must add noticeable smooth sway, got " + maxMild);
		assertTrue(maxSevere > maxMild * 2.0, "higher aimSwayMult must scale sway proportionally");
		assertTrue(maxSevere < 1.5, "medical sway must remain smooth and controllable, got " + maxSevere);
	}

	@Test
	void supersonicCrackSolverFiresOnceForCloseLargeCaliberSupersonicRoundsOnly() {
		SupersonicCrackSolver solver = new SupersonicCrackSolver();
		CameraShakeController exposedShake = new CameraShakeController();
		CameraShakeController enclosedShake = new CameraShakeController();

		// 1) Subsonic 120 mm round passing 3 m away -> ignored.
		assertTrue(solver.evaluateSegment(
			1, 0.0, 65.0, 20.0, 0.0, 65.0, -20.0, 300.0f, 120.0f, 3.0, 65.0, 0.0, false, exposedShake
		).isEmpty());
		assertEquals(0.0f, exposedShake.trauma(), 1e-6f);

		// 2) Small-caliber 12.7 mm supersonic bullet passing 3 m away -> ignored (< 40 mm).
		assertTrue(solver.evaluateSegment(
			2, 0.0, 65.0, 20.0, 0.0, 65.0, -20.0, 850.0f, 12.7f, 3.0, 65.0, 0.0, false, exposedShake
		).isEmpty());
		assertEquals(0.0f, exposedShake.trauma(), 1e-6f);

		// 3) Distant supersonic 120 mm APFSDS passing 12 m away (>= 10 m) -> ignored.
		assertTrue(solver.evaluateSegment(
			3, 0.0, 65.0, 40.0, 0.0, 65.0, -40.0, 1680.0f, 120.0f, 12.0, 65.0, 0.0, false, exposedShake
		).isEmpty());
		assertEquals(0.0f, exposedShake.trauma(), 1e-6f);

		// 4) Supersonic 120 mm APFSDS passing 5 m away (exposed) -> fires ONCE with 0.08 micro-flinch!
		Optional<CrackEvent> crackOpt = solver.evaluateSegment(
			42, 0.0, 65.0, 40.0, 0.0, 65.0, -40.0, 1680.0f, 120.0f, 5.0, 65.0, 0.0, false, exposedShake
		);
		assertTrue(crackOpt.isPresent(), "expected supersonic crack for 120 mm APFSDS at 5 m");
		CrackEvent crack = crackOpt.get();
		assertEquals(42, crack.projectileId());
		assertEquals(5.0f, crack.closestDistanceM(), 1e-3f);
		assertEquals(SupersonicCrackSolver.FLINCH_TRAUMA_EXPOSED, crack.flinchTrauma(), 1e-6f);
		assertEquals(0.08f, exposedShake.trauma(), 1e-6f);

		// Second segment for the same projectile ID must NOT fire again.
		assertTrue(solver.evaluateSegment(
			42, 0.0, 65.0, -40.0, 0.0, 65.0, -80.0, 1660.0f, 120.0f, 5.0, 65.0, -45.0, false, exposedShake
		).isEmpty(), "supersonic crack must fire at most once per projectile ID");
		assertEquals(0.08f, exposedShake.trauma(), 1e-6f);

		// 5) Enclosed crew receives damped 0.02f micro-flinch and lower crack volume.
		Optional<CrackEvent> enclosedCrack = solver.evaluateSegment(
			43, 0.0, 65.0, 40.0, 0.0, 65.0, -40.0, 1680.0f, 120.0f, 5.0, 65.0, 0.0, true, enclosedShake
		);
		assertTrue(enclosedCrack.isPresent());
		assertEquals(0.02f, enclosedShake.trauma(), 1e-6f);
		assertTrue(enclosedCrack.get().volume() < crack.volume());

		// Sound event matches existing sounds.json key.
		assertEquals("ballistics.supersonic_crack", Sector0AudioEngine.SUPERSONIC_CRACK.location().getPath());
	}

	@Test
	void cameraRelativeBlastKickReversesRollBetweenSouthAndNorthAndDelegatesConcussionSway() {
		BlastWaveEvent eastBlast = new BlastWaveEvent(
			new double[] {20.0, 64.0, 0.0},
			45.0f,
			new float[] {0.0f, 1.0f, 0.0f},
			0.0f,
			BlastWaveEvent.SOURCE_EXPLOSION,
			750.0f,
			400
		);

		BlastWaveScheduler southSched = new BlastWaveScheduler();
		BlastWaveScheduler northSched = new BlastWaveScheduler();
		CameraShakeController southShake = new CameraShakeController();
		CameraShakeController northShake = new CameraShakeController();

		southSched.enqueue(eastBlast, 0.0, 64.0, 0.0);
		northSched.enqueue(eastBlast, 0.0, 64.0, 0.0);
		assertEquals(1, southSched.tick(0.10f, 0.0, 64.0, 0.0, 0.0f, false, southShake, null));
		assertEquals(1, northSched.tick(0.10f, 0.0, 64.0, 0.0, 180.0f, false, northShake, null));

		// Sample at dt=0 (timeS=0): blast is East (+X), which is LEFT when facing South (0 deg) and RIGHT when facing North (180 deg).
		// Both share identical direction-independent tremor+gunfire sway, so (north - south) isolates exact 2x roll kick.
		ShakeOffset southKick = southShake.sampleWithSway(0.0f, 0.0f, 1.0f);
		ShakeOffset northKick = northShake.sampleWithSway(0.0f, 0.0f, 1.0f);
		assertTrue(southKick.rollDeg() < -0.5f, "South-facing listener must roll right (<0) away from East/left blast, got " + southKick.rollDeg());
		assertTrue(northKick.rollDeg() > 0.5f, "North-facing listener must roll left (>0) away from East/right blast, got " + northKick.rollDeg());
		assertEquals(2.0f * 3.8f * southShake.trauma(), northKick.rollDeg() - southKick.rollDeg(), 1e-3f,
			"camera-relative roll kick must reverse symmetrically between South and North");

		// CameraShakeController delegates concussion sway directly to ConcussionController (single source of truth).
		CameraShakeController swayShake = new CameraShakeController();
		ShakeOffset sample = swayShake.sampleWithSway(0.10f, 0.80f, 1.0f);
		SwayDeg canonical = ConcussionController.sampleSwayDeg(0.10f, 0.80f);
		assertEquals(canonical.yawDeg(), sample.yawDeg(), 1e-6f);
		assertEquals(canonical.pitchDeg(), sample.pitchDeg(), 1e-6f);
		assertEquals(canonical.rollDeg(), sample.rollDeg(), 1e-6f);

		// Standalone concussion fallback yields whenever FLIR or NVG is active.
		ConcussionController.shared().applyBlast(36.0f, false, 1.0f, 0.0f, 0.0f);
		try {
			assertTrue(ConcussionController.shared().isActive());
			assertEquals(null, Sector0ShaderBridge.resolveConcussionFallbackPostEffect(null, true, false));
			assertEquals(null, Sector0ShaderBridge.resolveConcussionFallbackPostEffect(null, false, true));
		} finally {
			ConcussionController.shared().reset();
		}
	}

	@Test
	void shaderBridgeUboSizeAndConcussionShaderPostEffectsAreValidUtf8WithoutBom() throws Exception {
		assertEquals(57, Sector0ShaderBridge.UBO_VEC4_COUNT);
		assertEquals(57 * 16, Sector0ShaderBridge.UBO_SIZE_BYTES);

		// 1) Validate s0_concussion.fsh exists, has no UTF-8 BOM, and declares ConcussionParams + early-out.
		Path shaderPath = Path.of("src/main/resources/assets/sector0/shaders/post/s0_concussion.fsh");
		assertTrue(Files.exists(shaderPath), "missing s0_concussion.fsh");
		byte[] shaderBytes = Files.readAllBytes(shaderPath);
		assertNoUtf8Bom(shaderBytes, "s0_concussion.fsh");
		String shaderSrc = new String(shaderBytes, StandardCharsets.UTF_8);
		assertTrue(shaderSrc.contains("#version 330"));
		assertTrue(shaderSrc.contains("uniform Sector0ShaderData"));
		assertTrue(shaderSrc.contains("vec4 ConcussionParams"));
		assertTrue(shaderSrc.contains("0.002"), "expected early-out threshold in s0_concussion.fsh");

		// 2) Validate standalone concussion.json (no BOM, valid JSON, 57 vec4 UBO, blit pass with BlitConfig).
		Path postDir = Path.of("src/main/resources/assets/sector0/post_effect");
		JsonObject standalone = readJsonNoBom(postDir.resolve("concussion.json"));
		JsonArray standalonePasses = standalone.getAsJsonArray("passes");
		assertNotNull(standalonePasses);
		assertEquals(2, standalonePasses.size());
		JsonObject concPass = standalonePasses.get(0).getAsJsonObject();
		assertEquals("sector0:post/s0_concussion", concPass.get("fragment_shader").getAsString());
		assertEquals(57, concPass.getAsJsonObject("uniforms").getAsJsonArray("Sector0ShaderData").size());
		JsonObject blitPass = standalonePasses.get(1).getAsJsonObject();
		assertEquals("minecraft:post/blit", blitPass.get("fragment_shader").getAsString());
		assertEquals("minecraft:main", blitPass.get("output").getAsString());
		assertNotNull(blitPass.getAsJsonObject("uniforms").getAsJsonArray("BlitConfig"));

		// 3) Validate cinema_low/medium/high.json: no BOM, valid JSON, 57 vec4 on every Sector0ShaderData pass,
		//    NO idle "graded" target or "s0_concussion" pass, and s0_atmosphere outputs directly to "minecraft:main".
		for (String name : List.of("cinema_low.json", "cinema_medium.json", "cinema_high.json")) {
			JsonObject root = readJsonNoBom(postDir.resolve(name));
			assertFalse(root.getAsJsonObject("targets").has("graded"), name + " must NOT declare idle graded target");
			JsonArray passes = root.getAsJsonArray("passes");
			assertNotNull(passes);
			assertTrue(passes.size() >= 2);

			for (JsonElement elem : passes) {
				JsonObject pass = elem.getAsJsonObject();
				assertNotEquals(
					"sector0:post/s0_concussion",
					pass.get("fragment_shader").getAsString(),
					name + " must NOT include idle s0_concussion pass"
				);
				if (pass.has("uniforms") && pass.getAsJsonObject("uniforms").has("Sector0ShaderData")) {
					JsonArray ubo = pass.getAsJsonObject("uniforms").getAsJsonArray("Sector0ShaderData");
					assertEquals(57, ubo.size(), name + " pass " + pass.get("fragment_shader") + " must declare 57 vec4s");
					assertEquals("U56", ubo.get(56).getAsJsonObject().get("name").getAsString());
				}
			}

			JsonObject finalPass = passes.get(passes.size() - 1).getAsJsonObject();
			assertEquals("sector0:post/s0_atmosphere", finalPass.get("fragment_shader").getAsString());
			assertEquals("minecraft:main", finalPass.get("output").getAsString());
		}
	}

	private static JsonObject readJsonNoBom(Path path) throws Exception {
		assertTrue(Files.exists(path), "missing post_effect file: " + path);
		byte[] bytes = Files.readAllBytes(path);
		assertNoUtf8Bom(bytes, path.getFileName().toString());
		return JsonParser.parseString(new String(bytes, StandardCharsets.UTF_8)).getAsJsonObject();
	}

	private static void assertNoUtf8Bom(byte[] bytes, String label) {
		boolean hasBom = bytes.length >= 3
			&& (bytes[0] & 0xFF) == 0xEF
			&& (bytes[1] & 0xFF) == 0xBB
			&& (bytes[2] & 0xFF) == 0xBF;
		assertFalse(hasBom, label + " MUST be UTF-8 without BOM");
	}

	@Test
	void localizedVisualGlareIsIndependentOfConcussionAndRespectsEnclosedArmorAndBehindCamera() {
		ConcussionController conc = new ConcussionController();

		// 1) Localized glare does NOT touch concussion intensity, tinnitus, world audio ducking, or isActive().
		conc.triggerVisualGlare(10.0, 64.0, -20.0, 0.75f, 0.18f, false, false, false);
		assertTrue(conc.visualGlare() > 0.70f, "expected strong initial visual glare, got " + conc.visualGlare());
		assertTrue(conc.hasVisualGlare());
		assertTrue(conc.hasAnyPostEffect());
		assertTrue(conc.hasGlareWorldPos());
		assertFalse(conc.glareCloseWash());
		assertEquals(0.0f, conc.intensity(), 1e-6f);
		assertEquals(0.0f, conc.flash(), 1e-6f);
		assertEquals(0.0f, conc.tinnitusGain(), 1e-6f);
		assertEquals(1.0f, conc.worldDuckGain(), 1e-6f);
		assertFalse(conc.isActive(), "visual glare alone must not mark shell-shock concussion isActive()");

		// Decays cleanly over 0.25 s.
		for (int i = 0; i < 5; i++) {
			conc.tick(0.05f, false);
		}
		assertEquals(0.0f, conc.visualGlare(), 1e-6f);
		assertFalse(conc.hasAnyPostEffect());

		// 2) Review Focus #4: Enclosed 3P seat gets strict 0.0 glare; enclosed 1P day optic caps <= 0.22.
		conc.triggerVisualGlare(10.0, 64.0, -20.0, 0.85f, 0.20f, true, true, false);
		assertEquals(0.0f, conc.visualGlare(), 1e-6f, "enclosed 3P must have strict 0.0 visual glare");
		assertFalse(conc.hasAnyPostEffect());

		conc.triggerVisualGlare(10.0, 64.0, -20.0, 0.85f, 0.20f, true, true, true);
		assertTrue(conc.visualGlare() > 0.0f && conc.visualGlare() <= 0.22f + 1e-6f,
			"enclosed 1P day optic glare must be strictly clamped <= 0.22, got " + conc.visualGlare());
		assertFalse(conc.glareCloseWash(), "enclosed 1P day optic must stay localized, never full-screen wash");
		assertEquals(0.0f, conc.intensity(), 1e-6f);

		// 3) Review Focus #5: Params2.w UV pack/unpack roundtrip and behind-camera rejection.
		float[][] testUvs = {{-0.4f, 0.5f}, {0.25f, 0.75f}, {1.3f, 0.1f}, {-0.5f, -0.5f}, {1.5f, 1.5f}};
		for (float[] uv : testUvs) {
			float packed = Sector0ShaderBridge.packScreenGlareUv(uv[0], uv[1]);
			assertTrue(packed >= 0.0f, "valid glare UV must pack to >= 0");
			float[] unpacked = Sector0ShaderBridge.unpackScreenGlareUv(packed);
			assertEquals(uv[0], unpacked[0], 2e-3f, "glareU roundtrip error");
			assertEquals(uv[1], unpacked[1], 2e-3f, "glareV roundtrip error");
		}
		assertTrue(Sector0ShaderBridge.packScreenGlareUv(Float.NaN, 0.5f) < 0.0f);

		// Perspective camera at origin looking along -Z (up=+Y, right=+X).
		Matrix4f vp = new Matrix4f()
			.perspective((float) Math.toRadians(70.0), 16.0f / 9.0f, 0.1f, 500.0f)
			.mul(new Matrix4f().lookAt(0f, 0f, 0f, 0f, 0f, -1f, 0f, 1f, 0f));

		float aheadLeftPacked = Sector0ShaderBridge.projectWorldToPackedGlareUv(vp, -6.0, 0.5, -20.0);
		assertTrue(aheadLeftPacked >= 0.0f, "ahead-left blast must project to valid packed UV");
		float[] aheadLeftUv = Sector0ShaderBridge.unpackScreenGlareUv(aheadLeftPacked);
		assertTrue(aheadLeftUv[0] < 0.45f, "ahead-left blast must project to left side of screen, u=" + aheadLeftUv[0]);

		float behindPacked = Sector0ShaderBridge.projectWorldToPackedGlareUv(vp, 0.0, 0.0, +20.0);
		assertTrue(behindPacked < 0.0f, "blast behind camera (clip.w <= 0) must be rejected with < 0");

		// FLIR/NVG and Artillery Strategic Camera suppress standalone concussion fallback even when glare is active.
		ConcussionController.shared().reset();
		ConcussionController.shared().triggerVisualGlare(0.0, 64.0, -20.0, 0.7f, 0.2f, false, false, false);
		try {
			assertTrue(ConcussionController.shared().hasAnyPostEffect());
			assertEquals(null, Sector0ShaderBridge.resolveConcussionFallbackPostEffect(null, true, false, false));
			assertEquals(null, Sector0ShaderBridge.resolveConcussionFallbackPostEffect(null, false, true, false));
			assertEquals(null, Sector0ShaderBridge.resolveConcussionFallbackPostEffect(null, false, false, true));
		} finally {
			ConcussionController.shared().reset();
		}
	}

	@Test
	void shaderUboRemains57Vec4AndConcussionShaderHandlesLocalizedParams2W() throws Exception {
		assertEquals(57, Sector0ShaderBridge.UBO_VEC4_COUNT);
		assertEquals(57 * 16, Sector0ShaderBridge.UBO_SIZE_BYTES);
		Path shaderPath = Path.of("src/main/resources/assets/sector0/shaders/post/s0_concussion.fsh");
		String src = Files.readString(shaderPath, StandardCharsets.UTF_8);
		assertTrue(src.contains("Params2.w"), "s0_concussion.fsh must read localized glare UV from Params2.w");
		assertTrue(src.contains("OutSize"), "s0_concussion.fsh must aspect-correct radial glare using OutSize");
		assertTrue(src.contains("exp("), "s0_concussion.fsh must compute smooth radial glare falloff");
	}

	@Test
	void seismicShockArrivesBeforeAirBlastAtCloseRangeAndSkipsFarBlasts() {
		assertEquals(32.0f / BlastWaveScheduler.SEISMIC_SPEED_MPS, BlastWaveScheduler.seismicArrivalDelaySeconds(32.0), 1e-4f);

		BlastWaveScheduler sched = new BlastWaveScheduler();
		CameraShakeController shake = new CameraShakeController();
		ConcussionController conc = new ConcussionController();

		// 11.3 kg (155mm HE) explosion 32 m away: seismic delay ~0.020 s, air blast delay ~0.093 s.
		BlastWaveEvent closeHe = new BlastWaveEvent(
			new double[] {32.0, 64.0, 0.0},
			11.3f,
			new float[] {0.0f, 1.0f, 0.0f},
			0.0f,
			BlastWaveEvent.SOURCE_EXPLOSION,
			600.0f,
			500
		);
		sched.enqueue(closeHe, 0.0, 64.0, 0.0);
		assertEquals(1, sched.pendingCount());

		// After 0.03 s: seismic ground shock fires while air blast is still in transit (arrived == 0, pending == 1).
		int arrivedEarly = sched.tick(0.03f, 0.0, 64.0, 0.0, false, shake, conc);
		assertEquals(0, arrivedEarly, "air wave at 32 m must not arrive by 0.03 s");
		assertEquals(1, sched.pendingCount(), "pendingCount must stay 1 until air wave arrives");
		assertEquals(0.0f, conc.intensity(), 1e-6f, "seismic ground shock must not cause concussion");
		assertEquals(0.0f, shake.trauma(), 1e-6f, "seismic ground shock must not alter blast trauma");
		ShakeOffset seismicFrame = shake.sample(0.01f);
		assertTrue(Math.abs(seismicFrame.pitchDeg()) > 0.25f,
			"seismic shock must produce crisp vertical ground jolt > 0.25 deg, got " + seismicFrame.pitchDeg());

		// After another 0.08 s (total 0.11 s): air wave arrives with directional kick + FOV micro-punch.
		int arrivedAir = sched.tick(0.08f, 0.0, 64.0, 0.0, false, shake, conc);
		assertEquals(1, arrivedAir, "air wave at 32 m must arrive by 0.11 s");
		assertTrue(shake.sampleFovKickDeg(false) > 0.5f,
			"air blast must trigger noticeable exposed FOV punch, got " + shake.sampleFovKickDeg(false));
		assertTrue(shake.sampleFovKickDeg(true) <= 1.2f + 1e-5f,
			"1P optics FOV punch must be capped <= 1.2 deg, got " + shake.sampleFovKickDeg(true));

		// Far 343 m blast (> 75 m seismic max range): zero seismic shake before air wave arrives at 1.0 s.
		BlastWaveScheduler farSched = new BlastWaveScheduler();
		CameraShakeController farShake = new CameraShakeController();
		BlastWaveEvent farHe = new BlastWaveEvent(
			new double[] {343.0, 64.0, 0.0},
			45.0f,
			new float[] {0.0f, 1.0f, 0.0f},
			0.0f,
			BlastWaveEvent.SOURCE_EXPLOSION,
			800.0f,
			501
		);
		farSched.enqueue(farHe, 0.0, 64.0, 0.0);
		assertEquals(0, farSched.tick(0.50f, 0.0, 64.0, 0.0, false, farShake, null));
		assertEquals(0.0f, farShake.trauma(), 1e-6f);
		assertEquals(ShakeOffset.ZERO, farShake.sample(0.016f));
	}
}

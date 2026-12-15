package com.sector0.client.audio;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.sector0.client.audio.Sector0AudioEngine.DistanceTierWeights;
import com.sector0.client.audio.Sector0AudioEngine.OcclusionResult;
import com.sector0.client.input.CameraShakeController;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import com.sector0.client.vfx.ConcussionController;
import com.sector0.client.vfx.SupersonicCrackSolver;
import com.sector0.client.vfx.SupersonicCrackSolver.FlybyOutcome;
import com.sector0.client.vfx.SupersonicCrackSolver.SmallArmsFlybyEvent;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.HashSet;
import java.util.List;
import java.util.Optional;
import java.util.Set;
import net.minecraft.sounds.SoundEvent;
import org.junit.jupiter.api.Test;

final class SmallArmsAcousticsTest {

	@Test
	void supersonic545CrackArrivesBeforeDelayedMuzzleReportAt170m() {
		double shooterDistM = 170.0;
		float bulletSpeedMps = 890.0f; // 5.45x39 7N10 PP
		double lateralPassM = 2.0;

		// 1) DelayedAcousticQueue schedules distant muzzle report at exact d / 343.0 s (~0.4956 s at 170 m).
		DelayedAcousticQueue<String> queue = new DelayedAcousticQueue<>();
		double muzzleDelayS = queue.enqueueByDistance(shooterDistM, "ak12_muzzle_report");
		assertEquals(shooterDistM / 343.0, muzzleDelayS, 1e-5);
		assertEquals(0.0, DelayedAcousticQueue.delaySeconds(7.9), 1e-6, "shots < 8 m must fire immediately");
		assertEquals(8.0 / 343.0, DelayedAcousticQueue.delaySeconds(8.0), 1e-6);

		// 2) Bullet reaches listener perpendicular point at t ≈ 170 / 890 ≈ 0.191 s (+ Mach cone ~0.015 s ≈ 0.21 s).
		double bulletArrivalS = shooterDistM / bulletSpeedMps;
		assertTrue(bulletArrivalS < muzzleDelayS - 0.25, "supersonic 5.45 round must arrive well before muzzle report");

		// Step acoustic queue to t = 0.22 s: muzzle report MUST NOT have arrived yet!
		assertTrue(queue.drainDue(0.22f).isEmpty(), "muzzle report must still be in flight at 0.22 s");

		// Evaluate supersonic crack along trajectory segment passing 2.0 m beside listener at z = 170.
		SupersonicCrackSolver solver = new SupersonicCrackSolver();
		Optional<SmallArmsFlybyEvent> flybyOpt = solver.evaluateSmallArmsFlyby(
			101,
			0.0, 1.6, 150.0,
			0.0, 1.6, 195.0,
			bulletSpeedMps, 5.45f,
			lateralPassM, 1.6, 170.0,
			false, false, null
		);
		assertTrue(flybyOpt.isPresent(), "5.45 supersonic round passing 2 m away must trigger crack");
		SmallArmsFlybyEvent ev = flybyOpt.get();
		assertEquals(FlybyOutcome.SUPERSONIC_CRACK, ev.outcome());
		assertTrue(ev.nearCrack());

		// Verify exact Mach-cone tangent emission point rearward along flight line: backDist = d / sqrt(M^2 - 1).
		double mach = bulletSpeedMps / 343.0;
		double expectedBackDist = lateralPassM / Math.sqrt(mach * mach - 1.0);
		assertEquals(0.0, ev.emitX(), 1e-4);
		assertEquals(170.0 - expectedBackDist, ev.emitZ(), 1e-3, "crack must emit from exact Mach-cone tangent point");

		// 3) Advance acoustic queue past 0.496 s -> delayed muzzle report finally arrives!
		assertTrue(queue.drainDue(0.25f).isEmpty(), "still silent at 0.47 s");
		List<String> arrived = queue.drainDue(0.04f); // clock = 0.51 s
		assertEquals(List.of("ak12_muzzle_report"), arrived);
	}

	@Test
	void subsonic545UsProducesZeroCrackAndOnlyDopplerWhizWithin6m() {
		SupersonicCrackSolver solver = new SupersonicCrackSolver();
		CameraShakeController shake = new CameraShakeController();

		// 5.45 US subsonic (303 m/s) passing 1.0 m beside listener -> SUBSONIC_WHIZ only, ZERO crack & ZERO flinch!
		Optional<SmallArmsFlybyEvent> closeSubsonic = solver.evaluateSmallArmsFlyby(
			201,
			0.0, 1.6, 0.0,
			0.0, 1.6, 18.0,
			303.0f, 5.45f,
			1.0, 1.6, 10.0,
			false, false, shake
		);
		assertTrue(closeSubsonic.isPresent(), "subsonic round at 1.0 m must emit aerodynamic whiz");
		SmallArmsFlybyEvent ev = closeSubsonic.get();
		assertEquals(FlybyOutcome.SUBSONIC_WHIZ, ev.outcome());
		assertFalse(ev.nearCrack());
		assertEquals(0.0f, ev.flinchRollDeg(), 1e-6f);
		assertEquals(0.0f, ev.flinchPitchDeg(), 1e-6f);
		assertEquals(0.0f, ev.flinchTrauma(), 1e-6f);
		assertFalse(ev.earFlinch());
		assertEquals(0.0f, shake.trauma(), 1e-6f, "subsonic round must produce zero camera flinch spike");

		// Doppler pitch ratio c / (c - v_r): higher approaching, lower receding.
		assertTrue(SupersonicCrackSolver.dopplerPitchRatio(150.0f) > 1.35f);
		assertTrue(SupersonicCrackSolver.dopplerPitchRatio(-150.0f) < 0.75f);
		assertEquals(1.0f, SupersonicCrackSolver.dopplerPitchRatio(0.0f), 1e-5f);

		// Beyond 6 m -> silent!
		Optional<SmallArmsFlybyEvent> farSubsonic = solver.evaluateSmallArmsFlyby(
			202,
			0.0, 1.6, 0.0,
			0.0, 1.6, 18.0,
			303.0f, 5.45f,
			6.5, 1.6, 10.0,
			false, false, shake
		);
		assertTrue(farSubsonic.isEmpty(), "subsonic whiz must be silent past 6 m");

		// 5.45 US + suppressor audible only to 28 m as bolt_clack!
		DistanceTierWeights closeUs = Sector0AudioEngine.computeSmallArmsDistanceMix(12.0, true, true);
		DistanceTierWeights farUs = Sector0AudioEngine.computeSmallArmsDistanceMix(30.0, true, true);
		assertTrue(closeUs.boltClackOnly() && closeUs.isAudible());
		assertFalse(farUs.isAudible());
	}

	@Test
	void wallOcclusionAttenuatesBlockedPathsAndDiffractsAroundOpenDoorway() {
		// 1) Solid 2-block-thick concrete wall at x = 5 and x = 6 spanning all z -> all 3 rays hit 2 blocks.
		SolidBlockQuery solidTwoBlockWall = (x, y, z) -> (x == 5 || x == 6);
		OcclusionResult blocked = Sector0AudioEngine.evaluateWallOcclusion(
			0.5, 1.6, 0.5,
			10.5, 1.6, 0.5,
			solidTwoBlockWall
		);
		assertTrue(blocked.muffled(), "all-blocked wall must switch to _muffled layer");
		assertFalse(blocked.diffracted());
		assertEquals(2, blocked.solidBlocksHit());
		assertEquals(0.55f * 0.55f, blocked.gainMult(), 1e-4f, "2 concrete blocks must attenuate by 0.55^2");

		// 2) Wall with open doorway at z >= 1: direct ray at z=0.5 blocked, lateral +1.5 m ray at z=2.0 passes cleanly!
		SolidBlockQuery wallWithDoorway = (x, y, z) -> (x == 5 || x == 6) && z <= 0;
		OcclusionResult diffracted = Sector0AudioEngine.evaluateWallOcclusion(
			0.5, 1.6, 0.5,
			10.5, 1.6, 0.5,
			wallWithDoorway
		);
		assertFalse(diffracted.muffled(), "doorway diffraction must NOT switch to _muffled layer");
		assertTrue(diffracted.diffracted());
		assertEquals(0.72f, diffracted.gainMult(), 1e-4f, "open doorway side ray must apply 0.72 diffraction gain");

		// 3) Clear direct path -> 1.0 gain, unmuffled.
		OcclusionResult clear = Sector0AudioEngine.evaluateWallOcclusion(
			0.5, 1.6, 0.5,
			10.5, 1.6, 0.5,
			(x, y, z) -> false
		);
		assertEquals(1.0f, clear.gainMult(), 1e-6f);
		assertFalse(clear.muffled());
		assertFalse(clear.diffracted());
	}

	@Test
	void closeNearMissWithin3_5mTriggersSuppressionAndMicroFlinchReducedWhenProne() {
		SupersonicCrackSolver standingSolver = new SupersonicCrackSolver();
		SupersonicCrackSolver proneSolver = new SupersonicCrackSolver();
		CameraShakeController standingShake = new CameraShakeController();
		CameraShakeController proneShake = new CameraShakeController();

		SmallArmsFlybyEvent standingEv = standingSolver.evaluateSmallArmsFlyby(
			301,
			0.0, 1.6, 0.0,
			0.0, 1.6, 40.0,
			905.0f, 5.56f,
			1.2, 1.6, 20.0,
			false, false, standingShake
		).orElseThrow();

		SmallArmsFlybyEvent proneEv = proneSolver.evaluateSmallArmsFlyby(
			302,
			0.0, 1.6, 0.0,
			0.0, 1.6, 40.0,
			905.0f, 5.56f,
			1.2, 1.6, 20.0,
			true, false, proneShake
		).orElseThrow();

		assertEquals(FlybyOutcome.SUPERSONIC_CRACK, standingEv.outcome());
		assertTrue(standingEv.nearCrack());
		assertTrue(standingEv.suppressionPulse() > 0.25f, "near miss at 1.2 m must trigger suppression pulse");
		assertTrue(Math.abs(standingEv.flinchRollDeg()) > 0.45f, "standing near miss must produce camera flinch");
		assertTrue(standingEv.earFlinch(), "1.2 m is inside <1.35 m Block 4 ear_flinch & mild tinnitus radius");
		SmallArmsFlybyEvent outsideEarFlinch = standingSolver.evaluateSmallArmsFlyby(
			304, 0.0, 1.6, 0.0, 0.0, 1.6, 40.0,
			905.0f, 5.56f, 1.50, 1.6, 20.0,
			false, false, null
		).orElseThrow();
		assertFalse(outsideEarFlinch.earFlinch(), "1.50 m is outside <1.35 m ear_flinch radius");
		CameraShakeController.ShakeOffset sampledFlinch = standingShake.sample(0.02f);
		assertTrue(
			Math.abs(sampledFlinch.rollDeg()) > 0.35f,
			"near-miss directional flinch kick must propagate into CameraShakeController roll output, got " + sampledFlinch
		);

		// Prone reduces micro-flinch & trauma by exact 0.55x!
		assertEquals(
			Math.abs(standingEv.flinchRollDeg()) * SupersonicCrackSolver.PRONE_FLINCH_SCALE,
			Math.abs(proneEv.flinchRollDeg()),
			1e-4f,
			"prone must scale micro-flinch roll by 0.55x"
		);
		assertEquals(
			standingEv.flinchTrauma() * SupersonicCrackSolver.PRONE_FLINCH_SCALE,
			proneEv.flinchTrauma(),
			1e-5f,
			"prone must scale flinch trauma by 0.55x"
		);

		// Extreme near-miss < 1.1 m triggers ear_flinch when exposed, suppressed when enclosed in armor.
		SmallArmsFlybyEvent extremeClose = standingSolver.evaluateSmallArmsFlyby(
			303, 0.0, 1.6, 0.0, 0.0, 1.6, 40.0,
			905.0f, 5.56f, 0.8, 1.6, 20.0,
			false, false, null
		).orElseThrow();
		assertTrue(extremeClose.earFlinch());

		// Rapid unsuppressed indoor full-auto (>= 8 shots in 1.5 s, enclosure > 0.75) triggers mild ear ringing without blast flash.
		Sector0AudioEngine engine = new Sector0AudioEngine(new ClientWorldState());
		ConcussionController conc = new ConcussionController();
		boolean triggered = false;
		for (int i = 0; i < 8; i++) {
			triggered |= engine.recordIndoorUnsuppressedShot(1000L + i * 100L, 0.85f, false, false, conc);
		}
		assertTrue(triggered, "8 rapid unsuppressed indoor shots must trigger mild acoustic ringing");
		assertTrue(conc.intensity() >= 0.17f && conc.intensity() <= 0.28f);
		assertEquals(0.0f, conc.flash(), 1e-6f, "acoustic ringing must not trigger blast flash");
	}

	@Test
	void allWeaponAndPlayerSoundEventsMatchSoundsJsonOneToOne() throws IOException {
		assertEquals(198, Sector0AudioEngine.WEAPON_AND_PLAYER_SOUNDS.size());
		Set<String> registeredPaths = new HashSet<>();
		for (SoundEvent ev : Sector0AudioEngine.WEAPON_AND_PLAYER_SOUNDS) {
			assertNotNull(ev);
			assertEquals("sector0", ev.location().getNamespace());
			assertTrue(registeredPaths.add(ev.location().getPath()), "duplicate SoundEvent: " + ev.location());
		}

		try (var in = getClass().getResourceAsStream("/assets/sector0/sounds.json")) {
			assertNotNull(in, "Missing sounds.json");
			JsonObject sounds = JsonParser.parseString(new String(in.readAllBytes(), StandardCharsets.UTF_8)).getAsJsonObject();
			Set<String> jsonWeaponPlayerKeys = new HashSet<>();
			for (String key : sounds.keySet()) {
				if (key.startsWith("weapon.") || key.startsWith("player.") || key.startsWith("gear.")) {
					jsonWeaponPlayerKeys.add(key);
				}
			}
			assertEquals(198, jsonWeaponPlayerKeys.size(), "expected 198 weapon.*/player.*/gear.* keys in sounds.json");
			assertEquals(jsonWeaponPlayerKeys, registeredPaths, "registered SoundEvents must match sounds.json 1:1");
		}

		// Verify all 6 firearms route distinct 1P/3P/suppressed shot sounds + head-pop sound
		assertEquals(Sector0AudioEngine.WEAPON_AWM_SHOT_1P, Sector0AudioEngine.selectWeaponShotSound(2, true, false));
		assertEquals(Sector0AudioEngine.WEAPON_AWM_SHOT_SUPPRESSED_1P, Sector0AudioEngine.selectWeaponShotSound(2, true, true));
		assertEquals(Sector0AudioEngine.WEAPON_SVDS_SHOT_1P, Sector0AudioEngine.selectWeaponShotSound(3, true, false));
		assertEquals(Sector0AudioEngine.WEAPON_GLOCK17_SHOT_1P, Sector0AudioEngine.selectWeaponShotSound(4, true, false));
		assertEquals(Sector0AudioEngine.WEAPON_DEAGLE_SHOT_1P, Sector0AudioEngine.selectWeaponShotSound(5, true, false));
		assertEquals(
			Sector0AudioEngine.TARKOV_ART09_SOUNDS.get("weapon.tarkov_art09_shotgun_shot_1p_1"),
			Sector0AudioEngine.selectWeaponShotSound(6, true, false)
		);
		assertNotNull(Sector0AudioEngine.selectSmallArmsCasingBounceSound(12.7f));
	}

	@Test
	void roomAcousticsSolverDistinguishesOpenAirFromStoneBunkerAndWoodRoom() {
		// 1) Open field -> zero enclosure, zero reverb wet send
		RoomAcousticsSolver.RoomAcoustics open = RoomAcousticsSolver.probeRoom(
			0.5, 1.6, 0.5,
			(x, y, z) -> y < 0,
			(x, y, z) -> 0.34f
		);
		assertEquals(0.0f, open.enclosure01(), 1e-4f);
		assertEquals(0.0f, RoomAcousticsSolver.computeWetSendGain(open.enclosure01(), open.enclosure01(), 5.0, true), 1e-4f);

		// 2) Single outdoor wall beside player (no roof) -> stays below indoor reverb threshold
		RoomAcousticsSolver.RoomAcoustics singleWall = RoomAcousticsSolver.probeRoom(
			0.5, 1.6, 0.5,
			(x, y, z) -> x == 3 && y >= 0 && y <= 4 && Math.abs(z) <= 3,
			(x, y, z) -> 0.86f
		);
		assertTrue(singleWall.enclosure01() < RoomAcousticsSolver.INDOOR_REVERB_MIN_ENCLOSURE,
			"single outdoor wall must not trigger indoor reverb, got " + singleWall.enclosure01());

		// 3) Concrete bunker room (8x4x8) -> high enclosure, high reflectivity, strong wet send
		SolidBlockQuery bunker = (x, y, z) -> Math.abs(x) >= 4 || Math.abs(z) >= 4 || y >= 4 || y < 0;
		RoomAcousticsSolver.RoomAcoustics stoneRoom = RoomAcousticsSolver.probeRoom(
			0.5, 1.6, 0.5,
			bunker,
			(x, y, z) -> RoomAcousticsSolver.classifyBlockReflectivity("block.minecraft.stone_bricks")
		);
		RoomAcousticsSolver.RoomAcoustics woodRoom = RoomAcousticsSolver.probeRoom(
			0.5, 1.6, 0.5,
			bunker,
			(x, y, z) -> RoomAcousticsSolver.classifyBlockReflectivity("block.minecraft.oak_planks")
		);
		assertTrue(stoneRoom.enclosure01() > 0.90f, "enclosed bunker should exceed 0.90 enclosure");
		assertTrue(stoneRoom.reflectivity01() > woodRoom.reflectivity01() + 0.20f, "stone must be brighter than wood");
		assertTrue(stoneRoom.decayTimeS() > woodRoom.decayTimeS(), "stone room must decay longer than damped wood room");
		assertTrue(RoomAcousticsSolver.computeWetSendGain(stoneRoom.enclosure01(), stoneRoom.enclosure01(), 2.0, true) > 0.65f);

		// 4) Distance HF air absorption rolls off monotonically past 18 m
		assertEquals(1.0f, RoomAcousticsSolver.computeDistanceAirAbsorptionGainHf(12.0), 1e-5f);
		float midHf = RoomAcousticsSolver.computeDistanceAirAbsorptionGainHf(90.0);
		float farHf = RoomAcousticsSolver.computeDistanceAirAbsorptionGainHf(220.0);
		assertTrue(midHf < 0.85f && midHf > farHf && farHf <= 0.36f);

		// 5) Reverb eligibility & own-shot helmet floor classification
		assertTrue(RoomAcousticsSolver.shouldApplyIndoorReverb(Sector0AudioEngine.WEAPON_AK12_SHOT_NEAR.location()));
		assertTrue(RoomAcousticsSolver.shouldApplyIndoorReverb(Sector0AudioEngine.GRENADE_FRAG_BLAST.location()));
		assertFalse(RoomAcousticsSolver.shouldApplyIndoorReverb(Sector0AudioEngine.WEAPON_SHOT_TAIL_INDOOR.location()));
		assertFalse(RoomAcousticsSolver.shouldApplyIndoorReverb(MedicalAudioController.VOICE_HEARTBEAT.location()));
		assertTrue(RoomAcousticsSolver.isOwnCloseRifleShot(Sector0AudioEngine.WEAPON_AK12_SHOT_NEAR.location(), true));
		assertFalse(RoomAcousticsSolver.isOwnCloseRifleShot(Sector0AudioEngine.WEAPON_AK12_SHOT_NEAR.location(), false));
	}

	@Test
	void weaponFoleyBankLoadsAllArt09WeaponsAlternatesPerActorAndClampsPeakOffsets() {
		var bank = com.sector0.client.weapon.WeaponFoleyBank.shared();
		for (String id : java.util.List.of(
			"ak12_2023", "m4a1_block2", "svds", "awm_338",
			"s0_storm", "s0_cinder", "s0_slate", "s0_ember", "s0_dune", "s0_ochre"
		)) {
			assertTrue(bank.hasEvent(id, "mag_out"), "missing mag_out for " + id);
			assertTrue(bank.hasEvent(id, "mag_in"), "missing mag_in for " + id);
			assertTrue(bank.hasEvent(id, "mag_slap"), "missing mag_slap for " + id);
		}
		for (String id : java.util.List.of("s0_nocturne", "s0_taiga", "s0_rift")) {
			assertTrue(bank.hasEvent(id, "shell_in"), "missing shell_in for " + id);
		}
		assertTrue(bank.hasEvent("s0_rift", "rift_a"));
		assertTrue(bank.hasEvent("s0_rift", "rift_b"));

		var first = bank.selectNext(77, "s0_rift", "rift_a").orElseThrow();
		var second = bank.selectNext(77, "s0_rift", "rift_a").orElseThrow();
		var otherActor = bank.selectNext(88, "s0_rift", "rift_a").orElseThrow();
		assertFalse(first.soundEvent().equals(second.soundEvent()), "adjacent takes for same actor must alternate");
		assertEquals(first.soundEvent(), otherActor.soundEvent(), "round-robin counter must be scoped per actor");
		assertNotNull(Sector0AudioEngine.TARKOV_ART09_SOUNDS.get(first.soundEvent()));
		assertEquals(0.0f, com.sector0.client.weapon.WeaponFoleyBank.computeStartSec(0.02f, -0.09f), 1e-6f);
		assertEquals(0.24f, com.sector0.client.weapon.WeaponFoleyBank.computeStartSec(0.20f, 0.04f), 1e-6f);
	}
}

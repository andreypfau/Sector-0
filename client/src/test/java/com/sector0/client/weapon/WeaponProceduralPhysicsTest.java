package com.sector0.client.weapon;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.protocol.Sector0Messages.WeaponStateSync;
import com.sector0.client.vfx.MuzzleBlastPool;
import com.sector0.client.weapon.WeaponClientState.WeaponActionAnim;
import com.sector0.client.weapon.WeaponClientState.WeaponFoleyCue;
import com.sector0.client.weapon.WeaponProceduralPhysics.ObstructionPose;
import com.sector0.client.weapon.WeaponProceduralPhysics.RecoilImpulse;
import com.sector0.client.weapon.WeaponProceduralPhysics.WallObstructionResult;
import com.sector0.client.weapon.WeaponSpecLoader.PlayerStance;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponCatalog;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponDef;
import java.util.ArrayList;
import java.util.List;
import org.junit.jupiter.api.Test;

class WeaponProceduralPhysicsTest {
	@Test
	void wallObstructionTransitionsClearToRetractedToHighReadyAndSideTuckUnderLowCeiling() {
		WeaponCatalog catalog = WeaponSpecLoader.loadDefaultCatalog();
		float bareAkLen = catalog.effectiveBarrelLenM("ak12_2023", List.of("", "muzzle_ak12_brake", "", "", "mag_ak12_30"));
		float suppressedAkLen = catalog.effectiveBarrelLenM("ak12_2023", List.of("", "muzzle_ak12_suppressor", "", "", "mag_ak12_30"));
		assertEquals(0.86f, bareAkLen, 1e-4f);
		assertEquals(1.05f, suppressedAkLen, 1e-4f);

		// Open corridor -> CLEAR
		WallObstructionResult clear = WeaponProceduralPhysics.solveWallObstruction(
			bareAkLen, 1.40f, 1.45f, 1.42f, 1.50f
		);
		assertEquals(ObstructionPose.CLEAR, clear.pose());
		assertEquals(0.0f, clear.obstruction01(), 1e-4f);
		assertFalse(clear.fireBlocked());
		assertFalse(clear.adsCancelled());

		// At 0.72 m from wall: bare AK-12 (0.86 m) retracts (0.333 <= 0.55),
		// while suppressed AK-12 (1.05 m, +0.19 m) reaches 0.786 > 0.55 for deeper straight-back retraction
		// without blocking fire or cancelling ADS.
		WallObstructionResult bareMid = WeaponProceduralPhysics.solveWallObstruction(
			bareAkLen, 0.72f, 0.80f, 0.82f, 1.00f
		);
		assertEquals(ObstructionPose.RETRACTED, bareMid.pose());
		assertTrue(bareMid.obstruction01() > 0.15f && bareMid.obstruction01() <= 0.55f);
		assertFalse(bareMid.fireBlocked());
		assertFalse(bareMid.adsCancelled());

		WallObstructionResult suppHighReady = WeaponProceduralPhysics.solveWallObstruction(
			suppressedAkLen, 0.72f, 0.80f, 0.82f, 0.80f
		);
		assertEquals(ObstructionPose.HIGH_READY, suppHighReady.pose());
		assertTrue(suppHighReady.obstruction01() > 0.55f);
		assertFalse(suppHighReady.fireBlocked());
		assertFalse(suppHighReady.adsCancelled());

		// Low ceiling (< 0.45 m overhead clearance) classifies SIDE_TUCK while keeping firing & ADS unblocked
		WallObstructionResult suppSideTuck = WeaponProceduralPhysics.solveWallObstruction(
			suppressedAkLen, 0.72f, 0.80f, 0.82f, 0.30f
		);
		assertEquals(ObstructionPose.SIDE_TUCK, suppSideTuck.pose());
		assertFalse(suppSideTuck.fireBlocked());
		assertFalse(suppSideTuck.adsCancelled());
	}

	@Test
	void cameraKickRecovers55PercentAndScalesWithProneAndBrokenArm() {
		WeaponCatalog catalog = WeaponSpecLoader.loadDefaultCatalog();
		WeaponDef ak12 = catalog.weapon("ak12_2023").orElseThrow();

		WeaponProceduralPhysics standingPhys = new WeaponProceduralPhysics();
		RecoilImpulse standImp = standingPhys.onShot(ak12, 1.0f, 1.0f, PlayerStance.STANDING, false, 1.0f, 0.0f);
		assertTrue(standImp.pitchKickDeg() > 1.5f);
		assertEquals(standImp.pitchKickDeg(), standingPhys.cameraPitchDeg(), 1e-4f);

		// Step 1.5 s -> smooth exponential settle recovers ~34% of vertical kick, leaving ~66% (ZERO sudden snap-down!)
		for (int i = 0; i < 150; i++) {
			standingPhys.step(0.01f, true, false, PlayerStance.STANDING, false, 0.0f, false, false);
		}
		assertEquals(standImp.pitchKickDeg() * (1.0f - WeaponProceduralPhysics.CAMERA_RECOVERY_FRACTION),
			standingPhys.cameraPitchDeg(), 0.05f);

		// Prone scales kick by 0.46x vs Standing
		WeaponProceduralPhysics pronePhys = new WeaponProceduralPhysics();
		RecoilImpulse proneImp = pronePhys.onShot(ak12, 1.0f, 1.0f, PlayerStance.PRONE, false, 1.0f, 0.0f);
		assertEquals(standImp.pitchKickDeg() * 0.46f, proneImp.pitchKickDeg(), 1e-3f);

		// Mounted cover reduces kick to 0.38x
		WeaponProceduralPhysics mountPhys = new WeaponProceduralPhysics();
		RecoilImpulse mountImp = mountPhys.onShot(ak12, 1.0f, 1.0f, PlayerStance.CROUCHING, true, 1.0f, 0.0f);
		assertEquals(standImp.pitchKickDeg() * 0.38f, mountImp.pitchKickDeg(), 1e-3f);

		// Broken arm (medRecoilMult = 1.45) amplifies kick by 1.45x
		WeaponProceduralPhysics injuredPhys = new WeaponProceduralPhysics();
		RecoilImpulse injuredImp = injuredPhys.onShot(ak12, 1.0f, 1.0f, PlayerStance.STANDING, false, 1.45f, 0.0f);
		assertEquals(standImp.pitchKickDeg() * 1.45f, injuredImp.pitchKickDeg(), 1e-3f);
	}

	@Test
	void fullAutoClimbsSmoothlyWithoutDownwardSeesawAndSpringNeverDipsNegative() {
		WeaponCatalog catalog = WeaponSpecLoader.loadDefaultCatalog();
		WeaponDef ak12 = catalog.weapon("ak12_2023").orElseThrow();
		WeaponProceduralPhysics phys = new WeaponProceduralPhysics();

		// Simulate 6-round AK-12 full-auto burst (92 ms cadence) stepped at 60 Hz (~16.6 ms frames)
		float lastShotElapsed = 99.0f;
		int shotsFired = 0;
		for (int frame = 0; frame < 45; frame++) {
			if (shotsFired < 6 && lastShotElapsed >= 0.092f) {
				phys.onShot(ak12, 1.0f, 1.0f, PlayerStance.STANDING, false, 1.0f, (shotsFired % 2 == 0) ? 0.3f : -0.3f);
				shotsFired++;
				lastShotElapsed = 0.0f;
			}
			phys.step(1.0f / 60.0f, true, false, PlayerStance.STANDING, false, 0.0f, false, false);
			lastShotElapsed += 1.0f / 60.0f;
			float camDelta = phys.consumePendingApplyPitchDeltaDeg();
			if (shotsFired < 6) {
				assertTrue(camDelta >= -1e-4f, "camera must never jerk downward mid-burst, got " + camDelta);
			}
			assertTrue(phys.springPitchDeg() >= 0.0f, "weapon pitch spring must never dip negative below rest");
			assertTrue(phys.springZM() >= 0.0f, "weapon Z recoil spring must never overshoot forward");
		}
		// Step 0.5 s after trigger release: spring settles cleanly to 0 without negative overshoot
		for (int frame = 0; frame < 30; frame++) {
			phys.step(1.0f / 60.0f, true, false, PlayerStance.STANDING, false, 0.0f, false, false);
			assertTrue(phys.springPitchDeg() >= 0.0f, "post-burst settle must never dip negative");
		}
		assertTrue(phys.springPitchDeg() < 0.05f);

		// Movement kinematics: sprint blends smoothly (not instant binary snap) and landing induces dip
		phys.stepMovementKinematics(0.05f, true, false, 4.3f, 5.0f, -6.0f, false);
		assertTrue(phys.sprintBlend01() > 0.1f && phys.sprintBlend01() < 0.9f, "sprint must blend smoothly");
		assertTrue(phys.strafeSmooth() > 0.1f);
		phys.stepMovementKinematics(0.02f, false, false, 0.0f, 0.0f, 0.0f, true);
		assertTrue(phys.verticalLagYM() < 0.0f, "landing impact should dip weapon downward before rebounding");

		// Empty firearm must stop firing immediately on client without shooting air
		WeaponClientState ws = new WeaponClientState();
		ws.syncHeldItemFromPlayer("ak12_2023", new String[] {"", "muzzle_ak12_brake", "", "", "mag_ak12_30"}, 1, 0, 30, false, 1);
		assertTrue(ws.hasRoundToFire(), "1 chambered round should allow firing");
		ws.onLocalShotFired(ak12, 1.0f, 1.0f, 1.0f, 0.0f, 1000L);
		assertFalse(ws.hasRoundToFire(), "0 chambered and 0 mag rounds must immediately block local air-shots");

		// CapsLock tactical combat roll works both standing and prone, locks firing mid-roll, and enforces cooldown
		WeaponProceduralPhysics rollPhys = new WeaponProceduralPhysics();
		assertTrue(rollPhys.tryStartCombatRoll(false, 0.0f, 1.0f, 0.0f, -1.0f));
		assertTrue(rollPhys.isRolling());
		assertFalse(rollPhys.canFireFromStance(), "cannot fire mid-roll");
		assertFalse(rollPhys.tryStartCombatRoll(false, 1.0f, 0.0f, 1.0f, 0.0f), "double-roll rejected during active roll");
		rollPhys.stepMovementKinematics(0.28f, false, false, 0.0f, 0.0f, 0.0f, true);
		assertTrue(rollPhys.rollCameraEyeDyM() < -0.5f, "standing roll dips camera low");
		assertTrue(rollPhys.rollCameraPitchDeg() > 120.0f && rollPhys.rollCameraPitchDeg() < 240.0f,
			"forward combat roll smoothly flips camera 360 deg through somersault apex: " + rollPhys.rollCameraPitchDeg());
		rollPhys.stepMovementKinematics(0.35f, false, false, 0.0f, 0.0f, 0.0f, true);
		assertFalse(rollPhys.isRolling(), "roll completes after ROLL_DURATION_S");
		assertTrue(rollPhys.rollCooldownRemainingS() > 0.1f, "cooldown remains active briefly after roll");
		rollPhys.stepMovementKinematics(0.60f, false, false, 0.0f, 0.0f, 0.0f, true);
		assertTrue(rollPhys.tryStartCombatRoll(true, -1.0f, 0.0f, -1.0f, 0.0f), "prone lateral roll starts after cooldown");
		rollPhys.stepMovementKinematics(0.28f, false, true, 0.0f, 0.0f, 0.0f, true);
		assertTrue(
			rollPhys.rollCameraRollDeg() > 120.0f && rollPhys.rollCameraRollDeg() < 240.0f,
			"prone left barrel roll flips 1P camera LEFT (+Z) smoothly through full 360 deg: " + rollPhys.rollCameraRollDeg()
		);

		// Stopping a 10-round burst must settle smoothly with ZERO sudden downward teleport snap!
		WeaponProceduralPhysics burstPhys = new WeaponProceduralPhysics();
		for (int i = 0; i < 10; i++) {
			burstPhys.onShot(ak12, 1.0f, 1.0f, PlayerStance.STANDING, false, 1.0f, 0.0f);
			burstPhys.step(0.092f, true, false, PlayerStance.STANDING, false, 0.0f, false, false);
			burstPhys.consumePendingApplyPitchDeltaDeg();
		}
		float maxDownwardFrameStepDeg = 0.0f;
		for (int f = 0; f < 45; f++) {
			burstPhys.step(0.016f, true, false, PlayerStance.STANDING, false, 0.0f, false, false);
			float dp = burstPhys.consumePendingApplyPitchDeltaDeg();
			if (dp < 0.0f) {
				maxDownwardFrameStepDeg = Math.max(maxDownwardFrameStepDeg, -dp);
			}
		}
		assertTrue(maxDownwardFrameStepDeg < 0.25f,
			"stopping automatic fire must settle smoothly without sudden downward jump: maxStep=" + maxDownwardFrameStepDeg);

		// Touchdown from a jump triggers unified landing body compression [0..1]
		WeaponProceduralPhysics landPhys = new WeaponProceduralPhysics();
		landPhys.stepMovementKinematics(0.05f, false, false, 0.0f, 0.0f, 4.5f, false);
		landPhys.stepMovementKinematics(0.25f, false, false, 0.0f, 0.0f, -5.8f, false);
		landPhys.stepMovementKinematics(0.02f, false, false, 0.0f, 0.0f, 0.0f, true);
		assertTrue(landPhys.landingBodyCompression01() > 0.20f,
			"landing from a jump must drive visible body landing compression: " + landPhys.landingBodyCompression01());

		// Smooth prone crawling advances crawlPhaseRad continuously with zero erratic camera spike
		WeaponProceduralPhysics crawlPhys = new WeaponProceduralPhysics();
		crawlPhys.beginStanceTransition(PlayerStance.STANDING, PlayerStance.PRONE, 0.2f, false);
		for (int i = 0; i < 30; i++) {
			crawlPhys.stepMovementKinematics(0.02f, false, true, 0.0f, 1.1f, 0.0f, true);
			crawlPhys.step(0.02f, false, false, PlayerStance.PRONE, false, 1.1f, false, false);
		}
		assertTrue(crawlPhys.crawlPhaseRad() > 1.0f);
		assertTrue(Math.abs(crawlPhys.cameraBobRollDeg()) <= 2.0f, "crawl camera roll must stay calm and smooth");
	}

	@Test
	void coverMountEngagesOverWaistHighBlockWithClearSightline() {
		// Standing still in ADS with waist-high block 0.55 m ahead, 0.32 m below eye, 6.0 m sightline -> MOUNTED
		assertTrue(WeaponProceduralPhysics.detectCoverMount(
			PlayerStance.STANDING, true, false, true, 0.55f, 0.32f, 6.0f
		));
		assertTrue(WeaponProceduralPhysics.detectCoverMount(
			PlayerStance.CROUCHING, true, false, true, 0.48f, 0.25f, 2.5f
		));

		// Moving breaks mount
		assertFalse(WeaponProceduralPhysics.detectCoverMount(
			PlayerStance.STANDING, true, true, true, 0.55f, 0.32f, 6.0f
		));
		// Hipfire (not ADS) does not mount
		assertFalse(WeaponProceduralPhysics.detectCoverMount(
			PlayerStance.STANDING, false, false, true, 0.55f, 0.32f, 6.0f
		));
		// Blocked sightline (< 1.2 m) does not mount
		assertFalse(WeaponProceduralPhysics.detectCoverMount(
			PlayerStance.STANDING, true, false, true, 0.55f, 0.32f, 0.65f
		));
		// Prone uses prone elbows, not waist-high cover mount
		assertFalse(WeaponProceduralPhysics.detectCoverMount(
			PlayerStance.PRONE, true, false, true, 0.55f, 0.32f, 6.0f
		));
	}

	@Test
	void catalogAndAllWeaponModelsLoadFromClasspathAt32UnitsPerMeter() {
		WeaponAssetRegistry reg = new WeaponAssetRegistry();
		WeaponCatalog catalog = reg.catalog();
		assertEquals(32.0f, catalog.unitsPerMeter(), 1e-4f);
		assertEquals(22, catalog.weapons().size());
		assertEquals(19, catalog.ammoTypes().size());
		assertEquals(36, catalog.attachments().size());
		assertEquals(9, catalog.ammoBoxes().size());

		for (String weaponId : WeaponAssetRegistry.WEAPON_IDS) {
			var wa = reg.getWeapon(weaponId);
			WeaponDef def = catalog.weapon(weaponId).orElseThrow();
			assertEquals(def.reloadTacticalS(), wa.animations().findClip("reload_tactical").orElseThrow().lengthSec(), 1e-4f, weaponId);
			assertEquals(def.reloadDryS(), wa.animations().findClip("reload_empty").orElseThrow().lengthSec(), 1e-4f, weaponId);
			assertEquals(32.0f, wa.unitsPerMeter(), 1e-4f);
			int minCubes = WeaponAssetRegistry.isPistolId(weaponId) ? 20 : 35;
			assertTrue(wa.geo().totalCubes() >= minCubes && wa.geo().totalCubes() <= 95,
				"weapon should have clean Minecraft voxel geometry [" + minCubes + ", 95]: " + weaponId + " got " + wa.geo().totalCubes());
			assertTrue(wa.geo().findBone("slot_optic").isPresent());
			assertTrue(wa.geo().findBone("slot_muzzle").isPresent());
			assertTrue(wa.geo().findBone("slot_underbarrel").isPresent());
			assertTrue(wa.geo().findBone("slot_tactical_side").isPresent());
			assertTrue(wa.geo().findBone("slot_mag").isPresent());
			assertTrue(wa.animations().findClip("fire").isPresent());
			if (!weaponId.startsWith("s0_")) {
				assertTrue(wa.animations().findClip("inspect_customize").isPresent());
			} else {
				assertTrue(wa.animations().findClip("inspect").isPresent(), "collection weapon must include inspect: " + weaponId);
			}
			if (WeaponAssetRegistry.ID_AWM_338.equals(weaponId)) {
				assertTrue(wa.animations().findClip("bolt_cycle").isPresent(), "AWM must include dedicated bolt_cycle clip");
			}
		}
		for (String attId : WeaponAssetRegistry.ATTACHMENT_IDS) {
			var aa = reg.getAttachment(attId);
			assertEquals(32.0f, aa.unitsPerMeter(), 1e-4f);
			assertTrue(aa.geo().totalCubes() > 0, "attachment should have cubes: " + attId);
		}
		for (String boxId : WeaponAssetRegistry.AMMO_BOX_IDS) {
			var ba = reg.getAmmo(boxId);
			assertEquals(32.0f, ba.unitsPerMeter(), 1e-4f);
			assertTrue(ba.geo().findBone("box_lid").isPresent());
		}
		for (String cartId : WeaponAssetRegistry.CARTRIDGE_IDS) {
			var ca = reg.getAmmo(cartId);
			assertEquals(32.0f, ca.unitsPerMeter(), 1e-4f);
			assertTrue(ca.geo().findBone("bullet_tip").isPresent());
		}
	}

	@Test
	void awmBoltActionTriggersBoltCycleAndDelayedCasingWhilePistolsHoldSlideOpen() {
		WeaponCatalog catalog = WeaponSpecLoader.loadDefaultCatalog();
		WeaponDef awm = catalog.weapon(WeaponAssetRegistry.ID_AWM_338).orElseThrow();
		assertTrue(awm.boltAction());
		assertTrue(awm.headPopUnhelmeted());
		assertTrue(awm.isSniper());

		WeaponClientState ws = new WeaponClientState();
		ws.onWeaponStateSync(new com.sector0.client.protocol.Sector0Messages.WeaponStateSync(
			WeaponAssetRegistry.ID_AWM_338, WeaponAssetRegistry.AMMO_ID_338_FMJ,
			"mag_awm_5", 4, 5, 0, 0, false, 0, 0, 0,
			List.of("optic_pm2_8x", "muzzle_awm_brake", "", "", "mag_awm_5"), 0
		), 1000L);
		ws.onLocalShotFired(awm, 1.0f, 1.0f, 1.0f, 0.0f, 1000L);
		assertEquals(0.0f, ws.boltKickU(), 1e-5f, "Bolt-action rifle must NOT auto-kick bolt on trigger pull");
		// Step past 0.22 s recoil window -> BOLT_CYCLE action starts automatically!
		for (int i = 0; i < 6; i++) {
			ws.stepVisualTimers(0.05f, 1.0f, 1.0f, 0.0f, false, false);
		}
		assertEquals(WeaponClientState.WeaponActionAnim.BOLT_CYCLE, ws.actionAnim(),
			"AWM must automatically enter BOLT_CYCLE after firing with rounds remaining");

		// Verify Glock 17 & Desert Eagle lock slide open on last round
		for (String pid : List.of(WeaponAssetRegistry.ID_GLOCK17, WeaponAssetRegistry.ID_DEAGLE_50)) {
			WeaponDef pDef = catalog.weapon(pid).orElseThrow();
			assertTrue(pDef.isPistol());
			assertTrue(pDef.hasBoltHoldOpen());
			WeaponClientState pws = new WeaponClientState();
			String magId = pDef.defaultAttachment(WeaponSpecLoader.AttachSlotKind.MAG);
			pws.onWeaponStateSync(new com.sector0.client.protocol.Sector0Messages.WeaponStateSync(
				pid, WeaponAssetRegistry.AMMO_ID_9X19_PST,
				magId, 0, 7, 0, 0, false, 0, 0, 0,
				List.of("", "", "", "", magId), 0
			), 2000L);
			pws.onLocalShotFired(pDef, 1.0f, 1.0f, 1.0f, 0.0f, 2000L);
			assertTrue(pws.isBoltLockedOpen(), pid + " must lock slide rearward on last round");
		}
	}

	@Test
	void hipfireRecoilLagCompensationPreventsDownwardSeesawAndIdenticalRifleTriggersEquip() {
		WeaponCatalog catalog = WeaponSpecLoader.loadDefaultCatalog();
		WeaponDef ak12 = catalog.weapon("ak12_2023").orElseThrow();
		WeaponClientState ws = new WeaponClientState();
		String[] att = new String[] {"", "muzzle_ak12_brake", "", "", "mag_ak12_30"};

		ws.syncHeldItemFromPlayer("ak12_2023", att, 1, 30, 30, false, 1, 0, 1001L);
		assertEquals(WeaponActionAnim.DRAW_FIRST, ws.actionAnim());

		// Advance past draw_first (1.30 s = 2x draw speed) while stationary so look history is established
		long nowNs = 1_000_000_000L;
		for (int i = 0; i < 82; i++) {
			nowNs += 16_666_667L;
			ws.stepRenderFrame(nowNs, 0.0f, 0.0f, 58.0f, 0.0f, 0.0f, 0.0f, true);
		}
		assertEquals(WeaponActionAnim.IDLE, ws.actionAnim());

		// Fire a hipfire shot, apply camera recoil with look-delta compensation, and step next frames
		ws.onLocalShotFired(ak12, 1.0f, 1.0f, 1.0f, 0.25f, 2000L);
		float camYaw = 0.0f;
		float camPitch = 0.0f;
		for (int i = 0; i < 6; i++) {
			nowNs += 16_666_667L;
			ws.stepRenderFrame(nowNs, camYaw, camPitch, 58.0f, 0.0f, 0.0f, 0.0f, true);
			float dp = ws.physics().consumePendingApplyPitchDeltaDeg();
			float dy = ws.physics().consumePendingApplyYawDeltaDeg();
			camYaw += dy;
			camPitch -= dp;
			ws.compensateCameraRecoilLookDelta(dy, -dp);
			assertTrue(Math.abs(ws.physics().lagPitchDeg()) < 1e-4f,
				"compensated camera recoil must not pull lagPitchDeg downward, got " + ws.physics().lagPitchDeg());
			assertTrue(Math.abs(ws.physics().lagShiftYM()) < 1e-5f,
				"compensated camera recoil must not pull lagShiftYM downward, got " + ws.physics().lagShiftYM());
		}
		assertTrue(camPitch < -0.5f, "camera should have climbed upward from shot recoil");

		// Switching to a second unseen rifle nonce triggers DRAW_FIRST; switching back to 1001L triggers fast EQUIP!
		ws.syncHeldSlotAndNonce("ak12_2023", 1, 1002L);
		assertEquals(WeaponActionAnim.DRAW_FIRST, ws.actionAnim());
		ws.syncHeldSlotAndNonce("ak12_2023", 0, 1001L);
		assertEquals(WeaponActionAnim.EQUIP, ws.actionAnim());
	}

	@Test
	void jumpLandingDipAndCameraBobTelemetryProduceFiniteNonZeroResponses() {
		WeaponProceduralPhysics phys = new WeaponProceduralPhysics();

		// Walk with strafe so stride phase and camera bob telemetry spin up
		for (int i = 0; i < 12; i++) {
			phys.step(0.02f, false, false, PlayerStance.STANDING, false, 4.3f, false, false);
			phys.stepMovementKinematics(0.02f, false, false, 2.5f, 3.8f, 0.0f, true);
		}
		assertTrue(Float.isFinite(phys.cameraBobOffsetXM()));
		assertTrue(Float.isFinite(phys.cameraBobOffsetYM()));
		assertTrue(Float.isFinite(phys.cameraBobRollDeg()));
		assertTrue(Float.isFinite(phys.cameraPitchKickDeg()));
		assertTrue(Math.abs(phys.cameraBobOffsetXM()) > 1e-4f, "walking must drive horizontal camera bob");
		assertTrue(Math.abs(phys.cameraBobOffsetYM()) > 1e-4f, "walking must drive vertical camera bob");
		assertTrue(Math.abs(phys.cameraBobRollDeg()) > 0.05f, "walking/strafing must drive camera roll tilt");

		// Jump push-off triggers upward camera pitch lift (negative) and weapon inertia dip
		phys.stepMovementKinematics(0.016f, false, false, 0.0f, 3.0f, 8.4f, false);
		assertTrue(phys.cameraPitchKickDeg() < -0.05f, "jump push-off should lift camera pitch slightly upward");

		// Peak airborne fall followed by a 20 Hz landing tick whose dm.y was already zeroed to 0.0!
		for (int i = 0; i < 4; i++) {
			phys.stepMovementKinematics(0.02f, false, false, 0.0f, 2.0f, -7.6f, false);
		}
		phys.stepMovementKinematics(0.02f, false, false, 0.0f, 0.0f, 0.0f, true);
		assertTrue(phys.verticalLagYM() < -0.004f,
			"peakAirFallSpeedMps must trigger weighty landing dip even when landing tick reports velY==0");
		assertTrue(phys.cameraPitchKickDeg() > 0.20f,
			"landing impact must trigger positive downward camera pitch nod");
		assertTrue(phys.cameraBobOffsetYM() < -0.004f,
			"landing impact must dip camera vertical offset");
	}

	@Test
	void reloadFoleyCuesFireCleanlyAtEachPhaseAndCancelAndRejectToastsWork() {
		WeaponClientState ws = new WeaponClientState();
		List<String> akAtt = List.of("", "muzzle_ak12_brake", "", "", "mag_ak12_30");
		ws.syncHeldItemFromPlayer("ak12_2023", akAtt.toArray(String[]::new), 0, 0, 30, false, 1);
		ws.drainPendingFoleyCues();

		// AK-12 dry reload via WeaponStateSync
		ws.onWeaponStateSync(new WeaponStateSync(
			"ak12_2023", 0, "mag_ak12_30", 0, 30, 1, 0, false, 0, 2, 2000, akAtt, 0
		), 1000L);
		List<WeaponFoleyCue> akCues = new ArrayList<>();
		for (int i = 0; i < 22; i++) {
			ws.stepVisualTimers(0.10f, 1.0f, 1.0f, 0.0f, false, false);
			akCues.addAll(ws.drainPendingFoleyCues());
		}
		assertEquals(
			List.of(
				new WeaponFoleyCue(WeaponClientState.FOLEY_MAG_OUT, false),
				new WeaponFoleyCue(WeaponClientState.FOLEY_MAG_IN, false),
				new WeaponFoleyCue(WeaponClientState.FOLEY_AK_BOLT_RACK, false)
			),
			akCues
		);

		// M4A1 last-round bolt lock + dry reload bolt-catch release + selector & tactical switches
		WeaponDef m4 = WeaponSpecLoader.loadDefaultCatalog().weapon("m4a1_block2").orElseThrow();
		List<String> m4Att = List.of("", "muzzle_m4_sf3p", "", "", "mag_pmag_30");
		ws.syncHeldItemFromPlayer("m4a1_block2", m4Att.toArray(String[]::new), 5, 0, 30, false, 1);
		ws.drainPendingFoleyCues();
		ws.onLocalShotFired(m4, 1.0f, 1.0f, 1.0f, 0.0f, 3000L);
		assertEquals(
			List.of(new WeaponFoleyCue(WeaponClientState.FOLEY_BOLT_LOCK_M4, true)),
			ws.drainPendingFoleyCues()
		);

		ws.startActionAnim(WeaponActionAnim.RELOAD_DRY, 2.0f);
		List<WeaponFoleyCue> m4Cues = new ArrayList<>();
		for (int i = 0; i < 22; i++) {
			ws.stepVisualTimers(0.10f, 1.0f, 1.0f, 0.0f, false, false);
			m4Cues.addAll(ws.drainPendingFoleyCues());
		}
		assertEquals(
			List.of(
				new WeaponFoleyCue(WeaponClientState.FOLEY_MAG_OUT, true),
				new WeaponFoleyCue(WeaponClientState.FOLEY_MAG_IN, true),
				new WeaponFoleyCue(WeaponClientState.FOLEY_M4_BOLT_RELEASE, true)
			),
			m4Cues
		);

		ws.startActionAnim(WeaponActionAnim.FIRE_MODE_SWITCH, 0.32f);
		ws.startActionAnim(WeaponActionAnim.TACTICAL_TOGGLE, 0.20f);
		assertEquals(
			List.of(
				new WeaponFoleyCue(WeaponClientState.FOLEY_SELECTOR_CLICK, true),
				new WeaponFoleyCue(WeaponClientState.FOLEY_TACTICAL_SWITCH, true)
			),
			ws.drainPendingFoleyCues()
		);

		// Server cancel (reloadState == 0) clears active reload actionAnim cleanly
		ws.startActionAnim(WeaponActionAnim.RELOAD_TACTICAL, 2.0f);
		assertTrue(ws.isReloading());
		ws.onWeaponStateSync(new WeaponStateSync(
			"m4a1_block2", 5, "mag_pmag_30", 20, 30, 1, 0, false, 0, 0, 0, m4Att, 10
		), 4000L);
		assertEquals(WeaponActionAnim.IDLE, ws.actionAnim());
		assertEquals("Нет запасного магазина", ws.consumePendingRejectToast());
		assertNull(ws.consumePendingRejectToast());

		ws.onWeaponStateSync(new WeaponStateSync(
			"m4a1_block2", 5, "mag_pmag_30", 30, 30, 1, 0, false, 0, 0, 0, m4Att, 11
		), 4500L);
		assertEquals("Обойма уже полная", ws.consumePendingRejectToast());
		assertNull(ws.consumePendingRejectToast());
	}

	@Test
	void wallPressedShootingAllowsFiringAndAdsWhileRetractingSmoothly() {
		WeaponClientState ws = new WeaponClientState();
		ws.syncHeldItemFromPlayer("ak12_2023", new String[] {"", "muzzle_ak12_suppressor", "", "", "mag_ak12_30"}, 1, 30, 30, false, 1);
		ws.setAdsActive(true);
		ws.updateWallObstruction(0.95f, ObstructionPose.HIGH_READY);

		assertTrue(ws.isAdsActive(), "wall proximity must preserve ADS");
		assertTrue(WeaponClientState.canEmitWeaponFireRequest(true, false, false, ws.obstruction01(), true),
			"wall-pressed shooting must remain allowed at high obstruction01");

		ws.stepVisualTimers(0.30f, 1.0f, 1.0f, 0.0f, false, false);
		assertTrue(ws.adsProgress01() > 0.90f, "ADS progress must smoothly engage even when pressed against a wall");
	}

	@Test
	void barrelHeatIncrementsOnShotsCoolsSmoothlyAndMuzzleVfxEmitSparksAndVapor() {
		WeaponDef ak12 = WeaponSpecLoader.loadDefaultCatalog().weapon("ak12_2023").orElseThrow();
		WeaponClientState ws = new WeaponClientState();
		ws.syncHeldItemFromPlayer("ak12_2023", new String[] {"", "muzzle_ak12_brake", "", "", "mag_ak12_30"}, 1, 30, 30, false, 1);

		// Real 650 RPM AK-12 cadence (92 ms): 1 full 30-rd mag stays moderate (~0.14), 2 mags (~60 rds) reach hot-barrel audio (>= 0.22)!
		for (int i = 0; i < 30; i++) {
			ws.onLocalShotFired(ak12, 1.0f, 1.0f, 1.0f, 0.0f, 1000L + i * 92L);
			ws.stepVisualTimers(0.092f, 1.0f, 1.0f, 0.0f, false, false);
		}
		float oneMagHeat = ws.heat01();
		assertEquals(ws.physics().heat01(), oneMagHeat, 1e-5f);
		assertTrue(oneMagHeat > 0.10f && oneMagHeat < 0.20f, "1 mag at real 650 RPM should warm gently without instant overheat, got " + oneMagHeat);
		for (int i = 0; i < 30; i++) {
			ws.onLocalShotFired(ak12, 1.0f, 1.0f, 1.0f, 0.0f, 4000L + i * 92L);
			ws.stepVisualTimers(0.092f, 1.0f, 1.0f, 0.0f, false, false);
		}
		float twoMagHeat = ws.heat01();
		assertTrue(twoMagHeat >= 0.24f && twoMagHeat < 0.42f, "2 sustained mags at real 650 RPM must reach hot-barrel tick/glow threshold (>= 0.24), got " + twoMagHeat);

		// Cooling dry (0.015/s) vs in water (3x = 0.045/s)
		ws.physics().addHeat(0.35f);
		ws.stepVisualTimers(0.001f, 1.0f, 1.0f, 0.0f, false, false);
		float hotHigh = ws.heat01();
		ws.stepVisualTimers(2.0f, 1.0f, 1.0f, 0.0f, false, false);
		float afterDryCool = ws.heat01();
		assertEquals(hotHigh - WeaponProceduralPhysics.HEAT_COOL_RATE_PER_S * 2.0f, afterDryCool, 0.005f);
		ws.stepVisualTimers(2.0f, 1.0f, 1.0f, 0.0f, false, true);
		assertEquals(afterDryCool - WeaponProceduralPhysics.HEAT_COOL_RATE_PER_S * 3.0f * 2.0f, ws.heat01(), 0.005f);

		// Suppressed rifle heats slightly faster than unsuppressed per shot
		WeaponClientState suppWs = new WeaponClientState();
		suppWs.syncHeldItemFromPlayer("ak12_2023", new String[] {"", "muzzle_ak12_suppressor", "", "", "mag_ak12_30"}, 1, 30, 30, false, 1);
		suppWs.onLocalShotFired(ak12, 1.0f, 1.0f, 1.0f, 0.0f, 1000L);
		float expectedSuppHeat = ak12.heatPerShot() + (WeaponProceduralPhysics.SHOT_HEAT_SUPPRESSED - WeaponProceduralPhysics.SHOT_HEAT_BASE);
		assertEquals(expectedSuppHeat, suppWs.heat01(), 1e-4f);

		// Muzzle sparks (6-8 unsuppressed, 1-2 suppressed) and short-lived vapor trail
		MuzzleBlastPool pool = new MuzzleBlastPool();
		pool.spawnSmallArmsMuzzleFlash(0.0, 1.5, 0.0, 0.0f, 0.0f, -1.0f, 0, 1, false);
		int unsuppSparks = pool.sparkStreaks().size();
		assertTrue(unsuppSparks >= 6 && unsuppSparks <= 8, "expected 6-8 unsuppressed muzzle sparks, got " + unsuppSparks);
		assertEquals(0.22f, pool.sparkStreaks().getFirst().sizeScale(), 1e-4f);

		pool.clear();
		pool.spawnSmallArmsMuzzleFlash(0.0, 1.5, 0.0, 0.0f, 0.0f, -1.0f, 0, 3, true);
		int suppSparks = pool.sparkStreaks().size();
		assertTrue(suppSparks >= 1 && suppSparks <= 2, "expected 1-2 suppressed embers, got " + suppSparks);

		pool.spawnSmallArmsVaporTrail(0.0, 1.5, 0.0, 0.0, 1.5, -18.0, false, 1);
		assertEquals(1, pool.smallArmsVaporTrails().size());
		pool.step(0.16f);
		assertEquals(1, pool.smallArmsVaporTrails().size(), "vapor trail must remain visible past 0.16 s");
		pool.step(0.12f);
		assertTrue(pool.smallArmsVaporTrails().isEmpty(), "vapor trail should expire cleanly after ~0.24 s");
	}

	@Test
	void uprightRollClampsAgainstHeadOverhangReloadCancelsGraphAndLandHeavyUsesPreImpactFallSpeed() {
		// Overhang block at x=1, y=1 (height 1.0..2.0 m): upright roll must stop before x=1, prone roll passes cleanly underneath!
		com.sector0.client.state.DetachedTurretSim.SolidBlockQuery overhang = (bx, by, bz) -> bx == 1 && by == 1;
		double[] uprightDisp = WeaponProceduralPhysics.clampRollDisplacementAgainstWalls(
			0.55, 0.0, 0.5, 0.50, 0.0, false, overhang
		);
		assertTrue(uprightDisp[0] < 0.20, "upright roll must stop before chest/head overhang, got dx=" + uprightDisp[0]);
		double[] proneDisp = WeaponProceduralPhysics.clampRollDisplacementAgainstWalls(
			0.55, 0.0, 0.5, 0.50, 0.0, true, overhang
		);
		assertEquals(0.50, proneDisp[0], 1e-4, "prone barrel roll must clear 1m+ overhang");

		// Reload cancel by WeaponStateSync(reloadState=0) cancels WeaponAnimationGraph action cleanly
		WeaponClientState ws = new WeaponClientState();
		ws.syncHeldItemFromPlayer("ak12_2023", new String[] {"", "", "", "", "mag_ak12_30"}, 1, 15, 30, false, 1);
		ws.startActionAnim(WeaponActionAnim.RELOAD_TACTICAL, 2.15f);
		assertTrue(ws.animationGraph().isActionActive());
		ws.onWeaponStateSync(
			new com.sector0.client.protocol.Sector0Messages.WeaponStateSync(
				"ak12_2023", 1, "mag_ak12_30", 15, 30, 1, 0, false, 0, 0, 0,
				java.util.List.of("", "", "", "", "mag_ak12_30"), 0
			),
			2000L
		);
		assertFalse(ws.animationGraph().isActionActive(), "server reload_state=0 must cancel animGraph reload clip");

		// Deduplicated selector click: startActionAnim + graph cue emits ONLY ONE cue!
		ws.drainPendingFoleyCues();
		ws.startActionAnim(WeaponActionAnim.FIRE_MODE_SWITCH, 0.32f);
		ws.updateCameraBoneFromGraph(new WeaponAnimationGraph.EvaluatedPose(
			java.util.Map.of(), 0f, 0f, 0f, 0f, 0f, 0f, false, java.util.List.of("selector_click")
		));
		assertEquals(1, ws.drainPendingFoleyCues().size(), "selector_click must not double-play foley");

		// Pre-landing fall speed triggers land_heavy even when landing tick velY is zeroed!
		assertFalse(ws.pollLandingTransition(false, -8.5f));
		assertTrue(ws.pollLandingTransition(true, 0.0f));
	}

	@Test
	void block3CodRecoilSpringBoltVibeFovPunchAndShockRoll() {
		assertEquals(23.0f, WeaponProceduralPhysics.SPRING_OMEGA_MIN, 1e-4f);
		assertEquals(30.0f, WeaponProceduralPhysics.SPRING_OMEGA_MAX, 1e-4f);
		assertEquals(0.82f, WeaponProceduralPhysics.SPRING_DAMPING_ZETA, 1e-4f);

		WeaponDef ak12 = WeaponSpecLoader.loadDefaultCatalog().weapon("ak12_2023").orElseThrow();
		WeaponProceduralPhysics phys = new WeaponProceduralPhysics();
		RecoilImpulse imp = phys.onShot(ak12, 1.0f, 1.0f, PlayerStance.STANDING, false, 1.0f, 0.85f);

		assertTrue(imp.springZKickM() >= 0.045f,
			"Tarkov-style recoil must punch crisply back into shoulder/elbow (>= 4.5 cm), got " + imp.springZKickM());

		assertTrue(imp.fovPunchDeg() >= 0.60f && imp.fovPunchDeg() <= 1.25f,
			"FOV punch must stay within [0.60, 1.25] deg, got " + imp.fovPunchDeg());
		assertTrue(Math.abs(imp.cameraShockRollDeg()) > 0.08f && Math.abs(imp.cameraShockRollDeg()) <= 0.42f,
			"Camera shock roll must be crisp and bounded within +/-0.42 deg, got " + imp.cameraShockRollDeg());

		// Advance 0.005s -> high-frequency bolt vibe is active; advance to 0.03s -> FOV punch peaks
		phys.step(0.005f, false, false, PlayerStance.STANDING, false, 0.0f, false, false);
		assertTrue(Math.abs(phys.boltVibeOffsetZM()) > 1e-4f || Math.abs(phys.boltVibePitchDeg()) > 0.02f,
			"bolt cycling micro-vibration must be active right after shot");
		phys.step(0.025f, false, false, PlayerStance.STANDING, false, 0.0f, false, false);
		float fovPeak = phys.fovPunchDeg();
		assertTrue(fovPeak >= imp.fovPunchDeg() * 0.85f,
			"FOV punch should peak near 0.03 s, got " + fovPeak + " vs " + imp.fovPunchDeg());

		// Advance 0.18s -> FOV punch, bolt vibe, and shock roll settle cleanly back to ~0
		for (int i = 0; i < 18; i++) {
			phys.step(0.01f, false, false, PlayerStance.STANDING, false, 0.0f, false, false);
		}
		assertEquals(0.0f, phys.fovPunchDeg(), 0.02f);
		assertEquals(0.0f, phys.boltVibeOffsetZM(), 1e-4f);
		assertTrue(Math.abs(phys.cameraShockRollDeg()) < 0.05f);
	}

	@Test
	void block3FivePhysiologicalAimChannelsAndMountedProneCompensation() {
		WeaponProceduralPhysics phys = new WeaponProceduralPhysics();

		// Channel 1: High pain produces irregular 5-8 Hz tremor and slows ADS; adrenaline suppresses ~85% and boosts ADS +15%
		var painOnly = new WeaponProceduralPhysics.PhysioAimInput(
			0.88f, 1.0f, 1.0f, false, false, 1.0f, 1.0f, false, false, 1.0f,
			0.0f, 0.0f, 0.0f, false, false, 1.0f
		);
		float maxPainYaw = 0.0f;
		for (int i = 0; i < 20; i++) {
			phys.stepPhysioAim(0.015f, painOnly);
			maxPainYaw = Math.max(maxPainYaw, Math.abs(phys.physioWeaponYawDeg()));
		}
		assertTrue(maxPainYaw > 0.15f, "high pain must induce noticeable tremor, got " + maxPainYaw);
		assertTrue(phys.physioAdsSpeedMult() < 0.85f, "high pain must slow ADS speed");

		// Adrenaline: suppresses ~85% of pain tremor, boosts ADS, and drives 120-145 BPM cardiac pulse
		var adrenOnPain = new WeaponProceduralPhysics.PhysioAimInput(
			0.88f, 1.0f, 1.0f, false, false, 1.0f, 1.0f, false, false, 1.0f,
			0.0f, 1.0f, 0.0f, false, false, 1.0f
		);
		float maxAdrenYaw = 0.0f;
		float maxCardiacPitch = 0.0f;
		for (int i = 0; i < 35; i++) {
			phys.stepPhysioAim(0.015f, adrenOnPain);
			maxAdrenYaw = Math.max(maxAdrenYaw, Math.abs(phys.physioWeaponYawDeg()));
			maxCardiacPitch = Math.max(maxCardiacPitch, phys.physioCardiacPitchDeg());
		}
		assertTrue(maxAdrenYaw < maxPainYaw * 0.35f, "adrenaline must strongly suppress pain tremor");
		assertTrue(maxCardiacPitch > 0.10f, "adrenaline must drive rhythmic cardiac pulse on aim");

		// Morphine: suppresses 100% of pain tremor while adding +25% mouse lag viscosity
		var morphOnPain = new WeaponProceduralPhysics.PhysioAimInput(
			0.88f, 1.0f, 1.0f, false, false, 1.0f, 1.0f, false, false, 1.0f,
			0.0f, 0.0f, 1.0f, false, false, 1.0f
		);
		phys.stepPhysioAim(0.05f, morphOnPain);
		assertEquals(1.25f, phys.physioMouseLagMult(), 0.02f);

		// Channel 2: Fractured left arm -> persistent cant [-5.5..-2.5 deg], sag, 1.6-2.4x turn lag, reduced hold-breath,
		// AND 65% compensation when mounted or prone
		WeaponProceduralPhysics armPhys = new WeaponProceduralPhysics();
		var leftFracStand = new WeaponProceduralPhysics.PhysioAimInput(
			0.0f, 0.35f, 1.0f, true, false, 1.0f, 1.0f, false, false, 1.0f,
			0.0f, 0.0f, 0.0f, false, false, 1.0f
		);
		armPhys.stepPhysioAim(0.05f, leftFracStand);
		float standCant = armPhys.physioWeaponRollDeg();
		assertTrue(standCant >= 2.5f && standCant <= 5.6f, "left fracture must cant weapon counter-clockwise (top-left), got " + standCant);
		assertTrue(armPhys.physioWeaponShiftYM() < -0.010f, "fractured arm must sag weapon");
		assertTrue(armPhys.physioMouseLagMult() >= 1.6f && armPhys.physioMouseLagMult() <= 2.45f,
			"fractured arm must increase turn lag 1.6-2.4x, got " + armPhys.physioMouseLagMult());
		assertTrue(armPhys.physioHoldBreathCapMult() <= 0.50f, "fractured arm must cut hold-breath duration");

		var leftFracMounted = new WeaponProceduralPhysics.PhysioAimInput(
			0.0f, 0.35f, 1.0f, true, false, 1.0f, 1.0f, false, false, 1.0f,
			0.0f, 0.0f, 0.0f, true, false, 1.0f
		);
		armPhys.stepPhysioAim(0.05f, leftFracMounted);
		assertEquals(standCant * 0.35f, armPhys.physioWeaponRollDeg(), 0.08f, "mounting must compensate 65% of arm cant");

		var leftFracProne = new WeaponProceduralPhysics.PhysioAimInput(
			0.0f, 0.35f, 1.0f, true, false, 1.0f, 1.0f, false, false, 1.0f,
			0.0f, 0.0f, 0.0f, false, true, 1.0f
		);
		armPhys.stepPhysioAim(0.05f, leftFracProne);
		assertEquals(standCant * 0.35f, armPhys.physioWeaponRollDeg(), 0.08f, "prone must compensate 65% of arm cant");

		// Channel 3: Exertion / low stamina heave & arm-fatigue droop
		WeaponProceduralPhysics exertPhys = new WeaponProceduralPhysics();
		var exhausted = new WeaponProceduralPhysics.PhysioAimInput(
			0.0f, 1.0f, 1.0f, false, false, 0.10f, 0.12f, true, true, 1.0f,
			0.0f, 0.0f, 0.0f, false, false, 1.0f
		);
		float minShiftY = 0.0f;
		float maxPitchAbs = 0.0f;
		for (int i = 0; i < 40; i++) {
			exertPhys.stepPhysioAim(0.05f, exhausted);
			minShiftY = Math.min(minShiftY, exertPhys.physioWeaponShiftYM());
			maxPitchAbs = Math.max(maxPitchAbs, Math.abs(exertPhys.physioWeaponPitchDeg()));
		}
		assertTrue(minShiftY < -0.008f, "low stamina must produce weapon droop/heave, got " + minShiftY);
		assertTrue(maxPitchAbs > 0.50f, "low stamina must produce vertical breathing heave, got " + maxPitchAbs);

		// Channel 4: Directional flyby flinch (1.2..2.8 deg) decays cleanly over ~0.28 s + concussion vestibular roll
		WeaponProceduralPhysics flinchPhys = new WeaponProceduralPhysics();
		flinchPhys.triggerFlybyFlinch(1.0f, 0.75f);
		flinchPhys.stepPhysioAim(0.01f, WeaponProceduralPhysics.PhysioAimInput.HEALTHY);
		float peakFlinch = flinchPhys.physioWeaponYawDeg();
		assertTrue(peakFlinch >= 1.2f && peakFlinch <= 3.0f, "flyby flinch should kick 1.2..2.8 deg, got " + peakFlinch);
		for (int i = 0; i < 30; i++) {
			flinchPhys.stepPhysioAim(0.01f, WeaponProceduralPhysics.PhysioAimInput.HEALTHY);
		}
		assertTrue(Math.abs(flinchPhys.physioWeaponYawDeg()) < peakFlinch * 0.15f,
			"flyby flinch must decay smoothly over ~0.28 s");

		var concussed = new WeaponProceduralPhysics.PhysioAimInput(
			0.0f, 1.0f, 1.0f, false, false, 1.0f, 1.0f, false, false, 1.0f,
			0.85f, 0.0f, 0.0f, false, false, 0.0f
		);
		float maxCamRoll = 0.0f;
		for (int i = 0; i < 30; i++) {
			flinchPhys.stepPhysioAim(0.05f, concussed);
			maxCamRoll = Math.max(maxCamRoll, Math.abs(flinchPhys.physioCameraRollDeg()));
		}
		assertTrue(maxCamRoll > 1.2f, "concussion must drive slow vestibular camera roll, got " + maxCamRoll);
	}

	@Test
	void block3DiegeticDualStaminaPredictionJumpDegradationAndCreativeBypass() {
		WeaponClientState ws = new WeaponClientState();
		ws.updatePhysioAndStaminaContext(false, 60.0f, 0.0f, 1.0f, 1.0f, false, false, 1.0f, 1.0f, false, 0.0f, 0.0f, 0.0f, true);

		// Jump 1 -> 1.00x height, Jump 2 (airborne 0.25s) -> 0.86x, Jump 3 (airborne 0.40s) -> 0.72x, Jump 4 -> blocked!
		var j1 = ws.consumeLocalJump(false);
		assertTrue(j1.allowed());
		assertEquals(1.00f, j1.heightMult(), 1e-3f);
		assertEquals(1.00f, j1.horizMult(), 1e-3f);
		assertEquals(0, j1.effortTier());
		assertTrue(ws.effectiveStaminaMoveSpeedMult(true) < 0.95f, "landing slow should briefly reduce ground movement speed");
		assertEquals(1.00f, ws.effectiveStaminaMoveSpeedMult(false), 1e-3f, "landing slow must NOT damp mid-air horizontal input");

		// Simulate airborne jump arc (no ground regen while in the air)
		ws.updatePhysioAndStaminaContext(false, 60.0f, 0.0f, 1.0f, 1.0f, false, false, 1.0f, 1.0f, false, 0.0f, 0.0f, 0.0f, false);
		for (int i = 0; i < 5; i++) {
			ws.stepVisualTimers(0.05f, 1.0f, 1.0f, 2.0f, false, false);
		}
		var j2 = ws.consumeLocalJump(false);
		assertTrue(j2.allowed());
		assertEquals(0.86f, j2.heightMult(), 1e-3f);
		assertEquals(1, j2.effortTier());

		for (int i = 0; i < 8; i++) {
			ws.stepVisualTimers(0.05f, 1.0f, 1.0f, 2.0f, false, false);
		}
		var j3 = ws.consumeLocalJump(false);
		assertTrue(j3.allowed());
		assertEquals(0.72f, j3.heightMult(), 1e-3f);
		assertEquals(2, j3.effortTier());

		for (int i = 0; i < 14; i++) {
			ws.stepVisualTimers(0.05f, 1.0f, 1.0f, 2.0f, false, false);
		}
		var j4 = ws.consumeLocalJump(false);
		assertFalse(j4.allowed(), "exhausted player in Survival must be blocked from bunny-hopping");
		assertTrue(ws.isLegExhausted(), "3 rapid consecutive jumps must trigger diegetic leg exhaustion");

		// Server 0x38 sync reconciles encumbrance (45.00 kg = 4500 centi-kg blocks tac-sprint and slows walk)
		ws.onPlayerStaminaSync(new com.sector0.client.protocol.Sector0Messages.PlayerStaminaSync(
			255, 255, 0, 0, 0, 0, 0, 255, 4500
		));
		assertFalse(ws.canLocalTacSprint(), "heavy encumbrance > 42 kg must disable tactical sprint");
		assertEquals(0.76f, ws.effectiveStaminaMoveSpeedMult(), 1e-3f);

		// Creative/Spectator bypasses stamina completely
		ws.updatePhysioAndStaminaContext(true, 60.0f, 0.0f, 1.0f, 1.0f, false, false, 1.0f, 1.0f, false, 0.0f, 0.0f, 0.0f, true);
		assertTrue(ws.isStaminaCreativeExempt());
		assertTrue(ws.canLocalTacSprint());
		assertTrue(ws.canLocalPlayerJump());
		for (int i = 0; i < 6; i++) {
			var jc = ws.consumeLocalJump(true);
			assertTrue(jc.allowed());
			assertEquals(1.0f, jc.heightMult(), 1e-4f);
		}
		assertEquals(1.0f, ws.effectiveStaminaMoveSpeedMult(), 1e-4f);
	}
}

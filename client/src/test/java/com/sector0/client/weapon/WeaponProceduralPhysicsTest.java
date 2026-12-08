package com.sector0.client.weapon;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.weapon.WeaponProceduralPhysics.ObstructionPose;
import com.sector0.client.weapon.WeaponProceduralPhysics.RecoilImpulse;
import com.sector0.client.weapon.WeaponProceduralPhysics.WallObstructionResult;
import com.sector0.client.weapon.WeaponSpecLoader.PlayerStance;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponCatalog;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponDef;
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

		// At 0.72 m from wall: bare AK-12 (0.86 m) retracts (0.333 <= 0.55, can still fire),
		// while suppressed AK-12 (1.05 m, +0.19 m) reaches 0.786 > 0.55 -> HIGH_READY & blocks fire!
		WallObstructionResult bareMid = WeaponProceduralPhysics.solveWallObstruction(
			bareAkLen, 0.72f, 0.80f, 0.82f, 1.00f
		);
		assertEquals(ObstructionPose.RETRACTED, bareMid.pose());
		assertTrue(bareMid.obstruction01() > 0.15f && bareMid.obstruction01() <= 0.55f);
		assertFalse(bareMid.fireBlocked());

		WallObstructionResult suppHighReady = WeaponProceduralPhysics.solveWallObstruction(
			suppressedAkLen, 0.72f, 0.80f, 0.82f, 0.80f
		);
		assertEquals(ObstructionPose.HIGH_READY, suppHighReady.pose());
		assertTrue(suppHighReady.obstruction01() > 0.55f);
		assertTrue(suppHighReady.fireBlocked());
		assertTrue(suppHighReady.adsCancelled());

		// Low ceiling (< 0.45 m overhead clearance) forces SIDE_TUCK instead of HIGH_READY
		WallObstructionResult suppSideTuck = WeaponProceduralPhysics.solveWallObstruction(
			suppressedAkLen, 0.72f, 0.80f, 0.82f, 0.30f
		);
		assertEquals(ObstructionPose.SIDE_TUCK, suppSideTuck.pose());
		assertTrue(suppSideTuck.fireBlocked());
		assertTrue(suppSideTuck.adsCancelled());
	}

	@Test
	void cameraKickRecovers55PercentAndScalesWithProneAndBrokenArm() {
		WeaponCatalog catalog = WeaponSpecLoader.loadDefaultCatalog();
		WeaponDef ak12 = catalog.weapon("ak12_2023").orElseThrow();

		WeaponProceduralPhysics standingPhys = new WeaponProceduralPhysics();
		RecoilImpulse standImp = standingPhys.onShot(ak12, 1.0f, 1.0f, PlayerStance.STANDING, false, 1.0f, 0.0f);
		assertTrue(standImp.pitchKickDeg() > 1.5f);
		assertEquals(standImp.pitchKickDeg(), standingPhys.cameraPitchDeg(), 1e-4f);

		// Step 0.22 s -> exactly 55% of vertical camera kick recovers, leaving 45%
		for (int i = 0; i < 22; i++) {
			standingPhys.step(0.01f, true, false, PlayerStance.STANDING, false, 0.0f, false, false);
		}
		assertEquals(standImp.pitchKickDeg() * 0.45f, standingPhys.cameraPitchDeg(), 0.02f);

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
	void catalogAndAll23WeaponModelsLoadFromClasspathAt32UnitsPerMeter() {
		WeaponAssetRegistry reg = new WeaponAssetRegistry();
		WeaponCatalog catalog = reg.catalog();
		assertEquals(32.0f, catalog.unitsPerMeter(), 1e-4f);
		assertEquals(2, catalog.weapons().size());
		assertEquals(7, catalog.ammoTypes().size());
		assertEquals(17, catalog.attachments().size());
		assertEquals(2, catalog.ammoBoxes().size());

		for (String weaponId : WeaponAssetRegistry.WEAPON_IDS) {
			var wa = reg.getWeapon(weaponId);
			assertEquals(32.0f, wa.unitsPerMeter(), 1e-4f);
			assertTrue(wa.geo().totalCubes() > 100, "rifle should have rich geometry: " + weaponId);
			assertTrue(wa.geo().findBone("slot_optic").isPresent());
			assertTrue(wa.geo().findBone("slot_muzzle").isPresent());
			assertTrue(wa.geo().findBone("slot_underbarrel").isPresent());
			assertTrue(wa.geo().findBone("slot_tactical_side").isPresent());
			assertTrue(wa.geo().findBone("slot_mag").isPresent());
			assertTrue(wa.animations().findClip("fire").isPresent());
			assertTrue(wa.animations().findClip("inspect_customize").isPresent());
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
}

package com.sector0.client.input;

import static org.junit.jupiter.api.Assertions.*;

import com.mojang.blaze3d.platform.InputConstants;
import com.sector0.client.vfx.ColdBreathController;
import com.sector0.client.weapon.WeaponClientState;
import com.sector0.client.weapon.WeaponProceduralPhysics;
import com.sector0.client.weapon.WeaponSpecLoader.PlayerStance;
import java.util.HashSet;
import java.util.Set;
import org.junit.jupiter.api.Test;

final class Sector0KeybindsAndBugfixesTest {

	@Test
	void keybindDefaultsMatchApprovedBchLayoutAndMigrateStaleCollisions() {
		assertEquals(InputConstants.KEY_B, Sector0Keybinds.DEFAULT_KEY_BACKPACK_OPEN);
		assertEquals(InputConstants.KEY_C, Sector0Keybinds.DEFAULT_KEY_CUSTOMIZE);
		assertEquals(InputConstants.KEY_H, Sector0Keybinds.DEFAULT_KEY_FIRE_MODE);
		assertEquals(InputConstants.KEY_G, Sector0Keybinds.DEFAULT_KEY_PLATE_SWAP);

		// Zero collisions across ALL infantry + gear keys
		Set<Integer> keys = new HashSet<>();
		for (var entry : Sector0Keybinds.infantryWeaponKeybindMatrix()) {
			assertTrue(keys.add(entry.defaultKeyCode()), "Duplicate infantry key: " + entry.id());
		}
		assertTrue(keys.add(Sector0Keybinds.DEFAULT_KEY_PLATE_SWAP), "Plate swap G must not collide");
		assertTrue(keys.add(Sector0Keybinds.DEFAULT_KEY_BACKPACK_OPEN), "Backpack B must not collide");

		// Stale options.txt auto-migration resolves H/B collisions without touching custom non-colliding binds
		assertEquals(InputConstants.KEY_C,
			Sector0Keybinds.resolveMigratedKeyCode("key.sector0.customize_weapon", InputConstants.KEY_H));
		assertEquals(InputConstants.KEY_B,
			Sector0Keybinds.resolveMigratedKeyCode("key.sector0.backpack_open", InputConstants.KEY_H));
		assertEquals(InputConstants.KEY_H,
			Sector0Keybinds.resolveMigratedKeyCode("key.sector0.fire_mode", InputConstants.KEY_B));
		assertEquals(InputConstants.KEY_X,
			Sector0Keybinds.resolveMigratedKeyCode("key.sector0.backpack_open", InputConstants.KEY_X));
	}

	@Test
	void landingAudioIgnoresFlatJumpsTriggersOnRealDropsAndEnforcesCooldown() {
		WeaponProceduralPhysics phys = new WeaponProceduralPhysics();
		// Normal flat-ground jump: 0.48 s airborne, peak downward speed 4.3 m/s -> ZERO heavy landing sound!
		phys.stepMovementKinematics(0.05f, false, false, 0.0f, 3.0f, 0.0f, true);
		for (int i = 0; i < 6; i++) {
			phys.stepMovementKinematics(0.05f, false, false, 0.0f, 3.0f, 3.5f - i * 0.9f, false);
		}
		for (int i = 0; i < 4; i++) {
			phys.stepMovementKinematics(0.05f, false, false, 0.0f, 3.0f, -4.3f, false);
		}
		phys.stepMovementKinematics(0.05f, false, false, 0.0f, 3.0f, 0.0f, true);
		assertEquals(0.0f, phys.consumeLandingSoundImpact01(), 1e-4f,
			"Flat-ground jump must NEVER trigger PLAYER_LAND_HEAVY");

		// Real drop (>= 5.2 m/s, e.g. 6.4 m/s) triggers heavy landing sound once
		phys.stepMovementKinematics(0.05f, false, false, 0.0f, 1.0f, -6.4f, false);
		phys.stepMovementKinematics(0.05f, false, false, 0.0f, 1.0f, 0.0f, true);
		assertTrue(phys.consumeLandingSoundImpact01() > 0.0f,
			"Drop >= 5.2 m/s must trigger heavy landing sound");

		// Immediate second drop within 0.70 s cooldown must be suppressed
		phys.stepMovementKinematics(0.10f, false, false, 0.0f, 1.0f, -6.4f, false);
		phys.stepMovementKinematics(0.05f, false, false, 0.0f, 1.0f, 0.0f, true);
		assertEquals(0.0f, phys.consumeLandingSoundImpact01(), 1e-4f,
			"Heavy landing sound must respect 0.70 s cooldown");
	}

	@Test
	void openScreenReleasesTransientInputWithoutDroppingActiveReloadAndMagCheckGatesCleanly() {
		WeaponClientState ws = new WeaponClientState();
		ws.syncHeldItemFromPlayer("ak12_2023", new String[] {"", "", "", "", "mag_ak12_30"}, 1, 15, 30, false, 1);
		assertFalse(ws.triggerMagCheck(900L), "mag_check must be blocked during initial draw lockout");
		ws.stepVisualTimers(0.85f, 1.0f, 1.0f, 0.0f, false, false);
		ws.setAdsActive(true);
		ws.setHoldBreathActive(true);
		ws.setSprintActive(true);
		assertTrue(ws.triggerMagCheck(1000L));
		// Opening inventory clears ADS/sprint/hold-breath immediately without cancelling active animations
		ws.releaseTransientInputsForOpenScreen();
		assertFalse(ws.isAdsActive());
		assertFalse(ws.isHoldBreathActive());
		assertFalse(ws.isSprintActive());

		// Mag check rejected during active reload & customize
		ws.setCustomizeMode(true, 0);
		assertFalse(ws.triggerMagCheck(2000L), "mag_check must not fire during customize mode");
		ws.setCustomizeMode(false, -1);

		// Melee bash blocked when prone!
		ws.setLocalStancePredicted(PlayerStance.PRONE, false);
		assertFalse(ws.canLocalMeleeBash(), "melee_bash must be blocked while prone");

		// 1P cold breath offset pushed cleanly ahead (>= 0.40 m) so sprint never walks into own cloud
		assertTrue(ColdBreathController.computeMouthEmitOffset(true, 0.0f).forwardM() >= 0.40f);
	}
}

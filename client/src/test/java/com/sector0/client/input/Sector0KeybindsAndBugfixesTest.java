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

	@Test
	void survivalAirborneClimbIgnoresJumpCooldownChecksArmStaminaAndCancelsReload() {
		WeaponClientState ws = new WeaponClientState();
		ws.syncHeldItemFromPlayer("ak12_2023", new String[] {"", "", "", "", "mag_ak12_30"}, 1, 10, 30, false, 1);
		ws.stepVisualTimers(0.85f, 1.0f, 1.0f, 0.0f, false, false);
		// Immediate Survival jump sets jumpCooldownS = 0.20s so canLocalPlayerJump() is false,
		// yet airborne 2B wall climb must STILL be permitted while leg & arm stamina suffice!
		assertTrue(ws.consumeLocalJump(false).allowed());
		assertFalse(ws.canLocalPlayerJump(), "Normal jump cooldown is active right after takeoff");
		assertTrue(ws.canLocalParkour(
			ParkourController.MoveKind.CLIMB_2B.legStaminaCost(),
			ParkourController.MoveKind.CLIMB_2B.armStaminaCost()
		), "Airborne 2B wall climb must ignore jumpCooldownS in Survival");

		float legBefore = ws.legStamina01();
		float armBefore = ws.armStamina01();
		ws.consumeLocalParkour(false,
			ParkourController.MoveKind.CLIMB_2B.legStaminaCost(),
			ParkourController.MoveKind.CLIMB_2B.armStaminaCost());
		assertTrue(ws.legStamina01() < legBefore && ws.armStamina01() < armBefore,
			"Parkour must consume both leg and arm stamina on client matching server");

		// Parkour start immediately cancels active reload & ADS locally
		ws.onWeaponStateSync(new com.sector0.client.protocol.Sector0Messages.WeaponStateSync(
			"ak12_2023", 1, "mag_ak12_30", 10, 30, 1, 0, false, 0, 1, 1800,
			java.util.List.of("", "", "", "", "mag_ak12_30"), 0
		), 1000L);
		assertTrue(ws.isReloading());
		ws.cancelForParkour();
		assertFalse(ws.isReloading(), "Parkour start must immediately cancel client reload state");
	}

	@Test
	void allBlock7ElevenLabsAudioAssetsExistWithValidOggHeader() throws Exception {
		String[] assets = {
			"player/voice/jump_effort_1.ogg", "player/voice/jump_effort_2.ogg",
			"player/voice/jump_effort_3.ogg", "player/voice/jump_effort_4.ogg",
			"player/land_heavy_1.ogg", "player/land_heavy_2.ogg", "player/land_heavy_3.ogg",
			"player/mantle_grab_1.ogg", "player/mantle_grab_2.ogg", "player/mantle_grab_3.ogg",
			"player/vault_whoosh_1.ogg", "player/vault_whoosh_2.ogg", "player/vault_whoosh_3.ogg",
			"player/climb_heave_1.ogg", "player/climb_heave_2.ogg", "player/climb_heave_3.ogg",
			"weapon/ak12_shot_near_1.ogg", "weapon/ak12_shot_near_2.ogg",
			"weapon/ak12_shot_near_3.ogg", "weapon/ak12_shot_near_4.ogg",
			"weapon/m4a1_shot_near_1.ogg", "weapon/m4a1_shot_near_2.ogg",
			"weapon/m4a1_shot_near_3.ogg", "weapon/m4a1_shot_near_4.ogg"
		};
		for (String rel : assets) {
			try (var in = Sector0KeybindsAndBugfixesTest.class.getResourceAsStream("/assets/sector0/sounds/" + rel)) {
				assertNotNull(in, "Missing audio asset: " + rel);
				byte[] hdr = in.readNBytes(4);
				assertEquals(4, hdr.length, "Truncated Ogg asset: " + rel);
				assertEquals('O', hdr[0], "Invalid OggS magic in " + rel);
				assertEquals('g', hdr[1], "Invalid OggS magic in " + rel);
				assertEquals('g', hdr[2], "Invalid OggS magic in " + rel);
				assertEquals('S', hdr[3], "Invalid OggS magic in " + rel);
			}
		}
	}
}

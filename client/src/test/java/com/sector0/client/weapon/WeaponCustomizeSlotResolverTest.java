package com.sector0.client.weapon;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.input.Sector0Keybinds;
import com.sector0.client.input.Sector0Keybinds.KeybindEntry;
import com.sector0.client.weapon.WeaponClientState.InventoryItemRef;
import com.sector0.client.weapon.WeaponClientState.SlotOption;
import com.sector0.client.weapon.WeaponProceduralPhysics.ObstructionPose;
import com.sector0.client.weapon.WeaponProceduralPhysics.WallObstructionResult;
import com.sector0.client.weapon.WeaponSpecLoader.AttachSlotKind;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponCatalog;
import java.util.HashSet;
import java.util.List;
import java.util.Optional;
import java.util.Set;
import org.junit.jupiter.api.Test;

class WeaponCustomizeSlotResolverTest {
	@Test
	void onlyInventoryOwnedCompatibleAttachmentsAppearPlusEmptySlot() {
		WeaponCatalog catalog = WeaponSpecLoader.loadDefaultCatalog();

		// Player carries: compatible AK suppressor (slot 5), INCOMPATIBLE NATO suppressor (slot 6),
		// an optic (wrong slot for MUZZLE, slot 7), and a compatible 60rd AK mag (wrong slot for MUZZLE, slot 8).
		List<InventoryItemRef> inventory = List.of(
			new InventoryItemRef(5, "muzzle_ak12_suppressor", 0),
			new InventoryItemRef(6, "muzzle_socom556_rc2", 0),
			new InventoryItemRef(7, "optic_eotech_exps3", 0),
			new InventoryItemRef(8, "mag_ak_6l31_60", 60)
		);

		List<SlotOption> akMuzzleOpts = WeaponClientState.resolveCompatibleSlotOptions(
			catalog, "ak12_2023", AttachSlotKind.MUZZLE, "muzzle_ak12_brake", inventory
		);

		// Expect exactly 3 options: [∅ Снять] (-1), currently equipped brake (-2), and inventory AK suppressor (slot 5).
		// NATO suppressor (slot 6) and wrong-slot items MUST NOT appear; no unowned items conjured!
		assertEquals(3, akMuzzleOpts.size());
		assertTrue(akMuzzleOpts.get(0).isEmptyDetach());
		assertEquals(-1, akMuzzleOpts.get(0).invSlot());
		assertEquals("muzzle_ak12_brake", akMuzzleOpts.get(1).itemId());
		assertTrue(akMuzzleOpts.get(1).equipped());
		assertEquals("muzzle_ak12_suppressor", akMuzzleOpts.get(2).itemId());
		assertEquals(5, akMuzzleOpts.get(2).invSlot());

		// Cycling forward (+1, F) from equipped brake selects AK suppressor at real inventory slot 5
		Optional<SlotOption> nextFwd = WeaponClientState.resolveNextSwapOption(akMuzzleOpts, +1);
		assertTrue(nextFwd.isPresent());
		assertEquals(5, nextFwd.get().invSlot());
		assertEquals("muzzle_ak12_suppressor", nextFwd.get().itemId());

		// Cycling backward (-1, Shift+F) from equipped brake selects [∅ Снять] (-1)
		Optional<SlotOption> nextBack = WeaponClientState.resolveNextSwapOption(akMuzzleOpts, -1);
		assertTrue(nextBack.isPresent());
		assertTrue(nextBack.get().isEmptyDetach());
		assertEquals(-1, nextBack.get().invSlot());

		// Empty inventory with no equipped optic yields ONLY [∅ Снять] -> cycling is a no-op (zero dupes!)
		List<SlotOption> emptyOpticOpts = WeaponClientState.resolveCompatibleSlotOptions(
			catalog, "ak12_2023", AttachSlotKind.OPTIC, "", List.of()
		);
		assertEquals(1, emptyOpticOpts.size());
		assertTrue(emptyOpticOpts.get(0).isEmptyDetach());
		assertTrue(WeaponClientState.resolveNextSwapOption(emptyOpticOpts, +1).isEmpty());
	}

	@Test
	void keybindMatrixHasZeroConflictWithVehicleRadioMedicalAndVanillaChat() {
		List<KeybindEntry> matrix = Sector0Keybinds.infantryWeaponKeybindMatrix();
		assertEquals(8, matrix.size());

		// Every infantry weapon key must be distinct and strictly gated to on-foot (!seatedBefore)
		Set<Integer> seenKeys = new HashSet<>();
		for (KeybindEntry entry : matrix) {
			assertTrue(entry.onFootOnlyGated(), "key must be gated to !seatedBefore: " + entry.id());
			assertTrue(seenKeys.add(entry.defaultKeyCode()), "duplicate infantry keycode for " + entry.id());
			assertNotEquals(Sector0Keybinds.DEFAULT_KEY_VANILLA_CHAT, entry.defaultKeyCode(),
				"must not collide with vanilla chat (T): " + entry.id());
			assertNotEquals(Sector0Keybinds.DEFAULT_KEY_VANILLA_CROUCH, entry.defaultKeyCode(),
				"must not collide with crouch/prone-to-crouch (LShift): " + entry.id());
			assertNotEquals(Sector0Keybinds.DEFAULT_KEY_RADIO_PTT, entry.defaultKeyCode(),
				"must not collide with Radio PTT (LAlt): " + entry.id());
			assertNotEquals(Sector0Keybinds.DEFAULT_KEY_MEDICAL_INSPECT, entry.defaultKeyCode(),
				"must not collide with Medical Inspect (`~`): " + entry.id());
		}

		// Explicit Spec §9.1 invariants: U != T, LCtrl != LShift, J != LAlt
		assertNotEquals(Sector0Keybinds.DEFAULT_KEY_VANILLA_CHAT, Sector0Keybinds.DEFAULT_KEY_TACTICAL_TOGGLE);
		assertNotEquals(Sector0Keybinds.DEFAULT_KEY_VANILLA_CROUCH, Sector0Keybinds.DEFAULT_KEY_HOLD_BREATH);
		assertNotEquals(Sector0Keybinds.DEFAULT_KEY_RADIO_PTT, Sector0Keybinds.DEFAULT_KEY_MAG_CHECK);
	}

	@Test
	void obstructionRetractsWeaponAndTriggersBarrelBumpWhileAllowingWallPressedShots() {
		WeaponClientState ws = new WeaponClientState();
		ws.syncHeldItemFromPlayer("ak12_2023", new String[] {"", "muzzle_ak12_suppressor", "", "", "mag_ak12_30"});
		ws.setAdsActive(true);
		assertTrue(ws.isAdsActive());

		// Mild retraction (0.40 <= 0.55): firing allowed and ADS preserved
		ws.updateWallObstruction(0.40f, ObstructionPose.RETRACTED);
		assertTrue(ws.isAdsActive());
		assertTrue(WeaponClientState.canEmitWeaponFireRequest(true, false, false, ws.obstruction01(), true));

		// Wall-flush obstruction (> 0.55): retracts barrel and emits barrel_bump edge while still permitting wall-pressed fire & ADS!
		WallObstructionResult wallFlush = WeaponProceduralPhysics.solveWallObstruction(
			1.05f, 0.70f, 0.72f, 0.75f, 1.0f
		);
		assertTrue(wallFlush.obstruction01() > 0.55f);
		assertFalse(wallFlush.fireBlocked(), "wall-pressed rifle must remain able to fire straight from barrel");
		assertFalse(wallFlush.adsCancelled(), "wall-pressed rifle must keep ADS available");

		boolean bump = ws.updateWallObstruction(wallFlush.obstruction01(), wallFlush.pose());
		assertTrue(bump, "first contact > 0.55 should trigger barrel_bump sound edge");
		assertTrue(ws.isAdsActive(), "wall-pressed contact preserves ADS");
		assertTrue(WeaponClientState.canEmitWeaponFireRequest(true, false, false, ws.obstruction01(), true),
			"wall-pressed contact still permits WeaponFireRequest");
	}
}

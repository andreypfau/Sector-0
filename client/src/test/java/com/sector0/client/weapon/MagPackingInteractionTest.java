package com.sector0.client.weapon;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertInstanceOf;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.MagPackAction;
import com.sector0.client.protocol.Sector0Messages.MagPackSessionSync;
import com.sector0.client.weapon.ui.MagPackingPipRenderer;
import com.sector0.client.weapon.ui.MagPackingPipRenderer.LayoutZones;
import com.sector0.client.weapon.ui.MagPackingScreen.Controller;
import java.util.ArrayList;
import java.util.List;
import org.junit.jupiter.api.Test;

class MagPackingInteractionTest {
	@Test
	void lidMustBeOpenedBeforePickingCartridge() {
		List<ClientMessage> sent = new ArrayList<>();
		Controller ctrl = new Controller(
			sent::add, 0, "mag_ak12_30", 30, new byte[0],
			9, "ammo_box_545", 2, 30, 30
		);

		assertFalse(ctrl.isLidOpen());
		assertFalse(ctrl.onClickCartridge(1000L), "cannot pick cartridge while box lid is closed");
		assertFalse(ctrl.isHoldingCartridge());
		assertTrue(sent.isEmpty());

		// Click closed lid -> opens lid (-115 deg animation)
		assertTrue(ctrl.onClickLid());
		assertTrue(ctrl.isLidOpen());
		assertFalse(ctrl.onClickLid(), "second click on already-open lid is a no-op");

		// Now clicking a cartridge picks it up cleanly
		assertTrue(ctrl.onClickCartridge(1500L));
		assertTrue(ctrl.isHoldingCartridge());
		assertEquals(2, ctrl.heldAmmoId());

		// Dropping onto feed lips commits LoadOne
		assertTrue(ctrl.onClickOrDropFeedLips(1600L));
		assertFalse(ctrl.isHoldingCartridge());
		assertTrue(ctrl.isSeatingActive());
		assertEquals(1, sent.size());
		MagPackAction act = assertInstanceOf(MagPackAction.class, sent.get(0));
		assertEquals(WeaponClientState.MAG_OP_LOAD_ONE, act.op());
		assertEquals(0, act.magSlot());
		assertEquals(9, act.boxSlot());
	}

	@Test
	void holdContinuousFeedRespectsMinimum320msServerIntervalAndStopsAtMagCapacityOrEmptyBox() {
		List<ClientMessage> sent = new ArrayList<>();
		// Magazine already has 28/30 rounds; box has 10 rounds -> continuous feed must load at most 2 rounds and stop!
		byte[] startRounds = new byte[28];
		for (int i = 0; i < 28; i++) {
			startRounds[i] = 2;
		}
		Controller ctrl = new Controller(
			sent::add, 1, "mag_ak12_30", 30, startRounds,
			10, "ammo_box_545", 2, 10, 30
		);

		ctrl.onClickLid();
		assertTrue(ctrl.onClickCartridge(1000L));
		assertTrue(ctrl.isContinuousFeedHeld());

		long nowMs = 1000L;
		long lastLoadMs = -1L;
		int simulatedMagLen = 28;
		int simulatedBoxCnt = 10;

		// Simulate 3 seconds at 20 Hz while holding LMB on open box
		for (int tick = 0; tick < 60; tick++) {
			nowMs += 50L;
			boolean emitted = ctrl.tick(0.05f, nowMs);
			if (emitted) {
				if (lastLoadMs >= 0L) {
					long deltaMs = nowMs - lastLoadMs;
					assertTrue(deltaMs >= Controller.MIN_SERVER_STEP_MS,
						"continuous feed interval must stay >= 320 ms, got " + deltaMs + " ms");
				}
				lastLoadMs = nowMs;
				simulatedMagLen++;
				simulatedBoxCnt--;
				byte[] updated = new byte[simulatedMagLen];
				for (int i = 0; i < simulatedMagLen; i++) {
					updated[i] = 2;
				}
				ctrl.syncFromServer(new MagPackSessionSync(
					true, 1, 10, "mag_ak12_30", 30, updated, 2, simulatedBoxCnt, 30, 0
				));
			}
		}

		assertEquals(2, sent.size(), "must stop immediately upon reaching mag capacity (30/30)");
		assertFalse(ctrl.isContinuousFeedHeld());

		// Also verify stopping cleanly on empty box (boxCount == 0)
		List<ClientMessage> sent2 = new ArrayList<>();
		Controller emptyBoxCtrl = new Controller(
			sent2::add, 2, "mag_pmag_30", 30, new byte[0],
			11, "ammo_box_556", 5, 1, 30
		);
		emptyBoxCtrl.onClickLid();
		emptyBoxCtrl.onClickCartridge(5000L);
		long t = 5000L;
		for (int tick = 0; tick < 40; tick++) {
			t += 50L;
			if (emptyBoxCtrl.tick(0.05f, t)) {
				emptyBoxCtrl.syncFromServer(new MagPackSessionSync(
					true, 2, 11, "mag_pmag_30", 30, new byte[] {5}, 5, 0, 30, 0
				));
			}
		}
		assertEquals(1, sent2.size(), "must stop immediately when ammo box hits 0 rounds");
		assertFalse(emptyBoxCtrl.isContinuousFeedHeld());
	}

	@Test
	void unloadAndSwitchBoxProduceCorrectMagPackActionPayloads() {
		List<ClientMessage> sent = new ArrayList<>();
		Controller ctrl = new Controller(
			sent::add, 3, "mag_ak12_30", 30, new byte[] {2, 2, 3},
			12, "ammo_box_545", 2, 20, 30
		);

		// RMB on top round emits UnloadOne (op = 4)
		assertTrue(ctrl.onRightClickTopRound(2000L));
		// Rapid second RMB < 320 ms later is throttled client-side
		assertFalse(ctrl.onRightClickTopRound(2150L));
		// After >= 320 ms, second UnloadOne succeeds
		assertTrue(ctrl.onRightClickTopRound(2350L));

		// Switching box emits SwitchBoxSlot (op = 2) with new box slot & resets lid to closed
		ctrl.onClickLid();
		assertTrue(ctrl.isLidOpen());
		ctrl.onSwitchBox(15, "ammo_box_545", 3, 18, 30);
		assertFalse(ctrl.isLidOpen(), "newly selected ammo box must start with closed lid");
		assertEquals(15, ctrl.boxSlot());
		assertEquals(3, ctrl.boxAmmoId());

		assertEquals(3, sent.size());
		MagPackAction unload1 = assertInstanceOf(MagPackAction.class, sent.get(0));
		assertEquals(WeaponClientState.MAG_OP_UNLOAD_ONE, unload1.op());
		assertEquals(3, unload1.magSlot());
		assertEquals(12, unload1.boxSlot());

		MagPackAction unload2 = assertInstanceOf(MagPackAction.class, sent.get(1));
		assertEquals(WeaponClientState.MAG_OP_UNLOAD_ONE, unload2.op());

		MagPackAction switchBox = assertInstanceOf(MagPackAction.class, sent.get(2));
		assertEquals(WeaponClientState.MAG_OP_SWITCH_BOX_SLOT, switchBox.op());
		assertEquals(3, switchBox.magSlot());
		assertEquals(15, switchBox.boxSlot());
	}

	@Test
	void projected3DHitboxesSeparateBoxAndMagazineAndMapCursorExactly() {
		int[][] viewports = {{640, 360}, {427, 240}, {800, 600}};
		for (int[] vp : viewports) {
			int w = vp[0];
			int h = vp[1];
			LayoutZones zones = MagPackingPipRenderer.computeLayoutZones(0, 0, w, h);
			assertTrue(zones.cartridgesZone().centerX() < w / 2, "ammo box must project left of center");
			assertTrue(zones.magBodyZone().centerX() > w / 2, "magazine must project right of center");
			assertTrue(zones.cartridgesZone().x1() < zones.magBodyZone().x0() + 20, "box and mag zones should not wildly overlap");
			assertTrue(zones.feedLipsZone().y0() >= 0 && zones.magBodyZone().y1() <= h, "magazine must stay inside viewport");

			float scale = MagPackingPipRenderer.computeSceneScale(w, h);
			float[] centerWorld = MagPackingPipRenderer.screenToPipWorld(w * 0.5, h * 0.5, 0, 0, w, h, scale);
			assertEquals(0.0f, centerWorld[0], 1e-4f);
			assertEquals(0.0f, centerWorld[1], 1e-4f);
		}
	}
}

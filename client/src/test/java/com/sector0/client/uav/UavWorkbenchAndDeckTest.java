package com.sector0.client.uav;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.model.OrdnanceAssetRegistry;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.UavEquipmentAction;
import com.sector0.client.protocol.Sector0Messages.UavLaunchOrder;
import com.sector0.client.protocol.Sector0Messages.UavLauncherInteract;
import com.sector0.client.protocol.Sector0Messages.UavLauncherState;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.UavLauncherClientState;
import com.sector0.client.uav.UavAssetRegistry.UavAssets;
import com.sector0.client.uav.UavLauncherControlScreen.LauncherDeckController;
import com.sector0.client.uav.UavWorkbenchPipRenderer.ProjectedSlotHit;
import com.sector0.client.uav.UavWorkbenchPipRenderer.SlotId;
import com.sector0.client.uav.UavWorkbenchScreen.TraySlotEntry;
import com.sector0.client.uav.UavWorkbenchScreen.WorkbenchController;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import org.junit.jupiter.api.Test;

final class UavWorkbenchAndDeckTest {

	@Test
	void rmbPullOutScalesWithEaseOutBackOvershootAndPendulumSwayRespondsAndDamps() {
		Map<String, Integer> inv = new HashMap<>(Map.of(
			EquipmentAssetRegistry.ID_UAV_BATTERY, 1,
			OrdnanceAssetRegistry.ID_PG7VL_WARHEAD, 1,
			OrdnanceAssetRegistry.ID_FIBER_SPOOL_MODULE, 1
		));
		List<ClientMessage> sent = new ArrayList<>();
		WorkbenchController ctrl = new WorkbenchController(
			UavAssetRegistry.ID_FPV_QUAD_10,
			UavAssetRegistry.shared(),
			OrdnanceAssetRegistry.shared(),
			inv::getOrDefault,
			() -> false,
			sent::add,
			null,
			() -> {}
		);
		ctrl.resize(640, 360);
		for (int i = 0; i < 20; i++) {
			ctrl.step(0.02f, 320.0, 180.0);
		}

		TraySlotEntry warheadCard = ctrl.trayEntries().stream()
			.filter(e -> OrdnanceAssetRegistry.ID_PG7VL_WARHEAD.equals(e.itemId()))
			.findFirst()
			.orElse(null);
		assertNotNull(warheadCard, "pg7vl_warhead card must exist in fpv_quad_10 tray");

		double startX = warheadCard.cardX() + warheadCard.cardW() * 0.5;
		double startY = warheadCard.cardY() + warheadCard.cardH() * 0.5;
		assertTrue(ctrl.onMouseClicked(1, startX, startY, false), "RMB click on tray card must start pull-out");
		assertTrue(ctrl.isDraggingModule());
		assertEquals(0.32f, ctrl.draggedScale(), 1e-3f, "pull-out must start from tray miniature scale 0.32");

		// Step across 0.24 s pull-out duration -> expect scale > 1.0 overshoot mid-pull then settle at ~1.0.
		float peakScale = 0.0f;
		for (int i = 0; i < 16; i++) {
			ctrl.step(0.016f, startX, startY);
			peakScale = Math.max(peakScale, ctrl.draggedScale());
		}
		assertTrue(peakScale > 1.015f, "easeOutBack pull-out should slightly overshoot 1.0, peak=" + peakScale);
		for (int i = 0; i < 10; i++) {
			ctrl.step(0.02f, startX, startY);
		}
		assertEquals(1.0f, ctrl.draggedScale(), 0.02f, "scale must settle cleanly to 1.0");

		// Horizontal mouse velocity excites pendulumRollDeg; vertical velocity excites pendulumPitchDeg.
		double curX = startX;
		double curY = startY;
		float peakRoll = 0.0f;
		for (int i = 0; i < 8; i++) {
			curX -= 18.0;
			ctrl.onMouseDragged(1, curX, curY, -18.0, 0.0);
			ctrl.step(0.016f, curX, curY);
			peakRoll = Math.max(peakRoll, Math.abs(ctrl.pendulumRollDeg()));
		}
		assertTrue(peakRoll > 2.0f, "horizontal mouse velocity must excite pendulumRollDeg, got " + peakRoll);

		float peakPitch = 0.0f;
		for (int i = 0; i < 8; i++) {
			curY += 18.0;
			ctrl.onMouseDragged(1, curX, curY, 0.0, 18.0);
			ctrl.step(0.016f, curX, curY);
			peakPitch = Math.max(peakPitch, Math.abs(ctrl.pendulumPitchDeg()));
		}
		assertTrue(peakPitch > 2.0f, "vertical mouse velocity must excite pendulumPitchDeg, got " + peakPitch);

		// Stop moving mouse -> pendulum must damp back toward 0 deg.
		for (int i = 0; i < 80; i++) {
			ctrl.step(0.02f, curX, curY);
		}
		assertTrue(Math.abs(ctrl.pendulumRollDeg()) < 0.35f,
			"pendulumRollDeg must damp back toward 0, got " + ctrl.pendulumRollDeg());
		assertTrue(Math.abs(ctrl.pendulumPitchDeg()) < 0.35f,
			"pendulumPitchDeg must damp back toward 0, got " + ctrl.pendulumPitchDeg());
	}

	@Test
	void flipOrientationGatesTopBatteryVsUndersideMountsAndHidesVtxAntennaOnFiberSpool() {
		Map<String, Integer> inv = new HashMap<>(Map.of(
			EquipmentAssetRegistry.ID_UAV_BATTERY, 1,
			OrdnanceAssetRegistry.ID_PG7VL_WARHEAD, 1,
			OrdnanceAssetRegistry.ID_FIBER_SPOOL_MODULE, 1
		));
		List<ClientMessage> sent = new ArrayList<>();
		List<String> syncedConfig = new ArrayList<>();
		WorkbenchController ctrl = new WorkbenchController(
			UavAssetRegistry.ID_FPV_QUAD_10,
			UavAssetRegistry.shared(),
			OrdnanceAssetRegistry.shared(),
			(id, def) -> inv.getOrDefault(id, def),
			() -> false,
			sent::add,
			(droneId, bat, pay, fib) -> {
				syncedConfig.clear();
				syncedConfig.add(droneId + "|" + bat + "|" + pay + "|" + fib);
			},
			() -> {}
		);
		ctrl.resize(640, 360);
		for (int i = 0; i < 20; i++) {
			ctrl.step(0.02f, 320.0, 180.0);
		}

		// Upright (pitch = 0 deg): battery accessible, underside mounts blocked.
		ctrl.setRotation(-24.0f, 0.0f);
		assertTrue(ctrl.isSlotAccessible(SlotId.BATTERY), "battery top slot must be accessible at pitch=0");
		assertFalse(ctrl.isSlotAccessible(SlotId.PAYLOAD_MOUNT), "payload_mount must stay locked upright at pitch=0");
		assertFalse(ctrl.isSlotAccessible(SlotId.SPOOL_MOUNT), "spool_mount must stay locked upright at pitch=0");

		ProjectedSlotHit batteryHit = ctrl.projectSlotHit(SlotId.BATTERY);
		assertNotNull(batteryHit);
		assertTrue(batteryHit.accessible());

		// Attempting to snap PG-7VL while upright must NOT mount it.
		TraySlotEntry pgCard = findCard(ctrl, OrdnanceAssetRegistry.ID_PG7VL_WARHEAD);
		ProjectedSlotHit rawPayloadHit = ctrl.projectSlotHit(SlotId.PAYLOAD_MOUNT);
		assertNotNull(rawPayloadHit);
		assertFalse(rawPayloadHit.accessible());
		ctrl.onMouseClicked(1, pgCard.cardX() + 10.0, pgCard.cardY() + 10.0, false);
		ctrl.step(0.25f, rawPayloadHit.centerX(), rawPayloadHit.centerY());
		ctrl.onMouseReleased(1, rawPayloadHit.centerX(), rawPayloadHit.centerY());
		assertEquals("", ctrl.payloadId(), "upright drone must refuse underside payload snap");
		assertTrue(sent.isEmpty(), "failed snap must emit zero packets");

		// Snap battery on top while upright.
		TraySlotEntry batCard = findCard(ctrl, EquipmentAssetRegistry.ID_UAV_BATTERY);
		ctrl.onMouseClicked(1, batCard.cardX() + 10.0, batCard.cardY() + 10.0, false);
		ctrl.step(0.25f, batteryHit.centerX(), batteryHit.centerY());
		ctrl.onMouseReleased(1, batteryHit.centerX(), batteryHit.centerY());
		assertTrue(ctrl.batteryInstalled());
		UavEquipmentAction batAction = (UavEquipmentAction) sent.getLast();
		assertEquals(5, batAction.action());
		assertEquals(UavAssetRegistry.ID_FPV_QUAD_10, batAction.droneId());
		assertTrue(batAction.batteryInstalled());
		assertEquals("", batAction.payloadId());
		assertFalse(batAction.fiberSpool());

		// Flip upside down (pitch = 180 deg): underside payload_mount & spool_mount unlock, battery locks.
		ctrl.setRotation(-24.0f, 180.0f);
		assertFalse(ctrl.isSlotAccessible(SlotId.BATTERY), "battery slot must hide when drone flipped 180 deg");
		assertTrue(ctrl.isSlotAccessible(SlotId.PAYLOAD_MOUNT), "payload_mount must unlock when flipped 180 deg");
		assertTrue(ctrl.isSlotAccessible(SlotId.SPOOL_MOUNT), "spool_mount must unlock when flipped 180 deg");

		ProjectedSlotHit flippedPayloadHit = ctrl.projectSlotHit(SlotId.PAYLOAD_MOUNT);
		assertNotNull(flippedPayloadHit);
		assertTrue(flippedPayloadHit.accessible());
		ctrl.onMouseClicked(1, pgCard.cardX() + 10.0, pgCard.cardY() + 10.0, false);
		for (int i = 0; i < 16; i++) {
			ctrl.step(0.016f, flippedPayloadHit.centerX(), flippedPayloadHit.centerY());
		}
		assertEquals(SlotId.PAYLOAD_MOUNT, ctrl.hoveredTargetSlot(), "hovering over flipped payload_mount must magnet-target it");
		ctrl.onMouseReleased(1, flippedPayloadHit.centerX(), flippedPayloadHit.centerY());
		assertEquals(OrdnanceAssetRegistry.ID_PG7VL_WARHEAD, ctrl.payloadId());
		assertTrue(ctrl.isSnapAnimating(), "releasing RMB on slot must trigger 0.20 s snap-seat slide-in");

		UavEquipmentAction payAction = (UavEquipmentAction) sent.getLast();
		assertEquals(5, payAction.action());
		assertEquals(UavAssetRegistry.ID_FPV_QUAD_10, payAction.droneId());
		assertTrue(payAction.batteryInstalled());
		assertEquals(OrdnanceAssetRegistry.ID_PG7VL_WARHEAD, payAction.payloadId());
		assertFalse(payAction.fiberSpool());

		// Snap fiber_spool_module onto spool_mount -> emits fiberSpool=true AND hides vtx_antenna!
		TraySlotEntry spoolCard = findCard(ctrl, OrdnanceAssetRegistry.ID_FIBER_SPOOL_MODULE);
		ProjectedSlotHit spoolHit = ctrl.projectSlotHit(SlotId.SPOOL_MOUNT);
		assertNotNull(spoolHit);
		assertTrue(spoolHit.accessible());
		ctrl.onMouseClicked(1, spoolCard.cardX() + 10.0, spoolCard.cardY() + 10.0, false);
		ctrl.step(0.25f, spoolHit.centerX(), spoolHit.centerY());
		ctrl.onMouseReleased(1, spoolHit.centerX(), spoolHit.centerY());
		assertTrue(ctrl.fiberSpool());

		UavEquipmentAction spoolAction = (UavEquipmentAction) sent.getLast();
		assertEquals(5, spoolAction.action());
		assertEquals(OrdnanceAssetRegistry.ID_PG7VL_WARHEAD, spoolAction.payloadId());
		assertTrue(spoolAction.fiberSpool());
		assertEquals("fpv_quad_10|true|pg7vl_warhead|true", syncedConfig.getLast());

		UavAssets fpvAssets = UavAssetRegistry.shared().get(UavAssetRegistry.ID_FPV_QUAD_10);
		Set<String> unbatHidden = UavWorkbenchPipRenderer.computeHiddenBones(
			UavAssetRegistry.ID_FPV_QUAD_10, fpvAssets.geo(), false, false
		);
		assertTrue(unbatHidden.contains("battery"), "unattached battery bone must stay hidden on drone");
		assertFalse(unbatHidden.contains("vtx_antenna"));

		Set<String> fiberHidden = UavWorkbenchPipRenderer.computeHiddenBones(
			UavAssetRegistry.ID_FPV_QUAD_10, fpvAssets.geo(), true, true
		);
		assertFalse(fiberHidden.contains("battery"));
		assertTrue(fiberHidden.contains("vtx_antenna"), "mounting fiber_spool_module must hide vtx_antenna bone");

		// Verify mavic_3t drop_mount availability when flipped.
		WorkbenchController mavicCtrl = new WorkbenchController(
			UavAssetRegistry.ID_MAVIC_3T,
			UavAssetRegistry.shared(),
			OrdnanceAssetRegistry.shared(),
			(id, def) -> OrdnanceAssetRegistry.ID_VOG_17_DROP.equals(id) ? 2 : 1,
			() -> false,
			sent::add,
			null,
			() -> {}
		);
		mavicCtrl.resize(640, 360);
		for (int i = 0; i < 20; i++) {
			mavicCtrl.step(0.02f, 320.0, 180.0);
		}
		mavicCtrl.setRotation(0.0f, 180.0f);
		assertTrue(mavicCtrl.isSlotAccessible(SlotId.DROP_MOUNT));
		ProjectedSlotHit dropHit = mavicCtrl.projectSlotHit(SlotId.DROP_MOUNT);
		assertNotNull(dropHit);
		TraySlotEntry vogCard = findCard(mavicCtrl, OrdnanceAssetRegistry.ID_VOG_17_DROP);
		mavicCtrl.onMouseClicked(1, vogCard.cardX() + 10.0, vogCard.cardY() + 10.0, false);
		mavicCtrl.step(0.25f, dropHit.centerX(), dropHit.centerY());
		mavicCtrl.onMouseReleased(1, dropHit.centerX(), dropHit.centerY());
		assertEquals(OrdnanceAssetRegistry.ID_VOG_17_DROP, mavicCtrl.payloadId());

		// Verify FLIP 180 button smoothly barrel-rolls fpv_quad_10 upside down & back upright.
		ctrl.setRotation(-24.0f, 24.0f);
		ctrl.toggleFlip180();
		for (int i = 0; i < 20; i++) {
			ctrl.step(0.02f, 320.0, 180.0);
		}
		assertTrue(ctrl.isSlotAccessible(SlotId.PAYLOAD_MOUNT), "toggleFlip180 must unlock underside slots");
		ctrl.toggleFlip180();
		for (int i = 0; i < 20; i++) {
			ctrl.step(0.02f, 320.0, 180.0);
		}
		assertTrue(ctrl.isSlotAccessible(SlotId.BATTERY), "second toggleFlip180 must return upright to battery slot");

		// Verify rq20_puma exposes battery slot only.
		assertEquals(List.of(SlotId.BATTERY), UavWorkbenchPipRenderer.compatibleSlotsForDrone(UavAssetRegistry.ID_RQ20_PUMA));
	}

	@Test
	void launcherControlDeckGuardedToggleBlocksClosedCoverAndEmitsLaunchOrderAfterOpening() {
		UavMissionScreen.clearAllSavedPlans();
		ClientWorldState worldState = new ClientWorldState();
		// Launcher faces East (90 deg compass -> yawRad = -PI/2).
		float eastYawRad = (float) (-Math.PI * 0.5);
		worldState.apply(new UavLauncherState(
			42, 1, UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL,
			new double[] {100.0, 64.0, 200.0}, eastYawRad,
			UavLauncherClientState.STATE_ARMED, 0.0f, 2
		), 1_000L, 1_000_000_000L);

		List<ClientMessage> sent = new ArrayList<>();
		int[] routeOpened = {0};
		int[] launchBeeps = {0};
		LauncherDeckController deck = new LauncherDeckController(
			42,
			worldState,
			sent::add,
			id -> routeOpened[0] = id,
			() -> launchBeeps[0]++,
			() -> false
		);

		assertFalse(deck.isGuardCoverOpen(), "red safety cover starts closed");
		assertFalse(deck.tryCommitLaunchIfGuardOpen(), "launch cannot execute while safety cover is closed");
		assertTrue(sent.isEmpty());

		// Adjust azimuth knob +15 deg clockwise -> emits UavLauncherInteract(RotateYaw).
		deck.rotateAzimuthSteps(1);
		assertEquals(1, sent.size());
		UavLauncherInteract rotMsg = (UavLauncherInteract) sent.getLast();
		assertEquals(42, rotMsg.launcherId());
		assertEquals(1, rotMsg.action());
		assertEquals(eastYawRad - (float) Math.toRadians(15.0), rotMsg.targetYawRad(), 1e-4f);

		// Tune altitude and toggle LOITER -> saved in UavMissionScreen launcher plans.
		deck.adjustAltitudeSteps(2);
		deck.toggleTerminalMode();
		var saved = UavMissionScreen.savedPlanForLauncher(42);
		assertNotNull(saved);
		assertEquals(90.0f, saved.defaultCruiseAltM(), 1e-4f);
		assertEquals(UavMissionScreen.TERMINAL_LOITER_ORBIT, saved.terminalMode());

		// Click guarded launch toggle -> Phase 1 opens red cover (0..0.12 s), must NOT launch yet!
		sent.clear();
		deck.clickLaunchToggle();
		deck.tick(0.06f);
		assertTrue(deck.guardedToggle().state().coverOpen01() > 0.4f && deck.guardedToggle().state().coverOpen01() < 1.0f);
		assertFalse(deck.guardedToggle().state().isEngaged());
		assertTrue(sent.stream().noneMatch(m -> m instanceof UavLaunchOrder),
			"UavLaunchOrder must NOT fire while red guard cover is still closed/opening");

		// Finish cover lift + lever flip (0.12 + 0.10 s total) -> emits UavLaunchOrder + beep!
		deck.tick(0.08f);
		assertEquals(1.0f, deck.guardedToggle().state().coverOpen01(), 1e-4f);
		deck.tick(0.08f);

		UavLaunchOrder order = sent.stream()
			.filter(UavLaunchOrder.class::isInstance)
			.map(UavLaunchOrder.class::cast)
			.findFirst()
			.orElse(null);
		assertNotNull(order, "UavLaunchOrder must fire once red guard cover opens and lever flips");
		assertEquals(42, order.launcherId());
		assertEquals(UavAssetRegistry.ID_SHAHED_136, order.uavSpecId());
		assertEquals(90.0f, order.defaultCruiseAltM(), 1e-4f);
		assertEquals(UavMissionScreen.TERMINAL_LOITER_ORBIT, order.terminalMode());
		// No route plotted -> auto target generated 240 m along rotated launcher heading (105 deg ESE).
		double expectedAzmRad = Math.toRadians(105.0);
		assertEquals(100.0 + 240.0 * Math.sin(expectedAzmRad), order.targetPos()[0], 1e-2);
		assertEquals(200.0 - 240.0 * Math.cos(expectedAzmRad), order.targetPos()[2], 1e-2);
		assertEquals(1, launchBeeps[0]);

		// Verify route open button & PACK UP when armed+full & RELOAD when empty.
		deck.openMissionRouteScreen();
		assertEquals(42, routeOpened[0]);

		deck.requestPackUp();
		UavLauncherInteract packMsg = (UavLauncherInteract) sent.getLast();
		assertEquals(42, packMsg.launcherId());
		assertEquals(3, packMsg.action());

		worldState.apply(new UavLauncherState(
			42, 1, UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL,
			new double[] {100.0, 64.0, 200.0}, eastYawRad,
			UavLauncherClientState.STATE_EMPTY, 0.0f, 1
		), 2_000L, 2_000_000_000L);
		deck.requestReload();
		UavLauncherInteract reloadMsg = (UavLauncherInteract) sent.getLast();
		assertEquals(42, reloadMsg.launcherId());
		assertEquals(2, reloadMsg.action());

		// Also verify lancet_3_catapult deck (180 m default range, 80-160 m alt).
		worldState.apply(new UavLauncherState(
			77, 1, UavAssetRegistry.ID_LANCET_3_CATAPULT,
			new double[] {0.0, 64.0, 0.0}, 0.0f,
			UavLauncherClientState.STATE_ARMED, 0.0f, 1
		), 3_000L, 3_000_000_000L);
		LauncherDeckController lancetDeck = new LauncherDeckController(
			77, worldState, sent::add, id -> {}, () -> launchBeeps[0]++, () -> false
		);
		lancetDeck.adjustAltitudeSteps(-5);
		assertEquals(80.0f, lancetDeck.plan().defaultCruiseAltM(), 1e-4f);
		lancetDeck.clickLaunchToggle();
		lancetDeck.tick(0.24f);
		UavLaunchOrder lancetOrder = (UavLaunchOrder) sent.getLast();
		assertEquals(UavAssetRegistry.ID_LANCET_3, lancetOrder.uavSpecId());
		assertEquals(0.0, lancetOrder.targetPos()[0], 1e-2);
		assertEquals(-180.0, lancetOrder.targetPos()[2], 1e-2);
	}

	private static TraySlotEntry findCard(WorkbenchController ctrl, String itemId) {
		return ctrl.trayEntries().stream()
			.filter(e -> itemId.equals(e.itemId()))
			.findFirst()
			.orElseThrow();
	}
}

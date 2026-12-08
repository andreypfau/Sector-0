package com.sector0.client.uav;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.model.OrdnanceAssetRegistry;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.UavEquipmentAction;
import com.sector0.client.protocol.Sector0Messages.UavFlightPhase;
import com.sector0.client.protocol.Sector0Messages.UavLaunchOrder;
import com.sector0.client.protocol.Sector0Messages.UavLauncherInteract;
import com.sector0.client.protocol.Sector0Messages.UavLauncherState;
import com.sector0.client.protocol.Sector0Messages.UavSpawn;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.UavLauncherClientState;
import com.sector0.client.uav.UavAssetRegistry.UavAssets;
import com.sector0.client.uav.UavLauncherControlScreen.LauncherDeckController;
import com.sector0.client.uav.UavWorkbenchPipRenderer.ProjectedSlotHit;
import com.sector0.client.uav.UavWorkbenchPipRenderer.SlotAnchor;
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
		assertTrue(ctrl.onMouseClicked(0, startX, startY, false), "LMB click on tray card must start pull-out");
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
			ctrl.onMouseDragged(0, curX, curY, -18.0, 0.0);
			ctrl.step(0.016f, curX, curY);
			peakRoll = Math.max(peakRoll, Math.abs(ctrl.pendulumRollDeg()));
		}
		assertTrue(peakRoll > 2.0f, "horizontal mouse velocity must excite pendulumRollDeg, got " + peakRoll);

		float peakPitch = 0.0f;
		for (int i = 0; i < 8; i++) {
			curY += 18.0;
			ctrl.onMouseDragged(0, curX, curY, 0.0, 18.0);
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

		// Verify LMB drag orbits naturally without inversion (dx>0 -> yaw+, dy>0 -> pitch+).
		ctrl.setRotation(0.0f, 10.0f);
		ctrl.onMouseClicked(0, 200.0, 180.0, false);
		ctrl.onMouseDragged(0, 240.0, 200.0, 40.0, 20.0);
		ctrl.onMouseReleased(0, 240.0, 200.0);
		assertTrue(ctrl.yawDeg() > 5.0f, "LMB drag right must increase yaw, got " + ctrl.yawDeg());
		assertTrue(ctrl.pitchDeg() > 14.0f, "LMB drag down must increase pitch without inversion, got " + ctrl.pitchDeg());

		// Upright (pitch = 0 deg): battery accessible, underside mounts initially hidden.
		ctrl.setRotation(-24.0f, 0.0f);
		assertTrue(ctrl.isSlotAccessible(SlotId.BATTERY), "battery top slot must be accessible at pitch=0");
		assertFalse(ctrl.isSlotAccessible(SlotId.PAYLOAD_MOUNT), "payload_mount starts hidden at pitch=0");
		assertFalse(ctrl.isSlotAccessible(SlotId.SPOOL_MOUNT), "spool_mount starts hidden at pitch=0");

		ProjectedSlotHit batteryHit = ctrl.projectSlotHit(SlotId.BATTERY);
		assertNotNull(batteryHit);
		assertTrue(batteryHit.accessible());

		// Snap battery on top while upright via LMB drag.
		TraySlotEntry batCard = findCard(ctrl, EquipmentAssetRegistry.ID_UAV_BATTERY);
		ctrl.onMouseClicked(0, batCard.cardX() + 10.0, batCard.cardY() + 10.0, false);
		ctrl.step(0.25f, batteryHit.centerX(), batteryHit.centerY());
		ctrl.onMouseReleased(0, batteryHit.centerX(), batteryHit.centerY());
		assertTrue(ctrl.batteryInstalled());
		UavEquipmentAction batAction = (UavEquipmentAction) sent.getLast();
		assertEquals(5, batAction.action());
		assertEquals(UavAssetRegistry.ID_FPV_QUAD_10, batAction.droneId());
		assertTrue(batAction.batteryInstalled());
		assertEquals("", batAction.payloadId());
		assertFalse(batAction.fiberSpool());

		// LMB grabbing PG-7VL while upright automatically flips drone belly-up (no manual FLIP button needed!).
		TraySlotEntry pgCard = findCard(ctrl, OrdnanceAssetRegistry.ID_PG7VL_WARHEAD);
		ctrl.onMouseClicked(0, pgCard.cardX() + 10.0, pgCard.cardY() + 10.0, false);
		for (int i = 0; i < 24; i++) {
			ctrl.step(0.02f, 320.0, 180.0);
		}
		assertTrue(ctrl.isSlotAccessible(SlotId.PAYLOAD_MOUNT), "LMB pulling underside warhead must auto-flip drone belly-up");
		ProjectedSlotHit flippedPayloadHit = ctrl.projectSlotHit(SlotId.PAYLOAD_MOUNT);
		assertNotNull(flippedPayloadHit);
		assertTrue(flippedPayloadHit.accessible());
		for (int i = 0; i < 12; i++) {
			ctrl.step(0.016f, flippedPayloadHit.centerX(), flippedPayloadHit.centerY());
		}
		assertEquals(SlotId.PAYLOAD_MOUNT, ctrl.hoveredTargetSlot(), "hovering over flipped payload_mount must magnet-target it");
		ctrl.onMouseReleased(0, flippedPayloadHit.centerX(), flippedPayloadHit.centerY());
		assertEquals(OrdnanceAssetRegistry.ID_PG7VL_WARHEAD, ctrl.payloadId());
		assertTrue(ctrl.isSnapAnimating(), "releasing LMB on slot must trigger 0.20 s snap-seat slide-in");

		UavEquipmentAction payAction = (UavEquipmentAction) sent.getLast();
		assertEquals(5, payAction.action());
		assertEquals(UavAssetRegistry.ID_FPV_QUAD_10, payAction.droneId());
		assertTrue(payAction.batteryInstalled());
		assertEquals(OrdnanceAssetRegistry.ID_PG7VL_WARHEAD, payAction.payloadId());
		assertFalse(payAction.fiberSpool());

		// Snap fiber_spool_module onto spool_mount via LMB -> emits fiberSpool=true AND hides vtx_antenna!
		TraySlotEntry spoolCard = findCard(ctrl, OrdnanceAssetRegistry.ID_FIBER_SPOOL_MODULE);
		ProjectedSlotHit spoolHit = ctrl.projectSlotHit(SlotId.SPOOL_MOUNT);
		assertNotNull(spoolHit);
		assertTrue(spoolHit.accessible());
		ctrl.onMouseClicked(0, spoolCard.cardX() + 10.0, spoolCard.cardY() + 10.0, false);
		ctrl.step(0.25f, spoolHit.centerX(), spoolHit.centerY());
		ctrl.onMouseReleased(0, spoolHit.centerX(), spoolHit.centerY());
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
		mavicCtrl.onMouseClicked(0, vogCard.cardX() + 10.0, vogCard.cardY() + 10.0, false);
		mavicCtrl.step(0.25f, dropHit.centerX(), dropHit.centerY());
		mavicCtrl.onMouseReleased(0, dropHit.centerX(), dropHit.centerY());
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

		// Empty launcher at reserveDrones == 0 (team supply zone) must still allow RELOAD!
		worldState.apply(new UavLauncherState(
			88, 1, UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL,
			new double[] {10.0, 64.0, 20.0}, 0.0f,
			UavLauncherClientState.STATE_EMPTY, 0.0f, 0
		), 2_500L, 2_500_000_000L);
		LauncherDeckController supplyDeck = new LauncherDeckController(
			88, worldState, sent::add, id -> {}, () -> {}, () -> false
		);
		assertTrue(supplyDeck.canReload(), "supply-zone reload must be enabled when STATE_EMPTY and reserveDrones == 0");
		sent.clear();
		supplyDeck.requestReload();
		UavLauncherInteract supplyReload = (UavLauncherInteract) sent.getLast();
		assertEquals(88, supplyReload.launcherId());
		assertEquals(2, supplyReload.action());

		worldState.apply(new UavLauncherState(
			88, 1, UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL,
			new double[] {10.0, 64.0, 20.0}, 0.0f,
			UavLauncherClientState.STATE_RELOADING, 0.4f, 0
		), 2_700L, 2_700_000_000L);
		assertFalse(supplyDeck.canReload(), "reload must stay disabled while launcher is already reloading");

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

	@Test
	void rmbOnDroneFrameOrEmptySlotDoesNotCloseWhileBackdropRmbCloses() {
		WorkbenchController ctrl = new WorkbenchController(
			UavAssetRegistry.ID_FPV_QUAD_10,
			UavAssetRegistry.shared(),
			OrdnanceAssetRegistry.shared(),
			(id, def) -> 0,
			() -> false,
			msg -> {},
			null,
			() -> {}
		);
		ctrl.resize(640, 360);
		for (int i = 0; i < 20; i++) {
			ctrl.step(0.02f, 320.0, 180.0);
		}
		ctrl.setRotation(-24.0f, 0.0f);

		UavAssets fpvAssets = UavAssetRegistry.shared().get(UavAssetRegistry.ID_FPV_QUAD_10);
		float[] bounds = UavWorkbenchPipRenderer.projectDroneBounds(
			fpvAssets.geo(), ctrl.buildPose(), 0, 0, 640, 360
		);
		assertNotNull(bounds);
		double hullCenterX = (bounds[0] + bounds[2]) * 0.5;
		double hullCenterY = (bounds[1] + bounds[3]) * 0.5;

		// RMB on empty upright battery slot or drone hull center must NOT close the workbench.
		ProjectedSlotHit batHit = ctrl.projectSlotHit(SlotId.BATTERY);
		assertNotNull(batHit);
		assertTrue(ctrl.onMouseClicked(1, batHit.centerX(), batHit.centerY(), false));
		assertTrue(ctrl.onMouseReleased(1, batHit.centerX(), batHit.centerY()));
		assertFalse(ctrl.isClosing(), "RMB on empty accessible slot must not close workbench");
		assertTrue(ctrl.onMouseClicked(1, hullCenterX, hullCenterY, false));
		assertTrue(ctrl.onMouseReleased(1, hullCenterX, hullCenterY));
		assertFalse(ctrl.isClosing(), "RMB on drone hull frame must not close workbench");

		// Flip upside down -> RMB on empty payload_mount slot also must NOT close.
		ctrl.setRotation(-24.0f, 180.0f);
		ProjectedSlotHit payloadHit = ctrl.projectSlotHit(SlotId.PAYLOAD_MOUNT);
		assertNotNull(payloadHit);
		assertTrue(ctrl.onMouseClicked(1, payloadHit.centerX(), payloadHit.centerY(), false));
		assertTrue(ctrl.onMouseReleased(1, payloadHit.centerX(), payloadHit.centerY()));
		assertFalse(ctrl.isClosing(), "RMB on flipped empty payload_mount must not close workbench");

		// Quick RMB click+release on empty far-left backdrop strictly outside drone bounds & tray MUST close.
		assertTrue(hullCenterX > 60.0 && bounds[0] > 24.0);
		assertTrue(ctrl.onMouseClicked(1, 8.0, 8.0, false));
		assertTrue(ctrl.onMouseReleased(1, 8.0, 8.0));
		assertTrue(ctrl.isClosing(), "RMB click on empty backdrop outside drone bounds and tray must close workbench");
	}

	@Test
	void pumaBatteryInitVogMountUpgradeAndFullInventoryUnmountSyncSafely() {
		Sector0ClientMod.clearLocalPreppedDroneConfig();
		try {
			// 1. Fresh rq20_puma initializes with batteryInstalled = true without touching inventory.
			WorkbenchController freshPuma = new WorkbenchController(
				UavAssetRegistry.ID_RQ20_PUMA,
				UavAssetRegistry.shared(),
				OrdnanceAssetRegistry.shared(),
				(id, def) -> 0,
				() -> false,
				() -> true,
				msg -> {},
				Sector0ClientMod::setLocalPreppedDroneConfig,
				() -> {}
			);
			freshPuma.applyInitialLocalState(
				Sector0ClientMod.localPreppedDroneId(),
				Sector0ClientMod.localPreppedBatteryInstalled(),
				Sector0ClientMod.localPreppedPayloadId(),
				Sector0ClientMod.localPreppedPayloadCount(),
				Sector0ClientMod.localPreppedFiberSpool(),
				Sector0ClientMod.isLocalPumaDepletedOfBattery()
			);
			assertTrue(freshPuma.batteryInstalled(), "fresh rq20_puma must initialize with batteryInstalled = true");

			// Depleted rq20_puma initializes with batteryInstalled = false.
			Sector0ClientMod.setLocalPreppedDroneConfig(UavAssetRegistry.ID_RQ20_PUMA, false);
			assertTrue(Sector0ClientMod.isLocalPumaDepletedOfBattery());
			WorkbenchController depletedPuma = new WorkbenchController(
				UavAssetRegistry.ID_RQ20_PUMA,
				UavAssetRegistry.shared(),
				OrdnanceAssetRegistry.shared(),
				(id, def) -> 1,
				() -> false,
				() -> true,
				msg -> {},
				Sector0ClientMod::setLocalPreppedDroneConfig,
				() -> {}
			);
			depletedPuma.applyInitialLocalState(
				Sector0ClientMod.localPreppedDroneId(),
				Sector0ClientMod.localPreppedBatteryInstalled(),
				Sector0ClientMod.localPreppedPayloadId(),
				Sector0ClientMod.localPreppedPayloadCount(),
				Sector0ClientMod.localPreppedFiberSpool(),
				Sector0ClientMod.isLocalPumaDepletedOfBattery()
			);
			assertFalse(depletedPuma.batteryInstalled(), "depleted rq20_puma must keep batteryInstalled = false");

			// 2. vog_17_drop 1 -> 2 mount upgrade and exact 1 vs 2 loadout restore.
			Sector0ClientMod.clearLocalPreppedDroneConfig();
			Map<String, Integer> inv = new HashMap<>(Map.of(
				EquipmentAssetRegistry.ID_UAV_BATTERY, 1,
				OrdnanceAssetRegistry.ID_VOG_17_DROP, 1
			));
			List<ClientMessage> sent = new ArrayList<>();
			WorkbenchController mavic = new WorkbenchController(
				UavAssetRegistry.ID_MAVIC_3T,
				UavAssetRegistry.shared(),
				OrdnanceAssetRegistry.shared(),
				inv::getOrDefault,
				() -> false,
				() -> true,
				sent::add,
				Sector0ClientMod::setLocalPreppedDroneConfig,
				() -> {}
			);
			mavic.resize(640, 360);
			for (int i = 0; i < 20; i++) {
				mavic.step(0.02f, 320.0, 180.0);
			}
			mavic.setRotation(0.0f, 180.0f);
			ProjectedSlotHit dropHit = mavic.projectSlotHit(SlotId.DROP_MOUNT);
			assertNotNull(dropHit);
			TraySlotEntry vogCard = findCard(mavic, OrdnanceAssetRegistry.ID_VOG_17_DROP);

			// First drag with 1 VOG-17 in inventory -> mounts count 1 via LMB.
			mavic.onMouseClicked(0, vogCard.cardX() + 10.0, vogCard.cardY() + 10.0, false);
			mavic.step(0.25f, dropHit.centerX(), dropHit.centerY());
			mavic.onMouseReleased(0, dropHit.centerX(), dropHit.centerY());
			assertEquals(OrdnanceAssetRegistry.ID_VOG_17_DROP, mavic.payloadId());
			assertEquals(1, mavic.mountedPayloadCount());
			assertEquals(1, Sector0ClientMod.localPreppedPayloadCount());
			assertEquals(1, sent.size());

			// Pick up a second VOG-17 -> drag onto drop_mount upgrades 1 -> 2 and emits ConfigureDroneLoadout.
			inv.put(OrdnanceAssetRegistry.ID_VOG_17_DROP, 1);
			mavic.onMouseClicked(0, vogCard.cardX() + 10.0, vogCard.cardY() + 10.0, false);
			mavic.step(0.25f, dropHit.centerX(), dropHit.centerY());
			mavic.onMouseReleased(0, dropHit.centerX(), dropHit.centerY());
			assertEquals(2, mavic.mountedPayloadCount(), "second VOG-17 drag must upgrade 1 -> 2");
			assertEquals(2, Sector0ClientMod.localPreppedPayloadCount());
			assertEquals(2, sent.size());
			UavEquipmentAction upgradeMsg = (UavEquipmentAction) sent.getLast();
			assertEquals(5, upgradeMsg.action());
			assertEquals(OrdnanceAssetRegistry.ID_VOG_17_DROP, upgradeMsg.payloadId());

			// Exact count restore preserves 1 vs 2 cleanly.
			WorkbenchController restoredOne = new WorkbenchController(
				UavAssetRegistry.ID_MAVIC_3T, UavAssetRegistry.shared(), OrdnanceAssetRegistry.shared(),
				(id, def) -> 0, () -> false, msg -> {}, null, () -> {}
			);
			restoredOne.restoreLocalLoadout(true, OrdnanceAssetRegistry.ID_VOG_17_DROP, 1, false);
			assertEquals(1, restoredOne.mountedPayloadCount());

			WorkbenchController restoredTwo = new WorkbenchController(
				UavAssetRegistry.ID_MAVIC_3T, UavAssetRegistry.shared(), OrdnanceAssetRegistry.shared(),
				(id, def) -> 0, () -> false, msg -> {}, null, () -> {}
			);
			restoredTwo.restoreLocalLoadout(true, OrdnanceAssetRegistry.ID_VOG_17_DROP, 2, false);
			assertEquals(2, restoredTwo.mountedPayloadCount());

			// 3. Full inventory blocks local unmount so client does not desync when server refuses refund.
			boolean[] freeSlot = {false};
			List<ClientMessage> guardSent = new ArrayList<>();
			WorkbenchController fullInvCtrl = new WorkbenchController(
				UavAssetRegistry.ID_FPV_QUAD_10,
				UavAssetRegistry.shared(),
				OrdnanceAssetRegistry.shared(),
				(id, def) -> 0,
				() -> false,
				() -> freeSlot[0],
				guardSent::add,
				null,
				() -> {}
			);
			fullInvCtrl.resize(640, 360);
			fullInvCtrl.step(0.4f, 320.0, 180.0);
			fullInvCtrl.setRotation(-24.0f, 0.0f);
			fullInvCtrl.restoreLocalLoadout(true, OrdnanceAssetRegistry.ID_PG7VL_WARHEAD, 1, true);
			ProjectedSlotHit fpvBatHit = fullInvCtrl.projectSlotHit(SlotId.BATTERY);
			assertNotNull(fpvBatHit);

			assertTrue(fullInvCtrl.onMouseClicked(0, fpvBatHit.centerX(), fpvBatHit.centerY(), false));
			assertTrue(fullInvCtrl.batteryInstalled(), "LMB unmount with full inventory must stay installed");
			assertFalse(fullInvCtrl.isDraggingModule());
			assertFalse(fullInvCtrl.unmountSlot(SlotId.BATTERY));
			assertTrue(guardSent.isEmpty(), "blocked full-inventory unmount must emit zero packets");

			freeSlot[0] = true;
			assertTrue(fullInvCtrl.unmountSlot(SlotId.BATTERY));
			assertFalse(fullInvCtrl.batteryInstalled());
			assertEquals(1, guardSent.size());

			// 4. localPreppedDroneConfig stays intact across UavSpawn for other owner/spec, and clears only on local matching UavSpawn.
			Sector0ClientMod.setLocalPreppedDroneConfig(
				UavAssetRegistry.ID_FPV_QUAD_10, true, OrdnanceAssetRegistry.ID_PG7VL_WARHEAD, 1, true
			);
			ClientWorldState ws = new ClientWorldState();
			ws.setLocalPlayerEntityId(55);
			double[] p = {10.0, 65.0, 10.0};
			float[] v = {0.0f, 0.0f, 0.0f};

			Sector0ClientMod.onServerMessageUav(new UavSpawn(
				101, 0, 99, 1, UavAssetRegistry.ID_FPV_QUAD_10, OrdnanceAssetRegistry.ID_PG7VL_WARHEAD,
				0, p, v, 0.0f, 0.0f, 0.0f, 0, 0.0f, List.of(), p
			), ws);
			assertTrue(Sector0ClientMod.isLocalDronePrepped(UavAssetRegistry.ID_FPV_QUAD_10),
				"other player's UavSpawn must NOT clear localPreppedDroneConfig");

			Sector0ClientMod.onServerMessageUav(new UavSpawn(
				102, 5, 55, 1, UavAssetRegistry.ID_SHAHED_136, "",
				0, p, v, 0.0f, 0.0f, 0.0f, 0, 0.0f, List.of(), p
			), ws);
			assertTrue(Sector0ClientMod.isLocalDronePrepped(UavAssetRegistry.ID_FPV_QUAD_10),
				"launcher UavSpawn must NOT clear localPreppedDroneConfig");

			Sector0ClientMod.onServerMessageUav(new UavSpawn(
				103, 0, 55, 1, UavAssetRegistry.ID_FPV_QUAD_10, OrdnanceAssetRegistry.ID_PG7VL_WARHEAD,
				0, p, v, 0.0f, 0.0f, 0.0f, 0, 0.0f, List.of(), p
			), ws);
			assertFalse(Sector0ClientMod.isLocalDronePrepped(UavAssetRegistry.ID_FPV_QUAD_10),
				"matching local player quad UavSpawn must clear localPreppedDroneConfig");
			assertNull(Sector0ClientMod.localPreppedDroneId());
		} finally {
			Sector0ClientMod.clearLocalPreppedDroneConfig();
		}
	}

	@Test
	void mavic3tGeoHasRearBatteryBoneNotOnTopOfRtk() {
		UavAssets mavic = new UavAssetRegistry().get(UavAssetRegistry.ID_MAVIC_3T);
		GeoModel geo = mavic.geo();

		GeoBone batBone = geo.findBone("battery").orElse(null);
		assertNotNull(batBone, "mavic_3t.geo.json must define a dedicated 'battery' bone");
		assertEquals("body", batBone.parent(), "mavic_3t 'battery' bone must be a child of 'body'");
		// 5 rear battery cubes -> 5 * 6 = 30 baked quads, all located in the rear tail bay (z >= 2.3, y <= 2.1).
		assertEquals(30, batBone.quads().size(), "mavic_3t 'battery' bone must contain the exact 5 rear battery cubes");
		for (BakedQuad q : batBone.quads()) {
			for (BakedVertex v : q.vertices()) {
				assertTrue(v.z() >= 2.3f, "Mavic battery vertex must be in rear tail bay (z >= 2.3), got z=" + v.z());
				assertTrue(v.y() <= 2.1f, "Mavic battery vertex must sit below RTK dome (y <= 2.1), got y=" + v.y());
			}
		}

		// Workbench slot anchor resolves in the rear bay (+Z normal), never atop the orange RTK dome.
		SlotAnchor batAnchor = UavWorkbenchPipRenderer.resolveSlotAnchor(UavAssetRegistry.ID_MAVIC_3T, geo, SlotId.BATTERY);
		assertNotNull(batAnchor);
		float uPerM = mavic.unitsPerMeter();
		float anchorGeoY = batAnchor.posM().y * uPerM;
		float anchorGeoZ = batAnchor.posM().z * uPerM;
		assertTrue(anchorGeoZ > 2.0f, "Mavic battery anchor must be in rear bay (z > 2.0), got " + anchorGeoZ);
		assertTrue(anchorGeoY < 2.2f, "Mavic battery anchor must not sit atop RTK dome (y < 2.2), got " + anchorGeoY);
		assertEquals(0.0f, batAnchor.normal().x, 1e-4f);
		assertEquals(0.0f, batAnchor.normal().y, 1e-4f);
		assertEquals(1.0f, batAnchor.normal().z, 1e-4f);

		// Workbench hides native 'battery' bone when uninstalled and shows it when installed.
		assertTrue(
			UavWorkbenchPipRenderer.computeHiddenBones(UavAssetRegistry.ID_MAVIC_3T, geo, false, false).contains("battery"),
			"Uninstalled Mavic battery must hide the native 'battery' bone"
		);
		assertFalse(
			UavWorkbenchPipRenderer.computeHiddenBones(UavAssetRegistry.ID_MAVIC_3T, geo, true, false).contains("battery"),
			"Installed Mavic battery must render the native 'battery' bone"
		);

		// World renderer hides 'battery' only when grounded with 0 remaining fuel.
		assertTrue(
			UavWorldRenderer.computeHiddenBones(
				UavAssetRegistry.ID_MAVIC_3T, geo, 0, UavFlightPhase.GROUNDED_IDLE, 0.0f
			).contains("battery"),
			"Grounded Mavic with 0 battery must hide its rear battery bone"
		);
		assertFalse(
			UavWorldRenderer.computeHiddenBones(
				UavAssetRegistry.ID_MAVIC_3T, geo, 0, UavFlightPhase.GROUNDED_IDLE, 120.0f
			).contains("battery"),
			"Grounded Mavic with charge must show its rear battery bone"
		);
		assertFalse(
			UavWorldRenderer.computeHiddenBones(
				UavAssetRegistry.ID_MAVIC_3T, geo, 0, UavFlightPhase.MANUAL_HOVER_RECON, 0.0f
			).contains("battery"),
			"Hovering Mavic must not hide its rear battery bone"
		);

		// Picking up uav_battery from Mavic tray auto-rotates to show the rear bay (NOT upside-down!).
		WorkbenchController mavicCtrl = new WorkbenchController(
			UavAssetRegistry.ID_MAVIC_3T,
			new UavAssetRegistry(),
			OrdnanceAssetRegistry.shared(),
			(id, def) -> EquipmentAssetRegistry.ID_UAV_BATTERY.equals(id) ? 1 : 0,
			() -> false,
			msg -> {},
			null,
			() -> {}
		);
		mavicCtrl.resize(640, 360);
		for (int i = 0; i < 20; i++) {
			mavicCtrl.step(0.02f, 320.0, 180.0);
		}
		assertFalse(mavicCtrl.isSlotAccessible(SlotId.BATTERY), "Mavic rear bay faces away at default front-3/4 view");
		TraySlotEntry batCard = findCard(mavicCtrl, EquipmentAssetRegistry.ID_UAV_BATTERY);
		assertTrue(mavicCtrl.onMouseClicked(0, batCard.cardX() + 10.0, batCard.cardY() + 10.0, false));
		for (int i = 0; i < 25; i++) {
			mavicCtrl.step(0.02f, 320.0, 180.0);
		}
		assertTrue(mavicCtrl.isSlotAccessible(SlotId.BATTERY), "Auto-rotate must expose Mavic rear battery bay");
		assertTrue(Math.abs(mavicCtrl.pitchDeg()) < 45.0f, "Mavic rear bay auto-rotate must not flip upside-down, pitch=" + mavicCtrl.pitchDeg());
		assertTrue(Math.abs(mavicCtrl.yawDeg()) > 110.0f, "Mavic rear bay auto-rotate must yaw to rear view, yaw=" + mavicCtrl.yawDeg());
	}

	@Test
	void workbenchRotatesDroneOnLmbAndNotRmb() {
		WorkbenchController ctrl = new WorkbenchController(
			UavAssetRegistry.ID_FPV_QUAD_10,
			UavAssetRegistry.shared(),
			OrdnanceAssetRegistry.shared(),
			(id, def) -> EquipmentAssetRegistry.ID_UAV_BATTERY.equals(id) ? 1 : 0,
			() -> false,
			msg -> {},
			null,
			() -> {}
		);
		ctrl.resize(640, 360);
		for (int i = 0; i < 20; i++) {
			ctrl.step(0.02f, 320.0, 180.0);
		}

		// 1) LMB drag left of tray orbits userYawDeg & userPitchDeg smoothly, and releasing LMB does NOT close!
		ctrl.setRotation(0.0f, 12.0f);
		assertTrue(ctrl.onMouseClicked(0, 160.0, 180.0, false));
		assertTrue(ctrl.onMouseDragged(0, 220.0, 210.0, 60.0, 30.0));
		assertTrue(ctrl.onMouseReleased(0, 220.0, 210.0));
		assertTrue(ctrl.yawDeg() > 15.0f, "LMB drag right must orbit yaw positive, got " + ctrl.yawDeg());
		assertTrue(ctrl.pitchDeg() > 20.0f, "LMB drag down must orbit pitch positive, got " + ctrl.pitchDeg());
		assertFalse(ctrl.isClosing(), "LMB release on empty space must NOT close workbench");

		// 2) RMB drag left of tray must NOT orbit yaw or pitch!
		float yawBeforeRmb = ctrl.yawDeg();
		float pitchBeforeRmb = ctrl.pitchDeg();
		ctrl.onMouseClicked(1, 160.0, 180.0, false);
		ctrl.onMouseDragged(1, 240.0, 230.0, 80.0, 50.0);
		ctrl.onMouseReleased(1, 240.0, 230.0);
		assertEquals(yawBeforeRmb, ctrl.yawDeg(), 1e-4f, "RMB drag must NOT change yawDeg");
		assertEquals(pitchBeforeRmb, ctrl.pitchDeg(), 1e-4f, "RMB drag must NOT change pitchDeg");

		// 3) Double-click LMB left of tray resets orbit & zoom.
		ctrl.onMouseScrolled(3.0);
		assertTrue(ctrl.zoom() > 1.05f);
		assertTrue(ctrl.onMouseClicked(0, 120.0, 180.0, true));
		assertEquals(1.0f, ctrl.zoom(), 1e-4f, "Double-click LMB must reset zoom");
		assertEquals(-28.0f, ctrl.yawDeg(), 1e-4f, "Double-click LMB must reset yawDeg");
		assertEquals(24.0f, ctrl.pitchDeg(), 1e-4f, "Double-click LMB must reset pitchDeg");

		// 4) LMB click on tray card starts module pull-out without orbiting.
		float yawBeforeCard = ctrl.yawDeg();
		float pitchBeforeCard = ctrl.pitchDeg();
		TraySlotEntry batCard = findCard(ctrl, EquipmentAssetRegistry.ID_UAV_BATTERY);
		assertTrue(ctrl.onMouseClicked(0, batCard.cardX() + 10.0, batCard.cardY() + 10.0, false));
		assertTrue(ctrl.isDraggingModule(), "LMB click on tray card must start module pull-out");
		ctrl.onMouseDragged(0, batCard.cardX() - 40.0, batCard.cardY() + 20.0, -50.0, 10.0);
		assertEquals(yawBeforeCard, ctrl.yawDeg(), 1e-4f, "Dragging module from tray must NOT orbit yaw");
		assertEquals(pitchBeforeCard, ctrl.pitchDeg(), 1e-4f, "Dragging module from tray must NOT orbit pitch");
	}

	@Test
	void twoHandedHeldDronesAndControllersProjectVisibleHandsInViewport() {
		assertEquals(11, EquipmentAssetRegistry.TWO_HANDED_ITEM_IDS.size(),
			"Expected all 11 two-handed items including shahed_136 and lancet_3");
		assertTrue(EquipmentAssetRegistry.TWO_HANDED_ITEM_IDS.contains(EquipmentAssetRegistry.ID_SHAHED_136));
		assertTrue(EquipmentAssetRegistry.TWO_HANDED_ITEM_IDS.contains(EquipmentAssetRegistry.ID_LANCET_3));

		float fovDeg = 70.0f;
		float aspect = 16.0f / 9.0f;
		for (String itemId : EquipmentAssetRegistry.TWO_HANDED_ITEM_IDS) {
			float[] leftNdc = EquipmentWorldRenderer.computeTwoHandedWristNdc(itemId, false, fovDeg, aspect);
			float[] rightNdc = EquipmentWorldRenderer.computeTwoHandedWristNdc(itemId, true, fovDeg, aspect);
			assertNotNull(leftNdc, "Missing left wrist NDC for " + itemId);
			assertNotNull(rightNdc, "Missing right wrist NDC for " + itemId);
			assertTrue(
				leftNdc[1] >= -0.95f && leftNdc[1] <= 0.15f && Math.abs(leftNdc[0]) <= 0.95f,
				itemId + " left hand off-screen: ndc=(" + leftNdc[0] + ", " + leftNdc[1] + ")"
			);
			assertTrue(
				rightNdc[1] >= -0.95f && rightNdc[1] <= 0.15f && Math.abs(rightNdc[0]) <= 0.95f,
				itemId + " right hand off-screen: ndc=(" + rightNdc[0] + ", " + rightNdc[1] + ")"
			);
			assertTrue(
				leftNdc[0] < rightNdc[0],
				itemId + " left hand must project left of right hand: leftX=" + leftNdc[0] + " rightX=" + rightNdc[0]
			);
		}
	}

	private static TraySlotEntry findCard(WorkbenchController ctrl, String itemId) {
		return ctrl.trayEntries().stream()
			.filter(e -> itemId.equals(e.itemId()))
			.findFirst()
			.orElseThrow();
	}
}

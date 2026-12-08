package com.sector0.client.uav;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.map.ArtilleryStrategicCamera;
import com.sector0.client.map.SatelliteTileCache;
import com.sector0.client.protocol.Sector0Codec;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.UavCameraSwitch;
import com.sector0.client.protocol.Sector0Messages.UavCommand;
import com.sector0.client.protocol.Sector0Messages.UavEquipmentAction;
import com.sector0.client.protocol.Sector0Messages.UavFlightPhase;
import com.sector0.client.protocol.Sector0Messages.UavLaunchOrder;
import com.sector0.client.protocol.Sector0Messages.UavLauncherInteract;
import com.sector0.client.protocol.Sector0Messages.UavLauncherState;
import com.sector0.client.protocol.Sector0Messages.UavSpawn;
import com.sector0.client.protocol.Sector0Messages.UavStateBatch;
import com.sector0.client.protocol.Sector0Messages.UavStateEntry;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.UavClientEntity;
import com.sector0.client.state.ClientWorldState.UavLauncherClientState;
import com.sector0.client.uav.UavLauncherControlScreen.LauncherDeckController;
import com.sector0.client.uav.UavLookTargetResolver.AimedLauncherTarget;
import com.sector0.client.uav.UavLookTargetResolver.AimedUavTarget;
import com.sector0.client.uav.UavMissionScreen.BannerRect;
import com.sector0.client.uav.UavMissionScreen.MissionController;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Optional;
import java.util.Set;
import org.junit.jupiter.api.Test;

final class UavLauncherRaycastAndUiTest {

	@Test
	void launcherRaycastOnlyMatchesWhenLookingDirectlyAtLauncher() {
		ClientWorldState world = new ClientWorldState();
		// Friendly Shahed launcher 3.0 m north (-Z), resting at y = 64.0, rotated sideways (yaw = PI/2)
		// so its width (1.5 m -> half-width 0.75 m) faces the player at z = -2.25 m.
		world.apply(new UavLauncherState(
			11, 1, UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL,
			new double[] {0.0, 64.0, -3.0}, (float) (Math.PI * 0.5),
			UavLauncherClientState.STATE_EMPTY, 0.0f, 0
		), 100L, 100_000_000L);

		double eyeX = 0.0;
		double eyeY = 65.2;
		double eyeZ = 0.0;

		// 1. Looking straight at launcher at 3.0 m -> returns AimedLauncherTarget with accurate 3D hit point.
		AimedLauncherTarget hit = UavLookTargetResolver.raycastLookTargetLauncher(
			world.uavLaunchers(), eyeX, eyeY, eyeZ,
			0.0, 0.0, -1.0,
			UavLookTargetResolver.LAUNCHER_LOOK_MAX_RANGE_M,
			Double.POSITIVE_INFINITY
		);
		assertNotNull(hit, "looking straight at launcher at 3.0 m must hit");
		assertEquals(11, hit.launcher().launcherId());
		assertEquals(2.25, hit.distM(), 0.05, "hit distance should match front face of sideways Shahed OBB");
		assertEquals(0.0, hit.hitX(), 1e-4);
		assertEquals(65.2, hit.hitY(), 1e-4);
		assertEquals(-2.25, hit.hitZ(), 0.05);

		// 2. Looking 45 deg away at 3.0 m -> must return null.
		double invSqrt2 = 1.0 / Math.sqrt(2.0);
		assertNull(
			UavLookTargetResolver.raycastLookTargetLauncher(
				world.uavLaunchers(), eyeX, eyeY, eyeZ,
				invSqrt2, 0.0, -invSqrt2,
				UavLookTargetResolver.LAUNCHER_LOOK_MAX_RANGE_M,
				Double.POSITIVE_INFINITY
			),
			"looking 45 deg away must not match launcher"
		);

		// 3. Closer block wall (blockOcclusionDistM = 1.5) occludes launcher at 3.0 m -> must return null.
		assertNull(
			UavLookTargetResolver.raycastLookTargetLauncher(
				world.uavLaunchers(), eyeX, eyeY, eyeZ,
				0.0, 0.0, -1.0,
				UavLookTargetResolver.LAUNCHER_LOOK_MAX_RANGE_M,
				1.5
			),
			"closer block wall at 1.5 m must occlude launcher at 3.0 m"
		);

		// 4. Facing opposite direction (+Z) at 2.0 m distance -> must return null.
		ClientWorldState closeWorld = new ClientWorldState();
		closeWorld.apply(new UavLauncherState(
			12, 1, UavAssetRegistry.ID_LANCET_3_CATAPULT,
			new double[] {0.0, 64.0, -2.0}, 0.0f,
			UavLauncherClientState.STATE_ARMED, 0.0f, 0
		), 100L, 100_000_000L);
		assertNull(
			UavLookTargetResolver.raycastLookTargetLauncher(
				closeWorld.uavLaunchers(), 0.0, 65.0, 0.0,
				0.0, 0.0, 1.0,
				UavLookTargetResolver.LAUNCHER_LOOK_MAX_RANGE_M,
				Double.POSITIVE_INFINITY
			),
			"facing opposite direction at 2.0 m must not match launcher"
		);

		// 5. Looking straight at close Lancet catapult hits cleanly, but despawned or enemy launchers are ignored.
		AimedLauncherTarget lancetHit = UavLookTargetResolver.raycastLookTargetLauncher(
			closeWorld.uavLaunchers(), 0.0, 65.0, 0.0,
			0.0, 0.0, -1.0,
			UavLookTargetResolver.LAUNCHER_LOOK_MAX_RANGE_M,
			Double.POSITIVE_INFINITY
		);
		assertNotNull(lancetHit);
		assertEquals(12, lancetHit.launcher().launcherId());

		closeWorld.apply(new UavLauncherState(
			13, 2, UavAssetRegistry.ID_LANCET_3_CATAPULT,
			new double[] {0.0, 64.0, -1.8}, 0.0f,
			UavLauncherClientState.STATE_ARMED, 0.0f, 0
		), 120L, 120_000_000L);
		closeWorld.apply(new UavLauncherState(
			12, 1, UavAssetRegistry.ID_LANCET_3_CATAPULT,
			new double[] {0.0, 64.0, -2.0}, 0.0f,
			UavLauncherClientState.STATE_DESPAWNED, 0.0f, 0
		), 130L, 130_000_000L);
		assertNull(
			UavLookTargetResolver.raycastLookTargetLauncher(
				closeWorld.uavLaunchers(), 0.0, 65.0, 0.0,
				0.0, 0.0, -1.0,
				UavLookTargetResolver.LAUNCHER_LOOK_MAX_RANGE_M,
				Double.POSITIVE_INFINITY
			),
			"despawned and enemy launchers must be ignored"
		);
	}

	@Test
	void recoverableUavRaycastRequiresLookAndClearLineOfSight() {
		ClientWorldState world = new ClientWorldState();
		world.apply(new UavSpawn(
			501, 0, 10, 1, UavAssetRegistry.ID_FPV_QUAD_10, "", 0,
			new double[] {0.0, 64.08, -3.5}, new float[] {0.0f, 0.0f, 0.0f},
			0.0f, 0.0f, 0.0f, 0, 0.0f, List.of(), new double[] {0.0, 64.0, -3.5}
		), 100L, 100_000_000L);
		world.apply(new UavStateBatch(1, List.of(new UavStateEntry(
			501, new double[] {0.0, 64.08, -3.5}, new float[] {0.0f, 0.0f, 0.0f},
			0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.4f, 0.0f,
			UavFlightPhase.GROUNDED_IDLE, 0, 180.0f, 0
		))), 110L, 110_000_000L);

		double eyeX = 0.0;
		double eyeY = 65.62;
		double eyeZ = 0.0;
		double dx = 0.0 - eyeX;
		double dy = 64.20 - eyeY;
		double dz = -3.5 - eyeZ;
		double len = Math.sqrt(dx * dx + dy * dy + dz * dz);

		// 1. Looking directly at grounded friendly FPV at 3.5 m -> returns AimedUavTarget.
		AimedUavTarget hit = UavLookTargetResolver.raycastLookTargetRecoverableUav(
			world.activeUavs(), eyeX, eyeY, eyeZ,
			dx / len, dy / len, dz / len,
			UavLookTargetResolver.RECOVERABLE_UAV_LOOK_MAX_RANGE_M,
			Double.POSITIVE_INFINITY
		);
		assertNotNull(hit, "looking straight at grounded friendly FPV at 3.5 m must hit");
		assertEquals(501, hit.uav().uavId());
		assertTrue(hit.distM() > 2.5 && hit.distM() < 4.0);

		// 2. Turning away -> returns null.
		assertNull(
			UavLookTargetResolver.raycastLookTargetRecoverableUav(
				world.activeUavs(), eyeX, eyeY, eyeZ,
				0.0, 0.0, 1.0,
				UavLookTargetResolver.RECOVERABLE_UAV_LOOK_MAX_RANGE_M,
				Double.POSITIVE_INFINITY
			),
			"turning away from grounded FPV must return null"
		);

		// 3. Blocked by wall at 1.5 m -> returns null.
		assertNull(
			UavLookTargetResolver.raycastLookTargetRecoverableUav(
				world.activeUavs(), eyeX, eyeY, eyeZ,
				dx / len, dy / len, dz / len,
				UavLookTargetResolver.RECOVERABLE_UAV_LOOK_MAX_RANGE_M,
				1.5
			),
			"wall closer than grounded FPV must occlude it"
		);

		// 4. Device connect resolver matches controller/goggles to FPV, mavic_rc to Mavic, tablet to Puma.
		world.apply(new UavSpawn(
			502, 0, 10, 1, UavAssetRegistry.ID_MAVIC_3T, "", 0,
			new double[] {5.0, 64.08, -3.5}, new float[] {0.0f, 0.0f, 0.0f},
			0.0f, 0.0f, 0.0f, 0, 0.0f, List.of(), new double[] {5.0, 64.0, -3.5}
		), 120L, 120_000_000L);
		world.apply(new UavSpawn(
			503, 0, 10, 1, UavAssetRegistry.ID_RQ20_PUMA, "", 0,
			new double[] {0.0, 140.0, -80.0}, new float[] {0.0f, 0.0f, -18.0f},
			0.0f, 0.0f, 0.0f, 1, 90.0f, List.of(), new double[] {0.0, 64.0, -120.0}
		), 120L, 120_000_000L);

		assertEquals(501, UavLookTargetResolver.resolveConnectableUavIdForDevice(
			world.activeUavs(), EquipmentAssetRegistry.ID_FPV_CONTROLLER, false, -1, null
		));
		assertEquals(501, UavLookTargetResolver.resolveConnectableUavIdForDevice(
			world.activeUavs(), null, true, -1, null
		));
		assertEquals(502, UavLookTargetResolver.resolveConnectableUavIdForDevice(
			world.activeUavs(), EquipmentAssetRegistry.ID_MAVIC_RC, false, -1, null
		));
		assertEquals(503, UavLookTargetResolver.resolveConnectableUavIdForDevice(
			world.activeUavs(), EquipmentAssetRegistry.ID_UAV_TABLET, false, -1, null
		));
	}

	@Test
	void launcherCanPackUpWhenEmptyOrArmedOnly() {
		ClientWorldState world = new ClientWorldState();
		Set<String> inv = new HashSet<>();
		List<ClientMessage> sent = new ArrayList<>();

		world.apply(new UavLauncherState(
			42, 1, UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL,
			new double[] {10.0, 64.0, 10.0}, 0.0f,
			UavLauncherClientState.STATE_EMPTY, 0.0f, 0
		), 100L, 100_000_000L);

		LauncherDeckController deck = new LauncherDeckController(
			42, world, sent::add, id -> {}, () -> {}, () -> false, inv::contains
		);

		// STATE_EMPTY (3): pack-up allowed; reload disabled when missing shahed_136 item & reserve == 0.
		assertTrue(UavLauncherControlScreen.canPackUp(world.uavLauncher(42).orElseThrow()));
		assertTrue(deck.canPackUp(), "STATE_EMPTY must allow pack-up");
		assertFalse(deck.canReload(), "empty launcher with 0 reserve and no shahed_136 item must disable reload");
		assertEquals("НЕТ БПЛА В ИНВЕНТАРЕ", deck.reloadStatusText());

		// Adding shahed_136 to player inventory enables reload with clear Russian label and sends interact=2.
		inv.add(EquipmentAssetRegistry.ID_SHAHED_136);
		assertTrue(deck.canReload(), "having shahed_136 in inventory must enable reload");
		assertEquals("ЗАГРУЗИТЬ SHAHED-136", deck.reloadStatusText());
		deck.requestReload();
		assertEquals(new UavLauncherInteract(42, 2, 0.0f), sent.getLast());

		// STATE_ARMED (0) even with reserveDrones == 0 -> pack-up allowed!
		world.apply(new UavLauncherState(
			42, 1, UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL,
			new double[] {10.0, 64.0, 10.0}, 0.0f,
			UavLauncherClientState.STATE_ARMED, 0.0f, 0
		), 200L, 200_000_000L);
		assertTrue(UavLauncherControlScreen.canPackUp(world.uavLauncher(42).orElseThrow()));
		assertTrue(deck.canPackUp(), "STATE_ARMED must allow pack-up regardless of reserveDrones");

		// STATE_FIRING (1), STATE_RELOADING (2), STATE_DESPAWNED (4) -> pack-up MUST be false.
		for (int blockedState : new int[] {
			UavLauncherClientState.STATE_FIRING,
			UavLauncherClientState.STATE_RELOADING,
			UavLauncherClientState.STATE_DESPAWNED
		}) {
			world.apply(new UavLauncherState(
				42, 1, UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL,
				new double[] {10.0, 64.0, 10.0}, 0.0f,
				blockedState, 0.5f, 0
			), 300L + blockedState, (300L + blockedState) * 1_000_000L);
			assertFalse(
				UavLauncherControlScreen.canPackUp(blockedState),
				"canPackUp(state) must be false for state=" + blockedState
			);
			assertFalse(
				UavLauncherControlScreen.canPackUp(world.uavLauncher(42).orElse(null)),
				"canPackUp(launcher) must be false for state=" + blockedState
			);
			assertFalse(deck.canPackUp(), "deck.canPackUp must be false for state=" + blockedState);
		}

		// Also verify Lancet-3 catapult reload status label & ground quad placement packet (action = 6).
		world.apply(new UavLauncherState(
			43, 1, UavAssetRegistry.ID_LANCET_3_CATAPULT,
			new double[] {14.0, 64.0, 10.0}, 0.0f,
			UavLauncherClientState.STATE_EMPTY, 0.0f, 0
		), 350L, 350_000_000L);
		Set<String> lancetInv = new HashSet<>();
		LauncherDeckController lancetDeck = new LauncherDeckController(
			43, world, sent::add, id -> {}, () -> {}, () -> false, lancetInv::contains
		);
		assertFalse(lancetDeck.canReload());
		assertEquals("НЕТ БПЛА В ИНВЕНТАРЕ", lancetDeck.reloadStatusText());
		lancetInv.add(EquipmentAssetRegistry.ID_LANCET_3);
		assertTrue(lancetDeck.canReload());
		assertEquals("ЗАГРУЗИТЬ LANCET-3", lancetDeck.reloadStatusText());

		UavEquipmentAction preppedPlace = UavLookTargetResolver.buildGroundQuadPlaceAction(
			EquipmentAssetRegistry.ID_FPV_QUAD_10,
			new double[] {0.0, 65.6, 0.0},
			new float[] {0.0f, 0.0f, -1.0f},
			true, EquipmentAssetRegistry.ID_PG7VL_WARHEAD, true, false
		);
		assertEquals(Sector0Flags.UAV_ACTION_PLACE_QUAD_GROUND, preppedPlace.action());
		assertEquals(EquipmentAssetRegistry.ID_FPV_QUAD_10, preppedPlace.droneId());
		assertTrue(preppedPlace.batteryInstalled());
		assertEquals(EquipmentAssetRegistry.ID_PG7VL_WARHEAD, preppedPlace.payloadId());
		assertTrue(preppedPlace.fiberSpool());

		UavEquipmentAction unpreppedPlace = UavLookTargetResolver.buildGroundQuadPlaceAction(
			EquipmentAssetRegistry.ID_MAVIC_3T,
			new double[] {0.0, 65.6, 0.0},
			new float[] {0.0f, 0.0f, -1.0f},
			false, EquipmentAssetRegistry.ID_VOG_17_DROP, true, true
		);
		assertEquals(Sector0Flags.UAV_ACTION_PLACE_QUAD_GROUND, unpreppedPlace.action());
		assertEquals(EquipmentAssetRegistry.ID_MAVIC_3T, unpreppedPlace.droneId());
		assertTrue(unpreppedPlace.batteryInstalled());
		assertEquals("", unpreppedPlace.payloadId());
		assertFalse(unpreppedPlace.fiberSpool());
	}

	@Test
	void uavMissionScreenAllowsRq20RouteWithoutGroundLauncher() throws Exception {
		UavMissionScreen.clearAllSavedPlans();
		ClientWorldState world = new ClientWorldState();
		assertTrue(world.uavLaunchers().isEmpty(), "test requires 0 deployed ground launchers");

		List<ClientMessage> sent = new ArrayList<>();
		SatelliteTileCache tileCache = new SatelliteTileCache();
		ArtilleryStrategicCamera stratCam = new ArtilleryStrategicCamera();
		boolean[] carriesPuma = {true};

		MissionController ctrl = new MissionController(
			world, tileCache, sent::add, stratCam,
			-1, UavMissionScreen.MODE_UAV_STRIKE,
			() -> carriesPuma[0]
		);
		ctrl.activateStrategicCamera(10.0, 64.0, 20.0);

		// With 0 launchers and carrying rq20_puma, synthetic hand-launch Puma source is selected automatically!
		assertTrue(ctrl.carriesRq20Puma());
		assertTrue(ctrl.isHandLaunchRq20Selected());
		assertEquals(UavMissionScreen.LAUNCHER_ID_HAND_RQ20, ctrl.selectedLauncherId());
		assertEquals(UavAssetRegistry.ID_RQ20_PUMA, ctrl.plan().uavSpecId());
		assertEquals(75.0f, ctrl.plan().defaultCruiseAltM(), 1e-4f);
		assertEquals(90.0f, ctrl.plan().orbitRadiusM(), 1e-4f);

		// Tune altitude (35..260 m) and orbit radius (50..220 m), place waypoints + orbit target.
		ctrl.plan().setDefaultCruiseAltM(35.0f);
		assertEquals(35.0f, ctrl.plan().defaultCruiseAltM(), 1e-4f);
		ctrl.plan().setDefaultCruiseAltM(85.0f);
		ctrl.plan().setOrbitRadiusM(45.0f);
		assertEquals(50.0f, ctrl.plan().orbitRadiusM(), 1e-4f);
		ctrl.plan().setOrbitRadiusM(110.0f);
		ctrl.plan().addWaypoint(100.0, -150.0);
		ctrl.plan().addWaypoint(220.0, -280.0);
		ctrl.plan().setTarget(300.0, 64.0, -340.0);

		assertTrue(ctrl.canExecutePrimaryAction());
		assertTrue(ctrl.executePrimaryAction());
		assertEquals(1, sent.size());
		UavLaunchOrder order = (UavLaunchOrder) sent.getFirst();
		assertEquals(0, order.launcherId());
		assertEquals(UavAssetRegistry.ID_RQ20_PUMA, order.uavSpecId());
		assertEquals(UavMissionScreen.TERMINAL_LOITER_ORBIT, order.terminalMode());
		assertEquals(85.0f, order.defaultCruiseAltM(), 1e-4f);
		assertEquals(45.0f, order.diveAngleDeg(), 1e-4f, "RQ-20 launch order must send valid codec diveAngleDeg=45");
		assertEquals(110.0f, order.orbitRadiusM(), 1e-4f);
		assertEquals(2, order.waypoints().size());
		assertArrayEquals(new double[] {300.0, 64.0, -340.0}, order.targetPos(), 1e-6);

		// Must roundtrip cleanly through Sector0Codec!
		byte[] wire = Sector0Codec.encodeClient(order);
		assertEquals(order, Sector0Codec.decodeClient(wire));

		// Also verify minimum tuned orbit (50 m) matches codec floor and roundtrips cleanly.
		ctrl.plan().setOrbitRadiusM(45.0f);
		UavLaunchOrder minOrbitOrder = ctrl.plan().buildLaunchOrder(0, 64.0);
		assertEquals(50.0f, minOrbitOrder.orbitRadiusM(), 1e-4f);
		assertEquals(minOrbitOrder, Sector0Codec.decodeClient(Sector0Codec.encodeClient(minOrbitOrder)));

		// Depleted-battery RQ-20 Puma must not report as ready to hand-launch from UavMissionScreen.
		Sector0ClientMod.setLocalPreppedDroneConfig(EquipmentAssetRegistry.ID_RQ20_PUMA, false, "", 0, false);
		try {
			assertFalse(UavMissionScreen.localPlayerCarriesRq20Puma());
		} finally {
			Sector0ClientMod.clearLocalPreppedDroneConfig();
		}

		// Spawn active friendly RQ-20 Puma and verify [КАМЕРА], [НОВАЯ ЦЕЛЬ], and [ВОЗВРАТ / RTH] commands.
		world.apply(new UavSpawn(
			77, 0, 10, 1, UavAssetRegistry.ID_RQ20_PUMA, "", 0,
			new double[] {120.0, 140.0, -200.0}, new float[] {0.0f, 0.0f, -18.0f},
			0.0f, 0.0f, 0.0f, UavMissionScreen.TERMINAL_LOITER_ORBIT, 90.0f,
			List.of(), new double[] {300.0, 64.0, -340.0}
		), 200L, 200_000_000L);
		assertTrue(ctrl.selectActiveUav(77));
		assertTrue(ctrl.canTakeControlOfActiveUav());
		assertTrue(ctrl.canSendRthCommand());

		sent.clear();
		assertTrue(ctrl.sendRthCommand());
		UavCommand rthCmd = (UavCommand) sent.getLast();
		assertEquals(77, rthCmd.uavId());
		assertEquals(Sector0Flags.UAV_CMD_RTH, rthCmd.action());
		assertEquals(Optional.empty(), rthCmd.newTargetPos());
		assertEquals(rthCmd, Sector0Codec.decodeClient(Sector0Codec.encodeClient(rthCmd)));

		ctrl.plan().setTarget(420.0, 64.0, -510.0);
		assertTrue(ctrl.sendRetargetCommand());
		UavCommand retargetCmd = (UavCommand) sent.getLast();
		assertEquals(77, retargetCmd.uavId());
		assertEquals(UavMissionScreen.UAV_CMD_RETARGET, retargetCmd.action());
		assertArrayEquals(new double[] {420.0, 64.0, -510.0}, retargetCmd.newTargetPos().orElseThrow(), 1e-6);

		assertTrue(ctrl.takeControlOfActiveUav());
		assertEquals(new UavCameraSwitch(UavCameraState.SWITCH_ENTER_FEED, 77), sent.getLast());
	}

	@Test
	void missionScreenWarningBannerDoesNotOverlapLeftSelectorColumn() {
		int leftChipsRight = UavMissionScreen.SELECTOR_CHIP_X + UavMissionScreen.SELECTOR_CHIP_MAX_W; // 154 px

		// Narrow GUI width = 420 px with wide warning banner -> strictly right of left chips & inside screen.
		BannerRect narrow = UavMissionScreen.computeWarningBannerRect(420, leftChipsRight, 280);
		assertTrue(
			narrow.x() >= leftChipsRight + UavMissionScreen.WARNING_BANNER_GAP_PX,
			"warning banner x=" + narrow.x() + " must clear left selector column right=" + leftChipsRight
		);
		assertTrue(narrow.x() + narrow.w() <= 420 - 8, "warning banner must stay within screen width");

		// Narrow GUI width = 480 px -> also zero overlap.
		BannerRect med = UavMissionScreen.computeWarningBannerRect(480, leftChipsRight, 260);
		assertTrue(med.x() >= leftChipsRight + UavMissionScreen.WARNING_BANNER_GAP_PX);
		assertTrue(med.x() + med.w() <= 480 - 8);

		// Wide GUI width = 960 px -> centered cleanly with generous clearance.
		BannerRect wide = UavMissionScreen.computeWarningBannerRect(960, leftChipsRight, 240);
		assertEquals((960 - 240) / 2, wide.x());
		assertEquals(240, wide.w());
	}

	@Test
	void launcherCenterRangeMatchesServer5mAndAutoCloseDoesNotFlashClose() {
		// Player feet at (0, 64.0, 0), eyes at (0, 65.62, 0), looking straight north (-Z).
		double feetX = 0.0, feetY = 64.0, feetZ = 0.0;
		double eyeX = 0.0, eyeY = 65.62, eyeZ = 0.0;

		// (a) Shahed launcher centered at z = -5.2 m (yaw = 0, halfLength = 1.6 m):
		// Front OBB face is at 3.6 m <= 4.5 m from eye, BUT center is 5.2 m > 5.0 m from player feet -> rejected!
		ClientWorldState farWorld = new ClientWorldState();
		farWorld.apply(new UavLauncherState(
			91, 1, UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL,
			new double[] {0.0, 64.0, -5.2}, 0.0f,
			UavLauncherClientState.STATE_EMPTY, 0.0f, 0
		), 100L, 100_000_000L);
		assertNull(
			UavLookTargetResolver.raycastLookTargetLauncher(
				farWorld.uavLaunchers(),
				eyeX, eyeY, eyeZ, 0.0, 0.0, -1.0,
				UavLookTargetResolver.LAUNCHER_LOOK_MAX_RANGE_M,
				Double.POSITIVE_INFINITY,
				feetX, feetY, feetZ,
				UavLookTargetResolver.LAUNCHER_SERVER_INTERACT_MAX_CENTER_M
			),
			"launcher whose center exceeds 5.0 m from player feet must be rejected even if rail end is within 4.5 m"
		);

		// (b) Same launcher centered at z = -4.9 m (strictly inside 4.95 m open cap & 5.0 m server interact radius):
		// Raycast hits AND UavLauncherControlScreen.isWithinAutoCloseRange stays true (zero tick-1 flash-close!).
		ClientWorldState okWorld = new ClientWorldState();
		okWorld.apply(new UavLauncherState(
			92, 1, UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL,
			new double[] {0.0, 64.0, -4.9}, 0.0f,
			UavLauncherClientState.STATE_ARMED, 0.0f, 0
		), 110L, 110_000_000L);
		AimedLauncherTarget validHit = UavLookTargetResolver.raycastLookTargetLauncher(
			okWorld.uavLaunchers(),
			eyeX, eyeY, eyeZ, 0.0, 0.0, -1.0,
			UavLookTargetResolver.LAUNCHER_LOOK_MAX_RANGE_M,
			Double.POSITIVE_INFINITY,
			feetX, feetY, feetZ,
			UavLookTargetResolver.LAUNCHER_SERVER_INTERACT_MAX_CENTER_M
		);
		assertNotNull(validHit, "launcher at 4.9 m feet-to-center distance must match look raycast");
		assertEquals(92, validHit.launcher().launcherId());
		assertTrue(
			UavLauncherControlScreen.isWithinAutoCloseRange(okWorld.uavLauncher(92).orElseThrow(), feetX, feetY, feetZ),
			"launcher deck must stay open at 4.9 m feet-to-center distance (no tick-1 flash-close)"
		);
		assertFalse(
			UavLauncherControlScreen.isWithinAutoCloseRange(okWorld.uavLauncher(92).orElseThrow(), feetX, feetY, 0.8),
			"launcher deck must auto-close once feet-to-center distance exceeds 5.5 m hysteresis"
		);

		// (c) Only server-recoverable quads (fpv_quad_10, mavic_3t) are recoverable — never rq20_puma.
		assertTrue(UavLookTargetResolver.isRecoverableSpec(UavAssetRegistry.ID_FPV_QUAD_10));
		assertTrue(UavLookTargetResolver.isRecoverableSpec(UavAssetRegistry.ID_MAVIC_3T));
		assertFalse(UavLookTargetResolver.isRecoverableSpec(UavAssetRegistry.ID_RQ20_PUMA));

		ClientWorldState pumaWorld = new ClientWorldState();
		pumaWorld.apply(new UavSpawn(
			601, 0, 10, 1, UavAssetRegistry.ID_RQ20_PUMA, "", 0,
			new double[] {0.0, 65.5, -3.0}, new float[] {0.0f, 0.0f, 0.0f},
			0.0f, 0.0f, 0.0f, 1, 90.0f, List.of(), new double[] {0.0, 64.0, -3.0}
		), 120L, 120_000_000L);
		assertNull(
			UavLookTargetResolver.raycastLookTargetRecoverableUav(
				pumaWorld.activeUavs(),
				eyeX, eyeY, eyeZ, 0.0, 0.0, -1.0,
				UavLookTargetResolver.RECOVERABLE_UAV_LOOK_MAX_RANGE_M,
				Double.POSITIVE_INFINITY
			),
			"rq20_puma must never match recoverable UAV raycast"
		);

		// (d) Closer grounded quad directly in front of a launcher has strictly smaller distM for tie-breaking.
		okWorld.apply(new UavSpawn(
			602, 0, 10, 1, UavAssetRegistry.ID_FPV_QUAD_10, "", 0,
			new double[] {0.0, 65.5, -2.0}, new float[] {0.0f, 0.0f, 0.0f},
			0.0f, 0.0f, 0.0f, 0, 0.0f, List.of(), new double[] {0.0, 64.0, -2.0}
		), 130L, 130_000_000L);
		AimedUavTarget frontQuad = UavLookTargetResolver.raycastLookTargetRecoverableUav(
			okWorld.activeUavs(),
			eyeX, eyeY, eyeZ, 0.0, 0.0, -1.0,
			UavLookTargetResolver.RECOVERABLE_UAV_LOOK_MAX_RANGE_M,
			Double.POSITIVE_INFINITY
		);
		assertNotNull(frontQuad);
		assertTrue(
			frontQuad.distM() < validHit.distM(),
			"grounded quad in front of launcher must resolve closer (" + frontQuad.distM() + " < " + validHit.distM() + ")"
		);
	}

	@Test
	void launcherClientStateExtrapolatesReloadProgressAndRemainingSecondsSmoothly() {
		ClientWorldState world = new ClientWorldState();
		long t0 = 1_000_000_000L;
		world.apply(new UavLauncherState(
			71, 1, UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL,
			new double[] {0.0, 64.0, -3.0}, 0.0f,
			UavLauncherClientState.STATE_RELOADING, 0.25f, 1
		), 1000L, t0);

		UavLauncherClientState launcher = world.uavLauncher(71).orElseThrow();
		assertEquals(0.25f, launcher.reloadProgress(), 1e-4f);
		assertEquals(0.25f, launcher.lastSyncProgress(), 1e-4f);

		// Step smoothly over 1.2 s (24 ticks @ 0.05 s) on 6.0 s Shahed reload -> +0.20 progress => ~0.45.
		for (int i = 0; i < 24; i++) {
			world.tick(0.05f);
		}
		assertEquals(0.45f, launcher.reloadProgress(), 0.015f,
			"reloadProgress should extrapolate smoothly between server ticks");
		float remS = launcher.estimatedRemainingSeconds(6.0f);
		assertEquals(3.3f, remS, 0.15f, "remaining seconds should match (1 - 0.45) * 6.0s");

		String formatted = launcher.formatReloadProgressText(6.0f);
		assertTrue(formatted.contains("45%") && formatted.contains("3.3") && formatted.contains("с"),
			"formatted reload status must include live % and remaining seconds, got: " + formatted);

		// LauncherDeckController reloadStatusText() must surface live % and seconds during STATE_RELOADING.
		LauncherDeckController deck = new LauncherDeckController(
			71, world, msg -> {}, id -> {}, () -> {}, () -> false
		);
		String deckText = deck.reloadStatusText();
		assertTrue(deckText.startsWith("ЗАРЯЖАНИЕ ") && deckText.contains("%") && deckText.contains("с"),
			"deck reloadStatusText must include live % and seconds, got: " + deckText);

		// Delayed server sync arriving slightly behind client-extrapolated progress (~0.45) must stay monotonic.
		float progressBeforeDelayedSync = launcher.reloadProgress();
		long tDelayed = t0 + 1_200_000_000L;
		world.apply(new UavLauncherState(
			71, 1, UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL,
			new double[] {0.0, 64.0, -3.0}, 0.0f,
			UavLauncherClientState.STATE_RELOADING, 0.42f, 1
		), 2200L, tDelayed);
		assertTrue(
			launcher.reloadProgress() >= progressBeforeDelayedSync - 1e-6f,
			"delayed server sync behind extrapolated progress must not jump reloadProgress backward: "
				+ launcher.reloadProgress() + " < " + progressBeforeDelayedSync
		);
		assertEquals(0.42f, launcher.lastSyncProgress(), 1e-4f);

		// Alternating packet arrival jitter (0.10 s compressed, then 0.30 s delayed for 0.0333 progress steps on 6 s reload)
		// must smooth estimatedDurationS via EMA rather than oscillating wildly between 3.0 s and 9.0 s.
		float durBeforeJitter = launcher.estimatedDurationS();
		long tJitter1 = tDelayed + 100_000_000L;
		world.apply(new UavLauncherState(
			71, 1, UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL,
			new double[] {0.0, 64.0, -3.0}, 0.0f,
			UavLauncherClientState.STATE_RELOADING, 0.4533f, 1
		), 2300L, tJitter1);
		float durAfterFastPacket = launcher.estimatedDurationS();
		assertTrue(
			durAfterFastPacket > 5.0f && durAfterFastPacket < durBeforeJitter,
			"EMA should damp compressed-packet jitter smoothly without collapsing to 3.0 s, got " + durAfterFastPacket
		);
		long tJitter2 = tJitter1 + 300_000_000L;
		world.apply(new UavLauncherState(
			71, 1, UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL,
			new double[] {0.0, 64.0, -3.0}, 0.0f,
			UavLauncherClientState.STATE_RELOADING, 0.4866f, 1
		), 2600L, tJitter2);
		float durAfterSlowPacket = launcher.estimatedDurationS();
		assertTrue(
			durAfterSlowPacket > 5.5f && durAfterSlowPacket < 7.0f,
			"EMA should damp delayed-packet jitter smoothly without spiking to 9.0 s, got " + durAfterSlowPacket
		);
		assertTrue(
			Math.abs(durAfterSlowPacket - durAfterFastPacket) < 1.5f,
			"ETA duration must remain smooth under jitter (delta=" + Math.abs(durAfterSlowPacket - durAfterFastPacket) + ")"
		);

		// Sync at 1.0 (or completing extrapolation) formats cleanly as 100% with zero remaining seconds.
		world.apply(new UavLauncherState(
			71, 1, UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL,
			new double[] {0.0, 64.0, -3.0}, 0.0f,
			UavLauncherClientState.STATE_RELOADING, 1.0f, 1
		), 3600L, tJitter2 + 1_000_000_000L);
		assertEquals(0.0f, launcher.estimatedRemainingSeconds(6.0f), 1e-4f);
		assertEquals("100%", launcher.formatReloadProgressText(6.0f));

		// Starting a fresh reload cycle (incoming + 0.05 < lastSyncProgress) resets progress cleanly.
		world.apply(new UavLauncherState(
			71, 1, UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL,
			new double[] {0.0, 64.0, -3.0}, 0.0f,
			UavLauncherClientState.STATE_RELOADING, 0.05f, 0
		), 4000L, tJitter2 + 1_400_000_000L);
		assertEquals(0.05f, launcher.reloadProgress(), 1e-4f);
		assertEquals(UavLauncherClientState.DEFAULT_SHAHED_RELOAD_DURATION_S, launcher.estimatedDurationS(), 1e-4f);
	}
}

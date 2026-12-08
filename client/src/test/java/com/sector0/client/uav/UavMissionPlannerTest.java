package com.sector0.client.uav;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.mojang.blaze3d.platform.InputConstants;
import com.sector0.client.map.ArtilleryMapScreen;
import com.sector0.client.map.ArtilleryStrategicCamera;
import com.sector0.client.map.ArtilleryStrategicCamera.CameraPose;
import com.sector0.client.map.ArtilleryWorldOverlayRenderer;
import com.sector0.client.map.ArtilleryWorldOverlayRenderer.UavOverlayPlan;
import com.sector0.client.map.SatelliteTileCache;
import com.sector0.client.protocol.Sector0Codec;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.MapBlip;
import com.sector0.client.protocol.Sector0Messages.TacticalMapSnapshot;
import com.sector0.client.protocol.Sector0Messages.UavCameraSwitch;
import com.sector0.client.protocol.Sector0Messages.UavCommand;
import com.sector0.client.protocol.Sector0Messages.UavLaunchOrder;
import com.sector0.client.protocol.Sector0Messages.UavLauncherState;
import com.sector0.client.protocol.Sector0Messages.UavSpawn;
import com.sector0.client.protocol.Sector0Messages.UavWaypointEntry;
import com.sector0.client.radio.RadioClientState;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.UavLauncherClientState;
import com.sector0.client.uav.UavMissionScreen.MissionController;
import com.sector0.client.uav.UavMissionScreen.SharpTurnWarning;
import com.sector0.client.uav.UavMissionScreen.UavMissionPlan;
import java.util.ArrayList;
import java.util.List;
import java.util.Optional;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.junit.jupiter.api.Test;

class UavMissionPlannerTest {

	@Test
	void enforcesWaypointCapsPerAirframeAndIndividualOrGlobalAltitudes() {
		// 1. Shahed-136: max 8 waypoints, cruiseAlt 40..160 m, orbit R = 120 m.
		UavMissionPlan shahed = new UavMissionPlan(UavAssetRegistry.ID_SHAHED_136);
		for (int i = 0; i < 8; i++) {
			assertTrue(shahed.addWaypoint(100.0 + i * 80.0, -200.0 - i * 40.0), "WP" + (i + 1) + " allowed");
		}
		assertEquals(8, shahed.waypointCount());
		assertFalse(shahed.addWaypoint(900.0, -600.0), "9th WP must be rejected for Shahed-136");
		assertEquals(8, shahed.waypointCount());

		shahed.setDefaultCruiseAltM(10.0f);
		assertEquals(40.0f, shahed.defaultCruiseAltM(), 1e-4f);
		shahed.setDefaultCruiseAltM(250.0f);
		assertEquals(160.0f, shahed.defaultCruiseAltM(), 1e-4f);
		assertTrue(shahed.setWaypointAltitude(2, 135.0f));
		assertEquals(135.0f, shahed.waypoints().get(2).cruiseAltM(), 1e-4f);
		assertTrue(shahed.removeWaypoint(2));
		assertEquals(7, shahed.waypointCount());

		// 2. Lancet-3: max 4 waypoints, cruiseAlt 80..160 m, orbit R = 95 m.
		UavMissionPlan lancet = new UavMissionPlan(UavAssetRegistry.ID_LANCET_3);
		for (int i = 0; i < 4; i++) {
			assertTrue(lancet.addWaypoint(40.0 + i * 50.0, -150.0 - i * 30.0));
		}
		assertEquals(4, lancet.waypointCount());
		assertFalse(lancet.addWaypoint(300.0, -300.0), "5th WP must be rejected for Lancet-3");
		lancet.setDefaultCruiseAltM(50.0f);
		assertEquals(80.0f, lancet.defaultCruiseAltM(), 1e-4f);
		assertEquals(95.0f, lancet.orbitRadiusM(), 1e-4f);

		// 3. RQ-20 Puma: max 8 waypoints, cruiseAlt 35..260 m (default 75 m), orbit R = 50..220 m (default 90 m).
		UavMissionPlan puma = new UavMissionPlan(UavAssetRegistry.ID_RQ20_PUMA);
		for (int i = 0; i < 8; i++) {
			assertTrue(puma.addWaypoint(-50.0 * i, -120.0 * (i + 1)));
		}
		assertFalse(puma.addWaypoint(-500.0, -1000.0), "9th WP must be rejected for RQ-20 Puma");
		assertEquals(75.0f, puma.defaultCruiseAltM(), 1e-4f);
		puma.setDefaultCruiseAltM(10.0f);
		assertEquals(35.0f, puma.defaultCruiseAltM(), 1e-4f);
		puma.setDefaultCruiseAltM(320.0f);
		assertEquals(260.0f, puma.defaultCruiseAltM(), 1e-4f);
		assertEquals(90.0f, puma.orbitRadiusM(), 1e-4f);
		puma.setOrbitRadiusM(20.0f);
		assertEquals(50.0f, puma.orbitRadiusM(), 1e-4f);
		puma.setOrbitRadiusM(260.0f);
		assertEquals(220.0f, puma.orbitRadiusM(), 1e-4f);
	}

	@Test
	void detectsSharpHairpinTurnsUnder45DegreesAndAllowsGentleTurns() {
		// Gentle ~90 degree turn: (0,0) -> (0,-200) -> (200,-200) -> (200,-400) has zero warnings.
		UavMissionPlan gentle = new UavMissionPlan(UavAssetRegistry.ID_SHAHED_136);
		gentle.addWaypoint(0.0, -200.0);
		gentle.addWaypoint(200.0, -200.0);
		gentle.setTarget(200.0, -60.0, -400.0);
		assertTrue(gentle.detectSharpTurns(new double[] {0.0, -60.0, 0.0}).isEmpty());

		// Acute hairpin turn at WP2: (0,0) -> (0,-300) -> (35,-20) has interior angle ~6.6 deg (< 45 deg).
		UavMissionPlan hairpin = new UavMissionPlan(UavAssetRegistry.ID_SHAHED_136);
		hairpin.addWaypoint(0.0, -150.0);
		hairpin.addWaypoint(0.0, -300.0);
		hairpin.setTarget(35.0, -60.0, -20.0);
		List<SharpTurnWarning> warnings = hairpin.detectSharpTurns(new double[] {0.0, -60.0, 0.0});
		assertEquals(1, warnings.size());
		assertEquals(1, warnings.getFirst().waypointIndex());
		assertTrue(warnings.getFirst().interiorAngleDeg() < 45.0f);
	}

	@Test
	void buildsAndRoundtripsUavLaunchOrderForDirectDiveAndLoiterOrbitAndPersistsPerLauncher() throws Exception {
		UavMissionScreen.clearAllSavedPlans();

		ClientWorldState world = new ClientWorldState();
		world.apply(new UavLauncherState(
			17, 1, UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL, new double[] {10.0, -60.0, 20.0}, 0.0f,
			UavLauncherClientState.STATE_ARMED, 1.0f, 2
		), 100L);

		SatelliteTileCache tileCache = new SatelliteTileCache();
		List<ClientMessage> sent = new ArrayList<>();
		ArtilleryStrategicCamera stratCam = new ArtilleryStrategicCamera();
		MissionController controller = new MissionController(
			world, tileCache, sent::add, stratCam, 17, UavMissionScreen.MODE_UAV_STRIKE
		);
		controller.activateStrategicCamera(10.0, -60.0, 20.0);

		// Add 2 waypoints + TGT (via Shift+LMB), adjust base altitude via E (+10 m), adjust WP1 alt via Alt+scroll.
		assertTrue(controller.onWorldMouseClicked(0, 400.0, 240.0, new double[] {10.0, -60.0, -220.0}, false));
		assertTrue(controller.onWorldMouseClicked(0, 460.0, 200.0, new double[] {160.0, -60.0, -360.0}, false));
		assertTrue(controller.onWorldMouseClicked(0, 520.0, 160.0, new double[] {220.0, -60.0, -580.0}, true));
		assertTrue(controller.onKeyPressed(InputConstants.KEY_E)); // 70 -> 80 m
		assertTrue(controller.onMouseScrolled(1.0, true, false)); // selected WP2: 70 -> 80 m

		// 1. DirectDive (default terminalMode == 0) -> Space launches UavLaunchOrder.
		assertEquals(UavMissionScreen.TERMINAL_DIRECT_DIVE, controller.plan().terminalMode());
		assertTrue(controller.onKeyPressed(InputConstants.KEY_SPACE));
		assertEquals(1, sent.size());
		UavLaunchOrder directOrder = (UavLaunchOrder) sent.getFirst();
		assertEquals(17, directOrder.launcherId());
		assertEquals(UavAssetRegistry.ID_SHAHED_136, directOrder.uavSpecId());
		assertEquals(UavMissionScreen.TERMINAL_DIRECT_DIVE, directOrder.terminalMode());
		assertEquals(80.0f, directOrder.defaultCruiseAltM(), 1e-4f);
		assertEquals(2, directOrder.waypoints().size());
		assertEquals(70.0f, directOrder.waypoints().get(0).cruiseAltM(), 1e-4f);
		assertEquals(80.0f, directOrder.waypoints().get(1).cruiseAltM(), 1e-4f);
		assertArrayEquals(new double[] {220.0, -60.0, -580.0}, directOrder.targetPos(), 1e-6);
		assertEquals(directOrder, Sector0Codec.decodeClient(Sector0Codec.encodeClient(directOrder)));

		// 2. Toggle to LoiterOrbit (Tab) -> Space sends LoiterOrbit order with R = 120 m, and persists plan for Task 12.
		assertTrue(controller.onKeyPressed(InputConstants.KEY_TAB));
		assertEquals(UavMissionScreen.TERMINAL_LOITER_ORBIT, controller.plan().terminalMode());
		assertTrue(controller.onKeyPressed(InputConstants.KEY_SPACE));
		UavLaunchOrder loiterOrder = (UavLaunchOrder) sent.getLast();
		assertEquals(UavMissionScreen.TERMINAL_LOITER_ORBIT, loiterOrder.terminalMode());
		assertEquals(120.0f, loiterOrder.orbitRadiusM(), 1e-4f);
		assertEquals(loiterOrder, Sector0Codec.decodeClient(Sector0Codec.encodeClient(loiterOrder)));

		controller.deactivateStrategicCamera();
		UavMissionPlan persisted = UavMissionScreen.savedPlanForLauncher(17);
		assertNotNull(persisted, "saved plan for launcher #17 must persist across screen close for Task 12");
		assertEquals(2, persisted.waypointCount());
		assertEquals(UavMissionScreen.TERMINAL_LOITER_ORBIT, persisted.terminalMode());
		assertEquals(80.0f, persisted.defaultCruiseAltM(), 1e-4f);

		UavMissionScreen.clearAllSavedPlans();
		assertNull(UavMissionScreen.savedPlanForLauncher(17));
	}

	@Test
	void overlayRendererLatchesMatricesAndBuildsUavAndEwOverlaysWithEmptyLocalSeat() {
		ClientWorldState world = new ClientWorldState();
		assertTrue(world.localSeat().isEmpty(), "on-foot UavMissionScreen runs with localSeat().isEmpty()");

		// Active friendly UAV + spotted enemy UAV + unspotted enemy UAV (must hide!) + friendly & enemy EW jammers.
		world.apply(new UavSpawn(
			51, 17, 101, 1, UavAssetRegistry.ID_RQ20_PUMA, "", 0,
			new double[] {80.0, 105.0, -240.0}, new float[] {0, 0, -18.0f},
			0.0f, 0.0f, 0.0f, UavMissionScreen.TERMINAL_LOITER_ORBIT, 170.0f,
			List.of(new UavWaypointEntry(80.0, -200.0, 165.0f)),
			new double[] {100.0, -60.0, -400.0}
		), 100L, 100_000_000L);
		world.apply(new UavSpawn(
			52, 0, 202, 2, UavAssetRegistry.ID_SHAHED_136, "", 0,
			new double[] {-220.0, 40.0, -500.0}, new float[] {0, 0, 40.0f},
			0.0f, 0.0f, 0.0f, 0, 120.0f,
			List.of(), new double[] {0.0, -60.0, 0.0}
		), 100L, 100_000_000L);

		world.apply(new TacticalMapSnapshot(
			10,
			List.of(
				new MapBlip(2_000_051, 1, ArtilleryMapScreen.UNIT_KIND_RECON_UAV, new double[] {80.0, 105.0, -240.0}, 0.0f, 0.0f),
				new MapBlip(2_000_052, 2, ArtilleryMapScreen.UNIT_KIND_LOITERING_UAV, new double[] {-220.0, 40.0, -500.0}, 0.0f, 8.0f),
				new MapBlip(3_000_010, 2, ArtilleryMapScreen.UNIT_KIND_EW_JAMMER, new double[] {-90.0, -60.0, -320.0}, 0.0f, 6.0f)
			),
			List.of()
		), 150L);

		List<EwJammerEntry> jammers = List.of(
			new EwJammerEntry(
				101, 1, 1, RadioClientState.PLACEMENT_GROUND_DEPLOYED, true, RadioClientState.JAM_MODE_UAV_ONLY,
				88_000, 0, new double[] {20.0, -60.0, -80.0}, 0.0f, 0, "", new float[3], new float[] {0, 1, 0},
				55.0f, 1.0f, 1.0f, false
			),
			new EwJammerEntry(
				102, 2, 2, RadioClientState.PLACEMENT_VEHICLE_MOUNTED, true, RadioClientState.JAM_MODE_UAV_ONLY,
				88_000, 0, new double[] {-90.0, -60.0, -320.0}, 0.0f, 99, "", new float[3], new float[] {0, 1, 0},
				65.0f, 1.0f, 1.0f, false
			)
		);

		ArtilleryStrategicCamera stratCam = new ArtilleryStrategicCamera();
		stratCam.activateForUav(17, 10.0, -60.0, 20.0);
		CameraPose pose = stratCam.computeCameraPose(10.0, 20.0, 10.0, 20.0, 12, 320.0);
		Matrix4f viewRotProj = buildReverseZViewRotProj(pose.yawDeg(), pose.pitchDeg(), 960, 540);
		assertTrue(
			ArtilleryWorldOverlayRenderer.latchMatrices(stratCam, pose.x(), pose.y(), pose.z(), viewRotProj, 960, 540),
			"latchMatrices must succeed even when localSeat().isEmpty()"
		);
		assertTrue(stratCam.hasValidMatrices());

		SatelliteTileCache tileCache = new SatelliteTileCache();
		MissionController controller = new MissionController(
			world, tileCache, ignored -> {}, stratCam, -1, UavMissionScreen.MODE_RECON_ORBIT
		);
		controller.plan().addWaypoint(0.0, -250.0);
		controller.plan().addWaypoint(0.0, -380.0);
		controller.plan().setTarget(25.0, -60.0, -140.0); // sharp hairpin < 45 deg at WP2!
		controller.syncStrategicOverlay();

		UavOverlayPlan overlay = ArtilleryWorldOverlayRenderer.buildUavOverlayPlan(
			stratCam, null, world, jammers, tileCache, 100_000_000L
		);
		assertTrue(overlay.skyRouteSegments() >= 2, "must emit elevated sky route segments");
		assertTrue(overlay.verticalBeacons() >= 3, "must emit vertical anchor beacons down to ground");
		assertTrue(overlay.orbitRings() >= 1, "must emit 3D orbit ring (170 m for Puma)");
		assertEquals(1, overlay.sharpTurnMarkers(), "must highlight sharp < 45 deg hairpin turn");
		assertEquals(1, overlay.ewDomeRings(), "only friendly active EW jammer dome renders (enemy unspotted dome hidden)");
		assertEquals(3, overlay.uavBlipMarkers(), "friendly + spotted UAV/EW blips from TacticalMapSnapshot");

		// Also verify ArtilleryMapScreen tactical unit kind constants & Russian labels.
		assertEquals("БПЛА-Р", ArtilleryMapScreen.unitKindLabel(ArtilleryMapScreen.UNIT_KIND_RECON_UAV));
		assertEquals("БПЛА-У", ArtilleryMapScreen.unitKindLabel(ArtilleryMapScreen.UNIT_KIND_LOITERING_UAV));
		assertEquals("РЭБ", ArtilleryMapScreen.unitKindLabel(ArtilleryMapScreen.UNIT_KIND_EW_JAMMER));

		// Also verify active UAV command dispatch (DiveNow & Take Control).
		List<ClientMessage> cmdSent = new ArrayList<>();
		MissionController cmdCtrl = new MissionController(
			world, tileCache, cmdSent::add, stratCam, -1, UavMissionScreen.MODE_RECON_ORBIT
		);
		cmdCtrl.selectActiveUav(51);
		assertTrue(cmdCtrl.takeControlOfActiveUav());
		assertEquals(new UavCameraSwitch(UavCameraState.SWITCH_ENTER_FEED, 51), cmdSent.getLast());
		assertFalse(stratCam.isActive(), "taking control must deactivate strategic camera");

		// Loitering Lancet DiveNow command.
		world.apply(new UavSpawn(
			53, 18, 101, 1, UavAssetRegistry.ID_LANCET_3, "lancet_3_kz6", 0,
			new double[] {40.0, 50.0, -200.0}, new float[] {0, 0, -27.0f},
			0.0f, 0.0f, 0.0f, UavMissionScreen.TERMINAL_LOITER_ORBIT, 95.0f,
			List.of(), new double[] {60.0, -60.0, -350.0}
		), 200L, 200_000_000L);
		MissionController strikeCtrl = new MissionController(
			world, tileCache, cmdSent::add, stratCam, -1, UavMissionScreen.MODE_UAV_STRIKE
		);
		strikeCtrl.selectActiveUav(53);
		strikeCtrl.plan().setTarget(75.0, -60.0, -365.0);
		assertTrue(strikeCtrl.onKeyPressed(InputConstants.KEY_SPACE));
		UavCommand diveCmd = (UavCommand) cmdSent.getLast();
		assertEquals(53, diveCmd.uavId());
		assertEquals(UavMissionScreen.UAV_CMD_DIVE_NOW, diveCmd.action());
		assertArrayEquals(new double[] {75.0, -60.0, -365.0}, diveCmd.newTargetPos().orElseThrow(), 1e-6);

		// Puma retarget via Space in RECON_ORBIT sends UAV_CMD_RETARGET.
		cmdCtrl.plan().setTarget(120.0, -60.0, -450.0);
		assertTrue(cmdCtrl.onKeyPressed(InputConstants.KEY_SPACE));
		UavCommand retargetCmd = (UavCommand) cmdSent.getLast();
		assertEquals(51, retargetCmd.uavId());
		assertEquals(UavMissionScreen.UAV_CMD_RETARGET, retargetCmd.action());
		assertArrayEquals(new double[] {120.0, -60.0, -450.0}, retargetCmd.newTargetPos().orElseThrow(), 1e-6);
	}

	@Test
	void supports3dMarkerDraggingRmbDeleteVsYawDragAndLancetCatapultProfile() {
		UavMissionScreen.clearAllSavedPlans();

		ClientWorldState world = new ClientWorldState();
		world.apply(new UavLauncherState(
			29, 1, UavAssetRegistry.ID_LANCET_3_CATAPULT, new double[] {0.0, -60.0, 0.0}, 0.0f,
			UavLauncherClientState.STATE_ARMED, 1.0f, 3
		), 100L);

		SatelliteTileCache tileCache = new SatelliteTileCache();
		ArtilleryStrategicCamera stratCam = new ArtilleryStrategicCamera();
		MissionController controller = new MissionController(
			world, tileCache, ignored -> {}, stratCam, 29, UavMissionScreen.MODE_UAV_STRIKE
		);
		assertEquals(UavAssetRegistry.ID_LANCET_3, controller.plan().uavSpecId());
		assertEquals(4, controller.plan().profile().maxWaypoints());
		assertEquals(95.0f, controller.plan().orbitRadiusM(), 1e-4f);

		controller.activateStrategicCamera(0.0, -60.0, 0.0);
		CameraPose pose = stratCam.computeCameraPose(0.0, 0.0, 0.0, 0.0, 12, 320.0);
		Matrix4f viewRotProj = buildReverseZViewRotProj(pose.yawDeg(), pose.pitchDeg(), 960, 540);
		assertTrue(ArtilleryWorldOverlayRenderer.latchMatrices(stratCam, pose.x(), pose.y(), pose.z(), viewRotProj, 960, 540));

		// Place WP1 & TGT directly on focus ground.
		assertTrue(controller.onWorldMouseClicked(0, 480.0, 270.0, new double[] {0.0, -60.0, -80.0}, false));
		assertTrue(controller.onWorldMouseClicked(0, 500.0, 240.0, new double[] {60.0, -60.0, -140.0}, true));

		// Drag WP1 using its projected ground coordinates in 3D view.
		float[] wp1Screen = stratCam.projectWorldToGui(0.0, -60.0, -80.0);
		assertNotNull(wp1Screen);
		assertTrue(controller.onWorldMouseClicked(0, wp1Screen[0], wp1Screen[1], new double[] {0.0, -60.0, -80.0}, false));
		assertTrue(controller.isDraggingMarker());
		assertTrue(controller.onWorldMouseDragged(0, wp1Screen[0] + 15.0, wp1Screen[1], 15.0, 0.0, new double[] {42.0, -60.0, -92.0}, false, 540));
		assertTrue(controller.onWorldMouseReleased(0, wp1Screen[0] + 15.0, wp1Screen[1]));
		assertFalse(controller.isDraggingMarker());
		assertEquals(42.0, controller.plan().waypoints().getFirst().x(), 1e-6);
		assertEquals(-92.0, controller.plan().waypoints().getFirst().z(), 1e-6);

		// RMB drag rotates strategic camera yaw WITHOUT deleting WP1.
		float yawBefore = stratCam.strategicYawDeg();
		float[] movedWp1 = stratCam.projectWorldToGui(42.0, -60.0, -92.0);
		assertNotNull(movedWp1);
		assertTrue(controller.onWorldMouseClicked(1, movedWp1[0], movedWp1[1], null, false));
		assertTrue(controller.onWorldMouseDragged(1, movedWp1[0] + 50.0, movedWp1[1], 50.0, 0.0, null, false, 540));
		assertTrue(controller.onWorldMouseReleased(1, movedWp1[0] + 50.0, movedWp1[1]));
		assertEquals(1, controller.plan().waypointCount());
		assertTrue(Math.abs(stratCam.strategicYawDeg() - yawBefore) > 1.0f);

		// Clean RMB click right on WP1 deletes it.
		assertTrue(controller.onWorldMouseClicked(1, movedWp1[0], movedWp1[1], null, false));
		assertTrue(controller.onWorldMouseReleased(1, movedWp1[0], movedWp1[1]));
		assertEquals(0, controller.plan().waypointCount());

		// Switching mode to RECON_ORBIT keeps launcher #29 saved state untouched when returning.
		controller.toggleMode();
		assertEquals(UavMissionScreen.MODE_RECON_ORBIT, controller.mode());
		assertEquals(UavAssetRegistry.ID_RQ20_PUMA, controller.plan().uavSpecId());
		controller.toggleMode();
		assertEquals(UavMissionScreen.MODE_UAV_STRIKE, controller.mode());
		assertEquals(UavAssetRegistry.ID_LANCET_3, controller.plan().uavSpecId());

		UavMissionScreen.clearAllSavedPlans();
	}

	@Test
	void modeSwitchingIsolatesLauncherAndReconActiveUavWithoutCrossLeak() {
		UavMissionScreen.clearAllSavedPlans();

		ClientWorldState world = new ClientWorldState();
		world.apply(new UavLauncherState(
			17, 1, UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL, new double[] {10.0, -60.0, 20.0}, 0.0f,
			UavLauncherClientState.STATE_ARMED, 1.0f, 2
		), 100L);
		world.apply(new UavSpawn(
			51, 0, 101, 1, UavAssetRegistry.ID_RQ20_PUMA, "", 0,
			new double[] {180.0, 105.0, -240.0}, new float[] {0.0f, 0.0f, -18.0f},
			0.0f, 0.0f, 0.0f, UavMissionScreen.TERMINAL_LOITER_ORBIT, 170.0f,
			List.of(), new double[] {220.0, -60.0, -400.0}
		), 100L, 100_000_000L);

		List<ClientMessage> sent = new ArrayList<>();
		SatelliteTileCache tileCache = new SatelliteTileCache();
		ArtilleryStrategicCamera stratCam = new ArtilleryStrategicCamera();
		MissionController controller = new MissionController(
			world, tileCache, sent::add, stratCam, 17, UavMissionScreen.MODE_UAV_STRIKE
		);
		controller.activateStrategicCamera(0.0, -60.0, 0.0);

		// Initially in UAV_STRIKE: launcher #17 selected, no active UAV leaked, origin matches launcher #17.
		assertEquals(17, controller.selectedLauncherId());
		assertEquals(-1, controller.selectedActiveUavId());
		assertArrayEquals(new double[] {10.0, -60.0, 20.0}, controller.currentOriginPos(), 1e-6);
		assertFalse(controller.canTakeControlOfActiveUav());
		controller.plan().addWaypoint(90.0, -250.0);
		controller.plan().setTarget(150.0, -60.0, -350.0);
		controller.syncStrategicOverlay();

		// Switch to RECON_ORBIT: launcher MUST clear to -1, Puma #51 selected, Space sends RETARGET (NOT UavLaunchOrder).
		controller.toggleMode();
		assertEquals(UavMissionScreen.MODE_RECON_ORBIT, controller.mode());
		assertEquals(-1, controller.selectedLauncherId());
		assertEquals(51, controller.selectedActiveUavId());
		assertTrue(controller.canTakeControlOfActiveUav());
		assertNull(controller.activeArmedLauncher());
		double[] reconOrigin = controller.currentOriginPos();
		assertEquals(180.0, reconOrigin[0], 1e-4);
		assertEquals(-240.0, reconOrigin[2], 1e-4);

		controller.plan().setTarget(260.0, -60.0, -480.0);
		assertTrue(controller.executePrimaryAction());
		assertEquals(new UavCommand(51, UavMissionScreen.UAV_CMD_RETARGET, Optional.of(new double[] {260.0, -60.0, -480.0})), sent.getLast());

		// Switch back to UAV_STRIKE: launcher #17 restored, active UAV cleared to -1, Space sends UavLaunchOrder(17).
		controller.toggleMode();
		assertEquals(UavMissionScreen.MODE_UAV_STRIKE, controller.mode());
		assertEquals(17, controller.selectedLauncherId());
		assertEquals(-1, controller.selectedActiveUavId());
		assertFalse(controller.canTakeControlOfActiveUav());
		assertArrayEquals(new double[] {10.0, -60.0, 20.0}, controller.currentOriginPos(), 1e-6);
		assertTrue(controller.executePrimaryAction());
		assertTrue(sent.getLast() instanceof UavLaunchOrder);
		assertEquals(17, ((UavLaunchOrder) sent.getLast()).launcherId());

		// With NO launchers at all, switching RECON_ORBIT -> UAV_STRIKE must NOT retain rq20_puma #51!
		ClientWorldState reconOnlyWorld = new ClientWorldState();
		reconOnlyWorld.apply(new UavSpawn(
			51, 0, 101, 1, UavAssetRegistry.ID_RQ20_PUMA, "", 0,
			new double[] {180.0, 105.0, -240.0}, new float[] {0.0f, 0.0f, -18.0f},
			0.0f, 0.0f, 0.0f, UavMissionScreen.TERMINAL_LOITER_ORBIT, 170.0f,
			List.of(), new double[] {220.0, -60.0, -400.0}
		), 100L, 100_000_000L);
		List<ClientMessage> noLeakSent = new ArrayList<>();
		MissionController reconOnlyCtrl = new MissionController(
			reconOnlyWorld, tileCache, noLeakSent::add, new ArtilleryStrategicCamera(), -1, UavMissionScreen.MODE_RECON_ORBIT
		);
		assertEquals(51, reconOnlyCtrl.selectedActiveUavId());
		reconOnlyCtrl.toggleMode();
		assertEquals(UavMissionScreen.MODE_UAV_STRIKE, reconOnlyCtrl.mode());
		assertEquals(-1, reconOnlyCtrl.selectedLauncherId());
		assertEquals(-1, reconOnlyCtrl.selectedActiveUavId());
		assertNull(reconOnlyCtrl.activeSelectedUav());
		assertFalse(reconOnlyCtrl.executePrimaryAction());
		assertTrue(noLeakSent.isEmpty(), "Puma must never receive UAV_CMD_DIVE_NOW when toggling into UAV_STRIKE");

		UavMissionScreen.clearAllSavedPlans();
	}

	@Test
	void quadrotorsNeverSelectedMisclassifiedAsShahedOrCommandedToDive() {
		assertTrue(UavMissionScreen.isStrategicMissionUavSpec(UavAssetRegistry.ID_SHAHED_136));
		assertTrue(UavMissionScreen.isStrategicMissionUavSpec(UavAssetRegistry.ID_LANCET_3));
		assertTrue(UavMissionScreen.isStrategicMissionUavSpec(UavAssetRegistry.ID_RQ20_PUMA));
		assertFalse(UavMissionScreen.isStrategicMissionUavSpec(UavAssetRegistry.ID_FPV_QUAD_10));
		assertFalse(UavMissionScreen.isStrategicMissionUavSpec(UavAssetRegistry.ID_MAVIC_3T));

		ClientWorldState world = new ClientWorldState();
		world.apply(new UavSpawn(
			81, 0, 101, 1, UavAssetRegistry.ID_FPV_QUAD_10, "pg7vl_fpv", 0,
			new double[] {20.0, -45.0, -60.0}, new float[] {0.0f, 0.0f, -12.0f},
			0.0f, 0.0f, 0.0f, 0, 0.0f, List.of(), new double[] {0.0, -60.0, 0.0}
		), 100L, 100_000_000L);
		world.apply(new UavSpawn(
			82, 0, 101, 1, UavAssetRegistry.ID_MAVIC_3T, "vog_17_drop", 0,
			new double[] {-30.0, -30.0, -90.0}, new float[] {0.0f, 0.0f, -8.0f},
			0.0f, 0.0f, 0.0f, 0, 0.0f, List.of(), new double[] {0.0, -60.0, 0.0}
		), 100L, 100_000_000L);

		List<ClientMessage> sent = new ArrayList<>();
		MissionController strikeCtrl = new MissionController(
			world, new SatelliteTileCache(), sent::add, new ArtilleryStrategicCamera(),
			-1, UavMissionScreen.MODE_UAV_STRIKE
		);
		assertEquals(-1, strikeCtrl.selectedActiveUavId());
		assertTrue(strikeCtrl.modeSelectableActiveUavs().isEmpty());
		assertTrue(strikeCtrl.strategicWorldUavs().isEmpty());
		assertFalse(strikeCtrl.selectActiveUav(81));
		assertFalse(strikeCtrl.selectActiveUav(82));
		assertFalse(strikeCtrl.onKeyPressed(InputConstants.KEY_SPACE));
		assertTrue(sent.isEmpty(), "fpv_quad_10 and mavic_3t must never receive UAV_CMD_DIVE_NOW");

		// Even in RECON_ORBIT, quadrotors are never auto-selected or shown.
		MissionController reconCtrl = new MissionController(
			world, new SatelliteTileCache(), sent::add, new ArtilleryStrategicCamera(),
			-1, UavMissionScreen.MODE_RECON_ORBIT
		);
		assertEquals(-1, reconCtrl.selectedActiveUavId());
		assertTrue(reconCtrl.modeSelectableActiveUavs().isEmpty());

		// Labels for quadrotors must return null (never fallback to "Shahed-136").
		for (ClientWorldState.UavClientEntity uav : world.activeUavs()) {
			String lbl = UavMissionScreen.strategicChipLabel(uav);
			assertNull(lbl);
		}

		// Add Lancet-3 (#84) and RQ-20 Puma (#85) and verify strict mode + strategic filtering.
		world.apply(new UavSpawn(
			84, 29, 101, 1, UavAssetRegistry.ID_LANCET_3, "lancet_3_kz6", 0,
			new double[] {50.0, 45.0, -210.0}, new float[] {0.0f, 0.0f, -28.0f},
			0.0f, 0.0f, 0.0f, UavMissionScreen.TERMINAL_LOITER_ORBIT, 95.0f,
			List.of(), new double[] {90.0, -60.0, -350.0}
		), 150L, 150_000_000L);
		world.apply(new UavSpawn(
			85, 0, 101, 1, UavAssetRegistry.ID_RQ20_PUMA, "", 0,
			new double[] {120.0, 110.0, -300.0}, new float[] {0.0f, 0.0f, -18.0f},
			0.0f, 0.0f, 0.0f, UavMissionScreen.TERMINAL_LOITER_ORBIT, 170.0f,
			List.of(), new double[] {160.0, -60.0, -420.0}
		), 150L, 150_000_000L);

		assertEquals(List.of(84), strikeCtrl.modeSelectableActiveUavs().stream().map(u -> u.uavId()).toList());
		assertEquals(List.of(85), reconCtrl.modeSelectableActiveUavs().stream().map(u -> u.uavId()).toList());
		assertEquals(List.of(84, 85), strikeCtrl.strategicWorldUavs().stream().map(u -> u.uavId()).toList());
		assertEquals("Lancet-3 #84", UavMissionScreen.strategicChipLabel(world.activeUav(84).orElseThrow()));
		assertEquals("RQ-20 Puma #85", UavMissionScreen.strategicChipLabel(world.activeUav(85).orElseThrow()));
	}

	@Test
	void overlayRendererIncludesSpottedGroundVehiclesIn3dOverlayPlan() {
		ClientWorldState world = new ClientWorldState();
		world.apply(new TacticalMapSnapshot(
			20,
			List.of(
				new MapBlip(101, 2, ArtilleryMapScreen.UNIT_KIND_MBT, new double[] {30.0, 65.2, -120.0}, 0.0f, 5.5f),
				new MapBlip(102, 2, ArtilleryMapScreen.UNIT_KIND_SPG, new double[] {-40.0, 65.2, -150.0}, 0.0f, 4.0f),
				new MapBlip(103, 1, ArtilleryMapScreen.UNIT_KIND_MBT, new double[] {0.0, 65.2, -20.0}, 0.0f, 0.0f),
				new MapBlip(2_000_051, 1, ArtilleryMapScreen.UNIT_KIND_RECON_UAV, new double[] {10.0, 140.0, -100.0}, 0.0f, 0.0f)
			),
			List.of()
		), 150L);

		ArtilleryStrategicCamera stratCam = new ArtilleryStrategicCamera();
		stratCam.activateForUav(1, 0.0, 64.0, 0.0);
		SatelliteTileCache tileCache = new SatelliteTileCache();

		UavOverlayPlan plan = ArtilleryWorldOverlayRenderer.buildUavOverlayPlan(
			stratCam, null, world, List.of(), tileCache, 150_000_000L
		);
		// Must include the 2 spotted ground targets (101, 102) + 1 friendly recon UAV (2_000_051), excluding unspotted ally 103.
		assertEquals(3, plan.uavBlipMarkers(), "UavOverlayPlan must include spotted ground vehicles (0..3, remainingS > 0) alongside UAV blips");

		List<ArtilleryWorldOverlayRenderer.UavBlipMarker> groundTargets =
			ArtilleryWorldOverlayRenderer.collectSpottedGroundTargetBlips(null, world, tileCache);
		assertEquals(2, groundTargets.size(), "in-world spotted ground target helper must return only actively spotted ground targets");
		assertTrue(groundTargets.stream().anyMatch(b -> b.blipId() == 101 && b.unitKind() == ArtilleryMapScreen.UNIT_KIND_MBT));
		assertTrue(groundTargets.stream().anyMatch(b -> b.blipId() == 102 && b.unitKind() == ArtilleryMapScreen.UNIT_KIND_SPG));
	}

	@Test
	void rq20PumaPlainLmbPlacesOrbitCenterDirectlyAndSimplifiesBottomControls() {
		UavMissionScreen.clearAllSavedPlans();
		ClientWorldState world = new ClientWorldState();
		List<ClientMessage> sent = new ArrayList<>();
		SatelliteTileCache tileCache = new SatelliteTileCache();
		ArtilleryStrategicCamera stratCam = new ArtilleryStrategicCamera();

		// 1) Pre-launch hand-carried RQ-20 Puma: plain LMB directly sets & moves orbit center (targetPos), 0 waypoints.
		MissionController ctrl = new MissionController(
			world, tileCache, sent::add, stratCam,
			-1, UavMissionScreen.MODE_RECON_ORBIT,
			() -> true
		);
		ctrl.activateStrategicCamera(0.0, 64.0, 0.0);
		assertTrue(ctrl.isRq20PumaSelected());
		assertTrue(ctrl.isHandLaunchRq20Selected());
		assertFalse(ctrl.isActiveRq20PumaSelected());

		// Plain LMB click places orbit center directly without needing Shift or tgt_pin.
		assertTrue(ctrl.onWorldMouseClicked(0, 480.0, 270.0, new double[] {120.0, 64.0, -240.0}, false));
		assertEquals(0, ctrl.plan().waypointCount(), "plain LMB on RQ-20 map must set orbit center directly, not add waypoint");
		assertArrayEquals(new double[] {120.0, 64.0, -240.0}, ctrl.plan().targetPos(), 1e-6);
		assertTrue(ctrl.canExecutePrimaryAction());

		// Second plain LMB moves the orbit center directly.
		assertTrue(ctrl.onWorldMouseClicked(0, 520.0, 250.0, new double[] {180.0, 64.0, -310.0}, false));
		assertEquals(0, ctrl.plan().waypointCount());
		assertArrayEquals(new double[] {180.0, 64.0, -310.0}, ctrl.plan().targetPos(), 1e-6);

		// Optional Shift+LMB still allows adding a transit dogleg waypoint before orbit center.
		assertTrue(ctrl.onWorldMouseClicked(0, 440.0, 290.0, new double[] {70.0, 64.0, -140.0}, true));
		assertEquals(1, ctrl.plan().waypointCount());
		assertArrayEquals(new double[] {180.0, 64.0, -310.0}, ctrl.plan().targetPos(), 1e-6);

		// Pre-launch RQ-20 bottom bar (without launcher): strictly [alt_down, alt_up, orbit_r, exec, clear].
		List<UavMissionScreen.BottomButtonSpec> preLaunchNoDeck =
			UavMissionScreen.buildBottomControlButtonSpecs(ctrl, -1);
		assertEquals(
			List.of("alt_down", "alt_up", "orbit_r", "exec", "clear"),
			preLaunchNoDeck.stream().map(UavMissionScreen.BottomButtonSpec::id).toList()
		);
		assertEquals(
			"[Space] ЗАПУСТИТЬ RQ-20",
			preLaunchNoDeck.stream().filter(b -> "exec".equals(b.id())).findFirst().orElseThrow().label()
		);
		assertEquals(
			"ЛКМ по карте — центр разведки · ПКМ — вращение · Колесо — масштаб",
			UavMissionScreen.resolveBottomHint(ctrl)
		);

		// Pre-launch RQ-20 bottom bar opened from launcher (initialLauncherId > 0): prepends deck button only.
		List<UavMissionScreen.BottomButtonSpec> preLaunchWithDeck =
			UavMissionScreen.buildBottomControlButtonSpecs(ctrl, 17);
		assertEquals(
			List.of("deck", "alt_down", "alt_up", "orbit_r", "exec", "clear"),
			preLaunchWithDeck.stream().map(UavMissionScreen.BottomButtonSpec::id).toList()
		);

		// 2) Active in-flight RQ-20 Puma: strictly 3 buttons [take_cam, exec("ПЕРЕНЕСТИ ОРБИТУ"), rth].
		world.apply(new UavSpawn(
			77, 0, 10, 1, UavAssetRegistry.ID_RQ20_PUMA, "", 0,
			new double[] {120.0, 140.0, -200.0}, new float[] {0.0f, 0.0f, -18.0f},
			0.0f, 0.0f, 0.0f, UavMissionScreen.TERMINAL_LOITER_ORBIT, 90.0f,
			List.of(), new double[] {180.0, 64.0, -310.0}
		), 200L, 200_000_000L);
		assertTrue(ctrl.selectActiveUav(77));
		assertTrue(ctrl.isRq20PumaSelected());
		assertTrue(ctrl.isActiveRq20PumaSelected());

		List<UavMissionScreen.BottomButtonSpec> inFlightBtns =
			UavMissionScreen.buildBottomControlButtonSpecs(ctrl, 17);
		assertEquals(
			List.of("take_cam", "exec", "rth"),
			inFlightBtns.stream().map(UavMissionScreen.BottomButtonSpec::id).toList()
		);
		assertEquals("[КАМЕРА (I)]", inFlightBtns.get(0).label());
		assertEquals("[ПЕРЕНЕСТИ ОРБИТУ]", inFlightBtns.get(1).label());
		assertEquals("[ДОМОЙ / RTH]", inFlightBtns.get(2).label());

		// Plain LMB on in-flight Puma moves orbit center directly and exec sends UAV_CMD_RETARGET.
		assertTrue(ctrl.onWorldMouseClicked(0, 500.0, 260.0, new double[] {260.0, 64.0, -420.0}, false));
		assertArrayEquals(new double[] {260.0, 64.0, -420.0}, ctrl.plan().targetPos(), 1e-6);
		assertTrue(ctrl.executePrimaryAction());
		assertEquals(
			new UavCommand(77, UavMissionScreen.UAV_CMD_RETARGET, Optional.of(new double[] {260.0, 64.0, -420.0})),
			sent.getLast()
		);

		// 3) Regression check: Shahed-136 / Lancet-3 strike UI retains mode, terminal, tgt_pin, and plain LMB waypoints.
		world.apply(new UavLauncherState(
			17, 1, UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL, new double[] {10.0, 64.0, 20.0}, 0.0f,
			UavLauncherClientState.STATE_ARMED, 1.0f, 2
		), 250L);
		assertTrue(ctrl.selectLauncher(17));
		assertFalse(ctrl.isRq20PumaSelected());
		assertTrue(ctrl.onWorldMouseClicked(0, 460.0, 220.0, new double[] {90.0, 64.0, -180.0}, false));
		assertEquals(1, ctrl.plan().waypointCount(), "Shahed-136 plain LMB must still place waypoints");
		assertNull(ctrl.plan().targetPos());
		List<String> strikeBtnIds = UavMissionScreen.buildBottomControlButtonSpecs(ctrl, 17).stream()
			.map(UavMissionScreen.BottomButtonSpec::id)
			.toList();
		assertTrue(strikeBtnIds.contains("mode"));
		assertTrue(strikeBtnIds.contains("terminal"));
		assertTrue(strikeBtnIds.contains("tgt_pin"));
		assertTrue(strikeBtnIds.contains("exec"));
		assertTrue(strikeBtnIds.contains("clear"));

		UavMissionScreen.clearAllSavedPlans();
	}

	private static Matrix4f buildReverseZViewRotProj(float yawDeg, float pitchDeg, int w, int h) {
		Quaternionf q = new Quaternionf().rotationYXZ(
			(float) Math.PI - (float) Math.toRadians(yawDeg),
			-(float) Math.toRadians(pitchDeg),
			0.0f
		);
		Matrix4f viewRot = new Matrix4f().rotation(q.conjugate(new Quaternionf()));
		float f = (float) (1.0 / Math.tan(Math.toRadians(ArtilleryStrategicCamera.STRATEGIC_FOV_DEG) * 0.5));
		float zNear = 0.05f;
		float zFar = 2048.0f;
		Matrix4f proj = new Matrix4f().zero();
		proj.m00(f / ((float) w / (float) h));
		proj.m11(f);
		proj.m22(zNear / (zFar - zNear));
		proj.m23(-1.0f);
		proj.m32((zFar * zNear) / (zFar - zNear));
		return new Matrix4f(proj).mul(viewRot);
	}
}

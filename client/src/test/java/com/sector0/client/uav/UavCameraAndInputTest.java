package com.sector0.client.uav;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.mojang.blaze3d.platform.InputConstants;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.input.CameraShakeController;
import com.sector0.client.input.CameraShakeController.ShakeOffset;
import com.sector0.client.input.Sector0Keybinds;
import com.sector0.client.map.ArtilleryStrategicCamera;
import com.sector0.client.map.SatelliteTileCache;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.DetailedZoneEntry;
import com.sector0.client.protocol.Sector0Messages.FpvLinkTelemetry;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.protocol.Sector0Messages.WeaponModsWire;
import com.sector0.client.protocol.Sector0Messages.ThrowGrenade;
import com.sector0.client.protocol.Sector0Messages.UavDespawn;
import com.sector0.client.protocol.Sector0Messages.UavEquipmentAction;
import com.sector0.client.protocol.Sector0Messages.UavFlightPhase;
import com.sector0.client.protocol.Sector0Messages.UavLaunchOrder;
import com.sector0.client.protocol.Sector0Messages.UavSpawn;
import com.sector0.client.protocol.Sector0Messages.UavStateBatch;
import com.sector0.client.protocol.Sector0Messages.UavStateEntry;
import com.sector0.client.protocol.Sector0Messages.ZoneHealthEntry;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.EquipmentWorldRenderer.GrenadeHandPose;
import com.sector0.client.radio.RadioInteractionResolver;
import com.sector0.client.render.InterpolationMath;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.UavClientEntity;
import com.sector0.client.state.VehicleClientEntity;
import com.sector0.client.uav.UavCameraState.CameraFeedMode;
import com.sector0.client.uav.UavCameraState.CameraPose;
import com.sector0.client.uav.UavCameraState.PilotControlAxes;
import com.sector0.client.uav.UavMissionScreen.MissionController;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;

class UavCameraAndInputTest {
	private static final int LOCAL_PLAYER_ID = 101;

	private static UavSpawn spawnUav(int id, String specId, double x, double y, double z, float yawRad, float pitchRad, float rollRad, int flags) {
		return new UavSpawn(
			id,
			0,
			LOCAL_PLAYER_ID,
			1,
			specId,
			"",
			flags,
			new double[] {x, y, z},
			new float[] {0.0f, 0.0f, 0.0f},
			yawRad,
			pitchRad,
			rollRad,
			0,
			170.0f,
			List.of(),
			new double[] {0.0, y, -200.0}
		);
	}

	private static FpvLinkTelemetry telemetryFor(int uavId, int signalMode) {
		return new FpvLinkTelemetry(
			uavId,
			signalMode,
			1.0f,
			0.0f,
			false,
			0.0f,
			1800.0f,
			0.0f,
			0.92f,
			45.0f,
			0.0f,
			0,
			new double[] {0.0, 0.0, 0.0},
			1,
			""
		);
	}

	@Test
	void computesExactFovZoomDivisorsAcrossAllFourCameraFeeds() {
		// FPV wide lens fixed at 110.0 deg.
		assertEquals(110.0f, UavCameraState.fovFor(CameraFeedMode.FPV_CAM, 0), 1e-4f);
		assertEquals(110.0f, UavCameraState.fovFor(CameraFeedMode.FPV_CAM, 3), 1e-4f);

		// Lancet-3 nose seeker: 62 deg / [1, 2, 4].
		assertEquals(62.0f, UavCameraState.fovFor(CameraFeedMode.LANCET_NOSE, 0), 1e-4f);
		assertEquals(31.0f, UavCameraState.fovFor(CameraFeedMode.LANCET_NOSE, 1), 1e-4f);
		assertEquals(15.5f, UavCameraState.fovFor(CameraFeedMode.LANCET_NOSE, 2), 1e-4f);

		// RQ-20 Puma gimbal: 62 deg / [1, 4, 8, 16].
		assertEquals(62.0f, UavCameraState.fovFor(CameraFeedMode.PUMA_GIMBAL, 0), 1e-4f);
		assertEquals(15.5f, UavCameraState.fovFor(CameraFeedMode.PUMA_GIMBAL, 1), 1e-4f);
		assertEquals(7.75f, UavCameraState.fovFor(CameraFeedMode.PUMA_GIMBAL, 2), 1e-4f);
		assertEquals(62.0f / 16.0f, UavCameraState.fovFor(CameraFeedMode.PUMA_GIMBAL, 3), 1e-4f);

		// Mavic 3T gimbal: 62 deg / [1, 4, 12, 28].
		assertEquals(62.0f, UavCameraState.fovFor(CameraFeedMode.MAVIC_GIMBAL, 0), 1e-4f);
		assertEquals(15.5f, UavCameraState.fovFor(CameraFeedMode.MAVIC_GIMBAL, 1), 1e-4f);
		assertEquals(62.0f / 12.0f, UavCameraState.fovFor(CameraFeedMode.MAVIC_GIMBAL, 2), 1e-4f);
		assertEquals(62.0f / 28.0f, UavCameraState.fovFor(CameraFeedMode.MAVIC_GIMBAL, 3), 1e-4f);

		// Smooth scroll zoom glides monotonically in log-space without snapping on dtS == 0.
		ClientWorldState world = new ClientWorldState();
		world.setLocalPlayerEntityId(LOCAL_PLAYER_ID);
		world.apply(spawnUav(19, UavAssetRegistry.ID_MAVIC_3T, 0.0, 90.0, 0.0, 0.0f, 0.0f, 0.0f, Sector0Flags.UAV_FLAG_OPERATOR_LIVE), 100L, 100_000_000L);
		UavCameraState cam = new UavCameraState();
		cam.onServerMessage(telemetryFor(19, 2), world);
		cam.adjustZoom(1);
		assertEquals(1.0f, cam.currentZoomFactor(), 1e-4f, "zoom must not snap before time advances");
		cam.stepZoomSmoothing(0.0f);
		assertEquals(1.0f, cam.currentZoomFactor(), 1e-4f, "dtS == 0 must not snap zoom");
		float prevZ = cam.currentZoomFactor();
		for (int i = 0; i < 40; i++) {
			cam.stepZoomSmoothing(0.02f);
			float curZ = cam.currentZoomFactor();
			assertTrue(curZ >= prevZ - 1e-5f, "zoom must rise monotonically");
			prevZ = curZ;
		}
		assertEquals(UavCameraState.ZOOM_SCROLL_STEP_FACTOR, cam.currentZoomFactor(), 0.01f);
	}

	@Test
	void computesEyeOffsetsThreeAxisFpvRollAndMavicNadirToggleCleanly() {
		ClientWorldState world = new ClientWorldState();
		world.setLocalPlayerEntityId(LOCAL_PLAYER_ID);
		UavAssetRegistry uavAssets = UavAssetRegistry.shared();
		UavCameraState cam = new UavCameraState();

		// 1. FPV Quad with 3-axis ACRO roll + bank + uptilt (camTiltDeg = 25 deg).
		float airYaw = (float) Math.toRadians(35.0);
		float airPitch = (float) Math.toRadians(-18.0);
		float airRoll = (float) Math.toRadians(62.0);
		world.apply(spawnUav(10, UavAssetRegistry.ID_FPV_QUAD_10, 12.0, 90.0, -40.0, airYaw, airPitch, airRoll, Sector0Flags.UAV_FLAG_OPERATOR_LIVE), 100L, 100_000_000L);
		cam.onServerMessage(telemetryFor(10, 1), world);
		assertTrue(cam.isActive());
		assertEquals(CameraFeedMode.FPV_CAM, cam.feedMode());
		assertTrue(cam.shouldSuppressVanillaControls());

		CameraPose fpvPose = cam.computeCameraPose(world, uavAssets, 100_000_000L, 0.0f, null).orElseThrow();
		assertEquals(110.0f, fpvPose.fovDeg(), 1e-4f);

		// Check fpv_cam bone offset [0, 1.85, -3.1] u @ 16 u/m rotated by airframe orientation.
		Quaternionf bodyQ = InterpolationMath.chassisRotationYXZ(airYaw, airPitch, airRoll);
		Vector3f expectedOffset = bodyQ.transform(new Vector3f(0.0f, 1.85f / 16.0f, -3.1f / 16.0f));
		assertEquals(12.0 + expectedOffset.x, fpvPose.x(), 1e-4);
		assertEquals(90.0 + expectedOffset.y, fpvPose.y(), 1e-4);
		assertEquals(-40.0 + expectedOffset.z, fpvPose.z(), 1e-4);

		// Verify MC Camera.setRotation + rotateZ matches qBody * rotateX(25 deg).
		Quaternionf expectedCamQ = new Quaternionf(bodyQ).rotateX((float) Math.toRadians(cam.camTiltDeg()));
		Quaternionf reconstructedQ = new Quaternionf()
			.rotationYXZ((float) (Math.PI - Math.toRadians(fpvPose.yawDeg())), (float) -Math.toRadians(fpvPose.pitchDeg()), 0.0f)
			.rotateZ((float) Math.toRadians(fpvPose.rollDeg()));
		Vector3f fwdExp = expectedCamQ.transform(new Vector3f(0.0f, 0.0f, -1.0f));
		Vector3f fwdRec = reconstructedQ.transform(new Vector3f(0.0f, 0.0f, -1.0f));
		Vector3f upExp = expectedCamQ.transform(new Vector3f(0.0f, 1.0f, 0.0f));
		Vector3f upRec = reconstructedQ.transform(new Vector3f(0.0f, 1.0f, 0.0f));
		assertEquals(fwdExp.x, fwdRec.x, 1e-4f);
		assertEquals(fwdExp.y, fwdRec.y, 1e-4f);
		assertEquals(fwdExp.z, fwdRec.z, 1e-4f);
		assertEquals(upExp.x, upRec.x, 1e-4f);
		assertEquals(upExp.y, upRec.y, 1e-4f);
		assertEquals(upExp.z, upRec.z, 1e-4f);

		// 2. Lancet nose boresight at camera_nose [0, 0, -12.6] u.
		world.apply(spawnUav(11, UavAssetRegistry.ID_LANCET_3, 0.0, 140.0, 0.0, 0.0f, -0.4f, 0.25f, Sector0Flags.UAV_FLAG_OPERATOR_LIVE), 200L, 200_000_000L);
		cam.onServerMessage(telemetryFor(11, 3), world);
		CameraPose lancetPose = cam.computeCameraPose(world, uavAssets, 200_000_000L, 0.0f, null).orElseThrow();
		assertEquals(CameraFeedMode.LANCET_NOSE, cam.feedMode());
		Quaternionf lancetQ = InterpolationMath.chassisRotationYXZ(0.0f, -0.4f, 0.25f);
		Vector3f lancetOff = lancetQ.transform(new Vector3f(0.0f, 0.0f, -12.6f / 16.0f));
		assertEquals(lancetOff.x, lancetPose.x(), 1e-4);
		assertEquals(140.0 + lancetOff.y, lancetPose.y(), 1e-4);
		assertEquals(lancetOff.z, lancetPose.z(), 1e-4);

		// 3. Puma gimbal at [0, -2.35, -5.0] u stays horizon-stabilized (zero roll) despite 24 deg bank.
		world.apply(spawnUav(12, UavAssetRegistry.ID_RQ20_PUMA, 50.0, 220.0, 50.0, 1.0f, 0.1f, (float) Math.toRadians(24.0), Sector0Flags.UAV_FLAG_OPERATOR_LIVE), 300L, 300_000_000L);
		cam.onServerMessage(telemetryFor(12, 2), world);
		CameraPose pumaPose = cam.computeCameraPose(world, uavAssets, 300_000_000L, 0.0f, null).orElseThrow();
		assertEquals(CameraFeedMode.PUMA_GIMBAL, cam.feedMode());
		assertEquals(0.0f, pumaPose.rollDeg(), 1e-4f);

		// 4. Mavic 3T nadir toggle (Tab): horizon (-25 deg -> +25 MC xRot) <-> -90 deg straight down (+90 MC xRot).
		world.apply(spawnUav(13, UavAssetRegistry.ID_MAVIC_3T, -10.0, 134.0, 20.0, 0.0f, 0.2f, 0.15f, Sector0Flags.UAV_FLAG_OPERATOR_LIVE), 400L, 400_000_000L);
		cam.onServerMessage(telemetryFor(13, 2), world);
		assertFalse(cam.isNadirMode());
		cam.toggleNadirMode();
		assertTrue(cam.isNadirMode());
		CameraPose mavicNadir = cam.computeCameraPose(world, uavAssets, 400_000_000L, 0.0f, null).orElseThrow();
		assertEquals(90.0f, mavicNadir.pitchDeg(), 0.1f);
		assertEquals(0.0f, mavicNadir.rollDeg(), 1e-4f);
		cam.toggleNadirMode();
		assertFalse(cam.isNadirMode());
	}

	@Test
	void restrictsFlirStrictlyToPumaAndMavicAndRejectsFpvAndLancet() {
		ClientWorldState world = new ClientWorldState();
		UavCameraState cam = new UavCameraState();

		world.apply(spawnUav(1, UavAssetRegistry.ID_FPV_QUAD_10, 0, 80, 0, 0, 0, 0, Sector0Flags.UAV_FLAG_OPERATOR_LIVE), 10L);
		cam.onServerMessage(telemetryFor(1, 1), world);
		assertFalse(cam.toggleFlir());
		assertFalse(cam.isFlirActive());
		cam.setFlirActive(true);
		assertFalse(cam.isFlirActive());

		world.apply(spawnUav(2, UavAssetRegistry.ID_LANCET_3, 0, 120, 0, 0, 0, 0, Sector0Flags.UAV_FLAG_OPERATOR_LIVE), 20L);
		cam.onServerMessage(telemetryFor(2, 3), world);
		assertFalse(cam.toggleFlir());
		assertFalse(cam.isFlirActive());

		world.apply(spawnUav(3, UavAssetRegistry.ID_RQ20_PUMA, 0, 200, 0, 0, 0, 0, Sector0Flags.UAV_FLAG_OPERATOR_LIVE), 30L);
		cam.onServerMessage(telemetryFor(3, 2), world);
		assertTrue(cam.toggleFlir());
		assertTrue(cam.isFlirActive());

		world.apply(spawnUav(4, UavAssetRegistry.ID_MAVIC_3T, 0, 130, 0, 0, 0, 0, Sector0Flags.UAV_FLAG_OPERATOR_LIVE), 40L);
		cam.onServerMessage(telemetryFor(4, 2), world);
		assertFalse(cam.isFlirActive(), "switching to a different UAV resets FLIR until toggled");
		assertTrue(cam.toggleFlir());
		assertTrue(cam.isFlirActive());
	}

	@Test
	void allKeyMappingsHaveZeroDefaultCollisions() {
		Map<String, Integer> defaults = Sector0Keybinds.defaultKeyCodes();
		assertEquals(32, defaults.size(), "must preserve all 26 existing KeyMappings + 5 UAV + 1 medical key");
		assertEquals(InputConstants.KEY_P, defaults.get("key.sector0.uav_tablet"));
		assertEquals(InputConstants.KEY_I, defaults.get("key.sector0.uav_camera_feed"));
		assertEquals(InputConstants.KEY_COMMA, defaults.get("key.sector0.uav_prev"));
		assertEquals(InputConstants.KEY_PERIOD, defaults.get("key.sector0.uav_next"));
		assertEquals(InputConstants.KEY_BACKSLASH, defaults.get("key.sector0.uav_payload_drop"));
		assertEquals(InputConstants.KEY_E, defaults.get("key.sector0.enter_exit"));
		assertEquals(InputConstants.KEY_F, defaults.get("key.sector0.cab_doors"));
		assertEquals(InputConstants.KEY_SEMICOLON, defaults.get("key.sector0.ew_toggle"));
		assertEquals(InputConstants.KEY_LALT, defaults.get("key.sector0.radio_ptt"));
		assertEquals(InputConstants.KEY_GRAVE, defaults.get("key.sector0.medical_inspect"));

		Set<Integer> usedCodes = new HashSet<>(defaults.values());
		assertEquals(defaults.size(), usedCodes.size(), "all 32 KeyMappings must map to distinct default key codes");
	}

	@Test
	void suppressesVanillaControlsAndPreservesOnFootStrategicCameraCleanly() {
		UavCameraState cam = new UavCameraState();
		ClientWorldState world = new ClientWorldState();
		assertFalse(cam.shouldSuppressVanillaControls());
		assertFalse(Sector0Keybinds.shouldSuppressVanillaControls(false, cam));
		assertFalse(Sector0Keybinds.shouldBlockVanillaAttack(false, cam, null, false));
		assertFalse(Sector0Keybinds.shouldBlockVanillaUseItem(false, cam, -1, null));

		world.apply(spawnUav(20, UavAssetRegistry.ID_FPV_QUAD_10, 0, 80, 0, 0, 0, 0, Sector0Flags.UAV_FLAG_OPERATOR_LIVE), 50L);
		cam.onServerMessage(telemetryFor(20, 1), world);
		assertTrue(cam.shouldSuppressVanillaControls());
		assertTrue(Sector0Keybinds.shouldSuppressVanillaControls(false, cam));
		assertTrue(Sector0Keybinds.shouldBlockVanillaAttack(false, cam, null, false));
		assertTrue(Sector0Keybinds.shouldBlockVanillaUseItem(false, cam, -1, null));

		// Even outside UAV camera, holding Sector-0 grenades or UAV equipment suppresses vanilla attack/use.
		cam.detach();
		assertTrue(Sector0Keybinds.shouldBlockVanillaAttack(false, cam, EquipmentAssetRegistry.ID_M67_GRENADE, false));
		assertTrue(Sector0Keybinds.shouldBlockVanillaUseItem(false, cam, -1, EquipmentAssetRegistry.ID_UAV_TABLET));
		assertTrue(Sector0Keybinds.shouldBlockVanillaUseItem(false, cam, -1, EquipmentAssetRegistry.ID_SHAHED_LAUNCHER_RAIL));

		// CameraMixin Review Focus #2: keep ArtilleryStrategicCamera alive on foot when UavMissionScreen is open.
		ArtilleryStrategicCamera strat = new ArtilleryStrategicCamera();
		strat.activate(-1, 10.0, 64.0, -20.0);
		assertTrue(Sector0Keybinds.shouldPreserveStrategicCamera(false, true));
		assertFalse(Sector0Keybinds.shouldPreserveStrategicCamera(false, false));
		assertTrue(strat.isActive());
	}

	@Test
	void forcesDetachOnConcussionSeatEntryTelemetryZeroMedicalDownedOrUavDespawn() {
		ClientWorldState world = new ClientWorldState();
		world.setLocalPlayerEntityId(LOCAL_PLAYER_ID);
		UavCameraState cam = new UavCameraState();

		// (a) FpvLinkTelemetry with uavId = 0 detaches immediately.
		world.apply(spawnUav(30, UavAssetRegistry.ID_MAVIC_3T, 0, 100, 0, 0, 0, 0, Sector0Flags.UAV_FLAG_OPERATOR_LIVE), 100L);
		cam.onServerMessage(telemetryFor(30, 2), world);
		assertTrue(cam.isActive());
		cam.onServerMessage(telemetryFor(0, 2), world);
		assertFalse(cam.isActive());

		// (b) Concussion < 0.45 keeps feed active; >= 0.45 force-detaches (Review Focus #1).
		cam.onServerMessage(telemetryFor(30, 2), world);
		assertTrue(cam.reconcile(world, 0.44f));
		assertTrue(cam.isActive());
		assertFalse(cam.reconcile(world, 0.45f));
		assertFalse(cam.isActive());

		// (c) Boarding a vehicle (localSeat present) force-detaches.
		cam.onServerMessage(telemetryFor(30, 2), world);
		world.setLocalSeat(7, "driver_main");
		assertFalse(cam.reconcile(world, 0.0f));
		assertFalse(cam.isActive());
		world.clearLocalSeat();

		// (d) MedicalState DOWNED or DEAD or HP drop force-detaches.
		world.apply(new MedicalState(
			LOCAL_PLAYER_ID, LifeStateKind.ALIVE, 100.0f, 1.0f, 1.0f,
			List.of(new ZoneHealthEntry(BodyZone.THORAX, 100.0f, 100.0f, false, false))
		), 150L);
		cam.onServerMessage(telemetryFor(30, 2), world);
		assertTrue(cam.isActive());
		world.apply(new MedicalState(
			LOCAL_PLAYER_ID, LifeStateKind.DOWNED, 25.0f, 0.35f, 1.0f,
			List.of(new ZoneHealthEntry(BodyZone.THORAX, 40.0f, 100.0f, false, true))
		), 200L);
		assertFalse(cam.reconcile(world, 0.0f));
		assertFalse(cam.isActive());

		// (d2) MedicalDetailedState DOWNED / HP drop also force-detaches and marks incapacitated.
		world.apply(new MedicalState(
			LOCAL_PLAYER_ID, LifeStateKind.ALIVE, 100.0f, 1.0f, 1.0f,
			List.of(new ZoneHealthEntry(BodyZone.THORAX, 100.0f, 100.0f, false, false))
		), 210L);
		MedicalDetailedState aliveDet = detailedState(LifeStateKind.ALIVE, 85.0f);
		world.apply(aliveDet, 215L);
		cam.onServerMessage(aliveDet, world);
		cam.onServerMessage(telemetryFor(30, 2), world);
		assertTrue(cam.isActive());
		assertFalse(RadioInteractionResolver.isIncapacitated(world, LOCAL_PLAYER_ID));
		MedicalDetailedState damagedDet = detailedState(LifeStateKind.ALIVE, 60.0f);
		world.apply(damagedDet, 220L);
		cam.onServerMessage(damagedDet, world);
		assertFalse(cam.isActive(), "HP drop in MedicalDetailedState must detach UAV camera");
		assertTrue(cam.consumePendingServerExitUavId() > 0);

		cam.onServerMessage(telemetryFor(30, 2), world);
		assertTrue(cam.isActive());
		MedicalDetailedState downedDet = detailedState(LifeStateKind.DOWNED, 20.0f);
		world.apply(downedDet, 230L);
		assertFalse(cam.reconcile(world, 0.0f));
		assertFalse(cam.isActive());
		assertTrue(RadioInteractionResolver.isIncapacitated(world, LOCAL_PLAYER_ID));
		world.apply(detailedState(LifeStateKind.ALIVE, 85.0f), 240L);

		// (e) Active UAV despawn force-detaches.
		world.apply(new MedicalState(
			LOCAL_PLAYER_ID, LifeStateKind.ALIVE, 100.0f, 1.0f, 1.0f,
			List.of(new ZoneHealthEntry(BodyZone.THORAX, 100.0f, 100.0f, false, false))
		), 250L);
		cam.onServerMessage(telemetryFor(30, 2), world);
		assertTrue(cam.isActive());
		UavDespawn despawn = new UavDespawn(30, 0, new double[] {0, 64, 0}, new float[] {0, 1, 0}, Optional.empty(), false);
		world.apply(despawn, 300L);
		cam.onServerMessage(despawn, world);
		assertFalse(cam.isActive());
	}

	private static MedicalDetailedState detailedState(LifeStateKind lifeState, float thoraxHp) {
		return new MedicalDetailedState(
			LOCAL_PLAYER_ID, lifeState,
			lifeState == LifeStateKind.DOWNED ? 30.0f : 0.0f,
			lifeState == LifeStateKind.DEAD ? 1.0f : 0.0f,
			0, new float[3],
			100.0f, 100.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f,
			0, 0, 0, 1.0f,
			new WeaponModsWire(1.0f, 1.0f, 1.0f, 1.0f, 1.0f, 0),
			List.of(
				new DetailedZoneEntry(BodyZone.HEAD, 35.0f, 35.0f, 35.0f, 0, List.of()),
				new DetailedZoneEntry(BodyZone.THORAX, thoraxHp, 85.0f, 85.0f, 0, List.of()),
				new DetailedZoneEntry(BodyZone.STOMACH, 70.0f, 70.0f, 70.0f, 0, List.of()),
				new DetailedZoneEntry(BodyZone.LEFT_ARM, 60.0f, 60.0f, 60.0f, 0, List.of()),
				new DetailedZoneEntry(BodyZone.RIGHT_ARM, 60.0f, 60.0f, 60.0f, 0, List.of()),
				new DetailedZoneEntry(BodyZone.LEFT_LEG, 65.0f, 65.0f, 65.0f, 0, List.of()),
				new DetailedZoneEntry(BodyZone.RIGHT_LEG, 65.0f, 65.0f, 65.0f, 0, List.of())
			)
		);
	}

	@Test
	void computesPropwashAndSteepDiveBuffetingMicroShakeWithoutTouchingTankTrauma() {
		CameraShakeController shake = new CameraShakeController();
		assertEquals(ShakeOffset.ZERO, shake.sampleUavShake(0.05f, 0.0f, 0.0f));
		assertEquals(0.0f, shake.trauma(), 1e-6f);

		ShakeOffset gentleProp = shake.sampleUavShake(0.05f, 0.35f, 0.0f);
		ShakeOffset heavyDive = shake.sampleUavShake(0.05f, 0.65f, 0.90f);
		float gentleMag = Math.abs(gentleProp.yawDeg()) + Math.abs(gentleProp.pitchDeg()) + Math.abs(gentleProp.rollDeg());
		float heavyMag = Math.abs(heavyDive.yawDeg()) + Math.abs(heavyDive.pitchDeg()) + Math.abs(heavyDive.rollDeg());
		assertTrue(gentleMag > 0.005f && gentleMag < 0.5f, "propwash tremor must be subtle and tactile");
		assertTrue(heavyMag > gentleMag, "steep dive buffeting must scale noticeably higher than idle propwash");
		assertEquals(0.0f, shake.trauma(), 1e-6f, "UAV shake must remain isolated from tank trauma");

		// Lancet steep dive (> 50 m/s) ramps diveBuffetIntensity monotonically.
		ClientWorldState world = new ClientWorldState();
		UavCameraState cam = new UavCameraState();
		world.apply(spawnUav(40, UavAssetRegistry.ID_LANCET_3, 0, 180, 0, 0, -0.8f, 0, Sector0Flags.UAV_FLAG_OPERATOR_LIVE), 100L);
		cam.onServerMessage(telemetryFor(40, 3), world);

		world.apply(new UavStateBatch(1, List.of(new UavStateEntry(
			40, new double[] {0, 178, -2}, new float[] {0, -5, -28}, 0f, -0.2f, 0f,
			0f, 0f, 0f, -0.2f, 3600f, UavFlightPhase.CRUISE, Sector0Flags.UAV_FLAG_OPERATOR_LIVE, 150f, 0
		))), 150L, 150_000_000L);
		cam.computeCameraPose(world, UavAssetRegistry.shared(), 150_000_000L + VehicleClientEntity.JITTER_BUFFER_NS, 0.05f, shake);
		float cruiseBuffet = cam.diveBuffetIntensity();
		assertEquals(0.0f, cruiseBuffet, 1e-4f);

		world.apply(new UavStateBatch(2, List.of(new UavStateEntry(
			40, new double[] {0, 130, -20}, new float[] {0, -68, -38}, 0f, -1.05f, 0f,
			0f, 0f, 0f, -1.05f, 5200f, UavFlightPhase.MANUAL_FPV_FLIGHT, Sector0Flags.UAV_FLAG_OPERATOR_LIVE, 145f, 0
		))), 200L, 200_000_000L);
		cam.computeCameraPose(world, UavAssetRegistry.shared(), 200_000_000L + VehicleClientEntity.JITTER_BUFFER_NS, 0.05f, shake);
		assertTrue(cam.diveBuffetIntensity() > 0.5f, "Lancet dive > 50 m/s must drive crisp aerodynamic buffeting");
	}

	@Test
	void routesMouseAndKeyboardAcrossFpvStabAcroMavicPumaAndLancetManualDive() {
		ClientWorldState world = new ClientWorldState();
		UavCameraState cam = new UavCameraState();

		// FPV defaults to Mode-2 ACRO, then TAB toggles to smooth Stabilized mode.
		world.apply(spawnUav(50, UavAssetRegistry.ID_FPV_QUAD_10, 0, 80, 0, 0, 0, 0, Sector0Flags.UAV_FLAG_OPERATOR_LIVE), 10L);
		cam.onServerMessage(telemetryFor(50, 1), world);
		assertTrue(cam.isAcroMode(), "FPV_CAM must default to Mode-2 Acro");
		cam.consumeMouseDelta(6.0, 4.0);
		PilotControlAxes acro = cam.sampleAndConsumePilotAxes(world.activeUav(50).orElseThrow(), true, false, false, false, false, false, 0.05f);
		assertEquals(UavCameraState.FLIGHT_MODE_ACRO, acro.flightMode());
		assertTrue(acro.throttle() > FpvFlightPredictor.DEFAULT_AIRBORNE_THROTTLE);
		assertTrue(acro.roll() > 0.0f);
		assertTrue(acro.pitch() > 0.0f);

		assertFalse(cam.toggleAcroMode(), "TAB toggles FPV_CAM from Acro to smooth Stabilized");
		float initTilt = cam.camTiltDeg();
		cam.consumeMouseDelta(5.0, -4.0);
		assertTrue(cam.camTiltDeg() > initTilt, "mouse up raises FPV camera uptilt within [-15, 55]");
		PilotControlAxes stab = cam.sampleAndConsumePilotAxes(world.activeUav(50).orElseThrow(), true, false, false, true, true, false, 0.05f);
		assertEquals(UavCameraState.FLIGHT_MODE_STABILIZED, stab.flightMode());
		assertTrue(stab.pitch() > 0.0f && stab.pitch() < 1.0f, "Stabilized W ramps smoothly instead of binary snap");
		assertTrue(stab.roll() > 0.0f && stab.roll() < 1.0f, "Stabilized D ramps smoothly instead of binary snap");
		assertTrue(stab.throttle() > 0.0f && stab.throttle() < 1.0f, "Stabilized Space ramps smoothly");
		assertTrue(stab.yaw() > 0.0f, "mouse right -> positive yaw turn");

		// Lancet-3 manual dive preserves cruise autopilot when idle, activates on mouse UP (+pitch_in raises nose), stops on OpticalLock.
		world.apply(spawnUav(51, UavAssetRegistry.ID_LANCET_3, 0, 140, 0, 0, -0.3f, 0, Sector0Flags.UAV_FLAG_OPERATOR_LIVE), 20L);
		cam.onServerMessage(telemetryFor(51, 3), world);
		PilotControlAxes idleLancet = cam.sampleAndConsumePilotAxes(world.activeUav(51).orElseThrow(), false, false, false, false, false, false, 0.05f);
		assertFalse(idleLancet.hasActiveInput(), "Lancet cruising on autopilot must not trigger ManualFpvFlight without input");
		cam.consumeMouseDelta(4.0, -6.0);
		PilotControlAxes manualLancet = cam.sampleAndConsumePilotAxes(world.activeUav(51).orElseThrow(), true, false, false, false, false, false, 0.05f);
		assertTrue(manualLancet.hasActiveInput());
		assertTrue(manualLancet.pitch() > 0.0f, "mouse UP (-dy) must send positive Lancet pitch_in to pull nose up");
		assertTrue(manualLancet.yaw() > 0.0f);
		assertEquals(1.0f, manualLancet.throttle(), 1e-4f);

		world.apply(new UavStateBatch(1, List.of(new UavStateEntry(
			51, new double[] {0, 120, -20}, new float[] {0, -25, -45}, 0f, -0.5f, 0f,
			0f, 0f, 0f, -0.5f, 4800f, UavFlightPhase.OPTICAL_TERMINAL_LOCK,
			Sector0Flags.UAV_FLAG_OPERATOR_LIVE | Sector0Flags.UAV_FLAG_OPTICAL_LOCK, 140f, 0
		))), 40L);
		PilotControlAxes lockedLancet = cam.sampleAndConsumePilotAxes(world.activeUav(51).orElseThrow(), true, false, false, false, false, false, 0.05f);
		assertFalse(lockedLancet.hasActiveInput(), "OpticalTerminalLock must block manual override packets");
	}

	@Test
	void usesDefaultGimbalPitchOnSpawnOnlyAndAdoptsStateBatchAfterArrival() {
		ClientWorldState world = new ClientWorldState();
		UavAssetRegistry assets = UavAssetRegistry.shared();
		UavCameraState cam = new UavCameraState();

		// 1. Spawn-only Mavic 3T has chassis pitchRad = 0 (seeded into placeholder currEntry.gimbalPitchRad).
		// Must attach at MAVIC_DEFAULT_PITCH_DEG (-25 deg) instead of 0 deg while hasStateBatch() is false.
		world.apply(spawnUav(60, UavAssetRegistry.ID_MAVIC_3T, 0, 120, 0, 0.5f, 0.0f, 0.0f, Sector0Flags.UAV_FLAG_OPERATOR_LIVE), 100L, 100_000_000L);
		var mavicEntity = world.activeUav(60).orElseThrow();
		assertFalse(mavicEntity.hasStateBatch());
		cam.onServerMessage(telemetryFor(60, 2), world);
		assertEquals(-25.0f, cam.camTiltDeg(), 1e-4f);
		assertEquals((float) Math.toRadians(-25.0), cam.gimbalPitchRad(), 1e-4f);
		CameraPose mavicSpawnPose = cam.computeCameraPose(world, assets, 100_000_000L, 0.0f, null).orElseThrow();
		assertEquals(25.0f, mavicSpawnPose.pitchDeg(), 1e-3f);

		// 2. Spawn-only RQ-20 Puma launches at +22 deg climb pitch. Must attach at PUMA_DEFAULT_PITCH_DEG (-20 deg),
		// not clamped +22 -> +10 deg.
		world.apply(spawnUav(61, UavAssetRegistry.ID_RQ20_PUMA, 20, 180, -30, 1.0f, (float) Math.toRadians(22.0), 0.0f, Sector0Flags.UAV_FLAG_OPERATOR_LIVE), 110L, 110_000_000L);
		var pumaEntity = world.activeUav(61).orElseThrow();
		assertFalse(pumaEntity.hasStateBatch());
		cam.onServerMessage(telemetryFor(61, 2), world);
		assertEquals(-20.0f, cam.camTiltDeg(), 1e-4f);
		assertEquals((float) Math.toRadians(-20.0), cam.gimbalPitchRad(), 1e-4f);
		CameraPose pumaSpawnPose = cam.computeCameraPose(world, assets, 110_000_000L, 0.0f, null).orElseThrow();
		assertEquals(20.0f, pumaSpawnPose.pitchDeg(), 1e-3f);

		// 3. Once UavStateBatch arrives, hasStateBatch() flips true and subsequent attach adopts live server gimbal angles.
		float mavicBatchPitch = (float) Math.toRadians(-48.0);
		float pumaBatchYaw = 0.75f;
		float pumaBatchPitch = (float) Math.toRadians(-35.0);
		world.apply(new UavStateBatch(1, List.of(
			new UavStateEntry(60, new double[] {0, 120, 0}, new float[] {0, 0, 0}, 0.5f, 0.0f, 0.0f, 0f, 0f, 0.5f, mavicBatchPitch, 3200f, UavFlightPhase.CRUISE, Sector0Flags.UAV_FLAG_OPERATOR_LIVE, 150f, 0),
			new UavStateEntry(61, new double[] {20, 180, -30}, new float[] {0, 0, -18}, 1.0f, 0.1f, 0.0f, 0f, 0f, pumaBatchYaw, pumaBatchPitch, 2800f, UavFlightPhase.CRUISE, Sector0Flags.UAV_FLAG_OPERATOR_LIVE, 1400f, 0)
		)), 150L, 150_000_000L);
		assertTrue(mavicEntity.hasStateBatch());
		assertTrue(pumaEntity.hasStateBatch());

		cam.detach();
		cam.attach(mavicEntity);
		assertEquals(-48.0f, cam.camTiltDeg(), 1e-3f);
		assertEquals(mavicBatchPitch, cam.gimbalPitchRad(), 1e-4f);

		cam.detach();
		cam.attach(pumaEntity);
		assertEquals(pumaBatchYaw, cam.gimbalYawRad(), 1e-4f);
		assertEquals(-35.0f, cam.camTiltDeg(), 1e-3f);
		assertEquals(pumaBatchPitch, cam.gimbalPitchRad(), 1e-4f);
	}

	@Test
	void ignoresPauseGameOnWindowFocusLossButExitsOnEscAndCancelsUncookedPinOnUavEntry() {
		ClientWorldState world = new ClientWorldState();
		UavCameraState cam = new UavCameraState();
		world.apply(spawnUav(70, UavAssetRegistry.ID_FPV_QUAD_10, 0, 85, 0, 0, 0, 0, Sector0Flags.UAV_FLAG_OPERATOR_LIVE), 100L);
		cam.onServerMessage(telemetryFor(70, 1), world);
		assertTrue(cam.isActive());

		// PauseGame focus-loss guard: Alt-Tab focus loss (windowActive == false) must NEVER detach UAV camera.
		assertFalse(Sector0Keybinds.shouldExitUavCameraOnPauseGame(false, false, false, false, cam));
		assertFalse(Sector0Keybinds.shouldExitUavCameraOnPauseGame(false, false, false, true, cam));
		assertFalse(Sector0Keybinds.shouldExitUavCameraOnPauseGame(true, false, true, true, cam));
		assertFalse(Sector0Keybinds.shouldExitUavCameraOnPauseGame(false, true, true, true, cam));
		// Active window + Esc pressed cleanly exits UAV camera.
		assertTrue(Sector0Keybinds.shouldExitUavCameraOnPauseGame(false, false, true, true, cam));
		cam.detach();
		assertFalse(Sector0Keybinds.shouldExitUavCameraOnPauseGame(false, false, true, true, cam));

		// Uncooked grenade pin must send CancelPin (4) on UAV entry transition, and cooked throw clears hand state with zero ghost tick.
		List<ThrowGrenade> sent = new ArrayList<>();
		try {
			Sector0Keybinds.clearGrenadeLocalState();
			EquipmentWorldRenderer.clearEphemeralState();

			// (a) Hold RMB to pull pin (uncooked), then transition into UAV feed -> emits CancelPin (4) and clears local state.
			Sector0Keybinds.stepOnFootGrenade(
				EquipmentAssetRegistry.ID_M67_GRENADE, 0, 1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				true, true, false, false, false, false, sent::add
			);
			assertTrue(Sector0Keybinds.isGrenadePinActive());
			assertFalse(Sector0Keybinds.isGrenadeCooked());
			assertEquals(1, sent.size());
			assertEquals(0, sent.get(0).action());

			Sector0Keybinds.cancelUncookedGrenadeOnTransition(1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f, sent::add);
			assertEquals(2, sent.size());
			assertEquals(4, sent.get(1).action());
			assertFalse(Sector0Keybinds.isGrenadePinActive());
			assertEquals(GrenadeHandPose.IDLE, EquipmentWorldRenderer.resolveEntityGrenadeHandPose(LOCAL_PLAYER_ID, true, null, 0L));

			// (b) Hold RMB to pull pin, release RMB -> winds up 0.18s -> emits ThrowHigh (2) at apex, spawns spoon debris, clears pose cleanly.
			sent.clear();
			Sector0Keybinds.stepOnFootGrenade(
				EquipmentAssetRegistry.ID_F1_GRENADE, 0, 1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				true, true, false, false, false, false, sent::add
			);
			Sector0Keybinds.stepOnFootGrenade(
				EquipmentAssetRegistry.ID_F1_GRENADE, 0, 1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				false, false, false, false, false, false, sent::add
			);
			for (int tick = 0; tick < 4; tick++) {
				Sector0Keybinds.stepOnFootGrenade(
					EquipmentAssetRegistry.ID_F1_GRENADE, 0, 1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
					false, false, false, false, false, false, sent::add
				);
			}
			assertEquals(2, sent.size());
			assertEquals(2, sent.get(1).action());
			assertFalse(Sector0Keybinds.isGrenadePinActive());
			assertEquals(1, EquipmentWorldRenderer.activeGrenadeSpoonDebris().size());
			assertEquals(GrenadeHandPose.IDLE, EquipmentWorldRenderer.resolveEntityGrenadeHandPose(LOCAL_PLAYER_ID, true, null, 0L));

			// Finish 0.32s follow-through cleanly before next case.
			for (int tick = 0; tick < 7; tick++) {
				Sector0Keybinds.stepOnFootGrenade(
					EquipmentAssetRegistry.ID_F1_GRENADE, 0, 1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
					false, false, false, false, false, false, sent::add
				);
			}

			// (c) Cooked grenade (hold RMB + tap LMB) transition never sends CancelPin (action 4) while clearing local viewmodel pose.
			sent.clear();
			Sector0Keybinds.stepOnFootGrenade(
				EquipmentAssetRegistry.ID_M67_GRENADE, 0, 1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				true, true, false, false, false, false, sent::add
			);
			for (int tick = 0; tick < 7; tick++) {
				boolean tapLmb = (tick == 2);
				Sector0Keybinds.stepOnFootGrenade(
					EquipmentAssetRegistry.ID_M67_GRENADE, 0, 1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
					true, false, tapLmb, tapLmb, false, false, sent::add
				);
			}
			assertTrue(Sector0Keybinds.isGrenadeCooked());
			Sector0Keybinds.cancelUncookedGrenadeOnTransition(1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f, sent::add);
			assertFalse(Sector0Keybinds.isGrenadePinActive());
			assertTrue(sent.stream().noneMatch(msg -> msg.action() == 4), "cooked grenade must never emit CancelPin");
			assertEquals(GrenadeHandPose.IDLE, EquipmentWorldRenderer.resolveEntityGrenadeHandPose(LOCAL_PLAYER_ID, true, null, 0L));
		} finally {
			Sector0Keybinds.clearGrenadeLocalState();
			EquipmentWorldRenderer.clearEphemeralState();
		}
	}

	private static UavStateEntry movingEntry(int id, double x, float vx) {
		return new UavStateEntry(
			id,
			new double[] {x, 90.0, 0.0},
			new float[] {vx, 0.0f, 0.0f},
			0.25f,
			-0.10f,
			0.15f,
			0.0f,
			0.0f,
			0.25f,
			-0.10f,
			4200.0f,
			UavFlightPhase.MANUAL_FPV_FLIGHT,
			Sector0Flags.UAV_FLAG_OPERATOR_LIVE,
			160.0f,
			0
		);
	}

	@Test
	void uavClientEntityExtrapolatesSmoothlyDuringPacketStallAndSurvives350msJitterWithoutRingWipe() {
		ClientWorldState world = new ClientWorldState();
		long t0 = 1_000_000_000L;
		world.apply(spawnUav(81, UavAssetRegistry.ID_FPV_QUAD_10, 9.0, 90.0, 0.0, 0.25f, -0.10f, 0.15f, Sector0Flags.UAV_FLAG_OPERATOR_LIVE), 1000L, t0);
		UavClientEntity entity = world.activeUav(81).orElseThrow();

		// Steady 20 Hz ticks at +20 m/s (+1.0 m per 50 ms tick).
		long t100 = 1_050_000_000L;
		long t101 = 1_100_000_000L;
		entity.applyState(100, movingEntry(81, 10.0, 20.0f), t100);
		entity.applyState(101, movingEntry(81, 11.0, 20.0f), t101);

		// 1) Packet stall: renderTimeNs moves past last.timelineNs() -> damped extrapolation up to 160 ms, then clamped.
		var bAtLast = entity.sampleAtRenderNs(t101);
		double x0 = InterpolationMath.lerp(bAtLast.prev().pos()[0], bAtLast.next().pos()[0], bAtLast.alpha());
		assertEquals(11.0, x0, 1e-4);

		var b80 = entity.sampleAtRenderNs(t101 + 80_000_000L);
		double x80 = InterpolationMath.lerp(b80.prev().pos()[0], b80.next().pos()[0], b80.alpha());
		assertTrue(Double.isFinite(x80) && Float.isFinite(b80.next().vel()[0]) && Float.isFinite(b80.next().yawRad()));
		assertEquals(11.0 + 20.0 * (0.08 * (1.0 - 0.35 * 0.5)), x80, 1e-3,
			"80 ms packet stall must extrapolate smoothly with velocity damping");

		var b160 = entity.sampleAtRenderNs(t101 + 160_000_000L);
		double x160 = InterpolationMath.lerp(b160.prev().pos()[0], b160.next().pos()[0], b160.alpha());
		assertEquals(11.0 + 20.0 * (0.16 * 0.65), x160, 1e-3,
			"160 ms packet stall must reach damped extrapolation cap");
		assertTrue(x160 > x80, "extrapolation must advance monotonically up to 160 ms");

		var b320 = entity.sampleAtRenderNs(t101 + 320_000_000L);
		double x320 = InterpolationMath.lerp(b320.prev().pos()[0], b320.next().pos()[0], b320.alpha());
		assertEquals(x160, x320, 1e-4, "extrapolation past 160 ms must clamp cleanly without runaway");

		// 2) 350 ms server hitch arrives on tick 102 -> must NOT wipe buffered snapshots (100..101 stay intact).
		entity.applyState(102, movingEntry(81, 12.0, 20.0f), t101 + 400_000_000L);
		var midOld = entity.sampleAtRenderNs(t100 + 25_000_000L);
		double xMidOld = InterpolationMath.lerp(midOld.prev().pos()[0], midOld.next().pos()[0], midOld.alpha());
		assertEquals(10.5, xMidOld, 1e-3,
			"350 ms jitter must slew clock without wiping pre-stall snapshot ring");

		// 3) Burst of 3 ticks arriving after a sudden -600 ms latency drop must NOT squash into 1 ms teleports.
		world.apply(spawnUav(82, UavAssetRegistry.ID_FPV_QUAD_10, 9.0, 90.0, 0.0, 0.0f, 0.0f, 0.0f, Sector0Flags.UAV_FLAG_OPERATOR_LIVE), 2000L, 2_000_000_000L);
		UavClientEntity burstEntity = world.activeUav(82).orElseThrow();
		long anchorNs = 2_050_000_000L;
		burstEntity.applyState(200, movingEntry(82, 10.0, 20.0f), anchorNs);
		long burstArrivalNs = anchorNs - 550_000_000L; // -600 ms raw clock offset drop!
		burstEntity.applyState(201, movingEntry(82, 11.0, 20.0f), burstArrivalNs);
		burstEntity.applyState(202, movingEntry(82, 12.0, 20.0f), burstArrivalNs);
		burstEntity.applyState(203, movingEntry(82, 13.0, 20.0f), burstArrivalNs);

		// Sample across the burst at uniform 10 ms intervals starting at anchorNs: must progress smoothly (~0.4 m/10 ms), never jumping 3 m in 3 ms.
		double prevX = 10.0;
		for (int i = 1; i <= 7; i++) {
			var b = burstEntity.sampleAtRenderNs(anchorNs + i * 10_000_000L);
			double curX = InterpolationMath.lerp(b.prev().pos()[0], b.next().pos()[0], b.alpha());
			double step = curX - prevX;
			assertTrue(step > 0.15 && step < 0.55,
				"burst playback must preserve smooth spacing without 1 ms teleport, got step=" + step + " at i=" + i);
			prevX = curX;
		}
	}

	@Test
	void groundPlacementAndHandLaunchClearLocalPreppedDroneConfig() {
		List<ClientMessage> sent = new ArrayList<>();
		double[] eye = {0.0, 65.62, 0.0};
		float[] look = {0.0f, 0.0f, -1.0f};
		try {
			// 1) Drone-item ground placement clears matching prepped FPV config immediately.
			Sector0ClientMod.setLocalPreppedDroneConfig(
				EquipmentAssetRegistry.ID_FPV_QUAD_10, true, EquipmentAssetRegistry.ID_PG7VL_WARHEAD, 1, true
			);
			assertTrue(Sector0ClientMod.isLocalDronePrepped(EquipmentAssetRegistry.ID_FPV_QUAD_10));
			Sector0Keybinds.sendGroundQuadPlaceAndClearPrep(EquipmentAssetRegistry.ID_FPV_QUAD_10, eye, look, true, sent::add);
			assertEquals(1, sent.size());
			UavEquipmentAction fpvPlace = (UavEquipmentAction) sent.getFirst();
			assertEquals(Sector0Flags.UAV_ACTION_PLACE_QUAD_GROUND, fpvPlace.action());
			assertEquals(EquipmentAssetRegistry.ID_PG7VL_WARHEAD, fpvPlace.payloadId());
			assertTrue(fpvPlace.fiberSpool());
			assertNull(Sector0ClientMod.localPreppedDroneId(), "ground placement must clear localPreppedDroneId immediately");
			assertFalse(Sector0ClientMod.isLocalDronePrepped(EquipmentAssetRegistry.ID_FPV_QUAD_10));
			assertEquals("", Sector0ClientMod.localPreppedPayloadId());
			assertFalse(Sector0ClientMod.localPreppedFiberSpool());

			// 2) RC-item ground placement clears matching prepped Mavic config immediately.
			sent.clear();
			Sector0ClientMod.setLocalPreppedDroneConfig(
				EquipmentAssetRegistry.ID_MAVIC_3T, true, EquipmentAssetRegistry.ID_VOG_17_DROP, 2, false
			);
			Sector0Keybinds.sendGroundQuadPlaceAndClearPrep(EquipmentAssetRegistry.ID_MAVIC_3T, eye, look, true, sent::add);
			assertEquals(1, sent.size());
			UavEquipmentAction mavicPlace = (UavEquipmentAction) sent.getFirst();
			assertEquals(Sector0Flags.UAV_ACTION_PLACE_QUAD_GROUND, mavicPlace.action());
			assertEquals(EquipmentAssetRegistry.ID_VOG_17_DROP, mavicPlace.payloadId());
			assertNull(Sector0ClientMod.localPreppedDroneId(), "RC ground placement must clear localPreppedDroneId immediately");

			// 3) Direct Puma hand-launch (action = 2) clears matching prepped RQ-20 Puma config immediately.
			sent.clear();
			Sector0ClientMod.setLocalPreppedDroneConfig(EquipmentAssetRegistry.ID_RQ20_PUMA, true, "", 0, false);
			Sector0Keybinds.sendHandLaunchPumaAndClearPrep(eye, look, sent::add);
			assertEquals(1, sent.size());
			UavEquipmentAction pumaHand = (UavEquipmentAction) sent.getFirst();
			assertEquals(2, pumaHand.action());
			assertNull(Sector0ClientMod.localPreppedDroneId(), "HandLaunchPuma must clear localPreppedDroneId immediately");

			// 4) UavMissionScreen RQ-20 Puma hand-launch (launcher_id == 0) clears matching prepped RQ-20 config immediately.
			sent.clear();
			UavMissionScreen.clearAllSavedPlans();
			Sector0ClientMod.setLocalPreppedDroneConfig(EquipmentAssetRegistry.ID_RQ20_PUMA, true, "", 0, false);
			ClientWorldState world = new ClientWorldState();
			MissionController ctrl = new MissionController(
				world, new SatelliteTileCache(), sent::add, new ArtilleryStrategicCamera(),
				-1, UavMissionScreen.MODE_UAV_STRIKE, () -> true
			);
			ctrl.activateStrategicCamera(0.0, 64.0, 0.0);
			ctrl.plan().setTarget(180.0, 64.0, -220.0);
			assertTrue(ctrl.executePrimaryAction());
			assertEquals(1, sent.size());
			UavLaunchOrder order = (UavLaunchOrder) sent.getFirst();
			assertEquals(0, order.launcherId());
			assertNull(Sector0ClientMod.localPreppedDroneId(), "UavMissionScreen Puma hand-launch must clear localPreppedDroneId immediately");

			// 5) Cross-drone safety: hand-launching Puma while FPV is prepped preserves FPV prep (matching server).
			sent.clear();
			Sector0ClientMod.setLocalPreppedDroneConfig(
				EquipmentAssetRegistry.ID_FPV_QUAD_10, true, EquipmentAssetRegistry.ID_PG7VL_WARHEAD, 1, false
			);
			Sector0Keybinds.sendHandLaunchPumaAndClearPrep(eye, look, sent::add);
			assertEquals(EquipmentAssetRegistry.ID_FPV_QUAD_10, Sector0ClientMod.localPreppedDroneId(),
				"launching Puma must not clear unrelated prepped FPV config");

			// 6) Shahed waypoint-only route promotes final clicked WP exclusively to targetPos (no duplicate trailing WP).
			var shahedPlan = new UavMissionScreen.UavMissionPlan(UavAssetRegistry.ID_SHAHED_136);
			shahedPlan.addWaypoint(120.0, -80.0, 140.0f);
			shahedPlan.addWaypoint(320.0, -240.0, 140.0f);
			shahedPlan.addWaypoint(500.0, -400.0, 140.0f);
			UavLaunchOrder shahedOrder = shahedPlan.buildLaunchOrder(42, 65.0);
			assertEquals(500.0, shahedOrder.targetPos()[0], 1e-3);
			assertEquals(65.0, shahedOrder.targetPos()[1], 1e-3);
			assertEquals(-400.0, shahedOrder.targetPos()[2], 1e-3);
			assertEquals(2, shahedOrder.waypoints().size(),
				"Last clicked WP must become targetPos rather than duplicating the final route waypoint");
		} finally {
			Sector0ClientMod.clearLocalPreppedDroneConfig();
			UavMissionScreen.clearAllSavedPlans();
		}
	}
}

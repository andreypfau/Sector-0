package com.sector0.client.radio;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleRigSolver;
import com.sector0.client.model.VehicleRigSolver.RigPose;
import com.sector0.client.model.VehicleSpec.CabRadioDef;
import com.sector0.client.model.VehicleSpec.CabRadioStyle;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.EwJammerRadioSync;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.protocol.Sector0Messages.RadioStateSync;
import com.sector0.client.protocol.Sector0Messages.VehicleSpawn;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.radio.EquipmentAssetRegistry.EquipmentAssets;
import com.sector0.client.radio.RadioInteractionResolver.InteractFAction;
import com.sector0.client.radio.RadioInteractionResolver.InteractFResolution;
import com.sector0.client.radio.RadioInteractionResolver.RightClickAction;
import com.sector0.client.radio.RadioInteractionResolver.RightClickResolution;
import com.sector0.client.radio.RadioInteractionResolver.ScreenAnchor;
import com.sector0.client.radio.RadioInteractionResolver.VehicleMountHit;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.OptionalDouble;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;

class RadioInteractionResolverTest {
	@Test
	void enforcesFiveTierPriorityMatrixAroundGradAndHimarsCabDoors() {
		// Disabled / incapacitated player -> NONE regardless of context.
		assertEquals(
			RightClickAction.NONE,
			RadioInteractionResolver.resolveRightClick(true, false, false, -1, false, EquipmentAssetRegistry.ID_TACTICAL_RADIO, 12).action()
		);
		assertEquals(
			InteractFAction.NONE,
			RadioInteractionResolver.resolveInteractF(true, false, EquipmentAssetRegistry.ID_EW_JAMMER_DOME, true, 7, true, 12).action()
		);

		// Tier 1: FIRST_PERSON_CAB aiming at cab radio_panel beats held item & optics toggle.
		RightClickResolution tier1Hit = RadioInteractionResolver.resolveRightClick(
			false, true, true, 42, true, EquipmentAssetRegistry.ID_TACTICAL_RADIO, -1
		);
		assertEquals(RightClickAction.OPEN_VEHICLE_RADIO, tier1Hit.action());
		assertEquals(42, tier1Hit.vehicleId());

		// Seated but NOT aiming at radio_panel -> normal optics toggle fallback (even if radio is selected).
		RightClickResolution seatedMiss = RadioInteractionResolver.resolveRightClick(
			false, true, true, 42, false, EquipmentAssetRegistry.ID_TACTICAL_RADIO, -1
		);
		assertEquals(RightClickAction.FALLBACK_VANILLA_OR_VEHICLE, seatedMiss.action());

		// Tier 2: Unseated holding ew_jammer_dome:
		// ПКМ always opens carried EW config (never boards open cab door), F attaches to vehicle or places on ground (never opens cab door!).
		RightClickResolution tier2Rmb = RadioInteractionResolver.resolveRightClick(
			false, false, false, -1, false, EquipmentAssetRegistry.ID_EW_JAMMER_DOME, 99
		);
		assertEquals(RightClickAction.OPEN_CARRIED_EW_CONFIG, tier2Rmb.action());

		InteractFResolution tier2Attach = RadioInteractionResolver.resolveInteractF(
			false, false, EquipmentAssetRegistry.ID_EW_JAMMER_DOME, true, 15, true, 99
		);
		assertEquals(InteractFAction.ATTACH_EW_TO_VEHICLE, tier2Attach.action());
		assertEquals(15, tier2Attach.vehicleId());

		InteractFResolution tier2Ground = RadioInteractionResolver.resolveInteractF(
			false, false, EquipmentAssetRegistry.ID_EW_JAMMER_DOME, false, -1, true, 99
		);
		assertEquals(InteractFAction.PLACE_EW_ON_GROUND, tier2Ground.action());

		InteractFResolution tier2NoSurfaceStillBlocksDoor = RadioInteractionResolver.resolveInteractF(
			false, false, EquipmentAssetRegistry.ID_EW_JAMMER_DOME, false, -1, false, -1
		);
		assertEquals(InteractFAction.NONE, tier2NoSurfaceStillBlocksDoor.action());

		// Tier 3: Unseated holding tactical_radio:
		// ПКМ opens TacticalRadioScreen (beats open cab door ПКМ), F still picks up aimed world jammer first, otherwise falls back to cab doors!
		RightClickResolution tier3Rmb = RadioInteractionResolver.resolveRightClick(
			false, false, false, -1, false, EquipmentAssetRegistry.ID_TACTICAL_RADIO, 55
		);
		assertEquals(RightClickAction.OPEN_TACTICAL_RADIO, tier3Rmb.action());

		InteractFResolution tier3FWorldJammer = RadioInteractionResolver.resolveInteractF(
			false, false, EquipmentAssetRegistry.ID_TACTICAL_RADIO, false, -1, false, 55
		);
		assertEquals(InteractFAction.PICKUP_WORLD_EW, tier3FWorldJammer.action());
		assertEquals(55, tier3FWorldJammer.jammerId());

		InteractFResolution tier3FDoor = RadioInteractionResolver.resolveInteractF(
			false, false, EquipmentAssetRegistry.ID_TACTICAL_RADIO, false, -1, false, -1
		);
		assertEquals(InteractFAction.FALLBACK_CAB_DOORS, tier3FDoor.action());

		// Tier 4: Unseated with empty/other slot aiming directly at deployed/mounted jammer beats cab door!
		RightClickResolution tier4Rmb = RadioInteractionResolver.resolveRightClick(
			false, false, false, -1, false, null, 77
		);
		assertEquals(RightClickAction.OPEN_WORLD_EW_CONFIG, tier4Rmb.action());
		assertEquals(77, tier4Rmb.jammerId());

		InteractFResolution tier4F = RadioInteractionResolver.resolveInteractF(
			false, false, null, false, -1, false, 77
		);
		assertEquals(InteractFAction.PICKUP_WORLD_EW, tier4F.action());
		assertEquals(77, tier4F.jammerId());

		// Tier 5: Default fallback.
		assertEquals(
			RightClickAction.FALLBACK_VANILLA_OR_VEHICLE,
			RadioInteractionResolver.resolveRightClick(false, false, false, -1, false, null, -1).action()
		);
		assertEquals(
			InteractFAction.FALLBACK_CAB_DOORS,
			RadioInteractionResolver.resolveInteractF(false, false, null, false, -1, false, -1).action()
		);
	}

	@Test
	void raycastsGradAndHimarsCabRadioPanelWithinReachAndRejectsMissesOrThirdPerson() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		for (String specId : new String[] {"bm21_grad", "m142_himars"}) {
			VehicleAssets va = assets.get(specId);
			CabRadioDef cabRadio = va.spec().cabRadio();
			assertNotNull(cabRadio, specId + " must define cab_radio");

			Map<String, Matrix4f> hullBones = VehicleRigSolver.solveHullLocalBones(va.geo(), va.spec(), RigPose.rest());
			InterpolatedVehiclePose pose = new InterpolatedVehiclePose(
				10.0, 64.0, -20.0, new Quaternionf(),
				new float[0], new float[0], 0.0f, 0.0f, hullBones
			);

			double[] panelWorld = pose.toWorldPoint(cabRadio.panelBone(), cabRadio.centerU(), 2.0f);
			// Driver sits behind the dashboard (+Z relative to panel in cab), looking toward -Z at panelWorld.
			double eyeX = panelWorld[0];
			double eyeY = panelWorld[1] + 0.02;
			double eyeZ = panelWorld[2] + 0.90;
			Vector3f toPanel = new Vector3f(
				(float) (panelWorld[0] - eyeX),
				(float) (panelWorld[1] - eyeY),
				(float) (panelWorld[2] - eyeZ)
			).normalize();

			OptionalDouble hit = RadioInteractionResolver.raycastCabRadioPanel(
				eyeX, eyeY, eyeZ, toPanel.x, toPanel.y, toPanel.z, true, pose, va.spec()
			);
			assertTrue(hit.isPresent(), specId + " direct look at radio_panel must hit");
			assertTrue(hit.getAsDouble() <= RadioInteractionResolver.CAB_RADIO_MAX_DIST_M);

			// Looking straight up / away misses cleanly.
			OptionalDouble miss = RadioInteractionResolver.raycastCabRadioPanel(
				eyeX, eyeY, eyeZ, 0.0, 1.0, 0.0, true, pose, va.spec()
			);
			assertTrue(miss.isEmpty(), specId + " looking away must miss");

			// Outside FIRST_PERSON_CAB (e.g. 3rd-person cam) must never match cab panel.
			OptionalDouble thirdPerson = RadioInteractionResolver.raycastCabRadioPanel(
				eyeX, eyeY, eyeZ, toPanel.x, toPanel.y, toPanel.z, false, pose, va.spec()
			);
			assertTrue(thirdPerson.isEmpty(), "non-FIRST_PERSON_CAB must never highlight/hit cab radio panel");

			// Too far (> 2.6 m) misses even when aimed directly at panel.
			OptionalDouble tooFar = RadioInteractionResolver.raycastCabRadioPanel(
				eyeX, eyeY, eyeZ + 3.5, toPanel.x, toPanel.y, toPanel.z, true, pose, va.spec()
			);
			assertTrue(tooFar.isEmpty(), specId + " beyond 2.6m must not hit");
		}
	}

	@Test
	void clampsCabRadioAnchorInsideViewportWithSafeFallbackBehindCamera() {
		Matrix4f viewProj = new Matrix4f().perspective((float) Math.toRadians(70.0), 16.0f / 9.0f, 0.05f, 1000.0f);

		// Center in front of camera at z = -1.2 m -> near screen center, reasonable scale.
		ScreenAnchor center = RadioInteractionResolver.projectCabRadioAnchor(
			new Vector3f(0.0f, 0.0f, -1.2f), 0.22f, viewProj, 640, 360
		);
		assertEquals(0.50f, center.xNorm(), 0.02f);
		assertEquals(0.50f, center.yNorm(), 0.02f);
		assertTrue(center.scale() >= 0.10f && center.scale() <= 0.35f);

		// Extreme corner offset -> clamped strictly inside [0.08, 0.92] and scale in [0.10, 0.35].
		ScreenAnchor extreme = RadioInteractionResolver.projectCabRadioAnchor(
			new Vector3f(50.0f, -50.0f, -0.5f), 5.0f, viewProj, 640, 360
		);
		assertTrue(extreme.xNorm() >= 0.08f && extreme.xNorm() <= 0.92f);
		assertTrue(extreme.yNorm() >= 0.08f && extreme.yNorm() <= 0.92f);
		assertTrue(extreme.scale() >= 0.10f && extreme.scale() <= 0.35f);

		// Behind camera (+Z) or non-finite -> exact deterministic safe fallback (0.50, 0.68, 0.16).
		ScreenAnchor behind = RadioInteractionResolver.projectCabRadioAnchor(
			new Vector3f(0.0f, 0.0f, 2.0f), 0.2f, viewProj, 640, 360
		);
		assertEquals(0.50f, behind.xNorm(), 1e-4f);
		assertEquals(0.68f, behind.yNorm(), 1e-4f);
		assertEquals(0.16f, behind.scale(), 1e-4f);

		ScreenAnchor nanAnchor = RadioInteractionResolver.projectCabRadioAnchor(
			new Vector3f(Float.NaN, 0.0f, -1.0f), 0.2f, viewProj, 640, 360
		);
		assertEquals(0.50f, nanAnchor.xNorm(), 1e-4f);
		assertEquals(0.68f, nanAnchor.yNorm(), 1e-4f);
		assertEquals(0.16f, nanAnchor.scale(), 1e-4f);
	}

	@Test
	void autoClosesCabRadioOnSeatExitVehicleSwitchOrKnockoutAndDetectsJammerObb() {
		assertFalse(RadioInteractionResolver.shouldAutoCloseCabRadio(true, 10, 10, false));
		assertTrue(RadioInteractionResolver.shouldAutoCloseCabRadio(false, 10, 10, false), "seat exit must auto-close");
		assertTrue(RadioInteractionResolver.shouldAutoCloseCabRadio(true, 10, 11, false), "vehicle switch must auto-close");
		assertTrue(RadioInteractionResolver.shouldAutoCloseCabRadio(true, 10, -1, false), "missing current vehicle must auto-close");
		assertTrue(RadioInteractionResolver.shouldAutoCloseCabRadio(true, 10, 10, true), "vehicle KO must auto-close");

		// Deployed jammer OBB hit check (mirrors server 0.62 x 0.46 x 0.62 m OBB).
		EwJammerEntry groundJammer = new EwJammerEntry(
			7, 100, 1, RadioClientState.PLACEMENT_GROUND_DEPLOYED, true, RadioClientState.JAM_MODE_RADIO_NARROW,
			88_000, 500, new double[] {5.0, 64.0, -5.0}, 0.0f, 0, "", new float[3], new float[] {0, 1, 0},
			200.0f, 1.0f, 1.0f, false
		);
		OptionalDouble jamHit = RadioInteractionResolver.raycastJammerObb(
			5.0, 64.23, -3.2, 0.0, 0.0, -1.0, groundJammer, RadioInteractionResolver.EW_WORLD_INTERACT_MAX_DIST_M
		);
		assertTrue(jamHit.isPresent());
		assertTrue(jamHit.getAsDouble() <= 1.6);

		// Carried or destroyed jammer must NOT be interactable in world.
		EwJammerEntry destroyedJammer = new EwJammerEntry(
			8, 100, 1, RadioClientState.PLACEMENT_GROUND_DEPLOYED, false, RadioClientState.JAM_MODE_UAV_ONLY,
			88_000, 500, new double[] {5.0, 64.0, -5.0}, 0.0f, 0, "", new float[3], new float[] {0, 1, 0},
			55.0f, 0.0f, 0.0f, true
		);
		assertTrue(RadioInteractionResolver.raycastJammerObb(
			5.0, 64.23, -3.2, 0.0, 0.0, -1.0, destroyedJammer, 3.2
		).isEmpty());
	}

	@Test
	void loadsEquipmentModelsAndInteractiveBonesCleanly() {
		EquipmentAssetRegistry registry = new EquipmentAssetRegistry();
		EquipmentAssets radio = registry.get(EquipmentAssetRegistry.ID_TACTICAL_RADIO);
		EquipmentAssets jammer = registry.get(EquipmentAssetRegistry.ID_EW_JAMMER_DOME);

		assertEquals(13, radio.geo().bones().size());
		for (String bone : List.of(
			"root", "body", "screen_glass", "led_status", "antenna",
			"knob_freq", "knob_vol", "btn_power_side", "btn_ptt_side",
			"btn_step_minus", "btn_step_plus", "btn_scan", "btn_squelch"
		)) {
			assertTrue(radio.geo().findBone(bone).isPresent(), "missing tactical_radio bone: " + bone);
		}

		assertEquals(9, jammer.geo().bones().size());
		for (String bone : List.of(
			"root", "chassis", "mag_base", "handle", "led_status",
			"dome_fl", "dome_fr", "dome_rl", "dome_rr"
		)) {
			assertTrue(jammer.geo().findBone(bone).isPresent(), "missing ew_jammer_dome bone: " + bone);
		}
	}

	@Test
	void raycastsVehicleMountSurfaceWithinRangeAndEnforcesLimitAndKnockoutGuards() {
		VehicleAssetRegistry vehicleAssets = new VehicleAssetRegistry();
		ClientWorldState world = new ClientWorldState();
		long nowMs = 1_000L;
		long nowNs = 1_000_000_000L;
		world.apply(new VehicleSpawn(11, "bm21_grad", new double[] {0.0, 64.0, 0.0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f), nowMs, nowNs);
		world.apply(new VehicleSpawn(12, "m1a2_sepv3_abrams", new double[] {20.0, 64.0, 0.0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f), nowMs, nowNs);

		RadioClientState radio = new RadioClientState();

		// Look downward/forward onto bm21_grad cab roof / hood within <= 3.8 m -> valid mount hit.
		Optional<VehicleMountHit> gradHitOpt = RadioInteractionResolver.raycastVehicleMountSurface(
			0.0, 68.5, -2.5,
			0.0, -1.0, 0.0,
			world, vehicleAssets, radio, nowNs,
			RadioInteractionResolver.EW_MOUNT_MAX_DIST_M,
			Double.POSITIVE_INFINITY
		);
		assertTrue(gradHitOpt.isPresent(), "standing above bm21_grad within 3.8m must yield magnetic mount surface");
		VehicleMountHit gradHit = gradHitOpt.get();
		assertEquals(11, gradHit.vehicleId());
		assertTrue(gradHit.distanceM() <= RadioInteractionResolver.EW_MOUNT_MAX_DIST_M);
		assertTrue(gradHit.worldNormal()[1] >= -0.3f);

		// Verify bone-local inverse parity with InterpolatedVehiclePose.toWorldPoint/toWorldMatrix.
		InterpolatedVehiclePose gradPose = Sector0WorldRenderer.interpolatePoseNs(
			world.vehicle(11).orElseThrow(), vehicleAssets.get("bm21_grad"), nowNs
		);
		double[] roundTrip = gradPose.toWorldPoint(gradHit.attachBone(), gradHit.attachLocalPosGeo(), 0.0f);
		assertEquals(gradHit.worldPos()[0], roundTrip[0], 1e-3);
		assertEquals(gradHit.worldPos()[1], roundTrip[1], 1e-3);
		assertEquals(gradHit.worldPos()[2], roundTrip[2], 1e-3);

		Matrix4f worldMat = gradPose.toWorldMatrix(gradHit.attachBone());
		Matrix4f camRelMat = gradPose.toCameraRelativeMatrix(gradHit.attachBone(), 2.0, 60.0, -3.0);
		Vector3f ptFromWorldMat = worldMat.transformPosition(
			new Vector3f(gradHit.attachLocalPosGeo()[0], gradHit.attachLocalPosGeo()[1], gradHit.attachLocalPosGeo()[2])
		);
		Vector3f ptFromCamMat = camRelMat.transformPosition(
			new Vector3f(gradHit.attachLocalPosGeo()[0], gradHit.attachLocalPosGeo()[1], gradHit.attachLocalPosGeo()[2])
		);
		assertEquals(gradHit.worldPos()[0], ptFromWorldMat.x, 1e-3);
		assertEquals(gradHit.worldPos()[1] - 60.0, ptFromCamMat.y, 1e-3);

		// Also hits rotated turret roof on M1A2 Abrams cleanly.
		Optional<VehicleMountHit> abramsHit = RadioInteractionResolver.raycastVehicleMountSurface(
			20.0, 68.5, 0.0,
			0.0, -1.0, 0.0,
			world, vehicleAssets, radio, nowNs,
			RadioInteractionResolver.EW_MOUNT_MAX_DIST_M,
			Double.POSITIVE_INFINITY
		);
		assertTrue(abramsHit.isPresent(), "standing above m1a2_sepv3_abrams within 3.8m must hit hull/turret armor");
		assertEquals(12, abramsHit.get().vehicleId());

		// Beyond 3.8 m OR blocked by closer terrain -> empty.
		assertTrue(RadioInteractionResolver.raycastVehicleMountSurface(
			0.0, 72.0, -2.5, 0.0, -1.0, 0.0,
			world, vehicleAssets, radio, nowNs,
			RadioInteractionResolver.EW_MOUNT_MAX_DIST_M,
			Double.POSITIVE_INFINITY
		).isEmpty(), "target beyond 3.8m must not show placement preview");

		// Already carrying 2 active mounted jammers on vehicle 11 -> rejected.
		radio.onServerMessage(new EwJammerRadioSync(List.of(
			new EwJammerEntry(1, 10, 1, RadioClientState.PLACEMENT_VEHICLE_MOUNTED, true, 0, 88_000, 500,
				new double[] {0, 66, 0}, 0f, 11, "cab", new float[3], new float[] {0, 1, 0}, 60f, -1f, 1f, false),
			new EwJammerEntry(2, 10, 1, RadioClientState.PLACEMENT_VEHICLE_MOUNTED, true, 0, 88_000, 500,
				new double[] {0, 66, -1}, 0f, 11, "cab", new float[3], new float[] {0, 1, 0}, 60f, -1f, 1f, false)
		)));
		assertTrue(RadioInteractionResolver.raycastVehicleMountSurface(
			0.0, 68.5, -2.5, 0.0, -1.0, 0.0,
			world, vehicleAssets, radio, nowNs,
			RadioInteractionResolver.EW_MOUNT_MAX_DIST_M,
			Double.POSITIVE_INFINITY
		).isEmpty(), "vehicle with 2 mounted jammers must reject 3rd mount preview");

		// Interpolated mounted jammer tracks vehicle movement rigidly.
		EwJammerEntry rawMounted = new EwJammerEntry(
			5, 10, 1, RadioClientState.PLACEMENT_VEHICLE_MOUNTED, true, 1, 88_000, 500,
			new double[] {0, 0, 0}, 0f, 12, abramsHit.get().attachBone(),
			abramsHit.get().attachLocalPosGeo(), abramsHit.get().attachLocalNormalGeo(),
			200f, -1f, 1f, false
		);
		EwJammerEntry syncedMounted = RadioInteractionResolver.resolveInterpolatedJammerEntry(rawMounted, world, vehicleAssets, nowNs);
		assertEquals(abramsHit.get().worldPos()[0], syncedMounted.pos()[0], 1e-3);
		assertEquals(abramsHit.get().worldPos()[1], syncedMounted.pos()[1], 1e-3);

		// Knocked-out vehicle rejects mounting preview.
		world.apply(new VehicleState(
			12, 1, new double[] {20.0, 64.0, 0.0}, new float[3], 0f, 0f, 0f, 0f, 0f, 0f, 0f,
			(byte) 1, 0f, new float[0], new float[0], 0f, 0f, 0f, 0f, new float[0],
			Optional.empty(), 0f, Optional.empty(),
			Sector0Flags.FLAG_KNOCKED_OUT, 0, 0, 0, 0, 0, 0, List.of(),
			0, new int[0], new int[0], new int[0], new float[0], 0, 0f, Optional.empty()
		), nowMs + 50L, nowNs + 50_000_000L);
		assertTrue(RadioInteractionResolver.raycastVehicleMountSurface(
			20.0, 68.5, 0.0, 0.0, -1.0, 0.0,
			world, vehicleAssets, radio, nowNs + 50_000_000L,
			RadioInteractionResolver.EW_MOUNT_MAX_DIST_M,
			Double.POSITIVE_INFINITY
		).isEmpty(), "knocked-out vehicle must reject magnetic EW mounting");
	}

	@Test
	void computesLedColorsAndInwardTacticalRadioButtonMotionsCleanly() {
		// Tactical radio LED states
		assertEquals(0xFF282D30, EquipmentWorldRenderer.tacticalRadioLedArgb(false, true, true, true, 0L));
		assertEquals(0xFFFF342A, EquipmentWorldRenderer.tacticalRadioLedArgb(true, true, false, false, 0L));
		assertEquals(0xFF5CFF84, EquipmentWorldRenderer.tacticalRadioLedArgb(true, false, true, false, 0L));
		assertEquals(0xFF2EC858, EquipmentWorldRenderer.tacticalRadioLedArgb(true, false, false, false, 0L));
		assertEquals(0xFFFF9820, EquipmentWorldRenderer.tacticalRadioLedArgb(true, true, false, true, 0L));
		assertEquals(0xFF643408, EquipmentWorldRenderer.tacticalRadioLedArgb(true, true, false, true, 180L));

		// EW jammer LED states (off/destroyed, UAV cyan, RadioNarrow green, RadioWide pulsing orange-red)
		assertEquals(0xFF24282C, EquipmentWorldRenderer.ewJammerLedArgb(false, RadioClientState.JAM_MODE_UAV_ONLY, false, 0L));
		assertEquals(0xFF24282C, EquipmentWorldRenderer.ewJammerLedArgb(true, RadioClientState.JAM_MODE_UAV_ONLY, true, 0L));
		assertEquals(0xFF38D4FF, EquipmentWorldRenderer.ewJammerLedArgb(true, RadioClientState.JAM_MODE_UAV_ONLY, false, 0L));
		assertEquals(0xFF3EE86C, EquipmentWorldRenderer.ewJammerLedArgb(true, RadioClientState.JAM_MODE_RADIO_NARROW, false, 0L));
		int widePeak = EquipmentWorldRenderer.ewJammerLedArgb(true, RadioClientState.JAM_MODE_RADIO_WIDE, false, 114L);
		assertTrue(((widePeak >>> 16) & 0xFF) > 200, "RadioWide active LED must pulse bright red-orange");

		// Cab radio style LEDs
		assertEquals(0xFF242628, EquipmentWorldRenderer.cabRadioLedArgb(false, CabRadioStyle.RU_ANALOG_AMBER, true, 0L));
		assertEquals(0xFFFFB238, EquipmentWorldRenderer.cabRadioLedArgb(true, CabRadioStyle.RU_ANALOG_AMBER, false, 0L));
		assertEquals(0xFF54F278, EquipmentWorldRenderer.cabRadioLedArgb(true, CabRadioStyle.USA_TACTICAL_GREEN, false, 0L));
		assertEquals(0xFF56DCF2, EquipmentWorldRenderer.cabRadioLedArgb(true, CabRadioStyle.USA_TACTICAL_GREEN, true, 0L));

		// Side buttons move INWARD toward radio centerline X = 0 when powered/PTT active under X-mirror diag(-1/u, 1/u, 1/u).
		EquipmentAssets radioAssets = new EquipmentAssetRegistry().get(EquipmentAssetRegistry.ID_TACTICAL_RADIO);
		RadioClientState rs = new RadioClientState();
		rs.onServerMessage(new RadioStateSync(true, false, 47_300, 0.75f, true, false, false, List.of(), List.of()));
		Map<String, Matrix4f> offMats = EquipmentWorldRenderer.resolveEquipmentBones(
			radioAssets.geo(), radioAssets.unitsPerMeter(), EquipmentWorldRenderer.buildLocalTacticalRadioMotions(rs, 100L)
		);
		rs.onServerMessage(new RadioStateSync(true, true, 88_000, 0.90f, true, true, false, List.of(), List.of()));
		Map<String, Matrix4f> onMats = EquipmentWorldRenderer.resolveEquipmentBones(
			radioAssets.geo(), radioAssets.unitsPerMeter(), EquipmentWorldRenderer.buildLocalTacticalRadioMotions(rs, 200L)
		);

		float[] powerPivot = radioAssets.geo().findBone("btn_power_side").orElseThrow().pivot();
		float[] pttPivot = radioAssets.geo().findBone("btn_ptt_side").orElseThrow().pivot();
		Vector3f powerOff = offMats.get("btn_power_side").transformPosition(new Vector3f(powerPivot));
		Vector3f powerOn = onMats.get("btn_power_side").transformPosition(new Vector3f(powerPivot));
		Vector3f pttOff = offMats.get("btn_ptt_side").transformPosition(new Vector3f(pttPivot));
		Vector3f pttOn = onMats.get("btn_ptt_side").transformPosition(new Vector3f(pttPivot));
		assertTrue(Math.abs(powerOn.x) < Math.abs(powerOff.x), "btn_power_side press must retract inward toward centerline");
		assertTrue(Math.abs(pttOn.x) < Math.abs(pttOff.x), "btn_ptt_side press must retract inward toward centerline");

		// Surface orientation normal maps local +Y onto target normal without NaNs (including inverted ceiling normal).
		Quaternionf upTilt = EquipmentWorldRenderer.orientationFromNormalAndYaw(0.0f, -1.0f, 0.0f, 0.5f);
		Vector3f transformedUp = upTilt.transform(new Vector3f(0.0f, 1.0f, 0.0f));
		assertTrue(transformedUp.isFinite());
		assertEquals(-1.0f, transformedUp.y, 1e-4f);
	}

	@Test
	void suppressesPlacementSilhouetteWhenOccludedByWallOrPlayerIncapacitated() {
		VehicleAssetRegistry vehicleAssets = new VehicleAssetRegistry();
		ClientWorldState world = new ClientWorldState();
		long nowMs = 1_000L;
		long nowNs = 1_000_000_000L;
		world.apply(new VehicleSpawn(21, "bm21_grad", new double[] {0.0, 64.0, 0.0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f), nowMs, nowNs);
		RadioClientState radio = new RadioClientState();

		// Unobstructed alive player looking downward from y = 68.5 onto bm21_grad cab/hood (~2.1 m away).
		world.apply(new MedicalState(77, LifeStateKind.ALIVE, 100.0f, 1.0f, 0.0f, List.of()), nowMs, nowNs);
		assertFalse(RadioInteractionResolver.isIncapacitated(world, 77));

		Optional<VehicleMountHit> clearHit = RadioInteractionResolver.resolvePlacementSilhouette(
			false,
			RadioInteractionResolver.isIncapacitated(world, 77),
			EquipmentAssetRegistry.ID_EW_JAMMER_DOME,
			0.0, 68.5, -2.5,
			0.0, -1.0, 0.0,
			world, vehicleAssets, radio, nowNs,
			Double.POSITIVE_INFINITY
		);
		assertTrue(clearHit.isPresent(), "alive unobstructed player holding EW jammer must see placement silhouette");
		double hitDist = clearHit.get().distanceM();

		// Solid wall strictly behind the vehicle (hitDist + 0.5 m) still allows preview.
		assertTrue(RadioInteractionResolver.resolvePlacementSilhouette(
			false, false, EquipmentAssetRegistry.ID_EW_JAMMER_DOME,
			0.0, 68.5, -2.5, 0.0, -1.0, 0.0,
			world, vehicleAssets, radio, nowNs, hitDist + 0.5
		).isPresent(), "wall behind vehicle must not suppress silhouette");

		// Solid wall strictly in front of vehicle (hitDist - 0.5 m) or touching eye (0.0 m) suppresses silhouette.
		assertTrue(RadioInteractionResolver.resolvePlacementSilhouette(
			false, false, EquipmentAssetRegistry.ID_EW_JAMMER_DOME,
			0.0, 68.5, -2.5, 0.0, -1.0, 0.0,
			world, vehicleAssets, radio, nowNs, Math.max(0.25, hitDist - 0.5)
		).isEmpty(), "wall closer than vehicle surface must suppress EW placement silhouette");
		assertTrue(RadioInteractionResolver.resolvePlacementSilhouette(
			false, false, EquipmentAssetRegistry.ID_EW_JAMMER_DOME,
			0.0, 68.5, -2.5, 0.0, -1.0, 0.0,
			world, vehicleAssets, radio, nowNs, 0.0
		).isEmpty(), "zero-distance collider block must suppress EW placement silhouette");

		// Downed / Dead player never sees placement silhouette even with unobstructed LOS.
		world.apply(new MedicalState(77, LifeStateKind.DOWNED, 25.0f, 0.3f, 0.0f, List.of()), nowMs + 50L, nowNs + 50_000_000L);
		assertTrue(RadioInteractionResolver.isIncapacitated(world, 77));
		assertTrue(RadioInteractionResolver.resolvePlacementSilhouette(
			false,
			RadioInteractionResolver.isIncapacitated(world, 77),
			EquipmentAssetRegistry.ID_EW_JAMMER_DOME,
			0.0, 68.5, -2.5, 0.0, -1.0, 0.0,
			world, vehicleAssets, radio, nowNs + 50_000_000L, Double.POSITIVE_INFINITY
		).isEmpty(), "downed player must never see magnetic EW placement silhouette");

		world.apply(new MedicalState(77, LifeStateKind.DEAD, 0.0f, 0.0f, 0.0f, List.of()), nowMs + 100L, nowNs + 100_000_000L);
		assertTrue(RadioInteractionResolver.isIncapacitated(world, 77));
		assertTrue(RadioInteractionResolver.resolvePlacementSilhouette(
			false,
			RadioInteractionResolver.isIncapacitated(world, 77),
			EquipmentAssetRegistry.ID_EW_JAMMER_DOME,
			0.0, 68.5, -2.5, 0.0, -1.0, 0.0,
			world, vehicleAssets, radio, nowNs + 100_000_000L, Double.POSITIVE_INFINITY
		).isEmpty(), "dead player must never see magnetic EW placement silhouette");
	}
}

package com.sector0.client.radio;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.mojang.blaze3d.vertex.PoseStack;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.model.OrdnanceAssetRegistry;
import com.sector0.client.model.OrdnanceAssetRegistry.OrdnanceAssets;
import com.sector0.client.protocol.Sector0Messages.GrenadeEvent;
import com.sector0.client.radio.EquipmentAssetRegistry.EquipmentAssets;
import com.sector0.client.radio.EquipmentWorldRenderer.BoneMotion;
import com.sector0.client.radio.EquipmentWorldRenderer.GrenadeSpoonDebris;
import com.sector0.client.uav.UavAssetRegistry;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.function.BooleanSupplier;
import net.minecraft.client.renderer.SubmitNodeStorage;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix4f;
import org.joml.Vector3f;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.Test;

class UavEquipmentPoseTest {

	@AfterEach
	void resetHooks() {
		EquipmentWorldRenderer.clearEphemeralState();
		Sector0ClientMod.setUavCameraOrMissionActiveSupplier(() -> false);
	}

	@Test
	void loadsNewOperatorEquipmentModelsAndRegistersAllSector0ItemIds() {
		EquipmentAssetRegistry registry = new EquipmentAssetRegistry();

		for (String id : List.of(
			EquipmentAssetRegistry.ID_UAV_TABLET,
			EquipmentAssetRegistry.ID_FPV_CONTROLLER,
			EquipmentAssetRegistry.ID_FPV_GOGGLES,
			EquipmentAssetRegistry.ID_MAVIC_RC
		)) {
			assertTrue(EquipmentAssetRegistry.isSupportedEquipmentModelId(id), "expected equipment model: " + id);
			assertTrue(EquipmentAssetRegistry.isSector0ItemId(id), "expected Sector-0 item ID: " + id);
			EquipmentAssets assets = registry.get(id);
			assertEquals(id, assets.id());
			assertEquals("sector0:equipment_models/" + id + "/" + id + ".png", assets.textureId().toString());
			assertEquals(EquipmentAssetRegistry.EQUIPMENT_UNITS_PER_METER, assets.unitsPerMeter(), 1e-4f);
		}

		EquipmentAssets tablet = registry.get(EquipmentAssetRegistry.ID_UAV_TABLET);
		assertTrue(tablet.geo().findBone("screen").isPresent());
		assertTrue(tablet.geo().findBone("ant_left").isPresent());
		assertTrue(tablet.geo().findBone("ant_right").isPresent());

		EquipmentAssets fpvCtrl = registry.get(EquipmentAssetRegistry.ID_FPV_CONTROLLER);
		assertTrue(fpvCtrl.geo().findBone("stick_left").isPresent());
		assertTrue(fpvCtrl.geo().findBone("stick_right").isPresent());
		assertTrue(fpvCtrl.geo().findBone("screen").isPresent());

		EquipmentAssets goggles = registry.get(EquipmentAssetRegistry.ID_FPV_GOGGLES);
		assertTrue(goggles.geo().findBone("visor").isPresent());
		assertTrue(goggles.geo().findBone("strap").isPresent());
		assertTrue(goggles.geo().findBone("ant_patch").isPresent());
		assertTrue(goggles.geo().findBone("ant_omni").isPresent());

		EquipmentAssets mavicRc = registry.get(EquipmentAssetRegistry.ID_MAVIC_RC);
		assertTrue(mavicRc.geo().findBone("stick_left").isPresent());
		assertTrue(mavicRc.geo().findBone("stick_right").isPresent());
		assertTrue(mavicRc.geo().findBone("screen").isPresent());

		for (String itemId : List.of(
			EquipmentAssetRegistry.ID_TACTICAL_RADIO,
			EquipmentAssetRegistry.ID_EW_JAMMER_DOME,
			EquipmentAssetRegistry.ID_UAV_TABLET,
			EquipmentAssetRegistry.ID_FPV_CONTROLLER,
			EquipmentAssetRegistry.ID_FPV_GOGGLES,
			EquipmentAssetRegistry.ID_MAVIC_RC,
			EquipmentAssetRegistry.ID_M67_GRENADE,
			EquipmentAssetRegistry.ID_F1_GRENADE,
			EquipmentAssetRegistry.ID_RQ20_PUMA,
			EquipmentAssetRegistry.ID_FPV_QUAD_10,
			EquipmentAssetRegistry.ID_MAVIC_3T,
			EquipmentAssetRegistry.ID_SHAHED_LAUNCHER_RAIL,
			EquipmentAssetRegistry.ID_LANCET_3_CATAPULT,
			EquipmentAssetRegistry.ID_PG7VL_WARHEAD,
			EquipmentAssetRegistry.ID_OG7V_WARHEAD,
			EquipmentAssetRegistry.ID_FIBER_SPOOL_MODULE,
			EquipmentAssetRegistry.ID_VOG_17_DROP,
			EquipmentAssetRegistry.ID_HEDP_DROP_MUN,
			EquipmentAssetRegistry.ID_UAV_BATTERY
		)) {
			assertTrue(EquipmentAssetRegistry.isSector0ItemId(itemId), "missing Sector-0 item ID: " + itemId);
		}
		assertFalse(EquipmentAssetRegistry.isSupportedEquipmentModelId(EquipmentAssetRegistry.ID_UAV_BATTERY));
		assertFalse(EquipmentAssetRegistry.isSector0ItemId("minecraft:diamond_sword"));
	}

	@Test
	void computesControllerStickTiltAnglesAndBoneTransformsAcrossFullRange() {
		float maxTiltRad = (float) Math.toRadians(EquipmentWorldRenderer.CONTROLLER_STICK_MAX_TILT_DEG);
		assertTrue(maxTiltRad > 0.2f && maxTiltRad < 0.6f);

		assertEquals(0.0f, EquipmentWorldRenderer.computeStickTiltRad(0.0f), 1e-5f);
		assertEquals(-maxTiltRad, EquipmentWorldRenderer.computeStickTiltRad(-1.0f), 1e-5f);
		assertEquals(maxTiltRad, EquipmentWorldRenderer.computeStickTiltRad(1.0f), 1e-5f);
		assertEquals(maxTiltRad, EquipmentWorldRenderer.computeStickTiltRad(3.5f), 1e-5f);
		assertEquals(-maxTiltRad, EquipmentWorldRenderer.computeStickTiltRad(-3.5f), 1e-5f);
		assertEquals(0.0f, EquipmentWorldRenderer.computeStickTiltRad(Float.NaN), 1e-5f);

		EquipmentAssetRegistry registry = new EquipmentAssetRegistry();
		for (String ctrlId : List.of(EquipmentAssetRegistry.ID_FPV_CONTROLLER, EquipmentAssetRegistry.ID_MAVIC_RC)) {
			EquipmentAssets assets = registry.get(ctrlId);
			float[] leftPivot = assets.geo().findBone("stick_left").orElseThrow().pivot();
			float[] rightPivot = assets.geo().findBone("stick_right").orElseThrow().pivot();
			Vector3f leftTipGeo = new Vector3f(leftPivot[0], leftPivot[1], leftPivot[2] - 1.5f);
			Vector3f rightTipGeo = new Vector3f(rightPivot[0], rightPivot[1], rightPivot[2] - 1.5f);

			Map<String, Matrix4f> neutralMats = EquipmentWorldRenderer.resolveEquipmentBones(
				assets.geo(), assets.unitsPerMeter(), EquipmentWorldRenderer.buildControllerMotions(0.0f, 0.0f, 0.0f, 0.0f)
			);
			Map<String, Matrix4f> tiltedMats = EquipmentWorldRenderer.resolveEquipmentBones(
				assets.geo(), assets.unitsPerMeter(), EquipmentWorldRenderer.buildControllerMotions(-1.0f, 1.0f, 1.0f, -1.0f)
			);

			Vector3f leftTipNeutral = neutralMats.get("stick_left").transformPosition(new Vector3f(leftTipGeo));
			Vector3f leftTipTilted = tiltedMats.get("stick_left").transformPosition(new Vector3f(leftTipGeo));
			Vector3f rightTipNeutral = neutralMats.get("stick_right").transformPosition(new Vector3f(rightTipGeo));
			Vector3f rightTipTilted = tiltedMats.get("stick_right").transformPosition(new Vector3f(rightTipGeo));

			assertTrue(leftTipTilted.y > leftTipNeutral.y + 0.01f, ctrlId + " stick_left +Y input must tilt tip upward");
			assertTrue(rightTipTilted.y < rightTipNeutral.y - 0.01f, ctrlId + " stick_right -Y input must tilt tip downward");
			// After YP 180° in 1P view, viewX = -modelX: left input (-1) -> +modelX -> -viewX (left); right input (+1) -> -modelX -> +viewX (right).
			assertTrue(leftTipTilted.x > leftTipNeutral.x + 0.01f, ctrlId + " stick_left -X input must tilt toward left side of screen");
			assertTrue(rightTipTilted.x < rightTipNeutral.x - 0.01f, ctrlId + " stick_right +X input must tilt toward right side of screen");
		}

		EquipmentWorldRenderer.setControllerStickInput(0.5f, -0.5f, -0.25f, 0.75f);
		float[] stored = EquipmentWorldRenderer.controllerStickInput();
		assertEquals(0.5f, stored[0], 1e-4f);
		assertEquals(-0.5f, stored[1], 1e-4f);
		assertEquals(-0.25f, stored[2], 1e-4f);
		assertEquals(0.75f, stored[3], 1e-4f);
	}

	@Test
	void rotatesFpvGogglesVisorMinus32DegOnForeheadVsZeroDegOverEyes() {
		assertEquals(-32.0f, EquipmentWorldRenderer.computeFpvGogglesVisorPitchDeg(false), 1e-4f);
		assertEquals(0.0f, EquipmentWorldRenderer.computeFpvGogglesVisorPitchDeg(true), 1e-4f);

		EquipmentAssets goggles = new EquipmentAssetRegistry().get(EquipmentAssetRegistry.ID_FPV_GOGGLES);
		Map<String, Matrix4f> idleMats = EquipmentWorldRenderer.resolveEquipmentBones(
			goggles.geo(), goggles.unitsPerMeter(), EquipmentWorldRenderer.buildFpvGogglesMotions(-32.0f)
		);
		Map<String, Matrix4f> liveMats = EquipmentWorldRenderer.resolveEquipmentBones(
			goggles.geo(), goggles.unitsPerMeter(), EquipmentWorldRenderer.buildFpvGogglesMotions(0.0f)
		);

		Vector3f visorFrontGeo = new Vector3f(0.0f, 2.2f, -3.9f);
		Vector3f idleFront = idleMats.get("visor").transformPosition(new Vector3f(visorFrontGeo));
		Vector3f liveFront = liveMats.get("visor").transformPosition(new Vector3f(visorFrontGeo));
		assertTrue(
			idleFront.y > liveFront.y + 0.05f,
			"goggles visor pitched -32 deg must sit higher on forehead than 0 deg over eyes"
		);

		// Child antenna bone inherits visor pitch rotation cleanly.
		Vector3f patchIdle = idleMats.get("ant_patch").transformPosition(new Vector3f(2.2f, 5.0f, -3.1f));
		Vector3f patchLive = liveMats.get("ant_patch").transformPosition(new Vector3f(2.2f, 5.0f, -3.1f));
		assertTrue(patchIdle.z > patchLive.z + 0.02f, "child ant_patch must tilt backward with visor at -32 deg");

		assertFalse(EquipmentWorldRenderer.isLocalFpvGogglesLowered());
		EquipmentWorldRenderer.setLocalFpvGogglesLowered(true);
		assertTrue(EquipmentWorldRenderer.isLocalFpvGogglesLowered());
	}

	@Test
	void animatesGrenadePinPullOver042sHidesSpoonAndSpawnsSpinningDebris() {
		assertEquals(0.0f, EquipmentWorldRenderer.computeGrenadePinPullProgress(0.0f), 1e-5f);
		assertEquals(0.5f, EquipmentWorldRenderer.computeGrenadePinPullProgress(0.21f), 1e-3f);
		assertEquals(1.0f, EquipmentWorldRenderer.computeGrenadePinPullProgress(0.42f), 1e-5f);
		assertEquals(1.0f, EquipmentWorldRenderer.computeGrenadePinPullProgress(1.0f), 1e-5f);

		OrdnanceAssetRegistry ordReg = OrdnanceAssetRegistry.shared();
		for (String grenadeId : List.of(
			EquipmentAssetRegistry.ID_M67_GRENADE,
			EquipmentAssetRegistry.ID_F1_GRENADE
		)) {
			OrdnanceAssets assets = ordReg.tryGet(grenadeId).orElseThrow();
			float[] pinPivot = assets.geo().findBone("pin_ring").orElseThrow().pivot();

			Map<String, BoneMotion> startMotions = EquipmentWorldRenderer.buildGrenadeHandMotions(
				EquipmentWorldRenderer.computeGrenadePinPullProgress(0.0f)
			);
			Map<String, BoneMotion> endMotions = EquipmentWorldRenderer.buildGrenadeHandMotions(
				EquipmentWorldRenderer.computeGrenadePinPullProgress(0.42f)
			);
			Map<String, Matrix4f> startBones = EquipmentWorldRenderer.resolveEquipmentBones(
				assets.geo(), assets.meta().unitsPerMeter(), startMotions
			);
			Map<String, Matrix4f> endBones = EquipmentWorldRenderer.resolveEquipmentBones(
				assets.geo(), assets.meta().unitsPerMeter(), endMotions
			);

			Vector3f pinStart = startBones.get("pin_ring").transformPosition(new Vector3f(pinPivot));
			Vector3f pinEnd = endBones.get("pin_ring").transformPosition(new Vector3f(pinPivot));
			float pullDistM = pinEnd.distance(pinStart);
			assertTrue(pullDistM > 0.25f, grenadeId + " pin_ring must slide cleanly outward at t=0.42s, got " + pullDistM);
		}

		Set<String> intactHidden = EquipmentWorldRenderer.computeHiddenGrenadeHandBones(false);
		assertFalse(intactHidden.contains("safety_spoon"));
		Set<String> poppedHidden = EquipmentWorldRenderer.computeHiddenGrenadeHandBones(true);
		assertTrue(poppedHidden.contains("safety_spoon"));

		assertTrue(EquipmentWorldRenderer.activeGrenadeSpoonDebris().isEmpty());
		EquipmentWorldRenderer.setLocalGrenadeHandState(EquipmentAssetRegistry.ID_M67_GRENADE, 1.0f, true);
		assertEquals(1, EquipmentWorldRenderer.activeGrenadeSpoonDebris().size(), "spoonPopped must spawn 3D spoon debris");
		// Repeating same spoonPopped=true frame must not duplicate debris.
		EquipmentWorldRenderer.setLocalGrenadeHandState(EquipmentAssetRegistry.ID_M67_GRENADE, 1.0f, true);
		assertEquals(1, EquipmentWorldRenderer.activeGrenadeSpoonDebris().size());

		GrenadeSpoonDebris debris = EquipmentWorldRenderer.activeGrenadeSpoonDebris().get(0);
		double initialY = debris.y();
		float initialRotZ = debris.rotZRad();
		EquipmentWorldRenderer.tickEffects(0.25f, (x, y, z) -> false);
		assertTrue(debris.y() < initialY, "spoon debris must fall under gravity");
		assertTrue(Math.abs(debris.rotZRad() - initialRotZ) > 0.2f, "spoon debris must spin in flight");

		SubmitNodeStorage storage = new SubmitNodeStorage();
		EquipmentWorldRenderer.renderSpoonDebris(storage, new PoseStack(), new Vec3(0.0, 1.5, 2.0), 0.5f, false, null);
		assertFalse(storage.getSubmitsPerOrder().isEmpty(), "spoon debris must submit safety_spoon geometry");

		// Remote player SpoonPopped event also spawns spinning 3D spoon debris.
		EquipmentWorldRenderer.onGrenadeEvent(new GrenadeEvent(
			99, 42, EquipmentAssetRegistry.ID_F1_GRENADE, 1,
			new double[] {5.0, 65.0, -4.0}, new float[] {0.0f, 0.0f, -1.0f}, new float[] {0.0f, 1.0f, 0.0f}, 3.6f
		), 1000L);
		assertEquals(2, EquipmentWorldRenderer.activeGrenadeSpoonDebris().size());
	}

	@Test
	void hidesFirstPersonHandsWhenUavCameraOrMissionScreenActiveAndValidatesLauncherGroundTargets() {
		assertFalse(Sector0ClientMod.isUavCameraOrMissionActive());
		assertFalse(EquipmentWorldRenderer.shouldHideFirstPersonHands(false, false, false));
		assertTrue(EquipmentWorldRenderer.shouldHideFirstPersonHands(false, false, true));
		assertTrue(EquipmentWorldRenderer.shouldHideFirstPersonHands(true, false, false));
		assertTrue(EquipmentWorldRenderer.shouldHideFirstPersonHands(false, true, false));

		BooleanSupplier active = () -> true;
		Sector0ClientMod.setUavCameraOrMissionActiveSupplier(active);
		assertTrue(Sector0ClientMod.isUavCameraOrMissionActive());
		assertTrue(EquipmentWorldRenderer.shouldHideFirstPersonHands());

		assertTrue(EquipmentWorldRenderer.isValidLauncherGroundTarget(
			EquipmentAssetRegistry.ID_SHAHED_LAUNCHER_RAIL, true, 2.4, 1.0
		));
		assertFalse(EquipmentWorldRenderer.isValidLauncherGroundTarget(
			EquipmentAssetRegistry.ID_SHAHED_LAUNCHER_RAIL, true, 2.4, 0.0
		), "vertical wall must reject launcher placement silhouette");
		assertFalse(EquipmentWorldRenderer.isValidLauncherGroundTarget(
			EquipmentAssetRegistry.ID_LANCET_3_CATAPULT, true, 4.8, 1.0
		), "ground beyond interact range must reject launcher silhouette");
		assertTrue(UavAssetRegistry.shared().tryGet(EquipmentAssetRegistry.ID_SHAHED_LAUNCHER_RAIL).isPresent());
		assertTrue(UavAssetRegistry.shared().tryGet(EquipmentAssetRegistry.ID_LANCET_3_CATAPULT).isPresent());
	}
}

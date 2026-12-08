package com.sector0.client.radio;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.mojang.blaze3d.vertex.PoseStack;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalAssetRegistry.MedicalModelAssets;
import com.sector0.client.medical.MedicalPoseAnimator.ProvisionLoopController;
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
		Matrix4f firstPersonViewYaw = new Matrix4f().rotateY((float) Math.PI);
		for (String ctrlId : List.of(EquipmentAssetRegistry.ID_FPV_CONTROLLER, EquipmentAssetRegistry.ID_MAVIC_RC)) {
			EquipmentAssets assets = registry.get(ctrlId);
			float[] stickRightPivot = assets.geo().findBone("stick_right").orElseThrow().pivot();
			float[] stickLeftPivot = assets.geo().findBone("stick_left").orElseThrow().pivot();
			// Both sticks protrude along -Z_geo; 1P view (Axis.YP 180°) maps geo -X ("stick_right") to screen-left (x < 0)
			// and geo +X ("stick_left") to screen-right (x > 0).
			Vector3f screenLeftTipGeo = new Vector3f(stickRightPivot[0], stickRightPivot[1], stickRightPivot[2] - 1.5f);
			Vector3f screenRightTipGeo = new Vector3f(stickLeftPivot[0], stickLeftPivot[1], stickLeftPivot[2] - 1.5f);

			Map<String, Matrix4f> neutralMats = EquipmentWorldRenderer.resolveEquipmentBones(
				assets.geo(), assets.unitsPerMeter(), EquipmentWorldRenderer.buildControllerMotions(0.0f, 0.0f, 0.0f, 0.0f)
			);
			Map<String, Matrix4f> leftOnlyMats = EquipmentWorldRenderer.resolveEquipmentBones(
				assets.geo(), assets.unitsPerMeter(), EquipmentWorldRenderer.buildControllerMotions(-1.0f, 1.0f, 0.0f, 0.0f)
			);
			Map<String, Matrix4f> rightOnlyMats = EquipmentWorldRenderer.resolveEquipmentBones(
				assets.geo(), assets.unitsPerMeter(), EquipmentWorldRenderer.buildControllerMotions(0.0f, 0.0f, 1.0f, -1.0f)
			);

			Vector3f leftStickNeutral1P = firstPersonViewYaw.transformPosition(
				neutralMats.get("stick_right").transformPosition(new Vector3f(screenLeftTipGeo))
			);
			Vector3f rightStickNeutral1P = firstPersonViewYaw.transformPosition(
				neutralMats.get("stick_left").transformPosition(new Vector3f(screenRightTipGeo))
			);
			assertTrue(leftStickNeutral1P.x < -0.05f, ctrlId + " screen-left stick must sit at x < 0 in 1P view");
			assertTrue(rightStickNeutral1P.x > 0.05f, ctrlId + " screen-right stick must sit at x > 0 in 1P view");

			Vector3f leftDriven1P = firstPersonViewYaw.transformPosition(
				leftOnlyMats.get("stick_right").transformPosition(new Vector3f(screenLeftTipGeo))
			);
			Vector3f rightStationary1P = firstPersonViewYaw.transformPosition(
				leftOnlyMats.get("stick_left").transformPosition(new Vector3f(screenRightTipGeo))
			);
			assertTrue(leftDriven1P.x < leftStickNeutral1P.x - 0.01f, ctrlId + " left input -1 must tilt screen-left stick left (more negative x)");
			assertTrue(leftDriven1P.y > leftStickNeutral1P.y + 0.01f, ctrlId + " left input +1 must tilt screen-left stick upward");
			assertEquals(0.0f, rightStationary1P.distance(rightStickNeutral1P), 1e-5f, ctrlId + " left input must not move screen-right stick");

			Vector3f rightDriven1P = firstPersonViewYaw.transformPosition(
				rightOnlyMats.get("stick_left").transformPosition(new Vector3f(screenRightTipGeo))
			);
			Vector3f leftStationary1P = firstPersonViewYaw.transformPosition(
				rightOnlyMats.get("stick_right").transformPosition(new Vector3f(screenLeftTipGeo))
			);
			assertTrue(rightDriven1P.x > rightStickNeutral1P.x + 0.01f, ctrlId + " right input +1 must tilt screen-right stick right (more positive x)");
			assertTrue(rightDriven1P.y < rightStickNeutral1P.y - 0.01f, ctrlId + " right input -1 must tilt screen-right stick downward");
			assertEquals(0.0f, leftStationary1P.distance(leftStickNeutral1P), 1e-5f, ctrlId + " right input must not move screen-left stick");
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

	@Test
	void resolvesDominantTwoHandedItemAcrossMainArmOffhandAndDualHandCases() {
		// Right-handed main hand 2H (alone or with 1H offhand).
		assertEquals(
			EquipmentAssetRegistry.ID_FPV_CONTROLLER,
			EquipmentWorldRenderer.resolveDominantTwoHandedItem(EquipmentAssetRegistry.ID_FPV_CONTROLLER, null, true)
		);
		assertEquals(
			EquipmentAssetRegistry.ID_UAV_TABLET,
			EquipmentWorldRenderer.resolveDominantTwoHandedItem(
				EquipmentAssetRegistry.ID_UAV_TABLET, EquipmentAssetRegistry.ID_TACTICAL_RADIO, true
			)
		);

		// Left-handed player (rightHanded=false): 2H in left main hand + 1H grenade in right offhand.
		assertEquals(
			EquipmentAssetRegistry.ID_UAV_TABLET,
			EquipmentWorldRenderer.resolveDominantTwoHandedItem(
				EquipmentAssetRegistry.ID_M67_GRENADE, EquipmentAssetRegistry.ID_UAV_TABLET, false
			)
		);

		// Right-handed 1H main + 2H offhand: 2H offhand must dominate rather than vanishing.
		assertEquals(
			EquipmentAssetRegistry.ID_MAVIC_RC,
			EquipmentWorldRenderer.resolveDominantTwoHandedItem(
				EquipmentAssetRegistry.ID_TACTICAL_RADIO, EquipmentAssetRegistry.ID_MAVIC_RC, true
			)
		);

		// Dual 2H items: prefer the player's main arm.
		assertEquals(
			EquipmentAssetRegistry.ID_UAV_TABLET,
			EquipmentWorldRenderer.resolveDominantTwoHandedItem(
				EquipmentAssetRegistry.ID_UAV_TABLET, EquipmentAssetRegistry.ID_FPV_CONTROLLER, true
			)
		);
		assertEquals(
			EquipmentAssetRegistry.ID_FPV_CONTROLLER,
			EquipmentWorldRenderer.resolveDominantTwoHandedItem(
				EquipmentAssetRegistry.ID_UAV_TABLET, EquipmentAssetRegistry.ID_FPV_CONTROLLER, false
			)
		);

		// Dual 1H items yield null so single-hand renderers handle both hands.
		assertNull(
			EquipmentWorldRenderer.resolveDominantTwoHandedItem(
				EquipmentAssetRegistry.ID_TACTICAL_RADIO, EquipmentAssetRegistry.ID_M67_GRENADE, true
			)
		);
		assertNull(EquipmentWorldRenderer.resolveDominantTwoHandedItem(null, null, false));
	}

	@Test
	void provisionSpoonHidesUntilHandEntersAndStaysLockedAlignedToOffHandGrip() {
		// Spoon must stay hidden in IDLE, OPENING, CLOSING, and early first-scoop CONSUMING before the off-hand brings it in.
		assertFalse(EquipmentWorldRenderer.isProvisionSpoonVisible(ProvisionLoopController.Phase.IDLE, 0, 0.0f));
		assertFalse(EquipmentWorldRenderer.isProvisionSpoonVisible(ProvisionLoopController.Phase.OPENING, 0, 0.95f));
		assertFalse(EquipmentWorldRenderer.isProvisionSpoonVisible(ProvisionLoopController.Phase.CLOSING, 1, 0.10f));
		assertFalse(EquipmentWorldRenderer.isProvisionSpoonVisible(ProvisionLoopController.Phase.CONSUMING, 0, 0.15f));
		assertTrue(EquipmentWorldRenderer.isProvisionSpoonVisible(ProvisionLoopController.Phase.CONSUMING, 0, 0.25f));
		assertTrue(EquipmentWorldRenderer.isProvisionSpoonVisible(ProvisionLoopController.Phase.CONSUMING, 1, 0.05f));

		BoneMotion hidden = EquipmentWorldRenderer.computeProvisionSpoonBoneMotion(
			BoneMotion.ZERO, ProvisionLoopController.Phase.CONSUMING, 0, 0.10f, 1.0f
		);
		assertEquals(0.0f, hidden.scaleX(), 1e-6f);

		BoneMotion aligned = EquipmentWorldRenderer.computeProvisionSpoonBoneMotion(
			new BoneMotion(0.0f, 2.0f, -1.8f, 0.8f, 0.0f, -0.2f),
			ProvisionLoopController.Phase.CONSUMING, 0, 0.65f, 1.0f
		);
		assertEquals(1.0f, aligned.scaleX(), 1e-5f);
		assertTrue(aligned.rotZRad() > 0.30f, "right-handed spoon handle must tilt toward left off-hand (+rotZ)");

		// Verify off-hand fist tracks the spoon handle throughout peak lift without getting detached by an old -0.18f Y clamp.
		MedicalAssetRegistry medReg = new MedicalAssetRegistry();
		for (String id : List.of(MedicalAssetRegistry.ID_TUSHONKA_CAN, MedicalAssetRegistry.ID_MRE_RATION)) {
			MedicalModelAssets med = medReg.getProvision(id);
			var clip = med.animations().findClip("eat_spoon_loop").orElseThrow();
			Map<String, BoneMotion> motions = new java.util.LinkedHashMap<>(clip.sampleAll(clip.lengthSec() * 0.70f));
			motions.remove("root");
			motions.put("spoon", EquipmentWorldRenderer.computeProvisionSpoonBoneMotion(
				motions.get("spoon"), ProvisionLoopController.Phase.CONSUMING, 1, 0.70f, 1.0f
			));
			Map<String, Matrix4f> boneMats = EquipmentWorldRenderer.resolveEquipmentBones(
				med.geo(), med.unitsPerMeter(), motions
			);
			Matrix4f itemCamMat = new Matrix4f()
				.translate(0.24f, -0.36f, -0.60f)
				.rotateY((float) Math.toRadians(156.0f))
				.rotateX((float) Math.toRadians(-10.0f))
				.rotateZ((float) Math.toRadians(-10.0f))
				.scale(1.0f, 1.0f, 1.0f);
			Vector3f fist = EquipmentWorldRenderer.resolveProvisionSpoonFistPos(
				itemCamMat, boneMats, id, 1.0f, new Vector3f(-0.34f, -0.58f, -0.60f)
			);
			Vector3f rawHandle = MedicalAssetRegistry.ID_MRE_RATION.equals(id)
				? new Vector3f(-0.62f, 4.42f, -0.03f)
				: new Vector3f(0.0f, 2.82f, 1.80f);
			boneMats.get("spoon").transformPosition(rawHandle);
			itemCamMat.transformPosition(rawHandle);
			assertTrue(fist.distance(rawHandle) < 0.03f,
				id + " off-hand fist must stay locked onto spoon handle at peak scoop lift, dist=" + fist.distance(rawHandle));
		}
	}
}

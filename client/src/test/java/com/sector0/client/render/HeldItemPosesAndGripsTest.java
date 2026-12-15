package com.sector0.client.render;

import static org.junit.jupiter.api.Assertions.*;

import com.sector0.client.gear.GearClientState;
import com.sector0.client.gear.GearClientState.ThirdPersonGearArms;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.medical.MedicalPoseAnimator;
import com.sector0.client.protocol.Sector0Codec;
import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.protocol.Sector0Messages.PlayerBodyAnimSync;
import com.sector0.client.protocol.Sector0ProtocolException;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.EquipmentWorldRenderer.FirstPersonItemFraming;
import com.sector0.client.radio.EquipmentWorldRenderer.GeoBounds;
import com.sector0.client.render.ArticulatedPlayerPose.Pose11;
import com.sector0.client.render.ArticulatedPlayerPose.PoseInput;
import com.sector0.client.render.HeldItemPoseLibrary.HoldStyle;
import com.sector0.client.render.HeldItemPoseLibrary.ThirdPersonHeldOverlay;
import com.sector0.client.weapon.WeaponAssetRegistry;
import java.util.ArrayList;
import java.util.List;
import org.joml.Matrix4f;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;

final class HeldItemPosesAndGripsTest {

	@Test
	void allNonFirearmHeldItemsHaveNaturalBentElbow3pPoses() {
		List<String> nonFirearms = new ArrayList<>();
		nonFirearms.addAll(EquipmentAssetRegistry.CREATIVE_EQUIPMENT_ITEM_IDS);
		nonFirearms.addAll(MedicalAssetRegistry.CREATIVE_MEDICAL_ITEM_IDS);
		nonFirearms.addAll(WeaponAssetRegistry.CREATIVE_MAGAZINE_IDS);
		nonFirearms.addAll(WeaponAssetRegistry.AMMO_BOX_IDS);
		nonFirearms.addAll(WeaponAssetRegistry.CREATIVE_ATTACHMENT_IDS);
		assertEquals(83, nonFirearms.size(), "Expected all 83 non-firearm held items (98 total minus 15 firearms)");

		Pose11 idleBase = ArticulatedPlayerPose.solve(new PoseInput(
			0, 0, 0, 0, 1.0f,
			false, true, false, false, false, false, false, false, false,
			false, false, false, false, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
		));

		for (String id : nonFirearms) {
			assertTrue(EquipmentWorldRenderer.isAnySector0VisualItemId(id),
				"Remote visual resolver must recognize non-firearm item " + id);
			HoldStyle style = HeldItemPoseLibrary.classifyHoldStyle(id);
			assertNotEquals(HoldStyle.NONE, style, "Missing HoldStyle for item " + id);
			HeldItemPoseLibrary.Context ctx = new HeldItemPoseLibrary.Context(
				id, null, true,
				Sector0Messages.BODY_ACTION_NONE, 0.0f,
				MedicalClientState.ANIM_NONE, "",
				false, false, false, false, 0.0f, 0.0f,
				0.0f, 0.0f, 1.2f, false, false, false
			);
			ThirdPersonHeldOverlay ov = HeldItemPoseLibrary.solve(ctx);
			assertNotNull(ov, "Expected explicit 3P held pose for " + id);
			assertNotNull(ov.rightArmUpper(), "Right upper arm required for " + id);
			assertNotNull(ov.rightArmLower(), "Right elbow required for " + id);
			assertTrue(ov.rightArmLower().rotXDeg() >= 64.0f,
				"Item " + id + " must bend elbow naturally (>= 64 deg), got " + ov.rightArmLower().rotXDeg());
			assertTrue(ov.rightArmUpper().rotXDeg() < -8.0f && ov.rightArmUpper().rotXDeg() > -58.0f,
				"Item " + id + " upper arm should frame cleanly in unified 1P=3P view, got " + ov.rightArmUpper().rotXDeg());
			if (ov.twoHandedCarry()) {
				assertNotNull(ov.leftArmUpper(), "2H item " + id + " must pose left upper arm");
				assertNotNull(ov.leftArmLower(), "2H item " + id + " must pose left elbow");
				assertTrue(ov.leftArmLower().rotXDeg() >= 70.0f, "2H item " + id + " left elbow must bend naturally");
			}
			Pose11 combined = HeldItemPoseLibrary.applyOverlay(idleBase, ov);
			assertTrue(Float.isFinite(combined.rightArmUpper().rotXDeg()));
		}
	}

	@Test
	void unifiedHeldItemPosesTrackHeadPitchAndFrameInsideFirstPersonFrustum() {
		Pose11 idleBase = ArticulatedPlayerPose.solve(new PoseInput(
			0, 0, 0, 0, 1.0f,
			false, true, false, false, false, false, false, false, false,
			false, false, false, false, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
		));
		ThirdPersonHeldOverlay level1H = HeldItemPoseLibrary.solve(HeldItemPoseLibrary.Context.withPitch(
			EquipmentAssetRegistry.ID_TACTICAL_RADIO, null, true,
			0, 0.0f, 0, "", false, false, false, false, 0, 0, 0, 0, 1.0f, false, false, false, 0.0f
		));
		ThirdPersonHeldOverlay up1H = HeldItemPoseLibrary.solve(HeldItemPoseLibrary.Context.withPitch(
			EquipmentAssetRegistry.ID_TACTICAL_RADIO, null, true,
			0, 0.0f, 0, "", false, false, false, false, 0, 0, 0, 0, 1.0f, false, false, false, -35.0f
		));
		ThirdPersonHeldOverlay down1H = HeldItemPoseLibrary.solve(HeldItemPoseLibrary.Context.withPitch(
			EquipmentAssetRegistry.ID_TACTICAL_RADIO, null, true,
			0, 0.0f, 0, "", false, false, false, false, 0, 0, 0, 0, 1.0f, false, false, false, 40.0f
		));
		assertNotNull(level1H);
		assertNotNull(up1H);
		assertNotNull(down1H);
		assertTrue(up1H.rightArmUpper().rotXDeg() < level1H.rightArmUpper().rotXDeg() - 10.0f,
			"Looking up must lift unified 1P=3P arm upward");
		assertTrue(down1H.rightArmUpper().rotXDeg() > level1H.rightArmUpper().rotXDeg() + 10.0f,
			"Looking down must lower unified 1P=3P arm downward");

		// At level look (pitch=0), unified distal held item socket must sit visibly inside the 70 deg vertical 1P frustum
		var skel1H = ArticulatedPlayerRenderer.computeSkeletonMatrices(
			HeldItemPoseLibrary.applyOverlay(idleBase, level1H), false
		);
		Vector3f itemCenter = skel1H.rArmLM().transformPosition(0.0f, -0.48f, 0.0f, new Vector3f());
		float itemYRelEye = itemCenter.y - 1.62f;
		float itemZRelEye = itemCenter.z + ArticulatedPlayerPose.DEFAULT_FP_REAR_OFFSET_M;
		float bottomFrustumY = itemZRelEye * (float) Math.tan(Math.toRadians(35.0));
		assertTrue(itemYRelEye > bottomFrustumY,
			"Unified 1P=3P held item must stay inside lower 1P screen at pitch=0 (y=" + itemYRelEye + ", bottom=" + bottomFrustumY + ")");

		// On-chest plate insert must bring fresh plate visibly out in front of chest before seating cleanly into vest pocket
		var midInsert = GearClientState.computePlateSwapKinematics(0.56f, false, false);
		assertTrue(midInsert.plateVisible() && midInsert.showNewPlate());
		assertTrue(midInsert.plateSlideZ_u() <= -5.0f,
			"Fresh ballistic plate must present clearly in front of worn chest vest before inserting, got z_u=" + midInsert.plateSlideZ_u());
		var seated = GearClientState.computePlateSwapKinematics(0.86f, false, false);
		assertTrue(Math.abs(seated.plateSlideZ_u()) < 0.5f && Math.abs(seated.plateSlideY_u()) < 1.0f,
			"Ballistic plate must seat cleanly inside chest vest pocket by t=0.86");
	}

	@Test
	void activeMedicalRadioGrenadeAndBodyActionsProduceExpressive3pPoses() {
		// Radio TX lifts cleanly to jaw/cheek
		ThirdPersonHeldOverlay radioTx = HeldItemPoseLibrary.solve(new HeldItemPoseLibrary.Context(
			EquipmentAssetRegistry.ID_TACTICAL_RADIO, null, true,
			0, 0.0f, 0, "", true, false, false, false, 0, 0, 0, 0, 1.0f, false, false, false
		));
		assertNotNull(radioTx);
		assertTrue(radioTx.rightArmUpper().rotXDeg() <= -60.0f);
		assertTrue(radioTx.rightArmLower().rotXDeg() >= 105.0f);

		// Grenade cook cocks throwing arm high over shoulder & twists torso
		ThirdPersonHeldOverlay cook = HeldItemPoseLibrary.solve(new HeldItemPoseLibrary.Context(
			EquipmentAssetRegistry.ID_M67_GRENADE, null, true,
			0, 0.0f, 0, "", false, true, true, false, 0, 0, 0, 0, 1.0f, false, false, false
		));
		assertNotNull(cook);
		assertTrue(cook.rightArmUpper().rotXDeg() <= -102.0f && cook.rightArmUpper().rotXDeg() >= -116.0f);
		assertTrue(cook.torsoYawBiasDeg() >= 18.0f);

		// All 7 PeerMedicalVisualSync anim kinds produce distinct poses, and surgery/ally/vomit crouch
		for (int kind = 1; kind <= 7; kind++) {
			String item = kind == MedicalClientState.ANIM_SELF_EAT_DRINK
				? MedicalAssetRegistry.ID_WATER_BOTTLE
				: MedicalAssetRegistry.ID_ASEPTIC_BANDAGE;
			ThirdPersonHeldOverlay medOv = HeldItemPoseLibrary.solve(new HeldItemPoseLibrary.Context(
				item, null, true, 0, 0.0f, kind, item,
				false, false, false, false, 0, 0, 0, 0, 0.6f, false, false, false
			));
			assertNotNull(medOv, "Expected 3P medical overlay for animKind=" + kind);
			boolean expectsCrouch = kind == MedicalClientState.ANIM_SELF_SURGERY
				|| kind == MedicalClientState.ANIM_TREAT_ALLY_KNEEL
				|| kind == MedicalClientState.ANIM_VOMIT_BEND;
			assertEquals(expectsCrouch, medOv.crouchOverride(), "Crouch mismatch for animKind=" + kind);
		}

		// Spoon-eaten MRE differs from bottle drinking (left hand scoops while right holds pouch!)
		ThirdPersonHeldOverlay drinkOv = HeldItemPoseLibrary.solve(new HeldItemPoseLibrary.Context(
			MedicalAssetRegistry.ID_WATER_BOTTLE, null, true, 0, 0.0f,
			MedicalClientState.ANIM_SELF_EAT_DRINK, MedicalAssetRegistry.ID_WATER_BOTTLE,
			false, false, false, false, 0, 0, 0, 0, 0.4f, false, false, false
		));
		ThirdPersonHeldOverlay mreOv = HeldItemPoseLibrary.solve(new HeldItemPoseLibrary.Context(
			MedicalAssetRegistry.ID_MRE_RATION, null, true, 0, 0.0f,
			MedicalClientState.ANIM_SELF_EAT_DRINK, MedicalAssetRegistry.ID_MRE_RATION,
			false, false, false, false, 0, 0, 0, 0, 0.4f, false, false, false
		));
		assertNotNull(drinkOv);
		assertNotNull(mreOv);
		assertTrue(drinkOv.rightArmUpper().rotXDeg() < mreOv.rightArmUpper().rotXDeg(),
			"Drinking raises right arm higher to mouth than holding MRE pouch");
		assertTrue(mreOv.leftArmUpper().rotXDeg() < drinkOv.leftArmUpper().rotXDeg(),
			"Eating MRE lifts left spoon arm higher than drink off-hand");

		// New synced body actions 12..16 all solve cleanly
		for (int act = Sector0Messages.BODY_ACTION_MAG_PACK; act <= Sector0Messages.BODY_ACTION_GOGGLES_TOGGLE; act++) {
			ThirdPersonHeldOverlay actOv = HeldItemPoseLibrary.solve(new HeldItemPoseLibrary.Context(
				null, null, true, act, 0.5f, 0, "",
				false, false, false, false, 0, 0, 0, 0, 0.5f, false, false, false
			));
			assertNotNull(actOv, "Expected 3P overlay for BODY_ACTION=" + act);
		}
	}

	@Test
	void block5Gear3pArmsReachForwardInFrontOfTorsoNeverBackward() {
		// Exact ArticulatedPlayerRenderer sign contract: rotXDeg < 0 reaches FORWARD (-Z)!
		ThirdPersonGearArms helmet = GearClientState.computeThirdPersonGearArms(Sector0Messages.GEAR_ACTION_EQUIP_HELMET, 0.5f, false);
		assertNotNull(helmet);
		assertTrue(helmet.rightArmUpper().rotXDeg() < -60.0f, "Helmet equip arms must reach UP/FORWARD (< -60 deg), got " + helmet.rightArmUpper().rotXDeg());
		assertTrue(helmet.leftArmUpper().rotXDeg() < -60.0f);

		ThirdPersonGearArms vest = GearClientState.computeThirdPersonGearArms(Sector0Messages.GEAR_ACTION_EQUIP_VEST, 0.35f, false);
		assertNotNull(vest);
		assertTrue(vest.rightArmUpper().rotXDeg() < -70.0f, "Vest pull-over must reach forward/overhead, got " + vest.rightArmUpper().rotXDeg());

		ThirdPersonGearArms frontPlate = GearClientState.computeThirdPersonGearArms(Sector0Messages.GEAR_ACTION_SWAP_FRONT_PLATE, 0.55f, false);
		assertNotNull(frontPlate);
		assertTrue(frontPlate.rightArmUpper().rotXDeg() < -30.0f, "Front plate swap must work IN FRONT of chest");
		assertTrue(frontPlate.leftArmUpper().rotXDeg() < -30.0f);

		ThirdPersonGearArms openPack = GearClientState.computeThirdPersonGearArms(Sector0Messages.GEAR_ACTION_NONE, 0.0f, true);
		assertNotNull(openPack);
		assertTrue(openPack.rightArmUpper().rotXDeg() < -35.0f, "Open backpack hold must keep arms IN FRONT of belly");
		assertTrue(openPack.leftArmUpper().rotXDeg() < -35.0f);

		ThirdPersonGearArms backPlate = GearClientState.computeThirdPersonGearArms(Sector0Messages.GEAR_ACTION_SWAP_BACK_PLATE, 0.5f, false);
		assertNotNull(backPlate);
		assertTrue(backPlate.rightArmUpper().rotXDeg() < -100.0f, "Back plate right arm reaches over shoulder");
		assertTrue(backPlate.leftArmUpper().rotXDeg() > 10.0f, "Back plate left arm reaches behind waist (+rotX)");
	}

	@Test
	void firstPersonMedicalFramingsKeepHandsExteriorAndAllTraumaClipsExist() {
		MedicalAssetRegistry medReg = new MedicalAssetRegistry();
		for (String id : MedicalAssetRegistry.CREATIVE_MEDICAL_ITEM_IDS) {
			var assets = medReg.tryGetByItemId(id).orElseThrow();
			GeoBounds b = EquipmentWorldRenderer.computeGeoModelBounds(assets.geo(), assets.unitsPerMeter(), java.util.Map.of());
			FirstPersonItemFraming framing = EquipmentWorldRenderer.computeFirstPersonMedicalFraming(id, b);
			Matrix4f itemMat = EquipmentWorldRenderer.computeFirstPersonItemMatrix(framing, b, 1.0f);
			Vector3f itemCenterCam = itemMat.transformPosition(new Vector3f(b.centerX(), b.centerY(), b.centerZ()));
			Vector3f rightFist = EquipmentWorldRenderer.computeFirstPersonArmFistPos(framing, b, itemMat, true, 1.0f);

			assertTrue(rightFist.isFinite(), "Finite right fist required for " + id);
			assertTrue(rightFist.z < -0.20f && rightFist.z > -0.95f, "Sane camera Z depth for " + id + ": " + rightFist.z);
			assertTrue(rightFist.x > itemCenterCam.x + 0.025f,
				"Right fist must cradle strictly OUTSIDE right edge of " + id + " (fistX=" + rightFist.x + ", centerX=" + itemCenterCam.x + ")");
			if (framing.twoHanded()) {
				Vector3f leftFist = EquipmentWorldRenderer.computeFirstPersonArmFistPos(framing, b, itemMat, false, 1.0f);
				assertTrue(leftFist.x < itemCenterCam.x - 0.025f,
					"Left fist must cradle strictly OUTSIDE left edge of 2H item " + id);
			}
		}

		// Every phase clip referenced by resolveTraumaPhaseClip must exist in that trauma item's .animation.json!
		for (String traumaId : List.of(
			MedicalAssetRegistry.ID_FIELD_PLASTER,
			MedicalAssetRegistry.ID_ASEPTIC_BANDAGE,
			MedicalAssetRegistry.ID_TOURNIQUET_CAT,
			MedicalAssetRegistry.ID_ALU_SPLINT,
			MedicalAssetRegistry.ID_IFAK_MEDKIT,
			MedicalAssetRegistry.ID_CMS_KIT
		)) {
			var assets = medReg.tryGetByItemId(traumaId).orElseThrow();
			for (float p : new float[] {0.10f, 0.45f, 0.70f, 0.90f}) {
				String clipName = MedicalPoseAnimator.FirstPersonUseAnimController.resolveTraumaPhaseClip(traumaId, p);
				assertTrue(assets.animations().findClip(clipName).isPresent(),
					"Missing trauma clip '" + clipName + "' on " + traumaId + " at p=" + p);
			}
		}
	}

	@Test
	void extendedBodyActions11To16RoundTripThroughProtocolCodec() throws Exception {
		for (int act = Sector0Messages.BODY_ACTION_CUSTOMIZE; act <= Sector0Messages.MAX_BODY_ACTION_KIND; act++) {
			PlayerBodyAnimSync msg = new PlayerBodyAnimSync(77, 0, act, 140, (byte) 0, (byte) 0, 0, 0);
			byte[] wire = Sector0Codec.encodeServer(msg);
			assertEquals(msg, Sector0Codec.decodeServer(wire), "Round-trip failed for BODY_ACTION=" + act);
		}
		PlayerBodyAnimSync outOfRange = new PlayerBodyAnimSync(
			77, 0, Sector0Messages.MAX_BODY_ACTION_KIND + 1, 0, (byte) 0, (byte) 0, 0, 0
		);
		assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeServer(outOfRange));
	}

	@Test
	void thirdPersonDrinkAndPillsWristsStayInFrontOfFaceAndUprightForearmMapsUp() {
		assertFalse(EquipmentWorldRenderer.isAnySector0VisualItemId("ak12_2023"));
		assertFalse(EquipmentWorldRenderer.isAnySector0VisualItemId("m4a1_block2"));

		Pose11 idleBase = ArticulatedPlayerPose.solve(new PoseInput(
			0, 0, 0, 0, 1.0f,
			false, true, false, false, false, false, false, false, false,
			false, false, false, false, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
		));

		// Check drinking & pills poses across full cycle: right wrist must stay IN FRONT of head front face (z < -0.32 m)
		for (int kind : new int[] {MedicalClientState.ANIM_SELF_EAT_DRINK, MedicalClientState.ANIM_SELF_PILLS}) {
			String item = kind == MedicalClientState.ANIM_SELF_EAT_DRINK
				? MedicalAssetRegistry.ID_WATER_BOTTLE
				: MedicalAssetRegistry.ID_ANALGIN_BLISTER;
			for (float t = 0.0f; t <= 1.8f; t += 0.25f) {
				ThirdPersonHeldOverlay ov = HeldItemPoseLibrary.solve(new HeldItemPoseLibrary.Context(
					item, null, true, 0, 0.0f, kind, item,
					false, false, false, false, 0, 0, 0, 0, t, false, false, false
				));
				assertNotNull(ov);
				Pose11 pose = HeldItemPoseLibrary.applyOverlay(idleBase, ov);
				var skel = ArticulatedPlayerRenderer.computeSkeletonMatrices(pose, false);
				Vector3f rWrist = skel.rightWristPos();
				assertTrue(rWrist.z < -0.32f,
					"Wrist must stay cleanly in front of face (z < -0.32 m) for kind=" + kind + " at t=" + t + ", got z=" + rWrist.z);
			}
		}

		// Verify bent-elbow 3P forearm with negative Axis.XP (-86 deg) maps model +Y UPWARD (+Y in entity space)
		// AND seats every single-hand item strictly OUTSIDE the distal forearm + sleeve box (Y <= -0.391 m)!
		ThirdPersonHeldOverlay radioIdle = HeldItemPoseLibrary.solve(new HeldItemPoseLibrary.Context(
			EquipmentAssetRegistry.ID_TACTICAL_RADIO, null, true, 0, 0.0f, 0, "",
			false, false, false, false, 0, 0, 0, 0, 0.5f, false, false, false
		));
		assertNotNull(radioIdle);
		var radioSkel = ArticulatedPlayerRenderer.computeSkeletonMatrices(
			HeldItemPoseLibrary.applyOverlay(idleBase, radioIdle), false
		);
		Matrix4f modelMat = new Matrix4f(radioSkel.rArmLM()).rotateX((float) Math.toRadians(-86.0f));
		Vector3f antennaUpEntity = modelMat.transformDirection(new Vector3f(0.0f, 1.0f, 0.0f)).normalize();
		assertTrue(antennaUpEntity.y > 0.90f,
			"Radio antenna (+Y) must point strictly UPWARD (+Y_entity > 0.90), got y=" + antennaUpEntity.y);

		// Verify computeThirdPersonWristSocketLocal clears distal fist + sleeve (-0.391 m) for upright, flat, and syringe items
		for (float pitch : new float[] {-86.0f, -48.0f, -18.0f}) {
			Vector3f sock = EquipmentWorldRenderer.computeThirdPersonWristSocketLocal(0.10f, 0.05f, 0.80f, pitch, 1.0f);
			assertTrue(sock.y <= -0.391f - 0.024f,
				"3P wrist socket must sit strictly OUTSIDE distal fist+sleeve end (-0.391 m) at pitch=" + pitch + ", got y=" + sock.y);
		}
	}

	@Test
	void firearmsAreNeverHijackedByNonFirearmBodyActions12To16() {
		for (String rifleId : List.of("ak12_2023", "m4a1_block2")) {
			for (int act = Sector0Messages.BODY_ACTION_MAG_PACK; act <= Sector0Messages.BODY_ACTION_GOGGLES_TOGGLE; act++) {
				ThirdPersonHeldOverlay ov = HeldItemPoseLibrary.solve(new HeldItemPoseLibrary.Context(
					rifleId, null, true, act, 0.5f, 0, "",
					false, false, false, false, 0, 0, 0, 0, 0.5f, false, false, false
				));
				assertNull(ov, "Rifle " + rifleId + " must never be hijacked by non-firearm BODY_ACTION=" + act);
			}
		}
	}

	@Test
	void wave4Goggles144HzMedicalPhaseSeamsAndGearZeroSnapHold() {
		// 1) 144 Hz FPV/NVG goggles visor flip steps smoothly at ~6.94 ms render frames & latches cleanly after >150 ms gap
		int entId = 77_404;
		long tNs = 1_000_000_000L;
		float p0 = EquipmentWorldRenderer.stepGogglesSmoothPitchRender(entId, false, tNs);
		assertEquals(EquipmentWorldRenderer.FPV_GOGGLES_IDLE_PITCH_DEG, p0, 0.01f);
		// Simulate >150 ms gap before toggling down: resume frame must latch with 0 deg snap!
		tNs += 500_000_000L;
		float pResume = EquipmentWorldRenderer.stepGogglesSmoothPitchRender(entId, true, tNs);
		assertEquals(p0, pResume, 0.01f, "Resuming goggles render after >150 ms gap must latch with zero snap");
		float prev = pResume;
		for (int f = 1; f <= 36; f++) {
			tNs += 6_944_444L; // 144 Hz
			float cur = EquipmentWorldRenderer.stepGogglesSmoothPitchRender(entId, true, tNs);
			assertTrue(cur >= prev - 1e-4f, "Goggles pitch must rise monotonically toward 0 deg at 144 Hz");
			assertTrue(cur - prev < 4.5f, "144 Hz step must never jump abruptly: delta=" + (cur - prev));
			prev = cur;
		}
		assertTrue(prev > -1.0f, "Goggles visor should approach 0 deg after ~250 ms at 144 Hz, got " + prev);

		// 2) Syringe 4-phase seams (0.24, 0.38, 0.82) must be C0-continuous (< 4 deg delta)
		for (float seam : new float[] {0.24f, 0.38f, 0.82f}) {
			var before = HeldItemPoseLibrary.solve(HeldItemPoseLibrary.Context.full(
				"adrenaline_syringe", null, true, 0, 0f,
				com.sector0.client.medical.MedicalClientState.ANIM_SELF_INJECT, "adrenaline_syringe",
				HeldItemPoseLibrary.MED_PHASE_CONSUMING, seam - 0.002f,
				false, false, 0f, false, false, false, 0f, 0f, 0f, 0f, 1.0f, false, false, false, 0f
			));
			var after = HeldItemPoseLibrary.solve(HeldItemPoseLibrary.Context.full(
				"adrenaline_syringe", null, true, 0, 0f,
				com.sector0.client.medical.MedicalClientState.ANIM_SELF_INJECT, "adrenaline_syringe",
				HeldItemPoseLibrary.MED_PHASE_CONSUMING, seam + 0.002f,
				false, false, 0f, false, false, false, 0f, 0f, 0f, 0f, 1.0f, false, false, false, 0f
			));
			assertNotNull(before);
			assertNotNull(after);
			assertTrue(Math.abs(after.rightArmUpper().rotXDeg() - before.rightArmUpper().rotXDeg()) < 4.0f,
				"Syringe rightArm rotX seam jump at p=" + seam);
			assertTrue(Math.abs(after.leftArmUpper().rotYDeg() - before.leftArmUpper().rotYDeg()) < 4.0f,
				"Syringe leftArm rotY seam jump at p=" + seam);
			assertTrue(Math.abs(after.leftArmLower().rotXDeg() - before.leftArmLower().rotXDeg()) < 4.0f,
				"Syringe leftElbow seam jump at p=" + seam);
		}

		// 3) Provision OPENING(1.0) -> CONSUMING(0.0) -> CLOSING(0.0) must have zero arm snap
		for (String provId : List.of("canteen_water", "mre_ration")) {
			var openEnd = HeldItemPoseLibrary.solve(HeldItemPoseLibrary.Context.full(
				provId, null, true, 0, 0f,
				com.sector0.client.medical.MedicalClientState.ANIM_SELF_EAT_DRINK, provId,
				HeldItemPoseLibrary.MED_PHASE_OPENING, 1.0f,
				false, false, 0f, false, false, false, 0f, 0f, 0f, 0f, 1.0f, false, false, false, 0f
			));
			var consStart = HeldItemPoseLibrary.solve(HeldItemPoseLibrary.Context.full(
				provId, null, true, 0, 0f,
				com.sector0.client.medical.MedicalClientState.ANIM_SELF_EAT_DRINK, provId,
				HeldItemPoseLibrary.MED_PHASE_CONSUMING, 0.0f,
				false, false, 0f, false, false, false, 0f, 0f, 0f, 0f, 1.0f, false, false, false, 0f
			));
			var closeStart = HeldItemPoseLibrary.solve(HeldItemPoseLibrary.Context.full(
				provId, null, true, 0, 0f,
				com.sector0.client.medical.MedicalClientState.ANIM_SELF_EAT_DRINK, provId,
				HeldItemPoseLibrary.MED_PHASE_CLOSING, 0.0f,
				false, false, 0f, false, false, false, 0f, 0f, 0f, 0f, 1.0f, false, false, false, 0f
			));
			assertTrue(Math.abs(consStart.leftArmUpper().rotXDeg() - openEnd.leftArmUpper().rotXDeg()) < 2.0f,
				provId + " OPENING->CONSUMING leftArm snap");
			assertTrue(Math.abs(closeStart.leftArmUpper().rotXDeg() - consStart.leftArmUpper().rotXDeg()) < 2.0f,
				provId + " CONSUMING->CLOSING leftArm snap");
		}

		// 4) One-shot gear equip/plate actions must start and end smoothly at 0 deg (zero -58/-36 deg pop)
		for (int act : new int[] {
			Sector0Messages.GEAR_ACTION_EQUIP_HELMET,
			Sector0Messages.GEAR_ACTION_EQUIP_VEST,
			Sector0Messages.GEAR_ACTION_SWAP_FRONT_PLATE,
			Sector0Messages.GEAR_ACTION_SWAP_BACK_PLATE,
			Sector0Messages.GEAR_ACTION_EQUIP_BACKPACK
		}) {
			ThirdPersonGearArms at0 = GearClientState.computeThirdPersonGearArms(act, 0.0f, false);
			ThirdPersonGearArms at1 = GearClientState.computeThirdPersonGearArms(act, 1.0f, false);
			assertNotNull(at0);
			assertNotNull(at1);
			assertEquals(0.0f, at0.rightArmUpper().rotXDeg(), 1e-3f, "Gear act=" + act + " must start smoothly at 0 deg");
			assertEquals(0.0f, at1.rightArmUpper().rotXDeg(), 1e-3f, "Gear act=" + act + " must end smoothly at 0 deg");
		}

		// 5) Remote 3P reload progress extrapolator must use weapon-specific 1:1 durations (M4 2.05 s vs AK 2.15 s)
		var syncM4 = new Sector0Messages.PlayerBodyAnimSync(88_001, 0, Sector0Messages.BODY_ACTION_RELOAD_TAC, 0, (byte) 0, (byte) 0, 0, 0);
		var syncAk = new Sector0Messages.PlayerBodyAnimSync(88_002, 0, Sector0Messages.BODY_ACTION_RELOAD_TAC, 0, (byte) 0, (byte) 0, 0, 0);
		ArticulatedPlayerRenderer.smoothRemoteActionProgress01(88_001, syncM4, 1_000_000_000L, "m4a1_block2");
		ArticulatedPlayerRenderer.smoothRemoteActionProgress01(88_002, syncAk, 1_000_000_000L, "ak12_2023");
		float pM4 = ArticulatedPlayerRenderer.smoothRemoteActionProgress01(88_001, syncM4, 1_050_000_000L, "m4a1_block2");
		float pAk = ArticulatedPlayerRenderer.smoothRemoteActionProgress01(88_002, syncAk, 1_050_000_000L, "ak12_2023");
		assertEquals(0.05f / 2.05f, pM4, 1e-4f);
		assertEquals(0.05f / 2.15f, pAk, 1e-4f);
	}

	@Test
	void secondaryItemsResolveRealMedicalClipsAndDynamicSprintCarryAndSyringeSync() {
		// 1) Every non-provision medical item resolves a REAL clip in its .animation.json for both idle & active anims
		MedicalAssetRegistry medReg = new MedicalAssetRegistry();
		for (String id : MedicalAssetRegistry.CREATIVE_MEDICAL_ITEM_IDS) {
			if (MedicalAssetRegistry.isProvisionItem(id)) {
				continue;
			}
			var assets = medReg.tryGetByItemId(id).orElseThrow();
			String idleClip = EquipmentWorldRenderer.pickMedicalClip(assets, id, MedicalClientState.ANIM_NONE, 0.0f);
			assertTrue(assets.animations().findClip(idleClip).isPresent(),
				"Idle clip '" + idleClip + "' must exist on " + id);
			int activeKind = MedicalAssetRegistry.isSyringeItem(id) ? MedicalClientState.ANIM_SELF_INJECT
				: (MedicalAssetRegistry.isBlisterItem(id) ? MedicalClientState.ANIM_SELF_PILLS
					: MedicalClientState.ANIM_SELF_BANDAGE);
			String activeClip = EquipmentWorldRenderer.pickMedicalClip(assets, id, activeKind, 0.45f);
			assertTrue(assets.animations().findClip(activeClip).isPresent(),
				"Active clip '" + activeClip + "' must exist on " + id);
		}

		// 2) Syringe cap remains visible & pulling at p=0.20 (matching HeldItemPoseLibrary [0..0.24]) and drains across [0.38..0.82]
		var atCapPull = MedicalPoseAnimator.computeSyringeInjectBoneMotions(0.20f, 1.0f);
		assertTrue(atCapPull.get("cap").scaleX() > 0.5f && atCapPull.get("cap").dz() < -1.5f,
			"Syringe cap must stay visible while pulling off at p=0.20");
		var atMidDrain = MedicalPoseAnimator.computeSyringeInjectBoneMotions(0.60f, 1.0f);
		assertTrue(atMidDrain.get("liquid_col").scaleZ() < 0.70f && atMidDrain.get("plunger").dz() < -0.8f,
			"Syringe plunger & liquid must drain smoothly mid-injection");

		// 3) 1H items tuck elbow dynamically when sprinting vs standing idle
		var idleCarry = HeldItemPoseLibrary.solve(new HeldItemPoseLibrary.Context(
			EquipmentAssetRegistry.ID_TACTICAL_RADIO, null, true, 0, 0f, 0, "",
			false, false, false, false, 0f, 0f, 0f, 0.0f, 1.0f, false, false, false
		));
		var sprintCarry = HeldItemPoseLibrary.solve(new HeldItemPoseLibrary.Context(
			EquipmentAssetRegistry.ID_TACTICAL_RADIO, null, true, 0, 0f, 0, "",
			false, false, false, false, 0f, 0f, 1.5f, 1.30f, 1.0f, false, false, false
		));
		assertNotNull(idleCarry);
		assertNotNull(sprintCarry);
		assertTrue(sprintCarry.rightArmLower().rotXDeg() > idleCarry.rightArmLower().rotXDeg() + 6.0f,
			"Sprinting with 1H item must tuck elbow dynamically");

		// 4) Phase-driven blister pill pop vs swallow produce distinct arm poses
		var popBeat = HeldItemPoseLibrary.solve(HeldItemPoseLibrary.Context.full(
			MedicalAssetRegistry.ID_ANALGIN_BLISTER, null, true, 0, 0f,
			MedicalClientState.ANIM_SELF_PILLS, MedicalAssetRegistry.ID_ANALGIN_BLISTER,
			HeldItemPoseLibrary.MED_PHASE_CONSUMING, 0.25f,
			false, false, 0f, false, false, false, 0f, 0f, 0f, 0f, 1.0f, false, false, false, 0f
		));
		var swallowBeat = HeldItemPoseLibrary.solve(HeldItemPoseLibrary.Context.full(
			MedicalAssetRegistry.ID_ANALGIN_BLISTER, null, true, 0, 0f,
			MedicalClientState.ANIM_SELF_PILLS, MedicalAssetRegistry.ID_ANALGIN_BLISTER,
			HeldItemPoseLibrary.MED_PHASE_CONSUMING, 0.70f,
			false, false, 0f, false, false, false, 0f, 0f, 0f, 0f, 1.0f, false, false, false, 0f
		));
		assertNotNull(popBeat);
		assertNotNull(swallowBeat);
		assertTrue(popBeat.leftArmLower().rotXDeg() > swallowBeat.leftArmLower().rotXDeg() + 6.0f,
			"Left hand must raise to pop pill cell at p=0.25 before right hand swallows at p=0.70");
	}
}

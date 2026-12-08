package com.sector0.client.medical;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.medical.MedicalAssetRegistry.MedicalModelAssets;
import com.sector0.client.medical.MedicalPoseAnimator.FirstPersonUseAnimController;
import com.sector0.client.medical.MedicalPoseAnimator.ProvisionLoopController;
import com.sector0.client.medical.MedicalPoseAnimator.ThirdPersonPose;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.ProvisionConsumeAction;
import com.sector0.client.radio.EquipmentWorldRenderer.BoneMotion;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import org.junit.jupiter.api.Test;

final class MedicalPoseAnimatorTest {
	@Test
	void provision_single_rmb_commits_one_portion_while_hold_loops_and_sprint_cancels() {
		List<ClientMessage> sent = new ArrayList<>();
		ProvisionLoopController ctrl = new ProvisionLoopController(sent::add);

		// Single click RMB: Start -> open (0.45 s) -> portion 1 (1.15 s) -> auto-close cleanly!
		assertTrue(ctrl.beginOrContinue(2, MedicalAssetRegistry.ID_WATER_BOTTLE, true, false, false));
		assertEquals(1, sent.size());
		assertEquals(MedicalClientState.PROV_START, ((ProvisionConsumeAction) sent.get(0)).action());

		// Release RMB immediately -> commits exactly 1 portion then finishes cleanly.
		for (int i = 0; i < 40; i++) {
			ctrl.tick(0.05f, false, false, false, false);
		}
		assertFalse(ctrl.isActive(), "single RMB click must stop after 1 portion");
		long commitCount = sent.stream()
			.filter(ProvisionConsumeAction.class::isInstance)
			.map(ProvisionConsumeAction.class::cast)
			.filter(m -> m.action() == MedicalClientState.PROV_COMMIT_PORTION)
			.count();
		assertEquals(1L, commitCount, "single RMB click must commit exactly 1 portion");

		// Holding RMB loops multiple portions, then sprinting cancels cleanly after current portion.
		sent.clear();
		assertTrue(ctrl.beginOrContinue(3, MedicalAssetRegistry.ID_MRE_RATION, true, false, false));
		for (int i = 0; i < 55; i++) {
			ctrl.tick(0.05f, true, false, false, false);
		}
		long holdCommits = sent.stream()
			.filter(ProvisionConsumeAction.class::isInstance)
			.map(ProvisionConsumeAction.class::cast)
			.filter(m -> m.action() == MedicalClientState.PROV_COMMIT_PORTION)
			.count();
		assertTrue(holdCommits >= 2L, "holding RMB must loop multiple portions, got " + holdCommits);
		assertTrue(ctrl.isActive());

		// Sprint interrupt cancels cleanly and emits PROV_CANCEL.
		ctrl.tick(0.05f, true, false, true, false);
		assertFalse(ctrl.isActive(), "sprint must cancel active provision loop");
		ProvisionConsumeAction last = (ProvisionConsumeAction) sent.getLast();
		assertEquals(MedicalClientState.PROV_CANCEL, last.action());
	}

	@Test
	void treat_ally_kneel_orients_arms_toward_target_and_vomit_pitches_torso_38_deg() {
		ThirdPersonPose kneel = MedicalPoseAnimator.computeThirdPersonPose(
			MedicalClientState.ANIM_TREAT_ALLY_KNEEL, 0.75f, 0.25f
		);
		assertFinitePose(kneel);
		assertTrue(kneel.crouching(), "TreatAllyKneel must crouch/kneel beside ally");
		assertTrue(kneel.rightArmPitchRad() < -0.5f && kneel.leftArmPitchRad() < -0.5f,
			"TreatAllyKneel must extend both arms forward toward ally");

		ThirdPersonPose bandage = MedicalPoseAnimator.computeThirdPersonPose(
			MedicalClientState.ANIM_SELF_BANDAGE, 1.2f, 0.0f
		);
		assertFinitePose(bandage);
		assertTrue(Math.abs(bandage.rightArmYawRad()) > 0.1f, "SelfBandage must bring arm inward across body");

		ThirdPersonPose vomit = MedicalPoseAnimator.computeThirdPersonPose(
			MedicalClientState.ANIM_VOMIT_BEND, 0.9f, 0.0f
		);
		assertFinitePose(vomit);
		float torsoDeg = (float) Math.toDegrees(vomit.torsoPitchRad());
		assertEquals(38.0f, torsoDeg, 4.0f, "VomitBend torso pitch must peak near 38 deg, got " + torsoDeg);
	}

	@Test
	void syringe_inject_controller_tracks_dose_fires_jab_impact_once_at_contact_and_drives_bones() {
		FirstPersonUseAnimController ctrl = new FirstPersonUseAnimController();
		ctrl.triggerInject(MedicalAssetRegistry.ID_ADRENALINE_SYRINGE, 0.75f);
		assertTrue(ctrl.isActive());
		assertEquals(FirstPersonUseAnimController.Kind.SYRINGE_INJECT, ctrl.kind());
		assertEquals(0.75f, ctrl.startDoseFrac01(), 1e-4f);
		assertEquals("uncap_inject", ctrl.activeClipName());
		assertFalse(ctrl.jabSoundPlayed());

		// Before contact phase (p = 0.24 < 0.34): jab impact must NOT fire yet.
		ctrl.step(0.40f);
		assertFalse(ctrl.consumeJabImpactIfReached(), "jab impact must not fire before needle contact");
		assertFalse(ctrl.jabSoundPlayed());

		// Crossing contact phase (p = 0.60 / 1.65 = 0.364 >= 0.34): jab impact fires exactly once.
		ctrl.step(0.20f);
		assertTrue(ctrl.consumeJabImpactIfReached(), "jab impact must fire on reaching needle contact");
		assertTrue(ctrl.jabSoundPlayed());
		assertFalse(ctrl.consumeJabImpactIfReached(), "jab impact must only fire once per injection");

		// Verify 4-phase procedural syringe bone motions (uncap -> hide cap -> drain plunger + liquid).
		Map<String, BoneMotion> early = MedicalPoseAnimator.computeSyringeInjectBoneMotions(0.02f, 0.75f);
		assertEquals(1.0f, early.get("cap").scaleX(), 1e-4f);
		assertEquals(-(1.0f - 0.75f) * 2.24f, early.get("plunger").dz(), 1e-4f);
		assertEquals(0.75f, early.get("liquid_col").scaleZ(), 1e-4f);

		Map<String, BoneMotion> contact = MedicalPoseAnimator.computeSyringeInjectBoneMotions(0.34f, 0.75f);
		assertEquals(0.0f, contact.get("cap").scaleX(), 1e-6f, "cap must be hidden before plunge");
		assertEquals(0.75f, contact.get("liquid_col").scaleZ(), 1e-4f);

		Map<String, BoneMotion> drained = MedicalPoseAnimator.computeSyringeInjectBoneMotions(0.78f, 0.75f);
		assertEquals(-2.18f, drained.get("plunger").dz(), 1e-4f, "plunger must be fully depressed after push");
		assertEquals(0.04f, drained.get("liquid_col").scaleZ(), 1e-4f, "liquid column must drain to 0.04");

		// Stepping past 1.65 s completes and resets cleanly.
		ctrl.step(1.20f);
		assertFalse(ctrl.isActive());
		assertFalse(ctrl.jabSoundPlayed());

		// Default 1-arg triggerInject defaults dose to 1.0, and PILL_SWALLOW maps to real "pop_cells" clip with scale keyframes.
		ctrl.triggerInject(MedicalAssetRegistry.ID_MORPHINE_SYRINGE);
		assertEquals(1.0f, ctrl.startDoseFrac01(), 1e-4f);

		ctrl.triggerPills(MedicalAssetRegistry.ID_ANALGIN_BLISTER);
		assertEquals("pop_cells", ctrl.activeClipName());
		MedicalModelAssets analgin = new MedicalAssetRegistry().getMedical(MedicalAssetRegistry.ID_ANALGIN_BLISTER);
		assertTrue(analgin.animations().findClip(ctrl.activeClipName()).isPresent(), "blister must expose pop_cells clip");
		BoneMotion domeCrushed = analgin.animations().sampleBone("pop_cells", "dome_1", 0.1667f);
		assertEquals(0.45f, domeCrushed.scaleY(), 0.02f, "BoneTrack must parse scale keyframes from animation JSON");
	}

	private static void assertFinitePose(ThirdPersonPose p) {
		assertTrue(Float.isFinite(p.torsoPitchRad()));
		assertTrue(Float.isFinite(p.headPitchRad()));
		assertTrue(Float.isFinite(p.leftArmPitchRad()));
		assertTrue(Float.isFinite(p.leftArmYawRad()));
		assertTrue(Float.isFinite(p.rightArmPitchRad()));
		assertTrue(Float.isFinite(p.rightArmYawRad()));
	}
}

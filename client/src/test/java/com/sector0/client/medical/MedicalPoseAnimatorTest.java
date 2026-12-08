package com.sector0.client.medical;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.medical.MedicalPoseAnimator.ProvisionLoopController;
import com.sector0.client.medical.MedicalPoseAnimator.ThirdPersonPose;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.ProvisionConsumeAction;
import java.util.ArrayList;
import java.util.List;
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

	private static void assertFinitePose(ThirdPersonPose p) {
		assertTrue(Float.isFinite(p.torsoPitchRad()));
		assertTrue(Float.isFinite(p.headPitchRad()));
		assertTrue(Float.isFinite(p.leftArmPitchRad()));
		assertTrue(Float.isFinite(p.leftArmYawRad()));
		assertTrue(Float.isFinite(p.rightArmPitchRad()));
		assertTrue(Float.isFinite(p.rightArmYawRad()));
	}
}

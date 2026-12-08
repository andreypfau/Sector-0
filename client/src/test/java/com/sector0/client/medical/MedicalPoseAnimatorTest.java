package com.sector0.client.medical;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.medical.MedicalAssetRegistry.MedicalModelAssets;
import com.sector0.client.medical.MedicalPoseAnimator.FirstPersonHandOffset;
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
	void provision_single_rmb_commits_one_portion_allows_running_and_lmb_cancels() {
		List<ClientMessage> sent = new ArrayList<>();
		ProvisionLoopController ctrl = new ProvisionLoopController(sent::add);

		// Water bottle must use unhurried drinking cadence (> 3.0 s total for open + 1 sip + close).
		float bottleOpen = ProvisionLoopController.phaseDurationS(MedicalAssetRegistry.ID_WATER_BOTTLE, ProvisionLoopController.Phase.OPENING);
		float bottleSip = ProvisionLoopController.phaseDurationS(MedicalAssetRegistry.ID_WATER_BOTTLE, ProvisionLoopController.Phase.CONSUMING);
		float bottleClose = ProvisionLoopController.phaseDurationS(MedicalAssetRegistry.ID_WATER_BOTTLE, ProvisionLoopController.Phase.CLOSING);
		assertTrue(bottleSip >= 1.75f, "water_bottle sip must not feel rushed, got " + bottleSip);
		assertTrue(bottleOpen + bottleSip + bottleClose >= 3.1f, "water_bottle full cycle must be >= 3.1s");

		// Single click RMB while sprinting: Start -> open -> portion 1 -> close without sprint interruption.
		assertTrue(ctrl.beginOrContinue(2, MedicalAssetRegistry.ID_WATER_BOTTLE, true, false, false));
		assertEquals(1, sent.size());
		assertEquals(MedicalClientState.PROV_START, ((ProvisionConsumeAction) sent.get(0)).action());

		// Release RMB immediately while sprinting=true -> still commits 1 portion then finishes cleanly.
		for (int i = 0; i < 72; i++) {
			ctrl.tick(0.05f, false, false, true, false);
		}
		assertFalse(ctrl.isActive(), "single RMB click must stop after 1 portion");
		long commitCount = sent.stream()
			.filter(ProvisionConsumeAction.class::isInstance)
			.map(ProvisionConsumeAction.class::cast)
			.filter(m -> m.action() == MedicalClientState.PROV_COMMIT_PORTION)
			.count();
		assertEquals(1L, commitCount, "single RMB click while running must commit exactly 1 portion");

		// Holding RMB while sprinting loops multiple portions; explicit LMB still cancels cleanly.
		sent.clear();
		assertTrue(ctrl.beginOrContinue(3, MedicalAssetRegistry.ID_MRE_RATION, true, false, false));
		for (int i = 0; i < 76; i++) {
			ctrl.tick(0.05f, true, false, true, false);
		}
		long holdCommits = sent.stream()
			.filter(ProvisionConsumeAction.class::isInstance)
			.map(ProvisionConsumeAction.class::cast)
			.filter(m -> m.action() == MedicalClientState.PROV_COMMIT_PORTION)
			.count();
		assertTrue(holdCommits >= 2L, "holding RMB while running must loop multiple portions, got " + holdCommits);
		assertTrue(ctrl.isActive());

		// LMB interrupt cancels cleanly and emits PROV_CANCEL.
		ctrl.tick(0.05f, true, true, false, false);
		assertFalse(ctrl.isActive(), "LMB must cancel active provision loop");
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

	@Test
	void all_six_provisions_resolve_real_animation_clips_and_continuous_hand_offsets() {
		MedicalAssetRegistry reg = new MedicalAssetRegistry();
		assertTrue(MedicalAssetRegistry.isTranslucentMedicalBone("bottle_glass"), "water_bottle glass must be translucent");

		Map<String, String[]> expected = Map.of(
			MedicalAssetRegistry.ID_CANTEEN_WATER, new String[] {"open_cap", "drink_sip_loop", "close_cap"},
			MedicalAssetRegistry.ID_WATER_BOTTLE, new String[] {"open_cap", "drink_sip_loop", "close_cap"},
			MedicalAssetRegistry.ID_ENERGY_DRINK, new String[] {"crack_tab", "drink_sip_loop", "idle"},
			MedicalAssetRegistry.ID_MRE_RATION, new String[] {"tear_open", "eat_spoon_loop", "fold_close"},
			MedicalAssetRegistry.ID_TUSHONKA_CAN, new String[] {"pop_can", "eat_spoon_loop", "idle"},
			MedicalAssetRegistry.ID_RATION_BAR, new String[] {"unwrap_quick", "bite_loop", "idle"}
		);

		for (var entry : expected.entrySet()) {
			String id = entry.getKey();
			String[] clips = entry.getValue();
			MedicalModelAssets assets = reg.getProvision(id);

			assertEquals(clips[0], ProvisionLoopController.clipNameFor(id, ProvisionLoopController.Phase.OPENING));
			assertEquals(clips[1], ProvisionLoopController.clipNameFor(id, ProvisionLoopController.Phase.CONSUMING));
			assertEquals(clips[2], ProvisionLoopController.clipNameFor(id, ProvisionLoopController.Phase.CLOSING));

			assertTrue(assets.animations().findClip(clips[0]).isPresent(), id + " missing opening clip " + clips[0]);
			assertTrue(assets.animations().findClip(clips[1]).isPresent(), id + " missing consuming clip " + clips[1]);
			if (!"idle".equals(clips[2])) {
				assertTrue(assets.animations().findClip(clips[2]).isPresent(), id + " missing closing clip " + clips[2]);
			}

			// Verify smooth boundary continuity: IDLE == OPENING(0), OPENING(end) == CONSUMING(0) == CONSUMING(end) == CLOSING(0), CLOSING(end) == IDLE.
			float openDur = ProvisionLoopController.phaseDurationS(id, ProvisionLoopController.Phase.OPENING);
			float consumeDur = ProvisionLoopController.phaseDurationS(id, ProvisionLoopController.Phase.CONSUMING);
			float closeDur = ProvisionLoopController.phaseDurationS(id, ProvisionLoopController.Phase.CLOSING);

			assertOffsetEquals(FirstPersonHandOffset.ZERO,
				MedicalPoseAnimator.computeFirstPersonProvisionOffset(id, ProvisionLoopController.Phase.OPENING, 0.0f));
			FirstPersonHandOffset openEnd = MedicalPoseAnimator.computeFirstPersonProvisionOffset(id, ProvisionLoopController.Phase.OPENING, openDur);
			FirstPersonHandOffset consumeStart = MedicalPoseAnimator.computeFirstPersonProvisionOffset(id, ProvisionLoopController.Phase.CONSUMING, 0.0f);
			FirstPersonHandOffset consumeEnd = MedicalPoseAnimator.computeFirstPersonProvisionOffset(id, ProvisionLoopController.Phase.CONSUMING, consumeDur);
			FirstPersonHandOffset closeStart = MedicalPoseAnimator.computeFirstPersonProvisionOffset(id, ProvisionLoopController.Phase.CLOSING, 0.0f);
			FirstPersonHandOffset closeEnd = MedicalPoseAnimator.computeFirstPersonProvisionOffset(id, ProvisionLoopController.Phase.CLOSING, closeDur);

			assertOffsetEquals(openEnd, consumeStart);
			assertOffsetEquals(openEnd, consumeEnd);
			assertOffsetEquals(openEnd, closeStart);
			assertOffsetEquals(FirstPersonHandOffset.ZERO, closeEnd);
		}
	}

	@Test
	void provision_render_frame_is_monotonic_and_last_charge_auto_closes_while_holding_rmb() {
		List<ClientMessage> sent = new ArrayList<>();
		ProvisionLoopController ctrl = new ProvisionLoopController(sent::add);

		assertFalse(ctrl.beginOrContinue(1, MedicalAssetRegistry.ID_ENERGY_DRINK, true, true, false, 0),
			"zero-charge provision must not start");
		assertTrue(ctrl.beginOrContinue(1, MedicalAssetRegistry.ID_ENERGY_DRINK, true, true, false, 2));
		assertEquals("crack_tab", ctrl.activeClipName());

		// Interleave 120 FPS render frames with 20 Hz ticks during OPENING: renderPhaseTimeS must be monotonic & bounded.
		long nowNs = 1_000_000_000L;
		float openDur = ProvisionLoopController.phaseDurationS(MedicalAssetRegistry.ID_ENERGY_DRINK, ProvisionLoopController.Phase.OPENING);
		float prevRender = ctrl.stepRenderFrame(nowNs);
		boolean sawSubTickProgress = false;
		for (int tick = 0; tick < 8; tick++) {
			for (int f = 0; f < 6; f++) {
				nowNs += 8_333_333L;
				float cur = ctrl.stepRenderFrame(nowNs);
				assertTrue(cur >= prevRender - 1e-6f, "renderPhaseTimeS must never step backward");
				assertTrue(cur <= openDur + 1e-6f, "renderPhaseTimeS must never overshoot phase duration");
				if (cur > ctrl.phaseTimeS() + 1e-4f) {
					sawSubTickProgress = true;
				}
				prevRender = cur;
			}
			ctrl.tick(0.05f, true, false, false, false);
		}
		assertTrue(sawSubTickProgress, "stepRenderFrame must interpolate smoothly between 20 Hz ticks");

		// Keep holding RMB through both charges: after 2nd portion commits, must IMMEDIATELY enter CLOSING (no phantom 3rd cycle).
		for (int i = 0; i < 45 && ctrl.phase() != ProvisionLoopController.Phase.CLOSING; i++) {
			ctrl.tick(0.05f, true, false, false, false);
		}
		assertEquals(ProvisionLoopController.Phase.CLOSING, ctrl.phase(), "last charge must transition immediately to CLOSING");
		assertEquals(0, ctrl.localRemainingCharges());
		assertEquals(2, ctrl.portionsCommitted());

		long commits = sent.stream()
			.filter(ProvisionConsumeAction.class::isInstance)
			.map(ProvisionConsumeAction.class::cast)
			.filter(m -> m.action() == MedicalClientState.PROV_COMMIT_PORTION)
			.count();
		assertEquals(2L, commits, "2-charge energy_drink must commit exactly 2 portions while holding RMB");

		for (int i = 0; i < 12; i++) {
			ctrl.tick(0.05f, true, false, false, false);
		}
		assertFalse(ctrl.isActive(), "CLOSING must complete cleanly back to IDLE");
	}

	@Test
	void blister_state_bone_motions_hides_consumed_cells_and_pop_anim_targets_exact_cells() {
		// Analgin (6 cells): mask 0b101010 -> cells 1, 3, 5 consumed (bits 0, 2, 4), cells 2, 4, 6 intact.
		Map<String, BoneMotion> state = MedicalAssetRegistry.buildBlisterStateBoneMotions(
			MedicalAssetRegistry.ID_ANALGIN_BLISTER, 0b101010
		);
		for (int consumed : new int[] {1, 3, 5}) {
			BoneMotion pill = state.get("pill_" + consumed);
			BoneMotion dome = state.get("dome_" + consumed);
			BoneMotion foil = state.get("foil_tear_" + consumed);
			assertTrue(pill != null && pill.scaleX() == 0.0f && pill.scaleY() == 0.0f && pill.scaleZ() == 0.0f,
				"consumed pill_" + consumed + " must be hidden");
			assertEquals(0.42f, dome.scaleY(), 1e-4f, "consumed dome_" + consumed + " must be crushed to 0.42");
			assertEquals((float) Math.toRadians(120.0f), foil.rotXRad(), 1e-4f, "consumed foil_tear_" + consumed + " must peel 120 deg");
		}
		for (int intact : new int[] {2, 4, 6}) {
			assertFalse(state.containsKey("pill_" + intact), "intact pill_" + intact + " must remain visible");
		}

		// Charcoal (4 cells): mask 0b0101 -> cells 2, 4 consumed; cells 5, 6 never emitted.
		Map<String, BoneMotion> charcoal = MedicalAssetRegistry.buildBlisterStateBoneMotions(
			MedicalAssetRegistry.ID_CHARCOAL_BLISTER, 0b0101
		);
		assertEquals(0.0f, charcoal.get("pill_2").scaleX(), 1e-6f);
		assertEquals(0.0f, charcoal.get("pill_4").scaleX(), 1e-6f);
		assertFalse(charcoal.containsKey("pill_1"));
		assertFalse(charcoal.containsKey("pill_3"));
		assertFalse(charcoal.containsKey("pill_5"));

		// FirstPersonUseAnimController 3-arg triggerPills stores masks & animates ONLY exact popped cells.
		FirstPersonUseAnimController useCtrl = new FirstPersonUseAnimController();
		int poppedMask = 0b001000; // cell 4 popped now
		int remMask = 0b110110;    // cell 1 already consumed earlier; cells 2, 3, 5, 6 still intact
		useCtrl.triggerPills(MedicalAssetRegistry.ID_ANALGIN_BLISTER, poppedMask, remMask);
		assertEquals(poppedMask, useCtrl.poppedBlisterMask());
		assertEquals(remMask, useCtrl.remainingBlisterMask());

		Map<String, BoneMotion> midPop = MedicalPoseAnimator.computeBlisterPopBoneMotions(
			MedicalAssetRegistry.ID_ANALGIN_BLISTER, poppedMask, remMask, 0.25f
		);
		assertEquals(0.0f, midPop.get("pill_1").scaleX(), 1e-6f, "previously consumed pill_1 must stay hidden");
		assertTrue(midPop.get("pill_4").dy() < -0.1f && midPop.get("pill_4").scaleX() > 0.9f, "popped pill_4 must animate downward");
		assertFalse(midPop.containsKey("pill_2"), "intact pill_2 must not animate");

		Map<String, BoneMotion> postPop = MedicalPoseAnimator.computeBlisterPopBoneMotions(
			MedicalAssetRegistry.ID_ANALGIN_BLISTER, poppedMask, remMask, 0.85f
		);
		assertEquals(0.0f, postPop.get("pill_1").scaleX(), 1e-6f);
		assertEquals(0.0f, postPop.get("pill_4").scaleX(), 1e-6f, "popped pill_4 must hide after swallow");
		assertEquals(0.42f, postPop.get("dome_4").scaleY(), 1e-4f);
		assertEquals((float) Math.toRadians(120.0f), postPop.get("foil_tear_4").rotXRad(), 1e-4f);
	}

	private static void assertOffsetEquals(FirstPersonHandOffset expected, FirstPersonHandOffset actual) {
		assertEquals(expected.dx(), actual.dx(), 1e-4f, "dx mismatch");
		assertEquals(expected.dy(), actual.dy(), 1e-4f, "dy mismatch");
		assertEquals(expected.dz(), actual.dz(), 1e-4f, "dz mismatch");
		assertEquals(expected.pitchDeg(), actual.pitchDeg(), 1e-3f, "pitchDeg mismatch");
		assertEquals(expected.yawDeg(), actual.yawDeg(), 1e-3f, "yawDeg mismatch");
		assertEquals(expected.rollDeg(), actual.rollDeg(), 1e-3f, "rollDeg mismatch");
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

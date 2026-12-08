package com.sector0.client.medical.ui;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.medical.ui.LimbMinigameController.MinigameMode;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.MedicalActionCommit;
import com.sector0.client.protocol.Sector0Messages.MedicalSessionRequest;
import java.util.ArrayList;
import java.util.List;
import org.junit.jupiter.api.Test;

final class MedicalMinigamesTest {
	@Test
	void bandage_spiral_wrap_tracks_cross_limb_sweeps_and_emits_paced_commits() {
		List<ClientMessage> sent = new ArrayList<>();
		LimbMinigameController ctrl = new LimbMinigameController(sent::add);
		ctrl.startSession(
			7, MinigameMode.BANDAGE_WRAP, MedicalClientState.TARGET_SELF, 1,
			BodyZone.RIGHT_ARM, 11, 0, MedicalAssetRegistry.ID_ASEPTIC_BANDAGE, 4
		);

		// Sweeping across the limb too fast (< 0.35 s) must pace commits rather than spamming server.
		ctrl.onPointerDrag(100.0, 200.0, 260.0, 200.0, 0.05f);
		ctrl.tick(0.10f);
		assertEquals(0, sent.size(), "must not emit wrap commit before 0.35 s dwell");

		// Sweep back and forth with >= 0.36 s dwell intervals -> emits 4 paced BandageWrapStep commits.
		for (int step = 1; step <= 4; step++) {
			ctrl.tick(0.38f);
			double fromX = (step % 2 == 1) ? 100.0 : 280.0;
			double toX = (step % 2 == 1) ? 280.0 : 100.0;
			ctrl.onPointerDrag(fromX, 200.0, toX, 200.0, 0.38f);
		}
		List<MedicalActionCommit> commits = sent.stream()
			.filter(MedicalActionCommit.class::isInstance)
			.map(MedicalActionCommit.class::cast)
			.toList();
		assertEquals(4, commits.size());
		for (int i = 0; i < 4; i++) {
			assertEquals(7, commits.get(i).sessionId());
			assertEquals(MedicalClientState.STEP_BANDAGE_WRAP, commits.get(i).stepKind());
			assertEquals(i + 1, commits.get(i).stepIndex());
		}
		assertTrue(ctrl.isComplete());
	}

	@Test
	void cms_forceps_smooth_pull_extracts_shrapnel_while_jerk_causes_slip() {
		List<ClientMessage> sent = new ArrayList<>();
		LimbMinigameController ctrl = new LimbMinigameController(sent::add);
		ctrl.startSession(
			9, MinigameMode.CMS_EXTRACT_AND_STAPLE, MedicalClientState.TARGET_SELF, 1,
			BodyZone.RIGHT_ARM, 22, 1, MedicalAssetRegistry.ID_CMS_KIT, 4
		);
		assertEquals(0, ctrl.completedSteps());

		// Violent mouse jerk (huge delta in tiny dt) causes slip warning & partial retreat!
		ctrl.tick(0.50f);
		ctrl.onPointerDrag(200.0, 200.0, 200.0, 140.0, 0.20f);
		float beforeJerk = ctrl.stepProgress01();
		assertTrue(beforeJerk > 0.1f);
		ctrl.onPointerDrag(200.0, 140.0, 200.0, 20.0, 0.01f); // 12000 px/s jerk!
		assertTrue(ctrl.hadJerkSlip(), "excessive velocity must trigger forceps slip warning");
		assertTrue(ctrl.stepProgress01() < beforeJerk, "slip must partially retreat extraction progress");

		// Controlled smooth pull completes CmsExtract (step 1) and unlocks CmsStaple clicks.
		for (int i = 0; i < 8; i++) {
			ctrl.tick(0.25f);
			ctrl.onPointerDrag(200.0, 200.0, 200.0, 172.0, 0.25f);
		}
		assertEquals(1, ctrl.completedSteps());
		assertEquals(MedicalClientState.STEP_CMS_EXTRACT, ((MedicalActionCommit) sent.getFirst()).stepKind());
		assertTrue(ctrl.isInStaplePhase(), "after extraction CMS must unlock stapling phase");

		// 3 stapler clicks complete the remaining 3 steps.
		for (int s = 0; s < 3; s++) {
			ctrl.tick(0.40f);
			ctrl.onPointerClick(200.0, 200.0);
		}
		assertEquals(4, sent.size());
		assertEquals(MedicalClientState.STEP_CMS_STAPLE, ((MedicalActionCommit) sent.get(3)).stepKind());
		assertTrue(ctrl.isComplete());
	}

	@Test
	void blister_remembers_selected_cells_and_commits_exact_count_on_face_click() {
		List<ClientMessage> sent = new ArrayList<>();
		BlisterPackScreen.BlisterModel model = new BlisterPackScreen.BlisterModel(
			12, 3, MedicalAssetRegistry.ID_ANALGIN_BLISTER, 0b0011_1111, sent::add
		);

		assertTrue(model.toggleCell(0));
		assertTrue(model.toggleCell(2));
		assertEquals(2, model.selectedCount());
		assertTrue(model.isCellSelected(0));
		assertTrue(model.isCellSelected(2));

		// Cannot select more than 3 pills at once.
		assertTrue(model.toggleCell(4));
		assertFalse(model.toggleCell(5));
		assertTrue(model.toggleCell(4)); // deselect back to 2
		assertEquals(2, model.selectedCount());

		assertTrue(model.commitSwallowOnFaceClick());
		assertEquals(1, sent.size());
		MedicalActionCommit commit = (MedicalActionCommit) sent.getFirst();
		assertEquals(12, commit.sessionId());
		assertEquals(MedicalClientState.STEP_BLISTER_TAKE, commit.stepKind());
		assertEquals(1, commit.stepIndex());
		assertEquals(0x80 | 0b0000_0101, commit.paramU8());
	}

	@Test
	void syringe_dose_clamps_to_remaining_volume_and_supports_ally_target() {
		List<ClientMessage> sent = new ArrayList<>();
		// Remaining volume = 50 (0.50 ml) -> attempting 100 clamps to 50!
		SyringeDoseScreen.SyringeModel selfModel = new SyringeDoseScreen.SyringeModel(
			15, MedicalClientState.TARGET_SELF, 1, BodyZone.LEFT_ARM,
			4, MedicalAssetRegistry.ID_ADRENALINE_SYRINGE, 50, sent::add
		);
		selfModel.setDoseUnits(100);
		assertEquals(50, selfModel.selectedDoseUnits());
		assertTrue(selfModel.commitInject());

		SyringeDoseScreen.SyringeModel allyModel = new SyringeDoseScreen.SyringeModel(
			16, MedicalClientState.TARGET_ALLY_PLAYER, 99, BodyZone.RIGHT_ARM,
			4, MedicalAssetRegistry.ID_ADRENALINE_SYRINGE, 50, sent::add
		);
		allyModel.setDoseUnits(75);
		assertEquals(50, allyModel.selectedDoseUnits());
		assertTrue(allyModel.commitInject());

		assertEquals(2, sent.size());
		MedicalActionCommit c0 = (MedicalActionCommit) sent.get(0);
		MedicalActionCommit c1 = (MedicalActionCommit) sent.get(1);
		assertEquals(MedicalClientState.STEP_SYRINGE_INJECT, c0.stepKind());
		assertEquals(50, c0.paramU8());
		assertEquals(BodyZone.LEFT_ARM, c0.zone());
		assertEquals(MedicalClientState.STEP_SYRINGE_INJECT, c1.stepKind());
		assertEquals(50, c1.paramU8());
		assertEquals(BodyZone.RIGHT_ARM, c1.zone());
	}

	@Test
	void sprint_or_jump_during_complex_minigame_cancels_session() {
		List<ClientMessage> sent = new ArrayList<>();
		LimbMinigameController ctrl = new LimbMinigameController(sent::add);
		ctrl.startSession(
			21, MinigameMode.SPLINT_STRAPS, MedicalClientState.TARGET_SELF, 1,
			BodyZone.LEFT_LEG, 5, 2, MedicalAssetRegistry.ID_ALU_SPLINT, 3
		);
		assertTrue(ctrl.isActive());

		assertTrue(ctrl.cancelIfMovementInterrupt(true, false));
		assertFalse(ctrl.isActive());
		assertEquals(1, sent.size());
		MedicalSessionRequest req = (MedicalSessionRequest) sent.getFirst();
		assertEquals(MedicalClientState.REQ_CANCEL_PROCEDURE, req.action());
		assertEquals(BodyZone.LEFT_LEG, req.zone());
	}

	@Test
	void bandage_wrap_progresses_on_smooth_60hz_micro_drags() {
		List<ClientMessage> sent = new ArrayList<>();
		LimbMinigameController ctrl = new LimbMinigameController(sent::add);
		ctrl.startSession(
			33, MinigameMode.BANDAGE_WRAP, MedicalClientState.TARGET_SELF, 1,
			BodyZone.RIGHT_ARM, 2, 1, MedicalAssetRegistry.ID_ASEPTIC_BANDAGE, 2
		);
		ctrl.setPointerHeld(true);
		// Simulate 25 frames of 60 Hz mouse motion (8 px/frame, well below old 24 px jump threshold).
		double x = 100.0;
		for (int i = 0; i < 25; i++) {
			ctrl.tick(0.02f);
			double nextX = x + 8.0;
			ctrl.onPointerDrag(x, 120.0, nextX, 120.0, 0.016f);
			x = nextX;
		}
		assertEquals(1, sent.size(), "smooth 60 Hz sweep must commit bandage step 1");
		for (int i = 0; i < 25; i++) {
			ctrl.tick(0.02f);
			double nextX = x - 8.0;
			ctrl.onPointerDrag(x, 120.0, nextX, 120.0, 0.016f);
			x = nextX;
		}
		assertEquals(2, sent.size(), "reverse smooth 60 Hz sweep must complete bandage wrap");
		assertFalse(ctrl.isActive());
	}

	@Test
	void wound_anchored_bandage_wrap_requires_wrapping_around_wound_and_rejects_distant_swipes() {
		List<ClientMessage> sent = new ArrayList<>();
		LimbMinigameController ctrl = new LimbMinigameController(sent::add);
		ctrl.startSession(
			44, MinigameMode.BANDAGE_WRAP, MedicalClientState.TARGET_SELF, 1,
			BodyZone.LEFT_ARM, 5, 1, MedicalAssetRegistry.ID_ASEPTIC_BANDAGE, 2
		);
		ctrl.setWoundAnchor(320.0, 180.0, 40.0);

		// Waving cursor far away from the wound must NOT advance wrapping progress.
		for (int i = 0; i < 12; i++) {
			ctrl.tick(0.05f);
			ctrl.onPointerDrag(40.0 + i * 10.0, 40.0, 50.0 + i * 10.0, 40.0, 0.05f);
		}
		assertEquals(0, sent.size(), "off-wound swipes must not advance bandage wrap");
		assertEquals(0.0f, ctrl.stepProgress01(), 1e-4f);

		// Circling around the wound (320, 180) at radius 44 px smoothly advances wrapAngleRad and completes 2 wraps.
		double prevX = 320.0 + 44.0;
		double prevY = 180.0;
		for (int i = 1; i <= 40 && ctrl.isActive(); i++) {
			double a = i * 0.28;
			double cx = 320.0 + Math.cos(a) * 44.0;
			double cy = 180.0 + Math.sin(a) * 44.0;
			ctrl.tick(0.04f);
			ctrl.onPointerDrag(prevX, prevY, cx, cy, 0.04f);
			prevX = cx;
			prevY = cy;
		}
		assertEquals(2, sent.size(), "circling around wound must complete 2 wrap commits");
		assertTrue(Math.abs(ctrl.visualWrapAngleRad()) > 1.0f, "wrap angle must drive 3D bandage roll orbit");
		assertFalse(ctrl.isActive());
	}
}

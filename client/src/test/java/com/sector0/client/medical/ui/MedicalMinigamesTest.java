package com.sector0.client.medical.ui;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalAssetRegistry.MedicalModelAssets;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.medical.ui.LimbMinigameController.MinigameMode;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.ProjectedBoneHit;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.MedicalActionCommit;
import com.sector0.client.protocol.Sector0Messages.MedicalSessionRequest;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.EquipmentWorldRenderer.BoneMotion;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import org.joml.Matrix4f;
import org.joml.Vector3f;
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

	@Test
	void ifak_hold_progress_is_strictly_monotonic_under_stale_acks_and_respects_server_dwell() {
		// Downed Thorax with HeavyBleed must choose TORSO_TAMPONADE, while bleed-free Downed Thorax chooses IFAK_REVIVE.
		assertEquals(
			MinigameMode.TORSO_TAMPONADE,
			LimbMinigameController.inferMode(
				MedicalAssetRegistry.ID_IFAK_MEDKIT, BodyZone.THORAX, false, true, false, true, true
			)
		);
		assertEquals(
			MinigameMode.IFAK_REVIVE,
			LimbMinigameController.inferMode(
				MedicalAssetRegistry.ID_IFAK_MEDKIT, BodyZone.THORAX, false, false, false, true, true
			)
		);

		List<ClientMessage> sent = new ArrayList<>();
		LimbMinigameController ctrl = new LimbMinigameController(sent::add);
		ctrl.startSession(
			55, MinigameMode.IFAK_HEAL, MedicalClientState.TARGET_SELF, 1,
			BodyZone.THORAX, 0, 2, MedicalAssetRegistry.ID_IFAK_MEDKIT, 4
		);
		ctrl.setPointerHeld(true);

		float prevProgress = 0.0f;
		float simTime = 0.0f;
		float lastCommitTime = 0.0f;
		int prevCommits = 0;
		for (int frame = 0; frame < 140 && ctrl.isActive(); frame++) {
			float dt = 0.016f;
			simTime += dt;
			ctrl.tick(dt);
			// Simulate stale server ACK lagging 1 step behind every 3 ticks (50 ms server tick grid).
			if (frame % 3 == 0 && ctrl.isActive()) {
				int staleServerSteps = Math.max(0, ctrl.completedSteps() - 1);
				ctrl.syncServerProgress(staleServerSteps, 4);
			}
			float prog = ctrl.totalProgress01();
			assertTrue(prog + 1e-6f >= prevProgress,
				"IFAK progress snapped backwards at frame " + frame + ": " + prevProgress + " -> " + prog);
			prevProgress = prog;

			if (sent.size() > prevCommits) {
				if (prevCommits > 0) {
					float interval = simTime - lastCommitTime;
					assertTrue(interval >= 0.37f,
						"IFAK step interval too fast for server dwell: " + interval + "s");
				}
				lastCommitTime = simTime;
				prevCommits = sent.size();
			}
		}

		assertEquals(4, sent.size(), "must emit all 4 IFAK steps smoothly");
		for (int i = 0; i < 4; i++) {
			MedicalActionCommit c = (MedicalActionCommit) sent.get(i);
			assertEquals(55, c.sessionId());
			assertEquals(MedicalClientState.STEP_IFAK_TICK, c.stepKind());
			assertEquals(i + 1, c.stepIndex());
		}
		assertEquals(1.0f, ctrl.totalProgress01(), 1e-5f);
		assertTrue(ctrl.isComplete());
	}

	@Test
	void syringe_dose_motions_move_plunger_strictly_along_z_and_scale_liquid_flush() {
		MedicalAssetRegistry reg = new MedicalAssetRegistry();
		MedicalModelAssets syringe = reg.getMedical(MedicalAssetRegistry.ID_ADRENALINE_SYRINGE);

		for (float dose : new float[] {0.25f, 0.50f, 0.75f, 1.00f}) {
			Map<String, BoneMotion> motions = SyringeDoseScreen.buildSyringeDoseMotions(dose);
			BoneMotion plunger = motions.get("plunger");
			BoneMotion liquid = motions.get("liquid_col");
			assertTrue(plunger != null && liquid != null, "both plunger and liquid_col motions must be present");
			assertEquals(0.0f, plunger.dx(), 1e-6f, "plunger must not shift along X");
			assertEquals(0.0f, plunger.dy(), 1e-6f, "plunger must not shift along Y");
			assertEquals(-(1.0f - dose) * 2.24f, plunger.dz(), 1e-4f, "plunger must translate along barrel Z");
			assertEquals(1.0f, liquid.scaleX(), 1e-6f);
			assertEquals(1.0f, liquid.scaleY(), 1e-6f);
			assertEquals(dose, liquid.scaleZ(), 1e-4f, "liquid_col scaleZ must match doseFrac");

			// Verify resolved meter-space stopper front (geo z=1.04) sits flush against liquid back (geo z=1.04).
			Map<String, Matrix4f> mats = EquipmentWorldRenderer.resolveEquipmentBones(
				syringe.geo(), syringe.unitsPerMeter(), motions
			);
			Vector3f stopperFront = mats.get("plunger").transformPosition(new Vector3f(0.0f, 0.7f, 1.04f));
			Vector3f liquidBack = mats.get("liquid_col").transformPosition(new Vector3f(0.0f, 0.7f, 1.04f));
			assertEquals(liquidBack.z, stopperFront.z, 1e-4f, "rubber stopper must sit flush against liquid at dose " + dose);
		}

		// Broadside projection fits horizontally inside viewport without clipping.
		List<ProjectedBoneHit> broadside = MedicalInspectionPipRenderer.projectStandaloneBoneHitboxes(
			syringe, SyringeDoseScreen.SYRINGE_VIEW_YAW_DEG, SyringeDoseScreen.SYRINGE_VIEW_PITCH_DEG,
			SyringeDoseScreen.buildSyringeDoseMotions(0.75f), 40, 40, 360, 190,
			Set.of("barrel_glass", "plunger", "needle", "cap")
		);
		assertEquals(4, broadside.size());
		for (ProjectedBoneHit hit : broadside) {
			assertTrue(hit.minX() >= 38.0f && hit.maxX() <= 402.0f, "broadside syringe clipped horizontally: " + hit);
		}
	}

	@Test
	void blister_3d_cell_projection_produces_distinct_non_overlapping_rects_and_hides_consumed_pills() {
		MedicalAssetRegistry reg = new MedicalAssetRegistry();
		assertDistinctBlisterCellRects(reg.getMedical(MedicalAssetRegistry.ID_ANALGIN_BLISTER), 6);
		assertDistinctBlisterCellRects(reg.getMedical(MedicalAssetRegistry.ID_CHARCOAL_BLISTER), 4);

		// Consumed cell 0 hides pill_1 (scale=0 -> omitted from resolved bones), crushes dome_1, peels foil_tear_1.
		BlisterPackScreen.BlisterModel partial = new BlisterPackScreen.BlisterModel(
			5, 0, MedicalAssetRegistry.ID_ANALGIN_BLISTER, 0b0011_1110, msg -> {}
		);
		Map<String, BoneMotion> motions = BlisterPackScreen.buildBlisterBoneMotions(partial, -1, null);
		assertEquals(0.0f, motions.get("pill_1").scaleX(), 1e-6f);
		assertEquals(0.45f, motions.get("dome_1").scaleY(), 1e-4f);
		assertTrue(motions.get("foil_tear_1").rotXRad() > 1.5f);

		MedicalModelAssets analgin = reg.getMedical(MedicalAssetRegistry.ID_ANALGIN_BLISTER);
		Map<String, Matrix4f> resolved = EquipmentWorldRenderer.resolveEquipmentBones(
			analgin.geo(), analgin.unitsPerMeter(), motions
		);
		assertFalse(resolved.containsKey("pill_1"), "zero-scale consumed pill must be omitted from resolved bones");
		assertTrue(resolved.containsKey("pill_2"), "intact pill must remain visible");
		assertTrue(resolved.containsKey("dome_1"), "crushed dome must remain visible");
	}

	@Test
	void blister_selected_pill_pops_and_vanishes_and_sync_updates_mask_with_optimistic_rtt_cache() {
		MedicalAssetRegistry reg = new MedicalAssetRegistry();
		MedicalModelAssets analgin = reg.getMedical(MedicalAssetRegistry.ID_ANALGIN_BLISTER);
		BlisterPackScreen.BlisterModel model = new BlisterPackScreen.BlisterModel(
			8, 2, MedicalAssetRegistry.ID_ANALGIN_BLISTER, 0b0011_1111, msg -> {}
		);
		assertTrue(model.toggleCell(1)); // pill_2

		// Mid-pop: pill_2 rises out of its dome before shrinking away.
		float[] midPop = new float[] {0.0f, 0.30f, 0.0f, 0.0f, 0.0f, 0.0f};
		Map<String, BoneMotion> midMotions = BlisterPackScreen.buildBlisterBoneMotions(model, -1, midPop);
		assertTrue(midMotions.get("pill_2").dy() > 0.2f);
		assertTrue(midMotions.get("pill_2").scaleX() > 0.5f);

		// End-pop: selected pill_2 visibly vanishes (scale=0 -> omitted), dome crushes, foil peels.
		float[] fullPop = new float[] {0.0f, 1.0f, 0.0f, 0.0f, 0.0f, 0.0f};
		Map<String, BoneMotion> doneMotions = BlisterPackScreen.buildBlisterBoneMotions(model, -1, fullPop);
		assertEquals(0.0f, doneMotions.get("pill_2").scaleX(), 1e-6f);
		assertEquals(0.45f, doneMotions.get("dome_2").scaleY(), 1e-4f);
		assertTrue(doneMotions.get("foil_tear_2").rotXRad() > 1.5f);
		Map<String, Matrix4f> resolved = EquipmentWorldRenderer.resolveEquipmentBones(
			analgin.geo(), analgin.unitsPerMeter(), doneMotions
		);
		assertFalse(resolved.containsKey("pill_2"), "selected popped pill must vanish cleanly from 3D blister");
		assertTrue(resolved.containsKey("dome_2"), "dome hitbox must stay clickable for undo");

		// Live inventory sync strips consumed cells from both availableMask and selectedMask.
		assertTrue(model.toggleCell(3)); // pill_4
		model.syncAvailableMask(0b0011_1101); // cell 1 now consumed by server
		assertFalse(model.isCellAvailable(1));
		assertFalse(model.isCellSelected(1));
		assertTrue(model.isCellSelected(3));

		// Shared consumed-cell bone motion builder for dragged 3D items hides missing pills.
		Map<String, BoneMotion> consumed = BlisterPackScreen.buildConsumedBlisterBoneMotions(
			MedicalAssetRegistry.ID_ANALGIN_BLISTER, 0b0011_1010
		);
		assertEquals(0.0f, consumed.get("pill_1").scaleX(), 1e-6f);
		assertEquals(0.0f, consumed.get("pill_3").scaleX(), 1e-6f);
		assertFalse(consumed.containsKey("pill_2"));

		// Optimistic RTT mask cache masks stale server slot briefly, then clears on sync, stack change, or expiry.
		MedicalClientState state = new MedicalClientState();
		state.recordOptimisticBlisterMask(2, MedicalAssetRegistry.ID_ANALGIN_BLISTER, 0b0011_1010, 2, 1000L);
		assertEquals(0b0011_1010, state.resolveBlisterMaskRaw(2, MedicalAssetRegistry.ID_ANALGIN_BLISTER, 0b0011_1111, 2, 1100L));
		// Once server catches up with updated mask, cache clears cleanly.
		assertEquals(0b0011_1010, state.resolveBlisterMaskRaw(2, MedicalAssetRegistry.ID_ANALGIN_BLISTER, 0b0011_1010, 2, 1200L));
		// Stack count drop (e.g. fresh blister from stack of 2 -> 1) never masks the fresh blister.
		state.recordOptimisticBlisterMask(2, MedicalAssetRegistry.ID_ANALGIN_BLISTER, 0, 2, 2000L);
		assertEquals(0b0011_1111, state.resolveBlisterMaskRaw(2, MedicalAssetRegistry.ID_ANALGIN_BLISTER, 0b0011_1111, 1, 2100L));
		// Expiry after 2 s reverts cleanly to live stack mask.
		state.recordOptimisticBlisterMask(2, MedicalAssetRegistry.ID_ANALGIN_BLISTER, 0b0011_0000, 1, 3000L);
		assertEquals(0b0011_1111, state.resolveBlisterMaskRaw(2, MedicalAssetRegistry.ID_ANALGIN_BLISTER, 0b0011_1111, 1, 5100L));

		// Cell pop animation must settle strictly at 1.0 when selected and 0.0 when deselected without tick oscillation!
		float pop = 0.0f;
		for (int t = 0; t < 12; t++) {
			float next = BlisterPackScreen.stepCellPopAnim(pop, true, 0.34f);
			assertTrue(next >= pop, "selected pill pop anim must be monotonic (no oscillation): " + pop + " -> " + next);
			pop = next;
		}
		assertEquals(1.0f, pop, 1e-6f);
		for (int t = 0; t < 12; t++) {
			float next = BlisterPackScreen.stepCellPopAnim(pop, false, 0.34f);
			assertTrue(next <= pop, "deselected pill pop anim must return monotonically: " + pop + " -> " + next);
			pop = next;
		}
		assertEquals(0.0f, pop, 1e-6f);
	}

	private static void assertDistinctBlisterCellRects(MedicalModelAssets assets, int expectedCells) {
		Set<String> domeNames = new HashSet<>(expectedCells);
		for (int i = 1; i <= expectedCells; i++) {
			domeNames.add("dome_" + i);
		}
		int pipX = 80;
		int pipY = 48;
		int pipW = 380;
		int pipH = 240;
		List<ProjectedBoneHit> hits = MedicalInspectionPipRenderer.projectStandaloneBoneHitboxes(
			assets, BlisterPackScreen.BLISTER_VIEW_YAW_DEG, BlisterPackScreen.BLISTER_VIEW_PITCH_DEG,
			Map.of(), pipX, pipY, pipW, pipH, domeNames
		);
		assertEquals(expectedCells, hits.size(), "all blister domes must project for " + assets.id());
		for (ProjectedBoneHit h : hits) {
			assertTrue(h.maxX() - h.minX() >= 20.0f, "projected blister cell too narrow: " + h);
			assertTrue(h.maxY() - h.minY() >= 20.0f, "projected blister cell too short: " + h);
			assertTrue(h.minX() >= pipX && h.maxX() <= pipX + pipW, "blister cell clipped horizontally: " + h);
			assertTrue(h.minY() >= pipY && h.maxY() <= pipY + pipH, "blister cell clipped vertically: " + h);
			var picked = MedicalInspectionPipRenderer.pickBoneAt(hits, h.centerX(), h.centerY());
			assertTrue(picked.isPresent() && picked.get().boneName().equals(h.boneName()),
				"center pick must resolve exact cell " + h.boneName());
		}
		for (int i = 0; i < hits.size(); i++) {
			for (int j = i + 1; j < hits.size(); j++) {
				ProjectedBoneHit a = hits.get(i);
				ProjectedBoneHit b = hits.get(j);
				boolean separated = a.maxX() < b.minX() || b.maxX() < a.minX()
					|| a.maxY() < b.minY() || b.maxY() < a.minY();
				assertTrue(separated, "blister cells must not overlap: " + a + " vs " + b);
			}
		}
	}
}

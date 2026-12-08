package com.sector0.client.uav;

import static org.junit.jupiter.api.Assertions.*;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.input.Sector0Keybinds.GrenadeInputController;
import com.sector0.client.protocol.Sector0Messages.GrenadeEvent;
import com.sector0.client.protocol.Sector0Messages.ThrowGrenade;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.EquipmentWorldRenderer.GrenadeAnimPhase;
import com.sector0.client.radio.EquipmentWorldRenderer.GrenadeFirstPersonPose;
import java.util.ArrayList;
import java.util.List;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;

final class GrenadeHandAnimationAndInputTest {
	private static final float DT = 0.05f;

	@Test
	void option1RmbHoldPullsPinLmbCooksSlotSwitchCancelsUncookedAndReleaseThrowsAtApex() {
		GrenadeInputController ctrl = new GrenadeInputController();
		List<ThrowGrenade> sent = new ArrayList<>();

		// 1) Hold RMB while holding M67 -> StartPinPull (0), IDLE -> PIN_PULLING -> PIN_HELD at 0.38s.
		ctrl.step(
			EquipmentAssetRegistry.ID_M67_GRENADE, 0,
			1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
			true, true, false, false, false, false, DT, sent::add
		);
		assertEquals(GrenadeAnimPhase.PIN_PULLING, ctrl.phase());
		assertEquals(EquipmentAssetRegistry.ID_M67_GRENADE, ctrl.activeGrenadeId());
		assertFalse(ctrl.isCooked());
		assertEquals(1, sent.size());
		assertEquals(0, sent.get(0).action(), "RMB hold must emit StartPinPull (0)");

		for (int i = 0; i < 8; i++) {
			ctrl.step(
				EquipmentAssetRegistry.ID_M67_GRENADE, 0,
				1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				true, false, false, false, false, false, DT, sent::add
			);
		}
		assertEquals(GrenadeAnimPhase.PIN_HELD, ctrl.phase(), "after >= 0.38s holding RMB must reach PIN_HELD");
		assertEquals(1, sent.size());

		// 2) Switch hotbar slot while uncooked -> CancelPin (4) + PIN_REINSERTING (0.22s) -> IDLE, zero throw!
		assertTrue(ctrl.isBlockingVanillaControls(), "PIN_HELD must block vanilla attack/use");
		ctrl.step(
			null, 1,
			1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
			true, false, false, false, false, false, DT, sent::add
		);
		assertEquals(GrenadeAnimPhase.PIN_REINSERTING, ctrl.phase());
		assertTrue(ctrl.isReinsertStowing());
		assertFalse(ctrl.isBlockingVanillaControls(), "slot-switch stow reinsert must not trap newly selected item");
		assertEquals(2, sent.size());
		assertEquals(4, sent.get(1).action(), "uncooked slot switch must emit CancelPin (4)");

		for (int i = 0; i < 5; i++) {
			ctrl.step(
				null, 1,
				1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				false, false, false, false, false, false, DT, sent::add
			);
		}
		assertEquals(GrenadeAnimPhase.IDLE, ctrl.phase(), "PIN_REINSERTING must finish cleanly to IDLE");
		assertTrue(sent.stream().noneMatch(m -> m.action() == 2 || m.action() == 3),
			"cancelled grenade must never emit a throw packet");

		// 3) Press R while holding RMB & uncooked -> CancelPin (4) + PIN_REINSERTING (keeping grenade in hand).
		sent.clear();
		ctrl.step(
			EquipmentAssetRegistry.ID_F1_GRENADE, 2,
			1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
			true, true, false, false, false, false, DT, sent::add
		);
		ctrl.step(
			EquipmentAssetRegistry.ID_F1_GRENADE, 2,
			1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
			true, false, false, false, false, true, DT, sent::add
		);
		assertEquals(GrenadeAnimPhase.PIN_REINSERTING, ctrl.phase());
		assertFalse(ctrl.isReinsertStowing(), "R cancel keeps grenade in hand rather than stowing");
		assertTrue(ctrl.isBlockingVanillaControls(), "in-hand R reinsert keeps blocking vanilla controls");
		assertEquals(2, sent.size());
		assertEquals(4, sent.get(1).action(), "R cancel while uncooked must emit CancelPin (4)");
		for (int i = 0; i < 5; i++) {
			ctrl.step(
				EquipmentAssetRegistry.ID_F1_GRENADE, 2,
				1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				false, false, false, false, false, false, DT, sent::add
			);
		}
		assertEquals(GrenadeAnimPhase.IDLE, ctrl.phase());

		// 3b) Press R then switch hotbar slot within 0.22s -> flips reinsertStow=true so new item isn't blocked/hidden.
		sent.clear();
		ctrl.step(
			EquipmentAssetRegistry.ID_F1_GRENADE, 2,
			1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
			true, true, false, false, false, false, DT, sent::add
		);
		ctrl.step(
			EquipmentAssetRegistry.ID_F1_GRENADE, 2,
			1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
			true, false, false, false, false, true, DT, sent::add
		);
		assertEquals(GrenadeAnimPhase.PIN_REINSERTING, ctrl.phase());
		assertFalse(ctrl.isReinsertStowing());
		ctrl.step(
			null, 4,
			1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
			false, false, false, false, false, false, DT, sent::add
		);
		assertEquals(GrenadeAnimPhase.PIN_REINSERTING, ctrl.phase());
		assertTrue(ctrl.isReinsertStowing(), "switching hotbar slot mid-reinsert must flip reinsertStow=true");
		assertFalse(ctrl.isBlockingVanillaControls(), "slot switch mid-reinsert must immediately unblock newly selected item");
		assertEquals(2, sent.size(), "slot switch mid-reinsert must not send a duplicate CancelPin");
		for (int i = 0; i < 4; i++) {
			ctrl.step(
				null, 4,
				1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				false, false, false, false, false, false, DT, sent::add
			);
		}
		assertEquals(GrenadeAnimPhase.IDLE, ctrl.phase());

		// 4) Hold RMB + early LMB tap -> queues pendingCook, fires StartCook (1) once elapsed >= 0.30s;
		//    then switching hotbar slot while COOKED must NOT emit CancelPin (4)!
		sent.clear();
		ctrl.step(
			EquipmentAssetRegistry.ID_M67_GRENADE, 0,
			1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
			true, true, false, false, false, false, DT, sent::add
		);
		// Tap LMB early at t=0.10s (before 0.30s) -> pendingCook must wait until >= 0.30s.
		for (int i = 0; i < 5; i++) {
			boolean lmbTap = (i == 1);
			ctrl.step(
				EquipmentAssetRegistry.ID_M67_GRENADE, 0,
				1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				true, false, lmbTap, lmbTap, false, false, DT, sent::add
			);
		}
		assertFalse(ctrl.isCooked(), "must not cook before 0.30s elapsed");
		// Tick 6 reaches 0.30s -> fires StartCook (1).
		ctrl.step(
			EquipmentAssetRegistry.ID_M67_GRENADE, 0,
			1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
			true, false, false, false, false, false, DT, sent::add
		);
		assertTrue(ctrl.isCooked());
		assertEquals(2, sent.size());
		assertEquals(1, sent.get(1).action(), "LMB while holding RMB must emit StartCook (1)");

		// If last grenade in same slot (0) is consumed by server on cook (heldItemId becomes null), stay armed!
		ctrl.step(
			null, 0,
			1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
			true, false, false, false, false, false, DT, sent::add
		);
		assertTrue(ctrl.isCooked(), "consuming last grenade in same slot on cook must not cancel local throw");
		assertEquals(GrenadeAnimPhase.PIN_PULLING, ctrl.phase());

		// Switching hotbar slot (0 -> 3) while cooked must clear local state with ZERO CancelPin (4).
		ctrl.step(
			null, 3,
			1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
			true, false, false, false, false, false, DT, sent::add
		);
		assertEquals(GrenadeAnimPhase.IDLE, ctrl.phase());
		assertTrue(sent.stream().noneMatch(m -> m.action() == 4),
			"cooked slot switch must never send CancelPin (4)");

		// 5) Overhand RMB release -> THROW_WINDUP (0.15s) -> emits ThrowHigh (2) ONLY at apex >= 0.15s
		//    using live eye/look -> THROW_FOLLOW_THROUGH (0.15s) -> IDLE.
		sent.clear();
		ctrl.step(
			EquipmentAssetRegistry.ID_M67_GRENADE, 0,
			1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
			true, true, false, false, false, false, DT, sent::add
		);
		for (int i = 0; i < 8; i++) {
			ctrl.step(
				EquipmentAssetRegistry.ID_M67_GRENADE, 0,
				1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				true, false, false, false, false, false, DT, sent::add
			);
		}
		assertEquals(GrenadeAnimPhase.PIN_HELD, ctrl.phase());

		// Release RMB -> enters THROW_WINDUP, throw packet NOT sent yet!
		ctrl.step(
			EquipmentAssetRegistry.ID_M67_GRENADE, 0,
			1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
			false, false, false, false, false, false, DT, sent::add
		);
		assertEquals(GrenadeAnimPhase.THROW_WINDUP, ctrl.phase());
		assertTrue(ctrl.isBlockingVanillaControls(), "THROW_WINDUP must block vanilla attack/use");
		assertEquals(1, sent.size(), "throw must wait for 0.15s over-shoulder apex");

		// Two ticks (0.10s) -> still winding up, still no throw packet, duplicate RMB ignored!
		for (int i = 0; i < 2; i++) {
			ctrl.step(
				EquipmentAssetRegistry.ID_M67_GRENADE, 0,
				2.0, 3.0, 4.0, 0.0f, 0.2f, -0.98f,
				true, true, false, false, false, false, DT, sent::add
			);
			assertEquals(GrenadeAnimPhase.THROW_WINDUP, ctrl.phase());
			assertEquals(1, sent.size(), "throw must not fire before 0.15s windup completes");
		}
		// Third tick reaches 0.15s -> emits ThrowHigh (2) with live eye/look & enters THROW_FOLLOW_THROUGH!
		ctrl.step(
			EquipmentAssetRegistry.ID_M67_GRENADE, 0,
			5.0, 6.0, 7.0, 0.0f, 0.4f, -0.91f,
			false, false, false, false, false, false, DT, sent::add
		);
		assertEquals(GrenadeAnimPhase.THROW_FOLLOW_THROUGH, ctrl.phase());
		assertTrue(ctrl.isBlockingVanillaControls(), "THROW_FOLLOW_THROUGH must block vanilla attack/use until IDLE");
		assertEquals(2, sent.size());
		assertEquals(2, sent.get(1).action(), "overhand release must emit ThrowHigh (2) at apex");
		assertArrayEquals(new double[] {5.0, 6.0, 7.0}, sent.get(1).eyePos(), 1e-6);
		assertArrayEquals(new float[] {0.0f, 0.4f, -0.91f}, sent.get(1).throwDir(), 1e-5f);

		// Duplicate RMB during follow-through is ignored until 0.15s follow-through finishes.
		for (int i = 0; i < 2; i++) {
			ctrl.step(
				EquipmentAssetRegistry.ID_M67_GRENADE, 0,
				5.0, 6.0, 7.0, 0.0f, 0.4f, -0.91f,
				true, true, false, false, false, false, DT, sent::add
			);
			assertEquals(GrenadeAnimPhase.THROW_FOLLOW_THROUGH, ctrl.phase());
			assertEquals(2, sent.size());
		}
		ctrl.step(
			EquipmentAssetRegistry.ID_M67_GRENADE, 0,
			5.0, 6.0, 7.0, 0.0f, 0.4f, -0.91f,
			false, false, false, false, false, false, DT, sent::add
		);
		assertEquals(GrenadeAnimPhase.IDLE, ctrl.phase());

		// 6) Shift + RMB release -> ThrowUnderhand (3) emitted at 0.15s apex (even from early PIN_PULLING!).
		sent.clear();
		ctrl.step(
			EquipmentAssetRegistry.ID_F1_GRENADE, 1,
			1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
			true, true, false, false, true, false, DT, sent::add
		);
		ctrl.step(
			EquipmentAssetRegistry.ID_F1_GRENADE, 1,
			1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
			false, false, false, false, true, false, DT, sent::add
		);
		assertEquals(GrenadeAnimPhase.THROW_WINDUP, ctrl.phase());
		assertTrue(ctrl.isUnderhand());
		for (int i = 0; i < 3; i++) {
			ctrl.step(
				EquipmentAssetRegistry.ID_F1_GRENADE, 1,
				1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				false, false, false, false, true, false, DT, sent::add
			);
		}
		assertEquals(2, sent.size());
		assertEquals(3, sent.get(1).action(), "Shift + RMB release must emit ThrowUnderhand (3) at apex");
		assertEquals(GrenadeAnimPhase.THROW_FOLLOW_THROUGH, ctrl.phase());

		// 7) HUD prompts match Option-1 Russian controls and hide cleanly during IDLE / THROW phases.
		assertEquals(
			"ЧЕКА В РУКЕ · [ОТПУСТИ ПКМ] БРОСОК · [ЛКМ] СКОБА · [R / СЛОТ] ОТМЕНА",
			UavHudOverlay.resolveInfantryGrenadeHint(EquipmentAssetRegistry.ID_M67_GRENADE, GrenadeAnimPhase.PIN_HELD, false)
		);
		assertEquals(
			"СКОБА ОТПУЩЕНА — БРОСАЙ! [ОТПУСТИ ПКМ]",
			UavHudOverlay.resolveInfantryGrenadeHint(EquipmentAssetRegistry.ID_F1_GRENADE, GrenadeAnimPhase.PIN_HELD, true)
		);
		assertEquals(
			"ЧЕКА ВСТАВЛЯЕТСЯ...",
			UavHudOverlay.resolveInfantryGrenadeHint(EquipmentAssetRegistry.ID_M67_GRENADE, GrenadeAnimPhase.PIN_REINSERTING, false)
		);
		assertEquals("", UavHudOverlay.resolveInfantryGrenadeHint(EquipmentAssetRegistry.ID_M67_GRENADE, GrenadeAnimPhase.IDLE, false));
		assertEquals("", UavHudOverlay.resolveInfantryGrenadeHint(EquipmentAssetRegistry.ID_M67_GRENADE, GrenadeAnimPhase.THROW_WINDUP, false));
		assertEquals("", UavHudOverlay.resolveInfantryGrenadeHint(EquipmentAssetRegistry.ID_M67_GRENADE, GrenadeAnimPhase.THROW_FOLLOW_THROUGH, true));
		assertEquals(4.2f, UavHudOverlay.resolveGrenadeCookDurationS(EquipmentAssetRegistry.ID_M67_GRENADE), 1e-6f);
		assertEquals(3.8f, UavHudOverlay.resolveGrenadeCookDurationS(EquipmentAssetRegistry.ID_F1_GRENADE), 1e-6f);
	}

	@Test
	void uncookedThrowSpoonDebrisDeduplicatesSubsequentLocalServerSpoonEvent() {
		int prevLocalId = Sector0ClientMod.worldState().localPlayerEntityId();
		try {
			EquipmentWorldRenderer.clearEphemeralState();
			Sector0ClientMod.worldState().setLocalPlayerEntityId(77);

			EquipmentWorldRenderer.triggerLocalGrenadeSpoonDebris(EquipmentAssetRegistry.ID_M67_GRENADE);
			assertEquals(1, EquipmentWorldRenderer.activeGrenadeSpoonDebris().size(),
				"local uncooked release must spawn exactly one spoon debris");

			EquipmentWorldRenderer.setLocalGrenadeAnimState(
				EquipmentAssetRegistry.ID_M67_GRENADE,
				GrenadeAnimPhase.THROW_FOLLOW_THROUGH,
				0.0f, GrenadeInputController.THROW_FOLLOW_THROUGH_DURATION_S,
				1.0f, false, false, 1.0f, false
			);
			EquipmentWorldRenderer.setLocalGrenadeAnimState(
				null,
				GrenadeAnimPhase.IDLE,
				0.0f, GrenadeInputController.PIN_PULL_DURATION_S,
				0.0f, false, false, 1.0f, false
			);

			EquipmentWorldRenderer.onGrenadeEvent(new GrenadeEvent(
				501, 77, EquipmentAssetRegistry.ID_M67_GRENADE, 1,
				new double[] {1.0, 2.0, 3.0}, new float[] {0.0f, 0.0f, -1.0f}, new float[] {0.0f, 1.0f, 0.0f}, 4.2f
			), 1_000L);
			assertEquals(1, EquipmentWorldRenderer.activeGrenadeSpoonDebris().size(),
				"matching local SpoonPopped event after uncooked throw must be suppressed");

			EquipmentWorldRenderer.onGrenadeEvent(new GrenadeEvent(
				502, 88, EquipmentAssetRegistry.ID_F1_GRENADE, 1,
				new double[] {5.0, 2.0, 3.0}, new float[] {0.0f, 0.0f, -1.0f}, new float[] {0.0f, 1.0f, 0.0f}, 3.8f
			), 1_020L);
			assertEquals(2, EquipmentWorldRenderer.activeGrenadeSpoonDebris().size(),
				"remote player SpoonPopped event must still spawn spoon debris");

			EquipmentWorldRenderer.clearEphemeralState();
			assertTrue(EquipmentWorldRenderer.activeGrenadeSpoonDebris().isEmpty());
			EquipmentWorldRenderer.onGrenadeEvent(new GrenadeEvent(
				503, 77, EquipmentAssetRegistry.ID_M67_GRENADE, 1,
				new double[] {1.0, 2.0, 3.0}, new float[] {0.0f, 0.0f, -1.0f}, new float[] {0.0f, 1.0f, 0.0f}, 4.2f
			), 2_000L);
			assertEquals(1, EquipmentWorldRenderer.activeGrenadeSpoonDebris().size(),
				"clearEphemeralState must reset local spoon debris dedup timestamp");
		} finally {
			EquipmentWorldRenderer.clearEphemeralState();
			Sector0ClientMod.worldState().setLocalPlayerEntityId(prevLocalId);
		}
	}

	@Test
	void twoHandGrenadeAnimationTracksPinInLeftHandTremorReinsertAndOverShoulderThrowForM67AndF1() {
		for (String grenadeId : List.of(
			EquipmentAssetRegistry.ID_M67_GRENADE,
			EquipmentAssetRegistry.ID_F1_GRENADE
		)) {
			// 1) IDLE pose baseline (right-handed, sideSign = +1).
			GrenadeFirstPersonPose idle = EquipmentWorldRenderer.computeGrenadePose(
				grenadeId, GrenadeAnimPhase.IDLE, 0.0f, 0.0f, false, false, 1.0f
			);
			assertTrue(idle.grenadeVisible(), grenadeId + " grenade must be visible in IDLE");
			assertTrue(idle.pinRingVisible(), grenadeId + " pin_ring must be visible in IDLE");
			assertTrue(idle.spoonVisible(), grenadeId + " safety_spoon must be visible in IDLE");
			assertFalse(idle.offHandVisible(), grenadeId + " off-hand must stay lowered in IDLE");
			assertEquals(0.0f, idle.pinRingViewPos().distance(idle.fuzeHeadViewPos()), 1e-4f,
				grenadeId + " pin_ring must sit seated in fuze_head at IDLE");

			// 2) PIN_PULLING -> off-hand hooks onto pin_ring and extracts it cleanly sideways.
			GrenadeFirstPersonPose hookPose = EquipmentWorldRenderer.computeGrenadePose(
				grenadeId, GrenadeAnimPhase.PIN_PULLING, 0.48f, 0.18f, false, false, 1.0f
			);
			assertTrue(hookPose.offHandVisible());
			assertTrue(hookPose.offHandWrist().distance(hookPose.pinRingViewPos()) < 0.03f,
				grenadeId + " off-hand must hook onto pin_ring during pull");

			// 3) PIN_HELD -> detached pin_ring visibly carried in left hand, separated from fuze_head,
			//    with smooth, bounded multi-frequency adrenaline tremor on BOTH hands!
			GrenadeFirstPersonPose pullEnd = EquipmentWorldRenderer.computeGrenadePose(
				grenadeId, GrenadeAnimPhase.PIN_PULLING, 1.0f, 0.50f, false, false, 1.0f
			);
			GrenadeFirstPersonPose heldA = EquipmentWorldRenderer.computeGrenadePose(
				grenadeId, GrenadeAnimPhase.PIN_HELD, 0.0f, 0.50f, false, false, 1.0f
			);
			assertEquals(0.0f, pullEnd.grenadePos().distance(heldA.grenadePos()), 1e-4f,
				grenadeId + " PIN_PULLING(1.0) -> PIN_HELD(0.0) must be continuous");
			assertEquals(0.0f, pullEnd.pinRingViewPos().distance(heldA.pinRingViewPos()), 1e-4f,
				grenadeId + " pin_ring must transition seamlessly from PIN_PULLING to PIN_HELD");
			assertTrue(heldA.grenadeVisible());
			assertTrue(heldA.pinRingVisible(), grenadeId + " detached pin_ring must stay visible in PIN_HELD");
			assertTrue(heldA.offHandVisible(), grenadeId + " off-hand must stay visible holding pin in PIN_HELD");
			assertTrue(heldA.spoonVisible(), grenadeId + " spoon stays intact when uncooked");
			float wristToPin = heldA.offHandWrist().distance(heldA.pinRingViewPos());
			assertTrue(wristToPin < 0.03f,
				grenadeId + " left wrist must hold detached pin_ring (< 0.03m), got " + wristToPin);
			float pinToFuze = heldA.pinRingViewPos().distance(heldA.fuzeHeadViewPos());
			assertTrue(pinToFuze >= 0.10f,
				grenadeId + " detached pin_ring must separate clearly from fuze_head (>= 0.10m), got " + pinToFuze);

			// Sample tremor across 60 frames (dt = 0.016s) for BOTH uncooked and cooked.
			for (boolean cooked : new boolean[] {false, true}) {
				float maxMainNorm = 0.0f;
				float maxOffNorm = 0.0f;
				float maxMainStep = 0.0f;
				float maxOffStep = 0.0f;
				Vector3f prevMain = null;
				Vector3f prevOff = null;
				for (int f = 0; f < 60; f++) {
					float t = f * 0.016f;
					GrenadeFirstPersonPose p = EquipmentWorldRenderer.computeGrenadePose(
						grenadeId, GrenadeAnimPhase.PIN_HELD, 0.5f, t, cooked, false, 1.0f
					);
					assertEquals(!cooked, p.spoonVisible(), grenadeId + " spoon hides when cooked");
					assertTrue(p.offHandWrist().distance(p.pinRingViewPos()) < 0.03f,
						grenadeId + " pin_ring must stay locked to off-hand during tremor");
					Vector3f mt = p.mainHandTremor();
					Vector3f ot = p.offHandTremor();
					maxMainNorm = Math.max(maxMainNorm, mt.length());
					maxOffNorm = Math.max(maxOffNorm, ot.length());
					if (prevMain != null) {
						maxMainStep = Math.max(maxMainStep, mt.distance(prevMain));
						maxOffStep = Math.max(maxOffStep, ot.distance(prevOff));
					}
					prevMain = mt;
					prevOff = ot;
				}
				assertTrue(maxMainNorm > 0.002f && maxMainNorm <= 0.012f,
					grenadeId + " main tremor must be non-zero & bounded <= 0.012m (cooked=" + cooked + "), got " + maxMainNorm);
				assertTrue(maxOffNorm > 0.002f && maxOffNorm <= 0.012f,
					grenadeId + " off-hand tremor must be non-zero & bounded <= 0.012m (cooked=" + cooked + "), got " + maxOffNorm);
				assertTrue(maxMainStep < 0.003f && maxOffStep < 0.003f,
					grenadeId + " tremor must be smooth with zero step discontinuities, got main=" + maxMainStep + " off=" + maxOffStep);
			}

			// 4) PIN_REINSERTING -> pin_ring returns smoothly into fuze_head by t = 0.70 (distance < 0.02m).
			GrenadeFirstPersonPose reinsertStart = EquipmentWorldRenderer.computeGrenadePose(
				grenadeId, GrenadeAnimPhase.PIN_REINSERTING, 0.0f, 1.0f, false, false, 1.0f
			);
			GrenadeFirstPersonPose reinsertMid = EquipmentWorldRenderer.computeGrenadePose(
				grenadeId, GrenadeAnimPhase.PIN_REINSERTING, 0.35f, 1.08f, false, false, 1.0f
			);
			GrenadeFirstPersonPose reinsertSeated = EquipmentWorldRenderer.computeGrenadePose(
				grenadeId, GrenadeAnimPhase.PIN_REINSERTING, 0.70f, 1.15f, false, false, 1.0f
			);
			float dStart = reinsertStart.pinRingViewPos().distance(reinsertStart.fuzeHeadViewPos());
			float dMid = reinsertMid.pinRingViewPos().distance(reinsertMid.fuzeHeadViewPos());
			float dSeated = reinsertSeated.pinRingViewPos().distance(reinsertSeated.fuzeHeadViewPos());
			assertTrue(dMid < dStart, grenadeId + " pin_ring must move closer to fuze_head during reinsert");
			assertTrue(dSeated < 0.02f,
				grenadeId + " pin_ring must seat back in fuze_head at t=0.70 (< 0.02m), got " + dSeated);

			// 5) THROW_WINDUP (overhand) -> main hand winds up high above right shoulder while off-hand drops pin down-left.
			GrenadeFirstPersonPose windupMid = EquipmentWorldRenderer.computeGrenadePose(
				grenadeId, GrenadeAnimPhase.THROW_WINDUP, 0.35f, 2.0f, false, false, 1.0f
			);
			GrenadeFirstPersonPose windupApex = EquipmentWorldRenderer.computeGrenadePose(
				grenadeId, GrenadeAnimPhase.THROW_WINDUP, 1.0f, 2.15f, false, false, 1.0f
			);
			assertTrue(windupApex.grenadeVisible(), grenadeId + " grenade remains in hand during windup");
			assertTrue(windupApex.mainHandWrist().y > idle.mainHandWrist().y + 0.18f,
				grenadeId + " overhand windup must raise main hand above shoulder (> idleY+0.18), got "
					+ windupApex.mainHandWrist().y + " vs idle " + idle.mainHandWrist().y);
			assertTrue(windupApex.mainHandWrist().x > idle.mainHandWrist().x + 0.12f,
				grenadeId + " overhand windup must sweep main hand outside right shoulder (> idleX+0.12), got "
					+ windupApex.mainHandWrist().x + " vs idle " + idle.mainHandWrist().x);
			assertTrue(windupMid.pinRingViewPos().y < heldA.pinRingViewPos().y - 0.03f,
				grenadeId + " off-hand must flick/drop pin_ring downward-left during throw windup");
			assertFalse(windupApex.pinRingVisible(), grenadeId + " dropped pin_ring must leave view by end of windup");

			// Left-handed mirror check (sideSign = -1.0f) mirrors X cleanly above left shoulder!
			GrenadeFirstPersonPose idleLeft = EquipmentWorldRenderer.computeGrenadePose(
				grenadeId, GrenadeAnimPhase.IDLE, 0.0f, 0.0f, false, false, -1.0f
			);
			GrenadeFirstPersonPose windupLeft = EquipmentWorldRenderer.computeGrenadePose(
				grenadeId, GrenadeAnimPhase.THROW_WINDUP, 1.0f, 2.15f, false, false, -1.0f
			);
			assertTrue(windupLeft.mainHandWrist().x < idleLeft.mainHandWrist().x - 0.12f,
				grenadeId + " left-handed overhand windup must mirror cleanly above left shoulder");

			// 6) THROW_FOLLOW_THROUGH -> grenade released (hidden), main arm whips forward-downward!
			GrenadeFirstPersonPose followStart = EquipmentWorldRenderer.computeGrenadePose(
				grenadeId, GrenadeAnimPhase.THROW_FOLLOW_THROUGH, 0.0f, 2.15f, false, false, 1.0f
			);
			GrenadeFirstPersonPose followMid = EquipmentWorldRenderer.computeGrenadePose(
				grenadeId, GrenadeAnimPhase.THROW_FOLLOW_THROUGH, 0.40f, 2.21f, false, false, 1.0f
			);
			GrenadeFirstPersonPose followEnd = EquipmentWorldRenderer.computeGrenadePose(
				grenadeId, GrenadeAnimPhase.THROW_FOLLOW_THROUGH, 1.0f, 2.30f, false, false, 1.0f
			);
			assertFalse(followStart.grenadeVisible(), grenadeId + " grenade must hide on release");
			assertEquals(0.0f, windupApex.mainHandWrist().distance(followStart.mainHandWrist()), 1e-4f,
				grenadeId + " THROW_WINDUP(1.0) -> THROW_FOLLOW_THROUGH(0.0) wrist must be continuous");
			assertFalse(followEnd.grenadeVisible());
			assertFalse(followEnd.pinRingVisible());
			assertTrue(followMid.mainHandWrist().z < followStart.mainHandWrist().z - 0.12f,
				grenadeId + " follow-through must whip forward into -Z");
			assertTrue(followEnd.mainHandWrist().y < followStart.mainHandWrist().y - 0.25f,
				grenadeId + " follow-through must finish downward across front");
		}
	}
}

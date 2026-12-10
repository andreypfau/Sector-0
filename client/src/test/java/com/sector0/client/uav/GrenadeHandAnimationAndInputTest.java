package com.sector0.client.uav;

import static org.junit.jupiter.api.Assertions.*;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.input.Sector0Keybinds;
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

		// 5) Overhand RMB release -> THROW_WINDUP (0.18s) -> emits ThrowHigh (2) ONLY at apex >= 0.18s
		//    using live eye/look -> THROW_FOLLOW_THROUGH (0.32s) -> IDLE.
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
		assertEquals(1, sent.size(), "throw must wait for 0.18s over-shoulder apex");

		// Three ticks (0.15s < 0.18s) -> still winding up, still no throw packet, duplicate RMB ignored!
		for (int i = 0; i < 3; i++) {
			ctrl.step(
				EquipmentAssetRegistry.ID_M67_GRENADE, 0,
				2.0, 3.0, 4.0, 0.0f, 0.2f, -0.98f,
				true, true, false, false, false, false, DT, sent::add
			);
			assertEquals(GrenadeAnimPhase.THROW_WINDUP, ctrl.phase());
			assertEquals(1, sent.size(), "throw must not fire before 0.18s windup completes");
		}
		// Fourth tick reaches 0.20s >= 0.18s -> emits ThrowHigh (2) with live eye/look & enters THROW_FOLLOW_THROUGH!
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

		// Duplicate RMB during follow-through is ignored until 0.32s follow-through finishes (6 ticks = 0.30s < 0.32s, 7th tick = 0.35s -> IDLE).
		for (int i = 0; i < 6; i++) {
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

		// 6) Shift + RMB release -> ThrowUnderhand (3) emitted at 0.18s apex (even from early PIN_PULLING!).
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
		for (int i = 0; i < 4; i++) {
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
			// Main-hand centerline must sit cleanly outward/below grenade body so arm never pierces through the shell.
			assertTrue(
				idle.mainHandWrist().x > idle.grenadePos().x + 0.045f
					&& idle.mainHandWrist().y < idle.grenadePos().y - 0.035f,
				grenadeId + " main wrist must hold grenade from outer-lower palm without clipping into body"
			);

			// 2) PIN_PULLING -> off-hand hooks onto pin_ring at palm-surface radius and extracts it cleanly sideways.
			GrenadeFirstPersonPose hookPose = EquipmentWorldRenderer.computeGrenadePose(
				grenadeId, GrenadeAnimPhase.PIN_PULLING, 0.48f, 0.18f, false, false, 1.0f
			);
			assertTrue(hookPose.offHandVisible());
			float hookDist = hookPose.offHandWrist().distance(hookPose.pinRingViewPos());
			assertTrue(hookDist >= 0.04f && hookDist <= 0.075f,
				grenadeId + " off-hand must hook pin_ring at palm-surface clearance (0.04..0.075m), got " + hookDist);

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
			assertTrue(wristToPin >= 0.04f && wristToPin <= 0.075f,
				grenadeId + " left wrist must hold detached pin_ring at palm clearance (0.04..0.075m), got " + wristToPin);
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
					float tremorPinDist = p.offHandWrist().distance(p.pinRingViewPos());
					assertTrue(tremorPinDist >= 0.04f && tremorPinDist <= 0.075f,
						grenadeId + " pin_ring must stay locked to off-hand at palm clearance during tremor, got " + tremorPinDist);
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

	@Test
	void lastMainhandGrenadeCookedWithOffhandRadioStaysArmedAndThrowsCleanly() {
		List<ThrowGrenade> sent = new ArrayList<>();
		try {
			Sector0Keybinds.clearGrenadeLocalState();
			EquipmentWorldRenderer.clearEphemeralState();

			// 1) Mainhand M67 + offhand tactical_radio: pull pin and cook (StartCook at >= 0.30s).
			Sector0Keybinds.stepOnFootGrenade(
				EquipmentAssetRegistry.ID_M67_GRENADE, EquipmentAssetRegistry.ID_TACTICAL_RADIO, 0,
				1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				true, true, false, false, false, false, sent::add
			);
			assertEquals(GrenadeAnimPhase.PIN_PULLING, Sector0Keybinds.grenadeController().phase());
			assertFalse(Sector0Keybinds.grenadeController().isFromOffHand());
			assertFalse(EquipmentWorldRenderer.isLocalGrenadeInOffHand());

			for (int tick = 0; tick < 8; tick++) {
				boolean lmbTap = (tick == 2);
				Sector0Keybinds.stepOnFootGrenade(
					EquipmentAssetRegistry.ID_M67_GRENADE, EquipmentAssetRegistry.ID_TACTICAL_RADIO, 0,
					1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
					true, false, lmbTap, lmbTap, false, false, sent::add
				);
			}
			assertTrue(Sector0Keybinds.isGrenadeCooked());
			assertEquals(GrenadeAnimPhase.PIN_HELD, Sector0Keybinds.grenadeController().phase());
			assertEquals(2, sent.size());
			assertEquals(1, sent.get(1).action(), "must emit StartCook (1)");

			// 2) Server consumes the last mainhand M67 -> mainHandId becomes null while offhand holds tactical_radio.
			//    Controller must stay armed, block vanilla/offhand-radio controls, and keep !isFromOffHand().
			Sector0Keybinds.stepOnFootGrenade(
				null, EquipmentAssetRegistry.ID_TACTICAL_RADIO, 0,
				1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				true, false, false, false, false, false, sent::add
			);
			assertTrue(Sector0Keybinds.isGrenadeCooked(),
				"empty mainhand after StartCook with offhand tactical_radio must keep grenade armed");
			assertEquals(GrenadeAnimPhase.PIN_HELD, Sector0Keybinds.grenadeController().phase());
			assertTrue(Sector0Keybinds.isGrenadeBlockingVanillaControls(),
				"cooked mainhand grenade must keep blocking vanilla/offhand controls");
			assertFalse(Sector0Keybinds.grenadeController().isFromOffHand(),
				"cooked mainhand grenade must preserve !isFromOffHand()");
			assertFalse(EquipmentWorldRenderer.isLocalGrenadeInOffHand(),
				"renderer must stay on mainhand arm when offhand holds tactical_radio");

			// Even if offhand holds another grenade (F1) or uav_battery, mainhand cooked state stays on mainhand.
			Sector0Keybinds.stepOnFootGrenade(
				null, EquipmentAssetRegistry.ID_F1_GRENADE, 0,
				1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				true, false, false, false, false, false, sent::add
			);
			assertTrue(Sector0Keybinds.isGrenadeCooked());
			assertFalse(Sector0Keybinds.grenadeController().isFromOffHand());
			assertFalse(EquipmentWorldRenderer.isLocalGrenadeInOffHand());

			// 3) Release RMB -> winds up 0.18s -> emits ThrowHigh (2) cleanly!
			Sector0Keybinds.stepOnFootGrenade(
				null, EquipmentAssetRegistry.ID_TACTICAL_RADIO, 0,
				4.0, 5.0, 6.0, 0.0f, 0.25f, -0.97f,
				false, false, false, false, false, false, sent::add
			);
			assertEquals(GrenadeAnimPhase.THROW_WINDUP, Sector0Keybinds.grenadeController().phase());
			assertTrue(Sector0Keybinds.isGrenadeBlockingVanillaControls());
			for (int tick = 0; tick < 4; tick++) {
				Sector0Keybinds.stepOnFootGrenade(
					null, EquipmentAssetRegistry.ID_TACTICAL_RADIO, 0,
					4.0, 5.0, 6.0, 0.0f, 0.25f, -0.97f,
					false, false, false, false, false, false, sent::add
				);
			}
			assertEquals(3, sent.size());
			assertEquals(2, sent.get(2).action(), "RMB release must emit ThrowHigh (2)");
			assertTrue(sent.stream().noneMatch(m -> m.action() == 4), "cooked flow must never emit CancelPin");
			assertEquals(GrenadeAnimPhase.THROW_FOLLOW_THROUGH, Sector0Keybinds.grenadeController().phase());
		} finally {
			Sector0Keybinds.clearGrenadeLocalState();
			EquipmentWorldRenderer.clearEphemeralState();
		}
	}

	@Test
	void offhandSingleGrenadeCookPreservesOffhandFlagAndThrowsCleanly() {
		List<ThrowGrenade> sent = new ArrayList<>();
		try {
			Sector0Keybinds.clearGrenadeLocalState();
			EquipmentWorldRenderer.clearEphemeralState();

			// Guard: mainhand tactical_radio + offhand F1 must NOT hijack RMB into offhand grenade pull.
			Sector0Keybinds.stepOnFootGrenade(
				EquipmentAssetRegistry.ID_TACTICAL_RADIO, EquipmentAssetRegistry.ID_F1_GRENADE, 0,
				1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				true, true, false, false, false, false, sent::add
			);
			assertEquals(GrenadeAnimPhase.IDLE, Sector0Keybinds.grenadeController().phase());
			assertTrue(sent.isEmpty());

			// 1) Empty mainhand + single F1 in offhand -> starts in offhand and flags renderer offhand.
			Sector0Keybinds.stepOnFootGrenade(
				null, EquipmentAssetRegistry.ID_F1_GRENADE, 0,
				1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				true, true, false, false, false, false, sent::add
			);
			assertEquals(GrenadeAnimPhase.PIN_PULLING, Sector0Keybinds.grenadeController().phase());
			assertTrue(Sector0Keybinds.grenadeController().isFromOffHand(),
				"offhand grenade pull must set isFromOffHand()");
			assertTrue(EquipmentWorldRenderer.isLocalGrenadeInOffHand(),
				"renderer must track offhand arm for offhand grenade");

			// 2) Cook offhand grenade -> StartCook (1) consumes the single offhand stack (offHandId -> null).
			for (int tick = 0; tick < 8; tick++) {
				boolean lmbTap = (tick == 2);
				Sector0Keybinds.stepOnFootGrenade(
					null, EquipmentAssetRegistry.ID_F1_GRENADE, 0,
					1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
					true, false, lmbTap, lmbTap, false, false, sent::add
				);
			}
			assertTrue(Sector0Keybinds.isGrenadeCooked());
			assertEquals(2, sent.size());
			assertEquals(1, sent.get(1).action());

			// After consumption (offHandId == null, even if hotbar slot changes), stay armed on offhand arm!
			Sector0Keybinds.stepOnFootGrenade(
				null, null, 2,
				1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				true, false, false, false, false, false, sent::add
			);
			assertTrue(Sector0Keybinds.isGrenadeCooked(),
				"consuming last offhand grenade on StartCook must keep grenade armed");
			assertEquals(GrenadeAnimPhase.PIN_HELD, Sector0Keybinds.grenadeController().phase());
			assertTrue(Sector0Keybinds.grenadeController().isFromOffHand(),
				"empty offhand after StartCook must preserve isFromOffHand()");
			assertTrue(EquipmentWorldRenderer.isLocalGrenadeInOffHand(),
				"empty offhand after StartCook must keep rendering on offhand arm (no flip to mainhand)");

			// 3) Release RMB -> throws cleanly at apex while staying on offhand arm until IDLE.
			Sector0Keybinds.stepOnFootGrenade(
				null, null, 2,
				2.0, 3.0, 4.0, 0.0f, 0.1f, -0.99f,
				false, false, false, false, false, false, sent::add
			);
			assertEquals(GrenadeAnimPhase.THROW_WINDUP, Sector0Keybinds.grenadeController().phase());
			assertTrue(EquipmentWorldRenderer.isLocalGrenadeInOffHand());
			for (int tick = 0; tick < 4; tick++) {
				Sector0Keybinds.stepOnFootGrenade(
					null, null, 2,
					2.0, 3.0, 4.0, 0.0f, 0.1f, -0.99f,
					false, false, false, false, false, false, sent::add
				);
			}
			assertEquals(3, sent.size());
			assertEquals(2, sent.get(2).action(), "offhand RMB release must emit ThrowHigh (2)");
			assertTrue(EquipmentWorldRenderer.isLocalGrenadeInOffHand());
		} finally {
			Sector0Keybinds.clearGrenadeLocalState();
			EquipmentWorldRenderer.clearEphemeralState();
		}
	}

	@Test
	void screenOpenDuringCookedHoldPreservesControllerAndDuringCookedWindupFlushesThrow() {
		List<ThrowGrenade> sent = new ArrayList<>();
		try {
			Sector0Keybinds.clearGrenadeLocalState();
			EquipmentWorldRenderer.clearEphemeralState();

			// 1) Cooked hold + screen open (alive) preserves cooked controller state so closing screen throws cleanly.
			Sector0Keybinds.stepOnFootGrenade(
				EquipmentAssetRegistry.ID_M67_GRENADE, null, 0,
				1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				true, true, false, false, false, false, sent::add
			);
			for (int tick = 0; tick < 8; tick++) {
				boolean lmbTap = (tick == 2);
				Sector0Keybinds.stepOnFootGrenade(
					EquipmentAssetRegistry.ID_M67_GRENADE, null, 0,
					1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
					true, false, lmbTap, lmbTap, false, false, sent::add
				);
			}
			assertTrue(Sector0Keybinds.isGrenadeCooked());
			assertEquals(GrenadeAnimPhase.PIN_HELD, Sector0Keybinds.grenadeController().phase());

			// Screen open ticks while cooked -> controller & renderer stay armed, zero CancelPin or premature throw.
			for (int tick = 0; tick < 3; tick++) {
				Sector0Keybinds.handleGrenadeOnScreenOrPause(
					false, 1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f, sent::add
				);
			}
			assertTrue(Sector0Keybinds.isGrenadeCooked(), "screen open during cooked hold must preserve cooked state");
			assertEquals(GrenadeAnimPhase.PIN_HELD, Sector0Keybinds.grenadeController().phase());
			assertEquals(2, sent.size(), "screen open during cooked hold must not send CancelPin or premature throw");

			// Screen closes (RMB released) -> enters THROW_WINDUP, then screen opens mid-windup!
			Sector0Keybinds.stepOnFootGrenade(
				null, null, 0,
				1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				false, false, false, false, false, false, sent::add
			);
			assertEquals(GrenadeAnimPhase.THROW_WINDUP, Sector0Keybinds.grenadeController().phase());
			assertFalse(Sector0Keybinds.grenadeController().isThrowPacketSent());
			assertEquals(2, sent.size());

			// 2) Screen opens mid-THROW_WINDUP -> immediately flushes committed ThrowHigh (2) and clears cleanly.
			Sector0Keybinds.handleGrenadeOnScreenOrPause(
				false, 7.0, 8.0, 9.0, 0.0f, 0.35f, -0.93f, sent::add
			);
			assertEquals(3, sent.size(), "screen open during cooked THROW_WINDUP must flush committed throw immediately");
			assertEquals(2, sent.get(2).action());
			assertArrayEquals(new double[] {7.0, 8.0, 9.0}, sent.get(2).eyePos(), 1e-6);
			assertArrayEquals(new float[] {0.0f, 0.35f, -0.93f}, sent.get(2).throwDir(), 1e-5f);
			assertEquals(GrenadeAnimPhase.IDLE, Sector0Keybinds.grenadeController().phase());
			assertEquals(GrenadeAnimPhase.IDLE, EquipmentWorldRenderer.localGrenadeAnimPhase());

			// Subsequent screen-open tick must be a clean no-op (never double-send throw or CancelPin).
			Sector0Keybinds.handleGrenadeOnScreenOrPause(
				false, 7.0, 8.0, 9.0, 0.0f, 0.35f, -0.93f, sent::add
			);
			assertEquals(3, sent.size());

			// 3) Cooked hold + incapacitated while screen open -> clears cleanly with zero CancelPin.
			sent.clear();
			Sector0Keybinds.stepOnFootGrenade(
				EquipmentAssetRegistry.ID_F1_GRENADE, null, 0,
				1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				true, true, false, false, false, false, sent::add
			);
			for (int tick = 0; tick < 8; tick++) {
				boolean lmbTap = (tick == 2);
				Sector0Keybinds.stepOnFootGrenade(
					EquipmentAssetRegistry.ID_F1_GRENADE, null, 0,
					1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
					true, false, lmbTap, lmbTap, false, false, sent::add
				);
			}
			assertTrue(Sector0Keybinds.isGrenadeCooked());
			Sector0Keybinds.handleGrenadeOnScreenOrPause(
				true, 1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f, sent::add
			);
			assertEquals(GrenadeAnimPhase.IDLE, Sector0Keybinds.grenadeController().phase());
			assertTrue(sent.stream().noneMatch(m -> m.action() == 4),
				"incapacitated screen-open cleanup while cooked must never emit CancelPin");

			// 4) Uncooked hold + screen open -> emits CancelPin (4) and clears cleanly.
			sent.clear();
			Sector0Keybinds.stepOnFootGrenade(
				EquipmentAssetRegistry.ID_M67_GRENADE, null, 0,
				1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				true, true, false, false, false, false, sent::add
			);
			assertFalse(Sector0Keybinds.isGrenadeCooked());
			Sector0Keybinds.handleGrenadeOnScreenOrPause(
				false, 1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f, sent::add
			);
			assertEquals(GrenadeAnimPhase.IDLE, Sector0Keybinds.grenadeController().phase());
			assertEquals(2, sent.size());
			assertEquals(4, sent.get(1).action(), "screen open during uncooked hold must emit CancelPin (4)");
		} finally {
			Sector0Keybinds.clearGrenadeLocalState();
			EquipmentWorldRenderer.clearEphemeralState();
		}
	}

	@Test
	void liveShiftPreviewsUnderhandAndPeerMovementEventsEmitOnEveryPhaseTransition() {
		GrenadeInputController ctrl = new GrenadeInputController();
		List<ThrowGrenade> sent = new ArrayList<>();
		ctrl.step(
			EquipmentAssetRegistry.ID_M67_GRENADE, 0,
			1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
			true, true, false, false, false, false, DT, sent::add
		);
		assertFalse(ctrl.isUnderhand());
		for (int i = 0; i < 8; i++) {
			ctrl.step(
				EquipmentAssetRegistry.ID_M67_GRENADE, 0,
				1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
				true, false, false, false, false, false, DT, sent::add
			);
		}
		assertEquals(GrenadeAnimPhase.PIN_HELD, ctrl.phase());
		// Holding Shift mid-PIN_HELD must immediately flip underhand preview BEFORE releasing RMB!
		ctrl.step(
			EquipmentAssetRegistry.ID_M67_GRENADE, 0,
			1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
			true, false, false, false, true, false, DT, sent::add
		);
		assertTrue(ctrl.isUnderhand(), "Holding Shift during PIN_HELD must enable live underhand preview");
		// Releasing Shift returns cleanly to overhand preview
		ctrl.step(
			EquipmentAssetRegistry.ID_M67_GRENADE, 0,
			1.0, 2.0, 3.0, 0.0f, 0.0f, -1.0f,
			true, false, false, false, false, false, DT, sent::add
		);
		assertFalse(ctrl.isUnderhand(), "Releasing Shift during PIN_HELD must return to overhand preview");

		// Peer movement event sync emits PIN -> COOK(0) -> COOK(1 underhand) -> CANCEL!
		var evtPin = Sector0Keybinds.resolveGrenadePeerMovementEvent(
			0, GrenadeAnimPhase.IDLE, GrenadeAnimPhase.PIN_PULLING, false, false, false, false
		);
		assertNotNull(evtPin);
		assertEquals(com.sector0.client.protocol.Sector0Messages.MOVEMENT_EVENT_GRENADE_PIN, evtPin.eventKind());

		var evtCook = Sector0Keybinds.resolveGrenadePeerMovementEvent(
			0, GrenadeAnimPhase.PIN_PULLING, GrenadeAnimPhase.PIN_HELD, false, false, false, false
		);
		assertNotNull(evtCook);
		assertEquals(com.sector0.client.protocol.Sector0Messages.MOVEMENT_EVENT_GRENADE_COOK, evtCook.eventKind());
		assertEquals(0, evtCook.rollDirXQ());

		var evtShiftUnderhand = Sector0Keybinds.resolveGrenadePeerMovementEvent(
			0, GrenadeAnimPhase.PIN_HELD, GrenadeAnimPhase.PIN_HELD, false, false, false, true
		);
		assertNotNull(evtShiftUnderhand);
		assertEquals(com.sector0.client.protocol.Sector0Messages.MOVEMENT_EVENT_GRENADE_COOK, evtShiftUnderhand.eventKind());
		assertEquals(1, evtShiftUnderhand.rollDirXQ());

		var evtCancel = Sector0Keybinds.resolveGrenadePeerMovementEvent(
			0, GrenadeAnimPhase.PIN_HELD, GrenadeAnimPhase.PIN_REINSERTING, false, false, false, false
		);
		assertNotNull(evtCancel);
		assertEquals(com.sector0.client.protocol.Sector0Messages.MOVEMENT_EVENT_GRENADE_CANCEL, evtCancel.eventKind());

		// Local echo-race guard: resolveEntityGrenadeHandPose(isLocal=true) must return IDLE during THROW_FOLLOW_THROUGH
		// even if stale server ENTITY_GRENADE_STATES still claims pinPulled=true!
		try {
			EquipmentWorldRenderer.clearEphemeralState();
			EquipmentWorldRenderer.onGrenadeEvent(new GrenadeEvent(
				999, 42, EquipmentAssetRegistry.ID_M67_GRENADE, 1,
				new double[] {0, 0, 0}, new float[] {0, 0, -1}, new float[] {0, 1, 0}, 4.2f
			), 1000L);
			EquipmentWorldRenderer.setLocalGrenadeAnimState(
				EquipmentAssetRegistry.ID_M67_GRENADE, GrenadeAnimPhase.THROW_FOLLOW_THROUGH,
				0.05f, GrenadeInputController.THROW_FOLLOW_THROUGH_DURATION_S,
				1.0f, true, false, 1.0f, false
			);
			var localPose = EquipmentWorldRenderer.resolveEntityGrenadeHandPose(42, true, null, 1050L);
			assertFalse(localPose.pinPulled(), "Local THROW_FOLLOW_THROUGH must ignore stale server ENTITY_GRENADE_STATES");

			// Slot-switch stow reinsert must NOT hijack a fresh grenade in the newly selected slot!
			EquipmentWorldRenderer.setLocalGrenadeAnimState(
				EquipmentAssetRegistry.ID_M67_GRENADE, GrenadeAnimPhase.PIN_REINSERTING,
				0.05f, GrenadeInputController.PIN_REINSERT_DURATION_S,
				0.8f, false, false, 1.0f, true
			);
			assertFalse(EquipmentWorldRenderer.resolveEntityGrenadeHandPose(42, true, null, 1050L).pinPulled(),
				"reinsertStow=true must return IDLE so fresh grenade in new slot is untouched");
		} finally {
			EquipmentWorldRenderer.clearEphemeralState();
		}

		// Holding Shift during PIN_PULLING must still play pin-pull (right arm at chest -54 deg, NOT behind hip +32 deg)!
		var shiftPinPull = com.sector0.client.render.HeldItemPoseLibrary.solve(
			com.sector0.client.render.HeldItemPoseLibrary.Context.full(
				EquipmentAssetRegistry.ID_M67_GRENADE, null, true,
				com.sector0.client.protocol.Sector0Messages.BODY_ACTION_GRENADE_PIN, 0.40f,
				0, "", 0, 0f, false, true, 0.40f, false, true, false, 0f, 0f, 0f, 0f, 0.5f, false, false, false, 0f
			)
		);
		assertNotNull(shiftPinPull);
		assertTrue(shiftPinPull.rightArmUpper().rotXDeg() < -30.0f,
			"Shift during PIN_PULLING must play pin pull at chest, not skip to behind-hip +32 deg, got " + shiftPinPull.rightArmUpper().rotXDeg());
	}
}

package com.sector0.client.input;

import static org.junit.jupiter.api.Assertions.*;

import com.sector0.client.input.ParkourController.MoveKind;
import com.sector0.client.input.ParkourController.ProbeResult;
import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.render.ArticulatedPlayerPose;
import com.sector0.client.render.ArticulatedPlayerPose.Pose11;
import com.sector0.client.render.ArticulatedPlayerPose.PoseInput;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import org.junit.jupiter.api.Test;

final class ParkourControllerTest {

	@Test
	void groundedProbeSelectsCloseMantleOrStandaloneVaultAndAllowsNormalJumpWhenFar() {
		// Facing North (MC yaw = 180 -> forward = (0, -1))
		// 1) Solid 1-block terrace at z = -1 with solid continuation at z = -2 -> MANTLE_1B when close (<= 0.65 m)
		SolidBlockQuery terrace = (bx, by, bz) -> bx == 0 && by == 0 && (bz == -1 || bz == -2);
		ProbeResult closeMantle = ParkourController.probeGrounded(0.5, 0.0, 0.45, 180.0f, true, terrace);
		assertEquals(MoveKind.MANTLE_1B, closeMantle.kind());
		assertEquals(1, closeMantle.ledgeTopY());
		assertTrue(closeMantle.targetY() >= 1.0);

		// Further than 0.65 m from block front (z = 1.15 -> front face at 0.85, dist = 0.85 > 0.65) -> NONE (normal jump!)
		ProbeResult farJump = ParkourController.probeGrounded(0.5, 0.0, 1.15, 180.0f, true, terrace);
		assertEquals(MoveKind.NONE, farJump.kind());

		// Not holding forward -> NONE (normal standing jump!)
		ProbeResult noForward = ParkourController.probeGrounded(0.5, 0.0, 0.45, 180.0f, false, terrace);
		assertEquals(MoveKind.NONE, noForward.kind());

		// 2) Standalone 1-block barrier at z = -1 with empty air on top and empty air behind at z = -2 -> VAULT_1B!
		SolidBlockQuery standalone = (bx, by, bz) -> (bx == 0 && by == 0 && bz == -1) || by < 0;
		ProbeResult vault = ParkourController.probeGrounded(0.5, 0.0, 0.48, 180.0f, true, standalone);
		assertEquals(MoveKind.VAULT_1B, vault.kind());
		assertTrue(vault.targetZ() < -1.0, "Vault must carry player cleanly to far side z < -1, got " + vault.targetZ());
		assertTrue(vault.apexY() >= 1.10, "Vault apex must clear block top");

		// 3) Blocked ceiling directly above ledge rejects both mantle and vault
		SolidBlockQuery ceilingBlocked = (bx, by, bz) -> (bx == 0 && by == 0 && bz == -1) || (bx == 0 && by == 2 && bz == -1);
		assertEquals(MoveKind.NONE, ParkourController.probeGrounded(0.5, 0.0, 0.45, 180.0f, true, ceilingBlocked).kind());
	}

	@Test
	void airborneClimb2bRequiresDoubleSpaceFacesWallAndRejects3BlockWalls() {
		SolidBlockQuery wall2 = (bx, by, bz) -> bx == 0 && bz == -1 && (by == 0 || by == 1);
		ProbeResult climb = ParkourController.probeAirborneClimb2B(0.5, 0.80, 0.48, 180.0f, wall2);
		assertEquals(MoveKind.CLIMB_2B, climb.kind());
		assertEquals(2, climb.ledgeTopY());
		assertTrue(climb.targetY() >= 2.0);

		// 3-block tall wall (by = 0, 1, 2 solid): even at jump apex y = 1.25, rel = 1.75 > 1.65 -> strictly rejected!
		SolidBlockQuery wall3 = (bx, by, bz) -> bx == 0 && bz == -1 && (by == 0 || by == 1 || by == 2);
		assertEquals(MoveKind.NONE, ParkourController.probeAirborneClimb2B(0.5, 1.25, 0.48, 180.0f, wall3).kind());

		// Looking away by 50 degrees (yaw = 130 deg vs 180 deg) -> rejected!
		assertEquals(MoveKind.NONE, ParkourController.probeAirborneClimb2B(0.5, 0.80, 0.48, 130.0f, wall2).kind());

		// Double-space tracker requires releasing Space mid-air before second press triggers CLIMB_2B
		ParkourController ctrl = new ParkourController();
		ctrl.updateAirborneSpaceState(true, true);
		ctrl.updateAirborneSpaceState(false, true);
		assertFalse(ctrl.isReadyForAirborneDoubleSpace(), "Holding Space from initial jump must not auto-trigger 2B climb");
		ctrl.updateAirborneSpaceState(false, false);
		assertTrue(ctrl.isReadyForAirborneDoubleSpace(), "Releasing Space mid-air arms second Space press");
	}

	@Test
	void parkourArcInterpolatesSmoothlyToTargetAndAnimatesArmsOverheadOnClimb() {
		SolidBlockQuery wall2 = (bx, by, bz) -> bx == 0 && bz == -1 && (by == 0 || by == 1);
		ProbeResult climb = ParkourController.probeAirborneClimb2B(0.5, 0.80, 0.48, 180.0f, wall2);
		ParkourController ctrl = new ParkourController();
		assertTrue(ctrl.start(climb, 0.5, 0.80, 0.48));
		assertEquals(Sector0Messages.BODY_ACTION_CLIMB_2B, ctrl.activeBodyActionKind());

		double[] last = null;
		for (int i = 0; i < 24; i++) {
			double[] p = ctrl.step(0.05f, wall2);
			if (p != null) {
				last = p;
			}
		}
		assertFalse(ctrl.isActive(), "Climb must complete cleanly within 0.94 s");
		assertNotNull(last);
		assertEquals(climb.targetY(), last[1], 1e-3);
		assertTrue(ctrl.isLandingAudioSuppressed(), "Post-parkour grace suppresses phantom heavy landing audio");

		// Verify all 3 parkour body actions: 1B mantle/vault plant hands DOWN onto block; 2B climb grabs overhead edge!
		for (int act : new int[] {
			Sector0Messages.BODY_ACTION_MANTLE_1B,
			Sector0Messages.BODY_ACTION_VAULT_1B,
			Sector0Messages.BODY_ACTION_CLIMB_2B
		}) {
			Pose11 pose = ArticulatedPlayerPose.solve(new PoseInput(
				0, 0, 0, 0, 1.0f, false, false, false, false,
				false, false, false, false, false, false, false, false, false, 0,
				act, 0.25f, 0, 0, 0, 0, 0, 0, 0
			));
			if (act == Sector0Messages.BODY_ACTION_CLIMB_2B) {
				assertTrue(pose.leftArmUpper().rotXDeg() < -90.0f,
					"2B climb grab must reach hands overhead onto wall top, got " + pose.leftArmUpper().rotXDeg());
			} else {
				assertTrue(pose.leftArmUpper().rotXDeg() <= -30.0f && pose.leftArmUpper().rotXDeg() >= -65.0f,
					"1B parkour action " + act + " must plant palms DOWN onto block top, got " + pose.leftArmUpper().rotXDeg());
			}
		}

		// Verify 144 Hz monotonic render-frame stepping + world-space block-edge hand anchors
		ParkourController smoothCtrl = new ParkourController();
		assertTrue(smoothCtrl.start(climb, 0.5, 0.80, 0.48));
		double[] leftA = new double[3];
		double[] rightA = new double[3];
		assertTrue(smoothCtrl.copyLedgeHandAnchorsWorld(leftA, rightA));
		assertEquals(climb.ledgeTopY() + 0.035, leftA[1], 1e-3, "Left palm anchor must lock onto top block rim");
		assertEquals(climb.ledgeTopY() + 0.035, rightA[1], 1e-3, "Right palm anchor must lock onto top block rim");
		assertTrue(Math.abs(rightA[0] - leftA[0]) > 0.35, "Left and right palms must span shoulder width along ledge");
		long baseNs = System.nanoTime();
		smoothCtrl.stepRenderFrame(baseNs);
		float pBefore = smoothCtrl.progress01();
		smoothCtrl.stepRenderFrame(baseNs + 16_000_000L);
		assertTrue(smoothCtrl.progress01() > pBefore, "High-FPS render stepping must smoothly advance parkour progress between 20 Hz ticks");
	}
}

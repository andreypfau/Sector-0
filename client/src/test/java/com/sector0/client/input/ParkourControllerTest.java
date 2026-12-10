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

	@Test
	void speedVaultPreservesHorizontalVelocityExitMomentumReachAndFenceRailAnchors() {
		SolidBlockQuery standalone = (bx, by, bz) -> (bx == 0 && by == 0 && bz == -1) || by < 0;
		ProbeResult vault = ParkourController.probeGrounded(0.5, 0.0, 0.48, 180.0f, true, standalone);
		assertEquals(MoveKind.VAULT_1B, vault.kind());
		ParkourController ctrl = new ParkourController();
		assertTrue(ctrl.start(vault, 0.5, 0.0, 0.48, 0.0f, 5.6f));

		// Horizontal velocity across apex p=0.45..0.55 must NEVER stall to zero!
		double[] pBefore = ctrl.evaluatePositionAt(0.45f);
		double[] pApex = ctrl.evaluatePositionAt(0.50f);
		double[] pAfter = ctrl.evaluatePositionAt(0.55f);
		double dzFirst = pBefore[2] - pApex[2];
		double dzSecond = pApex[2] - pAfter[2];
		assertTrue(dzFirst > 0.07 && dzSecond > 0.07,
			"Speed Vault must maintain continuous horizontal speed across apex (zero hang!), dz=" + dzFirst + "/" + dzSecond);

		// At apex p=0.50, planted left shoulder distance to block-top left palm anchor must stay within arm reach (< 0.80 m)!
		double[] leftA = new double[3];
		double[] rightA = new double[3];
		assertTrue(ctrl.copyLedgeHandAnchorsWorld(leftA, rightA));
		Pose11 apexPose = ArticulatedPlayerPose.solve(new PoseInput(
			0, 0, 0, 0, 1.0f, false, false, false, false,
			false, false, false, false, false, false, false, false, false, 0,
			Sector0Messages.BODY_ACTION_VAULT_1B, 0.50f, 0, 0, 0, 0, 0, 0, 0
		));
		assertTrue(apexPose.pelvis().rotZDeg() >= 40.0f, "Speed Vault must roll pelvis sideways onto planted left arm, got " + apexPose.pelvis().rotZDeg());
		assertTrue(apexPose.pelvis().posY() <= -0.20f, "Speed Vault pelvis must drop at apex to keep arm anchored, got " + apexPose.pelvis().posY());
		var skel = com.sector0.client.render.ArticulatedPlayerRenderer.computeSkeletonMatrices(apexPose, false);
		org.joml.Vector3f lSh = skel.torsoM().transformPosition(-0.375f, 0.625f, 0.0f, new org.joml.Vector3f());
		double shWorldX = pApex[0] + lSh.x;
		double shWorldY = pApex[1] + lSh.y;
		double shWorldZ = pApex[2] + lSh.z;
		double reach = Math.sqrt(
			(shWorldX - leftA[0]) * (shWorldX - leftA[0])
				+ (shWorldY - leftA[1]) * (shWorldY - leftA[1])
				+ (shWorldZ - leftA[2]) * (shWorldZ - leftA[2])
		);
		assertTrue(reach < 0.80, "Speed Vault left shoulder-to-palm reach must stay within arm length (< 0.80 m), got " + reach);

		// Completing vault must preserve horizontal sprint momentum carry > 3.0 m/s!
		for (int i = 0; i < 12; i++) {
			ctrl.step(0.05f, standalone);
		}
		assertFalse(ctrl.isActive());
		assertEquals(MoveKind.VAULT_1B, ctrl.lastCompletedKind());
		assertTrue(ctrl.exitMomentumMps() >= 3.2f, "Vault exit must preserve forward momentum, got " + ctrl.exitMomentumMps());

		// Fence VoxelShape (height 1.5 m, thin centered rail) plants palm at block center z = -0.50, y = 1.535!
		ParkourController.ObstacleShapeQuery fenceShape = new ParkourController.ObstacleShapeQuery() {
			@Override
			public double topHeightM(int bx, int by, int bz) {
				return (bx == 0 && by == 0 && bz == -1) ? 1.5 : (by < 0 ? 1.0 : 0.0);
			}

			@Override
			public boolean isThinCenteredRail(int bx, int by, int bz) {
				return bx == 0 && by == 0 && bz == -1;
			}
		};
		ProbeResult fenceVault = ParkourController.probeGrounded(0.5, 0.0, 0.48, 180.0f, true, standalone, fenceShape);
		assertEquals(MoveKind.VAULT_1B, fenceVault.kind());
		assertTrue(fenceVault.thinRail());
		assertEquals(1.5, fenceVault.obstacleTopY(), 1e-4);
		assertTrue(ParkourController.computeLedgeHandAnchorsWorld(fenceVault, 0.5, 0.48, leftA, rightA));
		assertEquals(-0.50, leftA[2], 1e-3, "Fence rail palm must plant on rail center z=-0.50");
		assertEquals(1.535, leftA[1], 1e-3, "Fence rail palm must plant on 1.5 m rail top");
	}

	@Test
	void climb2bMaintainsAtLeast038mWallStandoffUntilLedgeClearance() {
		SolidBlockQuery wall2 = (bx, by, bz) -> bx == 0 && bz == -1 && (by == 0 || by == 1);
		// Wall front face is z = 0.0; player starts airborne at z = 0.48 (0.48 m outside wall face)
		ProbeResult climb = ParkourController.probeAirborneClimb2B(0.5, 0.80, 0.48, 180.0f, wall2);
		assertEquals(MoveKind.CLIMB_2B, climb.kind());
		assertTrue(climb.apexZ() >= ParkourController.CLIMB_2B_MIN_WALL_STANDOFF_M - 1e-4,
			"CLIMB_2B edge standoff must stay >= 0.38 m outside wall face z=0, got " + climb.apexZ());

		ParkourController ctrl = new ParkourController();
		assertTrue(ctrl.start(climb, 0.5, 0.80, 0.48));
		for (int i = 0; i <= 58; i++) {
			float p = i / 100.0f;
			double[] pos = ctrl.evaluatePositionAt(p);
			assertTrue(pos[2] >= ParkourController.CLIMB_2B_MIN_WALL_STANDOFF_M - 1e-4,
				"CLIMB_2B must NEVER enter < 0.38 m of wall face during hoist p=" + p + ", got z=" + pos[2]);
		}
		double[] endPos = ctrl.evaluatePositionAt(1.0f);
		assertEquals(climb.targetZ(), endPos[2], 1e-4);
		assertEquals(climb.targetY(), endPos[1], 1e-4);

		// Flush start at z = 0.30 (AABB touching wall) must clear >= 0.38 m rapidly by p = 0.10 (~90 ms)!
		ProbeResult flushClimb = ParkourController.probeAirborneClimb2B(0.5, 0.80, 0.30, 180.0f, wall2);
		assertEquals(MoveKind.CLIMB_2B, flushClimb.kind());
		ParkourController flushCtrl = new ParkourController();
		assertTrue(flushCtrl.start(flushClimb, 0.5, 0.80, 0.30));
		assertTrue(flushCtrl.evaluatePositionAt(0.10f)[2] >= ParkourController.CLIMB_2B_MIN_WALL_STANDOFF_M - 1e-4,
			"Flush climb must reach >= 0.38 m standoff by p=0.10, got " + flushCtrl.evaluatePositionAt(0.10f)[2]);

		// Low carpets (0.0625 m) and bottom half-slabs (0.50 m) must NEVER trigger a 1-block vault/mantle!
		SolidBlockQuery carpetSolid = (bx, by, bz) -> (bx == 0 && by == 0 && bz == -1) || by < 0;
		ParkourController.ObstacleShapeQuery slabShape = (bx, by, bz) -> (bx == 0 && by == 0 && bz == -1) ? 0.50 : (by < 0 ? 1.0 : 0.0);
		assertEquals(MoveKind.NONE, ParkourController.probeGrounded(0.5, 0.0, 0.48, 180.0f, true, carpetSolid, slabShape).kind(),
			"Bottom half-slab (0.50 m) must not trigger vault/mantle");

		// VAULT_1B camera roll must match +rotZ left body tilt (positive roll = CCW/left bank)!
		ParkourController rollCtrl = new ParkourController();
		ProbeResult v = ParkourController.probeGrounded(0.5, 0.0, 0.48, 180.0f, true, carpetSolid);
		assertTrue(rollCtrl.start(v, 0.5, 0.0, 0.48));
		rollCtrl.step(0.25f, carpetSolid);
		assertTrue(rollCtrl.cameraRollOffsetDeg() > 5.0f,
			"VAULT_1B camera roll must bank LEFT (+deg) matching pelvis +46 deg left tilt, got " + rollCtrl.cameraRollOffsetDeg());
	}
}

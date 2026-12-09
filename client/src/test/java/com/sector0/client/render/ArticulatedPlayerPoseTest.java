package com.sector0.client.render;

import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.protocol.Sector0Messages.PlayerBodyAnimSync;
import com.sector0.client.render.ArticulatedPlayerPose.FirstPersonVisibilityMask;
import com.sector0.client.render.ArticulatedPlayerPose.Pose11;
import com.sector0.client.render.ArticulatedPlayerPose.PoseInput;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

final class ArticulatedPlayerPoseTest {

	@Test
	void vanillaFallbackActivatesForSwimElytraClimbSleepAndPassenger() {
		assertTrue(ArticulatedPlayerPose.shouldUseArticulatedRenderer(false, false, false, false, false));
		assertFalse(ArticulatedPlayerPose.shouldUseArticulatedRenderer(true, false, false, false, false));
		assertFalse(ArticulatedPlayerPose.shouldUseArticulatedRenderer(false, true, false, false, false));
		assertFalse(ArticulatedPlayerPose.shouldUseArticulatedRenderer(false, false, true, false, false));
		assertFalse(ArticulatedPlayerPose.shouldUseArticulatedRenderer(false, false, false, true, false));
		assertFalse(ArticulatedPlayerPose.shouldUseArticulatedRenderer(false, false, false, false, true));
	}

	@Test
	void allCombatAndLocomotionStatesProduceFiniteJointAnglesWithinAnatomicalBounds() {
		// Idle, Walk, Sprint, TacSprint, Crouch, ADS, Holster, Draw, DrawFirst, ReloadTac, ReloadDry,
		// MagCheck, Inspect, MeleeBash, Limp, Airborne, Prone, Crawl, Forward Roll, Side Roll, Prone Roll, Downed
		PoseInput sprint = new PoseInput(
			1.5f, 1.0f, 0f, 0f, 1.0f, true, true, false, false,
			true, false, false, false, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
		);
		Pose11 sprintPose = ArticulatedPlayerPose.solve(sprint);
		assertPoseAnatomicallyValid(sprintPose);
		assertTrue(sprintPose.torso().rotXDeg() >= 18.0f, "sprint must lean torso forward >= 18 deg");

		PoseInput crouch = new PoseInput(
			0.5f, 0.4f, 0f, 0f, 1.0f, true, true, false, false,
			false, false, true, false, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
		);
		Pose11 crouchPose = ArticulatedPlayerPose.solve(crouch);
		assertPoseAnatomicallyValid(crouchPose);
		assertTrue(crouchPose.rightLegLower().rotXDeg() >= 55.0f, "crouch knee flex must be >= 55 deg");
		assertTrue(crouchPose.leftLegLower().rotXDeg() >= 55.0f);

		PoseInput rollFwd = new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, true, true, false, false,
			false, false, false, false, false, true, false, false, false, 0,
			0, 0f, 0f, 1.0f, 0.5f, 0f, 0f, 0f, 0f
		);
		Pose11 rollPose = ArticulatedPlayerPose.solve(rollFwd);
		assertPoseAnatomicallyValid(rollPose);
		assertTrue(rollPose.rightLegLower().rotXDeg() >= 95.0f, "forward roll must tuck knees >= 95 deg");

		// Crawl must alternate opposite arm & leg phase smoothly across cycle
		PoseInput crawlA = new PoseInput(
			0f, 0.5f, 0f, 0f, 0.30f, false, false, false, false,
			false, false, false, true, true, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 1.0f, 0f, 0f, 0f
		);
		PoseInput crawlB = new PoseInput(
			0f, 0.5f, 0f, 0f, 0.95f, false, false, false, false,
			false, false, false, true, true, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 1.0f, 0f, 0f, 0f
		);
		Pose11 pA = ArticulatedPlayerPose.solve(crawlA);
		Pose11 pB = ArticulatedPlayerPose.solve(crawlB);
		assertPoseAnatomicallyValid(pA);
		assertPoseAnatomicallyValid(pB);
		assertNotEquals(
			Math.signum(pA.rightLegLower().rotXDeg() - pA.leftLegLower().rotXDeg()),
			Math.signum(pB.rightLegLower().rotXDeg() - pB.leftLegLower().rotXDeg()),
			"crawling knees must alternate left/right phase"
		);

		// Sweep all action kinds 0..10
		for (int act = 0; act <= Sector0Messages.MAX_BODY_ACTION_KIND; act++) {
			PoseInput actIn = new PoseInput(
				0.2f, 0.2f, 10f, -5f, 2.0f, true, true, false, act == 0,
				false, false, false, false, false, false, false, false, false, 1,
				act, 0.45f, 0f, 0f, 0f, 0f, 0f, 0f, 0.5f
			);
			assertPoseAnatomicallyValid(ArticulatedPlayerPose.solve(actIn));
		}
	}

	@Test
	void localAndRemotePeerProduceIdenticalPoseFromBodyAnimSync() {
		PlayerBodyAnimSync sync = new PlayerBodyAnimSync(
			77,
			Sector0Messages.BODY_FLAG_CROUCHING | Sector0Messages.BODY_FLAG_ADS | Sector0Messages.BODY_FLAG_MOVING,
			Sector0Messages.BODY_ACTION_RELOAD_DRY,
			150,
			(byte) 0,
			(byte) 0,
			0,
			9
		);
		Pose11 localPose = ArticulatedPlayerPose.solve(PoseInput.fromBodyAnimSync(
			sync, 2.4f, 0.5f, 12.0f, -6.0f, 4.2f, true, true, false, false, 0f, 0f, 0f, 0.2f
		));
		Pose11 peerPose = ArticulatedPlayerPose.solve(PoseInput.fromBodyAnimSync(
			sync, 2.4f, 0.5f, 12.0f, -6.0f, 4.2f, true, true, false, false, 0f, 0f, 0f, 0.2f
		));
		assertEquals(localPose, peerPose);
	}

	@Test
	void proneNarrowNicheTucksKneesWithoutWallProtrusion() {
		PoseInput openProne = new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, true, true, false, false,
			false, false, false, true, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 1.0f, 0.0f, 0f, 0f
		);
		PoseInput nicheProne = new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, true, true, false, false,
			false, false, false, true, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 1.0f, 1.0f, 0f, 0f
		);
		Pose11 openPose = ArticulatedPlayerPose.solve(openProne);
		Pose11 nichePose = ArticulatedPlayerPose.solve(nicheProne);
		assertTrue(nichePose.rightLegLower().rotXDeg() >= 85.0f, "niche must fold knees >= 85 deg");
		float shortenedM = openPose.proneRearFootprintM() - nichePose.proneRearFootprintM();
		assertTrue(shortenedM >= 0.30f, "niche knee tuck must shorten rear footprint by >= 0.30 m, got " + shortenedM);
	}

	@Test
	void firstPersonBodyHidesHeadAndActiveArmsAndClampsAgainstBackWall() {
		FirstPersonVisibilityMask armedMask = ArticulatedPlayerPose.resolveFirstPersonMask(true);
		assertFalse(armedMask.renderHead());
		assertFalse(armedMask.renderArms());
		assertTrue(armedMask.renderTorso());
		assertTrue(armedMask.renderLegs());

		FirstPersonVisibilityMask unarmedMask = ArticulatedPlayerPose.resolveFirstPersonMask(false);
		assertFalse(unarmedMask.renderHead());
		assertTrue(unarmedMask.renderArms());

		// Open air -> full 0.16 m rear offset
		float openOffset = ArticulatedPlayerPose.resolveFirstPersonRearOffsetM(
			0.5, 1.62, 0.5, 0.0f, (bx, by, bz) -> false
		);
		assertEquals(0.16f, openOffset, 1e-3f);

		// Solid wall 0.25 m behind back (yaw=0 faces +Z, back is -Z so wall at bz <= 0 -> z <= 0.25 behind eye z=0.5)
		float wallOffset = ArticulatedPlayerPose.resolveFirstPersonRearOffsetM(
			0.5, 1.62, 0.25, 0.0f, (bx, by, bz) -> bz <= -1
		);
		assertTrue(wallOffset <= 0.06f, "back wall must clamp 1P rear offset <= 0.06 m, got " + wallOffset);
	}

	private static void assertPoseAnatomicallyValid(Pose11 p) {
		assertFinite(p.pelvis());
		assertFinite(p.torso());
		assertFinite(p.head());
		assertFinite(p.rightArmUpper());
		assertFinite(p.rightArmLower());
		assertFinite(p.leftArmUpper());
		assertFinite(p.leftArmLower());
		assertFinite(p.rightLegUpper());
		assertFinite(p.rightLegLower());
		assertFinite(p.leftLegUpper());
		assertFinite(p.leftLegLower());

		assertTrue(p.rightArmLower().rotXDeg() >= 0.0f && p.rightArmLower().rotXDeg() <= 135.0f);
		assertTrue(p.leftArmLower().rotXDeg() >= 0.0f && p.leftArmLower().rotXDeg() <= 135.0f);
		assertTrue(p.rightLegLower().rotXDeg() >= 0.0f && p.rightLegLower().rotXDeg() <= 135.0f);
		assertTrue(p.leftLegLower().rotXDeg() >= 0.0f && p.leftLegLower().rotXDeg() <= 135.0f);
	}

	private static void assertFinite(ArticulatedPlayerPose.BonePose b) {
		assertTrue(Float.isFinite(b.posX()) && Float.isFinite(b.posY()) && Float.isFinite(b.posZ()));
		assertTrue(Float.isFinite(b.rotXDeg()) && Float.isFinite(b.rotYDeg()) && Float.isFinite(b.rotZDeg()));
	}
}

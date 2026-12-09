package com.sector0.client.render;

import com.mojang.blaze3d.vertex.VertexConsumer;
import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.protocol.Sector0Messages.PlayerBodyAnimSync;
import com.sector0.client.render.ArticulatedPlayerPose.FirstPersonVisibilityMask;
import com.sector0.client.render.ArticulatedPlayerPose.Pose11;
import com.sector0.client.render.ArticulatedPlayerPose.PoseInput;
import com.sector0.client.render.ArticulatedPlayerRenderer.ArticulatedSkeleton11;
import com.sector0.client.weapon.FirstPersonArmRenderer;
import org.joml.Matrix3f;
import org.joml.Matrix4f;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;
import java.util.ArrayList;
import java.util.List;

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

		// Unified 1P = 3P mask: real arms stay ON for unarmed, gear & all 66 non-firearm items;
		// hidden only when firearm shoulder-IK or unrelated vanilla item draws hands; torso hides at mid-roll peak.
		FirstPersonVisibilityMask unifiedNonFirearm = ArticulatedPlayerPose.resolveUnifiedFirstPersonMask(false, false, false);
		assertFalse(unifiedNonFirearm.renderHead());
		assertTrue(unifiedNonFirearm.renderTorso());
		assertTrue(unifiedNonFirearm.renderArms());
		assertTrue(unifiedNonFirearm.renderLegs());

		FirstPersonVisibilityMask unifiedRifleIk = ArticulatedPlayerPose.resolveUnifiedFirstPersonMask(true, false, false);
		assertFalse(unifiedRifleIk.renderArms());
		assertTrue(unifiedRifleIk.renderTorso());

		FirstPersonVisibilityMask unifiedVanilla = ArticulatedPlayerPose.resolveUnifiedFirstPersonMask(false, true, false);
		assertFalse(unifiedVanilla.renderArms());

		FirstPersonVisibilityMask unifiedRollPeak = ArticulatedPlayerPose.resolveUnifiedFirstPersonMask(false, false, true);
		assertFalse(unifiedRollPeak.renderTorso());
		assertFalse(unifiedRollPeak.renderHead());

		// Open air -> tuned 0.11 m rear offset so worn vest front (-0.193 m) stays clearly visible looking down!
		assertTrue(ArticulatedPlayerPose.DEFAULT_FP_REAR_OFFSET_M <= 0.12f,
			"1P rear offset must keep worn chest vest in front of downward sightline");
		assertTrue(ArticulatedPlayerPose.FP_TORSO_HEIGHT_M >= 0.64f,
			"1P sealed torso top must sit cleanly below chin without X-ray gap");
		float vestFrontZEye = ArticulatedPlayerPose.DEFAULT_FP_REAR_OFFSET_M - 0.193f;
		assertTrue(vestFrontZEye < -0.05f,
			"Worn vest front must sit strictly in front of camera eye, got z=" + vestFrontZEye);
		double topChestDistFromEye = Math.hypot(1.62 - (0.75 + ArticulatedPlayerPose.FP_TORSO_HEIGHT_M), vestFrontZEye);
		assertTrue(topChestDistFromEye >= 0.20,
			"Top chest/vest edge must stay strictly outside 0.05 m near plane, dist=" + topChestDistFromEye);

		float openOffset = ArticulatedPlayerPose.resolveFirstPersonRearOffsetM(
			0.5, 1.62, 0.5, 0.0f, (bx, by, bz) -> false
		);
		assertEquals(ArticulatedPlayerPose.DEFAULT_FP_REAR_OFFSET_M, openOffset, 1e-3f);

		// Solid wall 0.24 m behind back (yaw=0 faces +Z, back is -Z so wall at bz <= -1 -> z <= 0.0)
		float wallOffset = ArticulatedPlayerPose.resolveFirstPersonRearOffsetM(
			0.5, 1.62, 0.24, 0.0f, (bx, by, bz) -> bz <= -1
		);
		assertTrue(wallOffset + ArticulatedPlayerPose.FP_TORSO_HALF_DEPTH_M < 0.24f,
			"1P torso back must stay strictly outside back wall, offset=" + wallOffset);
		assertTrue(wallOffset >= ArticulatedPlayerPose.MIN_FP_REAR_OFFSET_M - 1e-4f);

		// Prone rear shift places shoulders cleanly under chin (zero torso slab in front of face)
		assertEquals(0.0f, ArticulatedPlayerPose.computeFirstPersonProneRearShiftM(0.0f), 1e-4f);
		assertTrue(ArticulatedPlayerPose.computeFirstPersonProneRearShiftM(1.0f) >= 0.55f);

		// Combat roll hides inverted mid-roll torso while showing legs/ground
		assertFalse(ArticulatedPlayerPose.computeFirstPersonRollHideTorso(0.05f));
		assertTrue(ArticulatedPlayerPose.computeFirstPersonRollHideTorso(0.50f));
		assertFalse(ArticulatedPlayerPose.computeFirstPersonRollHideTorso(0.95f));

		// Sanitize 1P crouch/ADS torso lean & yaw so chest never enters camera lens
		PoseInput crouchAds = new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, true, true, false, true,
			false, false, true, false, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
		);
		Pose11 sanitized = ArticulatedPlayerPose.sanitizePoseForFirstPerson(ArticulatedPlayerPose.solve(crouchAds), true);
		assertTrue(sanitized.torso().rotXDeg() <= 3.6f && Math.abs(sanitized.torso().rotYDeg()) <= 6.1f);
	}

	@Test
	void combatRollProjectsWorldDirectionIntoBodyLocalAcrossAllCompassHeadings() {
		// Facing East (MC yaw = -90 deg -> forward = +X, right = +Z)
		float[] eastFwd = ArticulatedPlayerPose.projectWorldDirToBodyLocal(1.0f, 0.0f, -90.0f);
		assertEquals(0.0f, eastFwd[0], 1e-4f);
		assertEquals(-1.0f, eastFwd[1], 1e-4f); // -Z is forward in body-local!

		float[] eastRight = ArticulatedPlayerPose.projectWorldDirToBodyLocal(0.0f, 1.0f, -90.0f);
		assertEquals(1.0f, eastRight[0], 1e-4f);
		assertEquals(0.0f, eastRight[1], 1e-4f);

		// Facing North (MC yaw = 180 deg -> forward = -Z, right = +X): backward roll (+Z) must flip rollX negative!
		float[] northBack = ArticulatedPlayerPose.projectWorldDirToBodyLocal(0.0f, 1.0f, 180.0f);
		assertEquals(0.0f, northBack[0], 1e-4f);
		assertEquals(1.0f, northBack[1], 1e-4f);
		PoseInput backRollIn = new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, true, true, false, false,
			false, false, false, false, false, true, false, false, false, 0,
			0, 0f, northBack[0], northBack[1], 0.5f, 0f, 0f, 0f, 0f
		);
		Pose11 backRollPose = ArticulatedPlayerPose.solve(backRollIn);
		assertTrue(backRollPose.pelvis().rotXDeg() < -100.0f, "backward roll must pitch negatively, got " + backRollPose.pelvis().rotXDeg());
	}

	@Test
	void articulatedFirearmPosesFoldBothArmsInwardOntoRifleWithForwardAdsAlignment() {
		PoseInput adsIn = new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, true, true, false, true,
			false, false, false, false, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
		);
		ArticulatedSkeleton11 adsSkel = ArticulatedPlayerRenderer.computeSkeletonMatrices(ArticulatedPlayerPose.solve(adsIn), false);
		Vector3f rW = adsSkel.rightWristPos();
		Vector3f lW = adsSkel.leftWristPos();
		assertTrue(rW.x < 0.36f, "ADS right wrist must reach INWARD from right shoulder (+0.375), got x=" + rW.x);
		assertTrue(lW.x > -0.10f, "ADS left wrist must cross INWARD from left shoulder (-0.375), got x=" + lW.x);
		Vector3f bore = new Vector3f(lW).sub(rW);
		assertTrue(bore.z < -0.15f, "ADS left wrist must sit forward of right wrist (-Z), got dz=" + bore.z);
		assertTrue(Math.abs(bore.x) < 0.16f, "ADS rifle span must aim forward downrange, got dx=" + bore.x);

		// Hipfire & Sprint must also bring left wrist inward (never jazz-hands outward!)
		PoseInput sprintIn = new PoseInput(
			1.2f, 1.0f, 0f, 0f, 1.0f, true, true, false, false,
			true, false, false, false, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
		);
		ArticulatedSkeleton11 sprintSkel = ArticulatedPlayerRenderer.computeSkeletonMatrices(ArticulatedPlayerPose.solve(sprintIn), false);
		assertTrue(sprintSkel.leftWristPos().x > -0.20f, "Sprint left wrist must cross inward, got x=" + sprintSkel.leftWristPos().x);
		assertTrue(sprintSkel.rightWristPos().x < 0.35f, "Sprint right wrist must tuck inward, got x=" + sprintSkel.rightWristPos().x);
	}

	@Test
	void skinBoxUvMappingIsNonMirroredWithSeamlessHorizontalWrap() {
		List<float[]> verts = new ArrayList<>();
		VertexConsumer recorder = new VertexConsumer() {
			@Override public VertexConsumer addVertex(float x, float y, float z) { return this; }
			@Override public VertexConsumer setColor(int r, int g, int b, int a) { return this; }
			@Override public VertexConsumer setColor(int argb) { return this; }
			@Override public VertexConsumer setUv(float u, float v) { return this; }
			@Override public VertexConsumer setUv1(int u, int v) { return this; }
			@Override public VertexConsumer setUv2(int u, int v) { return this; }
			@Override public VertexConsumer setUv3(float u, float v) { return this; }
			@Override public VertexConsumer setNormal(float nx, float ny, float nz) { return this; }
			@Override public VertexConsumer setLineWidth(float w) { return this; }
			@Override
			public void addVertex(float x, float y, float z, int color, float u, float v, int overlay, int light, float nx, float ny, float nz) {
				verts.add(new float[] {x, y, z, u, v, nx, ny, nz});
			}
		};
		// Head box at u0=0, v0=0, w=8, d=8, h=8 on 64x64 texture: Front face (-Z) x1 (+X player right) -> u = (0+8)/64 = 8/64; x0 (-X player left) -> u = 16/64.
		FirstPersonArmRenderer.emitFullSkinBox(
			recorder, new Matrix4f(), new Matrix3f(),
			-0.25f, 0.25f, 0.0f, 0.50f, -0.25f, 0.25f,
			0, 0, 8, 8, 8, 64f, 64f, 0xFFFFFFFF, 0xF000F0
		);
		// Front face is vertices 0..3: v0=(x0=-0.25), v1=(x1=+0.25)
		assertEquals(16.0f / 64.0f, verts.get(0)[3], 1e-5f, "Front -X (player left) must map to u0+d+w");
		assertEquals(8.0f / 64.0f, verts.get(1)[3], 1e-5f, "Front +X (player right) must map to u0+d");
		// Right face (+X) is vertices 8..11: v8=(x1, z0 front) must match Front v1 u=8/64 seamlessly!
		assertEquals(8.0f / 64.0f, verts.get(8)[3], 1e-5f, "Right face front edge must stitch seamlessly to Front +X edge");
		assertEquals(0.0f, verts.get(9)[3], 1e-5f, "Right face back edge must map to u0");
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

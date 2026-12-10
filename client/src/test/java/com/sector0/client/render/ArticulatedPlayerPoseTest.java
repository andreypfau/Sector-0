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

		// Open air -> upper-chest nipple-line framing (0.5625 m) + neck-pivot & vest clearance keeps camera strictly outside neck/vest!
		assertTrue(ArticulatedPlayerPose.DEFAULT_FP_REAR_OFFSET_M >= 0.15f && ArticulatedPlayerPose.DEFAULT_FP_REAR_OFFSET_M <= 0.20f,
			"1P rear offset must sit behind eyes without clipping inside neck/6B45 vest");
		assertTrue(ArticulatedPlayerPose.FP_TORSO_HEIGHT_M >= 0.54f && ArticulatedPlayerPose.FP_TORSO_HEIGHT_M <= 0.60f,
			"1P sealed torso top must frame from upper chest (nipple line) down");
		assertEquals(0.0f, ArticulatedPlayerPose.computeFirstPersonLookDownRearShiftM(0.0f), 1e-4f);
		assertTrue(ArticulatedPlayerPose.computeFirstPersonLookDownRearShiftM(75.0f) >= 0.08f,
			"Looking straight down must apply cervical neck-pivot rear shift");
		assertTrue(ArticulatedPlayerPose.computeFirstPersonTorsoClearanceRearShiftM(5.0f, true, true)
			> ArticulatedPlayerPose.computeFirstPersonTorsoClearanceRearShiftM(0.0f, false, false) + 0.10f,
			"Wearing 6B45 vest while sprinting must push torso strictly outside camera near-plane");
		double topChestDistFromEye = Math.hypot(
			1.62 - (0.75 + ArticulatedPlayerPose.FP_TORSO_HEIGHT_M),
			ArticulatedPlayerPose.DEFAULT_FP_REAR_OFFSET_M
		);
		assertTrue(topChestDistFromEye >= 0.30,
			"Top chest/collar edge must stay strictly outside near plane, dist=" + topChestDistFromEye);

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

	@Test
	void thirdPersonRifleFirstAdsHipfireSprintProneAndParkourAndUnarmedActionsAreAnatomicallySound() {
		org.joml.Vector3f rShoulderStand = new org.joml.Vector3f(0.35f, 1.375f, 0.10f);
		org.joml.Vector3f headStand = new org.joml.Vector3f(0.0f, 1.78f, 0.0f);
		org.joml.Vector3f gripLocal = new org.joml.Vector3f(0.0f, -0.044f, 0.015f);

		// 1) 3P ADS: bore points dead straight along look vector & sits clearly higher than hipfire!
		PoseInput adsIn = new PoseInput(
			0f, 0f, 10f, -12f, 1.0f, true, true, false, true,
			false, false, false, false, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
		);
		var adsPlace = com.sector0.client.weapon.WeaponWorldRenderer.solveThirdPersonRiflePlacement(
			rShoulderStand, headStand, adsIn, gripLocal, 0.0f, false
		);
		org.joml.Vector3f expectedLook = new org.joml.Quaternionf()
			.rotateY((float) Math.toRadians(-10f))
			.rotateX((float) Math.toRadians(12f))
			.transform(new org.joml.Vector3f(0, 0, -1));
		assertTrue(adsPlace.boreDir().dot(expectedLook) > 0.995f,
			"3P ADS bore must point dead straight along player 3D look vector, dot=" + adsPlace.boreDir().dot(expectedLook));

		PoseInput hipIn = new PoseInput(
			0f, 0f, 10f, -12f, 1.0f, true, true, false, false,
			false, false, false, false, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
		);
		var hipPlace = com.sector0.client.weapon.WeaponWorldRenderer.solveThirdPersonRiflePlacement(
			rShoulderStand, headStand, hipIn, gripLocal, 0.0f, false
		);
		assertTrue(adsPlace.weaponOrigin().y > hipPlace.weaponOrigin().y + 0.08f,
			"3P ADS rifle must raise clearly into shoulder/eye pocket above hipfire");
		assertTrue(hipPlace.boreDir().dot(expectedLook) > 0.97f,
			"3P hipfire bore must point forward downrange (NOT sideways across stomach), dot=" + hipPlace.boreDir().dot(expectedLook));

		// 2) 3P Prone Aim & Crawl: bore points straight forward downrange & stays above ground!
		org.joml.Vector3f rShoulderProne = new org.joml.Vector3f(0.33f, 0.27f, -0.60f);
		org.joml.Vector3f headProne = new org.joml.Vector3f(0.0f, 0.46f, -0.82f);
		PoseInput proneAim = new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, true, true, false, true,
			false, false, false, true, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 1.0f, 0f, 0f, 0f
		);
		var pronePlace = com.sector0.client.weapon.WeaponWorldRenderer.solveThirdPersonRiflePlacement(
			rShoulderProne, headProne, proneAim, gripLocal, 0.0f, false
		);
		assertTrue(pronePlace.boreDir().z < -0.98f && Math.abs(pronePlace.boreDir().x) < 0.15f,
			"3P prone aiming rifle must point straight forward downrange, bore=" + pronePlace.boreDir());
		assertTrue(pronePlace.weaponOrigin().y > 0.25f && pronePlace.weaponOrigin().y < headProne.y,
			"3P prone ADS rifle must sit cleanly at eye-to-shoulder height (never floating above head!), y=" + pronePlace.weaponOrigin().y);

		PoseInput proneCrawl = new PoseInput(
			2.0f, 0.6f, 0f, 0f, 1.5f, true, true, false, false,
			false, false, false, true, true, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 1.0f, 0f, 0f, 0f
		);
		var crawlPlace = com.sector0.client.weapon.WeaponWorldRenderer.solveThirdPersonRiflePlacement(
			rShoulderProne, headProne, proneCrawl, gripLocal, 0.0f, false
		);
		assertTrue(crawlPlace.boreDir().z < -0.90f,
			"3P prone crawling rifle must stay aimed forward (NEVER 90 deg sideways), bore=" + crawlPlace.boreDir());
		PoseInput proneCrawlB = new PoseInput(
			4.2f, 0.6f, 0f, 0f, 2.3f, true, true, false, false,
			false, false, false, true, true, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 1.0f, 0f, 0f, 0f
		);
		var crawlPlaceB = com.sector0.client.weapon.WeaponWorldRenderer.solveThirdPersonRiflePlacement(
			rShoulderProne, headProne, proneCrawlB, gripLocal, 0.0f, false
		);
		assertTrue(Math.abs(crawlPlace.weaponOrigin().z - crawlPlaceB.weaponOrigin().z) < 0.01f,
			"Prone crawl must NOT pump weapon forward/back along Z, dz=" + Math.abs(crawlPlace.weaponOrigin().z - crawlPlaceB.weaponOrigin().z));

		// 3) 2-Bone 3P Arm IK locks wrists directly onto rifle grip & handguard targets AND buttpad NEVER pierces shoulder back!
		Pose11 adsPose11 = ArticulatedPlayerPose.solve(adsIn);
		var skel = ArticulatedPlayerRenderer.computeSkeletonMatrices(adsPose11, false);
		org.joml.Vector3f targetR = new org.joml.Vector3f(0.18f, 1.44f, -0.34f);
		org.joml.Vector3f targetL = new org.joml.Vector3f(0.14f, 1.48f, -0.68f);
		var ikSkel = ArticulatedPlayerRenderer.applyThirdPersonWeaponArmIk(
			skel, false, targetR, targetL, true, false, adsPlace.rightElbowPole(), adsPlace.leftElbowPole()
		);
		org.joml.Vector3f solvedR = ikSkel.rArmLM().transformPosition(0.0f, -0.375f, 0.0f, new org.joml.Vector3f());
		org.joml.Vector3f solvedL = ikSkel.lArmLM().transformPosition(0.0f, -0.375f, 0.0f, new org.joml.Vector3f());
		assertTrue(solvedR.distance(targetR) < 0.02f, "3P IK right wrist must meet grip target, err=" + solvedR.distance(targetR));
		assertTrue(solvedL.distance(targetL) < 0.02f, "3P IK left wrist must meet handguard target, err=" + solvedL.distance(targetL));

		// AK-12 buttpad sits +0.375 m behind hand_right_ik (9.83 u * 1.22 / 32); verify buttpad NEVER pierces torso back (+0.125 m)!
		org.joml.Vector3f akButtLocal = new org.joml.Vector3f(0.0f, 0.06f, 0.375f);
		org.joml.Vector3f neutralShoulder = new org.joml.Vector3f(0.375f, 1.375f, 0.0f);
		org.joml.Vector3f neutralHead = new org.joml.Vector3f(0.0f, 1.78f, 0.0f);
		for (PoseInput poseCheck : new PoseInput[] {
			adsIn, hipIn,
			new PoseInput(1.0f, 0.8f, 0f, 0f, 1.0f, true, true, false, false, true, false, false, false, false, false, false, false, false, 0, 0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f),
			new PoseInput(0f, 0f, 0f, 0f, 1.0f, true, true, false, false, false, false, false, false, false, false, false, false, false, 0, Sector0Messages.BODY_ACTION_RELOAD_TAC, 0.45f, 0f, 0f, 0f, 0f, 0f, 0f, 0f)
		}) {
			var pl = com.sector0.client.weapon.WeaponWorldRenderer.solveThirdPersonRiflePlacement(
				neutralShoulder, neutralHead, poseCheck, gripLocal, 0.0f, false
			);
			org.joml.Vector3f buttWorld = pl.weaponRot().transform(new org.joml.Vector3f(akButtLocal)).add(pl.weaponOrigin());
			assertTrue(buttWorld.z < 0.07f,
				"Buttstock pad must seat ON front of shoulder (NEVER pierce back face +0.125 m!), buttZ=" + buttWorld.z + " act=" + poseCheck.actionKind() + " ads=" + poseCheck.adsActive());
		}

		// 4) Parkour 1B mantle/vault/2B climb: hands plant DOWN onto block AND arms stay strictly OUTWARD (never into torso!)
		for (int pk : new int[] {
			Sector0Messages.BODY_ACTION_MANTLE_1B,
			Sector0Messages.BODY_ACTION_VAULT_1B,
			Sector0Messages.BODY_ACTION_CLIMB_2B
		}) {
			for (float p : new float[] {0.20f, 0.50f, 0.80f}) {
				PoseInput pkIn = new PoseInput(
					0f, 0.5f, 0f, 0f, 1.0f, false, false, false, false,
					false, false, false, false, false, false, false, false, false, 0,
					pk, p, 0f, 0f, 0f, 0f, 0f, 0f, 0f
				);
				Pose11 pkPose = ArticulatedPlayerPose.solve(pkIn);
				assertPoseAnatomicallyValid(pkPose);
				assertTrue(pkPose.rightArmUpper().rotZDeg() >= 0.0f,
					"Parkour right arm must abduct OUTWARD (>= 0), got " + pkPose.rightArmUpper().rotZDeg() + " act=" + pk);
				assertTrue(pkPose.leftArmUpper().rotZDeg() <= 0.0f,
					"Parkour left arm must abduct OUTWARD (<= 0), got " + pkPose.leftArmUpper().rotZDeg() + " act=" + pk);
				if (pk != Sector0Messages.BODY_ACTION_CLIMB_2B) {
					float leftSum = Math.abs(pkPose.leftArmUpper().rotXDeg()) + pkPose.leftArmLower().rotXDeg();
					assertTrue(leftSum < 105.0f,
						"1B parkour plant arm must press DOWN onto block, not wave overhead (sum=" + leftSum + " at p=" + p + ")");
				}
			}
		}
		// 4b) Prone barrel roll rigidly locks rifle inside torsoM() (rotates with body instead of hovering frozen!)
		PoseInput proneRollStart = new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, true, true, false, false,
			false, false, false, true, false, true, true, false, false, 0,
			0, 0f, 1.0f, 0f, 0.05f, 1.0f, 0f, 0f, 0f
		);
		PoseInput proneRollMid = new PoseInput(
			0f, 0f, 0f, 0f, 1.3f, true, true, false, false,
			false, false, false, true, false, true, true, false, false, 0,
			0, 0f, 1.0f, 0f, 0.50f, 1.0f, 0f, 0f, 0f
		);
		var rollSkel0 = ArticulatedPlayerRenderer.computeSkeletonMatrices(ArticulatedPlayerPose.solve(proneRollStart), false);
		var rollSkelMid = ArticulatedPlayerRenderer.computeSkeletonMatrices(ArticulatedPlayerPose.solve(proneRollMid), false);
		var rollPlace0 = com.sector0.client.weapon.WeaponWorldRenderer.solveThirdPersonRiflePlacement(
			rShoulderProne, headProne, proneRollStart, gripLocal, 0.0f, false, rollSkel0.torsoM()
		);
		var rollPlaceMid = com.sector0.client.weapon.WeaponWorldRenderer.solveThirdPersonRiflePlacement(
			rShoulderProne, headProne, proneRollMid, gripLocal, 0.0f, false, rollSkelMid.torsoM()
		);
		assertTrue(rollPlace0.twoHanded() && rollPlaceMid.twoHanded(), "rolling rifle stays locked in both hands");
		org.joml.Vector3f up0 = rollPlace0.weaponRot().transform(new org.joml.Vector3f(0, 1, 0));
		org.joml.Vector3f upMid = rollPlaceMid.weaponRot().transform(new org.joml.Vector3f(0, 1, 0));
		assertTrue(rollPlace0.weaponOrigin().y > 0.15f, "prone roll rifle must stay above ground at u=0, y=" + rollPlace0.weaponOrigin().y);
		assertTrue(rollPlace0.boreDir().z < -0.50f, "prone roll rifle bore must face forward (NOT backward into legs!), bore=" + rollPlace0.boreDir());
		assertTrue(up0.y > 0.50f, "prone roll rifle must start right-side-up at u=0, up0=" + up0);
		assertTrue(up0.dot(upMid) < -0.50f, "rifle orientation must roll upside-down with torso at 180 deg, dot=" + up0.dot(upMid));

		// 4c) Landing compression bends knees & drops pelvis cleanly
		PoseInput landIn = new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, false, false, false, false,
			false, false, false, false, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0.85f
		);
		Pose11 landPose = ArticulatedPlayerPose.solve(landIn);
		assertPoseAnatomicallyValid(landPose);
		assertTrue(landPose.pelvis().posY() < -0.15f && landPose.rightLegLower().rotXDeg() > 38.0f,
			"landing compression must drop pelvis and flex knees");
		assertTrue(com.sector0.client.input.ParkourController.CLIMB_2B_DURATION_S >= 0.90f,
			"2-block wall pull-up must be slower and weightier");
		assertFalse(com.sector0.client.input.ParkourController.shouldTriggerEffortGrunt(
			com.sector0.client.input.ParkourController.MoveKind.CLIMB_2B, 5000L, 1000L, 0.2f, 20.0f, 1
		), "Parkour effort grunt must respect 8-second anti-spam cooldown");

		// 5) Unified 1P=3P block mining, alternating air punches, and distinct heavy NPC hit punch
		PoseInput airPunch = new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, false, false, false, false,
			false, false, false, false, false, false, false, false, false, 0,
			Sector0Messages.BODY_ACTION_PUNCH_AIR_R, 0.36f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
		);
		PoseInput hitPunch = new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, false, false, false, false,
			false, false, false, false, false, false, false, false, false, 0,
			Sector0Messages.BODY_ACTION_PUNCH_HIT, 0.44f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
		);
		PoseInput mineBlock = new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, false, false, false, false,
			false, false, false, false, false, false, false, false, false, 0,
			Sector0Messages.BODY_ACTION_MINE_BLOCK, 0.22f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
		);
		Pose11 pAir = ArticulatedPlayerPose.solve(airPunch);
		Pose11 pHit = ArticulatedPlayerPose.solve(hitPunch);
		Pose11 pMine = ArticulatedPlayerPose.solve(mineBlock);
		assertPoseAnatomicallyValid(pAir);
		assertPoseAnatomicallyValid(pHit);
		assertPoseAnatomicallyValid(pMine);
		assertTrue(pAir.rightArmUpper().rotXDeg() < -70.0f, "Air punch must extend punch arm forward");
		assertTrue(pHit.rightArmLower().rotXDeg() > pAir.rightArmLower().rotXDeg() + 20.0f,
			"Living-target punch hit must exhibit distinct impact recoil compression vs air punch");
		assertTrue(pMine.rightArmUpper().rotXDeg() < -80.0f && pMine.rightArmLower().rotXDeg() > 45.0f,
			"Block mining must raise arm in distinct downward-chop stroke");

		// 6) Sprint-to-fire gate blocks until WeaponAnimationGraph finishes leaving run_loop/run_end
		var graph = new com.sector0.client.weapon.WeaponAnimationGraph();
		graph.setBaseLocomotion("run_loop", 0.0f);
		assertTrue(graph.isSprintTransitionBlockingFire());
		graph.setBaseLocomotionWithIntro("run_end", "idle", 0.08f);
		assertTrue(graph.isSprintTransitionBlockingFire());
		graph.setBaseLocomotion("walk_forward", 0.0f);
		assertFalse(graph.isSprintTransitionBlockingFire());

		// 7) GearClientState smoothActionT advances monotonically across high-FPS frames with stale 20 Hz server ticks
		var gear = new com.sector0.client.gear.GearClientState();
		var equipSync = new Sector0Messages.PlayerGearSync(
			1, "", 0, "vest_6b45", 255, "", 0, "", 0, "", 0,
			Sector0Messages.GEAR_ACTION_EQUIP_VEST, 10, 1200
		);
		float prevT = 0.0f;
		for (int i = 0; i < 20; i++) {
			gear.tickEntity(1, equipSync, 1.0f / 120.0f, 0f, 0f, false, 0f, 12f);
			float curT = gear.stateFor(1).smoothActionT;
			assertTrue(curT >= prevT - 1e-5f, "Gear equip animation must NEVER stutter backward between 20 Hz server ticks");
			prevT = curT;
		}
		assertTrue(prevT > 0.08f, "Gear equip animation must advance smoothly across 120 Hz frames");

		// 8) Regression: WeaponClientState.consumePendingJumpEffortTier() must NEVER abort active unarmed punches/mining!
		var wcs = new com.sector0.client.weapon.WeaponClientState();
		assertFalse(wcs.triggerUnarmedPunch(false));
		assertEquals(Sector0Messages.BODY_ACTION_PUNCH_AIR_R, wcs.unarmedActionKind());
		wcs.consumePendingJumpEffortTier();
		assertEquals(Sector0Messages.BODY_ACTION_PUNCH_AIR_R, wcs.unarmedActionKind(),
			"20 Hz jump-effort polling must never wipe active unarmed punch animations");
		assertTrue(wcs.triggerUnarmedPunch(false), "Consecutive air punches must alternate right -> left");
		assertEquals(Sector0Messages.BODY_ACTION_PUNCH_AIR_L, wcs.unarmedActionKind());

		// 9) Block 8A: Outward arm abduction (+Z right / -Z left), vest clearance, clean 1P roll mask (hides legs with torso),
		//    grounded side-splay prone (no vertical heels!), turn-in-place deadzone, and world-anchored parkour 2-bone IK!
		PoseInput idleUnarmed = new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, false, false, false, false,
			false, false, false, false, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
		);
		Pose11 idlePose = ArticulatedPlayerPose.solve(idleUnarmed);
		assertTrue(idlePose.rightArmUpper().rotZDeg() >= 5.5f && idlePose.rightArmUpper().rotZDeg() <= 8.5f,
			"Idle right arm must splay cleanly OUTWARD (+Z) close to torso, got " + idlePose.rightArmUpper().rotZDeg());
		assertTrue(idlePose.leftArmUpper().rotZDeg() <= -5.5f && idlePose.leftArmUpper().rotZDeg() >= -8.5f,
			"Idle left arm must splay cleanly OUTWARD (-Z) close to torso, got " + idlePose.leftArmUpper().rotZDeg());
		Pose11 vestIdle = ArticulatedPlayerPose.applyVestAbductionClearance(idlePose, true, false, false, false);
		assertTrue(vestIdle.rightArmUpper().rotZDeg() > idlePose.rightArmUpper().rotZDeg() + 2.5f, "Wearing vest must increase outward arm clearance");

		// Unarmed walk & sprint forward-swinging forearms must angle INWARD toward midline (never flare outward!), both bare and with vest.
		float rightFwdWalkPos = (float) (-Math.PI * 0.5 / 0.6662); // sinW = -1 -> right arm swings forward
		float leftFwdWalkPos = (float) (Math.PI * 0.5 / 0.6662);   // sinW = +1 -> left arm swings forward
		for (boolean sprintMode : new boolean[] {false, true}) {
			for (boolean wearVest : new boolean[] {false, true}) {
				PoseInput rFwdIn = new PoseInput(
					rightFwdWalkPos, sprintMode ? 1.0f : 0.65f, 0f, 0f, 1.0f, false, false, false, false,
					sprintMode, false, false, false, false, false, false, false, false, 0,
					0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
				);
				Pose11 rFwdPose = ArticulatedPlayerPose.applyVestAbductionClearance(
					ArticulatedPlayerPose.solve(rFwdIn), wearVest, false, false, false
				);
				var rFwdSkel = ArticulatedPlayerRenderer.computeSkeletonMatrices(rFwdPose, false);
				Vector3f rElbowPos = rFwdSkel.rArmLM().transformPosition(0f, 0f, 0f, new Vector3f());
				Vector3f rWristPos = rFwdSkel.rightWristPos();
				assertTrue(rWristPos.x < rElbowPos.x - 0.03f,
					"Forward-swinging right forearm must angle INWARD (wrist.x < elbow.x), sprint=" + sprintMode
						+ " vest=" + wearVest + " elbow=" + rElbowPos + " wrist=" + rWristPos);
				assertTrue(rWristPos.x < 0.34f && rWristPos.x > 0.05f,
					"Forward-swinging right wrist must stay cleanly inward without crossing centerline, got " + rWristPos);

				PoseInput lFwdIn = new PoseInput(
					leftFwdWalkPos, sprintMode ? 1.0f : 0.65f, 0f, 0f, 1.0f, false, false, false, false,
					sprintMode, false, false, false, false, false, false, false, false, 0,
					0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
				);
				Pose11 lFwdPose = ArticulatedPlayerPose.applyVestAbductionClearance(
					ArticulatedPlayerPose.solve(lFwdIn), wearVest, false, false, false
				);
				var lFwdSkel = ArticulatedPlayerRenderer.computeSkeletonMatrices(lFwdPose, false);
				Vector3f lElbowPos = lFwdSkel.lArmLM().transformPosition(0f, 0f, 0f, new Vector3f());
				Vector3f lWristPos = lFwdSkel.leftWristPos();
				assertTrue(lWristPos.x > lElbowPos.x + 0.03f,
					"Forward-swinging left forearm must angle INWARD (wrist.x > elbow.x), sprint=" + sprintMode
						+ " vest=" + wearVest + " elbow=" + lElbowPos + " wrist=" + lWristPos);
				assertTrue(lWristPos.x > -0.34f && lWristPos.x < -0.05f,
					"Forward-swinging left wrist must stay cleanly inward without crossing centerline, got " + lWristPos);
				// Back-swinging arm must stay neatly inline behind shoulder (not chicken-winging way outward!)
				Vector3f rBackWrist = lFwdSkel.rightWristPos();
				assertTrue(rBackWrist.x < 0.48f,
					"Back-swinging right wrist must stay cleanly behind hip without flaring wide, got " + rBackWrist);
			}
		}

		FirstPersonVisibilityMask rollPeakMask = ArticulatedPlayerPose.resolveUnifiedFirstPersonMask(false, false, true);
		assertFalse(rollPeakMask.renderTorso());
		assertFalse(rollPeakMask.renderLegs(), "1P roll peak must hide legs alongside torso so legs never float through invisible chest");

		PoseInput proneFlat = new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, false, false, false, false,
			false, false, false, true, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 1.0f, 0f, 0f, 0f
		);
		Pose11 pronePose = ArticulatedPlayerPose.solve(proneFlat);
		assertTrue(pronePose.pelvis().posY() <= -0.55f && pronePose.pelvis().posY() >= -0.61f,
			"Prone pelvis must rest flush ON grass without sinking boots underground, got " + pronePose.pelvis().posY());
		assertTrue(pronePose.rightLegUpper().rotYDeg() > 60.0f && pronePose.leftLegUpper().rotYDeg() < -60.0f,
			"Prone hips must stay truly externally rotated (right +Y, left -Y) so frog-crawl knees stay flat on grass");
		// Verify real 3D skeleton knee & foot heights across prone idle AND active crawling stay FLAT on grass (0.09..0.25 m):
		// NEVER sinking underground (< 0.08) and NEVER kicking boots up into the sky (> 0.25)!
		for (float cWalk : new float[] {0.0f, 1.2f, 2.4f, 3.6f, 4.8f}) {
			PoseInput crawlCheck = new PoseInput(
				cWalk, cWalk > 0f ? 0.8f : 0f, 0f, 0f, 0.4f, false, false, false, false,
				false, false, false, true, cWalk > 0f, false, false, false, false, 0,
				0, 0f, 0f, 0f, 0f, 1.0f, 0f, 0f, 0f
			);
			var cSkel = ArticulatedPlayerRenderer.computeSkeletonMatrices(ArticulatedPlayerPose.solve(crawlCheck), false);
			org.joml.Vector3f rKnee = cSkel.rLegLM().transformPosition(0f, 0f, 0f, new org.joml.Vector3f());
			org.joml.Vector3f lKnee = cSkel.lLegLM().transformPosition(0f, 0f, 0f, new org.joml.Vector3f());
			org.joml.Vector3f rFoot = cSkel.rLegLM().transformPosition(0f, -0.375f, 0f, new org.joml.Vector3f());
			org.joml.Vector3f lFoot = cSkel.lLegLM().transformPosition(0f, -0.375f, 0f, new org.joml.Vector3f());
			assertTrue(rKnee.y >= 0.08f && lKnee.y >= 0.08f && rFoot.y >= 0.08f && lFoot.y >= 0.08f,
				"Prone crawl knees & boots must stay strictly above ground (Y >= 0.08 m): rK=" + rKnee.y
					+ " lK=" + lKnee.y + " rF=" + rFoot.y + " lF=" + lFoot.y);
			assertTrue(rKnee.y <= 0.25f && lKnee.y <= 0.25f && rFoot.y <= 0.25f && lFoot.y <= 0.25f,
				"Prone crawl knees & boots must stay FLAT on grass (NEVER sticking up in sky Y > 0.25 m): rK=" + rKnee.y
					+ " lK=" + lKnee.y + " rF=" + rFoot.y + " lF=" + lFoot.y);
		}
		// Prone reload must reach left arm out to the LEFT SIDE HIP POCKET (not stuck frozen at forward grip!)
		PoseInput proneRel = new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, true, true, false, false,
			false, false, false, true, false, false, false, false, false, 0,
			Sector0Messages.BODY_ACTION_RELOAD_TAC, 0.44f, 0f, 0f, 0f, 1.0f, 0f, 0f, 0f
		);
		Pose11 proneRelPose = ArticulatedPlayerPose.solve(proneRel);
		assertTrue(proneRelPose.leftArmUpper().rotYDeg() < -20.0f && proneRelPose.leftArmUpper().rotXDeg() > -60.0f,
			"Prone reload must sweep left arm out to left side hip pocket, got " + proneRelPose.leftArmUpper());

		// Turn-in-place: small 15 deg head glance keeps torso still; 65 deg turn pivots torso smoothly!
		long t0 = 1_000_000_000L;
		float yawInit = ArticulatedPlayerRenderer.solveTurnInPlaceBodyYaw(9099, 0f, 0f, true, false, false, t0);
		assertEquals(0f, yawInit, 1e-3f);
		float yawGlance = ArticulatedPlayerRenderer.solveTurnInPlaceBodyYaw(9099, 0f, 15f, false, false, false, t0 + 16_000_000L);
		assertEquals(0f, yawGlance, 1e-3f, "Small 15 deg head glance must not spin stationary unarmed torso");
		float yawTurn = ArticulatedPlayerRenderer.solveTurnInPlaceBodyYaw(9099, 0f, 65f, false, false, false, t0 + 48_000_000L);
		assertTrue(yawTurn > 15.0f, "Turning head 65 deg must smoothly pivot torso so arm never crosses chest, got " + yawTurn);
	}

	@Test
	void unified1P3PFoodDrinkSyringeAndGrenadeChoreographyHitsExactAnatomicalTargets() {
		Pose11 base = ArticulatedPlayerPose.solve(new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, false, false, false, false,
			false, false, false, false, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
		));

		// 1) Food/Drink OPENING brings left hand across to right hand's cap; CONSUMING puts right wrist dead-center at mouth (|X| < 0.08 m)!
		var openCtx = HeldItemPoseLibrary.Context.full(
			"canteen_water", null, true, 0, 0f,
			com.sector0.client.medical.MedicalClientState.ANIM_SELF_EAT_DRINK, "canteen_water",
			HeldItemPoseLibrary.MED_PHASE_OPENING, 0.35f,
			false, false, 0f, false, false, false, 0f, 0f, 0f, 0f, 0.5f, false, false, false, 0f
		);
		var openSkel = ArticulatedPlayerRenderer.computeSkeletonMatrices(
			HeldItemPoseLibrary.applyOverlay(base, HeldItemPoseLibrary.solve(openCtx)), false
		);
		assertTrue(openSkel.rightWristPos().distance(openSkel.leftWristPos()) < 0.24f,
			"OPENING must bring left hand onto right hand cap/lid, dist=" + openSkel.rightWristPos().distance(openSkel.leftWristPos()));

		var sipCtx = HeldItemPoseLibrary.Context.full(
			"canteen_water", null, true, 0, 0f,
			com.sector0.client.medical.MedicalClientState.ANIM_SELF_EAT_DRINK, "canteen_water",
			HeldItemPoseLibrary.MED_PHASE_CONSUMING, 0.50f,
			false, false, 0f, false, false, false, 0f, 0f, 0f, 0f, 1.0f, false, false, false, 0f
		);
		var sipSkel = ArticulatedPlayerRenderer.computeSkeletonMatrices(
			HeldItemPoseLibrary.applyOverlay(base, HeldItemPoseLibrary.solve(sipCtx)), false
		);
		var mouthWrist = sipSkel.rightWristPos();
		assertTrue(Math.abs(mouthWrist.x) < 0.085f && mouthWrist.y > 1.48f,
			"CONSUMING drink/food must center wrist on mouth (|X|<0.085, Y>1.48), got " + mouthWrist);

		// 2) Syringe 4-phase: cap-pop -> left forearm jab (wrists meet) -> withdraw
		var jabCtx = HeldItemPoseLibrary.Context.full(
			"adrenaline_syringe", null, true, 0, 0f,
			com.sector0.client.medical.MedicalClientState.ANIM_SELF_INJECT, "adrenaline_syringe",
			HeldItemPoseLibrary.MED_PHASE_CONSUMING, 0.55f,
			false, false, 0f, false, false, false, 0f, 0f, 0f, 0f, 1.0f, false, false, false, 0f
		);
		var jabSkel = ArticulatedPlayerRenderer.computeSkeletonMatrices(
			HeldItemPoseLibrary.applyOverlay(base, HeldItemPoseLibrary.solve(jabCtx)), false
		);
		assertTrue(jabSkel.rightWristPos().distance(jabSkel.leftWristPos()) < 0.22f,
			"Syringe plunge phase must press right hand onto presented left forearm, dist=" + jabSkel.rightWristPos().distance(jabSkel.leftWristPos()));

		// 3) Grenade pin-pull yanks left arm outward; overhand cook cocks right arm far back; underhand scoops low!
		var pinStart = HeldItemPoseLibrary.solve(HeldItemPoseLibrary.Context.full(
			"rgd5_grenade", null, true, Sector0Messages.BODY_ACTION_GRENADE_PIN, 0.05f,
			0, "", 0, 0f, false, true, 0.05f, false, false, false, 0f, 0f, 0f, 0f, 0.2f, false, false, false, 0f
		));
		var pinEnd = HeldItemPoseLibrary.solve(HeldItemPoseLibrary.Context.full(
			"rgd5_grenade", null, true, Sector0Messages.BODY_ACTION_GRENADE_PIN, 0.92f,
			0, "", 0, 0f, false, true, 0.92f, false, false, false, 0f, 0f, 0f, 0f, 0.5f, false, false, false, 0f
		));
		assertTrue(pinEnd.leftArmUpper().rotYDeg() < pinStart.leftArmUpper().rotYDeg() - 25.0f,
			"Pin pull must visibly yank left arm outward from pin ring");

		var cookOv = HeldItemPoseLibrary.solve(HeldItemPoseLibrary.Context.full(
			"rgd5_grenade", null, true, Sector0Messages.BODY_ACTION_GRENADE_COOK, 0.5f,
			0, "", 0, 0f, false, true, 1.0f, true, false, false, 0f, 0f, 0f, 0f, 1.0f, false, false, false, 0f
		));
		assertTrue(cookOv.rightArmUpper().rotXDeg() <= -102.0f && cookOv.rightArmUpper().rotXDeg() >= -116.0f,
			"Overhand grenade cook/windup must frame arm overhead at ~-108 deg (readable in 1P & 3P), got " + cookOv.rightArmUpper().rotXDeg());
		assertTrue(cookOv.rightArmUpper().rotYDeg() >= 14.0f,
			"Overhand grenade cook must angle arm outward right so grenade never occludes 1P crosshair, got " + cookOv.rightArmUpper().rotYDeg());

		// Continuous seam check: overhand cook -> throw start (ap=0.0) must match smoothly without a 1-frame snap!
		var throwStart = HeldItemPoseLibrary.solve(HeldItemPoseLibrary.Context.full(
			"rgd5_grenade", null, true, Sector0Messages.BODY_ACTION_ITEM_THROW, 0.0f,
			0, "", 0, 0f, false, true, 1.0f, true, false, false, 0f, 0f, 0f, 0f, 1.0f, false, false, false, 0f
		));
		assertTrue(Math.abs(throwStart.rightArmUpper().rotXDeg() - cookOv.rightArmUpper().rotXDeg()) < 6.0f,
			"Overhand cook -> throw start must be continuous without jump");

		var underOv = HeldItemPoseLibrary.solve(HeldItemPoseLibrary.Context.full(
			"rgd5_grenade", null, true, Sector0Messages.BODY_ACTION_GRENADE_WINDUP_UNDERHAND, 0.5f,
			0, "", 0, 0f, false, true, 1.0f, true, true, false, 0f, 0f, 0f, 0f, 1.0f, false, false, false, 0f
		));
		assertTrue(underOv.rightArmUpper().rotXDeg() > 20.0f,
			"Underhand grenade windup must drop right arm low behind hip, got " + underOv.rightArmUpper().rotXDeg());
	}

	@Test
	void proneLateralBarrelRollSpinsAroundLongitudinalSpineNeverCompassYaw() {
		// Verify prone barrel roll keeps spine/head pointing forward (-Z) across the entire 360-degree turn
		// while rolling right shoulder DOWN at u=0.25 and back DOWN (belly UP) at u=0.50!
		float[] progressSteps = {0.0f, 0.25f, 0.50f, 0.75f, 1.0f};
		for (float u : progressSteps) {
			PoseInput in = new PoseInput(
				0, 0, 0, 0, 1.0f,
				false, false, false, false, false, false, false, true, false,
				true, true, false, false, 0, 0, 0,
				1.0f, 0.0f, u, 1.0f, 0.0f, 0.0f, 0.0f
			);
			Pose11 p = ArticulatedPlayerPose.solve(in);
			assertTrue(p.proneBarrelRoll(), "Prone roll must set proneBarrelRoll=true");
			var skel = ArticulatedPlayerRenderer.computeSkeletonMatrices(p, false);
			Vector3f spineWorld = skel.pelvisM().transformDirection(new Vector3f(0.0f, 1.0f, 0.0f)).normalize();
			assertTrue(spineWorld.z < -0.95f && Math.abs(spineWorld.x) < 0.05f,
				"Spine must stay pointing forward (-Z) throughout prone barrel roll at u=" + u + ", got " + spineWorld);
			if (Math.abs(u - 0.50f) < 1e-3f) {
				Vector3f backWorld = skel.pelvisM().transformDirection(new Vector3f(0.0f, 0.0f, 1.0f)).normalize();
				assertTrue(backWorld.y < -0.90f,
					"At u=0.50 mid-barrel-roll, back (+Z) must face DOWN toward ground (belly UP), got " + backWorld);
			}
			if (Math.abs(u - 0.25f) < 1e-3f) {
				// smoothstep(0.25) = 0.15625 -> 56.25 deg right roll: right shoulder (+X) rolls downward (-Y)
				Vector3f rightShoulderWorld = skel.pelvisM().transformDirection(new Vector3f(1.0f, 0.0f, 0.0f)).normalize();
				assertTrue(rightShoulderWorld.y < -0.50f,
					"At u=0.25 rolling right, right shoulder (+X) must tuck downward toward ground, got " + rightShoulderWorld);
			}
		}
	}

	@Test
	void thirdPersonRifleHandsReachAndClearBodyAcrossAllStances() {
		float invU = 1.32f / 32.0f; // matches WeaponWorldRenderer.WEAPON_3P_SCALE / 32
		Vector3f gripLocal = new Vector3f(0.0f, -2.0f * invU, 0.40f * invU);
		Vector3f supportLocal = new Vector3f(0.0f, 0.35f * invU, -9.4f * invU);
		float[] spineZUnits = {9.0f, 6.0f, 2.5f, -1.5f, -5.5f, -9.0f};
		float[] spineYUnits = {0.8f, -0.6f};

		record StanceCase(String name, PoseInput in, boolean twoHanded) {}
		List<StanceCase> cases = new ArrayList<>();
		cases.add(new StanceCase("standing_ads", new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, true, true, false, true,
			false, false, false, false, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
		), true));
		cases.add(new StanceCase("standing_hipfire", new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, true, true, false, false,
			false, false, false, false, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
		), true));
		cases.add(new StanceCase("standing_sprint", new PoseInput(
			1.2f, 1.0f, 0f, 0f, 1.0f, true, true, false, false,
			true, false, false, false, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
		), true));
		cases.add(new StanceCase("standing_reload", new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, true, true, false, false,
			false, false, false, false, false, false, false, false, false, 0,
			Sector0Messages.BODY_ACTION_RELOAD_TAC, 0.45f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
		), false));
		cases.add(new StanceCase("prone_idle", new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, true, true, false, false,
			false, false, false, true, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
		), true));
		cases.add(new StanceCase("prone_ads", new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, true, true, false, true,
			false, false, false, true, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
		), true));
		for (int i = 0; i < 6; i++) {
			float t = i * 0.22f;
			cases.add(new StanceCase("prone_crawl_" + i, new PoseInput(
				i * 1.1f, 0.85f, 0f, 0f, 1.0f, true, true, false, false,
				false, false, false, true, true, false, false, false, false, 0,
				0, 0f, 0f, 0f, 0f, t, 0f, 0f, 0f
			), true));
		}

		float shoulderX = (4.0f + 4.0f * 0.5f) / 16.0f;
		float torsoH = 12.0f / 16.0f;
		List<String> violations = new ArrayList<>();
		for (StanceCase c : cases) {
			Pose11 pose = ArticulatedPlayerPose.solve(c.in());
			ArticulatedSkeleton11 skel = ArticulatedPlayerRenderer.computeSkeletonMatrices(pose, false);
			Vector3f rShoulder = skel.torsoM().transformPosition(shoulderX, torsoH - 2.0f / 16.0f, 0.0f, new Vector3f());
			Vector3f lShoulder = skel.torsoM().transformPosition(-shoulderX, torsoH - 2.0f / 16.0f, 0.0f, new Vector3f());
			Vector3f headOrigin = skel.headM().transformPosition(0.0f, 0.28f, 0.0f, new Vector3f());

			var placement = com.sector0.client.weapon.WeaponWorldRenderer.solveThirdPersonRiflePlacement(
				rShoulder, headOrigin, c.in(), gripLocal, 0.0f, false, skel.torsoM()
			);
			Vector3f rightTarget = placement.weaponRot().transform(new Vector3f(gripLocal)).add(placement.weaponOrigin());
			Vector3f leftTargetRaw = placement.weaponRot().transform(new Vector3f(supportLocal)).add(placement.weaponOrigin());
			Vector3f leftTarget = com.sector0.client.weapon.WeaponWorldRenderer.clampSupportWristToReach(
				lShoulder, rightTarget, new Vector3f(leftTargetRaw)
			);
			ArticulatedSkeleton11 ikSkel = ArticulatedPlayerRenderer.applyThirdPersonWeaponArmIk(
				skel, false, rightTarget, leftTarget, c.twoHanded() ? 1.0f : 0.0f, false,
				placement.rightElbowPole(), placement.leftElbowPole()
			);

			// 1) Hands MUST physically touch weapon targets (ZERO floating left hand!)
			float rErr = ikSkel.rightHandTipPos().distance(rightTarget);
			if (rErr >= 0.015f) {
				violations.add(c.name() + ": 3P right hand missed pistol grip by " + rErr + " m");
			}
			if (c.twoHanded()) {
				float lErr = ikSkel.leftHandTipPos().distance(leftTarget);
				if (lErr >= 0.015f) {
					violations.add(c.name() + ": 3P left hand floating off handguard by " + lErr + " m");
				}
				float slideFrac = leftTargetRaw.distance(leftTarget) / Math.max(1e-4f, leftTargetRaw.distance(rightTarget));
				if (slideFrac >= 0.45f) {
					violations.add(c.name() + ": 3P left hand slid too far back toward grip, frac=" + slideFrac);
				}
			}

			// 2) Rifle spine (buttpad +9u through handguard -9u) MUST NOT clip inside torso or head boxes!
			Matrix4f invTorso = new Matrix4f(skel.torsoM()).invert();
			Matrix4f invHead = new Matrix4f(skel.headM()).invert();
			for (float zu : spineZUnits) {
				for (float yu : spineYUnits) {
					Vector3f worldPt = placement.weaponRot()
						.transform(new Vector3f(0.0f, yu * invU, zu * invU))
						.add(placement.weaponOrigin());
					Vector3f tLocal = invTorso.transformPosition(new Vector3f(worldPt));
					boolean insideTorso = Math.abs(tLocal.x) < 0.225f
						&& tLocal.y > 0.025f && tLocal.y < 0.725f
						&& Math.abs(tLocal.z) < 0.105f;
					if (insideTorso) {
						violations.add(c.name() + ": rifle (z=" + zu + "u,y=" + yu + "u) clips TORSO at " + tLocal);
					}

					Vector3f hLocal = invHead.transformPosition(new Vector3f(worldPt));
					boolean insideHead = Math.abs(hLocal.x) < 0.225f
						&& hLocal.y > 0.025f && hLocal.y < 0.475f
						&& Math.abs(hLocal.z) < 0.225f;
					if (insideHead) {
						violations.add(c.name() + ": rifle (z=" + zu + "u,y=" + yu + "u) clips HEAD at " + hLocal);
					}
				}
			}
		}
		assertTrue(violations.isEmpty(), "3P rifle grip/clearance violations:\n" + String.join("\n", violations));
	}

	@Test
	void thirdPersonReloadEndSupportIkBlendSmoothlyGlidesWithoutTeleport() {
		PoseInput in = new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, true, true, false, false,
			false, false, false, false, false, false, false, false, false, 0,
			Sector0Messages.BODY_ACTION_RELOAD_TAC, 0.85f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
		);
		ArticulatedSkeleton11 skel = ArticulatedPlayerRenderer.computeSkeletonMatrices(ArticulatedPlayerPose.solve(in), false);
		Vector3f rTarget = new Vector3f(0.18f, 1.24f, -0.34f);
		Vector3f lTarget = new Vector3f(0.06f, 1.28f, -0.64f);
		Vector3f rPole = new Vector3f(0.58f, -0.78f, 0.24f);
		Vector3f lPole = new Vector3f(-0.42f, -0.88f, 0.18f);

		Vector3f prevWrist = null;
		float prevDist = Float.POSITIVE_INFINITY;
		for (int i = 0; i <= 4; i++) {
			float b = i * 0.25f;
			ArticulatedSkeleton11 blended = ArticulatedPlayerRenderer.applyThirdPersonWeaponArmIk(
				skel, false, rTarget, lTarget, b, false, rPole, lPole
			);
			Vector3f w = blended.leftHandTipPos();
			float dist = w.distance(lTarget);
			assertTrue(dist <= prevDist + 0.02f, "Left hand must converge monotonically at blend=" + b + ", dist=" + dist);
			if (prevWrist != null) {
				assertTrue(prevWrist.distance(w) < 0.22f, "Reload-end blend step must stay smooth without snap");
			}
			prevWrist = new Vector3f(w);
			prevDist = dist;
		}
		assertTrue(prevDist < 0.015f, "At blend=1.0 left hand must weld directly onto handguard target, dist=" + prevDist);
	}

	@Test
	void fullBodyProneCrawlAnimatesPelvisTorsoHeadBothArmsAndFlatLegs() {
		for (boolean armed : new boolean[] {false, true}) {
			float minPX = Float.POSITIVE_INFINITY, maxPX = Float.NEGATIVE_INFINITY;
			float minPRZ = Float.POSITIVE_INFINITY, maxPRZ = Float.NEGATIVE_INFINITY;
			float minTorY = Float.POSITIVE_INFINITY, maxTorY = Float.NEGATIVE_INFINITY;
			float minTorZ = Float.POSITIVE_INFINITY, maxTorZ = Float.NEGATIVE_INFINITY;
			float minHeadY = Float.POSITIVE_INFINITY, maxHeadY = Float.NEGATIVE_INFINITY;
			float minRArm = Float.POSITIVE_INFINITY, maxRArm = Float.NEGATIVE_INFINITY;
			float minLArm = Float.POSITIVE_INFINITY, maxLArm = Float.NEGATIVE_INFINITY;
			for (int i = 0; i < 16; i++) {
				PoseInput in = new PoseInput(
					i * 0.5f, 0.9f, 0f, 0f, 1.0f, armed, armed, false, false,
					false, false, false, true, true, false, false, false, false, 0,
					0, 0f, 0f, 0f, 0f, i * 0.09f, 0f, 0f, 0f
				);
				Pose11 p = ArticulatedPlayerPose.solve(in);
				assertPoseAnatomicallyValid(p);
				minPX = Math.min(minPX, p.pelvis().posX());
				maxPX = Math.max(maxPX, p.pelvis().posX());
				minPRZ = Math.min(minPRZ, p.pelvis().rotZDeg());
				maxPRZ = Math.max(maxPRZ, p.pelvis().rotZDeg());
				minTorY = Math.min(minTorY, p.torso().rotYDeg());
				maxTorY = Math.max(maxTorY, p.torso().rotYDeg());
				minTorZ = Math.min(minTorZ, p.torso().rotZDeg());
				maxTorZ = Math.max(maxTorZ, p.torso().rotZDeg());
				minHeadY = Math.min(minHeadY, p.head().rotYDeg());
				maxHeadY = Math.max(maxHeadY, p.head().rotYDeg());
				minRArm = Math.min(minRArm, p.rightArmUpper().rotXDeg());
				maxRArm = Math.max(maxRArm, p.rightArmUpper().rotXDeg());
				minLArm = Math.min(minLArm, p.leftArmUpper().rotXDeg());
				maxLArm = Math.max(maxLArm, p.leftArmUpper().rotXDeg());

				ArticulatedSkeleton11 skel = ArticulatedPlayerRenderer.computeSkeletonMatrices(p, false);
				float rFootY = skel.rLegLM().transformPosition(0f, -0.375f, 0f, new Vector3f()).y;
				float lFootY = skel.lLegLM().transformPosition(0f, -0.375f, 0f, new Vector3f()).y;
				assertTrue(rFootY >= 0.005f && rFootY <= 0.34f, "Prone crawl right foot must stay flat near ground, y=" + rFootY);
				assertTrue(lFootY >= 0.005f && lFootY <= 0.34f, "Prone crawl left foot must stay flat near ground, y=" + lFootY);
			}
			String tag = armed ? "armed" : "unarmed";
			assertTrue(maxPX - minPX >= 0.045f, tag + " crawl must shift pelvis laterally, range=" + (maxPX - minPX));
			assertTrue(maxPRZ - minPRZ >= 13.0f, tag + " crawl must roll hips, range=" + (maxPRZ - minPRZ));
			assertTrue(maxTorY - minTorY >= 20.0f, tag + " crawl must twist torso, range=" + (maxTorY - minTorY));
			assertTrue(maxTorZ - minTorZ >= 8.0f, tag + " crawl must counter-roll shoulders, range=" + (maxTorZ - minTorZ));
			assertTrue(maxHeadY - minHeadY >= 8.0f, tag + " crawl must counter-stabilize head, range=" + (maxHeadY - minHeadY));
			assertTrue(maxRArm - minRArm >= 30.0f, tag + " crawl must drive right arm, range=" + (maxRArm - minRArm));
			assertTrue(maxLArm - minLArm >= 30.0f, tag + " crawl must drive left arm, range=" + (maxLArm - minLArm));
		}
	}

	@Test
	void seamlessSkinnedLimbAndTorsoMatchVanillaAtRestAndEliminateJointCracksInMotion() {
		float px = 1.0f / 16.0f;
		float segH = 6.0f * px;
		List<float[]> restLimb = new ArrayList<>();
		VertexConsumer rec = vertexRecorder(restLimb);
		Matrix4f upperRest = new Matrix4f();
		Matrix4f lowerRest = new Matrix4f().translation(0.0f, -segH, 0.0f);
		FirstPersonArmRenderer.emitConnectedLimb(
			rec, new Matrix4f(), new Matrix3f(), upperRest, lowerRest, segH,
			-2.0f * px, 2.0f * px, 2.0f * px, -segH, -2.0f * px, 2.0f * px,
			40, 16, 4, 4, 6, 64f, 64f, 0xFFFFFFFF, 0xF000F0
		);
		// Upper band (16 verts) + lower band (16 verts) + top cap (4) + bottom cap (4) = 40 vertices
		assertEquals(40, restLimb.size());
		float minY = Float.POSITIVE_INFINITY, maxY = Float.NEGATIVE_INFINITY;
		float minX = Float.POSITIVE_INFINITY, maxX = Float.NEGATIVE_INFINITY;
		for (float[] v : restLimb) {
			minX = Math.min(minX, v[0]); maxX = Math.max(maxX, v[0]);
			minY = Math.min(minY, v[1]); maxY = Math.max(maxY, v[1]);
		}
		// Rest limb spans exact Sector-0 segment geometry: x in [-2px..+2px], y in [-12px..+2px] (exact match to emitSeg!)
		assertEquals(-2.0f * px, minX, 1e-5f);
		assertEquals(2.0f * px, maxX, 1e-5f);
		assertEquals(-12.0f * px, minY, 1e-5f);
		assertEquals(2.0f * px, maxY, 1e-5f);

		// At 90 deg elbow flex, upper band bottom vertices MUST equal lower band top vertices identically (zero crack!)
		List<float[]> bentLimb = new ArrayList<>();
		Matrix4f lowerBent = new Matrix4f().translation(0.0f, -segH, 0.0f).rotateX((float) Math.toRadians(90.0f));
		FirstPersonArmRenderer.emitConnectedLimb(
			vertexRecorder(bentLimb), new Matrix4f(), new Matrix3f(), upperRest, lowerBent, segH,
			-2.0f * px, 2.0f * px, 2.0f * px, -segH, -2.0f * px, 2.0f * px,
			40, 16, 4, 4, 6, 64f, 64f, 0xFFFFFFFF, 0xF000F0
		);
		// Upper band front face: verts [0..3], bottom edge is verts 2,3; lower band front face: verts [16..19], top edge is verts 16,17
		for (int face = 0; face < 4; face++) {
			float[] uBotRight = bentLimb.get(face * 4 + 2);
			float[] uBotLeft = bentLimb.get(face * 4 + 3);
			float[] lTopLeft = bentLimb.get(16 + face * 4);
			float[] lTopRight = bentLimb.get(16 + face * 4 + 1);
			assertEquals(uBotLeft[0], lTopLeft[0], 1e-5f, "Joint ring must be watertight on face " + face);
			assertEquals(uBotLeft[1], lTopLeft[1], 1e-5f);
			assertEquals(uBotLeft[2], lTopLeft[2], 1e-5f);
			assertEquals(uBotRight[0], lTopRight[0], 1e-5f);
			assertEquals(uBotRight[1], lTopRight[1], 1e-5f);
			assertEquals(uBotRight[2], lTopRight[2], 1e-5f);
			assertEquals(uBotLeft[4], lTopLeft[4], 1e-5f, "Continuous V coordinate across elbow seam");
		}

		// Continuous 3-ring torso welded to pelvisM at y=0 even under +25 deg forward lean and +28 deg ADS twist
		List<float[]> twistedTorso = new ArrayList<>();
		Matrix4f pelvisM = new Matrix4f().translation(0.0f, 12.0f * px, 0.0f);
		Matrix4f torsoM = new Matrix4f(pelvisM)
			.rotateY((float) Math.toRadians(-28.0f))
			.rotateX((float) Math.toRadians(-25.0f));
		FirstPersonArmRenderer.emitConnectedTorso(
			vertexRecorder(twistedTorso), new Matrix4f(), new Matrix3f(), pelvisM, torsoM,
			-4.0f * px, 4.0f * px, 0.0f, 4.5f * px, 12.0f * px, -2.0f * px, 2.0f * px,
			1.0f, 16, 16, 8, 4, 0, 12, false, 64f, 64f, 0xFFFFFFFF, 0xF000F0
		);
		// Bottom cap (last 4 vertices) MUST lie flat on pelvis y = 12*px with zero hip detachment!
		for (int i = twistedTorso.size() - 4; i < twistedTorso.size(); i++) {
			assertEquals(12.0f * px, twistedTorso.get(i)[1], 1e-5f, "Torso bottom ring must stay welded to pelvisM");
		}

		// Clavicle follow & hip seat: exact zero at rest, bounded <= 0.8 px in extreme poses
		float[] idleClav = ArticulatedPlayerPose.computeClavicleOffsetM(ArticulatedPlayerPose.BonePose.rot(-4.0f, 0.0f, 6.5f), true);
		assertArrayEquals(new float[] {0.0f, 0.0f, 0.0f}, idleClav, 1e-6f);
		float[] raisedClav = ArticulatedPlayerPose.computeClavicleOffsetM(ArticulatedPlayerPose.BonePose.rot(-130.0f, -35.0f, 30.0f), true);
		assertTrue(raisedClav[0] < -0.01f && Math.abs(raisedClav[0]) <= 0.8f * px + 1e-5f, "Clavicle inward follow bounded <= 0.8 px");
		assertTrue(raisedClav[2] < -0.01f && Math.abs(raisedClav[2]) <= 0.8f * px + 1e-5f, "Clavicle forward protraction bounded <= 0.8 px");
		assertEquals(0.0f, ArticulatedPlayerPose.computeHipSocketSeatM(ArticulatedPlayerPose.BonePose.rot(-5.0f, 0.0f, 0.0f)), 1e-6f);
		assertTrue(ArticulatedPlayerPose.computeHipSocketSeatM(ArticulatedPlayerPose.BonePose.rot(-75.0f, 0.0f, 0.0f)) > 0.01f);
	}

	@Test
	void pose11CrossfaderEliminatesTeleportsAcrossStateFlipsAndRemoteRollExtrapolatesAt144Hz() {
		Pose11Crossfader fader = new Pose11Crossfader();
		Pose11 idle = ArticulatedPlayerPose.solve(new PoseInput(
			0f, 0f, 0f, 0f, 1.0f, false, false, false, false,
			false, false, false, false, false, false, false, false, false, 0,
			0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
		));
		Pose11 overheadPose = new Pose11(
			idle.pelvis(), ArticulatedPlayerPose.BonePose.rot(18f, -24f, 0f), idle.head(),
			ArticulatedPlayerPose.BonePose.rot(-135f, -20f, 18f), ArticulatedPlayerPose.BonePose.flex(96f),
			idle.leftArmUpper(), idle.leftArmLower(),
			idle.rightLegUpper(), idle.rightLegLower(), idle.leftLegUpper(), idle.leftLegLower()
		);
		long t = 1_000_000_000L;
		Pose11 prev = fader.step(42, false, 1, idle, false, t);
		assertEquals(idle, prev);

		// Abrupt 135-deg state flip at 144 Hz must crossfade smoothly with zero single-frame spike > 16 deg!
		long stepNs = 6_944_444L; // ~144 Hz
		float maxFrameStep = 0.0f;
		for (int i = 1; i <= 30; i++) {
			t += stepNs;
			Pose11 cur = fader.step(42, false, 2, overheadPose, false, t);
			assertPoseAnatomicallyValid(cur);
			maxFrameStep = Math.max(maxFrameStep, Pose11Crossfader.maxAngleDeltaDeg(prev, cur));
			prev = cur;
		}
		assertTrue(maxFrameStep < 16.0f, "Crossfader must eliminate 135 deg 1-frame snap, maxStep=" + maxFrameStep);
		assertTrue(Pose11Crossfader.maxAngleDeltaDeg(prev, overheadPose) < 0.5f, "Crossfader must converge cleanly to target");

		// Remote 5 Hz roll extrapolation must advance smoothly at 144 Hz without waiting for next packet!
		ArticulatedPlayerRenderer.clearClientState();
		PlayerBodyAnimSync rollSync = new PlayerBodyAnimSync(
			77, Sector0Messages.BODY_FLAG_ROLLING | Sector0Messages.BODY_FLAG_PRONE | Sector0Messages.BODY_FLAG_ROLL_PRONE,
			Sector0Messages.BODY_ACTION_NONE, 0, (byte) 127, (byte) 0, 12, 0
		);
		long rt = 2_000_000_000L;
		float prevRoll = ArticulatedPlayerRenderer.smoothRemoteRollProgress01(77, rollSync, rt);
		float maxRollStep = 0.0f;
		for (int i = 0; i < 28; i++) {
			rt += stepNs;
			float curRoll = ArticulatedPlayerRenderer.smoothRemoteRollProgress01(77, rollSync, rt);
			assertTrue(curRoll >= prevRoll - 1e-5f, "Remote roll progress must advance monotonically");
			maxRollStep = Math.max(maxRollStep, curRoll - prevRoll);
			prevRoll = curRoll;
		}
		assertTrue(prevRoll > 0.30f, "Remote roll must extrapolate smoothly over 0.19s between 5 Hz packets, got " + prevRoll);
		assertTrue(maxRollStep < 0.025f, "144 Hz remote roll step must stay < 0.025 (<9 deg/frame), got " + maxRollStep);

		// Exiting a prone 360-deg barrel roll must NOT snap-twist sideways on grass (canonicalizes rotZ cleanly!)
		Pose11 midBarrel = new Pose11(
			new ArticulatedPlayerPose.BonePose(0f, -0.56f, 0f, 88f, 0f, 352f),
			idle.torso(), idle.head(),
			idle.rightArmUpper(), idle.rightArmLower(), idle.leftArmUpper(), idle.leftArmLower(),
			idle.rightLegUpper(), idle.rightLegLower(), idle.leftLegUpper(), idle.leftLegLower(),
			true
		);
		Pose11 proneRest = new Pose11(
			new ArticulatedPlayerPose.BonePose(0f, -0.56f, 0f, 87.2f, 0f, 0f),
			idle.torso(), idle.head(),
			idle.rightArmUpper(), idle.rightArmLower(), idle.leftArmUpper(), idle.leftArmLower(),
			idle.rightLegUpper(), idle.rightLegLower(), idle.leftLegUpper(), idle.leftLegLower(),
			false
		);
		long bt = 3_000_000_000L;
		fader.step(99, false, 10, midBarrel, true, bt);
		Pose11 exitStep = fader.step(99, false, 11, proneRest, false, bt + stepNs * 4);
		assertFalse(exitStep.proneBarrelRoll(), "Completed barrel roll residual <=25 deg must clear barrel flag cleanly");
		assertTrue(Math.abs(exitStep.pelvis().rotZDeg()) < 2.0f, "Prone roll exit must not twist player sideways, rotZ=" + exitStep.pelvis().rotZDeg());
	}

	@Test
	void thirdPersonAdsButtstockSeatsInShoulderPocketAndSprintStockClearsHeadAndTorso() {
		float invU = com.sector0.client.weapon.WeaponWorldRenderer.weapon3pScale("awm_338") / 32.0f;
		float shoulderX = (4.0f + 4.0f * 0.5f) / 16.0f;
		float torsoH = 12.0f / 16.0f;
		Vector3f awmGrip = new Vector3f(0.0f, -1.35f * invU, 1.45f * invU);
		Vector3f awmStockTop = new Vector3f(0.0f, 3.42f * invU, 15.6f * invU);
		Vector3f awmStockMid = new Vector3f(0.0f, 1.80f * invU, 15.6f * invU);

		// 1) 3P ADS across pitches (-25, 0, +25): buttstock top must sit strictly BELOW shoulder top (never hoisted on top!)
		for (float pitch : new float[] {-25.0f, 0.0f, 25.0f}) {
			PoseInput adsIn = new PoseInput(
				0f, 0f, 0f, pitch, 1.0f, true, true, false, true,
				false, false, false, false, false, false, false, false, false, 0,
				0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
			);
			ArticulatedSkeleton11 skel = ArticulatedPlayerRenderer.computeSkeletonMatrices(ArticulatedPlayerPose.solve(adsIn), false);
			Vector3f rShoulder = skel.torsoM().transformPosition(shoulderX, torsoH - 2.0f / 16.0f, 0.0f, new Vector3f());
			Vector3f shoulderTop = skel.torsoM().transformPosition(4.5f / 16.0f, torsoH, 0.0f, new Vector3f());
			Vector3f shoulderBack = skel.torsoM().transformPosition(4.5f / 16.0f, torsoH - 2.0f / 16.0f, 2.0f / 16.0f, new Vector3f());
			Vector3f headOrigin = skel.headM().transformPosition(0.0f, 0.28f, 0.0f, new Vector3f());
			var pl = com.sector0.client.weapon.WeaponWorldRenderer.solveThirdPersonRiflePlacement(
				rShoulder, headOrigin, adsIn, awmGrip, 0.0f, false, skel.torsoM(), false
			);
			Vector3f topWorld = pl.weaponRot().transform(new Vector3f(awmStockTop)).add(pl.weaponOrigin());
			Vector3f midWorld = pl.weaponRot().transform(new Vector3f(awmStockMid)).add(pl.weaponOrigin());
			assertTrue(topWorld.y < shoulderTop.y + 0.005f,
				"3P ADS buttstock top must seat AGAINST shoulder pocket (below shoulder top " + shoulderTop.y + "), got " + topWorld.y + " at pitch=" + pitch);
			assertTrue(midWorld.z < shoulderBack.z + 0.005f,
				"3P ADS buttstock must not poke out the back of the shoulder (" + shoulderBack.z + "), got " + midWorld.z + " at pitch=" + pitch);
		}

		// 2) 3P Sprint & TacSprint across full stride sway: entire MCSP stock (grip -> +15.6u) must NEVER clip head or torso!
		for (boolean tac : new boolean[] {false, true}) {
			for (float walkPos : new float[] {0.0f, 1.5f, 3.1f, 4.7f}) {
				PoseInput spIn = new PoseInput(
					walkPos, 1.0f, 0f, 0f, 1.0f, true, true, false, false,
					!tac, tac, false, false, false, false, false, false, false, 0,
					0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f
				);
				ArticulatedSkeleton11 skel = ArticulatedPlayerRenderer.computeSkeletonMatrices(ArticulatedPlayerPose.solve(spIn), false);
				Vector3f rShoulder = skel.torsoM().transformPosition(shoulderX, torsoH - 2.0f / 16.0f, 0.0f, new Vector3f());
				Vector3f headOrigin = skel.headM().transformPosition(0.0f, 0.28f, 0.0f, new Vector3f());
				var pl = com.sector0.client.weapon.WeaponWorldRenderer.solveThirdPersonRiflePlacement(
					rShoulder, headOrigin, spIn, awmGrip, 0.0f, false, skel.torsoM(), false
				);
				Matrix4f invHead = new Matrix4f(skel.headM()).invert();
				Matrix4f invTorso = new Matrix4f(skel.torsoM()).invert();
				for (int s = 0; s <= 10; s++) {
					float t = s / 10.0f;
					Vector3f localPt = new Vector3f(awmGrip).lerp(awmStockTop, t);
					Vector3f wPt = pl.weaponRot().transform(localPt).add(pl.weaponOrigin());
					Vector3f hLocal = invHead.transformPosition(new Vector3f(wPt));
					boolean hitHead = Math.abs(hLocal.x) < 0.24f && hLocal.y > 0.01f && hLocal.y < 0.49f && Math.abs(hLocal.z) < 0.24f;
					assertFalse(hitHead, "3P sprint buttstock must NEVER enter head (tac=" + tac + ", t=" + t + "): " + hLocal);
					Vector3f tLocal = invTorso.transformPosition(new Vector3f(wPt));
					boolean hitTorso = Math.abs(tLocal.x) < 0.23f && tLocal.y > 0.02f && tLocal.y < 0.73f && Math.abs(tLocal.z) < 0.11f;
					assertFalse(hitTorso, "3P sprint buttstock must NEVER enter torso (tac=" + tac + ", t=" + t + "): " + tLocal);
				}
			}
		}
	}

	private static VertexConsumer vertexRecorder(List<float[]> out) {
		return new VertexConsumer() {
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
				out.add(new float[] {x, y, z, u, v, nx, ny, nz});
			}
		};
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

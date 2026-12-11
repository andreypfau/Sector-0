package com.sector0.client.weapon;

import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.NpcPosture;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcBatch;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcEntry;
import com.sector0.client.render.ArticulatedPlayerPose;
import com.sector0.client.render.ArticulatedPlayerPose.Pose11;
import com.sector0.client.render.ArticulatedPlayerPose.PoseInput;
import com.sector0.client.render.ArticulatedPlayerRenderer;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import com.sector0.client.vfx.MuzzleBlastPool;
import com.sector0.client.vfx.RagdollNpcManager;
import com.sector0.client.vfx.RagdollNpcManager.SoldierLimb;
import com.sector0.client.vfx.RagdollNpcManager.TrackedNpc;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.model.GeoModelLoader;
import java.nio.file.Path;
import java.util.List;
import java.util.OptionalDouble;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

class CombatPolishRegressionTest {
	private static final SolidBlockQuery FLAT_FLOOR_Y0 = new SolidBlockQuery() {
		@Override
		public boolean isSolid(int bx, int by, int bz) {
			return by < 0;
		}

		@Override
		public OptionalDouble surfaceHeightBelow(double x, double startY, double z, double maxDrop) {
			return OptionalDouble.of(0.0);
		}
	};

	@Test
	void scopeCullCoversMountAndAk12BrakeWhilePreservingOcularRimAndNearPlaneClearance() {
		assertTrue(WeaponWorldRenderer.SCOPE_INTERIOR_CULL_MIN_ADS >= 0.85f,
			"scope interior culling must wait until ocular rim aligns with eye to prevent mid-ADS see-through");
		assertTrue(WeaponWorldRenderer.isScopeCullableBone("mount"), "1P78/ACOG mount must be cullable in full ADS");
		assertTrue(WeaponWorldRenderer.isScopeCullableBone("brake_body"), "AK-12 brake body must not block 1P78 lens");
		assertTrue(WeaponWorldRenderer.isScopeCullableBone("side_baffles"));
		assertTrue(WeaponWorldRenderer.isScopeCullableBone("crown_teeth"));
		assertTrue(WeaponWorldRenderer.isScopeCullableBone("irons_front"));
		assertFalse(WeaponWorldRenderer.isScopeCullableBone("ocular_rim"), "ocular_rim must always remain solid");
		assertFalse(WeaponWorldRenderer.isScopeCullableBone("fiber_tube_red"));

		float eyeLocalZM = 0.12f;
		float clamped = WeaponWorldRenderer.clampAdsViewPosZForNearPlane(-0.15f, eyeLocalZM, 1.0f);
		assertTrue(clamped + eyeLocalZM <= -WeaponWorldRenderer.MIN_ADS_OCULAR_NEAR_CLEARANCE_M + 1e-5f,
			"ocular rear Z must stay strictly outside 0.05 m near plane, got " + (clamped + eyeLocalZM));
	}

	@Test
	void sniperScopeStepCollarsSealGapWithoutBlockingInnerBore() throws Exception {
		Path root = Path.of("").toAbsolutePath().resolve("../assets/weapons/attachments").normalize();
		for (String[] spec : new String[][] {
			{"optic_pm2_8x/optic_pm2_8x.geo.json", "-3.60", "1.75", "0.60"},
			{"optic_pso1_4x/optic_pso1_4x.geo.json", "-4.60", "1.65", "0.54"}
		}) {
			GeoModel geo = GeoModelLoader.parse(java.nio.file.Files.readString(root.resolve(spec[0])));
			GeoBone body = geo.findBone("scope_body").orElseThrow();
			assertTrue(body.quads().size() >= 15 * 6,
				spec[0] + " scope_body should include the 4 transition collar slabs sealing front bell to middle tube");
		}
	}

	@Test
	void pistolScaleIsReducedAndArmsExtendInPistolStance() {
		assertTrue(WeaponWorldRenderer.weapon1pScale(WeaponAssetRegistry.ID_GLOCK17) <= 1.20f);
		assertTrue(WeaponWorldRenderer.weapon3pScale(WeaponAssetRegistry.ID_GLOCK17) <= 1.45f);
		PoseInput hipIn = new PoseInput(
			0f, 0f, 0f, 0f, 0f,
			true, false, false, false, false, false, false, false, false, false, false, false, false,
			0, 0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f, true
		);
		Pose11 hip = ArticulatedPlayerPose.solve(hipIn);
		assertTrue(hip.rightArmLower().rotXDeg() <= 24.0f && hip.leftArmLower().rotXDeg() <= 24.0f,
			"3P pistol hip stance should hold arms visibly extended");
		PoseInput adsIn = new PoseInput(
			0f, 0f, 0f, 0f, 0f,
			true, false, false, true, false, false, false, false, false, false, false, false, false,
			0, 0, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f, 0f, true
		);
		Pose11 ads = ArticulatedPlayerPose.solve(adsIn);
		assertTrue(ads.rightArmLower().rotXDeg() <= 12.0f && ads.leftArmLower().rotXDeg() <= 12.0f,
			"3P pistol ADS stance should hold arms nearly straight");
	}

	@Test
	void unarmoredHitsTriggerSmoothFlinchWhileArmorHitsDoNot() {
		ClientWorldState world = new ClientWorldState();
		MuzzleBlastPool vfx = new MuzzleBlastPool();
		RagdollNpcManager mgr = new RagdollNpcManager();
		world.apply(new RagdollNpcBatch(List.of(
			new RagdollNpcEntry(101, new double[] {0.0, 0.0, 0.0}, new float[3], 0.0f, NpcPosture.STANDING, 0f, 0f, 0, new float[3], 0)
		)), 1000L);
		mgr.tick(0.05f, world, FLAT_FLOOR_Y0, vfx);
		TrackedNpc npc = mgr.npc(101).orElseThrow();
		assertFalse(npc.isFlinching());

		// Armored hit suppresses flinch completely
		mgr.recordArmorImpactNear(0.0, 1.15, 0.0, 2000L);
		mgr.recordFleshBulletImpact(0.0, 1.15, 0.12, 0f, 0f, 1f, null, (id, limb, ly, lz) -> false, 2020L);
		assertFalse(npc.isFlinching(), "NPC hit within armor suppression window must not flinch");

		// Unarmored hit triggers smooth flinch that relaxes cleanly back to zero
		mgr.recordFleshBulletImpact(0.0, 1.15, 0.12, 0f, 0f, 1f, null, (id, limb, ly, lz) -> false, 2300L);
		assertTrue(npc.isFlinching(), "unarmored NPC flesh hit must trigger flinch");
		mgr.tick(0.05f, world, FLAT_FLOOR_Y0, vfx);
		assertTrue(npc.flinchEnvelope01() > 0.5f, "flinch envelope should peak quickly around ~50-60 ms");
		for (int i = 0; i < 10; i++) {
			mgr.tick(0.05f, world, FLAT_FLOOR_Y0, vfx);
		}
		assertFalse(npc.isFlinching(), "flinch must finish cleanly within 0.5 s");

		// Player flinch: bare flesh deflects Pose11, armor impact cancels/blocks it
		ArticulatedPlayerRenderer.clearPlayerHitFlinchForTests();
		Pose11 rest = ArticulatedPlayerPose.solve(null);
		ArticulatedPlayerRenderer.recordPlayerUnarmoredFleshHit(77, BodyZone.THORAX, 0.4f, -0.9f, 5000L);
		Pose11 flinched = ArticulatedPlayerRenderer.applyPlayerHitFlinch(77, rest, 5060L, false);
		assertTrue(Math.abs(flinched.torso().rotXDeg() - rest.torso().rotXDeg()) > 8.0f,
			"unarmored player flesh hit must visibly deflect torso pose");

		ArticulatedPlayerRenderer.recordPlayerArmorImpact(77, 5050L);
		Pose11 suppressed = ArticulatedPlayerRenderer.applyPlayerHitFlinch(77, rest, 5065L, false);
		assertEquals(rest.torso().rotXDeg(), suppressed.torso().rotXDeg(), 1e-4f,
			"armored vest/helmet impact must suppress body flinch completely");
	}

	@Test
	void headshotKillCollapsesSmoothlyFromStandingHeightWithoutFloorTeleport() {
		ClientWorldState world = new ClientWorldState();
		MuzzleBlastPool vfx = new MuzzleBlastPool();
		RagdollNpcManager mgr = new RagdollNpcManager();

		// 1) Stand NPC upright first
		world.apply(new RagdollNpcBatch(List.of(
			new RagdollNpcEntry(202, new double[] {0.0, 0.0, 0.0}, new float[3], 0.0f, NpcPosture.STANDING, 0f, 0f, 0, new float[3], 0)
		)), 1000L);
		mgr.tick(0.05f, world, FLAT_FLOOR_Y0, vfx);
		TrackedNpc npc = mgr.npc(202).orElseThrow();
		double standTorsoY = npc.limb(SoldierLimb.TORSO).y();
		assertTrue(standTorsoY > 0.95, "standing torso should start around ~1.07 m, got " + standTorsoY);

		// 2) Headshot -> DEAD_TORN_OPEN with BIT_HEAD (horizontal bullet impulse)
		world.apply(new RagdollNpcBatch(List.of(
			new RagdollNpcEntry(
				202, new double[] {0.0, 0.0, 0.0}, new float[3], 0.0f,
				NpcPosture.DEAD_TORN_OPEN, 0.0f, 1.0f, RagdollNpcManager.BIT_HEAD,
				new float[] {0.0f, 0.2f, -3.2f}, 1
			)
		)), 1050L);
		mgr.tick(0.05f, world, FLAT_FLOOR_Y0, vfx);
		double frame1TorsoY = npc.limb(SoldierLimb.TORSO).y();
		assertFalse(npc.limb(SoldierLimb.HEAD).visible(), "headshot must hide head");
		assertTrue(frame1TorsoY > 0.75,
			"headless body must collapse smoothly from standing height rather than teleporting to floor (got " + frame1TorsoY + ")");

		// 3) Advance 1.4 s under gravity -> body smoothly crumples down to the floor
		for (int i = 0; i < 28; i++) {
			mgr.tick(0.05f, world, FLAT_FLOOR_Y0, vfx);
		}
		double settledTorsoY = npc.limb(SoldierLimb.TORSO).y();
		assertTrue(settledTorsoY < 0.45,
			"headless body must finish collapsing onto the floor under gravity (got " + settledTorsoY + ")");
	}

	@Test
	void strategicMapSteepensOverheadPitchAndExpandsStreamRadiusOnZoomOut() {
		assertEquals(
			com.sector0.client.map.ArtilleryStrategicCamera.STRATEGIC_PITCH_DEG,
			com.sector0.client.map.ArtilleryStrategicCamera.resolveStrategicPitchDeg(64.0),
			1e-4f
		);
		float highPitch = com.sector0.client.map.ArtilleryStrategicCamera.resolveStrategicPitchDeg(420.0);
		assertTrue(highPitch >= 84.0f && highPitch <= 86.0f,
			"high zoom-out altitude should steepen overhead to keep chunk footprint compact, got " + highPitch);

		int lowRadius = com.sector0.client.map.ArtilleryStrategicCamera.computeRequiredStreamRadiusChunks(64.0, 58.0f, 16.0 / 9.0);
		int highRadius = com.sector0.client.map.ArtilleryStrategicCamera.computeRequiredStreamRadiusChunks(420.0, highPitch, 16.0 / 9.0);
		assertTrue(lowRadius <= 16, "default 64 m altitude should fit within 16 chunks, got " + lowRadius);
		assertTrue(highRadius >= 30 && highRadius <= 40,
			"420 m overhead altitude should request 30..40 chunks to cover all screen corners, got " + highRadius);
	}

	@Test
	void firstPersonCombatRollHidesBodyThroughoutRollAndUnwindCooldown() {
		assertTrue(ArticulatedPlayerRenderer.shouldSuppressFirstPersonBodyDuringRoll(true, 1_000_000_000L, 0L));
		assertTrue(ArticulatedPlayerRenderer.shouldSuppressFirstPersonBodyDuringRoll(false, 1_100_000_000L, 1_000_000_000L),
			"1P body must stay hidden during 180 ms crossfader unwind right after roll ends");
		assertFalse(ArticulatedPlayerRenderer.shouldSuppressFirstPersonBodyDuringRoll(false, 1_250_000_000L, 1_000_000_000L),
			"1P body must return cleanly after unwind cooldown elapses");
	}

	@Test
	void surfaceBloodSplatPixelsAreQuantizedIntoCrispPixelBlocks() {
		int size = 64;
		int[] pixels = com.sector0.client.vfx.DecalTextureAtlas.generateBloodSplatPixels(size);
		assertEquals(size * size, pixels.length);
		int opaqueCount = 0;
		for (int py = 0; py < size; py += 4) {
			for (int px = 0; px < size; px += 4) {
				int ref = pixels[py * size + px];
				if ((ref >>> 24) > 0) {
					opaqueCount++;
				}
				for (int dy = 0; dy < 4; dy++) {
					for (int dx = 0; dx < 4; dx++) {
						assertEquals(ref, pixels[(py + dy) * size + (px + dx)],
							"blood splat must use crisp 4x4 quantized Minecraft pixels without blurry per-texel gradients");
					}
				}
			}
		}
		assertTrue(opaqueCount >= 40 && opaqueCount <= 220,
			"pixelated blood splat should cover a realistic splatter footprint, got " + opaqueCount + " cells");
	}

	@Test
	void backslashCleanRecordingHudToggleFlipsCleanly() {
		com.sector0.client.hud.Sector0HudRenderer.setRecordingHudHidden(false);
		assertFalse(com.sector0.client.hud.Sector0HudRenderer.isRecordingHudHidden());
		assertTrue(com.sector0.client.hud.Sector0HudRenderer.toggleRecordingHudHidden());
		assertTrue(com.sector0.client.hud.Sector0HudRenderer.isRecordingHudHidden());
		assertFalse(com.sector0.client.hud.Sector0HudRenderer.toggleRecordingHudHidden());
		assertFalse(com.sector0.client.hud.Sector0HudRenderer.isRecordingHudHidden());
	}

	@Test
	void armedMilitaryNpcCollectsSkinLimbsHeldWeaponAndCrouchAimPose() {
		RagdollNpcManager mgr = new RagdollNpcManager();
		ClientWorldState world = new ClientWorldState();
		MuzzleBlastPool vfx = new MuzzleBlastPool();

		// Standing armed baseline
		world.apply(new RagdollNpcBatch(List.of(
			new RagdollNpcEntry(
				77, new double[] {0.0, 0.0, 0.0}, new float[] {0f, 0f, 0f},
				0.0f, NpcPosture.STANDING, 0.0f, 0.0f, 0, new float[] {0f, 0f, 0f}, 0,
				com.sector0.client.protocol.Sector0Messages.NPC_HELMET_VISUAL_6B47,
				com.sector0.client.protocol.Sector0Messages.NPC_VEST_VISUAL_6B45,
				com.sector0.client.protocol.Sector0Messages.NPC_WEAPON_VISUAL_AK12,
				0
			)
		)), 1000L);
		mgr.tick(0.05f, world, FLAT_FLOOR_Y0, vfx);
		double standHeadY = mgr.npc(77).orElseThrow().limb(SoldierLimb.HEAD).y();

		// Switch to crouching + aiming + firing with AK-12
		world.apply(new RagdollNpcBatch(List.of(
			new RagdollNpcEntry(
				77, new double[] {0.0, 0.0, 0.0}, new float[] {0f, 0f, 0f},
				0.0f, NpcPosture.STANDING, 0.0f, 0.0f, 0, new float[] {0f, 0f, 0f}, 0,
				com.sector0.client.protocol.Sector0Messages.NPC_HELMET_VISUAL_6B47,
				com.sector0.client.protocol.Sector0Messages.NPC_VEST_VISUAL_6B45,
				com.sector0.client.protocol.Sector0Messages.NPC_WEAPON_VISUAL_AK12,
				com.sector0.client.protocol.Sector0Messages.NPC_AI_FLAG_CROUCHING
					| com.sector0.client.protocol.Sector0Messages.NPC_AI_FLAG_AIMING
					| com.sector0.client.protocol.Sector0Messages.NPC_AI_FLAG_FIRING
			)
		)), 1100L);
		for (int i = 0; i < 12; i++) {
			mgr.tick(0.05f, world, FLAT_FLOOR_Y0, vfx);
		}
		double crouchHeadY = mgr.npc(77).orElseThrow().limb(SoldierLimb.HEAD).y();
		assertTrue(crouchHeadY < standHeadY - 0.18,
			"crouching AI flag must visibly lower soldier stance (stand=" + standHeadY + ", crouch=" + crouchHeadY + ")");

		List<RagdollNpcManager.NpcSkinLimb> skinLimbs = new java.util.ArrayList<>();
		mgr.collectNpcSkinLimbs(1.0f, skinLimbs, null);
		assertEquals(6, skinLimbs.size(), "intact soldier must emit all 6 military-skinned limbs");

		List<RagdollNpcManager.NpcWeaponAttachment> weapons = new java.util.ArrayList<>();
		mgr.collectNpcWeaponAttachments(1.0f, weapons, null);
		assertEquals(1, weapons.size(), "armed living NPC must emit its 3D held firearm attachment");
		assertEquals(com.sector0.client.protocol.Sector0Messages.NPC_WEAPON_VISUAL_AK12, weapons.get(0).weaponVisualId());
		assertTrue(weapons.get(0).aiming() && weapons.get(0).firing());
	}

	@Test
	void scopeDoesNotCullReceiverAndNearPlaneGuardPreventsClippedRifle() {
		assertFalse(WeaponWorldRenderer.isScopeCullableBone("top_cover"),
			"receiver top_cover must stay solid during magnified ADS");
		assertFalse(WeaponWorldRenderer.isScopeCullableBone("receiver"),
			"rifle receiver must stay solid during magnified ADS");
		assertTrue(WeaponWorldRenderer.isScopeCullableBone("scope_body"));
		assertEquals(0.0f, WeaponWorldRenderer.computeNearPlaneSafePosZDelta(-0.20f, 0.115f), 1e-5f);
		float push = WeaponWorldRenderer.computeNearPlaneSafePosZDelta(-0.04f, 0.115f);
		assertEquals(-0.075f, push, 1e-5f,
			"rear scope/receiver approaching 0.05 m near plane must be pushed forward out of clip");
	}

	@Test
	void proneCombatRollUnlocksFireEarlyWithoutPhantomCrawlLockout() {
		WeaponProceduralPhysics phys = new WeaponProceduralPhysics();
		for (int i = 0; i < 20; i++) {
			phys.step(0.05f, false, false, WeaponSpecLoader.PlayerStance.PRONE, false, 0.0f, false, false);
		}
		assertTrue(phys.tryStartCombatRoll(true, 1.0f, 0.0f, 1.0f, 0.0f));
		// Step 0.25 s with high 4.5 m/s lateral roll speed: prone roll unlocks firing early & never triggers crawl!
		for (int i = 0; i < 5; i++) {
			phys.stepMovementKinematics(0.05f, false, false, 4.5f, 0.0f, 0.0f, true);
			phys.step(0.05f, false, false, WeaponSpecLoader.PlayerStance.PRONE, false, 4.5f, false, false);
		}
		assertTrue(phys.isRolling(), "roll should still be active at 0.25 s");
		assertFalse(phys.isCrawling(), "prone roll velocity must NOT trigger phantom crawl");
		assertTrue(phys.canFireFromStance(), "prone roll must allow firing early (~0.22 s)");

		// Finish roll and verify residual slide does NOT re-trigger crawl lockout
		for (int i = 0; i < 10; i++) {
			phys.stepMovementKinematics(0.05f, false, false, 0.5f, 0.0f, 0.0f, true);
			phys.step(0.05f, false, false, WeaponSpecLoader.PlayerStance.PRONE, false, 0.5f, false, false);
		}
		assertFalse(phys.isRolling());
		assertFalse(phys.isCrawling());
		assertTrue(phys.canFireFromStance());
	}

	@Test
	void localVocalChannelLockoutPreventsOverlappingVoices() {
		long t0 = 10_000L;
		com.sector0.client.audio.MedicalAudioController.markLocalVocalPlayed(t0, 2400L);
		assertTrue(com.sector0.client.audio.MedicalAudioController.isLocalVocalBusy(t0 + 1000L));
		assertFalse(com.sector0.client.audio.MedicalAudioController.isLocalVocalBusy(t0 + 2500L));
	}

	@Test
	void syringeInjectionAimsFromRightHandIntoOppositeLeftForearm() {
		var ctx = new com.sector0.client.render.HeldItemPoseLibrary.Context(
			com.sector0.client.medical.MedicalAssetRegistry.ID_MORPHINE_SYRINGE,
			"",
			true,
			0, 0.0f,
			com.sector0.client.medical.MedicalClientState.ANIM_SELF_INJECT,
			com.sector0.client.medical.MedicalAssetRegistry.ID_MORPHINE_SYRINGE,
			false, false, false, false,
			0.0f, 0.0f, 0.0f, 0.0f, 0.5f,
			false, false, false,
			0.0f,
			com.sector0.client.render.HeldItemPoseLibrary.MED_PHASE_CONSUMING,
			0.55f,
			0.0f, false
		);
		var overlay = com.sector0.client.render.HeldItemPoseLibrary.solve(ctx);
		assertNotNull(overlay);
		var zero = com.sector0.client.render.ArticulatedPlayerPose.BonePose.ZERO;
		var pose11 = com.sector0.client.render.HeldItemPoseLibrary.applyOverlay(
			new com.sector0.client.render.ArticulatedPlayerPose.Pose11(
				zero, zero, zero, zero, zero, zero, zero, zero, zero, zero, zero
			),
			overlay
		);
		var skel = com.sector0.client.render.ArticulatedPlayerRenderer.computeSkeletonMatrices(pose11, false);
		org.joml.Vector3f rWrist = skel.rightWristPos();
		org.joml.Vector3f rElbow = skel.rArmLM().transformPosition(0.0f, 0.0f, 0.0f, new org.joml.Vector3f());
		org.joml.Vector3f lElbow = skel.lArmLM().transformPosition(0.0f, 0.0f, 0.0f, new org.joml.Vector3f());
		org.joml.Vector3f lWrist = skel.leftWristPos();
		org.joml.Vector3f lMidFore = skel.lArmLM().transformPosition(0.0f, -0.145f, 0.032f, new org.joml.Vector3f());
		float dist = rWrist.distance(lMidFore);
		float distTargetToLeftPalm = lMidFore.distance(lWrist);
		org.joml.Vector3f aimDir = new org.joml.Vector3f(lMidFore).sub(rWrist).normalize();
		org.joml.Vector3f toOwnElbow = new org.joml.Vector3f(rElbow).sub(rWrist).normalize();
		assertTrue(Math.abs(lWrist.y - lElbow.y) < 0.08f,
			"left forearm must stay horizontal across lower chest, NEVER stretched upward (lElbow=" + lElbow + ", lWrist=" + lWrist + ")");
		assertTrue(rWrist.x > 0.04f, "right hand holding syringe must stay on right side (rWrist=" + rWrist + ")");
		assertTrue(lMidFore.x < rWrist.x - 0.12f,
			"left target forearm must lie clearly to the left of right hand (rWrist=" + rWrist + ", lMidFore=" + lMidFore + ")");
		assertTrue(rWrist.y > lMidFore.y + 0.04f,
			"right hand should sit above left mid-forearm so needle plunges downward into forearm (rWrist=" + rWrist + ", lMidFore=" + lMidFore + ")");
		assertTrue(dist >= 0.14f, "syringe needs clear span between right palm and left forearm (dist=" + dist + ")");
		assertTrue(distTargetToLeftPalm >= 0.16f,
			"injection target must stay far away from opposite palm (dist=" + distTargetToLeftPalm + ")");
		assertTrue(aimDir.dot(toOwnElbow) < 0.25f,
			"needle must point into opposite forearm, never back along holding right arm (dot=" + aimDir.dot(toOwnElbow) + ")");
	}

	@Test
	void firstPersonBodyOriginYClampPreventsSlabTorsoClip() {
		// Flat ground standing (eye 1.62 above feet, neck 1.50 above feet): untouched
		assertEquals(64.0, com.sector0.client.render.ArticulatedPlayerRenderer.clampFirstPersonBodyOriginY(64.0, 65.62, 1.50f, false), 1e-4);
		// Stepping onto a +0.5 m slab while camera eye lags at 65.72: body clamps so collar/vest stay >= 0.12 m below eye!
		double clamped = com.sector0.client.render.ArticulatedPlayerRenderer.clampFirstPersonBodyOriginY(64.5, 65.72, 1.50f, false);
		assertTrue(clamped + 1.50 <= 65.72 - 0.119, "1P neck/vest must never rise into camera on slabs/stairs (clamped=" + clamped + ")");
	}

	@Test
	void indoorOutdoorSkyExposureSmoothsGraduallyWithoutSnap() {
		var atm = new com.sector0.client.render.Sector0AtmosphereState();
		atm.reset();
		// Settle indoors (skyExposure=0.0)
		for (int i = 0; i < 120; i++) {
			atm.stepEnvironment(0.05f, 0.5f, 3.6f, 0.5f, 0.7f, 0.9f, 0.9f, 0.5f, 0.2f, 0.0f, 0.0f, 0.0f, false, false, 0, 0.0f, 64.0f, 63.0f, 64.0f);
		}
		assertTrue(atm.skyExposure01() < 0.05f);
		// Step outdoors (rawSkyExposure=1.0) for 2 frames (0.1 s): must NOT snap past 0.25!
		atm.stepEnvironment(0.05f, 0.5f, 3.6f, 0.5f, 0.7f, 0.9f, 0.9f, 0.5f, 0.2f, 0.0f, 0.0f, 0.0f, false, false, 0, 1.0f, 64.0f, 63.0f, 64.0f);
		atm.stepEnvironment(0.05f, 0.5f, 3.6f, 0.5f, 0.7f, 0.9f, 0.9f, 0.5f, 0.2f, 0.0f, 0.0f, 0.0f, false, false, 0, 1.0f, 64.0f, 63.0f, 64.0f);
		assertTrue(atm.skyExposure01() > 0.05f && atm.skyExposure01() < 0.25f,
			"indoor->outdoor exposure must transition gradually (after 0.1s=" + atm.skyExposure01() + ")");
		// After ~2.0 s outdoors it converges smoothly above 0.90
		for (int i = 0; i < 40; i++) {
			atm.stepEnvironment(0.05f, 0.5f, 3.6f, 0.5f, 0.7f, 0.9f, 0.9f, 0.5f, 0.2f, 0.0f, 0.0f, 0.0f, false, false, 0, 1.0f, 64.0f, 63.0f, 64.0f);
		}
		assertTrue(atm.skyExposure01() > 0.90f);
	}

	@Test
	void thirdPersonReloadPoseTracksMagPouchAndBoltWithoutClipping() {
		org.joml.Vector3f hg = new org.joml.Vector3f(-0.08f, 1.25f, -0.58f);
		org.joml.Vector3f mag = new org.joml.Vector3f(-0.04f, 1.12f, -0.40f);
		org.joml.Vector3f pouch = new org.joml.Vector3f(-0.24f, 0.90f, -0.22f);
		org.joml.Vector3f bolt = new org.joml.Vector3f(-0.08f, 1.24f, -0.36f);
		org.joml.Vector3f down = new org.joml.Vector3f(0.0f, -1.0f, 0.0f);
		org.joml.Vector3f back = new org.joml.Vector3f(0.0f, 0.0f, 1.0f);

		var atStart = WeaponWorldRenderer.computeThirdPersonReloadPose(0.0f, true, hg, mag, pouch, bolt, down, back);
		assertEquals(0.0f, atStart.supportWristTargetEnt().distance(hg), 1e-4f);
		assertFalse(atStart.magHidden());

		var atPouch = WeaponWorldRenderer.computeThirdPersonReloadPose(0.42f, true, hg, mag, pouch, bolt, down, back);
		assertEquals(0.0f, atPouch.supportWristTargetEnt().distance(pouch), 1e-4f,
			"support hand must reach cleanly outside left waist pouch during mag swap");
		assertTrue(atPouch.magHidden(), "magazine should briefly swap at waist pouch");

		var atRack = WeaponWorldRenderer.computeThirdPersonReloadPose(0.80f, true, hg, mag, pouch, bolt, down, back);
		assertTrue(atRack.boltTravel01() > 0.5f, "dry reload must visibly reciprocate bolt carrier");
		assertFalse(atRack.magHidden());

		var atEnd = WeaponWorldRenderer.computeThirdPersonReloadPose(1.0f, true, hg, mag, pouch, bolt, down, back);
		assertEquals(0.0f, atEnd.supportWristTargetEnt().distance(hg), 1e-4f);
	}

	@Test
	void livingStandingNpcExportsArticulatedPlayerSnapshotAndSkipsLegacyBoxes() {
		RagdollNpcManager mgr = new RagdollNpcManager();
		ClientWorldState world = new ClientWorldState();
		MuzzleBlastPool vfx = new MuzzleBlastPool();
		world.apply(new RagdollNpcBatch(List.of(
			new RagdollNpcEntry(
				88, new double[] {2.0, 0.0, 3.0}, new float[] {0f, 0f, 2.5f},
				0.0f, NpcPosture.STANDING, 0.0f, 0.0f, 0, new float[] {0f, 0f, 0f}, 0,
				com.sector0.client.protocol.Sector0Messages.NPC_HELMET_VISUAL_6B47,
				com.sector0.client.protocol.Sector0Messages.NPC_VEST_VISUAL_6B45,
				com.sector0.client.protocol.Sector0Messages.NPC_WEAPON_VISUAL_M4A1,
				com.sector0.client.protocol.Sector0Messages.NPC_AI_FLAG_RELOADING
					| com.sector0.client.protocol.Sector0Messages.NPC_AI_FLAG_CROUCHING
					| com.sector0.client.protocol.Sector0Messages.NPC_AI_FLAG_LIMPING
			)
		)), 2000L);
		mgr.tick(0.05f, world, FLAT_FLOOR_Y0, vfx);

		List<RagdollNpcManager.LivingArticulatedNpc> living = new java.util.ArrayList<>();
		mgr.collectLivingArticulatedNpcs(1.0f, living, null);
		assertEquals(1, living.size());
		assertTrue(living.get(0).reloading() && living.get(0).crouching() && living.get(0).limping());
		assertEquals(com.sector0.client.protocol.Sector0Messages.NPC_WEAPON_VISUAL_M4A1, living.get(0).weaponVisualId());

		List<RagdollNpcManager.NpcSkinLimb> legacyLimbs = new java.util.ArrayList<>();
		mgr.collectNpcSkinLimbs(1.0f, legacyLimbs, null, true);
		assertEquals(0, legacyLimbs.size(), "standing living NPCs must skip legacy rigid 6-limb boxes");
	}

	@Test
	void darkIndoorRoomAtNoonTriggersFullFlashlightBlindingWhileOutdoorsStaysDim() {
		// Dark indoor room at bright noon (skyLight=0, blockLight=0, celestialNight=0.0):
		float darkRoomAmb = FlashlightGlareSolver.computeLocalEyeAmbient01(0, 0, 0.0f);
		float outdoorNoonAmb = FlashlightGlareSolver.computeLocalEyeAmbient01(15, 0, 0.0f);
		float litRoomAmb = FlashlightGlareSolver.computeLocalEyeAmbient01(0, 15, 0.0f);

		assertEquals(0.0f, darkRoomAmb, 1e-4f);
		assertEquals(1.0f, outdoorNoonAmb, 1e-4f);
		assertTrue(litRoomAmb >= 0.70f);

		float glareDarkRoom = FlashlightGlareSolver.evaluate(1.0f, 1.0f, 7.0f, darkRoomAmb, false, false, true);
		float glareOutdoorNoon = FlashlightGlareSolver.evaluate(1.0f, 1.0f, 7.0f, outdoorNoonAmb, false, false, true);
		assertTrue(glareDarkRoom >= 0.85f, "dark room at noon must strongly blind player, got " + glareDarkRoom);
		assertTrue(glareOutdoorNoon <= 0.18f, "bright outdoor noon must suppress flashlight glare, got " + glareOutdoorNoon);
	}

	@Test
	void grenadePinPullAnimationReachesHooksAndYanksCleanlyStandingAndProne() {
		// 1) Pin stays seated during reach [0..0.36], begins micro-tug at 0.45, pulls completely clear by 0.72.
		assertTrue(com.sector0.client.radio.EquipmentWorldRenderer.buildGrenadeHandMotions(0.25f).isEmpty(),
			"pin_ring must remain seated while off-hand reaches in");
		var atTug = com.sector0.client.radio.EquipmentWorldRenderer.buildGrenadeHandMotions(0.45f).get("pin_ring");
		var atFree = com.sector0.client.radio.EquipmentWorldRenderer.buildGrenadeHandMotions(0.72f).get("pin_ring");
		assertNotNull(atTug);
		assertNotNull(atFree);
		assertTrue(Math.abs(atFree.dx()) > Math.abs(atTug.dx()) * 4.0f,
			"pin_ring must slide sharply clear of fuze collar during pull-out");

		// 2) Verify actual 3D articulated skeleton wrist motion in BOTH standing and prone!
		var zero = com.sector0.client.render.ArticulatedPlayerPose.BonePose.ZERO;
		for (boolean prone : new boolean[] {false, true}) {
			var reachCtx = com.sector0.client.render.HeldItemPoseLibrary.Context.full(
				com.sector0.client.radio.EquipmentAssetRegistry.ID_F1_GRENADE, "", true,
				com.sector0.client.protocol.Sector0Messages.BODY_ACTION_GRENADE_PIN, 0.40f,
				0, null, 0, 0.0f, false,
				false, 0.40f, false, false,
				false, 0.0f, 0.0f, 0.0f, 0.0f, 0.5f,
				prone, false, false, 0.0f
			);
			var yankCtx = com.sector0.client.render.HeldItemPoseLibrary.Context.full(
				com.sector0.client.radio.EquipmentAssetRegistry.ID_F1_GRENADE, "", true,
				com.sector0.client.protocol.Sector0Messages.BODY_ACTION_GRENADE_PIN, 1.0f,
				0, null, 0, 0.0f, false,
				true, 1.0f, false, false,
				false, 0.0f, 0.0f, 0.0f, 0.0f, 0.9f,
				prone, false, false, 0.0f
			);
			var reachOv = com.sector0.client.render.HeldItemPoseLibrary.solve(reachCtx);
			var yankOv = com.sector0.client.render.HeldItemPoseLibrary.solve(yankCtx);
			assertNotNull(reachOv);
			assertNotNull(yankOv);

			var pelvis = prone
				? new com.sector0.client.render.ArticulatedPlayerPose.BonePose(0.0f, -0.58f, 0.0f, 84.0f, 0.0f, 0.0f)
				: zero;
			var torso = prone
				? com.sector0.client.render.ArticulatedPlayerPose.BonePose.rot(4.0f, 0.0f, 0.0f)
				: zero;
			Pose11 basePose = new Pose11(pelvis, torso, zero, zero, zero, zero, zero, zero, zero, zero, zero);
			Pose11 reachPose = com.sector0.client.render.HeldItemPoseLibrary.applyOverlay(basePose, reachOv);
			Pose11 yankPose = com.sector0.client.render.HeldItemPoseLibrary.applyOverlay(basePose, yankOv);
			var reachSkel = ArticulatedPlayerRenderer.computeSkeletonMatrices(reachPose, false);
			var yankSkel = ArticulatedPlayerRenderer.computeSkeletonMatrices(yankPose, false);

			float distAtReach = reachSkel.rightWristPos().distance(reachSkel.leftWristPos());
			float distAtYank = yankSkel.rightWristPos().distance(yankSkel.leftWristPos());
			assertTrue(distAtYank - distAtReach >= 0.22f,
				(prone ? "prone" : "standing") + " pin pull must separate hands cleanly: reachDist="
					+ distAtReach + " yankDist=" + distAtYank);
			assertTrue(distAtReach <= 0.36f,
				(prone ? "prone" : "standing") + " off-hand must reach close to grenade pin ring: reachDist=" + distAtReach);
		}
	}
}

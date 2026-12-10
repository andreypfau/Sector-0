package com.sector0.client.vfx;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertSame;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.renderpearl.api.pipeline.CompareOp;
import com.sector0.client.input.VehicleCollisionHelper.WorldObb;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleRigSolver;
import com.sector0.client.model.VehicleRigSolver.RigPose;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.ArmorPlateDef;
import com.sector0.client.model.VehicleSpec.EngineKind;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.model.VehicleSpec.ReticleStyle;
import com.sector0.client.model.VehicleSpec.ShellKind;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.model.VehicleSpecLoader;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.protocol.Sector0Messages.BlockDecalEntry;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.CorpseRagdoll;
import com.sector0.client.protocol.Sector0Messages.DecalKind;
import com.sector0.client.protocol.Sector0Messages.DismembermentKind;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.NpcPosture;
import com.sector0.client.protocol.Sector0Messages.ProjectileImpact;
import com.sector0.client.protocol.Sector0Messages.ProjectileSpawn;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcBatch;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcEntry;
import com.sector0.client.protocol.Sector0Messages.VehicleHitDecal;
import com.sector0.client.protocol.Sector0Messages.VehicleSpawn;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import com.sector0.client.vfx.HumanoidRagdollSolver.CorpseEntry;
import com.sector0.client.vfx.MuzzleBlastPool.SpriteKind;
import com.sector0.client.vfx.RagdollNpcManager.LocalDetailBox;
import com.sector0.client.vfx.RagdollNpcManager.RenderBox;
import com.sector0.client.vfx.RagdollNpcManager.SoldierLimb;
import com.sector0.client.vfx.RagdollNpcManager.TrackedNpc;
import com.sector0.client.vfx.Sector0VfxRenderer.CasingQuad;
import com.sector0.client.vfx.ShellCasingPool.ShellCasing;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import net.minecraft.client.renderer.oit.OitStage;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;

final class VfxPoolsTest {
	private static final SolidBlockQuery FLAT_FLOOR_Y_NEG60 = (x, y, z) -> y < -60;

	@Test
	void shellCasingPoolBouncesSettlesAndEnforces256Cap() {
		ShellCasingPool pool = new ShellCasingPool();
		assertEquals(256, ShellCasingPool.MAX_CASINGS);
		assertEquals(15.0f, ShellCasingPool.LIFETIME_S);

		for (int i = 0; i < 300; i++) {
			pool.spawn(i, -59.0, 0.0, 0.5f, 1.0f, 0.0f, 12.7f);
		}
		assertEquals(256, pool.active().size());
		assertEquals(44.0, pool.active().getFirst().x(), 1e-6);

		pool.clear();
		assertTrue(pool.active().isEmpty());

		pool.spawn(0.0, -58.5, 0.0, 2.5f, 2.0f, -0.5f, 12.7f);
		boolean observedUpwardAfterFall = false;
		boolean wasFalling = false;
		float elapsed = 0.0f;
		float dt = 0.05f;
		for (int step = 0; step < 80; step++) {
			pool.step(dt, FLAT_FLOOR_Y_NEG60);
			elapsed += dt;
			ShellCasing c = pool.active().getFirst();
			assertTrue(c.y() >= -60.0, "casing penetrated floor: y=" + c.y());
			if (c.vy() < -0.5f) {
				wasFalling = true;
			} else if (wasFalling && c.vy() > 0.1f) {
				observedUpwardAfterFall = true;
			}
		}
		assertTrue(observedUpwardAfterFall, "expected casing to bounce upward after hitting floor");
		assertFalse(pool.drainBounces().isEmpty(), "expected bounce events to be recorded on ground impact");
		assertTrue(pool.drainBounces().isEmpty(), "drainBounces must clear pending bounces");
		ShellCasing settled = pool.active().getFirst();
		assertTrue(settled.resting(), "expected casing to settle at rest within 4s");
		assertTrue(settled.y() >= -60.0);

		while (elapsed < 15.1f) {
			pool.step(dt, FLAT_FLOOR_Y_NEG60);
			elapsed += dt;
		}
		assertTrue(pool.active().isEmpty(), "expected casing to despawn after 15.1s");
	}

	@Test
	void unifiedCorpseSolverHandlesIntactZoneDestroyedFullScatterAnd60sLifetime() {
		HumanoidRagdollSolver solver = new HumanoidRagdollSolver();
		assertEquals(64, HumanoidRagdollSolver.MAX_CORPSES);
		assertEquals(60.0f, HumanoidRagdollSolver.CORPSE_LIFETIME_S);

		Optional<BlockDecalEntry> noDecal = solver.spawnCorpse(new CorpseRagdoll(
			1,
			new double[] {0.0, -60.0, 0.0},
			new float[] {1.0f, 2.5f, 0.0f},
			DismembermentKind.INTACT_RAGDOLL,
			Optional.empty(),
			false
		), null, false);
		assertTrue(noDecal.isEmpty());
		CorpseEntry intact = solver.activeCorpses().get(0);
		assertEquals(0, intact.destroyedZonesMask());
		assertEquals(0, intact.gibCount());

		Optional<BlockDecalEntry> bloodDecal = solver.spawnCorpse(new CorpseRagdoll(
			2,
			new double[] {5.5, -60.0, 3.2},
			new float[] {0.5f, 1.5f, 0.0f},
			DismembermentKind.ZONE_DESTROYED,
			Optional.of(BodyZone.HEAD),
			true
		), null, false);
		assertTrue(bloodDecal.isPresent());
		assertEquals(DecalKind.BLOOD_POOL, bloodDecal.get().kind());
		assertEquals(1, bloodDecal.get().face());
		assertEquals(5, bloodDecal.get().pos()[0]);
		assertEquals(-61, bloodDecal.get().pos()[1]);
		assertEquals(3, bloodDecal.get().pos()[2]);

		CorpseEntry decapitated = solver.activeCorpses().get(1);
		assertTrue((decapitated.destroyedZonesMask() & RagdollNpcManager.BIT_HEAD) != 0);
		assertTrue(decapitated.gibCount() >= 8);

		solver.spawnCorpse(new CorpseRagdoll(
			3,
			new double[] {10.0, -60.0, 0.0},
			new float[] {0.0f, 4.0f, 0.0f},
			DismembermentKind.FULL_BLAST_SCATTER,
			Optional.empty(),
			false
		), null, false);
		CorpseEntry scattered = solver.activeCorpses().get(2);
		assertTrue((scattered.destroyedZonesMask() & RagdollNpcManager.BIT_OBLITERATED) != 0);
		assertTrue(scattered.gibCount() >= 16);

		float dt = 0.05f;
		for (int i = 0; i < 40; i++) {
			solver.step(dt, FLAT_FLOOR_Y_NEG60, List.of());
		}
		List<RenderBox> boxes = new ArrayList<>();
		solver.collectRenderBoxes(1.0f, boxes);
		assertFalse(boxes.isEmpty());
		for (RenderBox b : boxes) {
			assertTrue(b.y() >= -60.0, "corpse box sank below floor: " + b.y());
		}

		for (int i = 0; i < 70; i++) {
			solver.spawnCorpse(new CorpseRagdoll(
				100 + i,
				new double[] {i, -60.0, 0.0},
				new float[] {0.0f, 1.0f, 0.0f},
				DismembermentKind.INTACT_RAGDOLL,
				Optional.empty(),
				false
			), null, false);
		}
		assertEquals(64, solver.activeCorpseCount());

		for (float t = 0.0f; t < 60.2f; t += dt) {
			solver.step(dt, FLAT_FLOOR_Y_NEG60, List.of());
		}
		assertEquals(0, solver.activeCorpseCount(), "expected corpses to despawn after 60s");
	}

	@Test
	void translucentVfxPipelineDisablesDepthWriteAndSupportsOit() {
		RenderPipeline classic = Sector0VfxRenderer.translucentNoDepthWritePipeline(null);
		assertNotNull(classic);
		assertSame(classic, Sector0VfxRenderer.translucentNoDepthWritePipeline(null));
		assertFalse(classic.getDepthStencilState().writeDepth(), "classic translucent VFX must not write depth");
		assertEquals(CompareOp.GREATER_THAN_OR_EQUAL, classic.getDepthStencilState().depthTest());

		for (OitStage stage : OitStage.values()) {
			RenderPipeline oit = Sector0VfxRenderer.translucentNoDepthWritePipeline(stage);
			assertNotNull(oit, "expected OIT pipeline for stage " + stage);
			assertSame(oit, Sector0VfxRenderer.translucentNoDepthWritePipeline(stage));
		}

		RenderPipeline addClassic = Sector0VfxRenderer.additiveEmissiveNoDepthWritePipeline(null);
		assertNotNull(addClassic);
		assertSame(addClassic, Sector0VfxRenderer.additiveEmissiveNoDepthWritePipeline(null));
		assertFalse(addClassic.getDepthStencilState().writeDepth(), "additive emissive billboards must not write depth");
		assertEquals(CompareOp.GREATER_THAN_OR_EQUAL, addClassic.getDepthStencilState().depthTest());
		for (OitStage stage : OitStage.values()) {
			RenderPipeline addOit = Sector0VfxRenderer.additiveEmissiveNoDepthWritePipeline(stage);
			assertNotNull(addOit, "expected OIT additive emissive pipeline for stage " + stage);
			assertSame(addOit, Sector0VfxRenderer.additiveEmissiveNoDepthWritePipeline(stage));
		}
	}

	@Test
	void octagonalShellCasingMeshesHaveOutwardCcwWindingAndMultiPartDetail() {
		List<CasingQuad> stub120 = Sector0VfxRenderer.buildCasingMesh(120.0f, 0.165f, 0.115f);
		List<CasingQuad> brass127 = Sector0VfxRenderer.buildCasingMesh(12.7f, 0.036f, 0.135f);

		assertTrue(stub120.size() >= 56, "120mm stub should be multi-part octagonal mesh, got " + stub120.size());
		assertTrue(brass127.size() >= 48, "small cartridge should be multi-part octagonal mesh, got " + brass127.size());

		assertOutwardCcwCasingQuads(stub120);
		assertOutwardCcwCasingQuads(brass127);

		Set<Integer> stubColors = new HashSet<>();
		for (CasingQuad q : stub120) {
			stubColors.add(q.argb());
		}
		assertTrue(stubColors.size() >= 6, "expected shaded multi-part metallic + charred colors, got " + stubColors.size());
	}

	@Test
	void mainCannonCasingEjectsFromTurretShellRegardlessOfBarrelPitch() {
		VehicleAssetRegistry registry = new VehicleAssetRegistry();
		VehicleAssets assets = registry.get("m1a2_sepv3_abrams");
		WeaponDef mainCannon = assets.spec().findWeapon("m256_120mm").orElseThrow();

		float[] pitches = { (float) Math.toRadians(-10.0), 0.0f, (float) Math.toRadians(20.0) };
		double expectedY = Double.NaN;
		for (float pitch : pitches) {
			RigPose pose = new RigPose(0.0f, pitch, 0.0f, 0.0f, new float[7], new float[7], 0.0f, 0.0f, false);
			Map<String, Matrix4f> bones = VehicleRigSolver.solveHullLocalBones(assets.geo(), assets.spec(), pose);
			InterpolatedVehiclePose interp = new InterpolatedVehiclePose(
				0.0, 64.0, 0.0, new Quaternionf(), new float[7], new float[7], 0.0f, 0.0f, bones
			);
			String ejectBone = Sector0ParticleEmitter.resolveCasingEjectBone(mainCannon, interp);
			assertEquals("turret_shell", ejectBone);
			double[] pt = interp.toWorldPoint(ejectBone, mainCannon.casingEjectPos(), 2.45f);
			if (Double.isNaN(expectedY)) {
				expectedY = pt[1];
			} else {
				assertEquals(expectedY, pt[1], 1e-4, "casing eject port height must stay fixed across barrel pitch");
			}
			assertTrue(pt[1] > 66.2, "casing eject port must stay clear above turret roof, got y=" + pt[1]);
		}
	}

	@Test
	void muzzleBlastPoolSpawnsDecaysAndExpiresFlashesShockwavesSparksBlowoutAndInstantTracers() {
		MuzzleBlastPool pool = new MuzzleBlastPool();
		assertTrue(pool.isEmpty());

		ProjectileSpawn cannonShot = new ProjectileSpawn(
			77, 1, "m829a4",
			new double[] {0.0, -57.5, -5.0},
			new float[] {0.0f, 0.0f, -1680.0f},
			120.0f
		);
		pool.onProjectileSpawn(cannonShot, FLAT_FLOOR_Y_NEG60);
		assertEquals(1, pool.muzzleFlashes().size());
		assertTrue(pool.muzzleFlashes().getFirst().mainCannon());
		assertEquals(1, pool.shockwaveRings().size(), "120mm shot within 4m of ground must spawn shockwave ring");

		// Close-range impact immediately after spawn produces molten sparks + instant forward-only tracer.
		pool.onProjectileImpact(new ProjectileImpact(
			77, new double[] {0.0, -57.5, -25.0}, new float[] {0.0f, 0.2f, 1.0f},
			ImpactKind.PENETRATION, Optional.of(2)
		), FLAT_FLOOR_Y_NEG60);
		assertEquals(1, pool.instantTracers().size());
		assertEquals(-5.0, pool.instantTracers().getFirst().originZ(), 1e-6);
		assertEquals(-25.0, pool.instantTracers().getFirst().endZ(), 1e-6);
		assertTrue(pool.sparkStreaks().size() >= 18);

		// Sparks fall under gravity while advancing.
		float initialSparkVy = pool.sparkStreaks().getFirst().vy();
		pool.step(0.05f);
		assertTrue(pool.sparkStreaks().getFirst().vy() < initialSparkVy, "sparks must accelerate downward under gravity");

		// Boosted 120mm muzzle flash stays alive at 0.11s and expires by 0.16s (lifetime=0.13s);
		// sweeping 120mm instant tracer + vapor wake puffs remain visible at 0.16s and expire by 0.26s.
		assertTrue(pool.customBillboards().size() >= 3, "120mm impact should leave supersonic vapor wake puffs");
		pool.step(0.06f);
		assertEquals(1, pool.muzzleFlashes().size(), "120mm muzzle flash should remain visible at 0.11s");
		pool.step(0.05f);
		assertTrue(pool.muzzleFlashes().isEmpty());
		assertEquals(1, pool.instantTracers().size(), "120mm sweeping instant tracer should stay visible at 0.16s");
		pool.step(0.10f);
		assertTrue(pool.instantTracers().isEmpty());
		for (int i = 0; i < 20; i++) {
			pool.step(0.05f);
		}
		assertTrue(pool.shockwaveRings().isEmpty());
		assertTrue(pool.sparkStreaks().isEmpty());

		// Blowout jet persists while refreshed and expires cleanly when venting ends.
		pool.refreshBlowoutJet(1, 0.0, -57.0, 2.0);
		assertEquals(1, pool.blowoutJets().size());
		pool.step(0.05f);
		assertEquals(1, pool.blowoutJets().size());
		pool.step(0.15f);
		assertTrue(pool.blowoutJets().isEmpty());
		// Slowly-dissolving 120mm smoke wakes linger past 1.2s and expire cleanly by ~4.5s.
		assertFalse(pool.customBillboards().isEmpty(), "gradually dissolving cannon smoke wakes should still linger at 1.4s");
		for (int i = 0; i < 70; i++) {
			pool.step(0.05f);
		}
		assertTrue(pool.isEmpty());
	}

	@Test
	void proceduralSmokePuffHasOpaqueCenterAndFeatheredTransparentEdge() {
		int size = DecalTextureAtlas.SMOKE_PUFF_PX;
		int[] pixels = DecalTextureAtlas.generateSmokePuffPixels(size);
		assertEquals(size * size, pixels.length);
		int centerAlpha = (pixels[(size / 2) * size + (size / 2)] >>> 24) & 0xFF;
		assertTrue(centerAlpha >= 180, "smoke center must be dense enough for core occlusion, got " + centerAlpha);
		assertEquals(0, (pixels[0] >>> 24) & 0xFF, "top-left corner must be fully transparent");
		assertEquals(0, (pixels[size - 1] >>> 24) & 0xFF, "top-right corner must be fully transparent");
		assertEquals(0, (pixels[(size - 1) * size] >>> 24) & 0xFF, "bottom-left corner must be fully transparent");
		// Verify smooth continuous feathered alpha values (not a 2-step hard cutout disc).
		int midAlphaCount = 0;
		for (int px : pixels) {
			int a = (px >>> 24) & 0xFF;
			if (a >= 30 && a <= 200) {
				midAlphaCount++;
			}
		}
		assertTrue(midAlphaCount > size * 6, "smoke puff must have broad smooth feathered transition, got " + midAlphaCount);
	}

	@Test
	void trackMarksCustomBillboardsDirtClodsAndTreadTextureRespectCapsFadingAndPhysics() {
		// 1. Procedural track tread texture: feathered transparent ends/edges + visible grouser interior.
		int tSize = DecalTextureAtlas.TRACK_TREAD_PX;
		int[] treadPx = DecalTextureAtlas.generateTrackTreadPixels(tSize);
		assertEquals(tSize * tSize, treadPx.length);
		assertEquals(0, (treadPx[0] >>> 24) & 0xFF, "tread corner must be fully transparent");
		assertEquals(0, (treadPx[tSize / 2] >>> 24) & 0xFF, "tread front tip must feather to transparent");
		int padAlpha = (treadPx[(tSize / 2) * tSize + (tSize / 4)] >>> 24) & 0xFF;
		assertTrue(padAlpha >= 70, "tread rubber pad must be clearly visible, got alpha=" + padAlpha);

		// 2. Diagonal TrackMarks: cap 480, full alpha until final 8s, smooth fade to 0 at 30s.
		MuzzleBlastPool pool = new MuzzleBlastPool();
		for (int i = 0; i < 520; i++) {
			pool.spawnTrackMark(i * 0.6, 64.018, i * 0.6, (float) (Math.PI * 0.25), 0.62f, 0.72f, 0x362617, 0.74f, 30.0f);
		}
		assertEquals(MuzzleBlastPool.MAX_TRACK_MARKS, pool.trackMarks().size());
		MuzzleBlastPool.TrackMark sample = pool.trackMarks().getFirst();
		assertEquals(0.74f, sample.currentAlpha(0.0f), 1e-4f);
		for (int i = 0; i < 20; i++) {
			pool.step(1.0f);
		}
		// At 20s (10s remaining > 8s fade window): still full alpha.
		assertEquals(0.74f, pool.trackMarks().getFirst().currentAlpha(0.0f), 1e-4f);
		// At 26s (4s remaining = midpoint of 8s fade window): smoothly faded to ~half alpha.
		for (int i = 0; i < 6; i++) {
			pool.step(1.0f);
		}
		float midFade = pool.trackMarks().getFirst().currentAlpha(0.0f);
		assertTrue(midFade > 0.2f && midFade < 0.55f, "expected mid-fade track mark alpha, got " + midFade);
		// Past 30s: all track marks expire cleanly.
		for (int i = 0; i < 5; i++) {
			pool.step(1.0f);
		}
		assertTrue(pool.trackMarks().isEmpty());

		// 3. Custom volumetric billboards (translucent + additive) enforce MAX_BILLBOARDS cap, rise with buoyancy, and expire.
		for (int i = 0; i < MuzzleBlastPool.MAX_BILLBOARDS + 30; i++) {
			pool.spawnBillboard(
				0.0, 65.0, 0.0, 0.0f, 1.5f, 0.0f,
				0.8f, 0.6f, 0.3f, 1.8f, 1.0f,
				0x202020, 0x444444, 0.75f, (i & 1) == 0, true, 1.5f
			);
		}
		assertEquals(MuzzleBlastPool.MAX_BILLBOARDS, pool.customBillboards().size());
		pool.step(0.25f);
		assertTrue(pool.customBillboards().getFirst().y() > 65.2, "buoyant smoke billboard must rise");
		for (int i = 0; i < 15; i++) {
			pool.step(0.2f);
		}
		assertTrue(pool.customBillboards().isEmpty());

		// 4. 3D DirtClods enforce MAX_DIRT_CLODS cap, arc under gravity, bounce/rest above floorY, and expire.
		for (int i = 0; i < MuzzleBlastPool.MAX_DIRT_CLODS + 30; i++) {
			pool.spawnDirtClod(0.0, 64.2, 0.0, 2.0f, 3.5f, 0.0f, 64.0, 0.08f, 0x4E3824, 1.2f);
		}
		assertEquals(MuzzleBlastPool.MAX_DIRT_CLODS, pool.dirtClods().size());
		for (int i = 0; i < 16; i++) {
			pool.step(0.05f);
			assertTrue(pool.dirtClods().getFirst().y() >= 64.0, "dirt clod must never sink below floorY");
		}
		for (int i = 0; i < 15; i++) {
			pool.step(0.1f);
		}
		assertTrue(pool.dirtClods().isEmpty());
		assertTrue(pool.isEmpty());
	}

	@Test
	void bloodSplatTextureAndBloodDecalPoolSupportGrowthCappingAndFadeout() {
		int size = DecalTextureAtlas.BLOOD_SPLAT_PX;
		int[] pixels = DecalTextureAtlas.generateBloodSplatPixels(size);
		assertEquals(size * size, pixels.length);
		int centerPx = pixels[(size / 2) * size + (size / 2)];
		int centerAlpha = (centerPx >>> 24) & 0xFF;
		int centerR = (centerPx >>> 16) & 0xFF;
		int centerG = (centerPx >>> 8) & 0xFF;
		assertTrue(centerAlpha >= 180, "blood splat core must be opaque crimson, got alpha=" + centerAlpha);
		assertTrue(centerR > centerG * 4, "blood splat must be strongly red-dominant");
		assertEquals(0, (pixels[0] >>> 24) & 0xFF, "blood splat corner must be transparent");
		assertEquals(0, (pixels[size - 1] >>> 24) & 0xFF, "blood splat corner must be transparent");

		int nonZeroAlpha = 0;
		for (int px : pixels) {
			if (((px >>> 24) & 0xFF) > 0) {
				nonZeroAlpha++;
			}
		}
		assertTrue(nonZeroAlpha > size * 8, "blood splat must cover a substantial organic interior");

		// Pool cap 320, smooth growth 0.35 -> 1.45 m over 2.5 s, and 60 s lifetime with 10 s fade.
		MuzzleBlastPool pool = new MuzzleBlastPool();
		for (int i = 0; i < 360; i++) {
			pool.spawnBloodPool(i, -59.978, 0.0, 0.4f, 0.35f, 1.45f, 2.5f, 0.92f);
		}
		assertEquals(MuzzleBlastPool.MAX_BLOOD_DECALS, pool.bloodDecals().size());
		MuzzleBlastPool.BloodDecal first = pool.bloodDecals().getFirst();
		assertEquals(0.35f, first.currentRadiusX(0.0f), 1e-3f);
		pool.step(1.25f);
		float midR = pool.bloodDecals().getFirst().currentRadiusX(0.0f);
		assertTrue(midR > 0.85f && midR < 1.35f, "expected growing blood pool radius at 1.25s, got " + midR);
		pool.step(1.5f);
		assertEquals(1.45f, pool.bloodDecals().getFirst().currentRadiusX(0.0f), 1e-3f);
		assertEquals(0.92f, pool.bloodDecals().getFirst().currentAlpha(0.0f), 1e-3f);

		// Advance into final 10 s fade window (age = 55 s -> 5 s remaining -> ~half alpha), then expire past 60 s.
		for (int i = 0; i < 52; i++) {
			pool.step(1.0f);
		}
		float fadingAlpha = pool.bloodDecals().getFirst().currentAlpha(0.0f);
		assertTrue(fadingAlpha > 0.25f && fadingAlpha < 0.70f, "expected smooth fade in final 10s, got " + fadingAlpha);
		for (int i = 0; i < 7; i++) {
			pool.step(1.0f);
		}
		assertTrue(pool.bloodDecals().isEmpty());
	}

	@Test
	void ragdollNpcManagerHandlesLeanKnockedDownGetUpCrushAndTornOpenCavity() {
		ClientWorldState world = new ClientWorldState();
		MuzzleBlastPool vfx = new MuzzleBlastPool();
		RagdollNpcManager mgr = new RagdollNpcManager();

		// 1) LEANING: tilts torso & head smoothly proportional to animProgress along leanDirRad without NaN.
		world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
			1, new double[] {0.0, -60.0, 0.0}, new float[3],
			0.0f, NpcPosture.LEANING, 0.0f, 0.0f, 0, new float[3], 0
		))), 100L);
		mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
		TrackedNpc npc1 = mgr.npc(1).orElseThrow();
		double leanZ0 = npc1.limb(SoldierLimb.HEAD).z();
		double leanY0 = npc1.limb(SoldierLimb.HEAD).y();

		world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
			1, new double[] {0.0, -60.0, 0.0}, new float[3],
			0.0f, NpcPosture.LEANING, 0.0f, 1.0f, 0, new float[3], 0
		))), 200L);
		for (int i = 0; i < 12; i++) {
			mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
		}
		double leanZ1 = npc1.limb(SoldierLimb.HEAD).z();
		double leanY1 = npc1.limb(SoldierLimb.HEAD).y();
		assertTrue(Double.isFinite(leanZ1) && Double.isFinite(leanY1));
		assertTrue(leanZ1 > leanZ0 + 0.65, "LEANING along +Z (leanDir=0) must shift head forward, dz=" + (leanZ1 - leanZ0));
		assertTrue(leanY1 < leanY0 - 0.20, "LEANING must pitch head downward as soldier tips over");

		// 2) KNOCKED_DOWN: 6-part PBD ragdoll settles stably on ground across 100 ticks with zero divergence/sinking.
		world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
			1, new double[] {0.0, -60.0, 1.5}, new float[] {0.0f, 0.0f, 2.5f},
			0.0f, NpcPosture.KNOCKED_DOWN, 0.0f, 0.0f, 0, new float[] {0.0f, 0.5f, 3.0f}, 1
		))), 300L);
		for (int tick = 0; tick < 100; tick++) {
			// Slow server slide to rest after 10 ticks.
			if (tick == 10) {
				world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
					1, new double[] {0.0, -60.0, 2.2}, new float[3],
					0.0f, NpcPosture.KNOCKED_DOWN, 0.0f, 0.0f, 0, new float[3], 1
				))), 800L);
			}
			mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
			for (SoldierLimb limb : SoldierLimb.values()) {
				RagdollNpcManager.LimbPose lp = npc1.limb(limb);
				assertTrue(Double.isFinite(lp.x()) && Double.isFinite(lp.y()) && Double.isFinite(lp.z()),
					"PBD ragdoll produced non-finite coords for " + limb);
				assertTrue(lp.y() >= -60.0, "ragdoll limb sank below floor: " + limb + " y=" + lp.y());
				assertTrue(Math.abs(lp.x()) < 25.0 && Math.abs(lp.z()) < 25.0,
					"PBD ragdoll diverged on tick " + tick);
			}
		}
		double settledTorsoY = npc1.limb(SoldierLimb.TORSO).y();
		assertTrue(settledTorsoY >= -60.0 && settledTorsoY <= -59.4,
			"settled ragdoll torso should rest near ground, got y=" + settledTorsoY);

		// 3) GETTING_UP: smoothly rises from prone (~0.35 m) back to upright (~1.67 m head center / ~1.90 m top).
		world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
			1, new double[] {0.0, -60.0, 2.2}, new float[3],
			0.0f, NpcPosture.GETTING_UP, 0.0f, 0.0f, 0, new float[3], 2
		))), 2000L);
		mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
		double headHeightStart = npc1.limb(SoldierLimb.HEAD).y() - (-60.0);
		assertTrue(headHeightStart <= 0.65, "GETTING_UP start should be low/prone, got h=" + headHeightStart);

		world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
			1, new double[] {0.0, -60.0, 2.2}, new float[3],
			0.0f, NpcPosture.GETTING_UP, 0.0f, 0.60f, 0, new float[3], 2
		))), 2600L);
		mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
		double headHeightMid = npc1.limb(SoldierLimb.HEAD).y() - (-60.0);

		world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
			1, new double[] {0.0, -60.0, 2.2}, new float[3],
			0.0f, NpcPosture.GETTING_UP, 0.0f, 1.0f, 0, new float[3], 2
		))), 3100L);
		mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
		double headHeightEnd = npc1.limb(SoldierLimb.HEAD).y() - (-60.0);
		assertTrue(headHeightMid > headHeightStart + 0.30, "expected mid-recovery rise, got " + headHeightMid);
		assertTrue(headHeightEnd >= 1.60 && headHeightEnd <= 1.75,
			"expected upright head center ~1.67m at animProgress=1.0, got " + headHeightEnd);

		// 4) DEAD_CRUSHED + BIT_HEAD: hides head, squashes body <= 0.30 m above ground, emits gibs + growing blood pool
		//    and stains ONLY the crushing right track starting once its mid-wheel crosses the crush spot (never 3 m behind!).
		world.apply(new VehicleSpawn(
			7, "m1a2_sepv3_abrams", new double[] {10.0, -60.0, 0.0},
			0f, 0f, 0f, 0f, 0f, 0f, 0f
		), 4000L);
		world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
			2, new double[] {11.37, -60.0, -3.1}, new float[3],
			0.0f, NpcPosture.DEAD_CRUSHED, 0.0f, 1.0f, RagdollNpcManager.BIT_HEAD,
			new float[] {0.0f, 0.0f, -4.0f}, 1
		))), 4000L);
		for (int i = 0; i < 6; i++) {
			mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
		}
		TrackedNpc crushed = mgr.npc(2).orElseThrow();
		assertFalse(crushed.limb(SoldierLimb.HEAD).visible(), "crushed NPC with BIT_HEAD must hide head");
		assertTrue(crushed.gibs().size() >= 16, "head crush must burst >= 16 gibs, got " + crushed.gibs().size());
		assertFalse(vfx.bloodDecals().isEmpty(), "crush must stamp growing blood pool + arterial spray");
		assertEquals(0.0f, vfx.consumeBloodyTrackRatio(7, false, 8.63, -3.1, 0.5f), 1e-4f,
			"non-crushing left track must remain completely clean");
		assertEquals(0.0f, vfx.consumeBloodyTrackRatio(7, true, 11.37, 0.0, 0.5f), 1e-4f,
			"crushing right track must NOT stain 3.1 m behind the crush site before wheel crosses corpse");
		assertTrue(vfx.consumeBloodyTrackRatio(7, true, 11.37, -3.1, 0.5f) > 0.8f,
			"crushing right track must stain strongly once mid-wheel reaches the crush site");
		assertTrue(vfx.consumeBloodyTrackRatio(7, true, 11.37, -5.5, 4.0f) > 0.4f,
			"bloody trail should remain active while driving forward from crush site");
		float fadingTrail = vfx.consumeBloodyTrackRatio(7, true, 11.37, -9.5, 4.0f);
		assertTrue(fadingTrail > 0.25f && fadingTrail < 0.75f,
			"bloody trail should fade gradually across ~7.5 m, got " + fadingTrail);
		assertEquals(0.0f, vfx.consumeBloodyTrackRatio(7, true, 11.37, -12.0, 0.5f), 1e-4f,
			"bloody trail should clear cleanly once 7.5 m is exhausted");
		// Verify rotated vehicle (+90 deg CCW yaw: forward = -X, right = -Z) classifies right vs left track accurately.
		world.apply(new VehicleSpawn(
			8, "m1a2_sepv3_abrams", new double[] {0.0, -60.0, 0.0},
			(float) (Math.PI * 0.5), 0f, 0f, 0f, 0f, 0f, 0f
		), 4100L);
		var rotVeh = world.vehicle(8).orElseThrow();
		assertTrue(RagdollNpcManager.isPointOnVehicleRightTrack(rotVeh, -2.0, -1.37),
			"at +90 deg yaw, -Z offset is right track");
		assertFalse(RagdollNpcManager.isPointOnVehicleRightTrack(rotVeh, -2.0, +1.37),
			"at +90 deg yaw, +Z offset is left track");
		for (SoldierLimb limb : SoldierLimb.values()) {
			if (crushed.limb(limb).visible()) {
				double h = crushed.limb(limb).y() - (-60.0);
				assertTrue(h >= 0.0 && h <= 0.30, "crushed limb must stay flat <= 0.30m above ground: " + limb + " h=" + h);
			}
		}

		// 5) DEAD_TORN_OPEN + (THORAX | STOMACH | LEFT_ARM | RIGHT_LEG): hollow torn torso cavity + severed limbs + blood trails!
		// First verify torn torso local geometry leaves the central cavity completely hollow (open air at (0,0,0)!).
		List<LocalDetailBox> tornBoxes = RagdollNpcManager.tornTorsoLocalBoxes();
		assertTrue(tornBoxes.size() >= 10, "torn torso must be composed of multi-wall perimeter & rib fragments");
		for (LocalDetailBox box : tornBoxes) {
			boolean coversCenterX = Math.abs(box.cx()) < box.sx() * 0.5f + 0.08f;
			boolean coversCenterY = Math.abs(box.cy()) < box.sy() * 0.5f + 0.16f;
			assertFalse(coversCenterX && coversCenterY,
				"torn torso must leave an unobstructed hollow central cavity, offending box: " + box);
		}

		MuzzleBlastPool tornVfx = new MuzzleBlastPool();
		int tornMask = RagdollNpcManager.BIT_THORAX | RagdollNpcManager.BIT_STOMACH
			| RagdollNpcManager.BIT_LEFT_ARM | RagdollNpcManager.BIT_RIGHT_LEG;
		world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
			3, new double[] {20.0, -60.0, 0.0}, new float[] {0.0f, 0.0f, -2.0f},
			0.0f, NpcPosture.DEAD_TORN_OPEN, 0.0f, 1.0f, tornMask,
			new float[] {0.5f, 3.0f, -8.0f}, 1
		))), 5000L);
		mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, tornVfx);
		TrackedNpc torn = mgr.npc(3).orElseThrow();
		assertTrue(torn.hasTornTorsoCavity());
		assertTrue(torn.limb(SoldierLimb.TORSO).visible(), "blown-open torso cavity shell must remain visible");
		assertFalse(torn.limb(SoldierLimb.LEFT_ARM).visible(), "severed LEFT_ARM must hide attached limb");
		assertFalse(torn.limb(SoldierLimb.RIGHT_LEG).visible(), "severed RIGHT_LEG must hide attached limb");
		assertEquals(2, torn.detachedLimbs().size(), "expected 2 tumbling detached limbs");
		assertTrue(torn.gibs().size() >= 24, "shell blowout must burst >= 24 gibs, got " + torn.gibs().size());
		assertTrue(tornVfx.customBillboards().size() >= 10, "shell blowout must spawn volumetric red blood-mist puffs");
		int initialDecals = tornVfx.bloodDecals().size();
		assertTrue(initialDecals >= 6, "shell blowout must spawn central blood pool + exit spray splatters");

		// Step knocked-back blown-open corpse to rest 6 m away and verify both limb trails AND a resting blood pool under torso!
		for (int i = 0; i < 40; i++) {
			if (i == 8) {
				world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
					3, new double[] {20.0, -60.0, -6.0}, new float[3],
					0.0f, NpcPosture.DEAD_TORN_OPEN, 0.0f, 1.0f, tornMask,
					new float[] {0.5f, 3.0f, -8.0f}, 1
				))), 5400L);
			}
			mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, tornVfx);
		}
		assertTrue(tornVfx.bloodDecals().size() > initialDecals,
			"bouncing severed limbs & landing gibs must stamp additional blood drag splatters");
		boolean hasRestingTorsoPool = tornVfx.bloodDecals().stream().anyMatch(bd ->
			Math.hypot(bd.x() - 20.0, bd.z() - (-6.0)) < 0.35 && bd.maxRadiusX() >= 1.3f
		);
		assertTrue(hasRestingTorsoPool,
			"settled knocked-back blown-open corpse must spawn a growing resting blood pool directly under its torso");

		// Verify collectRenderBoxes emits finite geometry for all active NPCs without crashing.
		List<RenderBox> boxes = new ArrayList<>();
		mgr.collectRenderBoxes(0.5f, boxes);
		assertTrue(boxes.size() >= 50, "expected detailed multi-box soldiers + torn cavity + gibs, got " + boxes.size());
		for (RenderBox b : boxes) {
			assertTrue(Double.isFinite(b.x()) && Double.isFinite(b.y()) && Double.isFinite(b.z()));
			assertTrue(b.sizeX() > 0.0f && b.sizeY() > 0.0f && b.sizeZ() > 0.0f);
		}
	}

	@Test
	void ragdollNpcManagerDifferentiatesDeathZonesAndSelectivelyFlattensCrushedSegments() {
		ClientWorldState world = new ClientWorldState();
		MuzzleBlastPool vfx = new MuzzleBlastPool();
		RagdollNpcManager mgr = new RagdollNpcManager();

		// 1) DEAD_TORN_OPEN headshot (BIT_HEAD only): intact torso (NOT hollow cavity!), hidden head, neck stump + gibs.
		world.apply(new RagdollNpcBatch(List.of(
			new RagdollNpcEntry(
				11, new double[] {0.0, -60.0, 0.0}, new float[3],
				0.0f, NpcPosture.DEAD_TORN_OPEN, 0.0f, 1.0f, RagdollNpcManager.BIT_HEAD,
				new float[] {0.0f, 1.5f, -4.5f}, 1
			),
			// 2) DEAD_TORN_OPEN legs-only (BIT_LEFT_LEG | BIT_RIGHT_LEG): intact torso & visible head, 2 tumbling legs!
			new RagdollNpcEntry(
				12, new double[] {6.0, -60.0, 0.0}, new float[3],
				0.0f, NpcPosture.DEAD_TORN_OPEN, 0.0f, 1.0f,
				RagdollNpcManager.BIT_LEFT_LEG | RagdollNpcManager.BIT_RIGHT_LEG,
				new float[] {0.5f, 2.2f, -5.0f}, 1
			),
			// 3) DEAD_CRUSHED legs-only: ONLY legs pancake-flattened; torso & head remain un-flattened & visible!
			new RagdollNpcEntry(
				13, new double[] {12.0, -60.0, 0.0}, new float[3],
				0.0f, NpcPosture.DEAD_CRUSHED, (float) (Math.PI * 0.5), 1.0f,
				RagdollNpcManager.BIT_LEFT_LEG | RagdollNpcManager.BIT_RIGHT_LEG,
				new float[] {0.0f, 0.0f, 1.2f}, 1
			),
			// 4) DEAD_INTACT settled corpse spawns a growing resting blood pool.
			new RagdollNpcEntry(
				14, new double[] {18.0, -60.0, 0.0}, new float[3],
				0.0f, NpcPosture.DEAD_INTACT, 0.4f, 0.0f, 0,
				new float[] {0.6f, 0.5f, -1.8f}, 1
			)
		)), 1000L);

		for (int i = 0; i < 12; i++) {
			mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
		}

		TrackedNpc headshot = mgr.npc(11).orElseThrow();
		assertFalse(headshot.hasTornTorsoCavity(), "headshot-only kill must keep torso intact (no hollow ribcage)");
		assertFalse(headshot.limb(SoldierLimb.HEAD).visible(), "decapitated NPC must hide head");
		assertTrue(headshot.detachedLimbs().isEmpty(), "direct headshot bursts skull into gibs rather than intact head block");
		assertTrue(headshot.gibs().size() >= 16, "headshot must burst >= 16 skull/flesh gibs");

		TrackedNpc legBlown = mgr.npc(12).orElseThrow();
		assertFalse(legBlown.hasTornTorsoCavity(), "legs-only blowout must keep upper torso intact");
		assertTrue(legBlown.limb(SoldierLimb.HEAD).visible(), "legs-only blowout must keep head intact");
		assertFalse(legBlown.limb(SoldierLimb.LEFT_LEG).visible());
		assertFalse(legBlown.limb(SoldierLimb.RIGHT_LEG).visible());
		assertEquals(2, legBlown.detachedLimbs().size(), "both blown-off legs must tumble as detached limbs");

		TrackedNpc legCrushed = mgr.npc(13).orElseThrow();
		assertTrue(legCrushed.limb(SoldierLimb.LEFT_LEG).visible(), "track-crushed legs stay visible and squashed");
		assertTrue(legCrushed.limb(SoldierLimb.LEFT_LEG).scaleZ() < 0.35f,
			"crushed legs must flatten along thickness axis, got " + legCrushed.limb(SoldierLimb.LEFT_LEG).scaleZ());
		assertEquals(1.0f, legCrushed.limb(SoldierLimb.TORSO).scaleZ(), 1e-4f,
			"legs-only crush must keep torso un-flattened");
		assertTrue(legCrushed.limb(SoldierLimb.HEAD).visible(), "legs-only crush must keep head visible");
		int gibsBeforeHeadCrush = legCrushed.gibs().size();
		assertTrue(gibsBeforeHeadCrush >= 8, "legs crush must emit localized leg gibs");

		// Progressive crush: rolling onward onto head adds BIT_HEAD -> hides head & bursts 16 additional skull/flesh gibs!
		world.apply(new RagdollNpcBatch(List.of(
			new RagdollNpcEntry(
				13, new double[] {12.0, -60.0, 0.0}, new float[3],
				0.0f, NpcPosture.DEAD_CRUSHED, (float) (Math.PI * 0.5), 1.0f,
				RagdollNpcManager.BIT_LEFT_LEG | RagdollNpcManager.BIT_RIGHT_LEG | RagdollNpcManager.BIT_HEAD,
				new float[] {0.0f, 0.0f, 4.5f}, 2
			)
		)), 1700L);
		mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
		assertFalse(legCrushed.limb(SoldierLimb.HEAD).visible(), "progressive head crush must hide head");
		assertTrue(legCrushed.gibs().size() >= gibsBeforeHeadCrush + 16,
			"progressive head crush must add 16 head-pop gibs");

		// DEAD_INTACT settled corpse must spawn a resting blood pool near x = 18.
		boolean hasIntactBloodPool = vfx.bloodDecals().stream().anyMatch(bd ->
			Math.hypot(bd.x() - 18.0, bd.z() - 0.0) < 1.5 && bd.maxRadiusX() >= 0.85f
		);
		assertTrue(hasIntactBloodPool, "settled DEAD_INTACT corpse must leave a growing blood pool");

		// Step detached legs to rest and verify they lay flat on the grass rather than freezing upright.
		for (int i = 0; i < 60; i++) {
			mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, vfx);
		}
		for (RagdollNpcManager.DetachedLimb dl : legBlown.detachedLimbs()) {
			Vector3f up = dl.rotation().transform(new Vector3f(0.0f, 1.0f, 0.0f));
			assertTrue(dl.resting(), "detached leg should settle cleanly to rest, y=" + dl.y() + " up=" + up);
			assertTrue(Math.abs(up.y) <= 0.26f, "resting severed leg must lie flat on grass, |up.y|=" + Math.abs(up.y));
		}
	}

	@Test
	void dynamicBlowoutOriginShellKindTracersEraMaskDecalCoolingAndFlirGens() throws Exception {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		VehicleAssets abrams = assets.get("m1a2_sepv3_abrams");

		// 1) Dynamic blowout origin reads blowout_panel=true module instead of hardcoded "bustle" bone.
		ClientWorldState world = new ClientWorldState();
		world.apply(new VehicleSpawn(1, "m1a2_sepv3_abrams", new double[] {0, 64, 0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f), 1000L);
		var veh = world.vehicle(1).orElseThrow();
		InterpolatedVehiclePose pose = Sector0WorldRenderer.interpolatePoseNs(veh, abrams, 1_000_000_000L);
		double[] abramsBlowout = Sector0ParticleEmitter.resolveBlowoutOrigin(veh, abrams.spec(), pose);
		assertTrue(abramsBlowout[1] > 65.5 && abramsBlowout[2] > 1.0, "Abrams bustle blowout should sit on rear turret roof");

		String shiftedJson;
		try (var in = VehicleAssetRegistry.class.getResourceAsStream(
			"/assets/sector0/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json"
		)) {
			shiftedJson = new String(in.readAllBytes(), java.nio.charset.StandardCharsets.UTF_8)
				.replace("[0.0, 33.5, 29.0]", "[0.0, 42.0, 12.0]");
		}
		VehicleSpec shiftedSpec = VehicleSpecLoader.parse(shiftedJson);
		double[] shiftedBlowout = Sector0ParticleEmitter.resolveBlowoutOrigin(veh, shiftedSpec, pose);
		assertTrue(shiftedBlowout[2] < abramsBlowout[2] - 0.8, "blowout origin must follow shifted blowout_panel module");

		// 2) ShellKind-driven tracer palettes differentiate APFSDS, HEAT, HE, APHE, BULLET without ID hardcodes.
		var apfsdsPal = Sector0WorldRenderer.resolveTracerPalette(ShellKind.APFSDS, 120.0f);
		var heatPal = Sector0WorldRenderer.resolveTracerPalette(ShellKind.HEAT, 120.0f);
		var hePal = Sector0WorldRenderer.resolveTracerPalette(ShellKind.HE, 120.0f);
		var aphePal = Sector0WorldRenderer.resolveTracerPalette(ShellKind.APHE, 100.0f);
		assertTrue(apfsdsPal.haloTip() != heatPal.haloTip());
		assertTrue(heatPal.haloTip() != hePal.haloTip());
		assertTrue(aphePal.haloTip() != apfsdsPal.haloTip());

		// 3) ERA depleted mask maps exact bits to ERA armor plates (scorched intact panels, never deleting whole slabs)
		//    and procedural armor damage atlas produces a pitch-black hollow core + molten hot rim with zero border bleed.
		List<ArmorPlateDef> depleted = Sector0WorldRenderer.collectDepletedEraPlates(abrams.spec(), 0b000101);
		assertEquals(2, depleted.size());
		assertEquals("hull_skirt_era_left_1", depleted.get(0).id());
		assertEquals("hull_skirt_era_left_3", depleted.get(1).id());
		assertTrue(Sector0WorldRenderer.isQuadOnDepletedEra("skirt_left", 28.4f, 15.8f, -47.0f, depleted));
		assertFalse(Sector0WorldRenderer.isQuadOnDepletedEra("skirt_left", 28.4f, 15.8f, -24.5f, depleted),
			"intact bit-1 ERA block must remain unscorched");
		assertFalse(Sector0WorldRenderer.isQuadOnDepletedEra("hull_body", 28.4f, 15.8f, -47.0f, depleted));
		int[] armorAtlas = DecalTextureAtlas.generateArmorDamageAtlasPixels();
		assertEquals(DecalTextureAtlas.ARMOR_ATLAS_PX * DecalTextureAtlas.ARMOR_ATLAS_PX, armorAtlas.length);
		int holeCenter = armorAtlas[16 * DecalTextureAtlas.ARMOR_ATLAS_PX + 16];
		assertEquals(0xFF, (holeCenter >>> 24) & 0xFF, "penetration hole core must be fully opaque");
		assertTrue(((holeCenter >>> 16) & 0xFF) < 16, "penetration hole core must be deep pitch black");
		assertEquals(0, armorAtlas[0], "outer tile corners must stay fully transparent (no square edges)");
		int hotRimCenter = armorAtlas[16 * DecalTextureAtlas.ARMOR_ATLAS_PX + (3 * 32 + 16)];
		assertEquals(0, (hotRimCenter >>> 24) & 0xFF, "hot molten rim must leave hollow black center transparent");
		var restBones = com.sector0.client.model.VehicleRigSolver.solveHullLocalBones(
			abrams.geo(), abrams.spec(), com.sector0.client.model.VehicleRigSolver.RigPose.rest()
		);
		// Hit on turret_side_left (X=24.0u = -1.5m hull) covered by sibling bustle box (X=25.8u = -1.61m hull) must snap outward onto the outer visible box face!
		float turretSnapM = Sector0WorldRenderer.computeOutwardHullSurfaceSnapM(
			abrams.geo(), abrams.spec(), restBones, "turret_side_left",
			new org.joml.Vector3f(-1.50f, 2.08f, 0.0f), new org.joml.Vector3f(-1.0f, 0.0f, 0.0f)
		);
		assertTrue(turretSnapM >= 0.09f && turretSnapM <= 0.17f,
			"expected turret_side_left hit at X=-1.50m to snap onto outer bustle side box (-1.61m), got " + turretSnapM);
		// Hit on skirt_left at X=29.3u (-1.83m) stays cleanly near outer skirt face.
		float skirtSnapM = Sector0WorldRenderer.computeOutwardHullSurfaceSnapM(
			abrams.geo(), abrams.spec(), restBones, "skirt_left",
			new org.joml.Vector3f(-1.83f, 1.00f, -1.25f), new org.joml.Vector3f(-1.0f, 0.0f, 0.0f)
		);
		assertTrue(skirtSnapM >= 0.0f && skirtSnapM <= 0.06f,
			"expected skirt_left hit to snap cleanly without jumping off the skirt, got " + skirtSnapM);

		// 4) Cooling 3D hit decals transition bright incandescent orange -> dark ember red -> charred black soot.
		int hotCol = Sector0WorldRenderer.computeHitDecalColorArgb(ImpactKind.PENETRATION, 0.5f, false);
		int coolingCol = Sector0WorldRenderer.computeHitDecalColorArgb(ImpactKind.PENETRATION, 6.5f, false);
		int coldCol = Sector0WorldRenderer.computeHitDecalColorArgb(ImpactKind.PENETRATION, 14.0f, false);
		int ricochetCol = Sector0WorldRenderer.computeHitDecalColorArgb(ImpactKind.RICOCHET, 5.0f, false);
		int hotR = (hotCol >>> 16) & 0xFF;
		int coolR = (coolingCol >>> 16) & 0xFF;
		int coldR = (coldCol >>> 16) & 0xFF;
		assertTrue(hotR > 220 && hotR > coolR && coolR > coldR && coldR < 40,
			"expected incandescent->red->charred cooling curve, got R=" + hotR + "," + coolR + "," + coldR);
		assertTrue(((ricochetCol >>> 8) & 0xFF) > 160 && (ricochetCol & 0xFF) > 170,
			"ricochet gouge must be bright bare steel");

		// 5) War Thunder ruptured barrel generates 4 splayed banana-peel petals.
		var petals = Sector0WorldRenderer.computeRupturedBarrelPetals(0.0f, 32.8f, -78.6f, -92.92f);
		assertEquals(4, petals.size());

		// 6) Diesel vs Turbine exhaust styles differ clearly in soot darkness & thermal heat signature.
		var dieselSpike = Sector0ParticleEmitter.computeExhaustStyle(EngineKind.DIESEL, 0.85f, true, false);
		var turbineCruise = Sector0ParticleEmitter.computeExhaustStyle(EngineKind.TURBINE, 0.85f, false, false);
		assertTrue(((dieselSpike.startRgb() >>> 16) & 0xFF) < ((turbineCruise.startRgb() >>> 16) & 0xFF),
			"diesel soot must be visibly darker than turbine haze");
		assertTrue(turbineCruise.hotThermal() && !dieselSpike.hotThermal(),
			"turbine plume must be bright-hot in FLIR while diesel smoke is cooler");

		// 7) FLIR generations (0..3) scale thermal grain and availability cleanly.
		OpticDef gen0 = new OpticDef("t55", "gun_mantlet", new float[] {0, 30, -10}, List.of(1f, 4f), false, true, false, 0, ReticleStyle.RU_TSHSM, true);
		OpticDef gen1 = new OpticDef("g1", "gun_mantlet", new float[] {0, 30, -10}, List.of(1f, 4f), true, true, true, 1, ReticleStyle.RU_SOSNA, false);
		OpticDef gen2 = new OpticDef("g2", "gun_mantlet", new float[] {0, 30, -10}, List.of(1f, 4f), true, true, true, 2, ReticleStyle.RU_SOSNA, false);
		OpticDef gen3 = new OpticDef("g3", "gun_mantlet", new float[] {0, 30, -10}, List.of(1f, 4f), true, true, true, 3, ReticleStyle.NATO_ABRAMS, false);
		var p0 = OpticPostEffectController.flirProfile(gen0);
		var p1 = OpticPostEffectController.flirProfile(gen1);
		var p2 = OpticPostEffectController.flirProfile(gen2);
		var p3 = OpticPostEffectController.flirProfile(gen3);
		assertFalse(p0.flirAvailable());
		assertTrue(p1.flirAvailable() && p2.flirAvailable() && p3.flirAvailable());
		assertTrue(p1.grainAlpha() > p2.grainAlpha() && p2.grainAlpha() > p3.grainAlpha());
	}

	@Test
	void pixelatedVfxAtlasMuzzleAxisShockwaveAndCasingObbCollisionWork() {
		// 1) Pixelated-hybrid 128x128 VFX sprite atlas has non-empty interior in all 8 tiles & transparent corners.
		int[] atlas = DecalTextureAtlas.generateVfxSpriteAtlasPixels();
		int atlasPx = DecalTextureAtlas.VFX_ATLAS_PX;
		int tilePx = DecalTextureAtlas.VFX_TILE_PX;
		assertEquals(atlasPx * atlasPx, atlas.length);
		for (int ty = 0; ty < 2; ty++) {
			for (int tx = 0; tx < 4; tx++) {
				int x0 = tx * tilePx;
				int y0 = ty * tilePx;
				assertEquals(0, (atlas[y0 * atlasPx + x0] >>> 24) & 0xFF,
					"VFX tile (" + tx + "," + ty + ") top-left corner must be transparent");
				int nonZero = 0;
				for (int py = 0; py < tilePx; py++) {
					for (int px = 0; px < tilePx; px++) {
						if (((atlas[(y0 + py) * atlasPx + (x0 + px)] >>> 24) & 0xFF) >= 40) {
							nonZero++;
						}
					}
				}
				assertTrue(nonZero >= 40, "VFX tile (" + tx + "," + ty + ") must contain visible pixels, got " + nonZero);
			}
		}

		// 2) Main-cannon shockwave ring spawns on muzzle blast axis (ahead of muzzle, NOT below barrel on ground).
		MuzzleBlastPool blastPool = new MuzzleBlastPool();
		blastPool.onProjectileSpawn(new ProjectileSpawn(
			901, 1, "m829a4",
			new double[] { 0.0, -57.2, -5.0 },
			new float[] { 0.0f, 0.0f, -1680.0f },
			120.0f
		), FLAT_FLOOR_Y_NEG60);
		assertEquals(1, blastPool.shockwaveRings().size());
		MuzzleBlastPool.ShockwaveRing ring = blastPool.shockwaveRings().getFirst();
		assertEquals(-57.2, ring.y(), 0.25, "muzzle shockwave must sit on barrel axis Y, not dropped onto ground");
		assertTrue(ring.z() < -5.3, "muzzle shockwave must sit slightly ahead of muzzle along shot direction");
		assertTrue(Math.abs(ring.nz()) > 0.9f && Math.abs(ring.ny()) < 0.2f,
			"muzzle shockwave normal must align with barrel axis, got ny=" + ring.ny() + " nz=" + ring.nz());

		// 3) Enlarged shell casings bounce and rest on vehicle/ragdoll OBBs, then wake and fall when OBB moves away.
		assertTrue(ShellCasingPool.LARGE_STUB_WIDTH_M >= 0.22f);
		assertTrue(ShellCasingPool.SMALL_CARTRIDGE_WIDTH_M >= 0.055f);
		ShellCasingPool casingPool = new ShellCasingPool();
		casingPool.spawn(0.0, -56.6, 0.0, 0.1f, -1.2f, 0.0f, 12.7f);
		WorldObb turretRoof = new WorldObb(
			0.0, -58.0, 0.0,
			new Vector3f(1.0f, 0.0f, 0.0f),
			new Vector3f(0.0f, 1.0f, 0.0f),
			new Vector3f(0.0f, 0.0f, 1.0f),
			1.8f, 0.5f, 1.8f
		);
		List<WorldObb> colliders = List.of(turretRoof);
		for (int i = 0; i < 60; i++) {
			casingPool.step(0.05f, FLAT_FLOOR_Y_NEG60, colliders);
		}
		ShellCasing landed = casingPool.active().getFirst();
		assertTrue(landed.y() >= -57.52, "casing must bounce/rest on top of vehicle OBB roof (y=-57.5), got y=" + landed.y());
		assertTrue(landed.resting(), "casing should come to rest on vehicle OBB roof");
		assertFalse(casingPool.drainBounces().isEmpty(), "casing impact against vehicle OBB should record bounce");

		// Moving the tank OBB away wakes the resting casing so it falls down to ground y=-60.
		for (int i = 0; i < 50; i++) {
			casingPool.step(0.05f, FLAT_FLOOR_Y_NEG60, List.of());
		}
		assertTrue(landed.y() < -59.8, "casing must wake and drop to ground after tank OBB moves away, got y=" + landed.y());

		// 4) Heavy 125mm tank casing slides off a sloped armor OBB, settles flat on its side on ground, and does not bounce like rubber.
		ShellCasingPool heavyPool = new ShellCasingPool();
		float slopeRad = (float) Math.toRadians(36.0);
		Vector3f slopeX = new Vector3f(1.0f, 0.0f, 0.0f);
		Vector3f slopeY = new Vector3f(0.0f, (float) Math.cos(slopeRad), (float) Math.sin(slopeRad)).normalize();
		Vector3f slopeZ = new Vector3f(0.0f, -(float) Math.sin(slopeRad), (float) Math.cos(slopeRad)).normalize();
		WorldObb slopedDeck = new WorldObb(0.0, -58.5, 0.0, slopeX, slopeY, slopeZ, 1.0f, 0.15f, 1.0f);
		heavyPool.spawn(0.0, -57.9, 0.1, 0.0f, -1.6f, 0.4f, 125.0f);
		float peakUpVyAfterImpact = 0.0f;
		boolean impacted = false;
		for (int i = 0; i < 120; i++) {
			heavyPool.step(0.05f, FLAT_FLOOR_Y_NEG60, List.of(slopedDeck));
			ShellCasing hc = heavyPool.active().getFirst();
			if (!heavyPool.drainBounces().isEmpty()) {
				impacted = true;
			}
			if (impacted) {
				peakUpVyAfterImpact = Math.max(peakUpVyAfterImpact, hc.vy());
			}
		}
		ShellCasing settledHeavy = heavyPool.active().getFirst();
		assertTrue(settledHeavy.resting(), "heavy 125mm casing must settle cleanly on ground after sliding off sloped armor");
		assertTrue(settledHeavy.y() < -59.75, "heavy 125mm casing must drop off 36-deg sloped OBB to ground y=-60, got y=" + settledHeavy.y());
		assertTrue(peakUpVyAfterImpact < 1.2f, "heavy steel/brass stub must not bounce like a rubber ball, got peakVy=" + peakUpVyAfterImpact);
		Vector3f finalAxisZ = settledHeavy.rotation().transform(new Vector3f(0.0f, 0.0f, 1.0f));
		assertTrue(Math.abs(finalAxisZ.y) < 0.25f, "settled tank casing must lie flat on its cylindrical side, got axisZ.y=" + finalAxisZ.y);

		// 5) Real tank buildCasingCollisionObbs excludes oversized +0.24 m fender air-pads outside tracks.
		VehicleAssetRegistry reg = new VehicleAssetRegistry();
		VehicleAssets abrams = reg.get("m1a2_sepv3_abrams");
		var abramsPose = new Sector0WorldRenderer.InterpolatedVehiclePose(
			0.0, -60.0, 0.0,
			new org.joml.Quaternionf(),
			new float[0],
			new float[0],
			0.0f,
			0.0f,
			com.sector0.client.model.VehicleRigSolver.solveHullLocalBones(
				abrams.geo(), abrams.spec(), com.sector0.client.model.VehicleRigSolver.RigPose.rest()
			)
		);
		List<WorldObb> tightObbs = com.sector0.client.input.VehicleCollisionHelper.buildCasingCollisionObbs(
			abramsPose, abrams.spec(), abrams.geo(), false
		);
		assertFalse(tightObbs.isEmpty(), "Abrams tight casing OBBs must be non-empty");
		// Point 15 cm outside visual track skirt (X = 1.98 m, Y = 0.6 m above ground) must NOT hit an invisible fender air-pad.
		boolean outsideSkirtHit = tightObbs.stream().anyMatch(o -> o.containsPoint(1.98, -59.4, 0.0, 0.01f));
		assertFalse(outsideSkirtHit, "casing colliders must not extend invisible fender air-pads outside visual side skirts");
	}

	@Test
	void craterPrunesFloatingBloodDecalsAndArmorDecalsRejectMidAirAndDecoBars() {
		// 1) Blood decal on ground block (-61) disappears immediately once that voxel is cratered to air.
		MuzzleBlastPool pool = new MuzzleBlastPool();
		pool.spawnBloodSplatter(2.5, -59.98, 2.5, 0.0f, 0.45f, 0.45f, 0.90f);
		pool.spawnDirtClod(2.5, -59.95, 2.5, 0.0f, 0.0f, 0.0f, -60.0, 0.10f, 0x991111, 10.0f);
		assertEquals(1, pool.bloodDecals().size());
		pool.step(0.05f, FLAT_FLOOR_Y_NEG60);
		assertEquals(1, pool.bloodDecals().size(), "blood decal over solid ground must persist");
		double gibYBefore = pool.dirtClods().getFirst().y();
		com.sector0.client.state.DetachedTurretSim.SolidBlockQuery crateredWorld =
			(x, y, z) -> y < -60 && !(x == 2 && y == -61 && z == 2);
		for (int i = 0; i < 12; i++) {
			pool.step(0.05f, crateredWorld);
		}
		assertEquals(0, pool.bloodDecals().size(), "blood decal must vanish immediately when ground block underneath is broken");
		assertTrue(pool.dirtClods().getFirst().y() < gibYBefore - 0.5,
			"resting 3D gib/clod over newly cratered ground must fall into crater instead of hovering in mid-air");

		// 2) Armor decal projection clamps onto real visible steel and rejects floating mid-air coordinates.
		VehicleAssetRegistry registry = new VehicleAssetRegistry();
		VehicleAssets abrams = registry.get("m1a2_sepv3_abrams");
		var restBones = com.sector0.client.model.VehicleRigSolver.solveHullLocalBones(
			abrams.geo(), abrams.spec(), com.sector0.client.model.VehicleRigSolver.RigPose.rest()
		);
		// Floating mid-air point 0.8 m above turret roof must be rejected (null).
		var midAir = Sector0WorldRenderer.projectDecalOntoVisualFace(
			abrams.geo(), abrams.spec(), restBones, "turret_shell",
			new Vector3f(0.0f, 3.25f, -0.3f), new Vector3f(0.0f, 1.0f, 0.0f),
			0.22f, 0.22f
		);
		assertEquals(null, midAir, "floating hit 0.8 m away from visual steel must return null instead of floating in air");

		// Valid turret cheek hit projects cleanly onto real visual steel with clamped half-extents.
		var cheekProj = Sector0WorldRenderer.projectDecalOntoVisualFace(
			abrams.geo(), abrams.spec(), restBones, "cheek_left",
			new Vector3f(-1.04f, 2.11f, -2.10f), new Vector3f(0.0f, 0.0f, -1.0f),
			0.22f, 0.22f
		);
		assertTrue(cheekProj != null && cheekProj.maxHalfU() <= 0.221f && cheekProj.maxHalfV() <= 0.221f,
			"valid armor face hit must project flush onto visual steel");
	}

	@Test
	void dynamicWreckAnchorsFitLowProfileRussianTanksAndUseNationDebrisTints() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		var abramsAnchors = Sector0ParticleEmitter.resolveWreckAnchors(assets.get("m1a2_sepv3_abrams").spec());
		var leoAnchors = Sector0ParticleEmitter.resolveWreckAnchors(assets.get("leopard_2a7v").spec());
		var t90Anchors = Sector0ParticleEmitter.resolveWreckAnchors(assets.get("t90m_proryv").spec());
		var t72Anchors = Sector0ParticleEmitter.resolveWreckAnchors(assets.get("t72b3").spec());
		var t55Anchors = Sector0ParticleEmitter.resolveWreckAnchors(assets.get("t55am").spec());

		// Russian low-profile turrets (roof ~32-34 u) must anchor hatch fire well below Abrams (39.8 u) / Leopard (41.7 u).
		assertTrue(t90Anchors.hatchGeo()[1] < 36.0f, "T-90M hatch fire must sit flush on low roof, got y=" + t90Anchors.hatchGeo()[1]);
		assertTrue(t72Anchors.hatchGeo()[1] < 36.0f, "T-72B3 hatch fire must sit flush on low roof, got y=" + t72Anchors.hatchGeo()[1]);
		assertTrue(t55Anchors.hatchGeo()[1] < 36.0f, "T-55AM hatch fire must sit flush on low roof, got y=" + t55Anchors.hatchGeo()[1]);
		assertTrue(abramsAnchors.hatchGeo()[1] > 38.5f);
		assertTrue(leoAnchors.hatchGeo()[1] > 40.5f);
		assertTrue(t55Anchors.engineDeckGeo()[2] < abramsAnchors.engineDeckGeo()[2] - 10.0f,
			"shorter T-55AM hull engine-deck smoke anchor must sit further forward than Abrams");

		// Nation-specific deco debris base armor tints.
		assertEquals(0xA89572, Sector0ParticleEmitter.nationArmorDebrisRgb(VehicleSpec.NationId.USA));
		assertEquals(0x556246, Sector0ParticleEmitter.nationArmorDebrisRgb(VehicleSpec.NationId.RU));
		assertEquals(0x58624C, Sector0ParticleEmitter.nationArmorDebrisRgb(VehicleSpec.NationId.DE));
	}

	@Test
	void muzzleBlastPoolRaisedCapsAndBackblastConeEmitFiniteVfx() {
		assertEquals(1800, MuzzleBlastPool.MAX_BILLBOARDS);
		assertEquals(800, MuzzleBlastPool.MAX_SPARKS);
		assertEquals(640, MuzzleBlastPool.MAX_DIRT_CLODS);
		assertEquals(32, MuzzleBlastPool.MAX_BLAST_FLASHES);
		assertEquals(16, MuzzleBlastPool.MAX_CRATER_SMOLDERS);
		assertEquals(64, MuzzleBlastPool.MAX_SHOCKWAVES);
		assertEquals(128, MuzzleBlastPool.MAX_MUZZLE_FLASHES);

		MuzzleBlastPool pool = new MuzzleBlastPool();
		// Non-finite origin is safely ignored.
		pool.spawnBackblast(Double.NaN, 66.0, 3.0, 0.0f, 0.0f, 1.0f, 18.0f, 28.0f, 1.0f);
		assertTrue(pool.isEmpty());

		pool.spawnBackblast(10.0, 66.0, 3.0, 0.0f, -0.15f, 1.0f, 18.0f, 28.0f, 1.0f);
		assertEquals(1, pool.muzzleFlashes().size(), "backblast must spawn rear flame core cone");
		assertEquals(0.0f, pool.muzzleFlashes().get(0).sideFinRadiusM(), 1e-6f,
			"MLRS backblast must not draw sideways tank muzzle-brake petals");
		assertTrue(pool.shockwaveRings().isEmpty(),
			"MLRS backblast must not spawn giant perpendicular tank shockwave ring");
		assertTrue(pool.customBillboards().size() >= 16,
			"backblast must spawn flame + dense dust/smoke cone billboards, got " + pool.customBillboards().size());
		assertTrue(pool.sparkStreaks().size() >= 16,
			"backblast must spawn glowing sparks, got " + pool.sparkStreaks().size());
		assertTrue(pool.dirtClods().size() >= 10,
			"backblast must spawn rear dirt clods, got " + pool.dirtClods().size());

		long additiveFlames = pool.customBillboards().stream().filter(MuzzleBlastPool.CustomBillboard::additive).count();
		long dustSmoke = pool.customBillboards().stream().filter(b -> !b.additive()).count();
		assertTrue(additiveFlames >= 4, "expected additive flame billboards in backblast core");
		assertTrue(dustSmoke >= 12, "expected dense dust/smoke cone billboards in backblast");

		for (var b : pool.customBillboards()) {
			assertTrue(Double.isFinite(b.x()) && Double.isFinite(b.y()) && Double.isFinite(b.z()));
			assertTrue(Float.isFinite(b.vx()) && Float.isFinite(b.vy()) && Float.isFinite(b.vz()));
			assertTrue(b.vz() > 0.0f, "backblast billboards must travel rearward along +Z, got vz=" + b.vz());
		}
		for (var s : pool.sparkStreaks()) {
			assertTrue(Double.isFinite(s.x()) && Double.isFinite(s.y()) && Double.isFinite(s.z()));
			assertTrue(s.vz() > 0.0f, "backblast sparks must travel rearward along +Z, got vz=" + s.vz());
		}
		for (var c : pool.dirtClods()) {
			assertTrue(Double.isFinite(c.x()) && Double.isFinite(c.y()) && Double.isFinite(c.z()));
			assertTrue(Float.isFinite(c.vx()) && Float.isFinite(c.vy()) && Float.isFinite(c.vz()));
		}

		for (int i = 0; i < 80; i++) {
			pool.step(0.05f);
		}
		assertTrue(pool.isEmpty(), "backblast VFX must expire cleanly within 4s");
	}

	@Test
	void semiPixelatedAtlasesHaveDistinctVariantsSeamlessScorchAndFullVfxCoverage() {
		// 1) 128x128 block decal atlas: 4 distinct BlastScorch + 4 distinct ShrapnelChips variants.
		int[] blockAtlas = DecalTextureAtlas.generateBlockDecalAtlasPixels();
		assertEquals(128 * 128, blockAtlas.length);
		assertEquals(32, DecalTextureAtlas.TILE_PX);
		assertEquals(128, DecalTextureAtlas.ATLAS_PX);
		int[][] scorchTiles = new int[4][];
		int[][] chipTiles = new int[4][];
		for (int v = 0; v < 4; v++) {
			scorchTiles[v] = extractTile(blockAtlas, 128, 32, v, 0);
			chipTiles[v] = extractTile(blockAtlas, 128, 32, v, 1);
			// Seamless soot must vary across the outer border ring (not a uniform centered circle).
			int minBorderA = 255;
			int maxBorderA = 0;
			for (int i = 0; i < 32; i++) {
				int aTop = (scorchTiles[v][i] >>> 24) & 0xFF;
				int aBot = (scorchTiles[v][31 * 32 + i] >>> 24) & 0xFF;
				int aL = (scorchTiles[v][i * 32] >>> 24) & 0xFF;
				int aR = (scorchTiles[v][i * 32 + 31] >>> 24) & 0xFF;
				minBorderA = Math.min(minBorderA, Math.min(Math.min(aTop, aBot), Math.min(aL, aR)));
				maxBorderA = Math.max(maxBorderA, Math.max(Math.max(aTop, aBot), Math.max(aL, aR)));
			}
			assertTrue(maxBorderA > minBorderA || v % 2 == 0, "scorch variant " + v + " should have organic irregular edges");
		}
		boolean anyEdgeBridging = false;
		for (int v = 0; v < 4; v++) {
			for (int i = 0; i < 32; i++) {
				if (((scorchTiles[v][i] >>> 24) & 0xFF) > 0 || ((scorchTiles[v][i * 32] >>> 24) & 0xFF) > 0) {
					anyEdgeBridging = true;
				}
			}
			for (int o = v + 1; o < 4; o++) {
				assertFalse(Arrays.equals(scorchTiles[v], scorchTiles[o]), "BlastScorch variants " + v + " and " + o + " must differ");
				assertFalse(Arrays.equals(chipTiles[v], chipTiles[o]), "ShrapnelChips variants " + v + " and " + o + " must differ");
			}
		}
		assertTrue(anyEdgeBridging, "at least one BlastScorch variant should softly bridge tile edges to prevent polka-dot gaps");

		// 2) 128x128 armor damage atlas: 3 KineticAp, 2 HEAT + 1 HE, 3 asymmetric Ricochet (+U > -U), 3 Autocannon.
		int[] armorAtlas = DecalTextureAtlas.generateArmorDamageAtlasPixels();
		assertEquals(128 * 128, armorAtlas.length);
		assertEquals(128, DecalTextureAtlas.ARMOR_ATLAS_PX);
		int[][] apTiles = new int[3][];
		int[][] ricTiles = new int[3][];
		int[][] acTiles = new int[3][];
		for (int v = 0; v < 3; v++) {
			apTiles[v] = extractTile(armorAtlas, 128, 32, v, 0);
			ricTiles[v] = extractTile(armorAtlas, 128, 32, v, 2);
			acTiles[v] = extractTile(armorAtlas, 128, 32, v, 3);
			assertEquals(0, (apTiles[v][0] >>> 24) & 0xFF, "AP tile corner must be transparent");
			assertEquals(0, (ricTiles[v][0] >>> 24) & 0xFF, "Ricochet tile corner must be transparent");
			assertEquals(0, (acTiles[v][0] >>> 24) & 0xFF, "Autocannon tile corner must be transparent");
			int centerPx = apTiles[v][16 * 32 + 16];
			assertEquals(0xFF, (centerPx >>> 24) & 0xFF, "AP penetration bore center must be opaque");
			assertTrue(((centerPx >>> 16) & 0xFF) < 16, "AP penetration bore center must be deep black");

			// Verify forward-biased ricochet asymmetry (+U half brighter/wider than -U entry half).
			long negMass = 0L;
			long posMass = 0L;
			for (int py = 0; py < 32; py++) {
				for (int px = 0; px < 32; px++) {
					int argb = ricTiles[v][py * 32 + px];
					int a = (argb >>> 24) & 0xFF;
					int lum = (argb >>> 16) & 0xFF;
					if (px < 15) {
						negMass += (long) a * lum;
					} else if (px >= 17) {
						posMass += (long) a * lum;
					}
				}
			}
			assertTrue(posMass > negMass, "ricochet variant " + v + " must have wider/brighter +U exit burr than -U entry");
		}
		for (int v = 0; v < 3; v++) {
			for (int o = v + 1; o < 3; o++) {
				assertFalse(Arrays.equals(apTiles[v], apTiles[o]), "KineticAp variants must differ");
				assertFalse(Arrays.equals(ricTiles[v], ricTiles[o]), "Ricochet variants must differ");
				assertFalse(Arrays.equals(acTiles[v], acTiles[o]), "Autocannon variants must differ");
			}
		}
		int[] heat0 = extractTile(armorAtlas, 128, 32, 0, 1);
		int[] heat1 = extractTile(armorAtlas, 128, 32, 1, 1);
		assertFalse(Arrays.equals(heat0, heat1), "HEAT variants must differ");
		assertEquals(0xFF, (heat0[16 * 32 + 16] >>> 24) & 0xFF, "HEAT pinhole center must be opaque");
		assertTrue(((heat0[16 * 32 + 16] >>> 16) & 0xFF) < 16, "HEAT pinhole center must be pitch black");

		// Distinct UV bounds per shell style & hot-rim helpers.
		assertFalse(Arrays.equals(
			DecalTextureAtlas.armorDecalUvBounds(VehicleHitDecal.SHELL_STYLE_KINETIC_AP, ImpactKind.PENETRATION, 0),
			DecalTextureAtlas.armorDecalUvBounds(VehicleHitDecal.SHELL_STYLE_HEAT, ImpactKind.PENETRATION, 0)
		));
		assertFalse(Arrays.equals(
			DecalTextureAtlas.armorHotRimUvBounds(VehicleHitDecal.SHELL_STYLE_KINETIC_AP, ImpactKind.PENETRATION),
			DecalTextureAtlas.armorHotRimUvBounds(VehicleHitDecal.SHELL_STYLE_KINETIC_AP, ImpactKind.RICOCHET)
		));

		// 3) 128x128 VFX sprite atlas covering all 16 SpriteKind entries (rows 0..3).
		int[] vfxAtlas = DecalTextureAtlas.generateVfxSpriteAtlasPixels();
		assertEquals(128 * 128, vfxAtlas.length);
		assertEquals(16, SpriteKind.values().length);
		for (SpriteKind kind : SpriteKind.values()) {
			float[] uv = DecalTextureAtlas.vfxUvBounds(kind);
			int tx = Math.round(uv[0] * 4.0f);
			int ty = Math.round(uv[1] * 4.0f);
			int[] tile = extractTile(vfxAtlas, 128, 32, tx, ty);
			assertEquals(0, (tile[0] >>> 24) & 0xFF, "VFX sprite " + kind + " corner must be transparent");
			int visible = 0;
			for (int px : tile) {
				if (((px >>> 24) & 0xFF) >= 32) {
					visible++;
				}
			}
			assertTrue(visible >= 40, "VFX sprite " + kind + " must have >= 40 visible pixels, got " + visible);
		}

		// 4) Block decal variant/rotation hash produces all 4 variants and multiple rotations across a 6x6 floor patch.
		Set<Integer> variants = new HashSet<>();
		Set<Integer> rots = new HashSet<>();
		for (int bx = 0; bx <= 5; bx++) {
			for (int bz = 0; bz <= 5; bz++) {
				variants.add(Sector0VfxRenderer.computeBlockDecalVariant(bx, -63, bz, 1));
				rots.add(Sector0VfxRenderer.computeBlockDecalRotSteps(bx, -63, bz, 1));
			}
		}
		assertEquals(4, variants.size(), "expected all 4 block decal variants across 6x6 patch");
		assertTrue(rots.size() >= 3, "expected varied decal rotations across 6x6 patch, got " + rots.size());
	}

	@Test
	void blastVisualScaleAndMultiPhaseArchetypesDifferByYieldAndTarget() {
		float sHeat = Sector0ParticleEmitter.computeBlastVisualScale(1.6f);
		float s155 = Sector0ParticleEmitter.computeBlastVisualScale(11.3f);
		float sHimars = Sector0ParticleEmitter.computeBlastVisualScale(23.0f);
		assertTrue(sHeat >= 0.55f && sHeat < s155 && s155 < sHimars && sHimars <= 2.45f,
			"expected monotonic blast scale in [0.55, 2.45]: " + sHeat + ", " + s155 + ", " + sHimars);
		assertEquals(0.55f, Sector0ParticleEmitter.computeBlastVisualScale(0.01f), 1e-4f);
		assertEquals(2.45f, Sector0ParticleEmitter.computeBlastVisualScale(500.0f), 1e-4f);

		// 1) 155mm HE terrain impact -> BlastFlash >= 70m, SHOCK_DOME, EJECTA_PLUME, lingering SMOKE >= 8s, DirtClods, CraterSmolder -> WISP.
		MuzzleBlastPool terrainPool = new MuzzleBlastPool();
		ProjectileImpact heGround = new ProjectileImpact(
			1001, new double[] {0.0, -60.0, -25.0}, new float[] {0f, 1f, 0f},
			ImpactKind.TERRAIN_BLAST, Optional.empty(), new float[] {0f, -0.7f, -0.714f}, 155.0f, 11.3f
		);
		Sector0ParticleEmitter.emitImpactVfxForTest(terrainPool, heGround, false, 25.0, FLAT_FLOOR_Y_NEG60);
		assertTrue(terrainPool.blastFlashes().stream().anyMatch(f -> f.rangeM() >= 70.0f),
			"155mm HE must spawn BlastFlash with range >= 70m");
		assertTrue(terrainPool.customBillboards().stream().anyMatch(b -> b.spriteKind() == SpriteKind.SHOCK_DOME),
			"155mm HE must spawn SHOCK_DOME");
		assertTrue(terrainPool.customBillboards().stream().anyMatch(b -> b.spriteKind() == SpriteKind.EJECTA_PLUME),
			"155mm HE terrain impact must spawn EJECTA_PLUME");
		assertTrue(terrainPool.customBillboards().stream().anyMatch(b -> b.spriteKind() == SpriteKind.SMOKE && b.lifetimeS() >= 8.0f),
			"155mm HE must spawn lingering SMOKE >= 8s");
		assertFalse(terrainPool.dirtClods().isEmpty(), "155mm HE terrain impact must spawn DirtClods");
		assertTrue(terrainPool.craterSmolderCount() >= 1, "155mm HE terrain impact must spawn CraterSmolder");
		long wispsBefore = terrainPool.customBillboards().stream().filter(b -> b.spriteKind() == SpriteKind.WISP).count();
		for (int i = 0; i < 20; i++) {
			terrainPool.step(0.05f, FLAT_FLOOR_Y_NEG60);
		}
		long wispsAfter = terrainPool.customBillboards().stream().filter(b -> b.spriteKind() == SpriteKind.WISP).count();
		assertTrue(wispsAfter > wispsBefore, "CraterSmolder must emit WISP billboards over 1.0 s");

		// 2) Direct 155mm HE hit on vehicle -> BlastFlash, SHOCK_DOME, FIRE, SMOKE >= 6s, 0 EJECTA_PLUME, 0 CraterSmolder.
		MuzzleBlastPool vehPool = new MuzzleBlastPool();
		ProjectileImpact heVeh = new ProjectileImpact(
			1002, new double[] {0.0, -58.5, -25.0}, new float[] {0f, 0f, 1f},
			ImpactKind.PENETRATION, Optional.of(1), new float[] {0f, -0.2f, -0.98f}, 155.0f, 11.3f
		);
		Sector0ParticleEmitter.emitImpactVfxForTest(vehPool, heVeh, false, 25.0, FLAT_FLOOR_Y_NEG60);
		assertFalse(vehPool.blastFlashes().isEmpty(), "direct 155mm HE on armor must spawn BlastFlash");
		assertTrue(vehPool.customBillboards().stream().anyMatch(b -> b.spriteKind() == SpriteKind.SHOCK_DOME));
		assertTrue(vehPool.customBillboards().stream().anyMatch(b -> b.spriteKind() == SpriteKind.FIRE));
		assertTrue(vehPool.customBillboards().stream().anyMatch(b -> b.spriteKind() == SpriteKind.SMOKE && b.lifetimeS() >= 6.0f));
		assertEquals(0, vehPool.customBillboards().stream().filter(b -> b.spriteKind() == SpriteKind.EJECTA_PLUME).count(),
			"direct vehicle hit must NOT spawn soil EJECTA_PLUME");
		assertEquals(0, vehPool.craterSmolderCount(), "direct vehicle hit must NOT spawn CraterSmolder");

		// 3) Kinetic 120mm APFSDS hitting dirt -> EJECTA_PLUME + DirtClods, 0 FIRE, 0 BlastFlash.
		MuzzleBlastPool apPool = new MuzzleBlastPool();
		ProjectileImpact apDirt = new ProjectileImpact(
			1003, new double[] {0.0, -60.0, -25.0}, new float[] {0f, 1f, 0f},
			ImpactKind.NON_PENETRATION, Optional.empty(), new float[] {0f, -0.15f, -0.988f}, 120.0f, 0.0f
		);
		Sector0ParticleEmitter.emitImpactVfxForTest(apPool, apDirt, false, 25.0, FLAT_FLOOR_Y_NEG60);
		assertTrue(apPool.customBillboards().stream().anyMatch(b -> b.spriteKind() == SpriteKind.EJECTA_PLUME),
			"120mm APFSDS terrain impact must spawn tall dirt EJECTA_PLUME");
		assertFalse(apPool.dirtClods().isEmpty(), "120mm APFSDS terrain impact must spawn DirtClods");
		assertEquals(0, apPool.customBillboards().stream().filter(b -> b.spriteKind() == SpriteKind.FIRE).count(),
			"kinetic APFSDS must spawn 0 FIRE billboards");
		assertTrue(apPool.blastFlashes().isEmpty(), "kinetic APFSDS must spawn 0 BlastFlash lights");
	}

	@Test
	void ricochetSparksConcentrateAlongGrazingTangentAndSurviveDegenerateInDir() {
		MuzzleBlastPool pool = new MuzzleBlastPool();
		ProjectileImpact ric = new ProjectileImpact(
			2001, new double[] {0.0, -58.5, -15.0}, new float[] {0f, 1f, 0f},
			ImpactKind.RICOCHET, Optional.of(2), new float[] {0.966f, -0.259f, 0f}, 120.0f, 0.0f
		);
		Sector0ParticleEmitter.emitImpactVfxForTest(pool, ric, false, 15.0, FLAT_FLOOR_Y_NEG60);
		assertFalse(pool.sparkStreaks().isEmpty(), "ricochet must spawn directional sparks");
		double dotSum = 0.0;
		for (var sp : pool.sparkStreaks()) {
			double len = Math.sqrt(sp.vx() * sp.vx() + sp.vy() * sp.vy() + sp.vz() * sp.vz());
			assertTrue(Double.isFinite(len) && len > 1e-3);
			dotSum += sp.vx() / len;
		}
		double avgDot = dotSum / pool.sparkStreaks().size();
		assertTrue(avgDot > 0.65, "ricochet sparks must concentrate along +X grazing tangent, avgDot=" + avgDot);
		assertTrue(pool.blastFlashes().stream().anyMatch(f -> f.rangeM() <= 18.0f),
			"ricochet must spawn brief compact BlastFlash (range <= 18m)");

		// Review Focus #3: degenerate inDir=[0,0,0] must produce finite spark velocities and zero NaNs.
		MuzzleBlastPool degenPool = new MuzzleBlastPool();
		degenPool.spawnDirectionalImpactSparks(0, -58.5, -15, 0, 1, 0, 0, 0, 0, ImpactKind.RICOCHET, 1.0f, 1.0f);
		assertFalse(degenPool.sparkStreaks().isEmpty());
		for (var sp : degenPool.sparkStreaks()) {
			assertTrue(Float.isFinite(sp.vx()) && Float.isFinite(sp.vy()) && Float.isFinite(sp.vz()));
		}
	}

	@Test
	void blastFlashTwoStageDecayTransitionsFromWhitePeakToWarmOrangeTail() {
		MuzzleBlastPool pool = new MuzzleBlastPool();
		pool.spawnBlastFlash(0.0, -59.0, -20.0, 75.0f, 4.0f, 0.24f);
		assertEquals(1, pool.blastFlashes().size());
		pool.step(0.02f);
		MuzzleBlastPool.BlastFlash f = pool.blastFlashes().getFirst();
		assertTrue(f.currentB(0.0f) > 0.55f, "early flash peak must be bright white-gold, B=" + f.currentB(0.0f));
		pool.step(0.14f);
		assertTrue(f.currentR(0.0f) > f.currentG(0.0f) && f.currentG(0.0f) > f.currentB(0.0f),
			"late flash tail must shift to warm orange-red: R=" + f.currentR(0.0f) + " G=" + f.currentG(0.0f) + " B=" + f.currentB(0.0f));
		assertTrue(f.currentIntensity(0.0f) < 4.0f * 0.4f,
			"late flash intensity must drop below 40% peak, got " + f.currentIntensity(0.0f));
	}

	@Test
	void grad40RocketSalvoRespectsAdaptiveLodAndPoolCaps() {
		// Review Focus #4: 40 consecutive BM-21 Grad (6.4 kg) impacts at 40 m stay within caps and preserve flash + smoke.
		MuzzleBlastPool pool = new MuzzleBlastPool();
		boolean droppedBelowHalf = false;
		for (int i = 0; i < 40; i++) {
			ProjectileImpact rocket = new ProjectileImpact(
				3000 + i,
				new double[] {(i % 8) * 3.0 - 12.0, -60.0, -40.0 - (i / 8) * 3.0},
				new float[] {0f, 1f, 0f},
				ImpactKind.TERRAIN_BLAST, Optional.empty(),
				new float[] {0f, -0.82f, -0.57f}, 122.0f, 6.4f
			);
			Sector0ParticleEmitter.emitImpactVfxForTest(pool, rocket, false, 40.0, FLAT_FLOOR_Y_NEG60);
			if (pool.customBillboards().size() > MuzzleBlastPool.MAX_BILLBOARDS / 2
				&& pool.computeAdaptiveBudgetScale(40.0) < 0.5f) {
				droppedBelowHalf = true;
			}
			assertTrue(pool.customBillboards().size() <= MuzzleBlastPool.MAX_BILLBOARDS);
			assertTrue(pool.blastFlashes().size() <= MuzzleBlastPool.MAX_BLAST_FLASHES);
			assertTrue(pool.dirtClods().size() <= MuzzleBlastPool.MAX_DIRT_CLODS);
			assertTrue(pool.sparkStreaks().size() <= MuzzleBlastPool.MAX_SPARKS);
		}
		assertTrue(droppedBelowHalf, "adaptive budget scale must drop < 0.5 once billboard pool exceeds 50%");
		assertFalse(pool.blastFlashes().isEmpty(), "salvo impacts must preserve BlastFlash lights");
		assertTrue(pool.customBillboards().stream().anyMatch(b -> b.spriteKind() == SpriteKind.SMOKE),
			"salvo impacts must preserve rising SMOKE plumes");

		// Far distance LOD: at 220 m budgetScale <= 0.36 and 0 DirtClods spawned.
		MuzzleBlastPool farPool = new MuzzleBlastPool();
		assertTrue(farPool.computeAdaptiveBudgetScale(220.0) <= 0.36f,
			"220m distance budgetScale must be <= 0.36, got " + farPool.computeAdaptiveBudgetScale(220.0));
		ProjectileImpact farRocket = new ProjectileImpact(
			3999, new double[] {0.0, -60.0, -220.0}, new float[] {0f, 1f, 0f},
			ImpactKind.TERRAIN_BLAST, Optional.empty(), new float[] {0f, -0.8f, -0.6f}, 122.0f, 6.4f
		);
		Sector0ParticleEmitter.emitImpactVfxForTest(farPool, farRocket, false, 220.0, FLAT_FLOOR_Y_NEG60);
		assertTrue(farPool.dirtClods().isEmpty(), "220m far explosion must spawn 0 DirtClods");
		assertTrue(farPool.sparkStreaks().isEmpty(), "220m far explosion must spawn 0 SparkStreaks");
	}

	@Test
	void craterSmolderResettlesOntoExcavatedFloorAndSparksRespectTerrainAndExplosiveArmorHits() {
		// 1) CraterSmolder spawned on pre-crater top (y=-60) resettles onto excavated floor (y=-62) and emits wisps;
		//    prunes only if void (> 6 blocks empty).
		final int[] floorTopY = {-60};
		SolidBlockQuery dynamicCraterFloor = (bx, by, bz) -> by < floorTopY[0];
		MuzzleBlastPool smolderPool = new MuzzleBlastPool();
		smolderPool.spawnCraterSmolder(0.5, -59.95, 0.5, 2.0f, 5.0f);
		// Excavate 2 blocks on tick 1 before first wisp emission (0.22 s).
		floorTopY[0] = -62;
		for (int i = 0; i < 12; i++) {
			smolderPool.step(0.05f, dynamicCraterFloor);
		}
		assertEquals(1, smolderPool.craterSmolderCount(), "CraterSmolder must resettle onto newly excavated crater bottom");
		var wisps = smolderPool.customBillboards().stream()
			.filter(b -> b.spriteKind() == SpriteKind.WISP)
			.toList();
		assertFalse(wisps.isEmpty(), "resettled CraterSmolder must emit rising WISP puffs");
		assertTrue(wisps.stream().allMatch(w -> w.y() < -60.5),
			"resettled CraterSmolder wisps must originate near excavated floor y=-62");
		// Void below > 6 blocks prunes the smolder immediately.
		floorTopY[0] = -80;
		smolderPool.step(0.05f, dynamicCraterFloor);
		assertEquals(0, smolderPool.craterSmolderCount(), "CraterSmolder over deep void must be pruned");

		// 2) Soft-dirt kinetic APFSDS strike spawns ZERO sparks; sparkable stone spawns sparks within 96 m.
		MuzzleBlastPool dirtPool = new MuzzleBlastPool();
		ProjectileImpact apDirt = new ProjectileImpact(
			4001, new double[] {0.0, -60.0, -25.0}, new float[] {0f, 1f, 0f},
			ImpactKind.NON_PENETRATION, Optional.empty(), new float[] {0f, -0.3f, -0.95f}, 120.0f, 0.0f
		);
		Sector0ParticleEmitter.emitImpactVfxForTest(dirtPool, apDirt, false, 25.0, FLAT_FLOOR_Y_NEG60);
		assertTrue(dirtPool.sparkStreaks().isEmpty(), "soft dirt kinetic impact must spawn 0 sparks");

		// 3) Direct 155 mm HE NON_PENETRATION on heavy armor spawns full warhead spark shower (>= 18), not weak 10.
		MuzzleBlastPool armorHePool = new MuzzleBlastPool();
		ProjectileImpact heArmorNonPen = new ProjectileImpact(
			4002, new double[] {0.0, -58.5, -25.0}, new float[] {0f, 0.2f, 0.98f},
			ImpactKind.NON_PENETRATION, Optional.of(1), new float[] {0f, -0.1f, -0.99f}, 155.0f, 11.3f
		);
		Sector0ParticleEmitter.emitImpactVfxForTest(armorHePool, heArmorNonPen, false, 25.0, FLAT_FLOOR_Y_NEG60);
		assertTrue(armorHePool.sparkStreaks().size() >= 18,
			"155mm HE NON_PENETRATION on armor must spawn warhead-scaled sparks (>= 18), got "
				+ armorHePool.sparkStreaks().size());
	}

	@Test
	void craterExcavationPrunesOverhangingMarksAndDropsRestingLimbsAndGibs() {
		// 1) TrackMark & BloodDecal whose center stays on a rim block while one corner overhangs empty crater air
		//    must be pruned immediately, while a decal sitting inside a recessed crater floor persists.
		MuzzleBlastPool pool = new MuzzleBlastPool();
		pool.spawnTrackMark(2.75, -59.98, 2.5, 0.0f, 0.62f, 1.10f, 0x362617, 0.74f, 30.0f);
		pool.spawnBloodSplatter(2.75, -59.98, 6.5, 0.0f, 0.70f, 0.70f, 0.90f);
		// Recessed crater floor at y=-62 surrounded by higher walls at x!=10 or z!=10 still has solid blocks at y=-63.
		pool.spawnBloodSplatter(10.5, -61.98, 10.5, 0.0f, 0.80f, 0.80f, 0.90f);

		com.sector0.client.state.DetachedTurretSim.SolidBlockQuery craterEdgeWorld = (bx, by, bz) -> {
			if (bx == 10 && bz == 10) {
				return by < -62;
			}
			if (bx >= 3 && bx <= 4) {
				return by < -63;
			}
			return by < -60;
		};
		pool.step(0.05f, craterEdgeWorld);
		assertEquals(0, pool.trackMarks().size(), "track mark overhanging crater drop-off must be pruned");
		assertEquals(1, pool.bloodDecals().size(),
			"overhanging rim blood decal must be pruned while recessed crater-floor blood decal persists");
		assertEquals(10.5, pool.bloodDecals().getFirst().x(), 1e-4);

		// 2) Resting RagdollNpcManager detached limbs and gibs wake up and fall into a newly carved 3-block deep crater.
		ClientWorldState world = new ClientWorldState();
		RagdollNpcManager mgr = new RagdollNpcManager();
		MuzzleBlastPool goreVfx = new MuzzleBlastPool();
		int tornMask = RagdollNpcManager.BIT_THORAX | RagdollNpcManager.BIT_STOMACH
			| RagdollNpcManager.BIT_LEFT_ARM | RagdollNpcManager.BIT_RIGHT_LEG;
		world.apply(new RagdollNpcBatch(List.of(new RagdollNpcEntry(
			77, new double[] {0.0, -60.0, 0.0}, new float[3],
			0.0f, NpcPosture.DEAD_TORN_OPEN, 0.0f, 1.0f, tornMask,
			new float[] {0.2f, 1.2f, -1.5f}, 1
		))), 1000L);
		for (int i = 0; i < 80; i++) {
			mgr.tick(0.05f, world, FLAT_FLOOR_Y_NEG60, goreVfx);
		}
		TrackedNpc npc = mgr.npc(77).orElseThrow();
		assertFalse(npc.detachedLimbs().isEmpty());
		assertFalse(npc.gibs().isEmpty());
		assertTrue(npc.detachedLimbs().stream().allMatch(RagdollNpcManager.DetachedLimb::resting),
			"detached limbs must settle to resting=true on flat y=-60 before cratering");
		assertTrue(npc.gibs().stream().allMatch(RagdollNpcManager.GibParticle::resting),
			"gibs must settle to resting=true on flat y=-60 before cratering");

		// Excavate a 3-block-deep MLRS crater everywhere down to y=-63 and step for 2.5s.
		com.sector0.client.state.DetachedTurretSim.SolidBlockQuery deepCrater = (bx, by, bz) -> by < -63;
		for (int i = 0; i < 50; i++) {
			mgr.tick(0.05f, world, deepCrater, goreVfx);
		}
		for (RagdollNpcManager.DetachedLimb dl : npc.detachedLimbs()) {
			assertTrue(dl.y() < -62.4,
				"previously resting detached limb must wake up and fall onto y=-63 crater floor, got y=" + dl.y());
		}
		for (RagdollNpcManager.GibParticle g : npc.gibs()) {
			assertTrue(g.y() < -62.5,
				"previously resting gib cube must wake up and fall onto y=-63 crater floor, got y=" + g.y());
		}
	}

	private static int[] extractTile(int[] atlas, int atlasPx, int tilePx, int tx, int ty) {
		int[] tile = new int[tilePx * tilePx];
		int x0 = tx * tilePx;
		int y0 = ty * tilePx;
		for (int y = 0; y < tilePx; y++) {
			System.arraycopy(atlas, (y0 + y) * atlasPx + x0, tile, y * tilePx, tilePx);
		}
		return tile;
	}

	private static void assertOutwardCcwCasingQuads(List<CasingQuad> quads) {
		for (CasingQuad q : quads) {
			Vector3f e1 = new Vector3f(q.x1() - q.x0(), q.y1() - q.y0(), q.z1() - q.z0());
			Vector3f e2 = new Vector3f(q.x2() - q.x0(), q.y2() - q.y0(), q.z2() - q.z0());
			Vector3f cross = e1.cross(e2, new Vector3f());
			assertTrue(cross.lengthSquared() > 1e-12f, "degenerate casing quad");
			cross.normalize();
			Vector3f n = new Vector3f(q.nx(), q.ny(), q.nz()).normalize();
			assertTrue(cross.dot(n) > 0.90f, "casing quad must have outward CCW winding, dot=" + cross.dot(n));
		}
	}
}

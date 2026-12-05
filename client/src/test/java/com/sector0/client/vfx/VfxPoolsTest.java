package com.sector0.client.vfx;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertSame;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.renderpearl.api.pipeline.CompareOp;
import com.sector0.client.protocol.Sector0Messages.BlockDecalEntry;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.CorpseRagdoll;
import com.sector0.client.protocol.Sector0Messages.DecalKind;
import com.sector0.client.protocol.Sector0Messages.DismembermentKind;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import com.sector0.client.vfx.CorpseRagdollPool.LimbKind;
import com.sector0.client.vfx.CorpseRagdollPool.LimbPart;
import com.sector0.client.vfx.CorpseRagdollPool.RagdollInstance;
import com.sector0.client.vfx.ShellCasingPool.ShellCasing;
import java.util.HashSet;
import java.util.Optional;
import java.util.Set;
import net.minecraft.client.renderer.oit.OitStage;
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
	void corpseRagdollHandlesIntactZoneDestroyedAndFullBlastScatter() {
		CorpseRagdollPool pool = new CorpseRagdollPool();
		assertEquals(64, CorpseRagdollPool.MAX_RAGDOLLS);
		assertEquals(45.0f, CorpseRagdollPool.LIFETIME_S);

		Optional<BlockDecalEntry> noDecal = pool.spawn(new CorpseRagdoll(
			1,
			new double[] {0.0, -60.0, 0.0},
			new float[] {1.0f, 2.5f, 0.0f},
			DismembermentKind.INTACT_RAGDOLL,
			Optional.empty(),
			false
		));
		assertTrue(noDecal.isEmpty());
		RagdollInstance intact = pool.active().get(0);
		assertEquals(6, intact.limbs().size());
		assertTrue(intact.gibs().isEmpty());

		Optional<BlockDecalEntry> bloodDecal = pool.spawn(new CorpseRagdoll(
			2,
			new double[] {5.5, -60.0, 3.2},
			new float[] {0.5f, 1.5f, 0.0f},
			DismembermentKind.ZONE_DESTROYED,
			Optional.of(BodyZone.HEAD),
			true
		));
		assertTrue(bloodDecal.isPresent());
		assertEquals(DecalKind.BLOOD_POOL, bloodDecal.get().kind());
		assertEquals(1, bloodDecal.get().face());
		assertEquals(5, bloodDecal.get().pos()[0]);
		assertEquals(-61, bloodDecal.get().pos()[1]);
		assertEquals(3, bloodDecal.get().pos()[2]);

		RagdollInstance decapitated = pool.active().get(1);
		assertEquals(5, decapitated.limbs().size());
		assertFalse(decapitated.limbs().stream().anyMatch(l -> l.kind() == LimbKind.HEAD));
		assertTrue(decapitated.gibs().size() >= 8);

		pool.spawn(new CorpseRagdoll(
			3,
			new double[] {10.0, -60.0, 0.0},
			new float[] {0.0f, 4.0f, 0.0f},
			DismembermentKind.FULL_BLAST_SCATTER,
			Optional.empty(),
			false
		));
		RagdollInstance scattered = pool.active().get(2);
		assertEquals(6, scattered.limbs().size());
		assertTrue(scattered.limbs().stream().allMatch(LimbPart::detached));
		assertTrue(scattered.gibs().size() >= 16);

		Set<String> distinctVelKeys = new HashSet<>();
		for (LimbPart limb : scattered.limbs()) {
			distinctVelKeys.add(Math.round(limb.vx() * 100) + "," + Math.round(limb.vz() * 100));
		}
		assertTrue(distinctVelKeys.size() > 1, "expected scattered limbs to have diverging velocities");

		float dt = 0.05f;
		float elapsed = 0.0f;
		for (int i = 0; i < 40; i++) {
			pool.step(dt, FLAT_FLOOR_Y_NEG60);
			elapsed += dt;
		}
		for (RagdollInstance r : pool.active()) {
			for (LimbPart limb : r.limbs()) {
				assertTrue(limb.y() >= -60.0, "limb below floor: " + limb.y());
			}
			for (CorpseRagdollPool.GibCube gib : r.gibs()) {
				assertTrue(gib.y() >= -60.0, "gib below floor: " + gib.y());
			}
		}

		for (int i = 0; i < 70; i++) {
			pool.spawn(new CorpseRagdoll(
				100 + i,
				new double[] {i, -60.0, 0.0},
				new float[] {0.0f, 1.0f, 0.0f},
				DismembermentKind.INTACT_RAGDOLL,
				Optional.empty(),
				false
			));
		}
		assertEquals(64, pool.active().size());

		for (float t = 0.0f; t < 45.1f; t += dt) {
			pool.step(dt, FLAT_FLOOR_Y_NEG60);
		}
		assertTrue(pool.active().isEmpty(), "expected ragdolls to despawn after 45.1s");
	}

	@Test
	void scatteredHeadReachesAndStaysAtRestAndIntactHeadSitsFlushAboveTorso() {
		CorpseRagdollPool pool = new CorpseRagdollPool();
		pool.spawn(new CorpseRagdoll(
			10,
			new double[] {0.0, -60.0, 0.0},
			new float[] {0.0f, 0.0f, 0.0f},
			DismembermentKind.INTACT_RAGDOLL,
			Optional.empty(),
			false
		));
		RagdollInstance intact = pool.active().get(0);
		LimbPart intactHead = intact.limbs().stream()
			.filter(l -> l.kind() == LimbKind.HEAD)
			.findFirst()
			.orElseThrow();
		LimbPart intactTorso = intact.limbs().stream()
			.filter(l -> l.kind() == LimbKind.TORSO)
			.findFirst()
			.orElseThrow();
		double headBottom = intactHead.y() - intactHead.sizeY() * 0.5;
		double torsoTop = intactTorso.y() + intactTorso.sizeY() * 0.5;
		assertEquals(torsoTop, headBottom, 1e-5, "intact HEAD must sit flush atop TORSO without overlap");

		pool.spawn(new CorpseRagdoll(
			11,
			new double[] {4.0, -60.0, 0.0},
			new float[] {0.0f, 2.0f, 0.0f},
			DismembermentKind.FULL_BLAST_SCATTER,
			Optional.empty(),
			false
		));
		LimbPart scatteredHead = pool.active().get(1).limbs().stream()
			.filter(l -> l.kind() == LimbKind.HEAD)
			.findFirst()
			.orElseThrow();
		float dt = 0.05f;
		boolean reachedRest = false;
		for (int i = 0; i < 200; i++) {
			pool.step(dt, FLAT_FLOOR_Y_NEG60);
			if (scatteredHead.resting()) {
				reachedRest = true;
				break;
			}
		}
		assertTrue(reachedRest, "scattered HEAD must reach resting=true on flat ground");
		double restedY = scatteredHead.y();
		for (int i = 0; i < 10; i++) {
			pool.step(dt, FLAT_FLOOR_Y_NEG60);
			assertTrue(scatteredHead.resting(), "scattered HEAD must remain resting on tick " + i);
			assertEquals(restedY, scatteredHead.y(), 1e-6);
		}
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
	}
}

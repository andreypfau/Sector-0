package com.sector0.client.vfx;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.mojang.blaze3d.vertex.VertexConsumer;
import com.mojang.renderpearl.api.textures.FilterMode;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.FiberFilamentSync;
import com.sector0.client.protocol.Sector0Messages.FuelFirePatchEntry;
import com.sector0.client.protocol.Sector0Messages.FuelFirePatchSync;
import com.sector0.client.protocol.Sector0Messages.GrenadeEvent;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.ProjectileImpact;
import com.sector0.client.protocol.Sector0Messages.ProjectileSpawn;
import com.sector0.client.protocol.Sector0Messages.UavDespawn;
import com.sector0.client.protocol.Sector0Messages.UavDropProjectile;
import com.sector0.client.protocol.Sector0Messages.UavSpawn;
import com.sector0.client.protocol.Sector0Messages.VehicleSpawn;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.render.Sector0ShaderBridge;
import com.sector0.client.render.Sector0ShaderConfig;
import com.sector0.client.render.Sector0ShaderConfig.ShaderTier;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import com.sector0.client.uav.FiberFilamentRenderer;
import com.sector0.client.vfx.MuzzleBlastPool.BlastFlash;
import com.sector0.client.vfx.MuzzleBlastPool.CustomBillboard;
import com.sector0.client.vfx.MuzzleBlastPool.SpriteKind;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.List;
import java.util.Optional;
import java.util.Set;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix4f;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;

final class UavVfxAndFiberTest {
	private static final SolidBlockQuery FLAT_FLOOR_Y_64 = (x, y, z) -> y < 64;

	@Test
	void decalAtlasHas16DistinctNearestPixelArtTilesInRows0To3() {
		assertEquals(FilterMode.NEAREST, DecalTextureAtlas.vfxSpriteAtlasFilterMode());

		SpriteKind[] expectedKinds = {
			SpriteKind.SMOKE,
			SpriteKind.EJECTA_CLUMP,
			SpriteKind.FIRE,
			SpriteKind.FLASH,
			SpriteKind.SHOCKWAVE,
			SpriteKind.SHOCK_DOME,
			SpriteKind.EJECTA_PLUME,
			SpriteKind.WISP,
			SpriteKind.PIXEL_FLASH,
			SpriteKind.AIRBURST_STAR,
			SpriteKind.SHAPED_JET,
			SpriteKind.FRAG_SPARK,
			SpriteKind.VOXEL_FLAME,
			SpriteKind.PROP_DUST,
			SpriteKind.EW_PULSE,
			SpriteKind.RATO_PLUME
		};
		assertEquals(16, SpriteKind.values().length);

		int[] atlas = DecalTextureAtlas.generateVfxSpriteAtlasPixels();
		assertEquals(128 * 128, atlas.length);

		Set<Integer> seenSlotIndices = new HashSet<>();
		List<int[]> extractedTiles = new ArrayList<>(16);
		for (SpriteKind kind : expectedKinds) {
			float[] uv = DecalTextureAtlas.vfxUvBounds(kind);
			assertNotNull(uv);
			assertEquals(4, uv.length);
			int tx = Math.round(uv[0] * 4.0f);
			int ty = Math.round(uv[1] * 4.0f);
			int slotIdx = ty * 4 + tx;
			assertTrue(tx >= 0 && tx < 4 && ty >= 0 && ty < 4, "UV tile out of 4x4 atlas for " + kind);
			assertTrue(seenSlotIndices.add(slotIdx), "duplicate UV tile index " + slotIdx + " for " + kind);
			assertEquals((tx + 1) * 0.25f, uv[2], 1e-5f);
			assertEquals((ty + 1) * 0.25f, uv[3], 1e-5f);

			int[] tile = extractTile(atlas, 128, 32, tx, ty);
			assertEquals(0, (tile[0] >>> 24) & 0xFF, "top-left corner must stay transparent for " + kind);
			int visible = 0;
			for (int argb : tile) {
				if (((argb >>> 24) & 0xFF) >= 32) {
					visible++;
				}
			}
			assertTrue(visible >= 40, "expected >= 40 visible pixels for " + kind + ", got " + visible);
			extractedTiles.add(tile);
		}
		assertEquals(16, seenSlotIndices.size());

		// Every new tile in rows 2..3 must be crisp blocky 2x2 pixel-art and visually unique.
		for (int i = 0; i < extractedTiles.size(); i++) {
			for (int j = i + 1; j < extractedTiles.size(); j++) {
				assertFalse(Arrays.equals(extractedTiles.get(i), extractedTiles.get(j)),
					"tiles " + expectedKinds[i] + " and " + expectedKinds[j] + " must differ");
			}
		}
		for (int i = 8; i < 16; i++) {
			int[] tile = extractedTiles.get(i);
			for (int py = 0; py < 32; py += 2) {
				for (int px = 0; px < 32; px += 2) {
					int c00 = tile[py * 32 + px];
					assertEquals(c00, tile[py * 32 + (px + 1)], "expected crisp 2x2 texel block at slot " + i);
					assertEquals(c00, tile[(py + 1) * 32 + px], "expected crisp 2x2 texel block at slot " + i);
					assertEquals(c00, tile[(py + 1) * 32 + (px + 1)], "expected crisp 2x2 texel block at slot " + i);
				}
			}
		}
	}

	@Test
	void pointLightRadiiAndIntensitiesScaleAccuratelyAcrossMunitions() {
		ShaderTier prevTier = Sector0ShaderConfig.tier();
		try {
			for (ShaderTier tier : new ShaderTier[] {ShaderTier.OFF, ShaderTier.HIGH}) {
				Sector0ShaderConfig.setTier(tier);

				ClientWorldState ws = new ClientWorldState();
				MuzzleBlastPool pool = new MuzzleBlastPool();
				Sector0ParticleEmitter emitter = new Sector0ParticleEmitter(
					ws, new VehicleAssetRegistry(), new ShellCasingPool(), new HumanoidRagdollSolver(), pool
				);

				Sector0ShaderBridge.beginFrame(new Matrix4f(), new Matrix4f(), 0.8f, 0.0f, 0.2f, 0.2f, 0.3f, false, 10.0, 64.0, 10.0);
				emitter.emitGrenadeDetonation(new double[] {14.0, 64.0, 10.0}, new float[] {0, 1, 0}, false, "m67_frag_grenade");
				emitter.emitShapedChargeStrike(new double[] {16.0, 65.0, 10.0}, new float[] {0, 1, 0}, "hedp_drop_mun");
				emitter.emitShapedChargeStrike(new double[] {17.0, 65.0, 10.0}, new float[] {0, 1, 0}, "og7v_warhead");
				emitter.emitShapedChargeStrike(new double[] {18.0, 65.0, 10.0}, new float[] {0, 1, 0}, "pg7vl_warhead");
				emitter.emitShapedChargeStrike(new double[] {22.0, 65.0, 10.0}, new float[] {0, 1, 0}, "lancet_3_kz6");
				emitter.emitShahedTwoStageExplosion(new double[] {30.0, 64.0, 10.0}, new float[] {0, 1, 0}, false);
				ws.apply(new FuelFirePatchSync(List.of(
					new FuelFirePatchEntry(1, new double[] {16.0, 64.0, 12.0}, 2.8f, 10.0f)
				)), 1000L);
				emitter.tickFuelFirePatches(0.05f);

				List<BlastFlash> flashes = pool.blastFlashes();
				assertTrue(flashes.stream().anyMatch(f -> Math.abs(f.rangeM() - 16.0f) < 0.1f && Math.abs(f.peakIntensity() - 1.55f) < 0.05f),
					"expected 16m HEDP flash");
				assertTrue(flashes.stream().anyMatch(f -> Math.abs(f.rangeM() - 18.0f) < 0.1f && Math.abs(f.peakIntensity() - 1.20f) < 0.05f),
					"expected 18m grenade flash");
				assertTrue(flashes.stream().anyMatch(f -> Math.abs(f.rangeM() - 24.0f) < 0.1f && Math.abs(f.peakIntensity() - 2.10f) < 0.05f),
					"expected 24m OG-7V flash");
				assertTrue(flashes.stream().anyMatch(f -> Math.abs(f.rangeM() - 26.0f) < 0.1f && Math.abs(f.peakIntensity() - 2.60f) < 0.05f),
					"expected 26m PG-7VL flash");
				assertTrue(flashes.stream().anyMatch(f -> Math.abs(f.rangeM() - 34.0f) < 0.1f && Math.abs(f.peakIntensity() - 3.40f) < 0.05f),
					"expected 34m KZ-6 flash");
				assertTrue(flashes.stream().anyMatch(f -> Math.abs(f.rangeM() - 75.0f) < 0.1f && Math.abs(f.peakIntensity() - 6.50f) < 0.1f),
					"expected 75m Shahed flash");

				assertTrue(hasPendingPointLightWithRange(16.0f), "ShaderBridge must accept 16m HEDP light cleanly for tier=" + tier);
				assertTrue(hasPendingPointLightWithRange(18.0f), "ShaderBridge must accept 18m grenade light cleanly for tier=" + tier);
				assertTrue(hasPendingPointLightWithRange(24.0f), "ShaderBridge must accept 24m OG-7V light cleanly for tier=" + tier);
				assertTrue(hasPendingPointLightWithRange(26.0f), "ShaderBridge must accept 26m PG-7VL light cleanly for tier=" + tier);
				assertTrue(hasPendingPointLightWithRange(34.0f), "ShaderBridge must accept 34m KZ-6 light cleanly for tier=" + tier);
				assertTrue(hasPendingPointLightWithRange(75.0f), "ShaderBridge must accept 75m Shahed light cleanly for tier=" + tier);
				assertTrue(hasPendingPointLightWithRange(12.0f), "ShaderBridge must accept 12m fuel fire light cleanly for tier=" + tier);
			}
		} finally {
			Sector0ShaderConfig.setTier(prevTier);
		}
	}

	@Test
	void shahedTwoStageShapedChargeGrenadeRatoPropwashAndEwEmittersProduceSpecializedVfx() {
		ClientWorldState ws = new ClientWorldState();
		MuzzleBlastPool pool = new MuzzleBlastPool();
		Sector0ParticleEmitter emitter = new Sector0ParticleEmitter(
			ws, new VehicleAssetRegistry(), new ShellCasingPool(), new HumanoidRagdollSolver(), pool
		);

		// 1) Airburst grenade produces spherical AIRBURST_STAR + spark hedgehog without ground clods/ring.
		emitter.emitGrenadeDetonation(new double[] {0, 68, 0}, new float[] {0, 1, 0}, true, "vog_17_drop");
		assertTrue(pool.customBillboards().stream().anyMatch(b -> b.spriteKind() == SpriteKind.AIRBURST_STAR));
		assertTrue(pool.sparkStreaks().size() >= 14);
		assertTrue(pool.dirtClods().isEmpty(), "airburst grenade must not spawn ground dirt clods");
		assertTrue(pool.shockwaveRings().isEmpty(), "airburst grenade must not spawn ground shockwave ring");
		pool.clear();

		// 2) Shaped charge strike spawns SHAPED_JET + PIXEL_FLASH + heavy directional sparks.
		emitter.emitShapedChargeStrike(new double[] {0, 65, 0}, new float[] {0, 1, 0}, "pg7vl_warhead");
		assertTrue(pool.customBillboards().stream().anyMatch(b -> b.spriteKind() == SpriteKind.SHAPED_JET));
		assertTrue(pool.customBillboards().stream().anyMatch(b -> b.spriteKind() == SpriteKind.PIXEL_FLASH));
		assertTrue(pool.sparkStreaks().size() >= 28);
		pool.clear();

		// 3) Shahed two-stage detonation: immediate ~13m fireball/75m light + delayed ~30m mushroom/ember expansion.
		emitter.emitShahedTwoStageExplosion(new double[] {0, 64, 0}, new float[] {0, 1, 0}, false);
		assertTrue(pool.blastFlashes().stream().anyMatch(f -> f.rangeM() >= 74.9f));
		assertTrue(pool.shockwaveRings().stream().anyMatch(r -> r.endRadiusM() >= 28.0f));
		assertTrue(pool.dirtClods().size() >= 48);
		int initialSmokeCount = (int) pool.customBillboards().stream()
			.filter(b -> b.spriteKind() == SpriteKind.SMOKE).count();
		for (int t = 0; t < 12; t++) {
			pool.step(0.05f, FLAT_FLOOR_Y_64);
		}
		long longLivedMushroomSmoke = pool.customBillboards().stream()
			.filter(b -> b.spriteKind() == SpriteKind.SMOKE && b.lifetimeS() >= 18.0f)
			.count();
		assertTrue(longLivedMushroomSmoke >= 4 && pool.customBillboards().stream()
				.filter(b -> b.spriteKind() == SpriteKind.SMOKE).count() > initialSmokeCount,
			"Shahed stage 2 must trigger delayed rising ~30m mushroom smoke/ember expansion");
		pool.clear();

		// 4) RATO launch plume, low-AGL propwash dust, EW pulse & fuel fire VOXEL_FLAME tongues.
		emitter.emitRatoLaunchPlume(new double[] {0, 65, 0}, new float[] {0, 0.35f, -0.94f});
		assertTrue(pool.customBillboards().stream().anyMatch(b -> b.spriteKind() == SpriteKind.RATO_PLUME));
		pool.clear();

		emitter.emitPropwashDust(new double[] {0, 65, 0}, 6.0f);
		assertTrue(pool.customBillboards().isEmpty(), "propwash dust should skip high-AGL flight");
		emitter.emitPropwashDust(new double[] {0, 65, 0}, 1.4f);
		assertTrue(pool.customBillboards().stream().anyMatch(b -> b.spriteKind() == SpriteKind.PROP_DUST));
		pool.clear();

		emitter.emitEwPulse(new double[] {0, 65, 0}, 35.0f);
		assertTrue(pool.customBillboards().stream().anyMatch(b -> b.spriteKind() == SpriteKind.EW_PULSE));
		pool.clear();

		ws.apply(new FuelFirePatchSync(List.of(
			new FuelFirePatchEntry(9, new double[] {2, 64, 2}, 2.4f, 11.0f)
		)), 1000L);
		emitter.tickFuelFirePatches(0.05f);
		assertTrue(pool.customBillboards().stream().anyMatch(b -> b.spriteKind() == SpriteKind.VOXEL_FLAME));
	}

	@Test
	void liveUavDespawnDeduplicatesVehicleImpactWithoutDoubleBlastAndPreservesTankBlast() {
		ClientWorldState ws = new ClientWorldState();
		MuzzleBlastPool pool = new MuzzleBlastPool();
		Sector0ParticleEmitter emitter = new Sector0ParticleEmitter(
			ws, new VehicleAssetRegistry(), new ShellCasingPool(), new HumanoidRagdollSolver(), pool
		);

		// Spawn tank 1 and FPV quad 101 armed with PG-7VL.
		ws.apply(new VehicleSpawn(
			1, "t72b3", new double[] {10, 64, 10},
			0f, 0f, 0f, 0f, 0f, 0f, 100f
		), 1000L);
		ws.apply(new UavSpawn(
			101, 0, 7, 0, "fpv_quad_10", "pg7vl_warhead",
			Sector0Flags.UAV_FLAG_WARHEAD_ARMED,
			new double[] {10, 66, 10}, new float[] {0, -10, 0}, 0f, 0f, 0f, 0, 0f, List.of(), new double[3]
		), 1050L);

		// Server sends BOTH ProjectileImpact (id=101) AND UavDespawn (uavId=101, warheadDetonated=true) on vehicle hit.
		ws.apply(new ProjectileImpact(
			101, new double[] {10, 65.5, 10}, new float[] {0, 1, 0},
			ImpactKind.PENETRATION, Optional.of(1), new float[] {0, -1, 0}, 93.0f, 0.73f
		), 1100L);
		ws.apply(new UavDespawn(
			101, 0, new double[] {10, 65.5, 10}, new float[] {0, 1, 0}, Optional.of(1), true
		), 1100L);

		emitter.processQueuedWorldEvents(FLAT_FLOOR_Y_64);
		assertEquals(1, pool.blastFlashes().size(), "UAV vehicle hit must trigger 1 specialized BlastFlash, not double blast");
		assertEquals(26.0f, pool.blastFlashes().getFirst().rangeM(), 0.1f, "PG-7VL warhead metadata must survive UavDespawn");
		assertTrue(pool.customBillboards().stream().anyMatch(b -> b.spriteKind() == SpriteKind.SHAPED_JET));

		// Meanwhile an ordinary tank shell impact (id=501) still emits its existing tank blast untouched.
		pool.clear();
		ws.apply(new ProjectileImpact(
			501, new double[] {20, 64, 20}, new float[] {0, 1, 0},
			ImpactKind.TERRAIN_BLAST, Optional.empty(), new float[] {0, -1, 0}, 155.0f, 11.3f
		), 1200L);
		emitter.processQueuedWorldEvents(FLAT_FLOOR_Y_64);
		assertEquals(1, pool.blastFlashes().size());
		assertTrue(pool.blastFlashes().getFirst().rangeM() >= 60.0f);
		assertTrue(pool.customBillboards().stream().anyMatch(b -> b.spriteKind() == SpriteKind.SHOCK_DOME));

		// Regression 1a: ID-namespace collision between UAV (id=1) and ballistic tank/artillery shell (id=1)
		// MUST NOT suppress the real ballistic shell's impact VFX even at the exact same location and timestamp.
		ws.clear();
		pool.clear();
		ws.apply(new VehicleSpawn(
			7, "t72b3", new double[] {0, 64, 0},
			0f, 0f, 0f, 0f, 0f, 0f, 100f
		), 2000L);
		ws.apply(new UavSpawn(
			1, 0, 9, 0, "fpv_quad_10", "pg7vl_warhead",
			Sector0Flags.UAV_FLAG_WARHEAD_ARMED,
			new double[] {0, 66, 0}, new float[] {0, -10, 0}, 0f, 0f, 0f, 0, 0f, List.of(), new double[3]
		), 2020L);
		ws.apply(new UavDespawn(
			1, 0, new double[] {0, 64, 0}, new float[] {0, 1, 0}, Optional.of(7), true
		), 2050L);
		// Independent artillery shell with id=1 spawned via ProjectileSpawn hits vehicle 7 at same position & window:
		ws.apply(new ProjectileSpawn(
			1, 99, "3of45_he",
			new double[] {0, 80, -20}, new float[] {0, -40, 200}, 152.0f
		), 2060L);
		ws.apply(new ProjectileImpact(
			1, new double[] {0, 64, 0}, new float[] {0, 1, 0},
			ImpactKind.PENETRATION, Optional.of(7), new float[] {0, -1, 0}, 152.0f, 7.65f
		), 2070L);
		emitter.processQueuedWorldEvents(FLAT_FLOOR_Y_64);
		assertEquals(2, pool.blastFlashes().size(),
			"ballistic shell id=1 with ProjectileSpawn must emit its own BlastFlash alongside UAV id=1");
		assertTrue(pool.blastFlashes().stream().anyMatch(f -> Math.abs(f.rangeM() - 26.0f) < 0.1f));
		assertTrue(pool.blastFlashes().stream().anyMatch(f -> f.rangeM() >= 55.0f));

		// Even without ProjectileSpawn, a distant/terrain hit with id=1 MUST NOT be suppressed by UAV id=1,
		// and a matching unspawned UAV vehicle hit IS deduplicated ONCE without lingering for later hits.
		ws.clear();
		pool.clear();
		ws.apply(new UavSpawn(
			1, 0, 9, 0, "fpv_quad_10", "pg7vl_warhead",
			Sector0Flags.UAV_FLAG_WARHEAD_ARMED,
			new double[] {10, 66, 10}, new float[] {0, -10, 0}, 0f, 0f, 0f, 0, 0f, List.of(), new double[3]
		), 3000L);
		ws.apply(new ProjectileImpact(
			1, new double[] {10, 64, 10}, new float[] {0, 1, 0},
			ImpactKind.PENETRATION, Optional.of(7), new float[] {0, -1, 0}, 93.0f, 0.73f
		), 3050L);
		ws.apply(new UavDespawn(
			1, 0, new double[] {10, 64, 10}, new float[] {0, 1, 0}, Optional.of(7), true
		), 3050L);
		// Second unspawned impact id=1 at a different spot (or after marker consumption) must still emit!
		ws.apply(new ProjectileImpact(
			1, new double[] {40, 64, 40}, new float[] {0, 1, 0},
			ImpactKind.TERRAIN_BLAST, Optional.empty(), new float[] {0, -1, 0}, 155.0f, 11.3f
		), 3060L);
		emitter.processQueuedWorldEvents(FLAT_FLOOR_Y_64);
		assertEquals(2, pool.blastFlashes().size(),
			"matching UAV id=1 vehicle hit deduplicates once while subsequent terrain/distant shell id=1 renders normally");

		// Marker also enforces <= 8 m proximity AND <= 0.25 s window for unspawned vehicle impacts:
		ws.clear();
		pool.clear();
		ws.apply(new UavSpawn(
			1, 0, 9, 0, "fpv_quad_10", "pg7vl_warhead",
			Sector0Flags.UAV_FLAG_WARHEAD_ARMED,
			new double[] {10, 66, 10}, new float[] {0, -10, 0}, 0f, 0f, 0f, 0, 0f, List.of(), new double[3]
		), 4000L);
		ws.apply(new UavDespawn(
			1, 0, new double[] {10, 64, 10}, new float[] {0, 1, 0}, Optional.of(7), true
		), 4050L);
		// Vehicle hit at > 8 m (x=25) -> NOT suppressed; then same pos (10,64,10) at > 250 ms later (4400L) -> NOT suppressed:
		ws.apply(new ProjectileImpact(
			1, new double[] {25, 64, 25}, new float[] {0, 1, 0},
			ImpactKind.PENETRATION, Optional.of(7), new float[] {0, -1, 0}, 125.0f, 3.0f
		), 4060L);
		ws.apply(new ProjectileImpact(
			1, new double[] {10, 64, 10}, new float[] {0, 1, 0},
			ImpactKind.PENETRATION, Optional.of(7), new float[] {0, -1, 0}, 125.0f, 3.0f
		), 4400L);
		emitter.processQueuedWorldEvents(FLAT_FLOOR_Y_64);
		assertEquals(3, pool.blastFlashes().size(),
			"unmatched distance (>8m) and expired (>250ms) vehicle impacts must not be suppressed");

		// Live GrenadeEvent (detonate), UavDropProjectile (HEDP drop hit on tank), & RATO UavSpawn wire through cleanly.
		pool.clear();
		ws.apply(new GrenadeEvent(
			201, 7, "f1_frag_grenade", 4,
			new double[] {5, 64, 5}, new float[3], new float[] {0, 1, 0}, 0.0f
		), 1300L);
		ws.apply(new ProjectileImpact(
			301, new double[] {10, 65.5, 10}, new float[] {0, 1, 0},
			ImpactKind.PENETRATION, Optional.of(1), new float[] {0, -1, 0}, 40.0f, 0.14f
		), 1350L);
		ws.apply(new UavDropProjectile(
			301, 101, "hedp_drop_mun", 1, new double[] {10, 65.5, 10}, new float[] {0, -12, 0}, 0.0f
		), 1350L);
		ws.apply(new UavSpawn(
			401, 12, 7, 0, "shahed_136", "shahed_136_warhead",
			Sector0Flags.UAV_FLAG_RATO_ATTACHED,
			new double[] {0, 66, 0}, new float[] {0, 6, -24}, 0f, 0.25f, 0f, 0, 0f, List.of(), new double[3]
		), 1400L);
		emitter.processQueuedWorldEvents(FLAT_FLOOR_Y_64);
		assertEquals(2, pool.blastFlashes().size(), "grenade (18m) + HEDP drop (16m) must emit 2 flashes without double impact");
		assertTrue(pool.blastFlashes().stream().anyMatch(f -> Math.abs(f.rangeM() - 18.0f) < 0.1f));
		assertTrue(pool.blastFlashes().stream().anyMatch(f -> Math.abs(f.rangeM() - 16.0f) < 0.1f));
		assertTrue(pool.customBillboards().stream().anyMatch(b -> b.spriteKind() == SpriteKind.RATO_PLUME));
	}

	@Test
	void fiberFilamentGlintAlphaWidthClampDrapeAndHeadlessQuadEmissionWork() {
		// 1) Kajiya-Kay grazing sun specular glint: ~0.14 ambient shadow -> up to 0.42 when |dot(T, H)| < 0.25.
		Vector3f tangent = new Vector3f(1.0f, 0.0f, 0.0f);
		Vector3f parallelHalf = new Vector3f(1.0f, 0.0f, 0.0f); // |dot| = 1.0 >= 0.25
		Vector3f grazingHalf = new Vector3f(0.0f, 1.0f, 0.0f);  // |dot| = 0.0 < 0.25

		float shadowAlpha = FiberFilamentRenderer.computeGlintAlpha(tangent, grazingHalf, 0.0f, 1.0f);
		float nonGrazingSunAlpha = FiberFilamentRenderer.computeGlintAlpha(tangent, parallelHalf, 1.0f, 1.0f);
		float peakGlintAlpha = FiberFilamentRenderer.computeGlintAlpha(tangent, grazingHalf, 1.0f, 1.0f);
		assertEquals(0.14f, shadowAlpha, 0.005f);
		assertEquals(0.14f, nonGrazingSunAlpha, 0.005f);
		assertEquals(0.42f, peakGlintAlpha, 0.01f);

		// 2) 1-px screen width clamp enforces 0.004 m minimum near camera and grows smoothly with range.
		float closeWidth = FiberFilamentRenderer.computeSegmentWidthM(0.8, (float) Math.toRadians(70.0), 1080);
		float farWidth = FiberFilamentRenderer.computeSegmentWidthM(120.0, (float) Math.toRadians(70.0), 1080);
		assertEquals(0.004f, closeWidth, 1e-5f);
		assertTrue(farWidth > closeWidth && farWidth < 0.35f, "expected ~1px hairline world width at 120m, got " + farWidth);

		// 3) +0.02 m terrain drape offset on raw block-top nodes without doubling already server-draped nodes (+8.0 s fade).
		float[] outGround = new float[3];
		float[] outAlreadyDraped = new float[3];
		float[] outAir = new float[3];
		FiberFilamentRenderer.computeNodeWorldPos(new float[] {2.5f, 64.0f, 2.5f}, FLAT_FLOOR_Y_64, true, 1.2f, 1, outGround);
		FiberFilamentRenderer.computeNodeWorldPos(new float[] {2.5f, 64.02f, 2.5f}, FLAT_FLOOR_Y_64, true, 1.2f, 1, outAlreadyDraped);
		FiberFilamentRenderer.computeNodeWorldPos(new float[] {2.5f, 70.0f, 2.5f}, FLAT_FLOOR_Y_64, true, 1.2f, 1, outAir);
		assertEquals(64.02f, outGround[1], 1e-4f, "raw integer ground node must drape +0.02 m above block");
		assertEquals(64.02f, outAlreadyDraped[1], 1e-4f, "server-draped 64.02 m node must stay 64.02 m, not 64.04 m");
		assertTrue(Math.abs(outAir[1] - 70.0f) <= 0.05f && Float.isFinite(outAir[0]));

		ClientWorldState ws = new ClientWorldState();
		assertTrue(ws.vehicles().isEmpty() && ws.projectiles().isEmpty());
		ws.apply(new FiberFilamentSync(
			77, false, 18.0f,
			List.of(
				new float[] {0.0f, 64.0f, 0.0f},
				new float[] {0.0f, 64.0f, -8.0f},
				new float[] {0.0f, 68.0f, -16.0f}
			)
		), 1000L);
		ws.apply(new UavDespawn(
			77, 1, new double[] {0, 68, -16}, new float[] {0, 1, 0}, Optional.empty(), false
		), 1100L);
		ws.tick(4.0f);
		var filament = ws.fiberFilaments().iterator().next();
		assertEquals(0.5f, filament.alphaMultiplier(), 0.02f, "snapped filament must decay linearly over 8.0 s");

		CountingVertexConsumer vc = new CountingVertexConsumer();
		FiberFilamentRenderer.emitFilamentQuads(
			new Matrix4f(), vc, ws, new Vec3(0.0, 65.5, 4.0), FLAT_FLOOR_Y_64,
			0.0f, 1.0f, 0.0f, 1.0f, (float) Math.toRadians(70.0), 1080, 0.5f, false
		);
		assertEquals(8, vc.vertexCount, "two segments should emit two camera-facing quads (8 vertices) with zero vehicles");
		assertTrue(vc.allFinite, "emitted filament vertices must all be finite");
	}

	private static boolean hasPendingPointLightWithRange(float expectedRangeM) {
		int n = Sector0ShaderBridge.pendingLightCount();
		for (int i = 0; i < n; i++) {
			float[] pr = Sector0ShaderBridge.pendingLightPosRange(i);
			if (pr != null && Math.abs(pr[3] - expectedRangeM) <= 0.1f) {
				return true;
			}
		}
		return false;
	}

	private static int[] extractTile(int[] atlas, int atlasPx, int tilePx, int tx, int ty) {
		int[] out = new int[tilePx * tilePx];
		int ox = tx * tilePx;
		int oy = ty * tilePx;
		for (int y = 0; y < tilePx; y++) {
			System.arraycopy(atlas, (oy + y) * atlasPx + ox, out, y * tilePx, tilePx);
		}
		return out;
	}

	private static final class CountingVertexConsumer implements VertexConsumer {
		int vertexCount;
		boolean allFinite = true;

		@Override
		public VertexConsumer addVertex(float x, float y, float z) {
			vertexCount++;
			if (!Float.isFinite(x) || !Float.isFinite(y) || !Float.isFinite(z)) {
				allFinite = false;
			}
			return this;
		}

		@Override
		public VertexConsumer setColor(int r, int g, int b, int a) {
			return this;
		}

		@Override
		public VertexConsumer setColor(int color) {
			return this;
		}

		@Override
		public VertexConsumer setUv(float u, float v) {
			return this;
		}

		@Override
		public VertexConsumer setUv1(int u, int v) {
			return this;
		}

		@Override
		public VertexConsumer setUv2(int u, int v) {
			return this;
		}

		@Override
		public VertexConsumer setUv3(float u, float v) {
			return this;
		}

		@Override
		public VertexConsumer setNormal(float nx, float ny, float nz) {
			return this;
		}

		@Override
		public VertexConsumer setLineWidth(float width) {
			return this;
		}
	}
}

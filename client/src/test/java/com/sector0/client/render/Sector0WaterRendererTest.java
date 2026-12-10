package com.sector0.client.render;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.render.Sector0AtmosphereState.OpticsProfile;
import com.sector0.client.render.Sector0ShaderConfig.ShaderTier;
import com.sector0.client.render.Sector0WaterRenderer.WaterCell;
import com.sector0.client.render.Sector0WaterRenderer.WaterQuad;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.List;
import org.junit.jupiter.api.Test;

final class Sector0WaterRendererTest {

	@Test
	void extractsOnlyExposedWaterTopFacesAndGreedilyMergesFlatSources() {
		// 4x4 water at local (0..3, y=2, 0..3) + submerged layer at y=1 + solid pier blocking (1, y=3, 1)
		List<WaterQuad> quads = Sector0WaterRenderer.extractSectionQuads(0, 3, 0, (wx, wy, wz) -> {
			int lx = wx;
			int ly = wy - 48;
			int lz = wz;
			if (lx >= 0 && lx < 4 && lz >= 0 && lz < 4) {
				if (ly == 1) {
					return WaterCell.SOURCE_COVERED; // water directly below water
				}
				if (ly == 2) {
					boolean blockedAbove = (lx == 1 && lz == 1);
					return blockedAbove
						? WaterCell.SOURCE_COVERED
						: new WaterCell(true, false, 0.888f, 1.0f, 0.0f, 0.0f);
				}
			}
			return WaterCell.EMPTY;
		});

		assertFalse(quads.isEmpty(), "Exposed lake must emit quads");
		assertTrue(quads.size() <= 4, "Greedy merging must collapse 15 flat cells into <= 4 quads, got " + quads.size());

		float totalArea = 0.0f;
		for (WaterQuad q : quads) {
			assertEquals(50.888f + Sector0WaterRenderer.SURFACE_Y_OFFSET, q.y(), 1e-4f);
			assertTrue(q.x1() > q.x0() && q.z1() > q.z0());
			totalArea += (q.x1() - q.x0()) * (q.z1() - q.z0());
			// Covered pier cell (1..2, 1..2) must never overlap any emitted quad
			boolean overlapsPier = q.x0() < 2.0f && q.x1() > 1.0f && q.z0() < 2.0f && q.z1() > 1.0f;
			assertFalse(overlapsPier, "Blocked water cell under bridge pier must not emit surface reflection quad");
		}
		assertEquals(15.0f, totalArea, 1e-3f, "Total merged surface area must equal 15 exposed cells");
	}

	@Test
	void flowingWaterPreservesLoweredHeightAndFlowDirection() {
		List<WaterQuad> quads = Sector0WaterRenderer.extractSectionQuads(0, 0, 0, (wx, wy, wz) -> {
			if (wx == 5 && wy == 4 && wz == 7) {
				return new WaterCell(true, false, 0.50f, 0.75f, 1.0f, 0.0f);
			}
			return WaterCell.EMPTY;
		});
		assertEquals(1, quads.size());
		WaterQuad q = quads.getFirst();
		assertEquals(4.50f + Sector0WaterRenderer.SURFACE_Y_OFFSET, q.y(), 1e-4f);
		assertEquals(1.0f, q.flowDirX(), 1e-4f);
		assertEquals(0.0f, q.flowDirZ(), 1e-4f);
		assertEquals(0.75f, q.skyExposure01(), 1e-4f);
	}

	@Test
	void bypassAndRadiusPolicyObeysOpticsAndTierContract() {
		assertFalse(Sector0WaterRenderer.shouldRender(ShaderTier.OFF, true, OpticsProfile.NORMAL_ON_FOOT));
		assertFalse(Sector0WaterRenderer.shouldRender(ShaderTier.HIGH, false, OpticsProfile.NORMAL_ON_FOOT));
		assertFalse(Sector0WaterRenderer.shouldRender(ShaderTier.HIGH, true, OpticsProfile.SUPPRESSED));
		assertTrue(Sector0WaterRenderer.shouldRender(ShaderTier.LOW, true, OpticsProfile.NORMAL_ON_FOOT));
		assertTrue(Sector0WaterRenderer.shouldRender(ShaderTier.MEDIUM, true, OpticsProfile.NORMAL_ON_FOOT));
		assertTrue(Sector0WaterRenderer.shouldRender(ShaderTier.HIGH, true, OpticsProfile.NORMAL_ON_FOOT));

		assertEquals(36, Sector0WaterRenderer.radiusForTier(ShaderTier.LOW));
		assertEquals(56, Sector0WaterRenderer.radiusForTier(ShaderTier.MEDIUM));
		assertEquals(80, Sector0WaterRenderer.radiusForTier(ShaderTier.HIGH));
	}

	@Test
	void builtinVanillaPlusWaterPackContainsValidMetadataAndInterpolatedTextures() throws Exception {
		String packMeta = readText("resourcepacks/vanilla_plus_atmosphere/pack.mcmeta");
		assertTrue(packMeta.contains("102"), "pack.mcmeta must target MC 26.4 resource format 102");

		String stillMeta = readText("resourcepacks/vanilla_plus_atmosphere/assets/minecraft/textures/block/water_still.png.mcmeta");
		assertTrue(stillMeta.contains("\"interpolate\": true"), "water_still must enable smooth interpolation");

		String flowMeta = readText("resourcepacks/vanilla_plus_atmosphere/assets/minecraft/textures/block/water_flow.png.mcmeta");
		assertTrue(flowMeta.contains("\"interpolate\": true"), "water_flow must enable smooth interpolation");

		assertResourcePresent("resourcepacks/vanilla_plus_atmosphere/assets/minecraft/textures/block/water_still.png");
		assertResourcePresent("resourcepacks/vanilla_plus_atmosphere/assets/minecraft/textures/block/water_flow.png");
		assertResourcePresent("assets/sector0/shaders/core/water_surface.vsh");
		assertResourcePresent("assets/sector0/shaders/core/water_surface.fsh");
	}

	private static String readText(String path) throws Exception {
		try (InputStream in = Sector0WaterRendererTest.class.getClassLoader().getResourceAsStream(path)) {
			assertNotNull(in, "Missing resource: " + path);
			return new String(in.readAllBytes(), StandardCharsets.UTF_8);
		}
	}

	private static void assertResourcePresent(String path) throws Exception {
		try (InputStream in = Sector0WaterRendererTest.class.getClassLoader().getResourceAsStream(path)) {
			assertNotNull(in, "Missing resource: " + path);
			assertTrue(in.readAllBytes().length > 16, "Resource must be non-empty: " + path);
		}
	}
}

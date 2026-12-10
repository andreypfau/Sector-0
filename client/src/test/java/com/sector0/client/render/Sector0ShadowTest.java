package com.sector0.client.render;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.render.Sector0AtmosphereState.OpticsProfile;
import com.sector0.client.render.Sector0ShaderConfig.ShaderTier;
import com.sector0.client.render.Sector0ShadowCollector.HeldItemSilhouette;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.Map;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.joml.Vector4f;
import org.junit.jupiter.api.Test;

final class Sector0ShadowTest {

	@Test
	void shadowUboLayoutStays16Vec4AndLeavesExistingUbosUnchanged() {
		assertEquals(16, Sector0ShadowBridge.UBO_VEC4_COUNT, "Sector0ShadowData must be 16 vec4");
		assertEquals(256, Sector0ShadowBridge.UBO_SIZE_BYTES, "Sector0ShadowData must be 256 bytes");
		assertEquals(57, Sector0ShaderBridge.UBO_VEC4_COUNT, "Sector0ShaderData must stay 57 vec4");
		assertEquals(16, Sector0AtmosphereBridge.UBO_VEC4_COUNT, "Sector0AtmosphereData must stay 16 vec4");
		// RenderPearl clearColorAndDepthTextures requires USAGE_COPY_DST + USAGE_RENDER_ATTACHMENT on both targets
		assertTrue(
			(Sector0ShadowRenderer.ATLAS_COLOR_USAGE & com.mojang.renderpearl.api.textures.GpuTexture.USAGE_COPY_DST) != 0
				&& (Sector0ShadowRenderer.ATLAS_COLOR_USAGE & com.mojang.renderpearl.api.textures.GpuTexture.USAGE_RENDER_ATTACHMENT) != 0
				&& (Sector0ShadowRenderer.ATLAS_COLOR_USAGE & com.mojang.renderpearl.api.textures.GpuTexture.USAGE_TEXTURE_BINDING) != 0,
			"Shadow atlas color texture must declare RENDER_ATTACHMENT | TEXTURE_BINDING | COPY_DST"
		);
		assertTrue(
			(Sector0ShadowRenderer.ATLAS_DEPTH_USAGE & com.mojang.renderpearl.api.textures.GpuTexture.USAGE_COPY_DST) != 0
				&& (Sector0ShadowRenderer.ATLAS_DEPTH_USAGE & com.mojang.renderpearl.api.textures.GpuTexture.USAGE_RENDER_ATTACHMENT) != 0,
			"Shadow atlas depth texture must declare RENDER_ATTACHMENT | COPY_DST"
		);
	}

	@Test
	void sunOrthoIsTexelSnappedClampsHorizonAndMatchesLinearDepthConventions() {
		Sector0AtmosphereState sunset = new Sector0AtmosphereState();
		// Near-horizon sunset: sunDirY ~ 0.01 must clamp to >= MIN_SUN_SHADOW_ELEV (0.16)
		sunset.stepEnvironment(
			1.0f, (float) (Math.PI * 0.5 - 0.01), (float) (Math.PI * 1.5 - 0.01),
			0.55f, 0.45f, 0.48f, 0.95f, 0.48f, 0.22f, 0.9f,
			0.0f, 0.0f, false, false, 0, 1.0f, 64.0f, 63.0f, 64.0f
		);

		Matrix4f sunVpZeroToOneA = new Matrix4f();
		Matrix4f sunVpGlA = new Matrix4f();
		Vector3f lightDirA = new Vector3f();
		Sector0ShadowBridge.buildSunOrthoMatrices(
			sunset, 100.01, 64.0, -50.02, 36.0f, true, sunVpZeroToOneA, lightDirA
		);
		Sector0ShadowBridge.buildSunOrthoMatrices(
			sunset, 100.01, 64.0, -50.02, 36.0f, false, sunVpGlA, new Vector3f()
		);
		assertTrue(
			lightDirA.y >= Sector0ShadowBridge.MIN_SUN_SHADOW_ELEV - 1e-4f,
			"Low horizon sun shadow dir must clamp L.y >= 0.16, got " + lightDirA.y
		);

		// A fixed world point must project to the EXACT same texel coordinates after a sub-texel camera shift
		double worldPx = 104.5;
		double worldPy = 65.2;
		double worldPz = -47.3;
		Vector4f clipA = new Vector4f(
			(float) (worldPx - 100.01), (float) (worldPy - 64.0), (float) (worldPz - (-50.02)), 1.0f
		).mul(sunVpZeroToOneA);
		Vector4f clipGlA = new Vector4f(
			(float) (worldPx - 100.01), (float) (worldPy - 64.0), (float) (worldPz - (-50.02)), 1.0f
		).mul(sunVpGlA);
		// OpenGL clip.z * 0.5 + 0.5 must match zZeroToOne clip.z identically
		assertEquals(clipA.z, clipGlA.z * 0.5f + 0.5f, 1e-5f, "GL and VK linear ortho depth must match");
		assertTrue(clipA.z > 0.0f && clipA.z < 1.0f, "Camera-nearby point must lie inside [0..1] depth span");

		// Micro-move camera by 0.015 m (well within one 0.07m texel) -> projected texel UV must remain identical!
		Matrix4f sunVpZeroToOneB = new Matrix4f();
		Sector0ShadowBridge.buildSunOrthoMatrices(
			sunset, 100.025, 64.0, -50.015, 36.0f, true, sunVpZeroToOneB, new Vector3f()
		);
		Vector4f clipB = new Vector4f(
			(float) (worldPx - 100.025), (float) (worldPy - 64.0), (float) (worldPz - (-50.015)), 1.0f
		).mul(sunVpZeroToOneB);
		float texelDiffX = Math.abs((clipB.x - clipA.x) * 0.5f * Sector0ShadowBridge.SUN_TILE_SIZE);
		float texelDiffY = Math.abs((clipB.y - clipA.y) * 0.5f * Sector0ShadowBridge.SUN_TILE_SIZE);
		// Either exact same texel (0) or snapped by an exact integer number of texels (1.0)
		assertTrue(
			Math.abs(texelDiffX - Math.round(texelDiffX)) < 1e-3f,
			"Texel snap X drift must be integer texels, got " + texelDiffX
		);
		assertTrue(
			Math.abs(texelDiffY - Math.round(texelDiffY)) < 1e-3f,
			"Texel snap Y drift must be integer texels, got " + texelDiffY
		);
	}

	@Test
	void dynamicLightSelectionPrioritizesTwinHeadlightsPreservesOwnerIdAndYieldsToOptics() {
		Sector0ShaderBridge.beginFrame(
			new Matrix4f().perspective((float) Math.toRadians(70.0), 16.0f / 9.0f, 0.05f, 256.0f),
			new Matrix4f(),
			1.0f, 0.0f, 0.05f, 0.07f, 0.12f, true, 0.0, 64.0, 0.0
		);
		// Add distant dim point light + twin Abrams headlights (vehicleId = 77)
		Sector0ShaderBridge.addPointLight(28.0, 64.0, -28.0, 0.0, 64.0, 0.0, 14.0f, 1.0f, 0.5f, 0.2f, 0.9f, 0);
		Sector0ShaderBridge.addSpotLight(-1.2, 65.1, -6.0, 0.0, 64.0, 0.0, 0.0f, -0.05f, -1.0f, 0.55f, 40.0f, 1.0f, 0.94f, 0.80f, 1.9f, 77);
		Sector0ShaderBridge.addSpotLight(1.2, 65.1, -6.0, 0.0, 64.0, 0.0, 0.0f, -0.05f, -1.0f, 0.55f, 40.0f, 1.0f, 0.94f, 0.80f, 1.9f, 77);
		int count = Sector0ShaderBridge.selectTopLights(Sector0ShaderBridge.MAX_LIGHTS);
		assertEquals(3, count);

		Sector0AtmosphereState night = new Sector0AtmosphereState();
		night.stepEnvironment(
			1.0f, (float) Math.PI, 0.0f,
			0.05f, 0.07f, 0.12f, 0.0f, 0.0f, 0.0f, 0.0f,
			0.0f, 0.0f, false, false, 0, 1.0f, 64.0f, 63.0f, 64.0f
		);

		Sector0ShadowBridge.FramePlan medPlan = Sector0ShadowBridge.planFrame(
			night, OpticsProfile.NORMAL_ON_FOOT, ShaderTier.MEDIUM, true, true,
			0.0, 64.0, 0.0, 0.0f, 0.0f, -1.0f, false, count
		);
		assertTrue(medPlan.active(), "Shadows must be active on MEDIUM with normal optics");
		assertTrue(medPlan.dyn0().active() && medPlan.dyn1().active(), "Twin headlights must claim both Dyn0 and Dyn1");
		assertEquals(77, medPlan.dyn0().excludeCasterId(), "Dyn0 must exclude owner vehicle 77");
		assertEquals(77, medPlan.dyn1().excludeCasterId(), "Dyn1 must exclude owner vehicle 77");
		assertTrue(medPlan.dyn0().isSpot() && medPlan.dyn1().isSpot(), "Both twin headlights must be spotlights");

		// Perspective linear depth clip.w / farM matches distance along forward axis
		Vector4f ahead = new Vector4f(-1.2f, 1.1f - 0.5f, -6.0f - 10.0f, 1.0f).mul(medPlan.dyn0().renderVp());
		assertTrue(ahead.w > 9.5f && ahead.w < 10.6f, "Perspective clip.w must measure ~10m ahead of lamp, got " + ahead.w);

		// LOW tier caps dynamic shadows to 1 tile
		Sector0ShadowBridge.FramePlan lowPlan = Sector0ShadowBridge.planFrame(
			night, OpticsProfile.NORMAL_ON_FOOT, ShaderTier.LOW, true, true,
			0.0, 64.0, 0.0, 0.0f, 0.0f, -1.0f, false, count
		);
		assertTrue(lowPlan.dyn0().active());
		assertFalse(lowPlan.dyn1().active(), "LOW tier must use at most 1 dynamic shadow tile");

		// Suppressed optics (FLIR/NVG/UAV/Strategic) or OFF disable shadows cleanly
		Sector0ShadowBridge.FramePlan flirPlan = Sector0ShadowBridge.planFrame(
			night, OpticsProfile.SUPPRESSED, ShaderTier.HIGH, true, true,
			0.0, 64.0, 0.0, 0.0f, 0.0f, -1.0f, false, count
		);
		assertFalse(flirPlan.active(), "FLIR/NVG/Suppressed optics must disable shadow pass");
		assertEquals(0.0f, flirPlan.sunShadowStrength(), 1e-5f);

		// Indoors (skyExposure = 0) suppresses sun shadow while keeping headlight Dyn0/Dyn1 active!
		Sector0AtmosphereState indoorDay = new Sector0AtmosphereState();
		for (int i = 0; i < 120; i++) {
			indoorDay.stepEnvironment(
				0.05f, 0.1f, 3.2f,
				0.48f, 0.66f, 0.96f, 0.0f, 0.0f, 0.0f, 0.0f,
				0.0f, 0.0f, false, false, 0, 0.0f, 64.0f, 63.0f, 64.0f
			);
		}
		Sector0ShadowBridge.FramePlan indoorPlan = Sector0ShadowBridge.planFrame(
			indoorDay, OpticsProfile.NORMAL_ON_FOOT, ShaderTier.HIGH, true, true,
			0.0, 64.0, 0.0, 0.0f, 0.0f, -1.0f, false, count
		);
		assertTrue(indoorPlan.sunShadowStrength() < 0.05f, "Indoors must suppress sun shadow");
		assertTrue(indoorPlan.dyn0().active(), "Indoors must still shadow active headlights");

		// Packed 64 floats must all be finite
		float[] ubo = new float[Sector0ShadowBridge.UBO_VEC4_COUNT * 4];
		Sector0ShadowBridge.packPlanUniforms(medPlan, ubo);
		for (int i = 0; i < ubo.length; i++) {
			assertTrue(Float.isFinite(ubo[i]), "Shadow UBO float[" + i + "] must be finite");
		}
	}

	@Test
	void entityShadowsToggleIndependentlyActivatesCinemaChain() {
		ShaderTier prevTier = Sector0ShaderConfig.tier();
		boolean prevDyn = Sector0ShaderConfig.dynamicLightsEnabled();
		boolean prevBloom = Sector0ShaderConfig.bloomEnabled();
		boolean prevAtm = Sector0ShaderConfig.atmosphereEnabled();
		boolean prevSun = Sector0ShaderConfig.sunRaysAndWeatherEnabled();
		boolean prevShadows = Sector0ShaderConfig.entityShadowsEnabled();
		try {
			Sector0ShaderBridge.setIrisShaderActiveForTest(false);
			Sector0ShaderConfig.setTier(ShaderTier.MEDIUM);
			Sector0ShaderConfig.setDynamicLightsEnabled(false);
			Sector0ShaderConfig.setBloomEnabled(false);
			Sector0ShaderConfig.setAtmosphereEnabled(false);
			Sector0ShaderConfig.setSunRaysAndWeatherEnabled(false);
			Sector0ShaderConfig.setEntityShadowsEnabled(true);
			assertNotNull(
				Sector0ShaderBridge.resolveActivePostEffect(null, false, false),
				"entityShadowsEnabled alone must keep cinema_* active"
			);

			Sector0ShaderConfig.setEntityShadowsEnabled(false);
			assertNull(
				Sector0ShaderBridge.resolveActivePostEffect(null, false, false),
				"Disabling all 5 cinema toggles must return null"
			);
		} finally {
			Sector0ShaderBridge.setIrisShaderActiveForTest(null);
			Sector0ShaderConfig.setTier(prevTier);
			Sector0ShaderConfig.setDynamicLightsEnabled(prevDyn);
			Sector0ShaderConfig.setBloomEnabled(prevBloom);
			Sector0ShaderConfig.setAtmosphereEnabled(prevAtm);
			Sector0ShaderConfig.setSunRaysAndWeatherEnabled(prevSun);
			Sector0ShaderConfig.setEntityShadowsEnabled(prevShadows);
		}
	}

	@Test
	void shadowCollectorPacksBoxesGeoModelsAndAllVanillaHeldItemSilhouettes() {
		Sector0ShadowCollector col = new Sector0ShadowCollector();
		Matrix4f id = new Matrix4f();

		// 1) Box => 6 faces = 12 triangles = 36 vertices tagged with casterId
		col.emitBox(id, -0.5f, 0.0f, -0.5f, 0.5f, 1.0f, 0.5f, -42);
		assertEquals(12, col.triangleCount());
		assertEquals(-42.0f, col.rawData()[3], 1e-5f);

		// 2) GeoModel => 1 baked quad = 2 triangles, respects destroyedDecoMask
		BakedQuad intact = new BakedQuad(
			new BakedVertex(0, 0, 0, 0, 0), new BakedVertex(1, 0, 0, 1, 0),
			new BakedVertex(1, 1, 0, 1, 1), new BakedVertex(0, 1, 0, 0, 1),
			0, 0, 1, 0
		);
		BakedQuad broken = new BakedQuad(
			new BakedVertex(0, 0, 1, 0, 0), new BakedVertex(1, 0, 1, 1, 0),
			new BakedVertex(1, 1, 1, 1, 1), new BakedVertex(0, 1, 1, 0, 1),
			0, 0, 1, 1
		);
		GeoBone bone = new GeoBone("hull", null, new float[] {0, 0, 0}, new float[] {0, 0, 0}, new Quaternionf(), 2, List.of(intact, broken));
		GeoModel model = new GeoModel("1.12.0", "geometry.test", 16, 16, List.of(bone));
		col.clear();
		col.emitGeoModel(model, Map.of("hull", new Matrix4f()), new Matrix4f(), null, 1L << 1, 99);
		assertEquals(2, col.triangleCount(), "Destroyed deco quad bit 1 must be skipped");
		assertEquals(99.0f, col.rawData()[3], 1e-5f);

		// 3) Every non-NONE vanilla held item silhouette emits valid finite geometry
		for (HeldItemSilhouette kind : HeldItemSilhouette.values()) {
			col.clear();
			col.emitHeldItemSilhouette(kind, id, false, -7);
			if (kind == HeldItemSilhouette.NONE) {
				assertEquals(0, col.triangleCount());
			} else {
				assertTrue(col.triangleCount() >= 12, "Item silhouette " + kind + " must emit >= 1 box (12 tris)");
				for (int i = 0; i < col.vertexCount() * 4; i++) {
					assertTrue(Float.isFinite(col.rawData()[i]), "Silhouette " + kind + " vertex[" + i + "] must be finite");
				}
			}
		}
	}

	@Test
	void postEffectChainsAndShadersWireShadowAtlasShadowDataAndBoostedScopeDof() throws Exception {
		String[] chains = {
			"assets/sector0/post_effect/cinema_low.json",
			"assets/sector0/post_effect/cinema_medium.json",
			"assets/sector0/post_effect/cinema_high.json"
		};
		for (String path : chains) {
			JsonObject root = JsonParser.parseString(readResource(path)).getAsJsonObject();
			JsonArray passes = root.getAsJsonArray("passes");
			int shadowDataPasses = 0;
			int shadowAtlasInputs = 0;
			for (JsonElement el : passes) {
				JsonObject pass = el.getAsJsonObject();
				String frag = pass.get("fragment_shader").getAsString();
				if ("sector0:post/s0_dynamic_light".equals(frag) || "sector0:post/s0_atmosphere".equals(frag)) {
					JsonObject uniforms = pass.getAsJsonObject("uniforms");
					assertTrue(uniforms.has("Sector0ShadowData"), path + " " + frag + " must declare Sector0ShadowData");
					assertEquals(16, uniforms.getAsJsonArray("Sector0ShadowData").size());
					shadowDataPasses++;

					boolean hasAtlas = false;
					for (JsonElement inEl : pass.getAsJsonArray("inputs")) {
						JsonObject inObj = inEl.getAsJsonObject();
						if ("ShadowAtlas".equals(inObj.get("sampler_name").getAsString())) {
							assertEquals("sector0:vfx/shadow_atlas", inObj.get("location").getAsString());
							assertEquals(Sector0ShadowBridge.ATLAS_WIDTH, inObj.get("width").getAsInt());
							assertEquals(Sector0ShadowBridge.ATLAS_HEIGHT, inObj.get("height").getAsInt());
							assertFalse(inObj.get("bilinear").getAsBoolean());
							hasAtlas = true;
							shadowAtlasInputs++;
						}
					}
					assertTrue(hasAtlas, path + " " + frag + " must bind ShadowAtlas TextureInput");
				}
			}
			assertEquals(2, shadowDataPasses, path + " must wire Sector0ShadowData into dynamic_light & atmosphere");
			assertEquals(2, shadowAtlasInputs, path + " must wire ShadowAtlas into dynamic_light & atmosphere");
		}

		assertTrue(readResource("assets/sector0/shaders/core/shadow_depth.vsh").contains("ShadowPassData"));
		assertTrue(readResource("assets/sector0/shaders/core/shadow_depth.fsh").contains("vLinearDepth"));
		assertTrue(readResource("assets/sector0/shaders/post/s0_dynamic_light.fsh").contains("ShadowAtlasSampler"));
		assertTrue(readResource("assets/sector0/shaders/post/s0_atmosphere.fsh").contains("ShadowAtlasSampler"));
		assertTrue(readResource("assets/sector0/shaders/post/s0_weapon_fx.fsh").contains("0.78"), "Scope DoF cap should be upgraded to 0.78");
	}

	private static String readResource(String path) throws Exception {
		try (InputStream in = Sector0ShadowTest.class.getClassLoader().getResourceAsStream(path)) {
			assertNotNull(in, "Missing resource: " + path);
			return new String(in.readAllBytes(), StandardCharsets.UTF_8);
		}
	}
}

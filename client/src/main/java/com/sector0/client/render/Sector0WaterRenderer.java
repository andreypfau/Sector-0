package com.sector0.client.render;

import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.platform.NativeImage;
import com.mojang.blaze3d.platform.NativeImage.Format;
import com.mojang.blaze3d.systems.RenderSystem;
import com.mojang.blaze3d.vertex.DefaultVertexFormat;
import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import com.mojang.renderpearl.api.pipeline.BlendFunction;
import com.mojang.renderpearl.api.pipeline.ColorTargetState;
import com.mojang.renderpearl.api.pipeline.CompareOp;
import com.mojang.renderpearl.api.pipeline.DepthStencilState;
import com.mojang.renderpearl.api.pipeline.PrimitiveTopology;
import com.mojang.renderpearl.api.textures.FilterMode;
import com.mojang.renderpearl.api.textures.GpuSampler;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.render.Sector0AtmosphereState.OpticsProfile;
import com.sector0.client.render.Sector0AtmosphereState.WaterRipple;
import com.sector0.client.render.Sector0ShaderConfig.ShaderTier;
import java.util.ArrayList;
import java.util.EnumMap;
import java.util.HashMap;
import java.util.Iterator;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.BindGroupLayouts;
import net.minecraft.client.renderer.OrderedSubmitNodeCollector;
import net.minecraft.client.renderer.oit.OitStage;
import net.minecraft.client.renderer.pipeline.RenderPipelines;
import net.minecraft.client.renderer.rendertype.RenderSetup;
import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.client.renderer.texture.TextureManager;
import net.minecraft.client.renderer.texture.TextureResources;
import net.minecraft.core.BlockPos;
import net.minecraft.core.SectionPos;
import net.minecraft.resources.Identifier;
import net.minecraft.tags.FluidTags;
import net.minecraft.world.level.LightLayer;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.material.FluidState;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix4f;

/**
 * Chunk-section-cached world-space Vanilla+ water surface renderer ({@code sector0:core/water_surface}).
 * Renders pixel-styled animated ripples, Fresnel sky/sunset/cloud reflections, sun/moon specular glints,
 * active explosion/muzzle/headlight dynamic-light reflections, rain rings, and combat/vehicle ripples
 * with Reverse-Z depth occlusion and zero overrides of vanilla {@code terrain.fsh}.
 */
public final class Sector0WaterRenderer {
	public static final float SURFACE_Y_OFFSET = 0.004f;
	private static final int STATE_TEX_WIDTH = 16;
	private static final int MAX_REBUILDS_PER_FRAME = 6;
	private static final long SECTION_REFRESH_MS = 2400L;
	private static final Identifier WATER_STATE_TEXTURE_ID =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "vfx/water_surface_state");
	private static final Identifier WATER_SHADER_ID =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "core/water_surface");

	public record WaterCell(
		boolean isWater,
		boolean coveredAbove,
		float height,
		float skyExposure01,
		float flowDirX,
		float flowDirZ
	) {
		public static final WaterCell EMPTY = new WaterCell(false, false, 0.0f, 0.0f, 0.0f, 0.0f);
		public static final WaterCell SOURCE_COVERED = new WaterCell(true, true, 0.888f, 0.0f, 0.0f, 0.0f);
	}

	@FunctionalInterface
	public interface WaterBlockSampler {
		WaterCell sample(int wx, int wy, int wz);
	}

	public record WaterQuad(
		float x0, float z0, float x1, float z1,
		float y,
		float skyExposure01,
		float flowDirX, float flowDirZ
	) {
	}

	private static final class CachedSection {
		List<WaterQuad> quads;
		long builtAtMs;
		boolean dirty;

		CachedSection(List<WaterQuad> quads, long builtAtMs) {
			this.quads = quads;
			this.builtAtMs = builtAtMs;
		}
	}

	private static final Map<Long, CachedSection> SECTION_CACHE = new HashMap<>();
	private static final EnumMap<OitStage, RenderPipeline> OIT_PIPELINES = new EnumMap<>(OitStage.class);
	private static volatile RenderPipeline classicPipeline;
	private static volatile RenderType waterSurfaceRenderType;
	private static NativeImage stateImage;
	private static TextureResources stateTexture;
	private static boolean stateTextureRegistered;

	private Sector0WaterRenderer() {
	}

	public static boolean shouldRender(ShaderTier tier, boolean waterReflectionsEnabled, OpticsProfile optics) {
		if (tier == null || tier == ShaderTier.OFF || !waterReflectionsEnabled || optics == null) {
			return false;
		}
		return optics.allowWaterOverlay();
	}

	public static int radiusForTier(ShaderTier tier) {
		if (tier == null) {
			return 0;
		}
		return switch (tier) {
			case OFF -> 0;
			case LOW -> 36;
			case MEDIUM -> 56;
			case HIGH -> 80;
		};
	}

	/**
	 * Extracts exposed water top faces for a 16x16x16 chunk section, greedily merging flat still source cells
	 * with matching sky exposure into large quads while preserving exact heights and flow directions on flowing water.
	 */
	public static List<WaterQuad> extractSectionQuads(int secX, int secY, int secZ, WaterBlockSampler sampler) {
		List<WaterQuad> out = new ArrayList<>();
		int baseX = secX << 4;
		int baseY = secY << 4;
		int baseZ = secZ << 4;

		// Reuse per-layer flat-source grid for greedy 2D rectangle merging (key = skyBucket + 1, 0 = not mergeable).
		int[] flatGrid = new int[256];
		boolean[] visited = new boolean[256];

		for (int ly = 0; ly < 16; ly++) {
			int wy = baseY + ly;
			boolean anyFlat = false;
			for (int i = 0; i < 256; i++) {
				flatGrid[i] = 0;
				visited[i] = false;
			}

			for (int lz = 0; lz < 16; lz++) {
				int wz = baseZ + lz;
				for (int lx = 0; lx < 16; lx++) {
					int wx = baseX + lx;
					WaterCell cell = sampler.sample(wx, wy, wz);
					if (cell == null || !cell.isWater() || cell.coveredAbove()) {
						continue;
					}
					float h = Math.clamp(Float.isFinite(cell.height()) ? cell.height() : 0.888f, 0.08f, 0.99f);
					float sky = Math.clamp(Float.isFinite(cell.skyExposure01()) ? cell.skyExposure01() : 1.0f, 0.0f, 1.0f);
					float fx = Float.isFinite(cell.flowDirX()) ? Math.clamp(cell.flowDirX(), -1.0f, 1.0f) : 0.0f;
					float fz = Float.isFinite(cell.flowDirZ()) ? Math.clamp(cell.flowDirZ(), -1.0f, 1.0f) : 0.0f;

					boolean flatSource = Math.abs(h - 0.888f) < 0.01f && Math.abs(fx) < 0.02f && Math.abs(fz) < 0.02f;
					if (flatSource) {
						int skyBucket = Math.round(sky * 4.0f);
						flatGrid[lz * 16 + lx] = skyBucket + 1;
						anyFlat = true;
					} else {
						out.add(new WaterQuad(wx, wz, wx + 1.0f, wz + 1.0f, wy + h + SURFACE_Y_OFFSET, sky, fx, fz));
					}
				}
			}

			if (!anyFlat) {
				continue;
			}
			float flatY = wy + 0.888f + SURFACE_Y_OFFSET;
			for (int lz = 0; lz < 16; lz++) {
				for (int lx = 0; lx < 16; lx++) {
					int idx = lz * 16 + lx;
					int key = flatGrid[idx];
					if (key == 0 || visited[idx]) {
						continue;
					}
					int maxW = 1;
					while (lx + maxW < 16) {
						int nIdx = lz * 16 + (lx + maxW);
						if (flatGrid[nIdx] != key || visited[nIdx]) {
							break;
						}
						maxW++;
					}
					int maxD = 1;
					outer:
					while (lz + maxD < 16) {
						for (int dx = 0; dx < maxW; dx++) {
							int nIdx = (lz + maxD) * 16 + (lx + dx);
							if (flatGrid[nIdx] != key || visited[nIdx]) {
								break outer;
							}
						}
						maxD++;
					}
					for (int dz = 0; dz < maxD; dz++) {
						for (int dx = 0; dx < maxW; dx++) {
							visited[(lz + dz) * 16 + (lx + dx)] = true;
						}
					}
					float sky = (key - 1) * 0.25f;
					out.add(new WaterQuad(
						baseX + lx, baseZ + lz,
						baseX + lx + maxW, baseZ + lz + maxD,
						flatY, sky, 0.0f, 0.0f
					));
				}
			}
		}
		return out;
	}

	public static void invalidateNear(double wx, double wy, double wz, double radiusM) {
		if (SECTION_CACHE.isEmpty()) {
			return;
		}
		int r = Math.max(1, (int) Math.ceil(radiusM));
		int minSx = SectionPos.blockToSectionCoord((int) Math.floor(wx) - r);
		int maxSx = SectionPos.blockToSectionCoord((int) Math.floor(wx) + r);
		int minSy = SectionPos.blockToSectionCoord((int) Math.floor(wy) - r);
		int maxSy = SectionPos.blockToSectionCoord((int) Math.floor(wy) + r);
		int minSz = SectionPos.blockToSectionCoord((int) Math.floor(wz) - r);
		int maxSz = SectionPos.blockToSectionCoord((int) Math.floor(wz) + r);
		for (int sy = minSy; sy <= maxSy; sy++) {
			for (int sz = minSz; sz <= maxSz; sz++) {
				for (int sx = minSx; sx <= maxSx; sx++) {
					CachedSection sec = SECTION_CACHE.get(SectionPos.asLong(sx, sy, sz));
					if (sec != null) {
						sec.dirty = true;
					}
				}
			}
		}
	}

	public static void clearCache() {
		SECTION_CACHE.clear();
	}

	public static void close() {
		SECTION_CACHE.clear();
		if (stateImage != null) {
			try {
				stateImage.close();
			} catch (Throwable ignored) {
			}
			stateImage = null;
		}
		stateTexture = null;
		stateTextureRegistered = false;
	}

	public static void render(
		PoseStack poseStack,
		OrderedSubmitNodeCollector translucentOrder,
		ClientLevel level,
		Vec3 cam,
		float camNight,
		Sector0AtmosphereState atm,
		OpticsProfile optics
	) {
		ShaderTier tier = Sector0ShaderConfig.tier();
		if (level == null || atm == null || !shouldRender(tier, Sector0ShaderConfig.waterReflectionsEnabled(), optics)) {
			return;
		}
		int radiusM = radiusForTier(tier);
		if (radiusM <= 0) {
			return;
		}

		long nowMs = System.currentTimeMillis();
		int camSx = SectionPos.blockToSectionCoord((int) Math.floor(cam.x));
		int camSy = SectionPos.blockToSectionCoord((int) Math.floor(cam.y));
		int camSz = SectionPos.blockToSectionCoord((int) Math.floor(cam.z));
		int secR = Math.max(2, (radiusM + 15) / 16);
		int minSy = Math.max(level.getMinSectionY(), camSy - 2);
		int maxSy = Math.min(level.getMaxSectionY(), camSy + 2);

		// Evict far cached sections cleanly to keep memory bounded.
		int evictR = secR + 2;
		Iterator<Map.Entry<Long, CachedSection>> it = SECTION_CACHE.entrySet().iterator();
		while (it.hasNext()) {
			long key = it.next().getKey();
			int sx = SectionPos.x(key);
			int sy = SectionPos.y(key);
			int sz = SectionPos.z(key);
			if (Math.abs(sx - camSx) > evictR || Math.abs(sz - camSz) > evictR || Math.abs(sy - camSy) > 4) {
				it.remove();
			}
		}

		BlockPos.MutableBlockPos cursor = new BlockPos.MutableBlockPos();
		BlockPos.MutableBlockPos abovePos = new BlockPos.MutableBlockPos();
		WaterBlockSampler sampler = (wx, wy, wz) -> {
			cursor.set(wx, wy, wz);
			FluidState fs = level.getFluidState(cursor);
			if (fs.isEmpty() || !fs.is(FluidTags.WATER)) {
				return WaterCell.EMPTY;
			}
			abovePos.set(wx, wy + 1, wz);
			FluidState aboveFluid = level.getFluidState(abovePos);
			if (!aboveFluid.isEmpty() && aboveFluid.is(FluidTags.WATER)) {
				return WaterCell.SOURCE_COVERED;
			}
			BlockState aboveBlock = level.getBlockState(abovePos);
			if (aboveBlock.isSolidRender()) {
				return WaterCell.SOURCE_COVERED;
			}
			float h = fs.isSource() ? 0.888f : Math.clamp(fs.getHeight(level, cursor), 0.12f, 0.888f);
			float sky = Math.clamp(level.getBrightness(LightLayer.SKY, abovePos) / 15.0f, 0.0f, 1.0f);
			Vec3 flow = fs.getFlow(level, cursor);
			return new WaterCell(true, false, h, sky, (float) flow.x, (float) flow.z);
		};

		int rebuilds = 0;
		List<WaterQuad> visibleQuads = new ArrayList<>(64);
		double maxDistSq = (double) radiusM * (double) radiusM;

		for (int sy = minSy; sy <= maxSy; sy++) {
			for (int dz = -secR; dz <= secR; dz++) {
				for (int dx = -secR; dx <= secR; dx++) {
					int sx = camSx + dx;
					int sz = camSz + dz;
					if (!level.hasChunk(sx, sz)) {
						continue;
					}
					double secCx = (sx << 4) + 8.0 - cam.x;
					double secCz = (sz << 4) + 8.0 - cam.z;
					if (secCx * secCx + secCz * secCz > (radiusM + 16.0) * (radiusM + 16.0)) {
						continue;
					}
					long key = SectionPos.asLong(sx, sy, sz);
					CachedSection cached = SECTION_CACHE.get(key);
					boolean needsBuild = cached == null
						|| cached.dirty
						|| (nowMs - cached.builtAtMs > SECTION_REFRESH_MS);
					if (needsBuild && rebuilds < MAX_REBUILDS_PER_FRAME) {
						List<WaterQuad> extracted = extractSectionQuads(sx, sy, sz, sampler);
						cached = new CachedSection(extracted, nowMs);
						SECTION_CACHE.put(key, cached);
						rebuilds++;
					}
					if (cached != null && !cached.quads.isEmpty()) {
						for (WaterQuad q : cached.quads) {
							double qx = (q.x0() + q.x1()) * 0.5 - cam.x;
							double qz = (q.z0() + q.z1()) * 0.5 - cam.z;
							if (qx * qx + qz * qz <= maxDistSq + 256.0) {
								visibleQuads.add(q);
							}
						}
					}
				}
			}
		}

		if (visibleQuads.isEmpty()) {
			return;
		}

		uploadWaterStateTexture(atm, cam, camNight, tier);
		float invFadeSpan = 1.0f / Math.max(radiusM * 0.35f, 8.0f);
		float fadeStart = radiusM * 0.65f;

		translucentOrder.submitCustomGeometry(poseStack, waterSurfaceRenderType(), (pose, vc) -> {
			Matrix4f mat = pose.pose();
			for (WaterQuad q : visibleQuads) {
				float rx0 = (float) (q.x0() - cam.x);
				float rz0 = (float) (q.z0() - cam.z);
				float rx1 = (float) (q.x1() - cam.x);
				float rz1 = (float) (q.z1() - cam.z);
				float ry = (float) (q.y() - cam.y);
				float cx = (rx0 + rx1) * 0.5f;
				float cz = (rz0 + rz1) * 0.5f;
				float d = (float) Math.sqrt(cx * cx + cz * cz);
				float distAlpha = Math.clamp(1.0f - (d - fadeStart) * invFadeSpan, 0.0f, 1.0f);
				if (distAlpha <= 0.01f) {
					continue;
				}
				int rCol = toByte(q.flowDirX() * 0.5f + 0.5f);
				int gCol = toByte(q.flowDirZ() * 0.5f + 0.5f);
				int bCol = toByte(q.skyExposure01());
				int aCol = toByte(distAlpha);
				int argb = (aCol << 24) | (rCol << 16) | (gCol << 8) | bCol;

				float u0 = wrapCoord(q.x0());
				float v0 = wrapCoord(q.z0());
				float u1 = u0 + (q.x1() - q.x0());
				float v1 = v0 + (q.z1() - q.z0());

				emitQuad(vc, mat, rx0, ry, rz0, rx0, ry, rz1, rx1, ry, rz1, rx1, ry, rz0, u0, v0, u1, v1, argb);
			}
		});
	}

	private static void emitQuad(
		VertexConsumer vc, Matrix4f mat,
		float x0, float y0, float z0,
		float x1, float y1, float z1,
		float x2, float y2, float z2,
		float x3, float y3, float z3,
		float u0, float v0, float u1, float v1,
		int argb
	) {
		vc.addVertex(mat, x0, y0, z0).setUv(u0, v0).setColor(argb);
		vc.addVertex(mat, x1, y1, z1).setUv(u0, v1).setColor(argb);
		vc.addVertex(mat, x2, y2, z2).setUv(u1, v1).setColor(argb);
		vc.addVertex(mat, x3, y3, z3).setUv(u1, v0).setColor(argb);
	}

	private static void uploadWaterStateTexture(
		Sector0AtmosphereState atm,
		Vec3 cam,
		float camNight,
		ShaderTier tier
	) {
		if (!stateTextureRegistered) {
			stateImage = new NativeImage(Format.RGBA, STATE_TEX_WIDTH, 1, true);
			GpuSampler nearestClamp = RenderSystem.getSamplerCache().getClampToEdge(FilterMode.NEAREST);
			stateTexture = TextureResources.from2dImage(() -> "sector0_water_state", stateImage, nearestClamp);
			TextureManager manager = Minecraft.getInstance().getTextureManager();
			manager.register(WATER_STATE_TEXTURE_ID, stateTexture);
			stateTextureRegistered = true;
		}
		boolean useMoon = atm.sunElevation() < -0.06f;
		float domX = useMoon ? atm.moonDirX() : atm.sunDirX();
		float domY = useMoon ? atm.moonDirY() : atm.sunDirY();
		float domZ = useMoon ? atm.moonDirZ() : atm.sunDirZ();

		stateImage.setPixel(0, 0, packRgba(domX * 0.5f + 0.5f, domY * 0.5f + 0.5f, domZ * 0.5f + 0.5f, atm.sunElevation() * 0.5f + 0.5f));
		stateImage.setPixel(1, 0, packRgba(atm.sunColR(), atm.sunColG(), atm.sunColB(), atm.goldenHour01()));
		stateImage.setPixel(2, 0, packRgba(atm.skyR(), atm.skyG(), atm.skyB(), camNight));
		stateImage.setPixel(3, 0, packRgba(atm.horizonR(), atm.horizonG(), atm.horizonB(), atm.skyExposure01()));
		stateImage.setPixel(4, 0, packRgba(atm.liquidRain01(), atm.thunderLevel01(), atm.snow01(), atm.lightningFlash01()));
		float tierNorm = tier == ShaderTier.HIGH ? 1.0f : (tier == ShaderTier.MEDIUM ? 0.66f : 0.33f);
		stateImage.setPixel(5, 0, packRgba(atm.windX() * 0.35f + 0.5f, atm.windZ() * 0.35f + 0.5f, 0.0f, tierNorm));

		// Pack up to 3 brightest active dynamic lights (explosions, muzzle blasts, fires, headlights) into px 6..11.
		int pending = Sector0ShaderBridge.pendingLightCount();
		int packedLights = 0;
		for (int i = 0; i < pending && packedLights < 3; i++) {
			float[] pr = Sector0ShaderBridge.pendingLightPosRange(i);
			float intensity = Sector0ShaderBridge.pendingLightIntensity(i);
			if (pr == null || intensity <= 0.15f) {
				continue;
			}
			if (Math.abs(pr[0]) > 62.0f || Math.abs(pr[1]) > 62.0f || Math.abs(pr[2]) > 62.0f) {
				continue;
			}
			stateImage.setPixel(6 + packedLights * 2, 0, packRgba(
				pr[0] / 128.0f + 0.5f, pr[1] / 128.0f + 0.5f, pr[2] / 128.0f + 0.5f, pr[3] / 48.0f
			));
			stateImage.setPixel(7 + packedLights * 2, 0, packRgba(1.0f, 0.68f, 0.28f, intensity / 4.0f));
			packedLights++;
		}
		for (int i = packedLights; i < 3; i++) {
			stateImage.setPixel(6 + i * 2, 0, 0);
			stateImage.setPixel(7 + i * 2, 0, 0);
		}

		// Pixel 12 reserved; pixels 13..15 hold up to 3 active water ripples (relX, relZ, radius, strength).
		stateImage.setPixel(12, 0, 0);
		WaterRipple[] ripples = atm.waterRipples();
		int packedRipples = 0;
		for (int i = 0; i < ripples.length && packedRipples < 3; i++) {
			WaterRipple r = ripples[i];
			if (!r.active) {
				continue;
			}
			float rx = (float) (r.x - cam.x);
			float rz = (float) (r.z - cam.z);
			if (Math.abs(rx) > 46.0f || Math.abs(rz) > 46.0f) {
				continue;
			}
			stateImage.setPixel(13 + packedRipples, 0, packRgba(
				rx / 96.0f + 0.5f,
				rz / 96.0f + 0.5f,
				r.currentRadiusM() / 12.0f,
				r.currentStrength()
			));
			packedRipples++;
		}
		for (int i = packedRipples; i < 3; i++) {
			stateImage.setPixel(13 + i, 0, 0);
		}

		stateImage.writeToGpuTexture(RenderSystem.getDevice().createCommandEncoder(), stateTexture.texture());
	}

	private static RenderPipeline waterSurfacePipeline(OitStage oitStage) {
		if (oitStage == null) {
			RenderPipeline cached = classicPipeline;
			if (cached != null) {
				return cached;
			}
			RenderPipeline created = buildWaterPipeline(null);
			classicPipeline = created;
			return created;
		}
		synchronized (OIT_PIPELINES) {
			return OIT_PIPELINES.computeIfAbsent(oitStage, Sector0WaterRenderer::buildWaterPipeline);
		}
	}

	private static RenderPipeline buildWaterPipeline(OitStage oitStage) {
		// Positive Reverse-Z depth bias lifts the reflection sheet cleanly above water faces while still clipping
		// behind solid tank hulls, bridge piers, shorelines, and player limbs protruding through the water.
		DepthStencilState waterDepth = new DepthStencilState(CompareOp.GREATER_THAN_OR_EQUAL, false, 0.5f, 2.0f);
		RenderPipeline.Builder builder = RenderPipeline.builder(
				RenderPipelines.MATRICES_FOG_SNIPPET,
				RenderPipelines.GLOBALS_SNIPPET
			)
			.withVertexShader(WATER_SHADER_ID)
			.withFragmentShader(WATER_SHADER_ID)
			.withBindGroupLayout(BindGroupLayouts.SAMPLER0)
			.withVertexBinding(0, DefaultVertexFormat.POSITION_TEX_COLOR)
			.withPrimitiveTopology(PrimitiveTopology.QUADS)
			.withCull(false);
		if (oitStage == null) {
			return builder
				.withLocation("sector0_water_surface")
				.withColorTargetState(new ColorTargetState(BlendFunction.TRANSLUCENT))
				.withDepthStencilState(waterDepth)
				.build();
		}
		switch (oitStage) {
			case DEPTH_BOUNDS -> builder.withSnippet(RenderPipelines.OIT_DEPTH_BOUNDS_SNIPPET);
			case TRANSMITTANCE -> builder.withSnippet(RenderPipelines.OIT_TRANSMITTANCE_SNIPPET);
			case ACCUMULATE -> builder.withSnippet(RenderPipelines.OIT_ACCUMULATE_SNIPPET);
		}
		return builder
			.withDepthStencilState(waterDepth)
			.withLocation("sector0_water_surface_" + oitStage.name().toLowerCase(Locale.ROOT))
			.build();
	}

	private static RenderType waterSurfaceRenderType() {
		RenderType cached = waterSurfaceRenderType;
		if (cached != null) {
			return cached;
		}
		RenderType created = RenderType.create(
			"sector0_water_surface",
			RenderSetup.builder(Sector0WaterRenderer::waterSurfacePipeline)
				.withTexture("Sampler0", WATER_STATE_TEXTURE_ID)
				.sortOnUpload()
				.createRenderSetup()
		);
		waterSurfaceRenderType = created;
		return created;
	}

	private static float wrapCoord(float coord) {
		float mod = coord % 256.0f;
		return mod < 0.0f ? mod + 256.0f : mod;
	}

	private static int toByte(float v) {
		return Math.clamp(Math.round((Float.isFinite(v) ? v : 0.0f) * 255.0f), 0, 255);
	}

	private static int packRgba(float r, float g, float b, float a) {
		return (toByte(a) << 24) | (toByte(r) << 16) | (toByte(g) << 8) | toByte(b);
	}
}

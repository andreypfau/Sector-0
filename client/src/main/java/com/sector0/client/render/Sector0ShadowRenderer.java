package com.sector0.client.render;

import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.pipeline.ShaderSource;
import com.mojang.blaze3d.systems.RenderSystem;
import com.mojang.blaze3d.vertex.VertexFormat;
import com.mojang.renderpearl.api.GpuFormat;
import com.mojang.renderpearl.api.buffers.GpuBuffer;
import com.mojang.renderpearl.api.buffers.GpuBufferSlice;
import com.mojang.renderpearl.api.commands.CommandEncoder;
import com.mojang.renderpearl.api.commands.RenderPass;
import com.mojang.renderpearl.api.device.GpuDevice;
import com.mojang.renderpearl.api.pipeline.BindGroupLayout;
import com.mojang.renderpearl.api.pipeline.ColorTargetState;
import com.mojang.renderpearl.api.pipeline.CompareOp;
import com.mojang.renderpearl.api.pipeline.CompiledRenderPipeline;
import com.mojang.renderpearl.api.pipeline.DepthStencilState;
import com.mojang.renderpearl.api.pipeline.PrimitiveTopology;
import com.mojang.renderpearl.api.pipeline.RenderPassLayout;
import com.mojang.renderpearl.api.pipeline.ShaderType;
import com.mojang.renderpearl.api.pipeline.UniformType;
import com.mojang.renderpearl.api.textures.AddressMode;
import com.mojang.renderpearl.api.textures.FilterMode;
import com.mojang.renderpearl.api.textures.GpuSampler;
import com.mojang.renderpearl.api.textures.GpuTexture;
import com.mojang.renderpearl.api.textures.GpuTextureView;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.map.ArtilleryStrategicCamera;
import com.sector0.client.render.Sector0AtmosphereState.OpticsProfile;
import com.sector0.client.render.Sector0ShaderConfig.ShaderTier;
import com.sector0.client.render.Sector0ShadowBridge.DynamicTilePlan;
import com.sector0.client.render.Sector0ShadowBridge.FramePlan;
import com.sector0.client.uav.UavCameraState;
import java.io.InputStream;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.util.Optional;
import java.util.OptionalDouble;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.texture.TextureManager;
import net.minecraft.client.renderer.texture.TextureResources;
import net.minecraft.core.BlockPos;
import net.minecraft.resources.Identifier;
import net.minecraft.server.packs.resources.ResourceManager;
import net.minecraft.world.level.block.state.BlockState;
import org.joml.Matrix4f;
import org.joml.Vector4f;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

/**
 * Owns and rasterizes Sector-0's single fixed {@code 1536x1024} 3-tile offscreen Entity Shadow Atlas
 * ({@code 1024x1024} Sun/Moon ortho + {@code 512x512} Dyn0 + {@code 512x512} Dyn1 perspective).
 *
 * <p>Pre-registers the {@code R32_FLOAT} color target under {@code sector0:textures/effect/vfx/shadow_atlas.png}
 * BEFORE {@code GameRenderer.preparePostEffects()} so {@code PostChain} resolves {@code "location": "sector0:vfx/shadow_atlas"}
 * cleanly with zero vanilla core/post overrides and zero texture-close conflicts.
 */
public final class Sector0ShadowRenderer {
	private static final Logger LOGGER = LoggerFactory.getLogger("Sector0Shadows");
	public static final Identifier ATLAS_TEXTURE_ID =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "textures/effect/vfx/shadow_atlas.png");
	private static final Identifier PIPELINE_ID =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "pipeline/shadow_depth");
	private static final Identifier SHADER_ID =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "core/shadow_depth");
	private static final Vector4f CLEAR_DEPTH_COLOR = new Vector4f(1.0f, 1.0f, 1.0f, 1.0f);
	private static final int PASS_UNIFORM_BYTES = 6 * 16; // 4 (LightVp) + 1 (DepthParams) + 1 (ExcludeParams)
	private static final int MAX_SPOT_BLOCK_FACES = 1200;
	private static final float MAX_SPOT_SCAN_RANGE_M = 22.0f;

	public static final int ATLAS_COLOR_USAGE =
		GpuTexture.USAGE_RENDER_ATTACHMENT | GpuTexture.USAGE_TEXTURE_BINDING | GpuTexture.USAGE_COPY_DST;
	public static final int ATLAS_DEPTH_USAGE =
		GpuTexture.USAGE_RENDER_ATTACHMENT | GpuTexture.USAGE_COPY_DST;

	private static final Sector0ShadowCollector COLLECTOR = new Sector0ShadowCollector();

	private static final RenderPassLayout SHADOW_PASS_LAYOUT = RenderPassLayout.simple(
		"sector0_shadow_atlas",
		GpuFormat.R32_FLOAT,
		1,
		GpuFormat.D32_FLOAT
	);

	private static final VertexFormat SHADOW_VERTEX_FORMAT = VertexFormat.builder(0)
		.addAttribute("Position", GpuFormat.RGB32_FLOAT)
		.addAttribute("CasterId", GpuFormat.R32_FLOAT)
		.build();

	private static final RenderPipeline SHADOW_PIPELINE_DESC = RenderPipeline.builder()
		.withLocation(PIPELINE_ID)
		.withVertexShader(SHADER_ID)
		.withFragmentShader(SHADER_ID)
		.withBindGroupLayout(
			BindGroupLayout.builder()
				.withUniform("ShadowPassData", UniformType.UNIFORM_BUFFER)
				.build()
		)
		.withVertexBinding(0, SHADOW_VERTEX_FORMAT)
		.withPrimitiveTopology(PrimitiveTopology.TRIANGLES)
		.withCull(false)
		.withColorTargetState(new ColorTargetState(Optional.empty(), ColorTargetState.WRITE_RED))
		.withDepthStencilState(new DepthStencilState(CompareOp.LESS_THAN_OR_EQUAL, true))
		.build();

	private static TextureManager registeredManager;
	private static TextureResources atlasColorResources; // owned by TextureManager once registered
	private static GpuTexture atlasColorTexture;
	private static GpuTextureView atlasColorView;
	private static GpuTexture atlasDepthTexture; // owned by Sector0ShadowRenderer
	private static GpuTextureView atlasDepthView;
	private static CompiledRenderPipeline compiledPipeline;
	private static boolean atlasCreateFailed;
	private static boolean pipelineCompileFailed;

	// Per-frame state latched during COLLECT_SUBMITS
	private static boolean frameCollecting;
	private static boolean frameRendered;
	private static double frameCamX;
	private static double frameCamY;
	private static double frameCamZ;
	private static float frameCamFwdX = 0.0f;
	private static float frameCamFwdY = 0.0f;
	private static float frameCamFwdZ = -1.0f;
	private static ClientLevel frameLevel;
	private static Sector0AtmosphereState frameAtmState;
	private static OpticsProfile frameOptics = OpticsProfile.SUPPRESSED;
	private static ShaderTier frameTier = ShaderTier.OFF;
	private static float frameCollectRangeM;

	// Reusable scratch buffers for GPU upload (zero per-frame heap churn)
	private static ByteBuffer vertexUploadBuf;
	private static final ByteBuffer PASS_UNIFORM_BUF = ByteBuffer.allocateDirect(PASS_UNIFORM_BYTES)
		.order(ByteOrder.nativeOrder());

	private Sector0ShadowRenderer() {
	}

	public static Sector0ShadowCollector collector() {
		return COLLECTOR;
	}

	public static boolean isCollecting() {
		return frameCollecting;
	}

	public static float collectRangeM() {
		return frameCollectRangeM;
	}

	/**
	 * Pre-registers the {@code 1536x1024 R32_FLOAT} atlas color texture in {@link TextureManager} before
	 * {@code GameRenderer.preparePostEffects()} compiles/loads {@code PostChain}s. Safe to call every frame.
	 */
	public static void ensureRegistered(TextureManager textureManager) {
		if (textureManager == null || atlasCreateFailed) {
			return;
		}
		if (registeredManager == textureManager
			&& atlasColorTexture != null && !atlasColorTexture.isClosed()
			&& atlasColorView != null && !atlasColorView.isClosed()
			&& atlasDepthTexture != null && !atlasDepthTexture.isClosed()
			&& atlasDepthView != null && !atlasDepthView.isClosed()) {
			return;
		}
		GpuDevice device = RenderSystem.tryGetDevice();
		if (device == null) {
			return;
		}
		closeDepthOnly();
		GpuTexture colorTex = null;
		GpuTextureView colorView = null;
		GpuSampler sampler = null;
		GpuTexture depthTex = null;
		GpuTextureView depthView = null;
		boolean registeredInManager = false;
		try {
			colorTex = device.createTexture(
				() -> "sector0_shadow_atlas_color",
				ATLAS_COLOR_USAGE,
				GpuFormat.R32_FLOAT,
				Sector0ShadowBridge.ATLAS_WIDTH,
				Sector0ShadowBridge.ATLAS_HEIGHT,
				1,
				1
			);
			colorView = device.createTextureView(colorTex);
			sampler = device.createSampler(
				AddressMode.CLAMP_TO_EDGE,
				AddressMode.CLAMP_TO_EDGE,
				FilterMode.NEAREST,
				FilterMode.NEAREST,
				1,
				OptionalDouble.empty()
			);

			depthTex = device.createTexture(
				() -> "sector0_shadow_atlas_depth",
				ATLAS_DEPTH_USAGE,
				GpuFormat.D32_FLOAT,
				Sector0ShadowBridge.ATLAS_WIDTH,
				Sector0ShadowBridge.ATLAS_HEIGHT,
				1,
				1
			);
			depthView = device.createTextureView(depthTex);

			CommandEncoder encoder = device.createCommandEncoder();
			encoder.clearColorAndDepthTextures(colorTex, CLEAR_DEPTH_COLOR, depthTex, 1.0);
			encoder.submit();

			TextureResources resources = new TextureResources(colorTex, colorView, sampler);
			textureManager.register(ATLAS_TEXTURE_ID, resources);
			registeredInManager = true;

			registeredManager = textureManager;
			atlasColorResources = resources;
			atlasColorTexture = colorTex;
			atlasColorView = colorView;
			atlasDepthTexture = depthTex;
			atlasDepthView = depthView;
		} catch (Throwable t) {
			atlasCreateFailed = true;
			LOGGER.error("Failed to create/register Sector-0 shadow atlas textures; disabling shadow pass safely", t);
			safeClose(depthView);
			safeClose(depthTex);
			if (!registeredInManager) {
				safeClose(colorView);
				safeClose(sampler);
				safeClose(colorTex);
			}
			closeDepthOnly();
			registeredManager = null;
			atlasColorResources = null;
			atlasColorTexture = null;
			atlasColorView = null;
		}
	}

	private static void safeClose(AutoCloseable c) {
		if (c != null) {
			try {
				c.close();
			} catch (Throwable ignored) {
			}
		}
	}

	/**
	 * Starts entity shadow collection for the current frame during {@code COLLECT_SUBMITS}.
	 */
	public static void beginFrame(
		ClientLevel level,
		double camX, double camY, double camZ,
		float camFwdX, float camFwdY, float camFwdZ,
		Sector0AtmosphereState atmState,
		OpticsProfile optics,
		ShaderTier tier
	) {
		COLLECTOR.clear();
		frameRendered = false;
		frameLevel = level;
		frameCamX = camX;
		frameCamY = camY;
		frameCamZ = camZ;
		frameCamFwdX = camFwdX;
		frameCamFwdY = camFwdY;
		frameCamFwdZ = camFwdZ;
		frameAtmState = atmState;
		frameOptics = optics != null ? optics : OpticsProfile.SUPPRESSED;
		frameTier = tier != null ? tier : ShaderTier.OFF;

		boolean enabled = level != null
			&& frameTier != ShaderTier.OFF
			&& Sector0ShaderConfig.entityShadowsEnabled()
			&& !Sector0ShaderBridge.isIrisShaderActive()
			&& !frameOptics.suppressFog()
			&& frameOptics.scopeAtten01() > 0.01f;
		frameCollecting = enabled;
		frameCollectRangeM = enabled ? Sector0ShadowBridge.sunHalfExtentForTier(frameTier) : 0.0f;
		if (!enabled) {
			Sector0ShadowBridge.resetFrame();
		}
	}

	/**
	 * Called from {@code PostPassMixin} strictly on passes declaring {@code Sector0ShadowData}
	 * AFTER {@code Sector0ShaderBridge.bindPerFrameUniforms()} has sorted the top 16 dynamic lights.
	 * Renders all 3 atlas tiles once per frame and packs {@link Sector0ShadowBridge}.
	 */
	public static void renderAtlasIfNeeded() {
		if (frameRendered) {
			return;
		}
		frameRendered = true;
		frameCollecting = false;

		Minecraft mc = Minecraft.getInstance();
		if (mc != null && mc.getTextureManager() != null) {
			ensureRegistered(mc.getTextureManager());
		}

		GpuDevice device = RenderSystem.tryGetDevice();
		if (device == null || atlasColorView == null || atlasDepthView == null
			|| atlasColorTexture == null || atlasColorTexture.isClosed()
			|| atlasDepthTexture == null || atlasDepthTexture.isClosed()) {
			Sector0ShadowBridge.resetFrame();
			return;
		}

		boolean zZeroToOne = device.getDeviceInfo().isZZeroToOne();
		FramePlan plan = Sector0ShadowBridge.planFrame(
			frameAtmState,
			frameOptics,
			frameTier,
			Sector0ShaderConfig.entityShadowsEnabled(),
			Sector0ShaderConfig.dynamicLightsEnabled(),
			frameCamX, frameCamY, frameCamZ,
			frameCamFwdX, frameCamFwdY, frameCamFwdZ,
			zZeroToOne,
			Sector0ShaderBridge.sortedLightCount()
		);
		Sector0ShadowBridge.setFramePlan(plan);

		if (!plan.active()) {
			// Clear atlas to 1.0 so no stale silhouette lingers when toggling off/indoors
			CommandEncoder encoder = device.createCommandEncoder();
			encoder.clearColorAndDepthTextures(atlasColorTexture, CLEAR_DEPTH_COLOR, atlasDepthTexture, 1.0);
			encoder.submit();
			return;
		}

		CompiledRenderPipeline pipeline = ensurePipeline(mc);
		if (pipeline == null) {
			Sector0ShadowBridge.resetFrame();
			return;
		}

		int entityVertexCount = COLLECTOR.vertexCount();
		if (frameLevel != null && (plan.dyn0().isSpot() || plan.dyn1().isSpot())) {
			collectSpotBlockOccluders(frameLevel, plan.dyn0(), plan.dyn1(), frameCamX, frameCamY, frameCamZ);
		}
		int totalVertexCount = COLLECTOR.vertexCount();

		CommandEncoder encoder = device.createCommandEncoder();
		if (totalVertexCount <= 0) {
			encoder.clearColorAndDepthTextures(atlasColorTexture, CLEAR_DEPTH_COLOR, atlasDepthTexture, 1.0);
			encoder.submit();
			return;
		}

		try {
			GpuBufferSlice vertexSlice = uploadVertexData(encoder, totalVertexCount);
			float orthoZScale = zZeroToOne ? 1.0f : 0.5f;
			float orthoZBias = zZeroToOne ? 0.0f : 0.5f;

			GpuBufferSlice sunUbo = (plan.sunShadowStrength() > 0.01f && entityVertexCount > 0)
				? uploadPassUniform(encoder, plan.sunRenderVp(), false, 1.0f, orthoZScale, orthoZBias, 0)
				: null;
			GpuBufferSlice dyn0Ubo = plan.dyn0().active()
				? uploadPassUniform(encoder, plan.dyn0().renderVp(), true, 1.0f / Math.max(plan.dyn0().farM(), 1.0f), 1.0f, 0.0f, plan.dyn0().excludeCasterId())
				: null;
			GpuBufferSlice dyn1Ubo = plan.dyn1().active()
				? uploadPassUniform(encoder, plan.dyn1().renderVp(), true, 1.0f / Math.max(plan.dyn1().farM(), 1.0f), 1.0f, 0.0f, plan.dyn1().excludeCasterId())
				: null;

			try (RenderPass pass = encoder.createRenderPass(
				() -> "sector0_shadow_atlas",
				SHADOW_PASS_LAYOUT,
				atlasColorView,
				Optional.of(CLEAR_DEPTH_COLOR),
				atlasDepthView,
				OptionalDouble.of(1.0)
			)) {
				pass.setPipeline(pipeline);
				pass.setVertexBuffer(0, vertexSlice);

				// Tile 0 (1024x1024): Sun / Moon orthographic entities-only shadow map
				if (sunUbo != null) {
					pass.setViewport(0, 0, Sector0ShadowBridge.SUN_TILE_SIZE, Sector0ShadowBridge.SUN_TILE_SIZE);
					pass.enableScissor(0, 0, Sector0ShadowBridge.SUN_TILE_SIZE, Sector0ShadowBridge.SUN_TILE_SIZE);
					pass.setUniform("ShadowPassData", sunUbo);
					pass.draw(entityVertexCount, 1, 0, 0);
				}

				// Tile 1 (512x512 bottom-right): Dyn0 dynamic light (entities + spotlight wall occluders)
				if (dyn0Ubo != null) {
					pass.setViewport(
						Sector0ShadowBridge.SUN_TILE_SIZE, 0,
						Sector0ShadowBridge.DYN_TILE_SIZE, Sector0ShadowBridge.DYN_TILE_SIZE
					);
					pass.enableScissor(
						Sector0ShadowBridge.SUN_TILE_SIZE, 0,
						Sector0ShadowBridge.DYN_TILE_SIZE, Sector0ShadowBridge.DYN_TILE_SIZE
					);
					pass.setUniform("ShadowPassData", dyn0Ubo);
					pass.draw(totalVertexCount, 1, 0, 0);
				}

				// Tile 2 (512x512 top-right): Dyn1 dynamic light (entities + spotlight wall occluders)
				if (dyn1Ubo != null) {
					pass.setViewport(
						Sector0ShadowBridge.SUN_TILE_SIZE, Sector0ShadowBridge.DYN_TILE_SIZE,
						Sector0ShadowBridge.DYN_TILE_SIZE, Sector0ShadowBridge.DYN_TILE_SIZE
					);
					pass.enableScissor(
						Sector0ShadowBridge.SUN_TILE_SIZE, Sector0ShadowBridge.DYN_TILE_SIZE,
						Sector0ShadowBridge.DYN_TILE_SIZE, Sector0ShadowBridge.DYN_TILE_SIZE
					);
					pass.setUniform("ShadowPassData", dyn1Ubo);
					pass.draw(totalVertexCount, 1, 0, 0);
				}

				pass.disableScissor();
			}
			encoder.submit();
		} catch (Throwable t) {
			LOGGER.error("Sector-0 shadow atlas pass failed; falling back safely", t);
			Sector0ShadowBridge.resetFrame();
		}
	}

	/**
	 * Live-safe check called by {@code EntityRendererMixin} during {@code extractVisibleEntities()}
	 * (before {@code COLLECT_SUBMITS}) to suppress Minecraft's circular player blob shadow inside
	 * our silhouette shadow range.
	 */
	public static boolean shouldSuppressVanillaPlayerBlobShadow(double distanceToCameraSq) {
		ShaderTier tier = Sector0ShaderConfig.tier();
		if (tier == ShaderTier.OFF || !Sector0ShaderConfig.entityShadowsEnabled() || Sector0ShaderBridge.isIrisShaderActive()) {
			return false;
		}
		if (ArtilleryStrategicCamera.shared().isActive() || UavCameraState.shared().isActive()) {
			return false;
		}
		var optics = Sector0ClientMod.opticsState();
		if (optics.isFlirActive() || optics.isNvgActive() || Sector0ClientMod.weaponClientState().isInfantryNvgActive()) {
			return false;
		}
		FramePlan last = Sector0ShadowBridge.lastFramePlan();
		boolean hasAnyShadowSource = Sector0AtmosphereState.shared().skyExposure01() >= 0.12f
			|| (last.active() && (last.dyn0().active() || last.dyn1().active()));
		if (!hasAnyShadowSource) {
			return false;
		}
		float maxR = Math.max(Sector0ShadowBridge.sunHalfExtentForTier(tier) - 2.0f, 4.0f);
		return distanceToCameraSq <= (double) maxR * (double) maxR;
	}

	private static GpuBufferSlice uploadVertexData(CommandEncoder encoder, int vertexCount) {
		int floatCount = vertexCount * Sector0ShadowCollector.FLOATS_PER_VERTEX;
		int byteCount = floatCount * Float.BYTES;
		if (vertexUploadBuf == null || vertexUploadBuf.capacity() < byteCount) {
			int cap = Math.max(byteCount, 65536);
			vertexUploadBuf = ByteBuffer.allocateDirect(cap).order(ByteOrder.nativeOrder());
		}
		vertexUploadBuf.clear();
		vertexUploadBuf.asFloatBuffer().put(COLLECTOR.rawData(), 0, floatCount);
		vertexUploadBuf.limit(byteCount);
		return encoder.transientMemory().uploadGpu(vertexUploadBuf, 16L, GpuBuffer.USAGE_VERTEX);
	}

	private static GpuBufferSlice uploadPassUniform(
		CommandEncoder encoder,
		Matrix4f lightVp,
		boolean isPerspective,
		float invFarM,
		float orthoZScale,
		float orthoZBias,
		int excludeCasterId
	) {
		PASS_UNIFORM_BUF.clear();
		PASS_UNIFORM_BUF.putFloat(lightVp.m00()).putFloat(lightVp.m01()).putFloat(lightVp.m02()).putFloat(lightVp.m03());
		PASS_UNIFORM_BUF.putFloat(lightVp.m10()).putFloat(lightVp.m11()).putFloat(lightVp.m12()).putFloat(lightVp.m13());
		PASS_UNIFORM_BUF.putFloat(lightVp.m20()).putFloat(lightVp.m21()).putFloat(lightVp.m22()).putFloat(lightVp.m23());
		PASS_UNIFORM_BUF.putFloat(lightVp.m30()).putFloat(lightVp.m31()).putFloat(lightVp.m32()).putFloat(lightVp.m33());
		PASS_UNIFORM_BUF.putFloat(isPerspective ? 1.0f : 0.0f).putFloat(invFarM).putFloat(orthoZScale).putFloat(orthoZBias);
		PASS_UNIFORM_BUF.putFloat((float) excludeCasterId).putFloat(0.0f).putFloat(0.0f).putFloat(0.0f);
		PASS_UNIFORM_BUF.flip();
		return encoder.transientMemory().uploadGpu(PASS_UNIFORM_BUF, 256L, GpuBuffer.USAGE_UNIFORM);
	}

	private static CompiledRenderPipeline ensurePipeline(Minecraft mc) {
		if (compiledPipeline != null) {
			return compiledPipeline;
		}
		if (pipelineCompileFailed) {
			return null;
		}
		try (ShaderSource source = createShadowShaderSource(mc != null ? mc.getResourceManager() : null)) {
			compiledPipeline = RenderSystem.getPipelineBuilder()
				.compilePipeline(SHADOW_PIPELINE_DESC, SHADOW_PASS_LAYOUT.subpass(0), source)
				.finishCompile();
			return compiledPipeline;
		} catch (Throwable t) {
			pipelineCompileFailed = true;
			LOGGER.error("Failed to compile Sector-0 shadow_depth pipeline", t);
			return null;
		}
	}

	private static ShaderSource createShadowShaderSource(ResourceManager resourceManager) {
		return new ShaderSource() {
			@Override
			public String getShader(Identifier id, ShaderType type) {
				String ext = type == ShaderType.VERTEX ? ".vsh" : ".fsh";
				Identifier resId = Identifier.fromNamespaceAndPath(id.getNamespace(), "shaders/" + id.getPath() + ext);
				if (resourceManager != null) {
					var opt = resourceManager.getResource(resId);
					if (opt.isPresent()) {
						try (InputStream in = opt.get().open()) {
							return new String(in.readAllBytes(), StandardCharsets.UTF_8);
						} catch (Throwable ignored) {
						}
					}
				}
				String cp = "assets/" + id.getNamespace() + "/shaders/" + id.getPath() + ext;
				try (InputStream in = Sector0ShadowRenderer.class.getClassLoader().getResourceAsStream(cp)) {
					if (in != null) {
						return new String(in.readAllBytes(), StandardCharsets.UTF_8);
					}
				} catch (Throwable ignored) {
				}
				return null;
			}

			@Override
			public CachedIncludeSource getInclude(Identifier id) {
				return null;
			}

			@Override
			public void close() {
			}
		};
	}

	/**
	 * Scans exposed vertical wall & ceiling faces of solid opaque blocks inside active spotlight cones
	 * (capped at {@value #MAX_SPOT_SCAN_RANGE_M} m and {@value #MAX_SPOT_BLOCK_FACES} faces) so headlights
	 * and flashlights stop cleanly at solid walls/pillars without self-shadowing flat ground.
	 */
	private static void collectSpotBlockOccluders(
		ClientLevel level,
		DynamicTilePlan dyn0,
		DynamicTilePlan dyn1,
		double camX, double camY, double camZ
	) {
		boolean s0 = dyn0.active() && dyn0.isSpot();
		boolean s1 = dyn1.active() && dyn1.isSpot();
		if (!s0 && !s1) {
			return;
		}
		int minX = Integer.MAX_VALUE, minY = Integer.MAX_VALUE, minZ = Integer.MAX_VALUE;
		int maxX = Integer.MIN_VALUE, maxY = Integer.MIN_VALUE, maxZ = Integer.MIN_VALUE;
		float minLampY = Float.POSITIVE_INFINITY;
		for (int t = 0; t < 2; t++) {
			DynamicTilePlan tile = t == 0 ? dyn0 : dyn1;
			if (!tile.active() || !tile.isSpot()) {
				continue;
			}
			double ox = camX + tile.relX();
			double oy = camY + tile.relY();
			double oz = camZ + tile.relZ();
			minLampY = Math.min(minLampY, (float) oy);
			float range = Math.min(tile.farM(), MAX_SPOT_SCAN_RANGE_M);
			float halfAng = (float) Math.acos(Math.clamp(tile.cosOuter(), -0.95f, 0.995f));
			double tipR = Math.min(range * Math.tan(Math.min(halfAng, 1.0f)), 11.0);
			double tx = ox + tile.dirX() * range;
			double ty = oy + tile.dirY() * range;
			double tz = oz + tile.dirZ() * range;

			minX = Math.min(minX, (int) Math.floor(Math.min(ox, tx) - tipR));
			maxX = Math.max(maxX, (int) Math.ceil(Math.max(ox, tx) + tipR));
			minY = Math.min(minY, (int) Math.floor(Math.min(oy, ty) - Math.min(tipR, 5.0)));
			maxY = Math.max(maxY, (int) Math.ceil(Math.max(oy, ty) + Math.min(tipR, 6.0)));
			minZ = Math.min(minZ, (int) Math.floor(Math.min(oz, tz) - tipR));
			maxZ = Math.max(maxZ, (int) Math.ceil(Math.max(oz, tz) + tipR));
		}
		// Hard-clamp scan volume so wide/far spotlights stay ultra-fast (< 0.05 ms CPU)
		int camBx = (int) Math.floor(camX);
		int camBy = (int) Math.floor(camY);
		int camBz = (int) Math.floor(camZ);
		minX = Math.max(minX, camBx - 24);
		maxX = Math.min(maxX, camBx + 24);
		minY = Math.max(minY, Math.max(level.getMinY(), camBy - 8));
		maxY = Math.min(maxY, Math.min(level.getMaxY() - 1, camBy + 10));
		minZ = Math.max(minZ, camBz - 24);
		maxZ = Math.min(maxZ, camBz + 24);

		BlockPos.MutableBlockPos bp = new BlockPos.MutableBlockPos();
		BlockPos.MutableBlockPos nb = new BlockPos.MutableBlockPos();
		int emittedFaces = 0;

		for (int bx = minX; bx <= maxX && emittedFaces < MAX_SPOT_BLOCK_FACES; bx++) {
			for (int bz = minZ; bz <= maxZ && emittedFaces < MAX_SPOT_BLOCK_FACES; bz++) {
				for (int by = minY; by <= maxY && emittedFaces < MAX_SPOT_BLOCK_FACES; by++) {
					float rx = (float) (bx + 0.5 - camX);
					float ry = (float) (by + 0.5 - camY);
					float rz = (float) (bz + 0.5 - camZ);
					if (!(s0 && inSpotCone(dyn0, rx, ry, rz)) && !(s1 && inSpotCone(dyn1, rx, ry, rz))) {
						continue;
					}
					bp.set(bx, by, bz);
					BlockState st = level.getBlockState(bp);
					if (!st.isSolidRender()) {
						continue;
					}
					float x0 = (float) (bx - camX);
					float y0 = (float) (by - camY);
					float z0 = (float) (bz - camZ);
					float x1 = x0 + 1.0f;
					float y1 = y0 + 1.0f;
					float z1 = z0 + 1.0f;

					// Exposed vertical wall faces (-X, +X, -Z, +Z)
					if (!level.getBlockState(nb.set(bx - 1, by, bz)).isSolidRender()) {
						COLLECTOR.emitQuad(x0, y0, z0, x0, y0, z1, x0, y1, z1, x0, y1, z0, 0);
						if (++emittedFaces >= MAX_SPOT_BLOCK_FACES) break;
					}
					if (!level.getBlockState(nb.set(bx + 1, by, bz)).isSolidRender()) {
						COLLECTOR.emitQuad(x1, y0, z1, x1, y0, z0, x1, y1, z0, x1, y1, z1, 0);
						if (++emittedFaces >= MAX_SPOT_BLOCK_FACES) break;
					}
					if (!level.getBlockState(nb.set(bx, by, bz - 1)).isSolidRender()) {
						COLLECTOR.emitQuad(x1, y0, z0, x0, y0, z0, x0, y1, z0, x1, y1, z0, 0);
						if (++emittedFaces >= MAX_SPOT_BLOCK_FACES) break;
					}
					if (!level.getBlockState(nb.set(bx, by, bz + 1)).isSolidRender()) {
						COLLECTOR.emitQuad(x0, y0, z1, x1, y0, z1, x1, y1, z1, x0, y1, z1, 0);
						if (++emittedFaces >= MAX_SPOT_BLOCK_FACES) break;
					}
					// Exposed ceiling (-Y) and elevated ledges (+Y above ground floor)
					if (!level.getBlockState(nb.set(bx, by - 1, bz)).isSolidRender()) {
						COLLECTOR.emitQuad(x0, y0, z0, x1, y0, z0, x1, y0, z1, x0, y0, z1, 0);
						if (++emittedFaces >= MAX_SPOT_BLOCK_FACES) break;
					}
					if ((by + 1) > minLampY - 0.75f && !level.getBlockState(nb.set(bx, by + 1, bz)).isSolidRender()) {
						COLLECTOR.emitQuad(x0, y1, z1, x1, y1, z1, x1, y1, z0, x0, y1, z0, 0);
						if (++emittedFaces >= MAX_SPOT_BLOCK_FACES) break;
					}
				}
			}
		}
	}

	private static boolean inSpotCone(DynamicTilePlan tile, float rx, float ry, float rz) {
		float vx = rx - tile.relX();
		float vy = ry - tile.relY();
		float vz = rz - tile.relZ();
		float proj = vx * tile.dirX() + vy * tile.dirY() + vz * tile.dirZ();
		float maxR = Math.min(tile.farM(), MAX_SPOT_SCAN_RANGE_M) + 1.0f;
		if (proj < 0.4f || proj > maxR) {
			return false;
		}
		float distSq = vx * vx + vy * vy + vz * vz;
		if (distSq > maxR * maxR || distSq < 0.25f) {
			return false;
		}
		float cosVal = proj / (float) Math.sqrt(distSq);
		return cosVal >= tile.cosOuter() - 0.14f;
	}

	private static void closeDepthOnly() {
		if (atlasDepthView != null) {
			try {
				atlasDepthView.close();
			} catch (Throwable ignored) {
			}
			atlasDepthView = null;
		}
		if (atlasDepthTexture != null) {
			try {
				atlasDepthTexture.close();
			} catch (Throwable ignored) {
			}
			atlasDepthTexture = null;
		}
	}

	public static void close() {
		closeDepthOnly();
		if (compiledPipeline != null) {
			try {
				compiledPipeline.close();
			} catch (Throwable ignored) {
			}
			compiledPipeline = null;
		}
		atlasCreateFailed = false;
		pipelineCompileFailed = false;
		registeredManager = null;
		atlasColorResources = null;
		atlasColorTexture = null;
		atlasColorView = null;
		vertexUploadBuf = null;
		frameCollecting = false;
		frameRendered = false;
		frameLevel = null;
		COLLECTOR.clear();
		Sector0ShadowBridge.close();
	}
}

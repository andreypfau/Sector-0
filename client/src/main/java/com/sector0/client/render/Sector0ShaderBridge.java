package com.sector0.client.render;

import com.mojang.blaze3d.buffers.Std140Builder;
import com.mojang.renderpearl.api.buffers.GpuBuffer;
import com.mojang.renderpearl.api.buffers.GpuBufferSlice;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.map.ArtilleryStrategicCamera;
import com.sector0.client.render.Sector0ShaderConfig.ShaderTier;
import com.sector0.client.vfx.ConcussionController;
import java.util.Arrays;
import java.util.Collections;
import java.util.Comparator;
import java.util.IdentityHashMap;
import java.util.Map;
import java.util.Set;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.LevelTargetBundle;
import net.minecraft.client.renderer.MappableRingBuffer;
import net.minecraft.resources.Identifier;
import org.joml.Matrix4f;
import org.joml.Vector4f;

/**
 * Per-frame zero-allocation uniform bridge between Sector-0 world/VFX state and MC 26.4 PostPass shaders.
 * Packs camera inverse view-projection, environment lighting, shader toggles, and up to 16 dynamic lights
 * (diffused tank headlights, cannon/MG muzzle flashes, explosions, blowout jets, hot barrels).
 */
public final class Sector0ShaderBridge {
	public static final String UNIFORM_BLOCK_NAME = "Sector0ShaderData";
	public static final int MAX_LIGHTS = 16;
	// 4 (InvVp) + 4 (Params0..2 + SkyColor) + 16 * 3 (LPosR, LDirC, LColI) + 1 (ConcussionParams) = 57 vec4 = 912 bytes.
	public static final int UBO_VEC4_COUNT = 57;
	public static final int UBO_SIZE_BYTES = UBO_VEC4_COUNT * 16;

	private static final int RING_BUFFER_USAGE = 130; // USAGE_UNIFORM (128) | USAGE_MAP_WRITE (2)
	private static final Identifier CINEMA_LOW_ID = Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "cinema_low");
	private static final Identifier CINEMA_MEDIUM_ID = Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "cinema_medium");
	private static final Identifier CINEMA_HIGH_ID = Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "cinema_high");
	public static final Identifier CONCUSSION_POST_EFFECT_ID =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "concussion");

	public static final class PackedLight {
		float relX, relY, relZ, rangeM;
		float dirX, dirY, dirZ, cosOuter; // cosOuter <= -1.5 => omnidirectional point light
		float r, g, b, intensity;
		float priority;
		int ownerEntityId;

		void setSpot(
			float relX, float relY, float relZ, float rangeM,
			float dirX, float dirY, float dirZ, float cosOuter,
			float r, float g, float b, float intensity, float priority,
			int ownerEntityId
		) {
			this.relX = relX;
			this.relY = relY;
			this.relZ = relZ;
			this.rangeM = rangeM;
			this.dirX = dirX;
			this.dirY = dirY;
			this.dirZ = dirZ;
			this.cosOuter = cosOuter;
			this.r = r;
			this.g = g;
			this.b = b;
			this.intensity = intensity;
			this.priority = priority;
			this.ownerEntityId = ownerEntityId;
		}

		void setPoint(
			float relX, float relY, float relZ, float rangeM,
			float r, float g, float b, float intensity, float priority,
			int ownerEntityId
		) {
			setSpot(relX, relY, relZ, rangeM, 0.0f, -1.0f, 0.0f, -2.0f, r, g, b, intensity, priority, ownerEntityId);
		}

		public float relX() { return relX; }
		public float relY() { return relY; }
		public float relZ() { return relZ; }
		public float rangeM() { return rangeM; }
		public float dirX() { return dirX; }
		public float dirY() { return dirY; }
		public float dirZ() { return dirZ; }
		public float cosOuter() { return cosOuter; }
		public float intensity() { return intensity; }
		public int ownerEntityId() { return ownerEntityId; }
		public boolean isSpot() { return cosOuter > -1.5f; }
	}

	private static final Matrix4f INV_VIEW_PROJ = new Matrix4f();
	private static final Matrix4f VIEW_PROJ = new Matrix4f();
	private static final Matrix4f TMP_VIEW_PROJ = new Matrix4f();
	private static final PackedLight[] LIGHT_POOL = new PackedLight[64];
	private static final PackedLight[] SORT_VIEW = new PackedLight[64];
	private static int pendingLightCount;
	private static int sortedLightCount;

	private static float frameNightFactor;
	private static float frameRainLevel;
	private static float frameSkyR = 0.55f;
	private static float frameSkyG = 0.68f;
	private static float frameSkyB = 0.85f;
	private static float frameTimeSec;
	private static double frameCamX;
	private static double frameCamY;
	private static double frameCamZ;
	private static boolean frameFirstPersonOnFoot;
	public static boolean renderingClassicClouds;
	private static boolean frameHasValidCamera;
	private static boolean frameUploaded;
	private static boolean activeThisFrame;
	private static Boolean irisLoadedCache;
	private static Boolean irisActiveTestOverride;
	private static Object irisApiInstanceCache;
	private static java.lang.reflect.Method irisShaderInUseMethodCache;
	private static boolean irisReflectionResolved;

	private static MappableRingBuffer ringBuffer;
	private static final Set<GpuBuffer> OWNED_RING_BUFFERS = Collections.newSetFromMap(new IdentityHashMap<>());

	static {
		for (int i = 0; i < LIGHT_POOL.length; i++) {
			LIGHT_POOL[i] = new PackedLight();
		}
	}

	private Sector0ShaderBridge() {
	}

	public static void beginFrame(
		Matrix4f projectionMatrix,
		Matrix4f viewRotationMatrix,
		float nightFactor,
		float rainLevel,
		float skyR, float skyG, float skyB,
		boolean firstPersonOnFoot
	) {
		beginFrame(
			projectionMatrix, viewRotationMatrix,
			nightFactor, rainLevel, skyR, skyG, skyB,
			firstPersonOnFoot, 0.0, 0.0, 0.0
		);
	}

	public static void beginFrame(
		Matrix4f projectionMatrix,
		Matrix4f viewRotationMatrix,
		float nightFactor,
		float rainLevel,
		float skyR, float skyG, float skyB,
		boolean firstPersonOnFoot,
		double camX, double camY, double camZ
	) {
		pendingLightCount = 0;
		sortedLightCount = 0;
		frameUploaded = false;
		frameNightFactor = Math.clamp(Float.isFinite(nightFactor) ? nightFactor : 0.0f, 0.0f, 1.0f);
		frameRainLevel = Math.clamp(Float.isFinite(rainLevel) ? rainLevel : 0.0f, 0.0f, 1.0f);
		frameSkyR = Math.clamp(Float.isFinite(skyR) ? skyR : 0.5f, 0.0f, 1.0f);
		frameSkyG = Math.clamp(Float.isFinite(skyG) ? skyG : 0.6f, 0.0f, 1.0f);
		frameSkyB = Math.clamp(Float.isFinite(skyB) ? skyB : 0.75f, 0.0f, 1.0f);
		frameFirstPersonOnFoot = firstPersonOnFoot;
		frameCamX = Double.isFinite(camX) ? camX : 0.0;
		frameCamY = Double.isFinite(camY) ? camY : 0.0;
		frameCamZ = Double.isFinite(camZ) ? camZ : 0.0;
		frameTimeSec = (float) ((System.nanoTime() & 0x3FFF_FFFF_FFFFL) * 1e-9);
		if (projectionMatrix != null && viewRotationMatrix != null) {
			TMP_VIEW_PROJ.set(projectionMatrix).mul(viewRotationMatrix);
			float det = TMP_VIEW_PROJ.determinant();
			if (Float.isFinite(det) && Math.abs(det) > 1e-12f) {
				VIEW_PROJ.set(TMP_VIEW_PROJ);
				TMP_VIEW_PROJ.invert(INV_VIEW_PROJ);
				frameHasValidCamera = true;
			} else {
				frameHasValidCamera = false;
			}
		} else {
			frameHasValidCamera = false;
		}
	}

	/**
	 * Packs localized glare screen coordinates {@code u, v in [-0.5, 1.5]} into a single float
	 * stored in {@code Params2.w} (zero UBO growth). Returns {@code -1.0f} for non-finite inputs.
	 */
	public static float packScreenGlareUv(float u, float v) {
		if (!Float.isFinite(u) || !Float.isFinite(v)) {
			return -1.0f;
		}
		float nu = Math.clamp((u + 0.5f) * 0.5f, 0.0f, 1.0f);
		float nv = Math.clamp((v + 0.5f) * 0.5f, 0.0f, 1.0f);
		int iu = Math.clamp(Math.round(nu * 999.0f), 0, 999);
		int iv = Math.clamp(Math.round(nv * 999.0f), 0, 999);
		return iu + (iv + 0.5f) / 1000.0f;
	}

	/**
	 * Mirrors the GLSL decode formula in {@code s0_concussion.fsh} for unit testing.
	 */
	public static float[] unpackScreenGlareUv(float packed) {
		if (!Float.isFinite(packed) || packed < 0.0f) {
			return new float[] {0.5f, 0.5f};
		}
		float iu = (float) Math.floor(packed);
		float ivFrac = packed - iu;
		float u = Math.clamp(iu / 999.0f, 0.0f, 1.0f) * 2.0f - 0.5f;
		float v = Math.clamp((ivFrac * 1000.0f - 0.5f) / 999.0f, 0.0f, 1.0f) * 2.0f - 0.5f;
		return new float[] {u, v};
	}

	/**
	 * Projects a camera-relative world point into packed {@code Params2.w} glare coordinates.
	 * Returns {@code -1.0f} when the blast lies behind the camera ({@code clip.w <= 1e-4}) or far outside FOV.
	 */
	public static float projectWorldToPackedGlareUv(Matrix4f viewProj, double relX, double relY, double relZ) {
		if (viewProj == null || !Double.isFinite(relX) || !Double.isFinite(relY) || !Double.isFinite(relZ)) {
			return -1.0f;
		}
		Vector4f clip = new Vector4f((float) relX, (float) relY, (float) relZ, 1.0f).mul(viewProj);
		if (!Float.isFinite(clip.x) || !Float.isFinite(clip.y) || !Float.isFinite(clip.w) || clip.w <= 1e-4f) {
			return -1.0f;
		}
		float u = (clip.x / clip.w) * 0.5f + 0.5f;
		float v = (clip.y / clip.w) * 0.5f + 0.5f;
		if (!Float.isFinite(u) || !Float.isFinite(v) || u < -0.5f || u > 1.5f || v < -0.5f || v > 1.5f) {
			return -1.0f;
		}
		return packScreenGlareUv(u, v);
	}

	public static void addSpotLight(
		double worldX, double worldY, double worldZ,
		double camX, double camY, double camZ,
		float dirX, float dirY, float dirZ,
		float coneHalfAngleRad,
		float rangeM,
		float r, float g, float b,
		float intensity
	) {
		addSpotLight(
			worldX, worldY, worldZ, camX, camY, camZ,
			dirX, dirY, dirZ, coneHalfAngleRad, rangeM, r, g, b, intensity, 0
		);
	}

	public static void addSpotLight(
		double worldX, double worldY, double worldZ,
		double camX, double camY, double camZ,
		float dirX, float dirY, float dirZ,
		float coneHalfAngleRad,
		float rangeM,
		float r, float g, float b,
		float intensity,
		int ownerEntityId
	) {
		if (pendingLightCount >= LIGHT_POOL.length || intensity <= 0.005f || rangeM <= 0.25f) {
			return;
		}
		float rx = (float) (worldX - camX);
		float ry = (float) (worldY - camY);
		float rz = (float) (worldZ - camZ);
		float distSq = rx * rx + ry * ry + rz * rz;
		float cullR = rangeM + (rangeM >= 24.0f ? 280.0f : 48.0f);
		if (!Float.isFinite(distSq) || distSq > cullR * cullR) {
			return;
		}
		float dLen = (float) Math.sqrt(dirX * dirX + dirY * dirY + dirZ * dirZ);
		if (dLen < 1e-5f) {
			return;
		}
		float cosOuter = (float) Math.cos(Math.clamp(coneHalfAngleRad, 0.08f, 1.35f));
		float priority = (intensity * rangeM * 1.4f) / (4.0f + (float) Math.sqrt(distSq));
		LIGHT_POOL[pendingLightCount++].setSpot(
			rx, ry, rz, rangeM,
			dirX / dLen, dirY / dLen, dirZ / dLen, cosOuter,
			r, g, b, intensity, priority, ownerEntityId
		);
	}

	public static void addPointLight(
		double worldX, double worldY, double worldZ,
		double camX, double camY, double camZ,
		float rangeM,
		float r, float g, float b,
		float intensity
	) {
		addPointLight(worldX, worldY, worldZ, camX, camY, camZ, rangeM, r, g, b, intensity, 0);
	}

	public static void addPointLight(
		double worldX, double worldY, double worldZ,
		double camX, double camY, double camZ,
		float rangeM,
		float r, float g, float b,
		float intensity,
		int ownerEntityId
	) {
		if (pendingLightCount >= LIGHT_POOL.length || intensity <= 0.005f || rangeM <= 0.25f) {
			return;
		}
		float rx = (float) (worldX - camX);
		float ry = (float) (worldY - camY);
		float rz = (float) (worldZ - camZ);
		float distSq = rx * rx + ry * ry + rz * rz;
		float cullR = rangeM + (rangeM >= 24.0f ? 280.0f : 56.0f);
		if (!Float.isFinite(distSq) || distSq > cullR * cullR) {
			return;
		}
		float priority = (intensity * rangeM) / (3.0f + (float) Math.sqrt(distSq));
		LIGHT_POOL[pendingLightCount++].setPoint(rx, ry, rz, rangeM, r, g, b, intensity, priority, ownerEntityId);
	}

	public static Identifier resolveActivePostEffect(Minecraft minecraft, boolean flirActive, boolean nvgActive) {
		if (flirActive || nvgActive || isIrisShaderActive()) {
			activeThisFrame = false;
			return null;
		}
		ShaderTier tier = Sector0ShaderConfig.tier();
		if (tier == ShaderTier.OFF) {
			activeThisFrame = false;
			return null;
		}
		if (!Sector0ShaderConfig.dynamicLightsEnabled()
			&& !Sector0ShaderConfig.bloomEnabled()
			&& !Sector0ShaderConfig.atmosphereEnabled()
			&& !Sector0ShaderConfig.sunRaysAndWeatherEnabled()
			&& !Sector0ShaderConfig.entityShadowsEnabled()) {
			activeThisFrame = false;
			return null;
		}
		Identifier id = postEffectIdFor(tier);
		if (minecraft != null && minecraft.getShaderManager() != null) {
			Set<Identifier> targets = LevelTargetBundle.MAIN_TARGETS;
			if (!minecraft.getShaderManager().isPostEffectValid(id, targets)) {
				activeThisFrame = false;
				return null;
			}
		}
		activeThisFrame = true;
		return id;
	}

	public static Identifier postEffectIdFor(ShaderTier tier) {
		if (tier == null) {
			return null;
		}
		return switch (tier) {
			case OFF -> null;
			case LOW -> CINEMA_LOW_ID;
			case MEDIUM -> CINEMA_MEDIUM_ID;
			case HIGH -> CINEMA_HIGH_ID;
		};
	}

	/**
	 * Resolves standalone {@code sector0:concussion} when {@code cinema_*} is off so shell-shock
	 * visuals remain active even at {@link ShaderTier#OFF}. Yields to FLIR/NVG/Iris and enforces enclosed-armor immunity.
	 */
	public static Identifier resolveConcussionFallbackPostEffect(Minecraft minecraft) {
		return resolveConcussionFallbackPostEffect(minecraft, false, false);
	}

	public static Identifier resolveConcussionFallbackPostEffect(
		Minecraft minecraft,
		boolean flirActive,
		boolean nvgActive
	) {
		return resolveConcussionFallbackPostEffect(
			minecraft, flirActive, nvgActive, ArtilleryStrategicCamera.shared().isActive()
		);
	}

	public static Identifier resolveConcussionFallbackPostEffect(
		Minecraft minecraft,
		boolean flirActive,
		boolean nvgActive,
		boolean strategicActive
	) {
		if (flirActive || nvgActive || strategicActive || isIrisShaderActive()) {
			return null;
		}
		ConcussionController conc = ConcussionController.shared();
		if (!conc.hasAnyPostEffect()) {
			return null;
		}
		boolean enclosed = ConcussionController.isLocalPlayerEnclosed(
			Sector0ClientMod.worldState(), Sector0ClientMod.assetRegistry()
		);
		if (enclosed) {
			boolean firstPersonDayOptic = conc.hasVisualGlare()
				&& Sector0ClientMod.opticsState().firstPersonOptics();
			if (!firstPersonDayOptic) {
				return null;
			}
		}
		if (minecraft != null && minecraft.getShaderManager() != null) {
			if (!minecraft.getShaderManager().isPostEffectValid(CONCUSSION_POST_EFFECT_ID, LevelTargetBundle.MAIN_TARGETS)) {
				return null;
			}
		}
		return CONCUSSION_POST_EFFECT_ID;
	}

	/**
	 * Returns true when our shader dynamic-light pass is actively lighting the world this frame,
	 * letting {@link HeadlightProjector} suppress coarse raster ground pools and harsh cones.
	 */
	public static boolean hasActiveDynamicHeadlights() {
		return activeThisFrame
			&& Sector0ShaderConfig.tier() != ShaderTier.OFF
			&& Sector0ShaderConfig.dynamicLightsEnabled();
	}

	public static int pendingLightCount() {
		return pendingLightCount;
	}

	public static double frameCamX() {
		return frameCamX;
	}

	public static double frameCamY() {
		return frameCamY;
	}

	public static double frameCamZ() {
		return frameCamZ;
	}

	public static float[] pendingLightPosRange(int index) {
		if (index < 0 || index >= pendingLightCount) {
			return null;
		}
		PackedLight l = LIGHT_POOL[index];
		return new float[] {l.relX, l.relY, l.relZ, l.rangeM};
	}

	public static float pendingLightIntensity(int index) {
		if (index < 0 || index >= pendingLightCount) {
			return 0.0f;
		}
		return LIGHT_POOL[index].intensity;
	}

	/**
	 * Packs up to {@link #MAX_LIGHTS} highest-priority lights into the frame's std140 UBO buffer
	 * and binds it into {@code customUniforms} under {@link #UNIFORM_BLOCK_NAME}.
	 */
	public static void bindPerFrameUniforms(Map<String, GpuBuffer> customUniforms) {
		if (customUniforms == null || !customUniforms.containsKey(UNIFORM_BLOCK_NAME)) {
			return;
		}
		if (ringBuffer == null) {
			ringBuffer = new MappableRingBuffer(() -> "Sector0ShaderData", RING_BUFFER_USAGE, UBO_SIZE_BYTES);
		}
		if (!frameUploaded) {
			ringBuffer.rotate();
			GpuBuffer cur = ringBuffer.currentBuffer();
			OWNED_RING_BUFFERS.add(cur);
			uploadToBuffer(cur);
			frameUploaded = true;
		}
		GpuBuffer activeBuf = ringBuffer.currentBuffer();
		OWNED_RING_BUFFERS.add(activeBuf);
		GpuBuffer previous = customUniforms.put(UNIFORM_BLOCK_NAME, activeBuf);
		// Close the static placeholder buffer created once by PostPass constructor (never close our ring buffers).
		if (previous != null && !OWNED_RING_BUFFERS.contains(previous)) {
			previous.close();
		}
	}

	public static void detachBeforePassClose(Map<String, GpuBuffer> customUniforms) {
		if (customUniforms == null) {
			return;
		}
		GpuBuffer current = customUniforms.get(UNIFORM_BLOCK_NAME);
		if (current != null && OWNED_RING_BUFFERS.contains(current)) {
			customUniforms.remove(UNIFORM_BLOCK_NAME);
		}
	}

	private static void uploadToBuffer(GpuBuffer buffer) {
		ShaderTier tier = Sector0ShaderConfig.tier();
		int count = selectTopLights(MAX_LIGHTS);
		float dynLightStr = (Sector0ShaderConfig.dynamicLightsEnabled() && frameHasValidCamera) ? 1.0f : 0.0f;
		float bloomStr = (Sector0ShaderConfig.bloomEnabled() && tier.hasBloomPass())
			? (tier == ShaderTier.HIGH ? 0.62f : 0.48f)
			: 0.0f;
		float hazeStr = effectiveHazeStrength(
			tier,
			Sector0ShaderConfig.atmosphereEnabled(),
			ArtilleryStrategicCamera.shared().isActive()
		);
		float tonemapStr = Sector0ShaderConfig.atmosphereEnabled() ? 1.0f : 0.0f;
		float volSteps = (Sector0ShaderConfig.dynamicLightsEnabled() && frameHasValidCamera)
			? tier.volumetricSteps()
			: 0.0f;
		float aoStr = (Sector0ShaderConfig.atmosphereEnabled() && tier.hasContactAo() && frameHasValidCamera)
			? 0.34f
			: 0.0f;

		ConcussionController conc = ConcussionController.shared();
		boolean strategicActive = ArtilleryStrategicCamera.shared().isActive();
		boolean enclosed = ConcussionController.isLocalPlayerEnclosed(
			Sector0ClientMod.worldState(), Sector0ClientMod.assetRegistry()
		);
		boolean firstPersonDayOptic = !strategicActive
			&& Sector0ClientMod.opticsState().firstPersonOptics()
			&& !Sector0ClientMod.opticsState().isFlirActive()
			&& !Sector0ClientMod.opticsState().isNvgActive();
		float concIntensity = (enclosed || strategicActive) ? 0.0f : conc.intensity();
		float concFlash = (enclosed || strategicActive) ? 0.0f : conc.flash();
		float concElapsed = (enclosed || strategicActive) ? 0.0f : conc.elapsedS();
		float concWobble = (enclosed || strategicActive) ? 0.0f : Math.clamp(concIntensity, 0.0f, 1.0f);
		float glare = strategicActive
			? 0.0f
			: ((enclosed && !firstPersonDayOptic)
				? 0.0f
				: (enclosed ? Math.min(conc.visualGlare(), 0.22f) : conc.visualGlare()));
		float glarePackedUv = -1.0f;
		if (glare > concFlash && glare > ConcussionController.ACTIVE_EPS && !conc.glareCloseWash()) {
			if (frameHasValidCamera && conc.hasGlareWorldPos()) {
				float packed = projectWorldToPackedGlareUv(
					VIEW_PROJ,
					conc.glareX() - frameCamX,
					conc.glareY() - frameCamY,
					conc.glareZ() - frameCamZ
				);
				if (packed >= 0.0f) {
					glarePackedUv = packed;
				} else {
					// Player turned away so blast is behind camera: suppress localized glare completely.
					glare = 0.0f;
				}
			} else {
				glare = 0.0f;
			}
		}
		float outFlash = Math.max(concFlash, glare);

		try (GpuBufferSlice.MappedView view = buffer.map(false, true)) {
			Std140Builder out = Std140Builder.intoBuffer(view.data());
			// 4 vec4s: InvViewProj columns
			out.putVec4(INV_VIEW_PROJ.m00(), INV_VIEW_PROJ.m01(), INV_VIEW_PROJ.m02(), INV_VIEW_PROJ.m03());
			out.putVec4(INV_VIEW_PROJ.m10(), INV_VIEW_PROJ.m11(), INV_VIEW_PROJ.m12(), INV_VIEW_PROJ.m13());
			out.putVec4(INV_VIEW_PROJ.m20(), INV_VIEW_PROJ.m21(), INV_VIEW_PROJ.m22(), INV_VIEW_PROJ.m23());
			out.putVec4(INV_VIEW_PROJ.m30(), INV_VIEW_PROJ.m31(), INV_VIEW_PROJ.m32(), INV_VIEW_PROJ.m33());
			// Params0..2 + SkyColor
			out.putVec4(frameNightFactor, frameRainLevel, (float) count, frameTimeSec);
			out.putVec4(dynLightStr, bloomStr, hazeStr, tonemapStr);
			out.putVec4(volSteps, aoStr, frameFirstPersonOnFoot ? 1.0f : 0.0f, glarePackedUv);
			out.putVec4(frameSkyR, frameSkyG, frameSkyB, 1.0f - frameNightFactor);
			// 16 x LPosR
			for (int i = 0; i < MAX_LIGHTS; i++) {
				if (i < count) {
					PackedLight l = SORT_VIEW[i];
					out.putVec4(l.relX, l.relY, l.relZ, l.rangeM);
				} else {
					out.putVec4(0.0f, 0.0f, 0.0f, 0.0f);
				}
			}
			// 16 x LDirC
			for (int i = 0; i < MAX_LIGHTS; i++) {
				if (i < count) {
					PackedLight l = SORT_VIEW[i];
					out.putVec4(l.dirX, l.dirY, l.dirZ, l.cosOuter);
				} else {
					out.putVec4(0.0f, -1.0f, 0.0f, -2.0f);
				}
			}
			// 16 x LColI
			for (int i = 0; i < MAX_LIGHTS; i++) {
				if (i < count) {
					PackedLight l = SORT_VIEW[i];
					out.putVec4(l.r, l.g, l.b, l.intensity);
				} else {
					out.putVec4(0.0f, 0.0f, 0.0f, 0.0f);
				}
			}
			// Slot 56: ConcussionParams (x=intensity, y=flash/glare, z=elapsedS, w=wobbleStrength)
			out.putVec4(concIntensity, outFlash, concElapsed, concWobble);
		}
	}

	static float effectiveHazeStrength(ShaderTier tier, boolean atmosphereEnabled, boolean strategicCameraActive) {
		if (!atmosphereEnabled || tier == null || strategicCameraActive) {
			return 0.0f;
		}
		return tier == ShaderTier.HIGH ? 1.0f : (tier == ShaderTier.MEDIUM ? 0.85f : 0.65f);
	}

	public static int sortedLightCount() {
		return sortedLightCount;
	}

	public static PackedLight sortedLight(int index) {
		if (index < 0 || index >= sortedLightCount) {
			return null;
		}
		return SORT_VIEW[index];
	}

	static int selectTopLights(int cap) {
		int n = Math.min(pendingLightCount, LIGHT_POOL.length);
		if (n == 0) {
			sortedLightCount = 0;
			return 0;
		}
		System.arraycopy(LIGHT_POOL, 0, SORT_VIEW, 0, n);
		if (n > cap) {
			Arrays.sort(SORT_VIEW, 0, n, Comparator.comparingDouble((PackedLight l) -> -l.priority));
		}
		sortedLightCount = Math.min(n, cap);
		return sortedLightCount;
	}

	public static void close() {
		if (ringBuffer != null) {
			try {
				ringBuffer.close();
			} catch (Throwable ignored) {
			}
			ringBuffer = null;
		}
		OWNED_RING_BUFFERS.clear();
		activeThisFrame = false;
	}

	public static boolean isIrisShaderActive() {
		if (irisActiveTestOverride != null) {
			return irisActiveTestOverride;
		}
		return isExternalIrisShaderActive();
	}

	/**
	 * Test-only hook to simulate an active Iris shader pack cleanly without reflection hacks.
	 * Pass {@code null} to restore live Fabric/Iris detection.
	 */
	public static void setIrisShaderActiveForTest(Boolean override) {
		irisActiveTestOverride = override;
	}

	public static Matrix4f lastViewProjMatrix() {
		return frameHasValidCamera ? new Matrix4f(VIEW_PROJ) : null;
	}

	private static boolean isExternalIrisShaderActive() {
		if (irisLoadedCache == null) {
			boolean loaded = false;
			try {
				loaded = FabricLoader.getInstance().isModLoaded("iris")
					|| FabricLoader.getInstance().isModLoaded("oculus");
			} catch (Throwable ignored) {
			}
			irisLoadedCache = loaded;
		}
		if (!irisLoadedCache) {
			return false;
		}
		if (!irisReflectionResolved) {
			irisReflectionResolved = true;
			try {
				Class<?> api = Class.forName("net.irisshaders.iris.api.v0.IrisApi");
				irisApiInstanceCache = api.getMethod("getInstance").invoke(null);
				irisShaderInUseMethodCache = api.getMethod("isShaderPackInUse");
			} catch (Throwable ignored) {
				irisApiInstanceCache = null;
				irisShaderInUseMethodCache = null;
			}
		}
		if (irisApiInstanceCache == null || irisShaderInUseMethodCache == null) {
			return false;
		}
		try {
			return Boolean.TRUE.equals(irisShaderInUseMethodCache.invoke(irisApiInstanceCache));
		} catch (Throwable ignored) {
			return false;
		}
	}
}

package com.sector0.client.weapon;

import com.mojang.blaze3d.buffers.Std140Builder;
import com.mojang.renderpearl.api.buffers.GpuBuffer;
import com.mojang.renderpearl.api.buffers.GpuBufferSlice;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.render.Sector0ShaderBridge;
import com.sector0.client.render.Sector0ShaderConfig.ShaderTier;
import java.util.Collections;
import java.util.IdentityHashMap;
import java.util.Map;
import java.util.Set;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.LevelTargetBundle;
import net.minecraft.client.renderer.MappableRingBuffer;
import net.minecraft.resources.Identifier;
import org.joml.Matrix4f;
import org.joml.Vector3f;
import org.joml.Vector4f;

/**
 * Standalone 192-byte UBO bridge for {@code sector0:weapon_fx} ({@code s0_weapon_fx.fsh}):
 * flashlight/NVG veiling glare, suppression, magnified optic vignette, NVG spotlight, and up to
 * 6 live depth-guarded rising thermal refraction plumes above fire/lava/campfires/hot barrels.
 * Never modifies {@code Sector0ShaderData} (57 vec4) or {@code MedicalFxData} (2 vec4).
 *
 * <p>Anti-cheat invariants:
 * <ul>
 *   <li>Runs unconditionally EVEN AT {@link ShaderTier#OFF} whenever any parameter exceeds {@code 0.002f}.</li>
 *   <li>When external Iris shader packs are active, yields the post-pass to Iris and triggers an
 *       equivalent 2D HUD blinding glare + starburst fallback so Iris cannot bypass flashlight blinding.</li>
 * </ul>
 */
public final class WeaponShaderBridge {
	public static final String UNIFORM_BLOCK_NAME = "WeaponFxData";
	public static final int MAX_HEAT_PLUMES = 6;
	public static final int UBO_VEC4_COUNT = 6 + MAX_HEAT_PLUMES;
	public static final int UBO_SIZE_BYTES = UBO_VEC4_COUNT * 16; // 192 bytes
	public static final Identifier WEAPON_FX_POST_EFFECT_ID =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "weapon_fx");
	public static final float ACTIVE_EPS = 0.002f;

	private static final int RING_BUFFER_USAGE = 130; // USAGE_UNIFORM (128) | USAGE_MAP_WRITE (2)
	private static final float SUPPRESSION_DECAY_PER_S = 0.65f;
	private static final float MAX_SUPPRESSION = 0.95f;

	public record WeaponFxUniforms(
		float glareIntensity,
		float glareScreenX,
		float glareScreenY,
		float nvgActive,
		float suppression01,
		float heatShimmer01,
		float scopeVignette01,
		float timeSec,
		float spotRelX,
		float spotRelY,
		float spotRelZ,
		float spotRangeM,
		float spotDirX,
		float spotDirY,
		float spotDirZ,
		float spotCosOuter,
		float spotR,
		float spotG,
		float spotB,
		float spotIntensity,
		float eyeOffsetX,
		float eyeOffsetY,
		float scopeRadius,
		float chromaticEdge,
		float[] heatPlumes
	) {
		private static final float[] EMPTY_PLUMES = new float[MAX_HEAT_PLUMES * 4];

		public WeaponFxUniforms {
			float[] copy = new float[MAX_HEAT_PLUMES * 4];
			if (heatPlumes != null) {
				System.arraycopy(heatPlumes, 0, copy, 0, Math.min(heatPlumes.length, copy.length));
			}
			heatPlumes = copy;
		}

		public WeaponFxUniforms(
			float glareIntensity,
			float glareScreenX,
			float glareScreenY,
			float nvgActive,
			float suppression01,
			float heatShimmer01,
			float scopeVignette01,
			float timeSec,
			float spotRelX,
			float spotRelY,
			float spotRelZ,
			float spotRangeM,
			float spotDirX,
			float spotDirY,
			float spotDirZ,
			float spotCosOuter,
			float spotR,
			float spotG,
			float spotB,
			float spotIntensity,
			float eyeOffsetX,
			float eyeOffsetY,
			float scopeRadius,
			float chromaticEdge
		) {
			this(
				glareIntensity, glareScreenX, glareScreenY, nvgActive,
				suppression01, heatShimmer01, scopeVignette01, timeSec,
				spotRelX, spotRelY, spotRelZ, spotRangeM,
				spotDirX, spotDirY, spotDirZ, spotCosOuter,
				spotR, spotG, spotB, spotIntensity,
				eyeOffsetX, eyeOffsetY, scopeRadius, chromaticEdge,
				EMPTY_PLUMES
			);
		}

		public static final WeaponFxUniforms INACTIVE = new WeaponFxUniforms(
			0.0f, 0.5f, 0.5f, 0.0f,
			0.0f, 0.0f, 0.0f, 0.0f,
			0.0f, 0.0f, 0.0f, 0.0f,
			0.0f, 0.0f, -1.0f, 0.9135f,
			0.933f, 0.961f, 1.0f, 0.0f,
			0.5f, 0.5f, 0.0f, 0.0f,
			EMPTY_PLUMES
		);

		public boolean hasActiveHeatPlume() {
			for (int i = 0; i < MAX_HEAT_PLUMES; i++) {
				if (heatPlumes[i * 4 + 3] > 0.005f) {
					return true;
				}
			}
			return false;
		}

		public boolean isActive() {
			return glareIntensity > ACTIVE_EPS
				|| nvgActive > 1.5f
				|| suppression01 > ACTIVE_EPS
				|| heatShimmer01 > ACTIVE_EPS
				|| scopeVignette01 > ACTIVE_EPS
				|| chromaticEdge > 0.0004f
				|| spotIntensity > ACTIVE_EPS
				|| hasActiveHeatPlume();
		}
	}

	private static MappableRingBuffer ringBuffer;
	private static final Set<GpuBuffer> OWNED_RING_BUFFERS = Collections.newSetFromMap(new IdentityHashMap<>());
	private static WeaponFxUniforms currentUniforms = WeaponFxUniforms.INACTIVE;
	private static boolean frameUploaded;

	// Stateful pupil glare & near-miss suppression accumulators
	private static float smoothedGlare01;
	private static float pupilAdaptation01;
	private static float glareScreenU = 0.5f;
	private static float glareScreenV = 0.5f;
	private static float suppression01;
	private static float heatShimmer01;
	private static float scopeVignette01;
	private static float scopeEyeOffX = 0.5f;
	private static float scopeEyeOffY = 0.5f;
	private static float scopeRadius = 0.0f;
	private static float scopeChromatic;
	private static boolean nvgActiveFlag;
	private static boolean infantryNvgBinocularFlag;

	// Primary spot light (camera view space) for NVG IR flood / flashlight depth illumination
	private static float spotViewX;
	private static float spotViewY;
	private static float spotViewZ;
	private static float spotRangeM;
	private static float spotDirViewX;
	private static float spotDirViewY;
	private static float spotDirViewZ = -1.0f;
	private static float spotCosOuter = 0.9135f;
	private static float spotR = 0.933f;
	private static float spotG = 0.961f;
	private static float spotB = 1.0f;
	private static float spotIntensity;

	// Live world fire/lava/barrel thermal refraction plumes (each slot: screenU, screenV, viewZ_m, intensity01)
	private static final float[] activeHeatPlumes = new float[MAX_HEAT_PLUMES * 4];
	private static int activeHeatPlumeCount;

	private WeaponShaderBridge() {
	}

	/**
	 * Adds a near-miss ballistic suppression impulse (capped at {@code 0.85} so sight picture stays readable).
	 */
	public static void addSuppressionPulse(float amount) {
		if (!Float.isFinite(amount) || amount <= 0.0f) {
			return;
		}
		suppression01 = Math.clamp(suppression01 + amount, 0.0f, MAX_SUPPRESSION);
	}

	public static float suppression01() {
		return suppression01;
	}

	public static float smoothedGlare01() {
		return smoothedGlare01;
	}

	public static float glareScreenU() {
		return glareScreenU;
	}

	public static float glareScreenV() {
		return glareScreenV;
	}

	public static boolean isNvgActive() {
		return nvgActiveFlag;
	}

	public static void setInfantryNvgBinocular(boolean active) {
		infantryNvgBinocularFlag = active;
	}

	public static boolean isInfantryNvgBinocular() {
		return infantryNvgBinocularFlag;
	}

	public static boolean isScopeLensActive() {
		return scopeRadius > 0.04f;
	}

	public static void tick(float dtS) {
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return;
		}
		if (suppression01 > 0.0f) {
			suppression01 = Math.max(0.0f, suppression01 - SUPPRESSION_DECAY_PER_S * dtS);
			if (suppression01 < 0.001f) {
				suppression01 = 0.0f;
			}
		}
	}

	/**
	 * Computes gentle peripheral DoF blur mix ({@code 0.0..0.45}) outside the projected 3D ocular lens circle.
	 * Strictly {@code 0.0} at {@link ShaderTier#OFF}, when config-disabled, or below {@code adsProgress01 = 0.65}.
	 */
	public static float computeScopePeripheralDof01(
		float adsProgress01,
		ShaderTier tier,
		boolean enabled
	) {
		if (!enabled
			|| tier == null
			|| tier == ShaderTier.OFF
			|| !Float.isFinite(adsProgress01)
			|| adsProgress01 <= 0.65f) {
			return 0.0f;
		}
		float t = Math.clamp((adsProgress01 - 0.65f) / 0.35f, 0.0f, 1.0f);
		float smooth = t * t * (3.0f - 2.0f * t);
		float tierMax = switch (tier) {
			case LOW -> 0.18f;
			case MEDIUM -> 0.32f;
			case HIGH -> 0.42f;
			case OFF -> 0.0f;
		};
		return smooth * tierMax;
	}

	/**
	 * True only when the local camera is actively rendering first-person hands with a live projected
	 * magnified 3D ocular lens, preventing stale 1P scope DoF/chromatic rings in F5 or menu views.
	 */
	public static boolean shouldApplyOcularScopePostFx(
		boolean firstPersonView,
		boolean handsHidden,
		boolean lensVisible,
		boolean magnifiedOcularActive
	) {
		return firstPersonView && !handsHidden && lensVisible && magnifiedOcularActive;
	}

	/**
	 * Updates live frame inputs from world rendering (flashlight glare, barrel heat shimmer, 3D ocular lens
	 * screen projection + peripheral DoF, and primary NVG/flashlight spotlight in camera view space).
	 */
	public static void updateFrameState(
		float dtS,
		float targetGlare01,
		float targetScreenU,
		float targetScreenV,
		boolean nvgActive,
		float heat01,
		float adsProgress01,
		float scopeDof01,
		float lensScreenU,
		float lensScreenV,
		float lensRadiusNormY,
		float chromaticEdge
	) {
		FlashlightGlareSolver.PupilAdaptationStep glareStep = FlashlightGlareSolver.stepTarkovAdaptation(
			smoothedGlare01,
			pupilAdaptation01,
			targetGlare01,
			nvgActive,
			dtS
		);
		smoothedGlare01 = glareStep.glare01();
		pupilAdaptation01 = glareStep.adaptation01();
		if (targetGlare01 > ACTIVE_EPS && Float.isFinite(targetScreenU) && Float.isFinite(targetScreenV)) {
			glareScreenU = Math.clamp(targetScreenU, -0.25f, 1.25f);
			glareScreenV = Math.clamp(targetScreenV, -0.25f, 1.25f);
		}
		nvgActiveFlag = nvgActive;
		heatShimmer01 = (heat01 > 0.34f && adsProgress01 > 0.25f)
			? Math.clamp((heat01 - 0.34f) / 0.66f, 0.0f, 1.0f) * adsProgress01
			: 0.0f;
		scopeVignette01 = Float.isFinite(scopeDof01) ? Math.clamp(scopeDof01, 0.0f, 0.45f) : 0.0f;
		scopeEyeOffX = Float.isFinite(lensScreenU) ? Math.clamp(lensScreenU, 0.05f, 0.95f) : 0.5f;
		scopeEyeOffY = Float.isFinite(lensScreenV) ? Math.clamp(lensScreenV, 0.05f, 0.95f) : 0.5f;
		scopeRadius = Float.isFinite(lensRadiusNormY) ? Math.clamp(lensRadiusNormY, 0.0f, 0.45f) : 0.0f;
		scopeChromatic = Float.isFinite(chromaticEdge) ? Math.clamp(chromaticEdge, 0.0f, 0.015f) : 0.0f;
	}

	public static void clearPrimarySpotLight() {
		spotIntensity = 0.0f;
		spotRangeM = 0.0f;
	}

	public static void clearHeatPlumes() {
		java.util.Arrays.fill(activeHeatPlumes, 0.0f);
		activeHeatPlumeCount = 0;
	}

	/**
	 * Projects a live world heat emitter (fire, campfire, lava, burning wreck, hot barrel) relative to the
	 * camera into screen-space {@code (u, v, viewZ_m, intensity01)} and retains the top {@link #MAX_HEAT_PLUMES}
	 * closest/strongest thermal refraction plumes.
	 */
	public static void addHeatPlumeWorld(
		Matrix4f viewProj,
		Matrix4f viewRotationMatrix,
		double relX,
		double relY,
		double relZ,
		float intensity01
	) {
		if (viewProj == null || !Float.isFinite(intensity01) || intensity01 <= 0.01f) {
			return;
		}
		if (!Double.isFinite(relX) || !Double.isFinite(relY) || !Double.isFinite(relZ)) {
			return;
		}
		float viewZ;
		if (viewRotationMatrix != null) {
			Vector3f posV = new Vector3f((float) relX, (float) relY, (float) relZ);
			viewRotationMatrix.transformDirection(posV);
			viewZ = -posV.z;
		} else {
			viewZ = (float) Math.sqrt(relX * relX + relY * relY + relZ * relZ);
		}
		if (!Float.isFinite(viewZ) || viewZ < 0.35f || viewZ > 28.0f) {
			return;
		}
		Vector4f clip = new Vector4f((float) relX, (float) relY, (float) relZ, 1.0f).mul(viewProj);
		if (!Float.isFinite(clip.w) || clip.w <= 1e-4f) {
			return;
		}
		float u = (clip.x / clip.w) * 0.5f + 0.5f;
		float v = (clip.y / clip.w) * 0.5f + 0.5f;
		if (!Float.isFinite(u) || !Float.isFinite(v) || u < -0.25f || u > 1.25f || v < -0.35f || v > 1.15f) {
			return;
		}
		float distAtten = Math.clamp(1.0f - (viewZ - 4.0f) / 24.0f, 0.15f, 1.0f);
		addHeatPlumeScreen(u, v, viewZ, Math.clamp(intensity01 * distAtten, 0.0f, 1.5f));
	}

	public static void addHeatPlumeScreen(float screenU, float screenV, float viewZM, float intensity01) {
		if (!Float.isFinite(screenU) || !Float.isFinite(screenV)
			|| !Float.isFinite(viewZM) || !Float.isFinite(intensity01)
			|| intensity01 <= 0.005f || viewZM <= 0.25f) {
			return;
		}
		float score = intensity01 / Math.max(viewZM, 1.0f);
		int targetIdx = -1;
		if (activeHeatPlumeCount < MAX_HEAT_PLUMES) {
			targetIdx = activeHeatPlumeCount++;
		} else {
			float weakestScore = score;
			for (int i = 0; i < MAX_HEAT_PLUMES; i++) {
				float existingScore = activeHeatPlumes[i * 4 + 3] / Math.max(activeHeatPlumes[i * 4 + 2], 1.0f);
				if (existingScore < weakestScore) {
					weakestScore = existingScore;
					targetIdx = i;
				}
			}
		}
		if (targetIdx >= 0) {
			int base = targetIdx * 4;
			activeHeatPlumes[base] = screenU;
			activeHeatPlumes[base + 1] = screenV;
			activeHeatPlumes[base + 2] = viewZM;
			activeHeatPlumes[base + 3] = intensity01;
		}
	}

	public static int activeHeatPlumeCount() {
		return activeHeatPlumeCount;
	}

	/**
	 * Sets the primary spotlight for {@code s0_weapon_fx.fsh} depth illumination (transforms world-relative
	 * emitter position & direction into camera view space using {@code viewRotationMatrix}).
	 */
	public static void setPrimarySpotLightWorld(
		Matrix4f viewRotationMatrix,
		double relX, double relY, double relZ,
		float dirX, float dirY, float dirZ,
		float rangeM,
		float cosOuter,
		float r, float g, float b,
		float intensity
	) {
		if (!Float.isFinite(intensity) || intensity <= ACTIVE_EPS || !Float.isFinite(rangeM) || rangeM <= 0.25f) {
			return;
		}
		if (intensity <= spotIntensity) {
			return;
		}
		Vector3f posV = new Vector3f((float) relX, (float) relY, (float) relZ);
		Vector3f dirV = new Vector3f(dirX, dirY, dirZ);
		if (dirV.lengthSquared() < 1e-6f) {
			return;
		}
		dirV.normalize();
		if (viewRotationMatrix != null) {
			viewRotationMatrix.transformDirection(posV);
			viewRotationMatrix.transformDirection(dirV);
			if (dirV.lengthSquared() > 1e-6f) {
				dirV.normalize();
			}
		}
		spotViewX = posV.x;
		spotViewY = posV.y;
		spotViewZ = posV.z;
		spotRangeM = Math.clamp(rangeM, 0.5f, 48.0f);
		spotDirViewX = dirV.x;
		spotDirViewY = dirV.y;
		spotDirViewZ = dirV.z;
		spotCosOuter = Math.clamp(cosOuter, 0.5f, 0.995f);
		spotR = Math.clamp(r, 0.0f, 1.0f);
		spotG = Math.clamp(g, 0.0f, 1.0f);
		spotB = Math.clamp(b, 0.0f, 1.0f);
		spotIntensity = Math.clamp(intensity, 0.0f, 4.0f);
	}

	/**
	 * Direct state setter for deterministic unit testing and fallback checks.
	 */
	public static void setUniformsForTest(WeaponFxUniforms uniforms) {
		currentUniforms = uniforms != null ? uniforms : WeaponFxUniforms.INACTIVE;
		smoothedGlare01 = currentUniforms.glareIntensity();
		glareScreenU = currentUniforms.glareScreenX();
		glareScreenV = currentUniforms.glareScreenY();
		nvgActiveFlag = currentUniforms.nvgActive() > 0.5f;
		suppression01 = currentUniforms.suppression01();
		heatShimmer01 = currentUniforms.heatShimmer01();
		scopeVignette01 = currentUniforms.scopeVignette01();
		spotIntensity = currentUniforms.spotIntensity();
		System.arraycopy(currentUniforms.heatPlumes(), 0, activeHeatPlumes, 0, activeHeatPlumes.length);
		int cnt = 0;
		for (int i = 0; i < MAX_HEAT_PLUMES; i++) {
			if (activeHeatPlumes[i * 4 + 3] > 0.005f) {
				cnt++;
			}
		}
		activeHeatPlumeCount = cnt;
		frameUploaded = false;
	}

	public static WeaponFxUniforms snapshotCurrentUniforms(float timeSec) {
		float safeT = Float.isFinite(timeSec) ? timeSec : 0.0f;
		return new WeaponFxUniforms(
			Math.clamp(smoothedGlare01, 0.0f, 1.0f),
			glareScreenU,
			glareScreenV,
			infantryNvgBinocularFlag ? 2.0f : (nvgActiveFlag ? 1.0f : 0.0f),
			Math.clamp(suppression01, 0.0f, MAX_SUPPRESSION),
			Math.clamp(heatShimmer01, 0.0f, 1.0f),
			Math.clamp(scopeVignette01, 0.0f, 1.0f),
			safeT,
			spotViewX, spotViewY, spotViewZ, spotRangeM,
			spotDirViewX, spotDirViewY, spotDirViewZ, spotCosOuter,
			spotR, spotG, spotB, spotIntensity,
			scopeEyeOffX, scopeEyeOffY, scopeRadius, scopeChromatic,
			activeHeatPlumes
		);
	}

	/**
	 * Resolves {@code sector0:weapon_fx} post-effect unconditionally EVEN AT {@link ShaderTier#OFF}
	 * whenever any weapon FX parameter exceeds {@link #ACTIVE_EPS}.
	 * Yields to Iris external shader packs (which automatically use {@link #shouldUseIrisHudGlareFallback}).
	 */
	public static Identifier resolveActivePostEffect(Minecraft minecraft, boolean strategicActive) {
		return resolveActivePostEffect(
			minecraft,
			Sector0ShaderBridge.isIrisShaderActive(),
			strategicActive
		);
	}

	public static Identifier resolveActivePostEffect(
		Minecraft minecraft,
		boolean irisShaderActive,
		boolean strategicActive
	) {
		if (strategicActive) {
			return null;
		}
		float tSec = (float) ((System.nanoTime() & 0x3FFF_FFFF_FFFFL) * 1e-9);
		currentUniforms = snapshotCurrentUniforms(tSec);
		frameUploaded = false;
		if (!currentUniforms.isActive()) {
			return null;
		}
		if (irisShaderActive) {
			// Yield post-pass to Iris pipeline; 2D HUD glare fallback takes over seamlessly!
			return null;
		}
		if (minecraft != null && minecraft.getShaderManager() != null) {
			if (!minecraft.getShaderManager().isPostEffectValid(WEAPON_FX_POST_EFFECT_ID, LevelTargetBundle.MAIN_TARGETS)) {
				return null;
			}
		}
		return WEAPON_FX_POST_EFFECT_ID;
	}

	/**
	 * Pure test-friendly overload verifying that {@code weapon_fx.json} runs regardless of {@link ShaderTier},
	 * including {@link ShaderTier#OFF}, and yields cleanly to Iris HUD fallback.
	 */
	public static Identifier resolveActivePostEffect(
		ShaderTier tier,
		boolean irisShaderActive,
		WeaponFxUniforms uniforms
	) {
		if (uniforms == null || !uniforms.isActive()) {
			return null;
		}
		if (irisShaderActive) {
			return null;
		}
		// Intentionally ignores ShaderTier (including ShaderTier.OFF) to prevent blinding/suppression bypass!
		return WEAPON_FX_POST_EFFECT_ID;
	}

	/**
	 * Returns true when an external Iris shader pack is active and blinding glare or suppression is nonzero,
	 * signaling the 2D HUD layer to draw the equivalent veiling glare + starburst overlay.
	 */
	public static boolean shouldUseIrisHudGlareFallback() {
		return shouldUseIrisHudGlareFallback(Sector0ShaderBridge.isIrisShaderActive(), smoothedGlare01, suppression01);
	}

	public static boolean shouldUseIrisHudGlareFallback(
		boolean irisShaderActive,
		float glare01,
		float supp01
	) {
		return irisShaderActive && (glare01 > ACTIVE_EPS || supp01 > ACTIVE_EPS);
	}

	public static WeaponFxUniforms currentUniforms() {
		return currentUniforms;
	}

	public static void bindPerFrameUniforms(Map<String, GpuBuffer> customUniforms) {
		if (customUniforms == null || !customUniforms.containsKey(UNIFORM_BLOCK_NAME)) {
			return;
		}
		if (ringBuffer == null) {
			ringBuffer = new MappableRingBuffer(() -> UNIFORM_BLOCK_NAME, RING_BUFFER_USAGE, UBO_SIZE_BYTES);
		}
		if (!frameUploaded) {
			ringBuffer.rotate();
			GpuBuffer cur = ringBuffer.currentBuffer();
			OWNED_RING_BUFFERS.add(cur);
			uploadToBuffer(cur, currentUniforms);
			frameUploaded = true;
		}
		GpuBuffer activeBuf = ringBuffer.currentBuffer();
		OWNED_RING_BUFFERS.add(activeBuf);
		GpuBuffer previous = customUniforms.put(UNIFORM_BLOCK_NAME, activeBuf);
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

	public static void reset() {
		smoothedGlare01 = 0.0f;
		pupilAdaptation01 = 0.0f;
		glareScreenU = 0.5f;
		glareScreenV = 0.5f;
		suppression01 = 0.0f;
		heatShimmer01 = 0.0f;
		scopeVignette01 = 0.0f;
		scopeEyeOffX = 0.5f;
		scopeEyeOffY = 0.5f;
		scopeRadius = 0.0f;
		scopeChromatic = 0.0f;
		nvgActiveFlag = false;
		infantryNvgBinocularFlag = false;
		clearPrimarySpotLight();
		clearHeatPlumes();
		currentUniforms = WeaponFxUniforms.INACTIVE;
		frameUploaded = false;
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
		reset();
	}

	private static void uploadToBuffer(GpuBuffer buffer, WeaponFxUniforms u) {
		try (GpuBufferSlice.MappedView view = buffer.map(false, true)) {
			Std140Builder out = Std140Builder.intoBuffer(view.data());
			out.putVec4(u.glareIntensity(), u.glareScreenX(), u.glareScreenY(), u.nvgActive());
			out.putVec4(u.suppression01(), u.heatShimmer01(), u.scopeVignette01(), u.timeSec());
			out.putVec4(u.spotRelX(), u.spotRelY(), u.spotRelZ(), u.spotRangeM());
			out.putVec4(u.spotDirX(), u.spotDirY(), u.spotDirZ(), u.spotCosOuter());
			out.putVec4(u.spotR(), u.spotG(), u.spotB(), u.spotIntensity());
			out.putVec4(u.eyeOffsetX(), u.eyeOffsetY(), u.scopeRadius(), u.chromaticEdge());
			float[] plumes = u.heatPlumes();
			for (int i = 0; i < MAX_HEAT_PLUMES; i++) {
				int b = i * 4;
				out.putVec4(plumes[b], plumes[b + 1], plumes[b + 2], plumes[b + 3]);
			}
		}
	}
}

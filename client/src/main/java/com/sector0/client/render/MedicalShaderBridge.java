package com.sector0.client.render;

import com.mojang.blaze3d.buffers.Std140Builder;
import com.mojang.renderpearl.api.buffers.GpuBuffer;
import com.mojang.renderpearl.api.buffers.GpuBufferSlice;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import java.util.Collections;
import java.util.IdentityHashMap;
import java.util.Map;
import java.util.Set;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.LevelTargetBundle;
import net.minecraft.client.renderer.MappableRingBuffer;
import net.minecraft.resources.Identifier;

/**
 * Standalone 32-byte UBO bridge for {@code sector0:medical_fx} ({@code s0_medical_fx.fsh}).
 * Completely decoupled from {@link Sector0ShaderBridge} ({@code Sector0ShaderData}) and
 * {@code cinema_*.json}, with zero extra FBO pass overhead when the player is healthy.
 */
public final class MedicalShaderBridge {
	public static final String UNIFORM_BLOCK_NAME = "MedicalFxData";
	public static final int UBO_SIZE_BYTES = 32; // 2 vec4
	public static final Identifier MEDICAL_FX_POST_EFFECT_ID =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "medical_fx");

	private static final int RING_BUFFER_USAGE = 130; // USAGE_UNIFORM (128) | USAGE_MAP_WRITE (2)
	private static final float ACTIVE_EPS = 0.012f;
	public static final float MORPHINE_STRENGTH_THRESHOLD = 0.90f;
	private static final float ANALGIN_BASE_STRENGTH = 0.78f;
	private static final float MORPHINE_MAX_STRENGTH = 0.95f;
	private static final float ADRENALINE_RAMP_IN_S = 0.55f;
	private static final float ADRENALINE_RAMP_OUT_S = 1.50f;
	private static final float MORPHINE_RAMP_IN_S = 0.90f;
	private static final float MORPHINE_RAMP_OUT_S = 1.60f;

	public record MedicalFxUniforms(
		float lowHp01,
		float tunnel01,
		float pain01,
		float painkiller01,
		float nausea01,
		float adrenaline01,
		float tintScale,
		float timeSec
	) {
		public static final MedicalFxUniforms INACTIVE =
			new MedicalFxUniforms(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 1.0f, 0.0f);

		public boolean isActive() {
			return lowHp01 > ACTIVE_EPS
				|| tunnel01 > ACTIVE_EPS
				|| pain01 > ACTIVE_EPS
				|| painkiller01 > ACTIVE_EPS
				|| nausea01 > ACTIVE_EPS
				|| adrenaline01 > ACTIVE_EPS;
		}
	}

	private static MappableRingBuffer ringBuffer;
	private static final Set<GpuBuffer> OWNED_RING_BUFFERS = Collections.newSetFromMap(new IdentityHashMap<>());
	private static MedicalFxUniforms currentFrameUniforms = MedicalFxUniforms.INACTIVE;
	private static boolean frameUploaded;
	private static float hitFlash01;
	private static final float HIT_FLASH_DECAY_PER_S = 1.65f;
	private static float adrenalinePhase01;
	private static float morphinePhase01;
	private static volatile float adrenalineVisual01;
	private static volatile float morphineVisual01;
	private static long lastRampNs;

	private MedicalShaderBridge() {
	}

	/**
	 * Triggers a Tarkov-style visceral hit-on-player impact flash (instant crimson vignette + radial blur
	 * + tunnel pulse) even when HP stays above 65% or painkillers are active.
	 */
	public static void triggerHitFlash(float severity01) {
		if (!Float.isFinite(severity01) || severity01 <= 0.0f) {
			return;
		}
		hitFlash01 = Math.clamp(Math.max(hitFlash01, severity01), 0.0f, 1.0f);
	}

	public static float hitFlash01() {
		return hitFlash01;
	}

	public static void tickHitFlash(float dtS) {
		if (!Float.isFinite(dtS) || dtS <= 0.0f || hitFlash01 <= 0.0f) {
			return;
		}
		hitFlash01 = Math.max(0.0f, hitFlash01 - HIT_FLASH_DECAY_PER_S * dtS);
		if (hitFlash01 < 0.002f) {
			hitFlash01 = 0.0f;
		}
	}

	public static void resetHitFlash() {
		hitFlash01 = 0.0f;
		resetDrugRamps();
	}

	public static float adrenalineIntensity01() {
		return adrenalineVisual01;
	}

	public static float morphineIntensity01() {
		return morphineVisual01;
	}

	/**
	 * Shared ~116 BPM double-thump ("lub-dub") adrenaline pulse matching {@code s0_medical_fx.fsh}.
	 */
	public static float adrenalineHeartbeatPulse01(float timeSec) {
		if (!Float.isFinite(timeSec)) {
			return 0.0f;
		}
		double phase = timeSec * 6.07;
		double s1 = Math.max(0.0, Math.sin(phase));
		double s2 = Math.max(0.0, Math.sin(phase - 0.55));
		double s1_2 = s1 * s1;
		double s2_2 = s2 * s2;
		double s2_4 = s2_2 * s2_2;
		return Math.clamp((float) (s1_2 * s1_2 * s1_2 + 0.55 * s2_4 * s2_4), 0.0f, 1.0f);
	}

	public static void stepDrugRamps(MedicalDetailedState state, float dtS) {
		if (state == null || state.lifeState() == LifeStateKind.DEAD) {
			adrenalinePhase01 = 0.0f;
			morphinePhase01 = 0.0f;
			adrenalineVisual01 = 0.0f;
			morphineVisual01 = 0.0f;
			return;
		}
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return;
		}
		float safeDt = Math.min(dtS, 0.25f);
		boolean adrenActive = finite(state.adrenalineS()) > 0.0f;
		boolean morphActive = finite(state.painkillerS()) > 0.0f
			&& finite(state.painkillerStrength()) >= MORPHINE_STRENGTH_THRESHOLD;

		adrenalinePhase01 = adrenActive
			? Math.min(1.0f, adrenalinePhase01 + safeDt / ADRENALINE_RAMP_IN_S)
			: Math.max(0.0f, adrenalinePhase01 - safeDt / ADRENALINE_RAMP_OUT_S);
		morphinePhase01 = morphActive
			? Math.min(1.0f, morphinePhase01 + safeDt / MORPHINE_RAMP_IN_S)
			: Math.max(0.0f, morphinePhase01 - safeDt / MORPHINE_RAMP_OUT_S);

		adrenalineVisual01 = smoothstep01(adrenalinePhase01);
		morphineVisual01 = smoothstep01(morphinePhase01);
	}

	/**
	 * Fallback ramp stepper for tick-only views (e.g. strategic artillery camera) where post-FX does not run.
	 */
	public static void stepDrugRampsIfStale(MedicalDetailedState state, float dtS) {
		long nowNs = System.nanoTime();
		if (lastRampNs == 0L || (nowNs - lastRampNs) > 150_000_000L) {
			stepDrugRamps(state, dtS);
		}
	}

	public static void resetDrugRamps() {
		adrenalinePhase01 = 0.0f;
		morphinePhase01 = 0.0f;
		adrenalineVisual01 = 0.0f;
		morphineVisual01 = 0.0f;
		lastRampNs = 0L;
	}

	/**
	 * Pure combiner folding smoothed Adrenaline &amp; Morphine ramps into the 32-byte UBO without
	 * changing Analgin ({@code pk ~= 0.78}) or the wire protocol.
	 */
	public static MedicalFxUniforms applyDrugRamps(
		MedicalFxUniforms base,
		float adren01,
		float morph01
	) {
		if (base == null) {
			base = MedicalFxUniforms.INACTIVE;
		}
		float a = Float.isFinite(adren01) ? Math.clamp(adren01, 0.0f, 1.0f) : 0.0f;
		float m = Float.isFinite(morph01) ? Math.clamp(morph01, 0.0f, 1.0f) : 0.0f;
		float pk = base.painkiller01();
		if (pk >= MORPHINE_STRENGTH_THRESHOLD) {
			// Ramp Morphine pk from Analgin baseline (0.78) to authoritative strength (0.95) for shader smoothstep(0.84, 0.94, pk).
			pk = ANALGIN_BASE_STRENGTH + (pk - ANALGIN_BASE_STRENGTH) * m;
		} else if (m > 0.001f) {
			float fadeBase = Math.max(pk, ANALGIN_BASE_STRENGTH * Math.min(1.0f, m * 4.0f));
			pk = fadeBase + (MORPHINE_MAX_STRENGTH - fadeBase) * m;
		}
		return new MedicalFxUniforms(
			base.lowHp01(),
			base.tunnel01(),
			base.pain01(),
			Math.clamp(pk, 0.0f, 1.0f),
			base.nausea01(),
			a,
			base.tintScale(),
			base.timeSec()
		);
	}

	/**
	 * Pure combiner folding decaying incoming-hit flash into the 32-byte {@link MedicalFxUniforms} UBO.
	 */
	public static MedicalFxUniforms applyHitFlash(MedicalFxUniforms base, float flash01) {
		if (base == null) {
			base = MedicalFxUniforms.INACTIVE;
		}
		float f = Float.isFinite(flash01) ? Math.clamp(flash01, 0.0f, 1.0f) : 0.0f;
		if (f <= 0.005f) {
			return base;
		}
		return new MedicalFxUniforms(
			Math.max(base.lowHp01(), f * 0.85f),
			Math.max(base.tunnel01(), f * 0.62f),
			Math.max(base.pain01(), f * 0.92f),
			base.painkiller01(),
			base.nausea01(),
			base.adrenaline01(),
			base.tintScale(),
			base.timeSec()
		);
	}

	/**
	 * Pure uniform computation from authoritative {@link MedicalDetailedState}.
	 * Healthy 440 HP / 100 energy / 100 hydration / zero symptoms returns inactive uniforms.
	 */
	public static MedicalFxUniforms computeFxUniforms(
		MedicalDetailedState state,
		boolean flirOrNvgActive,
		float timeSec
	) {
		if (state == null) {
			return MedicalFxUniforms.INACTIVE;
		}
		float totalHp = MedicalClientState.totalHp(state.zones());
		float maxHp = MedicalClientState.totalMaxHp(state.zones());
		float hpFrac = Math.clamp(totalHp / Math.max(1.0f, maxHp), 0.0f, 1.0f);

		// Capillaries appear smoothly below 65% total HP and intensify dramatically near 0-25% or Downed.
		float lowHp01 = state.lifeState() == LifeStateKind.DOWNED
			? Math.max(0.85f, Math.clamp((0.65f - hpFrac) / 0.65f, 0.0f, 1.0f))
			: Math.clamp((0.65f - hpFrac) / 0.60f, 0.0f, 1.0f);

		float dehydration01 = Math.clamp((25.0f - finite(state.hydration())) / 25.0f, 0.0f, 1.0f);
		float exhaustion01 = Math.clamp((20.0f - finite(state.energy())) / 20.0f, 0.0f, 1.0f);
		float pain01 = Math.clamp(finite(state.effectivePain01()), 0.0f, 1.0f);
		float tunnel01 = Math.clamp(
			lowHp01 * 0.78f + pain01 * 0.44f + dehydration01 * 0.35f + exhaustion01 * 0.35f,
			0.0f, 1.0f
		);
		float painkiller01 = state.painkillerS() > 0.0f
			? Math.clamp(finite(state.painkillerStrength()), 0.0f, 1.0f)
			: 0.0f;
		float nausea01 = Math.clamp(finite(state.nausea01()), 0.0f, 1.0f);
		float adrenaline01 = state.adrenalineS() > 0.0f
			? Math.clamp(finite(state.adrenalineS()) / 15.0f, 0.25f, 1.0f)
			: 0.0f;
		float tintScale = flirOrNvgActive ? 0.25f : 1.0f;
		float safeTime = Float.isFinite(timeSec) ? timeSec : 0.0f;

		return new MedicalFxUniforms(
			lowHp01, tunnel01, pain01, painkiller01, nausea01, adrenaline01, tintScale, safeTime
		);
	}

	public static Identifier resolveActivePostEffect(
		Minecraft minecraft,
		MedicalDetailedState state,
		boolean flirOrNvgActive
	) {
		long nowNs = System.nanoTime();
		float dtS = lastRampNs == 0L
			? 0.016f
			: Math.clamp((float) ((nowNs - lastRampNs) * 1e-9), 0.0f, 0.1f);
		lastRampNs = nowNs;
		stepDrugRamps(state, dtS);

		float tSec = (float) ((nowNs & 0x3FFF_FFFF_FFFFL) * 1e-9);
		MedicalFxUniforms base = computeFxUniforms(state, flirOrNvgActive, tSec);
		currentFrameUniforms = applyHitFlash(applyDrugRamps(base, adrenalineVisual01, morphineVisual01), hitFlash01);
		frameUploaded = false;
		if (!currentFrameUniforms.isActive()) {
			return null;
		}
		if (minecraft != null && minecraft.getShaderManager() != null) {
			if (!minecraft.getShaderManager().isPostEffectValid(MEDICAL_FX_POST_EFFECT_ID, LevelTargetBundle.MAIN_TARGETS)) {
				return null;
			}
		}
		return MEDICAL_FX_POST_EFFECT_ID;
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
			uploadToBuffer(cur, currentFrameUniforms);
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

	public static void close() {
		if (ringBuffer != null) {
			ringBuffer.close();
			ringBuffer = null;
		}
		OWNED_RING_BUFFERS.clear();
		currentFrameUniforms = MedicalFxUniforms.INACTIVE;
		frameUploaded = false;
		hitFlash01 = 0.0f;
		resetDrugRamps();
	}

	private static float smoothstep01(float x) {
		float c = Math.clamp(x, 0.0f, 1.0f);
		return c * c * (3.0f - 2.0f * c);
	}

	private static void uploadToBuffer(GpuBuffer buffer, MedicalFxUniforms u) {
		try (GpuBufferSlice.MappedView view = buffer.map(false, true)) {
			Std140Builder out = Std140Builder.intoBuffer(view.data());
			out.putVec4(u.lowHp01(), u.tunnel01(), u.pain01(), u.painkiller01());
			out.putVec4(u.nausea01(), u.adrenaline01(), u.tintScale(), u.timeSec());
		}
	}

	private static float finite(float v) {
		return Float.isFinite(v) ? v : 0.0f;
	}
}

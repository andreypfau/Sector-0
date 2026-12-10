package com.sector0.client.uav;

import com.mojang.blaze3d.buffers.Std140Builder;
import com.mojang.renderpearl.api.buffers.GpuBuffer;
import com.mojang.renderpearl.api.buffers.GpuBufferSlice;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.FpvLinkTelemetry;
import com.sector0.client.render.Sector0ShaderBridge;
import com.sector0.client.render.Sector0ShaderConfig.ShaderTier;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.FiberFilamentClientState;
import com.sector0.client.state.ClientWorldState.UavClientEntity;
import com.sector0.client.uav.UavCameraState.CameraFeedMode;
import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.Collections;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.LevelTargetBundle;
import net.minecraft.client.renderer.MappableRingBuffer;
import net.minecraft.resources.Identifier;

/**
 * Standalone anti-cheat post-processing uniform &amp; pass bridge for {@code sector0:uav_signal}
 * ({@code s0_uav_signal.fsh} + {@code UavSignalData} 3-{@code vec4} / 48-byte std140 UBO).
 * Strictly isolated from the 57-{@code vec4} {@link Sector0ShaderBridge} UBO and executes strictly
 * last in {@code GameRendererMixin} even when shaders are {@code OFF} or Iris/FLIR is active.
 */
public final class UavSignalShaderBridge {
	public static final String UNIFORM_BLOCK_NAME = "UavSignalData";
	public static final int UBO_VEC4_COUNT = 3;
	public static final int UBO_SIZE_BYTES = UBO_VEC4_COUNT * 16;

	public static final int SIGNAL_OFF = 0;
	public static final int SIGNAL_ANALOG_FPV = 1;
	public static final int SIGNAL_DIGITAL_HD = 2;
	public static final int SIGNAL_LANCET_CAM = 3;

	public static final Identifier UAV_SIGNAL_POST_EFFECT_ID =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "uav_signal");
	public static final Identifier FLIR_POST_EFFECT_ID =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "flir");
	public static final Identifier NVG_POST_EFFECT_ID =
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "nvg");

	private static final int RING_BUFFER_USAGE = 130; // USAGE_UNIFORM (128) | USAGE_MAP_WRITE (2)

	public record SignalUniformData(
		float signalMode,
		float linkQ,
		float jammerInt,
		float fiberFlag,
		float vSyncRollPhase,
		float freezeHold01,
		float flirFeed01,
		float scanlineStrength,
		float timeSec,
		float vignetteStr,
		float thermalGain,
		float reserved
	) {
	}

	public record BaselineSignalParams(
		float scanlineStrength,
		float vignetteStrength,
		float compressionFloor
	) {
	}

	public static BaselineSignalParams computeBaselineDigitalParams(int signalMode, float linkQ) {
		float safeLink = clamp01(linkQ);
		float bad = 1.0f - safeLink;
		return switch (signalMode) {
			case SIGNAL_ANALOG_FPV -> new BaselineSignalParams(
				0.11f + bad * 0.21f,
				0.18f + bad * 0.24f,
				0.35f + bad * 0.65f
			);
			case SIGNAL_DIGITAL_HD, SIGNAL_LANCET_CAM -> new BaselineSignalParams(
				0.055f + bad * 0.125f,
				0.20f + bad * 0.16f,
				0.28f + bad * 0.72f
			);
			default -> new BaselineSignalParams(0.0f, 0.0f, 0.0f);
		};
	}

	private static MappableRingBuffer ringBuffer;
	private static final Set<GpuBuffer> OWNED_RING_BUFFERS = Collections.newSetFromMap(new IdentityHashMap<>());
	private static boolean frameUploaded;

	private UavSignalShaderBridge() {
	}

	public static void beginFrame() {
		frameUploaded = false;
	}

	public static SignalUniformData sanitizeUniformData(
		float signalMode,
		float linkQ,
		float jammerInt,
		float fiberFlag,
		float vSyncRollPhase,
		float freezeHold01,
		float flirFeed01,
		float scanlineStrength,
		float timeSec,
		float vignetteStr,
		float thermalGain,
		float reserved
	) {
		float safeMode = finiteOr(signalMode, 0.0f);
		float safeTime = finiteOr(timeSec, 0.0f);
		float safeFlir = clamp01(flirFeed01);
		float safeThermal = clamp01(thermalGain);
		float safeReserved = clamp01(reserved);

		if (finiteOr(fiberFlag, 0.0f) > 0.5f) {
			return new SignalUniformData(
				safeMode,
				1.0f,
				0.0f,
				1.0f,
				0.0f,
				0.0f,
				safeFlir,
				0.05f,
				safeTime,
				0.12f,
				safeThermal,
				safeReserved
			);
		}
		return new SignalUniformData(
			safeMode,
			clamp01(linkQ),
			clamp01(jammerInt),
			0.0f,
			finiteOr(vSyncRollPhase, 0.0f),
			clamp01(freezeHold01),
			safeFlir,
			clamp01(scanlineStrength),
			safeTime,
			clamp01(vignetteStr),
			safeThermal,
			safeReserved
		);
	}

	public static void packStd140(
		ByteBuffer dst,
		float signalMode,
		float linkQ,
		float jammerInt,
		float fiberFlag,
		float vSyncRollPhase,
		float freezeHold01,
		float flirFeed01,
		float scanlineStrength,
		float timeSec,
		float vignetteStr,
		float thermalGain,
		float reserved
	) {
		SignalUniformData data = sanitizeUniformData(
			signalMode,
			linkQ,
			jammerInt,
			fiberFlag,
			vSyncRollPhase,
			freezeHold01,
			flirFeed01,
			scanlineStrength,
			timeSec,
			vignetteStr,
			thermalGain,
			reserved
		);
		packStd140(dst, data);
	}

	public static void packStd140(ByteBuffer dst, SignalUniformData data) {
		if (dst == null || data == null) {
			return;
		}
		Std140Builder out = Std140Builder.intoBuffer(dst);
		out.putVec4(data.signalMode(), data.linkQ(), data.jammerInt(), data.fiberFlag());
		out.putVec4(data.vSyncRollPhase(), data.freezeHold01(), data.flirFeed01(), data.scanlineStrength());
		out.putVec4(data.timeSec(), data.vignetteStr(), data.thermalGain(), data.reserved());
	}

	public static SignalUniformData buildUniformData(
		FpvLinkTelemetry telemetry,
		CameraFeedMode feedMode,
		boolean fiberSnapped,
		boolean flirActive,
		float timeSec
	) {
		int mode = resolveSignalMode(telemetry, feedMode);
		if (mode == SIGNAL_OFF) {
			return sanitizeUniformData(0.0f, 1.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, timeSec, 0.0f, 0.0f, 0.0f);
		}
		boolean hasFiber = telemetry != null && telemetry.fiberOptic();
		boolean fiberIntact = hasFiber && !fiberSnapped;
		if (fiberIntact) {
			return sanitizeUniformData(
				mode,
				1.0f,
				0.0f,
				1.0f,
				0.0f,
				0.0f,
				flirActive ? 1.0f : 0.0f,
				0.05f,
				timeSec,
				0.12f,
				flirActive ? 1.0f : 0.0f,
				0.0f
			);
		}

		float linkQ = hasFiber ? 0.0f : (telemetry != null ? clamp01(telemetry.linkQ()) : 1.0f);
		float jammerInt = hasFiber ? 0.0f : (telemetry != null ? clamp01(telemetry.jammerIntensity()) : 0.0f);
		float bad = clamp01(1.0f - linkQ);
		float rollPhase = bad > 0.05f
			? (float) ((timeSec * (1.15 + 2.35 * bad)) % 1.0)
			: 0.0f;
		float freezeHold01 = linkQ < 0.05f ? 1.0f : 0.0f;
		BaselineSignalParams baseline = computeBaselineDigitalParams(mode, linkQ);

		return sanitizeUniformData(
			mode,
			linkQ,
			jammerInt,
			0.0f,
			rollPhase,
			freezeHold01,
			flirActive ? 1.0f : 0.0f,
			baseline.scanlineStrength(),
			timeSec,
			baseline.vignetteStrength(),
			flirActive ? 1.0f : 0.0f,
			baseline.compressionFloor()
		);
	}

	public static SignalUniformData buildImpactStaticUniformData(
		CameraFeedMode feedMode,
		float remainingS,
		float timeSec
	) {
		int mode = feedMode == CameraFeedMode.LANCET_NOSE ? SIGNAL_LANCET_CAM : SIGNAL_ANALOG_FPV;
		float safeTime = finiteOr(timeSec, 0.0f);
		float rollPhase = (float) ((safeTime * 3.5) % 1.0);
		return sanitizeUniformData(
			mode,
			0.0f,
			1.0f,
			0.0f,
			rollPhase,
			1.0f,
			0.0f,
			0.34f,
			safeTime,
			0.42f,
			0.0f,
			1.0f
		);
	}

	public static SignalUniformData resolveCurrentUniformData() {
		UavCameraState uavCam = UavCameraState.shared();
		float timeSec = (float) ((System.nanoTime() & 0x3FFF_FFFF_FFFFL) * 1e-9);
		if (!uavCam.isActive()) {
			return sanitizeUniformData(0.0f, 1.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f, timeSec, 0.0f, 0.0f, 0.0f);
		}
		if (uavCam.isImpactStaticHoldActive()) {
			return buildImpactStaticUniformData(uavCam.feedMode(), uavCam.impactStaticHoldRemainingS(), timeSec);
		}
		int activeId = uavCam.activeUavId();
		ClientWorldState worldState = Sector0ClientMod.worldState();
		FpvLinkTelemetry tel = uavCam.latestTelemetry()
			.filter(t -> t.uavId() == activeId)
			.orElseGet(() -> worldState != null
				? worldState.latestFpvTelemetry().filter(t -> t.uavId() == activeId).orElse(null)
				: null);
		boolean fiberSnapped = isFiberSnapped(worldState, activeId, tel);
		return buildUniformData(tel, uavCam.feedMode(), fiberSnapped, uavCam.isFlirActive(), timeSec);
	}

	public static boolean isFiberSnapped(ClientWorldState worldState, int uavId, FpvLinkTelemetry tel) {
		if (worldState != null && uavId > 0) {
			for (FiberFilamentClientState filament : worldState.fiberFilaments()) {
				if (filament.uavId() == uavId && filament.snapped()) {
					return true;
				}
			}
			UavClientEntity uav = worldState.activeUav(uavId).orElse(null);
			if (uav != null && (uav.currEntry().flags() & Sector0Flags.UAV_FLAG_EW_LOST_LINK) != 0
				&& tel != null && tel.fiberOptic() && tel.linkQ() <= 0.001f) {
				return true;
			}
		}
		return tel != null && tel.fiberOptic() && tel.linkQ() <= 0.001f && tel.fiberTension01() >= 0.99f;
	}

	public static int resolveSignalMode(FpvLinkTelemetry telemetry, CameraFeedMode feedMode) {
		if (telemetry != null && telemetry.signalMode() > 0) {
			return Math.clamp(telemetry.signalMode(), SIGNAL_ANALOG_FPV, SIGNAL_LANCET_CAM);
		}
		if (feedMode == null) {
			return SIGNAL_OFF;
		}
		return switch (feedMode) {
			case FPV_CAM -> SIGNAL_ANALOG_FPV;
			case MAVIC_GIMBAL, PUMA_GIMBAL -> SIGNAL_DIGITAL_HD;
			case LANCET_NOSE -> SIGNAL_LANCET_CAM;
		};
	}

	/**
	 * Pure testable resolver for the full post-effect pass order:
	 * yields {@code cinema_*} cleanly to FLIR/NVG/Iris/OFF, keeps concussion fallback on foot,
	 * and guarantees {@code sector0:uav_signal} executes strictly LAST whenever live UAV camera is active
	 * (including {@link ShaderTier#OFF}, external Iris shaders, and after {@code sector0:flir}).
	 */
	public static List<Identifier> resolveActivePostEffects(
		Minecraft minecraft,
		ShaderTier tier,
		boolean strategicActive,
		boolean seated,
		boolean seatFlirActive,
		boolean seatNvgActive,
		boolean uavCamActive,
		boolean uavFlirActive,
		boolean externalIrisActive,
		boolean dynamicLightsEnabled,
		boolean bloomEnabled,
		boolean atmosphereEnabled,
		Identifier concussionPostEffectId
	) {
		return resolveActivePostEffects(
			minecraft, tier, strategicActive, seated, seatFlirActive, seatNvgActive,
			uavCamActive, uavFlirActive, externalIrisActive,
			dynamicLightsEnabled, bloomEnabled, atmosphereEnabled, false, concussionPostEffectId
		);
	}

	public static List<Identifier> resolveActivePostEffects(
		Minecraft minecraft,
		ShaderTier tier,
		boolean strategicActive,
		boolean seated,
		boolean seatFlirActive,
		boolean seatNvgActive,
		boolean uavCamActive,
		boolean uavFlirActive,
		boolean externalIrisActive,
		boolean dynamicLightsEnabled,
		boolean bloomEnabled,
		boolean atmosphereEnabled,
		boolean sunRaysAndWeatherEnabled,
		Identifier concussionPostEffectId
	) {
		boolean flirActive = false;
		boolean nvgActive = false;
		if (!strategicActive && seated) {
			if (seatFlirActive) {
				flirActive = true;
			} else if (seatNvgActive) {
				nvgActive = true;
			}
		} else if (!strategicActive && uavCamActive && uavFlirActive) {
			flirActive = true;
		}

		Identifier cinemaId = null;
		boolean suppressCinemaForUav = !strategicActive && uavCamActive;
		if (!suppressCinemaForUav && !flirActive && !nvgActive && !externalIrisActive && tier != null && tier != ShaderTier.OFF
			&& (dynamicLightsEnabled || bloomEnabled || atmosphereEnabled || sunRaysAndWeatherEnabled)) {
			Identifier cand = Sector0ShaderBridge.postEffectIdFor(tier);
			if (isPostEffectValid(minecraft, cand)) {
				cinemaId = cand;
			}
		}
		return buildPostEffectList(
			minecraft,
			flirActive,
			nvgActive,
			cinemaId,
			concussionPostEffectId,
			uavCamActive,
			strategicActive
		);
	}

	/**
	 * Live {@code GameRendererMixin} resolver preserving {@link Sector0ShaderBridge#hasActiveDynamicHeadlights()}
	 * state and Iris detection while enforcing strict anti-cheat {@code sector0:uav_signal} ordering.
	 */
	public static List<Identifier> resolveLivePostEffects(
		Minecraft minecraft,
		boolean strategicActive,
		boolean seated,
		boolean seatFlirActive,
		boolean seatNvgActive,
		boolean uavCamActive,
		boolean uavFlirActive,
		boolean concussionActive
	) {
		return resolveLivePostEffects(
			minecraft,
			strategicActive,
			seated,
			seatFlirActive,
			seatNvgActive,
			false,
			uavCamActive,
			uavFlirActive,
			concussionActive
		);
	}

	public static List<Identifier> resolveLivePostEffects(
		Minecraft minecraft,
		boolean strategicActive,
		boolean seated,
		boolean seatFlirActive,
		boolean seatNvgActive,
		boolean infantryNvgActive,
		boolean uavCamActive,
		boolean uavFlirActive,
		boolean concussionActive
	) {
		boolean flirActive = false;
		boolean nvgActive = false;
		if (!strategicActive && seated) {
			if (seatFlirActive) {
				flirActive = true;
			} else if (seatNvgActive) {
				nvgActive = true;
			}
		} else if (!strategicActive && uavCamActive && uavFlirActive) {
			flirActive = true;
		} else if (!strategicActive && !uavCamActive && infantryNvgActive) {
			nvgActive = true;
		}
		boolean suppressCinemaForUav = !strategicActive && uavCamActive;
		// Suppress cinema_* during active UAV feeds so uav_signal never stacks with Kawase bloom / dynamic-light pass.
		Identifier cinemaId = Sector0ShaderBridge.resolveActivePostEffect(
			minecraft, flirActive || suppressCinemaForUav, nvgActive
		);
		Identifier concId = (!strategicActive && !uavCamActive && concussionActive)
			? Sector0ShaderBridge.resolveConcussionFallbackPostEffect(minecraft, flirActive, nvgActive, strategicActive)
			: null;
		boolean flatNvgPost = !strategicActive && seated && seatNvgActive && !seatFlirActive;
		return buildPostEffectList(
			minecraft,
			flirActive,
			flatNvgPost,
			cinemaId,
			concId,
			uavCamActive,
			strategicActive
		);
	}

	private static List<Identifier> buildPostEffectList(
		Minecraft minecraft,
		boolean flirActive,
		boolean nvgActive,
		Identifier cinemaId,
		Identifier concussionId,
		boolean uavCamActive,
		boolean strategicActive
	) {
		List<Identifier> out = new ArrayList<>(4);
		if (flirActive && isPostEffectValid(minecraft, FLIR_POST_EFFECT_ID)) {
			out.add(FLIR_POST_EFFECT_ID);
		} else if (nvgActive && isPostEffectValid(minecraft, NVG_POST_EFFECT_ID)) {
			out.add(NVG_POST_EFFECT_ID);
		}
		if (cinemaId != null && !out.contains(cinemaId)) {
			out.add(cinemaId);
		}
		if (!strategicActive && !uavCamActive && concussionId != null && !out.contains(concussionId)) {
			out.add(concussionId);
		}
		if (!strategicActive && uavCamActive && isPostEffectValid(minecraft, UAV_SIGNAL_POST_EFFECT_ID)) {
			out.remove(UAV_SIGNAL_POST_EFFECT_ID);
			out.add(UAV_SIGNAL_POST_EFFECT_ID);
		}
		return List.copyOf(out);
	}

	private static boolean isPostEffectValid(Minecraft minecraft, Identifier id) {
		if (id == null) {
			return false;
		}
		if (minecraft == null || minecraft.getShaderManager() == null) {
			return true;
		}
		return minecraft.getShaderManager().isPostEffectValid(id, LevelTargetBundle.MAIN_TARGETS);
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
			uploadToBuffer(cur);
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

	private static void uploadToBuffer(GpuBuffer buffer) {
		SignalUniformData data = resolveCurrentUniformData();
		try (GpuBufferSlice.MappedView view = buffer.map(false, true)) {
			packStd140(view.data(), data);
		}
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
		frameUploaded = false;
	}

	private static float finiteOr(float v, float fallback) {
		return Float.isFinite(v) ? v : fallback;
	}

	private static float clamp01(float v) {
		return Float.isFinite(v) ? Math.clamp(v, 0.0f, 1.0f) : 0.0f;
	}
}

package com.sector0.client.render;

import com.mojang.blaze3d.buffers.Std140Builder;
import com.mojang.renderpearl.api.buffers.GpuBuffer;
import com.mojang.renderpearl.api.buffers.GpuBufferSlice;
import com.sector0.client.render.Sector0AtmosphereState.OpticsProfile;
import com.sector0.client.render.Sector0AtmosphereState.ShockRing;
import com.sector0.client.render.Sector0ShaderConfig.ShaderTier;
import java.util.Arrays;
import java.util.Collections;
import java.util.IdentityHashMap;
import java.util.Map;
import java.util.Set;
import net.minecraft.client.renderer.MappableRingBuffer;
import org.joml.Matrix4f;
import org.joml.Vector4f;

/**
 * Dedicated 256-byte (16 * vec4) std140 UBO bridge for {@code Sector0AtmosphereData}, feeding solar kinematics,
 * dynamic sky/horizon colors, weather/wetness/biome state, combat haze, optics attenuation, and up to 4
 * depth-guarded air-refraction shockwave rings into Sector-0 post-processing passes without resizing
 * {@code Sector0ShaderData} (57 * vec4 = 912 bytes).
 */
public final class Sector0AtmosphereBridge {
	public static final String UNIFORM_BLOCK_NAME = "Sector0AtmosphereData";
	public static final int MAX_SHOCK_RINGS = Sector0AtmosphereState.MAX_SHOCK_RINGS;
	public static final int UBO_VEC4_COUNT = 16;
	public static final int UBO_SIZE_BYTES = UBO_VEC4_COUNT * 16; // 256 bytes

	private static final int RING_BUFFER_USAGE = 130; // USAGE_UNIFORM (128) | USAGE_MAP_WRITE (2)

	private static final float[] PACKED_FRAME = new float[UBO_VEC4_COUNT * 4];
	private static MappableRingBuffer ringBuffer;
	private static final Set<GpuBuffer> OWNED_RING_BUFFERS = Collections.newSetFromMap(new IdentityHashMap<>());
	private static boolean frameUploaded;
	private static OpticsProfile lastOpticsProfile = OpticsProfile.SUPPRESSED;

	private Sector0AtmosphereBridge() {
	}

	public static OpticsProfile lastOpticsProfile() {
		return lastOpticsProfile;
	}

	public static void beginFrame(
		Sector0AtmosphereState state,
		OpticsProfile optics,
		Matrix4f viewProj,
		double camX, double camY, double camZ,
		ShaderTier tier,
		boolean sunRaysAndWeatherEnabled,
		boolean atmosphereEnabled
	) {
		frameUploaded = false;
		lastOpticsProfile = optics != null ? optics : OpticsProfile.SUPPRESSED;
		packUniforms(
			state, lastOpticsProfile, viewProj, camX, camY, camZ,
			tier, sunRaysAndWeatherEnabled, atmosphereEnabled, PACKED_FRAME
		);
	}

	/**
	 * Packs all 16 vec4s (64 finite floats) into {@code out64} for deterministic unit testing and UBO upload.
	 *
	 * <p>Layout:
	 * <pre>
	 * 0: SunDirElev   (xyz = dominant sun/moon world dir, w = sunElevation [-1..1])
	 * 1: SunScreen    (xy = projected sun UV, z = sunForwardDot, w = godrayStrength)
	 * 2: SunColor     (rgb = celestial tint, w = goldenHour01)
	 * 3: SkyHorizon   (rgb = horizon/sunset tint, w = skyExposure01)
	 * 4: Weather0     (x = liquidRain01, y = thunder01, z = snow01, w = wetness01)
	 * 5: Weather1     (x = arid01, y = lightningFlash01, z = windX, w = windZ)
	 * 6: Combat0      (x = combatHaze01, y = blastDustVeil01, z = cameraWorldY, w = groundMistBaseY)
	 * 7: Optics0      (x = scopeAtten01, y = vignetteScale, z = glareScale, w = rainBeadsAndFlags)
	 * 8..11:  ShockRing[4]  (xy = screenUV, z = screenRadius, w = strength)
	 * 12..15: ShockDepth[4] (x = ringViewZ, y = ringThickness, z = sunWeatherFlag, w = tierFlags)
	 * </pre>
	 */
	public static void packUniforms(
		Sector0AtmosphereState state,
		OpticsProfile optics,
		Matrix4f viewProj,
		double camX, double camY, double camZ,
		ShaderTier tier,
		boolean sunRaysAndWeatherEnabled,
		boolean atmosphereEnabled,
		float[] out64
	) {
		if (out64 == null || out64.length < UBO_VEC4_COUNT * 4) {
			return;
		}
		Arrays.fill(out64, 0.0f);
		if (state == null) {
			return;
		}
		OpticsProfile opt = optics != null ? optics : OpticsProfile.SUPPRESSED;
		boolean sunWeatherOn = sunRaysAndWeatherEnabled && tier != null && tier != ShaderTier.OFF;
		boolean tierHasGodrays = sunWeatherOn && (tier == ShaderTier.MEDIUM || tier == ShaderTier.HIGH);
		float sunElev = finite(state.sunElevation(), 0.5f);
		boolean useMoon = sunElev < -0.24f;

		float domX = finite(useMoon ? state.moonDirX() : state.sunDirX(), 0.0f);
		float domY = finite(useMoon ? state.moonDirY() : state.sunDirY(), 1.0f);
		float domZ = finite(useMoon ? state.moonDirZ() : state.sunDirZ(), 0.0f);

		// Project visible solar disc/upper rim into screen UV: keep origin just above horizon while the sun is peeking/setting
		// (-0.26..0.02) so rays do not plunge into solid ground blocks and die while half the sun is still visible.
		float sunU = 0.5f;
		float sunV = 0.5f;
		float sunForwardDot = -1.0f;
		if (viewProj != null) {
			float projSunY = (sunElev > -0.26f) ? Math.max(state.sunDirY(), 0.025f) : state.sunDirY();
			Vector4f clip = new Vector4f(state.sunDirX() * 128.0f, projSunY * 128.0f, state.sunDirZ() * 128.0f, 1.0f)
				.mul(viewProj);
			if (Float.isFinite(clip.x) && Float.isFinite(clip.y) && Float.isFinite(clip.w) && clip.w > 1e-4f) {
				sunU = Math.clamp((clip.x / clip.w) * 0.5f + 0.5f, -0.8f, 1.8f);
				sunV = Math.clamp((clip.y / clip.w) * 0.5f + 0.5f, -0.8f, 1.8f);
				float dx = sunU - 0.5f;
				float dy = sunV - 0.5f;
				float screenDist = (float) Math.sqrt(dx * dx + dy * dy);
				sunForwardDot = Math.clamp(1.0f - screenDist * 0.72f, 0.0f, 1.0f);
			}
		}

		float dayVis = smoothstep(-0.26f, 0.02f, sunElev);
		float rainClear = 1.0f - finite(state.liquidRain01(), 0.0f) * 0.85f - finite(state.snow01(), 0.0f) * 0.55f;
		float baseGodray = tierHasGodrays
			? (tier == ShaderTier.HIGH ? 1.0f : 0.78f)
			: 0.0f;
		float godrayStr = Math.clamp(
			baseGodray * dayVis * Math.max(rainClear, 0.0f) * finite(state.skyExposure01(), 1.0f)
				* Math.max(sunForwardDot, 0.0f) * opt.scopeAtten01(),
			0.0f, 1.0f
		);

		// 0: SunDirElev
		out64[0] = domX;
		out64[1] = domY;
		out64[2] = domZ;
		out64[3] = sunElev;

		// 1: SunScreen
		out64[4] = sunU;
		out64[5] = sunV;
		out64[6] = sunForwardDot;
		out64[7] = godrayStr;

		// 2: SunColor
		out64[8] = finite(state.sunColR(), 1.0f);
		out64[9] = finite(state.sunColG(), 0.96f);
		out64[10] = finite(state.sunColB(), 0.88f);
		out64[11] = sunWeatherOn ? finite(state.goldenHour01(), 0.0f) : 0.0f;

		// 3: SkyHorizon
		out64[12] = finite(state.horizonR(), 0.72f);
		out64[13] = finite(state.horizonG(), 0.80f);
		out64[14] = finite(state.horizonB(), 0.92f);
		out64[15] = finite(state.skyExposure01(), 1.0f);

		// 4: Weather0
		out64[16] = sunWeatherOn ? finite(state.liquidRain01(), 0.0f) : 0.0f;
		out64[17] = sunWeatherOn ? finite(state.thunderLevel01(), 0.0f) : 0.0f;
		out64[18] = sunWeatherOn ? finite(state.snow01(), 0.0f) : 0.0f;
		out64[19] = sunWeatherOn ? finite(state.wetness01(), 0.0f) : 0.0f;

		// 5: Weather1
		out64[20] = sunWeatherOn ? finite(state.arid01(), 0.0f) : 0.0f;
		out64[21] = sunWeatherOn ? finite(state.lightningFlash01(), 0.0f) : 0.0f;
		out64[22] = finite(state.windX(), 0.25f);
		out64[23] = finite(state.windZ(), 0.12f);

		// 6: Combat0
		float suppress = opt.suppressFog() ? 0.0f : 1.0f;
		out64[24] = finite(state.combatHaze01(), 0.0f) * suppress;
		out64[25] = finite(state.blastDustVeil01(), 0.0f) * suppress;
		out64[26] = finite(state.cameraWorldY(), 64.0f);
		out64[27] = finite(state.groundMistBaseY(), 63.0f);

		// 7: Optics0 (x=scopeAtten, y=vignetteScale, z=glareScale, w=rainBeadsScale)
		out64[28] = opt.scopeAtten01();
		out64[29] = opt.vignetteScale();
		out64[30] = opt.glareScale();
		out64[31] = sunWeatherOn ? opt.rainBeadsScale() : 0.0f;

		// 8..15: ShockRing[4] + ShockDepth[4]
		float sunWeatherFlag = sunWeatherOn ? 1.0f : 0.0f;
		float tierCode = tier == ShaderTier.HIGH ? 3.0f : (tier == ShaderTier.MEDIUM ? 2.0f : (tier == ShaderTier.LOW ? 1.0f : 0.0f));
		boolean allowShock = (tier == ShaderTier.MEDIUM || tier == ShaderTier.HIGH) && !opt.suppressFog()
			&& (atmosphereEnabled || sunWeatherOn) && viewProj != null;
		ShockRing[] rings = state.shockRings();
		for (int i = 0; i < MAX_SHOCK_RINGS; i++) {
			int rIdx = 32 + i * 4;
			int dIdx = 48 + i * 4;
			out64[dIdx + 2] = sunWeatherFlag;
			out64[dIdx + 3] = tierCode;
			if (!allowShock || !rings[i].active) {
				continue;
			}
			float strength = rings[i].currentStrength() * opt.scopeAtten01();
			if (strength <= 0.01f) {
				continue;
			}
			float rx = (float) (rings[i].x - camX);
			float ry = (float) (rings[i].y - camY);
			float rz = (float) (rings[i].z - camZ);
			if (!Float.isFinite(rx) || !Float.isFinite(ry) || !Float.isFinite(rz)) {
				continue;
			}
			Vector4f clip = new Vector4f(rx, ry, rz, 1.0f).mul(viewProj);
			if (!Float.isFinite(clip.x) || !Float.isFinite(clip.y) || !Float.isFinite(clip.w) || clip.w <= 0.6f) {
				continue;
			}
			float u = (clip.x / clip.w) * 0.5f + 0.5f;
			float v = (clip.y / clip.w) * 0.5f + 0.5f;
			if (u < -0.6f || u > 1.6f || v < -0.6f || v > 1.6f) {
				continue;
			}
			float viewZ = Math.max(clip.w, 0.8f);
			float worldRadius = rings[i].currentRadiusM();
			// Approximate screen radius from world radius & perspective clip.w (focal scale ~0.85 at 70 deg FOV)
			float screenRadius = Math.clamp((worldRadius / viewZ) * 0.72f, 0.02f, 1.25f);
			float thickness = Math.clamp(screenRadius * 0.16f, 0.012f, 0.085f);
			out64[rIdx] = u;
			out64[rIdx + 1] = v;
			out64[rIdx + 2] = screenRadius;
			out64[rIdx + 3] = Math.clamp(strength, 0.0f, 1.0f);
			out64[dIdx] = viewZ;
			out64[dIdx + 1] = thickness;
		}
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
		try (GpuBufferSlice.MappedView view = buffer.map(false, true)) {
			Std140Builder out = Std140Builder.intoBuffer(view.data());
			for (int i = 0; i < UBO_VEC4_COUNT; i++) {
				int b = i * 4;
				out.putVec4(PACKED_FRAME[b], PACKED_FRAME[b + 1], PACKED_FRAME[b + 2], PACKED_FRAME[b + 3]);
			}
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

	private static float finite(float v, float fallback) {
		return Float.isFinite(v) ? v : fallback;
	}

	private static float smoothstep(float edge0, float edge1, float x) {
		float t = Math.clamp((x - edge0) / (edge1 - edge0), 0.0f, 1.0f);
		return t * t * (3.0f - 2.0f * t);
	}
}

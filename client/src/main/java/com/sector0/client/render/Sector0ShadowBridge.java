package com.sector0.client.render;

import com.mojang.blaze3d.buffers.Std140Builder;
import com.mojang.renderpearl.api.buffers.GpuBuffer;
import com.mojang.renderpearl.api.buffers.GpuBufferSlice;
import com.sector0.client.render.Sector0AtmosphereState.OpticsProfile;
import com.sector0.client.render.Sector0ShaderBridge.PackedLight;
import com.sector0.client.render.Sector0ShaderConfig.ShaderTier;
import java.util.Arrays;
import java.util.Collections;
import java.util.IdentityHashMap;
import java.util.Map;
import java.util.Set;
import net.minecraft.client.renderer.MappableRingBuffer;
import org.joml.Matrix4f;
import org.joml.Vector3f;

/**
 * Dedicated 256-byte (16 * vec4) std140 UBO bridge and light-projection planner for {@code Sector0ShadowData}.
 * Computes texel-snapped orthographic Sun/Moon matrices and up to 2 perspective dynamic light shadow matrices
 * ({@code Dyn0}, {@code Dyn1}) with per-caster owner exclusion so vehicles and 1P flashlights never self-occlude.
 */
public final class Sector0ShadowBridge {
	public static final String UNIFORM_BLOCK_NAME = "Sector0ShadowData";
	public static final int UBO_VEC4_COUNT = 16;
	public static final int UBO_SIZE_BYTES = UBO_VEC4_COUNT * 16; // 256 bytes

	public static final int ATLAS_WIDTH = 1536;
	public static final int ATLAS_HEIGHT = 1024;
	public static final int SUN_TILE_SIZE = 1024;
	public static final int DYN_TILE_SIZE = 512;

	public static final float MIN_SUN_SHADOW_ELEV = 0.16f;
	public static final float SUN_EYE_DIST_M = 96.0f;
	public static final float SUN_DEPTH_SPAN_M = 160.0f;
	public static final float DYN_NEAR_M = 0.25f;

	private static final int RING_BUFFER_USAGE = 130; // USAGE_UNIFORM (128) | USAGE_MAP_WRITE (2)
	private static final float[] PACKED_FRAME = new float[UBO_VEC4_COUNT * 4];
	private static MappableRingBuffer ringBuffer;
	private static final Set<GpuBuffer> OWNED_RING_BUFFERS = Collections.newSetFromMap(new IdentityHashMap<>());
	private static boolean frameUploaded;
	private static FramePlan lastFramePlan = FramePlan.INACTIVE;

	public record DynamicTilePlan(
		boolean active,
		int lightSlot,
		int excludeCasterId,
		boolean isSpot,
		float relX, float relY, float relZ,
		float dirX, float dirY, float dirZ,
		float cosOuter,
		float farM,
		Matrix4f renderVp,
		Matrix4f sampleVp
	) {
		public static final DynamicTilePlan INACTIVE = new DynamicTilePlan(
			false, -1, 0, false,
			0.0f, 0.0f, 0.0f,
			0.0f, -1.0f, 0.0f,
			-2.0f, 1.0f,
			new Matrix4f(), new Matrix4f()
		);
	}

	public record FramePlan(
		boolean active,
		ShaderTier tier,
		float sunHalfExtentM,
		float sunDepthSpanM,
		float sunShadowStrength,
		float sunSoftnessPx,
		float moonWeight01,
		float pcfMode,
		Vector3f sunShadowLightDir,
		Matrix4f sunRenderVp,
		Matrix4f sunSampleVp,
		DynamicTilePlan dyn0,
		DynamicTilePlan dyn1
	) {
		public static final FramePlan INACTIVE = new FramePlan(
			false, ShaderTier.OFF, 0.0f, SUN_DEPTH_SPAN_M, 0.0f, 1.2f, 0.0f, 0.0f,
			new Vector3f(0.0f, 1.0f, 0.0f), new Matrix4f(), new Matrix4f(),
			DynamicTilePlan.INACTIVE, DynamicTilePlan.INACTIVE
		);
	}

	private Sector0ShadowBridge() {
	}

	public static float sunHalfExtentForTier(ShaderTier tier) {
		if (tier == null) {
			return 0.0f;
		}
		return switch (tier) {
			case OFF -> 0.0f;
			case LOW -> 26.0f;
			case MEDIUM -> 36.0f;
			case HIGH -> 48.0f;
		};
	}

	public static float pcfModeForTier(ShaderTier tier) {
		if (tier == null) {
			return 0.0f;
		}
		return switch (tier) {
			case OFF -> 0.0f;
			case LOW -> 1.0f;
			case MEDIUM -> 2.0f;
			case HIGH -> 3.0f;
		};
	}

	public static void resetFrame() {
		frameUploaded = false;
		lastFramePlan = FramePlan.INACTIVE;
		Arrays.fill(PACKED_FRAME, 0.0f);
		PACKED_FRAME[52] = -1.0f; // dyn0 slot = -1
		PACKED_FRAME[53] = -1.0f; // dyn1 slot = -1
		PACKED_FRAME[54] = 1.0f;
		PACKED_FRAME[55] = 1.0f;
		PACKED_FRAME[56] = 1.0f / ATLAS_WIDTH;
		PACKED_FRAME[57] = 1.0f / ATLAS_HEIGHT;
		PACKED_FRAME[58] = 36.0f;
		PACKED_FRAME[59] = SUN_DEPTH_SPAN_M;
		PACKED_FRAME[61] = 1.0f;
	}

	public static void setFramePlan(FramePlan plan) {
		lastFramePlan = plan != null ? plan : FramePlan.INACTIVE;
		packPlanUniforms(lastFramePlan, PACKED_FRAME);
		frameUploaded = false;
	}

	public static FramePlan lastFramePlan() {
		return lastFramePlan;
	}

	/**
	 * Builds a texel-snapped camera-relative orthographic Sun/Moon View-Projection matrix.
	 * Clamps light elevation {@code L.y >= MIN_SUN_SHADOW_ELEV} so ultra-low horizon rays stay long
	 * and crisp without clipping or infinity stretch.
	 */
	public static void buildSunOrthoMatrices(
		Sector0AtmosphereState state,
		double camX, double camY, double camZ,
		float sunHalfExtentM,
		boolean zZeroToOne,
		Matrix4f outVp,
		Vector3f outLightDir
	) {
		float sunElev = state != null && Float.isFinite(state.sunElevation()) ? state.sunElevation() : 0.6f;
		boolean useMoon = sunElev < -0.24f;
		float rawLx = state != null ? (useMoon ? state.moonDirX() : state.sunDirX()) : 0.35f;
		float rawLy = state != null ? (useMoon ? state.moonDirY() : state.sunDirY()) : 0.90f;
		float rawLz = state != null ? (useMoon ? state.moonDirZ() : state.sunDirZ()) : 0.15f;
		if (!Float.isFinite(rawLx) || !Float.isFinite(rawLy) || !Float.isFinite(rawLz)) {
			rawLx = 0.25f;
			rawLy = 0.96f;
			rawLz = 0.10f;
		}
		float len = (float) Math.sqrt(rawLx * rawLx + rawLy * rawLy + rawLz * rawLz);
		if (len < 1e-4f) {
			rawLx = 0.25f;
			rawLy = 0.96f;
			rawLz = 0.10f;
			len = 1.0f;
		}
		float lx = rawLx / len;
		float ly = rawLy / len;
		float lz = rawLz / len;

		if (ly < MIN_SUN_SHADOW_ELEV) {
			ly = MIN_SUN_SHADOW_ELEV;
			float hLen = (float) Math.hypot(lx, lz);
			float targetHLen = (float) Math.sqrt(Math.max(0.0f, 1.0f - ly * ly));
			if (hLen < 1e-4f) {
				lx = targetHLen;
				lz = 0.0f;
			} else {
				float s = targetHLen / hLen;
				lx *= s;
				lz *= s;
			}
		}
		if (outLightDir != null) {
			outLightDir.set(lx, ly, lz);
		}

		// Right-handed light basis (right, up, L) looking along -L
		float refX = 0.0f;
		float refY = Math.abs(ly) > 0.96f ? 0.0f : 1.0f;
		float refZ = Math.abs(ly) > 0.96f ? 1.0f : 0.0f;
		// right = normalize(cross(ref, L))
		float rx = refY * lz - refZ * ly;
		float ry = refZ * lx - refX * lz;
		float rz = refX * ly - refY * lx;
		float rLen = (float) Math.sqrt(rx * rx + ry * ry + rz * rz);
		if (rLen < 1e-5f) {
			rx = 1.0f;
			ry = 0.0f;
			rz = 0.0f;
		} else {
			rx /= rLen;
			ry /= rLen;
			rz /= rLen;
		}
		// up = normalize(cross(L, right))
		float ux = ly * rz - lz * ry;
		float uy = lz * rx - lx * rz;
		float uz = lx * ry - ly * rx;
		float uLen = (float) Math.sqrt(ux * ux + uy * uy + uz * uz);
		if (uLen > 1e-5f) {
			ux /= uLen;
			uy /= uLen;
			uz /= uLen;
		}

		float halfE = Math.max(sunHalfExtentM, 4.0f);
		double texelSize = (2.0 * halfE) / SUN_TILE_SIZE;
		double cx = Double.isFinite(camX) ? camX : 0.0;
		double cy = Double.isFinite(camY) ? camY : 0.0;
		double cz = Double.isFinite(camZ) ? camZ : 0.0;

		double uCam = cx * rx + cy * ry + cz * rz;
		double vCam = cx * ux + cy * uy + cz * uz;
		double wCam = cx * lx + cy * ly + cz * lz;
		double uSnap = Math.floor(uCam / texelSize) * texelSize;
		double vSnap = Math.floor(vCam / texelSize) * texelSize;
		double wSnap = Math.floor(wCam / texelSize) * texelSize;

		float du = (float) (uSnap - uCam);
		float dv = (float) (vSnap - vCam);
		float dw = (float) (wSnap - wCam);
		float centerX = rx * du + ux * dv + lx * dw;
		float centerY = ry * du + uy * dv + ly * dw;
		float centerZ = rz * du + uz * dv + lz * dw;

		float eyeX = centerX + lx * SUN_EYE_DIST_M;
		float eyeY = centerY + ly * SUN_EYE_DIST_M;
		float eyeZ = centerZ + lz * SUN_EYE_DIST_M;

		outVp.setOrtho(-halfE, halfE, -halfE, halfE, 0.0f, SUN_DEPTH_SPAN_M, zZeroToOne)
			.lookAt(eyeX, eyeY, eyeZ, centerX, centerY, centerZ, ux, uy, uz);
	}

	/**
	 * Plans all 3 shadow tiles ({@code Sun/Moon}, {@code Dyn0}, {@code Dyn1}) for the current frame.
	 * Expects {@link Sector0ShaderBridge#selectTopLights(int)} to have already finalized the sorted light array.
	 */
	public static FramePlan planFrame(
		Sector0AtmosphereState atmState,
		OpticsProfile optics,
		ShaderTier tier,
		boolean entityShadowsEnabled,
		boolean dynamicLightsEnabled,
		double camX, double camY, double camZ,
		float camFwdX, float camFwdY, float camFwdZ,
		boolean zZeroToOne,
		int activeLightCount
	) {
		if (!entityShadowsEnabled || tier == null || tier == ShaderTier.OFF) {
			return FramePlan.INACTIVE;
		}
		OpticsProfile opt = optics != null ? optics : OpticsProfile.SUPPRESSED;
		if (opt.suppressFog() || opt.scopeAtten01() <= 0.01f) {
			return FramePlan.INACTIVE;
		}

		float sunHalfE = sunHalfExtentForTier(tier);
		float pcfMode = pcfModeForTier(tier);
		float sunElev = atmState != null && Float.isFinite(atmState.sunElevation()) ? atmState.sunElevation() : 0.6f;
		boolean useMoon = sunElev < -0.24f;
		float moonWeight = useMoon ? 1.0f : 0.0f;
		float skyExp = atmState != null ? clamp01(atmState.skyExposure01()) : 1.0f;
		float rain = atmState != null ? clamp01(atmState.liquidRain01()) : 0.0f;
		float thunder = atmState != null ? clamp01(atmState.thunderLevel01()) : 0.0f;
		float snow = atmState != null ? clamp01(atmState.snow01()) : 0.0f;

		float weatherVis = Math.max(0.0f, 1.0f - rain * 0.72f - thunder * 0.20f - snow * 0.50f);
		float twilightFade;
		if (!useMoon) {
			// Sun shadows fade out smoothly just before sunrise/after sunset crossing -0.24
			twilightFade = smoothstep(-0.24f, -0.06f, sunElev);
		} else {
			float moonElev = atmState != null && Float.isFinite(atmState.moonDirY()) ? atmState.moonDirY() : 0.5f;
			twilightFade = smoothstep(-0.24f, -0.34f, sunElev) * smoothstep(0.04f, 0.24f, moonElev);
		}
		float baseStrength = useMoon ? 0.42f : 0.76f;
		float sunStrength = Math.clamp(baseStrength * skyExp * weatherVis * twilightFade, 0.0f, 1.0f);
		float sunSoftnessPx = Math.clamp(
			1.15f + rain * 1.15f + snow * 0.75f + thunder * 0.45f + moonWeight * 0.55f,
			1.0f, 2.9f
		);

		Vector3f sunLightDir = new Vector3f();
		Matrix4f sunRenderVp = new Matrix4f();
		Matrix4f sunSampleVp = new Matrix4f();
		buildSunOrthoMatrices(atmState, camX, camY, camZ, sunHalfE, zZeroToOne, sunRenderVp, sunLightDir);
		if (zZeroToOne) {
			sunSampleVp.set(sunRenderVp);
		} else {
			buildSunOrthoMatrices(atmState, camX, camY, camZ, sunHalfE, true, sunSampleVp, null);
		}

		// Dynamic light tile selection (LOW: 1 tile, MEDIUM/HIGH: 2 tiles)
		int maxDyn = (dynamicLightsEnabled && activeLightCount > 0)
			? (tier == ShaderTier.LOW ? 1 : 2)
			: 0;
		DynamicTilePlan dyn0 = DynamicTilePlan.INACTIVE;
		DynamicTilePlan dyn1 = DynamicTilePlan.INACTIVE;
		if (maxDyn > 0) {
			int bestSlot0 = -1;
			float bestScore0 = -1.0f;
			int bestSlot1 = -1;
			float bestScore1 = -1.0f;
			int count = Math.min(activeLightCount, Sector0ShaderBridge.sortedLightCount());
			for (int i = 0; i < count; i++) {
				PackedLight l = Sector0ShaderBridge.sortedLight(i);
				if (l == null || l.intensity() <= 0.03f || l.rangeM() <= 1.0f) {
					continue;
				}
				float d = (float) Math.sqrt(l.relX() * l.relX() + l.relY() * l.relY() + l.relZ() * l.relZ());
				if (!Float.isFinite(d)) {
					continue;
				}
				boolean spot = l.isSpot();
				if (!spot && d > 30.0f) {
					continue;
				}
				if (spot && d > l.rangeM() + 36.0f) {
					continue;
				}
				float score = (l.intensity() * Math.min(l.rangeM(), 44.0f) * (spot ? 3.2f : 1.0f)) / (3.0f + d);
				if (score > bestScore0) {
					bestScore1 = bestScore0;
					bestSlot1 = bestSlot0;
					bestScore0 = score;
					bestSlot0 = i;
				} else if (maxDyn >= 2 && score > bestScore1) {
					bestScore1 = score;
					bestSlot1 = i;
				}
			}
			if (bestSlot0 >= 0) {
				dyn0 = buildDynamicTilePlan(
					bestSlot0, Sector0ShaderBridge.sortedLight(bestSlot0),
					camFwdX, camFwdY, camFwdZ, zZeroToOne
				);
			}
			if (maxDyn >= 2 && bestSlot1 >= 0) {
				dyn1 = buildDynamicTilePlan(
					bestSlot1, Sector0ShaderBridge.sortedLight(bestSlot1),
					camFwdX, camFwdY, camFwdZ, zZeroToOne
				);
			}
		}

		boolean anyActive = sunStrength > 0.01f || dyn0.active() || dyn1.active();
		if (!anyActive) {
			return FramePlan.INACTIVE;
		}
		return new FramePlan(
			true, tier, sunHalfE, SUN_DEPTH_SPAN_M, sunStrength, sunSoftnessPx, moonWeight, pcfMode,
			sunLightDir, sunRenderVp, sunSampleVp, dyn0, dyn1
		);
	}

	private static DynamicTilePlan buildDynamicTilePlan(
		int slot,
		PackedLight light,
		float camFwdX, float camFwdY, float camFwdZ,
		boolean zZeroToOne
	) {
		if (light == null) {
			return DynamicTilePlan.INACTIVE;
		}
		float lx = light.relX();
		float ly = light.relY();
		float lz = light.relZ();
		float farM = Math.clamp(light.rangeM(), 2.0f, 64.0f);
		boolean isSpot = light.isSpot();
		float dx;
		float dy;
		float dz;
		float fovY;
		if (isSpot) {
			dx = light.dirX();
			dy = light.dirY();
			dz = light.dirZ();
			float dLen = (float) Math.sqrt(dx * dx + dy * dy + dz * dz);
			if (dLen < 1e-4f) {
				return DynamicTilePlan.INACTIVE;
			}
			dx /= dLen;
			dy /= dLen;
			dz /= dLen;
			float halfAng = (float) Math.acos(Math.clamp(light.cosOuter(), -0.95f, 0.995f));
			fovY = Math.clamp(
				2.0f * halfAng + (float) Math.toRadians(12.0),
				(float) Math.toRadians(35.0),
				(float) Math.toRadians(115.0)
			);
		} else {
			// Aim wide-angle point-light frustum from blast/fire toward camera view focus
			float tx = camFwdX * 4.0f - lx;
			float ty = camFwdY * 4.0f - ly;
			float tz = camFwdZ * 4.0f - lz;
			float tLen = (float) Math.sqrt(tx * tx + ty * ty + tz * tz);
			if (tLen < 0.35f) {
				tx = -lx;
				ty = -ly;
				tz = -lz;
				tLen = (float) Math.sqrt(tx * tx + ty * ty + tz * tz);
			}
			if (tLen < 0.1f) {
				dx = 0.0f;
				dy = -1.0f;
				dz = 0.0f;
			} else {
				dx = tx / tLen;
				dy = ty / tLen;
				dz = tz / tLen;
			}
			fovY = (float) Math.toRadians(110.0);
		}

		float upX = 0.0f;
		float upY = Math.abs(dy) > 0.95f ? 0.0f : 1.0f;
		float upZ = Math.abs(dy) > 0.95f ? 1.0f : 0.0f;

		Matrix4f renderVp = new Matrix4f()
			.setPerspective(fovY, 1.0f, DYN_NEAR_M, farM, zZeroToOne)
			.lookAt(lx, ly, lz, lx + dx, ly + dy, lz + dz, upX, upY, upZ);
		Matrix4f sampleVp = zZeroToOne
			? new Matrix4f(renderVp)
			: new Matrix4f()
				.setPerspective(fovY, 1.0f, DYN_NEAR_M, farM, true)
				.lookAt(lx, ly, lz, lx + dx, ly + dy, lz + dz, upX, upY, upZ);

		return new DynamicTilePlan(
			true, slot, light.ownerEntityId(), isSpot,
			lx, ly, lz, dx, dy, dz, light.cosOuter(), farM, renderVp, sampleVp
		);
	}

	/**
	 * Packs all 16 std140 {@code vec4}s (64 finite floats) for {@code Sector0ShadowData}.
	 */
	public static void packPlanUniforms(FramePlan plan, float[] out64) {
		if (out64 == null || out64.length < UBO_VEC4_COUNT * 4) {
			return;
		}
		Arrays.fill(out64, 0.0f);
		FramePlan p = plan != null ? plan : FramePlan.INACTIVE;

		// 0..3: SunVp columns (zZeroToOne = true so lc.z is directly [0..1] linear depth)
		putMat4Cols(p.sunSampleVp(), out64, 0);
		// 4..7: Dyn0Vp columns
		putMat4Cols(p.dyn0().sampleVp(), out64, 16);
		// 8..11: Dyn1Vp columns
		putMat4Cols(p.dyn1().sampleVp(), out64, 32);

		// 12: ShadowMeta0 (x=sunShadowStrength, y=sunSoftnessPx, z=sunCasterFadeDistM, w=pcfMode)
		out64[48] = p.active() ? clamp01(p.sunShadowStrength()) : 0.0f;
		out64[49] = finite(p.sunSoftnessPx(), 1.2f);
		out64[50] = Math.max(finite(p.sunHalfExtentM(), 36.0f) * 0.96f, 4.0f);
		out64[51] = p.active() ? finite(p.pcfMode(), 0.0f) : 0.0f;

		// 13: ShadowMeta1 (x=dyn0Slot, y=dyn1Slot, z=dyn0FarM, w=dyn1FarM)
		out64[52] = (p.active() && p.dyn0().active()) ? (float) p.dyn0().lightSlot() : -1.0f;
		out64[53] = (p.active() && p.dyn1().active()) ? (float) p.dyn1().lightSlot() : -1.0f;
		out64[54] = (p.active() && p.dyn0().active()) ? Math.max(p.dyn0().farM(), 1.0f) : 1.0f;
		out64[55] = (p.active() && p.dyn1().active()) ? Math.max(p.dyn1().farM(), 1.0f) : 1.0f;

		// 14: ShadowMeta2 (x=invAtlasW, y=invAtlasH, z=sunHalfExtentM, w=sunDepthSpanM)
		out64[56] = 1.0f / ATLAS_WIDTH;
		out64[57] = 1.0f / ATLAS_HEIGHT;
		out64[58] = Math.max(finite(p.sunHalfExtentM(), 36.0f), 4.0f);
		out64[59] = Math.max(finite(p.sunDepthSpanM(), SUN_DEPTH_SPAN_M), 16.0f);

		// 15: ShadowMeta3 (xyz=sunShadowLightDir, w=moonWeight01)
		Vector3f dir = p.sunShadowLightDir();
		out64[60] = dir != null ? finite(dir.x, 0.0f) : 0.0f;
		out64[61] = dir != null ? finite(dir.y, 1.0f) : 1.0f;
		out64[62] = dir != null ? finite(dir.z, 0.0f) : 0.0f;
		out64[63] = clamp01(p.moonWeight01());
	}

	private static void putMat4Cols(Matrix4f m, float[] out, int offset) {
		if (m == null) {
			out[offset] = 1.0f;
			out[offset + 5] = 1.0f;
			out[offset + 10] = 1.0f;
			out[offset + 15] = 1.0f;
			return;
		}
		out[offset] = finite(m.m00(), 1.0f);
		out[offset + 1] = finite(m.m01(), 0.0f);
		out[offset + 2] = finite(m.m02(), 0.0f);
		out[offset + 3] = finite(m.m03(), 0.0f);
		out[offset + 4] = finite(m.m10(), 0.0f);
		out[offset + 5] = finite(m.m11(), 1.0f);
		out[offset + 6] = finite(m.m12(), 0.0f);
		out[offset + 7] = finite(m.m13(), 0.0f);
		out[offset + 8] = finite(m.m20(), 0.0f);
		out[offset + 9] = finite(m.m21(), 0.0f);
		out[offset + 10] = finite(m.m22(), 1.0f);
		out[offset + 11] = finite(m.m23(), 0.0f);
		out[offset + 12] = finite(m.m30(), 0.0f);
		out[offset + 13] = finite(m.m31(), 0.0f);
		out[offset + 14] = finite(m.m32(), 0.0f);
		out[offset + 15] = finite(m.m33(), 1.0f);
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
		lastFramePlan = FramePlan.INACTIVE;
	}

	private static float finite(float v, float fallback) {
		return Float.isFinite(v) ? v : fallback;
	}

	private static float clamp01(float v) {
		return Float.isFinite(v) ? Math.clamp(v, 0.0f, 1.0f) : 0.0f;
	}

	private static float smoothstep(float edge0, float edge1, float x) {
		float t = Math.clamp((x - edge0) / (edge1 - edge0), 0.0f, 1.0f);
		return t * t * (3.0f - 2.0f * t);
	}
}

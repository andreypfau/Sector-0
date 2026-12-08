package com.sector0.client.uav;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.LevelSolidBlockQuery;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.FiberFilamentClientState;
import com.sector0.client.state.ClientWorldState.UavClientEntity;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import com.sector0.client.vfx.DecalTextureAtlas;
import com.sector0.client.vfx.Sector0VfxRenderer;
import java.util.Collection;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.OrderedSubmitNodeCollector;
import net.minecraft.client.renderer.texture.OverlayTexture;
import net.minecraft.core.BlockPos;
import net.minecraft.util.LightCoordsUtil;
import net.minecraft.world.level.LightLayer;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix3f;
import org.joml.Matrix4f;
import org.joml.Vector3f;

/**
 * Renders deployed and post-snap fading ({@code 8.0 s}) optical-fiber control filaments as a
 * camera-facing 1-px clamped translucent ribbon with cached {@code +0.02 m} terrain drape,
 * 4 Hz cached chunk lighting, and grazing sun glint.
 */
public final class FiberFilamentRenderer {
	public static final float MIN_WIDTH_M = 0.004f;
	public static final float MAX_WIDTH_M = 0.28f;
	public static final float TERRAIN_DRAPE_OFFSET_M = 0.02f;
	public static final float ALPHA_SHADOW_BASE = 0.14f;
	public static final float ALPHA_GLINT_PEAK = 0.42f;
	public static final float GLINT_DOT_THRESHOLD = 0.25f;
	public static final long LIGHT_REFRESH_INTERVAL_NS = 250_000_000L;
	private static final float WIND_SWAY_AMPLITUDE_M = 0.014f;
	private static final int FIBER_BASE_RGB = 0xD7E4F0;
	private static final int FIBER_GLINT_RGB = 0xF6FAFF;
	private static final int FIBER_FLIR_RGB = 0x8A8A8A;

	private static final Map<Integer, CachedFilament> FILAMENT_CACHE = new ConcurrentHashMap<>();

	private static final class CachedFilament {
		int syncVersion;
		int nodeCount;
		float firstX;
		float firstY;
		float firstZ;
		float lastX;
		float lastY;
		float lastZ;
		int worldIdentity;
		boolean hadSolidQuery;
		float[] baseX = new float[0];
		float[] baseY = new float[0];
		float[] baseZ = new float[0];
		boolean[] groundResting = new boolean[0];
		float[] segSkyFactor = new float[0];
		int[] segPackedLight = new int[0];
		long lastLightRefreshNs;
		boolean lightInitialized;
	}

	private FiberFilamentRenderer() {
	}

	public static void clearCache() {
		FILAMENT_CACHE.clear();
	}

	public static void render(
		PoseStack poseStack,
		OrderedSubmitNodeCollector translucentOrder,
		DecalTextureAtlas atlas,
		ClientWorldState worldState,
		Vec3 cam,
		float partialTick,
		boolean flirActive,
		ClientLevel level
	) {
		if (poseStack == null || translucentOrder == null || atlas == null || worldState == null || cam == null) {
			return;
		}
		Collection<FiberFilamentClientState> filaments = worldState.fiberFilaments();
		if (filaments.isEmpty()) {
			if (!FILAMENT_CACHE.isEmpty()) {
				FILAMENT_CACHE.clear();
			}
			return;
		}
		atlas.ensureUploaded();

		float fovRad = resolveFovRad();
		int viewportHeightPx = resolveViewportHeightPx();
		float[] sunInfo = resolveSunDirectionAndIntensity(level, partialTick);
		long frameNs = Sector0WorldRenderer.frameTimeNs();
		float timeSec = (frameNs % 3_600_000_000_000L) * 1e-9f;

		translucentOrder.submitCustomGeometry(
			poseStack,
			Sector0VfxRenderer.translucentNoDepthWriteQuads(atlas.solidWhiteTextureId()),
			(pose, vc) -> emitFilamentQuads(
				pose.pose(),
				pose.normal(),
				vc,
				worldState,
				cam,
				null,
				sunInfo[0], sunInfo[1], sunInfo[2], sunInfo[3],
				fovRad,
				viewportHeightPx,
				timeSec,
				flirActive,
				frameNs,
				level
			)
		);
	}

	public static void emitFilamentQuads(
		Matrix4f mat,
		VertexConsumer vc,
		ClientWorldState worldState,
		Vec3 cam,
		SolidBlockQuery solidQuery,
		float sunDirX, float sunDirY, float sunDirZ,
		float sunVis01,
		float fovRad,
		int viewportHeightPx,
		float timeSec,
		boolean flirActive
	) {
		emitFilamentQuads(
			mat, null, vc, worldState, cam, solidQuery,
			sunDirX, sunDirY, sunDirZ, sunVis01,
			fovRad, viewportHeightPx, timeSec, flirActive,
			0L, null
		);
	}

	private static void emitFilamentQuads(
		Matrix4f mat,
		Matrix3f normMat,
		VertexConsumer vc,
		ClientWorldState worldState,
		Vec3 cam,
		SolidBlockQuery solidQuery,
		float sunDirX, float sunDirY, float sunDirZ,
		float sunVis01,
		float fovRad,
		int viewportHeightPx,
		float timeSec,
		boolean flirActive,
		long frameNs,
		ClientLevel level
	) {
		Collection<FiberFilamentClientState> filaments = worldState.fiberFilaments();
		if (filaments.isEmpty()) {
			if (!FILAMENT_CACHE.isEmpty()) {
				FILAMENT_CACHE.clear();
			}
			return;
		}
		if (FILAMENT_CACHE.size() > filaments.size()) {
			FILAMENT_CACHE.keySet().removeIf(id -> {
				for (FiberFilamentClientState f : filaments) {
					if (f.uavId() == id) {
						return false;
					}
				}
				return true;
			});
		}

		Vector3f sunDir = new Vector3f(sunDirX, sunDirY, sunDirZ);
		if (sunDir.lengthSquared() < 1e-5f) {
			sunDir.set(0.42f, 0.78f, -0.46f);
		} else {
			sunDir.normalize();
		}

		SolidBlockQuery lazySolidQuery = solidQuery;
		BlockPos.MutableBlockPos lightPos = level != null ? new BlockPos.MutableBlockPos() : null;
		int worldId = level != null
			? System.identityHashCode(level)
			: (solidQuery != null ? System.identityHashCode(solidQuery) : 0);
		boolean hasSolidSource = solidQuery != null || level != null;

		float[] p0 = new float[3];
		float[] p1 = new float[3];
		float[] liveTail = new float[3];
		Vector3f tangent = new Vector3f();
		Vector3f toCam = new Vector3f();
		Vector3f halfVec = new Vector3f();
		Vector3f side = new Vector3f();
		Vector3f refUp = new Vector3f();
		Vector3f vNorm = new Vector3f();

		for (FiberFilamentClientState filament : filaments) {
			float snapFade = filament.alphaMultiplier();
			if (snapFade <= 0.005f) {
				continue;
			}
			List<float[]> nodes = filament.nodes();
			int nodeCount = nodes.size();
			if (nodeCount < 2) {
				continue;
			}

			CachedFilament cache = FILAMENT_CACHE.computeIfAbsent(filament.uavId(), ignored -> new CachedFilament());
			float[] firstNode = nodes.get(0);
			float[] lastNode = nodes.get(nodeCount - 1);
			boolean geomStale = cache.syncVersion != filament.syncVersion()
				|| cache.nodeCount != nodeCount
				|| cache.worldIdentity != worldId
				|| cache.hadSolidQuery != hasSolidSource
				|| cache.firstX != firstNode[0] || cache.firstY != firstNode[1] || cache.firstZ != firstNode[2]
				|| cache.lastX != lastNode[0] || cache.lastY != lastNode[1] || cache.lastZ != lastNode[2];
			if (geomStale) {
				if (lazySolidQuery == null && level != null) {
					lazySolidQuery = new LevelSolidBlockQuery(level);
				}
				refreshGeometryCache(cache, filament, nodes, lazySolidQuery, worldId, hasSolidSource);
			}

			if (!flirActive && level != null) {
				boolean lightStale = !cache.lightInitialized
					|| frameNs <= 0L
					|| frameNs < cache.lastLightRefreshNs
					|| (frameNs - cache.lastLightRefreshNs) >= LIGHT_REFRESH_INTERVAL_NS;
				if (lightStale) {
					refreshLightCache(cache, level, lightPos, frameNs);
				}
			}

			boolean hasLiveTail = false;
			if (!filament.snapped() && frameNs > 0L) {
				UavClientEntity liveUav = worldState.activeUav(filament.uavId()).orElse(null);
				if (liveUav != null) {
					var bracket = liveUav.sampleAtFrameNs(frameNs);
					double[] a = bracket.prev().pos();
					double[] b = bracket.next().pos();
					float t = bracket.alpha();
					liveTail[0] = (float) (a[0] + (b[0] - a[0]) * t);
					liveTail[1] = (float) (a[1] + (b[1] - a[1]) * t);
					liveTail[2] = (float) (a[2] + (b[2] - a[2]) * t);
					double distSq = Math.pow(liveTail[0] - lastNode[0], 2)
						+ Math.pow(liveTail[1] - lastNode[1], 2)
						+ Math.pow(liveTail[2] - lastNode[2], 2);
					hasLiveTail = Double.isFinite(distSq) && distSq > 0.04 && distSq < 1600.0;
				}
			}

			int count = nodeCount + (hasLiveTail ? 1 : 0);
			resolveCachedNodePos(cache, 0, false, timeSec, p0);

			for (int i = 0; i < count - 1; i++) {
				if (i + 1 < nodeCount) {
					boolean airborneEligible = (i + 1 < count - 1) || filament.snapped();
					resolveCachedNodePos(cache, i + 1, airborneEligible, timeSec, p1);
				} else {
					p1[0] = liveTail[0];
					p1[1] = liveTail[1];
					p1[2] = liveTail[2];
				}

				tangent.set(p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]);
				float segLenSq = tangent.lengthSquared();
				if (!Float.isFinite(segLenSq) || segLenSq < 1e-8f) {
					p0[0] = p1[0];
					p0[1] = p1[1];
					p0[2] = p1[2];
					continue;
				}
				tangent.div((float) Math.sqrt(segLenSq));

				float mx = (p0[0] + p1[0]) * 0.5f;
				float my = (p0[1] + p1[1]) * 0.5f;
				float mz = (p0[2] + p1[2]) * 0.5f;

				float lx0 = (float) (p0[0] - cam.x);
				float ly0 = (float) (p0[1] - cam.y);
				float lz0 = (float) (p0[2] - cam.z);
				float lx1 = (float) (p1[0] - cam.x);
				float ly1 = (float) (p1[1] - cam.y);
				float lz1 = (float) (p1[2] - cam.z);

				toCam.set((float) (cam.x - mx), (float) (cam.y - my), (float) (cam.z - mz));
				float dist = toCam.length();
				if (!Float.isFinite(dist) || dist < 1e-4f || dist > 380.0f) {
					p0[0] = p1[0];
					p0[1] = p1[1];
					p0[2] = p1[2];
					continue;
				}
				toCam.div(dist);

				tangent.cross(toCam, side);
				if (side.lengthSquared() < 1e-6f) {
					refUp.set(Math.abs(tangent.y) > 0.9f ? 1.0f : 0.0f, Math.abs(tangent.y) > 0.9f ? 0.0f : 1.0f, 0.0f);
					tangent.cross(refUp, side);
				}
				side.normalize();

				double d0 = Math.sqrt((double) lx0 * lx0 + (double) ly0 * ly0 + (double) lz0 * lz0);
				double d1 = Math.sqrt((double) lx1 * lx1 + (double) ly1 * ly1 + (double) lz1 * lz1);
				float hw0 = computeSegmentWidthM(d0, fovRad, viewportHeightPx) * 0.5f;
				float hw1 = computeSegmentWidthM(d1, fovRad, viewportHeightPx) * 0.5f;

				int rgb;
				float alpha;
				int light;
				if (flirActive) {
					rgb = FIBER_FLIR_RGB;
					alpha = 0.09f * snapFade;
					light = LightCoordsUtil.FULL_BRIGHT;
				} else {
					halfVec.set(toCam).add(sunDir);
					if (halfVec.lengthSquared() < 1e-6f) {
						halfVec.set(sunDir);
					} else {
						halfVec.normalize();
					}
					int segIdx = Math.min(i, Math.max(0, cache.segSkyFactor.length - 1));
					float localSunVis = sunVis01 * (level != null && cache.lightInitialized ? cache.segSkyFactor[segIdx] : 1.0f);
					alpha = computeGlintAlpha(tangent, halfVec, localSunVis, snapFade);
					float glintMix = Math.clamp(
						(alpha / Math.max(snapFade, 0.01f) - ALPHA_SHADOW_BASE) / (ALPHA_GLINT_PEAK - ALPHA_SHADOW_BASE),
						0.0f, 1.0f
					);
					rgb = lerpRgb(FIBER_BASE_RGB, FIBER_GLINT_RGB, glintMix);
					light = (level != null && cache.lightInitialized)
						? cache.segPackedLight[segIdx]
						: LightCoordsUtil.FULL_SKY;
				}
				int a = Math.clamp(Math.round(alpha * 255.0f), 1, 255);
				int argb = (a << 24) | (rgb & 0x00FFFFFF);

				float sx0 = side.x * hw0;
				float sy0 = side.y * hw0;
				float sz0 = side.z * hw0;
				float sx1 = side.x * hw1;
				float sy1 = side.y * hw1;
				float sz1 = side.z * hw1;

				// Strict CCW winding facing +toCam: (side) x (+tangent) = tangent x toCam? Wait: side = tangent x toCam,
				// so (-side -> +side) x (p0 -> p1) = (+side) x (+tangent) = -toCam? Let's emit (+side -> -side) bottom to top
				// OR (-side -> +side) so (+AB) x (+AD) = +toCam:
				// Verify: if tangent = +Y, toCam = +Z, then side = +Y x +Z = +X.
				// Let v0 = p0 + side, v1 = p0 - side -> v0->v1 = -X. v0->v3 = p1-p0 = +Y. (-X) x (+Y) = -Z (away!).
				// Wait: v0 = p0 - side, v1 = p0 + side -> v0->v1 = +X. v0->v3 = +Y. (+X) x (+Y) = +Z = +toCam (CCW)!
				if (normMat != null) {
					normMat.transform(vNorm.set(toCam)).normalize();
				} else {
					vNorm.set(toCam);
				}
				vc.addVertex(mat, lx0 - sx0, ly0 - sy0, lz0 - sz0)
					.setColor(argb).setUv(0.25f, 0.25f).setOverlay(OverlayTexture.NO_OVERLAY).setLight(light)
					.setNormal(vNorm.x, vNorm.y, vNorm.z);
				vc.addVertex(mat, lx0 + sx0, ly0 + sy0, lz0 + sz0)
					.setColor(argb).setUv(0.75f, 0.25f).setOverlay(OverlayTexture.NO_OVERLAY).setLight(light)
					.setNormal(vNorm.x, vNorm.y, vNorm.z);
				vc.addVertex(mat, lx1 + sx1, ly1 + sy1, lz1 + sz1)
					.setColor(argb).setUv(0.75f, 0.75f).setOverlay(OverlayTexture.NO_OVERLAY).setLight(light)
					.setNormal(vNorm.x, vNorm.y, vNorm.z);
				vc.addVertex(mat, lx1 - sx1, ly1 - sy1, lz1 - sz1)
					.setColor(argb).setUv(0.25f, 0.75f).setOverlay(OverlayTexture.NO_OVERLAY).setLight(light)
					.setNormal(vNorm.x, vNorm.y, vNorm.z);

				p0[0] = p1[0];
				p0[1] = p1[1];
				p0[2] = p1[2];
			}
		}
	}

	/**
	 * Computes Kajiya-Kay thin-fiber translucent alpha: {@code 0.14} base in shadow, flaring up
	 * to {@code 0.42} at grazing sun alignment ({@code abs(dot(tangent, halfVec)) < 0.25}).
	 */
	public static float computeGlintAlpha(
		Vector3f tangent,
		Vector3f halfVec,
		float sunVisibility01,
		float snapFade01
	) {
		float safeSnap = Float.isFinite(snapFade01) ? Math.clamp(snapFade01, 0.0f, 1.0f) : 0.0f;
		float safeSun = Float.isFinite(sunVisibility01) ? Math.clamp(sunVisibility01, 0.0f, 1.0f) : 0.0f;
		if (safeSnap <= 0.0f) {
			return 0.0f;
		}
		float glint = 0.0f;
		if (tangent != null && halfVec != null && safeSun > 0.005f) {
			float absDot = Math.abs(tangent.dot(halfVec));
			if (Float.isFinite(absDot) && absDot < GLINT_DOT_THRESHOLD) {
				float u = 1.0f - (absDot / GLINT_DOT_THRESHOLD);
				glint = (u * u * (3.0f - 2.0f * u)) * safeSun;
			}
		}
		float baseAlpha = ALPHA_SHADOW_BASE + (ALPHA_GLINT_PEAK - ALPHA_SHADOW_BASE) * glint;
		return baseAlpha * safeSnap;
	}

	public static float computeSegmentWidthM(double camDistM, float fovRad, int viewportHeightPx) {
		if (!Double.isFinite(camDistM) || camDistM <= 0.0) {
			return MIN_WIDTH_M;
		}
		float safeFov = Float.isFinite(fovRad) ? Math.clamp(fovRad, 0.05f, 2.9f) : (float) Math.toRadians(70.0);
		int safeH = Math.max(viewportHeightPx, 1);
		double screen1PxWorldWidth = (2.0 * camDistM * Math.tan(safeFov * 0.5)) / safeH;
		if (!Double.isFinite(screen1PxWorldWidth)) {
			return MIN_WIDTH_M;
		}
		return Math.clamp((float) Math.max(MIN_WIDTH_M, screen1PxWorldWidth), MIN_WIDTH_M, MAX_WIDTH_M);
	}

	public static void computeNodeWorldPos(
		float[] node,
		SolidBlockQuery solidQuery,
		boolean airborneEligible,
		float timeSec,
		int nodeIndex,
		float[] outPos
	) {
		float x = node[0];
		float y = node[1];
		float z = node[2];
		boolean groundResting = solidQuery != null
			&& solidQuery.isSolid((int) Math.floor(x), (int) Math.floor(y - 0.12), (int) Math.floor(z))
			&& !solidQuery.isSolid((int) Math.floor(x), (int) Math.floor(y + 0.08), (int) Math.floor(z));
		if (groundResting) {
			float frac = y - (float) Math.floor(y);
			outPos[0] = x;
			outPos[1] = frac < 0.015f ? y + TERRAIN_DRAPE_OFFSET_M : y;
			outPos[2] = z;
			return;
		}
		if (airborneEligible) {
			float phase = timeSec * 2.2f + nodeIndex * 1.15f;
			outPos[0] = x + (float) Math.sin(phase) * WIND_SWAY_AMPLITUDE_M;
			outPos[1] = y + (float) Math.cos(phase * 1.3f) * (WIND_SWAY_AMPLITUDE_M * 0.5f);
			outPos[2] = z + (float) Math.cos(phase * 0.85f) * WIND_SWAY_AMPLITUDE_M;
			return;
		}
		outPos[0] = x;
		outPos[1] = y;
		outPos[2] = z;
	}

	private static void refreshGeometryCache(
		CachedFilament cache,
		FiberFilamentClientState filament,
		List<float[]> nodes,
		SolidBlockQuery solidQuery,
		int worldId,
		boolean hasSolidSource
	) {
		int nodeCount = nodes.size();
		if (cache.baseX.length != nodeCount) {
			cache.baseX = new float[nodeCount];
			cache.baseY = new float[nodeCount];
			cache.baseZ = new float[nodeCount];
			cache.groundResting = new boolean[nodeCount];
		}
		int segCount = Math.max(1, nodeCount - 1);
		if (cache.segSkyFactor.length != segCount) {
			cache.segSkyFactor = new float[segCount];
			cache.segPackedLight = new int[segCount];
		}
		for (int i = 0; i < nodeCount; i++) {
			float[] node = nodes.get(i);
			float nx = node[0];
			float ny = node[1];
			float nz = node[2];
			boolean resting = solidQuery != null
				&& solidQuery.isSolid((int) Math.floor(nx), (int) Math.floor(ny - 0.12), (int) Math.floor(nz))
				&& !solidQuery.isSolid((int) Math.floor(nx), (int) Math.floor(ny + 0.08), (int) Math.floor(nz));
			cache.baseX[i] = nx;
			cache.baseY[i] = (resting && (ny - (float) Math.floor(ny)) < 0.015f) ? ny + TERRAIN_DRAPE_OFFSET_M : ny;
			cache.baseZ[i] = nz;
			cache.groundResting[i] = resting;
		}
		float[] first = nodes.get(0);
		float[] last = nodes.get(nodeCount - 1);
		cache.syncVersion = filament.syncVersion();
		cache.nodeCount = nodeCount;
		cache.firstX = first[0];
		cache.firstY = first[1];
		cache.firstZ = first[2];
		cache.lastX = last[0];
		cache.lastY = last[1];
		cache.lastZ = last[2];
		cache.worldIdentity = worldId;
		cache.hadSolidQuery = hasSolidSource;
		cache.lightInitialized = false;
	}

	private static void refreshLightCache(
		CachedFilament cache,
		ClientLevel level,
		BlockPos.MutableBlockPos lightPos,
		long frameNs
	) {
		int segCount = cache.nodeCount - 1;
		for (int i = 0; i < segCount; i++) {
			float mx = (cache.baseX[i] + cache.baseX[i + 1]) * 0.5f;
			float my = (cache.baseY[i] + cache.baseY[i + 1]) * 0.5f;
			float mz = (cache.baseZ[i] + cache.baseZ[i + 1]) * 0.5f;
			lightPos.set((int) Math.floor(mx), (int) Math.floor(my + 0.1), (int) Math.floor(mz));
			int sky = level.getBrightness(LightLayer.SKY, lightPos);
			cache.segSkyFactor[i] = sky / 15.0f;
			cache.segPackedLight[i] = Sector0WorldRenderer.sampleWorldLight(level, mx, my + 0.1, mz);
		}
		cache.lastLightRefreshNs = frameNs;
		cache.lightInitialized = true;
	}

	private static void resolveCachedNodePos(
		CachedFilament cache,
		int nodeIndex,
		boolean airborneEligible,
		float timeSec,
		float[] outPos
	) {
		float x = cache.baseX[nodeIndex];
		float y = cache.baseY[nodeIndex];
		float z = cache.baseZ[nodeIndex];
		if (!cache.groundResting[nodeIndex] && airborneEligible) {
			float phase = timeSec * 2.2f + nodeIndex * 1.15f;
			outPos[0] = x + (float) Math.sin(phase) * WIND_SWAY_AMPLITUDE_M;
			outPos[1] = y + (float) Math.cos(phase * 1.3f) * (WIND_SWAY_AMPLITUDE_M * 0.5f);
			outPos[2] = z + (float) Math.cos(phase * 0.85f) * WIND_SWAY_AMPLITUDE_M;
			return;
		}
		outPos[0] = x;
		outPos[1] = y;
		outPos[2] = z;
	}

	private static float resolveFovRad() {
		Minecraft mc = Minecraft.getInstance();
		if (mc != null && mc.gameRenderer != null && mc.gameRenderer.mainCamera() != null
			&& mc.gameRenderer.mainCamera().isInitialized()) {
			float fovDeg = Math.clamp(mc.gameRenderer.mainCamera().getFov(), 1.0f, 170.0f);
			return (float) Math.toRadians(fovDeg);
		}
		return (float) Math.toRadians(70.0);
	}

	private static int resolveViewportHeightPx() {
		Minecraft mc = Minecraft.getInstance();
		if (mc != null && mc.getWindow() != null) {
			var win = mc.getWindow();
			return Math.max(1, win.getGuiScaledHeight() * Math.max(1, win.getGuiScale()));
		}
		return 1080;
	}

	private static float[] resolveSunDirectionAndIntensity(ClientLevel level, float partialTick) {
		if (level == null) {
			return new float[] {0.42f, 0.78f, -0.46f, 1.0f};
		}
		float dayBright = 1.0f - Math.clamp(level.getSkyDarken() / 11.0f, 0.0f, 1.0f);
		long dayTicks = Math.floorMod(level.getDefaultClockTime(), 24000L);
		float angle = ((dayTicks + partialTick) / 24000.0f) * (float) (Math.PI * 2.0);
		float sx = (float) -Math.cos(angle);
		float sy = (float) Math.sin(angle);
		float sz = -0.28f;
		if (sy < 0.05f) {
			// Below horizon: fall back to weak moon/horizon direction so shadows stay subtle.
			sx = -sx;
			sy = Math.max(0.18f, -sy);
		}
		float len = (float) Math.hypot(sx, Math.hypot(sy, sz));
		return new float[] {sx / len, sy / len, sz / len, dayBright};
	}

	private static int lerpRgb(int c0, int c1, float t) {
		float cl = Math.clamp(t, 0.0f, 1.0f);
		int r = Math.round(((c0 >>> 16) & 0xFF) + (((c1 >>> 16) & 0xFF) - ((c0 >>> 16) & 0xFF)) * cl);
		int g = Math.round(((c0 >>> 8) & 0xFF) + (((c1 >>> 8) & 0xFF) - ((c0 >>> 8) & 0xFF)) * cl);
		int b = Math.round((c0 & 0xFF) + ((c1 & 0xFF) - (c0 & 0xFF)) * cl);
		return (Math.clamp(r, 0, 255) << 16) | (Math.clamp(g, 0, 255) << 8) | Math.clamp(b, 0, 255);
	}
}

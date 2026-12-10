package com.sector0.client.render;

import com.sector0.client.model.VehicleSpec.HeadlightDef;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Projects forward volumetric headlight cones and terrain-conforming ground illumination pools
 * in camera-relative coordinates.
 */
public final class HeadlightProjector {
	public record LightQuad(
		float x0, float y0, float z0, int c0,
		float x1, float y1, float z1, int c1,
		float x2, float y2, float z2, int c2,
		float x3, float y3, float z3, int c3
	) {
	}

	private record VoxelHit(
		int bx, int by, int bz,
		double x, double y, double z,
		double dist
	) {
	}

	private static final int CONE_SIDES = 10;
	private static final float MAX_VOLUMETRIC_LEN_M = 24.0f;
	private static final float NEAR_RADIUS_M = 0.11f;
	private static final float LENS_HALF_W_M = 0.070f;
	private static final float LENS_HALF_H_M = 0.043f;
	private static final float LENS_FWD_EPS_M = 0.008f;
	private static final float GROUND_EPS_M = 0.025f;
	private static final int WARM_BEAM_RGB = 0xFFF5DF;
	private static final int WARM_CORE_RGB = 0xFFFAEC;
	private static final int WARM_POOL_RGB = 0xFFF3D6;
	private static final int CONE_FAR_CLEAR = 0x00FFF2D2;
	private static final int POOL_EDGE_CLEAR = 0x00FFF0CC;
	public static final float TACTICAL_FLASHLIGHT_RANGE_M = 28.0f;
	public static final float TACTICAL_FLASHLIGHT_HALF_DEG = 24.0f;
	public static final float TACTICAL_VOLUMETRIC_LEN_M = 4.5f;
	public static final float TACTICAL_FLASHLIGHT_INTENSITY = 2.4f;
	public static final int TACTICAL_DIODE_RGB = 0xEEF5FF;
	public static final float TACTICAL_DIODE_R = 0.933f;
	public static final float TACTICAL_DIODE_G = 0.961f;
	public static final float TACTICAL_DIODE_B = 1.000f;

	private HeadlightProjector() {
	}

	public static List<LightQuad> project(
		List<HeadlightDef> headlights,
		Map<String, Matrix4f> hullBones,
		double vehicleX,
		double vehicleY,
		double vehicleZ,
		Quaternionf chassisRot,
		double camX,
		double camY,
		double camZ,
		SolidBlockQuery terrain
	) {
		return project(
			headlights, hullBones, vehicleX, vehicleY, vehicleZ, chassisRot,
			camX, camY, camZ, terrain, 1.0f
		);
	}

	/**
	 * Projects soft diffused headlights modulated by {@code nightFactor} ({@code 0.0} = bright open daylight,
	 * {@code 1.0} = night or dark interior). In daylight the volumetric cone nearly vanishes while the lamp
	 * lens stays softly lit; at dusk/night a diffused multi-step beam with Fresnel edge fade and feathered
	 * ground pool illuminates the terrain ahead without harsh opaque cone edges.
	 */
	public static List<LightQuad> project(
		List<HeadlightDef> headlights,
		Map<String, Matrix4f> hullBones,
		double vehicleX,
		double vehicleY,
		double vehicleZ,
		Quaternionf chassisRot,
		double camX,
		double camY,
		double camZ,
		SolidBlockQuery terrain,
		float nightFactor
	) {
		return project(
			headlights, hullBones, vehicleX, vehicleY, vehicleZ, chassisRot,
			camX, camY, camZ, terrain, nightFactor, false
		);
	}

	/**
	 * Projects headlights in camera-relative coordinates. When {@code lensOnly} is true (Sector-0 dynamic
	 * shader lights active), only the warm lamp lens core is rasterized while the shader lights 3D surfaces.
	 */
	public static List<LightQuad> project(
		List<HeadlightDef> headlights,
		Map<String, Matrix4f> hullBones,
		double vehicleX,
		double vehicleY,
		double vehicleZ,
		Quaternionf chassisRot,
		double camX,
		double camY,
		double camZ,
		SolidBlockQuery terrain,
		float nightFactor,
		boolean lensOnly
	) {
		Objects.requireNonNull(headlights, "headlights");
		Objects.requireNonNull(hullBones, "hullBones");
		Objects.requireNonNull(chassisRot, "chassisRot");
		Objects.requireNonNull(terrain, "terrain");

		if (headlights.isEmpty()) {
			return List.of();
		}
		float night = Float.isFinite(nightFactor) ? Math.clamp(nightFactor, 0.0f, 1.0f) : 1.0f;
		float beamVisibility = 0.045f + 0.955f * (night * night * 0.45f + night * 0.55f);
		float poolVisibility = 0.05f + 0.95f * night;

		List<LightQuad> out = new ArrayList<>(headlights.size() * (lensOnly ? 8 : (CONE_SIDES * 6 + 32)));
		Vector3f localOrigin = new Vector3f();
		Vector3f localDir = new Vector3f();
		Vector3f worldOffset = new Vector3f();
		Vector3f worldDir = new Vector3f();

		for (HeadlightDef def : headlights) {
			Matrix4f boneMat = hullBones.get(def.parentBone());
			if (boneMat == null) {
				continue;
			}
			float rangeM = Float.isFinite(def.rangeM()) ? Math.max(def.rangeM(), 0.5f) : 24.0f;
			float coneDeg = Float.isFinite(def.coneDeg()) ? Math.clamp(def.coneDeg(), 2.0f, 120.0f) : 36.0f;
			double halfRad = Math.toRadians(coneDeg * 0.5f);

			boneMat.transformPosition(localOrigin.set(def.pos()));
			boneMat.transformDirection(localDir.set(def.dir()));
			if (localDir.lengthSquared() < 1e-8f) {
				continue;
			}
			localDir.normalize();

			chassisRot.transform(localOrigin, worldOffset);
			double wx = vehicleX + worldOffset.x;
			double wy = vehicleY + worldOffset.y;
			double wz = vehicleZ + worldOffset.z;
			chassisRot.transform(localDir, worldDir).normalize();

			float ox = (float) (wx - camX);
			float oy = (float) (wy - camY);
			float oz = (float) (wz - camZ);

			emitLensCore(ox, oy, oz, worldDir, chassisRot, night, out);
			if (lensOnly) {
				continue;
			}

			VoxelHit wallHit = raycastVoxel(wx, wy, wz, worldDir.x, worldDir.y, worldDir.z, rangeM, terrain);
			float maxBeamLen = wallHit != null ? (float) wallHit.dist() : rangeM;
			emitCone(ox, oy, oz, worldDir, halfRad, Math.min(rangeM, Math.min(maxBeamLen, MAX_VOLUMETRIC_LEN_M)), beamVisibility, out);
			emitContinuousGroundSpread(
				wx, wy, wz, worldDir, Math.min(rangeM, Math.min(maxBeamLen, 22.0f)),
				halfRad, camX, camY, camZ, terrain, poolVisibility, out
			);
		}
		return out;
	}

	/**
	 * Submits vehicle headlights as smooth 3D dynamic spotlights to {@link Sector0ShaderBridge}.
	 */
	public static void submitDynamicLights(
		List<HeadlightDef> headlights,
		Map<String, Matrix4f> hullBones,
		double vehicleX, double vehicleY, double vehicleZ,
		Quaternionf chassisRot,
		double camX, double camY, double camZ,
		float nightFactor
	) {
		submitDynamicLights(
			headlights, hullBones, vehicleX, vehicleY, vehicleZ, chassisRot, camX, camY, camZ, nightFactor, 0
		);
	}

	public static void submitDynamicLights(
		List<HeadlightDef> headlights,
		Map<String, Matrix4f> hullBones,
		double vehicleX, double vehicleY, double vehicleZ,
		Quaternionf chassisRot,
		double camX, double camY, double camZ,
		float nightFactor,
		int ownerVehicleId
	) {
		if (headlights == null || headlights.isEmpty() || hullBones == null || chassisRot == null) {
			return;
		}
		float night = Float.isFinite(nightFactor) ? Math.clamp(nightFactor, 0.0f, 1.0f) : 0.5f;
		// Subtle warm daylight glint near lens; rich far-reaching diffused illumination at dusk/night/indoors.
		float intensity = 0.08f + 1.85f * (night * night * 0.40f + night * 0.60f);
		Vector3f localOrigin = new Vector3f();
		Vector3f localDir = new Vector3f();
		Vector3f worldOffset = new Vector3f();
		Vector3f worldDir = new Vector3f();

		for (HeadlightDef def : headlights) {
			Matrix4f boneMat = hullBones.get(def.parentBone());
			if (boneMat == null) {
				continue;
			}
			boneMat.transformPosition(localOrigin.set(def.pos()));
			boneMat.transformDirection(localDir.set(def.dir()));
			if (localDir.lengthSquared() < 1e-8f) {
				continue;
			}
			localDir.normalize();
			chassisRot.transform(localOrigin, worldOffset);
			chassisRot.transform(localDir, worldDir).normalize();

			float rangeM = Math.clamp(Float.isFinite(def.rangeM()) ? def.rangeM() : 36.0f, 8.0f, 52.0f);
			// Wider outer diffusion angle (real headlamps spill smoothly beyond the bright central beam).
			float outerHalfRad = (float) Math.toRadians(Math.clamp(def.coneDeg() * 0.5f + 18.0f, 22.0f, 52.0f));
			Sector0ShaderBridge.addSpotLight(
				vehicleX + worldOffset.x + worldDir.x * 0.08,
				vehicleY + worldOffset.y + worldDir.y * 0.08,
				vehicleZ + worldOffset.z + worldDir.z * 0.08,
				camX, camY, camZ,
				worldDir.x, worldDir.y, worldDir.z,
				outerHalfRad,
				rangeM,
				1.0f, 0.94f, 0.80f,
				intensity,
				ownerVehicleId
			);
		}
	}

	/**
	 * Submits a cool 6000K ({@code #EEF5FF}) tactical weapon flashlight spotlight ({@code 28 m}, {@code 24 deg}
	 * half-angle, {@code intensity = 2.4}) to {@link Sector0ShaderBridge}.
	 */
	public static void submitTacticalFlashlightDynamicLight(
		double wx, double wy, double wz,
		float dirX, float dirY, float dirZ,
		double camX, double camY, double camZ,
		float nightFactor
	) {
		submitTacticalFlashlightDynamicLight(wx, wy, wz, dirX, dirY, dirZ, camX, camY, camZ, nightFactor, 0);
	}

	public static void submitTacticalFlashlightDynamicLight(
		double wx, double wy, double wz,
		float dirX, float dirY, float dirZ,
		double camX, double camY, double camZ,
		float nightFactor,
		int ownerEntityId
	) {
		float night = Float.isFinite(nightFactor) ? Math.clamp(nightFactor, 0.0f, 1.0f) : 0.5f;
		float intensity = TACTICAL_FLASHLIGHT_INTENSITY * (0.28f + 0.72f * night);
		Sector0ShaderBridge.addSpotLight(
			wx, wy, wz,
			camX, camY, camZ,
			dirX, dirY, dirZ,
			(float) Math.toRadians(TACTICAL_FLASHLIGHT_HALF_DEG),
			TACTICAL_FLASHLIGHT_RANGE_M,
			TACTICAL_DIODE_R, TACTICAL_DIODE_G, TACTICAL_DIODE_B,
			intensity,
			ownerEntityId
		);
	}

	/**
	 * Projects a tactical weapon flashlight's 3-crossed-plane volumetric beam ({@code 4.5 m}) in camera-relative
	 * coordinates, plus a raster terrain/wall illumination pool fallback when {@code rasterPoolFallback} is true
	 * ({@code ShaderTier.OFF}).
	 */
	public static List<LightQuad> projectTacticalFlashlight(
		double wx, double wy, double wz,
		float dirX, float dirY, float dirZ,
		double camX, double camY, double camZ,
		SolidBlockQuery terrain,
		float nightFactor,
		boolean inSmoke,
		boolean rasterPoolFallback
	) {
		Vector3f fwd = new Vector3f(dirX, dirY, dirZ);
		if (!fwd.isFinite() || fwd.lengthSquared() < 1e-6f) {
			return List.of();
		}
		fwd.normalize();
		float night = Float.isFinite(nightFactor) ? Math.clamp(nightFactor, 0.0f, 1.0f) : 0.5f;
		float ox = (float) (wx - camX);
		float oy = (float) (wy - camY);
		float oz = (float) (wz - camZ);

		VoxelHit hit = terrain != null
			? raycastVoxel(wx, wy, wz, fwd.x, fwd.y, fwd.z, TACTICAL_FLASHLIGHT_RANGE_M, terrain)
			: null;
		float clearDist = hit != null ? (float) hit.dist() : TACTICAL_FLASHLIGHT_RANGE_M;
		float volLen = Math.min(TACTICAL_VOLUMETRIC_LEN_M, Math.max(0.25f, clearDist));

		List<LightQuad> out = new ArrayList<>(rasterPoolFallback ? 48 : 28);
		// Smooth 12-segment hollow volumetric frustum (replaces legacy 3 crossed star-blade planes that looked like sharp rays in 1P!).
		float coneAlpha = inSmoke ? 0.115f : (0.008f + 0.044f * night);
		if (coneAlpha > 0.004f && volLen > 0.25f) {
			Vector3f refUp = Math.abs(fwd.y) > 0.95f ? new Vector3f(0.0f, 0.0f, 1.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
			Vector3f right = fwd.cross(refUp, new Vector3f()).normalize();
			Vector3f up = right.cross(fwd, new Vector3f()).normalize();
			float rNear = 0.030f;
			float midLen = Math.min(volLen * 0.28f, 0.85f);
			float rMid = rNear + midLen * (float) Math.tan(Math.toRadians(15.5));
			float rFar = rNear + volLen * (float) Math.tan(Math.toRadians(17.5));
			int nearCol = argb(coneAlpha * 0.35f, TACTICAL_DIODE_RGB);
			int midCol = argb(coneAlpha, TACTICAL_DIODE_RGB);
			int farCol = TACTICAL_DIODE_RGB & 0x00FFFFFF; // alpha = 0
			float mx = ox + fwd.x * midLen;
			float my = oy + fwd.y * midLen;
			float mz = oz + fwd.z * midLen;
			float tx = ox + fwd.x * volLen;
			float ty = oy + fwd.y * volLen;
			float tz = oz + fwd.z * volLen;
			final int segs = 12;
			for (int i = 0; i < segs; i++) {
				double a0 = (Math.PI * 2.0 * i) / segs;
				double a1 = (Math.PI * 2.0 * (i + 1)) / segs;
				float c0 = (float) Math.cos(a0);
				float s0 = (float) Math.sin(a0);
				float c1 = (float) Math.cos(a1);
				float s1 = (float) Math.sin(a1);
				float u0x = right.x * c0 + up.x * s0;
				float u0y = right.y * c0 + up.y * s0;
				float u0z = right.z * c0 + up.z * s0;
				float u1x = right.x * c1 + up.x * s1;
				float u1y = right.y * c1 + up.y * s1;
				float u1z = right.z * c1 + up.z * s1;
				// Near-to-mid soft ramp
				out.add(new LightQuad(
					ox + u0x * rNear, oy + u0y * rNear, oz + u0z * rNear, nearCol,
					ox + u1x * rNear, oy + u1y * rNear, oz + u1z * rNear, nearCol,
					mx + u1x * rMid, my + u1y * rMid, mz + u1z * rMid, midCol,
					mx + u0x * rMid, my + u0y * rMid, mz + u0z * rMid, midCol
				));
				// Mid-to-far diffused fadeout
				out.add(new LightQuad(
					mx + u0x * rMid, my + u0y * rMid, mz + u0z * rMid, midCol,
					mx + u1x * rMid, my + u1y * rMid, mz + u1z * rMid, midCol,
					tx + u1x * rFar, ty + u1y * rFar, tz + u1z * rFar, farCol,
					tx + u0x * rFar, ty + u0y * rFar, tz + u0z * rFar, farCol
				));
			}
		}

		// Raster illumination fallback at ShaderTier.OFF so flashlights still light up dark rooms/ground!
		if (rasterPoolFallback && terrain != null) {
			float poolVis = 0.06f + 0.94f * night;
			double halfRad = Math.toRadians(TACTICAL_FLASHLIGHT_HALF_DEG);
			emitContinuousGroundSpread(
				wx, wy, wz, fwd, Math.min(clearDist, 20.0f),
				halfRad, camX, camY, camZ, terrain, poolVis * 0.85f, out
			);
			if (hit != null && clearDist < TACTICAL_FLASHLIGHT_RANGE_M) {
				float spotR = Math.clamp(0.45f + clearDist * 0.19f, 0.45f, 3.6f);
				float fade = Math.clamp(1.0f - clearDist / TACTICAL_FLASHLIGHT_RANGE_M, 0.0f, 1.0f);
				float spotAlpha = 0.28f * poolVis * fade;
				if (spotAlpha > 0.01f) {
					Vector3f refUp = Math.abs(fwd.y) > 0.95f ? new Vector3f(1.0f, 0.0f, 0.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
					Vector3f rVec = fwd.cross(refUp, new Vector3f()).normalize().mul(spotR);
					Vector3f uVec = rVec.cross(fwd, new Vector3f()).normalize().mul(spotR);
					float hx = (float) (hit.x() - fwd.x * 0.04 - camX);
					float hy = (float) (hit.y() - fwd.y * 0.04 - camY);
					float hz = (float) (hit.z() - fwd.z * 0.04 - camZ);
					int spotCol = argb(spotAlpha, TACTICAL_DIODE_RGB);
					out.add(new LightQuad(
						hx - rVec.x - uVec.x, hy - rVec.y - uVec.y, hz - rVec.z - uVec.z, spotCol,
						hx + rVec.x - uVec.x, hy + rVec.y - uVec.y, hz + rVec.z - uVec.z, spotCol,
						hx + rVec.x + uVec.x, hy + rVec.y + uVec.y, hz + rVec.z + uVec.z, spotCol,
						hx - rVec.x + uVec.x, hy - rVec.y + uVec.y, hz - rVec.z + uVec.z, spotCol
					));
					out.add(new LightQuad(
						hx - rVec.x + uVec.x, hy - rVec.y + uVec.y, hz - rVec.z + uVec.z, spotCol,
						hx + rVec.x + uVec.x, hy + rVec.y + uVec.y, hz + rVec.z + uVec.z, spotCol,
						hx + rVec.x - uVec.x, hy + rVec.y - uVec.y, hz + rVec.z - uVec.z, spotCol,
						hx - rVec.x - uVec.x, hy - rVec.y - uVec.y, hz - rVec.z - uVec.z, spotCol
					));
				}
			}
		}
		return out;
	}

	private static void emitLensCore(
		float ox, float oy, float oz,
		Vector3f forward,
		Quaternionf chassisRot,
		float night,
		List<LightQuad> out
	) {
		// Align the rectangular glowing lamp pane strictly to the hull's front face (not tilted downward
		// by beam pitch) and sized to fit cleanly inside the 2.4x1.5 u headlight glass behind brush guards.
		Vector3f hullRight = chassisRot.transform(new Vector3f(1.0f, 0.0f, 0.0f)).normalize();
		Vector3f hullUp = chassisRot.transform(new Vector3f(0.0f, 1.0f, 0.0f)).normalize();
		Vector3f hullFwd = chassisRot.transform(new Vector3f(0.0f, 0.0f, -1.0f)).normalize();
		if (hullFwd.dot(forward) < 0.0f) {
			hullFwd.negate();
		}

		float cx = ox + hullFwd.x * LENS_FWD_EPS_M;
		float cy = oy + hullFwd.y * LENS_FWD_EPS_M;
		float cz = oz + hullFwd.z * LENS_FWD_EPS_M;
		int coreCol = argb(0.58f + 0.38f * night, WARM_CORE_RGB);
		int edgeCol = argb(0.28f + 0.34f * night, WARM_BEAM_RGB);

		float[] sx = {-LENS_HALF_W_M, LENS_HALF_W_M, LENS_HALF_W_M, -LENS_HALF_W_M};
		float[] sy = {-LENS_HALF_H_M, -LENS_HALF_H_M, LENS_HALF_H_M, LENS_HALF_H_M};
		float[] px = new float[4];
		float[] py = new float[4];
		float[] pz = new float[4];
		for (int i = 0; i < 4; i++) {
			px[i] = cx + hullRight.x * sx[i] + hullUp.x * sy[i];
			py[i] = cy + hullRight.y * sx[i] + hullUp.y * sy[i];
			pz[i] = cz + hullRight.z * sx[i] + hullUp.z * sy[i];
		}
		// Inner crisp rectangular glass + subtle soft edge halo (two-sided so never culled from oblique angles).
		out.add(new LightQuad(
			px[0], py[0], pz[0], edgeCol,
			px[1], py[1], pz[1], edgeCol,
			px[2], py[2], pz[2], coreCol,
			px[3], py[3], pz[3], coreCol
		));
		out.add(new LightQuad(
			px[3], py[3], pz[3], coreCol,
			px[2], py[2], pz[2], coreCol,
			px[1], py[1], pz[1], edgeCol,
			px[0], py[0], pz[0], edgeCol
		));
	}

	private static void emitCone(
		float ox, float oy, float oz,
		Vector3f forward,
		double halfRad,
		float coneLen,
		float beamVisibility,
		List<LightQuad> out
	) {
		if (coneLen <= 0.25f || beamVisibility <= 0.005f) {
			return;
		}
		Vector3f refUp = Math.abs(forward.y) > 0.95f ? new Vector3f(0.0f, 0.0f, 1.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f right = forward.cross(refUp, new Vector3f()).normalize();
		Vector3f up = right.cross(forward, new Vector3f()).normalize();

		float tanHalf = (float) Math.tan(halfRad);
		// Multi-ring quadratic axial falloff + view-angle Fresnel edge fade eliminates hard yellow cone edges.
		emitDiffusedShell(
			ox, oy, oz, forward, right, up,
			NEAR_RADIUS_M, NEAR_RADIUS_M + coneLen * tanHalf * 0.54f,
			coneLen, 0.16f * beamVisibility, WARM_BEAM_RGB, out
		);
		emitDiffusedShell(
			ox, oy, oz, forward, right, up,
			NEAR_RADIUS_M * 0.65f, NEAR_RADIUS_M * 0.65f + coneLen * 0.64f * tanHalf * 0.28f,
			coneLen * 0.64f, 0.14f * beamVisibility, WARM_CORE_RGB, out
		);
	}

	private static void emitDiffusedShell(
		float ox, float oy, float oz,
		Vector3f forward,
		Vector3f right,
		Vector3f up,
		float rNear,
		float rFar,
		float len,
		float peakAlpha,
		int rgb,
		List<LightQuad> out
	) {
		if (peakAlpha <= 0.004f || len <= 0.25f) {
			return;
		}
		float[] ringT = {0.0f, 0.20f, 0.54f, 1.0f};
		float[] ringAlpha = {
			peakAlpha,
			peakAlpha * 0.52f,
			peakAlpha * 0.16f,
			0.0f
		};
		float[][] rx = new float[ringT.length][CONE_SIDES];
		float[][] ry = new float[ringT.length][CONE_SIDES];
		float[][] rz = new float[ringT.length][CONE_SIDES];
		float[] dirX = new float[CONE_SIDES];
		float[] dirY = new float[CONE_SIDES];
		float[] dirZ = new float[CONE_SIDES];

		for (int i = 0; i < CONE_SIDES; i++) {
			double theta = (2.0 * Math.PI * i) / CONE_SIDES;
			float c = (float) Math.cos(theta);
			float s = (float) Math.sin(theta);
			dirX[i] = right.x * c + up.x * s;
			dirY[i] = right.y * c + up.y * s;
			dirZ[i] = right.z * c + up.z * s;
			for (int k = 0; k < ringT.length; k++) {
				float d = len * ringT[k];
				float rad = rNear + (rFar - rNear) * ringT[k];
				rx[k][i] = ox + forward.x * d + dirX[i] * rad;
				ry[k][i] = oy + forward.y * d + dirY[i] * rad;
				rz[k][i] = oz + forward.z * d + dirZ[i] * rad;
			}
		}

		for (int k = 0; k < ringT.length - 1; k++) {
			float a0Base = ringAlpha[k];
			float a1Base = ringAlpha[k + 1];
			for (int i = 0; i < CONE_SIDES; i++) {
				int next = (i + 1) % CONE_SIDES;
				// Camera-space Fresnel soft edge: grazing outer silhouette facets fade smoothly to zero.
				float mx = 0.25f * (rx[k][i] + rx[k][next] + rx[k + 1][i] + rx[k + 1][next]);
				float my = 0.25f * (ry[k][i] + ry[k][next] + ry[k + 1][i] + ry[k + 1][next]);
				float mz = 0.25f * (rz[k][i] + rz[k][next] + rz[k + 1][i] + rz[k + 1][next]);
				float mLen = (float) Math.sqrt(mx * mx + my * my + mz * mz);
				float fnx = dirX[i] + dirX[next];
				float fny = dirY[i] + dirY[next];
				float fnz = dirZ[i] + dirZ[next];
				float fLen = (float) Math.sqrt(fnx * fnx + fny * fny + fnz * fnz);
				float fresnel = 0.65f;
				if (mLen > 1e-4f && fLen > 1e-4f) {
					float vx = -mx / mLen;
					float vy = -my / mLen;
					float vz = -mz / mLen;
					// Project view direction onto the plane perpendicular to the cone axis so grazing outer
					// silhouette facets always feather smoothly without extinguishing the beam from behind the tank.
					float vDotFwd = vx * forward.x + vy * forward.y + vz * forward.z;
					float px = vx - forward.x * vDotFwd;
					float py = vy - forward.y * vDotFwd;
					float pz = vz - forward.z * vDotFwd;
					float pLen = (float) Math.sqrt(px * px + py * py + pz * pz);
					if (pLen > 0.15f) {
						float ndotvPerp = Math.abs((fnx * px + fny * py + fnz * pz) / (pLen * fLen));
						float sideWeight = Math.clamp((pLen - 0.15f) / 0.35f, 0.0f, 1.0f);
						float edgeFade = (float) Math.pow(Math.clamp(ndotvPerp, 0.0f, 1.0f), 1.35);
						fresnel = 0.65f * (1.0f - sideWeight) + edgeFade * sideWeight;
					}
				}
				float a0 = a0Base * fresnel;
				float a1 = a1Base * fresnel;
				if (a0 <= 0.003f && a1 <= 0.003f) {
					continue;
				}
				int c0 = argb(a0, rgb);
				int c1 = a1 <= 0.003f ? CONE_FAR_CLEAR : argb(a1, rgb);
				out.add(new LightQuad(
					rx[k][i], ry[k][i], rz[k][i], c0,
					rx[k + 1][i], ry[k + 1][i], rz[k + 1][i], c1,
					rx[k + 1][next], ry[k + 1][next], rz[k + 1][next], c1,
					rx[k][next], ry[k][next], rz[k][next], c0
				));
				// Subtle back-side contribution so beam stays visible when viewed from ahead without doubling saturation.
				int c0Back = argb(a0 * 0.45f, rgb);
				int c1Back = a1 <= 0.003f ? CONE_FAR_CLEAR : argb(a1 * 0.45f, rgb);
				out.add(new LightQuad(
					rx[k][next], ry[k][next], rz[k][next], c0Back,
					rx[k + 1][next], ry[k + 1][next], rz[k + 1][next], c1Back,
					rx[k + 1][i], ry[k + 1][i], rz[k + 1][i], c1Back,
					rx[k][i], ry[k][i], rz[k][i], c0Back
				));
			}
		}
	}

	/**
	 * Projects a continuous, monotonically decaying terrain-hugging light fan starting right ahead of
	 * the headlight ({@code 0.9 m -> maxLen}) so slight nose lift never flickers or leaves a detached far oval.
	 */
	private static void emitContinuousGroundSpread(
		double wx, double wy, double wz,
		Vector3f worldDir,
		float maxLen,
		double halfRad,
		double camX, double camY, double camZ,
		SolidBlockQuery terrain,
		float poolVisibility,
		List<LightQuad> out
	) {
		if (poolVisibility <= 0.01f || maxLen <= 1.2f) {
			return;
		}
		float pitchFade = Math.clamp(1.0f - Math.max(0.0f, worldDir.y - 0.02f) * 2.4f, 0.0f, 1.0f);
		if (pitchFade <= 0.02f) {
			return;
		}
		float hLen = (float) Math.hypot(worldDir.x, worldDir.z);
		if (hLen < 1e-4f) {
			return;
		}
		double fx = worldDir.x / hLen;
		double fz = worldDir.z / hLen;
		// Right vector in XZ plane: cross(forward, +Y) = (-fz, 0, fx).
		double rx = -fz;
		double rz = fx;
		double tanHalf = Math.tan(Math.max(halfRad, 0.28));

		float[] distFracs = {0.06f, 0.22f, 0.48f, 0.76f, 1.0f};
		float[] axialAlpha = {0.26f, 0.22f, 0.13f, 0.05f, 0.0f};
		int rows = distFracs.length;
		float[] latFracs = {-1.0f, -0.45f, 0.0f, 0.45f, 1.0f};
		float[] latAlpha = {0.0f, 0.72f, 1.0f, 0.72f, 0.0f};
		int cols = latFracs.length;

		float[][] gx = new float[rows][cols];
		float[][] gy = new float[rows][cols];
		float[][] gz = new float[rows][cols];
		int[][] gc = new int[rows][cols];
		boolean[] rowValid = new boolean[rows];

		double probeTop = wy + 1.2;
		for (int r = 0; r < rows; r++) {
			double d = Math.max(0.85, maxLen * distFracs[r]);
			double halfW = 0.45 + d * tanHalf * 0.78;
			double cx = wx + fx * d;
			double cz = wz + fz * d;
			var centerGround = terrain.surfaceHeightBelow(cx, probeTop, cz, 5.5);
			if (centerGround.isEmpty()) {
				rowValid[r] = false;
				continue;
			}
			rowValid[r] = true;
			double baseY = centerGround.getAsDouble();
			float rowBaseA = axialAlpha[r] * poolVisibility * pitchFade;
			for (int c = 0; c < cols; c++) {
				double px = cx + rx * (halfW * latFracs[c]);
				double pz = cz + rz * (halfW * latFracs[c]);
				double py = terrain.surfaceHeightBelow(px, baseY + 1.5, pz, 3.0).orElse(baseY);
				gx[r][c] = (float) (px - camX);
				gy[r][c] = (float) (py + GROUND_EPS_M - camY);
				gz[r][c] = (float) (pz - camZ);
				float a = rowBaseA * latAlpha[c];
				gc[r][c] = a <= 0.003f ? POOL_EDGE_CLEAR : argb(a, WARM_POOL_RGB);
			}
		}

		// Strict CCW (+Y upward normal): (near-left, near-right, far-right, far-left).
		for (int r = 0; r < rows - 1; r++) {
			if (!rowValid[r] || !rowValid[r + 1]) {
				continue;
			}
			for (int c = 0; c < cols - 1; c++) {
				int c0 = gc[r][c];
				int c1 = gc[r][c + 1];
				int c2 = gc[r + 1][c + 1];
				int c3 = gc[r + 1][c];
				if (((c0 | c1 | c2 | c3) >>> 24) == 0) {
					continue;
				}
				out.add(new LightQuad(
					gx[r][c], gy[r][c], gz[r][c], c0,
					gx[r][c + 1], gy[r][c + 1], gz[r][c + 1], c1,
					gx[r + 1][c + 1], gy[r + 1][c + 1], gz[r + 1][c + 1], c2,
					gx[r + 1][c], gy[r + 1][c], gz[r + 1][c], c3
				));
			}
		}
	}

	private static int argb(float alpha01, int rgb) {
		int a = Math.clamp(Math.round(Math.clamp(alpha01, 0.0f, 1.0f) * 255.0f), 0, 255);
		return (a << 24) | (rgb & 0x00FFFFFF);
	}

	private static VoxelHit raycastVoxel(
		double ox, double oy, double oz,
		double dx, double dy, double dz,
		double maxRange,
		SolidBlockQuery terrain
	) {
		int bx = (int) Math.floor(ox);
		int by = (int) Math.floor(oy);
		int bz = (int) Math.floor(oz);

		int stepX = dx >= 0.0 ? 1 : -1;
		int stepY = dy >= 0.0 ? 1 : -1;
		int stepZ = dz >= 0.0 ? 1 : -1;

		double tDeltaX = Math.abs(dx) > 1e-9 ? 1.0 / Math.abs(dx) : Double.POSITIVE_INFINITY;
		double tDeltaY = Math.abs(dy) > 1e-9 ? 1.0 / Math.abs(dy) : Double.POSITIVE_INFINITY;
		double tDeltaZ = Math.abs(dz) > 1e-9 ? 1.0 / Math.abs(dz) : Double.POSITIVE_INFINITY;

		double tMaxX = Double.isInfinite(tDeltaX) ? Double.POSITIVE_INFINITY
			: (dx > 0.0 ? ((double) bx + 1.0 - ox) : (ox - (double) bx)) * tDeltaX;
		double tMaxY = Double.isInfinite(tDeltaY) ? Double.POSITIVE_INFINITY
			: (dy > 0.0 ? ((double) by + 1.0 - oy) : (oy - (double) by)) * tDeltaY;
		double tMaxZ = Double.isInfinite(tDeltaZ) ? Double.POSITIVE_INFINITY
			: (dz > 0.0 ? ((double) bz + 1.0 - oz) : (oz - (double) bz)) * tDeltaZ;

		double t = 0.0;
		for (int iter = 0; iter < 512 && t <= maxRange; iter++) {
			if (tMaxX <= tMaxY && tMaxX <= tMaxZ) {
				t = tMaxX;
				tMaxX += tDeltaX;
				bx += stepX;
			} else if (tMaxY <= tMaxZ) {
				t = tMaxY;
				tMaxY += tDeltaY;
				by += stepY;
			} else {
				t = tMaxZ;
				tMaxZ += tDeltaZ;
				bz += stepZ;
			}
			if (t > maxRange) {
				break;
			}
			if (t > 0.25 && terrain.isSolid(bx, by, bz)) {
				return new VoxelHit(bx, by, bz, ox + dx * t, oy + dy * t, oz + dz * t, t);
			}
		}
		return null;
	}
}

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
	private static final float LENS_CORE_RADIUS_M = 0.155f;
	private static final float LENS_FWD_EPS_M = 0.02f;
	private static final float GROUND_EPS_M = 0.025f;
	private static final int WARM_BEAM_RGB = 0xFFF5DF;
	private static final int WARM_CORE_RGB = 0xFFFAEC;
	private static final int WARM_POOL_RGB = 0xFFF3D6;
	private static final int CONE_FAR_CLEAR = 0x00FFF2D2;
	private static final int POOL_EDGE_CLEAR = 0x00FFF0CC;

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
		Objects.requireNonNull(headlights, "headlights");
		Objects.requireNonNull(hullBones, "hullBones");
		Objects.requireNonNull(chassisRot, "chassisRot");
		Objects.requireNonNull(terrain, "terrain");

		if (headlights.isEmpty()) {
			return List.of();
		}
		float night = Float.isFinite(nightFactor) ? Math.clamp(nightFactor, 0.0f, 1.0f) : 1.0f;
		float beamVisibility = 0.045f + 0.955f * (night * night * 0.45f + night * 0.55f);
		float poolVisibility = 0.07f + 0.93f * night;

		List<LightQuad> out = new ArrayList<>(headlights.size() * (CONE_SIDES * 6 + 24));
		Vector3f localOrigin = new Vector3f();
		Vector3f localDir = new Vector3f();
		Vector3f worldOffset = new Vector3f();
		Vector3f worldDir = new Vector3f();
		Vector3f downHelperDir = new Vector3f();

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

			VoxelHit hit = raycastVoxel(wx, wy, wz, worldDir.x, worldDir.y, worldDir.z, rangeM, terrain);
			if (hit == null) {
				downHelperDir.set(worldDir.x, worldDir.y - 0.16f, worldDir.z).normalize();
				hit = raycastVoxel(wx, wy, wz, downHelperDir.x, downHelperDir.y, downHelperDir.z, rangeM, terrain);
			}

			float hitDist = hit != null ? (float) hit.dist() : rangeM;
			float ox = (float) (wx - camX);
			float oy = (float) (wy - camY);
			float oz = (float) (wz - camZ);

			emitLensCore(ox, oy, oz, worldDir, night, out);
			emitCone(ox, oy, oz, worldDir, halfRad, Math.min(rangeM, Math.min(hitDist, MAX_VOLUMETRIC_LEN_M)), beamVisibility, out);
			if (hit != null) {
				emitGroundPool(hit, rangeM, halfRad, camX, camY, camZ, terrain, poolVisibility, out);
			}
		}
		return out;
	}

	private static void emitLensCore(
		float ox, float oy, float oz,
		Vector3f forward,
		float night,
		List<LightQuad> out
	) {
		Vector3f refUp = Math.abs(forward.y) > 0.95f ? new Vector3f(0.0f, 0.0f, 1.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f right = forward.cross(refUp, new Vector3f()).normalize();
		Vector3f up = right.cross(forward, new Vector3f()).normalize();

		float cx = ox + forward.x * LENS_FWD_EPS_M;
		float cy = oy + forward.y * LENS_FWD_EPS_M;
		float cz = oz + forward.z * LENS_FWD_EPS_M;
		int centerColor = argb(0.45f + 0.50f * night, WARM_CORE_RGB);
		int edgeColor = argb(0.06f + 0.24f * night, WARM_BEAM_RGB);

		float[] rx = new float[8];
		float[] ry = new float[8];
		float[] rz = new float[8];
		for (int i = 0; i < 8; i++) {
			double theta = (2.0 * Math.PI * i) / 8.0;
			float c = (float) Math.cos(theta) * LENS_CORE_RADIUS_M;
			float s = (float) Math.sin(theta) * LENS_CORE_RADIUS_M;
			rx[i] = cx + right.x * c + up.x * s;
			ry[i] = cy + right.y * c + up.y * s;
			rz[i] = cz + right.z * c + up.z * s;
		}
		for (int k = 0; k < 8; k += 2) {
			int k1 = (k + 1) & 7;
			int k2 = (k + 2) & 7;
			out.add(new LightQuad(
				cx, cy, cz, centerColor,
				rx[k], ry[k], rz[k], edgeColor,
				rx[k1], ry[k1], rz[k1], edgeColor,
				rx[k2], ry[k2], rz[k2], edgeColor
			));
			out.add(new LightQuad(
				cx, cy, cz, centerColor,
				rx[k2], ry[k2], rz[k2], edgeColor,
				rx[k1], ry[k1], rz[k1], edgeColor,
				rx[k], ry[k], rz[k], edgeColor
			));
		}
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

	private static void emitGroundPool(
		VoxelHit hit,
		float rangeM,
		double halfRad,
		double camX,
		double camY,
		double camZ,
		SolidBlockQuery terrain,
		float poolVisibility,
		List<LightQuad> out
	) {
		if (terrain.isSolid(hit.bx(), hit.by() + 1, hit.bz()) || poolVisibility <= 0.01f) {
			return;
		}
		double groundY = (double) hit.by() + 1.0;
		float falloff = Math.clamp(1.0f - (float) hit.dist() / rangeM, 0.0f, 1.0f);
		float baseAlpha = Math.clamp((0.36f * falloff * falloff + 0.14f * falloff) * poolVisibility, 0.01f, 0.48f);
		int centerColor = argb(baseAlpha, WARM_POOL_RGB);
		int midColor = argb(baseAlpha * 0.36f, WARM_POOL_RGB);

		float innerRadius = Math.clamp((float) (hit.dist() * Math.tan(halfRad) * 0.42), 0.70f, 5.2f);
		float outerRadius = Math.clamp((float) (hit.dist() * Math.tan(halfRad) * 0.88), 1.45f, 10.5f);
		float cx = (float) (hit.x() - camX);
		float cy = (float) (groundY + GROUND_EPS_M - camY);
		float cz = (float) (hit.z() - camZ);

		float[] ix = new float[8], iy = new float[8], iz = new float[8];
		float[] ox = new float[8], oy = new float[8], oz = new float[8];
		for (int i = 0; i < 8; i++) {
			double theta = (2.0 * Math.PI * i) / 8.0;
			double cos = Math.cos(theta);
			double sin = Math.sin(theta);

			double wix = hit.x() + innerRadius * cos;
			double wiz = hit.z() - innerRadius * sin;
			double igy = terrain.surfaceHeightBelow(wix, groundY + 1.5, wiz, 2.5).orElse(groundY);
			ix[i] = (float) (wix - camX);
			iy[i] = (float) (igy + GROUND_EPS_M - camY);
			iz[i] = (float) (wiz - camZ);

			double wox = hit.x() + outerRadius * cos;
			double woz = hit.z() - outerRadius * sin;
			double ogy = terrain.surfaceHeightBelow(wox, groundY + 1.5, woz, 2.5).orElse(groundY);
			ox[i] = (float) (wox - camX);
			oy[i] = (float) (ogy + GROUND_EPS_M - camY);
			oz[i] = (float) (woz - camZ);
		}

		// Inner warm pool core + outer soft-feathered apron, strict CCW (+Y upward normal).
		for (int k = 0; k < 8; k += 2) {
			int k1 = (k + 1) & 7;
			int k2 = (k + 2) & 7;
			out.add(new LightQuad(
				cx, cy, cz, centerColor,
				ix[k], iy[k], iz[k], midColor,
				ix[k1], iy[k1], iz[k1], midColor,
				ix[k2], iy[k2], iz[k2], midColor
			));
		}
		for (int i = 0; i < 8; i++) {
			int next = (i + 1) & 7;
			out.add(new LightQuad(
				ix[i], iy[i], iz[i], midColor,
				ox[i], oy[i], oz[i], POOL_EDGE_CLEAR,
				ox[next], oy[next], oz[next], POOL_EDGE_CLEAR,
				ix[next], iy[next], iz[next], midColor
			));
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

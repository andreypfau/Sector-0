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

	private static final int CONE_SIDES = 8;
	private static final float MAX_VOLUMETRIC_LEN_M = 20.0f;
	private static final float NEAR_RADIUS_M = 0.09f;
	private static final float GROUND_EPS_M = 0.025f;
	private static final int CONE_OUTER_NEAR = 0x60FFF2CF;
	private static final int CONE_INNER_NEAR = 0x30FFF2CF;
	private static final int CONE_FAR_CLEAR = 0x00FFE8B8;
	private static final int POOL_EDGE_CLEAR = 0x00FFE7B5;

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
		Objects.requireNonNull(headlights, "headlights");
		Objects.requireNonNull(hullBones, "hullBones");
		Objects.requireNonNull(chassisRot, "chassisRot");
		Objects.requireNonNull(terrain, "terrain");

		if (headlights.isEmpty()) {
			return List.of();
		}

		List<LightQuad> out = new ArrayList<>(headlights.size() * (CONE_SIDES * 2 + 4));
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

			emitCone(ox, oy, oz, worldDir, halfRad, Math.min(rangeM, Math.min(hitDist, MAX_VOLUMETRIC_LEN_M)), out);
			if (hit != null) {
				emitGroundPool(hit, rangeM, halfRad, camX, camY, camZ, terrain, out);
			}
		}
		return out;
	}

	private static void emitCone(
		float ox, float oy, float oz,
		Vector3f forward,
		double halfRad,
		float coneLen,
		List<LightQuad> out
	) {
		if (coneLen <= 0.25f) {
			return;
		}
		Vector3f refUp = Math.abs(forward.y) > 0.95f ? new Vector3f(0.0f, 0.0f, 1.0f) : new Vector3f(0.0f, 1.0f, 0.0f);
		Vector3f right = forward.cross(refUp, new Vector3f()).normalize();
		Vector3f up = right.cross(forward, new Vector3f()).normalize();

		float farRadius = NEAR_RADIUS_M + coneLen * (float) Math.tan(halfRad) * 0.50f;
		float fx = ox + forward.x * coneLen;
		float fy = oy + forward.y * coneLen;
		float fz = oz + forward.z * coneLen;

		float[] nx = new float[CONE_SIDES];
		float[] ny = new float[CONE_SIDES];
		float[] nz = new float[CONE_SIDES];
		float[] px = new float[CONE_SIDES];
		float[] py = new float[CONE_SIDES];
		float[] pz = new float[CONE_SIDES];

		for (int i = 0; i < CONE_SIDES; i++) {
			double theta = (2.0 * Math.PI * i) / CONE_SIDES;
			float c = (float) Math.cos(theta);
			float s = (float) Math.sin(theta);
			float rx = right.x * c + up.x * s;
			float ry = right.y * c + up.y * s;
			float rz = right.z * c + up.z * s;

			nx[i] = ox + rx * NEAR_RADIUS_M;
			ny[i] = oy + ry * NEAR_RADIUS_M;
			nz[i] = oz + rz * NEAR_RADIUS_M;
			px[i] = fx + rx * farRadius;
			py[i] = fy + ry * farRadius;
			pz[i] = fz + rz * farRadius;
		}

		for (int i = 0; i < CONE_SIDES; i++) {
			int next = (i + 1) % CONE_SIDES;
			// Outward CCW winding when viewed from outside.
			out.add(new LightQuad(
				nx[i], ny[i], nz[i], CONE_OUTER_NEAR,
				px[i], py[i], pz[i], CONE_FAR_CLEAR,
				px[next], py[next], pz[next], CONE_FAR_CLEAR,
				nx[next], ny[next], nz[next], CONE_OUTER_NEAR
			));
			// Inner face so beam remains visible when looking back toward the tank.
			out.add(new LightQuad(
				nx[next], ny[next], nz[next], CONE_INNER_NEAR,
				px[next], py[next], pz[next], CONE_FAR_CLEAR,
				px[i], py[i], pz[i], CONE_FAR_CLEAR,
				nx[i], ny[i], nz[i], CONE_INNER_NEAR
			));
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
		List<LightQuad> out
	) {
		if (terrain.isSolid(hit.bx(), hit.by() + 1, hit.bz())) {
			return;
		}
		double groundY = (double) hit.by() + 1.0;
		float falloff = Math.clamp(1.0f - (float) hit.dist() / rangeM, 0.0f, 1.0f);
		float alpha = Math.clamp(0.42f * falloff * falloff + 0.14f * falloff, 0.05f, 0.65f);
		int centerColor = (Math.round(alpha * 255.0f) << 24) | 0xFFF3D4;

		float poolRadius = Math.clamp((float) (hit.dist() * Math.tan(halfRad) * 0.65), 0.85f, 8.5f);
		float cx = (float) (hit.x() - camX);
		float cy = (float) (groundY + GROUND_EPS_M - camY);
		float cz = (float) (hit.z() - camZ);

		float[] rx = new float[8];
		float[] ry = new float[8];
		float[] rz = new float[8];
		for (int i = 0; i < 8; i++) {
			double theta = (2.0 * Math.PI * i) / 8.0;
			double worldRx = hit.x() + poolRadius * Math.cos(theta);
			double worldRz = hit.z() - poolRadius * Math.sin(theta);
			double rimGroundY = terrain.surfaceHeightBelow(worldRx, groundY + 1.5, worldRz, 2.5).orElse(groundY);
			rx[i] = (float) (worldRx - camX);
			ry[i] = (float) (rimGroundY + GROUND_EPS_M - camY);
			rz[i] = (float) (worldRz - camZ);
		}

		// 4 quads covering the 8-gon, CCW when viewed from +Y.
		for (int k = 0; k < 8; k += 2) {
			int k1 = (k + 1) & 7;
			int k2 = (k + 2) & 7;
			out.add(new LightQuad(
				cx, cy, cz, centerColor,
				rx[k], ry[k], rz[k], POOL_EDGE_CLEAR,
				rx[k1], ry[k1], rz[k1], POOL_EDGE_CLEAR,
				rx[k2], ry[k2], rz[k2], POOL_EDGE_CLEAR
			));
		}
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

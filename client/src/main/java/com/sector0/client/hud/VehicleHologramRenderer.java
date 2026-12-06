package com.sector0.client.hud;

import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.model.VehicleRigSolver;
import com.sector0.client.model.VehicleRigSolver.RigPose;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.ArmorPlateDef;
import com.sector0.client.model.VehicleSpec.ModuleDef;
import com.sector0.client.model.VehicleSpec.ModuleKind;
import com.sector0.client.model.VehicleSpec.TrackSideDef;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.model.VehicleSpec.WeaponRole;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.ModuleStatusEntry;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Data-driven 3D-projected War Thunder tank status hologram built from {@link VehicleSpec},
 * {@link GeoModel}, and live posed hull-local bone transforms (rotating turret, elevating barrel,
 * track damage tinting, and internal module damage states).
 */
public final class VehicleHologramRenderer {
	public static final int DEFAULT_WIDTH = 96;
	public static final int DEFAULT_HEIGHT = 88;

	// Elevated 3/4 top-down camera: hull front (-Z) points up, left track (-X) left, subtle yaw for 3D depth.
	private static final Quaternionf VIEW_ROT = new Quaternionf()
		.rotateX((float) Math.toRadians(54.0))
		.rotateY((float) Math.toRadians(14.0));
	private static final float CAMERA_DIST_M = 18.0f;
	private static final Vector3f LIGHT_DIR = new Vector3f(-0.32f, 0.54f, 0.78f).normalize();

	// Refined military slate-cyan ghost palette (never neon green when undamaged).
	private static final int HULL_FILL_ARGB = 0x387FAAC0;
	private static final int HULL_EDGE_ARGB = 0x7A7AA6BA;
	private static final int TURRET_FILL_ARGB = 0x428EBAD0;
	private static final int TURRET_EDGE_ARGB = 0xA89EC8DC;
	private static final int BARREL_FILL_ARGB = 0x78A8C8D8;
	private static final int BARREL_EDGE_ARGB = 0xD4CFE4EE;

	private static final int TRACK_UNDAMAGED_FILL = 0x526D8694;
	private static final int TRACK_UNDAMAGED_EDGE = 0x908AA6B4;

	private static final int MOD_UNDAMAGED_FILL = 0x468AA0AE;
	private static final int MOD_UNDAMAGED_CREW_FILL = 0x629AB2C0;
	private static final int MOD_UNDAMAGED_EDGE = 0x789DB4C2;

	private static final int MOD_LIGHT_FILL = 0xDCE8C840;
	private static final int MOD_LIGHT_EDGE = 0xFFF5DF70;

	private static final int MOD_HEAVY_FILL = 0xECE86A28;
	private static final int MOD_HEAVY_EDGE = 0xFFFF9650;

	private static final int MOD_DESTROYED_FILL = 0xEA301014;
	private static final int MOD_DESTROYED_EDGE = 0xFFE83838;

	private static final int[][] BOX_FACES = {
		{2, 6, 7, 3}, // +Y top
		{0, 1, 5, 4}, // -Y bottom
		{0, 2, 3, 1}, // -Z front
		{5, 7, 6, 4}, // +Z rear
		{4, 6, 2, 0}, // -X left
		{1, 3, 7, 5}  // +X right
	};

	public enum HealthTier {
		UNDAMAGED,
		LIGHT_DAMAGE,
		HEAVY_DAMAGE,
		DESTROYED
	}

	public record ProjectedQuad(
		float x0, float y0,
		float x1, float y1,
		float x2, float y2,
		float x3, float y3,
		float depth,
		int fillArgb,
		int edgeArgb,
		String groupId,
		boolean turretMounted
	) {
		public float centerX() {
			return 0.25f * (x0 + x1 + x2 + x3);
		}

		public float centerY() {
			return 0.25f * (y0 + y1 + y2 + y3);
		}
	}

	public record ProjectedHologram(
		int width,
		int height,
		List<ProjectedQuad> trackQuads,
		List<ProjectedQuad> hullQuads,
		List<ProjectedQuad> moduleQuads,
		List<ProjectedQuad> turretQuads,
		List<ProjectedQuad> barrelQuads,
		HealthTier leftTrackTier,
		HealthTier rightTrackTier
	) {
	}

	private record FitTransform(float midVx, float midVy, float scale, int width, int height) {
		float[] project(Vector3f hullPt, Vector3f viewOut) {
			VIEW_ROT.transform(hullPt, viewOut);
			float persp = CAMERA_DIST_M / Math.max(CAMERA_DIST_M - viewOut.z, 3.0f);
			float sx = width * 0.5f + (viewOut.x - midVx) * scale * persp;
			float sy = height * 0.53f - (viewOut.y - midVy) * scale * persp;
			return new float[] {
				Math.clamp(sx, 1.0f, Math.max(1.0f, width - 2.0f)),
				Math.clamp(sy, 1.0f, Math.max(1.0f, height - 2.0f))
			};
		}
	}

	private VehicleHologramRenderer() {
	}

	public static HealthTier classifyHealth(float hpRatio, boolean destroyed) {
		if (destroyed || !Float.isFinite(hpRatio) || hpRatio <= 0.0f) {
			return HealthTier.DESTROYED;
		}
		if (hpRatio > 0.85f) {
			return HealthTier.UNDAMAGED;
		}
		if (hpRatio > 0.50f) {
			return HealthTier.LIGHT_DAMAGE;
		}
		return HealthTier.HEAVY_DAMAGE;
	}

	public static int moduleFillColor(HealthTier tier, boolean isCrew) {
		return switch (tier) {
			case UNDAMAGED -> isCrew ? MOD_UNDAMAGED_CREW_FILL : MOD_UNDAMAGED_FILL;
			case LIGHT_DAMAGE -> MOD_LIGHT_FILL;
			case HEAVY_DAMAGE -> MOD_HEAVY_FILL;
			case DESTROYED -> MOD_DESTROYED_FILL;
		};
	}

	public static int moduleOutlineColor(HealthTier tier) {
		return switch (tier) {
			case UNDAMAGED -> MOD_UNDAMAGED_EDGE;
			case LIGHT_DAMAGE -> MOD_LIGHT_EDGE;
			case HEAVY_DAMAGE -> MOD_HEAVY_EDGE;
			case DESTROYED -> MOD_DESTROYED_EDGE;
		};
	}

	public static int trackFillColor(HealthTier tier) {
		return switch (tier) {
			case UNDAMAGED -> TRACK_UNDAMAGED_FILL;
			case LIGHT_DAMAGE -> MOD_LIGHT_FILL;
			case HEAVY_DAMAGE -> MOD_HEAVY_FILL;
			case DESTROYED -> MOD_DESTROYED_FILL;
		};
	}

	public static int trackOutlineColor(HealthTier tier) {
		return switch (tier) {
			case UNDAMAGED -> TRACK_UNDAMAGED_EDGE;
			case LIGHT_DAMAGE -> MOD_LIGHT_EDGE;
			case HEAVY_DAMAGE -> MOD_HEAVY_EDGE;
			case DESTROYED -> MOD_DESTROYED_EDGE;
		};
	}

	/**
	 * Pure-Java 3D projection entry point solving turret/gun bones directly from angles (ideal for unit tests).
	 */
	public static ProjectedHologram project(
		VehicleSpec spec,
		GeoModel geo,
		float turretYawRad,
		float turretPitchRad,
		List<ModuleStatusEntry> moduleHealth,
		int flags,
		int crewAliveMask,
		int width,
		int height
	) {
		Objects.requireNonNull(spec, "spec");
		Objects.requireNonNull(geo, "geo");
		boolean detached = (flags & Sector0Flags.FLAG_TURRET_DETACHED) != 0;
		RigPose pose = new RigPose(
			turretYawRad, turretPitchRad,
			0.0f, 0.0f,
			new float[0], new float[0],
			0.0f, 0.0f,
			detached
		);
		Map<String, Matrix4f> hullBones = VehicleRigSolver.solveHullLocalBones(geo, spec, pose);
		return project(spec, geo, hullBones, moduleHealth, flags, crewAliveMask, width, height);
	}

	/**
	 * Projects the live vehicle silhouette and internal damage modules from already-solved hull-local bones.
	 */
	public static ProjectedHologram project(
		VehicleSpec spec,
		GeoModel geo,
		Map<String, Matrix4f> hullBones,
		List<ModuleStatusEntry> moduleHealth,
		int flags,
		int crewAliveMask,
		int width,
		int height
	) {
		Objects.requireNonNull(spec, "spec");
		Objects.requireNonNull(geo, "geo");
		Objects.requireNonNull(hullBones, "hullBones");
		int safeW = Math.max(16, width);
		int safeH = Math.max(16, height);

		float invU = 1.0f / (Float.isFinite(spec.unitsPerMeter()) && spec.unitsPerMeter() > 0.0f ? spec.unitsPerMeter() : 16.0f);
		FitTransform fit = computeFixedFit(spec, invU, safeW, safeH);

		Map<String, ModuleStatusEntry> statusById = new HashMap<>();
		if (moduleHealth != null) {
			for (ModuleStatusEntry e : moduleHealth) {
				statusById.put(e.id(), e);
			}
		}

		HealthTier leftTrackTier = resolveModuleTier("left_track", ModuleKind.TRANSMISSION, statusById, flags, crewAliveMask);
		HealthTier rightTrackTier = resolveModuleTier("right_track", ModuleKind.TRANSMISSION, statusById, flags, crewAliveMask);

		List<ProjectedQuad> trackQuads = new ArrayList<>();
		emitTrackBox(spec.tracksLeft(), hullBones, fit, leftTrackTier, "left_track", trackQuads);
		emitTrackBox(spec.tracksRight(), hullBones, fit, rightTrackTier, "right_track", trackQuads);

		List<ProjectedQuad> hullQuads = new ArrayList<>();
		List<ProjectedQuad> turretQuads = new ArrayList<>();
		emitHullCoreBox(spec, invU, fit, hullQuads);

		int turretRootIdx = geo.boneIndex(spec.turret().yawBone());
		boolean turretDetached = (flags & Sector0Flags.FLAG_TURRET_DETACHED) != 0;

		for (ArmorPlateDef plate : spec.armorPlates()) {
			if (plate.blastDoor() || plate.id().contains("belly")) {
				continue;
			}
			boolean isTurret = isTurretBone(geo, plate.parentBone(), turretRootIdx);
			if (isTurret && turretDetached) {
				continue;
			}
			Matrix4f bone = hullBones.get(plate.parentBone());
			if (bone == null) {
				continue;
			}
			int fill = isTurret ? TURRET_FILL_ARGB : HULL_FILL_ARGB;
			int edge = isTurret ? TURRET_EDGE_ARGB : HULL_EDGE_ARGB;
			emitOrientedBox(
				bone,
				plate.center(),
				plate.halfExtents(),
				plate.rotationDeg(),
				fit,
				fill,
				edge,
				plate.id(),
				isTurret,
				isTurret ? turretQuads : hullQuads
			);
		}

		List<ProjectedQuad> moduleQuads = new ArrayList<>();
		for (ModuleDef mod : spec.modules()) {
			if ("left_track".equals(mod.id()) || "right_track".equals(mod.id())) {
				continue;
			}
			boolean isTurret = isTurretBone(geo, mod.parentBone(), turretRootIdx);
			if (isTurret && turretDetached) {
				continue;
			}
			Matrix4f bone = hullBones.get(mod.parentBone());
			if (bone == null) {
				continue;
			}
			HealthTier tier = resolveModuleTier(mod.id(), mod.kind(), statusById, flags, crewAliveMask);
			int fill = moduleFillColor(tier, mod.kind().isCrew());
			int edge = moduleOutlineColor(tier);
			emitOrientedBox(
				bone,
				mod.center(),
				mod.halfExtents(),
				mod.rotationDeg(),
				fit,
				fill,
				edge,
				mod.id(),
				isTurret,
				moduleQuads
			);
		}

		List<ProjectedQuad> barrelQuads = new ArrayList<>();
		if (!turretDetached) {
			emitCannonBarrel(spec, geo, hullBones, fit, barrelQuads);
		}

		Comparator<ProjectedQuad> backToFront = Comparator.comparingDouble(ProjectedQuad::depth);
		trackQuads.sort(backToFront);
		hullQuads.sort(backToFront);
		moduleQuads.sort(backToFront);
		turretQuads.sort(backToFront);
		barrelQuads.sort(backToFront);

		return new ProjectedHologram(
			safeW,
			safeH,
			List.copyOf(trackQuads),
			List.copyOf(hullQuads),
			List.copyOf(moduleQuads),
			List.copyOf(turretQuads),
			List.copyOf(barrelQuads),
			leftTrackTier,
			rightTrackTier
		);
	}

	/**
	 * Renders a frameless 3D-projected tank hologram into {@link GuiGraphicsExtractor} at {@code (x0, y0)}.
	 */
	public static void render(GuiGraphicsExtractor gfx, ProjectedHologram hologram, int x0, int y0) {
		if (hologram == null) {
			return;
		}
		int w = hologram.width();
		int h = hologram.height();

		// Subtle frameless radial shadow footprint so the 3D hologram stays legible over bright terrain.
		drawSoftBackdrop(gfx, x0, y0, w, h);

		drawQuads(gfx, hologram.trackQuads(), x0, y0, w, h);
		drawQuads(gfx, hologram.hullQuads(), x0, y0, w, h);

		// Draw hull modules inside the ghost hull first, then turret ghost, then turret modules & barrel on top.
		for (ProjectedQuad q : hologram.moduleQuads()) {
			if (!q.turretMounted()) {
				rasterizeQuad(gfx, q, x0, y0, w, h);
			}
		}
		drawQuads(gfx, hologram.turretQuads(), x0, y0, w, h);
		for (ProjectedQuad q : hologram.moduleQuads()) {
			if (q.turretMounted()) {
				rasterizeQuad(gfx, q, x0, y0, w, h);
			}
		}
		drawQuads(gfx, hologram.barrelQuads(), x0, y0, w, h);
	}

	private static FitTransform computeFixedFit(VehicleSpec spec, float invU, int width, int height) {
		float[] halfU = spec.mobility().hullHalfExtentsU();
		float hx = Math.max(1.2f, Math.abs(halfU[0]) * invU);
		float hy = Math.max(0.5f, Math.abs(halfU[1]) * invU);
		float hz = Math.max(2.0f, Math.abs(halfU[2]) * invU);

		// Fixed symmetric envelope including full 360-deg turret/barrel sweep so hologram never clips its backdrop.
		float barrelReach = hz + 1.2f;
		for (WeaponDef w : spec.weapons()) {
			if (w.role() == WeaponRole.MAIN_CANNON) {
				float mz = Math.abs(w.muzzlePos()[2]) * invU;
				barrelReach = Math.max(barrelReach, mz);
				break;
			}
		}

		float maxR = Math.max(hx + 0.5f, barrelReach);
		float minVx = Float.POSITIVE_INFINITY, maxVx = Float.NEGATIVE_INFINITY;
		float minVy = Float.POSITIVE_INFINITY, maxVy = Float.NEGATIVE_INFINITY;
		Vector3f tmp = new Vector3f();
		float[][] envelope = {
			{-maxR, 0.0f, -barrelReach},
			{ maxR, 0.0f, -barrelReach},
			{-maxR, 0.0f,  barrelReach * 0.82f},
			{ maxR, 0.0f,  barrelReach * 0.82f},
			{-hx,   hy * 2.0f + 1.1f, -hz},
			{ hx,   hy * 2.0f + 1.1f,  hz}
		};
		for (float[] p : envelope) {
			VIEW_ROT.transform(tmp.set(p[0], p[1], p[2]));
			float persp = CAMERA_DIST_M / Math.max(CAMERA_DIST_M - tmp.z, 3.0f);
			float px = tmp.x * persp;
			float py = tmp.y * persp;
			minVx = Math.min(minVx, px);
			maxVx = Math.max(maxVx, px);
			minVy = Math.min(minVy, py);
			maxVy = Math.max(maxVy, py);
		}
		float spanX = Math.max(maxVx - minVx, 1.0f);
		float spanY = Math.max(maxVy - minVy, 1.0f);
		float pad = 8.0f;
		float scale = Math.min((width - 2.0f * pad) / spanX, (height - 2.0f * pad) / spanY) * 0.94f;
		return new FitTransform(0.5f * (minVx + maxVx), 0.5f * (minVy + maxVy), scale, width, height);
	}

	private static void emitTrackBox(
		TrackSideDef side,
		Map<String, Matrix4f> hullBones,
		FitTransform fit,
		HealthTier tier,
		String groupId,
		List<ProjectedQuad> out
	) {
		Matrix4f bone = hullBones.get(side.rootBone());
		if (bone == null) {
			bone = hullBones.get("hull_body");
		}
		if (bone == null) {
			return;
		}
		float minX = Float.POSITIVE_INFINITY, maxX = Float.NEGATIVE_INFINITY;
		float minY = Float.POSITIVE_INFINITY, maxY = Float.NEGATIVE_INFINITY;
		float minZ = Float.POSITIVE_INFINITY, maxZ = Float.NEGATIVE_INFINITY;
		List<float[]> pts = new ArrayList<>(side.roadwheelCenters().size() + 2);
		pts.add(side.idlerCenter());
		pts.add(side.sprocketCenter());
		pts.addAll(side.roadwheelCenters());
		for (float[] p : pts) {
			minX = Math.min(minX, p[0]);
			maxX = Math.max(maxX, p[0]);
			minY = Math.min(minY, p[1]);
			maxY = Math.max(maxY, p[1]);
			minZ = Math.min(minZ, p[2]);
			maxZ = Math.max(maxZ, p[2]);
		}
		if (!Float.isFinite(minX)) {
			return;
		}
		float halfW = Math.max(2.5f, side.link().size()[0] * 0.5f);
		float rad = Math.max(3.0f, side.roadwheelRadius());
		float[] center = {0.5f * (minX + maxX), 0.5f * (minY + maxY), 0.5f * (minZ + maxZ)};
		float[] half = {0.5f * (maxX - minX) + halfW, 0.5f * (maxY - minY) + rad * 0.85f, 0.5f * (maxZ - minZ) + rad};
		emitOrientedBox(
			bone, center, half, new float[3], fit,
			trackFillColor(tier), trackOutlineColor(tier), groupId, false, out
		);
	}

	private static void emitHullCoreBox(VehicleSpec spec, float invU, FitTransform fit, List<ProjectedQuad> out) {
		float[] halfU = spec.mobility().hullHalfExtentsU();
		float hx = Math.max(0.6f, Math.abs(halfU[0]) * invU * 0.62f);
		float hy = Math.max(0.35f, Math.abs(halfU[1]) * invU * 0.72f);
		float hz = Math.max(1.2f, Math.abs(halfU[2]) * invU * 0.92f);
		emitHullMeterBox(
			new Vector3f(0.0f, hy + 0.45f, 0.1f),
			new Vector3f(hx, hy, hz),
			fit,
			HULL_FILL_ARGB,
			HULL_EDGE_ARGB,
			"hull_core",
			false,
			out
		);
	}

	private static void emitCannonBarrel(
		VehicleSpec spec,
		GeoModel geo,
		Map<String, Matrix4f> hullBones,
		FitTransform fit,
		List<ProjectedQuad> out
	) {
		for (WeaponDef w : spec.weapons()) {
			if (w.role() != WeaponRole.MAIN_CANNON) {
				continue;
			}
			Matrix4f boneMat = hullBones.get(w.parentBone());
			if (boneMat == null) {
				return;
			}
			float[] center;
			float[] half;
			GeoBone barrelGeo = geo.findBone(w.parentBone()).orElse(null);
			if (barrelGeo != null && !barrelGeo.quads().isEmpty()) {
				float minX = Float.POSITIVE_INFINITY, maxX = Float.NEGATIVE_INFINITY;
				float minY = Float.POSITIVE_INFINITY, maxY = Float.NEGATIVE_INFINITY;
				float minZ = Float.POSITIVE_INFINITY, maxZ = Float.NEGATIVE_INFINITY;
				for (BakedQuad q : barrelGeo.quads()) {
					for (BakedVertex v : q.vertices()) {
						minX = Math.min(minX, v.x());
						maxX = Math.max(maxX, v.x());
						minY = Math.min(minY, v.y());
						maxY = Math.max(maxY, v.y());
						minZ = Math.min(minZ, v.z());
						maxZ = Math.max(maxZ, v.z());
					}
				}
				center = new float[] {0.5f * (minX + maxX), 0.5f * (minY + maxY), 0.5f * (minZ + maxZ)};
				half = new float[] {
					Math.max(1.8f, 0.5f * (maxX - minX) * 0.75f),
					Math.max(1.8f, 0.5f * (maxY - minY) * 0.75f),
					Math.max(4.0f, 0.5f * (maxZ - minZ))
				};
			} else {
				float[] mp = w.muzzlePos();
				float startZ = mp[2] + 55.0f;
				center = new float[] {mp[0], mp[1], 0.5f * (mp[2] + startZ)};
				half = new float[] {2.0f, 2.0f, Math.max(4.0f, Math.abs(startZ - mp[2]) * 0.5f)};
			}
			emitOrientedBox(
				boneMat, center, half, new float[3], fit,
				BARREL_FILL_ARGB, BARREL_EDGE_ARGB, "main_barrel", true, out
			);
			return;
		}
	}

	private static void emitOrientedBox(
		Matrix4f boneMat,
		float[] center,
		float[] half,
		float[] rotDeg,
		FitTransform fit,
		int fillArgb,
		int edgeArgb,
		String groupId,
		boolean turretMounted,
		List<ProjectedQuad> out
	) {
		Quaternionf localRot = null;
		if (rotDeg != null && (rotDeg[0] != 0.0f || rotDeg[1] != 0.0f || rotDeg[2] != 0.0f)) {
			localRot = new Quaternionf().rotationZYX(
				(float) Math.toRadians(rotDeg[2]),
				(float) Math.toRadians(rotDeg[1]),
				(float) Math.toRadians(rotDeg[0])
			);
		}

		Vector3f[] hullCorners = new Vector3f[8];
		int idx = 0;
		for (int sz = -1; sz <= 1; sz += 2) {
			for (int sy = -1; sy <= 1; sy += 2) {
				for (int sx = -1; sx <= 1; sx += 2) {
					Vector3f p = new Vector3f(sx * half[0], sy * half[1], sz * half[2]);
					if (localRot != null) {
						localRot.transform(p);
					}
					p.add(center[0], center[1], center[2]);
					boneMat.transformPosition(p);
					hullCorners[idx++] = p;
				}
			}
		}
		emitVisibleFaces(hullCorners, fit, fillArgb, edgeArgb, groupId, turretMounted, out);
	}

	private static void emitHullMeterBox(
		Vector3f center,
		Vector3f half,
		FitTransform fit,
		int fillArgb,
		int edgeArgb,
		String groupId,
		boolean turretMounted,
		List<ProjectedQuad> out
	) {
		Vector3f[] hullCorners = new Vector3f[8];
		int idx = 0;
		for (int sz = -1; sz <= 1; sz += 2) {
			for (int sy = -1; sy <= 1; sy += 2) {
				for (int sx = -1; sx <= 1; sx += 2) {
					hullCorners[idx++] = new Vector3f(
						center.x + sx * half.x,
						center.y + sy * half.y,
						center.z + sz * half.z
					);
				}
			}
		}
		emitVisibleFaces(hullCorners, fit, fillArgb, edgeArgb, groupId, turretMounted, out);
	}

	private static void emitVisibleFaces(
		Vector3f[] hullCorners,
		FitTransform fit,
		int fillArgb,
		int edgeArgb,
		String groupId,
		boolean turretMounted,
		List<ProjectedQuad> out
	) {
		Vector3f[] viewPts = new Vector3f[8];
		float[][] screenPts = new float[8][];
		Vector3f boxCenter = new Vector3f();
		for (int i = 0; i < 8; i++) {
			viewPts[i] = new Vector3f();
			screenPts[i] = fit.project(hullCorners[i], viewPts[i]);
			boxCenter.add(viewPts[i]);
		}
		boxCenter.mul(0.125f);

		Vector3f e1 = new Vector3f();
		Vector3f e2 = new Vector3f();
		Vector3f normal = new Vector3f();
		Vector3f faceCenter = new Vector3f();
		Vector3f toFace = new Vector3f();

		for (int[] f : BOX_FACES) {
			Vector3f v0 = viewPts[f[0]];
			Vector3f v1 = viewPts[f[1]];
			Vector3f v2 = viewPts[f[2]];
			Vector3f v3 = viewPts[f[3]];

			v1.sub(v0, e1);
			v2.sub(v0, e2);
			e1.cross(e2, normal);
			float lenSq = normal.lengthSquared();
			if (lenSq < 1e-10f) {
				continue;
			}
			normal.mul((float) (1.0 / Math.sqrt(lenSq)));

			faceCenter.set(v0).add(v1).add(v2).add(v3).mul(0.25f);
			faceCenter.sub(boxCenter, toFace);
			// Ensure outward normal regardless of X-mirror handedness inversion.
			if (normal.dot(toFace) < 0.0f) {
				normal.negate();
			}
			if (normal.z <= 0.02f) {
				continue;
			}

			float shade = 0.62f + 0.38f * Math.max(0.0f, normal.dot(LIGHT_DIR));
			int shadedFill = shadeArgb(fillArgb, shade);
			int shadedEdge = shadeArgb(edgeArgb, 0.80f + 0.20f * shade);
			float[] s0 = screenPts[f[0]];
			float[] s1 = screenPts[f[1]];
			float[] s2 = screenPts[f[2]];
			float[] s3 = screenPts[f[3]];
			out.add(new ProjectedQuad(
				s0[0], s0[1], s1[0], s1[1], s2[0], s2[1], s3[0], s3[1],
				faceCenter.z, shadedFill, shadedEdge, groupId, turretMounted
			));
		}
	}

	private static HealthTier resolveModuleTier(
		String id,
		ModuleKind kind,
		Map<String, ModuleStatusEntry> statusById,
		int flags,
		int crewAliveMask
	) {
		if ("engine".equals(id) && (flags & Sector0Flags.FLAG_ENGINE_DISABLED) != 0) {
			return HealthTier.DESTROYED;
		}
		if ("transmission".equals(id) && (flags & Sector0Flags.FLAG_TRANSMISSION_DISABLED) != 0) {
			return HealthTier.DESTROYED;
		}
		if ("breech".equals(id) && (flags & Sector0Flags.FLAG_BREECH_DISABLED) != 0) {
			return HealthTier.DESTROYED;
		}
		if (("turret_ring".equals(id) || "turret_drive".equals(id))
			&& (flags & Sector0Flags.FLAG_TURRET_RING_DISABLED) != 0) {
			return HealthTier.DESTROYED;
		}
		if ("bustle_ammo".equals(id) && (flags & Sector0Flags.FLAG_BLOWOUT_VENTING) != 0) {
			return HealthTier.DESTROYED;
		}
		if (kind.isCrew() && crewAliveMask >= 0) {
			int bit = switch (kind) {
				case DRIVER -> Sector0Flags.CREW_DRIVER;
				case GUNNER -> Sector0Flags.CREW_GUNNER;
				case LOADER -> Sector0Flags.CREW_LOADER;
				case COMMANDER -> Sector0Flags.CREW_COMMANDER;
				default -> 0;
			};
			if (bit != 0 && (crewAliveMask & bit) == 0) {
				return HealthTier.DESTROYED;
			}
		}
		ModuleStatusEntry entry = statusById.get(id);
		if (entry == null) {
			return HealthTier.UNDAMAGED;
		}
		return classifyHealth(entry.hpRatio(), entry.destroyed());
	}

	private static boolean isTurretBone(GeoModel geo, String boneName, int turretRootIdx) {
		if (turretRootIdx < 0 || boneName == null) {
			return false;
		}
		int cur = geo.boneIndex(boneName);
		int maxDepth = geo.bones().size();
		for (int d = 0; d < maxDepth && cur >= 0; d++) {
			if (cur == turretRootIdx) {
				return true;
			}
			String parent = geo.bones().get(cur).parent();
			cur = parent == null ? -1 : geo.boneIndex(parent);
		}
		return false;
	}

	private static void drawSoftBackdrop(GuiGraphicsExtractor gfx, int x0, int y0, int w, int h) {
		// Soft elliptical shadow pad (no heavy border box) for contrast against bright snow/sand.
		float cx = w * 0.5f;
		float cy = h * 0.53f;
		float rx = w * 0.44f;
		float ry = h * 0.42f;
		int step = 2;
		for (int dy = (int) -ry; dy <= (int) ry; dy += step) {
			float ny = dy / ry;
			float rem = 1.0f - ny * ny;
			if (rem <= 0.0f) {
				continue;
			}
			float span = rx * (float) Math.sqrt(rem);
			int lx = x0 + Math.clamp(Math.round(cx - span), 0, w);
			int rxPx = x0 + Math.clamp(Math.round(cx + span), 0, w);
			int ly = y0 + Math.clamp(Math.round(cy + dy), 0, h);
			int ly1 = y0 + Math.clamp(Math.round(cy + dy + step), 0, h);
			if (rxPx > lx && ly1 > ly) {
				gfx.fill(lx, ly, rxPx, ly1, 0x26060A0E);
			}
		}
	}

	private static void drawQuads(GuiGraphicsExtractor gfx, List<ProjectedQuad> quads, int x0, int y0, int w, int h) {
		for (ProjectedQuad q : quads) {
			rasterizeQuad(gfx, q, x0, y0, w, h);
		}
	}

	private static void rasterizeQuad(GuiGraphicsExtractor gfx, ProjectedQuad q, int x0, int y0, int w, int h) {
		float[] xs = {q.x0(), q.x1(), q.x2(), q.x3()};
		float[] ys = {q.y0(), q.y1(), q.y2(), q.y3()};

		float minYf = Math.min(Math.min(ys[0], ys[1]), Math.min(ys[2], ys[3]));
		float maxYf = Math.max(Math.max(ys[0], ys[1]), Math.max(ys[2], ys[3]));
		int yStart = Math.clamp((int) Math.floor(minYf), 0, h - 1);
		int yEnd = Math.clamp((int) Math.ceil(maxYf), 0, h - 1);

		if ((q.fillArgb() >>> 24) > 0) {
			for (int y = yStart; y <= yEnd; y++) {
				float scanY = y + 0.5f;
				float minX = Float.POSITIVE_INFINITY;
				float maxX = Float.NEGATIVE_INFINITY;
				for (int i = 0; i < 4; i++) {
					int j = (i + 1) & 3;
					float ay = ys[i];
					float by = ys[j];
					if ((ay <= scanY && by > scanY) || (by <= scanY && ay > scanY)) {
						float t = (scanY - ay) / (by - ay);
						float ix = xs[i] + t * (xs[j] - xs[i]);
						minX = Math.min(minX, ix);
						maxX = Math.max(maxX, ix);
					}
				}
				if (minX <= maxX) {
					int lx = Math.clamp(Math.round(minX), 0, w - 1);
					int rx = Math.clamp(Math.round(maxX), 0, w - 1);
					if (rx >= lx) {
						gfx.fill(x0 + lx, y0 + y, x0 + rx + 1, y0 + y + 1, q.fillArgb());
					}
				}
			}
		}

		if ((q.edgeArgb() >>> 24) > 0) {
			for (int i = 0; i < 4; i++) {
				int j = (i + 1) & 3;
				drawClippedLine(gfx, x0, y0, w, h, xs[i], ys[i], xs[j], ys[j], q.edgeArgb());
			}
		}
	}

	private static void drawClippedLine(
		GuiGraphicsExtractor gfx,
		int x0, int y0, int w, int h,
		float fx0, float fy0, float fx1, float fy1,
		int argb
	) {
		int ax = Math.clamp(Math.round(fx0), 0, w - 1);
		int ay = Math.clamp(Math.round(fy0), 0, h - 1);
		int bx = Math.clamp(Math.round(fx1), 0, w - 1);
		int by = Math.clamp(Math.round(fy1), 0, h - 1);

		int dx = Math.abs(bx - ax);
		int dy = Math.abs(by - ay);
		int sx = ax < bx ? 1 : -1;
		int sy = ay < by ? 1 : -1;
		int err = dx - dy;

		while (true) {
			gfx.fill(x0 + ax, y0 + ay, x0 + ax + 1, y0 + ay + 1, argb);
			if (ax == bx && ay == by) {
				break;
			}
			int e2 = 2 * err;
			if (e2 > -dy) {
				err -= dy;
				ax += sx;
			}
			if (e2 < dx) {
				err += dx;
				ay += sy;
			}
		}
	}

	private static int shadeArgb(int argb, float factor) {
		int a = (argb >>> 24) & 0xFF;
		int r = Math.clamp(Math.round(((argb >>> 16) & 0xFF) * factor), 0, 255);
		int g = Math.clamp(Math.round(((argb >>> 8) & 0xFF) * factor), 0, 255);
		int b = Math.clamp(Math.round((argb & 0xFF) * factor), 0, 255);
		return (a << 24) | (r << 16) | (g << 8) | b;
	}
}

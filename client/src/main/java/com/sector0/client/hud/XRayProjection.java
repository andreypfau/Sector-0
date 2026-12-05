package com.sector0.client.hud;

import com.sector0.client.model.GeoModel;
import com.sector0.client.model.VehicleRigSolver;
import com.sector0.client.model.VehicleRigSolver.RigPose;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.ArmorPlateDef;
import com.sector0.client.model.VehicleSpec.ModuleDef;
import com.sector0.client.model.VehicleSpec.ModuleKind;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.model.VehicleSpec.WeaponRole;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.ModuleDamageDelta;
import com.sector0.client.protocol.Sector0Messages.ModuleStatusEntry;
import com.sector0.client.protocol.Sector0Messages.SpallRay;
import com.sector0.client.protocol.Sector0Messages.XRayHit;
import com.sector0.client.state.ClientWorldState;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Pure-Java 3D-to-2D orthographic hitcam projector mapping hull-local {@link XRayHit} telemetry,
 * {@link VehicleSpec} internal modules, and posed turret wireframe into a {@code 140x100} HUD box.
 */
public final class XRayProjection {
	public static final int DEFAULT_WIDTH = 140;
	public static final int DEFAULT_HEIGHT = 100;
	public static final float DISPLAY_DURATION_S = ClientWorldState.XRAY_DISPLAY_DURATION_S;
	private static final float FADE_START_S = 4.5f;
	private static final float BOX_PADDING_PX = 6.0f;

	// Isometric side-quarter view (35 deg yaw, 20 deg pitch) matching War Thunder X-ray hitcam.
	private static final Quaternionf VIEW_ROT = new Quaternionf()
		.rotateX((float) Math.toRadians(20.0))
		.rotateY((float) Math.toRadians(-35.0));

	private static final int[][] BOX_EDGES = {
		{0, 1}, {1, 3}, {3, 2}, {2, 0},
		{4, 5}, {5, 7}, {7, 6}, {6, 4},
		{0, 4}, {1, 5}, {2, 6}, {3, 7}
	};

	public enum DamageTier {
		HEALTHY,
		LIGHT_DAMAGE,
		HEAVY_DAMAGE,
		DESTROYED
	}

	public record ProjectedSegment(float x0, float y0, float x1, float y1) {
	}

	public record ProjectedModule(
		String id,
		ModuleKind kind,
		float centerX,
		float centerY,
		float halfW,
		float halfH,
		float hpRatio,
		boolean destroyed,
		boolean damagedByHit,
		DamageTier tier,
		int colorArgb
	) {
	}

	public record ProjectedXRay(
		int width,
		int height,
		float alpha,
		List<ProjectedSegment> hullOutline,
		List<ProjectedSegment> turretOutline,
		List<ProjectedModule> modules,
		float[] entryPoint,
		List<float[]> pathPoints,
		List<ProjectedSegment> spallRays,
		String shellId,
		ImpactKind impactKind,
		float effectiveArmorMm,
		float penetrationMm,
		boolean targetKnockedOut
	) {
	}

	private record Segment3D(Vector3f a, Vector3f b) {
	}

	private record ModuleRecord(
		ModuleDef def,
		Vector3f centerHull,
		Vector3f halfHull,
		float hpRatio,
		boolean destroyed,
		boolean damagedByHit
	) {
	}

	private XRayProjection() {
	}

	public static boolean isExpired(float ageSeconds) {
		return !Float.isFinite(ageSeconds) || ageSeconds < 0.0f || ageSeconds >= DISPLAY_DURATION_S;
	}

	public static float fadeAlpha(float ageSeconds) {
		if (isExpired(ageSeconds)) {
			return 0.0f;
		}
		if (ageSeconds <= FADE_START_S) {
			return 1.0f;
		}
		return Math.clamp(1.0f - (ageSeconds - FADE_START_S) / (DISPLAY_DURATION_S - FADE_START_S), 0.0f, 1.0f);
	}

	public static DamageTier classifyDamage(float hpRatio, boolean destroyed) {
		if (destroyed || !Float.isFinite(hpRatio) || hpRatio <= 0.0f) {
			return DamageTier.DESTROYED;
		}
		if (hpRatio > 0.7f) {
			return DamageTier.HEALTHY;
		}
		if (hpRatio > 0.35f) {
			return DamageTier.LIGHT_DAMAGE;
		}
		return DamageTier.HEAVY_DAMAGE;
	}

	public static int colorForTier(DamageTier tier) {
		return switch (tier) {
			case HEALTHY -> 0xFF45D15B;
			case LIGHT_DAMAGE -> 0xFFE6C83A;
			case HEAVY_DAMAGE -> 0xFFF07B22;
			case DESTROYED -> 0xFFB82222;
		};
	}

	public static int moduleColorArgb(float hpRatio, boolean destroyed) {
		return colorForTier(classifyDamage(hpRatio, destroyed));
	}

	public static Optional<ProjectedXRay> project(
		XRayHit hit,
		VehicleSpec spec,
		GeoModel geo,
		int width,
		int height,
		float ageSeconds
	) {
		return project(hit, spec, geo, List.of(), width, height, ageSeconds);
	}

	public static Optional<ProjectedXRay> project(
		XRayHit hit,
		VehicleSpec spec,
		GeoModel geo,
		List<ModuleStatusEntry> vehicleModuleHealth,
		int width,
		int height,
		float ageSeconds
	) {
		Objects.requireNonNull(hit, "hit");
		Objects.requireNonNull(spec, "spec");
		Objects.requireNonNull(geo, "geo");
		if (width <= 0 || height <= 0 || isExpired(ageSeconds)) {
			return Optional.empty();
		}

		float alpha = fadeAlpha(ageSeconds);
		float u = Float.isFinite(spec.unitsPerMeter()) && spec.unitsPerMeter() > 0.0f
			? spec.unitsPerMeter()
			: 16.0f;
		float invU = 1.0f / u;

		RigPose targetPose = new RigPose(
			hit.targetTurretYawRad(),
			hit.targetTurretPitchRad(),
			0.0f, 0.0f,
			new float[0], new float[0],
			0.0f, 0.0f,
			false
		);
		Map<String, Matrix4f> bones = VehicleRigSolver.solveHullLocalBones(geo, spec, targetPose);

		// Collect 3D hull-local wireframe segments & modules to compute uniform viewport fit.
		List<Vector3f> viewSamples = new ArrayList<>();
		List<Segment3D> hullSegs3d = buildHullSegments(spec, invU);
		List<Segment3D> turretSegs3d = buildTurretSegments(spec, bones, invU);
		for (Segment3D s : hullSegs3d) {
			collectViewSample(s.a(), viewSamples);
			collectViewSample(s.b(), viewSamples);
		}
		for (Segment3D s : turretSegs3d) {
			collectViewSample(s.a(), viewSamples);
			collectViewSample(s.b(), viewSamples);
		}

		Map<String, ModuleDamageDelta> deltasById = new HashMap<>();
		for (ModuleDamageDelta delta : hit.moduleDeltas()) {
			deltasById.put(delta.id(), delta);
		}
		Map<String, ModuleStatusEntry> statusById = new HashMap<>();
		if (vehicleModuleHealth != null) {
			for (ModuleStatusEntry entry : vehicleModuleHealth) {
				statusById.put(entry.id(), entry);
			}
		}

		List<ModuleRecord> modRecords = new ArrayList<>(spec.modules().size());
		for (ModuleDef mod : spec.modules()) {
			Matrix4f boneMat = bones.get(mod.parentBone());
			if (boneMat == null) {
				continue;
			}
			Vector3f center = boneMat.transformPosition(new Vector3f(mod.center()));
			Vector3f half = new Vector3f(
				Math.abs(mod.halfExtents()[0]) * invU,
				Math.abs(mod.halfExtents()[1]) * invU,
				Math.abs(mod.halfExtents()[2]) * invU
			);
			collectViewSample(center, viewSamples);
			collectViewSample(new Vector3f(center.x - half.x, center.y - half.y, center.z - half.z), viewSamples);
			collectViewSample(new Vector3f(center.x + half.x, center.y + half.y, center.z + half.z), viewSamples);

			ModuleDamageDelta delta = deltasById.get(mod.id());
			ModuleStatusEntry status = statusById.get(mod.id());
			float hpRatio;
			boolean destroyed;
			boolean damagedByHit = delta != null;
			if (delta != null) {
				float maxHp = delta.maxHp() > 1e-4f ? delta.maxHp() : Math.max(mod.hp(), 1.0f);
				hpRatio = Math.clamp(delta.newHp() / maxHp, 0.0f, 1.0f);
				destroyed = delta.destroyed() || hpRatio <= 0.0f;
			} else if (status != null) {
				hpRatio = Math.clamp(status.hpRatio(), 0.0f, 1.0f);
				destroyed = status.destroyed() || hpRatio <= 0.0f;
			} else {
				hpRatio = 1.0f;
				destroyed = false;
			}
			modRecords.add(new ModuleRecord(mod, center, half, hpRatio, destroyed, damagedByHit));
		}

		Vector3f entry3d = safeVec3(hit.entryPoint());
		collectViewSample(entry3d, viewSamples);
		List<Vector3f> path3d = new ArrayList<>(hit.pathPoints().size());
		for (float[] pt : hit.pathPoints()) {
			Vector3f v = safeVec3(pt);
			path3d.add(v);
			collectViewSample(v, viewSamples);
		}
		List<Segment3D> spall3d = new ArrayList<>(hit.spallRays().size());
		for (SpallRay ray : hit.spallRays()) {
			Vector3f o = safeVec3(ray.origin());
			Vector3f e = safeVec3(ray.end());
			spall3d.add(new Segment3D(o, e));
			collectViewSample(o, viewSamples);
			collectViewSample(e, viewSamples);
		}

		float minVx = Float.POSITIVE_INFINITY, maxVx = Float.NEGATIVE_INFINITY;
		float minVy = Float.POSITIVE_INFINITY, maxVy = Float.NEGATIVE_INFINITY;
		for (Vector3f vs : viewSamples) {
			minVx = Math.min(minVx, vs.x);
			maxVx = Math.max(maxVx, vs.x);
			minVy = Math.min(minVy, vs.y);
			maxVy = Math.max(maxVy, vs.y);
		}
		if (!Float.isFinite(minVx)) {
			minVx = -2.0f;
			maxVx = 2.0f;
			minVy = -1.5f;
			maxVy = 1.5f;
		}
		float spanVx = Math.max(maxVx - minVx, 0.5f);
		float spanVy = Math.max(maxVy - minVy, 0.5f);
		float pad = Math.min(BOX_PADDING_PX, Math.min(width, height) * 0.2f);
		float innerW = Math.max(1.0f, width - 2.0f * pad);
		float innerH = Math.max(1.0f, height - 2.0f * pad);
		float scale = Math.min(innerW / spanVx, innerH / spanVy);
		float midVx = 0.5f * (minVx + maxVx);
		float midVy = 0.5f * (minVy + maxVy);

		List<ProjectedSegment> hullOutline = projectSegments(hullSegs3d, midVx, midVy, scale, width, height);
		List<ProjectedSegment> turretOutline = projectSegments(turretSegs3d, midVx, midVy, scale, width, height);

		List<ProjectedModule> modules = new ArrayList<>(modRecords.size());
		for (ModuleRecord rec : modRecords) {
			float[] c = projectPoint(rec.centerHull(), midVx, midVy, scale, width, height);
			float[] corner = projectPoint(
				new Vector3f(rec.centerHull()).add(rec.halfHull()),
				midVx, midVy, scale, width, height
			);
			float maxExt = Math.max(Math.abs(rec.halfHull().x), Math.max(Math.abs(rec.halfHull().y), Math.abs(rec.halfHull().z))) * scale;
			float hw = Math.clamp(Math.max(Math.abs(corner[0] - c[0]), maxExt * 0.65f), 2.5f, width * 0.25f);
			float hh = Math.clamp(Math.max(Math.abs(corner[1] - c[1]), maxExt * 0.55f), 2.5f, height * 0.25f);
			float cx = Math.clamp(c[0], hw, Math.max(hw, width - hw));
			float cy = Math.clamp(c[1], hh, Math.max(hh, height - hh));
			DamageTier tier = classifyDamage(rec.hpRatio(), rec.destroyed());
			modules.add(new ProjectedModule(
				rec.def().id(),
				rec.def().kind(),
				cx, cy, hw, hh,
				rec.hpRatio(),
				rec.destroyed(),
				rec.damagedByHit(),
				tier,
				colorForTier(tier)
			));
		}

		float[] entry2d = projectPoint(entry3d, midVx, midVy, scale, width, height);
		List<float[]> path2d = new ArrayList<>(path3d.size());
		for (Vector3f pt : path3d) {
			path2d.add(projectPoint(pt, midVx, midVy, scale, width, height));
		}
		List<ProjectedSegment> spall2d = projectSegments(spall3d, midVx, midVy, scale, width, height);

		return Optional.of(new ProjectedXRay(
			width,
			height,
			alpha,
			hullOutline,
			turretOutline,
			List.copyOf(modules),
			entry2d,
			List.copyOf(path2d),
			spall2d,
			hit.shellId(),
			hit.impactKind(),
			hit.effectiveArmorMm(),
			hit.penetrationMm(),
			hit.targetKnockedOut()
		));
	}

	private static List<Segment3D> buildHullSegments(VehicleSpec spec, float invU) {
		float[] halfU = spec.mobility().hullHalfExtentsU();
		float hx = Math.max(0.5f, Math.abs(halfU[0]) * invU);
		float hy = Math.max(0.3f, Math.abs(halfU[1]) * invU);
		float hz = Math.max(1.0f, Math.abs(halfU[2]) * invU);
		return boxSegments(new Matrix4f(), new Vector3f(0.0f, hy + 0.35f, 0.0f), new Vector3f(hx, hy, hz));
	}

	private static List<Segment3D> buildTurretSegments(
		VehicleSpec spec,
		Map<String, Matrix4f> bones,
		float invU
	) {
		List<Segment3D> out = new ArrayList<>();
		Matrix4f yawBone = bones.get(spec.turret().yawBone());
		if (yawBone == null) {
			return out;
		}

		// Compute turret AABB from turret-mounted armor plates projected into hull-local space, or fallback box.
		float minX = Float.POSITIVE_INFINITY, minY = Float.POSITIVE_INFINITY, minZ = Float.POSITIVE_INFINITY;
		float maxX = Float.NEGATIVE_INFINITY, maxY = Float.NEGATIVE_INFINITY, maxZ = Float.NEGATIVE_INFINITY;
		Matrix4f invYaw = new Matrix4f(yawBone).invert();
		boolean foundPlate = false;
		for (ArmorPlateDef p : spec.armorPlates()) {
			if (!p.id().startsWith("turret_") && !p.id().startsWith("bustle_")) {
				continue;
			}
			Matrix4f plateBone = bones.get(p.parentBone());
			if (plateBone == null) {
				continue;
			}
			foundPlate = true;
			float[] c = p.center();
			float[] h = p.halfExtents();
			for (int sx = -1; sx <= 1; sx += 2) {
				for (int sy = -1; sy <= 1; sy += 2) {
					for (int sz = -1; sz <= 1; sz += 2) {
						Vector3f pt = plateBone.transformPosition(
							new Vector3f(c[0] + sx * h[0], c[1] + sy * h[1], c[2] + sz * h[2])
						);
						invYaw.transformPosition(pt);
						minX = Math.min(minX, pt.x);
						minY = Math.min(minY, pt.y);
						minZ = Math.min(minZ, pt.z);
						maxX = Math.max(maxX, pt.x);
						maxY = Math.max(maxY, pt.y);
						maxZ = Math.max(maxZ, pt.z);
					}
				}
			}
		}

		if (foundPlate) {
			// Re-express turret box in hull-local space via yawBone.
			Vector3f[] corners = new Vector3f[8];
			int idx = 0;
			for (int ix = 0; ix < 2; ix++) {
				for (int iy = 0; iy < 2; iy++) {
					for (int iz = 0; iz < 2; iz++) {
						Vector3f local = new Vector3f(
							ix == 0 ? minX : maxX,
							iy == 0 ? minY : maxY,
							iz == 0 ? minZ : maxZ
						);
						corners[idx++] = yawBone.transformPosition(local);
					}
				}
			}
			for (int[] edge : BOX_EDGES) {
				out.add(new Segment3D(new Vector3f(corners[edge[0]]), new Vector3f(corners[edge[1]])));
			}
		}

		// Add main cannon barrel line segment.
		for (WeaponDef w : spec.weapons()) {
			if (w.role() == WeaponRole.MAIN_CANNON) {
				Matrix4f barrelBone = bones.get(w.parentBone());
				if (barrelBone != null) {
					Vector3f muzzle = barrelBone.transformPosition(new Vector3f(w.muzzlePos()));
					Vector3f breech = barrelBone.transformPosition(new Vector3f(0.0f, w.muzzlePos()[1], -15.0f));
					out.add(new Segment3D(breech, muzzle));
				}
				break;
			}
		}
		return out;
	}

	private static List<Segment3D> boxSegments(Matrix4f mat, Vector3f center, Vector3f half) {
		Vector3f[] corners = new Vector3f[8];
		int idx = 0;
		for (int ix = -1; ix <= 1; ix += 2) {
			for (int iy = -1; iy <= 1; iy += 2) {
				for (int iz = -1; iz <= 1; iz += 2) {
					corners[idx++] = mat.transformPosition(
						new Vector3f(center.x + ix * half.x, center.y + iy * half.y, center.z + iz * half.z)
					);
				}
			}
		}
		List<Segment3D> segs = new ArrayList<>(BOX_EDGES.length);
		for (int[] e : BOX_EDGES) {
			segs.add(new Segment3D(new Vector3f(corners[e[0]]), new Vector3f(corners[e[1]])));
		}
		return segs;
	}

	private static List<ProjectedSegment> projectSegments(
		List<Segment3D> segs,
		float midVx,
		float midVy,
		float scale,
		int width,
		int height
	) {
		List<ProjectedSegment> out = new ArrayList<>(segs.size());
		for (Segment3D seg : segs) {
			float[] a = projectPoint(seg.a(), midVx, midVy, scale, width, height);
			float[] b = projectPoint(seg.b(), midVx, midVy, scale, width, height);
			out.add(new ProjectedSegment(a[0], a[1], b[0], b[1]));
		}
		return List.copyOf(out);
	}

	private static void collectViewSample(Vector3f hullPt, List<Vector3f> out) {
		out.add(VIEW_ROT.transform(hullPt, new Vector3f()));
	}

	private static float[] projectPoint(
		Vector3f hullPt,
		float midVx,
		float midVy,
		float scale,
		int width,
		int height
	) {
		Vector3f view = VIEW_ROT.transform(hullPt, new Vector3f());
		float sx = Math.clamp(width * 0.5f + (view.x - midVx) * scale, 1.0f, Math.max(1.0f, width - 1.0f));
		float sy = Math.clamp(height * 0.5f - (view.y - midVy) * scale, 1.0f, Math.max(1.0f, height - 1.0f));
		return new float[] {sx, sy};
	}

	private static Vector3f safeVec3(float[] raw) {
		if (raw == null || raw.length != 3) {
			return new Vector3f();
		}
		return new Vector3f(
			Float.isFinite(raw[0]) ? raw[0] : 0.0f,
			Float.isFinite(raw[1]) ? raw[1] : 0.0f,
			Float.isFinite(raw[2]) ? raw[2] : 0.0f
		);
	}
}

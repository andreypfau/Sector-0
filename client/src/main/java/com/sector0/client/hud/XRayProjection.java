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
import java.util.ArrayList;
import java.util.Comparator;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Pure-Java animated 3D-to-2D X-ray hitcam projector orienting the camera toward the struck side
 * orthogonal to the shell trajectory and driving War Thunder's 4.0 s penetration timeline:
 * incoming shell + flash (0..0.22 s), expanding spall cone (0.22..0.60 s), sequential module
 * damage reveal (0.30..0.85 s), steady summary (0.85..3.40 s), and smooth fade-out (3.40..4.00 s).
 */
public final class XRayProjection {
	public static final int DEFAULT_WIDTH = 140;
	public static final int DEFAULT_HEIGHT = 100;
	public static final float DISPLAY_DURATION_S = 4.0f;

	private static final float SHELL_END_S = 0.22f;
	private static final float SPALL_START_S = 0.22f;
	private static final float SPALL_END_S = 0.60f;
	private static final float MODULE_REVEAL_START_S = 0.30f;
	private static final float MODULE_REVEAL_END_S = 0.85f;
	private static final float FADE_START_S = 3.40f;
	private static final float BOX_PADDING_PX = 6.0f;
	private static final float INCOMING_STREAK_LEN_M = 1.85f;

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
		int colorArgb,
		float revealAlpha
	) {
	}

	public record ProjectedXRay(
		int width,
		int height,
		float alpha,
		float viewYawRad,
		float shellProgress,
		float entryFlashAlpha,
		float spallProgress,
		float moduleRevealProgress,
		List<ProjectedSegment> hullOutline,
		List<ProjectedSegment> turretOutline,
		List<ProjectedModule> modules,
		float[] incomingStart,
		float[] entryPoint,
		List<float[]> pathPoints,
		List<ProjectedSegment> spallRays,
		String shellId,
		ImpactKind impactKind,
		String verdictLabel,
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
		boolean damagedByHit,
		float distFromEntry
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

	public static float shellProgress(float ageSeconds) {
		if (!Float.isFinite(ageSeconds) || ageSeconds <= 0.0f) {
			return 0.0f;
		}
		return Math.clamp(ageSeconds / SHELL_END_S, 0.0f, 1.0f);
	}

	public static float entryFlashAlpha(float ageSeconds) {
		if (!Float.isFinite(ageSeconds) || ageSeconds < 0.10f || ageSeconds > 0.42f) {
			return 0.0f;
		}
		if (ageSeconds < 0.19f) {
			return Math.clamp((ageSeconds - 0.10f) / 0.09f, 0.0f, 1.0f);
		}
		if (ageSeconds <= 0.24f) {
			return 1.0f;
		}
		return Math.clamp(1.0f - (ageSeconds - 0.24f) / 0.18f, 0.0f, 1.0f);
	}

	public static float spallProgress(float ageSeconds) {
		if (!Float.isFinite(ageSeconds) || ageSeconds <= SPALL_START_S) {
			return 0.0f;
		}
		return Math.clamp((ageSeconds - SPALL_START_S) / (SPALL_END_S - SPALL_START_S), 0.0f, 1.0f);
	}

	public static float moduleRevealProgress(float ageSeconds) {
		if (!Float.isFinite(ageSeconds) || ageSeconds <= MODULE_REVEAL_START_S) {
			return 0.0f;
		}
		return Math.clamp((ageSeconds - MODULE_REVEAL_START_S) / (MODULE_REVEAL_END_S - MODULE_REVEAL_START_S), 0.0f, 1.0f);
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
			case HEALTHY -> 0xFF568E7A;
			case LIGHT_DAMAGE -> 0xFFE8C840;
			case HEAVY_DAMAGE -> 0xFFF07428;
			case DESTROYED -> 0xFFC82428;
		};
	}

	public static int moduleColorArgb(float hpRatio, boolean destroyed) {
		return colorForTier(classifyDamage(hpRatio, destroyed));
	}

	/**
	 * Resolves a concise War Thunder hit verdict label prioritizing ammo rack / crew knockout outcomes.
	 */
	public static String verdictLabel(XRayHit hit, VehicleSpec spec) {
		Objects.requireNonNull(hit, "hit");
		if (hit.impactKind() == ImpactKind.TURRET_TOSS) {
			return "AMMO RACK";
		}
		if (hit.impactKind() == ImpactKind.BLOWOUT) {
			return "BLOWOUT";
		}
		boolean ammoDestroyed = false;
		boolean crewDestroyed = false;
		for (ModuleDamageDelta d : hit.moduleDeltas()) {
			if (!d.destroyed() && d.newHp() > 0.0f) {
				continue;
			}
			ModuleKind kind = spec != null
				? spec.findModule(d.id()).map(ModuleDef::kind).orElse(null)
				: null;
			if (kind == ModuleKind.AMMO_RACK || d.id().contains("ammo")) {
				ammoDestroyed = true;
			} else if ((kind != null && kind.isCrew())
				|| "driver".equals(d.id()) || "gunner".equals(d.id())
				|| "loader".equals(d.id()) || "commander".equals(d.id())) {
				crewDestroyed = true;
			}
		}
		if (ammoDestroyed) {
			return "AMMO RACK";
		}
		if (hit.targetKnockedOut()) {
			return crewDestroyed ? "CREW KO" : "TARGET DESTROYED";
		}
		if (crewDestroyed) {
			return "CREW KO";
		}
		return switch (hit.impactKind()) {
			case PENETRATION -> "PENETRATION";
			case RICOCHET -> "RICOCHET";
			case NON_PENETRATION -> "NON-PEN";
			case BLOWOUT -> "BLOWOUT";
			case TURRET_TOSS -> "AMMO RACK";
			case TERRAIN_BLAST -> "BLAST";
		};
	}

	/**
	 * Computes camera yaw (radians) looking from the struck side nearly orthogonal to the impact trajectory.
	 */
	public static float computeStruckSideViewYawRad(XRayHit hit) {
		Objects.requireNonNull(hit, "hit");
		Vector3f entry = safeVec3(hit.entryPoint());
		Vector3f dir = estimateImpactDirection(hit, entry);

		float tx = dir.x;
		float tz = dir.z;
		float hLen = (float) Math.hypot(tx, tz);
		if (hLen < 1e-4f) {
			// Vertical hit: fall back to viewing from the struck quadrant of entry.
			tx = -entry.x;
			tz = -entry.z;
			hLen = (float) Math.hypot(tx, tz);
			if (hLen < 1e-4f) {
				tx = 0.0f;
				tz = 1.0f;
				hLen = 1.0f;
			}
		}
		tx /= hLen;
		tz /= hLen;

		// Incoming vector points back toward the striker (struck side); perpendicular shows full path length.
		float inX = -tx;
		float inZ = -tz;
		float pLeftX = -tz;
		float pLeftZ = tx;
		float pRightX = tz;
		float pRightZ = -tx;

		float dotLeft = entry.x * pLeftX + entry.z * pLeftZ;
		float px;
		float pz;
		if (Math.abs(dotLeft) > 0.08f) {
			px = dotLeft >= 0.0f ? pLeftX : pRightX;
			pz = dotLeft >= 0.0f ? pLeftZ : pRightZ;
		} else {
			// Centerline front/rear hit: bias toward front-quarter / right-quarter for stable 3/4 view.
			px = pRightX;
			pz = pRightZ;
		}

		float camX = 0.80f * px + 0.60f * inX;
		float camZ = 0.80f * pz + 0.60f * inZ;
		return (float) Math.atan2(camX, camZ);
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
		float shellProg = shellProgress(ageSeconds);
		float flashAlpha = entryFlashAlpha(ageSeconds);
		float spallProg = spallProgress(ageSeconds);
		float modRevealProg = moduleRevealProgress(ageSeconds);

		float viewYawRad = computeStruckSideViewYawRad(hit);
		Quaternionf viewRot = new Quaternionf()
			.rotateX((float) Math.toRadians(20.0))
			.rotateY(-viewYawRad);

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
		List<Segment3D> hullSegs3d = buildHullSegments(spec, bones, invU);
		List<Segment3D> turretSegs3d = buildTurretSegments(spec, bones, invU);
		for (Segment3D s : hullSegs3d) {
			collectViewSample(viewRot, s.a(), viewSamples);
			collectViewSample(viewRot, s.b(), viewSamples);
		}
		for (Segment3D s : turretSegs3d) {
			collectViewSample(viewRot, s.a(), viewSamples);
			collectViewSample(viewRot, s.b(), viewSamples);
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

		Vector3f entry3d = safeVec3(hit.entryPoint());
		Vector3f impactDir = estimateImpactDirection(hit, entry3d);
		Vector3f incomingStart3d = new Vector3f(entry3d).sub(
			impactDir.x * INCOMING_STREAK_LEN_M,
			impactDir.y * INCOMING_STREAK_LEN_M,
			impactDir.z * INCOMING_STREAK_LEN_M
		);

		List<ModuleRecord> modRecords = new ArrayList<>(spec.modules().size());
		for (ModuleDef mod : spec.modules()) {
			if ("left_track".equals(mod.id()) || "right_track".equals(mod.id())) {
				continue;
			}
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
			collectViewSample(viewRot, center, viewSamples);
			collectViewSample(viewRot, new Vector3f(center.x - half.x, center.y - half.y, center.z - half.z), viewSamples);
			collectViewSample(viewRot, new Vector3f(center.x + half.x, center.y + half.y, center.z + half.z), viewSamples);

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
			modRecords.add(new ModuleRecord(mod, center, half, hpRatio, destroyed, damagedByHit, center.distance(entry3d)));
		}

		collectViewSample(viewRot, incomingStart3d, viewSamples);
		collectViewSample(viewRot, entry3d, viewSamples);
		List<Vector3f> path3d = new ArrayList<>(hit.pathPoints().size());
		for (float[] pt : hit.pathPoints()) {
			Vector3f v = safeVec3(pt);
			path3d.add(v);
			collectViewSample(viewRot, v, viewSamples);
		}
		List<Segment3D> fullSpall3d = new ArrayList<>(hit.spallRays().size());
		for (SpallRay ray : hit.spallRays()) {
			Vector3f o = safeVec3(ray.origin());
			Vector3f e = safeVec3(ray.end());
			fullSpall3d.add(new Segment3D(o, e));
			collectViewSample(viewRot, o, viewSamples);
			collectViewSample(viewRot, e, viewSamples);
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

		List<ProjectedSegment> hullOutline = projectSegments(viewRot, hullSegs3d, midVx, midVy, scale, width, height);
		List<ProjectedSegment> turretOutline = projectSegments(viewRot, turretSegs3d, midVx, midVy, scale, width, height);

		// Rank hit modules by distance from impact entry for sequential yellow -> orange -> red/black reveal.
		List<ModuleRecord> hitModsSorted = modRecords.stream()
			.filter(ModuleRecord::damagedByHit)
			.sorted(Comparator.comparingDouble(ModuleRecord::distFromEntry))
			.toList();
		Map<String, Integer> hitOrder = new HashMap<>(hitModsSorted.size());
		for (int i = 0; i < hitModsSorted.size(); i++) {
			hitOrder.put(hitModsSorted.get(i).def().id(), i);
		}
		int hitCount = Math.max(1, hitModsSorted.size());

		List<ProjectedModule> modules = new ArrayList<>(modRecords.size());
		for (ModuleRecord rec : modRecords) {
			float[] c = projectPoint(viewRot, rec.centerHull(), midVx, midVy, scale, width, height);
			float[] corner = projectPoint(
				viewRot,
				new Vector3f(rec.centerHull()).add(rec.halfHull()),
				midVx, midVy, scale, width, height
			);
			float maxExt = Math.max(Math.abs(rec.halfHull().x), Math.max(Math.abs(rec.halfHull().y), Math.abs(rec.halfHull().z))) * scale;
			float hw = Math.clamp(Math.max(Math.abs(corner[0] - c[0]), maxExt * 0.65f), 2.5f, Math.max(2.5f, width * 0.25f));
			float hh = Math.clamp(Math.max(Math.abs(corner[1] - c[1]), maxExt * 0.55f), 2.5f, Math.max(2.5f, height * 0.25f));
			float cx = Math.clamp(c[0], hw, Math.max(hw, width - hw));
			float cy = Math.clamp(c[1], hh, Math.max(hh, height - hh));

			DamageTier finalTier = classifyDamage(rec.hpRatio(), rec.destroyed());
			int modColor;
			float modReveal;
			if (rec.damagedByHit()) {
				int rank = hitOrder.getOrDefault(rec.def().id(), 0);
				float startT = MODULE_REVEAL_START_S + 0.30f * ((float) rank / hitCount);
				modReveal = Math.clamp((ageSeconds - startT) / 0.25f, 0.0f, 1.0f);
				modColor = animatedDamageColor(finalTier, modReveal);
			} else {
				modReveal = 1.0f;
				modColor = colorForTier(finalTier);
			}

			modules.add(new ProjectedModule(
				rec.def().id(),
				rec.def().kind(),
				cx, cy, hw, hh,
				rec.hpRatio(),
				rec.destroyed(),
				rec.damagedByHit(),
				finalTier,
				modColor,
				modReveal
			));
		}

		float[] incoming2d = projectPoint(viewRot, incomingStart3d, midVx, midVy, scale, width, height);
		float[] entry2d = projectPoint(viewRot, entry3d, midVx, midVy, scale, width, height);

		List<float[]> fullPath2d = new ArrayList<>(path3d.size());
		for (Vector3f pt : path3d) {
			fullPath2d.add(projectPoint(viewRot, pt, midVx, midVy, scale, width, height));
		}
		List<float[]> animatedPath2d = sliceAnimatedPath(fullPath2d, ageSeconds);

		List<ProjectedSegment> spall2d;
		if (spallProg <= 0.0f) {
			spall2d = List.of();
		} else {
			List<Segment3D> animatedSpall3d = new ArrayList<>(fullSpall3d.size());
			for (Segment3D ray : fullSpall3d) {
				Vector3f tip = new Vector3f(ray.a()).lerp(ray.b(), spallProg);
				animatedSpall3d.add(new Segment3D(ray.a(), tip));
			}
			spall2d = projectSegments(viewRot, animatedSpall3d, midVx, midVy, scale, width, height);
		}

		return Optional.of(new ProjectedXRay(
			width,
			height,
			alpha,
			viewYawRad,
			shellProg,
			flashAlpha,
			spallProg,
			modRevealProg,
			hullOutline,
			turretOutline,
			List.copyOf(modules),
			incoming2d,
			entry2d,
			animatedPath2d,
			spall2d,
			hit.shellId(),
			hit.impactKind(),
			verdictLabel(hit, spec),
			hit.effectiveArmorMm(),
			hit.penetrationMm(),
			hit.targetKnockedOut()
		));
	}

	private static int animatedDamageColor(DamageTier finalTier, float reveal) {
		if (reveal <= 0.01f) {
			return colorForTier(DamageTier.HEALTHY);
		}
		if (reveal >= 0.99f || finalTier == DamageTier.HEALTHY) {
			return colorForTier(finalTier);
		}
		// Escalate sequentially yellow -> orange -> red/black capped at the module's final tier.
		if (finalTier == DamageTier.LIGHT_DAMAGE) {
			return lerpArgb(colorForTier(DamageTier.HEALTHY), colorForTier(DamageTier.LIGHT_DAMAGE), reveal);
		}
		if (finalTier == DamageTier.HEAVY_DAMAGE) {
			if (reveal < 0.5f) {
				return lerpArgb(colorForTier(DamageTier.HEALTHY), colorForTier(DamageTier.LIGHT_DAMAGE), reveal * 2.0f);
			}
			return lerpArgb(colorForTier(DamageTier.LIGHT_DAMAGE), colorForTier(DamageTier.HEAVY_DAMAGE), (reveal - 0.5f) * 2.0f);
		}
		// DESTROYED: yellow (0..0.35) -> orange (0.35..0.70) -> crimson/black (0.70..1.0)
		if (reveal < 0.35f) {
			return lerpArgb(colorForTier(DamageTier.HEALTHY), colorForTier(DamageTier.LIGHT_DAMAGE), reveal / 0.35f);
		}
		if (reveal < 0.70f) {
			return lerpArgb(colorForTier(DamageTier.LIGHT_DAMAGE), colorForTier(DamageTier.HEAVY_DAMAGE), (reveal - 0.35f) / 0.35f);
		}
		return lerpArgb(colorForTier(DamageTier.HEAVY_DAMAGE), colorForTier(DamageTier.DESTROYED), (reveal - 0.70f) / 0.30f);
	}

	private static List<float[]> sliceAnimatedPath(List<float[]> fullPath, float ageSeconds) {
		if (fullPath.size() <= 1) {
			return List.copyOf(fullPath);
		}
		// Internal path begins after incoming shell touches armor (~0.14 s) and completes by 0.38 s.
		float internalProg = Math.clamp((ageSeconds - 0.14f) / 0.24f, 0.0f, 1.0f);
		if (internalProg <= 0.0f) {
			return List.of(fullPath.getFirst());
		}
		if (internalProg >= 1.0f) {
			return List.copyOf(fullPath);
		}
		int segCount = fullPath.size() - 1;
		float scaled = internalProg * segCount;
		int whole = Math.min(segCount - 1, (int) Math.floor(scaled));
		float frac = scaled - whole;
		List<float[]> out = new ArrayList<>(whole + 2);
		for (int i = 0; i <= whole; i++) {
			out.add(fullPath.get(i));
		}
		float[] a = fullPath.get(whole);
		float[] b = fullPath.get(whole + 1);
		out.add(new float[] {a[0] + (b[0] - a[0]) * frac, a[1] + (b[1] - a[1]) * frac});
		return List.copyOf(out);
	}

	private static Vector3f estimateImpactDirection(XRayHit hit, Vector3f entry) {
		List<float[]> path = hit.pathPoints();
		if (path.size() >= 2) {
			Vector3f first = safeVec3(path.getFirst());
			Vector3f last = safeVec3(path.getLast());
			Vector3f diff = last.sub(first, new Vector3f());
			if (diff.lengthSquared() > 1e-6f) {
				return diff.normalize();
			}
		}
		if (!hit.spallRays().isEmpty()) {
			Vector3f avg = new Vector3f();
			for (SpallRay r : hit.spallRays()) {
				Vector3f o = safeVec3(r.origin());
				Vector3f e = safeVec3(r.end());
				avg.add(e.sub(o, new Vector3f()));
			}
			if (avg.lengthSquared() > 1e-6f) {
				return avg.normalize();
			}
		}
		Vector3f inward = new Vector3f(0.0f, 1.4f, 0.0f).sub(entry);
		if (inward.lengthSquared() > 1e-6f) {
			return inward.normalize();
		}
		return new Vector3f(0.0f, 0.0f, 1.0f);
	}

	private static List<Segment3D> buildHullSegments(VehicleSpec spec, Map<String, Matrix4f> bones, float invU) {
		List<Segment3D> out = new ArrayList<>();
		float[] halfU = spec.mobility().hullHalfExtentsU();
		float hx = Math.max(0.5f, Math.abs(halfU[0]) * invU);
		float hy = Math.max(0.3f, Math.abs(halfU[1]) * invU);
		float hz = Math.max(1.0f, Math.abs(halfU[2]) * invU);
		out.addAll(boxSegments(new Matrix4f(), new Vector3f(0.0f, hy + 0.35f, 0.0f), new Vector3f(hx, hy, hz)));

		// Add real sloped hull plates (glacis, rear, engine deck) from VehicleSpec for authentic silhouette.
		for (ArmorPlateDef p : spec.armorPlates()) {
			if (!p.id().contains("glacis") && !p.id().contains("engine_deck")) {
				continue;
			}
			Matrix4f bone = bones.get(p.parentBone());
			if (bone != null) {
				out.addAll(plateSegments(bone, p));
			}
		}
		return out;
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

		boolean addedPlates = false;
		for (ArmorPlateDef p : spec.armorPlates()) {
			if (p.blastDoor()) {
				continue;
			}
			if (!p.id().startsWith("turret_cheek") && !p.id().startsWith("turret_mantlet")
				&& !p.id().startsWith("turret_side") && !p.id().startsWith("bustle_rear")) {
				continue;
			}
			Matrix4f plateBone = bones.get(p.parentBone());
			if (plateBone != null) {
				out.addAll(plateSegments(plateBone, p));
				addedPlates = true;
			}
		}

		// Fallback AABB if a synthetic vehicle has differently named turret plates.
		if (!addedPlates) {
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
				Vector3f[] corners = new Vector3f[8];
				int idx = 0;
				for (int ix = 0; ix < 2; ix++) {
					for (int iy = 0; iy < 2; iy++) {
						for (int iz = 0; iz < 2; iz++) {
							corners[idx++] = yawBone.transformPosition(new Vector3f(
								ix == 0 ? minX : maxX,
								iy == 0 ? minY : maxY,
								iz == 0 ? minZ : maxZ
							));
						}
					}
				}
				for (int[] edge : BOX_EDGES) {
					out.add(new Segment3D(new Vector3f(corners[edge[0]]), new Vector3f(corners[edge[1]])));
				}
			}
		}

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

	private static List<Segment3D> plateSegments(Matrix4f boneMat, ArmorPlateDef plate) {
		float[] c = plate.center();
		float[] h = plate.halfExtents();
		float[] rot = plate.rotationDeg();
		Quaternionf localRot = (rot[0] != 0.0f || rot[1] != 0.0f || rot[2] != 0.0f)
			? new Quaternionf().rotationZYX(
				(float) Math.toRadians(rot[2]),
				(float) Math.toRadians(rot[1]),
				(float) Math.toRadians(rot[0])
			)
			: null;
		Vector3f[] corners = new Vector3f[8];
		int idx = 0;
		for (int ix = -1; ix <= 1; ix += 2) {
			for (int iy = -1; iy <= 1; iy += 2) {
				for (int iz = -1; iz <= 1; iz += 2) {
					Vector3f pt = new Vector3f(ix * h[0], iy * h[1], iz * h[2]);
					if (localRot != null) {
						localRot.transform(pt);
					}
					pt.add(c[0], c[1], c[2]);
					corners[idx++] = boneMat.transformPosition(pt);
				}
			}
		}
		List<Segment3D> segs = new ArrayList<>(BOX_EDGES.length);
		for (int[] e : BOX_EDGES) {
			segs.add(new Segment3D(new Vector3f(corners[e[0]]), new Vector3f(corners[e[1]])));
		}
		return segs;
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
		Quaternionf viewRot,
		List<Segment3D> segs,
		float midVx,
		float midVy,
		float scale,
		int width,
		int height
	) {
		List<ProjectedSegment> out = new ArrayList<>(segs.size());
		for (Segment3D seg : segs) {
			float[] a = projectPoint(viewRot, seg.a(), midVx, midVy, scale, width, height);
			float[] b = projectPoint(viewRot, seg.b(), midVx, midVy, scale, width, height);
			out.add(new ProjectedSegment(a[0], a[1], b[0], b[1]));
		}
		return List.copyOf(out);
	}

	private static void collectViewSample(Quaternionf viewRot, Vector3f hullPt, List<Vector3f> out) {
		out.add(viewRot.transform(hullPt, new Vector3f()));
	}

	private static float[] projectPoint(
		Quaternionf viewRot,
		Vector3f hullPt,
		float midVx,
		float midVy,
		float scale,
		int width,
		int height
	) {
		Vector3f view = viewRot.transform(hullPt, new Vector3f());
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

	private static int lerpArgb(int c0, int c1, float t) {
		float cl = Math.clamp(t, 0.0f, 1.0f);
		int a = Math.round(((c0 >>> 24) & 0xFF) + (((c1 >>> 24) & 0xFF) - ((c0 >>> 24) & 0xFF)) * cl);
		int r = Math.round(((c0 >>> 16) & 0xFF) + (((c1 >>> 16) & 0xFF) - ((c0 >>> 16) & 0xFF)) * cl);
		int g = Math.round(((c0 >>> 8) & 0xFF) + (((c1 >>> 8) & 0xFF) - ((c0 >>> 8) & 0xFF)) * cl);
		int b = Math.round((c0 & 0xFF) + ((c1 & 0xFF) - (c0 & 0xFF)) * cl);
		return (Math.clamp(a, 0, 255) << 24)
			| (Math.clamp(r, 0, 255) << 16)
			| (Math.clamp(g, 0, 255) << 8)
			| Math.clamp(b, 0, 255);
	}
}

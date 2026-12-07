package com.sector0.client.hud;

import com.sector0.client.model.GeoModel;
import com.sector0.client.model.VehicleRigSolver;
import com.sector0.client.model.VehicleRigSolver.RigPose;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.ArmorPlateDef;
import com.sector0.client.model.VehicleSpec.ModuleDef;
import com.sector0.client.model.VehicleSpec.ModuleKind;
import com.sector0.client.model.VehicleSpec.TrackSideDef;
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
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
import java.util.Set;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Pure-Java cached 3D-to-2D X-ray hitcam projector orienting the camera toward the struck side
 * nearly orthogonal to the shell trajectory and building a clean military cutaway silhouette
 * (track run, sloped hull/glacis, rotated turret, barrel, separated internal modules, impact vector,
 * and up to 10 crisp spall rays). Static 3D bone solving and silhouette projection are cached ONCE
 * per {@link XRayHit} instance + viewport size so subsequent frames cost &lt; 0.01 ms.
 */
public final class XRayProjection {
	public static final int DEFAULT_WIDTH = 164;
	public static final int DEFAULT_HEIGHT = 74;
	public static final float DISPLAY_DURATION_S = 4.0f;
	public static final int MAX_SPALL_RAYS = 10;
	public static final int MAX_DAMAGED_CALLOUTS = 4;

	private static final float SHELL_END_S = 0.22f;
	private static final float SPALL_START_S = 0.22f;
	private static final float SPALL_END_S = 0.60f;
	private static final float MODULE_REVEAL_START_S = 0.30f;
	private static final float MODULE_REVEAL_END_S = 0.85f;
	private static final float FADE_START_S = 3.40f;
	private static final float BOX_PADDING_PX = 5.0f;
	private static final float INCOMING_STREAK_LEN_M = 1.65f;
	private static final int CUTAWAY_BAND_STEP_PX = 2;
	private static final int CACHE_CAPACITY = 4;

	private static final int TRACK_FILL_ARGB = 0x7A1A232A;
	private static final int HULL_FILL_ARGB = 0x8615222C;
	private static final int TURRET_FILL_ARGB = 0x941E303E;

	public enum DamageTier {
		HEALTHY,
		LIGHT_DAMAGE,
		HEAVY_DAMAGE,
		DESTROYED
	}

	public enum VerdictKind {
		AMMO_RACK("БОЕУКЛАДКА"),
		BLOWOUT("ВЫШИБНЫЕ ПАНЕЛИ"),
		OVERPRESSURE("ИЗБЫТОЧНОЕ ДАВЛЕНИЕ"),
		CREW_KO("ЭКИПАЖ ВЫБИТ"),
		TARGET_DESTROYED("ЦЕЛЬ УНИЧТОЖЕНА"),
		PENETRATION("ПРОБИТИЕ"),
		RICOCHET("РИКОШЕТ"),
		NON_PENETRATION("НЕ ПРОБИТО"),
		BLAST("ВЗРЫВ");

		private final String label;

		VerdictKind(String label) {
			this.label = label;
		}

		public String label() {
			return label;
		}
	}

	public record ProjectedSegment(float x0, float y0, float x1, float y1) {
	}

	/**
	 * Cached horizontal fill band inside the cutaway viewport (relative pixel coordinates).
	 */
	public record CutawaySpan(int x0, int x1, int y0, int y1, int argb) {
	}

	public record ModuleCallout(String id, String tag, DamageTier tier, int colorArgb) {
	}

	public record DamagedModuleIcon(HudIconAtlas.MiniIcon icon, DamageTier tier, int colorArgb) {
	}

	public record DamagedCrewEntry(String id, String label, DamageTier tier, int colorArgb) {
	}

	public record HitcamDamageSummary(
		List<DamagedModuleIcon> moduleIcons,
		List<DamagedCrewEntry> crewEntries,
		int totalCrewInSpec,
		int knockedOutCrewCount
	) {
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
		List<CutawaySpan> cutawaySpans,
		List<ProjectedSegment> hullOutline,
		List<ProjectedSegment> turretOutline,
		ProjectedSegment barrelSegment,
		List<ProjectedModule> modules,
		List<ModuleCallout> damagedCallouts,
		float[] incomingStart,
		float[] entryPoint,
		List<float[]> pathPoints,
		List<ProjectedSegment> spallRays,
		String shellId,
		ImpactKind impactKind,
		VerdictKind verdictKind,
		float effectiveArmorMm,
		float penetrationMm,
		boolean targetKnockedOut
	) {
		public String verdictLabel() {
			return verdictKind.label();
		}
	}

	private record CachedModuleGeometry(
		String id,
		ModuleKind kind,
		float cx,
		float cy,
		float halfW,
		float halfH,
		boolean damagedByHit,
		float deltaHpRatio,
		boolean deltaDestroyed,
		int hitRank,
		int hitCount
	) {
	}

	private record StaticXRayCache(
		XRayHit hitRef,
		VehicleSpec specRef,
		GeoModel geoRef,
		int width,
		int height,
		float viewYawRad,
		List<CutawaySpan> cutawaySpans,
		List<ProjectedSegment> hullOutline,
		List<ProjectedSegment> turretOutline,
		ProjectedSegment barrelSegment,
		List<CachedModuleGeometry> modules,
		List<ModuleCallout> damagedCallouts,
		float[] incomingStart,
		float[] entryPoint,
		List<float[]> fullPath2d,
		List<ProjectedSegment> fullSpall2d,
		VerdictKind verdictKind
	) {
	}

	private record ModuleRecord(
		ModuleDef def,
		Vector3f centerHull,
		Vector3f halfHull,
		float deltaHpRatio,
		boolean deltaDestroyed,
		boolean damagedByHit,
		float distFromEntry
	) {
	}

	private static final StaticXRayCache[] CACHE = new StaticXRayCache[CACHE_CAPACITY];
	private static int cacheCursor;
	private static long cacheHits;
	private static long cacheMisses;

	private XRayProjection() {
	}

	static void clearCacheForTests() {
		synchronized (CACHE) {
			for (int i = 0; i < CACHE.length; i++) {
				CACHE[i] = null;
			}
			cacheCursor = 0;
			cacheHits = 0L;
			cacheMisses = 0L;
		}
	}

	static long cacheHitCount() {
		synchronized (CACHE) {
			return cacheHits;
		}
	}

	static long cacheMissCount() {
		synchronized (CACHE) {
			return cacheMisses;
		}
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
			case HEALTHY -> 0xFF546878;
			case LIGHT_DAMAGE -> 0xFFF0CE38;
			case HEAVY_DAMAGE -> 0xFFF27A22;
			case DESTROYED -> 0xFFE42A2E;
		};
	}

	public static int moduleColorArgb(float hpRatio, boolean destroyed) {
		return colorForTier(classifyDamage(hpRatio, destroyed));
	}

	/**
	 * Formats a concise tactical tag for struck-module callouts below the cutaway.
	 */
	public static String formatModuleCalloutTag(String moduleId) {
		if (moduleId == null || moduleId.isEmpty()) {
			return "МОД";
		}
		String lower = moduleId.toLowerCase(Locale.ROOT);
		if (lower.equals("breech")) return "КАЗЁННИК";
		if (lower.equals("gunner")) return "НАВОДЧИК";
		if (lower.equals("commander")) return "КОМАНДИР";
		if (lower.equals("loader")) return "ЗАРЯЖ.";
		if (lower.equals("driver")) return "МЕХВОД";
		if (lower.equals("engine")) return "ДВИГ.";
		if (lower.equals("transmission")) return "ТРАНСМ.";
		if (lower.equals("turret_ring") || lower.equals("turret_drive")) return "ПОГОН";
		if (lower.contains("ammo")) return "БК";
		if (lower.contains("fuel")) return "БАК";
		if (lower.contains("track")) return "ГУС.";
		if (lower.contains("wheel") || lower.contains("tire")) return "КОЛЕСО";
		if (lower.contains("rocket_pod") || lower.contains("pod")) return "ПАКЕТ";
		if (lower.contains("spade")) return "СОШНИК";
		if (lower.contains("jack") || lower.contains("outrigger")) return "ОПОРЫ";
		if (lower.contains("fire_control") || lower.contains("fcc")) return "СУО";
		if (lower.contains("barrel")) return "СТВОЛ";
		if (lower.contains("optic") || lower.contains("sight")) return "ОПТИКА";
		String upper = moduleId.toUpperCase(Locale.ROOT);
		return upper.length() > 6 ? upper.substring(0, 6) : upper;
	}

	/**
	 * Classifies a War Thunder hit verdict prioritizing ammo rack / crew knockout / overpressure outcomes.
	 */
	public static VerdictKind classifyVerdict(XRayHit hit, VehicleSpec spec) {
		Objects.requireNonNull(hit, "hit");
		if (hit.impactKind() == ImpactKind.TURRET_TOSS) {
			return VerdictKind.AMMO_RACK;
		}
		if (hit.impactKind() == ImpactKind.BLOWOUT) {
			return VerdictKind.BLOWOUT;
		}
		if (hit.overpressureKill()) {
			return VerdictKind.OVERPRESSURE;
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
			if (kind == ModuleKind.AMMO_RACK || kind == ModuleKind.ROCKET_POD
				|| d.id().contains("ammo") || d.id().contains("rocket_pod")) {
				ammoDestroyed = true;
			} else if ((kind != null && kind.isCrew())
				|| "driver".equals(d.id()) || "gunner".equals(d.id())
				|| "loader".equals(d.id()) || "commander".equals(d.id())) {
				crewDestroyed = true;
			}
		}
		if (ammoDestroyed) {
			return VerdictKind.AMMO_RACK;
		}
		if (hit.targetKnockedOut()) {
			return crewDestroyed ? VerdictKind.CREW_KO : VerdictKind.TARGET_DESTROYED;
		}
		if (crewDestroyed) {
			return VerdictKind.CREW_KO;
		}
		return switch (hit.impactKind()) {
			case PENETRATION -> VerdictKind.PENETRATION;
			case RICOCHET -> VerdictKind.RICOCHET;
			case NON_PENETRATION -> VerdictKind.NON_PENETRATION;
			case BLOWOUT -> VerdictKind.BLOWOUT;
			case TURRET_TOSS -> VerdictKind.AMMO_RACK;
			case TERRAIN_BLAST -> VerdictKind.BLAST;
		};
	}

	/**
	 * Resolves a concise Russian hit verdict display label from {@link #classifyVerdict(XRayHit, VehicleSpec)}.
	 */
	public static String verdictLabel(XRayHit hit, VehicleSpec spec) {
		return classifyVerdict(hit, spec).label();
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
			px = pRightX;
			pz = pRightZ;
		}

		float camX = 0.80f * px + 0.60f * inX;
		float camZ = 0.80f * pz + 0.60f * inZ;
		return (float) Math.atan2(camX, camZ);
	}

	/**
	 * Computes hull-local incoming streak start point {@code 1.65 m} ahead of the armor entry point along impact direction.
	 */
	public static float[] computeIncomingStartHull(XRayHit hit) {
		Objects.requireNonNull(hit, "hit");
		Vector3f entry = safeVec3(hit.entryPoint());
		Vector3f dir = estimateImpactDirection(hit, entry);
		return new float[] {
			entry.x - dir.x * INCOMING_STREAK_LEN_M,
			entry.y - dir.y * INCOMING_STREAK_LEN_M,
			entry.z - dir.z * INCOMING_STREAK_LEN_M
		};
	}

	/**
	 * Extracts structured War Thunder hit-cam footer data: deduplicated damaged module icons (bottom-left)
	 * and damaged/knocked-out crew list (bottom-right), sorted by worst damage severity first.
	 */
	public static HitcamDamageSummary extractHitcamDamageSummary(XRayHit hit, VehicleSpec spec) {
		Objects.requireNonNull(hit, "hit");
		Map<HudIconAtlas.MiniIcon, DamagedModuleIcon> bestByIcon = new java.util.LinkedHashMap<>();
		List<DamagedCrewEntry> crewEntries = new ArrayList<>();
		int knockedOut = 0;

		for (ModuleDamageDelta d : hit.moduleDeltas()) {
			float ratio = d.maxHp() > 1e-4f ? Math.clamp(d.newHp() / d.maxHp(), 0.0f, 1.0f) : (d.destroyed() ? 0.0f : 1.0f);
			DamageTier tier = classifyDamage(ratio, d.destroyed());
			if (tier == DamageTier.HEALTHY) {
				tier = DamageTier.LIGHT_DAMAGE;
			}
			int color = colorForTier(tier);
			ModuleKind kind = spec != null ? spec.findModule(d.id()).map(ModuleDef::kind).orElse(null) : null;
			boolean isCrew = (kind != null && kind.isCrew())
				|| "driver".equalsIgnoreCase(d.id()) || "gunner".equalsIgnoreCase(d.id())
				|| "loader".equalsIgnoreCase(d.id()) || "commander".equalsIgnoreCase(d.id());
			if (isCrew) {
				if (tier == DamageTier.DESTROYED) {
					knockedOut++;
				}
				crewEntries.add(new DamagedCrewEntry(d.id(), formatCrewRoleName(d.id()), tier, color));
			} else {
				HudIconAtlas.MiniIcon icon = HudIconAtlas.MiniIcon.forModule(d.id(), kind);
				DamagedModuleIcon prev = bestByIcon.get(icon);
				if (prev == null || tier.ordinal() > prev.tier().ordinal()) {
					bestByIcon.put(icon, new DamagedModuleIcon(icon, tier, color));
				}
			}
		}

		List<DamagedModuleIcon> icons = new ArrayList<>(bestByIcon.values());
		icons.sort(Comparator.comparingInt((DamagedModuleIcon m) -> m.tier().ordinal()).reversed());
		crewEntries.sort(Comparator.comparingInt((DamagedCrewEntry c) -> c.tier().ordinal()).reversed());

		int totalCrew = 0;
		if (spec != null) {
			for (ModuleDef m : spec.modules()) {
				if (m.kind().isCrew()) {
					totalCrew++;
				}
			}
		}
		return new HitcamDamageSummary(List.copyOf(icons), List.copyOf(crewEntries), totalCrew > 0 ? totalCrew : 4, knockedOut);
	}

	private static String formatCrewRoleName(String id) {
		if (id == null || id.isEmpty()) {
			return "экипаж";
		}
		String lower = id.toLowerCase(Locale.ROOT);
		if (lower.contains("cmd") || lower.equals("commander")) return "командир";
		if (lower.contains("gun")) return "наводчик";
		if (lower.contains("load")) return "заряжающий";
		if (lower.contains("drv") || lower.equals("driver")) return "мехвод";
		return lower;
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

		StaticXRayCache cached = getOrBuildStaticCache(hit, spec, geo, width, height);

		float alpha = fadeAlpha(ageSeconds);
		float shellProg = shellProgress(ageSeconds);
		float flashAlpha = entryFlashAlpha(ageSeconds);
		float spallProg = spallProgress(ageSeconds);
		float modRevealProg = moduleRevealProgress(ageSeconds);

		Map<String, ModuleStatusEntry> statusById = null;
		if (vehicleModuleHealth != null && !vehicleModuleHealth.isEmpty()) {
			statusById = new HashMap<>(vehicleModuleHealth.size() * 2);
			for (ModuleStatusEntry entry : vehicleModuleHealth) {
				statusById.put(entry.id(), entry);
			}
		}

		List<ProjectedModule> modules = new ArrayList<>(cached.modules().size());
		for (CachedModuleGeometry m : cached.modules()) {
			float hpRatio;
			boolean destroyed;
			if (m.damagedByHit()) {
				hpRatio = m.deltaHpRatio();
				destroyed = m.deltaDestroyed();
			} else if (statusById != null) {
				ModuleStatusEntry st = statusById.get(m.id());
				if (st != null) {
					hpRatio = Math.clamp(st.hpRatio(), 0.0f, 1.0f);
					destroyed = st.destroyed() || hpRatio <= 0.0f;
				} else {
					hpRatio = 1.0f;
					destroyed = false;
				}
			} else {
				hpRatio = 1.0f;
				destroyed = false;
			}

			DamageTier finalTier = classifyDamage(hpRatio, destroyed);
			int modColor;
			float modReveal;
			if (m.damagedByHit()) {
				float startT = MODULE_REVEAL_START_S + 0.30f * ((float) m.hitRank() / m.hitCount());
				modReveal = Math.clamp((ageSeconds - startT) / 0.25f, 0.0f, 1.0f);
				modColor = animatedDamageColor(finalTier, modReveal);
			} else {
				modReveal = 1.0f;
				modColor = colorForTier(finalTier);
			}

			modules.add(new ProjectedModule(
				m.id(),
				m.kind(),
				m.cx(), m.cy(), m.halfW(), m.halfH(),
				hpRatio,
				destroyed,
				m.damagedByHit(),
				finalTier,
				modColor,
				modReveal
			));
		}

		List<float[]> animatedPath2d = sliceAnimatedPath(cached.fullPath2d(), ageSeconds);
		List<ProjectedSegment> animatedSpall2d;
		if (spallProg <= 0.0f || cached.fullSpall2d().isEmpty()) {
			animatedSpall2d = List.of();
		} else if (spallProg >= 0.999f) {
			animatedSpall2d = cached.fullSpall2d();
		} else {
			List<ProjectedSegment> scaled = new ArrayList<>(cached.fullSpall2d().size());
			for (ProjectedSegment seg : cached.fullSpall2d()) {
				float tx = seg.x0() + (seg.x1() - seg.x0()) * spallProg;
				float ty = seg.y0() + (seg.y1() - seg.y0()) * spallProg;
				scaled.add(new ProjectedSegment(seg.x0(), seg.y0(), tx, ty));
			}
			animatedSpall2d = List.copyOf(scaled);
		}

		return Optional.of(new ProjectedXRay(
			width,
			height,
			alpha,
			cached.viewYawRad(),
			shellProg,
			flashAlpha,
			spallProg,
			modRevealProg,
			cached.cutawaySpans(),
			cached.hullOutline(),
			cached.turretOutline(),
			cached.barrelSegment(),
			List.copyOf(modules),
			cached.damagedCallouts(),
			cached.incomingStart(),
			cached.entryPoint(),
			animatedPath2d,
			animatedSpall2d,
			hit.shellId(),
			hit.impactKind(),
			cached.verdictKind(),
			hit.effectiveArmorMm(),
			hit.penetrationMm(),
			hit.targetKnockedOut()
		));
	}

	private static StaticXRayCache getOrBuildStaticCache(
		XRayHit hit,
		VehicleSpec spec,
		GeoModel geo,
		int width,
		int height
	) {
		synchronized (CACHE) {
			for (StaticXRayCache entry : CACHE) {
				if (entry != null
					&& entry.hitRef() == hit
					&& entry.specRef() == spec
					&& entry.geoRef() == geo
					&& entry.width() == width
					&& entry.height() == height) {
					cacheHits++;
					return entry;
				}
			}
		}

		StaticXRayCache built = buildStaticCache(hit, spec, geo, width, height);
		synchronized (CACHE) {
			cacheMisses++;
			CACHE[cacheCursor] = built;
			cacheCursor = (cacheCursor + 1) % CACHE_CAPACITY;
		}
		return built;
	}

	private static StaticXRayCache buildStaticCache(
		XRayHit hit,
		VehicleSpec spec,
		GeoModel geo,
		int width,
		int height
	) {
		float viewYawRad = computeStruckSideViewYawRad(hit);
		// Slight 12-deg elevation keeps cutaway silhouette readable with clear vertical hull/turret separation.
		Quaternionf viewRot = new Quaternionf()
			.rotateX((float) Math.toRadians(12.0))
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

		List<Vector3f> trackPts3d = buildTrackSilhouettePoints(spec, bones);
		List<Vector3f> hullPts3d = buildHullSilhouettePoints(spec, invU);
		List<Vector3f> turretPts3d = buildTurretSilhouettePoints(spec, bones, invU);
		Vector3f[] barrelPts3d = buildBarrelEndpoints(spec, geo, bones);

		List<Vector3f> viewSamples = new ArrayList<>(64);
		for (Vector3f p : trackPts3d) collectViewSample(viewRot, p, viewSamples);
		for (Vector3f p : hullPts3d) collectViewSample(viewRot, p, viewSamples);
		for (Vector3f p : turretPts3d) collectViewSample(viewRot, p, viewSamples);
		if (barrelPts3d != null) {
			collectViewSample(viewRot, barrelPts3d[0], viewSamples);
			collectViewSample(viewRot, barrelPts3d[1], viewSamples);
		}

		Map<String, ModuleDamageDelta> deltasById = new HashMap<>();
		for (ModuleDamageDelta delta : hit.moduleDeltas()) {
			deltasById.put(delta.id(), delta);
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

			ModuleDamageDelta delta = deltasById.get(mod.id());
			float hpRatio = 1.0f;
			boolean destroyed = false;
			boolean damagedByHit = delta != null;
			if (delta != null) {
				float maxHp = delta.maxHp() > 1e-4f ? delta.maxHp() : Math.max(mod.hp(), 1.0f);
				hpRatio = Math.clamp(delta.newHp() / maxHp, 0.0f, 1.0f);
				destroyed = delta.destroyed() || hpRatio <= 0.0f;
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

		List<SpallRay> rawSpall = hit.spallRays();
		int spallTake = Math.min(rawSpall.size(), MAX_SPALL_RAYS);
		List<Vector3f[]> spall3d = new ArrayList<>(spallTake);
		for (int i = 0; i < spallTake; i++) {
			int srcIdx = spallTake == rawSpall.size() ? i : (i * rawSpall.size()) / spallTake;
			SpallRay ray = rawSpall.get(srcIdx);
			Vector3f o = safeVec3(ray.origin());
			Vector3f e = safeVec3(ray.end());
			spall3d.add(new Vector3f[] {o, e});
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
		float pad = Math.min(BOX_PADDING_PX, Math.min(width, height) * 0.16f);
		float innerW = Math.max(1.0f, width - 2.0f * pad);
		float innerH = Math.max(1.0f, height - 2.0f * pad);
		float scale = Math.min(innerW / spanVx, innerH / spanVy);
		float midVx = 0.5f * (minVx + maxVx);
		float midVy = 0.5f * (minVy + maxVy);

		// Build clean 2D convex outer contours + cached 2px horizontal cutaway fill bands (zero internal wireframe soup).
		List<float[]> trackPoly = convexHull2d(projectPoints(viewRot, trackPts3d, midVx, midVy, scale, width, height));
		List<float[]> hullPoly = convexHull2d(projectPoints(viewRot, hullPts3d, midVx, midVy, scale, width, height));
		List<float[]> turretPoly = convexHull2d(projectPoints(viewRot, turretPts3d, midVx, midVy, scale, width, height));

		List<CutawaySpan> cutawaySpans = new ArrayList<>(40);
		rasterizePolygonSpans(trackPoly, width, height, TRACK_FILL_ARGB, cutawaySpans);
		rasterizePolygonSpans(hullPoly, width, height, HULL_FILL_ARGB, cutawaySpans);
		rasterizePolygonSpans(turretPoly, width, height, TURRET_FILL_ARGB, cutawaySpans);

		List<ProjectedSegment> hullOutline = new ArrayList<>(16);
		appendPolygonEdges(trackPoly, hullOutline);
		appendPolygonEdges(hullPoly, hullOutline);

		List<ProjectedSegment> turretOutline = new ArrayList<>(12);
		appendPolygonEdges(turretPoly, turretOutline);
		ProjectedSegment barrelSegment = null;
		if (barrelPts3d != null) {
			float[] b0 = projectPoint(viewRot, barrelPts3d[0], midVx, midVy, scale, width, height);
			float[] b1 = projectPoint(viewRot, barrelPts3d[1], midVx, midVy, scale, width, height);
			barrelSegment = new ProjectedSegment(b0[0], b0[1], b1[0], b1[1]);
			turretOutline.add(barrelSegment);
		}

		List<ModuleRecord> hitModsSorted = modRecords.stream()
			.filter(ModuleRecord::damagedByHit)
			.sorted(Comparator.comparingDouble(ModuleRecord::distFromEntry))
			.toList();
		Map<String, Integer> hitOrder = new HashMap<>(hitModsSorted.size());
		for (int i = 0; i < hitModsSorted.size(); i++) {
			hitOrder.put(hitModsSorted.get(i).def().id(), i);
		}
		int hitCount = Math.max(1, hitModsSorted.size());

		List<CachedModuleGeometry> cachedModules = new ArrayList<>(modRecords.size());
		for (ModuleRecord rec : modRecords) {
			float[] c = projectPoint(viewRot, rec.centerHull(), midVx, midVy, scale, width, height);
			float[] corner = projectPoint(
				viewRot,
				new Vector3f(rec.centerHull()).add(rec.halfHull()),
				midVx, midVy, scale, width, height
			);
			float maxExt = Math.max(Math.abs(rec.halfHull().x), Math.max(Math.abs(rec.halfHull().y), Math.abs(rec.halfHull().z))) * scale;
			// Compact well-separated module blocks so neighboring internals never blur into a blob.
			float maxHw = Math.max(2.5f, Math.min(11.0f, width * 0.16f));
			float maxHh = Math.max(2.5f, Math.min(8.5f, height * 0.18f));
			float hw = Math.clamp(Math.max(Math.abs(corner[0] - c[0]) * 0.85f, maxExt * 0.52f), 2.5f, maxHw);
			float hh = Math.clamp(Math.max(Math.abs(corner[1] - c[1]) * 0.85f, maxExt * 0.45f), 2.5f, maxHh);
			float cx = Math.clamp(c[0], hw, Math.max(hw, width - hw));
			float cy = Math.clamp(c[1], hh, Math.max(hh, height - hh));
			int rank = hitOrder.getOrDefault(rec.def().id(), 0);
			cachedModules.add(new CachedModuleGeometry(
				rec.def().id(),
				rec.def().kind(),
				cx, cy, hw, hh,
				rec.damagedByHit(),
				rec.deltaHpRatio(),
				rec.deltaDestroyed(),
				rank,
				hitCount
			));
		}

		// Build prioritized callouts for up to 4 most severely damaged modules from this hit.
		List<ModuleCallout> callouts = buildDamagedCallouts(hit, spec);

		float[] incoming2d = projectPoint(viewRot, incomingStart3d, midVx, midVy, scale, width, height);
		float[] entry2d = projectPoint(viewRot, entry3d, midVx, midVy, scale, width, height);

		List<float[]> fullPath2d = new ArrayList<>(path3d.size());
		for (Vector3f pt : path3d) {
			fullPath2d.add(projectPoint(viewRot, pt, midVx, midVy, scale, width, height));
		}

		List<ProjectedSegment> fullSpall2d = new ArrayList<>(spall3d.size());
		for (Vector3f[] ray : spall3d) {
			float[] a = projectPoint(viewRot, ray[0], midVx, midVy, scale, width, height);
			float[] b = projectPoint(viewRot, ray[1], midVx, midVy, scale, width, height);
			fullSpall2d.add(new ProjectedSegment(a[0], a[1], b[0], b[1]));
		}

		return new StaticXRayCache(
			hit,
			spec,
			geo,
			width,
			height,
			viewYawRad,
			List.copyOf(cutawaySpans),
			List.copyOf(hullOutline),
			List.copyOf(turretOutline),
			barrelSegment,
			List.copyOf(cachedModules),
			callouts,
			incoming2d,
			entry2d,
			List.copyOf(fullPath2d),
			List.copyOf(fullSpall2d),
			classifyVerdict(hit, spec)
		);
	}

	private static List<ModuleCallout> buildDamagedCallouts(XRayHit hit, VehicleSpec spec) {
		if (hit.moduleDeltas().isEmpty()) {
			return List.of();
		}
		List<ModuleDamageDelta> sorted = new ArrayList<>(hit.moduleDeltas());
		sorted.sort((a, b) -> {
			float ra = a.destroyed() ? -1.0f : (a.maxHp() > 1e-4f ? a.newHp() / a.maxHp() : 1.0f);
			float rb = b.destroyed() ? -1.0f : (b.maxHp() > 1e-4f ? b.newHp() / b.maxHp() : 1.0f);
			return Float.compare(ra, rb);
		});

		List<ModuleCallout> out = new ArrayList<>(MAX_DAMAGED_CALLOUTS);
		Set<String> seenTags = new LinkedHashSet<>();
		for (ModuleDamageDelta d : sorted) {
			float maxHp = d.maxHp() > 1e-4f
				? d.maxHp()
				: spec.findModule(d.id()).map(ModuleDef::hp).orElse(100.0f);
			float ratio = Math.clamp(d.newHp() / Math.max(maxHp, 1.0f), 0.0f, 1.0f);
			boolean destroyed = d.destroyed() || ratio <= 0.0f;
			DamageTier tier = classifyDamage(ratio, destroyed);
			if (tier == DamageTier.HEALTHY && !destroyed) {
				// Still show lightly chipped hit modules in yellow if hit explicitly damaged them.
				tier = DamageTier.LIGHT_DAMAGE;
			}
			String tag = formatModuleCalloutTag(d.id());
			if (!seenTags.add(tag)) {
				continue;
			}
			out.add(new ModuleCallout(d.id(), tag, tier, colorForTier(tier)));
			if (out.size() >= MAX_DAMAGED_CALLOUTS) {
				break;
			}
		}
		return List.copyOf(out);
	}

	private static List<Vector3f> buildTrackSilhouettePoints(VehicleSpec spec, Map<String, Matrix4f> bones) {
		List<Vector3f> pts = new ArrayList<>(24);
		appendTrackSidePoints(spec.tracksLeft(), bones, pts);
		appendTrackSidePoints(spec.tracksRight(), bones, pts);
		if (spec.wheeled() != null) {
			Matrix4f rootBone = bones.get(spec.wheeled().rootBone());
			if (rootBone == null) {
				rootBone = bones.get("chassis_frame");
			}
			if (rootBone == null) {
				rootBone = bones.get("hull_body");
			}
			for (VehicleSpec.WheelDef wheel : spec.wheeled().wheels()) {
				Matrix4f bone = bones.getOrDefault(wheel.bone(), rootBone);
				if (bone == null) {
					continue;
				}
				float[] c = wheel.center();
				float r = Math.max(3.0f, wheel.radiusU());
				pts.add(bone.transformPosition(new Vector3f(c[0], c[1] - r, c[2] - r * 0.7f)));
				pts.add(bone.transformPosition(new Vector3f(c[0], c[1] - r, c[2] + r * 0.7f)));
				pts.add(bone.transformPosition(new Vector3f(c[0], c[1] + r, c[2] - r * 0.7f)));
				pts.add(bone.transformPosition(new Vector3f(c[0], c[1] + r, c[2] + r * 0.7f)));
			}
		}
		return pts;
	}

	private static void appendTrackSidePoints(TrackSideDef side, Map<String, Matrix4f> bones, List<Vector3f> out) {
		if (side == null) {
			return;
		}
		Matrix4f bone = bones.get(side.rootBone());
		if (bone == null) {
			bone = bones.get("hull_body");
		}
		if (bone == null) {
			return;
		}
		float r = Math.max(3.0f, side.roadwheelRadius());
		float[] idler = side.idlerCenter();
		float[] sprocket = side.sprocketCenter();
		out.add(bone.transformPosition(new Vector3f(idler[0], idler[1] + side.idlerRadius() * 0.7f, idler[2] - side.idlerRadius())));
		out.add(bone.transformPosition(new Vector3f(idler[0], idler[1] - side.idlerRadius() * 0.6f, idler[2] - side.idlerRadius() * 0.5f)));
		out.add(bone.transformPosition(new Vector3f(sprocket[0], sprocket[1] + side.sprocketRadius() * 0.7f, sprocket[2] + side.sprocketRadius())));
		out.add(bone.transformPosition(new Vector3f(sprocket[0], sprocket[1] - side.sprocketRadius() * 0.6f, sprocket[2] + side.sprocketRadius() * 0.5f)));
		List<float[]> wheels = side.roadwheelCenters();
		if (!wheels.isEmpty()) {
			float[] first = wheels.getFirst();
			float[] last = wheels.getLast();
			out.add(bone.transformPosition(new Vector3f(first[0], first[1] - r, first[2])));
			out.add(bone.transformPosition(new Vector3f(last[0], last[1] - r, last[2])));
		}
	}

	private static List<Vector3f> buildHullSilhouettePoints(VehicleSpec spec, float invU) {
		float[] halfU = spec.mobility().hullHalfExtentsU();
		float hx = Math.max(0.7f, Math.abs(halfU[0]) * invU * 0.88f);
		float hy = Math.max(0.35f, Math.abs(halfU[1]) * invU);
		float hz = Math.max(1.2f, Math.abs(halfU[2]) * invU);

		float yBelly = 0.45f;
		float yNose = yBelly + hy * 0.62f;
		float yDeck = yBelly + hy * 1.48f;
		float zGlacisTop = -hz * 0.62f;

		// Authentic sloped-glacis tank hull side-profile extruded across left/right sides.
		float[][] profileYZ = {
			{yBelly, -hz * 0.80f},
			{yNose,  -hz},
			{yDeck,   zGlacisTop},
			{yDeck,   hz * 0.96f},
			{yBelly + hy * 0.20f, hz},
			{yBelly,  hz * 0.84f}
		};
		List<Vector3f> pts = new ArrayList<>(profileYZ.length * 2);
		for (float[] yz : profileYZ) {
			pts.add(new Vector3f(-hx, yz[0], yz[1]));
			pts.add(new Vector3f( hx, yz[0], yz[1]));
		}
		return pts;
	}

	private static List<Vector3f> buildTurretSilhouettePoints(
		VehicleSpec spec,
		Map<String, Matrix4f> bones,
		float invU
	) {
		List<Vector3f> pts = new ArrayList<>(24);
		Matrix4f yawBone = bones.get(spec.turret().yawBone());
		if (yawBone == null) {
			return pts;
		}
		for (ArmorPlateDef p : spec.armorPlates()) {
			if (p.blastDoor()) {
				continue;
			}
			if (!p.id().startsWith("turret_") && !p.id().startsWith("bustle_") && !p.id().startsWith("rocket_")) {
				continue;
			}
			Matrix4f bone = bones.get(p.parentBone());
			if (bone == null) {
				continue;
			}
			float[] c = p.center();
			float[] h = p.halfExtents();
			for (int sx = -1; sx <= 1; sx += 2) {
				for (int sy = -1; sy <= 1; sy += 2) {
					for (int sz = -1; sz <= 1; sz += 2) {
						pts.add(bone.transformPosition(new Vector3f(
							c[0] + sx * h[0],
							c[1] + sy * h[1],
							c[2] + sz * h[2]
						)));
					}
				}
			}
		}
		if (pts.isEmpty()) {
			float[] halfU = spec.mobility().hullHalfExtentsU();
			float hx = Math.max(0.5f, Math.abs(halfU[0]) * invU * 0.55f);
			float hz = Math.max(0.8f, Math.abs(halfU[2]) * invU * 0.48f);
			float y0 = 1.6f;
			float y1 = 2.4f;
			for (int sx = -1; sx <= 1; sx += 2) {
				for (int sz = -1; sz <= 1; sz += 2) {
					pts.add(new Vector3f(sx * hx, y0, sz * hz));
					pts.add(new Vector3f(sx * hx * 0.85f, y1, sz * hz * 0.9f));
				}
			}
		}
		return pts;
	}

	static Vector3f[] buildBarrelEndpoints(VehicleSpec spec, GeoModel geo, Map<String, Matrix4f> bones) {
		for (WeaponDef w : spec.weapons()) {
			if (w.role().hasBarrelRecoil()) {
				Matrix4f barrelBone = bones.get(w.parentBone());
				if (barrelBone != null) {
					float[] mp = w.muzzlePos();
					float breechZ = geo.findBone(w.parentBone())
						.map(b -> b.pivot()[2])
						.orElse(mp[2] + 64.0f);
					Vector3f muzzle = barrelBone.transformPosition(new Vector3f(mp[0], mp[1], mp[2]));
					Vector3f breech = barrelBone.transformPosition(new Vector3f(mp[0], mp[1], breechZ));
					return new Vector3f[] {breech, muzzle};
				}
				break;
			}
		}
		return null;
	}

	private static List<float[]> projectPoints(
		Quaternionf viewRot,
		List<Vector3f> pts,
		float midVx,
		float midVy,
		float scale,
		int width,
		int height
	) {
		List<float[]> out = new ArrayList<>(pts.size());
		for (Vector3f p : pts) {
			out.add(projectPoint(viewRot, p, midVx, midVy, scale, width, height));
		}
		return out;
	}

	/**
	 * Computes a clean 2D convex outer contour via Andrew's monotone chain (deduplicated).
	 */
	private static List<float[]> convexHull2d(List<float[]> pts) {
		if (pts.size() <= 3) {
			return pts;
		}
		List<float[]> sorted = new ArrayList<>(pts);
		sorted.sort((a, b) -> {
			int cmp = Float.compare(a[0], b[0]);
			return cmp != 0 ? cmp : Float.compare(a[1], b[1]);
		});

		List<float[]> lower = new ArrayList<>(sorted.size());
		for (float[] p : sorted) {
			while (lower.size() >= 2 && cross2d(lower.get(lower.size() - 2), lower.get(lower.size() - 1), p) <= 0.0f) {
				lower.remove(lower.size() - 1);
			}
			lower.add(p);
		}
		List<float[]> upper = new ArrayList<>(sorted.size());
		for (int i = sorted.size() - 1; i >= 0; i--) {
			float[] p = sorted.get(i);
			while (upper.size() >= 2 && cross2d(upper.get(upper.size() - 2), upper.get(upper.size() - 1), p) <= 0.0f) {
				upper.remove(upper.size() - 1);
			}
			upper.add(p);
		}
		lower.remove(lower.size() - 1);
		upper.remove(upper.size() - 1);
		lower.addAll(upper);
		return lower;
	}

	private static float cross2d(float[] o, float[] a, float[] b) {
		return (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
	}

	private static void appendPolygonEdges(List<float[]> poly, List<ProjectedSegment> out) {
		int n = poly.size();
		if (n < 2) {
			return;
		}
		for (int i = 0; i < n; i++) {
			float[] a = poly.get(i);
			float[] b = poly.get((i + 1) % n);
			if (Math.hypot(b[0] - a[0], b[1] - a[1]) >= 1.25f) {
				out.add(new ProjectedSegment(a[0], a[1], b[0], b[1]));
			}
		}
	}

	private static void rasterizePolygonSpans(
		List<float[]> poly,
		int width,
		int height,
		int argb,
		List<CutawaySpan> out
	) {
		int n = poly.size();
		if (n < 3) {
			return;
		}
		float minY = Float.POSITIVE_INFINITY;
		float maxY = Float.NEGATIVE_INFINITY;
		for (float[] p : poly) {
			minY = Math.min(minY, p[1]);
			maxY = Math.max(maxY, p[1]);
		}
		int yStart = Math.clamp((int) Math.floor(minY), 0, height - 1);
		int yEnd = Math.clamp((int) Math.ceil(maxY), 0, height - 1);
		for (int y = yStart; y <= yEnd; y += CUTAWAY_BAND_STEP_PX) {
			int y1 = Math.min(height, y + CUTAWAY_BAND_STEP_PX);
			float scanY = 0.5f * (y + y1);
			float minX = Float.POSITIVE_INFINITY;
			float maxX = Float.NEGATIVE_INFINITY;
			for (int i = 0; i < n; i++) {
				float[] a = poly.get(i);
				float[] b = poly.get((i + 1) % n);
				if ((a[1] <= scanY && b[1] > scanY) || (b[1] <= scanY && a[1] > scanY)) {
					float t = (scanY - a[1]) / (b[1] - a[1]);
					float ix = a[0] + t * (b[0] - a[0]);
					minX = Math.min(minX, ix);
					maxX = Math.max(maxX, ix);
				}
			}
			if (minX < maxX) {
				int lx = Math.clamp(Math.round(minX), 0, width);
				int rx = Math.clamp(Math.round(maxX), 0, width);
				if (rx > lx) {
					out.add(new CutawaySpan(lx, rx, y, y1, argb));
				}
			}
		}
	}

	private static int animatedDamageColor(DamageTier finalTier, float reveal) {
		if (reveal <= 0.01f) {
			return colorForTier(DamageTier.HEALTHY);
		}
		if (reveal >= 0.99f || finalTier == DamageTier.HEALTHY) {
			return colorForTier(finalTier);
		}
		if (finalTier == DamageTier.LIGHT_DAMAGE) {
			return lerpArgb(colorForTier(DamageTier.HEALTHY), colorForTier(DamageTier.LIGHT_DAMAGE), reveal);
		}
		if (finalTier == DamageTier.HEAVY_DAMAGE) {
			if (reveal < 0.5f) {
				return lerpArgb(colorForTier(DamageTier.HEALTHY), colorForTier(DamageTier.LIGHT_DAMAGE), reveal * 2.0f);
			}
			return lerpArgb(colorForTier(DamageTier.LIGHT_DAMAGE), colorForTier(DamageTier.HEAVY_DAMAGE), (reveal - 0.5f) * 2.0f);
		}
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
			return fullPath;
		}
		float internalProg = Math.clamp((ageSeconds - 0.14f) / 0.24f, 0.0f, 1.0f);
		if (internalProg <= 0.0f) {
			return List.of(fullPath.getFirst());
		}
		if (internalProg >= 1.0f) {
			return fullPath;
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

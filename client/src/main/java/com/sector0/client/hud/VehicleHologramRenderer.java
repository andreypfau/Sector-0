package com.sector0.client.hud;

import com.sector0.client.model.GeoModel;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.ChassisKind;
import com.sector0.client.model.VehicleSpec.DeployKind;
import com.sector0.client.model.VehicleSpec.ModuleDef;
import com.sector0.client.model.VehicleSpec.ModuleKind;
import com.sector0.client.model.VehicleSpec.VehicleClass;
import com.sector0.client.model.VehicleSpec.WheelDef;
import com.sector0.client.model.VehicleSpec.WheelSide;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.ModuleStatusEntry;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import org.joml.Matrix4f;
import org.joml.Vector3f;

/**
 * Ultra-fast War Thunder top-down cutaway tank status diagram built from {@link VehicleSpec}
 * and live turret yaw. Uses GPU 2D matrix rotation ({@code GuiGraphicsExtractor.pose()}) for the
 * turret, barrel, and turret modules — zero software scanline rasterization (&lt; 40 GUI draw calls).
 */
public final class VehicleHologramRenderer {
	public static final int DEFAULT_WIDTH = 84;
	public static final int DEFAULT_HEIGHT = 84;

	// Crisp high-contrast military cutaway palette (muted steel-slate when undamaged, vivid heat colors when hit).
	private static final int BACKDROP_OUTER_ARGB = 0x5A070C10;
	private static final int BACKDROP_INNER_ARGB = 0x7A0B1117;

	private static final int HULL_FILL_ARGB = 0x96141C22;
	private static final int HULL_NOSE_FILL_ARGB = 0xA81A242C;
	private static final int HULL_EDGE_ARGB = 0xCC7B92A0;

	private static final int TURRET_FILL_ARGB = 0xB81E2B35;
	private static final int TURRET_EDGE_ARGB = 0xE0A8C2D2;
	private static final int BARREL_FILL_ARGB = 0xECBFD4E0;
	private static final int BARREL_EDGE_ARGB = 0xFF425460;

	private static final int TRACK_UNDAMAGED_FILL = 0x783E505C;
	private static final int TRACK_UNDAMAGED_EDGE = 0xCC7B92A0;
	private static final int TIRE_UNDAMAGED_FILL = 0x9A389852;
	private static final int TIRE_UNDAMAGED_EDGE = 0xCC58C872;
	private static final int FCC_UNDAMAGED_FILL = 0x883A8EA8;
	private static final int JACK_DEPLOYED_FILL = 0xA83CA860;
	private static final int JACK_DEPLOYING_FILL = 0xC8D8A630;

	private static final int MOD_UNDAMAGED_FILL = 0x66586C7A;
	private static final int MOD_UNDAMAGED_CREW_FILL = 0x786A8090;
	private static final int MOD_UNDAMAGED_EDGE = 0x88303E48;

	private static final int MOD_LIGHT_FILL = 0xE8F0CE38;
	private static final int MOD_LIGHT_EDGE = 0xFFFFEB84;

	private static final int MOD_HEAVY_FILL = 0xF0F27A22;
	private static final int MOD_HEAVY_EDGE = 0xFFFFA860;

	private static final int MOD_DESTROYED_FILL = 0xEE341014;
	private static final int MOD_DESTROYED_EDGE = 0xFFE83838;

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

	/**
	 * Axis-aligned rectangle in either diagram space (hull/tracks) or turret-pivot local space (rotated on GPU).
	 */
	public record DiagramRect(
		int x0, int y0,
		int x1, int y1,
		int fillArgb,
		int edgeArgb,
		boolean drawOutline
	) {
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
		HealthTier rightTrackTier,
		float turretPivotX,
		float turretPivotY,
		float turretYawRad,
		boolean turretDetached,
		List<DiagramRect> hullLayerRects,
		List<DiagramRect> turretLayerRects
	) {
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

	public static int tireFillColor(HealthTier tier) {
		return tier == HealthTier.UNDAMAGED ? TIRE_UNDAMAGED_FILL : trackFillColor(tier);
	}

	public static int tireOutlineColor(HealthTier tier) {
		return tier == HealthTier.UNDAMAGED ? TIRE_UNDAMAGED_EDGE : trackOutlineColor(tier);
	}

	/**
	 * Pure-Java top-down cutaway projection entry point from explicit turret angles.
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
		return project(spec, geo, turretYawRad, turretPitchRad, moduleHealth, flags, 0, crewAliveMask, width, height);
	}

	/**
	 * Pure-Java top-down cutaway projection entry point with artillery/MLRS {@code extFlags}.
	 */
	public static ProjectedHologram project(
		VehicleSpec spec,
		GeoModel geo,
		float turretYawRad,
		float turretPitchRad,
		List<ModuleStatusEntry> moduleHealth,
		int flags,
		int extFlags,
		int crewAliveMask,
		int width,
		int height
	) {
		Objects.requireNonNull(spec, "spec");
		Objects.requireNonNull(geo, "geo");
		boolean detached = (flags & Sector0Flags.FLAG_TURRET_DETACHED) != 0;
		return buildTopDownCutaway(spec, geo, turretYawRad, detached, moduleHealth, flags, extFlags, crewAliveMask, width, height);
	}

	/**
	 * Projects the live top-down cutaway status diagram from already-solved hull-local bones.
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
		return project(spec, geo, hullBones, moduleHealth, flags, 0, crewAliveMask, width, height);
	}

	/**
	 * Projects the live top-down cutaway status diagram from already-solved hull-local bones with {@code extFlags}.
	 */
	public static ProjectedHologram project(
		VehicleSpec spec,
		GeoModel geo,
		Map<String, Matrix4f> hullBones,
		List<ModuleStatusEntry> moduleHealth,
		int flags,
		int extFlags,
		int crewAliveMask,
		int width,
		int height
	) {
		Objects.requireNonNull(spec, "spec");
		Objects.requireNonNull(geo, "geo");
		Objects.requireNonNull(hullBones, "hullBones");
		boolean detached = (flags & Sector0Flags.FLAG_TURRET_DETACHED) != 0;
		float turretYawRad = extractTurretYawRad(spec, hullBones);
		return buildTopDownCutaway(spec, geo, turretYawRad, detached, moduleHealth, flags, extFlags, crewAliveMask, width, height);
	}

	private static float extractTurretYawRad(VehicleSpec spec, Map<String, Matrix4f> hullBones) {
		Matrix4f yawBone = hullBones.get(spec.turret().yawBone());
		if (yawBone == null) {
			return 0.0f;
		}
		Vector3f fwd = yawBone.transformDirection(new Vector3f(0.0f, 0.0f, -1.0f));
		if (fwd.x * fwd.x + fwd.z * fwd.z < 1e-8f) {
			return 0.0f;
		}
		return (float) Math.atan2(-fwd.x, -fwd.z);
	}

	private static ProjectedHologram buildTopDownCutaway(
		VehicleSpec spec,
		GeoModel geo,
		float turretYawRad,
		boolean turretDetached,
		List<ModuleStatusEntry> moduleHealth,
		int flags,
		int extFlags,
		int crewAliveMask,
		int width,
		int height
	) {
		int safeW = Math.max(32, width);
		int safeH = Math.max(32, height);
		float invU = 1.0f / (Float.isFinite(spec.unitsPerMeter()) && spec.unitsPerMeter() > 0.0f ? spec.unitsPerMeter() : 16.0f);
		boolean wheeled = spec.chassisKind() == ChassisKind.WHEELED;
		boolean mlrs = spec.vehicleClass() == VehicleClass.MLRS;

		float[] halfU = spec.mobility().hullHalfExtentsU();
		float hx = Math.max(1.1f, Math.abs(halfU[0]) * invU);
		float hz = Math.max(2.0f, Math.abs(halfU[2]) * invU);

		float cx = safeW * 0.5f;
		float cy = safeH * 0.52f;
		float margin = 7.0f;
		float maxRadiusPx = Math.max(12.0f, Math.min(cx - margin, Math.min(cy - margin, safeH - margin - cy)));
		// Uniform top-down scale so hull + full 360-deg turret/barrel sweep always stay inside safe margin.
		float visualReachM = Math.max(hx + 0.6f, hz * 1.14f);
		float scale = maxRadiusPx / visualReachM;

		Map<String, ModuleStatusEntry> statusById = new HashMap<>();
		if (moduleHealth != null) {
			for (ModuleStatusEntry e : moduleHealth) {
				statusById.put(e.id(), e);
			}
		}

		List<ProjectedQuad> trackQuads = new ArrayList<>(wheeled ? 6 : 2);
		List<ProjectedQuad> hullQuads = new ArrayList<>(2);
		List<ProjectedQuad> moduleQuads = new ArrayList<>(14);
		List<ProjectedQuad> turretQuads = new ArrayList<>(3);
		List<ProjectedQuad> barrelQuads = new ArrayList<>(1);
		List<DiagramRect> hullLayerRects = new ArrayList<>(16);
		List<DiagramRect> turretLayerRects = new ArrayList<>(12);

		// 1. Crisp hull & running-gear silhouette (hull-forward UP = -Y).
		float hullInnerHw = wheeled
			? Math.clamp(hx * 0.54f * scale, 5.5f, Math.max(6.0f, maxRadiusPx * 0.36f))
			: Math.max(7.0f, hx * 0.66f * scale);
		float hullHh = Math.min(maxRadiusPx - 1.5f, Math.max(14.0f, hz * 0.90f * scale));
		float trackW = Math.clamp(hx * 0.28f * scale, 3.0f, 5.5f);
		float trackGap = 1.2f;

		int hullX0 = Math.round(cx - hullInnerHw);
		int hullX1 = Math.round(cx + hullInnerHw);
		int hullY0 = Math.round(cy - hullHh);
		int hullY1 = Math.round(cy + hullHh);

		HealthTier leftTrackTier;
		HealthTier rightTrackTier;
		if (wheeled) {
			leftTrackTier = HealthTier.UNDAMAGED;
			rightTrackTier = HealthTier.UNDAMAGED;
			List<WheelDef> wheels = spec.wheeled() != null ? spec.wheeled().wheels() : List.of();
			int tireW = Math.max(3, Math.round(Math.clamp(trackW, 3.0f, 4.5f)));
			if (!wheels.isEmpty()) {
				for (WheelDef wheel : wheels) {
					HealthTier tier = resolveModuleTier(
						wheel.moduleId(), ModuleKind.WHEEL_TIRE, false, statusById, flags, extFlags, crewAliveMask
					);
					if (wheel.side() == WheelSide.LEFT) {
						if (tier.ordinal() > leftTrackTier.ordinal()) leftTrackTier = tier;
					} else {
						if (tier.ordinal() > rightTrackTier.ordinal()) rightTrackTier = tier;
					}
					int tx0 = wheel.side() == WheelSide.LEFT
						? Math.max(2, hullX0 - 1 - tireW)
						: Math.min(safeW - 2 - tireW, hullX1 + 1);
					int tx1 = Math.min(safeW - 2, tx0 + tireW);
					float tireHh = Math.clamp(wheel.radiusU() * invU * scale * 0.85f, 3.0f, 5.0f);
					float wy = Math.clamp(cy + wheel.center()[2] * invU * scale, hullY0 + tireHh, hullY1 - tireHh);
					int ty0 = Math.max(2, Math.round(wy - tireHh));
					int ty1 = Math.min(safeH - 2, Math.max(ty0 + 4, Math.round(wy + tireHh)));
					int tFill = tireFillColor(tier);
					int tEdge = tireOutlineColor(tier);
					hullLayerRects.add(new DiagramRect(tx0, ty0, tx1, ty1, tFill, tEdge, true));
					trackQuads.add(axisQuad(tx0, ty0, tx1, ty1, 0.0f, tFill, tEdge, wheel.moduleId(), false));
				}
			} else {
				// Defensive 6x6 fallback if a wheeled spec omits explicit wheel entries.
				String[] fallbackIds = {
					"wheel_tire_fl", "wheel_tire_ml", "wheel_tire_rl",
					"wheel_tire_fr", "wheel_tire_mr", "wheel_tire_rr"
				};
				float[] yFracs = {-0.70f, 0.25f, 0.72f};
				for (int i = 0; i < 6; i++) {
					boolean left = i < 3;
					String mid = fallbackIds[i];
					HealthTier tier = resolveModuleTier(mid, ModuleKind.WHEEL_TIRE, false, statusById, flags, extFlags, crewAliveMask);
					int tx0 = left ? Math.max(2, hullX0 - 1 - tireW) : Math.min(safeW - 2 - tireW, hullX1 + 1);
					int tx1 = Math.min(safeW - 2, tx0 + tireW);
					float wy = cy + hullHh * yFracs[i % 3];
					int ty0 = Math.max(2, Math.round(wy - 3.5f));
					int ty1 = Math.min(safeH - 2, ty0 + 7);
					int tFill = tireFillColor(tier);
					int tEdge = tireOutlineColor(tier);
					hullLayerRects.add(new DiagramRect(tx0, ty0, tx1, ty1, tFill, tEdge, true));
					trackQuads.add(axisQuad(tx0, ty0, tx1, ty1, 0.0f, tFill, tEdge, mid, false));
				}
			}
		} else {
			leftTrackTier = resolveModuleTier("left_track", ModuleKind.TRANSMISSION, false, statusById, flags, extFlags, crewAliveMask);
			rightTrackTier = resolveModuleTier("right_track", ModuleKind.TRANSMISSION, false, statusById, flags, extFlags, crewAliveMask);
			float trackHh = hullHh * 0.94f;
			int leftTx0 = Math.round(cx - hullInnerHw - trackGap - trackW);
			int leftTx1 = Math.round(cx - hullInnerHw - trackGap);
			int rightTx0 = Math.round(cx + hullInnerHw + trackGap);
			int rightTx1 = Math.round(cx + hullInnerHw + trackGap + trackW);
			int trackY0 = Math.round(cy - trackHh);
			int trackY1 = Math.round(cy + trackHh);

			int lFill = trackFillColor(leftTrackTier);
			int lEdge = trackOutlineColor(leftTrackTier);
			int rFill = trackFillColor(rightTrackTier);
			int rEdge = trackOutlineColor(rightTrackTier);
			hullLayerRects.add(new DiagramRect(leftTx0, trackY0, leftTx1, trackY1, lFill, lEdge, true));
			hullLayerRects.add(new DiagramRect(rightTx0, trackY0, rightTx1, trackY1, rFill, rEdge, true));
			trackQuads.add(axisQuad(leftTx0, trackY0, leftTx1, trackY1, 0.0f, lFill, lEdge, "left_track", false));
			trackQuads.add(axisQuad(rightTx0, trackY0, rightTx1, trackY1, 0.0f, rFill, rEdge, "right_track", false));
		}

		// Main armored hull / truck chassis body + sloped glacis (or forward truck cab) highlight.
		int frontCapY1 = hullY0 + Math.max(5, Math.round(hullHh * (wheeled ? 0.56f : 0.24f)));
		hullLayerRects.add(new DiagramRect(hullX0, hullY0, hullX1, hullY1, HULL_FILL_ARGB, HULL_EDGE_ARGB, true));
		hullLayerRects.add(new DiagramRect(hullX0 + 1, hullY0 + 1, hullX1 - 1, Math.min(hullY1 - 1, frontCapY1), HULL_NOSE_FILL_ARGB, 0, false));
		hullQuads.add(axisQuad(hullX0, hullY0, hullX1, hullY1, 1.0f, HULL_FILL_ARGB, HULL_EDGE_ARGB, "hull_core", false));

		// Turret / launcher pivot (top-down center of traverse ring).
		float turretPivotZ = resolveTurretPivotZ(spec, geo, invU);
		float turretPivotX = cx;
		float pivotInset = Math.min(10.0f, Math.max(2.0f, (hullY1 - hullY0) * 0.28f));
		float turretPivotY = Math.clamp(cy + turretPivotZ * scale, hullY0 + pivotInset, hullY1 - pivotInset);

		int turretRootIdx = geo.boneIndex(spec.turret().yawBone());
		float cosRot = (float) Math.cos(-turretYawRad);
		float sinRot = (float) Math.sin(-turretYawRad);

		// 2. Internal Hull Modules (clearly separated inside hull/cab cutaway, plus rear spade / outrigger jacks).
		DeployKind deployKind = spec.deploy() != null ? spec.deploy().kind() : DeployKind.NONE;
		for (ModuleDef mod : spec.modules()) {
			if ("left_track".equals(mod.id()) || "right_track".equals(mod.id())
				|| mod.kind() == ModuleKind.WHEEL_TIRE) {
				continue;
			}
			boolean isTurret = isTurretBone(geo, mod.parentBone(), turretRootIdx);
			if (isTurret) {
				continue;
			}
			HealthTier tier = resolveModuleTier(mod.id(), mod.kind(), mod.blowoutPanel(), statusById, flags, extFlags, crewAliveMask);
			// Skip undamaged fuel tanks to keep hull diagram ultra-clean; show them immediately when hit!
			if (mod.kind() == ModuleKind.FUEL_TANK && tier == HealthTier.UNDAMAGED) {
				continue;
			}

			int fill = resolveCustomModuleFill(mod.kind(), tier, extFlags);
			int edge = moduleOutlineColor(tier);
			if (mod.kind() == ModuleKind.STABILIZER_JACK && deployKind == DeployKind.REAR_SPADE) {
				// Wide horizontal rear stabilizer spade bar on tracked SPGs (e.g. Msta-S).
				int sx0 = Math.max(hullX0 + 1, Math.round(cx - hullInnerHw * 0.78f));
				int sx1 = Math.min(hullX1 - 1, Math.round(cx + hullInnerHw * 0.78f));
				int sy1 = Math.min(safeH - 2, hullY1 + 2);
				int sy0 = Math.max(hullY0 + 1, sy1 - 3);
				hullLayerRects.add(new DiagramRect(sx0, sy0, sx1, sy1, fill, edge, true));
				moduleQuads.add(axisQuad(sx0, sy0, sx1, sy1, 2.1f, fill, edge, mod.id(), false));
				continue;
			}
			if (mod.kind() == ModuleKind.STABILIZER_JACK && deployKind == DeployKind.HYDRAULIC_OUTRIGGERS) {
				// Paired left + right rear hydraulic outrigger jack pads on 6x6 MLRS launchers.
				int padW = 4;
				int padH = 4;
				int oy1 = Math.min(safeH - 2, hullY1 - 1);
				int oy0 = Math.max(2, oy1 - padH);
				int lx0 = Math.max(2, hullX0 - padW);
				int lx1 = Math.min(safeW - 2, lx0 + padW);
				int rx1 = Math.min(safeW - 2, hullX1 + padW);
				int rx0 = Math.max(2, rx1 - padW);
				hullLayerRects.add(new DiagramRect(lx0, oy0, lx1, oy1, fill, edge, true));
				hullLayerRects.add(new DiagramRect(rx0, oy0, rx1, oy1, fill, edge, true));
				moduleQuads.add(axisQuad(lx0, oy0, lx1, oy1, 2.1f, fill, edge, mod.id(), false));
				continue;
			}

			float maxModHw = Math.max(1.5f, (hullX1 - hullX0) * 0.5f - 2.0f);
			float maxModHh = Math.max(1.5f, (hullY1 - hullY0) * 0.5f - 2.0f);
			float mx = cx - mod.center()[0] * invU * scale;
			float my = cy + mod.center()[2] * invU * scale;
			float mhw = Math.clamp(Math.abs(mod.halfExtents()[0]) * invU * scale * 0.80f, Math.min(2.0f, maxModHw), maxModHw);
			float mhh = Math.clamp(Math.abs(mod.halfExtents()[2]) * invU * scale * 0.72f, Math.min(2.0f, maxModHh), Math.min(6.0f, maxModHh));
			mx = Math.clamp(mx, hullX0 + 1.5f + mhw, hullX1 - 1.5f - mhw);
			my = Math.clamp(my, hullY0 + 1.5f + mhh, hullY1 - 1.5f - mhh);

			int rx0 = Math.round(mx - mhw);
			int ry0 = Math.round(my - mhh);
			int rx1 = Math.max(rx0 + 3, Math.round(mx + mhw));
			int ry1 = Math.max(ry0 + 3, Math.round(my + mhh));
			hullLayerRects.add(new DiagramRect(rx0, ry0, rx1, ry1, fill, edge, tier != HealthTier.UNDAMAGED || mod.kind() == ModuleKind.FIRE_CONTROL_COMPUTER));
			moduleQuads.add(axisQuad(rx0, ry0, rx1, ry1, 2.0f, fill, edge, mod.id(), false));
		}

		// 3. Live-Rotating Crisp Turret / Rocket-Pod Launcher & Mounted Modules (drawn inside ONE GPU rotate matrix).
		if (!turretDetached) {
			float maxSafeRadius = Math.max(
				5.0f,
				Math.min(
					Math.min(turretPivotX - 3.5f, safeW - 3.5f - turretPivotX),
					Math.min(turretPivotY - 3.5f, safeH - 3.5f - turretPivotY)
				)
			);
			float turretHw;
			float turretFront;
			float turretRear;

			if (mlrs) {
				turretHw = Math.min(Math.clamp(hullInnerHw * 0.86f, 5.5f, 8.5f), maxSafeRadius * 0.50f);
				turretFront = Math.min(Math.clamp(hullHh * 0.36f, 6.0f, 10.5f), maxSafeRadius * 0.72f);
				turretRear = Math.min(Math.clamp(hullHh * 0.44f, 7.0f, 12.0f), maxSafeRadius * 0.76f);

				int pX0 = Math.round(-turretHw);
				int pX1 = Math.round(turretHw);
				int pY0 = Math.round(-turretFront);
				int pY1 = Math.round(turretRear);
				turretLayerRects.add(new DiagramRect(pX0, pY0, pX1, pY1, TURRET_FILL_ARGB, TURRET_EDGE_ARGB, true));
				turretQuads.add(rotatedQuad(
					turretPivotX, turretPivotY, cosRot, sinRot,
					pX0, pY0, pX1, pY1, 3.0f, TURRET_FILL_ARGB, TURRET_EDGE_ARGB, "launcher_pod", true
				));

				// Forward rocket-pod aiming pointer strictly inside safe bounds at every yaw angle.
				float ptrTip = Math.min(maxSafeRadius, turretFront + 5.0f);
				int bX0 = -1;
				int bX1 = 2;
				int bY0 = Math.round(-ptrTip);
				int bY1 = pY0;
				turretLayerRects.add(new DiagramRect(bX0, bY0, bX1, bY1, BARREL_FILL_ARGB, 0, false));
				barrelQuads.add(rotatedQuad(
					turretPivotX, turretPivotY, cosRot, sinRot,
					bX0, bY0, bX1, bY1, 4.0f, BARREL_FILL_ARGB, BARREL_EDGE_ARGB, "launcher_dir", true
				));
			} else {
				turretHw = Math.min(Math.clamp(hullInnerHw * 0.92f, 6.5f, 10.5f), maxSafeRadius * 0.56f);
				turretFront = Math.min(Math.clamp(hullHh * 0.42f, 8.0f, 12.5f), maxSafeRadius * 0.72f);
				turretRear = Math.min(Math.clamp(hullHh * 0.66f, 11.0f, 18.0f), maxSafeRadius * 0.78f);
				float cheekHw = turretHw * 0.74f;

				// Rear bustle + main turret body + tapered front cheek wedge.
				int tBodyX0 = Math.round(-turretHw);
				int tBodyX1 = Math.round(turretHw);
				int tBodyY0 = Math.round(-turretFront * 0.65f);
				int tBodyY1 = Math.round(turretRear);
				turretLayerRects.add(new DiagramRect(tBodyX0, tBodyY0, tBodyX1, tBodyY1, TURRET_FILL_ARGB, TURRET_EDGE_ARGB, true));
				turretQuads.add(rotatedQuad(
					turretPivotX, turretPivotY, cosRot, sinRot,
					tBodyX0, tBodyY0, tBodyX1, tBodyY1, 3.0f, TURRET_FILL_ARGB, TURRET_EDGE_ARGB, "turret_body", true
				));

				int tCheekX0 = Math.round(-cheekHw);
				int tCheekX1 = Math.round(cheekHw);
				int tCheekY0 = Math.round(-turretFront);
				int tCheekY1 = tBodyY0 + 1;
				turretLayerRects.add(new DiagramRect(tCheekX0, tCheekY0, tCheekX1, tCheekY1, TURRET_FILL_ARGB, TURRET_EDGE_ARGB, true));
				turretQuads.add(rotatedQuad(
					turretPivotX, turretPivotY, cosRot, sinRot,
					tCheekX0, tCheekY0, tCheekX1, tCheekY1, 3.1f, TURRET_FILL_ARGB, TURRET_EDGE_ARGB, "turret_cheeks", true
				));

				// Crisp gun barrel guaranteed inside [6..w-6] x [6..h-6] for every yaw angle 0..360 deg.
				float maxSafeTip = Math.max(
					4.0f,
					Math.min(
						Math.min(turretPivotX - 6.5f, safeW - 6.5f - turretPivotX),
						Math.min(turretPivotY - 6.5f, safeH - 6.5f - turretPivotY)
					)
				);
				float minBarrelTip = Math.min(turretFront + 6.0f, maxSafeTip);
				float barrelTipLen = Math.clamp(hullHh * 1.12f, minBarrelTip, maxSafeTip);
				int bX0 = -1;
				int bX1 = 2;
				int bY0 = Math.round(-barrelTipLen);
				int bY1 = Math.round(-turretFront * 0.72f);
				// Dark sleeve + bright steel gun barrel core (2 crisp GPU quads).
				turretLayerRects.add(new DiagramRect(bX0 - 1, bY0, bX1 + 1, bY1, BARREL_EDGE_ARGB, 0, false));
				turretLayerRects.add(new DiagramRect(bX0, bY0, bX1, bY1, BARREL_FILL_ARGB, 0, false));
				barrelQuads.add(rotatedQuad(
					turretPivotX, turretPivotY, cosRot, sinRot,
					bX0, bY0, bX1, bY1, 4.0f, BARREL_FILL_ARGB, BARREL_EDGE_ARGB, "main_barrel", true
				));
			}

			// Internal turret / launcher modules in pivot-local space.
			for (ModuleDef mod : spec.modules()) {
				if ("left_track".equals(mod.id()) || "right_track".equals(mod.id())
					|| mod.kind() == ModuleKind.WHEEL_TIRE) {
					continue;
				}
				if (!isTurretBone(geo, mod.parentBone(), turretRootIdx)) {
					continue;
				}
				HealthTier tier = resolveModuleTier(mod.id(), mod.kind(), mod.blowoutPanel(), statusById, flags, extFlags, crewAliveMask);
				// Keep turret_drive compact or merged when undamaged so crew & breech stay crystal clear.
				if (mod.kind() == ModuleKind.TURRET_DRIVE && tier == HealthTier.UNDAMAGED) {
					continue;
				}
				float lx = -mod.center()[0] * invU * scale;
				float ly = (mod.center()[2] * invU - turretPivotZ) * scale;
				float lhw;
				float lhh;
				if (mod.kind() == ModuleKind.ROCKET_POD) {
					lx = 0.0f;
					ly = 0.5f * (turretRear - turretFront);
					lhw = Math.max(2.5f, turretHw - 1.8f);
					lhh = Math.max(3.0f, (turretFront + turretRear) * 0.5f - 1.8f);
				} else if (mod.kind() == ModuleKind.AMMO_RACK) {
					lhw = Math.clamp(turretHw - 2.2f, 3.0f, 7.0f);
					lhh = Math.clamp(Math.abs(mod.halfExtents()[2]) * invU * scale * 0.65f, 2.2f, 4.2f);
				} else if (mod.kind() == ModuleKind.TURRET_RING) {
					lhw = Math.clamp(turretHw * 0.42f, 2.5f, 4.0f);
					lhh = 2.0f;
				} else if (mod.kind() == ModuleKind.BREECH) {
					lhw = 2.0f;
					lhh = 3.2f;
				} else {
					// Crew pips (gunner, commander, loader) and FCC
					lhw = 2.0f;
					lhh = 2.0f;
				}
				float maxLhw = Math.max(1.5f, turretHw - 1.5f);
				float maxLhh = Math.max(1.5f, (turretFront + turretRear) * 0.5f - 1.5f);
				lhw = Math.min(lhw, maxLhw);
				lhh = Math.min(lhh, maxLhh);
				lx = Math.clamp(lx, -turretHw + 1.5f + lhw, turretHw - 1.5f - lhw);
				ly = Math.clamp(ly, -turretFront + 1.5f + lhh, turretRear - 1.5f - lhh);

				int fill = resolveCustomModuleFill(mod.kind(), tier, extFlags);
				int edge = moduleOutlineColor(tier);
				int rx0 = Math.round(lx - lhw);
				int ry0 = Math.round(ly - lhh);
				int rx1 = Math.max(rx0 + 3, Math.round(lx + lhw));
				int ry1 = Math.max(ry0 + 3, Math.round(ly + lhh));
				turretLayerRects.add(new DiagramRect(rx0, ry0, rx1, ry1, fill, edge, tier != HealthTier.UNDAMAGED || mod.kind() == ModuleKind.ROCKET_POD || mod.kind() == ModuleKind.FIRE_CONTROL_COMPUTER));
				moduleQuads.add(rotatedQuad(
					turretPivotX, turretPivotY, cosRot, sinRot,
					rx0, ry0, rx1, ry1, 3.5f, fill, edge, mod.id(), true
				));
			}
		}

		return new ProjectedHologram(
			safeW,
			safeH,
			List.copyOf(trackQuads),
			List.copyOf(hullQuads),
			List.copyOf(moduleQuads),
			List.copyOf(turretQuads),
			List.copyOf(barrelQuads),
			leftTrackTier,
			rightTrackTier,
			turretPivotX,
			turretPivotY,
			turretYawRad,
			turretDetached,
			List.copyOf(hullLayerRects),
			List.copyOf(turretLayerRects)
		);
	}

	/**
	 * Renders the ultra-fast top-down cutaway tank status diagram in &lt; 40 GPU draw calls
	 * (zero software scanlines, zero Bresenham loops).
	 */
	public static void render(GuiGraphicsExtractor gfx, ProjectedHologram hologram, int x0, int y0) {
		if (hologram == null) {
			return;
		}
		int w = hologram.width();
		int h = hologram.height();

		// Clean translucent chamfered backing pad (3 GPU quads, zero boxy frame).
		gfx.fill(x0 + 6, y0 + 2, x0 + w - 6, y0 + h - 2, BACKDROP_OUTER_ARGB);
		gfx.fill(x0 + 2, y0 + 6, x0 + w - 2, y0 + h - 6, BACKDROP_OUTER_ARGB);
		gfx.fill(x0 + 6, y0 + 6, x0 + w - 6, y0 + h - 6, BACKDROP_INNER_ARGB);

		// Axis-aligned hull cutaway, left/right tracks, and internal hull modules.
		for (DiagramRect r : hologram.hullLayerRects()) {
			if ((r.fillArgb() >>> 24) > 0) {
				gfx.fill(x0 + r.x0(), y0 + r.y0(), x0 + r.x1(), y0 + r.y1(), r.fillArgb());
			}
			if (r.drawOutline() && (r.edgeArgb() >>> 24) > 0) {
				gfx.outline(x0 + r.x0(), y0 + r.y0(), Math.max(1, r.x1() - r.x0()), Math.max(1, r.y1() - r.y0()), r.edgeArgb());
			}
		}

		// Live-rotating turret silhouette, barrel, and internal turret modules in a single GPU rotation transform.
		if (!hologram.turretDetached() && !hologram.turretLayerRects().isEmpty()) {
			gfx.pose().pushMatrix();
			gfx.pose().translate(x0 + hologram.turretPivotX(), y0 + hologram.turretPivotY());
			gfx.pose().rotate(-hologram.turretYawRad());
			for (DiagramRect r : hologram.turretLayerRects()) {
				if ((r.fillArgb() >>> 24) > 0) {
					gfx.fill(r.x0(), r.y0(), r.x1(), r.y1(), r.fillArgb());
				}
				if (r.drawOutline() && (r.edgeArgb() >>> 24) > 0) {
					gfx.outline(r.x0(), r.y0(), Math.max(1, r.x1() - r.x0()), Math.max(1, r.y1() - r.y0()), r.edgeArgb());
				}
			}
			gfx.pose().popMatrix();
		}
	}

	private static float resolveTurretPivotZ(VehicleSpec spec, GeoModel geo, float invU) {
		return geo.findBone(spec.turret().yawBone())
			.map(b -> b.pivot()[2] * invU)
			.orElse(-0.18f);
	}

	private static ProjectedQuad axisQuad(
		float x0, float y0, float x1, float y1,
		float depth, int fillArgb, int edgeArgb, String groupId, boolean turretMounted
	) {
		return new ProjectedQuad(x0, y0, x1, y0, x1, y1, x0, y1, depth, fillArgb, edgeArgb, groupId, turretMounted);
	}

	private static ProjectedQuad rotatedQuad(
		float px, float py,
		float cos, float sin,
		float lx0, float ly0, float lx1, float ly1,
		float depth, int fillArgb, int edgeArgb, String groupId, boolean turretMounted
	) {
		float x0 = px + lx0 * cos - ly0 * sin;
		float y0 = py + lx0 * sin + ly0 * cos;
		float x1 = px + lx1 * cos - ly0 * sin;
		float y1 = py + lx1 * sin + ly0 * cos;
		float x2 = px + lx1 * cos - ly1 * sin;
		float y2 = py + lx1 * sin + ly1 * cos;
		float x3 = px + lx0 * cos - ly1 * sin;
		float y3 = py + lx0 * sin + ly1 * cos;
		return new ProjectedQuad(x0, y0, x1, y1, x2, y2, x3, y3, depth, fillArgb, edgeArgb, groupId, turretMounted);
	}

	private static int resolveCustomModuleFill(ModuleKind kind, HealthTier tier, int extFlags) {
		if (tier != HealthTier.UNDAMAGED) {
			return moduleFillColor(tier, kind.isCrew());
		}
		if (kind == ModuleKind.FIRE_CONTROL_COMPUTER) {
			return FCC_UNDAMAGED_FILL;
		}
		if (kind == ModuleKind.STABILIZER_JACK) {
			if ((extFlags & Sector0Flags.EXT_FLAG_DEPLOYED) != 0) {
				return JACK_DEPLOYED_FILL;
			}
			if ((extFlags & (Sector0Flags.EXT_FLAG_DEPLOYING | Sector0Flags.EXT_FLAG_UNDEPLOYING)) != 0) {
				return JACK_DEPLOYING_FILL;
			}
		}
		return moduleFillColor(tier, kind.isCrew());
	}

	static HealthTier resolveModuleTier(
		String id,
		ModuleKind kind,
		boolean blowoutPanel,
		Map<String, ModuleStatusEntry> statusById,
		int flags,
		int crewAliveMask
	) {
		return resolveModuleTier(id, kind, blowoutPanel, statusById, flags, 0, crewAliveMask);
	}

	static HealthTier resolveModuleTier(
		String id,
		ModuleKind kind,
		boolean blowoutPanel,
		Map<String, ModuleStatusEntry> statusById,
		int flags,
		int extFlags,
		int crewAliveMask
	) {
		ModuleStatusEntry entry = statusById.get(id);
		String lowerId = id != null ? id.toLowerCase(Locale.ROOT) : "";
		boolean isRadiator = lowerId.contains("radiator");
		boolean isTrack = lowerId.contains("track");

		// Exclude radiator modules from FLAG_ENGINE_DISABLED knockout; only force DESTROYED when no explicit alive entry is present.
		if (kind == ModuleKind.ENGINE && !isRadiator && (flags & Sector0Flags.FLAG_ENGINE_DISABLED) != 0) {
			if (entry == null || entry.destroyed() || entry.hpRatio() <= 0.0f) {
				return HealthTier.DESTROYED;
			}
		}
		if (kind == ModuleKind.TRANSMISSION && !isTrack && (flags & Sector0Flags.FLAG_TRANSMISSION_DISABLED) != 0) {
			return HealthTier.DESTROYED;
		}
		if (kind == ModuleKind.BREECH && (flags & Sector0Flags.FLAG_BREECH_DISABLED) != 0) {
			return HealthTier.DESTROYED;
		}
		if ((kind == ModuleKind.TURRET_RING || kind == ModuleKind.TURRET_DRIVE)
			&& (flags & Sector0Flags.FLAG_TURRET_RING_DISABLED) != 0) {
			return HealthTier.DESTROYED;
		}
		if (kind == ModuleKind.AMMO_RACK && blowoutPanel && (flags & Sector0Flags.FLAG_BLOWOUT_VENTING) != 0) {
			return HealthTier.DESTROYED;
		}
		if (kind == ModuleKind.FIRE_CONTROL_COMPUTER && (extFlags & Sector0Flags.EXT_FLAG_FCC_DISABLED) != 0) {
			return HealthTier.DESTROYED;
		}
		if (kind == ModuleKind.STABILIZER_JACK && (extFlags & Sector0Flags.EXT_FLAG_JACK_DISABLED) != 0) {
			return HealthTier.DESTROYED;
		}
		if (kind == ModuleKind.ROCKET_POD && (extFlags & Sector0Flags.EXT_FLAG_POD_DISABLED) != 0) {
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
}

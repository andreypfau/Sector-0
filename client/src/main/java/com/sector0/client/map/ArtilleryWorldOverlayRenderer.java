package com.sector0.client.map;

import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.vertex.DefaultVertexFormat;
import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.blaze3d.vertex.VertexConsumer;
import com.mojang.renderpearl.api.pipeline.BlendFunction;
import com.mojang.renderpearl.api.pipeline.ColorTargetState;
import com.mojang.renderpearl.api.pipeline.CompareOp;
import com.mojang.renderpearl.api.pipeline.DepthStencilState;
import com.mojang.renderpearl.api.pipeline.PrimitiveTopology;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.map.ArtilleryMapScreen.BallisticArc3D;
import com.sector0.client.map.ArtilleryStrategicCamera.UavOverlayState;
import com.sector0.client.map.ArtilleryStrategicCamera.UavSharpTurnOverlay;
import com.sector0.client.map.SatelliteTileCache.CellSample;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.CabExclusionZoneDef;
import com.sector0.client.model.VehicleSpec.ShellDef;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.IndirectSolution;
import com.sector0.client.protocol.Sector0Messages.LaserSpotBlip;
import com.sector0.client.protocol.Sector0Messages.MapBlip;
import com.sector0.client.protocol.Sector0Messages.TacticalMapSnapshot;
import com.sector0.client.protocol.Sector0Messages.UavWaypointEntry;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.ClientWorldState.UavClientEntity;
import com.sector0.client.state.ClientWorldState.UavClientEntity.UavSnapshotBracket;
import com.sector0.client.state.ClientWorldState.UavLauncherClientState;
import com.sector0.client.state.VehicleClientEntity;
import com.sector0.client.uav.UavAssetRegistry;
import java.util.ArrayList;
import java.util.EnumMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.renderer.OrderedSubmitNodeCollector;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.oit.OitStage;
import net.minecraft.client.renderer.pipeline.RenderPipelines;
import net.minecraft.client.renderer.rendertype.RenderSetup;
import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.world.level.levelgen.Heightmap;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix4f;
import org.joml.Matrix4fc;

/**
 * Renders World-of-Tanks style 3D world-space artillery overlays directly over real Minecraft blocks:
 * glowing 3D ballistic trajectory arcs (with red 3D obstacle markers and ground shadows),
 * live shrinking 3D dispersion ovals draped onto real block surfaces, HIMARS multi-target beacons,
 * Grad area/creeping-line corridors, and hybrid distant 3D voxel prisms from {@link SatelliteTileCache}
 * for unloaded chunks beyond render distance.
 */
public final class ArtilleryWorldOverlayRenderer {
	private static final int ELLIPSE_SEGMENTS = 36;
	private static final int ZONE_SEGMENTS = 48;
	private static final int OVERLAY_ARC_CACHE_MAX = 16;
	private static final double SURFACE_LIFT_M = 0.08;
	private static final Map<String, BallisticArc3D> OVERLAY_ARC_CACHE = new LinkedHashMap<>(32, 0.75f, true) {
		@Override
		protected boolean removeEldestEntry(Map.Entry<String, BallisticArc3D> eldest) {
			return size() > OVERLAY_ARC_CACHE_MAX;
		}
	};

	private static final int COLOR_READY = 0xFF4BE365;
	private static final int COLOR_AMBER = 0xFFF2BE38;
	private static final int COLOR_DANGER = 0xFFE84242;
	private static final int COLOR_ACCENT = 0xFF56DCF2;
	private static final int COLOR_LASER = 0xFFFFE048;
	private static final int COLOR_EW_DOME = 0xFF6BA8FF;
	private static final int COLOR_SHADOW = 0x7A05080C;

	public record SkySegment(
		double x0, double y0, double z0,
		double x1, double y1, double z1,
		int argb,
		float halfWidthM,
		boolean dashed
	) {
	}

	public record GroundBeacon(
		double x, double groundY, double topY, double z,
		int argb,
		float ringRadiusM
	) {
	}

	public record SkyCircle(
		double cx, double skyY, double groundY, double cz,
		double radiusM,
		int argb,
		boolean dotted
	) {
	}

	public record SharpTurnMarker(
		int waypointIndex,
		double x, double skyY, double groundY, double z,
		float interiorAngleDeg,
		int argb
	) {
	}

	public record EwDomeOverlay(
		int jammerId,
		double cx, double groundY, double cz,
		double radiusM,
		int argb
	) {
	}

	public record UavBlipMarker(
		int blipId,
		int unitKind,
		double x, double y, double groundY, double z,
		boolean friendly,
		int argb
	) {
	}

	/**
	 * Geometry plan for 3D UAV routes, terrain anchors, orbit rings, sharp-turn alerts,
	 * friendly EW jammer domes, and spotted UAV/EW blips (also verified headlessly in tests).
	 */
	public record UavOverlayPlan(
		List<SkySegment> skySegments,
		List<GroundBeacon> beacons,
		List<SkyCircle> circles,
		List<SharpTurnMarker> sharpTurns,
		List<EwDomeOverlay> ewDomes,
		List<UavBlipMarker> blips
	) {
		public UavOverlayPlan {
			skySegments = skySegments != null ? List.copyOf(skySegments) : List.of();
			beacons = beacons != null ? List.copyOf(beacons) : List.of();
			circles = circles != null ? List.copyOf(circles) : List.of();
			sharpTurns = sharpTurns != null ? List.copyOf(sharpTurns) : List.of();
			ewDomes = ewDomes != null ? List.copyOf(ewDomes) : List.of();
			blips = blips != null ? List.copyOf(blips) : List.of();
		}

		public int skyRouteSegments() {
			return skySegments.size();
		}

		public int verticalBeacons() {
			return beacons.size();
		}

		public int orbitRings() {
			return circles.size();
		}

		public int sharpTurnMarkers() {
			return sharpTurns.size();
		}

		public int ewDomeRings() {
			return ewDomes.size();
		}

		public int uavBlipMarkers() {
			return blips.size();
		}

		public boolean isEmpty() {
			return skySegments.isEmpty()
				&& beacons.isEmpty()
				&& circles.isEmpty()
				&& sharpTurns.isEmpty()
				&& ewDomes.isEmpty()
				&& blips.isEmpty();
		}
	}

	private static final EnumMap<OitStage, RenderPipeline> TRANSLUCENT_OIT_PIPELINES = new EnumMap<>(OitStage.class);
	private static volatile RenderPipeline translucentClassicPipeline;
	private static volatile RenderType translucentOverlayQuads;

	private static final EnumMap<OitStage, RenderPipeline> ADDITIVE_OIT_PIPELINES = new EnumMap<>(OitStage.class);
	private static volatile RenderPipeline additiveClassicPipeline;
	private static volatile RenderType additiveGlowQuads;

	private ArtilleryWorldOverlayRenderer() {
	}

	/**
	 * Latches per-frame Reverse-Z projection &amp; view matrices on {@link ArtilleryStrategicCamera}
	 * independently of {@link ClientWorldState#localSeat()} so on-foot UAV screens work identically.
	 */
	public static boolean latchMatrices(
		ArtilleryStrategicCamera stratCam,
		CameraRenderState camState,
		int guiWidth,
		int guiHeight
	) {
		if (stratCam == null || !stratCam.isActive() || camState == null) {
			return false;
		}
		Vec3 cam = camState.pos;
		if (cam == null || camState.projectionMatrix == null || camState.viewRotationMatrix == null) {
			return false;
		}
		Matrix4f viewRotProj = new Matrix4f(camState.projectionMatrix).mul(camState.viewRotationMatrix);
		return latchMatrices(stratCam, cam.x, cam.y, cam.z, viewRotProj, guiWidth, guiHeight);
	}

	public static boolean latchMatrices(
		ArtilleryStrategicCamera stratCam,
		double camX,
		double camY,
		double camZ,
		Matrix4fc viewRotProj,
		int guiWidth,
		int guiHeight
	) {
		if (stratCam == null || !stratCam.isActive() || viewRotProj == null) {
			return false;
		}
		stratCam.updateFrameMatrices(camX, camY, camZ, viewRotProj, guiWidth, guiHeight);
		return stratCam.hasValidMatrices();
	}

	/**
	 * Public hook invoked from {@code Sector0WorldRenderer.renderWorld} each frame.
	 * Updates Reverse-Z matrices on {@link ArtilleryStrategicCamera#shared()} and submits all 3D world overlays.
	 */
	public static void render(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		CameraRenderState camState,
		ClientLevel level,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		SatelliteTileCache tileCache,
		int guiWidth,
		int guiHeight
	) {
		ArtilleryStrategicCamera stratCam = ArtilleryStrategicCamera.shared();
		if (!latchMatrices(stratCam, camState, guiWidth, guiHeight)
			|| poseStack == null || collector == null || worldState == null) {
			return;
		}
		Vec3 cam = camState.pos;
		long frameNs = Sector0WorldRenderer.frameTimeNs();
		List<EwJammerEntry> jammers = safeJammers();
		UavOverlayPlan uavPlan = buildUavOverlayPlan(stratCam, level, worldState, jammers, tileCache, frameNs);

		boolean renderedArtillery = renderArtilleryOverlays(
			poseStack, collector, cam, level, worldState, assets, tileCache, stratCam, frameNs
		);
		if (!uavPlan.isEmpty() || !renderedArtillery) {
			TacticalMapSnapshot snap = renderedArtillery ? null : worldState.latestTacticalMapSnapshot().orElse(null);
			renderUavAndEwOverlays(poseStack, collector, cam, level, tileCache, uavPlan, snap);
		}
	}

	private static List<EwJammerEntry> safeJammers() {
		try {
			return Sector0ClientMod.radioClientState().jammers();
		} catch (Throwable ignored) {
			return List.of();
		}
	}

	private static boolean renderArtilleryOverlays(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		Vec3 cam,
		ClientLevel level,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		SatelliteTileCache tileCache,
		ArtilleryStrategicCamera stratCam,
		long frameNs
	) {
		SeatBinding seat = worldState.localSeat().orElse(null);
		if (seat == null || assets == null) {
			return false;
		}
		VehicleClientEntity ownVeh = worldState.vehicle(seat.vehicleId()).orElse(null);
		if (ownVeh == null || ownVeh.isKnockedOut()) {
			return false;
		}
		final VehicleAssets va;
		try {
			va = assets.get(ownVeh.specId());
		} catch (RuntimeException ignored) {
			return false;
		}
		VehicleSpec spec = va.spec();
		if (spec.indirectFire() == null) {
			return false;
		}

		VehicleState st = ownVeh.currState();
		InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePoseNs(ownVeh, va, frameNs);
		double[] muzzle = resolveMuzzleWorld(interp, spec, st);
		ShellDef shell = ArtilleryMapScreen.activePrimaryShell(spec, st);
		IndirectSolution sol = worldState.latestIndirectSolution()
			.filter(s -> s.vehicleId() == ownVeh.vehicleId())
			.orElse(null);

		double[] aimTarget = stratCam.effectiveAimTarget();
		int fireMode = stratCam.fireMode();
		int arc = stratCam.arc();
		int chargeIndex = stratCam.chargeIndex();
		double[] targetA = stratCam.targetA();
		double[] targetB = stratCam.targetB();
		List<double[]> extraTargets = stratCam.extraTargets();

		boolean fccDisabled = (st.extFlags() & Sector0Flags.EXT_FLAG_FCC_DISABLED) != 0;
		boolean blocked = sol != null && sol.obstacleHit().isPresent();
		boolean undeployed = sol != null && !sol.feasible() && sol.rejectReason() == ArtilleryMapScreen.REJECT_NOT_DEPLOYED;
		boolean feasible = sol != null && sol.feasible();
		boolean barrelReady = isBarrelReady(st, sol);
		float aimBloom = stratCam.effectiveAimBloom(st, sol);

		int primaryColor;
		if (fccDisabled || blocked || (sol != null && !sol.feasible() && !undeployed)) {
			primaryColor = COLOR_DANGER;
		} else if (feasible && barrelReady && aimBloom <= 1.15f && st.reloadProgress() >= 0.99f) {
			primaryColor = COLOR_READY;
		} else {
			primaryColor = COLOR_AMBER;
		}

		List<BallisticArc3D> arcsToDraw = new ArrayList<>(6);
		List<Integer> arcColors = new ArrayList<>(6);
		List<double[]> arcObstacles = new ArrayList<>(6);
		List<double[]> pinLocations = new ArrayList<>(6);
		List<Integer> pinColors = new ArrayList<>(6);

		if (fireMode == ArtilleryMapScreen.MODE_MLRS_MULTI_TARGET && targetA != null) {
			List<double[]> allPins = new ArrayList<>(1 + extraTargets.size());
			allPins.add(targetA);
			allPins.addAll(extraTargets);
			for (int i = 0; i < allPins.size(); i++) {
				double[] pt = allPins.get(i);
				BallisticArc3D arc3d = (i == 0)
					? resolveArc(muzzle, pt, spec, shell, sol, arc, chargeIndex)
					: resolveLocalPreviewArcCached(muzzle, pt, spec, shell, arc, chargeIndex, 40);
				int col = (i == 0) ? primaryColor : (arc3d.solved() ? COLOR_ACCENT : COLOR_DANGER);
				arcsToDraw.add(arc3d);
				arcColors.add(col);
				arcObstacles.add(i == 0 && blocked ? sol.obstacleHit().orElse(null) : null);
				pinLocations.add(pt);
				pinColors.add(col);
			}
		} else if (aimTarget != null) {
			BallisticArc3D primaryArc = resolveArc(muzzle, aimTarget, spec, shell, sol, arc, chargeIndex);
			arcsToDraw.add(primaryArc);
			arcColors.add(primaryColor);
			arcObstacles.add(blocked ? sol.obstacleHit().orElse(null) : null);
			if (fireMode == ArtilleryMapScreen.MODE_MLRS_CREEPING_LINE && targetA != null) {
				pinLocations.add(targetA);
				pinColors.add(COLOR_ACCENT);
				if (targetB != null) {
					BallisticArc3D arcB = resolveLocalPreviewArcCached(muzzle, targetB, spec, shell, arc, chargeIndex, 36);
					arcsToDraw.add(arcB);
					arcColors.add(COLOR_AMBER);
					arcObstacles.add(null);
					pinLocations.add(targetB);
					pinColors.add(COLOR_AMBER);
				}
			}
		}

		// Precompute ground-draped dispersion oval around live aim target.
		double[] ovalCenter = aimTarget;
		double ovalLongM = 6.0;
		double ovalLatM = 6.0;
		double fireAzRad = 0.0;
		if (ovalCenter != null) {
			double distM = Math.hypot(ovalCenter[0] - muzzle[0], ovalCenter[2] - muzzle[2]);
			double[] axes = computeDispersionOvalAxes(sol, distM, aimBloom);
			ovalLongM = axes[0];
			ovalLatM = axes[1];
			fireAzRad = Math.atan2(ovalCenter[2] - muzzle[2], ovalCenter[0] - muzzle[0]);
		}

		TacticalMapSnapshot snap = worldState.latestTacticalMapSnapshot().orElse(null);
		CabExclusionZoneDef cabZone = spec.indirectFire().cabExclusionZone();
		OrderedSubmitNodeCollector overlayOrder = collector.order(2);

		final double camX = cam.x;
		final double camY = cam.y;
		final double camZ = cam.z;
		final double[] finalOvalCenter = ovalCenter;
		final double finalOvalLong = ovalLongM;
		final double finalOvalLat = ovalLatM;
		final double finalAzRad = fireAzRad;
		final int finalPrimaryColor = primaryColor;
		final float zoneRadius = stratCam.zoneRadiusM();
		final boolean deployed = (st.extFlags() & Sector0Flags.EXT_FLAG_DEPLOYED) != 0;
		final float[] gradAreaRadii = computeGradAreaRadii(zoneRadius, spec, deployed, aimBloom);
		final float gradFinalRadiusM = gradAreaRadii[0];
		final float gradLiveRadiusM = gradAreaRadii[1];
		final boolean gradConverged = stratCam.convergencePercent(st, sol) >= 98;
		final long[] targetPlacedNs = stratCam.targetPlacedNs();
		final float aimSettleTimeS = spec.indirectFire().aimSettleTimeS() > 0.25f
			? spec.indirectFire().aimSettleTimeS()
			: 2.0f;
		final long nowNs = System.nanoTime();
		final float[] himarsPinRadii = new float[pinLocations.size()];
		final boolean[] himarsPinConverged = new boolean[pinLocations.size()];
		if (fireMode == ArtilleryMapScreen.MODE_MLRS_MULTI_TARGET) {
			for (int i = 0; i < pinLocations.size(); i++) {
				long placed = i < targetPlacedNs.length ? targetPlacedNs[i] : 0L;
				long elapsedNs = placed > 0L ? Math.max(0L, nowNs - placed) : Long.MAX_VALUE / 2;
				float pinBloom = ArtilleryStrategicCamera.himarsPinBloom(elapsedNs, aimSettleTimeS);
				himarsPinRadii[i] = ArtilleryStrategicCamera.himarsPinCepRadiusM(pinBloom);
				himarsPinConverged[i] = ArtilleryStrategicCamera.himarsPinConvergencePercent(pinBloom) >= 98;
			}
		}

		// 1. Translucent pass: ground shadows under arcs, dispersion/convergence halos, Grad corridor, cab exclusion wedge.
		overlayOrder.submitCustomGeometry(poseStack, translucentOverlayQuads(), (pose, vc) -> {
			Matrix4f mat = pose.pose();
			// Ground shadows beneath ballistic arcs
			for (BallisticArc3D arc3d : arcsToDraw) {
				emitArcGroundShadow(mat, vc, camX, camY, camZ, level, tileCache, arc3d);
			}
			// Cab exclusion hazard wedge on real terrain in front of truck cab
			if (cabZone != null && cabZone.yawHalfDeg() > 0.0f) {
				emitCabExclusionWedge(mat, vc, camX, camY, camZ, level, tileCache, st, cabZone);
			}
			// Soft translucent halo beneath aiming/convergence ring
			if (finalOvalCenter != null) {
				if (fireMode == ArtilleryMapScreen.MODE_MLRS_AREA) {
					int gradHaloCol = gradConverged ? COLOR_READY : COLOR_AMBER;
					emitDrapedEllipse(
						mat, vc, camX, camY, camZ, level, tileCache,
						finalOvalCenter[0], finalOvalCenter[1], finalOvalCenter[2],
						gradLiveRadiusM, gradLiveRadiusM, 0.0,
						ZONE_SEGMENTS, false, 0.42f, withAlpha(gradHaloCol, 0.26f)
					);
				} else if (fireMode != ArtilleryMapScreen.MODE_MLRS_MULTI_TARGET || targetA == null) {
					emitDrapedEllipse(
						mat, vc, camX, camY, camZ, level, tileCache,
						finalOvalCenter[0], finalOvalCenter[1], finalOvalCenter[2],
						finalOvalLong, finalOvalLat, finalAzRad,
						ELLIPSE_SEGMENTS, false, 0.34f, withAlpha(finalPrimaryColor, 0.28f)
					);
				}
			}
			// Per-pin translucent convergence halo for HIMARS multi-target pins
			if (fireMode == ArtilleryMapScreen.MODE_MLRS_MULTI_TARGET) {
				for (int i = 0; i < pinLocations.size(); i++) {
					double[] pt = pinLocations.get(i);
					int haloCol = himarsPinConverged[i] ? COLOR_READY : COLOR_AMBER;
					emitDrapedEllipse(
						mat, vc, camX, camY, camZ, level, tileCache,
						pt[0], pt[1], pt[2],
						himarsPinRadii[i], himarsPinRadii[i], 0.0,
						28, false, 0.28f, withAlpha(haloCol, 0.24f)
					);
				}
			}
			// Grad creeping line corridor ribbon A -> B
			if (fireMode == ArtilleryMapScreen.MODE_MLRS_CREEPING_LINE && targetA != null && targetB != null) {
				emitCreepingCorridor(mat, vc, camX, camY, camZ, level, tileCache, targetA, targetB, withAlpha(COLOR_AMBER, 0.34f));
			}
		});

		// 2. Additive glow pass: glowing 3D ballistic arcs, red 3D obstacle X, crisp WoT aiming/convergence rings,
		// central impact crosshair, Grad area/corridor edges, HIMARS per-pin GPS & convergence rings, allied laser spots.
		overlayOrder.submitCustomGeometry(poseStack, additiveGlowQuads(), (pose, vc) -> {
			Matrix4f mat = pose.pose();
			for (int i = 0; i < arcsToDraw.size(); i++) {
				emitGlowingBallisticArc(
					mat, vc, camX, camY, camZ, muzzle, arcsToDraw.get(i),
					arcColors.get(i), arcObstacles.get(i)
				);
			}
			// Crisp World-of-Tanks shrinking 3D aiming / convergence ring + central impact crosshair
			if (finalOvalCenter != null) {
				if (fireMode == ArtilleryMapScreen.MODE_MLRS_AREA) {
					int innerCol = gradConverged ? COLOR_READY : COLOR_ACCENT;
					int outerCol = gradConverged ? COLOR_READY : COLOR_AMBER;
					// Inner final impact circle (exact boundary at 100% convergence)
					emitDrapedEllipse(
						mat, vc, camX, camY, camZ, level, tileCache,
						finalOvalCenter[0], finalOvalCenter[1], finalOvalCenter[2],
						gradFinalRadiusM, gradFinalRadiusM, 0.0,
						ZONE_SEGMENTS, false, 0.26f, withAlpha(innerCol, 0.92f)
					);
					// Outer live convergence ring shrinking onto finalAreaRadiusM
					emitDrapedEllipse(
						mat, vc, camX, camY, camZ, level, tileCache,
						finalOvalCenter[0], finalOvalCenter[1], finalOvalCenter[2],
						gradLiveRadiusM, gradLiveRadiusM, 0.0,
						ZONE_SEGMENTS, true, 0.32f, withAlpha(outerCol, 0.95f)
					);
				} else if (fireMode != ArtilleryMapScreen.MODE_MLRS_MULTI_TARGET || targetA == null) {
					emitDrapedEllipse(
						mat, vc, camX, camY, camZ, level, tileCache,
						finalOvalCenter[0], finalOvalCenter[1], finalOvalCenter[2],
						finalOvalLong, finalOvalLat, finalAzRad,
						ELLIPSE_SEGMENTS, true, 0.22f, withAlpha(finalPrimaryColor, 0.95f)
					);
				}
				emitImpactCrosshairPip(
					mat, vc, camX, camY, camZ, level, tileCache,
					finalOvalCenter[0], finalOvalCenter[1], finalOvalCenter[2],
					finalPrimaryColor
				);
			}
			// HIMARS multi-target per-pin GPS + convergence rings & beacons / Grad A & B beacons
			for (int i = 0; i < pinLocations.size(); i++) {
				double[] pt = pinLocations.get(i);
				int col = pinColors.get(i);
				double py = sampleWorldSurfaceY(level, tileCache, pt[0], pt[2], pt[1]);
				if (fireMode == ArtilleryMapScreen.MODE_MLRS_MULTI_TARGET) {
					boolean pinReady = himarsPinConverged[i];
					int innerCol = pinReady ? COLOR_READY : COLOR_ACCENT;
					int outerCol = pinReady ? COLOR_READY : COLOR_AMBER;
					// Tight inner GPS CEP target circle (1.6 m)
					emitDrapedEllipse(
						mat, vc, camX, camY, camZ, level, tileCache,
						pt[0], py, pt[2],
						ArtilleryStrategicCamera.HIMARS_GPS_CEP_MIN_M,
						ArtilleryStrategicCamera.HIMARS_GPS_CEP_MIN_M,
						0.0,
						24, false, 0.14f, withAlpha(innerCol, 0.95f)
					);
					// Shrinking outer per-pin convergence ring (17.8 m -> 1.6 m)
					emitDrapedEllipse(
						mat, vc, camX, camY, camZ, level, tileCache,
						pt[0], py, pt[2],
						himarsPinRadii[i], himarsPinRadii[i], 0.0,
						32, true, 0.22f, withAlpha(outerCol, 0.92f)
					);
					emitVerticalBeacon(mat, vc, camX, camY, camZ, pt[0], py, pt[2], 9.0, outerCol);
				} else {
					emitVerticalBeacon(mat, vc, camX, camY, camZ, pt[0], py, pt[2], 9.0, col);
				}
			}
			// Creeping line center spine
			if (fireMode == ArtilleryMapScreen.MODE_MLRS_CREEPING_LINE && targetA != null && targetB != null) {
				emitCreepingSpine(mat, vc, camX, camY, camZ, level, tileCache, targetA, targetB, COLOR_AMBER);
			}
			// Allied laser designator spots
			if (snap != null) {
				emitLaserSpots(mat, vc, camX, camY, camZ, level, tileCache, snap);
			}
		});
		return true;
	}

	private static void emitLaserSpots(
		Matrix4f mat,
		VertexConsumer vc,
		double camX,
		double camY,
		double camZ,
		ClientLevel level,
		SatelliteTileCache tileCache,
		TacticalMapSnapshot snap
	) {
		for (LaserSpotBlip laser : snap.laserSpots()) {
			if (laser.remainingS() <= 0.0f) {
				continue;
			}
			double lx = laser.pos()[0];
			double lz = laser.pos()[2];
			double ly = sampleWorldSurfaceY(level, tileCache, lx, lz, laser.pos()[1]);
			emitDrapedEllipse(
				mat, vc, camX, camY, camZ, level, tileCache,
				lx, ly, lz, 4.5, 4.5, 0.0, 20, true, 0.16f, withAlpha(COLOR_LASER, 0.90f)
			);
			emitVerticalBeacon(mat, vc, camX, camY, camZ, lx, ly, lz, 7.0, COLOR_LASER);
		}
	}

	/**
	 * Builds the 3D overlay geometry plan for active UAV route planning, friendly airborne UAVs,
	 * active friendly EW domes (strictly filtered by team to never leak enemy domes),
	 * launchers, and {@code UNIT_KIND 4/5/6} tactical blips.
	 */
	public static UavOverlayPlan buildUavOverlayPlan(
		ArtilleryStrategicCamera stratCam,
		ClientLevel level,
		ClientWorldState worldState,
		List<EwJammerEntry> jammers,
		SatelliteTileCache tileCache,
		long frameNs
	) {
		List<SkySegment> skySegments = new ArrayList<>();
		List<GroundBeacon> beacons = new ArrayList<>();
		List<SkyCircle> circles = new ArrayList<>();
		List<SharpTurnMarker> sharpTurns = new ArrayList<>();
		List<EwDomeOverlay> ewDomes = new ArrayList<>();
		List<UavBlipMarker> blips = new ArrayList<>();

		int localTeam = resolveLocalTeamId(worldState);
		double defaultFallbackY = stratCam != null ? stratCam.focusY() : SatelliteTileCache.DEFAULT_UNLOADED_Y;

		// 1. Active UavMissionScreen planning route (origin -> WP1..WPn -> TGT + orbit + sharp-turn alerts).
		UavOverlayState planned = stratCam != null ? stratCam.uavOverlay().orElse(null) : null;
		if (planned != null && planned.active()) {
			boolean recon = UavAssetRegistry.ID_RQ20_PUMA.equals(planned.uavSpecId());
			int routeCol = recon ? COLOR_ACCENT : COLOR_READY;
			int tgtCol = planned.terminalMode() == 1 ? COLOR_AMBER : COLOR_DANGER;
			double[] originPos = planned.originPos();
			List<UavWaypointEntry> wps = planned.waypoints();
			double[] targetPos = planned.targetPos();
			double fbY = originPos != null ? originPos[1] : defaultFallbackY;

			double prevX = Double.NaN;
			double prevSkyY = Double.NaN;
			double prevZ = Double.NaN;
			if (originPos != null) {
				double ogY = sampleWorldSurfaceY(level, tileCache, originPos[0], originPos[2], originPos[1]);
				prevX = originPos[0];
				prevSkyY = ogY + 3.0;
				prevZ = originPos[2];
			}

			for (int i = 0; i < wps.size(); i++) {
				UavWaypointEntry wp = wps.get(i);
				double gY = sampleWorldSurfaceY(level, tileCache, wp.x(), wp.z(), fbY);
				double skyY = gY + wp.cruiseAltM();
				boolean selected = i == planned.selectedWaypointIndex();
				int nodeCol = selected ? COLOR_AMBER : routeCol;
				beacons.add(new GroundBeacon(wp.x(), gY, skyY, wp.z(), nodeCol, selected ? 5.0f : 3.2f));
				if (Double.isFinite(prevX)) {
					skySegments.add(new SkySegment(
						prevX, prevSkyY, prevZ,
						wp.x(), skyY, wp.z(),
						routeCol, selected ? 0.36f : 0.28f, false
					));
				}
				prevX = wp.x();
				prevSkyY = skyY;
				prevZ = wp.z();
			}

			if (targetPos != null) {
				double tgY = sampleWorldSurfaceY(level, tileCache, targetPos[0], targetPos[2], targetPos[1]);
				double tgtSkyY = tgY + planned.defaultCruiseAltM();
				beacons.add(new GroundBeacon(targetPos[0], tgY, tgtSkyY, targetPos[2], tgtCol, 5.5f));
				if (Double.isFinite(prevX)) {
					skySegments.add(new SkySegment(
						prevX, prevSkyY, prevZ,
						targetPos[0], tgtSkyY, targetPos[2],
						tgtCol, 0.34f, false
					));
				}
				if (planned.terminalMode() == 1 && planned.orbitRadiusM() > 1.0f) {
					circles.add(new SkyCircle(
						targetPos[0], tgtSkyY, tgY, targetPos[2],
						planned.orbitRadiusM(), tgtCol, false
					));
				}
				if (!recon && planned.terminalMode() == 0) {
					// Steep dive indicator line from terminal entry altitude down to impact point.
					skySegments.add(new SkySegment(
						targetPos[0], tgtSkyY, targetPos[2],
						targetPos[0], tgY + 0.5, targetPos[2],
						COLOR_DANGER, 0.24f, true
					));
				}
			}

			for (UavSharpTurnOverlay stTurn : planned.sharpTurns()) {
				double gY = sampleWorldSurfaceY(level, tileCache, stTurn.x(), stTurn.z(), fbY);
				double skyY = gY + stTurn.cruiseAltM();
				sharpTurns.add(new SharpTurnMarker(
					stTurn.waypointIndex(), stTurn.x(), skyY, gY, stTurn.z(),
					stTurn.interiorAngleDeg(), COLOR_AMBER
				));
			}
		}

		// 2. Friendly UAV launchers & airborne friendly UAVs (never enemy ClientWorldState UAVs!).
		if (worldState != null) {
			for (UavLauncherClientState launcher : worldState.uavLaunchers()) {
				if (launcher.teamId() != localTeam || launcher.state() == UavLauncherClientState.STATE_DESPAWNED) {
					continue;
				}
				double[] pos = launcher.pos();
				double gY = sampleWorldSurfaceY(level, tileCache, pos[0], pos[2], pos[1]);
				int lCol = switch (launcher.state()) {
					case UavLauncherClientState.STATE_ARMED -> COLOR_READY;
					case UavLauncherClientState.STATE_EMPTY -> COLOR_DANGER;
					default -> COLOR_AMBER;
				};
				beacons.add(new GroundBeacon(pos[0], gY, gY + 9.0, pos[2], lCol, 4.0f));
			}

			for (UavClientEntity uav : worldState.activeUavs()) {
				if (uav.teamId() != localTeam) {
					continue;
				}
				double[] uavPos = resolveUavPosAtFrameNs(uav, frameNs);
				double ugY = sampleWorldSurfaceY(level, tileCache, uavPos[0], uavPos[2], defaultFallbackY);
				boolean recon = UavAssetRegistry.ID_RQ20_PUMA.equals(uav.specId());
				int uCol = recon ? COLOR_ACCENT : COLOR_AMBER;
				beacons.add(new GroundBeacon(uavPos[0], ugY, uavPos[1], uavPos[2], uCol, 3.0f));

				double prevX = uavPos[0];
				double prevY = uavPos[1];
				double prevZ = uavPos[2];
				for (UavWaypointEntry wp : uav.waypoints()) {
					double wy = sampleWorldSurfaceY(level, tileCache, wp.x(), wp.z(), defaultFallbackY) + wp.cruiseAltM();
					skySegments.add(new SkySegment(prevX, prevY, prevZ, wp.x(), wy, wp.z(), uCol, 0.20f, true));
					prevX = wp.x();
					prevY = wy;
					prevZ = wp.z();
				}
				double[] tPos = uav.targetPos();
				boolean fixedWing = UavAssetRegistry.ID_SHAHED_136.equals(uav.specId())
					|| UavAssetRegistry.ID_LANCET_3.equals(uav.specId())
					|| UavAssetRegistry.ID_RQ20_PUMA.equals(uav.specId())
					|| !uav.waypoints().isEmpty()
					|| uav.orbitRadiusM() > 1.0f;
				if (fixedWing && tPos != null && (tPos[0] != 0.0 || tPos[1] != 0.0 || tPos[2] != 0.0)) {
					double tgY = sampleWorldSurfaceY(level, tileCache, tPos[0], tPos[2], tPos[1]);
					double tSkyY = tgY + (recon ? 165.0 : 90.0);
					skySegments.add(new SkySegment(prevX, prevY, prevZ, tPos[0], tSkyY, tPos[2], uCol, 0.22f, true));
					if (uav.terminalMode() == 1 && uav.orbitRadiusM() > 1.0f) {
						circles.add(new SkyCircle(tPos[0], tSkyY, tgY, tPos[2], uav.orbitRadiusM(), uCol, true));
					}
				}
			}
		}

		// 3. Friendly active EW jammer 3D hemisphere domes (strict team filter to avoid leaking enemy EW!).
		if (jammers != null) {
			for (EwJammerEntry jammer : jammers) {
				if (jammer.teamId() != localTeam
					|| !jammer.active()
					|| jammer.justDestroyed()
					|| jammer.hpRatio() <= 0.0f
					|| jammer.radiusM() <= 1.0f) {
					continue;
				}
				double[] pos = jammer.pos();
				double gY = sampleWorldSurfaceY(level, tileCache, pos[0], pos[2], pos[1]);
				ewDomes.add(new EwDomeOverlay(jammer.jammerId(), pos[0], gY, pos[2], jammer.radiusM(), COLOR_EW_DOME));
			}
		}

		// 4. Anti-radar UAV/EW blips (UNIT_KIND 4, 5, 6) + actively spotted ground vehicles (UNIT_KIND 0..3).
		if (worldState != null) {
			TacticalMapSnapshot snap = worldState.latestTacticalMapSnapshot().orElse(null);
			if (snap != null) {
				for (MapBlip blip : snap.blips()) {
					int kind = blip.unitKind();
					if (kind != ArtilleryMapScreen.UNIT_KIND_RECON_UAV
						&& kind != ArtilleryMapScreen.UNIT_KIND_LOITERING_UAV
						&& kind != ArtilleryMapScreen.UNIT_KIND_EW_JAMMER) {
						continue;
					}
					boolean friendly = blip.team() == localTeam;
					if (!friendly && blip.remainingS() <= 0.0f) {
						continue;
					}
					double[] bp = blip.pos();
					double gY = sampleWorldSurfaceY(level, tileCache, bp[0], bp[2], bp[1]);
					double mY = Double.isFinite(bp[1]) ? bp[1] : gY;
					int col = !friendly
						? COLOR_DANGER
						: (kind == ArtilleryMapScreen.UNIT_KIND_EW_JAMMER
							? COLOR_EW_DOME
							: (kind == ArtilleryMapScreen.UNIT_KIND_RECON_UAV ? COLOR_ACCENT : COLOR_READY));
					blips.add(new UavBlipMarker(blip.id(), kind, bp[0], mY, gY, bp[2], friendly, col));
				}
			}
			blips.addAll(collectSpottedGroundTargetBlips(level, worldState, tileCache));
		}

		return new UavOverlayPlan(skySegments, beacons, circles, sharpTurns, ewDomes, blips);
	}

	/**
	 * Collects actively spotted ground target markers ({@code unitKind 0..3}, {@code remainingS > 0})
	 * from the latest {@link TacticalMapSnapshot}, excluding the viewer's own seated vehicle.
	 */
	public static List<UavBlipMarker> collectSpottedGroundTargetBlips(
		ClientLevel level,
		ClientWorldState worldState,
		SatelliteTileCache tileCache
	) {
		if (worldState == null) {
			return List.of();
		}
		TacticalMapSnapshot snap = worldState.latestTacticalMapSnapshot().orElse(null);
		if (snap == null || snap.blips().isEmpty()) {
			return List.of();
		}
		int localTeam = resolveLocalTeamId(worldState);
		int ownVehicleId = worldState.localSeat().map(SeatBinding::vehicleId).orElse(Integer.MIN_VALUE);
		List<UavBlipMarker> out = new ArrayList<>();
		for (MapBlip blip : snap.blips()) {
			int kind = blip.unitKind();
			if (kind < ArtilleryMapScreen.UNIT_KIND_MBT || kind > ArtilleryMapScreen.UNIT_KIND_INFANTRY) {
				continue;
			}
			if (blip.id() == ownVehicleId || !Float.isFinite(blip.remainingS()) || blip.remainingS() <= 0.0f) {
				continue;
			}
			double[] bp = blip.pos();
			if (bp == null || bp.length != 3 || !Double.isFinite(bp[0]) || !Double.isFinite(bp[2])) {
				continue;
			}
			double gY = sampleWorldSurfaceY(level, tileCache, bp[0], bp[2], bp[1]);
			double mY = Double.isFinite(bp[1]) ? bp[1] : gY + 1.2;
			boolean friendly = blip.team() == localTeam;
			int col = !friendly ? 0xFFFF6842 : COLOR_ACCENT;
			out.add(new UavBlipMarker(blip.id(), kind, bp[0], mY, gY, bp[2], friendly, col));
		}
		return out;
	}

	/**
	 * Renders glowing 3D tactical diamond + ground-tether/box highlights above spotted ground vehicles
	 * in normal 3D world view (active UAV camera feed, on foot, and inside vehicles).
	 */
	public static void renderSpottedGroundTargets(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		Vec3 cam,
		ClientLevel level,
		ClientWorldState worldState,
		SatelliteTileCache tileCache
	) {
		if (poseStack == null || collector == null || cam == null || worldState == null) {
			return;
		}
		List<UavBlipMarker> targets = collectSpottedGroundTargetBlips(level, worldState, tileCache);
		if (targets.isEmpty()) {
			return;
		}
		final double camX = cam.x;
		final double camY = cam.y;
		final double camZ = cam.z;
		OrderedSubmitNodeCollector overlayOrder = collector.order(2);
		overlayOrder.submitCustomGeometry(poseStack, additiveGlowQuads(), (pose, vc) -> {
			Matrix4f mat = pose.pose();
			for (UavBlipMarker target : targets) {
				emitSpottedGroundTargetMarker3D(mat, vc, camX, camY, camZ, target);
			}
		});
	}

	private static int resolveLocalTeamId(ClientWorldState worldState) {
		if (worldState == null) {
			return 1;
		}
		SeatBinding seat = worldState.localSeat().orElse(null);
		if (seat != null) {
			VehicleClientEntity ownVeh = worldState.vehicle(seat.vehicleId()).orElse(null);
			if (ownVeh != null) {
				return ownVeh.teamId();
			}
		}
		return 1;
	}

	/**
	 * Interpolates a friendly airborne UAV's world position at {@code frameNs} from its snapshot ring.
	 */
	public static double[] resolveUavPosAtFrameNs(UavClientEntity uav, long frameNs) {
		UavSnapshotBracket bracket = uav.sampleAtFrameNs(frameNs);
		double[] prev = bracket.prev().pos();
		double[] next = bracket.next().pos();
		float a = bracket.alpha();
		return new double[] {
			prev[0] + (next[0] - prev[0]) * a,
			prev[1] + (next[1] - prev[1]) * a,
			prev[2] + (next[2] - prev[2]) * a
		};
	}

	private static void renderUavAndEwOverlays(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		Vec3 cam,
		ClientLevel level,
		SatelliteTileCache tileCache,
		UavOverlayPlan plan,
		TacticalMapSnapshot fallbackSnap
	) {
		final double camX = cam.x;
		final double camY = cam.y;
		final double camZ = cam.z;
		OrderedSubmitNodeCollector overlayOrder = collector.order(2);

		overlayOrder.submitCustomGeometry(poseStack, translucentOverlayQuads(), (pose, vc) -> {
			Matrix4f mat = pose.pose();
			for (SkySegment seg : plan.skySegments()) {
				double y0 = sampleWorldSurfaceY(level, tileCache, seg.x0(), seg.z0(), seg.y0());
				double y1 = sampleWorldSurfaceY(level, tileCache, seg.x1(), seg.z1(), seg.y1());
				emitGroundRibbon(
					mat, vc,
					(float) (seg.x0() - camX), (float) (y0 - camY), (float) (seg.z0() - camZ),
					(float) (seg.x1() - camX), (float) (y1 - camY), (float) (seg.z1() - camZ),
					0.32f, COLOR_SHADOW
				);
			}
			for (SkyCircle circle : plan.circles()) {
				emitDrapedEllipse(
					mat, vc, camX, camY, camZ, level, tileCache,
					circle.cx(), circle.groundY(), circle.cz(),
					circle.radiusM(), circle.radiusM(), 0.0,
					ZONE_SEGMENTS, true, 0.34f, withAlpha(circle.argb(), 0.42f)
				);
			}
			for (EwDomeOverlay dome : plan.ewDomes()) {
				emitDrapedEllipse(
					mat, vc, camX, camY, camZ, level, tileCache,
					dome.cx(), dome.groundY(), dome.cz(),
					dome.radiusM(), dome.radiusM(), 0.0,
					ZONE_SEGMENTS, false, 0.42f, withAlpha(dome.argb(), 0.24f)
				);
			}
			for (SharpTurnMarker sharp : plan.sharpTurns()) {
				emitDrapedEllipse(
					mat, vc, camX, camY, camZ, level, tileCache,
					sharp.x(), sharp.groundY(), sharp.z(),
					12.0, 12.0, 0.0, 20, false, 0.36f, withAlpha(sharp.argb(), 0.32f)
				);
			}
		});

		overlayOrder.submitCustomGeometry(poseStack, additiveGlowQuads(), (pose, vc) -> {
			Matrix4f mat = pose.pose();
			for (SkySegment seg : plan.skySegments()) {
				emitSkySegment(mat, vc, camX, camY, camZ, seg);
			}
			for (GroundBeacon beacon : plan.beacons()) {
				if (beacon.ringRadiusM() > 0.5f) {
					emitDrapedEllipse(
						mat, vc, camX, camY, camZ, level, tileCache,
						beacon.x(), beacon.groundY(), beacon.z(),
						beacon.ringRadiusM(), beacon.ringRadiusM(), 0.0,
						20, false, 0.16f, withAlpha(beacon.argb(), 0.85f)
					);
				}
				double height = Math.max(4.0, beacon.topY() - beacon.groundY());
				emitVerticalBeacon(
					mat, vc, camX, camY, camZ,
					beacon.x(), beacon.groundY(), beacon.z(),
					height, beacon.argb()
				);
			}
			for (SkyCircle circle : plan.circles()) {
				emitSkyCircle3D(
					mat, vc, camX, camY, camZ,
					circle.cx(), circle.skyY(), circle.cz(),
					circle.radiusM(), ZONE_SEGMENTS, circle.dotted(), circle.argb()
				);
			}
			for (SharpTurnMarker sharp : plan.sharpTurns()) {
				emitObstacleMarker3D(
					mat, vc,
					(float) (sharp.x() - camX),
					(float) (sharp.skyY() - camY),
					(float) (sharp.z() - camZ),
					sharp.argb()
				);
			}
			for (EwDomeOverlay dome : plan.ewDomes()) {
				emitEwDomeHemisphere(mat, vc, camX, camY, camZ, dome);
			}
			for (UavBlipMarker blip : plan.blips()) {
				emitUavBlipMarker3D(mat, vc, camX, camY, camZ, blip);
			}
			if (fallbackSnap != null) {
				emitLaserSpots(mat, vc, camX, camY, camZ, level, tileCache, fallbackSnap);
			}
		});
	}

	private static void emitSkySegment(
		Matrix4f mat,
		VertexConsumer vc,
		double camX, double camY, double camZ,
		SkySegment seg
	) {
		int glowCol = withAlpha(seg.argb(), 0.34f);
		int coreCol = withAlpha(seg.argb(), 0.94f);
		int steps = seg.dashed() ? 10 : 1;
		for (int i = 0; i < steps; i++) {
			if (seg.dashed() && (i & 1) == 1) {
				continue;
			}
			double t0 = (double) i / steps;
			double t1 = (double) (i + 1) / steps;
			float ax = (float) (seg.x0() + (seg.x1() - seg.x0()) * t0 - camX);
			float ay = (float) (seg.y0() + (seg.y1() - seg.y0()) * t0 - camY);
			float az = (float) (seg.z0() + (seg.z1() - seg.z0()) * t0 - camZ);
			float bx = (float) (seg.x0() + (seg.x1() - seg.x0()) * t1 - camX);
			float by = (float) (seg.y0() + (seg.y1() - seg.y0()) * t1 - camY);
			float bz = (float) (seg.z0() + (seg.z1() - seg.z0()) * t1 - camZ);
			emitCameraRibbon(mat, vc, ax, ay, az, bx, by, bz, seg.halfWidthM() * 2.1f, 0.0046f, glowCol);
			emitCameraRibbon(mat, vc, ax, ay, az, bx, by, bz, seg.halfWidthM(), 0.0020f, coreCol);
		}
	}

	private static void emitSkyCircle3D(
		Matrix4f mat,
		VertexConsumer vc,
		double camX, double camY, double camZ,
		double cx, double skyY, double cz,
		double radiusM,
		int segments,
		boolean dotted,
		int argb
	) {
		int col = withAlpha(argb, 0.90f);
		for (int i = 0; i < segments; i++) {
			if (dotted && (i & 1) == 1) {
				continue;
			}
			double a0 = (2.0 * Math.PI * i) / segments;
			double a1 = (2.0 * Math.PI * (i + 1)) / segments;
			float ax = (float) (cx + Math.cos(a0) * radiusM - camX);
			float ay = (float) (skyY - camY);
			float az = (float) (cz + Math.sin(a0) * radiusM - camZ);
			float bx = (float) (cx + Math.cos(a1) * radiusM - camX);
			float by = ay;
			float bz = (float) (cz + Math.sin(a1) * radiusM - camZ);
			emitCameraRibbon(mat, vc, ax, ay, az, bx, by, bz, 0.22f, 0.0026f, col);
		}
	}

	private static void emitEwDomeHemisphere(
		Matrix4f mat,
		VertexConsumer vc,
		double camX, double camY, double camZ,
		EwDomeOverlay dome
	) {
		double r = dome.radiusM();
		int ringCol = withAlpha(dome.argb(), 0.72f);
		emitVerticalBeacon(mat, vc, camX, camY, camZ, dome.cx(), dome.groundY(), dome.cz(), Math.min(18.0, r * 0.32), dome.argb());
		for (double elevDeg : new double[] {28.0, 56.0}) {
			double rad = Math.toRadians(elevDeg);
			emitSkyCircle3D(
				mat, vc, camX, camY, camZ,
				dome.cx(), dome.groundY() + r * Math.sin(rad), dome.cz(),
				r * Math.cos(rad), 32, false, ringCol
			);
		}
		// Two orthogonal overhead meridian arches (N-S & E-W).
		int archSegs = 20;
		for (double azRad : new double[] {0.0, Math.PI * 0.5}) {
			double dirX = Math.cos(azRad);
			double dirZ = Math.sin(azRad);
			for (int i = 0; i < archSegs; i++) {
				double t0 = (Math.PI * i) / archSegs;
				double t1 = (Math.PI * (i + 1)) / archSegs;
				float ax = (float) (dome.cx() + dirX * r * Math.cos(t0) - camX);
				float ay = (float) (dome.groundY() + r * Math.sin(t0) - camY);
				float az = (float) (dome.cz() + dirZ * r * Math.cos(t0) - camZ);
				float bx = (float) (dome.cx() + dirX * r * Math.cos(t1) - camX);
				float by = (float) (dome.groundY() + r * Math.sin(t1) - camY);
				float bz = (float) (dome.cz() + dirZ * r * Math.cos(t1) - camZ);
				emitCameraRibbon(mat, vc, ax, ay, az, bx, by, bz, 0.20f, 0.0022f, ringCol);
			}
		}
	}

	private static void emitUavBlipMarker3D(
		Matrix4f mat,
		VertexConsumer vc,
		double camX, double camY, double camZ,
		UavBlipMarker blip
	) {
		if (blip.unitKind() >= ArtilleryMapScreen.UNIT_KIND_MBT
			&& blip.unitKind() <= ArtilleryMapScreen.UNIT_KIND_INFANTRY) {
			emitSpottedGroundTargetMarker3D(mat, vc, camX, camY, camZ, blip);
			return;
		}
		float px = (float) (blip.x() - camX);
		float py = (float) (blip.y() - camY);
		float pz = (float) (blip.z() - camZ);
		float d = blip.friendly() ? 0.9f : 1.15f;
		emitTranslucentCube(mat, vc, px - d, py - d, pz - d, px + d, py + d, pz + d, withAlpha(blip.argb(), 0.72f));
		if (blip.y() > blip.groundY() + 3.0) {
			emitVerticalBeacon(mat, vc, camX, camY, camZ, blip.x(), blip.groundY(), blip.z(), blip.y() - blip.groundY(), blip.argb());
		}
	}

	private static void emitSpottedGroundTargetMarker3D(
		Matrix4f mat,
		VertexConsumer vc,
		double camX, double camY, double camZ,
		UavBlipMarker target
	) {
		double baseY = Math.min(target.groundY(), target.y());
		double diamondWorldY = Math.max(target.y(), target.groundY()) + 3.4;
		float px = (float) (target.x() - camX);
		float dy = (float) (diamondWorldY - camY);
		float pz = (float) (target.z() - camZ);
		float gy = (float) (baseY + 0.14 - camY);
		double dist = Math.sqrt(px * px + dy * dy + pz * pz);
		float r = (float) Math.clamp(0.65 + dist * 0.008, 0.65, 2.3);
		float edgeW = (float) Math.clamp(0.08 + dist * 0.0014, 0.08, 0.34);
		int bright = withAlpha(target.argb(), 0.96f);
		int soft = withAlpha(target.argb(), 0.52f);

		// 1) Glowing 3D octahedron diamond hovering cleanly above the spotted vehicle.
		float topY = dy + r;
		float botY = dy - r;
		float[][] eq = {
			{px + r, dy, pz},
			{px, dy, pz + r},
			{px - r, dy, pz},
			{px, dy, pz - r}
		};
		for (int i = 0; i < 4; i++) {
			float[] cur = eq[i];
			float[] nxt = eq[(i + 1) & 3];
			emitCameraRibbon(mat, vc, px, topY, pz, cur[0], cur[1], cur[2], edgeW, 0.001f, bright);
			emitCameraRibbon(mat, vc, px, botY, pz, cur[0], cur[1], cur[2], edgeW, 0.001f, bright);
			emitCameraRibbon(mat, vc, cur[0], cur[1], cur[2], nxt[0], nxt[1], nxt[2], edgeW * 0.85f, 0.001f, bright);
		}
		float core = r * 0.28f;
		emitTranslucentCube(mat, vc, px - core, dy - core, pz - core, px + core, dy + core, pz + core, soft);

		// 2) Subtle vertical tether from vehicle base up to diamond bottom.
		if (botY > gy + 0.3f) {
			emitCameraRibbon(mat, vc, px, gy, pz, px, botY, pz, 0.07f, 0.0012f, withAlpha(target.argb(), 0.45f));
		}

		// 3) Ground highlight square framing vehicle/unit footprint.
		float half = target.unitKind() == ArtilleryMapScreen.UNIT_KIND_INFANTRY ? 0.95f : 2.5f;
		float boxW = (float) Math.clamp(0.11 + dist * 0.0016, 0.11, 0.42);
		emitGroundRibbon(mat, vc, px - half, gy, pz - half, px + half, gy, pz - half, boxW, soft);
		emitGroundRibbon(mat, vc, px + half, gy, pz - half, px + half, gy, pz + half, boxW, soft);
		emitGroundRibbon(mat, vc, px + half, gy, pz + half, px - half, gy, pz + half, boxW, soft);
		emitGroundRibbon(mat, vc, px - half, gy, pz + half, px - half, gy, pz - half, boxW, soft);
	}

	// ---- 3D Ballistic Arcs, Aiming Oval & Tactical Markers ----

	private static void emitArcGroundShadow(
		Matrix4f mat,
		VertexConsumer vc,
		double camX, double camY, double camZ,
		ClientLevel level,
		SatelliteTileCache tileCache,
		BallisticArc3D arc3d
	) {
		List<double[]> pts = arc3d.points();
		if (pts.size() < 2) {
			return;
		}
		for (int i = 0; i < pts.size() - 1; i += 2) {
			double[] a = pts.get(i);
			double[] b = pts.get(i + 1);
			double ay = sampleWorldSurfaceY(level, tileCache, a[0], a[2], a[1]);
			double by = sampleWorldSurfaceY(level, tileCache, b[0], b[2], b[1]);
			emitGroundRibbon(
				mat, vc,
				(float) (a[0] - camX), (float) (ay - camY), (float) (a[2] - camZ),
				(float) (b[0] - camX), (float) (by - camY), (float) (b[2] - camZ),
				0.28f, COLOR_SHADOW
			);
		}
	}

	private static void emitGlowingBallisticArc(
		Matrix4f mat,
		VertexConsumer vc,
		double camX, double camY, double camZ,
		double[] origin,
		BallisticArc3D arc3d,
		int arcColor,
		double[] obstacleHit
	) {
		List<double[]> pts = arc3d.points();
		if (pts.size() < 2) {
			return;
		}
		double obsDistSq = Double.POSITIVE_INFINITY;
		if (obstacleHit != null) {
			double odx = obstacleHit[0] - origin[0];
			double odz = obstacleHit[2] - origin[2];
			obsDistSq = odx * odx + odz * odz;
		}
		int glowColor = withAlpha(arcColor, 0.34f);
		int coreColor = withAlpha(arcColor, 0.96f);
		int blockedColor = withAlpha(COLOR_DANGER, 0.85f);

		for (int i = 0; i < pts.size() - 1; i++) {
			double[] a = pts.get(i);
			double[] b = pts.get(i + 1);
			double mdx = 0.5 * (a[0] + b[0]) - origin[0];
			double mdz = 0.5 * (a[2] + b[2]) - origin[2];
			boolean afterObs = obstacleHit != null && (mdx * mdx + mdz * mdz) > obsDistSq;

			float ax = (float) (a[0] - camX);
			float ay = (float) (a[1] - camY);
			float az = (float) (a[2] - camZ);
			float bx = (float) (b[0] - camX);
			float by = (float) (b[1] - camY);
			float bz = (float) (b[2] - camZ);

			if (afterObs) {
				if ((i & 1) == 0) {
					emitCameraRibbon(mat, vc, ax, ay, az, bx, by, bz, 0.14f, 0.0024f, blockedColor);
				}
			} else if (!arc3d.solved()) {
				if ((i & 1) == 0) {
					emitCameraRibbon(mat, vc, ax, ay, az, bx, by, bz, 0.16f, 0.0028f, coreColor);
				}
			} else {
				emitCameraRibbon(mat, vc, ax, ay, az, bx, by, bz, 0.34f, 0.0056f, glowColor);
				emitCameraRibbon(mat, vc, ax, ay, az, bx, by, bz, 0.13f, 0.0022f, coreColor);
			}
		}

		if (obstacleHit != null) {
			emitObstacleMarker3D(
				mat, vc,
				(float) (obstacleHit[0] - camX),
				(float) (obstacleHit[1] - camY),
				(float) (obstacleHit[2] - camZ),
				COLOR_DANGER
			);
		}
	}

	private static void emitDrapedEllipse(
		Matrix4f mat,
		VertexConsumer vc,
		double camX, double camY, double camZ,
		ClientLevel level,
		SatelliteTileCache tileCache,
		double cx, double fallbackY, double cz,
		double rxM, double rzM, double rotRad,
		int segments,
		boolean dotted,
		float baseHalfWidthM,
		int colorArgb
	) {
		double cos = Math.cos(rotRad);
		double sin = Math.sin(rotRad);
		double[] px = new double[segments];
		double[] py = new double[segments];
		double[] pz = new double[segments];
		for (int i = 0; i < segments; i++) {
			double a = (2.0 * Math.PI * i) / segments;
			double lx = Math.cos(a) * rxM;
			double lz = Math.sin(a) * rzM;
			double wx = cx + lx * cos - lz * sin;
			double wz = cz + lx * sin + lz * cos;
			px[i] = wx;
			pz[i] = wz;
			py[i] = sampleWorldSurfaceY(level, tileCache, wx, wz, fallbackY);
		}

		for (int i = 0; i < segments; i++) {
			if (dotted && (i & 1) == 1) {
				continue;
			}
			int next = (i + 1) % segments;
			float ax = (float) (px[i] - camX);
			float ay = (float) (py[i] - camY);
			float az = (float) (pz[i] - camZ);
			float bx = (float) (px[next] - camX);
			float by = (float) (py[next] - camY);
			float bz = (float) (pz[next] - camZ);
			double dist = Math.sqrt((ax + bx) * (ax + bx) * 0.25 + (ay + by) * (ay + by) * 0.25 + (az + bz) * (az + bz) * 0.25);
			float hw = (float) Math.clamp(baseHalfWidthM + dist * 0.0022, baseHalfWidthM, 0.95);
			emitGroundRibbon(mat, vc, ax, ay, az, bx, by, bz, hw, colorArgb);
		}
	}

	private static void emitImpactCrosshairPip(
		Matrix4f mat,
		VertexConsumer vc,
		double camX, double camY, double camZ,
		ClientLevel level,
		SatelliteTileCache tileCache,
		double wx, double fallbackY, double wz,
		int colorArgb
	) {
		double sy = sampleWorldSurfaceY(level, tileCache, wx, wz, fallbackY) + 0.04;
		float cx = (float) (wx - camX);
		float cy = (float) (sy - camY);
		float cz = (float) (wz - camZ);
		double dist = Math.sqrt(cx * cx + cy * cy + cz * cz);
		float armInner = (float) Math.clamp(0.45 + dist * 0.004, 0.45, 1.4);
		float armOuter = (float) Math.clamp(1.65 + dist * 0.014, 1.65, 4.6);
		float hw = (float) Math.clamp(0.11 + dist * 0.0018, 0.11, 0.48);
		int bright = withAlpha(colorArgb, 0.98f);
		int coreWhite = 0xEEFFFFFF;

		// 4 crisp ground-draped crosshair arms
		emitGroundRibbon(mat, vc, cx - armOuter, cy, cz, cx - armInner, cy, cz, hw, bright);
		emitGroundRibbon(mat, vc, cx + armInner, cy, cz, cx + armOuter, cy, cz, hw, bright);
		emitGroundRibbon(mat, vc, cx, cy, cz - armOuter, cx, cy, cz - armInner, hw, bright);
		emitGroundRibbon(mat, vc, cx, cy, cz + armInner, cx, cy, cz + armOuter, hw, bright);
		// Central glowing impact diamond
		float d = hw * 1.4f;
		vc.addVertex(mat, cx, cy + 0.02f, cz - d).setColor(coreWhite);
		vc.addVertex(mat, cx - d, cy + 0.02f, cz).setColor(coreWhite);
		vc.addVertex(mat, cx, cy + 0.02f, cz + d).setColor(coreWhite);
		vc.addVertex(mat, cx + d, cy + 0.02f, cz).setColor(coreWhite);
	}

	private static void emitObstacleMarker3D(
		Matrix4f mat,
		VertexConsumer vc,
		float x, float y, float z,
		int colorArgb
	) {
		double dist = Math.sqrt(x * x + y * y + z * z);
		float r = (float) Math.clamp(1.1 + dist * 0.012, 1.1, 3.6);
		float w = (float) Math.clamp(0.18 + dist * 0.0022, 0.18, 0.65);
		int bright = withAlpha(colorArgb, 0.98f);
		int boxCol = withAlpha(colorArgb, 0.58f);

		// Glowing 3D X across both diagonal planes
		emitCameraRibbon(mat, vc, x - r, y - r, z - r, x + r, y + r, z + r, w, 0.001f, bright);
		emitCameraRibbon(mat, vc, x - r, y + r, z - r, x + r, y - r, z + r, w, 0.001f, bright);
		emitCameraRibbon(mat, vc, x - r, y - r, z + r, x + r, y + r, z - r, w, 0.001f, bright);
		emitCameraRibbon(mat, vc, x - r, y + r, z + r, x + r, y - r, z - r, w, 0.001f, bright);

		// Small glowing core cube right at impact
		float h = r * 0.28f;
		emitTranslucentCube(mat, vc, x - h, y - h, z - h, x + h, y + h, z + h, boxCol);
	}

	private static void emitVerticalBeacon(
		Matrix4f mat,
		VertexConsumer vc,
		double camX, double camY, double camZ,
		double wx, double wy, double wz,
		double heightM,
		int colorArgb
	) {
		float bx = (float) (wx - camX);
		float by0 = (float) (wy - camY);
		float by1 = (float) (wy + heightM - camY);
		float bz = (float) (wz - camZ);
		emitCameraRibbon(mat, vc, bx, by0, bz, bx, by1, bz, 0.16f, 0.0022f, withAlpha(colorArgb, 0.78f));
		emitCameraRibbon(mat, vc, bx, by0, bz, bx, by0 + (float) (heightM * 0.45), bz, 0.34f, 0.0040f, withAlpha(colorArgb, 0.32f));
	}

	private static void emitCreepingCorridor(
		Matrix4f mat,
		VertexConsumer vc,
		double camX, double camY, double camZ,
		ClientLevel level,
		SatelliteTileCache tileCache,
		double[] a, double[] b,
		int colorArgb
	) {
		int steps = 20;
		for (int i = 0; i < steps; i++) {
			double t0 = (double) i / steps;
			double t1 = (double) (i + 1) / steps;
			double x0 = a[0] + (b[0] - a[0]) * t0;
			double z0 = a[2] + (b[2] - a[2]) * t0;
			double y0 = sampleWorldSurfaceY(level, tileCache, x0, z0, a[1] + (b[1] - a[1]) * t0);
			double x1 = a[0] + (b[0] - a[0]) * t1;
			double z1 = a[2] + (b[2] - a[2]) * t1;
			double y1 = sampleWorldSurfaceY(level, tileCache, x1, z1, a[1] + (b[1] - a[1]) * t1);
			emitGroundRibbon(
				mat, vc,
				(float) (x0 - camX), (float) (y0 - camY), (float) (z0 - camZ),
				(float) (x1 - camX), (float) (y1 - camY), (float) (z1 - camZ),
				6.0f, colorArgb
			);
		}
	}

	private static void emitCreepingSpine(
		Matrix4f mat,
		VertexConsumer vc,
		double camX, double camY, double camZ,
		ClientLevel level,
		SatelliteTileCache tileCache,
		double[] a, double[] b,
		int colorArgb
	) {
		int steps = 20;
		int col = withAlpha(colorArgb, 0.92f);
		for (int i = 0; i < steps; i++) {
			double t0 = (double) i / steps;
			double t1 = (double) (i + 1) / steps;
			double x0 = a[0] + (b[0] - a[0]) * t0;
			double z0 = a[2] + (b[2] - a[2]) * t0;
			double y0 = sampleWorldSurfaceY(level, tileCache, x0, z0, a[1] + (b[1] - a[1]) * t0) + 0.04;
			double x1 = a[0] + (b[0] - a[0]) * t1;
			double z1 = a[2] + (b[2] - a[2]) * t1;
			double y1 = sampleWorldSurfaceY(level, tileCache, x1, z1, a[1] + (b[1] - a[1]) * t1) + 0.04;
			emitGroundRibbon(
				mat, vc,
				(float) (x0 - camX), (float) (y0 - camY), (float) (z0 - camZ),
				(float) (x1 - camX), (float) (y1 - camY), (float) (z1 - camZ),
				0.30f, col
			);
		}
	}

	private static void emitCabExclusionWedge(
		Matrix4f mat,
		VertexConsumer vc,
		double camX, double camY, double camZ,
		ClientLevel level,
		SatelliteTileCache tileCache,
		VehicleState st,
		CabExclusionZoneDef cab
	) {
		double ox = st.pos()[0];
		double oz = st.pos()[2];
		double oy = sampleWorldSurfaceY(level, tileCache, ox, oz, st.pos()[1]);
		double halfRad = Math.toRadians(cab.yawHalfDeg());
		double lenM = 42.0;
		int edgeCol = withAlpha(COLOR_DANGER, 0.45f);
		for (double sign : new double[] {-1.0, 1.0}) {
			double a = st.yawRad() + sign * halfRad;
			double ex = ox - Math.sin(a) * lenM;
			double ez = oz - Math.cos(a) * lenM;
			double ey = sampleWorldSurfaceY(level, tileCache, ex, ez, oy);
			emitGroundRibbon(
				mat, vc,
				(float) (ox - camX), (float) (oy - camY), (float) (oz - camZ),
				(float) (ex - camX), (float) (ey - camY), (float) (ez - camZ),
				0.26f, edgeCol
			);
		}
	}

	// ---- Geometry Helpers ----

	private static void emitCameraRibbon(
		Matrix4f mat,
		VertexConsumer vc,
		float ax, float ay, float az,
		float bx, float by, float bz,
		float baseHalfWidth,
		float distScale,
		int argb
	) {
		float dx = bx - ax;
		float dy = by - ay;
		float dz = bz - az;
		float segLen = (float) Math.sqrt(dx * dx + dy * dy + dz * dz);
		if (segLen < 1e-4f) {
			return;
		}
		float mx = 0.5f * (ax + bx);
		float my = 0.5f * (ay + by);
		float mz = 0.5f * (az + bz);
		float dist = (float) Math.sqrt(mx * mx + my * my + mz * mz);
		// Cross(seg, toCam) where toCam = (-mx, -my, -mz)
		float sx = dy * (-mz) - dz * (-my);
		float sy = dz * (-mx) - dx * (-mz);
		float sz = dx * (-my) - dy * (-mx);
		float sLen = (float) Math.sqrt(sx * sx + sy * sy + sz * sz);
		if (sLen < 1e-4f) {
			sx = -dz;
			sy = 0.0f;
			sz = dx;
			sLen = (float) Math.sqrt(sx * sx + sz * sz);
			if (sLen < 1e-4f) {
				sx = 1.0f;
				sy = 0.0f;
				sz = 0.0f;
				sLen = 1.0f;
			}
		}
		float hw = Math.clamp(baseHalfWidth + dist * distScale, baseHalfWidth, 2.2f);
		float inv = hw / sLen;
		sx *= inv;
		sy *= inv;
		sz *= inv;

		vc.addVertex(mat, ax - sx, ay - sy, az - sz).setColor(argb);
		vc.addVertex(mat, ax + sx, ay + sy, az + sz).setColor(argb);
		vc.addVertex(mat, bx + sx, by + sy, bz + sz).setColor(argb);
		vc.addVertex(mat, bx - sx, by - sy, bz - sz).setColor(argb);
	}

	private static void emitGroundRibbon(
		Matrix4f mat,
		VertexConsumer vc,
		float ax, float ay, float az,
		float bx, float by, float bz,
		float halfWidth,
		int argb
	) {
		float dx = bx - ax;
		float dz = bz - az;
		float len = (float) Math.sqrt(dx * dx + dz * dz);
		if (len < 1e-4f) {
			return;
		}
		float px = (-dz / len) * halfWidth;
		float pz = (dx / len) * halfWidth;

		vc.addVertex(mat, ax - px, ay, az - pz).setColor(argb);
		vc.addVertex(mat, ax + px, ay, az + pz).setColor(argb);
		vc.addVertex(mat, bx + px, by, bz + pz).setColor(argb);
		vc.addVertex(mat, bx - px, by, bz - pz).setColor(argb);
	}

	private static void emitTranslucentCube(
		Matrix4f mat,
		VertexConsumer vc,
		float x0, float y0, float z0,
		float x1, float y1, float z1,
		int argb
	) {
		// +Y
		vc.addVertex(mat, x0, y1, z0).setColor(argb);
		vc.addVertex(mat, x0, y1, z1).setColor(argb);
		vc.addVertex(mat, x1, y1, z1).setColor(argb);
		vc.addVertex(mat, x1, y1, z0).setColor(argb);
		// -Y
		vc.addVertex(mat, x0, y0, z0).setColor(argb);
		vc.addVertex(mat, x1, y0, z0).setColor(argb);
		vc.addVertex(mat, x1, y0, z1).setColor(argb);
		vc.addVertex(mat, x0, y0, z1).setColor(argb);
		// +Z
		vc.addVertex(mat, x0, y0, z1).setColor(argb);
		vc.addVertex(mat, x1, y0, z1).setColor(argb);
		vc.addVertex(mat, x1, y1, z1).setColor(argb);
		vc.addVertex(mat, x0, y1, z1).setColor(argb);
		// -Z
		vc.addVertex(mat, x0, y0, z0).setColor(argb);
		vc.addVertex(mat, x0, y1, z0).setColor(argb);
		vc.addVertex(mat, x1, y1, z0).setColor(argb);
		vc.addVertex(mat, x1, y0, z0).setColor(argb);
		// +X
		vc.addVertex(mat, x1, y0, z0).setColor(argb);
		vc.addVertex(mat, x1, y1, z0).setColor(argb);
		vc.addVertex(mat, x1, y1, z1).setColor(argb);
		vc.addVertex(mat, x1, y0, z1).setColor(argb);
		// -X
		vc.addVertex(mat, x0, y0, z0).setColor(argb);
		vc.addVertex(mat, x0, y0, z1).setColor(argb);
		vc.addVertex(mat, x0, y1, z1).setColor(argb);
		vc.addVertex(mat, x0, y1, z0).setColor(argb);
	}

	// ---- Surface & Ballistics Sampling ----

	public static double sampleWorldSurfaceY(
		ClientLevel level,
		SatelliteTileCache tileCache,
		double wx,
		double wz,
		double fallbackY
	) {
		if (level != null && Double.isFinite(wx) && Double.isFinite(wz)) {
			int bx = (int) Math.floor(wx);
			int bz = (int) Math.floor(wz);
			if (level.getChunkSource().hasChunk(bx >> 4, bz >> 4)) {
				int h = level.getHeight(Heightmap.Types.MOTION_BLOCKING, bx, bz);
				if (h > level.getMinY()) {
					return h + SURFACE_LIFT_M;
				}
			}
		}
		if (tileCache != null) {
			CellSample cell = tileCache.sampleCell(wx, wz);
			if (cell.loaded()) {
				return cell.topY() + 1.0 + SURFACE_LIFT_M;
			}
		}
		return (Double.isFinite(fallbackY) ? fallbackY : SatelliteTileCache.DEFAULT_UNLOADED_Y) + SURFACE_LIFT_M;
	}

	private static double[] resolveMuzzleWorld(InterpolatedVehiclePose interp, VehicleSpec spec, VehicleState st) {
		for (WeaponDef w : spec.weapons()) {
			if (w.role().isPrimary()) {
				return interp.toWorldPoint(w.parentBone(), w.muzzlePos(), 2.2f);
			}
		}
		double[] p = st.pos();
		return new double[] {p[0], p[1] + 2.2, p[2]};
	}

	/**
	 * Computes Grad {@code MODE_MLRS_AREA} final and live convergence radii in meters
	 * ({@code [finalAreaRadiusM, liveAreaRadiusM]}), matching the server formula including undeployed multiplier.
	 */
	public static float[] computeGradAreaRadii(
		float zoneRadiusM,
		VehicleSpec spec,
		boolean deployed,
		float effectiveAimBloom
	) {
		float undeployMult = (deployed || spec == null || spec.deploy() == null || !spec.deploy().canFireUndeployed())
			? 1.0f
			: Math.max(1.0f, spec.deploy().undeployedDispersionMult());
		float clampedZone = Float.isFinite(zoneRadiusM)
			? Math.clamp(zoneRadiusM, 8.0f, 120.0f)
			: ArtilleryMapScreen.DEFAULT_ZONE_RADIUS_M;
		float finalAreaRadiusM = clampedZone * undeployMult;
		float safeBloom = (Float.isFinite(effectiveAimBloom) && effectiveAimBloom > 1.0f) ? effectiveAimBloom : 1.0f;
		float liveAreaRadiusM = finalAreaRadiusM * safeBloom;
		return new float[] {finalAreaRadiusM, liveAreaRadiusM};
	}

	static double[] computeDispersionOvalAxes(IndirectSolution sol, double distM, float aimBloom) {
		float liveBloom = (Float.isFinite(aimBloom) && aimBloom > 1.0f) ? aimBloom : 1.0f;
		float serverBloom = (sol != null && Float.isFinite(sol.aimBloom()) && sol.aimBloom() > 1.0f)
			? sol.aimBloom()
			: 1.0f;
		double baseLong = (sol != null && Float.isFinite(sol.dispLongM()) && sol.dispLongM() > 0.25f)
			? (sol.dispLongM() / serverBloom)
			: Math.clamp(distM * 0.024, 3.5, 18.0);
		double baseLat = (sol != null && Float.isFinite(sol.dispLatM()) && sol.dispLatM() > 0.25f)
			? (sol.dispLatM() / serverBloom)
			: Math.clamp(distM * 0.020, 3.0, 14.0);
		return new double[] {
			Math.max(2.0, baseLong) * liveBloom,
			Math.max(2.0, baseLat) * liveBloom
		};
	}

	private static BallisticArc3D resolveArc(
		double[] origin,
		double[] target,
		VehicleSpec spec,
		ShellDef shell,
		IndirectSolution sol,
		int arc,
		int chargeIndex
	) {
		if (sol != null && (sol.feasible() || sol.obstacleHit().isPresent()) && sol.flightTimeS() > 0.05f) {
			String shellId = shell != null ? shell.id() : "";
			String key = String.format(
				Locale.ROOT,
				"S|%s|%d,%d,%d|%d,%d,%d|%d,%d|%d|%d",
				shellId,
				Math.round(origin[0] * 2.0), Math.round(origin[1] * 2.0), Math.round(origin[2] * 2.0),
				Math.round(target[0] * 2.0), Math.round(target[1] * 2.0), Math.round(target[2] * 2.0),
				Math.round(sol.targetYawRad() * 500.0), Math.round(sol.targetPitchRad() * 500.0),
				sol.resolvedCharge(),
				Math.round(sol.flightTimeS() * 20.0)
			);
			synchronized (OVERLAY_ARC_CACHE) {
				BallisticArc3D cached = OVERLAY_ARC_CACHE.get(key);
				if (cached != null) {
					return cached;
				}
			}
			BallisticArc3D solved = ArtilleryMapScreen.sampleBallisticArc3D(
				origin, target, sol.targetYawRad(), sol.targetPitchRad(),
				shell, sol.resolvedCharge(), sol.flightTimeS(), 44
			);
			synchronized (OVERLAY_ARC_CACHE) {
				OVERLAY_ARC_CACHE.put(key, solved);
			}
			return solved;
		}
		return resolveLocalPreviewArcCached(origin, target, spec, shell, arc, chargeIndex, 40);
	}

	private static BallisticArc3D resolveLocalPreviewArcCached(
		double[] origin,
		double[] target,
		VehicleSpec spec,
		ShellDef shell,
		int arc,
		int chargeIndex,
		int samples
	) {
		String specId = spec != null ? spec.id() : "";
		String shellId = shell != null ? shell.id() : "";
		String key = String.format(
			Locale.ROOT,
			"P|%s|%s|%d,%d,%d|%d,%d,%d|%d|%d|%d",
			specId, shellId,
			Math.round(origin[0] * 2.0), Math.round(origin[1] * 2.0), Math.round(origin[2] * 2.0),
			Math.round(target[0] * 2.0), Math.round(target[1] * 2.0), Math.round(target[2] * 2.0),
			arc, chargeIndex, samples
		);
		synchronized (OVERLAY_ARC_CACHE) {
			BallisticArc3D cached = OVERLAY_ARC_CACHE.get(key);
			if (cached != null) {
				return cached;
			}
		}
		BallisticArc3D solved = ArtilleryMapScreen.solveLocalPreviewArc3D(origin, target, spec, shell, arc, chargeIndex, samples);
		synchronized (OVERLAY_ARC_CACHE) {
			OVERLAY_ARC_CACHE.put(key, solved);
		}
		return solved;
	}

	private static boolean isBarrelReady(VehicleState st, IndirectSolution sol) {
		if (st == null || sol == null || !sol.feasible()) {
			return false;
		}
		double curYaw = st.yawRad() + st.turretYawRad();
		double yawErr = Math.abs(wrapAngleRad(sol.targetYawRad() - curYaw));
		double pitchErr = Math.abs(sol.targetPitchRad() - st.turretPitchRad());
		return yawErr <= Math.toRadians(0.6) && pitchErr <= Math.toRadians(0.6);
	}

	private static double wrapAngleRad(double rad) {
		double w = (rad + Math.PI) % (2.0 * Math.PI);
		return (w < 0.0 ? w + 2.0 * Math.PI : w) - Math.PI;
	}

	private static int withAlpha(int argb, float alpha) {
		int a = Math.clamp(Math.round(Math.clamp(alpha, 0.0f, 1.0f) * 255.0f), 0, 255);
		return (a << 24) | (argb & 0x00FFFFFF);
	}

	// ---- MC 26.4 OIT-Compatible Reverse-Z Pipelines (NO glLineWidth!) ----

	private static RenderPipeline translucentOverlayPipeline(OitStage oitStage) {
		if (oitStage == null) {
			RenderPipeline cached = translucentClassicPipeline;
			if (cached != null) {
				return cached;
			}
			RenderPipeline created = buildBiasedQuadPipeline(null, false);
			translucentClassicPipeline = created;
			return created;
		}
		synchronized (TRANSLUCENT_OIT_PIPELINES) {
			return TRANSLUCENT_OIT_PIPELINES.computeIfAbsent(oitStage, stage -> buildBiasedQuadPipeline(stage, false));
		}
	}

	private static RenderPipeline additiveGlowPipeline(OitStage oitStage) {
		if (oitStage == null) {
			RenderPipeline cached = additiveClassicPipeline;
			if (cached != null) {
				return cached;
			}
			RenderPipeline created = buildBiasedQuadPipeline(null, true);
			additiveClassicPipeline = created;
			return created;
		}
		synchronized (ADDITIVE_OIT_PIPELINES) {
			return ADDITIVE_OIT_PIPELINES.computeIfAbsent(oitStage, stage -> buildBiasedQuadPipeline(stage, true));
		}
	}

	private static RenderPipeline buildBiasedQuadPipeline(OitStage oitStage, boolean additive) {
		// Positive Reverse-Z depth bias lifts ground-draped ribbons cleanly above block faces without z-fighting.
		DepthStencilState biasedDepth = new DepthStencilState(CompareOp.GREATER_THAN_OR_EQUAL, false, 1.0f, 4.0f);
		String baseName = additive ? "sector0_artillery_additive" : "sector0_artillery_translucent";
		RenderPipeline.Builder builder = RenderPipeline.builder(RenderPipelines.MATRICES_FOG_SNIPPET)
			.withVertexShader("core/rendertype_lightning")
			.withFragmentShader("core/rendertype_lightning")
			.withVertexBinding(0, DefaultVertexFormat.POSITION_COLOR)
			.withPrimitiveTopology(PrimitiveTopology.QUADS)
			.withCull(false);
		if (oitStage == null) {
			return builder
				.withLocation(baseName)
				.withColorTargetState(new ColorTargetState(additive ? BlendFunction.LIGHTNING : BlendFunction.TRANSLUCENT))
				.withDepthStencilState(biasedDepth)
				.build();
		}
		if (additive) {
			builder.withShaderDefine("OIT_ADDITIVE");
		}
		switch (oitStage) {
			case DEPTH_BOUNDS -> builder.withSnippet(RenderPipelines.OIT_DEPTH_BOUNDS_SNIPPET);
			case TRANSMITTANCE -> builder.withSnippet(RenderPipelines.OIT_TRANSMITTANCE_SNIPPET);
			case ACCUMULATE -> builder.withSnippet(RenderPipelines.OIT_ACCUMULATE_SNIPPET);
		}
		return builder
			.withDepthStencilState(biasedDepth)
			.withLocation(baseName + "_" + oitStage.name().toLowerCase(Locale.ROOT))
			.build();
	}

	private static RenderType translucentOverlayQuads() {
		RenderType cached = translucentOverlayQuads;
		if (cached != null) {
			return cached;
		}
		RenderType created = RenderType.create(
			"sector0_artillery_translucent",
			RenderSetup.builder(ArtilleryWorldOverlayRenderer::translucentOverlayPipeline)
				.sortOnUpload()
				.createRenderSetup()
		);
		translucentOverlayQuads = created;
		return created;
	}

	private static RenderType additiveGlowQuads() {
		RenderType cached = additiveGlowQuads;
		if (cached != null) {
			return cached;
		}
		RenderType created = RenderType.create(
			"sector0_artillery_additive",
			RenderSetup.builder(ArtilleryWorldOverlayRenderer::additiveGlowPipeline)
				.sortOnUpload()
				.createRenderSetup()
		);
		additiveGlowQuads = created;
		return created;
	}
}

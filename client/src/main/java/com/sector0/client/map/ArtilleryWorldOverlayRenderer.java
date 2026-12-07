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
import com.sector0.client.map.ArtilleryMapScreen.BallisticArc3D;
import com.sector0.client.map.SatelliteTileCache.CellSample;
import com.sector0.client.map.SatelliteTileCache.TileColumnData;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.CabExclusionZoneDef;
import com.sector0.client.model.VehicleSpec.ShellDef;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.IndirectSolution;
import com.sector0.client.protocol.Sector0Messages.LaserSpotBlip;
import com.sector0.client.protocol.Sector0Messages.TacticalMapSnapshot;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.VehicleClientEntity;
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
	private static final int MAX_DISTANT_VOXEL_CELLS = 14_000;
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
	private static final int COLOR_SHADOW = 0x7A05080C;

	private static final EnumMap<OitStage, RenderPipeline> TRANSLUCENT_OIT_PIPELINES = new EnumMap<>(OitStage.class);
	private static volatile RenderPipeline translucentClassicPipeline;
	private static volatile RenderType translucentOverlayQuads;

	private static final EnumMap<OitStage, RenderPipeline> ADDITIVE_OIT_PIPELINES = new EnumMap<>(OitStage.class);
	private static volatile RenderPipeline additiveClassicPipeline;
	private static volatile RenderType additiveGlowQuads;

	private static volatile RenderPipeline opaqueVoxelPipeline;
	private static volatile RenderType opaqueVoxelQuads;

	private ArtilleryWorldOverlayRenderer() {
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
		if (!stratCam.isActive() || poseStack == null || collector == null || camState == null || worldState == null) {
			return;
		}
		Vec3 cam = camState.pos;
		if (cam == null || camState.projectionMatrix == null || camState.viewRotationMatrix == null) {
			return;
		}
		Matrix4f viewRotProj = new Matrix4f(camState.projectionMatrix).mul(camState.viewRotationMatrix);
		stratCam.updateFrameMatrices(cam.x, cam.y, cam.z, viewRotProj, guiWidth, guiHeight);

		SeatBinding seat = worldState.localSeat().orElse(null);
		if (seat == null || assets == null) {
			return;
		}
		VehicleClientEntity ownVeh = worldState.vehicle(seat.vehicleId()).orElse(null);
		if (ownVeh == null || ownVeh.isKnockedOut()) {
			return;
		}
		final VehicleAssets va;
		try {
			va = assets.get(ownVeh.specId());
		} catch (RuntimeException ignored) {
			return;
		}
		VehicleSpec spec = va.spec();
		if (spec.indirectFire() == null) {
			return;
		}

		// 1. Hybrid distant 3D voxel blocks for unloaded chunks outside real Minecraft render distance.
		if (tileCache != null && tileCache.size() > 0) {
			submitDistantVoxelPrisms(poseStack, collector, cam, level, tileCache, stratCam);
		}

		VehicleState st = ownVeh.currState();
		long frameNs = Sector0WorldRenderer.frameTimeNs();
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

		// 2. Translucent pass: ground shadows under arcs, dispersion oval soft halo, Grad corridor/zone fill, cab exclusion wedge.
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
			// Soft translucent ring beneath WoT aiming oval
			if (finalOvalCenter != null && fireMode != ArtilleryMapScreen.MODE_MLRS_AREA) {
				emitDrapedEllipse(
					mat, vc, camX, camY, camZ, level, tileCache,
					finalOvalCenter[0], finalOvalCenter[1], finalOvalCenter[2],
					finalOvalLong, finalOvalLat, finalAzRad,
					ELLIPSE_SEGMENTS, false, 0.34f, withAlpha(finalPrimaryColor, 0.28f)
				);
			}
			// Grad creeping line corridor ribbon A -> B
			if (fireMode == ArtilleryMapScreen.MODE_MLRS_CREEPING_LINE && targetA != null && targetB != null) {
				emitCreepingCorridor(mat, vc, camX, camY, camZ, level, tileCache, targetA, targetB, withAlpha(COLOR_AMBER, 0.34f));
			}
		});

		// 3. Additive glow pass: glowing 3D ballistic arcs, red 3D obstacle X, crisp dotted WoT aiming oval,
		// central impact crosshair, Grad area/corridor edges, HIMARS pins & beacons, allied laser spots.
		overlayOrder.submitCustomGeometry(poseStack, additiveGlowQuads(), (pose, vc) -> {
			Matrix4f mat = pose.pose();
			for (int i = 0; i < arcsToDraw.size(); i++) {
				emitGlowingBallisticArc(
					mat, vc, camX, camY, camZ, muzzle, arcsToDraw.get(i),
					arcColors.get(i), arcObstacles.get(i)
				);
			}
			// Crisp World-of-Tanks shrinking dotted 3D aiming oval + central impact crosshair
			if (finalOvalCenter != null) {
				if (fireMode == ArtilleryMapScreen.MODE_MLRS_AREA) {
					emitDrapedEllipse(
						mat, vc, camX, camY, camZ, level, tileCache,
						finalOvalCenter[0], finalOvalCenter[1], finalOvalCenter[2],
						zoneRadius, zoneRadius, 0.0,
						ZONE_SEGMENTS, true, 0.35f, withAlpha(COLOR_ACCENT, 0.90f)
					);
				} else {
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
			// HIMARS multi-target rings & glowing beacons / Grad A & B beacons
			for (int i = 0; i < pinLocations.size(); i++) {
				double[] pt = pinLocations.get(i);
				int col = pinColors.get(i);
				double py = sampleWorldSurfaceY(level, tileCache, pt[0], pt[2], pt[1]);
				if (fireMode == ArtilleryMapScreen.MODE_MLRS_MULTI_TARGET) {
					emitDrapedEllipse(
						mat, vc, camX, camY, camZ, level, tileCache,
						pt[0], py, pt[2],
						10.0, 10.0, 0.0,
						28, true, 0.20f, withAlpha(col, 0.85f)
					);
				}
				emitVerticalBeacon(mat, vc, camX, camY, camZ, pt[0], py, pt[2], 9.0, col);
			}
			// Creeping line center spine
			if (fireMode == ArtilleryMapScreen.MODE_MLRS_CREEPING_LINE && targetA != null && targetB != null) {
				emitCreepingSpine(mat, vc, camX, camY, camZ, level, tileCache, targetA, targetB, COLOR_AMBER);
			}
			// Allied laser designator spots
			if (snap != null) {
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
		});
	}

	// ---- Hybrid Distant 3D Voxel Prisms for Unloaded Chunks ----

	private static void submitDistantVoxelPrisms(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		Vec3 cam,
		ClientLevel level,
		SatelliteTileCache tileCache,
		ArtilleryStrategicCamera stratCam
	) {
		double radiusM = Math.max(480.0, stratCam.altitudeM() * 6.5);
		double fx = stratCam.focusX();
		double fz = stratCam.focusZ();
		List<TileColumnData> tiles = tileCache.visibleTileColumns(
			fx - radiusM, fx + radiusM, fz - radiusM, fz + radiusM
		);
		if (tiles.isEmpty()) {
			return;
		}
		final double camX = cam.x;
		final double camY = cam.y;
		final double camZ = cam.z;

		collector.submitCustomGeometry(poseStack, opaqueVoxelQuads(), (pose, vc) -> {
			Matrix4f mat = pose.pose();
			int emitted = 0;
			for (TileColumnData tile : tiles) {
				if (emitted >= MAX_DISTANT_VOXEL_CELLS) {
					break;
				}
				int side = tile.sideCells();
				int step = tile.stepBlocks();
				int ox = tile.worldOriginX();
				int oz = tile.worldOriginZ();
				double tileMidX = ox + tile.spanBlocks() * 0.5;
				double tileMidZ = oz + tile.spanBlocks() * 0.5;
				double distToFocus = Math.hypot(tileMidX - fx, tileMidZ - fz);
				int stride = distToFocus > 420.0 ? 2 : 1;

				short[] topYArr = tile.topY();
				int[] topColArr = tile.shadedTopArgb();
				int[] sideColArr = tile.shadedSideArgb();
				int baseY = tile.baseY();

				for (int iz = 0; iz < side && emitted < MAX_DISTANT_VOXEL_CELLS; iz += stride) {
					int izEnd = Math.min(side, iz + stride);
					int wz0 = oz + iz * step;
					int wz1 = oz + izEnd * step;
					int cz = Math.floorDiv(wz0, 16);
					for (int ix = 0; ix < side && emitted < MAX_DISTANT_VOXEL_CELLS; ix += stride) {
						int ixEnd = Math.min(side, ix + stride);
						int wx0 = ox + ix * step;
						int wx1 = ox + ixEnd * step;
						int cx = Math.floorDiv(wx0, 16);
						if (level != null && level.getChunkSource().hasChunk(cx, cz)) {
							continue;
						}
						int idx = iz * side + ix;
						int yTop = topYArr[idx] + 1;
						int roofArgb = 0xFF000000 | (topColArr[idx] & 0x00FFFFFF);
						int wallArgb = 0xFF000000 | (sideColArr[idx] & 0x00FFFFFF);
						int wallDark = scaleRgb(wallArgb, 0.84);

						float x0 = (float) (wx0 - camX);
						float x1 = (float) (wx1 - camX);
						float z0 = (float) (wz0 - camZ);
						float z1 = (float) (wz1 - camZ);
						float yt = (float) (yTop - camY);

						// Top roof face (+Y, CCW viewed from above)
						vc.addVertex(mat, x0, yt, z0).setColor(roofArgb);
						vc.addVertex(mat, x0, yt, z1).setColor(roofArgb);
						vc.addVertex(mat, x1, yt, z1).setColor(roofArgb);
						vc.addVertex(mat, x1, yt, z0).setColor(roofArgb);

						// Visible vertical skirt walls where adjacent column drops lower
						int ySouth = (izEnd < side) ? (topYArr[izEnd * side + ix] + 1) : baseY;
						if (yTop > ySouth) {
							float yb = (float) (Math.min(ySouth, yTop - 1) - camY);
							vc.addVertex(mat, x0, yb, z1).setColor(wallArgb);
							vc.addVertex(mat, x1, yb, z1).setColor(wallArgb);
							vc.addVertex(mat, x1, yt, z1).setColor(wallArgb);
							vc.addVertex(mat, x0, yt, z1).setColor(wallArgb);
						}
						int yNorth = (iz >= stride) ? (topYArr[(iz - stride) * side + ix] + 1) : baseY;
						if (yTop > yNorth) {
							float yb = (float) (Math.min(yNorth, yTop - 1) - camY);
							vc.addVertex(mat, x0, yb, z0).setColor(wallDark);
							vc.addVertex(mat, x0, yt, z0).setColor(wallDark);
							vc.addVertex(mat, x1, yt, z0).setColor(wallDark);
							vc.addVertex(mat, x1, yb, z0).setColor(wallDark);
						}
						int yEast = (ixEnd < side) ? (topYArr[iz * side + ixEnd] + 1) : baseY;
						if (yTop > yEast) {
							float yb = (float) (Math.min(yEast, yTop - 1) - camY);
							vc.addVertex(mat, x1, yb, z0).setColor(wallDark);
							vc.addVertex(mat, x1, yt, z0).setColor(wallDark);
							vc.addVertex(mat, x1, yt, z1).setColor(wallDark);
							vc.addVertex(mat, x1, yb, z1).setColor(wallDark);
						}
						int yWest = (ix >= stride) ? (topYArr[iz * side + (ix - stride)] + 1) : baseY;
						if (yTop > yWest) {
							float yb = (float) (Math.min(yWest, yTop - 1) - camY);
							vc.addVertex(mat, x0, yb, z0).setColor(wallArgb);
							vc.addVertex(mat, x0, yb, z1).setColor(wallArgb);
							vc.addVertex(mat, x0, yt, z1).setColor(wallArgb);
							vc.addVertex(mat, x0, yt, z0).setColor(wallArgb);
						}
						emitted++;
					}
				}
			}
		});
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
			Math.max(2.0, baseLong * liveBloom),
			Math.max(2.0, baseLat * liveBloom)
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

	private static int scaleRgb(int argb, double factor) {
		int a = argb & 0xFF000000;
		int r = Math.clamp((int) Math.round(((argb >>> 16) & 0xFF) * factor), 0, 255);
		int g = Math.clamp((int) Math.round(((argb >>> 8) & 0xFF) * factor), 0, 255);
		int b = Math.clamp((int) Math.round((argb & 0xFF) * factor), 0, 255);
		return a | (r << 16) | (g << 8) | b;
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

	private static RenderType opaqueVoxelQuads() {
		RenderType cached = opaqueVoxelQuads;
		if (cached != null) {
			return cached;
		}
		RenderPipeline pipe = opaqueVoxelPipeline;
		if (pipe == null) {
			pipe = RenderPipeline.builder(RenderPipelines.MATRICES_FOG_SNIPPET)
				.withLocation("sector0_artillery_distant_voxels")
				.withVertexShader("core/rendertype_lightning")
				.withFragmentShader("core/rendertype_lightning")
				.withVertexBinding(0, DefaultVertexFormat.POSITION_COLOR)
				.withPrimitiveTopology(PrimitiveTopology.QUADS)
				.withColorTargetState(ColorTargetState.DEFAULT)
				.withDepthStencilState(new DepthStencilState(CompareOp.GREATER_THAN_OR_EQUAL, true))
				.withCull(true)
				.build();
			opaqueVoxelPipeline = pipe;
		}
		RenderType created = RenderType.create(
			"sector0_artillery_distant_voxels",
			RenderSetup.nonOitBuilder(pipe).createRenderSetup()
		);
		opaqueVoxelQuads = created;
		return created;
	}
}

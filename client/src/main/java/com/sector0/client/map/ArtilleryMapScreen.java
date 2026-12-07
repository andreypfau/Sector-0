package com.sector0.client.map;

import com.mojang.blaze3d.platform.InputConstants;
import com.sector0.client.map.SatelliteTileCache.CellSample;
import com.sector0.client.map.SatelliteTileCache.TileColumnData;
import com.sector0.client.map.SatelliteTileCache.TileKey;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.CabExclusionZoneDef;
import com.sector0.client.model.VehicleSpec.DeployKind;
import com.sector0.client.model.VehicleSpec.IndirectFireSpec;
import com.sector0.client.model.VehicleSpec.MlrsFireMode;
import com.sector0.client.model.VehicleSpec.NationId;
import com.sector0.client.model.VehicleSpec.PropellantChargeDef;
import com.sector0.client.model.VehicleSpec.RocketMotorDef;
import com.sector0.client.model.VehicleSpec.ShellDef;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Limits;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.DeployToggle;
import com.sector0.client.protocol.Sector0Messages.IndirectAimRequest;
import com.sector0.client.protocol.Sector0Messages.IndirectFireOrder;
import com.sector0.client.protocol.Sector0Messages.IndirectSolution;
import com.sector0.client.protocol.Sector0Messages.LaserSpotBlip;
import com.sector0.client.protocol.Sector0Messages.MapBlip;
import com.sector0.client.protocol.Sector0Messages.MapTileRequestEntry;
import com.sector0.client.protocol.Sector0Messages.MapTilesRequest;
import com.sector0.client.protocol.Sector0Messages.MrsiRoundPlan;
import com.sector0.client.protocol.Sector0Messages.TacticalMapSnapshot;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.ActiveProjectile;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.VehicleClientEntity;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
import java.util.function.Consumer;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.GuiPipeline;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;

/**
 * Tilted 3D tactical satellite artillery tablet ({@code M} key screen) styled in NATO СУО (cyan/slate)
 * or RU АСУНО (warm amber/olive) palettes with 3D extruded terrain/objects and 3D ballistic arcs.
 *
 * <p>Strict anti-radar invariant: enemy &amp; ally blips are rendered EXCLUSIVELY from server-authoritative
 * {@link TacticalMapSnapshot} ({@code 0x12}); {@link ClientWorldState#vehicles()} is NEVER iterated.
 */
public final class ArtilleryMapScreen extends Screen {
	public static final int MODE_SPG_POINT = 0;
	public static final int MODE_SPG_MRSI = 1;
	public static final int MODE_MLRS_AREA = 2;
	public static final int MODE_MLRS_CREEPING_LINE = 3;
	public static final int MODE_MLRS_MULTI_TARGET = 4;

	public static final int ARC_LOW = 0;
	public static final int ARC_HIGH = 1;
	public static final int CHARGE_AUTO = 0xFF;

	public static final int ORDER_EXECUTE = 0;
	public static final int ORDER_CANCEL = 1;
	public static final int ORDER_RELOAD_POD = 2;

	public static final int REJECT_OUT_OF_RANGE = 1;
	public static final int REJECT_TOO_CLOSE = 2;
	public static final int REJECT_OBSTACLE_BLOCKED = 3;
	public static final int REJECT_YAW_LIMIT = 4;
	public static final int REJECT_CAB_HAZARD = 5;
	public static final int REJECT_FCC_DISABLED = 6;
	public static final int REJECT_NOT_DEPLOYED = 7;

	public static final int UNIT_KIND_MBT = 0;
	public static final int UNIT_KIND_SPG = 1;
	public static final int UNIT_KIND_MLRS = 2;
	public static final int UNIT_KIND_INFANTRY = 3;

	public static final double MIN_ZOOM = 0.5;
	public static final double MAX_ZOOM = 4.0;
	public static final double BASE_PIXELS_PER_METER = 0.75;
	public static final double TILT_PITCH_DEG = 38.0;
	public static final double TILT_PITCH_RAD = Math.toRadians(TILT_PITCH_DEG);
	public static final double TILT_Y_SCALE = Math.cos(TILT_PITCH_RAD);
	public static final double TILT_HEIGHT_SCALE = Math.sin(TILT_PITCH_RAD);
	public static final float MIN_ZONE_RADIUS_M = 25.0f;
	public static final float MAX_ZONE_RADIUS_M = 90.0f;
	public static final float DEFAULT_ZONE_RADIUS_M = 45.0f;
	public static final String MAP_NO_TARGET_HINT = "ЛКМ — цель · Колесо — карта · Пробел — огонь";

	private static final double GRAVITY_MPS2 = 9.81;
	private static final double BALLISTIC_DT_S = 0.05;
	private static final double GOLDEN_INV_PHI = 0.6180339887498949;
	private static final int GOLDEN_ITERS = 14;
	private static final int ROOT_ITERS = 16;
	private static final double ROOT_TOL_M = 0.25;
	private static final long DRAG_AIM_THROTTLE_MS = 100L;
	private static final float SPOT_DURATION_S = 10.0f;
	private static final int ARC_CACHE_CAPACITY = 16;

	public record MapViewport(
		int x,
		int y,
		int width,
		int height,
		double centerWorldX,
		double centerWorldZ,
		double zoom
	) {
		public double pixelsPerMeter() {
			return BASE_PIXELS_PER_METER * Math.clamp(Double.isFinite(zoom) ? zoom : 1.0, MIN_ZOOM, MAX_ZOOM);
		}

		public double viewRadiusMeters() {
			double pxPerM = Math.max(1e-6, pixelsPerMeter());
			double halfX = Math.max(1, width) * 0.5 / pxPerM;
			double halfZ = Math.max(1, height) * 0.5 / (pxPerM * TILT_Y_SCALE);
			return Math.hypot(halfX, halfZ);
		}

		public boolean contains(double mx, double my) {
			return mx >= x && mx < x + width && my >= y && my < y + height;
		}
	}

	/**
	 * Sampled 3D ballistic trajectory arc in world coordinates (meters).
	 */
	public record BallisticArc3D(
		List<double[]> points,
		double apexY,
		double apexX,
		double apexZ,
		double flightTimeS,
		double impactX,
		double impactY,
		double impactZ,
		float solvedPitchRad,
		int resolvedCharge,
		boolean solved
	) {
	}

	private record Sim2DResult(double rangeM, double flightTimeS, double apexY) {
	}

	private record ChargeSpeed(int index, double v0) {
	}

	private record Theme(
		String systemTag,
		int screenBackdrop,
		int panelBg,
		int headerBg,
		int mapBg,
		int buttonBg,
		int buttonHoverBg,
		int buttonActiveBg,
		int border,
		int gridLine,
		int accent,
		int ready,
		int warn,
		int danger,
		int textBright,
		int textMuted,
		int textDim,
		int allyBlip,
		int laserColor
	) {
		static final Theme NATO_SUO = new Theme(
			"СУО",
			0xB404080D,
			0xE8080E14,
			0xF00D1822,
			0xFF0A1118,
			0xD8111E28,
			0xEE182E3E,
			0xEE1A3C4C,
			0x884A7C96,
			0x304A7C96,
			0xFF56DCF2,
			0xFF4BE365,
			0xFFF2BE38,
			0xFFE84242,
			0xFFEBF4FA,
			0xFF8EA8BA,
			0xFF5E7382,
			0xFF48D8E8,
			0xFFFFE048
		);

		static final Theme RU_ASUNO = new Theme(
			"АСУНО",
			0xB4060A05,
			0xE80B100A,
			0xF0131C11,
			0xFF0C120B,
			0xD8162014,
			0xEE22311E,
			0xEE35421D,
			0x887C8A58,
			0x307C8A58,
			0xFFF2BE38,
			0xFF6CE060,
			0xFFEE8428,
			0xFFE84242,
			0xFFF4F2E4,
			0xFFA2AA8C,
			0xFF6C745B,
			0xFF5CE08C,
			0xFFFFE048
		);

		static Theme forNation(NationId nation) {
			return nation == NationId.RU ? RU_ASUNO : NATO_SUO;
		}
	}

	private record PanelButton(
		int x,
		int y,
		int w,
		int h,
		String label,
		boolean active,
		boolean enabled,
		int accentOverride,
		Runnable onClick
	) {
		boolean contains(double mx, double my) {
			return mx >= x && mx < x + w && my >= y && my < y + h;
		}
	}

	private record LayoutRects(
		int mapX, int mapY, int mapW, int mapH,
		int panelX, int panelY, int panelW, int panelH
	) {
	}

	/**
	 * Headless interactive map state &amp; input controller (zero Minecraft {@code Screen} singleton dependency)
	 * driving camera pan/zoom, MMB drag, 3D roof picking, target queues, and fire-control packet dispatch.
	 */
	public static final class MapController {
		final ClientWorldState worldState;
		final VehicleAssetRegistry assets;
		final SatelliteTileCache tileCache;
		final Consumer<ClientMessage> packetSender;
		final Map<String, BallisticArc3D> arcCache = new LinkedHashMap<>(ARC_CACHE_CAPACITY + 2, 0.75f, true) {
			@Override
			protected boolean removeEldestEntry(Map.Entry<String, BallisticArc3D> eldest) {
				return size() > ARC_CACHE_CAPACITY;
			}
		};

		double centerWorldX;
		double centerWorldZ;
		double refGroundY = SatelliteTileCache.DEFAULT_UNLOADED_Y;
		double zoom = 1.0;
		boolean cameraInitialized;
		boolean lastDeployedState;

		int fireMode = MODE_SPG_POINT;
		int arc = ARC_LOW;
		int chargeIndex = CHARGE_AUTO;
		int mrsiRounds = 3;
		int salvoCount = 6;
		float zoneRadiusM = DEFAULT_ZONE_RADIUS_M;
		double[] targetA;
		double[] targetB;
		final List<double[]> extraTargets = new ArrayList<>();
		String initializedSpecId;

		boolean panningMmb;
		boolean panningRmb;
		double rmbStartX;
		double rmbStartY;
		boolean rmbMoved;
		boolean draggingCreepLmb;
		long lastDragAimSentMs;

		public MapController(
			ClientWorldState worldState,
			VehicleAssetRegistry assets,
			SatelliteTileCache tileCache,
			Consumer<ClientMessage> packetSender
		) {
			this.worldState = Objects.requireNonNull(worldState, "worldState");
			this.assets = Objects.requireNonNull(assets, "assets");
			this.tileCache = Objects.requireNonNull(tileCache, "tileCache");
			this.packetSender = Objects.requireNonNull(packetSender, "packetSender");
			syncInitialVehicleState();
		}

		public double centerWorldX() {
			return centerWorldX;
		}

		public double centerWorldZ() {
			return centerWorldZ;
		}

		public double refGroundY() {
			return refGroundY;
		}

		public double zoom() {
			return zoom;
		}

		public int arc() {
			return arc;
		}

		public int fireMode() {
			return fireMode;
		}

		public MapViewport viewportFor(int screenW, int screenH) {
			LayoutRects r = computeLayout(screenW, screenH);
			return new MapViewport(r.mapX(), r.mapY(), r.mapW(), r.mapH(), centerWorldX, centerWorldZ, zoom);
		}

		public void syncInitialVehicleState() {
			VehicleClientEntity veh = currentVehicle();
			VehicleSpec spec = currentVehicleSpec();
			if (veh == null || spec == null || spec.indirectFire() == null) {
				return;
			}
			if (!cameraInitialized) {
				double[] pos = veh.currState().pos();
				centerWorldX = pos[0];
				centerWorldZ = pos[2];
				CellSample startCell = tileCache.sampleCell(pos[0], pos[2]);
				refGroundY = startCell.loaded() ? startCell.baseY() : Math.floor(pos[1]);
				lastDeployedState = (veh.extFlags() & Sector0Flags.EXT_FLAG_DEPLOYED) != 0;
				cameraInitialized = true;
			}
			if (!spec.id().equals(initializedSpecId)) {
				initializedSpecId = spec.id();
				double[] pos = veh.currState().pos();
				CellSample startCell = tileCache.sampleCell(pos[0], pos[2]);
				refGroundY = startCell.loaded() ? startCell.baseY() : Math.floor(pos[1]);
				lastDeployedState = (veh.extFlags() & Sector0Flags.EXT_FLAG_DEPLOYED) != 0;
				IndirectFireSpec ind = spec.indirectFire();
				if (ind.mlrsMode() == MlrsFireMode.MULTI_TARGET_GMLRS) {
					fireMode = MODE_MLRS_MULTI_TARGET;
					arc = defaultArcFor(spec);
					chargeIndex = CHARGE_AUTO;
				} else if (ind.mlrsMode() == MlrsFireMode.AREA_CREEPING_SALVO) {
					fireMode = MODE_MLRS_AREA;
					arc = ARC_LOW;
					chargeIndex = CHARGE_AUTO;
					salvoCount = ind.salvoPresets().isEmpty()
						? 6
						: ind.salvoPresets().get(Math.min(1, ind.salvoPresets().size() - 1));
				} else {
					fireMode = MODE_SPG_POINT;
					arc = defaultArcFor(spec);
					chargeIndex = CHARGE_AUTO;
					mrsiRounds = Math.min(3, Math.max(0, ind.mrsiMaxRounds()));
				}
				clearTargets();
				arcCache.clear();
			}
		}

		public boolean onMapMouseClicked(int button, double mx, double my, MapViewport vp) {
			if (!vp.contains(mx, my)) {
				return false;
			}
			if (button == 2) {
				panningMmb = true;
				return true;
			}
			if (button == 1) {
				panningRmb = true;
				rmbStartX = mx;
				rmbStartY = my;
				rmbMoved = false;
				return true;
			}
			if (button == 0) {
				VehicleSpec spec = currentVehicleSpec();
				if (spec == null || spec.indirectFire() == null) {
					return true;
				}
				handleMapLeftClick(spec, pickWorld3D(mx, my, vp));
				return true;
			}
			return false;
		}

		public boolean onMapMouseDragged(int button, double mx, double my, double dragX, double dragY, MapViewport vp) {
			if (panningMmb && button == 2) {
				panByScreenDelta(dragX, dragY, vp);
				return true;
			}
			if (panningRmb && button == 1) {
				panByScreenDelta(dragX, dragY, vp);
				if (Math.hypot(mx - rmbStartX, my - rmbStartY) >= 4.0) {
					rmbMoved = true;
				}
				return true;
			}
			if (draggingCreepLmb && button == 0 && fireMode == MODE_MLRS_CREEPING_LINE && targetA != null) {
				if (vp.contains(mx, my)) {
					targetB = pickWorld3D(mx, my, vp);
					long now = System.currentTimeMillis();
					if (now - lastDragAimSentMs >= DRAG_AIM_THROTTLE_MS) {
						lastDragAimSentMs = now;
						sendCurrentAimRequest();
					}
				}
				return true;
			}
			return false;
		}

		public boolean onMapMouseReleased(int button, double mx, double my, MapViewport vp) {
			if (button == 2 && panningMmb) {
				panningMmb = false;
				return true;
			}
			if (button == 1 && panningRmb) {
				panningRmb = false;
				if (!rmbMoved && fireMode == MODE_MLRS_MULTI_TARGET) {
					removeMultiTargetNear(mx, my, vp);
				}
				return true;
			}
			if (button == 0 && draggingCreepLmb) {
				draggingCreepLmb = false;
				if (targetA != null) {
					sendCurrentAimRequest();
				}
				return true;
			}
			return false;
		}

		public boolean onMapMouseScrolled(
			double mouseX,
			double mouseY,
			double scrollY,
			boolean shiftDown,
			int screenW,
			int screenH
		) {
			if (!Double.isFinite(scrollY) || scrollY == 0.0) {
				return false;
			}
			MapViewport vp = viewportFor(screenW, screenH);
			if (!vp.contains(mouseX, mouseY)) {
				return false;
			}
			if (shiftDown && fireMode == MODE_MLRS_AREA) {
				float delta = scrollY > 0.0 ? 5.0f : -5.0f;
				zoneRadiusM = Math.clamp(zoneRadiusM + delta, MIN_ZONE_RADIUS_M, MAX_ZONE_RADIUS_M);
				sendCurrentAimRequest();
				return true;
			}
			// Zoom anchored 1:1 around cursor ground position on the tilted plane.
			double[] before = screenToWorld3D(mouseX, mouseY, refGroundY, vp);
			double factor = scrollY > 0.0 ? 1.15 : (1.0 / 1.15);
			zoom = Math.clamp(zoom * factor, MIN_ZOOM, MAX_ZOOM);
			MapViewport afterVp = viewportFor(screenW, screenH);
			double[] after = screenToWorld3D(mouseX, mouseY, refGroundY, afterVp);
			centerWorldX += before[0] - after[0];
			centerWorldZ += before[2] - after[2];
			return true;
		}

		public boolean onKeyPressed(int key) {
			VehicleClientEntity ownVeh = currentVehicle();
			VehicleSpec spec = currentVehicleSpec();
			if (ownVeh == null || spec == null || spec.indirectFire() == null) {
				return false;
			}
			IndirectFireSpec indirect = spec.indirectFire();

			if (key == InputConstants.KEY_SPACE) {
				boolean fccDisabled = (ownVeh.extFlags() & Sector0Flags.EXT_FLAG_FCC_DISABLED) != 0;
				IndirectSolution sol = activeSolution(ownVeh.vehicleId());
				if (canExecuteSolution(fccDisabled, targetA != null, sol)) {
					sendExecuteOrder(ownVeh.vehicleId());
				}
				return true;
			}
			if (key == InputConstants.KEY_BACKSPACE) {
				sendCancelOrder(ownVeh.vehicleId());
				return true;
			}
			if (key == InputConstants.KEY_N) {
				toggleDeploy(ownVeh, spec);
				return true;
			}
			if (key == InputConstants.KEY_J) {
				if (shouldShowArcControl(spec)) {
					arc = arc == ARC_LOW ? ARC_HIGH : ARC_LOW;
					sendCurrentAimRequest();
				}
				return true;
			}
			if (key == InputConstants.KEY_Q || key == InputConstants.KEY_E) {
				int step = key == InputConstants.KEY_E ? 1 : -1;
				if (shouldShowSalvoControl(spec)) {
					cycleSalvoPreset(indirect, step);
					sendCurrentAimRequest();
				} else if (shouldShowChargeControl(spec, activePrimaryShell(spec, ownVeh.currState()))) {
					cycleCharge(spec, ownVeh, step);
					sendCurrentAimRequest();
				}
				return true;
			}
			if (key == InputConstants.KEY_TAB) {
				cycleModeOrArc(indirect);
				sendCurrentAimRequest();
				return true;
			}
			if (key == InputConstants.KEY_DELETE || key == InputConstants.KEY_C) {
				clearTargets();
				return true;
			}
			if (shouldShowSalvoControl(spec)) {
				int presetIdx = switch (key) {
					case InputConstants.KEY_1 -> 0;
					case InputConstants.KEY_2 -> 1;
					case InputConstants.KEY_3 -> 2;
					case InputConstants.KEY_4 -> 3;
					case InputConstants.KEY_5 -> 4;
					default -> -1;
				};
				if (presetIdx >= 0 && presetIdx < indirect.salvoPresets().size()) {
					salvoCount = indirect.salvoPresets().get(presetIdx);
					sendCurrentAimRequest();
					return true;
				}
			}
			return false;
		}

		void panByScreenDelta(double dragX, double dragY, MapViewport vp) {
			double scale = Math.max(1e-6, vp.pixelsPerMeter());
			centerWorldX -= dragX / scale;
			centerWorldZ -= dragY / (scale * TILT_Y_SCALE);
		}

		/**
		 * Picks the front-most visible 3D terrain or roof surface under screen cursor {@code (mx, my)}.
		 */
		double[] pickWorld3D(double mx, double my, MapViewport vp) {
			double[] ground = screenToWorld3D(mx, my, refGroundY, vp);
			double wx = ground[0];
			double wzBase = ground[2];
			int step = Math.max(1, tileCache.activeStepBlocks());
			double cellHalf = Math.max(1.5, step * vp.pixelsPerMeter() * TILT_Y_SCALE * 0.5);

			boolean found = false;
			double bestY = SatelliteTileCache.DEFAULT_UNLOADED_Y;
			double bestZ = wzBase;

			// Walk north-to-south matching painter's order so the southernmost occluding roof/wall wins.
			for (int dz = -16; dz <= 80; dz += step) {
				double probeZ = wzBase + dz;
				CellSample cell = tileCache.sampleCell(wx, probeZ);
				if (!cell.loaded()) {
					continue;
				}
				double syRoof = worldToScreen3D(wx, cell.topY(), probeZ, refGroundY, vp)[1];
				CellSample south = tileCache.sampleCell(wx, probeZ + step);
				int southY = south.loaded() ? south.topY() : cell.baseY();
				double syBase = worldToScreen3D(wx, Math.min(cell.topY(), southY), probeZ + step, refGroundY, vp)[1];
				if (my >= syRoof - cellHalf && my <= syBase + cellHalf) {
					bestY = cell.topY();
					bestZ = probeZ;
					found = true;
				}
			}
			if (found) {
				return new double[] {wx, bestY, bestZ};
			}
			return tileCache.pickWorldPosition(wx, wzBase);
		}

		void handleMapLeftClick(VehicleSpec spec, double[] picked) {
			IndirectFireSpec indirect = spec.indirectFire();
			if (fireMode == MODE_MLRS_CREEPING_LINE) {
				if (targetA == null || targetB != null) {
					targetA = picked;
					targetB = null;
					draggingCreepLmb = true;
				} else {
					targetB = picked;
				}
			} else if (fireMode == MODE_MLRS_MULTI_TARGET) {
				int maxTargets = Math.max(1, indirect.maxTargets());
				if (targetA == null) {
					targetA = picked;
				} else if (1 + extraTargets.size() < maxTargets) {
					extraTargets.add(picked);
				} else if (!extraTargets.isEmpty()) {
					extraTargets.set(extraTargets.size() - 1, picked);
				} else {
					targetA = picked;
				}
			} else {
				targetA = picked;
				targetB = null;
			}
			sendCurrentAimRequest();
		}

		void removeMultiTargetNear(double screenX, double screenY, MapViewport vp) {
			List<double[]> all = collectAllTargets();
			int hitIdx = -1;
			double bestDist = 16.0;
			for (int i = 0; i < all.size(); i++) {
				double[] pt = all.get(i);
				double[] sc = worldToScreen3D(pt[0], pt[1], pt[2], refGroundY, vp);
				double d = Math.hypot(sc[0] - screenX, sc[1] - screenY);
				if (d <= bestDist) {
					bestDist = d;
					hitIdx = i;
				}
			}
			if (hitIdx < 0) {
				return;
			}
			if (hitIdx == 0) {
				targetA = extraTargets.isEmpty() ? null : extraTargets.removeFirst();
			} else {
				extraTargets.remove(hitIdx - 1);
			}
			if (targetA != null) {
				sendCurrentAimRequest();
			}
		}

		void popLastTarget() {
			if (!extraTargets.isEmpty()) {
				extraTargets.removeLast();
			} else {
				targetA = null;
			}
			if (targetA != null) {
				sendCurrentAimRequest();
			}
		}

		void clearTargets() {
			targetA = null;
			targetB = null;
			extraTargets.clear();
			draggingCreepLmb = false;
		}

		IndirectSolution activeSolution(int vehicleId) {
			if (targetA == null) {
				return null;
			}
			return worldState.latestIndirectSolution()
				.filter(s -> s.vehicleId() == vehicleId)
				.orElse(null);
		}

		void sendCurrentAimRequest() {
			if (targetA == null) {
				return;
			}
			VehicleClientEntity ownVeh = currentVehicle();
			VehicleSpec spec = currentVehicleSpec();
			if (ownVeh == null || spec == null || spec.indirectFire() == null) {
				return;
			}
			packetSender.accept(buildAimRequest(
				ownVeh.vehicleId(), spec, fireMode, arc, chargeIndex, mrsiRounds,
				salvoCount, zoneRadiusM, targetA, Optional.ofNullable(targetB), extraTargets
			));
		}

		void sendExecuteOrder(int vehicleId) {
			packetSender.accept(new IndirectFireOrder(vehicleId, ORDER_EXECUTE));
		}

		void sendCancelOrder(int vehicleId) {
			packetSender.accept(new IndirectFireOrder(vehicleId, ORDER_CANCEL));
		}

		void toggleDeploy(VehicleClientEntity ownVeh, VehicleSpec spec) {
			if (spec.deploy() == null || spec.deploy().kind() == DeployKind.NONE) {
				return;
			}
			boolean deployedOrDeploying = (ownVeh.extFlags()
				& (Sector0Flags.EXT_FLAG_DEPLOYED | Sector0Flags.EXT_FLAG_DEPLOYING)) != 0;
			packetSender.accept(new DeployToggle(ownVeh.vehicleId(), !deployedOrDeploying));
		}

		void cycleCharge(VehicleSpec spec, VehicleClientEntity ownVeh, int step) {
			int count = activeChargeCount(spec, ownVeh.currState());
			if (count <= 1) {
				chargeIndex = CHARGE_AUTO;
				return;
			}
			int cur = chargeIndex == CHARGE_AUTO ? -1 : Math.clamp(chargeIndex, 0, count - 1);
			int next = Math.floorMod(cur + 1 + step, count + 1) - 1;
			chargeIndex = next < 0 ? CHARGE_AUTO : next;
		}

		void cycleSalvoPreset(IndirectFireSpec indirect, int step) {
			List<Integer> presets = indirect.salvoPresets();
			if (presets.size() <= 1) {
				return;
			}
			int idx = Math.max(0, presets.indexOf(salvoCount));
			salvoCount = presets.get(Math.floorMod(idx + step, presets.size()));
		}

		void cycleModeOrArc(IndirectFireSpec indirect) {
			if (indirect.mlrsMode() == MlrsFireMode.MULTI_TARGET_GMLRS) {
				if (indirect.allowHighAngle()) {
					arc = arc == ARC_LOW ? ARC_HIGH : ARC_LOW;
				}
			} else if (indirect.mlrsMode() == MlrsFireMode.AREA_CREEPING_SALVO) {
				fireMode = fireMode == MODE_MLRS_AREA ? MODE_MLRS_CREEPING_LINE : MODE_MLRS_AREA;
				if (fireMode == MODE_MLRS_AREA) {
					targetB = null;
				}
			} else if (indirect.mlrsMode() == MlrsFireMode.NONE) {
				if (indirect.mrsiMaxRounds() >= 2) {
					if (fireMode == MODE_SPG_POINT && arc == ARC_LOW && indirect.allowHighAngle()) {
						arc = ARC_HIGH;
					} else if (fireMode == MODE_SPG_POINT) {
						fireMode = MODE_SPG_MRSI;
						mrsiRounds = Math.min(3, indirect.mrsiMaxRounds());
					} else {
						fireMode = MODE_SPG_POINT;
						arc = ARC_LOW;
					}
				} else if (indirect.allowHighAngle()) {
					arc = arc == ARC_LOW ? ARC_HIGH : ARC_LOW;
				}
			}
		}

		BallisticArc3D resolvePrimaryArc3D(
			double[] origin,
			double[] target,
			VehicleSpec spec,
			ShellDef shell,
			IndirectSolution sol
		) {
			if (sol != null && (sol.feasible() || sol.obstacleHit().isPresent()) && sol.flightTimeS() > 0.05f) {
				String shellId = shell != null ? shell.id() : "";
				String key = String.format(
					Locale.ROOT, "S:%s:%d:%d:%d:%d:%d:%.4f:%.4f:%d",
					shellId,
					Math.round(origin[0]), Math.round(origin[1]), Math.round(origin[2]),
					Math.round(target[0]), Math.round(target[2]),
					sol.targetYawRad(), sol.targetPitchRad(), sol.resolvedCharge()
				);
				return arcCache.computeIfAbsent(key, ignored ->
					sampleBallisticArc3D(
						origin, target, sol.targetYawRad(), sol.targetPitchRad(),
						shell, sol.resolvedCharge(), sol.flightTimeS(), 48
					)
				);
			}
			return resolveSecondaryArc3D(origin, target, spec, shell);
		}

		BallisticArc3D resolveSecondaryArc3D(
			double[] origin,
			double[] target,
			VehicleSpec spec,
			ShellDef shell
		) {
			String shellId = shell != null ? shell.id() : "";
			String key = String.format(
				Locale.ROOT, "P:%s:%d:%d:%d:%d:%d:%d:%d:%d",
				shellId,
				Math.round(origin[0]), Math.round(origin[1]), Math.round(origin[2]),
				Math.round(target[0]), Math.round(target[1]), Math.round(target[2]),
				arc, chargeIndex
			);
			return arcCache.computeIfAbsent(key, ignored ->
				solveLocalPreviewArc3D(origin, target, spec, shell, arc, chargeIndex, 44)
			);
		}

		double sampleTerrainY(double wx, double wz, double fallbackY) {
			CellSample cell = tileCache.sampleCell(wx, wz);
			return cell.loaded() ? cell.topY() : fallbackY;
		}

		List<double[]> collectAllTargets() {
			if (targetA == null) {
				return List.of();
			}
			List<double[]> out = new ArrayList<>(1 + extraTargets.size());
			out.add(targetA);
			out.addAll(extraTargets);
			return out;
		}

		VehicleClientEntity currentVehicle() {
			SeatBinding seat = worldState.localSeat().orElse(null);
			return seat == null ? null : worldState.vehicle(seat.vehicleId()).orElse(null);
		}

		VehicleSpec currentVehicleSpec() {
			VehicleClientEntity veh = currentVehicle();
			if (veh == null) {
				return null;
			}
			try {
				return assets.get(veh.specId()).spec();
			} catch (RuntimeException ignored) {
				return null;
			}
		}
	}

	private final MapController map;
	private final List<PanelButton> panelButtons = new ArrayList<>();

	public ArtilleryMapScreen(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		SatelliteTileCache tileCache,
		Consumer<ClientMessage> packetSender
	) {
		super(Component.literal("Тактическая карта артиллерии"));
		this.map = new MapController(worldState, assets, tileCache, packetSender);
	}

	/**
	 * Returns {@code true} when the local player is seated in a vehicle whose {@link VehicleSpec}
	 * enables the tactical artillery satellite tablet ({@code supportsArtilleryMap}).
	 */
	public static boolean canOpen(ClientWorldState worldState, VehicleAssetRegistry assets) {
		if (worldState == null || assets == null) {
			return false;
		}
		SeatBinding seat = worldState.localSeat().orElse(null);
		if (seat == null) {
			return false;
		}
		VehicleClientEntity vehicle = worldState.vehicle(seat.vehicleId()).orElse(null);
		if (vehicle == null) {
			return false;
		}
		try {
			VehicleSpec spec = assets.get(vehicle.specId()).spec();
			return spec.indirectFire() != null && spec.indirectFire().supportsArtilleryMap();
		} catch (RuntimeException ignored) {
			return false;
		}
	}

	/**
	 * Returns the default indirect trajectory arc branch for {@code spec}. Always starts on
	 * {@link #ARC_LOW} (including HIMARS, where low arc covers 26..2574 m instead of high arc's >2359 m floor).
	 */
	public static int defaultArcFor(VehicleSpec spec) {
		return ARC_LOW;
	}

	public static boolean shouldShowMrsiControl(VehicleSpec spec) {
		return spec != null
			&& spec.indirectFire() != null
			&& spec.indirectFire().mlrsMode() == MlrsFireMode.NONE
			&& spec.indirectFire().mrsiMaxRounds() >= 2;
	}

	public static boolean shouldShowArcControl(VehicleSpec spec) {
		return spec != null
			&& spec.indirectFire() != null
			&& spec.indirectFire().allowHighAngle();
	}

	public static boolean shouldShowSalvoControl(VehicleSpec spec) {
		return spec != null
			&& spec.indirectFire() != null
			&& spec.indirectFire().mlrsMode() == MlrsFireMode.AREA_CREEPING_SALVO
			&& spec.indirectFire().salvoPresets().size() > 1;
	}

	public static boolean shouldShowChargeControl(VehicleSpec spec, ShellDef shell) {
		return spec != null
			&& spec.indirectFire() != null
			&& spec.indirectFire().mlrsMode() == MlrsFireMode.NONE
			&& shell != null
			&& shell.propellantCharges().size() > 1;
	}

	/**
	 * Projects 3D world point {@code (worldX, worldY, worldZ)} into screen pixels inside {@code viewport}
	 * using crisp 38-degree tilted oblique projection relative to ground plane {@code refY}.
	 */
	public static double[] worldToScreen3D(
		double worldX,
		double worldY,
		double worldZ,
		double refY,
		MapViewport viewport
	) {
		Objects.requireNonNull(viewport, "viewport");
		double scale = viewport.pixelsPerMeter();
		double cx = viewport.x() + viewport.width() * 0.5;
		double cy = viewport.y() + viewport.height() * 0.5;
		return new double[] {
			cx + (worldX - viewport.centerWorldX()) * scale,
			cy + (worldZ - viewport.centerWorldZ()) * (scale * TILT_Y_SCALE)
				- (worldY - refY) * (scale * TILT_HEIGHT_SCALE)
		};
	}

	/**
	 * Exact inverse of {@link #worldToScreen3D} onto the horizontal ground plane {@code worldY == refY}.
	 * Returns {@code [worldX, refY, worldZ]}.
	 */
	public static double[] screenToWorld3D(double screenX, double screenY, double refY, MapViewport viewport) {
		Objects.requireNonNull(viewport, "viewport");
		double scale = Math.max(1e-6, viewport.pixelsPerMeter());
		double cx = viewport.x() + viewport.width() * 0.5;
		double cy = viewport.y() + viewport.height() * 0.5;
		return new double[] {
			viewport.centerWorldX() + (screenX - cx) / scale,
			refY,
			viewport.centerWorldZ() + (screenY - cy) / (scale * TILT_Y_SCALE)
		};
	}

	/**
	 * Projects world horizontal coordinates {@code (worldX, worldZ)} onto the tilted ground plane.
	 * North ({@code -Z}) maps upward; East ({@code +X}) maps rightward.
	 */
	public static double[] worldToScreen(double worldX, double worldZ, MapViewport viewport) {
		return worldToScreen3D(worldX, 0.0, worldZ, 0.0, viewport);
	}

	/**
	 * Inverse of {@link #worldToScreen(double, double, MapViewport)}: converts screen pixel {@code (screenX, screenY)}
	 * to world horizontal coordinates {@code [worldX, worldZ]}.
	 */
	public static double[] screenToWorld(double screenX, double screenY, MapViewport viewport) {
		double[] w = screenToWorld3D(screenX, screenY, 0.0, viewport);
		return new double[] {w[0], w[2]};
	}

	/**
	 * Formats {@link IndirectSolution#rejectReason()} wire codes ({@code 0..7}) into concise Russian status tags.
	 * Matches Rust {@code reject_reason_to_wire}:
	 * {@code 0=None, 1=OutOfRange, 2=TooClose, 3=ObstacleBlocked, 4=YawLimit, 5=CabHazard, 6=FccDisabled, 7=NotDeployed}.
	 */
	public static String formatRejectReason(int rejectReason) {
		return switch (rejectReason) {
			case 0 -> "ОК";
			case REJECT_OUT_OF_RANGE -> "ВНЕ ДАЛЬНОСТИ";
			case REJECT_TOO_CLOSE -> "СЛИШКОМ БЛИЗКО";
			case REJECT_OBSTACLE_BLOCKED -> "ПЕРЕКРЫТО";
			case REJECT_YAW_LIMIT -> "ПРЕДЕЛ АЗИМУТА";
			case REJECT_CAB_HAZARD -> "ЗОНА КАБИНЫ";
			case REJECT_FCC_DISABLED -> "СУО ОТКЛЮЧЕНА";
			case REJECT_NOT_DEPLOYED -> "НУЖНЫ ОПОРЫ";
			default -> "ОТКАЗ (" + rejectReason + ")";
		};
	}

	public static String formatRejectHint(int rejectReason) {
		return switch (rejectReason) {
			case REJECT_OUT_OF_RANGE -> "Цель дальше макс. дальности";
			case REJECT_TOO_CLOSE -> "Ближе мин. дистанции (см. дугу)";
			case REJECT_OBSTACLE_BLOCKED -> "Препятствие на траектории";
			case REJECT_YAW_LIMIT -> "Поверните корпус на цель";
			case REJECT_CAB_HAZARD -> "Сектор кабины — разверните машину";
			case REJECT_FCC_DISABLED -> "Повреждён компьютер СУО";
			case REJECT_NOT_DEPLOYED -> "Нажмите «Развернуть и огонь»";
			default -> "";
		};
	}

	public static String formatStatusLabel(
		boolean fccDisabled,
		boolean activeSalvo,
		boolean hasTarget,
		boolean needsDeploy,
		VehicleState st,
		IndirectSolution sol
	) {
		if (fccDisabled) {
			return "СУО ОТКЛЮЧЕНА";
		}
		if (activeSalvo) {
			return "ЗАЛП";
		}
		if (!hasTarget) {
			return "НЕТ ЦЕЛИ";
		}
		if (sol == null) {
			return needsDeploy ? "НУЖНЫ ОПОРЫ" : "РАСЧЁТ...";
		}
		if (sol.obstacleHit().isPresent()) {
			return "ПЕРЕКРЫТО";
		}
		if (!sol.feasible()) {
			return formatRejectReason(sol.rejectReason());
		}
		return isBarrelReady(st, sol) ? "ГОТОВ" : "НАВЕДЕНИЕ";
	}

	public static String formatPrimaryActionLabel(boolean activeSalvo, boolean autoDeploy) {
		if (activeSalvo) {
			return "СТОП [BKSP]";
		}
		return autoDeploy ? "РАЗВЕРНУТЬ И ОГОНЬ" : "ОГОНЬ [SPACE]";
	}

	/**
	 * Returns whether the EXECUTE action should be enabled for the current solver reply.
	 * Matches Spacebar &amp; server auto-deploy on undeployed vehicles ({@code rejectReason == 7}).
	 */
	public static boolean canExecuteSolution(boolean fccDisabled, boolean hasTarget, IndirectSolution sol) {
		return !fccDisabled
			&& hasTarget
			&& (sol == null || sol.feasible() || sol.rejectReason() == REJECT_NOT_DEPLOYED);
	}

	/**
	 * Computes the trajectory curve apex world Y, using the solved ballistic apex for both feasible
	 * and obstacle-blocked arcs so blocked trajectories pass through their plotted blocked marker.
	 */
	public static double resolveElevationSliceApexY(
		IndirectSolution sol,
		double originY,
		double targetY,
		double terrainMaxY,
		double totalDist,
		int arc
	) {
		if (sol != null && (sol.feasible() || sol.obstacleHit().isPresent()) && Float.isFinite(sol.apexY())) {
			return Math.max(sol.apexY(), Math.max(originY, targetY));
		}
		return terrainMaxY + Math.max(24.0, totalDist * (arc == ARC_HIGH ? 0.35 : 0.14));
	}

	/**
	 * Replays the exact server canonical 20 Hz ballistic integrator (quadratic drag + gravity + solid rocket
	 * motor boost) from {@code origin} at {@code (worldYawRad, pitchRad)} and resamples up to {@code maxSamples}
	 * world 3D points along the arc.
	 */
	public static BallisticArc3D sampleBallisticArc3D(
		double[] origin,
		double[] target,
		float worldYawRad,
		float pitchRad,
		ShellDef shell,
		int resolvedCharge,
		float expectedFlightTimeS,
		int maxSamples
	) {
		double[] orig = sanitizeVec3(origin);
		double[] targ = sanitizeVec3(target);
		int sampleCount = Math.clamp(maxSamples, 8, 96);
		double v0 = resolveLaunchSpeed(shell, resolvedCharge);
		double drag = shell != null && Float.isFinite(shell.dragCoeff()) && shell.dragCoeff() > 0.0f
			? shell.dragCoeff() : 0.0;
		RocketMotorDef motor = shell != null ? shell.rocketMotor() : null;
		double motorRem = motor != null && Float.isFinite(motor.burnTimeS()) && motor.burnTimeS() > 0.0f
			? motor.burnTimeS() : 0.0;
		double motorAccel = motor != null && Float.isFinite(motor.thrustAccelMps2()) && motor.thrustAccelMps2() > 0.0f
			? motor.thrustAccelMps2() : 0.0;
		double maxTime = effectiveMaxTimeS(shell);
		if (Float.isFinite(expectedFlightTimeS) && expectedFlightTimeS > 0.2f) {
			maxTime = Math.min(maxTime, expectedFlightTimeS + 2.5);
		}

		double cosP = Math.cos(pitchRad);
		double vx = -Math.sin(worldYawRad) * cosP * v0;
		double vy = Math.sin(pitchRad) * v0;
		double vz = -Math.cos(worldYawRad) * cosP * v0;

		double px = orig[0];
		double py = orig[1];
		double pz = orig[2];
		double apexX = px;
		double apexY = py;
		double apexZ = pz;
		double age = 0.0;

		int maxSteps = Math.clamp((int) Math.ceil(maxTime / BALLISTIC_DT_S), 1, 2400);
		List<double[]> raw = new ArrayList<>(Math.min(maxSteps + 2, 512));
		raw.add(new double[] {px, py, pz});

		boolean landed = false;
		double impactX = px;
		double impactY = py;
		double impactZ = pz;
		double tof = 0.0;

		for (int step = 0; step < maxSteps; step++) {
			double speed = Math.sqrt(vx * vx + vy * vy + vz * vz);
			double dvx = 0.0;
			double dvy = 0.0;
			double dvz = 0.0;
			if (motorRem > 0.0) {
				double burnDt = Math.min(BALLISTIC_DT_S, motorRem);
				motorRem = Math.max(0.0, motorRem - BALLISTIC_DT_S);
				if (motorAccel > 0.0 && speed > 1e-6) {
					double boost = (motorAccel * burnDt) / speed;
					dvx = vx * boost;
					dvy = vy * boost;
					dvz = vz * boost;
				}
			}
			double dragFactor = 1.0 / (1.0 + drag * speed * BALLISTIC_DT_S);
			double nvx = (vx + dvx) * dragFactor;
			double nvy = (vy + dvy) * dragFactor - GRAVITY_MPS2 * BALLISTIC_DT_S;
			double nvz = (vz + dvz) * dragFactor;

			double nx = px + (vx + nvx) * 0.5 * BALLISTIC_DT_S;
			double ny = py + (vy + nvy) * 0.5 * BALLISTIC_DT_S;
			double nz = pz + (vz + nvz) * 0.5 * BALLISTIC_DT_S;

			if (ny > apexY) {
				apexX = nx;
				apexY = ny;
				apexZ = nz;
			}

			if (nvy <= 0.0 && py >= targ[1] && ny <= targ[1] && py > ny) {
				double alpha = Math.clamp((py - targ[1]) / (py - ny), 0.0, 1.0);
				impactX = px + alpha * (nx - px);
				impactY = targ[1];
				impactZ = pz + alpha * (nz - pz);
				tof = age + alpha * BALLISTIC_DT_S;
				raw.add(new double[] {impactX, impactY, impactZ});
				landed = true;
				break;
			}

			px = nx;
			py = ny;
			pz = nz;
			vx = nvx;
			vy = nvy;
			vz = nvz;
			age += BALLISTIC_DT_S;
			raw.add(new double[] {px, py, pz});

			if (Float.isFinite(expectedFlightTimeS) && expectedFlightTimeS > 0.2f && age >= expectedFlightTimeS && vy <= 0.0) {
				impactX = px;
				impactY = py;
				impactZ = pz;
				tof = age;
				landed = true;
				break;
			}
		}

		if (!landed) {
			impactX = px;
			impactY = py;
			impactZ = pz;
			tof = age;
		}

		List<double[]> sampled = resamplePolyline(raw, sampleCount);
		return new BallisticArc3D(
			sampled, apexY, apexX, apexZ, tof, impactX, impactY, impactZ,
			pitchRad, resolvedCharge, landed
		);
	}

	/**
	 * Lightweight local 3D ballistic preview solver matching Rust {@code solve_indirect_ballistics}
	 * (golden-section max-range angle + secant/bisection root search on {@link #ARC_LOW} / {@link #ARC_HIGH}).
	 * Used for multi-target HIMARS pins {@code [2..6]} and undeployed previews before server deployment.
	 */
	public static BallisticArc3D solveLocalPreviewArc3D(
		double[] origin,
		double[] target,
		VehicleSpec spec,
		ShellDef shell,
		int arc,
		int requestedChargeIndex,
		int maxSamples
	) {
		double[] orig = sanitizeVec3(origin);
		double[] targ = sanitizeVec3(target);
		double dx = targ[0] - orig[0];
		double dz = targ[2] - orig[2];
		double targetRange = Math.hypot(dx, dz);
		if (spec == null || shell == null || targetRange < 1.0) {
			return buildFallbackParabolicArc(orig, targ, arc, maxSamples);
		}

		float worldYaw = (float) Math.atan2(-dx, -dz);
		double minPitch = Math.toRadians(spec.turret().minPitchDeg());
		double maxPitch = Math.toRadians(spec.turret().maxPitchDeg());
		if (!Double.isFinite(minPitch) || !Double.isFinite(maxPitch) || maxPitch <= minPitch) {
			return buildFallbackParabolicArc(orig, targ, arc, maxSamples);
		}

		int effectiveArc = (spec.indirectFire() != null && spec.indirectFire().allowHighAngle())
			? Math.clamp(arc, ARC_LOW, ARC_HIGH)
			: ARC_LOW;
		double drag = Float.isFinite(shell.dragCoeff()) && shell.dragCoeff() > 0.0f ? shell.dragCoeff() : 0.0;
		RocketMotorDef motor = shell.rocketMotor();
		double maxTime = effectiveMaxTimeS(shell);

		for (ChargeSpeed cand : collectChargeCandidates(shell, requestedChargeIndex)) {
			double[] solvedPitch = solvePitchForCharge(
				cand.v0(), drag, motor, minPitch, maxPitch, orig[1], targ[1], targetRange, effectiveArc, maxTime
			);
			if (solvedPitch != null) {
				return sampleBallisticArc3D(
					orig, targ, worldYaw, (float) solvedPitch[0], shell, cand.index(), (float) solvedPitch[1], maxSamples
				);
			}
		}

		return buildFallbackParabolicArc(orig, targ, effectiveArc, maxSamples);
	}

	/**
	 * Constructs a protocol-validated {@link IndirectAimRequest} normalized to the vehicle's
	 * {@link IndirectFireSpec} capabilities (SPG Point, PzH 2000 MRSI, Grad Area / Creeping Line, HIMARS Multi-Target).
	 */
	public static IndirectAimRequest buildAimRequest(
		int vehicleId,
		VehicleSpec spec,
		int requestedMode,
		int requestedArc,
		int requestedChargeIndex,
		int requestedMrsiRounds,
		int requestedSalvoCount,
		float requestedZoneRadiusM,
		double[] targetA,
		Optional<double[]> targetB,
		List<double[]> extraTargets
	) {
		Objects.requireNonNull(spec, "spec");
		Objects.requireNonNull(targetA, "targetA");
		if (targetA.length != 3) {
			throw new IllegalArgumentException("targetA must have length 3");
		}
		IndirectFireSpec indirect = spec.indirectFire();
		MlrsFireMode mlrsMode = indirect != null ? indirect.mlrsMode() : MlrsFireMode.NONE;
		int maxMrsi = indirect != null ? Math.min(Sector0Limits.MAX_MRSI_ROUNDS, Math.max(0, indirect.mrsiMaxRounds())) : 0;
		boolean allowHigh = indirect == null || indirect.allowHighAngle();
		int maxTargets = indirect != null ? Math.max(1, indirect.maxTargets()) : 1;

		int mode;
		if (mlrsMode == MlrsFireMode.MULTI_TARGET_GMLRS) {
			mode = MODE_MLRS_MULTI_TARGET;
		} else if (mlrsMode == MlrsFireMode.AREA_CREEPING_SALVO) {
			mode = requestedMode == MODE_MLRS_CREEPING_LINE ? MODE_MLRS_CREEPING_LINE : MODE_MLRS_AREA;
		} else {
			mode = (requestedMode == MODE_SPG_MRSI && maxMrsi >= 2) ? MODE_SPG_MRSI : MODE_SPG_POINT;
		}

		int arc = allowHigh ? Math.clamp(requestedArc, ARC_LOW, ARC_HIGH) : ARC_LOW;
		int chargeIdx = requestedChargeIndex == CHARGE_AUTO
			? CHARGE_AUTO
			: Math.clamp(requestedChargeIndex, 0, 7);

		int mrsiRounds = mode == MODE_SPG_MRSI
			? Math.clamp(requestedMrsiRounds, 2, maxMrsi)
			: 0;

		List<double[]> normalizedExtras = List.of();
		if (mode == MODE_MLRS_MULTI_TARGET && extraTargets != null && !extraTargets.isEmpty()) {
			int cap = Math.min(Sector0Limits.MAX_EXTRA_TARGETS, Math.max(0, maxTargets - 1));
			int take = Math.min(extraTargets.size(), cap);
			List<double[]> copied = new ArrayList<>(take);
			for (int i = 0; i < take; i++) {
				copied.add(sanitizeVec3(extraTargets.get(i)));
			}
			normalizedExtras = List.copyOf(copied);
		}

		Optional<double[]> normalizedTargetB = Optional.empty();
		if (mode == MODE_MLRS_CREEPING_LINE && targetB != null && targetB.isPresent()) {
			normalizedTargetB = Optional.of(sanitizeVec3(targetB.get()));
		}

		float zoneRadius = 0.0f;
		if (mode == MODE_MLRS_AREA) {
			float raw = Float.isFinite(requestedZoneRadiusM) ? requestedZoneRadiusM : DEFAULT_ZONE_RADIUS_M;
			zoneRadius = Math.clamp(raw, MIN_ZONE_RADIUS_M, MAX_ZONE_RADIUS_M);
		}

		int salvo;
		if (mode == MODE_MLRS_MULTI_TARGET) {
			salvo = Math.clamp(1 + normalizedExtras.size(), 1, Math.min(255, maxTargets));
		} else if (mode == MODE_MLRS_AREA || mode == MODE_MLRS_CREEPING_LINE) {
			int fallback = (indirect != null && !indirect.salvoPresets().isEmpty())
				? indirect.salvoPresets().getFirst()
				: 6;
			salvo = Math.clamp(requestedSalvoCount > 0 ? requestedSalvoCount : fallback, 1, 255);
		} else {
			salvo = 1;
		}

		return new IndirectAimRequest(
			vehicleId,
			mode,
			arc,
			chargeIdx,
			mrsiRounds,
			salvo,
			zoneRadius,
			sanitizeVec3(targetA),
			normalizedTargetB,
			normalizedExtras
		);
	}

	@Override
	public boolean isPauseScreen() {
		return false;
	}

	@Override
	public void extractBackground(GuiGraphicsExtractor gfx) {
		VehicleSpec spec = map.currentVehicleSpec();
		Theme theme = Theme.forNation(spec != null ? spec.nation() : NationId.USA);
		gfx.fill(0, 0, this.width, this.height, theme.screenBackdrop());
	}

	@Override
	public void tick() {
		if (!canOpen(map.worldState, map.assets)) {
			onClose();
			return;
		}
		map.syncInitialVehicleState();
		map.tileCache.ingestFrom(map.worldState);

		// Re-query aim solution automatically if outriggers/spades finish deploying while screen is open.
		VehicleClientEntity ownVeh = map.currentVehicle();
		if (ownVeh != null) {
			boolean deployedNow = (ownVeh.extFlags() & Sector0Flags.EXT_FLAG_DEPLOYED) != 0;
			if (deployedNow != map.lastDeployedState) {
				map.lastDeployedState = deployedNow;
				if (map.targetA != null) {
					map.sendCurrentAimRequest();
				}
			}
		}

		// Smooth WASD keyboard panning scaled to current zoom.
		double panSpeedM = 14.0 / Math.max(MIN_ZOOM, map.zoom);
		if (InputConstants.isKeyDown(InputConstants.KEY_W)) {
			map.centerWorldZ -= panSpeedM;
		}
		if (InputConstants.isKeyDown(InputConstants.KEY_S)) {
			map.centerWorldZ += panSpeedM;
		}
		if (InputConstants.isKeyDown(InputConstants.KEY_A)) {
			map.centerWorldX -= panSpeedM;
		}
		if (InputConstants.isKeyDown(InputConstants.KEY_D)) {
			map.centerWorldX += panSpeedM;
		}

		MapViewport vp = map.viewportFor(this.width, this.height);
		List<MapTileRequestEntry> reqs = map.tileCache.buildMissingOrStaleRequests(
			map.centerWorldX,
			map.centerWorldZ,
			vp.viewRadiusMeters() + 128.0,
			map.tileCache.activeStepBlocks(),
			System.currentTimeMillis()
		);
		if (!reqs.isEmpty()) {
			map.packetSender.accept(new MapTilesRequest(reqs));
		}
	}

	@Override
	public void extractRenderState(GuiGraphicsExtractor gfx) {
		VehicleClientEntity ownVeh = map.currentVehicle();
		VehicleSpec spec = map.currentVehicleSpec();
		if (ownVeh == null || spec == null || spec.indirectFire() == null) {
			return;
		}
		map.syncInitialVehicleState();

		Theme theme = Theme.forNation(spec.nation());
		LayoutRects layout = computeLayout(this.width, this.height);
		MapViewport vp = new MapViewport(
			layout.mapX(), layout.mapY(), layout.mapW(), layout.mapH(),
			map.centerWorldX, map.centerWorldZ, map.zoom
		);
		IndirectSolution sol = map.activeSolution(ownVeh.vehicleId());

		renderMapViewport(gfx, vp, ownVeh, spec, sol, theme);
		renderControlPanel(gfx, layout, ownVeh, spec, sol, theme);
	}

	@Override
	public boolean mouseClicked(MouseButtonEvent event, boolean isDoubleClick) {
		if (event.isLeftMouse()) {
			for (PanelButton btn : panelButtons) {
				if (btn.enabled() && btn.contains(event.x(), event.y())) {
					btn.onClick().run();
					return true;
				}
			}
		}
		if (map.onMapMouseClicked(resolveButton(event), event.x(), event.y(), map.viewportFor(this.width, this.height))) {
			return true;
		}
		return super.mouseClicked(event, isDoubleClick);
	}

	@Override
	public boolean mouseDragged(MouseButtonEvent event, double dragX, double dragY) {
		if (map.onMapMouseDragged(resolveButton(event), event.x(), event.y(), dragX, dragY, map.viewportFor(this.width, this.height))) {
			return true;
		}
		return super.mouseDragged(event, dragX, dragY);
	}

	@Override
	public boolean mouseReleased(MouseButtonEvent event) {
		if (map.onMapMouseReleased(resolveButton(event), event.x(), event.y(), map.viewportFor(this.width, this.height))) {
			return true;
		}
		return super.mouseReleased(event);
	}

	@Override
	public boolean mouseScrolled(double mouseX, double mouseY, double scrollX, double scrollY) {
		boolean shiftDown = this.minecraft != null && this.minecraft.hasShiftDown();
		return map.onMapMouseScrolled(mouseX, mouseY, scrollY, shiftDown, this.width, this.height);
	}

	@Override
	public boolean keyPressed(KeyEvent event) {
		int key = event.key();
		if (key == InputConstants.KEY_M || event.isEscape()) {
			onClose();
			return true;
		}
		if (map.onKeyPressed(key)) {
			return true;
		}
		return super.keyPressed(event);
	}

	@Override
	public void onClose() {
		if (this.minecraft != null) {
			this.minecraft.gui.setScreen(null);
		}
	}

	private static int resolveButton(MouseButtonEvent event) {
		if (event.isMiddleMouse()) {
			return 2;
		}
		if (event.isRightMouse()) {
			return 1;
		}
		if (event.isLeftMouse()) {
			return 0;
		}
		return event.button();
	}

	// ---- Rendering: Tilted 3D Satellite Terrain, 3D Objects & 3D Ballistic Arcs ----

	private void renderMapViewport(
		GuiGraphicsExtractor gfx,
		MapViewport vp,
		VehicleClientEntity ownVeh,
		VehicleSpec spec,
		IndirectSolution sol,
		Theme theme
	) {
		int mx0 = vp.x();
		int my0 = vp.y();
		int mw = vp.width();
		int mh = vp.height();
		int mx1 = mx0 + mw;
		int my1 = my0 + mh;

		gfx.fill(mx0, my0, mx1, my1, theme.mapBg());
		gfx.enableScissor(mx0 + 1, my0 + 1, mx1 - 1, my1 - 1);

		double[] tl = screenToWorld3D(mx0, my0, map.refGroundY, vp);
		double[] br = screenToWorld3D(mx1, my1, map.refGroundY, vp);
		// Extra south margin catches tall buildings/hills whose roofs lift northward into view.
		List<TileColumnData> visibleTiles = map.tileCache.visibleTileColumns(
			Math.min(tl[0], br[0]) - 8.0,
			Math.max(tl[0], br[0]) + 8.0,
			Math.min(tl[2], br[2]) - 16.0,
			Math.max(tl[2], br[2]) + 96.0
		);

		renderTiltedGroundTiles(gfx, vp, visibleTiles);
		renderTilted3DObjects(gfx, vp, visibleTiles);
		renderGridOverlay(gfx, vp, theme);
		renderRangeAndSectors(gfx, vp, ownVeh, spec, theme);
		renderTacticalSnapshotBlips(gfx, vp, ownVeh, theme);
		renderOwnVehicleMarker(gfx, vp, ownVeh, theme);
		renderTargetsAndTrajectories3D(gfx, vp, ownVeh, spec, sol, theme);
		renderOwnProjectiles3D(gfx, vp, ownVeh.vehicleId(), theme);
		renderCompassAndScaleBar(gfx, vp, theme);
		if (map.targetA == null) {
			renderNoTargetHint(gfx, vp, theme);
		}
		renderCursorBadge(gfx, vp, ownVeh, spec, sol, theme);

		gfx.disableScissor();
		gfx.outline(mx0, my0, mw, mh, theme.border());
		drawCornerTicks(gfx, mx0, my0, mw, mh, 7, theme.accent());
	}

	private void renderTiltedGroundTiles(GuiGraphicsExtractor gfx, MapViewport vp, List<TileColumnData> visibleTiles) {
		for (TileColumnData tile : visibleTiles) {
			Identifier texId = map.tileCache.ensureGroundTexture(new TileKey(tile.tileX(), tile.tileZ()));
			if (texId == null) {
				continue;
			}
			int ox = tile.worldOriginX();
			int oz = tile.worldOriginZ();
			int span = tile.spanBlocks();
			double[] p0 = worldToScreen3D(ox, map.refGroundY, oz, map.refGroundY, vp);
			double[] p1 = worldToScreen3D(ox + span, map.refGroundY, oz + span, map.refGroundY, vp);
			int x0 = (int) Math.floor(p0[0]);
			int y0 = (int) Math.floor(p0[1]);
			int x1 = (int) Math.ceil(p1[0]);
			int y1 = (int) Math.ceil(p1[1]);
			int side = tile.sideCells();
			gfx.blit(
				GuiPipeline.TEXTURED, texId,
				x0, y0, 0.0f, 0.0f,
				Math.max(1, x1 - x0), Math.max(1, y1 - y0),
				side, side, side, side,
				0xFFFFFFFF
			);
		}
	}

	/**
	 * Back-to-front (north -> south) 3D extruded prism pass for buildings, hills, cliff walls, and trees.
	 * Uses adaptive stride ({@code 1 / 2 / 4}) and horizontal run-length merging to sustain &lt;2 ms/frame.
	 */
	private void renderTilted3DObjects(GuiGraphicsExtractor gfx, MapViewport vp, List<TileColumnData> visibleTiles) {
		double scale = vp.pixelsPerMeter();
		double yScalePx = scale * TILT_Y_SCALE;
		double hScalePx = scale * TILT_HEIGHT_SCALE;
		double cx = vp.x() + vp.width() * 0.5;
		double cy = vp.y() + vp.height() * 0.5;
		int vpX0 = vp.x();
		int vpY0 = vp.y();
		int vpX1 = vpX0 + vp.width();
		int vpY1 = vpY0 + vp.height();
		double[] tl = screenToWorld3D(vpX0, vpY0, map.refGroundY, vp);
		double[] br = screenToWorld3D(vpX1, vpY1, map.refGroundY, vp);
		double minWX = Math.min(tl[0], br[0]) - 4.0;
		double maxWX = Math.max(tl[0], br[0]) + 4.0;
		double minWZ = Math.min(tl[2], br[2]) - 12.0;
		double maxWZ = Math.max(tl[2], br[2]) + 96.0;
		int refYInt = (int) Math.round(map.refGroundY);

		for (TileColumnData tile : visibleTiles) {
			int side = tile.sideCells();
			int step = tile.stepBlocks();
			int ox = tile.worldOriginX();
			int oz = tile.worldOriginZ();
			double cellPx = step * scale;
			int stride = cellPx >= 2.2 ? 1 : (cellPx >= 1.1 ? 2 : 4);

			int ixMin = Math.max(0, Math.floorDiv((int) Math.floor(minWX) - ox, step));
			int ixMax = Math.min(side, Math.floorDiv((int) Math.ceil(maxWX) - ox, step) + 1);
			int izMin = Math.max(0, Math.floorDiv((int) Math.floor(minWZ) - oz, step));
			int izMax = Math.min(side, Math.floorDiv((int) Math.ceil(maxWZ) - oz, step) + 1);
			if (ixMin >= ixMax || izMin >= izMax) {
				continue;
			}
			ixMin = (ixMin / stride) * stride;
			izMin = (izMin / stride) * stride;

			short[] topYArr = tile.topY();
			int[] shadedTopArr = tile.shadedTopArgb();
			int[] shadedSideArr = tile.shadedSideArgb();
			byte[] flagsArr = tile.surfaceFlags();

			for (int iz = izMin; iz < izMax; iz += stride) {
				int izEnd = Math.min(side, iz + stride);
				double wz0 = oz + (double) iz * step;
				double wz1 = oz + (double) izEnd * step;
				double baseScreenZ0 = cy + (wz0 - vp.centerWorldZ()) * yScalePx;
				double baseScreenZ1 = cy + (wz1 - vp.centerWorldZ()) * yScalePx;

				int ix = ixMin;
				while (ix < ixMax) {
					int bestIdx = pickTallestCellIndex(topYArr, side, ix, iz, stride);
					int y = topYArr[bestIdx];
					int flags = flagsArr[bestIdx] & 0xFF;
					boolean foliage = (flags & SatelliteTileCache.SURFACE_FLAG_FOLIAGE) != 0;
					int southY = sampleNeighborY(tile, topYArr, side, step, ix, izEnd, stride, ox, wz1 + 0.5);
					if (y == refYInt && y <= southY && !foliage) {
						ix += stride;
						continue;
					}

					int roofCol = shadedTopArr[bestIdx];
					int wallCol = shadedSideArr[bestIdx];
					int northY = iz > 0
						? sampleNeighborY(tile, topYArr, side, step, ix, iz - stride, stride, ox, wz0 - 0.5)
						: sampleNeighborY(tile, topYArr, side, step, ix, -1, stride, ox, wz0 - 0.5);
					boolean northLip = y > northY;

					// Merge adjacent cells horizontally when building/plateau geometry matches to slash draw calls.
					int runEnd = Math.min(side, ix + stride);
					if (!foliage) {
						while (runEnd < ixMax) {
							int nextIdx = pickTallestCellIndex(topYArr, side, runEnd, iz, stride);
							if (topYArr[nextIdx] != y
								|| (flagsArr[nextIdx] & SatelliteTileCache.SURFACE_FLAG_FOLIAGE) != 0
								|| shadedTopArr[nextIdx] != roofCol
								|| shadedSideArr[nextIdx] != wallCol
								|| sampleNeighborY(tile, topYArr, side, step, runEnd, izEnd, stride, ox, wz1 + 0.5) != southY) {
								break;
							}
							runEnd = Math.min(side, runEnd + stride);
						}
					}

					double wx0 = ox + (double) ix * step;
					double wx1 = ox + (double) runEnd * step;
					int x0 = (int) Math.floor(cx + (wx0 - vp.centerWorldX()) * scale);
					int x1 = Math.max(x0 + 1, (int) Math.ceil(cx + (wx1 - vp.centerWorldX()) * scale));
					double liftPx = (y - map.refGroundY) * hScalePx;
					int roofY0 = (int) Math.floor(baseScreenZ0 - liftPx);
					int roofY1 = Math.max(roofY0 + 1, (int) Math.ceil(baseScreenZ1 - liftPx));
					int wallFloorY = y > southY
						? Math.max(roofY1, (int) Math.ceil(baseScreenZ1 - (southY - map.refGroundY) * hScalePx))
						: roofY1;

					if (x1 > vpX0 && x0 < vpX1 && wallFloorY > vpY0 && roofY0 < vpY1) {
						int drawW = x1 - x0;
						int wallH = wallFloorY - roofY1;
						if (foliage) {
							if (wallH > 0) {
								gfx.fill(x0, wallFloorY, x1 + 1, wallFloorY + 1, 0x48000000);
								int canopySkirt = Math.max(1, wallH / 2);
								gfx.fill(x0, roofY1, x1, roofY1 + canopySkirt, scaleRgb(wallCol, 0.72));
								if (wallH > canopySkirt) {
									int trunkInset = Math.max(0, drawW / 3);
									int tx0 = x0 + trunkInset;
									int tx1 = Math.max(tx0 + 1, x1 - trunkInset);
									gfx.fill(tx0, roofY1 + canopySkirt, tx1, wallFloorY, 0xFF3E2F20);
								}
							}
							gfx.fill(x0, roofY0, x1, roofY1, roofCol);
							if (drawW >= 3 && (roofY1 - roofY0) >= 2) {
								gfx.fill(x0, roofY0, x0 + Math.max(1, drawW / 2), roofY0 + 1, scaleRgb(roofCol, 1.16));
							}
						} else {
							if (wallH > 0) {
								gfx.fill(x0, wallFloorY, x1 + 1, wallFloorY + 1, 0x52000000);
								int midWall = roofY1 + wallH / 2;
								if (midWall > roofY1) {
									gfx.fill(x0, roofY1, x1, midWall, wallCol);
								}
								gfx.fill(x0, midWall, x1, wallFloorY, scaleRgb(wallCol, 0.80));
								if (drawW >= 3) {
									gfx.fill(x1 - 1, roofY1, x1, wallFloorY, scaleRgb(wallCol, 0.65));
								}
							}
							gfx.fill(x0, roofY0, x1, roofY1, roofCol);
							if (wallH >= 2) {
								if (northLip) {
									gfx.fill(x0, roofY0, x1, roofY0 + 1, 0x2EFFFFFF);
								}
								if (drawW >= 3) {
									gfx.fill(x1 - 1, roofY0, x1, roofY1, 0x34000000);
								}
							}
						}
					}

					ix = runEnd;
				}
			}
		}
	}

	private static int pickTallestCellIndex(short[] topY, int side, int ix, int iz, int stride) {
		int bestIdx = iz * side + ix;
		if (stride <= 1) {
			return bestIdx;
		}
		short bestY = topY[bestIdx];
		int zEnd = Math.min(side, iz + stride);
		int xEnd = Math.min(side, ix + stride);
		for (int z = iz; z < zEnd; z++) {
			int row = z * side;
			for (int x = ix; x < xEnd; x++) {
				int idx = row + x;
				if (topY[idx] > bestY) {
					bestY = topY[idx];
					bestIdx = idx;
				}
			}
		}
		return bestIdx;
	}

	private int sampleNeighborY(
		TileColumnData tile,
		short[] topYArr,
		int side,
		int step,
		int ix,
		int neighborIz,
		int stride,
		int ox,
		double fallbackWorldZ
	) {
		if (neighborIz >= 0 && neighborIz < side) {
			return topYArr[pickTallestCellIndex(topYArr, side, ix, neighborIz, stride)];
		}
		CellSample ext = map.tileCache.sampleCell(ox + (ix + stride * 0.5) * step, fallbackWorldZ);
		return ext.loaded() ? ext.topY() : tile.baseY();
	}

	private void renderGridOverlay(GuiGraphicsExtractor gfx, MapViewport vp, Theme theme) {
		int gridStep = map.zoom < 0.72 ? 200 : (map.zoom > 2.2 ? 50 : 100);
		double[] tl = screenToWorld3D(vp.x(), vp.y(), map.refGroundY, vp);
		double[] br = screenToWorld3D(vp.x() + vp.width(), vp.y() + vp.height(), map.refGroundY, vp);

		int startX = Math.floorDiv((int) Math.floor(tl[0]), gridStep) * gridStep;
		int endX = (int) Math.ceil(br[0]);
		int startZ = Math.floorDiv((int) Math.floor(tl[2]), gridStep) * gridStep;
		int endZ = (int) Math.ceil(br[2]);

		for (int wx = startX; wx <= endX; wx += gridStep) {
			int sx = (int) Math.round(worldToScreen3D(wx, map.refGroundY, vp.centerWorldZ(), map.refGroundY, vp)[0]);
			if (sx <= vp.x() + 1 || sx >= vp.x() + vp.width() - 1) {
				continue;
			}
			gfx.verticalLine(sx, vp.y() + 1, vp.y() + vp.height() - 2, theme.gridLine());
			gfx.text(this.font, gridColumnLabel(Math.floorDiv(wx, 100)), sx + 2, vp.y() + 3, withAlpha(theme.textMuted(), 0.68f), false);
		}
		for (int wz = startZ; wz <= endZ; wz += gridStep) {
			int sy = (int) Math.round(worldToScreen3D(vp.centerWorldX(), map.refGroundY, wz, map.refGroundY, vp)[1]);
			if (sy <= vp.y() + 1 || sy >= vp.y() + vp.height() - 1) {
				continue;
			}
			gfx.horizontalLine(vp.x() + 1, vp.x() + vp.width() - 2, sy, theme.gridLine());
			gfx.text(this.font, Integer.toString(Math.floorDiv(wz, 100)), vp.x() + 3, sy + 2, withAlpha(theme.textMuted(), 0.68f), false);
		}
	}

	private void renderRangeAndSectors(
		GuiGraphicsExtractor gfx,
		MapViewport vp,
		VehicleClientEntity ownVeh,
		VehicleSpec spec,
		Theme theme
	) {
		VehicleState st = ownVeh.currState();
		double ownX = st.pos()[0];
		double ownY = map.sampleTerrainY(ownX, st.pos()[2], st.pos()[1]);
		double ownZ = st.pos()[2];
		double scale = vp.pixelsPerMeter();

		int ringColor = withAlpha(theme.border(), 0.44f);
		for (int distM : new int[] {250, 500, 1000, 1500}) {
			double rPx = distM * scale;
			if (rPx >= 18.0 && rPx <= Math.max(vp.width(), vp.height()) * 1.6) {
				drawTiltedDashedCircle(gfx, ownX, ownY, ownZ, distM, vp, ringColor);
				double[] northPt = worldToScreen3D(ownX, ownY, ownZ - distM, map.refGroundY, vp);
				int labelX = (int) Math.round(northPt[0]) + 3;
				int labelY = (int) Math.round(northPt[1]) + 2;
				if (vp.contains(labelX, labelY)) {
					gfx.text(this.font, distM + "м", labelX, labelY, withAlpha(theme.textMuted(), 0.65f), false);
				}
			}
		}

		Float minYawDeg = spec.turret().minYawDeg();
		Float maxYawDeg = spec.turret().maxYawDeg();
		if (minYawDeg != null && maxYawDeg != null) {
			double lenM = Math.clamp(220.0 / Math.max(MIN_ZOOM, map.zoom), 90.0, 420.0);
			int limitColor = withAlpha(theme.warn(), 0.55f);
			drawGroundYawRay(gfx, ownX, ownY, ownZ, st.yawRad() + Math.toRadians(minYawDeg), lenM, vp, limitColor);
			drawGroundYawRay(gfx, ownX, ownY, ownZ, st.yawRad() + Math.toRadians(maxYawDeg), lenM, vp, limitColor);
		}

		CabExclusionZoneDef cab = spec.indirectFire().cabExclusionZone();
		if (cab != null && cab.yawHalfDeg() > 0.0f) {
			double wedgeM = Math.clamp(160.0 / Math.max(MIN_ZOOM, map.zoom), 60.0, 260.0);
			double halfRad = Math.toRadians(cab.yawHalfDeg());
			int cabEdge = withAlpha(theme.danger(), 0.72f);
			int cabFill = withAlpha(theme.danger(), 0.24f);
			drawGroundYawRay(gfx, ownX, ownY, ownZ, st.yawRad() - halfRad, wedgeM, vp, cabEdge);
			drawGroundYawRay(gfx, ownX, ownY, ownZ, st.yawRad() + halfRad, wedgeM, vp, cabEdge);
			int steps = 7;
			for (int i = 1; i < steps; i++) {
				double a = st.yawRad() - halfRad + (2.0 * halfRad * i) / steps;
				drawGroundYawRay(gfx, ownX, ownY, ownZ, a, wedgeM * 0.85, vp, cabFill);
			}
			double midX = ownX - Math.sin(st.yawRad()) * (wedgeM * 0.55);
			double midZ = ownZ - Math.cos(st.yawRad()) * (wedgeM * 0.55);
			double[] midS = worldToScreen3D(midX, ownY, midZ, map.refGroundY, vp);
			if (vp.contains(midS[0], midS[1])) {
				gfx.centeredText(this.font, "КАБИНА", (int) Math.round(midS[0]), (int) Math.round(midS[1]) - 4, cabEdge);
			}
		}
	}

	/**
	 * Renders allied units, actively spotted enemy tracks ({@code remaining_s > 0}), and allied laser designator
	 * spots EXCLUSIVELY from {@link TacticalMapSnapshot} ({@code 0x12}). Never reads {@code worldState.vehicles()}.
	 */
	private void renderTacticalSnapshotBlips(
		GuiGraphicsExtractor gfx,
		MapViewport vp,
		VehicleClientEntity ownVeh,
		Theme theme
	) {
		TacticalMapSnapshot snap = map.worldState.latestTacticalMapSnapshot().orElse(null);
		if (snap == null) {
			return;
		}
		int myTeam = ownVeh.teamId();
		int myId = ownVeh.vehicleId();

		for (MapBlip blip : snap.blips()) {
			if (blip.id() == myId) {
				continue;
			}
			boolean friendly = blip.team() == myTeam;
			if (!friendly && blip.remainingS() <= 0.0f) {
				continue;
			}
			double bxW = blip.pos()[0];
			double bzW = blip.pos()[2];
			double groundY = Double.isFinite(blip.pos()[1])
				? blip.pos()[1]
				: map.sampleTerrainY(bxW, bzW, map.refGroundY);
			double[] footS = worldToScreen3D(bxW, groundY, bzW, map.refGroundY, vp);
			double[] topS = worldToScreen3D(bxW, groundY + 4.0, bzW, map.refGroundY, vp);
			int fx = (int) Math.round(footS[0]);
			int fy = (int) Math.round(footS[1]);
			int bx = (int) Math.round(topS[0]);
			int by = Math.round((float) Math.min(topS[1], footS[1] - 4.0));
			if (!vp.contains(bx, by) && !vp.contains(fx, fy)) {
				continue;
			}

			String kindTag = unitKindLabel(blip.unitKind());
			gfx.fill(fx - 4, fy - 1, fx + 5, fy + 2, 0x70000000);
			if (friendly) {
				gfx.verticalLine(fx, by + 3, fy, withAlpha(theme.allyBlip(), 0.55f));
				gfx.fill(bx - 3, by - 3, bx + 4, by + 4, withAlpha(theme.allyBlip(), 0.30f));
				gfx.outline(bx - 3, by - 3, 7, 7, theme.allyBlip());
				drawTiltedHeadingTick(gfx, bx, by, blip.yawRad(), 9.0, theme.allyBlip());
				gfx.text(this.font, kindTag, bx + 5, by - 4, withAlpha(theme.allyBlip(), 0.90f), false);
			} else {
				int enemyCol = theme.danger();
				gfx.verticalLine(fx, by + 4, fy, withAlpha(enemyCol, 0.65f));
				drawDiamond(gfx, bx, by, 4, withAlpha(enemyCol, 0.38f), enemyCol);
				drawTiltedHeadingTick(gfx, bx, by, blip.yawRad(), 10.0, enemyCol);
				float ratio = Math.clamp(blip.remainingS() / SPOT_DURATION_S, 0.0f, 1.0f);
				drawCountdownArc(gfx, bx, by, 8.0, ratio, enemyCol);
				gfx.text(this.font, String.format(Locale.ROOT, "%s %.1fс", kindTag, blip.remainingS()), bx + 9, by - 4, enemyCol, true);
			}
		}

		for (LaserSpotBlip laser : snap.laserSpots()) {
			if (laser.remainingS() <= 0.0f) {
				continue;
			}
			double lxW = laser.pos()[0];
			double lzW = laser.pos()[2];
			double lyW = Double.isFinite(laser.pos()[1])
				? laser.pos()[1]
				: map.sampleTerrainY(lxW, lzW, map.refGroundY);
			double[] footS = worldToScreen3D(lxW, lyW, lzW, map.refGroundY, vp);
			int lx = (int) Math.round(footS[0]);
			int ly = (int) Math.round(footS[1]);
			if (!vp.contains(lx, ly)) {
				continue;
			}
			int col = theme.laserColor();
			gfx.fill(lx - 3, ly - 1, lx + 4, ly + 2, 0x60000000);
			gfx.horizontalLine(lx - 6, lx - 2, ly, col);
			gfx.horizontalLine(lx + 2, lx + 6, ly, col);
			gfx.verticalLine(lx, ly - 6, ly - 2, col);
			gfx.verticalLine(lx, ly + 2, ly + 6, col);
			gfx.fill(lx, ly, lx + 1, ly + 1, col);
			gfx.text(this.font, String.format(Locale.ROOT, "ЛАЗЕР %.0fс", laser.remainingS()), lx + 7, ly - 4, col, true);
		}
	}

	private void renderOwnVehicleMarker(
		GuiGraphicsExtractor gfx,
		MapViewport vp,
		VehicleClientEntity ownVeh,
		Theme theme
	) {
		VehicleState st = ownVeh.currState();
		double wx = st.pos()[0];
		double wz = st.pos()[2];
		double gy = map.sampleTerrainY(wx, wz, st.pos()[1]);
		double[] footS = worldToScreen3D(wx, gy, wz, map.refGroundY, vp);
		double[] topS = worldToScreen3D(wx, gy + 4.5, wz, map.refGroundY, vp);
		int fx = (int) Math.round(footS[0]);
		int fy = (int) Math.round(footS[1]);
		int ox = (int) Math.round(topS[0]);
		int oy = Math.round((float) Math.min(topS[1], footS[1] - 5.0));
		if (!vp.contains(ox, oy) && !vp.contains(fx, fy)) {
			return;
		}

		gfx.fill(fx - 5, fy - 2, fx + 6, fy + 2, 0x7A000000);
		gfx.verticalLine(fx, oy + 4, fy, withAlpha(theme.accent(), 0.70f));
		drawTiltedHeadingTick(gfx, ox, oy, st.yawRad(), 12.0, theme.textBright());
		gfx.fill(ox - 4, oy - 4, ox + 5, oy + 5, withAlpha(theme.accent(), 0.40f));
		gfx.outline(ox - 4, oy - 4, 9, 9, theme.accent());
		drawTiltedHeadingTick(gfx, ox, oy, st.yawRad() + st.turretYawRad(), 26.0, theme.ready());
	}

	private void renderTargetsAndTrajectories3D(
		GuiGraphicsExtractor gfx,
		MapViewport vp,
		VehicleClientEntity ownVeh,
		VehicleSpec spec,
		IndirectSolution sol,
		Theme theme
	) {
		if (map.targetA == null) {
			return;
		}
		VehicleState st = ownVeh.currState();
		double[] origin = new double[] {
			st.pos()[0],
			map.sampleTerrainY(st.pos()[0], st.pos()[2], st.pos()[1]) + 2.2,
			st.pos()[2]
		};
		ShellDef shell = activePrimaryShell(spec, st);

		boolean blocked = sol != null && sol.obstacleHit().isPresent();
		boolean undeployed = sol != null && !sol.feasible() && sol.rejectReason() == REJECT_NOT_DEPLOYED;
		boolean feasible = sol != null && sol.feasible();
		int primaryColor;
		if (blocked || (sol != null && !sol.feasible() && !undeployed)) {
			primaryColor = theme.danger();
		} else if (feasible && isBarrelReady(st, sol)) {
			primaryColor = theme.ready();
		} else if (feasible) {
			primaryColor = theme.accent();
		} else {
			primaryColor = theme.warn();
		}

		if (map.fireMode == MODE_MLRS_MULTI_TARGET) {
			List<double[]> all = map.collectAllTargets();
			for (int i = 0; i < all.size(); i++) {
				double[] pt = all.get(i);
				BallisticArc3D arc3d = (i == 0)
					? map.resolvePrimaryArc3D(origin, pt, spec, shell, sol)
					: map.resolveSecondaryArc3D(origin, pt, spec, shell);
				int col = i == 0 ? primaryColor : (arc3d.solved() ? withAlpha(theme.accent(), 0.85f) : theme.danger());
				double[] obsHit = (i == 0 && blocked) ? sol.obstacleHit().orElse(null) : null;
				drawBallisticArc3D(gfx, vp, arc3d, origin, col, obsHit, i == 0, theme);
				drawTiltedDashedCircle(gfx, pt[0], pt[1], pt[2], 12.0, vp, withAlpha(col, 0.72f));
				draw3DTargetPin(gfx, pt, "[" + (i + 1) + "]", col, vp);
			}
			return;
		}

		BallisticArc3D primaryArc = map.resolvePrimaryArc3D(origin, map.targetA, spec, shell, sol);
		double[] obsHit = blocked ? sol.obstacleHit().orElse(null) : null;
		drawBallisticArc3D(gfx, vp, primaryArc, origin, primaryColor, obsHit, true, theme);

		if (map.fireMode == MODE_MLRS_AREA) {
			drawTiltedDashedCircle(gfx, map.targetA[0], map.targetA[1], map.targetA[2], map.zoneRadiusM, vp, withAlpha(theme.accent(), 0.90f));
			int dots = Math.min(map.salvoCount, 40);
			double goldenAngle = 2.399963229728653;
			for (int i = 0; i < dots; i++) {
				double rNorm = Math.sqrt((i + 0.5) / Math.max(1, dots));
				double ang = i * goldenAngle;
				double wx = map.targetA[0] + Math.cos(ang) * map.zoneRadiusM * rNorm;
				double wz = map.targetA[2] + Math.sin(ang) * map.zoneRadiusM * rNorm;
				double wy = map.sampleTerrainY(wx, wz, map.targetA[1]);
				double[] ps = worldToScreen3D(wx, wy, wz, map.refGroundY, vp);
				int dx = (int) Math.round(ps[0]);
				int dy = (int) Math.round(ps[1]);
				gfx.fill(dx, dy, dx + 2, dy + 2, withAlpha(theme.warn(), 0.80f));
			}
			draw3DTargetPin(gfx, map.targetA, "ЗОНА " + Math.round(map.zoneRadiusM) + "м", theme.accent(), vp);
		} else if (map.fireMode == MODE_MLRS_CREEPING_LINE) {
			draw3DTargetPin(gfx, map.targetA, "А", theme.accent(), vp);
			if (map.targetB != null) {
				BallisticArc3D arcB = map.resolveSecondaryArc3D(origin, map.targetB, spec, shell);
				drawBallisticArc3D(gfx, vp, arcB, origin, withAlpha(theme.warn(), 0.78f), null, false, theme);
				double[] aS = worldToScreen3D(map.targetA[0], map.targetA[1], map.targetA[2], map.refGroundY, vp);
				double[] bS = worldToScreen3D(map.targetB[0], map.targetB[1], map.targetB[2], map.refGroundY, vp);
				drawLine(gfx, (float) aS[0], (float) aS[1], (float) bS[0], (float) bS[1], 2.0f, theme.warn());
				int ticks = Math.min(map.salvoCount, 20);
				for (int i = 1; i < ticks; i++) {
					double t = (double) i / ticks;
					double wx = map.targetA[0] + (map.targetB[0] - map.targetA[0]) * t;
					double wz = map.targetA[2] + (map.targetB[2] - map.targetA[2]) * t;
					double wy = map.sampleTerrainY(wx, wz, map.targetA[1] + (map.targetB[1] - map.targetA[1]) * t);
					double[] ts = worldToScreen3D(wx, wy, wz, map.refGroundY, vp);
					int tx = (int) Math.round(ts[0]);
					int ty = (int) Math.round(ts[1]);
					gfx.fill(tx - 1, ty - 1, tx + 2, ty + 2, theme.accent());
				}
				draw3DTargetPin(gfx, map.targetB, "Б", theme.warn(), vp);
			}
		} else {
			if (sol != null && (sol.dispLongM() > 0.1f || sol.dispLatM() > 0.1f)) {
				double azRad = Math.atan2(map.targetA[2] - origin[2], map.targetA[0] - origin[0]);
				drawTiltedDispersionEllipse(
					gfx, map.targetA[0], map.targetA[1], map.targetA[2],
					Math.max(4.0, sol.dispLongM()), Math.max(4.0, sol.dispLatM()),
					azRad, vp, primaryColor
				);
			} else {
				drawTiltedDashedCircle(gfx, map.targetA[0], map.targetA[1], map.targetA[2], 14.0, vp, withAlpha(primaryColor, 0.70f));
			}
			String pinLabel = map.fireMode == MODE_SPG_MRSI ? "А [×" + map.mrsiRounds + "]" : "А";
			draw3DTargetPin(gfx, map.targetA, pinLabel, primaryColor, vp);
		}
	}

	private void drawBallisticArc3D(
		GuiGraphicsExtractor gfx,
		MapViewport vp,
		BallisticArc3D arc3d,
		double[] origin,
		int arcColor,
		double[] obstacleHit,
		boolean showApexBadge,
		Theme theme
	) {
		List<double[]> pts = arc3d.points();
		if (pts.size() < 2) {
			return;
		}

		// 1. Soft dashed ground shadow along terrain top_y directly beneath the 3D flight path.
		int shadowCol = 0x7A000000;
		double[] prevGround = null;
		for (int i = 0; i < pts.size(); i++) {
			double[] p = pts.get(i);
			double gy = map.sampleTerrainY(p[0], p[2], map.refGroundY);
			double[] gs = worldToScreen3D(p[0], gy, p[2], map.refGroundY, vp);
			if (prevGround != null && (i & 1) == 1) {
				drawLine(gfx, (float) prevGround[0], (float) prevGround[1], (float) gs[0], (float) gs[1], 1.4f, shadowCol);
			}
			prevGround = gs;
		}

		// 2. Vertical dashed drop-stem at apex for clear 3D altitude perception.
		double apexGroundY = map.sampleTerrainY(arc3d.apexX(), arc3d.apexZ(), map.refGroundY);
		double[] apexGroundS = worldToScreen3D(arc3d.apexX(), apexGroundY, arc3d.apexZ(), map.refGroundY, vp);
		double[] apexTopS = worldToScreen3D(arc3d.apexX(), arc3d.apexY(), arc3d.apexZ(), map.refGroundY, vp);
		if (apexGroundS[1] - apexTopS[1] >= 6.0) {
			drawDashedLine(gfx, apexTopS[0], apexTopS[1], apexGroundS[0], apexGroundS[1], withAlpha(arcColor, 0.42f));
			gfx.fill(
				(int) Math.round(apexGroundS[0]) - 1, (int) Math.round(apexGroundS[1]) - 1,
				(int) Math.round(apexGroundS[0]) + 2, (int) Math.round(apexGroundS[1]) + 2,
				withAlpha(arcColor, 0.55f)
			);
		}

		// 3. Glowing 3D ballistic arc rising into 3D space (splits to red dashed after obstacle hit).
		double obsDistSq = Double.POSITIVE_INFINITY;
		if (obstacleHit != null) {
			double odx = obstacleHit[0] - origin[0];
			double odz = obstacleHit[2] - origin[2];
			obsDistSq = odx * odx + odz * odz;
		}

		int glowCol = withAlpha(arcColor, 0.24f);
		double[] prevS = worldToScreen3D(pts.get(0)[0], pts.get(0)[1], pts.get(0)[2], map.refGroundY, vp);
		for (int i = 1; i < pts.size(); i++) {
			double[] p = pts.get(i);
			double[] curS = worldToScreen3D(p[0], p[1], p[2], map.refGroundY, vp);
			double pdx = p[0] - origin[0];
			double pdz = p[2] - origin[2];
			boolean afterObs = obstacleHit != null && (pdx * pdx + pdz * pdz) > obsDistSq;
			if (afterObs) {
				if ((i & 1) == 0) {
					drawLine(gfx, (float) prevS[0], (float) prevS[1], (float) curS[0], (float) curS[1], 1.5f, theme.danger());
				}
			} else if (!arc3d.solved()) {
				if ((i & 1) == 1) {
					drawLine(gfx, (float) prevS[0], (float) prevS[1], (float) curS[0], (float) curS[1], 1.5f, arcColor);
				}
			} else {
				drawLine(gfx, (float) prevS[0], (float) prevS[1], (float) curS[0], (float) curS[1], 3.2f, glowCol);
				drawLine(gfx, (float) prevS[0], (float) prevS[1], (float) curS[0], (float) curS[1], 1.6f, arcColor);
			}
			prevS = curS;
		}

		// 4. Red 3D obstacle impact X marker right where the trajectory clips terrain/building.
		if (obstacleHit != null) {
			double[] obsS = worldToScreen3D(obstacleHit[0], obstacleHit[1], obstacleHit[2], map.refGroundY, vp);
			double obsGy = map.sampleTerrainY(obstacleHit[0], obstacleHit[2], map.refGroundY);
			double[] obsFoot = worldToScreen3D(obstacleHit[0], obsGy, obstacleHit[2], map.refGroundY, vp);
			int ox = (int) Math.round(obsS[0]);
			int oy = (int) Math.round(obsS[1]);
			gfx.verticalLine(ox, oy + 4, (int) Math.round(obsFoot[1]), withAlpha(theme.danger(), 0.72f));
			drawBlockedMarker(gfx, ox, oy, theme.danger());
		}

		// 5. Compact apex height & time-of-flight pill near arc crest ("14.2 с · ↑248 м").
		if (showApexBadge && arc3d.flightTimeS() > 0.1) {
			long apexRelM = Math.max(0L, Math.round(arc3d.apexY() - origin[1]));
			String badge = String.format(Locale.ROOT, "%.1f с · \u2191%d м", arc3d.flightTimeS(), apexRelM);
			int bw = this.font.width(badge) + 8;
			int bx = Math.clamp((int) Math.round(apexTopS[0]) - bw / 2, vp.x() + 4, vp.x() + vp.width() - bw - 4);
			int by = Math.clamp((int) Math.round(apexTopS[1]) - 15, vp.y() + 4, vp.y() + vp.height() - 15);
			gfx.fill(bx, by, bx + bw, by + 11, withAlpha(theme.panelBg(), 0.90f));
			gfx.outline(bx, by, bw, 11, withAlpha(arcColor, 0.85f));
			gfx.text(this.font, badge, bx + 4, by + 2, theme.textBright(), false);
		}
	}

	private void renderOwnProjectiles3D(GuiGraphicsExtractor gfx, MapViewport vp, int ownVehicleId, Theme theme) {
		for (ActiveProjectile proj : map.worldState.projectiles()) {
			if (proj.ownerVehicleId() != ownVehicleId) {
				continue;
			}
			double[] sc = worldToScreen3D(proj.x(), proj.y(), proj.z(), map.refGroundY, vp);
			int px = (int) Math.round(sc[0]);
			int py = (int) Math.round(sc[1]);
			if (!vp.contains(px, py)) {
				continue;
			}
			double gy = map.sampleTerrainY(proj.x(), proj.z(), map.refGroundY);
			double[] gs = worldToScreen3D(proj.x(), gy, proj.z(), map.refGroundY, vp);
			int gx = (int) Math.round(gs[0]);
			int gyPx = (int) Math.round(gs[1]);
			if (vp.contains(gx, gyPx)) {
				gfx.fill(gx - 2, gyPx - 1, gx + 3, gyPx + 1, 0x64000000);
			}
			gfx.fill(px - 2, py - 2, px + 3, py + 3, theme.warn());
			gfx.fill(px - 1, py - 1, px + 2, py + 2, 0xFFFFFFFF);
		}
	}

	private void renderCompassAndScaleBar(GuiGraphicsExtractor gfx, MapViewport vp, Theme theme) {
		int nx = vp.x() + vp.width() - 16;
		int ny = vp.y() + 16;
		gfx.fill(nx - 9, ny - 11, nx + 10, ny + 11, withAlpha(theme.panelBg(), 0.82f));
		gfx.outline(nx - 9, ny - 11, 19, 22, theme.border());
		gfx.centeredText(this.font, "С", nx, ny - 9, theme.accent());
		gfx.verticalLine(nx, ny, ny + 7, theme.accent());
		gfx.fill(nx - 1, ny + 1, nx + 2, ny + 3, theme.accent());

		int barMeters = map.zoom < 0.75 ? 200 : (map.zoom > 2.0 ? 50 : 100);
		int barPx = Math.max(24, (int) Math.round(barMeters * vp.pixelsPerMeter()));
		int bx1 = vp.x() + vp.width() - 10;
		int bx0 = bx1 - barPx;
		int by = vp.y() + vp.height() - 12;
		gfx.fill(bx0 - 4, by - 11, bx1 + 4, by + 5, withAlpha(theme.panelBg(), 0.80f));
		gfx.horizontalLine(bx0, bx1, by, theme.accent());
		gfx.verticalLine(bx0, by - 3, by + 1, theme.accent());
		gfx.verticalLine(bx1, by - 3, by + 1, theme.accent());
		gfx.centeredText(this.font, barMeters + "м", (bx0 + bx1) / 2, by - 10, theme.textBright());
	}

	private void renderNoTargetHint(GuiGraphicsExtractor gfx, MapViewport vp, Theme theme) {
		int hw = this.font.width(MAP_NO_TARGET_HINT) + 12;
		int hx = vp.x() + 8;
		int hy = vp.y() + vp.height() - 18;
		if (hx + hw < vp.x() + vp.width() - 60) {
			gfx.fill(hx, hy, hx + hw, hy + 13, withAlpha(theme.panelBg(), 0.86f));
			gfx.outline(hx, hy, hw, 13, withAlpha(theme.border(), 0.85f));
			gfx.text(this.font, MAP_NO_TARGET_HINT, hx + 6, hy + 3, theme.textBright(), false);
		}
	}

	private void renderCursorBadge(
		GuiGraphicsExtractor gfx,
		MapViewport vp,
		VehicleClientEntity ownVeh,
		VehicleSpec spec,
		IndirectSolution sol,
		Theme theme
	) {
		int mx = gfx.mouseX();
		int my = gfx.mouseY();
		if (!vp.contains(mx, my)) {
			return;
		}
		double[] worldPt = screenToWorld3D(mx, my, map.refGroundY, vp);
		double[] ownPos = ownVeh.currState().pos();
		double dist = Math.hypot(worldPt[0] - ownPos[0], worldPt[2] - ownPos[2]);
		String badge = String.format(Locale.ROOT, "%.0f м", dist);
		if (sol != null && sol.feasible() && sol.flightTimeS() > 0.0f) {
			badge += String.format(Locale.ROOT, " · %.1fс", sol.flightTimeS());
			if (shouldShowChargeControl(spec, activePrimaryShell(spec, ownVeh.currState()))) {
				badge += " · З" + (sol.resolvedCharge() + 1);
			}
		}
		int bw = this.font.width(badge) + 8;
		int bx = Math.min(mx + 10, vp.x() + vp.width() - bw - 4);
		int by = Math.max(vp.y() + 4, my - 14);
		gfx.fill(bx, by, bx + bw, by + 11, withAlpha(theme.panelBg(), 0.88f));
		gfx.outline(bx, by, bw, 11, theme.border());
		gfx.text(this.font, badge, bx + 4, by + 2, theme.textBright(), false);
	}

	// ---- Rendering: Compact Russian Right Fire Control Panel ----

	private void renderControlPanel(
		GuiGraphicsExtractor gfx,
		LayoutRects layout,
		VehicleClientEntity ownVeh,
		VehicleSpec spec,
		IndirectSolution sol,
		Theme theme
	) {
		panelButtons.clear();

		int px = layout.panelX();
		int py = layout.panelY();
		int pw = layout.panelW();
		int ph = layout.panelH();
		int innerX = px + 6;
		int innerW = pw - 12;

		gfx.fill(px, py, px + pw, py + ph, theme.panelBg());
		gfx.outline(px, py, pw, ph, theme.border());
		drawCornerTicks(gfx, px, py, pw, ph, 6, theme.accent());

		VehicleState st = ownVeh.currState();
		IndirectFireSpec indirect = spec.indirectFire();
		ShellDef shell = activePrimaryShell(spec, st);
		int ext = st.extFlags();
		boolean fccDisabled = (ext & Sector0Flags.EXT_FLAG_FCC_DISABLED) != 0;
		boolean activeSalvo = (ext & (Sector0Flags.EXT_FLAG_MRSI_ACTIVE | Sector0Flags.EXT_FLAG_SALVO_ACTIVE)) != 0;
		boolean hasDeploy = spec.deploy() != null && spec.deploy().kind() != DeployKind.NONE;
		boolean needsDeploy = hasDeploy
			&& !spec.deploy().canFireUndeployed()
			&& (ext & Sector0Flags.EXT_FLAG_DEPLOYED) == 0;

		// 1. Sleek header bar.
		int y = py + 1;
		gfx.fill(px + 1, y, px + pw - 1, y + 22, theme.headerBg());
		gfx.horizontalLine(px + 1, px + pw - 2, y + 22, theme.border());
		int tagW = this.font.width(theme.systemTag());
		gfx.text(
			this.font,
			trimToWidth(spec.displayName().toUpperCase(Locale.ROOT), innerW - tagW - 6),
			innerX, y + 3, theme.textBright(), true
		);
		gfx.text(this.font, theme.systemTag(), px + pw - tagW - 6, y + 3, theme.accent(), false);
		gfx.text(this.font, trimToWidth(formatAmmoSummary(spec, st), innerW), innerX, y + 13, theme.textMuted(), false);
		y += 25;

		// 2. Deploy status strip (hidden completely for vehicles without spades/outriggers, e.g. PzH 2000).
		if (hasDeploy) {
			String deployText = formatDeployStatus(spec, st);
			int deployColor = (ext & Sector0Flags.EXT_FLAG_JACK_DISABLED) != 0
				? theme.danger()
				: ((ext & Sector0Flags.EXT_FLAG_DEPLOYED) != 0
					? theme.ready()
					: ((ext & (Sector0Flags.EXT_FLAG_DEPLOYING | Sector0Flags.EXT_FLAG_UNDEPLOYING)) != 0
						? theme.warn() : theme.textMuted()));
			gfx.fill(innerX, y, innerX + innerW, y + 12, withAlpha(theme.headerBg(), 0.78f));
			gfx.outline(innerX, y, innerW, 12, withAlpha(deployColor, 0.70f));
			gfx.centeredText(this.font, trimToWidth(deployText, innerW - 4), innerX + innerW / 2, y + 2, deployColor);
			y += 15;
		}

		// 3. Status pill.
		String statusLabel = formatStatusLabel(fccDisabled, activeSalvo, map.targetA != null, needsDeploy, st, sol);
		int statusColor = resolveStatusColor(fccDisabled, activeSalvo, map.targetA != null, st, sol, theme);
		gfx.fill(innerX, y, innerX + innerW, y + 14, withAlpha(statusColor, 0.18f));
		gfx.outline(innerX, y, innerW, 14, statusColor);
		gfx.centeredText(this.font, trimToWidth(statusLabel, innerW - 4), innerX + innerW / 2, y + 3, statusColor);
		y += 17;

		// 4. High-contrast red rejection reason banner (NEVER silently fail!).
		boolean hardRejected = fccDisabled || (sol != null && !sol.feasible() && sol.rejectReason() != REJECT_NOT_DEPLOYED);
		if (hardRejected) {
			int code = fccDisabled ? REJECT_FCC_DISABLED : sol.rejectReason();
			String hint = formatRejectHint(code);
			gfx.fill(innerX, y, innerX + innerW, y + 14, 0xE64A0C0C);
			gfx.outline(innerX, y, innerW, 14, theme.danger());
			gfx.centeredText(
				this.font,
				trimToWidth(hint.isEmpty() ? formatRejectReason(code) : hint, innerW - 4),
				innerX + innerW / 2, y + 3, 0xFFFFB4B4
			);
			y += 17;
		}

		// 5. Compact 1-line ballistic telemetry ("АЗ 045° · УГ +28° · 12.4с").
		int bottomActionReserve = 42;
		int maxContentY = py + ph - bottomActionReserve;

		if (map.targetA != null && y + 12 <= maxContentY) {
			double[] origin = st.pos();
			double azDeg;
			double elDeg;
			double tofS;
			double apexRelM;
			if (sol != null && (sol.feasible() || sol.obstacleHit().isPresent())) {
				azDeg = yawToCompassDegrees(sol.targetYawRad());
				elDeg = Math.toDegrees(sol.targetPitchRad());
				tofS = sol.flightTimeS();
				apexRelM = Math.max(0.0, sol.apexY() - origin[1]);
			} else {
				BallisticArc3D preview = map.resolvePrimaryArc3D(
					new double[] {origin[0], map.sampleTerrainY(origin[0], origin[2], origin[1]) + 2.2, origin[2]},
					map.targetA, spec, shell, sol
				);
				float previewYaw = (float) Math.atan2(-(map.targetA[0] - origin[0]), -(map.targetA[2] - origin[2]));
				azDeg = yawToCompassDegrees(previewYaw);
				elDeg = Math.toDegrees(preview.solvedPitchRad());
				tofS = preview.flightTimeS();
				apexRelM = Math.max(0.0, preview.apexY() - origin[1]);
			}
			String tele1 = String.format(Locale.ROOT, "АЗ %03.0f\u00B0 · УГ %+.0f\u00B0 · %.1fс", azDeg, elDeg, tofS);
			gfx.centeredText(this.font, trimToWidth(tele1, innerW), innerX + innerW / 2, y, theme.textBright());
			y += 11;

			if (sol != null && (sol.feasible() || sol.obstacleHit().isPresent()) && y + 10 <= maxContentY) {
				String tele2 = String.format(Locale.ROOT, "\u2191%.0fм · \u00B1%.0f\u00D7%.0fм",
					apexRelM, sol.dispLongM(), sol.dispLatM());
				if (shouldShowChargeControl(spec, shell)) {
					tele2 += " · З" + (sol.resolvedCharge() + 1);
				}
				gfx.centeredText(this.font, trimToWidth(tele2, innerW), innerX + innerW / 2, y, theme.textMuted());
				y += 11;
			}
		}

		gfx.horizontalLine(innerX, innerX + innerW - 1, y, withAlpha(theme.border(), 0.55f));
		y += 5;

		// 6. Vehicle-specific controls — ONLY buttons actually supported by this vehicle!
		if (shouldShowMrsiControl(spec)) {
			int halfW = (innerW - 4) / 2;
			addButton(innerX, y, halfW, 14, "1 ВЫСТР", map.fireMode == MODE_SPG_POINT, true, 0, () -> {
				map.fireMode = MODE_SPG_POINT;
				map.sendCurrentAimRequest();
			});
			String mrsiLabel = "MRSI \u00D7" + Math.min(map.mrsiRounds, indirect.mrsiMaxRounds());
			addButton(innerX + halfW + 4, y, innerW - halfW - 4, 14, mrsiLabel, map.fireMode == MODE_SPG_MRSI, !fccDisabled, 0, () -> {
				if (map.fireMode != MODE_SPG_MRSI) {
					map.fireMode = MODE_SPG_MRSI;
					map.mrsiRounds = Math.min(3, indirect.mrsiMaxRounds());
				} else {
					map.mrsiRounds = map.mrsiRounds >= indirect.mrsiMaxRounds() ? 2 : map.mrsiRounds + 1;
				}
				map.sendCurrentAimRequest();
			});
			y += 17;
		}

		if (shouldShowArcControl(spec)) {
			int halfW = (innerW - 4) / 2;
			addButton(innerX, y, halfW, 14, "НИЗК", map.arc == ARC_LOW, true, 0, () -> {
				map.arc = ARC_LOW;
				map.sendCurrentAimRequest();
			});
			addButton(innerX + halfW + 4, y, innerW - halfW - 4, 14, "ВЫС", map.arc == ARC_HIGH, true, 0, () -> {
				map.arc = ARC_HIGH;
				map.sendCurrentAimRequest();
			});
			y += 17;
		}

		if (shouldShowChargeControl(spec, shell)) {
			int chargeCount = activeChargeCount(spec, st);
			int cols = 1 + chargeCount;
			int gap = 2;
			int btnW = (innerW - gap * (cols - 1)) / cols;
			addButton(innerX, y, btnW, 14, "АВТО", map.chargeIndex == CHARGE_AUTO, true, 0, () -> {
				map.chargeIndex = CHARGE_AUTO;
				map.sendCurrentAimRequest();
			});
			for (int c = 0; c < chargeCount; c++) {
				int idx = c;
				int bx = innerX + (c + 1) * (btnW + gap);
				int w = (c == chargeCount - 1) ? (innerX + innerW - bx) : btnW;
				addButton(bx, y, w, 14, "З" + (c + 1), map.chargeIndex == idx, true, 0, () -> {
					map.chargeIndex = idx;
					map.sendCurrentAimRequest();
				});
			}
			y += 17;
		}

		if (indirect.mlrsMode() == MlrsFireMode.AREA_CREEPING_SALVO) {
			int halfW = (innerW - 4) / 2;
			addButton(innerX, y, halfW, 14, "ЗОНА", map.fireMode == MODE_MLRS_AREA, true, 0, () -> {
				map.fireMode = MODE_MLRS_AREA;
				map.targetB = null;
				map.sendCurrentAimRequest();
			});
			addButton(innerX + halfW + 4, y, innerW - halfW - 4, 14, "ЛИНИЯ А\u2192Б", map.fireMode == MODE_MLRS_CREEPING_LINE, true, 0, () -> {
				map.fireMode = MODE_MLRS_CREEPING_LINE;
				map.sendCurrentAimRequest();
			});
			y += 17;

			if (map.fireMode == MODE_MLRS_AREA) {
				int stepBtnW = 18;
				addButton(innerX, y, stepBtnW, 14, "-", false, map.zoneRadiusM > MIN_ZONE_RADIUS_M, 0, () -> {
					map.zoneRadiusM = Math.max(MIN_ZONE_RADIUS_M, map.zoneRadiusM - 5.0f);
					map.sendCurrentAimRequest();
				});
				gfx.fill(innerX + stepBtnW + 2, y, innerX + innerW - stepBtnW - 2, y + 14, withAlpha(theme.headerBg(), 0.72f));
				gfx.centeredText(this.font, "R " + Math.round(map.zoneRadiusM) + "м", innerX + innerW / 2, y + 3, theme.textBright());
				addButton(innerX + innerW - stepBtnW, y, stepBtnW, 14, "+", false, map.zoneRadiusM < MAX_ZONE_RADIUS_M, 0, () -> {
					map.zoneRadiusM = Math.min(MAX_ZONE_RADIUS_M, map.zoneRadiusM + 5.0f);
					map.sendCurrentAimRequest();
				});
				y += 17;
			}

			if (shouldShowSalvoControl(spec)) {
				List<Integer> presets = indirect.salvoPresets();
				int gap = 2;
				int btnW = (innerW - gap * (presets.size() - 1)) / presets.size();
				for (int i = 0; i < presets.size(); i++) {
					int count = presets.get(i);
					int bx = innerX + i * (btnW + gap);
					int w = (i == presets.size() - 1) ? (innerX + innerW - bx) : btnW;
					addButton(bx, y, w, 14, Integer.toString(count), map.salvoCount == count, true, 0, () -> {
						map.salvoCount = count;
						map.sendCurrentAimRequest();
					});
				}
				y += 17;
			}
		} else if (indirect.mlrsMode() == MlrsFireMode.MULTI_TARGET_GMLRS) {
			int maxT = Math.max(1, indirect.maxTargets());
			List<double[]> all = map.collectAllTargets();
			gfx.text(this.font, "ЦЕЛИ " + all.size() + "/" + maxT, innerX, y + 2, theme.accent(), false);
			int popW = 24;
			addButton(innerX + innerW - popW, y, popW, 12, "-1", false, !all.isEmpty(), 0, map::popLastTarget);
			y += 15;
			double[] ownPos = st.pos();
			for (int i = 0; i < all.size() && y + 10 <= maxContentY; i++) {
				double[] pt = all.get(i);
				double dist = Math.hypot(pt[0] - ownPos[0], pt[2] - ownPos[2]);
				gfx.text(this.font, trimToWidth(String.format(Locale.ROOT, "[%d] %.0f м", i + 1, dist), innerW),
					innerX + 2, y, theme.textBright(), false);
				y += 10;
			}
		}

		if (sol != null && !sol.mrsiSchedule().isEmpty() && y + 12 <= maxContentY) {
			gfx.text(this.font, "MRSI:", innerX, y, theme.accent(), false);
			y += 10;
			for (int i = 0; i < sol.mrsiSchedule().size() && y + 9 <= maxContentY; i++) {
				MrsiRoundPlan r = sol.mrsiSchedule().get(i);
				String row = String.format(Locale.ROOT, "#%d З%d %+.0f\u00B0 +%.1fс",
					i + 1, r.chargeIdx() + 1, Math.toDegrees(r.pitchRad()), r.fireDelayS());
				gfx.text(this.font, trimToWidth(row, innerW), innerX + 2, y, theme.textBright(), false);
				y += 9;
			}
		} else if (sol != null && sol.salvoLastImpactS() > sol.salvoFirstImpactS() + 0.05f && y + 10 <= maxContentY) {
			String salvoTxt = String.format(Locale.ROOT, "ЗАЛП %.1f\u2013%.1fс", sol.salvoFirstImpactS(), sol.salvoLastImpactS());
			gfx.text(this.font, trimToWidth(salvoTxt, innerW), innerX, y, theme.textMuted(), false);
		}

		// 7. Pinned Bottom Action Buttons: Primary (ОГОНЬ / РАЗВЕРНУТЬ И ОГОНЬ / СТОП) + [ОПОРЫ] & [СБРОС].
		int actY = py + ph - 38;
		boolean autoDeploy = needsDeploy || (sol != null && !sol.feasible() && sol.rejectReason() == REJECT_NOT_DEPLOYED);
		boolean canExecute = canExecuteSolution(fccDisabled, map.targetA != null, sol);
		String primaryLabel = formatPrimaryActionLabel(activeSalvo, autoDeploy);
		if (activeSalvo) {
			addButton(innerX, actY, innerW, 17, primaryLabel, true, true, theme.danger(),
				() -> map.sendCancelOrder(ownVeh.vehicleId()));
		} else {
			int execAccent = autoDeploy ? theme.warn() : theme.ready();
			addButton(innerX, actY, innerW, 17, primaryLabel, canExecute, canExecute, execAccent,
				() -> map.sendExecuteOrder(ownVeh.vehicleId()));
		}

		int row2Y = actY + 20;
		if (hasDeploy) {
			int halfW = (innerW - 4) / 2;
			addButton(innerX, row2Y, halfW, 14, "ОПОРЫ", (ext & Sector0Flags.EXT_FLAG_DEPLOYED) != 0, true, 0,
				() -> map.toggleDeploy(ownVeh, spec));
			addButton(innerX + halfW + 4, row2Y, innerW - halfW - 4, 14, "СБРОС", false, map.targetA != null, 0,
				map::clearTargets);
		} else {
			addButton(innerX, row2Y, innerW, 14, "СБРОС", false, map.targetA != null, 0, map::clearTargets);
		}

		int mx = gfx.mouseX();
		int my = gfx.mouseY();
		for (PanelButton btn : panelButtons) {
			boolean hovered = btn.enabled() && btn.contains(mx, my);
			int accent = btn.accentOverride() != 0 ? btn.accentOverride() : theme.accent();
			int bg = !btn.enabled()
				? withAlpha(theme.panelBg(), 0.55f)
				: (btn.active() ? theme.buttonActiveBg() : (hovered ? theme.buttonHoverBg() : theme.buttonBg()));
			int border = !btn.enabled()
				? withAlpha(theme.border(), 0.35f)
				: (btn.active() || hovered ? accent : theme.border());
			int textCol = !btn.enabled()
				? theme.textDim()
				: (btn.active() ? accent : theme.textBright());

			gfx.fill(btn.x(), btn.y(), btn.x() + btn.w(), btn.y() + btn.h(), bg);
			gfx.outline(btn.x(), btn.y(), btn.w(), btn.h(), border);
			gfx.centeredText(
				this.font,
				trimToWidth(btn.label(), btn.w() - 4),
				btn.x() + btn.w() / 2,
				btn.y() + (btn.h() - 8) / 2,
				textCol
			);
		}
	}

	private static LayoutRects computeLayout(int screenW, int screenH) {
		int margin = screenW >= 600 ? 12 : 8;
		int gap = 6;
		int innerW = Math.max(200, screenW - margin * 2);
		int innerH = Math.max(160, screenH - margin * 2);
		int panelW = Math.clamp((int) Math.round(innerW * 0.21), 142, 186);
		int mapW = Math.max(120, innerW - panelW - gap);
		int panelX = margin + mapW + gap;
		return new LayoutRects(margin, margin, mapW, innerH, panelX, margin, panelW, innerH);
	}

	private void addButton(
		int x, int y, int w, int h,
		String label, boolean active, boolean enabled,
		int accentOverride, Runnable onClick
	) {
		panelButtons.add(new PanelButton(x, y, w, h, label, active, enabled, accentOverride, onClick));
	}

	// ---- Ballistic 2D Solver Helpers (mirroring Rust sector0_ballistics::indirect_solver) ----

	private static Sim2DResult simulateBallistic2D(
		double v0,
		double pitchRad,
		double dragCoeff,
		RocketMotorDef motor,
		double startY,
		double targetY,
		double maxTimeS
	) {
		if (!Double.isFinite(v0) || v0 <= 0.0 || !Double.isFinite(pitchRad) || Math.abs(pitchRad) > Math.PI * 0.5) {
			return null;
		}
		double vy = v0 * Math.sin(pitchRad);
		double vz = -v0 * Math.cos(pitchRad);
		double py = startY;
		double pz = 0.0;
		double apexY = startY;
		double motorRem = motor != null && Float.isFinite(motor.burnTimeS()) && motor.burnTimeS() > 0.0f
			? motor.burnTimeS() : 0.0;
		double motorAccel = motor != null && Float.isFinite(motor.thrustAccelMps2()) && motor.thrustAccelMps2() > 0.0f
			? motor.thrustAccelMps2() : 0.0;

		int maxSteps = Math.clamp((int) Math.ceil(maxTimeS / BALLISTIC_DT_S), 1, 2400);
		double age = 0.0;
		for (int i = 0; i < maxSteps; i++) {
			double speed = Math.hypot(vy, vz);
			double dvy = 0.0;
			double dvz = 0.0;
			if (motorRem > 0.0) {
				double burnDt = Math.min(BALLISTIC_DT_S, motorRem);
				motorRem = Math.max(0.0, motorRem - BALLISTIC_DT_S);
				if (motorAccel > 0.0 && speed > 1e-6) {
					double boost = (motorAccel * burnDt) / speed;
					dvy = vy * boost;
					dvz = vz * boost;
				}
			}
			double dragFactor = 1.0 / (1.0 + dragCoeff * speed * BALLISTIC_DT_S);
			double nvy = (vy + dvy) * dragFactor - GRAVITY_MPS2 * BALLISTIC_DT_S;
			double nvz = (vz + dvz) * dragFactor;
			double ny = py + (vy + nvy) * 0.5 * BALLISTIC_DT_S;
			double nz = pz + (vz + nvz) * 0.5 * BALLISTIC_DT_S;
			if (ny > apexY) {
				apexY = ny;
			}
			if (nvy <= 0.0 && py >= targetY && ny <= targetY && py > ny) {
				double alpha = Math.clamp((py - targetY) / (py - ny), 0.0, 1.0);
				double rangeM = (-pz) + alpha * ((-nz) - (-pz));
				double tof = age + alpha * BALLISTIC_DT_S;
				return new Sim2DResult(rangeM, tof, apexY);
			}
			py = ny;
			pz = nz;
			vy = nvy;
			vz = nvz;
			age += BALLISTIC_DT_S;
		}
		return null;
	}

	private static double[] solvePitchForCharge(
		double v0,
		double dragCoeff,
		RocketMotorDef motor,
		double minPitch,
		double maxPitch,
		double startY,
		double targetY,
		double targetRange,
		int arc,
		double maxTimeS
	) {
		double gLo = minPitch;
		double gHi = maxPitch;
		double c = gHi - GOLDEN_INV_PHI * (gHi - gLo);
		double d = gLo + GOLDEN_INV_PHI * (gHi - gLo);
		Sim2DResult sc = simulateBallistic2D(v0, c, dragCoeff, motor, startY, targetY, maxTimeS);
		Sim2DResult sd = simulateBallistic2D(v0, d, dragCoeff, motor, startY, targetY, maxTimeS);
		double fc = sc != null ? sc.rangeM() : -1.0;
		double fd = sd != null ? sd.rangeM() : -1.0;

		for (int i = 0; i < GOLDEN_ITERS; i++) {
			if (fc < 0.0 && fd < 0.0) {
				gLo = c;
				c = d;
				fc = fd;
				d = gLo + GOLDEN_INV_PHI * (gHi - gLo);
				sd = simulateBallistic2D(v0, d, dragCoeff, motor, startY, targetY, maxTimeS);
				fd = sd != null ? sd.rangeM() : -1.0;
			} else if (fc > fd) {
				gHi = d;
				d = c;
				fd = fc;
				c = gHi - GOLDEN_INV_PHI * (gHi - gLo);
				sc = simulateBallistic2D(v0, c, dragCoeff, motor, startY, targetY, maxTimeS);
				fc = sc != null ? sc.rangeM() : -1.0;
			} else {
				gLo = c;
				c = d;
				fc = fd;
				d = gLo + GOLDEN_INV_PHI * (gHi - gLo);
				sd = simulateBallistic2D(v0, d, dragCoeff, motor, startY, targetY, maxTimeS);
				fd = sd != null ? sd.rangeM() : -1.0;
			}
		}

		double thetaOpt = 0.5 * (gLo + gHi);
		Sim2DResult opt = simulateBallistic2D(v0, thetaOpt, dragCoeff, motor, startY, targetY, maxTimeS);
		if (opt == null || targetRange > opt.rangeM() + ROOT_TOL_M) {
			return null;
		}
		if (Math.abs(opt.rangeM() - targetRange) <= ROOT_TOL_M) {
			return new double[] {thetaOpt, opt.flightTimeS()};
		}

		double a;
		double b;
		Double ra;
		Double rb;
		boolean increasing;
		if (arc == ARC_LOW) {
			Sim2DResult minRes = simulateBallistic2D(v0, minPitch, dragCoeff, motor, startY, targetY, maxTimeS);
			if (minRes != null) {
				if (targetRange < minRes.rangeM() - ROOT_TOL_M) {
					return null;
				}
				if (Math.abs(minRes.rangeM() - targetRange) <= ROOT_TOL_M) {
					return new double[] {minPitch, minRes.flightTimeS()};
				}
			}
			a = minPitch;
			b = thetaOpt;
			ra = minRes != null ? minRes.rangeM() : null;
			rb = opt.rangeM();
			increasing = true;
		} else {
			Sim2DResult maxRes = simulateBallistic2D(v0, maxPitch, dragCoeff, motor, startY, targetY, maxTimeS);
			if (maxRes == null || targetRange < maxRes.rangeM() - ROOT_TOL_M) {
				return null;
			}
			if (Math.abs(maxRes.rangeM() - targetRange) <= ROOT_TOL_M) {
				return new double[] {maxPitch, maxRes.flightTimeS()};
			}
			a = thetaOpt;
			b = maxPitch;
			ra = opt.rangeM();
			rb = maxRes.rangeM();
			increasing = false;
		}

		double bestPitch = 0.0;
		double bestTof = 0.0;
		double bestErr = Double.POSITIVE_INFINITY;
		for (int i = 0; i < ROOT_ITERS; i++) {
			double mid;
			if (ra != null && rb != null && Math.abs(rb - ra) > 1e-4) {
				double secant = a + (b - a) * (targetRange - ra) / (rb - ra);
				double margin = 0.1 * (b - a);
				mid = (secant > a + margin && secant < b - margin) ? secant : 0.5 * (a + b);
			} else {
				mid = 0.5 * (a + b);
			}
			Sim2DResult s = simulateBallistic2D(v0, mid, dragCoeff, motor, startY, targetY, maxTimeS);
			if (s != null) {
				double err = Math.abs(s.rangeM() - targetRange);
				if (err < bestErr) {
					bestErr = err;
					bestPitch = mid;
					bestTof = s.flightTimeS();
				}
				if (err <= ROOT_TOL_M) {
					return new double[] {mid, s.flightTimeS()};
				}
				boolean tooShort = s.rangeM() < targetRange;
				if ((increasing && tooShort) || (!increasing && !tooShort)) {
					a = mid;
					ra = s.rangeM();
				} else {
					b = mid;
					rb = s.rangeM();
				}
			} else if (increasing) {
				a = mid;
				ra = null;
			} else {
				b = mid;
				rb = null;
			}
		}
		return bestErr <= 2.0 ? new double[] {bestPitch, bestTof} : null;
	}

	private static List<ChargeSpeed> collectChargeCandidates(ShellDef shell, int requestedChargeIndex) {
		List<ChargeSpeed> out = new ArrayList<>();
		List<PropellantChargeDef> charges = shell.propellantCharges();
		if (!charges.isEmpty()) {
			if (requestedChargeIndex != CHARGE_AUTO) {
				if (requestedChargeIndex >= 0 && requestedChargeIndex < charges.size()) {
					double v = charges.get(requestedChargeIndex).muzzleVelocityMps();
					if (Double.isFinite(v) && v > 0.0) {
						out.add(new ChargeSpeed(requestedChargeIndex, v));
					}
				}
				return out;
			}
			for (int i = 0; i < charges.size(); i++) {
				double v = charges.get(i).muzzleVelocityMps();
				if (Double.isFinite(v) && v > 0.0) {
					out.add(new ChargeSpeed(i, v));
				}
			}
			return out;
		}
		double v0 = resolveLaunchSpeed(shell, 0);
		if (v0 > 0.0) {
			out.add(new ChargeSpeed(0, v0));
		}
		return out;
	}

	private static double resolveLaunchSpeed(ShellDef shell, int resolvedCharge) {
		if (shell == null) {
			return 120.0;
		}
		if (!shell.propellantCharges().isEmpty()) {
			int idx = Math.clamp(resolvedCharge, 0, shell.propellantCharges().size() - 1);
			float v = shell.propellantCharges().get(idx).muzzleVelocityMps();
			if (Float.isFinite(v) && v > 0.0f) {
				return v;
			}
		}
		if (shell.rocketMotor() != null
			&& Float.isFinite(shell.rocketMotor().exitVelocityMps())
			&& shell.rocketMotor().exitVelocityMps() > 0.0f) {
			return shell.rocketMotor().exitVelocityMps();
		}
		return Float.isFinite(shell.muzzleVelocityMps()) && shell.muzzleVelocityMps() > 0.0f
			? shell.muzzleVelocityMps() : 120.0;
	}

	private static double effectiveMaxTimeS(ShellDef shell) {
		return shell != null && Float.isFinite(shell.maxFlightTimeS()) && shell.maxFlightTimeS() > 0.0f
			? shell.maxFlightTimeS() : 45.0;
	}

	private static BallisticArc3D buildFallbackParabolicArc(double[] origin, double[] target, int arc, int maxSamples) {
		int n = Math.clamp(maxSamples, 8, 64);
		double dist = Math.hypot(target[0] - origin[0], target[2] - origin[2]);
		double archHeight = Math.max(20.0, dist * (arc == ARC_HIGH ? 0.36 : 0.16));
		double apexY = Math.max(origin[1], target[1]) + archHeight;
		List<double[]> pts = new ArrayList<>(n);
		for (int i = 0; i < n; i++) {
			double t = (double) i / (n - 1);
			double x = origin[0] + (target[0] - origin[0]) * t;
			double z = origin[2] + (target[2] - origin[2]) * t;
			double y = origin[1] + (target[1] - origin[1]) * t + 4.0 * t * (1.0 - t) * archHeight;
			pts.add(new double[] {x, y, z});
		}
		return new BallisticArc3D(
			pts, apexY, 0.5 * (origin[0] + target[0]), 0.5 * (origin[2] + target[2]),
			0.0, target[0], target[1], target[2], 0.0f, 0, false
		);
	}

	private static List<double[]> resamplePolyline(List<double[]> raw, int targetCount) {
		if (raw.size() <= targetCount) {
			return List.copyOf(raw);
		}
		List<double[]> out = new ArrayList<>(targetCount);
		double lastIdx = raw.size() - 1;
		for (int i = 0; i < targetCount; i++) {
			int idx = (int) Math.round(lastIdx * i / (targetCount - 1));
			out.add(raw.get(idx));
		}
		return List.copyOf(out);
	}

	// ---- Formatting & Drawing Primitives ----

	private void draw3DTargetPin(GuiGraphicsExtractor gfx, double[] worldPt, String label, int color, MapViewport vp) {
		double[] footS = worldToScreen3D(worldPt[0], worldPt[1], worldPt[2], map.refGroundY, vp);
		double[] topS = worldToScreen3D(worldPt[0], worldPt[1] + 5.0, worldPt[2], map.refGroundY, vp);
		int fx = (int) Math.round(footS[0]);
		int fy = (int) Math.round(footS[1]);
		int tx = (int) Math.round(topS[0]);
		int ty = Math.round((float) Math.min(topS[1], footS[1] - 5.0));

		gfx.fill(fx - 3, fy - 1, fx + 4, fy + 2, 0x70000000);
		gfx.verticalLine(fx, ty + 2, fy, withAlpha(color, 0.72f));
		gfx.horizontalLine(tx - 6, tx - 2, ty, color);
		gfx.horizontalLine(tx + 2, tx + 6, ty, color);
		gfx.verticalLine(tx, ty - 6, ty - 2, color);
		gfx.verticalLine(tx, ty + 2, ty + 6, color);
		gfx.fill(tx - 1, ty - 1, tx + 2, ty + 2, color);
		gfx.text(this.font, label, tx + 7, ty - 4, color, true);
	}

	private void drawBlockedMarker(GuiGraphicsExtractor gfx, int x, int y, int color) {
		drawLine(gfx, x - 4, y - 4, x + 4, y + 4, 1.6f, color);
		drawLine(gfx, x - 4, y + 4, x + 4, y - 4, 1.6f, color);
		gfx.text(this.font, "\u2715 ПЕРЕКРЫТО", x + 6, y - 4, color, true);
	}

	private void drawTiltedDashedCircle(
		GuiGraphicsExtractor gfx,
		double worldX,
		double worldY,
		double worldZ,
		double radiusM,
		MapViewport vp,
		int color
	) {
		double rPx = radiusM * vp.pixelsPerMeter();
		int segs = Math.clamp((int) Math.round(rPx * 0.45), 24, 96);
		for (int i = 0; i < segs; i += 2) {
			double a0 = (2.0 * Math.PI * i) / segs;
			double a1 = (2.0 * Math.PI * (i + 1)) / segs;
			double[] p0 = worldToScreen3D(worldX + Math.cos(a0) * radiusM, worldY, worldZ + Math.sin(a0) * radiusM, map.refGroundY, vp);
			double[] p1 = worldToScreen3D(worldX + Math.cos(a1) * radiusM, worldY, worldZ + Math.sin(a1) * radiusM, map.refGroundY, vp);
			drawLine(gfx, (float) p0[0], (float) p0[1], (float) p1[0], (float) p1[1], 1.0f, color);
		}
	}

	private void drawTiltedDispersionEllipse(
		GuiGraphicsExtractor gfx,
		double worldX,
		double worldY,
		double worldZ,
		double rxM,
		double ryM,
		double rotRad,
		MapViewport vp,
		int color
	) {
		double cos = Math.cos(rotRad);
		double sin = Math.sin(rotRad);
		int segs = 36;
		double[] prev = worldToScreen3D(worldX + rxM * cos, worldY, worldZ + rxM * sin, map.refGroundY, vp);
		for (int i = 1; i <= segs; i++) {
			double a = (2.0 * Math.PI * i) / segs;
			double lx = Math.cos(a) * rxM;
			double lz = Math.sin(a) * ryM;
			double wx = worldX + lx * cos - lz * sin;
			double wz = worldZ + lx * sin + lz * cos;
			double[] next = worldToScreen3D(wx, worldY, wz, map.refGroundY, vp);
			drawLine(gfx, (float) prev[0], (float) prev[1], (float) next[0], (float) next[1], 1.2f, color);
			prev = next;
		}
	}

	private void drawGroundYawRay(
		GuiGraphicsExtractor gfx,
		double worldX,
		double worldY,
		double worldZ,
		double yawRad,
		double lenM,
		MapViewport vp,
		int color
	) {
		double[] p0 = worldToScreen3D(worldX, worldY, worldZ, map.refGroundY, vp);
		double[] p1 = worldToScreen3D(
			worldX - Math.sin(yawRad) * lenM, worldY, worldZ - Math.cos(yawRad) * lenM, map.refGroundY, vp
		);
		drawLine(gfx, (float) p0[0], (float) p0[1], (float) p1[0], (float) p1[1], 1.0f, color);
	}

	private static void drawTiltedHeadingTick(GuiGraphicsExtractor gfx, int cx, int cy, float yawRad, double lenPx, int color) {
		double fx = -Math.sin(yawRad);
		double fz = -Math.cos(yawRad) * TILT_Y_SCALE;
		drawLine(gfx, cx, cy, (float) (cx + fx * lenPx), (float) (cy + fz * lenPx), 1.4f, color);
	}

	private static void drawLine(GuiGraphicsExtractor gfx, float x0, float y0, float x1, float y1, float thickness, int color) {
		float dx = x1 - x0;
		float dy = y1 - y0;
		float len = (float) Math.hypot(dx, dy);
		if (len < 0.5f) {
			int ix = Math.round(x0);
			int iy = Math.round(y0);
			gfx.fill(ix, iy, ix + 1, iy + 1, color);
			return;
		}
		int thick = Math.max(1, Math.round(thickness));
		int half = thick / 2;
		gfx.pose().pushMatrix();
		gfx.pose().translate(x0, y0);
		gfx.pose().rotate((float) Math.atan2(dy, dx));
		gfx.fill(0, -half, Math.max(1, Math.round(len)), thick - half, color);
		gfx.pose().popMatrix();
	}

	private static void drawDashedLine(GuiGraphicsExtractor gfx, double x0, double y0, double x1, double y1, int color) {
		double dist = Math.hypot(x1 - x0, y1 - y0);
		if (dist < 2.0) {
			return;
		}
		double dash = 4.5;
		int count = Math.min(180, (int) Math.ceil(dist / (dash * 2.0)));
		for (int i = 0; i < count; i++) {
			double t0 = (i * 2.0 * dash) / dist;
			double t1 = Math.min(1.0, ((i * 2.0 + 1.0) * dash) / dist);
			drawLine(
				gfx,
				(float) (x0 + (x1 - x0) * t0), (float) (y0 + (y1 - y0) * t0),
				(float) (x0 + (x1 - x0) * t1), (float) (y0 + (y1 - y0) * t1),
				1.1f, color
			);
		}
	}

	private static void drawCountdownArc(GuiGraphicsExtractor gfx, int cx, int cy, double r, float progress, int color) {
		int steps = Math.max(4, Math.round(24.0f * progress));
		double sweep = 2.0 * Math.PI * progress;
		double start = -Math.PI * 0.5;
		double prevX = cx + Math.cos(start) * r;
		double prevY = cy + Math.sin(start) * r;
		for (int i = 1; i <= steps; i++) {
			double a = start + sweep * i / steps;
			double nx = cx + Math.cos(a) * r;
			double ny = cy + Math.sin(a) * r;
			drawLine(gfx, (float) prevX, (float) prevY, (float) nx, (float) ny, 1.2f, color);
			prevX = nx;
			prevY = ny;
		}
	}

	private static void drawDiamond(GuiGraphicsExtractor gfx, int cx, int cy, int r, int fillCol, int borderCol) {
		for (int dy = -r; dy <= r; dy++) {
			int span = r - Math.abs(dy);
			gfx.fill(cx - span, cy + dy, cx + span + 1, cy + dy + 1, fillCol);
		}
		drawLine(gfx, cx, cy - r, cx + r, cy, 1.0f, borderCol);
		drawLine(gfx, cx + r, cy, cx, cy + r, 1.0f, borderCol);
		drawLine(gfx, cx, cy + r, cx - r, cy, 1.0f, borderCol);
		drawLine(gfx, cx - r, cy, cx, cy - r, 1.0f, borderCol);
	}

	private static void drawCornerTicks(GuiGraphicsExtractor gfx, int x, int y, int w, int h, int len, int color) {
		int x1 = x + w - 1;
		int y1 = y + h - 1;
		gfx.horizontalLine(x, x + len, y, color);
		gfx.verticalLine(x, y, y + len, color);
		gfx.horizontalLine(x1 - len, x1, y, color);
		gfx.verticalLine(x1, y, y + len, color);
		gfx.horizontalLine(x, x + len, y1, color);
		gfx.verticalLine(x, y1 - len, y1, color);
		gfx.horizontalLine(x1 - len, x1, y1, color);
		gfx.verticalLine(x1, y1 - len, y1, color);
	}

	private static int resolveStatusColor(
		boolean fccDisabled,
		boolean activeSalvo,
		boolean hasTarget,
		VehicleState st,
		IndirectSolution sol,
		Theme theme
	) {
		if (fccDisabled) {
			return theme.danger();
		}
		if (activeSalvo) {
			return theme.ready();
		}
		if (!hasTarget) {
			return theme.textMuted();
		}
		if (sol == null) {
			return theme.warn();
		}
		if (sol.obstacleHit().isPresent()) {
			return theme.danger();
		}
		if (!sol.feasible()) {
			return sol.rejectReason() == REJECT_NOT_DEPLOYED ? theme.warn() : theme.danger();
		}
		return isBarrelReady(st, sol) ? theme.ready() : theme.warn();
	}

	private static boolean isBarrelReady(VehicleState st, IndirectSolution sol) {
		if (st == null || sol == null || !sol.feasible()) {
			return false;
		}
		double currentWorldYaw = st.yawRad() + st.turretYawRad();
		double yawErr = Math.abs(wrapAngleRad(sol.targetYawRad() - currentWorldYaw));
		double pitchErr = Math.abs(sol.targetPitchRad() - st.turretPitchRad());
		return yawErr <= Math.toRadians(0.5) && pitchErr <= Math.toRadians(0.5);
	}

	private static double yawToCompassDegrees(float worldYawRad) {
		double deg = (-Math.toDegrees(worldYawRad)) % 360.0;
		return deg < 0.0 ? deg + 360.0 : deg;
	}

	private static double wrapAngleRad(double rad) {
		double w = (rad + Math.PI) % (2.0 * Math.PI);
		return (w < 0.0 ? w + 2.0 * Math.PI : w) - Math.PI;
	}

	public static String formatDeployStatus(VehicleSpec spec, VehicleState st) {
		if (spec.deploy() == null || spec.deploy().kind() == DeployKind.NONE) {
			return "ГОТОВ";
		}
		int ext = st.extFlags();
		if ((ext & Sector0Flags.EXT_FLAG_JACK_DISABLED) != 0) {
			return "ОПОРЫ ПОВРЕЖДЕНЫ";
		}
		if ((ext & Sector0Flags.EXT_FLAG_DEPLOYED) != 0) {
			return "ОПОРЫ: РАЗВЁРНУТ";
		}
		if ((ext & Sector0Flags.EXT_FLAG_DEPLOYING) != 0) {
			return String.format(Locale.ROOT, "РАЗВЁРТЫВАНИЕ %d%%", Math.round(st.deployProgress() * 100.0f));
		}
		if ((ext & Sector0Flags.EXT_FLAG_UNDEPLOYING) != 0) {
			return String.format(Locale.ROOT, "СВЁРТЫВАНИЕ %d%%", Math.round((1.0f - st.deployProgress()) * 100.0f));
		}
		return "НА ХОДУ [N — ОПОРЫ]";
	}

	private static String formatAmmoSummary(VehicleSpec spec, VehicleState st) {
		int total = st.bustleAmmoCount() + st.hullAmmoCount();
		ShellDef shell = activePrimaryShell(spec, st);
		if (shell == null) {
			return total + " шт";
		}
		String kindTag = switch (shell.kind()) {
			case HE -> "ОФ";
			case GUIDED_ARTILLERY -> "УАС";
			case SMOKE_SHELL -> "ДЫМ";
			case ROCKET -> "НУРС";
			case GUIDED_ROCKET -> "УРС";
			case HEAT -> "КС";
			case APFSDS -> "ОБПС";
			default -> "БП";
		};
		return total + " шт · " + Math.round(shell.caliberMm()) + "мм " + kindTag;
	}

	private static int activeChargeCount(VehicleSpec spec, VehicleState st) {
		ShellDef shell = activePrimaryShell(spec, st);
		if (shell == null || shell.propellantCharges().isEmpty()) {
			return 0;
		}
		return Math.min(7, shell.propellantCharges().size());
	}

	public static ShellDef activePrimaryShell(VehicleSpec spec, VehicleState st) {
		WeaponDef primary = null;
		for (WeaponDef w : spec.weapons()) {
			if (w.role().isPrimary()) {
				primary = w;
				break;
			}
		}
		if (primary == null || primary.ammoIds().isEmpty()) {
			return null;
		}
		int slot = st != null ? st.selectedAmmoSlot() : 0;
		int idx = Math.clamp(slot, 0, primary.ammoIds().size() - 1);
		return spec.findShell(primary.ammoIds().get(idx)).orElse(null);
	}

	public static String unitKindLabel(int kind) {
		return switch (kind) {
			case UNIT_KIND_MBT -> "ТАНК";
			case UNIT_KIND_SPG -> "САУ";
			case UNIT_KIND_MLRS -> "РСЗО";
			case UNIT_KIND_INFANTRY -> "ПЕХ";
			default -> "ЦЕЛЬ";
		};
	}

	private static String gridColumnLabel(int colIndex) {
		int idx = Math.floorMod(colIndex, 26);
		int wrap = Math.floorDiv(colIndex, 26);
		char letter = (char) ('A' + idx);
		return wrap == 0 ? Character.toString(letter) : (letter + Integer.toString(wrap));
	}

	private String trimToWidth(String text, int maxPx) {
		if (text == null || maxPx <= 8 || this.font.width(text) <= maxPx) {
			return text == null ? "" : text;
		}
		String cut = text;
		while (cut.length() > 1 && this.font.width(cut + ".") > maxPx) {
			cut = cut.substring(0, cut.length() - 1);
		}
		return cut + ".";
	}

	private static double[] sanitizeVec3(double[] pt) {
		if (pt == null || pt.length != 3) {
			throw new IllegalArgumentException("target point must have length 3");
		}
		return new double[] {
			Double.isFinite(pt[0]) ? pt[0] : 0.0,
			Double.isFinite(pt[1]) ? pt[1] : SatelliteTileCache.DEFAULT_UNLOADED_Y,
			Double.isFinite(pt[2]) ? pt[2] : 0.0
		};
	}

	private static int scaleRgb(int argb, double factor) {
		int a = argb & 0xFF000000;
		int r = Math.clamp((int) Math.round(((argb >>> 16) & 0xFF) * factor), 0, 255);
		int g = Math.clamp((int) Math.round(((argb >>> 8) & 0xFF) * factor), 0, 255);
		int b = Math.clamp((int) Math.round((argb & 0xFF) * factor), 0, 255);
		return a | (r << 16) | (g << 8) | b;
	}

	private static int withAlpha(int argb, float scale) {
		int a = Math.clamp(Math.round(((argb >>> 24) & 0xFF) * Math.clamp(scale, 0.0f, 1.0f)), 0, 255);
		return (a << 24) | (argb & 0x00FFFFFF);
	}
}

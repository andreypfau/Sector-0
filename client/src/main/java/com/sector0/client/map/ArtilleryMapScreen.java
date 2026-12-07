package com.sector0.client.map;

import com.mojang.blaze3d.platform.InputConstants;
import com.sector0.client.map.SatelliteTileCache.DecodedTile;
import com.sector0.client.map.SatelliteTileCache.TileKey;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.CabExclusionZoneDef;
import com.sector0.client.model.VehicleSpec.DeployKind;
import com.sector0.client.model.VehicleSpec.IndirectFireSpec;
import com.sector0.client.model.VehicleSpec.MlrsFireMode;
import com.sector0.client.model.VehicleSpec.NationId;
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
import java.util.List;
import java.util.Locale;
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
 * 2.5D Oblique Satellite Artillery Tablet ({@code M} key screen) styled in NATO AFATDS (cyan/slate)
 * or RU ASUNO (warm amber/olive) themes.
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

	public static final int REJECT_OBSTACLE_BLOCKED = 3;
	public static final int REJECT_NOT_DEPLOYED = 7;

	public static final int UNIT_KIND_MBT = 0;
	public static final int UNIT_KIND_SPG = 1;
	public static final int UNIT_KIND_MLRS = 2;
	public static final int UNIT_KIND_INFANTRY = 3;

	public static final double MIN_ZOOM = 0.5;
	public static final double MAX_ZOOM = 4.0;
	public static final double BASE_PIXELS_PER_METER = 0.75;
	public static final float MIN_ZONE_RADIUS_M = 25.0f;
	public static final float MAX_ZONE_RADIUS_M = 90.0f;
	public static final float DEFAULT_ZONE_RADIUS_M = 45.0f;
	private static final int ELEVATION_SLICE_HEIGHT_PX = 76;
	private static final long DRAG_AIM_THROTTLE_MS = 100L;
	private static final float SPOT_DURATION_S = 10.0f;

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
			return Math.hypot(Math.max(1, width), Math.max(1, height)) * 0.5 / Math.max(1e-6, pixelsPerMeter());
		}

		public boolean contains(double mx, double my) {
			return mx >= x && mx < x + width && my >= y && my < y + height;
		}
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
		int laserColor,
		double milsPerCircle
	) {
		static final Theme AFATDS_NATO = new Theme(
			"AFATDS",
			0xB404080D,
			0xE8080E14,
			0xF00D1822,
			0xFF0A1118,
			0xD8111E28,
			0xEE182E3E,
			0xEE1A3C4C,
			0x884A7C96,
			0x364A7C96,
			0xFF56DCF2,
			0xFF4BE365,
			0xFFF2BE38,
			0xFFE84242,
			0xFFEBF4FA,
			0xFF8EA8BA,
			0xFF5E7382,
			0xFF48D8E8,
			0xFFFFE048,
			6400.0
		);

		static final Theme ASUNO_RU = new Theme(
			"ASUNO",
			0xB4060A05,
			0xE80B100A,
			0xF0131C11,
			0xFF0C120B,
			0xD8162014,
			0xEE22311E,
			0xEE35421D,
			0x887C8A58,
			0x367C8A58,
			0xFFF2BE38,
			0xFF6CE060,
			0xFFEE8428,
			0xFFE84242,
			0xFFF4F2E4,
			0xFFA2AA8C,
			0xFF6C745B,
			0xFF5CE08C,
			0xFFFFE048,
			6000.0
		);

		static Theme forNation(NationId nation) {
			return nation == NationId.RU ? ASUNO_RU : AFATDS_NATO;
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
		int sliceX, int sliceY, int sliceW, int sliceH,
		int panelX, int panelY, int panelW, int panelH
	) {
	}

	private final ClientWorldState worldState;
	private final VehicleAssetRegistry assets;
	private final SatelliteTileCache tileCache;
	private final Consumer<ClientMessage> packetSender;

	private final List<PanelButton> panelButtons = new ArrayList<>();

	private double centerWorldX;
	private double centerWorldZ;
	private double zoom = 1.0;
	private boolean cameraInitialized;

	private int fireMode = MODE_SPG_POINT;
	private int arc = ARC_LOW;
	private int chargeIndex = CHARGE_AUTO;
	private int mrsiRounds = 3;
	private int salvoCount = 6;
	private float zoneRadiusM = DEFAULT_ZONE_RADIUS_M;
	private double[] targetA;
	private double[] targetB;
	private final List<double[]> extraTargets = new ArrayList<>();
	private String initializedSpecId;

	private boolean panningRmb;
	private double rmbStartX;
	private double rmbStartY;
	private boolean rmbMoved;
	private boolean draggingCreepLmb;
	private long lastDragAimSentMs;

	public ArtilleryMapScreen(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		SatelliteTileCache tileCache,
		Consumer<ClientMessage> packetSender
	) {
		super(Component.literal("Tactical Artillery Map"));
		this.worldState = Objects.requireNonNull(worldState, "worldState");
		this.assets = Objects.requireNonNull(assets, "assets");
		this.tileCache = Objects.requireNonNull(tileCache, "tileCache");
		this.packetSender = Objects.requireNonNull(packetSender, "packetSender");
		syncInitialVehicleState();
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
	 * Projects world horizontal coordinates {@code (worldX, worldZ)} into screen pixels inside {@code viewport}.
	 * North ({@code -Z}) maps upward; East ({@code +X}) maps rightward.
	 */
	public static double[] worldToScreen(double worldX, double worldZ, MapViewport viewport) {
		Objects.requireNonNull(viewport, "viewport");
		double scale = viewport.pixelsPerMeter();
		double cx = viewport.x() + viewport.width() * 0.5;
		double cy = viewport.y() + viewport.height() * 0.5;
		return new double[] {
			cx + (worldX - viewport.centerWorldX()) * scale,
			cy + (worldZ - viewport.centerWorldZ()) * scale
		};
	}

	/**
	 * Inverse of {@link #worldToScreen(double, double, MapViewport)}: converts screen pixel {@code (screenX, screenY)}
	 * to world horizontal coordinates {@code [worldX, worldZ]}.
	 */
	public static double[] screenToWorld(double screenX, double screenY, MapViewport viewport) {
		Objects.requireNonNull(viewport, "viewport");
		double scale = Math.max(1e-6, viewport.pixelsPerMeter());
		double cx = viewport.x() + viewport.width() * 0.5;
		double cy = viewport.y() + viewport.height() * 0.5;
		return new double[] {
			viewport.centerWorldX() + (screenX - cx) / scale,
			viewport.centerWorldZ() + (screenY - cy) / scale
		};
	}

	/**
	 * Formats {@link IndirectSolution#rejectReason()} wire codes ({@code 0..7}) into concise military status tags.
	 * Matches Rust {@code reject_reason_to_wire}:
	 * {@code 0=None, 1=OutOfRange, 2=TooClose, 3=ObstacleBlocked, 4=YawLimit, 5=CabHazard, 6=FccDisabled, 7=NotDeployed}.
	 */
	public static String formatRejectReason(int rejectReason) {
		return switch (rejectReason) {
			case 0 -> "OK";
			case 1 -> "OUT OF RANGE";
			case 2 -> "TOO CLOSE";
			case 3 -> "BLOCKED";
			case 4 -> "YAW LIMIT";
			case 5 -> "CAB HAZARD";
			case 6 -> "FCC DISABLED";
			case 7 -> "DEPLOY REQUIRED";
			default -> "REJECTED (" + rejectReason + ")";
		};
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
	 * Computes the elevation-slice curve apex world Y, using the solved ballistic apex for both feasible
	 * and obstacle-blocked arcs so blocked trajectories pass through their plotted {@code X BLOCKED} marker.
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
		VehicleSpec spec = currentVehicleSpec();
		Theme theme = Theme.forNation(spec != null ? spec.nation() : NationId.USA);
		gfx.fill(0, 0, this.width, this.height, theme.screenBackdrop());
	}

	@Override
	public void tick() {
		if (!canOpen(worldState, assets)) {
			onClose();
			return;
		}
		syncInitialVehicleState();
		tileCache.ingestFrom(worldState);

		// Smooth WASD keyboard panning scaled to current zoom.
		double panSpeedM = 14.0 / Math.max(MIN_ZOOM, zoom);
		if (InputConstants.isKeyDown(InputConstants.KEY_W)) {
			centerWorldZ -= panSpeedM;
		}
		if (InputConstants.isKeyDown(InputConstants.KEY_S)) {
			centerWorldZ += panSpeedM;
		}
		if (InputConstants.isKeyDown(InputConstants.KEY_A)) {
			centerWorldX -= panSpeedM;
		}
		if (InputConstants.isKeyDown(InputConstants.KEY_D)) {
			centerWorldX += panSpeedM;
		}

		MapViewport vp = currentViewport();
		List<MapTileRequestEntry> reqs = tileCache.buildMissingOrStaleRequests(
			centerWorldX,
			centerWorldZ,
			vp.viewRadiusMeters() + 128.0,
			tileCache.activeStepBlocks(),
			System.currentTimeMillis()
		);
		if (!reqs.isEmpty()) {
			packetSender.accept(new MapTilesRequest(reqs));
		}
	}

	@Override
	public void extractRenderState(GuiGraphicsExtractor gfx) {
		VehicleClientEntity ownVeh = currentVehicle();
		VehicleSpec spec = currentVehicleSpec();
		if (ownVeh == null || spec == null || spec.indirectFire() == null) {
			return;
		}
		syncInitialVehicleState();

		Theme theme = Theme.forNation(spec.nation());
		LayoutRects layout = computeLayout(this.width, this.height);
		MapViewport vp = new MapViewport(
			layout.mapX(), layout.mapY(), layout.mapW(), layout.mapH(),
			centerWorldX, centerWorldZ, zoom
		);
		IndirectSolution sol = worldState.latestIndirectSolution()
			.filter(s -> s.vehicleId() == ownVeh.vehicleId())
			.orElse(null);

		renderMapViewport(gfx, vp, ownVeh, spec, sol, theme);
		renderElevationSlice(gfx, layout, ownVeh, sol, theme);
		renderControlPanel(gfx, layout, ownVeh, spec, sol, theme);
	}

	@Override
	public boolean mouseClicked(MouseButtonEvent event, boolean isDoubleClick) {
		double mx = event.x();
		double my = event.y();

		if (event.isLeftMouse()) {
			for (PanelButton btn : panelButtons) {
				if (btn.enabled() && btn.contains(mx, my)) {
					btn.onClick().run();
					return true;
				}
			}
		}

		MapViewport vp = currentViewport();
		if (!vp.contains(mx, my)) {
			return super.mouseClicked(event, isDoubleClick);
		}

		if (event.isRightMouse()) {
			panningRmb = true;
			rmbStartX = mx;
			rmbStartY = my;
			rmbMoved = false;
			return true;
		}

		if (event.isLeftMouse()) {
			VehicleSpec spec = currentVehicleSpec();
			if (spec == null || spec.indirectFire() == null) {
				return true;
			}
			double[] worldXZ = screenToWorld(mx, my, vp);
			double[] picked = tileCache.pickObliqueWorldPosition(worldXZ[0], worldXZ[1]);
			handleMapLeftClick(spec, picked);
			return true;
		}
		return super.mouseClicked(event, isDoubleClick);
	}

	@Override
	public boolean mouseDragged(MouseButtonEvent event, double dragX, double dragY) {
		if (panningRmb && event.isRightMouse()) {
			double scale = Math.max(1e-6, currentViewport().pixelsPerMeter());
			centerWorldX -= dragX / scale;
			centerWorldZ -= dragY / scale;
			if (Math.hypot(event.x() - rmbStartX, event.y() - rmbStartY) >= 4.0) {
				rmbMoved = true;
			}
			return true;
		}
		if (draggingCreepLmb && event.isLeftMouse() && fireMode == MODE_MLRS_CREEPING_LINE && targetA != null) {
			MapViewport vp = currentViewport();
			if (vp.contains(event.x(), event.y())) {
				double[] worldXZ = screenToWorld(event.x(), event.y(), vp);
				targetB = tileCache.pickObliqueWorldPosition(worldXZ[0], worldXZ[1]);
				long now = System.currentTimeMillis();
				if (now - lastDragAimSentMs >= DRAG_AIM_THROTTLE_MS) {
					lastDragAimSentMs = now;
					sendCurrentAimRequest();
				}
			}
			return true;
		}
		return super.mouseDragged(event, dragX, dragY);
	}

	@Override
	public boolean mouseReleased(MouseButtonEvent event) {
		if (event.isRightMouse() && panningRmb) {
			panningRmb = false;
			if (!rmbMoved && fireMode == MODE_MLRS_MULTI_TARGET) {
				removeMultiTargetNear(event.x(), event.y(), currentViewport());
			}
			return true;
		}
		if (event.isLeftMouse() && draggingCreepLmb) {
			draggingCreepLmb = false;
			if (targetA != null) {
				sendCurrentAimRequest();
			}
			return true;
		}
		return super.mouseReleased(event);
	}

	@Override
	public boolean mouseScrolled(double mouseX, double mouseY, double scrollX, double scrollY) {
		if (!Double.isFinite(scrollY) || scrollY == 0.0) {
			return false;
		}
		MapViewport vp = currentViewport();
		if (!vp.contains(mouseX, mouseY)) {
			return false;
		}
		boolean shiftDown = this.minecraft != null && this.minecraft.hasShiftDown();
		if (shiftDown && fireMode == MODE_MLRS_AREA) {
			float delta = scrollY > 0.0 ? 5.0f : -5.0f;
			zoneRadiusM = Math.clamp(zoneRadiusM + delta, MIN_ZONE_RADIUS_M, MAX_ZONE_RADIUS_M);
			sendCurrentAimRequest();
			return true;
		}

		// Zoom anchored around cursor world position.
		double[] before = screenToWorld(mouseX, mouseY, vp);
		double factor = scrollY > 0.0 ? 1.15 : (1.0 / 1.15);
		zoom = Math.clamp(zoom * factor, MIN_ZOOM, MAX_ZOOM);
		MapViewport afterVp = currentViewport();
		double[] after = screenToWorld(mouseX, mouseY, afterVp);
		centerWorldX += before[0] - after[0];
		centerWorldZ += before[1] - after[1];
		return true;
	}

	@Override
	public boolean keyPressed(KeyEvent event) {
		int key = event.key();
		if (key == InputConstants.KEY_M || event.isEscape()) {
			onClose();
			return true;
		}
		VehicleClientEntity ownVeh = currentVehicle();
		VehicleSpec spec = currentVehicleSpec();
		if (ownVeh == null || spec == null || spec.indirectFire() == null) {
			return super.keyPressed(event);
		}
		IndirectFireSpec indirect = spec.indirectFire();

		if (key == InputConstants.KEY_SPACE) {
			sendExecuteOrder(ownVeh.vehicleId());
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
		if (key == InputConstants.KEY_Q || key == InputConstants.KEY_E) {
			int step = key == InputConstants.KEY_E ? 1 : -1;
			if (indirect.mlrsMode() == MlrsFireMode.AREA_CREEPING_SALVO) {
				cycleSalvoPreset(indirect, step);
			} else if (indirect.mlrsMode() == MlrsFireMode.NONE) {
				cycleCharge(spec, ownVeh, step);
			}
			sendCurrentAimRequest();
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
		if (indirect.mlrsMode() == MlrsFireMode.AREA_CREEPING_SALVO && !indirect.salvoPresets().isEmpty()) {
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
		return super.keyPressed(event);
	}

	@Override
	public void onClose() {
		if (this.minecraft != null) {
			this.minecraft.gui.setScreen(null);
		}
	}

	// ---- Rendering: 2.5D Oblique Satellite Map Viewport ----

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

		renderSatelliteTiles(gfx, vp);
		renderGridOverlay(gfx, vp, theme);
		renderRangeAndSectors(gfx, vp, ownVeh, spec, theme);
		renderTacticalSnapshotBlips(gfx, vp, ownVeh, theme);
		renderOwnProjectiles(gfx, vp, ownVeh.vehicleId(), theme);
		renderTargetsAndSolutionOverlay(gfx, vp, ownVeh, spec, sol, theme);
		renderOwnVehicleMarker(gfx, vp, ownVeh, theme);
		renderCompassAndScaleBar(gfx, vp, theme);
		renderCursorBadge(gfx, vp, ownVeh, sol, theme);

		gfx.disableScissor();
		gfx.outline(mx0, my0, mw, mh, theme.border());
		drawCornerTicks(gfx, mx0, my0, mw, mh, 7, theme.accent());
	}

	private void renderSatelliteTiles(GuiGraphicsExtractor gfx, MapViewport vp) {
		double[] topLeftW = screenToWorld(vp.x(), vp.y(), vp);
		double[] botRightW = screenToWorld(vp.x() + vp.width(), vp.y() + vp.height(), vp);
		double minWX = Math.min(topLeftW[0], botRightW[0]);
		double maxWX = Math.max(topLeftW[0], botRightW[0]);
		double minWZ = Math.min(topLeftW[1], botRightW[1]);
		double maxWZ = Math.max(topLeftW[1], botRightW[1]);

		for (DecodedTile tile : tileCache.cachedTilesSnapshot()) {
			int ox = tile.worldOriginX();
			int oz = tile.worldOriginZ();
			int span = tile.spanBlocks();
			if (ox + span < minWX || ox > maxWX || oz + span < minWZ || oz > maxWZ) {
				continue;
			}
			Identifier texId = tileCache.ensureTileTexture(new TileKey(tile.tileX(), tile.tileZ()));
			if (texId == null) {
				continue;
			}
			double[] p0 = worldToScreen(ox, oz, vp);
			double[] p1 = worldToScreen(ox + span, oz + span, vp);
			int x0 = (int) Math.floor(p0[0]);
			int y0 = (int) Math.floor(p0[1]);
			int x1 = (int) Math.ceil(p1[0]);
			int y1 = (int) Math.ceil(p1[1]);
			int drawW = Math.max(1, x1 - x0);
			int drawH = Math.max(1, y1 - y0);
			int side = tile.sideCells();
			gfx.blit(GuiPipeline.TEXTURED, texId, x0, y0, 0.0f, 0.0f, drawW, drawH, side, side, side, side, 0xFFFFFFFF);
		}
	}

	private void renderGridOverlay(GuiGraphicsExtractor gfx, MapViewport vp, Theme theme) {
		int gridStep = zoom < 0.72 ? 200 : (zoom > 2.2 ? 50 : 100);
		double[] tl = screenToWorld(vp.x(), vp.y(), vp);
		double[] br = screenToWorld(vp.x() + vp.width(), vp.y() + vp.height(), vp);

		int startX = Math.floorDiv((int) Math.floor(tl[0]), gridStep) * gridStep;
		int endX = (int) Math.ceil(br[0]);
		int startZ = Math.floorDiv((int) Math.floor(tl[1]), gridStep) * gridStep;
		int endZ = (int) Math.ceil(br[1]);

		for (int wx = startX; wx <= endX; wx += gridStep) {
			int sx = (int) Math.round(worldToScreen(wx, vp.centerWorldZ(), vp)[0]);
			if (sx <= vp.x() + 1 || sx >= vp.x() + vp.width() - 1) {
				continue;
			}
			gfx.verticalLine(sx, vp.y() + 1, vp.y() + vp.height() - 2, theme.gridLine());
			int colIdx = Math.floorDiv(wx, 100);
			String colLabel = gridColumnLabel(colIdx);
			gfx.text(this.font, colLabel, sx + 2, vp.y() + 3, withAlpha(theme.textMuted(), 0.72f), false);
		}
		for (int wz = startZ; wz <= endZ; wz += gridStep) {
			int sy = (int) Math.round(worldToScreen(vp.centerWorldX(), wz, vp)[1]);
			if (sy <= vp.y() + 1 || sy >= vp.y() + vp.height() - 1) {
				continue;
			}
			gfx.horizontalLine(vp.x() + 1, vp.x() + vp.width() - 2, sy, theme.gridLine());
			int rowIdx = Math.floorDiv(wz, 100);
			gfx.text(this.font, Integer.toString(rowIdx), vp.x() + 3, sy + 2, withAlpha(theme.textMuted(), 0.72f), false);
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
		double[] ownS = worldToScreen(st.pos()[0], st.pos()[2], vp);
		double scale = vp.pixelsPerMeter();

		// Reference range rings around firing battery (250 / 500 / 1000 / 1500 m).
		int ringColor = withAlpha(theme.border(), 0.45f);
		for (int distM : new int[] {250, 500, 1000, 1500}) {
			double rPx = distM * scale;
			if (rPx >= 18.0 && rPx <= Math.max(vp.width(), vp.height()) * 1.6) {
				drawDashedCircle(gfx, ownS[0], ownS[1], rPx, ringColor);
				int labelY = (int) Math.round(ownS[1] - rPx) + 2;
				int labelX = (int) Math.round(ownS[0]) + 3;
				if (vp.contains(labelX, labelY)) {
					gfx.text(this.font, distM + "m", labelX, labelY, withAlpha(theme.textMuted(), 0.65f), false);
				}
			}
		}

		// Turret yaw-limit sector lines (e.g., Grad +/-102 deg, HIMARS +/-165 deg).
		Float minYawDeg = spec.turret().minYawDeg();
		Float maxYawDeg = spec.turret().maxYawDeg();
		if (minYawDeg != null && maxYawDeg != null) {
			double lenPx = Math.min(260.0, Math.max(80.0, 350.0 * scale));
			int limitColor = withAlpha(theme.warn(), 0.55f);
			drawYawRay(gfx, ownS[0], ownS[1], st.yawRad() + Math.toRadians(minYawDeg), lenPx, limitColor);
			drawYawRay(gfx, ownS[0], ownS[1], st.yawRad() + Math.toRadians(maxYawDeg), lenPx, limitColor);
		}

		// Cab exclusion danger wedge ahead of MLRS cab.
		CabExclusionZoneDef cab = spec.indirectFire().cabExclusionZone();
		if (cab != null && cab.yawHalfDeg() > 0.0f) {
			double wedgeLen = Math.min(180.0, Math.max(48.0, 220.0 * scale));
			double halfRad = Math.toRadians(cab.yawHalfDeg());
			int cabEdge = withAlpha(theme.danger(), 0.72f);
			int cabFill = withAlpha(theme.danger(), 0.24f);
			drawYawRay(gfx, ownS[0], ownS[1], st.yawRad() - halfRad, wedgeLen, cabEdge);
			drawYawRay(gfx, ownS[0], ownS[1], st.yawRad() + halfRad, wedgeLen, cabEdge);
			int steps = 7;
			for (int i = 1; i < steps; i++) {
				double a = st.yawRad() - halfRad + (2.0 * halfRad * i) / steps;
				drawYawRay(gfx, ownS[0], ownS[1], a, wedgeLen * 0.85, cabFill);
			}
			double midX = ownS[0] - Math.sin(st.yawRad()) * (wedgeLen * 0.55);
			double midY = ownS[1] - Math.cos(st.yawRad()) * (wedgeLen * 0.55);
			if (vp.contains(midX, midY)) {
				gfx.centeredText(this.font, "CAB", (int) Math.round(midX), (int) Math.round(midY) - 4, cabEdge);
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
		TacticalMapSnapshot snap = worldState.latestTacticalMapSnapshot().orElse(null);
		if (snap == null) {
			return;
		}
		int myTeam = ownVeh.teamId();
		int myId = ownVeh.vehicleId();

		for (MapBlip blip : snap.blips()) {
			if (blip.id() == myId) {
				continue;
			}
			double[] sc = worldToScreen(blip.pos()[0], blip.pos()[2], vp);
			int bx = (int) Math.round(sc[0]);
			int by = (int) Math.round(sc[1]);
			if (!vp.contains(bx, by)) {
				continue;
			}
			boolean friendly = blip.team() == myTeam;
			if (!friendly && blip.remainingS() <= 0.0f) {
				continue;
			}
			String kindTag = unitKindLabel(blip.unitKind());
			if (friendly) {
				// Friendly cyan/green NATO box + heading arrow.
				gfx.fill(bx - 3, by - 3, bx + 4, by + 4, withAlpha(theme.allyBlip(), 0.28f));
				gfx.outline(bx - 3, by - 3, 7, 7, theme.allyBlip());
				drawHeadingTick(gfx, bx, by, blip.yawRad(), 9.0, theme.allyBlip());
				gfx.text(this.font, kindTag, bx + 5, by - 4, withAlpha(theme.allyBlip(), 0.88f), false);
			} else {
				// Actively spotted enemy red diamond + heading + radial countdown ring + live Xs timer.
				int enemyCol = theme.danger();
				drawDiamond(gfx, bx, by, 4, withAlpha(enemyCol, 0.35f), enemyCol);
				drawHeadingTick(gfx, bx, by, blip.yawRad(), 10.0, enemyCol);
				float ratio = Math.clamp(blip.remainingS() / SPOT_DURATION_S, 0.0f, 1.0f);
				drawCountdownArc(gfx, bx, by, 8.0, ratio, enemyCol);
				String label = String.format(Locale.ROOT, "%s %.1fs", kindTag, blip.remainingS());
				gfx.text(this.font, label, bx + 9, by - 4, enemyCol, true);
			}
		}

		// Allied LRF laser designator spots (for Krasnopol / observer cueing).
		for (LaserSpotBlip laser : snap.laserSpots()) {
			if (laser.remainingS() <= 0.0f) {
				continue;
			}
			double[] sc = worldToScreen(laser.pos()[0], laser.pos()[2], vp);
			int lx = (int) Math.round(sc[0]);
			int ly = (int) Math.round(sc[1]);
			if (!vp.contains(lx, ly)) {
				continue;
			}
			int col = theme.laserColor();
			gfx.horizontalLine(lx - 6, lx - 2, ly, col);
			gfx.horizontalLine(lx + 2, lx + 6, ly, col);
			gfx.verticalLine(lx, ly - 6, ly - 2, col);
			gfx.verticalLine(lx, ly + 2, ly + 6, col);
			gfx.fill(lx, ly, lx + 1, ly + 1, col);
			gfx.text(
				this.font,
				String.format(Locale.ROOT, "LSR %.0fs", laser.remainingS()),
				lx + 7, ly - 4, col, true
			);
		}
	}

	private void renderOwnProjectiles(GuiGraphicsExtractor gfx, MapViewport vp, int ownVehicleId, Theme theme) {
		for (ActiveProjectile proj : worldState.projectiles()) {
			if (proj.ownerVehicleId() != ownVehicleId) {
				continue;
			}
			double[] sc = worldToScreen(proj.x(), proj.z(), vp);
			int px = (int) Math.round(sc[0]);
			int py = (int) Math.round(sc[1]);
			if (!vp.contains(px, py)) {
				continue;
			}
			gfx.fill(px - 2, py - 2, px + 3, py + 3, theme.warn());
			gfx.fill(px - 1, py - 1, px + 2, py + 2, 0xFFFFFFFF);
		}
	}

	private void renderTargetsAndSolutionOverlay(
		GuiGraphicsExtractor gfx,
		MapViewport vp,
		VehicleClientEntity ownVeh,
		VehicleSpec spec,
		IndirectSolution sol,
		Theme theme
	) {
		if (targetA == null) {
			return;
		}
		VehicleState st = ownVeh.currState();
		double[] ownS = worldToScreen(st.pos()[0], st.pos()[2], vp);
		double[] aS = worldToScreen(targetA[0], targetA[2], vp);
		double scale = vp.pixelsPerMeter();

		boolean blocked = sol != null && sol.obstacleHit().isPresent();
		boolean feasible = sol != null && sol.feasible();
		int trajColor = !feasible ? theme.danger()
			: (blocked ? theme.danger() : (isBarrelReady(st, sol) ? theme.ready() : theme.warn()));

		if (fireMode == MODE_MLRS_MULTI_TARGET) {
			// Numbered HIMARS targets [1]..[6] with arcs from launcher.
			List<double[]> all = collectAllTargets();
			for (int i = 0; i < all.size(); i++) {
				double[] pt = all.get(i);
				double[] ps = worldToScreen(pt[0], pt[2], vp);
				int lineCol = i == 0 ? trajColor : withAlpha(theme.accent(), 0.72f);
				drawLine(gfx, (float) ownS[0], (float) ownS[1], (float) ps[0], (float) ps[1], 1.0f, lineCol);
				drawTargetPin(gfx, (int) Math.round(ps[0]), (int) Math.round(ps[1]), "[" + (i + 1) + "]", theme.accent());
			}
			if (blocked) {
				double[] obs = sol.obstacleHit().orElseThrow();
				double[] obsS = worldToScreen(obs[0], obs[2], vp);
				drawBlockedMarker(gfx, (int) Math.round(obsS[0]), (int) Math.round(obsS[1]), theme.danger());
			}
		} else {
			// Firing line origin -> targetA (green before obstacle, red dashed after obstacle).
			if (blocked) {
				double[] obs = sol.obstacleHit().orElseThrow();
				double[] obsS = worldToScreen(obs[0], obs[2], vp);
				drawLine(gfx, (float) ownS[0], (float) ownS[1], (float) obsS[0], (float) obsS[1], 1.2f, theme.ready());
				drawDashedLine(gfx, obsS[0], obsS[1], aS[0], aS[1], theme.danger());
				drawBlockedMarker(gfx, (int) Math.round(obsS[0]), (int) Math.round(obsS[1]), theme.danger());
			} else {
				drawLine(gfx, (float) ownS[0], (float) ownS[1], (float) aS[0], (float) aS[1], 1.2f, trajColor);
			}

			if (fireMode == MODE_MLRS_AREA) {
				double rPx = zoneRadiusM * scale;
				drawDashedCircle(gfx, aS[0], aS[1], rPx, withAlpha(theme.accent(), 0.90f));
				// Vogel spiral rocket distribution preview dots inside target circle.
				int dots = Math.min(salvoCount, 40);
				double goldenAngle = 2.399963229728653;
				for (int i = 0; i < dots; i++) {
					double rNorm = Math.sqrt((i + 0.5) / Math.max(1, dots));
					double ang = i * goldenAngle;
					int dx = (int) Math.round(aS[0] + Math.cos(ang) * rPx * rNorm);
					int dy = (int) Math.round(aS[1] + Math.sin(ang) * rPx * rNorm);
					gfx.fill(dx, dy, dx + 2, dy + 2, withAlpha(theme.warn(), 0.78f));
				}
				drawTargetPin(gfx, (int) Math.round(aS[0]), (int) Math.round(aS[1]), "AREA " + Math.round(zoneRadiusM) + "m", theme.accent());
			} else if (fireMode == MODE_MLRS_CREEPING_LINE) {
				drawTargetPin(gfx, (int) Math.round(aS[0]), (int) Math.round(aS[1]), "A", theme.accent());
				if (targetB != null) {
					double[] bS = worldToScreen(targetB[0], targetB[2], vp);
					drawLine(gfx, (float) aS[0], (float) aS[1], (float) bS[0], (float) bS[1], 2.0f, theme.warn());
					int ticks = Math.min(salvoCount, 20);
					for (int i = 1; i < ticks; i++) {
						double t = (double) i / ticks;
						int tx = (int) Math.round(aS[0] + (bS[0] - aS[0]) * t);
						int ty = (int) Math.round(aS[1] + (bS[1] - aS[1]) * t);
						gfx.fill(tx - 1, ty - 1, tx + 2, ty + 2, theme.accent());
					}
					drawTargetPin(gfx, (int) Math.round(bS[0]), (int) Math.round(bS[1]), "B", theme.warn());
				}
			} else {
				// SPG Point / MRSI: oriented dispersion ellipse + pin A.
				if (sol != null && (sol.dispLongM() > 0.1f || sol.dispLatM() > 0.1f)) {
					double azRad = Math.atan2(targetA[2] - st.pos()[2], targetA[0] - st.pos()[0]);
					double rx = Math.max(3.0, sol.dispLongM() * scale);
					double ry = Math.max(3.0, sol.dispLatM() * scale);
					drawRotatedEllipse(gfx, aS[0], aS[1], rx, ry, azRad, trajColor);
				}
				String pinLabel = fireMode == MODE_SPG_MRSI ? "A [MRSI x" + mrsiRounds + "]" : "A";
				drawTargetPin(gfx, (int) Math.round(aS[0]), (int) Math.round(aS[1]), pinLabel, trajColor);
			}
		}
	}

	private void renderOwnVehicleMarker(
		GuiGraphicsExtractor gfx,
		MapViewport vp,
		VehicleClientEntity ownVeh,
		Theme theme
	) {
		VehicleState st = ownVeh.currState();
		double[] sc = worldToScreen(st.pos()[0], st.pos()[2], vp);
		int ox = (int) Math.round(sc[0]);
		int oy = (int) Math.round(sc[1]);
		if (!vp.contains(ox, oy)) {
			return;
		}
		// Hull heading line + vehicle box.
		drawHeadingTick(gfx, ox, oy, st.yawRad(), 11.0, theme.textBright());
		gfx.fill(ox - 4, oy - 4, ox + 5, oy + 5, withAlpha(theme.accent(), 0.36f));
		gfx.outline(ox - 4, oy - 4, 9, 9, theme.accent());
		// Live turret / launcher azimuth vector.
		double worldTurretYaw = st.yawRad() + st.turretYawRad();
		drawYawRay(gfx, ox, oy, worldTurretYaw, 26.0, theme.ready());
	}

	private void renderCompassAndScaleBar(GuiGraphicsExtractor gfx, MapViewport vp, Theme theme) {
		// Top-right North arrow.
		int nx = vp.x() + vp.width() - 18;
		int ny = vp.y() + 18;
		gfx.fill(nx - 10, ny - 12, nx + 11, ny + 12, withAlpha(theme.panelBg(), 0.80f));
		gfx.outline(nx - 10, ny - 12, 21, 24, theme.border());
		gfx.centeredText(this.font, "N", nx, ny - 10, theme.accent());
		gfx.verticalLine(nx, ny, ny + 8, theme.accent());
		gfx.fill(nx - 1, ny + 1, nx + 2, ny + 3, theme.accent());

		// Bottom-right scale bar.
		int barMeters = zoom < 0.75 ? 200 : (zoom > 2.0 ? 50 : 100);
		int barPx = Math.max(24, (int) Math.round(barMeters * vp.pixelsPerMeter()));
		int bx1 = vp.x() + vp.width() - 10;
		int bx0 = bx1 - barPx;
		int by = vp.y() + vp.height() - 12;
		gfx.fill(bx0 - 4, by - 11, bx1 + 4, by + 5, withAlpha(theme.panelBg(), 0.78f));
		gfx.horizontalLine(bx0, bx1, by, theme.accent());
		gfx.verticalLine(bx0, by - 3, by + 1, theme.accent());
		gfx.verticalLine(bx1, by - 3, by + 1, theme.accent());
		gfx.centeredText(this.font, barMeters + "m", (bx0 + bx1) / 2, by - 10, theme.textBright());
	}

	private void renderCursorBadge(
		GuiGraphicsExtractor gfx,
		MapViewport vp,
		VehicleClientEntity ownVeh,
		IndirectSolution sol,
		Theme theme
	) {
		int mx = gfx.mouseX();
		int my = gfx.mouseY();
		if (!vp.contains(mx, my)) {
			return;
		}
		double[] worldXZ = screenToWorld(mx, my, vp);
		double[] ownPos = ownVeh.currState().pos();
		double dist = Math.hypot(worldXZ[0] - ownPos[0], worldXZ[1] - ownPos[2]);
		String badge = String.format(Locale.ROOT, "%.0fm", dist);
		if (sol != null && sol.feasible() && sol.flightTimeS() > 0.0f) {
			badge += String.format(Locale.ROOT, " | T-%.1fs | C%d %s",
				sol.flightTimeS(), sol.resolvedCharge() + 1, arc == ARC_HIGH ? "HI" : "LO");
		}
		int bw = this.font.width(badge) + 8;
		int bx = Math.min(mx + 10, vp.x() + vp.width() - bw - 4);
		int by = Math.max(vp.y() + 4, my - 14);
		gfx.fill(bx, by, bx + bw, by + 11, withAlpha(theme.panelBg(), 0.88f));
		gfx.outline(bx, by, bw, 11, theme.border());
		gfx.text(this.font, badge, bx + 4, by + 2, theme.textBright(), false);
	}

	// ---- Rendering: Bottom 76px Live Elevation Slice ----

	private void renderElevationSlice(
		GuiGraphicsExtractor gfx,
		LayoutRects layout,
		VehicleClientEntity ownVeh,
		IndirectSolution sol,
		Theme theme
	) {
		int sx = layout.sliceX();
		int sy = layout.sliceY();
		int sw = layout.sliceW();
		int sh = layout.sliceH();

		gfx.fill(sx, sy, sx + sw, sy + sh, theme.panelBg());
		gfx.outline(sx, sy, sw, sh, theme.border());
		gfx.horizontalLine(sx + 1, sx + sw - 2, sy + 12, withAlpha(theme.border(), 0.6f));
		gfx.text(this.font, "ELEVATION PROFILE", sx + 6, sy + 3, theme.accent(), false);

		int plotX = sx + 6;
		int plotY = sy + 15;
		int plotW = Math.max(20, sw - 12);
		int plotH = Math.max(16, sh - 20);

		if (targetA == null) {
			gfx.centeredText(
				this.font,
				"LMB ON MAP TO DESIGNATE TARGET & PLOT BALLISTIC PROFILE",
				sx + sw / 2, plotY + plotH / 2 - 4,
				theme.textMuted()
			);
			return;
		}

		double[] origin = ownVeh.currState().pos();
		double totalDist = Math.hypot(targetA[0] - origin[0], targetA[2] - origin[2]);
		int samples = Math.clamp(plotW / 3, 24, 128);
		float[] terrain = tileCache.sampleElevationSlice(origin[0], origin[2], targetA[0], targetA[2], samples);

		double minY = Math.min(origin[1], targetA[1]);
		double maxY = Math.max(origin[1], targetA[1]);
		for (float h : terrain) {
			minY = Math.min(minY, h);
			maxY = Math.max(maxY, h);
		}
		double apexY = resolveElevationSliceApexY(sol, origin[1], targetA[1], maxY, totalDist, arc);
		maxY = Math.max(maxY, apexY) + 12.0;
		minY -= 6.0;
		double spanY = Math.max(12.0, maxY - minY);

		String headerMeta = String.format(Locale.ROOT, "DIST %.0fm  APEX %.0fm", totalDist, apexY);
		int metaW = this.font.width(headerMeta);
		gfx.text(this.font, headerMeta, sx + sw - metaW - 6, sy + 3, theme.textBright(), false);

		// Render voxel terrain cross-section columns + crisp top ridge line.
		int terrainFill = withAlpha(theme.border(), 0.42f);
		int terrainRidge = withAlpha(theme.textMuted(), 0.90f);
		int baseY = plotY + plotH;
		for (int i = 0; i < samples; i++) {
			int colX0 = plotX + (int) Math.round((double) i * plotW / samples);
			int colX1 = Math.max(colX0 + 1, plotX + (int) Math.round((double) (i + 1) * plotW / samples));
			int topPy = elevationToPixelY(terrain[i], minY, spanY, plotY, plotH);
			gfx.fill(colX0, topPy, colX1, baseY, terrainFill);
			gfx.fill(colX0, topPy, colX1, Math.min(baseY, topPy + 1), terrainRidge);
		}

		// Ballistic curve from origin (t=0) through apex (t=0.52) to target (t=1).
		boolean blocked = sol != null && sol.obstacleHit().isPresent();
		double blockT = 2.0;
		double blockY = 0.0;
		if (blocked && totalDist > 1e-3) {
			double[] obs = sol.obstacleHit().orElseThrow();
			blockT = Math.clamp(Math.hypot(obs[0] - origin[0], obs[2] - origin[2]) / totalDist, 0.0, 1.0);
			blockY = obs[1];
		}

		int prevX = -1;
		int prevY = -1;
		int curveSteps = 48;
		int peakX = plotX + plotW / 2;
		int peakY = plotY + 4;
		for (int i = 0; i <= curveSteps; i++) {
			double t = (double) i / curveSteps;
			double linY = origin[1] + (targetA[1] - origin[1]) * t;
			double arch = 4.0 * t * (1.0 - t) * Math.max(0.0, apexY - (origin[1] + targetA[1]) * 0.5);
			double yWorld = linY + arch;
			int px = plotX + (int) Math.round(t * plotW);
			int py = elevationToPixelY(yWorld, minY, spanY, plotY, plotH);
			if (i == curveSteps / 2) {
				peakX = px;
				peakY = py;
			}
			if (prevX >= 0) {
				boolean afterBlock = blocked && t > blockT;
				int segCol = afterBlock ? theme.danger() : (sol != null && sol.feasible() ? theme.ready() : theme.warn());
				if (!afterBlock || (i & 1) == 0) {
					drawLine(gfx, prevX, prevY, px, py, 1.2f, segCol);
				}
			}
			prevX = px;
			prevY = py;
		}

		// APEX label near curve crest.
		gfx.centeredText(
			this.font,
			String.format(Locale.ROOT, "APEX %.0fm", apexY),
			Math.clamp(peakX, plotX + 28, plotX + plotW - 28),
			Math.max(plotY, peakY - 9),
			theme.accent()
		);

		// Red X BLOCKED marker on profile if server reported trajectory occlusion.
		if (blocked) {
			int bx = plotX + (int) Math.round(blockT * plotW);
			int by = elevationToPixelY(blockY, minY, spanY, plotY, plotH);
			drawBlockedMarker(gfx, bx, by, theme.danger());
		}

		// Origin & target endpoint markers.
		int origPy = elevationToPixelY(origin[1], minY, spanY, plotY, plotH);
		int targPy = elevationToPixelY(targetA[1], minY, spanY, plotY, plotH);
		gfx.fill(plotX - 1, origPy - 2, plotX + 3, origPy + 2, theme.accent());
		gfx.fill(plotX + plotW - 3, targPy - 2, plotX + plotW + 1, targPy + 2, blocked ? theme.danger() : theme.ready());
	}

	// ---- Rendering: Right AFATDS / ASUNO Fire Control Panel ----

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
		int ext = st.extFlags();
		boolean fccDisabled = (ext & Sector0Flags.EXT_FLAG_FCC_DISABLED) != 0;
		boolean activeSalvo = (ext & (Sector0Flags.EXT_FLAG_MRSI_ACTIVE | Sector0Flags.EXT_FLAG_SALVO_ACTIVE)) != 0;

		// 1. Header bar.
		int y = py + 1;
		gfx.fill(px + 1, y, px + pw - 1, y + 22, theme.headerBg());
		gfx.horizontalLine(px + 1, px + pw - 2, y + 22, theme.border());
		gfx.text(this.font, trimToWidth(spec.displayName().toUpperCase(Locale.ROOT), innerW - 44), innerX, y + 3, theme.textBright(), true);
		int tagW = this.font.width(theme.systemTag());
		gfx.text(this.font, theme.systemTag(), px + pw - tagW - 6, y + 3, theme.accent(), false);

		String ammoLine = formatAmmoSummary(spec, st);
		gfx.text(this.font, trimToWidth(ammoLine, innerW), innerX, y + 13, theme.textMuted(), false);
		y += 26;

		// 2. Deploy status strip.
		String deployText = formatDeployStatus(spec, st);
		int deployColor = (ext & Sector0Flags.EXT_FLAG_DEPLOYED) != 0
			? theme.ready()
			: ((ext & (Sector0Flags.EXT_FLAG_DEPLOYING | Sector0Flags.EXT_FLAG_UNDEPLOYING)) != 0
				? theme.warn() : theme.textMuted());
		gfx.fill(innerX, y, innerX + innerW, y + 13, withAlpha(theme.headerBg(), 0.78f));
		gfx.outline(innerX, y, innerW, 13, withAlpha(deployColor, 0.7f));
		gfx.centeredText(this.font, deployText, innerX + innerW / 2, y + 3, deployColor);
		y += 16;

		// 3. Red FCC DISABLED warning banner.
		if (fccDisabled) {
			gfx.fill(innerX, y, innerX + innerW, y + 14, 0xDD400A0A);
			gfx.outline(innerX, y, innerW, 14, theme.danger());
			gfx.centeredText(this.font, "FCC DISABLED", innerX + innerW / 2, y + 3, theme.danger());
			y += 17;
		}

		// 4. Context-sensitive fire mode controls.
		int bottomActionReserve = 48;
		int maxContentY = py + ph - bottomActionReserve;

		if (indirect.mlrsMode() == MlrsFireMode.NONE) {
			// SPG mode toggles: POINT / MRSI (if supported), LOW / HIGH, CHARGE AUTO/1/2/3.
			if (indirect.mrsiMaxRounds() >= 2) {
				int halfW = (innerW - 4) / 2;
				addButton(innerX, y, halfW, 14, "POINT", fireMode == MODE_SPG_POINT, true, 0, () -> {
					fireMode = MODE_SPG_POINT;
					sendCurrentAimRequest();
				});
				String mrsiLabel = "MRSI x" + Math.min(mrsiRounds, indirect.mrsiMaxRounds());
				addButton(innerX + halfW + 4, y, innerW - halfW - 4, 14, mrsiLabel, fireMode == MODE_SPG_MRSI, !fccDisabled, 0, () -> {
					if (fireMode != MODE_SPG_MRSI) {
						fireMode = MODE_SPG_MRSI;
						mrsiRounds = Math.min(3, indirect.mrsiMaxRounds());
					} else {
						mrsiRounds = mrsiRounds >= indirect.mrsiMaxRounds() ? 2 : mrsiRounds + 1;
					}
					sendCurrentAimRequest();
				});
				y += 17;
			}

			if (indirect.allowHighAngle()) {
				int halfW = (innerW - 4) / 2;
				addButton(innerX, y, halfW, 14, "LOW ARC", arc == ARC_LOW, true, 0, () -> {
					arc = ARC_LOW;
					sendCurrentAimRequest();
				});
				addButton(innerX + halfW + 4, y, innerW - halfW - 4, 14, "HIGH ARC", arc == ARC_HIGH, true, 0, () -> {
					arc = ARC_HIGH;
					sendCurrentAimRequest();
				});
				y += 17;
			}

			int chargeCount = activeChargeCount(spec, st);
			int cols = 1 + chargeCount;
			int gap = 2;
			int btnW = (innerW - gap * (cols - 1)) / cols;
			addButton(innerX, y, btnW, 14, "AUTO", chargeIndex == CHARGE_AUTO, true, 0, () -> {
				chargeIndex = CHARGE_AUTO;
				sendCurrentAimRequest();
			});
			for (int c = 0; c < chargeCount; c++) {
				int idx = c;
				int bx = innerX + (c + 1) * (btnW + gap);
				int w = (c == chargeCount - 1) ? (innerX + innerW - bx) : btnW;
				addButton(bx, y, w, 14, "C" + (c + 1), chargeIndex == idx, true, 0, () -> {
					chargeIndex = idx;
					sendCurrentAimRequest();
				});
			}
			y += 18;
		} else if (indirect.mlrsMode() == MlrsFireMode.AREA_CREEPING_SALVO) {
			// BM-21 Grad: AREA / CREEPING A->B, Radius -/+, Salvo presets.
			int halfW = (innerW - 4) / 2;
			addButton(innerX, y, halfW, 14, "AREA", fireMode == MODE_MLRS_AREA, true, 0, () -> {
				fireMode = MODE_MLRS_AREA;
				targetB = null;
				sendCurrentAimRequest();
			});
			addButton(innerX + halfW + 4, y, innerW - halfW - 4, 14, "CREEP A->B", fireMode == MODE_MLRS_CREEPING_LINE, true, 0, () -> {
				fireMode = MODE_MLRS_CREEPING_LINE;
				sendCurrentAimRequest();
			});
			y += 17;

			if (fireMode == MODE_MLRS_AREA) {
				int stepBtnW = 20;
				addButton(innerX, y, stepBtnW, 14, "-", false, zoneRadiusM > MIN_ZONE_RADIUS_M, 0, () -> {
					zoneRadiusM = Math.max(MIN_ZONE_RADIUS_M, zoneRadiusM - 5.0f);
					sendCurrentAimRequest();
				});
				gfx.fill(innerX + stepBtnW + 2, y, innerX + innerW - stepBtnW - 2, y + 14, withAlpha(theme.headerBg(), 0.72f));
				gfx.centeredText(this.font, "RADIUS " + Math.round(zoneRadiusM) + "m", innerX + innerW / 2, y + 3, theme.textBright());
				addButton(innerX + innerW - stepBtnW, y, stepBtnW, 14, "+", false, zoneRadiusM < MAX_ZONE_RADIUS_M, 0, () -> {
					zoneRadiusM = Math.min(MAX_ZONE_RADIUS_M, zoneRadiusM + 5.0f);
					sendCurrentAimRequest();
				});
				y += 17;
			}

			List<Integer> presets = indirect.salvoPresets();
			if (!presets.isEmpty()) {
				int gap = 2;
				int btnW = (innerW - gap * (presets.size() - 1)) / presets.size();
				for (int i = 0; i < presets.size(); i++) {
					int count = presets.get(i);
					int bx = innerX + i * (btnW + gap);
					int w = (i == presets.size() - 1) ? (innerX + innerW - bx) : btnW;
					addButton(bx, y, w, 14, Integer.toString(count), salvoCount == count, true, 0, () -> {
						salvoCount = count;
						sendCurrentAimRequest();
					});
				}
				y += 18;
			}
		} else if (indirect.mlrsMode() == MlrsFireMode.MULTI_TARGET_GMLRS) {
			// M142 HIMARS: Multi-target queue list [1..6] + POP / CLEAR.
			int maxT = Math.max(1, indirect.maxTargets());
			List<double[]> all = collectAllTargets();
			gfx.text(this.font, "GMLRS QUEUE " + all.size() + "/" + maxT, innerX, y + 2, theme.accent(), false);
			int popW = 28;
			addButton(innerX + innerW - popW, y, popW, 12, "POP", false, !all.isEmpty(), 0, this::popLastTarget);
			y += 15;
			double[] ownPos = st.pos();
			for (int i = 0; i < all.size() && y + 10 < maxContentY - 58; i++) {
				double[] pt = all.get(i);
				double dist = Math.hypot(pt[0] - ownPos[0], pt[2] - ownPos[2]);
				String row = String.format(Locale.ROOT, "[%d] %.0fm (%d,%d)",
					i + 1, dist, Math.round(pt[0]), Math.round(pt[2]));
				gfx.text(this.font, trimToWidth(row, innerW), innerX + 2, y, theme.textBright(), false);
				y += 10;
			}
			y += 4;
		}

		// 5. Ballistic Telemetry Block.
		gfx.horizontalLine(innerX, innerX + innerW - 1, y, withAlpha(theme.border(), 0.65f));
		y += 4;

		String statusLabel;
		int statusColor;
		if (fccDisabled) {
			statusLabel = "FCC DISABLED";
			statusColor = theme.danger();
		} else if (targetA == null) {
			statusLabel = "NO TARGET";
			statusColor = theme.textMuted();
		} else if (sol == null) {
			statusLabel = "SOLVING...";
			statusColor = theme.warn();
		} else if (sol.obstacleHit().isPresent()) {
			statusLabel = "BLOCKED";
			statusColor = theme.danger();
		} else if (!sol.feasible()) {
			statusLabel = formatRejectReason(sol.rejectReason());
			statusColor = sol.rejectReason() == REJECT_NOT_DEPLOYED ? theme.warn() : theme.danger();
		} else if (isBarrelReady(st, sol)) {
			statusLabel = "READY TO FIRE";
			statusColor = theme.ready();
		} else {
			statusLabel = "LAYING GUN...";
			statusColor = theme.warn();
		}

		gfx.fill(innerX, y, innerX + innerW, y + 13, withAlpha(statusColor, 0.16f));
		gfx.outline(innerX, y, innerW, 13, statusColor);
		gfx.centeredText(this.font, statusLabel, innerX + innerW / 2, y + 3, statusColor);
		y += 16;

		if (sol != null && y + 40 <= maxContentY) {
			double azDeg = yawToCompassDegrees(sol.targetYawRad());
			int azMils = (int) Math.round(azDeg * theme.milsPerCircle() / 360.0);
			double elDeg = Math.toDegrees(sol.targetPitchRad());

			drawTelemetryRow(gfx, innerX, y, innerW, "AZ",
				String.format(Locale.ROOT, "%05.1f\u00B0 (%d mil)", azDeg, azMils), theme);
			y += 10;
			drawTelemetryRow(gfx, innerX, y, innerW, "EL",
				String.format(Locale.ROOT, "%+.1f\u00B0 [C%d]", elDeg, sol.resolvedCharge() + 1), theme);
			y += 10;
			drawTelemetryRow(gfx, innerX, y, innerW, "TOF / APEX",
				String.format(Locale.ROOT, "%.1fs / %.0fm", sol.flightTimeS(), sol.apexY()), theme);
			y += 10;
			drawTelemetryRow(gfx, innerX, y, innerW, "DISP",
				String.format(Locale.ROOT, "%.0f x %.0f m", sol.dispLongM(), sol.dispLatM()), theme);
			y += 12;

			if (!sol.mrsiSchedule().isEmpty() && y + 12 <= maxContentY) {
				gfx.text(this.font, "MRSI SCHEDULE:", innerX, y, theme.accent(), false);
				y += 10;
				for (int i = 0; i < sol.mrsiSchedule().size() && y + 9 <= maxContentY; i++) {
					MrsiRoundPlan r = sol.mrsiSchedule().get(i);
					String row = String.format(Locale.ROOT, "#%d C%d %+.0f\u00B0 +%.1fs T%.1fs",
						i + 1, r.chargeIdx() + 1, Math.toDegrees(r.pitchRad()), r.fireDelayS(), r.flightTimeS());
					gfx.text(this.font, trimToWidth(row, innerW), innerX + 2, y, theme.textBright(), false);
					y += 9;
				}
			} else if (sol.salvoLastImpactS() > sol.salvoFirstImpactS() + 0.05f && y + 10 <= maxContentY) {
				drawTelemetryRow(gfx, innerX, y, innerW, "SALVO",
					String.format(Locale.ROOT, "%.1fs - %.1fs", sol.salvoFirstImpactS(), sol.salvoLastImpactS()), theme);
			}
		}

		// 6. Pinned Bottom Action Buttons: EXECUTE [SPACE], CANCEL, DEPLOY [N], CLEAR.
		int actY = py + ph - 40;
		boolean autoDeploy = sol != null && !sol.feasible() && sol.rejectReason() == REJECT_NOT_DEPLOYED;
		boolean canExecute = canExecuteSolution(fccDisabled, targetA != null, sol);
		if (activeSalvo) {
			addButton(innerX, actY, innerW, 17, "ABORT SALVO [BKSP]", true, true, theme.danger(),
				() -> sendCancelOrder(ownVeh.vehicleId()));
		} else {
			String execLabel = autoDeploy ? "AUTO-DEPLOY + FIRE" : "EXECUTE [SPACE]";
			int execAccent = autoDeploy ? theme.warn() : theme.ready();
			addButton(innerX, actY, innerW, 17, execLabel, canExecute, canExecute, execAccent,
				() -> sendExecuteOrder(ownVeh.vehicleId()));
		}

		int row2Y = actY + 20;
		int gap = 3;
		int bW = (innerW - gap * 2) / 3;
		boolean hasDeploy = spec.deploy() != null && spec.deploy().kind() != DeployKind.NONE;
		addButton(innerX, row2Y, bW, 14, "CANCEL", false, true, theme.danger(),
			() -> sendCancelOrder(ownVeh.vehicleId()));
		addButton(innerX + bW + gap, row2Y, bW, 14, "DEPLOY", (ext & Sector0Flags.EXT_FLAG_DEPLOYED) != 0, hasDeploy, 0,
			() -> toggleDeploy(ownVeh, spec));
		int clrX = innerX + (bW + gap) * 2;
		addButton(clrX, row2Y, innerX + innerW - clrX, 14, "CLEAR", false, targetA != null, 0,
			this::clearTargets);

		// Render all panel buttons cleanly in AFATDS / ASUNO flat tactical styling.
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

	// ---- Interaction & Packet Dispatch ----

	private void handleMapLeftClick(VehicleSpec spec, double[] picked) {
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

	private void removeMultiTargetNear(double screenX, double screenY, MapViewport vp) {
		List<double[]> all = collectAllTargets();
		int hitIdx = -1;
		double bestDist = 14.0;
		for (int i = 0; i < all.size(); i++) {
			double[] pt = all.get(i);
			double[] sc = worldToScreen(pt[0], pt[2], vp);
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
			if (extraTargets.isEmpty()) {
				targetA = null;
			} else {
				targetA = extraTargets.removeFirst();
			}
		} else {
			extraTargets.remove(hitIdx - 1);
		}
		if (targetA != null) {
			sendCurrentAimRequest();
		}
	}

	private void popLastTarget() {
		if (!extraTargets.isEmpty()) {
			extraTargets.removeLast();
		} else {
			targetA = null;
		}
		if (targetA != null) {
			sendCurrentAimRequest();
		}
	}

	private void clearTargets() {
		targetA = null;
		targetB = null;
		extraTargets.clear();
		draggingCreepLmb = false;
	}

	private void sendCurrentAimRequest() {
		if (targetA == null) {
			return;
		}
		VehicleClientEntity ownVeh = currentVehicle();
		VehicleSpec spec = currentVehicleSpec();
		if (ownVeh == null || spec == null || spec.indirectFire() == null) {
			return;
		}
		IndirectAimRequest req = buildAimRequest(
			ownVeh.vehicleId(),
			spec,
			fireMode,
			arc,
			chargeIndex,
			mrsiRounds,
			salvoCount,
			zoneRadiusM,
			targetA,
			Optional.ofNullable(targetB),
			extraTargets
		);
		packetSender.accept(req);
	}

	private void sendExecuteOrder(int vehicleId) {
		packetSender.accept(new IndirectFireOrder(vehicleId, ORDER_EXECUTE));
	}

	private void sendCancelOrder(int vehicleId) {
		packetSender.accept(new IndirectFireOrder(vehicleId, ORDER_CANCEL));
	}

	private void toggleDeploy(VehicleClientEntity ownVeh, VehicleSpec spec) {
		if (spec.deploy() == null || spec.deploy().kind() == DeployKind.NONE) {
			return;
		}
		int ext = ownVeh.extFlags();
		boolean deployedOrDeploying = (ext & (Sector0Flags.EXT_FLAG_DEPLOYED | Sector0Flags.EXT_FLAG_DEPLOYING)) != 0;
		packetSender.accept(new DeployToggle(ownVeh.vehicleId(), !deployedOrDeploying));
	}

	private void cycleCharge(VehicleSpec spec, VehicleClientEntity ownVeh, int step) {
		int count = activeChargeCount(spec, ownVeh.currState());
		if (count <= 0) {
			chargeIndex = CHARGE_AUTO;
			return;
		}
		// Order: AUTO (-1) -> 0 -> 1 -> ... -> count - 1
		int cur = chargeIndex == CHARGE_AUTO ? -1 : Math.clamp(chargeIndex, 0, count - 1);
		int total = count + 1;
		int next = Math.floorMod(cur + 1 + step, total) - 1;
		chargeIndex = next < 0 ? CHARGE_AUTO : next;
	}

	private void cycleSalvoPreset(IndirectFireSpec indirect, int step) {
		List<Integer> presets = indirect.salvoPresets();
		if (presets.isEmpty()) {
			return;
		}
		int idx = presets.indexOf(salvoCount);
		if (idx < 0) {
			idx = 0;
		}
		salvoCount = presets.get(Math.floorMod(idx + step, presets.size()));
	}

	private void cycleModeOrArc(IndirectFireSpec indirect) {
		if (indirect.mlrsMode() == MlrsFireMode.AREA_CREEPING_SALVO) {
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

	// ---- Vehicle & Layout Helpers ----

	private void syncInitialVehicleState() {
		VehicleClientEntity veh = currentVehicle();
		VehicleSpec spec = currentVehicleSpec();
		if (veh == null || spec == null || spec.indirectFire() == null) {
			return;
		}
		if (!cameraInitialized) {
			double[] pos = veh.currState().pos();
			centerWorldX = pos[0];
			centerWorldZ = pos[2];
			cameraInitialized = true;
		}
		if (!spec.id().equals(initializedSpecId)) {
			initializedSpecId = spec.id();
			IndirectFireSpec ind = spec.indirectFire();
			if (ind.mlrsMode() == MlrsFireMode.MULTI_TARGET_GMLRS) {
				fireMode = MODE_MLRS_MULTI_TARGET;
				arc = ind.allowHighAngle() ? ARC_HIGH : ARC_LOW;
			} else if (ind.mlrsMode() == MlrsFireMode.AREA_CREEPING_SALVO) {
				fireMode = MODE_MLRS_AREA;
				arc = ARC_LOW;
				salvoCount = ind.salvoPresets().isEmpty() ? 6 : ind.salvoPresets().get(Math.min(1, ind.salvoPresets().size() - 1));
			} else {
				fireMode = MODE_SPG_POINT;
				arc = ARC_LOW;
				chargeIndex = CHARGE_AUTO;
				mrsiRounds = Math.min(3, Math.max(0, ind.mrsiMaxRounds()));
			}
			clearTargets();
		}
	}

	private VehicleClientEntity currentVehicle() {
		SeatBinding seat = worldState.localSeat().orElse(null);
		return seat == null ? null : worldState.vehicle(seat.vehicleId()).orElse(null);
	}

	private VehicleSpec currentVehicleSpec() {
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

	private MapViewport currentViewport() {
		LayoutRects r = computeLayout(this.width, this.height);
		return new MapViewport(r.mapX(), r.mapY(), r.mapW(), r.mapH(), centerWorldX, centerWorldZ, zoom);
	}

	private static LayoutRects computeLayout(int screenW, int screenH) {
		int margin = screenW >= 600 ? 14 : 8;
		int gap = 6;
		int innerW = Math.max(200, screenW - margin * 2);
		int innerH = Math.max(160, screenH - margin * 2);
		int panelW = Math.clamp((int) Math.round(innerW * 0.24), 146, 224);
		int leftW = Math.max(120, innerW - panelW - gap);
		int sliceH = Math.min(ELEVATION_SLICE_HEIGHT_PX, Math.max(54, innerH / 4));
		int mapH = Math.max(80, innerH - sliceH - gap);

		int mapX = margin;
		int mapY = margin;
		int sliceX = margin;
		int sliceY = margin + mapH + gap;
		int panelX = margin + leftW + gap;
		int panelY = margin;
		return new LayoutRects(mapX, mapY, leftW, mapH, sliceX, sliceY, leftW, sliceH, panelX, panelY, panelW, innerH);
	}

	private List<double[]> collectAllTargets() {
		if (targetA == null) {
			return List.of();
		}
		List<double[]> out = new ArrayList<>(1 + extraTargets.size());
		out.add(targetA);
		out.addAll(extraTargets);
		return out;
	}

	private void addButton(
		int x, int y, int w, int h,
		String label, boolean active, boolean enabled,
		int accentOverride, Runnable onClick
	) {
		panelButtons.add(new PanelButton(x, y, w, h, label, active, enabled, accentOverride, onClick));
	}

	// ---- Formatting & Drawing Primitives ----

	private void drawTelemetryRow(GuiGraphicsExtractor gfx, int x, int y, int w, String key, String value, Theme theme) {
		gfx.text(this.font, key, x, y, theme.textMuted(), false);
		int vw = this.font.width(value);
		gfx.text(this.font, value, x + w - vw, y, theme.textBright(), false);
	}

	private void drawTargetPin(GuiGraphicsExtractor gfx, int x, int y, String label, int color) {
		gfx.horizontalLine(x - 6, x - 2, y, color);
		gfx.horizontalLine(x + 2, x + 6, y, color);
		gfx.verticalLine(x, y - 6, y - 2, color);
		gfx.verticalLine(x, y + 2, y + 6, color);
		gfx.fill(x - 1, y - 1, x + 2, y + 2, color);
		gfx.text(this.font, label, x + 7, y - 4, color, true);
	}

	private void drawBlockedMarker(GuiGraphicsExtractor gfx, int x, int y, int color) {
		drawLine(gfx, x - 4, y - 4, x + 4, y + 4, 1.5f, color);
		drawLine(gfx, x - 4, y + 4, x + 4, y - 4, 1.5f, color);
		gfx.text(this.font, "X BLOCKED", x + 6, y - 4, color, true);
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
		double dash = 6.0;
		int count = Math.min(200, (int) Math.ceil(dist / (dash * 2.0)));
		for (int i = 0; i < count; i++) {
			double t0 = (i * 2.0 * dash) / dist;
			double t1 = Math.min(1.0, ((i * 2.0 + 1.0) * dash) / dist);
			drawLine(
				gfx,
				(float) (x0 + (x1 - x0) * t0), (float) (y0 + (y1 - y0) * t0),
				(float) (x0 + (x1 - x0) * t1), (float) (y0 + (y1 - y0) * t1),
				1.2f, color
			);
		}
	}

	private static void drawDashedCircle(GuiGraphicsExtractor gfx, double cx, double cy, double r, int color) {
		int segs = Math.clamp((int) Math.round(r * 0.45), 24, 96);
		for (int i = 0; i < segs; i += 2) {
			double a0 = (2.0 * Math.PI * i) / segs;
			double a1 = (2.0 * Math.PI * (i + 1)) / segs;
			drawLine(
				gfx,
				(float) (cx + Math.cos(a0) * r), (float) (cy + Math.sin(a0) * r),
				(float) (cx + Math.cos(a1) * r), (float) (cy + Math.sin(a1) * r),
				1.0f, color
			);
		}
	}

	private static void drawRotatedEllipse(
		GuiGraphicsExtractor gfx,
		double cx, double cy,
		double rx, double ry,
		double rotRad,
		int color
	) {
		double cos = Math.cos(rotRad);
		double sin = Math.sin(rotRad);
		int segs = 36;
		double prevX = cx + rx * cos;
		double prevY = cy + rx * sin;
		for (int i = 1; i <= segs; i++) {
			double a = (2.0 * Math.PI * i) / segs;
			double lx = Math.cos(a) * rx;
			double ly = Math.sin(a) * ry;
			double nx = cx + lx * cos - ly * sin;
			double ny = cy + lx * sin + ly * cos;
			drawLine(gfx, (float) prevX, (float) prevY, (float) nx, (float) ny, 1.2f, color);
			prevX = nx;
			prevY = ny;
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

	private static void drawHeadingTick(GuiGraphicsExtractor gfx, int cx, int cy, float yawRad, double len, int color) {
		double fx = -Math.sin(yawRad);
		double fz = -Math.cos(yawRad);
		drawLine(gfx, cx, cy, (float) (cx + fx * len), (float) (cy + fz * len), 1.4f, color);
	}

	private static void drawYawRay(GuiGraphicsExtractor gfx, double cx, double cy, double yawRad, double len, int color) {
		double fx = -Math.sin(yawRad);
		double fz = -Math.cos(yawRad);
		drawLine(gfx, (float) cx, (float) cy, (float) (cx + fx * len), (float) (cy + fz * len), 1.0f, color);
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

	private static int elevationToPixelY(double yWorld, double minY, double spanY, int plotY, int plotH) {
		double norm = Math.clamp((yWorld - minY) / spanY, 0.0, 1.0);
		return plotY + plotH - (int) Math.round(norm * (plotH - 2)) - 1;
	}

	private static boolean isBarrelReady(VehicleState st, IndirectSolution sol) {
		if (sol == null || !sol.feasible()) {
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

	private static String formatDeployStatus(VehicleSpec spec, VehicleState st) {
		if (spec.deploy() == null || spec.deploy().kind() == DeployKind.NONE) {
			return "READY (NO SPADES)";
		}
		int ext = st.extFlags();
		if ((ext & Sector0Flags.EXT_FLAG_JACK_DISABLED) != 0) {
			return "JACKS DAMAGED";
		}
		if ((ext & Sector0Flags.EXT_FLAG_DEPLOYED) != 0) {
			return "DEPLOYED";
		}
		if ((ext & Sector0Flags.EXT_FLAG_DEPLOYING) != 0) {
			return String.format(Locale.ROOT, "DEPLOYING %d%%", Math.round(st.deployProgress() * 100.0f));
		}
		if ((ext & Sector0Flags.EXT_FLAG_UNDEPLOYING) != 0) {
			return String.format(Locale.ROOT, "STOWING %d%%", Math.round((1.0f - st.deployProgress()) * 100.0f));
		}
		return "MOBILE [N TO DEPLOY]";
	}

	private static String formatAmmoSummary(VehicleSpec spec, VehicleState st) {
		int total = st.bustleAmmoCount() + st.hullAmmoCount();
		ShellDef shell = activePrimaryShell(spec, st);
		String shellTag = shell != null ? shell.displayName() : "ORDNANCE";
		return total + " RDS // " + shellTag;
	}

	private static int activeChargeCount(VehicleSpec spec, VehicleState st) {
		ShellDef shell = activePrimaryShell(spec, st);
		if (shell != null && !shell.propellantCharges().isEmpty()) {
			return Math.min(7, shell.propellantCharges().size());
		}
		return 3;
	}

	private static ShellDef activePrimaryShell(VehicleSpec spec, VehicleState st) {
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
		int idx = Math.clamp(st.selectedAmmoSlot(), 0, primary.ammoIds().size() - 1);
		return spec.findShell(primary.ammoIds().get(idx)).orElse(null);
	}

	private static String unitKindLabel(int kind) {
		return switch (kind) {
			case UNIT_KIND_MBT -> "MBT";
			case UNIT_KIND_SPG -> "SPG";
			case UNIT_KIND_MLRS -> "MLRS";
			case UNIT_KIND_INFANTRY -> "INF";
			default -> "UNIT";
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

	private static int withAlpha(int argb, float scale) {
		int a = Math.clamp(Math.round(((argb >>> 24) & 0xFF) * Math.clamp(scale, 0.0f, 1.0f)), 0, 255);
		return (a << 24) | (argb & 0x00FFFFFF);
	}
}

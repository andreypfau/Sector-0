package com.sector0.client.map;

import com.mojang.blaze3d.platform.InputConstants;
import com.sector0.client.map.ArtilleryStrategicCamera.SavedTargetPlan;
import com.sector0.client.map.ArtilleryStrategicCamera.ViewMode;
import com.sector0.client.map.SatelliteTileCache.CellSample;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleSpec;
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
import com.sector0.client.protocol.Sector0Messages.TacticalMapSnapshot;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.VehicleClientEntity;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
import java.util.function.BiFunction;
import java.util.function.Consumer;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.network.chat.Component;
import net.minecraft.world.level.ClipContext;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.Vec3;

/**
 * Transparent World-of-Tanks style 3D strategic artillery overlay ({@code M} key screen) over live
 * 3D Minecraft terrain with real-time cursor aiming, MMB/WASD panning, {@code G} Strategic/Trajectory
 * camera toggle, instant LMB fire on SPGs, and a sleek compact Russian bottom tactical bar.
 *
 * <p>Strict anti-radar invariant: enemy &amp; ally badges are rendered EXCLUSIVELY from server-authoritative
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
	public static final int UNIT_KIND_RECON_UAV = 4;
	public static final int UNIT_KIND_LOITERING_UAV = 5;
	public static final int UNIT_KIND_EW_JAMMER = 6;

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
	public static final String MAP_NO_TARGET_HINT = "ЛКМ — огонь · СКМ/WASD — камера · Колесо — высота · G — траектория · Пробел — залп";

	public static final long LIVE_AIM_THROTTLE_MS = 100L;
	public static final long STATIONARY_AIM_KEEPALIVE_MS = 800L;
	public static final double LIVE_AIM_MOVE_THRESHOLD_M = 0.25;
	public static final double LIVE_BLOCK_RAYCAST_MAX_M = 600.0;
	public static final double SATELLITE_RAYMARCH_MAX_M = 1800.0;
	public static final int BOTTOM_BAR_HEIGHT_PX = 36;
	public static final int BOTTOM_BAR_MARGIN_PX = 6;

	private static final double GRAVITY_MPS2 = 9.81;
	private static final double BALLISTIC_DT_S = 0.05;
	private static final double GOLDEN_INV_PHI = 0.6180339887498949;
	private static final int GOLDEN_ITERS = 14;
	private static final int ROOT_ITERS = 16;
	private static final double ROOT_TOL_M = 0.25;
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
		int barBg,
		int buttonBg,
		int buttonHoverBg,
		int buttonActiveBg,
		int border,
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
			0xCC070D13,
			0xCC101C26,
			0xE8182E3E,
			0xEE1A3C4C,
			0x994A7C96,
			0xFF56DCF2,
			0xFF4BE365,
			0xFFF2BE38,
			0xFFE84242,
			0xFFEBF4FA,
			0xFF98B0C2,
			0xFF5E7382,
			0xFF48D8E8,
			0xFFFFE048
		);

		static final Theme RU_ASUNO = new Theme(
			"АСУНО",
			0xCC0A0F09,
			0xCC151E13,
			0xE822311E,
			0xEE35421D,
			0x997C8A58,
			0xFFF2BE38,
			0xFF6CE060,
			0xFFEE8428,
			0xFFE84242,
			0xFFF4F2E4,
			0xFFA8B092,
			0xFF6C745B,
			0xFF5CE08C,
			0xFFFFE048
		);

		static Theme forNation(NationId nation) {
			return nation == NationId.RU ? RU_ASUNO : NATO_SUO;
		}
	}

	private record PanelButton(
		String id,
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

	/**
	 * Headless interactive map &amp; strategic-camera controller driving live cursor aim, MMB/WASD pan,
	 * instant SPG LMB fire, HIMARS multi-target pin queues, Grad corridors, and fire-control packet dispatch.
	 */
	public static final class MapController {
		final ClientWorldState worldState;
		final VehicleAssetRegistry assets;
		final SatelliteTileCache tileCache;
		final Consumer<ClientMessage> packetSender;
		final ArtilleryStrategicCamera strategicCamera;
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
		double[] cursorWorldPos;
		double[] targetA;
		double[] targetB;
		final List<double[]> extraTargets = new ArrayList<>();
		long targetAPlacedNs;
		final List<Long> extraTargetPlacedNs = new ArrayList<>();
		int initializedVehicleId = Integer.MIN_VALUE;
		String initializedSpecId;

		boolean panningMmb;
		boolean panningRmb;
		double rmbStartX;
		double rmbStartY;
		boolean rmbMoved;
		boolean draggingCreepLmb;
		long lastLiveAimSentMs = Long.MIN_VALUE;
		double[] lastAimedTargetSent;

		public MapController(
			ClientWorldState worldState,
			VehicleAssetRegistry assets,
			SatelliteTileCache tileCache,
			Consumer<ClientMessage> packetSender
		) {
			this(worldState, assets, tileCache, packetSender, new ArtilleryStrategicCamera());
		}

		public MapController(
			ClientWorldState worldState,
			VehicleAssetRegistry assets,
			SatelliteTileCache tileCache,
			Consumer<ClientMessage> packetSender,
			ArtilleryStrategicCamera strategicCamera
		) {
			this.worldState = Objects.requireNonNull(worldState, "worldState");
			this.assets = Objects.requireNonNull(assets, "assets");
			this.tileCache = Objects.requireNonNull(tileCache, "tileCache");
			this.packetSender = Objects.requireNonNull(packetSender, "packetSender");
			this.strategicCamera = Objects.requireNonNull(strategicCamera, "strategicCamera");
			syncInitialVehicleState();
		}

		public ArtilleryStrategicCamera strategicCamera() {
			return strategicCamera;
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

		public double[] cursorWorldPos() {
			return cursorWorldPos != null ? cursorWorldPos.clone() : null;
		}

		public MapViewport viewportFor(int screenW, int screenH) {
			return new MapViewport(0, 0, Math.max(1, screenW), Math.max(1, screenH), centerWorldX, centerWorldZ, zoom);
		}

		public void activateStrategicCamera() {
			syncInitialVehicleState();
			VehicleClientEntity veh = currentVehicle();
			if (veh != null) {
				double[] pos = veh.currState().pos();
				centerWorldX = pos[0];
				centerWorldZ = pos[2];
				strategicCamera.activate(veh.vehicleId(), pos[0], refGroundY, pos[2]);
			} else {
				strategicCamera.activate(Integer.MIN_VALUE, centerWorldX, refGroundY, centerWorldZ);
			}
			syncStrategicOverlay();
			if (targetA != null) {
				sendCurrentAimRequest();
			}
		}

		public void deactivateStrategicCamera() {
			strategicCamera.deactivate();
		}

		public void syncStrategicOverlay() {
			long[] placedNs = collectAllTargetPlacedNs();
			strategicCamera.syncOverlayState(
				fireMode, arc, chargeIndex, mrsiRounds, salvoCount, zoneRadiusM,
				targetA, targetB, extraTargets, placedNs
			);
			VehicleClientEntity veh = currentVehicle();
			VehicleSpec spec = currentVehicleSpec();
			if (veh != null && spec != null && spec.indirectFire() != null) {
				strategicCamera.saveTargetPlan(
					veh.vehicleId(), spec.id(),
					fireMode, arc, chargeIndex, mrsiRounds, salvoCount, zoneRadiusM,
					targetA, targetB, extraTargets, placedNs
				);
			}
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
			if (veh.vehicleId() != initializedVehicleId || !spec.id().equals(initializedSpecId)) {
				initializedVehicleId = veh.vehicleId();
				initializedSpecId = spec.id();
				double[] pos = veh.currState().pos();
				CellSample startCell = tileCache.sampleCell(pos[0], pos[2]);
				refGroundY = startCell.loaded() ? startCell.baseY() : Math.floor(pos[1]);
				lastDeployedState = (veh.extFlags() & Sector0Flags.EXT_FLAG_DEPLOYED) != 0;
				SavedTargetPlan saved = strategicCamera.savedPlanFor(veh.vehicleId(), spec.id());
				if (saved != null) {
					fireMode = saved.fireMode();
					arc = saved.arc();
					chargeIndex = saved.chargeIndex();
					mrsiRounds = saved.mrsiRounds();
					salvoCount = saved.salvoCount();
					zoneRadiusM = saved.zoneRadiusM();
					cursorWorldPos = null;
					targetA = saved.targetA();
					targetB = saved.targetB();
					extraTargets.clear();
					extraTargets.addAll(saved.extraTargets());
					long[] placed = saved.targetPlacedNs();
					targetAPlacedNs = (targetA != null && placed.length > 0) ? placed[0] : 0L;
					extraTargetPlacedNs.clear();
					for (int i = 0; i < extraTargets.size(); i++) {
						extraTargetPlacedNs.add((i + 1 < placed.length) ? placed[i + 1] : targetAPlacedNs);
					}
					draggingCreepLmb = false;
					lastAimedTargetSent = null;
				} else {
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
				}
				arcCache.clear();
			}
		}

		/**
		 * Live 3D cursor aiming from GUI mouse coordinates: unprojects through Reverse-Z matrices,
		 * raycasts real blocks via {@code blockRaycaster} (falling back to {@link SatelliteTileCache}),
		 * and dispatches throttled (~10 Hz) {@link IndirectAimRequest} so the gun slews in real time.
		 */
		public boolean onLiveMouseMoved(
			double mouseX,
			double mouseY,
			long nowMs,
			BiFunction<Vec3, Vec3, double[]> blockRaycaster
		) {
			if (!strategicCamera.isActive()) {
				return false;
			}
			Vec3 rayDir = strategicCamera.unprojectCursorRay(mouseX, mouseY);
			Vec3 camPos = new Vec3(strategicCamera.camX(), strategicCamera.camY(), strategicCamera.camZ());
			double[] picked = blockRaycaster != null ? blockRaycaster.apply(camPos, rayDir) : null;
			if (picked == null) {
				picked = ArtilleryStrategicCamera.intersectHorizontalPlane(
					camPos.x, camPos.y, camPos.z,
					rayDir.x, rayDir.y, rayDir.z,
					strategicCamera.focusY(), LIVE_BLOCK_RAYCAST_MAX_M
				);
			}
			return onLiveCursorAim(picked, nowMs);
		}

		public boolean onLiveCursorAim(double[] picked, long nowMs) {
			if (picked == null || picked.length != 3) {
				return false;
			}
			VehicleClientEntity ownVeh = currentVehicle();
			VehicleSpec spec = currentVehicleSpec();
			if (ownVeh == null || spec == null || spec.indirectFire() == null) {
				return false;
			}
			double[] clean = sanitizeVec3(picked);
			this.cursorWorldPos = clean;
			if ((fireMode == MODE_MLRS_MULTI_TARGET || fireMode == MODE_MLRS_CREEPING_LINE) && targetA != null) {
				// Hovering after pin A is placed must NOT inflate bloom or disturb convergence onto A.
				strategicCamera.updateCursorPositionOnly(clean);
			} else {
				strategicCamera.updateLiveCursorTarget(clean, nowMs);
			}

			boolean sent = false;
			if (fireMode == MODE_SPG_POINT || fireMode == MODE_SPG_MRSI || fireMode == MODE_MLRS_AREA) {
				this.targetA = clean;
				this.targetB = null;
				if (shouldEmitThrottledAim(nowMs, clean)) {
					lastLiveAimSentMs = nowMs;
					sendCurrentAimRequest();
					sent = true;
				}
			} else if (fireMode == MODE_MLRS_MULTI_TARGET) {
				// Before first pin is dropped, slew/preview live under cursor; once pinned, keep server live window alive.
				if (targetA == null) {
					if (shouldEmitThrottledAim(nowMs, clean)) {
						lastLiveAimSentMs = nowMs;
						packetSender.accept(buildAimRequest(
							ownVeh.vehicleId(), spec, fireMode, arc, chargeIndex, mrsiRounds,
							salvoCount, zoneRadiusM, clean, Optional.empty(), List.of()
						));
						lastAimedTargetSent = clean;
						sent = true;
					}
				} else {
					sent = tickPinnedAimKeepalive(nowMs);
				}
			} else if (fireMode == MODE_MLRS_CREEPING_LINE) {
				if (targetA == null) {
					if (shouldEmitThrottledAim(nowMs, clean)) {
						lastLiveAimSentMs = nowMs;
						packetSender.accept(buildAimRequest(
							ownVeh.vehicleId(), spec, fireMode, arc, chargeIndex, mrsiRounds,
							salvoCount, zoneRadiusM, clean, Optional.empty(), List.of()
						));
						lastAimedTargetSent = clean;
						sent = true;
					}
				} else if (draggingCreepLmb) {
					this.targetB = clean;
					if (shouldEmitThrottledAim(nowMs, clean)) {
						lastLiveAimSentMs = nowMs;
						sendCurrentAimRequest();
						sent = true;
					}
				} else {
					sent = tickPinnedAimKeepalive(nowMs);
				}
			}
			syncStrategicOverlay();
			return sent;
		}

		/**
		 * Keeps the server's 1.5 s live indirect-aim window refreshed while targets are pinned
		 * in Line A-B or HIMARS multi-target mode so the launcher finishes slewing and converges to 100%.
		 */
		boolean tickPinnedAimKeepalive(long nowMs) {
			if (targetA == null
				|| (fireMode != MODE_MLRS_CREEPING_LINE && fireMode != MODE_MLRS_MULTI_TARGET)) {
				return false;
			}
			boolean due = lastLiveAimSentMs == Long.MIN_VALUE
				|| nowMs < lastLiveAimSentMs
				|| (nowMs - lastLiveAimSentMs) >= STATIONARY_AIM_KEEPALIVE_MS;
			if (!due) {
				return false;
			}
			lastLiveAimSentMs = nowMs;
			sendCurrentAimRequest();
			return true;
		}

		private boolean shouldEmitThrottledAim(long nowMs, double[] candidate) {
			if (lastLiveAimSentMs == Long.MIN_VALUE || nowMs < lastLiveAimSentMs) {
				return true;
			}
			long elapsed = nowMs - lastLiveAimSentMs;
			boolean moved = lastAimedTargetSent == null
				|| candidate == null
				|| Math.hypot(candidate[0] - lastAimedTargetSent[0], candidate[2] - lastAimedTargetSent[2]) >= LIVE_AIM_MOVE_THRESHOLD_M
				|| Math.abs(candidate[1] - lastAimedTargetSent[1]) >= LIVE_AIM_MOVE_THRESHOLD_M;
			return elapsed >= (moved ? LIVE_AIM_THROTTLE_MS : STATIONARY_AIM_KEEPALIVE_MS);
		}

		public boolean onMapMouseClicked(int button, double mx, double my, MapViewport vp) {
			return onWorldMouseClicked(button, mx, my, null, vp);
		}

		public boolean onWorldMouseClicked(
			int button,
			double mx,
			double my,
			double[] prePickedWorld,
			MapViewport vp
		) {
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
				VehicleClientEntity ownVeh = currentVehicle();
				VehicleSpec spec = currentVehicleSpec();
				if (ownVeh == null || spec == null || spec.indirectFire() == null) {
					return true;
				}
				double[] picked = prePickedWorld != null
					? sanitizeVec3(prePickedWorld)
					: (strategicCamera.isActive() && cursorWorldPos != null
						? cursorWorldPos.clone()
						: pickWorld3D(mx, my, vp));
				handleMapLeftClick(ownVeh, spec, picked);
				syncStrategicOverlay();
				return true;
			}
			return false;
		}

		public boolean onMapMouseDragged(int button, double mx, double my, double dragX, double dragY, MapViewport vp) {
			return onWorldMouseDragged(button, mx, my, dragX, dragY, null, vp);
		}

		public boolean onWorldMouseDragged(
			int button,
			double mx,
			double my,
			double dragX,
			double dragY,
			double[] prePickedWorld,
			MapViewport vp
		) {
			if (panningMmb && button == 2) {
				if (strategicCamera.isActive()) {
					strategicCamera.panByScreenDelta(dragX, dragY, vp.height());
					centerWorldX = strategicCamera.focusX();
					centerWorldZ = strategicCamera.focusZ();
				} else {
					panByScreenDelta(dragX, dragY, vp);
				}
				return true;
			}
			if (panningRmb && button == 1) {
				if (strategicCamera.isActive()) {
					if (strategicCamera.viewMode() == ViewMode.STRATEGIC) {
						strategicCamera.rotateStrategicYaw(dragX * 0.28);
					}
				} else {
					panByScreenDelta(dragX, dragY, vp);
				}
				if (Math.hypot(mx - rmbStartX, my - rmbStartY) >= 4.0) {
					rmbMoved = true;
				}
				return true;
			}
			if (draggingCreepLmb && button == 0 && fireMode == MODE_MLRS_CREEPING_LINE && targetA != null) {
				if (vp.contains(mx, my)) {
					targetB = prePickedWorld != null ? sanitizeVec3(prePickedWorld) : pickWorld3D(mx, my, vp);
					long now = System.currentTimeMillis();
					if (shouldEmitThrottledAim(now, targetB)) {
						lastLiveAimSentMs = now;
						sendCurrentAimRequest();
					}
					syncStrategicOverlay();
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
					syncStrategicOverlay();
				}
				return true;
			}
			if (button == 0 && draggingCreepLmb) {
				draggingCreepLmb = false;
				if (targetA != null) {
					sendCurrentAimRequest();
				}
				syncStrategicOverlay();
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
				syncStrategicOverlay();
				return true;
			}
			if (strategicCamera.isActive()) {
				strategicCamera.adjustAltitude(scrollY);
				return true;
			}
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

			if (key == InputConstants.KEY_G) {
				double[] pos = ownVeh.currState().pos();
				strategicCamera.toggleViewMode(pos[0], pos[2]);
				return true;
			}
			if (key == InputConstants.KEY_SPACE) {
				boolean fccDisabled = (ownVeh.extFlags() & Sector0Flags.EXT_FLAG_FCC_DISABLED) != 0;
				if (targetA == null && cursorWorldPos != null) {
					targetA = cursorWorldPos.clone();
					targetAPlacedNs = System.nanoTime();
					sendCurrentAimRequest();
				}
				IndirectSolution sol = activeSolution(ownVeh.vehicleId());
				if (canExecuteSolution(fccDisabled, targetA != null, sol)) {
					sendExecuteOrder(ownVeh.vehicleId());
				}
				syncStrategicOverlay();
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
					syncStrategicOverlay();
				}
				return true;
			}
			if (key == InputConstants.KEY_Q || key == InputConstants.KEY_E) {
				int step = key == InputConstants.KEY_E ? 1 : -1;
				if (shouldShowSalvoControl(spec)) {
					cycleSalvoPreset(indirect, step);
					sendCurrentAimRequest();
					syncStrategicOverlay();
				} else if (shouldShowChargeControl(spec, activePrimaryShell(spec, ownVeh.currState()))) {
					cycleCharge(spec, ownVeh, step);
					sendCurrentAimRequest();
					syncStrategicOverlay();
				}
				return true;
			}
			if (key == InputConstants.KEY_TAB) {
				cycleModeOrArc(indirect);
				sendCurrentAimRequest();
				syncStrategicOverlay();
				return true;
			}
			if (key == InputConstants.KEY_DELETE || key == InputConstants.KEY_C) {
				clearTargets();
				syncStrategicOverlay();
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
					syncStrategicOverlay();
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

		double[] pickWorld3D(double mx, double my, MapViewport vp) {
			double[] ground = screenToWorld3D(mx, my, refGroundY, vp);
			double wx = ground[0];
			double wzBase = ground[2];
			int step = Math.max(1, tileCache.activeStepBlocks());
			double cellHalf = Math.max(1.5, step * vp.pixelsPerMeter() * TILT_Y_SCALE * 0.5);

			boolean found = false;
			double bestY = SatelliteTileCache.DEFAULT_UNLOADED_Y;
			double bestZ = wzBase;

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

		void handleMapLeftClick(VehicleClientEntity ownVeh, VehicleSpec spec, double[] picked) {
			IndirectFireSpec indirect = spec.indirectFire();
			if (fireMode == MODE_MLRS_CREEPING_LINE) {
				if (targetA == null || targetB != null) {
					targetA = picked;
					targetB = null;
					draggingCreepLmb = true;
				} else {
					targetB = picked;
				}
				sendCurrentAimRequest();
			} else if (fireMode == MODE_MLRS_MULTI_TARGET) {
				long nowNs = System.nanoTime();
				int maxTargets = Math.max(1, indirect.maxTargets());
				if (targetA == null) {
					targetA = picked;
					targetAPlacedNs = nowNs;
				} else if (1 + extraTargets.size() < maxTargets) {
					extraTargets.add(picked);
					extraTargetPlacedNs.add(nowNs);
				} else if (!extraTargets.isEmpty()) {
					extraTargets.set(extraTargets.size() - 1, picked);
					extraTargetPlacedNs.set(extraTargetPlacedNs.size() - 1, nowNs);
				} else {
					targetA = picked;
					targetAPlacedNs = nowNs;
				}
				sendCurrentAimRequest();
			} else {
				// World-of-Tanks instant fire on SPGs (pzh_2000, msta_s_2s19m2) and Grad AREA!
				cursorWorldPos = picked;
				targetA = picked;
				targetB = null;
				boolean aimShifted = lastAimedTargetSent == null
					|| Math.hypot(picked[0] - lastAimedTargetSent[0], picked[2] - lastAimedTargetSent[2]) > 0.75;
				if (aimShifted) {
					sendCurrentAimRequest();
				}
				int ext = ownVeh.extFlags();
				boolean fccDisabled = (ext & Sector0Flags.EXT_FLAG_FCC_DISABLED) != 0;
				boolean activeSalvo = (ext & (Sector0Flags.EXT_FLAG_MRSI_ACTIVE | Sector0Flags.EXT_FLAG_SALVO_ACTIVE)) != 0;
				IndirectSolution sol = activeSolution(ownVeh.vehicleId());
				if (!activeSalvo && canExecuteSolution(fccDisabled, true, sol)) {
					sendExecuteOrder(ownVeh.vehicleId());
				}
			}
		}

		void removeMultiTargetNear(double screenX, double screenY, MapViewport vp) {
			List<double[]> all = collectAllTargets();
			int hitIdx = -1;
			double bestDist = 24.0;
			for (int i = 0; i < all.size(); i++) {
				double[] pt = all.get(i);
				double sx;
				double sy;
				if (strategicCamera.isActive() && strategicCamera.hasValidMatrices()) {
					float[] proj = strategicCamera.projectWorldToGui(pt[0], pt[1], pt[2]);
					if (proj == null) {
						continue;
					}
					sx = proj[0];
					sy = proj[1];
				} else {
					double[] sc = worldToScreen3D(pt[0], pt[1], pt[2], refGroundY, vp);
					sx = sc[0];
					sy = sc[1];
				}
				double d = Math.hypot(sx - screenX, sy - screenY);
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
					targetAPlacedNs = 0L;
				} else {
					targetA = extraTargets.removeFirst();
					targetAPlacedNs = extraTargetPlacedNs.isEmpty() ? System.nanoTime() : extraTargetPlacedNs.removeFirst();
				}
			} else {
				extraTargets.remove(hitIdx - 1);
				if (hitIdx - 1 < extraTargetPlacedNs.size()) {
					extraTargetPlacedNs.remove(hitIdx - 1);
				}
			}
			if (targetA != null) {
				sendCurrentAimRequest();
			}
		}

		void popLastTarget() {
			if (!extraTargets.isEmpty()) {
				extraTargets.removeLast();
				if (!extraTargetPlacedNs.isEmpty()) {
					extraTargetPlacedNs.removeLast();
				}
			} else {
				targetA = null;
				targetAPlacedNs = 0L;
			}
			if (targetA != null) {
				sendCurrentAimRequest();
			}
			syncStrategicOverlay();
		}

		void clearTargets() {
			cursorWorldPos = null;
			targetA = null;
			targetB = null;
			extraTargets.clear();
			targetAPlacedNs = 0L;
			extraTargetPlacedNs.clear();
			draggingCreepLmb = false;
			lastAimedTargetSent = null;
			VehicleClientEntity veh = currentVehicle();
			VehicleSpec spec = currentVehicleSpec();
			if (veh != null && spec != null && spec.indirectFire() != null) {
				strategicCamera.saveTargetPlan(
					veh.vehicleId(), spec.id(),
					fireMode, arc, chargeIndex, mrsiRounds, salvoCount, zoneRadiusM,
					null, null, List.of(), new long[0]
				);
			} else {
				strategicCamera.clearSavedPlan();
			}
		}

		IndirectSolution activeSolution(int vehicleId) {
			if (targetA == null && cursorWorldPos == null) {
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
			lastAimedTargetSent = targetA.clone();
			packetSender.accept(buildAimRequest(
				ownVeh.vehicleId(), spec, fireMode, arc, chargeIndex, mrsiRounds,
				salvoCount, zoneRadiusM, targetA, Optional.ofNullable(targetB), extraTargets
			));
		}

		void sendExecuteOrder(int vehicleId) {
			packetSender.accept(new IndirectFireOrder(vehicleId, ORDER_EXECUTE));
			targetA = null;
			targetB = null;
			extraTargets.clear();
			targetAPlacedNs = 0L;
			extraTargetPlacedNs.clear();
			draggingCreepLmb = false;
			lastAimedTargetSent = null;
			syncStrategicOverlay();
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
				targetB = null;
				draggingCreepLmb = false;
				if (fireMode == MODE_MLRS_CREEPING_LINE) {
					// Discard stale AREA hover point so player cleanly picks Line A -> B.
					targetA = null;
					lastAimedTargetSent = null;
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

		long[] collectAllTargetPlacedNs() {
			if (targetA == null) {
				return new long[0];
			}
			long[] out = new long[1 + extraTargets.size()];
			out[0] = targetAPlacedNs;
			for (int i = 0; i < extraTargets.size(); i++) {
				out[i + 1] = i < extraTargetPlacedNs.size() ? extraTargetPlacedNs.get(i) : targetAPlacedNs;
			}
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
	private int barX0, barY0, barX1, barY1;
	private double lastMouseX = Double.NaN;
	private double lastMouseY = Double.NaN;

	public ArtilleryMapScreen(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		SatelliteTileCache tileCache,
		Consumer<ClientMessage> packetSender
	) {
		super(Component.literal("Стратегический прицел артиллерии"));
		this.map = new MapController(worldState, assets, tileCache, packetSender, ArtilleryStrategicCamera.shared());
		this.map.activateStrategicCamera();
	}

	/**
	 * Returns {@code true} when the local player is seated in a vehicle whose {@link VehicleSpec}
	 * enables the tactical artillery strategic camera ({@code supportsArtilleryMap}).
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
		if (vehicle == null || vehicle.isKnockedOut()) {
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
	 * Pure-Java list of bottom tactical bar control IDs shown for {@code spec} and {@code shell}.
	 * Guarantees unsupported MRSI / salvo / charge / arc / deploy buttons are strictly hidden.
	 */
	public static List<String> buildBottomBarControlIds(VehicleSpec spec, ShellDef shell) {
		if (spec == null || spec.indirectFire() == null) {
			return List.of();
		}
		IndirectFireSpec indirect = spec.indirectFire();
		List<String> ids = new ArrayList<>(8);
		ids.add("view");
		if (shouldShowMrsiControl(spec)) {
			ids.add("mrsi");
		}
		if (shouldShowArcControl(spec)) {
			ids.add("arc");
		}
		if (shouldShowChargeControl(spec, shell)) {
			ids.add("charge");
		}
		if (indirect.mlrsMode() == MlrsFireMode.AREA_CREEPING_SALVO) {
			ids.add("grad_mode");
			if (shouldShowSalvoControl(spec)) {
				ids.add("salvo");
			}
		} else if (indirect.mlrsMode() == MlrsFireMode.MULTI_TARGET_GMLRS) {
			ids.add("himars_pop");
		}
		if (spec.deploy() != null && spec.deploy().kind() != DeployKind.NONE) {
			ids.add("deploy");
		}
		ids.add("fire");
		ids.add("clear");
		return List.copyOf(ids);
	}

	/**
	 * Formats the tiny World-of-Tanks cursor reticle telemetry tag right beside the live 3D cursor.
	 */
	public static String formatCursorTelemetry(
		double distM,
		VehicleState st,
		IndirectSolution sol,
		int convergencePct,
		boolean fccDisabled,
		boolean needsDeploy
	) {
		String base = String.format(Locale.ROOT, "%.0f м", Math.max(0.0, distM));
		if (fccDisabled) {
			return base + " · СУО ОТКЛЮЧЕНА";
		}
		if (sol != null && sol.obstacleHit().isPresent()) {
			return base + " · ПЕРЕКРЫТО";
		}
		if (sol != null && !sol.feasible()) {
			return base + " · " + formatRejectReason(sol.rejectReason());
		}
		if (sol != null && sol.feasible()) {
			String tof = String.format(Locale.ROOT, " · %.1f с", sol.flightTimeS());
			if (st != null && st.reloadProgress() < 0.99f) {
				return base + tof + " · ПЕРЕЗАР. " + Math.clamp(Math.round(st.reloadProgress() * 100.0f), 0, 99) + "%";
			}
			if (isBarrelReady(st, sol) && convergencePct >= 95) {
				return base + tof + " · ГОТОВ";
			}
			return base + tof + " · СВЕДЕНИЕ " + Math.clamp(convergencePct, 0, 99) + "%";
		}
		return needsDeploy ? (base + " · НУЖНЫ ОПОРЫ") : (base + " · РАСЧЁТ...");
	}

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

	public static double[] worldToScreen(double worldX, double worldZ, MapViewport viewport) {
		return worldToScreen3D(worldX, 0.0, worldZ, 0.0, viewport);
	}

	public static double[] screenToWorld(double screenX, double screenY, MapViewport viewport) {
		double[] w = screenToWorld3D(screenX, screenY, 0.0, viewport);
		return new double[] {w[0], w[2]};
	}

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

	public static boolean canExecuteSolution(boolean fccDisabled, boolean hasTarget, IndirectSolution sol) {
		return !fccDisabled
			&& hasTarget
			&& (sol == null
				|| sol.feasible()
				|| sol.rejectReason() == REJECT_NOT_DEPLOYED
				|| (sol.rejectReason() == REJECT_OBSTACLE_BLOCKED && Float.isFinite(sol.flightTimeS()) && sol.flightTimeS() > 0.0f));
	}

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
		RocketMotorDef motor = scaledRocketMotor(shell, v0);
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

		List<ChargeSpeed> cands = collectChargeCandidates(shell, requestedChargeIndex);
		if (motor != null && effectiveArc == ARC_LOW && requestedChargeIndex == CHARGE_AUTO && !cands.isEmpty()) {
			cands = List.of(cands.getLast());
		}
		for (ChargeSpeed cand : cands) {
			RocketMotorDef scaledMotor = scaledRocketMotor(shell, cand.v0());
			double[] solvedPitch = solvePitchForCharge(
				cand.v0(), drag, scaledMotor, minPitch, maxPitch, orig[1], targ[1], targetRange, effectiveArc, maxTime
			);
			if (solvedPitch != null) {
				return sampleBallisticArc3D(
					orig, targ, worldYaw, (float) solvedPitch[0], shell, cand.index(), (float) solvedPitch[1], maxSamples
				);
			}
		}

		return buildFallbackParabolicArc(orig, targ, effectiveArc, maxSamples);
	}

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
		// Pure NO-OP: crystal-clear live 3D Minecraft world with zero dark backdrop or blur!
	}

	@Override
	public void tick() {
		if (!canOpen(map.worldState, map.assets)) {
			map.strategicCamera.clearSavedPlan();
			map.deactivateStrategicCamera();
			onClose();
			return;
		}
		if (!map.strategicCamera.isActive()) {
			map.activateStrategicCamera();
		}
		map.syncInitialVehicleState();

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

		// Smooth WASD panning along live 3D camera axes.
		double fwd = (InputConstants.isKeyDown(InputConstants.KEY_W) ? 1.0 : 0.0)
			- (InputConstants.isKeyDown(InputConstants.KEY_S) ? 1.0 : 0.0);
		double right = (InputConstants.isKeyDown(InputConstants.KEY_D) ? 1.0 : 0.0)
			- (InputConstants.isKeyDown(InputConstants.KEY_A) ? 1.0 : 0.0);
		if (fwd != 0.0 || right != 0.0) {
			map.strategicCamera.panByKeyboard(fwd, right, 0.05);
			map.centerWorldX = map.strategicCamera.focusX();
			map.centerWorldZ = map.strategicCamera.focusZ();
		}

		// Keep camera focus ground Y tracking real loaded terrain beneath focus XZ.
		double focusGroundY = ArtilleryWorldOverlayRenderer.sampleWorldSurfaceY(
			this.minecraft != null ? this.minecraft.level : null,
			map.tileCache,
			map.strategicCamera.focusX(),
			map.strategicCamera.focusZ(),
			map.refGroundY
		) - 0.08;
		map.strategicCamera.setFocusGroundY(focusGroundY);

		// Refresh live cursor aim if camera moved under a stationary mouse cursor.
		long nowMs = System.currentTimeMillis();
		if (Double.isFinite(lastMouseX) && Double.isFinite(lastMouseY) && !isOverBottomBar(lastMouseX, lastMouseY)) {
			map.onLiveMouseMoved(lastMouseX, lastMouseY, nowMs, this::raycastMinecraftBlocks);
		}
		// Keep pinned Line A-B / HIMARS aim alive even while mouse rests on bottom bar or stays still.
		map.tickPinnedAimKeepalive(nowMs);
		map.strategicCamera.syncStrategicViewCenter();
		map.syncStrategicOverlay();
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
		IndirectSolution sol = map.activeSolution(ownVeh.vehicleId());

		// 1. 2D badges projected cleanly over real 3D world objects (strict anti-radar TacticalMapSnapshot!).
		renderProjectedTacticalBadges(gfx, ownVeh, spec, sol, theme);

		// 2. Slim top telemetry pill + compact UAV/EW icon legend + high-contrast red rejection banner only when rejected.
		renderTopTelemetryStrip(gfx, ownVeh, spec, sol, theme);

		// 3. Compact Russian horizontal bottom tactical bar (~36 px tall, >92% pure unobstructed 3D world!).
		renderBottomTacticalBar(gfx, ownVeh, spec, sol, theme);

		// 4. Tiny translucent cursor reticle telemetry tag right beside the mouse cursor.
		renderLiveCursorReticle(gfx, ownVeh, spec, sol, theme);
	}

	@Override
	public void mouseMoved(double mouseX, double mouseY) {
		this.lastMouseX = mouseX;
		this.lastMouseY = mouseY;
		if (!isOverBottomBar(mouseX, mouseY)) {
			map.onLiveMouseMoved(mouseX, mouseY, System.currentTimeMillis(), this::raycastMinecraftBlocks);
		}
	}

	@Override
	public boolean mouseClicked(MouseButtonEvent event, boolean isDoubleClick) {
		double mx = event.x();
		double my = event.y();
		this.lastMouseX = mx;
		this.lastMouseY = my;
		if (event.isLeftMouse()) {
			for (PanelButton btn : panelButtons) {
				if (btn.enabled() && btn.contains(mx, my)) {
					btn.onClick().run();
					return true;
				}
			}
			if (isOverBottomBar(mx, my)) {
				return true;
			}
		}
		int btn = resolveButton(event);
		double[] picked = (btn == 0) ? pickLiveWorldUnder(mx, my) : null;
		if (map.onWorldMouseClicked(btn, mx, my, picked, map.viewportFor(this.width, this.height))) {
			return true;
		}
		return super.mouseClicked(event, isDoubleClick);
	}

	@Override
	public boolean mouseDragged(MouseButtonEvent event, double dragX, double dragY) {
		double mx = event.x();
		double my = event.y();
		this.lastMouseX = mx;
		this.lastMouseY = my;
		int btn = resolveButton(event);
		double[] picked = (btn == 0 && map.draggingCreepLmb) ? pickLiveWorldUnder(mx, my) : null;
		if (map.onWorldMouseDragged(btn, mx, my, dragX, dragY, picked, map.viewportFor(this.width, this.height))) {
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
		map.deactivateStrategicCamera();
		if (this.minecraft != null) {
			this.minecraft.gui.setScreen(null);
		}
	}

	@Override
	public void removed() {
		map.deactivateStrategicCamera();
		super.removed();
	}

	private double[] raycastMinecraftBlocks(Vec3 camPos, Vec3 rayDir) {
		if (this.minecraft == null || this.minecraft.level == null || this.minecraft.player == null) {
			return null;
		}
		Vec3 end = camPos.add(rayDir.scale(LIVE_BLOCK_RAYCAST_MAX_M));
		BlockHitResult hit = this.minecraft.level.clip(
			new ClipContext(camPos, end, ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, this.minecraft.player)
		);
		if (hit.getType() != HitResult.Type.MISS) {
			Vec3 loc = hit.getLocation();
			return new double[] {loc.x, loc.y, loc.z};
		}
		return null;
	}

	private double[] pickLiveWorldUnder(double mouseX, double mouseY) {
		Vec3 rayDir = map.strategicCamera.unprojectCursorRay(mouseX, mouseY);
		Vec3 camPos = new Vec3(map.strategicCamera.camX(), map.strategicCamera.camY(), map.strategicCamera.camZ());
		double[] hit = raycastMinecraftBlocks(camPos, rayDir);
		if (hit != null) {
			return hit;
		}
		return ArtilleryStrategicCamera.intersectHorizontalPlane(
			camPos.x, camPos.y, camPos.z,
			rayDir.x, rayDir.y, rayDir.z,
			map.strategicCamera.focusY(), LIVE_BLOCK_RAYCAST_MAX_M
		);
	}

	private boolean isOverBottomBar(double mx, double my) {
		return barX1 > barX0 && mx >= barX0 && mx <= barX1 && my >= barY0 && my <= barY1;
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

	// ---- Minimal World-of-Tanks 2D HUD Over Live 3D World ----

	private void renderProjectedTacticalBadges(
		GuiGraphicsExtractor gfx,
		VehicleClientEntity ownVeh,
		VehicleSpec spec,
		IndirectSolution sol,
		Theme theme
	) {
		ArtilleryStrategicCamera cam = map.strategicCamera;
		if (!cam.hasValidMatrices()) {
			return;
		}
		TacticalMapSnapshot snap = map.worldState.latestTacticalMapSnapshot().orElse(null);
		int myTeam = ownVeh.teamId();
		int myId = ownVeh.vehicleId();

		if (snap != null) {
			for (MapBlip blip : snap.blips()) {
				if (blip.id() == myId) {
					continue;
				}
				boolean friendly = blip.team() == myTeam;
				if (!friendly && blip.remainingS() <= 0.0f) {
					continue;
				}
				double wy = Double.isFinite(blip.pos()[1])
					? blip.pos()[1] + 3.4
					: map.sampleTerrainY(blip.pos()[0], blip.pos()[2], map.refGroundY) + 3.4;
				float[] sc = cam.projectWorldToGui(blip.pos()[0], wy, blip.pos()[2]);
				if (sc == null || sc[0] < 4 || sc[0] > this.width - 4 || sc[1] < 20 || sc[1] > this.height - 46) {
					continue;
				}
				int bx = Math.round(sc[0]);
				int by = Math.round(sc[1]);
				String tag = friendly
					? unitKindLabel(blip.unitKind())
					: String.format(Locale.ROOT, "%s %.1fс", unitKindLabel(blip.unitKind()), blip.remainingS());
				int col = !friendly
					? theme.danger()
					: (blip.unitKind() == UNIT_KIND_EW_JAMMER ? 0xFF7CAEFF : theme.allyBlip());
				drawTacticalBlipIcon(gfx, bx, by, blip.unitKind(), col);
				gfx.text(this.font, tag, bx + 6, by - 4, col, true);
			}

			for (LaserSpotBlip laser : snap.laserSpots()) {
				if (laser.remainingS() <= 0.0f) {
					continue;
				}
				float[] sc = cam.projectWorldToGui(laser.pos()[0], laser.pos()[1] + 2.5, laser.pos()[2]);
				if (sc == null || sc[0] < 4 || sc[0] > this.width - 4 || sc[1] < 20 || sc[1] > this.height - 46) {
					continue;
				}
				int lx = Math.round(sc[0]);
				int ly = Math.round(sc[1]);
				gfx.text(
					this.font,
					String.format(Locale.ROOT, "ЛАЗЕР %.0fс", laser.remainingS()),
					lx + 6, ly - 4, theme.laserColor(), true
				);
			}
		}

		// Target pin labels (HIMARS #1 100%, #2 64%, Grad A/B)
		if (map.fireMode == MODE_MLRS_MULTI_TARGET) {
			List<double[]> all = map.collectAllTargets();
			long[] placedArr = map.collectAllTargetPlacedNs();
			float settleS = spec.indirectFire() != null && spec.indirectFire().aimSettleTimeS() > 0.25f
				? spec.indirectFire().aimSettleTimeS()
				: 2.0f;
			long nowNs = System.nanoTime();
			for (int i = 0; i < all.size(); i++) {
				double[] pt = all.get(i);
				float[] sc = cam.projectWorldToGui(pt[0], pt[1] + 9.5, pt[2]);
				if (sc != null) {
					long placed = i < placedArr.length ? placedArr[i] : 0L;
					long elapsedNs = placed > 0L ? Math.max(0L, nowNs - placed) : Long.MAX_VALUE / 2;
					float pinBloom = ArtilleryStrategicCamera.himarsPinBloom(elapsedNs, settleS);
					int pct = ArtilleryStrategicCamera.himarsPinConvergencePercent(pinBloom);
					int col = pct >= 98 ? theme.ready() : theme.warn();
					gfx.centeredText(this.font, "#" + (i + 1) + " " + pct + "%", Math.round(sc[0]), Math.round(sc[1]) - 5, col);
				}
			}
		} else if (map.fireMode == MODE_MLRS_CREEPING_LINE) {
			if (map.targetA != null) {
				float[] scA = cam.projectWorldToGui(map.targetA[0], map.targetA[1] + 9.5, map.targetA[2]);
				if (scA != null) {
					int pct = cam.convergencePercent(ownVeh.currState(), sol);
					int col = pct >= 98 ? theme.ready() : theme.accent();
					gfx.centeredText(this.font, "А " + pct + "%", Math.round(scA[0]), Math.round(scA[1]) - 5, col);
				}
			}
			if (map.targetB != null) {
				float[] scB = cam.projectWorldToGui(map.targetB[0], map.targetB[1] + 9.5, map.targetB[2]);
				if (scB != null) {
					gfx.centeredText(this.font, "Б", Math.round(scB[0]), Math.round(scB[1]) - 5, theme.warn());
				}
			}
		}

		// Obstacle blocked 3D tag directly at obstacleHit
		if (sol != null && sol.obstacleHit().isPresent()) {
			double[] hit = sol.obstacleHit().get();
			float[] sc = cam.projectWorldToGui(hit[0], hit[1] + 2.0, hit[2]);
			if (sc != null && sc[0] >= 8 && sc[0] <= this.width - 60 && sc[1] >= 22 && sc[1] <= this.height - 48) {
				int hx = Math.round(sc[0]);
				int hy = Math.round(sc[1]);
				String label = "\u2715 ПЕРЕКРЫТО";
				int lw = this.font.width(label) + 8;
				gfx.fill(hx + 6, hy - 6, hx + 6 + lw, hy + 6, 0xD84A0C0C);
				gfx.outline(hx + 6, hy - 6, lw, 12, theme.danger());
				gfx.text(this.font, label, hx + 10, hy - 4, 0xFFFFC0C0, false);
			}
		}
	}

	private void renderTopTelemetryStrip(
		GuiGraphicsExtractor gfx,
		VehicleClientEntity ownVeh,
		VehicleSpec spec,
		IndirectSolution sol,
		Theme theme
	) {
		VehicleState st = ownVeh.currState();
		int ext = st.extFlags();
		boolean fccDisabled = (ext & Sector0Flags.EXT_FLAG_FCC_DISABLED) != 0;
		String viewTag = map.strategicCamera.viewMode() == ViewMode.TRAJECTORY ? "ТРАЕКТОРИЯ" : "СТРАТЕГ.";
		String topText = spec.displayName().toUpperCase(Locale.ROOT)
			+ " · " + formatAmmoSummary(spec, st)
			+ " · [G] " + viewTag
			+ String.format(Locale.ROOT, " · H %.0fм", map.strategicCamera.altitudeM());
		if (sol != null && (sol.feasible() || sol.obstacleHit().isPresent())) {
			topText += String.format(
				Locale.ROOT, " · АЗ %03.0f\u00B0 · УГ %+.0f\u00B0",
				yawToCompassDegrees(sol.targetYawRad()), Math.toDegrees(sol.targetPitchRad())
			);
		}
		int tw = Math.min(this.width - 16, this.font.width(topText) + 14);
		int tx = (this.width - tw) / 2;
		int ty = 6;
		gfx.fill(tx, ty, tx + tw, ty + 14, theme.barBg());
		gfx.outline(tx, ty, tw, 14, theme.border());
		gfx.centeredText(this.font, trimToWidth(topText, tw - 8), this.width / 2, ty + 3, theme.textBright());
		renderCompactUnitLegend(gfx, tx, tw, ty, theme);

		// Compact red warning strip when rejected or carrying an advisory mid-flight obstacle hit.
		boolean obstacleWarn = sol != null && sol.obstacleHit().isPresent();
		boolean showWarnBanner = fccDisabled
			|| obstacleWarn
			|| (sol != null && !sol.feasible() && sol.rejectReason() != REJECT_NOT_DEPLOYED);
		if (showWarnBanner) {
			int code = fccDisabled ? REJECT_FCC_DISABLED : (obstacleWarn ? REJECT_OBSTACLE_BLOCKED : sol.rejectReason());
			String hint = formatRejectHint(code);
			String warn = formatRejectReason(code) + (hint.isEmpty() ? "" : " — " + hint);
			int ww = Math.min(this.width - 16, this.font.width(warn) + 14);
			int wx = (this.width - ww) / 2;
			int wy = ty + 17;
			gfx.fill(wx, wy, wx + ww, wy + 13, 0xDF4A0C0C);
			gfx.outline(wx, wy, ww, 13, theme.danger());
			gfx.centeredText(this.font, trimToWidth(warn, ww - 8), this.width / 2, wy + 3, 0xFFFFB8B8);
		}

		// Compact non-blocking loading pill while server chunks stream in around focus.
		if (this.minecraft != null && !ArtilleryStrategicCamera.shared().isCenterAreaLoaded(this.minecraft.level)) {
			String loadText = "Загрузка сектора...";
			int lw = this.font.width(loadText) + 14;
			int lx = (this.width - lw) / 2;
			int ly = showWarnBanner ? (ty + 33) : (ty + 17);
			gfx.fill(lx, ly, lx + lw, ly + 13, theme.barBg());
			gfx.outline(lx, ly, lw, 13, theme.warn());
			gfx.centeredText(this.font, loadText, this.width / 2, ly + 3, theme.warn());
		}
	}

	private void renderBottomTacticalBar(
		GuiGraphicsExtractor gfx,
		VehicleClientEntity ownVeh,
		VehicleSpec spec,
		IndirectSolution sol,
		Theme theme
	) {
		panelButtons.clear();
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

		record BtnSpec(String id, String label, boolean active, boolean enabled, int accentOverride, Runnable onClick) {
		}
		List<BtnSpec> specs = new ArrayList<>(8);

		// 1. [G] Camera view mode toggle (STRATEGIC 58 deg <-> TRAJECTORY 34 deg)
		boolean traj = map.strategicCamera.viewMode() == ViewMode.TRAJECTORY;
		specs.add(new BtnSpec(
			"view",
			traj ? "[G] ТРАЕКТ." : "[G] ВИД 58\u00B0",
			traj, true, 0,
			() -> {
				double[] pos = ownVeh.currState().pos();
				map.strategicCamera.toggleViewMode(pos[0], pos[2]);
			}
		));

		// 2. MRSI toggle (PzH 2000 ONLY — hidden on Msta-S / Grad / HIMARS!)
		if (shouldShowMrsiControl(spec)) {
			String mrsiLabel = map.fireMode == MODE_SPG_MRSI
				? ("MRSI \u00D7" + Math.min(map.mrsiRounds, indirect.mrsiMaxRounds()))
				: "MRSI ВЫКЛ";
			specs.add(new BtnSpec(
				"mrsi", mrsiLabel, map.fireMode == MODE_SPG_MRSI, !fccDisabled, 0,
				() -> {
					if (map.fireMode != MODE_SPG_MRSI) {
						map.fireMode = MODE_SPG_MRSI;
						map.mrsiRounds = Math.min(3, indirect.mrsiMaxRounds());
					} else if (map.mrsiRounds < indirect.mrsiMaxRounds()) {
						map.mrsiRounds++;
					} else {
						map.fireMode = MODE_SPG_POINT;
					}
					map.sendCurrentAimRequest();
					map.syncStrategicOverlay();
				}
			));
		}

		// 3. Arc toggle (PzH 2000, Msta-S, HIMARS — hidden on Grad!)
		if (shouldShowArcControl(spec)) {
			specs.add(new BtnSpec(
				"arc",
				map.arc == ARC_HIGH ? "ДУГА ВЫС" : "ДУГА НИЗК",
				map.arc == ARC_HIGH, true, 0,
				() -> {
					map.arc = map.arc == ARC_LOW ? ARC_HIGH : ARC_LOW;
					map.sendCurrentAimRequest();
					map.syncStrategicOverlay();
				}
			));
		}

		// 4. Propellant charge selector (PzH 2000, Msta-S — hidden on Grad & HIMARS!)
		if (shouldShowChargeControl(spec, shell)) {
			String chLabel = map.chargeIndex == CHARGE_AUTO
				? "ЗАРЯД АВТО"
				: ("ЗАРЯД З" + (map.chargeIndex + 1));
			specs.add(new BtnSpec(
				"charge", chLabel, map.chargeIndex != CHARGE_AUTO, true, 0,
				() -> {
					map.cycleCharge(spec, ownVeh, 1);
					map.sendCurrentAimRequest();
					map.syncStrategicOverlay();
				}
			));
		}

		// 5. Grad Area / Creeping Line + Salvo presets
		if (indirect.mlrsMode() == MlrsFireMode.AREA_CREEPING_SALVO) {
			String modeLbl = map.fireMode == MODE_MLRS_CREEPING_LINE
				? "ЛИНИЯ А\u2192Б"
				: ("ЗОНА R" + Math.round(map.zoneRadiusM) + "м");
			specs.add(new BtnSpec(
				"grad_mode", modeLbl, map.fireMode == MODE_MLRS_CREEPING_LINE, true, 0,
				() -> {
					map.fireMode = map.fireMode == MODE_MLRS_AREA ? MODE_MLRS_CREEPING_LINE : MODE_MLRS_AREA;
					map.targetB = null;
					map.draggingCreepLmb = false;
					if (map.fireMode == MODE_MLRS_CREEPING_LINE) {
						map.targetA = null;
						map.lastAimedTargetSent = null;
					} else {
						map.sendCurrentAimRequest();
					}
					map.syncStrategicOverlay();
				}
			));
			if (shouldShowSalvoControl(spec)) {
				specs.add(new BtnSpec(
					"salvo", "ЗАЛП \u00D7" + map.salvoCount, false, true, 0,
					() -> {
						map.cycleSalvoPreset(indirect, 1);
						map.sendCurrentAimRequest();
						map.syncStrategicOverlay();
					}
				));
			}
		} else if (indirect.mlrsMode() == MlrsFireMode.MULTI_TARGET_GMLRS) {
			int count = map.collectAllTargets().size();
			int maxT = Math.max(1, indirect.maxTargets());
			specs.add(new BtnSpec(
				"himars_pop", "ЦЕЛИ " + count + "/" + maxT + " [-1]", count > 0, count > 0, 0,
				map::popLastTarget
			));
		}

		// 6. Outriggers / Spade deploy toggle (hidden on PzH 2000!)
		if (hasDeploy) {
			boolean deployed = (ext & Sector0Flags.EXT_FLAG_DEPLOYED) != 0;
			boolean deploying = (ext & Sector0Flags.EXT_FLAG_DEPLOYING) != 0;
			String depLbl = deployed ? "[N] ОПОРЫ ОК"
				: (deploying ? ("ОПОРЫ " + Math.round(st.deployProgress() * 100.0f) + "%") : "[N] ОПОРЫ");
			int depAccent = deployed ? theme.ready() : (deploying ? theme.warn() : 0);
			specs.add(new BtnSpec(
				"deploy", depLbl, deployed || deploying, true, depAccent,
				() -> map.toggleDeploy(ownVeh, spec)
			));
		}

		// 7. Primary FIRE / STOP action
		boolean autoDeploy = needsDeploy || (sol != null && !sol.feasible() && sol.rejectReason() == REJECT_NOT_DEPLOYED);
		boolean hasTarget = map.targetA != null || map.cursorWorldPos != null;
		boolean canExecute = canExecuteSolution(fccDisabled, hasTarget, sol);
		if (activeSalvo) {
			specs.add(new BtnSpec(
				"fire", "СТОП [BKSP]", true, true, theme.danger(),
				() -> map.sendCancelOrder(ownVeh.vehicleId())
			));
		} else {
			String fireLabel = autoDeploy ? "РАЗВЕРН. И ОГОНЬ" : "[ЛКМ/Пробел] ОГОНЬ";
			specs.add(new BtnSpec(
				"fire", fireLabel, canExecute, canExecute, autoDeploy ? theme.warn() : theme.ready(),
				() -> {
					if (map.targetA == null && map.cursorWorldPos != null) {
						map.targetA = map.cursorWorldPos.clone();
						map.targetAPlacedNs = System.nanoTime();
						map.sendCurrentAimRequest();
					}
					map.sendExecuteOrder(ownVeh.vehicleId());
				}
			));
		}

		// 8. Clear targets
		specs.add(new BtnSpec(
			"clear", "[СБРОС]", false, map.targetA != null, 0,
			() -> {
				map.clearTargets();
				map.syncStrategicOverlay();
			}
		));

		// Measure compact horizontal bar layout (single sleek 36 px strip at bottom center).
		int gap = 4;
		int padX = 6;
		int btnH = 22;
		int[] widths = new int[specs.size()];
		int totalBtnW = 0;
		for (int i = 0; i < specs.size(); i++) {
			widths[i] = Math.max(40, this.font.width(specs.get(i).label()) + 12);
			totalBtnW += widths[i];
		}
		totalBtnW += gap * Math.max(0, specs.size() - 1);
		int maxBarW = Math.max(200, this.width - 12);
		int barW = Math.min(maxBarW, totalBtnW + padX * 2);
		double shrink = totalBtnW > (barW - padX * 2) ? (double) (barW - padX * 2) / Math.max(1, totalBtnW) : 1.0;

		int bx0 = (this.width - barW) / 2;
		int by0 = this.height - BOTTOM_BAR_HEIGHT_PX - BOTTOM_BAR_MARGIN_PX;
		this.barX0 = bx0;
		this.barY0 = by0;
		this.barX1 = bx0 + barW;
		this.barY1 = by0 + BOTTOM_BAR_HEIGHT_PX;

		// Subtle 1-line WoT control hint right above bar when no target pinned yet
		if (map.targetA == null) {
			String hint = trimToWidth(MAP_NO_TARGET_HINT, this.width - 20);
			int hw = this.font.width(hint) + 10;
			int hx = (this.width - hw) / 2;
			int hy = by0 - 14;
			gfx.fill(hx, hy, hx + hw, hy + 11, 0x99060B10);
			gfx.centeredText(this.font, hint, this.width / 2, hy + 2, theme.textMuted());
		}

		gfx.fill(bx0, by0, bx0 + barW, by0 + BOTTOM_BAR_HEIGHT_PX, theme.barBg());
		gfx.outline(bx0, by0, barW, BOTTOM_BAR_HEIGHT_PX, theme.border());
		gfx.horizontalLine(bx0 + 1, bx0 + barW - 2, by0 + 1, withAlpha(theme.accent(), 0.45f));

		int curX = bx0 + padX;
		int btnY = by0 + (BOTTOM_BAR_HEIGHT_PX - btnH) / 2;
		for (int i = 0; i < specs.size(); i++) {
			BtnSpec bs = specs.get(i);
			int w = (i == specs.size() - 1)
				? Math.max(24, (bx0 + barW - padX) - curX)
				: Math.max(24, (int) Math.floor(widths[i] * shrink));
			panelButtons.add(new PanelButton(
				bs.id(), curX, btnY, w, btnH, bs.label(), bs.active(), bs.enabled(), bs.accentOverride(), bs.onClick()
			));
			curX += w + gap;
		}

		int mx = gfx.mouseX();
		int my = gfx.mouseY();
		for (PanelButton btn : panelButtons) {
			boolean hovered = btn.enabled() && btn.contains(mx, my);
			int accent = btn.accentOverride() != 0 ? btn.accentOverride() : theme.accent();
			int bg = !btn.enabled()
				? 0x77090E14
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

	private void renderLiveCursorReticle(
		GuiGraphicsExtractor gfx,
		VehicleClientEntity ownVeh,
		VehicleSpec spec,
		IndirectSolution sol,
		Theme theme
	) {
		int mx = gfx.mouseX();
		int my = gfx.mouseY();
		if (isOverBottomBar(mx, my)) {
			return;
		}
		double[] aimPt = map.cursorWorldPos != null ? map.cursorWorldPos : map.targetA;
		if (aimPt == null) {
			return;
		}
		VehicleState st = ownVeh.currState();
		int ext = st.extFlags();
		boolean fccDisabled = (ext & Sector0Flags.EXT_FLAG_FCC_DISABLED) != 0;
		boolean hasDeploy = spec.deploy() != null && spec.deploy().kind() != DeployKind.NONE;
		boolean needsDeploy = hasDeploy
			&& !spec.deploy().canFireUndeployed()
			&& (ext & Sector0Flags.EXT_FLAG_DEPLOYED) == 0;
		double[] ownPos = st.pos();
		double distM = Math.hypot(aimPt[0] - ownPos[0], aimPt[2] - ownPos[2]);
		int convPct = map.strategicCamera.convergencePercent(st, sol);

		String tag = formatCursorTelemetry(distM, st, sol, convPct, fccDisabled, needsDeploy);
		int tagCol;
		if (fccDisabled || (sol != null && (sol.obstacleHit().isPresent() || (!sol.feasible() && sol.rejectReason() != REJECT_NOT_DEPLOYED)))) {
			tagCol = theme.danger();
		} else if (sol != null && sol.feasible() && isBarrelReady(st, sol) && convPct >= 95 && st.reloadProgress() >= 0.99f) {
			tagCol = theme.ready();
		} else {
			tagCol = theme.warn();
		}

		// Crisp tiny 2D screen crosshair around live cursor
		gfx.horizontalLine(mx - 8, mx - 3, my, tagCol);
		gfx.horizontalLine(mx + 3, mx + 8, my, tagCol);
		gfx.verticalLine(mx, my - 8, my - 3, tagCol);
		gfx.verticalLine(mx, my + 3, my + 8, tagCol);

		int bw = this.font.width(tag) + 8;
		int bx = Math.min(mx + 12, this.width - bw - 4);
		int by = Math.max(24, Math.min(my - 14, barY0 - 16));
		gfx.fill(bx, by, bx + bw, by + 12, 0xB8060B10);
		gfx.outline(bx, by, bw, 12, withAlpha(tagCol, 0.78f));
		gfx.text(this.font, tag, bx + 4, by + 2, tagCol, false);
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

	private static RocketMotorDef scaledRocketMotor(ShellDef shell, double v0) {
		if (shell == null || shell.rocketMotor() == null) {
			return null;
		}
		RocketMotorDef motor = shell.rocketMotor();
		double baseV0 = (Float.isFinite(motor.exitVelocityMps()) && motor.exitVelocityMps() > 0.0f)
			? motor.exitVelocityMps()
			: ((Float.isFinite(shell.muzzleVelocityMps()) && shell.muzzleVelocityMps() > 0.0f)
				? shell.muzzleVelocityMps()
				: 0.0);
		if (baseV0 <= 0.0) {
			return motor;
		}
		double scale = (Double.isFinite(v0) && v0 > 0.0) ? Math.clamp(v0 / baseV0, 0.12, 2.0) : 1.0;
		double sqrtScale = Math.sqrt(scale);
		return new RocketMotorDef(
			(float) (baseV0 * scale),
			(float) (motor.burnTimeS() * sqrtScale),
			(float) (motor.thrustAccelMps2() * sqrtScale),
			motor.plumeScale()
		);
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

	// ---- Formatting & Utility Helpers ----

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
			case UNIT_KIND_RECON_UAV -> "БПЛА-Р";
			case UNIT_KIND_LOITERING_UAV -> "БПЛА-У";
			case UNIT_KIND_EW_JAMMER -> "РЭБ";
			default -> "ЦЕЛЬ";
		};
	}

	/**
	 * Draws a compact crisp vector symbol for any tactical unit kind across artillery and UAV screens.
	 */
	public static void drawTacticalBlipIcon(GuiGraphicsExtractor gfx, int bx, int by, int unitKind, int col) {
		int fillCol = withAlpha(col, 0.34f);
		switch (unitKind) {
			case UNIT_KIND_RECON_UAV -> {
				// Swept recon delta wing chevron pointing up + nose dot.
				gfx.fill(bx - 1, by - 4, bx + 2, by + 3, fillCol);
				gfx.verticalLine(bx, by - 4, by + 3, col);
				gfx.horizontalLine(bx - 4, bx + 4, by + 1, col);
				gfx.horizontalLine(bx - 2, bx + 2, by - 1, col);
				gfx.fill(bx - 4, by + 1, bx - 3, by + 3, col);
				gfx.fill(bx + 4, by + 1, bx + 5, by + 3, col);
			}
			case UNIT_KIND_LOITERING_UAV -> {
				// Cross-wing loitering munition silhouette + central diamond warhead.
				gfx.fill(bx - 2, by - 2, bx + 3, by + 3, fillCol);
				gfx.verticalLine(bx, by - 4, by + 4, col);
				gfx.horizontalLine(bx - 4, bx + 4, by - 1, col);
				gfx.horizontalLine(bx - 3, bx + 3, by + 2, col);
				gfx.outline(bx - 2, by - 2, 5, 5, col);
			}
			case UNIT_KIND_EW_JAMMER -> {
				// EW dipole mast + twin emission wave ticks.
				gfx.fill(bx - 3, by - 3, bx + 4, by + 4, withAlpha(col, 0.22f));
				gfx.verticalLine(bx, by - 4, by + 4, col);
				gfx.horizontalLine(bx - 2, bx + 2, by + 3, col);
				gfx.verticalLine(bx - 3, by - 3, by + 1, col);
				gfx.verticalLine(bx + 3, by - 3, by + 1, col);
				gfx.fill(bx - 1, by - 4, bx + 2, by - 2, col);
			}
			case UNIT_KIND_MLRS -> {
				// Three stacked rocket rail bars.
				gfx.fill(bx - 3, by - 3, bx + 4, by + 4, fillCol);
				gfx.outline(bx - 3, by - 3, 7, 7, col);
				gfx.horizontalLine(bx - 2, bx + 2, by - 1, col);
				gfx.horizontalLine(bx - 2, bx + 2, by + 1, col);
			}
			case UNIT_KIND_SPG -> {
				// Self-propelled howitzer box + elevated gun line.
				gfx.fill(bx - 3, by - 2, bx + 4, by + 4, fillCol);
				gfx.outline(bx - 3, by - 2, 7, 6, col);
				gfx.verticalLine(bx + 1, by - 5, by - 1, col);
			}
			default -> {
				gfx.fill(bx - 3, by - 3, bx + 4, by + 4, fillCol);
				gfx.outline(bx - 3, by - 3, 7, 7, col);
				if (unitKind == UNIT_KIND_MBT) {
					gfx.horizontalLine(bx, bx + 5, by, col);
				}
			}
		}
	}

	private void renderCompactUnitLegend(GuiGraphicsExtractor gfx, int topBarX, int topBarW, int ty, Theme theme) {
		int[] kinds = {UNIT_KIND_RECON_UAV, UNIT_KIND_LOITERING_UAV, UNIT_KIND_EW_JAMMER};
		int[] cols = {theme.allyBlip(), theme.warn(), 0xFF7CAEFF};
		int totalW = 8;
		for (int kind : kinds) {
			totalW += 12 + this.font.width(unitKindLabel(kind)) + 6;
		}
		int rightSpace = this.width - (topBarX + topBarW) - 10;
		if (rightSpace < totalW) {
			return;
		}
		int lx = this.width - totalW - 6;
		gfx.fill(lx, ty, lx + totalW, ty + 14, theme.barBg());
		gfx.outline(lx, ty, totalW, 14, theme.border());
		int cx = lx + 8;
		int cy = ty + 7;
		for (int i = 0; i < kinds.length; i++) {
			String lbl = unitKindLabel(kinds[i]);
			drawTacticalBlipIcon(gfx, cx, cy, kinds[i], cols[i]);
			gfx.text(this.font, lbl, cx + 6, ty + 3, cols[i], false);
			cx += 12 + this.font.width(lbl) + 6;
		}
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

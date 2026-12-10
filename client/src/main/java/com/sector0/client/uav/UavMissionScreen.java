package com.sector0.client.uav;

import com.mojang.blaze3d.platform.InputConstants;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.map.ArtilleryMapScreen;
import com.sector0.client.map.ArtilleryStrategicCamera;
import com.sector0.client.map.ArtilleryStrategicCamera.UavOverlayState;
import com.sector0.client.map.ArtilleryStrategicCamera.UavSharpTurnOverlay;
import com.sector0.client.map.ArtilleryWorldOverlayRenderer;
import com.sector0.client.map.SatelliteTileCache;
import com.sector0.client.map.SatelliteTileCache.CellSample;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.LaserSpotBlip;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MapBlip;
import com.sector0.client.protocol.Sector0Messages.TacticalMapSnapshot;
import com.sector0.client.protocol.Sector0Messages.UavCameraSwitch;
import com.sector0.client.protocol.Sector0Messages.UavCommand;
import com.sector0.client.protocol.Sector0Messages.UavLaunchOrder;
import com.sector0.client.protocol.Sector0Messages.UavWaypointEntry;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.UavClientEntity;
import com.sector0.client.state.ClientWorldState.UavLauncherClientState;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.Objects;
import java.util.Optional;
import java.util.concurrent.ConcurrentHashMap;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.network.chat.Component;
import net.minecraft.world.level.ClipContext;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.Vec3;

/**
 * Transparent 3D tactical UAV mission-planning tablet ({@code P} key / launcher deck {@code 3D ROUTE})
 * rendered directly over live 3D Minecraft terrain via {@link ArtilleryStrategicCamera}.
 * Supports interactive 3D waypoint placement/dragging, sharp-turn (&lt;45 deg) alerts, individual
 * waypoint altitude editing, friendly EW dome visualization, and per-launcher route persistence.
 */
public final class UavMissionScreen extends Screen {
	public static final String MODE_UAV_STRIKE = "UAV_STRIKE";
	public static final String MODE_RECON_ORBIT = "RECON_ORBIT";

	public static final int TERMINAL_DIRECT_DIVE = 0;
	public static final int TERMINAL_LOITER_ORBIT = 1;

	public static final int UAV_CMD_DIVE_NOW = 0;
	public static final int UAV_CMD_RETARGET = 1;
	public static final int UAV_CMD_ABORT_SELF_DESTRUCT = 2;
	public static final int UAV_CMD_RTH = Sector0Flags.UAV_CMD_RTH;

	public static final int LAUNCHER_ID_HAND_RQ20 = 0;
	public static final String CHIP_LABEL_RQ20_HAND_LAUNCH = "RQ-20 Puma (Ручной запуск)";
	public static final String HINT_RQ20_PUMA = "ЛКМ по карте — центр разведки · ПКМ — вращение · Колесо — масштаб";
	public static final int SELECTOR_CHIP_X = 6;
	public static final int SELECTOR_CHIP_START_Y = 24;
	public static final int SELECTOR_CHIP_MAX_W = 148;
	public static final int WARNING_BANNER_GAP_PX = 8;

	public static final float SHARP_TURN_MIN_INTERIOR_DEG = 45.0f;
	public static final float ALTITUDE_STEP_M = 10.0f;
	public static final float ORBIT_RADIUS_STEP_M = 10.0f;
	public static final double LAUNCHER_REMOTE_RANGE_M = 25.0;
	public static final double LIVE_BLOCK_RAYCAST_MAX_M = 750.0;
	public static final double MARKER_HIT_RADIUS_PX = 18.0;
	public static final int BOTTOM_BAR_HEIGHT_PX = 36;
	public static final int BOTTOM_BAR_MARGIN_PX = 6;

	private static final int COL_BG_BAR = 0xCC070F12;
	private static final int COL_BTN_BG = 0xCC101D22;
	private static final int COL_BTN_HOVER = 0xE8172E36;
	private static final int COL_BTN_ACTIVE = 0xEE183C32;
	private static final int COL_BORDER = 0x994A827A;
	private static final int COL_READY = 0xFF4BE365;
	private static final int COL_ACCENT = 0xFF56DCF2;
	private static final int COL_WARN = 0xFFF2BE38;
	private static final int COL_DANGER = 0xFFE84242;
	private static final int COL_EW_DOME = 0xFF6BA8FF;
	private static final int COL_TEXT_BRIGHT = 0xFFEBF6F4;
	private static final int COL_TEXT_MUTED = 0xFF94B4AE;
	private static final int COL_TEXT_DIM = 0xFF5A7570;

	public record UavProfile(
		String uavSpecId,
		String displayName,
		int maxWaypoints,
		float minAltM,
		float maxAltM,
		float defaultAltM,
		float defaultOrbitRadiusM,
		float minOrbitRadiusM,
		float maxOrbitRadiusM,
		float defaultDiveAngleDeg,
		boolean supportsDirectDive,
		boolean supportsTakeControl
	) {
	}

	public static final UavProfile PROFILE_SHAHED_136 = new UavProfile(
		UavAssetRegistry.ID_SHAHED_136, "Shahed-136", 8,
		40.0f, 160.0f, 70.0f,
		120.0f, 120.0f, 120.0f, 48.0f,
		true, false
	);
	public static final UavProfile PROFILE_LANCET_3 = new UavProfile(
		UavAssetRegistry.ID_LANCET_3, "Lancet-3", 4,
		80.0f, 160.0f, 110.0f,
		95.0f, 80.0f, 130.0f, 55.0f,
		true, true
	);
	public static final UavProfile PROFILE_RQ20_PUMA = new UavProfile(
		UavAssetRegistry.ID_RQ20_PUMA, "RQ-20 Puma", 8,
		35.0f, 260.0f, 75.0f,
		90.0f, 50.0f, 220.0f, 45.0f,
		false, true
	);

	public record BannerRect(int x, int w) {
	}

	public record BottomButtonSpec(
		String id,
		String label,
		boolean active,
		boolean enabled,
		int accentOverride
	) {
	}

	/**
	 * Computes horizontal bounds for top warning banners so they stay strictly to the right of
	 * the top-left selector chips column even on narrow GUI widths (&lt;= 480 px).
	 */
	public static BannerRect computeWarningBannerRect(
		int screenWidth,
		int leftChipsRightPx,
		int desiredBannerWidthPx
	) {
		int rightMargin = 8;
		int minX = leftChipsRightPx > 0 ? (leftChipsRightPx + WARNING_BANNER_GAP_PX) : 8;
		int availW = Math.max(40, screenWidth - minX - rightMargin);
		int w = Math.clamp(desiredBannerWidthPx, 40, availW);
		int centeredX = (screenWidth - w) / 2;
		int x = Math.max(minX, Math.min(centeredX, Math.max(minX, screenWidth - rightMargin - w)));
		return new BannerRect(x, w);
	}

	public record SharpTurnWarning(
		int waypointIndex,
		double x,
		double z,
		float cruiseAltM,
		float interiorAngleDeg
	) {
	}

	private record PickedMarker(boolean isTarget, int waypointIndex) {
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

	private static final ConcurrentHashMap<Integer, UavMissionPlan> SAVED_LAUNCHER_PLANS = new ConcurrentHashMap<>();

	/**
	 * Mutable UAV route &amp; terminal attack/orbit plan shared between {@link UavMissionScreen}
	 * and hardware launcher control panels.
	 */
	public static final class UavMissionPlan {
		private final String uavSpecId;
		private final UavProfile profile;
		private int terminalMode;
		private float defaultCruiseAltM;
		private float diveAngleDeg;
		private float orbitRadiusM;
		private final List<UavWaypointEntry> waypoints = new ArrayList<>();
		private double[] targetPos;

		public UavMissionPlan(String uavSpecId) {
			this.uavSpecId = normalizeSpecId(uavSpecId);
			this.profile = profileForSpec(this.uavSpecId);
			this.terminalMode = profile.supportsDirectDive() ? TERMINAL_DIRECT_DIVE : TERMINAL_LOITER_ORBIT;
			this.defaultCruiseAltM = profile.defaultAltM();
			this.diveAngleDeg = profile.defaultDiveAngleDeg();
			this.orbitRadiusM = profile.defaultOrbitRadiusM();
		}

		public UavMissionPlan copy() {
			UavMissionPlan clone = new UavMissionPlan(uavSpecId);
			clone.terminalMode = this.terminalMode;
			clone.defaultCruiseAltM = this.defaultCruiseAltM;
			clone.diveAngleDeg = this.diveAngleDeg;
			clone.orbitRadiusM = this.orbitRadiusM;
			clone.waypoints.addAll(this.waypoints);
			clone.targetPos = this.targetPos != null ? this.targetPos.clone() : null;
			return clone;
		}

		public String uavSpecId() {
			return uavSpecId;
		}

		public UavProfile profile() {
			return profile;
		}

		public int terminalMode() {
			return terminalMode;
		}

		public void setTerminalMode(int mode) {
			if (!profile.supportsDirectDive()) {
				this.terminalMode = TERMINAL_LOITER_ORBIT;
			} else {
				this.terminalMode = mode == TERMINAL_LOITER_ORBIT ? TERMINAL_LOITER_ORBIT : TERMINAL_DIRECT_DIVE;
			}
		}

		public int toggleTerminalMode() {
			if (!profile.supportsDirectDive()) {
				this.terminalMode = TERMINAL_LOITER_ORBIT;
				return this.terminalMode;
			}
			this.terminalMode = (this.terminalMode == TERMINAL_DIRECT_DIVE)
				? TERMINAL_LOITER_ORBIT
				: TERMINAL_DIRECT_DIVE;
			return this.terminalMode;
		}

		public float defaultCruiseAltM() {
			return defaultCruiseAltM;
		}

		public void setDefaultCruiseAltM(float altM) {
			if (Float.isFinite(altM)) {
				this.defaultCruiseAltM = Math.clamp(altM, profile.minAltM(), profile.maxAltM());
			}
		}

		public float diveAngleDeg() {
			return diveAngleDeg;
		}

		public void setDiveAngleDeg(float deg) {
			if (!profile.supportsDirectDive()) {
				this.diveAngleDeg = profile.defaultDiveAngleDeg();
			} else if (Float.isFinite(deg)) {
				this.diveAngleDeg = Math.clamp(deg, 25.0f, 75.0f);
			}
		}

		public float orbitRadiusM() {
			return orbitRadiusM;
		}

		public void setOrbitRadiusM(float radiusM) {
			if (Float.isFinite(radiusM)) {
				this.orbitRadiusM = Math.clamp(radiusM, profile.minOrbitRadiusM(), profile.maxOrbitRadiusM());
			}
		}

		public List<UavWaypointEntry> waypoints() {
			return List.copyOf(waypoints);
		}

		public int waypointCount() {
			return waypoints.size();
		}

		public boolean canAddWaypoint() {
			return waypoints.size() < profile.maxWaypoints();
		}

		public boolean addWaypoint(double x, double z) {
			return addWaypoint(x, z, defaultCruiseAltM);
		}

		public boolean addWaypoint(double x, double z, float cruiseAltM) {
			if (!canAddWaypoint() || !Double.isFinite(x) || !Double.isFinite(z)) {
				return false;
			}
			float alt = Float.isFinite(cruiseAltM)
				? Math.clamp(cruiseAltM, profile.minAltM(), profile.maxAltM())
				: defaultCruiseAltM;
			waypoints.add(new UavWaypointEntry(x, z, alt));
			return true;
		}

		public boolean moveWaypoint(int index, double x, double z) {
			if (index < 0 || index >= waypoints.size() || !Double.isFinite(x) || !Double.isFinite(z)) {
				return false;
			}
			UavWaypointEntry old = waypoints.get(index);
			waypoints.set(index, new UavWaypointEntry(x, z, old.cruiseAltM()));
			return true;
		}

		public boolean removeWaypoint(int index) {
			if (index < 0 || index >= waypoints.size()) {
				return false;
			}
			waypoints.remove(index);
			return true;
		}

		public boolean setWaypointAltitude(int index, float altM) {
			if (index < 0 || index >= waypoints.size() || !Float.isFinite(altM)) {
				return false;
			}
			UavWaypointEntry old = waypoints.get(index);
			float clamped = Math.clamp(altM, profile.minAltM(), profile.maxAltM());
			waypoints.set(index, new UavWaypointEntry(old.x(), old.z(), clamped));
			return true;
		}

		public boolean adjustWaypointAltitude(int index, float deltaM) {
			if (index < 0 || index >= waypoints.size() || !Float.isFinite(deltaM)) {
				return false;
			}
			return setWaypointAltitude(index, waypoints.get(index).cruiseAltM() + deltaM);
		}

		public double[] targetPos() {
			return targetPos != null ? targetPos.clone() : null;
		}

		public void setTarget(double x, double y, double z) {
			if (!Double.isFinite(x) || !Double.isFinite(z)) {
				return;
			}
			double safeY = Double.isFinite(y) ? y : SatelliteTileCache.DEFAULT_UNLOADED_Y;
			this.targetPos = new double[] {x, safeY, z};
		}

		public void clearTarget() {
			this.targetPos = null;
		}

		public void clearRoute() {
			this.waypoints.clear();
			this.targetPos = null;
		}

		public boolean hasAnyRoutePoint() {
			return !waypoints.isEmpty() || targetPos != null;
		}

		/**
		 * Detects acute turn vertices (&lt; 45 deg interior angle) along consecutive XZ legs
		 * {@code [originPos? -> WP1 -> ... -> WPn -> targetPos?]}.
		 */
		public List<SharpTurnWarning> detectSharpTurns(double[] originPos) {
			if (waypoints.isEmpty()) {
				return List.of();
			}
			List<SharpTurnWarning> warnings = new ArrayList<>();
			for (int i = 0; i < waypoints.size(); i++) {
				UavWaypointEntry cur = waypoints.get(i);
				double prevX;
				double prevZ;
				if (i > 0) {
					prevX = waypoints.get(i - 1).x();
					prevZ = waypoints.get(i - 1).z();
				} else if (originPos != null && originPos.length == 3
					&& Double.isFinite(originPos[0]) && Double.isFinite(originPos[2])) {
					prevX = originPos[0];
					prevZ = originPos[2];
				} else {
					continue;
				}

				double nextX;
				double nextZ;
				if (i + 1 < waypoints.size()) {
					nextX = waypoints.get(i + 1).x();
					nextZ = waypoints.get(i + 1).z();
				} else if (targetPos != null && Double.isFinite(targetPos[0]) && Double.isFinite(targetPos[2])) {
					nextX = targetPos[0];
					nextZ = targetPos[2];
				} else {
					continue;
				}

				double vpx = prevX - cur.x();
				double vpz = prevZ - cur.z();
				double vnx = nextX - cur.x();
				double vnz = nextZ - cur.z();
				double lenPrev = Math.hypot(vpx, vpz);
				double lenNext = Math.hypot(vnx, vnz);
				if (lenPrev < 1.0 || lenNext < 1.0) {
					continue;
				}
				double cosTheta = Math.clamp((vpx * vnx + vpz * vnz) / (lenPrev * lenNext), -1.0, 1.0);
				float interiorDeg = (float) Math.toDegrees(Math.acos(cosTheta));
				if (interiorDeg < SHARP_TURN_MIN_INTERIOR_DEG) {
					warnings.add(new SharpTurnWarning(i, cur.x(), cur.z(), cur.cruiseAltM(), interiorDeg));
				}
			}
			return warnings;
		}

		/**
		 * Converts this plan into a server-ready {@link UavLaunchOrder} ({@code 0x0D}).
		 * Falls back to the last waypoint if no explicit terminal target pin was placed.
		 */
		public UavLaunchOrder buildLaunchOrder(int launcherId, double fallbackGroundY) {
			double[] resolvedTarget;
			List<UavWaypointEntry> wireWaypoints;
			if (targetPos != null) {
				resolvedTarget = targetPos.clone();
				wireWaypoints = waypoints;
			} else if (!waypoints.isEmpty()) {
				UavWaypointEntry last = waypoints.getLast();
				double gy = Double.isFinite(fallbackGroundY) ? fallbackGroundY : SatelliteTileCache.DEFAULT_UNLOADED_Y;
				resolvedTarget = new double[] {last.x(), gy, last.z()};
				// Promote the final clicked waypoint exclusively to targetPos so Shahed dives directly into it.
				wireWaypoints = waypoints.subList(0, waypoints.size() - 1);
			} else {
				throw new IllegalStateException("cannot build UavLaunchOrder without target or waypoint");
			}
			// Sector0Codec validates defaultCruiseAltM in [20, 300], diveAngleDeg in [20, 80], orbitRadiusM in [50, 300].
			float wireAlt = Math.clamp(defaultCruiseAltM, 20.0f, 300.0f);
			float wireDive = !profile.supportsDirectDive()
				? 45.0f
				: Math.clamp(diveAngleDeg, 20.0f, 80.0f);
			float wireOrbit = Math.clamp(orbitRadiusM, 50.0f, 300.0f);
			return new UavLaunchOrder(
				launcherId,
				uavSpecId,
				terminalMode,
				wireAlt,
				wireDive,
				wireOrbit,
				wireWaypoints,
				resolvedTarget
			);
		}
	}

	/**
	 * Headless mission-planning controller backing {@link UavMissionScreen} and JUnit tests.
	 */
	public static final class MissionController {
		private static final int DRAG_NONE = 0;
		private static final int DRAG_WAYPOINT = 1;
		private static final int DRAG_TARGET = 2;

		private final ClientWorldState worldState;
		private final SatelliteTileCache tileCache;
		private final Consumer<ClientMessage> packetSender;
		private final ArtilleryStrategicCamera strategicCamera;
		private final BooleanSupplier carriesRq20PumaSupplier;

		private String mode;
		private int selectedLauncherId;
		private int lastStrikeLauncherId = -1;
		private int selectedActiveUavId;
		private UavMissionPlan plan;
		private UavMissionPlan savedHandRq20Plan;
		private int selectedWaypointIndex = -1;
		private boolean placeTargetNext;
		private double[] operatorOriginPos;
		private double refGroundY = SatelliteTileCache.DEFAULT_UNLOADED_Y;

		private int draggingKind = DRAG_NONE;
		private int draggingWpIndex = -1;
		private boolean panningMmb;
		private boolean panningRmb;
		private double rmbStartX;
		private double rmbStartY;
		private boolean rmbMoved;

		public MissionController(
			ClientWorldState worldState,
			SatelliteTileCache tileCache,
			Consumer<ClientMessage> packetSender,
			ArtilleryStrategicCamera strategicCamera,
			int initialLauncherId,
			String initialMode
		) {
			this(worldState, tileCache, packetSender, strategicCamera, initialLauncherId, initialMode, () -> false);
		}

		public MissionController(
			ClientWorldState worldState,
			SatelliteTileCache tileCache,
			Consumer<ClientMessage> packetSender,
			ArtilleryStrategicCamera strategicCamera,
			int initialLauncherId,
			String initialMode,
			BooleanSupplier carriesRq20PumaSupplier
		) {
			this.worldState = Objects.requireNonNull(worldState, "worldState");
			this.tileCache = Objects.requireNonNull(tileCache, "tileCache");
			this.packetSender = Objects.requireNonNull(packetSender, "packetSender");
			this.strategicCamera = Objects.requireNonNull(strategicCamera, "strategicCamera");
			this.carriesRq20PumaSupplier = carriesRq20PumaSupplier != null ? carriesRq20PumaSupplier : () -> false;
			this.mode = MODE_RECON_ORBIT.equals(initialMode) ? MODE_RECON_ORBIT : MODE_UAV_STRIKE;
			if (MODE_RECON_ORBIT.equals(this.mode)) {
				if (initialLauncherId > 0) {
					this.lastStrikeLauncherId = initialLauncherId;
				}
				this.selectedActiveUavId = resolveInitialActiveUavId();
				this.selectedLauncherId = (this.selectedActiveUavId <= 0 && carriesRq20Puma())
					? LAUNCHER_ID_HAND_RQ20
					: -1;
			} else {
				this.selectedLauncherId = resolveInitialLauncherId(initialLauncherId);
				if (this.selectedLauncherId > 0) {
					this.lastStrikeLauncherId = this.selectedLauncherId;
					this.selectedActiveUavId = -1;
				} else {
					this.selectedActiveUavId = resolveInitialActiveUavId();
					if (this.selectedActiveUavId <= 0 && carriesRq20Puma()) {
						this.selectedLauncherId = LAUNCHER_ID_HAND_RQ20;
						this.mode = MODE_RECON_ORBIT;
					}
				}
			}
			rebuildPlanForContext();
		}

		public ArtilleryStrategicCamera strategicCamera() {
			return strategicCamera;
		}

		public ClientWorldState worldState() {
			return worldState;
		}

		public SatelliteTileCache tileCache() {
			return tileCache;
		}

		public String mode() {
			return mode;
		}

		public int selectedLauncherId() {
			return selectedLauncherId;
		}

		public int selectedActiveUavId() {
			return selectedActiveUavId;
		}

		public UavMissionPlan plan() {
			return plan;
		}

		public int selectedWaypointIndex() {
			return selectedWaypointIndex;
		}

		public boolean isPlaceTargetNext() {
			return placeTargetNext;
		}

		public void setPlaceTargetNext(boolean placeTargetNext) {
			this.placeTargetNext = placeTargetNext;
		}

		public void togglePlaceTargetNext() {
			this.placeTargetNext = !this.placeTargetNext;
		}

		public double refGroundY() {
			return refGroundY;
		}

		public void setOperatorOrigin(double x, double y, double z) {
			if (Double.isFinite(x) && Double.isFinite(y) && Double.isFinite(z)) {
				this.operatorOriginPos = new double[] {x, y, z};
				CellSample sample = tileCache.sampleCell(x, z);
				this.refGroundY = sample.loaded() ? sample.baseY() : Math.floor(y);
			}
		}

		public boolean carriesRq20Puma() {
			return carriesRq20PumaSupplier.getAsBoolean();
		}

		public boolean isHandLaunchRq20Selected() {
			return selectedLauncherId == LAUNCHER_ID_HAND_RQ20 && carriesRq20Puma();
		}

		public boolean isActiveRq20PumaSelected() {
			UavClientEntity active = activeSelectedUav();
			return active != null && UavAssetRegistry.ID_RQ20_PUMA.equals(active.specId());
		}

		public boolean isRq20PumaSelected() {
			return isHandLaunchRq20Selected() || isActiveRq20PumaSelected();
		}

		public boolean selectHandLaunchRq20() {
			if (!carriesRq20Puma()) {
				return false;
			}
			persistActiveLauncherPlan();
			if (this.selectedLauncherId > 0) {
				this.lastStrikeLauncherId = this.selectedLauncherId;
			}
			this.selectedLauncherId = LAUNCHER_ID_HAND_RQ20;
			this.selectedActiveUavId = -1;
			this.mode = MODE_RECON_ORBIT;
			rebuildPlanForContext();
			syncStrategicOverlay();
			return true;
		}

		public void reconcileSelection() {
			if (selectedLauncherId == LAUNCHER_ID_HAND_RQ20 && !carriesRq20Puma()) {
				int activePuma = findFirstFriendlyReconUavId();
				if (activePuma > 0) {
					selectActiveUav(activePuma);
				} else {
					selectedLauncherId = -1;
				}
			}
		}

		public void setMode(String nextMode) {
			String normalized = MODE_RECON_ORBIT.equals(nextMode) ? MODE_RECON_ORBIT : MODE_UAV_STRIKE;
			if (normalized.equals(this.mode)) {
				return;
			}
			persistActiveLauncherPlan();
			this.mode = normalized;
			if (MODE_RECON_ORBIT.equals(normalized)) {
				if (this.selectedLauncherId > 0) {
					this.lastStrikeLauncherId = this.selectedLauncherId;
				}
				this.selectedActiveUavId = findFirstFriendlyReconUavId();
				this.selectedLauncherId = (this.selectedActiveUavId <= 0 && carriesRq20Puma())
					? LAUNCHER_ID_HAND_RQ20
					: -1;
			} else {
				int restored = isUsableFriendlyLauncher(this.lastStrikeLauncherId)
					? this.lastStrikeLauncherId
					: resolveInitialLauncherId(-1);
				this.selectedLauncherId = restored;
				if (this.selectedLauncherId > 0) {
					this.lastStrikeLauncherId = this.selectedLauncherId;
					this.selectedActiveUavId = -1;
				} else {
					this.selectedActiveUavId = findFirstFriendlyStrikeUavId();
				}
			}
			rebuildPlanForContext();
			syncStrategicOverlay();
		}

		public void toggleMode() {
			setMode(MODE_RECON_ORBIT.equals(mode) ? MODE_UAV_STRIKE : MODE_RECON_ORBIT);
		}

		public boolean selectLauncher(int launcherId) {
			Optional<UavLauncherClientState> opt = worldState.uavLauncher(launcherId);
			if (opt.isEmpty() || opt.get().teamId() != 1 || opt.get().state() == UavLauncherClientState.STATE_DESPAWNED) {
				return false;
			}
			persistActiveLauncherPlan();
			this.selectedLauncherId = launcherId;
			this.lastStrikeLauncherId = launcherId;
			this.selectedActiveUavId = -1;
			this.mode = MODE_UAV_STRIKE;
			rebuildPlanForContext();
			syncStrategicOverlay();
			return true;
		}

		public boolean selectActiveUav(int uavId) {
			Optional<UavClientEntity> opt = worldState.activeUav(uavId);
			if (opt.isEmpty()
				|| opt.get().teamId() != 1
				|| !isStrategicMissionUavSpec(opt.get().specId())) {
				return false;
			}
			persistActiveLauncherPlan();
			if (this.selectedLauncherId > 0) {
				this.lastStrikeLauncherId = this.selectedLauncherId;
			}
			UavClientEntity uav = opt.get();
			this.selectedActiveUavId = uavId;
			this.selectedLauncherId = -1;
			this.mode = UavAssetRegistry.ID_RQ20_PUMA.equals(uav.specId())
				? MODE_RECON_ORBIT
				: MODE_UAV_STRIKE;
			this.plan = planFromActiveUav(uav);
			this.selectedWaypointIndex = this.plan.waypointCount() - 1;
			syncStrategicOverlay();
			return true;
		}

		public void activateStrategicCamera(double startX, double startY, double startZ) {
			setOperatorOrigin(startX, startY, startZ);
			int targetId = selectedLauncherId > 0
				? selectedLauncherId
				: (selectedActiveUavId > 0 ? selectedActiveUavId : Integer.MIN_VALUE);
			strategicCamera.activateForUav(targetId, startX, refGroundY, startZ);
			syncStrategicOverlay();
		}

		public void deactivateStrategicCamera() {
			persistActiveLauncherPlan();
			strategicCamera.deactivate();
		}

		public double[] currentOriginPos() {
			if (MODE_UAV_STRIKE.equals(mode) && selectedLauncherId > 0) {
				UavLauncherClientState launcher = worldState.uavLauncher(selectedLauncherId).orElse(null);
				if (launcher != null) {
					return launcher.pos();
				}
			}
			UavClientEntity uav = activeSelectedUav();
			if (uav != null) {
				return ArtilleryWorldOverlayRenderer.resolveUavPosAtFrameNs(uav, System.nanoTime());
			}
			return operatorOriginPos != null ? operatorOriginPos.clone() : null;
		}

		public void syncStrategicOverlay() {
			persistActiveLauncherPlan();
			double[] originPos = currentOriginPos();
			List<SharpTurnWarning> warnings = plan.detectSharpTurns(originPos);
			List<UavSharpTurnOverlay> overlays = new ArrayList<>(warnings.size());
			for (SharpTurnWarning w : warnings) {
				overlays.add(new UavSharpTurnOverlay(
					w.waypointIndex(), w.x(), w.z(), w.cruiseAltM(), w.interiorAngleDeg()
				));
			}
			strategicCamera.syncUavOverlay(new UavOverlayState(
				true,
				plan.uavSpecId(),
				plan.terminalMode(),
				plan.defaultCruiseAltM(),
				plan.orbitRadiusM(),
				originPos,
				plan.waypoints(),
				plan.targetPos(),
				selectedWaypointIndex,
				overlays
			));
		}

		public boolean onWorldMouseClicked(
			int button,
			double mouseX,
			double mouseY,
			double[] worldPt,
			boolean shiftDown
		) {
			if (button == 0) {
				PickedMarker hit = !shiftDown ? hitTestMarker(mouseX, mouseY) : null;
				if (hit != null) {
					if (hit.isTarget()) {
						selectedWaypointIndex = -1;
						draggingKind = DRAG_TARGET;
						draggingWpIndex = -1;
					} else {
						selectedWaypointIndex = hit.waypointIndex();
						draggingKind = DRAG_WAYPOINT;
						draggingWpIndex = hit.waypointIndex();
					}
					syncStrategicOverlay();
					return true;
				}
				if (worldPt == null || worldPt.length != 3) {
					return false;
				}
				if (isRq20PumaSelected()) {
					if (isActiveRq20PumaSelected() || !shiftDown || !plan.canAddWaypoint()) {
						plan.setTarget(worldPt[0], worldPt[1], worldPt[2]);
						placeTargetNext = false;
						selectedWaypointIndex = -1;
						draggingKind = DRAG_TARGET;
						draggingWpIndex = -1;
					} else {
						plan.addWaypoint(worldPt[0], worldPt[2]);
						selectedWaypointIndex = plan.waypointCount() - 1;
						draggingKind = DRAG_WAYPOINT;
						draggingWpIndex = selectedWaypointIndex;
					}
				} else if (shiftDown || placeTargetNext || !plan.canAddWaypoint()) {
					plan.setTarget(worldPt[0], worldPt[1], worldPt[2]);
					placeTargetNext = false;
					selectedWaypointIndex = -1;
					draggingKind = DRAG_TARGET;
					draggingWpIndex = -1;
				} else {
					plan.addWaypoint(worldPt[0], worldPt[2]);
					selectedWaypointIndex = plan.waypointCount() - 1;
					draggingKind = DRAG_WAYPOINT;
					draggingWpIndex = selectedWaypointIndex;
				}
				syncStrategicOverlay();
				return true;
			}
			if (button == 1) {
				panningRmb = true;
				rmbStartX = mouseX;
				rmbStartY = mouseY;
				rmbMoved = false;
				return true;
			}
			if (button == 2) {
				panningMmb = true;
				return true;
			}
			return false;
		}

		public boolean onWorldMouseDragged(
			int button,
			double mouseX,
			double mouseY,
			double dragX,
			double dragY,
			double[] worldPt,
			boolean shiftDown,
			int screenH
		) {
			if (button == 0) {
				if (worldPt == null || worldPt.length != 3) {
					return false;
				}
				if (draggingKind == DRAG_WAYPOINT && draggingWpIndex >= 0) {
					if (plan.moveWaypoint(draggingWpIndex, worldPt[0], worldPt[2])) {
						syncStrategicOverlay();
						return true;
					}
				} else if (draggingKind == DRAG_TARGET) {
					plan.setTarget(worldPt[0], worldPt[1], worldPt[2]);
					syncStrategicOverlay();
					return true;
				}
				return false;
			}
			if (button == 1 && panningRmb) {
				if (Math.hypot(mouseX - rmbStartX, mouseY - rmbStartY) > 4.0) {
					rmbMoved = true;
				}
				if (shiftDown) {
					strategicCamera.panByScreenDelta(dragX, dragY, screenH);
				} else {
					strategicCamera.rotateStrategicYaw(dragX * 0.28);
				}
				return true;
			}
			if (button == 2 && panningMmb) {
				strategicCamera.panByScreenDelta(dragX, dragY, screenH);
				return true;
			}
			return false;
		}

		public boolean onWorldMouseReleased(int button, double mouseX, double mouseY) {
			if (button == 0) {
				boolean wasDragging = draggingKind != DRAG_NONE;
				draggingKind = DRAG_NONE;
				draggingWpIndex = -1;
				return wasDragging;
			}
			if (button == 1) {
				boolean wasPanning = panningRmb;
				boolean wasClick = wasPanning && !rmbMoved;
				panningRmb = false;
				rmbMoved = false;
				if (wasClick) {
					PickedMarker hit = hitTestMarker(mouseX, mouseY);
					if (hit != null) {
						if (hit.isTarget()) {
							plan.clearTarget();
						} else {
							plan.removeWaypoint(hit.waypointIndex());
							if (selectedWaypointIndex >= plan.waypointCount()) {
								selectedWaypointIndex = plan.waypointCount() - 1;
							}
						}
						syncStrategicOverlay();
					}
				}
				return wasPanning;
			}
			if (button == 2) {
				boolean wasPanning = panningMmb;
				panningMmb = false;
				return wasPanning;
			}
			return false;
		}

		public boolean isDraggingMarker() {
			return draggingKind != DRAG_NONE;
		}

		public boolean onMouseScrolled(double scrollY, boolean altDown, boolean shiftDown) {
			if (!Double.isFinite(scrollY) || scrollY == 0.0) {
				return false;
			}
			if (altDown) {
				int idx = selectedWaypointIndex;
				if (idx < 0 || idx >= plan.waypointCount()) {
					idx = plan.waypointCount() - 1;
				}
				if (idx >= 0 && plan.adjustWaypointAltitude(idx, scrollY > 0.0 ? ALTITUDE_STEP_M : -ALTITUDE_STEP_M)) {
					selectedWaypointIndex = idx;
					syncStrategicOverlay();
					return true;
				}
				return false;
			}
			if (shiftDown) {
				float delta = scrollY > 0.0 ? ORBIT_RADIUS_STEP_M : -ORBIT_RADIUS_STEP_M;
				plan.setOrbitRadiusM(plan.orbitRadiusM() + delta);
				syncStrategicOverlay();
				return true;
			}
			strategicCamera.adjustAltitude(scrollY);
			return true;
		}

		public boolean onKeyPressed(int keyCode) {
			switch (keyCode) {
				case InputConstants.KEY_Q -> {
					if (isActiveRq20PumaSelected()) {
						return false;
					}
					plan.setDefaultCruiseAltM(plan.defaultCruiseAltM() - ALTITUDE_STEP_M);
					syncStrategicOverlay();
					return true;
				}
				case InputConstants.KEY_E -> {
					if (isActiveRq20PumaSelected()) {
						return false;
					}
					plan.setDefaultCruiseAltM(plan.defaultCruiseAltM() + ALTITUDE_STEP_M);
					syncStrategicOverlay();
					return true;
				}
				case InputConstants.KEY_TAB -> {
					if (isRq20PumaSelected()) {
						return false;
					}
					plan.toggleTerminalMode();
					syncStrategicOverlay();
					return true;
				}
				case InputConstants.KEY_SPACE -> {
					return executePrimaryAction();
				}
				case InputConstants.KEY_I -> {
					return takeControlOfActiveUav();
				}
				case InputConstants.KEY_DELETE, InputConstants.KEY_BACKSPACE -> {
					if (selectedWaypointIndex >= 0 && plan.removeWaypoint(selectedWaypointIndex)) {
						selectedWaypointIndex = Math.min(selectedWaypointIndex, plan.waypointCount() - 1);
						syncStrategicOverlay();
						return true;
					}
					if (plan.targetPos() != null) {
						plan.clearTarget();
						syncStrategicOverlay();
						return true;
					}
					return false;
				}
				default -> {
					return false;
				}
			}
		}

		public boolean canExecutePrimaryAction() {
			if (isHandLaunchRq20Selected()) {
				return plan.hasAnyRoutePoint();
			}
			UavLauncherClientState launcher = activeArmedLauncher();
			if (launcher != null && MODE_UAV_STRIKE.equals(mode)) {
				return plan.hasAnyRoutePoint();
			}
			UavClientEntity uav = activeSelectedUav();
			if (uav != null) {
				return !UavAssetRegistry.ID_RQ20_PUMA.equals(uav.specId()) || plan.targetPos() != null;
			}
			return false;
		}

		public boolean executePrimaryAction() {
			if (isHandLaunchRq20Selected() && plan.hasAnyRoutePoint()) {
				UavLaunchOrder order = plan.buildLaunchOrder(LAUNCHER_ID_HAND_RQ20, refGroundY);
				persistActiveLauncherPlan();
				packetSender.accept(order);
				if (Objects.equals(EquipmentAssetRegistry.ID_RQ20_PUMA, Sector0ClientMod.localPreppedDroneId())) {
					Sector0ClientMod.clearLocalPreppedDroneConfig();
				}
				Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.UI_UAV_LAUNCH_BEEP, 0.85f, 1.0f);
				return true;
			}
			UavLauncherClientState launcher = activeArmedLauncher();
			if (launcher != null && MODE_UAV_STRIKE.equals(mode) && plan.hasAnyRoutePoint()) {
				double fallbackY = launcher.pos()[1];
				if (plan.targetPos() == null && plan.waypointCount() > 0) {
					UavWaypointEntry lastWp = plan.waypoints().getLast();
					fallbackY = sampleGroundY(lastWp.x(), lastWp.z(), fallbackY);
				}
				UavLaunchOrder order = plan.buildLaunchOrder(launcher.launcherId(), fallbackY);
				persistActiveLauncherPlan();
				packetSender.accept(order);
				Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.UI_UAV_LAUNCH_BEEP, 0.85f, 1.0f);
				return true;
			}
			UavClientEntity uav = activeSelectedUav();
			if (uav != null) {
				Optional<double[]> tgt = Optional.ofNullable(plan.targetPos());
				if (UavAssetRegistry.ID_RQ20_PUMA.equals(uav.specId())) {
					if (tgt.isEmpty()) {
						return false;
					}
					packetSender.accept(new UavCommand(uav.uavId(), UAV_CMD_RETARGET, tgt));
					Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.UI_UAV_LAUNCH_BEEP, 0.70f, 1.18f);
					return true;
				}
				packetSender.accept(new UavCommand(uav.uavId(), UAV_CMD_DIVE_NOW, tgt));
				Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.UI_UAV_LAUNCH_BEEP, 0.70f, 1.18f);
				return true;
			}
			return false;
		}

		public boolean sendRetargetCommand() {
			UavClientEntity uav = activeSelectedUav();
			double[] target = plan.targetPos();
			if (uav == null || target == null) {
				return false;
			}
			packetSender.accept(new UavCommand(uav.uavId(), UAV_CMD_RETARGET, Optional.of(target)));
			Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.UI_UAV_LAUNCH_BEEP, 0.70f, 1.18f);
			return true;
		}

		public boolean canSendRthCommand() {
			UavClientEntity uav = activeSelectedUav();
			return uav != null && uav.teamId() == 1;
		}

		public boolean sendRthCommand() {
			UavClientEntity uav = activeSelectedUav();
			if (uav == null || uav.teamId() != 1) {
				return false;
			}
			packetSender.accept(new UavCommand(uav.uavId(), Sector0Flags.UAV_CMD_RTH, Optional.empty()));
			Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.UI_UAV_LAUNCH_BEEP, 0.70f, 0.92f);
			return true;
		}

		public boolean canTakeControlOfActiveUav() {
			UavClientEntity uav = activeSelectedUav();
			return uav != null
				&& uav.teamId() == 1
				&& profileForSpec(uav.specId()).supportsTakeControl();
		}

		public boolean takeControlOfActiveUav() {
			UavClientEntity uav = activeSelectedUav();
			if (uav == null || uav.teamId() != 1 || !profileForSpec(uav.specId()).supportsTakeControl()) {
				return false;
			}
			deactivateStrategicCamera();
			packetSender.accept(new UavCameraSwitch(UavCameraState.SWITCH_ENTER_FEED, uav.uavId()));
			return true;
		}

		public UavLauncherClientState activeArmedLauncher() {
			if (!MODE_UAV_STRIKE.equals(mode) || selectedLauncherId <= 0) {
				return null;
			}
			UavLauncherClientState launcher = worldState.uavLauncher(selectedLauncherId).orElse(null);
			if (launcher != null && launcher.teamId() == 1 && launcher.state() == UavLauncherClientState.STATE_ARMED) {
				return launcher;
			}
			return null;
		}

		public UavClientEntity activeSelectedUav() {
			if (selectedActiveUavId <= 0) {
				return null;
			}
			UavClientEntity uav = worldState.activeUav(selectedActiveUavId).orElse(null);
			if (uav == null || uav.teamId() != 1 || !isStrategicMissionUavSpec(uav.specId())) {
				return null;
			}
			boolean expectedRecon = MODE_RECON_ORBIT.equals(mode);
			boolean isRecon = UavAssetRegistry.ID_RQ20_PUMA.equals(uav.specId());
			return expectedRecon == isRecon ? uav : null;
		}

		public List<UavClientEntity> modeSelectableActiveUavs() {
			boolean reconMode = MODE_RECON_ORBIT.equals(mode);
			List<UavClientEntity> out = new ArrayList<>();
			for (UavClientEntity uav : worldState.activeUavs()) {
				if (uav.teamId() != 1 || !isStrategicMissionUavSpec(uav.specId())) {
					continue;
				}
				boolean match = reconMode
					? UavAssetRegistry.ID_RQ20_PUMA.equals(uav.specId())
					: isStrikeMissionUavSpec(uav.specId());
				if (match) {
					out.add(uav);
				}
			}
			return out;
		}

		public List<UavClientEntity> strategicWorldUavs() {
			List<UavClientEntity> out = new ArrayList<>();
			for (UavClientEntity uav : worldState.activeUavs()) {
				if (uav.teamId() == 1 && isStrategicMissionUavSpec(uav.specId())) {
					out.add(uav);
				}
			}
			return out;
		}

		private boolean isUsableFriendlyLauncher(int launcherId) {
			if (launcherId <= 0) {
				return false;
			}
			Optional<UavLauncherClientState> opt = worldState.uavLauncher(launcherId);
			return opt.isEmpty()
				|| (opt.get().teamId() == 1 && opt.get().state() != UavLauncherClientState.STATE_DESPAWNED);
		}

		public void persistActiveLauncherPlan() {
			if (selectedLauncherId > 0 && plan != null && MODE_UAV_STRIKE.equals(mode)) {
				savePlanForLauncher(selectedLauncherId, plan);
			} else if (selectedLauncherId == LAUNCHER_ID_HAND_RQ20 && plan != null) {
				savedHandRq20Plan = plan.copy();
			}
		}

		private int resolveInitialLauncherId(int requestedId) {
			if (!MODE_UAV_STRIKE.equals(mode)) {
				return -1;
			}
			if (requestedId > 0) {
				return requestedId;
			}
			for (UavLauncherClientState l : worldState.uavLaunchers()) {
				if (l.teamId() == 1 && l.state() == UavLauncherClientState.STATE_ARMED) {
					return l.launcherId();
				}
			}
			for (UavLauncherClientState l : worldState.uavLaunchers()) {
				if (l.teamId() == 1 && l.state() != UavLauncherClientState.STATE_DESPAWNED) {
					return l.launcherId();
				}
			}
			return -1;
		}

		private int resolveInitialActiveUavId() {
			if (MODE_RECON_ORBIT.equals(mode)) {
				return findFirstFriendlyReconUavId();
			}
			if (selectedLauncherId <= 0) {
				return findFirstFriendlyStrikeUavId();
			}
			return -1;
		}

		private int findFirstFriendlyReconUavId() {
			return findFirstFriendlyUavId(UavAssetRegistry.ID_RQ20_PUMA);
		}

		private int findFirstFriendlyStrikeUavId() {
			int lancetId = findFirstFriendlyUavId(UavAssetRegistry.ID_LANCET_3);
			if (lancetId > 0) {
				return lancetId;
			}
			return findFirstFriendlyUavId(UavAssetRegistry.ID_SHAHED_136);
		}

		private int findFirstFriendlyUavId(String specFilter) {
			for (UavClientEntity uav : worldState.activeUavs()) {
				if (uav.teamId() == 1
					&& isStrategicMissionUavSpec(uav.specId())
					&& (specFilter == null || specFilter.equals(uav.specId()))) {
					return uav.uavId();
				}
			}
			return -1;
		}

		private void rebuildPlanForContext() {
			if (selectedLauncherId == LAUNCHER_ID_HAND_RQ20) {
				this.plan = savedHandRq20Plan != null
					? savedHandRq20Plan.copy()
					: new UavMissionPlan(UavAssetRegistry.ID_RQ20_PUMA);
				this.selectedWaypointIndex = this.plan.waypointCount() - 1;
				return;
			}
			if (MODE_RECON_ORBIT.equals(mode)) {
				UavClientEntity activePuma = selectedActiveUavId > 0
					? worldState.activeUav(selectedActiveUavId).orElse(null)
					: null;
				if (activePuma != null && UavAssetRegistry.ID_RQ20_PUMA.equals(activePuma.specId())) {
					UavMissionPlan p = new UavMissionPlan(UavAssetRegistry.ID_RQ20_PUMA);
					p.setOrbitRadiusM(activePuma.orbitRadiusM());
					for (UavWaypointEntry wp : activePuma.waypoints()) {
						p.addWaypoint(wp.x(), wp.z(), wp.cruiseAltM());
					}
					double[] t = activePuma.targetPos();
					if (t != null && (t[0] != 0.0 || t[1] != 0.0 || t[2] != 0.0)) {
						p.setTarget(t[0], t[1], t[2]);
					}
					this.plan = p;
				} else {
					this.plan = new UavMissionPlan(UavAssetRegistry.ID_RQ20_PUMA);
				}
				this.selectedWaypointIndex = this.plan.waypointCount() - 1;
				return;
			}

			String uavSpec = UavAssetRegistry.ID_SHAHED_136;
			if (selectedLauncherId > 0) {
				UavLauncherClientState launcher = worldState.uavLauncher(selectedLauncherId).orElse(null);
				if (launcher != null) {
					uavSpec = uavSpecForLauncherSpec(launcher.specId());
				}
				this.plan = getOrCreatePlanForLauncher(selectedLauncherId, uavSpec);
			} else if (selectedActiveUavId > 0) {
				UavClientEntity uav = worldState.activeUav(selectedActiveUavId).orElse(null);
				if (uav != null) {
					this.plan = planFromActiveUav(uav);
				} else {
					this.plan = new UavMissionPlan(uavSpec);
				}
			} else {
				this.plan = new UavMissionPlan(uavSpec);
			}
			this.selectedWaypointIndex = this.plan.waypointCount() - 1;
		}

		private UavMissionPlan planFromActiveUav(UavClientEntity uav) {
			UavMissionPlan p = new UavMissionPlan(uav.specId());
			p.setTerminalMode(uav.terminalMode());
			p.setOrbitRadiusM(uav.orbitRadiusM());
			for (UavWaypointEntry wp : uav.waypoints()) {
				p.addWaypoint(wp.x(), wp.z(), wp.cruiseAltM());
			}
			double[] t = uav.targetPos();
			if (t != null && (t[0] != 0.0 || t[1] != 0.0 || t[2] != 0.0)) {
				p.setTarget(t[0], t[1], t[2]);
			}
			return p;
		}

		private PickedMarker hitTestMarker(double mouseX, double mouseY) {
			if (!strategicCamera.hasValidMatrices()) {
				return null;
			}
			double bestDist = MARKER_HIT_RADIUS_PX;
			PickedMarker best = null;
			List<UavWaypointEntry> wps = plan.waypoints();
			for (int i = 0; i < wps.size(); i++) {
				UavWaypointEntry wp = wps.get(i);
				double gy = sampleGroundY(wp.x(), wp.z(), refGroundY);
				double dSky = projectedDistancePx(wp.x(), gy + wp.cruiseAltM(), wp.z(), mouseX, mouseY);
				double dGnd = projectedDistancePx(wp.x(), gy, wp.z(), mouseX, mouseY);
				double d = Math.min(dSky, dGnd);
				if (d <= bestDist) {
					bestDist = d;
					best = new PickedMarker(false, i);
				}
			}
			double[] t = plan.targetPos();
			if (t != null) {
				double gy = sampleGroundY(t[0], t[2], t[1]);
				double dSky = projectedDistancePx(t[0], gy + plan.defaultCruiseAltM(), t[2], mouseX, mouseY);
				double dGnd = projectedDistancePx(t[0], gy, t[2], mouseX, mouseY);
				double d = Math.min(dSky, dGnd);
				if (d <= bestDist) {
					best = new PickedMarker(true, -1);
				}
			}
			return best;
		}

		private double projectedDistancePx(double wx, double wy, double wz, double mouseX, double mouseY) {
			float[] sc = strategicCamera.projectWorldToGui(wx, wy, wz);
			if (sc == null) {
				return Double.POSITIVE_INFINITY;
			}
			return Math.hypot(sc[0] - mouseX, sc[1] - mouseY);
		}

		double sampleGroundY(double wx, double wz, double fallback) {
			CellSample sample = tileCache.sampleCell(wx, wz);
			if (sample.loaded()) {
				return sample.topY() + 1.0;
			}
			return Double.isFinite(fallback) ? fallback : refGroundY;
		}
	}

	// ---- Screen Instance State ----

	private final MissionController controller;
	private final int initialLauncherId;
	private final List<PanelButton> panelButtons = new ArrayList<>();
	private int barX0;
	private int barY0;
	private int barX1;
	private int barY1;
	private boolean suppressCloseDeactivate;

	public UavMissionScreen(int launcherId, String mode) {
		super(Component.literal("Планшет БПЛА"));
		this.initialLauncherId = launcherId;
		this.controller = new MissionController(
			Sector0ClientMod.worldState(),
			Sector0ClientMod.satelliteTileCache(),
			Sector0Network::send,
			ArtilleryStrategicCamera.shared(),
			launcherId,
			mode,
			UavMissionScreen::localPlayerCarriesRq20Puma
		);
	}

	static boolean localPlayerCarriesRq20Puma() {
		if (Sector0ClientMod.isLocalPumaDepletedOfBattery()) {
			return false;
		}
		Minecraft mc = Minecraft.getInstance();
		LocalPlayer player = mc != null ? mc.player : null;
		if (player == null) {
			return false;
		}
		if (EquipmentAssetRegistry.ID_RQ20_PUMA.equals(EquipmentAssetRegistry.resolveHeldItemId(player.getMainHandItem()).orElse(null))
			|| EquipmentAssetRegistry.ID_RQ20_PUMA.equals(EquipmentAssetRegistry.resolveHeldItemId(player.getOffhandItem()).orElse(null))) {
			return true;
		}
		var inv = player.getInventory();
		int size = inv.getContainerSize();
		for (int i = 0; i < size; i++) {
			if (EquipmentAssetRegistry.ID_RQ20_PUMA.equals(EquipmentAssetRegistry.resolveHeldItemId(inv.getItem(i)).orElse(null))) {
				return true;
			}
		}
		return false;
	}

	// ---- Public Static Helpers & Plan Persistence (Shared with Task 12 UavLauncherControlScreen) ----

	public static boolean isStrategicMissionUavSpec(String specId) {
		return UavAssetRegistry.ID_SHAHED_136.equals(specId)
			|| UavAssetRegistry.ID_LANCET_3.equals(specId)
			|| UavAssetRegistry.ID_RQ20_PUMA.equals(specId);
	}

	public static boolean isStrikeMissionUavSpec(String specId) {
		return UavAssetRegistry.ID_SHAHED_136.equals(specId)
			|| UavAssetRegistry.ID_LANCET_3.equals(specId);
	}

	public static String strategicChipLabel(UavClientEntity uav) {
		if (uav == null || !isStrategicMissionUavSpec(uav.specId())) {
			return null;
		}
		return profileForSpec(uav.specId()).displayName() + " #" + uav.uavId();
	}

	public static String uavSpecForLauncherSpec(String launcherSpecId) {
		if (UavAssetRegistry.ID_LANCET_3_CATAPULT.equals(launcherSpecId)) {
			return UavAssetRegistry.ID_LANCET_3;
		}
		return UavAssetRegistry.ID_SHAHED_136;
	}

	public static UavProfile profileForSpec(String uavSpecId) {
		if (UavAssetRegistry.ID_LANCET_3.equals(uavSpecId)) {
			return PROFILE_LANCET_3;
		}
		if (UavAssetRegistry.ID_RQ20_PUMA.equals(uavSpecId)) {
			return PROFILE_RQ20_PUMA;
		}
		return PROFILE_SHAHED_136;
	}

	public static UavMissionPlan getOrCreatePlanForLauncher(int launcherId, String uavSpecId) {
		String normalized = normalizeSpecId(uavSpecId);
		if (launcherId <= 0) {
			return new UavMissionPlan(normalized);
		}
		UavMissionPlan existing = SAVED_LAUNCHER_PLANS.get(launcherId);
		if (existing != null && normalized.equals(existing.uavSpecId())) {
			return existing.copy();
		}
		UavMissionPlan created = new UavMissionPlan(normalized);
		SAVED_LAUNCHER_PLANS.put(launcherId, created.copy());
		return created;
	}

	public static UavMissionPlan savedPlanForLauncher(int launcherId) {
		if (launcherId <= 0) {
			return null;
		}
		UavMissionPlan saved = SAVED_LAUNCHER_PLANS.get(launcherId);
		return saved != null ? saved.copy() : null;
	}

	public static void savePlanForLauncher(int launcherId, UavMissionPlan plan) {
		if (launcherId > 0 && plan != null) {
			SAVED_LAUNCHER_PLANS.put(launcherId, plan.copy());
		}
	}

	public static void clearSavedPlanForLauncher(int launcherId) {
		SAVED_LAUNCHER_PLANS.remove(launcherId);
	}

	public static void clearAllSavedPlans() {
		SAVED_LAUNCHER_PLANS.clear();
	}

	private static String normalizeSpecId(String specId) {
		if (UavAssetRegistry.ID_LANCET_3.equals(specId)) {
			return UavAssetRegistry.ID_LANCET_3;
		}
		if (UavAssetRegistry.ID_RQ20_PUMA.equals(specId)) {
			return UavAssetRegistry.ID_RQ20_PUMA;
		}
		return UavAssetRegistry.ID_SHAHED_136;
	}

	// ---- Minecraft Screen Lifecycle ----

	@Override
	protected void init() {
		if (!controller.strategicCamera().isActive()) {
			double[] origin = resolveDefaultOrigin();
			controller.activateStrategicCamera(origin[0], origin[1], origin[2]);
		} else {
			controller.syncStrategicOverlay();
		}
	}

	@Override
	public boolean isPauseScreen() {
		return false;
	}

	@Override
	public void extractBackground(GuiGraphicsExtractor gfx) {
		// Pure NO-OP: crystal-clear live 3D Minecraft terrain via ArtilleryStrategicCamera!
	}

	@Override
	public void tick() {
		if (this.minecraft == null || this.minecraft.player == null) {
			onClose();
			return;
		}
		int localId = this.minecraft.player.getId();
		boolean alive = !controller.worldState().isEntityDead(localId)
			&& controller.worldState().localMedical(localId)
				.map(m -> m.lifeState() == LifeStateKind.ALIVE)
				.orElse(true)
			&& controller.worldState().localDetailedMedical()
				.filter(d -> d.entityId() == localId)
				.map(d -> d.lifeState() == LifeStateKind.ALIVE)
				.orElse(true);
		if (!alive) {
			onClose();
			return;
		}
		if (!controller.strategicCamera().isActive()) {
			double[] origin = resolveDefaultOrigin();
			controller.activateStrategicCamera(origin[0], origin[1], origin[2]);
		}

		double fwd = (InputConstants.isKeyDown(InputConstants.KEY_W) ? 1.0 : 0.0)
			- (InputConstants.isKeyDown(InputConstants.KEY_S) ? 1.0 : 0.0);
		double right = (InputConstants.isKeyDown(InputConstants.KEY_D) ? 1.0 : 0.0)
			- (InputConstants.isKeyDown(InputConstants.KEY_A) ? 1.0 : 0.0);
		if (fwd != 0.0 || right != 0.0) {
			controller.strategicCamera().panByKeyboard(fwd, right, 0.05);
		}

		double focusGroundY = ArtilleryWorldOverlayRenderer.sampleWorldSurfaceY(
			this.minecraft.level,
			controller.tileCache(),
			controller.strategicCamera().focusX(),
			controller.strategicCamera().focusZ(),
			controller.refGroundY()
		) - 0.08;
		controller.strategicCamera().setFocusGroundY(focusGroundY);
		controller.strategicCamera().syncStrategicViewCenter();
		controller.reconcileSelection();
		controller.syncStrategicOverlay();
	}

	@Override
	public void extractRenderState(GuiGraphicsExtractor gfx) {
		panelButtons.clear();
		renderProjectedWorldMarkers(gfx);
		int leftChipsRight = renderSelectorChips(gfx);
		renderTopTelemetryAndWarnings(gfx, leftChipsRight);
		renderBottomControlBar(gfx);
		drawAllButtons(gfx);
		renderCursorCrosshair(gfx);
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
			if (isOverBottomBar(mx, my)) {
				return true;
			}
		}
		int btn = resolveButton(event);
		boolean shiftDown = isShiftDown();
		double[] picked = (btn == 0) ? pickLiveWorldUnder(mx, my) : null;
		if (controller.onWorldMouseClicked(btn, mx, my, picked, shiftDown)) {
			return true;
		}
		return super.mouseClicked(event, isDoubleClick);
	}

	@Override
	public boolean mouseDragged(MouseButtonEvent event, double dragX, double dragY) {
		double mx = event.x();
		double my = event.y();
		int btn = resolveButton(event);
		boolean shiftDown = isShiftDown();
		double[] picked = (btn == 0 && controller.isDraggingMarker()) ? pickLiveWorldUnder(mx, my) : null;
		if (controller.onWorldMouseDragged(btn, mx, my, dragX, dragY, picked, shiftDown, this.height)) {
			return true;
		}
		return super.mouseDragged(event, dragX, dragY);
	}

	@Override
	public boolean mouseReleased(MouseButtonEvent event) {
		if (controller.onWorldMouseReleased(resolveButton(event), event.x(), event.y())) {
			return true;
		}
		return super.mouseReleased(event);
	}

	@Override
	public boolean mouseScrolled(double mouseX, double mouseY, double scrollX, double scrollY) {
		double delta = scrollY != 0.0 ? scrollY : -scrollX;
		if (controller.onMouseScrolled(delta, isAltDown(), isShiftDown())) {
			return true;
		}
		return super.mouseScrolled(mouseX, mouseY, scrollX, scrollY);
	}

	@Override
	public boolean keyPressed(KeyEvent event) {
		int key = event.key();
		if (key == InputConstants.KEY_P || event.isEscape()) {
			onClose();
			return true;
		}
		if (key == InputConstants.KEY_I) {
			if (controller.takeControlOfActiveUav()) {
				suppressCloseDeactivate = true;
				if (this.minecraft != null) {
					this.minecraft.gui.setScreen(null);
				}
				return true;
			}
		}
		if (controller.onKeyPressed(key)) {
			return true;
		}
		return super.keyPressed(event);
	}

	@Override
	public void onClose() {
		if (!suppressCloseDeactivate) {
			controller.deactivateStrategicCamera();
		}
		if (this.minecraft != null) {
			this.minecraft.gui.setScreen(null);
		}
	}

	@Override
	public void removed() {
		if (!suppressCloseDeactivate) {
			controller.deactivateStrategicCamera();
		}
		super.removed();
	}

	// ---- HUD Projections, Banners & Bottom Bar ----

	private void renderProjectedWorldMarkers(GuiGraphicsExtractor gfx) {
		ArtilleryStrategicCamera cam = controller.strategicCamera();
		if (!cam.hasValidMatrices()) {
			return;
		}
		UavMissionPlan plan = controller.plan();
		double[] originPos = controller.currentOriginPos();
		List<SharpTurnWarning> sharpWarnings = plan.detectSharpTurns(originPos);

		// 1. Friendly launchers in world.
		for (UavLauncherClientState launcher : controller.worldState().uavLaunchers()) {
			if (launcher.teamId() != 1 || launcher.state() == UavLauncherClientState.STATE_DESPAWNED) {
				continue;
			}
			double[] p = launcher.pos();
			double gy = ArtilleryWorldOverlayRenderer.sampleWorldSurfaceY(
				this.minecraft != null ? this.minecraft.level : null, controller.tileCache(), p[0], p[2], p[1]
			);
			float[] sc = cam.projectWorldToGui(p[0], gy + 9.0, p[2]);
			if (!isOnScreenBadge(sc)) {
				continue;
			}
			boolean sel = launcher.launcherId() == controller.selectedLauncherId();
			int col = switch (launcher.state()) {
				case UavLauncherClientState.STATE_ARMED -> sel ? COL_READY : 0xFF7BE88C;
				case UavLauncherClientState.STATE_EMPTY -> COL_DANGER;
				default -> COL_WARN;
			};
			String lbl = "ПУ #" + launcher.launcherId() + (sel ? " ★" : "");
			drawWorldTag(gfx, Math.round(sc[0]), Math.round(sc[1]), lbl, col, sel);
		}

		// 2. Waypoints WP1..WPn & sharp-turn alert tags.
		List<UavWaypointEntry> wps = plan.waypoints();
		for (int i = 0; i < wps.size(); i++) {
			UavWaypointEntry wp = wps.get(i);
			double gy = ArtilleryWorldOverlayRenderer.sampleWorldSurfaceY(
				this.minecraft != null ? this.minecraft.level : null, controller.tileCache(), wp.x(), wp.z(), controller.refGroundY()
			);
			float[] sc = cam.projectWorldToGui(wp.x(), gy + wp.cruiseAltM(), wp.z());
			if (!isOnScreenBadge(sc)) {
				continue;
			}
			SharpTurnWarning warn = findSharpTurn(sharpWarnings, i);
			boolean selected = i == controller.selectedWaypointIndex();
			int col = warn != null ? COL_WARN : (selected ? COL_ACCENT : COL_READY);
			String label = "WP" + (i + 1) + " " + Math.round(wp.cruiseAltM()) + "м"
				+ (warn != null ? String.format(Locale.ROOT, " ⚠%.0f°", warn.interiorAngleDeg()) : "");
			drawWorldTag(gfx, Math.round(sc[0]), Math.round(sc[1]), label, col, selected || warn != null);
		}

		// 3. Target pin.
		double[] tgt = plan.targetPos();
		if (tgt != null) {
			double tgy = ArtilleryWorldOverlayRenderer.sampleWorldSurfaceY(
				this.minecraft != null ? this.minecraft.level : null, controller.tileCache(), tgt[0], tgt[2], tgt[1]
			);
			double markerY = plan.terminalMode() == TERMINAL_LOITER_ORBIT
				? (tgy + plan.defaultCruiseAltM())
				: (tgy + 4.0);
			float[] sc = cam.projectWorldToGui(tgt[0], markerY, tgt[2]);
			if (isOnScreenBadge(sc)) {
				String tLabel = plan.terminalMode() == TERMINAL_LOITER_ORBIT
					? String.format(Locale.ROOT, "ОРБИТА R%.0fм", plan.orbitRadiusM())
					: String.format(Locale.ROOT, "ЦЕЛЬ %.0f°", plan.diveAngleDeg());
				int tCol = plan.terminalMode() == TERMINAL_LOITER_ORBIT ? COL_WARN : COL_DANGER;
				drawWorldTag(gfx, Math.round(sc[0]), Math.round(sc[1]), tLabel, tCol, true);
			}
		}

		// 4. Active friendly strategic airborne UAVs (never misclassify/control quadrotors fpv_quad_10 / mavic_3t!).
		long frameNs = System.nanoTime();
		for (UavClientEntity uav : controller.strategicWorldUavs()) {
			String lbl = strategicChipLabel(uav);
			if (lbl == null) {
				continue;
			}
			double[] pos = ArtilleryWorldOverlayRenderer.resolveUavPosAtFrameNs(uav, frameNs);
			float[] sc = cam.projectWorldToGui(pos[0], pos[1] + 2.0, pos[2]);
			if (!isOnScreenBadge(sc)) {
				continue;
			}
			boolean sel = uav.uavId() == controller.selectedActiveUavId();
			int kind = UavAssetRegistry.ID_RQ20_PUMA.equals(uav.specId())
				? ArtilleryMapScreen.UNIT_KIND_RECON_UAV
				: ArtilleryMapScreen.UNIT_KIND_LOITERING_UAV;
			int col = sel ? COL_WARN : (kind == ArtilleryMapScreen.UNIT_KIND_RECON_UAV ? COL_ACCENT : COL_READY);
			int bx = Math.round(sc[0]);
			int by = Math.round(sc[1]);
			ArtilleryMapScreen.drawTacticalBlipIcon(gfx, bx, by, kind, col);
			gfx.text(this.font, lbl, bx + 6, by - 4, col, true);
		}

		// 5. Friendly active EW jammer domes.
		for (EwJammerEntry j : Sector0ClientMod.radioClientState().jammers()) {
			if (j.teamId() != 1 || !j.active() || j.justDestroyed() || j.hpRatio() <= 0.0f) {
				continue;
			}
			double[] p = j.pos();
			double gy = ArtilleryWorldOverlayRenderer.sampleWorldSurfaceY(
				this.minecraft != null ? this.minecraft.level : null, controller.tileCache(), p[0], p[2], p[1]
			);
			float[] sc = cam.projectWorldToGui(p[0], gy + 12.0, p[2]);
			if (!isOnScreenBadge(sc)) {
				continue;
			}
			int bx = Math.round(sc[0]);
			int by = Math.round(sc[1]);
			ArtilleryMapScreen.drawTacticalBlipIcon(gfx, bx, by, ArtilleryMapScreen.UNIT_KIND_EW_JAMMER, COL_EW_DOME);
			gfx.text(this.font, String.format(Locale.ROOT, "РЭБ R%.0fм", j.radiusM()), bx + 6, by - 4, COL_EW_DOME, true);
		}

		// 6. Strict anti-radar TacticalMapSnapshot blips & laser spots.
		TacticalMapSnapshot snap = controller.worldState().latestTacticalMapSnapshot().orElse(null);
		if (snap != null) {
			for (MapBlip blip : snap.blips()) {
				boolean friendly = blip.team() == 1;
				if (!friendly && blip.remainingS() <= 0.0f) {
					continue;
				}
				double wy = Double.isFinite(blip.pos()[1])
					? blip.pos()[1] + 3.0
					: controller.sampleGroundY(blip.pos()[0], blip.pos()[2], controller.refGroundY()) + 3.0;
				float[] sc = cam.projectWorldToGui(blip.pos()[0], wy, blip.pos()[2]);
				if (!isOnScreenBadge(sc)) {
					continue;
				}
				int bx = Math.round(sc[0]);
				int by = Math.round(sc[1]);
				int col = !friendly
					? COL_DANGER
					: (blip.unitKind() == ArtilleryMapScreen.UNIT_KIND_EW_JAMMER ? COL_EW_DOME : COL_ACCENT);
				String tag = friendly
					? ArtilleryMapScreen.unitKindLabel(blip.unitKind())
					: String.format(Locale.ROOT, "%s %.1fс", ArtilleryMapScreen.unitKindLabel(blip.unitKind()), blip.remainingS());
				ArtilleryMapScreen.drawTacticalBlipIcon(gfx, bx, by, blip.unitKind(), col);
				gfx.text(this.font, tag, bx + 6, by - 4, col, true);
			}
			for (LaserSpotBlip laser : snap.laserSpots()) {
				if (laser.remainingS() <= 0.0f) {
					continue;
				}
				float[] sc = cam.projectWorldToGui(laser.pos()[0], laser.pos()[1] + 2.5, laser.pos()[2]);
				if (!isOnScreenBadge(sc)) {
					continue;
				}
				gfx.text(
					this.font,
					String.format(Locale.ROOT, "ЛАЗЕР %.0fс", laser.remainingS()),
					Math.round(sc[0]) + 6, Math.round(sc[1]) - 4, 0xFFFFE048, true
				);
			}
		}
	}

	private void renderTopTelemetryAndWarnings(GuiGraphicsExtractor gfx, int leftChipsRight) {
		UavMissionPlan plan = controller.plan();
		UavProfile prof = plan.profile();
		String modeTag = MODE_RECON_ORBIT.equals(controller.mode()) ? "РАЗВЕДКА" : "УДАРНЫЙ";
		String termTag = plan.terminalMode() == TERMINAL_LOITER_ORBIT
			? String.format(Locale.ROOT, "ОРБИТА R%.0fм", plan.orbitRadiusM())
			: String.format(Locale.ROOT, "ПИКИРОВАНИЕ %.0f°", plan.diveAngleDeg());
		String topText = String.format(
			Locale.ROOT,
			"%s · %s · WP %d/%d · Hкр %.0fм [Q/E] · %s · КАМ %.0fм",
			modeTag, prof.displayName().toUpperCase(Locale.ROOT),
			plan.waypointCount(), prof.maxWaypoints(),
			plan.defaultCruiseAltM(), termTag,
			controller.strategicCamera().altitudeM()
		);
		int tw = Math.min(this.width - 16, this.font.width(topText) + 14);
		int tx = (this.width - tw) / 2;
		int ty = 6;
		gfx.fill(tx, ty, tx + tw, ty + 14, COL_BG_BAR);
		gfx.outline(tx, ty, tw, 14, COL_BORDER);
		gfx.centeredText(this.font, trimToWidth(topText, tw - 8), this.width / 2, ty + 3, COL_TEXT_BRIGHT);

		int nextY = ty + 17;

		// Yellow sharp-turn (<45 deg) geometry warning banner (clamped strictly right of left selector chips).
		List<SharpTurnWarning> warnings = plan.detectSharpTurns(controller.currentOriginPos());
		if (!warnings.isEmpty()) {
			StringBuilder sb = new StringBuilder("⚠ ОСТРЫЙ ПОВОРОТ <45°: ");
			for (int i = 0; i < warnings.size(); i++) {
				if (i > 0) sb.append(", ");
				SharpTurnWarning w = warnings.get(i);
				sb.append("WP").append(w.waypointIndex() + 1)
					.append(String.format(Locale.ROOT, " (%.0f°)", w.interiorAngleDeg()));
			}
			BannerRect rect = computeWarningBannerRect(this.width, leftChipsRight, this.font.width(sb.toString()) + 14);
			String warn = trimToWidth(sb.toString(), rect.w() - 8);
			gfx.fill(rect.x(), nextY, rect.x() + rect.w(), nextY + 13, 0xDF423206);
			gfx.outline(rect.x(), nextY, rect.w(), 13, COL_WARN);
			gfx.centeredText(this.font, warn, rect.x() + rect.w() / 2, nextY + 3, 0xFFFFEB99);
			nextY += 16;
		}

		// Launcher distance advisory banner if selected armed launcher is beyond 25 m deck link.
		UavLauncherClientState launcher = controller.activeArmedLauncher();
		if (launcher != null && MODE_UAV_STRIKE.equals(controller.mode()) && this.minecraft != null && this.minecraft.player != null) {
			double[] lp = launcher.pos();
			double dist = Math.hypot(lp[0] - this.minecraft.player.getX(), lp[2] - this.minecraft.player.getZ());
			if (dist > LAUNCHER_REMOTE_RANGE_M) {
				String dWarn = String.format(
					Locale.ROOT, "ПУ #%d: ДИСТ. %.0fм > %.0fм — ПОДОЙДИТЕ БЛИЖЕ ДЛЯ ПУСКА",
					launcher.launcherId(), dist, LAUNCHER_REMOTE_RANGE_M
				);
				BannerRect rect = computeWarningBannerRect(this.width, leftChipsRight, this.font.width(dWarn) + 14);
				gfx.fill(rect.x(), nextY, rect.x() + rect.w(), nextY + 13, 0xD83E1010);
				gfx.outline(rect.x(), nextY, rect.w(), 13, COL_DANGER);
				gfx.centeredText(this.font, trimToWidth(dWarn, rect.w() - 8), rect.x() + rect.w() / 2, nextY + 3, 0xFFFFB8B8);
				nextY += 16;
			}
		}

		if (this.minecraft != null && !controller.strategicCamera().isCenterAreaLoaded(this.minecraft.level)) {
			String loadText = "Загрузка сектора...";
			BannerRect rect = computeWarningBannerRect(this.width, leftChipsRight, this.font.width(loadText) + 14);
			gfx.fill(rect.x(), nextY, rect.x() + rect.w(), nextY + 13, COL_BG_BAR);
			gfx.outline(rect.x(), nextY, rect.w(), 13, COL_WARN);
			gfx.centeredText(this.font, trimToWidth(loadText, rect.w() - 8), rect.x() + rect.w() / 2, nextY + 3, COL_WARN);
		}
	}

	private int renderSelectorChips(GuiGraphicsExtractor gfx) {
		int curY = SELECTOR_CHIP_START_Y;
		int curX = SELECTOR_CHIP_X;
		int maxRight = 0;

		if (controller.carriesRq20Puma() && curY + 16 <= this.height - BOTTOM_BAR_HEIGHT_PX - 16) {
			boolean sel = controller.isHandLaunchRq20Selected();
			int w = Math.min(SELECTOR_CHIP_MAX_W, this.font.width(CHIP_LABEL_RQ20_HAND_LAUNCH) + 10);
			panelButtons.add(new PanelButton(
				"hand_rq20", curX, curY, w, 15, CHIP_LABEL_RQ20_HAND_LAUNCH, sel, true, COL_READY,
				controller::selectHandLaunchRq20
			));
			maxRight = Math.max(maxRight, curX + w);
			curY += 18;
		}
		for (UavLauncherClientState launcher : controller.worldState().uavLaunchers()) {
			if (launcher.teamId() != 1 || launcher.state() == UavLauncherClientState.STATE_DESPAWNED) {
				continue;
			}
			boolean sel = launcher.launcherId() == controller.selectedLauncherId();
			String lbl = "ПУ #" + launcher.launcherId() + " (" + profileForSpec(uavSpecForLauncherSpec(launcher.specId())).displayName() + ")";
			int w = Math.min(SELECTOR_CHIP_MAX_W, this.font.width(lbl) + 10);
			if (curY + 16 > this.height - BOTTOM_BAR_HEIGHT_PX - 16) {
				break;
			}
			int accent = launcher.state() == UavLauncherClientState.STATE_ARMED ? COL_READY : COL_WARN;
			panelButtons.add(new PanelButton(
				"l_" + launcher.launcherId(), curX, curY, w, 15, lbl, sel, true, accent,
				() -> controller.selectLauncher(launcher.launcherId())
			));
			maxRight = Math.max(maxRight, curX + w);
			curY += 18;
		}
		for (UavClientEntity uav : controller.modeSelectableActiveUavs()) {
			String lbl = strategicChipLabel(uav);
			if (lbl == null) {
				continue;
			}
			boolean sel = uav.uavId() == controller.selectedActiveUavId();
			int w = Math.min(SELECTOR_CHIP_MAX_W, this.font.width(lbl) + 10);
			if (curY + 16 > this.height - BOTTOM_BAR_HEIGHT_PX - 16) {
				break;
			}
			panelButtons.add(new PanelButton(
				"u_" + uav.uavId(), curX, curY, w, 15, lbl, sel, true, COL_ACCENT,
				() -> controller.selectActiveUav(uav.uavId())
			));
			maxRight = Math.max(maxRight, curX + w);
			curY += 18;
		}
		return maxRight;
	}

	public static List<BottomButtonSpec> buildBottomControlButtonSpecs(
		MissionController controller,
		int initialLauncherId
	) {
		UavMissionPlan plan = controller.plan();
		UavProfile prof = plan.profile();
		List<BottomButtonSpec> specs = new ArrayList<>(8);

		// 1) In-flight RQ-20 Puma: strictly 3 live action buttons (zero dead pre-launch/strike controls).
		if (controller.isActiveRq20PumaSelected()) {
			boolean canRetarget = controller.canExecutePrimaryAction();
			specs.add(new BottomButtonSpec("take_cam", "[КАМЕРА (I)]", false, controller.canTakeControlOfActiveUav(), COL_ACCENT));
			specs.add(new BottomButtonSpec("exec", "[ПЕРЕНЕСТИ ОРБИТУ]", canRetarget, canRetarget, COL_READY));
			specs.add(new BottomButtonSpec("rth", "[ДОМОЙ / RTH]", false, controller.canSendRthCommand(), COL_WARN));
			return specs;
		}

		// 2) Pre-launch RQ-20 Puma: compact orbit-centric bar without redundant mode/target toggles.
		if (controller.isHandLaunchRq20Selected()) {
			if (initialLauncherId > 0) {
				specs.add(new BottomButtonSpec("deck", "◀ ПУЛЬТ", false, true, COL_ACCENT));
			}
			specs.add(new BottomButtonSpec("alt_down", "-10м [Q]", false, plan.defaultCruiseAltM() > prof.minAltM() + 0.1f, 0));
			specs.add(new BottomButtonSpec("alt_up", "+10м [E]", false, plan.defaultCruiseAltM() < prof.maxAltM() - 0.1f, 0));
			specs.add(new BottomButtonSpec("orbit_r", String.format(Locale.ROOT, "R=%.0fм", plan.orbitRadiusM()), true, true, COL_ACCENT));
			boolean canLaunch = controller.canExecutePrimaryAction();
			specs.add(new BottomButtonSpec("exec", "[Space] ЗАПУСТИТЬ RQ-20", canLaunch, canLaunch, COL_READY));
			specs.add(new BottomButtonSpec("clear", "[СБРОС]", false, plan.hasAnyRoutePoint(), 0));
			return specs;
		}

		// 3) Strike airframes (Shahed-136, Lancet-3) & fallback mode.
		if (initialLauncherId > 0) {
			specs.add(new BottomButtonSpec("deck", "◀ ПУЛЬТ", false, true, COL_ACCENT));
		}

		boolean recon = MODE_RECON_ORBIT.equals(controller.mode());
		specs.add(new BottomButtonSpec("mode", recon ? "РЕЖИМ: РАЗВЕД." : "РЕЖИМ: УДАР", recon, true, 0));
		specs.add(new BottomButtonSpec("alt_down", "-10м [Q]", false, plan.defaultCruiseAltM() > prof.minAltM() + 0.1f, 0));
		specs.add(new BottomButtonSpec("alt_up", "+10м [E]", false, plan.defaultCruiseAltM() < prof.maxAltM() - 0.1f, 0));

		if (prof.supportsDirectDive()) {
			boolean loiter = plan.terminalMode() == TERMINAL_LOITER_ORBIT;
			specs.add(new BottomButtonSpec(
				"terminal",
				loiter ? "[Tab] ОРБИТА" : "[Tab] ПИКИРОВ.",
				loiter, true, loiter ? COL_WARN : 0
			));
		} else {
			specs.add(new BottomButtonSpec(
				"orbit_r",
				String.format(Locale.ROOT, "R=%.0fм", plan.orbitRadiusM()),
				true, true, COL_ACCENT
			));
		}

		specs.add(new BottomButtonSpec(
			"tgt_pin",
			controller.isPlaceTargetNext() ? "ЛКМ=ЦЕЛЬ!" : "[Shift] ЦЕЛЬ",
			controller.isPlaceTargetNext(), true, COL_DANGER
		));

		UavLauncherClientState armedLauncher = controller.activeArmedLauncher();
		UavClientEntity activeUav = controller.activeSelectedUav();
		boolean canExecute = controller.canExecutePrimaryAction();
		String execLbl = (armedLauncher != null && !recon)
			? "[Space] ПУСК"
			: "[Space] АТАКА СЕЙЧАС";
		specs.add(new BottomButtonSpec("exec", execLbl, canExecute, canExecute, COL_READY));

		if (activeUav != null && !UavAssetRegistry.ID_RQ20_PUMA.equals(activeUav.specId()) && plan.targetPos() != null) {
			specs.add(new BottomButtonSpec("retarget", "[НОВАЯ ЦЕЛЬ]", false, true, COL_WARN));
		}
		if (controller.canTakeControlOfActiveUav()) {
			specs.add(new BottomButtonSpec("take_cam", "[КАМЕРА (I)]", false, true, COL_ACCENT));
		}
		if (controller.canSendRthCommand()) {
			specs.add(new BottomButtonSpec("rth", "[ВОЗВРАТ / RTH]", false, true, COL_WARN));
		}
		specs.add(new BottomButtonSpec("clear", "[СБРОС]", false, plan.hasAnyRoutePoint(), 0));
		return specs;
	}

	public static String resolveBottomHint(MissionController controller) {
		if (controller.isRq20PumaSelected()) {
			return HINT_RQ20_PUMA;
		}
		return !controller.plan().hasAnyRoutePoint()
			? "ЛКМ +WP · Shift+ЛКМ ЦЕЛЬ · ПКМ по точке=удалить · ПКМ drag=поворот · Alt+Колесо=H точки"
			: "Перетащите WP/TGT ЛКМ · Alt+Колесо — высота WP · Q/E — базовая H · P/Esc — закрыть";
	}

	private Runnable resolveBottomButtonAction(String id) {
		UavMissionPlan plan = controller.plan();
		UavProfile prof = plan.profile();
		return switch (id) {
			case "deck" -> () -> {
				controller.persistActiveLauncherPlan();
				controller.strategicCamera().deactivate();
				suppressCloseDeactivate = true;
				if (this.minecraft != null) {
					this.minecraft.gui.setScreen(null);
				}
				Sector0ClientMod.openUavLauncherControlScreen(initialLauncherId);
			};
			case "mode" -> controller::toggleMode;
			case "alt_down" -> () -> controller.onKeyPressed(InputConstants.KEY_Q);
			case "alt_up" -> () -> controller.onKeyPressed(InputConstants.KEY_E);
			case "terminal" -> () -> controller.onKeyPressed(InputConstants.KEY_TAB);
			case "orbit_r" -> () -> {
				float next = plan.orbitRadiusM() + 20.0f;
				if (next > prof.maxOrbitRadiusM() + 0.1f) {
					next = prof.minOrbitRadiusM();
				}
				plan.setOrbitRadiusM(next);
				controller.syncStrategicOverlay();
			};
			case "tgt_pin" -> controller::togglePlaceTargetNext;
			case "exec" -> controller::executePrimaryAction;
			case "retarget" -> controller::sendRetargetCommand;
			case "take_cam" -> () -> {
				if (controller.takeControlOfActiveUav()) {
					suppressCloseDeactivate = true;
					if (this.minecraft != null) {
						this.minecraft.gui.setScreen(null);
					}
				}
			};
			case "rth" -> controller::sendRthCommand;
			case "clear" -> () -> {
				plan.clearRoute();
				controller.syncStrategicOverlay();
			};
			default -> () -> {};
		};
	}

	private void renderBottomControlBar(GuiGraphicsExtractor gfx) {
		List<BottomButtonSpec> specs = buildBottomControlButtonSpecs(controller, initialLauncherId);

		int gap = 4;
		int padX = 6;
		int btnH = 22;
		int[] widths = new int[specs.size()];
		int totalBtnW = 0;
		for (int i = 0; i < specs.size(); i++) {
			widths[i] = Math.max(40, this.font.width(specs.get(i).label()) + 10);
			totalBtnW += widths[i];
		}
		totalBtnW += gap * Math.max(0, specs.size() - 1);
		int maxBarW = Math.max(220, this.width - 12);
		int barW = Math.min(maxBarW, totalBtnW + padX * 2);
		double shrink = totalBtnW > (barW - padX * 2) ? (double) (barW - padX * 2) / Math.max(1, totalBtnW) : 1.0;

		int bx0 = (this.width - barW) / 2;
		int by0 = this.height - BOTTOM_BAR_HEIGHT_PX - BOTTOM_BAR_MARGIN_PX;
		this.barX0 = bx0;
		this.barY0 = by0;
		this.barX1 = bx0 + barW;
		this.barY1 = by0 + BOTTOM_BAR_HEIGHT_PX;

		String hint = trimToWidth(resolveBottomHint(controller), this.width - 20);
		int hw = this.font.width(hint) + 10;
		int hx = (this.width - hw) / 2;
		int hy = by0 - 14;
		gfx.fill(hx, hy, hx + hw, hy + 11, 0x99060B10);
		gfx.centeredText(this.font, hint, this.width / 2, hy + 2, COL_TEXT_MUTED);

		gfx.fill(bx0, by0, bx0 + barW, by0 + BOTTOM_BAR_HEIGHT_PX, COL_BG_BAR);
		gfx.outline(bx0, by0, barW, BOTTOM_BAR_HEIGHT_PX, COL_BORDER);
		gfx.horizontalLine(bx0 + 1, bx0 + barW - 2, by0 + 1, withAlpha(COL_ACCENT, 0.45f));

		int curX = bx0 + padX;
		int btnY = by0 + (BOTTOM_BAR_HEIGHT_PX - btnH) / 2;
		for (int i = 0; i < specs.size(); i++) {
			BottomButtonSpec bs = specs.get(i);
			int w = (i == specs.size() - 1)
				? Math.max(24, (bx0 + barW - padX) - curX)
				: Math.max(24, (int) Math.floor(widths[i] * shrink));
			panelButtons.add(new PanelButton(
				bs.id(), curX, btnY, w, btnH, bs.label(), bs.active(), bs.enabled(), bs.accentOverride(),
				resolveBottomButtonAction(bs.id())
			));
			curX += w + gap;
		}
	}

	private void drawAllButtons(GuiGraphicsExtractor gfx) {
		int mx = gfx.mouseX();
		int my = gfx.mouseY();
		for (PanelButton btn : panelButtons) {
			boolean hovered = btn.enabled() && btn.contains(mx, my);
			int accent = btn.accentOverride() != 0 ? btn.accentOverride() : COL_ACCENT;
			int bg = !btn.enabled()
				? 0x77090E14
				: (btn.active() ? COL_BTN_ACTIVE : (hovered ? COL_BTN_HOVER : COL_BTN_BG));
			int border = !btn.enabled()
				? withAlpha(COL_BORDER, 0.35f)
				: (btn.active() || hovered ? accent : COL_BORDER);
			int textCol = !btn.enabled()
				? COL_TEXT_DIM
				: (btn.active() ? accent : COL_TEXT_BRIGHT);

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

	private void renderCursorCrosshair(GuiGraphicsExtractor gfx) {
		int mx = gfx.mouseX();
		int my = gfx.mouseY();
		if (isOverBottomBar(mx, my)) {
			return;
		}
		int col = controller.isPlaceTargetNext() || isShiftDown() ? COL_DANGER : COL_READY;
		gfx.horizontalLine(mx - 7, mx - 2, my, col);
		gfx.horizontalLine(mx + 2, mx + 7, my, col);
		gfx.verticalLine(mx, my - 7, my - 2, col);
		gfx.verticalLine(mx, my + 2, my + 7, col);

		double[] worldPt = pickLiveWorldUnder(mx, my);
		if (worldPt != null) {
			double[] origin = controller.currentOriginPos();
			String tag = origin != null
				? String.format(Locale.ROOT, "%.0fм · H%.0fм",
					Math.hypot(worldPt[0] - origin[0], worldPt[2] - origin[2]),
					controller.plan().defaultCruiseAltM())
				: String.format(Locale.ROOT, "%.0f, %.0f", worldPt[0], worldPt[2]);
			int bw = this.font.width(tag) + 8;
			int bx = Math.min(mx + 10, this.width - bw - 4);
			int by = Math.max(24, Math.min(my - 14, barY0 - 16));
			gfx.fill(bx, by, bx + bw, by + 12, 0xB8060B10);
			gfx.outline(bx, by, bw, 12, withAlpha(col, 0.78f));
			gfx.text(this.font, tag, bx + 4, by + 2, col, false);
		}
	}

	private void drawWorldTag(GuiGraphicsExtractor gfx, int cx, int cy, String label, int col, boolean highlight) {
		int w = this.font.width(label) + 8;
		int x = cx - w / 2;
		int y = cy - 6;
		gfx.fill(x, y, x + w, y + 12, highlight ? 0xD80A181D : 0xB0071014);
		gfx.outline(x, y, w, 12, col);
		gfx.centeredText(this.font, label, cx, y + 2, col);
	}

	private boolean isOnScreenBadge(float[] sc) {
		return sc != null && sc[0] >= 4 && sc[0] <= this.width - 4 && sc[1] >= 20 && sc[1] <= this.height - 44;
	}

	private static SharpTurnWarning findSharpTurn(List<SharpTurnWarning> warnings, int wpIdx) {
		for (SharpTurnWarning w : warnings) {
			if (w.waypointIndex() == wpIdx) {
				return w;
			}
		}
		return null;
	}

	private double[] resolveDefaultOrigin() {
		if (initialLauncherId > 0) {
			UavLauncherClientState launcher = controller.worldState().uavLauncher(initialLauncherId).orElse(null);
			if (launcher != null) {
				return launcher.pos();
			}
		}
		double[] cOrigin = controller.currentOriginPos();
		if (cOrigin != null) {
			return cOrigin;
		}
		if (this.minecraft != null && this.minecraft.player != null) {
			return new double[] {this.minecraft.player.getX(), this.minecraft.player.getY(), this.minecraft.player.getZ()};
		}
		return new double[] {0.0, SatelliteTileCache.DEFAULT_UNLOADED_Y, 0.0};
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
		ArtilleryStrategicCamera cam = controller.strategicCamera();
		Vec3 rayDir = cam.unprojectCursorRay(mouseX, mouseY);
		Vec3 camPos = new Vec3(cam.camX(), cam.camY(), cam.camZ());
		double[] hit = raycastMinecraftBlocks(camPos, rayDir);
		if (hit != null) {
			return hit;
		}
		return ArtilleryStrategicCamera.raymarchSatelliteTerrain(
			camPos.x, camPos.y, camPos.z,
			rayDir.x, rayDir.y, rayDir.z,
			controller.tileCache(),
			controller.refGroundY(),
			1800.0
		);
	}

	private boolean isOverBottomBar(double mx, double my) {
		return barX1 > barX0 && mx >= barX0 && mx <= barX1 && my >= barY0 && my <= barY1;
	}

	private boolean isShiftDown() {
		return this.minecraft != null && this.minecraft.hasShiftDown();
	}

	private static boolean isAltDown() {
		return InputConstants.isKeyDown(InputConstants.KEY_LALT) || InputConstants.isKeyDown(InputConstants.KEY_RALT);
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

	private static int withAlpha(int argb, float scale) {
		int a = Math.clamp(Math.round(((argb >>> 24) & 0xFF) * Math.clamp(scale, 0.0f, 1.0f)), 0, 255);
		return (a << 24) | (argb & 0x00FFFFFF);
	}
}

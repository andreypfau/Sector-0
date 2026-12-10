package com.sector0.client.map;

import com.sector0.client.map.SatelliteTileCache.CellSample;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Messages.IndirectSolution;
import com.sector0.client.protocol.Sector0Messages.MapBlip;
import com.sector0.client.protocol.Sector0Messages.StrategicViewCenter;
import com.sector0.client.protocol.Sector0Messages.TacticalMapSnapshot;
import com.sector0.client.protocol.Sector0Messages.UavWaypointEntry;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.VehicleClientEntity;
import java.util.ArrayList;
import java.util.List;
import java.util.Objects;
import java.util.Optional;
import java.util.function.BiPredicate;
import java.util.function.Consumer;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix4f;
import org.joml.Matrix4fc;
import org.joml.Vector3f;
import org.joml.Vector4f;

/**
 * Shared live 3D World-of-Tanks strategic artillery camera state, Reverse-Z unprojection /
 * world-to-GUI projection math, chunk-safe {@code SectionOcclusionGraph} clamping,
 * aim-bloom convergence state, and strict anti-radar visibility helpers.
 */
public final class ArtilleryStrategicCamera {
	public enum ViewMode {
		/** High tilted overhead view (58 deg pitch, 24..115 m altitude, North-up yaw 180 deg). */
		STRATEGIC,
		/** Lower oblique ballistic view (32..38 deg pitch, aligned along gun-to-cursor azimuth). */
		TRAJECTORY
	}

	/**
	 * Resolved world-space camera pose applied by {@code CameraMixin}.
	 */
	public record CameraPose(
		double x,
		double y,
		double z,
		float yawDeg,
		float pitchDeg,
		boolean liftedAboveMaxSection
	) {
	}

	/**
	 * Persisted unfired fire-mission plan keyed by {@code (vehicleId, specId)} across map close/reopen.
	 */
	public record SavedTargetPlan(
		int vehicleId,
		String specId,
		int fireMode,
		int arc,
		int chargeIndex,
		int mrsiRounds,
		int salvoCount,
		float zoneRadiusM,
		double[] targetA,
		double[] targetB,
		List<double[]> extraTargets,
		long[] targetPlacedNs
	) {
		public SavedTargetPlan {
			specId = Objects.requireNonNull(specId, "specId");
			targetA = targetA != null && targetA.length == 3 ? targetA.clone() : null;
			targetB = targetB != null && targetB.length == 3 ? targetB.clone() : null;
			extraTargets = copyTargetList(extraTargets);
			targetPlacedNs = targetPlacedNs != null ? targetPlacedNs.clone() : new long[0];
		}

		@Override
		public double[] targetA() {
			return targetA != null ? targetA.clone() : null;
		}

		@Override
		public double[] targetB() {
			return targetB != null ? targetB.clone() : null;
		}

		@Override
		public List<double[]> extraTargets() {
			return copyTargetList(extraTargets);
		}

		@Override
		public long[] targetPlacedNs() {
			return targetPlacedNs.clone();
		}
	}

	/**
	 * Sharp route-bend warning point forwarded to {@link ArtilleryWorldOverlayRenderer}.
	 */
	public record UavSharpTurnOverlay(
		int waypointIndex,
		double x,
		double z,
		float cruiseAltM,
		float interiorAngleDeg
	) {
	}

	/**
	 * Live UAV mission planning route snapshot rendered in 3D space over world terrain.
	 */
	public record UavOverlayState(
		boolean active,
		String uavSpecId,
		int terminalMode,
		float defaultCruiseAltM,
		float orbitRadiusM,
		double[] originPos,
		List<UavWaypointEntry> waypoints,
		double[] targetPos,
		int selectedWaypointIndex,
		List<UavSharpTurnOverlay> sharpTurns
	) {
		public UavOverlayState {
			uavSpecId = uavSpecId != null ? uavSpecId : "";
			originPos = originPos != null && originPos.length == 3 ? originPos.clone() : null;
			waypoints = waypoints != null ? List.copyOf(waypoints) : List.of();
			targetPos = targetPos != null && targetPos.length == 3 ? targetPos.clone() : null;
			sharpTurns = sharpTurns != null ? List.copyOf(sharpTurns) : List.of();
		}

		@Override
		public double[] originPos() {
			return originPos != null ? originPos.clone() : null;
		}

		@Override
		public double[] targetPos() {
			return targetPos != null ? targetPos.clone() : null;
		}
	}

	public static final float STRATEGIC_FOV_DEG = 55.0f;
	public static final float STRATEGIC_PITCH_DEG = 58.0f;
	public static final float TRAJECTORY_MIN_PITCH_DEG = 32.0f;
	public static final float TRAJECTORY_MAX_PITCH_DEG = 38.0f;
	public static final float DEFAULT_YAW_DEG = 180.0f;
	public static final double MIN_ALTITUDE_M = 24.0;
	public static final double MAX_ALTITUDE_M = 115.0;
	public static final double DEFAULT_ALTITUDE_M = 64.0;
	public static final double UAV_MIN_ALTITUDE_M = 36.0;
	public static final double UAV_MAX_ALTITUDE_M = 420.0;
	public static final double UAV_DEFAULT_ALTITUDE_M = 185.0;
	public static final double MIN_SAFE_RADIUS_M = 16.0;
	public static final float HIMARS_PIN_INITIAL_BLOOM = 2.8f;
	public static final float HIMARS_GPS_CEP_MIN_M = 1.6f;
	public static final float HIMARS_PIN_BLOOM_CEP_SCALE_M = 9.0f;
	public static final float MAX_AIM_BLOOM = 4.5f;

	private static final double UNLOADED_CAM_MIN_ALTITUDE_M = 42.0;
	private static final double ALTITUDE_ZOOM_STEP = 1.15;
	private static final float ALTITUDE_SMOOTH_HZ = 14.0f;
	private static final float BLOOM_DECAY_HZ = 1.65f;
	private static final float MAX_CURSOR_BLOOM_EXTRA = 2.0f;
	private static final float AIM_ERR_BLOOM_PER_DEG = 0.035f;

	private static final ArtilleryStrategicCamera SHARED = new ArtilleryStrategicCamera();

	private volatile boolean active;
	private ViewMode viewMode = ViewMode.STRATEGIC;
	private int activeVehicleId = Integer.MIN_VALUE;

	private double focusX;
	private double focusY = SatelliteTileCache.DEFAULT_UNLOADED_Y;
	private double focusZ;
	private double minAltitudeM = MIN_ALTITUDE_M;
	private double maxAltitudeM = MAX_ALTITUDE_M;
	private double altitudeM = DEFAULT_ALTITUDE_M;
	private double targetAltitudeM = DEFAULT_ALTITUDE_M;
	private float strategicYawDeg = DEFAULT_YAW_DEG;
	private float trajectoryYawDeg = DEFAULT_YAW_DEG;
	private float activeYawDeg = DEFAULT_YAW_DEG;
	private float activePitchDeg = STRATEGIC_PITCH_DEG;

	private double camX;
	private double camY;
	private double camZ;
	private final Matrix4f viewRotProj = new Matrix4f();
	private final Matrix4f invViewRotProj = new Matrix4f();
	private boolean hasValidMatrices;
	private int guiWidth = 1;
	private int guiHeight = 1;

	// Live aim / overlay snapshot shared with ArtilleryWorldOverlayRenderer
	private double[] cursorWorldPos;
	private double[] targetA;
	private double[] targetB;
	private List<double[]> extraTargets = List.of();
	private long[] targetPlacedNs = new long[0];
	private int fireMode = ArtilleryMapScreen.MODE_SPG_POINT;
	private int arc = ArtilleryMapScreen.ARC_LOW;
	private int chargeIndex = ArtilleryMapScreen.CHARGE_AUTO;
	private int mrsiRounds = 3;
	private int salvoCount = 6;
	private float zoneRadiusM = ArtilleryMapScreen.DEFAULT_ZONE_RADIUS_M;
	private SavedTargetPlan savedPlan;
	private volatile UavOverlayState uavOverlay;

	private float cursorBloomExtra;
	private double lastCursorX = Double.NaN;
	private double lastCursorZ = Double.NaN;
	private long lastCursorMoveMs;

	private int lastSentChunkX = Integer.MIN_VALUE;
	private int lastSentChunkZ = Integer.MIN_VALUE;
	private int lastSentRadius = -1;
	private boolean streamSentActive;
	private int savedUserRenderDistance = -1;
	private long lastRenderDistBoostMs = 0L;
	private Consumer<StrategicViewCenter> strategicViewSender = msg ->
		Sector0Network.sendStrategicViewCenter(msg.active(), msg.chunkX(), msg.chunkZ(), msg.radius());

	public ArtilleryStrategicCamera() {
	}

	public static ArtilleryStrategicCamera shared() {
		return SHARED;
	}

	public boolean isActive() {
		return active;
	}

	public ViewMode viewMode() {
		return viewMode;
	}

	public void setViewMode(ViewMode mode) {
		this.viewMode = Objects.requireNonNull(mode, "mode");
	}

	public ViewMode toggleViewMode() {
		this.viewMode = (this.viewMode == ViewMode.STRATEGIC) ? ViewMode.TRAJECTORY : ViewMode.STRATEGIC;
		return this.viewMode;
	}

	public ViewMode toggleViewMode(double gunX, double gunZ) {
		ViewMode next = toggleViewMode();
		if (next == ViewMode.TRAJECTORY) {
			double[] ref = cursorWorldPos != null ? cursorWorldPos : new double[] {focusX, focusY, focusZ};
			double dx = ref[0] - gunX;
			double dz = ref[2] - gunZ;
			if (dx * dx + dz * dz > 4.0) {
				this.trajectoryYawDeg = (float) Math.toDegrees(Math.atan2(-dx, dz));
			} else {
				this.trajectoryYawDeg = this.strategicYawDeg;
			}
		}
		return next;
	}

	public void activate(int vehicleId, double startX, double startY, double startZ) {
		activateWithBounds(vehicleId, startX, startY, startZ, MIN_ALTITUDE_M, MAX_ALTITUDE_M, DEFAULT_ALTITUDE_M);
	}

	/**
	 * Activates the strategic camera with elevated UAV planning ceiling (up to 420 m AGL)
	 * so 120-260 m recon orbits and multi-hundred-meter route corridors stay comfortably in frame.
	 */
	public void activateForUav(int targetId, double startX, double startY, double startZ) {
		activateWithBounds(
			targetId, startX, startY, startZ,
			UAV_MIN_ALTITUDE_M, UAV_MAX_ALTITUDE_M, UAV_DEFAULT_ALTITUDE_M
		);
	}

	private void activateWithBounds(
		int targetId,
		double startX,
		double startY,
		double startZ,
		double minAltM,
		double maxAltM,
		double defaultAltM
	) {
		this.active = true;
		this.activeVehicleId = targetId;
		this.viewMode = ViewMode.STRATEGIC;
		this.focusX = Double.isFinite(startX) ? startX : 0.0;
		this.focusY = Double.isFinite(startY) ? startY : SatelliteTileCache.DEFAULT_UNLOADED_Y;
		this.focusZ = Double.isFinite(startZ) ? startZ : 0.0;
		this.minAltitudeM = minAltM;
		this.maxAltitudeM = maxAltM;
		this.altitudeM = defaultAltM;
		this.targetAltitudeM = defaultAltM;
		this.camX = this.focusX;
		this.camY = this.focusY + this.altitudeM;
		this.camZ = this.focusZ;
		this.strategicYawDeg = DEFAULT_YAW_DEG;
		this.trajectoryYawDeg = DEFAULT_YAW_DEG;
		this.activeYawDeg = DEFAULT_YAW_DEG;
		this.activePitchDeg = STRATEGIC_PITCH_DEG;
		this.hasValidMatrices = false;
		this.cursorWorldPos = null;
		this.targetA = null;
		this.targetB = null;
		this.extraTargets = List.of();
		this.targetPlacedNs = new long[0];
		this.uavOverlay = null;
		this.cursorBloomExtra = 0.0f;
		this.lastCursorX = Double.NaN;
		this.lastCursorZ = Double.NaN;
		this.lastCursorMoveMs = 0L;
		captureUserRenderDistanceIfNeeded();
		syncStrategicViewCenter();
	}

	public void deactivate() {
		this.active = false;
		this.activeVehicleId = Integer.MIN_VALUE;
		this.minAltitudeM = MIN_ALTITUDE_M;
		this.maxAltitudeM = MAX_ALTITUDE_M;
		this.hasValidMatrices = false;
		this.cursorWorldPos = null;
		this.targetA = null;
		this.targetB = null;
		this.extraTargets = List.of();
		this.targetPlacedNs = new long[0];
		this.uavOverlay = null;
		this.cursorBloomExtra = 0.0f;
		this.lastCursorX = Double.NaN;
		this.lastCursorZ = Double.NaN;
		restoreUserRenderDistanceIfBoosted();
		if (this.streamSentActive) {
			this.streamSentActive = false;
			this.lastSentChunkX = Integer.MIN_VALUE;
			this.lastSentChunkZ = Integer.MIN_VALUE;
			this.lastSentRadius = -1;
			this.strategicViewSender.accept(new StrategicViewCenter(false, 0, 0, 0));
		}
	}

	void setStrategicViewSender(Consumer<StrategicViewCenter> sender) {
		this.strategicViewSender = Objects.requireNonNull(sender, "sender");
	}

	/**
	 * Smoothly steepens strategic camera pitch from {@code 58 deg} (at {@code <= 72 m} altitude) up to
	 * {@code 85 deg} overhead at high zoom-out altitudes so the viewport footprint stays compact and
	 * 100% covered by loaded chunks without horizon void corners.
	 */
	public static float resolveStrategicPitchDeg(double altitudeM) {
		if (!Double.isFinite(altitudeM) || altitudeM <= 72.0) {
			return STRATEGIC_PITCH_DEG;
		}
		double u = Math.clamp((altitudeM - 72.0) / 268.0, 0.0, 1.0);
		double smooth = u * u * (3.0 - 2.0 * u);
		return (float) (STRATEGIC_PITCH_DEG + (85.0 - STRATEGIC_PITCH_DEG) * smooth);
	}

	/**
	 * Computes the chunk radius (including a +3 chunk safety margin) required so all four corners of
	 * the strategic viewport remain covered by loaded terrain at the given altitude, pitch, and aspect ratio.
	 */
	public static int computeRequiredStreamRadiusChunks(double altitudeM, float pitchDeg, double aspect) {
		double alt = Double.isFinite(altitudeM) ? Math.max(MIN_ALTITUDE_M, altitudeM) : DEFAULT_ALTITUDE_M;
		double pRad = Math.toRadians(Math.clamp(Float.isFinite(pitchDeg) ? pitchDeg : STRATEGIC_PITCH_DEG, 20.0f, 89.0f));
		double asp = Double.isFinite(aspect) ? Math.clamp(aspect, 1.0, 2.5) : (16.0 / 9.0);
		double sinP = Math.sin(pRad);
		double cosP = Math.cos(pRad);
		double tanHalfV = Math.tan(Math.toRadians(STRATEGIC_FOV_DEG * 0.5));
		double tanHalfH = tanHalfV * asp;
		double topRayY = -sinP + tanHalfV * cosP;
		double topRayZ = cosP + tanHalfV * sinP;
		double t = alt / Math.max(0.10, -topRayY);
		double horizFromCam = t * Math.hypot(tanHalfH, topRayZ);
		double camBack = (sinP > 1e-4) ? (alt * cosP / sinP) : 0.0;
		double horizFromFocus = Math.hypot(t * tanHalfH, t * topRayZ - camBack);
		double worstHorizM = Math.max(horizFromCam, horizFromFocus);
		int chunks = (int) Math.ceil(worstHorizM / 16.0) + 3;
		return Math.clamp(chunks, 12, 64);
	}

	public void syncStrategicViewCenter() {
		if (!this.active) {
			return;
		}
		int camCx = Math.floorDiv((int) Math.floor(this.focusX), 16);
		int camCz = Math.floorDiv((int) Math.floor(this.focusZ), 16);
		double effectiveAlt = Math.max(this.altitudeM, this.targetAltitudeM);
		float pitch = (this.viewMode == ViewMode.STRATEGIC)
			? resolveStrategicPitchDeg(effectiveAlt)
			: this.activePitchDeg;
		double aspect = (this.guiWidth > 1 && this.guiHeight > 1)
			? ((double) this.guiWidth / (double) this.guiHeight)
			: (16.0 / 9.0);
		int requiredRadius = computeRequiredStreamRadiusChunks(effectiveAlt, pitch, aspect);
		ensureStrategicClientRenderDistance(requiredRadius);
		int radius = Math.clamp(Math.max(resolveStrategicStreamRadius(), requiredRadius), 12, 64);
		if (!this.streamSentActive
			|| camCx != this.lastSentChunkX
			|| camCz != this.lastSentChunkZ
			|| radius != this.lastSentRadius) {
			this.streamSentActive = true;
			this.lastSentChunkX = camCx;
			this.lastSentChunkZ = camCz;
			this.lastSentRadius = radius;
			this.strategicViewSender.accept(new StrategicViewCenter(true, camCx, camCz, radius));
		}
	}

	private void captureUserRenderDistanceIfNeeded() {
		if (this.savedUserRenderDistance > 0) {
			return;
		}
		try {
			Minecraft mc = Minecraft.getInstance();
			if (mc != null && mc.options != null && mc.options.renderDistance() != null) {
				this.savedUserRenderDistance = mc.options.renderDistance().get();
				this.lastRenderDistBoostMs = 0L;
			}
		} catch (Throwable ignored) {
		}
	}

	private void ensureStrategicClientRenderDistance(int requiredRadius) {
		try {
			Minecraft mc = Minecraft.getInstance();
			if (mc == null || mc.options == null || mc.options.renderDistance() == null) {
				return;
			}
			var rdOpt = mc.options.renderDistance();
			int curRd = rdOpt.get();
			if (this.savedUserRenderDistance <= 0) {
				this.savedUserRenderDistance = curRd;
			}
			if (requiredRadius <= curRd) {
				return;
			}
			long nowMs = System.currentTimeMillis();
			if (this.lastRenderDistBoostMs != 0L && (nowMs - this.lastRenderDistBoostMs) < 300L) {
				return;
			}
			int sliderMax = 32;
			if (rdOpt.values() instanceof net.minecraft.client.OptionInstance.IntRange range) {
				sliderMax = Math.max(16, range.maxInclusive());
			}
			int cap = Math.min(sliderMax, 40);
			int targetRd = Math.min(cap, Math.max(requiredRadius + 2, curRd + 4));
			if (targetRd > curRd) {
				rdOpt.set(targetRd);
				this.lastRenderDistBoostMs = nowMs;
			}
		} catch (Throwable ignored) {
		}
	}

	private void restoreUserRenderDistanceIfBoosted() {
		int saved = this.savedUserRenderDistance;
		this.savedUserRenderDistance = -1;
		this.lastRenderDistBoostMs = 0L;
		if (saved <= 0) {
			return;
		}
		try {
			Minecraft mc = Minecraft.getInstance();
			if (mc != null && mc.options != null && mc.options.renderDistance() != null) {
				if (mc.options.renderDistance().get() != saved) {
					mc.options.renderDistance().set(saved);
				}
			}
		} catch (Throwable ignored) {
		}
	}

	public boolean isCenterAreaLoaded(ClientLevel level) {
		if (level == null) {
			return false;
		}
		int focusCx = Math.floorDiv((int) Math.floor(this.focusX), 16);
		int focusCz = Math.floorDiv((int) Math.floor(this.focusZ), 16);
		for (int dz = -1; dz <= 1; dz++) {
			for (int dx = -1; dx <= 1; dx++) {
				if (!level.getChunkSource().hasChunk(focusCx + dx, focusCz + dz)) {
					return false;
				}
			}
		}
		return true;
	}

	private static int resolveStrategicStreamRadius() {
		try {
			Minecraft mc = Minecraft.getInstance();
			int rd = (mc != null && mc.options != null) ? mc.options.renderDistance().get() : 16;
			return Math.clamp(rd, 12, 64);
		} catch (Throwable ignored) {
			return 16;
		}
	}

	private static ClientLevel tryClientLevel() {
		try {
			Minecraft mc = Minecraft.getInstance();
			return mc != null ? mc.level : null;
		} catch (Throwable ignored) {
			return null;
		}
	}

	public int activeVehicleId() {
		return activeVehicleId;
	}

	public double focusX() {
		return focusX;
	}

	public double focusY() {
		return focusY;
	}

	public double focusZ() {
		return focusZ;
	}

	public void setFocus(double x, double y, double z) {
		if (Double.isFinite(x)) this.focusX = x;
		if (Double.isFinite(y)) this.focusY = y;
		if (Double.isFinite(z)) this.focusZ = z;
		syncStrategicViewCenter();
	}

	public void setFocusGroundY(double y) {
		if (Double.isFinite(y)) {
			this.focusY = y;
		}
	}

	public double altitudeM() {
		return altitudeM;
	}

	public double targetAltitudeM() {
		return targetAltitudeM;
	}

	public void setAltitudeM(double altitudeM) {
		if (!Double.isFinite(altitudeM)) {
			return;
		}
		double clamped = Math.clamp(altitudeM, minAltitudeM, maxAltitudeM);
		this.altitudeM = clamped;
		this.targetAltitudeM = clamped;
	}

	public void adjustAltitude(double scrollY) {
		if (!Double.isFinite(scrollY) || scrollY == 0.0) {
			return;
		}
		// Scroll up (+1) zooms closer (lower altitude); scroll down (-1) zooms out (higher altitude).
		double factor = scrollY > 0.0 ? (1.0 / ALTITUDE_ZOOM_STEP) : ALTITUDE_ZOOM_STEP;
		this.targetAltitudeM = Math.clamp(this.targetAltitudeM * factor, minAltitudeM, maxAltitudeM);
		syncStrategicViewCenter();
	}

	public float strategicYawDeg() {
		return strategicYawDeg;
	}

	public void rotateStrategicYaw(double deltaDeg) {
		if (!Double.isFinite(deltaDeg)) {
			return;
		}
		this.strategicYawDeg = wrapDegrees((float) (this.strategicYawDeg + deltaDeg));
	}

	public float activeYawDeg() {
		return activeYawDeg;
	}

	public float activePitchDeg() {
		return activePitchDeg;
	}

	public double camX() {
		return camX;
	}

	public double camY() {
		return camY;
	}

	public double camZ() {
		return camZ;
	}

	public boolean hasValidMatrices() {
		return hasValidMatrices;
	}

	public int guiWidth() {
		return guiWidth;
	}

	public int guiHeight() {
		return guiHeight;
	}

	public void stepSmoothing(float dtS) {
		if (!Float.isFinite(dtS) || dtS <= 0.0f) {
			return;
		}
		double alpha = 1.0 - Math.exp(-ALTITUDE_SMOOTH_HZ * dtS);
		this.altitudeM += (this.targetAltitudeM - this.altitudeM) * alpha;
		if (Math.abs(this.targetAltitudeM - this.altitudeM) < 0.01) {
			this.altitudeM = this.targetAltitudeM;
		}
		if (this.cursorBloomExtra > 0.001f) {
			this.cursorBloomExtra *= (float) Math.exp(-BLOOM_DECAY_HZ * dtS);
			if (this.cursorBloomExtra < 0.002f) {
				this.cursorBloomExtra = 0.0f;
			}
		}
	}

	/**
	 * Pans the 3D ground focus using screen-space drag deltas (MMB drag), rotated to match active camera yaw.
	 */
	public void panByScreenDelta(double dragX, double dragY, int screenH) {
		if (!Double.isFinite(dragX) || !Double.isFinite(dragY)) {
			return;
		}
		double pitchRad = Math.toRadians(Math.clamp(activePitchDeg, 15.0f, 85.0f));
		double sinPitch = Math.max(0.25, Math.sin(pitchRad));
		double effAlt = (camY > focusY + MIN_ALTITUDE_M * 0.5) ? (camY - focusY) : altitudeM;
		double dist = effAlt / sinPitch;
		double metersPerPx = (2.0 * dist * Math.tan(Math.toRadians(STRATEGIC_FOV_DEG * 0.5)))
			/ Math.max(1, screenH);

		double yawRad = Math.toRadians(activeYawDeg);
		double fwdX = -Math.sin(yawRad);
		double fwdZ = Math.cos(yawRad);
		double rightX = -fwdZ;
		double rightZ = fwdX;

		double dRight = -dragX * metersPerPx;
		double dFwd = (dragY / sinPitch) * metersPerPx;
		this.focusX += rightX * dRight + fwdX * dFwd;
		this.focusZ += rightZ * dRight + fwdZ * dFwd;
		syncStrategicViewCenter();
	}

	/**
	 * Pans the 3D ground focus via WASD keyboard inputs along camera forward/right axes.
	 */
	public void panByKeyboard(double forwardInput, double rightInput, double dtS) {
		if (!Double.isFinite(dtS) || dtS <= 0.0 || (forwardInput == 0.0 && rightInput == 0.0)) {
			return;
		}
		double yawRad = Math.toRadians(activeYawDeg);
		double fwdX = -Math.sin(yawRad);
		double fwdZ = Math.cos(yawRad);
		double rightX = -fwdZ;
		double rightZ = fwdX;

		double len = Math.hypot(forwardInput, rightInput);
		double nf = forwardInput / len;
		double nr = rightInput / len;
		double speedMps = Math.max(22.0, altitudeM * 1.45);
		this.focusX += (fwdX * nf + rightX * nr) * speedMps * dtS;
		this.focusZ += (fwdZ * nf + rightZ * nr) * speedMps * dtS;
		syncStrategicViewCenter();
	}

	/**
	 * Converts a Minecraft {@code LevelHeightAccessor.getMaxSectionY()} section coordinate into the
	 * top block Y boundary above the highest buildable section ({@code (maxSectionY + 1) * 16.0}).
	 */
	public static double maxSectionTopBlockY(int maxSectionY) {
		return (maxSectionY + 1) * 16.0;
	}

	/**
	 * Computes the 3D strategic camera pose orbiting freely around {@code (focusX, focusY, focusZ)}
	 * at any distance. If the camera's own chunk is momentarily unloaded during fast panning, keeps
	 * {@code camY >= focusY + 42.0} gently without lifting to {@code maxSectionTopBlockY} or clamping to player.
	 */
	public CameraPose computeCameraPose(
		double playerX,
		double playerZ,
		double gunX,
		double gunZ,
		int effectiveRenderDistance,
		double maxSectionTopBlockY
	) {
		ClientLevel level = tryClientLevel();
		return computeCameraPose(
			playerX, playerZ, gunX, gunZ, effectiveRenderDistance, maxSectionTopBlockY,
			level == null ? null : (cx, cz) -> level.getChunkSource().hasChunk(cx, cz)
		);
	}

	CameraPose computeCameraPose(
		double playerX,
		double playerZ,
		double gunX,
		double gunZ,
		int effectiveRenderDistance,
		double maxSectionTopBlockY,
		BiPredicate<Integer, Integer> chunkLoaded
	) {
		float pitchDeg;
		float yawDeg;
		if (viewMode == ViewMode.TRAJECTORY) {
			double altFrac = (altitudeM - minAltitudeM) / Math.max(1.0, maxAltitudeM - minAltitudeM);
			pitchDeg = (float) (TRAJECTORY_MIN_PITCH_DEG
				+ (TRAJECTORY_MAX_PITCH_DEG - TRAJECTORY_MIN_PITCH_DEG) * Math.clamp(altFrac, 0.0, 1.0));
			double dx = focusX - gunX;
			double dz = focusZ - gunZ;
			if (dx * dx + dz * dz > 16.0) {
				trajectoryYawDeg = (float) Math.toDegrees(Math.atan2(-dx, dz));
			}
			yawDeg = trajectoryYawDeg;
		} else {
			pitchDeg = resolveStrategicPitchDeg(altitudeM);
			yawDeg = strategicYawDeg;
		}

		this.activeYawDeg = yawDeg;
		this.activePitchDeg = pitchDeg;

		double yawRad = Math.toRadians(yawDeg);
		double pitchRad = Math.toRadians(pitchDeg);
		double cosP = Math.cos(pitchRad);
		double sinP = Math.max(0.15, Math.sin(pitchRad));
		double fx = -Math.sin(yawRad) * cosP;
		double fy = -sinP;
		double fz = Math.cos(yawRad) * cosP;

		double dist = altitudeM / sinP;
		double finalX = focusX - fx * dist;
		double finalY = focusY - fy * dist; // == focusY + altitudeM
		double finalZ = focusZ - fz * dist;

		int camCx = Math.floorDiv((int) Math.floor(finalX), 16);
		int camCz = Math.floorDiv((int) Math.floor(finalZ), 16);
		boolean camChunkUnloaded = chunkLoaded != null && !chunkLoaded.test(camCx, camCz);
		if (camChunkUnloaded && finalY < focusY + UNLOADED_CAM_MIN_ALTITUDE_M) {
			double gentleY = focusY + UNLOADED_CAM_MIN_ALTITUDE_M;
			double gentleDist = (gentleY - focusY) / sinP;
			finalX = focusX - fx * gentleDist;
			finalY = gentleY;
			finalZ = focusZ - fz * gentleDist;
		}

		this.camX = finalX;
		this.camY = finalY;
		this.camZ = finalZ;
		return new CameraPose(finalX, finalY, finalZ, yawDeg, pitchDeg, false);
	}

	/**
	 * Latches per-frame Reverse-Z view-rotation-projection matrix and camera position from
	 * {@link ArtilleryWorldOverlayRenderer} for exact cursor ray unprojection &amp; 2D HUD projection.
	 */
	public void updateFrameMatrices(
		double camX,
		double camY,
		double camZ,
		Matrix4fc viewRotProj,
		int guiW,
		int guiH
	) {
		Objects.requireNonNull(viewRotProj, "viewRotProj");
		this.camX = Double.isFinite(camX) ? camX : 0.0;
		this.camY = Double.isFinite(camY) ? camY : 0.0;
		this.camZ = Double.isFinite(camZ) ? camZ : 0.0;
		this.guiWidth = Math.max(1, guiW);
		this.guiHeight = Math.max(1, guiH);
		this.viewRotProj.set(viewRotProj);
		float det = this.viewRotProj.determinant();
		if (Float.isFinite(det) && Math.abs(det) > 1e-12f) {
			this.viewRotProj.invert(this.invViewRotProj);
			this.hasValidMatrices = true;
		} else {
			this.hasValidMatrices = false;
		}
	}

	/**
	 * Unprojects GUI cursor coordinates {@code (mouseX, mouseY)} into a unit world-space ray direction.
	 * Uses {@code ndcZ = 1.0f} (near) and {@code 0.5f} (mid) via {@code invViewProj.transformProject(...)},
	 * making it completely immune to Reverse-Z {@code [1, 0]} vs Forward-Z {@code [0, 1]} vs {@code [-1, 1]} depth conventions.
	 */
	public Vec3 unprojectCursorRay(double mouseX, double mouseY) {
		if (!hasValidMatrices || guiWidth <= 0 || guiHeight <= 0
			|| !Double.isFinite(mouseX) || !Double.isFinite(mouseY)) {
			return fallbackForwardRay();
		}
		float ndcX = (float) ((mouseX / (double) guiWidth) * 2.0 - 1.0);
		float ndcY = (float) (1.0 - (mouseY / (double) guiHeight) * 2.0);
		Vector3f nearPt = invViewRotProj.transformProject(ndcX, ndcY, 1.0f, new Vector3f());
		Vector3f midPt = invViewRotProj.transformProject(ndcX, ndcY, 0.5f, new Vector3f());
		if (!nearPt.isFinite() || !midPt.isFinite()) {
			return fallbackForwardRay();
		}
		Vector3f dir = midPt.sub(nearPt, new Vector3f());
		// Ensure ray always points forward away from camera regardless of Reverse-Z [1..0] vs Forward-Z [-1..1]/[0..1].
		if (dir.dot(midPt) < 0.0f) {
			dir.negate();
		}
		if (!dir.isFinite() || dir.lengthSquared() < 1e-10f) {
			return fallbackForwardRay();
		}
		dir.normalize();
		return new Vec3(dir.x, dir.y, dir.z);
	}

	/**
	 * Projects a 3D world point {@code (wx, wy, wz)} into GUI pixel coordinates {@code [guiX, guiY]},
	 * returning {@code null} when the point lies behind the camera ({@code clip.w <= 0}).
	 */
	public float[] projectWorldToGui(double wx, double wy, double wz) {
		if (!hasValidMatrices) {
			return null;
		}
		return projectWorldToGui(viewRotProj, camX, camY, camZ, guiWidth, guiHeight, wx, wy, wz);
	}

	/**
	 * Projects a 3D world point {@code (wx, wy, wz)} into GUI pixel coordinates {@code [guiX, guiY]}
	 * using an explicit camera-relative {@code viewRotProj} matrix, returning {@code null} behind camera.
	 */
	public static float[] projectWorldToGui(
		Matrix4fc viewRotProj,
		double camX,
		double camY,
		double camZ,
		int guiWidth,
		int guiHeight,
		double wx,
		double wy,
		double wz
	) {
		if (viewRotProj == null || guiWidth <= 0 || guiHeight <= 0
			|| !Double.isFinite(camX) || !Double.isFinite(camY) || !Double.isFinite(camZ)
			|| !Double.isFinite(wx) || !Double.isFinite(wy) || !Double.isFinite(wz)) {
			return null;
		}
		Vector4f clip = viewRotProj.transform(new Vector4f(
			(float) (wx - camX),
			(float) (wy - camY),
			(float) (wz - camZ),
			1.0f
		));
		if (!Float.isFinite(clip.w) || clip.w <= 1e-4f) {
			return null;
		}
		float ndcX = clip.x / clip.w;
		float ndcY = clip.y / clip.w;
		if (!Float.isFinite(ndcX) || !Float.isFinite(ndcY)) {
			return null;
		}
		float gx = (ndcX * 0.5f + 0.5f) * guiWidth;
		float gy = (0.5f - ndcY * 0.5f) * guiHeight;
		if (!Float.isFinite(gx) || !Float.isFinite(gy)) {
			return null;
		}
		return new float[] {gx, gy};
	}

	/**
	 * Raymarches a world-space cursor ray against {@link SatelliteTileCache} heightfield columns
	 * (with binary refinement) and falls back to horizontal plane {@code y = fallbackGroundY}.
	 */
	public static double[] raymarchSatelliteTerrain(
		double ox, double oy, double oz,
		double dx, double dy, double dz,
		SatelliteTileCache tileCache,
		double fallbackGroundY,
		double maxDistM
	) {
		double limit = Double.isFinite(maxDistM) && maxDistM > 1.0 ? maxDistM : 1500.0;
		double step = 2.0;
		double prevT = 0.0;
		if (tileCache != null) {
			for (double t = 1.0; t <= limit; t += step) {
				double rx = ox + dx * t;
				double ry = oy + dy * t;
				double rz = oz + dz * t;
				CellSample cell = tileCache.sampleCell(rx, rz);
				if (cell.loaded()) {
					double surfaceY = cell.topY() + 1.0;
					if (ry <= surfaceY) {
						double lo = prevT;
						double hi = t;
						for (int it = 0; it < 6; it++) {
							double mid = 0.5 * (lo + hi);
							double mx = ox + dx * mid;
							double my = oy + dy * mid;
							double mz = oz + dz * mid;
							CellSample mc = tileCache.sampleCell(mx, mz);
							double mSurf = mc.loaded() ? (mc.topY() + 1.0) : fallbackGroundY;
							if (my <= mSurf) {
								hi = mid;
							} else {
								lo = mid;
							}
						}
						double hx = ox + dx * hi;
						double hz = oz + dz * hi;
						CellSample finalCell = tileCache.sampleCell(hx, hz);
						double hy = finalCell.loaded() ? (finalCell.topY() + 1.0) : (oy + dy * hi);
						return new double[] {hx, hy, hz};
					}
				}
				prevT = t;
			}
		}
		if (dy < -1e-4) {
			double t = Math.clamp((fallbackGroundY - oy) / dy, 1.0, limit);
			return new double[] {ox + dx * t, fallbackGroundY, oz + dz * t};
		}
		return new double[] {ox + dx * Math.min(200.0, limit), fallbackGroundY, oz + dz * Math.min(200.0, limit)};
	}

	/**
	 * Intersects a cursor ray with horizontal plane {@code y = planeY} as fallback when hovering an
	 * unloaded edge chunk still streaming in from the server.
	 */
	public static double[] intersectHorizontalPlane(
		double ox, double oy, double oz,
		double dx, double dy, double dz,
		double planeY,
		double maxDistM
	) {
		double limit = Double.isFinite(maxDistM) && maxDistM > 1.0 ? maxDistM : 600.0;
		double y = Double.isFinite(planeY) ? planeY : SatelliteTileCache.DEFAULT_UNLOADED_Y;
		if (dy < -1e-4) {
			double t = Math.clamp((y - oy) / dy, 1.0, limit);
			return new double[] {ox + dx * t, y, oz + dz * t};
		}
		return new double[] {ox + dx * Math.min(200.0, limit), y, oz + dz * Math.min(200.0, limit)};
	}

	/**
	 * Strict anti-radar Fog-of-War filter for vehicles rendered in strategic view:
	 * visible ONLY if own vehicle, destroyed/knocked out, OR present in server-authoritative
	 * {@link TacticalMapSnapshot} (server-authorized friendly crewed blip or actively spotted blip with {@code remainingS > 0}).
	 */
	public static boolean isVehicleVisibleInStrategicView(int vehicleId, ClientWorldState worldState) {
		if (worldState == null) {
			return false;
		}
		SeatBinding seat = worldState.localSeat().orElse(null);
		if (seat != null && seat.vehicleId() == vehicleId) {
			return true;
		}
		VehicleClientEntity candidate = worldState.vehicle(vehicleId).orElse(null);
		if (candidate != null && candidate.isKnockedOut()) {
			return true;
		}
		VehicleClientEntity ownVeh = seat != null ? worldState.vehicle(seat.vehicleId()).orElse(null) : null;
		int ownTeam = ownVeh != null ? ownVeh.teamId() : Integer.MIN_VALUE;
		TacticalMapSnapshot snap = worldState.latestTacticalMapSnapshot().orElse(null);
		if (snap != null) {
			for (MapBlip blip : snap.blips()) {
				if (blip.id() == vehicleId) {
					if ((ownVeh != null && blip.team() == ownTeam) || blip.remainingS() > 0.0f) {
						return true;
					}
				}
			}
		}
		return false;
	}

	/**
	 * Strict anti-radar visibility filter for on-foot players in strategic view:
	 * hides unspotted enemy players while allowing friendly or actively spotted players from {@link TacticalMapSnapshot}.
	 */
	public static boolean isPlayerVisibleInStrategicView(
		int playerEntityId,
		int localPlayerEntityId,
		ClientWorldState worldState
	) {
		if (worldState == null || playerEntityId == localPlayerEntityId) {
			return false;
		}
		SeatBinding seat = worldState.localSeat().orElse(null);
		VehicleClientEntity ownVeh = seat != null ? worldState.vehicle(seat.vehicleId()).orElse(null) : null;
		int ownTeam = ownVeh != null ? ownVeh.teamId() : Integer.MIN_VALUE;
		TacticalMapSnapshot snap = worldState.latestTacticalMapSnapshot().orElse(null);
		if (snap != null) {
			for (MapBlip blip : snap.blips()) {
				if (blip.id() == playerEntityId) {
					if ((ownVeh != null && blip.team() == ownTeam) || blip.remainingS() > 0.0f) {
						return true;
					}
				}
			}
		}
		return false;
	}

	public static final int NPC_SPOT_ID_BASE = 1_000_000;

	/**
	 * Strict anti-radar visibility filter for {@code RagdollNpc} soldiers in strategic view:
	 * dead corpses/gibs always stay visible, while living soldiers render only when spotted
	 * in {@link TacticalMapSnapshot} under {@code NPC_SPOT_ID_BASE + npcId}.
	 */
	public static boolean isNpcVisibleInStrategicView(
		int npcId,
		boolean isLiving,
		ClientWorldState worldState
	) {
		if (!isLiving) {
			return true;
		}
		if (worldState == null) {
			return false;
		}
		TacticalMapSnapshot snap = worldState.latestTacticalMapSnapshot().orElse(null);
		if (snap != null) {
			int spotId = NPC_SPOT_ID_BASE + npcId;
			for (MapBlip blip : snap.blips()) {
				if (blip.id() == spotId && blip.remainingS() > 0.0f) {
					return true;
				}
			}
		}
		return false;
	}

	// ---- Live Aim & Overlay Sync ----

	public void updateLiveCursorTarget(double[] worldPt, long nowMs) {
		if (worldPt == null || worldPt.length != 3) {
			return;
		}
		double wx = worldPt[0];
		double wy = worldPt[1];
		double wz = worldPt[2];
		if (!Double.isFinite(wx) || !Double.isFinite(wy) || !Double.isFinite(wz)) {
			return;
		}
		if (Double.isFinite(lastCursorX) && Double.isFinite(lastCursorZ)) {
			double shift = Math.hypot(wx - lastCursorX, wz - lastCursorZ);
			if (shift > 0.15) {
				this.cursorBloomExtra = Math.min(MAX_CURSOR_BLOOM_EXTRA, this.cursorBloomExtra + (float) (shift * 0.045));
				this.lastCursorMoveMs = nowMs;
			}
		}
		this.lastCursorX = wx;
		this.lastCursorZ = wz;
		this.cursorWorldPos = new double[] {wx, wy, wz};
	}

	/**
	 * Updates live cursor position without inflating {@code cursorBloomExtra}
	 * (used while hovering for the next HIMARS pin so already-placed pins keep converging).
	 */
	public void updateCursorPositionOnly(double[] worldPt) {
		if (worldPt == null || worldPt.length != 3) {
			return;
		}
		double wx = worldPt[0];
		double wy = worldPt[1];
		double wz = worldPt[2];
		if (!Double.isFinite(wx) || !Double.isFinite(wy) || !Double.isFinite(wz)) {
			return;
		}
		this.lastCursorX = wx;
		this.lastCursorZ = wz;
		this.cursorWorldPos = new double[] {wx, wy, wz};
	}

	public void syncOverlayState(
		int fireMode,
		int arc,
		int chargeIndex,
		int mrsiRounds,
		int salvoCount,
		float zoneRadiusM,
		double[] targetA,
		double[] targetB,
		List<double[]> extraTargets
	) {
		syncOverlayState(
			fireMode, arc, chargeIndex, mrsiRounds, salvoCount, zoneRadiusM,
			targetA, targetB, extraTargets, null
		);
	}

	public void syncOverlayState(
		int fireMode,
		int arc,
		int chargeIndex,
		int mrsiRounds,
		int salvoCount,
		float zoneRadiusM,
		double[] targetA,
		double[] targetB,
		List<double[]> extraTargets,
		long[] targetPlacedNs
	) {
		this.fireMode = fireMode;
		this.arc = arc;
		this.chargeIndex = chargeIndex;
		this.mrsiRounds = mrsiRounds;
		this.salvoCount = salvoCount;
		this.zoneRadiusM = zoneRadiusM;
		this.targetA = targetA != null ? targetA.clone() : null;
		this.targetB = targetB != null ? targetB.clone() : null;
		this.extraTargets = copyTargetList(extraTargets);
		this.targetPlacedNs = targetPlacedNs != null ? targetPlacedNs.clone() : new long[0];
	}

	public void saveTargetPlan(
		int vehicleId,
		String specId,
		int fireMode,
		int arc,
		int chargeIndex,
		int mrsiRounds,
		int salvoCount,
		float zoneRadiusM,
		double[] targetA,
		double[] targetB,
		List<double[]> extraTargets,
		long[] targetPlacedNs
	) {
		if (vehicleId == Integer.MIN_VALUE || specId == null || specId.isEmpty()) {
			return;
		}
		this.savedPlan = new SavedTargetPlan(
			vehicleId, specId, fireMode, arc, chargeIndex, mrsiRounds, salvoCount, zoneRadiusM,
			targetA, targetB, extraTargets, targetPlacedNs
		);
	}

	public SavedTargetPlan savedPlanFor(int vehicleId, String specId) {
		SavedTargetPlan plan = this.savedPlan;
		if (plan == null || specId == null) {
			return null;
		}
		return (plan.vehicleId() == vehicleId && plan.specId().equals(specId)) ? plan : null;
	}

	public void clearSavedPlan() {
		this.savedPlan = null;
	}

	public void syncUavOverlay(UavOverlayState state) {
		this.uavOverlay = state;
	}

	public void clearUavOverlay() {
		this.uavOverlay = null;
	}

	public Optional<UavOverlayState> uavOverlay() {
		return Optional.ofNullable(uavOverlay);
	}

	public long[] targetPlacedNs() {
		return targetPlacedNs.clone();
	}

	public double[] cursorWorldPos() {
		return cursorWorldPos != null ? cursorWorldPos.clone() : null;
	}

	public double[] targetA() {
		return targetA != null ? targetA.clone() : null;
	}

	public double[] targetB() {
		return targetB != null ? targetB.clone() : null;
	}

	public List<double[]> extraTargets() {
		return extraTargets;
	}

	public double[] effectiveAimTarget() {
		if (fireMode == ArtilleryMapScreen.MODE_MLRS_MULTI_TARGET || fireMode == ArtilleryMapScreen.MODE_MLRS_CREEPING_LINE) {
			return targetA != null ? targetA.clone() : cursorWorldPos();
		}
		return cursorWorldPos != null ? cursorWorldPos.clone() : targetA();
	}

	public int fireMode() {
		return fireMode;
	}

	public int arc() {
		return arc;
	}

	public int chargeIndex() {
		return chargeIndex;
	}

	public int mrsiRounds() {
		return mrsiRounds;
	}

	public int salvoCount() {
		return salvoCount;
	}

	public float zoneRadiusM() {
		return zoneRadiusM;
	}

	public long lastCursorMoveMs() {
		return lastCursorMoveMs;
	}

	/**
	 * Computes live World-of-Tanks dispersion bloom multiplier ({@code 1.0..MAX_AIM_BLOOM}):
	 * blooms dynamically with cursor motion and angular barrel-to-target error (even while server
	 * solution is rejected or in flight), then smoothly shrinks to {@code 1.0f}.
	 */
	public float effectiveAimBloom(VehicleState st, IndirectSolution sol) {
		float serverBloom = (sol != null && Float.isFinite(sol.aimBloom()) && sol.aimBloom() > 1.0f)
			? sol.aimBloom()
			: 1.0f;
		float slewBloom = 0.0f;
		if (st != null) {
			double curYaw = st.yawRad() + st.turretYawRad();
			double yawErrDeg = 0.0;
			double[] aimPt = effectiveAimTarget();
			double[] pos = st.pos();
			boolean hasDirectYaw = false;
			if (aimPt != null && pos != null && pos.length == 3) {
				double dx = aimPt[0] - pos[0];
				double dz = aimPt[2] - pos[2];
				if (dx * dx + dz * dz > 1e-4) {
					double targetYawRad = Math.atan2(-dx, -dz);
					yawErrDeg = Math.toDegrees(Math.abs(wrapAngleRad(targetYawRad - curYaw)));
					hasDirectYaw = true;
				}
			}
			if (!hasDirectYaw && sol != null && (sol.feasible() || sol.obstacleHit().isPresent())
				&& Float.isFinite(sol.targetYawRad())) {
				yawErrDeg = Math.toDegrees(Math.abs(wrapAngleRad(sol.targetYawRad() - curYaw)));
			}
			double pitchErrDeg = 0.0;
			if (sol != null && (sol.feasible() || sol.obstacleHit().isPresent())
				&& Float.isFinite(sol.targetPitchRad())) {
				pitchErrDeg = Math.toDegrees(Math.abs(sol.targetPitchRad() - st.turretPitchRad()));
			}
			slewBloom = (float) Math.clamp((yawErrDeg + pitchErrDeg) * AIM_ERR_BLOOM_PER_DEG, 0.0, MAX_AIM_BLOOM - 1.0f);
		}
		float localBloom = Math.min(MAX_AIM_BLOOM, 1.0f + cursorBloomExtra + slewBloom);
		return Math.min(MAX_AIM_BLOOM, Math.max(serverBloom, localBloom));
	}

	/**
	 * Returns aim-circle convergence percentage ({@code 0..100}) for cursor reticle telemetry.
	 */
	public int convergencePercent(VehicleState st, IndirectSolution sol) {
		float bloom = effectiveAimBloom(st, sol);
		float ratio = 1.0f - Math.clamp((bloom - 1.0f) / (MAX_AIM_BLOOM - 1.0f), 0.0f, 1.0f);
		return Math.clamp(Math.round(ratio * 100.0f), 0, 100);
	}

	/**
	 * Computes independent per-pin HIMARS convergence bloom ({@code 2.8 -> 1.0}) over {@code settleTimeS}.
	 */
	public static float himarsPinBloom(long elapsedNs, float settleTimeS) {
		float safeSettle = (Float.isFinite(settleTimeS) && settleTimeS > 0.25f) ? settleTimeS : 2.0f;
		double elapsedS = Math.max(0.0, elapsedNs * 1e-9);
		double frac = Math.clamp(elapsedS / safeSettle, 0.0, 1.0);
		return (float) (HIMARS_PIN_INITIAL_BLOOM - (HIMARS_PIN_INITIAL_BLOOM - 1.0) * frac);
	}

	/**
	 * Converts a HIMARS per-pin bloom ({@code 1.0..2.8}) into its GPS CEP radius in meters ({@code 1.6..17.8 m}).
	 */
	public static float himarsPinCepRadiusM(float pinBloom) {
		float safeBloom = Float.isFinite(pinBloom) ? Math.max(1.0f, pinBloom) : 1.0f;
		return HIMARS_GPS_CEP_MIN_M + (safeBloom - 1.0f) * HIMARS_PIN_BLOOM_CEP_SCALE_M;
	}

	/**
	 * Converts a HIMARS per-pin bloom ({@code 2.8 -> 1.0}) into convergence percentage ({@code 0..100}).
	 */
	public static int himarsPinConvergencePercent(float pinBloom) {
		float safeBloom = Float.isFinite(pinBloom) ? pinBloom : HIMARS_PIN_INITIAL_BLOOM;
		float ratio = 1.0f - Math.clamp((safeBloom - 1.0f) / (HIMARS_PIN_INITIAL_BLOOM - 1.0f), 0.0f, 1.0f);
		return Math.clamp(Math.round(ratio * 100.0f), 0, 100);
	}

	private Vec3 fallbackForwardRay() {
		double yawRad = Math.toRadians(activeYawDeg);
		double pitchRad = Math.toRadians(activePitchDeg);
		double cosP = Math.cos(pitchRad);
		return new Vec3(-Math.sin(yawRad) * cosP, -Math.sin(pitchRad), Math.cos(yawRad) * cosP).normalize();
	}

	private static float wrapDegrees(float deg) {
		float w = (deg + 180.0f) % 360.0f;
		return (w < 0.0f ? w + 360.0f : w) - 180.0f;
	}

	private static double wrapAngleRad(double rad) {
		double w = (rad + Math.PI) % (2.0 * Math.PI);
		return (w < 0.0 ? w + 2.0 * Math.PI : w) - Math.PI;
	}

	private static List<double[]> copyTargetList(List<double[]> src) {
		if (src == null || src.isEmpty()) {
			return List.of();
		}
		List<double[]> copied = new ArrayList<>(src.size());
		for (double[] pt : src) {
			if (pt != null && pt.length == 3) {
				copied.add(pt.clone());
			}
		}
		return List.copyOf(copied);
	}
}

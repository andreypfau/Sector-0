package com.sector0.client.input;

import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.model.VehicleSpec.SeatRole;
import com.sector0.client.model.VehicleSpec.ShellDef;
import com.sector0.client.model.VehicleSpec.VehicleClass;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.protocol.Sector0Messages.OpticMode;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import java.util.List;
import java.util.Locale;

/**
 * Tracks 1st-person optics activation, discrete zoom step, active sensor mode (NORMAL / NVG / FLIR),
 * 3rd-person orbit zoom distance, free-look state, and active optic context for interior bone culling.
 */
public final class OpticsState {
	public enum FirstPersonOpticRole {
		NONE,
		GUNNER,
		COMMANDER,
		RCWS
	}

	public enum VehicleCameraMode {
		THIRD_PERSON_BACK,
		THIRD_PERSON_FRONT,
		FIRST_PERSON_CAB
	}

	public static final float DEFAULT_THIRD_PERSON_DIST_M = 8.5f;
	public static final float MIN_THIRD_PERSON_DIST_M = 4.8f;
	public static final float MAX_THIRD_PERSON_DIST_M = 12.5f;
	public static final float THIRD_PERSON_ZOOM_STEP_M = 0.75f;
	public static final float MAX_GUNNER_LEAD_YAW_DEG = 18.0f;
	public static final float MAX_GUNNER_LEAD_PITCH_DEG = 12.0f;
	public static final double BASE_SCOPE_SENSITIVITY_SCALE = 0.48;
	public static final double SCOPE_ZOOM_SENSITIVITY_EXPONENT = 0.96;

	/**
	 * Returns the mouse-delta multiplier inside 1st-person tank optics: responsive yet damped at 1x
	 * (~0.48x) for heavy gunnery precision, scaling smoothly down at 3x (~0.167x) and 10x (~0.053x).
	 */
	public static double scopeSensitivityMultiplier(float zoomDivisor) {
		double safeZoom = (Float.isFinite(zoomDivisor) && zoomDivisor > 1.0f) ? zoomDivisor : 1.0;
		return BASE_SCOPE_SENSITIVITY_SCALE / Math.pow(safeZoom, SCOPE_ZOOM_SENSITIVITY_EXPONENT);
	}

	/**
	 * Focal-length mouse sensitivity multiplier for on-foot firearm ADS: matches screen travel per mouse count
	 * via {@code tan(liveFov/2) / tan(baseFov/2)} with gentle high-magnification precision damping (~0.115x at 8x).
	 */
	public static double weaponAdsSensitivityMultiplier(float adsProgress01, float adsFovMult, float baseFovDeg) {
		float adsT = Math.clamp(Float.isFinite(adsProgress01) ? adsProgress01 : 0.0f, 0.0f, 1.0f);
		if (adsT <= 0.001f) {
			return 1.0;
		}
		float safeBase = Math.clamp(Float.isFinite(baseFovDeg) ? baseFovDeg : 70.0f, 30.0f, 130.0f);
		float safeMult = Math.clamp(Float.isFinite(adsFovMult) ? adsFovMult : 0.88f, 0.10f, 1.0f);
		float liveFov = Math.clamp(safeBase + (safeBase * safeMult - safeBase) * adsT, 6.0f, 170.0f);
		double focalRatio = Math.tan(Math.toRadians(liveFov * 0.5)) / Math.tan(Math.toRadians(safeBase * 0.5));
		double sniperCalm = 1.0 - 0.18 * Math.clamp((1.0 - focalRatio) / 0.70, 0.0, 1.0) * adsT;
		return Math.clamp(focalRatio * sniperCalm, 0.06, 1.0);
	}

	private boolean firstPersonOptics;
	private VehicleCameraMode vehicleCameraMode = VehicleCameraMode.THIRD_PERSON_BACK;
	private int zoomIndex;
	private OpticMode opticMode = OpticMode.NORMAL;
	private float thirdPersonOrbitDistM = DEFAULT_THIRD_PERSON_DIST_M;
	private boolean freeLookActive;
	private boolean hunterKillerActive;
	private int activeVehicleId = Integer.MIN_VALUE;
	private String activeOpticId = "";
	private SeatRole activeSeatRole;
	private float gunnerLeadYawDeg;
	private float gunnerLeadPitchDeg;

	public boolean firstPersonOptics() {
		return firstPersonOptics;
	}

	public void setFirstPersonOptics(boolean firstPersonOptics) {
		this.firstPersonOptics = firstPersonOptics;
		if (firstPersonOptics) {
			this.freeLookActive = false;
		} else {
			this.gunnerLeadYawDeg = 0.0f;
			this.gunnerLeadPitchDeg = 0.0f;
		}
	}

	public float gunnerLeadYawDeg() {
		return gunnerLeadYawDeg;
	}

	public float gunnerLeadPitchDeg() {
		return gunnerLeadPitchDeg;
	}

	public void setGunnerLeadDeg(float yawDeg, float pitchDeg) {
		this.gunnerLeadYawDeg = Float.isFinite(yawDeg)
			? Math.clamp(yawDeg, -MAX_GUNNER_LEAD_YAW_DEG, MAX_GUNNER_LEAD_YAW_DEG)
			: 0.0f;
		this.gunnerLeadPitchDeg = Float.isFinite(pitchDeg)
			? Math.clamp(pitchDeg, -MAX_GUNNER_LEAD_PITCH_DEG, MAX_GUNNER_LEAD_PITCH_DEG)
			: 0.0f;
	}

	public void toggleFirstPersonOptics() {
		setFirstPersonOptics(!this.firstPersonOptics);
	}

	public VehicleCameraMode vehicleCameraMode() {
		return vehicleCameraMode;
	}

	public void setVehicleCameraMode(VehicleCameraMode mode) {
		this.vehicleCameraMode = mode == null ? VehicleCameraMode.THIRD_PERSON_BACK : mode;
	}

	public VehicleCameraMode cycleVehicleCameraMode(boolean hasCabInterior) {
		this.vehicleCameraMode = switch (this.vehicleCameraMode) {
			case THIRD_PERSON_BACK -> VehicleCameraMode.THIRD_PERSON_FRONT;
			case THIRD_PERSON_FRONT -> hasCabInterior
				? VehicleCameraMode.FIRST_PERSON_CAB
				: VehicleCameraMode.THIRD_PERSON_BACK;
			case FIRST_PERSON_CAB -> VehicleCameraMode.THIRD_PERSON_BACK;
		};
		return this.vehicleCameraMode;
	}

	public void clampVehicleCameraMode(boolean hasCabInterior) {
		if (!hasCabInterior && this.vehicleCameraMode == VehicleCameraMode.FIRST_PERSON_CAB) {
			this.vehicleCameraMode = VehicleCameraMode.THIRD_PERSON_BACK;
		}
	}

	public boolean isFirstPersonCab() {
		return !firstPersonOptics && vehicleCameraMode == VehicleCameraMode.FIRST_PERSON_CAB;
	}

	public boolean isLocalFirstPersonCab(int vehicleId) {
		return isFirstPersonCab() && activeVehicleId == vehicleId;
	}

	public boolean isNonAimingCameraMode() {
		return !firstPersonOptics && vehicleCameraMode != VehicleCameraMode.THIRD_PERSON_BACK;
	}

	public static boolean hasCabInterior(VehicleAssets va, SeatDef seat) {
		return va != null
			&& seat != null
			&& "cab".equals(seat.parentBone())
			&& va.geo().findBone("cab").isPresent();
	}

	public int zoomIndex() {
		return zoomIndex;
	}

	public OpticMode opticMode() {
		return opticMode;
	}

	public OpticMode effectiveOpticMode() {
		return firstPersonOptics ? opticMode : OpticMode.NORMAL;
	}

	public int effectiveZoomIndex() {
		return firstPersonOptics ? zoomIndex : 0;
	}

	public boolean isFlirActive() {
		return firstPersonOptics && opticMode == OpticMode.FLIR;
	}

	public boolean isNvgActive() {
		return firstPersonOptics && opticMode == OpticMode.NVG;
	}

	public float thirdPersonOrbitDistM() {
		return thirdPersonOrbitDistM;
	}

	public void setThirdPersonOrbitDistM(float distM) {
		if (!Float.isFinite(distM)) {
			return;
		}
		this.thirdPersonOrbitDistM = Math.clamp(distM, MIN_THIRD_PERSON_DIST_M, MAX_THIRD_PERSON_DIST_M);
	}

	public void adjustThirdPersonZoom(int scrollDelta) {
		if (scrollDelta == 0) {
			return;
		}
		// Scroll up (+1) zooms closer; scroll down (-1) zooms farther out.
		setThirdPersonOrbitDistM(thirdPersonOrbitDistM - Integer.signum(scrollDelta) * THIRD_PERSON_ZOOM_STEP_M);
	}

	public boolean isFreeLookActive() {
		return freeLookActive;
	}

	public void setFreeLookActive(boolean freeLookActive) {
		this.freeLookActive = freeLookActive && !firstPersonOptics;
	}

	public boolean isHunterKillerActive() {
		return hunterKillerActive;
	}

	public void setHunterKillerActive(boolean hunterKillerActive) {
		this.hunterKillerActive = hunterKillerActive;
	}

	public void setActiveSeatContext(int vehicleId, String opticId) {
		setActiveSeatContext(vehicleId, opticId, null);
	}

	public void setActiveSeatContext(int vehicleId, String opticId, SeatRole seatRole) {
		this.activeVehicleId = vehicleId;
		this.activeOpticId = opticId == null ? "" : opticId;
		this.activeSeatRole = seatRole;
	}

	public String activeOpticId() {
		return activeOpticId;
	}

	/**
	 * Resolves the active 1st-person optic role for {@code vehicleId} so world rendering culls
	 * obstructing turret/barrel/roof/RCWS bones on the player's own vehicle only.
	 */
	public FirstPersonOpticRole activeFirstPersonOpticRole(int vehicleId) {
		if (!firstPersonOptics || activeVehicleId != vehicleId) {
			return FirstPersonOpticRole.NONE;
		}
		if (hunterKillerActive) {
			return FirstPersonOpticRole.COMMANDER;
		}
		FirstPersonOpticRole classified = classifyOpticRole(activeOpticId);
		// Panoramic/fire-control MLRS optics stay free-aiming even when occupied from driver or gunner seats.
		if (classified == FirstPersonOpticRole.COMMANDER) {
			return FirstPersonOpticRole.COMMANDER;
		}
		if (activeSeatRole != null) {
			return switch (activeSeatRole) {
				case COMMANDER_SIGHT -> FirstPersonOpticRole.COMMANDER;
				case RCWS_MG -> FirstPersonOpticRole.RCWS;
				case DRIVER_MAIN, GUNNER_OVERRIDE -> FirstPersonOpticRole.GUNNER;
			};
		}
		return classified;
	}

	public boolean isLocalFirstPersonOptic(int vehicleId) {
		return activeFirstPersonOpticRole(vehicleId) != FirstPersonOpticRole.NONE;
	}

	/**
	 * Returns true when the local player is looking through the primary gunner sight of {@code vehicleId}.
	 */
	public boolean isLocalGunnerFirstPerson(int vehicleId) {
		return activeFirstPersonOpticRole(vehicleId) == FirstPersonOpticRole.GUNNER;
	}

	/**
	 * Returns true when the active 1st-person optic is boresight-coupled to a gun mount (gunner or RCWS)
	 * rather than an independent 360-degree roof sight (commander CITV).
	 */
	public boolean isBoresightCoupledOptic() {
		if (!firstPersonOptics || activeVehicleId == Integer.MIN_VALUE) {
			return false;
		}
		FirstPersonOpticRole role = activeFirstPersonOpticRole(activeVehicleId);
		return role == FirstPersonOpticRole.GUNNER || role == FirstPersonOpticRole.RCWS;
	}

	public static FirstPersonOpticRole classifyOpticRole(String opticId) {
		if (opticId == null || opticId.isEmpty()) {
			return FirstPersonOpticRole.NONE;
		}
		String lower = opticId.toLowerCase(Locale.ROOT);
		if (lower.startsWith("commander") || lower.contains("citv") || lower.contains("peri")
			|| lower.contains("kalina") || lower.contains("panoramic") || lower.contains("fire_control")) {
			return FirstPersonOpticRole.COMMANDER;
		}
		if (lower.startsWith("rcws") || lower.contains("crows") || lower.contains("kord")
			|| lower.contains("cupola") || lower.contains("nsvt") || lower.contains("dshk")) {
			return FirstPersonOpticRole.RCWS;
		}
		return FirstPersonOpticRole.GUNNER;
	}

	/**
	 * Grants panoramic Hunter-Killer capability only when a commander optic provides FLIR or LRF
	 * (matching Rust server: Abrams CITV, T-90M Kalina, Leopard 2A7V PERI R17A3; excludes TKN-3/TKN-1).
	 */
	public static boolean hasHunterKiller(VehicleSpec spec) {
		if (spec == null) {
			return false;
		}
		for (SeatDef s : spec.seats()) {
			if (s.role() == SeatRole.COMMANDER_SIGHT && s.opticId() != null) {
				OpticDef o = spec.findOptic(s.opticId()).orElse(null);
				if (o != null && (o.hasFlir() || o.hasLrf())) {
					return true;
				}
			}
		}
		for (OpticDef o : spec.optics()) {
			if (classifyOpticRole(o.id()) == FirstPersonOpticRole.COMMANDER && (o.hasFlir() || o.hasLrf())) {
				return true;
			}
		}
		return false;
	}

	public float currentZoom(OpticDef optic) {
		if (!firstPersonOptics || optic == null || optic.zoomLevels().isEmpty()) {
			return 1.0f;
		}
		List<Float> levels = optic.zoomLevels();
		int idx = Math.clamp(zoomIndex, 0, levels.size() - 1);
		float zoom = levels.get(idx);
		return Float.isFinite(zoom) && zoom >= 1.0f ? zoom : 1.0f;
	}

	public float fovDivisor(OpticDef optic) {
		return currentZoom(optic);
	}

	public void cycleZoom(OpticDef optic, int delta) {
		if (optic == null || optic.zoomLevels().isEmpty()) {
			zoomIndex = 0;
			return;
		}
		int size = optic.zoomLevels().size();
		zoomIndex = Math.floorMod(zoomIndex + delta, size);
	}

	public void stepZoomClamped(OpticDef optic, int delta) {
		if (optic == null || optic.zoomLevels().isEmpty()) {
			zoomIndex = 0;
			return;
		}
		int size = optic.zoomLevels().size();
		zoomIndex = Math.clamp(zoomIndex + delta, 0, size - 1);
	}

	public void cycleSensorMode(OpticDef optic) {
		if (optic == null) {
			opticMode = OpticMode.NORMAL;
			return;
		}
		opticMode = switch (opticMode) {
			case NORMAL -> optic.hasNvg() ? OpticMode.NVG : (optic.hasFlir() ? OpticMode.FLIR : OpticMode.NORMAL);
			case NVG -> optic.hasFlir() ? OpticMode.FLIR : OpticMode.NORMAL;
			case FLIR -> OpticMode.NORMAL;
		};
	}

	public void clampToOptic(OpticDef optic) {
		stepZoomClamped(optic, 0);
		if (optic == null) {
			opticMode = OpticMode.NORMAL;
			return;
		}
		if (opticMode == OpticMode.FLIR && !optic.hasFlir()) {
			opticMode = optic.hasNvg() ? OpticMode.NVG : OpticMode.NORMAL;
		} else if (opticMode == OpticMode.NVG && !optic.hasNvg()) {
			opticMode = OpticMode.NORMAL;
		}
	}

	/**
	 * Returns {@code true} when 1st-person gunner optics should act as an independent mirror sight
	 * (decoupled pitch from elevated artillery / rocket / multi-charge barrel during active LRF zeroing).
	 */
	public static boolean isFcsIndependentPitch(
		VehicleSpec spec,
		VehicleState state,
		FirstPersonOpticRole opticRole
	) {
		if (opticRole != FirstPersonOpticRole.GUNNER || spec == null || state == null) {
			return false;
		}
		boolean lrfActive = state.lrfDistanceM().filter(d -> Float.isFinite(d) && d > 1.0f).isPresent()
			|| state.lrfZeroM().filter(d -> Float.isFinite(d) && d > 1.0f).isPresent();
		if (!lrfActive) {
			return false;
		}
		if (spec.vehicleClass() != VehicleClass.MBT) {
			return true;
		}
		ShellDef shell = resolvePrimaryShell(spec, state);
		return shell != null && (!shell.propellantCharges().isEmpty() || shell.rocketMotor() != null);
	}

	private static ShellDef resolvePrimaryShell(VehicleSpec spec, VehicleState curr) {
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
		int slot = curr != null
			? (curr.loadedAmmoSlot() >= 0 ? curr.loadedAmmoSlot() : curr.selectedAmmoSlot())
			: 0;
		int idx = Math.clamp(slot, 0, primary.ammoIds().size() - 1);
		return spec.findShell(primary.ammoIds().get(idx)).orElse(null);
	}

	public void resetAll() {
		firstPersonOptics = false;
		vehicleCameraMode = VehicleCameraMode.THIRD_PERSON_BACK;
		zoomIndex = 0;
		opticMode = OpticMode.NORMAL;
		thirdPersonOrbitDistM = DEFAULT_THIRD_PERSON_DIST_M;
		freeLookActive = false;
		hunterKillerActive = false;
		activeVehicleId = Integer.MIN_VALUE;
		activeOpticId = "";
		activeSeatRole = null;
		gunnerLeadYawDeg = 0.0f;
		gunnerLeadPitchDeg = 0.0f;
	}
}

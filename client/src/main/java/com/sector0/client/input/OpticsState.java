package com.sector0.client.input;

import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.protocol.Sector0Messages.OpticMode;
import java.util.List;

/**
 * Tracks 1st-person optics activation, discrete zoom step, active sensor mode (NORMAL / NVG / FLIR),
 * 3rd-person orbit zoom distance, free-look state, and active gunner sight context for interior culling.
 */
public final class OpticsState {
	public static final float DEFAULT_THIRD_PERSON_DIST_M = 8.5f;
	public static final float MIN_THIRD_PERSON_DIST_M = 4.8f;
	public static final float MAX_THIRD_PERSON_DIST_M = 12.5f;
	public static final float THIRD_PERSON_ZOOM_STEP_M = 0.75f;

	private boolean firstPersonOptics;
	private int zoomIndex;
	private OpticMode opticMode = OpticMode.NORMAL;
	private float thirdPersonOrbitDistM = DEFAULT_THIRD_PERSON_DIST_M;
	private boolean freeLookActive;
	private int activeVehicleId = Integer.MIN_VALUE;
	private String activeOpticId = "";

	public boolean firstPersonOptics() {
		return firstPersonOptics;
	}

	public void setFirstPersonOptics(boolean firstPersonOptics) {
		this.firstPersonOptics = firstPersonOptics;
		if (firstPersonOptics) {
			this.freeLookActive = false;
		}
	}

	public void toggleFirstPersonOptics() {
		setFirstPersonOptics(!this.firstPersonOptics);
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

	public void setActiveSeatContext(int vehicleId, String opticId) {
		this.activeVehicleId = vehicleId;
		this.activeOpticId = opticId == null ? "" : opticId;
	}

	public String activeOpticId() {
		return activeOpticId;
	}

	/**
	 * Returns true when the local player is looking through the primary gunner sight of {@code vehicleId},
	 * allowing world rendering to cull interior turret shell / cheek / mantlet bones cleanly.
	 */
	public boolean isLocalGunnerFirstPerson(int vehicleId) {
		return firstPersonOptics && activeVehicleId == vehicleId && "gunner_primary".equals(activeOpticId);
	}

	/**
	 * Returns true when the active 1st-person optic is boresight-coupled to a gun mount (gunner or RCWS)
	 * rather than an independent 360-degree roof sight (commander CITV).
	 */
	public boolean isBoresightCoupledOptic() {
		return firstPersonOptics
			&& ("gunner_primary".equals(activeOpticId) || "rcws_crows_sight".equals(activeOpticId));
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

	public void resetAll() {
		firstPersonOptics = false;
		zoomIndex = 0;
		opticMode = OpticMode.NORMAL;
		thirdPersonOrbitDistM = DEFAULT_THIRD_PERSON_DIST_M;
		freeLookActive = false;
		activeVehicleId = Integer.MIN_VALUE;
		activeOpticId = "";
	}
}

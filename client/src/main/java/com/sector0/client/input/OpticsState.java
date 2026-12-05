package com.sector0.client.input;

import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.protocol.Sector0Messages.OpticMode;
import java.util.List;

/**
 * Tracks 1st-person optics activation, discrete zoom step, and active sensor mode (NORMAL / NVG / FLIR).
 */
public final class OpticsState {
	private boolean firstPersonOptics;
	private int zoomIndex;
	private OpticMode opticMode = OpticMode.NORMAL;

	public boolean firstPersonOptics() {
		return firstPersonOptics;
	}

	public void setFirstPersonOptics(boolean firstPersonOptics) {
		this.firstPersonOptics = firstPersonOptics;
	}

	public void toggleFirstPersonOptics() {
		this.firstPersonOptics = !this.firstPersonOptics;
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
	}
}

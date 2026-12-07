package com.sector0.client.radio.ui;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.model.VehicleSpec.CabRadioStyle;
import com.sector0.client.protocol.Sector0Limits;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.VehicleRadioVisual;
import com.sector0.client.radio.RadioClientState;
import com.sector0.client.radio.RadioInteractionResolver.ScreenAnchor;
import com.sector0.client.radio.ui.EwJammerConfigScreen.EwPowerStatus;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.GuardedToggleLayout;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.GuardedToggleState;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.HardwareIcon;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.IconBlitRect;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.PanelTheme;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.PanelTransform;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.Pseudo3DGuardedToggle;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.Pseudo3DKnob;
import org.junit.jupiter.api.Test;

class RadioUiMathTest {
	@Test
	void easingAndAnchorToCenterTransformInterpolateWithinBounds() {
		assertEquals(0.0f, Pseudo3DUiToolkit.easeOutCubic(-0.5f), 1e-6f);
		assertEquals(1.0f, Pseudo3DUiToolkit.easeOutCubic(1.5f), 1e-6f);
		assertEquals(0.0f, Pseudo3DUiToolkit.easeOutCubic(Float.NaN), 1e-6f);
		assertEquals(0.875f, Pseudo3DUiToolkit.easeOutCubic(0.5f), 1e-5f);

		assertEquals(0.0f, Pseudo3DUiToolkit.easeInQuad(-1.0f), 1e-6f);
		assertEquals(0.25f, Pseudo3DUiToolkit.easeInQuad(0.5f), 1e-6f);
		assertEquals(1.0f, Pseudo3DUiToolkit.easeInQuad(2.0f), 1e-6f);

		ScreenAnchor anchor = new ScreenAnchor(0.25f, 0.75f, 0.16f);
		float screenW = 800.0f;
		float screenH = 450.0f;
		float panelW = 384.0f;
		float panelH = 228.0f;

		PanelTransform start = Pseudo3DUiToolkit.computeAnchorExpandTransform(
			anchor, screenW, screenH, panelW, panelH, 0.0f, false
		);
		assertEquals(200.0f, start.centerX(), 0.01f);
		assertEquals(337.5f, start.centerY(), 0.01f);
		assertTrue(start.scaleX() < start.scaleY(), "horizontal settle starts slightly narrower than vertical");
		assertEquals(0.35f, start.alpha(), 1e-4f);
		assertEquals(0.0f, start.bgDimAlpha(), 1e-4f);

		PanelTransform mid = Pseudo3DUiToolkit.computeAnchorExpandTransform(
			anchor, screenW, screenH, panelW, panelH, 0.5f, false
		);
		assertTrue(mid.centerX() > 200.0f && mid.centerX() < 400.0f);
		assertTrue(mid.centerY() < 337.5f && mid.centerY() > 225.0f);
		assertTrue(mid.scaleY() > start.scaleY());
		assertTrue(mid.bgDimAlpha() > 0.0f && mid.bgDimAlpha() < 0.46f);

		PanelTransform end = Pseudo3DUiToolkit.computeAnchorExpandTransform(
			anchor, screenW, screenH, panelW, panelH, 1.0f, false
		);
		assertEquals(400.0f, end.centerX(), 0.01f);
		assertEquals(225.0f, end.centerY(), 0.01f);
		assertEquals(end.scaleX(), end.scaleY(), 1e-5f);
		assertEquals(1.0f, end.alpha(), 1e-4f);
		assertEquals(0.46f, end.bgDimAlpha(), 1e-4f);
		assertTrue(panelW * end.scaleX() <= screenW * 0.84f + 0.01f);
		assertTrue(panelH * end.scaleY() <= screenH * 0.72f + 0.01f);

		PanelTransform closingMid = Pseudo3DUiToolkit.computeAnchorExpandTransform(
			anchor, screenW, screenH, panelW, panelH, 0.5f, true
		);
		assertEquals(0.25f * 0.46f, closingMid.bgDimAlpha(), 1e-4f);
	}

	@Test
	void quantizeFreqStepRespectsNormalShiftAndClampsRange() {
		assertEquals(88_100, Pseudo3DUiToolkit.quantizeFreqStep(88_000, 1, false));
		assertEquals(87_900, Pseudo3DUiToolkit.quantizeFreqStep(88_000, -1, false));
		assertEquals(88_050, Pseudo3DUiToolkit.quantizeFreqStep(88_000, 1, true));
		assertEquals(87_950, Pseudo3DUiToolkit.quantizeFreqStep(88_000, -1, true));
		assertEquals(88_100, Pseudo3DUiToolkit.quantizeFreqStep(88_050, 1, false));
		assertEquals(88_000, Pseudo3DUiToolkit.quantizeFreqStep(88_050, -1, false));

		assertEquals(Sector0Limits.RADIO_FREQ_MIN_KHZ, Pseudo3DUiToolkit.quantizeFreqStep(30_000, -3, false));
		assertEquals(Sector0Limits.RADIO_FREQ_MAX_KHZ, Pseudo3DUiToolkit.quantizeFreqStep(108_000, 3, true));
		assertEquals(Sector0Limits.RADIO_FREQ_MAX_KHZ, Pseudo3DUiToolkit.quantizeFreqStep(107_950, 5, false));
	}

	@Test
	void buttonSpringAndLedGlowConvergeWithExactAsymmetricTiming() {
		// 65 ms downward travel
		float d = Pseudo3DUiToolkit.stepButtonSpring(0.0f, 1.0f, 0.0325f);
		assertEquals(0.5f, d, 0.02f);
		d = Pseudo3DUiToolkit.stepButtonSpring(d, 1.0f, 0.04f);
		assertEquals(1.0f, d, 1e-5f);

		// 95 ms upward return
		float r = Pseudo3DUiToolkit.stepButtonSpring(1.0f, 0.0f, 0.0475f);
		assertEquals(0.5f, r, 0.02f);
		r = Pseudo3DUiToolkit.stepButtonSpring(r, 0.0f, 0.055f);
		assertEquals(0.0f, r, 1e-5f);

		// Latched depth target 0.68
		float latched = Pseudo3DUiToolkit.stepButtonSpring(0.0f, 0.68f, 0.10f);
		assertEquals(0.68f, latched, 1e-5f);

		// 120 ms LED glow transition
		float glow = Pseudo3DUiToolkit.stepLedGlow(0.0f, true, 0.060f);
		assertEquals(0.5f, glow, 0.02f);
		glow = Pseudo3DUiToolkit.stepLedGlow(glow, true, 0.060f);
		assertEquals(1.0f, glow, 1e-5f);
		glow = Pseudo3DUiToolkit.stepLedGlow(glow, false, 0.120f);
		assertEquals(0.0f, glow, 1e-5f);
	}

	@Test
	void guardedToggleRunsTwoPhaseFlipStateMachineOver220Ms() {
		GuardedToggleState toggle = new GuardedToggleState(false);
		assertFalse(toggle.isEngaged());
		assertEquals(0.0f, toggle.coverOpen01(), 1e-5f);
		assertEquals(0.0f, toggle.lever01(), 1e-5f);

		toggle.click();
		assertTrue(toggle.targetOn());

		// Phase 1 (0..0.12s): cover opens before lever flips.
		boolean changedPhase1 = toggle.tick(0.06f);
		assertFalse(changedPhase1);
		assertTrue(toggle.coverOpen01() > 0.4f && toggle.coverOpen01() < 0.6f);
		assertEquals(0.0f, toggle.lever01(), 1e-5f);
		assertFalse(toggle.isEngaged());

		// Transition into phase 2 (0.12..0.22s): cover fully open, lever flips up and engages.
		toggle.tick(0.08f);
		assertEquals(1.0f, toggle.coverOpen01(), 1e-5f);
		assertTrue(toggle.lever01() > 0.0f && toggle.lever01() < 1.0f);

		boolean committed = toggle.tick(0.08f);
		assertTrue(committed || toggle.isEngaged());
		assertEquals(1.0f, toggle.coverOpen01(), 1e-5f);
		assertEquals(1.0f, toggle.lever01(), 1e-5f);
		assertTrue(toggle.isEngaged());

		// Second click disengages lever first, then closes red cover.
		toggle.click();
		assertFalse(toggle.targetOn());
		toggle.tick(0.05f);
		assertEquals(1.0f, toggle.coverOpen01(), 1e-5f);
		assertTrue(toggle.lever01() < 0.6f);
		toggle.tick(0.20f);
		assertFalse(toggle.isEngaged());
		assertEquals(0.0f, toggle.lever01(), 1e-5f);
		assertEquals(0.0f, toggle.coverOpen01(), 1e-5f);
	}

	@Test
	void vehicleRadioScreenSelectsRuAmberAndUsaGreenThemes() {
		PanelTheme ru = VehicleRadioScreen.themeForStyle(CabRadioStyle.RU_ANALOG_AMBER);
		PanelTheme usa = VehicleRadioScreen.themeForStyle(CabRadioStyle.USA_TACTICAL_GREEN);
		PanelTheme fallback = VehicleRadioScreen.themeForStyle(null);

		assertEquals(ru, fallback);
		assertNotEquals(ru.primaryAccentArgb(), usa.primaryAccentArgb());
		assertEquals(0xFFFFB238, ru.primaryAccentArgb());
		assertEquals(0xFF54F278, usa.primaryAccentArgb());
		assertFalse(ru.drawSideGrabHandles());
		assertTrue(usa.drawSideGrabHandles());
	}

	@Test
	void proceduralKnobLightingHas24TeethShadedFromTopLeftAndFixedLight() {
		// Verify 24 knurl teeth produce distinct top-left highlight vs bottom-right shadow across rotation phases.
		int w = Pseudo3DUiToolkit.KNOB_CELL_W;
		int h = Pseudo3DUiToolkit.KNOB_CELL_H;
		int[] frame0 = Pseudo3DUiToolkit.generateKnobCellPixels(0.0f, 0xFF231F1D, 0xFF4C4642, 0xFF0E0D0D);
		int[] frameHalfTooth = Pseudo3DUiToolkit.generateKnobCellPixels(
			(float) (Math.PI / Pseudo3DUiToolkit.KNOB_KNURL_TEETH), 0xFF231F1D, 0xFF4C4642, 0xFF0E0D0D
		);
		assertEquals(w * h, frame0.length);
		assertEquals(w * h, frameHalfTooth.length);

		// Top-left rim pixel must be brighter than bottom-right rim pixel due to fixed (-0.7, -0.7) light.
		int cx = w / 2;
		int cy = Pseudo3DUiToolkit.KNOB_CAP_CENTER_Y;
		int r = Pseudo3DUiToolkit.KNOB_RIM_RADIUS - 1;
		int tlOffset = Math.round(r * 0.707f);
		int tlArgb = frame0[(cy - tlOffset) * w + (cx - tlOffset)];
		int brArgb = frame0[(cy + tlOffset) * w + (cx + tlOffset)];
		assertTrue((tlArgb >>> 24) > 200);
		assertTrue((brArgb >>> 24) > 200);
		assertTrue(luminance(tlArgb) > luminance(brArgb), "top-left light must make top-left brighter than bottom-right");

		// Rotating by half a tooth shifts the knurl tooth positions.
		boolean anyDiff = false;
		for (int i = 0; i < frame0.length; i++) {
			if (frame0[i] != frameHalfTooth[i]) {
				anyDiff = true;
				break;
			}
		}
		assertTrue(anyDiff, "knurl rotation phase must shift teeth shading");
	}

	@Test
	void bottomRiseTransformAndNeedleAndSevenSegmentHelpersWorkCleanly() {
		PanelTransform start = Pseudo3DUiToolkit.computeBottomRiseTransform(800.0f, 450.0f, 356.0f, 206.0f, 0.0f, false);
		PanelTransform end = Pseudo3DUiToolkit.computeBottomRiseTransform(800.0f, 450.0f, 356.0f, 206.0f, 1.0f, false);
		assertTrue(start.centerY() > end.centerY());
		assertEquals(225.0f, end.centerY(), 0.01f);
		assertEquals(0.48f, end.bgDimAlpha(), 1e-4f);
		assertEquals(0.65f, start.scaleX() / end.scaleX(), 1e-4f);

		float needle = RadioWaveVisualizer.stepDialNeedle(80_000.0f, 88_000, 0.045f);
		assertTrue(needle > 84_500.0f && needle < 86_000.0f);
		assertEquals("88.0", Pseudo3DUiToolkit.formatFreqLabel(88_000));
		assertEquals("88.05", Pseudo3DUiToolkit.formatFreqLabel(88_050));
		assertTrue(Pseudo3DUiToolkit.measureSevenSegmentWidth("88.0", 3) > Pseudo3DUiToolkit.measureSevenSegmentWidth("88.0", 2));
	}

	@Test
	void iconBlitRectPreservesFull16x16SourceRegionAcrossScaledSizes() {
		for (int targetSize : new int[] {10, 12, 14, 16}) {
			IconBlitRect rect = Pseudo3DUiToolkit.computeIconBlitRect(HardwareIcon.WIDE, 20, 30, targetSize);
			assertEquals(20, rect.dstX());
			assertEquals(30, rect.dstY());
			assertEquals(targetSize, rect.dstW());
			assertEquals(targetSize, rect.dstH());
			assertEquals((float) HardwareIcon.WIDE.uPx(), rect.u(), 1e-6f);
			assertEquals(0.0f, rect.v(), 1e-6f);
			assertEquals(Pseudo3DUiToolkit.ICON_PX, rect.uWidth());
			assertEquals(Pseudo3DUiToolkit.ICON_PX, rect.vHeight());
			assertEquals(Pseudo3DUiToolkit.ICON_PX * Pseudo3DUiToolkit.ICON_COUNT, rect.texW());
			assertEquals(Pseudo3DUiToolkit.ICON_PX, rect.texH());
		}

		// STEP_LEFT points left (tallest column on right x=11, pointed tip at x=6); STEP_RIGHT points right.
		int[] pixels = Pseudo3DUiToolkit.generateIconAtlasPixels();
		int stride = Pseudo3DUiToolkit.ICON_PX * Pseudo3DUiToolkit.ICON_COUNT;
		int leftU = Pseudo3DUiToolkit.HardwareIcon.STEP_LEFT.uPx();
		int rightU = Pseudo3DUiToolkit.HardwareIcon.STEP_RIGHT.uPx();
		assertEquals(0, pixels[8 * stride + leftU + 4] >>> 24, "STEP_LEFT must be open on left outside tip");
		assertTrue((pixels[8 * stride + leftU + 11] >>> 24) > 0, "STEP_LEFT base must sit on right at x=11");
		assertEquals(0, pixels[8 * stride + rightU + 11] >>> 24, "STEP_RIGHT must be open on right outside tip");
		assertTrue((pixels[8 * stride + rightU + 4] >>> 24) > 0, "STEP_RIGHT base must sit on left at x=4");
	}

	@Test
	void ewPowerStatusAndServerActiveSyncRespectGeneratorSentinelAndDepletion() {
		EwJammerEntry mountedGenerator = ewEntry(
			RadioClientState.PLACEMENT_VEHICLE_MOUNTED, true, RadioClientState.JAM_MODE_RADIO_NARROW, 88_000, -1.0f
		);
		EwPowerStatus genStatus = EwPowerStatus.fromEntry(mountedGenerator);
		assertTrue(genStatus.externalGenerator());
		assertEquals(1.0f, genStatus.batteryRatio01(), 1e-5f);

		EwJammerEntry mountedEngineOffDraining = ewEntry(
			RadioClientState.PLACEMENT_VEHICLE_MOUNTED, true, RadioClientState.JAM_MODE_RADIO_NARROW, 88_000, 0.37f
		);
		EwPowerStatus backupStatus = EwPowerStatus.fromEntry(mountedEngineOffDraining);
		assertFalse(backupStatus.externalGenerator());
		assertEquals(0.37f, backupStatus.batteryRatio01(), 1e-5f);

		EwJammerEntry mountedDepleted = ewEntry(
			RadioClientState.PLACEMENT_VEHICLE_MOUNTED, false, RadioClientState.JAM_MODE_RADIO_NARROW, 88_000, 0.0f
		);
		EwPowerStatus depletedStatus = EwPowerStatus.fromEntry(mountedDepleted);
		assertFalse(depletedStatus.externalGenerator());
		assertEquals(0.0f, depletedStatus.batteryRatio01(), 1e-5f);

		// Verify live server active=false reconciliation updates toggle when not mid-user-toggle.
		GuardedToggleState toggle = new GuardedToggleState(true);
		boolean active = EwJammerConfigScreen.reconcileServerActive(
			true, mountedDepleted.active(), toggle, 1_000L, 500L
		);
		assertFalse(active);
		assertFalse(toggle.targetOn());
		assertFalse(toggle.isEngaged());

		// While mid-user-toggle (targetOn != engaged), stale server snapshot must NOT override user flip.
		GuardedToggleState flipping = new GuardedToggleState(false);
		flipping.click();
		flipping.tick(0.06f);
		boolean preserved = EwJammerConfigScreen.reconcileServerActive(
			false, false, flipping, 1_000L, 500L
		);
		assertFalse(preserved);
		assertTrue(flipping.targetOn(), "in-progress toggle flip must not be cancelled by stale server state");

		// During short echo grace window right after commit, stale server active=false must not snap toggle back.
		GuardedToggleState committed = new GuardedToggleState(true);
		boolean held = EwJammerConfigScreen.reconcileServerActive(
			true, false, committed, 1_000L, 1_200L
		);
		assertTrue(held);
		assertTrue(committed.isEngaged());
	}

	@Test
	void guardedToggleOpenCoverClearsTxLabelAndClampedKnobsSuppressTicksAndScanHoldWorks() {
		GuardedToggleLayout layout = Pseudo3DGuardedToggle.computeLayout(18, 170);
		int txBottom = layout.txLabelY() + 9;
		assertTrue(
			layout.openCoverTopY() >= txBottom + 2,
			"flipped-open safety cover top (" + layout.openCoverTopY() + ") must clear TX label bottom (" + txBottom + ") by >= 2 px"
		);
		assertTrue(layout.beaconCy() - 7 >= 18, "beacon glow must stay inside guarded toggle housing");
		assertTrue(layout.swBot() < layout.pwrLabelY(), "switch socket must stay above PWR label");

		// Clamped-end knobs must NOT emit RADIO_KNOB_TICK when already at min/max bounds.
		int[] freq = {Sector0Limits.RADIO_FREQ_MIN_KHZ};
		Pseudo3DKnob[] holder = new Pseudo3DKnob[1];
		holder[0] = new Pseudo3DKnob("FREQ", 50, 50, 20, false, (steps, fine) -> {
			int next = Pseudo3DUiToolkit.quantizeFreqStep(freq[0], steps, fine);
			if (next != freq[0]) {
				freq[0] = next;
				holder[0].setNormalizedValue(
					(freq[0] - Sector0Limits.RADIO_FREQ_MIN_KHZ)
						/ (float) (Sector0Limits.RADIO_FREQ_MAX_KHZ - Sector0Limits.RADIO_FREQ_MIN_KHZ),
					false
				);
			}
		});
		holder[0].setNormalizedValue(0.0f, true);
		assertTrue(holder[0].mouseScrolled(50, 50, -1.0, false, true));
		assertEquals(Sector0Limits.RADIO_FREQ_MIN_KHZ, freq[0]);
		assertEquals(0, holder[0].tickEmitCount(), "wheel down at 30.0 MHz min must emit zero knob ticks");

		assertTrue(holder[0].mouseScrolled(50, 50, 1.0, false, true));
		assertEquals(30_100, freq[0]);
		assertEquals(1, holder[0].tickEmitCount());

		freq[0] = Sector0Limits.RADIO_FREQ_MAX_KHZ;
		holder[0].setNormalizedValue(1.0f, true);
		assertTrue(holder[0].mouseClicked(50, 50, 0, true));
		assertTrue(holder[0].mouseDragged(50, 30, false, true));
		assertTrue(holder[0].mouseReleased(0));
		assertEquals(1, holder[0].tickEmitCount(), "dragging past 108.0 MHz max must emit zero extra ticks");

		// Bounded volume knob clamped at 0.0 and 1.0 emits zero ticks when pushed outward.
		float[] vol = {1.0f};
		Pseudo3DKnob[] volHolder = new Pseudo3DKnob[1];
		volHolder[0] = new Pseudo3DKnob("VOL", 50, 50, 20, true, (steps, fine) -> {
			float next = Math.clamp(Math.round((vol[0] + steps * 0.05f) * 20.0f) / 20.0f, 0.0f, 1.0f);
			if (Math.abs(next - vol[0]) > 1e-4f) {
				vol[0] = next;
				volHolder[0].setNormalizedValue(next, false);
			}
		});
		volHolder[0].setNormalizedValue(1.0f, true);
		assertTrue(volHolder[0].mouseScrolled(50, 50, 1.0, false, true));
		assertEquals(0, volHolder[0].tickEmitCount(), "wheel up at max volume 1.0 must emit zero knob ticks");
		assertTrue(volHolder[0].mouseScrolled(50, 50, -1.0, false, true));
		assertEquals(0.95f, vol[0], 1e-4f);
		assertEquals(1, volHolder[0].tickEmitCount());

		// RadioClientState.updateLocalVehicleControl preserves requested scanning state + hold window blocks 1-tick flicker.
		RadioClientState rcs = new RadioClientState();
		rcs.updateLocalVehicleControl(42, true, 88_000, 0.75f, true);
		VehicleRadioVisual vis = rcs.vehicleRadio(42).orElseThrow();
		assertTrue(vis.scanning(), "local SCAN click must immediately reflect scanning=true in RadioClientState");
		assertFalse(VehicleRadioScreen.shouldApplyRemoteVehicleSync(false, false, 1_100L, 1_350L));
		assertTrue(VehicleRadioScreen.shouldApplyRemoteVehicleSync(false, false, 1_350L, 1_350L));
	}

	private static EwJammerEntry ewEntry(int placementMode, boolean active, int jamMode, int centerFreqKhz, float batteryRatio) {
		return new EwJammerEntry(
			7, 1, 0, placementMode, active, jamMode, centerFreqKhz, 500,
			new double[] {0.0, 64.0, 0.0}, 0.0f,
			placementMode == RadioClientState.PLACEMENT_VEHICLE_MOUNTED ? 42 : 0,
			"cab", new float[3], new float[] {0.0f, 1.0f, 0.0f},
			100.0f, batteryRatio, 1.0f, false
		);
	}

	private static int luminance(int argb) {
		int r = (argb >>> 16) & 0xFF;
		int g = (argb >>> 8) & 0xFF;
		int b = argb & 0xFF;
		return r * 3 + g * 6 + b;
	}
}

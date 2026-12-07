package com.sector0.client.radio.ui;

import com.mojang.blaze3d.platform.cursor.CursorTypes;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec.CabRadioDef;
import com.sector0.client.model.VehicleSpec.CabRadioStyle;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Limits;
import com.sector0.client.protocol.Sector0Messages.RadioDeviceControl;
import com.sector0.client.protocol.Sector0Messages.RadioSpectrumSnapshot;
import com.sector0.client.protocol.Sector0Messages.VehicleRadioVisual;
import com.sector0.client.radio.RadioClientState;
import com.sector0.client.radio.RadioInteractionResolver;
import com.sector0.client.radio.RadioInteractionResolver.ScreenAnchor;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.HardwareIcon;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.PanelTheme;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.PanelTransform;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.Pseudo3DButton;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.Pseudo3DKnob;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.VehicleClientEntity;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.network.chat.Component;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix4f;
import org.joml.Vector3f;

/**
 * Cab vehicle radio interface ({@link CabRadioStyle#RU_ANALOG_AMBER} for BM-21 Grad,
 * {@link CabRadioStyle#USA_TACTICAL_GREEN} for M142 HIMARS). Smoothly expands out of the live 3D
 * {@code radio_panel} dashboard anchor over {@code 0.36 s} and retracts back in {@code 0.26 s}.
 */
public final class VehicleRadioScreen extends Screen {
	public static final int PANEL_W = 384;
	public static final int PANEL_H = 228;
	public static final float OPEN_DURATION_S = 0.36f;
	public static final float CLOSE_DURATION_S = 0.26f;
	private static final long LOCAL_SYNC_HOLD_MS = 350L;

	private static final int ANALYZER_X = 84;
	private static final int ANALYZER_Y = 16;
	private static final int ANALYZER_W = 196;
	private static final int ANALYZER_H = 142;

	private final int vehicleId;
	private final CabRadioStyle style;
	private final PanelTheme theme;
	private final ScreenAnchor initialAnchor;
	private final float[] oscScratch = new float[RadioClientState.OSCILLOSCOPE_SAMPLES];

	private float openProgress;
	private boolean closing;
	private long lastFrameNs;

	private boolean powerOn;
	private int freqKhz = RadioClientState.DEFAULT_FREQ_KHZ;
	private float volume01 = 0.75f;
	private float restoreVol01 = 0.75f;
	private boolean muted;
	private boolean scanning;
	private float needleFreqKhz = RadioClientState.DEFAULT_FREQ_KHZ;
	private long localControlHoldUntilMs;

	private Pseudo3DButton pwrButton;
	private Pseudo3DButton stepMinusButton;
	private Pseudo3DButton stepPlusButton;
	private Pseudo3DButton scanButton;
	private Pseudo3DButton muteButton;
	private Pseudo3DKnob volKnob;
	private Pseudo3DKnob freqKnob;

	public VehicleRadioScreen(int vehicleId, CabRadioStyle style, ScreenAnchor anchor) {
		super(Component.empty());
		this.vehicleId = vehicleId;
		this.style = style == null ? CabRadioStyle.RU_ANALOG_AMBER : style;
		this.theme = themeForStyle(this.style);
		this.initialAnchor = anchor != null ? anchor : RadioInteractionResolver.FALLBACK_ANCHOR;
		syncInitialStateFromClient();
		buildWidgets();
	}

	public static PanelTheme themeForStyle(CabRadioStyle style) {
		return PanelTheme.forCabStyle(style);
	}

	private void syncInitialStateFromClient() {
		VehicleRadioVisual vis = Sector0ClientMod.radioClientState().vehicleRadio(vehicleId).orElse(null);
		if (vis != null) {
			powerOn = vis.powerOn();
			freqKhz = RadioClientState.clampFreqKhz(vis.freqKhz());
			float v = Float.isFinite(vis.vol01()) ? Math.clamp(vis.vol01(), 0.0f, 1.0f) : 0.75f;
			muted = v <= 0.005f;
			volume01 = muted ? 0.0f : v;
			restoreVol01 = muted ? 0.75f : v;
			scanning = vis.scanning();
		} else {
			powerOn = false;
			freqKhz = RadioClientState.DEFAULT_FREQ_KHZ;
			volume01 = 0.75f;
			restoreVol01 = 0.75f;
			muted = false;
			scanning = false;
		}
		needleFreqKhz = freqKhz;
	}

	private void buildWidgets() {
		pwrButton = new Pseudo3DButton(
			18, 16, 56, 26, "PWR", HardwareIcon.PWR, true, theme.primaryAccentArgb(), false,
			this::togglePower
		);
		pwrButton.snapState(powerOn, powerOn);

		stepMinusButton = new Pseudo3DButton(
			84, 174, 34, 24, "", HardwareIcon.STEP_LEFT, false, theme.primaryAccentArgb(), false,
			() -> adjustFrequencySteps(-1, isShiftHeld(), false)
		);
		stepPlusButton = new Pseudo3DButton(
			124, 174, 34, 24, "", HardwareIcon.STEP_RIGHT, false, theme.primaryAccentArgb(), false,
			() -> adjustFrequencySteps(1, isShiftHeld(), false)
		);
		scanButton = new Pseudo3DButton(
			166, 174, 64, 24, "SCAN", HardwareIcon.SCAN, true, theme.secondaryAccentArgb(), true,
			this::toggleScan
		);
		scanButton.snapState(powerOn && scanning, scanning);

		muteButton = new Pseudo3DButton(
			236, 174, 48, 24, "", HardwareIcon.MUTE, true, 0xFFFFB238, false,
			this::toggleMute
		);
		muteButton.snapState(powerOn && muted, muted);

		volKnob = new Pseudo3DKnob("VOL", 46, 96, 20, true, (steps, fine) -> adjustVolumeSteps(steps));
		volKnob.setNormalizedValue(muted ? 0.0f : volume01, true);

		freqKnob = new Pseudo3DKnob("FREQ", 329, 142, 24, false, (steps, fine) -> {
			adjustFrequencySteps(steps, fine, true);
		});
		freqKnob.setNormalizedValue(freqNorm(), true);
	}

	private float freqNorm() {
		return (freqKhz - Sector0Limits.RADIO_FREQ_MIN_KHZ)
			/ (float) (Sector0Limits.RADIO_FREQ_MAX_KHZ - Sector0Limits.RADIO_FREQ_MIN_KHZ);
	}

	@Override
	public boolean isPauseScreen() {
		return false;
	}

	@Override
	public void extractBackground(GuiGraphicsExtractor gfx) {
		// Rendered directly in extractRenderState with animated dim alpha.
	}

	@Override
	public void tick() {
		ClientWorldState ws = Sector0ClientMod.worldState();
		int currentVid = ws.localSeat().map(SeatBinding::vehicleId).orElse(-1);
		VehicleClientEntity veh = currentVid >= 0 ? ws.vehicle(currentVid).orElse(null) : null;
		boolean knockedOut = veh == null || veh.isKnockedOut();
		boolean incapacitated = this.minecraft != null && this.minecraft.player != null
			&& RadioInteractionResolver.isIncapacitated(ws, this.minecraft.player.getId());
		if (RadioInteractionResolver.shouldAutoCloseCabRadio(
			ws.localSeat().isPresent(), vehicleId, currentVid, knockedOut
		) || incapacitated) {
			if (this.minecraft != null) {
				this.minecraft.gui.setScreen(null);
			}
			return;
		}

		// Sync remote server updates (e.g. SCAN progress) while preserving active knob drags & local grace window.
		long nowMs = System.currentTimeMillis();
		VehicleRadioVisual vis = Sector0ClientMod.radioClientState().vehicleRadio(vehicleId).orElse(null);
		if (vis != null && shouldApplyRemoteVehicleSync(freqKnob.isDragging(), volKnob.isDragging(), nowMs, localControlHoldUntilMs)) {
			powerOn = vis.powerOn();
			scanning = vis.scanning() && powerOn;
			int syncedFreq = RadioClientState.clampFreqKhz(vis.freqKhz());
			if (syncedFreq != freqKhz) {
				freqKhz = syncedFreq;
				freqKnob.setNormalizedValue(freqNorm(), false);
			}
			float syncedVol = Float.isFinite(vis.vol01()) ? Math.clamp(vis.vol01(), 0.0f, 1.0f) : volume01;
			muted = syncedVol <= 0.005f;
			if (!muted) {
				volume01 = syncedVol;
				restoreVol01 = syncedVol;
			} else {
				volume01 = 0.0f;
			}
			volKnob.setNormalizedValue(volume01, false);
		}
	}

	@Override
	public void extractRenderState(GuiGraphicsExtractor gfx) {
		long nowNs = System.nanoTime();
		float dtSec = lastFrameNs == 0L ? 0.016f : Math.clamp((nowNs - lastFrameNs) * 1e-9f, 0.0f, 0.05f);
		lastFrameNs = nowNs;

		if (closing) {
			openProgress = Math.max(0.0f, openProgress - dtSec / CLOSE_DURATION_S);
			if (openProgress <= 0.0f) {
				if (this.minecraft != null) {
					this.minecraft.gui.setScreen(null);
				}
				return;
			}
		} else if (openProgress < 1.0f) {
			openProgress = Math.min(1.0f, openProgress + dtSec / OPEN_DURATION_S);
		}

		updateWidgetStates(dtSec);

		ScreenAnchor anchor = closing ? computeLiveCabAnchor() : initialAnchor;
		PanelTransform xform = Pseudo3DUiToolkit.computeAnchorExpandTransform(
			anchor, this.width, this.height, PANEL_W, PANEL_H, openProgress, closing
		);

		// Animated world background dim
		gfx.fill(0, 0, this.width, this.height, Pseudo3DUiToolkit.applyAlpha(0xFF000000, xform.bgDimAlpha()));

		double lx = toLocalX(gfx.mouseX(), xform);
		double ly = toLocalY(gfx.mouseY(), xform);
		boolean hoveredControl = !closing && updateHoverCursor(gfx, lx, ly);
		if (!hoveredControl) {
			gfx.requestCursor(CursorTypes.ARROW);
		}

		double timeSec = (System.currentTimeMillis() & 0xFFFFFL) * 0.001;
		float a = xform.alpha();

		gfx.pose().pushMatrix();
		gfx.pose().translate(xform.centerX(), xform.centerY());
		gfx.pose().scale(xform.scaleX(), xform.scaleY());
		gfx.pose().translate(-PANEL_W * 0.5f, -PANEL_H * 0.5f);

		Pseudo3DUiToolkit.drawHardwareChassis(gfx, 0, 0, PANEL_W, PANEL_H, theme, a);

		// Center live 3-layer spectrum & phosphor oscilloscope analyzer
		RadioWaveVisualizer.renderFullAnalyzer(
			gfx, this.font,
			ANALYZER_X, ANALYZER_Y, ANALYZER_W, ANALYZER_H,
			Sector0ClientMod.radioClientState(),
			freqKhz, needleFreqKhz, powerOn, theme, timeSec, a, oscScratch
		);

		// Top-right LOCK LED & 7-segment frequency readout
		renderFrequencyDisplay(gfx, a);

		// Left 6-segment volume LED bar
		float barVol = powerOn ? (muted ? 0.0f : volume01) : 0.0f;
		Pseudo3DUiToolkit.drawLedLevelBar(
			gfx, 20, 140, 6, 6, 6, 2, barVol,
			theme.primaryAccentArgb(), 0xFFFF4A2A, a
		);

		// Interactive pseudo-3D buttons & knobs
		pwrButton.render(gfx, this.font, theme, timeSec, pwrButton.contains(lx, ly), true, 1.0f, a);
		stepMinusButton.render(gfx, this.font, theme, timeSec, stepMinusButton.contains(lx, ly), powerOn, 1.0f, a);
		stepPlusButton.render(gfx, this.font, theme, timeSec, stepPlusButton.contains(lx, ly), powerOn, 1.0f, a);
		scanButton.render(gfx, this.font, theme, timeSec, scanButton.contains(lx, ly), powerOn, 1.0f, a);
		muteButton.render(gfx, this.font, theme, timeSec, muteButton.contains(lx, ly), powerOn, 1.0f, a);

		volKnob.render(gfx, this.font, theme, volKnob.contains(lx, ly), powerOn, 1.0f, a);
		freqKnob.render(gfx, this.font, theme, freqKnob.contains(lx, ly), powerOn, 1.0f, a);

		gfx.pose().popMatrix();
	}

	private void updateWidgetStates(float dtSec) {
		pwrButton.setLit(powerOn);
		pwrButton.setLatched(powerOn);
		scanButton.setLit(powerOn && scanning);
		scanButton.setLatched(powerOn && scanning);
		muteButton.setLit(powerOn && muted);
		muteButton.setLatched(powerOn && muted);

		pwrButton.tick(dtSec);
		stepMinusButton.tick(dtSec);
		stepPlusButton.tick(dtSec);
		scanButton.tick(dtSec);
		muteButton.tick(dtSec);
		volKnob.tick(dtSec);
		freqKnob.tick(dtSec);
		needleFreqKhz = RadioWaveVisualizer.stepDialNeedle(needleFreqKhz, freqKhz, dtSec);
	}

	private void renderFrequencyDisplay(GuiGraphicsExtractor gfx, float alpha) {
		RadioSpectrumSnapshot snap = powerOn
			? Sector0ClientMod.radioClientState().spectrumSnapshot(RadioClientState.DEVICE_VEHICLE).orElse(null)
			: null;
		boolean locked = powerOn && snap != null && snap.detune01() < 0.15f && snap.signalQ() > 0.25f
			&& snap.rxKind() != RadioClientState.RX_KIND_NONE;
		boolean jammed = powerOn && snap != null && snap.jammer01() >= 0.45f;
		int lockCol = !powerOn
			? 0xFF1D2124
			: (jammed ? 0xFFFF3428 : (locked ? (snap.rxKind() == RadioClientState.RX_KIND_VOICE ? 0xFF42F0FF : 0xFF54F278) : 0xFF28302A));

		// Compact LOCK LED + stamp
		int ledX = 294;
		int ledY = 19;
		if (locked || jammed) {
			gfx.fill(ledX - 2, ledY - 2, ledX + 7, ledY + 7, Pseudo3DUiToolkit.applyAlpha(lockCol, alpha * 0.30f));
		}
		gfx.fill(ledX, ledY, ledX + 5, ledY + 5, Pseudo3DUiToolkit.applyAlpha(lockCol, alpha));
		if (this.font != null) {
			gfx.text(this.font, "LOCK", ledX + 9, ledY - 1, Pseudo3DUiToolkit.applyAlpha(theme.labelStampArgb(), alpha), false);
		}

		// Recessed 7-segment display housing
		int rx = 290;
		int ry = 31;
		int rw = 78;
		int rh = 34;
		gfx.fill(rx, ry, rx + rw, ry + rh, Pseudo3DUiToolkit.applyAlpha(theme.glassBgArgb(), alpha));
		gfx.outline(rx, ry, rw, rh, Pseudo3DUiToolkit.applyAlpha(0xFF060809, alpha));
		gfx.horizontalLine(rx, rx + rw - 1, ry + rh - 1, Pseudo3DUiToolkit.applyAlpha(theme.bezelRimArgb(), alpha));

		String freqText = powerOn ? Pseudo3DUiToolkit.formatFreqLabel(freqKhz) : "888.8";
		int segScale = freqText.length() >= 5 ? 2 : 3;
		int textW = Pseudo3DUiToolkit.measureSevenSegmentWidth(freqText, segScale);
		int textH = Pseudo3DUiToolkit.measureSevenSegmentHeight(segScale);
		int tx = rx + (rw - textW) / 2;
		int ty = ry + (rh - textH) / 2;
		int litCol = powerOn
			? Pseudo3DUiToolkit.applyAlpha(theme.primaryAccentArgb(), alpha)
			: Pseudo3DUiToolkit.applyAlpha(0xFF242B28, alpha);
		int dimCol = Pseudo3DUiToolkit.applyAlpha(theme.primaryAccentArgb(), alpha * (powerOn ? 0.14f : 0.05f));
		Pseudo3DUiToolkit.drawSevenSegmentDigits(gfx, freqText, tx, ty, segScale, litCol, dimCol);
	}

	private boolean updateHoverCursor(GuiGraphicsExtractor gfx, double lx, double ly) {
		if (volKnob.contains(lx, ly) || freqKnob.contains(lx, ly)
			|| volKnob.isDragging() || freqKnob.isDragging()) {
			gfx.requestCursor(CursorTypes.RESIZE_EW);
			return true;
		}
		if (pwrButton.contains(lx, ly) || stepMinusButton.contains(lx, ly)
			|| stepPlusButton.contains(lx, ly) || scanButton.contains(lx, ly)
			|| muteButton.contains(lx, ly)) {
			gfx.requestCursor(CursorTypes.POINTING_HAND);
			return true;
		}
		return false;
	}

	@Override
	public boolean mouseClicked(MouseButtonEvent event, boolean isDoubleClick) {
		if (closing) {
			return true;
		}
		PanelTransform xform = currentTransform();
		double lx = toLocalX(event.x(), xform);
		double ly = toLocalY(event.y(), xform);
		if (event.isRightMouse() && (lx < 0.0 || lx > PANEL_W || ly < 0.0 || ly > PANEL_H)) {
			startClosing();
			return true;
		}
		int btn = event.isLeftMouse() ? 0 : (event.isRightMouse() ? 1 : event.button());
		if (pwrButton.mouseClicked(lx, ly, btn, true)) {
			return true;
		}
		if (stepMinusButton.mouseClicked(lx, ly, btn, powerOn)) {
			return true;
		}
		if (stepPlusButton.mouseClicked(lx, ly, btn, powerOn)) {
			return true;
		}
		if (scanButton.mouseClicked(lx, ly, btn, powerOn)) {
			return true;
		}
		if (muteButton.mouseClicked(lx, ly, btn, powerOn)) {
			return true;
		}
		if (volKnob.mouseClicked(lx, ly, btn, powerOn) || freqKnob.mouseClicked(lx, ly, btn, powerOn)) {
			return true;
		}
		// Clicking inside panoramic spectrum strip directly tunes to that frequency
		if (btn == 0 && powerOn
			&& lx >= ANALYZER_X + 6 && lx <= ANALYZER_X + ANALYZER_W - 6
			&& ly >= ANALYZER_Y + 4 && ly <= ANALYZER_Y + ANALYZER_H * 0.45) {
			float norm = (float) ((lx - (ANALYZER_X + 8)) / Math.max(1.0, ANALYZER_W - 16));
			int rawKhz = Math.round(Sector0Limits.RADIO_FREQ_MIN_KHZ
				+ Math.clamp(norm, 0.0f, 1.0f) * (Sector0Limits.RADIO_FREQ_MAX_KHZ - Sector0Limits.RADIO_FREQ_MIN_KHZ));
			int snapped = Pseudo3DUiToolkit.quantizeFreqStep(rawKhz, 0, isShiftHeld());
			if (snapped != freqKhz) {
				freqKhz = snapped;
				scanning = false;
				freqKnob.setNormalizedValue(freqNorm(), false);
				Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.RADIO_KNOB_TICK, 0.72f, 1.0f);
				commitControl(false);
			}
			return true;
		}
		return super.mouseClicked(event, isDoubleClick);
	}

	@Override
	public boolean mouseDragged(MouseButtonEvent event, double dragX, double dragY) {
		if (closing) {
			return true;
		}
		PanelTransform xform = currentTransform();
		double lx = toLocalX(event.x(), xform);
		double ly = toLocalY(event.y(), xform);
		boolean shift = isShiftHeld();
		if (volKnob.mouseDragged(lx, ly, shift, powerOn)) {
			return true;
		}
		if (freqKnob.mouseDragged(lx, ly, shift, powerOn)) {
			return true;
		}
		return super.mouseDragged(event, dragX, dragY);
	}

	@Override
	public boolean mouseReleased(MouseButtonEvent event) {
		int btn = event.isLeftMouse() ? 0 : (event.isRightMouse() ? 1 : event.button());
		boolean handled = pwrButton.mouseReleased(btn)
			| stepMinusButton.mouseReleased(btn)
			| stepPlusButton.mouseReleased(btn)
			| scanButton.mouseReleased(btn)
			| muteButton.mouseReleased(btn)
			| volKnob.mouseReleased(btn)
			| freqKnob.mouseReleased(btn);
		return handled || super.mouseReleased(event);
	}

	@Override
	public boolean mouseScrolled(double mouseX, double mouseY, double scrollX, double scrollY) {
		if (closing || !powerOn) {
			return true;
		}
		PanelTransform xform = currentTransform();
		double lx = toLocalX(mouseX, xform);
		double ly = toLocalY(mouseY, xform);
		boolean shift = isShiftHeld();
		if (volKnob.mouseScrolled(lx, ly, scrollY, shift, true)) {
			return true;
		}
		if (freqKnob.mouseScrolled(lx, ly, scrollY, shift, true)) {
			return true;
		}
		return super.mouseScrolled(mouseX, mouseY, scrollX, scrollY);
	}

	@Override
	public boolean keyPressed(KeyEvent event) {
		if (event.isEscape()) {
			startClosing();
			return true;
		}
		return super.keyPressed(event);
	}

	@Override
	public void onClose() {
		startClosing();
	}

	private void startClosing() {
		if (!closing) {
			closing = true;
			volKnob.mouseReleased(0);
			freqKnob.mouseReleased(0);
		}
	}

	private void togglePower() {
		powerOn = !powerOn;
		if (!powerOn) {
			scanning = false;
			Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.RADIO_POWER_OFF, 0.85f, 1.0f);
		} else {
			Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.RADIO_POWER_ON, 0.85f, 1.0f);
		}
		commitControl(false);
	}

	private void toggleScan() {
		if (!powerOn) {
			return;
		}
		scanning = !scanning;
		Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.RADIO_BUTTON_PRESS, 0.78f, 1.0f);
		commitControl(true);
	}

	private void toggleMute() {
		if (!powerOn) {
			return;
		}
		if (!muted) {
			if (volume01 > 0.05f) {
				restoreVol01 = volume01;
			}
			muted = true;
			volume01 = 0.0f;
		} else {
			muted = false;
			volume01 = restoreVol01 > 0.05f ? restoreVol01 : 0.75f;
		}
		volKnob.setNormalizedValue(volume01, false);
		Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.RADIO_BUTTON_PRESS, 0.78f, muted ? 0.94f : 1.06f);
		commitControl(false);
	}

	static boolean shouldApplyRemoteVehicleSync(
		boolean freqDragging,
		boolean volDragging,
		long nowMs,
		long holdUntilMs
	) {
		return !freqDragging && !volDragging && nowMs >= holdUntilMs;
	}

	private void adjustVolumeSteps(int steps) {
		if (!powerOn || steps == 0) {
			return;
		}
		float base = muted ? 0.0f : volume01;
		float next = Math.clamp(Math.round((base + steps * 0.05f) * 20.0f) / 20.0f, 0.0f, 1.0f);
		if (Math.abs(next - base) <= 1e-4f) {
			return;
		}
		volume01 = next;
		muted = next <= 0.005f;
		if (!muted) {
			restoreVol01 = next;
		}
		volKnob.setNormalizedValue(next, false);
		commitControl(false);
	}

	private void adjustFrequencySteps(int steps, boolean fineShift, boolean knobInitiated) {
		if (!powerOn || steps == 0) {
			return;
		}
		int next = Pseudo3DUiToolkit.quantizeFreqStep(freqKhz, steps, fineShift);
		if (next != freqKhz) {
			freqKhz = next;
			scanning = false;
			freqKnob.setNormalizedValue(freqNorm(), false);
			commitControl(false);
		}
		if (!knobInitiated) {
			Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.RADIO_BUTTON_PRESS, 0.72f, 1.0f);
		}
	}

	private void commitControl(boolean scanRequest) {
		localControlHoldUntilMs = System.currentTimeMillis() + LOCAL_SYNC_HOLD_MS;
		float effectiveVol = muted ? 0.0f : volume01;
		Sector0ClientMod.radioClientState().updateLocalVehicleControl(vehicleId, powerOn, freqKhz, effectiveVol, scanning);
		Sector0Network.send(new RadioDeviceControl(
			RadioClientState.DEVICE_VEHICLE,
			vehicleId,
			powerOn,
			freqKhz,
			effectiveVol,
			true,
			scanRequest
		));
	}

	private boolean isShiftHeld() {
		return this.minecraft != null && this.minecraft.hasShiftDown();
	}

	private PanelTransform currentTransform() {
		ScreenAnchor anchor = closing ? computeLiveCabAnchor() : initialAnchor;
		return Pseudo3DUiToolkit.computeAnchorExpandTransform(
			anchor, this.width, this.height, PANEL_W, PANEL_H, openProgress, closing
		);
	}

	private static double toLocalX(double screenX, PanelTransform xform) {
		return (screenX - xform.centerX()) / Math.max(1e-4, xform.scaleX()) + PANEL_W * 0.5;
	}

	private static double toLocalY(double screenY, PanelTransform xform) {
		return (screenY - xform.centerY()) / Math.max(1e-4, xform.scaleY()) + PANEL_H * 0.5;
	}

	private ScreenAnchor computeLiveCabAnchor() {
		Minecraft mc = this.minecraft;
		if (mc == null || mc.gameRenderer == null) {
			return initialAnchor;
		}
		Camera cam = mc.gameRenderer.mainCamera();
		if (cam == null || !cam.isInitialized()) {
			return initialAnchor;
		}
		ClientWorldState ws = Sector0ClientMod.worldState();
		VehicleAssetRegistry assets = Sector0ClientMod.assetRegistry();
		VehicleClientEntity veh = ws.vehicle(vehicleId).orElse(null);
		if (veh == null) {
			return initialAnchor;
		}
		try {
			VehicleAssets va = assets.get(veh.specId());
			CabRadioDef cabRadio = va.spec().cabRadio();
			if (cabRadio == null) {
				return initialAnchor;
			}
			InterpolatedVehiclePose pose = Sector0WorldRenderer.interpolatePoseNs(
				veh, va, Sector0WorldRenderer.frameTimeNs()
			);
			String panelBone = pose.hullBones().containsKey(cabRadio.panelBone())
				? cabRadio.panelBone()
				: cabRadio.parentBone();
			double[] centerW = pose.toWorldPoint(panelBone, cabRadio.centerU(), 1.8f);
			Vec3 camEye = cam.position();
			Vector3f camRel = new Vector3f(
				(float) (centerW[0] - camEye.x),
				(float) (centerW[1] - camEye.y),
				(float) (centerW[2] - camEye.z)
			);
			float invU = 1.0f / Math.max(va.spec().unitsPerMeter(), 1.0f);
			float[] heU = cabRadio.halfExtentsU();
			float radiusM = (float) Math.hypot(heU[0] * invU, heU[1] * invU);
			Matrix4f viewProj = cam.getViewRotationProjectionMatrix(new Matrix4f());
			return RadioInteractionResolver.projectCabRadioAnchor(camRel, radiusM, viewProj, this.width, this.height);
		} catch (RuntimeException ignored) {
			return initialAnchor;
		}
	}
}

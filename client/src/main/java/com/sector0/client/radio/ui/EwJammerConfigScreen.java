package com.sector0.client.radio.ui;

import com.mojang.blaze3d.platform.cursor.CursorTypes;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Limits;
import com.sector0.client.protocol.Sector0Messages.EwJammerConfig;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.RadioClientState;
import com.sector0.client.radio.RadioInteractionResolver;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.GuardedToggleState;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.HardwareIcon;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.PanelTheme;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.PanelTransform;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.Pseudo3DButton;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.Pseudo3DGuardedToggle;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.Pseudo3DKnob;
import com.sector0.client.state.ClientWorldState;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.network.chat.Component;

/**
 * Dual-mode ({@code UAV} ↔ {@code RF}) pseudo-3D EW jammer control deck with backlit mode buttons,
 * live RF spectrum + movable suppression curtain, {@code NARROW}/{@code WIDE} bandwidth selectors,
 * and a 2-phase red flip-guard {@code TX} toggle switch.
 */
public final class EwJammerConfigScreen extends Screen {
	public static final int PANEL_W = 356;
	public static final int PANEL_H = 206;
	public static final float OPEN_DURATION_S = 0.30f;
	public static final float CLOSE_DURATION_S = 0.22f;

	private static final int BW_NARROW_TOTAL_KHZ = 1_000;
	private static final int BW_WIDE_TOTAL_KHZ = 24_000;
	private static final int SPECTRUM_X = 142;
	private static final int SPECTRUM_Y = 18;
	private static final int SPECTRUM_W = 138;
	private static final int SPECTRUM_H = 64;
	private static final double WORLD_AUTO_CLOSE_DIST_SQ = 4.2 * 4.2;
	private static final long LOCAL_ACTIVE_SYNC_HOLD_MS = 350L;

	public record EwPowerStatus(boolean externalGenerator, float batteryRatio01) {
		public static EwPowerStatus fromEntry(EwJammerEntry entry) {
			if (entry == null) {
				return new EwPowerStatus(false, 1.0f);
			}
			float raw = entry.batteryRatio();
			if (!Float.isFinite(raw)) {
				return new EwPowerStatus(false, 1.0f);
			}
			if (raw < 0.0f) {
				return new EwPowerStatus(true, 1.0f);
			}
			return new EwPowerStatus(false, Math.clamp(raw, 0.0f, 1.0f));
		}
	}

	private final int jammerId;
	private final PanelTheme theme = PanelTheme.EW_OLIVE_ARMOR;

	private float openProgress;
	private boolean closing;
	private long lastFrameNs;
	private long localActiveHoldUntilMs;

	private boolean txActive;
	private int jamMode = RadioClientState.JAM_MODE_UAV_ONLY;
	private int rfSubMode = RadioClientState.JAM_MODE_RADIO_NARROW;
	private int centerFreqKhz = RadioClientState.DEFAULT_FREQ_KHZ;
	private float batteryRatio = 1.0f;
	private boolean externalGenerator;
	private float rfDimVisual = 0.36f;

	private Pseudo3DButton uavButton;
	private Pseudo3DButton rfButton;
	private Pseudo3DButton narrowButton;
	private Pseudo3DButton wideButton;
	private Pseudo3DKnob freqKnob;
	private Pseudo3DGuardedToggle guardedTxToggle;

	public EwJammerConfigScreen(int jammerId) {
		super(Component.empty());
		this.jammerId = Math.max(0, jammerId);
		syncFromEntry(resolveEntry());
		buildWidgets();
	}

	private EwJammerEntry resolveEntry() {
		RadioClientState rs = Sector0ClientMod.radioClientState();
		if (jammerId == 0) {
			int localId = Sector0ClientMod.worldState().localPlayerEntityId();
			return rs.carriedJammer(localId).orElse(null);
		}
		return rs.jammer(jammerId).orElse(null);
	}

	private void syncFromEntry(EwJammerEntry entry) {
		EwPowerStatus power = EwPowerStatus.fromEntry(entry);
		externalGenerator = power.externalGenerator();
		batteryRatio = power.batteryRatio01();
		if (entry == null) {
			txActive = false;
			jamMode = RadioClientState.JAM_MODE_UAV_ONLY;
			rfSubMode = RadioClientState.JAM_MODE_RADIO_NARROW;
			centerFreqKhz = RadioClientState.DEFAULT_FREQ_KHZ;
		} else {
			txActive = entry.active();
			jamMode = entry.jamMode();
			if (jamMode == RadioClientState.JAM_MODE_RADIO_WIDE) {
				rfSubMode = RadioClientState.JAM_MODE_RADIO_WIDE;
			} else if (jamMode == RadioClientState.JAM_MODE_RADIO_NARROW) {
				rfSubMode = RadioClientState.JAM_MODE_RADIO_NARROW;
			}
			centerFreqKhz = RadioClientState.clampFreqKhz(entry.centerFreqKhz());
		}
		rfDimVisual = isRfMode() ? 1.0f : 0.36f;
	}

	public static boolean reconcileServerActive(
		boolean currentTxActive,
		boolean serverActive,
		GuardedToggleState toggleState,
		long nowMs,
		long holdUntilMs
	) {
		if (toggleState != null && toggleState.isAnimating()) {
			return currentTxActive;
		}
		if (nowMs < holdUntilMs) {
			return currentTxActive;
		}
		if (serverActive != currentTxActive) {
			if (toggleState != null) {
				toggleState.snap(serverActive);
			}
			return serverActive;
		}
		return currentTxActive;
	}

	private void buildWidgets() {
		uavButton = new Pseudo3DButton(
			18, 18, 54, 46, "UAV", HardwareIcon.UAV, true, 0xFF38D4FF, false,
			() -> selectMode(RadioClientState.JAM_MODE_UAV_ONLY)
		);
		rfButton = new Pseudo3DButton(
			78, 18, 54, 46, "RF", HardwareIcon.RF, true, 0xFFFF4A2A, false,
			() -> selectMode(rfSubMode)
		);
		narrowButton = new Pseudo3DButton(
			152, 96, 61, 26, "NARROW", HardwareIcon.NARROW, true, 0xFF3EE86C, false,
			() -> selectRfBandwidth(RadioClientState.JAM_MODE_RADIO_NARROW)
		);
		wideButton = new Pseudo3DButton(
			219, 96, 61, 26, "WIDE", HardwareIcon.WIDE, true, 0xFFFF5A2E, true,
			() -> selectRfBandwidth(RadioClientState.JAM_MODE_RADIO_WIDE)
		);
		freqKnob = new Pseudo3DKnob("FREQ", 48, 132, 20, false, (steps, fine) -> {
			adjustCenterFrequency(steps, fine);
		});
		freqKnob.setNormalizedValue(freqNorm(), true);

		guardedTxToggle = new Pseudo3DGuardedToggle(290, 18, 48, 170, txActive, active -> {
			txActive = active;
			sendConfig();
		});

		boolean rf = isRfMode();
		uavButton.snapState(!rf, !rf);
		rfButton.snapState(rf, rf);
		narrowButton.snapState(rf && rfSubMode == RadioClientState.JAM_MODE_RADIO_NARROW,
			rfSubMode == RadioClientState.JAM_MODE_RADIO_NARROW);
		wideButton.snapState(rf && rfSubMode == RadioClientState.JAM_MODE_RADIO_WIDE,
			rfSubMode == RadioClientState.JAM_MODE_RADIO_WIDE);
	}

	private boolean isRfMode() {
		return jamMode != RadioClientState.JAM_MODE_UAV_ONLY;
	}

	private int currentHalfBwKhz() {
		return rfSubMode == RadioClientState.JAM_MODE_RADIO_WIDE ? 12_000 : 500;
	}

	private float freqNorm() {
		return (centerFreqKhz - Sector0Limits.RADIO_FREQ_MIN_KHZ)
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
		Minecraft mc = this.minecraft;
		ClientWorldState ws = Sector0ClientMod.worldState();
		if (mc == null || mc.player == null) {
			closeNow();
			return;
		}
		if (RadioInteractionResolver.isIncapacitated(ws, mc.player.getId())) {
			closeNow();
			return;
		}
		if (jammerId == 0) {
			if (ws.localSeat().isPresent()) {
				closeNow();
				return;
			}
			String heldId = EquipmentAssetRegistry.resolveEquippedId(
				mc.player.getMainHandItem(), mc.player.getOffhandItem()
			).orElse(null);
			if (!EquipmentAssetRegistry.ID_EW_JAMMER_DOME.equals(heldId)) {
				closeNow();
				return;
			}
			EwJammerEntry live = resolveEntry();
			if (live != null) {
				EwPowerStatus power = EwPowerStatus.fromEntry(live);
				externalGenerator = power.externalGenerator();
				batteryRatio = power.batteryRatio01();
				txActive = reconcileServerActive(
					txActive, live.active(), guardedTxToggle.state(),
					System.currentTimeMillis(), localActiveHoldUntilMs
				);
			}
		} else {
			EwJammerEntry live = resolveEntry();
			if (live == null || live.justDestroyed() || live.hpRatio() <= 0.0f) {
				closeNow();
				return;
			}
			EwJammerEntry resolved = RadioInteractionResolver.resolveInterpolatedJammerEntry(
				live, ws, Sector0ClientMod.assetRegistry(),
				com.sector0.client.render.Sector0WorldRenderer.frameTimeNs()
			);
			double[] pos = resolved.pos();
			double dx = pos[0] - mc.player.getX();
			double dy = pos[1] - mc.player.getEyeY();
			double dz = pos[2] - mc.player.getZ();
			if (dx * dx + dy * dy + dz * dz > WORLD_AUTO_CLOSE_DIST_SQ) {
				closeNow();
				return;
			}
			EwPowerStatus power = EwPowerStatus.fromEntry(resolved);
			externalGenerator = power.externalGenerator();
			batteryRatio = power.batteryRatio01();
			txActive = reconcileServerActive(
				txActive, resolved.active(), guardedTxToggle.state(),
				System.currentTimeMillis(), localActiveHoldUntilMs
			);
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
				closeNow();
				return;
			}
		} else if (openProgress < 1.0f) {
			openProgress = Math.min(1.0f, openProgress + dtSec / OPEN_DURATION_S);
		}

		updateWidgetStates(dtSec);

		PanelTransform xform = Pseudo3DUiToolkit.computeBottomRiseTransform(
			this.width, this.height, PANEL_W, PANEL_H, openProgress, closing
		);

		gfx.fill(0, 0, this.width, this.height, Pseudo3DUiToolkit.applyAlpha(0xFF000000, xform.bgDimAlpha()));

		double lx = toLocalX(gfx.mouseX(), xform);
		double ly = toLocalY(gfx.mouseY(), xform);
		if (!closing) {
			if (freqKnob.contains(lx, ly) || freqKnob.isDragging()) {
				gfx.requestCursor(CursorTypes.RESIZE_EW);
			} else if (uavButton.contains(lx, ly) || rfButton.contains(lx, ly)
				|| narrowButton.contains(lx, ly) || wideButton.contains(lx, ly)
				|| guardedTxToggle.contains(lx, ly)) {
				gfx.requestCursor(CursorTypes.POINTING_HAND);
			} else {
				gfx.requestCursor(CursorTypes.ARROW);
			}
		}

		double timeSec = (System.currentTimeMillis() & 0xFFFFFL) * 0.001;
		float a = xform.alpha();
		boolean rf = isRfMode();

		gfx.pose().pushMatrix();
		gfx.pose().translate(xform.centerX(), xform.centerY());
		gfx.pose().scale(xform.scaleX(), xform.scaleY());
		gfx.pose().translate(-PANEL_W * 0.5f, -PANEL_H * 0.5f);

		Pseudo3DUiToolkit.drawHardwareChassis(gfx, 0, 0, PANEL_W, PANEL_H, theme, a);

		// Mode selector buttons (UAV blue <-> RF red/amber)
		uavButton.render(gfx, this.font, theme, timeSec, uavButton.contains(lx, ly), true, 1.0f, a);
		rfButton.render(gfx, this.font, theme, timeSec, rfButton.contains(lx, ly), true, 1.0f, a);

		// RF tuning section (cleanly dims when UAV mode is active)
		RadioWaveVisualizer.renderCompactJammerSpectrum(
			gfx, this.font,
			SPECTRUM_X, SPECTRUM_Y, SPECTRUM_W, SPECTRUM_H,
			Sector0ClientMod.radioClientState(),
			centerFreqKhz, currentHalfBwKhz(), rf, txActive, theme, timeSec, rfDimVisual, a
		);

		renderFreqReadoutBox(gfx, a * rfDimVisual, rf);
		narrowButton.render(gfx, this.font, theme, timeSec, narrowButton.contains(lx, ly), rf, rfDimVisual, a);
		wideButton.render(gfx, this.font, theme, timeSec, wideButton.contains(lx, ly), rf, rfDimVisual, a);
		freqKnob.render(gfx, this.font, theme, freqKnob.contains(lx, ly), rf, rfDimVisual, a);

		// Power source / battery indicator (6-seg LED bar or EXT icon)
		renderPowerBar(gfx, a);

		// Guarded red-cap TX toggle switch on right side
		guardedTxToggle.render(gfx, this.font, theme, timeSec, guardedTxToggle.contains(lx, ly), a);

		gfx.pose().popMatrix();
	}

	private void updateWidgetStates(float dtSec) {
		boolean rf = isRfMode();
		float targetDim = rf ? 1.0f : 0.36f;
		if (Float.isFinite(dtSec) && dtSec > 0.0f) {
			float step = dtSec / 0.14f;
			rfDimVisual = rfDimVisual < targetDim
				? Math.min(targetDim, rfDimVisual + step)
				: Math.max(targetDim, rfDimVisual - step);
		}

		uavButton.setLit(!rf);
		uavButton.setLatched(!rf);
		rfButton.setLit(rf);
		rfButton.setLatched(rf);

		boolean narrowSel = rfSubMode == RadioClientState.JAM_MODE_RADIO_NARROW;
		narrowButton.setLit(rf && narrowSel);
		narrowButton.setLatched(rf && narrowSel);
		wideButton.setLit(rf && !narrowSel);
		wideButton.setLatched(rf && !narrowSel);

		uavButton.tick(dtSec);
		rfButton.tick(dtSec);
		narrowButton.tick(dtSec);
		wideButton.tick(dtSec);
		freqKnob.tick(dtSec);
		guardedTxToggle.tick(dtSec);
	}

	private void renderFreqReadoutBox(GuiGraphicsExtractor gfx, float effAlpha, boolean rf) {
		int rx = 86;
		int ry = 96;
		int rw = 58;
		int rh = 26;
		gfx.fill(rx, ry, rx + rw, ry + rh, Pseudo3DUiToolkit.applyAlpha(theme.glassBgArgb(), effAlpha));
		gfx.outline(rx, ry, rw, rh, Pseudo3DUiToolkit.applyAlpha(0xFF060809, effAlpha));
		gfx.horizontalLine(rx, rx + rw - 1, ry + rh - 1, Pseudo3DUiToolkit.applyAlpha(theme.bezelRimArgb(), effAlpha));

		String label = Pseudo3DUiToolkit.formatFreqLabel(centerFreqKhz);
		int segScale = 2;
		int tw = Pseudo3DUiToolkit.measureSevenSegmentWidth(label, segScale);
		int th = Pseudo3DUiToolkit.measureSevenSegmentHeight(segScale);
		int tx = rx + (rw - tw) / 2;
		int ty = ry + (rh - th) / 2;
		int litCol = rf ? (txActive ? 0xFFFF5238 : 0xFFFF8842) : 0xFF424A48;
		Pseudo3DUiToolkit.drawSevenSegmentDigits(
			gfx, label, tx, ty, segScale,
			Pseudo3DUiToolkit.applyAlpha(litCol, effAlpha),
			Pseudo3DUiToolkit.applyAlpha(litCol, effAlpha * 0.14f)
		);
	}

	private void renderPowerBar(GuiGraphicsExtractor gfx, float alpha) {
		int bx = 152;
		int by = 152;
		if (externalGenerator) {
			Pseudo3DUiToolkit.drawIcon(gfx, HardwareIcon.EXT_BOLT, bx, by - 2, 14, Pseudo3DUiToolkit.applyAlpha(0xFF54F278, alpha));
			if (this.font != null) {
				gfx.text(this.font, "EXT", bx + 16, by + 1, Pseudo3DUiToolkit.applyAlpha(0xFF54F278, alpha), false);
			}
			Pseudo3DUiToolkit.drawLedLevelBar(gfx, bx + 44, by, 6, 8, 8, 2, 1.0f, 0xFF54F278, 0, alpha);
		} else {
			int barCol = batteryRatio < 0.25f ? 0xFFFF4A2A : (batteryRatio < 0.50f ? 0xFFFFB238 : 0xFF54F278);
			Pseudo3DUiToolkit.drawLedLevelBar(gfx, bx, by, 6, 12, 8, 2, batteryRatio, barCol, 0, alpha);
		}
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
		if (uavButton.mouseClicked(lx, ly, btn, true)) {
			return true;
		}
		if (rfButton.mouseClicked(lx, ly, btn, true)) {
			return true;
		}
		if (narrowButton.mouseClicked(lx, ly, btn, isRfMode())) {
			return true;
		}
		if (wideButton.mouseClicked(lx, ly, btn, isRfMode())) {
			return true;
		}
		if (guardedTxToggle.mouseClicked(lx, ly, btn)) {
			localActiveHoldUntilMs = System.currentTimeMillis() + LOCAL_ACTIVE_SYNC_HOLD_MS;
			return true;
		}
		if (freqKnob.mouseClicked(lx, ly, btn, isRfMode())) {
			return true;
		}
		// Clicking inside spectrum bar jumps suppression curtain directly to clicked frequency
		if (btn == 0 && isRfMode()
			&& lx >= SPECTRUM_X + 6 && lx <= SPECTRUM_X + SPECTRUM_W - 6
			&& ly >= SPECTRUM_Y + 2 && ly <= SPECTRUM_Y + SPECTRUM_H - 6) {
			float norm = (float) ((lx - (SPECTRUM_X + 7)) / Math.max(1.0, SPECTRUM_W - 14));
			int rawKhz = Math.round(Sector0Limits.RADIO_FREQ_MIN_KHZ
				+ Math.clamp(norm, 0.0f, 1.0f) * (Sector0Limits.RADIO_FREQ_MAX_KHZ - Sector0Limits.RADIO_FREQ_MIN_KHZ));
			int snapped = Pseudo3DUiToolkit.quantizeFreqStep(rawKhz, 0, isShiftHeld());
			if (snapped != centerFreqKhz) {
				centerFreqKhz = snapped;
				freqKnob.setNormalizedValue(freqNorm(), false);
				Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.RADIO_KNOB_TICK, 0.72f, 1.0f);
				sendConfig();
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
		if (freqKnob.mouseDragged(lx, ly, isShiftHeld(), isRfMode())) {
			return true;
		}
		return super.mouseDragged(event, dragX, dragY);
	}

	@Override
	public boolean mouseReleased(MouseButtonEvent event) {
		int btn = event.isLeftMouse() ? 0 : (event.isRightMouse() ? 1 : event.button());
		boolean handled = uavButton.mouseReleased(btn)
			| rfButton.mouseReleased(btn)
			| narrowButton.mouseReleased(btn)
			| wideButton.mouseReleased(btn)
			| freqKnob.mouseReleased(btn);
		return handled || super.mouseReleased(event);
	}

	@Override
	public boolean mouseScrolled(double mouseX, double mouseY, double scrollX, double scrollY) {
		if (closing || !isRfMode()) {
			return true;
		}
		PanelTransform xform = currentTransform();
		double lx = toLocalX(mouseX, xform);
		double ly = toLocalY(mouseY, xform);
		if (freqKnob.mouseScrolled(lx, ly, scrollY, isShiftHeld(), true)) {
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

	@Override
	public void removed() {
		guardedTxToggle.flushPendingOnClose();
		super.removed();
	}

	private void startClosing() {
		if (!closing) {
			closing = true;
			freqKnob.mouseReleased(0);
			guardedTxToggle.flushPendingOnClose();
		}
	}

	private void closeNow() {
		guardedTxToggle.flushPendingOnClose();
		if (this.minecraft != null) {
			this.minecraft.gui.setScreen(null);
		}
	}

	private void selectMode(int targetMode) {
		if (targetMode == RadioClientState.JAM_MODE_UAV_ONLY) {
			jamMode = RadioClientState.JAM_MODE_UAV_ONLY;
		} else {
			rfSubMode = targetMode == RadioClientState.JAM_MODE_RADIO_WIDE
				? RadioClientState.JAM_MODE_RADIO_WIDE
				: RadioClientState.JAM_MODE_RADIO_NARROW;
			jamMode = rfSubMode;
		}
		Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.RADIO_BUTTON_PRESS, 0.80f, isRfMode() ? 1.06f : 0.96f);
		sendConfig();
	}

	private void selectRfBandwidth(int mode) {
		if (!isRfMode()) {
			return;
		}
		rfSubMode = mode;
		jamMode = mode;
		Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.RADIO_BUTTON_PRESS, 0.78f, mode == RadioClientState.JAM_MODE_RADIO_WIDE ? 0.92f : 1.08f);
		sendConfig();
	}

	private void adjustCenterFrequency(int steps, boolean fineShift) {
		if (!isRfMode() || steps == 0) {
			return;
		}
		int next = Pseudo3DUiToolkit.quantizeFreqStep(centerFreqKhz, steps, fineShift);
		if (next != centerFreqKhz) {
			centerFreqKhz = next;
			freqKnob.setNormalizedValue(freqNorm(), false);
			sendConfig();
		}
	}

	private void sendConfig() {
		localActiveHoldUntilMs = System.currentTimeMillis() + LOCAL_ACTIVE_SYNC_HOLD_MS;
		int bwKhz = jamMode == RadioClientState.JAM_MODE_UAV_ONLY
			? 0
			: (jamMode == RadioClientState.JAM_MODE_RADIO_WIDE ? BW_WIDE_TOTAL_KHZ : BW_NARROW_TOTAL_KHZ);
		Sector0Network.send(new EwJammerConfig(jammerId, txActive, jamMode, centerFreqKhz, bwKhz));
	}

	private boolean isShiftHeld() {
		return this.minecraft != null && this.minecraft.hasShiftDown();
	}

	private PanelTransform currentTransform() {
		return Pseudo3DUiToolkit.computeBottomRiseTransform(
			this.width, this.height, PANEL_W, PANEL_H, openProgress, closing
		);
	}

	private static double toLocalX(double screenX, PanelTransform xform) {
		return (screenX - xform.centerX()) / Math.max(1e-4, xform.scaleX()) + PANEL_W * 0.5;
	}

	private static double toLocalY(double screenY, PanelTransform xform) {
		return (screenY - xform.centerY()) / Math.max(1e-4, xform.scaleY()) + PANEL_H * 0.5;
	}
}

package com.sector0.client.radio.ui;

import com.sector0.client.protocol.Sector0Limits;
import com.sector0.client.protocol.Sector0Messages.JammedBand;
import com.sector0.client.protocol.Sector0Messages.RadioSpectrumSnapshot;
import com.sector0.client.protocol.Sector0Messages.SpectrumPeak;
import com.sector0.client.radio.RadioClientState;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.PanelTheme;
import java.util.List;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;

/**
 * Live 3-layer radio wave &amp; spectrum analyzer renderer:
 * <ul>
 *   <li>{@link #renderFullAnalyzer} — recessed glass window for {@link VehicleRadioScreen}:
 *       panoramic {@code 30..108} peaks + red EW jam curtains, live 128-sample PCM phosphor oscilloscope,
 *       and spring-damped glowing dial needle + lock LED.</li>
 *   <li>{@link #renderCompactJammerSpectrum} — live {@code 30..108} spectrum with movable/resizable
 *       red suppression curtain for {@link EwJammerConfigScreen}.</li>
 *   <li>{@link #renderMiniLcdWave} — compact monochrome live PCM oscilloscope + 5-bar S-meter
 *       reused by Task 10 {@code TacticalRadioScreen} (zero enemy frequency leaks).</li>
 * </ul>
 */
public final class RadioWaveVisualizer {
	private static final int[] SCALE_MARKS_KHZ = {30_000, 50_000, 70_000, 88_000, 108_000};
	private static final String[] SCALE_LABELS = {"30", "50", "70", "88", "108"};
	private static final float NEEDLE_SPRING_TAU_S = 0.045f;

	private RadioWaveVisualizer() {
	}

	public static float stepDialNeedle(float currentFreqKhz, int targetFreqKhz, float dtSec) {
		float cur = Float.isFinite(currentFreqKhz) ? currentFreqKhz : targetFreqKhz;
		float target = RadioClientState.clampFreqKhz(targetFreqKhz);
		if (!Float.isFinite(dtSec) || dtSec <= 0.0f) {
			return cur;
		}
		float alpha = 1.0f - (float) Math.exp(-dtSec / NEEDLE_SPRING_TAU_S);
		return cur + (target - cur) * alpha;
	}

	public static void renderFullAnalyzer(
		GuiGraphicsExtractor gfx,
		Font font,
		int x,
		int y,
		int w,
		int h,
		RadioClientState radioState,
		int tunedFreqKhz,
		float needleFreqKhz,
		boolean powerOn,
		PanelTheme theme,
		double timeSec,
		float alpha,
		float[] scratchOsc
	) {
		drawRecessedGlassWindow(gfx, x, y, w, h, theme, alpha);

		int padX = 8;
		int bandLeft = x + padX;
		int bandRight = x + w - padX;
		int bandW = Math.max(20, bandRight - bandLeft);

		int bandTop = y + 5;
		int bandH = Math.max(22, Math.round(h * 0.41f));
		int bandBottom = bandTop + bandH;
		int scaleY = bandBottom + 1;
		int dividerY = scaleY + 9;
		int oscTop = dividerY + 3;
		int oscH = Math.max(18, (y + h - 4) - oscTop);

		// Etched scale divider & graticule grid
		gfx.horizontalLine(x + 4, x + w - 5, dividerY, Pseudo3DUiToolkit.applyAlpha(theme.bezelRimArgb(), alpha * 0.7f));
		for (int gx = bandLeft; gx <= bandRight; gx += Math.max(12, bandW / 10)) {
			gfx.verticalLine(gx, bandTop, bandBottom - 1, Pseudo3DUiToolkit.applyAlpha(0xFF1F2823, alpha * 0.45f));
			gfx.verticalLine(gx, oscTop, oscTop + oscH - 1, Pseudo3DUiToolkit.applyAlpha(0xFF1F2823, alpha * 0.45f));
		}
		gfx.horizontalLine(bandLeft, bandRight, oscTop + oscH / 2, Pseudo3DUiToolkit.applyAlpha(0xFF28342D, alpha * 0.55f));

		// Scale ticks & minimal numbers (30 50 70 88 108)
		for (int i = 0; i < SCALE_MARKS_KHZ.length; i++) {
			int mx = freqToScreenX(SCALE_MARKS_KHZ[i], bandLeft, bandW);
			gfx.verticalLine(mx, bandBottom - 3, bandBottom + 1, Pseudo3DUiToolkit.applyAlpha(theme.labelStampArgb(), alpha * 0.75f));
			if (font != null) {
				String lbl = SCALE_LABELS[i];
				int lw = font.width(lbl);
				int lx = Math.clamp(mx - lw / 2, x + 3, x + w - lw - 3);
				int lCol = SCALE_MARKS_KHZ[i] == 88_000 ? theme.primaryAccentArgb() : theme.labelStampArgb();
				gfx.text(font, lbl, lx, scaleY, Pseudo3DUiToolkit.applyAlpha(lCol, alpha * (powerOn ? 0.85f : 0.42f)), false);
			}
		}

		RadioSpectrumSnapshot snap = (powerOn && radioState != null)
			? radioState.spectrumSnapshot(RadioClientState.DEVICE_VEHICLE).orElse(null)
			: null;
		float signalQ = snap != null ? snap.signalQ() : 0.0f;
		float detune01 = snap != null ? snap.detune01() : 0.0f;
		float jammer01 = snap != null ? snap.jammer01() : 0.0f;
		int rxKind = snap != null ? snap.rxKind() : RadioClientState.RX_KIND_NONE;

		if (powerOn) {
			// Layer 1: Panoramic frequency band peaks & red EW jam curtains
			renderSpectrumPeaks(gfx, bandLeft, bandTop + 2, bandW, bandH - 4, snap != null ? snap.peaks() : List.of(), theme, timeSec, alpha);
			if (snap != null) {
				for (JammedBand jb : snap.jammedBands()) {
					renderJamCurtain(
						gfx, bandLeft, bandTop + 1, bandW, bandH - 2,
						jb.centerKhz(), jb.halfBwKhz(), jb.intensityU8() / 255.0f,
						timeSec, alpha
					);
				}
			}

			// Layer 2: Live 128-sample PCM phosphor oscilloscope
			float[] samples = scratchOsc != null && scratchOsc.length >= 64
				? scratchOsc
				: new float[RadioClientState.OSCILLOSCOPE_SAMPLES];
			if (radioState != null) {
				radioState.copyRecentOscilloscopeSamples(samples);
			}
			renderPhosphorOscilloscope(
				gfx, bandLeft, oscTop, bandW, oscH,
				samples, signalQ, detune01, jammer01, rxKind, theme, timeSec, alpha
			);
		} else {
			// Unpowered faint flat line
			int midY = oscTop + oscH / 2;
			gfx.horizontalLine(bandLeft, bandRight, midY, Pseudo3DUiToolkit.applyAlpha(0x3878848A, alpha));
		}

		// Layer 3: Spring-damped glowing dial needle + lock LED
		int needleX = freqToScreenX(Math.round(needleFreqKhz), bandLeft, bandW);
		int needleCol = powerOn
			? (jammer01 >= 0.35f ? 0xFFFF4A2A : theme.primaryAccentArgb())
			: 0xFF5A6268;
		gfx.verticalLine(needleX + 2, bandTop, bandBottom + 2, Pseudo3DUiToolkit.applyAlpha(0x66000000, alpha));
		if (powerOn) {
			gfx.fill(needleX - 1, bandTop, needleX + 2, bandBottom + 1, Pseudo3DUiToolkit.applyAlpha(needleCol, alpha * 0.25f));
		}
		gfx.verticalLine(needleX, bandTop, bandBottom + 1, Pseudo3DUiToolkit.applyAlpha(needleCol, alpha * (powerOn ? 0.96f : 0.45f)));
		// Needle top pointer pip
		gfx.fill(needleX - 2, bandTop, needleX + 3, bandTop + 2, Pseudo3DUiToolkit.applyAlpha(needleCol, alpha));

		// Compact lock LED on scale carriage
		boolean locked = powerOn && detune01 < 0.15f && signalQ > 0.25f && rxKind != RadioClientState.RX_KIND_NONE;
		int lockCol = !powerOn
			? 0xFF1D2226
			: (jammer01 >= 0.45f
				? 0xFFFF3428
				: (locked ? (rxKind == RadioClientState.RX_KIND_VOICE ? 0xFF42F0FF : 0xFF54F278) : 0xFF28302A));
		if (locked && powerOn) {
			gfx.fill(needleX - 3, bandBottom - 4, needleX + 4, bandBottom + 2, Pseudo3DUiToolkit.applyAlpha(lockCol, alpha * 0.32f));
		}
		gfx.fill(needleX - 1, bandBottom - 2, needleX + 2, bandBottom + 1, Pseudo3DUiToolkit.applyAlpha(lockCol, alpha));

		drawGlassGlare(gfx, x + 2, y + 2, w - 4, h - 4, alpha);
	}

	public static void renderCompactJammerSpectrum(
		GuiGraphicsExtractor gfx,
		Font font,
		int x,
		int y,
		int w,
		int h,
		RadioClientState radioState,
		int jammerCenterKhz,
		int halfBwKhz,
		boolean rfMode,
		boolean txActive,
		PanelTheme theme,
		double timeSec,
		float dimMul,
		float alpha
	) {
		float effAlpha = alpha * dimMul;
		drawRecessedGlassWindow(gfx, x, y, w, h, theme, effAlpha);

		int padX = 7;
		int left = x + padX;
		int right = x + w - padX;
		int innerW = Math.max(20, right - left);
		int top = y + 5;
		int bandH = Math.max(24, h - 18);
		int bottom = top + bandH;

		for (int gx = left; gx <= right; gx += Math.max(12, innerW / 8)) {
			gfx.verticalLine(gx, top, bottom - 1, Pseudo3DUiToolkit.applyAlpha(0xFF1C2220, effAlpha * 0.55f));
		}
		gfx.horizontalLine(left, right, bottom, Pseudo3DUiToolkit.applyAlpha(0xFF2B3430, effAlpha));

		for (int i = 0; i < SCALE_MARKS_KHZ.length; i++) {
			int mx = freqToScreenX(SCALE_MARKS_KHZ[i], left, innerW);
			gfx.verticalLine(mx, bottom - 2, bottom + 2, Pseudo3DUiToolkit.applyAlpha(theme.labelStampArgb(), effAlpha * 0.75f));
			if (font != null) {
				String lbl = SCALE_LABELS[i];
				int lw = font.width(lbl);
				int lx = Math.clamp(mx - lw / 2, x + 3, x + w - lw - 3);
				gfx.text(font, lbl, lx, bottom + 3, Pseudo3DUiToolkit.applyAlpha(theme.labelStampArgb(), effAlpha * 0.8f), false);
			}
		}

		RadioSpectrumSnapshot snap = radioState != null
			? radioState.spectrumSnapshot(RadioClientState.DEVICE_JAMMER).orElse(null)
			: null;
		if (snap != null) {
			renderSpectrumPeaks(gfx, left, top + 2, innerW, bandH - 3, snap.peaks(), theme, timeSec, effAlpha);
			for (JammedBand jb : snap.jammedBands()) {
				renderJamCurtain(
					gfx, left, top + 2, innerW, bandH - 3,
					jb.centerKhz(), jb.halfBwKhz(), (jb.intensityU8() / 255.0f) * 0.45f,
					timeSec, effAlpha
				);
			}
		}

		// Target suppression curtain controlled by FREQ knob & NARROW/WIDE switch
		if (rfMode) {
			float intensity = txActive ? Pseudo3DUiToolkit.computePulse01(timeSec) : 0.48f;
			renderJamCurtain(gfx, left, top + 1, innerW, bandH - 1, jammerCenterKhz, halfBwKhz, intensity, timeSec, effAlpha);
			int cx = freqToScreenX(jammerCenterKhz, left, innerW);
			gfx.verticalLine(cx, top, bottom, Pseudo3DUiToolkit.applyAlpha(txActive ? 0xFFFF6648 : 0xFFCC4A36, effAlpha));
		}

		drawGlassGlare(gfx, x + 2, y + 2, w - 4, h - 4, effAlpha);
	}

	/**
	 * Compact monochrome live PCM oscilloscope + 5-bar S-meter for Task 10 {@code TacticalRadioScreen}.
	 * Strictly omits enemy frequency peaks (anti-cheat invariant).
	 */
	public static void renderMiniLcdWave(
		GuiGraphicsExtractor gfx,
		int x,
		int y,
		int width,
		int height,
		float[] oscSamples,
		float signalQ,
		float jammer01,
		boolean powerOn,
		boolean txActive,
		int primaryArgb,
		double timeSec
	) {
		if (width < 12 || height < 8) {
			return;
		}
		if (!powerOn) {
			gfx.fill(x, y, x + width, y + height, 0xCC0D120E);
			return;
		}

		int sMeterW = Math.min(18, Math.max(10, width / 5));
		int waveW = Math.max(8, width - sMeterW - 3);
		int waveX = x + 1;
		int midY = y + height / 2;

		int traceCol = jammer01 >= 0.35f
			? 0xFFFF4A2A
			: (txActive ? 0xFFFF5244 : primaryArgb);
		int glowCol = Pseudo3DUiToolkit.applyAlpha(traceCol, 0.28f);

		// Baseline hairline
		gfx.horizontalLine(waveX, waveX + waveW - 1, midY, Pseudo3DUiToolkit.applyAlpha(primaryArgb, 0.22f));

		// Live PCM trace
		int sampleCount = oscSamples != null ? oscSamples.length : 0;
		float ampPx = Math.max(2.0f, (height - 4) * 0.46f);
		int prevY = midY;
		for (int px = 0; px < waveW; px++) {
			float sample;
			if (txActive) {
				sample = (float) (0.55 * Math.sin(timeSec * 28.0 + px * 0.42) + 0.25 * Math.sin(timeSec * 67.0 + px * 0.9));
			} else if (sampleCount > 0) {
				int idx = Math.min(sampleCount - 1, (px * sampleCount) / Math.max(1, waveW));
				sample = Float.isFinite(oscSamples[idx]) ? Math.clamp(oscSamples[idx], -1.0f, 1.0f) : 0.0f;
			} else {
				sample = 0.0f;
			}
			if (jammer01 >= 0.25f) {
				float saw = (((px * 7 + (int) (timeSec * 45.0)) & 7) / 3.5f) - 1.0f;
				sample = Math.clamp(sample * (1.0f - jammer01 * 0.45f) + saw * jammer01 * 0.7f, -1.0f, 1.0f);
			}
			int sy = Math.clamp(midY - Math.round(sample * ampPx), y + 1, y + height - 2);
			int y0 = Math.min(prevY, sy);
			int y1 = Math.max(prevY, sy);
			gfx.fill(waveX + px, Math.max(y + 1, y0 - 1), waveX + px + 1, Math.min(y + height - 1, y1 + 2), glowCol);
			gfx.fill(waveX + px, y0, waveX + px + 1, y1 + 1, traceCol);
			prevY = sy;
		}

		// 5-bar S-meter on right edge
		int meterX = x + waveW + 3;
		int bars = 5;
		int barGap = 1;
		int barW = Math.max(1, (sMeterW - (bars - 1) * barGap) / bars);
		int litBars = txActive
			? bars
			: (jammer01 >= 0.55f ? (((int) (timeSec * 6.0) & 1) == 0 ? 5 : 1) : Math.clamp(Math.round(signalQ * bars), 0, bars));
		for (int b = 0; b < bars; b++) {
			int bh = Math.max(2, Math.round(((b + 1) / (float) bars) * (height - 2)));
			int bx = meterX + b * (barW + barGap);
			int by = y + height - 1 - bh;
			boolean lit = b < litBars;
			int col = lit
				? (jammer01 >= 0.45f ? 0xFFFF4A2A : (txActive ? 0xFFFF4838 : primaryArgb))
				: Pseudo3DUiToolkit.applyAlpha(primaryArgb, 0.20f);
			gfx.fill(bx, by, bx + barW, y + height - 1, col);
		}
	}

	private static void renderSpectrumPeaks(
		GuiGraphicsExtractor gfx,
		int left,
		int top,
		int width,
		int height,
		List<SpectrumPeak> peaks,
		PanelTheme theme,
		double timeSec,
		float alpha
	) {
		int bottom = top + height;
		// Subtle ambient RF floor ripple
		for (int px = 0; px < width; px += 3) {
			int n = ((px * 31 + (int) (timeSec * 14.0)) & 3);
			if (n > 0) {
				gfx.fill(left + px, bottom - n, left + px + 2, bottom, Pseudo3DUiToolkit.applyAlpha(theme.primaryAccentArgb(), alpha * 0.16f));
			}
		}
		if (peaks == null || peaks.isEmpty()) {
			return;
		}
		for (SpectrumPeak peak : peaks) {
			if (peak == null) {
				continue;
			}
			int px = freqToScreenX(peak.freqKhz(), left, width);
			float strength = Math.clamp(peak.strengthU8() / 255.0f, 0.05f, 1.0f);
			boolean isVoice = peak.kind() == RadioClientState.RX_KIND_VOICE;
			if (isVoice) {
				strength = Math.clamp(strength * (0.78f + 0.22f * (float) Math.sin(timeSec * 9.5 + peak.freqKhz() * 0.01)), 0.08f, 1.0f);
			}
			int col = isVoice ? 0xFF42F0FF : 0xFFFFB838;
			int peakH = Math.max(3, Math.round(strength * (height - 1)));
			int sideH = Math.max(2, Math.round(peakH * 0.56f));
			int outerH = Math.max(1, Math.round(peakH * 0.28f));

			gfx.fill(px - 3, bottom - outerH, px + 4, bottom, Pseudo3DUiToolkit.applyAlpha(col, alpha * 0.30f));
			gfx.fill(px - 2, bottom - sideH, px + 3, bottom, Pseudo3DUiToolkit.applyAlpha(col, alpha * 0.58f));
			gfx.fill(px - 1, bottom - peakH, px + 2, bottom, Pseudo3DUiToolkit.applyAlpha(col, alpha * 0.94f));
			gfx.fill(px, bottom - peakH, px + 1, bottom - peakH + 2, Pseudo3DUiToolkit.applyAlpha(0xFFFFFFFF, alpha * 0.65f));
		}
	}

	private static void renderJamCurtain(
		GuiGraphicsExtractor gfx,
		int left,
		int top,
		int width,
		int height,
		int centerKhz,
		int halfBwKhz,
		float intensity01,
		double timeSec,
		float alpha
	) {
		int minKhz = Math.max(Sector0Limits.RADIO_FREQ_MIN_KHZ, centerKhz - Math.max(250, halfBwKhz));
		int maxKhz = Math.min(Sector0Limits.RADIO_FREQ_MAX_KHZ, centerKhz + Math.max(250, halfBwKhz));
		int x0 = freqToScreenX(minKhz, left, width);
		int x1 = Math.max(x0 + 4, freqToScreenX(maxKhz, left, width));
		float i = Math.clamp(intensity01, 0.1f, 1.0f);

		gfx.fill(x0, top, x1, top + height, Pseudo3DUiToolkit.applyAlpha(0xFFFF2820, alpha * 0.24f * i));
		// Diagonal red pixel hatch inside suppression band
		int phase = (int) (timeSec * 12.0) % 6;
		for (int hx = x0 - height; hx < x1; hx += 5) {
			for (int dy = 0; dy < height; dy += 2) {
				int px = hx + dy + phase;
				if (px >= x0 && px < x1) {
					gfx.fill(px, top + dy, px + 1, Math.min(top + height, top + dy + 2),
						Pseudo3DUiToolkit.applyAlpha(0xFFFF402A, alpha * 0.42f * i));
				}
			}
		}
		gfx.horizontalLine(x0, x1 - 1, top, Pseudo3DUiToolkit.applyAlpha(0xFFFF4A32, alpha * 0.85f * i));
		gfx.verticalLine(x0, top, top + height - 1, Pseudo3DUiToolkit.applyAlpha(0xFFFF4A32, alpha * 0.72f * i));
		gfx.verticalLine(x1 - 1, top, top + height - 1, Pseudo3DUiToolkit.applyAlpha(0xFFFF4A32, alpha * 0.72f * i));
	}

	private static void renderPhosphorOscilloscope(
		GuiGraphicsExtractor gfx,
		int left,
		int top,
		int width,
		int height,
		float[] samples,
		float signalQ,
		float detune01,
		float jammer01,
		int rxKind,
		PanelTheme theme,
		double timeSec,
		float alpha
	) {
		int midY = top + height / 2;
		float ampPx = Math.max(4.0f, (height - 4) * 0.46f);
		int baseCol = rxKind == RadioClientState.RX_KIND_VOICE
			? 0xFF56F6D0
			: theme.primaryAccentArgb();
		int waveCol = jammer01 >= 0.22f
			? Pseudo3DUiToolkit.lerpArgb(baseCol, 0xFFFF3A24, Math.clamp(jammer01, 0.0f, 1.0f))
			: baseCol;

		// Check if live OpenAL samples carry signal; otherwise synthesize subtle analog carrier/detune beat ripple.
		float rms = 0.0f;
		if (samples != null && samples.length > 0) {
			float sumSq = 0.0f;
			for (float s : samples) {
				if (Float.isFinite(s)) {
					sumSq += s * s;
				}
			}
			rms = (float) Math.sqrt(sumSq / samples.length);
		}

		int prevY = midY;
		for (int px = 0; px < width; px++) {
			float normX = px / (float) Math.max(1, width - 1);
			float s;
			if (rms > 0.008f && samples != null && samples.length > 0) {
				int idx = Math.min(samples.length - 1, Math.round(normX * (samples.length - 1)));
				s = Float.isFinite(samples[idx]) ? Math.clamp(samples[idx] * 1.45f, -1.0f, 1.0f) : 0.0f;
			} else if (signalQ > 0.15f && detune01 > 0.05f) {
				// Detune beat envelope
				double beat = Math.cos(normX * Math.PI * (2.0 + detune01 * 5.0) - timeSec * 8.0);
				s = (float) (0.58 * beat * Math.sin(normX * 42.0 - timeSec * 24.0));
			} else {
				// Empty channel nervous noise ripple
				int hash = ((px * 1103515245 + (int) (timeSec * 36.0) * 12345) >> 16) & 0xFF;
				s = ((hash / 127.5f) - 1.0f) * (0.14f + detune01 * 0.28f);
			}

			if (jammer01 >= 0.20f) {
				double saw = (((normX * 9.0 + timeSec * 5.5) % 1.0) * 2.0 - 1.0);
				s = Math.clamp(s * (1.0f - jammer01 * 0.45f) + (float) saw * jammer01 * 0.85f, -1.0f, 1.0f);
			}

			int sy = Math.clamp(midY - Math.round(s * ampPx), top + 1, top + height - 2);
			int y0 = Math.min(prevY, sy);
			int y1 = Math.max(prevY, sy);
			// Outer phosphor glow + sharp core
			gfx.fill(left + px, Math.max(top, y0 - 1), left + px + 1, Math.min(top + height, y1 + 2),
				Pseudo3DUiToolkit.applyAlpha(waveCol, alpha * 0.24f));
			gfx.fill(left + px, y0, left + px + 1, y1 + 1,
				Pseudo3DUiToolkit.applyAlpha(waveCol, alpha * 0.94f));
			prevY = sy;
		}
	}

	private static void drawRecessedGlassWindow(
		GuiGraphicsExtractor gfx,
		int x,
		int y,
		int w,
		int h,
		PanelTheme theme,
		float alpha
	) {
		gfx.fill(x - 1, y - 1, x + w + 1, y + h + 1, Pseudo3DUiToolkit.applyAlpha(0xFF0A0D0E, alpha));
		gfx.fill(x, y, x + w, y + h, Pseudo3DUiToolkit.applyAlpha(theme.glassBgArgb(), alpha));
		// Recessed top-left inner shadow, bottom-right metallic bezel rim
		gfx.horizontalLine(x, x + w - 1, y, Pseudo3DUiToolkit.applyAlpha(0xFF040607, alpha));
		gfx.verticalLine(x, y, y + h - 1, Pseudo3DUiToolkit.applyAlpha(0xFF040607, alpha));
		gfx.horizontalLine(x, x + w - 1, y + h - 1, Pseudo3DUiToolkit.applyAlpha(theme.bezelRimArgb(), alpha));
		gfx.verticalLine(x + w - 1, y, y + h - 1, Pseudo3DUiToolkit.applyAlpha(theme.bezelRimArgb(), alpha));
	}

	private static void drawGlassGlare(GuiGraphicsExtractor gfx, int x, int y, int w, int h, float alpha) {
		int band = Math.min(26, Math.min(w, h) / 2);
		for (int i = 0; i < band; i += 2) {
			gfx.fill(x + i, y + 1, x + i + 1, y + Math.max(2, band - i), Pseudo3DUiToolkit.applyAlpha(0x10FFFFFF, alpha));
		}
	}

	public static int freqToScreenX(int freqKhz, int leftX, int widthPx) {
		int min = Sector0Limits.RADIO_FREQ_MIN_KHZ;
		int max = Sector0Limits.RADIO_FREQ_MAX_KHZ;
		float norm = (Math.clamp(freqKhz, min, max) - min) / (float) (max - min);
		return leftX + Math.round(norm * Math.max(1, widthPx - 1));
	}
}

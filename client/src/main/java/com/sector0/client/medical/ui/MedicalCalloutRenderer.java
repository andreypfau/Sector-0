package com.sector0.client.medical.ui;

import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.medical.MedicalHoldController;
import java.util.List;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;

/**
 * Renders MLRS {@code renderVehicleCallout}-style dark-glass anchored speech bubbles with
 * accent border and pointer triangle pointing at a 3D limb wound, held item, or ally target.
 */
public final class MedicalCalloutRenderer {
	public static final int ACCENT_TACTICAL = 0xFF6BBF73;
	public static final int ACCENT_AMBER = 0xFFE5B44B;
	public static final int ACCENT_CRIMSON = 0xFFE04848;
	public static final int ACCENT_ICE = 0xFF66C2FF;
	private static final int BG_DARK = 0xC80B1014;

	private MedicalCalloutRenderer() {
	}

	public static void renderHold(GuiGraphicsExtractor gfx, Font font, MedicalHoldController hold, int y) {
		var progress = hold.progress();
		String label = progress == null ? "Ожидание ответа…" : MedicalClientState.zoneNameRu(progress.zone())
			+ "  •  Удерживайте ПКМ";
		int w = Math.min(gfx.guiWidth() - 12, Math.max(180, font.width(label) + 18));
		int x = (gfx.guiWidth() - w) / 2;
		gfx.fill(x, y, x + w, y + 22, BG_DARK);
		gfx.outline(x, y, w, 22, ACCENT_TACTICAL);
		gfx.centeredText(font, label, gfx.guiWidth() / 2, y + 5, 0xFFEAF3F0);
		gfx.fill(x + 2, y + 17, x + 2 + Math.round((w - 4) * hold.fraction()), y + 20, ACCENT_TACTICAL);
	}

	public static void renderAnchoredBubble(
		GuiGraphicsExtractor gfx,
		Font font,
		int tipX,
		int tipY,
		String title,
		List<String> lines,
		int accentArgb,
		int screenW,
		int screenH
	) {
		if (gfx == null || font == null) {
			return;
		}
		String safeTitle = title == null ? "" : title;
		List<String> safeLines = lines == null ? List.of() : lines;
		if (safeTitle.isEmpty() && safeLines.isEmpty()) {
			return;
		}
		int padX = 7;
		int padY = 5;
		int lineH = 10;
		int pointerH = 5;

		int maxW = font.width(safeTitle);
		for (String line : safeLines) {
			if (line != null) {
				maxW = Math.max(maxW, font.width(line));
			}
		}
		int boxW = Math.min(Math.max(48, screenW - 20), maxW + padX * 2);
		int rows = (safeTitle.isEmpty() ? 0 : 1) + safeLines.size();
		int boxH = padY * 2 + rows * lineH + (safeTitle.isEmpty() || safeLines.isEmpty() ? 0 : 3);

		boolean placeBelow = tipY - pointerH - boxH < 8;
		int x0 = Math.clamp(tipX - boxW / 2, 8, Math.max(8, screenW - boxW - 8));
		int y0 = placeBelow
			? Math.clamp(tipY + pointerH, 8, Math.max(8, screenH - boxH - 8))
			: Math.clamp(tipY - pointerH - boxH, 8, Math.max(8, screenH - boxH - pointerH - 8));
		int x1 = x0 + boxW;
		int y1 = y0 + boxH;
		int clampedTipX = Math.clamp(tipX, x0 + 8, x1 - 8);

		// Rounded dark translucent card
		gfx.fill(x0 + 1, y0, x1 - 1, y1, BG_DARK);
		gfx.fill(x0, y0 + 1, x0 + 1, y1 - 1, BG_DARK);
		gfx.fill(x1 - 1, y0 + 1, x1, y1 - 1, BG_DARK);

		int triHalf = pointerH - 1;
		gfx.verticalLine(x0, y0 + 1, y1 - 2, accentArgb);
		gfx.verticalLine(x1 - 1, y0 + 1, y1 - 2, accentArgb);

		if (placeBelow) {
			gfx.horizontalLine(x0 + 1, clampedTipX - triHalf - 1, y0, accentArgb);
			gfx.horizontalLine(clampedTipX + triHalf + 1, x1 - 2, y0, accentArgb);
			gfx.horizontalLine(x0 + 1, x1 - 2, y1 - 1, accentArgb);
			for (int dy = 0; dy < pointerH; dy++) {
				int halfSpan = pointerH - 1 - dy;
				int py = y0 - 1 - dy;
				if (halfSpan > 0) {
					gfx.fill(clampedTipX - halfSpan, py, clampedTipX + halfSpan + 1, py + 1, BG_DARK);
				}
				gfx.fill(clampedTipX - halfSpan, py, clampedTipX - halfSpan + 1, py + 1, accentArgb);
				gfx.fill(clampedTipX + halfSpan, py, clampedTipX + halfSpan + 1, py + 1, accentArgb);
			}
		} else {
			gfx.horizontalLine(x0 + 1, x1 - 2, y0, accentArgb);
			gfx.horizontalLine(x0 + 1, clampedTipX - triHalf - 1, y1 - 1, accentArgb);
			gfx.horizontalLine(clampedTipX + triHalf + 1, x1 - 2, y1 - 1, accentArgb);
			for (int dy = 0; dy < pointerH; dy++) {
				int halfSpan = pointerH - 1 - dy;
				int py = y1 + dy;
				if (halfSpan > 0) {
					gfx.fill(clampedTipX - halfSpan, py, clampedTipX + halfSpan + 1, py + 1, BG_DARK);
				}
				gfx.fill(clampedTipX - halfSpan, py, clampedTipX - halfSpan + 1, py + 1, accentArgb);
				gfx.fill(clampedTipX + halfSpan, py, clampedTipX + halfSpan + 1, py + 1, accentArgb);
			}
		}

		int cy = y0 + padY;
		if (!safeTitle.isEmpty()) {
			gfx.text(font, safeTitle, x0 + padX, cy, accentArgb, false);
			cy += lineH + 3;
		}
		for (String line : safeLines) {
			if (line != null) {
				gfx.text(font, line, x0 + padX, cy, 0xFFE6ECEF, false);
				cy += lineH;
			}
		}
	}

	/**
	 * Renders a keycap-prefixed callout like {@code [F] Осмотреть / Оказать помощь}.
	 */
	public static void renderKeyPromptBubble(
		GuiGraphicsExtractor gfx,
		Font font,
		int tipX,
		int tipY,
		String header,
		String keyLabel,
		String actionLabel,
		int accentArgb,
		int screenW,
		int screenH
	) {
		String body = "[" + keyLabel + "] " + actionLabel;
		renderAnchoredBubble(gfx, font, tipX, tipY, header, List.of(body), accentArgb, screenW, screenH);
	}
}

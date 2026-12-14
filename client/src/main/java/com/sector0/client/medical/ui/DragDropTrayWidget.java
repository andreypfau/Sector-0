package com.sector0.client.medical.ui;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.WoundWireEntry;
import com.sector0.client.radio.EquipmentAssetRegistry;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.Objects;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.GuiPipeline;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.item.ItemStack;

/**
 * Compact radio-style translucent icon-only right-side medical tray with {@code <} / {@code >}
 * section switchers ({@code Травмы} / {@code Препараты}, no food/provisions), 2-column real item
 * icons, hover-only tactical tooltips, and LMB drag-out into 3D cursor carry (drop back over tray to cancel).
 */
public final class DragDropTrayWidget {
	public enum TrayTab {
		TRAUMA("Травмы"),
		PHARMA("Препараты");

		private final String labelRu;

		TrayTab(String labelRu) {
			this.labelRu = labelRu;
		}

		public String labelRu() {
			return labelRu;
		}
	}

	public record InventoryEntry(
		int slot,
		String itemId,
		int charges,
		int maxCharges,
		int stackCount
	) {
		public InventoryEntry {
			Objects.requireNonNull(itemId, "itemId");
		}
	}

	public record TrayItemCard(
		InventoryEntry entry,
		boolean compatible,
		boolean disabledByEnclosedCab,
		String disabledReason
	) {
	}

	private static final int HEADER_H = 20;
	private static final int COLS = 2;
	private static final int CELL_SIZE = 34;
	private static final int CELL_GAP = 4;
	private static final int PAD_X = 6;
	private static final int PAD_TOP = 6;

	private TrayTab activeTab = TrayTab.TRAUMA;
	private InventoryEntry armedItem;
	private InventoryEntry draggingItem;
	private int scrollRow;
	private int panelX;
	private int panelY;
	private int panelW;
	private int panelH;

	public TrayTab activeTab() {
		return activeTab;
	}

	public void setActiveTab(TrayTab tab) {
		this.activeTab = Objects.requireNonNull(tab, "tab");
		this.scrollRow = 0;
	}

	public void cycleTab(int dir) {
		TrayTab[] tabs = TrayTab.values();
		int next = Math.floorMod(activeTab.ordinal() + dir, tabs.length);
		setActiveTab(tabs[next]);
	}

	public InventoryEntry armedItem() {
		return armedItem;
	}

	public void setArmedItem(InventoryEntry item) {
		this.armedItem = item;
	}

	public InventoryEntry draggingItem() {
		return draggingItem;
	}

	public void clearDrag() {
		this.draggingItem = null;
	}

	public static TrayTab tabForItem(String itemId) {
		if (itemId == null || !MedicalAssetRegistry.isMedicalItem(itemId)) {
			return null;
		}
		if (MedicalAssetRegistry.isBlisterItem(itemId) || MedicalAssetRegistry.isSyringeItem(itemId)) {
			return TrayTab.PHARMA;
		}
		return TrayTab.TRAUMA;
	}

	public static List<InventoryEntry> scanPlayerInventory(Inventory inv) {
		if (inv == null) {
			return List.of();
		}
		List<InventoryEntry> out = new ArrayList<>();
		for (int slot = 0; slot < 36; slot++) {
			ItemStack stack = inv.getItem(slot);
			if (stack == null || stack.isEmpty()) {
				continue;
			}
			String itemId = EquipmentAssetRegistry.resolveHeldItemId(stack).orElse(null);
			// Medical screen includes strictly trauma supplies & pharmaceuticals — no food/provisions.
			if (itemId == null || !MedicalAssetRegistry.isMedicalItem(itemId)) {
				continue;
			}
			int maxCharges = Math.max(1, MedicalAssetRegistry.readMaxCharges(stack));
			int charges = MedicalAssetRegistry.readCharges(stack);
			if (charges <= 0) {
				continue;
			}
			out.add(new InventoryEntry(slot, itemId, charges, maxCharges, stack.getCount()));
		}
		return out;
	}

	public static int defaultMaxCharges(String itemId) {
		return Math.max(1, MedicalAssetRegistry.defaultInitialCharges(itemId));
	}

	public static String itemDisplayNameRu(String itemId) {
		return MedicalAssetRegistry.displayNameRu(itemId);
	}

	public static List<InventoryEntry> filterForTab(List<InventoryEntry> all, TrayTab tab) {
		if (all == null || all.isEmpty() || tab == null) {
			return List.of();
		}
		List<InventoryEntry> out = new ArrayList<>();
		for (InventoryEntry e : all) {
			if (tabForItem(e.itemId()) == tab) {
				out.add(e);
			}
		}
		return out;
	}

	public static List<TrayItemCard> evaluateCompatibility(
		List<InventoryEntry> entries,
		BodyZone selectedZone,
		List<WoundWireEntry> zoneWounds,
		boolean enclosedCab,
		boolean vehicleMoving,
		boolean targetDowned
	) {
		return evaluateCompatibility(entries, selectedZone, zoneWounds, false, false, enclosedCab, vehicleMoving, targetDowned);
	}

	public static List<TrayItemCard> evaluateCompatibility(
		List<InventoryEntry> entries,
		BodyZone selectedZone,
		List<WoundWireEntry> zoneWounds,
		boolean zoneDamaged,
		boolean zoneBlackedOut,
		boolean enclosedCab,
		boolean vehicleMoving,
		boolean targetDowned
	) {
		List<WoundWireEntry> wounds = zoneWounds == null ? List.of() : zoneWounds;
		boolean hasZoneBleed = wounds.stream().anyMatch(
			w -> w.kind() == MedicalClientState.WOUND_LIGHT_BLEED || w.kind() == MedicalClientState.WOUND_HEAVY_BLEED
		);
		boolean nonLimbHeavy = selectedZone != null && !MedicalClientState.isLimb(selectedZone)
			&& wounds.stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_HEAVY_BLEED);
		return evaluateCompatibility(
			entries, selectedZone, zoneWounds, zoneDamaged, zoneBlackedOut,
			enclosedCab, vehicleMoving, targetDowned, hasZoneBleed, nonLimbHeavy
		);
	}

	public static List<TrayItemCard> evaluateCompatibility(
		List<InventoryEntry> entries,
		BodyZone selectedZone,
		List<WoundWireEntry> zoneWounds,
		boolean zoneDamaged,
		boolean zoneBlackedOut,
		boolean enclosedCab,
		boolean vehicleMoving,
		boolean targetDowned,
		boolean anyBodyBleeding,
		boolean anyNonLimbHeavyBleed
	) {
		List<WoundWireEntry> wounds = zoneWounds == null ? List.of() : zoneWounds;
		boolean hasLight = wounds.stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_LIGHT_BLEED);
		boolean hasHeavy = wounds.stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_HEAVY_BLEED);
		boolean hasFracture = wounds.stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_FRACTURE);
		boolean hasShrapnel = wounds.stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_LODGED_SHRAPNEL);
		boolean hasBurn = wounds.stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_BURN);
		boolean isLimb = selectedZone != null && MedicalClientState.isLimb(selectedZone);
		boolean isLeg = selectedZone != null && MedicalClientState.isLeg(selectedZone);

		List<TrayItemCard> out = new ArrayList<>(entries.size());
		for (InventoryEntry entry : entries) {
			String id = entry.itemId();
			boolean disabled = false;
			String reason = null;
			if (enclosedCab) {
				if (MedicalAssetRegistry.ID_CMS_KIT.equals(id)) {
					disabled = true;
					reason = "Тесно в кабине — хирургия CMS недоступна";
				} else if (MedicalAssetRegistry.ID_ALU_SPLINT.equals(id) && (selectedZone == null || isLeg)) {
					disabled = true;
					reason = "Тесно в кабине — шина на ногу недоступна";
				}
			}
			boolean compat = !disabled && isItemCompatible(
				id, selectedZone, isLimb, hasLight, hasHeavy, hasFracture, hasShrapnel, hasBurn,
				zoneDamaged, zoneBlackedOut, targetDowned, anyBodyBleeding, anyNonLimbHeavyBleed
			);
			out.add(new TrayItemCard(entry, compat, disabled, reason));
		}
		return out;
	}

	private static boolean isItemCompatible(
		String id,
		BodyZone selectedZone,
		boolean isLimb,
		boolean hasLight,
		boolean hasHeavy,
		boolean hasFracture,
		boolean hasShrapnel,
		boolean hasBurn,
		boolean zoneDamaged,
		boolean zoneBlackedOut,
		boolean targetDowned,
		boolean anyBodyBleeding,
		boolean anyNonLimbHeavyBleed
	) {
		if (MedicalAssetRegistry.isSyringeItem(id)) {
			return true;
		}
		if (MedicalAssetRegistry.isBlisterItem(id)) {
			return !targetDowned;
		}
		if (targetDowned && MedicalAssetRegistry.ID_IFAK_MEDKIT.equals(id)) {
			if (selectedZone == null) {
				return !anyBodyBleeding || anyNonLimbHeavyBleed;
			}
			return (!isLimb && hasHeavy) || (MedicalClientState.isVital(selectedZone) && !anyBodyBleeding);
		}
		if (selectedZone == null) {
			return false;
		}
		return switch (id) {
			case MedicalAssetRegistry.ID_FIELD_PLASTER -> hasLight;
			case MedicalAssetRegistry.ID_ASEPTIC_BANDAGE -> hasLight || (hasHeavy && !isLimb);
			case MedicalAssetRegistry.ID_TOURNIQUET_CAT -> hasHeavy && isLimb;
			case MedicalAssetRegistry.ID_ALU_SPLINT -> hasFracture && isLimb;
			case MedicalAssetRegistry.ID_IFAK_MEDKIT -> hasLight || (hasHeavy && !isLimb) || hasBurn || zoneDamaged;
			case MedicalAssetRegistry.ID_CMS_KIT -> hasShrapnel || (zoneBlackedOut && !MedicalClientState.isVital(selectedZone));
			default -> false;
		};
	}

	public static int preferredPanelWidth() {
		return PAD_X * 2 + COLS * CELL_SIZE + (COLS - 1) * CELL_GAP;
	}

	public void layout(int x, int y, int width, int height) {
		this.panelX = x;
		this.panelY = y;
		this.panelW = width;
		this.panelH = height;
	}

	public int panelX() {
		return panelX;
	}

	public int panelY() {
		return panelY;
	}

	public int panelW() {
		return panelW;
	}

	public int panelH() {
		return panelH;
	}

	/**
	 * Renders the translucent radio-style right-side tray frame, {@code < / >} section arrows,
	 * and 2-column icon-only grid (zero card text; hover tooltips rendered separately in foreground stratum).
	 */
	public void renderFrameAndIcons(
		GuiGraphicsExtractor gfx,
		Font font,
		List<TrayItemCard> cards,
		int mouseX,
		int mouseY
	) {
		int x0 = panelX;
		int y0 = panelY;
		int x1 = panelX + panelW;
		int y1 = panelY + panelH;

		boolean dropBackHover = draggingItem != null && isInside(mouseX, mouseY);
		int bgCol = dropBackHover ? 0x8013221A : 0x62080D11;
		int borderCol = dropBackHover ? 0xCC6ED892 : 0x7A7A909E;

		gfx.fill(x0, y0, x1, y1, bgCol);
		gfx.outline(x0, y0, panelW, panelH, borderCol);
		gfx.horizontalLine(x0 + 1, x1 - 2, y0 + HEADER_H, 0x557A909E);

		// Compact < and > section switcher buttons at top
		int arrowW = 15;
		boolean prevHover = mouseX >= x0 + 2 && mouseX < x0 + 2 + arrowW && mouseY >= y0 + 2 && mouseY < y0 + HEADER_H - 1;
		boolean nextHover = mouseX >= x1 - 2 - arrowW && mouseX < x1 - 2 && mouseY >= y0 + 2 && mouseY < y0 + HEADER_H - 1;
		gfx.fill(x0 + 2, y0 + 2, x0 + 2 + arrowW, y0 + HEADER_H - 2, prevHover ? 0x88304452 : 0x44121A20);
		gfx.fill(x1 - 2 - arrowW, y0 + 2, x1 - 2, y0 + HEADER_H - 2, nextHover ? 0x88304452 : 0x44121A20);
		gfx.centeredText(font, "<", x0 + 2 + arrowW / 2, y0 + 6, prevHover ? 0xFFEBF6FA : 0xFF9EB2BE);
		gfx.centeredText(font, ">", x1 - 2 - arrowW / 2, y0 + 6, nextHover ? 0xFFEBF6FA : 0xFF9EB2BE);
		String shortTitle = activeTab == TrayTab.TRAUMA ? "Травм." : "Преп.";
		gfx.centeredText(font, shortTitle, (x0 + x1) / 2, y0 + 6, 0xFFDCE8EE);

		int gridTop = y0 + HEADER_H + PAD_TOP;
		int maxRows = Math.max(1, (panelH - HEADER_H - PAD_TOP - 14) / (CELL_SIZE + CELL_GAP));
		int totalRows = (cards.size() + COLS - 1) / COLS;
		scrollRow = Math.clamp(scrollRow, 0, Math.max(0, totalRows - maxRows));

		if (cards.isEmpty()) {
			gfx.centeredText(font, "—", (x0 + x1) / 2, gridTop + 18, 0xFF607078);
		} else {
			int startIdx = scrollRow * COLS;
			int endIdx = Math.min(cards.size(), startIdx + maxRows * COLS);
			for (int i = startIdx; i < endIdx; i++) {
				TrayItemCard card = cards.get(i);
				int local = i - startIdx;
				int col = local % COLS;
				int row = local / COLS;
				int cx0 = x0 + PAD_X + col * (CELL_SIZE + CELL_GAP);
				int cy0 = gridTop + row * (CELL_SIZE + CELL_GAP);
				int cx1 = cx0 + CELL_SIZE;
				int cy1 = cy0 + CELL_SIZE;

				boolean hover = draggingItem == null && mouseX >= cx0 && mouseX < cx1 && mouseY >= cy0 && mouseY < cy1;
				boolean beingDragged = draggingItem != null
					&& draggingItem.slot() == card.entry().slot()
					&& draggingItem.itemId().equals(card.entry().itemId());
				boolean armed = armedItem != null
					&& armedItem.slot() == card.entry().slot()
					&& armedItem.itemId().equals(card.entry().itemId());

				int cellBg = card.disabledByEnclosedCab()
					? 0x70241214
					: (beingDragged ? 0x4410161B : (armed ? 0x9920442F : (hover ? 0x9924343E : 0x6610171D)));
				int cellRim = card.disabledByEnclosedCab()
					? 0xAA9E3C3C
					: (armed ? MedicalCalloutRenderer.ACCENT_TACTICAL
						: (card.compatible() ? 0xCC70E096 : (hover ? 0xBB8FA8B8 : 0x55526470)));

				gfx.fill(cx0, cy0, cx1, cy1, cellBg);
				gfx.outline(cx0, cy0, CELL_SIZE, CELL_SIZE, cellRim);

				// Real item icon PNG (dimmed cleanly while being carried on 3D cursor or disabled in cab)
				Identifier iconTex = Identifier.fromNamespaceAndPath(
					Sector0ClientMod.MOD_ID, "textures/item/" + card.entry().itemId() + ".png"
				);
				int iconTint = beingDragged ? 0x44FFFFFF : (card.disabledByEnclosedCab() ? 0x888A7A7C : 0xFFFFFFFF);
				int iconSize = hover ? 22 : 20;
				int ix = cx0 + (CELL_SIZE - iconSize) / 2;
				int iy = cy0 + (CELL_SIZE - iconSize) / 2 - 1;
				gfx.blit(
					GuiPipeline.TEXTURED, iconTex,
					ix, iy, 0.0f, 0.0f,
					iconSize, iconSize, 16, 16, 16, 16, iconTint
				);

				// Tiny unobtrusive corner charge badge (no text names inside cards!)
				String badge = formatCompactBadge(card.entry());
				if (!badge.isEmpty()) {
					int bw = font.width(badge);
					gfx.text(font, badge, cx1 - bw - 2, cy1 - 9, card.disabledByEnclosedCab() ? 0xFFB86060 : 0xFFD8E6EE, true);
				}
			}
		}

		if (dropBackHover) {
			gfx.centeredText(font, "Вернуть", (x0 + x1) / 2, y1 - 12, 0xFF8BE8A8);
		}
	}

	/**
	 * Renders hover-only tactical tooltip cleanly to the left of the tray (call in top foreground stratum).
	 */
	public void renderHoverTooltip(
		GuiGraphicsExtractor gfx,
		Font font,
		List<TrayItemCard> cards,
		int mouseX,
		int mouseY,
		int screenW,
		int screenH
	) {
		if (draggingItem != null) {
			return;
		}
		TrayItemCard hovered = findCardAt(mouseX, mouseY, cards);
		if (hovered == null) {
			return;
		}
		List<String> lines = new ArrayList<>(3);
		lines.add(formatChargesLong(hovered.entry()));
		if (hovered.disabledByEnclosedCab() && hovered.disabledReason() != null) {
			lines.add(hovered.disabledReason());
		} else if (hovered.entry().slot() > 8) {
			lines.add("Нужен слот быстрого доступа");
		} else {
			lines.add("ЛКМ — выбрать  •  Удерживайте ПКМ");
		}
		int accent = hovered.disabledByEnclosedCab()
			? MedicalCalloutRenderer.ACCENT_CRIMSON
			: (hovered.compatible() ? MedicalCalloutRenderer.ACCENT_TACTICAL : MedicalCalloutRenderer.ACCENT_AMBER);
		String title = itemDisplayNameRu(hovered.entry().itemId());
		int maxTextW = font.width(title);
		for (String line : lines) {
			maxTextW = Math.max(maxTextW, font.width(line));
		}
		int tipW = maxTextW + 14;
		int tipH = 14 + lines.size() * 10 + 4;
		int tx = Math.max(6, panelX - tipW - 8);
		int ty = Math.clamp(mouseY - tipH / 2, 6, Math.max(6, screenH - tipH - 6));
		gfx.fill(tx, ty, tx + tipW, ty + tipH, 0xDF090F14);
		gfx.outline(tx, ty, tipW, tipH, accent);
		gfx.text(font, title, tx + 6, ty + 4, 0xFFF0FAF4, false);
		for (int i = 0; i < lines.size(); i++) {
			gfx.text(font, lines.get(i), tx + 6, ty + 16 + i * 10, 0xFFB8C8D2, false);
		}
	}

	public TrayItemCard findCardAt(double mouseX, double mouseY, List<TrayItemCard> cards) {
		if (!isInside(mouseX, mouseY) || cards == null || cards.isEmpty()) {
			return null;
		}
		int gridTop = panelY + HEADER_H + PAD_TOP;
		int maxRows = Math.max(1, (panelH - HEADER_H - PAD_TOP - 14) / (CELL_SIZE + CELL_GAP));
		int startIdx = scrollRow * COLS;
		int endIdx = Math.min(cards.size(), startIdx + maxRows * COLS);
		for (int i = startIdx; i < endIdx; i++) {
			int local = i - startIdx;
			int col = local % COLS;
			int row = local / COLS;
			int cx0 = panelX + PAD_X + col * (CELL_SIZE + CELL_GAP);
			int cy0 = gridTop + row * (CELL_SIZE + CELL_GAP);
			if (mouseX >= cx0 && mouseX < cx0 + CELL_SIZE && mouseY >= cy0 && mouseY < cy0 + CELL_SIZE) {
				return cards.get(i);
			}
		}
		return null;
	}

	public TrayItemCard handleMouseClick(double mouseX, double mouseY, List<TrayItemCard> cards) {
		if (!isInside(mouseX, mouseY)) {
			return null;
		}
		// Header < / > arrow click
		if (mouseY <= panelY + HEADER_H) {
			int arrowW = 16;
			if (mouseX <= panelX + 2 + arrowW) {
				cycleTab(-1);
			} else if (mouseX >= panelX + panelW - 2 - arrowW) {
				cycleTab(1);
			} else {
				cycleTab(1);
			}
			return null;
		}
		TrayItemCard card = findCardAt(mouseX, mouseY, cards);
		if (card != null && !card.disabledByEnclosedCab()) {
			this.armedItem = card.entry();
			this.draggingItem = card.entry();
		}
		return card;
	}

	public boolean handleScroll(double mouseX, double mouseY, double deltaY, int cardCount) {
		if (!isInside(mouseX, mouseY)) {
			return false;
		}
		int maxRows = Math.max(1, (panelH - HEADER_H - PAD_TOP - 14) / (CELL_SIZE + CELL_GAP));
		int totalRows = (cardCount + COLS - 1) / COLS;
		int maxScroll = Math.max(0, totalRows - maxRows);
		scrollRow = Math.clamp(scrollRow - (deltaY > 0 ? 1 : -1), 0, maxScroll);
		return true;
	}

	public boolean isInside(double mouseX, double mouseY) {
		return mouseX >= panelX && mouseX <= panelX + panelW && mouseY >= panelY && mouseY <= panelY + panelH;
	}

	private static String formatCompactBadge(InventoryEntry e) {
		if (MedicalAssetRegistry.isSyringeItem(e.itemId())) {
			return String.format(Locale.ROOT, "%.1f", e.charges() / 100.0f);
		}
		if (MedicalAssetRegistry.ID_IFAK_MEDKIT.equals(e.itemId())) {
			return Integer.toString(e.charges());
		}
		if (e.maxCharges() <= 1) {
			return e.stackCount() > 1 ? ("×" + e.stackCount()) : "";
		}
		return Integer.toString(e.charges());
	}

	private static String formatChargesLong(InventoryEntry e) {
		if (MedicalAssetRegistry.isSyringeItem(e.itemId())) {
			return String.format(Locale.ROOT, "Объём: %.2f / 1.00 мл", e.charges() / 100.0f);
		}
		if (MedicalAssetRegistry.ID_IFAK_MEDKIT.equals(e.itemId())) {
			return "Ресурс: " + e.charges() + " / " + e.maxCharges() + " HP";
		}
		if (e.maxCharges() <= 1 && e.stackCount() > 1) {
			return "В наличии: ×" + e.stackCount();
		}
		return "Зарядов: " + e.charges() + " / " + e.maxCharges();
	}
}

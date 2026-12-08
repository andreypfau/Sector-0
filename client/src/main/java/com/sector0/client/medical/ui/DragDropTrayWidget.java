package com.sector0.client.medical.ui;

import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.WoundWireEntry;
import com.sector0.client.radio.EquipmentAssetRegistry;
import java.util.ArrayList;
import java.util.List;
import java.util.Objects;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.item.ItemStack;

/**
 * Reusable 3-tab medical & provision side tray ({@code Травмы | Препараты | Еда}) supporting
 * drag-and-drop onto limbs/wounds, click-to-arm, per-zone wound compatibility highlighting,
 * and enclosed-vehicle cab restrictions.
 */
public final class DragDropTrayWidget {
	public enum TrayTab {
		TRAUMA("Травмы"),
		PHARMA("Препараты"),
		PROVISIONS("Еда");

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

	private TrayTab activeTab = TrayTab.TRAUMA;
	private InventoryEntry armedItem;
	private InventoryEntry draggingItem;
	private int scrollOffset;
	private int panelX;
	private int panelY;
	private int panelW;
	private int panelH;

	public TrayTab activeTab() {
		return activeTab;
	}

	public void setActiveTab(TrayTab tab) {
		this.activeTab = Objects.requireNonNull(tab, "tab");
		this.scrollOffset = 0;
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
		if (MedicalAssetRegistry.isProvisionItem(itemId)) {
			return TrayTab.PROVISIONS;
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
			if (itemId == null || !MedicalAssetRegistry.isMedicalOrProvision(itemId)) {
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
		if (all == null || all.isEmpty()) {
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

	/**
	 * Evaluates each tray item against the currently inspected zone's wounds, zone HP/blackout,
	 * downed ally flag, and enclosed-cab movement rules.
	 */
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
				} else if (vehicleMoving && (MedicalAssetRegistry.ID_MRE_RATION.equals(id)
					|| MedicalAssetRegistry.ID_TUSHONKA_CAN.equals(id))) {
					disabled = true;
					reason = "Остановите технику чтобы открыть паёк";
				}
			}
			boolean compat = !disabled && isItemCompatible(
				id, selectedZone, isLimb, hasLight, hasHeavy, hasFracture, hasShrapnel, hasBurn,
				zoneDamaged, zoneBlackedOut, targetDowned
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
		boolean targetDowned
	) {
		if (MedicalAssetRegistry.isBlisterItem(id) || MedicalAssetRegistry.isProvisionItem(id)) {
			return true;
		}
		if (MedicalAssetRegistry.isSyringeItem(id)) {
			return true;
		}
		if (targetDowned && MedicalAssetRegistry.ID_IFAK_MEDKIT.equals(id)) {
			return true;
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
			case MedicalAssetRegistry.ID_CMS_KIT -> hasShrapnel || (zoneBlackedOut && isLimb);
			default -> false;
		};
	}

	public void layout(int x, int y, int width, int height) {
		this.panelX = x;
		this.panelY = y;
		this.panelW = width;
		this.panelH = height;
	}

	public void render(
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
		// Dark glass tray card matching Sector-0 military UI
		gfx.fill(x0, y0, x1, y1, 0xC40B1014);
		gfx.horizontalLine(x0, x1 - 1, y0, 0xFF3E4A52);
		gfx.horizontalLine(x0, x1 - 1, y1 - 1, 0xFF3E4A52);
		gfx.verticalLine(x0, y0, y1 - 1, 0xFF3E4A52);
		gfx.verticalLine(x1 - 1, y0, y1 - 1, 0xFF3E4A52);

		// 3 tabs across top
		TrayTab[] tabs = TrayTab.values();
		int tabW = panelW / tabs.length;
		for (int i = 0; i < tabs.length; i++) {
			int tx0 = x0 + i * tabW;
			int tx1 = (i == tabs.length - 1) ? x1 : tx0 + tabW;
			boolean sel = tabs[i] == activeTab;
			gfx.fill(tx0 + 1, y0 + 1, tx1 - 1, y0 + 20, sel ? 0xFF1F2D27 : 0xFF10161B);
			if (sel) {
				gfx.horizontalLine(tx0 + 1, tx1 - 2, y0 + 19, MedicalCalloutRenderer.ACCENT_TACTICAL);
			}
			gfx.centeredText(font, tabs[i].labelRu(), (tx0 + tx1) / 2, y0 + 6, sel ? 0xFFEBF5EE : 0xFF8C9AA3);
		}

		int listTop = y0 + 24;
		int cardH = 30;
		int cardGap = 4;
		int maxVisible = Math.max(1, (panelH - 30) / (cardH + cardGap));
		int startIdx = Math.clamp(scrollOffset, 0, Math.max(0, cards.size() - maxVisible));
		scrollOffset = startIdx;

		if (cards.isEmpty()) {
			gfx.centeredText(font, "Нет предметов", x0 + panelW / 2, listTop + 24, 0xFF738088);
		}

		TrayItemCard hoveredDisabled = null;
		for (int i = startIdx; i < Math.min(cards.size(), startIdx + maxVisible); i++) {
			TrayItemCard card = cards.get(i);
			int cy0 = listTop + (i - startIdx) * (cardH + cardGap);
			int cy1 = cy0 + cardH;
			boolean hover = mouseX >= x0 + 6 && mouseX <= x1 - 6 && mouseY >= cy0 && mouseY <= cy1;
			boolean armed = armedItem != null && armedItem.slot() == card.entry().slot()
				&& armedItem.itemId().equals(card.entry().itemId());

			int bg = card.disabledByEnclosedCab()
				? 0xAA1C1214
				: (armed ? 0xDD1F3B2B : (hover ? 0xCC1A242B : 0xAA12191F));
			int border = card.disabledByEnclosedCab()
				? 0xFF8C3535
				: (armed ? MedicalCalloutRenderer.ACCENT_TACTICAL
					: (card.compatible() ? MedicalCalloutRenderer.ACCENT_AMBER : 0xFF2B353C));

			gfx.fill(x0 + 6, cy0, x1 - 6, cy1, bg);
			gfx.horizontalLine(x0 + 6, x1 - 7, cy0, border);
			gfx.horizontalLine(x0 + 6, x1 - 7, cy1 - 1, border);
			gfx.verticalLine(x0 + 6, cy0, cy1 - 1, border);
			gfx.verticalLine(x1 - 7, cy0, cy1 - 1, border);

			// Left accent strip for compatible highlight
			if (card.compatible() && !card.disabledByEnclosedCab()) {
				gfx.fill(x0 + 7, cy0 + 1, x0 + 10, cy1 - 1, MedicalCalloutRenderer.ACCENT_TACTICAL);
			}

			String name = itemDisplayNameRu(card.entry().itemId());
			int textCol = card.disabledByEnclosedCab() ? 0xFF8A7A7C : (card.compatible() ? 0xFFF3F8F5 : 0xFFC2CCD2);
			gfx.text(font, name, x0 + 14, cy0 + 5, textCol, false);

			String chargeText = formatCharges(card.entry());
			gfx.text(font, chargeText, x0 + 14, cy0 + 17, card.disabledByEnclosedCab() ? 0xFFB85A5A : 0xFF8FA3AE, false);

			if (hover && card.disabledByEnclosedCab() && card.disabledReason() != null) {
				hoveredDisabled = card;
			}
		}

		// Drag ghost following cursor
		if (draggingItem != null) {
			String label = itemDisplayNameRu(draggingItem.itemId());
			int gw = font.width(label) + 12;
			int gx = mouseX - gw / 2;
			int gy = mouseY - 9;
			gfx.fill(gx, gy, gx + gw, gy + 18, 0xDD1B2E24);
			gfx.horizontalLine(gx, gx + gw - 1, gy, MedicalCalloutRenderer.ACCENT_TACTICAL);
			gfx.horizontalLine(gx, gx + gw - 1, gy + 17, MedicalCalloutRenderer.ACCENT_TACTICAL);
			gfx.centeredText(font, label, mouseX, gy + 5, 0xFFEFF9F1);
		}

		if (hoveredDisabled != null) {
			MedicalCalloutRenderer.renderAnchoredBubble(
				gfx, font, mouseX, mouseY - 4,
				"Ограничение кабины",
				List.of(hoveredDisabled.disabledReason()),
				MedicalCalloutRenderer.ACCENT_CRIMSON,
				Math.max(panelX + panelW + 8, mouseX + 120),
				Math.max(panelY + panelH + 8, mouseY + 60)
			);
		}
	}

	public TrayItemCard handleMouseClick(double mouseX, double mouseY, List<TrayItemCard> cards) {
		if (mouseX < panelX || mouseX > panelX + panelW || mouseY < panelY || mouseY > panelY + panelH) {
			return null;
		}
		// Tab click
		if (mouseY <= panelY + 21) {
			TrayTab[] tabs = TrayTab.values();
			int idx = Math.clamp((int) ((mouseX - panelX) / Math.max(1, panelW / tabs.length)), 0, tabs.length - 1);
			setActiveTab(tabs[idx]);
			return null;
		}
		int listTop = panelY + 24;
		int cardH = 30;
		int cardGap = 4;
		int maxVisible = Math.max(1, (panelH - 30) / (cardH + cardGap));
		for (int i = scrollOffset; i < Math.min(cards.size(), scrollOffset + maxVisible); i++) {
			int cy0 = listTop + (i - scrollOffset) * (cardH + cardGap);
			int cy1 = cy0 + cardH;
			if (mouseX >= panelX + 6 && mouseX <= panelX + panelW - 6 && mouseY >= cy0 && mouseY <= cy1) {
				TrayItemCard card = cards.get(i);
				if (!card.disabledByEnclosedCab()) {
					this.armedItem = card.entry();
					this.draggingItem = card.entry();
				}
				return card;
			}
		}
		return null;
	}

	public boolean handleScroll(double mouseX, double mouseY, double deltaY, int cardCount) {
		if (mouseX < panelX || mouseX > panelX + panelW || mouseY < panelY || mouseY > panelY + panelH) {
			return false;
		}
		int maxVisible = Math.max(1, (panelH - 30) / 34);
		int maxScroll = Math.max(0, cardCount - maxVisible);
		scrollOffset = Math.clamp(scrollOffset - (deltaY > 0 ? 1 : -1), 0, maxScroll);
		return true;
	}

	public boolean isInside(double mouseX, double mouseY) {
		return mouseX >= panelX && mouseX <= panelX + panelW && mouseY >= panelY && mouseY <= panelY + panelH;
	}

	private static String formatCharges(InventoryEntry e) {
		if (MedicalAssetRegistry.isSyringeItem(e.itemId())) {
			return String.format(java.util.Locale.ROOT, "%.2f / 1.00 мл", e.charges() / 100.0f);
		}
		if (MedicalAssetRegistry.ID_IFAK_MEDKIT.equals(e.itemId())) {
			return e.charges() + " / " + e.maxCharges() + " HP";
		}
		if (e.maxCharges() <= 1 && e.stackCount() > 1) {
			return "×" + e.stackCount();
		}
		return e.charges() + " / " + e.maxCharges();
	}
}

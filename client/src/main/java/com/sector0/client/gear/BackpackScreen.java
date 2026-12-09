package com.sector0.client.gear;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.gear.GearAssetRegistry.GearSpec;
import com.sector0.client.input.Sector0Keybinds;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.protocol.Sector0Messages.BackpackContentsSync;
import com.sector0.client.protocol.Sector0Messages.BackpackSlotEntry;
import com.sector0.client.protocol.Sector0Messages.GearActionRequest;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.weapon.WeaponAssetRegistry;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.GuiPipeline;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.item.ItemStack;

/**
 * Diegetic open-backpack storage screen: unblurred and compactly docked in the upper viewport
 * so the player sees their volumetric 3D open backpack ({@code -105 deg flap_top}) held cleanly in
 * lower 1st-person hands right beneath the grid.
 */
public final class BackpackScreen extends Screen {
	private record SlotHitbox(int x, int y, int size, boolean isBackpackSlot, int index, String itemId, boolean blocked) {
		boolean contains(double mx, double my) {
			return mx >= x && mx <= x + size && my >= y && my <= y + size;
		}
	}

	private final List<SlotHitbox> hitboxes = new ArrayList<>();
	private int closeX, closeY, closeW, closeH;
	private boolean closePacketSent;

	public BackpackScreen() {
		super(Component.literal("Рюкзак"));
	}

	@Override
	public boolean isPauseScreen() {
		return false;
	}

	@Override
	public void extractBackground(GuiGraphicsExtractor gfx) {
		// Suppress vanilla blur so the 3D open backpack held in 1P hands remains crisp below the grid!
	}

	@Override
	public void extractRenderState(GuiGraphicsExtractor gfx) {
		hitboxes.clear();
		Minecraft mc = Minecraft.getInstance();
		BackpackContentsSync bp = Sector0ClientMod.worldState().localBackpackContents().orElse(null);
		if (bp == null || !bp.open()) {
			this.onClose();
			return;
		}

		int cell = this.height < 270 ? 18 : 20;
		int gap = 2;
		int cap = Math.clamp(bp.capacity(), 1, 30);
		int bpCols = cap <= 12 ? 6 : (cap <= 21 ? 7 : 10);
		int bpRows = (cap + bpCols - 1) / bpCols;
		int invCols = 9;
		int invRows = 4;

		// Side-by-side layout on wide compact viewports leaves the ENTIRE lower half completely open for the 3D pack!
		int bpGridW = bpCols * (cell + gap) - gap;
		int invGridW = invCols * (cell + gap) - gap;
		int bpH = bpRows * (cell + gap) - gap;
		int invH = invRows * (cell + gap) - gap;

		boolean sideBySide = (bpGridW + invGridW + 28) <= (this.width - 12);
		int panelW = sideBySide ? (bpGridW + invGridW + 26) : (Math.max(bpGridW, invGridW) + 18);
		int panelH = sideBySide
			? (24 + Math.max(bpH, invH) + 16)
			: (22 + bpH + 14 + invH + 10);

		int px = (this.width - panelW) / 2;
		int py = 6;

		gfx.fill(px, py, px + panelW, py + panelH, 0xCC0B1116);
		gfx.outline(px, py, panelW, panelH, 0xBB4D6B7C);
		gfx.fill(px + 1, py + 1, px + panelW - 1, py + 17, 0xE6142029);

		GearSpec bpSpec = GearAssetRegistry.lookupSpec(bp.backpackId()).orElse(null);
		String title = (bpSpec != null ? bpSpec.ruName() : "Рюкзак")
			+ String.format(Locale.ROOT, " [%.1f кг]", bp.totalWeightKgQ() / 100.0f);
		gfx.text(this.font, title, px + 7, py + 5, 0xFFEAF5F2, true);

		closeW = 50;
		closeH = 13;
		closeX = px + panelW - closeW - 4;
		closeY = py + 2;
		boolean closeHover = gfx.mouseX() >= closeX && gfx.mouseX() <= closeX + closeW
			&& gfx.mouseY() >= closeY && gfx.mouseY() <= closeY + closeH;
		gfx.fill(closeX, closeY, closeX + closeW, closeY + closeH, closeHover ? 0xCC742628 : 0x881A242D);
		gfx.outline(closeX, closeY, closeW, closeH, closeHover ? 0xFFE05A5A : 0x88566A78);
		gfx.centeredText(this.font, "Закрыть", closeX + closeW / 2, closeY + 3, 0xFFEAF5F2);

		Map<Integer, BackpackSlotEntry> byIdx = new HashMap<>();
		for (BackpackSlotEntry entry : bp.slots()) {
			byIdx.put(entry.slotIndex(), entry);
		}

		int bpStartX = sideBySide ? (px + 8) : (px + (panelW - bpGridW) / 2);
		int bpStartY = py + 29;
		int invStartX = sideBySide ? (bpStartX + bpGridW + 10) : (px + (panelW - invGridW) / 2);
		int invStartY = sideBySide ? (py + 29) : (bpStartY + bpH + 13);

		gfx.text(this.font, "Рюкзак (ЛКМ — взять)", bpStartX, bpStartY - 10, 0xFF90C8A8, false);
		gfx.text(this.font, "Инвентарь (ЛКМ — убрать)", invStartX, invStartY - 10, 0xFF90B2C4, false);

		String hoveredTip = null;
		for (int i = 0; i < cap; i++) {
			int cx = bpStartX + (i % bpCols) * (cell + gap);
			int cy = bpStartY + (i / bpCols) * (cell + gap);
			BackpackSlotEntry item = byIdx.get(i);
			boolean hover = gfx.mouseX() >= cx && gfx.mouseX() <= cx + cell && gfx.mouseY() >= cy && gfx.mouseY() <= cy + cell;
			gfx.fill(cx, cy, cx + cell, cy + cell, hover ? 0xAA263A46 : 0x88141E26);
			gfx.outline(cx, cy, cell, cell, hover ? 0xFF70D898 : 0x66445A68);
			if (item != null && !item.itemId().isEmpty()) {
				drawBackpackEntryIcon(gfx, item.itemId(), cx, cy, cell, 0xFFFFFFFF);
				if (item.count() > 1) {
					String cnt = Integer.toString(item.count());
					gfx.text(this.font, cnt, cx + cell - this.font.width(cnt) - 1, cy + cell - 8, 0xFFEAF5F2, true);
				}
				if (hover) {
					hoveredTip = (item.displayName().isEmpty() ? item.itemId() : item.displayName()) + " [ЛКМ — забрать]";
				}
				hitboxes.add(new SlotHitbox(cx, cy, cell, true, i, item.itemId(), false));
			}
		}

		if (mc != null && mc.player != null) {
			Inventory inv = mc.player.getInventory();
			for (int slot = 0; slot < 36; slot++) {
				int row = slot < 9 ? 3 : (slot - 9) / 9;
				int col = slot % 9;
				int cx = invStartX + col * (cell + gap);
				int cy = invStartY + row * (cell + gap);
				ItemStack st = inv.getItem(slot);
				String s0Id = st.isEmpty() ? "" : resolveAnySector0Id(st);
				boolean nestedBlocked = !s0Id.isEmpty() && GearAssetRegistry.isForbiddenNestedContainer(s0Id);
				boolean canStore = !s0Id.isEmpty() && !nestedBlocked;
				boolean hover = gfx.mouseX() >= cx && gfx.mouseX() <= cx + cell && gfx.mouseY() >= cy && gfx.mouseY() <= cy + cell;

				int bg = nestedBlocked ? 0x88381616 : (hover && canStore ? 0xAA243C32 : 0x7710181F);
				int rim = nestedBlocked ? 0xCCBA4646 : (hover && canStore ? 0xFF6AE092 : 0x553B4E5A);
				gfx.fill(cx, cy, cx + cell, cy + cell, bg);
				gfx.outline(cx, cy, cell, cell, rim);
				if (!st.isEmpty()) {
					int pad = Math.max(0, (cell - 16) / 2);
					gfx.item(st, cx + pad, cy + pad);
					if (nestedBlocked) {
						gfx.fill(cx + 1, cy + 1, cx + cell - 1, cy + cell - 1, 0x66220808);
					}
					if (st.getCount() > 1) {
						String cnt = Integer.toString(st.getCount());
						gfx.text(this.font, cnt, cx + cell - this.font.width(cnt) - 1, cy + cell - 8, 0xFFD8E6EE, true);
					}
					if (hover) {
						hoveredTip = nestedBlocked
							? "Нельзя положить рюкзак в рюкзак"
							: (st.getHoverName().getString() + (canStore ? " [ЛКМ — в рюкзак]" : ""));
					}
					if (!s0Id.isEmpty()) {
						hitboxes.add(new SlotHitbox(cx, cy, cell, false, slot, s0Id, nestedBlocked));
					}
				}
			}
		}

		if (hoveredTip != null) {
			int tw = this.font.width(hoveredTip) + 10;
			int tx = Math.clamp(gfx.mouseX() + 10, 6, Math.max(6, this.width - tw - 6));
			int ty = Math.clamp(gfx.mouseY() - 16, 6, Math.max(6, this.height - 18));
			gfx.fill(tx, ty, tx + tw, ty + 14, 0xE6080E12);
			gfx.outline(tx, ty, tw, 14, 0xCC5A8496);
			gfx.text(this.font, hoveredTip, tx + 5, ty + 3, 0xFFEAF5F2, false);
		}
	}

	private static String resolveAnySector0Id(ItemStack stack) {
		String eq = EquipmentAssetRegistry.resolveHeldItemId(stack).orElse("");
		if (!eq.isEmpty()) {
			return eq;
		}
		return WeaponAssetRegistry.resolveHeldItemId(stack).orElse("");
	}

	private static void drawBackpackEntryIcon(GuiGraphicsExtractor gfx, String itemId, int cx, int cy, int cell, int tint) {
		int pad = Math.max(0, (cell - 16) / 2);
		if (EquipmentAssetRegistry.isSector0ItemId(itemId)) {
			gfx.fakeItem(EquipmentAssetRegistry.createEquipmentItemStack(itemId), cx + pad, cy + pad);
			return;
		}
		if (MedicalAssetRegistry.isMedicalOrProvision(itemId)) {
			gfx.fakeItem(MedicalAssetRegistry.createMedicalOrProvisionItemStack(itemId), cx + pad, cy + pad);
			return;
		}
		if (WeaponAssetRegistry.isWeaponId(itemId)) {
			gfx.fakeItem(WeaponAssetRegistry.createWeaponItemStack(itemId), cx + pad, cy + pad);
			return;
		}
		if (WeaponAssetRegistry.CREATIVE_MAGAZINE_IDS.contains(itemId)) {
			gfx.fakeItem(WeaponAssetRegistry.createMagazineItemStack(itemId), cx + pad, cy + pad);
			return;
		}
		if (WeaponAssetRegistry.AMMO_BOX_IDS.contains(itemId)) {
			int ammoId = WeaponAssetRegistry.ID_AMMO_BOX_556.equals(itemId)
				? WeaponAssetRegistry.AMMO_ID_556_M855A1
				: WeaponAssetRegistry.AMMO_ID_545_PP;
			gfx.fakeItem(WeaponAssetRegistry.createAmmoBoxItemStack(ammoId), cx + pad, cy + pad);
			return;
		}
		if (WeaponAssetRegistry.CREATIVE_ATTACHMENT_IDS.contains(itemId)) {
			gfx.fakeItem(WeaponAssetRegistry.createAttachmentItemStack(itemId), cx + pad, cy + pad);
			return;
		}
		Identifier tex = GearAssetRegistry.itemIconTexture(itemId);
		gfx.blit(GuiPipeline.TEXTURED, tex, cx + 1, cy + 1, 0.0f, 0.0f, cell - 2, cell - 2, 16, 16, 16, 16, tint);
	}

	private void requestCloseBackpack() {
		if (!closePacketSent) {
			closePacketSent = true;
			Sector0Network.send(new GearActionRequest(Sector0Messages.GEAR_ACTION_CLOSE_BACKPACK, 0, 0, 0));
		}
		this.onClose();
	}

	@Override
	public boolean mouseClicked(MouseButtonEvent event, boolean isDoubleClick) {
		if (event.isLeftMouse()) {
			if (event.x() >= closeX && event.x() <= closeX + closeW
				&& event.y() >= closeY && event.y() <= closeY + closeH) {
				requestCloseBackpack();
				return true;
			}
			BackpackContentsSync bp = Sector0ClientMod.worldState().localBackpackContents().orElse(null);
			Minecraft mc = Minecraft.getInstance();
			if (bp != null && mc != null && mc.player != null) {
				for (SlotHitbox box : hitboxes) {
					if (!box.contains(event.x(), event.y()) || box.blocked()) {
						continue;
					}
					if (box.isBackpackSlot()) {
						Inventory inv = mc.player.getInventory();
						int freeInv = -1;
						for (int i = 0; i < 36; i++) {
							if (inv.getItem(i).isEmpty()) {
								freeInv = i;
								break;
							}
						}
						if (freeInv >= 0) {
							Sector0Network.send(new GearActionRequest(
								Sector0Messages.GEAR_ACTION_BACKPACK_MOVE, freeInv, box.index(), 1
							));
						}
						return true;
					} else {
						boolean[] used = new boolean[Math.clamp(bp.capacity(), 1, 30)];
						for (BackpackSlotEntry e : bp.slots()) {
							if (e.slotIndex() >= 0 && e.slotIndex() < used.length) {
								used[e.slotIndex()] = true;
							}
						}
						int freeBp = -1;
						for (int i = 0; i < used.length; i++) {
							if (!used[i]) {
								freeBp = i;
								break;
							}
						}
						if (freeBp >= 0) {
							Sector0Network.send(new GearActionRequest(
								Sector0Messages.GEAR_ACTION_BACKPACK_MOVE, box.index(), freeBp, 0
							));
						}
						return true;
					}
				}
			}
		}
		return super.mouseClicked(event, isDoubleClick);
	}

	@Override
	public boolean keyPressed(KeyEvent event) {
		if (event.isEscape()
			|| (Sector0Keybinds.gearBackpackOpenKey() != null && Sector0Keybinds.gearBackpackOpenKey().matches(event))) {
			requestCloseBackpack();
			return true;
		}
		return super.keyPressed(event);
	}

	@Override
	public void removed() {
		if (!closePacketSent) {
			BackpackContentsSync bp = Sector0ClientMod.worldState().localBackpackContents().orElse(null);
			if (bp != null && bp.open()) {
				closePacketSent = true;
				Sector0Network.send(new GearActionRequest(Sector0Messages.GEAR_ACTION_CLOSE_BACKPACK, 0, 0, 0));
			}
		}
		super.removed();
	}
}

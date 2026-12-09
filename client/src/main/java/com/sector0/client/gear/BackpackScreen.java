package com.sector0.client.gear;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.gear.GearAssetRegistry.GearSpec;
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
 * Diegetic open-backpack storage screen (positioned cleanly in upper-center so the 3D open backpack
 * with {@code -105 deg flap_top} remains visible in lower 1st-person view below the grid).
 * Closing sends {@code 0x37 GEAR_ACTION_CLOSE_BACKPACK} so the pack zips shut and slings back onto shoulders.
 */
public final class BackpackScreen extends Screen {
	private static final int CELL = 22;
	private static final int GAP = 2;

	private record SlotHitbox(int x, int y, int size, boolean isBackpackSlot, int index, String itemId, boolean blocked) {
		boolean contains(double mx, double my) {
			return mx >= x && mx <= x + size && my >= y && my <= y + size;
		}
	}

	private final List<SlotHitbox> hitboxes = new ArrayList<>();
	private int closeX, closeY, closeW, closeH;
	private boolean closePacketSent;

	public BackpackScreen() {
		super(Component.translatable("gui.sector0.gear.backpack_title"));
	}

	@Override
	public boolean isPauseScreen() {
		return false;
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

		int cap = Math.clamp(bp.capacity(), 1, 30);
		int bpCols = cap <= 12 ? 6 : (cap <= 21 ? 7 : 10);
		int bpRows = (cap + bpCols - 1) / bpCols;
		int invCols = 9;
		int invRows = 4;

		int gridW = Math.max(bpCols, invCols) * (CELL + GAP) - GAP;
		int panelW = gridW + 20;
		int bpH = bpRows * (CELL + GAP) - GAP;
		int invH = invRows * (CELL + GAP) - GAP;
		int panelH = 26 + bpH + 18 + invH + 14;

		// Sit cleanly in the upper 58% of the screen so the 3D open backpack in 1P hands shines right underneath!
		int px = (this.width - panelW) / 2;
		int py = Math.max(10, Math.min(28, (this.height - panelH) / 6));

		gfx.fill(px, py, px + panelW, py + panelH, 0xC80C1217);
		gfx.outline(px, py, panelW, panelH, 0xAA4D6B7C);
		gfx.fill(px + 1, py + 1, px + panelW - 1, py + 20, 0xDD152028);

		GearSpec bpSpec = GearAssetRegistry.lookupSpec(bp.backpackId()).orElse(null);
		String title = (bpSpec != null ? bpSpec.ruName() : "Рюкзак")
			+ String.format(Locale.ROOT, "  [%.1f кг]", bp.totalWeightKgQ() / 100.0f);
		gfx.text(this.font, title, px + 8, py + 6, 0xFFEAF5F2, true);

		closeW = 54;
		closeH = 14;
		closeX = px + panelW - closeW - 5;
		closeY = py + 3;
		boolean closeHover = gfx.mouseX() >= closeX && gfx.mouseX() <= closeX + closeW
			&& gfx.mouseY() >= closeY && gfx.mouseY() <= closeY + closeH;
		gfx.fill(closeX, closeY, closeX + closeW, closeY + closeH, closeHover ? 0xCC742628 : 0x881A242D);
		gfx.outline(closeX, closeY, closeW, closeH, closeHover ? 0xFFE05A5A : 0x88566A78);
		gfx.centeredText(this.font, "Закрыть", closeX + closeW / 2, closeY + 3, 0xFFEAF5F2);

		// Map backpack slots by index
		Map<Integer, BackpackSlotEntry> byIdx = new HashMap<>();
		for (BackpackSlotEntry entry : bp.slots()) {
			byIdx.put(entry.slotIndex(), entry);
		}

		// Draw backpack slots (click to withdraw to player inventory)
		int bpStartX = px + (panelW - (bpCols * (CELL + GAP) - GAP)) / 2;
		int bpStartY = py + 24;
		String hoveredTip = null;
		for (int i = 0; i < cap; i++) {
			int cx = bpStartX + (i % bpCols) * (CELL + GAP);
			int cy = bpStartY + (i / bpCols) * (CELL + GAP);
			BackpackSlotEntry item = byIdx.get(i);
			boolean hover = gfx.mouseX() >= cx && gfx.mouseX() <= cx + CELL && gfx.mouseY() >= cy && gfx.mouseY() <= cy + CELL;
			gfx.fill(cx, cy, cx + CELL, cy + CELL, hover ? 0xAA263A46 : 0x88141E26);
			gfx.outline(cx, cy, CELL, CELL, hover ? 0xFF70D898 : 0x66445A68);
			if (item != null && !item.itemId().isEmpty()) {
				drawSector0Icon(gfx, item.itemId(), cx + 2, cy + 2, CELL - 4, 0xFFFFFFFF);
				if (item.count() > 1) {
					String cnt = Integer.toString(item.count());
					gfx.text(this.font, cnt, cx + CELL - this.font.width(cnt) - 2, cy + CELL - 9, 0xFFEAF5F2, true);
				}
				if (hover) {
					hoveredTip = (item.displayName().isEmpty() ? item.itemId() : item.displayName()) + "  [ЛКМ — забрать]";
				}
				hitboxes.add(new SlotHitbox(cx, cy, CELL, true, i, item.itemId(), false));
			}
		}

		// Divider + Player Inventory (click Sector-0 item to store in backpack; nested backpacks greyed out!)
		int invLabelY = bpStartY + bpH + 5;
		gfx.text(this.font, "Инвентарь (ЛКМ — убрать в рюкзак)", px + 10, invLabelY, 0xFF90B2C4, false);
		int invStartX = px + (panelW - (invCols * (CELL + GAP) - GAP)) / 2;
		int invStartY = invLabelY + 11;
		if (mc != null && mc.player != null) {
			Inventory inv = mc.player.getInventory();
			for (int slot = 0; slot < 36; slot++) {
				// Display main rows (9..35) above hotbar (0..8)
				int row = slot < 9 ? 3 : (slot - 9) / 9;
				int col = slot % 9;
				int cx = invStartX + col * (CELL + GAP);
				int cy = invStartY + row * (CELL + GAP);
				ItemStack st = inv.getItem(slot);
				String s0Id = st.isEmpty() ? "" : resolveAnySector0Id(st);
				boolean nestedBlocked = !s0Id.isEmpty() && GearAssetRegistry.isForbiddenNestedContainer(s0Id);
				boolean canStore = !s0Id.isEmpty() && !nestedBlocked;
				boolean hover = gfx.mouseX() >= cx && gfx.mouseX() <= cx + CELL && gfx.mouseY() >= cy && gfx.mouseY() <= cy + CELL;

				int bg = nestedBlocked ? 0x77321818 : (hover && canStore ? 0xAA243C32 : 0x7710181F);
				int rim = nestedBlocked ? 0x889C4040 : (hover && canStore ? 0xFF6AE092 : 0x553B4E5A);
				gfx.fill(cx, cy, cx + CELL, cy + CELL, bg);
				gfx.outline(cx, cy, CELL, CELL, rim);
				if (!s0Id.isEmpty()) {
					drawSector0Icon(gfx, s0Id, cx + 2, cy + 2, CELL - 4, nestedBlocked ? 0x77908080 : 0xFFFFFFFF);
					if (st.getCount() > 1) {
						String cnt = Integer.toString(st.getCount());
						gfx.text(this.font, cnt, cx + CELL - this.font.width(cnt) - 2, cy + CELL - 9, 0xFFD8E6EE, true);
					}
					if (hover) {
						hoveredTip = nestedBlocked
							? "Нельзя положить рюкзак в рюкзак"
							: (st.getHoverName().getString() + "  [ЛКМ — в рюкзак]");
					}
					hitboxes.add(new SlotHitbox(cx, cy, CELL, false, slot, s0Id, nestedBlocked));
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

	private static void drawSector0Icon(GuiGraphicsExtractor gfx, String itemId, int x, int y, int size, int tint) {
		Identifier tex = GearAssetRegistry.itemIconTexture(itemId);
		gfx.blit(GuiPipeline.TEXTURED, tex, x, y, 0.0f, 0.0f, size, size, 16, 16, 16, 16, tint);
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
						// Withdraw from backpack slot -> first free inventory slot (extra = 1)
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
						// Store from inventory slot -> first free backpack slot (extra = 0)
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
		if (event.isEscape()) {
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

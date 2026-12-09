package com.sector0.client.gear;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.gear.GearAssetRegistry.GearSpec;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.protocol.Sector0Messages.GearActionRequest;
import com.sector0.client.protocol.Sector0Messages.PlayerGearSync;
import com.sector0.client.radio.EquipmentAssetRegistry;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.GuiPipeline;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.network.chat.Component;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.item.ItemStack;

/**
 * 5A diegetic armor, insertable front/back plate, and tactical gear management overlay (hotkey {@code G}).
 * Positioned on the right half so the player sees their live 1P chest/plate swap animations right beside it.
 * Every click sends an authoritative timed {@code 0x37 GearActionRequest} (zero instant armor swaps).
 */
public final class PlateCarrierScreen extends Screen {
	private record ClickButton(int x, int y, int w, int h, String label, int accentRgb, Runnable onClick) {
		boolean contains(double mx, double my) {
			return mx >= x && mx <= x + w && my >= y && my <= y + h;
		}
	}

	private record InvGearEntry(int slot, String itemId, String label) {
	}

	private final List<ClickButton> buttons = new ArrayList<>();

	public PlateCarrierScreen() {
		super(Component.translatable("gui.sector0.gear.plate_menu_title"));
	}

	@Override
	public boolean isPauseScreen() {
		return false;
	}

	@Override
	public void extractRenderState(GuiGraphicsExtractor gfx) {
		buttons.clear();
		Minecraft mc = Minecraft.getInstance();
		PlayerGearSync sync = Sector0ClientMod.worldState().localPlayerGear().orElse(null);

		int panelW = 248;
		int panelH = 266;
		int px = Math.max(12, this.width - panelW - 18);
		int py = Math.max(16, (this.height - panelH) / 2);

		gfx.fill(px, py, px + panelW, py + panelH, 0xCC0D1318);
		gfx.outline(px, py, panelW, panelH, 0xAA4D6B7C);
		gfx.fill(px + 1, py + 1, px + panelW - 1, py + 22, 0xDD152028);

		String title = Component.translatable("gui.sector0.gear.plate_menu_title").getString();
		gfx.text(this.font, title, px + 8, py + 7, 0xFFEAF5F2, true);

		// Close [X] button
		addAndDrawButton(gfx, px + panelW - 20, py + 4, 15, 14, "X", 0xD94848, () -> this.onClose());

		// Gather available helmets, vests, plates, and backpacks in player's 36-slot main inventory
		List<InvGearEntry> invHelmets = new ArrayList<>();
		List<InvGearEntry> invVests = new ArrayList<>();
		List<InvGearEntry> invPlates = new ArrayList<>();
		List<InvGearEntry> invPacks = new ArrayList<>();
		if (mc != null && mc.player != null) {
			Inventory inv = mc.player.getInventory();
			for (int i = 0; i < 36; i++) {
				ItemStack st = inv.getItem(i);
				if (st.isEmpty()) {
					continue;
				}
				String id = EquipmentAssetRegistry.resolveHeldItemId(st).orElse("");
				GearSpec spec = GearAssetRegistry.lookupSpec(id).orElse(null);
				if (spec == null) {
					continue;
				}
				InvGearEntry entry = new InvGearEntry(i, id, spec.ruName());
				switch (spec.kind()) {
					case GearAssetRegistry.KIND_HELMET -> invHelmets.add(entry);
					case GearAssetRegistry.KIND_VEST -> invVests.add(entry);
					case GearAssetRegistry.KIND_PLATE -> invPlates.add(entry);
					case GearAssetRegistry.KIND_BACKPACK -> invPacks.add(entry);
					default -> {}
				}
			}
		}

		int y = py + 28;
		float totalKg = sync != null ? sync.totalGearKgQ() / 100.0f : 0.0f;
		gfx.text(
			this.font,
			String.format(Locale.ROOT, "Масса снаряжения: %.1f кг", totalKg),
			px + 8, y, totalKg > 26.0f ? 0xFFF2B660 : 0xFFA6C0CC, false
		);
		y += 14;

		// 1) Helmet section
		String helmetId = sync != null ? sync.helmetId() : "";
		int helmetPct = sync != null ? Math.round(sync.helmetDurQ() * 100.0f / 255.0f) : 0;
		y = drawGearSlotRow(
			gfx, px + 8, y, panelW - 16, "Шлем", helmetId, helmetPct,
			() -> sendGearAction(Sector0Messages.GEAR_ACTION_UNEQUIP_HELMET, 0, 0, 0, ""),
			invHelmets,
			e -> sendGearAction(Sector0Messages.GEAR_ACTION_EQUIP_HELMET, e.slot(), 0, 0, e.itemId())
		);

		// 2) Vest / Carrier section
		String vestId = sync != null ? sync.vestId() : "";
		int vestPct = sync != null ? Math.round(sync.vestDurQ() * 100.0f / 255.0f) : 0;
		y = drawGearSlotRow(
			gfx, px + 8, y, panelW - 16, "Бронежилет", vestId, vestPct,
			() -> sendGearAction(Sector0Messages.GEAR_ACTION_UNEQUIP_VEST, 0, 0, 0, ""),
			invVests,
			e -> sendGearAction(Sector0Messages.GEAR_ACTION_EQUIP_VEST, e.slot(), 0, 0, e.itemId())
		);

		// 3) Front & Back Insertable Plates (only active when wearing a vest)
		boolean hasVest = !vestId.isEmpty();
		String frontId = sync != null ? sync.frontPlateId() : "";
		int frontPct = sync != null ? Math.round(sync.frontPlateDurQ() * 100.0f / 255.0f) : 0;
		String backId = sync != null ? sync.backPlateId() : "";
		int backPct = sync != null ? Math.round(sync.backPlateDurQ() * 100.0f / 255.0f) : 0;

		y = drawPlateRow(gfx, px + 8, y, panelW - 16, "Передняя плита", frontId, frontPct, hasVest, false, invPlates);
		y = drawPlateRow(gfx, px + 8, y, panelW - 16, "Задняя плита", backId, backPct, hasVest, true, invPlates);

		// 4) Backpack section
		String bpId = sync != null ? sync.backpackId() : "";
		y = drawGearSlotRow(
			gfx, px + 8, y, panelW - 16, "Рюкзак", bpId, bpId.isEmpty() ? 0 : 100,
			() -> sendGearAction(Sector0Messages.GEAR_ACTION_UNEQUIP_BACKPACK, 0, 0, 0, ""),
			invPacks,
			e -> sendGearAction(Sector0Messages.GEAR_ACTION_EQUIP_BACKPACK, e.slot(), 0, 0, e.itemId())
		);

		// Quick open backpack & toggle NVG footer buttons
		int footY = py + panelH - 22;
		if (!bpId.isEmpty()) {
			addAndDrawButton(gfx, px + 8, footY, 114, 16, "Открыть рюкзак [H]", 0x4EA87E, () ->
				sendGearAction(Sector0Messages.GEAR_ACTION_OPEN_BACKPACK, 0, 0, 0, bpId)
			);
		}
		if (!helmetId.isEmpty()) {
			boolean nvgOn = sync != null && (sync.gearFlags() & Sector0Messages.GEAR_FLAG_NVG_ACTIVE) != 0;
			addAndDrawButton(gfx, px + panelW - 118, footY, 110, 16, nvgOn ? "ПНВ: ВКЛ [K]" : "ПНВ: ВЫКЛ [K]",
				nvgOn ? 0x46E06E : 0x5C7888, () -> {
					Sector0Network.send(new GearActionRequest(Sector0Messages.GEAR_ACTION_TOGGLE_NVG, 0, 0, 0));
				}
			);
		}
	}

	private int drawGearSlotRow(
		GuiGraphicsExtractor gfx,
		int x, int y, int w,
		String heading,
		String wornId,
		int durPct,
		Runnable onUnequip,
		List<InvGearEntry> invOptions,
		java.util.function.Consumer<InvGearEntry> onEquip
	) {
		int rowH = 38;
		gfx.fill(x, y, x + w, y + rowH, 0x99121B22);
		gfx.outline(x, y, w, rowH, 0x66405A68);
		gfx.text(this.font, heading, x + 5, y + 3, 0xFF90B2C4, false);

		if (wornId != null && !wornId.isEmpty()) {
			GearSpec spec = GearAssetRegistry.lookupSpec(wornId).orElse(null);
			String name = spec != null ? spec.ruName() : wornId;
			gfx.blit(GuiPipeline.TEXTURED, GearAssetRegistry.itemIconTexture(wornId),
				x + 5, y + 15, 0.0f, 0.0f, 18, 18, 16, 16, 16, 16, 0xFFFFFFFF);
			gfx.text(this.font, name, x + 28, y + 15, 0xFFEAF5F2, false);
			if (spec != null && spec.armorClass() > 0) {
				drawDurabilityBar(gfx, x + 28, y + 27, w - 92, durPct, spec.armorClass());
			}
			addAndDrawButton(gfx, x + w - 56, y + 15, 52, 16, "Снять", 0xC85A4B, onUnequip);
		} else {
			gfx.text(this.font, "Пусто", x + 8, y + 18, 0xFF687A84, false);
			if (!invOptions.isEmpty()) {
				InvGearEntry first = invOptions.get(0);
				addAndDrawButton(gfx, x + w - 108, y + 15, 104, 16, "Надеть " + shortTag(first.itemId()), 0x4EA87E,
					() -> onEquip.accept(first));
			}
		}
		return y + rowH + 4;
	}

	private int drawPlateRow(
		GuiGraphicsExtractor gfx,
		int x, int y, int w,
		String heading,
		String plateId,
		int durPct,
		boolean hasVest,
		boolean back,
		List<InvGearEntry> invPlates
	) {
		int rowH = 42;
		gfx.fill(x, y, x + w, y + rowH, hasVest ? 0x99162028 : 0x660E1418);
		gfx.outline(x, y, w, rowH, hasVest ? 0x7754788A : 0x4430404A);
		gfx.text(this.font, heading, x + 5, y + 3, hasVest ? 0xFFB8D4E2 : 0xFF5A6A74, false);

		if (!hasVest) {
			gfx.text(this.font, "Наденьте бронежилет", x + 8, y + 20, 0xFF5E707A, false);
			return y + rowH + 4;
		}
		int swapAct = back ? Sector0Messages.GEAR_ACTION_SWAP_BACK_PLATE : Sector0Messages.GEAR_ACTION_SWAP_FRONT_PLATE;
		int remAct = back ? Sector0Messages.GEAR_ACTION_REMOVE_BACK_PLATE : Sector0Messages.GEAR_ACTION_REMOVE_FRONT_PLATE;

		if (plateId != null && !plateId.isEmpty()) {
			GearSpec spec = GearAssetRegistry.lookupSpec(plateId).orElse(null);
			gfx.blit(GuiPipeline.TEXTURED, GearAssetRegistry.itemIconTexture(plateId),
				x + 5, y + 16, 0.0f, 0.0f, 18, 18, 16, 16, 16, 16, 0xFFFFFFFF);
			gfx.text(this.font, spec != null ? spec.ruName() : plateId, x + 27, y + 15, 0xFFEAF5F2, false);
			drawDurabilityBar(gfx, x + 27, y + 27, w - 128, durPct, spec != null ? spec.armorClass() : 3);
			addAndDrawButton(gfx, x + w - 48, y + 18, 44, 15, "Вынуть", 0xC85A4B,
				() -> sendGearAction(remAct, 0, 0, 0, plateId));
		} else {
			gfx.text(this.font, "Карман пуст", x + 8, y + 20, 0xFF7B8E98, false);
		}
		if (!invPlates.isEmpty()) {
			InvGearEntry p = invPlates.get(0);
			int bx = (plateId != null && !plateId.isEmpty()) ? (x + w - 98) : (x + w - 92);
			int bw = (plateId != null && !plateId.isEmpty()) ? 48 : 88;
			String lbl = (plateId != null && !plateId.isEmpty()) ? "Смена" : ("+ " + shortTag(p.itemId()));
			addAndDrawButton(gfx, bx, y + 18, bw, 15, lbl, 0x4EA87E,
				() -> sendGearAction(swapAct, p.slot(), 0, 0, p.itemId()));
		}
		return y + rowH + 4;
	}

	private void drawDurabilityBar(GuiGraphicsExtractor gfx, int x, int y, int w, int pct, int armorClass) {
		int clamped = Math.clamp(pct, 0, 100);
		gfx.fill(x, y, x + w, y + 5, 0xAA0A1014);
		int fillW = Math.round(w * (clamped / 100.0f));
		int col = clamped > 60 ? 0xFF4AD97C : (clamped > 25 ? 0xFFE6B44C : 0xFFD94A4A);
		if (fillW > 0) {
			gfx.fill(x, y, x + fillW, y + 5, col);
		}
		gfx.text(this.font, "кл." + armorClass + " " + clamped + "%", x + w + 4, y - 2, 0xFFB8CAD4, false);
	}

	private void addAndDrawButton(
		GuiGraphicsExtractor gfx, int x, int y, int w, int h, String label, int accentRgb, Runnable onClick
	) {
		boolean hover = gfx.mouseX() >= x && gfx.mouseX() <= x + w && gfx.mouseY() >= y && gfx.mouseY() <= y + h;
		int bg = hover ? (0xCC000000 | ((accentRgb & 0xFEFEFE) >> 1)) : 0x9916222B;
		int rim = (hover ? 0xFF000000 : 0x99000000) | accentRgb;
		gfx.fill(x, y, x + w, y + h, bg);
		gfx.outline(x, y, w, h, rim);
		gfx.centeredText(this.font, label, x + w / 2, y + (h - 8) / 2, hover ? 0xFFFFFFFF : 0xFFD8E8F0);
		buttons.add(new ClickButton(x, y, w, h, label, accentRgb, onClick));
	}

	private void sendGearAction(int kind, int paramA, int paramB, int extra, String itemHint) {
		Sector0ClientMod.gearClientState().setPendingLocalItemHint(itemHint);
		Sector0Network.send(new GearActionRequest(kind, paramA, paramB, extra));
		this.onClose();
	}

	private static String shortTag(String id) {
		return switch (id) {
			case EquipmentAssetRegistry.ID_HELMET_6B47 -> "6Б47";
			case EquipmentAssetRegistry.ID_HELMET_OPSCORE_FAST -> "FAST";
			case EquipmentAssetRegistry.ID_VEST_6B45 -> "6Б45";
			case EquipmentAssetRegistry.ID_VEST_JPC_AVS -> "JPC";
			case EquipmentAssetRegistry.ID_PLATE_UHMWPE_3 -> "СВМПЭ";
			case EquipmentAssetRegistry.ID_PLATE_CERAMIC_4 -> "Керам.";
			case EquipmentAssetRegistry.ID_PLATE_STEEL_5 -> "БР5";
			case EquipmentAssetRegistry.ID_BACKPACK_ASSAULT_SMALL -> "Штурм.";
			case EquipmentAssetRegistry.ID_BACKPACK_TACTICAL_MED -> "Такт.";
			case EquipmentAssetRegistry.ID_BACKPACK_RAID_LARGE -> "6Ш118";
			default -> id;
		};
	}

	@Override
	public boolean mouseClicked(MouseButtonEvent event, boolean isDoubleClick) {
		if (event.isLeftMouse()) {
			for (ClickButton btn : buttons) {
				if (btn.contains(event.x(), event.y())) {
					btn.onClick().run();
					return true;
				}
			}
		}
		return super.mouseClicked(event, isDoubleClick);
	}

	@Override
	public boolean keyPressed(KeyEvent event) {
		if (event.isEscape()) {
			this.onClose();
			return true;
		}
		return super.keyPressed(event);
	}
}

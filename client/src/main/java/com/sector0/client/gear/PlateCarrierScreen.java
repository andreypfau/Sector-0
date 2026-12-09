package com.sector0.client.gear;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.gear.GearAssetRegistry.GearSpec;
import com.sector0.client.input.Sector0Keybinds;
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
 * Unblurred, responsive down to GUI scale 3 ({@code 427x240}), with crisp non-overlapping columns.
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
	private int helmetChoiceIdx;
	private int vestChoiceIdx;
	private int frontPlateChoiceIdx;
	private int backPlateChoiceIdx;
	private int packChoiceIdx;

	public PlateCarrierScreen() {
		super(Component.literal("Бронежилет и бронеплиты"));
	}

	@Override
	public boolean isPauseScreen() {
		return false;
	}

	@Override
	public void extractBackground(GuiGraphicsExtractor gfx) {
		// Suppress vanilla blur so the live 3D world and player gear remain crystal-clear.
	}

	@Override
	public void extractRenderState(GuiGraphicsExtractor gfx) {
		buttons.clear();
		Minecraft mc = Minecraft.getInstance();
		PlayerGearSync sync = Sector0ClientMod.worldState().localPlayerGear().orElse(null);

		boolean compact = this.height < 260;
		int panelW = Math.min(266, this.width - 12);
		int rowH = compact ? 28 : 34;
		int rowGap = compact ? 2 : 3;
		int headerH = compact ? 16 : 18;
		int footerH = compact ? 18 : 22;
		int panelH = headerH + 3 + (rowH * 5) + (rowGap * 4) + footerH + 3; // 188 px @ 240h -> strictly above hotbar & medical bars!
		int px = Math.max(6, this.width - panelW - 10);
		int py = compact ? 4 : Math.max(4, (this.height - panelH) / 2);

		gfx.fill(px, py, px + panelW, py + panelH, 0xD60C1217);
		gfx.outline(px, py, panelW, panelH, 0xBB4D6B7C);
		gfx.fill(px + 1, py + 1, px + panelW - 1, py + headerH, 0xEE142029);

		float totalKg = sync != null ? sync.totalGearKgQ() / 100.0f : 0.0f;
		gfx.text(this.font, "Снаряжение и плиты", px + 6, py + 5, 0xFFEAF5F2, true);
		String kgStr = String.format(Locale.ROOT, "%.1f кг", totalKg);
		gfx.text(
			this.font, kgStr,
			px + panelW - 24 - this.font.width(kgStr), py + 5,
			totalKg > 26.0f ? 0xFFF2B660 : 0xFFA6C0CC, false
		);
		addAndDrawButton(gfx, px + panelW - 18, py + 2, 14, 14, "X", 0xD94848, this::onClose);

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

		int y = py + headerH + 3;
		int innerW = panelW - 12;

		String helmetId = sync != null ? sync.helmetId() : "";
		int helmetPct = sync != null ? Math.round(sync.helmetDurQ() * 100.0f / 255.0f) : 0;
		helmetChoiceIdx = wrapIndex(helmetChoiceIdx, invHelmets.size());
		y = drawGearSlotRow(
			gfx, px + 6, y, innerW, rowH, "Шлем", helmetId, helmetPct,
			() -> sendGearAction(Sector0Messages.GEAR_ACTION_UNEQUIP_HELMET, 0, 0, 0, ""),
			invHelmets, helmetChoiceIdx, () -> helmetChoiceIdx++,
			e -> sendGearAction(Sector0Messages.GEAR_ACTION_EQUIP_HELMET, e.slot(), 0, 0, e.itemId())
		) + rowGap;

		String vestId = sync != null ? sync.vestId() : "";
		int vestPct = sync != null ? Math.round(sync.vestDurQ() * 100.0f / 255.0f) : 0;
		vestChoiceIdx = wrapIndex(vestChoiceIdx, invVests.size());
		y = drawGearSlotRow(
			gfx, px + 6, y, innerW, rowH, "Бронежилет", vestId, vestPct,
			() -> sendGearAction(Sector0Messages.GEAR_ACTION_UNEQUIP_VEST, 0, 0, 0, ""),
			invVests, vestChoiceIdx, () -> vestChoiceIdx++,
			e -> sendGearAction(Sector0Messages.GEAR_ACTION_EQUIP_VEST, e.slot(), 0, 0, e.itemId())
		) + rowGap;

		boolean hasVest = !vestId.isEmpty();
		String frontId = sync != null ? sync.frontPlateId() : "";
		int frontPct = sync != null ? Math.round(sync.frontPlateDurQ() * 100.0f / 255.0f) : 0;
		String backId = sync != null ? sync.backPlateId() : "";
		int backPct = sync != null ? Math.round(sync.backPlateDurQ() * 100.0f / 255.0f) : 0;
		frontPlateChoiceIdx = wrapIndex(frontPlateChoiceIdx, invPlates.size());
		backPlateChoiceIdx = wrapIndex(backPlateChoiceIdx, invPlates.size());

		y = drawPlateRow(
			gfx, px + 6, y, innerW, rowH, "Перед. плита", frontId, frontPct, hasVest, false,
			invPlates, frontPlateChoiceIdx, () -> frontPlateChoiceIdx++
		) + rowGap;
		y = drawPlateRow(
			gfx, px + 6, y, innerW, rowH, "Задн. плита", backId, backPct, hasVest, true,
			invPlates, backPlateChoiceIdx, () -> backPlateChoiceIdx++
		) + rowGap;

		String bpId = sync != null ? sync.backpackId() : "";
		packChoiceIdx = wrapIndex(packChoiceIdx, invPacks.size());
		y = drawGearSlotRow(
			gfx, px + 6, y, innerW, rowH, "Рюкзак", bpId, bpId.isEmpty() ? 0 : 100,
			() -> sendGearAction(Sector0Messages.GEAR_ACTION_UNEQUIP_BACKPACK, 0, 0, 0, ""),
			invPacks, packChoiceIdx, () -> packChoiceIdx++,
			e -> sendGearAction(Sector0Messages.GEAR_ACTION_EQUIP_BACKPACK, e.slot(), 0, 0, e.itemId())
		) + 4;

		// Footer buttons strictly inside panel bounds
		int footH = compact ? 14 : 15;
		int footY = Math.min(y - 1, py + panelH - footH - 3);
		if (!bpId.isEmpty()) {
			addAndDrawButton(gfx, px + 6, footY, 118, footH, "Открыть рюкзак [B]", 0x4EA87E, () ->
				sendGearAction(Sector0Messages.GEAR_ACTION_OPEN_BACKPACK, 0, 0, 0, bpId)
			);
		}
		if (!helmetId.isEmpty()) {
			boolean nvgOn = sync != null && (sync.gearFlags() & Sector0Messages.GEAR_FLAG_NVG_ACTIVE) != 0;
			addAndDrawButton(gfx, px + panelW - 114, footY, 108, footH, nvgOn ? "ПНВ: ВКЛ [K]" : "ПНВ: ВЫКЛ [K]",
				nvgOn ? 0x46E06E : 0x5C7888, () ->
					Sector0Network.send(new GearActionRequest(Sector0Messages.GEAR_ACTION_TOGGLE_NVG, 0, 0, 0))
			);
		}
	}

	private int drawGearSlotRow(
		GuiGraphicsExtractor gfx,
		int x, int y, int w, int rowH,
		String heading,
		String wornId,
		int durPct,
		Runnable onUnequip,
		List<InvGearEntry> invOptions,
		int choiceIdx,
		Runnable onCycle,
		java.util.function.Consumer<InvGearEntry> onEquip
	) {
		boolean tight = rowH <= 29;
		int btnY = y + (tight ? 10 : 11);
		int btnH = tight ? 14 : 16;
		int iconY = y + (tight ? 10 : 14);
		int nameY = y + (tight ? 10 : 12);
		int barY = y + (tight ? 20 : 24);
		gfx.fill(x, y, x + w, y + rowH, 0xAA121B22);
		gfx.outline(x, y, w, rowH, 0x66405A68);
		gfx.text(this.font, heading, x + 5, y + 2, 0xFF8EB0C2, false);

		if (wornId != null && !wornId.isEmpty()) {
			GearSpec spec = GearAssetRegistry.lookupSpec(wornId).orElse(null);
			String name = trimToWidth(spec != null ? spec.ruName() : wornId, w - 140);
			gfx.blit(GuiPipeline.TEXTURED, GearAssetRegistry.itemIconTexture(wornId),
				x + 4, iconY, 0.0f, 0.0f, 16, 16, 16, 16, 16, 16, 0xFFFFFFFF);
			gfx.text(this.font, name, x + 24, nameY, 0xFFEAF5F2, false);
			if (spec != null && spec.armorClass() > 0) {
				drawDurabilityBar(gfx, x + 24, barY, 62, durPct, spec.armorClass());
			}
			addAndDrawButton(gfx, x + w - 46, btnY, 42, btnH, "Снять", 0xC85A4B, onUnequip);
			if (!invOptions.isEmpty()) {
				InvGearEntry sel = invOptions.get(wrapIndex(choiceIdx, invOptions.size()));
				if (invOptions.size() > 1) {
					addAndDrawButton(gfx, x + w - 109, btnY, 13, btnH, ">", 0x5C7888, onCycle);
				}
				addAndDrawButton(gfx, x + w - 94, btnY, 46, btnH, shortTag(sel.itemId()), 0x4EA87E,
					() -> onEquip.accept(sel));
			}
		} else {
			gfx.text(this.font, "Пусто", x + 6, y + (tight ? 13 : 16), 0xFF687A84, false);
			if (!invOptions.isEmpty()) {
				InvGearEntry sel = invOptions.get(wrapIndex(choiceIdx, invOptions.size()));
				if (invOptions.size() > 1) {
					addAndDrawButton(gfx, x + w - 114, btnY, 14, btnH, ">", 0x5C7888, onCycle);
				}
				addAndDrawButton(gfx, x + w - 98, btnY, 94, btnH, "Надеть " + shortTag(sel.itemId()), 0x4EA87E,
					() -> onEquip.accept(sel));
			}
		}
		return y + rowH;
	}

	private int drawPlateRow(
		GuiGraphicsExtractor gfx,
		int x, int y, int w, int rowH,
		String heading,
		String plateId,
		int durPct,
		boolean hasVest,
		boolean back,
		List<InvGearEntry> invPlates,
		int choiceIdx,
		Runnable onCycle
	) {
		boolean tight = rowH <= 29;
		int btnY = y + (tight ? 10 : 11);
		int btnH = tight ? 14 : 16;
		int iconY = y + (tight ? 10 : 14);
		int nameY = y + (tight ? 10 : 12);
		int barY = y + (tight ? 20 : 24);
		gfx.fill(x, y, x + w, y + rowH, hasVest ? 0xAA162028 : 0x660E1418);
		gfx.outline(x, y, w, rowH, hasVest ? 0x7754788A : 0x4430404A);
		gfx.text(this.font, heading, x + 5, y + 2, hasVest ? 0xFFB8D4E2 : 0xFF5A6A74, false);

		if (!hasVest) {
			gfx.text(this.font, "Наденьте бронежилет", x + 6, y + (tight ? 13 : 16), 0xFF5E707A, false);
			return y + rowH;
		}
		int swapAct = back ? Sector0Messages.GEAR_ACTION_SWAP_BACK_PLATE : Sector0Messages.GEAR_ACTION_SWAP_FRONT_PLATE;
		int remAct = back ? Sector0Messages.GEAR_ACTION_REMOVE_BACK_PLATE : Sector0Messages.GEAR_ACTION_REMOVE_FRONT_PLATE;
		boolean hasPlate = plateId != null && !plateId.isEmpty();

		if (hasPlate) {
			GearSpec spec = GearAssetRegistry.lookupSpec(plateId).orElse(null);
			String shortName = shortPlateLabel(plateId);
			gfx.blit(GuiPipeline.TEXTURED, GearAssetRegistry.itemIconTexture(plateId),
				x + 4, iconY, 0.0f, 0.0f, 16, 16, 16, 16, 16, 16, 0xFFFFFFFF);
			gfx.text(this.font, shortName, x + 24, nameY, 0xFFEAF5F2, false);
			drawDurabilityBar(gfx, x + 24, barY, 52, durPct, spec != null ? spec.armorClass() : 3);
			addAndDrawButton(gfx, x + w - 44, btnY, 40, btnH, "Вын.", 0xC85A4B,
				() -> sendGearAction(remAct, 0, 0, 0, plateId));
		} else {
			gfx.text(this.font, "Карман пуст", x + 6, y + (tight ? 13 : 16), 0xFF7B8E98, false);
		}
		if (!invPlates.isEmpty()) {
			InvGearEntry p = invPlates.get(wrapIndex(choiceIdx, invPlates.size()));
			int bw = hasPlate ? 48 : 80;
			int bx = hasPlate ? (x + w - 94) : (x + w - 84);
			if (invPlates.size() > 1) {
				addAndDrawButton(gfx, bx - 15, btnY, 13, btnH, ">", 0x5C7888, onCycle);
			}
			String lbl = "+ " + shortTag(p.itemId());
			addAndDrawButton(gfx, bx, btnY, bw, btnH, lbl, 0x4EA87E,
				() -> sendGearAction(swapAct, p.slot(), 0, 0, p.itemId()));
		}
		return y + rowH;
	}

	private static int wrapIndex(int idx, int size) {
		if (size <= 0) {
			return 0;
		}
		int r = idx % size;
		return r < 0 ? r + size : r;
	}

	private void drawDurabilityBar(GuiGraphicsExtractor gfx, int x, int y, int barW, int pct, int armorClass) {
		int clamped = Math.clamp(pct, 0, 100);
		gfx.fill(x, y, x + barW, y + 5, 0xAA0A1014);
		int fillW = Math.round(barW * (clamped / 100.0f));
		int col = clamped > 60 ? 0xFF4AD97C : (clamped > 25 ? 0xFFE6B44C : 0xFFD94A4A);
		if (fillW > 0) {
			gfx.fill(x, y, x + fillW, y + 5, col);
		}
		gfx.text(this.font, "кл." + armorClass + " " + clamped + "%", x + barW + 4, y - 2, 0xFFB8CAD4, false);
	}

	private String trimToWidth(String text, int maxPx) {
		if (text == null || this.font.width(text) <= maxPx) {
			return text == null ? "" : text;
		}
		String t = text;
		while (t.length() > 3 && this.font.width(t + "…") > maxPx) {
			t = t.substring(0, t.length() - 1);
		}
		return t + "…";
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
		if (kind == Sector0Messages.GEAR_ACTION_OPEN_BACKPACK) {
			this.onClose();
		}
	}

	private static String shortPlateLabel(String id) {
		return switch (id) {
			case EquipmentAssetRegistry.ID_PLATE_UHMWPE_3 -> "СВМПЭ (3 кл.)";
			case EquipmentAssetRegistry.ID_PLATE_CERAMIC_4 -> "Керамика (4 кл.)";
			case EquipmentAssetRegistry.ID_PLATE_STEEL_5 -> "Сталь БР5 (5 кл.)";
			default -> id;
		};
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
		if (event.isEscape()
			|| (Sector0Keybinds.gearPlateMenuKey() != null && Sector0Keybinds.gearPlateMenuKey().matches(event))) {
			this.onClose();
			return true;
		}
		return super.keyPressed(event);
	}
}

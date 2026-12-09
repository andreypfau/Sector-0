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
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.GuiPipeline;
import net.minecraft.client.gui.components.inventory.SlotWidget;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.inventory.CreativeModeInventoryScreen;
import net.minecraft.client.gui.screens.inventory.InventoryScreen;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.core.component.DataComponents;
import net.minecraft.network.chat.Component;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.inventory.AbstractContainerMenu;
import net.minecraft.world.inventory.ContainerInput;
import net.minecraft.world.inventory.Slot;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.equipment.Equippable;

/**
 * Integrates Sector-0 tactical gear (Helmet, Vest, Front Plate, Back Plate, Backpack + Weight/NVG/Backpack bar)
 * directly into Minecraft's standard {@link InventoryScreen} and {@link CreativeModeInventoryScreen} survival tab,
 * replacing the 4 vanilla armor slots while preserving {@code fpv_goggles} in the head slot and blocking manual
 * vanilla Minecraft armor placement.
 */
public final class InventoryTacticalGearOverlay {
	public static final int SLOT_HEAD_INV_INDEX = 39;
	public static final int SLOT_CHEST_INV_INDEX = 38;
	public static final int SLOT_LEGS_INV_INDEX = 37;
	public static final int SLOT_FEET_INV_INDEX = 36;

	public static final int TACTICAL_HELMET = 0;
	public static final int TACTICAL_VEST = 1;
	public static final int TACTICAL_FRONT_PLATE = 2;
	public static final int TACTICAL_BACK_PLATE = 3;
	public static final int TACTICAL_BACKPACK = 4;

	private static final List<String> CREATIVE_GEAR_INDEX_TABLE = List.of(
		EquipmentAssetRegistry.ID_HELMET_6B47,
		EquipmentAssetRegistry.ID_HELMET_OPSCORE_FAST,
		EquipmentAssetRegistry.ID_VEST_6B45,
		EquipmentAssetRegistry.ID_VEST_JPC_AVS,
		EquipmentAssetRegistry.ID_PLATE_UHMWPE_3,
		EquipmentAssetRegistry.ID_PLATE_CERAMIC_4,
		EquipmentAssetRegistry.ID_PLATE_STEEL_5,
		EquipmentAssetRegistry.ID_BACKPACK_ASSAULT_SMALL,
		EquipmentAssetRegistry.ID_BACKPACK_TACTICAL_MED,
		EquipmentAssetRegistry.ID_BACKPACK_RAID_LARGE
	);

	private record Rect(int x, int y, int w, int h) {
		boolean contains(double mx, double my) {
			return mx >= x && mx < x + w && my >= y && my < y + h;
		}
	}

	private InventoryTacticalGearOverlay() {
	}

	/** Canonical Creative cursor item index (`0..9`) matching `gear_plugin::creative_gear_id_from_index`. */
	public static int creativeGearIndex(String itemId) {
		if (itemId == null || itemId.isEmpty()) {
			return -1;
		}
		return CREATIVE_GEAR_INDEX_TABLE.indexOf(itemId);
	}

	/** True when the given screen should display and route the native Inventory tactical gear UI. */
	public static boolean isSupportedScreen(Screen screen) {
		if (screen instanceof InventoryScreen) {
			return true;
		}
		return screen instanceof CreativeModeInventoryScreen creative && creative.isInventoryOpen();
	}

	/** Maps a player inventory slot index (`36..39`) to our tactical slot id (`0..3`), or `-1`. */
	public static int tacticalSlotFromArmorInvIndex(int containerSlot) {
		return switch (containerSlot) {
			case SLOT_HEAD_INV_INDEX -> TACTICAL_HELMET;
			case SLOT_CHEST_INV_INDEX -> TACTICAL_VEST;
			case SLOT_LEGS_INV_INDEX -> TACTICAL_FRONT_PLATE;
			case SLOT_FEET_INV_INDEX -> TACTICAL_BACK_PLATE;
			default -> -1;
		};
	}

	/** Returns true if `stack` is vanilla Minecraft wearable armor (excluding `fpv_goggles` and Sector-0 gear). */
	public static boolean isBlockedVanillaArmor(ItemStack stack) {
		if (stack == null || stack.isEmpty()) {
			return false;
		}
		String s0Id = EquipmentAssetRegistry.resolveHeldItemId(stack).orElse("");
		if (!s0Id.isEmpty()) {
			return false;
		}
		Equippable eq = stack.get(DataComponents.EQUIPPABLE);
		if (eq == null) {
			return false;
		}
		EquipmentSlot slot = eq.slot();
		return slot == EquipmentSlot.HEAD
			|| slot == EquipmentSlot.CHEST
			|| slot == EquipmentSlot.LEGS
			|| slot == EquipmentSlot.FEET;
	}

	/** Resolves the GearActionRequest kind for equipping `itemId` into `tacticalSlot`, or `-1` if incompatible. */
	public static int resolveEquipActionForSlot(int tacticalSlot, String itemId, boolean hasVestWorn) {
		if (itemId == null || itemId.isEmpty()) {
			return -1;
		}
		GearSpec spec = GearAssetRegistry.lookupSpec(itemId).orElse(null);
		if (spec == null) {
			return -1;
		}
		return switch (tacticalSlot) {
			case TACTICAL_HELMET -> spec.kind() == GearAssetRegistry.KIND_HELMET
				? Sector0Messages.GEAR_ACTION_EQUIP_HELMET : -1;
			case TACTICAL_VEST -> spec.kind() == GearAssetRegistry.KIND_VEST
				? Sector0Messages.GEAR_ACTION_EQUIP_VEST : -1;
			case TACTICAL_FRONT_PLATE -> (hasVestWorn && spec.kind() == GearAssetRegistry.KIND_PLATE)
				? Sector0Messages.GEAR_ACTION_SWAP_FRONT_PLATE : -1;
			case TACTICAL_BACK_PLATE -> (hasVestWorn && spec.kind() == GearAssetRegistry.KIND_PLATE)
				? Sector0Messages.GEAR_ACTION_SWAP_BACK_PLATE : -1;
			case TACTICAL_BACKPACK -> spec.kind() == GearAssetRegistry.KIND_BACKPACK
				? Sector0Messages.GEAR_ACTION_EQUIP_BACKPACK : -1;
			default -> -1;
		};
	}

	/** Resolves Shift-click equip action for a Sector-0 gear item in main inventory (`0..35`), or `-1`. */
	public static int resolveShiftClickAction(String itemId, PlayerGearSync sync) {
		GearSpec spec = GearAssetRegistry.lookupSpec(itemId).orElse(null);
		if (spec == null) {
			return -1;
		}
		boolean hasVest = sync != null && !sync.vestId().isEmpty();
		boolean hasFront = sync != null && !sync.frontPlateId().isEmpty();
		boolean hasBack = sync != null && !sync.backPlateId().isEmpty();
		return switch (spec.kind()) {
			case GearAssetRegistry.KIND_HELMET -> Sector0Messages.GEAR_ACTION_EQUIP_HELMET;
			case GearAssetRegistry.KIND_VEST -> Sector0Messages.GEAR_ACTION_EQUIP_VEST;
			case GearAssetRegistry.KIND_PLATE -> {
				if (!hasVest) {
					yield -1;
				}
				if (!hasFront) {
					yield Sector0Messages.GEAR_ACTION_SWAP_FRONT_PLATE;
				}
				yield hasBack
					? Sector0Messages.GEAR_ACTION_SWAP_FRONT_PLATE
					: Sector0Messages.GEAR_ACTION_SWAP_BACK_PLATE;
			}
			case GearAssetRegistry.KIND_BACKPACK -> Sector0Messages.GEAR_ACTION_EQUIP_BACKPACK;
			default -> -1;
		};
	}

	private static Rect backpackSlotRect(Screen screen, int leftPos, int topPos) {
		if (screen instanceof CreativeModeInventoryScreen) {
			// Empty gray pocket beside the upper-right legs/feet armor slots on Creative survival tab
			return new Rect(leftPos + 127, topPos + 20, 16, 16);
		}
		// Survival InventoryScreen: directly above Offhand slot (77, 62) in exact 18 px grid alignment!
		return new Rect(leftPos + 77, topPos + 44, 16, 16);
	}

	private static Rect headerBarRect(Screen screen, int leftPos, int topPos, int imageWidth) {
		int barY = screen instanceof CreativeModeInventoryScreen ? (topPos - 44) : (topPos - 19);
		int barW = Math.max(176, imageWidth);
		return new Rect(leftPos, Math.max(2, barY), barW, 16);
	}

	private static Rect nvgButtonRect(Rect bar) {
		return new Rect(bar.x + 56, bar.y + 2, 56, 12);
	}

	private static Rect backpackButtonRect(Rect bar) {
		return new Rect(bar.x + 115, bar.y + 2, bar.w - 118, 12);
	}

	/** Renders tactical gear armor slots, 5th backpack slot, live progress bars, header strip & hover tooltips. */
	public static void renderOverlay(
		Screen screen,
		AbstractContainerMenu menu,
		int leftPos,
		int topPos,
		int imageWidth,
		GuiGraphicsExtractor gfx
	) {
		if (!isSupportedScreen(screen) || menu == null || gfx == null) {
			return;
		}
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || mc.player == null) {
			return;
		}
		Font font = mc.font;
		PlayerGearSync sync = Sector0ClientMod.worldState().localPlayerGear().orElse(null);
		var gAnim = Sector0ClientMod.gearClientState().stateFor(mc.player.getId());
		int activeAction = sync != null ? sync.activeActionKind() : Sector0Messages.GEAR_ACTION_NONE;
		float actionProgress01 = activeAction != Sector0Messages.GEAR_ACTION_NONE
			? Math.clamp(gAnim != null ? gAnim.smoothActionT : (sync.activeActionProgressQ() / 255.0f), 0.0f, 1.0f)
			: 0.0f;

		int mx = gfx.mouseX();
		int my = gfx.mouseY();
		Inventory inv = mc.player.getInventory();
		ItemStack headVanillaStack = inv.getItem(SLOT_HEAD_INV_INDEX);
		boolean fpvGogglesInHead = EquipmentAssetRegistry.ID_FPV_GOGGLES.equals(
			EquipmentAssetRegistry.resolveHeldItemId(headVanillaStack).orElse("")
		);

		String helmetId = sync != null ? sync.helmetId() : "";
		String vestId = sync != null ? sync.vestId() : "";
		String frontId = sync != null ? sync.frontPlateId() : "";
		String backId = sync != null ? sync.backPlateId() : "";
		String bpId = sync != null ? sync.backpackId() : "";
		boolean hasVest = !vestId.isEmpty();

		int hoveredTactical = -1;

		// 1) Draw tactical overlay over the 4 vanilla armor slots (unwrapping CreativeModeInventoryScreen$SlotWrapper!)
		for (Slot slot : menu.slots) {
			if (slot == null || slot.container != inv) {
				continue;
			}
			int tacIdx = tacticalSlotFromArmorInvIndex(resolvePlayerInventoryIndex(screen, slot, mc));
			if (tacIdx < 0) {
				continue;
			}
			int sx = leftPos + slot.x;
			int sy = topPos + slot.y;
			boolean hovered = mx >= sx && mx < sx + 16 && my >= sy && my < sy + 16;

			// If fpv_goggles is currently worn in vanilla Head slot (and no ballistic helmet), keep vanilla rendering untouched!
			if (tacIdx == TACTICAL_HELMET && fpvGogglesInHead && helmetId.isEmpty()) {
				drawSlotActionProgress(gfx, sx, sy, activeAction, actionProgress01, tacIdx);
				continue;
			}

			String wornId = switch (tacIdx) {
				case TACTICAL_HELMET -> helmetId;
				case TACTICAL_VEST -> vestId;
				case TACTICAL_FRONT_PLATE -> frontId;
				case TACTICAL_BACK_PLATE -> backId;
				default -> "";
			};
			int durPct = switch (tacIdx) {
				case TACTICAL_HELMET -> sync != null ? Math.round(sync.helmetDurQ() * 100.0f / 255.0f) : 0;
				case TACTICAL_VEST -> sync != null ? Math.round(sync.vestDurQ() * 100.0f / 255.0f) : 0;
				case TACTICAL_FRONT_PLATE -> sync != null ? Math.round(sync.frontPlateDurQ() * 100.0f / 255.0f) : 0;
				case TACTICAL_BACK_PLATE -> sync != null ? Math.round(sync.backPlateDurQ() * 100.0f / 255.0f) : 0;
				default -> 0;
			};
			boolean locked = (tacIdx == TACTICAL_FRONT_PLATE || tacIdx == TACTICAL_BACK_PLATE) && !hasVest;
			String emptyTag = switch (tacIdx) {
				case TACTICAL_HELMET -> "ШЛ";
				case TACTICAL_VEST -> "БЖ";
				case TACTICAL_FRONT_PLATE -> "ПП";
				case TACTICAL_BACK_PLATE -> "ЗП";
				default -> "";
			};

			drawTacticalSlot(gfx, font, sx, sy, wornId, durPct, locked, hovered, emptyTag);
			drawSlotActionProgress(gfx, sx, sy, activeAction, actionProgress01, tacIdx);
			if (hovered) {
				hoveredTactical = tacIdx;
			}
		}

		// 2) Draw 5th Tactical Slot: Backpack (Рюкзак) with matching recessed vanilla-style bezel
		Rect bpRect = backpackSlotRect(screen, leftPos, topPos);
		boolean bpHovered = bpRect.contains(mx, my);
		gfx.fill(bpRect.x - 1, bpRect.y - 1, bpRect.x + 17, bpRect.y + 17, 0xFF373737);
		gfx.fill(bpRect.x, bpRect.y, bpRect.x + 17, bpRect.y + 17, 0xFFFFFFFF);
		drawTacticalSlot(gfx, font, bpRect.x, bpRect.y, bpId, bpId.isEmpty() ? 0 : 100, false, bpHovered, "РК");
		drawSlotActionProgress(gfx, bpRect.x, bpRect.y, activeAction, actionProgress01, TACTICAL_BACKPACK);
		if (bpHovered) {
			hoveredTactical = TACTICAL_BACKPACK;
		}

		// 3) Draw Compact Tactical Bar above Inventory (Weight + ПНВ [K] + Рюкзак [B])
		Rect bar = headerBarRect(screen, leftPos, topPos, imageWidth);
		gfx.fill(bar.x, bar.y, bar.x + bar.w, bar.y + bar.h, 0xD80D1419);
		gfx.outline(bar.x, bar.y, bar.w, bar.h, 0xBB4E6C7D);
		float totalKg = sync != null ? sync.totalGearKgQ() / 100.0f : 0.0f;
		String kgText = String.format(Locale.ROOT, "%.1f кг", totalKg);
		int kgCol = totalKg > 26.0f ? 0xFFF2B660 : 0xFFCDE2EC;
		gfx.text(font, kgText, bar.x + 5, bar.y + 4, kgCol, false);

		Rect nvgBtn = nvgButtonRect(bar);
		boolean hasHelmet = !helmetId.isEmpty();
		boolean nvgOn = sync != null && (sync.gearFlags() & Sector0Messages.GEAR_FLAG_NVG_ACTIVE) != 0;
		drawCompactBarButton(
			gfx, font, nvgBtn,
			nvgOn ? "ПНВ ВКЛ" : "ПНВ [K]",
			hasHelmet ? (nvgOn ? 0x3FD668 : 0x567788) : 0x323E46,
			hasHelmet, nvgBtn.contains(mx, my)
		);

		Rect bpBtn = backpackButtonRect(bar);
		boolean hasBp = !bpId.isEmpty();
		drawCompactBarButton(
			gfx, font, bpBtn,
			"Рюкзак [B]",
			hasBp ? 0x4EA87E : 0x323E46,
			hasBp, bpBtn.contains(mx, my)
		);

		// 4) Rich hover tooltip for whichever tactical slot cursor is over (when not carrying an item)
		if (hoveredTactical >= 0 && menu.getCarried().isEmpty()) {
			List<Component> lines = buildSlotTooltip(hoveredTactical, sync);
			if (!lines.isEmpty()) {
				gfx.setComponentTooltipForNextFrame(font, lines, mx, my);
			}
		}
	}

	private static void drawTacticalSlot(
		GuiGraphicsExtractor gfx,
		Font font,
		int sx,
		int sy,
		String wornId,
		int durPct,
		boolean locked,
		boolean hovered,
		String emptyTag
	) {
		int bg = locked ? 0xFF1A1E22 : (wornId != null && !wornId.isEmpty() ? 0xFF1A2831 : 0xFF212930);
		gfx.fill(sx, sy, sx + 16, sy + 16, bg);
		int border = hovered
			? 0xCC9AD6EA
			: (locked ? 0x55404850 : (wornId != null && !wornId.isEmpty() ? 0x995B8296 : 0x66435966));
		gfx.outline(sx, sy, 16, 16, border);

		if (wornId != null && !wornId.isEmpty()) {
			gfx.blit(
				GuiPipeline.TEXTURED,
				GearAssetRegistry.itemIconTexture(wornId),
				sx, sy, 0.0f, 0.0f, 16, 16, 16, 16, 16, 16, 0xFFFFFFFF
			);
			GearSpec spec = GearAssetRegistry.lookupSpec(wornId).orElse(null);
			if (spec != null && spec.armorClass() > 0) {
				int clamped = Math.clamp(durPct, 0, 100);
				int fillW = Math.round(14.0f * (clamped / 100.0f));
				int barCol = clamped > 60 ? 0xFF4AD97C : (clamped > 25 ? 0xFFE6B44C : 0xFFD94A4A);
				gfx.fill(sx + 1, sy + 13, sx + 15, sy + 15, 0xCC090E12);
				if (fillW > 0) {
					gfx.fill(sx + 1, sy + 13, sx + 1 + fillW, sy + 15, barCol);
				}
			}
		} else {
			int tagW = font.width(emptyTag);
			int tagCol = locked ? 0xFF4A535B : 0xFF7B94A2;
			gfx.text(font, emptyTag, sx + (16 - tagW) / 2, sy + 4, tagCol, false);
		}
		if (hovered) {
			gfx.fill(sx, sy, sx + 16, sy + 16, 0x44FFFFFF);
		}
	}

	private static void drawSlotActionProgress(
		GuiGraphicsExtractor gfx,
		int sx,
		int sy,
		int activeAction,
		float progress01,
		int tacSlot
	) {
		if (!actionTargetsSlot(activeAction, tacSlot)) {
			return;
		}
		int w = Math.clamp(Math.round(14.0f * progress01), 1, 14);
		gfx.fill(sx + 1, sy + 1, sx + 15, sy + 4, 0xDD0B1318);
		gfx.fill(sx + 1, sy + 1, sx + 1 + w, sy + 4, 0xFF56E38D);
	}

	private static boolean actionTargetsSlot(int actionKind, int tacSlot) {
		return switch (actionKind) {
			case Sector0Messages.GEAR_ACTION_EQUIP_HELMET, Sector0Messages.GEAR_ACTION_UNEQUIP_HELMET ->
				tacSlot == TACTICAL_HELMET;
			case Sector0Messages.GEAR_ACTION_EQUIP_VEST, Sector0Messages.GEAR_ACTION_UNEQUIP_VEST ->
				tacSlot == TACTICAL_VEST;
			case Sector0Messages.GEAR_ACTION_SWAP_FRONT_PLATE, Sector0Messages.GEAR_ACTION_REMOVE_FRONT_PLATE ->
				tacSlot == TACTICAL_FRONT_PLATE;
			case Sector0Messages.GEAR_ACTION_SWAP_BACK_PLATE, Sector0Messages.GEAR_ACTION_REMOVE_BACK_PLATE ->
				tacSlot == TACTICAL_BACK_PLATE;
			case Sector0Messages.GEAR_ACTION_EQUIP_BACKPACK, Sector0Messages.GEAR_ACTION_UNEQUIP_BACKPACK,
				Sector0Messages.GEAR_ACTION_OPEN_BACKPACK, Sector0Messages.GEAR_ACTION_CLOSE_BACKPACK ->
				tacSlot == TACTICAL_BACKPACK;
			default -> false;
		};
	}

	private static void drawCompactBarButton(
		GuiGraphicsExtractor gfx,
		Font font,
		Rect r,
		String label,
		int accentRgb,
		boolean enabled,
		boolean hovered
	) {
		int fill = enabled
			? ((hovered ? 0xD8000000 : 0xAA000000) | ((accentRgb >> 1) & 0x7F7F7F))
			: 0x88141A1F;
		int border = enabled ? (0xFF000000 | accentRgb) : 0x553B4952;
		int textCol = enabled ? 0xFFF0F7FA : 0xFF6B7B84;
		gfx.fill(r.x, r.y, r.x + r.w, r.y + r.h, fill);
		gfx.outline(r.x, r.y, r.w, r.h, border);
		int tw = font.width(label);
		gfx.text(font, label, r.x + (r.w - tw) / 2, r.y + 2, textCol, false);
	}

	private static List<Component> buildSlotTooltip(int tacSlot, PlayerGearSync sync) {
		List<Component> lines = new ArrayList<>(4);
		String heading = switch (tacSlot) {
			case TACTICAL_HELMET -> "Шлем / ПНВ";
			case TACTICAL_VEST -> "Бронежилет";
			case TACTICAL_FRONT_PLATE -> "Передняя бронеплита";
			case TACTICAL_BACK_PLATE -> "Задняя бронеплита";
			case TACTICAL_BACKPACK -> "Тактический рюкзак";
			default -> "";
		};
		lines.add(Component.literal("§b" + heading));
		boolean hasVest = sync != null && !sync.vestId().isEmpty();
		String wornId = sync == null ? "" : switch (tacSlot) {
			case TACTICAL_HELMET -> sync.helmetId();
			case TACTICAL_VEST -> sync.vestId();
			case TACTICAL_FRONT_PLATE -> sync.frontPlateId();
			case TACTICAL_BACK_PLATE -> sync.backPlateId();
			case TACTICAL_BACKPACK -> sync.backpackId();
			default -> "";
		};
		int durPct = sync == null ? 0 : switch (tacSlot) {
			case TACTICAL_HELMET -> Math.round(sync.helmetDurQ() * 100.0f / 255.0f);
			case TACTICAL_VEST -> Math.round(sync.vestDurQ() * 100.0f / 255.0f);
			case TACTICAL_FRONT_PLATE -> Math.round(sync.frontPlateDurQ() * 100.0f / 255.0f);
			case TACTICAL_BACK_PLATE -> Math.round(sync.backPlateDurQ() * 100.0f / 255.0f);
			default -> 100;
		};
		if ((tacSlot == TACTICAL_FRONT_PLATE || tacSlot == TACTICAL_BACK_PLATE) && !hasVest) {
			lines.add(Component.literal("§7Сначала наденьте бронежилет"));
			return lines;
		}
		if (wornId != null && !wornId.isEmpty()) {
			GearSpec spec = GearAssetRegistry.lookupSpec(wornId).orElse(null);
			lines.add(Component.literal("§f" + (spec != null ? spec.ruName() : wornId)));
			if (spec != null && spec.armorClass() > 0) {
				lines.add(Component.literal(String.format(Locale.ROOT, "§aКласс %d  •  Прочность %d%%  •  %.1f кг",
					spec.armorClass(), Math.clamp(durPct, 0, 100), spec.massKg())));
			} else if (spec != null) {
				lines.add(Component.literal(String.format(Locale.ROOT, "§7Вес: %.1f кг", spec.massKg())));
			}
			lines.add(Component.literal("§8ЛКМ — снять  •  Перетащите предмет — заменить"));
		} else {
			lines.add(Component.literal("§7Пусто"));
			lines.add(Component.literal("§8ЛКМ — надеть из инвентаря  •  Перетащите предмет"));
		}
		return lines;
	}

	/**
	 * Resolves the canonical player {@link Inventory} slot index (`0..35` main+hotbar, `36..39` armor, `40` offhand)
	 * across both {@link InventoryScreen} and {@link CreativeModeInventoryScreen} (whose {@code SlotWrapper}
	 * stores the {@code InventoryMenu} index `5..45` in {@link Slot#getContainerSlot()}).
	 */
	public static int resolvePlayerInventoryIndex(Screen screen, Slot slot, Minecraft mc) {
		if (slot == null) {
			return -1;
		}
		int raw = slot.getContainerSlot();
		if (screen instanceof CreativeModeInventoryScreen
			&& mc != null && mc.player != null && mc.player.inventoryMenu != null) {
			return resolveCreativeMenuSlotIndex(raw, mc.player.inventoryMenu.slots);
		}
		return raw;
	}

	/** Pure helper mapping Creative Survival-tab `SlotWrapper` menu indices (`5..45`) to real `Inventory` indices. */
	public static int resolveCreativeMenuSlotIndex(int menuSlotIndex, java.util.List<Slot> inventoryMenuSlots) {
		if (inventoryMenuSlots != null && menuSlotIndex >= 0 && menuSlotIndex < inventoryMenuSlots.size()) {
			Slot target = inventoryMenuSlots.get(menuSlotIndex);
			if (target != null) {
				return target.getContainerSlot();
			}
		}
		// Fallback canonical Minecraft InventoryMenu layout when called outside a live player menu
		if (menuSlotIndex >= 5 && menuSlotIndex <= 8) {
			return 39 - (menuSlotIndex - 5);
		}
		if (menuSlotIndex >= 9 && menuSlotIndex <= 35) {
			return menuSlotIndex;
		}
		if (menuSlotIndex >= 36 && menuSlotIndex <= 44) {
			return menuSlotIndex - 36;
		}
		if (menuSlotIndex == 45) {
			return 40;
		}
		return -1;
	}

	/**
	 * Handles left-clicks on the compact Header Bar (`ПНВ [K]`, `Рюкзак [B]`), 5th Backpack slot (`РК`),
	 * and direct clicks on the 4 tactical armor slots (intercepted BEFORE vanilla {@code setupQuickCrafting} drag!).
	 * Returns {@code true} if the click was consumed.
	 */
	public static boolean handleCustomMouseClick(
		Screen screen,
		AbstractContainerMenu menu,
		int leftPos,
		int topPos,
		int imageWidth,
		MouseButtonEvent event
	) {
		if (!isSupportedScreen(screen) || menu == null || event == null || !event.isLeftMouse()) {
			return false;
		}
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || mc.player == null) {
			return false;
		}
		double mx = event.x();
		double my = event.y();
		PlayerGearSync sync = Sector0ClientMod.worldState().localPlayerGear().orElse(null);

		// 1) Compact Header Bar clicks (NVG & Open Backpack)
		Rect bar = headerBarRect(screen, leftPos, topPos, imageWidth);
		if (nvgButtonRect(bar).contains(mx, my)) {
			if (sync != null && !sync.helmetId().isEmpty()) {
				Sector0Network.send(new GearActionRequest(Sector0Messages.GEAR_ACTION_TOGGLE_NVG, 0, 0, 0));
			}
			return true;
		}
		if (backpackButtonRect(bar).contains(mx, my)) {
			if (sync != null && !sync.backpackId().isEmpty()) {
				Sector0Network.send(new GearActionRequest(Sector0Messages.GEAR_ACTION_OPEN_BACKPACK, 0, 0, 0));
				mc.gui.setScreen(null);
			}
			return true;
		}

		// 2) 5th Tactical Slot: Backpack slot click
		if (backpackSlotRect(screen, leftPos, topPos).contains(mx, my)) {
			return handleTacticalSlotInteraction(mc, menu, TACTICAL_BACKPACK, sync);
		}

		// 3) Direct left-clicks on the 4 tactical armor slots BEFORE AbstractContainerScreen enters setupQuickCrafting
		Inventory inv = mc.player.getInventory();
		for (Slot slot : menu.slots) {
			if (slot == null || slot.container != inv) {
				continue;
			}
			int tacSlot = tacticalSlotFromArmorInvIndex(resolvePlayerInventoryIndex(screen, slot, mc));
			if (tacSlot < 0) {
				continue;
			}
			int sx = leftPos + slot.x;
			int sy = topPos + slot.y;
			if (mx < sx || mx >= sx + 16 || my < sy || my >= sy + 16) {
				continue;
			}
			ItemStack carried = menu.getCarried();
			ItemStack slotItem = slot.getItem();
			String carriedId = EquipmentAssetRegistry.resolveHeldItemId(carried).orElse("");
			String slotItemId = EquipmentAssetRegistry.resolveHeldItemId(slotItem).orElse("");
			boolean ballisticHelmetWorn = sync != null && !sync.helmetId().isEmpty();
			if (tacSlot == TACTICAL_HELMET && !ballisticHelmetWorn) {
				if (EquipmentAssetRegistry.ID_FPV_GOGGLES.equals(carriedId)
					|| (carried.isEmpty() && EquipmentAssetRegistry.ID_FPV_GOGGLES.equals(slotItemId))) {
					return false; // Let vanilla handle fpv_goggles equip/unequip cleanly in Slot 39!
				}
			}
			if (isBlockedVanillaArmor(carried)) {
				return true;
			}
			if (tacSlot == TACTICAL_HELMET && ballisticHelmetWorn
				&& EquipmentAssetRegistry.ID_FPV_GOGGLES.equals(carriedId)) {
				return true;
			}
			return handleTacticalSlotInteraction(mc, menu, tacSlot, sync);
		}
		return false;
	}

	/**
	 * Intercepts clicks on the 4 vanilla armor slots (`36..39`) and Shift-clicks from main inventory (`0..35`).
	 * Returns {@code true} when vanilla `slotClicked` should be canceled.
	 */
	public static boolean handleSlotClicked(
		Screen screen,
		AbstractContainerMenu menu,
		SlotWidget slotWidget,
		int slotId,
		int button,
		ContainerInput input
	) {
		if (!isSupportedScreen(screen) || menu == null || slotWidget == null) {
			return false;
		}
		Slot slot = slotWidget.slot();
		Minecraft mc = Minecraft.getInstance();
		if (slot == null || mc == null || mc.player == null) {
			return false;
		}
		Inventory inv = mc.player.getInventory();
		if (slot.container != inv) {
			return false;
		}
		int containerSlot = resolvePlayerInventoryIndex(screen, slot, mc);
		PlayerGearSync sync = Sector0ClientMod.worldState().localPlayerGear().orElse(null);

		// A) Click directly on one of the 4 armor slots (39=Helmet, 38=Vest, 37=Front Plate, 36=Back Plate)
		int tacSlot = tacticalSlotFromArmorInvIndex(containerSlot);
		if (tacSlot >= 0) {
			ItemStack carried = menu.getCarried();
			ItemStack slotItem = slot.getItem();
			String carriedId = EquipmentAssetRegistry.resolveHeldItemId(carried).orElse("");
			String slotItemId = EquipmentAssetRegistry.resolveHeldItemId(slotItem).orElse("");
			boolean ballisticHelmetWorn = sync != null && !sync.helmetId().isEmpty();

			// Preserve fpv_goggles seamlessly in Head slot (39) ONLY on safe PICKUP/QUICK_MOVE (never arbitrary SWAP)!
			if (tacSlot == TACTICAL_HELMET && !ballisticHelmetWorn) {
				if (input == ContainerInput.PICKUP || input == ContainerInput.QUICK_MOVE) {
					if (EquipmentAssetRegistry.ID_FPV_GOGGLES.equals(carriedId)
						|| (carried.isEmpty() && EquipmentAssetRegistry.ID_FPV_GOGGLES.equals(slotItemId))) {
						return false; // Allow vanilla fpv_goggles equip/unequip in Slot 39!
					}
				} else if (input == ContainerInput.SWAP && button >= 0 && button < 9) {
					ItemStack hotbarStack = inv.getItem(button);
					String hotbarId = EquipmentAssetRegistry.resolveHeldItemId(hotbarStack).orElse("");
					if ((hotbarStack.isEmpty() && EquipmentAssetRegistry.ID_FPV_GOGGLES.equals(slotItemId))
						|| EquipmentAssetRegistry.ID_FPV_GOGGLES.equals(hotbarId)) {
						return false;
					}
				}
			}

			// Always block manual vanilla Minecraft armor placement in Slots 36..39!
			if (isBlockedVanillaArmor(carried)) {
				return true;
			}
			// Also block equipping fpv_goggles while ballistic helmet is active (unequip helmet first)
			if (tacSlot == TACTICAL_HELMET && ballisticHelmetWorn
				&& EquipmentAssetRegistry.ID_FPV_GOGGLES.equals(carriedId)) {
				return true;
			}

			// Strictly gate tactical interaction on left PICKUP (never THROW/Q or SWAP/1..9!)
			if (input == ContainerInput.PICKUP && button == 0) {
				handleTacticalSlotInteraction(mc, menu, tacSlot, sync);
			}
			// Always cancel vanilla armor slot mutation so raw proxy items never enter vanilla armor slots!
			return true;
		}

		// B) Shift-click (`QUICK_MOVE`) on a main inventory slot (`0..35`)
		if (input == ContainerInput.QUICK_MOVE && containerSlot >= 0 && containerSlot < 36) {
			ItemStack clickedStack = slot.getItem();
			if (clickedStack.isEmpty()) {
				return false;
			}
			if (isBlockedVanillaArmor(clickedStack)) {
				// Prevent Shift-clicking vanilla armor into the 4 tactical armor slots!
				return true;
			}
			String itemId = EquipmentAssetRegistry.resolveHeldItemId(clickedStack).orElse("");
			if (EquipmentAssetRegistry.ID_FPV_GOGGLES.equals(itemId)
				&& sync != null && !sync.helmetId().isEmpty()) {
				return true;
			}
			int shiftAction = resolveShiftClickAction(itemId, sync);
			if (shiftAction >= 0) {
				if (sync == null || sync.activeActionKind() == Sector0Messages.GEAR_ACTION_NONE) {
					Sector0Network.send(new GearActionRequest(shiftAction, containerSlot, 0, 0));
				}
				return true;
			}
		}

		return false;
	}

	private static boolean handleTacticalSlotInteraction(
		Minecraft mc,
		AbstractContainerMenu menu,
		int tacSlot,
		PlayerGearSync sync
	) {
		if (mc.player == null) {
			return true;
		}
		if (sync != null && sync.activeActionKind() != Sector0Messages.GEAR_ACTION_NONE) {
			// Reject concurrent actions cleanly while keeping cursor & Inventory screen intact!
			return true;
		}
		boolean hasVest = sync != null && !sync.vestId().isEmpty();
		ItemStack carried = menu.getCarried();

		// 1) Cursor holds a Sector-0 gear item matching this tactical slot -> equip directly from cursor!
		if (!carried.isEmpty()) {
			String carriedId = EquipmentAssetRegistry.resolveHeldItemId(carried).orElse("");
			int equipAct = resolveEquipActionForSlot(tacSlot, carriedId, hasVest);
			if (equipAct >= 0) {
				if (mc.player.isCreative()) {
					int creativeIdx = creativeGearIndex(carriedId);
					if (creativeIdx >= 0) {
						Sector0Network.send(new GearActionRequest(
							equipAct,
							Sector0Messages.GEAR_PARAM_CURSOR_SLOT,
							creativeIdx,
							Sector0Messages.GEAR_FLAG_CREATIVE_CURSOR_ITEM
						));
						menu.setCarried(ItemStack.EMPTY);
					}
				} else {
					Sector0Network.send(new GearActionRequest(
						equipAct,
						Sector0Messages.GEAR_PARAM_CURSOR_SLOT,
						0,
						0
					));
				}
			}
			return true;
		}

		// 2) Empty cursor on an OCCUPIED tactical slot -> unequip / remove plate cleanly while keeping Inventory open!
		String wornId = sync == null ? "" : switch (tacSlot) {
			case TACTICAL_HELMET -> sync.helmetId();
			case TACTICAL_VEST -> sync.vestId();
			case TACTICAL_FRONT_PLATE -> sync.frontPlateId();
			case TACTICAL_BACK_PLATE -> sync.backPlateId();
			case TACTICAL_BACKPACK -> sync.backpackId();
			default -> "";
		};
		if (wornId != null && !wornId.isEmpty()) {
			int unequipAct = switch (tacSlot) {
				case TACTICAL_HELMET -> Sector0Messages.GEAR_ACTION_UNEQUIP_HELMET;
				case TACTICAL_VEST -> Sector0Messages.GEAR_ACTION_UNEQUIP_VEST;
				case TACTICAL_FRONT_PLATE -> Sector0Messages.GEAR_ACTION_REMOVE_FRONT_PLATE;
				case TACTICAL_BACK_PLATE -> Sector0Messages.GEAR_ACTION_REMOVE_BACK_PLATE;
				case TACTICAL_BACKPACK -> Sector0Messages.GEAR_ACTION_UNEQUIP_BACKPACK;
				default -> -1;
			};
			if (unequipAct >= 0) {
				Sector0Network.send(new GearActionRequest(unequipAct, 0, 0, 0));
			}
			return true;
		}

		// 3) Empty cursor on an EMPTY tactical slot -> quick-equip first matching gear item from main inventory (0..35)!
		Inventory inv = mc.player.getInventory();
		for (int i = 0; i < 36; i++) {
			ItemStack st = inv.getItem(i);
			if (st.isEmpty()) {
				continue;
			}
			String id = EquipmentAssetRegistry.resolveHeldItemId(st).orElse("");
			int equipAct = resolveEquipActionForSlot(tacSlot, id, hasVest);
			if (equipAct >= 0) {
				Sector0Network.send(new GearActionRequest(equipAct, i, 0, 0));
				return true;
			}
		}
		return true;
	}
}

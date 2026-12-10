package com.sector0.client.weapon;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.uav.UavCameraState;
import com.sector0.client.weapon.WeaponClientState.DiegeticToast;
import com.sector0.client.weapon.WeaponClientState.InventoryItemRef;
import com.sector0.client.weapon.WeaponClientState.ProjectedSlotAnchor;
import com.sector0.client.weapon.WeaponClientState.SlotOption;
import com.sector0.client.weapon.WeaponSpecLoader.AttachSlotKind;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponCatalog;
import java.util.ArrayList;
import java.util.List;
import net.fabricmc.fabric.api.client.rendering.v1.hud.HudElementRegistry;
import net.fabricmc.fabric.api.client.rendering.v1.hud.VanillaHudElements;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.GuiPipeline;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.item.ItemStack;

/**
 * Diegetic HUD overlay for Sector-0 firearms:
 * <ul>
 *   <li>Floating translucent dark-glass attachment card anchored above the targeted 3D {@code slot_*}
 *       bone during {@code H} customization mode (with real inventory mini-icons, {@code [∅ Снять]},
 *       {@code k/N} index, and {@code [F] Сменить / [Shift+F] Назад}).</li>
 *   <li>Compact center slot-dot reticle ONLY during {@code H} customize mode (vanilla crosshair stays hidden!).</li>
 *   <li>Transient {@code 2.2 s} diegetic toasts for {@code mag_check} verbal estimates, fire-mode switch,
 *       infantry NVG toggle, and low-ceiling stand block — zero persistent numeric ammo HUD.</li>
 * </ul>
 */
public final class WeaponCalloutRenderer {
	private static final int CARD_BG = 0xD812161B;
	private static final int CARD_BORDER_WHITE = 0xFFFFFFFF;
	private static final int TILE_BG = 0xB01C232B;
	private static final int TILE_ACTIVE_BG = 0xCC2C3845;
	private static final int TEXT_PRIMARY = 0xFFF2F6FA;
	private static final int TEXT_MUTED = 0xFF9EB0BE;
	private static final int ACCENT_TACTICAL = 0xFF6BBF73;

	private static boolean registered;

	private WeaponCalloutRenderer() {
	}

	public static void register() {
		if (registered) {
			return;
		}
		registered = true;
		HudElementRegistry.attachElementBefore(
			VanillaHudElements.CHAT,
			Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "weapon_callouts"),
			WeaponCalloutRenderer::render
		);
	}

	public static List<InventoryItemRef> scanCompatibleInventoryItems(Inventory inv) {
		if (inv == null) {
			return List.of();
		}
		List<InventoryItemRef> out = new ArrayList<>();
		int size = inv.getContainerSize();
		for (int i = 0; i < size; i++) {
			ItemStack st = inv.getItem(i);
			if (st == null || st.isEmpty()) {
				continue;
			}
			String id = WeaponAssetRegistry.resolveHeldItemId(st).orElse(null);
			if (id == null || !WeaponAssetRegistry.isAttachmentId(id)) {
				continue;
			}
			int magCount = WeaponAssetRegistry.isMagazineId(id) ? WeaponAssetRegistry.readMagRounds(st).length : 0;
			out.add(new InventoryItemRef(i, id, magCount));
		}
		return out;
	}

	private static void render(GuiGraphicsExtractor gfx) {
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || mc.player == null || mc.gui.screen() != null) {
			return;
		}
		int screenW = mc.getWindow().getGuiScaledWidth();
		int screenH = mc.getWindow().getGuiScaledHeight();

		// 0) Magnified optic BDC reticle (1P78/ACOG) & anti-cheat Iris 2D HUD glare fallback
		WeaponOpticReticleRenderer.renderHudScopeAndIrisFallback(gfx, mc, screenW, screenH);

		if (com.sector0.client.hud.Sector0HudRenderer.isRecordingHudHidden()
			|| Sector0ClientMod.worldState().localSeat().isPresent()
			|| UavCameraState.shared().isActive()) {
			return;
		}
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		Font font = mc.font;
		long nowMs = System.currentTimeMillis();

		// 1) Diegetic H-customize mode floating slot card + tiny center slot-selector dot
		if (ws.isCustomizeMode() && ws.isHoldingFirearm()) {
			renderCustomizeReticleDot(gfx, screenW, screenH);
			renderCustomizeSlotCard(gfx, font, mc, ws, screenW, screenH);
		}

		// 2) Subtle cover-mount indicator when braced in ADS
		if (ws.isHoldingFirearm() && ws.isLocalMounted() && ws.adsProgress01() > 0.5f && !ws.isCustomizeMode()) {
			String label = "[ УПОР ]";
			int w = font.width(label) + 10;
			int x0 = (screenW - w) / 2;
			int y0 = screenH - 64;
			gfx.fill(x0, y0, x0 + w, y0 + 14, 0xA812161B);
			gfx.horizontalLine(x0, x0 + w - 1, y0, ACCENT_TACTICAL);
			gfx.centeredText(font, label, screenW / 2, y0 + 3, 0xFFD9F7DE);
		}

		// 3) Transient 2.2 s diegetic toast (mag_check verbal estimate, fire mode, NVG, ceiling block)
		DiegeticToast toast = ws.activeToast(nowMs).orElse(null);
		if (toast != null) {
			renderDiegeticToast(gfx, font, toast, screenW, screenH);
		}
	}

	private static void renderCustomizeReticleDot(GuiGraphicsExtractor gfx, int screenW, int screenH) {
		int cx = screenW / 2;
		int cy = screenH / 2;
		gfx.fill(cx - 2, cy - 2, cx + 3, cy + 3, 0x9906090C);
		gfx.fill(cx - 1, cy - 1, cx + 2, cy + 2, 0xFFFFFFFF);
	}

	private static void renderCustomizeSlotCard(
		GuiGraphicsExtractor gfx,
		Font font,
		Minecraft mc,
		WeaponClientState ws,
		int screenW,
		int screenH
	) {
		AttachSlotKind slot = ws.selectedSlotKind();
		WeaponCatalog catalog = Sector0ClientMod.weaponAssetRegistry().catalog();
		String equippedId = ws.equippedAttachment(slot);
		List<InventoryItemRef> invItems = scanCompatibleInventoryItems(mc.player.getInventory());
		List<SlotOption> options = WeaponClientState.resolveCompatibleSlotOptions(
			catalog, ws.heldWeaponId(), slot, equippedId, invItems
		);

		int activeIdx = 0;
		for (int i = 0; i < options.size(); i++) {
			if (options.get(i).equipped()) {
				activeIdx = i;
				break;
			}
		}

		String slotTitle = WeaponAssetRegistry.slotNameRu(slot);
		String counter = (activeIdx + 1) + "/" + Math.max(1, options.size());
		String activeName = (equippedId == null || equippedId.isEmpty())
			? (slot == AttachSlotKind.OPTIC ? "Штатная механика" : "Пусто")
			: WeaponAssetRegistry.displayNameRu(equippedId);
		if (slot == AttachSlotKind.MAG && equippedId != null && !equippedId.isEmpty()) {
			int curMagCap = catalog.attachment(equippedId).map(m -> m.capacity()).orElse(30);
			activeName = activeName + " (" + ws.magCountFor3DVisuals() + "/" + curMagCap + ")";
		}
		String footer = "[Колёсико] Сменить   [C] Выход";

		int tileSize = 18;
		int tileGap = 4;
		int maxTiles = Math.min(options.size(), 7);
		int tilesRowW = maxTiles * tileSize + Math.max(0, maxTiles - 1) * tileGap;
		int headerW = font.width(slotTitle) + 14 + font.width(counter);
		int contentW = Math.max(Math.max(headerW, font.width(activeName)), Math.max(tilesRowW, font.width(footer)));
		int padX = 8;
		int padY = 6;
		int cardW = Math.min(screenW - 16, contentW + padX * 2);
		int cardH = padY * 2 + 10 + 12 + tileSize + 6 + 10;
		int pointerH = 5;

		ProjectedSlotAnchor anchor = ws.slotAnchor(slot).filter(ProjectedSlotAnchor::visible).orElse(null);
		int tipX = anchor != null ? Math.round(anchor.screenX()) : screenW / 2;
		int tipY = anchor != null ? Math.round(anchor.screenY()) - 14 : (screenH / 2 - 28);

		int x0 = Math.clamp(tipX - cardW / 2, 8, Math.max(8, screenW - cardW - 8));
		int y0 = Math.clamp(tipY - pointerH - cardH, 8, Math.max(8, screenH - cardH - pointerH - 12));
		int x1 = x0 + cardW;
		int y1 = y0 + cardH;
		int clampedTipX = Math.clamp(tipX, x0 + 10, x1 - 10);

		// Draw subtle 3D slot node dots on all visible attachment anchors + crisp gaze reticle ring
		for (AttachSlotKind candidate : AttachSlotKind.ALL) {
			ProjectedSlotAnchor node = ws.slotAnchor(candidate).filter(ProjectedSlotAnchor::visible).orElse(null);
			if (node == null) {
				continue;
			}
			int nx = Math.round(node.screenX());
			int ny = Math.round(node.screenY());
			boolean selected = candidate == slot;
			int r = selected ? 4 : 2;
			int dotCol = selected ? CARD_BORDER_WHITE : 0xAA8A9BA8;
			gfx.fill(nx - r, ny - r, nx + r + 1, ny + r + 1, selected ? 0xCC121B22 : 0x8810161C);
			gfx.horizontalLine(nx - r, nx + r, ny - r, dotCol);
			gfx.horizontalLine(nx - r, nx + r, ny + r, dotCol);
			gfx.verticalLine(nx - r, ny - r, ny + r, dotCol);
			gfx.verticalLine(nx + r, ny - r, ny + r, dotCol);
		}
		int gx = Math.round(WeaponClientState.customizeGazeScreenX(screenW, ws.customizeGazeX()));
		int gy = Math.round(WeaponClientState.customizeGazeScreenY(screenH, ws.customizeGazeY()));
		int gr = 6;
		gfx.horizontalLine(gx - gr, gx - 2, gy, 0xEEFFFFFF);
		gfx.horizontalLine(gx + 2, gx + gr, gy, 0xEEFFFFFF);
		gfx.verticalLine(gx, gy - gr, gy - 2, 0xEEFFFFFF);
		gfx.verticalLine(gx, gy + 2, gy + gr, 0xEEFFFFFF);
		gfx.fill(gx, gy, gx + 1, gy + 1, 0xFFFFFFFF);

		// Dark tactical glass backdrop + crisp 1 px white frame + bottom pointer triangle
		gfx.fill(x0, y0, x1, y1, CARD_BG);
		gfx.horizontalLine(x0, x1 - 1, y0, CARD_BORDER_WHITE);
		gfx.verticalLine(x0, y0, y1 - 1, CARD_BORDER_WHITE);
		gfx.verticalLine(x1 - 1, y0, y1 - 1, CARD_BORDER_WHITE);
		int triHalf = pointerH - 1;
		gfx.horizontalLine(x0, clampedTipX - triHalf - 1, y1 - 1, CARD_BORDER_WHITE);
		gfx.horizontalLine(clampedTipX + triHalf + 1, x1 - 1, y1 - 1, CARD_BORDER_WHITE);
		for (int dy = 0; dy < pointerH; dy++) {
			int half = pointerH - 1 - dy;
			int py = y1 + dy;
			if (half > 0) {
				gfx.fill(clampedTipX - half, py, clampedTipX + half + 1, py + 1, CARD_BG);
			}
			gfx.fill(clampedTipX - half, py, clampedTipX - half + 1, py + 1, CARD_BORDER_WHITE);
			gfx.fill(clampedTipX + half, py, clampedTipX + half + 1, py + 1, CARD_BORDER_WHITE);
		}

		// Header: slot name + k/N counter
		int cy = y0 + padY;
		gfx.text(font, slotTitle, x0 + padX, cy, TEXT_PRIMARY, false);
		gfx.text(font, counter, x1 - padX - font.width(counter), cy, TEXT_MUTED, false);
		cy += 11;

		// Equipped item title
		gfx.text(font, activeName, x0 + padX, cy, 0xFFD9E6F2, false);
		cy += 12;

		// Real-inventory option mini-icon strip + [∅]
		int tx = x0 + padX;
		for (int i = 0; i < maxTiles; i++) {
			SlotOption opt = options.get(i);
			boolean isCur = opt.equipped();
			gfx.fill(tx, cy, tx + tileSize, cy + tileSize, isCur ? TILE_ACTIVE_BG : TILE_BG);
			int border = isCur ? CARD_BORDER_WHITE : 0x88566470;
			gfx.horizontalLine(tx, tx + tileSize - 1, cy, border);
			gfx.horizontalLine(tx, tx + tileSize - 1, cy + tileSize - 1, border);
			gfx.verticalLine(tx, cy, cy + tileSize - 1, border);
			gfx.verticalLine(tx + tileSize - 1, cy, cy + tileSize - 1, border);
			if (opt.isEmptyDetach()) {
				gfx.centeredText(font, "∅", tx + tileSize / 2, cy + 5, isCur ? 0xFFFFFFFF : TEXT_MUTED);
			} else {
				Identifier icon = WeaponAssetRegistry.itemIconTexture(opt.itemId());
				gfx.blit(
					GuiPipeline.TEXTURED,
					icon,
					tx + 1, cy + 1,
					0.0f, 0.0f,
					16, 16,
					16, 16,
					16, 16,
					0xFFFFFFFF
				);
				if (slot == AttachSlotKind.MAG) {
					int cnt = opt.equipped() ? ws.magCountFor3DVisuals() : opt.magCount();
					String badge = Integer.toString(cnt);
					int bw = font.width(badge);
					gfx.fill(tx + tileSize - bw - 2, cy + tileSize - 9, tx + tileSize - 1, cy + tileSize - 1, 0xCC0A1015);
					gfx.text(font, badge, tx + tileSize - bw - 1, cy + tileSize - 8, cnt > 0 ? 0xFFE6F4E8 : 0xFFE06868, false);
				}
			}
			tx += tileSize + tileGap;
		}
		cy += tileSize + 5;

		// Footer hint
		gfx.text(font, footer, x0 + padX, cy, TEXT_MUTED, false);
	}

	private static void renderDiegeticToast(
		GuiGraphicsExtractor gfx,
		Font font,
		DiegeticToast toast,
		int screenW,
		int screenH
	) {
		String txt = toast.text();
		int padX = 10;
		int w = font.width(txt) + padX * 2;
		int h = 18;
		int x0 = (screenW - w) / 2;
		int y0 = screenH - 56;
		gfx.fill(x0, y0, x0 + w, y0 + h, CARD_BG);
		gfx.horizontalLine(x0, x0 + w - 1, y0, toast.accentArgb());
		gfx.horizontalLine(x0, x0 + w - 1, y0 + h - 1, 0x8844525E);
		gfx.verticalLine(x0, y0, y0 + h - 1, 0x8844525E);
		gfx.verticalLine(x0 + w - 1, y0, y0 + h - 1, 0x8844525E);
		gfx.centeredText(font, txt, screenW / 2, y0 + 5, TEXT_PRIMARY);
	}
}

package com.sector0.client.medical.ui;

import com.mojang.blaze3d.platform.cursor.CursorTypes;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.input.Sector0Keybinds;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.medical.MedicalHoldController;
import com.sector0.client.medical.ui.DragDropTrayWidget.InventoryEntry;
import com.sector0.client.medical.ui.DragDropTrayWidget.TrayItemCard;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.BodyViewPose;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.DraggedMedicalPose;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.MedicalPipState;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.ProjectedWoundHit;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.ProjectedZoneHit;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.ResolvedSkin;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.DetailedZoneEntry;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.protocol.Sector0Messages.MedicalInspectQuery;
import com.sector0.client.protocol.Sector0Messages.MedicalInspectSnapshot;
import com.sector0.client.protocol.Sector0Messages.MedicalSessionRequest;
import com.sector0.client.protocol.Sector0Messages.WoundWireEntry;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.RadioInteractionResolver;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit;
import com.sector0.client.uav.UavWorkbenchScreen;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.client.multiplayer.PlayerInfo;
import net.minecraft.client.player.AbstractClientPlayer;
import net.minecraft.network.chat.Component;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.player.PlayerSkin;
import org.lwjgl.sdl.SDLMouse;

/** Body inspection, optional zone selection and server-timed treatment with the held item. */
public final class MedicalInspectionScreen extends Screen {
	private static final float BG_DIM_MAX_ALPHA = 0.56f;
	private static final float OPEN_DURATION_S = 0.24f;
	private static final float PULL_OUT_DURATION_S = 0.22f;

	private final int targetKind;
	private final int targetId;
	private final String targetTitle;
	private final DragDropTrayWidget tray = new DragDropTrayWidget();
	private final MedicalHoldController hold = Sector0ClientMod.worldState().medicalHold();

	private BodyZone focusedZone;
	private BodyZone animatingZone;
	private float zoomProgress01;
	private float openProgress01;
	private float orbitYawDeg = 0.0f;
	private float orbitPitchDeg = 4.0f;
	private float animTimeS;
	private boolean orbiting;
	private double lastMouseX;
	private double lastMouseY;
	private long lastFrameNs;

	// 2-axis damped spring-pendulum physics for 3D dragged medical item on cursor
	private float dragPullProgress01;
	private double dragStartX;
	private double dragStartY;
	private double dragMouseX;
	private double dragMouseY;
	private double prevStepMouseX;
	private double prevStepMouseY;
	private boolean hasPrevStepMouse;
	private float pendulumRollDeg;
	private float pendulumPitchDeg;
	private float pendulumRollVelDeg;
	private float pendulumPitchVelDeg;
	private boolean dragLeftTray;

	private boolean inspectPacketSent;
	private int inspectPollTicks;
	private List<ProjectedZoneHit> lastZoneHits = List.of();
	private List<ProjectedWoundHit> lastWoundHits = List.of();
	private List<TrayItemCard> lastTrayCards = List.of();
	private int closeBtnX, closeBtnY, closeBtnW, closeBtnH;
	private int backBtnX, backBtnY, backBtnW, backBtnH;

	public MedicalInspectionScreen(int targetKind, int targetId, String targetTitle, InventoryEntry initialArmed) {
		super(Component.literal(targetTitle != null ? targetTitle : "Осмотр"));
		this.targetKind = targetKind;
		this.targetId = targetId;
		this.targetTitle = targetTitle != null ? targetTitle : "Состояние";
		if (initialArmed != null && MedicalAssetRegistry.isMedicalItem(initialArmed.itemId())) {
			tray.setArmedItem(initialArmed);
			var tab = DragDropTrayWidget.tabForItem(initialArmed.itemId());
			if (tab != null) {
				tray.setActiveTab(tab);
			}
		}
	}

	@Override
	public boolean isPauseScreen() {
		return false;
	}

	public void cancelHold() {
		hold.cancel(Sector0Network::send);
	}

	@Override
	protected void init() {
		if (!inspectPacketSent) {
			inspectPacketSent = true;
			cancelHold();
			if (targetKind == MedicalClientState.TARGET_SELF) focusedZone = hold.selfZone();
			Sector0Network.send(new MedicalSessionRequest(
				MedicalClientState.REQ_OPEN_INSPECT, targetKind, targetId, BodyZone.THORAX, 0, 0, ""
			));
		}
	}

	@Override
	public void tick() {
		super.tick();
		if (targetKind != MedicalClientState.TARGET_SELF && currentLifeState() != LifeStateKind.DEAD) {
			inspectPollTicks++;
			if (inspectPollTicks >= 10) {
				inspectPollTicks = 0;
				Sector0Network.send(new MedicalInspectQuery(targetKind, targetId));
			}
		}

		if (hold.active()) {
			boolean down = (SDLMouse.nSDL_GetMouseState(0L, 0L) & SDLMouse.SDL_BUTTON_RMASK) != 0;
			sampleHold(false, down);
		}
	}

	private void sampleHold(boolean pressed, boolean down) {
		var player = minecraft.player;
		var world = Sector0ClientMod.worldState();
		if (player == null || !minecraft.isWindowActive() || minecraft.isPaused()
			|| RadioInteractionResolver.isIncapacitated(world, player.getId())
			|| currentLifeState() == LifeStateKind.DEAD || orbiting || tray.draggingItem() != null) {
			cancelHold();
			return;
		}
		var stack = player.getMainHandItem();
		var selection = new MedicalHoldController.Selection(targetKind, targetId, focusedZone,
			player.getInventory().getSelectedSlot(), EquipmentAssetRegistry.resolveHeldItemId(stack).orElse(null), stack);
		if (pressed && !MedicalAssetRegistry.isMedicalItem(selection.itemId())) {
			Sector0ClientMod.medicalClientState().showBanner("Выберите средство на панели быстрого доступа",
				System.currentTimeMillis(), 2200L, true);
			return;
		}
		if (pressed && targetKind != MedicalClientState.TARGET_SELF && currentZones().isEmpty()) {
			Sector0ClientMod.medicalClientState().showBanner("Нет данных осмотра цели", System.currentTimeMillis(), 1800L, true);
			return;
		}
		hold.sample(pressed, down, selection, Sector0Network::send);
	}

	@Override
	public void extractBackground(GuiGraphicsExtractor gfx) {
		// Rendered smoothly as a single radio-style dark layer inside extractRenderState.
	}

	@Override
	public void extractRenderState(GuiGraphicsExtractor gfx) {
		long nowNs = System.nanoTime();
		float dtSec = lastFrameNs == 0L ? 0.016f : Math.clamp((nowNs - lastFrameNs) * 1e-9f, 0.0f, 0.05f);
		lastFrameNs = nowNs;
		animTimeS += dtSec;

		if (openProgress01 < 1.0f) {
			openProgress01 = Math.min(1.0f, openProgress01 + dtSec / OPEN_DURATION_S);
		}
		// Smooth isolated single-limb transition (0 -> 1 hides full body & enlarges chosen part dead-center)
		var progress = hold.progress();
		BodyZone displayZone = progress != null ? progress.zone() : focusedZone;
		if (displayZone != null) {
			animatingZone = displayZone;
			zoomProgress01 = Math.min(1.0f, zoomProgress01 + dtSec * 3.4f);
		} else {
			zoomProgress01 = Math.max(0.0f, zoomProgress01 - dtSec * 3.8f);
			if (zoomProgress01 <= 0.001f) {
				animatingZone = null;
			}
		}

		int mx = gfx.mouseX();
		int my = gfx.mouseY();
		stepDragPendulum(dtSec, mx, my);

		// Compact radio-style narrow translucent right-side icon tray
		int trayW = DragDropTrayWidget.preferredPanelWidth();
		int trayH = Math.min(Math.max(150, this.height - 82), 260);
		int trayX = this.width - trayW - 12;
		int trayY = (this.height - trayH) / 2;
		tray.layout(trayX, trayY, trayW, trayH);

		List<DetailedZoneEntry> zones = currentZones();
		LifeStateKind lifeState = currentLifeState();
		float bleedoutS = currentBleedoutS(nowNs);
		int limpMode = currentLimpMode();
		ResolvedSkin resolvedSkin = resolveTargetSkin();
		boolean slimArms = resolvedSkin.slim();

		// Build tray items strictly from medical supplies & pharma (no food!)
		List<InventoryEntry> inv = this.minecraft != null && this.minecraft.player != null
			? DragDropTrayWidget.scanPlayerInventory(this.minecraft.player.getInventory())
			: List.of();
		if (tray.draggingItem() == null && minecraft.player != null) {
			int selected = minecraft.player.getInventory().getSelectedSlot();
			tray.setArmedItem(inv.stream().filter(e -> e.slot() == selected).findFirst().orElse(null));
		}
		List<InventoryEntry> tabItems = DragDropTrayWidget.filterForTab(inv, tray.activeTab());
		DetailedZoneEntry focusEntry = focusedZone != null ? MedicalClientState.findZone(zones, focusedZone) : null;
		boolean zoneDamaged = focusEntry != null && focusEntry.hp() < focusEntry.maxHpCap() - 0.5f;
		boolean zoneBlacked = focusEntry != null && focusEntry.hp() <= 0.01f;
		boolean anyBodyBleed = MedicalClientState.anyBleeding(zones);
		boolean anyNonLimbHeavy = zones.stream().anyMatch(
			z -> !MedicalClientState.isLimb(z.zone())
				&& z.wounds().stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_HEAVY_BLEED)
		);
		boolean enclosedCab = Sector0ClientMod.worldState().localSeat().isPresent();
		boolean vehMoving = isSeatedVehicleMoving();
		lastTrayCards = DragDropTrayWidget.evaluateCompatibility(
			tabItems, focusedZone, focusEntry != null ? focusEntry.wounds() : List.of(),
			zoneDamaged, zoneBlacked, enclosedCab, vehMoving, lifeState == LifeStateKind.DOWNED,
			anyBodyBleed, anyNonLimbHeavy
		);

		// Fullscreen centered 3D projection (matches TacticalRadioScreen & UavWorkbenchScreen!)
		BodyViewPose bodyPose = new BodyViewPose(
			orbitYawDeg, orbitPitchDeg, animatingZone, zoomProgress01, slimArms, limpMode, lifeState == LifeStateKind.DOWNED, false
		);
		lastZoneHits = MedicalInspectionPipRenderer.projectZoneHitboxes(bodyPose, 0, 0, this.width, this.height);
		lastWoundHits = MedicalInspectionPipRenderer.projectWoundHitboxes(zones, bodyPose, 0, 0, this.width, this.height);

		ProjectedWoundHit hoveredWound = tray.draggingItem() == null && !tray.isInside(mx, my)
			? MedicalInspectionPipRenderer.pickWoundAt(lastWoundHits, mx, my).orElse(null)
			: null;
		ProjectedZoneHit hoveredZone = tray.draggingItem() == null && !tray.isInside(mx, my)
			? (hoveredWound != null
				? lastZoneHits.stream().filter(z -> z.zone() == hoveredWound.zone()).findFirst().orElse(null)
				: MedicalInspectionPipRenderer.pickZoneAt(lastZoneHits, mx, my).orElse(null))
			: null;

		// Stratum 0: Single-layer dark radio-style dim backdrop + narrow translucent icon tray (NO inner gray box!)
		float openT = Pseudo3DUiToolkit.easeOutCubic(openProgress01);
		gfx.fill(0, 0, this.width, this.height, Pseudo3DUiToolkit.applyAlpha(0xFF000000, BG_DIM_MAX_ALPHA * openT));
		tray.renderFrameAndIcons(gfx, this.font, lastTrayCards, mx, my);
		updateCursor(gfx, mx, my, hoveredZone, hoveredWound);

		// Stratum 1: Fullscreen 3D RenderPearl PiP (opaque centered body / big isolated limb + 3D wrap + 3D dragged cursor item!)
		gfx.nextStratum();
		DraggedMedicalPose draggedPose = buildDraggedPose();
		float pipScale = MedicalInspectionPipRenderer.computeBodyPipScale(this.height);
		gfx.guiRenderState.addPicturesInPictureState(new MedicalPipState(
			bodyPose,
			resolvedSkin.texture(),
			zones,
			hoveredZone != null && !hold.active() ? hoveredZone.zone() : null,
			hoveredWound != null && !hold.active() ? hoveredWound.wound().woundId() : 0,
			progress != null ? progress.itemId() : null,
			hold.fraction(),
			0,
			hold.fraction() * (float) (Math.PI * 6.0),
			draggedPose,
			null,
			Map.of(),
			animTimeS,
			0, 0, this.width, this.height,
			pipScale,
			null
		));

		// Foreground HUD, server progress and hover tooltips.
		gfx.nextStratum();
		renderForegroundHud(gfx, zones, lifeState, bleedoutS, mx, my, hoveredZone, hoveredWound);
		super.extractRenderState(gfx);
	}

	private void renderForegroundHud(
		GuiGraphicsExtractor gfx,
		List<DetailedZoneEntry> zones,
		LifeStateKind lifeState,
		float bleedoutS,
		int mx,
		int my,
		ProjectedZoneHit hoveredZone,
		ProjectedWoundHit hoveredWound
	) {
		// Minimal top-left title + HP (zero overlap with top-left HUD because HUD hides while screen open!)
		float totalHp = MedicalClientState.totalHp(zones);
		float maxHp = MedicalClientState.totalMaxHp(zones);
		String header = (focusedZone != null ? (MedicalClientState.zoneNameRu(focusedZone) + "  •  ") : (targetTitle + "  •  "))
			+ String.format(Locale.ROOT, "%.0f / %.0f HP", totalHp, maxHp);
		gfx.text(this.font, header, 14, 12, 0xFFEAF3F0, true);

		if (lifeState == LifeStateKind.DOWNED) {
			String bleedTxt = String.format(Locale.ROOT, "НОКАУТ • %.1f с", Math.max(0.0f, bleedoutS));
			int bleedW = this.font.width(bleedTxt);
			int minBleedX = 14 + this.font.width(header) + 10;
			int maxBleedX = Math.max(minBleedX, this.width - 42 - bleedW);
			int bleedX = Math.clamp(this.width / 2 - bleedW / 2, minBleedX, maxBleedX);
			gfx.text(this.font, bleedTxt, bleedX, 12, MedicalCalloutRenderer.ACCENT_CRIMSON, true);

			boolean anyBleed = MedicalClientState.anyBleeding(zones);
			String guide = anyBleed
				? "1) Стоп кровь (жгут/бинт/IFAK)  •  2) Подъём: IFAK на грудь/голову или Адреналин"
				: "Подъём: выберите IFAK или адреналин и удерживайте ПКМ";
			int maxGuideW = Math.max(120, this.width - 36);
			var guideLines = this.font.split(Component.literal(guide), maxGuideW);
			int lineW = 0;
			for (var l : guideLines) {
				lineW = Math.max(lineW, this.font.width(l));
			}
			int gw = Math.min(this.width - 24, lineW + 12);
			int gh = Math.max(14, guideLines.size() * 10 + 4);
			int gx = (this.width - gw) / 2;
			int gy = 25;
			int border = anyBleed ? MedicalCalloutRenderer.ACCENT_AMBER : MedicalCalloutRenderer.ACCENT_TACTICAL;
			int textCol = anyBleed ? 0xFFFFE4A8 : 0xFFC6F8D6;
			gfx.fill(gx, gy, gx + gw, gy + gh, 0xA60A1016);
			gfx.outline(gx, gy, gw, gh, border);
			for (int i = 0; i < guideLines.size(); i++) {
				int lw = this.font.width(guideLines.get(i));
				gfx.text(this.font, guideLines.get(i), this.width / 2 - lw / 2, gy + 3 + i * 10, textCol, false);
			}
		}

		// Compact Back button when zoomed into an isolated limb
		backBtnW = 94;
		backBtnH = 18;
		backBtnX = 14;
		backBtnY = lifeState == LifeStateKind.DOWNED ? 44 : 28;
		if (focusedZone != null) {
			boolean bh = mx >= backBtnX && mx <= backBtnX + backBtnW && my >= backBtnY && my <= backBtnY + backBtnH;
			gfx.fill(backBtnX, backBtnY, backBtnX + backBtnW, backBtnY + backBtnH, bh ? 0x9922323D : 0x660E151B);
			gfx.outline(backBtnX, backBtnY, backBtnW, backBtnH, bh ? 0xCC7CA4B8 : 0x66566A78);
			gfx.centeredText(this.font, "← Всё тело", backBtnX + backBtnW / 2, backBtnY + 5, 0xFFE3EEF2);
		}

		// Compact Close button top-right
		closeBtnW = 22;
		closeBtnH = 18;
		closeBtnX = this.width - closeBtnW - 12;
		closeBtnY = 10;
		boolean ch = mx >= closeBtnX && mx <= closeBtnX + closeBtnW && my >= closeBtnY && my <= closeBtnY + closeBtnH;
		gfx.fill(closeBtnX, closeBtnY, closeBtnX + closeBtnW, closeBtnY + closeBtnH, ch ? 0xBB541E22 : 0x6610161B);
		gfx.outline(closeBtnX, closeBtnY, closeBtnW, closeBtnH, ch ? MedicalCalloutRenderer.ACCENT_CRIMSON : 0x66566A78);
		gfx.centeredText(this.font, "×", closeBtnX + closeBtnW / 2, closeBtnY + 5, 0xFFE8EEF0);

		if (hold.active()) {
			MedicalCalloutRenderer.renderHold(gfx, this.font, hold, this.height - 34);
		} else {
			gfx.centeredText(this.font, "ЛКМ — выбрать зону  •  Удерживайте ПКМ для применения",
				this.width / 2, this.height - 16, 0xCCBDD2DD);
		}

		// Visible status / rejection banner (wrapped safely inside screen bounds, never clipped!)
		MedicalClientState medState = Sector0ClientMod.medicalClientState();
		String banner = medState.activeBanner().orElse(null);
		if (!hold.active() && banner != null && !banner.isBlank()) {
			boolean isErr = medState.isBannerError();
			int maxBannerTextW = Math.max(120, this.width - 42);
			var bannerLines = this.font.split(Component.literal(banner), maxBannerTextW);
			int maxLineW = 0;
			for (var l : bannerLines) {
				maxLineW = Math.max(maxLineW, this.font.width(l));
			}
			int bw = Math.min(this.width - 24, maxLineW + 18);
			int bh = Math.max(18, bannerLines.size() * 10 + 8);
			int bx = (this.width - bw) / 2;
			int by = this.height - 24 - bh;
			int bg = isErr ? 0xDD340F14 : 0xCC0D2218;
			int rim = isErr ? MedicalCalloutRenderer.ACCENT_CRIMSON : MedicalCalloutRenderer.ACCENT_TACTICAL;
			int fg = isErr ? 0xFFFFDCDC : 0xFFD4FCE0;
			gfx.fill(bx, by, bx + bw, by + bh, bg);
			gfx.outline(bx, by, bw, bh, rim);
			for (int i = 0; i < bannerLines.size(); i++) {
				int lw = this.font.width(bannerLines.get(i));
				gfx.text(this.font, bannerLines.get(i), this.width / 2 - lw / 2, by + 5 + i * 10, fg, false);
			}
		}

		// Hover-only tooltips (tray items OR body wounds/zones)
		tray.renderHoverTooltip(gfx, this.font, lastTrayCards, mx, my, this.width, this.height);

		if (tray.draggingItem() == null && !tray.isInside(mx, my) && !hold.active()) {
			if (hoveredWound != null) {
				WoundWireEntry w = hoveredWound.wound();
				String sev = String.format(Locale.ROOT, "Тяжесть: %d%%", Math.round(w.severity01() * 100.0f));
				String tip = switch (w.kind()) {
					case MedicalClientState.WOUND_LIGHT_BLEED -> "Лечение: пластырь / бинт / IFAK";
					case MedicalClientState.WOUND_HEAVY_BLEED -> MedicalClientState.isLimb(hoveredWound.zone())
						? "Лечение: жгут CAT (затем бинт)"
						: "Лечение: бинт / IFAK (тампонада)";
					case MedicalClientState.WOUND_FRACTURE -> "Лечение: складная шина";
					case MedicalClientState.WOUND_LODGED_SHRAPNEL -> "Лечение: набор CMS (извлечь осколок)";
					default -> "Лечение: IFAK";
				};
				MedicalCalloutRenderer.renderAnchoredBubble(
					gfx, this.font,
					Math.round(hoveredWound.centerX()), Math.round(hoveredWound.minY()),
					MedicalClientState.woundNameRu(w.kind()),
					List.of(MedicalClientState.zoneNameRu(hoveredWound.zone()) + " • " + sev, tip),
					MedicalClientState.woundColorArgb(w.kind()),
					this.width, this.height
				);
			} else if (hoveredZone != null && focusedZone == null) {
				DetailedZoneEntry ze = MedicalClientState.findZone(zones, hoveredZone.zone());
				List<String> lines = new ArrayList<>();
				if (ze != null) {
					lines.add(String.format(Locale.ROOT, "HP: %.0f / %.0f (макс. %.0f)", ze.hp(), ze.maxHpCap(), ze.baseMaxHp()));
					if (ze.hp() <= 0.01f) {
						if (lifeState == LifeStateKind.DOWNED || MedicalClientState.isVital(hoveredZone.zone())) {
							lines.add("НОКАУТ — остановите кровь и примените IFAK (или Адреналин)");
						} else {
							lines.add("ВЫБИТА — требуется CMS");
						}
						for (WoundWireEntry w : ze.wounds()) {
							lines.add("• " + MedicalClientState.woundNameRu(w.kind()));
						}
					} else if (ze.wounds().isEmpty()) {
						lines.add("Без повреждений");
					} else {
						for (WoundWireEntry w : ze.wounds()) {
							lines.add("• " + MedicalClientState.woundNameRu(w.kind()));
						}
					}
				}
				MedicalCalloutRenderer.renderAnchoredBubble(
					gfx, this.font,
					Math.round(hoveredZone.centerX()), Math.round(hoveredZone.minY()),
					MedicalClientState.zoneNameRu(hoveredZone.zone()),
					lines,
					(ze != null && (!ze.wounds().isEmpty() || ze.hp() <= 0.01f))
						? MedicalCalloutRenderer.ACCENT_CRIMSON
						: MedicalCalloutRenderer.ACCENT_TACTICAL,
					this.width, this.height
				);
			}
		}
	}

	private void stepDragPendulum(float dtSec, double mx, double my) {
		double vx = 0.0;
		double vy = 0.0;
		if (hasPrevStepMouse && dtSec > 1e-4f) {
			vx = (mx - prevStepMouseX) / dtSec;
			vy = (my - prevStepMouseY) / dtSec;
		}
		prevStepMouseX = mx;
		prevStepMouseY = my;
		hasPrevStepMouse = true;
		dragMouseX = mx;
		dragMouseY = my;

		if (tray.draggingItem() == null) {
			pendulumRollDeg = 0.0f;
			pendulumPitchDeg = 0.0f;
			pendulumRollVelDeg = 0.0f;
			pendulumPitchVelDeg = 0.0f;
			dragPullProgress01 = 0.0f;
			return;
		}
		if (!tray.isInside(mx, my)) {
			dragLeftTray = true;
		}
		if (dragPullProgress01 < 1.0f) {
			dragPullProgress01 = Math.min(1.0f, dragPullProgress01 + dtSec / PULL_OUT_DURATION_S);
		}
		float rem = dtSec;
		while (rem > 1e-5f) {
			float sub = Math.min(0.01f, rem);
			rem -= sub;
			float driveRoll = (float) Math.clamp(-vx * 3.8, -4200.0, 4200.0);
			float drivePitch = (float) Math.clamp(vy * 3.8, -4200.0, 4200.0);
			float rollAccel = -160.0f * pendulumRollDeg - 7.5f * pendulumRollVelDeg + driveRoll;
			float pitchAccel = -160.0f * pendulumPitchDeg - 7.5f * pendulumPitchVelDeg + drivePitch;
			pendulumRollVelDeg += rollAccel * sub;
			pendulumPitchVelDeg += pitchAccel * sub;
			pendulumRollDeg = Math.clamp(pendulumRollDeg + pendulumRollVelDeg * sub, -38.0f, 38.0f);
			pendulumPitchDeg = Math.clamp(pendulumPitchDeg + pendulumPitchVelDeg * sub, -38.0f, 38.0f);
		}
	}

	private DraggedMedicalPose buildDraggedPose() {
		InventoryEntry drag = tray.draggingItem();
		if (drag == null) {
			return null;
		}
		float eased = UavWorkbenchScreen.easeOutBack(dragPullProgress01);
		float scale = 0.36f + (1.0f - 0.36f) * eased;
		int blisterMask = -1;
		if (MedicalAssetRegistry.isBlisterItem(drag.itemId()) && this.minecraft != null && this.minecraft.player != null) {
			blisterMask = Sector0ClientMod.medicalClientState().resolveBlisterMask(
				drag.slot(), this.minecraft.player.getInventory().getItem(drag.slot()), System.currentTimeMillis()
			);
		}
		return new DraggedMedicalPose(
			drag.itemId(),
			(float) dragMouseX,
			(float) dragMouseY,
			scale,
			pendulumRollDeg,
			pendulumPitchDeg,
			blisterMask
		);
	}

	private void updateCursor(
		GuiGraphicsExtractor gfx,
		int mx,
		int my,
		ProjectedZoneHit hoveredZone,
		ProjectedWoundHit hoveredWound
	) {
		if (orbiting) {
			gfx.requestCursor(CursorTypes.RESIZE_ALL);
			return;
		}
		if (tray.draggingItem() != null || tray.findCardAt(mx, my, lastTrayCards) != null
			|| hoveredWound != null || hoveredZone != null) {
			gfx.requestCursor(CursorTypes.POINTING_HAND);
			return;
		}
		gfx.requestCursor(CursorTypes.ARROW);
	}

	@Override
	public boolean mouseClicked(MouseButtonEvent event, boolean isDoubleClick) {
		double mx = event.x();
		double my = event.y();

		if (event.isRightMouse()) {
			sampleHold(true, true);
			return true;
		}
		if (!event.isLeftMouse()) {
			return super.mouseClicked(event, isDoubleClick);
		}
		cancelHold();

		// Close button
		if (mx >= closeBtnX && mx <= closeBtnX + closeBtnW && my >= closeBtnY && my <= closeBtnY + closeBtnH) {
			closeScreenCleanly();
			return true;
		}
		// Back to full body button
		if (focusedZone != null && mx >= backBtnX && mx <= backBtnX + backBtnW && my >= backBtnY && my <= backBtnY + backBtnH) {
			focusedZone = null;
			return true;
		}

		// LMB on right-side icon tray: pull out 3D physics item with subtle initial wobble kick!
		if (tray.isInside(mx, my)) {
			TrayItemCard clicked = tray.handleMouseClick(mx, my, lastTrayCards);
			if (clicked != null && !clicked.disabledByEnclosedCab()) {
				dragPullProgress01 = 0.0f;
				dragStartX = mx;
				dragStartY = my;
				dragMouseX = mx;
				dragMouseY = my;
				prevStepMouseX = mx;
				prevStepMouseY = my;
				hasPrevStepMouse = true;
				dragLeftTray = false;
				// Subtle crisp initial swing kick so item pops out gently wobbling!
				pendulumRollDeg = -6.0f;
				pendulumPitchDeg = 4.0f;
				pendulumRollVelDeg = 185.0f;
				pendulumPitchVelDeg = -75.0f;
			}
			return true;
		}

		// LMB click on wound or body zone -> smoothly isolate that single limb dead-center!
		ProjectedWoundHit wHit = MedicalInspectionPipRenderer.pickWoundAt(lastWoundHits, mx, my).orElse(null);
		ProjectedZoneHit zHit = wHit != null ? null : MedicalInspectionPipRenderer.pickZoneAt(lastZoneHits, mx, my).orElse(null);
		BodyZone clickedZone = wHit != null ? wHit.zone() : (zHit != null ? zHit.zone() : null);
		if (clickedZone != null) {
			focusedZone = clickedZone;
			return true;
		}
		if (!tray.isInside(mx, my)) {
			orbiting = true;
			lastMouseX = mx;
			lastMouseY = my;
			return true;
		}
		return super.mouseClicked(event, isDoubleClick);
	}

	@Override
	public boolean mouseDragged(MouseButtonEvent event, double dragX, double dragY) {
		double mx = event.x();
		double my = event.y();
		dragMouseX = mx;
		dragMouseY = my;
		if (orbiting) {
			// Natural non-inverted 360-deg orbit matching TacticalRadioScreen
			orbitYawDeg += (float) ((mx - lastMouseX) * 0.55);
			orbitPitchDeg = Math.clamp(orbitPitchDeg + (float) ((my - lastMouseY) * 0.35), -45.0f, 45.0f);
			lastMouseX = mx;
			lastMouseY = my;
			return true;
		}
		if (tray.draggingItem() != null) {
			return true;
		}
		return super.mouseDragged(event, dragX, dragY);
	}

	@Override
	public boolean mouseReleased(MouseButtonEvent event) {
		if (event.isRightMouse()) {
			cancelHold();
			return true;
		}
		if (orbiting) {
			orbiting = false;
			return true;
		}
		InventoryEntry dropped = tray.draggingItem();
		tray.clearDrag();
		if (dropped != null) {
			double mx = event.x();
			double my = event.y();
			boolean insideTray = tray.isInside(mx, my);
			double movedPx = Math.hypot(mx - dragStartX, my - dragStartY);
			if (insideTray && (dragLeftTray || movedPx >= 6.0)) return true;
			if (dropped.slot() > 8 || minecraft.player == null) {
				Sector0ClientMod.medicalClientState().showBanner("Сначала перенесите средство на панель быстрого доступа",
					System.currentTimeMillis(), 2400L, true);
				return true;
			}
			minecraft.player.getInventory().setSelectedSlot(dropped.slot());
			if (insideTray) return true;
			ProjectedWoundHit wHit = MedicalInspectionPipRenderer.pickWoundAt(lastWoundHits, mx, my).orElse(null);
			ProjectedZoneHit zHit = wHit != null ? null : MedicalInspectionPipRenderer.pickZoneAt(lastZoneHits, mx, my).orElse(null);
			BodyZone dropZone = wHit != null ? wHit.zone() : (zHit != null ? zHit.zone() : focusedZone);
			if (dropZone != null) {
				focusedZone = dropZone;
				return true;
			}
		}
		return super.mouseReleased(event);
	}

	@Override
	public boolean mouseScrolled(double mouseX, double mouseY, double scrollX, double scrollY) {
		if (tray.handleScroll(mouseX, mouseY, scrollY, lastTrayCards.size())) {
			return true;
		}
		return super.mouseScrolled(mouseX, mouseY, scrollX, scrollY);
	}

	@Override
	public boolean keyPressed(KeyEvent event) {
		if (Sector0Keybinds.medicalInspectKey() != null && Sector0Keybinds.medicalInspectKey().matches(event)) {
			closeScreenCleanly();
			return true;
		}
		if (event.isEscape()) {
			cancelHold();
			if (focusedZone != null) {
				focusedZone = null;
				return true;
			}
			closeScreenCleanly();
			return true;
		}
		return super.keyPressed(event);
	}

	@Override
	public void removed() {
		cancelHold();
		if (targetKind == MedicalClientState.TARGET_SELF) hold.setSelfZone(focusedZone);
		super.removed();
	}

	private void closeScreenCleanly() {
		if (this.minecraft != null) {
			this.minecraft.gui.setScreen(null);
		}
	}

	public static String validateDropCompatibilityRu(
		String itemId,
		BodyZone zone,
		List<DetailedZoneEntry> zones,
		LifeStateKind lifeState
	) {
		if (itemId == null || zone == null) {
			return "Выберите часть тела для применения средства";
		}
		if (lifeState == LifeStateKind.DEAD) {
			return "Цель погибла — помощь невозможна";
		}
		if (MedicalAssetRegistry.isSyringeItem(itemId)) {
			return null;
		}
		if (MedicalAssetRegistry.isBlisterItem(itemId)) {
			return lifeState == LifeStateKind.DOWNED ? "Таблетки нельзя принять в нокауте" : null;
		}
		DetailedZoneEntry ze = MedicalClientState.findZone(zones, zone);
		boolean hasLight = ze != null && ze.wounds().stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_LIGHT_BLEED);
		boolean hasHeavy = ze != null && ze.wounds().stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_HEAVY_BLEED);
		boolean hasFracture = ze != null && ze.wounds().stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_FRACTURE);
		boolean hasShrapnel = ze != null && ze.wounds().stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_LODGED_SHRAPNEL);
		boolean hasBurn = ze != null && ze.wounds().stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_BURN);
		boolean blacked = ze != null && ze.hp() <= 0.01f;
		boolean damaged = ze != null && ze.hp() < ze.maxHpCap() - 0.5f;
		boolean isLimb = MedicalClientState.isLimb(zone);
		boolean isVital = MedicalClientState.isVital(zone);
		boolean downed = lifeState == LifeStateKind.DOWNED;
		boolean anyBodyBleed = MedicalClientState.anyBleeding(zones);

		return switch (itemId) {
			case MedicalAssetRegistry.ID_CMS_KIT -> {
				if (isVital) {
					yield "CMS: конечности/живот и осколки • Подъём: IFAK или Адреналин";
				}
				if (!hasShrapnel && !blacked) {
					yield "CMS применяется только при выбитой зоне (0 HP) или застрявшем осколке";
				}
				yield null;
			}
			case MedicalAssetRegistry.ID_IFAK_MEDKIT -> {
				if (downed) {
					if (!isLimb && hasHeavy) {
						yield null;
					}
					if (anyBodyBleed) {
						yield "Сначала остановите все кровотечения (жгут/бинт), затем IFAK на грудь/голову";
					}
					if (!isVital) {
						yield "Для подъёма примените IFAK на грудную клетку или голову";
					}
					yield null;
				}
				if (!isLimb && hasHeavy) {
					yield null;
				}
				if (blacked) {
					yield "Зона выбита (0 HP) — сначала восстановите её набором CMS";
				}
				if (!hasLight && !hasHeavy && !hasBurn && !damaged) {
					yield "Эта зона не нуждается в лечении IFAK";
				}
				yield null;
			}
			case MedicalAssetRegistry.ID_FIELD_PLASTER -> hasLight
				? null
				: "Пластырь останавливает только лёгкое кровотечение";
			case MedicalAssetRegistry.ID_ASEPTIC_BANDAGE -> {
				if (hasLight || (hasHeavy && !isLimb)) {
					yield null;
				}
				yield (hasHeavy && isLimb)
					? "Сильное кровотечение конечности — сначала наложите жгут CAT"
					: "На этой зоне нет кровотечения для бинта";
			}
			case MedicalAssetRegistry.ID_TOURNIQUET_CAT -> {
				if (!isLimb) {
					yield "Жгут CAT накладывается только на руки или ноги";
				}
				yield hasHeavy ? null : "Жгут CAT нужен только при тяжёлом кровотечении конечности";
			}
			case MedicalAssetRegistry.ID_ALU_SPLINT -> (isLimb && hasFracture)
				? null
				: "Шина ALU применяется только при переломе конечности";
			default -> "Неподходящее средство для этой травмы";
		};
	}

	private List<DetailedZoneEntry> currentZones() {
		if (targetKind == MedicalClientState.TARGET_SELF) {
			return Sector0ClientMod.worldState().localDetailedMedical()
				.map(MedicalDetailedState::zones)
				.orElse(List.of());
		}
		MedicalInspectSnapshot snap = Sector0ClientMod.worldState().latestInspectSnapshot().orElse(null);
		if (snap != null && snap.targetKind() == targetKind && snap.targetId() == targetId) {
			return snap.zones();
		}
		return List.of();
	}

	private LifeStateKind currentLifeState() {
		if (targetKind == MedicalClientState.TARGET_SELF) {
			return Sector0ClientMod.worldState().localDetailedMedical()
				.map(MedicalDetailedState::lifeState)
				.orElse(LifeStateKind.ALIVE);
		}
		MedicalInspectSnapshot snap = Sector0ClientMod.worldState().latestInspectSnapshot().orElse(null);
		if (snap != null && snap.targetKind() == targetKind && snap.targetId() == targetId) {
			return snap.lifeState();
		}
		return LifeStateKind.ALIVE;
	}

	private float currentBleedoutS(long nowNs) {
		if (targetKind == MedicalClientState.TARGET_SELF) {
			return Sector0ClientMod.worldState().extrapolatedLocalDetailedBleedoutS(nowNs);
		}
		return Sector0ClientMod.worldState().extrapolatedInspectBleedoutS(targetKind, targetId, nowNs);
	}

	private int currentLimpMode() {
		if (targetKind == MedicalClientState.TARGET_SELF) {
			return Sector0ClientMod.worldState().localDetailedMedical()
				.map(MedicalDetailedState::limpMode)
				.orElse(0);
		}
		return 0;
	}

	private ResolvedSkin resolveTargetSkin() {
		if (targetKind == MedicalClientState.TARGET_RAGDOLL_NPC) {
			return MedicalInspectionPipRenderer.resolveSkinForTarget(targetKind, null);
		}
		Minecraft mc = this.minecraft;
		if (mc == null) {
			return MedicalInspectionPipRenderer.defaultPlayerSkin();
		}
		PlayerSkin skin = null;
		if (targetKind == MedicalClientState.TARGET_SELF) {
			if (mc.player != null) {
				skin = mc.player.getSkin();
			}
		} else if (targetKind == MedicalClientState.TARGET_ALLY_PLAYER) {
			Entity ent = mc.level != null ? mc.level.getEntity(targetId) : null;
			if (ent instanceof AbstractClientPlayer acp) {
				skin = acp.getSkin();
			} else if (mc.getConnection() != null) {
				if (ent != null) {
					PlayerInfo info = mc.getConnection().getPlayerInfo(ent.getUUID());
					if (info != null) {
						skin = info.getSkin();
					}
				}
				if (skin == null && targetTitle != null && !targetTitle.isBlank()) {
					for (PlayerInfo info : mc.getConnection().getOnlinePlayers()) {
						if (info != null && info.getProfile() != null
							&& targetTitle.equalsIgnoreCase(info.getProfile().name())) {
							skin = info.getSkin();
							break;
						}
					}
				}
			}
		}
		return MedicalInspectionPipRenderer.resolveSkinForTarget(targetKind, skin);
	}

	private static boolean isSeatedVehicleMoving() {
		var ws = Sector0ClientMod.worldState();
		var seat = ws.localSeat().orElse(null);
		if (seat == null) {
			return false;
		}
		var veh = ws.vehicle(seat.vehicleId()).orElse(null);
		if (veh == null) {
			return false;
		}
		float[] v = veh.currState().vel();
		return Math.hypot(v[0], v[2]) >= 0.5;
	}
}

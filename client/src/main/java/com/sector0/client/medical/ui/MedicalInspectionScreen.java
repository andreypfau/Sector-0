package com.sector0.client.medical.ui;

import com.mojang.blaze3d.platform.cursor.CursorTypes;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.hud.Sector0HudRenderer;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.medical.MedicalHintProfile;
import com.sector0.client.medical.ui.DragDropTrayWidget.InventoryEntry;
import com.sector0.client.medical.ui.DragDropTrayWidget.TrayItemCard;
import com.sector0.client.medical.ui.LimbMinigameController.MinigameMode;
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
import com.sector0.client.protocol.Sector0Messages.MedicalSessionAck;
import com.sector0.client.protocol.Sector0Messages.MedicalSessionRequest;
import com.sector0.client.protocol.Sector0Messages.WoundWireEntry;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit;
import com.sector0.client.uav.UavWorkbenchScreen;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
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

/**
 * Interactive armor-less 3D medical inspection &amp; wound-treatment screen:
 * single-layer dark radio-style backdrop, larger centered front-facing opaque character,
 * smooth isolated single-limb zoom, narrow translucent icon-only right-side tray ({@code Травмы} / {@code Препараты}),
 * LMB drag-out into 3D physics-swinging item on cursor (drop back over tray to cancel),
 * and live wound-anchored 3D wrapping minigames.
 */
public final class MedicalInspectionScreen extends Screen {
	private static final float BG_DIM_MAX_ALPHA = 0.56f;
	private static final float OPEN_DURATION_S = 0.24f;
	private static final float PULL_OUT_DURATION_S = 0.22f;

	private final int targetKind;
	private final int targetId;
	private final String targetTitle;
	private final DragDropTrayWidget tray = new DragDropTrayWidget();
	private final LimbMinigameController minigame = new LimbMinigameController(Sector0Network::send);

	private BodyZone focusedZone;
	private BodyZone animatingZone;
	private float zoomProgress01;
	private float openProgress01;
	private float orbitYawDeg = 0.0f;
	private float orbitPitchDeg = 4.0f;
	private float animTimeS;
	private boolean rmbOrbiting;
	private double lastMouseX;
	private double lastMouseY;
	private long lastFrameNs;
	private long lastDragNs;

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
	private PendingStart pendingStart;
	private int pendingStartTicks;
	private boolean pointerHeldDuringPending;
	private boolean hasLatchedRingAnchor;
	private float latchedRingX;
	private float latchedRingY;
	private List<ProjectedZoneHit> lastZoneHits = List.of();
	private List<ProjectedWoundHit> lastWoundHits = List.of();
	private List<TrayItemCard> lastTrayCards = List.of();
	private int closeBtnX, closeBtnY, closeBtnW, closeBtnH;
	private int backBtnX, backBtnY, backBtnW, backBtnH;
	private String lastCompletedTraumaItemId;

	private record PendingStart(InventoryEntry entry, BodyZone zone, int woundId, MinigameMode mode) {
	}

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

	public boolean isComplexMinigameActive() {
		return minigame.isComplexActive();
	}

	public void cancelComplexProcedureFromMovement() {
		minigame.cancelIfMovementInterrupt(true, false);
	}

	@Override
	protected void init() {
		if (!inspectPacketSent) {
			inspectPacketSent = true;
			Sector0ClientMod.medicalClientState().clearActiveSession();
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

		MedicalClientState medState = Sector0ClientMod.medicalClientState();
		MedicalSessionAck ack = medState.activeSessionAck().orElse(null);
		int completedId = medState.consumeCompletedSessionId();
		boolean rejected = medState.consumeSessionRejected();
		if (completedId > 0 && minigame.isActive() && minigame.sessionId() == completedId) {
			String completedHint = minigame.currentHintKey();
			if (!completedHint.isEmpty()) {
				Sector0ClientMod.medicalHintProfile().recordProcedureCompleted(completedHint);
			}
			String completedItem = minigame.itemId();
			if (completedItem != null && !completedItem.isEmpty()) {
				lastCompletedTraumaItemId = completedItem;
			}
			minigame.syncServerProgress(minigame.requiredSteps(), minigame.requiredSteps());
			hasLatchedRingAnchor = false;
		}
		if (pendingStart != null) {
			pendingStartTicks++;
			if (rejected) {
				pendingStart = null;
				pendingStartTicks = 0;
				pointerHeldDuringPending = false;
			} else if (ack != null && ack.sessionId() > 0) {
				minigame.startSession(
					ack.sessionId(),
					pendingStart.mode(),
					targetKind,
					targetId,
					pendingStart.zone(),
					pendingStart.woundId(),
					pendingStart.entry().slot(),
					pendingStart.entry().itemId(),
					ack.requiredSteps()
				);
				if (pointerHeldDuringPending) {
					minigame.setPointerHeld(true);
				}
				hasLatchedRingAnchor = false;
				pendingStart = null;
				pendingStartTicks = 0;
			} else if (pendingStartTicks >= 40) {
				// Prevent permanent lock if server ACK is lost.
				pendingStart = null;
				pendingStartTicks = 0;
				pointerHeldDuringPending = false;
			}
		} else if (minigame.isActive() && ack == null) {
			if (rejected) {
				minigame.abortFromServer();
			} else {
				minigame.syncServerProgress(minigame.requiredSteps(), minigame.requiredSteps());
			}
			hasLatchedRingAnchor = false;
		} else if (minigame.isActive() && ack != null && ack.sessionId() == minigame.sessionId()) {
			minigame.syncServerProgress(ack.completedSteps(), ack.requiredSteps());
		}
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
		if (focusedZone != null) {
			animatingZone = focusedZone;
			zoomProgress01 = Math.min(1.0f, zoomProgress01 + dtSec * 3.4f);
		} else {
			zoomProgress01 = Math.max(0.0f, zoomProgress01 - dtSec * 3.8f);
			if (zoomProgress01 <= 0.001f) {
				animatingZone = null;
			}
		}
		minigame.tick(dtSec);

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

		// Anchor active minigame smoothly: track wound while present, then hold latched pos if step 1 clears a wound!
		ProjectedWoundHit activeWoundHit = resolveActiveWoundHit();
		float ringAnchorX = this.width * 0.5f;
		float ringAnchorY = this.height * 0.5f;
		if (minigame.isActive()) {
			double limbR = 46.0;
			ProjectedZoneHit activeZoneHit = null;
			for (ProjectedZoneHit zh : lastZoneHits) {
				if (zh.zone() == minigame.zone()) {
					activeZoneHit = zh;
					limbR = Math.max(28.0, (zh.maxX() - zh.minX()) * 0.55);
					break;
				}
			}
			if (activeWoundHit != null) {
				latchedRingX = activeWoundHit.centerX();
				latchedRingY = activeWoundHit.centerY();
				hasLatchedRingAnchor = true;
			} else if (!hasLatchedRingAnchor) {
				latchedRingX = activeZoneHit != null ? activeZoneHit.centerX() : this.width * 0.5f;
				latchedRingY = activeZoneHit != null ? activeZoneHit.centerY() : this.height * 0.5f;
				if (zoomProgress01 >= 0.95f || focusedZone == null) {
					hasLatchedRingAnchor = true;
				}
			}
			ringAnchorX = latchedRingX;
			ringAnchorY = latchedRingY;
			minigame.setWoundAnchor(ringAnchorX, ringAnchorY, limbR);
		} else {
			hasLatchedRingAnchor = false;
			minigame.clearWoundAnchor();
		}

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
			hoveredZone != null && !minigame.isActive() ? hoveredZone.zone() : null,
			hoveredWound != null && !minigame.isActive() ? hoveredWound.wound().woundId() : 0,
			minigame.isActive() ? minigame.itemId() : null,
			minigame.isActive() ? minigame.totalProgress01() : 0.0f,
			minigame.isActive() ? minigame.woundId() : 0,
			minigame.visualWrapAngleRad(),
			draggedPose,
			null,
			Map.of(),
			animTimeS,
			0, 0, this.width, this.height,
			pipScale,
			null
		));

		// Stratum 2: Minimalist foreground HUD, wound wrap ring, hover-only tooltips
		gfx.nextStratum();
		renderForegroundHud(gfx, zones, lifeState, bleedoutS, mx, my, hoveredZone, hoveredWound, ringAnchorX, ringAnchorY);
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
		ProjectedWoundHit hoveredWound,
		float ringAnchorX,
		float ringAnchorY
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
				: "Подъём: перетащите IFAK на грудь/голову или вколите Адреналин";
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

		// Subtle wound-anchored circular guide ring + compact progress bar during active treatment
		if (minigame.isActive()) {
			int wx = Math.round(ringAnchorX);
			int wy = Math.round(ringAnchorY);
			float guideR = minigame.mode() == MinigameMode.PLASTER ? 24.0f : 44.0f;
			List<int[]> ringPts = Sector0HudRenderer.sampleArcPixels(wx, wy, guideR, 0.0f, 360.0f);
			for (int[] pt : ringPts) {
				gfx.fill(pt[0], pt[1], pt[0] + 1, pt[1] + 1, 0x66B8D4E0);
			}
			float prog = minigame.totalProgress01();
			if (prog > 0.01f) {
				List<int[]> progPts = Sector0HudRenderer.sampleArcPixels(wx, wy, guideR, -90.0f, -90.0f + 360.0f * prog);
				for (int[] pt : progPts) {
					gfx.fill(pt[0] - 1, pt[1] - 1, pt[0] + 1, pt[1] + 1, MedicalCalloutRenderer.ACCENT_TACTICAL);
				}
			}

			int barW = 220;
			int barH = 22;
			int bx = this.width / 2 - barW / 2;
			int by = this.height - 34;
			int accent = minigame.slipWarningText() != null
				? MedicalCalloutRenderer.ACCENT_CRIMSON
				: MedicalCalloutRenderer.ACCENT_TACTICAL;
			gfx.fill(bx, by, bx + barW, by + barH, 0xAA0A1015);
			gfx.outline(bx, by, barW, barH, accent);
			int fillW = Math.round((barW - 4) * prog);
			if (fillW > 0) {
				gfx.fill(bx + 2, by + barH - 4, bx + 2 + fillW, by + barH - 2, accent);
			}
			gfx.centeredText(this.font, minigame.instructionRu(), bx + barW / 2, by + 5, 0xFFECF7F0);
		} else {
			String subtleHint = focusedZone == null
				? "ПКМ — вращение  •  ЛКМ — выбрать часть тела или перетащить предмет"
				: "ПКМ — вращение  •  Перетащите предмет из панели справа на рану";
			gfx.centeredText(this.font, subtleHint, this.width / 2, this.height - 16, 0x889EB2BE);
		}

		// Visible status / rejection banner (wrapped safely inside screen bounds, never clipped!)
		MedicalClientState medState = Sector0ClientMod.medicalClientState();
		String banner = medState.activeBanner().orElse(null);
		if (banner != null && !banner.isBlank()) {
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
			int by = minigame.isActive() ? (this.height - 40 - bh) : (this.height - 24 - bh);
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

		if (tray.draggingItem() == null && !tray.isInside(mx, my) && !minigame.isActive()) {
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
		if (rmbOrbiting) {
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

	private ProjectedWoundHit resolveActiveWoundHit() {
		if (!minigame.isActive() || lastWoundHits.isEmpty()) {
			return null;
		}
		for (ProjectedWoundHit h : lastWoundHits) {
			if (h.zone() == minigame.zone() && (minigame.woundId() <= 0 || h.wound().woundId() == minigame.woundId())) {
				return h;
			}
		}
		for (ProjectedWoundHit h : lastWoundHits) {
			if (h.zone() == minigame.zone()) {
				return h;
			}
		}
		return null;
	}

	@Override
	public boolean mouseClicked(MouseButtonEvent event, boolean isDoubleClick) {
		double mx = event.x();
		double my = event.y();

		if (event.isRightMouse()) {
			if (focusedZone != null && isDoubleClick) {
				if (minigame.isActive()) {
					minigame.cancelSession();
				}
				focusedZone = null;
				return true;
			}
			rmbOrbiting = true;
			lastMouseX = mx;
			lastMouseY = my;
			return true;
		}
		if (!event.isLeftMouse()) {
			return super.mouseClicked(event, isDoubleClick);
		}

		// Close button
		if (mx >= closeBtnX && mx <= closeBtnX + closeBtnW && my >= closeBtnY && my <= closeBtnY + closeBtnH) {
			closeScreenCleanly();
			return true;
		}
		// Back to full body button
		if (focusedZone != null && mx >= backBtnX && mx <= backBtnX + backBtnW && my >= backBtnY && my <= backBtnY + backBtnH) {
			if (minigame.isActive()) {
				minigame.cancelSession();
			}
			pendingStart = null;
			pendingStartTicks = 0;
			pointerHeldDuringPending = false;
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

		// Active minigame gesture click/hold (or pending start RTT: latch hold instead of duplicating REQ_START_PROCEDURE!)
		if (minigame.isActive()) {
			minigame.setPointerHeld(true);
			minigame.onPointerClick(mx, my);
			lastMouseX = mx;
			lastMouseY = my;
			lastDragNs = System.nanoTime();
			return true;
		}
		if (pendingStart != null) {
			pointerHeldDuringPending = true;
			lastMouseX = mx;
			lastMouseY = my;
			return true;
		}

		// LMB click on wound or body zone -> smoothly isolate that single limb dead-center!
		ProjectedWoundHit wHit = MedicalInspectionPipRenderer.pickWoundAt(lastWoundHits, mx, my).orElse(null);
		ProjectedZoneHit zHit = wHit != null ? null : MedicalInspectionPipRenderer.pickZoneAt(lastZoneHits, mx, my).orElse(null);
		BodyZone clickedZone = wHit != null ? wHit.zone() : (zHit != null ? zHit.zone() : null);
		if (clickedZone != null) {
			if (focusedZone == null) {
				focusedZone = clickedZone;
				if (tray.armedItem() != null && wHit != null) {
					tryStartLimbProcedure(tray.armedItem(), clickedZone, wHit.wound().woundId());
				}
			} else if (tray.armedItem() != null) {
				int woundId = wHit != null ? wHit.wound().woundId() : firstWoundIdForZone(clickedZone);
				tryStartLimbProcedure(tray.armedItem(), clickedZone, woundId);
			} else {
				focusedZone = clickedZone;
			}
			return true;
		}
		if (!tray.isInside(mx, my)) {
			rmbOrbiting = true;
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
		if (rmbOrbiting) {
			// Natural non-inverted 360-deg orbit matching TacticalRadioScreen
			orbitYawDeg += (float) ((mx - lastMouseX) * 0.55);
			orbitPitchDeg = Math.clamp(orbitPitchDeg + (float) ((my - lastMouseY) * 0.35), -45.0f, 45.0f);
			hasLatchedRingAnchor = false;
			lastMouseX = mx;
			lastMouseY = my;
			return true;
		}
		if (tray.draggingItem() != null) {
			return true;
		}
		if (minigame.isActive()) {
			long nowNs = System.nanoTime();
			float dt = lastDragNs == 0L ? 0.016f : Math.clamp((nowNs - lastDragNs) * 1e-9f, 0.002f, 0.1f);
			minigame.onPointerDrag(lastMouseX, lastMouseY, mx, my, dt);
			lastMouseX = mx;
			lastMouseY = my;
			lastDragNs = nowNs;
			return true;
		}
		return super.mouseDragged(event, dragX, dragY);
	}

	@Override
	public boolean mouseReleased(MouseButtonEvent event) {
		if (event.isRightMouse()) {
			rmbOrbiting = false;
			return true;
		}
		if (rmbOrbiting) {
			rmbOrbiting = false;
			return true;
		}
		minigame.setPointerHeld(false);
		pointerHeldDuringPending = false;
		InventoryEntry dropped = tray.draggingItem();
		tray.clearDrag();
		if (dropped != null) {
			double mx = event.x();
			double my = event.y();
			boolean insideTray = tray.isInside(mx, my);
			double movedPx = Math.hypot(mx - dragStartX, my - dragStartY);
			if (insideTray) {
				// Releasing back over the right tray cleanly returns/cancels any pulled-out item!
				if (dragLeftTray || movedPx >= 6.0) {
					tray.setArmedItem(null);
					return true;
				}
				// Stationary click directly on blister or syringe inside tray opens its dosage UI.
				if (MedicalAssetRegistry.isBlisterItem(dropped.itemId())
					|| MedicalAssetRegistry.isSyringeItem(dropped.itemId())) {
					handleTrayCardActivation(dropped);
					return true;
				}
				return true;
			}
			// Dropped outside tray: apply to hovered wound/zone (or currently isolated zone)!
			if (MedicalAssetRegistry.isBlisterItem(dropped.itemId())) {
				handleTrayCardActivation(dropped);
				return true;
			}
			ProjectedWoundHit wHit = MedicalInspectionPipRenderer.pickWoundAt(lastWoundHits, mx, my).orElse(null);
			ProjectedZoneHit zHit = wHit != null ? null : MedicalInspectionPipRenderer.pickZoneAt(lastZoneHits, mx, my).orElse(null);
			BodyZone dropZone = wHit != null ? wHit.zone() : (zHit != null ? zHit.zone() : focusedZone);
			if (dropZone != null) {
				focusedZone = dropZone;
				int woundId = wHit != null ? wHit.wound().woundId() : firstWoundIdForZone(dropZone);
				tryStartLimbProcedure(dropped, dropZone, woundId);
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
		if (event.isEscape()) {
			if (focusedZone != null) {
				if (minigame.isActive()) {
					minigame.cancelSession();
				}
				pendingStart = null;
				pendingStartTicks = 0;
				pointerHeldDuringPending = false;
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
		if (minigame.isActive()) {
			minigame.cancelSession();
		}
		Sector0Network.send(new MedicalSessionRequest(
			MedicalClientState.REQ_CLOSE_INSPECT, targetKind, targetId, BodyZone.THORAX, 0, 0, ""
		));
		if (lastCompletedTraumaItemId != null && !lastCompletedTraumaItemId.isEmpty()
			&& targetKind == MedicalClientState.TARGET_SELF) {
			Sector0ClientMod.medicalUseAnimController().triggerBandage(lastCompletedTraumaItemId);
			lastCompletedTraumaItemId = null;
		}
		super.removed();
	}

	private void closeScreenCleanly() {
		if (this.minecraft != null) {
			this.minecraft.gui.setScreen(null);
		}
	}

	private void handleTrayCardActivation(InventoryEntry entry) {
		String id = entry.itemId();
		if (MedicalAssetRegistry.isBlisterItem(id)) {
			if (targetKind != MedicalClientState.TARGET_SELF) {
				Sector0ClientMod.medicalClientState().showBanner(
					"Таблетки можно принимать только самому себе", System.currentTimeMillis(), 2800L, true
				);
				return;
			}
			if (currentLifeState() == LifeStateKind.DOWNED) {
				Sector0ClientMod.medicalClientState().showBanner(
					"Таблетки нельзя принять в нокауте", System.currentTimeMillis(), 2800L, true
				);
				return;
			}
			int mask = 0b0011_1111;
			if (this.minecraft != null && this.minecraft.player != null) {
				mask = Sector0ClientMod.medicalClientState().resolveBlisterMask(
					entry.slot(), this.minecraft.player.getInventory().getItem(entry.slot()), System.currentTimeMillis()
				);
			}
			tray.clearDrag();
			if (this.minecraft != null) {
				this.minecraft.gui.setScreen(new BlisterPackScreen(entry.slot(), id, mask, this));
			}
			return;
		}
		if (MedicalAssetRegistry.isSyringeItem(id)) {
			BodyZone injectZone = focusedZone != null ? focusedZone : BodyZone.LEFT_ARM;
			tray.clearDrag();
			if (this.minecraft != null) {
				this.minecraft.gui.setScreen(new SyringeDoseScreen(
					targetKind, targetId, injectZone, entry.slot(), id, entry.charges(), this
				));
			}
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

	private void tryStartLimbProcedure(InventoryEntry entry, BodyZone zone, int woundId) {
		if (entry == null || zone == null || pendingStart != null || minigame.isActive()) {
			return;
		}
		if (MedicalAssetRegistry.isSyringeItem(entry.itemId())) {
			if (this.minecraft != null) {
				this.minecraft.gui.setScreen(new SyringeDoseScreen(
					targetKind, targetId, zone, entry.slot(), entry.itemId(), entry.charges(), this
				));
			}
			return;
		}
		if (MedicalAssetRegistry.isBlisterItem(entry.itemId())) {
			handleTrayCardActivation(entry);
			return;
		}
		List<DetailedZoneEntry> zones = currentZones();
		LifeStateKind lifeState = currentLifeState();
		String rejectReason = validateDropCompatibilityRu(entry.itemId(), zone, zones, lifeState);
		if (rejectReason != null) {
			Sector0ClientMod.medicalClientState().showBanner(rejectReason, System.currentTimeMillis(), 3400L, true);
			return;
		}
		DetailedZoneEntry ze = MedicalClientState.findZone(zones, zone);
		boolean hasLight = ze != null && ze.wounds().stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_LIGHT_BLEED);
		boolean hasHeavy = ze != null && ze.wounds().stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_HEAVY_BLEED);
		boolean hasShrapnel = ze != null && ze.wounds().stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_LODGED_SHRAPNEL);
		boolean blacked = ze != null && ze.hp() <= 0.01f;
		boolean downed = lifeState == LifeStateKind.DOWNED;
		MinigameMode mode = LimbMinigameController.inferMode(
			entry.itemId(), zone, hasLight, hasHeavy, hasShrapnel, blacked, downed
		);
		this.pendingStart = new PendingStart(entry, zone, woundId, mode);
		this.pendingStartTicks = 0;
		this.hasLatchedRingAnchor = false;
		Sector0ClientMod.medicalClientState().clearActiveSession();
		Sector0Network.send(new MedicalSessionRequest(
			MedicalClientState.REQ_START_PROCEDURE,
			targetKind,
			targetId,
			zone,
			woundId,
			entry.slot(),
			entry.itemId()
		));
	}

	private int firstWoundIdForZone(BodyZone zone) {
		DetailedZoneEntry ze = MedicalClientState.findZone(currentZones(), zone);
		if (ze == null || ze.wounds().isEmpty()) {
			return 0;
		}
		return ze.wounds().getFirst().woundId();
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

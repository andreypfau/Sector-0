package com.sector0.client.medical.ui;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.medical.MedicalHintProfile;
import com.sector0.client.medical.ui.DragDropTrayWidget.InventoryEntry;
import com.sector0.client.medical.ui.DragDropTrayWidget.TrayItemCard;
import com.sector0.client.medical.ui.DragDropTrayWidget.TrayTab;
import com.sector0.client.medical.ui.LimbMinigameController.MinigameMode;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.BodyViewPose;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.MedicalPipState;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.ProjectedWoundHit;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.ProjectedZoneHit;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.DetailedZoneEntry;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.protocol.Sector0Messages.MedicalInspectQuery;
import com.sector0.client.protocol.Sector0Messages.MedicalInspectSnapshot;
import com.sector0.client.protocol.Sector0Messages.MedicalSessionAck;
import com.sector0.client.protocol.Sector0Messages.MedicalSessionRequest;
import com.sector0.client.protocol.Sector0Messages.ProvisionConsumeAction;
import com.sector0.client.protocol.Sector0Messages.WoundWireEntry;
import com.sector0.client.vfx.ConcussionController;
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
import net.minecraft.client.player.AbstractClientPlayer;
import net.minecraft.client.resources.DefaultPlayerSkin;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.player.PlayerModelType;
import net.minecraft.world.entity.player.PlayerSkin;

/**
 * Primary Tarkov-style 3D armor-less medical inspection &amp; tactile treatment screen.
 * Supports self inspection ({@code ~} or RMB holding a med item) and ally/NPC inspection
 * ({@code [F]} within {@code <= 2.5 m}), smooth limb focus zoom, 3-tab drag-and-drop side tray,
 * MLRS-style anchored diagnosis callouts, and all limb/torso minigames.
 */
public final class MedicalInspectionScreen extends Screen {
	private final int targetKind;
	private final int targetId;
	private final String targetTitle;
	private final DragDropTrayWidget tray = new DragDropTrayWidget();
	private final LimbMinigameController minigame = new LimbMinigameController(Sector0Network::send);

	private BodyZone focusedZone;
	private float zoomProgress01;
	private float orbitYawDeg = -10.0f;
	private float orbitPitchDeg = 4.0f;
	private boolean rmbOrbiting;
	private double lastMouseX;
	private double lastMouseY;
	private long lastDragNs;
	private float animTimeS;
	private int inspectPollTicks;

	private PendingStart pendingStart;
	private int bodyX0, bodyY0, bodyW, bodyH;
	private int backBtnX, backBtnY, backBtnW, backBtnH;
	private int closeBtnX, closeBtnY, closeBtnW, closeBtnH;
	private List<ProjectedZoneHit> lastZoneHits = List.of();
	private List<ProjectedWoundHit> lastWoundHits = List.of();
	private List<TrayItemCard> lastTrayCards = List.of();

	private record PendingStart(
		InventoryEntry entry,
		BodyZone zone,
		int woundId,
		MinigameMode mode
	) {
	}

	public MedicalInspectionScreen(int targetKind, int targetId, String targetTitle, InventoryEntry preArmed) {
		super(Component.literal("Медицинский осмотр"));
		this.targetKind = targetKind;
		this.targetId = targetId;
		this.targetTitle = targetTitle == null || targetTitle.isBlank() ? "Состояние бойца" : targetTitle;
		if (preArmed != null) {
			this.tray.setActiveTab(DragDropTrayWidget.tabForItem(preArmed.itemId()));
			this.tray.setArmedItem(preArmed);
		}
	}

	public boolean isComplexMinigameActive() {
		return minigame.isComplexActive();
	}

	public void cancelComplexProcedureFromMovement() {
		if (minigame.cancelIfMovementInterrupt(true, false)) {
			pendingStart = null;
			if (this.minecraft != null) {
				this.minecraft.gui.setScreen(null);
			}
		}
	}

	@Override
	public boolean isPauseScreen() {
		return false;
	}

	@Override
	protected void init() {
		Sector0ClientMod.medicalClientState().setPendingInspectTarget(targetKind, targetId);
		Sector0Network.send(new MedicalSessionRequest(
			MedicalClientState.REQ_OPEN_INSPECT, targetKind, targetId, BodyZone.THORAX, 0, 0, ""
		));
		if (targetKind != MedicalClientState.TARGET_SELF) {
			Sector0Network.send(new MedicalInspectQuery(targetKind, targetId));
		}
	}

	@Override
	public void tick() {
		super.tick();
		animTimeS += 0.05f;
		float targetZoom = focusedZone != null ? 1.0f : 0.0f;
		zoomProgress01 += (targetZoom - zoomProgress01) * 0.28f;
		if (Math.abs(zoomProgress01 - targetZoom) < 0.01f) {
			zoomProgress01 = targetZoom;
		}
		minigame.tick(0.05f);

		// Poll ally/NPC snapshot every 0.5 s while inspecting them so live wounds/bleedout stay fresh.
		if (targetKind != MedicalClientState.TARGET_SELF && (++inspectPollTicks % 10 == 0)) {
			Sector0Network.send(new MedicalInspectQuery(targetKind, targetId));
		}

		// Reconcile server MedicalSessionAck
		MedicalClientState medState = Sector0ClientMod.medicalClientState();
		int completedSid = medState.consumeCompletedSessionId();
		if (completedSid > 0 && completedSid == minigame.sessionId()) {
			Sector0ClientMod.medicalHintProfile().recordProcedureCompleted(minigame.currentHintKey());
			minigame.syncServerProgress(minigame.requiredSteps(), minigame.requiredSteps());
		}
		MedicalSessionAck ack = medState.activeSessionAck().orElse(null);
		if (pendingStart != null && ack != null && ack.sessionId() > 0 && ack.status() == MedicalClientState.ACK_ACCEPTED) {
			minigame.startSession(
				ack.sessionId(),
				pendingStart.mode(),
				targetKind,
				targetId,
				pendingStart.zone(),
				pendingStart.woundId(),
				pendingStart.entry().slot(),
				pendingStart.entry().itemId(),
				Math.max(1, ack.requiredSteps())
			);
			pendingStart = null;
		} else if (minigame.isActive() && ack == null) {
			// Server cancelled or rejected the session cleanly (completion handled above via ACK_COMPLETED).
			minigame.syncServerProgress(minigame.requiredSteps(), minigame.requiredSteps());
		} else if (minigame.isActive() && ack != null && ack.sessionId() == minigame.sessionId()) {
			minigame.syncServerProgress(ack.completedSteps(), ack.requiredSteps());
		}
	}

	@Override
	public void extractBackground(GuiGraphicsExtractor gfx) {
		gfx.fill(0, 0, this.width, this.height, 0x72060A0F);
	}

	@Override
	public void extractRenderState(GuiGraphicsExtractor gfx) {
		int trayW = Math.min(184, Math.max(146, this.width / 4));
		int pad = 12;
		bodyX0 = pad;
		bodyY0 = 36;
		bodyW = Math.max(160, this.width - trayW - pad * 3);
		bodyH = Math.max(160, this.height - 64);

		tray.layout(this.width - trayW - pad, 36, trayW, Math.max(140, this.height - 54));

		List<DetailedZoneEntry> zones = currentZones();
		LifeStateKind lifeState = currentLifeState();
		float bleedoutS = currentBleedoutS();
		int limpMode = currentLimpMode();
		boolean slimArms = resolveTargetSlim();
		Identifier skinTex = resolveTargetSkin();

		BodyViewPose bodyPose = new BodyViewPose(
			orbitYawDeg, orbitPitchDeg, focusedZone, zoomProgress01, slimArms, limpMode, lifeState == LifeStateKind.DOWNED
		);
		lastZoneHits = MedicalInspectionPipRenderer.projectZoneHitboxes(bodyPose, bodyX0, bodyY0, bodyW, bodyH);
		lastWoundHits = MedicalInspectionPipRenderer.projectWoundHitboxes(zones, bodyPose, bodyX0, bodyY0, bodyW, bodyH);

		int mx = gfx.mouseX();
		int my = gfx.mouseY();
		ProjectedWoundHit hoveredWound = MedicalInspectionPipRenderer.pickWoundAt(lastWoundHits, mx, my).orElse(null);
		ProjectedZoneHit hoveredZone = hoveredWound != null
			? lastZoneHits.stream().filter(z -> z.zone() == hoveredWound.zone()).findFirst().orElse(null)
			: MedicalInspectionPipRenderer.pickZoneAt(lastZoneHits, mx, my).orElse(null);

		// Subtle tactical frame behind 3D armor-less character viewport
		gfx.fill(bodyX0, bodyY0, bodyX0 + bodyW, bodyY0 + bodyH, 0x600B1117);
		gfx.horizontalLine(bodyX0, bodyX0 + bodyW - 1, bodyY0, 0xFF2E3A42);
		gfx.horizontalLine(bodyX0, bodyX0 + bodyW - 1, bodyY0 + bodyH - 1, 0xFF2E3A42);
		gfx.verticalLine(bodyX0, bodyY0, bodyY0 + bodyH - 1, 0xFF2E3A42);
		gfx.verticalLine(bodyX0 + bodyW - 1, bodyY0, bodyY0 + bodyH - 1, 0xFF2E3A42);

		float pipScale = MedicalInspectionPipRenderer.computeBodyPipScale(bodyH);
		gfx.guiRenderState.addPicturesInPictureState(new MedicalPipState(
			bodyPose,
			skinTex,
			zones,
			hoveredZone != null ? hoveredZone.zone() : null,
			hoveredWound != null ? hoveredWound.wound().woundId() : 0,
			minigame.isActive() ? minigame.itemId() : (tray.armedItem() != null ? tray.armedItem().itemId() : null),
			minigame.isActive() ? minigame.totalProgress01() : 0.0f,
			null,
			Map.of(),
			animTimeS,
			bodyX0, bodyY0, bodyX0 + bodyW, bodyY0 + bodyH,
			pipScale,
			null
		));

		// Top status bar
		float totalHp = MedicalClientState.totalHp(zones);
		float maxHp = MedicalClientState.totalMaxHp(zones);
		String header = targetTitle + String.format(Locale.ROOT, "  •  %.0f / %.0f HP", totalHp, maxHp);
		gfx.text(this.font, header, bodyX0 + 4, 14, 0xFFEAF3F0, false);
		if (lifeState == LifeStateKind.DOWNED) {
			String bleedTxt = String.format(Locale.ROOT, "НОКАУТ • %.1f с", Math.max(0.0f, bleedoutS));
			gfx.text(this.font, bleedTxt, bodyX0 + bodyW - this.font.width(bleedTxt) - 6, 14, MedicalCalloutRenderer.ACCENT_CRIMSON, false);
		} else {
			String hint = "ПКМ — вращение • ЛКМ — выбор зоны";
			gfx.text(this.font, hint, bodyX0 + bodyW - this.font.width(hint) - 6, 14, 0xFF7D909C, false);
		}

		// Back to full body button when zoomed into a limb
		backBtnW = 108;
		backBtnH = 18;
		backBtnX = bodyX0 + 8;
		backBtnY = bodyY0 + 8;
		if (focusedZone != null) {
			boolean bHov = mx >= backBtnX && mx <= backBtnX + backBtnW && my >= backBtnY && my <= backBtnY + backBtnH;
			gfx.fill(backBtnX, backBtnY, backBtnX + backBtnW, backBtnY + backBtnH, bHov ? 0xDD1E313B : 0xCC11191F);
			gfx.horizontalLine(backBtnX, backBtnX + backBtnW - 1, backBtnY, MedicalCalloutRenderer.ACCENT_ICE);
			gfx.horizontalLine(backBtnX, backBtnX + backBtnW - 1, backBtnY + backBtnH - 1, MedicalCalloutRenderer.ACCENT_ICE);
			gfx.centeredText(this.font, "← Всё тело", backBtnX + backBtnW / 2, backBtnY + 5, 0xFFE4F4FF);
		}

		// Close button
		closeBtnW = 68;
		closeBtnH = 18;
		closeBtnX = this.width - closeBtnW - pad;
		closeBtnY = 12;
		boolean cHov = mx >= closeBtnX && mx <= closeBtnX + closeBtnW && my >= closeBtnY && my <= closeBtnY + closeBtnH;
		gfx.fill(closeBtnX, closeBtnY, closeBtnX + closeBtnW, closeBtnY + closeBtnH, cHov ? 0xDD3D1B1F : 0xCC161C22);
		gfx.horizontalLine(closeBtnX, closeBtnX + closeBtnW - 1, closeBtnY, 0xFF566570);
		gfx.horizontalLine(closeBtnX, closeBtnX + closeBtnW - 1, closeBtnY + closeBtnH - 1, 0xFF566570);
		gfx.centeredText(this.font, "Закрыть", closeBtnX + closeBtnW / 2, closeBtnY + 5, 0xFFD9E3E8);

		// Side drag-and-drop tray (3 tabs: Травмы | Препараты | Еда)
		List<InventoryEntry> inv = this.minecraft != null && this.minecraft.player != null
			? DragDropTrayWidget.scanPlayerInventory(this.minecraft.player.getInventory())
			: List.of();
		List<InventoryEntry> tabEntries = DragDropTrayWidget.filterForTab(inv, tray.activeTab());
		DetailedZoneEntry selZoneEntry = focusedZone != null ? MedicalClientState.findZone(zones, focusedZone) : null;
		boolean enclosed = ConcussionController.isLocalPlayerEnclosed(
			Sector0ClientMod.worldState(), Sector0ClientMod.assetRegistry()
		);
		boolean vehMoving = isSeatedVehicleMoving();
		boolean zoneDamaged = selZoneEntry != null && selZoneEntry.hp() < selZoneEntry.maxHpCap() - 0.5f && selZoneEntry.hp() > 0.0f;
		boolean zoneBlacked = selZoneEntry != null && selZoneEntry.hp() <= 0.01f;
		lastTrayCards = DragDropTrayWidget.evaluateCompatibility(
			tabEntries,
			focusedZone,
			selZoneEntry != null ? selZoneEntry.wounds() : List.of(),
			zoneDamaged,
			zoneBlacked,
			enclosed,
			vehMoving,
			lifeState == LifeStateKind.DOWNED
		);
		tray.render(gfx, this.font, lastTrayCards, mx, my);

		// Active minigame progress strip & tactile instruction at bottom of body viewport
		if (minigame.isActive()) {
			int barW = Math.min(260, bodyW - 24);
			int bx = bodyX0 + (bodyW - barW) / 2;
			int by = bodyY0 + bodyH - 36;
			gfx.fill(bx - 6, by - 16, bx + barW + 6, by + 26, 0xD80B1014);
			int accent = minigame.slipWarningText() != null
				? MedicalCalloutRenderer.ACCENT_CRIMSON
				: MedicalCalloutRenderer.ACCENT_TACTICAL;
			gfx.horizontalLine(bx - 6, bx + barW + 5, by - 16, accent);
			gfx.centeredText(this.font, minigame.instructionRu(), bx + barW / 2, by - 11, 0xFFEAF4F0);
			gfx.fill(bx, by + 4, bx + barW, by + 16, 0xFF151E24);
			int fillW = Math.round(barW * minigame.totalProgress01());
			gfx.fill(bx + 1, by + 5, bx + Math.max(1, fillW) - 1, by + 15, accent);
			String pct = Math.round(minigame.totalProgress01() * 100.0f) + "%";
			gfx.centeredText(this.font, pct, bx + barW / 2, by + 6, 0xFFFFFFFF);
			if (Sector0ClientMod.medicalHintProfile().shouldShowProcedureHint(minigame.currentHintKey())) {
				String stepTip = MedicalHintProfile.procedureStepHintRu(minigame.currentHintKey());
				if (!stepTip.isEmpty()) {
					MedicalCalloutRenderer.renderAnchoredBubble(
						gfx, this.font, bx + barW / 2, by - 18,
						"Обучение", List.of(stepTip),
						MedicalCalloutRenderer.ACCENT_AMBER, this.width, this.height
					);
				}
			}
		}

		// Server status banner (e.g. CabCramped, OutOfRange, Completed)
		Sector0ClientMod.medicalClientState().activeBanner().ifPresent(banner ->
			gfx.centeredText(this.font, banner, bodyX0 + bodyW / 2, bodyY0 + bodyH + 8, MedicalCalloutRenderer.ACCENT_AMBER)
		);

		// MLRS-style anchored callout tooltip on hovered wound or body zone (when not dragging)
		if (tray.draggingItem() == null && !tray.isInside(mx, my)) {
			if (hoveredWound != null) {
				WoundWireEntry w = hoveredWound.wound();
				MedicalCalloutRenderer.renderAnchoredBubble(
					gfx, this.font,
					Math.round(hoveredWound.centerX()), Math.round(hoveredWound.minY()),
					MedicalClientState.zoneNameRu(hoveredWound.zone()) + " • " + MedicalClientState.woundNameRu(w.kind()),
					List.of(MedicalClientState.woundTreatmentHintRu(hoveredWound.zone(), w.kind())),
					MedicalClientState.woundColorArgb(w.kind()),
					this.width, this.height
				);
			} else if (hoveredZone != null) {
				DetailedZoneEntry ze = MedicalClientState.findZone(zones, hoveredZone.zone());
				List<String> lines = new ArrayList<>();
				if (ze != null) {
					lines.add(String.format(Locale.ROOT, "HP: %.0f / %.0f (макс %.0f)", ze.hp(), ze.maxHpCap(), ze.baseMaxHp()));
					if (ze.wounds().isEmpty()) {
						lines.add(ze.hp() <= 0.01f ? "Конечность выбита — требуется CMS" : "Травм не обнаружено");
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

		super.extractRenderState(gfx);
	}

	@Override
	public boolean mouseClicked(MouseButtonEvent event, boolean isDoubleClick) {
		double mx = event.x();
		double my = event.y();

		if (event.isRightMouse()) {
			if (focusedZone != null && isDoubleClick) {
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
			focusedZone = null;
			return true;
		}

		// Side tray click / drag start (allow syringes to be dragged onto any limb before releasing!)
		if (tray.isInside(mx, my)) {
			TrayItemCard clicked = tray.handleMouseClick(mx, my, lastTrayCards);
			if (clicked != null && !clicked.disabledByEnclosedCab()) {
				String id = clicked.entry().itemId();
				if (MedicalAssetRegistry.isProvisionItem(id) || MedicalAssetRegistry.isBlisterItem(id)) {
					handleTrayCardActivation(clicked.entry());
				}
			}
			return true;
		}

		// Active minigame gesture click/hold
		if (minigame.isActive()) {
			minigame.setPointerHeld(true);
			minigame.onPointerClick(mx, my);
			lastMouseX = mx;
			lastMouseY = my;
			lastDragNs = System.nanoTime();
			return true;
		}

		// Click on wound or body zone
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
		return super.mouseClicked(event, isDoubleClick);
	}

	@Override
	public boolean mouseDragged(MouseButtonEvent event, double dragX, double dragY) {
		double mx = event.x();
		double my = event.y();
		if (rmbOrbiting) {
			orbitYawDeg += (float) ((mx - lastMouseX) * 0.55);
			orbitPitchDeg = Math.clamp(orbitPitchDeg + (float) ((my - lastMouseY) * 0.35), -35.0f, 35.0f);
			lastMouseX = mx;
			lastMouseY = my;
			return true;
		}
		if (minigame.isActive() && tray.draggingItem() == null) {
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
		rmbOrbiting = false;
		minigame.setPointerHeld(false);
		InventoryEntry dropped = tray.draggingItem();
		tray.clearDrag();
		if (dropped != null && !tray.isInside(event.x(), event.y())) {
			ProjectedWoundHit wHit = MedicalInspectionPipRenderer.pickWoundAt(lastWoundHits, event.x(), event.y()).orElse(null);
			ProjectedZoneHit zHit = wHit != null ? null : MedicalInspectionPipRenderer.pickZoneAt(lastZoneHits, event.x(), event.y()).orElse(null);
			BodyZone dropZone = wHit != null ? wHit.zone() : (zHit != null ? zHit.zone() : focusedZone);
			if (dropZone != null) {
				focusedZone = dropZone;
				int woundId = wHit != null ? wHit.wound().woundId() : firstWoundIdForZone(dropZone);
				tryStartLimbProcedure(dropped, dropZone, woundId);
				return true;
			}
		} else if (dropped != null && MedicalAssetRegistry.isSyringeItem(dropped.itemId())) {
			// Click-without-drag inside tray opens syringe dose screen targeting focused zone (or left arm).
			handleTrayCardActivation(dropped);
			return true;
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
		super.removed();
	}

	private void closeScreenCleanly() {
		if (this.minecraft != null) {
			this.minecraft.gui.setScreen(null);
		}
	}

	private void handleTrayCardActivation(InventoryEntry entry) {
		String id = entry.itemId();
		if (MedicalAssetRegistry.isProvisionItem(id)) {
			// Provisions can be consumed straight from the Еда tab (including inside tank cabs!).
			Sector0Network.send(new ProvisionConsumeAction(MedicalClientState.PROV_START, entry.slot(), id));
			Sector0Network.send(new ProvisionConsumeAction(MedicalClientState.PROV_COMMIT_PORTION, entry.slot(), id));
			tray.clearDrag();
			return;
		}
		if (MedicalAssetRegistry.isBlisterItem(id) && targetKind == MedicalClientState.TARGET_SELF) {
			int mask = 0b0011_1111;
			if (this.minecraft != null && this.minecraft.player != null) {
				mask = MedicalAssetRegistry.readBlisterMask(this.minecraft.player.getInventory().getItem(entry.slot()));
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

	private void tryStartLimbProcedure(InventoryEntry entry, BodyZone zone, int woundId) {
		if (entry == null || zone == null) {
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
		if (MedicalAssetRegistry.isBlisterItem(entry.itemId()) || MedicalAssetRegistry.isProvisionItem(entry.itemId())) {
			handleTrayCardActivation(entry);
			return;
		}
		List<DetailedZoneEntry> zones = currentZones();
		DetailedZoneEntry ze = MedicalClientState.findZone(zones, zone);
		boolean hasLight = ze != null && ze.wounds().stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_LIGHT_BLEED);
		boolean hasHeavy = ze != null && ze.wounds().stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_HEAVY_BLEED);
		boolean hasShrapnel = ze != null && ze.wounds().stream().anyMatch(w -> w.kind() == MedicalClientState.WOUND_LODGED_SHRAPNEL);
		boolean blacked = ze != null && ze.hp() <= 0.01f;
		boolean downed = currentLifeState() == LifeStateKind.DOWNED;
		MinigameMode mode = LimbMinigameController.inferMode(
			entry.itemId(), zone, hasLight, hasHeavy, hasShrapnel, blacked, downed
		);
		this.pendingStart = new PendingStart(entry, zone, woundId, mode);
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
		return snap != null ? snap.lifeState() : LifeStateKind.ALIVE;
	}

	private float currentBleedoutS() {
		if (targetKind == MedicalClientState.TARGET_SELF) {
			return Sector0ClientMod.worldState().localDetailedMedical()
				.map(MedicalDetailedState::bleedoutS)
				.orElse(0.0f);
		}
		MedicalInspectSnapshot snap = Sector0ClientMod.worldState().latestInspectSnapshot().orElse(null);
		return snap != null ? snap.bleedoutS() : 0.0f;
	}

	private int currentLimpMode() {
		if (targetKind == MedicalClientState.TARGET_SELF) {
			return Sector0ClientMod.worldState().localDetailedMedical()
				.map(MedicalDetailedState::limpMode)
				.orElse(0);
		}
		return 0;
	}

	private Identifier resolveTargetSkin() {
		Minecraft mc = this.minecraft;
		if (mc == null) {
			return DefaultPlayerSkin.getDefaultTexture();
		}
		AbstractClientPlayer p = null;
		if (targetKind == MedicalClientState.TARGET_SELF) {
			p = mc.player;
		} else if (targetKind == MedicalClientState.TARGET_ALLY_PLAYER && mc.level != null) {
			Entity ent = mc.level.getEntity(targetId);
			if (ent instanceof AbstractClientPlayer acp) {
				p = acp;
			}
		}
		if (p != null) {
			PlayerSkin skin = p.getSkin();
			if (skin != null && skin.body() != null && skin.body().texturePath() != null) {
				return skin.body().texturePath();
			}
		}
		return DefaultPlayerSkin.getDefaultTexture();
	}

	private boolean resolveTargetSlim() {
		Minecraft mc = this.minecraft;
		if (mc == null) {
			return false;
		}
		AbstractClientPlayer p = null;
		if (targetKind == MedicalClientState.TARGET_SELF) {
			p = mc.player;
		} else if (targetKind == MedicalClientState.TARGET_ALLY_PLAYER && mc.level != null) {
			Entity ent = mc.level.getEntity(targetId);
			if (ent instanceof AbstractClientPlayer acp) {
				p = acp;
			}
		}
		return p != null && p.getSkin() != null && p.getSkin().model() == PlayerModelType.SLIM;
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

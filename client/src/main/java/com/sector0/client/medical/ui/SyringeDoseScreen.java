package com.sector0.client.medical.ui;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.audio.MedicalAudioController;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.medical.MedicalHintProfile;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.BodyViewPose;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.MedicalPipState;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.MedicalActionCommit;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.protocol.Sector0Messages.MedicalSessionAck;
import com.sector0.client.protocol.Sector0Messages.MedicalSessionRequest;
import com.sector0.client.radio.EquipmentWorldRenderer.BoneMotion;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
import java.util.function.Consumer;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.network.chat.Component;

/**
 * Interactive 3D syringe dosage screen ({@code adrenaline_syringe} / {@code morphine_syringe}):
 * drag the plunger or scroll mouse wheel to measure {@code 0.25 / 0.50 / 0.75 / 1.00 ml}, inspect
 * toxicity risk band, and click {@code [ВКОЛОТЬ]} for self OR ally/NPC limb targets.
 */
public final class SyringeDoseScreen extends Screen {
	/**
	 * Pure unit-testable dosage & commit model supporting both self and ally/NPC injection.
	 */
	public static final class SyringeModel {
		private int sessionId;
		private final int targetKind;
		private final int targetId;
		private final BodyZone zone;
		private final int itemSlot;
		private final String itemId;
		private final int remainingUnits;
		private int selectedDoseUnits;
		private boolean committed;
		private final Consumer<ClientMessage> sender;

		public SyringeModel(
			int sessionId,
			int targetKind,
			int targetId,
			BodyZone zone,
			int itemSlot,
			String itemId,
			int remainingUnits,
			Consumer<ClientMessage> sender
		) {
			this.sessionId = sessionId;
			this.targetKind = targetKind;
			this.targetId = targetId;
			this.zone = Objects.requireNonNull(zone, "zone");
			this.itemSlot = itemSlot;
			this.itemId = Objects.requireNonNull(itemId, "itemId");
			this.remainingUnits = Math.clamp(remainingUnits, 0, 100);
			this.selectedDoseUnits = clampDose(50, this.remainingUnits);
			this.sender = Objects.requireNonNull(sender, "sender");
		}

		public static int clampDose(int desiredUnits, int remainingUnits) {
			int maxAllowed = Math.clamp(remainingUnits, 0, 100);
			if (maxAllowed < 25) {
				return maxAllowed;
			}
			int snapped = ((Math.clamp(desiredUnits, 25, maxAllowed) + 12) / 25) * 25;
			return Math.clamp(snapped, 25, maxAllowed);
		}

		public void setSessionId(int sessionId) {
			this.sessionId = sessionId;
		}

		public int sessionId() {
			return sessionId;
		}

		public int remainingUnits() {
			return remainingUnits;
		}

		public int selectedDoseUnits() {
			return selectedDoseUnits;
		}

		public void setDoseUnits(int desiredUnits) {
			this.selectedDoseUnits = clampDose(desiredUnits, remainingUnits);
		}

		public void stepDose(int deltaSteps) {
			setDoseUnits(selectedDoseUnits + deltaSteps * 25);
		}

		public boolean commitInject() {
			if (committed || selectedDoseUnits <= 0 || sessionId <= 0) {
				return false;
			}
			committed = true;
			sender.accept(new MedicalActionCommit(
				sessionId,
				MedicalClientState.STEP_SYRINGE_INJECT,
				1,
				selectedDoseUnits,
				zone,
				0
			));
			return true;
		}

		public void cancelIfUncommitted() {
			if (!committed && sessionId > 0) {
				sender.accept(new MedicalSessionRequest(
					MedicalClientState.REQ_CANCEL_PROCEDURE,
					targetKind,
					targetId,
					zone,
					0,
					itemSlot,
					itemId
				));
			}
		}

		public BodyZone zone() {
			return zone;
		}

		public int targetKind() {
			return targetKind;
		}

		public String itemId() {
			return itemId;
		}
	}

	private final SyringeModel model;
	private final int targetKind;
	private final int targetId;
	private final BodyZone zone;
	private final int itemSlot;
	private final String itemId;
	private final Screen returnScreen;
	private float animTimeS;
	private boolean sessionRequested;
	private boolean draggingPlunger;
	private int railX, railY, railW, railH;
	private int injectBtnX, injectBtnY, injectBtnW, injectBtnH;

	public SyringeDoseScreen(
		int targetKind,
		int targetId,
		BodyZone zone,
		int itemSlot,
		String itemId,
		int remainingUnits,
		Screen returnScreen
	) {
		super(Component.literal(MedicalAssetRegistry.displayNameRu(itemId)));
		this.targetKind = targetKind;
		this.targetId = targetId;
		this.zone = Objects.requireNonNull(zone, "zone");
		this.itemSlot = itemSlot;
		this.itemId = Objects.requireNonNull(itemId, "itemId");
		this.returnScreen = returnScreen;
		this.model = new SyringeModel(0, targetKind, targetId, zone, itemSlot, itemId, remainingUnits, Sector0Network::send);
	}

	@Override
	public boolean isPauseScreen() {
		return false;
	}

	@Override
	protected void init() {
		if (!sessionRequested) {
			sessionRequested = true;
			Sector0ClientMod.medicalClientState().clearActiveSession();
			Sector0Network.send(new MedicalSessionRequest(
				MedicalClientState.REQ_START_PROCEDURE,
				targetKind,
				targetId,
				zone,
				0,
				itemSlot,
				itemId
			));
		}
	}

	@Override
	public void tick() {
		super.tick();
		animTimeS += 0.05f;
		MedicalSessionAck ack = Sector0ClientMod.medicalClientState().activeSessionAck().orElse(null);
		if (ack != null && ack.sessionId() > 0 && model.sessionId() <= 0) {
			model.setSessionId(ack.sessionId());
		}
	}

	@Override
	public void extractBackground(GuiGraphicsExtractor gfx) {
		gfx.fill(0, 0, this.width, this.height, 0x66060A0E);
	}

	@Override
	public void extractRenderState(GuiGraphicsExtractor gfx) {
		int cx = this.width / 2;
		int cy = this.height / 2 - 18;
		int pipW = Math.min(300, this.width - 40);
		int pipH = Math.min(200, this.height - 130);
		int x0 = cx - pipW / 2;
		int y0 = cy - pipH / 2;
		int x1 = x0 + pipW;
		int y1 = y0 + pipH;

		var assets = Sector0ClientMod.medicalAssetRegistry().tryGetByItemId(itemId).orElse(null);
		if (assets != null) {
			float scale = MedicalInspectionPipRenderer.computeStandaloneItemScale(assets.geo(), pipH);
			float plungerFrac = model.selectedDoseUnits() / 100.0f;
			Map<String, BoneMotion> motions = Map.of(
				"plunger", new BoneMotion(0.0f, (plungerFrac - 0.5f) * 2.4f, 0.0f, 0.0f, 0.0f, 0.0f)
			);
			BodyViewPose pose = new BodyViewPose(-24.0f + (float) Math.sin(animTimeS * 1.2f) * 3.0f, 12.0f, null, 0.0f, false, 0, false);
			gfx.guiRenderState.addPicturesInPictureState(new MedicalPipState(
				pose, null, List.of(), null, 0, null, 0.0f,
				itemId, motions, animTimeS, x0, y0, x1, y1, scale, null
			));
		}

		String targetLabel = targetKind == MedicalClientState.TARGET_SELF
			? "Себе (" + MedicalClientState.zoneNameRu(zone) + ")"
			: "Бойцу (" + MedicalClientState.zoneNameRu(zone) + ")";
		gfx.centeredText(this.font, MedicalAssetRegistry.displayNameRu(itemId) + " — " + targetLabel, cx, 18, 0xFFEAF4EE);
		gfx.centeredText(
			this.font,
			String.format(Locale.ROOT, "Доза: %.2f мл  (остаток %.2f мл)", model.selectedDoseUnits() / 100.0f, model.remainingUnits() / 100.0f),
			cx, 32, 0xFF8FD9A8
		);

		// Draggable plunger slider rail (0.25 / 0.50 / 0.75 / 1.00 ml)
		railW = 200;
		railH = 18;
		railX = cx - railW / 2;
		railY = this.height - 104;
		gfx.fill(railX, railY, railX + railW, railY + railH, 0xCC11181E);
		gfx.horizontalLine(railX, railX + railW - 1, railY, 0xFF475762);
		gfx.horizontalLine(railX, railX + railW - 1, railY + railH - 1, 0xFF475762);

		int availW = Math.round(railW * (model.remainingUnits() / 100.0f));
		int selW = Math.round(railW * (model.selectedDoseUnits() / 100.0f));
		gfx.fill(railX + 1, railY + 1, railX + Math.max(1, availW) - 1, railY + railH - 1, 0x552E4654);
		int doseCol = model.selectedDoseUnits() >= 100
			? MedicalCalloutRenderer.ACCENT_AMBER
			: MedicalCalloutRenderer.ACCENT_TACTICAL;
		gfx.fill(railX + 1, railY + 2, railX + Math.max(2, selW) - 1, railY + railH - 2, doseCol);
		// Tick marks at 0.25 / 0.50 / 0.75 / 1.00 ml
		for (int i = 1; i <= 4; i++) {
			int tx = railX + (railW * i) / 4;
			gfx.verticalLine(tx, railY - 2, railY + railH + 1, 0xFF8FA3AE);
			gfx.centeredText(this.font, String.format(Locale.ROOT, "%.2f", i * 0.25f), tx - 6, railY + railH + 4, 0xFF9EB0BA);
		}

		MedicalDetailedState det = Sector0ClientMod.worldState().localDetailedMedical().orElse(null);
		if (targetKind == MedicalClientState.TARGET_SELF && det != null) {
			float toxAdd = MedicalAssetRegistry.ID_MORPHINE_SYRINGE.equals(itemId)
				? (model.selectedDoseUnits() / 100.0f) * 0.36f
				: (model.selectedDoseUnits() / 100.0f) * 0.28f;
			float proj = Math.min(1.0f, det.toxicity01() + toxAdd);
			int rCol = proj >= 0.78f ? MedicalCalloutRenderer.ACCENT_CRIMSON : MedicalCalloutRenderer.ACCENT_TACTICAL;
			gfx.centeredText(this.font, String.format(Locale.ROOT, "Токсичность: %d%% %s", Math.round(proj * 100.0f), proj >= 0.78f ? "(ПЕРЕДОЗИРОВКА!)" : ""), cx, railY - 14, rCol);
		}

		// [ВКОЛОТЬ] button
		injectBtnW = 140;
		injectBtnH = 26;
		injectBtnX = cx - injectBtnW / 2;
		injectBtnY = this.height - 54;
		boolean canInject = model.selectedDoseUnits() > 0 && model.sessionId() > 0;
		int mx = gfx.mouseX();
		int my = gfx.mouseY();
		boolean hover = mx >= injectBtnX && mx <= injectBtnX + injectBtnW && my >= injectBtnY && my <= injectBtnY + injectBtnH;
		int bg = canInject ? (hover ? 0xEE225436 : 0xDD1A3E28) : 0x99161C20;
		int border = canInject ? MedicalCalloutRenderer.ACCENT_TACTICAL : 0xFF3E4952;
		gfx.fill(injectBtnX, injectBtnY, injectBtnX + injectBtnW, injectBtnY + injectBtnH, bg);
		gfx.horizontalLine(injectBtnX, injectBtnX + injectBtnW - 1, injectBtnY, border);
		gfx.horizontalLine(injectBtnX, injectBtnX + injectBtnW - 1, injectBtnY + injectBtnH - 1, border);
		gfx.verticalLine(injectBtnX, injectBtnY, injectBtnY + injectBtnH - 1, border);
		gfx.verticalLine(injectBtnX + injectBtnW - 1, injectBtnY, injectBtnY + injectBtnH - 1, border);
		gfx.centeredText(this.font, "ВКОЛОТЬ", injectBtnX + injectBtnW / 2, injectBtnY + 9, canInject ? 0xFFF0FFF5 : 0xFF6B7780);

		if (Sector0ClientMod.medicalHintProfile().shouldShowProcedureHint("syringe")) {
			gfx.centeredText(this.font, MedicalHintProfile.procedureStepHintRu("syringe"), cx, this.height - 16, MedicalCalloutRenderer.ACCENT_AMBER);
		}
		super.extractRenderState(gfx);
	}

	@Override
	public boolean mouseClicked(MouseButtonEvent event, boolean isDoubleClick) {
		if (!event.isLeftMouse()) {
			return super.mouseClicked(event, isDoubleClick);
		}
		double mx = event.x();
		double my = event.y();
		if (mx >= railX && mx <= railX + railW && my >= railY - 4 && my <= railY + railH + 4) {
			draggingPlunger = true;
			updateDoseFromMouseX(mx);
			return true;
		}
		if (mx >= injectBtnX && mx <= injectBtnX + injectBtnW && my >= injectBtnY && my <= injectBtnY + injectBtnH) {
			// Match server MIN_STEP_DWELL_QUICK_DRUG_S (0.25 s) so instant clicks are not rejected as StepTooFast.
			if (animTimeS >= 0.28f && model.commitInject()) {
				MedicalAudioController.playTactileFx(MedicalAudioController.FX_SYRINGE_INJECT, 0.80f, 1.0f);
				Sector0ClientMod.medicalHintProfile().recordProcedureCompleted("syringe");
				if (targetKind == MedicalClientState.TARGET_SELF) {
					Sector0ClientMod.medicalUseAnimController().triggerInject(itemId);
				}
				if (this.minecraft != null) {
					// Return straight to 1P view on self-inject so the player immediately sees the syringe plunge animation.
					this.minecraft.gui.setScreen(targetKind == MedicalClientState.TARGET_SELF ? null : returnScreen);
				}
				return true;
			}
		}
		return super.mouseClicked(event, isDoubleClick);
	}

	@Override
	public boolean mouseDragged(MouseButtonEvent event, double dragX, double dragY) {
		if (draggingPlunger) {
			updateDoseFromMouseX(event.x());
			return true;
		}
		return super.mouseDragged(event, dragX, dragY);
	}

	@Override
	public boolean mouseReleased(MouseButtonEvent event) {
		draggingPlunger = false;
		return super.mouseReleased(event);
	}

	@Override
	public boolean mouseScrolled(double mouseX, double mouseY, double scrollX, double scrollY) {
		if (Math.abs(scrollY) > 1e-4) {
			model.stepDose(scrollY > 0.0 ? 1 : -1);
			MedicalAudioController.playTactileFx(MedicalAudioController.FX_SYRINGE_DIAL, 0.55f, 1.0f);
			return true;
		}
		return super.mouseScrolled(mouseX, mouseY, scrollX, scrollY);
	}

	@Override
	public boolean keyPressed(KeyEvent event) {
		if (event.isEscape()) {
			model.cancelIfUncommitted();
			if (this.minecraft != null) {
				this.minecraft.gui.setScreen(returnScreen);
			}
			return true;
		}
		return super.keyPressed(event);
	}

	@Override
	public void removed() {
		model.cancelIfUncommitted();
		super.removed();
	}

	private void updateDoseFromMouseX(double mx) {
		float frac = (float) Math.clamp((mx - railX) / Math.max(1.0, railW), 0.0, 1.0);
		model.setDoseUnits(Math.round(frac * 100.0f));
	}
}

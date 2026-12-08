package com.sector0.client.medical.ui;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.audio.MedicalAudioController;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalAssetRegistry.MedicalModelAssets;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.medical.MedicalHintProfile;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.BodyViewPose;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.MedicalPipState;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.ProjectedBoneHit;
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
import java.util.Set;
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
	public static final float SYRINGE_VIEW_YAW_DEG = -84.0f;
	public static final float SYRINGE_VIEW_PITCH_DEG = 20.0f;
	public static final float PLUNGER_STROKE_GEO = 2.24f;

	/**
	 * Drives the syringe plunger strictly along barrel Z ({@code dx == 0 && dy == 0}) and scales
	 * {@code liquid_col} along Z so the rubber stopper sits flush against the liquid column at every dose.
	 */
	public static Map<String, BoneMotion> buildSyringeDoseMotions(float doseFrac01) {
		float dose = Math.clamp(Float.isFinite(doseFrac01) ? doseFrac01 : 0.0f, 0.0f, 1.0f);
		float plungerDz = -(1.0f - dose) * PLUNGER_STROKE_GEO;
		float liquidScaleZ = Math.max(0.04f, dose);
		return Map.of(
			"plunger", new BoneMotion(0.0f, 0.0f, plungerDz, 0.0f, 0.0f, 0.0f),
			"liquid_col", BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 1.0f, 1.0f, liquidScaleZ)
		);
	}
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
	private boolean draggingRail;
	private boolean dragging3DPlunger;
	private double dragStartMouseX;
	private int dragStartDoseUnits;
	private ProjectedBoneHit lastPlungerHit;
	private float plungerStrokePx = 96.0f;
	private int railX, railY, railW, railH;
	private int presetY, presetW, presetH, presetGap, presetStartX;
	private int injectBtnX, injectBtnY, injectBtnW, injectBtnH;
	private int cancelBtnX, cancelBtnY, cancelBtnW, cancelBtnH;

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
		int pipW = Math.min(400, Math.max(200, this.width - 48));
		int pipH = Math.min(200, Math.max(110, this.height - 168));
		int x0 = cx - pipW / 2;
		int y0 = 46;
		int x1 = x0 + pipW;
		int y1 = y0 + pipH;
		int mx = gfx.mouseX();
		int my = gfx.mouseY();

		float doseFrac = model.selectedDoseUnits() / 100.0f;
		Map<String, BoneMotion> motions = buildSyringeDoseMotions(doseFrac);
		MedicalModelAssets assets = Sector0ClientMod.medicalAssetRegistry().tryGetByItemId(itemId).orElse(null);
		lastPlungerHit = null;
		if (assets != null) {
			float scale = MedicalInspectionPipRenderer.computeStandaloneItemScale(
				assets.geo(), assets.unitsPerMeter(), SYRINGE_VIEW_YAW_DEG, SYRINGE_VIEW_PITCH_DEG, pipW, pipH
			);
			plungerStrokePx = Math.max(
				28.0f,
				(PLUNGER_STROKE_GEO / assets.unitsPerMeter()) * scale
					* (float) Math.sin(Math.toRadians(Math.abs(SYRINGE_VIEW_YAW_DEG)))
			);
			BodyViewPose pose = new BodyViewPose(SYRINGE_VIEW_YAW_DEG, SYRINGE_VIEW_PITCH_DEG, null, 0.0f, false, 0, false);
			gfx.guiRenderState.addPicturesInPictureState(new MedicalPipState(
				pose, null, List.of(), null, 0, null, 0.0f,
				itemId, motions, animTimeS, x0, y0, x1, y1, scale, null
			));
			List<ProjectedBoneHit> hits = MedicalInspectionPipRenderer.projectStandaloneBoneHitboxes(
				assets, SYRINGE_VIEW_YAW_DEG, SYRINGE_VIEW_PITCH_DEG, motions,
				x0, y0, pipW, pipH, Set.of("plunger")
			);
			if (!hits.isEmpty()) {
				lastPlungerHit = hits.getFirst();
			}
		}

		// Subtle interactive grab highlight on the 3D syringe plunger
		boolean hover3DPlunger = isInsidePlungerHit(mx, my);
		if (lastPlungerHit != null && (hover3DPlunger || dragging3DPlunger)) {
			int px0 = Math.round(lastPlungerHit.minX()) - 4;
			int py0 = Math.round(lastPlungerHit.minY()) - 4;
			int px1 = Math.round(lastPlungerHit.maxX()) + 4;
			int py1 = Math.round(lastPlungerHit.maxY()) + 4;
			int col = dragging3DPlunger ? MedicalCalloutRenderer.ACCENT_TACTICAL : 0xCCDAEBF2;
			int len = Math.max(5, Math.min(10, Math.min(px1 - px0, py1 - py0) / 3));
			gfx.horizontalLine(px0, px0 + len, py0, col);
			gfx.verticalLine(px0, py0, py0 + len, col);
			gfx.horizontalLine(px1 - len, px1, py0, col);
			gfx.verticalLine(px1, py0, py0 + len, col);
			gfx.horizontalLine(px0, px0 + len, py1, col);
			gfx.verticalLine(px0, py1 - len, py1, col);
			gfx.horizontalLine(px1 - len, px1, py1, col);
			gfx.verticalLine(px1, py1 - len, py1, col);
			gfx.centeredText(this.font, "◀ Потяните поршень ▶", Math.round(lastPlungerHit.centerX()), py0 - 12, col);
		}

		String targetLabel = targetKind == MedicalClientState.TARGET_SELF
			? "Себе (" + MedicalClientState.zoneNameRu(zone) + ")"
			: "Бойцу (" + MedicalClientState.zoneNameRu(zone) + ")";
		gfx.centeredText(this.font, MedicalAssetRegistry.displayNameRu(itemId) + " — " + targetLabel, cx, 16, 0xFFEAF4EE);
		gfx.centeredText(
			this.font,
			String.format(Locale.ROOT, "Доза: %.2f мл  (остаток %.2f мл)", doseFrac, model.remainingUnits() / 100.0f),
			cx, 30, 0xFF8FD9A8
		);

		// Draggable plunger slider rail (0.25 / 0.50 / 0.75 / 1.00 ml)
		railW = 208;
		railH = 14;
		railX = cx - railW / 2;
		railY = this.height - 108;
		gfx.fill(railX, railY, railX + railW, railY + railH, 0xCC11181E);
		gfx.horizontalLine(railX, railX + railW - 1, railY, 0xFF475762);
		gfx.horizontalLine(railX, railX + railW - 1, railY + railH - 1, 0xFF475762);

		int availW = Math.round(railW * (model.remainingUnits() / 100.0f));
		int selW = Math.round(railW * doseFrac);
		gfx.fill(railX + 1, railY + 1, railX + Math.max(1, availW) - 1, railY + railH - 1, 0x552E4654);
		int doseCol = model.selectedDoseUnits() >= 100
			? MedicalCalloutRenderer.ACCENT_AMBER
			: MedicalCalloutRenderer.ACCENT_TACTICAL;
		gfx.fill(railX + 1, railY + 2, railX + Math.max(2, selW) - 1, railY + railH - 2, doseCol);
		// Clickable preset chips (0.25 / 0.50 / 0.75 / 1.00 ml)
		presetW = 48;
		presetH = 18;
		presetGap = 6;
		presetStartX = cx - (4 * presetW + 3 * presetGap) / 2;
		presetY = railY + railH + 6;
		for (int i = 0; i < 4; i++) {
			int units = (i + 1) * 25;
			int px = presetStartX + i * (presetW + presetGap);
			boolean allowed = units <= model.remainingUnits();
			boolean active = model.selectedDoseUnits() == units;
			boolean pHover = allowed && mx >= px && mx <= px + presetW && my >= presetY && my <= presetY + presetH;
			int pBg = !allowed ? 0x6610151A : (active ? 0xDD1F4730 : (pHover ? 0xCC1E2C36 : 0xAA12191F));
			int pBorder = !allowed ? 0xFF283036 : (active ? MedicalCalloutRenderer.ACCENT_TACTICAL : 0xFF4B5C66);
			drawRectButton(gfx, px, presetY, presetW, presetH, pBg, pBorder);
			gfx.centeredText(
				this.font,
				String.format(Locale.ROOT, "%.2f", units / 100.0f),
				px + presetW / 2, presetY + 5,
				!allowed ? 0xFF4B565E : (active ? 0xFFEFFFF4 : 0xFFB8C7D0)
			);
		}

		MedicalDetailedState det = Sector0ClientMod.worldState().localDetailedMedical().orElse(null);
		if (targetKind == MedicalClientState.TARGET_SELF && det != null) {
			float toxAdd = MedicalAssetRegistry.ID_MORPHINE_SYRINGE.equals(itemId)
				? doseFrac * 0.36f
				: doseFrac * 0.28f;
			float proj = Math.min(1.0f, det.toxicity01() + toxAdd);
			int rCol = proj >= 0.78f ? MedicalCalloutRenderer.ACCENT_CRIMSON : MedicalCalloutRenderer.ACCENT_TACTICAL;
			gfx.centeredText(this.font, String.format(Locale.ROOT, "Токсичность: %d%% %s", Math.round(proj * 100.0f), proj >= 0.78f ? "(ПЕРЕДОЗИРОВКА!)" : ""), cx, railY - 14, rCol);
		}

		// Bottom bar: [ВКОЛОТЬ] + [Отмена]
		injectBtnW = 148;
		injectBtnH = 26;
		cancelBtnW = 84;
		cancelBtnH = 26;
		int barGap = 8;
		injectBtnX = cx - (injectBtnW + barGap + cancelBtnW) / 2;
		injectBtnY = this.height - 50;
		cancelBtnX = injectBtnX + injectBtnW + barGap;
		cancelBtnY = injectBtnY;

		boolean canInject = model.selectedDoseUnits() > 0 && model.sessionId() > 0;
		boolean hover = mx >= injectBtnX && mx <= injectBtnX + injectBtnW && my >= injectBtnY && my <= injectBtnY + injectBtnH;
		int bg = canInject ? (hover ? 0xEE225436 : 0xDD1A3E28) : 0x99161C20;
		int border = canInject ? MedicalCalloutRenderer.ACCENT_TACTICAL : 0xFF3E4952;
		drawRectButton(gfx, injectBtnX, injectBtnY, injectBtnW, injectBtnH, bg, border);
		gfx.centeredText(this.font, "ВКОЛОТЬ", injectBtnX + injectBtnW / 2, injectBtnY + 9, canInject ? 0xFFF0FFF5 : 0xFF6B7780);

		boolean cancelHover = mx >= cancelBtnX && mx <= cancelBtnX + cancelBtnW && my >= cancelBtnY && my <= cancelBtnY + cancelBtnH;
		drawRectButton(gfx, cancelBtnX, cancelBtnY, cancelBtnW, cancelBtnH, cancelHover ? 0xDD273038 : 0xBB141A20, cancelHover ? 0xFF758792 : 0xFF435059);
		gfx.centeredText(this.font, "Отмена", cancelBtnX + cancelBtnW / 2, cancelBtnY + 9, cancelHover ? 0xFFF0F6FA : 0xFFB8C6CE);

		if (Sector0ClientMod.medicalHintProfile().shouldShowProcedureHint("syringe")) {
			gfx.centeredText(this.font, MedicalHintProfile.procedureStepHintRu("syringe"), cx, this.height - 15, MedicalCalloutRenderer.ACCENT_AMBER);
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
		if (isInsidePlungerHit(mx, my)) {
			dragging3DPlunger = true;
			dragStartMouseX = mx;
			dragStartDoseUnits = model.selectedDoseUnits();
			return true;
		}
		if (mx >= railX && mx <= railX + railW && my >= railY - 4 && my <= railY + railH + 4) {
			draggingRail = true;
			updateDoseFromMouseX(mx);
			return true;
		}
		for (int i = 0; i < 4; i++) {
			int px = presetStartX + i * (presetW + presetGap);
			if (mx >= px && mx <= px + presetW && my >= presetY && my <= presetY + presetH) {
				int units = (i + 1) * 25;
				if (units <= model.remainingUnits()) {
					applyDoseWithTick(units);
				}
				return true;
			}
		}
		if (mx >= injectBtnX && mx <= injectBtnX + injectBtnW && my >= injectBtnY && my <= injectBtnY + injectBtnH) {
			// Match server MIN_STEP_DWELL_QUICK_DRUG_S (0.25 s) so instant clicks are not rejected as StepTooFast.
			if (animTimeS >= 0.28f && model.commitInject()) {
				Sector0ClientMod.medicalHintProfile().recordProcedureCompleted("syringe");
				if (targetKind == MedicalClientState.TARGET_SELF) {
					// Self-inject audio fires at needle contact inside the 1P forearm choreography.
					Sector0ClientMod.medicalUseAnimController().triggerInject(itemId, model.selectedDoseUnits() / 100.0f);
				} else {
					MedicalAudioController.playTactileFx(MedicalAudioController.FX_SYRINGE_INJECT, 0.80f, 1.0f);
				}
				if (this.minecraft != null) {
					// Return straight to 1P view on self-inject so the player immediately sees the syringe plunge animation.
					this.minecraft.gui.setScreen(targetKind == MedicalClientState.TARGET_SELF ? null : returnScreen);
				}
				return true;
			}
		}
		if (mx >= cancelBtnX && mx <= cancelBtnX + cancelBtnW && my >= cancelBtnY && my <= cancelBtnY + cancelBtnH) {
			model.cancelIfUncommitted();
			if (this.minecraft != null) {
				this.minecraft.gui.setScreen(returnScreen);
			}
			return true;
		}
		return super.mouseClicked(event, isDoubleClick);
	}

	@Override
	public boolean mouseDragged(MouseButtonEvent event, double dragX, double dragY) {
		if (dragging3DPlunger) {
			float deltaFrac = (float) ((event.x() - dragStartMouseX) / Math.max(24.0f, plungerStrokePx));
			applyDoseWithTick(Math.round(dragStartDoseUnits + deltaFrac * 100.0f));
			return true;
		}
		if (draggingRail) {
			updateDoseFromMouseX(event.x());
			return true;
		}
		return super.mouseDragged(event, dragX, dragY);
	}

	@Override
	public boolean mouseReleased(MouseButtonEvent event) {
		draggingRail = false;
		dragging3DPlunger = false;
		return super.mouseReleased(event);
	}

	@Override
	public boolean mouseScrolled(double mouseX, double mouseY, double scrollX, double scrollY) {
		if (Math.abs(scrollY) > 1e-4) {
			applyDoseWithTick(model.selectedDoseUnits() + (scrollY > 0.0 ? 25 : -25));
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

	private boolean isInsidePlungerHit(double mx, double my) {
		if (lastPlungerHit == null) {
			return false;
		}
		return mx >= lastPlungerHit.minX() - 10.0 && mx <= lastPlungerHit.maxX() + 10.0
			&& my >= lastPlungerHit.minY() - 10.0 && my <= lastPlungerHit.maxY() + 10.0;
	}

	private void updateDoseFromMouseX(double mx) {
		float frac = (float) Math.clamp((mx - railX) / Math.max(1.0, railW), 0.0, 1.0);
		applyDoseWithTick(Math.round(frac * 100.0f));
	}

	private void applyDoseWithTick(int desiredUnits) {
		int prev = model.selectedDoseUnits();
		model.setDoseUnits(desiredUnits);
		if (model.selectedDoseUnits() != prev) {
			MedicalAudioController.playTactileFx(MedicalAudioController.FX_SYRINGE_DIAL, 0.55f, 1.0f);
		}
	}

	private static void drawRectButton(GuiGraphicsExtractor gfx, int x, int y, int w, int h, int bg, int border) {
		gfx.fill(x, y, x + w, y + h, bg);
		gfx.horizontalLine(x, x + w - 1, y, border);
		gfx.horizontalLine(x, x + w - 1, y + h - 1, border);
		gfx.verticalLine(x, y, y + h - 1, border);
		gfx.verticalLine(x + w - 1, y, y + h - 1, border);
	}
}

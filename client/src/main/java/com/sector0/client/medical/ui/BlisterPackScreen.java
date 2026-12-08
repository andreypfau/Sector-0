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
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.function.Consumer;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.network.chat.Component;

/**
 * Interactive 3D blister pack screen ({@code analgin_blister} / {@code charcoal_blister}):
 * click 1..3 intact cells to remember selection, inspect toxicity risk callout, then click
 * the bottom face-swallow button to pop &amp; swallow the selected pills.
 */
public final class BlisterPackScreen extends Screen {
	public static final int MAX_SELECTABLE_PILLS = 3;

	/**
	 * Pure unit-testable state machine for blister cell picking and face-button swallow commit.
	 */
	public static final class BlisterModel {
		private int sessionId;
		private final int itemSlot;
		private final String itemId;
		private final int totalCells;
		private final int availableMask;
		private int selectedMask;
		private boolean committed;
		private final Consumer<ClientMessage> sender;

		public BlisterModel(
			int sessionId,
			int itemSlot,
			String itemId,
			int availableMask,
			Consumer<ClientMessage> sender
		) {
			this.sessionId = sessionId;
			this.itemSlot = itemSlot;
			this.itemId = Objects.requireNonNull(itemId, "itemId");
			this.totalCells = MedicalAssetRegistry.ID_ANALGIN_BLISTER.equals(itemId) ? 6 : 4;
			int validBits = (1 << totalCells) - 1;
			this.availableMask = availableMask & validBits;
			this.sender = Objects.requireNonNull(sender, "sender");
		}

		public void setSessionId(int sessionId) {
			this.sessionId = sessionId;
		}

		public int sessionId() {
			return sessionId;
		}

		public int totalCells() {
			return totalCells;
		}

		public boolean isCellAvailable(int idx) {
			return idx >= 0 && idx < totalCells && ((availableMask & (1 << idx)) != 0);
		}

		public boolean isCellSelected(int idx) {
			return idx >= 0 && idx < totalCells && ((selectedMask & (1 << idx)) != 0);
		}

		public int selectedCount() {
			return Integer.bitCount(selectedMask);
		}

		public boolean toggleCell(int idx) {
			if (!isCellAvailable(idx) || committed) {
				return false;
			}
			int bit = 1 << idx;
			if ((selectedMask & bit) != 0) {
				selectedMask &= ~bit;
				return true;
			}
			if (selectedCount() >= MAX_SELECTABLE_PILLS) {
				return false;
			}
			selectedMask |= bit;
			return true;
		}

		public boolean commitSwallowOnFaceClick() {
			int count = selectedCount();
			if (committed || count <= 0 || sessionId <= 0) {
				return false;
			}
			committed = true;
			// High bit 0x80 tells server to pop the exact 6-bit cell bitmask selected by the player.
			int encodedMask = 0x80 | (selectedMask & 0x3F);
			sender.accept(new MedicalActionCommit(
				sessionId,
				MedicalClientState.STEP_BLISTER_TAKE,
				1,
				encodedMask,
				BodyZone.HEAD,
				0
			));
			return true;
		}

		public void cancelIfUncommitted() {
			if (!committed && sessionId > 0) {
				sender.accept(new MedicalSessionRequest(
					MedicalClientState.REQ_CANCEL_PROCEDURE,
					MedicalClientState.TARGET_SELF,
					0,
					BodyZone.HEAD,
					0,
					itemSlot,
					itemId
				));
			}
		}

		public String itemId() {
			return itemId;
		}
	}

	private final BlisterModel model;
	private final int itemSlot;
	private final String itemId;
	private final Screen returnScreen;
	private float animTimeS;
	private boolean sessionRequested;
	private int faceBtnX, faceBtnY, faceBtnW, faceBtnH;

	public BlisterPackScreen(int itemSlot, String itemId, int availableMask) {
		this(itemSlot, itemId, availableMask, null);
	}

	public BlisterPackScreen(int itemSlot, String itemId, int availableMask, Screen returnScreen) {
		super(Component.literal(MedicalAssetRegistry.displayNameRu(itemId)));
		this.itemSlot = itemSlot;
		this.itemId = Objects.requireNonNull(itemId, "itemId");
		this.returnScreen = returnScreen;
		this.model = new BlisterModel(0, itemSlot, itemId, availableMask, Sector0Network::send);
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
				MedicalClientState.TARGET_SELF,
				0,
				BodyZone.HEAD,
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
		int cy = this.height / 2 - 12;
		int pipW = Math.min(320, this.width - 40);
		int pipH = Math.min(220, this.height - 110);
		int x0 = cx - pipW / 2;
		int y0 = cy - pipH / 2;
		int x1 = x0 + pipW;
		int y1 = y0 + pipH;

		// 3D blister model rendered in center PiP
		var assets = Sector0ClientMod.medicalAssetRegistry().tryGetByItemId(itemId).orElse(null);
		if (assets != null) {
			float scale = MedicalInspectionPipRenderer.computeStandaloneItemScale(assets.geo(), pipH);
			BodyViewPose pose = new BodyViewPose(-8.0f + (float) Math.sin(animTimeS * 1.4f) * 4.0f, 18.0f, null, 0.0f, false, 0, false);
			gfx.guiRenderState.addPicturesInPictureState(new MedicalPipState(
				pose, null, List.of(), null, 0, null, 0.0f,
				itemId, Map.of(), animTimeS, x0, y0, x1, y1, scale, null
			));
		}

		// Header card
		gfx.centeredText(this.font, MedicalAssetRegistry.displayNameRu(itemId), cx, 18, 0xFFEAF4EE);
		gfx.centeredText(this.font, "Нажмите на таблетки (1–3 шт.), затем нажмите иконку лица внизу", cx, 32, 0xFF9EB0BA);

		// Interactive blister cell grid
		int cols = model.totalCells() == 6 ? 3 : 2;
		int rows = 2;
		int cellW = 40;
		int cellH = 26;
		int gap = 8;
		int gridW = cols * cellW + (cols - 1) * gap;
		int gridH = rows * cellH + (rows - 1) * gap;
		int gx0 = cx - gridW / 2;
		int gy0 = cy - gridH / 2 + 12;
		int mx = gfx.mouseX();
		int my = gfx.mouseY();
		for (int i = 0; i < model.totalCells(); i++) {
			int col = i % cols;
			int row = i / cols;
			int bx = gx0 + col * (cellW + gap);
			int by = gy0 + row * (cellH + gap);
			boolean avail = model.isCellAvailable(i);
			boolean sel = model.isCellSelected(i);
			boolean hover = mx >= bx && mx <= bx + cellW && my >= by && my <= by + cellH;
			int bg = !avail ? 0x66101418 : (sel ? 0xDD274A34 : (hover ? 0xCC1E2C36 : 0xAA131A20));
			int border = !avail ? 0xFF2A3238 : (sel ? MedicalCalloutRenderer.ACCENT_TACTICAL : 0xFF556670);
			gfx.fill(bx, by, bx + cellW, by + cellH, bg);
			gfx.horizontalLine(bx, bx + cellW - 1, by, border);
			gfx.horizontalLine(bx, bx + cellW - 1, by + cellH - 1, border);
			gfx.verticalLine(bx, by, by + cellH - 1, border);
			gfx.verticalLine(bx + cellW - 1, by, by + cellH - 1, border);
			String txt = !avail ? "—" : (sel ? "● " + (i + 1) : "○ " + (i + 1));
			gfx.centeredText(this.font, txt, bx + cellW / 2, by + 9, !avail ? 0xFF4D5860 : (sel ? 0xFFEFFFF4 : 0xFFC5D0D6));
		}

		// Risk band indicator for analgin toxicity
		MedicalDetailedState det = Sector0ClientMod.worldState().localDetailedMedical().orElse(null);
		float curTox = det != null ? det.toxicity01() : 0.0f;
		float projectedTox = MedicalAssetRegistry.ID_ANALGIN_BLISTER.equals(itemId)
			? Math.min(1.0f, curTox + model.selectedCount() * 0.14f)
			: Math.max(0.0f, curTox - model.selectedCount() * 0.35f);
		int riskCol = projectedTox >= 0.78f
			? MedicalCalloutRenderer.ACCENT_CRIMSON
			: (projectedTox >= 0.50f ? MedicalCalloutRenderer.ACCENT_AMBER : MedicalCalloutRenderer.ACCENT_TACTICAL);
		String riskTxt = MedicalAssetRegistry.ID_CHARCOAL_BLISTER.equals(itemId)
			? String.format(java.util.Locale.ROOT, "Токсичность после приёма: %d%%", Math.round(projectedTox * 100.0f))
			: String.format(java.util.Locale.ROOT, "Прогноз токсичности: %d%% %s",
				Math.round(projectedTox * 100.0f), projectedTox >= 0.78f ? "(РИСК РВОТЫ!)" : "");
		gfx.centeredText(this.font, riskTxt, cx, gy0 + gridH + 14, riskCol);

		// Bottom face-swallow button (as explicitly requested by the user!)
		faceBtnW = 148;
		faceBtnH = 34;
		faceBtnX = cx - faceBtnW / 2;
		faceBtnY = this.height - 62;
		boolean canSwallow = model.selectedCount() > 0 && model.sessionId() > 0;
		boolean faceHover = mx >= faceBtnX && mx <= faceBtnX + faceBtnW && my >= faceBtnY && my <= faceBtnY + faceBtnH;
		int fBg = canSwallow ? (faceHover ? 0xEE224E33 : 0xDD183825) : 0x99151B20;
		int fBorder = canSwallow ? MedicalCalloutRenderer.ACCENT_TACTICAL : 0xFF3A444C;
		gfx.fill(faceBtnX, faceBtnY, faceBtnX + faceBtnW, faceBtnY + faceBtnH, fBg);
		gfx.horizontalLine(faceBtnX, faceBtnX + faceBtnW - 1, faceBtnY, fBorder);
		gfx.horizontalLine(faceBtnX, faceBtnX + faceBtnW - 1, faceBtnY + faceBtnH - 1, fBorder);
		gfx.verticalLine(faceBtnX, faceBtnY, faceBtnY + faceBtnH - 1, fBorder);
		gfx.verticalLine(faceBtnX + faceBtnW - 1, faceBtnY, faceBtnY + faceBtnH - 1, fBorder);
		// Minimalist pixel-art silhouette face icon on the left side of the button
		int ix = faceBtnX + 12;
		int iy = faceBtnY + 7;
		int iconCol = canSwallow ? 0xFFE9F8EE : 0xFF6B7880;
		gfx.fill(ix + 2, iy, ix + 14, iy + 18, iconCol);
		gfx.fill(ix + 4, iy + 5, ix + 6, iy + 7, 0xFF10181D);
		gfx.fill(ix + 10, iy + 5, ix + 12, iy + 7, 0xFF10181D);
		gfx.fill(ix + 5, iy + 12, ix + 11, iy + 15, canSwallow ? MedicalCalloutRenderer.ACCENT_TACTICAL : 0xFF10181D);
		String btnText = model.selectedCount() > 0
			? "Принять (" + model.selectedCount() + " шт.)"
			: "Выберите таблетки";
		gfx.text(this.font, btnText, faceBtnX + 34, faceBtnY + 13, iconCol, false);

		if (Sector0ClientMod.medicalHintProfile().shouldShowProcedureHint("blister")) {
			MedicalCalloutRenderer.renderAnchoredBubble(
				gfx, this.font, faceBtnX + faceBtnW / 2, faceBtnY - 4,
				"Подсказка", List.of(MedicalHintProfile.procedureStepHintRu("blister")),
				MedicalCalloutRenderer.ACCENT_AMBER, this.width, this.height
			);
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
		int cx = this.width / 2;
		int cy = this.height / 2 - 12;
		int cols = model.totalCells() == 6 ? 3 : 2;
		int cellW = 40;
		int cellH = 26;
		int gap = 8;
		int gridW = cols * cellW + (cols - 1) * gap;
		int gridH = 2 * cellH + gap;
		int gx0 = cx - gridW / 2;
		int gy0 = cy - gridH / 2 + 12;
		for (int i = 0; i < model.totalCells(); i++) {
			int bx = gx0 + (i % cols) * (cellW + gap);
			int by = gy0 + (i / cols) * (cellH + gap);
			if (mx >= bx && mx <= bx + cellW && my >= by && my <= by + cellH) {
				if (model.toggleCell(i)) {
					MedicalAudioController.playTactileFx(MedicalAudioController.FX_BLISTER_POP, 0.65f, 1.0f);
				}
				return true;
			}
		}
		if (mx >= faceBtnX && mx <= faceBtnX + faceBtnW && my >= faceBtnY && my <= faceBtnY + faceBtnH) {
			if (model.commitSwallowOnFaceClick()) {
				MedicalAudioController.playTactileFx(MedicalAudioController.FX_PILL_SWALLOW, 0.78f, 1.0f);
				Sector0ClientMod.medicalHintProfile().recordProcedureCompleted("blister");
				Sector0ClientMod.medicalUseAnimController().triggerPills(itemId);
				if (this.minecraft != null) {
					this.minecraft.gui.setScreen(null);
				}
				return true;
			}
		}
		return super.mouseClicked(event, isDoubleClick);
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
}

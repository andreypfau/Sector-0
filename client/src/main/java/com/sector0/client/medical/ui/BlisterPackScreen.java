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
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Set;
import java.util.function.Consumer;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.network.chat.Component;
import net.minecraft.world.item.ItemStack;

/**
 * Interactive 3D blister pack screen ({@code analgin_blister} / {@code charcoal_blister}):
 * click 1..3 intact cells to remember selection, inspect toxicity risk callout, then click
 * the bottom face-swallow button to pop &amp; swallow the selected pills.
 */
public final class BlisterPackScreen extends Screen {
	public static final int MAX_SELECTABLE_PILLS = 3;
	public static final float BLISTER_VIEW_YAW_DEG = -5.0f;
	public static final float BLISTER_VIEW_PITCH_DEG = 72.0f;

	/**
	 * Pure unit-testable state machine for blister cell picking and face-button swallow commit.
	 */
	public static final class BlisterModel {
		private int sessionId;
		private final int itemSlot;
		private final String itemId;
		private final int totalCells;
		private int availableMask;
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

		public int availableMask() {
			return availableMask;
		}

		public int selectedMask() {
			return selectedMask;
		}

		/** Updates live available cells from authoritative inventory sync and drops stale selection bits. */
		public void syncAvailableMask(int freshMask) {
			int validBits = (1 << totalCells) - 1;
			this.availableMask = freshMask & validBits;
			this.selectedMask &= this.availableMask;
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

	/**
	 * Builds consumed-cell bone motions for any blister pack given its live available bitmask:
	 * consumed pills vanish ({@code scale = 0}), domes crush ({@code scaleY = 0.45}), foil peels ({@code 120°}).
	 */
	public static Map<String, BoneMotion> buildConsumedBlisterBoneMotions(String itemId, int availableMask) {
		int totalCells = MedicalAssetRegistry.ID_ANALGIN_BLISTER.equals(itemId) ? 6
			: (MedicalAssetRegistry.ID_CHARCOAL_BLISTER.equals(itemId) ? 4 : 0);
		if (totalCells == 0) {
			return Map.of();
		}
		Map<String, BoneMotion> out = new LinkedHashMap<>();
		for (int i = 0; i < totalCells; i++) {
			if ((availableMask & (1 << i)) == 0) {
				int n = i + 1;
				out.put("pill_" + n, BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f));
				out.put("dome_" + n, BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 1.0f, 0.45f, 1.0f));
				out.put("foil_tear_" + n, new BoneMotion(0.0f, 0.0f, 0.0f, (float) Math.toRadians(120.0f), 0.0f, 0.0f));
			}
		}
		return out;
	}

	/**
	 * Builds per-cell 3D blister motions: consumed pills vanish with crushed domes and peeled foil;
	 * selected pills pop up out of their domes and vanish into the hand; hovered available pills lift slightly.
	 */
	public static Map<String, BoneMotion> buildBlisterBoneMotions(
		BlisterModel model,
		int hoveredCellIdx,
		float[] popAnim01
	) {
		if (model == null) {
			return Map.of();
		}
		Map<String, BoneMotion> out = new LinkedHashMap<>();
		for (int i = 0; i < model.totalCells(); i++) {
			int n = i + 1;
			if (!model.isCellAvailable(i)) {
				out.put("pill_" + n, BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f));
				out.put("dome_" + n, BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 1.0f, 0.45f, 1.0f));
				out.put("foil_tear_" + n, new BoneMotion(0.0f, 0.0f, 0.0f, (float) Math.toRadians(120.0f), 0.0f, 0.0f));
				continue;
			}
			float rawPop = (popAnim01 != null && i < popAnim01.length)
				? Math.clamp(popAnim01[i], 0.0f, 1.0f)
				: (model.isCellSelected(i) ? 1.0f : 0.0f);
			if (rawPop > 0.001f) {
				if (rawPop >= 0.99f) {
					out.put("pill_" + n, BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f));
					out.put("dome_" + n, BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 1.0f, 0.45f, 1.0f));
					out.put("foil_tear_" + n, new BoneMotion(0.0f, 0.0f, 0.0f, (float) Math.toRadians(120.0f), 0.0f, 0.0f));
				} else if (rawPop < 0.55f) {
					float p = rawPop / 0.55f;
					float ease = 1.0f - (1.0f - p) * (1.0f - p);
					float sc = 1.0f + 0.08f * ease;
					out.put("pill_" + n, new BoneMotion(
						0.0f, 0.52f * ease, 0.0f,
						(float) Math.toRadians(-14.0f * ease), 0.0f, (float) Math.toRadians(8.0f * ease),
						sc, sc, sc
					));
					out.put("dome_" + n, BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 1.0f, 1.0f - 0.35f * ease, 1.0f));
					out.put("foil_tear_" + n, new BoneMotion(0.0f, 0.0f, 0.0f, (float) Math.toRadians(85.0f * ease), 0.0f, 0.0f));
				} else {
					float q = (rawPop - 0.55f) / 0.45f;
					float sc = Math.max(0.0f, 1.0f - q) * 1.08f;
					out.put("pill_" + n, new BoneMotion(
						0.0f, 0.52f + 0.36f * q, 0.0f,
						(float) Math.toRadians(-14.0f - 18.0f * q), 0.0f, (float) Math.toRadians(8.0f + 12.0f * q),
						sc, sc, sc
					));
					out.put("dome_" + n, BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 1.0f, 0.65f - 0.20f * q, 1.0f));
					out.put("foil_tear_" + n, new BoneMotion(0.0f, 0.0f, 0.0f, (float) Math.toRadians(85.0f + 35.0f * q), 0.0f, 0.0f));
				}
			} else if (i == hoveredCellIdx) {
				out.put("pill_" + n, BoneMotion.ofTranslateScale(0.0f, 0.08f, 0.0f, 1.06f, 1.06f, 1.06f));
			}
		}
		return out;
	}

	public static Set<String> blisterCellBoneNames(int totalCells) {
		Set<String> names = new HashSet<>(totalCells * 2);
		for (int i = 1; i <= totalCells; i++) {
			names.add("dome_" + i);
			names.add("pill_" + i);
		}
		return names;
	}

	private final BlisterModel model;
	private final int itemSlot;
	private final String itemId;
	private final Screen returnScreen;
	private final float[] cellPopAnim;
	private final float[][] projectedCellRects;
	private final boolean[] projectedCellValid;
	private int hoveredCellIdx = -1;
	private float animTimeS;
	private boolean sessionRequested;
	private int takeBtnX, takeBtnY, takeBtnW, takeBtnH;
	private int cancelBtnX, cancelBtnY, cancelBtnW, cancelBtnH;

	public BlisterPackScreen(int itemSlot, String itemId, int availableMask) {
		this(itemSlot, itemId, availableMask, null);
	}

	public BlisterPackScreen(int itemSlot, String itemId, int availableMask, Screen returnScreen) {
		super(Component.literal(MedicalAssetRegistry.displayNameRu(itemId)));
		this.itemSlot = itemSlot;
		this.itemId = Objects.requireNonNull(itemId, "itemId");
		this.returnScreen = returnScreen;
		this.model = new BlisterModel(0, itemSlot, itemId, availableMask, Sector0Network::send);
		this.cellPopAnim = new float[this.model.totalCells()];
		this.projectedCellRects = new float[this.model.totalCells()][4];
		this.projectedCellValid = new boolean[this.model.totalCells()];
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
		for (int i = 0; i < cellPopAnim.length; i++) {
			float target = model.isCellSelected(i) ? 1.0f : 0.0f;
			cellPopAnim[i] = Math.clamp(cellPopAnim[i] + (target > cellPopAnim[i] ? 0.34f : -0.34f), 0.0f, 1.0f);
			if (Math.abs(target - cellPopAnim[i]) < 0.02f) {
				cellPopAnim[i] = target;
			}
		}
		if (this.minecraft != null && this.minecraft.player != null) {
			ItemStack slotStack = this.minecraft.player.getInventory().getItem(itemSlot);
			int liveMask = Sector0ClientMod.medicalClientState().resolveBlisterMask(
				itemSlot, slotStack, System.currentTimeMillis()
			);
			model.syncAvailableMask(liveMask);
		}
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
		int pipW = Math.min(420, Math.max(180, this.width - 48));
		int pipH = Math.min(264, Math.max(136, this.height - 136));
		int x0 = cx - pipW / 2;
		int y0 = Math.max(44, (this.height - 86 - pipH) / 2 + 22);
		int x1 = x0 + pipW;
		int y1 = y0 + pipH;
		int mx = gfx.mouseX();
		int my = gfx.mouseY();

		MedicalModelAssets assets = Sector0ClientMod.medicalAssetRegistry().tryGetByItemId(itemId).orElse(null);
		if (assets != null) {
			// Project current cell hitboxes first to detect hover cleanly, then render with hover lift.
			Map<String, BoneMotion> probeMotions = buildBlisterBoneMotions(model, hoveredCellIdx, cellPopAnim);
			refreshProjectedCellRects(assets, probeMotions, x0, y0, pipW, pipH);
			hoveredCellIdx = pickProjectedCellAt(mx, my);

			Map<String, BoneMotion> motions = buildBlisterBoneMotions(model, hoveredCellIdx, cellPopAnim);
			refreshProjectedCellRects(assets, motions, x0, y0, pipW, pipH);
			float scale = MedicalInspectionPipRenderer.computeStandaloneItemScale(
				assets.geo(), assets.unitsPerMeter(), BLISTER_VIEW_YAW_DEG, BLISTER_VIEW_PITCH_DEG, pipW, pipH
			);
			BodyViewPose pose = new BodyViewPose(BLISTER_VIEW_YAW_DEG, BLISTER_VIEW_PITCH_DEG, null, 0.0f, false, 0, false);
			gfx.guiRenderState.addPicturesInPictureState(new MedicalPipState(
				pose, null, List.of(), null, 0, null, 0.0f,
				itemId, motions, animTimeS, x0, y0, x1, y1, scale, null
			));
		}

		// Minimal header
		gfx.centeredText(this.font, MedicalAssetRegistry.displayNameRu(itemId), cx, 16, 0xFFEAF4EE);
		gfx.centeredText(this.font, "Нажмите на таблетки прямо на блистере (1–3 шт.)", cx, 30, 0xFF9EB0BA);

		// Subtle 3D pill highlight rings only on hovered / selected pills (no flat 2D grid buttons!)
		for (int i = 0; i < model.totalCells(); i++) {
			if (!projectedCellValid[i]) {
				continue;
			}
			boolean avail = model.isCellAvailable(i);
			boolean sel = model.isCellSelected(i);
			boolean hover = i == hoveredCellIdx;
			if (!sel && !(hover && avail)) {
				continue;
			}
			int rx0 = Math.round(projectedCellRects[i][0]) - 3;
			int ry0 = Math.round(projectedCellRects[i][1]) - 3;
			int rx1 = Math.round(projectedCellRects[i][2]) + 3;
			int ry1 = Math.round(projectedCellRects[i][3]) + 3;
			int ringCol = sel
				? (hover ? 0xFFA6F7B0 : MedicalCalloutRenderer.ACCENT_TACTICAL)
				: 0xCCDAEBF2;
			int subtleCol = (ringCol & 0x00FFFFFF) | 0x55000000;
			drawPillHighlightRing(gfx, rx0, ry0, rx1, ry1, ringCol, subtleCol);
		}

		// Subtle hover status label beneath 3D blister
		if (hoveredCellIdx >= 0 && hoveredCellIdx < model.totalCells()) {
			int pillNum = hoveredCellIdx + 1;
			String hoverTxt;
			int hoverCol;
			if (!model.isCellAvailable(hoveredCellIdx)) {
				hoverTxt = "Ячейка #" + pillNum + " — пуста";
				hoverCol = 0xFF7B8992;
			} else if (model.isCellSelected(hoveredCellIdx)) {
				hoverTxt = "Таблетка #" + pillNum + " — выбрана (клик — отменить)";
				hoverCol = MedicalCalloutRenderer.ACCENT_TACTICAL;
			} else if (model.selectedCount() >= MAX_SELECTABLE_PILLS) {
				hoverTxt = "Выбрано максимум (" + MAX_SELECTABLE_PILLS + " шт.)";
				hoverCol = MedicalCalloutRenderer.ACCENT_AMBER;
			} else {
				hoverTxt = "Таблетка #" + pillNum + " — нажмите, чтобы вынуть";
				hoverCol = 0xFFD9E6EC;
			}
			gfx.centeredText(this.font, hoverTxt, cx, Math.min(y1 + 4, this.height - 78), hoverCol);
		}

		// Risk band indicator for analgin / charcoal toxicity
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
		gfx.centeredText(this.font, riskTxt, cx, this.height - 62, riskCol);

		// Compact bottom action bar: [Принять выбранные (N)] + [Отмена]
		takeBtnW = 186;
		takeBtnH = 28;
		cancelBtnW = 84;
		cancelBtnH = 28;
		int barGap = 8;
		int totalBarW = takeBtnW + barGap + cancelBtnW;
		takeBtnX = cx - totalBarW / 2;
		takeBtnY = this.height - 46;
		cancelBtnX = takeBtnX + takeBtnW + barGap;
		cancelBtnY = takeBtnY;

		boolean canSwallow = model.selectedCount() > 0 && model.sessionId() > 0;
		boolean takeHover = mx >= takeBtnX && mx <= takeBtnX + takeBtnW && my >= takeBtnY && my <= takeBtnY + takeBtnH;
		int fBg = canSwallow ? (takeHover ? 0xEE224E33 : 0xDD183825) : 0x99151B20;
		int fBorder = canSwallow ? MedicalCalloutRenderer.ACCENT_TACTICAL : 0xFF3A444C;
		drawActionButton(gfx, takeBtnX, takeBtnY, takeBtnW, takeBtnH, fBg, fBorder);
		String btnText = "Принять выбранные (" + model.selectedCount() + ")";
		gfx.centeredText(this.font, btnText, takeBtnX + takeBtnW / 2, takeBtnY + 10, canSwallow ? 0xFFE9F8EE : 0xFF6B7880);

		boolean cancelHover = mx >= cancelBtnX && mx <= cancelBtnX + cancelBtnW && my >= cancelBtnY && my <= cancelBtnY + cancelBtnH;
		drawActionButton(gfx, cancelBtnX, cancelBtnY, cancelBtnW, cancelBtnH, cancelHover ? 0xDD273038 : 0xBB141A20, cancelHover ? 0xFF758792 : 0xFF435059);
		gfx.centeredText(this.font, "Отмена", cancelBtnX + cancelBtnW / 2, cancelBtnY + 10, cancelHover ? 0xFFF0F6FA : 0xFFB8C6CE);

		if (Sector0ClientMod.medicalHintProfile().shouldShowProcedureHint("blister")) {
			gfx.centeredText(this.font, MedicalHintProfile.procedureStepHintRu("blister"), cx, this.height - 13, MedicalCalloutRenderer.ACCENT_AMBER);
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

		int hitCell = pickProjectedCellAt(mx, my);
		if (hitCell >= 0) {
			if (model.toggleCell(hitCell)) {
				MedicalAudioController.playTactileFx(MedicalAudioController.FX_BLISTER_POP, 0.72f, model.isCellSelected(hitCell) ? 1.06f : 0.90f);
			}
			return true;
		}
		if (mx >= takeBtnX && mx <= takeBtnX + takeBtnW && my >= takeBtnY && my <= takeBtnY + takeBtnH) {
			int poppedMask = model.selectedMask();
			int remainingMask = model.availableMask() & ~poppedMask;
			if (model.commitSwallowOnFaceClick()) {
				int stackCount = (this.minecraft != null && this.minecraft.player != null)
					? this.minecraft.player.getInventory().getItem(itemSlot).getCount()
					: 1;
				Sector0ClientMod.medicalClientState().recordOptimisticBlisterMask(
					itemSlot, itemId, remainingMask, stackCount, System.currentTimeMillis()
				);
				MedicalAudioController.playTactileFx(MedicalAudioController.FX_PILL_SWALLOW, 0.78f, 1.0f);
				Sector0ClientMod.medicalHintProfile().recordProcedureCompleted("blister");
				Sector0ClientMod.medicalUseAnimController().triggerPills(itemId, poppedMask, remainingMask);
				if (this.minecraft != null) {
					this.minecraft.gui.setScreen(null);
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

	private void refreshProjectedCellRects(
		MedicalModelAssets assets,
		Map<String, BoneMotion> motions,
		int pipX,
		int pipY,
		int pipW,
		int pipH
	) {
		for (int i = 0; i < projectedCellValid.length; i++) {
			projectedCellValid[i] = false;
			projectedCellRects[i][0] = Float.POSITIVE_INFINITY;
			projectedCellRects[i][1] = Float.POSITIVE_INFINITY;
			projectedCellRects[i][2] = Float.NEGATIVE_INFINITY;
			projectedCellRects[i][3] = Float.NEGATIVE_INFINITY;
		}
		List<ProjectedBoneHit> hits = MedicalInspectionPipRenderer.projectStandaloneBoneHitboxes(
			assets, BLISTER_VIEW_YAW_DEG, BLISTER_VIEW_PITCH_DEG, motions,
			pipX, pipY, pipW, pipH, blisterCellBoneNames(model.totalCells())
		);
		for (ProjectedBoneHit hit : hits) {
			int idx = parseCellIndexFromBoneName(hit.boneName());
			if (idx < 0 || idx >= projectedCellValid.length) {
				continue;
			}
			projectedCellRects[idx][0] = Math.min(projectedCellRects[idx][0], hit.minX());
			projectedCellRects[idx][1] = Math.min(projectedCellRects[idx][1], hit.minY());
			projectedCellRects[idx][2] = Math.max(projectedCellRects[idx][2], hit.maxX());
			projectedCellRects[idx][3] = Math.max(projectedCellRects[idx][3], hit.maxY());
			projectedCellValid[idx] = true;
		}
	}

	private int pickProjectedCellAt(double mx, double my) {
		int best = -1;
		double bestDistSq = Double.POSITIVE_INFINITY;
		for (int i = 0; i < projectedCellValid.length; i++) {
			if (!projectedCellValid[i]) {
				continue;
			}
			float x0 = projectedCellRects[i][0] - 2.0f;
			float y0 = projectedCellRects[i][1] - 2.0f;
			float x1 = projectedCellRects[i][2] + 2.0f;
			float y1 = projectedCellRects[i][3] + 2.0f;
			if (mx >= x0 && mx <= x1 && my >= y0 && my <= y1) {
				double cx = (x0 + x1) * 0.5;
				double cy = (y0 + y1) * 0.5;
				double dSq = (mx - cx) * (mx - cx) + (my - cy) * (my - cy);
				if (dSq < bestDistSq) {
					bestDistSq = dSq;
					best = i;
				}
			}
		}
		return best;
	}

	private static int parseCellIndexFromBoneName(String name) {
		if (name == null) {
			return -1;
		}
		int us = name.lastIndexOf('_');
		if (us < 0 || us + 1 >= name.length()) {
			return -1;
		}
		try {
			return Integer.parseInt(name.substring(us + 1)) - 1;
		} catch (NumberFormatException ignored) {
			return -1;
		}
	}

	private static void drawPillHighlightRing(
		GuiGraphicsExtractor gfx,
		int x0,
		int y0,
		int x1,
		int y1,
		int cornerCol,
		int edgeCol
	) {
		int len = Math.max(5, Math.min(10, Math.min(x1 - x0, y1 - y0) / 3));
		gfx.horizontalLine(x0 + 1, x1 - 1, y0, edgeCol);
		gfx.horizontalLine(x0 + 1, x1 - 1, y1, edgeCol);
		gfx.verticalLine(x0, y0 + 1, y1 - 1, edgeCol);
		gfx.verticalLine(x1, y0 + 1, y1 - 1, edgeCol);
		// Crisp corner brackets
		gfx.horizontalLine(x0, x0 + len, y0, cornerCol);
		gfx.verticalLine(x0, y0, y0 + len, cornerCol);
		gfx.horizontalLine(x1 - len, x1, y0, cornerCol);
		gfx.verticalLine(x1, y0, y0 + len, cornerCol);
		gfx.horizontalLine(x0, x0 + len, y1, cornerCol);
		gfx.verticalLine(x0, y1 - len, y1, cornerCol);
		gfx.horizontalLine(x1 - len, x1, y1, cornerCol);
		gfx.verticalLine(x1, y1 - len, y1, cornerCol);
	}

	private static void drawActionButton(GuiGraphicsExtractor gfx, int x, int y, int w, int h, int bg, int border) {
		gfx.fill(x, y, x + w, y + h, bg);
		gfx.horizontalLine(x, x + w - 1, y, border);
		gfx.horizontalLine(x, x + w - 1, y + h - 1, border);
		gfx.verticalLine(x, y, y + h - 1, border);
		gfx.verticalLine(x + w - 1, y, y + h - 1, border);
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

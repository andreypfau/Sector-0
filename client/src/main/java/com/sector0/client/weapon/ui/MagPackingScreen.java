package com.sector0.client.weapon.ui;

import com.mojang.blaze3d.platform.cursor.CursorTypes;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MagPackAction;
import com.sector0.client.protocol.Sector0Messages.MagPackSessionSync;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit;
import com.sector0.client.weapon.WeaponAssetRegistry;
import com.sector0.client.weapon.WeaponClientState;
import com.sector0.client.weapon.WeaponSpecLoader.AmmoDef;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponCatalog;
import com.sector0.client.weapon.ui.MagPackingPipRenderer.LayoutZones;
import com.sector0.client.weapon.ui.MagPackingPipRenderer.MagPackPipState;
import java.util.ArrayList;
import java.util.List;
import java.util.Objects;
import java.util.function.Consumer;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.client.resources.sounds.SimpleSoundInstance;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.sounds.SoundEvent;
import net.minecraft.world.entity.player.Inventory;
import net.minecraft.world.item.ItemStack;

/**
 * Minimalist, non-pausing fullscreen 3D magazine-packing workspace ({@code isPauseScreen() == false})
 * matching the unified Sector-0 diegetic UI style (single-layer dark dim backdrop, zero side walls,
 * exact 3D-projected hitboxes, spring-pendulum held cartridge, drag-to-feed / hold-to-feed / click-to-feed
 * and RMB unload).
 */
public final class MagPackingScreen extends Screen {
	private static final SoundEvent SFX_AMMO_BOX_OPEN = SoundEvent.createVariableRangeEvent(
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "weapon.ammo_box_open")
	);
	private static final SoundEvent SFX_MAG_LOAD_CLICK = SoundEvent.createVariableRangeEvent(
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "weapon.mag_load_click")
	);

	private static final float BG_DIM_MAX_ALPHA = 0.56f;
	private static final float OPEN_DURATION_S = 0.20f;
	private static final double DRAG_THRESHOLD_PX = 14.0;
	private static final int ACCENT_TACTICAL = 0xFF6BBF73;
	private static final int ACCENT_AMBER = 0xFFE5B44B;
	private static final int ACCENT_CRIMSON = 0xFFE05252;

	public record BoxOption(int invSlot, String boxId, int ammoId, int count, int capacity) {
	}

	/**
	 * Pure, deterministic interaction state machine for magazine packing/unpacking — unit-tested
	 * directly without requiring a live Minecraft window.
	 */
	public static final class Controller {
		public static final long MIN_SERVER_STEP_MS = 320L;
		public static final float CONTINUOUS_FEED_INTERVAL_S = 0.36f;
		public static final float LID_OPEN_DURATION_S = 0.36f;
		public static final float ROUND_SEAT_DURATION_S = 0.24f;

		private final Consumer<ClientMessage> sender;
		private int magSlot;
		private int boxSlot;
		private String magId;
		private int magCap;
		private byte[] magRounds;
		private String boxId;
		private int boxAmmoId;
		private int boxCount;
		private int boxCap;

		private boolean lidOpen;
		private float lidOpenProgress01;
		private boolean holdingCartridge;
		private int heldAmmoId;
		private boolean lmbHeldOnBox;
		private boolean rmbHeldOnMag;
		private float holdFeedAccumS;
		private float holdUnloadAccumS;
		private long lastStepSentMs = -10_000L;

		private boolean seatingActive;
		private float seatingProgress01;
		private int seatingAmmoId;
		private float followerDepress01;

		public Controller(
			Consumer<ClientMessage> sender,
			int magSlot,
			String magId,
			int magCap,
			byte[] initialMagRounds,
			int boxSlot,
			String boxId,
			int boxAmmoId,
			int boxCount,
			int boxCap
		) {
			this.sender = Objects.requireNonNull(sender, "sender");
			this.magSlot = Math.max(0, magSlot);
			this.magId = magId == null ? "" : magId;
			this.magCap = Math.max(1, magCap);
			this.magRounds = initialMagRounds == null ? new byte[0] : initialMagRounds.clone();
			this.boxSlot = boxSlot;
			this.boxId = boxId == null ? "" : boxId;
			this.boxAmmoId = Math.max(0, boxAmmoId);
			this.boxCount = Math.max(0, boxCount);
			this.boxCap = Math.max(1, boxCap);
		}

		public void openSession() {
			int wireBoxSlot = boxSlot >= 0 ? boxSlot : 255;
			sender.accept(new MagPackAction(WeaponClientState.MAG_OP_OPEN_SESSION, magSlot, wireBoxSlot));
		}

		public void closeSession() {
			lmbHeldOnBox = false;
			rmbHeldOnMag = false;
			holdingCartridge = false;
			int wireBoxSlot = boxSlot >= 0 ? boxSlot : 255;
			sender.accept(new MagPackAction(WeaponClientState.MAG_OP_CLOSE_SESSION, magSlot, wireBoxSlot));
		}

		public void syncFromServer(MagPackSessionSync sync) {
			if (sync == null) {
				return;
			}
			this.magSlot = sync.magSlot();
			if (sync.boxSlot() != 255) {
				this.boxSlot = sync.boxSlot();
			}
			if (!sync.magId().isEmpty()) {
				this.magId = sync.magId();
			}
			this.magCap = Math.max(1, sync.magCap());
			this.magRounds = sync.magRounds();
			this.boxAmmoId = sync.boxAmmoId();
			this.boxCount = sync.boxCount();
			this.boxCap = Math.max(1, sync.boxCap());
			if (this.boxCount <= 0 || this.magRounds.length >= this.magCap) {
				this.lmbHeldOnBox = false;
			}
			if (this.magRounds.length <= 0) {
				this.rmbHeldOnMag = false;
			}
		}

		public boolean onClickLid() {
			if (boxSlot < 0 || lidOpen) {
				return false;
			}
			lidOpen = true;
			return true;
		}

		public boolean onClickCartridge(long nowMs) {
			if (!lidOpen || boxSlot < 0 || boxCount <= 0) {
				return false;
			}
			holdingCartridge = true;
			heldAmmoId = boxAmmoId;
			lmbHeldOnBox = true;
			holdFeedAccumS = 0.0f;
			return true;
		}

		public void cancelContinuousFeedForDrag() {
			lmbHeldOnBox = false;
		}

		public void cancelHeldCartridge() {
			holdingCartridge = false;
			lmbHeldOnBox = false;
		}

		public boolean onClickOrDropFeedLips(long nowMs) {
			if (!holdingCartridge || !lidOpen || boxSlot < 0 || boxCount <= 0 || magRounds.length >= magCap) {
				holdingCartridge = false;
				return false;
			}
			if (nowMs - lastStepSentMs < MIN_SERVER_STEP_MS) {
				return false;
			}
			holdingCartridge = false;
			return commitLoadOne(nowMs);
		}

		public boolean onRightClickTopRound(long nowMs) {
			if (magRounds.length <= 0) {
				return false;
			}
			rmbHeldOnMag = true;
			holdUnloadAccumS = 0.0f;
			if (nowMs - lastStepSentMs < MIN_SERVER_STEP_MS) {
				return false;
			}
			lastStepSentMs = nowMs;
			int wireBoxSlot = boxSlot >= 0 ? boxSlot : 255;
			sender.accept(new MagPackAction(WeaponClientState.MAG_OP_UNLOAD_ONE, magSlot, wireBoxSlot));
			return true;
		}

		public void onSwitchBox(int newBoxSlot, String newBoxId, int newAmmoId, int newCount, int newCap) {
			if (newBoxSlot < 0) {
				return;
			}
			holdingCartridge = false;
			lmbHeldOnBox = false;
			rmbHeldOnMag = false;
			holdFeedAccumS = 0.0f;
			holdUnloadAccumS = 0.0f;
			this.boxSlot = newBoxSlot;
			this.boxId = newBoxId == null ? "" : newBoxId;
			this.boxAmmoId = Math.max(0, newAmmoId);
			this.boxCount = Math.max(0, newCount);
			this.boxCap = Math.max(1, newCap);
			this.lidOpen = false;
			this.lidOpenProgress01 = 0.0f;
			sender.accept(new MagPackAction(WeaponClientState.MAG_OP_SWITCH_BOX_SLOT, magSlot, newBoxSlot));
		}

		public void onReleaseMouse() {
			lmbHeldOnBox = false;
		}

		public void onReleaseRightMouse() {
			rmbHeldOnMag = false;
		}

		public boolean tick(float dtS, long nowMs) {
			if (!Float.isFinite(dtS) || dtS <= 0.0f) {
				return false;
			}
			if (lidOpen && lidOpenProgress01 < 1.0f) {
				lidOpenProgress01 = Math.min(1.0f, lidOpenProgress01 + dtS / LID_OPEN_DURATION_S);
			}
			if (seatingActive) {
				seatingProgress01 += dtS / ROUND_SEAT_DURATION_S;
				if (seatingProgress01 >= 1.0f) {
					seatingActive = false;
					seatingProgress01 = 0.0f;
					followerDepress01 = 0.0f;
				} else {
					followerDepress01 = (float) Math.sin(seatingProgress01 * Math.PI);
				}
			}

			if (lmbHeldOnBox && lidOpen && boxSlot >= 0) {
				if (boxCount <= 0 || magRounds.length >= magCap) {
					lmbHeldOnBox = false;
					holdingCartridge = false;
					return false;
				}
				holdFeedAccumS += dtS;
				if (holdFeedAccumS >= CONTINUOUS_FEED_INTERVAL_S && (nowMs - lastStepSentMs) >= MIN_SERVER_STEP_MS) {
					holdFeedAccumS = 0.0f;
					holdingCartridge = false;
					return commitLoadOne(nowMs);
				}
			}

			if (rmbHeldOnMag && magRounds.length > 0) {
				holdUnloadAccumS += dtS;
				if (holdUnloadAccumS >= CONTINUOUS_FEED_INTERVAL_S && (nowMs - lastStepSentMs) >= MIN_SERVER_STEP_MS) {
					holdUnloadAccumS = 0.0f;
					lastStepSentMs = nowMs;
					int wireBoxSlot = boxSlot >= 0 ? boxSlot : 255;
					sender.accept(new MagPackAction(WeaponClientState.MAG_OP_UNLOAD_ONE, magSlot, wireBoxSlot));
					return true;
				}
			}
			return false;
		}

		private boolean commitLoadOne(long nowMs) {
			if (boxSlot < 0 || boxCount <= 0 || magRounds.length >= magCap) {
				return false;
			}
			lastStepSentMs = nowMs;
			seatingActive = true;
			seatingProgress01 = 0.0f;
			seatingAmmoId = boxAmmoId;
			followerDepress01 = 1.0f;
			sender.accept(new MagPackAction(WeaponClientState.MAG_OP_LOAD_ONE, magSlot, boxSlot));
			return true;
		}

		public boolean isLidOpen() { return lidOpen; }
		public float lidOpenProgress01() { return lidOpenProgress01; }
		public boolean isHoldingCartridge() { return holdingCartridge; }
		public int heldAmmoId() { return heldAmmoId; }
		public boolean isSeatingActive() { return seatingActive; }
		public float seatingProgress01() { return seatingProgress01; }
		public int seatingAmmoId() { return seatingAmmoId; }
		public float followerDepress01() { return followerDepress01; }
		public boolean isContinuousFeedHeld() { return lmbHeldOnBox; }
		public int magSlot() { return magSlot; }
		public int boxSlot() { return boxSlot; }
		public String magId() { return magId; }
		public int magCap() { return magCap; }
		public byte[] magRounds() { return magRounds.clone(); }
		public String boxId() { return boxId; }
		public int boxAmmoId() { return boxAmmoId; }
		public int boxCount() { return boxCount; }
		public int boxCap() { return boxCap; }
	}

	private final Controller controller;
	private float initialTotalHp = -1.0f;
	private float openProgress01;
	private float animTimeS;
	private long lastFrameNs;
	private MagPackSessionSync lastConsumedSync;

	// Spring-pendulum physics for the cursor-held 3D cartridge + clean click-vs-drag state
	private double prevMouseX;
	private double prevMouseY;
	private boolean hasPrevMouse;
	private float pendulumRollDeg;
	private float pendulumPitchDeg;
	private float pendulumRollVelDeg;
	private float pendulumPitchVelDeg;
	private boolean lmbDownFromBox;
	private double lmbPressX;
	private double lmbPressY;
	private boolean draggedCartridgeAway;
	private boolean fedDuringCurrentHold;

	private String feedbackText;
	private int feedbackColor = ACCENT_AMBER;
	private long feedbackUntilMs;

	private int closeBtnX, closeBtnY, closeBtnW, closeBtnH;
	private final List<BoxButtonRect> boxButtons = new ArrayList<>();

	private record BoxButtonRect(BoxOption opt, int x0, int y0, int x1, int y1) {
		boolean contains(double mx, double my) {
			return mx >= x0 && mx <= x1 && my >= y0 && my <= y1;
		}
	}

	public MagPackingScreen(
		int magSlot,
		String magId,
		int magCap,
		byte[] initialMagRounds,
		int boxSlot,
		String boxId,
		int boxAmmoId,
		int boxCount,
		int boxCap
	) {
		super(Component.literal("Снаряжение магазина"));
		this.controller = new Controller(
			Sector0Network::send,
			magSlot, magId, magCap, initialMagRounds,
			boxSlot, boxId, boxAmmoId, boxCount, boxCap
		);
	}

	public static List<BoxOption> scanCompatibleBoxes(Inventory inv, String magId, WeaponCatalog catalog) {
		if (inv == null || magId == null || catalog == null) {
			return List.of();
		}
		List<BoxOption> out = new ArrayList<>();
		int size = inv.getContainerSize();
		for (int i = 0; i < size; i++) {
			ItemStack st = inv.getItem(i);
			if (st == null || st.isEmpty()) {
				continue;
			}
			String id = WeaponAssetRegistry.resolveHeldItemId(st).orElse(null);
			if (id == null || !WeaponAssetRegistry.isAmmoBoxId(id)) {
				continue;
			}
			if (!catalog.boxCompatibleWithMag(id, magId)) {
				continue;
			}
			int count = WeaponAssetRegistry.readAmmoBoxCount(st);
			if (count <= 0) {
				continue;
			}
			int ammoId = WeaponAssetRegistry.readAmmoBoxAmmoId(st);
			int cap = catalog.ammoBox(id).map(b -> b.capacity()).orElse(30);
			out.add(new BoxOption(i, id, ammoId, count, cap));
		}
		return out;
	}

	public static int findFirstCompatibleMagazineSlot(Inventory inv, String boxId, WeaponCatalog catalog) {
		if (inv == null || boxId == null || catalog == null) {
			return -1;
		}
		int size = inv.getContainerSize();
		for (int i = 0; i < size; i++) {
			ItemStack st = inv.getItem(i);
			if (st == null || st.isEmpty()) {
				continue;
			}
			String id = WeaponAssetRegistry.resolveHeldItemId(st).orElse(null);
			if (id != null && WeaponAssetRegistry.isMagazineId(id) && catalog.boxCompatibleWithMag(boxId, id)) {
				return i;
			}
		}
		return -1;
	}

	public void cancelFromMovementInterrupt() {
		closeScreenCleanly();
	}

	@Override
	public boolean isPauseScreen() {
		return false;
	}

	@Override
	protected void init() {
		this.initialTotalHp = sampleLocalTotalHp();
		// Ignore any stale sync packet left over from a prior packing session!
		this.lastConsumedSync = Sector0ClientMod.weaponClientState().latestMagPackSync().orElse(null);
		this.controller.openSession();
	}

	@Override
	public void tick() {
		super.tick();
		long nowMs = System.currentTimeMillis();

		// Apply only FRESH server MagPackSessionSync packets (never overwrite with stale prior session!)
		MagPackSessionSync sync = Sector0ClientMod.weaponClientState().latestMagPackSync().orElse(null);
		if (sync != null && sync != lastConsumedSync) {
			lastConsumedSync = sync;
			controller.syncFromServer(sync);
			if (sync.rejectReason() != 0) {
				showRejectFeedback(sync.rejectReason(), nowMs);
			}
		}

		// Close cleanly if seated, dead, downed, or took >= 5 HP damage since opening
		if (Sector0ClientMod.worldState().localSeat().isPresent()) {
			closeScreenCleanly();
			return;
		}
		MedicalDetailedState det = Sector0ClientMod.worldState().localDetailedMedical().orElse(null);
		if (det != null) {
			if (det.lifeState() != LifeStateKind.ALIVE) {
				closeScreenCleanly();
				return;
			}
			float curHp = MedicalClientState.totalHp(det.zones());
			if (initialTotalHp >= 0.0f && (initialTotalHp - curHp) >= 5.0f) {
				closeScreenCleanly();
				return;
			}
		}
	}

	@Override
	public void extractBackground(GuiGraphicsExtractor gfx) {
		// Rendered cleanly as a single radio-style dark layer inside extractRenderState (zero double dim!)
	}

	@Override
	public void extractRenderState(GuiGraphicsExtractor gfx) {
		long nowNs = System.nanoTime();
		float dtSec = lastFrameNs == 0L ? 0.016f : Math.clamp((nowNs - lastFrameNs) * 1e-9f, 0.0f, 0.05f);
		lastFrameNs = nowNs;
		animTimeS += dtSec;
		long nowMs = System.currentTimeMillis();

		if (openProgress01 < 1.0f) {
			openProgress01 = Math.min(1.0f, openProgress01 + dtSec / OPEN_DURATION_S);
		}
		if (controller.tick(dtSec, nowMs)) {
			fedDuringCurrentHold = true;
			playMagLoadClick();
		}

		int mx = gfx.mouseX();
		int my = gfx.mouseY();
		stepDragPendulum(dtSec, mx, my);

		// Cancel hold-to-feed the moment the user intentionally drags the cartridge away from the ammo box
		if (lmbDownFromBox && !draggedCartridgeAway) {
			double dist = Math.hypot(mx - lmbPressX, my - lmbPressY);
			if (dist >= DRAG_THRESHOLD_PX) {
				draggedCartridgeAway = true;
				controller.cancelContinuousFeedForDrag();
			}
		}

		LayoutZones zones = MagPackingPipRenderer.computeLayoutZones(0, 0, this.width, this.height);
		float pipScale = MagPackingPipRenderer.computeSceneScale(this.width, this.height);
		float[] cursorWorld = MagPackingPipRenderer.screenToPipWorld(mx, my, 0, 0, this.width, this.height, pipScale);

		boolean hoverLid = controller.boxSlot() >= 0 && !controller.isLidOpen() && zones.lidZone().contains(mx, my);
		boolean hoverBox = controller.boxSlot() >= 0 && controller.isLidOpen() && zones.cartridgesZone().contains(mx, my);
		boolean hoverFeed = zones.feedLipsZone().contains(mx, my) || zones.magBodyZone().contains(mx, my);

		// Stratum 0: Clean single-layer dark dim backdrop (matching MedicalInspectionScreen & UavWorkbenchScreen!)
		float openT = Pseudo3DUiToolkit.easeOutCubic(openProgress01);
		gfx.fill(0, 0, this.width, this.height, Pseudo3DUiToolkit.applyAlpha(0xFF000000, BG_DIM_MAX_ALPHA * openT));
		updateCursor(gfx, hoverLid, hoverBox, hoverFeed);

		// Stratum 1: Fullscreen 3D RenderPearl PiP (zero side walls, crisp large 3D box + magazine + cursor cartridge)
		gfx.nextStratum();
		byte[] rounds = controller.magRounds();
		gfx.guiRenderState.addPicturesInPictureState(new MagPackPipState(
			controller.magId(),
			controller.magCap(),
			rounds,
			controller.boxId(),
			controller.boxAmmoId(),
			controller.boxCount(),
			controller.boxCap(),
			controller.lidOpenProgress01(),
			controller.followerDepress01(),
			controller.isSeatingActive(),
			controller.seatingProgress01(),
			controller.seatingAmmoId(),
			controller.isHoldingCartridge(),
			controller.heldAmmoId(),
			cursorWorld[0],
			cursorWorld[1],
			pendulumRollDeg,
			pendulumPitchDeg,
			hoverLid,
			hoverBox,
			hoverFeed,
			openProgress01,
			animTimeS,
			0, 0, this.width, this.height,
			pipScale,
			null
		));

		// Stratum 2: Ultra-clean minimalist floating HUD (zero heavy boxes or side panels!)
		gfx.nextStratum();
		renderMinimalForegroundHud(gfx, zones, rounds, mx, my, nowMs);
		super.extractRenderState(gfx);
	}

	private void renderMinimalForegroundHud(
		GuiGraphicsExtractor gfx,
		LayoutZones zones,
		byte[] rounds,
		int mx,
		int my,
		long nowMs
	) {
		WeaponCatalog catalog = Sector0ClientMod.weaponAssetRegistry().catalog();

		// Minimal top-left title + count + top round caliber dot (identical style to MedicalInspectionScreen)
		String header = WeaponAssetRegistry.displayNameRu(controller.magId())
			+ "  •  " + rounds.length + " / " + controller.magCap();
		if (rounds.length > 0) {
			int topAmmo = Byte.toUnsignedInt(rounds[rounds.length - 1]);
			header += "  •  " + WeaponAssetRegistry.ammoShortNameRu(topAmmo);
		}
		gfx.text(this.font, header, 14, 12, 0xFFEAF3F0, true);

		// Compact Close button top-right (22x18, matching MedicalInspectionScreen)
		closeBtnW = 22;
		closeBtnH = 18;
		closeBtnX = this.width - closeBtnW - 12;
		closeBtnY = 10;
		boolean ch = mx >= closeBtnX && mx <= closeBtnX + closeBtnW && my >= closeBtnY && my <= closeBtnY + closeBtnH;
		gfx.fill(closeBtnX, closeBtnY, closeBtnX + closeBtnW, closeBtnY + closeBtnH, ch ? 0xBB541E22 : 0x6610161B);
		gfx.outline(closeBtnX, closeBtnY, closeBtnW, closeBtnH, ch ? ACCENT_CRIMSON : 0x66566A78);
		gfx.centeredText(this.font, "×", closeBtnX + closeBtnW / 2, closeBtnY + 5, 0xFFE8EEF0);

		List<BoxOption> boxes = (this.minecraft != null && this.minecraft.player != null)
			? scanCompatibleBoxes(this.minecraft.player.getInventory(), controller.magId(), catalog)
			: List.of();
		int totalBoxesRounds = 0;
		for (BoxOption opt : boxes) {
			totalBoxesRounds += Math.max(0, opt.count());
		}

		// Clean floating micro-captions right under the 3D box & 3D magazine (clear of hotbar, zero clutter!)
		int boxCx = zones.cartridgesZone().centerX();
		int boxCaptionY = Math.min(this.height - 58, zones.cartridgesZone().y1() + 4);
		if (controller.boxSlot() < 0) {
			gfx.centeredText(this.font, "Нет пачки • ПКМ по магазину создаст пачку", boxCx, boxCaptionY, ACCENT_AMBER);
		} else {
			String boxLine = WeaponAssetRegistry.ammoShortNameRu(controller.boxAmmoId())
				+ "  " + controller.boxCount() + "/" + controller.boxCap();
			int boxCol = controller.boxCount() <= 0 ? ACCENT_CRIMSON : (controller.isLidOpen() ? 0xFFDCE7EE : ACCENT_AMBER);
			gfx.centeredText(this.font, boxLine, boxCx, boxCaptionY, boxCol);
			String totalLine = "В коробках: " + totalBoxesRounds + " шт."
				+ (boxes.size() > 1 ? " (" + boxes.size() + " пач.)" : "");
			gfx.centeredText(this.font, totalLine, boxCx, boxCaptionY + 10, 0xFF9FB8C8);
		}

		int magCx = zones.magBodyZone().centerX();
		int magBarY = Math.min(this.height - 58, zones.magBodyZone().y1() + 2);
		int barW = 72;
		int bx0 = magCx - barW / 2;
		gfx.fill(bx0, magBarY, bx0 + barW, magBarY + 3, 0x66101820);
		float fill = Math.clamp((float) rounds.length / (float) Math.max(1, controller.magCap()), 0.0f, 1.0f);
		int fillW = Math.round(barW * fill);
		if (fillW > 0) {
			int barCol = rounds.length >= controller.magCap() ? ACCENT_TACTICAL : 0xFFD8B858;
			gfx.fill(bx0, magBarY, bx0 + fillW, magBarY + 3, barCol);
		}
		gfx.centeredText(this.font, "Магазин: " + rounds.length + " / " + controller.magCap(), magCx, magBarY + 6, 0xFFE4F0F6);

		// Compact top-left ammo-box switcher pills below the title ONLY when 2+ boxes exist (never overlaps bottom!)
		boxButtons.clear();
		if (boxes.size() > 1) {
			int px = 14;
			int py = 27;
			for (BoxOption opt : boxes) {
				String label = WeaponAssetRegistry.ammoShortNameRu(opt.ammoId()) + " ×" + opt.count();
				int bw = this.font.width(label) + 14;
				if (px + bw > closeBtnX - 8) {
					break;
				}
				boolean active = opt.invSlot() == controller.boxSlot();
				boolean hov = mx >= px && mx <= px + bw && my >= py && my <= py + 15;
				int bg = active ? 0xAA1C3325 : (hov ? 0x991E2A34 : 0x660E151B);
				int border = active ? ACCENT_TACTICAL : (hov ? 0xCC7CA4B8 : 0x66566A78);
				gfx.fill(px, py, px + bw, py + 15, bg);
				gfx.outline(px, py, bw, 15, border);
				int dotCol = catalog.ammo(opt.ammoId()).map(AmmoDef::tipColorArgb).orElse(0xFFD4AE4E);
				gfx.fill(px + 4, py + 4, px + 8, py + 11, dotCol);
				gfx.text(this.font, label, px + 11, py + 4, active ? 0xFFE8FFEC : 0xFFD0DCE4, false);
				boxButtons.add(new BoxButtonRect(opt, px, py, px + bw, py + 15));
				px += bw + 5;
			}
		}

		// Compact single-line whisper cleanly above hotbar (never overflows narrow GUI scale!)
		int hintY = this.height - 32;
		if (feedbackText != null && nowMs < feedbackUntilMs) {
			gfx.centeredText(this.font, feedbackText, this.width / 2, hintY, feedbackColor);
		} else {
			String hint;
			if (controller.boxSlot() >= 0 && !controller.isLidOpen()) {
				hint = "ЛКМ по пачке — открыть  •  ПКМ по магазину — разрядить";
			} else if (controller.isHoldingCartridge()) {
				hint = "Отпустите на магазине — зарядить  •  ПКМ — отмена";
			} else if (rounds.length >= controller.magCap()) {
				hint = "Магазин полон  •  ПКМ по магазину — разрядить";
			} else {
				hint = "Перетащите или держите ЛКМ на пачке  •  ПКМ — разрядить";
			}
			gfx.centeredText(this.font, hint, this.width / 2, hintY, 0x99B0C4D0);
		}
	}

	private void updateCursor(GuiGraphicsExtractor gfx, boolean hoverLid, boolean hoverBox, boolean hoverFeed) {
		if (controller.isHoldingCartridge()) {
			gfx.requestCursor(CursorTypes.RESIZE_ALL);
		} else if (hoverLid || hoverBox || hoverFeed) {
			gfx.requestCursor(CursorTypes.POINTING_HAND);
		} else {
			gfx.requestCursor(CursorTypes.ARROW);
		}
	}

	private void stepDragPendulum(float dtSec, double mx, double my) {
		double vx = 0.0;
		double vy = 0.0;
		if (hasPrevMouse && dtSec > 1e-4f) {
			vx = (mx - prevMouseX) / dtSec;
			vy = (my - prevMouseY) / dtSec;
		}
		prevMouseX = mx;
		prevMouseY = my;
		hasPrevMouse = true;

		if (!controller.isHoldingCartridge()) {
			pendulumRollDeg = 0.0f;
			pendulumPitchDeg = 0.0f;
			pendulumRollVelDeg = 0.0f;
			pendulumPitchVelDeg = 0.0f;
			return;
		}
		float targetRoll = Math.clamp((float) (-vx * 0.032), -26.0f, 26.0f);
		float targetPitch = Math.clamp((float) (vy * 0.024), -18.0f, 18.0f);
		float rem = dtSec;
		while (rem > 1e-5f) {
			float sub = Math.min(0.01f, rem);
			rem -= sub;
			float k = 155.0f;
			float c = 17.5f;
			pendulumRollVelDeg += (k * (targetRoll - pendulumRollDeg) - c * pendulumRollVelDeg) * sub;
			pendulumRollDeg = Math.clamp(pendulumRollDeg + pendulumRollVelDeg * sub, -35.0f, 35.0f);
			pendulumPitchVelDeg += (k * (targetPitch - pendulumPitchDeg) - c * pendulumPitchVelDeg) * sub;
			pendulumPitchDeg = Math.clamp(pendulumPitchDeg + pendulumPitchVelDeg * sub, -28.0f, 28.0f);
		}
	}

	@Override
	public boolean mouseClicked(MouseButtonEvent event, boolean isDoubleClick) {
		double mx = event.x();
		double my = event.y();
		long nowMs = System.currentTimeMillis();
		LayoutZones zones = MagPackingPipRenderer.computeLayoutZones(0, 0, this.width, this.height);

		if (event.isRightMouse()) {
			if (controller.isHoldingCartridge()) {
				controller.cancelHeldCartridge();
				lmbDownFromBox = false;
				return true;
			}
			if (zones.magBodyZone().contains(mx, my) || zones.feedLipsZone().contains(mx, my)) {
				if (controller.magRounds().length <= 0) {
					showFeedback("Магазин уже пуст", ACCENT_AMBER, nowMs);
				} else if (controller.onRightClickTopRound(nowMs)) {
					playMagLoadClick();
				}
				return true;
			}
			return super.mouseClicked(event, isDoubleClick);
		}
		if (!event.isLeftMouse()) {
			return super.mouseClicked(event, isDoubleClick);
		}

		if (mx >= closeBtnX && mx <= closeBtnX + closeBtnW && my >= closeBtnY && my <= closeBtnY + closeBtnH) {
			closeScreenCleanly();
			return true;
		}

		for (BoxButtonRect btn : boxButtons) {
			if (btn.contains(mx, my)) {
				BoxOption o = btn.opt();
				controller.onSwitchBox(o.invSlot(), o.boxId(), o.ammoId(), o.count(), o.capacity());
				playUiSound(SFX_AMMO_BOX_OPEN, 1.15f);
				return true;
			}
		}

		// Step 1: LMB anywhere on closed ammo box swings lid open (-118 deg)
		if (controller.boxSlot() >= 0 && !controller.isLidOpen()
			&& (zones.lidZone().contains(mx, my) || zones.cartridgesZone().contains(mx, my))) {
			if (controller.onClickLid()) {
				playUiSound(SFX_AMMO_BOX_OPEN, 1.0f);
			}
			return true;
		}

		// Step 3 (click-to-place mode): If already holding a cartridge, clicking anywhere on magazine seats it!
		if (controller.isHoldingCartridge()
			&& (zones.feedLipsZone().contains(mx, my) || zones.magBodyZone().contains(mx, my))) {
			if (controller.magRounds().length >= controller.magCap()) {
				controller.cancelHeldCartridge();
				showFeedback("Магазин полон • ПКМ по магазину — разрядить", ACCENT_AMBER, nowMs);
			} else if (controller.onClickOrDropFeedLips(nowMs)) {
				playMagLoadClick();
			}
			return true;
		}

		// Step 2: LMB on open ammo box picks 3D cartridge & arms hold-to-feed (cancelled automatically if dragged)
		if (controller.isLidOpen() && zones.cartridgesZone().contains(mx, my)) {
			if (controller.boxCount() <= 0) {
				showFeedback("Пачка пуста", ACCENT_CRIMSON, nowMs);
				return true;
			}
			if (controller.magRounds().length >= controller.magCap()) {
				showFeedback("Магазин полон • ПКМ по магазину — разрядить", ACCENT_AMBER, nowMs);
				return true;
			}
			if (controller.onClickCartridge(nowMs)) {
				lmbDownFromBox = true;
				lmbPressX = mx;
				lmbPressY = my;
				draggedCartridgeAway = false;
				fedDuringCurrentHold = false;
			}
			return true;
		}

		// Clicking empty space while holding a cartridge gently puts it back into the box
		if (controller.isHoldingCartridge()) {
			controller.cancelHeldCartridge();
			return true;
		}

		return super.mouseClicked(event, isDoubleClick);
	}

	@Override
	public boolean mouseReleased(MouseButtonEvent event) {
		if (event.isRightMouse()) {
			controller.onReleaseRightMouse();
			return super.mouseReleased(event);
		}
		if (event.isLeftMouse()) {
			long nowMs = System.currentTimeMillis();
			LayoutZones zones = MagPackingPipRenderer.computeLayoutZones(0, 0, this.width, this.height);
			if (controller.isHoldingCartridge()) {
				if (zones.feedLipsZone().contains(event.x(), event.y())
					|| zones.magBodyZone().contains(event.x(), event.y())) {
					if (controller.magRounds().length >= controller.magCap()) {
						controller.cancelHeldCartridge();
						showFeedback("Магазин полон • ПКМ по магазину — разрядить", ACCENT_AMBER, nowMs);
					} else if (controller.onClickOrDropFeedLips(nowMs)) {
						playMagLoadClick();
					}
				} else if (draggedCartridgeAway || fedDuringCurrentHold) {
					// Dropped outside magazine after drag or hold-feed -> cleanly return cartridge to box
					controller.cancelHeldCartridge();
				}
			}
			controller.onReleaseMouse();
			lmbDownFromBox = false;
			draggedCartridgeAway = false;
			fedDuringCurrentHold = false;
		}
		return super.mouseReleased(event);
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
		controller.closeSession();
		super.removed();
	}

	private void showFeedback(String text, int color, long nowMs) {
		this.feedbackText = text;
		this.feedbackColor = color;
		this.feedbackUntilMs = nowMs + 2200L;
	}

	private void showRejectFeedback(int reason, long nowMs) {
		switch (reason) {
			case 4 -> showFeedback("Неподходящий калибр", ACCENT_CRIMSON, nowMs);
			case 5 -> showFeedback("Магазин полон • ПКМ по магазину — разрядить", ACCENT_AMBER, nowMs);
			case 6 -> showFeedback("Пачка пуста", ACCENT_CRIMSON, nowMs);
			case 7 -> showFeedback("Магазин уже пуст", ACCENT_AMBER, nowMs);
			case 8 -> showFeedback("Нет свободного слота для разрядки патронов", ACCENT_AMBER, nowMs);
			case 9 -> showFeedback("В пачке другой тип патронов", ACCENT_AMBER, nowMs);
			case 10 -> showFeedback("Магазин или пачка перемещены", ACCENT_CRIMSON, nowMs);
			default -> { }
		}
	}

	private void closeScreenCleanly() {
		if (this.minecraft != null) {
			this.minecraft.gui.setScreen(null);
		}
	}

	private void playMagLoadClick() {
		float ratio = Math.clamp(
			(float) controller.magRounds().length / (float) Math.max(1, controller.magCap()),
			0.0f, 1.0f
		);
		playUiSound(SFX_MAG_LOAD_CLICK, 0.94f + 0.18f * ratio);
	}

	private void playUiSound(SoundEvent ev, float pitch) {
		if (this.minecraft != null && this.minecraft.getSoundManager() != null) {
			this.minecraft.getSoundManager().play(SimpleSoundInstance.forUI(ev, pitch, 0.85f));
		}
	}

	private static float sampleLocalTotalHp() {
		return Sector0ClientMod.worldState().localDetailedMedical()
			.map(det -> MedicalClientState.totalHp(det.zones()))
			.orElse(-1.0f);
	}
}

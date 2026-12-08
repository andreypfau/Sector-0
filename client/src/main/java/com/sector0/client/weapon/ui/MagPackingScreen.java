package com.sector0.client.weapon.ui;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MagPackAction;
import com.sector0.client.protocol.Sector0Messages.MagPackSessionSync;
import com.sector0.client.protocol.Sector0Messages.MedicalDetailedState;
import com.sector0.client.weapon.WeaponAssetRegistry;
import com.sector0.client.weapon.WeaponClientState;
import com.sector0.client.weapon.WeaponSpecLoader.AmmoDef;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponCatalog;
import com.sector0.client.weapon.ui.MagPackingPipRenderer.HitRect;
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
 * Tactile, non-pausing 3D PiP magazine-packing minigame screen ({@code isPauseScreen() == false}).
 * Shows the real inventory ammo box (left, hinged {@code box_lid} swinging {@code -115°}),
 * the magazine (center, open {@code feed_lips}, depressing {@code follower}, visible top rounds),
 * and the mixed LIFO stack + compatible inventory box selector (right).
 */
public final class MagPackingScreen extends Screen {
	private static final SoundEvent SFX_AMMO_BOX_OPEN = SoundEvent.createVariableRangeEvent(
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "weapon.ammo_box_open")
	);
	private static final SoundEvent SFX_MAG_LOAD_CLICK = SoundEvent.createVariableRangeEvent(
		Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "weapon.mag_load_click")
	);

	private static final int BG_FRAME = 0x700B1117;
	private static final int PANEL_BG = 0xB80E141A;
	private static final int BORDER_MUTED = 0xFF33414D;
	private static final int ACCENT_TACTICAL = 0xFF6BBF73;
	private static final int ACCENT_AMBER = 0xFFE5B44B;

	public record BoxOption(int invSlot, String boxId, int ammoId, int count, int capacity) {
	}

	/**
	 * Pure, deterministic interaction state machine for magazine packing/unpacking — unit-tested
	 * directly without requiring a live Minecraft window.
	 */
	public static final class Controller {
		public static final long MIN_SERVER_STEP_MS = 320L;
		public static final float CONTINUOUS_FEED_INTERVAL_S = 0.48f;
		public static final float LID_OPEN_DURATION_S = 0.45f;
		public static final float ROUND_SEAT_DURATION_S = 0.28f;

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
		private float holdFeedAccumS;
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
		}

		/**
		 * Opens the cardboard ammo box lid ({@code 0° -> -115°} over {@code 0.45 s}).
		 * Returns {@code true} on the transition from closed to open.
		 */
		public boolean onClickLid() {
			if (boxSlot < 0 || lidOpen) {
				return false;
			}
			lidOpen = true;
			return true;
		}

		/**
		 * Attempts to pick up a 3D cartridge from the open ammo box to the cursor and arms
		 * hold-to-feed if LMB remains depressed. Strictly requires {@code lidOpen == true}.
		 */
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

		/**
		 * Drops or clicks a held cartridge onto the magazine {@code feed_lips} notch, depressing
		 * the {@code follower} spring and emitting {@code MagPackAction(LoadOne)} if {@code >= 320 ms}
		 * elapsed since the last step.
		 */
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

		/**
		 * Right-clicking the top round inside the magazine unloads 1 round via {@code MagPackAction(UnloadOne)}.
		 */
		public boolean onRightClickTopRound(long nowMs) {
			if (magRounds.length <= 0) {
				return false;
			}
			if (nowMs - lastStepSentMs < MIN_SERVER_STEP_MS) {
				return false;
			}
			lastStepSentMs = nowMs;
			int wireBoxSlot = boxSlot >= 0 ? boxSlot : 255;
			sender.accept(new MagPackAction(WeaponClientState.MAG_OP_UNLOAD_ONE, magSlot, wireBoxSlot));
			return true;
		}

		/**
		 * Switches the active compatible inventory ammo box on the packing bench for mixed LIFO loads.
		 */
		public void onSwitchBox(int newBoxSlot, String newBoxId, int newAmmoId, int newCount, int newCap) {
			if (newBoxSlot < 0) {
				return;
			}
			holdingCartridge = false;
			lmbHeldOnBox = false;
			holdFeedAccumS = 0.0f;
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

		/**
		 * Steps lid animation, seating animation, follower depression, and {@code 0.48 s/round}
		 * continuous hold-to-feed (strictly {@code >= 320 ms} and stopping at capacity or empty box).
		 * Returns {@code true} if a new round load commit was sent on this tick.
		 */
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
	private float animTimeS;
	private int vpX0, vpY0, vpW, vpH;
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
		this.controller.openSession();
	}

	@Override
	public void tick() {
		super.tick();
		animTimeS += 0.05f;
		long nowMs = System.currentTimeMillis();

		// Reconcile server MagPackSessionSync
		MagPackSessionSync sync = Sector0ClientMod.weaponClientState().latestMagPackSync().orElse(null);
		if (sync != null) {
			controller.syncFromServer(sync);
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

		if (controller.tick(0.05f, nowMs)) {
			playMagLoadClick();
		}
	}

	@Override
	public void extractBackground(GuiGraphicsExtractor gfx) {
		gfx.fill(0, 0, this.width, this.height, 0x6E060A0F);
	}

	@Override
	public void extractRenderState(GuiGraphicsExtractor gfx) {
		int pad = 12;
		int rightW = Math.min(186, Math.max(146, this.width / 4));
		vpX0 = pad;
		vpY0 = 34;
		vpW = Math.max(180, this.width - rightW - pad * 3);
		vpH = Math.max(160, this.height - 62);

		int mx = gfx.mouseX();
		int my = gfx.mouseY();
		LayoutZones zones = MagPackingPipRenderer.computeLayoutZones(vpX0, vpY0, vpW, vpH);
		boolean hoverLid = !controller.isLidOpen() && zones.lidZone().contains(mx, my);
		boolean hoverFeed = zones.feedLipsZone().contains(mx, my);

		// Main 3D PiP viewport frame
		gfx.fill(vpX0, vpY0, vpX0 + vpW, vpY0 + vpH, BG_FRAME);
		gfx.horizontalLine(vpX0, vpX0 + vpW - 1, vpY0, BORDER_MUTED);
		gfx.horizontalLine(vpX0, vpX0 + vpW - 1, vpY0 + vpH - 1, BORDER_MUTED);
		gfx.verticalLine(vpX0, vpY0, vpY0 + vpH - 1, BORDER_MUTED);
		gfx.verticalLine(vpX0 + vpW - 1, vpY0, vpY0 + vpH - 1, BORDER_MUTED);

		float normX = Math.clamp(((mx - vpX0) / (float) Math.max(1, vpW)) * 2.0f - 1.0f, -1.0f, 1.0f);
		float normY = Math.clamp(((my - vpY0) / (float) Math.max(1, vpH)) * 2.0f - 1.0f, -1.0f, 1.0f);
		float pipScale = MagPackingPipRenderer.computeSceneScale(vpH);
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
			normX,
			normY,
			hoverLid,
			hoverFeed,
			animTimeS,
			vpX0, vpY0, vpX0 + vpW, vpY0 + vpH,
			pipScale,
			null
		));

		// Header bar
		String title = "СНАРЯЖЕНИЕ МАГАЗИНА: " + WeaponAssetRegistry.displayNameRu(controller.magId());
		gfx.text(this.font, title, vpX0 + 4, 14, 0xFFEAF3F0, false);
		String countStr = "Патронов: " + rounds.length + " / " + controller.magCap() + "   [ПКМ — вынуть 1]";
		gfx.text(this.font, countStr, vpX0 + vpW - this.font.width(countStr) - 4, 14, ACCENT_TACTICAL, false);

		// Close button
		closeBtnW = 68;
		closeBtnH = 18;
		closeBtnX = this.width - closeBtnW - pad;
		closeBtnY = 10;
		boolean cHov = mx >= closeBtnX && mx <= closeBtnX + closeBtnW && my >= closeBtnY && my <= closeBtnY + closeBtnH;
		gfx.fill(closeBtnX, closeBtnY, closeBtnX + closeBtnW, closeBtnY + closeBtnH, cHov ? 0xDD3D1B1F : 0xCC161C22);
		gfx.horizontalLine(closeBtnX, closeBtnX + closeBtnW - 1, closeBtnY, 0xFF566570);
		gfx.horizontalLine(closeBtnX, closeBtnX + closeBtnW - 1, closeBtnY + closeBtnH - 1, 0xFF566570);
		gfx.centeredText(this.font, "Закрыть", closeBtnX + closeBtnW / 2, closeBtnY + 5, 0xFFD9E3E8);

		// Tactile labels below left box & right mag inside viewport
		int leftCx = zones.cartridgesZone().centerX();
		int rightCx = zones.feedLipsZone().centerX();
		int bottomLabelY = vpY0 + vpH - 22;
		if (controller.boxSlot() < 0) {
			gfx.centeredText(this.font, "Нет подходящей пачки (только разрядка)", leftCx, bottomLabelY, ACCENT_AMBER);
		} else if (!controller.isLidOpen()) {
			String boxTitle = WeaponAssetRegistry.ammoShortNameRu(controller.boxAmmoId())
				+ " (" + controller.boxCount() + "/" + controller.boxCap() + ")";
			gfx.centeredText(this.font, boxTitle, leftCx, vpY0 + 10, 0xFFDCE7EE);
			gfx.centeredText(this.font, "[ЛКМ — открыть крышку]", leftCx, bottomLabelY, ACCENT_AMBER);
		} else {
			String boxTitle = WeaponAssetRegistry.ammoShortNameRu(controller.boxAmmoId())
				+ " (" + controller.boxCount() + "/" + controller.boxCap() + ")";
			gfx.centeredText(this.font, boxTitle, leftCx, vpY0 + 10, 0xFFDCE7EE);
			String hint = controller.boxCount() <= 0
				? "Пачка пуста"
				: "[ЛКМ — взять / удерж. — подача]";
			gfx.centeredText(this.font, hint, leftCx, bottomLabelY, controller.boxCount() <= 0 ? 0xFFE04848 : ACCENT_TACTICAL);
		}
		String magHint = rounds.length >= controller.magCap()
			? "Магазин полон"
			: (controller.isHoldingCartridge() ? "▼ В выемку губок [ЛКМ]" : "Выемка губок • [ПКМ — разрядить]");
		gfx.centeredText(this.font, magHint, rightCx, bottomLabelY, controller.isHoldingCartridge() ? ACCENT_TACTICAL : 0xFFA2B4C2);

		// Right panel: Mixed LIFO stack preview + compatible inventory box switcher
		renderRightStackAndBoxPanel(gfx, this.width - rightW - pad, vpY0, rightW, vpH, rounds, mx, my);

		super.extractRenderState(gfx);
	}

	private void renderRightStackAndBoxPanel(
		GuiGraphicsExtractor gfx,
		int x0,
		int y0,
		int w,
		int h,
		byte[] rounds,
		int mx,
		int my
	) {
		gfx.fill(x0, y0, x0 + w, y0 + h, PANEL_BG);
		gfx.horizontalLine(x0, x0 + w - 1, y0, BORDER_MUTED);
		gfx.horizontalLine(x0, x0 + w - 1, y0 + h - 1, BORDER_MUTED);
		gfx.verticalLine(x0, y0, y0 + h - 1, BORDER_MUTED);
		gfx.verticalLine(x0 + w - 1, y0, y0 + h - 1, BORDER_MUTED);

		gfx.text(this.font, "СТЕК МАГАЗИНА (верх → низ)", x0 + 7, y0 + 7, 0xFFE6EEF4, false);
		gfx.horizontalLine(x0 + 6, x0 + w - 7, y0 + 19, 0x664A5B68);

		WeaponCatalog catalog = Sector0ClientMod.weaponAssetRegistry().catalog();
		int switcherH = 68;
		int stackEndY = y0 + h - switcherH - 6;
		int cy = y0 + 24;
		if (rounds.length == 0) {
			gfx.text(this.font, "Магазин пуст", x0 + 8, cy + 4, 0xFF7D8E9A, false);
		} else {
			int maxVisible = Math.max(1, (stackEndY - cy) / 11);
			for (int i = 0; i < Math.min(rounds.length, maxVisible); i++) {
				int idx = rounds.length - 1 - i;
				int ammoId = Byte.toUnsignedInt(rounds[idx]);
				int dotCol = catalog.ammo(ammoId).map(AmmoDef::tipColorArgb).orElse(0xFFCFA84A);
				gfx.fill(x0 + 8, cy + 2, x0 + 14, cy + 8, dotCol);
				String row = (idx + 1) + ". " + WeaponAssetRegistry.ammoShortNameRu(ammoId);
				gfx.text(this.font, row, x0 + 18, cy, i == 0 ? 0xFFFFFFFF : 0xFFC2D0DA, false);
				cy += 11;
			}
			if (rounds.length > maxVisible) {
				gfx.text(this.font, "... ещё " + (rounds.length - maxVisible), x0 + 18, cy, 0xFF7A8B98, false);
			}
		}

		// Compatible inventory box switcher at bottom of right panel
		int sy = stackEndY + 4;
		gfx.horizontalLine(x0 + 6, x0 + w - 7, sy, 0x884A5B68);
		gfx.text(this.font, "Сменить пачку:", x0 + 7, sy + 5, 0xFFAEC0CC, false);

		boxButtons.clear();
		List<BoxOption> boxes = (this.minecraft != null && this.minecraft.player != null)
			? scanCompatibleBoxes(this.minecraft.player.getInventory(), controller.magId(), catalog)
			: List.of();
		int bx = x0 + 7;
		int by = sy + 18;
		for (BoxOption opt : boxes) {
			if (by + 16 > y0 + h - 4) {
				break;
			}
			String label = WeaponAssetRegistry.ammoShortNameRu(opt.ammoId()) + " ×" + opt.count();
			int bw = Math.min(w - 14, this.font.width(label) + 12);
			if (bx + bw > x0 + w - 7 && bx > x0 + 7) {
				bx = x0 + 7;
				by += 19;
				if (by + 16 > y0 + h - 4) {
					break;
				}
			}
			boolean active = opt.invSlot() == controller.boxSlot();
			boolean hov = mx >= bx && mx <= bx + bw && my >= by && my <= by + 16;
			gfx.fill(bx, by, bx + bw, by + 16, active ? 0xCC223629 : (hov ? 0xCC1E2933 : 0xB0141C24));
			int bCol = active ? ACCENT_TACTICAL : 0xFF4D5D6B;
			gfx.horizontalLine(bx, bx + bw - 1, by, bCol);
			gfx.horizontalLine(bx, bx + bw - 1, by + 15, bCol);
			gfx.text(this.font, label, bx + 6, by + 4, active ? 0xFFE8FFEC : 0xFFD0DCE4, false);
			boxButtons.add(new BoxButtonRect(opt, bx, by, bx + bw, by + 16));
			bx += bw + 4;
		}
	}

	@Override
	public boolean mouseClicked(MouseButtonEvent event, boolean isDoubleClick) {
		double mx = event.x();
		double my = event.y();
		long nowMs = System.currentTimeMillis();
		LayoutZones zones = MagPackingPipRenderer.computeLayoutZones(vpX0, vpY0, vpW, vpH);

		if (event.isRightMouse()) {
			if (zones.topRoundZone().contains(mx, my) || zones.feedLipsZone().contains(mx, my)) {
				if (controller.onRightClickTopRound(nowMs)) {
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
				return true;
			}
		}

		// Step 1: LMB on closed box lid swings lid open (-115 deg)
		if (!controller.isLidOpen() && zones.lidZone().contains(mx, my)) {
			if (controller.onClickLid()) {
				playUiSound(SFX_AMMO_BOX_OPEN, 1.0f);
			}
			return true;
		}

		// Step 3: If already holding cartridge, LMB on magazine feed-lips notch seats it!
		if (controller.isHoldingCartridge() && zones.feedLipsZone().contains(mx, my)) {
			if (controller.onClickOrDropFeedLips(nowMs)) {
				playMagLoadClick();
			}
			return true;
		}

		// Step 2: LMB on open ammo box picks cartridge & arms hold-to-feed (0.48 s/round)
		if (controller.isLidOpen() && zones.cartridgesZone().contains(mx, my)) {
			controller.onClickCartridge(nowMs);
			return true;
		}

		return super.mouseClicked(event, isDoubleClick);
	}

	@Override
	public boolean mouseReleased(MouseButtonEvent event) {
		if (event.isLeftMouse()) {
			LayoutZones zones = MagPackingPipRenderer.computeLayoutZones(vpX0, vpY0, vpW, vpH);
			if (controller.isHoldingCartridge() && zones.feedLipsZone().contains(event.x(), event.y())) {
				if (controller.onClickOrDropFeedLips(System.currentTimeMillis())) {
					playMagLoadClick();
				}
			}
			controller.onReleaseMouse();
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

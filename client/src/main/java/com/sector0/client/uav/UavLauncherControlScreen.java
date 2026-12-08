package com.sector0.client.uav;

import com.mojang.blaze3d.platform.cursor.CursorTypes;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.UavLaunchOrder;
import com.sector0.client.protocol.Sector0Messages.UavLauncherInteract;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.RadioInteractionResolver;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.HardwareIcon;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.PanelTheme;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.PanelTransform;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.Pseudo3DButton;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.Pseudo3DGuardedToggle;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.Pseudo3DKnob;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.UavLauncherClientState;
import com.sector0.client.uav.UavMissionScreen.UavMissionPlan;
import java.util.Locale;
import java.util.Objects;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;
import java.util.function.IntConsumer;
import java.util.function.Predicate;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.network.chat.Component;

/**
 * Hardware launcher control deck ({@code E} at {@code shahed_launcher_rail} / {@code lancet_3_catapult}),
 * styled after {@link com.sector0.client.radio.ui.EwJammerConfigScreen}: bottom-rise olive chassis,
 * rotary azimuth ({@code ±15°}) and altitude knobs, crisp 7-segment readouts ({@code AZM/ALT/AMMO/WP}),
 * backlit {@code 3D ROUTE}, {@code DIRECT/LOITER}, {@code RELOAD}, {@code PACK UP} buttons, and a 2-phase
 * red flip-guard {@link Pseudo3DGuardedToggle} for launch execution.
 */
public final class UavLauncherControlScreen extends Screen {
	public static final int PANEL_W = 368;
	public static final int PANEL_H = 216;
	public static final float OPEN_DURATION_S = 0.30f;
	public static final float CLOSE_DURATION_S = 0.22f;
	public static final double AUTO_CLOSE_RANGE_M = 5.5;
	public static final double AUTO_CLOSE_RANGE_SQ_M = AUTO_CLOSE_RANGE_M * AUTO_CLOSE_RANGE_M;

	private static final float YAW_STEP_RAD = (float) Math.toRadians(15.0);
	private static final float ALT_STEP_M = 10.0f;

	/**
	 * Matches server pack-up rules: a friendly launcher can be packed up when empty or armed,
	 * never while firing, reloading, or despawned.
	 */
	public static boolean canPackUp(int launcherState) {
		return launcherState == UavLauncherClientState.STATE_EMPTY
			|| launcherState == UavLauncherClientState.STATE_ARMED;
	}

	public static boolean canPackUp(UavLauncherClientState launcher) {
		return launcher != null && canPackUp(launcher.state());
	}

	/**
	 * Checks player-feet-to-launcher-center distance against {@link #AUTO_CLOSE_RANGE_M} (matching
	 * server {@code player_body_pos} with hysteresis above the 4.95 m open cap so tick 1 never flash-closes).
	 */
	public static boolean isWithinAutoCloseRange(
		UavLauncherClientState launcher,
		double playerFeetX,
		double playerFeetY,
		double playerFeetZ
	) {
		if (launcher == null || launcher.state() == UavLauncherClientState.STATE_DESPAWNED) {
			return false;
		}
		double[] pos = launcher.pos();
		if (pos == null || pos.length != 3) {
			return false;
		}
		double dx = pos[0] - playerFeetX;
		double dy = pos[1] - playerFeetY;
		double dz = pos[2] - playerFeetZ;
		return dx * dx + dy * dy + dz * dz <= AUTO_CLOSE_RANGE_SQ_M;
	}

	public static String requiredDroneItemForLauncher(String launcherSpecId) {
		return UavAssetRegistry.ID_LANCET_3_CATAPULT.equals(launcherSpecId)
			? EquipmentAssetRegistry.ID_LANCET_3
			: EquipmentAssetRegistry.ID_SHAHED_136;
	}

	/**
	 * Pure-Java hardware deck controller backing {@link UavLauncherControlScreen} and JUnit tests.
	 */
	public static final class LauncherDeckController {
		private final int launcherId;
		private final ClientWorldState worldState;
		private final Consumer<ClientMessage> packetSender;
		private final IntConsumer routeOpener;
		private final Runnable launchBeepPlayer;
		private final BooleanSupplier incapacitatedSupplier;
		private final Predicate<String> hasDroneItemSupplier;

		private UavMissionPlan plan;
		private float localTargetYawRad;
		private long yawHoldUntilMs;
		private final Pseudo3DKnob azmKnob;
		private final Pseudo3DKnob altKnob;
		private final Pseudo3DButton routeButton;
		private final Pseudo3DButton modeButton;
		private final Pseudo3DButton reloadButton;
		private final Pseudo3DButton packUpButton;
		private final Pseudo3DGuardedToggle guardedLaunchToggle;
		private Runnable onPackUpClose = () -> {};

		public LauncherDeckController(
			int launcherId,
			ClientWorldState worldState,
			Consumer<ClientMessage> packetSender,
			IntConsumer routeOpener,
			Runnable launchBeepPlayer,
			BooleanSupplier incapacitatedSupplier
		) {
			this(launcherId, worldState, packetSender, routeOpener, launchBeepPlayer, incapacitatedSupplier, id -> true);
		}

		public LauncherDeckController(
			int launcherId,
			ClientWorldState worldState,
			Consumer<ClientMessage> packetSender,
			IntConsumer routeOpener,
			Runnable launchBeepPlayer,
			BooleanSupplier incapacitatedSupplier,
			Predicate<String> hasDroneItemSupplier
		) {
			this.launcherId = launcherId;
			this.worldState = Objects.requireNonNull(worldState, "worldState");
			this.packetSender = Objects.requireNonNull(packetSender, "packetSender");
			this.routeOpener = Objects.requireNonNull(routeOpener, "routeOpener");
			this.launchBeepPlayer = launchBeepPlayer != null ? launchBeepPlayer : () -> {};
			this.incapacitatedSupplier = incapacitatedSupplier != null ? incapacitatedSupplier : () -> false;
			this.hasDroneItemSupplier = hasDroneItemSupplier != null ? hasDroneItemSupplier : id -> true;

			UavLauncherClientState launcher = resolveLauncher();
			String specId = launcher != null ? launcher.specId() : UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL;
			this.localTargetYawRad = launcher != null ? launcher.yawRad() : 0.0f;
			String uavSpec = UavMissionScreen.uavSpecForLauncherSpec(specId);
			this.plan = UavMissionScreen.getOrCreatePlanForLauncher(launcherId, uavSpec);

			this.azmKnob = new Pseudo3DKnob("AZM", 46, 128, 19, false, (steps, fine) -> rotateAzimuthSteps(steps));
			this.altKnob = new Pseudo3DKnob("ALT", 112, 128, 19, true, (steps, fine) -> adjustAltitudeSteps(steps));
			syncKnobVisuals(true);

			this.routeButton = new Pseudo3DButton(
				154, 102, 70, 26, "3D ROUTE", HardwareIcon.SCAN, false, 0xFF38D4FF, false,
				this::openMissionRouteScreen
			);
			this.modeButton = new Pseudo3DButton(
				228, 102, 66, 26, modeLabel(), HardwareIcon.UAV, true, 0xFF38D4FF, false,
				this::toggleTerminalMode
			);
			this.reloadButton = new Pseudo3DButton(
				154, 140, 70, 26, "RELOAD", HardwareIcon.STEP_RIGHT, false, 0xFFF2BE38, false,
				this::requestReload
			);
			this.packUpButton = new Pseudo3DButton(
				228, 140, 66, 26, "PACK UP", HardwareIcon.STEP_LEFT, false, 0xFF56F08A, false,
				this::requestPackUp
			);
			this.guardedLaunchToggle = new Pseudo3DGuardedToggle(
				304, 18, 48, 180, "ARM", "FIRE", false,
				engaged -> {
					if (engaged) {
						tryCommitLaunchIfGuardOpen();
					}
				}
			);
		}

		void setOnPackUpClose(Runnable onPackUpClose) {
			this.onPackUpClose = onPackUpClose != null ? onPackUpClose : () -> {};
		}

		public UavLauncherClientState resolveLauncher() {
			return worldState.uavLauncher(launcherId).orElse(null);
		}

		public UavMissionPlan plan() {
			return plan;
		}

		public Pseudo3DKnob azmKnob() {
			return azmKnob;
		}

		public Pseudo3DKnob altKnob() {
			return altKnob;
		}

		public Pseudo3DButton routeButton() {
			return routeButton;
		}

		public Pseudo3DButton modeButton() {
			return modeButton;
		}

		public Pseudo3DButton reloadButton() {
			return reloadButton;
		}

		public Pseudo3DButton packUpButton() {
			return packUpButton;
		}

		public Pseudo3DGuardedToggle guardedLaunchToggle() {
			return guardedLaunchToggle;
		}

		public Pseudo3DGuardedToggle guardedToggle() {
			return guardedLaunchToggle;
		}

		public boolean isGuardCoverOpen() {
			return guardedLaunchToggle.state().coverOpen01() >= 0.999f;
		}

		public int compassAzimuthDeg() {
			return Math.floorMod((int) Math.round(-Math.toDegrees(effectiveYawRad())), 360);
		}

		public float effectiveYawRad() {
			UavLauncherClientState l = resolveLauncher();
			if (System.currentTimeMillis() < yawHoldUntilMs || l == null) {
				return localTargetYawRad;
			}
			return l.yawRad();
		}

		public void refreshPlanFromMissionScreen() {
			UavLauncherClientState l = resolveLauncher();
			String specId = l != null ? l.specId() : UavAssetRegistry.ID_SHAHED_LAUNCHER_RAIL;
			this.plan = UavMissionScreen.getOrCreatePlanForLauncher(launcherId, UavMissionScreen.uavSpecForLauncherSpec(specId));
			syncKnobVisuals(false);
		}

		public void rotateAzimuthSteps(int steps) {
			if (steps == 0 || !canRotateYaw()) {
				return;
			}
			localTargetYawRad = wrapAngleRad(effectiveYawRad() - steps * YAW_STEP_RAD);
			yawHoldUntilMs = System.currentTimeMillis() + 600L;
			azmKnob.setNormalizedValue(Math.floorMod((int) Math.round(-Math.toDegrees(localTargetYawRad)), 360) / 360.0f, false);
			packetSender.accept(new UavLauncherInteract(launcherId, 1, localTargetYawRad));
		}

		public void adjustAltitudeSteps(int steps) {
			if (steps == 0) {
				return;
			}
			float nextAlt = plan.defaultCruiseAltM() + steps * ALT_STEP_M;
			plan.setDefaultCruiseAltM(nextAlt);
			UavMissionScreen.savePlanForLauncher(launcherId, plan);
			syncKnobVisuals(false);
		}

		public void toggleTerminalMode() {
			plan.toggleTerminalMode();
			UavMissionScreen.savePlanForLauncher(launcherId, plan);
		}

		public void openMissionRouteScreen() {
			UavMissionScreen.savePlanForLauncher(launcherId, plan);
			routeOpener.accept(launcherId);
		}

		public boolean canReload() {
			UavLauncherClientState l = resolveLauncher();
			if (l == null || l.state() != UavLauncherClientState.STATE_EMPTY) {
				return false;
			}
			String requiredDrone = requiredDroneItemForLauncher(l.specId());
			return l.reserveDrones() > 0 || hasDroneItemSupplier.test(requiredDrone);
		}

		public String reloadStatusText() {
			UavLauncherClientState l = resolveLauncher();
			if (l == null) {
				return "ПУ НЕ НАЙДЕНА";
			}
			return switch (l.state()) {
				case UavLauncherClientState.STATE_EMPTY -> {
					if (canReload()) {
						yield UavAssetRegistry.ID_LANCET_3_CATAPULT.equals(l.specId())
							? "ЗАГРУЗИТЬ LANCET-3"
							: "ЗАГРУЗИТЬ SHAHED-136";
					}
					yield "НЕТ БПЛА В ИНВЕНТАРЕ";
				}
				case UavLauncherClientState.STATE_RELOADING ->
					"\u0417\u0410\u0420\u042f\u0416\u0410\u041d\u0418\u0415 " + l.formatReloadProgressText();
				case UavLauncherClientState.STATE_FIRING -> "ВЫПОЛНЯЕТСЯ ПУСК";
				case UavLauncherClientState.STATE_ARMED -> "ГОТОВ К ПУСКУ";
				default -> "СВЁРНУТО";
			};
		}

		private String reloadButtonShortStamp() {
			UavLauncherClientState l = resolveLauncher();
			if (l != null && l.state() == UavLauncherClientState.STATE_EMPTY && !canReload()) {
				return "НЕТ БПЛА";
			}
			return "ЗАГРУЗ.";
		}

		public void requestReload() {
			if (canReload()) {
				packetSender.accept(new UavLauncherInteract(launcherId, 2, 0.0f));
			}
		}

		public boolean canPackUp() {
			return UavLauncherControlScreen.canPackUp(resolveLauncher());
		}

		public void requestPackUp() {
			if (canPackUp()) {
				packetSender.accept(new UavLauncherInteract(launcherId, 3, 0.0f));
				onPackUpClose.run();
			}
		}

		public void clickLaunchToggle() {
			if (canFire()) {
				guardedLaunchToggle.state().click();
			}
		}

		public boolean tryCommitLaunchIfGuardOpen() {
			if (!isGuardCoverOpen() || !canFire()) {
				guardedLaunchToggle.snapState(false);
				return false;
			}
			UavLauncherClientState l = resolveLauncher();
			UavMissionPlan orderPlan = plan.copy();
			if (!orderPlan.hasAnyRoutePoint()) {
				double distM = UavAssetRegistry.ID_LANCET_3_CATAPULT.equals(l.specId()) ? 180.0 : 240.0;
				double[] pos = l.pos();
				float yaw = effectiveYawRad();
				double tx = pos[0] - Math.sin(yaw) * distM;
				double tz = pos[2] - Math.cos(yaw) * distM;
				orderPlan.setTarget(tx, pos[1], tz);
			}
			UavLaunchOrder order = orderPlan.buildLaunchOrder(launcherId, l.pos()[1]);
			packetSender.accept(order);
			launchBeepPlayer.run();
			guardedLaunchToggle.snapState(false);
			return true;
		}

		public boolean canFire() {
			UavLauncherClientState l = resolveLauncher();
			return !incapacitatedSupplier.getAsBoolean()
				&& l != null
				&& l.state() == UavLauncherClientState.STATE_ARMED;
		}

		public boolean canRotateYaw() {
			UavLauncherClientState l = resolveLauncher();
			return l != null && (l.state() == UavLauncherClientState.STATE_ARMED || l.state() == UavLauncherClientState.STATE_EMPTY);
		}

		public void tick(float dtSec) {
			boolean armed = canFire();
			boolean loiter = plan.terminalMode() == UavMissionScreen.TERMINAL_LOITER_ORBIT;
			routeButton.setLit(true);
			modeButton.setStamp(modeLabel());
			modeButton.setLit(true);
			modeButton.setLatched(loiter);
			modeButton.setLedArgb(loiter ? 0xFFFFB238 : 0xFF38D4FF);
			boolean reloadReady = canReload();
			reloadButton.setStamp(reloadButtonShortStamp());
			reloadButton.setLedArgb(reloadReady ? 0xFFF2BE38 : 0xFFE84242);
			reloadButton.setLit(reloadReady);
			packUpButton.setLit(canPackUp());
			if (!armed && guardedLaunchToggle.state().isEngaged()) {
				guardedLaunchToggle.snapState(false);
			}

			azmKnob.tick(dtSec);
			altKnob.tick(dtSec);
			routeButton.tick(dtSec);
			modeButton.tick(dtSec);
			reloadButton.tick(dtSec);
			packUpButton.tick(dtSec);
			guardedLaunchToggle.tick(dtSec);
		}

		String modeLabel() {
			return plan.terminalMode() == UavMissionScreen.TERMINAL_LOITER_ORBIT ? "LOITER" : "DIRECT";
		}

		private void syncKnobVisuals(boolean immediate) {
			float minAlt = plan.profile().minAltM();
			float maxAlt = Math.max(minAlt + 1.0f, plan.profile().maxAltM());
			altKnob.setNormalizedValue((plan.defaultCruiseAltM() - minAlt) / (maxAlt - minAlt), immediate);
			azmKnob.setNormalizedValue(compassAzimuthDeg() / 360.0f, immediate);
		}

		private static float wrapAngleRad(float rad) {
			double w = ((rad + Math.PI) % (Math.PI * 2.0) + (Math.PI * 2.0)) % (Math.PI * 2.0) - Math.PI;
			return (float) w;
		}
	}

	private final LauncherDeckController controller;
	private final PanelTheme theme = PanelTheme.EW_OLIVE_ARMOR;
	private float openProgress;
	private boolean closing;
	private long lastFrameNs;

	public UavLauncherControlScreen(int launcherId) {
		super(Component.empty());
		this.controller = new LauncherDeckController(
			launcherId,
			Sector0ClientMod.worldState(),
			Sector0Network::send,
			id -> Sector0ClientMod.openUavMissionScreen(id, UavMissionScreen.MODE_UAV_STRIKE),
			() -> Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.UI_UAV_LAUNCH_BEEP, 0.85f, 1.0f),
			() -> {
				Minecraft mc = Minecraft.getInstance();
				return mc != null && mc.player != null
					&& RadioInteractionResolver.isIncapacitated(Sector0ClientMod.worldState(), mc.player.getId());
			},
			UavLauncherControlScreen::localPlayerHasDroneItem
		);
		this.controller.setOnPackUpClose(this::startClosing);
	}

	private static boolean localPlayerHasDroneItem(String itemId) {
		Minecraft mc = Minecraft.getInstance();
		LocalPlayer player = mc != null ? mc.player : null;
		if (player == null || itemId == null || itemId.isBlank()) {
			return false;
		}
		if (itemId.equals(EquipmentAssetRegistry.resolveHeldItemId(player.getMainHandItem()).orElse(null))
			|| itemId.equals(EquipmentAssetRegistry.resolveHeldItemId(player.getOffhandItem()).orElse(null))) {
			return true;
		}
		var inv = player.getInventory();
		int size = inv.getContainerSize();
		for (int i = 0; i < size; i++) {
			if (itemId.equals(EquipmentAssetRegistry.resolveHeldItemId(inv.getItem(i)).orElse(null))) {
				return true;
			}
		}
		return false;
	}

	@Override
	public boolean isPauseScreen() {
		return false;
	}

	@Override
	public void extractBackground(GuiGraphicsExtractor gfx) {
		// Rendered smoothly with animated dim in extractRenderState.
	}

	@Override
	public void tick() {
		Minecraft mc = this.minecraft;
		ClientWorldState ws = Sector0ClientMod.worldState();
		if (mc == null || mc.player == null || ws.localSeat().isPresent()
			|| RadioInteractionResolver.isIncapacitated(ws, mc.player.getId())) {
			closeNow();
			return;
		}
		UavLauncherClientState launcher = controller.resolveLauncher();
		if (!isWithinAutoCloseRange(launcher, mc.player.getX(), mc.player.getY(), mc.player.getZ())) {
			closeNow();
			return;
		}
		controller.refreshPlanFromMissionScreen();
	}

	@Override
	public void extractRenderState(GuiGraphicsExtractor gfx) {
		long nowNs = System.nanoTime();
		float dtSec = lastFrameNs == 0L ? 0.016f : Math.clamp((nowNs - lastFrameNs) * 1e-9f, 0.0f, 0.05f);
		lastFrameNs = nowNs;

		if (closing) {
			openProgress = Math.max(0.0f, openProgress - dtSec / CLOSE_DURATION_S);
			if (openProgress <= 0.0f) {
				closeNow();
				return;
			}
		} else if (openProgress < 1.0f) {
			openProgress = Math.min(1.0f, openProgress + dtSec / OPEN_DURATION_S);
		}

		controller.tick(dtSec);
		PanelTransform xform = Pseudo3DUiToolkit.computeBottomRiseTransform(
			this.width, this.height, PANEL_W, PANEL_H, openProgress, closing
		);
		gfx.fill(0, 0, this.width, this.height, Pseudo3DUiToolkit.applyAlpha(0xFF000000, xform.bgDimAlpha()));

		double lx = toLocalX(gfx.mouseX(), xform);
		double ly = toLocalY(gfx.mouseY(), xform);
		updateCursor(gfx, lx, ly);

		double timeSec = (System.currentTimeMillis() & 0xFFFFFL) * 0.001;
		float a = xform.alpha();

		gfx.pose().pushMatrix();
		gfx.pose().translate(xform.centerX(), xform.centerY());
		gfx.pose().scale(xform.scaleX(), xform.scaleY());
		gfx.pose().translate(-PANEL_W * 0.5f, -PANEL_H * 0.5f);

		Pseudo3DUiToolkit.drawHardwareChassis(gfx, 0, 0, PANEL_W, PANEL_H, theme, a);
		renderTopDisplayBay(gfx, a);

		controller.azmKnob().render(gfx, this.font, theme, controller.azmKnob().contains(lx, ly), controller.canRotateYaw(), 1.0f, a);
		controller.altKnob().render(gfx, this.font, theme, controller.altKnob().contains(lx, ly), true, 1.0f, a);
		controller.routeButton().render(gfx, this.font, theme, timeSec, controller.routeButton().contains(lx, ly), true, 1.0f, a);
		controller.modeButton().render(gfx, this.font, theme, timeSec, controller.modeButton().contains(lx, ly), true, 1.0f, a);
		controller.reloadButton().render(gfx, this.font, theme, timeSec, controller.reloadButton().contains(lx, ly), controller.canReload(), 1.0f, a);
		controller.packUpButton().render(gfx, this.font, theme, timeSec, controller.packUpButton().contains(lx, ly), controller.canPackUp(), 1.0f, a);
		controller.guardedLaunchToggle().render(gfx, this.font, theme, timeSec, controller.guardedLaunchToggle().contains(lx, ly), a);
		renderBottomStatusStrip(gfx, a);

		gfx.pose().popMatrix();
	}

	private void renderBottomStatusStrip(GuiGraphicsExtractor gfx, float a) {
		UavLauncherClientState launcher = controller.resolveLauncher();
		int state = launcher != null ? launcher.state() : UavLauncherClientState.STATE_EMPTY;
		int sx = 18;
		int sy = 178;
		int sw = 276;
		int sh = 18;
		gfx.fill(sx, sy, sx + sw, sy + sh, Pseudo3DUiToolkit.applyAlpha(theme.glassBgArgb(), a));
		gfx.outline(sx, sy, sw, sh, Pseudo3DUiToolkit.applyAlpha(0xFF060809, a));
		gfx.horizontalLine(sx, sx + sw - 1, sy + sh - 1, Pseudo3DUiToolkit.applyAlpha(theme.bezelRimArgb(), a));
		if (this.font != null) {
			String text = controller.reloadStatusText();
			int col = switch (state) {
				case UavLauncherClientState.STATE_EMPTY -> controller.canReload() ? 0xFFF2BE38 : 0xFFFF5A4A;
				case UavLauncherClientState.STATE_ARMED -> 0xFF56F08A;
				case UavLauncherClientState.STATE_RELOADING -> 0xFFF2BE38;
				default -> 0xFF38D4FF;
			};
			gfx.centeredText(this.font, text, sx + sw / 2, sy + 5, Pseudo3DUiToolkit.applyAlpha(col, a));
		}
	}

	private void renderTopDisplayBay(GuiGraphicsExtractor gfx, float a) {
		UavLauncherClientState launcher = controller.resolveLauncher();
		int state = launcher != null ? launcher.state() : UavLauncherClientState.STATE_EMPTY;
		boolean isLancet = launcher != null && UavAssetRegistry.ID_LANCET_3_CATAPULT.equals(launcher.specId());
		int maxCap = isLancet ? 2 : 3;
		int loaded = state == UavLauncherClientState.STATE_ARMED ? 1 : 0;
		int reserve = launcher != null ? Math.max(0, launcher.reserveDrones()) : 0;
		int totalAmmo = loaded + reserve;
		int wpCount = controller.plan().waypointCount();
		long nowMs = System.currentTimeMillis();

		// Recessed telemetry glass strip
		int gx = 18, gy = 18, gw = 276, gh = 68;
		gfx.fill(gx, gy, gx + gw, gy + gh, Pseudo3DUiToolkit.applyAlpha(theme.glassBgArgb(), a));
		gfx.outline(gx, gy, gw, gh, Pseudo3DUiToolkit.applyAlpha(0xFF060809, a));
		gfx.horizontalLine(gx, gx + gw - 1, gy + gh - 1, Pseudo3DUiToolkit.applyAlpha(theme.bezelRimArgb(), a));

		// Header status + LED dot
		String launcherTitle = isLancet ? "LANCET-3 CATAPULT" : "SHAHED-136 RAIL";
		if (this.font != null) {
			gfx.text(this.font, launcherTitle, gx + 8, gy + 6, Pseudo3DUiToolkit.applyAlpha(0xFFC8D4CC, a), false);
		}
		String stateStr = switch (state) {
			case UavLauncherClientState.STATE_ARMED -> "ARMED";
			case UavLauncherClientState.STATE_FIRING -> "FIRING";
			case UavLauncherClientState.STATE_RELOADING -> "RELOAD";
			default -> "EMPTY";
		};
		int ledCol = UavWorldRenderer.launcherLedArgb(state, nowMs);
		int statusX = gx + gw - 58;
		gfx.fill(statusX, gy + 7, statusX + 6, gy + 13, Pseudo3DUiToolkit.applyAlpha(ledCol, a));
		if (this.font != null) {
			gfx.text(this.font, stateStr, statusX + 9, gy + 6, Pseudo3DUiToolkit.applyAlpha(ledCol, a), false);
		}

		// Four crisp 7-segment boxes: AZM, ALT, AMMO, WP
		String azmTxt = String.format(Locale.ROOT, "%03d", controller.compassAzimuthDeg());
		String altTxt = String.format(Locale.ROOT, "%03d", Math.round(controller.plan().defaultCruiseAltM()));
		String ammoTxt = String.valueOf(totalAmmo);
		String wpTxt = String.valueOf(wpCount);

		drawSevenSegCell(gfx, gx + 8, gy + 20, "AZM", azmTxt, 0xFF38D4FF, a);
		drawSevenSegCell(gfx, gx + 76, gy + 20, "ALT", altTxt, 0xFFFFB238, a);
		drawSevenSegCell(gfx, gx + 144, gy + 20, "AMMO", ammoTxt, totalAmmo > 0 ? 0xFF54F278 : 0xFFFF4A2A, a);
		drawSevenSegCell(gfx, gx + 204, gy + 20, "WP", wpTxt, controller.plan().hasAnyRoutePoint() ? 0xFF56F08A : 0xFFFFCA58, a);

		// Bottom bar inside glass: ammo pips + route / reload progress bar
		Pseudo3DUiToolkit.drawLedLevelBar(
			gfx, gx + 144, gy + 50, maxCap, 14, 7, 3,
			maxCap > 0 ? totalAmmo / (float) maxCap : 0.0f,
			0xFF54F278, 0xFF54F278, a
		);
		if (state == UavLauncherClientState.STATE_RELOADING && launcher != null) {
			Pseudo3DUiToolkit.drawLedLevelBar(
				gfx, gx + 8, gy + 50, 7, 10, 7, 2,
				launcher.reloadProgress(), 0xFFF2BE38, 0, a
			);
			if (this.font != null) {
				float rem = launcher.estimatedRemainingSeconds();
				String eta = rem > 0.05f
					? String.format(Locale.ROOT, "~%.1f\u0441", rem)
					: "100%";
				gfx.text(this.font, eta, gx + 96, gy + 50, Pseudo3DUiToolkit.applyAlpha(0xFFF2BE38, a), false);
			}
		} else if (this.font != null) {
			String tgtMode = controller.plan().hasAnyRoutePoint() ? "ROUTE LOCKED" : "AUTO AZIMUTH";
			int col = controller.plan().hasAnyRoutePoint() ? 0xFF56F08A : 0xFFB0BCB4;
			gfx.text(this.font, tgtMode, gx + 8, gy + 51, Pseudo3DUiToolkit.applyAlpha(col, a), false);
		}
	}

	private void drawSevenSegCell(GuiGraphicsExtractor gfx, int x, int y, String label, String digits, int col, float a) {
		if (this.font != null) {
			gfx.text(this.font, label, x, y, Pseudo3DUiToolkit.applyAlpha(theme.labelStampArgb(), a), false);
		}
		Pseudo3DUiToolkit.drawSevenSegmentDigits(
			gfx, digits, x, y + 10, 2,
			Pseudo3DUiToolkit.applyAlpha(col, a),
			Pseudo3DUiToolkit.applyAlpha(col, a * 0.14f)
		);
	}

	private void updateCursor(GuiGraphicsExtractor gfx, double lx, double ly) {
		if (closing) {
			return;
		}
		if (controller.azmKnob().contains(lx, ly) || controller.azmKnob().isDragging()
			|| controller.altKnob().contains(lx, ly) || controller.altKnob().isDragging()) {
			gfx.requestCursor(CursorTypes.RESIZE_EW);
		} else if (controller.routeButton().contains(lx, ly)
			|| controller.modeButton().contains(lx, ly)
			|| controller.reloadButton().contains(lx, ly)
			|| controller.packUpButton().contains(lx, ly)
			|| controller.guardedLaunchToggle().contains(lx, ly)) {
			gfx.requestCursor(CursorTypes.POINTING_HAND);
		} else {
			gfx.requestCursor(CursorTypes.ARROW);
		}
	}

	@Override
	public boolean mouseClicked(MouseButtonEvent event, boolean isDoubleClick) {
		if (closing) {
			return true;
		}
		PanelTransform xform = currentTransform();
		double lx = toLocalX(event.x(), xform);
		double ly = toLocalY(event.y(), xform);
		if (event.isRightMouse() && (lx < 0.0 || lx > PANEL_W || ly < 0.0 || ly > PANEL_H)) {
			startClosing();
			return true;
		}
		int btn = event.isLeftMouse() ? 0 : (event.isRightMouse() ? 1 : event.button());
		if (controller.routeButton().mouseClicked(lx, ly, btn, true)
			|| controller.modeButton().mouseClicked(lx, ly, btn, true)
			|| controller.reloadButton().mouseClicked(lx, ly, btn, controller.canReload())
			|| controller.packUpButton().mouseClicked(lx, ly, btn, controller.canPackUp())) {
			return true;
		}
		if (btn == 0 && controller.guardedLaunchToggle().contains(lx, ly) && controller.canFire()) {
			if (controller.guardedLaunchToggle().mouseClicked(lx, ly, btn)) {
				return true;
			}
		}
		if (controller.azmKnob().mouseClicked(lx, ly, btn, controller.canRotateYaw())
			|| controller.altKnob().mouseClicked(lx, ly, btn, true)) {
			return true;
		}
		return super.mouseClicked(event, isDoubleClick);
	}

	@Override
	public boolean mouseDragged(MouseButtonEvent event, double dragX, double dragY) {
		if (closing) {
			return true;
		}
		PanelTransform xform = currentTransform();
		double lx = toLocalX(event.x(), xform);
		double ly = toLocalY(event.y(), xform);
		boolean shift = this.minecraft != null && this.minecraft.hasShiftDown();
		if (controller.azmKnob().mouseDragged(lx, ly, shift, controller.canRotateYaw())
			|| controller.altKnob().mouseDragged(lx, ly, shift, true)) {
			return true;
		}
		return super.mouseDragged(event, dragX, dragY);
	}

	@Override
	public boolean mouseReleased(MouseButtonEvent event) {
		int btn = event.isLeftMouse() ? 0 : (event.isRightMouse() ? 1 : event.button());
		boolean handled = controller.routeButton().mouseReleased(btn)
			| controller.modeButton().mouseReleased(btn)
			| controller.reloadButton().mouseReleased(btn)
			| controller.packUpButton().mouseReleased(btn)
			| controller.azmKnob().mouseReleased(btn)
			| controller.altKnob().mouseReleased(btn);
		return handled || super.mouseReleased(event);
	}

	@Override
	public boolean mouseScrolled(double mouseX, double mouseY, double scrollX, double scrollY) {
		if (closing) {
			return true;
		}
		PanelTransform xform = currentTransform();
		double lx = toLocalX(mouseX, xform);
		double ly = toLocalY(mouseY, xform);
		boolean shift = this.minecraft != null && this.minecraft.hasShiftDown();
		if (controller.azmKnob().mouseScrolled(lx, ly, scrollY, shift, controller.canRotateYaw())
			|| controller.altKnob().mouseScrolled(lx, ly, scrollY, shift, true)) {
			return true;
		}
		return super.mouseScrolled(mouseX, mouseY, scrollX, scrollY);
	}

	@Override
	public boolean keyPressed(KeyEvent event) {
		if (event.isEscape()) {
			startClosing();
			return true;
		}
		return super.keyPressed(event);
	}

	@Override
	public void onClose() {
		startClosing();
	}

	private void startClosing() {
		if (!closing) {
			closing = true;
			controller.azmKnob().mouseReleased(0);
			controller.altKnob().mouseReleased(0);
		}
	}

	private void closeNow() {
		if (this.minecraft != null && this.minecraft.gui.screen() == this) {
			this.minecraft.gui.setScreen(null);
		}
	}

	private PanelTransform currentTransform() {
		return Pseudo3DUiToolkit.computeBottomRiseTransform(
			this.width, this.height, PANEL_W, PANEL_H, openProgress, closing
		);
	}

	private static double toLocalX(double mx, PanelTransform xform) {
		return (mx - xform.centerX()) / Math.max(0.05f, xform.scaleX()) + PANEL_W * 0.5;
	}

	private static double toLocalY(double my, PanelTransform xform) {
		return (my - xform.centerY()) / Math.max(0.05f, xform.scaleY()) + PANEL_H * 0.5;
	}
}

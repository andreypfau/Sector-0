package com.sector0.client.uav;

import com.mojang.blaze3d.platform.InputConstants;
import com.mojang.blaze3d.platform.cursor.CursorTypes;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.input.Sector0Keybinds;
import com.sector0.client.medical.ui.MedicalCalloutRenderer;
import com.sector0.client.model.OrdnanceAssetRegistry;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.UavEquipmentAction;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.RadioInteractionResolver;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit;
import com.sector0.client.radio.ui.Pseudo3DUiToolkit.PanelTheme;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.uav.UavAssetRegistry.UavAssets;
import com.sector0.client.uav.UavWorkbenchPipRenderer.DraggedModulePose;
import com.sector0.client.uav.UavWorkbenchPipRenderer.ProjectedSlotHit;
import com.sector0.client.uav.UavWorkbenchPipRenderer.SlotId;
import com.sector0.client.uav.UavWorkbenchPipRenderer.TrayCardRender;
import com.sector0.client.uav.UavWorkbenchPipRenderer.UavPose;
import com.sector0.client.uav.UavWorkbenchPipRenderer.UavWorkbenchPipState;
import java.util.ArrayList;
import java.util.List;
import java.util.Objects;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.network.chat.Component;
import net.minecraft.world.phys.Vec3;

/**
 * Tactile 3D drone assembly workbench ({@code 0.34 s} lift from hand pose, unbounded 360-deg LMB orbit
 * with full upside-down {@code pitch ∈ [-180°, +180°]} flip, wheel zoom {@code 0.68..1.60},
 * olive-slate translucent side inventory tray, and {@code LMB} pull-out with {@code easeOutBack} scaling,
 * 2-axis damped pendulum inertia, magnetic slot attraction, and {@code 0.20 s} snap-seat recoil).
 */
public final class UavWorkbenchScreen extends Screen {
	public static final float OPEN_DURATION_S = 0.34f;
	public static final float CLOSE_DURATION_S = 0.26f;
	public static final float PULL_OUT_DURATION_S = 0.24f;
	public static final float SNAP_SEAT_DURATION_S = 0.20f;
	public static final float FLIP_DURATION_S = 0.32f;

	private static final float HAND_OFFSET_X = 0.36f;
	private static final float HAND_OFFSET_Y = 0.40f;
	private static final float HAND_SCALE = 0.46f;
	private static final float HAND_YAW_DEG = -32.0f;
	private static final float HAND_PITCH_DEG = 18.0f;

	private static final float CENTER_OFFSET_X = -0.04f;
	private static final float CENTER_OFFSET_Y = 0.0f;
	private static final float CENTER_SCALE = 1.0f;
	private static final float CENTER_YAW_DEG = -28.0f;
	private static final float CENTER_PITCH_DEG = 24.0f;
	private static final float BG_DIM_MAX_ALPHA = 0.56f;

	private static final float MIN_ZOOM = 0.68f;
	private static final float MAX_ZOOM = 1.60f;
	private static final int TRAY_BG_ARGB = 0x62080D11;
	private static final int TRAY_CARD_BG_ARGB = 0x6610171D;
	private static final int TRAY_CARD_HOVER_ARGB = 0x9924343E;
	private static final int TRAY_RIM_ARGB = 0x7A7A909E;

	@FunctionalInterface
	public interface ConfigSyncCallback {
		void sync(String droneId, boolean batteryInstalled, String payloadId, boolean fiberSpool);
	}

	@FunctionalInterface
	public interface LoadoutSyncCallback {
		void sync(String droneId, boolean batteryInstalled, String payloadId, int payloadCount, boolean fiberSpool);
	}

	@FunctionalInterface
	public interface ItemCounter {
		int apply(String itemId, int defaultValue);
	}

	public record TraySlotEntry(
		String itemId,
		String label,
		String slotTag,
		int inventoryCount,
		boolean installed,
		int cardX,
		int cardY,
		int cardW,
		int cardH
	) {
		public boolean contains(double mx, double my) {
			return mx >= cardX && mx < cardX + cardW && my >= cardY && my < cardY + cardH;
		}
	}

	private record CatalogModule(String itemId, String label, String slotTag, SlotId slot) {
	}

	/**
	 * Pure-Java interactive state & tactile physics controller backing {@link UavWorkbenchScreen} and tests.
	 */
	public static final class WorkbenchController {
		private final String droneId;
		private final UavAssets uavAssets;
		private final OrdnanceAssetRegistry ordRegistry;
		private final ItemCounter itemCounter;
		private final BooleanSupplier creativeSupplier;
		private final BooleanSupplier hasFreeInventorySlot;
		private final Consumer<ClientMessage> packetSender;
		private final LoadoutSyncCallback localConfigSync;
		private final Runnable soundClickSnap;
		private final List<CatalogModule> catalogModules;

		private int width = 640;
		private int height = 360;
		private float openProgress;
		private boolean closing;

		private float userYawDeg = CENTER_YAW_DEG;
		private float userPitchDeg = CENTER_PITCH_DEG;
		private float zoom = 1.0f;
		private boolean hasCustomOrbit;
		private float flipStartYawDeg;
		private float flipTargetYawDeg;
		private boolean flipInterpolatesYaw;
		private float flipStartPitchDeg;
		private float flipTargetPitchDeg;
		private float flipProgress = 1.0f;

		private float parallaxYawDeg;
		private float parallaxPitchDeg;
		private float rollDeg;
		private float breathePitchDeg;

		private boolean batteryInstalled;
		private String payloadId = "";
		private int mountedPayloadCount;
		private boolean fiberSpool;

		private boolean orbitingLmb;
		private boolean rmbClosingCandidate;
		private boolean rmbDragged;
		private double rmbDownX;
		private double rmbDownY;
		private double lastDragX;
		private double lastDragY;

		private String dragItemId;
		private boolean dragFromMounted;
		private int dragFromMountedCount;
		private float pullProgress01;
		private double dragMouseX;
		private double dragMouseY;
		private double prevStepMouseX;
		private double prevStepMouseY;
		private boolean hasPrevStepMouse;
		private float pendulumRollDeg;
		private float pendulumPitchDeg;
		private float pendulumRollVelDeg;
		private float pendulumPitchVelDeg;
		private SlotId snapTargetSlot;
		private float snapBlend01;

		private SlotId hoveredSlot;
		private SlotId snapAnimatingSlot;
		private float snapSeatProgress01 = 1.0f;
		private float recoilOffsetY;
		private float recoilVelY;
		private float traySpinPhaseDeg;

		private final double[] eyePos = {0.0, 1.62, 0.0};
		private final float[] lookDir = {0.0f, 0.0f, -1.0f};

		public WorkbenchController(
			String droneId,
			UavAssetRegistry uavRegistry,
			OrdnanceAssetRegistry ordRegistry,
			ItemCounter itemCounter,
			BooleanSupplier creativeSupplier,
			Consumer<ClientMessage> packetSender,
			ConfigSyncCallback localConfigSync,
			Runnable soundClickSnap
		) {
			this(
				droneId, uavRegistry, ordRegistry, itemCounter, creativeSupplier, () -> true, packetSender,
				localConfigSync == null ? null : (d, b, p, c, f) -> localConfigSync.sync(d, b, p, f),
				soundClickSnap
			);
		}

		public WorkbenchController(
			String droneId,
			UavAssetRegistry uavRegistry,
			OrdnanceAssetRegistry ordRegistry,
			ItemCounter itemCounter,
			BooleanSupplier creativeSupplier,
			BooleanSupplier hasFreeInventorySlot,
			Consumer<ClientMessage> packetSender,
			LoadoutSyncCallback localConfigSync,
			Runnable soundClickSnap
		) {
			this.droneId = normalizeDroneId(droneId);
			UavAssetRegistry reg = uavRegistry != null ? uavRegistry : UavAssetRegistry.shared();
			this.uavAssets = reg.tryGet(this.droneId).orElse(null);
			this.ordRegistry = ordRegistry != null ? ordRegistry : OrdnanceAssetRegistry.shared();
			this.itemCounter = itemCounter != null ? itemCounter : (id, def) -> def;
			this.creativeSupplier = creativeSupplier != null ? creativeSupplier : () -> false;
			this.hasFreeInventorySlot = hasFreeInventorySlot != null ? hasFreeInventorySlot : () -> true;
			this.packetSender = packetSender != null ? packetSender : msg -> {};
			this.localConfigSync = localConfigSync != null ? localConfigSync : (d, b, p, c, f) -> {};
			this.soundClickSnap = soundClickSnap != null ? soundClickSnap : () -> {};
			this.catalogModules = modulesForDrone(this.droneId);
		}

		public void applyInitialLocalState(
			String savedDroneId,
			boolean savedBattery,
			String savedPayload,
			int savedPayloadCount,
			boolean savedFiberSpool,
			boolean localPumaDepleted
		) {
			if (droneId.equals(savedDroneId)) {
				restoreLocalLoadout(savedBattery, savedPayload, savedPayloadCount, savedFiberSpool);
			} else if (UavAssetRegistry.ID_RQ20_PUMA.equals(droneId)) {
				restoreLocalLoadout(!localPumaDepleted, "", 0, false);
			}
		}

		public void restoreLocalLoadout(boolean battery, String payload, boolean spool) {
			int count = (payload != null && OrdnanceAssetRegistry.ID_VOG_17_DROP.equals(payload)) ? 2 : 1;
			restoreLocalLoadout(battery, payload, count, spool);
		}

		public void restoreLocalLoadout(boolean battery, String payload, int payloadCount, boolean spool) {
			this.batteryInstalled = battery;
			this.payloadId = (payload != null && !UavAssetRegistry.ID_RQ20_PUMA.equals(droneId)) ? payload : "";
			if (this.payloadId.isEmpty()) {
				this.mountedPayloadCount = 0;
			} else if (OrdnanceAssetRegistry.ID_VOG_17_DROP.equals(this.payloadId)) {
				this.mountedPayloadCount = Math.clamp(payloadCount, 1, 2);
			} else {
				this.mountedPayloadCount = 1;
			}
			this.fiberSpool = spool && UavAssetRegistry.ID_FPV_QUAD_10.equals(droneId);
		}

		public void setEyeAndLook(double x, double y, double z, float lx, float ly, float lz) {
			this.eyePos[0] = Double.isFinite(x) ? x : 0.0;
			this.eyePos[1] = Double.isFinite(y) ? y : 1.62;
			this.eyePos[2] = Double.isFinite(z) ? z : 0.0;
			this.lookDir[0] = Float.isFinite(lx) ? lx : 0.0f;
			this.lookDir[1] = Float.isFinite(ly) ? ly : 0.0f;
			this.lookDir[2] = Float.isFinite(lz) ? lz : -1.0f;
		}

		public void resize(int width, int height) {
			this.width = Math.max(1, width);
			this.height = Math.max(1, height);
		}

		public void startClosing() {
			closing = true;
			orbitingLmb = false;
			rmbClosingCandidate = false;
			rmbDragged = false;
			dragItemId = null;
		}

		public boolean isClosing() {
			return closing;
		}

		public boolean isFullyClosed() {
			return closing && openProgress <= 0.0f;
		}

		public String droneId() {
			return droneId;
		}

		public boolean batteryInstalled() {
			return batteryInstalled;
		}

		public String payloadId() {
			return payloadId;
		}

		public int mountedPayloadCount() {
			return mountedPayloadCount;
		}

		public boolean fiberSpool() {
			return fiberSpool;
		}

		public boolean isDraggingModule() {
			return dragItemId != null;
		}

		public float draggedScale() {
			if (dragItemId == null) {
				return 1.0f;
			}
			float back = easeOutBack(pullProgress01);
			return 0.32f + (1.0f - 0.32f) * back;
		}

		public float pendulumRollDeg() {
			return pendulumRollDeg;
		}

		public float pendulumPitchDeg() {
			return pendulumPitchDeg;
		}

		public SlotId hoveredTargetSlot() {
			return dragItemId != null ? snapTargetSlot : hoveredSlot;
		}

		public boolean isSnapAnimating() {
			return snapAnimatingSlot != null && snapSeatProgress01 < 1.0f;
		}

		public float zoom() {
			return zoom;
		}

		public float pitchDeg() {
			return userPitchDeg;
		}

		public float yawDeg() {
			return userYawDeg;
		}

		public void setRotation(float yawDeg, float pitchDeg) {
			this.userYawDeg = UavWorkbenchPipRenderer.wrapDeg180(yawDeg);
			this.userPitchDeg = UavWorkbenchPipRenderer.wrapDeg180(pitchDeg);
			this.flipProgress = 1.0f;
			this.flipInterpolatesYaw = false;
			this.hasCustomOrbit = true;
		}

		public void toggleFlip180() {
			boolean currentlyUpsideDown = Math.abs(UavWorkbenchPipRenderer.wrapDeg180(userPitchDeg)) > 90.0f;
			flipToSide(currentlyUpsideDown);
		}

		public void flipToSide(boolean topSide) {
			orientTo(userYawDeg, topSide ? CENTER_PITCH_DEG : (CENTER_PITCH_DEG - 180.0f), false);
		}

		private void orientTo(float targetYawDeg, float targetPitchDeg, boolean animateYaw) {
			flipStartYawDeg = userYawDeg;
			flipTargetYawDeg = UavWorkbenchPipRenderer.wrapDeg180(targetYawDeg);
			flipInterpolatesYaw = animateYaw;
			flipStartPitchDeg = userPitchDeg;
			flipTargetPitchDeg = targetPitchDeg;
			flipProgress = 0.0f;
			hasCustomOrbit = true;
		}

		public boolean isSlotAccessible(SlotId slot) {
			if (slot == null || !UavWorkbenchPipRenderer.compatibleSlotsForDrone(droneId).contains(slot)) {
				return false;
			}
			return UavWorkbenchPipRenderer.isSlotAccessible(
				droneId, slot, UavWorkbenchPipRenderer.wrapDeg180(userYawDeg), currentDisplayPitchDeg()
			);
		}

		public List<ProjectedSlotHit> projectSlotHits() {
			if (uavAssets == null) {
				return List.of();
			}
			return UavWorkbenchPipRenderer.projectSlotHits(
				uavAssets.geo(), buildPose(), 0, 0, width, height
			);
		}

		public ProjectedSlotHit projectSlotHit(SlotId slot) {
			for (ProjectedSlotHit hit : projectSlotHits()) {
				if (hit.slot() == slot) {
					return hit;
				}
			}
			return null;
		}

		public int trayPanelX() {
			int trayW = trayPanelW();
			return width - trayW - 12;
		}

		public int trayPanelY() {
			int th = trayPanelH();
			return Math.max(18, (height - th) / 2);
		}

		public int trayPanelW() {
			return 64;
		}

		public int trayPanelH() {
			int count = Math.max(1, catalogModules.size());
			int cardSz = 48;
			int gap = 5;
			int needed = 20 + count * cardSz + Math.max(0, count - 1) * gap + 8;
			return Math.min(Math.max(88, height - 42), needed);
		}

		public int[] flipButtonRect() {
			int bx = 14;
			int by = Math.max(20, height - 34);
			return new int[] {bx, by, 76, 20};
		}

		public List<TraySlotEntry> trayEntries() {
			int tx = trayPanelX();
			int ty = trayPanelY();
			int tw = trayPanelW();
			int th = trayPanelH();
			int listTop = ty + 20;
			int availH = Math.max(40, th - 26);
			int count = catalogModules.size();
			int gap = 5;
			int cardH = Math.clamp((availH - Math.max(0, count - 1) * gap) / Math.max(1, count), 34, 48);
			List<TraySlotEntry> out = new ArrayList<>(count);
			boolean creative = creativeSupplier.getAsBoolean();
			for (int i = 0; i < count; i++) {
				CatalogModule mod = catalogModules.get(i);
				int invCount = creative ? 99 : Math.max(0, itemCounter.apply(mod.itemId(), 0));
				boolean installed = isModuleInstalled(mod.itemId());
				int cy = listTop + i * (cardH + gap);
				out.add(new TraySlotEntry(
					mod.itemId(), mod.label(), mod.slotTag(),
					invCount, installed,
					tx + 8, cy, tw - 16, cardH
				));
			}
			return out;
		}

		public void step(float dtSec, double mouseX, double mouseY) {
			float safeDt = Float.isFinite(dtSec) ? Math.clamp(dtSec, 0.0f, 0.05f) : 0.016f;
			if (closing) {
				openProgress = Math.max(0.0f, openProgress - safeDt / CLOSE_DURATION_S);
			} else if (openProgress < 1.0f) {
				openProgress = Math.min(1.0f, openProgress + safeDt / OPEN_DURATION_S);
			}

			if (flipProgress < 1.0f && safeDt > 0.0f) {
				flipProgress = Math.min(1.0f, flipProgress + safeDt / FLIP_DURATION_S);
				float f = Pseudo3DUiToolkit.easeOutCubic(flipProgress);
				if (flipInterpolatesYaw) {
					float dYaw = UavWorkbenchPipRenderer.wrapDeg180(flipTargetYawDeg - flipStartYawDeg);
					userYawDeg = UavWorkbenchPipRenderer.wrapDeg180(flipStartYawDeg + dYaw * f);
				}
				userPitchDeg = UavWorkbenchPipRenderer.wrapDeg180(
					flipStartPitchDeg + (flipTargetPitchDeg - flipStartPitchDeg) * f
				);
			}

			if (snapAnimatingSlot != null && snapSeatProgress01 < 1.0f && safeDt > 0.0f) {
				snapSeatProgress01 = Math.min(1.0f, snapSeatProgress01 + safeDt / SNAP_SEAT_DURATION_S);
				if (snapSeatProgress01 >= 1.0f) {
					snapAnimatingSlot = null;
				}
			}

			// Sub-stepped springs for smooth recoil & pendulum inertia sway.
			float rem = safeDt;
			double vx = 0.0;
			double vy = 0.0;
			if (hasPrevStepMouse && safeDt > 1e-4f) {
				vx = (mouseX - prevStepMouseX) / safeDt;
				vy = (mouseY - prevStepMouseY) / safeDt;
			}
			prevStepMouseX = mouseX;
			prevStepMouseY = mouseY;
			hasPrevStepMouse = true;
			dragMouseX = mouseX;
			dragMouseY = mouseY;

			while (rem > 1e-5f) {
				float sub = Math.min(0.01f, rem);
				rem -= sub;

				// Drone snap-seat vertical recoil bounce.
				float recAccel = -320.0f * recoilOffsetY - 16.0f * recoilVelY;
				recoilVelY += recAccel * sub;
				recoilOffsetY = Math.clamp(recoilOffsetY + recoilVelY * sub, -0.05f, 0.05f);

				if (dragItemId != null) {
					float driveRoll = (float) Math.clamp(-vx * 3.8, -4200.0, 4200.0);
					float drivePitch = (float) Math.clamp(vy * 3.8, -4200.0, 4200.0);
					float rollAccel = -160.0f * pendulumRollDeg - 8.0f * pendulumRollVelDeg + driveRoll;
					float pitchAccel = -160.0f * pendulumPitchDeg - 8.0f * pendulumPitchVelDeg + drivePitch;
					pendulumRollVelDeg += rollAccel * sub;
					pendulumPitchVelDeg += pitchAccel * sub;
					pendulumRollDeg = Math.clamp(pendulumRollDeg + pendulumRollVelDeg * sub, -38.0f, 38.0f);
					pendulumPitchDeg = Math.clamp(pendulumPitchDeg + pendulumPitchVelDeg * sub, -38.0f, 38.0f);
				} else {
					pendulumRollDeg = 0.0f;
					pendulumPitchDeg = 0.0f;
					pendulumRollVelDeg = 0.0f;
					pendulumPitchVelDeg = 0.0f;
				}
			}

			if (dragItemId != null && pullProgress01 < 1.0f && safeDt > 0.0f) {
				pullProgress01 = Math.min(1.0f, pullProgress01 + safeDt / PULL_OUT_DURATION_S);
			}

			// Ambient parallax & gentle breathing (damps softly out when orbiting manually).
			float openT = currentOpenEased();
			float normX = Math.clamp((float) ((mouseX - width * 0.5f) / Math.max(1.0f, width * 0.5f)), -1.0f, 1.0f);
			float normY = Math.clamp((float) ((mouseY - height * 0.5f) / Math.max(1.0f, height * 0.5f)), -1.0f, 1.0f);
			float parGain = orbitingLmb ? 0.25f : 1.0f;
			float parAlpha = safeDt > 0.0f ? (1.0f - (float) Math.exp(-safeDt / 0.08f)) : 1.0f;
			parallaxYawDeg += (normX * 3.5f * openT * parGain - parallaxYawDeg) * parAlpha;
			parallaxPitchDeg += (-normY * 2.0f * openT * parGain - parallaxPitchDeg) * parAlpha;

			double timeSec = (System.currentTimeMillis() & 0xFFFFFL) * 0.001;
			rollDeg = (float) (Math.sin(timeSec * 1.35) * 0.55 * openT);
			breathePitchDeg = (float) (Math.cos(timeSec * 1.85) * 0.40 * openT);
			traySpinPhaseDeg = (traySpinPhaseDeg + safeDt * 34.0f) % 360.0f;

			updateHoveredAndMagneticTarget(mouseX, mouseY, safeDt);
		}

		public boolean onMouseClicked(int button, double mx, double my, boolean isDoubleClick) {
			if (closing) {
				return true;
			}
			// LMB (button 0): 1) tray card pull-out, 2) detach occupied slot, 3) 360-deg orbit left of tray.
			if (button == 0) {
				for (TraySlotEntry entry : trayEntries()) {
					if (entry.contains(mx, my)) {
						if (entry.inventoryCount() > 0) {
							startPullOut(entry.itemId(), mx, my, false, 0);
							// Auto-orient drone smoothly to expose the dragged module's target bay (rear bay for Mavic battery!).
							SlotId targetSlot = slotForItem(entry.itemId());
							if (targetSlot != null && !isSlotAccessible(targetSlot)) {
								if (UavAssetRegistry.ID_MAVIC_3T.equals(droneId) && targetSlot == SlotId.BATTERY) {
									orientTo(148.0f, 14.0f, true);
								} else {
									flipToSide(targetSlot.topSide());
								}
							}
							return true;
						}
						if (entry.installed()) {
							if (!creativeSupplier.getAsBoolean() && !hasFreeInventorySlot.getAsBoolean()) {
								return true;
							}
							SlotId curSlot = slotForItem(entry.itemId());
							if (curSlot != null) {
								int pulledQty = pulledCountForSlot(curSlot);
								unmountSlot(curSlot);
								startPullOut(entry.itemId(), mx, my, true, pulledQty);
							}
							return true;
						}
						return true;
					}
				}
				// LMB press on an already mounted drone slot detaches it into hand carry!
				ProjectedSlotHit slotHit = hitTestAccessibleSlot(mx, my, 12.0f);
				if (slotHit != null && slotHit.occupied()) {
					String pulledItem = mountedItemForSlot(slotHit.slot());
					if (pulledItem != null) {
						if (!creativeSupplier.getAsBoolean() && !hasFreeInventorySlot.getAsBoolean()) {
							return true;
						}
						int pulledQty = pulledCountForSlot(slotHit.slot());
						unmountSlot(slotHit.slot());
						startPullOut(pulledItem, mx, my, true, pulledQty);
						pullProgress01 = 1.0f;
						return true;
					}
				}
				if (mx < trayPanelX()) {
					if (isDoubleClick) {
						userYawDeg = CENTER_YAW_DEG;
						userPitchDeg = CENTER_PITCH_DEG;
						zoom = 1.0f;
						flipProgress = 1.0f;
						flipInterpolatesYaw = false;
						hasCustomOrbit = false;
						orbitingLmb = false;
						return true;
					}
					orbitingLmb = true;
					lastDragX = mx;
					lastDragY = my;
					return true;
				}
				return false;
			}

			// RMB (button 1) does NOT orbit: quick click on empty background outside the drone closes the screen.
			if (button == 1 && mx < trayPanelX()) {
				rmbClosingCandidate = true;
				rmbDragged = false;
				rmbDownX = mx;
				rmbDownY = my;
				return true;
			}
			return false;
		}

		public boolean onMouseDragged(int button, double mx, double my, double dxArg, double dyArg) {
			if (closing) {
				return true;
			}
			dragMouseX = mx;
			dragMouseY = my;
			if (button == 0 && orbitingLmb) {
				double dx = mx - lastDragX;
				double dy = my - lastDragY;
				lastDragX = mx;
				lastDragY = my;
				// Natural non-inverted grab-and-spin rotation (matches TacticalRadioScreen & MedicalInspectionScreen).
				float pitchCosSign = Math.cos(Math.toRadians(userPitchDeg)) >= 0.0 ? 1.0f : -1.0f;
				userYawDeg = UavWorkbenchPipRenderer.wrapDeg180(userYawDeg + (float) dx * 0.45f * pitchCosSign);
				userPitchDeg = UavWorkbenchPipRenderer.wrapDeg180(userPitchDeg + (float) dy * 0.45f);
				flipProgress = 1.0f;
				flipInterpolatesYaw = false;
				hasCustomOrbit = true;
				return true;
			}
			if (button == 0 && dragItemId != null) {
				return true;
			}
			if (button == 1 && rmbClosingCandidate) {
				if (!rmbDragged && Math.hypot(mx - rmbDownX, my - rmbDownY) >= 4.0) {
					rmbDragged = true;
				}
			}
			return false;
		}

		public boolean onMouseReleased(int button, double mx, double my) {
			boolean handled = false;
			if (button == 1 && rmbClosingCandidate) {
				boolean wasDragged = rmbDragged;
				rmbClosingCandidate = false;
				rmbDragged = false;
				if (!wasDragged && mx < trayPanelX() && !isInsideProjectedDrone(mx, my)) {
					startClosing();
				}
				handled = true;
			}
			if (button == 0 && orbitingLmb) {
				orbitingLmb = false;
				handled = true;
			}
			if (button == 0 && dragItemId != null) {
				dragMouseX = mx;
				dragMouseY = my;
				boolean releasedBackInTray = mx >= trayPanelX();
				if (!releasedBackInTray) {
					updateHoveredAndMagneticTarget(mx, my, 0.016f);
					if (snapTargetSlot != null
						&& isSlotAccessible(snapTargetSlot)
						&& UavWorkbenchPipRenderer.isItemCompatibleWithSlot(droneId, dragItemId, snapTargetSlot)) {
						attachModuleToSlot(dragItemId, snapTargetSlot);
					}
				}
				dragItemId = null;
				dragFromMounted = false;
				dragFromMountedCount = 0;
				snapTargetSlot = null;
				snapBlend01 = 0.0f;
				handled = true;
			}
			return handled;
		}

		public boolean onMouseScrolled(double scrollY) {
			if (closing || !Double.isFinite(scrollY) || Math.abs(scrollY) < 1e-4) {
				return false;
			}
			zoom = Math.clamp(zoom + (scrollY > 0.0 ? 0.09f : -0.09f), MIN_ZOOM, MAX_ZOOM);
			return true;
		}

		public UavPose buildPose() {
			float t = currentOpenEased();
			float offX = HAND_OFFSET_X + (CENTER_OFFSET_X - HAND_OFFSET_X) * t;
			float offY = HAND_OFFSET_Y + (CENTER_OFFSET_Y - HAND_OFFSET_Y) * t;
			float mScale = HAND_SCALE + (CENTER_SCALE - HAND_SCALE) * t;
			float yaw = hasCustomOrbit
				? (userYawDeg + parallaxYawDeg)
				: (HAND_YAW_DEG + (userYawDeg - HAND_YAW_DEG) * t + parallaxYawDeg);
			float pitch = hasCustomOrbit
				? UavWorkbenchPipRenderer.wrapDeg180(userPitchDeg + parallaxPitchDeg + breathePitchDeg)
				: (HAND_PITCH_DEG + (userPitchDeg - HAND_PITCH_DEG) * t + parallaxPitchDeg + breathePitchDeg);

			int payCount = payloadId.isEmpty() ? 0 : Math.max(1, mountedPayloadCount);

			DraggedModulePose draggedPose = dragItemId == null ? null : new DraggedModulePose(
				dragItemId,
				(float) dragMouseX,
				(float) dragMouseY,
				draggedScale(),
				pendulumRollDeg,
				pendulumPitchDeg,
				snapBlend01,
				snapTargetSlot
			);

			return new UavPose(
				droneId,
				yaw,
				pitch,
				rollDeg,
				zoom,
				offX,
				offY,
				mScale,
				recoilOffsetY,
				batteryInstalled,
				payloadId,
				payCount,
				fiberSpool,
				hoveredSlot,
				snapTargetSlot,
				snapSeatProgress01,
				snapAnimatingSlot,
				draggedPose
			);
		}

		public List<TrayCardRender> buildTrayRenders(double mouseX, double mouseY) {
			List<TraySlotEntry> entries = trayEntries();
			List<TrayCardRender> out = new ArrayList<>(entries.size());
			for (TraySlotEntry e : entries) {
				boolean hovered = e.contains(mouseX, mouseY);
				boolean enabled = e.inventoryCount() > 0 || e.installed();
				float cardSize = Math.min(36.0f, Math.min(e.cardW(), e.cardH()) - 6.0f);
				out.add(new TrayCardRender(
					e.itemId(),
					e.cardX() + e.cardW() * 0.5f,
					e.cardY() + e.cardH() * 0.5f,
					cardSize,
					hovered ? traySpinPhaseDeg * 1.8f : (-26.0f + (float) Math.sin(Math.toRadians(traySpinPhaseDeg)) * 10.0f),
					20.0f,
					hovered,
					enabled
				));
			}
			return out;
		}

		public float currentBgDimAlpha() {
			return BG_DIM_MAX_ALPHA * currentOpenEased();
		}

		private void startPullOut(String itemId, double mx, double my, boolean fromMounted, int pulledQty) {
			this.dragItemId = itemId;
			this.dragFromMounted = fromMounted;
			this.dragFromMountedCount = fromMounted ? Math.max(1, pulledQty) : 0;
			this.pullProgress01 = 0.0f;
			this.dragMouseX = mx;
			this.dragMouseY = my;
			this.prevStepMouseX = mx;
			this.prevStepMouseY = my;
			this.hasPrevStepMouse = true;
			this.pendulumRollVelDeg = -135.0f;
			this.pendulumPitchVelDeg = -55.0f;
			this.snapTargetSlot = null;
			this.snapBlend01 = 0.0f;
		}

		private void updateHoveredAndMagneticTarget(double mouseX, double mouseY, float dtSec) {
			if (uavAssets == null) {
				hoveredSlot = null;
				snapTargetSlot = null;
				snapBlend01 = 0.0f;
				return;
			}
			List<ProjectedSlotHit> hits = projectSlotHits();
			ProjectedSlotHit bestHovered = null;
			double bestHoverDist = Double.MAX_VALUE;
			ProjectedSlotHit bestSnap = null;
			double bestSnapDist = Double.MAX_VALUE;

			for (ProjectedSlotHit h : hits) {
				if (!h.accessible()) {
					continue;
				}
				double d = Math.hypot(mouseX - h.centerX(), mouseY - h.centerY());
				if (d <= h.radiusPx() + 10.0 && d < bestHoverDist) {
					bestHoverDist = d;
					bestHovered = h;
				}
				if (dragItemId != null && UavWorkbenchPipRenderer.isItemCompatibleWithSlot(droneId, dragItemId, h.slot())) {
					double snapR = Math.max(42.0, h.radiusPx() + 26.0);
					if (d <= snapR && d < bestSnapDist) {
						bestSnapDist = d;
						bestSnap = h;
					}
				}
			}

			hoveredSlot = bestHovered != null ? bestHovered.slot() : null;
			snapTargetSlot = bestSnap != null ? bestSnap.slot() : null;
			float targetBlend = bestSnap != null
				? Math.clamp(1.0f - (float) (bestSnapDist / Math.max(42.0, bestSnap.radiusPx() + 26.0)), 0.35f, 1.0f)
				: 0.0f;
			float alpha = dtSec > 0.0f ? (1.0f - (float) Math.exp(-dtSec / 0.06f)) : 1.0f;
			snapBlend01 += (targetBlend - snapBlend01) * alpha;
		}

		public boolean isInsideProjectedDrone(double mx, double my) {
			if (hitTestAccessibleSlot(mx, my, 12.0f) != null) {
				return true;
			}
			if (uavAssets == null) {
				return false;
			}
			float[] bounds = UavWorkbenchPipRenderer.projectDroneBounds(
				uavAssets.geo(), buildPose(), 0, 0, width, height
			);
			return bounds != null && mx >= bounds[0] && mx <= bounds[2] && my >= bounds[1] && my <= bounds[3];
		}

		private ProjectedSlotHit hitTestAccessibleSlot(double mx, double my, float padPx) {
			ProjectedSlotHit best = null;
			double bestDist = Double.MAX_VALUE;
			for (ProjectedSlotHit h : projectSlotHits()) {
				if (!h.accessible() || !h.contains(mx, my, padPx)) {
					continue;
				}
				double d = Math.hypot(mx - h.centerX(), my - h.centerY());
				if (d < bestDist) {
					bestDist = d;
					best = h;
				}
			}
			return best;
		}

		private void attachModuleToSlot(String itemId, SlotId slot) {
			boolean changed = false;
			switch (slot) {
				case BATTERY -> {
					if (!batteryInstalled) {
						batteryInstalled = true;
						changed = true;
					}
				}
				case PAYLOAD_MOUNT, DROP_MOUNT -> {
					int existingSame = itemId.equals(payloadId) ? mountedPayloadCount : 0;
					int invCount = Math.max(0, itemCounter.apply(itemId, 0));
					int baseCount = dragFromMounted ? dragFromMountedCount : existingSame;
					int nextCount = EquipmentAssetRegistry.ID_VOG_17_DROP.equals(itemId)
						? (creativeSupplier.getAsBoolean() ? 2 : Math.clamp((long) baseCount + invCount, 1, 2))
						: 1;
					if (!itemId.equals(payloadId) || mountedPayloadCount != nextCount) {
						payloadId = itemId;
						mountedPayloadCount = nextCount;
						changed = true;
					}
				}
				case SPOOL_MOUNT -> {
					if (!fiberSpool) {
						fiberSpool = true;
						changed = true;
					}
				}
			}
			snapAnimatingSlot = slot;
			snapSeatProgress01 = 0.0f;
			recoilVelY += (slot.topSide() ? 0.22f : -0.22f);
			soundClickSnap.run();
			if (changed || dragFromMounted) {
				emitSync();
			}
		}

		public boolean unmountSlot(SlotId slot) {
			if (slot == null || (!creativeSupplier.getAsBoolean() && !hasFreeInventorySlot.getAsBoolean())) {
				return false;
			}
			boolean changed = false;
			switch (slot) {
				case BATTERY -> {
					if (batteryInstalled) {
						batteryInstalled = false;
						changed = true;
					}
				}
				case PAYLOAD_MOUNT, DROP_MOUNT -> {
					if (!payloadId.isEmpty()) {
						payloadId = "";
						mountedPayloadCount = 0;
						changed = true;
					}
				}
				case SPOOL_MOUNT -> {
					if (fiberSpool) {
						fiberSpool = false;
						changed = true;
					}
				}
			}
			if (changed) {
				emitSync();
			}
			return changed;
		}

		private int pulledCountForSlot(SlotId slot) {
			if (slot == SlotId.PAYLOAD_MOUNT || slot == SlotId.DROP_MOUNT) {
				return Math.max(1, mountedPayloadCount);
			}
			return 1;
		}

		private SlotId slotForItem(String itemId) {
			for (CatalogModule mod : catalogModules) {
				if (mod.itemId().equals(itemId)) {
					return mod.slot();
				}
			}
			return null;
		}

		private void emitSync() {
			localConfigSync.sync(droneId, batteryInstalled, payloadId, mountedPayloadCount, fiberSpool);
			packetSender.accept(new UavEquipmentAction(
				5, 0,
				eyePos.clone(),
				lookDir.clone(),
				droneId,
				batteryInstalled,
				payloadId,
				fiberSpool
			));
		}

		private boolean isModuleInstalled(String itemId) {
			if (EquipmentAssetRegistry.ID_UAV_BATTERY.equals(itemId)) {
				return batteryInstalled;
			}
			if (OrdnanceAssetRegistry.ID_FIBER_SPOOL_MODULE.equals(itemId)) {
				return fiberSpool;
			}
			return itemId.equals(payloadId);
		}

		private String mountedItemForSlot(SlotId slot) {
			return switch (slot) {
				case BATTERY -> batteryInstalled ? EquipmentAssetRegistry.ID_UAV_BATTERY : null;
				case PAYLOAD_MOUNT, DROP_MOUNT -> payloadId.isEmpty() ? null : payloadId;
				case SPOOL_MOUNT -> fiberSpool ? OrdnanceAssetRegistry.ID_FIBER_SPOOL_MODULE : null;
			};
		}

		private float currentOpenEased() {
			return closing
				? Pseudo3DUiToolkit.easeInQuad(openProgress)
				: Pseudo3DUiToolkit.easeOutCubic(openProgress);
		}

		private float currentDisplayPitchDeg() {
			return UavWorkbenchPipRenderer.wrapDeg180(userPitchDeg);
		}

		private static List<CatalogModule> modulesForDrone(String droneId) {
			if (UavAssetRegistry.ID_FPV_QUAD_10.equals(droneId)) {
				return List.of(
					new CatalogModule(EquipmentAssetRegistry.ID_UAV_BATTERY, "АКБ LiPo 6S", "TOP", SlotId.BATTERY),
					new CatalogModule(OrdnanceAssetRegistry.ID_PG7VL_WARHEAD, "ПГ-7ВЛ КС", "UNDER", SlotId.PAYLOAD_MOUNT),
					new CatalogModule(OrdnanceAssetRegistry.ID_OG7V_WARHEAD, "ОГ-7В ОФ", "UNDER", SlotId.PAYLOAD_MOUNT),
					new CatalogModule(OrdnanceAssetRegistry.ID_FIBER_SPOOL_MODULE, "Оптоволокно", "REAR", SlotId.SPOOL_MOUNT)
				);
			}
			if (UavAssetRegistry.ID_MAVIC_3T.equals(droneId)) {
				return List.of(
					new CatalogModule(EquipmentAssetRegistry.ID_UAV_BATTERY, "АКБ Mavic", "REAR", SlotId.BATTERY),
					new CatalogModule(OrdnanceAssetRegistry.ID_VOG_17_DROP, "ВОГ-17 (×2)", "DROP", SlotId.DROP_MOUNT),
					new CatalogModule(OrdnanceAssetRegistry.ID_HEDP_DROP_MUN, "HEDP Сброс", "DROP", SlotId.DROP_MOUNT),
					new CatalogModule(OrdnanceAssetRegistry.ID_M67_FRAG_GRENADE, "M67 Граната", "DROP", SlotId.DROP_MOUNT),
					new CatalogModule(OrdnanceAssetRegistry.ID_F1_FRAG_GRENADE, "Ф-1 Граната", "DROP", SlotId.DROP_MOUNT)
				);
			}
			return List.of(
				new CatalogModule(EquipmentAssetRegistry.ID_UAV_BATTERY, "АКБ Puma", "TOP", SlotId.BATTERY)
			);
		}

		private static String normalizeDroneId(String raw) {
			if (UavAssetRegistry.ID_MAVIC_3T.equals(raw)) {
				return UavAssetRegistry.ID_MAVIC_3T;
			}
			if (UavAssetRegistry.ID_RQ20_PUMA.equals(raw)) {
				return UavAssetRegistry.ID_RQ20_PUMA;
			}
			return UavAssetRegistry.ID_FPV_QUAD_10;
		}
	}

	public static float easeOutBack(float u) {
		float t = Pseudo3DUiToolkit.clamp01(u);
		float c1 = 1.70158f;
		float c3 = c1 + 1.0f;
		float tm1 = t - 1.0f;
		return 1.0f + c3 * tm1 * tm1 * tm1 + c1 * tm1 * tm1;
	}

	private final WorkbenchController controller;
	private long lastFrameNs;

	public UavWorkbenchScreen(String droneId) {
		super(Component.empty());
		String cleanId = WorkbenchController.normalizeDroneId(droneId);
		this.controller = new WorkbenchController(
			cleanId,
			Sector0ClientMod.uavAssetRegistry(),
			OrdnanceAssetRegistry.shared(),
			UavWorkbenchScreen::countPlayerItem,
			() -> {
				Minecraft mc = Minecraft.getInstance();
				return mc != null && mc.player != null && mc.player.isCreative();
			},
			UavWorkbenchScreen::hasFreePlayerInventorySlot,
			Sector0Network::send,
			Sector0Keybinds::setLocalPreppedDroneConfig,
			() -> {
				Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.EW_MAG_CLAMP, 0.78f, 1.06f);
				Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.RADIO_TOGGLE_CLUNK, 0.65f, 1.10f);
			}
		);
		this.controller.applyInitialLocalState(
			Sector0ClientMod.localPreppedDroneId(),
			Sector0ClientMod.localPreppedBatteryInstalled(),
			Sector0ClientMod.localPreppedPayloadId(),
			Sector0ClientMod.localPreppedPayloadCount(),
			Sector0ClientMod.localPreppedFiberSpool(),
			Sector0ClientMod.isLocalPumaDepletedOfBattery()
		);
	}

	@Override
	protected void repositionElements() {
		controller.resize(this.width, this.height);
		super.repositionElements();
	}

	@Override
	public boolean isPauseScreen() {
		return false;
	}

	@Override
	public void extractBackground(GuiGraphicsExtractor gfx) {
		// Rendered smoothly with dim alpha in extractRenderState.
	}

	@Override
	public void tick() {
		Minecraft mc = this.minecraft;
		ClientWorldState ws = Sector0ClientMod.worldState();
		if (mc == null || mc.player == null) {
			closeNow();
			return;
		}
		if (ws.localSeat().isPresent() || RadioInteractionResolver.isIncapacitated(ws, mc.player.getId())) {
			closeNow();
			return;
		}
		Vec3 eye = mc.player.getEyePosition(1.0f);
		Vec3 look = mc.player.getViewVector(1.0f);
		controller.setEyeAndLook(eye.x, eye.y, eye.z, (float) look.x, (float) look.y, (float) look.z);
		if (!mc.player.isCreative() && countPlayerItem(controller.droneId(), 0) <= 0) {
			closeNow();
		}
	}

	@Override
	public void extractRenderState(GuiGraphicsExtractor gfx) {
		long nowNs = System.nanoTime();
		float dtSec = lastFrameNs == 0L ? 0.016f : Math.clamp((nowNs - lastFrameNs) * 1e-9f, 0.0f, 0.05f);
		lastFrameNs = nowNs;

		controller.resize(this.width, this.height);
		controller.step(dtSec, gfx.mouseX(), gfx.mouseY());
		if (controller.isFullyClosed()) {
			closeNow();
			return;
		}

		// Stratum 0: Background dim + translucent olive-slate glass tray cards (strictly behind 3D PiP!).
		gfx.fill(0, 0, this.width, this.height, Pseudo3DUiToolkit.applyAlpha(0xFF000000, controller.currentBgDimAlpha()));
		renderTrayBackground(gfx);
		updateCursor(gfx);

		// Stratum 1: Fullscreen RenderPearl 3D PiP pass (drone + attached modules + slot rings + tray minis + dragged item).
		UavAssets uavAssets = Sector0ClientMod.uavAssetRegistry().tryGet(controller.droneId()).orElse(null);
		if (uavAssets != null) {
			gfx.nextStratum();
			float pipScale = UavWorkbenchPipRenderer.computePipScale(uavAssets.geo(), this.width, this.height);
			gfx.guiRenderState.addPicturesInPictureState(new UavWorkbenchPipState(
				controller.buildPose(),
				controller.buildTrayRenders(gfx.mouseX(), gfx.mouseY()),
				0, 0, this.width, this.height,
				pipScale,
				null
			));
		}

		// Stratum 2: Crisp 2D labels, badges, FLIP 180 button, and slot guidance on top of 3D PiP.
		gfx.nextStratum();
		renderForegroundHud(gfx);
	}

	private void renderTrayBackground(GuiGraphicsExtractor gfx) {
		int tx = controller.trayPanelX();
		int ty = controller.trayPanelY();
		int tw = controller.trayPanelW();
		int th = controller.trayPanelH();

		boolean dropBack = controller.isDraggingModule() && gfx.mouseX() >= tx;
		gfx.fill(tx, ty, tx + tw, ty + th, dropBack ? 0x8013221A : TRAY_BG_ARGB);
		gfx.outline(tx, ty, tw, th, dropBack ? 0xCC6ED892 : TRAY_RIM_ARGB);
		gfx.horizontalLine(tx + 1, tx + tw - 2, ty + 16, 0x557A909E);

		double mx = gfx.mouseX();
		double my = gfx.mouseY();
		for (TraySlotEntry e : controller.trayEntries()) {
			boolean hov = !controller.isDraggingModule() && e.contains(mx, my);
			int bg = hov && (e.inventoryCount() > 0 || e.installed()) ? TRAY_CARD_HOVER_ARGB : TRAY_CARD_BG_ARGB;
			int rim = e.installed() ? 0xCC56F08A : (hov ? 0xCCFFCA58 : 0x55526470);
			gfx.fill(e.cardX(), e.cardY(), e.cardX() + e.cardW(), e.cardY() + e.cardH(), bg);
			gfx.outline(e.cardX(), e.cardY(), e.cardW(), e.cardH(), rim);
		}
	}

	private void renderForegroundHud(GuiGraphicsExtractor gfx) {
		if (this.font == null) {
			return;
		}
		int tx = controller.trayPanelX();
		int ty = controller.trayPanelY();
		int tw = controller.trayPanelW();
		boolean inverted = Math.abs(UavWorkbenchPipRenderer.wrapDeg180(controller.pitchDeg())) > 85.0f;
		boolean mavicRearBay = !inverted
			&& UavAssetRegistry.ID_MAVIC_3T.equals(controller.droneId())
			&& controller.isSlotAccessible(SlotId.BATTERY);
		String sideTag = inverted ? "НИЗ" : (mavicRearBay ? "ХВОСТ" : "ВЕРХ");
		int sideCol = inverted ? 0xFF56F08A : 0xFFFFCA58;
		gfx.centeredText(this.font, sideTag, tx + tw / 2, ty + 4, sideCol);

		// Compact icon-only corner badges (NO cluttered text inside cards — tooltip appears strictly on hover!)
		double mx = gfx.mouseX();
		double my = gfx.mouseY();
		TraySlotEntry hoveredEntry = null;
		for (TraySlotEntry e : controller.trayEntries()) {
			if (!controller.isDraggingModule() && e.contains(mx, my)) {
				hoveredEntry = e;
			}
			String badge = e.installed()
				? "✓"
				: (e.inventoryCount() > 0 ? ("×" + (e.inventoryCount() >= 99 ? "∞" : e.inventoryCount())) : "0");
			int badgeCol = e.installed() ? 0xFF56F08A : (e.inventoryCount() > 0 ? 0xFFD8E6EE : 0xFF5A646C);
			int bw = this.font.width(badge);
			gfx.text(this.font, badge, e.cardX() + e.cardW() - bw - 2, e.cardY() + e.cardH() - 9, badgeCol, true);
		}

		if (hoveredEntry != null) {
			String slotLabel = switch (hoveredEntry.slotTag()) {
				case "TOP" -> "Крепление: верх";
				case "REAR" -> UavAssetRegistry.ID_MAVIC_3T.equals(controller.droneId())
					? "Отсек: хвост (сзади)"
					: "Крепление: низ (хвост)";
				default -> "Крепление: низ";
			};
			String status = hoveredEntry.installed()
				? "Установлен • ЛКМ снять"
				: (hoveredEntry.inventoryCount() > 0 ? "ЛКМ — перетащить на дрон" : "Нет в инвентаре");
			int accent = hoveredEntry.installed()
				? MedicalCalloutRenderer.ACCENT_TACTICAL
				: (hoveredEntry.inventoryCount() > 0 ? MedicalCalloutRenderer.ACCENT_AMBER : 0xFF6B7680);
			int maxW = Math.max(this.font.width(hoveredEntry.label()),
				Math.max(this.font.width(slotLabel), this.font.width(status)));
			int tipW = maxW + 14;
			int tipH = 38;
			int tipX = Math.max(6, tx - tipW - 8);
			int tipY = Math.clamp(hoveredEntry.cardY() + hoveredEntry.cardH() / 2 - tipH / 2, 6, Math.max(6, this.height - tipH - 6));
			gfx.fill(tipX, tipY, tipX + tipW, tipY + tipH, 0xDF090F14);
			gfx.outline(tipX, tipY, tipW, tipH, accent);
			gfx.text(this.font, hoveredEntry.label(), tipX + 6, tipY + 4, 0xFFF0FAF4, false);
			gfx.text(this.font, slotLabel, tipX + 6, tipY + 16, 0xFFB0C4CE, false);
			gfx.text(this.font, status, tipX + 6, tipY + 26, 0xFF9AC8AE, false);
		}

		// Clean subtle bottom hint (no forced bottom-left FLIP button!)
		String controls = "ЛКМ — вращать дрон / тянуть модуль  •  Колесо — зум  •  ПКМ фон — закрыть";
		gfx.centeredText(this.font, controls, this.width / 2, this.height - 16, 0x889EB2BE);
	}

	private void updateCursor(GuiGraphicsExtractor gfx) {
		if (controller.isClosing()) {
			return;
		}
		if (controller.isDraggingModule()) {
			gfx.requestCursor(CursorTypes.POINTING_HAND);
			return;
		}
		double mx = gfx.mouseX();
		double my = gfx.mouseY();
		for (TraySlotEntry e : controller.trayEntries()) {
			if (e.contains(mx, my)) {
				gfx.requestCursor(CursorTypes.POINTING_HAND);
				return;
			}
		}
		gfx.requestCursor(CursorTypes.ARROW);
	}

	@Override
	public boolean mouseClicked(MouseButtonEvent event, boolean isDoubleClick) {
		int btn = event.isLeftMouse() ? 0 : (event.isRightMouse() ? 1 : event.button());
		if (controller.onMouseClicked(btn, event.x(), event.y(), isDoubleClick)) {
			return true;
		}
		return super.mouseClicked(event, isDoubleClick);
	}

	@Override
	public boolean mouseDragged(MouseButtonEvent event, double dragX, double dragY) {
		int btn = event.isLeftMouse() ? 0 : (event.isRightMouse() ? 1 : event.button());
		if (controller.onMouseDragged(btn, event.x(), event.y(), dragX, dragY)) {
			return true;
		}
		return super.mouseDragged(event, dragX, dragY);
	}

	@Override
	public boolean mouseReleased(MouseButtonEvent event) {
		int btn = event.isLeftMouse() ? 0 : (event.isRightMouse() ? 1 : event.button());
		if (controller.onMouseReleased(btn, event.x(), event.y())) {
			return true;
		}
		return super.mouseReleased(event);
	}

	@Override
	public boolean mouseScrolled(double mouseX, double mouseY, double scrollX, double scrollY) {
		if (controller.onMouseScrolled(scrollY)) {
			return true;
		}
		return super.mouseScrolled(mouseX, mouseY, scrollX, scrollY);
	}

	@Override
	public boolean keyPressed(KeyEvent event) {
		if (event.isEscape()) {
			controller.startClosing();
			return true;
		}
		if (event.key() == InputConstants.KEY_F) {
			controller.toggleFlip180();
			return true;
		}
		return super.keyPressed(event);
	}

	@Override
	public void onClose() {
		controller.startClosing();
	}

	private void closeNow() {
		if (this.minecraft != null && this.minecraft.gui.screen() == this) {
			this.minecraft.gui.setScreen(null);
		}
	}

	private static int countPlayerItem(String itemId, int ignoredDefault) {
		Minecraft mc = Minecraft.getInstance();
		LocalPlayer player = mc != null ? mc.player : null;
		if (player == null || itemId == null) {
			return 0;
		}
		int count = 0;
		var inv = player.getInventory();
		int size = inv.getContainerSize();
		for (int i = 0; i < size; i++) {
			var stack = inv.getItem(i);
			if (!stack.isEmpty() && itemId.equals(EquipmentAssetRegistry.resolveHeldItemId(stack).orElse(null))) {
				count += stack.getCount();
			}
		}
		return count;
	}

	private static boolean hasFreePlayerInventorySlot() {
		Minecraft mc = Minecraft.getInstance();
		LocalPlayer player = mc != null ? mc.player : null;
		if (player == null) {
			return false;
		}
		if (player.isCreative()) {
			return true;
		}
		var inv = player.getInventory();
		int limit = Math.min(36, inv.getContainerSize());
		for (int i = 0; i < limit; i++) {
			if (inv.getItem(i).isEmpty()) {
				return true;
			}
		}
		return false;
	}
}

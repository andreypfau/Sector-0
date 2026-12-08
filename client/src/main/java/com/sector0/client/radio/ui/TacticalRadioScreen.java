package com.sector0.client.radio.ui;

import com.mojang.blaze3d.platform.InputConstants;
import com.mojang.blaze3d.platform.cursor.CursorTypes;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.input.Sector0Keybinds;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Limits;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.RadioDeviceControl;
import com.sector0.client.protocol.Sector0Messages.RadioSpectrumSnapshot;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentAssetRegistry.EquipmentAssets;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.radio.RadioClientState;
import com.sector0.client.radio.RadioInteractionResolver;
import com.sector0.client.radio.ui.TacticalRadioPipRenderer.PoseState;
import com.sector0.client.radio.ui.TacticalRadioPipRenderer.TacticalRadioPipState;
import com.sector0.client.state.ClientWorldState;
import java.util.Objects;
import java.util.function.BooleanSupplier;
import java.util.function.Consumer;
import net.minecraft.client.KeyMapping;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.input.KeyEvent;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.network.chat.Component;
import net.minecraft.world.entity.HumanoidArm;
import org.joml.Matrix3x2f;

/**
 * Interactive lifted 3D tactical walkie-talkie screen ({@code 0.34 s} lift from bottom-right hand pose,
 * {@code 0.26 s} smooth retraction, background dim {@code 0 -> 0.56}, {@code ±5 deg / ±3 deg} cursor parallax,
 * damped spring antenna wobble, live LCD overlay projected onto {@code screen_glass}, and direct Z-ordered
 * 3D bone clicks, drags, wheel tuning, and {@code Left Alt} / {@code btn_ptt_side} PTT).
 */
public final class TacticalRadioScreen extends Screen {
	public static final float OPEN_DURATION_S = 0.34f;
	public static final float CLOSE_DURATION_S = 0.26f;

	private static final int LCD_VIRTUAL_W = 66;
	private static final int LCD_VIRTUAL_H = 32;
	private static final long VOL_BAR_DISPLAY_MS = 1200L;
	private static final long LOCAL_SYNC_HOLD_MS = 350L;

	// Exact perspective projection of EquipmentWorldRenderer's 1st-person held tactical_radio
	// (pos=(±0.34, -0.46, -0.64), bodyCenterY=+0.152, scale=0.82, hand FOV=70 deg -> tan(35)=0.7002)
	// so opening lifts directly out of the hand and closing lands pixel-for-pixel back in the hand.
	private static final float HAND_OFFSET_X_UNIT_ASPECT = 0.349f;
	private static final float HAND_OFFSET_Y = 0.332f;
	private static final float HAND_SCALE = 0.561f;
	private static final float HAND_YAW_DEG = -18.0f;
	private static final float HAND_PITCH_DEG = -10.0f;
	private static final float HAND_ROLL_DEG = -8.0f;

	private static final float CENTER_OFFSET_X = 0.0f;
	public static final float CENTER_OFFSET_Y = 0.14f;
	private static final float CENTER_SCALE = 1.0f;
	private static final float CENTER_YAW_DEG = -6.0f;
	private static final float CENTER_PITCH_DEG = 3.0f;

	public static final float MIN_ZOOM_SCALE = 0.68f;
	public static final float MAX_ZOOM_SCALE = 1.60f;
	private static final float ORBIT_PITCH_MIN_DEG = -68.0f;
	private static final float ORBIT_PITCH_MAX_DEG = 68.0f;
	private static final float ORBIT_YAW_DEG_PER_PX = 0.55f;
	private static final float ORBIT_PITCH_DEG_PER_PX = 0.42f;
	private static final double ORBIT_DRAG_THRESHOLD_PX = 4.0;
	private static final long DOUBLE_CLICK_RESET_MS = 320L;

	private static final float BG_DIM_MAX_ALPHA = 0.56f;
	private static final float PARALLAX_YAW_DEG = 5.0f;
	private static final float PARALLAX_PITCH_DEG = 3.0f;

	public record LiftPose(
		float offsetXNorm,
		float offsetYNorm,
		float modelScale,
		float yawDeg,
		float pitchDeg,
		float bgDimAlpha
	) {
	}

	private final RadioClientState radioState;
	private final ClientWorldState worldState;
	private final EquipmentAssets assets;
	private final Consumer<ClientMessage> packetSender;
	private final Consumer<Boolean> pttSync;
	private final BooleanSupplier incapacitatedSupplier;
	private final float[] oscScratch = new float[RadioClientState.OSCILLOSCOPE_SAMPLES];

	private float openProgress;
	private boolean closing;
	private long lastFrameNs;
	private long localControlHoldUntilMs;
	private long volBarVisibleUntilMs;

	private boolean powerOn;
	private int freqKhz = RadioClientState.DEFAULT_FREQ_KHZ;
	private float volume01 = 0.75f;
	private boolean squelchOn = true;
	private boolean scanning;

	private float knobFreqRad;
	private float knobVolRad;
	private float powerPress01;
	private float pttPress01;
	private float minusPress01;
	private float plusPress01;
	private float scanPress01;
	private float squelchPress01;
	private float minusHoldTimerS;
	private float plusHoldTimerS;
	private float scanHoldTimerS;
	private float squelchHoldTimerS;

	private float parallaxYawDeg;
	private float parallaxPitchDeg;
	private float orbitYawDeg;
	private float targetOrbitYawDeg;
	private float orbitPitchDeg;
	private float targetOrbitPitchDeg;
	private float zoomScale = 1.0f;
	private float targetZoomScale = 1.0f;
	private float rollDeg;
	private float breathePitchDeg;
	private float antennaSpringDeg;
	private float antennaVelDeg;
	private float prevOpenT;
	private float prevTotalYaw;

	private String hoveredBone;
	private String draggingBone;
	private double lastDragX;
	private double lastDragY;
	private double dragAccum;
	private boolean lmbOrbiting;
	private boolean rmbPressed;
	private boolean rmbOrbitDragged;
	private double orbitDownX;
	private double orbitDownY;
	private double orbitLastX;
	private double orbitLastY;
	private long lastEmptyLeftClickMs;
	private int knobTickCounter;
	private boolean mousePttDown;
	private boolean altPttDown;
	private boolean lastSyncedPtt;

	public TacticalRadioScreen() {
		this(
			Sector0ClientMod.radioClientState(),
			Sector0ClientMod.worldState(),
			Sector0ClientMod.equipmentAssetRegistry().tryGet(EquipmentAssetRegistry.ID_TACTICAL_RADIO).orElse(null),
			Sector0Network::send,
			Sector0Keybinds::syncExternalPttState,
			() -> {
				Minecraft mc = Minecraft.getInstance();
				return mc != null && mc.player != null
					&& RadioInteractionResolver.isIncapacitated(Sector0ClientMod.worldState(), mc.player.getId());
			}
		);
	}

	TacticalRadioScreen(
		RadioClientState radioState,
		ClientWorldState worldState,
		EquipmentAssets assets,
		Consumer<ClientMessage> packetSender,
		Consumer<Boolean> pttSync,
		BooleanSupplier incapacitatedSupplier
	) {
		super(Minecraft.getInstance(), Minecraft.getInstance() != null ? Minecraft.getInstance().font : null, Component.empty());
		this.radioState = Objects.requireNonNull(radioState, "radioState");
		this.worldState = Objects.requireNonNull(worldState, "worldState");
		this.assets = assets;
		this.packetSender = Objects.requireNonNull(packetSender, "packetSender");
		this.pttSync = Objects.requireNonNull(pttSync, "pttSync");
		this.incapacitatedSupplier = Objects.requireNonNull(incapacitatedSupplier, "incapacitatedSupplier");
		syncInitialState();
	}

	public static float computeHandOffsetX(int viewportW, int viewportH, boolean leftHand) {
		float aspect = Math.max(0.5f, Math.max(1, viewportW) / (float) Math.max(1, viewportH));
		float offsetX = Math.clamp(HAND_OFFSET_X_UNIT_ASPECT / aspect, 0.10f, 0.36f);
		return leftHand ? -offsetX : offsetX;
	}

	public static LiftPose computeLiftPose(float rawProgress, boolean closing) {
		return computeLiftPose(rawProgress, closing, 640, 360, false);
	}

	public static LiftPose computeLiftPose(
		float rawProgress,
		boolean closing,
		int viewportW,
		int viewportH,
		boolean leftHand
	) {
		float t = closing
			? Pseudo3DUiToolkit.easeInQuad(rawProgress)
			: Pseudo3DUiToolkit.easeOutCubic(rawProgress);
		float handOffsetX = computeHandOffsetX(viewportW, viewportH, leftHand);
		float handYawDeg = leftHand ? -HAND_YAW_DEG : HAND_YAW_DEG;
		float offX = handOffsetX + (CENTER_OFFSET_X - handOffsetX) * t;
		float offY = HAND_OFFSET_Y + (CENTER_OFFSET_Y - HAND_OFFSET_Y) * t;
		float scale = HAND_SCALE + (CENTER_SCALE - HAND_SCALE) * t;
		float yaw = handYawDeg + (CENTER_YAW_DEG - handYawDeg) * t;
		float pitch = HAND_PITCH_DEG + (CENTER_PITCH_DEG - HAND_PITCH_DEG) * t;
		float bgDim = BG_DIM_MAX_ALPHA * t;
		return new LiftPose(offX, offY, scale, yaw, pitch, bgDim);
	}

	private void syncInitialState() {
		powerOn = radioState.handheldPower();
		freqKhz = RadioClientState.clampFreqKhz(radioState.handheldFreqKhz());
		volume01 = Float.isFinite(radioState.handheldVol()) ? Math.clamp(radioState.handheldVol(), 0.0f, 1.0f) : 0.75f;
		squelchOn = radioState.handheldSquelch();
		scanning = powerOn && radioState.handheldScanning();

		knobFreqRad = targetKnobFreqRad();
		knobVolRad = targetKnobVolRad();
		powerPress01 = powerOn ? 1.0f : 0.0f;
		pttPress01 = radioState.handheldTx() ? 1.0f : 0.0f;
		scanPress01 = (powerOn && scanning) ? 0.68f : 0.0f;
		squelchPress01 = (powerOn && squelchOn) ? 0.68f : 0.0f;
		altPttDown = radioState.isLocalPttHeld();
		lastSyncedPtt = powerOn && !incapacitatedSupplier.getAsBoolean() && altPttDown;
	}

	@Override
	protected void repositionElements() {
		if (this.minecraft != null) {
			super.repositionElements();
		}
	}

	@Override
	public boolean isPauseScreen() {
		return false;
	}

	@Override
	public void extractBackground(GuiGraphicsExtractor gfx) {
		// Animated background dim is rendered directly in extractRenderState.
	}

	@Override
	public void tick() {
		Minecraft mc = this.minecraft;
		if (mc == null || mc.player == null) {
			closeNow();
			return;
		}
		if (worldState.localSeat().isPresent() || incapacitatedSupplier.getAsBoolean()) {
			closeNow();
			return;
		}
		String mainId = EquipmentAssetRegistry.resolveHeldItemId(mc.player.getMainHandItem()).orElse(null);
		String offId = EquipmentAssetRegistry.resolveHeldItemId(mc.player.getOffhandItem()).orElse(null);
		if (!EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(mainId)
			&& !EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(offId)) {
			closeNow();
			return;
		}

		// Sync remote server updates (e.g. SCAN progress) while preserving active drags & local grace window.
		long nowMs = System.currentTimeMillis();
		if (draggingBone == null && nowMs >= localControlHoldUntilMs) {
			powerOn = radioState.handheldPower();
			scanning = powerOn && radioState.handheldScanning();
			freqKhz = RadioClientState.clampFreqKhz(radioState.handheldFreqKhz());
			volume01 = Float.isFinite(radioState.handheldVol()) ? Math.clamp(radioState.handheldVol(), 0.0f, 1.0f) : volume01;
			squelchOn = radioState.handheldSquelch();
		}
		KeyMapping pttKey = Sector0Keybinds.radioPttKey();
		if (pttKey != null && pttKey.isUnbound()) {
			altPttDown = false;
		}
		syncPttState();
	}

	@Override
	public void extractRenderState(GuiGraphicsExtractor gfx) {
		long nowNs = System.nanoTime();
		float dtSec = lastFrameNs == 0L ? 0.016f : Math.clamp((nowNs - lastFrameNs) * 1e-9f, 0.0f, 0.05f);
		lastFrameNs = nowNs;

		stepAnimation(dtSec, gfx.mouseX(), gfx.mouseY());
		boolean finishedClosing = closing && openProgress <= 0.0f;

		LiftPose lift = currentLiftPose();
		if (lift.bgDimAlpha() > 1e-4f) {
			gfx.fill(0, 0, this.width, this.height, Pseudo3DUiToolkit.applyAlpha(0xFF000000, lift.bgDimAlpha()));
		}

		if (assets != null) {
			if (!closing) {
				updateHoverCursor(gfx);
			}

			PoseState poseState = currentPoseState();
			float basePipScale = TacticalRadioPipRenderer.computePipScale(assets.geo(), Math.max(1, this.height));
			gfx.guiRenderState.addPicturesInPictureState(new TacticalRadioPipState(
				poseState,
				lift.offsetXNorm(),
				lift.offsetYNorm(),
				effectiveModelScale(lift),
				0, 0, this.width, this.height,
				basePipScale,
				null
			));

			// Advance to next GUI stratum so the live 2D LCD overlay composites strictly over the 3D PiP quad.
			gfx.nextStratum();
			renderLcdOverlay(gfx, lift, poseState);
		}

		// Close AFTER rendering the final t=0 hand-pose frame so there is zero 1-frame blink before 1P hand resumes.
		if (finishedClosing) {
			closeNow();
		}
	}

	void stepAnimation(float dtSec, double mouseX, double mouseY) {
		float safeDt = Float.isFinite(dtSec) ? Math.clamp(dtSec, 0.0f, 0.05f) : 0.016f;
		if (closing) {
			openProgress = Math.max(0.0f, openProgress - safeDt / CLOSE_DURATION_S);
		} else if (openProgress < 1.0f) {
			openProgress = Math.min(1.0f, openProgress + safeDt / OPEN_DURATION_S);
		}

		LiftPose lift = currentLiftPose();
		float t = closing
			? Pseudo3DUiToolkit.easeInQuad(openProgress)
			: Pseudo3DUiToolkit.easeOutCubic(openProgress);

		// Smooth ±5° Y / ±3° X cursor parallax + user 360° orbit rotation + smooth scroll zoom.
		float w = Math.max(1.0f, this.width);
		float h = Math.max(1.0f, this.height);
		float normX = Math.clamp((float) ((mouseX - w * 0.5f) / (w * 0.5f)), -1.0f, 1.0f);
		float normY = Math.clamp((float) ((mouseY - h * 0.5f) / (h * 0.5f)), -1.0f, 1.0f);
		boolean activelyOrbiting = lmbOrbiting || rmbOrbitDragged;
		float targetYaw = activelyOrbiting ? 0.0f : (normX * PARALLAX_YAW_DEG * t);
		float targetPitch = activelyOrbiting ? 0.0f : (-normY * PARALLAX_PITCH_DEG * t);

		float parAlpha = safeDt > 0.0f ? (1.0f - (float) Math.exp(-safeDt / 0.08f)) : 1.0f;
		parallaxYawDeg += (targetYaw - parallaxYawDeg) * parAlpha;
		parallaxPitchDeg += (targetPitch - parallaxPitchDeg) * parAlpha;

		float orbitAlpha = safeDt > 0.0f ? (1.0f - (float) Math.exp(-safeDt / 0.055f)) : 1.0f;
		orbitYawDeg += (targetOrbitYawDeg - orbitYawDeg) * orbitAlpha;
		orbitPitchDeg += (targetOrbitPitchDeg - orbitPitchDeg) * orbitAlpha;
		zoomScale += (targetZoomScale - zoomScale) * orbitAlpha;

		double timeSec = (System.currentTimeMillis() & 0xFFFFFL) * 0.001;
		rollDeg = (float) (Math.sin(timeSec * 1.35) * 0.65 * t);
		breathePitchDeg = (float) (Math.cos(timeSec * 1.85) * 0.45 * t);

		// Damped spring whip antenna excited by lift motion & orbit/parallax yaw velocity.
		float totalYaw = parallaxYawDeg + orbitYawDeg * t;
		if (safeDt > 1e-4f) {
			float liftVel = (t - prevOpenT) / safeDt;
			float yawVel = (totalYaw - prevTotalYaw) / safeDt;
			antennaVelDeg += (-liftVel * 18.0f - yawVel * 0.22f) * safeDt;
			float accel = -95.0f * antennaSpringDeg - 7.5f * antennaVelDeg;
			antennaVelDeg += accel * safeDt;
			antennaSpringDeg = Math.clamp(antennaSpringDeg + antennaVelDeg * safeDt, -14.0f, 14.0f);
		}
		prevOpenT = t;
		prevTotalYaw = totalYaw;

		// Smooth 3D knob & button springs.
		knobFreqRad = Pseudo3DUiToolkit.stepKnobSpringAngle(knobFreqRad, targetKnobFreqRad(), safeDt);
		knobVolRad = Pseudo3DUiToolkit.stepKnobSpringAngle(knobVolRad, targetKnobVolRad(), safeDt);

		minusHoldTimerS = Math.max(0.0f, minusHoldTimerS - safeDt);
		plusHoldTimerS = Math.max(0.0f, plusHoldTimerS - safeDt);
		scanHoldTimerS = Math.max(0.0f, scanHoldTimerS - safeDt);
		squelchHoldTimerS = Math.max(0.0f, squelchHoldTimerS - safeDt);

		boolean txNow = isTxActive();
		powerPress01 = Pseudo3DUiToolkit.stepButtonSpring(powerPress01, powerOn ? 1.0f : 0.0f, safeDt);
		pttPress01 = Pseudo3DUiToolkit.stepButtonSpring(pttPress01, txNow ? 1.0f : 0.0f, safeDt);
		minusPress01 = Pseudo3DUiToolkit.stepButtonSpring(minusPress01, minusHoldTimerS > 0.0f ? 1.0f : 0.0f, safeDt);
		plusPress01 = Pseudo3DUiToolkit.stepButtonSpring(plusPress01, plusHoldTimerS > 0.0f ? 1.0f : 0.0f, safeDt);
		scanPress01 = Pseudo3DUiToolkit.stepButtonSpring(
			scanPress01, scanHoldTimerS > 0.0f ? 1.0f : ((powerOn && scanning) ? 0.68f : 0.0f), safeDt
		);
		squelchPress01 = Pseudo3DUiToolkit.stepButtonSpring(
			squelchPress01, squelchHoldTimerS > 0.0f ? 1.0f : ((powerOn && squelchOn) ? 0.68f : 0.0f), safeDt
		);

		if (assets != null && !closing && this.width > 0 && this.height > 0) {
			if (draggingBone != null) {
				hoveredBone = draggingBone;
			} else if (lmbOrbiting || rmbOrbitDragged) {
				hoveredBone = null;
			} else {
				hoveredBone = TacticalRadioPipRenderer.hitTestBone(
					assets.geo(),
					buildPoseState(lift, null),
					lift.offsetXNorm(),
					lift.offsetYNorm(),
					effectiveModelScale(lift),
					0, 0, this.width, this.height,
					mouseX, mouseY
				);
			}
		} else {
			hoveredBone = null;
		}
	}

	public LiftPose currentLiftPose() {
		int vw = this.width > 0 ? this.width : 640;
		int vh = this.height > 0 ? this.height : 360;
		return computeLiftPose(openProgress, closing, vw, vh, isHoldingInLeftHand());
	}

	public float effectiveModelScale() {
		return effectiveModelScale(currentLiftPose());
	}

	private float effectiveModelScale(LiftPose lift) {
		float t = closing
			? Pseudo3DUiToolkit.easeInQuad(openProgress)
			: Pseudo3DUiToolkit.easeOutCubic(openProgress);
		float z = 1.0f + (zoomScale - 1.0f) * t;
		return lift.modelScale() * z;
	}

	public float currentZoomScale() {
		return zoomScale;
	}

	public boolean isClosing() {
		return closing;
	}

	public PoseState currentPoseState() {
		return buildPoseState(currentLiftPose(), hoveredBone);
	}

	private PoseState buildPoseState(LiftPose lift, String hovered) {
		long nowMs = System.currentTimeMillis();
		double timeSec = (nowMs & 0xFFFFFL) * 0.001;
		boolean tx = isTxActive();
		boolean rx = powerOn && radioState.isHandheldReceiving(nowMs);
		RadioSpectrumSnapshot snap = radioState.spectrumSnapshot(RadioClientState.DEVICE_HANDHELD).orElse(null);
		boolean jammed = powerOn && snap != null && snap.jammer01() >= 0.35f;
		int ledArgb = EquipmentWorldRenderer.tacticalRadioLedArgb(powerOn, tx, rx, jammed, nowMs);
		float swayDeg = antennaSpringDeg + (float) (Math.sin(timeSec * 2.4) * 1.15);
		float t = closing
			? Pseudo3DUiToolkit.easeInQuad(openProgress)
			: Pseudo3DUiToolkit.easeOutCubic(openProgress);

		boolean leftHand = isHoldingInLeftHand();
		float handRollDeg = (leftHand ? -HAND_ROLL_DEG : HAND_ROLL_DEG) * (1.0f - t);

		return new PoseState(
			lift.yawDeg() + parallaxYawDeg * t + orbitYawDeg * t,
			Math.clamp(lift.pitchDeg() + parallaxPitchDeg * t + orbitPitchDeg * t + breathePitchDeg, -80.0f, 80.0f),
			rollDeg + handRollDeg,
			knobFreqRad,
			knobVolRad,
			swayDeg,
			powerPress01,
			pttPress01,
			minusPress01,
			plusPress01,
			scanPress01,
			squelchPress01,
			ledArgb,
			powerOn,
			hovered
		);
	}

	private void renderLcdOverlay(GuiGraphicsExtractor gfx, LiftPose lift, PoseState poseState) {
		if (this.width <= 0 || this.height <= 0) {
			return;
		}
		float[] quad = TacticalRadioPipRenderer.projectScreenGlassQuad(
			assets.geo(),
			poseState,
			lift.offsetXNorm(),
			lift.offsetYNorm(),
			effectiveModelScale(lift),
			0, 0, this.width, this.height
		);
		float tlX = quad[0], tlY = quad[1];
		float trX = quad[2], trY = quad[3];
		float blX = quad[6], blY = quad[7];

		float m00 = (trX - tlX) / LCD_VIRTUAL_W;
		float m01 = (trY - tlY) / LCD_VIRTUAL_W;
		float m10 = (blX - tlX) / LCD_VIRTUAL_H;
		float m11 = (blY - tlY) / LCD_VIRTUAL_H;
		float det = m00 * m11 - m01 * m10;
		// Backface-cull the 2D LCD overlay cleanly when user rotates the radio past ~90 deg to inspect the rear.
		if (!Float.isFinite(det) || det <= 1e-4f) {
			return;
		}

		long nowMs = System.currentTimeMillis();
		double timeSec = (nowMs & 0xFFFFFL) * 0.001;
		RadioSpectrumSnapshot snap = powerOn
			? radioState.spectrumSnapshot(RadioClientState.DEVICE_HANDHELD).orElse(null)
			: null;
		float signalQ = snap != null ? snap.signalQ() : 0.0f;
		float jammer01 = snap != null ? snap.jammer01() : 0.0f;
		boolean tx = isTxActive();
		boolean rx = powerOn && radioState.isHandheldReceiving(nowMs);
		if (powerOn) {
			radioState.copyRecentOscilloscopeSamples(oscScratch);
		}

		gfx.pose().pushMatrix();
		gfx.pose().mul(new Matrix3x2f(m00, m01, m10, m11, tlX, tlY));

		if (!powerOn) {
			// Off state: dark matte unpowered LCD glass with subtle glass diagonal sheen.
			gfx.fill(0, 0, LCD_VIRTUAL_W, LCD_VIRTUAL_H, 0xFF131914);
			for (int i = 0; i < 12; i += 2) {
				gfx.fill(2 + i, 1, 3 + i, Math.max(2, 13 - i), 0x12FFFFFF);
			}
		} else {
			int bgCol = jammer01 >= 0.40f ? 0xFF221A10 : 0xFF172B19;
			int primaryCol = jammer01 >= 0.40f ? 0xFFFFB240 : 0xFFA4F872;
			int dimSegCol = Pseudo3DUiToolkit.applyAlpha(primaryCol, 0.16f);

			gfx.fill(0, 0, LCD_VIRTUAL_W, LCD_VIRTUAL_H, bgCol);
			gfx.outline(0, 0, LCD_VIRTUAL_W, LCD_VIRTUAL_H, 0xFF0A140C);

			// Top tiny icon strip (zero verbose text): RX/TX wave glyph, SQL lock glyph, SCAN/VOL bar.
			drawLcdWaveGlyph(gfx, 3, 2, tx, rx, jammer01 >= 0.35f, primaryCol);
			if (squelchOn) {
				drawLcdLockGlyph(gfx, 16, 2, 0xFFFFC448);
			}
			if (scanning) {
				float pulse = Pseudo3DUiToolkit.computePulse01(timeSec);
				gfx.fill(26, 2, 33, 6, Pseudo3DUiToolkit.applyAlpha(0xFF56DCF2, pulse));
				gfx.fill(28, 3, 31, 5, 0xFFFFFFFF);
			}
			if (nowMs < volBarVisibleUntilMs) {
				int segs = 6;
				int litSegs = Math.clamp(Math.round(volume01 * segs), 0, segs);
				for (int i = 0; i < segs; i++) {
					int sx = 39 + i * 4;
					gfx.fill(sx, 2, sx + 3, 6, i < litSegs ? primaryCol : Pseudo3DUiToolkit.applyAlpha(primaryCol, 0.22f));
				}
			}

			// Crisp 7-segment frequency digits centered on LCD.
			String freqLabel = Pseudo3DUiToolkit.formatFreqLabel(freqKhz);
			int segScale = 2;
			int textW = Pseudo3DUiToolkit.measureSevenSegmentWidth(freqLabel, segScale);
			int digitsX = (LCD_VIRTUAL_W - textW) / 2;
			int digitsCol = tx ? 0xFFFF684C : primaryCol;
			Pseudo3DUiToolkit.drawSevenSegmentDigits(gfx, freqLabel, digitsX, 7, segScale, digitsCol, dimSegCol);

			// Live PCM mini-wave + 5-bar S-meter (strictly zero enemy frequency peaks!).
			RadioWaveVisualizer.renderMiniLcdWave(
				gfx, 2, 22, LCD_VIRTUAL_W - 4, 9,
				oscScratch, signalQ, jammer01, true, tx, primaryCol, timeSec
			);
		}

		gfx.pose().popMatrix();
	}

	private static void drawLcdWaveGlyph(
		GuiGraphicsExtractor gfx,
		int x,
		int y,
		boolean tx,
		boolean rx,
		boolean jammed,
		int primaryCol
	) {
		int col = jammed ? 0xFFFF5238 : (tx ? 0xFFFF4A3A : (rx ? 0xFF5CFF88 : Pseudo3DUiToolkit.applyAlpha(primaryCol, 0.45f)));
		gfx.fill(x, y + 3, x + 2, y + 5, col);
		gfx.fill(x + 3, y + 2, x + 4, y + 5, col);
		if (tx || rx || jammed) {
			gfx.fill(x + 5, y + 1, x + 6, y + 5, col);
			gfx.fill(x + 7, y, x + 8, y + 5, col);
		}
	}

	private static void drawLcdLockGlyph(GuiGraphicsExtractor gfx, int x, int y, int color) {
		gfx.fill(x + 1, y, x + 4, y + 1, color);
		gfx.fill(x + 1, y + 1, x + 2, y + 2, color);
		gfx.fill(x + 3, y + 1, x + 4, y + 2, color);
		gfx.fill(x, y + 2, x + 5, y + 5, color);
	}

	private void updateHoverCursor(GuiGraphicsExtractor gfx) {
		if (lmbOrbiting || rmbOrbitDragged) {
			gfx.requestCursor(CursorTypes.RESIZE_ALL);
			return;
		}
		String active = draggingBone != null ? draggingBone : hoveredBone;
		if (TacticalRadioPipRenderer.BONE_KNOB_FREQ.equals(active)
			|| TacticalRadioPipRenderer.BONE_KNOB_VOL.equals(active)) {
			gfx.requestCursor(CursorTypes.RESIZE_EW);
		} else if (active != null) {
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
		if (assets == null) {
			return super.mouseClicked(event, isDoubleClick);
		}
		if (event.isRightMouse()) {
			rmbPressed = true;
			rmbOrbitDragged = false;
			orbitDownX = event.x();
			orbitDownY = event.y();
			orbitLastX = event.x();
			orbitLastY = event.y();
			return true;
		}
		LiftPose lift = currentLiftPose();
		String hit = TacticalRadioPipRenderer.hitTestBone(
			assets.geo(),
			buildPoseState(lift, hoveredBone),
			lift.offsetXNorm(),
			lift.offsetYNorm(),
			effectiveModelScale(lift),
			0, 0, Math.max(1, this.width), Math.max(1, this.height),
			event.x(), event.y()
		);
		if (!event.isLeftMouse()) {
			return super.mouseClicked(event, isDoubleClick);
		}
		if (hit == null) {
			long nowMs = System.currentTimeMillis();
			if (isDoubleClick || nowMs - lastEmptyLeftClickMs <= DOUBLE_CLICK_RESET_MS) {
				resetInspectView();
				lastEmptyLeftClickMs = 0L;
			} else {
				lastEmptyLeftClickMs = nowMs;
			}
			lmbOrbiting = true;
			orbitLastX = event.x();
			orbitLastY = event.y();
			return true;
		}

		hoveredBone = hit;
		switch (hit) {
			case TacticalRadioPipRenderer.BONE_BTN_POWER_SIDE -> togglePower();
			case TacticalRadioPipRenderer.BONE_BTN_PTT_SIDE -> {
				if (powerOn && !incapacitatedSupplier.getAsBoolean()) {
					mousePttDown = true;
					syncPttState();
				}
			}
			case TacticalRadioPipRenderer.BONE_BTN_STEP_MINUS -> {
				if (powerOn) {
					minusHoldTimerS = 0.065f;
					adjustFrequencySteps(-1, isShiftHeld(), false);
				}
			}
			case TacticalRadioPipRenderer.BONE_BTN_STEP_PLUS -> {
				if (powerOn) {
					plusHoldTimerS = 0.065f;
					adjustFrequencySteps(1, isShiftHeld(), false);
				}
			}
			case TacticalRadioPipRenderer.BONE_BTN_SCAN -> {
				if (powerOn) {
					scanHoldTimerS = 0.065f;
					toggleScan();
				}
			}
			case TacticalRadioPipRenderer.BONE_BTN_SQUELCH -> {
				if (powerOn) {
					squelchHoldTimerS = 0.065f;
					toggleSquelch();
				}
			}
			case TacticalRadioPipRenderer.BONE_KNOB_FREQ, TacticalRadioPipRenderer.BONE_KNOB_VOL -> {
				if (powerOn) {
					draggingBone = hit;
					lastDragX = event.x();
					lastDragY = event.y();
					dragAccum = 0.0;
				}
			}
			default -> {
				return false;
			}
		}
		return true;
	}

	@Override
	public boolean mouseDragged(MouseButtonEvent event, double dragX, double dragY) {
		if (closing) {
			return true;
		}
		if (draggingBone != null) {
			double dx = event.x() - lastDragX;
			double dy = event.y() - lastDragY;
			lastDragX = event.x();
			lastDragY = event.y();
			if (!powerOn) {
				return true;
			}
			boolean shift = isShiftHeld();
			dragAccum += (-dy + dx * 0.35);
			double pxPerStep = shift ? 7.5 : 5.5;
			int steps = 0;
			while (dragAccum >= pxPerStep) {
				dragAccum -= pxPerStep;
				steps++;
			}
			while (dragAccum <= -pxPerStep) {
				dragAccum += pxPerStep;
				steps--;
			}
			if (steps != 0) {
				if (TacticalRadioPipRenderer.BONE_KNOB_FREQ.equals(draggingBone)) {
					adjustFrequencySteps(steps, shift, true);
				} else if (TacticalRadioPipRenderer.BONE_KNOB_VOL.equals(draggingBone)) {
					adjustVolumeSteps(steps);
				}
			}
			return true;
		}
		if (rmbPressed || lmbOrbiting) {
			double dx = event.x() - orbitLastX;
			double dy = event.y() - orbitLastY;
			orbitLastX = event.x();
			orbitLastY = event.y();
			if (rmbPressed && !rmbOrbitDragged
				&& Math.hypot(event.x() - orbitDownX, event.y() - orbitDownY) >= ORBIT_DRAG_THRESHOLD_PX) {
				rmbOrbitDragged = true;
			}
			if (lmbOrbiting || rmbOrbitDragged) {
				targetOrbitYawDeg += (float) (dx * ORBIT_YAW_DEG_PER_PX);
				targetOrbitPitchDeg = Math.clamp(
					targetOrbitPitchDeg + (float) (dy * ORBIT_PITCH_DEG_PER_PX),
					ORBIT_PITCH_MIN_DEG,
					ORBIT_PITCH_MAX_DEG
				);
			}
			return true;
		}
		return super.mouseDragged(event, dragX, dragY);
	}

	@Override
	public boolean mouseReleased(MouseButtonEvent event) {
		boolean handled = false;
		if (event.isRightMouse() && rmbPressed) {
			boolean wasDrag = rmbOrbitDragged;
			rmbPressed = false;
			rmbOrbitDragged = false;
			if (!wasDrag) {
				startClosing();
			}
			return true;
		}
		if (event.isLeftMouse()) {
			if (lmbOrbiting) {
				lmbOrbiting = false;
				handled = true;
			}
			if (mousePttDown) {
				mousePttDown = false;
				syncPttState();
				handled = true;
			}
			if (draggingBone != null) {
				draggingBone = null;
				dragAccum = 0.0;
				handled = true;
			}
		}
		return handled || super.mouseReleased(event);
	}

	@Override
	public boolean mouseScrolled(double mouseX, double mouseY, double scrollX, double scrollY) {
		if (closing || assets == null || !Double.isFinite(scrollY) || Math.abs(scrollY) < 1e-4) {
			return true;
		}
		LiftPose lift = currentLiftPose();
		String hit = TacticalRadioPipRenderer.hitTestBone(
			assets.geo(),
			buildPoseState(lift, hoveredBone),
			lift.offsetXNorm(),
			lift.offsetYNorm(),
			effectiveModelScale(lift),
			0, 0, Math.max(1, this.width), Math.max(1, this.height),
			mouseX, mouseY
		);
		int dir = scrollY > 0.0 ? 1 : -1;
		if (powerOn && TacticalRadioPipRenderer.BONE_KNOB_FREQ.equals(hit)) {
			adjustFrequencySteps(dir, isShiftHeld(), true);
			return true;
		}
		if (powerOn && TacticalRadioPipRenderer.BONE_KNOB_VOL.equals(hit)) {
			adjustVolumeSteps(dir);
			return true;
		}
		// Off-knob scroll smoothly zooms the 3D radio inspect view.
		targetZoomScale = Math.clamp(targetZoomScale + dir * 0.10f, MIN_ZOOM_SCALE, MAX_ZOOM_SCALE);
		return true;
	}

	@Override
	public boolean keyPressed(KeyEvent event) {
		if (event.isEscape()) {
			startClosing();
			return true;
		}
		if (event.key() == InputConstants.KEY_R) {
			resetInspectView();
			return true;
		}
		if (matchesPttKey(event)) {
			altPttDown = true;
			syncPttState();
			return true;
		}
		return super.keyPressed(event);
	}

	@Override
	public boolean keyReleased(KeyEvent event) {
		if (matchesPttKey(event)) {
			altPttDown = false;
			syncPttState();
			return true;
		}
		return super.keyReleased(event);
	}

	@Override
	public void onClose() {
		startClosing();
	}

	@Override
	public void removed() {
		mousePttDown = false;
		altPttDown = false;
		draggingBone = null;
		lmbOrbiting = false;
		rmbPressed = false;
		rmbOrbitDragged = false;
		syncPttState();
		super.removed();
	}

	private void resetInspectView() {
		targetOrbitYawDeg = 0.0f;
		targetOrbitPitchDeg = 0.0f;
		targetZoomScale = 1.0f;
	}

	private void startClosing() {
		if (!closing) {
			closing = true;
			// Wrap accumulated 360-deg orbit yaw to [-180, 180] so closing unwinds by the shortest smooth arc.
			orbitYawDeg = wrapDegrees(orbitYawDeg);
			targetOrbitYawDeg = orbitYawDeg;
			targetOrbitPitchDeg = orbitPitchDeg;
			targetZoomScale = zoomScale;
			mousePttDown = false;
			draggingBone = null;
			lmbOrbiting = false;
			rmbPressed = false;
			rmbOrbitDragged = false;
			syncPttState();
		}
	}

	private boolean isHoldingInLeftHand() {
		Minecraft mc = this.minecraft;
		if (mc == null || mc.player == null) {
			return false;
		}
		HumanoidArm mainArm = mc.options != null ? mc.options.mainHand().get() : HumanoidArm.RIGHT;
		String mainId = EquipmentAssetRegistry.resolveHeldItemId(mc.player.getMainHandItem()).orElse(null);
		if (EquipmentAssetRegistry.ID_TACTICAL_RADIO.equals(mainId)) {
			return mainArm == HumanoidArm.LEFT;
		}
		return mainArm == HumanoidArm.RIGHT;
	}

	private static float wrapDegrees(float deg) {
		if (!Float.isFinite(deg)) {
			return 0.0f;
		}
		float wrapped = deg % 360.0f;
		if (wrapped > 180.0f) {
			wrapped -= 360.0f;
		} else if (wrapped < -180.0f) {
			wrapped += 360.0f;
		}
		return wrapped;
	}

	private void closeNow() {
		mousePttDown = false;
		altPttDown = false;
		draggingBone = null;
		lmbOrbiting = false;
		rmbPressed = false;
		rmbOrbitDragged = false;
		syncPttState();
		if (this.minecraft != null && this.minecraft.gui.screen() == this) {
			this.minecraft.gui.setScreen(null);
		}
	}

	private void togglePower() {
		powerOn = !powerOn;
		if (!powerOn) {
			scanning = false;
			mousePttDown = false;
			syncPttState();
			Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.RADIO_POWER_OFF, 0.85f, 1.0f);
		} else {
			Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.RADIO_POWER_ON, 0.85f, 1.0f);
			syncPttState();
		}
		commitControl(false);
	}

	private void toggleScan() {
		scanning = !scanning;
		Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.RADIO_BUTTON_PRESS, 0.78f, 1.0f);
		commitControl(true);
	}

	private void toggleSquelch() {
		squelchOn = !squelchOn;
		Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.RADIO_BUTTON_PRESS, 0.78f, squelchOn ? 1.06f : 0.94f);
		commitControl(false);
	}

	private void adjustFrequencySteps(int steps, boolean fineShift, boolean knobClick) {
		if (!powerOn || steps == 0) {
			return;
		}
		int next = Pseudo3DUiToolkit.quantizeFreqStep(freqKhz, steps, fineShift);
		if (next != freqKhz) {
			freqKhz = next;
			scanning = false;
			commitControl(false);
		}
		if (knobClick) {
			playKnobTick();
		} else {
			Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.RADIO_BUTTON_PRESS, 0.74f, 1.0f);
		}
	}

	private void adjustVolumeSteps(int steps) {
		if (!powerOn || steps == 0) {
			return;
		}
		float next = Math.clamp(Math.round((volume01 + steps * 0.05f) * 20.0f) / 20.0f, 0.0f, 1.0f);
		if (Math.abs(next - volume01) > 1e-4f) {
			volume01 = next;
			commitControl(false);
		}
		volBarVisibleUntilMs = System.currentTimeMillis() + VOL_BAR_DISPLAY_MS;
		playKnobTick();
	}

	private void playKnobTick() {
		knobTickCounter = (knobTickCounter + 1) & 3;
		Sector0AudioEngine.playRadioUiSound(Sector0AudioEngine.RADIO_KNOB_TICK, 0.74f, 0.94f + knobTickCounter * 0.04f);
	}

	private void commitControl(boolean scanRequest) {
		localControlHoldUntilMs = System.currentTimeMillis() + LOCAL_SYNC_HOLD_MS;
		radioState.updateLocalHandheldControl(powerOn, freqKhz, volume01, squelchOn);
		packetSender.accept(new RadioDeviceControl(
			RadioClientState.DEVICE_HANDHELD,
			0,
			powerOn,
			freqKhz,
			volume01,
			squelchOn,
			scanRequest
		));
	}

	private void syncPttState() {
		boolean want = powerOn && !incapacitatedSupplier.getAsBoolean() && (mousePttDown || altPttDown);
		if (want != lastSyncedPtt) {
			lastSyncedPtt = want;
			pttSync.accept(want);
		}
	}

	private boolean isTxActive() {
		if (!powerOn || incapacitatedSupplier.getAsBoolean()) {
			return false;
		}
		return radioState.handheldTx() || lastSyncedPtt;
	}

	private boolean matchesPttKey(KeyEvent event) {
		KeyMapping key = Sector0Keybinds.radioPttKey();
		if (key != null) {
			return key.matches(event);
		}
		return event.key() == InputConstants.KEY_LALT;
	}

	private boolean isShiftHeld() {
		return this.minecraft != null && this.minecraft.hasShiftDown();
	}

	private float targetKnobFreqRad() {
		float norm = (freqKhz - Sector0Limits.RADIO_FREQ_MIN_KHZ)
			/ (float) (Sector0Limits.RADIO_FREQ_MAX_KHZ - Sector0Limits.RADIO_FREQ_MIN_KHZ);
		return norm * (float) (Math.PI * 16.0);
	}

	private float targetKnobVolRad() {
		return (float) Math.toRadians(-135.0 + volume01 * 270.0);
	}
}

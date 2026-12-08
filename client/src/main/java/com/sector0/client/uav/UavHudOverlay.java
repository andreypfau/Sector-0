package com.sector0.client.uav;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.hud.Sector0HudRenderer;
import com.sector0.client.input.VehicleInputController;
import com.sector0.client.map.ArtilleryStrategicCamera;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.FpvLinkTelemetry;
import com.sector0.client.protocol.Sector0Messages.LaserSpotBlip;
import com.sector0.client.protocol.Sector0Messages.TacticalMapSnapshot;
import com.sector0.client.protocol.Sector0Messages.UavStateEntry;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.render.InterpolationMath;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.FiberFilamentClientState;
import com.sector0.client.state.ClientWorldState.UavClientEntity;
import com.sector0.client.state.ClientWorldState.UavClientEntity.UavSnapshotBracket;
import com.sector0.client.uav.UavCameraState.CameraFeedMode;
import java.util.List;
import java.util.Locale;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import net.minecraft.world.level.ClipContext;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix4f;
import org.joml.Vector3fc;

/**
 * Tactical HUD overlays for live UAV camera feeds ({@code fpv_quad_10}, {@code mavic_3t},
 * {@code lancet_3}, {@code rq20_puma}) plus compact on-foot infantry mini-HUDs for grenade
 * pin-pull/cooking and active carried {@code ew_jammer_dome}.
 */
public final class UavHudOverlay {
	public static final float MAVIC_DRIFT_LEAD_FACTOR = 0.88f;
	public static final float MAVIC_AIRBURST_MIN_AGL_M = 66.0f;
	public static final float MAVIC_AIRBURST_MAX_AGL_M = 78.0f;
	public static final float GRAVITY_MPS2 = 9.81f;
	private static final float FALLBACK_DRAG_TIME_FACTOR = 1.03f;

	private static final int PILL_BG = 0x7A080D12;
	private static final int PILL_WARN_BG = 0x9C240B0D;
	private static final int HAIRLINE = 0x7790A8B8;
	private static final int SHADOW = 0xAA04070A;
	private static final int TEXT_BRIGHT = 0xFFEBF2F7;
	private static final int TEXT_MUTED = 0xFF98A8B4;
	private static final int COLOR_READY = 0xFF4BE365;
	private static final int COLOR_WARN = 0xFFF2BE38;
	private static final int COLOR_ALERT = 0xFFE84242;
	private static final int COLOR_CYAN = 0xFF56DCF2;

	private static final Matrix4f LATCHED_VIEW_PROJ = new Matrix4f();
	private static double latchedCamX;
	private static double latchedCamY;
	private static double latchedCamZ;
	private static int latchedGuiW = 1;
	private static int latchedGuiH = 1;
	private static boolean hasLatchedMatrices;

	private UavHudOverlay() {
	}

	public static void latchCameraMatrices(CameraRenderState camState, int guiWidth, int guiHeight) {
		if (camState == null || camState.pos == null
			|| camState.projectionMatrix == null || camState.viewRotationMatrix == null
			|| guiWidth <= 0 || guiHeight <= 0) {
			return;
		}
		Matrix4f viewProj = new Matrix4f(camState.projectionMatrix).mul(camState.viewRotationMatrix);
		float det = viewProj.determinant();
		if (!Float.isFinite(det) || Math.abs(det) <= 1e-12f) {
			hasLatchedMatrices = false;
			return;
		}
		LATCHED_VIEW_PROJ.set(viewProj);
		latchedCamX = camState.pos.x;
		latchedCamY = camState.pos.y;
		latchedCamZ = camState.pos.z;
		latchedGuiW = guiWidth;
		latchedGuiH = guiHeight;
		hasLatchedMatrices = true;
	}

	public static void clearMatrices() {
		hasLatchedMatrices = false;
	}

	public static float[] projectWorldToGui(double wx, double wy, double wz) {
		if (!hasLatchedMatrices) {
			return null;
		}
		return ArtilleryStrategicCamera.projectWorldToGui(
			LATCHED_VIEW_PROJ,
			latchedCamX, latchedCamY, latchedCamZ,
			latchedGuiW, latchedGuiH,
			wx, wy, wz
		);
	}

	public static float[] computeDriftLeadOffsetMeters(float velX, float velZ, float tFallS) {
		float vx = Float.isFinite(velX) ? velX : 0.0f;
		float vz = Float.isFinite(velZ) ? velZ : 0.0f;
		float t = Float.isFinite(tFallS) && tFallS > 0.0f ? tFallS : 0.0f;
		return new float[] {
			vx * t * MAVIC_DRIFT_LEAD_FACTOR,
			vz * t * MAVIC_DRIFT_LEAD_FACTOR
		};
	}

	public static double[] computeMavicDriftImpactWorldPos(
		double uavX,
		double uavY,
		double uavZ,
		float velX,
		float velZ,
		float aglM,
		float tFallS
	) {
		float[] d = computeDriftLeadOffsetMeters(velX, velZ, tFallS);
		double safeAgl = Double.isFinite(aglM) ? Math.max(0.0, aglM) : 0.0;
		return new double[] {
			(Double.isFinite(uavX) ? uavX : 0.0) + d[0],
			(Double.isFinite(uavY) ? uavY : 0.0) - safeAgl,
			(Double.isFinite(uavZ) ? uavZ : 0.0) + d[1]
		};
	}

	/**
	 * Computes frame-rate interpolated Mavic {@code DRIFT LEAD} ground impact position between
	 * {@code bracket.prev()} and {@code bracket.next()} using {@code bracket.alpha()}, matching
	 * {@link UavCameraState#computeCameraPose} so the ring never steps at 20 Hz.
	 */
	public static double[] computeInterpolatedMavicDriftImpactWorldPos(
		UavSnapshotBracket bracket,
		float aglM,
		float tFallS
	) {
		if (bracket == null || bracket.prev() == null || bracket.next() == null) {
			return null;
		}
		UavStateEntry prev = bracket.prev();
		UavStateEntry next = bracket.next();
		float alpha = bracket.alpha();
		double uavX = InterpolationMath.lerp(prev.pos()[0], next.pos()[0], alpha);
		double uavY = InterpolationMath.lerp(prev.pos()[1], next.pos()[1], alpha);
		double uavZ = InterpolationMath.lerp(prev.pos()[2], next.pos()[2], alpha);
		float vx = InterpolationMath.lerp(prev.vel()[0], next.vel()[0], alpha);
		float vz = InterpolationMath.lerp(prev.vel()[2], next.vel()[2], alpha);
		return computeMavicDriftImpactWorldPos(uavX, uavY, uavZ, vx, vz, aglM, tFallS);
	}

	public static float computeMavicFallTimeS(float aglM, float serverDropFallTimeS) {
		if (Float.isFinite(serverDropFallTimeS) && serverDropFallTimeS > 0.01f) {
			return serverDropFallTimeS;
		}
		if (!Float.isFinite(aglM) || aglM <= 0.05f) {
			return 0.0f;
		}
		return (float) (Math.sqrt(2.0 * aglM / GRAVITY_MPS2) * FALLBACK_DRAG_TIME_FACTOR);
	}

	public static boolean isMavicAirburstCapablePayload(String payloadId) {
		return EquipmentAssetRegistry.isGrenadeItemId(payloadId);
	}

	public static boolean isMavicAirburstOptimal(String payloadId, float aglAltitudeM) {
		return isMavicAirburstCapablePayload(payloadId)
			&& Float.isFinite(aglAltitudeM)
			&& aglAltitudeM >= MAVIC_AIRBURST_MIN_AGL_M
			&& aglAltitudeM <= MAVIC_AIRBURST_MAX_AGL_M;
	}

	public static String formatMavicDropsLabel(String payloadId, int remainingDrops) {
		int rem = Math.max(0, remainingDrops);
		if (EquipmentAssetRegistry.ID_VOG_17_DROP.equals(payloadId)) {
			return rem + "/2 VOG-17";
		}
		if (EquipmentAssetRegistry.ID_HEDP_DROP_MUN.equals(payloadId)) {
			return rem + "/1 HEDP";
		}
		if (EquipmentAssetRegistry.ID_M67_GRENADE.equals(payloadId)) {
			return rem + "/1 M67";
		}
		if (EquipmentAssetRegistry.ID_F1_GRENADE.equals(payloadId)) {
			return rem + "/1 F-1";
		}
		return rem > 0 ? rem + "/" + rem + " DROP" : "0/0 EMPTY";
	}

	public static String resolveInfantryGrenadeLabel(String grenadeId, boolean pinPulled, boolean cooked) {
		if (!pinPulled || !EquipmentAssetRegistry.isGrenadeItemId(grenadeId)) {
			return "";
		}
		String tag = EquipmentAssetRegistry.ID_F1_GRENADE.equals(grenadeId) ? "F-1" : "M67";
		return cooked ? tag + " COOKING!" : tag + " PIN PULLED";
	}

	public static String resolveCarriedEwBadgeText(EwJammerEntry jammer) {
		if (jammer == null || !jammer.active() || jammer.justDestroyed() || jammer.hpRatio() <= 0.0f) {
			return "";
		}
		int radius = Math.max(1, Math.round(jammer.radiusM()));
		return "EW ACTIVE " + radius + "m";
	}

	public static void renderActiveUavHud(
		GuiGraphicsExtractor gfx,
		Minecraft client,
		Font font,
		ClientWorldState worldState,
		VehicleInputController controller,
		int screenW,
		int screenH,
		long nowMs
	) {
		UavCameraState uavCam = UavCameraState.shared();
		if (!uavCam.isActive() || client == null || font == null || worldState == null) {
			return;
		}
		int uavId = uavCam.activeUavId();
		UavClientEntity uavEntity = worldState.activeUav(uavId).orElse(null);
		FpvLinkTelemetry tel = uavCam.latestTelemetry()
			.filter(t -> t.uavId() == uavId)
			.orElseGet(() -> worldState.latestFpvTelemetry().filter(t -> t.uavId() == uavId).orElse(null));

		boolean fiberOptic = (tel != null && tel.fiberOptic())
			|| (uavEntity != null && (uavEntity.currEntry().flags() & Sector0Flags.UAV_FLAG_FIBER_OPTIC) != 0);
		boolean fiberSnapped = isFiberSnapped(worldState, uavId, tel, uavEntity);
		boolean fiberIntact = fiberOptic && !fiberSnapped;

		float linkQ = fiberIntact ? 1.0f : (fiberSnapped ? 0.0f : (tel != null ? clamp01(tel.linkQ()) : 1.0f));
		float jammerInt = fiberIntact ? 0.0f : (tel != null ? clamp01(tel.jammerIntensity()) : 0.0f);
		float batteryRatio = tel != null
			? clamp01(tel.batteryRatio())
			: (uavEntity != null ? Math.clamp(uavEntity.currEntry().remainingFuelS() / 180.0f, 0.0f, 1.0f) : 1.0f);

		Camera cam = client.gameRenderer != null ? client.gameRenderer.mainCamera() : null;
		double headingDeg = resolveHeadingDeg(cam, uavEntity);

		int jitterX = 0;
		int jitterY = 0;
		CameraFeedMode mode = uavCam.feedMode();
		if (mode != CameraFeedMode.LANCET_NOSE && !fiberIntact && linkQ < 0.65f) {
			long bucket = nowMs / 55L;
			int amp = linkQ < 0.20f ? 3 : (linkQ < 0.45f ? 2 : 1);
			if (amp > 1 || (bucket % 3L) == 0L) {
				jitterX = (int) (Math.floorMod(bucket * 17L, amp * 2L + 1L) - amp);
			}
			jitterY = (Math.floorMod(bucket * 31L, 7L) == 0L) ? 1 : 0;
		}

		renderUavCompassRibbon(gfx, font, screenW / 2 + jitterX, 6, headingDeg);

		switch (mode) {
			case FPV_CAM -> renderFpvAnalogOsd(
				gfx, font, uavCam, uavEntity, tel, fiberOptic, fiberSnapped,
				linkQ, jammerInt, batteryRatio, jitterX, jitterY, screenW, screenH, nowMs
			);
			case MAVIC_GIMBAL -> renderMavicNadirHud(
				gfx, font, uavCam, uavEntity, tel, linkQ, jammerInt, batteryRatio,
				jitterX, jitterY, screenW, screenH, nowMs
			);
			case LANCET_NOSE -> renderLancetSeekerHud(
				gfx, font, uavCam, uavEntity, tel, linkQ, jammerInt, batteryRatio,
				screenW, screenH, nowMs
			);
			case PUMA_GIMBAL -> renderPumaIsrHud(
				gfx, client, font, worldState, controller, uavCam, cam,
				linkQ, jammerInt, batteryRatio, jitterX, jitterY, screenW, screenH, nowMs
			);
		}
	}

	public static void renderInfantryMiniHud(
		GuiGraphicsExtractor gfx,
		Minecraft client,
		Font font,
		boolean radioBadgeVisible,
		int screenW,
		int screenH,
		long nowMs
	) {
		if (client == null || client.player == null || font == null) {
			return;
		}
		// 1) Grenade pin-pulled / cooking pill near bottom-center above hotbar.
		if (EquipmentWorldRenderer.isLocalGrenadePinPulled()) {
			String gId = EquipmentWorldRenderer.localGrenadeId();
			boolean cooked = EquipmentWorldRenderer.isLocalGrenadeCooked();
			String label = resolveInfantryGrenadeLabel(gId, true, cooked);
			if (!label.isEmpty()) {
				int pillW = Math.max(76, font.width(label) + 14);
				int pillH = 15;
				int px = screenW / 2 - pillW / 2;
				int py = screenH - 56;
				boolean pulse = cooked && ((nowMs / 160L) & 1L) == 0L;
				int accent = cooked ? (pulse ? COLOR_ALERT : COLOR_WARN) : COLOR_WARN;
				gfx.fill(px, py, px + pillW, py + pillH, cooked ? PILL_WARN_BG : PILL_BG);
				float barFrac = cooked
					? Math.clamp(EquipmentWorldRenderer.localGrenadeCookElapsedS(nowMs) / 3.8f, 0.05f, 1.0f)
					: Math.clamp(EquipmentWorldRenderer.localGrenadePinPullProgress01(), 0.05f, 1.0f);
				int barW = Math.max(2, Math.round((pillW - 2) * barFrac));
				gfx.fill(px + 1, py + pillH - 2, px + 1 + barW, py + pillH, accent);
				gfx.centeredText(font, label, px + pillW / 2, py + 3, accent);
			}
		}

		// 2) Carried active EW jammer dome mini-pill at bottom-right (stacked cleanly above radioBadge if present).
		EwJammerEntry carried = Sector0ClientMod.radioClientState()
			.carriedJammer(client.player.getId())
			.orElse(null);
		String ewText = resolveCarriedEwBadgeText(carried);
		if (!ewText.isEmpty()) {
			int badgeW = Math.max(72, font.width(ewText) + 14);
			int badgeH = 16;
			int bx = screenW - badgeW - 6;
			int by = radioBadgeVisible ? (screenH - 24 - badgeH) : (screenH - badgeH - 4);
			int batPct = Math.round(clamp01(carried.batteryRatio()) * 100.0f);
			int col = batPct < 20 ? COLOR_WARN : COLOR_CYAN;
			gfx.fill(bx, by, bx + badgeW, by + badgeH, PILL_BG);
			gfx.fill(bx, by, bx + 2, by + badgeH, col);
			int fillW = Math.max(2, Math.round((badgeW - 4) * clamp01(carried.batteryRatio())));
			gfx.fill(bx + 2, by + badgeH - 2, bx + 2 + fillW, by + badgeH, col);
			gfx.text(font, ewText, bx + 7, by + 4, TEXT_BRIGHT);
		}
	}

	private static void renderFpvAnalogOsd(
		GuiGraphicsExtractor gfx,
		Font font,
		UavCameraState uavCam,
		UavClientEntity uavEntity,
		FpvLinkTelemetry tel,
		boolean fiberOptic,
		boolean fiberSnapped,
		float linkQ,
		float jammerInt,
		float batteryRatio,
		int jitterX,
		int jitterY,
		int screenW,
		int screenH,
		long nowMs
	) {
		int cx = screenW / 2 + jitterX;
		int cy = screenH / 2 + jitterY;
		int flags = uavEntity != null ? uavEntity.currEntry().flags() : 0;
		boolean acro = uavCam.isAcroMode();
		boolean armed = (flags & Sector0Flags.UAV_FLAG_WARHEAD_ARMED) != 0;

		// Top-left OSD tags: FPV | STAB/ACRO | CAM tilt
		String modeStr = acro ? "ACRO" : "STAB";
		String topLeft = String.format(Locale.ROOT, "FPV %s | CAM %.0f\u00b0", modeStr, uavCam.camTiltDeg());
		drawPill(gfx, font, 8 + jitterX, 8 + jitterY, topLeft, acro ? COLOR_WARN : TEXT_BRIGHT, acro ? COLOR_WARN : HAIRLINE);

		// Top-right armed/safe status
		String payloadTag = compactPayloadTag(uavEntity != null ? uavEntity.loadedPayloadId() : (tel != null ? tel.loadedPayloadId() : ""));
		String armStr = (armed ? "ARMED" : "SAFE") + (payloadTag.isEmpty() ? "" : " " + payloadTag);
		drawPillRight(gfx, font, screenW - 8 + jitterX, 24 + jitterY, armStr, armed ? COLOR_ALERT : COLOR_READY, armed ? COLOR_ALERT : COLOR_READY);

		// Analog crosshair + slight bank ticks
		int retCol = 0xE8F0F4F8;
		drawShadowedCrosshair(gfx, cx, cy, 12, 4, retCol);
		if (uavEntity != null) {
			float rollRad = uavEntity.currEntry().rollRad();
			int dx = Math.round((float) Math.cos(rollRad) * 18.0f);
			int dy = Math.round((float) Math.sin(rollRad) * 18.0f);
			gfx.fill(cx - dx - 1, cy - dy - 1, cx - dx + 2, cy - dy + 2, COLOR_WARN);
			gfx.fill(cx + dx - 1, cy + dy - 1, cx + dx + 2, cy + dy + 2, COLOR_WARN);
		}

		// Bottom-left Battery + Link / Fiber HUD
		int baseY = screenH - 36 + jitterY;
		int lx = 8 + jitterX;
		int batPct = Math.round(batteryRatio * 100.0f);
		int batCol = batPct <= 20 ? COLOR_ALERT : (batPct <= 40 ? COLOR_WARN : COLOR_READY);
		drawLabeledBar(gfx, font, lx, baseY, 108, "BAT " + batPct + "%", batteryRatio, batCol);

		if (fiberOptic) {
			float usedM = tel != null ? Math.max(0.0f, tel.fiberUsedM()) : 0.0f;
			float maxM = (tel != null && tel.fiberMaxM() > 1.0f) ? tel.fiberMaxM() : 1800.0f;
			float tension = fiberSnapped ? 1.0f : (tel != null ? clamp01(tel.fiberTension01()) : 0.0f);
			String fiberLabel = String.format(Locale.ROOT, "FIBER %.0f/%.0f m", usedM, maxM);
			int fCol = fiberSnapped ? COLOR_ALERT : (tension >= 0.65f ? COLOR_WARN : COLOR_READY);
			drawPill(gfx, font, lx, baseY - 34, fiberLabel, fCol, fCol);
			drawLabeledBar(gfx, font, lx, baseY - 17, 108, "TENSION " + Math.round(tension * 100.0f) + "%", tension,
				fiberSnapped ? COLOR_ALERT : (tension >= 0.65f ? COLOR_WARN : COLOR_CYAN));

			if (fiberSnapped) {
				if (((nowMs / 200L) & 1L) == 0L) {
					drawCenterWarningBanner(gfx, font, cx, cy - 34, "FIBER SNAPPED", COLOR_ALERT);
				}
			} else if (tension >= 0.65f && ((nowMs / 240L) & 1L) == 0L) {
				drawCenterWarningBanner(gfx, font, cx, cy - 34, "! FIBER TENSION !", COLOR_WARN);
			}
		} else {
			int lqPct = Math.round(linkQ * 100.0f);
			int lqCol = linkQ < 0.25f ? COLOR_ALERT : (linkQ < 0.60f ? COLOR_WARN : COLOR_READY);
			drawLabeledBar(gfx, font, lx, baseY - 18, 108, "LQ " + lqPct + "%", linkQ, lqCol);
			renderRfLinkWarnings(gfx, font, cx, cy - 34, linkQ, jammerInt, nowMs);
		}

		gfx.centeredText(font, "[TAB] ACRO   [LMB] DETONATE   [I] EXIT", screenW / 2, screenH - 12, TEXT_MUTED);
	}

	private static void renderMavicNadirHud(
		GuiGraphicsExtractor gfx,
		Font font,
		UavCameraState uavCam,
		UavClientEntity uavEntity,
		FpvLinkTelemetry tel,
		float linkQ,
		float jammerInt,
		float batteryRatio,
		int jitterX,
		int jitterY,
		int screenW,
		int screenH,
		long nowMs
	) {
		int cx = screenW / 2 + jitterX;
		int cy = screenH / 2 + jitterY;
		boolean flir = uavCam.isFlirActive();
		boolean nadir = uavCam.isNadirMode();
		String zoomStr = formatZoom(uavCam.currentZoomFactor());
		String sensorStr = flir ? "FLIR" : "EO";
		String tiltStr = nadir ? "NADIR" : String.format(Locale.ROOT, "%.0f\u00b0", uavCam.camTiltDeg());
		String topLeft = "MAVIC 3T  " + zoomStr + "  " + sensorStr + "  " + tiltStr;
		drawPill(gfx, font, 8 + jitterX, 8 + jitterY, topLeft, flir ? COLOR_CYAN : TEXT_BRIGHT, nadir ? COLOR_READY : HAIRLINE);

		float aglM = tel != null ? Math.max(0.0f, tel.aglAltitudeM()) : 0.0f;
		float serverFall = tel != null ? tel.dropFallTimeS() : 0.0f;
		float tFall = computeMavicFallTimeS(aglM, serverFall);
		String payloadId = (tel != null && !tel.loadedPayloadId().isEmpty())
			? tel.loadedPayloadId()
			: (uavEntity != null ? uavEntity.loadedPayloadId() : "");
		int remDrops = tel != null ? tel.remainingDrops() : (uavEntity != null ? uavEntity.remainingDrops() : 0);

		// Center crosshair + nadir drop box
		int crossCol = flir ? 0xEBF0F8FF : COLOR_READY;
		drawShadowedCrosshair(gfx, cx, cy, 10, 3, crossCol);

		// Dynamic DRIFT LEAD ring projected from frame-interpolated uavPos + (velXZ * tFall * 0.88)
		if (uavEntity != null && aglM > 0.5f && tFall > 0.05f) {
			long frameNs = Sector0WorldRenderer.frameTimeNs();
			UavSnapshotBracket bracket = uavEntity.sampleAtFrameNs(frameNs);
			double[] impactWorld = computeInterpolatedMavicDriftImpactWorldPos(bracket, aglM, tFall);
			float[] leadGui = impactWorld != null
				? projectWorldToGui(impactWorld[0], impactWorld[1], impactWorld[2])
				: null;
			if (leadGui != null) {
				int lx = Math.clamp(Math.round(leadGui[0]), 18, screenW - 18);
				int ly = Math.clamp(Math.round(leadGui[1]), 18, screenH - 18);
				drawDashedLine(gfx, cx, cy, lx, ly, 0x99F2BE38);
				drawPixelRing(gfx, lx, ly, 10, COLOR_WARN);
				gfx.fill(lx - 1, ly - 1, lx + 2, ly + 2, COLOR_WARN);
				gfx.text(font, "DRIFT LEAD", Math.min(screenW - 60, lx + 12), ly - 4, COLOR_WARN);
			}
		}

		// Right telemetry strip (AGL, T_fall, Drops, Airburst Opt)
		int rightEdge = screenW - 8 + jitterX;
		int ry = 36 + jitterY;
		drawPillRight(gfx, font, rightEdge, ry, String.format(Locale.ROOT, "AGL %.1f m", aglM), TEXT_BRIGHT, HAIRLINE);
		drawPillRight(gfx, font, rightEdge, ry + 17, String.format(Locale.ROOT, "T_fall %.2f s", tFall), COLOR_CYAN, HAIRLINE);
		String dropLabel = formatMavicDropsLabel(payloadId, remDrops);
		drawPillRight(gfx, font, rightEdge, ry + 34, dropLabel, remDrops > 0 ? COLOR_WARN : TEXT_MUTED, remDrops > 0 ? COLOR_WARN : HAIRLINE);

		if (isMavicAirburstCapablePayload(payloadId)) {
			boolean opt = isMavicAirburstOptimal(payloadId, aglM);
			int airCol = opt ? COLOR_READY : COLOR_WARN;
			drawPillRight(gfx, font, rightEdge, ry + 52, "AIRBURST OPT: 66\u201378 m", airCol, airCol);
		}

		// Bottom-left Battery & LQ
		int baseY = screenH - 36 + jitterY;
		int batPct = Math.round(batteryRatio * 100.0f);
		drawLabeledBar(gfx, font, 8 + jitterX, baseY, 104, "BAT " + batPct + "%", batteryRatio,
			batPct <= 20 ? COLOR_ALERT : (batPct <= 40 ? COLOR_WARN : COLOR_READY));
		int lqPct = Math.round(linkQ * 100.0f);
		drawLabeledBar(gfx, font, 8 + jitterX, baseY - 18, 104, "LQ " + lqPct + "%", linkQ,
			linkQ < 0.25f ? COLOR_ALERT : (linkQ < 0.60f ? COLOR_WARN : COLOR_READY));

		renderRfLinkWarnings(gfx, font, cx, cy - 38, linkQ, jammerInt, nowMs);
		gfx.centeredText(font, "[TAB] NADIR   [K] FLIR   [Z] ZOOM   [LMB] DROP   [R] RTH", screenW / 2, screenH - 12, TEXT_MUTED);
	}

	private static void renderLancetSeekerHud(
		GuiGraphicsExtractor gfx,
		Font font,
		UavCameraState uavCam,
		UavClientEntity uavEntity,
		FpvLinkTelemetry tel,
		float linkQ,
		float jammerInt,
		float batteryRatio,
		int screenW,
		int screenH,
		long nowMs
	) {
		int cx = screenW / 2;
		int cy = screenH / 2;
		String zoomStr = formatZoom(uavCam.currentZoomFactor());
		drawPill(gfx, font, 8, 8, "LANCET-3  " + zoomStr + "  EO", TEXT_BRIGHT, HAIRLINE);

		float speedKmh = 0.0f;
		float diveDeg = 0.0f;
		boolean flagLock = false;
		if (uavEntity != null) {
			UavStateEntry curr = uavEntity.currEntry();
			float[] vel = curr.vel();
			double horiz = Math.hypot(vel[0], vel[2]);
			double spd = Math.sqrt(horiz * horiz + vel[1] * vel[1]);
			speedKmh = (float) (spd * 3.6);
			diveDeg = spd > 0.5 ? (float) Math.toDegrees(Math.atan2(vel[1], horiz)) : (float) Math.toDegrees(curr.pitchRad());
			flagLock = (curr.flags() & Sector0Flags.UAV_FLAG_OPTICAL_LOCK) != 0;
		}

		// Seeker reticle (stays crisp)
		drawShadowedCrosshair(gfx, cx, cy, 14, 4, TEXT_BRIGHT);
		drawCornerBrackets(gfx, cx - 18, cy - 18, 36, 36, 6, HAIRLINE);

		// Screen-projected green [LOCKED] tracking box around optical_lock_world_pos (unaffected by EW jitter!)
		boolean locked = flagLock || (tel != null && tel.opticalLockVehicleId() > 0);
		double[] lockPos = tel != null ? tel.opticalLockWorldPos() : null;
		boolean hasValidLockPos = lockPos != null && lockPos.length == 3
			&& Double.isFinite(lockPos[0]) && Double.isFinite(lockPos[1]) && Double.isFinite(lockPos[2])
			&& (Math.abs(lockPos[0]) > 1e-3 || Math.abs(lockPos[1]) > 1e-3 || Math.abs(lockPos[2]) > 1e-3);
		if (locked && hasValidLockPos) {
			float[] gui = projectWorldToGui(lockPos[0], lockPos[1], lockPos[2]);
			if (gui != null) {
				int bx = Math.clamp(Math.round(gui[0]), 16, screenW - 16);
				int by = Math.clamp(Math.round(gui[1]), 16, screenH - 16);
				drawCornerBrackets(gfx, bx - 12, by - 12, 24, 24, 6, COLOR_READY);
				gfx.fill(bx - 1, by - 1, bx + 2, by + 2, COLOR_READY);
				gfx.centeredText(font, "[LOCKED]", bx, Math.max(24, by - 22), COLOR_READY);
			} else {
				drawPill(gfx, font, cx - 32, cy - 36, "[LOCKED]", COLOR_READY, COLOR_READY);
			}
		}

		// Right flight telemetry: speed km/h & dive angle deg
		int rightEdge = screenW - 8;
		drawPillRight(gfx, font, rightEdge, 36, String.format(Locale.ROOT, "%.0f km/h", speedKmh), COLOR_CYAN, HAIRLINE);
		drawPillRight(gfx, font, rightEdge, 53, String.format(Locale.ROOT, "DIVE %.0f\u00b0", diveDeg),
			diveDeg < -20.0f ? COLOR_WARN : TEXT_BRIGHT, HAIRLINE);

		// Bottom-left Battery & LQ
		int baseY = screenH - 36;
		int batPct = Math.round(batteryRatio * 100.0f);
		drawLabeledBar(gfx, font, 8, baseY, 104, "BAT " + batPct + "%", batteryRatio,
			batPct <= 20 ? COLOR_ALERT : (batPct <= 40 ? COLOR_WARN : COLOR_READY));
		int lqPct = Math.round(linkQ * 100.0f);
		drawLabeledBar(gfx, font, 8, baseY - 18, 104, "LQ " + lqPct + "%", linkQ,
			linkQ < 0.25f ? COLOR_ALERT : (linkQ < 0.60f ? COLOR_WARN : COLOR_READY));

		renderRfLinkWarnings(gfx, font, cx, cy - 42, linkQ, jammerInt, nowMs);
		gfx.centeredText(font, "[LMB/SPACE] LOCK   [C] CLEAR   [Z] ZOOM   [I] EXIT", screenW / 2, screenH - 12, TEXT_MUTED);
	}

	private static void renderPumaIsrHud(
		GuiGraphicsExtractor gfx,
		Minecraft client,
		Font font,
		ClientWorldState worldState,
		VehicleInputController controller,
		UavCameraState uavCam,
		Camera cam,
		float linkQ,
		float jammerInt,
		float batteryRatio,
		int jitterX,
		int jitterY,
		int screenW,
		int screenH,
		long nowMs
	) {
		int cx = screenW / 2 + jitterX;
		int cy = screenH / 2 + jitterY;
		boolean flir = uavCam.isFlirActive();
		boolean gndLock = uavCam.isGroundLock();
		String zoomStr = formatZoom(uavCam.currentZoomFactor());
		String sensorStr = flir ? "FLIR" : "EO";
		String topLeft = "RQ-20 PUMA  " + zoomStr + "  " + sensorStr;
		drawPill(gfx, font, 8 + jitterX, 8 + jitterY, topLeft, flir ? COLOR_CYAN : TEXT_BRIGHT, HAIRLINE);
		drawPill(gfx, font, 8 + jitterX, 25 + jitterY,
			gndLock ? "GROUND LOCK" : "FREE GIMBAL",
			gndLock ? COLOR_READY : TEXT_MUTED,
			gndLock ? COLOR_READY : HAIRLINE);

		// ISR reticle
		int retCol = flir ? 0xEBF2FAFF : COLOR_CYAN;
		drawShadowedCrosshair(gfx, cx, cy, 16, 5, retCol);
		drawCornerBrackets(gfx, cx - 26, cy - 20, 52, 40, 7, HAIRLINE);

		// LRF GRID X/Y/Z (prefer active server laser spot from V ping, fallback to live camera raycast)
		int activeUavId = uavCam.activeUavId();
		LaserSpotBlip activeLaser = findActiveLaserSpot(worldState, activeUavId);
		double[] gridPos = activeLaser != null
			? activeLaser.pos()
			: raycastPumaCrosshair(client, cam, 900.0);
		String gridText;
		String distText;
		boolean lrfActive = activeLaser != null;
		if (gridPos != null && cam != null && cam.isInitialized()) {
			gridText = String.format(
				Locale.ROOT,
				"GRID %d / %d / %d",
				Math.round(gridPos[0]),
				Math.round(gridPos[1]),
				Math.round(gridPos[2])
			);
			Vec3 cp = cam.position();
			double dist = Math.sqrt(
				(gridPos[0] - cp.x) * (gridPos[0] - cp.x)
					+ (gridPos[1] - cp.y) * (gridPos[1] - cp.y)
					+ (gridPos[2] - cp.z) * (gridPos[2] - cp.z)
			);
			distText = String.format(Locale.ROOT, lrfActive ? "LRF %.0f m [LOCK]" : "DIST %.0f m", dist);
		} else {
			gridText = "GRID --- / --- / ---";
			distText = "LRF ---";
		}
		int rightEdge = screenW - 8 + jitterX;
		drawPillRight(gfx, font, rightEdge, 36 + jitterY, gridText, lrfActive ? COLOR_WARN : TEXT_BRIGHT, lrfActive ? COLOR_WARN : HAIRLINE);
		drawPillRight(gfx, font, rightEdge, 53 + jitterY, distText, lrfActive ? COLOR_WARN : COLOR_CYAN, HAIRLINE);

		// Spot [X] cooldown indicator
		float cd = controller != null ? controller.spotCooldownRemainingS(nowMs) : 0.0f;
		String spotText = cd > 0.05f
			? String.format(Locale.ROOT, "[X] SPOT %.1fs", cd)
			: "[X] SPOT READY";
		drawPillRight(gfx, font, rightEdge, 70 + jitterY, spotText,
			cd > 0.05f ? COLOR_WARN : COLOR_READY,
			cd > 0.05f ? COLOR_WARN : COLOR_READY);

		// Bottom-left Battery & LQ
		int baseY = screenH - 36 + jitterY;
		int batPct = Math.round(batteryRatio * 100.0f);
		drawLabeledBar(gfx, font, 8 + jitterX, baseY, 104, "BAT " + batPct + "%", batteryRatio,
			batPct <= 20 ? COLOR_ALERT : (batPct <= 40 ? COLOR_WARN : COLOR_READY));
		int lqPct = Math.round(linkQ * 100.0f);
		drawLabeledBar(gfx, font, 8 + jitterX, baseY - 18, 104, "LQ " + lqPct + "%", linkQ,
			linkQ < 0.25f ? COLOR_ALERT : (linkQ < 0.60f ? COLOR_WARN : COLOR_READY));

		renderRfLinkWarnings(gfx, font, cx, cy - 42, linkQ, jammerInt, nowMs);
		gfx.centeredText(font, "[SPACE] GND LOCK   [K] FLIR   [Z] ZOOM   [V] LRF   [X] SPOT", screenW / 2, screenH - 12, TEXT_MUTED);
	}

	private static void renderRfLinkWarnings(
		GuiGraphicsExtractor gfx,
		Font font,
		int cx,
		int y,
		float linkQ,
		float jammerInt,
		long nowMs
	) {
		if (linkQ < 0.05f) {
			if (((nowMs / 200L) & 1L) == 0L) {
				drawCenterWarningBanner(gfx, font, cx, y, "NO SIGNAL", COLOR_ALERT);
			}
		} else if (linkQ < 0.60f || jammerInt >= 0.25f) {
			if (((nowMs / 280L) & 1L) == 0L) {
				drawCenterWarningBanner(gfx, font, cx, y, "! RF INTERFERENCE !", COLOR_WARN);
			}
		}
	}

	private static void renderUavCompassRibbon(
		GuiGraphicsExtractor gfx,
		Font font,
		int cx,
		int y0,
		double headingDeg
	) {
		int barW = 160;
		int x0 = cx - barW / 2;
		int ribbonH = 12;
		gfx.fill(x0, y0, x0 + barW, y0 + ribbonH, 0x48080D12);
		gfx.horizontalLine(x0, x0 + barW - 1, y0 + ribbonH, HAIRLINE);

		double pxPerDeg = barW / 120.0;
		int left = x0 + 2;
		int right = x0 + barW - 2;
		gfx.enableScissor(left, y0, right, y0 + ribbonH + 1);
		for (int deg = 0; deg < 360; deg += 15) {
			double delta = wrapDegrees(deg - headingDeg);
			if (Math.abs(delta) > 65.0) {
				continue;
			}
			int tx = cx + (int) Math.round(delta * pxPerDeg);
			boolean major = (deg % 45) == 0;
			if (tx >= left + 1 && tx <= right - 1) {
				gfx.verticalLine(tx, y0, y0 + (major ? 3 : 2), major ? TEXT_BRIGHT : TEXT_MUTED);
			}
			if (major) {
				String lbl = cardinalLabel(deg);
				int lw = font.width(lbl);
				int lx = tx - lw / 2;
				if (lx >= left + 2 && lx + lw <= right - 2) {
					gfx.text(font, lbl, lx, y0 + 3, deg == 0 ? COLOR_WARN : TEXT_BRIGHT);
				}
			}
		}
		gfx.disableScissor();

		gfx.verticalLine(cx, y0, y0 + 3, COLOR_READY);
		String hdg = String.format(Locale.ROOT, "%03d", Math.floorMod((int) Math.round(headingDeg), 360));
		int pw = font.width(hdg) + 6;
		int py = y0 + ribbonH + 1;
		gfx.fill(cx - pw / 2, py, cx + pw / 2, py + 9, PILL_BG);
		gfx.centeredText(font, hdg, cx, py + 1, TEXT_BRIGHT);
	}

	private static void drawPill(
		GuiGraphicsExtractor gfx,
		Font font,
		int x,
		int y,
		String text,
		int textCol,
		int borderCol
	) {
		int w = Math.max(24, font.width(text) + 10);
		int h = 13;
		gfx.fill(x, y, x + w, y + h, PILL_BG);
		gfx.horizontalLine(x, x + w - 1, y + h - 1, borderCol);
		gfx.text(font, text, x + 5, y + 3, textCol);
	}

	private static void drawPillRight(
		GuiGraphicsExtractor gfx,
		Font font,
		int rightEdgeX,
		int y,
		String text,
		int textCol,
		int borderCol
	) {
		int w = Math.max(24, font.width(text) + 10);
		drawPill(gfx, font, rightEdgeX - w, y, text, textCol, borderCol);
	}

	private static void drawLabeledBar(
		GuiGraphicsExtractor gfx,
		Font font,
		int x,
		int y,
		int w,
		String label,
		float ratio01,
		int barCol
	) {
		int h = 14;
		gfx.fill(x, y, x + w, y + h, PILL_BG);
		float r = clamp01(ratio01);
		int fillW = Math.round((w - 4) * r);
		gfx.fill(x + 2, y + h - 3, x + w - 2, y + h - 1, 0x661C242B);
		if (fillW > 0) {
			gfx.fill(x + 2, y + h - 3, x + 2 + fillW, y + h - 1, barCol);
		}
		gfx.text(font, label, x + 4, y + 2, barCol);
	}

	private static void drawCenterWarningBanner(
		GuiGraphicsExtractor gfx,
		Font font,
		int cx,
		int y,
		String text,
		int color
	) {
		int w = font.width(text) + 16;
		int h = 14;
		int x = cx - w / 2;
		gfx.fill(x, y, x + w, y + h, PILL_WARN_BG);
		gfx.outline(x, y, w, h, color);
		gfx.centeredText(font, text, cx, y + 3, color);
	}

	private static void drawShadowedCrosshair(
		GuiGraphicsExtractor gfx,
		int cx,
		int cy,
		int armLen,
		int gap,
		int color
	) {
		gfx.horizontalLine(cx - armLen, cx - gap, cy + 1, SHADOW);
		gfx.horizontalLine(cx + gap, cx + armLen, cy + 1, SHADOW);
		gfx.verticalLine(cx + 1, cy - armLen, cy - gap, SHADOW);
		gfx.verticalLine(cx + 1, cy + gap, cy + armLen, SHADOW);

		gfx.horizontalLine(cx - armLen, cx - gap, cy, color);
		gfx.horizontalLine(cx + gap, cx + armLen, cy, color);
		gfx.verticalLine(cx, cy - armLen, cy - gap, color);
		gfx.verticalLine(cx, cy + gap, cy + armLen, color);
		gfx.fill(cx, cy, cx + 1, cy + 1, color);
	}

	private static void drawCornerBrackets(
		GuiGraphicsExtractor gfx,
		int x,
		int y,
		int w,
		int h,
		int len,
		int color
	) {
		int x1 = x + w;
		int y1 = y + h;
		gfx.horizontalLine(x, x + len, y, color);
		gfx.verticalLine(x, y, y + len, color);
		gfx.horizontalLine(x1 - len, x1, y, color);
		gfx.verticalLine(x1, y, y + len, color);
		gfx.horizontalLine(x, x + len, y1, color);
		gfx.verticalLine(x, y1 - len, y1, color);
		gfx.horizontalLine(x1 - len, x1, y1, color);
		gfx.verticalLine(x1, y1 - len, y1, color);
	}

	private static void drawPixelRing(GuiGraphicsExtractor gfx, int cx, int cy, int radius, int color) {
		List<int[]> pts = Sector0HudRenderer.sampleArcPixels(cx, cy, radius, 0.0f, 360.0f);
		for (int[] pt : pts) {
			gfx.fill(pt[0] + 1, pt[1] + 1, pt[0] + 2, pt[1] + 2, SHADOW);
		}
		for (int[] pt : pts) {
			gfx.fill(pt[0], pt[1], pt[0] + 1, pt[1] + 1, color);
		}
	}

	private static void drawDashedLine(GuiGraphicsExtractor gfx, int x0, int y0, int x1, int y1, int color) {
		double dx = x1 - x0;
		double dy = y1 - y0;
		double dist = Math.hypot(dx, dy);
		if (dist < 4.0) {
			return;
		}
		int steps = Math.max(4, (int) Math.ceil(dist / 3.0));
		for (int i = 0; i <= steps; i++) {
			if ((i & 1) != 0) {
				continue;
			}
			double t = (double) i / steps;
			int px = (int) Math.round(x0 + dx * t);
			int py = (int) Math.round(y0 + dy * t);
			gfx.fill(px, py, px + 1, py + 1, color);
		}
	}

	private static LaserSpotBlip findActiveLaserSpot(ClientWorldState worldState, int uavId) {
		if (worldState == null || uavId <= 0) {
			return null;
		}
		TacticalMapSnapshot snap = worldState.latestTacticalMapSnapshot().orElse(null);
		if (snap == null) {
			return null;
		}
		for (LaserSpotBlip blip : snap.laserSpots()) {
			if (blip.spotterId() == uavId && blip.remainingS() > 0.0f) {
				return blip;
			}
		}
		return null;
	}

	private static double[] raycastPumaCrosshair(Minecraft client, Camera cam, double maxRangeM) {
		if (client == null || client.level == null || client.player == null || cam == null || !cam.isInitialized()) {
			return null;
		}
		Vec3 start = cam.position();
		Vector3fc fwd = cam.forwardVector();
		Vec3 dir = new Vec3(fwd.x(), fwd.y(), fwd.z());
		if (dir.lengthSqr() < 1e-8) {
			return null;
		}
		dir = dir.normalize();
		BlockHitResult hit = client.level.clip(
			new ClipContext(start, start.add(dir.scale(maxRangeM)), ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, client.player)
		);
		if (hit.getType() == HitResult.Type.MISS) {
			return null;
		}
		Vec3 p = hit.getLocation();
		return new double[] {p.x, p.y, p.z};
	}

	private static boolean isFiberSnapped(
		ClientWorldState worldState,
		int uavId,
		FpvLinkTelemetry tel,
		UavClientEntity uavEntity
	) {
		if (worldState != null && uavId > 0) {
			for (FiberFilamentClientState f : worldState.fiberFilaments()) {
				if (f.uavId() == uavId && f.snapped()) {
					return true;
				}
			}
		}
		if (uavEntity != null && (uavEntity.currEntry().flags() & Sector0Flags.UAV_FLAG_EW_LOST_LINK) != 0
			&& tel != null && tel.fiberOptic() && tel.linkQ() <= 0.001f) {
			return true;
		}
		return tel != null && tel.fiberOptic() && tel.linkQ() <= 0.001f && tel.fiberTension01() >= 0.99f;
	}

	private static double resolveHeadingDeg(Camera cam, UavClientEntity uavEntity) {
		if (cam != null && cam.isInitialized()) {
			Vector3fc fwd = cam.forwardVector();
			double horizSq = fwd.x() * fwd.x() + fwd.z() * fwd.z();
			if (horizSq > 1e-4) {
				double deg = Math.toDegrees(Math.atan2(fwd.x(), -fwd.z()));
				return (deg % 360.0 + 360.0) % 360.0;
			}
		}
		if (uavEntity != null) {
			double yawRad = uavEntity.currEntry().yawRad();
			double deg = Math.toDegrees(Math.atan2(-Math.sin(yawRad), Math.cos(yawRad)));
			return (deg % 360.0 + 360.0) % 360.0;
		}
		return 0.0;
	}

	private static String compactPayloadTag(String payloadId) {
		if (payloadId == null || payloadId.isEmpty()) {
			return "";
		}
		return switch (payloadId) {
			case EquipmentAssetRegistry.ID_PG7VL_WARHEAD -> "PG-7VL";
			case EquipmentAssetRegistry.ID_OG7V_WARHEAD -> "OG-7V";
			case EquipmentAssetRegistry.ID_VOG_17_DROP -> "VOG-17";
			case EquipmentAssetRegistry.ID_HEDP_DROP_MUN -> "HEDP";
			case EquipmentAssetRegistry.ID_M67_GRENADE -> "M67";
			case EquipmentAssetRegistry.ID_F1_GRENADE -> "F-1";
			default -> payloadId.toUpperCase(Locale.ROOT);
		};
	}

	private static String cardinalLabel(int deg) {
		return switch (Math.floorMod(deg, 360)) {
			case 0 -> "N";
			case 45 -> "NE";
			case 90 -> "E";
			case 135 -> "SE";
			case 180 -> "S";
			case 225 -> "SW";
			case 270 -> "W";
			case 315 -> "NW";
			default -> Integer.toString(deg);
		};
	}

	private static double wrapDegrees(double delta) {
		double w = (delta + 180.0) % 360.0;
		return (w < 0.0 ? w + 360.0 : w) - 180.0;
	}

	private static String formatZoom(float zoom) {
		int rounded = Math.round(zoom);
		return Math.abs(zoom - rounded) < 0.05f
			? rounded + "\u00d7"
			: String.format(Locale.ROOT, "%.1f\u00d7", zoom);
	}

	private static float clamp01(float v) {
		return Float.isFinite(v) ? Math.clamp(v, 0.0f, 1.0f) : 0.0f;
	}
}

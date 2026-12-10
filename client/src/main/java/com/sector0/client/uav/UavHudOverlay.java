package com.sector0.client.uav;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.hud.Sector0HudRenderer;
import com.sector0.client.input.VehicleInputController;
import com.sector0.client.map.ArtilleryMapScreen;
import com.sector0.client.map.ArtilleryStrategicCamera;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.FpvLinkTelemetry;
import com.sector0.client.protocol.Sector0Messages.LaserSpotBlip;
import com.sector0.client.protocol.Sector0Messages.MapBlip;
import com.sector0.client.protocol.Sector0Messages.TacticalMapSnapshot;
import com.sector0.client.protocol.Sector0Messages.UavFlightPhase;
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
import java.util.ArrayList;
import java.util.Comparator;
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
import org.joml.Matrix4fc;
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
	public static final int HUD_SAFE_MARGIN = 4;
	public static final int FPV_STICK_BOX_SIZE = 36;
	public static final int FPV_STICK_DOT_SIZE = 4;
	public static final int MAX_RECON_HUD_MARKERS = 12;
	private static final float FALLBACK_DRAG_TIME_FACTOR = 1.03f;
	private static final float MAVIC_NOMINAL_BATTERY_S = 180.0f;
	private static final int VIEWFINDER_BRACKET = 0x66DCEAF4;
	private static final int COLOR_RECON_HOSTILE = 0xFFFF6842;

	public record ReconTargetMarker(
		int id,
		int team,
		int unitKind,
		String classLabel,
		String distanceLabel,
		float screenX,
		float screenY,
		float distanceM,
		float remainingS
	) {
	}

	public record HudRect(int x, int y, int w, int h) {
		public int right() {
			return x + w;
		}

		public int bottom() {
			return y + h;
		}
	}

	public record MavicTopBarLayout(
		HudRect leftStatus,
		HudRect centerCompass,
		HudRect rightPowerLink
	) {
	}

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

	public static String reconGroundUnitClassLabel(int unitKind) {
		return switch (unitKind) {
			case ArtilleryMapScreen.UNIT_KIND_MBT -> "TANK";
			case ArtilleryMapScreen.UNIT_KIND_SPG -> "SPG";
			case ArtilleryMapScreen.UNIT_KIND_MLRS -> "MLRS";
			case ArtilleryMapScreen.UNIT_KIND_INFANTRY -> "INF";
			default -> "TGT";
		};
	}

	public static String formatReconTargetLabel(int unitKind, float distanceM) {
		int roundedM = Float.isFinite(distanceM) ? Math.max(0, Math.round(distanceM)) : 0;
		return reconGroundUnitClassLabel(unitKind) + " " + roundedM + "\u043c";
	}

	/**
	 * Projects actively spotted ground target blips ({@code unitKind 0..3}, {@code remainingS > 0})
	 * from {@link TacticalMapSnapshot} into GUI pixels using the active UAV camera matrix,
	 * skipping behind-camera and off-screen entries and capping to the closest {@code maxMarkers}.
	 */
	public static List<ReconTargetMarker> projectReconTargetMarkers(
		TacticalMapSnapshot snapshot,
		Matrix4fc viewProj,
		double camX,
		double camY,
		double camZ,
		int screenW,
		int screenH,
		int maxMarkers
	) {
		if (snapshot == null || viewProj == null || screenW <= 0 || screenH <= 0 || maxMarkers <= 0
			|| !Double.isFinite(camX) || !Double.isFinite(camY) || !Double.isFinite(camZ)) {
			return List.of();
		}
		List<ReconTargetMarker> out = new ArrayList<>();
		for (MapBlip blip : snapshot.blips()) {
			int kind = blip.unitKind();
			if (kind < ArtilleryMapScreen.UNIT_KIND_MBT || kind > ArtilleryMapScreen.UNIT_KIND_INFANTRY) {
				continue;
			}
			if (!Float.isFinite(blip.remainingS()) || blip.remainingS() <= 0.0f) {
				continue;
			}
			double[] pos = blip.pos();
			if (pos == null || pos.length != 3
				|| !Double.isFinite(pos[0]) || !Double.isFinite(pos[1]) || !Double.isFinite(pos[2])) {
				continue;
			}
			float[] gui = ArtilleryStrategicCamera.projectWorldToGui(
				viewProj, camX, camY, camZ, screenW, screenH, pos[0], pos[1], pos[2]
			);
			if (gui == null) {
				continue;
			}
			float sx = gui[0];
			float sy = gui[1];
			if (sx < 8.0f || sx > screenW - 8.0f || sy < 8.0f || sy > screenH - 8.0f) {
				continue;
			}
			double dx = pos[0] - camX;
			double dy = pos[1] - camY;
			double dz = pos[2] - camZ;
			float distM = (float) Math.sqrt(dx * dx + dy * dy + dz * dz);
			String cls = reconGroundUnitClassLabel(kind);
			String label = formatReconTargetLabel(kind, distM);
			out.add(new ReconTargetMarker(
				blip.id(), blip.team(), kind, cls, label, sx, sy, distM, blip.remainingS()
			));
		}
		out.sort(Comparator.comparingDouble(ReconTargetMarker::distanceM).thenComparingInt(ReconTargetMarker::id));
		if (out.size() > maxMarkers) {
			return List.copyOf(out.subList(0, maxMarkers));
		}
		return List.copyOf(out);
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

	public static String formatFpvPayloadStatusBadge(String payloadId, boolean warheadArmed) {
		if (payloadId == null || payloadId.isBlank()) {
			return "\u0411\u0415\u0417 \u0411\u0427 (Shift+\u041f\u041a\u041c)";
		}
		String label = switch (payloadId) {
			case EquipmentAssetRegistry.ID_PG7VL_WARHEAD -> "\u041f\u0413-7\u0412\u041b";
			case EquipmentAssetRegistry.ID_OG7V_WARHEAD -> "\u041e\u0413-7\u0412";
			default -> compactPayloadTag(payloadId);
		};
		return "\u0411\u0427: " + label + (warheadArmed ? " [\u0412\u0417\u0412\u0415\u0414\u0415\u041d\u0410]" : " [\u041e\u0416\u0418\u0414\u0410\u041d\u0418\u0415]");
	}

	public static String formatMavicPayloadStatusBadge(String payloadId, int remainingDrops) {
		int rem = Math.max(0, remainingDrops);
		if (rem <= 0 || payloadId == null || payloadId.isBlank()) {
			return "\u0411\u0415\u0417 \u0421\u0411\u0420\u041e\u0421\u0410";
		}
		String label = switch (payloadId) {
			case EquipmentAssetRegistry.ID_VOG_17_DROP -> "\u0412\u041e\u0413-17";
			case EquipmentAssetRegistry.ID_HEDP_DROP_MUN -> "HEDP";
			case EquipmentAssetRegistry.ID_M67_GRENADE -> "M67";
			case EquipmentAssetRegistry.ID_F1_GRENADE -> "\u0424-1";
			default -> compactPayloadTag(payloadId);
		};
		return "\u0421\u0411\u0420\u041e\u0421: " + label + " \u00d7" + rem;
	}

	public static String resolveInfantryGrenadeLabel(String grenadeId, boolean pinPulled, boolean cooked) {
		if (!pinPulled || !EquipmentAssetRegistry.isGrenadeItemId(grenadeId)) {
			return "";
		}
		String tag = EquipmentAssetRegistry.ID_F1_GRENADE.equals(grenadeId) ? "F-1" : "M67";
		return cooked ? tag + " COOKING!" : tag + " PIN PULLED";
	}

	/**
	 * Resolves the localized Option-1 grenade HUD hint for active pin-pull / hold / cook / reinsert phases,
	 * returning an empty string during {@code IDLE}, {@code THROW_WINDUP}, and {@code THROW_FOLLOW_THROUGH}.
	 */
	public static String resolveInfantryGrenadeHint(
		String grenadeId,
		EquipmentWorldRenderer.GrenadeAnimPhase phase,
		boolean cooked
	) {
		if (phase == null || !EquipmentAssetRegistry.isGrenadeItemId(grenadeId)) {
			return "";
		}
		return switch (phase) {
			case PIN_PULLING, PIN_HELD -> cooked
				? "\u0421\u041a\u041e\u0411\u0410 \u041e\u0422\u041f\u0423\u0429\u0415\u041d\u0410 \u2014 \u0411\u0420\u041e\u0421\u0410\u0419! [\u041e\u0422\u041f\u0423\u0421\u0422\u0418 \u041f\u041a\u041c]"
				: "\u0427\u0415\u041a\u0410 \u0412 \u0420\u0423\u041a\u0415 \u00b7 [\u041e\u0422\u041f\u0423\u0421\u0422\u0418 \u041f\u041a\u041c] \u0411\u0420\u041e\u0421\u041e\u041a \u00b7 [\u041b\u041a\u041c] \u0421\u041a\u041e\u0411\u0410 \u00b7 [R / \u0421\u041b\u041e\u0422] \u041e\u0422\u041c\u0415\u041d\u0410";
			case PIN_REINSERTING -> "\u0427\u0415\u041a\u0410 \u0412\u0421\u0422\u0410\u0412\u041b\u042f\u0415\u0422\u0421\u042f...";
			case IDLE, THROW_WINDUP, THROW_FOLLOW_THROUGH -> "";
		};
	}

	public static float resolveGrenadeCookDurationS(String grenadeId) {
		return EquipmentAssetRegistry.ID_F1_GRENADE.equals(grenadeId) ? 3.8f : 4.2f;
	}

	public static String resolveCarriedEwBadgeText(EwJammerEntry jammer) {
		if (jammer == null || !jammer.active() || jammer.justDestroyed() || jammer.hpRatio() <= 0.0f) {
			return "";
		}
		int radius = Math.max(1, Math.round(jammer.radiusM()));
		return "EW ACTIVE " + radius + "m";
	}

	public static int clampHudX(int x, int width, int screenW) {
		int maxX = Math.max(HUD_SAFE_MARGIN, screenW - Math.max(0, width) - HUD_SAFE_MARGIN);
		return Math.clamp(x, HUD_SAFE_MARGIN, maxX);
	}

	public static int clampHudY(int y, int height, int screenH) {
		int maxY = Math.max(HUD_SAFE_MARGIN, screenH - Math.max(0, height) - HUD_SAFE_MARGIN);
		return Math.clamp(y, HUD_SAFE_MARGIN, maxY);
	}

	public static MavicTopBarLayout computeMavicTopBarLayout(
		int screenW,
		int leftDesiredW,
		int rightDesiredW,
		int jitterX,
		int jitterY
	) {
		int safeW = Math.max(80, screenW);
		int barH = 14;
		int gap = 4;
		int minCompassW = 48;
		int maxCompassW = 160;
		int usableW = Math.max(0, safeW - HUD_SAFE_MARGIN * 2);

		int reqL = Math.max(24, leftDesiredW);
		int reqR = Math.max(24, rightDesiredW);
		int maxSideTotal = Math.max(48, usableW - minCompassW - gap * 2);
		int leftW = reqL;
		int rightW = reqR;
		if (leftW + rightW > maxSideTotal) {
			float scale = (float) maxSideTotal / (float) (leftW + rightW);
			leftW = Math.max(24, (int) Math.floor(leftW * scale));
			rightW = Math.max(24, maxSideTotal - leftW);
		}

		int baseY = Math.max(HUD_SAFE_MARGIN, 6 + jitterY);
		int maxLeftX = Math.max(HUD_SAFE_MARGIN, safeW - HUD_SAFE_MARGIN - rightW - gap * 2 - minCompassW - leftW);
		int leftX = Math.clamp(HUD_SAFE_MARGIN + 2 + jitterX, HUD_SAFE_MARGIN, maxLeftX);
		int leftRight = leftX + leftW;

		int minRightX = leftRight + gap * 2 + minCompassW;
		int maxRightX = Math.max(HUD_SAFE_MARGIN, safeW - HUD_SAFE_MARGIN - rightW);
		int rightX = Math.clamp(
			safeW - HUD_SAFE_MARGIN - 2 - rightW + jitterX,
			Math.min(minRightX, maxRightX),
			maxRightX
		);
		if (rightX < minRightX) {
			leftX = HUD_SAFE_MARGIN;
			leftRight = leftX + leftW;
			rightX = Math.clamp(Math.max(leftRight + gap * 2 + minCompassW, maxRightX), HUD_SAFE_MARGIN, maxRightX);
		}

		int availLeft = leftRight + gap;
		int availRight = rightX - gap;
		int availW = Math.max(0, availRight - availLeft);
		int compassW = Math.min(maxCompassW, availW);
		int idealCompassX = safeW / 2 - compassW / 2 + jitterX;
		int compassX = availW >= compassW
			? Math.clamp(idealCompassX, availLeft, availRight - compassW)
			: availLeft;

		return new MavicTopBarLayout(
			new HudRect(leftX, baseY, leftW, barH),
			new HudRect(compassX, baseY, compassW, barH),
			new HudRect(rightX, baseY, rightW, barH)
		);
	}

	public static int[] mapStickAxesToBoxCenter(
		int boxX,
		int boxY,
		int boxSize,
		int dotSize,
		float stickX,
		float stickY
	) {
		float clampedX = Float.isFinite(stickX) ? Math.clamp(stickX, -1.0f, 1.0f) : 0.0f;
		float clampedY = Float.isFinite(stickY) ? Math.clamp(stickY, -1.0f, 1.0f) : 0.0f;
		int safeSize = Math.max(4, boxSize);
		int safeDot = Math.clamp(dotSize, 2, safeSize);
		int centerX = boxX + safeSize / 2;
		int centerY = boxY + safeSize / 2;
		int maxOffset = Math.max(0, (safeSize - safeDot) / 2);
		int px = centerX + Math.round(clampedX * maxOffset);
		int py = centerY + Math.round(-clampedY * maxOffset);
		return new int[] {px, py};
	}

	static String resolveMavicFlightModeLabel(UavClientEntity uavEntity, float horizSpeedMps) {
		if (uavEntity == null) {
			return "HOVER";
		}
		return switch (uavEntity.currEntry().flightPhase()) {
			case GROUNDED_IDLE -> "GROUNDED";
			case FAILSAFE_RTH_OR_HOVER -> "RTH";
			case MANUAL_FPV_FLIGHT -> "MANUAL";
			case MANUAL_HOVER_RECON -> horizSpeedMps >= 1.5f ? "MANUAL" : "HOVER";
			default -> "HOVER";
		};
	}

	static String formatFlightTimeMmSs(float remainingSeconds) {
		int totalS = Float.isFinite(remainingSeconds) ? Math.max(0, Math.round(remainingSeconds)) : 0;
		return String.format(Locale.ROOT, "%02d:%02d", totalS / 60, totalS % 60);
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
		if (uavCam.isImpactStaticHoldActive()) {
			renderImpactDetonationStaticOverlay(gfx, font, uavCam, screenW, screenH, nowMs);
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

		if (mode != CameraFeedMode.MAVIC_GIMBAL) {
			int compassW = Math.min(160, Math.max(64, screenW - 216));
			int compassX = clampHudX(screenW / 2 - compassW / 2 + jitterX, compassW, screenW);
			int compassY = clampHudY(6 + (mode == CameraFeedMode.LANCET_NOSE ? 0 : jitterY), 22, screenH);
			renderUavCompassRibbon(gfx, font, compassX, compassY, compassW, headingDeg);
		}

		switch (mode) {
			case FPV_CAM -> renderFpvAnalogOsd(
				gfx, font, uavCam, uavEntity, tel, fiberOptic, fiberSnapped,
				linkQ, jammerInt, batteryRatio, jitterX, jitterY, screenW, screenH, nowMs
			);
			case MAVIC_GIMBAL -> renderMavicNadirHud(
				gfx, client, font, worldState, uavCam, uavEntity, tel, headingDeg, linkQ, jammerInt, batteryRatio,
				jitterX, jitterY, screenW, screenH, nowMs
			);
			case LANCET_NOSE -> renderLancetSeekerHud(
				gfx, font, uavCam, uavEntity, tel, linkQ, jammerInt, batteryRatio,
				screenW, screenH, nowMs
			);
			case PUMA_GIMBAL -> renderPumaIsrHud(
				gfx, client, font, worldState, controller, uavCam, uavEntity, cam,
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
		// 1) Grenade pin-pulled / cooking / reinserting pill near bottom-center above hotbar.
		EquipmentWorldRenderer.GrenadeAnimPhase gPhase = EquipmentWorldRenderer.localGrenadeAnimPhase();
		if (gPhase == EquipmentWorldRenderer.GrenadeAnimPhase.PIN_PULLING
			|| gPhase == EquipmentWorldRenderer.GrenadeAnimPhase.PIN_HELD
			|| gPhase == EquipmentWorldRenderer.GrenadeAnimPhase.PIN_REINSERTING) {
			String gId = EquipmentWorldRenderer.localGrenadeId();
			boolean cooked = EquipmentWorldRenderer.isLocalGrenadeCooked();
			String label = resolveInfantryGrenadeHint(gId, gPhase, cooked);
			if (!label.isEmpty()) {
				int pillW = Math.min(Math.max(76, screenW - 16), Math.max(76, font.width(label) + 14));
				int pillH = 15;
				int px = screenW / 2 - pillW / 2;
				int py = screenH - 56;
				boolean reinserting = gPhase == EquipmentWorldRenderer.GrenadeAnimPhase.PIN_REINSERTING;
				boolean pulse = cooked && !reinserting && ((nowMs / 160L) & 1L) == 0L;
				int accent = reinserting ? COLOR_CYAN : (cooked ? (pulse ? COLOR_ALERT : COLOR_WARN) : COLOR_WARN);
				gfx.fill(px, py, px + pillW, py + pillH, (cooked && !reinserting) ? PILL_WARN_BG : PILL_BG);
				float cookDurationS = resolveGrenadeCookDurationS(gId);
				float barFrac = reinserting
					? Math.clamp(1.0f - EquipmentWorldRenderer.localGrenadePhaseProgress01(), 0.05f, 1.0f)
					: (cooked
						? Math.clamp(EquipmentWorldRenderer.localGrenadeCookElapsedS(nowMs) / cookDurationS, 0.05f, 1.0f)
						: Math.clamp(EquipmentWorldRenderer.localGrenadePinPullProgress01(), 0.05f, 1.0f));
				int barW = Math.max(2, Math.round((pillW - 2) * barFrac));
				gfx.fill(px + 1, py + pillH - 2, px + 1 + barW, py + pillH, accent);
				int maxTextW = Math.max(0, pillW - 10);
				String drawLabel = label;
				if (font.width(drawLabel) > maxTextW) {
					int ellW = font.width("...");
					drawLabel = maxTextW > ellW
						? font.plainSubstrByWidth(drawLabel, maxTextW - ellW).stripTrailing() + "..."
						: font.plainSubstrByWidth(drawLabel, maxTextW);
				}
				gfx.centeredText(font, drawLabel, px + pillW / 2, py + 3, accent);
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
		int cx = Math.clamp(screenW / 2 + jitterX, 24, Math.max(24, screenW - 24));
		int cy = Math.clamp(screenH / 2 + jitterY, 24, Math.max(24, screenH - 24));
		int flags = uavEntity != null ? uavEntity.currEntry().flags() : 0;
		boolean acro = uavCam.isAcroMode();
		boolean motorsArmed = uavCam.flightPredictor().isMotorsArmed();
		boolean grounded = uavEntity != null && uavEntity.currEntry().flightPhase() == UavFlightPhase.GROUNDED_IDLE;
		boolean warheadArmed = (flags & Sector0Flags.UAV_FLAG_WARHEAD_ARMED) != 0;

		// Top-left OSD tags: FPV ACRO/STAB [TAB], motor ARMED/DISARMED [N], and GROUNDED badge.
		String modeStr = acro ? "ACRO" : "STAB";
		String topLeft = "FPV " + modeStr + " [TAB]";
		drawClampedPill(gfx, font, 8 + jitterX, 8 + jitterY, screenW, screenH, topLeft,
			acro ? COLOR_WARN : COLOR_CYAN, acro ? COLOR_WARN : COLOR_CYAN);

		String motorArmStr = motorsArmed ? "ARMED [N]" : "DISARMED [N]";
		int motorCol = motorsArmed ? COLOR_READY : COLOR_WARN;
		drawClampedPill(gfx, font, 8 + jitterX, 23 + jitterY, screenW, screenH, motorArmStr, motorCol, motorCol);
		if (grounded) {
			drawClampedPill(gfx, font, 8 + jitterX, 38 + jitterY, screenW, screenH, "GROUNDED", COLOR_WARN, COLOR_WARN);
		}

		// Top-right camera tilt and warhead/payload status badge
		String camStr = String.format(Locale.ROOT, "CAM %.0f\u00b0", uavCam.camTiltDeg());
		drawClampedPillRight(gfx, font, screenW - 8 + jitterX, 8 + jitterY, screenW, screenH, camStr, TEXT_BRIGHT, HAIRLINE);
		String rawPayloadId = resolveLoadedPayloadId(uavEntity, tel);
		boolean hasPayload = !rawPayloadId.isEmpty();
		String payloadBadge = formatFpvPayloadStatusBadge(rawPayloadId, warheadArmed);
		int badgeCol = !hasPayload ? COLOR_ALERT : (warheadArmed ? COLOR_ALERT : COLOR_WARN);
		drawClampedPillRight(gfx, font, screenW - 8 + jitterX, 23 + jitterY, screenW, screenH, payloadBadge,
			badgeCol, badgeCol);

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

		// Bottom-left Battery + Link / Fiber HUD (jitter-clamped)
		int barW = 108;
		int lx = clampHudX(8 + jitterX, barW, screenW);
		int baseY = clampHudY(screenH - 36 + jitterY, 14, screenH);
		int batPct = Math.round(batteryRatio * 100.0f);
		int batCol = batPct <= 20 ? COLOR_ALERT : (batPct <= 40 ? COLOR_WARN : COLOR_READY);
		drawLabeledBar(gfx, font, lx, baseY, barW, "BAT " + batPct + "%", batteryRatio, batCol);

		int warnY = clampHudY(cy - 34, 14, screenH);
		if (fiberOptic) {
			float usedM = tel != null ? Math.max(0.0f, tel.fiberUsedM()) : 0.0f;
			float maxM = (tel != null && tel.fiberMaxM() > 1.0f) ? tel.fiberMaxM() : 1800.0f;
			float tension = fiberSnapped ? 1.0f : (tel != null ? clamp01(tel.fiberTension01()) : 0.0f);
			String fiberLabel = String.format(Locale.ROOT, "FIBER %.0f/%.0f m", usedM, maxM);
			int fCol = fiberSnapped ? COLOR_ALERT : (tension >= 0.65f ? COLOR_WARN : COLOR_READY);
			drawClampedPill(gfx, font, lx, baseY - 34, screenW, screenH, fiberLabel, fCol, fCol);
			drawLabeledBar(gfx, font, lx, clampHudY(baseY - 17, 14, screenH), barW,
				"TENSION " + Math.round(tension * 100.0f) + "%", tension,
				fiberSnapped ? COLOR_ALERT : (tension >= 0.65f ? COLOR_WARN : COLOR_CYAN));

			if (fiberSnapped) {
				if (((nowMs / 200L) & 1L) == 0L) {
					drawCenterWarningBanner(gfx, font, cx, warnY, "FIBER SNAPPED", COLOR_ALERT, screenW);
				}
			} else if (tension >= 0.65f && ((nowMs / 240L) & 1L) == 0L) {
				drawCenterWarningBanner(gfx, font, cx, warnY, "! FIBER TENSION !", COLOR_WARN, screenW);
			}
		} else {
			int lqPct = Math.round(linkQ * 100.0f);
			int lqCol = linkQ < 0.25f ? COLOR_ALERT : (linkQ < 0.60f ? COLOR_WARN : COLOR_READY);
			drawLabeledBar(gfx, font, lx, clampHudY(baseY - 18, 14, screenH), barW, "LQ " + lqPct + "%", linkQ, lqCol);
			renderRfLinkWarnings(gfx, font, cx, warnY, linkQ, jammerInt, nowMs, screenW);
		}

		// Compact FPVtoMinecraft-style dual stick overlay (36x36 boxes at cx - 44 and cx + 8, above bottom hint).
		int stickPairW = FPV_STICK_BOX_SIZE * 2 + 16; // 88px => left=cx-44, right=cx+8
		int pairX = clampHudX(screenW / 2 - 44 + jitterX, stickPairW, screenW);
		int boxY = clampHudY(screenH - 64 + jitterY, FPV_STICK_BOX_SIZE + 10, screenH);
		int dotCol = motorsArmed ? COLOR_CYAN : COLOR_WARN;
		drawFpvStickBox(gfx, font, pairX, boxY, uavCam.getLeftStickX(), uavCam.getLeftStickY(), "THR/YAW", dotCol);
		drawFpvStickBox(gfx, font, pairX + 52, boxY, uavCam.getRightStickX(), uavCam.getRightStickY(), "PIT/ROL", dotCol);

		if (grounded && !motorsArmed) {
			String prompt = "[N] ARM  /  [W] THROTTLE";
			int pw = font.width(prompt) + 10;
			int px = clampHudX(screenW / 2 - pw / 2 + jitterX, pw, screenW);
			int py = clampHudY(boxY - 15, 13, screenH);
			drawPill(gfx, font, px, py, prompt, COLOR_WARN, COLOR_WARN);
		}

		String hint = "[N] ARM   [TAB] ACRO/STAB   [LMB] DETONATE   [I] EXIT";
		gfx.centeredText(font, hint, screenW / 2, clampHudY(screenH - 12, 9, screenH), TEXT_MUTED);
	}

	private static void renderMavicNadirHud(
		GuiGraphicsExtractor gfx,
		Minecraft client,
		Font font,
		ClientWorldState worldState,
		UavCameraState uavCam,
		UavClientEntity uavEntity,
		FpvLinkTelemetry tel,
		double headingDeg,
		float linkQ,
		float jammerInt,
		float batteryRatio,
		int jitterX,
		int jitterY,
		int screenW,
		int screenH,
		long nowMs
	) {
		int cx = Math.clamp(screenW / 2 + jitterX, 28, Math.max(28, screenW - 28));
		int cy = Math.clamp(screenH / 2 + jitterY, 28, Math.max(28, screenH - 28));
		boolean flir = uavCam.isFlirActive();
		boolean nadir = uavCam.isNadirMode();
		float zoom = uavCam.currentZoomFactor();
		String zoomStr = formatZoom(zoom);
		String sensorStr = flir ? "FLIR" : "EO";

		UavSnapshotBracket bracket = uavEntity != null
			? uavEntity.sampleAtFrameNs(Sector0WorldRenderer.frameTimeNs())
			: null;
		double uavX = 0.0;
		double uavZ = 0.0;
		float vx = 0.0f;
		float vy = 0.0f;
		float vz = 0.0f;
		if (bracket != null && bracket.prev() != null && bracket.next() != null) {
			float alpha = bracket.alpha();
			uavX = InterpolationMath.lerp(bracket.prev().pos()[0], bracket.next().pos()[0], alpha);
			uavZ = InterpolationMath.lerp(bracket.prev().pos()[2], bracket.next().pos()[2], alpha);
			vx = InterpolationMath.lerp(bracket.prev().vel()[0], bracket.next().vel()[0], alpha);
			vy = InterpolationMath.lerp(bracket.prev().vel()[1], bracket.next().vel()[1], alpha);
			vz = InterpolationMath.lerp(bracket.prev().vel()[2], bracket.next().vel()[2], alpha);
		} else if (uavEntity != null) {
			UavStateEntry curr = uavEntity.currEntry();
			uavX = curr.pos()[0];
			uavZ = curr.pos()[2];
			vx = curr.vel()[0];
			vy = curr.vel()[1];
			vz = curr.vel()[2];
		}

		float groundSpeedMps = (float) Math.hypot(vx, vz);
		float verticalSpeedMps = vy;
		float aglM = tel != null ? Math.max(0.0f, tel.aglAltitudeM()) : 0.0f;
		float distM = 0.0f;
		if (uavEntity != null && client != null && client.player != null) {
			distM = (float) Math.hypot(uavX - client.player.getX(), uavZ - client.player.getZ());
		}

		float serverFall = tel != null ? tel.dropFallTimeS() : 0.0f;
		float tFall = computeMavicFallTimeS(aglM, serverFall);
		String payloadId = (tel != null && !tel.loadedPayloadId().isEmpty())
			? tel.loadedPayloadId()
			: (uavEntity != null ? uavEntity.loadedPayloadId() : "");
		int remDrops = tel != null ? tel.remainingDrops() : (uavEntity != null ? uavEntity.remainingDrops() : 0);
		float remainingFuelS = (uavEntity != null && Float.isFinite(uavEntity.currEntry().remainingFuelS())
			&& uavEntity.currEntry().remainingFuelS() > 0.0f)
			? uavEntity.currEntry().remainingFuelS()
			: batteryRatio * MAVIC_NOMINAL_BATTERY_S;
		float liveGimbalPitchDeg = Math.clamp(
			nadir
				? UavCameraState.MAVIC_MIN_PITCH_DEG
				: (uavCam.flightPredictor().hasMavicYawInitialized()
					? uavCam.flightPredictor().smoothMavicPitchDeg()
					: uavCam.camTiltDeg()),
			UavCameraState.MAVIC_MIN_PITCH_DEG,
			UavCameraState.MAVIC_MAX_PITCH_DEG
		);

		// 1) Crisp translucent viewfinder corner framing brackets inset from screen edges.
		int frameL = 14;
		int frameR = screenW - 14;
		int frameT = 28;
		int frameB = screenH - 36;
		if (frameR - frameL > 90 && frameB - frameT > 64) {
			drawCornerBrackets(gfx, frameL, frameT, frameR - frameL, frameB - frameT, 16, VIEWFINDER_BRACKET);
		}
		renderReconTargetMarkers(gfx, font, worldState, uavEntity, screenW, screenH);

		// 2) Responsive non-overlapping DJI Pilot 2 top bar (Left status | Center compass | Right RC/Power).
		String modeStr = resolveMavicFlightModeLabel(uavEntity, groundSpeedMps);
		int modeCol = switch (modeStr) {
			case "RTH", "GROUNDED" -> COLOR_WARN;
			case "MANUAL" -> COLOR_CYAN;
			default -> COLOR_READY;
		};
		int lqPct = Math.round(linkQ * 100.0f);
		int lqCol = linkQ < 0.25f ? COLOR_ALERT : (linkQ < 0.60f ? COLOR_WARN : COLOR_READY);
		int batPct = Math.round(batteryRatio * 100.0f);
		int batCol = batPct <= 20 ? COLOR_ALERT : (batPct <= 40 ? COLOR_WARN : COLOR_READY);
		String lqStr = lqPct + "%";
		String batStr = batPct + "% " + formatFlightTimeMmSs(remainingFuelS);

		int zoomSlotW = Math.max(font.width(zoomStr), font.width("28.0x"));
		int leftDesiredW = 8 + font.width(modeStr) + 6 + font.width(sensorStr) + 6 + zoomSlotW
			+ (nadir ? (6 + font.width("NADIR")) : 0);
		int rightDesiredW = 10 + 11 + 3 + font.width(lqStr) + 6 + 14 + 3 + font.width(batStr);
		MavicTopBarLayout topBar = computeMavicTopBarLayout(screenW, leftDesiredW, rightDesiredW, jitterX, jitterY);

		// Left status block
		HudRect leftRect = topBar.leftStatus();
		gfx.fill(leftRect.x(), leftRect.y(), leftRect.right(), leftRect.bottom(), PILL_BG);
		gfx.horizontalLine(leftRect.x(), leftRect.right() - 1, leftRect.bottom() - 1, nadir ? COLOR_READY : HAIRLINE);
		gfx.enableScissor(leftRect.x() + 1, leftRect.y(), Math.max(leftRect.x() + 2, leftRect.right() - 1), leftRect.bottom());
		int lxCursor = leftRect.x() + 4;
		int lyText = leftRect.y() + 3;
		gfx.text(font, modeStr, lxCursor, lyText, modeCol);
		lxCursor += font.width(modeStr) + 3;
		gfx.verticalLine(lxCursor, leftRect.y() + 3, leftRect.bottom() - 3, HAIRLINE);
		lxCursor += 3;
		gfx.text(font, sensorStr, lxCursor, lyText, flir ? COLOR_CYAN : TEXT_BRIGHT);
		lxCursor += font.width(sensorStr) + 3;
		gfx.verticalLine(lxCursor, leftRect.y() + 3, leftRect.bottom() - 3, HAIRLINE);
		lxCursor += 3;
		gfx.text(font, zoomStr, lxCursor, lyText, zoom > 1.05f ? COLOR_WARN : TEXT_BRIGHT);
		if (nadir) {
			lxCursor += zoomSlotW + 3;
			gfx.verticalLine(lxCursor, leftRect.y() + 3, leftRect.bottom() - 3, COLOR_READY);
			lxCursor += 3;
			gfx.text(font, "NADIR", lxCursor, lyText, COLOR_READY);
		}
		gfx.disableScissor();

		// Center compact compass ribbon (dynamically clamped width)
		HudRect compRect = topBar.centerCompass();
		renderUavCompassRibbon(gfx, font, compRect.x(), compRect.y(), compRect.w(), headingDeg);

		// Top-right signal bars + LQ % + battery icon + % + remaining flight time MM:SS
		HudRect rightRect = topBar.rightPowerLink();
		gfx.fill(rightRect.x(), rightRect.y(), rightRect.right(), rightRect.bottom(), PILL_BG);
		gfx.horizontalLine(rightRect.x(), rightRect.right() - 1, rightRect.bottom() - 1,
			(linkQ < 0.25f || batPct <= 20) ? COLOR_ALERT : HAIRLINE);
		gfx.enableScissor(rightRect.x() + 1, rightRect.y(), Math.max(rightRect.x() + 2, rightRect.right() - 1), rightRect.bottom());
		int rxCursor = rightRect.x() + 5;
		int ryText = rightRect.y() + 3;
		drawSignalBars(gfx, rxCursor, rightRect.y() + 2, linkQ, lqCol);
		rxCursor += 13;
		gfx.text(font, lqStr, rxCursor, ryText, lqCol);
		rxCursor += font.width(lqStr) + 5;
		drawBatteryIcon(gfx, rxCursor, rightRect.y() + 3, batteryRatio, batCol);
		rxCursor += 16;
		gfx.text(font, batStr, rxCursor, ryText, batCol);
		gfx.disableScissor();

		// 3) Center tactical reticle with dynamic zoom brackets (tighten smoothly 1x -> 4x -> 12x -> 28x).
		int crossCol = flir ? 0xEBF0F8FF : COLOR_READY;
		float zoomT = Math.clamp((float) (Math.log(Math.max(1.0f, zoom)) / Math.log(28.0)), 0.0f, 1.0f);
		int zHalfW = Math.round(InterpolationMath.lerp(36.0f, 14.0f, zoomT));
		int zHalfH = Math.round(InterpolationMath.lerp(24.0f, 10.0f, zoomT));
		int zCornerLen = Math.max(4, Math.round(InterpolationMath.lerp(9.0f, 4.0f, zoomT)));
		int zBracketCol = flir ? 0xB8DCEAF4 : 0xB04BE365;
		drawCornerBrackets(gfx, cx - zHalfW + 1, cy - zHalfH + 1, zHalfW * 2, zHalfH * 2, zCornerLen, SHADOW);
		drawCornerBrackets(gfx, cx - zHalfW, cy - zHalfH, zHalfW * 2, zHalfH * 2, zCornerLen, zBracketCol);
		drawShadowedCrosshair(gfx, cx, cy, 10, 3, crossCol);

		// 4) Dynamic DRIFT LEAD ring when carrying drops (aglM > 0.5 && tFall > 0.05).
		if (uavEntity != null && remDrops > 0 && aglM > 0.5f && tFall > 0.05f) {
			double[] impactWorld = computeInterpolatedMavicDriftImpactWorldPos(bracket, aglM, tFall);
			float[] leadGui = impactWorld != null
				? projectWorldToGui(impactWorld[0], impactWorld[1], impactWorld[2])
				: null;
			if (leadGui != null) {
				int lx = Math.clamp(Math.round(leadGui[0]), 18, Math.max(18, screenW - 18));
				int ly = Math.clamp(Math.round(leadGui[1]), 18, Math.max(18, screenH - 18));
				drawDashedLine(gfx, cx, cy, lx, ly, 0x99F2BE38);
				drawPixelRing(gfx, lx, ly, 10, COLOR_WARN);
				gfx.fill(lx - 1, ly - 1, lx + 2, ly + 2, COLOR_WARN);
				int driftLblW = font.width("DRIFT LEAD");
				int driftX = clampHudX(lx + 12, driftLblW, screenW);
				int driftY = clampHudY(ly - 4, 9, screenH);
				gfx.text(font, "DRIFT LEAD", driftX, driftY, COLOR_WARN);
			}
		}

		// 5) Right vertical gimbal pitch ladder (0 deg to -90 deg) + compact ballistic/ordnance stack below.
		int ladderH = Math.clamp(screenH / 4, 54, 78);
		int ladderTop = clampHudY(34 + jitterY, ladderH + 10, screenH);
		int ladderBottom = ladderTop + ladderH;
		drawMavicGimbalPitchLadder(gfx, font, ladderTop, ladderH, liveGimbalPitchDeg, nadir, jitterX, screenW, screenH);

		int rightEdge = screenW - 8 + jitterX;
		int ry = ladderBottom + 10;
		drawClampedPillRight(gfx, font, rightEdge, ry, screenW, screenH,
			String.format(Locale.ROOT, "AGL %.1f m", aglM), TEXT_BRIGHT, HAIRLINE);
		drawClampedPillRight(gfx, font, rightEdge, ry + 15, screenW, screenH,
			String.format(Locale.ROOT, "T_fall %.2f s", tFall), COLOR_CYAN, HAIRLINE);
		String dropLabel = formatMavicPayloadStatusBadge(payloadId, remDrops);
		drawClampedPillRight(gfx, font, rightEdge, ry + 30, screenW, screenH,
			dropLabel, remDrops > 0 ? COLOR_WARN : TEXT_MUTED, remDrops > 0 ? COLOR_WARN : HAIRLINE);
		if (isMavicAirburstCapablePayload(payloadId)) {
			boolean opt = isMavicAirburstOptimal(payloadId, aglM);
			int airCol = opt ? COLOR_READY : COLOR_WARN;
			drawClampedPillRight(gfx, font, rightEdge, ry + 45, screenW, screenH,
				"AIRBURST OPT: 66\u201378 m", airCol, airCol);
		}

		// 6) Bottom-left DJI telemetry strip: ALT, DIST, SPD, V/S (raised above control legend, jitter-clamped).
		String telRow1 = String.format(Locale.ROOT, "ALT %.0f m   DIST %.0f m", aglM, distM);
		String telRow2 = String.format(Locale.ROOT, "SPD %.1f m/s   V/S %+.1f m/s", groundSpeedMps, verticalSpeedMps);
		int stripW = Math.max(font.width(telRow1), font.width(telRow2)) + 12;
		int stripH = 25;
		int stripX = clampHudX(8 + jitterX, stripW, screenW);
		int stripY = clampHudY(screenH - 66 + jitterY, stripH, screenH);
		gfx.fill(stripX, stripY, stripX + stripW, stripY + stripH, PILL_BG);
		gfx.fill(stripX, stripY, stripX + 2, stripY + stripH, COLOR_CYAN);
		gfx.text(font, telRow1, stripX + 6, stripY + 3, TEXT_BRIGHT);
		gfx.text(font, telRow2, stripX + 6, stripY + 14, TEXT_MUTED);

		renderRfLinkWarnings(gfx, font, cx, clampHudY(cy - 40, 14, screenH), linkQ, jammerInt, nowMs, screenW);

		// 7) Concise bottom control legend raised cleanly above chat/actionbar line (with [I] ВЫХОД).
		String legendFull = "[WASD] \u041f\u043e\u043b\u0451\u0442  [Space/Shift] \u0412\u044b\u0441\u043e\u0442\u0430  [Z] \u0417\u0443\u043c  [K] FLIR  [TAB] \u041d\u0430\u0434\u0438\u0440  [\u041b\u041a\u041c] \u0421\u0431\u0440\u043e\u0441  [R] RTH  [I] \u0412\u042b\u0425\u041e\u0414";
		int fullW = font.width(legendFull) + 12;
		if (fullW <= screenW - HUD_SAFE_MARGIN * 2) {
			int ly = clampHudY(screenH - 25, 13, screenH);
			int lx = clampHudX(screenW / 2 - fullW / 2, fullW, screenW);
			gfx.fill(lx, ly, lx + fullW, ly + 13, PILL_BG);
			gfx.centeredText(font, legendFull, lx + fullW / 2, ly + 3, TEXT_MUTED);
		} else {
			String line1 = "[WASD] \u041f\u043e\u043b\u0451\u0442  [Space/Shift] \u0412\u044b\u0441\u043e\u0442\u0430  [Z] \u0417\u0443\u043c  [K] FLIR";
			String line2 = "[TAB] \u041d\u0430\u0434\u0438\u0440  [\u041b\u041a\u041c] \u0421\u0431\u0440\u043e\u0441  [R] RTH  [I] \u0412\u042b\u0425\u041e\u0414";
			int w = Math.min(screenW - HUD_SAFE_MARGIN * 2, Math.max(font.width(line1), font.width(line2)) + 12);
			int lx = clampHudX(screenW / 2 - w / 2, w, screenW);
			int ly = clampHudY(screenH - 35, 22, screenH);
			gfx.fill(lx, ly, lx + w, ly + 22, PILL_BG);
			gfx.centeredText(font, line1, lx + w / 2, ly + 2, TEXT_MUTED);
			gfx.centeredText(font, line2, lx + w / 2, ly + 12, TEXT_BRIGHT);
		}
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
		UavClientEntity uavEntity,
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

		// ISR reticle + auto-spotted ground vehicle brackets
		renderReconTargetMarkers(gfx, font, worldState, uavEntity, screenW, screenH);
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

	static int resolveReconMarkerColor(int markerTeam, int localTeam) {
		int safeLocalTeam = localTeam > 0 ? localTeam : 1;
		return markerTeam != safeLocalTeam ? COLOR_RECON_HOSTILE : COLOR_CYAN;
	}

	private static void renderReconTargetMarkers(
		GuiGraphicsExtractor gfx,
		Font font,
		ClientWorldState worldState,
		UavClientEntity uavEntity,
		int screenW,
		int screenH
	) {
		if (!hasLatchedMatrices || worldState == null) {
			return;
		}
		TacticalMapSnapshot snap = worldState.latestTacticalMapSnapshot().orElse(null);
		if (snap == null || snap.blips().isEmpty()) {
			return;
		}
		List<ReconTargetMarker> markers = projectReconTargetMarkers(
			snap, LATCHED_VIEW_PROJ, latchedCamX, latchedCamY, latchedCamZ,
			screenW, screenH, MAX_RECON_HUD_MARKERS
		);
		if (markers.isEmpty()) {
			return;
		}
		int localTeam = (uavEntity != null && uavEntity.teamId() > 0) ? uavEntity.teamId() : 1;
		List<HudRect> placedLabels = new ArrayList<>(markers.size());
		for (ReconTargetMarker m : markers) {
			int bx = Math.clamp(Math.round(m.screenX()), 14, Math.max(14, screenW - 14));
			int by = Math.clamp(Math.round(m.screenY()), 14, Math.max(14, screenH - 14));
			int col = resolveReconMarkerColor(m.team(), localTeam);

			// Shadowed tactical corner brackets around target + crisp center diamond.
			drawCornerBrackets(gfx, bx - 9, by - 9, 18, 18, 4, SHADOW);
			drawCornerBrackets(gfx, bx - 10, by - 10, 20, 20, 4, col);
			drawSmallDiamond(gfx, bx, by, 3, col);

			String lbl = m.distanceLabel();
			int lw = font.width(lbl) + 6;
			int lh = 10;
			int lx = clampHudX(bx - lw / 2, lw, screenW);
			int ly = clampHudY(by + 12, lh, screenH);
			// Nudge overlapping labels vertically so clustered vehicles remain readable.
			for (int attempt = 0; attempt < 4; attempt++) {
				HudRect candidate = new HudRect(lx, ly, lw, lh);
				boolean overlaps = false;
				for (HudRect prev : placedLabels) {
					if (rectsOverlap(candidate, prev)) {
						overlaps = true;
						break;
					}
				}
				if (!overlaps) {
					break;
				}
				int shiftedDown = by + 12 + (attempt + 1) * (lh + 1);
				int shiftedUp = by - 12 - lh - attempt * (lh + 1);
				ly = shiftedDown + lh <= screenH - HUD_SAFE_MARGIN
					? clampHudY(shiftedDown, lh, screenH)
					: clampHudY(shiftedUp, lh, screenH);
			}
			placedLabels.add(new HudRect(lx, ly, lw, lh));
			gfx.fill(lx, ly, lx + lw, ly + lh, PILL_BG);
			gfx.horizontalLine(lx, lx + lw - 1, ly + lh - 1, col);
			gfx.text(font, lbl, lx + 3, ly + 1, col);
		}
	}

	private static void drawSmallDiamond(GuiGraphicsExtractor gfx, int cx, int cy, int r, int color) {
		for (int dy = -r; dy <= r; dy++) {
			int span = r - Math.abs(dy);
			gfx.fill(cx - span, cy + dy, cx - span + 1, cy + dy + 1, color);
			gfx.fill(cx + span, cy + dy, cx + span + 1, cy + dy + 1, color);
		}
	}

	private static boolean rectsOverlap(HudRect a, HudRect b) {
		return a.x() < b.right() && a.right() > b.x() && a.y() < b.bottom() && a.bottom() > b.y();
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
		renderRfLinkWarnings(gfx, font, cx, y, linkQ, jammerInt, nowMs, 0);
	}

	private static void renderRfLinkWarnings(
		GuiGraphicsExtractor gfx,
		Font font,
		int cx,
		int y,
		float linkQ,
		float jammerInt,
		long nowMs,
		int screenW
	) {
		if (linkQ < 0.05f) {
			if (((nowMs / 200L) & 1L) == 0L) {
				drawCenterWarningBanner(gfx, font, cx, y, "NO SIGNAL", COLOR_ALERT, screenW);
			}
		} else if (linkQ < 0.60f || jammerInt >= 0.25f) {
			if (((nowMs / 280L) & 1L) == 0L) {
				drawCenterWarningBanner(gfx, font, cx, y, "! RF INTERFERENCE !", COLOR_WARN, screenW);
			}
		}
	}

	private static void renderUavCompassRibbon(
		GuiGraphicsExtractor gfx,
		Font font,
		int x0,
		int y0,
		int barW,
		double headingDeg
	) {
		int safeBarW = Math.max(32, barW);
		int cx = x0 + safeBarW / 2;
		int ribbonH = 12;
		gfx.fill(x0, y0, x0 + safeBarW, y0 + ribbonH, 0x48080D12);
		gfx.horizontalLine(x0, x0 + safeBarW - 1, y0 + ribbonH, HAIRLINE);

		double fovSpanDeg = safeBarW < 100 ? 90.0 : 120.0;
		double pxPerDeg = safeBarW / fovSpanDeg;
		int left = x0 + 2;
		int right = x0 + safeBarW - 2;
		gfx.enableScissor(left, y0, Math.max(left + 1, right), y0 + ribbonH + 1);
		for (int deg = 0; deg < 360; deg += 15) {
			double delta = wrapDegrees(deg - headingDeg);
			if (Math.abs(delta) > fovSpanDeg * 0.55) {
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

	private static void drawFpvStickBox(
		GuiGraphicsExtractor gfx,
		Font font,
		int boxX,
		int boxY,
		float stickX,
		float stickY,
		String label,
		int dotColor
	) {
		int size = FPV_STICK_BOX_SIZE;
		int dot = FPV_STICK_DOT_SIZE;
		gfx.fill(boxX, boxY, boxX + size, boxY + size, 0x6E080D12);
		gfx.outline(boxX, boxY, size, size, HAIRLINE);
		int midX = boxX + size / 2;
		int midY = boxY + size / 2;
		gfx.horizontalLine(boxX + 2, boxX + size - 3, midY, 0x4490A8B8);
		gfx.verticalLine(midX, boxY + 2, boxY + size - 3, 0x4490A8B8);

		int[] dotCenter = mapStickAxesToBoxCenter(boxX, boxY, size, dot, stickX, stickY);
		int dx0 = dotCenter[0] - dot / 2;
		int dy0 = dotCenter[1] - dot / 2;
		gfx.fill(dx0 - 1, dy0 - 1, dx0 + dot + 1, dy0 + dot + 1, SHADOW);
		gfx.fill(dx0, dy0, dx0 + dot, dy0 + dot, dotColor);

		gfx.centeredText(font, label, midX, boxY + size + 2, TEXT_MUTED);
	}

	private static void drawSignalBars(GuiGraphicsExtractor gfx, int x, int y, float linkQ, int activeCol) {
		int litBars = linkQ < 0.05f ? 0 : (linkQ < 0.25f ? 1 : (linkQ < 0.55f ? 2 : (linkQ < 0.80f ? 3 : 4)));
		int baseY = y + 9;
		for (int i = 0; i < 4; i++) {
			int bh = 3 + i * 2;
			int bx = x + i * 3;
			int col = i < litBars ? activeCol : 0x55364552;
			gfx.fill(bx, baseY - bh, bx + 2, baseY, col);
		}
	}

	private static void drawBatteryIcon(GuiGraphicsExtractor gfx, int x, int y, float ratio01, int fillCol) {
		int w = 12;
		int h = 7;
		gfx.outline(x, y, w, h, HAIRLINE);
		gfx.fill(x + w, y + 2, x + w + 2, y + h - 2, HAIRLINE);
		int innerW = Math.round((w - 2) * clamp01(ratio01));
		if (innerW > 0) {
			gfx.fill(x + 1, y + 1, x + 1 + innerW, y + h - 1, fillCol);
		}
	}

	private static void drawMavicGimbalPitchLadder(
		GuiGraphicsExtractor gfx,
		Font font,
		int ladderTop,
		int ladderH,
		float pitchDeg,
		boolean nadir,
		int jitterX,
		int screenW,
		int screenH
	) {
		int spineX = clampHudX(screenW - 34 + jitterX, 30, screenW);
		int ladderBottom = ladderTop + ladderH;
		gfx.fill(spineX - 4, ladderTop - 3, Math.min(screenW - HUD_SAFE_MARGIN, spineX + 30), ladderBottom + 6, 0x56080D12);
		gfx.verticalLine(spineX, ladderTop, ladderBottom, HAIRLINE);

		for (int deg = 0; deg >= -90; deg -= 15) {
			float frac = -deg / 90.0f;
			int ty = ladderTop + Math.round(frac * ladderH);
			boolean major = (deg % 30) == 0;
			gfx.horizontalLine(spineX, spineX + (major ? 4 : 2), ty, major ? TEXT_BRIGHT : TEXT_MUTED);
			if (major) {
				String lbl = deg + "\u00b0";
				gfx.text(font, lbl, spineX + 6, ty - 3, TEXT_MUTED);
			}
		}

		float clampedPitch = Math.clamp(pitchDeg, -90.0f, 0.0f);
		int pointerY = ladderTop + Math.round((-clampedPitch / 90.0f) * ladderH);
		int pointerCol = nadir ? COLOR_READY : COLOR_CYAN;
		gfx.horizontalLine(spineX - 5, spineX, pointerY, pointerCol);
		gfx.fill(spineX - 2, pointerY - 1, spineX, pointerY + 2, pointerCol);

		String readout = String.format(Locale.ROOT, "%.0f\u00b0", clampedPitch);
		int rw = Math.max(22, font.width(readout) + 8);
		int rx = clampHudX(spineX - 7 - rw, rw, screenW);
		int ry = clampHudY(Math.clamp(pointerY - 6, ladderTop - 2, ladderBottom - 10), 12, screenH);
		gfx.fill(rx, ry, rx + rw, ry + 12, PILL_BG);
		gfx.horizontalLine(rx, rx + rw - 1, ry + 11, pointerCol);
		gfx.text(font, readout, rx + 4, ry + 2, pointerCol);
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

	private static void drawClampedPill(
		GuiGraphicsExtractor gfx,
		Font font,
		int x,
		int y,
		int screenW,
		int screenH,
		String text,
		int textCol,
		int borderCol
	) {
		int w = Math.max(24, font.width(text) + 10);
		int h = 13;
		drawPill(gfx, font, clampHudX(x, w, screenW), clampHudY(y, h, screenH), text, textCol, borderCol);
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

	private static void drawClampedPillRight(
		GuiGraphicsExtractor gfx,
		Font font,
		int rightEdgeX,
		int y,
		int screenW,
		int screenH,
		String text,
		int textCol,
		int borderCol
	) {
		int w = Math.max(24, font.width(text) + 10);
		int h = 13;
		drawPill(gfx, font, clampHudX(rightEdgeX - w, w, screenW), clampHudY(y, h, screenH), text, textCol, borderCol);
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
		int color,
		int screenW
	) {
		int w = font.width(text) + 16;
		int h = 14;
		int x = screenW > 0 ? clampHudX(cx - w / 2, w, screenW) : (cx - w / 2);
		gfx.fill(x, y, x + w, y + h, PILL_WARN_BG);
		gfx.outline(x, y, w, h, color);
		gfx.centeredText(font, text, x + w / 2, y + 3, color);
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

	private static void renderImpactDetonationStaticOverlay(
		GuiGraphicsExtractor gfx,
		Font font,
		UavCameraState uavCam,
		int screenW,
		int screenH,
		long nowMs
	) {
		float elapsed01 = uavCam.impactStaticElapsed01();
		// Crisp detonation flash in first ~30% of the 0.65 s hold, then dark analog static cut-out.
		if (elapsed01 < 0.32f) {
			float flashT = 1.0f - (elapsed01 / 0.32f);
			int alpha = Math.clamp(Math.round(flashT * flashT * 215.0f), 0, 220);
			gfx.fill(0, 0, screenW, screenH, (alpha << 24) | 0xFFF5E6);
		}
		int cx = screenW / 2;
		int cy = screenH / 2;
		if (((nowMs / 80L) & 1L) == 0L || elapsed01 > 0.25f) {
			drawCenterWarningBanner(
				gfx, font, cx, clampHudY(cy - 8, 16, screenH),
				"\u0421\u0418\u0413\u041d\u0410\u041b \u041f\u041e\u0422\u0415\u0420\u042f\u041d // \u041f\u041e\u0414\u0420\u042b\u0412",
				COLOR_ALERT, screenW
			);
		}
	}

	private static String resolveLoadedPayloadId(UavClientEntity uavEntity, FpvLinkTelemetry tel) {
		if (tel != null && tel.loadedPayloadId() != null && !tel.loadedPayloadId().isEmpty()) {
			return tel.loadedPayloadId();
		}
		if (uavEntity != null) {
			if (uavEntity.loadedPayloadId() != null && !uavEntity.loadedPayloadId().isEmpty()) {
				return uavEntity.loadedPayloadId();
			}
			if (uavEntity.payloadId() != null && !uavEntity.payloadId().isEmpty()) {
				return uavEntity.payloadId();
			}
		}
		return "";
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

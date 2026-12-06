package com.sector0.client.hud;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.hud.VehicleHologramRenderer.ProjectedHologram;
import com.sector0.client.hud.XRayProjection.CutawaySpan;
import com.sector0.client.hud.XRayProjection.ModuleCallout;
import com.sector0.client.hud.XRayProjection.ProjectedModule;
import com.sector0.client.hud.XRayProjection.ProjectedSegment;
import com.sector0.client.hud.XRayProjection.ProjectedXRay;
import com.sector0.client.input.BallisticReticleMath;
import com.sector0.client.input.OpticsState;
import com.sector0.client.input.VehicleInputController;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.model.VehicleSpec.SeatRole;
import com.sector0.client.model.VehicleSpec.ShellDef;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.model.VehicleSpec.WeaponRole;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.protocol.Sector0Messages.ModuleStatusEntry;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.protocol.Sector0Messages.ZoneHealthEntry;
import com.sector0.client.qa.QaBridgeServer;
import com.sector0.client.qa.QaTelemetryCollector.HudRect;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.ActiveSmokeCloud;
import com.sector0.client.state.ClientWorldState.ActiveXRayHit;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.VehicleClientEntity;
import java.util.ArrayList;
import java.util.EnumMap;
import java.util.List;
import java.util.Locale;
import java.util.Objects;
import net.fabricmc.fabric.api.client.rendering.v1.hud.HudElementRegistry;
import net.fabricmc.fabric.api.client.rendering.v1.hud.VanillaHudElements;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.ClipContext;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.HitResult;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix4f;
import org.joml.Vector3f;
import org.joml.Vector3fc;

/**
 * Minimalist frameless War Thunder tactical vehicle HUD:
 * slim top compass ribbon, non-overlapping optics header, 3D-projected rotating tank damage hologram,
 * War Thunder segmented aiming circle + barrel-occluded gun circle with radial reload arc,
 * bottom-center ammo & consumables strip, on-foot boarding prompt, animated X-ray hitcam, and medical HUD.
 */
public final class Sector0HudRenderer {
	public static final int OUTER_RETICLE_RADIUS_PX = 20;
	public static final int INNER_RETICLE_RADIUS_PX = 9;
	public static final int RELOAD_ARC_RADIUS_PX = 11;

	private static final int PILL_BG = 0x700A0F14;
	private static final int PILL_ACTIVE_BG = 0x94121C24;
	private static final int HAIRLINE_MUTED = 0x668CA4B4;
	private static final int SHADOW_STROKE = 0xAA060A0D;
	private static final int TEXT_BRIGHT = 0xFFEBF2F7;
	private static final int TEXT_MUTED = 0xFF98A8B4;
	private static final int TEXT_DIM = 0xFF66747E;
	private static final int COLOR_READY = 0xFF4BE365;
	private static final int COLOR_WARN = 0xFFF2BE38;
	private static final int COLOR_ORANGE = 0xFFEE8428;
	private static final int COLOR_ALERT = 0xFFE84242;
	private static final int COLOR_CYAN = 0xFF56DCF2;
	private static final int[] RANGE_LADDER_METERS = {400, 800, 1200, 1600, 2000};
	private static final float[][] SEGMENTED_CIRCLE_ARCS = {
		{20.0f, 70.0f},
		{110.0f, 160.0f},
		{200.0f, 250.0f},
		{290.0f, 340.0f}
	};

	private static float lastObservedReload = 1.0f;
	private static long readyPulseUntilMs;

	public record HudLayout(
		HudRect compass,
		HudRect opticsHeader,
		HudRect hologram,
		HudRect telemetry,
		HudRect weaponBar,
		HudRect reticle,
		HudRect xray,
		HudRect medical,
		HudRect enterPrompt
	) {
		public List<HudRect> activeRects() {
			List<HudRect> out = new ArrayList<>(9);
			if (compass != null) out.add(compass);
			if (opticsHeader != null) out.add(opticsHeader);
			if (hologram != null) out.add(hologram);
			if (telemetry != null) out.add(telemetry);
			if (weaponBar != null) out.add(weaponBar);
			if (reticle != null) out.add(reticle);
			if (xray != null) out.add(xray);
			if (medical != null) out.add(medical);
			if (enterPrompt != null) out.add(enterPrompt);
			return List.copyOf(out);
		}
	}

	private Sector0HudRenderer() {
	}

	public static void register(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		OpticsState optics,
		VehicleInputController controller
	) {
		Objects.requireNonNull(worldState, "worldState");
		Objects.requireNonNull(assets, "assets");
		Objects.requireNonNull(optics, "optics");
		Objects.requireNonNull(controller, "controller");

		HudElementRegistry.attachElementBefore(
			VanillaHudElements.CHAT,
			Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "hud"),
			gfx -> render(gfx, worldState, assets, optics, controller)
		);
	}

	/**
	 * Pure-Java deterministic HUD layout solver guaranteeing zero overlap across all GUI scales
	 * ({@code 427x240}, {@code 480x270}, {@code 640x360}, {@code 960x540}, {@code 1280x720}, {@code 1920x1080}).
	 */
	public static HudLayout computeLayout(
		int screenW,
		int screenH,
		boolean seated,
		boolean firstPersonOptics,
		int opticsHeaderTextW,
		boolean xrayActive,
		boolean medicalActive,
		boolean enterPromptActive,
		int enterPromptTextW
	) {
		int cx = screenW / 2;
		int cy = screenH / 2;

		HudRect compass = null;
		HudRect opticsHeader = null;
		HudRect hologram = null;
		HudRect telemetry = null;
		HudRect weaponBar = null;
		HudRect reticle = null;
		HudRect xray = null;
		HudRect medical = null;
		HudRect enterPrompt = null;

		if (medicalActive) {
			medical = new HudRect("medical", 6, 6, 78, 76);
		}

		if (xrayActive) {
			int boxW = screenW < 480 ? 124 : (screenW < 540 ? 140 : XRayProjection.DEFAULT_WIDTH);
			int boxH = screenH < 260 ? 62 : XRayProjection.DEFAULT_HEIGHT;
			int totalH = 11 + boxH + 31;
			int x0 = Math.max(8, screenW - boxW - 8);
			xray = new HudRect("xray", x0, 34, boxW, totalH);
		}

		if (seated) {
			int compW = Math.min(180, Math.max(110, screenW - 260));
			compass = new HudRect("compass", (screenW - compW) / 2, 4, compW, 23);

			if (firstPersonOptics) {
				int maxOptW = xray != null
					? Math.max(84, (xray.x() - cx - 8) * 2)
					: Math.max(84, screenW - 180);
				int optW = Math.clamp(opticsHeaderTextW + 12, 84, Math.min(164, maxOptW));
				opticsHeader = new HudRect("optics_header", cx - optW / 2, 34, optW, 11);
			}

			int telW = screenW < 520 ? 110 : 134;
			int telH = 20;
			telemetry = new HudRect("telemetry", 8, screenH - telH - 4, telW, telH);

			int holoW = screenH < 260 ? 74 : VehicleHologramRenderer.DEFAULT_WIDTH;
			int holoH = screenH < 260 ? 74 : VehicleHologramRenderer.DEFAULT_HEIGHT;
			hologram = new HudRect("hologram", 8, telemetry.y() - 4 - holoH, holoW, holoH);

			int barH = 26;
			int telRight = telemetry.x() + telemetry.w();
			int barW = Math.min(284, Math.max(180, screenW - telRight - 14));
			int barX = Math.max((screenW - barW) / 2, telRight + 6);
			barX = Math.min(barX, Math.max(telRight + 6, screenW - barW - 4));
			weaponBar = new HudRect("weapon_bar", barX, screenH - barH - 4, barW, barH);

			int retR = OUTER_RETICLE_RADIUS_PX + 1;
			reticle = new HudRect("reticle", cx - retR, cy - retR, retR * 2, retR * 2);
		} else if (enterPromptActive) {
			int pW = Math.min(Math.max(96, screenW - 24), Math.max(96, enterPromptTextW + 16));
			int pH = 15;
			int minYBelowXray = (xray != null && screenH < 300) ? xray.y() + xray.h() + 5 : 0;
			int pY = Math.max(cy + 22, minYBelowXray);
			enterPrompt = new HudRect("enter_prompt", cx - pW / 2, pY, pW, pH);
		}

		return new HudLayout(compass, opticsHeader, hologram, telemetry, weaponBar, reticle, xray, medical, enterPrompt);
	}

	/**
	 * Samples deduplicated integer pixels along a circular arc from {@code startDeg} to {@code endDeg}
	 * (0 deg = +X right, 90 deg = +Y down, -90 deg = 12 o'clock top).
	 */
	public static List<int[]> sampleArcPixels(int cx, int cy, float radius, float startDeg, float endDeg) {
		if (!Float.isFinite(radius) || radius <= 0.5f || !Float.isFinite(startDeg) || !Float.isFinite(endDeg)) {
			return List.of();
		}
		float sweep = endDeg - startDeg;
		if (Math.abs(sweep) < 1e-4f) {
			return List.of();
		}
		int steps = Math.max(8, (int) Math.ceil(Math.abs(Math.toRadians(sweep)) * radius * 2.2));
		List<int[]> pts = new ArrayList<>(steps + 1);
		int prevX = Integer.MIN_VALUE;
		int prevY = Integer.MIN_VALUE;
		for (int i = 0; i <= steps; i++) {
			double rad = Math.toRadians(startDeg + sweep * ((double) i / steps));
			int px = cx + (int) Math.round(Math.cos(rad) * radius);
			int py = cy + (int) Math.round(Math.sin(rad) * radius);
			if (px != prevX || py != prevY) {
				pts.add(new int[] {px, py});
				prevX = px;
				prevY = py;
			}
		}
		return pts;
	}

	/**
	 * Samples pixels for the 4-arc War Thunder segmented/broken aiming circle with cardinal gaps.
	 */
	public static List<int[]> sampleSegmentedCirclePixels(int cx, int cy, float radius) {
		List<int[]> out = new ArrayList<>();
		for (float[] span : SEGMENTED_CIRCLE_ARCS) {
			out.addAll(sampleArcPixels(cx, cy, radius, span[0], span[1]));
		}
		return out;
	}

	/**
	 * Samples pixels for a clockwise radial reload arc starting at 12 o'clock (-90 deg) for {@code progress in [0..1]}.
	 */
	public static List<int[]> sampleReloadArcPixels(int cx, int cy, float radius, float reloadProgress) {
		if (!Float.isFinite(reloadProgress)) {
			return List.of();
		}
		float p = Math.clamp(reloadProgress, 0.0f, 1.0f);
		if (p <= 1e-4f) {
			return List.of();
		}
		return sampleArcPixels(cx, cy, radius, -90.0f, -90.0f + 360.0f * p);
	}

	/**
	 * Computes aspect-independent circular scope aperture radius so 21:9 ultrawide monitors show a true circle.
	 */
	public static int computeOpticsCircleRadius(int screenW, int screenH) {
		return Math.max(16, Math.round(screenH * 0.485f));
	}

	/**
	 * Projects 1st-person gunner mouse-lead angles onto screen coordinates clamped inside the circular scope aperture.
	 */
	public static int[] projectGunnerLeadPixels(
		float leadYawDeg,
		float leadPitchDeg,
		float fovDeg,
		int screenW,
		int screenH
	) {
		int cx = screenW / 2;
		int cy = screenH / 2;
		float safeYaw = Float.isFinite(leadYawDeg) ? leadYawDeg : 0.0f;
		float safePitch = Float.isFinite(leadPitchDeg) ? leadPitchDeg : 0.0f;
		float safeFov = Float.isFinite(fovDeg) ? Math.clamp(fovDeg, 1.0f, 170.0f) : 70.0f;
		float aspect = (float) Math.max(1, screenW) / (float) Math.max(1, screenH);
		double dx = (safeYaw / (safeFov * aspect * 0.5)) * (screenW * 0.5);
		double dy = (safePitch / (safeFov * 0.5)) * (screenH * 0.5);
		double maxR = Math.max(4.0, computeOpticsCircleRadius(screenW, screenH) - 10.0);
		double dist = Math.hypot(dx, dy);
		if (dist > maxR && dist > 1e-6) {
			double scale = maxR / dist;
			dx *= scale;
			dy *= scale;
		}
		return new int[] {cx + (int) Math.round(dx), cy + (int) Math.round(dy)};
	}

	/**
	 * Computes reload arc color: red (0%) -> orange (50%) -> amber (99%) -> ready green (100%).
	 */
	public static int reloadArcColor(float reloadProgress, boolean disabled, boolean crewSwapping) {
		if (disabled) {
			return COLOR_ALERT;
		}
		if (crewSwapping) {
			return COLOR_WARN;
		}
		float p = Float.isFinite(reloadProgress) ? Math.clamp(reloadProgress, 0.0f, 1.0f) : 0.0f;
		if (p >= 0.999f) {
			return COLOR_READY;
		}
		if (p < 0.5f) {
			return lerpColor(COLOR_ALERT, COLOR_ORANGE, p * 2.0f);
		}
		return lerpColor(COLOR_ORANGE, COLOR_WARN, (p - 0.5f) * 2.0f);
	}

	private static void render(
		GuiGraphicsExtractor gfx,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		OpticsState optics,
		VehicleInputController controller
	) {
		Minecraft client = Minecraft.getInstance();
		LocalPlayer player = client.player;
		if (player == null || client.level == null) {
			return;
		}
		int screenW = gfx.guiWidth();
		int screenH = gfx.guiHeight();
		if (screenW <= 0 || screenH <= 0) {
			return;
		}
		boolean qaActive = QaBridgeServer.isActive();
		if (qaActive) {
			QaBridgeServer.telemetry().beginHudFrame(screenW, screenH);
		}

		Font font = client.font;
		SeatBinding seat = worldState.localSeat().orElse(null);
		VehicleClientEntity vehicle = seat != null ? worldState.vehicle(seat.vehicleId()).orElse(null) : null;
		boolean activeVehicleSeated = seat != null && vehicle != null && !vehicle.isKnockedOut();

		MedicalState med = worldState.localMedical(player.getId()).orElse(null);
		boolean medicalVisible = med != null && shouldShowMedical(med);

		ActiveXRayHit activeXRay = worldState.activeXRay().orElse(null);
		boolean xrayVisible = activeXRay != null && !XRayProjection.isExpired(activeXRay.ageSeconds());

		String enterPromptText = activeVehicleSeated ? null : controller.enterablePrompt().orElse(null);

		String opticsHeaderStr = "";
		VehicleAssets va = null;
		SeatDef seatDef = null;
		OpticDef activeOptic = null;
		WeaponDef activeWeapon = null;
		ShellDef activeShell = null;
		if (activeVehicleSeated) {
			try {
				va = assets.get(vehicle.specId());
			} catch (RuntimeException ex) {
				activeVehicleSeated = false;
			}
		}
		if (activeVehicleSeated && va != null) {
			VehicleSpec spec = va.spec();
			seatDef = spec.findSeat(seat.seatId()).orElse(null);
			boolean isRcws = seatDef != null && seatDef.role() == SeatRole.RCWS_MG;
			activeWeapon = findWeaponByRole(spec, isRcws ? WeaponRole.RCWS_MG : WeaponRole.MAIN_CANNON);
			activeOptic = seatDef != null && seatDef.opticId() != null
				? spec.findOptic(seatDef.opticId()).orElse(null)
				: null;
			activeShell = resolveActiveShell(spec, activeWeapon, vehicle.currState().selectedAmmoSlot());
			if (optics.firstPersonOptics()) {
				opticsHeaderStr = buildOpticsHeaderText(optics, activeOptic, vehicle.currState());
			}
		}

		HudLayout layout = computeLayout(
			screenW,
			screenH,
			activeVehicleSeated,
			activeVehicleSeated && optics.firstPersonOptics(),
			opticsHeaderStr.isEmpty() ? 0 : font.width(opticsHeaderStr),
			xrayVisible,
			medicalVisible,
			enterPromptText != null,
			enterPromptText != null ? font.width(enterPromptText) : 0
		);

		if (activeVehicleSeated && va != null) {
			renderVehicleOverlay(
				gfx, client, font, worldState, va, optics, seatDef, activeOptic, activeWeapon, activeShell,
				vehicle, opticsHeaderStr, layout, screenW, screenH
			);
		} else if (enterPromptText != null && layout.enterPrompt() != null) {
			renderEnterPrompt(gfx, font, enterPromptText, layout.enterPrompt());
		}

		if (xrayVisible && layout.xray() != null) {
			renderXRayHitcam(gfx, font, worldState, assets, activeXRay, layout.xray());
		}
		if (medicalVisible && layout.medical() != null) {
			renderMedicalHud(gfx, font, med, layout.medical(), screenW, screenH);
		}
		if (qaActive) {
			QaBridgeServer.telemetry().endHudFrame();
		}
	}

	private static void renderVehicleOverlay(
		GuiGraphicsExtractor gfx,
		Minecraft client,
		Font font,
		ClientWorldState worldState,
		VehicleAssets va,
		OpticsState optics,
		SeatDef seatDef,
		OpticDef activeOptic,
		WeaponDef activeWeapon,
		ShellDef activeShell,
		VehicleClientEntity vehicle,
		String opticsHeaderStr,
		HudLayout layout,
		int screenW,
		int screenH
	) {
		VehicleSpec spec = va.spec();
		VehicleState curr = vehicle.currState();
		InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePoseNs(vehicle, va, Sector0WorldRenderer.frameTimeNs());
		Camera cam = client.gameRenderer.mainCamera();
		if (cam == null || !cam.isInitialized()) {
			return;
		}
		Matrix4f viewProj = cam.getViewRotationProjectionMatrix(new Matrix4f());
		float fovDeg = Math.clamp(cam.getFov(), 1.0f, 170.0f);

		if (optics.isFlirActive()) {
			renderFlirInsideSmokeVeil(gfx, worldState, cam, screenW, screenH);
		}

		if (optics.firstPersonOptics()) {
			renderOpticsOverlay(
				gfx, font, optics, activeOptic, activeShell, curr, opticsHeaderStr,
				layout.opticsHeader(), fovDeg, screenW, screenH
			);
		}

		renderDualReticle(gfx, client, cam, viewProj, interp, activeWeapon, curr, optics, layout.reticle(), fovDeg, screenW, screenH);
		renderCompass(gfx, font, cam, interp, layout.compass());
		renderHologramAndTelemetry(gfx, font, va, interp, seatDef, curr, layout.hologram(), layout.telemetry());
		renderWeaponBar(gfx, font, spec, activeWeapon, curr, optics, layout.weaponBar());
	}

	private static void renderEnterPrompt(GuiGraphicsExtractor gfx, Font font, String prompt, HudRect rect) {
		recordQaHudRect(rect);
		gfx.fill(rect.x(), rect.y(), rect.x() + rect.w(), rect.y() + rect.h(), 0x780B1014);
		gfx.horizontalLine(rect.x(), rect.x() + rect.w() - 1, rect.y() + rect.h() - 1, 0x9956C8E8);

		int ty = rect.y() + 4;
		if (prompt.startsWith("[F]")) {
			String keyPart = "[F]";
			String rest = prompt.substring(3);
			int totalW = font.width(prompt);
			int sx = rect.x() + (rect.w() - totalW) / 2;
			gfx.text(font, keyPart, sx, ty, COLOR_WARN);
			gfx.text(font, rest, sx + font.width(keyPart), ty, TEXT_BRIGHT);
		} else {
			gfx.centeredText(font, prompt, rect.x() + rect.w() / 2, ty, TEXT_BRIGHT);
		}
	}

	private static void renderFlirInsideSmokeVeil(
		GuiGraphicsExtractor gfx,
		ClientWorldState worldState,
		Camera cam,
		int screenW,
		int screenH
	) {
		// External FLIR smoke clouds are rendered in 3D as translucent multi-puff billowing clusters
		// by Sector0VfxRenderer; apply only a smooth full-screen haze when the camera is inside a cloud core.
		List<ActiveSmokeCloud> clouds = worldState.smokeClouds();
		if (clouds.isEmpty()) {
			return;
		}
		Vec3 camPos = cam.position();
		float maxVeil = 0.0f;
		for (ActiveSmokeCloud cloud : clouds) {
			if (!cloud.blocksThermal() || cloud.remainingS() <= 0.0f) {
				continue;
			}
			double[] c = cloud.center();
			double dx = c[0] - camPos.x;
			double dy = c[1] - camPos.y;
			double dz = c[2] - camPos.z;
			double dist = Math.sqrt(dx * dx + dy * dy + dz * dz);
			double coreR = Math.max(cloud.radiusM(), 0.5f) * 0.80;
			if (dist < coreR) {
				float fade = Math.clamp(cloud.remainingS() / Math.max(cloud.durationS() * 0.25f, 0.2f), 0.0f, 1.0f);
				float depth = (float) Math.clamp(1.0 - (dist / coreR), 0.0, 1.0);
				maxVeil = Math.max(maxVeil, fade * (0.45f + 0.50f * depth));
			}
		}
		if (maxVeil > 0.01f) {
			gfx.fill(0, 0, screenW, screenH, withAlpha(0xFFE0E5EA, maxVeil));
		}
	}

	private static String buildOpticsHeaderText(OpticsState optics, OpticDef optic, VehicleState curr) {
		String sensor = optics.isFlirActive() ? "FLIR" : (optics.isNvgActive() ? "NVG" : "DAY");
		String opticPrefix = "";
		if (optic != null) {
			OpticsState.FirstPersonOpticRole role = OpticsState.classifyOpticRole(optic.id());
			if (role == OpticsState.FirstPersonOpticRole.COMMANDER) {
				opticPrefix = "CITV ";
			} else if (role == OpticsState.FirstPersonOpticRole.RCWS) {
				opticPrefix = "RCWS ";
			}
		}
		String zoomLabel = formatZoom(optics.currentZoom(optic));
		String lrfHeader = curr.lrfDistanceM().isPresent()
			? String.format(Locale.ROOT, "%.0fm", curr.lrfDistanceM().get())
			: "----";
		return opticPrefix + sensor + " " + zoomLabel + " | LRF " + lrfHeader;
	}

	private static void renderOpticsOverlay(
		GuiGraphicsExtractor gfx,
		Font font,
		OpticsState optics,
		OpticDef optic,
		ShellDef shell,
		VehicleState curr,
		String headerText,
		HudRect headerRect,
		float fovDeg,
		int screenW,
		int screenH
	) {
		boolean nvg = optics.isNvgActive();
		boolean flir = optics.isFlirActive();
		if (nvg) {
			for (int y = 0; y < screenH; y += 3) {
				gfx.fill(0, y, screenW, y + 1, 0x16001A08);
			}
		}

		int cx = screenW / 2;
		int cy = screenH / 2;
		// True aspect-independent circular scope aperture mask (jet-black wings on 21:9 ultrawide).
		int apertureR = computeOpticsCircleRadius(screenW, screenH);
		drawOpticsVignette(gfx, cx, cy, apertureR, screenW, screenH);

		int reticleColor = nvg ? 0xDD4BFF7A : (flir ? 0xDDECF6FC : 0xDD28E05A);
		int frameColor = nvg ? 0xBB44D868 : (flir ? 0xCCD8EAF5 : 0xB898B0A0);
		int bracketHalf = Math.max(24, Math.round(apertureR * 0.58f));
		drawCornerBrackets(gfx, cx - bracketHalf, cy - bracketHalf, bracketHalf * 2, bracketHalf * 2, 10, frameColor);

		// Horizontal stadia + mil lead hashes with subtle shadow
		drawShadowedHLine(gfx, cx - 78, cx - 8, cy, reticleColor);
		drawShadowedHLine(gfx, cx + 8, cx + 78, cy, reticleColor);
		for (int offset : new int[] {-60, -40, -20, 20, 40, 60}) {
			gfx.verticalLine(cx + offset, cy - 3, cy + 3, reticleColor);
		}

		// Vertical drop line + ballistic range ticks
		int ladderBottom = Math.max(cy + 8, Math.min(screenH - 42, cy + 94));
		gfx.verticalLine(cx, cy - 12, cy - 5, reticleColor);
		gfx.verticalLine(cx, cy + 5, ladderBottom, reticleColor);

		float muzzleVel = shell != null ? shell.muzzleVelocityMps() : 1680.0f;
		float dragCoeff = shell != null ? shell.dragCoeff() : 0.00018f;
		int lastLabelY = cy + 2;
		for (int i = 0; i < RANGE_LADDER_METERS.length; i++) {
			int rangeM = RANGE_LADDER_METERS[i];
			int dropPx = Math.round(BallisticReticleMath.dropPixels(rangeM, muzzleVel, dragCoeff, fovDeg, screenH));
			int ty = cy + dropPx;
			if (dropPx < 6 || ty > ladderBottom - 2) {
				continue;
			}
			gfx.horizontalLine(cx - 5, cx + 5, ty, reticleColor);
			if (ty - lastLabelY >= 9) {
				String tag = Integer.toString(rangeM / 100);
				int lx = (i & 1) == 0 ? cx + 8 : cx - 8 - font.width(tag);
				gfx.text(font, tag, lx, ty - 4, reticleColor);
				lastLabelY = ty;
			}
		}

		// LRF auto-drop tick
		if (curr.lrfDistanceM().isPresent()) {
			float lrfDist = curr.lrfDistanceM().get();
			int lrfDropPx = Math.round(BallisticReticleMath.dropPixels(lrfDist, muzzleVel, dragCoeff, fovDeg, screenH));
			int ly = Math.clamp(cy + lrfDropPx, cy, ladderBottom);
			int lrfColor = nvg ? 0xFFB8FF80 : COLOR_WARN;
			gfx.horizontalLine(cx - 12, cx - 3, ly, lrfColor);
			gfx.horizontalLine(cx + 3, cx + 12, ly, lrfColor);
			gfx.fill(cx - 1, ly - 1, cx + 2, ly + 2, lrfColor);
			gfx.text(font, String.format(Locale.ROOT, "%.0fm", lrfDist), cx + 15, ly - 4, lrfColor);
		}

		if (headerRect != null && !headerText.isEmpty()) {
			recordQaHudRect(headerRect);
			gfx.fill(headerRect.x(), headerRect.y(), headerRect.x() + headerRect.w(), headerRect.y() + headerRect.h(), PILL_BG);
			gfx.horizontalLine(headerRect.x(), headerRect.x() + headerRect.w() - 1, headerRect.y() + headerRect.h() - 1, frameColor);
			gfx.centeredText(font, headerText, headerRect.x() + headerRect.w() / 2, headerRect.y() + 2, TEXT_BRIGHT);
		}
	}

	private static void renderDualReticle(
		GuiGraphicsExtractor gfx,
		Minecraft client,
		Camera cam,
		Matrix4f viewProj,
		InterpolatedVehiclePose interp,
		WeaponDef weapon,
		VehicleState curr,
		OpticsState optics,
		HudRect reticleRect,
		float fovDeg,
		int screenW,
		int screenH
	) {
		if (reticleRect != null) {
			recordQaHudRect(reticleRect);
		}

		// Track reload completion for brief green ready-pulse feedback
		float reload = Math.clamp(curr.reloadProgress(), 0.0f, 1.0f);
		long nowMs = System.currentTimeMillis();
		if (lastObservedReload < 0.995f && reload >= 0.999f) {
			readyPulseUntilMs = nowMs + 450L;
		}
		lastObservedReload = reload;
		boolean readyPulse = nowMs < readyPulseUntilMs;

		Vec3 camPos = cam.position();
		Vector3fc fwd = cam.forwardVector();
		Vec3 dir = new Vec3(fwd.x(), fwd.y(), fwd.z());
		if (dir.lengthSqr() < 1e-8) {
			dir = new Vec3(0.0, 0.0, -1.0);
		} else {
			dir = dir.normalize();
		}
		Vec3 rayEnd = camPos.add(dir.scale(VehicleInputController.MAX_AIM_DISTANCE_M));
		BlockHitResult hit = client.level.clip(
			new ClipContext(camPos, rayEnd, ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, client.player)
		);
		Vec3 desiredWorld = hit.getType() != HitResult.Type.MISS ? hit.getLocation() : rayEnd;

		int cx = screenW / 2;
		int cy = screenH / 2;
		boolean mainWeapon = weapon != null && weapon.role() == WeaponRole.MAIN_CANNON;
		boolean disabled = mainWeapon
			&& (curr.flags() & (Sector0Flags.FLAG_BREECH_DISABLED | Sector0Flags.FLAG_TURRET_RING_DISABLED)) != 0;
		boolean swapping = mainWeapon && curr.crewSwapTimerS().isPresent();
		int reloadColor = reloadArcColor(reload, disabled, swapping);

		if (!optics.firstPersonOptics()) {
			// Outer War Thunder broken/segmented mouse-aim circle
			Vector3f camRelDesired = new Vector3f(
				(float) (desiredWorld.x - camPos.x),
				(float) (desiredWorld.y - camPos.y),
				(float) (desiredWorld.z - camPos.z)
			);
			var desiredScreen = BallisticReticleMath.projectWorldToScreen(camRelDesired, viewProj, screenW, screenH);
			int rx = desiredScreen.isPresent() ? Math.round(desiredScreen.get()[0]) : cx;
			int ry = desiredScreen.isPresent() ? Math.round(desiredScreen.get()[1]) : cy;
			drawPixelCurve(gfx, sampleSegmentedCirclePixels(rx, ry, OUTER_RETICLE_RADIUS_PX), 0xEEF4FAFF, true);
			// Crisp center aim dot with dark shadow halo
			gfx.fill(rx - 1, ry - 1, rx + 2, ry + 2, SHADOW_STROKE);
			gfx.fill(rx, ry, rx + 1, ry + 1, 0xFFF5FAFF);
		} else if (optics.isBoresightCoupledOptic()) {
			// In 1st-person boresight sight, draw radial reload arc around center cross + white segmented mouse-lead ring.
			drawReloadArcIndicator(gfx, cx, cy, 13.0f, reload, reloadColor, readyPulse, disabled || swapping);
			int[] leadPx = projectGunnerLeadPixels(
				optics.gunnerLeadYawDeg(),
				optics.gunnerLeadPitchDeg(),
				fovDeg,
				screenW,
				screenH
			);
			drawPixelCurve(gfx, sampleSegmentedCirclePixels(leadPx[0], leadPx[1], 8.0f), 0xEEF4FAFF, true);
			gfx.fill(leadPx[0], leadPx[1], leadPx[0] + 1, leadPx[1] + 1, 0xFFF5FAFF);
			return;
		}

		if (weapon == null) {
			return;
		}
		double[] muzzle = interp.toWorldPoint(weapon.parentBone(), weapon.muzzlePos(), 1.8f);
		float[] barrelDir = interp.toWorldDirection(weapon.parentBone(), weapon.muzzleDir());
		double dx = desiredWorld.x - muzzle[0];
		double dy = desiredWorld.y - muzzle[1];
		double dz = desiredWorld.z - muzzle[2];
		double aimDist = Math.clamp(Math.sqrt(dx * dx + dy * dy + dz * dz), 5.0, VehicleInputController.MAX_AIM_DISTANCE_M);

		// Real barrel occlusion raycast from muzzle so obstacles snap the inner gun circle accurately.
		Vec3 muzzleVec = new Vec3(muzzle[0], muzzle[1], muzzle[2]);
		Vec3 barrelDirVec = new Vec3(barrelDir[0], barrelDir[1], barrelDir[2]);
		double clipDist = Math.min(aimDist, 320.0);
		Vec3 clipEnd = muzzleVec.add(barrelDirVec.scale(clipDist));
		BlockHitResult barrelHit = client.level.clip(
			new ClipContext(muzzleVec, clipEnd, ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, client.player)
		);
		boolean occluded = false;
		Vec3 barrelTarget;
		if (barrelHit.getType() != HitResult.Type.MISS) {
			barrelTarget = barrelHit.getLocation();
			occluded = barrelTarget.distanceTo(muzzleVec) < aimDist - 1.5;
		} else {
			barrelTarget = muzzleVec.add(barrelDirVec.scale(aimDist));
		}

		Vector3f camRelBarrel = new Vector3f(
			(float) (barrelTarget.x - camPos.x),
			(float) (barrelTarget.y - camPos.y),
			(float) (barrelTarget.z - camPos.z)
		);
		var barrelScreen = BallisticReticleMath.projectWorldToScreen(camRelBarrel, viewProj, screenW, screenH);
		if (barrelScreen.isEmpty()) {
			return;
		}
		int gx = Math.round(barrelScreen.get()[0]);
		int gy = Math.round(barrelScreen.get()[1]);
		if (gx < -16 || gx > screenW + 16 || gy < -16 || gy > screenH + 16) {
			return;
		}

		// Inner segmented lagging gun circle
		int innerRingColor = occluded ? 0xD8F2BE38 : (reload >= 0.999f && !disabled && !swapping ? 0xC8D8EEF6 : 0x8090A4B0);
		drawPixelCurve(gfx, sampleSegmentedCirclePixels(gx, gy, INNER_RETICLE_RADIUS_PX), innerRingColor, true);

		// Radial circular reload arc around inner gun circle
		drawReloadArcIndicator(gfx, gx, gy, RELOAD_ARC_RADIUS_PX, reload, reloadColor, readyPulse, disabled || swapping);

		// Crisp inner center cross pip
		int pipColor = disabled ? COLOR_ALERT : (occluded ? COLOR_WARN : (reload >= 0.999f && !swapping ? COLOR_READY : reloadColor));
		gfx.horizontalLine(gx - 4, gx - 2, gy, pipColor);
		gfx.horizontalLine(gx + 2, gx + 4, gy, pipColor);
		gfx.verticalLine(gx, gy - 4, gy - 2, pipColor);
		gfx.verticalLine(gx, gy + 2, gy + 4, pipColor);
		gfx.fill(gx, gy, gx + 1, gy + 1, pipColor);
	}

	private static void drawReloadArcIndicator(
		GuiGraphicsExtractor gfx,
		int cx,
		int cy,
		float radius,
		float reload,
		int reloadColor,
		boolean readyPulse,
		boolean fault
	) {
		if (fault) {
			drawPixelCurve(gfx, sampleArcPixels(cx, cy, radius, -90.0f, 270.0f), withAlpha(reloadColor, 0.85f), true);
			return;
		}
		if (reload >= 0.999f) {
			int ringColor = readyPulse ? 0xFF56F274 : withAlpha(COLOR_READY, 0.42f);
			drawPixelCurve(gfx, sampleArcPixels(cx, cy, radius, -90.0f, 270.0f), ringColor, readyPulse);
			return;
		}
		// Subtle dim track + active progress arc sweeping clockwise from 12 o'clock
		drawPixelCurve(gfx, sampleArcPixels(cx, cy, radius, -90.0f, 270.0f), 0x3810161C, false);
		drawPixelCurve(gfx, sampleReloadArcPixels(cx, cy, radius, reload), reloadColor, true);
	}

	private static void renderCompass(
		GuiGraphicsExtractor gfx,
		Font font,
		Camera cam,
		InterpolatedVehiclePose interp,
		HudRect rect
	) {
		if (rect == null) {
			return;
		}
		recordQaHudRect(rect);

		Vector3fc camFwd = cam.forwardVector();
		double lookDeg = headingDegrees(camFwd.x(), camFwd.z());
		Vector3f hullFwd = interp.chassisRot().transform(new Vector3f(0.0f, 0.0f, -1.0f));
		double hullDeg = headingDegrees(hullFwd.x, hullFwd.z);

		int x0 = rect.x();
		int y0 = rect.y();
		int barW = rect.w();
		int ribbonH = 12;
		int cx = x0 + barW / 2;

		// Frameless translucent hairline ribbon (no bulky opaque box)
		gfx.fill(x0, y0, x0 + barW, y0 + ribbonH, 0x34080D12);
		gfx.horizontalLine(x0, x0 + barW - 1, y0 + ribbonH, HAIRLINE_MUTED);

		double pxPerDeg = barW / 120.0;
		int compassLeft = x0 + 2;
		int compassRight = x0 + barW - 2;
		gfx.enableScissor(compassLeft, y0, compassRight, y0 + ribbonH + 1);
		for (int deg = 0; deg < 360; deg += 15) {
			double delta = wrapDegrees(deg - lookDeg);
			if (Math.abs(delta) > 65.0) {
				continue;
			}
			int tx = cx + (int) Math.round(delta * pxPerDeg);
			boolean major = (deg % 45) == 0;
			if (tx >= compassLeft + 1 && tx <= compassRight - 1) {
				gfx.verticalLine(tx, y0, y0 + (major ? 3 : 2), major ? TEXT_BRIGHT : TEXT_MUTED);
			}
			if (major) {
				String label = cardinalLabel(deg);
				int labelW = font.width(label);
				int labelX = tx - labelW / 2;
				if (fitsInsideCompass(labelX, labelW, compassLeft, compassRight)) {
					gfx.text(font, label, labelX, y0 + 3, deg == 0 ? COLOR_WARN : TEXT_BRIGHT);
				}
			}
		}

		// Hull-facing cyan chevron along bottom edge of ribbon
		double hullDelta = wrapDegrees(hullDeg - lookDeg);
		int hx = Math.clamp(cx + (int) Math.round(hullDelta * pxPerDeg), x0 + 4, x0 + barW - 5);
		gfx.fill(hx - 2, y0 + ribbonH - 1, hx + 3, y0 + ribbonH + 1, COLOR_CYAN);
		gfx.fill(hx - 1, y0 + ribbonH - 3, hx + 2, y0 + ribbonH - 1, COLOR_CYAN);
		gfx.disableScissor();

		// Center lubber needle + compact digital heading pill cleanly beneath (y = 18..27)
		gfx.verticalLine(cx, y0, y0 + 3, COLOR_READY);
		String hdg = String.format(Locale.ROOT, "%03d", Math.floorMod((int) Math.round(lookDeg), 360));
		int pillW = font.width(hdg) + 6;
		int pillY = y0 + ribbonH + 2;
		gfx.fill(cx - pillW / 2, pillY, cx + pillW / 2, pillY + 9, PILL_BG);
		gfx.centeredText(font, hdg, cx, pillY + 1, TEXT_BRIGHT);
	}

	private static void renderHologramAndTelemetry(
		GuiGraphicsExtractor gfx,
		Font font,
		VehicleAssets va,
		InterpolatedVehiclePose interp,
		SeatDef seatDef,
		VehicleState curr,
		HudRect holoRect,
		HudRect telRect
	) {
		int flags = curr.flags();
		int crewMask = curr.tick() == 0 && curr.crewAliveMask() == 0 ? 0b1111 : curr.crewAliveMask();

		if (holoRect != null) {
			recordQaHudRect(holoRect);
			ProjectedHologram hologram = VehicleHologramRenderer.project(
				va.spec(),
				va.geo(),
				interp.hullBones(),
				curr.moduleHealth(),
				flags,
				crewMask,
				holoRect.w(),
				holoRect.h()
			);
			VehicleHologramRenderer.render(gfx, hologram, holoRect.x(), holoRect.y());

			// Pulsing FIRE / BLOWOUT alert badge only when active
			boolean fire = (flags & Sector0Flags.FLAG_FIRE_ACTIVE) != 0;
			boolean blowout = (flags & Sector0Flags.FLAG_BLOWOUT_VENTING) != 0;
			if (fire || blowout) {
				float pulse = 0.65f + 0.35f * (float) Math.sin(System.currentTimeMillis() * 0.012);
				String alert = fire ? "FIRE" : "BLOWOUT";
				int baseColor = fire ? COLOR_ALERT : COLOR_WARN;
				int aw = font.width(alert) + 6;
				gfx.fill(holoRect.x(), holoRect.y(), holoRect.x() + aw, holoRect.y() + 10, withAlpha(0xC8240808, pulse));
				gfx.text(font, alert, holoRect.x() + 3, holoRect.y() + 1, withAlpha(baseColor, pulse));
			}
		}

		if (telRect != null) {
			recordQaHudRect(telRect);
			float[] vel = curr.vel();
			int kmh = Math.round((float) Math.hypot(vel[0], vel[2]) * 3.6f);
			String gearStr = formatGear(curr.gear());
			int rpm = Math.round(curr.engineRpm());

			int x = telRect.x();
			int y1 = telRect.y();
			int y2 = telRect.y() + 10;

			// Line 1: 42 KM/H · G4 · 2150 RPM (shadowed, frameless)
			String spd = kmh + " KM/H";
			gfx.text(font, spd, x, y1, TEXT_BRIGHT);
			int cursor = x + font.width(spd);
			String sep = " \u00B7 ";
			gfx.text(font, sep, cursor, y1, TEXT_DIM);
			cursor += font.width(sep);
			gfx.text(font, gearStr, cursor, y1, COLOR_CYAN);
			cursor += font.width(gearStr);
			if (telRect.w() >= 120) {
				gfx.text(font, sep, cursor, y1, TEXT_DIM);
				cursor += font.width(sep);
				gfx.text(font, rpm + " RPM", cursor, y1, TEXT_MUTED);
			}

			// Line 2: Seat tag + crew counter (plus crew-swap timer when active)
			String seatTag = formatCompactSeatLabel(seatDef);
			int aliveCount = Integer.bitCount(crewMask & 0xF);
			int crewColor = aliveCount >= 3 ? TEXT_MUTED : (aliveCount >= 2 ? COLOR_WARN : COLOR_ALERT);
			gfx.text(font, seatTag, x, y2, COLOR_CYAN);
			int c2 = x + font.width(seatTag);
			gfx.text(font, sep, c2, y2, TEXT_DIM);
			c2 += font.width(sep);
			String crewTxt = aliveCount + "/4";
			gfx.text(font, crewTxt, c2, y2, crewColor);
			if (curr.crewSwapTimerS().isPresent()) {
				c2 += font.width(crewTxt) + 4;
				gfx.text(font, String.format(Locale.ROOT, "SWP %.1fs", curr.crewSwapTimerS().get()), c2, y2, COLOR_WARN);
			}
		}
	}

	private static void renderWeaponBar(
		GuiGraphicsExtractor gfx,
		Font font,
		VehicleSpec spec,
		WeaponDef activeWeapon,
		VehicleState curr,
		OpticsState optics,
		HudRect rect
	) {
		if (rect == null) {
			return;
		}
		recordQaHudRect(rect);

		int flags = curr.flags();
		int totalAmmo = curr.bustleAmmoCount() + curr.hullAmmoCount();
		int selectedSlot = Math.clamp(curr.selectedAmmoSlot(), 0, 2);
		float reload = Math.clamp(curr.reloadProgress(), 0.0f, 1.0f);
		boolean breechDmg = (flags & Sector0Flags.FLAG_BREECH_DISABLED) != 0;

		List<String> ammoIds = activeWeapon != null && !activeWeapon.ammoIds().isEmpty()
			? activeWeapon.ammoIds()
			: List.of("m829a4", "m830a1", "m908_he");
		int slotCount = Math.min(3, ammoIds.size());

		int x = rect.x();
		int y = rect.y();
		int h = rect.h();
		int rightEdge = rect.x() + rect.w();

		boolean isRcws = activeWeapon != null && activeWeapon.role() == WeaponRole.RCWS_MG;
		if (isRcws) {
			String top = compactRcwsLabel(activeWeapon);
			int slotW = Math.clamp(font.width(top) + 8, 46, 66);
			if (x + slotW <= rightEdge) {
				gfx.fill(x, y, x + slotW, y + h, PILL_ACTIVE_BG);
				gfx.horizontalLine(x, x + slotW - 1, y, COLOR_CYAN);
				gfx.fill(x, y + h - 2, x + slotW, y + h, COLOR_READY);
				gfx.text(font, top, x + 4, y + 3, TEXT_BRIGHT);
				gfx.text(font, formatWeaponSlotCount(WeaponRole.RCWS_MG, true, false, totalAmmo), x + 4, y + 13, COLOR_READY);
				x += slotW + 2;
			}
		} else {
			// Ammo slot pills: [1] APFSDS, [2] HEAT, [3] HE
			for (int i = 0; i < slotCount; i++) {
				boolean active = i == selectedSlot || slotCount == 1;
				String shortTag = compactAmmoTag(ammoIds.get(i));
				String top = (i + 1) + " " + shortTag;
				int ammoSlotW = Math.clamp(font.width(top) + 6, 30, 52);
				if (x + ammoSlotW > rightEdge) {
					break;
				}
				int pillBg = active ? PILL_ACTIVE_BG : PILL_BG;
				gfx.fill(x, y, x + ammoSlotW, y + h, pillBg);

				if (active) {
					int accent = breechDmg ? COLOR_ALERT : (reload >= 0.999f ? TEXT_BRIGHT : COLOR_WARN);
					gfx.horizontalLine(x, x + ammoSlotW - 1, y, accent);
					int fillW = Math.round(ammoSlotW * (breechDmg ? 1.0f : reload));
					int barCol = reloadArcColor(reload, breechDmg, curr.crewSwapTimerS().isPresent());
					if (fillW > 0) {
						gfx.fill(x, y + h - 2, x + fillW, y + h, barCol);
					}
				} else {
					gfx.horizontalLine(x, x + ammoSlotW - 1, y + h - 1, 0x44485864);
				}

				gfx.text(font, top, x + 3, y + 3, active ? TEXT_BRIGHT : TEXT_MUTED);

				String countTxt = formatWeaponSlotCount(WeaponRole.MAIN_CANNON, active, breechDmg, totalAmmo);
				int countColor;
				if (breechDmg && active) {
					countColor = COLOR_ALERT;
				} else if (active) {
					countColor = totalAmmo == 0 ? COLOR_ALERT : (totalAmmo <= 4 ? COLOR_WARN : TEXT_BRIGHT);
				} else {
					countColor = totalAmmo == 0 ? COLOR_ALERT : TEXT_DIM;
				}
				gfx.text(font, countTxt, x + 3, y + 13, countColor);
				x += ammoSlotW + 2;
			}
		}

		// Hairline divider
		if (x + 4 < rightEdge) {
			gfx.verticalLine(x + 1, y + 3, y + h - 4, HAIRLINE_MUTED);
			x += 4;
		}

		// Smoke & FPE compact badges
		int utilW = 34;
		int smoke = curr.smokeCharges();
		if (x + utilW <= rightEdge) {
			gfx.fill(x, y, x + utilW, y + h, PILL_BG);
			gfx.horizontalLine(x, x + utilW - 1, y + h - 1, smoke > 0 ? 0x668CA4B4 : 0x4438444C);
			gfx.text(font, "G SMK", x + 2, y + 3, smoke > 0 ? TEXT_MUTED : TEXT_DIM);
			gfx.text(font, Integer.toString(smoke), x + 2, y + 13, smoke > 0 ? TEXT_BRIGHT : TEXT_DIM);
			x += utilW + 2;
		}

		int fpe = curr.fpeCharges();
		boolean onFire = (flags & Sector0Flags.FLAG_FIRE_ACTIVE) != 0;
		if (x + utilW <= rightEdge) {
			gfx.fill(x, y, x + utilW, y + h, onFire ? 0x9C441010 : PILL_BG);
			gfx.horizontalLine(x, x + utilW - 1, y + h - 1, onFire ? COLOR_ALERT : (fpe > 0 ? 0x668CA4B4 : COLOR_ALERT));
			gfx.text(font, "6 FPE", x + 2, y + 3, onFire ? COLOR_WARN : (fpe > 0 ? TEXT_MUTED : COLOR_ALERT));
			gfx.text(font, Integer.toString(fpe), x + 2, y + 13, fpe > 0 ? TEXT_BRIGHT : COLOR_ALERT);
			x += utilW + 4;
		}

		// Compact system status micro-badges with visible keybind hints (T STAB / L LGT / FLIR / NVG)
		int remW = rightEdge - x;
		if (remW >= 24) {
			boolean stab = (flags & Sector0Flags.FLAG_STABILIZER) != 0;
			boolean lgt = (flags & Sector0Flags.FLAG_HEADLIGHTS) != 0;
			String stabLabel = "T STAB";
			String lgtLabel = "L LGT";
			gfx.text(font, stabLabel, x, y + 3, stab ? COLOR_READY : TEXT_DIM);
			int lgtX = x + font.width(stabLabel) + 4;
			boolean drewLgtTop = false;
			if (lgtX + font.width(lgtLabel) <= rightEdge) {
				gfx.text(font, lgtLabel, lgtX, y + 3, lgt ? COLOR_WARN : TEXT_DIM);
				drewLgtTop = true;
			}
			String sensorTxt;
			int sensorCol;
			if (optics.isFlirActive()) {
				sensorTxt = "FLIR";
				sensorCol = COLOR_CYAN;
			} else if (optics.isNvgActive()) {
				sensorTxt = "NVG";
				sensorCol = COLOR_READY;
			} else if (optics.isFreeLookActive()) {
				sensorTxt = "LOOK";
				sensorCol = COLOR_WARN;
			} else if (curr.lrfDistanceM().isPresent()) {
				sensorTxt = "LRF";
				sensorCol = COLOR_CYAN;
			} else {
				sensorTxt = "OPT";
				sensorCol = TEXT_DIM;
			}
			gfx.text(font, sensorTxt, x, y + 13, sensorCol);
			if (!drewLgtTop) {
				int lgtBotX = x + font.width(sensorTxt) + 4;
				if (lgtBotX + font.width(lgtLabel) <= rightEdge) {
					gfx.text(font, lgtLabel, lgtBotX, y + 13, lgt ? COLOR_WARN : TEXT_DIM);
				}
			}
		}
	}

	private static void renderXRayHitcam(
		GuiGraphicsExtractor gfx,
		Font font,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		ActiveXRayHit active,
		HudRect rect
	) {
		final VehicleAssets va;
		try {
			va = assets.get(active.hit().targetSpecId());
		} catch (RuntimeException ex) {
			return;
		}
		List<ModuleStatusEntry> targetHealth = worldState
			.vehicle(active.hit().targetVehicleId())
			.map(v -> v.currState().moduleHealth())
			.orElse(List.of());

		int boxW = rect.w();
		int boxH = Math.max(40, rect.h() - 42);
		ProjectedXRay proj = XRayProjection.project(
			active.hit(),
			va.spec(),
			va.geo(),
			targetHealth,
			boxW,
			boxH,
			active.ageSeconds()
		).orElse(null);
		if (proj == null || proj.alpha() <= 0.01f) {
			return;
		}

		recordQaHudRect(rect);

		float alpha = proj.alpha();
		int x0 = rect.x();
		int y0 = rect.y();
		int boxY = y0 + 11;
		int totalH = rect.h();

		// Crisp dark military cutaway card with subtle slate hairline border
		gfx.fill(x0, y0, x0 + boxW, y0 + totalH, withAlpha(0xCC0A0F14, alpha));
		gfx.outline(x0, y0, boxW, totalH, withAlpha(0x885A7282, alpha));
		gfx.horizontalLine(x0 + 1, x0 + boxW - 2, boxY - 1, withAlpha(0x553C505E, alpha));

		String hdr = proj.shellId().toUpperCase(Locale.ROOT);
		gfx.text(font, hdr, x0 + 4, y0 + 2, withAlpha(TEXT_BRIGHT, alpha));

		// Cached 2D filled cutaway silhouette bands (tracks, sloped hull, turret)
		for (CutawaySpan span : proj.cutawaySpans()) {
			gfx.fill(
				x0 + span.x0(),
				boxY + span.y0(),
				x0 + span.x1(),
				boxY + span.y1(),
				withAlpha(span.argb(), alpha)
			);
		}

		// Clean outer contour lines via single-quad GPU rotation (zero 1x1 Bresenham lag)
		int hullEdge = withAlpha(0xCC7B92A0, alpha);
		int turretEdge = withAlpha(0xE0A8C2D2, alpha);
		for (ProjectedSegment seg : proj.hullOutline()) {
			drawThickLineGpu(gfx, x0 + seg.x0(), boxY + seg.y0(), x0 + seg.x1(), boxY + seg.y1(), 1.0f, hullEdge);
		}
		ProjectedSegment barrel = proj.barrelSegment();
		for (ProjectedSegment seg : proj.turretOutline()) {
			if (seg == barrel) {
				continue;
			}
			drawThickLineGpu(gfx, x0 + seg.x0(), boxY + seg.y0(), x0 + seg.x1(), boxY + seg.y1(), 1.0f, turretEdge);
		}
		if (barrel != null) {
			drawThickLineGpu(
				gfx,
				x0 + barrel.x0(), boxY + barrel.y0(),
				x0 + barrel.x1(), boxY + barrel.y1(),
				2.2f, withAlpha(0xE8BFD4E0, alpha)
			);
		}

		// Pass 1: undamaged internal modules in dim steel-slate with crisp 1px dark separator
		int modSep = withAlpha(0xAA0C1218, alpha);
		for (ProjectedModule mod : proj.modules()) {
			boolean revealedHit = mod.damagedByHit() && mod.revealAlpha() > 0.02f;
			if (revealedHit) {
				continue;
			}
			int mx0 = x0 + Math.round(mod.centerX() - mod.halfW());
			int my0 = boxY + Math.round(mod.centerY() - mod.halfH());
			int mx1 = Math.max(mx0 + 3, x0 + Math.round(mod.centerX() + mod.halfW()));
			int my1 = Math.max(my0 + 3, boxY + Math.round(mod.centerY() + mod.halfH()));
			gfx.fill(mx0, my0, mx1, my1, withAlpha(0x64546878, alpha));
			gfx.outline(mx0, my0, mx1 - mx0, my1 - my0, modSep);
		}
		// Pass 2: struck modules rendered ON TOP in vivid War Thunder heat colors + crisp white highlight outline
		for (ProjectedModule mod : proj.modules()) {
			boolean revealedHit = mod.damagedByHit() && mod.revealAlpha() > 0.02f;
			if (!revealedHit) {
				continue;
			}
			int mx0 = x0 + Math.round(mod.centerX() - mod.halfW());
			int my0 = boxY + Math.round(mod.centerY() - mod.halfH());
			int mx1 = Math.max(mx0 + 3, x0 + Math.round(mod.centerX() + mod.halfW()));
			int my1 = Math.max(my0 + 3, boxY + Math.round(mod.centerY() + mod.halfH()));
			gfx.fill(mx0, my0, mx1, my1, withAlpha(mod.colorArgb(), alpha));
			int border = mod.revealAlpha() < 0.85f ? 0xFFFFF4A8 : 0xFFF2F8FC;
			gfx.outline(mx0, my0, mx1 - mx0, my1 - my0, withAlpha(border, alpha));
		}

		// Expanding spall cone rays (capped at 10 clean GPU-rotated rays)
		int spallColor = withAlpha(0xFFFF8A24, alpha);
		for (ProjectedSegment ray : proj.spallRays()) {
			drawThickLineGpu(gfx, x0 + ray.x0(), boxY + ray.y0(), x0 + ray.x1(), boxY + ray.y1(), 1.0f, spallColor);
		}

		// Animated incoming white shell arrow streaking to impact point (0..0.22 s)
		float[] inc = proj.incomingStart();
		float[] ent = proj.entryPoint();
		float incomingProg = Math.clamp(proj.shellProgress() / 0.65f, 0.0f, 1.0f);
		float tipX = inc[0] + (ent[0] - inc[0]) * incomingProg;
		float tipY = inc[1] + (ent[1] - inc[1]) * incomingProg;
		int incColor = withAlpha(0xFFF4FAFF, alpha);
		drawThickLineGpu(gfx, x0 + inc[0], boxY + inc[1], x0 + tipX, boxY + tipY, 1.5f, incColor);
		drawArrowHeadGpu(gfx, x0 + inc[0], boxY + inc[1], x0 + tipX, boxY + tipY, 4.0f, incColor);

		// Animated crisp cyan penetration path
		int pathColor = withAlpha(0xFF3EEBFF, alpha);
		List<float[]> pts = proj.pathPoints();
		for (int i = 1; i < pts.size(); i++) {
			float[] a = pts.get(i - 1);
			float[] b = pts.get(i);
			drawThickLineGpu(gfx, x0 + a[0], boxY + a[1], x0 + b[0], boxY + b[1], 1.8f, pathColor);
		}

		// Golden impact star & entry flash burst
		int ex = x0 + Math.round(ent[0]);
		int ey = boxY + Math.round(ent[1]);
		if (proj.entryFlashAlpha() > 0.02f) {
			float fa = proj.entryFlashAlpha() * alpha;
			int r = Math.max(2, Math.round(5.0f * proj.entryFlashAlpha()));
			gfx.horizontalLine(ex - r, ex + r, ey, withAlpha(0xFFFFF4A8, fa));
			gfx.verticalLine(ex, ey - r, ey + r, withAlpha(0xFFFFF4A8, fa));
			gfx.fill(ex - 2, ey - 2, ex + 3, ey + 3, withAlpha(0xFFFFCA3A, fa));
		}
		if (incomingProg >= 0.95f) {
			gfx.horizontalLine(ex - 2, ex + 2, ey, withAlpha(0xFFFFE044, alpha));
			gfx.verticalLine(ex, ey - 2, ey + 2, withAlpha(0xFFFFE044, alpha));
			gfx.fill(ex - 1, ey - 1, ex + 2, ey + 2, withAlpha(0xFFFFF4A8, alpha));
		}

		int footerY = boxY + boxH + 1;
		gfx.horizontalLine(x0 + 1, x0 + boxW - 2, footerY - 1, withAlpha(0x553C505E, alpha));

		// Named Struck-Module Callout Row (up to 4 most severely damaged modules in exact damage colors)
		int tagCursor = x0 + 4;
		int tagMaxX = x0 + boxW - 4;
		if (!proj.damagedCallouts().isEmpty() && proj.moduleRevealProgress() > 0.05f) {
			for (ModuleCallout c : proj.damagedCallouts()) {
				int tagW = font.width(c.tag());
				if (tagCursor + tagW > tagMaxX) {
					break;
				}
				gfx.fill(tagCursor - 1, footerY, tagCursor + tagW + 1, footerY + 9, withAlpha(0x78060A0E, alpha));
				gfx.text(font, c.tag(), tagCursor, footerY + 1, withAlpha(c.colorArgb(), alpha));
				tagCursor += tagW + 4;
			}
		}

		if (proj.effectiveArmorMm() > 0.0f || proj.penetrationMm() > 0.0f) {
			String armPen = String.format(Locale.ROOT, "EFF %.0fmm / PEN %.0fmm", proj.effectiveArmorMm(), proj.penetrationMm());
			gfx.text(font, armPen, x0 + 4, footerY + 11, withAlpha(TEXT_MUTED, alpha));
		}

		String verdict = proj.verdictLabel();
		int verdictColor = switch (verdict) {
			case "AMMO RACK", "CREW KO", "TARGET DESTROYED" -> COLOR_ALERT;
			case "RICOCHET", "NON-PEN", "BLOWOUT" -> COLOR_WARN;
			default -> proj.impactKind() == ImpactKind.PENETRATION ? COLOR_READY : TEXT_BRIGHT;
		};
		gfx.text(font, verdict, x0 + 4, footerY + 21, withAlpha(verdictColor, alpha));
	}

	private static boolean shouldShowMedical(MedicalState med) {
		if (med.lifeState() == LifeStateKind.DOWNED || med.lifeState() == LifeStateKind.DEAD) {
			return true;
		}
		for (ZoneHealthEntry z : med.zones()) {
			if (z.bleeding() || z.fractured() || z.hp() < z.maxHp() - 0.5f) {
				return true;
			}
		}
		return false;
	}

	private static void renderMedicalHud(
		GuiGraphicsExtractor gfx,
		Font font,
		MedicalState med,
		HudRect rect,
		int screenW,
		int screenH
	) {
		recordQaHudRect(rect);

		boolean downed = med.lifeState() == LifeStateKind.DOWNED;
		boolean dead = med.lifeState() == LifeStateKind.DEAD;
		boolean anyBleeding = false;
		boolean anyFracture = false;

		EnumMap<BodyZone, ZoneHealthEntry> zones = new EnumMap<>(BodyZone.class);
		for (ZoneHealthEntry z : med.zones()) {
			zones.put(z.zone(), z);
			anyBleeding |= z.bleeding();
			anyFracture |= z.fractured();
		}

		int x0 = rect.x();
		int y0 = rect.y();
		gfx.fill(x0, y0, x0 + rect.w(), y0 + rect.h(), 0x6C0A0F14);
		gfx.horizontalLine(x0, x0 + rect.w() - 1, y0, downed || dead ? COLOR_ALERT : HAIRLINE_MUTED);

		drawZoneBox(gfx, zones.get(BodyZone.HEAD), x0 + 18, y0 + 5, 9, 9);
		drawZoneBox(gfx, zones.get(BodyZone.THORAX), x0 + 15, y0 + 16, 15, 14);
		drawZoneBox(gfx, zones.get(BodyZone.STOMACH), x0 + 16, y0 + 32, 13, 11);
		drawZoneBox(gfx, zones.get(BodyZone.RIGHT_ARM), x0 + 7, y0 + 16, 6, 20);
		drawZoneBox(gfx, zones.get(BodyZone.LEFT_ARM), x0 + 32, y0 + 16, 6, 20);
		drawZoneBox(gfx, zones.get(BodyZone.RIGHT_LEG), x0 + 15, y0 + 45, 6, 22);
		drawZoneBox(gfx, zones.get(BodyZone.LEFT_LEG), x0 + 24, y0 + 45, 6, 22);

		int tx = x0 + 44;
		gfx.text(font, "MED", tx, y0 + 5, TEXT_BRIGHT);
		if (anyBleeding) {
			gfx.text(font, "BLD", tx, y0 + 17, COLOR_ALERT);
		}
		if (anyFracture) {
			gfx.text(font, "FRC", tx, y0 + 28, COLOR_WARN);
		}
		int spdPct = Math.round(Math.clamp(med.movementSpeedMult(), 0.0f, 1.5f) * 100.0f);
		gfx.text(font, spdPct + "%", tx, y0 + 41, spdPct < 70 ? COLOR_WARN : TEXT_MUTED);

		if (downed) {
			int bx = screenW / 2 - 78;
			int by = screenH / 2 - 48;
			gfx.fill(bx, by, bx + 156, by + 24, 0xCC2A0808);
			gfx.outline(bx, by, 156, 24, COLOR_ALERT);
			gfx.centeredText(font, "DOWNED - CRAWLING", screenW / 2, by + 3, COLOR_ALERT);
			gfx.centeredText(
				font,
				String.format(Locale.ROOT, "BLEEDOUT %.1fs", Math.max(0.0f, med.bleedoutS())),
				screenW / 2,
				by + 13,
				COLOR_WARN
			);
		} else if (dead) {
			int bx = screenW / 2 - 52;
			int by = screenH / 2 - 40;
			gfx.fill(bx, by, bx + 104, by + 16, 0xCC200606);
			gfx.outline(bx, by, 104, 16, COLOR_ALERT);
			gfx.centeredText(font, "KIA", screenW / 2, by + 4, COLOR_ALERT);
		}
	}

	private static void drawZoneBox(GuiGraphicsExtractor gfx, ZoneHealthEntry entry, int x, int y, int w, int h) {
		float ratio = 1.0f;
		boolean destroyed = false;
		if (entry != null) {
			float max = entry.maxHp() > 1e-3f ? entry.maxHp() : 1.0f;
			ratio = Math.clamp(entry.hp() / max, 0.0f, 1.0f);
			destroyed = entry.hp() <= 0.0f;
		}
		int fillColor = destroyed ? 0xFF281010 : XRayProjection.moduleColorArgb(ratio, false);
		gfx.fill(x, y, x + w, y + h, fillColor);
		int border = entry != null && entry.bleeding()
			? COLOR_ALERT
			: (entry != null && entry.fractured() ? COLOR_WARN : 0xFF1A2024);
		gfx.outline(x, y, w, h, border);
	}

	private static void drawOpticsVignette(
		GuiGraphicsExtractor gfx,
		int cx,
		int cy,
		int radius,
		int screenW,
		int screenH
	) {
		// Deep jet-black true circular scope mask (1px strips, smooth curve, solid black 21:9 ultrawide wings) + 2px bevel ring.
		int maskColor = 0xF6030508;
		int bevelOuter = 0xC41A242D;
		int bevelInner = 0x7A485E6E;

		int topY = Math.clamp(cy - radius, 0, screenH);
		int botY = Math.clamp(cy + radius + 1, 0, screenH);
		if (topY > 0) {
			gfx.fill(0, 0, screenW, topY, maskColor);
		}
		if (botY < screenH) {
			gfx.fill(0, botY, screenW, screenH, maskColor);
		}

		float rOuter = radius;
		float rOuterSq = rOuter * rOuter;
		float rMid = Math.max(1.0f, rOuter - 1.0f);
		float rMidSq = rMid * rMid;
		float rInner = Math.max(0.0f, rOuter - 2.0f);
		float rInnerSq = rInner * rInner;

		for (int y = topY; y < botY; y++) {
			float dy = (y + 0.5f) - cy;
			float dySq = dy * dy;
			float remOuter = rOuterSq - dySq;
			if (remOuter <= 0.0f) {
				gfx.fill(0, y, screenW, y + 1, maskColor);
				continue;
			}
			float spanOuter = (float) Math.sqrt(remOuter);
			int leftOuter = Math.clamp(Math.round(cx - spanOuter), 0, screenW);
			int rightOuter = Math.clamp(Math.round(cx + spanOuter), 0, screenW);
			if (leftOuter > 0) {
				gfx.fill(0, y, leftOuter, y + 1, maskColor);
			}
			if (rightOuter < screenW) {
				gfx.fill(rightOuter, y, screenW, y + 1, maskColor);
			}

			// Crisp 2px optical housing bevel along circular aperture boundary.
			float remInner = rInnerSq - dySq;
			if (remInner <= 0.0f) {
				gfx.fill(leftOuter, y, rightOuter, y + 1, bevelOuter);
				continue;
			}
			float spanMid = (float) Math.sqrt(Math.max(0.0f, rMidSq - dySq));
			float spanInner = (float) Math.sqrt(remInner);
			int leftMid = Math.clamp(Math.round(cx - spanMid), leftOuter, rightOuter);
			int rightMid = Math.clamp(Math.round(cx + spanMid), leftOuter, rightOuter);
			int leftInner = Math.clamp(Math.round(cx - spanInner), leftMid, rightMid);
			int rightInner = Math.clamp(Math.round(cx + spanInner), leftMid, rightMid);

			if (leftMid > leftOuter) {
				gfx.fill(leftOuter, y, leftMid, y + 1, bevelOuter);
			}
			if (rightOuter > rightMid) {
				gfx.fill(rightMid, y, rightOuter, y + 1, bevelOuter);
			}
			if (leftInner > leftMid) {
				gfx.fill(leftMid, y, leftInner, y + 1, bevelInner);
			}
			if (rightMid > rightInner) {
				gfx.fill(rightInner, y, rightMid, y + 1, bevelInner);
			}
		}
	}

	private static void drawPixelCurve(GuiGraphicsExtractor gfx, List<int[]> pixels, int color, boolean shadow) {
		if (shadow) {
			for (int[] pt : pixels) {
				gfx.fill(pt[0] + 1, pt[1] + 1, pt[0] + 2, pt[1] + 2, SHADOW_STROKE);
			}
		}
		for (int[] pt : pixels) {
			gfx.fill(pt[0], pt[1], pt[0] + 1, pt[1] + 1, color);
		}
	}

	private static void drawShadowedHLine(GuiGraphicsExtractor gfx, int x0, int x1, int y, int color) {
		gfx.horizontalLine(x0, x1, y + 1, SHADOW_STROKE);
		gfx.horizontalLine(x0, x1, y, color);
	}

	static boolean fitsInsideCompass(int labelX, int labelW, int compassLeft, int compassRight) {
		return labelX >= compassLeft + 3 && labelX + labelW <= compassRight - 3;
	}

	static String compactRcwsLabel(WeaponDef weapon) {
		if (weapon == null) {
			return "M2HB 12.7";
		}
		String id = weapon.id().toLowerCase(Locale.ROOT);
		if (id.contains("kord")) {
			return "KORD 12.7";
		}
		if (id.contains("m2") || id.contains("crows")) {
			return "M2HB 12.7";
		}
		return weapon.ammoIds().isEmpty() ? "RCWS" : "RCWS " + compactAmmoTag(weapon.ammoIds().getFirst());
	}

	static String formatWeaponSlotCount(WeaponRole role, boolean active, boolean breechDamaged, int totalMainAmmo) {
		if (role == WeaponRole.RCWS_MG) {
			return "READY";
		}
		if (breechDamaged && active) {
			return "DMG";
		}
		if (active) {
			return Integer.toString(Math.max(0, totalMainAmmo));
		}
		return totalMainAmmo <= 0 ? "0" : "---";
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

	private static void drawThickLineGpu(
		GuiGraphicsExtractor gfx,
		float x0, float y0,
		float x1, float y1,
		float thickness,
		int color
	) {
		float dx = x1 - x0;
		float dy = y1 - y0;
		float len = (float) Math.hypot(dx, dy);
		if (len < 0.5f) {
			int ix = Math.round(x0);
			int iy = Math.round(y0);
			gfx.fill(ix, iy, ix + 1, iy + 1, color);
			return;
		}
		int thick = Math.max(1, Math.round(thickness));
		int halfT = thick / 2;
		int iLen = Math.max(1, Math.round(len));
		gfx.pose().pushMatrix();
		gfx.pose().translate(x0, y0);
		gfx.pose().rotate((float) Math.atan2(dy, dx));
		gfx.fill(0, -halfT, iLen, thick - halfT, color);
		gfx.pose().popMatrix();
	}

	private static void drawArrowHeadGpu(
		GuiGraphicsExtractor gfx,
		float fromX, float fromY,
		float tipX, float tipY,
		float wingLen,
		int color
	) {
		float dx = tipX - fromX;
		float dy = tipY - fromY;
		float len = (float) Math.hypot(dx, dy);
		if (len < 3.0f) {
			return;
		}
		float baseAngle = (float) Math.atan2(dy, dx) + (float) Math.PI;
		float spread = 0.52f;
		float w1x = tipX + (float) Math.cos(baseAngle + spread) * wingLen;
		float w1y = tipY + (float) Math.sin(baseAngle + spread) * wingLen;
		float w2x = tipX + (float) Math.cos(baseAngle - spread) * wingLen;
		float w2y = tipY + (float) Math.sin(baseAngle - spread) * wingLen;
		drawThickLineGpu(gfx, tipX, tipY, w1x, w1y, 1.0f, color);
		drawThickLineGpu(gfx, tipX, tipY, w2x, w2y, 1.0f, color);
	}

	private static WeaponDef findWeaponByRole(VehicleSpec spec, WeaponRole role) {
		for (WeaponDef w : spec.weapons()) {
			if (w.role() == role) {
				return w;
			}
		}
		return spec.weapons().isEmpty() ? null : spec.weapons().getFirst();
	}

	private static ShellDef resolveActiveShell(VehicleSpec spec, WeaponDef weapon, int slot) {
		if (weapon == null || weapon.ammoIds().isEmpty()) {
			return null;
		}
		int idx = Math.clamp(slot, 0, weapon.ammoIds().size() - 1);
		return spec.findShell(weapon.ammoIds().get(idx)).orElse(null);
	}

	private static String compactAmmoTag(String shellId) {
		return switch (shellId) {
			case "m829a4" -> "APFSDS";
			case "m830a1" -> "HEAT";
			case "m908_he" -> "HE";
			case "127x99_m33" -> "12.7";
			case "762x51_m80" -> "7.62";
			default -> shellId.length() > 6 ? shellId.substring(0, 6).toUpperCase(Locale.ROOT) : shellId.toUpperCase(Locale.ROOT);
		};
	}

	private static String formatCompactSeatLabel(SeatDef seatDef) {
		if (seatDef == null) {
			return "CREW";
		}
		return switch (seatDef.role()) {
			case DRIVER_MAIN -> "DRIVER";
			case RCWS_MG -> "RCWS";
			case GUNNER_OVERRIDE -> "GUNNER";
			case COMMANDER_SIGHT -> "CMDR";
		};
	}

	private static String formatGear(byte gear) {
		if (gear == 0) {
			return "N";
		}
		return gear < 0 ? "R" + (-gear) : "G" + gear;
	}

	private static String formatZoom(float zoom) {
		int rounded = Math.round(zoom);
		return Math.abs(zoom - rounded) < 0.05f
			? rounded + "x"
			: String.format(Locale.ROOT, "%.1fx", zoom);
	}

	private static double headingDegrees(double dx, double dz) {
		double deg = Math.toDegrees(Math.atan2(dx, -dz));
		return (deg % 360.0 + 360.0) % 360.0;
	}

	private static double wrapDegrees(double delta) {
		double wrapped = (delta + 180.0) % 360.0;
		if (wrapped < 0.0) {
			wrapped += 360.0;
		}
		return wrapped - 180.0;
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

	private static void recordQaHudRect(HudRect rect) {
		if (rect != null && QaBridgeServer.isActive()) {
			QaBridgeServer.telemetry().recordHudRect(rect.name(), rect.x(), rect.y(), rect.w(), rect.h());
		}
	}

	private static int withAlpha(int argb, float alphaScale) {
		int baseA = (argb >>> 24) & 0xFF;
		int a = Math.clamp(Math.round(baseA * Math.clamp(alphaScale, 0.0f, 1.0f)), 0, 255);
		return (a << 24) | (argb & 0x00FFFFFF);
	}

	private static int lerpColor(int c0, int c1, float t) {
		float cl = Math.clamp(t, 0.0f, 1.0f);
		int a = Math.round(((c0 >>> 24) & 0xFF) + (((c1 >>> 24) & 0xFF) - ((c0 >>> 24) & 0xFF)) * cl);
		int r = Math.round(((c0 >>> 16) & 0xFF) + (((c1 >>> 16) & 0xFF) - ((c0 >>> 16) & 0xFF)) * cl);
		int g = Math.round(((c0 >>> 8) & 0xFF) + (((c1 >>> 8) & 0xFF) - ((c0 >>> 8) & 0xFF)) * cl);
		int b = Math.round((c0 & 0xFF) + ((c1 & 0xFF) - (c0 & 0xFF)) * cl);
		return (Math.clamp(a, 0, 255) << 24)
			| (Math.clamp(r, 0, 255) << 16)
			| (Math.clamp(g, 0, 255) << 8)
			| Math.clamp(b, 0, 255);
	}
}

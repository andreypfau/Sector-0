package com.sector0.client.hud;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.hud.HudIconAtlas.ActionIcon;
import com.sector0.client.hud.HudIconAtlas.MiniIcon;
import com.sector0.client.hud.VehicleXRay3DMeshBuilder.DamageVisualTier;
import com.sector0.client.hud.VehicleXRay3DMeshBuilder.InternalBox;
import com.sector0.client.hud.VehicleXRay3DMeshBuilder.ModelBounds;
import com.sector0.client.hud.VehicleXRay3DMeshBuilder.ModuleVisualState;
import com.sector0.client.hud.VehicleXRayPipRenderer.HitcamBallistics;
import com.sector0.client.hud.VehicleXRayPipRenderer.OwnTankHologramState;
import com.sector0.client.hud.VehicleXRayPipRenderer.SceneData;
import com.sector0.client.hud.VehicleXRayPipRenderer.XRayHitcamState;
import com.sector0.client.hud.XRayProjection.DamagedCrewEntry;
import com.sector0.client.hud.XRayProjection.DamagedModuleIcon;
import com.sector0.client.hud.XRayProjection.HitcamDamageSummary;
import com.sector0.client.input.BallisticReticleMath;
import com.sector0.client.input.OpticsState;
import com.sector0.client.input.VehicleInputController;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleRigSolver;
import com.sector0.client.model.VehicleRigSolver.RigPose;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.ModuleDef;
import com.sector0.client.model.VehicleSpec.ModuleKind;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.model.VehicleSpec.ReticleStyle;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.model.VehicleSpec.SeatRole;
import com.sector0.client.model.VehicleSpec.ShellDef;
import com.sector0.client.model.VehicleSpec.ShellKind;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.model.VehicleSpec.WeaponRole;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MedicalState;
import com.sector0.client.protocol.Sector0Messages.ModuleDamageDelta;
import com.sector0.client.protocol.Sector0Messages.ModuleStatusEntry;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.protocol.Sector0Messages.XRayHit;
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
import com.sector0.client.vfx.OpticPostEffectController;
import java.util.ArrayList;
import java.util.EnumMap;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
import net.fabricmc.fabric.api.client.rendering.v1.hud.HudElementRegistry;
import net.fabricmc.fabric.api.client.rendering.v1.hud.VanillaHudElements;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.Font;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.GuiPipeline;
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
			int boxW = screenW < 480 ? 132 : (screenW < 540 ? 148 : 184);
			int boxH = screenH < 260 ? 64 : (screenH < 320 ? 74 : 94);
			int footerH = screenH < 260 ? 30 : 34;
			int totalH = 12 + boxH + footerH;
			int x0 = Math.max(8, screenW - boxW - 6);
			xray = new HudRect("xray", x0, 34, boxW, totalH);
		}

		if (seated) {
			int compW = Math.min(180, Math.max(110, screenW - 260));
			compass = new HudRect("compass", (screenW - compW) / 2, 4, compW, 23);

			if (firstPersonOptics) {
				int maxOptW = xray != null
					? Math.max(84, (xray.x() - cx - 8) * 2)
					: Math.max(84, screenW - 180);
				int optW = Math.clamp(opticsHeaderTextW + 12, 84, Math.min(204, maxOptW));
				opticsHeader = new HudRect("optics_header", cx - optW / 2, 34, optW, 11);
			}

			int telW = screenW < 520 ? 108 : 134;
			int telH = 20;
			telemetry = new HudRect("telemetry", 8, screenH - telH - 4, telW, telH);

			int holoSize = screenH < 280 ? 76 : (screenH < 340 ? 88 : 98);
			hologram = new HudRect("hologram", 8, telemetry.y() - 4 - holoSize, holoSize, holoSize);

			int barH = screenH < 280 ? 28 : 34;
			int telRight = telemetry.x() + telemetry.w();
			int barW = Math.min(340, Math.max(190, screenW - telRight - 14));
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
		double tanHalfV = Math.max(1e-4, Math.tan(Math.toRadians(safeFov * 0.5)));
		double dx = (Math.tan(Math.toRadians(Math.clamp(safeYaw, -80.0f, 80.0f))) / (tanHalfV * aspect)) * (screenW * 0.5);
		double dy = (Math.tan(Math.toRadians(Math.clamp(safePitch, -80.0f, 80.0f))) / tanHalfV) * (screenH * 0.5);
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
		boolean showTopStatusPill = false;
		if (activeVehicleSeated && va != null) {
			VehicleSpec spec = va.spec();
			seatDef = spec.findSeat(seat.seatId()).orElse(null);
			boolean isRcws = seatDef != null && seatDef.role() == SeatRole.RCWS_MG;
			activeWeapon = isRcws ? findWeaponByRole(spec, WeaponRole.RCWS_MG) : findPrimaryWeapon(spec);
			activeOptic = seatDef != null && seatDef.opticId() != null
				? spec.findOptic(seatDef.opticId()).orElse(null)
				: null;
			int chamberedOrSel = vehicle.currState().loadedAmmoSlot() >= 0
				? vehicle.currState().loadedAmmoSlot()
				: vehicle.currState().selectedAmmoSlot();
			activeShell = resolveActiveShell(spec, activeWeapon, chamberedOrSel);
			boolean hkActive = optics.isHunterKillerActive()
				|| (vehicle.currState().flags() & Sector0Flags.FLAG_HUNTER_KILLER) != 0;
			showTopStatusPill = optics.firstPersonOptics() || hkActive;
			if (showTopStatusPill) {
				opticsHeaderStr = buildOpticsHeaderText(optics, activeOptic, vehicle.currState());
			}
		}

		HudLayout layout = computeLayout(
			screenW,
			screenH,
			activeVehicleSeated,
			activeVehicleSeated && showTopStatusPill,
			opticsHeaderStr.isEmpty() ? 0 : font.width(opticsHeaderStr),
			xrayVisible,
			medicalVisible,
			enterPromptText != null,
			enterPromptText != null ? font.width(enterPromptText) : 0
		);

		if (activeVehicleSeated && va != null) {
			renderVehicleOverlay(
				gfx, client, font, worldState, assets, va, optics, seatDef, activeOptic, activeWeapon, activeShell,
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
		VehicleAssetRegistry assets,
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
		long frameNs = Sector0WorldRenderer.frameTimeNs();
		InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePoseNs(vehicle, va, frameNs);
		Camera cam = client.gameRenderer.mainCamera();
		if (cam == null || !cam.isInitialized()) {
			return;
		}
		Matrix4f viewProj = cam.getViewRotationProjectionMatrix(new Matrix4f());
		float fovDeg = Math.clamp(cam.getFov(), 1.0f, 170.0f);

		if (optics.isFlirActive()) {
			renderFlirInsideSmokeVeil(gfx, worldState, cam, screenW, screenH);
		}

		// War Thunder dynamic penetration preview along the live gun boresight against alive enemy tanks.
		ArmorPenetrationPreview.PreviewResult penPreview = ArmorPenetrationPreview.PreviewResult.MISS;
		if (activeWeapon != null && activeShell != null && !vehicle.isTurretDetached()) {
			double[] muzzle = interp.toWorldPoint(activeWeapon.parentBone(), activeWeapon.muzzlePos(), 1.8f);
			float[] barrelDir = interp.toWorldDirection(activeWeapon.parentBone(), activeWeapon.muzzleDir());
			Vec3 muzzleVec = new Vec3(muzzle[0], muzzle[1], muzzle[2]);
			Vec3 dirVec = new Vec3(barrelDir[0], barrelDir[1], barrelDir[2]);
			double maxTrace = 320.0;
			BlockHitResult terrainHit = client.level.clip(
				new ClipContext(muzzleVec, muzzleVec.add(dirVec.scale(maxTrace)), ClipContext.Block.COLLIDER, ClipContext.Fluid.NONE, client.player)
			);
			double penMaxDist = terrainHit.getType() != HitResult.Type.MISS
				? muzzleVec.distanceTo(terrainHit.getLocation()) + 0.25
				: maxTrace;
			List<ArmorPenetrationPreview.TargetSnapshot> targets = collectAlivePenTargets(
				worldState, assets, vehicle.vehicleId(), frameNs
			);
			if (!targets.isEmpty()) {
				penPreview = ArmorPenetrationPreview.evaluateAimRay(
					muzzle[0], muzzle[1], muzzle[2],
					barrelDir[0], barrelDir[1], barrelDir[2],
					penMaxDist, activeShell, targets
				);
			}
		}

		if (optics.firstPersonOptics()) {
			renderOpticsOverlay(
				gfx, font, optics, activeOptic, activeShell, vehicle, curr, opticsHeaderStr,
				layout.opticsHeader(), penPreview, fovDeg, screenW, screenH
			);
		} else if ((optics.isHunterKillerActive() || (curr.flags() & Sector0Flags.FLAG_HUNTER_KILLER) != 0)
			&& layout.opticsHeader() != null && !opticsHeaderStr.isEmpty()) {
			HudRect hdr = layout.opticsHeader();
			recordQaHudRect(hdr);
			gfx.fill(hdr.x(), hdr.y(), hdr.x() + hdr.w(), hdr.y() + hdr.h(), PILL_BG);
			gfx.horizontalLine(hdr.x(), hdr.x() + hdr.w() - 1, hdr.y() + hdr.h() - 1, COLOR_CYAN);
			gfx.centeredText(font, opticsHeaderStr, hdr.x() + hdr.w() / 2, hdr.y() + 2, COLOR_CYAN);
			// Independent commander CITV diamond crosshair at screen center in 3rd-person Hunter-Killer mode.
			int cx = screenW / 2;
			int cy = screenH / 2;
			gfx.horizontalLine(cx - 10, cx - 4, cy, COLOR_CYAN);
			gfx.horizontalLine(cx + 4, cx + 10, cy, COLOR_CYAN);
			gfx.verticalLine(cx, cy - 10, cy - 4, COLOR_CYAN);
			gfx.verticalLine(cx, cy + 4, cy + 10, COLOR_CYAN);
		}
		if (vehicle.concussionAlpha() > 0.02f) {
			renderConcussionFlash(gfx, vehicle.concussionAlpha(), screenW, screenH);
		}

		renderDualReticle(gfx, client, cam, viewProj, interp, activeWeapon, curr, optics, layout.reticle(), penPreview, fovDeg, screenW, screenH);
		renderCompass(gfx, font, cam, interp, layout.compass());
		renderHologramAndTelemetry(gfx, font, cam, va, interp, seatDef, curr, layout.hologram(), layout.telemetry());
		renderWeaponBar(gfx, font, spec, activeWeapon, curr, optics, layout.weaponBar());
	}

	private static List<ArmorPenetrationPreview.TargetSnapshot> collectAlivePenTargets(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		int selfVehicleId,
		long frameNs
	) {
		List<ArmorPenetrationPreview.TargetSnapshot> targets = null;
		for (VehicleClientEntity other : worldState.vehicles()) {
			if (other.vehicleId() == selfVehicleId || other.isKnockedOut()) {
				continue;
			}
			try {
				VehicleAssets ova = assets.get(other.specId());
				InterpolatedVehiclePose oPose = Sector0WorldRenderer.interpolatePoseNs(other, ova, frameNs);
				if (targets == null) {
					targets = new ArrayList<>(4);
				}
				targets.add(new ArmorPenetrationPreview.TargetSnapshot(
					ova.spec(), ova.geo(),
					oPose.x(), oPose.y(), oPose.z(),
					oPose.chassisRot(),
					oPose.hullBones(),
					other.currState().eraDepletedMask()
				));
			} catch (RuntimeException ignored) {
			}
		}
		return targets == null ? List.of() : targets;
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

	static int resolveWeaponSlotCount(List<String> ammoIds) {
		if (ammoIds == null || ammoIds.isEmpty()) {
			return 3;
		}
		return Math.clamp(ammoIds.size(), 1, 4);
	}

	static int formatPerSlotCount(int[] perSlotAmmo, int slotIndex, int fallbackTotal) {
		if (perSlotAmmo != null && slotIndex >= 0 && slotIndex < perSlotAmmo.length) {
			return Math.max(0, perSlotAmmo[slotIndex]);
		}
		return Math.max(0, fallbackTotal);
	}

	static boolean isNextQueuedSlot(int loadedSlot, int selectedSlot, int slotIndex) {
		return loadedSlot != selectedSlot && slotIndex == selectedSlot;
	}

	static String formatMgCounter(int magAmmo, int reserveAmmo, float reloadProgress) {
		if (Float.isFinite(reloadProgress) && reloadProgress > 0.001f && reloadProgress < 0.999f) {
			return "RLD " + Math.clamp(Math.round(reloadProgress * 100.0f), 1, 99) + "%";
		}
		return Math.max(0, magAmmo) + "/" + Math.max(0, reserveAmmo);
	}

	static ReticleStyle resolveReticleStyle(OpticDef optic) {
		return (optic != null && optic.reticleStyle() != null) ? optic.reticleStyle() : ReticleStyle.NATO_ABRAMS;
	}

	static String buildOpticsHeaderText(OpticsState optics, OpticDef optic, VehicleState curr) {
		boolean hk = optics.isHunterKillerActive() || (curr.flags() & Sector0Flags.FLAG_HUNTER_KILLER) != 0;
		boolean opticsDamaged = (curr.flags() & Sector0Flags.FLAG_OPTICS_DAMAGED) != 0;
		if (hk && !optics.firstPersonOptics()) {
			return "CMDR HUNTER-KILLER [LMB: SLEW GUN]";
		}
		String sensor;
		if (optics.isFlirActive()) {
			sensor = OpticPostEffectController.flirProfile(optic).label();
		} else if (optics.isNvgActive()) {
			sensor = "NVG";
		} else {
			sensor = "DAY";
		}
		String opticPrefix = "";
		if (hk) {
			opticPrefix = "CMDR HK ";
		} else if (optic != null) {
			OpticsState.FirstPersonOpticRole role = OpticsState.classifyOpticRole(optic.id());
			if (role == OpticsState.FirstPersonOpticRole.COMMANDER) {
				opticPrefix = "CMDR ";
			} else if (role == OpticsState.FirstPersonOpticRole.RCWS) {
				opticPrefix = "RCWS ";
			}
		}
		String zoomLabel = formatZoom(optics.currentZoom(optic));
		String lrfHeader;
		if (opticsDamaged) {
			lrfHeader = "OPTICS DMG - NO LRF";
		} else if (curr.lrfZeroM().isPresent()) {
			lrfHeader = String.format(Locale.ROOT, "LRF %.0fm [FCS]", curr.lrfZeroM().get());
		} else if (curr.lrfDistanceM().isPresent()) {
			lrfHeader = String.format(Locale.ROOT, "LRF %.0fm", curr.lrfDistanceM().get());
		} else {
			lrfHeader = "LRF ----";
		}
		String suffix = hk ? " | LMB: SLEW" : "";
		return opticPrefix + sensor + " " + zoomLabel + " | " + lrfHeader + suffix;
	}

	private static void renderOpticsOverlay(
		GuiGraphicsExtractor gfx,
		Font font,
		OpticsState optics,
		OpticDef optic,
		ShellDef shell,
		VehicleClientEntity vehicle,
		VehicleState curr,
		String headerText,
		HudRect headerRect,
		ArmorPenetrationPreview.PreviewResult penPreview,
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
			float irBoost = OpticPostEffectController.ownNvgSpotlightBoostAlpha(
				true, (curr.flags() & Sector0Flags.FLAG_IR_SPOTLIGHT) != 0
			);
			if (irBoost > 0.01f) {
				gfx.fill(0, 0, screenW, screenH, withAlpha(0xFF42FF70, irBoost));
			}
		}
		if (flir) {
			var flirProf = OpticPostEffectController.flirProfile(optic);
			if (flirProf.scanlineStepPx() > 0 && flirProf.scanlineAlpha() > 0) {
				int lineCol = (flirProf.scanlineAlpha() << 24) | 0x060A0E;
				for (int y = 0; y < screenH; y += flirProf.scanlineStepPx()) {
					gfx.fill(0, y, screenW, y + 1, lineCol);
				}
			}
			if (flirProf.grainAlpha() > 0.05f) {
				int bandH = Math.max(2, 5 - flirProf.gen());
				long phase = (System.currentTimeMillis() / 45L);
				int grainCol = withAlpha(0xFFD8E4EC, flirProf.grainAlpha() * 0.45f);
				for (int i = 0; i < 18; i++) {
					int h = (int) ((phase * 1103515245L + i * 2654435761L) >>> 16);
					int gy = Math.floorMod(h, Math.max(1, screenH - bandH));
					int gx = Math.floorMod(h * 31, Math.max(1, screenW - 24));
					gfx.fill(gx, gy, gx + 18 + (i & 7) * 4, gy + bandH, grainCol);
				}
			}
		}

		// Optics-damaged FLIR intermittent static glitch flicker.
		boolean opticsDamaged = (curr.flags() & Sector0Flags.FLAG_OPTICS_DAMAGED) != 0;
		if (flir && opticsDamaged && ((System.currentTimeMillis() / 90L) % 7L == 0L)) {
			int bandY = Math.floorMod((int) (System.currentTimeMillis() * 17L), Math.max(1, screenH - 18));
			gfx.fill(0, bandY, screenW, bandY + 6, 0x55DCE8F0);
			gfx.fill(0, Math.min(screenH - 2, bandY + 12), screenW, Math.min(screenH, bandY + 14), 0x44060A0E);
		}

		// 1st-person firing smoke veil inside the scope aperture (0.75 s fading gun-smoke haze after cannon shot).
		float smokeVeil = vehicle.opticSmokeVeilSec();
		if (smokeVeil > 0.01f) {
			float veilAlpha = Math.clamp(smokeVeil / 0.75f, 0.0f, 1.0f) * 0.42f;
			int veilRgb = flir ? 0xFFE8EEF2 : (nvg ? 0xFF70D884 : 0xFFC8C2B4);
			gfx.fill(0, 0, screenW, screenH, withAlpha(veilRgb, veilAlpha));
		}

		int cx = screenW / 2;
		int cy = screenH / 2;
		// True aspect-independent circular scope aperture mask (jet-black wings on 21:9 ultrawide).
		int apertureR = computeOpticsCircleRadius(screenW, screenH);
		drawOpticsVignette(gfx, cx, cy, apertureR, screenW, screenH);

		ReticleStyle style = resolveReticleStyle(optic);
		int reticleColor = resolveReticleColor(style, nvg, flir);
		int frameColor = nvg ? 0xBB44D868 : (flir ? 0xCCD8EAF5 : 0xB898B0A0);
		int bracketHalf = Math.max(24, Math.round(apertureR * 0.58f));
		if (style == ReticleStyle.NATO_ABRAMS || style == ReticleStyle.RU_SOSNA) {
			drawCornerBrackets(gfx, cx - bracketHalf, cy - bracketHalf, bracketHalf * 2, bracketHalf * 2, 10, frameColor);
		}

		int ladderBottom = Math.max(cy + 8, Math.min(screenH - 42, cy + 94));
		drawNationReticleGeometry(gfx, font, style, cx, cy, ladderBottom, reticleColor, shell, fovDeg, screenH);

		// War Thunder penetration indicator center cross inside 1st-person boresight gunner optics (not CITV / disabled gun).
		boolean gunDisabled = vehicle.isTurretDetached()
			|| (curr.flags() & (Sector0Flags.FLAG_BREECH_DISABLED | Sector0Flags.FLAG_BARREL_RUPTURED | Sector0Flags.FLAG_TURRET_RING_DISABLED)) != 0;
		if (!gunDisabled && optics.isBoresightCoupledOptic()
			&& penPreview != null && penPreview.verdict() != ArmorPenetrationPreview.PenVerdict.NONE) {
			int penCol = ArmorPenetrationPreview.colorForVerdict(penPreview.verdict(), reticleColor);
			drawPenetrationCrossPip(gfx, cx, cy, penCol);
		}

		// LRF auto-drop / FCS zeroing indicator
		if (!opticsDamaged && curr.lrfDistanceM().isPresent()) {
			float lrfDist = curr.lrfDistanceM().get();
			boolean fcsZeroed = curr.lrfZeroM().isPresent();
			float muzzleVel = shell != null ? shell.muzzleVelocityMps() : 1680.0f;
			float dragCoeff = shell != null ? shell.dragCoeff() : 0.00018f;
			int lrfDropPx = fcsZeroed ? 0 : Math.round(BallisticReticleMath.dropPixels(lrfDist, muzzleVel, dragCoeff, fovDeg, screenH));
			int ly = Math.clamp(cy + lrfDropPx, cy, ladderBottom);
			int lrfColor = fcsZeroed ? (nvg ? 0xFFB8FF80 : COLOR_CYAN) : (nvg ? 0xFFB8FF80 : COLOR_WARN);
			gfx.horizontalLine(cx - 12, cx - 3, ly, lrfColor);
			gfx.horizontalLine(cx + 3, cx + 12, ly, lrfColor);
			gfx.fill(cx - 1, ly - 1, cx + 2, ly + 2, lrfColor);
			String lrfTag = fcsZeroed
				? String.format(Locale.ROOT, "%.0fm FCS", lrfDist)
				: String.format(Locale.ROOT, "%.0fm", lrfDist);
			gfx.text(font, lrfTag, cx + 15, ly - 4, lrfColor);
		}

		if (headerRect != null && !headerText.isEmpty()) {
			recordQaHudRect(headerRect);
			gfx.fill(headerRect.x(), headerRect.y(), headerRect.x() + headerRect.w(), headerRect.y() + headerRect.h(), PILL_BG);
			gfx.horizontalLine(headerRect.x(), headerRect.x() + headerRect.w() - 1, headerRect.y() + headerRect.h() - 1, opticsDamaged ? COLOR_ALERT : frameColor);
			gfx.centeredText(font, headerText, headerRect.x() + headerRect.w() / 2, headerRect.y() + 2, opticsDamaged ? COLOR_ALERT : TEXT_BRIGHT);
		}
	}

	private static int resolveReticleColor(ReticleStyle style, boolean nvg, boolean flir) {
		if (nvg) {
			return 0xDD4BFF7A;
		}
		if (flir) {
			return 0xDDECF6FC;
		}
		return switch (style) {
			case NATO_ABRAMS -> 0xDD28E05A;
			case NATO_LEOPARD, NATO_ARTILLERY -> 0xDDE4EEF4;
			case RU_SOSNA, RU_ARTILLERY -> 0xDDFF5A38;
			case RU_TSHSM, MLRS_QUADRANT -> 0xDDE8A030;
		};
	}

	private static void drawNationReticleGeometry(
		GuiGraphicsExtractor gfx,
		Font font,
		ReticleStyle style,
		int cx, int cy,
		int ladderBottom,
		int reticleColor,
		ShellDef shell,
		float fovDeg,
		int screenH
	) {
		float muzzleVel = shell != null ? shell.muzzleVelocityMps() : 1680.0f;
		float dragCoeff = shell != null ? shell.dragCoeff() : 0.00018f;

		switch (style) {
			case NATO_ABRAMS, MLRS_QUADRANT -> {
				// US M1A2 GPS: crisp horizontal stadia + mil ticks + clean center gap + dual-side range ladder.
				drawShadowedHLine(gfx, cx - 78, cx - 8, cy, reticleColor);
				drawShadowedHLine(gfx, cx + 8, cx + 78, cy, reticleColor);
				for (int offset : new int[] {-60, -40, -20, 20, 40, 60}) {
					gfx.verticalLine(cx + offset, cy - 3, cy + 3, reticleColor);
				}
				gfx.verticalLine(cx, cy - 12, cy - 5, reticleColor);
				gfx.verticalLine(cx, cy + 5, ladderBottom, reticleColor);
			}
			case NATO_LEOPARD, NATO_ARTILLERY -> {
				// German EMES-15: bold outer stadia bars + sharp central triangle chevron ^ + left range ticks.
				drawShadowedHLine(gfx, cx - 88, cx - 24, cy, reticleColor);
				drawShadowedHLine(gfx, cx - 88, cx - 24, cy + 1, reticleColor);
				drawShadowedHLine(gfx, cx + 24, cx + 88, cy, reticleColor);
				drawShadowedHLine(gfx, cx + 24, cx + 88, cy + 1, reticleColor);
				drawShadowedHLine(gfx, cx - 22, cx - 6, cy, reticleColor);
				drawShadowedHLine(gfx, cx + 6, cx + 22, cy, reticleColor);
				drawChevron(gfx, cx, cy, 4, reticleColor);
				gfx.verticalLine(cx, cy + 7, ladderBottom, reticleColor);
			}
			case RU_SOSNA, RU_ARTILLERY -> {
				// Russian Sosna-U: digital bracketed chevron ^ + wide horizontal lead chevrons + stadiametric curve.
				drawShadowedHLine(gfx, cx - 82, cx - 10, cy, reticleColor);
				drawShadowedHLine(gfx, cx + 10, cx + 82, cy, reticleColor);
				for (int offset : new int[] {-64, -44, -24, 24, 44, 64}) {
					drawChevron(gfx, cx + offset, cy + 2, 2, reticleColor);
				}
				drawChevron(gfx, cx, cy, 5, reticleColor);
				gfx.verticalLine(cx, cy + 8, ladderBottom, reticleColor);
				// Bottom-right stadiametric 2.7 m tank-height rangefinder curve.
				int sx = cx + 28;
				int sy = Math.min(screenH - 46, cy + 52);
				gfx.horizontalLine(sx, sx + 40, sy, reticleColor);
				for (int i = 0; i <= 40; i += 4) {
					int ch = Math.max(2, Math.round(14.0f / (1.0f + i * 0.09f)));
					gfx.fill(sx + i, sy - ch, sx + i + 2, sy - ch + 1, reticleColor);
				}
			}
			case RU_TSHSM -> {
				// Classic Soviet TShSM analog sight: heavy outer T-posts + chevron-tree drop axis.
				drawShadowedHLine(gfx, cx - 90, cx - 28, cy, reticleColor);
				drawShadowedHLine(gfx, cx - 90, cx - 28, cy - 1, reticleColor);
				drawShadowedHLine(gfx, cx + 28, cx + 90, cy, reticleColor);
				drawShadowedHLine(gfx, cx + 28, cx + 90, cy - 1, reticleColor);
				drawShadowedHLine(gfx, cx - 26, cx - 5, cy, reticleColor);
				drawShadowedHLine(gfx, cx + 5, cx + 26, cy, reticleColor);
				drawChevron(gfx, cx, cy, 5, reticleColor);
				gfx.verticalLine(cx, cy + 7, ladderBottom, reticleColor);
			}
		}

		int lastLabelY = cy + 2;
		for (int i = 0; i < RANGE_LADDER_METERS.length; i++) {
			int rangeM = RANGE_LADDER_METERS[i];
			int dropPx = Math.round(BallisticReticleMath.dropPixels(rangeM, muzzleVel, dragCoeff, fovDeg, screenH));
			int ty = cy + dropPx;
			if (dropPx < 6 || ty > ladderBottom - 2) {
				continue;
			}
			if (style == ReticleStyle.RU_TSHSM) {
				drawChevron(gfx, cx, ty, 3, reticleColor);
			} else {
				gfx.horizontalLine(cx - 5, cx + 5, ty, reticleColor);
			}
			if (ty - lastLabelY >= 9) {
				String tag = Integer.toString(rangeM / 100);
				int lx = (style == ReticleStyle.NATO_LEOPARD)
					? cx - 8 - font.width(tag)
					: ((i & 1) == 0 ? cx + 8 : cx - 8 - font.width(tag));
				gfx.text(font, tag, lx, ty - 4, reticleColor);
				lastLabelY = ty;
			}
		}
	}

	private static void drawChevron(GuiGraphicsExtractor gfx, int cx, int tipY, int size, int color) {
		gfx.fill(cx, tipY, cx + 1, tipY + 1, color);
		for (int d = 1; d <= size; d++) {
			gfx.fill(cx - d, tipY + d, cx - d + 1, tipY + d + 1, color);
			gfx.fill(cx + d, tipY + d, cx + d + 1, tipY + d + 1, color);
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
		ArmorPenetrationPreview.PreviewResult penPreview,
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
		boolean mainWeapon = weapon != null && weapon.role().isPrimary();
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

		// Inner segmented lagging gun circle (tinted subtly toward penetration verdict when aimed at an alive enemy tank)
		boolean hasPenVerdict = !disabled && !occluded && penPreview != null
			&& penPreview.verdict() != ArmorPenetrationPreview.PenVerdict.NONE;
		int penColor = hasPenVerdict
			? ArmorPenetrationPreview.colorForVerdict(penPreview.verdict(), COLOR_READY)
			: COLOR_READY;
		int innerRingColor = hasPenVerdict
			? withAlpha(penColor, 0.90f)
			: (occluded ? 0xD8F2BE38 : (reload >= 0.999f && !disabled && !swapping ? 0xC8D8EEF6 : 0x8090A4B0));
		drawPixelCurve(gfx, sampleSegmentedCirclePixels(gx, gy, INNER_RETICLE_RADIUS_PX), innerRingColor, true);

		// Radial circular reload arc around inner gun circle
		drawReloadArcIndicator(gfx, gx, gy, RELOAD_ARC_RADIUS_PX, reload, reloadColor, readyPulse, disabled || swapping);

		// Crisp inner center cross pip colored by War Thunder penetration verdict (Green / Yellow / Red)
		if (hasPenVerdict) {
			drawPenetrationCrossPip(gfx, gx, gy, penColor);
		} else {
			int pipColor = disabled ? COLOR_ALERT : (occluded ? COLOR_WARN : (reload >= 0.999f && !swapping ? COLOR_READY : reloadColor));
			gfx.horizontalLine(gx - 4, gx - 2, gy, pipColor);
			gfx.horizontalLine(gx + 2, gx + 4, gy, pipColor);
			gfx.verticalLine(gx, gy - 4, gy - 2, pipColor);
			gfx.verticalLine(gx, gy + 2, gy + 4, pipColor);
			gfx.fill(gx, gy, gx + 1, gy + 1, pipColor);
		}
	}

	private static void drawPenetrationCrossPip(GuiGraphicsExtractor gfx, int cx, int cy, int color) {
		gfx.horizontalLine(cx - 5, cx - 1, cy - 1, SHADOW_STROKE);
		gfx.horizontalLine(cx - 5, cx - 1, cy + 1, SHADOW_STROKE);
		gfx.horizontalLine(cx + 1, cx + 5, cy - 1, SHADOW_STROKE);
		gfx.horizontalLine(cx + 1, cx + 5, cy + 1, SHADOW_STROKE);
		gfx.verticalLine(cx - 1, cy - 5, cy - 1, SHADOW_STROKE);
		gfx.verticalLine(cx + 1, cy - 5, cy - 1, SHADOW_STROKE);
		gfx.verticalLine(cx - 1, cy + 1, cy + 5, SHADOW_STROKE);
		gfx.verticalLine(cx + 1, cy + 1, cy + 5, SHADOW_STROKE);
		gfx.horizontalLine(cx - 5, cx - 2, cy, color);
		gfx.horizontalLine(cx + 2, cx + 5, cy, color);
		gfx.verticalLine(cx, cy - 5, cy - 2, color);
		gfx.verticalLine(cx, cy + 2, cy + 5, color);
		gfx.fill(cx, cy, cx + 1, cy + 1, color);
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
		Camera cam,
		VehicleAssets va,
		InterpolatedVehiclePose interp,
		SeatDef seatDef,
		VehicleState curr,
		HudRect holoRect,
		HudRect telRect
	) {
		HudIconAtlas.ensureUploaded();
		int flags = curr.flags();
		int crewMask = curr.tick() == 0 && curr.crewAliveMask() == 0 ? 0b1111 : curr.crewAliveMask();
		int aliveCount = Integer.bitCount(crewMask & 0xF);

		if (holoRect != null) {
			recordQaHudRect(holoRect);

			int hx = holoRect.x();
			int hy = holoRect.y();
			int hw = holoRect.w();
			int hh = holoRect.h();

			// Frameless ultra-soft War Thunder radial shadow vignette (3 feather bands, zero hard edge)
			int r = Math.min(hw, hh) / 2;
			int cx = hx + hw / 2;
			int cy = hy + hh / 2;
			drawSoftCircleBackdrop(gfx, cx, cy, r - 1, 0x18060A0E);
			drawSoftCircleBackdrop(gfx, cx, cy, Math.round(r * 0.80f), 0x1C080D12);
			drawSoftCircleBackdrop(gfx, cx, cy, Math.round(r * 0.56f), 0x180A1016);

			// Rotate hull relative to camera look direction so hull angling ("diamond/ромб") & turret match WT!
			Vector3fc camFwd = cam.forwardVector();
			double camAzRad = Math.atan2(camFwd.x(), -camFwd.z());
			Vector3f hullFwd = interp.chassisRot().transform(new Vector3f(0.0f, 0.0f, -1.0f));
			double hullAzRad = Math.atan2(hullFwd.x, -hullFwd.z);
			float viewYawRad = (float) -(hullAzRad - camAzRad);
			float viewPitchRad = 0.76f; // ~43.5 deg high 3/4 isometric War Thunder view

			VehicleSpec spec = va.spec();
			Map<String, ModuleVisualState> visualStates = buildLiveModuleVisualStates(spec, curr.moduleHealth(), flags, crewMask);
			DamageVisualTier leftTrackTier = resolveLiveTrackTier("left_track", curr.moduleHealth());
			DamageVisualTier rightTrackTier = resolveLiveTrackTier("right_track", curr.moduleHealth());

			List<InternalBox> internalBoxes = VehicleXRay3DMeshBuilder.buildInternalModules(
				spec, interp.hullBones(), visualStates,
				curr.bustleAmmoCount(), curr.hullAmmoCount(), false
			);
			ModelBounds bounds = VehicleXRay3DMeshBuilder.computeModelBounds(va.geo(), spec, interp.hullBones());
			float pipScale = (Math.min(hw, hh) * 0.50f) / Math.max(2.6f, bounds.radiusM());

			SceneData scene = new SceneData(
				va,
				interp.hullBones(),
				interp.leftOffsets(),
				interp.rightOffsets(),
				interp.leftTrackDist(),
				interp.rightTrackDist(),
				bounds,
				internalBoxes,
				leftTrackTier,
				rightTrackTier,
				viewYawRad,
				viewPitchRad,
				1.0f,
				false,
				null
			);
			gfx.guiRenderState.addPicturesInPictureState(
				new OwnTankHologramState(scene, hx, hy, hx + hw, hy + hh, pipScale, null)
			);

			// War Thunder bottom-left crew helmet icon + live crew count inside hologram corner
			int crewIconColor = aliveCount >= 3 ? 0xFFEAF2F8 : (aliveCount >= 2 ? COLOR_WARN : COLOR_ALERT);
			drawActionIcon(gfx, ActionIcon.CREW_HELMET, hx + 2, hy + hh - 13, 12, crewIconColor);
			gfx.text(font, Integer.toString(aliveCount), hx + 15, hy + hh - 11, crewIconColor);

			// Pulsing FIRE / BLOWOUT / REPAIRING badge inside hologram corner (zero extra HudRect).
			boolean fire = (flags & Sector0Flags.FLAG_FIRE_ACTIVE) != 0;
			boolean blowout = (flags & Sector0Flags.FLAG_BLOWOUT_VENTING) != 0;
			boolean repairing = (flags & Sector0Flags.FLAG_REPAIRING) != 0;
			if (fire || blowout) {
				float pulse = 0.65f + 0.35f * (float) Math.sin(System.currentTimeMillis() * 0.012);
				String alert = fire ? "FIRE" : "BLOWOUT";
				int baseColor = fire ? COLOR_ALERT : COLOR_WARN;
				int aw = font.width(alert) + 6;
				gfx.fill(hx, hy, hx + aw, hy + 10, withAlpha(0xCC240808, pulse));
				gfx.text(font, alert, hx + 3, hy + 1, withAlpha(baseColor, pulse));
			} else if (repairing) {
				float prog = Math.clamp(curr.repairProgress(), 0.0f, 1.0f);
				String repTxt = "REP " + Math.round(prog * 100.0f) + "%";
				int rw = Math.min(hw, Math.max(font.width(repTxt) + 6, 48));
				gfx.fill(hx, hy, hx + rw, hy + 11, 0xCC161C22);
				gfx.fill(hx, hy + 9, hx + Math.round(rw * prog), hy + 11, COLOR_WARN);
				gfx.text(font, repTxt, hx + 3, hy + 1, COLOR_WARN);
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

			// Line 2: Seat tag (plus crew-swap timer when active; live crew count sits on hologram helmet icon)
			String seatTag = formatCompactSeatLabel(seatDef);
			gfx.text(font, seatTag, x, y2, COLOR_CYAN);
			if (curr.crewSwapTimerS().isPresent()) {
				int c2 = x + font.width(seatTag) + 4;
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
		HudIconAtlas.ensureUploaded();
		recordQaHudRect(rect);

		int flags = curr.flags();
		int totalAmmo = curr.bustleAmmoCount() + curr.hullAmmoCount();
		float reload = Math.clamp(curr.reloadProgress(), 0.0f, 1.0f);
		boolean breechDmg = (flags & Sector0Flags.FLAG_BREECH_DISABLED) != 0;
		boolean barrelRupt = (flags & Sector0Flags.FLAG_BARREL_RUPTURED) != 0;
		boolean gunFault = breechDmg || barrelRupt;
		boolean crewSwapping = curr.crewSwapTimerS().isPresent();
		boolean compact = rect.h() < 32;

		List<String> ammoIds;
		if (activeWeapon != null && !activeWeapon.ammoIds().isEmpty()) {
			ammoIds = activeWeapon.ammoIds();
		} else {
			List<String> nonBullet = new ArrayList<>();
			for (ShellDef s : spec.shells()) {
				if (s.kind() != ShellKind.BULLET) {
					nonBullet.add(s.id());
				}
			}
			ammoIds = nonBullet;
		}
		int slotCount = ammoIds.isEmpty() ? 0 : resolveWeaponSlotCount(ammoIds);
		int selectedSlot = slotCount > 0 ? Math.clamp(curr.selectedAmmoSlot(), 0, slotCount - 1) : 0;
		int loadedSlot = slotCount > 0 ? Math.clamp(curr.loadedAmmoSlot(), 0, slotCount - 1) : 0;

		int x = rect.x();
		int y = rect.y();
		int h = rect.h();
		int rightEdge = rect.x() + rect.w();
		int slotW = compact ? 26 : (slotCount >= 4 ? 30 : 34);
		int iconSz = compact ? 15 : 18;
		int keyBandH = compact ? 8 : 9;

		boolean isRcws = activeWeapon != null && activeWeapon.role() == WeaponRole.RCWS_MG;
		if (isRcws) {
			int rcwsW = compact ? 52 : 62;
			int rcwsIdx = findWeaponIndexByRole(spec, WeaponRole.RCWS_MG);
			int mag = rcwsIdx >= 0 && rcwsIdx < curr.mgMagAmmo().length ? curr.mgMagAmmo()[rcwsIdx] : 100;
			int res = rcwsIdx >= 0 && rcwsIdx < curr.mgReserveAmmo().length ? curr.mgReserveAmmo()[rcwsIdx] : 400;
			float mgRld = rcwsIdx >= 0 && rcwsIdx < curr.mgReloadProgress().length ? curr.mgReloadProgress()[rcwsIdx] : 0.0f;
			String cntTxt = formatMgCounter(mag, res, mgRld);
			boolean reloadingMg = mgRld > 0.001f && mgRld < 0.999f;
			if (x + rcwsW <= rightEdge) {
				drawActionSlotFrame(gfx, x, y, rcwsW, h, keyBandH, true, mag == 0 && res == 0, reloadingMg ? mgRld : 1.0f, reloadingMg ? COLOR_WARN : COLOR_READY);
				gfx.centeredText(font, formatRcwsCaliberHeader(spec, activeWeapon), x + rcwsW / 2, y + 1, TEXT_BRIGHT);
				drawActionIcon(gfx, ActionIcon.BULLET, x + (rcwsW - iconSz) / 2, y + keyBandH + Math.max(0, (h - keyBandH - iconSz) / 2 - 2), iconSz, 0xFFFFFFFF);
				gfx.text(font, cntTxt, x + rcwsW - font.width(cntTxt) - 2, y + h - 9, reloadingMg ? COLOR_WARN : (mag == 0 ? COLOR_ALERT : COLOR_READY));
				x += rcwsW + 2;
			}
		} else {
			// Dynamic 1..4 War Thunder pictorial shell slots: green loaded border + amber [NEXT] queue badge + per-slot counts!
			for (int i = 0; i < slotCount; i++) {
				if (x + slotW > rightEdge) {
					break;
				}
				boolean loaded = i == loadedSlot || slotCount == 1;
				boolean queuedNext = isNextQueuedSlot(loadedSlot, selectedSlot, i);
				int slotAmmo = formatPerSlotCount(curr.perSlotAmmo(), i, totalAmmo);
				String shellId = ammoIds.get(i);
				ShellKind shellKind = spec.findShell(shellId).map(ShellDef::kind).orElseGet(() -> {
					ShellKind guessed = guessShellKind(shellId);
					return guessed != null ? guessed : ShellKind.APFSDS;
				});
				ActionIcon icon = ActionIcon.forShellKind(shellKind);
				int barCol = reloadArcColor(reload, gunFault, crewSwapping);

				drawActionSlotFrame(
					gfx, x, y, slotW, h, keyBandH,
					loaded, gunFault && loaded,
					loaded ? reload : 1.0f,
					barCol,
					loaded ? COLOR_READY : (queuedNext ? COLOR_WARN : 0)
				);

				String hdr = compact ? Integer.toString(i + 1) : (i + 1) + " " + microShellLabel(shellKind);
				gfx.centeredText(font, hdr, x + slotW / 2, y + 1, loaded ? TEXT_BRIGHT : (queuedNext ? COLOR_WARN : TEXT_MUTED));

				int iconX = x + (slotW - iconSz) / 2;
				int iconY = y + keyBandH + Math.max(0, (h - keyBandH - iconSz) / 2 - 2);
				int iconTint = loaded
					? (slotAmmo == 0 ? 0x88FF7070 : 0xFFFFFFFF)
					: (slotAmmo == 0 ? 0x55888888 : (queuedNext ? 0xE8FFE8A0 : 0xB8DCE6EE));
				drawActionIcon(gfx, icon, iconX, iconY, iconSz, iconTint);

				if (queuedNext) {
					gfx.text(font, "NXT", x + 2, y + keyBandH + 1, COLOR_WARN);
				}

				String countTxt = (gunFault && loaded)
					? (barrelRupt ? "RPT" : "DMG")
					: Integer.toString(slotAmmo);
				int countColor = (gunFault && loaded)
					? COLOR_ALERT
					: (slotAmmo == 0 ? COLOR_ALERT : (slotAmmo <= 4 ? COLOR_WARN : (loaded ? TEXT_BRIGHT : TEXT_MUTED)));
				int cw = font.width(countTxt);
				gfx.text(font, countTxt, x + slotW - cw - 2, y + h - 9, countColor);
				x += slotW + 2;
			}

			// Compact Coax MG belt counter slot when available and space fits cleanly.
			int coaxIdx = findWeaponIndexByRole(spec, WeaponRole.COAX_MG);
			int mgSlotW = compact ? 34 : 44;
			if (coaxIdx >= 0 && coaxIdx < curr.mgMagAmmo().length && x + mgSlotW + 64 <= rightEdge) {
				int mag = curr.mgMagAmmo()[coaxIdx];
				int res = coaxIdx < curr.mgReserveAmmo().length ? curr.mgReserveAmmo()[coaxIdx] : 0;
				float mgRld = coaxIdx < curr.mgReloadProgress().length ? curr.mgReloadProgress()[coaxIdx] : 0.0f;
				boolean reloadingMg = mgRld > 0.001f && mgRld < 0.999f;
				drawActionSlotFrame(
					gfx, x, y, mgSlotW, h, keyBandH,
					false, mag == 0 && res == 0,
					reloadingMg ? mgRld : 1.0f,
					reloadingMg ? COLOR_WARN : HAIRLINE_MUTED,
					reloadingMg ? COLOR_WARN : 0
				);
				gfx.centeredText(font, "MG", x + mgSlotW / 2, y + 1, reloadingMg ? COLOR_WARN : TEXT_MUTED);
				drawActionIcon(gfx, ActionIcon.BULLET, x + (mgSlotW - iconSz) / 2, y + keyBandH + Math.max(0, (h - keyBandH - iconSz) / 2 - 2), iconSz, mag > 0 ? 0xFFEAF2F8 : 0x66888888);
				String mgTxt = reloadingMg
					? Math.clamp(Math.round(mgRld * 100.0f), 1, 99) + "%"
					: (compact ? Integer.toString(mag) : formatMgCounter(mag, res, 0.0f));
				if (font.width(mgTxt) > mgSlotW - 4) {
					mgTxt = Integer.toString(mag);
				}
				gfx.text(font, mgTxt, x + mgSlotW - font.width(mgTxt) - 2, y + h - 9, reloadingMg ? COLOR_WARN : (mag == 0 ? COLOR_ALERT : TEXT_BRIGHT));
				if (reloadingMg) {
					int bw = Math.round(mgSlotW * Math.clamp(mgRld, 0.0f, 1.0f));
					gfx.fill(x, y + h - 2, x + bw, y + h, COLOR_WARN);
				}
				x += mgSlotW + 2;
			}
		}

		// Subtle vertical separator between weapons and consumables
		if (x + 4 < rightEdge) {
			gfx.verticalLine(x + 1, y + 3, y + h - 4, HAIRLINE_MUTED);
			x += 5;
		}

		// [G] Smoke Grenades pictorial square slot
		int utilW = compact ? 24 : 28;
		int smoke = curr.smokeCharges();
		if (x + utilW <= rightEdge) {
			drawActionSlotFrame(gfx, x, y, utilW, h, keyBandH, false, false, 1.0f, HAIRLINE_MUTED);
			gfx.centeredText(font, "G", x + utilW / 2, y + 1, smoke > 0 ? TEXT_MUTED : TEXT_DIM);
			int iconX = x + (utilW - iconSz) / 2;
			int iconY = y + keyBandH + Math.max(0, (h - keyBandH - iconSz) / 2 - 2);
			drawActionIcon(gfx, ActionIcon.SMOKE, iconX, iconY, iconSz, smoke > 0 ? 0xFFEAF2F8 : 0x55707C84);
			String sCnt = Integer.toString(smoke);
			gfx.text(font, sCnt, x + utilW - font.width(sCnt) - 2, y + h - 9, smoke > 0 ? TEXT_BRIGHT : TEXT_DIM);
			x += utilW + 2;
		}

		// [6] Fire Extinguisher (FPE) pictorial square slot (pulses crimson when on fire!)
		int fpe = curr.fpeCharges();
		boolean onFire = (flags & Sector0Flags.FLAG_FIRE_ACTIVE) != 0;
		if (x + utilW <= rightEdge) {
			drawActionSlotFrame(gfx, x, y, utilW, h, keyBandH, onFire, onFire, 1.0f, onFire ? COLOR_ALERT : HAIRLINE_MUTED);
			gfx.centeredText(font, "6", x + utilW / 2, y + 1, onFire ? COLOR_WARN : (fpe > 0 ? TEXT_MUTED : COLOR_ALERT));
			int iconX = x + (utilW - iconSz) / 2;
			int iconY = y + keyBandH + Math.max(0, (h - keyBandH - iconSz) / 2 - 2);
			drawActionIcon(gfx, ActionIcon.FPE, iconX, iconY, iconSz, fpe > 0 ? 0xFFFFFFFF : 0x55886060);
			String fCnt = Integer.toString(fpe);
			gfx.text(font, fCnt, x + utilW - font.width(fCnt) - 2, y + h - 9, fpe > 0 ? TEXT_BRIGHT : COLOR_ALERT);
			x += utilW + 5;
		}

		// Compact keybind & tactical status chips (T STAB, L LGT, H ESS, C HK, V LRF <m> [FCS], R REP)
		int remW = rightEdge - x;
		if (remW >= 24) {
			boolean stab = (flags & Sector0Flags.FLAG_STABILIZER) != 0;
			boolean lgt = (flags & Sector0Flags.FLAG_HEADLIGHTS) != 0;
			boolean ess = (flags & Sector0Flags.FLAG_ESS_ACTIVE) != 0;
			boolean hk = optics.isHunterKillerActive() || (flags & Sector0Flags.FLAG_HUNTER_KILLER) != 0;
			boolean repairing = (flags & Sector0Flags.FLAG_REPAIRING) != 0;
			boolean opticsDmg = (flags & Sector0Flags.FLAG_OPTICS_DAMAGED) != 0;
			int row1Y = y + (compact ? 3 : 5);
			int row2Y = y + (compact ? 15 : 19);

			int cx1 = x;
			cx1 = drawChipIfFits(gfx, font, cx1, row1Y, rightEdge, remW >= 54 ? "T STAB" : "STB", stab ? COLOR_READY : TEXT_DIM);
			cx1 = drawChipIfFits(gfx, font, cx1, row1Y, rightEdge, "L LGT", lgt ? COLOR_WARN : TEXT_DIM);
			if (spec.mobility().hasEss()) {
				cx1 = drawChipIfFits(gfx, font, cx1, row1Y, rightEdge, "H ESS", ess ? 0xFFFFFFFF : TEXT_DIM);
			}
			if (OpticsState.hasHunterKiller(spec)) {
				cx1 = drawChipIfFits(gfx, font, cx1, row1Y, rightEdge, "C HK", hk ? COLOR_CYAN : TEXT_DIM);
			}

			int cx2 = x;
			String lrfChip;
			int lrfCol;
			if (opticsDmg) {
				lrfChip = "OPT DMG";
				lrfCol = COLOR_ALERT;
			} else if (curr.lrfZeroM().isPresent()) {
				lrfChip = String.format(Locale.ROOT, "V LRF %.0fm [FCS]", curr.lrfZeroM().get());
				if (cx2 + font.width(lrfChip) > rightEdge) {
					lrfChip = String.format(Locale.ROOT, "LRF %.0fm", curr.lrfZeroM().get());
				}
				lrfCol = COLOR_CYAN;
			} else if (curr.lrfDistanceM().isPresent()) {
				lrfChip = String.format(Locale.ROOT, "V LRF %.0fm", curr.lrfDistanceM().get());
				lrfCol = COLOR_CYAN;
			} else {
				lrfChip = "V LRF";
				lrfCol = TEXT_DIM;
			}
			cx2 = drawChipIfFits(gfx, font, cx2, row2Y, rightEdge, lrfChip, lrfCol);

			String repChip = repairing
				? "R REP " + Math.round(Math.clamp(curr.repairProgress(), 0.0f, 1.0f) * 100.0f) + "%"
				: (hasDamagedRepairableModule(curr) ? "R REP!" : "R REP");
			int repCol = repairing ? COLOR_WARN : (hasDamagedRepairableModule(curr) ? COLOR_ORANGE : TEXT_DIM);
			drawChipIfFits(gfx, font, cx2, row2Y, rightEdge, repChip, repCol);
		}
	}

	private static int drawChipIfFits(
		GuiGraphicsExtractor gfx,
		Font font,
		int x, int y,
		int rightEdge,
		String text,
		int color
	) {
		int w = font.width(text);
		if (x + w > rightEdge) {
			return x;
		}
		gfx.text(font, text, x, y, color);
		return x + w + 5;
	}

	private static int findWeaponIndexByRole(VehicleSpec spec, WeaponRole role) {
		if (spec == null) {
			return -1;
		}
		List<WeaponDef> ws = spec.weapons();
		for (int i = 0; i < ws.size(); i++) {
			if (ws.get(i).role() == role) {
				return i;
			}
		}
		return -1;
	}

	private static boolean hasDamagedRepairableModule(VehicleState curr) {
		int flags = curr.flags();
		if ((flags & (Sector0Flags.FLAG_BARREL_RUPTURED | Sector0Flags.FLAG_OPTICS_DAMAGED
			| Sector0Flags.FLAG_BREECH_DISABLED | Sector0Flags.FLAG_ENGINE_DISABLED)) != 0) {
			return true;
		}
		for (ModuleStatusEntry m : curr.moduleHealth()) {
			if (m.destroyed() || m.hpRatio() < 0.649f) {
				String id = m.id();
				if (!"driver".equals(id) && !"gunner".equals(id) && !"loader".equals(id)
					&& !"commander".equals(id) && !id.contains("ammo")) {
					return true;
				}
			}
		}
		return false;
	}

	private static void drawActionSlotFrame(
		GuiGraphicsExtractor gfx,
		int x, int y, int w, int h,
		int keyBandH,
		boolean active,
		boolean alert,
		float reload,
		int accentColor
	) {
		drawActionSlotFrame(gfx, x, y, w, h, keyBandH, active, alert, reload, accentColor, 0);
	}

	private static void drawActionSlotFrame(
		GuiGraphicsExtractor gfx,
		int x, int y, int w, int h,
		int keyBandH,
		boolean active,
		boolean alert,
		float reload,
		int accentColor,
		int borderOverrideArgb
	) {
		int bodyBg = alert ? 0xA83A0C0E : (active ? 0xB4141F28 : 0x8C0A0F14);
		int hdrBg = active ? 0xCC1E2C38 : 0xAA070B0F;
		gfx.fill(x, y, x + w, y + h, bodyBg);
		gfx.fill(x, y, x + w, y + keyBandH, hdrBg);

		// Bottom-to-top translucent reload fill wipe inside the active slot (War Thunder style!)
		if (active && !alert && reload < 0.999f) {
			int innerH = Math.max(1, h - keyBandH - 2);
			int fillH = Math.round(innerH * Math.clamp(reload, 0.0f, 1.0f));
			if (fillH > 0) {
				gfx.fill(x + 1, y + h - 2 - fillH, x + w - 1, y + h - 2, withAlpha(accentColor, 0.28f));
			}
			int barW = Math.round(w * Math.clamp(reload, 0.0f, 1.0f));
			if (barW > 0) {
				gfx.fill(x, y + h - 2, x + barW, y + h, accentColor);
			}
		} else if (active) {
			gfx.fill(x, y + h - 2, x + w, y + h, alert ? COLOR_ALERT : COLOR_READY);
		}

		int borderColor = alert
			? COLOR_ALERT
			: (borderOverrideArgb != 0 ? borderOverrideArgb : (active ? 0xF0EAF4FC : 0x70566A78));
		gfx.outline(x, y, w, h, borderColor);
		gfx.horizontalLine(x + 1, x + w - 2, y + keyBandH, 0x553A4A56);
	}

	private static void renderXRayHitcam(
		GuiGraphicsExtractor gfx,
		Font font,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		ActiveXRayHit active,
		HudRect rect
	) {
		XRayHit hit = active.hit();
		float age = active.ageSeconds();
		float alpha = XRayProjection.fadeAlpha(age);
		if (alpha <= 0.01f) {
			return;
		}
		final VehicleAssets va;
		try {
			va = assets.get(hit.targetSpecId());
		} catch (RuntimeException ex) {
			return;
		}
		HudIconAtlas.ensureUploaded();
		recordQaHudRect(rect);

		VehicleSpec spec = va.spec();
		List<ModuleStatusEntry> targetHealth = worldState
			.vehicle(hit.targetVehicleId())
			.map(v -> v.currState().moduleHealth())
			.orElse(List.of());

		int x0 = rect.x();
		int y0 = rect.y();
		int boxW = rect.w();
		int footerH = rect.h() < 115 ? 30 : 34;
		int boxH = Math.max(48, rect.h() - 12 - footerH);
		int boxY = y0 + 12;
		int totalH = rect.h();

		// Sleek dark translucent War Thunder hit-cam backdrop (no heavy chrome)
		gfx.fill(x0, y0, x0 + boxW, y0 + totalH, withAlpha(0xB8080D12, alpha));
		gfx.outline(x0, y0, boxW, totalH, withAlpha(0x78566876, alpha));
		gfx.horizontalLine(x0 + 1, x0 + boxW - 2, boxY - 1, withAlpha(0x48384A56, alpha));

		// Top War Thunder header: shell tag left + crisp verdict title centered/right without overlap.
		String shortVerdict = XRayProjection.verdictLabel(hit, spec);
		String verdict = formatWarThunderVerdict(shortVerdict, hit.targetKnockedOut());
		int verdictColor = switch (shortVerdict) {
			case "AMMO RACK", "CREW KO", "TARGET DESTROYED", "OVERPRESSURE" -> COLOR_ALERT;
			case "RICOCHET", "NON-PEN", "BLOWOUT" -> COLOR_WARN;
			default -> hit.impactKind() == ImpactKind.PENETRATION ? COLOR_READY : TEXT_BRIGHT;
		};
		String shellHdr = compactAmmoTag(spec, hit.shellId());
		int shellW = font.width(shellHdr);
		if (shellW + 6 + font.width(verdict) > boxW - 6) {
			verdict = shortVerdict;
		}
		gfx.text(font, shellHdr, x0 + 4, y0 + 2, withAlpha(TEXT_MUTED, alpha));
		int vw = font.width(verdict);
		int vx = Math.max(x0 + shellW + 6, x0 + (boxW - vw) / 2);
		if (vx + vw > x0 + boxW - 3) {
			vx = Math.max(x0 + shellW + 4, x0 + boxW - vw - 3);
		}
		gfx.text(font, verdict, vx, y0 + 2, withAlpha(verdictColor, alpha));

		// Solve REAL target vehicle .geo.json rig at exact struck turret orientation!
		int leftWheelSlots = spec.tracksLeft() != null ? spec.tracksLeft().roadwheelCenters().size() : 0;
		int rightWheelSlots = spec.tracksRight() != null ? spec.tracksRight().roadwheelCenters().size() : 0;
		RigPose targetPose = new RigPose(
			hit.targetTurretYawRad(),
			hit.targetTurretPitchRad(),
			0.0f, 0.0f,
			new float[leftWheelSlots],
			new float[rightWheelSlots],
			0.0f, 0.0f,
			false
		);
		Map<String, Matrix4f> hullBones = VehicleRigSolver.solveHullLocalBones(va.geo(), spec, targetPose);
		ModelBounds bounds = VehicleXRay3DMeshBuilder.computeModelBounds(va.geo(), spec, hullBones);

		float shellProg = XRayProjection.shellProgress(age);
		float flashAlpha = XRayProjection.entryFlashAlpha(age);
		float spallProg = XRayProjection.spallProgress(age);
		float modReveal = XRayProjection.moduleRevealProgress(age);

		Map<String, ModuleVisualState> visualStates = buildHitcamModuleVisualStates(spec, hit, targetHealth, modReveal);
		DamageVisualTier leftTrackTier = resolveHitcamTrackTier("left_track", hit, targetHealth, modReveal);
		DamageVisualTier rightTrackTier = resolveHitcamTrackTier("right_track", hit, targetHealth, modReveal);

		List<InternalBox> internalBoxes = VehicleXRay3DMeshBuilder.buildInternalModules(
			spec, hullBones, visualStates, -1, -1, true
		);

		HitcamBallistics ballistics = new HitcamBallistics(
			XRayProjection.computeIncomingStartHull(hit),
			hit.entryPoint(),
			hit.pathPoints(),
			hit.spallRays(),
			hit.apheBurstPoint().orElse(null),
			shellProg,
			flashAlpha,
			spallProg
		);

		float viewYawRad = -XRayProjection.computeStruckSideViewYawRad(hit);
		float viewPitchRad = 0.24f; // ~14 deg cinematic War Thunder hit-cam side elevation
		float pipScale = Math.min(
			(boxW * 0.48f) / Math.max(3.2f, bounds.halfZ() * 0.96f),
			(boxH * 0.46f) / Math.max(1.4f, bounds.halfY() * 1.18f)
		);

		SceneData hitScene = new SceneData(
			va,
			hullBones,
			new float[leftWheelSlots],
			new float[rightWheelSlots],
			0.0f, 0.0f,
			bounds,
			internalBoxes,
			leftTrackTier,
			rightTrackTier,
			viewYawRad,
			viewPitchRad,
			alpha,
			true,
			ballistics
		);
		gfx.guiRenderState.addPicturesInPictureState(
			new XRayHitcamState(hitScene, x0 + 1, boxY, x0 + boxW - 1, boxY + boxH, pipScale, null)
		);

		// Bottom War Thunder Damage Icon Strip (module icons bottom-left, cubic crew icons & roles bottom-right!)
		int footerY = boxY + boxH + 1;
		gfx.horizontalLine(x0 + 1, x0 + boxW - 2, footerY - 1, withAlpha(0x48384A56, alpha));

		HitcamDamageSummary summary = XRayProjection.extractHitcamDamageSummary(hit, spec);
		boolean revealIcons = modReveal > 0.05f;
		int iconRowY = footerY + 1;

		// Left: damaged module pictorial icons (engine, breech, trans, ammo, fuel, track, ring)
		int modIconX = x0 + 4;
		int maxLeftX = x0 + (boxW * 3) / 5;
		if (revealIcons) {
			for (DamagedModuleIcon mi : summary.moduleIcons()) {
				if (modIconX + 12 > maxLeftX) {
					break;
				}
				drawMiniIcon(gfx, mi.icon(), modIconX, iconRowY, withAlpha(mi.colorArgb(), alpha));
				modIconX += 13;
			}
		}

		// Right: cubic Minecraft crewman damage icons (colored orange/red for struck crew!)
		if (revealIcons && !summary.crewEntries().isEmpty()) {
			int count = Math.min(4, summary.crewEntries().size());
			int crewX = x0 + boxW - 4 - count * 13;
			for (int i = 0; i < count; i++) {
				DamagedCrewEntry ce = summary.crewEntries().get(i);
				drawMiniIcon(gfx, MiniIcon.CREW, crewX + i * 13, iconRowY, withAlpha(ce.colorArgb(), alpha));
			}
		}

		// Second footer row: armor/penetration on left, struck crew roles summary on right
		int textRowY = footerY + 15;
		if (hit.effectiveArmorMm() > 0.0f || hit.penetrationMm() > 0.0f) {
			String armPen = String.format(Locale.ROOT, "%.0f / %.0fmm", hit.effectiveArmorMm(), hit.penetrationMm());
			gfx.text(font, armPen, x0 + 4, textRowY, withAlpha(TEXT_MUTED, alpha));
		}
		if (revealIcons && !summary.crewEntries().isEmpty()) {
			StringBuilder sb = new StringBuilder();
			int shown = Math.min(2, summary.crewEntries().size());
			for (int i = 0; i < shown; i++) {
				if (i > 0) sb.append(", ");
				sb.append(summary.crewEntries().get(i).label());
			}
			if (summary.crewEntries().size() > shown) {
				sb.append(" +").append(summary.crewEntries().size() - shown);
			}
			String crewList = sb.toString();
			int cw = font.width(crewList);
			int worstCrewCol = summary.crewEntries().getFirst().colorArgb();
			if (x0 + boxW - cw - 4 > x0 + 62) {
				gfx.text(font, crewList, x0 + boxW - cw - 4, textRowY, withAlpha(worstCrewCol, alpha));
			}
		}
	}

	static Map<String, ModuleVisualState> buildLiveModuleVisualStates(
		VehicleSpec spec,
		List<ModuleStatusEntry> moduleHealth,
		int flags,
		int crewAliveMask
	) {
		Map<String, ModuleStatusEntry> byId = new HashMap<>();
		if (moduleHealth != null) {
			for (ModuleStatusEntry e : moduleHealth) {
				byId.put(e.id(), e);
			}
		}
		Map<String, ModuleVisualState> out = new HashMap<>();
		for (ModuleDef mod : spec.modules()) {
			ModuleStatusEntry e = byId.get(mod.id());
			DamageVisualTier tier = e != null
				? VehicleXRay3DMeshBuilder.classifyTier(e.hpRatio(), e.destroyed())
				: DamageVisualTier.INTACT;
			if (mod.kind() == ModuleKind.ENGINE
				&& !mod.id().toLowerCase(Locale.ROOT).contains("radiator")
				&& (flags & Sector0Flags.FLAG_ENGINE_DISABLED) != 0) {
				tier = DamageVisualTier.DESTROYED;
			} else if (mod.kind() == ModuleKind.BREECH && (flags & Sector0Flags.FLAG_BREECH_DISABLED) != 0) {
				tier = DamageVisualTier.DESTROYED;
			} else if (mod.kind() == ModuleKind.CANNON_BARREL && (flags & Sector0Flags.FLAG_BARREL_RUPTURED) != 0) {
				tier = DamageVisualTier.DESTROYED;
			} else if (mod.kind() == ModuleKind.OPTICS && (flags & Sector0Flags.FLAG_OPTICS_DAMAGED) != 0) {
				tier = DamageVisualTier.DESTROYED;
			} else if (mod.kind() == ModuleKind.DRIVER && (crewAliveMask & 0b0001) == 0) {
				tier = DamageVisualTier.DESTROYED;
			} else if (mod.kind() == ModuleKind.GUNNER && (crewAliveMask & 0b0010) == 0) {
				tier = DamageVisualTier.DESTROYED;
			} else if (mod.kind() == ModuleKind.LOADER && (crewAliveMask & 0b0100) == 0) {
				tier = DamageVisualTier.DESTROYED;
			} else if (mod.kind() == ModuleKind.COMMANDER && (crewAliveMask & 0b1000) == 0) {
				tier = DamageVisualTier.DESTROYED;
			}
			out.put(mod.id(), new ModuleVisualState(tier, tier != DamageVisualTier.INTACT, 1.0f));
		}
		return out;
	}

	private static Map<String, ModuleVisualState> buildHitcamModuleVisualStates(
		VehicleSpec spec,
		XRayHit hit,
		List<ModuleStatusEntry> targetHealth,
		float revealAlpha
	) {
		Map<String, ModuleStatusEntry> liveById = new HashMap<>();
		for (ModuleStatusEntry e : targetHealth) {
			liveById.put(e.id(), e);
		}
		Map<String, ModuleDamageDelta> deltaById = new HashMap<>();
		for (ModuleDamageDelta d : hit.moduleDeltas()) {
			deltaById.put(d.id(), d);
		}
		Map<String, ModuleVisualState> out = new HashMap<>();
		for (ModuleDef mod : spec.modules()) {
			ModuleDamageDelta d = deltaById.get(mod.id());
			if (d != null) {
				float ratio = d.maxHp() > 1e-4f ? Math.clamp(d.newHp() / d.maxHp(), 0.0f, 1.0f) : (d.destroyed() ? 0.0f : 1.0f);
				DamageVisualTier tier = VehicleXRay3DMeshBuilder.classifyTier(ratio, d.destroyed());
				if (tier == DamageVisualTier.INTACT) {
					tier = DamageVisualTier.LIGHT;
				}
				out.put(mod.id(), new ModuleVisualState(tier, true, revealAlpha));
			} else {
				ModuleStatusEntry live = liveById.get(mod.id());
				DamageVisualTier tier = live != null
					? VehicleXRay3DMeshBuilder.classifyTier(live.hpRatio(), live.destroyed())
					: DamageVisualTier.INTACT;
				out.put(mod.id(), new ModuleVisualState(tier, false, 0.0f));
			}
		}
		return out;
	}

	private static DamageVisualTier resolveLiveTrackTier(String trackId, List<ModuleStatusEntry> health) {
		if (health == null) {
			return DamageVisualTier.INTACT;
		}
		for (ModuleStatusEntry e : health) {
			if (trackId.equals(e.id())) {
				return VehicleXRay3DMeshBuilder.classifyTier(e.hpRatio(), e.destroyed());
			}
		}
		return DamageVisualTier.INTACT;
	}

	private static DamageVisualTier resolveHitcamTrackTier(
		String trackId,
		XRayHit hit,
		List<ModuleStatusEntry> health,
		float revealAlpha
	) {
		if (revealAlpha > 0.05f) {
			for (ModuleDamageDelta d : hit.moduleDeltas()) {
				if (trackId.equals(d.id())) {
					float ratio = d.maxHp() > 1e-4f ? Math.clamp(d.newHp() / d.maxHp(), 0.0f, 1.0f) : (d.destroyed() ? 0.0f : 1.0f);
					DamageVisualTier tier = VehicleXRay3DMeshBuilder.classifyTier(ratio, d.destroyed());
					return tier == DamageVisualTier.INTACT ? DamageVisualTier.LIGHT : tier;
				}
			}
		}
		return resolveLiveTrackTier(trackId, health);
	}

	private static void drawActionIcon(GuiGraphicsExtractor gfx, ActionIcon icon, int x, int y, int drawSize, int tintArgb) {
		gfx.blit(
			GuiPipeline.TEXTURED,
			HudIconAtlas.actionAtlasId(),
			x, y,
			(float) icon.uPx(), 0.0f,
			drawSize, drawSize,
			HudIconAtlas.ACTION_TILE_PX, HudIconAtlas.ACTION_TILE_PX,
			HudIconAtlas.ACTION_ATLAS_W, HudIconAtlas.ACTION_ATLAS_H,
			tintArgb
		);
	}

	private static void drawMiniIcon(GuiGraphicsExtractor gfx, MiniIcon icon, int x, int y, int tintArgb) {
		gfx.blit(
			GuiPipeline.TEXTURED,
			HudIconAtlas.miniAtlasId(),
			x, y,
			(float) icon.uPx(), 0.0f,
			HudIconAtlas.MINI_TILE_PX, HudIconAtlas.MINI_TILE_PX,
			HudIconAtlas.MINI_TILE_PX, HudIconAtlas.MINI_TILE_PX,
			HudIconAtlas.MINI_ATLAS_W, HudIconAtlas.MINI_ATLAS_H,
			tintArgb
		);
	}

	private static void drawSoftCircleBackdrop(GuiGraphicsExtractor gfx, int cx, int cy, int r, int argb) {
		if (r <= 2) {
			return;
		}
		int rSq = r * r;
		for (int dy = -r; dy <= r; dy += 2) {
			int dx = (int) Math.sqrt(Math.max(0, rSq - dy * dy));
			if (dx > 0) {
				gfx.fill(cx - dx, cy + dy, cx + dx, Math.min(cy + r + 1, cy + dy + 2), argb);
			}
		}
	}

	private static ShellKind guessShellKind(String shellId) {
		if (shellId == null || shellId.isEmpty()) {
			return null;
		}
		String lower = shellId.toLowerCase(Locale.ROOT);
		// Check APHE before HE so ids ending in "_aphe" do not match endsWith("he").
		if (lower.contains("aphe") || lower.startsWith("br412")) return ShellKind.APHE;
		if (lower.contains("heat") || lower.contains("m830") || lower.startsWith("3bk") || lower.startsWith("dm12")) return ShellKind.HEAT;
		if (lower.contains("_he") || lower.contains("m908") || lower.endsWith("he") || lower.startsWith("3of") || lower.startsWith("of412") || lower.startsWith("dm11")) return ShellKind.HE;
		if (lower.contains("762") || lower.contains("127") || lower.contains("145")) return ShellKind.BULLET;
		if (lower.contains("apfsds") || lower.contains("m829") || lower.startsWith("3bm") || lower.startsWith("dm63")) return ShellKind.APFSDS;
		return null;
	}

	private static String microShellLabel(ShellKind kind) {
		return switch (kind) {
			case APFSDS -> "AP";
			case HEAT -> "HT";
			case HE -> "HE";
			case APHE -> "AH";
			case BULLET -> "MG";
			case ROCKET -> "RK";
			case GUIDED_ROCKET -> "GM";
			case GUIDED_ARTILLERY -> "GD";
			case SMOKE_SHELL -> "SM";
		};
	}

	private static String formatWarThunderVerdict(String shortVerdict, boolean targetKnockedOut) {
		return switch (shortVerdict) {
			case "CREW KO" -> targetKnockedOut ? "CREW KNOCKED OUT" : "CREW HIT";
			case "AMMO RACK" -> "AMMO DETONATED";
			case "OVERPRESSURE" -> "OVERPRESSURE";
			default -> shortVerdict;
		};
	}

	private static void renderConcussionFlash(GuiGraphicsExtractor gfx, float alpha, int screenW, int screenH) {
		int edge = Math.max(8, Math.min(screenW, screenH) / 14);
		int col = withAlpha(0xFF9E8C72, Math.clamp(alpha * 0.42f, 0.0f, 0.45f));
		gfx.fill(0, 0, screenW, edge, col);
		gfx.fill(0, screenH - edge, screenW, screenH, col);
		gfx.fill(0, edge, edge, screenH - edge, col);
		gfx.fill(screenW - edge, edge, screenW, screenH - edge, col);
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
		int maskColor = 0xFF020305;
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
			return "RCWS";
		}
		String id = weapon.id().toLowerCase(Locale.ROOT);
		if (id.contains("kord")) {
			return "KORD 12.7";
		}
		if (id.contains("nsvt")) {
			return "NSVT 12.7";
		}
		if (id.contains("dshk")) {
			return "DSHK 12.7";
		}
		if (id.contains("m2") || id.contains("crows")) {
			return "M2HB 12.7";
		}
		return weapon.ammoIds().isEmpty() ? "RCWS" : "RCWS " + compactAmmoTag(weapon.ammoIds().getFirst());
	}

	static String formatRcwsCaliberHeader(VehicleSpec spec, WeaponDef weapon) {
		ShellDef shell = resolveActiveShell(spec, weapon, 0);
		if (shell != null && Float.isFinite(shell.caliberMm()) && shell.caliberMm() > 0.0f) {
			return formatCaliberNumber(shell.caliberMm());
		}
		return "MG";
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

	private static WeaponDef findPrimaryWeapon(VehicleSpec spec) {
		for (WeaponDef w : spec.weapons()) {
			if (w.role().isPrimary()) {
				return w;
			}
		}
		return spec.weapons().isEmpty() ? null : spec.weapons().getFirst();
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
		if (spec == null || weapon == null || weapon.ammoIds().isEmpty()) {
			return null;
		}
		int idx = Math.clamp(slot, 0, weapon.ammoIds().size() - 1);
		return spec.findShell(weapon.ammoIds().get(idx)).orElse(null);
	}

	static String compactAmmoTag(String shellId) {
		return compactAmmoTag(null, shellId);
	}

	static String compactAmmoTag(VehicleSpec spec, String shellId) {
		if (shellId == null || shellId.isEmpty()) {
			return "SHELL";
		}
		ShellDef def = spec != null ? spec.findShell(shellId).orElse(null) : null;
		if (def != null) {
			if (def.kind() == ShellKind.BULLET) {
				return formatCaliberNumber(def.caliberMm());
			}
			return def.kind().name();
		}
		String lower = shellId.toLowerCase(Locale.ROOT);
		if (lower.startsWith("127") || lower.contains("12.7")) {
			return "12.7";
		}
		if (lower.startsWith("762") || lower.contains("7.62")) {
			return "7.62";
		}
		if (lower.startsWith("145") || lower.contains("14.5")) {
			return "14.5";
		}
		ShellKind guessed = guessShellKind(shellId);
		if (guessed != null) {
			return guessed.name();
		}
		return shellId.length() > 6 ? shellId.substring(0, 6).toUpperCase(Locale.ROOT) : shellId.toUpperCase(Locale.ROOT);
	}

	private static String formatCaliberNumber(float cal) {
		if (!Float.isFinite(cal) || cal <= 0.0f) {
			return "MG";
		}
		int rounded = Math.round(cal);
		if (Math.abs(cal - rounded) < 0.05f) {
			return Integer.toString(rounded);
		}
		int tenths = Math.round(cal * 10.0f);
		if (Math.abs(cal * 10.0f - tenths) < 0.05f) {
			return String.format(Locale.ROOT, "%.1f", cal);
		}
		return String.format(Locale.ROOT, "%.2f", cal);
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

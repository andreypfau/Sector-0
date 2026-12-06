package com.sector0.client.hud;

import com.sector0.client.Sector0ClientMod;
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
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.ActiveSmokeCloud;
import com.sector0.client.state.ClientWorldState.ActiveXRayHit;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.VehicleClientEntity;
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
 * Renders the War Thunder tactical vehicle HUD, dual reticle, 1st-person ballistic scope (zoom/FLIR/NVG/LRF),
 * FLIR-opaque thermal smoke clouds, X-ray hitcam widget, and Tarkov 7-zone medical HUD.
 */
public final class Sector0HudRenderer {
	private static final Identifier HUD_ID = Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "hud");

	private static final int BG_DARK = 0xA8101418;
	private static final int BORDER_MUTED = 0xFF3E4C56;
	private static final int TEXT_BRIGHT = 0xFFE8EEF2;
	private static final int TEXT_DIM = 0xFF7D8A94;
	private static final int COLOR_READY = 0xFF4BE365;
	private static final int COLOR_WARN = 0xFFF2BE38;
	private static final int COLOR_ALERT = 0xFFE84242;
	private static final int COLOR_CYAN = 0xFF42E8F5;
	private static final int[] RANGE_LADDER_METERS = {400, 800, 1200, 1600, 2000};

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
			HUD_ID,
			gfx -> render(gfx, worldState, assets, optics, controller)
		);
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
		if (seat != null) {
			VehicleClientEntity vehicle = worldState.vehicle(seat.vehicleId()).orElse(null);
			if (vehicle != null && !vehicle.isKnockedOut()) {
				renderVehicleOverlay(gfx, client, font, worldState, assets, optics, controller, seat, vehicle, screenW, screenH);
			}
		}

		worldState.activeXRay().ifPresent(active ->
			renderXRayHitcam(gfx, font, worldState, assets, active, screenW)
		);
		worldState.localMedical(player.getId()).ifPresent(med ->
			renderMedicalHud(gfx, font, med, screenW, screenH)
		);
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
		OpticsState optics,
		VehicleInputController controller,
		SeatBinding seat,
		VehicleClientEntity vehicle,
		int screenW,
		int screenH
	) {
		final VehicleAssets va;
		try {
			va = assets.get(vehicle.specId());
		} catch (RuntimeException ex) {
			return;
		}

		VehicleSpec spec = va.spec();
		VehicleState curr = vehicle.currState();
		InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePose(vehicle, va, System.currentTimeMillis());
		Camera cam = client.gameRenderer.mainCamera();
		if (cam == null || !cam.isInitialized()) {
			return;
		}
		Matrix4f viewProj = cam.getViewRotationProjectionMatrix(new Matrix4f());
		float fovDeg = Math.clamp(cam.getFov(), 1.0f, 170.0f);

		if (optics.isFlirActive()) {
			renderFlirSmokeOcclusion(gfx, worldState, cam, viewProj, fovDeg, screenW, screenH);
		}

		SeatDef seatDef = spec.findSeat(seat.seatId()).orElse(null);
		boolean isRcws = seatDef != null && seatDef.role() == SeatRole.RCWS_MG;
		WeaponDef activeWeapon = findWeaponByRole(spec, isRcws ? WeaponRole.RCWS_MG : WeaponRole.MAIN_CANNON);
		OpticDef activeOptic = seatDef != null && seatDef.opticId() != null
			? spec.findOptic(seatDef.opticId()).orElse(null)
			: null;
		ShellDef activeShell = resolveActiveShell(spec, activeWeapon, curr.selectedAmmoSlot());

		if (optics.firstPersonOptics()) {
			renderOpticsOverlay(gfx, font, optics, activeOptic, activeShell, curr, fovDeg, screenW, screenH);
		}

		renderDualReticle(gfx, client, cam, viewProj, interp, activeWeapon, curr, optics, screenW, screenH);
		renderCompass(gfx, font, cam, interp, screenW);
		renderHullAndMobility(gfx, font, curr, screenH);
		renderWeaponsAndSystems(gfx, font, spec, seatDef, activeWeapon, curr, optics, controller, screenW, screenH);
	}

	private static void renderFlirSmokeOcclusion(
		GuiGraphicsExtractor gfx,
		ClientWorldState worldState,
		Camera cam,
		Matrix4f viewProj,
		float fovDeg,
		int screenW,
		int screenH
	) {
		List<ActiveSmokeCloud> clouds = worldState.smokeClouds();
		if (clouds.isEmpty()) {
			return;
		}
		Vec3 camPos = cam.position();
		double focalY = (screenH * 0.5) / Math.tan(Math.toRadians(fovDeg * 0.5f));

		for (ActiveSmokeCloud cloud : clouds) {
			if (!cloud.blocksThermal() || cloud.remainingS() <= 0.0f) {
				continue;
			}
			double[] c = cloud.center();
			Vector3f rel = new Vector3f(
				(float) (c[0] - camPos.x),
				(float) (c[1] - camPos.y),
				(float) (c[2] - camPos.z)
			);
			float dist = rel.length();
			float fade = Math.clamp(cloud.remainingS(), 0.0f, 1.0f);
			int coreColor = withAlpha(0xFFE8EDF1, fade);
			int rimColor = withAlpha(0xFFD0D8DE, fade * 0.85f);

			if (dist <= cloud.radiusM() * 1.15f) {
				gfx.fill(0, 0, screenW, screenH, coreColor);
				continue;
			}
			var projected = BallisticReticleMath.projectWorldToScreen(rel, viewProj, screenW, screenH);
			if (projected.isEmpty()) {
				continue;
			}
			int cx = Math.round(projected.get()[0]);
			int cy = Math.round(projected.get()[1]);
			int radiusPx = Math.round((float) ((cloud.radiusM() / Math.max(dist, 0.25f)) * focalY));
			if (radiusPx < 2
				|| (long) cx + radiusPx < 0 || (long) cx - radiusPx > screenW
				|| (long) cy + radiusPx < 0 || (long) cy - radiusPx > screenH) {
				continue;
			}
			drawFilledDisc(gfx, cx, cy, radiusPx, screenW, screenH, coreColor, rimColor);
		}
	}

	private static void renderOpticsOverlay(
		GuiGraphicsExtractor gfx,
		Font font,
		OpticsState optics,
		OpticDef optic,
		ShellDef shell,
		VehicleState curr,
		float fovDeg,
		int screenW,
		int screenH
	) {
		boolean nvg = optics.isNvgActive();
		boolean flir = optics.isFlirActive();
		if (nvg) {
			for (int y = 0; y < screenH; y += 3) {
				gfx.fill(0, y, screenW, y + 1, 0x18001A08);
			}
		}

		int reticleColor = nvg ? 0xFF4BFF7A : (flir ? 0xFFE6F4FA : 0xFF28E05A);
		int frameColor = nvg ? 0xCC35C95A : (flir ? 0xCCD8E8F2 : 0xAA90A090);
		drawCornerBrackets(gfx, 8, 8, screenW - 16, screenH - 16, 16, frameColor);

		int cx = screenW / 2;
		int cy = screenH / 2;

		// Horizontal stadia + mil lead ticks
		gfx.horizontalLine(cx - 76, cx - 8, cy, reticleColor);
		gfx.horizontalLine(cx + 8, cx + 76, cy, reticleColor);
		for (int offset : new int[] {-60, -40, -20, 20, 40, 60}) {
			gfx.verticalLine(cx + offset, cy - 3, cy + 3, reticleColor);
		}

		// Vertical drop line + ballistic range ticks
		int ladderBottom = Math.min(screenH - 28, cy + 100);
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
			gfx.text(font, String.format(Locale.ROOT, "LRF %.0fm", lrfDist), cx + 15, ly - 4, lrfColor);
		}

		String modeLabel = flir ? "FLIR" : (nvg ? "NVG" : "DAY");
		String zoomLabel = formatZoom(optics.currentZoom(optic));
		String lrfHeader = curr.lrfDistanceM().isPresent()
			? String.format(Locale.ROOT, "%.0fm", curr.lrfDistanceM().get())
			: "----";
		String header = modeLabel + "  " + zoomLabel + "  LRF " + lrfHeader;
		int headerW = font.width(header) + 8;
		gfx.fill(cx - headerW / 2, 26, cx + headerW / 2, 37, 0x8808100C);
		gfx.centeredText(font, header, cx, 28, frameColor);
		recordQaHudRect("optics_header", cx - headerW / 2, 26, headerW, 11);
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
		int screenW,
		int screenH
	) {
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

		if (!optics.firstPersonOptics()) {
			Vector3f camRelDesired = new Vector3f(
				(float) (desiredWorld.x - camPos.x),
				(float) (desiredWorld.y - camPos.y),
				(float) (desiredWorld.z - camPos.z)
			);
			var desiredScreen = BallisticReticleMath.projectWorldToScreen(camRelDesired, viewProj, screenW, screenH);
			int rx = desiredScreen.isPresent() ? Math.round(desiredScreen.get()[0]) : screenW / 2;
			int ry = desiredScreen.isPresent() ? Math.round(desiredScreen.get()[1]) : screenH / 2;
			drawAimRing(gfx, rx, ry, 7, 0xCCFFFFFF);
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

		Vector3f camRelBarrel = new Vector3f(
			(float) (muzzle[0] + barrelDir[0] * aimDist - camPos.x),
			(float) (muzzle[1] + barrelDir[1] * aimDist - camPos.y),
			(float) (muzzle[2] + barrelDir[2] * aimDist - camPos.z)
		);
		var barrelScreen = BallisticReticleMath.projectWorldToScreen(camRelBarrel, viewProj, screenW, screenH);
		if (barrelScreen.isEmpty()) {
			return;
		}
		int bx = Math.round(barrelScreen.get()[0]);
		int by = Math.round(barrelScreen.get()[1]);
		if (bx < -12 || bx > screenW + 12 || by < -12 || by > screenH + 12) {
			return;
		}

		int barrelColor;
		boolean mainWeapon = weapon.role() == WeaponRole.MAIN_CANNON;
		if (mainWeapon && (curr.flags() & (Sector0Flags.FLAG_BREECH_DISABLED | Sector0Flags.FLAG_TURRET_RING_DISABLED)) != 0) {
			barrelColor = COLOR_ALERT;
		} else if (mainWeapon && (curr.reloadProgress() < 0.999f || curr.crewSwapTimerS().isPresent())) {
			barrelColor = COLOR_WARN;
		} else {
			barrelColor = COLOR_READY;
		}
		gfx.horizontalLine(bx - 6, bx - 2, by, barrelColor);
		gfx.horizontalLine(bx + 2, bx + 6, by, barrelColor);
		gfx.verticalLine(bx, by - 6, by - 2, barrelColor);
		gfx.verticalLine(bx, by + 2, by + 6, barrelColor);
		gfx.fill(bx, by, bx + 1, by + 1, barrelColor);
	}

	private static void renderCompass(
		GuiGraphicsExtractor gfx,
		Font font,
		Camera cam,
		InterpolatedVehiclePose interp,
		int screenW
	) {
		Vector3fc camFwd = cam.forwardVector();
		double lookDeg = headingDegrees(camFwd.x(), camFwd.z());
		Vector3f hullFwd = interp.chassisRot().transform(new Vector3f(0.0f, 0.0f, -1.0f));
		double hullDeg = headingDegrees(hullFwd.x, hullFwd.z);

		int barW = Math.min(160, Math.max(84, screenW - 300));
		int x0 = (screenW - barW) / 2;
		int y0 = 4;
		int h = 18;
		int cx = screenW / 2;

		gfx.fill(x0, y0, x0 + barW, y0 + h, BG_DARK);
		gfx.outline(x0, y0, barW, h, BORDER_MUTED);

		double pxPerDeg = barW / 120.0;
		gfx.enableScissor(x0 + 2, y0 + 1, x0 + barW - 2, y0 + h - 1);
		for (int deg = 0; deg < 360; deg += 15) {
			double delta = wrapDegrees(deg - lookDeg);
			if (Math.abs(delta) > 65.0) {
				continue;
			}
			int tx = cx + (int) Math.round(delta * pxPerDeg);
			boolean major = (deg % 45) == 0;
			gfx.verticalLine(tx, y0 + 1, y0 + (major ? 4 : 3), major ? TEXT_BRIGHT : TEXT_DIM);
			if (major) {
				gfx.centeredText(font, cardinalLabel(deg), tx, y0 + 6, deg == 0 ? COLOR_WARN : TEXT_BRIGHT);
			}
		}

		double hullDelta = wrapDegrees(hullDeg - lookDeg);
		int hx = Math.clamp(cx + (int) Math.round(hullDelta * pxPerDeg), x0 + 4, x0 + barW - 5);
		gfx.fill(hx - 2, y0 + h - 4, hx + 3, y0 + h - 2, COLOR_CYAN);
		gfx.fill(hx - 1, y0 + h - 6, hx + 2, y0 + h - 4, COLOR_CYAN);
		gfx.disableScissor();

		// Center lubber needle
		gfx.verticalLine(cx, y0, y0 + 4, COLOR_READY);
		String hdg = String.format(Locale.ROOT, "%03d", Math.floorMod((int) Math.round(lookDeg), 360));
		int boxW = font.width(hdg) + 4;
		gfx.fill(cx - boxW / 2, y0 + h - 1, cx + boxW / 2, y0 + h + 9, 0xC0101418);
		gfx.centeredText(font, hdg, cx, y0 + h, TEXT_BRIGHT);
		recordQaHudRect("compass", x0, y0, barW, h + 9);
	}

	private static void renderHullAndMobility(
		GuiGraphicsExtractor gfx,
		Font font,
		VehicleState curr,
		int screenH
	) {
		int x0 = 6;
		int y0 = screenH - 90;
		int w = 112;
		int h = 84;
		gfx.fill(x0, y0, x0 + w, y0 + h, BG_DARK);
		gfx.outline(x0, y0, w, h, BORDER_MUTED);
		recordQaHudRect("hull_mobility", x0, y0, w, h);

		Map<String, ModuleStatusEntry> modMap = indexModules(curr.moduleHealth());
		int flags = curr.flags();
		int crewMask = curr.crewAliveMask();

		// Top-down vehicle silhouette (left half of bottom-left panel)
		int sx = x0 + 8;
		int sy = y0 + 12;
		gfx.fill(sx + 4, sy + 6, sx + 32, sy + 58, 0xFF1D2429);
		gfx.outline(sx + 4, sy + 6, 28, 52, 0xFF60707B);
		// Left & right tracks
		int trackColor = (flags & Sector0Flags.FLAG_TRANSMISSION_DISABLED) != 0 ? COLOR_WARN : 0xFF4C5963;
		gfx.fill(sx, sy + 4, sx + 3, sy + 60, trackColor);
		gfx.fill(sx + 33, sy + 4, sx + 36, sy + 60, trackColor);

		// Hull modules
		int engineColor = moduleColor(modMap.get("engine"), (flags & Sector0Flags.FLAG_ENGINE_DISABLED) != 0);
		int transColor = moduleColor(modMap.get("transmission"), (flags & Sector0Flags.FLAG_TRANSMISSION_DISABLED) != 0);
		int fuelColor = worstFuelColor(curr.moduleHealth());
		int hullAmmoColor = moduleColor(modMap.get("hull_ammo"), false);

		gfx.fill(sx + 10, sy + 40, sx + 26, sy + 50, engineColor);
		gfx.fill(sx + 12, sy + 51, sx + 24, sy + 56, transColor);
		gfx.fill(sx + 5, sy + 14, sx + 8, sy + 36, fuelColor);
		gfx.fill(sx + 28, sy + 14, sx + 31, sy + 36, fuelColor);
		gfx.fill(sx + 22, sy + 28, sx + 27, sy + 38, hullAmmoColor);

		// Turret silhouette + barrel
		gfx.fill(sx + 9, sy + 14, sx + 27, sy + 37, 0x882A353D);
		gfx.outline(sx + 9, sy + 14, 18, 23, 0xFF98AAB6);
		gfx.fill(sx + 17, sy - 6, sx + 19, sy + 15, 0xFF98AAB6);

		int breechColor = moduleColor(modMap.get("breech"), (flags & Sector0Flags.FLAG_BREECH_DISABLED) != 0);
		int ringColor = moduleColor(
			modMap.getOrDefault("turret_ring", modMap.get("turret_drive")),
			(flags & Sector0Flags.FLAG_TURRET_RING_DISABLED) != 0
		);
		int bustleColor = moduleColor(modMap.get("bustle_ammo"), (flags & Sector0Flags.FLAG_BLOWOUT_VENTING) != 0);
		gfx.fill(sx + 15, sy + 15, sx + 21, sy + 22, breechColor);
		gfx.fill(sx + 13, sy + 23, sx + 23, sy + 26, ringColor);
		gfx.fill(sx + 11, sy + 29, sx + 25, sy + 35, bustleColor);

		// Crew pips: D (hull front), G (turret right), C (turret rear-right), L (turret left)
		drawCrewPip(gfx, sx + 16, sy + 8, crewColor(crewMask, Sector0Flags.CREW_DRIVER, modMap.get("driver")));
		drawCrewPip(gfx, sx + 22, sy + 16, crewColor(crewMask, Sector0Flags.CREW_GUNNER, modMap.get("gunner")));
		drawCrewPip(gfx, sx + 22, sy + 23, crewColor(crewMask, Sector0Flags.CREW_COMMANDER, modMap.get("commander")));
		drawCrewPip(gfx, sx + 10, sy + 18, crewColor(crewMask, Sector0Flags.CREW_LOADER, modMap.get("loader")));

		if ((flags & Sector0Flags.FLAG_FIRE_ACTIVE) != 0) {
			gfx.text(font, "FIRE", sx + 4, y0 + 2, COLOR_ALERT);
		} else if ((flags & Sector0Flags.FLAG_BLOWOUT_VENTING) != 0) {
			gfx.text(font, "VENT", sx + 4, y0 + 2, COLOR_WARN);
		}

		// Right half: speed km/h + gear + RPM + alive crew count
		int rx = x0 + 50;
		float[] vel = curr.vel();
		int kmh = Math.round((float) Math.hypot(vel[0], vel[2]) * 3.6f);
		gfx.text(font, kmh + " KM/H", rx, y0 + 8, TEXT_BRIGHT);
		gfx.text(font, "GEAR " + formatGear(curr.gear()), rx, y0 + 22, COLOR_CYAN);
		gfx.text(font, Math.round(curr.engineRpm()) + " RPM", rx, y0 + 36, TEXT_DIM);

		int aliveCount = Integer.bitCount(crewMask & 0xF);
		int crewTxtColor = aliveCount >= 3 ? COLOR_READY : (aliveCount >= 2 ? COLOR_WARN : COLOR_ALERT);
		gfx.text(font, "CREW " + aliveCount + "/4", rx, y0 + 54, crewTxtColor);
	}

	private static void renderWeaponsAndSystems(
		GuiGraphicsExtractor gfx,
		Font font,
		VehicleSpec spec,
		SeatDef seatDef,
		WeaponDef activeWeapon,
		VehicleState curr,
		OpticsState optics,
		VehicleInputController controller,
		int screenW,
		int screenH
	) {
		int w = 114;
		int h = 84;
		int x0 = screenW - w - 6;
		int y0 = screenH - 90;
		gfx.fill(x0, y0, x0 + w, y0 + h, BG_DARK);
		gfx.outline(x0, y0, w, h, BORDER_MUTED);
		recordQaHudRect("weapons_systems", x0, y0, w, h);

		int tx = x0 + 5;
		String seatLabel = formatSeatLabel(seatDef);
		gfx.text(font, seatLabel, tx, y0 + 5, COLOR_CYAN);

		int slot = Math.clamp(curr.selectedAmmoSlot(), 0, 2);
		ShellDef shell = resolveActiveShell(spec, activeWeapon, slot);
		String shellLabel = shell != null ? shortenShellName(shell.id()) : "M829A4";
		gfx.text(font, (slot + 1) + ":" + shellLabel, tx, y0 + 16, TEXT_BRIGHT);

		int totalAmmo = curr.bustleAmmoCount() + curr.hullAmmoCount();
		int ammoColor = totalAmmo == 0 ? COLOR_ALERT : (curr.bustleAmmoCount() <= 4 ? COLOR_WARN : TEXT_BRIGHT);
		gfx.text(font, "B:" + curr.bustleAmmoCount() + " H:" + curr.hullAmmoCount(), tx, y0 + 27, ammoColor);

		// Reload progress bar + crew-swap countdown
		int barX = tx;
		int barY = y0 + 38;
		int barW = w - 10;
		gfx.fill(barX, barY, barX + barW, barY + 8, 0xFF1A2026);
		int flags = curr.flags();
		if (curr.crewSwapTimerS().isPresent()) {
			gfx.text(font, String.format(Locale.ROOT, "SWAP %.1fs", curr.crewSwapTimerS().get()), barX + 2, barY, COLOR_WARN);
		} else if ((flags & Sector0Flags.FLAG_BREECH_DISABLED) != 0) {
			gfx.text(font, "BREECH DMG", barX + 2, barY, COLOR_ALERT);
		} else {
			float prog = Math.clamp(curr.reloadProgress(), 0.0f, 1.0f);
			int fillW = Math.round(barW * prog);
			boolean ready = prog >= 0.999f;
			if (fillW > 0) {
				gfx.fill(barX, barY, barX + fillW, barY + 8, ready ? 0xFF287A38 : 0xFF8C6E1E);
			}
			String reloadTxt = ready ? "READY" : Math.round(prog * 100.0f) + "%";
			gfx.text(font, reloadTxt, barX + 2, barY, ready ? COLOR_READY : COLOR_WARN);
		}

		// System flags: STAB/LIGHTS/FPE/SMOKE/FLIR/NVG/LRF/FIRE/BLOWOUT
		boolean stab = (flags & Sector0Flags.FLAG_STABILIZER) != 0;
		boolean lights = (flags & Sector0Flags.FLAG_HEADLIGHTS) != 0;
		boolean flir = optics.isFlirActive();
		boolean nvg = optics.isNvgActive();
		boolean lrf = curr.lrfDistanceM().isPresent();
		boolean fire = (flags & Sector0Flags.FLAG_FIRE_ACTIVE) != 0;
		boolean blowout = (flags & Sector0Flags.FLAG_BLOWOUT_VENTING) != 0;

		int fy1 = y0 + 50;
		int fy2 = y0 + 61;
		int fy3 = y0 + 72;
		int cx = tx;
		cx = drawFlagChip(gfx, font, cx, fy1, "STAB", stab ? COLOR_READY : TEXT_DIM);
		cx = drawFlagChip(gfx, font, cx, fy1, "LIGHTS", lights ? COLOR_WARN : TEXT_DIM);
		drawFlagChip(gfx, font, cx, fy1, "FPE:" + curr.fpeCharges(), curr.fpeCharges() > 0 ? TEXT_BRIGHT : COLOR_ALERT);

		cx = tx;
		cx = drawFlagChip(gfx, font, cx, fy2, "SMOKE:" + curr.smokeCharges(), curr.smokeCharges() > 0 ? TEXT_BRIGHT : TEXT_DIM);
		drawFlagChip(gfx, font, cx, fy2, "LRF", lrf ? COLOR_CYAN : TEXT_DIM);

		cx = tx;
		cx = drawFlagChip(gfx, font, cx, fy3, "FLIR", flir ? COLOR_CYAN : TEXT_DIM);
		cx = drawFlagChip(gfx, font, cx, fy3, "NVG", nvg ? COLOR_READY : TEXT_DIM);
		if (fire) {
			drawFlagChip(gfx, font, cx, fy3, "FIRE", COLOR_ALERT);
		} else if (blowout) {
			drawFlagChip(gfx, font, cx, fy3, "BLOWOUT", COLOR_WARN);
		} else {
			drawFlagChip(gfx, font, cx, fy3, "FIRE", TEXT_DIM);
		}
	}

	private static void renderXRayHitcam(
		GuiGraphicsExtractor gfx,
		Font font,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		ActiveXRayHit active,
		int screenW
	) {
		final VehicleAssets va;
		try {
			va = assets.get(active.hit().targetSpecId());
		} catch (RuntimeException ex) {
			return;
		}
		List<ModuleStatusEntry> targetHealth = worldState.vehicle(active.hit().targetVehicleId())
			.map(v -> v.currState().moduleHealth())
			.orElse(List.of());

		ProjectedXRay proj = XRayProjection.project(
			active.hit(),
			va.spec(),
			va.geo(),
			targetHealth,
			XRayProjection.DEFAULT_WIDTH,
			XRayProjection.DEFAULT_HEIGHT,
			active.ageSeconds()
		).orElse(null);
		if (proj == null || proj.alpha() <= 0.01f) {
			return;
		}

		float alpha = proj.alpha();
		int w = proj.width();
		int h = proj.height();
		int x0 = screenW - w - 6;
		int y0 = 6;
		int boxY = y0 + 11;
		int totalH = 11 + h + 20;

		gfx.fill(x0, y0, x0 + w, y0 + totalH, withAlpha(0xC80B1014, alpha));
		gfx.outline(x0, y0, w, totalH, withAlpha(0xFF465864, alpha));
		recordQaHudRect("xray_hitcam", x0, y0, w, totalH);

		String hdr = proj.shellId().toUpperCase(Locale.ROOT);
		gfx.text(font, hdr, x0 + 4, y0 + 2, withAlpha(TEXT_BRIGHT, alpha));

		int hullColor = withAlpha(0xFF6B7B86, alpha);
		int turretColor = withAlpha(0xFFA2B5C2, alpha);
		for (ProjectedSegment seg : proj.hullOutline()) {
			drawLine(gfx, x0 + seg.x0(), boxY + seg.y0(), x0 + seg.x1(), boxY + seg.y1(), hullColor);
		}
		for (ProjectedSegment seg : proj.turretOutline()) {
			drawLine(gfx, x0 + seg.x0(), boxY + seg.y0(), x0 + seg.x1(), boxY + seg.y1(), turretColor);
		}

		for (ProjectedModule mod : proj.modules()) {
			int mx0 = x0 + Math.round(mod.centerX() - mod.halfW());
			int my0 = boxY + Math.round(mod.centerY() - mod.halfH());
			int mx1 = x0 + Math.round(mod.centerX() + mod.halfW());
			int my1 = boxY + Math.round(mod.centerY() + mod.halfH());
			float modAlpha = mod.damagedByHit() ? alpha : alpha * 0.55f;
			gfx.fill(mx0, my0, Math.max(mx0 + 2, mx1), Math.max(my0 + 2, my1), withAlpha(mod.colorArgb(), modAlpha));
			if (mod.damagedByHit()) {
				gfx.outline(mx0, my0, Math.max(2, mx1 - mx0), Math.max(2, my1 - my0), withAlpha(0xFFFFFFFF, alpha));
			}
		}

		int spallColor = withAlpha(0xFFFF8822, alpha);
		for (ProjectedSegment ray : proj.spallRays()) {
			drawLine(gfx, x0 + ray.x0(), boxY + ray.y0(), x0 + ray.x1(), boxY + ray.y1(), spallColor);
		}

		int pathColor = withAlpha(0xFF42F5FF, alpha);
		List<float[]> pts = proj.pathPoints();
		for (int i = 1; i < pts.size(); i++) {
			float[] a = pts.get(i - 1);
			float[] b = pts.get(i);
			drawLine(gfx, x0 + a[0], boxY + a[1], x0 + b[0], boxY + b[1], pathColor);
		}

		int ex = x0 + Math.round(proj.entryPoint()[0]);
		int ey = boxY + Math.round(proj.entryPoint()[1]);
		gfx.fill(ex - 1, ey - 1, ex + 2, ey + 2, withAlpha(0xFFFFE044, alpha));

		int footerY = boxY + h + 1;
		String armPen = String.format(Locale.ROOT, "ARM %.0f / PEN %.0fmm", proj.effectiveArmorMm(), proj.penetrationMm());
		gfx.text(font, armPen, x0 + 4, footerY, withAlpha(TEXT_DIM, alpha));

		String outcome = proj.targetKnockedOut() ? "TARGET DESTROYED" : formatImpactOutcome(proj.impactKind());
		int outcomeColor = proj.targetKnockedOut()
			? COLOR_ALERT
			: (proj.impactKind() == ImpactKind.RICOCHET || proj.impactKind() == ImpactKind.NON_PENETRATION
				? COLOR_WARN
				: COLOR_READY);
		gfx.text(font, outcome, x0 + 4, footerY + 10, withAlpha(outcomeColor, alpha));
	}

	private static void renderMedicalHud(
		GuiGraphicsExtractor gfx,
		Font font,
		MedicalState med,
		int screenW,
		int screenH
	) {
		boolean downed = med.lifeState() == LifeStateKind.DOWNED;
		boolean dead = med.lifeState() == LifeStateKind.DEAD;
		boolean anyBleeding = false;
		boolean anyFracture = false;
		boolean anyDmg = false;

		EnumMap<BodyZone, ZoneHealthEntry> zones = new EnumMap<>(BodyZone.class);
		for (ZoneHealthEntry z : med.zones()) {
			zones.put(z.zone(), z);
			if (z.bleeding()) {
				anyBleeding = true;
			}
			if (z.fractured()) {
				anyFracture = true;
			}
			if (z.hp() < z.maxHp() - 0.5f) {
				anyDmg = true;
			}
		}

		if (!downed && !dead && !anyBleeding && !anyFracture && !anyDmg) {
			return;
		}

		// Top-left 7-zone Tarkov body diagram
		int x0 = 6;
		int y0 = 6;
		int w = 86;
		int h = 84;
		gfx.fill(x0, y0, x0 + w, y0 + h, BG_DARK);
		gfx.outline(x0, y0, w, h, downed || dead ? COLOR_ALERT : BORDER_MUTED);
		recordQaHudRect("medical", x0, y0, w, h);

		drawZoneBox(gfx, zones.get(BodyZone.HEAD), x0 + 22, y0 + 7, 10, 10);
		drawZoneBox(gfx, zones.get(BodyZone.THORAX), x0 + 19, y0 + 19, 16, 15);
		drawZoneBox(gfx, zones.get(BodyZone.STOMACH), x0 + 20, y0 + 36, 14, 12);
		drawZoneBox(gfx, zones.get(BodyZone.RIGHT_ARM), x0 + 10, y0 + 19, 7, 22);
		drawZoneBox(gfx, zones.get(BodyZone.LEFT_ARM), x0 + 37, y0 + 19, 7, 22);
		drawZoneBox(gfx, zones.get(BodyZone.RIGHT_LEG), x0 + 19, y0 + 50, 7, 24);
		drawZoneBox(gfx, zones.get(BodyZone.LEFT_LEG), x0 + 28, y0 + 50, 7, 24);

		int tx = x0 + 49;
		gfx.text(font, "MED", tx, y0 + 6, TEXT_BRIGHT);
		if (anyBleeding) {
			gfx.text(font, "BLD", tx, y0 + 18, COLOR_ALERT);
		}
		if (anyFracture) {
			gfx.text(font, "FRC", tx, y0 + 29, COLOR_WARN);
		}
		int spdPct = Math.round(Math.clamp(med.movementSpeedMult(), 0.0f, 1.5f) * 100.0f);
		gfx.text(font, spdPct + "%", tx, y0 + 42, spdPct < 70 ? COLOR_WARN : TEXT_DIM);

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

	private static void drawZoneBox(
		GuiGraphicsExtractor gfx,
		ZoneHealthEntry entry,
		int x,
		int y,
		int w,
		int h
	) {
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

	private static void drawFilledDisc(
		GuiGraphicsExtractor gfx,
		int cx,
		int cy,
		int radius,
		int screenW,
		int screenH,
		int coreColor,
		int rimColor
	) {
		if (radius <= 0 || screenW <= 0 || screenH <= 0) {
			return;
		}
		long maxCornerDx = Math.max(Math.abs((long) cx), Math.abs((long) screenW - cx));
		long maxCornerDy = Math.max(Math.abs((long) cy), Math.abs((long) screenH - cy));
		long maxCornerDistSq = maxCornerDx * maxCornerDx + maxCornerDy * maxCornerDy;
		long coreR = Math.round(radius * 0.82f);
		long coreRSq = coreR * coreR;
		if (maxCornerDistSq <= coreRSq) {
			gfx.fill(0, 0, screenW, screenH, coreColor);
			return;
		}

		int step = Math.max(1, radius / 32);
		long rSq = (long) radius * radius;
		long minDy = Math.max(-(long) radius, -(long) cy);
		long maxDy = Math.min((long) radius, (long) screenH - cy - 1L);

		for (long dy = minDy; dy <= maxDy; dy += step) {
			int y0 = (int) Math.clamp((long) cy + dy, 0L, (long) screenH);
			int y1 = (int) Math.clamp((long) cy + dy + step, 0L, (long) screenH);
			if (y1 <= y0) {
				continue;
			}
			long rem = rSq - dy * dy;
			if (rem <= 0L) {
				continue;
			}
			long dx = Math.round(Math.sqrt((double) rem));
			int lx0 = (int) Math.clamp((long) cx - dx, 0L, (long) screenW);
			int lx1 = (int) Math.clamp((long) cx + dx + 1L, 0L, (long) screenW);
			if (lx1 <= lx0) {
				continue;
			}
			long coreRem = coreRSq - dy * dy;
			if (coreRem > 0L) {
				long cdx = Math.round(Math.sqrt((double) coreRem));
				int cx0 = (int) Math.clamp((long) cx - cdx, 0L, (long) screenW);
				int cx1 = (int) Math.clamp((long) cx + cdx + 1L, 0L, (long) screenW);
				if (lx0 < cx0) {
					gfx.fill(lx0, y0, cx0, y1, rimColor);
				}
				if (cx1 > cx0) {
					gfx.fill(cx0, y0, cx1, y1, coreColor);
				}
				if (lx1 > cx1) {
					gfx.fill(cx1, y0, lx1, y1, rimColor);
				}
			} else {
				gfx.fill(lx0, y0, lx1, y1, rimColor);
			}
		}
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

	private static void drawAimRing(GuiGraphicsExtractor gfx, int cx, int cy, int r, int color) {
		int seg = 3;
		gfx.horizontalLine(cx - r, cx - r + seg, cy - r, color);
		gfx.horizontalLine(cx + r - seg, cx + r, cy - r, color);
		gfx.horizontalLine(cx - r, cx - r + seg, cy + r, color);
		gfx.horizontalLine(cx + r - seg, cx + r, cy + r, color);
		gfx.verticalLine(cx - r, cy - r, cy - r + seg, color);
		gfx.verticalLine(cx + r, cy - r, cy - r + seg, color);
		gfx.verticalLine(cx - r, cy + r - seg, cy + r, color);
		gfx.verticalLine(cx + r, cy + r - seg, cy + r, color);
	}

	private static void drawLine(GuiGraphicsExtractor gfx, float fx0, float fy0, float fx1, float fy1, int color) {
		int x0 = Math.round(fx0);
		int y0 = Math.round(fy0);
		int x1 = Math.round(fx1);
		int y1 = Math.round(fy1);
		int dx = Math.abs(x1 - x0);
		int dy = Math.abs(y1 - y0);
		int sx = x0 < x1 ? 1 : -1;
		int sy = y0 < y1 ? 1 : -1;
		int err = dx - dy;

		while (true) {
			gfx.fill(x0, y0, x0 + 1, y0 + 1, color);
			if (x0 == x1 && y0 == y1) {
				break;
			}
			int e2 = 2 * err;
			if (e2 > -dy) {
				err -= dy;
				x0 += sx;
			}
			if (e2 < dx) {
				err += dx;
				y0 += sy;
			}
		}
	}

	private static int drawFlagChip(GuiGraphicsExtractor gfx, Font font, int x, int y, String label, int color) {
		gfx.text(font, label, x, y, color);
		return x + font.width(label) + 4;
	}

	private static void drawCrewPip(GuiGraphicsExtractor gfx, int x, int y, int color) {
		gfx.fill(x, y, x + 4, y + 4, color);
	}

	private static Map<String, ModuleStatusEntry> indexModules(List<ModuleStatusEntry> entries) {
		Map<String, ModuleStatusEntry> map = new HashMap<>(entries.size());
		for (ModuleStatusEntry e : entries) {
			map.put(e.id(), e);
		}
		return map;
	}

	private static int moduleColor(ModuleStatusEntry entry, boolean disabledFlag) {
		if (disabledFlag) {
			return XRayProjection.moduleColorArgb(0.0f, true);
		}
		if (entry == null) {
			return XRayProjection.moduleColorArgb(1.0f, false);
		}
		return XRayProjection.moduleColorArgb(entry.hpRatio(), entry.destroyed());
	}

	private static int worstFuelColor(List<ModuleStatusEntry> entries) {
		float minRatio = 1.0f;
		boolean anyDestroyed = false;
		for (ModuleStatusEntry e : entries) {
			if (e.id().startsWith("fuel_tank")) {
				minRatio = Math.min(minRatio, e.hpRatio());
				anyDestroyed |= e.destroyed();
			}
		}
		return XRayProjection.moduleColorArgb(minRatio, anyDestroyed);
	}

	private static int crewColor(int aliveMask, int bit, ModuleStatusEntry modEntry) {
		if ((aliveMask & bit) == 0) {
			return XRayProjection.moduleColorArgb(0.0f, true);
		}
		return modEntry == null
			? XRayProjection.moduleColorArgb(1.0f, false)
			: XRayProjection.moduleColorArgb(modEntry.hpRatio(), modEntry.destroyed());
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

	private static String shortenShellName(String shellId) {
		return switch (shellId) {
			case "m829a4" -> "M829A4 APFSDS";
			case "m830a1" -> "M830A1 HEAT";
			case "m908_he" -> "M908 HE-OR";
			case "127x99_m33" -> "12.7mm M8";
			default -> shellId.toUpperCase(Locale.ROOT);
		};
	}

	private static String formatSeatLabel(SeatDef seatDef) {
		if (seatDef == null) {
			return "CREW";
		}
		return switch (seatDef.role()) {
			case DRIVER_MAIN -> "DRIVER / GUN";
			case RCWS_MG -> "RCWS CROWS";
			case GUNNER_OVERRIDE -> "GUNNER";
			case COMMANDER_SIGHT -> "COMMANDER";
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

	private static String formatImpactOutcome(ImpactKind kind) {
		return switch (kind) {
			case PENETRATION -> "PENETRATION";
			case RICOCHET -> "RICOCHET";
			case NON_PENETRATION -> "NON-PENETRATION";
			case BLOWOUT -> "AMMO BLOWOUT";
			case TURRET_TOSS -> "AMMO COOKOFF";
			case TERRAIN_BLAST -> "BLAST";
		};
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

	private static void recordQaHudRect(String name, int x, int y, int w, int h) {
		if (QaBridgeServer.isActive()) {
			QaBridgeServer.telemetry().recordHudRect(name, x, y, w, h);
		}
	}

	private static int withAlpha(int argb, float alphaScale) {
		int baseA = (argb >>> 24) & 0xFF;
		int a = Math.clamp(Math.round(baseA * Math.clamp(alphaScale, 0.0f, 1.0f)), 0, 255);
		return (a << 24) | (argb & 0x00FFFFFF);
	}
}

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
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.ActiveSmokeCloud;
import com.sector0.client.state.ClientWorldState.ActiveXRayHit;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.VehicleClientEntity;
import java.util.EnumMap;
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
import net.minecraft.resources.Identifier;
import net.minecraft.world.phys.Vec3;
import org.joml.Matrix4f;
import org.joml.Vector3f;

/**
 * Renders the Sector-0 War Thunder / Tarkov HUD overlay: dual aiming reticle, 1st-person optics
 * (ballistic stadia, LRF auto-drop tick, NVG/FLIR framing, FLIR-opaque smoke occlusion), tactical
 * vehicle status, top-right X-ray hitcam, and 7-zone Tarkov medical / downed crawl banner.
 */
public final class Sector0HudRenderer {
	private static final int PANEL_BG = 0xA80C1015;
	private static final int PANEL_BORDER = 0xCC3C4A58;
	private static final int TEXT_PRIMARY = 0xFFE8EEF2;
	private static final int TEXT_MUTED = 0xFF9AA8B4;
	private static final float[] STADIA_RANGES_M = {400.0f, 800.0f, 1200.0f, 1600.0f, 2000.0f};
	private static final String[] COMPASS_LABELS = {"N", "NE", "E", "SE", "S", "SW", "W", "NW"};

	private Sector0HudRenderer() {
	}

	public static void register(
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		OpticsState optics,
		VehicleInputController inputController
	) {
		Objects.requireNonNull(worldState, "worldState");
		Objects.requireNonNull(assets, "assets");
		Objects.requireNonNull(optics, "optics");
		Objects.requireNonNull(inputController, "inputController");
		HudElementRegistry.attachElementBefore(
			VanillaHudElements.CHAT,
			Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "hud"),
			gui -> render(gui, worldState, assets, optics, inputController)
		);
	}

	private static void render(
		GuiGraphicsExtractor gui,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		OpticsState optics,
		VehicleInputController inputController
	) {
		Minecraft mc = Minecraft.getInstance();
		if (mc.player == null || mc.level == null) {
			return;
		}
		int w = gui.guiWidth();
		int h = gui.guiHeight();
		if (w <= 0 || h <= 0) {
			return;
		}
		Font font = mc.font;
		Camera cam = mc.gameRenderer.mainCamera();
		boolean camReady = cam != null && cam.isInitialized();
		Matrix4f viewProj = camReady ? cam.getViewRotationProjectionMatrix(new Matrix4f()) : null;

		if (optics.isFlirActive() && camReady) {
			renderFlirSmokeOcclusion(gui, worldState, cam, viewProj, w, h);
		}

		SeatBinding seat = worldState.localSeat().orElse(null);
		if (seat != null) {
			VehicleClientEntity vehicle = worldState.vehicle(seat.vehicleId()).orElse(null);
			if (vehicle != null && !vehicle.isKnockedOut()) {
				VehicleAssets va = safeAssets(assets, vehicle.specId());
				if (va != null) {
					renderVehicleHud(gui, font, mc, cam, viewProj, worldState, vehicle, va, seat, optics, inputController, w, h);
				}
			}
		}

		worldState.activeXRay().ifPresent(hit -> renderXRayHitcam(gui, font, worldState, assets, hit, w));
		worldState.localMedical(mc.player.getId()).ifPresent(med -> renderMedicalHud(gui, font, med, w, h));
	}

	private static void renderFlirSmokeOcclusion(
		GuiGraphicsExtractor gui,
		ClientWorldState worldState,
		Camera cam,
		Matrix4f viewProj,
		int w,
		int h
	) {
		Vec3 camPos = cam.position();
		float fovDeg = Math.clamp(cam.getFov(), 5.0f, 170.0f);
		float focalY = (h * 0.5f) / (float) Math.tan(Math.toRadians(fovDeg * 0.5));
		for (ActiveSmokeCloud cloud : worldState.smokeClouds()) {
			if (!cloud.blocksThermal()) {
				continue;
			}
			double[] c = cloud.center();
			Vector3f rel = new Vector3f((float) (c[0] - camPos.x), (float) (c[1] - camPos.y), (float) (c[2] - camPos.z));
			float dist = rel.length();
			if (dist <= cloud.radiusM() + 0.5f) {
				gui.fill(0, 0, w, h, 0xF2DCDCDC);
				return;
			}
			var proj = BallisticReticleMath.projectWorldToScreen(rel, viewProj, w, h);
			if (proj.isEmpty()) {
				continue;
			}
			int sx = Math.round(proj.get()[0]);
			int sy = Math.round(proj.get()[1]);
			int radPx = Math.max(10, Math.round((cloud.radiusM() / dist) * focalY));
			fillDisc(gui, sx, sy, radPx, 0xDEBFC2C4);
			fillDisc(gui, sx, sy, Math.round(radPx * 0.78f), 0xF5E2E4E6);
		}
	}

	private static void renderVehicleHud(
		GuiGraphicsExtractor gui,
		Font font,
		Minecraft mc,
		Camera cam,
		Matrix4f viewProj,
		ClientWorldState worldState,
		VehicleClientEntity vehicle,
		VehicleAssets va,
		SeatBinding seat,
		OpticsState optics,
		VehicleInputController inputController,
		int w,
		int h
	) {
		VehicleSpec spec = va.spec();
		VehicleState state = vehicle.currState();
		SeatDef seatDef = spec.findSeat(seat.seatId()).orElse(null);
		OpticDef optic = seatDef != null && seatDef.opticId() != null ? spec.findOptic(seatDef.opticId()).orElse(null) : null;
		WeaponDef activeWeapon = resolveActiveWeapon(spec, seatDef);
		ShellDef selectedShell = resolveSelectedShell(spec, activeWeapon, state.selectedAmmoSlot());

		InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePose(vehicle, va, System.currentTimeMillis());
		int[] barrelPx = projectBarrelReticle(cam, viewProj, interp, activeWeapon, w, h);

		if (optics.firstPersonOptics()) {
			renderOpticsOverlay(gui, font, cam, optics, optic, state, selectedShell, barrelPx, w, h);
		} else {
			renderThirdPersonReticle(gui, barrelPx, w, h);
		}

		float headingDeg = cam != null && cam.isInitialized()
			? Math.floorMod(Math.round(cam.yaw() + 180.0f), 360)
			: Math.floorMod(Math.round((float) Math.toDegrees(state.yawRad() + state.turretYawRad())), 360);
		renderCompassBar(gui, font, headingDeg, w);
		renderDamagePanel(gui, font, spec, state, seat.seatId(), h);
		renderAmmoAndSystemsPanel(gui, font, spec, state, activeWeapon, selectedShell, optics, optic, inputController, w, h);
	}

	private static void renderThirdPersonReticle(GuiGraphicsExtractor gui, int[] barrelPx, int w, int h) {
		int cx = w / 2;
		int cy = h / 2;
		drawCircleApprox(gui, cx, cy, 10, 0xB8FFFFFF);
		gui.fill(cx - 1, cy - 1, cx + 2, cy + 2, 0xCCFFFFFF);
		if (barrelPx != null) {
			int bx = barrelPx[0];
			int by = barrelPx[1];
			boolean aligned = Math.hypot(bx - cx, by - cy) <= 7.0;
			int col = aligned ? 0xE652FF78 : 0xE6FFB02E;
			hLine(gui, bx - 7, bx - 2, by, col);
			hLine(gui, bx + 2, bx + 7, by, col);
			vLine(gui, bx, by - 7, by - 2, col);
			vLine(gui, bx, by + 2, by + 7, col);
		}
	}

	private static void renderOpticsOverlay(
		GuiGraphicsExtractor gui,
		Font font,
		Camera cam,
		OpticsState optics,
		OpticDef optic,
		VehicleState state,
		ShellDef shell,
		int[] barrelPx,
		int w,
		int h
	) {
		int cx = w / 2;
		int cy = h / 2;
		boolean nvg = optics.isNvgActive();
		boolean flir = optics.isFlirActive();
		int reticleColor = nvg ? 0xE864FF88 : (flir ? 0xF0FFFFFF : 0xEB22FF66);

		if (nvg || flir) {
			int scanCol = nvg ? 0x1600FF55 : 0x12FFFFFF;
			for (int y = 0; y < h; y += 3) {
				gui.fill(0, y, w, y + 1, scanCol);
			}
			int frameCol = nvg ? 0xA8001A08 : 0x980A0C0E;
			int barW = Math.max(12, w / 16);
			int barH = Math.max(8, h / 18);
			gui.fill(0, 0, w, barH, frameCol);
			gui.fill(0, h - barH, w, h, frameCol);
			gui.fill(0, barH, barW, h - barH, frameCol);
			gui.fill(w - barW, barH, w, h - barH, frameCol);
		}

		int sightRadius = Math.max(48, Math.min(w, h) / 3);
		drawCircleApprox(gui, cx, cy, sightRadius, 0x90101418);
		hLine(gui, cx - sightRadius, cx - 8, cy, reticleColor);
		hLine(gui, cx + 8, cx + sightRadius, cy, reticleColor);
		vLine(gui, cx, cy - sightRadius / 2, cy - 8, reticleColor);
		vLine(gui, cx, cy + 8, cy + sightRadius, reticleColor);

		for (int i = 1; i <= 4; i++) {
			int dx = i * 18;
			vLine(gui, cx - dx, cy - 3, cy + 3, reticleColor);
			vLine(gui, cx + dx, cy - 3, cy + 3, reticleColor);
		}

		float fovDeg = cam != null ? Math.clamp(cam.getFov(), 1.0f, 170.0f) : 70.0f;
		float muzzleVel = shell != null ? shell.muzzleVelocityMps() : 1680.0f;
		float drag = shell != null ? shell.dragCoeff() : 0.00018f;
		for (float rangeM : STADIA_RANGES_M) {
			int dy = Math.round(BallisticReticleMath.dropPixels(rangeM, muzzleVel, drag, fovDeg, h));
			int tickY = cy + dy;
			if (tickY > cy + 4 && tickY < h - 20) {
				int halfTick = rangeM == 800.0f || rangeM == 1600.0f ? 8 : 5;
				hLine(gui, cx - halfTick, cx + halfTick, tickY, reticleColor);
				if (rangeM == 800.0f || rangeM == 1600.0f) {
					gui.text(font, String.valueOf((int) (rangeM / 100.0f)), cx + halfTick + 3, tickY - 4, reticleColor);
				}
			}
		}

		if (state.lrfDistanceM().isPresent()) {
			float lrfM = state.lrfDistanceM().get();
			int dropPy = Math.clamp(
				cy + Math.round(BallisticReticleMath.dropPixels(lrfM, muzzleVel, drag, fovDeg, h)),
				cy, h - 16
			);
			int lrfCol = flir ? 0xFF33E6FF : 0xFFFF3A3A;
			hLine(gui, cx - 10, cx + 10, dropPy, lrfCol);
			vLine(gui, cx, dropPy - 4, dropPy + 4, lrfCol);
		}

		if (barrelPx != null) {
			int bx = Math.clamp(barrelPx[0], 4, w - 4);
			int by = Math.clamp(barrelPx[1], 4, h - 4);
			drawRectOutline(gui, bx - 3, by - 3, bx + 3, by + 3, 0xCCFFE066);
		}

		String sensorTag = flir ? "FLIR" : (nvg ? "NVG" : "OPTIC");
		String zoomTag = String.format(Locale.ROOT, "%.1fx", optics.currentZoom(optic));
		String lrfTag = state.lrfDistanceM().isPresent()
			? String.format(Locale.ROOT, "LRF %dm", Math.round(state.lrfDistanceM().get()))
			: "LRF ---m";
		int infoX = cx + sightRadius + 10;
		if (infoX + 70 > w) {
			infoX = cx + 16;
		}
		gui.text(font, sensorTag + " " + zoomTag, infoX, cy - 12, reticleColor);
		gui.text(font, lrfTag, infoX, cy + 2, state.lrfDistanceM().isPresent() ? 0xFF5CE1FF : TEXT_MUTED);
	}

	private static void renderCompassBar(GuiGraphicsExtractor gui, Font font, float headingDeg, int w) {
		int barW = 220;
		int x0 = (w - barW) / 2;
		int y0 = 8;
		gui.fill(x0, y0, x0 + barW, y0 + 18, PANEL_BG);
		drawRectOutline(gui, x0, y0, x0 + barW, y0 + 18, PANEL_BORDER);

		float pxPerDeg = 1.6f;
		int cx = w / 2;
		for (int i = 0; i < 8; i++) {
			float deg = i * 45.0f;
			float delta = wrapDeg180(deg - headingDeg);
			if (Math.abs(delta) <= 62.0f) {
				int tx = cx + Math.round(delta * pxPerDeg);
				gui.centeredText(font, COMPASS_LABELS[i], tx, y0 + 5, i == 0 ? 0xFFFF6B57 : TEXT_PRIMARY);
			}
		}
		vLine(gui, cx, y0, y0 + 4, 0xFFFFD84D);
		gui.centeredText(font, String.format(Locale.ROOT, "%03d", Math.round(headingDeg) % 360), cx, y0 + 20, TEXT_PRIMARY);
	}

	private static void renderDamagePanel(
		GuiGraphicsExtractor gui,
		Font font,
		VehicleSpec spec,
		VehicleState state,
		String seatId,
		int h
	) {
		int x0 = 10;
		int y0 = h - 98;
		int panelW = 192;
		int panelH = 88;
		gui.fill(x0, y0, x0 + panelW, y0 + panelH, PANEL_BG);
		drawRectOutline(gui, x0, y0, x0 + panelW, y0 + panelH, PANEL_BORDER);

		// Miniature hull & turret silhouette with module color squares.
		int sx = x0 + 8;
		int sy = y0 + 8;
		drawRectOutline(gui, sx, sy + 6, sx + 48, sy + 72, 0xFF7B8B9A);
		drawRectOutline(gui, sx + 10, sy + 18, sx + 38, sy + 48, 0xFF9FB0C0);
		vLine(gui, sx + 24, sy, sy + 18, 0xFF9FB0C0);

		Map<String, ModuleStatusEntry> modMap = new java.util.HashMap<>();
		for (ModuleStatusEntry e : state.moduleHealth()) {
			modMap.put(e.id(), e);
		}
		drawModuleBox(gui, sx + 18, sy + 52, 12, 14, modMap.get("engine"));
		drawModuleBox(gui, sx + 19, sy + 67, 10, 4, modMap.get("transmission"));
		drawModuleBox(gui, sx + 20, sy + 20, 8, 8, modMap.get("breech"));
		drawModuleBox(gui, sx + 16, sy + 30, 16, 4, modMap.get("turret_ring"));
		drawModuleBox(gui, sx + 15, sy + 40, 18, 6, modMap.get("bustle_ammo"));

		// 4 crew status pips (D, G, L, C)
		int mask = state.crewAliveMask();
		int[] crewBits = {Sector0Flags.CREW_DRIVER, Sector0Flags.CREW_GUNNER, Sector0Flags.CREW_LOADER, Sector0Flags.CREW_COMMANDER};
		String[] crewCodes = {"D", "G", "L", "C"};
		for (int i = 0; i < 4; i++) {
			boolean alive = (mask & crewBits[i]) != 0;
			int px = x0 + 66 + i * 28;
			int py = y0 + 8;
			gui.fill(px, py, px + 22, py + 12, alive ? 0xAA2D8C44 : 0xAA962323);
			gui.centeredText(font, crewCodes[i], px + 11, py + 2, TEXT_PRIMARY);
		}

		float[] vel = state.vel();
		float speedKmh = (float) Math.hypot(vel[0], Math.hypot(vel[1], vel[2])) * 3.6f;
		String gearStr = state.gear() < 0 ? "R" + (-state.gear()) : (state.gear() == 0 ? "N" : "G" + state.gear());
		gui.text(font, String.format(Locale.ROOT, "%3d km/h  %s", Math.round(speedKmh), gearStr), x0 + 66, y0 + 28, TEXT_PRIMARY);
		gui.text(font, String.format(Locale.ROOT, "%4d RPM", Math.round(state.engineRpm())), x0 + 66, y0 + 42, TEXT_MUTED);
		gui.text(font, "SEAT: " + formatSeatLabel(seatId), x0 + 66, y0 + 58, 0xFF8CD3FF);
		gui.text(font, spec.displayName(), x0 + 66, y0 + 72, TEXT_MUTED);
	}

	private static void renderAmmoAndSystemsPanel(
		GuiGraphicsExtractor gui,
		Font font,
		VehicleSpec spec,
		VehicleState state,
		WeaponDef activeWeapon,
		ShellDef selectedShell,
		OpticsState optics,
		OpticDef optic,
		VehicleInputController inputController,
		int w,
		int h
	) {
		int panelW = 248;
		int panelH = 44;
		int x0 = (w - panelW) / 2;
		int y0 = h - 52;
		gui.fill(x0, y0, x0 + panelW, y0 + panelH, PANEL_BG);
		drawRectOutline(gui, x0, y0, x0 + panelW, y0 + panelH, PANEL_BORDER);

		String shellName = selectedShell != null ? selectedShell.displayName() : "MAIN";
		if (activeWeapon != null && activeWeapon.role() == WeaponRole.RCWS_MG) {
			shellName = activeWeapon.displayName();
		}
		gui.text(font, shellName, x0 + 6, y0 + 5, TEXT_PRIMARY);
		String ammoCountStr = "B:" + state.bustleAmmoCount() + " H:" + state.hullAmmoCount();
		gui.text(font, ammoCountStr, x0 + panelW - font.width(ammoCountStr) - 6, y0 + 5, 0xFFFFD866);

		int barX = x0 + 6;
		int barY = y0 + 18;
		int barW = panelW - 12;
		float reload = Math.clamp(state.reloadProgress(), 0.0f, 1.0f);
		gui.fill(barX, barY, barX + barW, barY + 6, 0xFF1D242B);
		gui.fill(barX, barY, barX + Math.round(barW * reload), barY + 6, reload >= 0.999f ? 0xFF45D15B : 0xFFE6A832);

		if (state.crewSwapTimerS().isPresent()) {
			String swap = String.format(Locale.ROOT, "CREW SWAP %.1fs", state.crewSwapTimerS().get());
			gui.text(font, swap, x0 + 6, y0 + 29, 0xFFFF6655);
		} else {
			int flags = state.flags();
			boolean stab = (flags & Sector0Flags.FLAG_STABILIZER) != 0 || inputController.isStabilizerOn();
			boolean lights = (flags & Sector0Flags.FLAG_HEADLIGHTS) != 0 || inputController.isHeadlightsOn();
			boolean lrf = optic == null || optic.hasLrf();
			int fx = x0 + 6;
			int fy = y0 + 29;
			fx = drawFlagBadge(gui, font, fx, fy, "STAB", stab ? 0xFF45D15B : TEXT_MUTED);
			fx = drawFlagBadge(gui, font, fx, fy, "LGT", lights ? 0xFFFFE066 : TEXT_MUTED);
			fx = drawFlagBadge(gui, font, fx, fy, "FPE:" + state.fpeCharges(), state.fpeCharges() > 0 ? TEXT_PRIMARY : 0xFFAA4444);
			fx = drawFlagBadge(gui, font, fx, fy, "SMK:" + state.smokeCharges(), state.smokeCharges() > 0 ? TEXT_PRIMARY : 0xFFAA4444);
			if (optics.isFlirActive()) {
				fx = drawFlagBadge(gui, font, fx, fy, "FLIR", 0xFF5CE1FF);
			} else if (optics.isNvgActive()) {
				fx = drawFlagBadge(gui, font, fx, fy, "NVG", 0xFF64FF88);
			}
			if (lrf && state.lrfDistanceM().isPresent()) {
				drawFlagBadge(gui, font, fx, fy, "LRF", 0xFF5CE1FF);
			}
		}

		int warnY = y0 - 14;
		if ((state.flags() & Sector0Flags.FLAG_FIRE_ACTIVE) != 0) {
			gui.centeredText(font, "! VEHICLE FIRE [F] FPE !", w / 2, warnY, 0xFFFF3A3A);
			warnY -= 12;
		}
		if ((state.flags() & Sector0Flags.FLAG_BLOWOUT_VENTING) != 0) {
			gui.centeredText(font, "! AMMO BLOWOUT VENTING !", w / 2, warnY, 0xFFFF9A2E);
		}
	}

	private static void renderXRayHitcam(
		GuiGraphicsExtractor gui,
		Font font,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		ActiveXRayHit active,
		int w
	) {
		VehicleAssets targetAssets = safeAssets(assets, active.hit().targetSpecId());
		if (targetAssets == null) {
			return;
		}
		List<ModuleStatusEntry> liveMods = worldState.vehicle(active.hit().targetVehicleId())
			.map(v -> v.currState().moduleHealth())
			.orElse(List.of());
		var projOpt = XRayProjection.project(
			active.hit(),
			targetAssets.spec(),
			targetAssets.geo(),
			liveMods,
			XRayProjection.DEFAULT_WIDTH,
			XRayProjection.DEFAULT_HEIGHT,
			active.ageSeconds()
		);
		if (projOpt.isEmpty()) {
			return;
		}
		ProjectedXRay xr = projOpt.get();
		int x0 = w - xr.width() - 12;
		int y0 = 10;
		int boxH = xr.height();
		float a = xr.alpha();

		gui.fill(x0, y0, x0 + xr.width(), y0 + boxH + 28, withAlpha(0xB80A0E14, a));
		drawRectOutline(gui, x0, y0, x0 + xr.width(), y0 + boxH + 28, withAlpha(PANEL_BORDER, a));

		int hullCol = withAlpha(0x995B6E7E, a);
		for (ProjectedSegment seg : xr.hullOutline()) {
			drawLine(gui, x0 + Math.round(seg.x0()), y0 + Math.round(seg.y0()), x0 + Math.round(seg.x1()), y0 + Math.round(seg.y1()), hullCol);
		}
		int turretCol = withAlpha(0xCC9CB2C4, a);
		for (ProjectedSegment seg : xr.turretOutline()) {
			drawLine(gui, x0 + Math.round(seg.x0()), y0 + Math.round(seg.y0()), x0 + Math.round(seg.x1()), y0 + Math.round(seg.y1()), turretCol);
		}
		for (ProjectedModule mod : xr.modules()) {
			int mx1 = x0 + Math.round(mod.centerX() - mod.halfW());
			int my1 = y0 + Math.round(mod.centerY() - mod.halfH());
			int mx2 = x0 + Math.round(mod.centerX() + mod.halfW());
			int my2 = y0 + Math.round(mod.centerY() + mod.halfH());
			gui.fill(mx1, my1, Math.max(mx1 + 1, mx2), Math.max(my1 + 1, my2), withAlpha(mod.colorArgb(), a * (mod.damagedByHit() ? 0.95f : 0.45f)));
		}
		int spallCol = withAlpha(0xFFFFB238, a);
		for (ProjectedSegment ray : xr.spallRays()) {
			drawLine(gui, x0 + Math.round(ray.x0()), y0 + Math.round(ray.y0()), x0 + Math.round(ray.x1()), y0 + Math.round(ray.y1()), spallCol);
		}
		List<float[]> path = xr.pathPoints();
		int pathCol = withAlpha(0xFFFF4028, a);
		for (int i = 1; i < path.size(); i++) {
			float[] p0 = path.get(i - 1);
			float[] p1 = path.get(i);
			drawLine(gui, x0 + Math.round(p0[0]), y0 + Math.round(p0[1]), x0 + Math.round(p1[0]), y0 + Math.round(p1[1]), pathCol);
		}
		int ex = x0 + Math.round(xr.entryPoint()[0]);
		int ey = y0 + Math.round(xr.entryPoint()[1]);
		gui.fill(ex - 2, ey - 2, ex + 2, ey + 2, withAlpha(0xFFFFF05A, a));

		String outcome = xr.targetKnockedOut() ? "TARGET DESTROYED" : formatImpactKind(xr.impactKind());
		int outcomeCol = withAlpha(xr.targetKnockedOut() || xr.impactKind() == ImpactKind.PENETRATION ? 0xFFFF6644 : 0xFFCCCCCC, a);
		gui.text(font, outcome, x0 + 5, y0 + boxH + 4, outcomeCol);
		String penLine = String.format(Locale.ROOT, "%d / %d mm", Math.round(xr.penetrationMm()), Math.round(xr.effectiveArmorMm()));
		gui.text(font, penLine, x0 + 5, y0 + boxH + 15, withAlpha(TEXT_MUTED, a));
	}

	private static void renderMedicalHud(
		GuiGraphicsExtractor gui,
		Font font,
		MedicalState med,
		int w,
		int h
	) {
		boolean anyInjury = med.lifeState() != LifeStateKind.ALIVE;
		Map<BodyZone, ZoneHealthEntry> zones = new EnumMap<>(BodyZone.class);
		for (ZoneHealthEntry z : med.zones()) {
			zones.put(z.zone(), z);
			if (z.hp() < z.maxHp() - 0.1f || z.fractured() || z.bleeding()) {
				anyInjury = true;
			}
		}

		if (anyInjury) {
			int x0 = 10;
			int y0 = 10;
			gui.fill(x0, y0, x0 + 74, y0 + 92, PANEL_BG);
			drawRectOutline(gui, x0, y0, x0 + 74, y0 + 92, PANEL_BORDER);
			drawZoneBox(gui, font, x0 + 28, y0 + 6, 18, 14, "HD", zones.get(BodyZone.HEAD));
			drawZoneBox(gui, font, x0 + 24, y0 + 22, 26, 20, "TH", zones.get(BodyZone.THORAX));
			drawZoneBox(gui, font, x0 + 25, y0 + 44, 24, 16, "ST", zones.get(BodyZone.STOMACH));
			drawZoneBox(gui, font, x0 + 8, y0 + 23, 14, 30, "LA", zones.get(BodyZone.LEFT_ARM));
			drawZoneBox(gui, font, x0 + 52, y0 + 23, 14, 30, "RA", zones.get(BodyZone.RIGHT_ARM));
			drawZoneBox(gui, font, x0 + 22, y0 + 62, 13, 24, "LL", zones.get(BodyZone.LEFT_LEG));
			drawZoneBox(gui, font, x0 + 39, y0 + 62, 13, 24, "RL", zones.get(BodyZone.RIGHT_LEG));
		}

		if (med.lifeState() == LifeStateKind.DOWNED) {
			String banner = String.format(Locale.ROOT, "DOWNED - CRAWL TO COVER | BLEEDOUT: %.1fs", med.bleedoutS());
			int bw = font.width(banner) + 16;
			int bx = (w - bw) / 2;
			int by = h / 2 - 54;
			gui.fill(bx, by, bx + bw, by + 16, 0xCC5A0D0D);
			drawRectOutline(gui, bx, by, bx + bw, by + 16, 0xFFFF4A4A);
			gui.centeredText(font, banner, w / 2, by + 4, 0xFFFFE5E5);
		} else if (med.lifeState() == LifeStateKind.DEAD) {
			gui.centeredText(font, "KIA", w / 2, h / 2 - 50, 0xFFFF3A3A);
		}
	}

	private static void drawZoneBox(
		GuiGraphicsExtractor gui,
		Font font,
		int x,
		int y,
		int bw,
		int bh,
		String tag,
		ZoneHealthEntry entry
	) {
		int col = 0xCC45D15B;
		if (entry != null) {
			if (entry.hp() <= 0.0f) {
				col = 0xCC222222;
			} else {
				float ratio = entry.maxHp() > 0.0f ? entry.hp() / entry.maxHp() : 1.0f;
				col = withAlpha(XRayProjection.moduleColorArgb(ratio, false), 0.85f);
			}
		}
		gui.fill(x, y, x + bw, y + bh, col);
		if (entry != null && (entry.bleeding() || entry.fractured())) {
			drawRectOutline(gui, x, y, x + bw, y + bh, entry.bleeding() ? 0xFFFF2A2A : 0xFFFFB830);
		}
		if (bw >= 16) {
			gui.centeredText(font, tag, x + bw / 2, y + Math.max(1, (bh - 8) / 2), TEXT_PRIMARY);
		}
	}

	private static void drawModuleBox(GuiGraphicsExtractor gui, int x, int y, int bw, int bh, ModuleStatusEntry mod) {
		int col = mod == null ? 0x9945D15B : withAlpha(XRayProjection.moduleColorArgb(mod.hpRatio(), mod.destroyed()), 0.85f);
		gui.fill(x, y, x + bw, y + bh, col);
	}

	private static int drawFlagBadge(GuiGraphicsExtractor gui, Font font, int x, int y, String label, int color) {
		gui.text(font, label, x, y, color);
		return x + font.width(label) + 6;
	}

	private static int[] projectBarrelReticle(
		Camera cam,
		Matrix4f viewProj,
		InterpolatedVehiclePose interp,
		WeaponDef weapon,
		int w,
		int h
	) {
		if (cam == null || viewProj == null || weapon == null) {
			return null;
		}
		double[] muzzle = interp.toWorldPoint(weapon.parentBone(), weapon.muzzlePos(), 2.0f);
		float[] dir = interp.toWorldDirection(weapon.parentBone(), weapon.muzzleDir());
		Vec3 camPos = cam.position();
		Vector3f targetRel = new Vector3f(
			(float) (muzzle[0] + dir[0] * 250.0 - camPos.x),
			(float) (muzzle[1] + dir[1] * 250.0 - camPos.y),
			(float) (muzzle[2] + dir[2] * 250.0 - camPos.z)
		);
		var proj = BallisticReticleMath.projectWorldToScreen(targetRel, viewProj, w, h);
		if (proj.isEmpty()) {
			return null;
		}
		return new int[] {Math.round(proj.get()[0]), Math.round(proj.get()[1])};
	}

	private static WeaponDef resolveActiveWeapon(VehicleSpec spec, SeatDef seatDef) {
		WeaponRole targetRole = seatDef != null && seatDef.role() == SeatRole.RCWS_MG
			? WeaponRole.RCWS_MG
			: WeaponRole.MAIN_CANNON;
		for (WeaponDef w : spec.weapons()) {
			if (w.role() == targetRole) {
				return w;
			}
		}
		return spec.weapons().isEmpty() ? null : spec.weapons().getFirst();
	}

	private static ShellDef resolveSelectedShell(VehicleSpec spec, WeaponDef weapon, int selectedAmmoSlot) {
		if (weapon == null || weapon.ammoIds().isEmpty()) {
			return spec.shells().isEmpty() ? null : spec.shells().getFirst();
		}
		int idx = Math.clamp(selectedAmmoSlot, 0, weapon.ammoIds().size() - 1);
		return spec.findShell(weapon.ammoIds().get(idx)).orElse(null);
	}

	private static VehicleAssets safeAssets(VehicleAssetRegistry assets, String specId) {
		try {
			return assets.get(specId);
		} catch (RuntimeException ex) {
			return null;
		}
	}

	private static String formatSeatLabel(String seatId) {
		return switch (seatId) {
			case "driver_main" -> "DRIVER";
			case "rcws_mg" -> "RCWS";
			case "gunner_override" -> "GUNNER";
			case "commander_sight" -> "CMDR";
			default -> seatId.toUpperCase(Locale.ROOT);
		};
	}

	private static String formatImpactKind(ImpactKind kind) {
		return switch (kind) {
			case PENETRATION -> "PENETRATION";
			case RICOCHET -> "RICOCHET";
			case NON_PENETRATION -> "NON-PEN";
			case BLOWOUT -> "BLOWOUT";
			case TURRET_TOSS -> "AMMO COOKOFF";
			case TERRAIN_BLAST -> "BLAST";
		};
	}

	private static float wrapDeg180(float deg) {
		float d = ((deg + 180.0f) % 360.0f + 360.0f) % 360.0f - 180.0f;
		return d;
	}

	private static int withAlpha(int argb, float alphaScale) {
		int a = Math.clamp(Math.round(((argb >>> 24) & 0xFF) * Math.clamp(alphaScale, 0.0f, 1.0f)), 0, 255);
		return (a << 24) | (argb & 0x00FFFFFF);
	}

	private static void hLine(GuiGraphicsExtractor gui, int x0, int x1, int y, int color) {
		gui.fill(Math.min(x0, x1), y, Math.max(x0, x1) + 1, y + 1, color);
	}

	private static void vLine(GuiGraphicsExtractor gui, int x, int y0, int y1, int color) {
		gui.fill(x, Math.min(y0, y1), x + 1, Math.max(y0, y1) + 1, color);
	}

	private static void drawRectOutline(GuiGraphicsExtractor gui, int x0, int y0, int x1, int y1, int color) {
		hLine(gui, x0, x1, y0, color);
		hLine(gui, x0, x1, y1, color);
		vLine(gui, x0, y0, y1, color);
		vLine(gui, x1, y0, y1, color);
	}

	private static void drawLine(GuiGraphicsExtractor gui, int x0, int y0, int x1, int y1, int color) {
		int dx = Math.abs(x1 - x0);
		int dy = Math.abs(y1 - y0);
		int sx = x0 < x1 ? 1 : -1;
		int sy = y0 < y1 ? 1 : -1;
		int err = dx - dy;
		int x = x0;
		int y = y0;
		int guard = dx + dy + 2;
		while (guard-- > 0) {
			gui.fill(x, y, x + 1, y + 1, color);
			if (x == x1 && y == y1) {
				break;
			}
			int e2 = 2 * err;
			if (e2 > -dy) {
				err -= dy;
				x += sx;
			}
			if (e2 < dx) {
				err += dx;
				y += sy;
			}
		}
	}

	private static void fillDisc(GuiGraphicsExtractor gui, int cx, int cy, int r, int color) {
		for (int dy = -r; dy <= r; dy += 2) {
			int halfW = (int) Math.sqrt(Math.max(0, r * r - dy * dy));
			gui.fill(cx - halfW, cy + dy, cx + halfW + 1, cy + dy + 2, color);
		}
	}

	private static void drawCircleApprox(GuiGraphicsExtractor gui, int cx, int cy, int r, int color) {
		int x = r;
		int y = 0;
		int err = 1 - x;
		while (x >= y) {
			plot8(gui, cx, cy, x, y, color);
			y++;
			if (err < 0) {
				err += 2 * y + 1;
			} else {
				x--;
				err += 2 * (y - x) + 1;
			}
		}
	}

	private static void plot8(GuiGraphicsExtractor gui, int cx, int cy, int x, int y, int color) {
		gui.fill(cx + x, cy + y, cx + x + 1, cy + y + 1, color);
		gui.fill(cx + y, cy + x, cx + y + 1, cy + x + 1, color);
		gui.fill(cx - y, cy + x, cx - y + 1, cy + x + 1, color);
		gui.fill(cx - x, cy + y, cx - x + 1, cy + y + 1, color);
		gui.fill(cx - x, cy - y, cx - x + 1, cy - y + 1, color);
		gui.fill(cx - y, cy - x, cx - y + 1, cy - x + 1, color);
		gui.fill(cx + y, cy - x, cx + y + 1, cy - x + 1, color);
		gui.fill(cx + x, cy - y, cx + x + 1, cy - y + 1, color);
	}
}

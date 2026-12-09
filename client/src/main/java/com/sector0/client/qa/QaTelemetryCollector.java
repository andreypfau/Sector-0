package com.sector0.client.qa;

import com.google.gson.JsonArray;
import com.google.gson.JsonNull;
import com.google.gson.JsonObject;
import com.mojang.blaze3d.pipeline.RenderTarget;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.input.OpticsState;
import com.sector0.client.input.Sector0Keybinds;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.ArmorPlateDef;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.RadioSpectrumSnapshot;
import com.sector0.client.protocol.Sector0Messages.RagdollNpcEntry;
import com.sector0.client.protocol.Sector0Messages.VehicleRadioVisual;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.RadioClientState;
import com.sector0.client.radio.ui.TacticalRadioPipRenderer;
import com.sector0.client.radio.ui.TacticalRadioPipRenderer.ProjectedBoneHit;
import com.sector0.client.radio.ui.TacticalRadioScreen;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.RagdollNpcClientState;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.VehicleClientEntity;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Iterator;
import java.util.List;
import java.util.Objects;
import java.util.concurrent.CompletableFuture;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.Screenshot;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.core.BlockPos;
import net.minecraft.util.Util;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;
import net.minecraft.world.phys.shapes.VoxelShape;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Collects frame-time perf telemetry, HUD rect overlap snapshots, chat history,
 * world/vehicle/camera/clipping state, and coordinates tick/frame waiters and GPU screenshots.
 */
public final class QaTelemetryCollector {
	private static final int PERF_WINDOW = 256;
	private static final int MAX_CHAT_ENTRIES = 64;

	public record HudRect(String name, int x, int y, int w, int h) {
		public HudRect {
			Objects.requireNonNull(name, "name");
		}
	}

	public record HudOverlap(String a, String b, int intersectArea) {
	}

	public record ChatEntry(long timeMs, String kind, boolean overlay, String text) {
	}

	public record PerfSnapshot(
		int fps,
		double avgFrameMs,
		double p95FrameMs,
		double p99FrameMs,
		double maxFrameMs,
		long stutters33ms,
		long stutters50ms,
		long frameCount
	) {
	}

	public record ScreenshotResult(String path, int width, int height, long bytes, long frameIndex) {
	}

	private record Waiter(long targetCount, CompletableFuture<Long> future) {
	}

	private record ScreenshotRequest(
		long targetFrame,
		int downscale,
		Path outPath,
		CompletableFuture<ScreenshotResult> future
	) {
	}

	private final Object perfLock = new Object();
	private final double[] frameMsRing = new double[PERF_WINDOW];
	private int frameMsHead;
	private int frameMsCount;
	private long lastFrameNs;
	private long stutters33ms;
	private long stutters50ms;
	private volatile long frameCount;
	private volatile long tickCount;

	private final Object waitLock = new Object();
	private final List<Waiter> tickWaiters = new ArrayList<>();
	private final List<Waiter> frameWaiters = new ArrayList<>();
	private final List<ScreenshotRequest> screenshotRequests = new ArrayList<>();

	private final Object chatLock = new Object();
	private final ArrayDeque<ChatEntry> chatEntries = new ArrayDeque<>(MAX_CHAT_ENTRIES);

	// HUD tracking is written on the render thread and read on the render thread during /state.
	private final List<HudRect> buildingHudRects = new ArrayList<>(16);
	private int buildingScreenW;
	private int buildingScreenH;
	private List<HudRect> lastHudRects = List.of();
	private int lastHudScreenW;
	private int lastHudScreenH;

	public long frameCount() {
		return frameCount;
	}

	public long tickCount() {
		return tickCount;
	}

	public void recordChat(String kind, boolean overlay, String text) {
		if (text == null) {
			return;
		}
		synchronized (chatLock) {
			while (chatEntries.size() >= MAX_CHAT_ENTRIES) {
				chatEntries.pollFirst();
			}
			chatEntries.addLast(new ChatEntry(System.currentTimeMillis(), kind, overlay, text));
		}
	}

	public List<ChatEntry> recentChat() {
		synchronized (chatLock) {
			return List.copyOf(chatEntries);
		}
	}

	public void beginHudFrame(int screenW, int screenH) {
		buildingHudRects.clear();
		buildingScreenW = screenW;
		buildingScreenH = screenH;
	}

	public void recordHudRect(String name, int x, int y, int w, int h) {
		if (name == null || w <= 0 || h <= 0) {
			return;
		}
		buildingHudRects.add(new HudRect(name, x, y, w, h));
	}

	public void endHudFrame() {
		lastHudRects = List.copyOf(buildingHudRects);
		lastHudScreenW = buildingScreenW;
		lastHudScreenH = buildingScreenH;
	}

	public void onClientTick() {
		long current;
		List<Waiter> ready = null;
		synchronized (waitLock) {
			current = ++tickCount;
			Iterator<Waiter> it = tickWaiters.iterator();
			while (it.hasNext()) {
				Waiter w = it.next();
				if (current >= w.targetCount()) {
					if (ready == null) {
						ready = new ArrayList<>();
					}
					ready.add(w);
					it.remove();
				}
			}
		}
		if (ready != null) {
			for (Waiter w : ready) {
				w.future().complete(current);
			}
		}
	}

	public void onFrameRendered(Minecraft client) {
		long nowNs = System.nanoTime();
		recordFrameTimestampNs(nowNs);

		long currentFrame;
		List<Waiter> readyWaiters = null;
		List<ScreenshotRequest> readyShots = null;
		synchronized (waitLock) {
			currentFrame = ++frameCount;
			Iterator<Waiter> wIt = frameWaiters.iterator();
			while (wIt.hasNext()) {
				Waiter w = wIt.next();
				if (currentFrame >= w.targetCount()) {
					if (readyWaiters == null) {
						readyWaiters = new ArrayList<>();
					}
					readyWaiters.add(w);
					wIt.remove();
				}
			}
			Iterator<ScreenshotRequest> sIt = screenshotRequests.iterator();
			while (sIt.hasNext()) {
				ScreenshotRequest req = sIt.next();
				if (currentFrame >= req.targetFrame()) {
					if (readyShots == null) {
						readyShots = new ArrayList<>();
					}
					readyShots.add(req);
					sIt.remove();
				}
			}
		}

		if (readyWaiters != null) {
			for (Waiter w : readyWaiters) {
				w.future().complete(currentFrame);
			}
		}
		if (readyShots != null && client != null) {
			for (ScreenshotRequest req : readyShots) {
				dispatchScreenshot(client, req, currentFrame);
			}
		}
	}

	void recordFrameTimestampNs(long nowNs) {
		synchronized (perfLock) {
			if (lastFrameNs != 0L && nowNs > lastFrameNs) {
				double ms = (nowNs - lastFrameNs) * 1e-6;
				recordFrameDurationMsLocked(ms);
			}
			lastFrameNs = nowNs;
		}
	}

	public void recordFrameDurationMs(double ms) {
		synchronized (perfLock) {
			recordFrameDurationMsLocked(ms);
			frameCount++;
		}
	}

	private void recordFrameDurationMsLocked(double ms) {
		if (!Double.isFinite(ms) || ms < 0.0) {
			return;
		}
		frameMsRing[frameMsHead] = ms;
		frameMsHead = (frameMsHead + 1) % PERF_WINDOW;
		if (frameMsCount < PERF_WINDOW) {
			frameMsCount++;
		}
		if (ms >= 33.333) {
			stutters33ms++;
		}
		if (ms >= 50.0) {
			stutters50ms++;
		}
	}

	public PerfSnapshot snapshotPerf(int fps) {
		double[] copy;
		long s33;
		long s50;
		long frames;
		synchronized (perfLock) {
			copy = new double[frameMsCount];
			System.arraycopy(frameMsRing, 0, copy, 0, frameMsCount);
			s33 = stutters33ms;
			s50 = stutters50ms;
			frames = frameCount;
		}
		if (copy.length == 0) {
			return new PerfSnapshot(fps, 0.0, 0.0, 0.0, 0.0, s33, s50, frames);
		}
		double sum = 0.0;
		double max = 0.0;
		for (double v : copy) {
			sum += v;
			if (v > max) {
				max = v;
			}
		}
		Arrays.sort(copy);
		double avg = sum / copy.length;
		double p95 = percentileSorted(copy, 0.95);
		double p99 = percentileSorted(copy, 0.99);
		return new PerfSnapshot(fps, round2(avg), round2(p95), round2(p99), round2(max), s33, s50, frames);
	}

	public CompletableFuture<Long> waitForTicks(int ticks) {
		if (ticks <= 0) {
			return CompletableFuture.completedFuture(tickCount);
		}
		CompletableFuture<Long> fut = new CompletableFuture<>();
		synchronized (waitLock) {
			tickWaiters.add(new Waiter(tickCount + ticks, fut));
		}
		return fut;
	}

	public CompletableFuture<Long> waitForFrames(int frames) {
		if (frames <= 0) {
			return CompletableFuture.completedFuture(frameCount);
		}
		CompletableFuture<Long> fut = new CompletableFuture<>();
		synchronized (waitLock) {
			frameWaiters.add(new Waiter(frameCount + frames, fut));
		}
		return fut;
	}

	public CompletableFuture<ScreenshotResult> queueScreenshot(Path outPath, int downscale, int waitFrames) {
		Objects.requireNonNull(outPath, "outPath");
		int safeDownscale = downscale == 2 ? 2 : 1;
		int safeWait = Math.clamp(waitFrames, 0, 60);
		CompletableFuture<ScreenshotResult> fut = new CompletableFuture<>();
		synchronized (waitLock) {
			long target = frameCount + Math.max(1, safeWait);
			screenshotRequests.add(new ScreenshotRequest(target, safeDownscale, outPath, fut));
		}
		return fut;
	}

	public void failAllPending(String reason) {
		IllegalStateException ex = new IllegalStateException(reason);
		List<Waiter> t;
		List<Waiter> f;
		List<ScreenshotRequest> s;
		synchronized (waitLock) {
			t = List.copyOf(tickWaiters);
			f = List.copyOf(frameWaiters);
			s = List.copyOf(screenshotRequests);
			tickWaiters.clear();
			frameWaiters.clear();
			screenshotRequests.clear();
		}
		for (Waiter w : t) {
			w.future().completeExceptionally(ex);
		}
		for (Waiter w : f) {
			w.future().completeExceptionally(ex);
		}
		for (ScreenshotRequest req : s) {
			req.future().completeExceptionally(ex);
		}
	}

	private static void dispatchScreenshot(Minecraft client, ScreenshotRequest req, long capturedFrame) {
		try {
			RenderTarget target = client.gameRenderer.mainRenderTarget();
			if (target == null || target.getColorTexture() == null) {
				req.future().completeExceptionally(new IllegalStateException("mainRenderTarget not ready"));
				return;
			}
			// Screenshot.takeScreenshot throws IllegalArgumentException if dimensions are not divisible by downscale.
			int downscale = (req.downscale() > 1
				&& target.width % req.downscale() == 0
				&& target.height % req.downscale() == 0)
				? req.downscale()
				: 1;

			Screenshot.takeScreenshot(target, downscale, nativeImage -> {
				int width = nativeImage.getWidth();
				int height = nativeImage.getHeight();
				try {
					Util.ioPool().execute(() -> {
						try (nativeImage) {
							Path parent = req.outPath().toAbsolutePath().getParent();
							if (parent != null) {
								Files.createDirectories(parent);
							}
							nativeImage.writeToFile(req.outPath());
							long bytes = Files.size(req.outPath());
							req.future().complete(new ScreenshotResult(
								req.outPath().toAbsolutePath().toString(),
								width,
								height,
								bytes,
								capturedFrame
							));
						} catch (IOException | RuntimeException ex) {
							req.future().completeExceptionally(ex);
						}
					});
				} catch (RuntimeException ex) {
					nativeImage.close();
					req.future().completeExceptionally(ex);
				}
			});
		} catch (RuntimeException ex) {
			req.future().completeExceptionally(ex);
		}
	}

	public JsonObject collectStateJson(Minecraft client) {
		JsonObject root = new JsonObject();
		boolean inWorld = client.player != null && client.level != null;
		boolean ready = client.gui.overlay() == null && frameCount > 0;
		root.addProperty("ready", ready);
		root.addProperty("inWorld", inWorld);
		root.addProperty("screen", client.gui.screen() == null ? null : client.gui.screen().getClass().getSimpleName());
		root.addProperty("guiWidth", client.getWindow().getGuiScaledWidth());
		root.addProperty("guiHeight", client.getWindow().getGuiScaledHeight());
		root.addProperty("tickCount", tickCount);
		root.addProperty("frameCount", frameCount);

		LocalPlayer player = client.player;
		ClientLevel level = client.level;
		ClientWorldState worldState = Sector0ClientMod.worldState();
		OpticsState optics = Sector0ClientMod.opticsState();
		Camera cam = client.gameRenderer.mainCamera();

		if (player != null) {
			JsonObject p = new JsonObject();
			p.add("pos", vec3(player.getX(), player.getY(), player.getZ()));
			Vec3 vel = player.getDeltaMovement();
			p.add("vel", vec3(vel.x, vel.y, vel.z));
			p.addProperty("yaw", player.getYRot());
			p.addProperty("pitch", player.getXRot());
			p.addProperty("onGround", player.onGround());
			p.addProperty("entityId", player.getId());
			p.addProperty("pose", player.getPose().name());
			root.add("player", p);
		} else {
			root.add("player", JsonNull.INSTANCE);
		}

		SeatBinding seat = worldState.localSeat().orElse(null);
		VehicleClientEntity localVehicle = null;
		VehicleAssets localAssets = null;
		SeatDef seatDef = null;
		OpticDef activeOptic = null;
		if (seat != null) {
			localVehicle = worldState.vehicle(seat.vehicleId()).orElse(null);
			if (localVehicle != null) {
				try {
					localAssets = Sector0ClientMod.assetRegistry().get(localVehicle.specId());
					seatDef = localAssets.spec().findSeat(seat.seatId()).orElse(null);
					if (seatDef != null && seatDef.opticId() != null) {
						activeOptic = localAssets.spec().findOptic(seatDef.opticId()).orElse(null);
					}
				} catch (RuntimeException ignored) {
				}
			}
			JsonObject s = new JsonObject();
			s.addProperty("vehicleId", seat.vehicleId());
			s.addProperty("seatId", seat.seatId());
			s.addProperty("role", seatDef != null ? seatDef.role().name() : null);
			root.add("seat", s);
		} else {
			root.add("seat", JsonNull.INSTANCE);
		}

		JsonObject optObj = new JsonObject();
		optObj.addProperty("firstPerson", optics.firstPersonOptics());
		optObj.addProperty("mode", optics.effectiveOpticMode().name());
		optObj.addProperty("zoomIndex", optics.effectiveZoomIndex());
		optObj.addProperty("zoomFactor", optics.currentZoom(activeOptic));
		optObj.addProperty("fovDeg", cam != null && cam.isInitialized() ? cam.getFov() : 0.0f);
		optObj.addProperty("hunterKiller", optics.isHunterKillerActive());
		root.add("optics", optObj);

		JsonArray vehiclesArr = new JsonArray();
		for (VehicleClientEntity veh : worldState.vehicles()) {
			VehicleState st = veh.currState();
			JsonObject vo = new JsonObject();
			vo.addProperty("id", veh.vehicleId());
			vo.addProperty("specId", veh.specId());
			vo.add("pos", vec3(st.pos()[0], st.pos()[1], st.pos()[2]));
			vo.add("vel", vec3(st.vel()[0], st.vel()[1], st.vel()[2]));
			vo.addProperty("yaw", st.yawRad());
			vo.addProperty("pitch", st.pitchRad());
			vo.addProperty("roll", st.rollRad());
			vo.addProperty("turretYaw", st.turretYawRad());
			vo.addProperty("turretPitch", st.turretPitchRad());
			vo.addProperty("rcwsYaw", st.rcwsYawRad());
			vo.addProperty("rcwsPitch", st.rcwsPitchRad());
			vo.addProperty("gear", st.gear());
			vo.addProperty("rpm", st.engineRpm());
			vo.addProperty("flags", st.flags());
			vo.addProperty("reload", st.reloadProgress());
			JsonObject ammo = new JsonObject();
			ammo.addProperty("slot", st.selectedAmmoSlot());
			ammo.addProperty("loadedSlot", st.loadedAmmoSlot());
			ammo.addProperty("bustle", st.bustleAmmoCount());
			ammo.addProperty("hull", st.hullAmmoCount());
			JsonArray perSlotArr = new JsonArray();
			for (int c : st.perSlotAmmo()) {
				perSlotArr.add(c);
			}
			ammo.add("perSlot", perSlotArr);
			JsonArray mgMagArr = new JsonArray();
			for (int c : st.mgMagAmmo()) {
				mgMagArr.add(c);
			}
			ammo.add("mgMag", mgMagArr);
			JsonArray mgResArr = new JsonArray();
			for (int c : st.mgReserveAmmo()) {
				mgResArr.add(c);
			}
			ammo.add("mgReserve", mgResArr);
			vo.add("ammo", ammo);
			if (st.lrfDistanceM().isPresent()) {
				vo.addProperty("lrf", st.lrfDistanceM().get());
			} else {
				vo.add("lrf", JsonNull.INSTANCE);
			}
			if (st.lrfZeroM().isPresent()) {
				vo.addProperty("lrfZeroM", st.lrfZeroM().get());
			} else {
				vo.add("lrfZeroM", JsonNull.INSTANCE);
			}
			vo.addProperty("eraDepletedMask", st.eraDepletedMask());
			vo.addProperty("repairProgress", st.repairProgress());
			vo.addProperty("hitDecals", veh.hitDecals().size());
			vo.addProperty("smokeCharges", st.smokeCharges());
			vo.addProperty("fpeCharges", st.fpeCharges());
			vo.addProperty("crewAliveMask", st.crewAliveMask());
			vo.addProperty("knockedOut", veh.isKnockedOut());
			vo.addProperty("turretDetached", veh.isTurretDetached());
			vo.addProperty("steerAngleRad", st.steerAngleRad());
			vo.addProperty("leftDoorProgress", veh.leftDoorProgress());
			vo.addProperty("rightDoorProgress", veh.rightDoorProgress());
			JsonObject wheels = new JsonObject();
			wheels.add("left", floatArray(st.leftWheelOffsets()));
			wheels.add("right", floatArray(st.rightWheelOffsets()));
			vo.add("wheelOffsets", wheels);
			vehiclesArr.add(vo);
		}
		root.add("vehicles", vehiclesArr);

		JsonArray npcsArr = new JsonArray();
		for (RagdollNpcClientState npc : worldState.ragdollNpcs()) {
			RagdollNpcEntry e = npc.currEntry();
			JsonObject no = new JsonObject();
			no.addProperty("id", e.npcId());
			no.add("pos", vec3(e.pos()[0], e.pos()[1], e.pos()[2]));
			no.add("vel", vec3(e.vel()[0], e.vel()[1], e.vel()[2]));
			no.addProperty("yaw", e.yawRad());
			no.addProperty("posture", e.posture().name());
			no.addProperty("leanDir", e.leanDirRad());
			no.addProperty("animProgress", e.animProgress());
			no.addProperty("destroyedZonesMask", e.destroyedZonesMask());
			no.addProperty("eventSeq", e.eventSeq());
			npcsArr.add(no);
		}
		root.add("npcs", npcsArr);

		JsonObject camObj = new JsonObject();
		boolean camInit = cam != null && cam.isInitialized();
		Vec3 camPos = camInit ? cam.position() : Vec3.ZERO;
		camObj.add("pos", vec3(camPos.x, camPos.y, camPos.z));
		camObj.addProperty("yaw", camInit ? cam.yRot() : 0.0f);
		camObj.addProperty("pitch", camInit ? cam.xRot() : 0.0f);
		camObj.addProperty("fov", camInit ? cam.getFov() : 0.0f);
		camObj.addProperty("detached", camInit && cam.isDetached());
		camObj.addProperty("cameraType", client.options.getCameraType().name());
		camObj.addProperty("vehicleCameraMode", optics.vehicleCameraMode().name());
		root.add("camera", camObj);

		boolean camInSolid = camInit && level != null && isPointInSolidBlock(level, camPos);
		boolean camInVehObb = camInit && localVehicle != null && localAssets != null
			&& isCameraInsideVehicleObb(camPos, localVehicle, localAssets);
		JsonObject clipObj = new JsonObject();
		clipObj.addProperty("cameraInSolidBlock", camInSolid);
		clipObj.addProperty("cameraInsideLocalVehicleObb", camInVehObb);
		clipObj.addProperty("playerInSolidBlock", player != null && player.isInWall());
		clipObj.addProperty("playerHorizontalCollisions", player != null && player.horizontalCollision);
		root.add("clipping", clipObj);

		PerfSnapshot perf = snapshotPerf(client.getFps());
		JsonObject perfObj = new JsonObject();
		perfObj.addProperty("fps", perf.fps());
		perfObj.addProperty("avgFrameMs", perf.avgFrameMs());
		perfObj.addProperty("p95FrameMs", perf.p95FrameMs());
		perfObj.addProperty("p99FrameMs", perf.p99FrameMs());
		perfObj.addProperty("maxFrameMs", perf.maxFrameMs());
		perfObj.addProperty("stutters33ms", perf.stutters33ms());
		perfObj.addProperty("stutters50ms", perf.stutters50ms());
		perfObj.addProperty("frameCount", perf.frameCount());
		root.add("perf", perfObj);

		JsonObject hudObj = new JsonObject();
		hudObj.addProperty("screenW", lastHudScreenW);
		hudObj.addProperty("screenH", lastHudScreenH);
		JsonArray rectsArr = new JsonArray();
		for (HudRect r : lastHudRects) {
			JsonObject ro = new JsonObject();
			ro.addProperty("name", r.name());
			ro.addProperty("x", r.x());
			ro.addProperty("y", r.y());
			ro.addProperty("w", r.w());
			ro.addProperty("h", r.h());
			rectsArr.add(ro);
		}
		hudObj.add("rects", rectsArr);
		JsonArray overlapsArr = new JsonArray();
		for (HudOverlap ov : findOverlaps(lastHudRects)) {
			JsonObject oo = new JsonObject();
			oo.addProperty("a", ov.a());
			oo.addProperty("b", ov.b());
			oo.addProperty("intersectArea", ov.intersectArea());
			overlapsArr.add(oo);
		}
		hudObj.add("overlaps", overlapsArr);
		root.add("hud", hudObj);

		JsonObject gearObj = new JsonObject();
		var ws = Sector0ClientMod.worldState();
		var localGear = ws.localPlayerGear().orElse(null);
		gearObj.addProperty("helmetId", localGear != null ? localGear.helmetId() : "");
		gearObj.addProperty("vestId", localGear != null ? localGear.vestId() : "");
		gearObj.addProperty("frontPlateId", localGear != null ? localGear.frontPlateId() : "");
		gearObj.addProperty("backPlateId", localGear != null ? localGear.backPlateId() : "");
		gearObj.addProperty("backpackId", localGear != null ? localGear.backpackId() : "");
		gearObj.addProperty("gearFlags", localGear != null ? localGear.gearFlags() : 0);
		gearObj.addProperty("activeActionKind", localGear != null ? localGear.activeActionKind() : 255);
		gearObj.addProperty("activeActionProgressQ", localGear != null ? localGear.activeActionProgressQ() : 0);
		gearObj.addProperty("totalGearKg", localGear != null ? localGear.totalGearKgQ() / 100.0f : 0.0f);
		gearObj.addProperty("infantryNvgActive", ws.weaponState().isInfantryNvgActive());
		gearObj.addProperty("worldLowPassGainHf", com.sector0.client.audio.Sector0AudioEngine.computeWorldLowPassGainHf());
		root.add("gear", gearObj);

		JsonArray chatArr = new JsonArray();
		for (ChatEntry entry : recentChat()) {
			JsonObject co = new JsonObject();
			co.addProperty("timeMs", entry.timeMs());
			co.addProperty("kind", entry.kind());
			co.addProperty("overlay", entry.overlay());
			co.addProperty("text", entry.text());
			chatArr.add(co);
		}
		root.add("chat", chatArr);

		root.add("radio", collectRadioJson(client));

		return root;
	}

	private static JsonObject collectRadioJson(Minecraft client) {
		RadioClientState rs = Sector0ClientMod.radioClientState();
		JsonObject obj = new JsonObject();

		JsonObject hh = new JsonObject();
		hh.addProperty("present", rs.handheldPresent());
		hh.addProperty("power", rs.handheldPower());
		hh.addProperty("freqKhz", rs.handheldFreqKhz());
		hh.addProperty("vol01", rs.handheldVol());
		hh.addProperty("squelch", rs.handheldSquelch());
		hh.addProperty("tx", rs.handheldTx());
		hh.addProperty("scanning", rs.handheldScanning());
		RadioSpectrumSnapshot hhSnap = rs.spectrumSnapshot(RadioClientState.DEVICE_HANDHELD).orElse(null);
		hh.addProperty("signalQ", hhSnap != null ? hhSnap.signalQ() : 0.0f);
		hh.addProperty("jammer01", hhSnap != null ? hhSnap.jammer01() : 0.0f);
		obj.add("handheld", hh);

		if (client.player != null) {
			obj.addProperty("heldSlot", client.player.getInventory().getSelectedSlot());
			obj.addProperty("heldItemId", EquipmentAssetRegistry.resolveEquippedId(
				client.player.getMainHandItem(), client.player.getOffhandItem()
			).orElse(null));
		}
		obj.addProperty("aimingCabRadioVehicleId", Sector0ClientMod.worldState().localSeat()
			.filter(s -> Sector0Keybinds.isAimingCabRadio(s.vehicleId()))
			.map(SeatBinding::vehicleId)
			.orElse(-1));
		obj.addProperty("aimingVehicleForEwMount", Sector0Keybinds.isAimingVehicleForEwMount());
		obj.addProperty("targetWorldJammerId", Sector0Keybinds.targetWorldJammerId());

		JsonArray vrArr = new JsonArray();
		for (VehicleRadioVisual vr : rs.nearbyVehicleRadios()) {
			JsonObject vo = new JsonObject();
			vo.addProperty("vehicleId", vr.vehicleId());
			vo.addProperty("power", vr.powerOn());
			vo.addProperty("freqKhz", vr.freqKhz());
			vo.addProperty("vol01", vr.vol01());
			vo.addProperty("scanning", vr.scanning());
			vrArr.add(vo);
		}
		obj.add("nearbyVehicleRadios", vrArr);

		JsonArray jamArr = new JsonArray();
		for (EwJammerEntry j : rs.jammers()) {
			JsonObject jo = new JsonObject();
			jo.addProperty("jammerId", j.jammerId());
			jo.addProperty("placementMode", j.placementMode());
			jo.addProperty("ownerEntityId", j.ownerEntityId());
			jo.addProperty("attachVehicleId", j.attachVehicleId());
			jo.addProperty("attachBone", j.attachBone());
			jo.addProperty("hpRatio", j.hpRatio());
			jo.addProperty("active", j.active());
			jo.addProperty("jamMode", j.jamMode());
			jo.addProperty("centerFreqKhz", j.centerFreqKhz());
			jo.addProperty("batteryRatio", j.batteryRatio());
			jamArr.add(jo);
		}
		obj.add("jammers", jamArr);

		if (client.gui.screen() instanceof TacticalRadioScreen trs) {
			var radioAssets = Sector0ClientMod.equipmentAssetRegistry()
				.tryGet(EquipmentAssetRegistry.ID_TACTICAL_RADIO).orElse(null);
			if (radioAssets != null) {
				var lift = trs.currentLiftPose();
				var pose = trs.currentPoseState();
				var bones = TacticalRadioPipRenderer.projectBoneHitboxes(
					radioAssets.geo(), pose,
					lift.offsetXNorm(), lift.offsetYNorm(), lift.modelScale(),
					0, 0, Math.max(1, trs.width), Math.max(1, trs.height)
				);
				JsonObject boneObj = new JsonObject();
				for (ProjectedBoneHit b : bones) {
					JsonObject bo = new JsonObject();
					bo.addProperty("cx", Math.round(b.centerX() * 10.0) / 10.0);
					bo.addProperty("cy", Math.round(b.centerY() * 10.0) / 10.0);
					bo.addProperty("minX", Math.round(b.minX() * 10.0) / 10.0);
					bo.addProperty("maxX", Math.round(b.maxX() * 10.0) / 10.0);
					bo.addProperty("minY", Math.round(b.minY() * 10.0) / 10.0);
					bo.addProperty("maxY", Math.round(b.maxY() * 10.0) / 10.0);
					boneObj.add(b.boneName(), bo);
				}
				JsonObject trsObj = new JsonObject();
				trsObj.addProperty("hoveredBone", pose.hoveredBone());
				trsObj.add("bones", boneObj);
				obj.add("tacticalRadioScreen", trsObj);
			}
		}

		return obj;
	}

	public static List<HudOverlap> findOverlaps(List<HudRect> rects) {
		if (rects == null || rects.size() < 2) {
			return List.of();
		}
		List<HudOverlap> overlaps = new ArrayList<>();
		for (int i = 0; i < rects.size(); i++) {
			HudRect a = rects.get(i);
			int ax1 = a.x() + a.w();
			int ay1 = a.y() + a.h();
			for (int j = i + 1; j < rects.size(); j++) {
				HudRect b = rects.get(j);
				int bx1 = b.x() + b.w();
				int by1 = b.y() + b.h();
				int ix = Math.min(ax1, bx1) - Math.max(a.x(), b.x());
				int iy = Math.min(ay1, by1) - Math.max(a.y(), b.y());
				if (ix > 0 && iy > 0) {
					overlaps.add(new HudOverlap(a.name(), b.name(), ix * iy));
				}
			}
		}
		return overlaps;
	}

	private static boolean isPointInSolidBlock(ClientLevel level, Vec3 pt) {
		BlockPos blockPos = BlockPos.containing(pt);
		VoxelShape shape = level.getBlockState(blockPos).getCollisionShape(level, blockPos);
		if (shape.isEmpty()) {
			return false;
		}
		for (AABB box : shape.toAabbs()) {
			if (box.move(blockPos).contains(pt)) {
				return true;
			}
		}
		return false;
	}

	private static boolean isCameraInsideVehicleObb(Vec3 camPos, VehicleClientEntity vehicle, VehicleAssets va) {
		InterpolatedVehiclePose interp = Sector0WorldRenderer.interpolatePose(vehicle, va, System.currentTimeMillis());
		Vector3f camHullM = new Quaternionf(interp.chassisRot()).conjugate().transform(
			new Vector3f(
				(float) (camPos.x - interp.x()),
				(float) (camPos.y - interp.y()),
				(float) (camPos.z - interp.z())
			)
		);

		VehicleSpec spec = va.spec();
		float invU = 1.0f / Math.max(spec.unitsPerMeter(), 1.0f);
		float[] he = spec.mobility().hullHalfExtentsU();
		float hx = he[0] * invU;
		float hy = he[1] * invU;
		float hz = he[2] * invU;
		if (Math.abs(camHullM.x) <= hx
			&& camHullM.y >= 0.15f && camHullM.y <= (2.0f * hy + 0.15f)
			&& Math.abs(camHullM.z) <= hz) {
			return true;
		}

		Matrix4f invBone = new Matrix4f();
		Vector3f camGeo = new Vector3f();
		Quaternionf invPlateRot = new Quaternionf();
		for (ArmorPlateDef plate : spec.armorPlates()) {
			Matrix4f boneMat = interp.hullBones().get(plate.parentBone());
			if (boneMat == null) {
				continue;
			}
			float det = boneMat.determinant();
			if (Math.abs(det) < 1e-8f) {
				continue;
			}
			boneMat.invert(invBone);
			invBone.transformPosition(camGeo.set(camHullM));
			float[] c = plate.center();
			camGeo.sub(c[0], c[1], c[2]);
			float[] rot = plate.rotationDeg();
			if (rot[0] != 0.0f || rot[1] != 0.0f || rot[2] != 0.0f) {
				invPlateRot.identity()
					.rotationZYX(
						(float) Math.toRadians(rot[2]),
						(float) Math.toRadians(rot[1]),
						(float) Math.toRadians(rot[0])
					)
					.conjugate()
					.transform(camGeo);
			}
			float[] phe = plate.halfExtents();
			if (Math.abs(camGeo.x) <= phe[0]
				&& Math.abs(camGeo.y) <= phe[1]
				&& Math.abs(camGeo.z) <= phe[2]) {
				return true;
			}
		}
		return false;
	}

	private static double percentileSorted(double[] sorted, double p) {
		int idx = (int) Math.ceil(p * sorted.length) - 1;
		return sorted[Math.clamp(idx, 0, sorted.length - 1)];
	}

	private static double round2(double v) {
		return Math.round(v * 100.0) / 100.0;
	}

	private static JsonArray vec3(double x, double y, double z) {
		JsonArray arr = new JsonArray(3);
		arr.add(x);
		arr.add(y);
		arr.add(z);
		return arr;
	}

	private static JsonArray floatArray(float[] vals) {
		JsonArray arr = new JsonArray(vals.length);
		for (float v : vals) {
			arr.add(v);
		}
		return arr;
	}
}

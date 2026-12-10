package com.sector0.client.qa;

import com.google.gson.Gson;
import com.google.gson.GsonBuilder;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParseException;
import com.google.gson.JsonParser;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.qa.QaTelemetryCollector.ScreenshotResult;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.VehicleClientEntity;
import com.sun.net.httpserver.HttpExchange;
import com.sun.net.httpserver.HttpServer;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.util.concurrent.CompletableFuture;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;
import java.util.function.Supplier;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientLifecycleEvents;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.message.v1.ClientReceiveMessageEvents;
import net.fabricmc.loader.api.FabricLoader;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.screens.ConnectScreen;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.TitleScreen;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.client.input.MouseButtonInfo;
import net.minecraft.client.multiplayer.ClientPacketListener;
import net.minecraft.client.multiplayer.ServerData;
import net.minecraft.client.multiplayer.resolver.ServerAddress;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.world.phys.Vec3;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

/**
 * Dev-gated loopback-only HTTP QA bridge for automated multi-client control,
 * telemetry inspection, and GPU framebuffer screenshot capture.
 */
public final class QaBridgeServer {
	public static final String PROP_PORT = "sector0.qa.port";
	public static final String PROP_ALLOW_PROD = "sector0.qa.allowProd";

	private static final Logger LOGGER = LoggerFactory.getLogger("sector0-qa");
	private static final Gson GSON = new GsonBuilder().serializeNulls().create();
	private static final int MAX_BODY_BYTES = 64 * 1024;
	private static final long START_TIME_MS = System.currentTimeMillis();
	private static final AtomicLong SCREENSHOT_SEQ = new AtomicLong();

	private static final QaControlState CONTROL_STATE = new QaControlState();
	private static final QaTelemetryCollector TELEMETRY = new QaTelemetryCollector();

	private static volatile boolean active;
	private static HttpServer server;
	private static ExecutorService executor;

	private QaBridgeServer() {
	}

	public static boolean isActive() {
		return active;
	}

	public static QaControlState controlState() {
		return CONTROL_STATE;
	}

	public static QaTelemetryCollector telemetry() {
		return TELEMETRY;
	}

	public static void onFrameRendered(Minecraft client) {
		if (active) {
			TELEMETRY.onFrameRendered(client);
		}
	}

	public static synchronized void startIfEnabled() {
		if (active) {
			return;
		}
		String rawPort = System.getProperty(PROP_PORT);
		if (rawPort == null || rawPort.isBlank()) {
			return;
		}
		int port;
		try {
			port = Integer.parseInt(rawPort.trim());
		} catch (NumberFormatException ex) {
			LOGGER.warn("Ignoring invalid {}={}", PROP_PORT, rawPort);
			return;
		}
		if (port < 1 || port > 65535) {
			LOGGER.warn("Ignoring out-of-range {}={}", PROP_PORT, port);
			return;
		}
		boolean allowed = FabricLoader.getInstance().isDevelopmentEnvironment()
			|| Boolean.getBoolean(PROP_ALLOW_PROD);
		if (!allowed) {
			LOGGER.warn("Refusing to start QA bridge outside dev environment (set -D{}=true to override)", PROP_ALLOW_PROD);
			return;
		}

		try {
			HttpServer http = HttpServer.create(new InetSocketAddress(InetAddress.getLoopbackAddress(), port), 16);
			AtomicInteger threadIds = new AtomicInteger(1);
			ExecutorService pool = Executors.newFixedThreadPool(4, r -> {
				Thread t = new Thread(r, "sector0-qa-http-" + threadIds.getAndIncrement());
				t.setDaemon(true);
				return t;
			});
			http.setExecutor(pool);

			http.createContext("/health", ex -> handleRequest(ex, "GET", QaBridgeServer::handleHealth));
			http.createContext("/state", ex -> handleRequest(ex, "GET", QaBridgeServer::handleState));
			http.createContext("/connect", ex -> handleRequest(ex, "POST", QaBridgeServer::handleConnect));
			http.createContext("/disconnect", ex -> handleRequest(ex, "POST", QaBridgeServer::handleDisconnect));
			http.createContext("/command", ex -> handleRequest(ex, "POST", QaBridgeServer::handleCommand));
			http.createContext("/look", ex -> handleRequest(ex, "POST", QaBridgeServer::handleLook));
			http.createContext("/control", ex -> handleRequest(ex, "POST", QaBridgeServer::handleControl));
			http.createContext("/wait", ex -> handleRequest(ex, "POST", QaBridgeServer::handleWait));
			http.createContext("/screenshot", ex -> handleRequest(ex, "POST", QaBridgeServer::handleScreenshot));

			http.start();
			server = http;
			executor = pool;
			active = true;

			ClientLifecycleEvents.CLIENT_STOPPING.register(c -> stop());
			ClientTickEvents.END_CLIENT_TICK.register(c -> {
				if (active) {
					TELEMETRY.onClientTick();
				}
			});
			ClientReceiveMessageEvents.GAME.register((msg, overlay) -> {
				if (active && msg != null) {
					TELEMETRY.recordChat("game", overlay, msg.getString());
				}
			});
			ClientReceiveMessageEvents.CHAT.register((msg, signed, sender, params, ts) -> {
				if (active && msg != null) {
					TELEMETRY.recordChat("chat", false, msg.getString());
				}
			});

			LOGGER.info("Sector-0 QA bridge listening on http://127.0.0.1:{}", port);
		} catch (IOException ex) {
			LOGGER.error("Failed to start Sector-0 QA bridge on port {}", port, ex);
		}
	}

	public static synchronized void stop() {
		active = false;
		CONTROL_STATE.clear();
		TELEMETRY.failAllPending("QA bridge stopped");
		if (server != null) {
			server.stop(0);
			server = null;
		}
		if (executor != null) {
			executor.shutdownNow();
			executor = null;
		}
	}

	@FunctionalInterface
	private interface RouteHandler {
		Response handle(JsonObject body) throws Exception;
	}

	private record Response(int status, JsonObject body) {
		static Response ok(JsonObject body) {
			return new Response(200, body);
		}

		static Response error(int status, String message) {
			JsonObject obj = new JsonObject();
			obj.addProperty("ok", false);
			obj.addProperty("error", message == null ? "error" : message);
			return new Response(status, obj);
		}
	}

	private static void handleRequest(HttpExchange ex, String expectedMethod, RouteHandler handler) throws IOException {
		try (ex) {
			if (!expectedMethod.equalsIgnoreCase(ex.getRequestMethod())) {
				sendJson(ex, Response.error(405, "Method not allowed; expected " + expectedMethod));
				return;
			}
			JsonObject body = new JsonObject();
			if ("POST".equalsIgnoreCase(expectedMethod)) {
				byte[] raw = readBodyBounded(ex.getRequestBody());
				if (raw == null) {
					sendJson(ex, Response.error(413, "Request body exceeds " + MAX_BODY_BYTES + " bytes"));
					return;
				}
				String text = new String(raw, StandardCharsets.UTF_8).trim();
				if (!text.isEmpty()) {
					try {
						JsonElement parsed = JsonParser.parseString(text);
						if (!parsed.isJsonObject()) {
							sendJson(ex, Response.error(400, "JSON body must be an object"));
							return;
						}
						body = parsed.getAsJsonObject();
					} catch (JsonParseException parseEx) {
						sendJson(ex, Response.error(400, "Invalid JSON: " + parseEx.getMessage()));
						return;
					}
				}
			}

			Response resp;
			try {
				resp = handler.handle(body);
			} catch (IllegalArgumentException badReq) {
				resp = Response.error(400, badReq.getMessage());
			} catch (IllegalStateException conflict) {
				resp = Response.error(409, conflict.getMessage());
			} catch (TimeoutException timeout) {
				resp = Response.error(504, "Timed out waiting for client thread");
			} catch (Exception err) {
				LOGGER.warn("QA bridge error on {}", ex.getRequestURI(), err);
				resp = Response.error(500, err.getClass().getSimpleName() + ": " + err.getMessage());
			}
			sendJson(ex, resp);
		}
	}

	private static Response handleHealth(JsonObject unused) {
		long uptimeMs = Math.max(0L, System.currentTimeMillis() - START_TIME_MS);
		Minecraft client = Minecraft.getInstance();
		if (client == null) {
			JsonObject booting = new JsonObject();
			booting.addProperty("ready", false);
			booting.addProperty("inWorld", false);
			booting.addProperty("screen", (String) null);
			booting.addProperty("username", (String) null);
			booting.addProperty("fps", 0);
			booting.addProperty("uptimeMs", uptimeMs);
			return Response.ok(booting);
		}
		try {
			JsonObject res = runOnClient(client, () -> {
				JsonObject o = new JsonObject();
				boolean inWorld = client.player != null && client.level != null;
				boolean ready = client.gui.overlay() == null && TELEMETRY.frameCount() > 0;
				o.addProperty("ready", ready);
				o.addProperty("inWorld", inWorld);
				o.addProperty("screen", client.gui.screen() == null ? null : client.gui.screen().getClass().getSimpleName());
				o.addProperty("username", client.getUser() != null ? client.getUser().getName() : null);
				o.addProperty("fps", client.getFps());
				o.addProperty("uptimeMs", uptimeMs);
				return o;
			}, 1500L);
			return Response.ok(res);
		} catch (TimeoutException | InterruptedException | ExecutionException ex) {
			if (ex instanceof InterruptedException) {
				Thread.currentThread().interrupt();
			}
			JsonObject loading = new JsonObject();
			loading.addProperty("ready", false);
			loading.addProperty("inWorld", false);
			loading.addProperty("screen", "Loading");
			loading.addProperty("username", (String) null);
			loading.addProperty("fps", 0);
			loading.addProperty("uptimeMs", uptimeMs);
			return Response.ok(loading);
		}
	}

	private static Response handleState(JsonObject unused) throws Exception {
		Minecraft client = requireClient();
		JsonObject state = runOnClient(client, () -> TELEMETRY.collectStateJson(client), 5000L);
		return Response.ok(state);
	}

	private static Response handleConnect(JsonObject body) throws Exception {
		Minecraft client = requireClient();
		String host = optString(body, "host");
		if (host == null || host.isBlank()) {
			host = "127.0.0.1";
		}
		Integer portObj = optInt(body, "port");
		int port = portObj != null ? portObj : 25565;
		if (port < 1 || port > 65535) {
			throw new IllegalArgumentException("port must be in 1..65535");
		}
		final String finalHost = host.trim();
		final int finalPort = port;
		final String addr = finalHost + ":" + finalPort;

		runOnClient(client, () -> {
			client.getFramerateLimitTracker().onInputReceived();
			if (client.gui.screen() != null) {
				client.gui.setScreen(null);
			}
			ConnectScreen.startConnecting(
				null,
				client,
				ServerAddress.parseString(addr),
				new ServerData("QA", addr, ServerData.Type.OTHER),
				false,
				null
			);
			return Boolean.TRUE;
		}, 5000L);

		JsonObject out = new JsonObject();
		out.addProperty("ok", true);
		out.addProperty("host", finalHost);
		out.addProperty("port", finalPort);
		return Response.ok(out);
	}

	private static Response handleDisconnect(JsonObject unused) throws Exception {
		Minecraft client = requireClient();
		CONTROL_STATE.clear();
		CompletableFuture<Boolean> done = new CompletableFuture<>();
		client.execute(() -> {
			try {
				client.getFramerateLimitTracker().onInputReceived();
				if (client.level != null || client.getConnection() != null) {
					client.disconnect(new TitleScreen(), false);
				} else {
					client.gui.setScreen(new TitleScreen());
				}
				done.complete(Boolean.TRUE);
			} catch (Throwable t) {
				done.completeExceptionally(t);
			}
		});
		done.get(5000L, TimeUnit.MILLISECONDS);
		JsonObject out = new JsonObject();
		out.addProperty("ok", true);
		return Response.ok(out);
	}

	private static Response handleCommand(JsonObject body) throws Exception {
		Minecraft client = requireClient();
		String rawCmd = optString(body, "command");
		String rawChat = optString(body, "chat");
		if ((rawCmd == null || rawCmd.isBlank()) && (rawChat == null || rawChat.isBlank())) {
			throw new IllegalArgumentException("Provide non-empty 'command' or 'chat'");
		}
		String strippedCmd = rawCmd == null ? null : stripLeadingSlashes(rawCmd.trim());

		return runOnClient(client, () -> {
			ClientPacketListener conn = client.getConnection();
			if (conn == null) {
				throw new IllegalStateException("Client is not connected to a server");
			}
			client.getFramerateLimitTracker().onInputReceived();
			JsonObject out = new JsonObject();
			out.addProperty("ok", true);
			if (strippedCmd != null && !strippedCmd.isEmpty()) {
				conn.sendCommand(strippedCmd);
				out.addProperty("sentCommand", strippedCmd);
			}
			if (rawChat != null && !rawChat.isBlank()) {
				conn.sendChat(rawChat);
				out.addProperty("sentChat", rawChat);
			}
			return Response.ok(out);
		}, 5000L);
	}

	private static Response handleLook(JsonObject body) throws Exception {
		Minecraft client = requireClient();
		Float explicitYaw = optFloat(body, "yaw");
		Float explicitPitch = optFloat(body, "pitch");
		double[] aimWorld = optVec3(body, "aimWorld");
		Integer aimVehicleId = optInt(body, "aimVehicleId");
		float aimOffsetY = optFloat(body, "aimOffsetY") != null ? optFloat(body, "aimOffsetY") : 1.5f;

		if (explicitYaw == null && explicitPitch == null && aimWorld == null && aimVehicleId == null) {
			throw new IllegalArgumentException("Provide yaw/pitch, aimWorld, or aimVehicleId");
		}

		return runOnClient(client, () -> {
			LocalPlayer player = client.player;
			if (player == null || client.level == null) {
				throw new IllegalStateException("Client is not in world");
			}
			float targetYaw = explicitYaw != null ? explicitYaw : player.getYRot();
			float targetPitch = explicitPitch != null ? explicitPitch : player.getXRot();

			double[] worldTarget = aimWorld;
			if (aimVehicleId != null) {
				VehicleClientEntity veh = Sector0ClientMod.worldState().vehicle(aimVehicleId).orElse(null);
				if (veh == null) {
					throw new IllegalStateException("Vehicle not found: " + aimVehicleId);
				}
				double[] vp = veh.currState().pos();
				worldTarget = new double[] { vp[0], vp[1] + aimOffsetY, vp[2] };
			}
			if (worldTarget != null) {
				Vec3 origin = resolveLookOrigin(client, player);
				float[] angles = computeLookAngles(
					worldTarget[0] - origin.x,
					worldTarget[1] - origin.y,
					worldTarget[2] - origin.z
				);
				targetYaw = explicitYaw != null ? explicitYaw : angles[0];
				targetPitch = explicitPitch != null ? explicitPitch : angles[1];
			}

			float clampedPitch = Math.clamp(targetPitch, -89.9f, 89.9f);
			player.setYRot(targetYaw);
			player.setXRot(clampedPitch);
			player.yRotO = targetYaw;
			player.xRotO = clampedPitch;
			player.setYHeadRot(targetYaw);
			client.getFramerateLimitTracker().onInputReceived();

			JsonObject out = new JsonObject();
			out.addProperty("ok", true);
			out.addProperty("yaw", targetYaw);
			out.addProperty("pitch", clampedPitch);
			return Response.ok(out);
		}, 5000L);
	}

	private static Response handleControl(JsonObject body) {
		QaControlState.Command cmd = parseControlCommand(body);
		CONTROL_STATE.apply(cmd, System.currentTimeMillis());

		Integer hotbarSlot = optInt(body, "hotbarSlot");
		String shaderTier = optString(body, "shaderTier");
		double[] swapSlots = optDoubleArray(body, "swapSlots", 2);
		double[] guiMove = optDoubleArray(body, "guiMove", 2);
		double[] guiClick = optDoubleArray(body, "guiClick", 2);
		double[] guiRightClick = optDoubleArray(body, "guiRightClick", 2);
		double[] guiMousePress = optDoubleArray(body, "guiMousePress", 2);
		Boolean guiMouseRelease = optBool(body, "guiMouseRelease");
		double[] guiDrag = optDoubleArray(body, "guiDrag", 4);
		double[] guiScroll = optDoubleArray(body, "guiScroll", 3);

		Minecraft client = Minecraft.getInstance();
		if (client != null) {
			client.execute(() -> {
				client.getFramerateLimitTracker().onInputReceived();
				if (shaderTier != null && !shaderTier.isBlank()) {
					var parsed = com.sector0.client.render.Sector0ShaderConfig.ShaderTier.parseOrDefault(shaderTier, null);
					if (parsed != null) {
						com.sector0.client.render.Sector0ShaderConfig.setTier(parsed);
					}
				}
				if (cmd.closeScreen() && client.player == null) {
					client.gui.setScreen(null);
				}
				if (hotbarSlot != null && client.player != null && hotbarSlot >= 0 && hotbarSlot < 9) {
					client.player.getInventory().setSelectedSlot(hotbarSlot);
				}
				if (swapSlots != null && client.player != null && client.gameMode != null) {
					int invSlot = Math.clamp((int) Math.round(swapSlots[0]), 9, 35);
					int hbSlot = Math.clamp((int) Math.round(swapSlots[1]), 0, 8);
					client.gameMode.handleContainerInput(
						client.player.inventoryMenu.containerId, invSlot, hbSlot,
						net.minecraft.world.inventory.ContainerInput.SWAP, client.player
					);
				}
				dispatchGuiInput(client, guiMove, guiClick, guiRightClick, guiMousePress, guiMouseRelease, guiDrag, guiScroll);
			});
		}

		JsonObject out = new JsonObject();
		out.addProperty("ok", true);
		out.addProperty("active", CONTROL_STATE.isActive());
		out.addProperty("expiresAtMs", CONTROL_STATE.holdExpiresAtMs());
		return Response.ok(out);
	}

	private static void dispatchGuiInput(
		Minecraft client,
		double[] guiMove,
		double[] guiClick,
		double[] guiRightClick,
		double[] guiMousePress,
		Boolean guiMouseRelease,
		double[] guiDrag,
		double[] guiScroll
	) {
		if (guiMove != null) {
			moveGuiCursor(client, guiMove[0], guiMove[1]);
		}
		if (guiClick != null) {
			performGuiButtonClick(client, guiClick[0], guiClick[1], 1, true, true);
		}
		if (guiRightClick != null) {
			performGuiButtonClick(client, guiRightClick[0], guiRightClick[1], 3, true, true);
		}
		if (guiMousePress != null) {
			performGuiButtonClick(client, guiMousePress[0], guiMousePress[1], 1, true, false);
		}
		if (Boolean.TRUE.equals(guiMouseRelease)) {
			var win = client.getWindow();
			double gx = client.mouseHandler.getScaledXPos(win);
			double gy = client.mouseHandler.getScaledYPos(win);
			Screen screen = client.gui.screen();
			if (screen != null) {
				screen.mouseReleased(new MouseButtonEvent(gx, gy, new MouseButtonInfo(1, 0)));
			}
		}
		if (guiDrag != null) {
			double x0 = guiDrag[0], y0 = guiDrag[1], x1 = guiDrag[2], y1 = guiDrag[3];
			moveGuiCursor(client, x0, y0);
			Screen screen = client.gui.screen();
			if (screen != null) {
				MouseButtonInfo left = new MouseButtonInfo(1, 0);
				screen.mouseClicked(new MouseButtonEvent(x0, y0, left), false);
				int steps = 8;
				double prevX = x0;
				double prevY = y0;
				for (int i = 1; i <= steps; i++) {
					double t = i / (double) steps;
					double cx = x0 + (x1 - x0) * t;
					double cy = y0 + (y1 - y0) * t;
					moveGuiCursor(client, cx, cy);
					screen.mouseDragged(new MouseButtonEvent(cx, cy, left), cx - prevX, cy - prevY);
					prevX = cx;
					prevY = cy;
				}
				screen.mouseReleased(new MouseButtonEvent(x1, y1, left));
			}
		}
		if (guiScroll != null) {
			moveGuiCursor(client, guiScroll[0], guiScroll[1]);
			Screen screen = client.gui.screen();
			if (screen != null) {
				screen.mouseScrolled(guiScroll[0], guiScroll[1], 0.0, guiScroll[2]);
			}
		}
	}

	private static void moveGuiCursor(Minecraft client, double gx, double gy) {
		var win = client.getWindow();
		double rawX = gx * win.getScreenWidth() / Math.max(1.0, win.getGuiScaledWidth());
		double rawY = gy * win.getScreenHeight() / Math.max(1.0, win.getGuiScaledHeight());
		client.mouseHandler.setIgnoreFirstMove();
		client.mouseHandler.onMove(win.handle(), rawX, rawY, 0.0, 0.0);
		Screen screen = client.gui.screen();
		if (screen != null) {
			screen.mouseMoved(gx, gy);
		}
	}

	private static void performGuiButtonClick(
		Minecraft client, double gx, double gy, int button, boolean press, boolean release
	) {
		client.setLastInputType(net.minecraft.client.InputType.MOUSE);
		moveGuiCursor(client, gx, gy);
		Screen screen = client.gui.screen();
		if (screen == null) {
			return;
		}
		MouseButtonEvent ev = new MouseButtonEvent(gx, gy, new MouseButtonInfo(button, 0));
		if (press) {
			screen.mouseClicked(ev, false);
		}
		if (release) {
			screen.mouseReleased(ev);
		}
	}

	private static Response handleWait(JsonObject body) throws Exception {
		int ticks = optInt(body, "ticks") != null ? Math.clamp(optInt(body, "ticks"), 0, 1200) : 0;
		int frames = optInt(body, "frames") != null ? Math.clamp(optInt(body, "frames"), 0, 1200) : 0;
		long timeoutMs = optLong(body, "timeoutMs") != null
			? Math.clamp(optLong(body, "timeoutMs"), 100L, 60_000L)
			: 15_000L;

		long t0 = System.currentTimeMillis();
		CompletableFuture<Long> tf = TELEMETRY.waitForTicks(ticks);
		CompletableFuture<Long> ff = TELEMETRY.waitForFrames(frames);
		Minecraft client = Minecraft.getInstance();
		if (client != null) {
			client.execute(() -> client.getFramerateLimitTracker().onInputReceived());
		}
		CompletableFuture.allOf(tf, ff).get(timeoutMs, TimeUnit.MILLISECONDS);

		JsonObject out = new JsonObject();
		out.addProperty("ok", true);
		out.addProperty("tickCount", TELEMETRY.tickCount());
		out.addProperty("frameCount", TELEMETRY.frameCount());
		out.addProperty("elapsedMs", Math.max(0L, System.currentTimeMillis() - t0));
		return Response.ok(out);
	}

	private static Response handleScreenshot(JsonObject body) throws Exception {
		Minecraft client = requireClient();
		Integer rawDownscale = optInt(body, "downscale");
		int downscale = rawDownscale != null ? rawDownscale : 1;
		if (downscale != 1 && downscale != 2) {
			throw new IllegalArgumentException("downscale must be 1 or 2");
		}
		int waitFrames = optInt(body, "waitFrames") != null ? Math.clamp(optInt(body, "waitFrames"), 0, 60) : 1;
		String pathStr = optString(body, "path");
		Path outPath;
		if (pathStr != null && !pathStr.isBlank()) {
			outPath = Path.of(pathStr.trim());
		} else {
			long seq = SCREENSHOT_SEQ.incrementAndGet();
			outPath = client.gameDirectory.toPath()
				.resolve("screenshots")
				.resolve("qa-" + System.currentTimeMillis() + "-" + seq + ".png");
		}

		CompletableFuture<ScreenshotResult> fut = TELEMETRY.queueScreenshot(outPath, downscale, waitFrames);
		client.execute(() -> client.getFramerateLimitTracker().onInputReceived());
		ScreenshotResult res = fut.get(15_000L, TimeUnit.MILLISECONDS);

		JsonObject out = new JsonObject();
		out.addProperty("ok", true);
		out.addProperty("path", res.path());
		out.addProperty("width", res.width());
		out.addProperty("height", res.height());
		out.addProperty("bytes", res.bytes());
		out.addProperty("frameIndex", res.frameIndex());
		return Response.ok(out);
	}

	static QaControlState.Command parseControlCommand(JsonObject body) {
		return QaControlState.Command.builder()
			.holdMs(optLong(body, "holdMs"))
			.throttle(optFloat(body, "throttle"))
			.steer(optFloat(body, "steer"))
			.brake(optBool(body, "brake"))
			.forward(optBool(body, "forward"))
			.backward(optBool(body, "backward"))
			.left(optBool(body, "left"))
			.right(optBool(body, "right"))
			.jump(optBool(body, "jump"))
			.sprint(optBool(body, "sprint"))
			.sneak(optBool(body, "sneak"))
			.firePrimary(optBool(body, "firePrimary"))
			.fireSecondary(optBool(body, "fireSecondary"))
			.shiftHeld(optBool(body, "shiftHeld"))
			.pttHeld(optBool(body, "pttHeld"))
			.useItem(Boolean.TRUE.equals(optBool(body, "useItem")))
			.cabDoors(Boolean.TRUE.equals(optBool(body, "cabDoors")))
			.ewToggle(Boolean.TRUE.equals(optBool(body, "ewToggle")))
			.enterExit(Boolean.TRUE.equals(optBool(body, "enterExit")))
			.seatNext(Boolean.TRUE.equals(optBool(body, "seatNext")))
			.seatPrev(Boolean.TRUE.equals(optBool(body, "seatPrev")))
			.opticsToggle(Boolean.TRUE.equals(optBool(body, "opticsToggle")))
			.zoomCycle(Boolean.TRUE.equals(optBool(body, "zoomCycle")))
			.sensorToggle(Boolean.TRUE.equals(optBool(body, "sensorToggle")))
			.lrfPing(Boolean.TRUE.equals(optBool(body, "lrfPing")))
			.smoke(Boolean.TRUE.equals(optBool(body, "smoke")))
			.fpe(Boolean.TRUE.equals(optBool(body, "fpe")))
			.headlights(Boolean.TRUE.equals(optBool(body, "headlights")))
			.stabilizer(Boolean.TRUE.equals(optBool(body, "stabilizer")))
			.repair(Boolean.TRUE.equals(optBool(body, "repair")))
			.ess(Boolean.TRUE.equals(optBool(body, "ess")))
			.hunterKiller(Boolean.TRUE.equals(optBool(body, "hunterKiller")))
			.commanderSlew(Boolean.TRUE.equals(optBool(body, "commanderSlew")))
			.irSpotlight(Boolean.TRUE.equals(optBool(body, "irSpotlight")))
			.ammoSlot(optInt(body, "ammoSlot"))
			.togglePerspective(Boolean.TRUE.equals(optBool(body, "togglePerspective")))
			.openPauseScreen(Boolean.TRUE.equals(optBool(body, "openPauseScreen")))
			.closeScreen(Boolean.TRUE.equals(optBool(body, "closeScreen")))
			.clear(Boolean.TRUE.equals(optBool(body, "clear")))
			.build();
	}

	/**
	 * Converts a world-space delta vector into Minecraft {@code (yawDeg, pitchDeg)}.
	 */
	static float[] computeLookAngles(double dx, double dy, double dz) {
		double horiz = Math.hypot(dx, dz);
		float yaw = (float) Math.toDegrees(Math.atan2(-dx, dz));
		float pitch = (float) Math.clamp(Math.toDegrees(-Math.atan2(dy, Math.max(horiz, 1e-6))), -89.9, 89.9);
		return new float[] { yaw, pitch };
	}

	private static Vec3 resolveLookOrigin(Minecraft client, LocalPlayer player) {
		SeatBinding seat = Sector0ClientMod.worldState().localSeat().orElse(null);
		if (seat != null && !Sector0ClientMod.opticsState().firstPersonOptics() && !Sector0ClientMod.opticsState().isFirstPersonCab()) {
			VehicleClientEntity veh = Sector0ClientMod.worldState().vehicle(seat.vehicleId()).orElse(null);
			if (veh != null) {
				double[] p = veh.currState().pos();
				return new Vec3(p[0], p[1] + 2.5, p[2]);
			}
		}
		Camera cam = client.gameRenderer.mainCamera();
		if (cam != null && cam.isInitialized()) {
			return cam.position();
		}
		return player.getEyePosition(1.0f);
	}

	private static Minecraft requireClient() {
		Minecraft client = Minecraft.getInstance();
		if (client == null) {
			throw new IllegalStateException("Minecraft client not initialized");
		}
		return client;
	}

	private static <T> T runOnClient(Minecraft client, Supplier<T> task, long timeoutMs)
		throws InterruptedException, ExecutionException, TimeoutException {
		if (client.isSameThread()) {
			return task.get();
		}
		CompletableFuture<T> fut = new CompletableFuture<>();
		client.execute(() -> {
			try {
				fut.complete(task.get());
			} catch (Throwable t) {
				fut.completeExceptionally(t);
			}
		});
		try {
			return fut.get(timeoutMs, TimeUnit.MILLISECONDS);
		} catch (ExecutionException ex) {
			if (ex.getCause() instanceof RuntimeException re) {
				throw re;
			}
			throw ex;
		}
	}

	private static byte[] readBodyBounded(InputStream in) throws IOException {
		byte[] buf = in.readNBytes(MAX_BODY_BYTES + 1);
		return buf.length > MAX_BODY_BYTES ? null : buf;
	}

	private static void sendJson(HttpExchange ex, Response resp) throws IOException {
		byte[] payload = GSON.toJson(resp.body()).getBytes(StandardCharsets.UTF_8);
		ex.getResponseHeaders().set("Content-Type", "application/json; charset=utf-8");
		ex.getResponseHeaders().set("Cache-Control", "no-store");
		ex.sendResponseHeaders(resp.status(), payload.length);
		try (OutputStream os = ex.getResponseBody()) {
			os.write(payload);
		}
	}

	private static String stripLeadingSlashes(String raw) {
		int i = 0;
		while (i < raw.length() && raw.charAt(i) == '/') {
			i++;
		}
		return raw.substring(i);
	}

	private static String optString(JsonObject obj, String key) {
		JsonElement el = obj.get(key);
		return el != null && el.isJsonPrimitive() && el.getAsJsonPrimitive().isString() ? el.getAsString() : null;
	}

	private static Boolean optBool(JsonObject obj, String key) {
		JsonElement el = obj.get(key);
		return el != null && el.isJsonPrimitive() && el.getAsJsonPrimitive().isBoolean() ? el.getAsBoolean() : null;
	}

	private static Integer optInt(JsonObject obj, String key) {
		JsonElement el = obj.get(key);
		if (el != null && el.isJsonPrimitive() && el.getAsJsonPrimitive().isNumber()) {
			return el.getAsInt();
		}
		return null;
	}

	private static Long optLong(JsonObject obj, String key) {
		JsonElement el = obj.get(key);
		if (el != null && el.isJsonPrimitive() && el.getAsJsonPrimitive().isNumber()) {
			return el.getAsLong();
		}
		return null;
	}

	private static Float optFloat(JsonObject obj, String key) {
		JsonElement el = obj.get(key);
		if (el != null && el.isJsonPrimitive() && el.getAsJsonPrimitive().isNumber()) {
			return el.getAsFloat();
		}
		return null;
	}

	private static double[] optVec3(JsonObject obj, String key) {
		JsonElement el = obj.get(key);
		if (el == null || el.isJsonNull()) {
			return null;
		}
		if (!el.isJsonArray()) {
			throw new IllegalArgumentException(key + " must be a 3-element array");
		}
		JsonArray arr = el.getAsJsonArray();
		if (arr.size() != 3) {
			throw new IllegalArgumentException(key + " must have length 3");
		}
		return new double[] { arr.get(0).getAsDouble(), arr.get(1).getAsDouble(), arr.get(2).getAsDouble() };
	}

	private static double[] optDoubleArray(JsonObject obj, String key, int expectedLen) {
		JsonElement el = obj.get(key);
		if (el == null || el.isJsonNull()) {
			return null;
		}
		if (!el.isJsonArray()) {
			throw new IllegalArgumentException(key + " must be a " + expectedLen + "-element array");
		}
		JsonArray arr = el.getAsJsonArray();
		if (arr.size() != expectedLen) {
			throw new IllegalArgumentException(key + " must have length " + expectedLen);
		}
		double[] out = new double[expectedLen];
		for (int i = 0; i < expectedLen; i++) {
			out[i] = arr.get(i).getAsDouble();
		}
		return out;
	}
}

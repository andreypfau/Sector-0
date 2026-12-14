package com.sector0.client.net;

import com.sector0.client.protocol.Sector0Codec;
import com.sector0.client.protocol.Sector0Messages.ClientMessage;
import com.sector0.client.protocol.Sector0Messages.ServerMessage;
import com.sector0.client.protocol.Sector0Messages.StrategicViewCenter;
import com.sector0.client.protocol.Sector0ProtocolException;
import com.sector0.client.state.ClientWorldState;
import java.util.Objects;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayNetworking;
import net.fabricmc.fabric.api.networking.v1.PayloadTypeRegistry;
import net.minecraft.client.Minecraft;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

/**
 * Registers the {@code sector0:v1} Fabric networking channel and bridges frames to {@link ClientWorldState}.
 */
public final class Sector0Network {
	private static final Logger LOGGER = LoggerFactory.getLogger("sector0");

	private Sector0Network() {
	}

	public static void register(ClientWorldState state) {
		Objects.requireNonNull(state, "state");

		PayloadTypeRegistry.clientboundPlay().register(Sector0Payload.TYPE, Sector0Payload.STREAM_CODEC);
		PayloadTypeRegistry.serverboundPlay().register(Sector0Payload.TYPE, Sector0Payload.STREAM_CODEC);

		PayloadTypeRegistry.clientboundPlay().register(EnvironmentPayload.TYPE, EnvironmentPayload.CODEC);
		PayloadTypeRegistry.serverboundPlay().register(EnvironmentPayload.TYPE, EnvironmentPayload.CODEC);
		ClientPlayNetworking.registerGlobalReceiver(EnvironmentPayload.TYPE, (payload, context) -> {
			try {
				var snapshot = Sector0Codec.decodeEnvironment(payload.bytes());
				context.client().execute(() -> state.applyEnvironment(snapshot));
			} catch (Sector0ProtocolException e) {
				LOGGER.warn("Dropping malformed environment snapshot: {}", e.getMessage());
			}
		});
		// Re-subscribe on dimension replacement, including a respawn in the same dimension.
		ClientTickEvents.END_CLIENT_TICK.register(new ClientTickEvents.EndTick() {
			private net.minecraft.client.multiplayer.ClientLevel level;

			@Override public void onEndTick(Minecraft client) {
				if (level == client.level) return;
				level = client.level;
				if (level == null || client.getConnection() == null) return;
				try {
					ClientPlayNetworking.send(new EnvironmentPayload(Sector0Codec.environmentSubscribe(state.beginEnvironment())));
				} catch (Sector0ProtocolException e) {
					LOGGER.warn("Cannot subscribe to environment: {}", e.getMessage());
				}
			}
		});

		ClientPlayNetworking.registerGlobalReceiver(Sector0Payload.TYPE, (payload, context) -> {
			byte[] bytes = payload.bytes();
			if (bytes.length == 0) {
				return;
			}
			final ServerMessage msg;
			try {
				msg = Sector0Codec.decodeServer(bytes);
			} catch (Sector0ProtocolException e) {
				LOGGER.warn("Dropping malformed sector0:v1 frame ({} bytes): {}", bytes.length, e.getMessage());
				return;
			}
			Runnable apply = () -> state.apply(msg, System.currentTimeMillis(), System.nanoTime());
			if (context.client().isSameThread()) {
				apply.run();
			} else {
				context.client().execute(apply);
			}
		});

		ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> {
			if (client.isSameThread()) {
				state.clear();
			} else {
				client.execute(state::clear);
			}
		});
	}

	public static void send(ClientMessage msg) {
		Minecraft mc;
		try {
			mc = Minecraft.getInstance();
		} catch (Throwable ignored) {
			return;
		}
		if (mc == null || mc.getConnection() == null) {
			return;
		}
		final byte[] bytes;
		try {
			bytes = Sector0Codec.encodeClient(msg);
		} catch (Sector0ProtocolException e) {
			LOGGER.warn("Dropping invalid outbound sector0:v1 message: {}", e.getMessage());
			return;
		}
		ClientPlayNetworking.send(new Sector0Payload(bytes));
	}

	public static void sendStrategicViewCenter(boolean active, int chunkX, int chunkZ, int radius) {
		send(new StrategicViewCenter(active, chunkX, chunkZ, Math.clamp(radius, 0, 255)));
	}
}

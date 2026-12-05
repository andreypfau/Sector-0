package com.sector0.client.net;

import com.sector0.client.protocol.Sector0Limits;
import java.util.Arrays;
import java.util.Objects;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

/**
 * Raw-bytes {@link CustomPacketPayload} for {@code sector0:v1}, without any extra VarInt length prefix.
 */
public record Sector0Payload(byte[] bytes) implements CustomPacketPayload {
	private static final Logger LOGGER = LoggerFactory.getLogger("sector0");

	public static final CustomPacketPayload.Type<Sector0Payload> TYPE =
		new CustomPacketPayload.Type<>(Identifier.parse(Sector0Limits.CHANNEL));

	public static final StreamCodec<RegistryFriendlyByteBuf, Sector0Payload> STREAM_CODEC =
		CustomPacketPayload.codec(Sector0Payload::write, Sector0Payload::read);

	public Sector0Payload {
		Objects.requireNonNull(bytes, "bytes");
	}

	@Override
	public boolean equals(Object o) {
		return o instanceof Sector0Payload other && Arrays.equals(bytes, other.bytes);
	}

	@Override
	public int hashCode() {
		return Arrays.hashCode(bytes);
	}

	@Override
	public String toString() {
		return "Sector0Payload[length=" + bytes.length + "]";
	}

	@Override
	public Type<? extends CustomPacketPayload> type() {
		return TYPE;
	}

	private void write(RegistryFriendlyByteBuf buf) {
		buf.writeBytes(bytes);
	}

	private static Sector0Payload read(RegistryFriendlyByteBuf buf) {
		int len = buf.readableBytes();
		if (len > Sector0Limits.MAX_CLIENTBOUND_FRAME) {
			// Consume and drop oversized frames here so Netty stays alive without allocating >262 KiB.
			buf.skipBytes(len);
			LOGGER.warn(
				"Dropping oversized sector0:v1 clientbound frame: {} bytes (max {})",
				len,
				Sector0Limits.MAX_CLIENTBOUND_FRAME
			);
			return new Sector0Payload(new byte[0]);
		}
		byte[] bytes = new byte[len];
		buf.readBytes(bytes);
		return new Sector0Payload(bytes);
	}
}

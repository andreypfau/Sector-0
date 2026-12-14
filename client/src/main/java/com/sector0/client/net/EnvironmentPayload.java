package com.sector0.client.net;

import com.sector0.client.protocol.Sector0Limits;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.common.custom.CustomPacketPayload;
import net.minecraft.resources.Identifier;

/** Additional play payload. The regular channel still handles all game actions. */
record EnvironmentPayload(byte[] bytes) implements CustomPacketPayload {
    static final Type<EnvironmentPayload> TYPE = new Type<>(Identifier.parse(Sector0Limits.ENVIRONMENT_CHANNEL));
    static final StreamCodec<RegistryFriendlyByteBuf, EnvironmentPayload> CODEC =
        CustomPacketPayload.codec(EnvironmentPayload::write, EnvironmentPayload::read);

    @Override public Type<EnvironmentPayload> type() {
        return TYPE;
    }

    private void write(RegistryFriendlyByteBuf buf) {
        buf.writeBytes(bytes);
    }

    private static EnvironmentPayload read(RegistryFriendlyByteBuf buf) {
        int n = buf.readableBytes();
        if (n > Sector0Limits.MAX_ENVIRONMENT_BYTES) {
            buf.skipBytes(n);
            return new EnvironmentPayload(new byte[0]);
        }
        byte[] data = new byte[n];
        buf.readBytes(data);
        return new EnvironmentPayload(data);
    }
}

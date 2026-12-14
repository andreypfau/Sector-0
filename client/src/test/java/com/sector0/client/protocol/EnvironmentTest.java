package com.sector0.client.protocol;

import static org.junit.jupiter.api.Assertions.*;

import com.sector0.client.protocol.Sector0Messages.EnvironmentCloud;
import com.sector0.client.protocol.Sector0Messages.EnvironmentSnapshot;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.HexFormat;
import java.util.List;
import java.util.Optional;
import org.junit.jupiter.api.Test;

class EnvironmentTest {
    private static byte[] fixture() throws Exception {
        return HexFormat.of().parseHex(Files.readString(Path.of("../crates/sector0_protocol/tests/fixtures/environment-v1.hex")).trim());
    }

    @Test
    void rustGoldenSharesTheLegacyEventBody() throws Exception {
        byte[] frame = fixture();
        EnvironmentSnapshot m = Sector0Codec.decodeEnvironment(frame);
        assertEquals(0x11223344, m.generation());
        assertEquals(-1, m.sequence());
        assertEquals(0x89abcdef, m.decor());
        EnvironmentCloud c = m.clouds().getFirst();
        assertEquals(32, c.ageTicks());
        assertTrue(c.density().isEmpty());
        assertEquals(3.5, c.event().center()[2]);
        assertArrayEquals(frame, Sector0Codec.encodeEnvironment(m));
        byte[] old = Arrays.copyOfRange(frame, 11, 67);
        old[0] = 0;
        old[1] = 2;
        old[2] = 8;
        assertArrayEquals(old, Sector0Codec.encodeServer(c.event()));
        assertEquals(c.event(), Sector0Codec.decodeServer(old));
        assertArrayEquals(new byte[]{1,17,34,51,68}, Sector0Codec.environmentSubscribe(m.generation()));
        assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.environmentSubscribe(0));
    }

    @Test
    void densityAndClearRoundtrip() throws Exception {
        EnvironmentSnapshot m = Sector0Codec.decodeEnvironment(fixture());
        byte[] pixels = new byte[Sector0Limits.DENSITY_CELLS];
        for (int i = 0; i < pixels.length; i++) pixels[i] = (byte)i;
        var cloud = new EnvironmentCloud(m.clouds().getFirst().event(), 0, Optional.of(pixels));
        var state = new EnvironmentSnapshot(1, 0, 0, List.of(cloud));
        byte[] encoded = Sector0Codec.encodeEnvironment(state);
        assertEquals(70 + 512, encoded.length);
        assertArrayEquals(pixels, Sector0Codec.decodeEnvironment(encoded).clouds().getFirst().density().orElseThrow());
        var clear = new EnvironmentSnapshot(2, 0, 0, List.of());
        assertEquals(clear, Sector0Codec.decodeEnvironment(Sector0Codec.encodeEnvironment(clear)));
        assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeEnvironment(
            new EnvironmentSnapshot(1, 2, 3, List.of(cloud, cloud))));
    }

    @Test
    void malformedPacketsCannotPartiallyApply() throws Exception {
        byte[] frame = fixture();
        for (int len = 0; len <= frame.length + 1; len++) {
            if (len == frame.length) continue;
            byte[] bad = Arrays.copyOf(frame, len);
            assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeEnvironment(bad));
        }
        for (int i : new int[]{0,13,22,30,38,46,50,54,58,62,66,67,69}) {
            byte[] bad = frame.clone();
            bad[i] = (byte)0xff;
            if (i >= 22 && i <= 62) bad[i+1] = (byte)0xff;
            assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeEnvironment(bad));
        }
        byte[] duplicate = Arrays.copyOf(frame, 126);
        System.arraycopy(frame, 14, duplicate, 70, 56);
        duplicate[13] = 2;
        assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeEnvironment(duplicate));
    }
}

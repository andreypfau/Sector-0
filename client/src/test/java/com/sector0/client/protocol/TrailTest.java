package com.sector0.client.protocol;

import static org.junit.jupiter.api.Assertions.*;

import com.sector0.client.protocol.Sector0Messages.TrailDelta;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.HexFormat;
import java.util.List;
import org.junit.jupiter.api.Test;

class TrailTest {
    private static byte[] sample() throws Exception {
        return HexFormat.of().parseHex(Files.readString(Path.of("../crates/sector0_protocol/tests/fixtures/trail-v1.hex")).trim());
    }

    @Test
    void sameTileAgeAndSideAsRust() throws Exception {
        byte[] raw = sample();
        var m = Sector0Codec.decodeTrail(raw);
        assertEquals(-1, m.sequence());
        var first = m.add().getFirst();
        assertTrue(first.right() && first.partial());
        assertEquals(-61, first.groundY());
        assertEquals(-60.5, first.y());
        assertEquals(10, m.clock() - first.born());
        assertArrayEquals(raw, Sector0Codec.encodeTrail(m));
        var delta = new TrailDelta(1, 0, m.clock(), false, m.add(), List.of(32));
        assertEquals(delta, Sector0Codec.decodeTrail(Sector0Codec.encodeTrail(delta)));
        assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.encodeTrail(
            new TrailDelta(1, 0, m.clock(), false, m.add(), List.of(first.id()))));
    }

    @Test
    void rejectInvalidPackets() throws Exception {
        byte[] raw = sample();
        for (int n = 0; n <= raw.length+1; n++) {
            if (n == raw.length) continue;
            var bad = Arrays.copyOf(raw, n);
            assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeTrail(bad));
        }
        for (int i : new int[]{0, 13, 14, 20, 28, 36, 44, 52, 53}) {
            byte[] bad = raw.clone();
            bad[i] = (byte)0xff;
            if (i >= 20 && i <= 44) bad[i+1] = (byte)0xff;
            assertThrows(Sector0ProtocolException.class, () -> Sector0Codec.decodeTrail(bad));
        }
    }
}

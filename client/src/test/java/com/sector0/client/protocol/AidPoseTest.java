package com.sector0.client.protocol;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;

import java.nio.ByteBuffer;
import java.util.Arrays;
import java.util.HexFormat;
import org.junit.jupiter.api.Test;

class AidPoseTest {
    private static byte[] fixture() {
        return HexFormat.of().parseHex("0000000300000005fedcba980010bf0000003fa00000bf8000000000000000000000000000003f800000be800000000000003f800000");
    }

    @Test
    void matchesRustAndPreservesUnsignedBits() {
        byte[] frame = fixture();
        AidPose p = AidPose.decode(frame);
        assertEquals(0xfedcba98, p.session());
        assertEquals(16, p.elapsed());
        assertEquals(-0.25f, p.dx());
        assertArrayEquals(frame, p.encode());
    }

    @Test
    void rejectsMalformedPackets() {
        byte[] frame = fixture();
        for (int n = 0; n <= 55; n++) {
            if (n == 54) continue;
            byte[] bad = Arrays.copyOf(frame, n);
            assertThrows(IllegalArgumentException.class, () -> AidPose.decode(bad));
        }
        for (int i = 14; i < frame.length; i += 4) {
            byte[] bad = frame.clone();
            ByteBuffer.wrap(bad).putFloat(i, Float.NaN);
            assertThrows(IllegalArgumentException.class, () -> AidPose.decode(bad));
        }
        ByteBuffer.wrap(frame).putFloat(38, 0f);
        assertThrows(IllegalArgumentException.class, () -> AidPose.decode(frame));
    }
}

package com.sector0.client.protocol;

import java.nio.ByteBuffer;

/**
 * Optional presentation-only channel. Legacy clients keep their existing
 * MedicalHoldSync behaviour and do not subscribe. Big endian, XYZW rotation.
 */
public record AidPose(int actor, int patient, int session, int elapsed,
    float x, float y, float z, float qx, float qy, float qz, float qw,
    float dx, float dy, float dz) {
    public static final String CHANNEL = "sector0:aid_pose_v1";
    public static final int FRAME_BYTES = 54;

    public AidPose {
        float norm = qx*qx + qy*qy + qz*qz + qw*qw;
        if (actor == patient || elapsed < 0 || elapsed > 65535
            || !(x*x + y*y + z*z <= 36f) || !(dx*dx + dy*dy + dz*dz <= 9f)
            || !(Math.abs(norm - 1f) <= 0.001f)) {
            throw new IllegalArgumentException("Invalid assisted pose");
        }
    }

    public static AidPose decode(byte[] data) {
        if (data.length != FRAME_BYTES) throw new IllegalArgumentException("Invalid pose length");
        ByteBuffer b = ByteBuffer.wrap(data);
        return new AidPose(b.getInt(), b.getInt(), b.getInt(), Short.toUnsignedInt(b.getShort()),
            b.getFloat(), b.getFloat(), b.getFloat(), b.getFloat(), b.getFloat(), b.getFloat(),
            b.getFloat(), b.getFloat(), b.getFloat(), b.getFloat());
    }

    public byte[] encode() {
        return ByteBuffer.allocate(FRAME_BYTES)
            .putInt(actor).putInt(patient).putInt(session).putShort((short) elapsed)
            .putFloat(x).putFloat(y).putFloat(z).putFloat(qx).putFloat(qy).putFloat(qz).putFloat(qw)
            .putFloat(dx).putFloat(dy).putFloat(dz).array();
    }
}

package com.sector0.client.radio;

import java.util.Objects;

/**
 * Bit-exact IMA-ADPCM codec mirroring {@code crates/sector0_radio/src/adpcm.rs}.
 * Encodes/decodes 640-sample (40 ms @ 16 kHz) mono frames into 320 bytes
 * (low nibble = even sample, high nibble = odd sample).
 */
public final class ImaAdpcmCodec {
	public static final int SAMPLE_RATE_HZ = 16_000;
	public static final int FRAME_MS = 40;
	public static final int FRAME_SAMPLES = 640;
	public static final int PAYLOAD_BYTES = 320;
	public static final int MAX_STEP_INDEX = 88;

	private static final int[] INDEX_TABLE = {
		-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8
	};

	private static final int[] STEP_TABLE = {
		7, 8, 9, 10, 11, 12, 13, 14, 16, 17,
		19, 21, 23, 25, 28, 31, 34, 37, 41, 45,
		50, 55, 60, 66, 73, 80, 88, 97, 107, 118,
		130, 143, 157, 173, 190, 209, 230, 253, 279, 307,
		337, 371, 408, 449, 494, 544, 598, 658, 724, 796,
		876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066,
		2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358,
		5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899,
		15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767
	};

	private ImaAdpcmCodec() {
	}

	public static final class State {
		public short predictor;
		public int stepIndex;

		public State() {
		}

		public State(short predictor, int stepIndex) {
			this.predictor = predictor;
			this.stepIndex = Math.clamp(stepIndex, 0, MAX_STEP_INDEX);
		}

		public void reset() {
			this.predictor = 0;
			this.stepIndex = 0;
		}
	}

	public record EncodedFrame(byte[] payload320, short startPredictor, int startStepIndex) {
		public EncodedFrame {
			Objects.requireNonNull(payload320, "payload320");
			if (payload320.length != PAYLOAD_BYTES) {
				throw new IllegalArgumentException("payload320 length must be " + PAYLOAD_BYTES);
			}
			if (startStepIndex < 0 || startStepIndex > MAX_STEP_INDEX) {
				throw new IllegalArgumentException("invalid IMA-ADPCM step index: " + startStepIndex);
			}
		}
	}

	public static EncodedFrame encodeFrame640(short[] pcm640, State state) {
		Objects.requireNonNull(pcm640, "pcm640");
		Objects.requireNonNull(state, "state");
		if (pcm640.length != FRAME_SAMPLES) {
			throw new IllegalArgumentException("pcm640 length must be " + FRAME_SAMPLES + ", got " + pcm640.length);
		}
		state.stepIndex = Math.clamp(state.stepIndex, 0, MAX_STEP_INDEX);
		short startPredictor = state.predictor;
		int startStepIndex = state.stepIndex;

		byte[] out = new byte[PAYLOAD_BYTES];
		for (int i = 0; i < PAYLOAD_BYTES; i++) {
			int lo = encodeSample(pcm640[2 * i], state);
			int hi = encodeSample(pcm640[2 * i + 1], state);
			out[i] = (byte) ((lo & 0x0F) | ((hi & 0x0F) << 4));
		}
		return new EncodedFrame(out, startPredictor, startStepIndex);
	}

	public static short[] decodeFrame640(byte[] payload320, short predictor, int stepIndex) {
		Objects.requireNonNull(payload320, "payload320");
		if (payload320.length != PAYLOAD_BYTES) {
			throw new IllegalArgumentException("payload320 length must be " + PAYLOAD_BYTES + ", got " + payload320.length);
		}
		if (stepIndex < 0 || stepIndex > MAX_STEP_INDEX) {
			throw new IllegalArgumentException("invalid IMA-ADPCM step index: " + stepIndex);
		}
		State state = new State(predictor, stepIndex);
		short[] out = new short[FRAME_SAMPLES];
		for (int i = 0; i < PAYLOAD_BYTES; i++) {
			int b = payload320[i] & 0xFF;
			out[2 * i] = decodeNibble(b & 0x0F, state);
			out[2 * i + 1] = decodeNibble((b >>> 4) & 0x0F, state);
		}
		return out;
	}

	private static int encodeSample(short sample, State state) {
		int idx = Math.clamp(state.stepIndex, 0, MAX_STEP_INDEX);
		int step = STEP_TABLE[idx];
		int diff = sample - state.predictor;
		int nibble = 0;
		if (diff < 0) {
			nibble = 8;
			diff = -diff;
		}
		if (diff >= step) {
			nibble |= 4;
			diff -= step;
		}
		step >>= 1;
		if (diff >= step) {
			nibble |= 2;
			diff -= step;
		}
		step >>= 1;
		if (diff >= step) {
			nibble |= 1;
		}
		// Keep encoder/decoder predictor and stepIndex state bit-exact.
		decodeNibble(nibble, state);
		return nibble;
	}

	private static short decodeNibble(int nibble, State state) {
		int idx = Math.clamp(state.stepIndex, 0, MAX_STEP_INDEX);
		int step = STEP_TABLE[idx];
		int vpdiff = step >> 3;
		if ((nibble & 4) != 0) {
			vpdiff += step;
		}
		if ((nibble & 2) != 0) {
			vpdiff += step >> 1;
		}
		if ((nibble & 1) != 0) {
			vpdiff += step >> 2;
		}
		int predictor = state.predictor;
		if ((nibble & 8) != 0) {
			predictor -= vpdiff;
		} else {
			predictor += vpdiff;
		}
		predictor = Math.clamp(predictor, Short.MIN_VALUE, Short.MAX_VALUE);
		state.predictor = (short) predictor;
		state.stepIndex = Math.clamp(idx + INDEX_TABLE[nibble & 0x0F], 0, MAX_STEP_INDEX);
		return state.predictor;
	}
}

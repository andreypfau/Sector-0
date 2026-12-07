package com.sector0.client.radio;

import com.sector0.client.radio.ImaAdpcmCodec.EncodedFrame;
import java.util.Objects;
import java.util.Optional;
import java.util.concurrent.ConcurrentLinkedQueue;
import javax.sound.sampled.AudioFormat;
import javax.sound.sampled.AudioSystem;
import javax.sound.sampled.DataLine;
import javax.sound.sampled.LineUnavailableException;
import javax.sound.sampled.TargetDataLine;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

/**
 * 16 kHz mono microphone capture with 220 Hz HPF, -42 dBFS noise gate, AGC toward -10 dBFS,
 * 3400 Hz mic LPF, and strict graceful degradation when no audio input line exists.
 */
public final class MicrophoneCapture implements AutoCloseable {
	private static final Logger LOGGER = LoggerFactory.getLogger("sector0-radio");

	public static final AudioFormat CAPTURE_FORMAT = new AudioFormat(16_000.0f, 16, 1, true, false);
	private static final int FRAME_BYTES = ImaAdpcmCodec.FRAME_SAMPLES * 2;
	private static final int MAX_QUEUED_FRAMES = 8;

	@FunctionalInterface
	public interface LineOpener {
		TargetDataLine open(AudioFormat format) throws LineUnavailableException;
	}

	public record CapturedVoiceFrame(
		short[] pcm640,
		byte[] adpcm320,
		short startPredictor,
		int startStepIndex,
		boolean pttStartEdge,
		boolean pttEndEdge
	) {
	}

	/**
	 * Microphone conditioning chain: 220 Hz HPF -> -42 dBFS gate (15/120 ms) -> AGC (-10 dBFS) -> 3400 Hz LPF.
	 */
	public static final class MicPreProcessor {
		private static final float GATE_THRESHOLD = (float) Math.pow(10.0, -42.0 / 20.0);
		private static final float TARGET_RMS = (float) Math.pow(10.0, -10.0 / 20.0);
		private static final float GATE_ATTACK = 1.0f - (float) Math.exp(-1.0 / (0.015 * 16_000.0));
		private static final float GATE_RELEASE = 1.0f - (float) Math.exp(-1.0 / (0.120 * 16_000.0));

		private final RadioDspChain.Biquad hpf220 = RadioDspChain.Biquad.highPass(16_000.0, 220.0, 0.7071);
		private final RadioDspChain.Biquad lpf3400 = RadioDspChain.Biquad.lowPass(16_000.0, 3_400.0, 0.7071);

		private float gateEnv;
		private float gateGain;
		private float agcGain = 1.0f;

		public void reset() {
			hpf220.reset();
			lpf3400.reset();
			gateEnv = 0.0f;
			gateGain = 0.0f;
			agcGain = 1.0f;
		}

		public void processInPlace(short[] pcm640) {
			if (pcm640 == null || pcm640.length == 0) {
				return;
			}
			double sumSq = 0.0;
			float[] work = new float[pcm640.length];
			for (int i = 0; i < pcm640.length; i++) {
				float x = pcm640[i] / 32768.0f;
				x = hpf220.process(x);
				float abs = Math.abs(x);
				float envAlpha = abs > gateEnv ? GATE_ATTACK : GATE_RELEASE;
				gateEnv += (abs - gateEnv) * envAlpha;

				float targetGate = gateEnv >= GATE_THRESHOLD ? 1.0f : 0.0f;
				float gateAlpha = targetGate > gateGain ? GATE_ATTACK : GATE_RELEASE;
				gateGain += (targetGate - gateGain) * gateAlpha;

				x *= gateGain;
				work[i] = x;
				sumSq += x * (double) x;
			}

			float frameRms = (float) Math.sqrt(sumSq / pcm640.length);
			if (frameRms > GATE_THRESHOLD * 1.25f) {
				float desiredGain = Math.clamp(TARGET_RMS / frameRms, 0.4f, 6.5f);
				agcGain += (desiredGain - agcGain) * 0.22f;
			} else {
				agcGain += (1.0f - agcGain) * 0.05f;
			}

			for (int i = 0; i < work.length; i++) {
				float y = lpf3400.process(work[i] * agcGain);
				y = Float.isFinite(y) ? Math.clamp(y, -1.0f, 1.0f) : 0.0f;
				pcm640[i] = (short) Math.clamp(Math.round(y * 32767.0f), Short.MIN_VALUE, Short.MAX_VALUE);
			}
		}
	}

	private final Object stateLock = new Object();
	private final ConcurrentLinkedQueue<CapturedVoiceFrame> outboundQueue = new ConcurrentLinkedQueue<>();
	private final MicPreProcessor preProcessor = new MicPreProcessor();
	private final ImaAdpcmCodec.State adpcmState = new ImaAdpcmCodec.State();

	private final TargetDataLine line;
	private final boolean available;
	private volatile boolean transmitting;
	private volatile boolean closed;
	private boolean pendingStartEdge;
	private Thread captureThread;

	public MicrophoneCapture() {
		this(MicrophoneCapture::defaultOpenLine);
	}

	public MicrophoneCapture(LineOpener opener) {
		Objects.requireNonNull(opener, "opener");
		TargetDataLine opened = null;
		boolean ok = false;
		try {
			opened = opener.open(CAPTURE_FORMAT);
			ok = opened != null;
		} catch (LineUnavailableException | IllegalArgumentException | SecurityException ex) {
			LOGGER.warn("No microphone input line available; voice TX disabled while radio RX continues normally ({})",
				ex.getMessage());
		}
		this.line = opened;
		this.available = ok;
	}

	private static TargetDataLine defaultOpenLine(AudioFormat format) throws LineUnavailableException {
		DataLine.Info info = new DataLine.Info(TargetDataLine.class, format);
		if (!AudioSystem.isLineSupported(info)) {
			throw new LineUnavailableException("16 kHz mono TargetDataLine not supported");
		}
		TargetDataLine tdl = (TargetDataLine) AudioSystem.getLine(info);
		tdl.open(format, FRAME_BYTES * 4);
		return tdl;
	}

	public boolean isAvailable() {
		return available && !closed;
	}

	public boolean isTransmitting() {
		return transmitting && available && !closed;
	}

	public void setTransmitting(boolean tx) {
		if (!available || closed) {
			transmitting = false;
			return;
		}
		synchronized (stateLock) {
			if (tx == transmitting) {
				return;
			}
			transmitting = tx;
			if (tx) {
				pendingStartEdge = true;
				preProcessor.reset();
				adpcmState.reset();
				try {
					line.flush();
					line.start();
				} catch (RuntimeException ex) {
					LOGGER.warn("Failed to start microphone line: {}", ex.getMessage());
					transmitting = false;
					return;
				}
				if (captureThread == null || !captureThread.isAlive()) {
					Thread t = new Thread(this::runCaptureLoop, "sector0-mic-capture");
					t.setDaemon(true);
					captureThread = t;
					t.start();
				}
			} else {
				try {
					line.stop();
					line.flush();
				} catch (RuntimeException ignored) {
				}
				enqueuePttEndTail();
			}
		}
	}

	public Optional<CapturedVoiceFrame> pollEncodedFrame() {
		return Optional.ofNullable(outboundQueue.poll());
	}

	@Override
	public void close() {
		synchronized (stateLock) {
			closed = true;
			transmitting = false;
			if (line != null) {
				try {
					line.stop();
					line.close();
				} catch (RuntimeException ignored) {
				}
			}
			if (captureThread != null && captureThread != Thread.currentThread()) {
				try {
					captureThread.join(250L);
				} catch (InterruptedException ignored) {
					Thread.currentThread().interrupt();
				}
				captureThread = null;
			}
			outboundQueue.clear();
		}
	}

	private void enqueuePttEndTail() {
		short[] silence = new short[ImaAdpcmCodec.FRAME_SAMPLES];
		EncodedFrame encoded = ImaAdpcmCodec.encodeFrame640(silence, adpcmState);
		boolean startEdge = pendingStartEdge;
		pendingStartEdge = false;
		offerBounded(new CapturedVoiceFrame(
			silence, encoded.payload320(), encoded.startPredictor(), encoded.startStepIndex(), startEdge, true
		));
	}

	private void runCaptureLoop() {
		byte[] buf = new byte[FRAME_BYTES];
		while (!closed && available) {
			if (!transmitting) {
				try {
					Thread.sleep(20L);
				} catch (InterruptedException ignored) {
					break;
				}
				continue;
			}
			int readTotal = 0;
			while (readTotal < FRAME_BYTES && transmitting && !closed) {
				int n = line.read(buf, readTotal, FRAME_BYTES - readTotal);
				if (n <= 0) {
					break;
				}
				readTotal += n;
			}
			if (readTotal < FRAME_BYTES || !transmitting || closed) {
				continue;
			}
			short[] pcm = new short[ImaAdpcmCodec.FRAME_SAMPLES];
			for (int i = 0; i < pcm.length; i++) {
				int lo = buf[2 * i] & 0xFF;
				int hi = buf[2 * i + 1];
				pcm[i] = (short) ((hi << 8) | lo);
			}
			preProcessor.processInPlace(pcm);
			synchronized (stateLock) {
				if (!transmitting || closed) {
					continue;
				}
				boolean startEdge = pendingStartEdge;
				pendingStartEdge = false;
				EncodedFrame encoded = ImaAdpcmCodec.encodeFrame640(pcm, adpcmState);
				offerBounded(new CapturedVoiceFrame(
					pcm, encoded.payload320(), encoded.startPredictor(), encoded.startStepIndex(), startEdge, false
				));
			}
		}
	}

	private void offerBounded(CapturedVoiceFrame frame) {
		while (outboundQueue.size() >= MAX_QUEUED_FRAMES) {
			outboundQueue.poll();
		}
		outboundQueue.offer(frame);
	}
}

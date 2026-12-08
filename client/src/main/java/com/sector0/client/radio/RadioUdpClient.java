package com.sector0.client.radio;

import com.sector0.client.protocol.Sector0Limits;
import com.sector0.client.radio.ImaAdpcmCodec.EncodedFrame;
import java.io.IOException;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.PortUnreachableException;
import java.net.SocketTimeoutException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.Arrays;
import java.util.Iterator;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.TreeMap;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicBoolean;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

/**
 * UDP radio client implementing the {@code S0} v1 36-byte big-endian wire format,
 * 2.0 s keep-alive heartbeats, IMA-ADPCM voice transmission, and adaptive 80 ms
 * per-stream jitter buffering with short static PLC on packet loss.
 */
public final class RadioUdpClient implements AutoCloseable {
	private static final Logger LOGGER = LoggerFactory.getLogger("sector0-radio");

	public static final byte MAGIC_0 = (byte) 'S';
	public static final byte MAGIC_1 = (byte) '0';
	public static final int PROTOCOL_VERSION = 1;
	public static final int HEADER_BYTES = 36;
	public static final int MAX_PACKET_BYTES = 384;
	public static final int AUDIO_PACKET_BYTES = HEADER_BYTES + ImaAdpcmCodec.PAYLOAD_BYTES;

	public static final int PACKET_KEEP_ALIVE = 0;
	public static final int PACKET_CLIENT_VOICE_TX = 1;
	public static final int PACKET_SERVER_RADIO_RX = 2;

	public static final int SOURCE_FLAG_HANDHELD_VOICE = 1 << 0;
	public static final int SOURCE_FLAG_PTT_START_EDGE = 1 << 2;
	public static final int SOURCE_FLAG_PTT_END_EDGE = 1 << 3;

	public static final long KEEPALIVE_INTERVAL_MS = 2_000L;
	public static final int DEFAULT_JITTER_PREFILL_FRAMES = 2; // 2 * 40 ms = 80 ms

	public record StreamKey(int receiverKind, int receiverId, int streamId) {
	}

	public record UdpPacket(
		int packetKind,
		long sessionToken,
		int streamId,
		int seq,
		int freqKhz,
		int signalQU8,
		int detuneU8,
		int jammerU8,
		int sourceFlags,
		int receiverKind,
		int adpcmStepIndex,
		short adpcmPredictor,
		int receiverId,
		byte[] adpcmPayload
	) {
		public UdpPacket {
			adpcmPayload = adpcmPayload == null ? null : adpcmPayload.clone();
		}

		@Override
		public byte[] adpcmPayload() {
			return adpcmPayload == null ? null : adpcmPayload.clone();
		}

		public static UdpPacket keepAlive(long sessionToken, int seq, int freqKhz) {
			return new UdpPacket(
				PACKET_KEEP_ALIVE, sessionToken, 0, seq, freqKhz,
				0, 0, 0, 0, RadioClientState.RECEIVER_OWN_HANDHELD, 0, (short) 0, 0, null
			);
		}

		public static UdpPacket clientVoiceTx(
			long sessionToken,
			int seq,
			int freqKhz,
			int sourceFlags,
			int adpcmStepIndex,
			short adpcmPredictor,
			byte[] adpcmPayload
		) {
			return new UdpPacket(
				PACKET_CLIENT_VOICE_TX, sessionToken, 0, seq, freqKhz,
				0, 0, 0, sourceFlags, RadioClientState.RECEIVER_OWN_HANDHELD,
				adpcmStepIndex, adpcmPredictor, 0, adpcmPayload
			);
		}

		public static UdpPacket serverRadioRx(
			long sessionToken,
			int streamId,
			int seq,
			int freqKhz,
			int signalQU8,
			int detuneU8,
			int jammerU8,
			int sourceFlags,
			int receiverKind,
			int adpcmStepIndex,
			short adpcmPredictor,
			int receiverId,
			byte[] adpcmPayload
		) {
			return new UdpPacket(
				PACKET_SERVER_RADIO_RX, sessionToken, streamId, seq, freqKhz,
				signalQU8, detuneU8, jammerU8, sourceFlags, receiverKind,
				adpcmStepIndex, adpcmPredictor, receiverId, adpcmPayload
			);
		}

		@Override
		public boolean equals(Object o) {
			return o instanceof UdpPacket other
				&& packetKind == other.packetKind
				&& sessionToken == other.sessionToken
				&& streamId == other.streamId
				&& seq == other.seq
				&& freqKhz == other.freqKhz
				&& signalQU8 == other.signalQU8
				&& detuneU8 == other.detuneU8
				&& jammerU8 == other.jammerU8
				&& sourceFlags == other.sourceFlags
				&& receiverKind == other.receiverKind
				&& adpcmStepIndex == other.adpcmStepIndex
				&& adpcmPredictor == other.adpcmPredictor
				&& receiverId == other.receiverId
				&& Arrays.equals(adpcmPayload, other.adpcmPayload);
		}

		@Override
		public int hashCode() {
			return Objects.hash(
				packetKind, sessionToken, streamId, seq, freqKhz,
				signalQU8, detuneU8, jammerU8, sourceFlags, receiverKind,
				adpcmStepIndex, adpcmPredictor, receiverId, Arrays.hashCode(adpcmPayload)
			);
		}
	}

	public record DecodedAudioFrame(
		long seq,
		short[] pcm640,
		int freqKhz,
		float signalQ,
		float detune01,
		float jammer01,
		int sourceFlags,
		boolean plc
	) {
		public boolean pttStartEdge() {
			return (sourceFlags & SOURCE_FLAG_PTT_START_EDGE) != 0;
		}

		public boolean pttEndEdge() {
			return (sourceFlags & SOURCE_FLAG_PTT_END_EDGE) != 0;
		}
	}

	/**
	 * Per-stream adaptive jitter buffer with short static packet-loss concealment (PLC).
	 */
	public static final class JitterBuffer {
		private static final int MAX_BUFFERED_FRAMES = 24;
		private static final long MAX_CONCEAL_GAP = 6L;
		private static final long RESYNC_JUMP = 512L;

		private final int prefillFrames;
		private final TreeMap<Long, DecodedAudioFrame> frames = new TreeMap<>();
		private boolean primed;
		private long nextExpectedSeq;
		private long firstBufferedMs;
		private long lastActivityMs;
		private boolean hasPttEnd;
		private DecodedAudioFrame lastMeta;
		private long noiseRng = 0x9E37_79B9_7F4A_7C15L;

		public JitterBuffer() {
			this(DEFAULT_JITTER_PREFILL_FRAMES);
		}

		public JitterBuffer(int prefillFrames) {
			this.prefillFrames = Math.max(1, prefillFrames);
		}

		public synchronized void push(UdpPacket pkt, long nowMs) {
			if (pkt == null || pkt.adpcmPayload() == null) {
				return;
			}
			final short[] pcm;
			try {
				pcm = ImaAdpcmCodec.decodeFrame640(
					pkt.adpcmPayload(), pkt.adpcmPredictor(), pkt.adpcmStepIndex()
				);
			} catch (IllegalArgumentException badAdpcm) {
				return;
			}
			long seq = Integer.toUnsignedLong(pkt.seq());
			if (primed && seq + RESYNC_JUMP < nextExpectedSeq) {
				// Sequence wrapped or stream restarted cleanly.
				frames.clear();
				primed = false;
				firstBufferedMs = 0L;
			}
			while (frames.size() >= MAX_BUFFERED_FRAMES) {
				frames.pollFirstEntry();
			}
			if (frames.isEmpty()) {
				firstBufferedMs = nowMs;
			}
			lastActivityMs = nowMs;
			if ((pkt.sourceFlags() & SOURCE_FLAG_PTT_END_EDGE) != 0) {
				hasPttEnd = true;
			}
			frames.put(seq, new DecodedAudioFrame(
				seq,
				pcm,
				pkt.freqKhz(),
				(pkt.signalQU8() & 0xFF) / 255.0f,
				(pkt.detuneU8() & 0xFF) / 255.0f,
				(pkt.jammerU8() & 0xFF) / 255.0f,
				pkt.sourceFlags(),
				false
			));
		}

		public synchronized DecodedAudioFrame pollFrame(long nowMs) {
			if (frames.isEmpty()) {
				return null;
			}
			if (!primed) {
				long waitedMs = Math.max(0L, nowMs - firstBufferedMs);
				if (frames.size() < prefillFrames && !hasPttEnd && waitedMs < prefillFrames * 40L) {
					return null;
				}
				primed = true;
				nextExpectedSeq = frames.firstKey();
			}

			while (!frames.isEmpty()) {
				long firstKey = frames.firstKey();
				if (firstKey < nextExpectedSeq) {
					if (nextExpectedSeq - firstKey > RESYNC_JUMP) {
						nextExpectedSeq = firstKey;
					} else {
						frames.remove(firstKey);
						continue;
					}
				}
				break;
			}
			if (frames.isEmpty()) {
				return null;
			}

			long firstKey = frames.firstKey();
			if (firstKey == nextExpectedSeq) {
				DecodedAudioFrame f = frames.remove(firstKey);
				nextExpectedSeq++;
				lastMeta = f;
				if (frames.isEmpty() && f.pttEndEdge()) {
					primed = false;
					hasPttEnd = false;
					firstBufferedMs = 0L;
				}
				return f;
			}

			// Sequence gap detected (`firstKey > nextExpectedSeq`).
			long gap = firstKey - nextExpectedSeq;
			if (gap > MAX_CONCEAL_GAP) {
				DecodedAudioFrame f = frames.remove(firstKey);
				nextExpectedSeq = firstKey + 1L;
				lastMeta = f;
				return f;
			}

			long plcSeq = nextExpectedSeq++;
			DecodedAudioFrame ref = lastMeta != null ? lastMeta : frames.get(firstKey);
			short[] plcPcm = synthesizeShortStaticPlc(lastMeta != null ? lastMeta.pcm640() : null);
			return new DecodedAudioFrame(
				plcSeq,
				plcPcm,
				ref.freqKhz(),
				ref.signalQ(),
				ref.detune01(),
				ref.jammer01(),
				ref.sourceFlags() & SOURCE_FLAG_HANDHELD_VOICE,
				true
			);
		}

		public synchronized long lastActivityMs() {
			return lastActivityMs;
		}

		public synchronized boolean isEmpty() {
			return frames.isEmpty();
		}

		private short[] synthesizeShortStaticPlc(short[] prevPcm) {
			short[] out = new short[ImaAdpcmCodec.FRAME_SAMPLES];
			float prev = 0.0f;
			boolean hasPrev = prevPcm != null && prevPcm.length == out.length;
			for (int i = 0; i < out.length; i++) {
				long x = noiseRng;
				x ^= x << 13;
				x ^= x >>> 7;
				x ^= x << 17;
				noiseRng = x == 0L ? 1L : x;
				float white = (((x >>> 16) & 0xFFFF) / 32768.0f) - 1.0f;
				prev = prev * 0.65f + white * 0.35f;
				double t = i / (double) out.length;
				double env = Math.sin(Math.min(1.0, t * 4.0) * (Math.PI * 0.5)) * Math.exp(-3.4 * t);
				double tail = hasPrev ? prevPcm[out.length - 1 - i] * 0.38 * Math.exp(-4.2 * t) : 0.0;
				double sample = tail + prev * 950.0 * env;
				out[i] = (short) Math.clamp(Math.round(sample), Short.MIN_VALUE, Short.MAX_VALUE);
			}
			return out;
		}
	}

	private static final class UdpSession {
		final DatagramSocket socket;
		final InetAddress serverAddr;
		final int serverPort;
		final long sessionToken;
		final AtomicBoolean stopped = new AtomicBoolean(false);
		final Map<StreamKey, JitterBuffer> jitterBuffers = new ConcurrentHashMap<>();
		Thread rxThread;
		int txSeq;
		int kaSeq;

		UdpSession(DatagramSocket socket, InetAddress serverAddr, int serverPort, long sessionToken) {
			this.socket = socket;
			this.serverAddr = serverAddr;
			this.serverPort = serverPort;
			this.sessionToken = sessionToken;
		}
	}

	private final Object sessionLock = new Object();
	private final Map<StreamKey, JitterBuffer> offlineBuffers = new ConcurrentHashMap<>();
	private final ImaAdpcmCodec.State txAdpcmState = new ImaAdpcmCodec.State();

	private volatile UdpSession activeSession;

	public static byte[] encodePacket(UdpPacket pkt) {
		Objects.requireNonNull(pkt, "pkt");
		validatePacketFields(pkt);

		boolean hasPayload = pkt.packetKind() != PACKET_KEEP_ALIVE;
		if (hasPayload && pkt.adpcmPayload() == null) {
			throw new IllegalArgumentException("audio packet missing 320-byte ADPCM payload");
		}
		if (!hasPayload && pkt.adpcmPayload() != null) {
			throw new IllegalArgumentException("keep-alive packet must not carry ADPCM payload");
		}

		int size = hasPayload ? AUDIO_PACKET_BYTES : HEADER_BYTES;
		ByteBuffer buf = ByteBuffer.allocate(size).order(ByteOrder.BIG_ENDIAN);
		buf.put(MAGIC_0);
		buf.put(MAGIC_1);
		buf.put((byte) PROTOCOL_VERSION);
		buf.put((byte) pkt.packetKind());
		buf.putLong(pkt.sessionToken());
		buf.putInt(pkt.streamId());
		buf.putInt(pkt.seq());
		buf.putInt(pkt.freqKhz());
		buf.put((byte) pkt.signalQU8());
		buf.put((byte) pkt.detuneU8());
		buf.put((byte) pkt.jammerU8());
		buf.put((byte) pkt.sourceFlags());
		buf.put((byte) pkt.receiverKind());
		buf.put((byte) pkt.adpcmStepIndex());
		buf.putShort(pkt.adpcmPredictor());
		buf.putInt(pkt.receiverId());
		if (hasPayload) {
			buf.put(pkt.adpcmPayload());
		}
		return buf.array();
	}

	public static UdpPacket decodePacket(byte[] data, int length) {
		Objects.requireNonNull(data, "data");
		if (length < 0 || length > data.length) {
			throw new IllegalArgumentException("invalid packet length: " + length);
		}
		if (length > MAX_PACKET_BYTES) {
			throw new IllegalArgumentException("oversized UDP packet: " + length);
		}
		if (length < HEADER_BYTES) {
			throw new IllegalArgumentException("truncated UDP packet: " + length);
		}

		ByteBuffer buf = ByteBuffer.wrap(data, 0, length).order(ByteOrder.BIG_ENDIAN);
		byte m0 = buf.get();
		byte m1 = buf.get();
		if (m0 != MAGIC_0 || m1 != MAGIC_1) {
			throw new IllegalArgumentException("invalid UDP magic");
		}
		int version = buf.get() & 0xFF;
		if (version != PROTOCOL_VERSION) {
			throw new IllegalArgumentException("unsupported UDP version: " + version);
		}
		int packetKind = buf.get() & 0xFF;
		if (packetKind != PACKET_KEEP_ALIVE && packetKind != PACKET_CLIENT_VOICE_TX && packetKind != PACKET_SERVER_RADIO_RX) {
			throw new IllegalArgumentException("invalid packetKind: " + packetKind);
		}

		long token = buf.getLong();
		int streamId = buf.getInt();
		int seq = buf.getInt();
		int freqKhz = buf.getInt();
		int signalQ = buf.get() & 0xFF;
		int detune = buf.get() & 0xFF;
		int jammer = buf.get() & 0xFF;
		int sourceFlags = buf.get() & 0xFF;
		int receiverKind = buf.get() & 0xFF;
		if (receiverKind != RadioClientState.RECEIVER_OWN_HANDHELD
			&& receiverKind != RadioClientState.RECEIVER_VEHICLE_CAB
			&& receiverKind != RadioClientState.RECEIVER_PEER_HANDHELD) {
			throw new IllegalArgumentException("invalid receiverKind: " + receiverKind);
		}
		int stepIndex = buf.get() & 0xFF;
		short predictor = buf.getShort();
		int receiverId = buf.getInt();

		byte[] payload = null;
		int remaining = buf.remaining();
		if (packetKind == PACKET_KEEP_ALIVE) {
			if (remaining != 0) {
				throw new IllegalArgumentException("trailing bytes on KeepAlive: " + remaining);
			}
		} else {
			if (remaining != ImaAdpcmCodec.PAYLOAD_BYTES) {
				throw new IllegalArgumentException("invalid ADPCM payload length: " + remaining);
			}
			payload = new byte[ImaAdpcmCodec.PAYLOAD_BYTES];
			buf.get(payload);
		}

		UdpPacket pkt = new UdpPacket(
			packetKind, token, streamId, seq, freqKhz,
			signalQ, detune, jammer, sourceFlags, receiverKind,
			stepIndex, predictor, receiverId, payload
		);
		validatePacketFields(pkt);
		return pkt;
	}

	private static void validatePacketFields(UdpPacket pkt) {
		if (pkt.packetKind() != PACKET_KEEP_ALIVE
			&& pkt.packetKind() != PACKET_CLIENT_VOICE_TX
			&& pkt.packetKind() != PACKET_SERVER_RADIO_RX) {
			throw new IllegalArgumentException("invalid packetKind: " + pkt.packetKind());
		}
		if (pkt.adpcmStepIndex() < 0 || pkt.adpcmStepIndex() > ImaAdpcmCodec.MAX_STEP_INDEX) {
			throw new IllegalArgumentException("invalid adpcmStepIndex: " + pkt.adpcmStepIndex());
		}
		if (pkt.receiverKind() != RadioClientState.RECEIVER_OWN_HANDHELD
			&& pkt.receiverKind() != RadioClientState.RECEIVER_VEHICLE_CAB
			&& pkt.receiverKind() != RadioClientState.RECEIVER_PEER_HANDHELD) {
			throw new IllegalArgumentException("invalid receiverKind: " + pkt.receiverKind());
		}
		boolean validFreq = pkt.packetKind() == PACKET_KEEP_ALIVE
			? (pkt.freqKhz() == 0 || isValidFreqKhz(pkt.freqKhz()))
			: isValidFreqKhz(pkt.freqKhz());
		if (!validFreq) {
			throw new IllegalArgumentException("invalid frequency: " + pkt.freqKhz());
		}
	}

	private static boolean isValidFreqKhz(int freqKhz) {
		return freqKhz >= Sector0Limits.RADIO_FREQ_MIN_KHZ && freqKhz <= Sector0Limits.RADIO_FREQ_MAX_KHZ;
	}

	@FunctionalInterface
	interface SocketFactory {
		DatagramSocket create() throws IOException;
	}

	public void configureSession(InetAddress address, int udpPort, long sessionToken) {
		configureSession(address, udpPort, sessionToken, DatagramSocket::new);
	}

	void configureSession(InetAddress address, int udpPort, long sessionToken, SocketFactory socketFactory) {
		Objects.requireNonNull(address, "address");
		Objects.requireNonNull(socketFactory, "socketFactory");
		if (udpPort <= 0 || udpPort > 65535) {
			LOGGER.warn("Ignoring invalid radio UDP port {}", udpPort);
			return;
		}
		UdpSession oldToJoin = null;
		synchronized (sessionLock) {
			UdpSession cur = this.activeSession;
			if (cur != null
				&& !cur.stopped.get()
				&& !cur.socket.isClosed()
				&& Objects.equals(cur.serverAddr, address)
				&& cur.serverPort == udpPort
				&& cur.sessionToken == sessionToken) {
				return;
			}
			oldToJoin = detachSessionLocked();
			DatagramSocket sock = null;
			boolean committed = false;
			try {
				sock = socketFactory.create();
				sock.setSoTimeout(250);
				UdpSession next = new UdpSession(sock, address, udpPort, sessionToken);
				txAdpcmState.reset();
				sendKeepAlive(next, 0);

				Thread t = new Thread(() -> runIoLoop(next), "sector0-radio-udp");
				t.setDaemon(true);
				next.rxThread = t;
				this.activeSession = next;
				committed = true;
				t.start();
			} catch (IOException | RuntimeException ex) {
				LOGGER.warn("Failed to open radio UDP socket to {}:{}", address.getHostAddress(), udpPort, ex);
				this.activeSession = null;
			} finally {
				if (!committed && sock != null && !sock.isClosed()) {
					sock.close();
				}
			}
		}
		joinDetachedSession(oldToJoin);
	}

	public boolean isConnected() {
		UdpSession s = activeSession;
		return s != null && !s.stopped.get() && !s.socket.isClosed();
	}

	public void sendVoiceFrame(int freqKhz, boolean pttStart, boolean pttEnd, short[] pcm640) {
		if (!isValidFreqKhz(freqKhz) || pcm640 == null || pcm640.length != ImaAdpcmCodec.FRAME_SAMPLES) {
			return;
		}
		final DatagramSocket sock;
		final InetAddress addr;
		final int port;
		final long token;
		final int seq;
		final EncodedFrame encoded;
		synchronized (sessionLock) {
			UdpSession s = activeSession;
			if (s == null || s.stopped.get() || s.socket.isClosed() || s.sessionToken == 0L) {
				return;
			}
			if (pttStart) {
				txAdpcmState.reset();
			}
			encoded = ImaAdpcmCodec.encodeFrame640(pcm640, txAdpcmState);
			sock = s.socket;
			addr = s.serverAddr;
			port = s.serverPort;
			token = s.sessionToken;
			seq = ++s.txSeq;
		}
		int flags = SOURCE_FLAG_HANDHELD_VOICE
			| (pttStart ? SOURCE_FLAG_PTT_START_EDGE : 0)
			| (pttEnd ? SOURCE_FLAG_PTT_END_EDGE : 0);
		UdpPacket pkt = UdpPacket.clientVoiceTx(
			token, seq, freqKhz, flags,
			encoded.startStepIndex(), encoded.startPredictor(), encoded.payload320()
		);
		sendRaw(sock, addr, port, encodePacket(pkt));
	}

	public boolean hasActiveStreams() {
		return !currentBuffers().isEmpty();
	}

	public List<StreamKey> activeStreamKeys() {
		return List.copyOf(currentBuffers().keySet());
	}

	public DecodedAudioFrame pollStreamFrame(StreamKey key, long nowMs) {
		JitterBuffer jb = currentBuffers().get(key);
		return jb == null ? null : jb.pollFrame(nowMs);
	}

	public void pruneIdleStreams(long nowMs, long maxIdleMs) {
		Iterator<Map.Entry<StreamKey, JitterBuffer>> it = currentBuffers().entrySet().iterator();
		while (it.hasNext()) {
			Map.Entry<StreamKey, JitterBuffer> e = it.next();
			JitterBuffer jb = e.getValue();
			if (jb.isEmpty() && nowMs - jb.lastActivityMs() > maxIdleMs) {
				it.remove();
			}
		}
	}

	void enqueueRxPacketForTest(UdpPacket pkt, long nowMs) {
		if (pkt == null) {
			return;
		}
		StreamKey key = new StreamKey(pkt.receiverKind(), pkt.receiverId(), pkt.streamId());
		JitterBuffer jb = currentBuffers().computeIfAbsent(key, k -> new JitterBuffer());
		jb.push(pkt, nowMs);
	}

	public void disconnect() {
		final UdpSession detached;
		synchronized (sessionLock) {
			detached = detachSessionLocked();
		}
		joinDetachedSession(detached);
	}

	@Override
	public void close() {
		disconnect();
	}

	private Map<StreamKey, JitterBuffer> currentBuffers() {
		UdpSession s = activeSession;
		return s != null ? s.jitterBuffers : offlineBuffers;
	}

	private UdpSession detachSessionLocked() {
		UdpSession old = this.activeSession;
		this.activeSession = null;
		offlineBuffers.clear();
		txAdpcmState.reset();
		if (old != null) {
			old.stopped.set(true);
			old.socket.close();
			old.jitterBuffers.clear();
		}
		return old;
	}

	private static void joinDetachedSession(UdpSession detached) {
		if (detached != null && detached.rxThread != null && detached.rxThread != Thread.currentThread()) {
			try {
				detached.rxThread.join(350L);
			} catch (InterruptedException ignored) {
				Thread.currentThread().interrupt();
			}
		}
	}

	private void runIoLoop(UdpSession session) {
		byte[] recvBuf = new byte[MAX_PACKET_BYTES + 64];
		DatagramPacket dp = new DatagramPacket(recvBuf, recvBuf.length);
		long lastKeepAliveMs = System.currentTimeMillis();

		while (!session.stopped.get() && !session.socket.isClosed()) {
			long nowMs = System.currentTimeMillis();
			if (nowMs - lastKeepAliveMs >= KEEPALIVE_INTERVAL_MS) {
				sendKeepAlive(session, 0);
				lastKeepAliveMs = nowMs;
			}
			try {
				dp.setLength(recvBuf.length);
				session.socket.receive(dp);
				if (session.stopped.get()) {
					break;
				}
				UdpPacket pkt = decodePacket(dp.getData(), dp.getLength());
				if (pkt.packetKind() != PACKET_SERVER_RADIO_RX || pkt.sessionToken() != session.sessionToken) {
					continue;
				}
				StreamKey key = new StreamKey(pkt.receiverKind(), pkt.receiverId(), pkt.streamId());
				JitterBuffer jb = session.jitterBuffers.computeIfAbsent(key, k -> new JitterBuffer());
				jb.push(pkt, System.currentTimeMillis());
			} catch (SocketTimeoutException | PortUnreachableException ignoredWakeup) {
				// Expected periodic wakeup for KeepAlive & transient Windows ICMP unreachable handling.
			} catch (IllegalArgumentException malformed) {
				// Hostile or corrupted UDP packet: drop silently.
			} catch (IOException ioEx) {
				if (!session.stopped.get()) {
					LOGGER.debug("Radio UDP receive error: {}", ioEx.getMessage());
				}
				break;
			}
		}
	}

	private static void sendKeepAlive(UdpSession session, int freqKhz) {
		if (session.stopped.get() || session.socket.isClosed() || session.sessionToken == 0L) {
			return;
		}
		UdpPacket ka = UdpPacket.keepAlive(session.sessionToken, ++session.kaSeq, freqKhz);
		sendRaw(session.socket, session.serverAddr, session.serverPort, encodePacket(ka));
	}

	private static void sendRaw(DatagramSocket sock, InetAddress addr, int port, byte[] bytes) {
		try {
			sock.send(new DatagramPacket(bytes, bytes.length, addr, port));
		} catch (IOException ignored) {
		}
	}
}

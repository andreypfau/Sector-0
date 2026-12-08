package com.sector0.client.radio;

import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec.CabRadioDef;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.protocol.Sector0Messages.PeerRadioVisual;
import com.sector0.client.protocol.Sector0Messages.RadioSpectrumSnapshot;
import com.sector0.client.protocol.Sector0Messages.VehicleRadioVisual;
import com.sector0.client.radio.RadioDspChain.SpeakerProfile;
import com.sector0.client.radio.RadioUdpClient.DecodedAudioFrame;
import com.sector0.client.radio.RadioUdpClient.StreamKey;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.ClientWorldState.SeatBinding;
import com.sector0.client.state.VehicleClientEntity;
import com.sector0.client.uav.UavCameraState;
import java.util.ArrayDeque;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Iterator;
import java.util.Map;
import java.util.Objects;
import java.util.Set;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.sounds.SoundSource;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.phys.Vec3;
import org.joml.Vector3fc;
import org.lwjgl.openal.AL10;
import org.lwjgl.openal.ALC10;

/**
 * Pooled LWJGL OpenAL streaming mixer ({@code alSourceQueueBuffers}, 12 x 40 ms ring per active sink
 * with 3-frame anti-stutter pre-roll) driving {@code OwnHandheld}, spatialized {@code VehicleCab}
 * (cab-locked 3D stereo with zero F5 volume drop while seated; world-space with door occlusion outside),
 * and nearby {@code PeerHandheld} speakers while feeding the live oscilloscope ring buffer.
 */
public final class RadioOpenAlMixer {
	public static final int RING_BUFFER_COUNT = 12;
	public static final int MIN_START_BUFFERS = 3; // 120 ms OpenAL hardware cushion before alSourcePlay
	public static final long START_WAIT_TIMEOUT_MS = 140L;
	public static final float CAB_OPEN_DOOR_MAX_DIST_M = 14.0f;
	public static final float CAB_CLOSED_DOOR_MAX_DIST_M = 8.0f;
	public static final float PEER_HANDHELD_MAX_DIST_M = 7.0f;
	private static final long IDLE_STREAM_TIMEOUT_MS = 1_500L;
	private static final long ACTIVE_STREAM_HOLDOVER_MS = 450L;
	private static final int IDLE_STATIC_STREAM_ID = -1;

	private static final class AlSinkStream {
		final StreamKey key;
		final RadioDspChain dsp = new RadioDspChain();
		int sourceId;
		int[] allBuffers;
		final ArrayDeque<Integer> freeBuffers = new ArrayDeque<>(RING_BUFFER_COUNT);
		long lastActiveMs;
		long pendingStartSinceMs;
		double dspClockSec;

		AlSinkStream(StreamKey key, boolean hasOpenAl, float rolloffFactor, long nowMs) {
			this.key = key;
			this.lastActiveMs = nowMs;
			if (hasOpenAl) {
				this.sourceId = AL10.alGenSources();
				this.allBuffers = new int[RING_BUFFER_COUNT];
				AL10.alGenBuffers(this.allBuffers);
				for (int buf : this.allBuffers) {
					this.freeBuffers.addLast(buf);
				}
				AL10.alSourcef(this.sourceId, AL10.AL_ROLLOFF_FACTOR, rolloffFactor);
			} else {
				this.sourceId = 0;
				this.allBuffers = new int[0];
			}
		}

		void reclaimProcessedBuffers() {
			if (sourceId == 0 || !isOpenAlReady()) {
				return;
			}
			int processed = AL10.alGetSourcei(sourceId, AL10.AL_BUFFERS_PROCESSED);
			for (int i = 0; i < processed; i++) {
				int buf = AL10.alSourceUnqueueBuffers(sourceId);
				if (buf != 0) {
					freeBuffers.addLast(buf);
				}
			}
		}

		boolean hasQueuedAudio() {
			if (sourceId == 0 || !isOpenAlReady()) {
				return false;
			}
			int queued = AL10.alGetSourcei(sourceId, AL10.AL_BUFFERS_QUEUED);
			int state = AL10.alGetSourcei(sourceId, AL10.AL_SOURCE_STATE);
			return queued > 0 && (state == AL10.AL_PLAYING || pendingStartSinceMs > 0L);
		}

		void queuePcm16(short[] pcm640, boolean forceStartNow, long nowMs) {
			if (sourceId == 0 || freeBuffers.isEmpty() || !isOpenAlReady()) {
				return;
			}
			int state = AL10.alGetSourcei(sourceId, AL10.AL_SOURCE_STATE);
			boolean wasPlaying = state == AL10.AL_PLAYING;
			if (!wasPlaying && pendingStartSinceMs == 0L) {
				pendingStartSinceMs = nowMs;
				applyShortFadeIn(pcm640);
			}
			int buf = freeBuffers.pollFirst();
			AL10.alBufferData(buf, AL10.AL_FORMAT_MONO16, pcm640, ImaAdpcmCodec.SAMPLE_RATE_HZ);
			AL10.alSourceQueueBuffers(sourceId, buf);
			maybeStartPlayback(forceStartNow, nowMs);
		}

		void maybeStartPlayback(boolean forceStartNow, long nowMs) {
			if (sourceId == 0 || !isOpenAlReady()) {
				return;
			}
			int state = AL10.alGetSourcei(sourceId, AL10.AL_SOURCE_STATE);
			boolean playing = state == AL10.AL_PLAYING;
			if (playing) {
				pendingStartSinceMs = 0L;
				return;
			}
			int queued = AL10.alGetSourcei(sourceId, AL10.AL_BUFFERS_QUEUED);
			long waitedMs = pendingStartSinceMs > 0L ? Math.max(0L, nowMs - pendingStartSinceMs) : 0L;
			if (shouldStartOpenAlSource(false, queued, forceStartNow, waitedMs)) {
				AL10.alSourcePlay(sourceId);
				pendingStartSinceMs = 0L;
			}
		}

		void updateSpatial(
			boolean relative,
			double x,
			double y,
			double z,
			float gain,
			float refDist,
			float maxDist,
			float rolloffFactor
		) {
			if (sourceId == 0 || !isOpenAlReady()) {
				return;
			}
			AL10.alSourcei(sourceId, AL10.AL_SOURCE_RELATIVE, relative ? AL10.AL_TRUE : AL10.AL_FALSE);
			AL10.alSourcef(sourceId, AL10.AL_ROLLOFF_FACTOR, rolloffFactor);
			AL10.alSource3f(sourceId, AL10.AL_POSITION, (float) x, (float) y, (float) z);
			if (!relative) {
				AL10.alSourcef(sourceId, AL10.AL_REFERENCE_DISTANCE, refDist);
				AL10.alSourcef(sourceId, AL10.AL_MAX_DISTANCE, maxDist);
			}
			AL10.alSourcef(sourceId, AL10.AL_GAIN, Math.clamp(gain, 0.0f, 1.5f));
		}

		void destroy() {
			if (sourceId != 0 && isOpenAlReady()) {
				try {
					AL10.alSourceStop(sourceId);
					AL10.alDeleteSources(sourceId);
					if (allBuffers != null && allBuffers.length > 0) {
						AL10.alDeleteBuffers(allBuffers);
					}
				} catch (RuntimeException ignored) {
				}
			}
			sourceId = 0;
			allBuffers = null;
			freeBuffers.clear();
		}
	}

	private static final float[] ZERO_OSC_SAMPLES = new float[RadioClientState.OSCILLOSCOPE_SAMPLES];

	private final Map<StreamKey, AlSinkStream> activeStreams = new HashMap<>();
	private boolean oscZeroed = true;

	public boolean hasActiveStreams() {
		return !activeStreams.isEmpty();
	}

	public boolean isIdle() {
		return activeStreams.isEmpty() && oscZeroed;
	}

	public static float resolveRolloffFactor(int receiverKind) {
		return resolveRolloffFactor(receiverKind, false);
	}

	public static float resolveRolloffFactor(int receiverKind, boolean seatedInCab) {
		// Seated cab radio keeps 3D directional panning with 0.0f rolloff so F5 3rd-person never drops volume.
		if (receiverKind == RadioClientState.RECEIVER_VEHICLE_CAB) {
			return seatedInCab ? 0.0f : 1.0f;
		}
		// PeerHandheld applies linear distance fade in Java; keep AL rolloff at 0.0f to preserve 3D panning without double attenuation.
		return 0.0f;
	}

	static boolean shouldStartOpenAlSource(
		boolean isPlaying,
		int queuedBuffers,
		boolean forceStartNow,
		long pendingElapsedMs
	) {
		if (isPlaying || queuedBuffers <= 0) {
			return false;
		}
		return queuedBuffers >= MIN_START_BUFFERS
			|| forceStartNow
			|| pendingElapsedMs >= START_WAIT_TIMEOUT_MS;
	}

	/**
	 * Projects the rigid cab-local vector {@code (panelPos - seatEyePos)} into OpenAL listener-relative
	 * coordinates {@code (+right, +up, -forward)} so seated cab radio keeps authentic 3D spatial direction
	 * in both 1st-person and 3rd-person views with zero driving lag and zero F5 distance attenuation.
	 */
	public static double[] computeSeatedCabRelativePos(
		double[] panelPos,
		double[] seatEyePos,
		Vector3fc camForward,
		Vector3fc camUp,
		Vector3fc camLeft
	) {
		if (panelPos == null || seatEyePos == null || panelPos.length < 3 || seatEyePos.length < 3
			|| camForward == null || camUp == null || camLeft == null) {
			return new double[] {0.0, -0.15, -0.95};
		}
		double dx = panelPos[0] - seatEyePos[0];
		double dy = panelPos[1] - seatEyePos[1];
		double dz = panelPos[2] - seatEyePos[2];
		double len = Math.sqrt(dx * dx + dy * dy + dz * dz);
		if (!Double.isFinite(len) || len < 1e-4) {
			return new double[] {0.0, -0.15, -0.95};
		}
		double clampedLen = Math.clamp(len, 0.55, 1.80);
		double scale = clampedLen / len;
		dx *= scale;
		dy *= scale;
		dz *= scale;
		double relX = -(dx * camLeft.x() + dy * camLeft.y() + dz * camLeft.z());
		double relY = dx * camUp.x() + dy * camUp.y() + dz * camUp.z();
		double relZ = -(dx * camForward.x() + dy * camForward.y() + dz * camForward.z());
		if (!Double.isFinite(relX) || !Double.isFinite(relY) || !Double.isFinite(relZ)) {
			return new double[] {0.0, -0.15, -0.95};
		}
		return new double[] {relX, relY, relZ};
	}

	public static float computeVehicleCabOcclusion(boolean seatedInVehicle, double distanceM, boolean anyCabDoorOpen) {
		if (seatedInVehicle) {
			return 1.0f;
		}
		if (!Double.isFinite(distanceM) || distanceM < 0.0) {
			return 0.0f;
		}
		if (anyCabDoorOpen) {
			return distanceM <= CAB_OPEN_DOOR_MAX_DIST_M ? 0.42f : 0.0f;
		}
		return distanceM <= CAB_CLOSED_DOOR_MAX_DIST_M ? 0.14f : 0.0f;
	}

	public static float computeOwnHandheldGain(float handheldVol01, float worldDuck) {
		float v = Float.isFinite(handheldVol01) ? Math.clamp(handheldVol01, 0.0f, 1.0f) : 0.0f;
		float d = Float.isFinite(worldDuck) ? Math.clamp(worldDuck, 0.0f, 1.0f) : 1.0f;
		return v * d;
	}

	public static float computeVehicleCabGain(float cabVol01, float occlusion, float worldDuck) {
		float v = Float.isFinite(cabVol01) ? Math.clamp(cabVol01, 0.0f, 1.0f) : 0.0f;
		float o = Float.isFinite(occlusion) ? Math.clamp(occlusion, 0.0f, 1.0f) : 0.0f;
		float d = Float.isFinite(worldDuck) ? Math.clamp(worldDuck, 0.0f, 1.0f) : 1.0f;
		return v * o * d;
	}

	public static float computePeerHandheldGain(float peerVol01, double distanceM, float worldDuck) {
		if (!Float.isFinite(peerVol01) || peerVol01 <= 0.35f || !Double.isFinite(distanceM) || distanceM > PEER_HANDHELD_MAX_DIST_M) {
			return 0.0f;
		}
		float distFade = Math.clamp((float) (1.0 - distanceM / PEER_HANDHELD_MAX_DIST_M), 0.0f, 1.0f);
		float d = Float.isFinite(worldDuck) ? Math.clamp(worldDuck, 0.0f, 1.0f) : 1.0f;
		return Math.clamp(peerVol01, 0.0f, 1.0f) * 0.55f * distFade * d;
	}

	public void tick(
		Minecraft client,
		RadioClientState radioState,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		RadioUdpClient udpClient,
		float worldDuck
	) {
		tick(client, radioState, worldState, assets, udpClient, worldDuck, worldDuck);
	}

	public void tick(
		Minecraft client,
		RadioClientState radioState,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		RadioUdpClient udpClient,
		float headsetDuck,
		float worldDuck
	) {
		Objects.requireNonNull(radioState, "radioState");
		Objects.requireNonNull(worldState, "worldState");
		Objects.requireNonNull(udpClient, "udpClient");

		SeatBinding localSeat = worldState.localSeat().orElse(null);
		int seatedVehicleId = localSeat != null ? localSeat.vehicleId() : Integer.MIN_VALUE;
		boolean cabPowered = seatedVehicleId != Integer.MIN_VALUE
			&& radioState.vehicleRadio(seatedVehicleId).map(VehicleRadioVisual::powerOn).orElse(false);
		boolean hasUdpStreams = udpClient.hasActiveStreams();
		if (activeStreams.isEmpty() && !hasUdpStreams && !radioState.handheldPower() && !cabPowered) {
			if (!oscZeroed) {
				radioState.pushOscilloscopeSamples(ZERO_OSC_SAMPLES);
				oscZeroed = true;
			}
			return;
		}

		long nowMs = System.currentTimeMillis();
		boolean hasOpenAl = isOpenAlReady();
		float mcPlayersVol = (client != null && client.options != null)
			? client.options.getFinalSoundSourceVolume(SoundSource.PLAYERS)
			: 1.0f;
		double[] listenerPos = resolveListenerPos(client);

		Set<Long> activeSinkReceivers = new HashSet<>();
		float[] oscSamples = null;
		int oscPriority = -1;

		// 1) Drain incoming UDP streams and route through RadioDspChain into OpenAL ring buffers.
		for (StreamKey key : hasUdpStreams ? udpClient.activeStreamKeys() : java.util.List.<StreamKey>of()) {
			SinkMix mix = resolveSinkMix(
				key.receiverKind(), key.receiverId(), radioState, worldState, assets, client,
				listenerPos, localSeat, headsetDuck, worldDuck, mcPlayersVol
			);
			if (mix == null || mix.gain <= 0.001f) {
				// Drain buffered frames cleanly even when muted/out-of-range so jitter buffer doesn't stagnate.
				while (udpClient.pollStreamFrame(key, nowMs) != null) {
				}
				continue;
			}

			AlSinkStream stream = activeStreams.computeIfAbsent(
				key, k -> new AlSinkStream(k, hasOpenAl, mix.rolloffFactor, nowMs)
			);
			stream.reclaimProcessedBuffers();
			stream.updateSpatial(
				mix.relative, mix.x, mix.y, mix.z, mix.gain, mix.refDist, mix.maxDist, mix.rolloffFactor
			);

			boolean polledAny = false;
			int maxFramesPerTick = computeMaxFramesPerTick(hasOpenAl, stream.freeBuffers.size());
			for (int n = 0; n < maxFramesPerTick; n++) {
				DecodedAudioFrame frame = udpClient.pollStreamFrame(key, nowMs);
				if (frame == null) {
					break;
				}
				polledAny = true;
				float[] fBuf = shortsToFloats(frame.pcm640());
				if (frame.pttStartEdge() || frame.pttEndEdge()) {
					injectPttEdgeClick(fBuf, frame.pttStartEdge(), frame.pttEndEdge());
				}
				stream.dsp.processFrame(
					fBuf, mix.profile, frame.signalQ(), frame.detune01(), frame.jammer01(), mix.squelchOn, stream.dspClockSec
				);
				stream.dspClockSec += 0.04;
				short[] processedPcm = floatsToShorts(fBuf);
				stream.queuePcm16(processedPcm, frame.pttEndEdge(), nowMs);
				stream.lastActiveMs = nowMs;

				radioState.markAudioFrameHeard(
					key.receiverKind(), key.receiverId(), frame.signalQ(), frame.signalQ() >= 0.08f, nowMs
				);

				int prio = mix.oscPriority;
				if (prio >= oscPriority) {
					oscPriority = prio;
					oscSamples = fBuf;
				}
			}
			if (!polledAny) {
				stream.maybeStartPlayback(false, nowMs);
			}
			if (polledAny || stream.hasQueuedAudio() || nowMs - stream.lastActiveMs <= ACTIVE_STREAM_HOLDOVER_MS) {
				activeSinkReceivers.add(sinkKey(key.receiverKind(), key.receiverId()));
				stopIdleStaticFor(key.receiverKind(), key.receiverId());
			}
		}

		// 2) Live open-squelch / cab static floor when tuned to an empty channel with no active UDP stream.
		if (radioState.handheldPower() && !activeSinkReceivers.contains(sinkKey(RadioClientState.RECEIVER_OWN_HANDHELD, 0))) {
			RadioSpectrumSnapshot snap = radioState.spectrumSnapshot(RadioClientState.DEVICE_HANDHELD).orElse(null);
			float sigQ = snap != null ? snap.signalQ() : 0.0f;
			float det = snap != null ? snap.detune01() : 0.0f;
			float jam = snap != null ? snap.jammer01() : 0.0f;
			float gain = computeOwnHandheldGain(radioState.handheldVol(), headsetDuck) * mcPlayersVol;
			StreamKey idleKey = new StreamKey(RadioClientState.RECEIVER_OWN_HANDHELD, 0, IDLE_STATIC_STREAM_ID);
			float[] idleOut = stepIdleStaticStream(
				idleKey, SpeakerProfile.HANDHELD_SPEAKER, true, 0.0, 0.0, 0.0, gain, 1.0f, 16.0f,
				resolveRolloffFactor(RadioClientState.RECEIVER_OWN_HANDHELD, false),
				sigQ, det, jam, radioState.handheldSquelch(), hasOpenAl, nowMs
			);
			if (idleOut != null && 1 >= oscPriority) {
				oscPriority = 1;
				oscSamples = idleOut;
			}
		}

		if (seatedVehicleId != Integer.MIN_VALUE) {
			VehicleRadioVisual cab = radioState.vehicleRadio(seatedVehicleId).orElse(null);
			if (cab != null && cab.powerOn() && !activeSinkReceivers.contains(sinkKey(RadioClientState.RECEIVER_VEHICLE_CAB, seatedVehicleId))) {
				RadioSpectrumSnapshot snap = radioState.spectrumSnapshot(RadioClientState.DEVICE_VEHICLE).orElse(null);
				float sigQ = snap != null ? snap.signalQ() : 0.0f;
				float det = snap != null ? snap.detune01() : 0.0f;
				float jam = snap != null ? snap.jammer01() : 0.0f;
				SinkMix cabMix = resolveSinkMix(
					RadioClientState.RECEIVER_VEHICLE_CAB, seatedVehicleId, radioState, worldState, assets, client,
					listenerPos, localSeat, headsetDuck, worldDuck, mcPlayersVol
				);
				if (cabMix != null && cabMix.gain > 0.001f) {
					StreamKey idleKey = new StreamKey(RadioClientState.RECEIVER_VEHICLE_CAB, seatedVehicleId, IDLE_STATIC_STREAM_ID);
					float[] idleOut = stepIdleStaticStream(
						idleKey, SpeakerProfile.CAB_SPEAKER, cabMix.relative, cabMix.x, cabMix.y, cabMix.z,
						cabMix.gain, cabMix.refDist, cabMix.maxDist, cabMix.rolloffFactor,
						sigQ, det, jam, false, hasOpenAl, nowMs
					);
					if (idleOut != null && 2 >= oscPriority) {
						oscPriority = 2;
						oscSamples = idleOut;
					}
				}
			}
		}

		if (oscSamples != null) {
			radioState.pushOscilloscopeSamples(oscSamples);
			oscZeroed = false;
		} else if (activeSinkReceivers.isEmpty() && !oscZeroed) {
			radioState.pushOscilloscopeSamples(ZERO_OSC_SAMPLES);
			oscZeroed = true;
		}

		// 3) Clean up expired OpenAL sources & UDP idle streams.
		Iterator<Map.Entry<StreamKey, AlSinkStream>> it = activeStreams.entrySet().iterator();
		while (it.hasNext()) {
			Map.Entry<StreamKey, AlSinkStream> entry = it.next();
			AlSinkStream stream = entry.getValue();
			stream.reclaimProcessedBuffers();
			if (nowMs - stream.lastActiveMs > IDLE_STREAM_TIMEOUT_MS) {
				stream.destroy();
				it.remove();
			}
		}
		udpClient.pruneIdleStreams(nowMs, IDLE_STREAM_TIMEOUT_MS);
	}

	public void clear() {
		for (AlSinkStream stream : activeStreams.values()) {
			stream.destroy();
		}
		activeStreams.clear();
		oscZeroed = true;
	}

	static int computeMaxFramesPerTick(boolean hasOpenAl, int freeBufferCount) {
		return hasOpenAl ? Math.min(3, Math.max(0, freeBufferCount)) : 2;
	}

	double streamDspClockSec(StreamKey key) {
		AlSinkStream stream = activeStreams.get(key);
		return stream == null ? -1.0 : stream.dspClockSec;
	}

	private float[] stepIdleStaticStream(
		StreamKey idleKey,
		SpeakerProfile profile,
		boolean relative,
		double x, double y, double z,
		float gain,
		float refDist,
		float maxDist,
		float rolloffFactor,
		float sigQ,
		float detune01,
		float jammer01,
		boolean squelchOn,
		boolean hasOpenAl,
		long nowMs
	) {
		if (gain <= 0.001f) {
			return null;
		}
		AlSinkStream stream = activeStreams.computeIfAbsent(
			idleKey, k -> new AlSinkStream(k, hasOpenAl, rolloffFactor, nowMs)
		);
		stream.reclaimProcessedBuffers();
		stream.updateSpatial(relative, x, y, z, gain, refDist, maxDist, rolloffFactor);

		float[] latest = null;
		int queued = (hasOpenAl && stream.sourceId != 0) ? AL10.alGetSourcei(stream.sourceId, AL10.AL_BUFFERS_QUEUED) : 0;
		int needed = hasOpenAl ? Math.max(0, Math.min(3, 5 - queued)) : 1;
		for (int n = 0; n < needed; n++) {
			float[] frame = new float[ImaAdpcmCodec.FRAME_SAMPLES];
			stream.dsp.processFrame(frame, profile, sigQ, detune01, jammer01, squelchOn, stream.dspClockSec);
			stream.dspClockSec += 0.04;
			stream.queuePcm16(floatsToShorts(frame), false, nowMs);
			latest = frame;
		}
		stream.lastActiveMs = nowMs;
		return latest;
	}

	private void stopIdleStaticFor(int receiverKind, int receiverId) {
		StreamKey idleKey = new StreamKey(receiverKind, receiverId, IDLE_STATIC_STREAM_ID);
		AlSinkStream idle = activeStreams.remove(idleKey);
		if (idle != null) {
			idle.destroy();
		}
	}

	private record SinkMix(
		SpeakerProfile profile,
		boolean squelchOn,
		boolean relative,
		double x,
		double y,
		double z,
		float gain,
		float refDist,
		float maxDist,
		float rolloffFactor,
		int oscPriority
	) {
	}

	private SinkMix resolveSinkMix(
		int receiverKind,
		int receiverId,
		RadioClientState radioState,
		ClientWorldState worldState,
		VehicleAssetRegistry assets,
		Minecraft client,
		double[] listenerPos,
		SeatBinding localSeat,
		float headsetDuck,
		float worldDuck,
		float mcPlayersVol
	) {
		int seatedVehicleId = localSeat != null ? localSeat.vehicleId() : Integer.MIN_VALUE;
		if (receiverKind == RadioClientState.RECEIVER_OWN_HANDHELD) {
			if (!radioState.handheldPower()) {
				return null;
			}
			float gain = computeOwnHandheldGain(radioState.handheldVol(), headsetDuck) * mcPlayersVol;
			return new SinkMix(
				SpeakerProfile.HANDHELD_SPEAKER, radioState.handheldSquelch(),
				true, 0.0, 0.0, 0.0, gain, 1.0f, 16.0f,
				resolveRolloffFactor(RadioClientState.RECEIVER_OWN_HANDHELD, false), 3
			);
		}
		if (receiverKind == RadioClientState.RECEIVER_VEHICLE_CAB) {
			VehicleRadioVisual cab = radioState.vehicleRadio(receiverId).orElse(null);
			VehicleClientEntity veh = worldState.vehicle(receiverId).orElse(null);
			if (cab == null || !cab.powerOn() || veh == null || veh.isKnockedOut()) {
				return null;
			}
			boolean seated = seatedVehicleId == receiverId;
			double[] panelPos = resolveCabRadioWorldPos(veh, assets);
			double dist = listenerPos != null ? distance3d(listenerPos, panelPos) : 0.0;
			float occ = computeVehicleCabOcclusion(seated, dist, veh.isCabDoorOpen());
			if (occ <= 0.0f) {
				return null;
			}
			float gain = computeVehicleCabGain(cab.vol01(), occ, worldDuck) * mcPlayersVol;
			if (seated) {
				double[] rel = resolveSeatedCabRelativePos(veh, localSeat.seatId(), assets, client);
				return new SinkMix(
					SpeakerProfile.CAB_SPEAKER, false,
					true, rel[0], rel[1], rel[2],
					gain, 1.0f, CAB_OPEN_DOOR_MAX_DIST_M + 2.0f,
					resolveRolloffFactor(RadioClientState.RECEIVER_VEHICLE_CAB, true), 4
				);
			}
			return new SinkMix(
				SpeakerProfile.CAB_SPEAKER, false,
				false, panelPos[0], panelPos[1], panelPos[2],
				gain, 2.5f, CAB_OPEN_DOOR_MAX_DIST_M + 2.0f,
				resolveRolloffFactor(RadioClientState.RECEIVER_VEHICLE_CAB, false), 2
			);
		}
		if (receiverKind == RadioClientState.RECEIVER_PEER_HANDHELD) {
			PeerRadioVisual peer = radioState.peerVisual(receiverId).orElse(null);
			if (peer == null || !peer.radioPower() || client == null || client.level == null) {
				return null;
			}
			Entity entity = client.level.getEntity(receiverId);
			if (entity == null) {
				return null;
			}
			double px = entity.getX();
			double py = entity.getY() + 1.25;
			double pz = entity.getZ();
			double dist = listenerPos != null ? distance3d(listenerPos, new double[] {px, py, pz}) : 0.0;
			float peerVol = (peer.handheldVolU8() & 0xFF) / 255.0f;
			float gain = computePeerHandheldGain(peerVol, dist, worldDuck) * mcPlayersVol;
			if (gain <= 0.001f) {
				return null;
			}
			return new SinkMix(
				SpeakerProfile.HANDHELD_SPEAKER, true,
				false, px, py, pz, gain, 1.5f, PEER_HANDHELD_MAX_DIST_M + 1.0f,
				resolveRolloffFactor(RadioClientState.RECEIVER_PEER_HANDHELD, false), 0
			);
		}
		return null;
	}

	private static double[] resolveSeatedCabRelativePos(
		VehicleClientEntity veh,
		String seatId,
		VehicleAssetRegistry assets,
		Minecraft client
	) {
		if (veh == null || assets == null || client == null || client.gameRenderer == null) {
			return new double[] {0.0, -0.15, -0.95};
		}
		Camera cam = client.gameRenderer.mainCamera();
		if (cam == null || !cam.isInitialized()) {
			return new double[] {0.0, -0.15, -0.95};
		}
		try {
			VehicleAssets va = assets.get(veh.specId());
			CabRadioDef cab = va.spec().cabRadio();
			if (cab == null) {
				return new double[] {0.0, -0.15, -0.95};
			}
			// Sample panel & seat eye from the exact same InterpolatedVehiclePose so vehicle speed cancels out completely.
			InterpolatedVehiclePose pose = Sector0WorldRenderer.interpolatePose(veh, va);
			double[] panelPos = pose.toWorldPoint(cab.parentBone(), cab.centerU(), 1.85f);
			SeatDef seatDef = seatId != null ? va.spec().findSeat(seatId).orElse(null) : null;
			double[] seatEyePos = seatDef != null
				? pose.toWorldPoint(seatDef.parentBone(), seatDef.eyePos(), 2.2f)
				: pose.toWorldPoint(null, null, 2.2f);
			return computeSeatedCabRelativePos(
				panelPos, seatEyePos, cam.forwardVector(), cam.upVector(), cam.leftVector()
			);
		} catch (RuntimeException ignored) {
			return new double[] {0.0, -0.15, -0.95};
		}
	}

	public static double[] resolveCabRadioWorldPos(VehicleClientEntity veh, VehicleAssetRegistry assets) {
		if (veh == null) {
			return new double[3];
		}
		double[] basePos = veh.currState().pos();
		if (assets != null) {
			try {
				VehicleAssets va = assets.get(veh.specId());
				CabRadioDef cab = va.spec().cabRadio();
				if (cab != null) {
					InterpolatedVehiclePose pose = Sector0WorldRenderer.interpolatePose(veh, va);
					return pose.toWorldPoint(cab.parentBone(), cab.centerU(), 1.85f);
				}
			} catch (RuntimeException ignored) {
			}
		}
		return new double[] {basePos[0], basePos[1] + 1.85, basePos[2]};
	}

	private static double[] resolveListenerPos(Minecraft mc) {
		if (mc == null) {
			return null;
		}
		if (UavCameraState.shared().isActive() && mc.player != null) {
			Vec3 p = mc.player.getEyePosition();
			return new double[] {p.x, p.y, p.z};
		}
		if (mc.gameRenderer != null) {
			Camera cam = mc.gameRenderer.mainCamera();
			if (cam != null && cam.isInitialized()) {
				Vec3 p = cam.position();
				return new double[] {p.x, p.y, p.z};
			}
		}
		if (mc.player != null) {
			Vec3 p = mc.player.getEyePosition();
			return new double[] {p.x, p.y, p.z};
		}
		return null;
	}

	private static boolean isOpenAlReady() {
		try {
			return ALC10.alcGetCurrentContext() != 0L;
		} catch (Throwable t) {
			return false;
		}
	}

	private static long sinkKey(int receiverKind, int receiverId) {
		return (((long) receiverKind) << 32) | (receiverId & 0xFFFF_FFFFL);
	}

	private static double distance3d(double[] a, double[] b) {
		double dx = a[0] - b[0];
		double dy = a[1] - b[1];
		double dz = a[2] - b[2];
		return Math.sqrt(dx * dx + dy * dy + dz * dz);
	}

	private static float[] shortsToFloats(short[] src) {
		float[] dst = new float[src.length];
		for (int i = 0; i < src.length; i++) {
			dst[i] = src[i] / 32768.0f;
		}
		return dst;
	}

	private static short[] floatsToShorts(float[] src) {
		short[] dst = new short[src.length];
		for (int i = 0; i < src.length; i++) {
			float v = Float.isFinite(src[i]) ? Math.clamp(src[i], -1.0f, 1.0f) : 0.0f;
			dst[i] = (short) Math.clamp(Math.round(v * 32767.0f), Short.MIN_VALUE, Short.MAX_VALUE);
		}
		return dst;
	}

	private static void applyShortFadeIn(short[] pcm) {
		int ramp = Math.min(48, pcm.length); // 3 ms click-free fade-in on start/recovery
		for (int i = 0; i < ramp; i++) {
			float env = i / (float) ramp;
			pcm[i] = (short) Math.round(pcm[i] * env);
		}
	}

	private static void injectPttEdgeClick(float[] fBuf, boolean startEdge, boolean endEdge) {
		// Audible PTT squelch break / roger chirp heard by all receiving listeners through the speaker DSP.
		int len = Math.min(fBuf.length, 320);
		if (startEdge) {
			for (int i = 0; i < len; i++) {
				double t = i / 16_000.0;
				double env = Math.exp(-t * 140.0);
				fBuf[i] += (float) (Math.sin(2.0 * Math.PI * 1_850.0 * t) * 0.42 * env);
			}
		}
		if (endEdge) {
			int start = Math.max(0, fBuf.length - 420);
			for (int i = start; i < fBuf.length; i++) {
				double t = (i - start) / 16_000.0;
				double env = Math.sin(Math.min(1.0, t / 0.003) * Math.PI * 0.5) * Math.exp(-t * 65.0);
				fBuf[i] += (float) (Math.sin(2.0 * Math.PI * 1_320.0 * t) * 0.46 * env);
			}
		}
	}
}

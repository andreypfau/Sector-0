package com.sector0.client.radio;

import com.sector0.client.protocol.Sector0Limits;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.EwJammerRadioSync;
import com.sector0.client.protocol.Sector0Messages.PeerRadioVisual;
import com.sector0.client.protocol.Sector0Messages.RadioScanResult;
import com.sector0.client.protocol.Sector0Messages.RadioSpectrumSnapshot;
import com.sector0.client.protocol.Sector0Messages.RadioStateSync;
import com.sector0.client.protocol.Sector0Messages.RadioUdpSession;
import com.sector0.client.protocol.Sector0Messages.ServerMessage;
import com.sector0.client.protocol.Sector0Messages.VehicleRadioVisual;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;

/**
 * Thread-safe client state for handheld tactical radio, nearby vehicle cab radios,
 * peer radio visuals, EW jammers, 10 Hz spectrum snapshots, and the live 128-sample oscilloscope ring.
 */
public final class RadioClientState {
	public static final int DEVICE_HANDHELD = 0;
	public static final int DEVICE_VEHICLE = 1;
	public static final int DEVICE_JAMMER = 2;

	public static final int RECEIVER_OWN_HANDHELD = 0;
	public static final int RECEIVER_VEHICLE_CAB = 1;
	public static final int RECEIVER_PEER_HANDHELD = 2;

	public static final int SCAN_STEPPING = 0;
	public static final int SCAN_LOCKED = 1;
	public static final int SCAN_CANCELLED_OR_NOT_FOUND = 2;

	public static final int JAM_MODE_UAV_ONLY = 0;
	public static final int JAM_MODE_RADIO_NARROW = 1;
	public static final int JAM_MODE_RADIO_WIDE = 2;

	public static final int PLACEMENT_CARRIED = 0;
	public static final int PLACEMENT_GROUND_DEPLOYED = 1;
	public static final int PLACEMENT_VEHICLE_MOUNTED = 2;

	public static final int RX_KIND_NONE = 0;
	public static final int RX_KIND_STATION = 1;
	public static final int RX_KIND_VOICE = 2;

	public static final int DEFAULT_FREQ_KHZ = 88_000;
	public static final int OSCILLOSCOPE_SAMPLES = 128;

	private final Object lock = new Object();
	private final Object oscLock = new Object();

	private RadioUdpSession udpSession;
	private boolean handheldPresent;
	private boolean handheldPower;
	private int handheldFreqKhz = DEFAULT_FREQ_KHZ;
	private float handheldVol = 0.75f;
	private boolean handheldSquelch = true;
	private boolean handheldTx;
	private boolean handheldScanning;
	private boolean localPttHeld;

	private final Map<Integer, VehicleRadioVisual> nearbyVehicleRadios = new LinkedHashMap<>();
	private final Map<Integer, PeerRadioVisual> peerVisuals = new LinkedHashMap<>();
	private final Map<Integer, EwJammerEntry> jammers = new LinkedHashMap<>();
	private boolean ewJammerSyncReceived;
	private final RadioSpectrumSnapshot[] spectrumByDevice = new RadioSpectrumSnapshot[3];
	private final long[] spectrumUpdatedMs = new long[3];
	private final RadioScanResult[] scanResultByTarget = new RadioScanResult[2];

	private long lastRxActivityMs;
	private int lastRxKind = RX_KIND_NONE;
	private int lastAudioReceiverKind = -1;
	private int lastAudioReceiverId;
	private long lastAudioUpdatedMs;

	private final float[] oscRing = new float[OSCILLOSCOPE_SAMPLES];
	private int oscWriteIdx;

	public void onServerMessage(ServerMessage msg) {
		Objects.requireNonNull(msg, "msg");
		long nowMs = System.currentTimeMillis();
		switch (msg) {
			case RadioUdpSession s -> {
				synchronized (lock) {
					udpSession = s;
				}
			}
			case RadioStateSync s -> {
				synchronized (lock) {
					handheldPresent = s.handheldPresent();
					handheldPower = s.handheldPower();
					handheldFreqKhz = clampFreqKhz(s.handheldFreqKhz());
					handheldVol = clampUnit(s.handheldVol(), 0.75f);
					handheldSquelch = s.handheldSquelch();
					handheldTx = s.handheldTx();
					handheldScanning = s.handheldScanning();

					nearbyVehicleRadios.clear();
					for (VehicleRadioVisual v : s.nearbyVehicleRadios()) {
						nearbyVehicleRadios.put(v.vehicleId(), v);
					}
					peerVisuals.clear();
					for (PeerRadioVisual p : s.activePeersTx()) {
						peerVisuals.put(p.entityId(), p);
					}
				}
			}
			case RadioSpectrumSnapshot s -> {
				int dk = s.deviceKind();
				if (dk >= 0 && dk < spectrumByDevice.length) {
					synchronized (lock) {
						spectrumByDevice[dk] = s;
						spectrumUpdatedMs[dk] = nowMs;
						if (dk == DEVICE_HANDHELD && s.rxKind() != RX_KIND_NONE && s.signalQ() >= 0.08f) {
							lastRxActivityMs = nowMs;
							lastRxKind = s.rxKind();
						}
					}
				}
			}
			case RadioScanResult s -> {
				int t = s.target();
				if (t >= 0 && t < scanResultByTarget.length) {
					synchronized (lock) {
						scanResultByTarget[t] = s;
						boolean stillScanning = s.state() == SCAN_STEPPING;
						int freq = clampFreqKhz(s.currentFreqKhz());
						if (t == DEVICE_HANDHELD) {
							handheldFreqKhz = freq;
							handheldScanning = stillScanning;
						} else if (t == DEVICE_VEHICLE) {
							Integer targetVid = null;
							for (VehicleRadioVisual cur : nearbyVehicleRadios.values()) {
								if (cur.powerOn() && cur.scanning()) {
									targetVid = cur.vehicleId();
									break;
								}
							}
							if (targetVid == null) {
								for (VehicleRadioVisual cur : nearbyVehicleRadios.values()) {
									if (cur.powerOn()) {
										targetVid = cur.vehicleId();
										break;
									}
								}
							}
							if (targetVid != null) {
								VehicleRadioVisual cur = nearbyVehicleRadios.get(targetVid);
								nearbyVehicleRadios.put(targetVid, new VehicleRadioVisual(
									cur.vehicleId(), cur.powerOn(), freq, cur.vol01(), stillScanning
								));
							}
						}
					}
				}
			}
			case EwJammerRadioSync s -> {
				synchronized (lock) {
					ewJammerSyncReceived = true;
					jammers.clear();
					for (EwJammerEntry j : s.jammers()) {
						jammers.put(j.jammerId(), j);
					}
				}
			}
			default -> {
			}
		}
	}

	public void updateLocalHandheldControl(boolean powerOn, int freqKhz, float vol01, boolean squelchOn) {
		synchronized (lock) {
			handheldPower = powerOn && handheldPresent;
			handheldFreqKhz = clampFreqKhz(freqKhz);
			handheldVol = clampUnit(vol01, handheldVol);
			handheldSquelch = squelchOn;
			if (!handheldPower) {
				handheldTx = false;
				handheldScanning = false;
			}
		}
	}

	public void updateLocalVehicleControl(int vehicleId, boolean powerOn, int freqKhz, float vol01) {
		synchronized (lock) {
			VehicleRadioVisual cur = nearbyVehicleRadios.get(vehicleId);
			boolean scanning = cur != null && cur.scanning() && powerOn;
			updateLocalVehicleControl(vehicleId, powerOn, freqKhz, vol01, scanning);
		}
	}

	public void updateLocalVehicleControl(int vehicleId, boolean powerOn, int freqKhz, float vol01, boolean scanning) {
		synchronized (lock) {
			nearbyVehicleRadios.put(vehicleId, new VehicleRadioVisual(
				vehicleId, powerOn, clampFreqKhz(freqKhz), clampUnit(vol01, 0.75f), scanning && powerOn
			));
		}
	}

	public void setLocalPttHeld(boolean held) {
		synchronized (lock) {
			localPttHeld = held;
		}
	}

	public boolean isLocalPttHeld() {
		synchronized (lock) {
			return localPttHeld;
		}
	}

	public void markAudioFrameHeard(int receiverKind, int receiverId, float signalQ, boolean hasVoiceOrStation, long nowMs) {
		synchronized (lock) {
			lastAudioReceiverKind = receiverKind;
			lastAudioReceiverId = receiverId;
			lastAudioUpdatedMs = nowMs;
			if (receiverKind == RECEIVER_OWN_HANDHELD && signalQ >= 0.08f && hasVoiceOrStation) {
				lastRxActivityMs = nowMs;
			}
		}
	}

	public void pushOscilloscopeSamples(float[] pcm) {
		if (pcm == null || pcm.length == 0) {
			return;
		}
		synchronized (oscLock) {
			int start = pcm.length > OSCILLOSCOPE_SAMPLES ? pcm.length - OSCILLOSCOPE_SAMPLES : 0;
			int idx = oscWriteIdx;
			for (int i = start; i < pcm.length; i++) {
				float s = pcm[i];
				oscRing[idx] = Float.isFinite(s) ? Math.clamp(s, -1.0f, 1.0f) : 0.0f;
				idx = (idx + 1) % OSCILLOSCOPE_SAMPLES;
			}
			oscWriteIdx = idx;
		}
	}

	public void copyRecentOscilloscopeSamples(float[] dst) {
		if (dst == null || dst.length == 0) {
			return;
		}
		int count = Math.min(dst.length, OSCILLOSCOPE_SAMPLES);
		synchronized (oscLock) {
			int start = (oscWriteIdx - count + OSCILLOSCOPE_SAMPLES) % OSCILLOSCOPE_SAMPLES;
			for (int i = 0; i < count; i++) {
				dst[i] = oscRing[(start + i) % OSCILLOSCOPE_SAMPLES];
			}
		}
		for (int i = count; i < dst.length; i++) {
			dst[i] = 0.0f;
		}
	}

	public Optional<RadioUdpSession> udpSession() {
		synchronized (lock) {
			return Optional.ofNullable(udpSession);
		}
	}

	public boolean handheldPresent() {
		synchronized (lock) {
			return handheldPresent;
		}
	}

	public boolean handheldPower() {
		synchronized (lock) {
			return handheldPower;
		}
	}

	public int handheldFreqKhz() {
		synchronized (lock) {
			return handheldFreqKhz;
		}
	}

	public float handheldVol() {
		synchronized (lock) {
			return handheldVol;
		}
	}

	public boolean handheldSquelch() {
		synchronized (lock) {
			return handheldSquelch;
		}
	}

	public boolean handheldTx() {
		synchronized (lock) {
			return handheldTx || (localPttHeld && handheldPresent && handheldPower);
		}
	}

	public boolean handheldScanning() {
		synchronized (lock) {
			return handheldScanning;
		}
	}

	public boolean isHandheldReceiving(long nowMs) {
		synchronized (lock) {
			if (!handheldPower) {
				return false;
			}
			return nowMs - lastRxActivityMs <= 250L
				|| (spectrumByDevice[DEVICE_HANDHELD] != null
				&& nowMs - spectrumUpdatedMs[DEVICE_HANDHELD] <= 400L
				&& spectrumByDevice[DEVICE_HANDHELD].rxKind() != RX_KIND_NONE
				&& spectrumByDevice[DEVICE_HANDHELD].signalQ() >= 0.08f);
		}
	}

	public int lastRxKind() {
		synchronized (lock) {
			return lastRxKind;
		}
	}

	public int lastAudioReceiverKind() {
		synchronized (lock) {
			return lastAudioReceiverKind;
		}
	}

	public int lastAudioReceiverId() {
		synchronized (lock) {
			return lastAudioReceiverId;
		}
	}

	public long lastAudioUpdatedMs() {
		synchronized (lock) {
			return lastAudioUpdatedMs;
		}
	}

	public List<VehicleRadioVisual> nearbyVehicleRadios() {
		synchronized (lock) {
			return List.copyOf(nearbyVehicleRadios.values());
		}
	}

	public Optional<VehicleRadioVisual> vehicleRadio(int vehicleId) {
		synchronized (lock) {
			return Optional.ofNullable(nearbyVehicleRadios.get(vehicleId));
		}
	}

	public List<PeerRadioVisual> peerVisuals() {
		synchronized (lock) {
			return List.copyOf(peerVisuals.values());
		}
	}

	public Optional<PeerRadioVisual> peerVisual(int entityId) {
		synchronized (lock) {
			return Optional.ofNullable(peerVisuals.get(entityId));
		}
	}

	public List<EwJammerEntry> jammers() {
		synchronized (lock) {
			return List.copyOf(jammers.values());
		}
	}

	public Optional<EwJammerEntry> jammer(int jammerId) {
		synchronized (lock) {
			return Optional.ofNullable(jammers.get(jammerId));
		}
	}

	public boolean hasReceivedEwSync() {
		synchronized (lock) {
			return ewJammerSyncReceived;
		}
	}

	public Optional<EwJammerEntry> carriedJammer(int localEntityId) {
		synchronized (lock) {
			for (EwJammerEntry j : jammers.values()) {
				if (j.placementMode() == PLACEMENT_CARRIED && j.ownerEntityId() == localEntityId) {
					return Optional.of(j);
				}
			}
			return Optional.empty();
		}
	}

	public Optional<RadioSpectrumSnapshot> spectrumSnapshot(int deviceKind) {
		if (deviceKind < 0 || deviceKind >= spectrumByDevice.length) {
			return Optional.empty();
		}
		synchronized (lock) {
			return Optional.ofNullable(spectrumByDevice[deviceKind]);
		}
	}

	public long spectrumUpdatedMs(int deviceKind) {
		if (deviceKind < 0 || deviceKind >= spectrumUpdatedMs.length) {
			return 0L;
		}
		synchronized (lock) {
			return spectrumUpdatedMs[deviceKind];
		}
	}

	public Optional<RadioScanResult> scanResult(int target) {
		if (target < 0 || target >= scanResultByTarget.length) {
			return Optional.empty();
		}
		synchronized (lock) {
			return Optional.ofNullable(scanResultByTarget[target]);
		}
	}

	public void clear() {
		synchronized (lock) {
			udpSession = null;
			handheldPresent = false;
			handheldPower = false;
			handheldFreqKhz = DEFAULT_FREQ_KHZ;
			handheldVol = 0.75f;
			handheldSquelch = true;
			handheldTx = false;
			handheldScanning = false;
			localPttHeld = false;
			nearbyVehicleRadios.clear();
			peerVisuals.clear();
			jammers.clear();
			ewJammerSyncReceived = false;
			for (int i = 0; i < spectrumByDevice.length; i++) {
				spectrumByDevice[i] = null;
				spectrumUpdatedMs[i] = 0L;
			}
			for (int i = 0; i < scanResultByTarget.length; i++) {
				scanResultByTarget[i] = null;
			}
			lastRxActivityMs = 0L;
			lastRxKind = RX_KIND_NONE;
			lastAudioReceiverKind = -1;
			lastAudioReceiverId = 0;
			lastAudioUpdatedMs = 0L;
		}
		synchronized (oscLock) {
			java.util.Arrays.fill(oscRing, 0.0f);
			oscWriteIdx = 0;
		}
	}

	public static int clampFreqKhz(int freqKhz) {
		return Math.clamp(freqKhz, Sector0Limits.RADIO_FREQ_MIN_KHZ, Sector0Limits.RADIO_FREQ_MAX_KHZ);
	}

	private static float clampUnit(float v, float fallback) {
		return Float.isFinite(v) ? Math.clamp(v, 0.0f, 1.0f) : fallback;
	}
}

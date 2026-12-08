package com.sector0.client.radio;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertDoesNotThrow;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.protocol.Sector0Messages.EwJammerEntry;
import com.sector0.client.protocol.Sector0Messages.EwJammerRadioSync;
import com.sector0.client.protocol.Sector0Messages.RadioStateSync;
import com.sector0.client.protocol.Sector0Messages.VehicleRadioVisual;
import com.sector0.client.radio.ImaAdpcmCodec.EncodedFrame;
import com.sector0.client.radio.RadioDspChain.SpeakerProfile;
import com.sector0.client.radio.RadioUdpClient.DecodedAudioFrame;
import com.sector0.client.radio.RadioUdpClient.JitterBuffer;
import com.sector0.client.radio.RadioUdpClient.StreamKey;
import com.sector0.client.radio.RadioUdpClient.UdpPacket;
import com.sector0.client.state.ClientWorldState;
import java.io.IOException;
import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.net.SocketException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Set;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import javax.sound.sampled.AudioFormat;
import javax.sound.sampled.Control;
import javax.sound.sampled.Line;
import javax.sound.sampled.LineListener;
import javax.sound.sampled.LineUnavailableException;
import javax.sound.sampled.TargetDataLine;
import net.minecraft.sounds.SoundEvent;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;

class RadioAudioAndDspTest {

	private static short[] sineFrame(double freqHz, double amplitude, int frameOffset) {
		short[] out = new short[ImaAdpcmCodec.FRAME_SAMPLES];
		for (int i = 0; i < out.length; i++) {
			double idx = frameOffset * (double) ImaAdpcmCodec.FRAME_SAMPLES + i;
			double v = Math.sin(idx * 2.0 * Math.PI * freqHz / 16_000.0) * amplitude;
			out[i] = (short) Math.round(v);
		}
		return out;
	}

	private static float[] floatSineFrame(double freqHz, float amplitude, int frameOffset) {
		float[] out = new float[ImaAdpcmCodec.FRAME_SAMPLES];
		for (int i = 0; i < out.length; i++) {
			double idx = frameOffset * (double) ImaAdpcmCodec.FRAME_SAMPLES + i;
			out[i] = (float) Math.sin(idx * 2.0 * Math.PI * freqHz / 16_000.0) * amplitude;
		}
		return out;
	}

	private static double rms(float[] samples) {
		double sumSq = 0.0;
		for (float s : samples) {
			sumSq += s * (double) s;
		}
		return Math.sqrt(sumSq / Math.max(1, samples.length));
	}

	private static double rms(short[] samples) {
		double sumSq = 0.0;
		for (short s : samples) {
			double d = s;
			sumSq += d * d;
		}
		return Math.sqrt(sumSq / Math.max(1, samples.length));
	}

	@Test
	void imaAdpcmMatchesRustGoldenVectorsAndRejectsBadStepIndex() {
		short[] frame0 = sineFrame(400.0, 12_000.0, 0);
		ImaAdpcmCodec.State encState = new ImaAdpcmCodec.State((short) 0, 0);
		EncodedFrame encoded0 = ImaAdpcmCodec.encodeFrame640(frame0, encState);

		assertEquals((short) 0, encoded0.startPredictor());
		assertEquals(0, encoded0.startStepIndex());
		assertEquals(320, encoded0.payload320().length);

		byte[] expectedGolden16 = new byte[] {
			0x70, 0x77, 0x77, 0x77, 0x77, (byte) 0x80, (byte) 0x88, (byte) 0x98,
			(byte) 0x99, (byte) 0xA9, (byte) 0xBA, (byte) 0xBB, (byte) 0xAB, (byte) 0xAB, (byte) 0x9A, 0x08
		};
		byte[] actualFirst16 = new byte[16];
		System.arraycopy(encoded0.payload320(), 0, actualFirst16, 0, 16);
		assertArrayEquals(expectedGolden16, actualFirst16, "Java IMA-ADPCM must match Rust golden 16-byte vector");

		short[] decoded0 = ImaAdpcmCodec.decodeFrame640(
			encoded0.payload320(), encoded0.startPredictor(), encoded0.startStepIndex()
		);
		assertEquals(640, decoded0.length);

		double sigPow0 = 0.0;
		double errPow0 = 0.0;
		for (int i = 0; i < frame0.length; i++) {
			double s = frame0[i];
			double e = frame0[i] - (double) decoded0[i];
			sigPow0 += s * s;
			errPow0 += e * e;
		}
		double snr0 = 10.0 * Math.log10(sigPow0 / Math.max(1.0, errPow0));
		assertTrue(snr0 > 20.0, "expected IMA-ADPCM frame 0 SNR > 20 dB, got " + snr0);

		short[] frame1 = sineFrame(400.0, 12_000.0, 1);
		EncodedFrame encoded1 = ImaAdpcmCodec.encodeFrame640(frame1, encState);
		short[] decoded1 = ImaAdpcmCodec.decodeFrame640(
			encoded1.payload320(), encoded1.startPredictor(), encoded1.startStepIndex()
		);
		double sigPow1 = 0.0;
		double errPow1 = 0.0;
		for (int i = 0; i < frame1.length; i++) {
			double s = frame1[i];
			double e = frame1[i] - (double) decoded1[i];
			sigPow1 += s * s;
			errPow1 += e * e;
		}
		double snr1 = 10.0 * Math.log10(sigPow1 / Math.max(1.0, errPow1));
		assertTrue(snr1 > 25.0, "expected steady-state IMA-ADPCM SNR > 25 dB, got " + snr1);

		assertThrows(
			IllegalArgumentException.class,
			() -> ImaAdpcmCodec.decodeFrame640(encoded0.payload320(), (short) 0, 89)
		);
		assertThrows(
			IllegalArgumentException.class,
			() -> ImaAdpcmCodec.decodeFrame640(encoded0.payload320(), (short) 0, -1)
		);
	}

	@Test
	void udpJitterBufferFillsSequenceGapWithShortStaticPlcWithoutStall() {
		// Verify wire codec parity & strict rejection first.
		UdpPacket keepAlive = UdpPacket.keepAlive(0x0123_4567_89AB_CDEFL, 42, 0);
		byte[] kaBytes = RadioUdpClient.encodePacket(keepAlive);
		assertEquals(36, kaBytes.length);
		assertEquals((byte) 'S', kaBytes[0]);
		assertEquals((byte) '0', kaBytes[1]);
		assertEquals(1, kaBytes[2]);
		assertEquals(keepAlive, RadioUdpClient.decodePacket(kaBytes, kaBytes.length));

		byte[] badStep = new byte[356];
		System.arraycopy(kaBytes, 0, badStep, 0, 36);
		badStep[3] = (byte) RadioUdpClient.PACKET_SERVER_RADIO_RX;
		badStep[20] = 0;
		badStep[21] = 0;
		badStep[22] = (byte) 0xB8;
		badStep[23] = (byte) 0x94; // 47252 kHz
		badStep[29] = 89; // invalid step_index > 88
		assertThrows(IllegalArgumentException.class, () -> RadioUdpClient.decodePacket(badStep, badStep.length));

		ImaAdpcmCodec.State enc = new ImaAdpcmCodec.State((short) 0, 0);
		short[] pcm1 = sineFrame(500.0, 9_000.0, 0);
		short[] pcm2 = sineFrame(500.0, 9_000.0, 1);
		short[] pcm3Dropped = sineFrame(500.0, 9_000.0, 2);
		short[] pcm4 = sineFrame(500.0, 9_000.0, 3);

		EncodedFrame f1 = ImaAdpcmCodec.encodeFrame640(pcm1, enc);
		EncodedFrame f2 = ImaAdpcmCodec.encodeFrame640(pcm2, enc);
		ImaAdpcmCodec.encodeFrame640(pcm3Dropped, enc); // advance encoder state for frame 3 (lost on wire)
		EncodedFrame f4 = ImaAdpcmCodec.encodeFrame640(pcm4, enc);

		JitterBuffer jitter = new JitterBuffer(2);
		long nowMs = 1_000L;
		jitter.push(UdpPacket.serverRadioRx(
			111L, 5000, 1, 47_300, 220, 0, 0, RadioUdpClient.SOURCE_FLAG_HANDHELD_VOICE,
			RadioClientState.RECEIVER_OWN_HANDHELD, f1.startStepIndex(), f1.startPredictor(), 0, f1.payload320()
		), nowMs);

		// Still prefilling 80 ms (2-frame) buffer after 1 packet at t=0.
		assertNull(jitter.pollFrame(nowMs));

		// Push seq 2 and seq 4 (skipping seq 3 -> sequence gap!).
		jitter.push(UdpPacket.serverRadioRx(
			111L, 5000, 2, 47_300, 220, 0, 0, RadioUdpClient.SOURCE_FLAG_HANDHELD_VOICE,
			RadioClientState.RECEIVER_OWN_HANDHELD, f2.startStepIndex(), f2.startPredictor(), 0, f2.payload320()
		), nowMs + 40L);
		jitter.push(UdpPacket.serverRadioRx(
			111L, 5000, 4, 47_300, 220, 0, 0, RadioUdpClient.SOURCE_FLAG_HANDHELD_VOICE,
			RadioClientState.RECEIVER_OWN_HANDHELD, f4.startStepIndex(), f4.startPredictor(), 0, f4.payload320()
		), nowMs + 120L);

		DecodedAudioFrame out1 = jitter.pollFrame(nowMs + 120L);
		assertNotNull(out1);
		assertFalse(out1.plc());
		assertEquals(1L, out1.seq());

		DecodedAudioFrame out2 = jitter.pollFrame(nowMs + 120L);
		assertNotNull(out2);
		assertFalse(out2.plc());
		assertEquals(2L, out2.seq());

		DecodedAudioFrame out3Plc = jitter.pollFrame(nowMs + 120L);
		assertNotNull(out3Plc, "sequence gap at seq 3 must emit static PLC immediately without stalling");
		assertTrue(out3Plc.plc(), "gap frame must be marked as PLC");
		assertEquals(3L, out3Plc.seq());
		assertEquals(640, out3Plc.pcm640().length);
		double plcRms = rms(out3Plc.pcm640());
		assertTrue(plcRms > 10.0 && plcRms < 6000.0, "PLC frame should contain gentle short static burst, got rms=" + plcRms);

		DecodedAudioFrame out4 = jitter.pollFrame(nowMs + 120L);
		assertNotNull(out4, "frame 4 must play cleanly right after PLC gap");
		assertFalse(out4.plc());
		assertEquals(4L, out4.seq());

		assertNull(jitter.pollFrame(nowMs + 120L));
	}

	@Test
	void microphoneCaptureDegradesGracefullyWhenNoAudioLineAvailable() {
		MicrophoneCapture mic = assertDoesNotThrow(() ->
			new MicrophoneCapture(format -> {
				throw new LineUnavailableException("simulated missing microphone");
			})
		);
		assertFalse(mic.isAvailable(), "missing audio line must mark MicrophoneCapture unavailable");
		assertDoesNotThrow(() -> mic.setTransmitting(true));
		assertTrue(mic.pollEncodedFrame().isEmpty(), "pollEncodedFrame must safely return empty when unavailable");
		assertDoesNotThrow(() -> mic.setTransmitting(false));
		assertDoesNotThrow(mic::close);

		// Also verify null-returning line opener degrades gracefully.
		MicrophoneCapture nullMic = assertDoesNotThrow(() -> new MicrophoneCapture(format -> null));
		assertFalse(nullMic.isAvailable());
		assertDoesNotThrow(() -> nullMic.setTransmitting(true));
		assertTrue(nullMic.pollEncodedFrame().isEmpty());
		assertDoesNotThrow(nullMic::close);

		// Verify mic DSP helper shapes 1 kHz speech cleanly while attenuating 60 Hz rumble.
		MicrophoneCapture.MicPreProcessor pre = new MicrophoneCapture.MicPreProcessor();
		short[] lowRumble = sineFrame(60.0, 6_000.0, 0);
		short[] speechTone = sineFrame(1_000.0, 6_000.0, 0);
		// Warm up filters
		for (int k = 0; k < 4; k++) {
			pre.processInPlace(sineFrame(60.0, 6_000.0, k));
		}
		short[] filteredLow = lowRumble.clone();
		pre.processInPlace(filteredLow);

		MicrophoneCapture.MicPreProcessor preSpeech = new MicrophoneCapture.MicPreProcessor();
		for (int k = 0; k < 4; k++) {
			preSpeech.processInPlace(sineFrame(1_000.0, 6_000.0, k));
		}
		short[] filteredSpeech = speechTone.clone();
		preSpeech.processInPlace(filteredSpeech);
		assertTrue(rms(filteredSpeech) > rms(filteredLow) * 2.5,
			"220 Hz HPF + 3400 Hz LPF must pass 1 kHz speech much louder than 60 Hz rumble");
	}

	@Test
	void dspChainAppliesSpeakerBandpassSquelchNaturalCrackleAndJammerRoarWithFiniteOutput() {
		// 1) Speaker bandpass differentiation: HANDHELD attenuates 140 Hz & 5200 Hz vs 1450 Hz; CAB passes 250 Hz & 4800 Hz.
		RadioDspChain handheldDsp = new RadioDspChain(1L);
		RadioDspChain cabDsp = new RadioDspChain(1L);

		double rmsHandheld1450 = measureSteadyRms(handheldDsp, SpeakerProfile.HANDHELD_SPEAKER, 1450.0, 0.5f);
		RadioDspChain handheldLow = new RadioDspChain(1L);
		double rmsHandheld140 = measureSteadyRms(handheldLow, SpeakerProfile.HANDHELD_SPEAKER, 140.0, 0.5f);
		RadioDspChain handheldHigh = new RadioDspChain(1L);
		double rmsHandheld5500 = measureSteadyRms(handheldHigh, SpeakerProfile.HANDHELD_SPEAKER, 5500.0, 0.5f);
		assertTrue(rmsHandheld1450 > rmsHandheld140 * 3.0,
			"handheld 340-3200 Hz bandpass + 1450 Hz boost must beat 140 Hz: " + rmsHandheld1450 + " vs " + rmsHandheld140);
		assertTrue(rmsHandheld1450 > rmsHandheld5500 * 3.0,
			"handheld 340-3200 Hz bandpass must attenuate 5500 Hz: " + rmsHandheld1450 + " vs " + rmsHandheld5500);

		double rmsCab220 = measureSteadyRms(cabDsp, SpeakerProfile.CAB_SPEAKER, 220.0, 0.5f);
		assertTrue(rmsCab220 > rmsHandheld140 * 1.6,
			"cab 130-6200 Hz speaker must pass warm low-mid 220 Hz better than handheld");

		// 2) Squelch silences dead channel (`signalQ < 0.08 && jammer01 < 0.15`), while open squelch plays floor + crackle.
		RadioDspChain squelchDsp = new RadioDspChain(77L);
		float[] deadSquelched = new float[640];
		squelchDsp.processFrame(deadSquelched, SpeakerProfile.HANDHELD_SPEAKER, 0.0f, 0.0f, 0.0f, true, 0.0);
		assertEquals(0.0, rms(deadSquelched), 1e-6, "squelch ON on dead channel must gate output to silence");

		// 3) Natural rare crackle: over 25 seconds of open-squelch silence, noise floor ~-36 dB AND rare burst triggers.
		RadioDspChain crackleDsp = new RadioDspChain(99L);
		double minFrameRms = Double.MAX_VALUE;
		double maxFrameRms = 0.0;
		for (int f = 0; f < 625; f++) {
			float[] frame = new float[640];
			crackleDsp.processFrame(frame, SpeakerProfile.HANDHELD_SPEAKER, 0.0f, 0.0f, 0.0f, false, f * 0.04);
			double r = rms(frame);
			minFrameRms = Math.min(minFrameRms, r);
			maxFrameRms = Math.max(maxFrameRms, r);
		}
		assertTrue(minFrameRms > 0.005 && minFrameRms < 0.04, "expected ~-36 dB noise floor, got minRms=" + minFrameRms);
		assertTrue(maxFrameRms > minFrameRms * 2.0,
			"expected rare natural crackle impulse burst over 25s: min=" + minFrameRms + " max=" + maxFrameRms);

		// 4) Detune injects hiss & heterodyne whistle on silent carrier input.
		RadioDspChain detuneDsp = new RadioDspChain(55L);
		float[] detuned = new float[640];
		detuneDsp.processFrame(detuned, SpeakerProfile.HANDHELD_SPEAKER, 0.25f, 0.50f, 0.0f, true, 1.0);
		assertTrue(rms(detuned) > 0.08, "detune01 = 0.50 must inject hiss/heterodyne, got rms=" + rms(detuned));

		// 5) Jammer roar (`jammer01 = 0.85`) dominates output even if input signal is silent or squelch is ON, and output is finite in [-1, 1].
		RadioDspChain jamDsp = new RadioDspChain(33L);
		float[] jammed = floatSineFrame(1000.0, 0.8f, 0);
		jammed[0] = Float.NaN;
		jammed[1] = Float.POSITIVE_INFINITY;
		jammed[2] = Float.NEGATIVE_INFINITY;
		jamDsp.processFrame(jammed, SpeakerProfile.HANDHELD_SPEAKER, 0.10f, 0.0f, 0.85f, true, 2.5);
		double jamRms = rms(jammed);
		assertTrue(jamRms > 0.25, "jammer01 = 0.85 must produce roaring static, got rms=" + jamRms);
		for (float s : jammed) {
			assertTrue(Float.isFinite(s) && s >= -1.0f && s <= 1.0f, "sample out of bounds or non-finite: " + s);
		}
	}

	private static double measureSteadyRms(RadioDspChain dsp, SpeakerProfile profile, double freqHz, float amp) {
		float[] last = new float[640];
		for (int f = 0; f < 6; f++) {
			last = floatSineFrame(freqHz, amp, f);
			dsp.processFrame(last, profile, 1.0f, 0.0f, 0.0f, true, f * 0.04);
		}
		return rms(last);
	}

	@Test
	void radioClientStateMixerSpatialMathAndTenOggSfxAssetsAreValid() throws Exception {
		// Ring buffer preserves chronological order of last 128 samples.
		RadioClientState state = new RadioClientState();
		float[] batch = new float[200];
		for (int i = 0; i < batch.length; i++) {
			batch[i] = (i - 100) / 100.0f;
		}
		state.pushOscilloscopeSamples(batch);
		float[] out = new float[128];
		state.copyRecentOscilloscopeSamples(out);
		assertEquals((72 - 100) / 100.0f, out[0], 1e-5f);
		assertEquals((199 - 100) / 100.0f, out[127], 1e-5f);

		state.onServerMessage(new RadioStateSync(
			true, true, 47_300, 0.8f, true, false, false,
			List.of(new VehicleRadioVisual(12, true, 88_000, 0.65f, false)),
			List.of()
		));
		assertTrue(state.handheldPower());
		assertEquals(47_300, state.handheldFreqKhz());
		assertEquals(88_000, state.vehicleRadio(12).orElseThrow().freqKhz());

		// OpenAL occlusion helper checks.
		assertEquals(1.0f, RadioOpenAlMixer.computeVehicleCabOcclusion(true, 0.5, false), 1e-5f);
		assertEquals(0.42f, RadioOpenAlMixer.computeVehicleCabOcclusion(false, 13.5, true), 1e-5f);
		assertEquals(0.0f, RadioOpenAlMixer.computeVehicleCabOcclusion(false, 14.5, true), 1e-5f);
		assertEquals(0.14f, RadioOpenAlMixer.computeVehicleCabOcclusion(false, 7.5, false), 1e-5f);
		assertEquals(0.0f, RadioOpenAlMixer.computeVehicleCabOcclusion(false, 8.5, false), 1e-5f);

		// Verify all 10 SoundEvents and non-empty OggS files on disk.
		SoundEvent[] radioEvents = {
			Sector0AudioEngine.RADIO_KNOB_TICK,
			Sector0AudioEngine.RADIO_BUTTON_PRESS,
			Sector0AudioEngine.RADIO_TOGGLE_CLUNK,
			Sector0AudioEngine.RADIO_POWER_ON,
			Sector0AudioEngine.RADIO_POWER_OFF,
			Sector0AudioEngine.RADIO_PTT_CLICK_IN,
			Sector0AudioEngine.RADIO_PTT_CLICK_OUT,
			Sector0AudioEngine.EW_JAMMER_HUM_LOOP,
			Sector0AudioEngine.EW_MAG_CLAMP,
			Sector0AudioEngine.EW_DESTROYED_SPARKS
		};
		String soundsJson = Files.readString(Path.of("src/main/resources/assets/sector0/sounds.json"), StandardCharsets.UTF_8);
		for (SoundEvent ev : radioEvents) {
			assertNotNull(ev);
			assertTrue(soundsJson.contains("\"" + ev.location().getPath() + "\""),
				"missing sounds.json entry for " + ev.location().getPath());
		}

		Path soundsRoot = Path.of("src/main/resources/assets/sector0/sounds");
		String[] oggFiles = {
			"radio/knob_tick.ogg",
			"radio/button_press.ogg",
			"radio/toggle_clunk.ogg",
			"radio/power_on.ogg",
			"radio/power_off.ogg",
			"radio/ptt_click_in.ogg",
			"radio/ptt_click_out.ogg",
			"ew/jammer_hum_loop.ogg",
			"ew/mag_clamp.ogg",
			"ew/destroyed_sparks.ogg"
		};
		for (String rel : oggFiles) {
			Path p = soundsRoot.resolve(rel);
			assertTrue(Files.exists(p), "missing OGG SFX: " + rel);
			byte[] bytes = Files.readAllBytes(p);
			assertTrue(bytes.length > 1000, "OGG file too small (empty/stub?): " + rel + " len=" + bytes.length);
			assertEquals('O', (char) bytes[0], "bad OggS header in " + rel);
			assertEquals('g', (char) bytes[1], "bad OggS header in " + rel);
			assertEquals('g', (char) bytes[2], "bad OggS header in " + rel);
			assertEquals('S', (char) bytes[3], "bad OggS header in " + rel);
			String headerText = new String(bytes, 0, Math.min(bytes.length, 128), StandardCharsets.ISO_8859_1);
			assertTrue(headerText.contains("vorbis"), "expected Vorbis codec packet in " + rel);
		}
	}

	@Test
	void udpClientLoopsKeepAliveVoiceTxAndServerRadioRxOverRealDatagramSocket() throws Exception {
		try (DatagramSocket mockServer = new DatagramSocket(0, InetAddress.getLoopbackAddress());
			 RadioUdpClient client = new RadioUdpClient()) {
			mockServer.setSoTimeout(2_000);
			long token = 0xCAFE_BABE_1234_5678L;
			client.configureSession(InetAddress.getLoopbackAddress(), mockServer.getLocalPort(), token);
			assertTrue(client.isConnected());

			// Receive initial KeepAlive emitted on configureSession.
			byte[] rxBuf = new byte[512];
			DatagramPacket kaPkt = new DatagramPacket(rxBuf, rxBuf.length);
			mockServer.receive(kaPkt);
			UdpPacket decodedKa = RadioUdpClient.decodePacket(kaPkt.getData(), kaPkt.getLength());
			assertEquals(RadioUdpClient.PACKET_KEEP_ALIVE, decodedKa.packetKind());
			assertEquals(token, decodedKa.sessionToken());

			// Send ClientVoiceTx frame from client -> verify server decodes exact PCM via IMA-ADPCM.
			short[] txPcm = sineFrame(600.0, 10_000.0, 0);
			client.sendVoiceFrame(47_300, true, false, txPcm);
			DatagramPacket txPkt = new DatagramPacket(rxBuf, rxBuf.length);
			mockServer.receive(txPkt);
			UdpPacket decodedTx = RadioUdpClient.decodePacket(txPkt.getData(), txPkt.getLength());
			assertEquals(RadioUdpClient.PACKET_CLIENT_VOICE_TX, decodedTx.packetKind());
			assertEquals(47_300, decodedTx.freqKhz());
			assertTrue((decodedTx.sourceFlags() & RadioUdpClient.SOURCE_FLAG_PTT_START_EDGE) != 0);
			short[] serverDecodedPcm = ImaAdpcmCodec.decodeFrame640(
				decodedTx.adpcmPayload(), decodedTx.adpcmPredictor(), decodedTx.adpcmStepIndex()
			);
			assertTrue(rms(serverDecodedPcm) > 5_000.0);

			// Server sends 2 ServerRadioRx frames back to client -> jitter buffer delivers frame 1 cleanly.
			ImaAdpcmCodec.State srvEnc = new ImaAdpcmCodec.State((short) 0, 0);
			for (int seq = 1; seq <= 2; seq++) {
				EncodedFrame ef = ImaAdpcmCodec.encodeFrame640(sineFrame(880.0, 8_000.0, seq - 1), srvEnc);
				byte[] raw = RadioUdpClient.encodePacket(UdpPacket.serverRadioRx(
					token, 9999, seq, 88_000, 240, 0, 0, 0,
					RadioClientState.RECEIVER_OWN_HANDHELD, ef.startStepIndex(), ef.startPredictor(), 0, ef.payload320()
				));
				mockServer.send(new DatagramPacket(raw, raw.length, kaPkt.getAddress(), kaPkt.getPort()));
			}

			RadioUdpClient.StreamKey key = new RadioUdpClient.StreamKey(RadioClientState.RECEIVER_OWN_HANDHELD, 0, 9999);
			DecodedAudioFrame received = null;
			long deadline = System.currentTimeMillis() + 2_000L;
			while (System.currentTimeMillis() < deadline) {
				received = client.pollStreamFrame(key, System.currentTimeMillis());
				if (received != null) {
					break;
				}
				Thread.sleep(15L);
			}
			assertNotNull(received, "expected ServerRadioRx frame decoded through UDP receiver thread");
			assertEquals(1L, received.seq());
			assertEquals(88_000, received.freqKhz());
			assertFalse(received.plc());

			client.disconnect();
			assertFalse(client.isConnected());
		}
	}

	@Test
	void mixerAdvancesPerStreamDspClockIndependentlyWithoutCrossStreamJumps() {
		RadioOpenAlMixer mixer = new RadioOpenAlMixer();
		RadioClientState radioState = new RadioClientState();
		radioState.onServerMessage(new RadioStateSync(
			true, true, 88_000, 0.8f, true, false, false, List.of(), List.of()
		));
		ClientWorldState worldState = new ClientWorldState();
		RadioUdpClient udpClient = new RadioUdpClient();
		ImaAdpcmCodec.State encA = new ImaAdpcmCodec.State((short) 0, 0);
		ImaAdpcmCodec.State encB = new ImaAdpcmCodec.State((short) 0, 0);
		long nowMs = System.currentTimeMillis();

		// Push 2 frames for stream 1001 and 2 frames for stream 1002 so both 80 ms jitter buffers prime together.
		for (int seq = 1; seq <= 2; seq++) {
			EncodedFrame fA = ImaAdpcmCodec.encodeFrame640(sineFrame(440.0, 6_000.0, seq - 1), encA);
			EncodedFrame fB = ImaAdpcmCodec.encodeFrame640(sineFrame(660.0, 6_000.0, seq - 1), encB);
			udpClient.enqueueRxPacketForTest(UdpPacket.serverRadioRx(
				1L, 1001, seq, 88_000, 220, 0, 0, 0,
				RadioClientState.RECEIVER_OWN_HANDHELD, fA.startStepIndex(), fA.startPredictor(), 0, fA.payload320()
			), nowMs);
			udpClient.enqueueRxPacketForTest(UdpPacket.serverRadioRx(
				1L, 1002, seq, 88_000, 220, 0, 0, 0,
				RadioClientState.RECEIVER_OWN_HANDHELD, fB.startStepIndex(), fB.startPredictor(), 0, fB.payload320()
			), nowMs);
		}

		mixer.tick(null, radioState, worldState, null, udpClient, 1.0f);
		StreamKey keyA = new StreamKey(RadioClientState.RECEIVER_OWN_HANDHELD, 0, 1001);
		StreamKey keyB = new StreamKey(RadioClientState.RECEIVER_OWN_HANDHELD, 0, 1002);
		assertEquals(0.08, mixer.streamDspClockSec(keyA), 1e-6, "stream A must advance by exact 2 * 0.04 s");
		assertEquals(0.08, mixer.streamDspClockSec(keyB), 1e-6, "stream B must advance by exact 2 * 0.04 s");

		// Push 1 more frame ONLY to stream A -> stream A advances to 0.12 s while stream B stays at 0.08 s.
		EncodedFrame fA3 = ImaAdpcmCodec.encodeFrame640(sineFrame(440.0, 6_000.0, 2), encA);
		udpClient.enqueueRxPacketForTest(UdpPacket.serverRadioRx(
			1L, 1001, 3, 88_000, 220, 0, 0, 0,
			RadioClientState.RECEIVER_OWN_HANDHELD, fA3.startStepIndex(), fA3.startPredictor(), 0, fA3.payload320()
		), nowMs + 40L);
		mixer.tick(null, radioState, worldState, null, udpClient, 1.0f);
		assertEquals(0.12, mixer.streamDspClockSec(keyA), 1e-6);
		assertEquals(0.08, mixer.streamDspClockSec(keyB), 1e-6);

		assertDoesNotThrow(mixer::clear);
	}

	@Test
	void peerHandheldUsesZeroOpenAlRolloffToAvoidDoubleAttenuation() {
		assertEquals(0.0f, RadioOpenAlMixer.resolveRolloffFactor(RadioClientState.RECEIVER_PEER_HANDHELD), 1e-6f,
			"PeerHandheld must use AL_ROLLOFF_FACTOR=0.0f because computePeerHandheldGain already applies linear attenuation");
		assertEquals(0.0f, RadioOpenAlMixer.resolveRolloffFactor(RadioClientState.RECEIVER_OWN_HANDHELD), 1e-6f);
		assertEquals(1.0f, RadioOpenAlMixer.resolveRolloffFactor(RadioClientState.RECEIVER_VEHICLE_CAB), 1e-6f);

		// Single linear distance curve check at 3.5 m (50% of 7.0 m max range).
		assertEquals(0.55f * 0.5f, RadioOpenAlMixer.computePeerHandheldGain(1.0f, 3.5, 1.0f), 1e-5f);
	}

	@Test
	void seatedCabKeeps3dDirectionalPanningWithZeroF5RolloffAndAntiStutterPreroll() {
		// Seated inside cab uses AL_ROLLOFF_FACTOR=0.0f so switching 1st/3rd person never drops volume;
		// standing outside keeps 1.0f world-space distance attenuation.
		assertEquals(0.0f, RadioOpenAlMixer.resolveRolloffFactor(RadioClientState.RECEIVER_VEHICLE_CAB, true), 1e-6f);
		assertEquals(1.0f, RadioOpenAlMixer.resolveRolloffFactor(RadioClientState.RECEIVER_VEHICLE_CAB, false), 1e-6f);

		// Cab radio sits 1.0 m ahead (-Z) and 0.5 m to the right (+X) of the driver's seat eye.
		double[] seatEye = {100.0, 66.0, 200.0};
		double[] panelPos = {100.5, 65.8, 199.0};
		// Camera looking North (-Z): left=(-1,0,0), up=(0,1,0), forward=(0,0,-1) -> panel is right (+X), down (-Y), front (-Z).
		double[] relFront = RadioOpenAlMixer.computeSeatedCabRelativePos(
			panelPos, seatEye, new Vector3f(0, 0, -1), new Vector3f(0, 1, 0), new Vector3f(-1, 0, 0)
		);
		assertTrue(relFront[0] > 0.3 && relFront[2] < -0.7, "panel ahead-right must map to +X, -Z in OpenAL space");

		// Camera turned 90 deg left (looking West -X: forward=(-1,0,0), left=(0,0,1)) -> panel moves further right (+X).
		double[] relTurnedLeft = RadioOpenAlMixer.computeSeatedCabRelativePos(
			panelPos, seatEye, new Vector3f(-1, 0, 0), new Vector3f(0, 1, 0), new Vector3f(0, 0, 1)
		);
		assertTrue(relTurnedLeft[0] > 0.85, "turning head left must pan cab radio to the right ear, got x=" + relTurnedLeft[0]);

		// Vehicle moves +500 m while driving: identical cab-local delta -> identical relative coordinates (zero velocity lag!).
		double[] movedSeat = {600.0, 66.0, 200.0};
		double[] movedPanel = {600.5, 65.8, 199.0};
		double[] relDriven = RadioOpenAlMixer.computeSeatedCabRelativePos(
			movedPanel, movedSeat, new Vector3f(0, 0, -1), new Vector3f(0, 1, 0), new Vector3f(-1, 0, 0)
		);
		assertArrayEquals(relFront, relDriven, 1e-6, "seated 3D radio offset must be invariant to vehicle world translation");

		// Anti-stutter pre-roll: hold off alSourcePlay until 3 buffers (120 ms) queued unless forced (pttEnd) or timed out.
		assertFalse(RadioOpenAlMixer.shouldStartOpenAlSource(false, 0, false, 0L));
		assertFalse(RadioOpenAlMixer.shouldStartOpenAlSource(false, 1, false, 40L));
		assertFalse(RadioOpenAlMixer.shouldStartOpenAlSource(false, 2, false, 80L));
		assertTrue(RadioOpenAlMixer.shouldStartOpenAlSource(false, 3, false, 80L));
		assertTrue(RadioOpenAlMixer.shouldStartOpenAlSource(false, 1, true, 0L));
		assertTrue(RadioOpenAlMixer.shouldStartOpenAlSource(false, 1, false, RadioOpenAlMixer.START_WAIT_TIMEOUT_MS));
		assertFalse(RadioOpenAlMixer.shouldStartOpenAlSource(true, 3, true, 200L));

		// FM capture quieting: locked carrier has noticeably cleaner noise floor than empty open-squelch channel.
		RadioDspChain idleDsp = new RadioDspChain(1234L);
		RadioDspChain lockedDsp = new RadioDspChain(1234L);
		float[] idleBuf = new float[640];
		float[] lockedBuf = new float[640];
		idleDsp.processFrame(idleBuf, SpeakerProfile.CAB_SPEAKER, 0.0f, 0.0f, 0.0f, false, 0.0);
		lockedDsp.processFrame(lockedBuf, SpeakerProfile.CAB_SPEAKER, 0.90f, 0.0f, 0.0f, false, 0.0);
		assertTrue(rms(lockedBuf) < rms(idleBuf) * 0.55,
			"locked FM carrier must quiet background hiss floor: locked=" + rms(lockedBuf) + " idle=" + rms(idleBuf));
	}

	@Test
	void rapidUdpReconnectAndConcurrentDisconnectCompleteWithoutDeadlockOrCrossSocketLeaks() throws Exception {
		try (DatagramSocket sockA = new DatagramSocket(0, InetAddress.getLoopbackAddress());
			 DatagramSocket sockB = new DatagramSocket(0, InetAddress.getLoopbackAddress());
			 RadioUdpClient client = new RadioUdpClient()) {
			sockA.setSoTimeout(1_000);
			sockB.setSoTimeout(1_000);
			InetAddress lo = InetAddress.getLoopbackAddress();
			short[] voice = sineFrame(500.0, 8_000.0, 0);

			long t0 = System.nanoTime();
			for (int cycle = 0; cycle < 25; cycle++) {
				long tokA = 0x1000_0000L + cycle;
				long tokB = 0x2000_0000L + cycle;
				client.configureSession(lo, sockA.getLocalPort(), tokA);
				client.configureSession(lo, sockB.getLocalPort(), tokB);
				client.sendVoiceFrame(47_300, true, false, voice);
				if ((cycle & 1) == 0) {
					client.disconnect();
				}
			}

			// Verify final session targets sockB exclusively with latest token and no deadlock when disconnecting concurrently.
			long finalTok = 0x9999_8888_7777L;
			drainSocket(sockA);
			drainSocket(sockB);
			client.configureSession(lo, sockB.getLocalPort(), finalTok);
			client.sendVoiceFrame(88_000, true, false, voice);

			byte[] rxBuf = new byte[512];
			DatagramPacket pktB = new DatagramPacket(rxBuf, rxBuf.length);
			boolean sawVoiceForFinalTok = false;
			for (int attempt = 0; attempt < 4; attempt++) {
				sockB.receive(pktB);
				UdpPacket decoded = RadioUdpClient.decodePacket(pktB.getData(), pktB.getLength());
				assertEquals(finalTok, decoded.sessionToken(), "sockB must never receive stale session token");
				if (decoded.packetKind() == RadioUdpClient.PACKET_CLIENT_VOICE_TX) {
					sawVoiceForFinalTok = true;
					break;
				}
			}
			assertTrue(sawVoiceForFinalTok, "expected ClientVoiceTx on latest session socket B");

			Thread killer = new Thread(client::disconnect, "test-concurrent-disconnect");
			killer.start();
			client.disconnect();
			killer.join(2_000L);
			assertFalse(killer.isAlive(), "concurrent disconnect must not deadlock");
			assertFalse(client.isConnected());

			long elapsedMs = (System.nanoTime() - t0) / 1_000_000L;
			assertTrue(elapsedMs < 5_000L, "rapid reconnect/disconnect cycles took too long: " + elapsedMs + " ms");
		}
	}

	@Test
	void microphoneCaptureSinglePassAndEwSyncInitAndMixerFreeBufferAndSocketCleanupWork() throws Exception {
		// 1) MicrophoneCapture captures PCM frames cleanly without cross-thread reset race or redundant ADPCM encode.
		short[] tone = sineFrame(1_000.0, 9_000.0, 0);
		byte[] pcmBytes = new byte[tone.length * 2];
		for (int i = 0; i < tone.length; i++) {
			pcmBytes[2 * i] = (byte) (tone[i] & 0xFF);
			pcmBytes[2 * i + 1] = (byte) ((tone[i] >>> 8) & 0xFF);
		}
		FakeTargetDataLine fakeLine = new FakeTargetDataLine(pcmBytes);
		try (MicrophoneCapture mic = new MicrophoneCapture(fmt -> fakeLine)) {
			assertTrue(mic.isAvailable());
			mic.setTransmitting(true);
			MicrophoneCapture.CapturedVoiceFrame first = null;
			long deadline = System.currentTimeMillis() + 2_000L;
			while (System.currentTimeMillis() < deadline && first == null) {
				first = mic.pollEncodedFrame().orElse(null);
				if (first == null) {
					Thread.sleep(10L);
				}
			}
			assertNotNull(first, "expected captured PCM voice frame");
			assertEquals(ImaAdpcmCodec.FRAME_SAMPLES, first.pcm640().length);
			assertTrue(first.pttStartEdge());
			assertFalse(first.pttEndEdge());
			assertTrue(rms(first.pcm640()) > 100.0);

			// Rapidly toggle TX off/on/off: pendingPreProcessorReset consumes safely on capture thread and emits end tail.
			mic.setTransmitting(false);
			MicrophoneCapture.CapturedVoiceFrame tail = null;
			while (System.currentTimeMillis() < deadline) {
				MicrophoneCapture.CapturedVoiceFrame f = mic.pollEncodedFrame().orElse(null);
				if (f != null && f.pttEndEdge()) {
					tail = f;
					break;
				}
				if (f == null) {
					Thread.sleep(5L);
				}
			}
			assertNotNull(tail, "stopping TX must enqueue pttEndEdge tail frame");
		}

		// 2) Sector0AudioEngine must NOT flip jammerSyncInitialized before first 0x25 EwJammerRadioSync arrives.
		RadioClientState radioState = new RadioClientState();
		assertFalse(radioState.hasReceivedEwSync());
		radioState.onServerMessage(new RadioStateSync(
			true, true, 88_000, 0.75f, true, false, false, List.of(), List.of()
		));
		assertFalse(radioState.hasReceivedEwSync());

		Sector0AudioEngine engine = new Sector0AudioEngine(new ClientWorldState());
		assertFalse(engine.isJammerSyncInitialized());
		assertFalse(engine.shouldPlayMountedJammerClamp(10, radioState.hasReceivedEwSync()));
		engine.finishEwJammerSyncTick(radioState.hasReceivedEwSync(), Set.of());
		assertFalse(engine.isJammerSyncInitialized(), "must stay uninitialized until 0x25 EwJammerRadioSync arrives");

		// First 0x25 arrives with already-mounted jammer 10 -> suppress initial clamp burst, then mark initialized.
		radioState.onServerMessage(new EwJammerRadioSync(List.of(
			new EwJammerEntry(10, 1, 0, RadioClientState.PLACEMENT_VEHICLE_MOUNTED, true, 1, 88_000, 500,
				new double[] {0, 64, 0}, 0f, 5, "cab", new float[3], new float[] {0, 1, 0}, 100f, 1f, 1f, false)
		)));
		assertTrue(radioState.hasReceivedEwSync());
		assertFalse(engine.shouldPlayMountedJammerClamp(10, radioState.hasReceivedEwSync()),
			"initial 0x25 sync must not burst EW_MAG_CLAMP for pre-existing mounted jammers");
		engine.finishEwJammerSyncTick(radioState.hasReceivedEwSync(), Set.of(10));
		assertTrue(engine.isJammerSyncInitialized());

		// Subsequent newly mounted jammer 11 triggers clamp SFX; existing 10 does not.
		assertFalse(engine.shouldPlayMountedJammerClamp(10, radioState.hasReceivedEwSync()));
		assertTrue(engine.shouldPlayMountedJammerClamp(11, radioState.hasReceivedEwSync()));
		radioState.clear();
		engine.clear();
		assertFalse(radioState.hasReceivedEwSync());
		assertFalse(engine.isJammerSyncInitialized());

		// 3) RadioOpenAlMixer must not poll/drop decoded frames when OpenAL has 0 free buffers.
		assertEquals(0, RadioOpenAlMixer.computeMaxFramesPerTick(true, 0));
		assertEquals(2, RadioOpenAlMixer.computeMaxFramesPerTick(true, 2));
		assertEquals(3, RadioOpenAlMixer.computeMaxFramesPerTick(true, 6));
		assertEquals(2, RadioOpenAlMixer.computeMaxFramesPerTick(false, 0));

		// 4) RadioUdpClient.configureSession closes DatagramSocket if configuration throws after socket creation.
		DatagramSocket[] created = new DatagramSocket[1];
		try (RadioUdpClient failingUdp = new RadioUdpClient()) {
			failingUdp.configureSession(InetAddress.getLoopbackAddress(), 25565, 1234L, () -> {
				DatagramSocket sock = new DatagramSocket(0, InetAddress.getLoopbackAddress()) {
					@Override
					public synchronized void setSoTimeout(int timeout) throws SocketException {
						throw new SocketException("simulated setSoTimeout failure");
					}
				};
				created[0] = sock;
				return sock;
			});
			assertNotNull(created[0]);
			assertTrue(created[0].isClosed(), "created DatagramSocket must be closed if configureSession fails");
			assertFalse(failingUdp.isConnected());
		}
	}

	private static final class FakeTargetDataLine implements TargetDataLine {
		private final byte[] frame;
		private final AtomicBoolean active = new AtomicBoolean();
		private final AtomicInteger reads = new AtomicInteger();

		FakeTargetDataLine(byte[] frame) {
			this.frame = frame;
		}

		@Override
		public void open(AudioFormat format, int bufferSize) {}

		@Override
		public void open(AudioFormat format) {}

		@Override
		public int read(byte[] b, int off, int len) {
			if (!active.get()) {
				return 0;
			}
			if (reads.getAndIncrement() > 0) {
				try {
					Thread.sleep(5L);
				} catch (InterruptedException ignored) {
				}
			}
			int n = Math.min(len, frame.length);
			System.arraycopy(frame, 0, b, off, n);
			return n;
		}

		@Override public void drain() {}
		@Override public void flush() {}
		@Override public void start() { active.set(true); }
		@Override public void stop() { active.set(false); }
		@Override public boolean isRunning() { return active.get(); }
		@Override public boolean isActive() { return active.get(); }
		@Override public AudioFormat getFormat() { return MicrophoneCapture.CAPTURE_FORMAT; }
		@Override public int getBufferSize() { return frame.length * 4; }
		@Override public int available() { return active.get() ? frame.length : 0; }
		@Override public int getFramePosition() { return 0; }
		@Override public long getLongFramePosition() { return 0L; }
		@Override public long getMicrosecondPosition() { return 0L; }
		@Override public float getLevel() { return 0.0f; }
		@Override public Line.Info getLineInfo() { return new Line.Info(TargetDataLine.class); }
		@Override public void open() {}
		@Override public void close() { active.set(false); }
		@Override public boolean isOpen() { return true; }
		@Override public Control[] getControls() { return new Control[0]; }
		@Override public boolean isControlSupported(Control.Type control) { return false; }
		@Override public Control getControl(Control.Type control) { throw new IllegalArgumentException(); }
		@Override public void addLineListener(LineListener listener) {}
		@Override public void removeLineListener(LineListener listener) {}
	}

	private static void drainSocket(DatagramSocket sock) throws Exception {
		int prevTimeout = sock.getSoTimeout();
		sock.setSoTimeout(10);
		byte[] buf = new byte[512];
		DatagramPacket dp = new DatagramPacket(buf, buf.length);
		try {
			while (true) {
				sock.receive(dp);
			}
		} catch (java.net.SocketTimeoutException ignored) {
		} finally {
			sock.setSoTimeout(prevTimeout);
		}
	}
}

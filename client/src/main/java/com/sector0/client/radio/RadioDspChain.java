package com.sector0.client.radio;

import java.util.Objects;

/**
 * Live 16 kHz radio DSP chain: 2-stage speaker biquad IIR + peaking EQ, analog tanh saturation,
 * detune heterodyne/hiss, -36 dB floor + rare 8-22 s natural crackle, 3-tier EW jamming, and squelch.
 */
public final class RadioDspChain {
	public static final double SAMPLE_RATE_HZ = 16_000.0;
	private static final double TANH_CAB = Math.tanh(1.12);
	private static final double TANH_HANDHELD = Math.tanh(1.18);
	private static final float NOISE_FLOOR_MINUS_36_DB = (float) Math.pow(10.0, -36.0 / 20.0);

	public enum SpeakerProfile {
		HANDHELD_SPEAKER,
		CAB_SPEAKER
	}

	/**
	 * Direct Form II Transposed biquad filter with finite-float safety.
	 */
	static final class Biquad {
		private final float b0;
		private final float b1;
		private final float b2;
		private final float a1;
		private final float a2;
		private float z1;
		private float z2;

		private Biquad(double b0, double b1, double b2, double a0, double a1, double a2) {
			double invA0 = 1.0 / a0;
			this.b0 = (float) (b0 * invA0);
			this.b1 = (float) (b1 * invA0);
			this.b2 = (float) (b2 * invA0);
			this.a1 = (float) (a1 * invA0);
			this.a2 = (float) (a2 * invA0);
		}

		static Biquad lowPass(double fs, double f0, double q) {
			double w0 = 2.0 * Math.PI * f0 / fs;
			double cos = Math.cos(w0);
			double alpha = Math.sin(w0) / (2.0 * q);
			return new Biquad((1.0 - cos) * 0.5, 1.0 - cos, (1.0 - cos) * 0.5, 1.0 + alpha, -2.0 * cos, 1.0 - alpha);
		}

		static Biquad highPass(double fs, double f0, double q) {
			double w0 = 2.0 * Math.PI * f0 / fs;
			double cos = Math.cos(w0);
			double alpha = Math.sin(w0) / (2.0 * q);
			return new Biquad((1.0 + cos) * 0.5, -(1.0 + cos), (1.0 + cos) * 0.5, 1.0 + alpha, -2.0 * cos, 1.0 - alpha);
		}

		static Biquad peakingEq(double fs, double f0, double q, double gainDb) {
			double a = Math.pow(10.0, gainDb / 40.0);
			double w0 = 2.0 * Math.PI * f0 / fs;
			double cos = Math.cos(w0);
			double alpha = Math.sin(w0) / (2.0 * q);
			return new Biquad(
				1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a,
				1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a
			);
		}

		float process(float x) {
			float y = b0 * x + z1;
			z1 = b1 * x - a1 * y + z2;
			z2 = b2 * x - a2 * y;
			if (!Float.isFinite(y) || !Float.isFinite(z1) || !Float.isFinite(z2)) {
				z1 = 0.0f;
				z2 = 0.0f;
				return 0.0f;
			}
			return y;
		}

		void reset() {
			z1 = 0.0f;
			z2 = 0.0f;
		}
	}

	private final Biquad hhHpf = Biquad.highPass(SAMPLE_RATE_HZ, 300.0, 0.7071);
	private final Biquad hhLpf = Biquad.lowPass(SAMPLE_RATE_HZ, 3_500.0, 0.7071);
	private final Biquad hhPeak = Biquad.peakingEq(SAMPLE_RATE_HZ, 1_450.0, 1.4, 3.5);

	private final Biquad cabHpf = Biquad.highPass(SAMPLE_RATE_HZ, 95.0, 0.7071);
	private final Biquad cabLpf = Biquad.lowPass(SAMPLE_RATE_HZ, 6_600.0, 0.7071);
	private final Biquad cabPeak = Biquad.peakingEq(SAMPLE_RATE_HZ, 240.0, 0.9, 1.5);

	private SpeakerProfile lastProfile;
	private long rng;
	private float pinkB0;
	private float pinkB1;
	private float pinkB2;
	private float squelchGain;
	private float crackleDipGain = 1.0f;
	private double sawPhase;
	private double jamDipSamplesLeft;
	private boolean jamDipActive;

	private int samplesUntilCrackle;
	private int crackleEpisodeSamplesLeft;
	private int crackleBurstSamplesLeft;
	private int samplesUntilNextPop;

	public RadioDspChain() {
		this(0x5EED_C0DE_1234_5678L);
	}

	public RadioDspChain(long seed) {
		this.rng = seed == 0L ? 1L : seed;
		this.samplesUntilCrackle = nextRangeSamples(8.0, 22.0);
	}

	public void processFrame(
		float[] pcm640,
		SpeakerProfile profile,
		float signalQ,
		float detune01,
		float jammer01,
		boolean squelchOn,
		double timeSec
	) {
		Objects.requireNonNull(pcm640, "pcm640");
		SpeakerProfile safeProfile = profile != null ? profile : SpeakerProfile.HANDHELD_SPEAKER;
		if (lastProfile != safeProfile) {
			resetProfileFilters();
			lastProfile = safeProfile;
		}

		float safeQ = Float.isFinite(signalQ) ? Math.clamp(signalQ, 0.0f, 1.0f) : 0.0f;
		float safeDetune = Float.isFinite(detune01) ? Math.clamp(detune01, 0.0f, 1.0f) : 0.0f;
		float safeJam = Float.isFinite(jammer01) ? Math.clamp(jammer01, 0.0f, 1.0f) : 0.0f;
		double baseTime = Double.isFinite(timeSec) ? timeSec : 0.0;

		float sigPresence = safeQ <= 0.001f ? 0.0f : Math.clamp(0.35f + 0.65f * safeQ, 0.0f, 1.0f);
		float detuneSigGain = (float) Math.pow(1.0 - safeDetune, 1.6);
		boolean gateClosed = squelchOn && safeQ < 0.08f && safeJam < 0.15f;

		final boolean isCab = safeProfile == SpeakerProfile.CAB_SPEAKER;
		final Biquad hpf = isCab ? cabHpf : hhHpf;
		final Biquad lpf = isCab ? cabLpf : hhLpf;
		final Biquad peak = isCab ? cabPeak : hhPeak;
		final double drive = isCab ? 1.12 : 1.18;
		final double invTanhDrive = 1.0 / (isCab ? TANH_CAB : TANH_HANDHELD);
		// Real FM capture quieting: strong locked carriers quiet the constant noise floor & tame crackles.
		final float floorScale = 1.0f - 0.65f * safeQ * (1.0f - safeDetune);
		final float crackleScale = 1.0f - 0.50f * safeQ * (1.0f - safeDetune);

		for (int i = 0; i < pcm640.length; i++) {
			float x = Float.isFinite(pcm640[i]) ? pcm640[i] : 0.0f;
			x = peak.process(lpf.process(hpf.process(x)));
			float sat = (float) (Math.tanh(drive * x) * invTanhDrive);
			float sig = sat * sigPresence * detuneSigGain;

			double t = baseTime + i / SAMPLE_RATE_HZ;
			if (safeDetune > 0.001f) {
				double hetFreq = 750.0 + 1_350.0 * safeDetune;
				float whistle = 0.11f * safeDetune * (float) Math.sin(2.0 * Math.PI * hetFreq * t);
				float hiss = 0.36f * safeDetune * nextPinkNoise();
				sig += whistle + hiss;
			}

			// Natural atmospheric floor + smooth rare 8-22 s RF flicker/crackle episodes (no hard gain clicks).
			float natCrackle = stepNaturalCrackle() * crackleScale;
			float targetDip = crackleEpisodeSamplesLeft > 0 ? 0.90f : 1.0f;
			crackleDipGain += (targetDip - crackleDipGain) * 0.02f;
			sig *= crackleDipGain;
			float out = sig + (NOISE_FLOOR_MINUS_36_DB * floorScale) * nextPinkNoise() + natCrackle;

			// 3-tier EW jamming model.
			if (safeJam > 0.10f) {
				out = applyEwJamming(out, safeJam, t);
			}

			// Squelch envelope: close cleanly to 0.0 on silent dead channels.
			float targetGate = gateClosed ? 0.0f : 1.0f;
			float rate = gateClosed ? 0.015f : 0.045f;
			squelchGain += (targetGate - squelchGain) * rate;
			if (gateClosed && squelchGain < 1e-4f) {
				squelchGain = 0.0f;
			}
			out *= squelchGain;

			pcm640[i] = Float.isFinite(out) ? Math.clamp(out, -1.0f, 1.0f) : 0.0f;
		}
	}

	private float applyEwJamming(float sig, float jam, double t) {
		float white = nextWhiteNoise();
		float pink = nextPinkNoise();
		if (jam <= 0.45f) {
			float norm = (jam - 0.10f) / 0.35f;
			double pulseHz = 14.0 + 8.0 * norm;
			float pulse = Math.sin(2.0 * Math.PI * pulseHz * t) > 0.25 ? 1.0f : 0.20f;
			if (--jamDipSamplesLeft <= 0.0) {
				jamDipSamplesLeft = 240.0 + nextUnit() * 1400.0; // ~15 ms random dropout intervals
				jamDipActive = nextUnit() < (0.18f + 0.35f * norm);
			}
			float dip = jamDipActive ? 0.15f : 1.0f;
			float crackle = (0.14f + 0.24f * norm) * pulse * (0.65f * white + 0.35f * pink);
			return sig * dip + crackle;
		}
		if (jam <= 0.80f) {
			float norm = (jam - 0.45f) / 0.35f;
			double sweepFrac = (t * 3.7) - Math.floor(t * 3.7);
			double fSweep = 240.0 + 1_900.0 * sweepFrac;
			sawPhase = (sawPhase + fSweep / SAMPLE_RATE_HZ) % 1.0;
			float saw = (float) (2.0 * sawPhase - 1.0);
			float chop = (Math.sin(2.0 * Math.PI * 19.0 * t) > -0.2) ? (1.0f - 0.65f * norm) : 0.08f;
			float noiseMix = 0.45f + 0.30f * norm;
			float jamSignal = (0.28f * saw + 0.72f * white) * noiseMix;
			return sig * chop * (1.0f - 0.55f * norm) + jamSignal;
		}
		// > 0.80: roaring EW barrage completely drowning useful carrier (< 5%).
		double sweepFrac = (t * 3.7) - Math.floor(t * 3.7);
		double fSweep = 240.0 + 1_900.0 * sweepFrac;
		sawPhase = (sawPhase + fSweep / SAMPLE_RATE_HZ) % 1.0;
		float saw = (float) (2.0 * sawPhase - 1.0);
		float roar = 0.62f * white + 0.22f * pink + 0.24f * saw;
		return sig * 0.03f + roar;
	}

	private float stepNaturalCrackle() {
		if (crackleEpisodeSamplesLeft <= 0) {
			if (--samplesUntilCrackle <= 0) {
				crackleEpisodeSamplesLeft = nextRangeSamples(0.20, 0.85);
				samplesUntilNextPop = nextRangeSamples(0.005, 0.045);
				samplesUntilCrackle = nextRangeSamples(8.0, 22.0);
			}
			return 0.0f;
		}
		crackleEpisodeSamplesLeft--;
		if (crackleBurstSamplesLeft > 0) {
			crackleBurstSamplesLeft--;
			return nextWhiteNoise() * 0.105f;
		}
		if (--samplesUntilNextPop <= 0) {
			crackleBurstSamplesLeft = nextRangeSamples(0.002, 0.005); // 2-5 ms pop
			samplesUntilNextPop = nextRangeSamples(0.035, 0.140);
		}
		return 0.0f;
	}

	private void resetProfileFilters() {
		hhHpf.reset();
		hhLpf.reset();
		hhPeak.reset();
		cabHpf.reset();
		cabLpf.reset();
		cabPeak.reset();
	}

	private int nextRangeSamples(double minSec, double maxSec) {
		double u = nextUnit();
		return Math.max(1, (int) Math.round((minSec + (maxSec - minSec) * u) * SAMPLE_RATE_HZ));
	}

	private float nextWhiteNoise() {
		long x = rng;
		x ^= x << 13;
		x ^= x >>> 7;
		x ^= x << 17;
		rng = x == 0L ? 1L : x;
		return (((x >>> 16) & 0xFFFF) / 32768.0f) - 1.0f;
	}

	private float nextUnit() {
		long x = rng;
		x ^= x << 13;
		x ^= x >>> 7;
		x ^= x << 17;
		rng = x == 0L ? 1L : x;
		return ((x >>> 40) & 0xFFFFFF) / (float) 0x1000000;
	}

	private float nextPinkNoise() {
		float w = nextWhiteNoise();
		pinkB0 = 0.99765f * pinkB0 + w * 0.0990460f;
		pinkB1 = 0.96300f * pinkB1 + w * 0.2965164f;
		pinkB2 = 0.57000f * pinkB2 + w * 1.0526913f;
		return Math.clamp((pinkB0 + pinkB1 + pinkB2 + w * 0.1848f) * 0.45f, -1.0f, 1.0f);
	}
}

package com.sector0.client.audio;

import net.minecraft.client.resources.sounds.AbstractTickableSoundInstance;
import net.minecraft.client.resources.sounds.SoundInstance;
import net.minecraft.sounds.SoundEvent;
import net.minecraft.sounds.SoundSource;

/**
 * Smoothly tracked looping sound instance for wave-retarded 3D UAV propulsion loops
 * ({@link Attenuation#LINEAR} at solved emission position {@code p(t_e)}) and non-positional
 * operator headset/radio static loops ({@link Attenuation#NONE}, {@code relative = true}).
 */
public final class RetardedLoopSound extends AbstractTickableSoundInstance {
	private static final float VOLUME_LERP = 0.35f;
	private static final float PITCH_LERP = 0.35f;
	private static final float LOWPASS_LERP = 0.30f;

	private double targetX;
	private double targetY;
	private double targetZ;
	private float targetVolume;
	private float targetPitch;
	private float lowPassGainHf = UavAcousticPhysics.MAX_LOWPASS_GAIN_HF;
	private float targetLowPassGainHf = UavAcousticPhysics.MAX_LOWPASS_GAIN_HF;

	public RetardedLoopSound(
		SoundEvent event,
		SoundSource source,
		double x,
		double y,
		double z,
		float initialVolume,
		float initialPitch,
		boolean relative
	) {
		this(
			event, source, x, y, z, initialVolume, initialPitch, relative,
			UavAcousticPhysics.MAX_LOWPASS_GAIN_HF
		);
	}

	public RetardedLoopSound(
		SoundEvent event,
		SoundSource source,
		double x,
		double y,
		double z,
		float initialVolume,
		float initialPitch,
		boolean relative,
		float initialLowPassGainHf
	) {
		super(event, source, SoundInstance.createUnseededRandom());
		this.looping = true;
		this.delay = 0;
		this.x = finiteOrZero(x);
		this.y = finiteOrZero(y);
		this.z = finiteOrZero(z);
		this.targetX = this.x;
		this.targetY = this.y;
		this.targetZ = this.z;
		this.relative = relative;
		this.attenuation = relative ? Attenuation.NONE : Attenuation.LINEAR;
		this.volume = clampVolume(initialVolume);
		this.targetVolume = this.volume;
		this.pitch = clampPitch(initialPitch);
		this.targetPitch = this.pitch;
		this.lowPassGainHf = clampLowPassGainHf(initialLowPassGainHf);
		this.targetLowPassGainHf = this.lowPassGainHf;
	}

	@Override
	public boolean canStartSilent() {
		return true;
	}

	public void updateTarget(double x, double y, double z, float volume, float pitch) {
		updateTarget(x, y, z, volume, pitch, UavAcousticPhysics.MAX_LOWPASS_GAIN_HF);
	}

	public void updateTarget(
		double x,
		double y,
		double z,
		float volume,
		float pitch,
		float lowPassGainHf
	) {
		if (Double.isFinite(x) && Double.isFinite(y) && Double.isFinite(z)) {
			this.targetX = x;
			this.targetY = y;
			this.targetZ = z;
		}
		this.targetVolume = clampVolume(volume);
		this.targetPitch = clampPitch(pitch);
		this.targetLowPassGainHf = clampLowPassGainHf(lowPassGainHf);
	}

	public float lowPassGainHf() {
		return lowPassGainHf;
	}

	public float targetLowPassGainHf() {
		return targetLowPassGainHf;
	}

	public float currentVolume() {
		return this.volume;
	}

	public void stopLoop() {
		this.volume = 0.0f;
		this.targetVolume = 0.0f;
		this.stop();
	}

	public float targetVolume() {
		return targetVolume;
	}

	public float targetPitch() {
		return targetPitch;
	}

	@Override
	public void tick() {
		if (this.isStopped()) {
			return;
		}
		this.x = this.targetX;
		this.y = this.targetY;
		this.z = this.targetZ;
		this.volume = clampVolume(this.volume + (this.targetVolume - this.volume) * VOLUME_LERP);
		this.pitch = clampPitch(this.pitch + (this.targetPitch - this.pitch) * PITCH_LERP);
		this.lowPassGainHf = clampLowPassGainHf(
			this.lowPassGainHf + (this.targetLowPassGainHf - this.lowPassGainHf) * LOWPASS_LERP
		);
	}

	private static double finiteOrZero(double v) {
		return Double.isFinite(v) ? v : 0.0;
	}

	private static float clampVolume(float v) {
		return Float.isFinite(v) ? Math.clamp(v, 0.0f, 1.0f) : 0.0f;
	}

	private static float clampPitch(float p) {
		return Float.isFinite(p) ? Math.clamp(p, 0.5f, 2.0f) : 1.0f;
	}

	private static float clampLowPassGainHf(float gainHf) {
		return Float.isFinite(gainHf)
			? Math.clamp(gainHf, UavAcousticPhysics.MIN_LOWPASS_GAIN_HF, UavAcousticPhysics.MAX_LOWPASS_GAIN_HF)
			: UavAcousticPhysics.MAX_LOWPASS_GAIN_HF;
	}
}

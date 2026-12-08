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

	private double targetX;
	private double targetY;
	private double targetZ;
	private float targetVolume;
	private float targetPitch;
	private boolean targetRelative;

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
		this.targetRelative = relative;
		this.attenuation = relative ? Attenuation.NONE : Attenuation.LINEAR;
		this.volume = clampVolume(initialVolume);
		this.targetVolume = this.volume;
		this.pitch = clampPitch(initialPitch);
		this.targetPitch = this.pitch;
	}

	@Override
	public boolean canStartSilent() {
		return true;
	}

	public void updateTarget(double x, double y, double z, float volume, float pitch, boolean relative) {
		if (Double.isFinite(x) && Double.isFinite(y) && Double.isFinite(z)) {
			this.targetX = x;
			this.targetY = y;
			this.targetZ = z;
		}
		this.targetVolume = clampVolume(volume);
		this.targetPitch = clampPitch(pitch);
		this.targetRelative = relative;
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
		this.relative = this.targetRelative;
		this.attenuation = this.targetRelative ? Attenuation.NONE : Attenuation.LINEAR;
		this.volume = clampVolume(this.volume + (this.targetVolume - this.volume) * VOLUME_LERP);
		this.pitch = clampPitch(this.pitch + (this.targetPitch - this.pitch) * PITCH_LERP);
	}

	private static double finiteOrZero(double v) {
		return Double.isFinite(v) ? v : 0.0;
	}

	private static float clampVolume(float v) {
		return Float.isFinite(v) ? Math.clamp(v, 0.0f, 1.5f) : 0.0f;
	}

	private static float clampPitch(float p) {
		return Float.isFinite(p) ? Math.clamp(p, 0.5f, 2.0f) : 1.0f;
	}
}

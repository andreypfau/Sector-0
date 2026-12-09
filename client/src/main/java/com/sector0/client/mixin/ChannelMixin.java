package com.sector0.client.mixin;

import com.mojang.blaze3d.audio.Channel;
import com.sector0.client.audio.OpenAlEfxReverb;
import com.sector0.client.audio.Sector0AudioEngine;
import java.util.concurrent.atomic.AtomicBoolean;
import org.lwjgl.openal.AL;
import org.lwjgl.openal.AL10;
import org.lwjgl.openal.AL11;
import org.lwjgl.openal.ALCapabilities;
import org.lwjgl.openal.EXTEfx;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/**
 * Adds safe OpenAL EFX direct low-pass filter control ({@code AL_LOWPASS_GAINHF}) to Minecraft
 * audio {@link Channel} instances, with graceful no-op fallback when {@code ALC_EXT_EFX} is absent.
 */
@Mixin(Channel.class)
public abstract class ChannelMixin
	implements Sector0AudioEngine.LowPassFilterAccess, Sector0AudioEngine.ReverbSendAccess {
	@Unique
	private static final float SECTOR0$MIN_GAIN_HF = 0.08f;

	@Unique
	private static final float SECTOR0$BYPASS_THRESHOLD = 0.99f;

	@Unique
	private static final float SECTOR0$UPDATE_EPS = 0.004f;

	@Shadow
	@Final
	private int source;

	@Shadow
	@Final
	private AtomicBoolean initialized;

	@Unique
	private int sector0$lowPassFilter;

	@Unique
	private float sector0$lastGainHf = 1.0f;

	@Unique
	private boolean sector0$filterAttached;

	@Unique
	private int sector0$reverbSendFilter;

	@Unique
	private float sector0$lastReverbGain;

	@Unique
	private float sector0$lastReverbGainHf = 1.0f;

	@Unique
	private boolean sector0$reverbAttached;

	@Override
	public void sector0$setLowPass(float gainHf) {
		if (!this.initialized.get() || this.source <= 0) {
			return;
		}
		float clamped = Float.isFinite(gainHf) ? Math.clamp(gainHf, SECTOR0$MIN_GAIN_HF, 1.0f) : 1.0f;
		if (clamped >= SECTOR0$BYPASS_THRESHOLD) {
			if (!this.sector0$filterAttached) {
				this.sector0$lastGainHf = 1.0f;
				return;
			}
			try {
				ALCapabilities caps = AL.getCapabilities();
				if (caps == null || !caps.ALC_EXT_EFX) {
					return;
				}
				AL10.alSourcei(this.source, EXTEfx.AL_DIRECT_FILTER, EXTEfx.AL_FILTER_NULL);
				sector0$drainAlErrors();
				this.sector0$filterAttached = false;
				this.sector0$lastGainHf = 1.0f;
			} catch (Throwable ignored) {
				sector0$drainAlErrors();
			}
			return;
		}
		if (this.sector0$filterAttached && Math.abs(clamped - this.sector0$lastGainHf) < SECTOR0$UPDATE_EPS) {
			return;
		}
		try {
			ALCapabilities caps = AL.getCapabilities();
			if (caps == null || !caps.ALC_EXT_EFX) {
				return;
			}
			if (this.sector0$lowPassFilter == 0) {
				int filter = EXTEfx.alGenFilters();
				if (filter <= 0 || AL10.alGetError() != AL10.AL_NO_ERROR) {
					sector0$drainAlErrors();
					return;
				}
				this.sector0$lowPassFilter = filter;
				EXTEfx.alFilteri(filter, EXTEfx.AL_FILTER_TYPE, EXTEfx.AL_FILTER_LOWPASS);
				EXTEfx.alFilterf(filter, EXTEfx.AL_LOWPASS_GAIN, 1.0f);
			}
			EXTEfx.alFilterf(this.sector0$lowPassFilter, EXTEfx.AL_LOWPASS_GAINHF, clamped);
			// Re-attach AL_DIRECT_FILTER so OpenAL Soft applies updated filter coefficients to the source.
			AL10.alSourcei(this.source, EXTEfx.AL_DIRECT_FILTER, this.sector0$lowPassFilter);
			if (AL10.alGetError() == AL10.AL_NO_ERROR) {
				this.sector0$filterAttached = true;
				this.sector0$lastGainHf = clamped;
			} else {
				sector0$drainAlErrors();
			}
		} catch (Throwable ignored) {
			sector0$drainAlErrors();
		}
	}

	@Override
	public void sector0$setReverbSend(float wetGain, float wetGainHf) {
		if (!this.initialized.get() || this.source <= 0) {
			return;
		}
		float gain = Float.isFinite(wetGain) ? Math.clamp(wetGain, 0.0f, 1.0f) : 0.0f;
		float gainHf = Float.isFinite(wetGainHf) ? Math.clamp(wetGainHf, 0.15f, 1.0f) : 0.85f;
		if (gain <= 0.01f) {
			if (!this.sector0$reverbAttached) {
				this.sector0$lastReverbGain = 0.0f;
				return;
			}
			try {
				ALCapabilities caps = AL.getCapabilities();
				if (caps == null || !caps.ALC_EXT_EFX) {
					return;
				}
				AL11.alSource3i(this.source, EXTEfx.AL_AUXILIARY_SEND_FILTER, EXTEfx.AL_EFFECTSLOT_NULL, 0, EXTEfx.AL_FILTER_NULL);
				sector0$drainAlErrors();
				this.sector0$reverbAttached = false;
				this.sector0$lastReverbGain = 0.0f;
			} catch (Throwable ignored) {
				sector0$drainAlErrors();
			}
			return;
		}
		if (this.sector0$reverbAttached
			&& Math.abs(gain - this.sector0$lastReverbGain) < SECTOR0$UPDATE_EPS
			&& Math.abs(gainHf - this.sector0$lastReverbGainHf) < SECTOR0$UPDATE_EPS) {
			return;
		}
		try {
			ALCapabilities caps = AL.getCapabilities();
			if (caps == null || !caps.ALC_EXT_EFX) {
				return;
			}
			int slot = OpenAlEfxReverb.auxiliaryEffectSlotOnAudioThread();
			if (slot <= 0) {
				return;
			}
			if (this.sector0$reverbSendFilter == 0) {
				int filter = EXTEfx.alGenFilters();
				if (filter <= 0 || AL10.alGetError() != AL10.AL_NO_ERROR) {
					sector0$drainAlErrors();
					return;
				}
				this.sector0$reverbSendFilter = filter;
				EXTEfx.alFilteri(filter, EXTEfx.AL_FILTER_TYPE, EXTEfx.AL_FILTER_LOWPASS);
			}
			EXTEfx.alFilterf(this.sector0$reverbSendFilter, EXTEfx.AL_LOWPASS_GAIN, gain);
			EXTEfx.alFilterf(this.sector0$reverbSendFilter, EXTEfx.AL_LOWPASS_GAINHF, gainHf);
			AL11.alSource3i(this.source, EXTEfx.AL_AUXILIARY_SEND_FILTER, slot, 0, this.sector0$reverbSendFilter);
			if (AL10.alGetError() == AL10.AL_NO_ERROR) {
				this.sector0$reverbAttached = true;
				this.sector0$lastReverbGain = gain;
				this.sector0$lastReverbGainHf = gainHf;
			} else {
				sector0$drainAlErrors();
			}
		} catch (Throwable ignored) {
			sector0$drainAlErrors();
		}
	}

	@Unique
	private static void sector0$drainAlErrors() {
		try {
			for (int i = 0; i < 8 && AL10.alGetError() != AL10.AL_NO_ERROR; i++) {
				// Keep OpenAL error state clean for vanilla OpenAlUtil.checkALError.
			}
		} catch (Throwable ignored) {
		}
	}

	@Inject(method = "destroy()V", at = @At("HEAD"))
	private void sector0$destroyLowPassFilter(CallbackInfo ci) {
		int filter = this.sector0$lowPassFilter;
		int reverbFilter = this.sector0$reverbSendFilter;
		this.sector0$lowPassFilter = 0;
		this.sector0$filterAttached = false;
		this.sector0$lastGainHf = 1.0f;
		this.sector0$reverbSendFilter = 0;
		this.sector0$reverbAttached = false;
		this.sector0$lastReverbGain = 0.0f;
		this.sector0$lastReverbGainHf = 1.0f;
		if (filter == 0 && reverbFilter == 0) {
			return;
		}
		try {
			ALCapabilities caps = AL.getCapabilities();
			if (caps == null || !caps.ALC_EXT_EFX) {
				return;
			}
			if (this.initialized.get() && this.source > 0) {
				if (filter != 0) {
					AL10.alSourcei(this.source, EXTEfx.AL_DIRECT_FILTER, EXTEfx.AL_FILTER_NULL);
				}
				if (reverbFilter != 0) {
					AL11.alSource3i(this.source, EXTEfx.AL_AUXILIARY_SEND_FILTER, EXTEfx.AL_EFFECTSLOT_NULL, 0, EXTEfx.AL_FILTER_NULL);
				}
			}
			if (filter != 0) {
				EXTEfx.alDeleteFilters(filter);
			}
			if (reverbFilter != 0) {
				EXTEfx.alDeleteFilters(reverbFilter);
			}
		} catch (Throwable ignored) {
		}
	}
}

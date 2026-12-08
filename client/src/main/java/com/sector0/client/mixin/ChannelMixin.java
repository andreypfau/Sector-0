package com.sector0.client.mixin;

import com.mojang.blaze3d.audio.Channel;
import com.sector0.client.audio.Sector0AudioEngine;
import java.util.concurrent.atomic.AtomicBoolean;
import org.lwjgl.openal.AL;
import org.lwjgl.openal.AL10;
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
public abstract class ChannelMixin implements Sector0AudioEngine.LowPassFilterAccess {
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
				this.sector0$filterAttached = false;
				this.sector0$lastGainHf = 1.0f;
			} catch (Throwable ignored) {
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
				if (filter <= 0) {
					return;
				}
				this.sector0$lowPassFilter = filter;
				EXTEfx.alFilteri(filter, EXTEfx.AL_FILTER_TYPE, EXTEfx.AL_FILTER_LOWPASS);
				EXTEfx.alFilterf(filter, EXTEfx.AL_LOWPASS_GAIN, 1.0f);
			}
			EXTEfx.alFilterf(this.sector0$lowPassFilter, EXTEfx.AL_LOWPASS_GAINHF, clamped);
			// Re-attach AL_DIRECT_FILTER so OpenAL Soft applies updated filter coefficients to the source.
			AL10.alSourcei(this.source, EXTEfx.AL_DIRECT_FILTER, this.sector0$lowPassFilter);
			this.sector0$filterAttached = true;
			this.sector0$lastGainHf = clamped;
		} catch (Throwable ignored) {
		}
	}

	@Inject(method = "destroy()V", at = @At("HEAD"))
	private void sector0$destroyLowPassFilter(CallbackInfo ci) {
		int filter = this.sector0$lowPassFilter;
		this.sector0$lowPassFilter = 0;
		this.sector0$filterAttached = false;
		this.sector0$lastGainHf = 1.0f;
		if (filter == 0) {
			return;
		}
		try {
			ALCapabilities caps = AL.getCapabilities();
			if (caps == null || !caps.ALC_EXT_EFX) {
				return;
			}
			if (this.initialized.get() && this.source > 0) {
				AL10.alSourcei(this.source, EXTEfx.AL_DIRECT_FILTER, EXTEfx.AL_FILTER_NULL);
			}
			EXTEfx.alDeleteFilters(filter);
		} catch (Throwable ignored) {
		}
	}
}

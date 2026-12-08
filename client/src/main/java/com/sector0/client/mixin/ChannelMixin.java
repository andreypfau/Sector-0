package com.sector0.client.mixin;

import com.mojang.blaze3d.audio.Channel;
import com.sector0.client.audio.Sector0AudioEngine.LowPassFilterAccess;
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
 * Adds a real OpenAL {@code ALC_EXT_EFX} low-pass direct filter hook on each {@link Channel}
 * for Adrenaline/Morphine acoustic muffling, gracefully no-oping when EFX is unsupported and
 * releasing the filter object on {@link Channel#destroy()}.
 */
@Mixin(Channel.class)
public abstract class ChannelMixin implements LowPassFilterAccess {
	@Shadow
	@Final
	private int source;

	@Shadow
	@Final
	private AtomicBoolean initialized;

	@Unique
	private int sector0$lowPassFilterId;

	@Unique
	private float sector0$appliedGainHf = 1.0f;

	@Override
	public void sector0$setLowPass(float gainHf) {
		if (!this.initialized.get() || this.source <= 0) {
			return;
		}
		float clamped = Float.isFinite(gainHf) ? Math.clamp(gainHf, 0.08f, 1.0f) : 1.0f;
		if (Math.abs(clamped - this.sector0$appliedGainHf) < 0.004f) {
			return;
		}
		try {
			ALCapabilities caps = AL.getCapabilities();
			if (caps == null || !caps.ALC_EXT_EFX) {
				return;
			}
			if (clamped >= 0.99f) {
				if (this.sector0$appliedGainHf < 0.99f) {
					AL10.alSourcei(this.source, EXTEfx.AL_DIRECT_FILTER, EXTEfx.AL_FILTER_NULL);
					AL10.alGetError();
				}
				this.sector0$appliedGainHf = 1.0f;
				return;
			}
			if (this.sector0$lowPassFilterId == 0) {
				int filterId = EXTEfx.alGenFilters();
				if (AL10.alGetError() != AL10.AL_NO_ERROR || filterId == 0) {
					return;
				}
				EXTEfx.alFilteri(filterId, EXTEfx.AL_FILTER_TYPE, EXTEfx.AL_FILTER_LOWPASS);
				EXTEfx.alFilterf(filterId, EXTEfx.AL_LOWPASS_GAIN, 1.0f);
				if (AL10.alGetError() != AL10.AL_NO_ERROR) {
					EXTEfx.alDeleteFilters(filterId);
					AL10.alGetError();
					return;
				}
				this.sector0$lowPassFilterId = filterId;
			}
			EXTEfx.alFilterf(this.sector0$lowPassFilterId, EXTEfx.AL_LOWPASS_GAINHF, clamped);
			// OpenAL EFX requires re-attaching AL_DIRECT_FILTER after parameter edits so OpenAL Soft latches the new GainHF.
			AL10.alSourcei(this.source, EXTEfx.AL_DIRECT_FILTER, this.sector0$lowPassFilterId);
			AL10.alGetError();
			this.sector0$appliedGainHf = clamped;
		} catch (Throwable ignored) {
		}
	}

	@Inject(method = "destroy()V", at = @At("HEAD"))
	private void sector0$cleanupLowPassFilter(CallbackInfo ci) {
		int filterId = this.sector0$lowPassFilterId;
		if (filterId == 0) {
			return;
		}
		this.sector0$lowPassFilterId = 0;
		this.sector0$appliedGainHf = 1.0f;
		try {
			ALCapabilities caps = AL.getCapabilities();
			if (caps != null && caps.ALC_EXT_EFX) {
				if (this.initialized.get() && this.source > 0) {
					AL10.alSourcei(this.source, EXTEfx.AL_DIRECT_FILTER, EXTEfx.AL_FILTER_NULL);
				}
				EXTEfx.alDeleteFilters(filterId);
				AL10.alGetError();
			}
		} catch (Throwable ignored) {
		}
	}
}

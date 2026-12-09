package com.sector0.client.audio;

import com.sector0.client.audio.RoomAcousticsSolver.RoomAcoustics;
import org.lwjgl.openal.AL;
import org.lwjgl.openal.AL10;
import org.lwjgl.openal.ALCapabilities;
import org.lwjgl.openal.EXTEfx;

/**
 * Shared OpenAL EFX Auxiliary Effect Slot ({@code AL_EFFECT_EAXREVERB} with {@code AL_EFFECT_REVERB}
 * fallback) updated smoothly at ~6 Hz strictly from the listener's voxel room acoustics.
 * All GL/AL calls gracefully no-op if {@code ALC_EXT_EFX} is unavailable on the host audio driver.
 */
public final class OpenAlEfxReverb {
	private static volatile int auxSlot;
	private static volatile int reverbEffect;
	private static volatile boolean usingEaxReverb;
	private static volatile boolean unavailable;
	private static volatile boolean liveIndoorReverbActive;
	private static volatile RoomAcoustics latestListenerRoom = RoomAcoustics.OPEN_AIR;

	private OpenAlEfxReverb() {
	}

	/** Latest listener room estimate published on the client thread for gameplay/tail queries. */
	public static RoomAcoustics latestListenerRoom() {
		return latestListenerRoom;
	}

	public static void setLatestListenerRoom(RoomAcoustics room) {
		latestListenerRoom = room != null ? room : RoomAcoustics.OPEN_AIR;
	}

	/** True when real-time OpenAL EFX reverb is live and the listener is indoors. */
	public static boolean isLiveIndoorReverbActive() {
		return liveIndoorReverbActive && auxSlot > 0;
	}

	/** Returns the shared OpenAL auxiliary effect slot handle (or 0 if unavailable). Call on audio thread. */
	public static int auxiliaryEffectSlotOnAudioThread() {
		if (unavailable) {
			return 0;
		}
		if (auxSlot <= 0) {
			ensureInitializedOnAudioThread();
		}
		return auxSlot;
	}

	/** Updates the shared listener EAX reverb slot on the OpenAL executor thread. */
	public static void updateListenerReverbOnAudioThread(RoomAcoustics room) {
		RoomAcoustics safe = room != null ? room : RoomAcoustics.OPEN_AIR;
		if (unavailable) {
			liveIndoorReverbActive = false;
			return;
		}
		if (!ensureInitializedOnAudioThread()) {
			liveIndoorReverbActive = false;
			return;
		}
		try {
			ALCapabilities caps = AL.getCapabilities();
			if (caps == null || !caps.ALC_EXT_EFX || auxSlot <= 0 || reverbEffect <= 0) {
				liveIndoorReverbActive = false;
				return;
			}
			float enc = Math.clamp(safe.enclosure01(), 0.0f, 1.0f);
			float decay = Math.clamp(safe.decayTimeS(), 0.35f, 2.40f);
			float decayHf = Math.clamp(safe.decayHfRatio(), 0.30f, 0.92f);
			float reflGain = Math.clamp(safe.reflectionsGain(), 0.0f, 1.35f);
			float lateGain = Math.clamp(safe.lateReverbGain(), 0.0f, 1.40f);
			float density = Math.clamp(0.45f + 0.50f * safe.reflectivity01(), 0.35f, 1.0f);
			float diffusion = Math.clamp(0.55f + 0.40f * enc, 0.45f, 1.0f);
			float slotGain = enc >= RoomAcousticsSolver.INDOOR_REVERB_MIN_ENCLOSURE ? 0.95f : 0.0f;

			if (usingEaxReverb) {
				EXTEfx.alEffectf(reverbEffect, EXTEfx.AL_EAXREVERB_DENSITY, density);
				EXTEfx.alEffectf(reverbEffect, EXTEfx.AL_EAXREVERB_DIFFUSION, diffusion);
				EXTEfx.alEffectf(reverbEffect, EXTEfx.AL_EAXREVERB_GAIN, 0.34f);
				EXTEfx.alEffectf(reverbEffect, EXTEfx.AL_EAXREVERB_GAINHF, Math.clamp(0.55f + 0.38f * safe.reflectivity01(), 0.45f, 0.94f));
				EXTEfx.alEffectf(reverbEffect, EXTEfx.AL_EAXREVERB_DECAY_TIME, decay);
				EXTEfx.alEffectf(reverbEffect, EXTEfx.AL_EAXREVERB_DECAY_HFRATIO, decayHf);
				EXTEfx.alEffectf(reverbEffect, EXTEfx.AL_EAXREVERB_REFLECTIONS_GAIN, reflGain);
				EXTEfx.alEffectf(reverbEffect, EXTEfx.AL_EAXREVERB_REFLECTIONS_DELAY, Math.clamp(safe.roomSizeM() / 343.0f, 0.005f, 0.06f));
				EXTEfx.alEffectf(reverbEffect, EXTEfx.AL_EAXREVERB_LATE_REVERB_GAIN, lateGain);
				EXTEfx.alEffectf(reverbEffect, EXTEfx.AL_EAXREVERB_LATE_REVERB_DELAY, Math.clamp(safe.roomSizeM() / 190.0f, 0.012f, 0.085f));
				EXTEfx.alEffectf(reverbEffect, EXTEfx.AL_EAXREVERB_AIR_ABSORPTION_GAINHF, 0.992f);
			} else {
				EXTEfx.alEffectf(reverbEffect, EXTEfx.AL_REVERB_DENSITY, density);
				EXTEfx.alEffectf(reverbEffect, EXTEfx.AL_REVERB_DIFFUSION, diffusion);
				EXTEfx.alEffectf(reverbEffect, EXTEfx.AL_REVERB_GAIN, 0.34f);
				EXTEfx.alEffectf(reverbEffect, EXTEfx.AL_REVERB_GAINHF, Math.clamp(0.55f + 0.38f * safe.reflectivity01(), 0.45f, 0.94f));
				EXTEfx.alEffectf(reverbEffect, EXTEfx.AL_REVERB_DECAY_TIME, decay);
				EXTEfx.alEffectf(reverbEffect, EXTEfx.AL_REVERB_DECAY_HFRATIO, decayHf);
				EXTEfx.alEffectf(reverbEffect, EXTEfx.AL_REVERB_REFLECTIONS_GAIN, Math.min(reflGain, 1.0f));
				EXTEfx.alEffectf(reverbEffect, EXTEfx.AL_REVERB_LATE_REVERB_GAIN, Math.min(lateGain, 1.2f));
			}
			EXTEfx.alAuxiliaryEffectSlotf(auxSlot, EXTEfx.AL_EFFECTSLOT_GAIN, slotGain);
			// Re-attach effect so OpenAL Soft smoothly commits updated reverb parameters to the slot.
			EXTEfx.alAuxiliaryEffectSloti(auxSlot, EXTEfx.AL_EFFECTSLOT_EFFECT, reverbEffect);
			int err = AL10.alGetError();
			liveIndoorReverbActive = err == AL10.AL_NO_ERROR && enc >= 0.30f;
		} catch (Throwable ignored) {
			drainAlErrors();
			liveIndoorReverbActive = false;
		}
	}

	/** Synchronously clears tracked handle state on destroy/reload even if the audio executor dropped tasks. */
	public static void forceResetState() {
		auxSlot = 0;
		reverbEffect = 0;
		usingEaxReverb = false;
		unavailable = false;
		liveIndoorReverbActive = false;
		latestListenerRoom = RoomAcoustics.OPEN_AIR;
	}

	/** Cleans up the shared EFX auxiliary slot & effect on SoundEngine destroy/reload. */
	public static void destroyOnAudioThread() {
		int slot = auxSlot;
		int effect = reverbEffect;
		forceResetState();
		if (slot == 0 && effect == 0) {
			return;
		}
		try {
			ALCapabilities caps = AL.getCapabilities();
			if (caps == null || !caps.ALC_EXT_EFX) {
				return;
			}
			if (slot > 0) {
				EXTEfx.alAuxiliaryEffectSloti(slot, EXTEfx.AL_EFFECTSLOT_EFFECT, EXTEfx.AL_EFFECT_NULL);
				EXTEfx.alDeleteAuxiliaryEffectSlots(slot);
			}
			if (effect > 0) {
				EXTEfx.alDeleteEffects(effect);
			}
			drainAlErrors();
		} catch (Throwable ignored) {
			drainAlErrors();
		}
	}

	private static boolean ensureInitializedOnAudioThread() {
		if (auxSlot > 0 && reverbEffect > 0) {
			return true;
		}
		if (unavailable) {
			return false;
		}
		try {
			ALCapabilities caps = AL.getCapabilities();
			if (caps == null || !caps.ALC_EXT_EFX) {
				unavailable = true;
				return false;
			}
			AL10.alGetError(); // clear prior AL error state
			int slot = EXTEfx.alGenAuxiliaryEffectSlots();
			int effect = EXTEfx.alGenEffects();
			if (slot <= 0 || effect <= 0 || AL10.alGetError() != AL10.AL_NO_ERROR) {
				safeDelete(slot, effect);
				unavailable = true;
				return false;
			}
			boolean eax = true;
			EXTEfx.alEffecti(effect, EXTEfx.AL_EFFECT_TYPE, EXTEfx.AL_EFFECT_EAXREVERB);
			if (AL10.alGetError() != AL10.AL_NO_ERROR) {
				eax = false;
				EXTEfx.alEffecti(effect, EXTEfx.AL_EFFECT_TYPE, EXTEfx.AL_EFFECT_REVERB);
				if (AL10.alGetError() != AL10.AL_NO_ERROR) {
					safeDelete(slot, effect);
					unavailable = true;
					return false;
				}
			}
			EXTEfx.alAuxiliaryEffectSloti(slot, EXTEfx.AL_EFFECTSLOT_EFFECT, effect);
			EXTEfx.alAuxiliaryEffectSlotf(slot, EXTEfx.AL_EFFECTSLOT_GAIN, 0.0f);
			if (AL10.alGetError() != AL10.AL_NO_ERROR) {
				safeDelete(slot, effect);
				unavailable = true;
				return false;
			}
			auxSlot = slot;
			reverbEffect = effect;
			usingEaxReverb = eax;
			return true;
		} catch (Throwable ignored) {
			unavailable = true;
			return false;
		}
	}

	private static void safeDelete(int slot, int effect) {
		try {
			if (slot > 0) {
				EXTEfx.alDeleteAuxiliaryEffectSlots(slot);
			}
			if (effect > 0) {
				EXTEfx.alDeleteEffects(effect);
			}
			drainAlErrors();
		} catch (Throwable ignored) {
		}
	}

	private static void drainAlErrors() {
		try {
			for (int i = 0; i < 8 && AL10.alGetError() != AL10.AL_NO_ERROR; i++) {
				// Drain pending EFX error flags so vanilla OpenAlUtil.checkALError stays clean.
			}
		} catch (Throwable ignored) {
		}
	}
}

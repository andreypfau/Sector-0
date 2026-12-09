package com.sector0.client.mixin;

import com.mojang.blaze3d.audio.Listener;
import com.mojang.blaze3d.audio.ListenerTransform;
import com.sector0.client.audio.MedicalAudioController;
import com.sector0.client.audio.RetardedLoopSound;
import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.audio.Sector0AudioEngine.LowPassFilterAccess;
import com.sector0.client.render.MedicalShaderBridge;
import com.sector0.client.uav.UavCameraState;
import java.util.Map;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.client.resources.sounds.SoundInstance;
import net.minecraft.client.sounds.ChannelAccess;
import net.minecraft.client.sounds.SoundEngine;
import net.minecraft.client.sounds.SoundEngineExecutor;
import net.minecraft.resources.Identifier;
import net.minecraft.sounds.SoundSource;
import net.minecraft.world.phys.Vec3;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.Unique;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

/**
 * Anchors OpenAL's 3D listener to the operator's physical body while viewing a remote UAV feed,
 * drives real-time Adrenaline/Morphine OpenAL low-pass muffling, volume focus ducking, and
 * Morphine pitch warp across world sounds, and pushes per-source OpenAL EFX low-pass filtering
 * onto active 3D {@link RetardedLoopSound} UAV propulsion loops (combining both via {@code Math.min}).
 */
@Mixin(SoundEngine.class)
public abstract class SoundEngineMixin {
	@Shadow
	private boolean loaded;

	@Shadow
	@Final
	private Listener listener;

	@Shadow
	@Final
	private SoundEngineExecutor executor;

	@Shadow
	@Final
	private Map<SoundInstance, ChannelAccess.ChannelHandle> instanceToChannel;

	@Shadow
	private float calculateVolume(SoundInstance soundInstance) {
		throw new AssertionError();
	}

	@Shadow
	private float calculatePitch(SoundInstance soundInstance) {
		throw new AssertionError();
	}

	@Unique
	private boolean sector0$wasDrugAudioActive;

	@Unique
	private boolean sector0$wasWorldLowPassActive;

	@Unique
	private static boolean sector0$shouldApplyDrugAudio(SoundInstance sound) {
		if (sound == null) {
			return false;
		}
		SoundSource src = sound.getSource();
		if (src == SoundSource.MASTER || src == SoundSource.UI) {
			return false;
		}
		Identifier id = sound.getIdentifier();
		if (id == null) {
			return true;
		}
		String path = id.getPath();
		return !path.startsWith("med.") && !path.equals("audio.tinnitus_mild") && !path.equals("abrams.concussion_ring");
	}

	@Unique
	private static float sector0$retardedLowPassOrOne(SoundInstance sound) {
		if (sound instanceof RetardedLoopSound retarded && !retarded.isRelative() && !retarded.isStopped()) {
			return retarded.lowPassGainHf();
		}
		return 1.0f;
	}

	@Inject(method = "updateSource(Lnet/minecraft/client/Camera;)V", at = @At("HEAD"), cancellable = true)
	private void sector0$anchorListenerToOperatorBodyInUavCam(Camera camera, CallbackInfo ci) {
		if (!this.loaded || camera == null || !camera.isInitialized() || !UavCameraState.shared().isActive()) {
			return;
		}
		Minecraft mc = Minecraft.getInstance();
		LocalPlayer player = mc != null ? mc.player : null;
		if (player == null) {
			return;
		}
		float partialTick = camera.getCameraEntityPartialTicks(mc.getDeltaTracker());
		Vec3 bodyEyePos = player.getEyePosition(partialTick);
		Vec3 bodyForward = player.getViewVector(partialTick);
		Vec3 bodyUp = player.getUpVector(partialTick);
		ListenerTransform bodyTransform = new ListenerTransform(bodyEyePos, bodyForward, bodyUp);
		this.executor.execute(() -> this.listener.setTransform(bodyTransform));
		ci.cancel();
	}

	@Inject(method = "calculateVolume(Lnet/minecraft/client/resources/sounds/SoundInstance;)F", at = @At("RETURN"), cancellable = true)
	private void sector0$applyDrugVolumeMuffle(SoundInstance sound, CallbackInfoReturnable<Float> cir) {
		if (!sector0$shouldApplyDrugAudio(sound)) {
			return;
		}
		float adren = MedicalShaderBridge.adrenalineIntensity01();
		float morph = MedicalShaderBridge.morphineIntensity01();
		if (adren <= 0.01f && morph <= 0.01f) {
			return;
		}
		float mult = MedicalAudioController.computeDrugVolumeMultiplier(adren, morph);
		cir.setReturnValue(Math.clamp(cir.getReturnValueF() * mult, 0.0f, 1.0f));
	}

	@Inject(method = "calculatePitch(Lnet/minecraft/client/resources/sounds/SoundInstance;)F", at = @At("RETURN"), cancellable = true)
	private void sector0$applyDrugPitchWarp(SoundInstance sound, CallbackInfoReturnable<Float> cir) {
		if (!sector0$shouldApplyDrugAudio(sound)) {
			return;
		}
		float adren = MedicalShaderBridge.adrenalineIntensity01();
		float morph = MedicalShaderBridge.morphineIntensity01();
		if (adren <= 0.05f && morph <= 0.05f) {
			return;
		}
		float tSec = (float) ((System.nanoTime() & 0x3FFF_FFFF_FFFFL) * 1e-9);
		float mult = MedicalAudioController.computeDrugPitchMultiplier(adren, morph, tSec);
		if (Math.abs(mult - 1.0f) > 1e-4f) {
			cir.setReturnValue(Math.clamp(cir.getReturnValueF() * mult, 0.5f, 2.0f));
		}
	}

	@Inject(
		method = "play(Lnet/minecraft/client/resources/sounds/SoundInstance;)Lnet/minecraft/client/sounds/SoundEngine$PlayResult;",
		at = @At("RETURN")
	)
	private void sector0$applyInitialFiltersOnPlay(SoundInstance sound, CallbackInfoReturnable<SoundEngine.PlayResult> cir) {
		if (!this.loaded || cir.getReturnValue() == SoundEngine.PlayResult.NOT_STARTED || sound == null) {
			return;
		}
		boolean isRetarded3d = sound instanceof RetardedLoopSound retarded && !retarded.isRelative();
		boolean worldFilterEligible = sector0$shouldApplyDrugAudio(sound);
		float adren = worldFilterEligible ? MedicalShaderBridge.adrenalineIntensity01() : 0.0f;
		float morph = worldFilterEligible ? MedicalShaderBridge.morphineIntensity01() : 0.0f;
		boolean drugActive = worldFilterEligible && (adren > 0.01f || morph > 0.01f);
		float worldGainHf = worldFilterEligible ? Sector0AudioEngine.computeWorldLowPassGainHf() : 1.0f;
		boolean worldLowPassActive = worldFilterEligible && worldGainHf < 0.995f;
		if (!isRetarded3d && !drugActive && !worldLowPassActive) {
			return;
		}
		ChannelAccess.ChannelHandle handle = this.instanceToChannel.get(sound);
		if (handle == null || handle.isStopped()) {
			return;
		}
		float uavGainHf = isRetarded3d ? sector0$retardedLowPassOrOne(sound) : 1.0f;
		float combinedGainHf = Math.min(worldGainHf, uavGainHf);
		if (drugActive) {
			float targetVol = this.calculateVolume(sound);
			handle.execute(channel -> {
				if (channel instanceof LowPassFilterAccess lpf) {
					lpf.sector0$setLowPass(combinedGainHf);
				}
				channel.setVolume(targetVol);
			});
		} else {
			handle.execute(channel -> {
				if (channel instanceof LowPassFilterAccess lpf) {
					lpf.sector0$setLowPass(combinedGainHf);
				}
			});
		}
	}

	@Inject(method = "tickInGameSound()V", at = @At("TAIL"))
	private void sector0$updateLiveAudioFilters(CallbackInfo ci) {
		if (!this.loaded || this.instanceToChannel.isEmpty()) {
			return;
		}
		float adren = MedicalShaderBridge.adrenalineIntensity01();
		float morph = MedicalShaderBridge.morphineIntensity01();
		boolean drugActive = adren > 0.01f || morph > 0.01f;
		boolean drugChangedOrActive = drugActive || this.sector0$wasDrugAudioActive;
		this.sector0$wasDrugAudioActive = drugActive;
		float worldGainHf = Sector0AudioEngine.computeWorldLowPassGainHf();
		boolean worldFilterActive = drugActive || worldGainHf < 0.995f;
		boolean filterChangedOrActive = worldFilterActive || this.sector0$wasWorldLowPassActive;
		this.sector0$wasWorldLowPassActive = worldFilterActive;

		for (Map.Entry<SoundInstance, ChannelAccess.ChannelHandle> entry : this.instanceToChannel.entrySet()) {
			SoundInstance sound = entry.getKey();
			ChannelAccess.ChannelHandle handle = entry.getValue();
			if (handle == null || handle.isStopped() || sound == null || sound.getSound() == null) {
				continue;
			}
			boolean isRetarded3d = sound instanceof RetardedLoopSound retarded && !retarded.isRelative() && !retarded.isStopped();
			boolean applyWorldFilter = filterChangedOrActive && sector0$shouldApplyDrugAudio(sound);
			if (!isRetarded3d && !applyWorldFilter) {
				continue;
			}
			float uavGainHf = isRetarded3d ? sector0$retardedLowPassOrOne(sound) : 1.0f;
			float combinedGainHf = Math.min(applyWorldFilter ? worldGainHf : 1.0f, uavGainHf);
			if (applyWorldFilter && drugChangedOrActive) {
				float targetVol = this.calculateVolume(sound);
				float targetPitch = this.calculatePitch(sound);
				handle.execute(channel -> {
					if (channel instanceof LowPassFilterAccess lpf) {
						lpf.sector0$setLowPass(combinedGainHf);
					}
					channel.setVolume(targetVol);
					channel.setPitch(targetPitch);
				});
			} else {
				handle.execute(channel -> {
					if (channel instanceof LowPassFilterAccess lpf) {
						lpf.sector0$setLowPass(combinedGainHf);
					}
				});
			}
		}
	}
}

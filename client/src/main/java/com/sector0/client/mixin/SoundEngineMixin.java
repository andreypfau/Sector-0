package com.sector0.client.mixin;

import com.mojang.blaze3d.audio.Listener;
import com.mojang.blaze3d.audio.ListenerTransform;
import com.sector0.client.audio.RetardedLoopSound;
import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.uav.UavCameraState;
import java.util.Map;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.client.resources.sounds.SoundInstance;
import net.minecraft.client.sounds.ChannelAccess;
import net.minecraft.client.sounds.SoundEngine;
import net.minecraft.client.sounds.SoundEngineExecutor;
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
 * Keeps OpenAL's 3D listener anchored to the operator's physical body eye/look pose while viewing
 * a remote UAV camera feed ({@link UavCameraState#isActive()}), and pushes per-source OpenAL EFX
 * low-pass filter updates onto active 3D {@link RetardedLoopSound} channels.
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

	@Inject(
		method = "play(Lnet/minecraft/client/resources/sounds/SoundInstance;)Lnet/minecraft/client/sounds/SoundEngine$PlayResult;",
		at = @At("RETURN")
	)
	private void sector0$applyInitialRetardedLoopLowPass(
		SoundInstance soundInstance,
		CallbackInfoReturnable<SoundEngine.PlayResult> cir
	) {
		if (!this.loaded || !(soundInstance instanceof RetardedLoopSound retarded) || retarded.isRelative()) {
			return;
		}
		sector0$pushLowPass(this.instanceToChannel.get(soundInstance), retarded.lowPassGainHf());
	}

	@Inject(method = "tickInGameSound()V", at = @At("TAIL"))
	private void sector0$updateRetardedLoopLowPass(CallbackInfo ci) {
		if (!this.loaded || this.instanceToChannel.isEmpty()) {
			return;
		}
		for (Map.Entry<SoundInstance, ChannelAccess.ChannelHandle> entry : this.instanceToChannel.entrySet()) {
			if (!(entry.getKey() instanceof RetardedLoopSound retarded) || retarded.isRelative() || retarded.isStopped()) {
				continue;
			}
			sector0$pushLowPass(entry.getValue(), retarded.lowPassGainHf());
		}
	}

	@Unique
	private static void sector0$pushLowPass(ChannelAccess.ChannelHandle handle, float gainHf) {
		if (handle == null || handle.isStopped()) {
			return;
		}
		handle.execute(channel -> {
			if (channel instanceof Sector0AudioEngine.LowPassFilterAccess lpf) {
				lpf.sector0$setLowPass(gainHf);
			}
		});
	}
}

package com.sector0.client.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.map.ArtilleryStrategicCamera;
import com.sector0.client.uav.UavCameraState;
import net.minecraft.client.renderer.LevelRenderer;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.state.level.LevelRenderState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(LevelRenderer.class)
public abstract class LevelRendererMixin {
	@Inject(
		method = "submitBlockOutline(Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;Lnet/minecraft/client/renderer/state/level/LevelRenderState;)V",
		at = @At("HEAD"),
		cancellable = true
	)
	private void sector0$hideBlockOutlineWhileSeated(
		PoseStack poseStack,
		SubmitNodeCollector collector,
		LevelRenderState levelState,
		CallbackInfo ci
	) {
		if (Sector0ClientMod.worldState().localSeat().isPresent()
			|| UavCameraState.shared().shouldSuppressVanillaControls()
			|| Sector0ClientMod.isUavMissionScreenOpen()) {
			ci.cancel();
		}
	}

	@Inject(method = "shouldRenderClouds()Z", at = @At("HEAD"), cancellable = true)
	private void sector0$hideCloudsInStrategicView(CallbackInfoReturnable<Boolean> cir) {
		if (ArtilleryStrategicCamera.shared().isActive()) {
			cir.setReturnValue(false);
		}
	}
}

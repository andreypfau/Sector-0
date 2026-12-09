package com.sector0.client.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import com.sector0.client.render.ArticulatedPlayerRenderer;
import net.minecraft.client.model.EntityModel;
import net.minecraft.client.model.player.PlayerModel;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.LivingEntityRenderer;
import net.minecraft.client.renderer.entity.player.AvatarRenderer;
import net.minecraft.client.renderer.entity.state.AvatarRenderState;
import net.minecraft.client.renderer.entity.state.LivingEntityRenderState;
import net.minecraft.client.renderer.state.level.CameraRenderState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/**
 * Routes combat/on-foot player avatars to the 11-bone 2-segment {@link ArticulatedPlayerRenderer}
 * while cleanly deferring swim/elytra/climb/sleep/passenger/spectator states to vanilla {@link PlayerModel}.
 */
@Mixin(LivingEntityRenderer.class)
public abstract class LivingEntityRendererMixin<S extends LivingEntityRenderState, M extends EntityModel<? super S>> {
	@Shadow
	public abstract M getModel();

	@Inject(
		method = "submit(Lnet/minecraft/client/renderer/entity/state/LivingEntityRenderState;Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;Lnet/minecraft/client/renderer/state/level/CameraRenderState;)V",
		at = @At("HEAD"),
		cancellable = true
	)
	private void sector0$submitArticulatedAvatar(
		S state,
		PoseStack poseStack,
		SubmitNodeCollector collector,
		CameraRenderState cameraRenderState,
		CallbackInfo ci
	) {
		if ((Object) this instanceof AvatarRenderer<?>
			&& state instanceof AvatarRenderState avatarState
			&& ArticulatedPlayerRenderer.shouldInterceptAvatar(avatarState)) {
			M model = this.getModel();
			PlayerModel playerModel = model instanceof PlayerModel pm ? pm : null;
			ArticulatedPlayerRenderer.submitThirdPersonAvatar(
				avatarState, playerModel, poseStack, collector, cameraRenderState
			);
			ci.cancel();
		}
	}
}

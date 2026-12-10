package com.sector0.client.mixin;

import com.sector0.client.render.Sector0ShadowRenderer;
import net.minecraft.client.renderer.entity.EntityRenderer;
import net.minecraft.client.renderer.entity.player.AvatarRenderer;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

/**
 * Suppresses Minecraft's flat circular blob shadow beneath players within Sector-0's active
 * realistic silhouette shadow range, restoring it automatically when shadows are OFF, yielded to Iris/FLIR/NVG,
 * or beyond shadow coverage distance.
 */
@Mixin(EntityRenderer.class)
public abstract class EntityRendererMixin {
	@Inject(
		method = "getShadowStrength(Lnet/minecraft/client/renderer/entity/state/EntityRenderState;)F",
		at = @At("HEAD"),
		cancellable = true
	)
	private void sector0$replacePlayerCircularBlobShadow(EntityRenderState state, CallbackInfoReturnable<Float> cir) {
		if (((Object) this) instanceof AvatarRenderer<?>
			&& state != null
			&& Sector0ShadowRenderer.shouldSuppressVanillaPlayerBlobShadow(state.distanceToCameraSq)) {
			cir.setReturnValue(0.0f);
		}
	}
}

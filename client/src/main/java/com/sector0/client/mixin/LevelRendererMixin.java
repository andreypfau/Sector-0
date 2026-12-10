package com.sector0.client.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import com.mojang.renderpearl.api.commands.RenderPass;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.map.ArtilleryStrategicCamera;
import com.sector0.client.render.Sector0ShaderBridge;
import com.sector0.client.uav.UavCameraState;
import net.minecraft.client.CloudStatus;
import net.minecraft.client.renderer.CloudRenderer;
import net.minecraft.client.renderer.LevelRenderer;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.chunk.ChunkSectionsToRender;
import net.minecraft.client.renderer.feature.FeatureRenderDispatcher;
import net.minecraft.client.renderer.state.OptionsRenderState;
import net.minecraft.client.renderer.state.level.LevelRenderState;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.Redirect;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(LevelRenderer.class)
public abstract class LevelRendererMixin {
	@Shadow
	@Final
	private CloudRenderer cloudRenderer;

	@Shadow
	@Final
	private OptionsRenderState optionsRenderState;

	@Shadow
	private boolean shouldRenderClouds() {
		throw new AssertionError();
	}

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

	/**
	 * In Classic Transparency ({@code improvedTransparency=false}, default Fancy preset), vanilla draws clouds
	 * AFTER {@code executeTranslucent}, causing clouds to overdraw on top of depthWrite=false smoke plumes and VFX.
	 * Draw clouds at the start of the classic translucent pass (after opaque terrain/vehicles already wrote depth).
	 */
	@Inject(
		method = "executeClassicTransparency(Lnet/minecraft/client/renderer/chunk/ChunkSectionsToRender;Lnet/minecraft/client/renderer/feature/FeatureRenderDispatcher$PreparedFrame;Lcom/mojang/renderpearl/api/commands/RenderPass;)V",
		at = @At("HEAD")
	)
	private void sector0$renderCloudsBeforeTranslucentVfx(
		ChunkSectionsToRender chunks,
		FeatureRenderDispatcher.PreparedFrame frame,
		RenderPass renderPass,
		CallbackInfo ci
	) {
		if (this.shouldRenderClouds()) {
			Sector0ShaderBridge.renderingClassicClouds = true;
			try {
				this.cloudRenderer.render(this.optionsRenderState.cloudStatus, renderPass);
			} finally {
				Sector0ShaderBridge.renderingClassicClouds = false;
			}
		}
	}

	@Redirect(
		method = "executeClassicTransparency(Lnet/minecraft/client/renderer/chunk/ChunkSectionsToRender;Lnet/minecraft/client/renderer/feature/FeatureRenderDispatcher$PreparedFrame;Lcom/mojang/renderpearl/api/commands/RenderPass;)V",
		at = @At(
			value = "INVOKE",
			target = "Lnet/minecraft/client/renderer/CloudRenderer;render(Lnet/minecraft/client/CloudStatus;Lcom/mojang/renderpearl/api/commands/RenderPass;)V"
		)
	)
	private void sector0$skipLateClassicCloudRender(
		CloudRenderer renderer,
		CloudStatus status,
		RenderPass renderPass
	) {
		// Rendered at HEAD of executeClassicTransparency so smoke plumes & translucent VFX cleanly occlude clouds.
	}
}

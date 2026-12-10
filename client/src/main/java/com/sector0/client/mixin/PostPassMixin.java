package com.sector0.client.mixin;

import com.mojang.blaze3d.resource.ResourceHandle;
import com.mojang.renderpearl.api.buffers.GpuBuffer;
import com.mojang.renderpearl.api.buffers.GpuBufferSlice;
import com.sector0.client.render.MedicalShaderBridge;
import com.sector0.client.render.Sector0AtmosphereBridge;
import com.sector0.client.render.Sector0ShaderBridge;
import com.sector0.client.render.Sector0ShadowBridge;
import com.sector0.client.render.Sector0ShadowRenderer;
import com.sector0.client.uav.UavSignalShaderBridge;
import com.sector0.client.weapon.WeaponShaderBridge;
import java.util.Map;
import net.minecraft.client.renderer.PostPass;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/**
 * Feeds Sector-0's per-frame dynamic light & camera uniform ring buffer into any post-processing pass
 * declaring the {@code Sector0ShaderData} UBO block, without modifying any vanilla passes.
 */
@Mixin(PostPass.class)
public abstract class PostPassMixin {
	@Shadow
	@Final
	private Map<String, GpuBuffer> customUniforms;

	@Inject(method = "lambda$addToFrame$1", at = @At("HEAD"))
	private void sector0$bindDynamicShaderUniforms(
		ResourceHandle<?> outputTarget,
		GpuBufferSlice orthoProjection,
		Map<?, ?> resolvedTargets,
		CallbackInfo ci
	) {
		Sector0ShaderBridge.bindPerFrameUniforms(this.customUniforms);
		Sector0AtmosphereBridge.bindPerFrameUniforms(this.customUniforms);
		if (this.customUniforms != null && this.customUniforms.containsKey(Sector0ShadowBridge.UNIFORM_BLOCK_NAME)) {
			Sector0ShadowRenderer.renderAtlasIfNeeded();
			Sector0ShadowBridge.bindPerFrameUniforms(this.customUniforms);
		}
		UavSignalShaderBridge.bindPerFrameUniforms(this.customUniforms);
		MedicalShaderBridge.bindPerFrameUniforms(this.customUniforms);
		WeaponShaderBridge.bindPerFrameUniforms(this.customUniforms);
	}

	@Inject(method = "close()V", at = @At("HEAD"))
	private void sector0$detachSharedUniformRing(CallbackInfo ci) {
		Sector0ShaderBridge.detachBeforePassClose(this.customUniforms);
		Sector0AtmosphereBridge.detachBeforePassClose(this.customUniforms);
		Sector0ShadowBridge.detachBeforePassClose(this.customUniforms);
		UavSignalShaderBridge.detachBeforePassClose(this.customUniforms);
		MedicalShaderBridge.detachBeforePassClose(this.customUniforms);
		WeaponShaderBridge.detachBeforePassClose(this.customUniforms);
	}
}

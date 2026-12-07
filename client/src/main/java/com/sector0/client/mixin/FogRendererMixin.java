package com.sector0.client.mixin;

import com.mojang.renderpearl.api.buffers.GpuBuffer;
import com.mojang.renderpearl.api.buffers.GpuBufferSlice;
import com.sector0.client.map.ArtilleryStrategicCamera;
import net.minecraft.client.renderer.fog.FogRenderer;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(FogRenderer.class)
public abstract class FogRendererMixin {
	@Shadow
	@Final
	public static int FOG_UBO_SIZE;

	@Shadow
	@Final
	private GpuBuffer emptyBuffer;

	@Inject(
		method = "getBuffer(Lnet/minecraft/client/renderer/fog/FogRenderer$FogMode;)Lcom/mojang/renderpearl/api/buffers/GpuBufferSlice;",
		at = @At("HEAD"),
		cancellable = true
	)
	private void sector0$disableFogInStrategicView(
		FogRenderer.FogMode fogMode,
		CallbackInfoReturnable<GpuBufferSlice> cir
	) {
		if (ArtilleryStrategicCamera.shared().isActive()) {
			cir.setReturnValue(this.emptyBuffer.slice(0L, FOG_UBO_SIZE));
		}
	}
}

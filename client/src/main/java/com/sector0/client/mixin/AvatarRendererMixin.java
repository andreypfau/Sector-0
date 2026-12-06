package com.sector0.client.mixin;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.input.VehicleCollisionHelper;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.state.ClientWorldState;
import net.minecraft.client.Camera;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.entity.player.AvatarRenderer;
import net.minecraft.world.entity.Avatar;
import net.minecraft.world.phys.Vec3;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(AvatarRenderer.class)
public abstract class AvatarRendererMixin {
	@Inject(
		method = "shouldShowName(Lnet/minecraft/world/entity/Avatar;D)Z",
		at = @At("RETURN"),
		cancellable = true
	)
	private void sector0$hideNameTagBehindVehicleArmor(
		Avatar avatar,
		double distanceToCameraSq,
		CallbackInfoReturnable<Boolean> cir
	) {
		if (!cir.getReturnValueZ()) {
			return;
		}
		ClientWorldState worldState = Sector0ClientMod.worldState();
		if (worldState.vehicles().isEmpty()) {
			return;
		}
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || mc.gameRenderer == null) {
			return;
		}
		Camera cam = mc.gameRenderer.mainCamera();
		if (cam == null || !cam.isInitialized()) {
			return;
		}
		Vec3 camPos = cam.position();
		if (VehicleCollisionHelper.isSegmentOccludedByVehicle(
			camPos.x, camPos.y, camPos.z,
			avatar.getX(), avatar.getY() + avatar.getBbHeight() + 0.15, avatar.getZ(),
			worldState, Sector0ClientMod.assetRegistry(), Sector0WorldRenderer.frameTimeNs()
		)) {
			cir.setReturnValue(false);
		}
	}
}

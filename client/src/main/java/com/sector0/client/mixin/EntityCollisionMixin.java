package com.sector0.client.mixin;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.input.VehicleCollisionHelper;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.state.ClientWorldState;
import net.minecraft.client.Minecraft;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(Entity.class)
public abstract class EntityCollisionMixin {
	@Inject(
		method = "collide(Lnet/minecraft/world/phys/Vec3;)Lnet/minecraft/world/phys/Vec3;",
		at = @At("RETURN"),
		cancellable = true
	)
	private void sector0$collideLocalPlayerWithVehicles(Vec3 movement, CallbackInfoReturnable<Vec3> cir) {
		if (!((Object) this instanceof LocalPlayer player)) {
			return;
		}
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || player != mc.player) {
			return;
		}
		ClientWorldState worldState = Sector0ClientMod.worldState();
		if (worldState.localSeat().isPresent() || worldState.vehicles().isEmpty()) {
			return;
		}
		Vec3 baseMove = cir.getReturnValue();
		AABB box = player.getBoundingBox();
		double[] resolved = VehicleCollisionHelper.resolvePlayerMovement(
			box.minX, box.minY, box.minZ,
			box.maxX, box.maxY, box.maxZ,
			baseMove.x, baseMove.y, baseMove.z,
			player.maxUpStep(),
			player.onGround(),
			worldState,
			Sector0ClientMod.assetRegistry(),
			Sector0WorldRenderer.frameTimeNs()
		);
		if (resolved[0] != baseMove.x || resolved[1] != baseMove.y || resolved[2] != baseMove.z) {
			cir.setReturnValue(new Vec3(resolved[0], resolved[1], resolved[2]));
		}
	}
}

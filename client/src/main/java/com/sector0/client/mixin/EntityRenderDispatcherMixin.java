package com.sector0.client.mixin;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.map.ArtilleryStrategicCamera;
import com.sector0.client.state.ClientWorldState;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.culling.Frustum;
import net.minecraft.client.renderer.entity.EntityRenderDispatcher;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.player.Player;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(EntityRenderDispatcher.class)
public abstract class EntityRenderDispatcherMixin {
	@Inject(
		method = "shouldRender(Lnet/minecraft/world/entity/Entity;Lnet/minecraft/client/renderer/culling/Frustum;DDDF)Z",
		at = @At("HEAD"),
		cancellable = true
	)
	private <E extends Entity> void sector0$hideSeatedPlayers(
		E entity,
		Frustum frustum,
		double camX,
		double camY,
		double camZ,
		float partialTick,
		CallbackInfoReturnable<Boolean> cir
	) {
		if (!(entity instanceof Player player)) {
			return;
		}
		ClientWorldState worldState = Sector0ClientMod.worldState();
		Minecraft mc = Minecraft.getInstance();
		if ((mc != null && player == mc.player && worldState.localSeat().isPresent())
			|| worldState.isPlayerSeated(player.getId())
			|| worldState.isEntityDead(player.getId())
			|| Sector0ClientMod.humanoidRagdollSolver().isPlayerInRagdoll(player.getId())) {
			cir.setReturnValue(false);
			return;
		}
		if (ArtilleryStrategicCamera.shared().isActive()) {
			int localId = (mc != null && mc.player != null) ? mc.player.getId() : Integer.MIN_VALUE;
			boolean vanillaAlly = mc != null && mc.player != null && player.isAlliedTo(mc.player);
			if (!vanillaAlly && !ArtilleryStrategicCamera.isPlayerVisibleInStrategicView(player.getId(), localId, worldState)) {
				cir.setReturnValue(false);
			}
		}
	}
}

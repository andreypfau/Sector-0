package com.sector0.client.mixin;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.protocol.Sector0Messages.PlayerMovementEvent;
import com.sector0.client.weapon.WeaponClientState;
import net.minecraft.client.Minecraft;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.phys.Vec3;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/**
 * Applies Tarkov-style diegetic jump-series fatigue (vertical impulse degradation {@code 1.00x -> 0.86x -> 0.72x},
 * horizontal sprint-jump damping, and exhaustion jump lock) strictly to the local player in Survival/Adventure.
 * Completely bypassed in Creative and Spectator modes.
 */
@Mixin(LivingEntity.class)
public abstract class LivingEntityJumpMixin {
	@Inject(method = "jumpFromGround()V", at = @At("HEAD"), cancellable = true)
	private void sector0$gateExhaustedJump(CallbackInfo ci) {
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || mc.player == null || (Object) this != mc.player) {
			return;
		}
		LocalPlayer player = mc.player;
		if (player.isCreative() || player.isSpectator()) {
			return;
		}
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		if (!ws.canLocalPlayerJump()) {
			ci.cancel();
		}
	}

	@Inject(method = "jumpFromGround()V", at = @At("TAIL"))
	private void sector0$applyJumpSeriesFatigueImpulse(CallbackInfo ci) {
		Minecraft mc = Minecraft.getInstance();
		if (mc == null || mc.player == null || (Object) this != mc.player) {
			return;
		}
		LocalPlayer player = mc.player;
		if (player.isCreative() || player.isSpectator()) {
			return;
		}
		// Guard against MC 26.4 early return when getJumpPower() <= 1e-5 (no actual jump impulse applied).
		if (player.getDeltaMovement().y <= 0.05) {
			return;
		}
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		WeaponClientState.JumpFeedback jump = ws.consumeLocalJump(false);
		if (!jump.allowed()) {
			return;
		}
		if (jump.heightMult() < 0.999f || jump.horizMult() < 0.999f) {
			Vec3 dm = player.getDeltaMovement();
			player.setDeltaMovement(
				dm.x * jump.horizMult(),
				dm.y * jump.heightMult(),
				dm.z * jump.horizMult()
			);
		}
		int flags = 0;
		if (ws.isSprintActive()) {
			flags |= Sector0Messages.MOVEMENT_FLAG_SPRINTING;
		}
		if (ws.isTacSprinting()) {
			flags |= Sector0Messages.MOVEMENT_FLAG_TAC_SPRINTING;
		}
		if (ws.isHoldBreathActive()) {
			flags |= Sector0Messages.MOVEMENT_FLAG_HOLD_BREATH;
		}
		if (ws.isAdsActive()) {
			flags |= Sector0Messages.MOVEMENT_FLAG_ADS_HELD;
		}
		if (ws.isLocalMounted()) {
			flags |= Sector0Messages.MOVEMENT_FLAG_MOUNTED;
		}
		Sector0Network.send(new PlayerMovementEvent(
			flags, Sector0Messages.MOVEMENT_EVENT_JUMP, (byte) 0, (byte) 0
		));
	}
}

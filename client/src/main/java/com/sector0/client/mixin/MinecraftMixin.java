package com.sector0.client.mixin;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.input.Sector0Keybinds;
import net.minecraft.client.CameraType;
import net.minecraft.client.Minecraft;
import net.minecraft.client.Options;
import net.minecraft.client.multiplayer.MultiPlayerGameMode;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(Minecraft.class)
public abstract class MinecraftMixin {
	@Shadow
	public MultiPlayerGameMode gameMode;

	@Shadow
	@Final
	public Options options;

	@Inject(method = "startAttack()Z", at = @At("HEAD"), cancellable = true)
	private void sector0$blockStartAttackWhileSeated(CallbackInfoReturnable<Boolean> cir) {
		if (Sector0ClientMod.worldState().localSeat().isPresent()) {
			cir.setReturnValue(false);
		}
	}

	@Inject(method = "continueAttack(Z)V", at = @At("HEAD"), cancellable = true)
	private void sector0$blockContinueAttackWhileSeated(boolean leftClick, CallbackInfo ci) {
		if (Sector0ClientMod.worldState().localSeat().isPresent()) {
			if (this.gameMode != null) {
				this.gameMode.stopDestroyBlock();
			}
			ci.cancel();
		}
	}

	@Inject(method = "startUseItem()V", at = @At("HEAD"), cancellable = true)
	private void sector0$blockStartUseItemWhileSeated(CallbackInfo ci) {
		if (Sector0Keybinds.shouldBlockVanillaUseItem()) {
			ci.cancel();
		}
	}

	@Inject(method = "pickBlockOrEntity()V", at = @At("HEAD"), cancellable = true)
	private void sector0$blockPickBlockWhileSeated(CallbackInfo ci) {
		if (Sector0ClientMod.worldState().localSeat().isPresent()) {
			ci.cancel();
		}
	}

	@Inject(method = "handleKeybinds()V", at = @At("HEAD"))
	private void sector0$blockF5TogglePerspectiveWhileSeated(CallbackInfo ci) {
		if (Sector0ClientMod.worldState().localSeat().isPresent()) {
			while (this.options.keyTogglePerspective.consumeClick()) {
			}
			if (this.options.getCameraType() != CameraType.FIRST_PERSON) {
				this.options.setCameraType(CameraType.FIRST_PERSON);
			}
		}
	}
}

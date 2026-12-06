package com.sector0.client.mixin;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.input.OpticsState;
import com.sector0.client.input.Sector0Keybinds;
import com.sector0.client.model.VehicleSpec.OpticDef;
import net.minecraft.client.MouseHandler;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(MouseHandler.class)
public abstract class MouseHandlerMixin {
	@Shadow
	private double accumulatedDX;

	@Shadow
	private double accumulatedDY;

	@Inject(
		method = "onScroll(JDD)V",
		at = @At(
			value = "INVOKE",
			target = "Lnet/minecraft/client/player/LocalPlayer;getInventory()Lnet/minecraft/world/entity/player/Inventory;"
		),
		cancellable = true
	)
	private void sector0$interceptSeatedScrollZoom(
		long window,
		double horizontal,
		double vertical,
		CallbackInfo ci
	) {
		if (Sector0ClientMod.worldState().localSeat().isEmpty()) {
			return;
		}
		double delta = vertical != 0.0 ? vertical : -horizontal;
		OpticsState optics = Sector0ClientMod.opticsState();
		if (optics.firstPersonOptics()) {
			Sector0Keybinds.accumulateScroll(delta);
		} else if (Double.isFinite(delta) && delta != 0.0) {
			optics.adjustThirdPersonZoom(delta > 0.0 ? 1 : -1);
		}
		ci.cancel();
	}

	@Inject(method = "turnPlayer(D)V", at = @At("HEAD"))
	private void sector0$scaleOpticsAimSensitivity(double movementTime, CallbackInfo ci) {
		if (Sector0ClientMod.worldState().localSeat().isEmpty()) {
			return;
		}
		OpticsState optics = Sector0ClientMod.opticsState();
		if (!optics.firstPersonOptics()) {
			return;
		}
		OpticDef optic = Sector0ClientMod.inputController().currentOptic().orElse(null);
		float zoom = optics.fovDivisor(optic);
		if (zoom > 1.0f) {
			double invZoom = 1.0 / zoom;
			this.accumulatedDX *= invZoom;
			this.accumulatedDY *= invZoom;
		}
	}
}

package com.sector0.client.mixin;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.uav.UavCameraState;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.Hud;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(Hud.class)
public abstract class HudMixin {
	@Inject(
		method = "extractCrosshair(Lnet/minecraft/client/gui/GuiGraphicsExtractor;)V",
		at = @At("HEAD"),
		cancellable = true
	)
	private void sector0$hideVanillaCrosshairWhileSeated(GuiGraphicsExtractor graphics, CallbackInfo ci) {
		if (Sector0ClientMod.worldState().localSeat().isPresent()
			|| UavCameraState.shared().shouldSuppressVanillaControls()
			|| Sector0ClientMod.isUavMissionScreenOpen()) {
			ci.cancel();
		}
	}

	@Inject(
		method = "extractHotbarAndDecorations(Lnet/minecraft/client/gui/GuiGraphicsExtractor;)V",
		at = @At("HEAD"),
		cancellable = true
	)
	private void sector0$hideVanillaHotbarAndBarsWhileSeated(GuiGraphicsExtractor graphics, CallbackInfo ci) {
		if (Sector0ClientMod.worldState().localSeat().isPresent()
			|| UavCameraState.shared().shouldSuppressVanillaControls()
			|| Sector0ClientMod.isUavMissionScreenOpen()) {
			ci.cancel();
		}
	}
}

package com.sector0.client.mixin;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.medical.ui.BlisterPackScreen;
import com.sector0.client.medical.ui.MedicalInspectionScreen;
import com.sector0.client.medical.ui.SyringeDoseScreen;
import com.sector0.client.uav.UavCameraState;
import com.sector0.client.uav.UavWorkbenchScreen;
import com.sector0.client.weapon.WeaponAssetRegistry;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.Hud;
import net.minecraft.world.entity.player.Player;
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
			|| Sector0ClientMod.isUavMissionScreenOpen()
			|| com.sector0.client.hud.Sector0HudRenderer.isRecordingHudHidden()) {
			ci.cancel();
			return;
		}
		// Hardcore firearms HUD: hide vanilla crosshair in both hipfire and ADS while holding any rifle.
		Minecraft mc = Minecraft.getInstance();
		if (mc != null && mc.player != null
			&& WeaponAssetRegistry.resolveHeldWeaponId(mc.player.getMainHandItem()).isPresent()) {
			ci.cancel();
		}
	}

	@Inject(
		method = "extractHotbarAndDecorations(Lnet/minecraft/client/gui/GuiGraphicsExtractor;)V",
		at = @At("HEAD"),
		cancellable = true
	)
	private void sector0$hideVanillaHotbarAndBarsWhileSeated(GuiGraphicsExtractor graphics, CallbackInfo ci) {
		Minecraft mc = Minecraft.getInstance();
		var curScreen = mc != null ? mc.gui.screen() : null;
		boolean hideForOverlayScreen = curScreen instanceof MedicalInspectionScreen
			|| curScreen instanceof BlisterPackScreen
			|| curScreen instanceof SyringeDoseScreen
			|| curScreen instanceof UavWorkbenchScreen;
		if (Sector0ClientMod.worldState().localSeat().isPresent()
			|| UavCameraState.shared().shouldSuppressVanillaControls()
			|| Sector0ClientMod.isUavMissionScreenOpen()
			|| com.sector0.client.hud.Sector0HudRenderer.isRecordingHudHidden()
			|| hideForOverlayScreen) {
			ci.cancel();
		}
	}

	// Always hide vanilla hearts, armor, and hunger bars (replaced by Sector-0 anatomical HUD)
	// while keeping on-foot hotbar, XP bar, underwater air bubbles, and crosshair intact.
	@Inject(
		method = "extractHearts(Lnet/minecraft/client/gui/GuiGraphicsExtractor;Lnet/minecraft/world/entity/player/Player;IIIIFIIIZ)V",
		at = @At("HEAD"),
		cancellable = true
	)
	private void sector0$alwaysHideVanillaHearts(
		GuiGraphicsExtractor graphics, Player player, int x, int y, int lineHeight, int regenIndex,
		float maxHealth, int currentHealth, int displayHealth, int absorption, boolean blinking,
		CallbackInfo ci
	) {
		ci.cancel();
	}

	@Inject(
		method = "extractArmor(Lnet/minecraft/client/gui/GuiGraphicsExtractor;Lnet/minecraft/world/entity/player/Player;IIII)V",
		at = @At("HEAD"),
		cancellable = true
	)
	private static void sector0$alwaysHideVanillaArmor(
		GuiGraphicsExtractor graphics, Player player, int y, int heartRows, int rowHeight, int x,
		CallbackInfo ci
	) {
		ci.cancel();
	}

	@Inject(
		method = "extractFood(Lnet/minecraft/client/gui/GuiGraphicsExtractor;Lnet/minecraft/world/entity/player/Player;II)V",
		at = @At("HEAD"),
		cancellable = true
	)
	private void sector0$alwaysHideVanillaFood(
		GuiGraphicsExtractor graphics, Player player, int y, int rightX,
		CallbackInfo ci
	) {
		ci.cancel();
	}
}

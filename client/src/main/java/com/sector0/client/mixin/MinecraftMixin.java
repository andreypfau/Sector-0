package com.sector0.client.mixin;

import com.mojang.blaze3d.platform.InputConstants;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.input.Sector0Keybinds;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Messages.UavCameraSwitch;
import com.sector0.client.radio.EquipmentWorldRenderer;
import com.sector0.client.uav.UavCameraState;
import com.sector0.client.weapon.WeaponClientState;
import net.minecraft.client.CameraType;
import net.minecraft.client.KeyMapping;
import net.minecraft.client.Minecraft;
import net.minecraft.client.Options;
import net.minecraft.client.gui.Gui;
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

	@Shadow
	@Final
	public Gui gui;

	@Shadow
	public abstract boolean isWindowActive();

	@Inject(method = "startAttack()Z", at = @At("HEAD"), cancellable = true)
	private void sector0$blockStartAttackWhileSeated(CallbackInfoReturnable<Boolean> cir) {
		if (Sector0Keybinds.shouldBlockVanillaAttack()) {
			cir.setReturnValue(false);
		}
	}

	@Inject(method = "continueAttack(Z)V", at = @At("HEAD"), cancellable = true)
	private void sector0$blockContinueAttackWhileSeated(boolean leftClick, CallbackInfo ci) {
		if (Sector0Keybinds.shouldBlockVanillaAttack()) {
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
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		if (Sector0ClientMod.worldState().localSeat().isPresent()
			|| UavCameraState.shared().shouldSuppressVanillaControls()
			|| (ws.isHoldingFirearm() && (ws.isDrawOrPutAwayLocked() || ws.isReloading() || ws.isCustomizeMode()))) {
			ci.cancel();
		}
	}

	@Inject(method = "handleKeybinds()V", at = @At("HEAD"))
	private void sector0$blockF5TogglePerspectiveWhileSeated(CallbackInfo ci) {
		boolean seated = Sector0ClientMod.worldState().localSeat().isPresent();
		boolean uavSuppressed = UavCameraState.shared().shouldSuppressVanillaControls();
		if (seated || uavSuppressed) {
			while (this.options.keyTogglePerspective.consumeClick()) {
			}
			if (this.options.getCameraType() != CameraType.FIRST_PERSON) {
				this.options.setCameraType(CameraType.FIRST_PERSON);
			}
		}
		if (Sector0ClientMod.weaponClientState().isHoldingFirearm()) {
			while (this.options.keySwapOffhand.consumeClick()) {
			}
			this.options.keySwapOffhand.setDown(false);
		}
		// Intercept 1-9 hotbar keys for timed put_away -> switch -> draw/draw_first when holding a firearm!
		Minecraft mc = (Minecraft) (Object) this;
		boolean noScreen = this.gui == null || this.gui.screen() == null;
		if (!seated && !uavSuppressed && mc.player != null && noScreen) {
			if (Sector0Keybinds.isGrenadeCooked()) {
				for (KeyMapping hotbarKey : this.options.keyHotbarSlots) {
					while (hotbarKey.consumeClick()) {
					}
				}
				while (this.options.keyDrop.consumeClick()) {
				}
				while (this.options.keySwapOffhand.consumeClick()) {
				}
			}
			WeaponClientState ws = Sector0ClientMod.weaponClientState();
			boolean blocked = Sector0Keybinds.isGrenadePinActive() || ws.isCustomizeMode();
			if (ws.isHoldingFirearm() && !blocked) {
				int curSlot = mc.player.getInventory().getSelectedSlot();
				for (int slotIdx = 0; slotIdx < this.options.keyHotbarSlots.length && slotIdx < 9; slotIdx++) {
					KeyMapping hotbarKey = this.options.keyHotbarSlots[slotIdx];
					if (hotbarKey.consumeClick()) {
						while (hotbarKey.consumeClick()) {
						}
						if (!ws.requestHotbarSwitch(curSlot, slotIdx, true, false)) {
							mc.player.getInventory().setSelectedSlot(slotIdx);
						}
					}
				}
			}
		}
		if (uavSuppressed) {
			for (KeyMapping hotbarKey : this.options.keyHotbarSlots) {
				while (hotbarKey.consumeClick()) {
				}
			}
			while (this.options.keySwapOffhand.consumeClick()) {
			}
			while (this.options.keyDrop.consumeClick()) {
			}
			while (this.options.keyInventory.consumeClick()) {
			}
			while (this.options.keyPlayerList.consumeClick()) {
			}
			this.options.keyPlayerList.setDown(false);
		}
	}

	@Inject(method = "pauseGame(Z)V", at = @At("HEAD"), cancellable = true)
	private void sector0$exitUavCameraOnEscape(boolean pauseOnly, CallbackInfo ci) {
		UavCameraState uavCam = UavCameraState.shared();
		boolean screenOpen = this.gui != null && this.gui.screen() != null;
		boolean escapeDown = InputConstants.isKeyDown(InputConstants.KEY_ESCAPE);
		if (Sector0Keybinds.shouldExitUavCameraOnPauseGame(
			pauseOnly, screenOpen, this.isWindowActive(), escapeDown, uavCam
		)) {
			int activeId = uavCam.activeUavId();
			boolean wasImpactHold = uavCam.isImpactStaticHoldActive();
			uavCam.detach();
			if (!wasImpactHold && activeId > 0) {
				Sector0Network.send(new UavCameraSwitch(UavCameraState.SWITCH_EXIT_FEED, activeId));
			}
			EquipmentWorldRenderer.setControllerStickInput(0.0f, 0.0f, 0.0f, 0.0f);
			Sector0Keybinds.onExternalUavCameraExit((Minecraft) (Object) this);
			ci.cancel();
		}
	}
}

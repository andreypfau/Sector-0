package com.sector0.client.mixin;

import com.mojang.blaze3d.platform.InputConstants;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.audio.Sector0AudioEngine;
import com.sector0.client.gear.InventoryTacticalGearOverlay;
import com.sector0.client.input.Sector0Keybinds;
import com.sector0.client.net.Sector0Network;
import com.sector0.client.protocol.Sector0Messages;
import com.sector0.client.protocol.Sector0Messages.PlayerMovementEvent;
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
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.EntityHitResult;
import net.minecraft.world.phys.HitResult;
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

	@Shadow
	protected abstract boolean startAttack();

	@Shadow
	protected abstract void continueAttack(boolean leftClick);

	private boolean sector0$prevQaUnarmedFire;
	private boolean sector0$qaUnarmedMiningHoldActive;

	@Inject(method = "startAttack()Z", at = @At("HEAD"), cancellable = true)
	private void sector0$blockStartAttackWhileSeated(CallbackInfoReturnable<Boolean> cir) {
		if (Sector0Keybinds.shouldBlockVanillaAttack()) {
			cir.setReturnValue(false);
		}
	}

	@Inject(method = "startAttack()Z", at = @At("TAIL"))
	private void sector0$triggerUnifiedUnarmedAttackAnim(CallbackInfoReturnable<Boolean> cir) {
		Minecraft mc = (Minecraft) (Object) this;
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		if (mc.player == null
			|| mc.player.isSpectator()
			|| mc.player.isHandsBusy()
			|| ws.isHoldingFirearm()
			|| ws.physics().isRolling()
			|| Sector0ClientMod.parkourController().isActive()
			|| Sector0Keybinds.shouldBlockVanillaAttack()) {
			return;
		}
		var gearSync = Sector0ClientMod.worldState().playerGear(mc.player.getId()).orElse(null);
		if (gearSync != null && (gearSync.activeActionKind() != Sector0Messages.GEAR_ACTION_NONE
			|| (gearSync.gearFlags() & Sector0Messages.GEAR_FLAG_BACKPACK_OPEN) != 0)) {
			return;
		}
		HitResult hr = mc.hitResult;
		if (hr instanceof EntityHitResult ehr && ehr.getEntity() instanceof LivingEntity) {
			ws.triggerUnarmedPunch(true);
			Sector0Network.send(new PlayerMovementEvent(0, Sector0Messages.MOVEMENT_EVENT_PUNCH_HIT, (byte) 0, (byte) 0));
			Sector0ClientMod.audioEngine().playWeaponFoley(
				mc, Sector0AudioEngine.PLAYER_MELEE_PUNCH_HIT, 0.88f, 0.94f + (System.nanoTime() & 0x7) * 0.015f
			);
		} else if (hr instanceof BlockHitResult && hr.getType() == HitResult.Type.BLOCK) {
			ws.triggerUnarmedMineStrike();
			Sector0Network.send(new PlayerMovementEvent(0, Sector0Messages.MOVEMENT_EVENT_MINE_BLOCK, (byte) 0, (byte) 0));
		} else {
			boolean leftPunch = ws.triggerUnarmedPunch(false);
			Sector0Network.send(new PlayerMovementEvent(
				0, Sector0Messages.MOVEMENT_EVENT_PUNCH_AIR, (byte) (leftPunch ? -127 : 127), (byte) 0
			));
			Sector0ClientMod.audioEngine().playWeaponFoley(
				mc, Sector0AudioEngine.PLAYER_MELEE_PUNCH_AIR, 0.62f, 0.96f + (System.nanoTime() & 0x7) * 0.014f
			);
		}
	}

	@Inject(method = "continueAttack(Z)V", at = @At("HEAD"), cancellable = true)
	private void sector0$blockContinueAttackWhileSeated(boolean leftClick, CallbackInfo ci) {
		if (Sector0Keybinds.shouldBlockVanillaAttack()) {
			if (this.gameMode != null) {
				this.gameMode.stopDestroyBlock();
			}
			ci.cancel();
			return;
		}
		if (!leftClick && this.sector0$qaUnarmedMiningHoldActive) {
			// Prevent vanilla handleKeybinds' ungrabbed-mouse continueAttack(false) from wiping QA unarmed block mining!
			ci.cancel();
		}
	}

	@Inject(method = "continueAttack(Z)V", at = @At("RETURN"))
	private void sector0$sustainUnifiedBlockMiningAnim(boolean leftClick, CallbackInfo ci) {
		Minecraft mc = (Minecraft) (Object) this;
		if (!leftClick || this.gameMode == null || !this.gameMode.isDestroying()
			|| mc.player == null || mc.player.isSpectator() || mc.player.isHandsBusy() || mc.player.isUsingItem()) {
			return;
		}
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		if (ws.isHoldingFirearm()
			|| ws.physics().isRolling()
			|| Sector0ClientMod.parkourController().isActive()
			|| Sector0Keybinds.shouldBlockVanillaAttack()) {
			return;
		}
		var gearSync = Sector0ClientMod.worldState().playerGear(mc.player.getId()).orElse(null);
		if (gearSync != null && (gearSync.activeActionKind() != Sector0Messages.GEAR_ACTION_NONE
			|| (gearSync.gearFlags() & Sector0Messages.GEAR_FLAG_BACKPACK_OPEN) != 0)) {
			return;
		}
		if (ws.sustainUnarmedBlockMining(System.currentTimeMillis())) {
			Sector0Network.send(new PlayerMovementEvent(0, Sector0Messages.MOVEMENT_EVENT_MINE_BLOCK, (byte) 0, (byte) 0));
		}
	}

	@Inject(method = "startUseItem()V", at = @At("HEAD"), cancellable = true)
	private void sector0$blockStartUseItemWhileSeated(CallbackInfo ci) {
		if (Sector0Keybinds.shouldBlockVanillaUseItem()) {
			ci.cancel();
			return;
		}
		Minecraft mc = (Minecraft) (Object) this;
		if (mc.player != null
			&& (InventoryTacticalGearOverlay.isBlockedVanillaArmor(mc.player.getMainHandItem())
				|| InventoryTacticalGearOverlay.isBlockedVanillaArmor(mc.player.getOffhandItem()))) {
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
			this.sector0$qaUnarmedMiningHoldActive = !ws.isHoldingFirearm()
				&& com.sector0.client.qa.QaBridgeServer.isActive()
				&& com.sector0.client.qa.QaBridgeServer.controlState().isFirePrimaryHeld(System.currentTimeMillis());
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

	@Inject(method = "handleKeybinds()V", at = @At("TAIL"))
	private void sector0$driveQaUnarmedAttackAndMining(CallbackInfo ci) {
		Minecraft mc = (Minecraft) (Object) this;
		boolean seated = Sector0ClientMod.worldState().localSeat().isPresent();
		boolean uavSuppressed = UavCameraState.shared().shouldSuppressVanillaControls();
		boolean noScreen = this.gui == null || this.gui.screen() == null;
		WeaponClientState ws = Sector0ClientMod.weaponClientState();
		boolean qaFireUnarmed = !seated && !uavSuppressed && noScreen && mc.player != null
			&& !ws.isHoldingFirearm()
			&& com.sector0.client.qa.QaBridgeServer.isActive()
			&& com.sector0.client.qa.QaBridgeServer.controlState().isFirePrimaryHeld(System.currentTimeMillis());
		this.sector0$qaUnarmedMiningHoldActive = qaFireUnarmed;
		if (qaFireUnarmed) {
			if (!this.sector0$prevQaUnarmedFire) {
				this.startAttack();
			}
			this.continueAttack(true);
		} else if (this.sector0$prevQaUnarmedFire) {
			this.continueAttack(false);
		}
		this.sector0$prevQaUnarmedFire = qaFireUnarmed;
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

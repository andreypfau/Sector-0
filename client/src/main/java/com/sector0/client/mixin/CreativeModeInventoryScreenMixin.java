package com.sector0.client.mixin;

import com.sector0.client.gear.InventoryTacticalGearOverlay;
import net.minecraft.client.gui.components.inventory.SlotWidget;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.inventory.AbstractContainerScreen;
import net.minecraft.client.gui.screens.inventory.CreativeModeInventoryScreen;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.world.inventory.ContainerInput;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

/**
 * Forwards Survival-tab slot clicks and custom Backpack/Header clicks inside
 * {@link CreativeModeInventoryScreen} into {@link InventoryTacticalGearOverlay}.
 */
@Mixin(CreativeModeInventoryScreen.class)
public abstract class CreativeModeInventoryScreenMixin extends AbstractContainerScreen<CreativeModeInventoryScreen.ItemPickerMenu> {
	protected CreativeModeInventoryScreenMixin() {
		super(null, null, null);
	}

	@Shadow
	public abstract boolean isInventoryOpen();

	@Inject(method = "mouseClicked(Lnet/minecraft/client/input/MouseButtonEvent;Z)Z", at = @At("HEAD"), cancellable = true)
	private void sector0$handleCreativeTacticalCustomClick(MouseButtonEvent event, boolean doubleClick, CallbackInfoReturnable<Boolean> cir) {
		if (!this.isInventoryOpen()) {
			return;
		}
		Screen self = (Screen) (Object) this;
		if (InventoryTacticalGearOverlay.handleCustomMouseClick(self, this.menu, this.leftPos, this.topPos, this.imageWidth, event)) {
			cir.setReturnValue(true);
		}
	}

	@Inject(
		method = "slotClicked(Lnet/minecraft/client/gui/components/inventory/SlotWidget;IILnet/minecraft/world/inventory/ContainerInput;)V",
		at = @At("HEAD"),
		cancellable = true
	)
	private void sector0$handleCreativeTacticalSlotClick(
		SlotWidget slotWidget,
		int slotId,
		int button,
		ContainerInput input,
		CallbackInfo ci
	) {
		if (!this.isInventoryOpen()) {
			return;
		}
		Screen self = (Screen) (Object) this;
		if (InventoryTacticalGearOverlay.handleSlotClicked(self, this.menu, slotWidget, slotId, button, input)) {
			ci.cancel();
		}
	}
}

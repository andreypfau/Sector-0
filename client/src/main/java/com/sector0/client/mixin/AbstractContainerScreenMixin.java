package com.sector0.client.mixin;

import com.sector0.client.gear.InventoryTacticalGearOverlay;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.inventory.SlotWidget;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.inventory.AbstractContainerScreen;
import net.minecraft.client.gui.screens.inventory.CreativeModeInventoryScreen;
import net.minecraft.client.input.MouseButtonEvent;
import net.minecraft.world.inventory.AbstractContainerMenu;
import net.minecraft.world.inventory.ContainerInput;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

/**
 * Hooks Minecraft's {@link AbstractContainerScreen} to draw and route Sector-0's native
 * tactical gear slots (Helmet, Vest, Front/Back Plates, Backpack + Weight/NVG bar) right inside
 * the Survival {@code InventoryScreen} and Creative survival-inventory tab.
 */
@Mixin(AbstractContainerScreen.class)
public abstract class AbstractContainerScreenMixin<T extends AbstractContainerMenu> {
	@Shadow
	@Final
	protected int imageWidth;

	@Shadow
	@Final
	protected T menu;

	@Shadow
	protected int leftPos;

	@Shadow
	protected int topPos;

	@Inject(method = "extractSlots(Lnet/minecraft/client/gui/GuiGraphicsExtractor;)V", at = @At("TAIL"))
	private void sector0$renderTacticalGearOverlay(GuiGraphicsExtractor gfx, CallbackInfo ci) {
		Screen self = (Screen) (Object) this;
		InventoryTacticalGearOverlay.renderOverlay(self, this.menu, this.leftPos, this.topPos, this.imageWidth, gfx);
	}

	@Inject(method = "mouseClicked(Lnet/minecraft/client/input/MouseButtonEvent;Z)Z", at = @At("HEAD"), cancellable = true)
	private void sector0$handleTacticalGearCustomClick(MouseButtonEvent event, boolean doubleClick, CallbackInfoReturnable<Boolean> cir) {
		Screen self = (Screen) (Object) this;
		if (self instanceof CreativeModeInventoryScreen) {
			return; // CreativeModeInventoryScreenMixin already invokes handleCustomMouseClick once on Survival tab
		}
		if (InventoryTacticalGearOverlay.handleCustomMouseClick(self, this.menu, this.leftPos, this.topPos, this.imageWidth, event)) {
			cir.setReturnValue(true);
		}
	}

	@Inject(
		method = "slotClicked(Lnet/minecraft/client/gui/components/inventory/SlotWidget;IILnet/minecraft/world/inventory/ContainerInput;)V",
		at = @At("HEAD"),
		cancellable = true
	)
	private void sector0$handleTacticalGearSlotClick(
		SlotWidget slotWidget,
		int slotId,
		int button,
		ContainerInput input,
		CallbackInfo ci
	) {
		Screen self = (Screen) (Object) this;
		if (InventoryTacticalGearOverlay.handleSlotClicked(self, this.menu, slotWidget, slotId, button, input)) {
			ci.cancel();
		}
	}
}

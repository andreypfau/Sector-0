package com.sector0.client.mixin;

import com.sector0.client.hud.Sector0ShadersScreen;
import com.sector0.client.render.Sector0ShaderConfig;
import net.minecraft.client.Minecraft;
import net.minecraft.client.Options;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.options.OptionsSubScreen;
import net.minecraft.client.gui.screens.options.VideoSettingsScreen;
import net.minecraft.network.chat.Component;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/**
 * Adds a dedicated "Sector-0 Shaders..." menu entry at the top of Options -> Video Settings.
 */
@Mixin(VideoSettingsScreen.class)
public abstract class VideoSettingsScreenMixin extends OptionsSubScreen {
	protected VideoSettingsScreenMixin(Screen parent, Options options, Component title) {
		super(parent, options, title);
	}

	@Inject(method = "addOptions()V", at = @At("HEAD"))
	private void sector0$addShadersMenuButton(CallbackInfo ci) {
		if (this.list == null) {
			return;
		}
		this.list.addHeader(Component.literal("Sector-0 Shaders"));
		this.list.addBig(
			Button.builder(
				Component.literal("Sector-0 Shaders: " + Sector0ShaderConfig.summaryLabel() + "..."),
				btn -> {
					Minecraft mc = this.minecraft;
					if (mc != null) {
						mc.gui.setScreen(new Sector0ShadersScreen(this));
					}
				}
			).build()
		);
	}
}

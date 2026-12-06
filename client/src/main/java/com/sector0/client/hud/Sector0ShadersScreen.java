package com.sector0.client.hud;

import com.sector0.client.render.Sector0ShaderConfig;
import com.sector0.client.render.Sector0ShaderConfig.ShaderTier;
import net.minecraft.client.gui.GuiGraphicsExtractor;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.network.chat.CommonComponents;
import net.minecraft.network.chat.Component;

/**
 * In-game Sector-0 Shaders configuration screen accessible from Options -> Video Settings
 * or directly via keybind F8. Switches presets live in 1 frame without resource reload.
 */
public final class Sector0ShadersScreen extends Screen {
	private final Screen parent;
	private Button tierButton;
	private Button dynamicLightsButton;
	private Button bloomButton;
	private Button atmosphereButton;

	public Sector0ShadersScreen(Screen parent) {
		super(Component.literal("Sector-0 Shaders"));
		this.parent = parent;
	}

	@Override
	protected void init() {
		int cx = this.width / 2;
		int btnW = 240;
		int btnH = 20;
		int topY = Math.max(46, this.height / 2 - 74);

		this.tierButton = this.addRenderableWidget(
			Button.builder(tierLabel(), btn -> {
				Sector0ShaderConfig.cycleTier();
				refreshLabels();
			}).bounds(cx - btnW / 2, topY, btnW, btnH).build()
		);

		this.dynamicLightsButton = this.addRenderableWidget(
			Button.builder(dynamicLightsLabel(), btn -> {
				Sector0ShaderConfig.setDynamicLightsEnabled(!Sector0ShaderConfig.dynamicLightsEnabled());
				refreshLabels();
			}).bounds(cx - btnW / 2, topY + 28, btnW, btnH).build()
		);

		this.bloomButton = this.addRenderableWidget(
			Button.builder(bloomLabel(), btn -> {
				Sector0ShaderConfig.setBloomEnabled(!Sector0ShaderConfig.bloomEnabled());
				refreshLabels();
			}).bounds(cx - btnW / 2, topY + 54, btnW, btnH).build()
		);

		this.atmosphereButton = this.addRenderableWidget(
			Button.builder(atmosphereLabel(), btn -> {
				Sector0ShaderConfig.setAtmosphereEnabled(!Sector0ShaderConfig.atmosphereEnabled());
				refreshLabels();
			}).bounds(cx - btnW / 2, topY + 80, btnW, btnH).build()
		);

		this.addRenderableWidget(
			Button.builder(Component.literal("Reset Defaults"), btn -> {
				Sector0ShaderConfig.resetDefaults();
				refreshLabels();
			}).bounds(cx - btnW / 2, topY + 114, 116, btnH).build()
		);

		this.addRenderableWidget(
			Button.builder(CommonComponents.GUI_DONE, btn -> onClose())
				.bounds(cx + 4, topY + 114, 116, btnH).build()
		);

		refreshLabels();
	}

	private void refreshLabels() {
		boolean active = Sector0ShaderConfig.tier() != ShaderTier.OFF;
		if (tierButton != null) {
			tierButton.setMessage(tierLabel());
		}
		if (dynamicLightsButton != null) {
			dynamicLightsButton.setMessage(dynamicLightsLabel());
			dynamicLightsButton.active = active;
		}
		if (bloomButton != null) {
			bloomButton.setMessage(bloomLabel());
			bloomButton.active = active && Sector0ShaderConfig.tier().hasBloomPass();
		}
		if (atmosphereButton != null) {
			atmosphereButton.setMessage(atmosphereLabel());
			atmosphereButton.active = active;
		}
	}

	private static Component tierLabel() {
		ShaderTier t = Sector0ShaderConfig.tier();
		return Component.literal("Preset: " + t.label() + "  [" + t.budgetHint() + "]");
	}

	private static Component dynamicLightsLabel() {
		return Component.literal(
			"Dynamic Headlights & Explosions: " + (Sector0ShaderConfig.dynamicLightsEnabled() ? "ON" : "OFF")
		);
	}

	private static Component bloomLabel() {
		return Component.literal(
			"HDR Muzzle / Explosion Bloom: " + (Sector0ShaderConfig.bloomEnabled() ? "ON" : "OFF")
		);
	}

	private static Component atmosphereLabel() {
		return Component.literal(
			"Atmospheric Haze & Filmic Tonemap: " + (Sector0ShaderConfig.atmosphereEnabled() ? "ON" : "OFF")
		);
	}

	@Override
	public void extractRenderState(GuiGraphicsExtractor gfx) {
		super.extractRenderState(gfx);
		int cx = this.width / 2;
		gfx.centeredText(this.font, this.title, cx, 18, 0xFFF4FAFF);
		ShaderTier t = Sector0ShaderConfig.tier();
		String desc = switch (t) {
			case OFF -> "Shaders disabled (uses optimized vanilla rendering + fallback headlights).";
			case LOW -> "Fast 2-pass lighting & filmic tonemap for integrated GPUs / laptops.";
			case MEDIUM -> "Diffused volumetric headlights, Dual-Kawase HDR bloom & atmosphere.";
			case HIGH -> "Full 8-step volumetric headlights, HDR bloom, contact darkening & haze.";
		};
		gfx.centeredText(this.font, desc, cx, 32, 0xFFB8C6D6);
		gfx.centeredText(
			this.font,
			"Zero-conflict mode: yields automatically to FLIR / NVG optics and Iris packs.",
			cx,
			this.height - 22,
			0xFF8898AA
		);
	}

	@Override
	public void onClose() {
		if (this.minecraft != null) {
			this.minecraft.gui.setScreen(this.parent);
		}
	}
}

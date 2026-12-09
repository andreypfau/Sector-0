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
	private Button firstPersonBodyButton;

	public Sector0ShadersScreen(Screen parent) {
		super(Component.literal("Шейдеры Sector-0"));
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

		this.firstPersonBodyButton = this.addRenderableWidget(
			Button.builder(firstPersonBodyLabel(), btn -> {
				Sector0ShaderConfig.setShowFirstPersonBody(!Sector0ShaderConfig.showFirstPersonBody());
				refreshLabels();
			}).bounds(cx - btnW / 2, topY + 106, btnW, btnH).build()
		);

		this.addRenderableWidget(
			Button.builder(Component.literal("Сбросить"), btn -> {
				Sector0ShaderConfig.resetDefaults();
				refreshLabels();
			}).bounds(cx - btnW / 2, topY + 138, 116, btnH).build()
		);

		this.addRenderableWidget(
			Button.builder(CommonComponents.GUI_DONE, btn -> onClose())
				.bounds(cx + 4, topY + 138, 116, btnH).build()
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
		if (firstPersonBodyButton != null) {
			firstPersonBodyButton.setMessage(firstPersonBodyLabel());
		}
	}

	private static Component tierLabel() {
		ShaderTier t = Sector0ShaderConfig.tier();
		return Component.literal("Пресет: " + t.label() + "  [" + t.budgetHint() + "]");
	}

	private static Component dynamicLightsLabel() {
		return Component.literal(
			"Фары и вспышки взрывов: " + (Sector0ShaderConfig.dynamicLightsEnabled() ? "ВКЛ" : "ВЫКЛ")
		);
	}

	private static Component bloomLabel() {
		return Component.literal(
			"HDR-свечение выстрелов: " + (Sector0ShaderConfig.bloomEnabled() ? "ВКЛ" : "ВЫКЛ")
		);
	}

	private static Component atmosphereLabel() {
		return Component.literal(
			"Дымка и кино-цветокоррекция: " + (Sector0ShaderConfig.atmosphereEnabled() ? "ВКЛ" : "ВЫКЛ")
		);
	}

	private static Component firstPersonBodyLabel() {
		return Component.literal(
			"Видимое тело от 1-го лица: " + (Sector0ShaderConfig.showFirstPersonBody() ? "ВКЛ" : "ВЫКЛ")
		);
	}

	@Override
	public void extractRenderState(GuiGraphicsExtractor gfx) {
		super.extractRenderState(gfx);
		int cx = this.width / 2;
		gfx.centeredText(this.font, this.title, cx, 18, 0xFFF4FAFF);
		ShaderTier t = Sector0ShaderConfig.tier();
		String desc = switch (t) {
			case OFF -> "Шейдеры отключены (ванильный рендер и базовые фары).";
			case LOW -> "Быстрый 2-проходный свет и цветокоррекция для встроенных ГП.";
			case MEDIUM -> "Объёмные фары, HDR-свечение (Dual-Kawase) и атмосфера.";
			case HIGH -> "8-шаговые объёмные фары, HDR-свечение, затенение контактов и дымка.";
		};
		gfx.centeredText(this.font, desc, cx, 32, 0xFFB8C6D6);
		gfx.centeredText(
			this.font,
			"Без конфликтов: автоматически уступает ТПВ/ПНВ-оптике и шейдерам Iris.",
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

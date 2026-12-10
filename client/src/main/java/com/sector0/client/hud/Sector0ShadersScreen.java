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
	private Button sunRaysWeatherButton;
	private Button waterReflectionsButton;
	private Button entityShadowsButton;
	private Button firstPersonBodyButton;

	public Sector0ShadersScreen(Screen parent) {
		super(Component.literal("Шейдеры Sector-0"));
		this.parent = parent;
	}

	@Override
	protected void init() {
		int cx = this.width / 2;
		int btnW = 248;
		int btnH = 20;
		int topY = Math.max(42, this.height / 2 - 104);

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
			}).bounds(cx - btnW / 2, topY + 26, btnW, btnH).build()
		);

		this.bloomButton = this.addRenderableWidget(
			Button.builder(bloomLabel(), btn -> {
				Sector0ShaderConfig.setBloomEnabled(!Sector0ShaderConfig.bloomEnabled());
				refreshLabels();
			}).bounds(cx - btnW / 2, topY + 50, btnW, btnH).build()
		);

		this.atmosphereButton = this.addRenderableWidget(
			Button.builder(atmosphereLabel(), btn -> {
				Sector0ShaderConfig.setAtmosphereEnabled(!Sector0ShaderConfig.atmosphereEnabled());
				refreshLabels();
			}).bounds(cx - btnW / 2, topY + 74, btnW, btnH).build()
		);

		this.sunRaysWeatherButton = this.addRenderableWidget(
			Button.builder(sunRaysWeatherLabel(), btn -> {
				Sector0ShaderConfig.setSunRaysAndWeatherEnabled(!Sector0ShaderConfig.sunRaysAndWeatherEnabled());
				refreshLabels();
			}).bounds(cx - btnW / 2, topY + 98, btnW, btnH).build()
		);

		this.waterReflectionsButton = this.addRenderableWidget(
			Button.builder(waterReflectionsLabel(), btn -> {
				Sector0ShaderConfig.setWaterReflectionsEnabled(!Sector0ShaderConfig.waterReflectionsEnabled());
				refreshLabels();
			}).bounds(cx - btnW / 2, topY + 122, btnW, btnH).build()
		);

		this.entityShadowsButton = this.addRenderableWidget(
			Button.builder(entityShadowsLabel(), btn -> {
				Sector0ShaderConfig.setEntityShadowsEnabled(!Sector0ShaderConfig.entityShadowsEnabled());
				refreshLabels();
			}).bounds(cx - btnW / 2, topY + 146, btnW, btnH).build()
		);

		this.firstPersonBodyButton = this.addRenderableWidget(
			Button.builder(firstPersonBodyLabel(), btn -> {
				Sector0ShaderConfig.setShowFirstPersonBody(!Sector0ShaderConfig.showFirstPersonBody());
				refreshLabels();
			}).bounds(cx - btnW / 2, topY + 170, btnW, btnH).build()
		);

		this.addRenderableWidget(
			Button.builder(Component.literal("Сбросить"), btn -> {
				Sector0ShaderConfig.resetDefaults();
				refreshLabels();
			}).bounds(cx - btnW / 2, topY + 196, 120, btnH).build()
		);

		this.addRenderableWidget(
			Button.builder(CommonComponents.GUI_DONE, btn -> onClose())
				.bounds(cx + 4, topY + 196, 120, btnH).build()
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
		if (sunRaysWeatherButton != null) {
			sunRaysWeatherButton.setMessage(sunRaysWeatherLabel());
			sunRaysWeatherButton.active = active;
		}
		if (waterReflectionsButton != null) {
			waterReflectionsButton.setMessage(waterReflectionsLabel());
			waterReflectionsButton.active = active;
		}
		if (entityShadowsButton != null) {
			entityShadowsButton.setMessage(entityShadowsLabel());
			entityShadowsButton.active = active;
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
			"Туман и живой цветокор: " + (Sector0ShaderConfig.atmosphereEnabled() ? "ВКЛ" : "ВЫКЛ")
		);
	}

	private static Component sunRaysWeatherLabel() {
		return Component.literal(
			"Лучи солнца и погода: " + (Sector0ShaderConfig.sunRaysAndWeatherEnabled() ? "ВКЛ" : "ВЫКЛ")
		);
	}

	private static Component waterReflectionsLabel() {
		return Component.literal(
			"Вода и отражения: " + (Sector0ShaderConfig.waterReflectionsEnabled() ? "ВКЛ" : "ВЫКЛ")
		);
	}

	private static Component entityShadowsLabel() {
		return Component.literal(
			"Тени персонажей и техники: " + (Sector0ShaderConfig.entityShadowsEnabled() ? "ВКЛ" : "ВЫКЛ")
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
			case LOW -> "Живой свет, погода, базовый туман и лёгкая вода для встроенных ГП.";
			case MEDIUM -> "Лучи солнца, объёмный свет взрывов/фар, отражения воды, bloom и пыль.";
			case HIGH -> "Ультра: 12-шаговые лучи, контактные тени, ударные волны, вода и атмосфера.";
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

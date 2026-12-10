package com.sector0.client.render;

import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Locale;
import java.util.Properties;
import net.fabricmc.loader.api.FabricLoader;

/**
 * Persistent client-side settings for Sector-0's built-in zero-conflict optimized shader pipeline
 * (selectable from Options -> Video Settings -> Sector-0 Shaders, or keybind F8).
 */
public final class Sector0ShaderConfig {
	public enum ShaderTier {
		OFF("Выкл (Ванилла)", "0.0 мс", null, 0, false, false),
		LOW("Низкий", "< 1.0 мс", "cinema_low", 0, false, false),
		MEDIUM("Средний", "< 2.2 мс", "cinema_medium", 5, true, false),
		HIGH("Высокий (Ультра)", "< 3.8 мс", "cinema_high", 8, true, true);

		private final String label;
		private final String budgetHint;
		private final String postEffectPath;
		private final int volumetricSteps;
		private final boolean bloomPass;
		private final boolean contactAo;

		ShaderTier(
			String label,
			String budgetHint,
			String postEffectPath,
			int volumetricSteps,
			boolean bloomPass,
			boolean contactAo
		) {
			this.label = label;
			this.budgetHint = budgetHint;
			this.postEffectPath = postEffectPath;
			this.volumetricSteps = volumetricSteps;
			this.bloomPass = bloomPass;
			this.contactAo = contactAo;
		}

		public String label() {
			return label;
		}

		public String budgetHint() {
			return budgetHint;
		}

		public String postEffectPath() {
			return postEffectPath;
		}

		public int volumetricSteps() {
			return volumetricSteps;
		}

		public boolean hasBloomPass() {
			return bloomPass;
		}

		public boolean hasContactAo() {
			return contactAo;
		}

		public ShaderTier next() {
			ShaderTier[] vals = values();
			return vals[(ordinal() + 1) % vals.length];
		}

		public static ShaderTier parseOrDefault(String raw, ShaderTier fallback) {
			if (raw == null || raw.isBlank()) {
				return fallback;
			}
			try {
				return valueOf(raw.trim().toUpperCase(Locale.ROOT));
			} catch (IllegalArgumentException ignored) {
				return fallback;
			}
		}
	}

	private static final String CONFIG_FILE = "sector0-shaders.properties";

	private static volatile ShaderTier tier = ShaderTier.MEDIUM;
	private static volatile boolean dynamicLightsEnabled = true;
	private static volatile boolean bloomEnabled = true;
	private static volatile boolean atmosphereEnabled = true;
	private static volatile boolean sunRaysAndWeatherEnabled = true;
	private static volatile boolean waterReflectionsEnabled = true;
	private static volatile boolean entityShadowsEnabled = true;
	private static volatile boolean scopePeripheralDofEnabled = true;
	private static volatile boolean showFirstPersonBody = true;
	private static volatile boolean loaded;

	private Sector0ShaderConfig() {
	}

	public static synchronized void ensureLoaded() {
		if (loaded) {
			return;
		}
		loaded = true;
		Path path = configPath();
		if (path == null || !Files.isRegularFile(path)) {
			return;
		}
		Properties props = new Properties();
		try (InputStream in = Files.newInputStream(path)) {
			props.load(in);
			tier = ShaderTier.parseOrDefault(props.getProperty("tier"), ShaderTier.MEDIUM);
			dynamicLightsEnabled = Boolean.parseBoolean(props.getProperty("dynamicLights", "true"));
			bloomEnabled = Boolean.parseBoolean(props.getProperty("bloom", "true"));
			atmosphereEnabled = Boolean.parseBoolean(props.getProperty("atmosphere", "true"));
			sunRaysAndWeatherEnabled = Boolean.parseBoolean(props.getProperty("sunRaysAndWeather", "true"));
			waterReflectionsEnabled = Boolean.parseBoolean(props.getProperty("waterReflections", "true"));
			entityShadowsEnabled = Boolean.parseBoolean(props.getProperty("entityShadows", "true"));
			scopePeripheralDofEnabled = Boolean.parseBoolean(props.getProperty("scopePeripheralDof", "true"));
			showFirstPersonBody = Boolean.parseBoolean(props.getProperty("showFirstPersonBody", "true"));
		} catch (IOException ignored) {
			// Fall back safely to balanced MEDIUM defaults.
		}
	}

	public static synchronized void save() {
		Path path = configPath();
		if (path == null) {
			return;
		}
		Properties props = new Properties();
		props.setProperty("tier", tier.name());
		props.setProperty("dynamicLights", Boolean.toString(dynamicLightsEnabled));
		props.setProperty("bloom", Boolean.toString(bloomEnabled));
		props.setProperty("atmosphere", Boolean.toString(atmosphereEnabled));
		props.setProperty("sunRaysAndWeather", Boolean.toString(sunRaysAndWeatherEnabled));
		props.setProperty("waterReflections", Boolean.toString(waterReflectionsEnabled));
		props.setProperty("entityShadows", Boolean.toString(entityShadowsEnabled));
		props.setProperty("scopePeripheralDof", Boolean.toString(scopePeripheralDofEnabled));
		props.setProperty("showFirstPersonBody", Boolean.toString(showFirstPersonBody));
		try {
			Files.createDirectories(path.getParent());
			try (OutputStream out = Files.newOutputStream(path)) {
				props.store(out, "Sector-0 Optimized Shader Settings");
			}
		} catch (IOException ignored) {
		}
	}

	private static Path configPath() {
		try {
			return FabricLoader.getInstance().getConfigDir().resolve(CONFIG_FILE);
		} catch (Throwable ignored) {
			return null;
		}
	}

	public static ShaderTier tier() {
		ensureLoaded();
		return tier;
	}

	public static void setTier(ShaderTier next) {
		ensureLoaded();
		tier = next != null ? next : ShaderTier.OFF;
		save();
	}

	public static void cycleTier() {
		setTier(tier().next());
	}

	public static boolean dynamicLightsEnabled() {
		ensureLoaded();
		return dynamicLightsEnabled;
	}

	public static void setDynamicLightsEnabled(boolean enabled) {
		ensureLoaded();
		dynamicLightsEnabled = enabled;
		save();
	}

	public static boolean bloomEnabled() {
		ensureLoaded();
		return bloomEnabled;
	}

	public static void setBloomEnabled(boolean enabled) {
		ensureLoaded();
		bloomEnabled = enabled;
		save();
	}

	public static boolean atmosphereEnabled() {
		ensureLoaded();
		return atmosphereEnabled;
	}

	public static void setAtmosphereEnabled(boolean enabled) {
		ensureLoaded();
		atmosphereEnabled = enabled;
		save();
	}

	public static boolean sunRaysAndWeatherEnabled() {
		ensureLoaded();
		return sunRaysAndWeatherEnabled;
	}

	public static void setSunRaysAndWeatherEnabled(boolean enabled) {
		ensureLoaded();
		sunRaysAndWeatherEnabled = enabled;
		save();
	}

	public static boolean waterReflectionsEnabled() {
		ensureLoaded();
		return waterReflectionsEnabled;
	}

	public static void setWaterReflectionsEnabled(boolean enabled) {
		ensureLoaded();
		waterReflectionsEnabled = enabled;
		save();
	}

	public static boolean entityShadowsEnabled() {
		ensureLoaded();
		return entityShadowsEnabled;
	}

	public static void setEntityShadowsEnabled(boolean enabled) {
		ensureLoaded();
		entityShadowsEnabled = enabled;
		save();
	}

	public static boolean scopePeripheralDofEnabled() {
		ensureLoaded();
		return scopePeripheralDofEnabled;
	}

	public static void setScopePeripheralDofEnabled(boolean enabled) {
		ensureLoaded();
		scopePeripheralDofEnabled = enabled;
		save();
	}

	public static boolean showFirstPersonBody() {
		ensureLoaded();
		return showFirstPersonBody;
	}

	public static void setShowFirstPersonBody(boolean enabled) {
		ensureLoaded();
		showFirstPersonBody = enabled;
		save();
	}

	public static String summaryLabel() {
		return tier().label();
	}

	public static void resetDefaults() {
		ensureLoaded();
		tier = ShaderTier.MEDIUM;
		dynamicLightsEnabled = true;
		bloomEnabled = true;
		atmosphereEnabled = true;
		sunRaysAndWeatherEnabled = true;
		waterReflectionsEnabled = true;
		entityShadowsEnabled = true;
		scopePeripheralDofEnabled = true;
		showFirstPersonBody = true;
		save();
	}
}

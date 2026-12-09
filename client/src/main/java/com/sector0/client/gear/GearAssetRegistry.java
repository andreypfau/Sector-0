package com.sector0.client.gear;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModelLoader;
import com.sector0.client.radio.EquipmentAssetRegistry;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;
import java.util.concurrent.ConcurrentHashMap;
import java.util.regex.Pattern;
import net.minecraft.resources.Identifier;

/**
 * Lazy thread-safe classpath cache for all 10 Block 5 volumetric 3D tactical gear models
 * ({@code helmet_*}, {@code vest_*}, {@code plate_*}, {@code backpack_*}, authored at {@code 32 u = 1 m}),
 * plus static gear specifications (armor class, mass, material, NVG mount, ear muffling, slot capacity).
 */
public final class GearAssetRegistry {
	public static final float GEAR_UNITS_PER_METER = 32.0f;

	public static final int KIND_HELMET = 0;
	public static final int KIND_VEST = 1;
	public static final int KIND_PLATE = 2;
	public static final int KIND_BACKPACK = 3;

	public static final int MAT_ARAMID = 0;
	public static final int MAT_UHMWPE = 1;
	public static final int MAT_CERAMIC = 2;
	public static final int MAT_STEEL = 3;

	public static final float NVG_AUDIO_MUFFLE_GAIN_HF = 0.72f;

	public record GearAssets(
		String id,
		GeoModel geo,
		Identifier textureId,
		float unitsPerMeter
	) {
		public GearAssets {
			id = Objects.requireNonNull(id, "id");
			geo = Objects.requireNonNull(geo, "geo");
			textureId = Objects.requireNonNull(textureId, "textureId");
			if (!Float.isFinite(unitsPerMeter) || unitsPerMeter <= 0.0f) {
				throw new IllegalArgumentException("unitsPerMeter must be positive");
			}
		}
	}

	public record GearSpec(
		String id,
		String ruName,
		int kind,
		float massKg,
		int armorClass,
		int material,
		boolean coversEars,
		boolean nvgMount,
		float earMuffleGainHf,
		int backpackSlots,
		float maxDurability
	) {
	}

	private static final Map<String, GearSpec> SPECS = Map.of(
		EquipmentAssetRegistry.ID_HELMET_6B47, new GearSpec(
			EquipmentAssetRegistry.ID_HELMET_6B47, "6Б47 «Ратник»", KIND_HELMET,
			1.25f, 3, MAT_ARAMID, true, true, 0.62f, 0, 45.0f
		),
		EquipmentAssetRegistry.ID_HELMET_OPSCORE_FAST, new GearSpec(
			EquipmentAssetRegistry.ID_HELMET_OPSCORE_FAST, "Ops-Core FAST MT", KIND_HELMET,
			1.05f, 3, MAT_UHMWPE, false, true, 0.92f, 0, 40.0f
		),
		EquipmentAssetRegistry.ID_VEST_6B45, new GearSpec(
			EquipmentAssetRegistry.ID_VEST_6B45, "Бронежилет 6Б45", KIND_VEST,
			3.60f, 2, MAT_ARAMID, false, false, 1.00f, 0, 55.0f
		),
		EquipmentAssetRegistry.ID_VEST_JPC_AVS, new GearSpec(
			EquipmentAssetRegistry.ID_VEST_JPC_AVS, "Плитник JPC / AVS", KIND_VEST,
			1.45f, 2, MAT_ARAMID, false, false, 1.00f, 0, 40.0f
		),
		EquipmentAssetRegistry.ID_PLATE_UHMWPE_3, new GearSpec(
			EquipmentAssetRegistry.ID_PLATE_UHMWPE_3, "Плита СВМПЭ (3 кл.)", KIND_PLATE,
			1.35f, 3, MAT_UHMWPE, false, false, 1.00f, 0, 50.0f
		),
		EquipmentAssetRegistry.ID_PLATE_CERAMIC_4, new GearSpec(
			EquipmentAssetRegistry.ID_PLATE_CERAMIC_4, "Плита Керамика (4 кл.)", KIND_PLATE,
			2.65f, 4, MAT_CERAMIC, false, false, 1.00f, 0, 60.0f
		),
		EquipmentAssetRegistry.ID_PLATE_STEEL_5, new GearSpec(
			EquipmentAssetRegistry.ID_PLATE_STEEL_5, "Плита Сталь БР5 (5 кл.)", KIND_PLATE,
			3.85f, 5, MAT_STEEL, false, false, 1.00f, 0, 80.0f
		),
		EquipmentAssetRegistry.ID_BACKPACK_ASSAULT_SMALL, new GearSpec(
			EquipmentAssetRegistry.ID_BACKPACK_ASSAULT_SMALL, "Штурмовой (12 яч.)", KIND_BACKPACK,
			0.95f, 0, MAT_ARAMID, false, false, 1.00f, 12, 100.0f
		),
		EquipmentAssetRegistry.ID_BACKPACK_TACTICAL_MED, new GearSpec(
			EquipmentAssetRegistry.ID_BACKPACK_TACTICAL_MED, "Тактический (21 яч.)", KIND_BACKPACK,
			1.65f, 0, MAT_ARAMID, false, false, 1.00f, 21, 100.0f
		),
		EquipmentAssetRegistry.ID_BACKPACK_RAID_LARGE, new GearSpec(
			EquipmentAssetRegistry.ID_BACKPACK_RAID_LARGE, "Рейдовый 6Ш118 (30 яч.)", KIND_BACKPACK,
			2.60f, 0, MAT_ARAMID, false, false, 1.00f, 30, 100.0f
		)
	);

	private static final Pattern SAFE_ID = Pattern.compile("[a-z0-9_.-]+");
	private final ConcurrentHashMap<String, GearAssets> cache = new ConcurrentHashMap<>();

	public static Optional<GearSpec> lookupSpec(String id) {
		if (id == null || id.isEmpty()) {
			return Optional.empty();
		}
		return Optional.ofNullable(SPECS.get(id));
	}

	public static boolean isHelmet(String id) {
		GearSpec s = id != null ? SPECS.get(id) : null;
		return s != null && s.kind() == KIND_HELMET;
	}

	public static boolean isVest(String id) {
		GearSpec s = id != null ? SPECS.get(id) : null;
		return s != null && s.kind() == KIND_VEST;
	}

	public static boolean isPlate(String id) {
		GearSpec s = id != null ? SPECS.get(id) : null;
		return s != null && s.kind() == KIND_PLATE;
	}

	public static boolean isBackpack(String id) {
		GearSpec s = id != null ? SPECS.get(id) : null;
		return s != null && s.kind() == KIND_BACKPACK;
	}

	public static boolean isForbiddenNestedContainer(String itemId) {
		if (itemId == null || itemId.isEmpty()) {
			return false;
		}
		if (isBackpack(itemId)) {
			return true;
		}
		String low = itemId.toLowerCase(java.util.Locale.ROOT);
		return low.contains("backpack") || low.contains("shulker") || low.contains("bundle");
	}

	public static float computeGearAudioMuffleGainHf(String helmetId, boolean nvgActive) {
		float helmetGain = 1.0f;
		if (helmetId != null && !helmetId.isEmpty()) {
			GearSpec s = SPECS.get(helmetId);
			if (s != null && s.kind() == KIND_HELMET) {
				helmetGain = s.earMuffleGainHf();
			}
		}
		float nvgGain = nvgActive ? NVG_AUDIO_MUFFLE_GAIN_HF : 1.0f;
		return Math.clamp(Math.min(helmetGain, nvgGain), 0.25f, 1.0f);
	}

	public GearAssets get(String gearId) {
		Objects.requireNonNull(gearId, "gearId");
		String trimmed = gearId.trim();
		if (!SAFE_ID.matcher(trimmed).matches() || trimmed.contains("..")) {
			throw new IllegalArgumentException("invalid gearId: " + gearId);
		}
		return cache.computeIfAbsent(trimmed, GearAssetRegistry::loadFromClasspath);
	}

	public Optional<GearAssets> tryGet(String gearId) {
		if (gearId == null || gearId.isBlank() || !SPECS.containsKey(gearId)) {
			return Optional.empty();
		}
		try {
			return Optional.of(get(gearId));
		} catch (RuntimeException ex) {
			return Optional.empty();
		}
	}

	public static Identifier itemIconTexture(String itemId) {
		return Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "textures/item/" + itemId + ".png");
	}

	private static GearAssets loadFromClasspath(String id) {
		String geoPath = "/assets/sector0/gear_models/" + id + "/" + id + ".geo.json";
		try (InputStream in = GearAssetRegistry.class.getResourceAsStream(geoPath)) {
			if (in == null) {
				throw new IllegalStateException("Missing gear geo resource: " + geoPath);
			}
			String json = new String(in.readAllBytes(), StandardCharsets.UTF_8);
			GeoModel geo = GeoModelLoader.parse(json);
			Identifier tex = Identifier.fromNamespaceAndPath(
				Sector0ClientMod.MOD_ID, "gear_models/" + id + "/" + id + ".png"
			);
			return new GearAssets(id, geo, tex, GEAR_UNITS_PER_METER);
		} catch (IOException ex) {
			throw new IllegalStateException("Failed loading gear model " + geoPath, ex);
		}
	}
}

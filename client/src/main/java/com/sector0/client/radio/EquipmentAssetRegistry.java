package com.sector0.client.radio;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModelLoader;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.Objects;
import java.util.Optional;
import java.util.concurrent.ConcurrentHashMap;
import java.util.regex.Pattern;
import net.minecraft.core.component.DataComponents;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import net.minecraft.world.item.component.CustomData;

/**
 * Lazy thread-safe classpath cache for 3D equipment {@code .geo.json} models and textures
 * ({@code tactical_radio}, {@code ew_jammer_dome}), plus NBT custom-data tag resolution.
 */
public final class EquipmentAssetRegistry {
	public static final String ITEM_TAG_KEY = "sector0_item_id";
	public static final String ID_TACTICAL_RADIO = "tactical_radio";
	public static final String ID_EW_JAMMER_DOME = "ew_jammer_dome";
	public static final float EQUIPMENT_UNITS_PER_METER = 16.0f;

	private static final Pattern SAFE_ID = Pattern.compile("[a-z0-9_.-]+");

	public record EquipmentAssets(
		String id,
		GeoModel geo,
		Identifier textureId,
		float unitsPerMeter
	) {
		public EquipmentAssets {
			id = Objects.requireNonNull(id, "id");
			geo = Objects.requireNonNull(geo, "geo");
			textureId = Objects.requireNonNull(textureId, "textureId");
			if (!Float.isFinite(unitsPerMeter) || unitsPerMeter <= 0.0f) {
				throw new IllegalArgumentException("unitsPerMeter must be positive");
			}
		}
	}

	private final ConcurrentHashMap<String, EquipmentAssets> cache = new ConcurrentHashMap<>();

	public EquipmentAssets get(String equipmentId) {
		Objects.requireNonNull(equipmentId, "equipmentId");
		String trimmed = equipmentId.trim();
		if (!SAFE_ID.matcher(trimmed).matches() || trimmed.contains("..")) {
			throw new IllegalArgumentException("invalid equipmentId: " + equipmentId);
		}
		return cache.computeIfAbsent(trimmed, EquipmentAssetRegistry::loadFromClasspath);
	}

	public Optional<EquipmentAssets> tryGet(String equipmentId) {
		if (equipmentId == null || equipmentId.isBlank()) {
			return Optional.empty();
		}
		try {
			return Optional.of(get(equipmentId));
		} catch (RuntimeException ex) {
			return Optional.empty();
		}
	}

	/**
	 * Builds a modded-appearance client {@link ItemStack} matching the server's vanilla-protocol
	 * proxy item + {@code CUSTOM_DATA}, {@code ITEM_MODEL}, {@code ITEM_NAME}, and {@code MAX_STACK_SIZE}.
	 */
	public static ItemStack createEquipmentItemStack(String equipmentId) {
		boolean isJammer = ID_EW_JAMMER_DOME.equals(equipmentId);
		String canonicalId = isJammer ? ID_EW_JAMMER_DOME : ID_TACTICAL_RADIO;
		ItemStack stack = new ItemStack(isJammer ? Items.HEAVY_WEIGHTED_PRESSURE_PLATE : Items.IRON_INGOT, 1);
		CompoundTag tag = new CompoundTag();
		tag.putString(ITEM_TAG_KEY, canonicalId);
		stack.set(DataComponents.CUSTOM_DATA, CustomData.of(tag));
		stack.set(DataComponents.MAX_STACK_SIZE, 1);
		stack.set(
			DataComponents.ITEM_MODEL,
			Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, canonicalId)
		);
		stack.set(
			DataComponents.ITEM_NAME,
			Component.translatable("item." + Sector0ClientMod.MOD_ID + "." + canonicalId)
		);
		return stack;
	}

	/**
	 * Reads {@code minecraft:custom_data.sector0_item_id} from a held item stack.
	 */
	public static Optional<String> resolveHeldItemId(ItemStack stack) {
		if (stack == null || stack.isEmpty()) {
			return Optional.empty();
		}
		CustomData customData = stack.get(DataComponents.CUSTOM_DATA);
		if (customData == null || customData.isEmpty()) {
			return Optional.empty();
		}
		String tagId = customData.copyTag().getStringOr(ITEM_TAG_KEY, "");
		if (tagId == null || tagId.isBlank()) {
			return Optional.empty();
		}
		return Optional.of(tagId);
	}

	/**
	 * Resolves the priority equipped Sector-0 item ID across main and off hand:
	 * two-handed {@code ew_jammer_dome} in either hand dominates, else main-hand/off-hand {@code tactical_radio}.
	 */
	public static Optional<String> resolveEquippedId(ItemStack mainHand, ItemStack offHand) {
		String mainId = resolveHeldItemId(mainHand).orElse(null);
		String offId = resolveHeldItemId(offHand).orElse(null);
		if (ID_EW_JAMMER_DOME.equals(mainId) || ID_EW_JAMMER_DOME.equals(offId)) {
			return Optional.of(ID_EW_JAMMER_DOME);
		}
		if (mainId != null) {
			return Optional.of(mainId);
		}
		return Optional.ofNullable(offId);
	}

	private static EquipmentAssets loadFromClasspath(String equipmentId) {
		String geoPath = "/assets/" + Sector0ClientMod.MOD_ID + "/equipment_models/" + equipmentId + "/" + equipmentId + ".geo.json";
		GeoModel geo = GeoModelLoader.parse(readUtf8(geoPath));
		Identifier textureId = Identifier.fromNamespaceAndPath(
			Sector0ClientMod.MOD_ID,
			"equipment_models/" + equipmentId + "/" + equipmentId + ".png"
		);
		return new EquipmentAssets(equipmentId, geo, textureId, EQUIPMENT_UNITS_PER_METER);
	}

	private static String readUtf8(String resourcePath) {
		try (InputStream in = EquipmentAssetRegistry.class.getResourceAsStream(resourcePath)) {
			if (in == null) {
				throw new IllegalArgumentException("missing equipment asset resource: " + resourcePath);
			}
			return new String(in.readAllBytes(), StandardCharsets.UTF_8);
		} catch (IOException ex) {
			throw new IllegalStateException("failed to read equipment asset resource: " + resourcePath, ex);
		}
	}
}

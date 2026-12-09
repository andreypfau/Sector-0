package com.sector0.client.radio;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModelLoader;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.Objects;
import java.util.Optional;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.regex.Pattern;
import net.minecraft.core.component.DataComponents;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.network.chat.Component;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import net.minecraft.world.item.component.CustomData;
import net.minecraft.world.item.equipment.Equippable;

/**
 * Lazy thread-safe classpath cache for 3D equipment {@code .geo.json} models and textures
 * ({@code tactical_radio}, {@code ew_jammer_dome}, {@code uav_tablet}, {@code fpv_controller},
 * {@code fpv_goggles}, {@code mavic_rc}), plus NBT custom-data tag resolution for all 21 Sector-0 items.
 */
public final class EquipmentAssetRegistry {
	public static final String ITEM_TAG_KEY = "sector0_item_id";
	public static final String ID_TACTICAL_RADIO = "tactical_radio";
	public static final String ID_EW_JAMMER_DOME = "ew_jammer_dome";
	public static final String ID_UAV_TABLET = "uav_tablet";
	public static final String ID_FPV_CONTROLLER = "fpv_controller";
	public static final String ID_FPV_GOGGLES = "fpv_goggles";
	public static final String ID_MAVIC_RC = "mavic_rc";
	public static final String ID_M67_GRENADE = "m67_frag_grenade";
	public static final String ID_F1_GRENADE = "f1_frag_grenade";
	public static final String ID_RQ20_PUMA = "rq20_puma";
	public static final String ID_FPV_QUAD_10 = "fpv_quad_10";
	public static final String ID_MAVIC_3T = "mavic_3t";
	public static final String ID_SHAHED_136 = "shahed_136";
	public static final String ID_LANCET_3 = "lancet_3";
	public static final String ID_SHAHED_LAUNCHER_RAIL = "shahed_launcher_rail";
	public static final String ID_LANCET_3_CATAPULT = "lancet_3_catapult";
	public static final String ID_PG7VL_WARHEAD = "pg7vl_warhead";
	public static final String ID_OG7V_WARHEAD = "og7v_warhead";
	public static final String ID_FIBER_SPOOL_MODULE = "fiber_spool_module";
	public static final String ID_VOG_17_DROP = "vog_17_drop";
	public static final String ID_HEDP_DROP_MUN = "hedp_drop_mun";
	public static final String ID_UAV_BATTERY = "uav_battery";
	public static final String ID_HELMET_6B47 = "helmet_6b47";
	public static final String ID_HELMET_OPSCORE_FAST = "helmet_opscore_fast";
	public static final String ID_VEST_6B45 = "vest_6b45";
	public static final String ID_VEST_JPC_AVS = "vest_jpc_avs";
	public static final String ID_PLATE_UHMWPE_3 = "plate_uhmwpe_3";
	public static final String ID_PLATE_CERAMIC_4 = "plate_ceramic_4";
	public static final String ID_PLATE_STEEL_5 = "plate_steel_5";
	public static final String ID_BACKPACK_ASSAULT_SMALL = "backpack_assault_small";
	public static final String ID_BACKPACK_TACTICAL_MED = "backpack_tactical_med";
	public static final String ID_BACKPACK_RAID_LARGE = "backpack_raid_large";
	public static final float EQUIPMENT_UNITS_PER_METER = 16.0f;

	public static final Set<String> GEAR_ITEM_IDS = Set.of(
		ID_HELMET_6B47,
		ID_HELMET_OPSCORE_FAST,
		ID_VEST_6B45,
		ID_VEST_JPC_AVS,
		ID_PLATE_UHMWPE_3,
		ID_PLATE_CERAMIC_4,
		ID_PLATE_STEEL_5,
		ID_BACKPACK_ASSAULT_SMALL,
		ID_BACKPACK_TACTICAL_MED,
		ID_BACKPACK_RAID_LARGE
	);

	private static final Set<String> EQUIPMENT_MODEL_IDS = Set.of(
		ID_TACTICAL_RADIO,
		ID_EW_JAMMER_DOME,
		ID_UAV_TABLET,
		ID_FPV_CONTROLLER,
		ID_FPV_GOGGLES,
		ID_MAVIC_RC
	);

	public static final Set<String> TWO_HANDED_ITEM_IDS = Set.of(
		ID_EW_JAMMER_DOME,
		ID_UAV_TABLET,
		ID_FPV_CONTROLLER,
		ID_MAVIC_RC,
		ID_RQ20_PUMA,
		ID_FPV_QUAD_10,
		ID_MAVIC_3T,
		ID_SHAHED_136,
		ID_LANCET_3,
		ID_SHAHED_LAUNCHER_RAIL,
		ID_LANCET_3_CATAPULT
	);

	public static final List<String> CREATIVE_EQUIPMENT_ITEM_IDS = List.of(
		ID_TACTICAL_RADIO,
		ID_EW_JAMMER_DOME,
		ID_UAV_TABLET,
		ID_FPV_CONTROLLER,
		ID_FPV_GOGGLES,
		ID_MAVIC_RC,
		ID_RQ20_PUMA,
		ID_FPV_QUAD_10,
		ID_MAVIC_3T,
		ID_SHAHED_136,
		ID_SHAHED_LAUNCHER_RAIL,
		ID_LANCET_3,
		ID_LANCET_3_CATAPULT,
		ID_UAV_BATTERY,
		ID_PG7VL_WARHEAD,
		ID_OG7V_WARHEAD,
		ID_FIBER_SPOOL_MODULE,
		ID_VOG_17_DROP,
		ID_HEDP_DROP_MUN,
		ID_M67_GRENADE,
		ID_F1_GRENADE,
		ID_HELMET_6B47,
		ID_HELMET_OPSCORE_FAST,
		ID_VEST_6B45,
		ID_VEST_JPC_AVS,
		ID_PLATE_UHMWPE_3,
		ID_PLATE_CERAMIC_4,
		ID_PLATE_STEEL_5,
		ID_BACKPACK_ASSAULT_SMALL,
		ID_BACKPACK_TACTICAL_MED,
		ID_BACKPACK_RAID_LARGE
	);

	private static final Set<String> ALL_SECTOR0_ITEM_IDS = Set.copyOf(CREATIVE_EQUIPMENT_ITEM_IDS);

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

	public static boolean isSupportedEquipmentModelId(String itemId) {
		return itemId != null && EQUIPMENT_MODEL_IDS.contains(itemId);
	}

	public static boolean isSector0ItemId(String itemId) {
		return itemId != null && ALL_SECTOR0_ITEM_IDS.contains(itemId);
	}

	public static boolean isTwoHandedItemId(String itemId) {
		return itemId != null && TWO_HANDED_ITEM_IDS.contains(itemId);
	}

	public static boolean isLauncherItemId(String itemId) {
		return ID_SHAHED_LAUNCHER_RAIL.equals(itemId) || ID_LANCET_3_CATAPULT.equals(itemId);
	}

	public static boolean isGrenadeItemId(String itemId) {
		return ID_M67_GRENADE.equals(itemId) || ID_F1_GRENADE.equals(itemId);
	}

	public static boolean isGearItemId(String itemId) {
		return itemId != null && GEAR_ITEM_IDS.contains(itemId);
	}

	public static Set<String> allSector0EquipmentIds() {
		return ALL_SECTOR0_ITEM_IDS;
	}

	public static int maxStackSize(String equipmentId) {
		if (equipmentId == null) {
			return 1;
		}
		return switch (equipmentId) {
			case ID_M67_GRENADE, ID_F1_GRENADE, ID_VOG_17_DROP, ID_HEDP_DROP_MUN -> 16;
			case ID_PG7VL_WARHEAD, ID_OG7V_WARHEAD, ID_FIBER_SPOOL_MODULE, ID_UAV_BATTERY -> 8;
			default -> 1;
		};
	}

	private static Item proxyVanillaItem(String canonicalId) {
		return switch (canonicalId) {
			case ID_TACTICAL_RADIO -> Items.IRON_INGOT;
			case ID_EW_JAMMER_DOME -> Items.HEAVY_WEIGHTED_PRESSURE_PLATE;
			case ID_UAV_TABLET -> Items.COMPASS;
			case ID_FPV_CONTROLLER -> Items.CLOCK;
			case ID_FPV_GOGGLES -> Items.CARVED_PUMPKIN;
			case ID_MAVIC_RC -> Items.SPYGLASS;
			case ID_M67_GRENADE -> Items.SLIME_BALL;
			case ID_F1_GRENADE -> Items.MAGMA_CREAM;
			case ID_RQ20_PUMA -> Items.FEATHER;
			case ID_FPV_QUAD_10 -> Items.PHANTOM_MEMBRANE;
			case ID_MAVIC_3T -> Items.RECOVERY_COMPASS;
			case ID_SHAHED_136 -> Items.PHANTOM_MEMBRANE;
			case ID_LANCET_3 -> Items.FEATHER;
			case ID_SHAHED_LAUNCHER_RAIL -> Items.IRON_BARS;
			case ID_LANCET_3_CATAPULT -> Items.TRIPWIRE_HOOK;
			case ID_PG7VL_WARHEAD -> Items.FIRE_CHARGE;
			case ID_OG7V_WARHEAD -> Items.ARROW;
			case ID_FIBER_SPOOL_MODULE -> Items.STRING;
			case ID_VOG_17_DROP -> Items.SNOWBALL;
			case ID_HEDP_DROP_MUN -> Items.EGG;
			case ID_UAV_BATTERY -> Items.REDSTONE;
			case ID_HELMET_6B47, ID_HELMET_OPSCORE_FAST -> Items.TURTLE_SCUTE;
			case ID_VEST_6B45, ID_VEST_JPC_AVS -> Items.LEATHER;
			case ID_PLATE_UHMWPE_3 -> Items.BRICK;
			case ID_PLATE_CERAMIC_4 -> Items.NETHER_BRICK;
			case ID_PLATE_STEEL_5 -> Items.IRON_INGOT;
			case ID_BACKPACK_ASSAULT_SMALL, ID_BACKPACK_TACTICAL_MED, ID_BACKPACK_RAID_LARGE -> Items.RABBIT_HIDE;
			default -> Items.IRON_INGOT;
		};
	}

	/**
	 * Builds a modded-appearance client {@link ItemStack} matching the server's vanilla-protocol
	 * proxy item + {@code CUSTOM_DATA}, {@code ITEM_MODEL}, {@code ITEM_NAME}, {@code MAX_STACK_SIZE},
	 * and head {@code EQUIPPABLE} component (for {@code fpv_goggles}) across all 21 equipment/UAV/grenade items.
	 */
	public static ItemStack createEquipmentItemStack(String equipmentId) {
		String canonicalId = (equipmentId != null && ALL_SECTOR0_ITEM_IDS.contains(equipmentId))
			? equipmentId
			: ID_TACTICAL_RADIO;
		ItemStack stack = new ItemStack(proxyVanillaItem(canonicalId), 1);
		CompoundTag tag = new CompoundTag();
		tag.putString(ITEM_TAG_KEY, canonicalId);
		stack.set(DataComponents.CUSTOM_DATA, CustomData.of(tag));
		stack.set(DataComponents.MAX_STACK_SIZE, maxStackSize(canonicalId));
		stack.set(
			DataComponents.ITEM_MODEL,
			Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, canonicalId)
		);
		stack.set(
			DataComponents.ITEM_NAME,
			Component.translatable("item." + Sector0ClientMod.MOD_ID + "." + canonicalId)
		);
		if (ID_FPV_GOGGLES.equals(canonicalId)) {
			stack.set(DataComponents.EQUIPPABLE, Equippable.builder(EquipmentSlot.HEAD).build());
		}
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

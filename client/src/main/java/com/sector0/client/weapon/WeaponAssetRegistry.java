package com.sector0.client.weapon;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.medical.MedicalAssetRegistry.GeoAnimationSet;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModelLoader;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.weapon.WeaponSpecLoader.AttachSlotKind;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponCatalog;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponModelMeta;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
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
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import net.minecraft.world.item.component.CustomData;

/**
 * Thread-safe lazy classpath registry for Sector-0 firearms, 17 modular attachments/magazines,
 * 4 ammo-box/cartridge 3D assets ({@code 32 u = 1 m}), Bedrock {@code .animation.json} clips,
 * and {@code CustomData} NBT weapon/magazine/ammo-box inspection.
 */
public final class WeaponAssetRegistry {
	public static final String ITEM_TAG_KEY = EquipmentAssetRegistry.ITEM_TAG_KEY;
	public static final String NBT_NONCE_KEY = "sector0_nonce";
	public static final String NBT_CHAMBER_KEY = "sector0_chamber";
	public static final String NBT_FIRE_MODE_KEY = "sector0_fire_mode";
	public static final String NBT_TAC_MODE_KEY = "sector0_tac_mode";
	public static final String NBT_BOLT_OPEN_KEY = "sector0_bolt_open";
	public static final String NBT_MAG_ID_KEY = "sector0_mag_id";
	public static final String NBT_MAG_ROUNDS_KEY = "sector0_mag_rounds";
	public static final String NBT_ATT_OPTIC_KEY = "sector0_att_optic";
	public static final String NBT_ATT_MUZZLE_KEY = "sector0_att_muzzle";
	public static final String NBT_ATT_UNDERBARREL_KEY = "sector0_att_underbarrel";
	public static final String NBT_ATT_TACTICAL_KEY = "sector0_att_tactical";
	public static final String NBT_SHOTS_TOTAL_KEY = "sector0_shots_total";
	public static final String NBT_AMMO_ID_KEY = "sector0_ammo_id";
	public static final String NBT_AMMO_COUNT_KEY = "sector0_ammo_count";

	public static final int AMMO_ID_545_PP = 1;
	public static final int AMMO_ID_545_BS = 2;
	public static final int AMMO_ID_545_T = 3;
	public static final int AMMO_ID_545_US = 4;
	public static final int AMMO_ID_556_M855A1 = 5;
	public static final int AMMO_ID_556_M995 = 6;
	public static final int AMMO_ID_556_M856 = 7;

	public static final String ID_AK12_2023 = "ak12_2023";
	public static final String ID_M4A1_BLOCK2 = "m4a1_block2";
	public static final String ID_AMMO_BOX_545 = "ammo_box_545";
	public static final String ID_AMMO_BOX_556 = "ammo_box_556";
	public static final String ID_CARTRIDGE_545 = "cartridge_545";
	public static final String ID_CARTRIDGE_556 = "cartridge_556";

	public static final List<String> CREATIVE_WEAPON_IDS = List.of(ID_AK12_2023, ID_M4A1_BLOCK2);
	public static final List<String> CREATIVE_MAGAZINE_IDS = List.of(
		"mag_ak12_30", "mag_ak_6l31_60", "mag_pmag_30", "mag_surefire_60"
	);
	public static final List<Integer> CREATIVE_AMMO_IDS = List.of(
		AMMO_ID_545_PP, AMMO_ID_545_BS, AMMO_ID_545_T, AMMO_ID_545_US,
		AMMO_ID_556_M855A1, AMMO_ID_556_M995, AMMO_ID_556_M856
	);
	public static final List<String> CREATIVE_ATTACHMENT_IDS = List.of(
		"optic_1p87", "optic_eotech_exps3", "optic_1p78_kashtan", "optic_acog_ta31",
		"muzzle_ak12_brake", "muzzle_ak12_suppressor", "muzzle_m4_sf3p", "muzzle_socom556_rc2",
		"grip_rk1_vert", "grip_afg2_angled",
		"tac_perst4", "tac_peq15", "tac_klesh2ps"
	);

	private static final long CREATIVE_NONCE_BASE = 0x5330_4352_0000_0001L;

	public static final Set<String> WEAPON_IDS = Set.of(ID_AK12_2023, ID_M4A1_BLOCK2);
	public static final Set<String> AMMO_BOX_IDS = Set.of(ID_AMMO_BOX_545, ID_AMMO_BOX_556);
	public static final Set<String> CARTRIDGE_IDS = Set.of(ID_CARTRIDGE_545, ID_CARTRIDGE_556);
	public static final Set<String> MAGAZINE_IDS = Set.of(
		"mag_ak12_30", "mag_ak_6l31_60", "mag_pmag_30", "mag_surefire_60"
	);
	public static final Set<String> ATTACHMENT_IDS = Set.of(
		"optic_1p87", "optic_eotech_exps3", "optic_1p78_kashtan", "optic_acog_ta31",
		"muzzle_ak12_brake", "muzzle_ak12_suppressor", "muzzle_m4_sf3p", "muzzle_socom556_rc2",
		"grip_rk1_vert", "grip_afg2_angled",
		"tac_perst4", "tac_peq15", "tac_klesh2ps",
		"mag_ak12_30", "mag_ak_6l31_60", "mag_pmag_30", "mag_surefire_60"
	);

	private static final Pattern SAFE_ID = Pattern.compile("[a-z0-9_.-]+");

	public record WeaponModelAssets(
		String id,
		GeoModel geo,
		Identifier textureId,
		Identifier glassTextureId,
		float unitsPerMeter,
		GeoAnimationSet animations,
		WeaponModelMeta meta
	) {
		public WeaponModelAssets {
			id = Objects.requireNonNull(id, "id");
			geo = Objects.requireNonNull(geo, "geo");
			textureId = Objects.requireNonNull(textureId, "textureId");
			animations = animations == null ? GeoAnimationSet.EMPTY : animations;
			if (!Float.isFinite(unitsPerMeter) || unitsPerMeter <= 0.0f) {
				throw new IllegalArgumentException("unitsPerMeter must be positive");
			}
		}
	}

	private volatile WeaponCatalog catalog;
	private final ConcurrentHashMap<String, WeaponModelAssets> weaponCache = new ConcurrentHashMap<>();
	private final ConcurrentHashMap<String, WeaponModelAssets> attachmentCache = new ConcurrentHashMap<>();
	private final ConcurrentHashMap<String, WeaponModelAssets> ammoCache = new ConcurrentHashMap<>();

	public WeaponCatalog catalog() {
		WeaponCatalog c = this.catalog;
		if (c == null) {
			synchronized (this) {
				c = this.catalog;
				if (c == null) {
					c = WeaponSpecLoader.loadDefaultCatalog();
					this.catalog = c;
				}
			}
		}
		return c;
	}

	public static boolean isWeaponId(String id) {
		return id != null && WEAPON_IDS.contains(id);
	}

	public static boolean isAttachmentId(String id) {
		return id != null && ATTACHMENT_IDS.contains(id);
	}

	public static boolean isMagazineId(String id) {
		return id != null && MAGAZINE_IDS.contains(id);
	}

	public static boolean isAmmoBoxId(String id) {
		return id != null && AMMO_BOX_IDS.contains(id);
	}

	public static boolean isFirearmRelatedItem(String id) {
		return isWeaponId(id) || isAttachmentId(id) || isAmmoBoxId(id);
	}

	public static String ammoTranslationKey(int ammoId) {
		return switch (ammoId) {
			case AMMO_ID_545_PP -> "ammo.sector0.545_pp";
			case AMMO_ID_545_BS -> "ammo.sector0.545_bs";
			case AMMO_ID_545_T -> "ammo.sector0.545_t";
			case AMMO_ID_545_US -> "ammo.sector0.545_us";
			case AMMO_ID_556_M855A1 -> "ammo.sector0.556_m855a1";
			case AMMO_ID_556_M995 -> "ammo.sector0.556_m995";
			case AMMO_ID_556_M856 -> "ammo.sector0.556_m856";
			default -> "item.sector0.ammo_box_545";
		};
	}

	public static String ammoBoxIdForAmmo(int ammoId) {
		return switch (ammoId) {
			case AMMO_ID_556_M855A1, AMMO_ID_556_M995, AMMO_ID_556_M856 -> ID_AMMO_BOX_556;
			default -> ID_AMMO_BOX_545;
		};
	}

	private static Item proxyVanillaItem(String itemId) {
		return switch (itemId) {
			case ID_AK12_2023 -> Items.IRON_HOE;
			case ID_M4A1_BLOCK2 -> Items.GOLDEN_HOE;
			case "optic_1p87", "optic_eotech_exps3", "optic_1p78_kashtan", "optic_acog_ta31" -> Items.AMETHYST_SHARD;
			case "muzzle_ak12_brake", "muzzle_ak12_suppressor", "tac_perst4" -> Items.IRON_NUGGET;
			case "muzzle_m4_sf3p", "muzzle_socom556_rc2", "tac_peq15", "tac_klesh2ps" -> Items.GOLD_NUGGET;
			case "grip_rk1_vert", "grip_afg2_angled",
				"mag_ak12_30", "mag_ak_6l31_60", "mag_pmag_30", "mag_surefire_60" -> Items.FLINT;
			case ID_AMMO_BOX_545 -> Items.BRICK;
			case ID_AMMO_BOX_556 -> Items.NETHER_BRICK;
			default -> Items.IRON_HOE;
		};
	}

	/**
	 * Builds a loaded Creative firearm {@link ItemStack} matching {@code crates/sector0_server/src/weapon_items.rs}.
	 */
	public static ItemStack createWeaponItemStack(String weaponId) {
		boolean isM4 = ID_M4A1_BLOCK2.equals(weaponId);
		String canonicalId = isM4 ? ID_M4A1_BLOCK2 : ID_AK12_2023;
		byte ammoId = (byte) (isM4 ? AMMO_ID_556_M855A1 : AMMO_ID_545_PP);
		String defaultMag = isM4 ? "mag_pmag_30" : "mag_ak12_30";
		String defaultMuzzle = isM4 ? "muzzle_m4_sf3p" : "muzzle_ak12_brake";
		byte[] rounds = new byte[30];
		Arrays.fill(rounds, ammoId);

		CompoundTag tag = new CompoundTag();
		tag.putString(ITEM_TAG_KEY, canonicalId);
		tag.putLong(NBT_NONCE_KEY, CREATIVE_NONCE_BASE + (isM4 ? 2L : 1L));
		tag.putByte(NBT_CHAMBER_KEY, ammoId);
		tag.putByte(NBT_FIRE_MODE_KEY, (byte) 1); // FireMode::Auto
		tag.putByte(NBT_TAC_MODE_KEY, (byte) 0);  // TacticalMode::Off
		tag.putBoolean(NBT_BOLT_OPEN_KEY, false);
		tag.putString(NBT_MAG_ID_KEY, defaultMag);
		tag.putByteArray(NBT_MAG_ROUNDS_KEY, rounds);
		tag.putString(NBT_ATT_OPTIC_KEY, "");
		tag.putString(NBT_ATT_MUZZLE_KEY, defaultMuzzle);
		tag.putString(NBT_ATT_UNDERBARREL_KEY, "");
		tag.putString(NBT_ATT_TACTICAL_KEY, "");
		tag.putInt(NBT_SHOTS_TOTAL_KEY, 0);

		ItemStack stack = new ItemStack(proxyVanillaItem(canonicalId), 1);
		stack.set(DataComponents.CUSTOM_DATA, CustomData.of(tag));
		stack.set(DataComponents.MAX_STACK_SIZE, 1);
		stack.set(DataComponents.ITEM_MODEL, Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, canonicalId));
		stack.set(DataComponents.ITEM_NAME, Component.translatable("item." + Sector0ClientMod.MOD_ID + "." + canonicalId));
		return stack;
	}

	/**
	 * Builds a full Creative magazine {@link ItemStack} with non-zero {@code sector0_nonce}.
	 */
	public static ItemStack createMagazineItemStack(String magId) {
		String canonicalId = isMagazineId(magId) ? magId : "mag_ak12_30";
		int capacity = ("mag_ak_6l31_60".equals(canonicalId) || "mag_surefire_60".equals(canonicalId)) ? 60 : 30;
		byte ammoId = (byte) (("mag_pmag_30".equals(canonicalId) || "mag_surefire_60".equals(canonicalId))
			? AMMO_ID_556_M855A1
			: AMMO_ID_545_PP);
		byte[] rounds = new byte[capacity];
		Arrays.fill(rounds, ammoId);
		int ordinal = Math.max(0, CREATIVE_MAGAZINE_IDS.indexOf(canonicalId));

		CompoundTag tag = new CompoundTag();
		tag.putString(ITEM_TAG_KEY, canonicalId);
		tag.putLong(NBT_NONCE_KEY, CREATIVE_NONCE_BASE + 10L + ordinal);
		tag.putByteArray(NBT_MAG_ROUNDS_KEY, rounds);

		ItemStack stack = new ItemStack(proxyVanillaItem(canonicalId), 1);
		stack.set(DataComponents.CUSTOM_DATA, CustomData.of(tag));
		stack.set(DataComponents.MAX_STACK_SIZE, 1);
		stack.set(DataComponents.ITEM_MODEL, Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, canonicalId));
		stack.set(DataComponents.ITEM_NAME, Component.translatable("item." + Sector0ClientMod.MOD_ID + "." + canonicalId));
		return stack;
	}

	/**
	 * Builds a full 30-round Creative ammo-pack {@link ItemStack} for any {@code ammoId} ({@code 1..7}).
	 */
	public static ItemStack createAmmoBoxItemStack(int ammoId) {
		int safeAmmo = (ammoId >= AMMO_ID_545_PP && ammoId <= AMMO_ID_556_M856) ? ammoId : AMMO_ID_545_PP;
		String boxId = ammoBoxIdForAmmo(safeAmmo);

		CompoundTag tag = new CompoundTag();
		tag.putString(ITEM_TAG_KEY, boxId);
		tag.putLong(NBT_NONCE_KEY, CREATIVE_NONCE_BASE + 30L + safeAmmo);
		tag.putByte(NBT_AMMO_ID_KEY, (byte) safeAmmo);
		tag.putByte(NBT_AMMO_COUNT_KEY, (byte) 30);

		ItemStack stack = new ItemStack(proxyVanillaItem(boxId), 1);
		stack.set(DataComponents.CUSTOM_DATA, CustomData.of(tag));
		stack.set(DataComponents.MAX_STACK_SIZE, 1);
		stack.set(DataComponents.ITEM_MODEL, Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, boxId));
		stack.set(DataComponents.ITEM_NAME, Component.translatable(ammoTranslationKey(safeAmmo)));
		return stack;
	}

	/**
	 * Builds a standalone non-magazine weapon attachment {@link ItemStack} with non-zero {@code sector0_nonce}.
	 */
	public static ItemStack createAttachmentItemStack(String attachId) {
		String canonicalId = (attachId != null && CREATIVE_ATTACHMENT_IDS.contains(attachId))
			? attachId
			: "optic_1p87";
		int ordinal = Math.max(0, CREATIVE_ATTACHMENT_IDS.indexOf(canonicalId));

		CompoundTag tag = new CompoundTag();
		tag.putString(ITEM_TAG_KEY, canonicalId);
		tag.putLong(NBT_NONCE_KEY, CREATIVE_NONCE_BASE + 50L + ordinal);

		ItemStack stack = new ItemStack(proxyVanillaItem(canonicalId), 1);
		stack.set(DataComponents.CUSTOM_DATA, CustomData.of(tag));
		stack.set(DataComponents.MAX_STACK_SIZE, 1);
		stack.set(DataComponents.ITEM_MODEL, Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, canonicalId));
		stack.set(DataComponents.ITEM_NAME, Component.translatable("item." + Sector0ClientMod.MOD_ID + "." + canonicalId));
		return stack;
	}

	public static Optional<String> resolveHeldWeaponId(ItemStack stack) {
		Optional<String> id = EquipmentAssetRegistry.resolveHeldItemId(stack);
		return id.filter(WeaponAssetRegistry::isWeaponId);
	}

	public static Optional<String> resolveHeldItemId(ItemStack stack) {
		return EquipmentAssetRegistry.resolveHeldItemId(stack);
	}

	public static long readItemNonce(ItemStack stack) {
		if (stack == null || stack.isEmpty()) {
			return 0L;
		}
		CustomData data = stack.get(DataComponents.CUSTOM_DATA);
		if (data == null || data.isEmpty()) {
			return 0L;
		}
		return data.copyTag().getLongOr(NBT_NONCE_KEY, 0L);
	}

	public static byte[] readMagRounds(ItemStack stack) {
		if (stack == null || stack.isEmpty()) {
			return new byte[0];
		}
		CustomData data = stack.get(DataComponents.CUSTOM_DATA);
		if (data == null || data.isEmpty()) {
			return new byte[0];
		}
		CompoundTag tag = data.copyTag();
		return tag.getByteArray(NBT_MAG_ROUNDS_KEY).orElse(new byte[0]);
	}

	public static int readWeaponChamberAmmoId(ItemStack stack) {
		if (stack == null || stack.isEmpty()) {
			return 0;
		}
		CustomData data = stack.get(DataComponents.CUSTOM_DATA);
		if (data == null || data.isEmpty()) {
			return 0;
		}
		CompoundTag tag = data.copyTag();
		int v = tag.getIntOr(NBT_CHAMBER_KEY, -1);
		if (v >= 0) {
			return v;
		}
		return Byte.toUnsignedInt(tag.getByteOr(NBT_CHAMBER_KEY, (byte) 0));
	}

	public static boolean readWeaponBoltOpen(ItemStack stack) {
		if (stack == null || stack.isEmpty()) {
			return false;
		}
		CustomData data = stack.get(DataComponents.CUSTOM_DATA);
		if (data == null || data.isEmpty()) {
			return false;
		}
		return data.copyTag().getBooleanOr(NBT_BOLT_OPEN_KEY, false);
	}

	public static int readWeaponFireModeTag(ItemStack stack) {
		if (stack == null || stack.isEmpty()) {
			return 1;
		}
		CustomData data = stack.get(DataComponents.CUSTOM_DATA);
		if (data == null || data.isEmpty()) {
			return 1;
		}
		CompoundTag tag = data.copyTag();
		int v = tag.getIntOr(NBT_FIRE_MODE_KEY, -1);
		if (v >= 0) {
			return v;
		}
		return Byte.toUnsignedInt(tag.getByteOr(NBT_FIRE_MODE_KEY, (byte) 1));
	}

	public static int readAmmoBoxAmmoId(ItemStack stack) {
		if (stack == null || stack.isEmpty()) {
			return 0;
		}
		CustomData data = stack.get(DataComponents.CUSTOM_DATA);
		if (data == null || data.isEmpty()) {
			String itemId = resolveHeldItemId(stack).orElse("");
			return ID_AMMO_BOX_556.equals(itemId) ? 5 : (ID_AMMO_BOX_545.equals(itemId) ? 1 : 0);
		}
		CompoundTag tag = data.copyTag();
		int v = tag.getIntOr(NBT_AMMO_ID_KEY, 0);
		if (v <= 0) {
			v = Byte.toUnsignedInt(tag.getByteOr(NBT_AMMO_ID_KEY, (byte) 0));
		}
		if (v <= 0) {
			String itemId = resolveHeldItemId(stack).orElse("");
			return ID_AMMO_BOX_556.equals(itemId) ? 5 : (ID_AMMO_BOX_545.equals(itemId) ? 1 : 0);
		}
		return v;
	}

	public static int readAmmoBoxCount(ItemStack stack) {
		if (stack == null || stack.isEmpty()) {
			return 0;
		}
		CustomData data = stack.get(DataComponents.CUSTOM_DATA);
		if (data == null || data.isEmpty()) {
			return 30;
		}
		CompoundTag tag = data.copyTag();
		if (tag.contains(NBT_AMMO_COUNT_KEY)) {
			int iv = tag.getIntOr(NBT_AMMO_COUNT_KEY, -1);
			if (iv >= 0) {
				return Math.clamp(iv, 0, 60);
			}
			return Math.clamp(Byte.toUnsignedInt(tag.getByteOr(NBT_AMMO_COUNT_KEY, (byte) 0)), 0, 60);
		}
		return 30;
	}

	public static String[] readWeaponAttachmentsFromNbt(ItemStack stack, WeaponCatalog catalog) {
		String[] out = new String[] {"", "", "", "", ""};
		if (stack == null || stack.isEmpty()) {
			return out;
		}
		String weaponId = resolveHeldWeaponId(stack).orElse(null);
		if (weaponId == null) {
			return out;
		}
		if (catalog != null) {
			catalog.weapon(weaponId).ifPresent(w -> {
				for (AttachSlotKind k : AttachSlotKind.ALL) {
					String def = w.defaultAttachment(k);
					if (def != null) {
						out[k.index()] = def;
					}
				}
			});
		}
		CustomData data = stack.get(DataComponents.CUSTOM_DATA);
		if (data == null || data.isEmpty()) {
			return out;
		}
		CompoundTag tag = data.copyTag();
		if (tag.contains(NBT_ATT_OPTIC_KEY)) {
			out[AttachSlotKind.OPTIC.index()] = tag.getStringOr(NBT_ATT_OPTIC_KEY, "");
		}
		if (tag.contains(NBT_ATT_MUZZLE_KEY)) {
			out[AttachSlotKind.MUZZLE.index()] = tag.getStringOr(NBT_ATT_MUZZLE_KEY, "");
		}
		if (tag.contains(NBT_ATT_UNDERBARREL_KEY)) {
			out[AttachSlotKind.UNDERBARREL.index()] = tag.getStringOr(NBT_ATT_UNDERBARREL_KEY, "");
		}
		if (tag.contains(NBT_ATT_TACTICAL_KEY)) {
			out[AttachSlotKind.TACTICAL_SIDE.index()] = tag.getStringOr(NBT_ATT_TACTICAL_KEY, "");
		}
		if (tag.contains(NBT_MAG_ID_KEY)) {
			out[AttachSlotKind.MAG.index()] = tag.getStringOr(NBT_MAG_ID_KEY, "");
		}
		return out;
	}

	public WeaponModelAssets getWeapon(String id) {
		String safe = validateId(id);
		return weaponCache.computeIfAbsent(safe, this::loadWeapon);
	}

	public WeaponModelAssets getAttachment(String id) {
		String safe = validateId(id);
		return attachmentCache.computeIfAbsent(safe, this::loadAttachment);
	}

	public WeaponModelAssets getAmmo(String id) {
		String safe = validateId(id);
		return ammoCache.computeIfAbsent(safe, this::loadAmmo);
	}

	public Optional<WeaponModelAssets> tryGetWeapon(String id) {
		if (!isWeaponId(id)) {
			return Optional.empty();
		}
		try {
			return Optional.of(getWeapon(id));
		} catch (RuntimeException ex) {
			return Optional.empty();
		}
	}

	public Optional<WeaponModelAssets> tryGetAttachment(String id) {
		if (!isAttachmentId(id)) {
			return Optional.empty();
		}
		try {
			return Optional.of(getAttachment(id));
		} catch (RuntimeException ex) {
			return Optional.empty();
		}
	}

	public Optional<WeaponModelAssets> tryGetAmmo(String id) {
		if (id == null || (!AMMO_BOX_IDS.contains(id) && !CARTRIDGE_IDS.contains(id))) {
			return Optional.empty();
		}
		try {
			return Optional.of(getAmmo(id));
		} catch (RuntimeException ex) {
			return Optional.empty();
		}
	}

	public static Identifier itemIconTexture(String id) {
		return Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, "textures/item/" + id + ".png");
	}

	public static String slotNameRu(AttachSlotKind slot) {
		if (slot == null) {
			return "";
		}
		return switch (slot) {
			case OPTIC -> "Прицел";
			case MUZZLE -> "Дульное устройство";
			case UNDERBARREL -> "Рукоять / Подствольник";
			case TACTICAL_SIDE -> "Тактический блок";
			case MAG -> "Магазин";
		};
	}

	public static String displayNameRu(String id) {
		if (id == null || id.isEmpty()) {
			return "Пусто";
		}
		return switch (id) {
			case ID_AK12_2023 -> "АК-12 (обр. 2023)";
			case ID_M4A1_BLOCK2 -> "M4A1 Block II";
			case "optic_1p87" -> "1П87 (Валдай)";
			case "optic_eotech_exps3" -> "EOTech EXPS3-0";
			case "optic_1p78_kashtan" -> "1П78-1 «Каштан» 2.8×";
			case "optic_acog_ta31" -> "ACOG TA31F 4×";
			case "muzzle_ak12_brake" -> "ДТК АК-12";
			case "muzzle_ak12_suppressor" -> "Глушитель ТГП-А";
			case "muzzle_m4_sf3p" -> "SureFire SF3P";
			case "muzzle_socom556_rc2" -> "SOCOM556-RC2";
			case "grip_rk1_vert" -> "Зенитка РК-1";
			case "grip_afg2_angled" -> "Magpul AFG-2";
			case "tac_perst4" -> "ЛЦУ «Перст-4»";
			case "tac_peq15" -> "AN/PEQ-15";
			case "tac_klesh2ps" -> "Фонарь «Клещ-2ПС»";
			case "mag_ak12_30" -> "Магазин АК-12 (30)";
			case "mag_ak_6l31_60" -> "Магазин 6Л31 (60)";
			case "mag_pmag_30" -> "PMAG Gen M3 (30)";
			case "mag_surefire_60" -> "SureFire MAG5 (60)";
			case ID_AMMO_BOX_545 -> "Пачка 5.45×39";
			case ID_AMMO_BOX_556 -> "Пачка 5.56×45";
			default -> id;
		};
	}

	public static String ammoShortNameRu(int ammoId) {
		return switch (ammoId) {
			case 1 -> "5.45 ПП";
			case 2 -> "5.45 БС";
			case 3 -> "5.45 Т";
			case 4 -> "5.45 УС";
			case 5 -> "5.56 M855A1";
			case 6 -> "5.56 M995";
			case 7 -> "5.56 M856";
			default -> "—";
		};
	}

	public static String magCheckEstimateRu(int count, int capacity) {
		if (count <= 0 || capacity <= 0) {
			return "Пуст";
		}
		if (count >= capacity) {
			return "Полный";
		}
		float ratio = (float) count / (float) capacity;
		if (ratio > 0.65f) {
			return "Больше половины";
		}
		if (ratio >= 0.35f) {
			return "Около половины";
		}
		if (ratio > 0.15f) {
			return "Меньше половины";
		}
		return "Почти пуст";
	}

	private WeaponModelAssets loadWeapon(String id) {
		String base = "/assets/" + Sector0ClientMod.MOD_ID + "/weapon_models/" + id + "/" + id;
		GeoModel geo = GeoModelLoader.parse(readUtf8Required(base + ".geo.json"));
		GeoAnimationSet anims = readUtf8Optional(base + ".animation.json")
			.map(GeoAnimationSet::parse)
			.orElse(GeoAnimationSet.EMPTY);
		WeaponModelMeta meta = WeaponSpecLoader.loadModelMeta(id).orElse(null);
		float upm = meta != null ? meta.unitsPerMeter() : catalog().unitsPerMeter();
		Identifier tex = Identifier.fromNamespaceAndPath(
			Sector0ClientMod.MOD_ID,
			"weapon_models/" + id + "/" + id + ".png"
		);
		return new WeaponModelAssets(id, geo, tex, null, upm, anims, meta);
	}

	private WeaponModelAssets loadAttachment(String id) {
		String base = "/assets/" + Sector0ClientMod.MOD_ID + "/weapon_models/attachments/" + id + "/" + id;
		GeoModel geo = GeoModelLoader.parse(readUtf8Required(base + ".geo.json"));
		GeoAnimationSet anims = readUtf8Optional(base + ".animation.json")
			.map(GeoAnimationSet::parse)
			.orElse(GeoAnimationSet.EMPTY);
		Identifier tex = Identifier.fromNamespaceAndPath(
			Sector0ClientMod.MOD_ID,
			"weapon_models/attachments/" + id + "/" + id + ".png"
		);
		Identifier glassTex = resourceExists(base + "_glass.png")
			? Identifier.fromNamespaceAndPath(
				Sector0ClientMod.MOD_ID,
				"weapon_models/attachments/" + id + "/" + id + "_glass.png"
			)
			: null;
		return new WeaponModelAssets(id, geo, tex, glassTex, catalog().unitsPerMeter(), anims, null);
	}

	private WeaponModelAssets loadAmmo(String id) {
		String base = "/assets/" + Sector0ClientMod.MOD_ID + "/weapon_models/ammo/" + id + "/" + id;
		GeoModel geo = GeoModelLoader.parse(readUtf8Required(base + ".geo.json"));
		GeoAnimationSet anims = readUtf8Optional(base + ".animation.json")
			.map(GeoAnimationSet::parse)
			.orElse(GeoAnimationSet.EMPTY);
		Identifier tex = Identifier.fromNamespaceAndPath(
			Sector0ClientMod.MOD_ID,
			"weapon_models/ammo/" + id + "/" + id + ".png"
		);
		return new WeaponModelAssets(id, geo, tex, null, catalog().unitsPerMeter(), anims, null);
	}

	private static String validateId(String raw) {
		Objects.requireNonNull(raw, "id");
		String trimmed = raw.trim();
		if (!SAFE_ID.matcher(trimmed).matches() || trimmed.contains("..")) {
			throw new IllegalArgumentException("invalid weapon asset id: " + raw);
		}
		return trimmed;
	}

	private static boolean resourceExists(String resourcePath) {
		try (InputStream in = WeaponAssetRegistry.class.getResourceAsStream(resourcePath)) {
			return in != null;
		} catch (IOException ignored) {
			return false;
		}
	}

	private static String readUtf8Required(String resourcePath) {
		return readUtf8Optional(resourcePath).orElseThrow(
			() -> new IllegalArgumentException("missing weapon asset resource: " + resourcePath)
		);
	}

	private static Optional<String> readUtf8Optional(String resourcePath) {
		try (InputStream in = WeaponAssetRegistry.class.getResourceAsStream(resourcePath)) {
			if (in == null) {
				return Optional.empty();
			}
			return Optional.of(new String(in.readAllBytes(), StandardCharsets.UTF_8));
		} catch (IOException ex) {
			throw new IllegalStateException("failed to read weapon asset resource: " + resourcePath, ex);
		}
	}
}

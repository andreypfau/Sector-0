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
	public static final int AMMO_ID_338_FMJ = 8;
	public static final int AMMO_ID_338_AP = 9;
	public static final int AMMO_ID_762X54_LPS = 10;
	public static final int AMMO_ID_762X54_SNB = 11;
	public static final int AMMO_ID_9X19_PST = 12;
	public static final int AMMO_ID_9X19_AP63 = 13;
	public static final int AMMO_ID_50AE_JHP = 14;
	public static final int AMMO_ID_50AE_FMJ = 15;
	public static final int AMMO_ID_12G_BUCK = 16;
	public static final int AMMO_ID_12G_SLUG = 17;
	public static final int AMMO_ID_762X51_FMJ = 18;
	public static final int AMMO_ID_127X99_FMJ = 19;

	public static final String ID_AK12_2023 = "ak12_2023";
	public static final String ID_M4A1_BLOCK2 = "m4a1_block2";
	public static final String ID_AWM_338 = "awm_338";
	public static final String ID_SVDS = "svds";
	public static final String ID_GLOCK17 = "glock17";
	public static final String ID_DEAGLE_50 = "deagle_50";
	public static final String ID_S0_NOCTURNE = "s0_nocturne";
	public static final String ID_S0_TAIGA = "s0_taiga";
	public static final String ID_S0_RIFT = "s0_rift";
	public static final String ID_S0_STORM = "s0_storm";
	public static final String ID_S0_CINDER = "s0_cinder";
	public static final String ID_S0_SLATE = "s0_slate";
	public static final String ID_S0_EMBER = "s0_ember";
	public static final String ID_S0_DUNE = "s0_dune";
	public static final String ID_S0_OCHRE = "s0_ochre";
	public static final String ID_S0_PKM = "s0_pkm";
	public static final String ID_S0_M249 = "s0_m249";
	public static final String ID_S0_M240B = "s0_m240b";
	public static final String ID_S0_RPK74 = "s0_rpk74";
	public static final String ID_S0_SV98 = "s0_sv98";
	public static final String ID_S0_M24 = "s0_m24";
	public static final String ID_S0_M82 = "s0_m82";
	public static final String ID_AMMO_BOX_762X51 = "ammo_box_762x51";
	public static final String ID_AMMO_BOX_127X99 = "ammo_box_127x99";

	public static final String ID_AMMO_BOX_545 = "ammo_box_545";
	public static final String ID_AMMO_BOX_556 = "ammo_box_556";
	public static final String ID_AMMO_BOX_338 = "ammo_box_338";
	public static final String ID_AMMO_BOX_762X54 = "ammo_box_762x54";
	public static final String ID_AMMO_BOX_9X19 = "ammo_box_9x19";
	public static final String ID_AMMO_BOX_50AE = "ammo_box_50ae";
	public static final String ID_AMMO_BOX_12G = "ammo_box_12g";

	public static final String ID_CARTRIDGE_545 = "cartridge_545";
	public static final String ID_CARTRIDGE_556 = "cartridge_556";
	public static final String ID_CARTRIDGE_338 = "cartridge_338";
	public static final String ID_CARTRIDGE_762X54 = "cartridge_762x54";
	public static final String ID_CARTRIDGE_9X19 = "cartridge_9x19";
	public static final String ID_CARTRIDGE_50AE = "cartridge_50ae";

	public static final List<String> CREATIVE_WEAPON_IDS = List.of(
		ID_AK12_2023, ID_M4A1_BLOCK2, ID_AWM_338, ID_SVDS, ID_GLOCK17, ID_DEAGLE_50,
		ID_S0_NOCTURNE, ID_S0_TAIGA, ID_S0_RIFT, ID_S0_STORM,
		ID_S0_CINDER, ID_S0_SLATE, ID_S0_EMBER, ID_S0_DUNE, ID_S0_OCHRE,
		ID_S0_PKM, ID_S0_M249, ID_S0_M240B, ID_S0_RPK74, ID_S0_SV98, ID_S0_M24, ID_S0_M82
	);
	public static final List<String> CREATIVE_MAGAZINE_IDS = List.of(
		"mag_ak12_30", "mag_ak_6l31_60", "mag_pmag_30", "mag_surefire_60",
		"mag_awm_5", "mag_svds_10", "mag_glock_17", "mag_deagle_7",
		"mag_shotgun_tube_8", "mag_saiga12_8",
		"mag_pkm_100", "mag_m249_100", "mag_m240b_100", "mag_rpk74_45", "mag_sv98_10", "mag_m24_5", "mag_m82_10"
	);
	public static final List<Integer> CREATIVE_AMMO_IDS = List.of(
		AMMO_ID_545_PP, AMMO_ID_545_BS, AMMO_ID_545_T, AMMO_ID_545_US,
		AMMO_ID_556_M855A1, AMMO_ID_556_M995, AMMO_ID_556_M856,
		AMMO_ID_338_FMJ, AMMO_ID_338_AP, AMMO_ID_762X54_LPS, AMMO_ID_762X54_SNB,
		AMMO_ID_9X19_PST, AMMO_ID_9X19_AP63, AMMO_ID_50AE_JHP, AMMO_ID_50AE_FMJ,
		AMMO_ID_12G_BUCK, AMMO_ID_12G_SLUG,
		AMMO_ID_762X51_FMJ, AMMO_ID_127X99_FMJ
	);
	public static final List<String> CREATIVE_ATTACHMENT_IDS = List.of(
		"optic_1p87", "optic_eotech_exps3", "optic_1p78_kashtan", "optic_acog_ta31",
		"optic_pm2_8x", "optic_pso1_4x",
		"muzzle_ak12_brake", "muzzle_ak12_suppressor", "muzzle_m4_sf3p", "muzzle_socom556_rc2",
		"muzzle_awm_brake", "muzzle_awm_suppressor", "muzzle_svds_flash", "muzzle_pistol_9mm_supp",
		"grip_rk1_vert", "grip_afg2_angled",
		"tac_perst4", "tac_peq15", "tac_klesh2ps"
	);

	private static final long CREATIVE_NONCE_BASE = 0x5330_4352_0000_0001L;

	public static final Set<String> WEAPON_IDS = Set.of(
		ID_AK12_2023, ID_M4A1_BLOCK2, ID_AWM_338, ID_SVDS, ID_GLOCK17, ID_DEAGLE_50,
		ID_S0_NOCTURNE, ID_S0_TAIGA, ID_S0_RIFT, ID_S0_STORM,
		ID_S0_CINDER, ID_S0_SLATE, ID_S0_EMBER, ID_S0_DUNE, ID_S0_OCHRE,
		ID_S0_PKM, ID_S0_M249, ID_S0_M240B, ID_S0_RPK74, ID_S0_SV98, ID_S0_M24, ID_S0_M82
	);
	public static final Set<String> AMMO_BOX_IDS = Set.of(
		ID_AMMO_BOX_545, ID_AMMO_BOX_556, ID_AMMO_BOX_338, ID_AMMO_BOX_762X54,
		ID_AMMO_BOX_9X19, ID_AMMO_BOX_50AE, ID_AMMO_BOX_12G,
		ID_AMMO_BOX_762X51, ID_AMMO_BOX_127X99
	);
	public static final Set<String> CARTRIDGE_IDS = Set.of(
		ID_CARTRIDGE_545, ID_CARTRIDGE_556, ID_CARTRIDGE_338, ID_CARTRIDGE_762X54, ID_CARTRIDGE_9X19, ID_CARTRIDGE_50AE
	);
	public static final Set<String> MAGAZINE_IDS = Set.of(
		"mag_ak12_30", "mag_ak_6l31_60", "mag_pmag_30", "mag_surefire_60",
		"mag_awm_5", "mag_svds_10", "mag_glock_17", "mag_deagle_7",
		"mag_shotgun_tube_8", "mag_saiga12_8",
		"mag_pkm_100", "mag_m249_100", "mag_m240b_100", "mag_rpk74_45", "mag_sv98_10", "mag_m24_5", "mag_m82_10"
	);
	public static final Set<String> ATTACHMENT_IDS = Set.of(
		"optic_1p87", "optic_eotech_exps3", "optic_1p78_kashtan", "optic_acog_ta31",
		"optic_pm2_8x", "optic_pso1_4x",
		"muzzle_ak12_brake", "muzzle_ak12_suppressor", "muzzle_m4_sf3p", "muzzle_socom556_rc2",
		"muzzle_awm_brake", "muzzle_awm_suppressor", "muzzle_svds_flash", "muzzle_pistol_9mm_supp",
		"grip_rk1_vert", "grip_afg2_angled",
		"tac_perst4", "tac_peq15", "tac_klesh2ps",
		"mag_ak12_30", "mag_ak_6l31_60", "mag_pmag_30", "mag_surefire_60",
		"mag_awm_5", "mag_svds_10", "mag_glock_17", "mag_deagle_7",
		"mag_shotgun_tube_8", "mag_saiga12_8",
		"mag_pkm_100", "mag_m249_100", "mag_m240b_100", "mag_rpk74_45", "mag_sv98_10", "mag_m24_5", "mag_m82_10"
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

	public static int weaponKindWire(String weaponId) {
		if (weaponId == null) {
			return 0;
		}
		return switch (weaponId) {
			case ID_M4A1_BLOCK2, ID_S0_CINDER, ID_S0_DUNE -> 1;
			case ID_AWM_338, ID_S0_M24, ID_S0_M82, ID_S0_SV98 -> 2;
			case ID_S0_PKM, ID_S0_M240B -> 3;
			case ID_S0_M249 -> 1;
			case ID_SVDS, ID_S0_OCHRE -> 3;
			case ID_GLOCK17 -> 4;
			case ID_DEAGLE_50 -> 5;
			case ID_S0_NOCTURNE, ID_S0_TAIGA, ID_S0_RIFT, ID_S0_STORM -> 6;
			default -> 0;
		};
	}

	public static boolean isPistolId(String weaponId) {
		return ID_GLOCK17.equals(weaponId) || ID_DEAGLE_50.equals(weaponId);
	}

	public static boolean isBoltActionId(String weaponId) {
		return ID_AWM_338.equals(weaponId) || ID_S0_M24.equals(weaponId) || ID_S0_SV98.equals(weaponId);
	}

	public static boolean hasBoltHoldOpenId(String weaponId) {
		return ID_M4A1_BLOCK2.equals(weaponId)
			|| ID_GLOCK17.equals(weaponId)
			|| ID_DEAGLE_50.equals(weaponId)
			|| ID_S0_NOCTURNE.equals(weaponId)
			|| ID_S0_TAIGA.equals(weaponId)
			|| ID_S0_CINDER.equals(weaponId)
			|| ID_S0_DUNE.equals(weaponId)
			|| ID_S0_OCHRE.equals(weaponId) || ID_S0_M82.equals(weaponId);
	}

	public static String cartridgeIdForAmmo(int ammoId) {
		return switch (ammoId) {
			case AMMO_ID_556_M855A1, AMMO_ID_556_M995, AMMO_ID_556_M856 -> ID_CARTRIDGE_556;
			case AMMO_ID_338_FMJ, AMMO_ID_338_AP, AMMO_ID_127X99_FMJ -> ID_CARTRIDGE_338;
			case AMMO_ID_762X54_LPS, AMMO_ID_762X54_SNB, AMMO_ID_762X51_FMJ -> ID_CARTRIDGE_762X54;
			case AMMO_ID_9X19_PST, AMMO_ID_9X19_AP63 -> ID_CARTRIDGE_9X19;
			case AMMO_ID_50AE_JHP, AMMO_ID_50AE_FMJ, AMMO_ID_12G_BUCK, AMMO_ID_12G_SLUG -> ID_CARTRIDGE_50AE;
			default -> ID_CARTRIDGE_545;
		};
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
			case AMMO_ID_338_FMJ -> "ammo.sector0.338_fmj";
			case AMMO_ID_338_AP -> "ammo.sector0.338_ap";
			case AMMO_ID_762X54_LPS -> "ammo.sector0.762x54_lps";
			case AMMO_ID_762X54_SNB -> "ammo.sector0.762x54_snb";
			case AMMO_ID_9X19_PST -> "ammo.sector0.9x19_pst";
			case AMMO_ID_9X19_AP63 -> "ammo.sector0.9x19_ap63";
			case AMMO_ID_50AE_JHP -> "ammo.sector0.50ae_jhp";
			case AMMO_ID_50AE_FMJ -> "ammo.sector0.50ae_fmj";
			case AMMO_ID_12G_BUCK -> "ammo.sector0.12g_buck";
			case AMMO_ID_762X51_FMJ -> "ammo.sector0.762x51_fmj";
			case AMMO_ID_127X99_FMJ -> "ammo.sector0.127x99_fmj";
			case AMMO_ID_12G_SLUG -> "ammo.sector0.12g_slug";
			default -> "item.sector0.ammo_box_545";
		};
	}

	public static String ammoBoxIdForAmmo(int ammoId) {
		return switch (ammoId) {
			case AMMO_ID_556_M855A1, AMMO_ID_556_M995, AMMO_ID_556_M856 -> ID_AMMO_BOX_556;
			case AMMO_ID_338_FMJ, AMMO_ID_338_AP -> ID_AMMO_BOX_338;
			case AMMO_ID_762X54_LPS, AMMO_ID_762X54_SNB -> ID_AMMO_BOX_762X54;
			case AMMO_ID_9X19_PST, AMMO_ID_9X19_AP63 -> ID_AMMO_BOX_9X19;
			case AMMO_ID_50AE_JHP, AMMO_ID_50AE_FMJ -> ID_AMMO_BOX_50AE;
			case AMMO_ID_762X51_FMJ -> ID_AMMO_BOX_762X51;
			case AMMO_ID_127X99_FMJ -> ID_AMMO_BOX_127X99;
			case AMMO_ID_12G_BUCK, AMMO_ID_12G_SLUG -> ID_AMMO_BOX_12G;
			default -> ID_AMMO_BOX_545;
		};
	}

	private static Item proxyVanillaItem(String itemId) {
		return switch (itemId) {
			case ID_AK12_2023, ID_S0_SLATE, ID_S0_EMBER -> Items.IRON_HOE;
			case ID_M4A1_BLOCK2, ID_S0_CINDER, ID_S0_DUNE -> Items.GOLDEN_HOE;
			case ID_AWM_338 -> Items.DIAMOND_HOE;
			case ID_S0_PKM, ID_S0_M240B, ID_S0_M249, ID_S0_RPK74 -> Items.IRON_HOE;
			case ID_S0_SV98, ID_S0_M82, ID_S0_M24 -> Items.DIAMOND_HOE;
			case "mag_pkm_100", "mag_m249_100", "mag_m240b_100", "mag_rpk74_45", "mag_sv98_10", "mag_m24_5", "mag_m82_10" -> Items.FLINT;
			case ID_AMMO_BOX_762X51, ID_AMMO_BOX_127X99 -> Items.BRICK;
			case ID_SVDS, ID_S0_OCHRE -> Items.NETHERITE_HOE;
			case ID_GLOCK17 -> Items.STONE_HOE;
			case ID_DEAGLE_50 -> Items.WOODEN_HOE;
			case ID_S0_NOCTURNE, ID_S0_TAIGA, ID_S0_RIFT, ID_S0_STORM -> Items.IRON_SHOVEL;
			case "optic_1p87", "optic_eotech_exps3", "optic_1p78_kashtan", "optic_acog_ta31",
				"optic_pm2_8x", "optic_pso1_4x" -> Items.AMETHYST_SHARD;
			case "muzzle_ak12_brake", "muzzle_ak12_suppressor",
				"muzzle_awm_brake", "muzzle_awm_suppressor", "muzzle_svds_flash",
				"tac_perst4" -> Items.IRON_NUGGET;
			case "muzzle_m4_sf3p", "muzzle_socom556_rc2", "muzzle_pistol_9mm_supp",
				"tac_peq15", "tac_klesh2ps" -> Items.GOLD_NUGGET;
			case "grip_rk1_vert", "grip_afg2_angled",
				"mag_ak12_30", "mag_ak_6l31_60", "mag_pmag_30", "mag_surefire_60",
				"mag_awm_5", "mag_svds_10", "mag_glock_17", "mag_deagle_7",
				"mag_shotgun_tube_8", "mag_saiga12_8" -> Items.FLINT;
			case ID_AMMO_BOX_545, ID_AMMO_BOX_762X54, ID_AMMO_BOX_12G -> Items.BRICK;
			case ID_AMMO_BOX_556, ID_AMMO_BOX_338, ID_AMMO_BOX_9X19, ID_AMMO_BOX_50AE -> Items.NETHER_BRICK;
			default -> Items.IRON_HOE;
		};
	}

	/**
	 * Builds a loaded Creative firearm {@link ItemStack} matching {@code crates/sector0_server/src/weapon_items.rs}.
	 */
	public static ItemStack createWeaponItemStack(String weaponId) {
		String canonicalId = isWeaponId(weaponId) ? weaponId : ID_AK12_2023;
		byte ammoId;
		String defaultMag;
		String defaultOptic = "";
		String defaultMuzzle = "";
		int magCap;
		byte fireModeTag = 0; // Semi
		switch (canonicalId) {
			case ID_M4A1_BLOCK2 -> {
				ammoId = (byte) AMMO_ID_556_M855A1;
				defaultMag = "mag_pmag_30";
				defaultMuzzle = "muzzle_m4_sf3p";
				magCap = 30;
				fireModeTag = 1;
			}
			case ID_AWM_338 -> {
				ammoId = (byte) AMMO_ID_338_FMJ;
				defaultMag = "mag_awm_5";
				defaultOptic = "optic_pm2_8x";
				defaultMuzzle = "muzzle_awm_brake";
				magCap = 5;
			}
			case ID_SVDS -> {
				ammoId = (byte) AMMO_ID_762X54_LPS;
				defaultMag = "mag_svds_10";
				defaultOptic = "optic_pso1_4x";
				defaultMuzzle = "muzzle_svds_flash";
				magCap = 10;
			}
			case ID_GLOCK17 -> {
				ammoId = (byte) AMMO_ID_9X19_PST;
				defaultMag = "mag_glock_17";
				magCap = 17;
			}
			case ID_DEAGLE_50 -> {
				ammoId = (byte) AMMO_ID_50AE_JHP;
				defaultMag = "mag_deagle_7";
				magCap = 7;
			}
			case ID_S0_NOCTURNE, ID_S0_TAIGA, ID_S0_RIFT -> {
				ammoId = (byte) AMMO_ID_12G_BUCK;
				defaultMag = "mag_shotgun_tube_8";
				magCap = 8;
			}
			case ID_S0_STORM -> {
				ammoId = (byte) AMMO_ID_12G_BUCK;
				defaultMag = "mag_saiga12_8";
				magCap = 8;
			}
			case ID_S0_CINDER, ID_S0_DUNE -> {
				ammoId = (byte) AMMO_ID_556_M855A1;
				defaultMag = "mag_pmag_30";
				magCap = 30;
				fireModeTag = 1;
			}
			case ID_S0_SLATE, ID_S0_EMBER -> {
				ammoId = (byte) AMMO_ID_545_PP;
				defaultMag = "mag_ak12_30";
				magCap = 30;
				fireModeTag = 1;
			}
			case ID_S0_PKM -> {
				ammoId = (byte) AMMO_ID_762X54_LPS;
				defaultMag = "mag_pkm_100";
				magCap = 100;
				fireModeTag = 1;
			}
			case ID_S0_M249 -> {
				ammoId = (byte) AMMO_ID_556_M855A1;
				defaultMag = "mag_m249_100";
				magCap = 100;
				fireModeTag = 1;
			}
			case ID_S0_M240B -> {
				ammoId = (byte) AMMO_ID_762X51_FMJ;
				defaultMag = "mag_m240b_100";
				magCap = 100;
				fireModeTag = 1;
			}
			case ID_S0_RPK74 -> {
				ammoId = (byte) AMMO_ID_545_PP;
				defaultMag = "mag_rpk74_45";
				magCap = 45;
				fireModeTag = 1;
			}
			case ID_S0_SV98 -> {
				ammoId = (byte) AMMO_ID_762X54_LPS;
				defaultMag = "mag_sv98_10";
				magCap = 10;
				fireModeTag = 0;
				defaultOptic = "optic_pm2_8x";
			}
			case ID_S0_M24 -> {
				ammoId = (byte) AMMO_ID_762X51_FMJ;
				defaultMag = "mag_m24_5";
				magCap = 5;
				fireModeTag = 0;
				defaultOptic = "optic_pm2_8x";
			}
			case ID_S0_M82 -> {
				ammoId = (byte) AMMO_ID_127X99_FMJ;
				defaultMag = "mag_m82_10";
				magCap = 10;
				fireModeTag = 0;
				defaultOptic = "optic_pm2_8x";
			}
			case ID_S0_OCHRE -> {
				ammoId = (byte) AMMO_ID_762X54_LPS;
				defaultMag = "mag_svds_10";
				magCap = 10;
				fireModeTag = 1;
			}
			default -> {
				ammoId = (byte) AMMO_ID_545_PP;
				defaultMag = "mag_ak12_30";
				defaultMuzzle = "muzzle_ak12_brake";
				magCap = 30;
				fireModeTag = 1;
			}
		}
		byte[] rounds = new byte[magCap];
		Arrays.fill(rounds, ammoId);
		int ordinal = Math.max(0, CREATIVE_WEAPON_IDS.indexOf(canonicalId));

		CompoundTag tag = new CompoundTag();
		tag.putString(ITEM_TAG_KEY, canonicalId);
		tag.putLong(NBT_NONCE_KEY, CREATIVE_NONCE_BASE + 1L + ordinal);
		tag.putByte(NBT_CHAMBER_KEY, ammoId);
		tag.putByte(NBT_FIRE_MODE_KEY, fireModeTag);
		tag.putByte(NBT_TAC_MODE_KEY, (byte) 0);
		tag.putBoolean(NBT_BOLT_OPEN_KEY, false);
		tag.putString(NBT_MAG_ID_KEY, defaultMag);
		tag.putByteArray(NBT_MAG_ROUNDS_KEY, rounds);
		tag.putString(NBT_ATT_OPTIC_KEY, defaultOptic);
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
		int capacity = switch (canonicalId) {
			case "mag_ak_6l31_60", "mag_surefire_60" -> 60;
			case "mag_pkm_100" -> 100;
			case "mag_m249_100" -> 100;
			case "mag_m240b_100" -> 100;
			case "mag_rpk74_45" -> 45;
			case "mag_sv98_10" -> 10;
			case "mag_m24_5" -> 5;
			case "mag_m82_10" -> 10;
			case "mag_awm_5" -> 5;
			case "mag_svds_10" -> 10;
			case "mag_glock_17" -> 17;
			case "mag_deagle_7" -> 7;
			case "mag_shotgun_tube_8", "mag_saiga12_8" -> 8;
			default -> 30;
		};
		byte ammoId = (byte) switch (canonicalId) {
			case "mag_pmag_30", "mag_surefire_60" -> AMMO_ID_556_M855A1;
			case "mag_pkm_100" -> AMMO_ID_762X54_LPS;
			case "mag_m249_100" -> AMMO_ID_556_M855A1;
			case "mag_m240b_100" -> AMMO_ID_762X51_FMJ;
			case "mag_rpk74_45" -> AMMO_ID_545_PP;
			case "mag_sv98_10" -> AMMO_ID_762X54_LPS;
			case "mag_m24_5" -> AMMO_ID_762X51_FMJ;
			case "mag_m82_10" -> AMMO_ID_127X99_FMJ;
			case "mag_awm_5" -> AMMO_ID_338_FMJ;
			case "mag_svds_10" -> AMMO_ID_762X54_LPS;
			case "mag_glock_17" -> AMMO_ID_9X19_PST;
			case "mag_deagle_7" -> AMMO_ID_50AE_JHP;
			case "mag_shotgun_tube_8", "mag_saiga12_8" -> AMMO_ID_12G_BUCK;
			default -> AMMO_ID_545_PP;
		};
		byte[] rounds = new byte[capacity];
		Arrays.fill(rounds, ammoId);
		int ordinal = Math.max(0, CREATIVE_MAGAZINE_IDS.indexOf(canonicalId));

		CompoundTag tag = new CompoundTag();
		tag.putString(ITEM_TAG_KEY, canonicalId);
		tag.putLong(NBT_NONCE_KEY, CREATIVE_NONCE_BASE + 100L + ordinal);
		tag.putByteArray(NBT_MAG_ROUNDS_KEY, rounds);

		ItemStack stack = new ItemStack(proxyVanillaItem(canonicalId), 1);
		stack.set(DataComponents.CUSTOM_DATA, CustomData.of(tag));
		stack.set(DataComponents.MAX_STACK_SIZE, 1);
		stack.set(DataComponents.ITEM_MODEL, Identifier.fromNamespaceAndPath(Sector0ClientMod.MOD_ID, canonicalId));
		stack.set(DataComponents.ITEM_NAME, Component.translatable("item." + Sector0ClientMod.MOD_ID + "." + canonicalId));
		return stack;
	}

	/**
	 * Builds a full Creative ammo-pack {@link ItemStack} for any {@code ammoId} ({@code 1..17}).
	 */
	public static ItemStack createAmmoBoxItemStack(int ammoId) {
		int safeAmmo = (ammoId >= AMMO_ID_545_PP && ammoId <= AMMO_ID_127X99_FMJ) ? ammoId : AMMO_ID_545_PP;
		String boxId = ammoBoxIdForAmmo(safeAmmo);
		int packCap = (ID_AMMO_BOX_338.equals(boxId) || ID_AMMO_BOX_762X54.equals(boxId)
			|| ID_AMMO_BOX_50AE.equals(boxId) || ID_AMMO_BOX_12G.equals(boxId)
			|| ID_AMMO_BOX_762X51.equals(boxId) || ID_AMMO_BOX_127X99.equals(boxId))
			? 20
			: 30;

		CompoundTag tag = new CompoundTag();
		tag.putString(ITEM_TAG_KEY, boxId);
		tag.putLong(NBT_NONCE_KEY, CREATIVE_NONCE_BASE + 200L + safeAmmo);
		tag.putByte(NBT_AMMO_ID_KEY, (byte) safeAmmo);
		tag.putByte(NBT_AMMO_COUNT_KEY, (byte) packCap);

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
		tag.putLong(NBT_NONCE_KEY, CREATIVE_NONCE_BASE + 300L + ordinal);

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
			return defaultAmmoIdForBox(resolveHeldItemId(stack).orElse(""));
		}
		CompoundTag tag = data.copyTag();
		int v = tag.getIntOr(NBT_AMMO_ID_KEY, 0);
		if (v <= 0) {
			v = Byte.toUnsignedInt(tag.getByteOr(NBT_AMMO_ID_KEY, (byte) 0));
		}
		if (v <= 0) {
			return defaultAmmoIdForBox(resolveHeldItemId(stack).orElse(""));
		}
		return v;
	}

	private static int defaultAmmoIdForBox(String boxId) {
		return switch (boxId) {
			case ID_AMMO_BOX_545 -> AMMO_ID_545_PP;
			case ID_AMMO_BOX_556 -> AMMO_ID_556_M855A1;
			case ID_AMMO_BOX_338 -> AMMO_ID_338_FMJ;
			case ID_AMMO_BOX_762X54 -> AMMO_ID_762X54_LPS;
			case ID_AMMO_BOX_9X19 -> AMMO_ID_9X19_PST;
			case ID_AMMO_BOX_50AE -> AMMO_ID_50AE_JHP;
			case ID_AMMO_BOX_762X51 -> AMMO_ID_762X51_FMJ;
			case ID_AMMO_BOX_127X99 -> AMMO_ID_127X99_FMJ;
			case ID_AMMO_BOX_12G -> AMMO_ID_12G_BUCK;
			default -> 0;
		};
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
			case ID_AWM_338 -> "AI AWM (.338 LM)";
			case ID_SVDS -> "СВДС (7.62×54R)";
			case ID_GLOCK17 -> "Glock 17 Gen5";
			case ID_DEAGLE_50 -> "Desert Eagle (.50 AE)";
			case ID_S0_NOCTURNE -> "Benelli M4 · Ноктюрн";
			case ID_S0_TAIGA -> "МР-155 · Тайга";
			case ID_S0_RIFT -> "Mossberg 590 · Разлом";
			case ID_S0_STORM -> "Сайга-12К · Шторм";
			case ID_S0_CINDER -> "MK18 · Искра";
			case ID_S0_SLATE -> "MK47 · Сланец";
			case ID_S0_EMBER -> "AK-74 · Янтарь";
			case ID_S0_DUNE -> "XM7 · Бархан";
			case ID_S0_OCHRE -> "SCAR-H · Охра";
			case "optic_1p87" -> "1П87 (Валдай)";
			case "optic_eotech_exps3" -> "EOTech EXPS3-0";
			case "optic_1p78_kashtan" -> "1П78-1 «Каштан» 2.8×";
			case "optic_acog_ta31" -> "ACOG TA31F 4×";
			case "optic_pm2_8x" -> "S&B PM II 8×";
			case "optic_pso1_4x" -> "ПСО-1М2 4×";
			case "muzzle_ak12_brake" -> "ДТК АК-12";
			case "muzzle_ak12_suppressor" -> "Глушитель ТГП-А";
			case "muzzle_m4_sf3p" -> "SureFire SF3P";
			case "muzzle_socom556_rc2" -> "SOCOM556-RC2";
			case "muzzle_awm_brake" -> "ДТК AWM .338";
			case "muzzle_awm_suppressor" -> "Глушитель AWM .338";
			case "muzzle_svds_flash" -> "Пламегаситель СВДС";
			case "muzzle_pistol_9mm_supp" -> "Глушитель 9×19";
			case "grip_rk1_vert" -> "Зенитка РК-1";
			case "grip_afg2_angled" -> "Magpul AFG-2";
			case "tac_perst4" -> "ЛЦУ «Перст-4»";
			case "tac_peq15" -> "AN/PEQ-15";
			case "tac_klesh2ps" -> "Фонарь «Клещ-2ПС»";
			case "mag_ak12_30" -> "Магазин АК-12 (30)";
			case "mag_ak_6l31_60" -> "Магазин 6Л31 (60)";
			case "mag_pmag_30" -> "PMAG Gen M3 (30)";
			case "mag_surefire_60" -> "SureFire MAG5 (60)";
			case "mag_awm_5" -> "Магазин AWM (5)";
			case "mag_svds_10" -> "Магазин СВДС (10)";
			case "mag_glock_17" -> "Магазин Glock 17 (17)";
			case "mag_deagle_7" -> "Магазин Desert Eagle (7)";
			case "mag_shotgun_tube_8" -> "Подствольный магазин 12/70 (8)";
			case ID_S0_PKM -> "ПКМ";
			case "mag_pkm_100" -> "Короб ПКМ (100)";
			case ID_S0_M249 -> "M249";
			case "mag_m249_100" -> "Короб M249 (100)";
			case ID_S0_M240B -> "M240B";
			case "mag_m240b_100" -> "Короб M240B (100)";
			case ID_S0_RPK74 -> "РПК-74";
			case "mag_rpk74_45" -> "Магазин РПК-74 (45)";
			case ID_S0_SV98 -> "СВ-98";
			case "mag_sv98_10" -> "Магазин СВ-98 (10)";
			case ID_S0_M24 -> "M24";
			case "mag_m24_5" -> "Внутренний магазин M24 (5)";
			case ID_S0_M82 -> "Barrett M82";
			case "mag_m82_10" -> "Магазин Barrett M82 (10)";
			case ID_AMMO_BOX_762X51 -> "Пачка 7.62x51 FMJ (20)";
			case ID_AMMO_BOX_127X99 -> "Пачка 12.7x99 FMJ (20)";
			case "mag_saiga12_8" -> "Магазин Сайга-12 (8)";
			case ID_AMMO_BOX_545 -> "Пачка 5.45×39";
			case ID_AMMO_BOX_556 -> "Пачка 5.56×45";
			case ID_AMMO_BOX_338 -> "Пачка .338 LM";
			case ID_AMMO_BOX_762X54 -> "Пачка 7.62×54R";
			case ID_AMMO_BOX_9X19 -> "Пачка 9×19";
			case ID_AMMO_BOX_50AE -> "Пачка .50 AE";
			case ID_AMMO_BOX_12G -> "Пачка 12/70";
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
			case 8 -> ".338 FMJ";
			case 9 -> ".338 AP";
			case 10 -> "7.62×54R ЛПС";
			case 11 -> "7.62×54R СНБ";
			case 12 -> "9×19 Пст";
			case 13 -> "9×19 AP 6.3";
			case 14 -> ".50 AE JHP";
			case 15 -> ".50 AE FMJ";
			case 16 -> "12/70 Картечь";
			case 17 -> "12/70 Пуля";
			case 18 -> "7.62x51 FMJ";
			case 19 -> "12.7x99 FMJ";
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
		String assetId = switch (id) {
			case "mag_shotgun_tube_8" -> "mag_svds_10";
			case "mag_saiga12_8" -> "mag_ak12_30";
			default -> id;
		};
		String base = "/assets/" + Sector0ClientMod.MOD_ID + "/weapon_models/attachments/" + assetId + "/" + assetId;
		GeoModel geo = GeoModelLoader.parse(readUtf8Required(base + ".geo.json"));
		GeoAnimationSet anims = readUtf8Optional(base + ".animation.json")
			.map(GeoAnimationSet::parse)
			.orElse(GeoAnimationSet.EMPTY);
		Identifier tex = Identifier.fromNamespaceAndPath(
			Sector0ClientMod.MOD_ID,
			"weapon_models/attachments/" + assetId + "/" + assetId + ".png"
		);
		Identifier glassTex = resourceExists(base + "_glass.png")
			? Identifier.fromNamespaceAndPath(
				Sector0ClientMod.MOD_ID,
				"weapon_models/attachments/" + assetId + "/" + assetId + "_glass.png"
			)
			: null;
		return new WeaponModelAssets(id, geo, tex, glassTex, catalog().unitsPerMeter(), anims, null);
	}

	private WeaponModelAssets loadAmmo(String id) {
		String assetId = switch (id) {
			case ID_AMMO_BOX_12G, ID_AMMO_BOX_762X51 -> ID_AMMO_BOX_762X54;
			case ID_AMMO_BOX_127X99 -> ID_AMMO_BOX_338;
			default -> id;
		};
		String base = "/assets/" + Sector0ClientMod.MOD_ID + "/weapon_models/ammo/" + assetId + "/" + assetId;
		GeoModel geo = GeoModelLoader.parse(readUtf8Required(base + ".geo.json"));
		GeoAnimationSet anims = readUtf8Optional(base + ".animation.json")
			.map(GeoAnimationSet::parse)
			.orElse(GeoAnimationSet.EMPTY);
		Identifier tex = Identifier.fromNamespaceAndPath(
			Sector0ClientMod.MOD_ID,
			"weapon_models/ammo/" + assetId + "/" + assetId + ".png"
		);
		return new WeaponModelAssets(id, geo, tex, null, catalog().unitsPerMeter(), anims, null);
	}

	public static int defaultAmmoIdForAmmoBox(String boxId) {
		if (boxId == null) {
			return AMMO_ID_545_PP;
		}
		return switch (boxId) {
			case ID_AMMO_BOX_556 -> AMMO_ID_556_M855A1;
			case ID_AMMO_BOX_338 -> AMMO_ID_338_FMJ;
			case ID_AMMO_BOX_762X54 -> AMMO_ID_762X54_LPS;
			case ID_AMMO_BOX_9X19 -> AMMO_ID_9X19_PST;
			case ID_AMMO_BOX_50AE -> AMMO_ID_50AE_JHP;
			case ID_AMMO_BOX_762X51 -> AMMO_ID_762X51_FMJ;
			case ID_AMMO_BOX_127X99 -> AMMO_ID_127X99_FMJ;
			case ID_AMMO_BOX_12G -> AMMO_ID_12G_BUCK;
			default -> AMMO_ID_545_PP;
		};
	}

	public static String ammoBoxIdForWeaponOrMag(String itemId) {
		if (itemId == null) {
			return ID_AMMO_BOX_545;
		}
		if (AMMO_BOX_IDS.contains(itemId)) {
			return itemId;
		}
		if (ID_S0_PKM.equals(itemId) || "mag_pkm_100".equals(itemId)) {
			return ID_AMMO_BOX_762X54;
		}
		if (ID_S0_M249.equals(itemId) || "mag_m249_100".equals(itemId)) {
			return ID_AMMO_BOX_556;
		}
		if (ID_S0_M240B.equals(itemId) || "mag_m240b_100".equals(itemId)) {
			return ID_AMMO_BOX_762X51;
		}
		if (ID_S0_RPK74.equals(itemId) || "mag_rpk74_45".equals(itemId)) {
			return ID_AMMO_BOX_545;
		}
		if (ID_S0_SV98.equals(itemId) || "mag_sv98_10".equals(itemId)) {
			return ID_AMMO_BOX_762X54;
		}
		if (ID_S0_M24.equals(itemId) || "mag_m24_5".equals(itemId)) {
			return ID_AMMO_BOX_762X51;
		}
		if (ID_S0_M82.equals(itemId) || "mag_m82_10".equals(itemId)) {
			return ID_AMMO_BOX_127X99;
		}
		if (itemId.contains("12g") || itemId.contains("shotgun") || itemId.contains("saiga")
			|| ID_S0_NOCTURNE.equals(itemId) || ID_S0_TAIGA.equals(itemId)
			|| ID_S0_RIFT.equals(itemId) || ID_S0_STORM.equals(itemId)) {
			return ID_AMMO_BOX_12G;
		}
		if (itemId.contains("556") || itemId.contains("pmag") || itemId.contains("surefire")
			|| ID_M4A1_BLOCK2.equals(itemId) || ID_S0_CINDER.equals(itemId) || ID_S0_DUNE.equals(itemId)) {
			return ID_AMMO_BOX_556;
		}
		if (itemId.contains("338") || itemId.contains("awm")) {
			return ID_AMMO_BOX_338;
		}
		if (itemId.contains("762x54") || itemId.contains("svds") || ID_S0_OCHRE.equals(itemId)) {
			return ID_AMMO_BOX_762X54;
		}
		if (itemId.contains("9x19") || itemId.contains("glock")) {
			return ID_AMMO_BOX_9X19;
		}
		if (itemId.contains("50ae") || itemId.contains("deagle")) {
			return ID_AMMO_BOX_50AE;
		}
		return ID_AMMO_BOX_545;
	}

	public static String defaultMagIdForAmmoBox(String itemId) {
		if (itemId != null && MAGAZINE_IDS.contains(itemId)) {
			return itemId;
		}
		if (ID_S0_PKM.equals(itemId)) {
			return "mag_pkm_100";
		}
		if (ID_S0_M249.equals(itemId)) {
			return "mag_m249_100";
		}
		if (ID_S0_M240B.equals(itemId)) {
			return "mag_m240b_100";
		}
		if (ID_S0_RPK74.equals(itemId)) {
			return "mag_rpk74_45";
		}
		if (ID_S0_SV98.equals(itemId)) {
			return "mag_sv98_10";
		}
		if (ID_S0_M24.equals(itemId)) {
			return "mag_m24_5";
		}
		if (ID_S0_M82.equals(itemId)) {
			return "mag_m82_10";
		}
		return switch (ammoBoxIdForWeaponOrMag(itemId)) {
			case ID_AMMO_BOX_556 -> "mag_pmag_30";
			case ID_AMMO_BOX_338 -> "mag_awm_5";
			case ID_AMMO_BOX_762X54 -> "mag_svds_10";
			case ID_AMMO_BOX_9X19 -> "mag_glock_17";
			case ID_AMMO_BOX_50AE -> "mag_deagle_7";
			case ID_AMMO_BOX_762X51 -> "mag_m240b_100";
			case ID_AMMO_BOX_127X99 -> "mag_m82_10";
			case ID_AMMO_BOX_12G -> "mag_shotgun_tube_8";
			default -> "mag_ak12_30";
		};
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

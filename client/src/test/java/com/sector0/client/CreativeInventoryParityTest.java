package com.sector0.client;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.weapon.WeaponAssetRegistry;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.HashSet;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Set;
import net.minecraft.SharedConstants;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.resources.Identifier;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.component.CustomData;
import net.minecraft.world.item.equipment.Equippable;
import org.junit.jupiter.api.BeforeAll;
import org.junit.jupiter.api.Test;

import static org.junit.jupiter.api.Assertions.*;

/**
 * Enforces the AGENTS.md Creative Inventory Contract: every non-vehicle Sector-0 item
 * (equipment, UAVs, grenades, firearms, magazines, ammo packs, attachments, medical gear,
 * provisions) MUST appear in its CreativeModeTab with matching server-compatible NBT,
 * item/model definitions, icon textures, and EN/RU translations.
 */
class CreativeInventoryParityTest {
	@BeforeAll
	static void bootstrapMinecraftRegistries() {
		SharedConstants.tryDetectVersion();
		Bootstrap.bootStrap();
		// Unit tests run without a datapack, so bind default item components directly.
		BuiltInRegistries.ITEM.listElements().forEach(holder -> {
			if (!holder.areComponentsBound()) {
				holder.bindComponents(DataComponents.COMMON_ITEM_COMPONENTS);
			}
		});
	}

	@Test
	void everyNonVehicleItemIsInCreativeTabsWithAssetsAndTranslations() throws IOException {
		JsonObject enUs = loadJson("/assets/sector0/lang/en_us.json");
		JsonObject ruRu = loadJson("/assets/sector0/lang/ru_ru.json");

		for (String tabKey : List.of("itemGroup.sector0.equipment", "itemGroup.sector0.weapons", "itemGroup.sector0.medical")) {
			assertHasNonBlank(enUs, tabKey, "en_us.json");
			assertHasNonBlank(ruRu, tabKey, "ru_ru.json");
		}

		// 1) Equipment, radio/EW, UAVs, launchers, warheads, grenades & Block 5 tactical gear (31 items)
		Set<String> equipCreative = new LinkedHashSet<>(EquipmentAssetRegistry.CREATIVE_EQUIPMENT_ITEM_IDS);
		assertEquals(EquipmentAssetRegistry.allSector0EquipmentIds(), equipCreative,
			"Creative equipment tab must cover every Sector-0 equipment/UAV/grenade/gear item");
		assertEquals(31, equipCreative.size());
		assertTrue(equipCreative.contains(EquipmentAssetRegistry.ID_SHAHED_136), "Missing shahed_136 in creative equipment tab");
		assertTrue(equipCreative.contains(EquipmentAssetRegistry.ID_LANCET_3), "Missing lancet_3 in creative equipment tab");
		for (String gearId : EquipmentAssetRegistry.GEAR_ITEM_IDS) {
			assertTrue(equipCreative.contains(gearId), "Missing Block 5 gear item in creative equipment tab: " + gearId);
		}
		for (String id : equipCreative) {
			verifyItemAssetsAndTranslations(id, "item.sector0." + id, enUs, ruRu);
			ItemStack stack = EquipmentAssetRegistry.createEquipmentItemStack(id);
			assertFalse(stack.isEmpty(), "Empty stack for " + id);
			assertEquals(id, EquipmentAssetRegistry.resolveHeldItemId(stack).orElse(null));
			assertEquals(EquipmentAssetRegistry.maxStackSize(id), stack.get(DataComponents.MAX_STACK_SIZE));
			assertEquals(Identifier.fromNamespaceAndPath("sector0", id), stack.get(DataComponents.ITEM_MODEL));
			if (EquipmentAssetRegistry.ID_SHAHED_136.equals(id)) {
				assertEquals(net.minecraft.world.item.Items.PHANTOM_MEMBRANE, stack.getItem());
			} else if (EquipmentAssetRegistry.ID_LANCET_3.equals(id)) {
				assertEquals(net.minecraft.world.item.Items.FEATHER, stack.getItem());
			}
			if (EquipmentAssetRegistry.ID_FPV_GOGGLES.equals(id)) {
				Equippable eq = stack.get(DataComponents.EQUIPPABLE);
				assertNotNull(eq, "fpv_goggles must carry head EQUIPPABLE component");
				assertEquals(EquipmentSlot.HEAD, eq.slot());
			} else if (EquipmentAssetRegistry.isGearItemId(id)) {
				assertNull(stack.get(DataComponents.EQUIPPABLE),
					"Block 5 gear must NOT have vanilla EQUIPPABLE component (must use timed 0x37 action): " + id);
			}
		}

		// 2) Medical & provisions (16 items)
		Set<String> medExpected = new HashSet<>();
		medExpected.addAll(MedicalAssetRegistry.MEDICAL_IDS);
		medExpected.addAll(MedicalAssetRegistry.PROVISION_IDS);
		Set<String> medCreative = new LinkedHashSet<>(MedicalAssetRegistry.CREATIVE_MEDICAL_ITEM_IDS);
		assertEquals(medExpected, medCreative,
			"Creative medical tab must cover every Sector-0 medical and provision item");
		assertEquals(16, medCreative.size());
		for (String id : medCreative) {
			verifyItemAssetsAndTranslations(id, "item.sector0." + id, enUs, ruRu);
			ItemStack stack = MedicalAssetRegistry.createMedicalOrProvisionItemStack(id);
			assertFalse(stack.isEmpty(), "Empty medical stack for " + id);
			assertEquals(id, EquipmentAssetRegistry.resolveHeldItemId(stack).orElse(null));
			int expectedCharges = MedicalAssetRegistry.defaultInitialCharges(id);
			assertTrue(expectedCharges > 0, "Expected positive default charges for " + id);
			assertEquals(expectedCharges, MedicalAssetRegistry.readCharges(stack));
			assertEquals(expectedCharges, MedicalAssetRegistry.readMaxCharges(stack));
			assertEquals(MedicalAssetRegistry.maxStackSize(id), stack.get(DataComponents.MAX_STACK_SIZE));
			assertEquals(Identifier.fromNamespaceAndPath("sector0", id), stack.get(DataComponents.ITEM_MODEL));
			if (MedicalAssetRegistry.isBlisterItem(id)) {
				CompoundTag tag = stack.get(DataComponents.CUSTOM_DATA).copyTag();
				assertEquals(MedicalAssetRegistry.defaultBlisterMask(id),
					tag.getByteOr(MedicalAssetRegistry.NBT_BLISTER_MASK_KEY, (byte) 0));
			}
		}

		// 3) Firearms, magazines, ammo packs and attachments
		Set<String> weaponIdsSeen = new HashSet<>();
		Set<Long> noncesSeen = new HashSet<>();

		for (String weaponId : WeaponAssetRegistry.CREATIVE_WEAPON_IDS) {
			weaponIdsSeen.add(weaponId);
			verifyItemAssetsAndTranslations(weaponId, "item.sector0." + weaponId, enUs, ruRu);
			ItemStack stack = WeaponAssetRegistry.createWeaponItemStack(weaponId);
			assertEquals(weaponId, WeaponAssetRegistry.resolveHeldWeaponId(stack).orElse(null));
			CompoundTag tag = requireCustomData(stack);
			long nonce = tag.getLongOr(WeaponAssetRegistry.NBT_NONCE_KEY, 0L);
			assertTrue(nonce != 0L && noncesSeen.add(nonce), "Unique non-zero nonce required for " + weaponId);
			assertTrue(tag.getByteOr(WeaponAssetRegistry.NBT_CHAMBER_KEY, (byte) 0) > 0, "Chambered round expected for " + weaponId);
			int expectedWeaponMag = switch (weaponId) {
				case WeaponAssetRegistry.ID_S0_PKM -> 100;
				case WeaponAssetRegistry.ID_S0_M249 -> 100;
				case WeaponAssetRegistry.ID_S0_M240B -> 100;
				case WeaponAssetRegistry.ID_S0_RPK74 -> 45;
				case WeaponAssetRegistry.ID_S0_SV98 -> 10;
				case WeaponAssetRegistry.ID_S0_M24 -> 5;
				case WeaponAssetRegistry.ID_S0_M82 -> 10;
				case WeaponAssetRegistry.ID_AWM_338 -> 5;
				case WeaponAssetRegistry.ID_SVDS, WeaponAssetRegistry.ID_S0_OCHRE -> 10;
				case WeaponAssetRegistry.ID_GLOCK17 -> 17;
				case WeaponAssetRegistry.ID_DEAGLE_50 -> 7;
				case WeaponAssetRegistry.ID_S0_NOCTURNE, WeaponAssetRegistry.ID_S0_TAIGA,
					WeaponAssetRegistry.ID_S0_RIFT, WeaponAssetRegistry.ID_S0_STORM -> 8;
				default -> 30;
			};
			assertEquals(expectedWeaponMag, WeaponAssetRegistry.readMagRounds(stack).length, "Full default mag expected on " + weaponId);
		}

		for (String magId : WeaponAssetRegistry.CREATIVE_MAGAZINE_IDS) {
			weaponIdsSeen.add(magId);
			verifyItemAssetsAndTranslations(magId, "item.sector0." + magId, enUs, ruRu);
			ItemStack stack = WeaponAssetRegistry.createMagazineItemStack(magId);
			assertEquals(magId, WeaponAssetRegistry.resolveHeldItemId(stack).orElse(null));
			CompoundTag tag = requireCustomData(stack);
			long nonce = tag.getLongOr(WeaponAssetRegistry.NBT_NONCE_KEY, 0L);
			assertTrue(nonce != 0L && noncesSeen.add(nonce), "Unique non-zero nonce required for " + magId);
			int expectedCap = switch (magId) {
				case "mag_pkm_100" -> 100;
				case "mag_m249_100" -> 100;
				case "mag_m240b_100" -> 100;
				case "mag_rpk74_45" -> 45;
				case "mag_sv98_10" -> 10;
				case "mag_m24_5" -> 5;
				case "mag_m82_10" -> 10;
				case "mag_ak_6l31_60", "mag_surefire_60" -> 60;
				case "mag_awm_5" -> 5;
				case "mag_svds_10" -> 10;
				case "mag_glock_17" -> 17;
				case "mag_deagle_7" -> 7;
				case "mag_shotgun_tube_8", "mag_saiga12_8" -> 8;
				default -> 30;
			};
			assertEquals(expectedCap, WeaponAssetRegistry.readMagRounds(stack).length, "Full magazine expected for " + magId);
		}

		for (int ammoId : WeaponAssetRegistry.CREATIVE_AMMO_IDS) {
			String boxId = WeaponAssetRegistry.ammoBoxIdForAmmo(ammoId);
			weaponIdsSeen.add(boxId);
			verifyItemAssetsAndTranslations(boxId, WeaponAssetRegistry.ammoTranslationKey(ammoId), enUs, ruRu);
			ItemStack stack = WeaponAssetRegistry.createAmmoBoxItemStack(ammoId);
			assertEquals(boxId, WeaponAssetRegistry.resolveHeldItemId(stack).orElse(null));
			CompoundTag tag = requireCustomData(stack);
			long nonce = tag.getLongOr(WeaponAssetRegistry.NBT_NONCE_KEY, 0L);
			assertTrue(nonce != 0L && noncesSeen.add(nonce), "Unique non-zero nonce required for ammo " + ammoId);
			assertEquals(ammoId, WeaponAssetRegistry.readAmmoBoxAmmoId(stack));
			int expectedBoxCap = (WeaponAssetRegistry.ID_AMMO_BOX_338.equals(boxId)
				|| WeaponAssetRegistry.ID_AMMO_BOX_762X54.equals(boxId)
				|| WeaponAssetRegistry.ID_AMMO_BOX_50AE.equals(boxId)
				|| WeaponAssetRegistry.ID_AMMO_BOX_12G.equals(boxId)
				|| WeaponAssetRegistry.ID_AMMO_BOX_762X51.equals(boxId)
				|| WeaponAssetRegistry.ID_AMMO_BOX_127X99.equals(boxId)) ? 20 : 30;
			assertEquals(expectedBoxCap, WeaponAssetRegistry.readAmmoBoxCount(stack));
		}

		for (String attachId : WeaponAssetRegistry.CREATIVE_ATTACHMENT_IDS) {
			weaponIdsSeen.add(attachId);
			verifyItemAssetsAndTranslations(attachId, "item.sector0." + attachId, enUs, ruRu);
			ItemStack stack = WeaponAssetRegistry.createAttachmentItemStack(attachId);
			assertEquals(attachId, WeaponAssetRegistry.resolveHeldItemId(stack).orElse(null));
			CompoundTag tag = requireCustomData(stack);
			long nonce = tag.getLongOr(WeaponAssetRegistry.NBT_NONCE_KEY, 0L);
			assertTrue(nonce != 0L && noncesSeen.add(nonce), "Unique non-zero nonce required for " + attachId);
		}

		Set<String> allWeaponExpected = new HashSet<>();
		allWeaponExpected.addAll(WeaponAssetRegistry.WEAPON_IDS);
		allWeaponExpected.addAll(WeaponAssetRegistry.ATTACHMENT_IDS);
		allWeaponExpected.addAll(WeaponAssetRegistry.AMMO_BOX_IDS);
		assertEquals(allWeaponExpected, weaponIdsSeen,
			"Creative weapons tab must cover every firearm, magazine, ammo pack, and attachment");
		assertEquals(67, weaponIdsSeen.size());
	}

	private static CompoundTag requireCustomData(ItemStack stack) {
		CustomData data = stack.get(DataComponents.CUSTOM_DATA);
		assertNotNull(data, "CUSTOM_DATA component missing");
		return data.copyTag();
	}

	private static void verifyItemAssetsAndTranslations(
		String itemId,
		String translationKey,
		JsonObject enUs,
		JsonObject ruRu
	) throws IOException {
		assertHasNonBlank(enUs, translationKey, "en_us.json");
		assertHasNonBlank(ruRu, translationKey, "ru_ru.json");

		JsonObject itemDef = loadJson("/assets/sector0/items/" + itemId + ".json");
		assertTrue(itemDef.has("model"), "items/" + itemId + ".json missing model");

		JsonObject modelDef = loadJson("/assets/sector0/models/item/" + itemId + ".json");
		if (modelDef.has("textures") && modelDef.getAsJsonObject("textures").has("layer0")) {
			String layer0 = modelDef.getAsJsonObject("textures").get("layer0").getAsString();
			assertTrue(layer0.startsWith("sector0:"), "Unexpected texture namespace: " + layer0);
			String relTex = "/assets/sector0/textures/" + layer0.substring("sector0:".length()) + ".png";
			try (InputStream in = CreativeInventoryParityTest.class.getResourceAsStream(relTex)) {
				assertNotNull(in, "Missing item icon texture: " + relTex);
				assertTrue(in.readAllBytes().length > 64, "Item icon texture looks empty: " + relTex);
			}
		}
	}

	private static void assertHasNonBlank(JsonObject obj, String key, String file) {
		assertTrue(obj.has(key) && !obj.get(key).getAsString().isBlank(),
			file + " missing non-blank translation for " + key);
	}

	private static JsonObject loadJson(String resourcePath) throws IOException {
		try (InputStream in = CreativeInventoryParityTest.class.getResourceAsStream(resourcePath)) {
			assertNotNull(in, "Missing resource: " + resourcePath);
			return JsonParser.parseString(new String(in.readAllBytes(), StandardCharsets.UTF_8)).getAsJsonObject();
		}
	}
}

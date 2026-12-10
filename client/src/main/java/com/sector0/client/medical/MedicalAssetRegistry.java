package com.sector0.client.medical;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.sector0.client.Sector0ClientMod;
import com.sector0.client.model.GeoModel;
import com.sector0.client.model.GeoModelLoader;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentWorldRenderer.BoneMotion;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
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
 * Thread-safe classpath registry for all 10 medical 3D models, 6 provision 3D models,
 * 6 body-dressing/shrapnel 3D overlays, Bedrock {@code .animation.json} keyframe sets,
 * and NBT medical charge inspection.
 */
public final class MedicalAssetRegistry {
	public static final String ITEM_TAG_KEY = EquipmentAssetRegistry.ITEM_TAG_KEY;
	public static final String NBT_CHARGES_KEY = "sector0_med_charges";
	public static final String NBT_MAX_CHARGES_KEY = "sector0_med_max_charges";
	public static final String NBT_BLISTER_MASK_KEY = "sector0_blister_mask";
	public static final float MEDICAL_UNITS_PER_METER = 16.0f;

	public static final String ID_FIELD_PLASTER = "field_plaster";
	public static final String ID_ASEPTIC_BANDAGE = "aseptic_bandage";
	public static final String ID_TOURNIQUET_CAT = "tourniquet_cat";
	public static final String ID_ALU_SPLINT = "alu_splint";
	public static final String ID_IFAK_MEDKIT = "ifak_medkit";
	public static final String ID_CMS_KIT = "cms_kit";
	public static final String ID_ANALGIN_BLISTER = "analgin_blister";
	public static final String ID_CHARCOAL_BLISTER = "charcoal_blister";
	public static final String ID_ADRENALINE_SYRINGE = "adrenaline_syringe";
	public static final String ID_MORPHINE_SYRINGE = "morphine_syringe";

	public static final String ID_CANTEEN_WATER = "canteen_water";
	public static final String ID_WATER_BOTTLE = "water_bottle";
	public static final String ID_MRE_RATION = "mre_ration";
	public static final String ID_TUSHONKA_CAN = "tushonka_can";
	public static final String ID_RATION_BAR = "ration_bar";
	public static final String ID_ENERGY_DRINK = "energy_drink";

	public static final String OVERLAY_SHRAPNEL = "wound_shrapnel_shard";
	public static final String OVERLAY_PLASTER = "applied_plaster";
	public static final String OVERLAY_BANDAGE = "applied_bandage_wrap";
	public static final String OVERLAY_TOURNIQUET = "applied_tourniquet";
	public static final String OVERLAY_SPLINT = "applied_splint";
	public static final String OVERLAY_TAMPONADE = "applied_tamponade_pad";

	public static final List<String> CREATIVE_MEDICAL_ITEM_IDS = List.of(
		ID_FIELD_PLASTER, ID_ASEPTIC_BANDAGE, ID_TOURNIQUET_CAT, ID_ALU_SPLINT, ID_IFAK_MEDKIT,
		ID_CMS_KIT, ID_ANALGIN_BLISTER, ID_CHARCOAL_BLISTER, ID_ADRENALINE_SYRINGE, ID_MORPHINE_SYRINGE,
		ID_CANTEEN_WATER, ID_WATER_BOTTLE, ID_MRE_RATION, ID_TUSHONKA_CAN, ID_RATION_BAR, ID_ENERGY_DRINK
	);

	public static final Set<String> MEDICAL_IDS = Set.of(
		ID_FIELD_PLASTER, ID_ASEPTIC_BANDAGE, ID_TOURNIQUET_CAT, ID_ALU_SPLINT, ID_IFAK_MEDKIT,
		ID_CMS_KIT, ID_ANALGIN_BLISTER, ID_CHARCOAL_BLISTER, ID_ADRENALINE_SYRINGE, ID_MORPHINE_SYRINGE
	);

	public static final Set<String> PROVISION_IDS = Set.of(
		ID_CANTEEN_WATER, ID_WATER_BOTTLE, ID_MRE_RATION, ID_TUSHONKA_CAN, ID_RATION_BAR, ID_ENERGY_DRINK
	);

	public static final Set<String> OVERLAY_IDS = Set.of(
		OVERLAY_SHRAPNEL, OVERLAY_PLASTER, OVERLAY_BANDAGE, OVERLAY_TOURNIQUET, OVERLAY_SPLINT, OVERLAY_TAMPONADE
	);

	private static final Pattern SAFE_ID = Pattern.compile("[a-z0-9_.-]+");

	public enum LerpMode {
		LINEAR,
		CATMULLROM,
		CUBIC_IN_OUT
	}

	public record SoundEffectCue(float timeSec, String effectId) {
		public SoundEffectCue {
			if (!Float.isFinite(timeSec) || timeSec < 0.0f) {
				timeSec = 0.0f;
			}
			effectId = effectId == null ? "" : effectId;
		}
	}

	public record Keyframe3(
		float timeSec,
		float x, float y, float z,
		float preX, float preY, float preZ,
		LerpMode lerpMode
	) {
		public Keyframe3(float timeSec, float x, float y, float z, LerpMode lerpMode) {
			this(timeSec, x, y, z, x, y, z, lerpMode);
		}

		public Keyframe3(float timeSec, float x, float y, float z) {
			this(timeSec, x, y, z, x, y, z, LerpMode.LINEAR);
		}

		public Keyframe3 {
			if (lerpMode == null) {
				lerpMode = LerpMode.LINEAR;
			}
		}
	}

	public record BoneTrack(List<Keyframe3> position, List<Keyframe3> rotationDeg, List<Keyframe3> scale) {
		public BoneTrack(List<Keyframe3> position, List<Keyframe3> rotationDeg) {
			this(position, rotationDeg, List.of());
		}

		public BoneMotion sample(float timeSec) {
			return sample(timeSec, false, 0.0f);
		}

		public BoneMotion sample(float timeSec, boolean loop, float clipLengthSec) {
			float[] pos = sampleTrack(position, timeSec, 0.0f, loop, clipLengthSec);
			float[] rot = sampleTrack(rotationDeg, timeSec, 0.0f, loop, clipLengthSec);
			float[] sc = sampleTrack(scale, timeSec, 1.0f, loop, clipLengthSec);
			return new BoneMotion(
				pos[0], pos[1], pos[2],
				(float) Math.toRadians(rot[0]),
				(float) Math.toRadians(rot[1]),
				(float) Math.toRadians(rot[2]),
				sc[0], sc[1], sc[2]
			);
		}
	}

	public record AnimationClip(
		String name,
		float lengthSec,
		boolean loop,
		boolean holdOnLastFrame,
		Map<String, BoneTrack> bones,
		List<SoundEffectCue> soundEffects
	) {
		public AnimationClip(String name, float lengthSec, boolean loop, Map<String, BoneTrack> bones) {
			this(name, lengthSec, loop, false, bones, List.of());
		}

		public AnimationClip {
			bones = bones == null ? Map.of() : Collections.unmodifiableMap(bones);
			soundEffects = soundEffects == null ? List.of() : List.copyOf(soundEffects);
		}

		public Map<String, BoneMotion> sampleAll(float timeSec) {
			float t = normalizeTime(timeSec);
			Map<String, BoneMotion> out = new LinkedHashMap<>(bones.size());
			for (var e : bones.entrySet()) {
				out.put(e.getKey(), e.getValue().sample(t, loop, lengthSec));
			}
			return out;
		}

		public BoneMotion sampleBone(String boneName, float timeSec) {
			BoneTrack track = bones.get(boneName);
			return track == null ? BoneMotion.ZERO : track.sample(normalizeTime(timeSec), loop, lengthSec);
		}

		private float normalizeTime(float timeSec) {
			float safe = Float.isFinite(timeSec) ? Math.max(0.0f, timeSec) : 0.0f;
			if (lengthSec <= 1e-4f) {
				return 0.0f;
			}
			return loop ? (safe % lengthSec) : Math.min(safe, lengthSec);
		}
	}

	public static final class GeoAnimationSet {
		public static final GeoAnimationSet EMPTY = new GeoAnimationSet(Map.of());

		private final Map<String, AnimationClip> clips;

		private GeoAnimationSet(Map<String, AnimationClip> clips) {
			this.clips = Collections.unmodifiableMap(clips);
		}

		public Set<String> clipNames() {
			return clips.keySet();
		}

		public Optional<AnimationClip> findClip(String shortOrFullName) {
			if (shortOrFullName == null || shortOrFullName.isBlank()) {
				return Optional.empty();
			}
			AnimationClip exact = clips.get(shortOrFullName);
			if (exact != null) {
				return Optional.of(exact);
			}
			String suffix = "." + shortOrFullName;
			for (var entry : clips.entrySet()) {
				if (entry.getKey().endsWith(suffix)) {
					return Optional.of(entry.getValue());
				}
			}
			return Optional.empty();
		}

		public Map<String, BoneMotion> sampleAll(String clipName, float timeSec) {
			return findClip(clipName).map(c -> c.sampleAll(timeSec)).orElse(Map.of());
		}

		public BoneMotion sampleBone(String clipName, String boneName, float timeSec) {
			return findClip(clipName).map(c -> c.sampleBone(boneName, timeSec)).orElse(BoneMotion.ZERO);
		}

		public static GeoAnimationSet parse(String json) {
			if (json == null || json.isBlank()) {
				return EMPTY;
			}
			JsonObject root = JsonParser.parseString(json).getAsJsonObject();
			JsonObject animsObj = root.getAsJsonObject("animations");
			if (animsObj == null || animsObj.isEmpty()) {
				return EMPTY;
			}
			Map<String, AnimationClip> parsed = new LinkedHashMap<>();
			for (var entry : animsObj.entrySet()) {
				if (!entry.getValue().isJsonObject()) {
					continue;
				}
				JsonObject clipObj = entry.getValue().getAsJsonObject();
				float len = clipObj.has("animation_length") && clipObj.get("animation_length").isJsonPrimitive()
					? Math.max(0.0f, clipObj.get("animation_length").getAsFloat())
					: 1.0f;
				boolean loop = false;
				boolean holdOnLastFrame = false;
				if (clipObj.has("loop") && clipObj.get("loop").isJsonPrimitive()) {
					String loopStr = clipObj.get("loop").getAsString();
					loop = "true".equalsIgnoreCase(loopStr);
					holdOnLastFrame = "hold_on_last_frame".equalsIgnoreCase(loopStr);
				}
				Map<String, BoneTrack> boneMap = new LinkedHashMap<>();
				if (clipObj.has("bones") && clipObj.get("bones").isJsonObject()) {
					JsonObject bonesObj = clipObj.getAsJsonObject("bones");
					for (var boneEntry : bonesObj.entrySet()) {
						if (!boneEntry.getValue().isJsonObject()) {
							continue;
						}
						JsonObject bo = boneEntry.getValue().getAsJsonObject();
						List<Keyframe3> pos = parseTrack(bo.get("position"));
						List<Keyframe3> rot = parseTrack(bo.get("rotation"));
						List<Keyframe3> sc = parseTrack(bo.get("scale"));
						boneMap.put(boneEntry.getKey(), new BoneTrack(pos, rot, sc));
					}
				}
				List<SoundEffectCue> soundCues = parseSoundEffects(clipObj.get("sound_effects"));
				parsed.put(
					entry.getKey(),
					new AnimationClip(entry.getKey(), len, loop, holdOnLastFrame, boneMap, soundCues)
				);
			}
			return new GeoAnimationSet(parsed);
		}
	}

	public record MedicalModelAssets(
		String id,
		GeoModel geo,
		Identifier textureId,
		float unitsPerMeter,
		GeoAnimationSet animations
	) {
		public MedicalModelAssets {
			id = Objects.requireNonNull(id, "id");
			geo = Objects.requireNonNull(geo, "geo");
			textureId = Objects.requireNonNull(textureId, "textureId");
			animations = animations == null ? GeoAnimationSet.EMPTY : animations;
			if (!Float.isFinite(unitsPerMeter) || unitsPerMeter <= 0.0f) {
				throw new IllegalArgumentException("unitsPerMeter must be positive");
			}
		}
	}

	private final ConcurrentHashMap<String, MedicalModelAssets> medicalCache = new ConcurrentHashMap<>();
	private final ConcurrentHashMap<String, MedicalModelAssets> provisionCache = new ConcurrentHashMap<>();
	private final ConcurrentHashMap<String, MedicalModelAssets> overlayCache = new ConcurrentHashMap<>();

	public static boolean isMedicalItem(String itemId) {
		return itemId != null && MEDICAL_IDS.contains(itemId);
	}

	public static boolean isProvisionItem(String itemId) {
		return itemId != null && PROVISION_IDS.contains(itemId);
	}

	public static boolean isDrinkProvision(String itemId) {
		return ID_CANTEEN_WATER.equals(itemId)
			|| ID_WATER_BOTTLE.equals(itemId)
			|| ID_ENERGY_DRINK.equals(itemId);
	}

	public static boolean isMedicalOrProvision(String itemId) {
		return isMedicalItem(itemId) || isProvisionItem(itemId);
	}

	public static boolean isBlisterItem(String itemId) {
		return ID_ANALGIN_BLISTER.equals(itemId) || ID_CHARCOAL_BLISTER.equals(itemId);
	}

	public static boolean isSyringeItem(String itemId) {
		return ID_ADRENALINE_SYRINGE.equals(itemId) || ID_MORPHINE_SYRINGE.equals(itemId);
	}

	/**
	 * Returns {@code true} for semi-transparent glass/plastic shells rendered in a second pass after opaque interior bones.
	 */
	public static boolean isTranslucentMedicalBone(String boneName) {
		return boneName != null
			&& ("barrel_glass".equals(boneName) || "bottle_glass".equals(boneName) || boneName.startsWith("dome_"));
	}

	/**
	 * Builds shared per-cell bone overrides hiding every consumed pill cell in a blister pack
	 * ({@code pill_k} hidden, {@code dome_k} crushed to {@code scaleY = 0.42}, {@code foil_tear_k} peeled {@code 120°}).
	 */
	public static Map<String, BoneMotion> buildBlisterStateBoneMotions(String itemId, int availableMask) {
		int totalCells = ID_ANALGIN_BLISTER.equals(itemId) ? 6 : (ID_CHARCOAL_BLISTER.equals(itemId) ? 4 : 0);
		if (totalCells == 0) {
			return Map.of();
		}
		Map<String, BoneMotion> out = new LinkedHashMap<>();
		float foilPeeledRad = (float) Math.toRadians(120.0f);
		for (int i = 0; i < totalCells; i++) {
			if ((availableMask & (1 << i)) == 0) {
				int k = i + 1;
				out.put("pill_" + k, BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 0.0f, 0.0f, 0.0f));
				out.put("dome_" + k, BoneMotion.ofTranslateScale(0.0f, 0.0f, 0.0f, 1.0f, 0.42f, 1.0f));
				out.put("foil_tear_" + k, new BoneMotion(0.0f, 0.0f, 0.0f, foilPeeledRad, 0.0f, 0.0f));
			}
		}
		return out;
	}

	public static int defaultInitialCharges(String itemId) {
		if (itemId == null) {
			return 0;
		}
		return switch (itemId) {
			case ID_FIELD_PLASTER, ID_TOURNIQUET_CAT, ID_ALU_SPLINT -> 1;
			case ID_ASEPTIC_BANDAGE, ID_TUSHONKA_CAN, ID_RATION_BAR, ID_ENERGY_DRINK -> 2;
			case ID_WATER_BOTTLE, ID_MRE_RATION -> 3;
			case ID_CHARCOAL_BLISTER, ID_CANTEEN_WATER -> 4;
			case ID_CMS_KIT -> 5;
			case ID_ANALGIN_BLISTER -> 6;
			case ID_ADRENALINE_SYRINGE, ID_MORPHINE_SYRINGE -> 100;
			case ID_IFAK_MEDKIT -> 300;
			default -> 0;
		};
	}

	public static int maxStackSize(String itemId) {
		if (itemId == null) {
			return 1;
		}
		return switch (itemId) {
			case ID_FIELD_PLASTER -> 6;
			case ID_ASEPTIC_BANDAGE -> 3;
			case ID_TOURNIQUET_CAT, ID_ALU_SPLINT -> 2;
			default -> 1;
		};
	}

	public static byte defaultBlisterMask(String itemId) {
		if (ID_ANALGIN_BLISTER.equals(itemId)) {
			return (byte) 0b0011_1111;
		}
		if (ID_CHARCOAL_BLISTER.equals(itemId)) {
			return (byte) 0b0000_1111;
		}
		return 0;
	}

	private static Item proxyVanillaItem(String itemId) {
		return switch (itemId) {
			case ID_FIELD_PLASTER -> Items.PAPER;
			case ID_ASEPTIC_BANDAGE -> Items.WOOL.white();
			case ID_TOURNIQUET_CAT -> Items.LEAD;
			case ID_ALU_SPLINT -> Items.STICK;
			case ID_IFAK_MEDKIT -> Items.DYE.red();
			case ID_CMS_KIT -> Items.SHEARS;
			case ID_ANALGIN_BLISTER -> Items.SUGAR;
			case ID_CHARCOAL_BLISTER -> Items.CHARCOAL;
			case ID_ADRENALINE_SYRINGE -> Items.BLAZE_ROD;
			case ID_MORPHINE_SYRINGE -> Items.BREEZE_ROD;
			case ID_CANTEEN_WATER -> Items.POTION;
			case ID_WATER_BOTTLE -> Items.GLASS_BOTTLE;
			case ID_MRE_RATION -> Items.COOKED_BEEF;
			case ID_TUSHONKA_CAN -> Items.RABBIT_STEW;
			case ID_RATION_BAR -> Items.COOKIE;
			case ID_ENERGY_DRINK -> Items.HONEY_BOTTLE;
			default -> Items.PAPER;
		};
	}

	/**
	 * Builds a full-charge Creative {@link ItemStack} matching {@code crates/sector0_server/src/medical_items.rs} 1:1.
	 */
	public static ItemStack createMedicalOrProvisionItemStack(String itemId) {
		String canonicalId = isMedicalOrProvision(itemId) ? itemId : ID_FIELD_PLASTER;
		int maxCharges = defaultInitialCharges(canonicalId);
		ItemStack stack = new ItemStack(proxyVanillaItem(canonicalId), 1);
		CompoundTag tag = new CompoundTag();
		tag.putString(ITEM_TAG_KEY, canonicalId);
		tag.putInt(NBT_CHARGES_KEY, maxCharges);
		tag.putInt(NBT_MAX_CHARGES_KEY, maxCharges);
		byte blisterMask = defaultBlisterMask(canonicalId);
		if (blisterMask != 0) {
			tag.putByte(NBT_BLISTER_MASK_KEY, blisterMask);
		}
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
		return stack;
	}

	public static String displayNameRu(String itemId) {
		if (itemId == null) {
			return "";
		}
		return switch (itemId) {
			case ID_FIELD_PLASTER -> "Полевой пластырь";
			case ID_ASEPTIC_BANDAGE -> "Стерильный бинт";
			case ID_TOURNIQUET_CAT -> "Жгут CAT";
			case ID_ALU_SPLINT -> "Складная шина";
			case ID_IFAK_MEDKIT -> "Аптечка IFAK";
			case ID_CMS_KIT -> "Хирургический набор CMS";
			case ID_ANALGIN_BLISTER -> "Анальгин";
			case ID_CHARCOAL_BLISTER -> "Активированный уголь";
			case ID_ADRENALINE_SYRINGE -> "Шприц адреналина";
			case ID_MORPHINE_SYRINGE -> "Шприц-тюбик морфина";
			case ID_CANTEEN_WATER -> "Армейская фляга";
			case ID_WATER_BOTTLE -> "Бутылка воды";
			case ID_MRE_RATION -> "Сухой паёк ИРП";
			case ID_TUSHONKA_CAN -> "Тушёнка";
			case ID_RATION_BAR -> "Армейский батончик";
			case ID_ENERGY_DRINK -> "Энергетик";
			default -> itemId;
		};
	}

	public static int readCharges(ItemStack stack) {
		Optional<String> idOpt = EquipmentAssetRegistry.resolveHeldItemId(stack);
		if (idOpt.isEmpty()) {
			return 0;
		}
		String id = idOpt.get();
		int max = readMaxCharges(stack);
		CustomData data = stack.get(DataComponents.CUSTOM_DATA);
		if (data == null || data.isEmpty()) {
			return max;
		}
		CompoundTag tag = data.copyTag();
		if (tag.contains(NBT_CHARGES_KEY)) {
			return Math.clamp(tag.getIntOr(NBT_CHARGES_KEY, max), 0, Math.max(1, max));
		}
		return max;
	}

	public static int readMaxCharges(ItemStack stack) {
		Optional<String> idOpt = EquipmentAssetRegistry.resolveHeldItemId(stack);
		if (idOpt.isEmpty()) {
			return 0;
		}
		int defMax = defaultInitialCharges(idOpt.get());
		CustomData data = stack.get(DataComponents.CUSTOM_DATA);
		if (data == null || data.isEmpty()) {
			return defMax;
		}
		int stored = data.copyTag().getIntOr(NBT_MAX_CHARGES_KEY, defMax);
		return stored > 0 ? stored : defMax;
	}

	public static int readBlisterMask(ItemStack stack) {
		Optional<String> idOpt = EquipmentAssetRegistry.resolveHeldItemId(stack);
		if (idOpt.isEmpty()) {
			return 0;
		}
		String id = idOpt.get();
		int fullMask = ID_ANALGIN_BLISTER.equals(id) ? 0b0011_1111
			: (ID_CHARCOAL_BLISTER.equals(id) ? 0b0000_1111 : 0);
		if (fullMask == 0) {
			return 0;
		}
		CustomData data = stack.get(DataComponents.CUSTOM_DATA);
		if (data == null || data.isEmpty()) {
			return fullMask;
		}
		CompoundTag tag = data.copyTag();
		if (tag.contains(NBT_BLISTER_MASK_KEY)) {
			return Byte.toUnsignedInt(tag.getByteOr(NBT_BLISTER_MASK_KEY, (byte) fullMask)) & fullMask;
		}
		int charges = readCharges(stack);
		int mask = 0;
		for (int i = 0; i < charges && i < 6; i++) {
			mask |= (1 << i);
		}
		return mask & fullMask;
	}

	public MedicalModelAssets getMedical(String id) {
		String safe = validateId(id);
		return medicalCache.computeIfAbsent(safe, MedicalAssetRegistry::loadMedical);
	}

	public MedicalModelAssets getProvision(String id) {
		String safe = validateId(id);
		return provisionCache.computeIfAbsent(safe, MedicalAssetRegistry::loadProvision);
	}

	public MedicalModelAssets getOverlay(String id) {
		String safe = validateId(id);
		return overlayCache.computeIfAbsent(safe, MedicalAssetRegistry::loadOverlay);
	}

	public Optional<MedicalModelAssets> tryGetByItemId(String itemId) {
		if (itemId == null || itemId.isBlank()) {
			return Optional.empty();
		}
		try {
			if (isMedicalItem(itemId)) {
				return Optional.of(getMedical(itemId));
			}
			if (isProvisionItem(itemId)) {
				return Optional.of(getProvision(itemId));
			}
			return Optional.empty();
		} catch (RuntimeException ex) {
			return Optional.empty();
		}
	}

	public Optional<MedicalModelAssets> tryGetOverlay(String overlayId) {
		if (overlayId == null || !OVERLAY_IDS.contains(overlayId)) {
			return Optional.empty();
		}
		try {
			return Optional.of(getOverlay(overlayId));
		} catch (RuntimeException ex) {
			return Optional.empty();
		}
	}

	private static String validateId(String raw) {
		Objects.requireNonNull(raw, "id");
		String trimmed = raw.trim();
		if (!SAFE_ID.matcher(trimmed).matches() || trimmed.contains("..")) {
			throw new IllegalArgumentException("invalid medical asset id: " + raw);
		}
		return trimmed;
	}

	private static MedicalModelAssets loadMedical(String id) {
		String base = "/assets/" + Sector0ClientMod.MOD_ID + "/medical_models/" + id + "/" + id;
		GeoModel geo = GeoModelLoader.parse(readUtf8Required(base + ".geo.json"));
		GeoAnimationSet anims = readUtf8Optional(base + ".animation.json")
			.map(GeoAnimationSet::parse)
			.orElse(GeoAnimationSet.EMPTY);
		Identifier tex = Identifier.fromNamespaceAndPath(
			Sector0ClientMod.MOD_ID,
			"medical_models/" + id + "/" + id + ".png"
		);
		return new MedicalModelAssets(id, geo, tex, MEDICAL_UNITS_PER_METER, anims);
	}

	private static MedicalModelAssets loadProvision(String id) {
		String base = "/assets/" + Sector0ClientMod.MOD_ID + "/provisions_models/" + id + "/" + id;
		GeoModel geo = GeoModelLoader.parse(readUtf8Required(base + ".geo.json"));
		GeoAnimationSet anims = readUtf8Optional(base + ".animation.json")
			.map(GeoAnimationSet::parse)
			.orElse(GeoAnimationSet.EMPTY);
		Identifier tex = Identifier.fromNamespaceAndPath(
			Sector0ClientMod.MOD_ID,
			"provisions_models/" + id + "/" + id + ".png"
		);
		return new MedicalModelAssets(id, geo, tex, MEDICAL_UNITS_PER_METER, anims);
	}

	private static MedicalModelAssets loadOverlay(String id) {
		String base = "/assets/" + Sector0ClientMod.MOD_ID + "/medical_models/_overlays/" + id;
		GeoModel geo = GeoModelLoader.parse(readUtf8Required(base + ".geo.json"));
		Identifier tex = Identifier.fromNamespaceAndPath(
			Sector0ClientMod.MOD_ID,
			"medical_models/_overlays/" + id + ".png"
		);
		return new MedicalModelAssets(id, geo, tex, MEDICAL_UNITS_PER_METER, GeoAnimationSet.EMPTY);
	}

	private static String readUtf8Required(String resourcePath) {
		return readUtf8Optional(resourcePath).orElseThrow(
			() -> new IllegalArgumentException("missing medical asset resource: " + resourcePath)
		);
	}

	private static Optional<String> readUtf8Optional(String resourcePath) {
		try (InputStream in = MedicalAssetRegistry.class.getResourceAsStream(resourcePath)) {
			if (in == null) {
				return Optional.empty();
			}
			return Optional.of(new String(in.readAllBytes(), StandardCharsets.UTF_8));
		} catch (IOException ex) {
			throw new IllegalStateException("failed to read medical asset resource: " + resourcePath, ex);
		}
	}

	private static List<Keyframe3> parseTrack(JsonElement elem) {
		if (elem == null || elem.isJsonNull()) {
			return List.of();
		}
		if (elem.isJsonPrimitive()) {
			float v = safeFloat(elem);
			return List.of(new Keyframe3(0.0f, v, v, v));
		}
		if (elem.isJsonArray()) {
			float[] v = extractVec3(elem);
			return v == null ? List.of() : List.of(new Keyframe3(0.0f, v[0], v[1], v[2]));
		}
		if (!elem.isJsonObject()) {
			return List.of();
		}
		JsonObject obj = elem.getAsJsonObject();
		if (obj.has("vector")) {
			float[] v = extractVec3(obj.get("vector"));
			LerpMode mode = extractLerpMode(obj);
			return v == null ? List.of() : List.of(new Keyframe3(0.0f, v[0], v[1], v[2], mode));
		}
		List<Keyframe3> out = new ArrayList<>();
		for (var entry : obj.entrySet()) {
			float t;
			try {
				t = Float.parseFloat(entry.getKey());
			} catch (NumberFormatException ignored) {
				continue;
			}
			if (!Float.isFinite(t)) {
				continue;
			}
			float[] v = extractVec3(entry.getValue());
			if (v != null) {
				float[] pre = extractPreVec3(entry.getValue(), v);
				LerpMode mode = extractLerpMode(entry.getValue());
				out.add(new Keyframe3(t, v[0], v[1], v[2], pre[0], pre[1], pre[2], mode));
			}
		}
		out.sort(Comparator.comparingDouble(Keyframe3::timeSec));
		return Collections.unmodifiableList(out);
	}

	private static LerpMode extractLerpMode(JsonElement elem) {
		if (elem == null || !elem.isJsonObject()) {
			return LerpMode.LINEAR;
		}
		JsonObject o = elem.getAsJsonObject();
		if (!o.has("lerp_mode") || !o.get("lerp_mode").isJsonPrimitive()) {
			return LerpMode.LINEAR;
		}
		String raw = o.get("lerp_mode").getAsString().trim().toLowerCase(Locale.ROOT);
		return switch (raw) {
			case "catmullrom", "catmull_rom" -> LerpMode.CATMULLROM;
			case "cubic", "cubic_in_out", "smooth" -> LerpMode.CUBIC_IN_OUT;
			default -> LerpMode.LINEAR;
		};
	}

	private static List<SoundEffectCue> parseSoundEffects(JsonElement elem) {
		if (elem == null || !elem.isJsonObject()) {
			return List.of();
		}
		List<SoundEffectCue> out = new ArrayList<>();
		for (var entry : elem.getAsJsonObject().entrySet()) {
			float t;
			try {
				t = Float.parseFloat(entry.getKey());
			} catch (NumberFormatException ignored) {
				continue;
			}
			if (!Float.isFinite(t) || t < 0.0f) {
				continue;
			}
			JsonElement val = entry.getValue();
			if (val.isJsonPrimitive()) {
				String id = val.getAsString().trim();
				if (!id.isEmpty()) {
					out.add(new SoundEffectCue(t, id));
				}
			} else if (val.isJsonObject()) {
				JsonObject o = val.getAsJsonObject();
				if (o.has("effect") && o.get("effect").isJsonPrimitive()) {
					String id = o.get("effect").getAsString().trim();
					if (!id.isEmpty()) {
						out.add(new SoundEffectCue(t, id));
					}
				}
			} else if (val.isJsonArray()) {
				for (JsonElement item : val.getAsJsonArray()) {
					if (item.isJsonPrimitive()) {
						String id = item.getAsString().trim();
						if (!id.isEmpty()) {
							out.add(new SoundEffectCue(t, id));
						}
					} else if (item.isJsonObject() && item.getAsJsonObject().has("effect")) {
						String id = item.getAsJsonObject().get("effect").getAsString().trim();
						if (!id.isEmpty()) {
							out.add(new SoundEffectCue(t, id));
						}
					}
				}
			}
		}
		out.sort(Comparator.comparingDouble(SoundEffectCue::timeSec));
		return Collections.unmodifiableList(out);
	}

	private static float[] extractVec3(JsonElement elem) {
		if (elem == null || elem.isJsonNull()) {
			return null;
		}
		if (elem.isJsonPrimitive()) {
			float v = safeFloat(elem);
			return new float[] {v, v, v};
		}
		if (elem.isJsonArray()) {
			JsonArray arr = elem.getAsJsonArray();
			if (arr.size() < 3) {
				return null;
			}
			float x = safeFloat(arr.get(0));
			float y = safeFloat(arr.get(1));
			float z = safeFloat(arr.get(2));
			return new float[] {x, y, z};
		}
		if (elem.isJsonObject()) {
			JsonObject o = elem.getAsJsonObject();
			if (o.has("vector")) {
				return extractVec3(o.get("vector"));
			}
			if (o.has("post")) {
				return extractVec3(o.get("post"));
			}
			if (o.has("pre")) {
				return extractVec3(o.get("pre"));
			}
		}
		return null;
	}

	private static float[] extractPreVec3(JsonElement elem, float[] fallbackPost) {
		if (elem != null && elem.isJsonObject()) {
			JsonObject o = elem.getAsJsonObject();
			if (o.has("pre")) {
				float[] pre = extractVec3(o.get("pre"));
				if (pre != null) {
					return pre;
				}
			}
		}
		return fallbackPost;
	}

	private static float safeFloat(JsonElement e) {
		if (e == null || !e.isJsonPrimitive()) {
			return 0.0f;
		}
		try {
			float v = e.getAsFloat();
			return Float.isFinite(v) ? v : 0.0f;
		} catch (RuntimeException ignored) {
			return 0.0f;
		}
	}

	private static float[] sampleTrack(List<Keyframe3> track, float timeSec, float defaultVal, boolean loop, float clipLengthSec) {
		if (track == null || track.isEmpty()) {
			return new float[] {defaultVal, defaultVal, defaultVal};
		}
		int n = track.size();
		if (n == 1) {
			Keyframe3 k = track.getFirst();
			return new float[] {k.x(), k.y(), k.z()};
		}
		boolean cyclic = loop && Float.isFinite(clipLengthSec) && clipLengthSec > 1e-4f;
		final float seamEps = 1e-3f;
		Keyframe3 first = track.getFirst();
		Keyframe3 last = track.getLast();
		boolean seamDuplicate = cyclic && first.timeSec() <= seamEps
			&& Math.abs(last.timeSec() - clipLengthSec) <= seamEps && n >= 3;
		if (!cyclic || last.timeSec() > clipLengthSec + seamEps) {
			if (timeSec <= first.timeSec()) {
				return new float[] {first.x(), first.y(), first.z()};
			}
			if (timeSec >= last.timeSec()) {
				return new float[] {last.x(), last.y(), last.z()};
			}
		} else if (!seamDuplicate && timeSec > last.timeSec() && last.timeSec() < clipLengthSec - seamEps) {
			// Wrap smoothly across [last .. first + clipLengthSec]
			Keyframe3 wrappedNext = shiftKeyframeTime(first, clipLengthSec);
			Keyframe3 p0 = track.get(Math.max(0, n - 2));
			Keyframe3 p3 = n >= 2 ? shiftKeyframeTime(track.get(1), clipLengthSec) : wrappedNext;
			return evalSegment(p0, last, wrappedNext, p3, timeSec);
		} else if (timeSec < first.timeSec()) {
			Keyframe3 wrappedPrev = shiftKeyframeTime(last, -clipLengthSec);
			Keyframe3 p0 = n >= 2 ? shiftKeyframeTime(track.get(n - 2), -clipLengthSec) : wrappedPrev;
			Keyframe3 p3 = track.get(Math.min(n - 1, 1));
			return evalSegment(p0, wrappedPrev, first, p3, timeSec);
		}
		for (int i = 0; i < n - 1; i++) {
			Keyframe3 a = track.get(i);
			Keyframe3 b = track.get(i + 1);
			boolean inSeg = (i < n - 2)
				? (timeSec >= a.timeSec() && timeSec < b.timeSec())
				: (timeSec >= a.timeSec() && timeSec <= b.timeSec());
			if (inSeg) {
				Keyframe3 p0;
				if (i > 0) {
					p0 = track.get(i - 1);
				} else if (seamDuplicate) {
					p0 = shiftKeyframeTime(track.get(n - 2), -clipLengthSec);
				} else if (cyclic && last.timeSec() <= clipLengthSec + seamEps) {
					p0 = shiftKeyframeTime(last, -clipLengthSec);
				} else {
					p0 = a;
				}
				Keyframe3 p3;
				if (i + 2 < n) {
					p3 = track.get(i + 2);
				} else if (seamDuplicate) {
					p3 = shiftKeyframeTime(track.get(1), clipLengthSec);
				} else if (cyclic && last.timeSec() <= clipLengthSec + seamEps) {
					p3 = shiftKeyframeTime(first, clipLengthSec);
				} else {
					p3 = b;
				}
				return evalSegment(p0, a, b, p3, timeSec);
			}
		}
		return new float[] {last.x(), last.y(), last.z()};
	}

	private static Keyframe3 shiftKeyframeTime(Keyframe3 k, float dt) {
		return new Keyframe3(k.timeSec() + dt, k.x(), k.y(), k.z(), k.preX(), k.preY(), k.preZ(), k.lerpMode());
	}

	private static float[] evalSegment(Keyframe3 p0, Keyframe3 a, Keyframe3 b, Keyframe3 p3, float timeSec) {
		float dt1 = b.timeSec() - a.timeSec();
		if (dt1 <= 1e-5f || timeSec >= b.timeSec() - 1e-6f) {
			return new float[] {b.x(), b.y(), b.z()};
		}
		float alpha = Math.clamp((timeSec - a.timeSec()) / dt1, 0.0f, 1.0f);
		LerpMode mode = a.lerpMode() != LerpMode.LINEAR ? a.lerpMode() : b.lerpMode();
		if (mode == LerpMode.CATMULLROM) {
			float dt0 = Math.max(0.0f, a.timeSec() - p0.timeSec());
			float dt2 = Math.max(0.0f, p3.timeSec() - b.timeSec());
			return new float[] {
				monotoneNonUniformHermite(p0.x(), a.x(), b.preX(), p3.preX(), dt0, dt1, dt2, alpha),
				monotoneNonUniformHermite(p0.y(), a.y(), b.preY(), p3.preY(), dt0, dt1, dt2, alpha),
				monotoneNonUniformHermite(p0.z(), a.z(), b.preZ(), p3.preZ(), dt0, dt1, dt2, alpha)
			};
		}
		float t = mode == LerpMode.CUBIC_IN_OUT ? (alpha * alpha * (3.0f - 2.0f * alpha)) : alpha;
		return new float[] {
			a.x() + (b.preX() - a.x()) * t,
			a.y() + (b.preY() - a.y()) * t,
			a.z() + (b.preZ() - a.z()) * t
		};
	}

	/**
	 * Fritsch-Butland monotone non-uniform cubic Hermite spline in real time {@code t}:
	 * exact {@code C1} velocity continuity ({@code dP/dt}) across uneven keyframe intervals and asymmetric
	 * loop seams, exact collinearity on constant-velocity ramps, and zero ringing/overshoot even on 69:1 ratios.
	 */
	private static float monotoneNonUniformHermite(
		float p0, float p1, float p2, float p3,
		float dt0, float dt1, float dt2, float u
	) {
		float s1 = (p2 - p1) / dt1;
		float v1 = computeHarmonicTangent(p0, p1, dt0, s1, dt1);
		float v2 = computeHarmonicTangent(p1, p2, dt1, dt2 > 1e-5f ? ((p3 - p2) / dt2) : s1, dt2 > 1e-5f ? dt2 : dt1);
		if (dt0 <= 1e-5f) {
			v1 = s1;
		}
		if (dt2 <= 1e-5f) {
			v2 = s1;
		}
		float m1 = v1 * dt1;
		float m2 = v2 * dt1;
		float u2 = u * u;
		float u3 = u2 * u;
		float val = (2.0f * u3 - 3.0f * u2 + 1.0f) * p1
			+ (u3 - 2.0f * u2 + u) * m1
			+ (-2.0f * u3 + 3.0f * u2) * p2
			+ (u3 - u2) * m2;
		return Float.isFinite(val) ? val : (p1 + (p2 - p1) * u);
	}

	private static float computeHarmonicTangent(float pPrev, float pCur, float dtPrev, float slopeNext, float dtNext) {
		if (dtPrev <= 1e-5f) {
			return slopeNext;
		}
		float slopePrev = (pCur - pPrev) / dtPrev;
		if (slopePrev * slopeNext <= 0.0f) {
			return 0.0f;
		}
		float wPrev = dtPrev + 2.0f * dtNext;
		float wNext = 2.0f * dtPrev + dtNext;
		return (wPrev + wNext) / (wPrev / slopePrev + wNext / slopeNext);
	}
}

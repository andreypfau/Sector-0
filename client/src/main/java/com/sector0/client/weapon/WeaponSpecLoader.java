package com.sector0.client.weapon;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.sector0.client.Sector0ClientMod;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Collections;
import java.util.EnumMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Objects;
import java.util.Optional;

/**
 * Loads {@code weapons_catalog.json} and per-weapon {@code .sector0.json} metadata, mirroring
 * {@code crates/sector0_weapons/src/spec.rs} and {@code stance.rs}.
 */
public final class WeaponSpecLoader {
	public static final float DEFAULT_UNITS_PER_METER = 32.0f;
	public static final float IRONS_ADS_FOV_MULT = 0.88f;
	public static final String CATALOG_RESOURCE_PATH =
		"/assets/" + Sector0ClientMod.MOD_ID + "/weapon_models/weapons_catalog.json";

	private WeaponSpecLoader() {
	}

	public enum AttachSlotKind {
		OPTIC(0, "optic", "slot_optic"),
		MUZZLE(1, "muzzle", "slot_muzzle"),
		UNDERBARREL(2, "underbarrel", "slot_underbarrel"),
		TACTICAL_SIDE(3, "tactical_side", "slot_tactical_side"),
		MAG(4, "mag", "slot_mag");

		public static final AttachSlotKind[] ALL = values();

		private final int wireTag;
		private final String jsonName;
		private final String anchorBoneName;

		AttachSlotKind(int wireTag, String jsonName, String anchorBoneName) {
			this.wireTag = wireTag;
			this.jsonName = jsonName;
			this.anchorBoneName = anchorBoneName;
		}

		public int wireTag() {
			return wireTag;
		}

		public int index() {
			return wireTag;
		}

		public String jsonName() {
			return jsonName;
		}

		public String anchorBoneName() {
			return anchorBoneName;
		}

		public static AttachSlotKind fromWireTag(int tag) {
			for (AttachSlotKind kind : ALL) {
				if (kind.wireTag == tag) {
					return kind;
				}
			}
			return null;
		}

		public static AttachSlotKind fromJsonName(String name) {
			if (name == null) {
				return null;
			}
			String norm = name.trim().toLowerCase(Locale.ROOT);
			for (AttachSlotKind kind : ALL) {
				if (kind.jsonName.equals(norm)) {
					return kind;
				}
			}
			return null;
		}
	}

	public enum FireMode {
		SEMI(0, "semi"),
		AUTO(1, "auto");

		private final int wireTag;
		private final String jsonName;

		FireMode(int wireTag, String jsonName) {
			this.wireTag = wireTag;
			this.jsonName = jsonName;
		}

		public int wireTag() {
			return wireTag;
		}

		public String jsonName() {
			return jsonName;
		}

		public static FireMode fromWireTag(int tag) {
			return tag == 1 ? AUTO : SEMI;
		}

		public static FireMode fromJsonName(String name) {
			return "auto".equalsIgnoreCase(name) ? AUTO : SEMI;
		}
	}

	public enum TacticalMode {
		OFF(0, "off"),
		LASER_VIS(1, "laser_vis"),
		LASER_IR(2, "laser_ir"),
		FLASHLIGHT(3, "flashlight"),
		FLASHLIGHT_LASER(4, "flashlight_laser"),
		IR_FLOOD(5, "ir_flood");

		private final int wireTag;
		private final String jsonName;

		TacticalMode(int wireTag, String jsonName) {
			this.wireTag = wireTag;
			this.jsonName = jsonName;
		}

		public int wireTag() {
			return wireTag;
		}

		public String jsonName() {
			return jsonName;
		}

		public boolean isActive() {
			return this != OFF;
		}

		public boolean hasLaser() {
			return this == LASER_VIS || this == LASER_IR || this == FLASHLIGHT_LASER || this == IR_FLOOD;
		}

		public boolean hasFlashlight() {
			return this == FLASHLIGHT || this == FLASHLIGHT_LASER;
		}

		public boolean isIrOnly() {
			return this == LASER_IR || this == IR_FLOOD;
		}

		public static TacticalMode fromWireTag(int tag) {
			for (TacticalMode mode : values()) {
				if (mode.wireTag == tag) {
					return mode;
				}
			}
			return OFF;
		}

		public static TacticalMode fromJsonName(String name) {
			if (name == null) {
				return OFF;
			}
			String norm = name.trim().toLowerCase(Locale.ROOT);
			for (TacticalMode mode : values()) {
				if (mode.jsonName.equals(norm)) {
					return mode;
				}
			}
			return OFF;
		}
	}

	public enum PlayerStance {
		STANDING(0, 1.80f, 1.62f, 1.00f, 1.00f, 1.00f, 1.00f, -89.0f, 89.0f),
		CROUCHING(1, 1.50f, 1.27f, 0.55f, 0.74f, 0.72f, 0.80f, -89.0f, 89.0f),
		PRONE(2, 0.60f, 0.42f, 0.26f, 0.46f, 0.42f, 0.60f, -30.0f, 55.0f);

		private final int wireTag;
		private final float hitboxHeightM;
		private final float eyeHeightM;
		private final float baseSpeedMult;
		private final float recoilMult;
		private final float swayMult;
		private final float hipfireSpreadMult;
		private final float minPitchDeg;
		private final float maxPitchDeg;

		PlayerStance(
			int wireTag,
			float hitboxHeightM,
			float eyeHeightM,
			float baseSpeedMult,
			float recoilMult,
			float swayMult,
			float hipfireSpreadMult,
			float minPitchDeg,
			float maxPitchDeg
		) {
			this.wireTag = wireTag;
			this.hitboxHeightM = hitboxHeightM;
			this.eyeHeightM = eyeHeightM;
			this.baseSpeedMult = baseSpeedMult;
			this.recoilMult = recoilMult;
			this.swayMult = swayMult;
			this.hipfireSpreadMult = hipfireSpreadMult;
			this.minPitchDeg = minPitchDeg;
			this.maxPitchDeg = maxPitchDeg;
		}

		public int wireTag() {
			return wireTag;
		}

		public float hitboxHeightM() {
			return hitboxHeightM;
		}

		public float eyeHeightM() {
			return eyeHeightM;
		}

		public float baseSpeedMult() {
			return baseSpeedMult;
		}

		public float recoilMult() {
			return recoilMult;
		}

		public float swayMult() {
			return swayMult;
		}

		public float hipfireSpreadMult() {
			return hipfireSpreadMult;
		}

		public float minPitchDeg() {
			return minPitchDeg;
		}

		public float maxPitchDeg() {
			return maxPitchDeg;
		}

		public static PlayerStance fromWireTag(int tag) {
			return switch (tag) {
				case 1 -> CROUCHING;
				case 2 -> PRONE;
				default -> STANDING;
			};
		}
	}

	public record WeaponDef(
		String id,
		String displayName,
		String weaponClass,
		boolean boltAction,
		boolean headPopUnhelmeted,
		String nation,
		String caliber,
		String proxyItem,
		float lengthM,
		float baseBarrelLenM,
		float emptyMassKg,
		float rpm,
		List<FireMode> fireModes,
		boolean hasBoltHoldOpen,
		boolean chamberPlusOne,
		float baseErgo,
		float baseMoa,
		float[] ejectVelLocalMps,
		float baseRecoilV,
		float baseRecoilH,
		float recoilYawBiasDeg,
		float recoilProfileScale,
		float firstShotMult,
		float sustainedMult,
		float reloadTacticalS,
		float reloadDryS,
		float heatPerShot,
		Map<AttachSlotKind, String> slotInterfaces,
		Map<AttachSlotKind, String> defaultAttachments
	) {
		public WeaponDef {
			id = Objects.requireNonNull(id, "id");
			displayName = Objects.requireNonNull(displayName, "displayName");
			weaponClass = weaponClass == null || weaponClass.isBlank() ? "rifle" : weaponClass.toLowerCase(Locale.ROOT);
			fireModes = List.copyOf(fireModes);
			ejectVelLocalMps = ejectVelLocalMps.clone();
			slotInterfaces = Collections.unmodifiableMap(new EnumMap<>(slotInterfaces));
			defaultAttachments = Collections.unmodifiableMap(new EnumMap<>(defaultAttachments));
		}

		public boolean isPistol() {
			return "pistol".equals(weaponClass);
		}

		public boolean isSniper() {
			return "sniper".equals(weaponClass);
		}

		public boolean isShotgun() {
			return "shotgun".equals(weaponClass);
		}

		public long shotIntervalMs() {
			float safeRpm = (Float.isFinite(rpm) && rpm > 1.0f) ? rpm : 600.0f;
			return Math.max(25L, Math.round(60_000.0 / safeRpm));
		}

		public String slotInterface(AttachSlotKind slot) {
			return slotInterfaces.getOrDefault(slot, "");
		}

		public String defaultAttachment(AttachSlotKind slot) {
			return defaultAttachments.get(slot);
		}
	}

	public record AmmoDef(
		int ammoId,
		String id,
		String displayName,
		String caliber,
		float muzzleVelocityMps,
		float massG,
		float dragCoeff,
		float fleshDamage,
		float penPower,
		float armorDamage,
		float bleedChance,
		float fractureChance,
		float ricochetMult,
		int[] tracerRgb,
		float tracerIgnitionM,
		boolean supersonic
	) {
		public AmmoDef {
			id = Objects.requireNonNull(id, "id");
			displayName = Objects.requireNonNull(displayName, "displayName");
			tracerRgb = tracerRgb == null ? null : tracerRgb.clone();
		}

		public boolean isTracer() {
			return tracerRgb != null && tracerRgb.length == 3;
		}

		public int tipColorArgb() {
			if (tracerRgb != null && tracerRgb.length == 3) {
				return 0xFF000000
					| ((tracerRgb[0] & 0xFF) << 16)
					| ((tracerRgb[1] & 0xFF) << 8)
					| (tracerRgb[2] & 0xFF);
			}
			return switch (ammoId) {
				case 1 -> 0xFFB86B3A; // 5.45 PP copper-jacket
				case 2 -> 0xFF1F2329; // 5.45 BS black AP tip
				case 3 -> 0xFF42FF68; // 5.45 T green tracer
				case 4 -> 0xFF287D44; // 5.45 US subsonic black/green
				case 5 -> 0xFFD99044; // 5.56 M855A1 exposed penetrator bronze
				case 6 -> 0xFF1A1D22; // 5.56 M995 black AP tip
				case 7 -> 0xFFFF4828; // 5.56 M856 red/orange tracer
				case 8 -> 0xFFD29B44; // .338 LM FMJ copper-bronze
				case 9 -> 0xFF1D2026; // .338 LM AP black armor-piercing tip
				case 10 -> 0xFFC5CCD4; // 7.62x54R LPS silver-tip steel core
				case 11 -> 0xFF1D2026; // 7.62x54R SNB black AP tip
				case 12 -> 0xFFB87842; // 9x19 Pst copper jacket
				case 13 -> 0xFF222830; // 9x19 AP 6.3 black AP penetrator
				case 14 -> 0xFFD8883C; // .50 AE JHP hollow-point copper
				case 15 -> 0xFFC4A04A; // .50 AE FMJ brass-jacket
				default -> 0xFFCFA84A;
			};
		}
	}

	public static final float DEFAULT_ADS_EYE_RELIEF_Z_M = 0.22f;

	public record AttachmentDef(
		String id,
		String displayName,
		AttachSlotKind slot,
		String mountInterface,
		float magnification,
		float adsFovMult,
		float ocularLensRadiusU,
		float adsEyeReliefZM,
		boolean hasBackupIrons,
		String reticleTexture,
		float deltaLengthM,
		float flashMult,
		float soundRangeM,
		float subsonicSoundRangeM,
		float recoilVMult,
		float recoilHMult,
		float velMult,
		float ergoDelta,
		float adsTimeMult,
		float swayMult,
		float hipfireSpreadMult,
		float heatMult,
		float reloadTimeMult,
		int capacity,
		List<TacticalMode> tacticalModes,
		int[] laserVisRgb,
		boolean blindingFlashlight,
		boolean irIlluminator
	) {
		public AttachmentDef {
			id = Objects.requireNonNull(id, "id");
			displayName = Objects.requireNonNull(displayName, "displayName");
			slot = Objects.requireNonNull(slot, "slot");
			ocularLensRadiusU = (Float.isFinite(ocularLensRadiusU) && ocularLensRadiusU >= 0.0f)
				? ocularLensRadiusU
				: 0.0f;
			adsEyeReliefZM = Float.isFinite(adsEyeReliefZM)
				? Math.clamp(adsEyeReliefZM, 0.05f, 0.60f)
				: DEFAULT_ADS_EYE_RELIEF_Z_M;
			tacticalModes = List.copyOf(tacticalModes);
			laserVisRgb = laserVisRgb == null ? null : laserVisRgb.clone();
		}

		public boolean isSuppressor() {
			return slot == AttachSlotKind.MUZZLE && flashMult < 0.30f;
		}
	}

	public record AmmoBoxDef(
		String id,
		String displayName,
		String caliber,
		int capacity,
		List<Integer> supportedAmmoIds
	) {
		public AmmoBoxDef {
			id = Objects.requireNonNull(id, "id");
			supportedAmmoIds = List.copyOf(supportedAmmoIds);
		}
	}

	public record WeaponModelMeta(
		String id,
		String displayName,
		float unitsPerMeter,
		float renderScale,
		float lengthM,
		float baseBarrelLenM,
		float[] adsIronEyeOffsetU,
		Map<String, float[]> anchors,
		float adsIronEyeReliefM
	) {
		public WeaponModelMeta(
			String id,
			String displayName,
			float unitsPerMeter,
			float renderScale,
			float lengthM,
			float baseBarrelLenM,
			float[] adsIronEyeOffsetU,
			Map<String, float[]> anchors
		) {
			this(
				id, displayName, unitsPerMeter, renderScale, lengthM, baseBarrelLenM,
				adsIronEyeOffsetU, anchors, DEFAULT_ADS_EYE_RELIEF_Z_M
			);
		}

		public WeaponModelMeta {
			id = Objects.requireNonNull(id, "id");
			adsIronEyeOffsetU = adsIronEyeOffsetU == null ? new float[] {0.0f, 3.68f, 5.2f} : adsIronEyeOffsetU.clone();
			adsIronEyeReliefM = Float.isFinite(adsIronEyeReliefM)
				? Math.clamp(adsIronEyeReliefM, 0.12f, 0.65f)
				: DEFAULT_ADS_EYE_RELIEF_Z_M;
			Map<String, float[]> copy = new LinkedHashMap<>();
			if (anchors != null) {
				for (var e : anchors.entrySet()) {
					if (e.getValue() != null && e.getValue().length == 3) {
						copy.put(e.getKey(), e.getValue().clone());
					}
				}
			}
			anchors = Collections.unmodifiableMap(copy);
		}
	}

	public record EffectiveWeaponStats(
		float barrelLenM,
		float ergo,
		float recoilVMult,
		float recoilHMult,
		float velMult,
		float adsTimeMult,
		float swayMult,
		float hipfireSpreadMult,
		float heatMult,
		float reloadTimeMult,
		float flashMult,
		boolean suppressed
	) {
	}

	public static final class WeaponCatalog {
		private final float unitsPerMeter;
		private final Map<String, WeaponDef> weapons;
		private final Map<Integer, AmmoDef> ammoById;
		private final Map<String, AttachmentDef> attachments;
		private final Map<String, AmmoBoxDef> ammoBoxes;

		public WeaponCatalog(
			float unitsPerMeter,
			Map<String, WeaponDef> weapons,
			Map<Integer, AmmoDef> ammoById,
			Map<String, AttachmentDef> attachments,
			Map<String, AmmoBoxDef> ammoBoxes
		) {
			this.unitsPerMeter = (Float.isFinite(unitsPerMeter) && unitsPerMeter > 0.0f)
				? unitsPerMeter
				: DEFAULT_UNITS_PER_METER;
			this.weapons = Collections.unmodifiableMap(new LinkedHashMap<>(weapons));
			this.ammoById = Collections.unmodifiableMap(new LinkedHashMap<>(ammoById));
			this.attachments = Collections.unmodifiableMap(new LinkedHashMap<>(attachments));
			this.ammoBoxes = Collections.unmodifiableMap(new LinkedHashMap<>(ammoBoxes));
		}

		public float unitsPerMeter() {
			return unitsPerMeter;
		}

		public Optional<WeaponDef> weapon(String id) {
			return id == null ? Optional.empty() : Optional.ofNullable(weapons.get(id));
		}

		public Optional<AttachmentDef> attachment(String id) {
			return id == null ? Optional.empty() : Optional.ofNullable(attachments.get(id));
		}

		public Optional<AmmoDef> ammo(int ammoId) {
			return Optional.ofNullable(ammoById.get(ammoId));
		}

		public Optional<AmmoBoxDef> ammoBox(String id) {
			return id == null ? Optional.empty() : Optional.ofNullable(ammoBoxes.get(id));
		}

		public Map<String, WeaponDef> weapons() {
			return weapons;
		}

		public Map<String, AttachmentDef> attachments() {
			return attachments;
		}

		public Map<Integer, AmmoDef> ammoTypes() {
			return ammoById;
		}

		public Map<String, AmmoBoxDef> ammoBoxes() {
			return ammoBoxes;
		}

		public boolean isWeaponId(String id) {
			return id != null && weapons.containsKey(id);
		}

		public boolean isAttachmentId(String id) {
			return id != null && attachments.containsKey(id);
		}

		public boolean isMagazineId(String id) {
			AttachmentDef att = id == null ? null : attachments.get(id);
			return att != null && att.slot() == AttachSlotKind.MAG;
		}

		public boolean isAmmoBoxId(String id) {
			return id != null && ammoBoxes.containsKey(id);
		}

		public boolean isAttachmentCompatible(String weaponId, AttachSlotKind slot, String attachmentId) {
			if (weaponId == null || slot == null || attachmentId == null || attachmentId.isEmpty()) {
				return false;
			}
			WeaponDef w = weapons.get(weaponId);
			AttachmentDef a = attachments.get(attachmentId);
			if (w == null || a == null || a.slot() != slot) {
				return false;
			}
			return Objects.equals(w.slotInterface(slot), a.mountInterface());
		}

		public String caliberForMagazine(String magId) {
			AttachmentDef mag = magId == null ? null : attachments.get(magId);
			if (mag == null || mag.slot() != AttachSlotKind.MAG) {
				return "";
			}
			for (WeaponDef w : weapons.values()) {
				if (Objects.equals(w.slotInterface(AttachSlotKind.MAG), mag.mountInterface())) {
					return w.caliber();
				}
			}
			return "";
		}

		public boolean magAcceptsAmmo(String magId, int ammoId) {
			AmmoDef ammo = ammoById.get(ammoId);
			if (ammo == null) {
				return false;
			}
			String magCal = caliberForMagazine(magId);
			return !magCal.isEmpty() && magCal.equals(ammo.caliber());
		}

		public boolean boxCompatibleWithMag(String boxId, String magId) {
			AmmoBoxDef box = boxId == null ? null : ammoBoxes.get(boxId);
			if (box == null) {
				return false;
			}
			String magCal = caliberForMagazine(magId);
			return !magCal.isEmpty() && magCal.equals(box.caliber());
		}

		public float effectiveBarrelLenM(String weaponId, List<String> equippedAttachments) {
			WeaponDef w = weaponId == null ? null : weapons.get(weaponId);
			float base = w != null ? w.baseBarrelLenM() : 0.80f;
			float delta = 0.0f;
			if (equippedAttachments != null && equippedAttachments.size() > AttachSlotKind.MUZZLE.index()) {
				String muzzleId = equippedAttachments.get(AttachSlotKind.MUZZLE.index());
				AttachmentDef muz = muzzleId == null ? null : attachments.get(muzzleId);
				if (muz != null && Float.isFinite(muz.deltaLengthM())) {
					delta = muz.deltaLengthM();
				}
			}
			return Math.max(0.20f, base + delta);
		}

		public EffectiveWeaponStats effectiveStats(
			String weaponId,
			List<String> equippedAttachments,
			TacticalMode tacticalMode
		) {
			WeaponDef w = weaponId == null ? null : weapons.get(weaponId);
			float ergo = w != null ? w.baseErgo() : 50.0f;
			float barrelLen = effectiveBarrelLenM(weaponId, equippedAttachments);
			float recoilV = 1.0f;
			float recoilH = 1.0f;
			float vel = 1.0f;
			float adsTime = 1.0f;
			float sway = 1.0f;
			float hipSpread = 1.0f;
			float heat = 1.0f;
			float reloadTime = 1.0f;
			float flash = 1.0f;

			if (equippedAttachments != null) {
				for (AttachSlotKind slot : AttachSlotKind.ALL) {
					if (slot.index() >= equippedAttachments.size()) {
						continue;
					}
					String id = equippedAttachments.get(slot.index());
					AttachmentDef att = id == null || id.isEmpty() ? null : attachments.get(id);
					if (att == null) {
						continue;
					}
					ergo += att.ergoDelta();
					recoilV *= att.recoilVMult();
					recoilH *= att.recoilHMult();
					vel *= att.velMult();
					adsTime *= att.adsTimeMult();
					sway *= att.swayMult();
					if (slot != AttachSlotKind.TACTICAL_SIDE || (tacticalMode != null && tacticalMode.isActive())) {
						hipSpread *= att.hipfireSpreadMult();
					}
					heat *= att.heatMult();
					reloadTime *= att.reloadTimeMult();
					if (slot == AttachSlotKind.MUZZLE) {
						flash = att.flashMult();
					}
				}
			}
			return new EffectiveWeaponStats(
				barrelLen,
				Math.clamp(Float.isFinite(ergo) ? ergo : 50.0f, 0.0f, 100.0f),
				clampFinite(recoilV, 0.25f, 2.5f, 1.0f),
				clampFinite(recoilH, 0.25f, 2.5f, 1.0f),
				clampFinite(vel, 0.5f, 1.5f, 1.0f),
				clampFinite(adsTime, 0.4f, 2.5f, 1.0f),
				clampFinite(sway, 0.3f, 2.5f, 1.0f),
				clampFinite(hipSpread, 0.3f, 2.5f, 1.0f),
				clampFinite(heat, 0.5f, 3.0f, 1.0f),
				clampFinite(reloadTime, 0.5f, 2.5f, 1.0f),
				clampFinite(flash, 0.0f, 2.0f, 1.0f),
				flash < 0.30f
			);
		}

		public float adsFovMult(String opticId, boolean backupIronsActive) {
			if (opticId == null || opticId.isEmpty()) {
				return IRONS_ADS_FOV_MULT;
			}
			AttachmentDef opt = attachments.get(opticId);
			if (opt == null || opt.slot() != AttachSlotKind.OPTIC) {
				return IRONS_ADS_FOV_MULT;
			}
			if (backupIronsActive && opt.hasBackupIrons()) {
				return IRONS_ADS_FOV_MULT;
			}
			return clampFinite(opt.adsFovMult(), 0.15f, 1.0f, IRONS_ADS_FOV_MULT);
		}
	}

	public static WeaponCatalog loadDefaultCatalog() {
		return parseCatalog(readUtf8Required(CATALOG_RESOURCE_PATH));
	}

	public static Optional<WeaponModelMeta> loadModelMeta(String weaponId) {
		if (weaponId == null || weaponId.isBlank()) {
			return Optional.empty();
		}
		String path = "/assets/" + Sector0ClientMod.MOD_ID + "/weapon_models/" + weaponId + "/" + weaponId + ".sector0.json";
		return readUtf8Optional(path).map(WeaponSpecLoader::parseModelMeta);
	}

	public static WeaponCatalog parseCatalog(String json) {
		Objects.requireNonNull(json, "json");
		JsonObject root = JsonParser.parseString(json).getAsJsonObject();
		float unitsPerMeter = optFloat(root, "units_per_meter", DEFAULT_UNITS_PER_METER);

		Map<String, WeaponDef> weapons = new LinkedHashMap<>();
		if (root.has("weapons") && root.get("weapons").isJsonArray()) {
			for (JsonElement el : root.getAsJsonArray("weapons")) {
				WeaponDef def = parseWeaponDef(el.getAsJsonObject());
				weapons.put(def.id(), def);
			}
		}

		Map<Integer, AmmoDef> ammoById = new LinkedHashMap<>();
		if (root.has("ammo") && root.get("ammo").isJsonArray()) {
			for (JsonElement el : root.getAsJsonArray("ammo")) {
				AmmoDef def = parseAmmoDef(el.getAsJsonObject());
				ammoById.put(def.ammoId(), def);
			}
		}

		Map<String, AttachmentDef> attachments = new LinkedHashMap<>();
		if (root.has("attachments") && root.get("attachments").isJsonArray()) {
			for (JsonElement el : root.getAsJsonArray("attachments")) {
				AttachmentDef def = parseAttachmentDef(el.getAsJsonObject());
				attachments.put(def.id(), def);
			}
		}

		Map<String, AmmoBoxDef> ammoBoxes = new LinkedHashMap<>();
		if (root.has("ammo_boxes") && root.get("ammo_boxes").isJsonArray()) {
			for (JsonElement el : root.getAsJsonArray("ammo_boxes")) {
				AmmoBoxDef def = parseAmmoBoxDef(el.getAsJsonObject());
				ammoBoxes.put(def.id(), def);
			}
		}

		return new WeaponCatalog(unitsPerMeter, weapons, ammoById, attachments, ammoBoxes);
	}

	public static WeaponModelMeta parseModelMeta(String json) {
		Objects.requireNonNull(json, "json");
		JsonObject root = JsonParser.parseString(json).getAsJsonObject();
		String id = reqString(root, "id");
		String displayName = optString(root, "display_name", id);
		float upm = optFloat(root, "units_per_meter", DEFAULT_UNITS_PER_METER);
		float scale = optFloat(root, "render_scale", 1.0f);
		float len = optFloat(root, "length_m", 0.9f);
		float barrel = optFloat(root, "base_barrel_len_m", 0.82f);
		float[] adsOffset = optVec3(root, "ads_iron_eye_offset_u", new float[] {0.0f, 3.68f, 5.2f});
		float ironRelief = Math.clamp(optFloat(root, "ads_iron_eye_relief_m", DEFAULT_ADS_EYE_RELIEF_Z_M), 0.12f, 0.65f);
		Map<String, float[]> anchors = new LinkedHashMap<>();
		if (root.has("anchors") && root.get("anchors").isJsonObject()) {
			JsonObject ao = root.getAsJsonObject("anchors");
			for (var e : ao.entrySet()) {
				float[] v = parseVec3Element(e.getValue());
				if (v != null) {
					anchors.put(e.getKey(), v);
				}
			}
		}
		return new WeaponModelMeta(id, displayName, upm, scale, len, barrel, adsOffset, anchors, ironRelief);
	}

	private static WeaponDef parseWeaponDef(JsonObject o) {
		List<FireMode> modes = new ArrayList<>();
		if (o.has("fire_modes") && o.get("fire_modes").isJsonArray()) {
			for (JsonElement e : o.getAsJsonArray("fire_modes")) {
				modes.add(FireMode.fromJsonName(e.getAsString()));
			}
		}
		if (modes.isEmpty()) {
			modes.add(FireMode.SEMI);
		}
		EnumMap<AttachSlotKind, String> slotIf = new EnumMap<>(AttachSlotKind.class);
		if (o.has("slot_interfaces") && o.get("slot_interfaces").isJsonObject()) {
			JsonObject so = o.getAsJsonObject("slot_interfaces");
			for (AttachSlotKind k : AttachSlotKind.ALL) {
				String val = optString(so, k.jsonName(), "");
				slotIf.put(k, val);
			}
		}
		EnumMap<AttachSlotKind, String> defAtt = new EnumMap<>(AttachSlotKind.class);
		if (o.has("default_attachments") && o.get("default_attachments").isJsonObject()) {
			JsonObject da = o.getAsJsonObject("default_attachments");
			for (AttachSlotKind k : AttachSlotKind.ALL) {
				String val = optNullableString(da, k.jsonName());
				if (val != null && !val.isEmpty()) {
					defAtt.put(k, val);
				}
			}
		}
		return new WeaponDef(
			reqString(o, "id"),
			optString(o, "display_name", reqString(o, "id")),
			optString(o, "weapon_class", "rifle"),
			optBool(o, "bolt_action", false),
			optBool(o, "head_pop_unhelmeted", false),
			optString(o, "nation", "ru"),
			optString(o, "caliber", "5.45x39"),
			optString(o, "proxy_item", "minecraft:iron_hoe"),
			optFloat(o, "length_m", 0.90f),
			optFloat(o, "base_barrel_len_m", 0.82f),
			optFloat(o, "empty_mass_kg", 3.3f),
			optFloat(o, "rpm", 650.0f),
			modes,
			optBool(o, "has_bolt_hold_open", false),
			optBool(o, "chamber_plus_one", true),
			optFloat(o, "base_ergo", 60.0f),
			optFloat(o, "base_moa", 2.0f),
			optVec3(o, "eject_vel_local_mps", new float[] {3.0f, 1.4f, -1.0f}),
			optFloat(o, "base_recoil_v", 1.25f),
			optFloat(o, "base_recoil_h", 0.42f),
			optFloat(o, "recoil_yaw_bias_deg", 0.0f),
			optFloat(o, "recoil_profile_scale", 1.0f),
			optFloat(o, "first_shot_mult", 1.40f),
			optFloat(o, "sustained_mult", 0.78f),
			optFloat(o, "reload_tactical_s", 2.0f),
			optFloat(o, "reload_dry_s", 2.6f),
			optFloat(o, "heat_per_shot", 0.0115f),
			slotIf,
			defAtt
		);
	}

	private static AmmoDef parseAmmoDef(JsonObject o) {
		return new AmmoDef(
			optInt(o, "ammo_id", 0),
			reqString(o, "id"),
			optString(o, "display_name", reqString(o, "id")),
			optString(o, "caliber", "5.45x39"),
			optFloat(o, "muzzle_velocity_mps", 880.0f),
			optFloat(o, "mass_g", 3.6f),
			optFloat(o, "drag_coeff", 0.0014f),
			optFloat(o, "flesh_damage", 45.0f),
			optFloat(o, "pen_power", 34.0f),
			optFloat(o, "armor_damage", 38.0f),
			optFloat(o, "bleed_chance", 0.5f),
			optFloat(o, "fracture_chance", 0.14f),
			optFloat(o, "ricochet_mult", 1.0f),
			optRgb(o, "tracer_rgb"),
			optFloat(o, "tracer_ignition_m", 12.0f),
			optBool(o, "supersonic", true)
		);
	}

	private static AttachmentDef parseAttachmentDef(JsonObject o) {
		AttachSlotKind slot = AttachSlotKind.fromJsonName(reqString(o, "slot"));
		if (slot == null) {
			throw new IllegalArgumentException("unknown attachment slot: " + o.get("slot"));
		}
		List<TacticalMode> tacModes = new ArrayList<>();
		if (o.has("tactical_modes") && o.get("tactical_modes").isJsonArray()) {
			for (JsonElement e : o.getAsJsonArray("tactical_modes")) {
				tacModes.add(TacticalMode.fromJsonName(e.getAsString()));
			}
		}
		return new AttachmentDef(
			reqString(o, "id"),
			optString(o, "display_name", reqString(o, "id")),
			slot,
			optString(o, "mount_interface", ""),
			optFloat(o, "magnification", 1.0f),
			optFloat(o, "ads_fov_mult", 1.0f),
			Math.max(0.0f, optFloat(o, "ocular_lens_radius_u", 0.0f)),
			Math.clamp(optFloat(o, "ads_eye_relief_z_m", DEFAULT_ADS_EYE_RELIEF_Z_M), 0.05f, 0.60f),
			optBool(o, "has_backup_irons", false),
			optNullableString(o, "reticle_texture"),
			optFloat(o, "delta_length_m", 0.0f),
			optFloat(o, "flash_mult", 1.0f),
			optFloat(o, "sound_range_m", 450.0f),
			optFloat(o, "subsonic_sound_range_m", 160.0f),
			optFloat(o, "recoil_v_mult", 1.0f),
			optFloat(o, "recoil_h_mult", 1.0f),
			optFloat(o, "vel_mult", 1.0f),
			optFloat(o, "ergo_delta", 0.0f),
			optFloat(o, "ads_time_mult", 1.0f),
			optFloat(o, "sway_mult", 1.0f),
			optFloat(o, "hipfire_spread_mult", 1.0f),
			optFloat(o, "heat_mult", 1.0f),
			optFloat(o, "reload_time_mult", 1.0f),
			optInt(o, "capacity", 0),
			tacModes,
			optRgb(o, "laser_vis_rgb"),
			optBool(o, "blinding_flashlight", false),
			optBool(o, "ir_illuminator", false)
		);
	}

	private static AmmoBoxDef parseAmmoBoxDef(JsonObject o) {
		List<Integer> supported = new ArrayList<>();
		if (o.has("supported_ammo_ids") && o.get("supported_ammo_ids").isJsonArray()) {
			for (JsonElement e : o.getAsJsonArray("supported_ammo_ids")) {
				supported.add(e.getAsInt());
			}
		}
		return new AmmoBoxDef(
			reqString(o, "id"),
			optString(o, "display_name", reqString(o, "id")),
			optString(o, "caliber", "5.45x39"),
			optInt(o, "capacity", 30),
			supported
		);
	}

	private static String reqString(JsonObject o, String key) {
		if (!o.has(key) || o.get(key).isJsonNull()) {
			throw new IllegalArgumentException("missing required weapon catalog key: " + key);
		}
		return o.get(key).getAsString();
	}

	private static String optString(JsonObject o, String key, String fallback) {
		if (!o.has(key) || o.get(key).isJsonNull()) {
			return fallback;
		}
		return o.get(key).getAsString();
	}

	private static String optNullableString(JsonObject o, String key) {
		if (!o.has(key) || o.get(key).isJsonNull()) {
			return null;
		}
		return o.get(key).getAsString();
	}

	private static float optFloat(JsonObject o, String key, float fallback) {
		if (!o.has(key) || o.get(key).isJsonNull()) {
			return fallback;
		}
		float v = o.get(key).getAsFloat();
		return Float.isFinite(v) ? v : fallback;
	}

	private static int optInt(JsonObject o, String key, int fallback) {
		if (!o.has(key) || o.get(key).isJsonNull()) {
			return fallback;
		}
		return o.get(key).getAsInt();
	}

	private static boolean optBool(JsonObject o, String key, boolean fallback) {
		if (!o.has(key) || o.get(key).isJsonNull()) {
			return fallback;
		}
		return o.get(key).getAsBoolean();
	}

	private static float[] optVec3(JsonObject o, String key, float[] fallback) {
		if (!o.has(key) || !o.get(key).isJsonArray()) {
			return fallback.clone();
		}
		float[] v = parseVec3Element(o.get(key));
		return v != null ? v : fallback.clone();
	}

	private static float[] parseVec3Element(JsonElement el) {
		if (el == null || !el.isJsonArray()) {
			return null;
		}
		JsonArray a = el.getAsJsonArray();
		if (a.size() < 3) {
			return null;
		}
		float x = a.get(0).getAsFloat();
		float y = a.get(1).getAsFloat();
		float z = a.get(2).getAsFloat();
		if (!Float.isFinite(x) || !Float.isFinite(y) || !Float.isFinite(z)) {
			return null;
		}
		return new float[] {x, y, z};
	}

	private static int[] optRgb(JsonObject o, String key) {
		if (!o.has(key) || !o.get(key).isJsonArray()) {
			return null;
		}
		JsonArray a = o.getAsJsonArray(key);
		if (a.size() < 3) {
			return null;
		}
		return new int[] {
			Math.clamp(a.get(0).getAsInt(), 0, 255),
			Math.clamp(a.get(1).getAsInt(), 0, 255),
			Math.clamp(a.get(2).getAsInt(), 0, 255)
		};
	}

	private static float clampFinite(float v, float min, float max, float fallback) {
		return Float.isFinite(v) ? Math.clamp(v, min, max) : fallback;
	}

	private static String readUtf8Required(String resourcePath) {
		return readUtf8Optional(resourcePath).orElseThrow(
			() -> new IllegalArgumentException("missing weapon catalog resource: " + resourcePath)
		);
	}

	private static Optional<String> readUtf8Optional(String resourcePath) {
		try (InputStream in = WeaponSpecLoader.class.getResourceAsStream(resourcePath)) {
			if (in == null) {
				return Optional.empty();
			}
			return Optional.of(new String(in.readAllBytes(), StandardCharsets.UTF_8));
		} catch (IOException ex) {
			throw new IllegalStateException("failed to read weapon spec resource: " + resourcePath, ex);
		}
	}
}

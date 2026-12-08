package com.sector0.client.medical;

import com.google.gson.Gson;
import com.google.gson.GsonBuilder;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;

/**
 * Persistent tutorial hint profile saved at {@code config/sector0_med_hints.json}.
 * Shows first-pickup item callout clouds once per item, and procedure minigame step hints twice.
 */
public final class MedicalHintProfile {
	public static final int MAX_PROCEDURE_HINTS = 2;
	private static final Gson GSON = new GsonBuilder().setPrettyPrinting().create();

	private final Path storagePath;
	private final Set<String> seenPickupItems = new HashSet<>();
	private final Map<String, Integer> procedureCounts = new HashMap<>();

	private MedicalHintProfile(Path storagePath) {
		this.storagePath = storagePath;
	}

	public static MedicalHintProfile loadDefault() {
		return load(Path.of("config", "sector0_med_hints.json"));
	}

	public static MedicalHintProfile load(Path path) {
		MedicalHintProfile profile = new MedicalHintProfile(path);
		if (path == null || !Files.isRegularFile(path)) {
			return profile;
		}
		try {
			String raw = Files.readString(path, StandardCharsets.UTF_8);
			JsonElement parsed = JsonParser.parseString(raw);
			if (!parsed.isJsonObject()) {
				return profile;
			}
			JsonObject root = parsed.getAsJsonObject();
			if (root.has("seenPickupItems") && root.get("seenPickupItems").isJsonArray()) {
				for (JsonElement el : root.getAsJsonArray("seenPickupItems")) {
					if (el.isJsonPrimitive()) {
						profile.seenPickupItems.add(el.getAsString());
					}
				}
			}
			if (root.has("procedureCounts") && root.get("procedureCounts").isJsonObject()) {
				for (Map.Entry<String, JsonElement> e : root.getAsJsonObject("procedureCounts").entrySet()) {
					if (e.getValue().isJsonPrimitive()) {
						profile.procedureCounts.put(e.getKey(), Math.max(0, e.getValue().getAsInt()));
					}
				}
			}
		} catch (Exception ignored) {
			// Corrupt JSON resets safely to default hints.
			profile.seenPickupItems.clear();
			profile.procedureCounts.clear();
		}
		return profile;
	}

	public synchronized void save() {
		if (storagePath == null) {
			return;
		}
		try {
			Path parent = storagePath.getParent();
			if (parent != null) {
				Files.createDirectories(parent);
			}
			JsonObject root = new JsonObject();
			root.add("seenPickupItems", GSON.toJsonTree(seenPickupItems));
			root.add("procedureCounts", GSON.toJsonTree(procedureCounts));
			Files.writeString(storagePath, GSON.toJson(root), StandardCharsets.UTF_8);
		} catch (IOException ignored) {
		}
	}

	public synchronized boolean shouldShowFirstPickupHint(String itemId) {
		return itemId != null && !itemId.isEmpty() && !seenPickupItems.contains(itemId);
	}

	public synchronized void markFirstPickupSeen(String itemId) {
		if (itemId != null && !itemId.isEmpty() && seenPickupItems.add(itemId)) {
			save();
		}
	}

	public synchronized boolean shouldShowProcedureHint(String procedureKey) {
		if (procedureKey == null || procedureKey.isEmpty()) {
			return false;
		}
		return procedureCounts.getOrDefault(procedureKey, 0) < MAX_PROCEDURE_HINTS;
	}

	public synchronized void recordProcedureCompleted(String procedureKey) {
		if (procedureKey == null || procedureKey.isEmpty()) {
			return;
		}
		int next = procedureCounts.getOrDefault(procedureKey, 0) + 1;
		procedureCounts.put(procedureKey, next);
		save();
	}

	public static String firstPickupHintRu(String itemId) {
		if (itemId == null) {
			return "";
		}
		return switch (itemId) {
			case MedicalAssetRegistry.ID_FIELD_PLASTER -> "ПКМ — осмотр тела • ЛКМ по порезу чтобы наклеить";
			case MedicalAssetRegistry.ID_ASEPTIC_BANDAGE -> "ПКМ — выбор конечности • Обмотайте рану движениями мыши";
			case MedicalAssetRegistry.ID_TOURNIQUET_CAT -> "ПКМ — жгут на конечность при тяжёлом кровотечении";
			case MedicalAssetRegistry.ID_ALU_SPLINT -> "ПКМ — наложить шину на сломанную руку или ногу";
			case MedicalAssetRegistry.ID_IFAK_MEDKIT -> "ПКМ — аптечка IFAK (лечение, тампонада, реанимация [F])";
			case MedicalAssetRegistry.ID_CMS_KIT -> "ПКМ — хирургия: извлечение осколков и восстановление 0 HP";
			case MedicalAssetRegistry.ID_ANALGIN_BLISTER -> "ПКМ — выберите 1–3 таблетки и нажмите иконку лица";
			case MedicalAssetRegistry.ID_CHARCOAL_BLISTER -> "ПКМ — активированный уголь снижает токсичность";
			case MedicalAssetRegistry.ID_ADRENALINE_SYRINGE -> "ПКМ — отмерьте дозу поршнем (0.25–1.00 мл) и вколите";
			case MedicalAssetRegistry.ID_MORPHINE_SYRINGE -> "ПКМ — мощное обезболивание • Следите за дозировкой";
			case MedicalAssetRegistry.ID_WATER_BOTTLE, MedicalAssetRegistry.ID_CANTEEN_WATER, MedicalAssetRegistry.ID_ENERGY_DRINK ->
				"ПКМ — глоток • Удерживайте ПКМ чтобы пить до сытости";
			case MedicalAssetRegistry.ID_MRE_RATION, MedicalAssetRegistry.ID_TUSHONKA_CAN, MedicalAssetRegistry.ID_RATION_BAR ->
				"ПКМ — перекус • Удерживайте ПКМ чтобы есть непрерывно";
			default -> "ПКМ — использовать";
		};
	}

	public static String procedureStepHintRu(String procedureKey) {
		if (procedureKey == null) {
			return "";
		}
		return switch (procedureKey) {
			case "plaster" -> "Нажмите ЛКМ по ране — отклейте и прижмите пластырь";
			case "bandage_wrap" -> "Водите мышью поперёк конечности (влево-вправо) чтобы обмотать бинтом";
			case "tamponade" -> "Удерживайте и водите ЛКМ по ране корпуса для плотной тампонады";
			case "tourniquet" -> "Крутите рычаг жгута по кругу (3–5 оборотов), затем защёлкните фиксатор";
			case "splint" -> "Проведите ЛКМ поперёк конечности чтобы затянуть ремни шины";
			case "ifak" -> "Удерживайте ЛКМ на зоне ранения для обработки аптечкой IFAK";
			case "cms_extract" -> "Плавно тяните пинцетом наружу — резкий рывок вызовет боль!";
			case "cms_staple" -> "Нажимайте ЛКМ по точкам шва для наложения скоб";
			case "blister" -> "Выберите 1–3 таблетки на блистере, затем нажмите иконку лица внизу";
			case "syringe" -> "Перетяните поршень (или колесо мыши) для выбора дозы и нажмите [ВКОЛОТЬ]";
			default -> "";
		};
	}
}

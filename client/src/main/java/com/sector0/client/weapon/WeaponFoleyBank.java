package com.sector0.client.weapon;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.concurrent.ConcurrentHashMap;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

/**
 * Shared weapon foley variant bank loaded from {@code weapon_foley_bank.json}.
 * Alternates real Escape from Tarkov takes per {@code (actorId, weaponId, event)}
 * and computes exact peak-window alignment offsets for visual beat sync.
 */
public final class WeaponFoleyBank {
	private static final Logger LOGGER = LoggerFactory.getLogger(WeaponFoleyBank.class);
	private static final String RESOURCE_PATH = "/assets/sector0/weapon_models/weapon_foley_bank.json";

	public record Variant(String file, String soundEvent, float peakWindowMs) {
	}

	public record EventBank(float baselinePeakMs, List<Variant> variants) {
	}

	public record SelectedTake(String soundEvent, String file, float offsetDeltaSec) {
	}

	private static final WeaponFoleyBank SHARED = loadFromClasspath();

	private final Map<String, Map<String, EventBank>> weapons;
	private final Map<String, Integer> roundRobinCounters = new ConcurrentHashMap<>();

	public WeaponFoleyBank(Map<String, Map<String, EventBank>> weapons) {
		this.weapons = weapons;
	}

	public static WeaponFoleyBank shared() {
		return SHARED;
	}

	public static WeaponFoleyBank loadFromClasspath() {
		try (InputStream in = WeaponFoleyBank.class.getResourceAsStream(RESOURCE_PATH)) {
			if (in == null) {
				LOGGER.warn("weapon_foley_bank.json not found on classpath at {}", RESOURCE_PATH);
				return new WeaponFoleyBank(Map.of());
			}
			String raw = new String(in.readAllBytes(), StandardCharsets.UTF_8);
			return parseJson(raw);
		} catch (Exception ex) {
			LOGGER.warn("Failed to load {}: {}", RESOURCE_PATH, ex.getMessage());
			return new WeaponFoleyBank(Map.of());
		}
	}

	public static WeaponFoleyBank parseJson(String raw) {
		JsonObject root = JsonParser.parseString(raw).getAsJsonObject();
		JsonObject weaponsObj = root.getAsJsonObject("weapons");
		if (weaponsObj == null) {
			return new WeaponFoleyBank(Map.of());
		}
		Map<String, Map<String, EventBank>> out = new HashMap<>();
		for (Map.Entry<String, JsonElement> we : weaponsObj.entrySet()) {
			if (!we.getValue().isJsonObject()) {
				continue;
			}
			Map<String, EventBank> evMap = new HashMap<>();
			for (Map.Entry<String, JsonElement> ee : we.getValue().getAsJsonObject().entrySet()) {
				if (!ee.getValue().isJsonObject()) {
					continue;
				}
				JsonObject evObj = ee.getValue().getAsJsonObject();
				float baseline = evObj.has("baseline_peak_ms") ? evObj.get("baseline_peak_ms").getAsFloat() : 0.0f;
				List<Variant> variants = new ArrayList<>();
				JsonArray arr = evObj.getAsJsonArray("variants");
				if (arr != null) {
					for (JsonElement ve : arr) {
						if (!ve.isJsonObject()) {
							continue;
						}
						JsonObject vo = ve.getAsJsonObject();
						String file = vo.has("file") ? vo.get("file").getAsString() : "";
						String ev = vo.has("sound_event") ? vo.get("sound_event").getAsString() : "";
						float peak = vo.has("peak_window_ms") ? vo.get("peak_window_ms").getAsFloat() : 0.0f;
						if (!ev.isEmpty()) {
							variants.add(new Variant(file, ev, peak));
						}
					}
				}
				if (!variants.isEmpty()) {
					evMap.put(ee.getKey(), new EventBank(baseline, List.copyOf(variants)));
				}
			}
			if (!evMap.isEmpty()) {
				out.put(we.getKey(), Map.copyOf(evMap));
			}
		}
		return new WeaponFoleyBank(Map.copyOf(out));
	}

	public boolean hasEvent(String weaponId, String eventName) {
		if (weaponId == null || eventName == null) {
			return false;
		}
		Map<String, EventBank> evMap = weapons.get(weaponId);
		return evMap != null && evMap.containsKey(eventName);
	}

	public Optional<SelectedTake> selectNext(int actorId, String weaponId, String eventName) {
		if (weaponId == null || eventName == null) {
			return Optional.empty();
		}
		Map<String, EventBank> evMap = weapons.get(weaponId);
		if (evMap == null) {
			return Optional.empty();
		}
		EventBank bank = evMap.get(eventName);
		if (bank == null || bank.variants().isEmpty()) {
			return Optional.empty();
		}
		String rrKey = actorId + ":" + weaponId + ":" + eventName;
		int idx = roundRobinCounters.merge(rrKey, 1, Integer::sum) - 1;
		Variant v = bank.variants().get(Math.floorMod(idx, bank.variants().size()));
		float deltaSec = (bank.baselinePeakMs() - v.peakWindowMs()) * 0.001f;
		return Optional.of(new SelectedTake(v.soundEvent(), v.file(), deltaSec));
	}

	public static float computeStartSec(float cueTimeSec, float offsetDeltaSec) {
		if (!Float.isFinite(cueTimeSec) || !Float.isFinite(offsetDeltaSec)) {
			return 0.0f;
		}
		return Math.max(0.0f, cueTimeSec + offsetDeltaSec);
	}
}
